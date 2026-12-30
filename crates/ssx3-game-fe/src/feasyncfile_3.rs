//! n15 writer 3: the EA `AsyncFile` request pool, `cFEAsyncManager` and the `cFEStateNetConfig` /
//! `cFEStateCreateDuplicate` front-end states.
//!
//! Persistent guest layouts (request records, the five 0x11c-byte manager entries, the state
//! objects) keep their addresses and field offsets; every temporary is a Rust local. Calls into
//! code that is not typed here stay address bridges that prepare exactly the registers the old
//! body prepared (whole 64-bit values where the old body forwarded a register unchanged).
//! Nothing here charges cycles, opens guest stack frames or services kernel objects: the file
//! mutex words stay in guest RAM and are still taken and released through the legacy
//! `MUTEX_lock`/`MUTEX_unlock` bridges.
//!
//! `TYPED` lists what is installed (n47 added `NetConfig` Init/Update/OnLoginPopupEvent/
//! OnCreateConfigPopupEvent/OnWidgetAction and `CreateDuplicate` OnWidgetAction/v31, and, in f7c,
//! `NetConfig` ShowCardErrorPopup/LoadConfigList, `CreateDuplicate` FillNameSuggestions and
//! `AsyncFile_Shutdown`: owned texts and Rust locals in place of the old guest-stack buffers, the
//! native EA thread/timer library in place of the kernel-shaped waits); the
//! test-only `CANDIDATES` is what was authored.

use crate::abi;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_checked, ustr_sprintf_guest_format};

// ---------------------------------------------------------------------------------------------
// Shared helpers.

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `lw`: the sign-extended word at `base + field`.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// The address `gp + offset` (the game's global base is only read, never kept).
fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// Call guest code at `target`: a0..a3 are set from `args` (unlisted ones zero), arguments five
/// to eight go to t0..t3. Whole 64-bit register values are passed on unchanged.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot `slot` of the table at `object + vtable_field`:
/// the adjusted `this` and the target.
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method in slot `slot` of `object`'s table (`this = object + delta`).
fn vcall(
    c: &mut Cpu,
    object: u64,
    vtable_field: u32,
    slot: u32,
    args: &[u64],
) -> Result<u64, Unwound> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// AsyncFile: the 0x30-byte request records, their free list and the file mutex.

/// Request record fields (`0x30` bytes each, `AsyncFile_Init` links the pool).
mod req {
    pub const ID: u32 = 0x00;
    pub const NEXT: u32 = 0x04;
    pub const DONE: u32 = 0x08;
    pub const WAITED: u32 = 0x0c;
    pub const CANCELLED: u32 = 0x10;
    /// The buffer the request owns (`>= 2`), or 1/0 for a caller-owned one.
    pub const BUFFER: u32 = 0x14;
    pub const CALLBACK: u32 = 0x18;
    pub const OP: u32 = 0x1c;
    pub const FILE: u32 = 0x20;
    pub const OFFSET: u32 = 0x24;
    pub const LENGTH: u32 = 0x28;
    pub const CURSOR: u32 = 0x2c;
    pub const SIZE: u32 = 0x30;
}

const FILE_MUTEX: u32 = 0x0051_9c08;
const FREE_LIST: u32 = 0x0051_9bf8;
const SERIAL: u32 = 0x0051_9c00;
const POOL_COUNT: u32 = 0x0051_9bf0;
const POOL_BASE: u32 = 0x0045_0c34;
const MEM_ALLOC: u32 = 0x0045_0c14;
const MEM_FREE: u32 = 0x0045_0c18;
const POOL_NAME: u32 = 0x0049_5db8;
const BUFFER_NAME: u32 = 0x0049_5da8;
const CHUNK: u64 = 0x8000;
const FILE_PRIORITY: u64 = 0x63;
const REQUEST_PRIORITY: u64 = 0x64;

const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const MUTEX_CREATE: u32 = 0x003e_5698;
const FILESYS_RESULT: u32 = 0x003d_d310;
const FILESYS_OPEN: u32 = 0x003d_d4e8;
const FILESYS_CLOSE: u32 = 0x003d_d5a0;
const FILESYS_READ: u32 = 0x003d_d648;
const FILESYS_SIZE: u32 = 0x003d_d7e0;
const FILESYS_CANCEL: u32 = 0x003d_d148;
const FILESYS_CALLBACK: u32 = 0x003d_cf70;
const ASYNC_POOL_PUSH: u32 = 0x003d_ee70;
const ASYNC_POOL_POP: u32 = 0x003d_eed8;
const ASYNC_ASSIGN_SERIAL: u32 = 0x003d_ef40;
const ASYNC_LOCATE: u32 = 0x003d_ef70;
const ASYNC_FREE: u32 = 0x003d_efc0;
const ASYNC_FINISH: u32 = 0x003d_f028;
const ASYNC_ON_CLOSE: u32 = 0x003d_f0b8;
const ASYNC_ON_READ_CHUNK: u32 = 0x003d_f0f0;
const ASYNC_ON_SIZE: u32 = 0x003d_f1e0;
const ASYNC_ON_OPEN: u32 = 0x003d_f2c0;
const ASYNC_ON_READ_RANGE_CHUNK: u32 = 0x003d_f3c0;
const ASYNC_RELEASE: u32 = 0x003d_f9d8;
const ASYNC_IS_DONE: u32 = 0x003d_f980;
const ASYNC_LOAD_INTO: u32 = 0x003d_f748;
/// The entry's filename (`FeAsyncEntry::name`), which the AsyncFile callees read in place.
const NAME_LEN: u32 = 0x100;
const ASYNC_LOAD_SYNC: u32 = 0x003e_1bb8;

/// `AsyncFile_PoolPush(list, item)`: append `item` to the FIFO under the file mutex.
pub fn async_file_pool_push(c: &mut Cpu, list: u64, item: u64) -> Flow {
    call(c, MUTEX_LOCK, &[sx(FILE_MUTEX)])?;
    let head = rd(c, list, 0);
    if head != 0 {
        let tail = rd(c, list, 4);
        wr(c, tail, 4, item);
    } else {
        wr(c, list, 0, item);
    }
    wr(c, list, 4, item);
    wr(c, item, 4, 0);
    call(c, MUTEX_UNLOCK, &[sx(FILE_MUTEX)])?;
    Ok(())
}

/// `AsyncFile_PoolPop(list)`: the oldest item (unlinked), or 0.
pub fn async_file_pool_pop(c: &mut Cpu, list: u64) -> Result<u64, Unwound> {
    call(c, MUTEX_LOCK, &[sx(FILE_MUTEX)])?;
    let mut item = 0;
    let head = rd(c, list, 0);
    if head != 0 {
        item = head;
        let next = rd(c, item, 4);
        wr(c, list, 0, next);
    }
    call(c, MUTEX_UNLOCK, &[sx(FILE_MUTEX)])?;
    Ok(item)
}

/// `AsyncFile_AssignSerial(request)`: stamp the next serial (never 0) above the slot byte.
pub fn async_file_assign_serial(c: &mut Cpu, request: u64) {
    let mut serial = (c.lw(SERIAL) as u32).wrapping_add(0x100);
    c.sw(SERIAL, serial as u64);
    if serial == 0 {
        serial = 0x100;
        c.sw(SERIAL, serial as u64);
    }
    let serial = c.lw(SERIAL);
    let slot = c.lbu(at(request, 0));
    wr(c, request, 0, slot | serial);
}

/// `AsyncFile_Free(request)`: release a request's own buffer and return it to the pool.
pub fn async_file_free(c: &mut Cpu, request: u64) -> Flow {
    if rd(c, request, req::CANCELLED) != 0 {
        let buffer = rd(c, request, req::BUFFER);
        if buffer >= 2 {
            let free = c.lw(MEM_FREE) as u32;
            call(c, free, &[buffer])?;
        }
    }
    let slot = c.lbu(at(request, 0));
    wr(c, request, req::OP, 0);
    wr(c, request, req::ID, slot);
    call(c, ASYNC_POOL_PUSH, &[sx(FREE_LIST), request])?;
    Ok(())
}

/// `AsyncFile_Finish(request)`: clear the pending operation, then run the callback or free.
pub fn async_file_finish(c: &mut Cpu, request: u64) -> Flow {
    call(c, MUTEX_LOCK, &[sx(FILE_MUTEX)])?;
    wr(c, request, req::OP, 0);
    let cancelled = rd(c, request, req::CANCELLED);
    let callback = rd(c, request, req::CALLBACK);
    let waited = rd(c, request, req::WAITED);
    call(c, MUTEX_UNLOCK, &[sx(FILE_MUTEX)])?;
    if cancelled == 0 {
        if callback != 0 {
            let id = rd(c, request, req::ID);
            call(c, callback as u32, &[id])?;
        }
    } else if waited == 0 {
        call(c, ASYNC_FREE, &[request])?;
    }
    Ok(())
}

/// `AsyncFile_OnClose(_, _, request)`.
pub fn async_file_on_close(c: &mut Cpu, request: u64) -> Flow {
    let op = rd(c, request, req::OP);
    call(c, FILESYS_RESULT, &[op])?;
    call(c, ASYNC_FINISH, &[request])?;
    Ok(())
}

/// Store the operation a `FILESYS_*` call returned and, when there is one, hand it its callback.
fn start_operation(c: &mut Cpu, request: u64, op: u64, callback: u32) -> Flow {
    wr(c, request, req::OP, op);
    if rd(c, request, req::OP) != 0 {
        let op = rd(c, request, req::OP);
        call(c, FILESYS_CALLBACK, &[op, callback as u64])?;
    }
    Ok(())
}

/// Close the open file, then continue in `OnClose` (the request is done reading).
fn close_file(c: &mut Cpu, request: u64, file: u64) -> Flow {
    let op = call(c, FILESYS_CLOSE, &[file, FILE_PRIORITY, request])?;
    start_operation(c, request, op, ASYNC_ON_CLOSE)
}

/// The next read of at most 0x8000 bytes at `offset` into `buffer`, finishing in `callback`.
fn read_more(
    c: &mut Cpu,
    request: u64,
    file: u64,
    offset: u64,
    buffer: u64,
    length: u64,
    priority: u64,
    callback: u32,
) -> Flow {
    let size = if (CHUNK as i64) < (length as i64) {
        CHUNK
    } else {
        length
    };
    let op = call(
        c,
        FILESYS_READ,
        &[file, offset, buffer, size, priority, request],
    )?;
    start_operation(c, request, op, callback)
}

/// The shared tail of a read callback: account for the chunk, then read on or finish.
fn on_chunk(c: &mut Cpu, request: u64, finish_with_close: bool, callback: u32) -> Flow {
    let op = rd(c, request, req::OP);
    let chunk = call(c, FILESYS_RESULT, &[op])?;
    let cursor = rd(c, request, req::CURSOR);
    let done = rd(c, request, req::DONE);
    let next_cursor = sx((cursor as u32).wrapping_add(chunk as u32));
    wr(c, request, req::CURSOR, next_cursor);
    wr(
        c,
        request,
        req::DONE,
        sx((done as u32).wrapping_add(chunk as u32)),
    );
    if (0x7fff_i64) < (chunk as i64) && rd(c, request, req::CANCELLED) == 0 {
        let length = rd(c, request, req::LENGTH);
        let remaining = sx((length as u32).wrapping_sub(chunk as u32));
        let offset = rd(c, request, req::OFFSET);
        let file = rd(c, request, req::FILE);
        let next_offset = sx((offset as u32).wrapping_add(chunk as u32));
        wr(c, request, req::LENGTH, remaining);
        wr(c, request, req::OFFSET, next_offset);
        // `file` was loaded before the stores in the old body: the stores cannot alias it.
        read_more(
            c,
            request,
            file,
            next_offset,
            next_cursor,
            remaining,
            FILE_PRIORITY,
            callback,
        )
    } else if finish_with_close {
        let file = rd(c, request, req::FILE);
        close_file(c, request, file)
    } else {
        call(c, ASYNC_FINISH, &[request])?;
        Ok(())
    }
}

/// `AsyncFile_OnReadChunk(_, _, request)`.
pub fn async_file_on_read_chunk(c: &mut Cpu, request: u64) -> Flow {
    on_chunk(c, request, true, ASYNC_ON_READ_CHUNK)
}

/// `AsyncFile_OnReadRangeChunk(_, _, request)`.
pub fn async_file_on_read_range_chunk(c: &mut Cpu, request: u64) -> Flow {
    on_chunk(c, request, false, ASYNC_ON_READ_RANGE_CHUNK)
}

/// `AsyncFile_OnSize(_, _, request)`: the file size is known; close, or allocate and read it.
pub fn async_file_on_size(c: &mut Cpu, request: u64) -> Flow {
    let op = rd(c, request, req::OP);
    let size = call(c, FILESYS_RESULT, &[op])?;
    if rd(c, request, req::CANCELLED) != 0 {
        let file = rd(c, request, req::FILE);
        return close_file(c, request, file);
    }
    // The allocator's third argument is the length word the old body loaded before the store
    // (the memory type `AsyncFile_Load` kept there).
    let memtype = rd(c, request, req::LENGTH);
    wr(c, request, req::LENGTH, size);
    let alloc = c.lw(MEM_ALLOC) as u32;
    let buffer = call(c, alloc, &[BUFFER_NAME as u64, size, memtype])?;
    let length = rd(c, request, req::LENGTH);
    let file = rd(c, request, req::FILE);
    let offset = rd(c, request, req::OFFSET);
    wr(c, request, req::BUFFER, buffer);
    wr(c, request, req::CURSOR, buffer);
    read_more(
        c,
        request,
        file,
        offset,
        buffer,
        length,
        FILE_PRIORITY,
        ASYNC_ON_READ_CHUNK,
    )
}

/// `AsyncFile_OnOpen(_, _, request)`: the file is open; close it, size it or start reading.
pub fn async_file_on_open(c: &mut Cpu, request: u64) -> Flow {
    let op = rd(c, request, req::OP);
    let file = call(c, FILESYS_RESULT, &[op])?;
    wr(c, request, req::FILE, file);
    if file == 0 {
        call(c, ASYNC_FINISH, &[request])?;
        return Ok(());
    }
    if rd(c, request, req::CANCELLED) != 0 {
        return close_file(c, request, file);
    }
    if rd(c, request, req::BUFFER) != 0 {
        let op = call(c, FILESYS_SIZE, &[file, FILE_PRIORITY, request])?;
        return start_operation(c, request, op, ASYNC_ON_SIZE);
    }
    let length = rd(c, request, req::LENGTH);
    let offset = rd(c, request, req::OFFSET);
    let cursor = rd(c, request, req::CURSOR);
    read_more(
        c,
        request,
        file,
        offset,
        cursor,
        length,
        FILE_PRIORITY,
        ASYNC_ON_READ_CHUNK,
    )
}

/// `AsyncFile_Init(count, memtype)`: allocate and link the request pool (not when it already
/// exists, or for more than 256 requests); `memtype` is the allocator's third argument.
pub fn async_file_init(c: &mut Cpu, count: u64, memtype: u64) -> Flow {
    if c.lw(POOL_BASE) != 0 || !((count as i64) < 257) {
        return Ok(());
    }
    let bytes = sx((count as u32).wrapping_mul(req::SIZE));
    c.sw(POOL_COUNT, count);
    let alloc = c.lw(MEM_ALLOC) as u32;
    let pool = call(c, alloc, &[POOL_NAME as u64, bytes, memtype])?;
    let last = sx((pool as u32).wrapping_add((bytes as u32).wrapping_sub(req::SIZE)));
    c.sw(FREE_LIST + 4, last);
    c.sw(FREE_LIST, pool);
    c.sw(POOL_BASE, pool);
    call(c, MUTEX_CREATE, &[sx(FILE_MUTEX)])?;
    if (count as i64) > 0 {
        let base = c.lw(POOL_BASE) as u32;
        let mut record = base;
        let mut next = sx(base.wrapping_add(req::SIZE));
        let mut index = 0u64;
        loop {
            c.sw(record, index);
            c.sw(record.wrapping_add(req::NEXT), next);
            index += 1;
            c.sw(record.wrapping_add(req::OP), 0);
            next = sx((next as u32).wrapping_add(req::SIZE));
            record = record.wrapping_add(req::SIZE);
            if !((index as i64) < (count as i64)) {
                break;
            }
        }
    }
    let base = c.lw(POOL_BASE) as u32;
    let end = (count as u32).wrapping_mul(req::SIZE).wrapping_add(base);
    c.sw(end.wrapping_sub(0x2c), 0);
    Ok(())
}

/// Take a request from the pool and reset the fields every request type clears.
fn begin_request(c: &mut Cpu) -> Result<u64, Unwound> {
    let request = call(c, ASYNC_POOL_POP, &[sx(FREE_LIST)])?;
    if request != 0 {
        call(c, ASYNC_ASSIGN_SERIAL, &[request])?;
    }
    Ok(request)
}

/// After the `FILESYS_OPEN`/`FILESYS_READ`: the request id, or 0 when no operation started.
fn started(c: &mut Cpu, request: u64, op: u64, callback: u32) -> Result<u64, Unwound> {
    wr(c, request, req::OP, op);
    if rd(c, request, req::OP) == 0 {
        return Ok(0);
    }
    let op = rd(c, request, req::OP);
    call(c, FILESYS_CALLBACK, &[op, callback as u64])?;
    Ok(rd(c, request, req::ID))
}

/// `AsyncFile_Load(name, size_hint)`: read the whole file into a buffer of its own.
pub fn async_file_load(c: &mut Cpu, name: u64, hint: u64) -> Result<u64, Unwound> {
    let request = begin_request(c)?;
    if request == 0 {
        return Ok(0);
    }
    wr(c, request, req::LENGTH, hint);
    for field in [
        req::DONE,
        req::WAITED,
        req::CANCELLED,
        req::CALLBACK,
        req::OFFSET,
        req::CURSOR,
    ] {
        wr(c, request, field, 0);
    }
    wr(c, request, req::BUFFER, 1);
    let op = call(c, FILESYS_OPEN, &[name, 1, REQUEST_PRIORITY, request])?;
    started(c, request, op, ASYNC_ON_OPEN)
}

/// `AsyncFile_LoadInto(name, buffer, size)`: read a file into a caller-owned buffer.
pub fn async_file_load_into(
    c: &mut Cpu,
    name: u64,
    buffer: u64,
    size: u64,
) -> Result<u64, Unwound> {
    let request = begin_request(c)?;
    if request == 0 {
        return Ok(0);
    }
    wr(c, request, req::LENGTH, size);
    wr(c, request, req::CURSOR, buffer);
    for field in [
        req::DONE,
        req::WAITED,
        req::CANCELLED,
        req::BUFFER,
        req::CALLBACK,
        req::OFFSET,
    ] {
        wr(c, request, field, 0);
    }
    let op = call(c, FILESYS_OPEN, &[name, 1, REQUEST_PRIORITY, request])?;
    started(c, request, op, ASYNC_ON_OPEN)
}

/// `AsyncFile_ReadRange(file, offset, buffer, length)`.
pub fn async_file_read_range(
    c: &mut Cpu,
    file: u64,
    offset: u64,
    buffer: u64,
    length: u64,
) -> Result<u64, Unwound> {
    let request = begin_request(c)?;
    if request == 0 {
        return Ok(0);
    }
    let size = if (CHUNK as i64) < (length as i64) {
        CHUNK
    } else {
        length
    };
    for field in [
        req::DONE,
        req::WAITED,
        req::CANCELLED,
        req::BUFFER,
        req::CALLBACK,
    ] {
        wr(c, request, field, 0);
    }
    wr(c, request, req::FILE, file);
    wr(c, request, req::OFFSET, offset);
    wr(c, request, req::LENGTH, length);
    wr(c, request, req::CURSOR, buffer);
    let op = call(
        c,
        FILESYS_READ,
        &[file, offset, buffer, size, REQUEST_PRIORITY, request],
    )?;
    started(c, request, op, ASYNC_ON_READ_RANGE_CHUNK)
}

/// `AsyncFile_SetCallback(id, callback)`: set the completion callback of a live request; when the
/// operation already finished, call it at once.
pub fn async_file_set_callback(c: &mut Cpu, id: u64, callback: u64) -> Flow {
    let request = call(c, ASYNC_LOCATE, &[id])?;
    if request == 0 || rd(c, request, req::CALLBACK) != 0 {
        return Ok(());
    }
    call(c, MUTEX_LOCK, &[sx(FILE_MUTEX)])?;
    let op = rd(c, request, req::OP);
    wr(c, request, req::CALLBACK, callback);
    call(c, MUTEX_UNLOCK, &[sx(FILE_MUTEX)])?;
    if op < 1 {
        call(c, callback as u32, &[id])?;
    }
    Ok(())
}

/// `AsyncFile_Cancel(id)`: mark the request cancelled; 1 when it was (or will be) released,
/// -1 when it is unknown or already cancelled.
pub fn async_file_cancel(c: &mut Cpu, id: u64) -> Result<u64, Unwound> {
    call(c, MUTEX_LOCK, &[sx(FILE_MUTEX)])?;
    let mut op = 0;
    let mut cancelled = 0;
    let mut waited = 0;
    let request = call(c, ASYNC_LOCATE, &[id])?;
    if request != 0 {
        op = rd(c, request, req::OP);
        cancelled = rd(c, request, req::CANCELLED);
        waited = rd(c, request, req::WAITED);
        if op != 0 || waited == 0 {
            wr(c, request, req::CANCELLED, 1);
        }
    }
    call(c, MUTEX_UNLOCK, &[sx(FILE_MUTEX)])?;
    if request == 0 || cancelled != 0 {
        return Ok(u64::MAX);
    }
    if rd(c, request, req::CANCELLED) == 0 {
        return Ok(u64::MAX);
    }
    if op != 0 {
        call(c, FILESYS_CANCEL, &[op])?;
        return Ok(1);
    }
    if waited == 0 {
        call(c, ASYNC_FREE, &[request])?;
    }
    Ok(1)
}

pub fn async_file_pool_push_a(c: &mut Cpu) {
    adapt(c, async_file_pool_push_a_entry)
}

fn async_file_pool_push_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let list = a.d(0);
    let item = a.d(1);
    async_file_pool_push(c, list, item)?;
    Ok(Out::VOID)
}

pub fn async_file_pool_pop_a(c: &mut Cpu) {
    adapt(c, async_file_pool_pop_a_entry)
}

fn async_file_pool_pop_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let list = a.d(0);
    Ok(Out::raw(async_file_pool_pop(c, list)?))
}

pub fn async_file_assign_serial_a(c: &mut Cpu) {
    adapt(c, async_file_assign_serial_a_entry)
}

fn async_file_assign_serial_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(0);
    async_file_assign_serial(c, request);
    Ok(Out::VOID)
}
pub fn async_file_free_a(c: &mut Cpu) {
    adapt(c, async_file_free_a_entry)
}

fn async_file_free_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(0);
    async_file_free(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_finish_a(c: &mut Cpu) {
    adapt(c, async_file_finish_a_entry)
}

fn async_file_finish_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(0);
    async_file_finish(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_on_close_a(c: &mut Cpu) {
    adapt(c, async_file_on_close_a_entry)
}

fn async_file_on_close_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(2);
    async_file_on_close(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_on_read_chunk_a(c: &mut Cpu) {
    adapt(c, async_file_on_read_chunk_a_entry)
}

fn async_file_on_read_chunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(2);
    async_file_on_read_chunk(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_on_size_a(c: &mut Cpu) {
    adapt(c, async_file_on_size_a_entry)
}

fn async_file_on_size_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(2);
    async_file_on_size(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_on_open_a(c: &mut Cpu) {
    adapt(c, async_file_on_open_a_entry)
}

fn async_file_on_open_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(2);
    async_file_on_open(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_on_read_range_chunk_a(c: &mut Cpu) {
    adapt(c, async_file_on_read_range_chunk_a_entry)
}

fn async_file_on_read_range_chunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let request = a.d(2);
    async_file_on_read_range_chunk(c, request)?;
    Ok(Out::VOID)
}

pub fn async_file_init_a(c: &mut Cpu) {
    adapt(c, async_file_init_a_entry)
}

fn async_file_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let count = a.d(0);
    let memtype = a.d(1);
    async_file_init(c, count, memtype)?;
    Ok(Out::VOID)
}

pub fn async_file_load_a(c: &mut Cpu) {
    adapt(c, async_file_load_a_entry)
}

fn async_file_load_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let name = a.d(0);
    let hint = a.d(1);
    Ok(Out::raw(async_file_load(c, name, hint)?))
}

pub fn async_file_load_into_a(c: &mut Cpu) {
    adapt(c, async_file_load_into_a_entry)
}

fn async_file_load_into_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let name = a.d(0);
    let buffer = a.d(1);
    let size = a.d(2);
    Ok(Out::raw(async_file_load_into(c, name, buffer, size)?))
}

pub fn async_file_read_range_a(c: &mut Cpu) {
    adapt(c, async_file_read_range_a_entry)
}

fn async_file_read_range_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let file = a.d(0);
    let offset = a.d(1);
    let buffer = a.d(2);
    let length = a.d(3);
    Ok(Out::raw(async_file_read_range(
        c, file, offset, buffer, length,
    )?))
}

pub fn async_file_set_callback_a(c: &mut Cpu) {
    adapt(c, async_file_set_callback_a_entry)
}

fn async_file_set_callback_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    let callback = a.d(1);
    async_file_set_callback(c, id, callback)?;
    Ok(Out::VOID)
}

pub fn async_file_cancel_a(c: &mut Cpu) {
    adapt(c, async_file_cancel_a_entry)
}

fn async_file_cancel_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::raw(async_file_cancel(c, id)?))
}

// ---------------------------------------------------------------------------------------------
// cFEAsyncManager: five 0x11c-byte file entries, `this` is the first one.

mod entry {
    pub const STRIDE: u32 = 0x11c;
    pub const COUNT: u32 = 5;
}

ssx3_ee_rt::guest_struct! {
    /// One async file request: the filename the AsyncFile callees read as a C string at the
    /// entry's own address, then the buffer, handle and state words.
    pub struct FeAsyncEntry: 0x11c {
        0x00 => pub name: [u8; 0x100],
        0x100 => pub data: u32,
        0x104 => pub handle: i32,
        0x108 => pub param: i32,
        0x10c => pub size: u32,
        0x110 => pub texture_id: i32,
        0x114 => pub state: i32,
        0x118 => pub expiry: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// The manager: the five entries (each a `FeAsyncEntry` of its own, above) and the
    /// mounted-archive handle the constructor's mount writes and the destructor reads.
    pub(crate) struct FeAsyncManager: 0x590 {
        0x58c => pub archive: u32,
    }
    skip [(0x0, 0x58c)]
}

#[cfg(test)]
mod fe_async_view_tests {
    use super::{
        EntryWord, FeAsyncEntry, FeAsyncManager, entry, entry_at, fe_async_manager_get_state,
        fe_async_manager_set_state, fe_async_manager_texture_id, read_entry_word, write_entry_word,
    };
    use ssx3_ee_rt::{Cpu, GuestObject, cpu::sx};

    #[test]
    fn views_round_trip_with_other_bytes_in_the_blocks() {
        FeAsyncEntry::check_layout();
        FeAsyncManager::check_layout();
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        for i in 0..FeAsyncManager::SIZE {
            c.bus.write8(base + i, (i * 7 + 3) as u8);
        }
        let mut entry = FeAsyncEntry::load(&mut c.bus, base);
        entry.state = 3;
        entry.texture_id = -7;
        entry.store(&mut c.bus, base);
        let mut manager = FeAsyncManager::load(&mut c.bus, base);
        manager.archive = 0x1234_5678;
        manager.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base + 0x114), 3);
        assert_eq!(c.bus.read32(base + 0x110), -7i32 as u32);
        assert_eq!(c.bus.read32(base + 0x58c), 0x1234_5678);
        // The manager's store leaves the entries' bytes alone (its skip range).
        assert_eq!(c.bus.read8(base + 0x55), (0x55 * 7 + 3) as u8);
    }

    #[test]
    fn invalid_slots_keep_the_old_bus_accesses() {
        let mut c = Cpu::detached();
        let manager = 0x0010_0000u64;
        for slot in [u64::MAX, 0xffff_ffff, entry::COUNT as u64] {
            let entry = entry_at(manager, slot);
            c.bus.write32(entry + 0x108, 3);
            c.bus.write32(entry + 0x110, 9);
            c.bus.write32(entry + 0x114, 7);
            assert_eq!(fe_async_manager_get_state(&mut c, manager, slot), sx(7));
            fe_async_manager_set_state(&mut c, manager, slot, 4);
            assert_eq!(c.bus.read32(entry + 0x114), 4);
            write_entry_word(&mut c, manager, slot, EntryWord::Param, 6);
            assert_eq!(read_entry_word(&mut c, manager, slot, EntryWord::Param), 6);
            assert_eq!(c.bus.read32(entry + 0x108), 6);
            assert_eq!(fe_async_manager_texture_id(&mut c, manager, slot), sx(9));
            assert!(c.live_object::<FeAsyncEntry>(entry).is_none());
        }
    }
}

/// `this + slot * 0x11c` (32-bit arithmetic of the old `mult`/`addu`).
fn entry_at(this: u64, slot: u64) -> u32 {
    at(this, (slot as u32).wrapping_mul(entry::STRIDE))
}

/// One word in an async request. Invalid slots use the old wrapping bus access at the same
/// offset; only the five real entries can become typed objects.
#[derive(Clone, Copy)]
enum EntryWord {
    Data,
    Handle,
    Param,
    Size,
    TextureId,
    State,
    Expiry,
}

impl EntryWord {
    fn offset(self) -> u32 {
        match self {
            Self::Data => 0x100,
            Self::Handle => 0x104,
            Self::Param => 0x108,
            Self::Size => 0x10c,
            Self::TextureId => 0x110,
            Self::State => 0x114,
            Self::Expiry => 0x118,
        }
    }

    fn get(self, entry: &FeAsyncEntry) -> u32 {
        match self {
            Self::Data => entry.data,
            Self::Handle => entry.handle as u32,
            Self::Param => entry.param as u32,
            Self::Size => entry.size,
            Self::TextureId => entry.texture_id as u32,
            Self::State => entry.state as u32,
            Self::Expiry => entry.expiry as u32,
        }
    }

    fn set(self, entry: &mut FeAsyncEntry, value: u32) {
        match self {
            Self::Data => entry.data = value,
            Self::Handle => entry.handle = value as i32,
            Self::Param => entry.param = value as i32,
            Self::Size => entry.size = value,
            Self::TextureId => entry.texture_id = value as i32,
            Self::State => entry.state = value as i32,
            Self::Expiry => entry.expiry = value as i32,
        }
    }
}

fn valid_slot(slot: u64) -> bool {
    (slot as u32) < entry::COUNT
}

fn read_entry_word(c: &mut Cpu, this: u64, slot: u64, word: EntryWord) -> u32 {
    let entry = entry_at(this, slot);
    if valid_slot(slot) {
        c.read_object::<FeAsyncEntry, _>(entry, |e| word.get(e))
    } else {
        c.lw(entry.wrapping_add(word.offset())) as u32
    }
}

fn write_entry_word(c: &mut Cpu, this: u64, slot: u64, word: EntryWord, value: u32) {
    let entry = entry_at(this, slot);
    if valid_slot(slot) {
        word.set(c.object::<FeAsyncEntry>(entry), value);
    } else {
        c.sw(entry.wrapping_add(word.offset()), value as u64);
    }
}

/// The texture id of a request, preserving the old raw access for an invalid slot.
pub(crate) fn fe_async_manager_texture_id(c: &mut Cpu, this: u64, slot: u64) -> u64 {
    sx(read_entry_word(c, this, slot, EntryWord::TextureId))
}

/// The engine object at `gp - 0x854` (its table at +0x10d8 has the clock and the sound slots).
const ENGINE_GP: i32 = -0x854;
const ENGINE_TABLE: u32 = 0x10d8;
const ENGINE_NOW: u32 = 0x390;
const ENGINE_RELEASE: u32 = 0x190;
const ENGINE_LOAD: u32 = 0x170;
const PEAK_TABLE: u32 = 0x0044_1258;
const NAME_FORMAT: u32 = 0x004a_19f8;
const NAME_SUFFIX: u32 = 0x004a_1a00;
const SESSION_FORMAT: u32 = 0x004a_1a08;
const SESSION_PREFIX: u32 = 0x004a_1a10;
const LOAD_TAG: u32 = 0x004a_1a18;
const LOAD_BUFFER_NAME: u32 = 0x0046_1430;
const LOAD_BUFFER_SIZE: u32 = 0x109a0;

const FREE: u32 = 0x0031_7e98;
const NEW_BUFFER: u32 = 0x0031_7e30;
const GET_BE: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const SESSION_NAME: u32 = 0x0015_4760;

/// Stores `text` and its NUL as the name of the request at `slot` (what `sprintf(entry, ...)`
/// wrote): into the typed `FeAsyncEntry::name` of one of the five entries when it fits, the bytes
/// after the NUL left as they were. An invalid slot, or a name of 0x100 bytes or more (it runs
/// into the entry's words, as the old `sprintf` let it), keeps the old raw bytes, written through
/// a window over whatever objects they cover.
fn store_entry_name(c: &mut Cpu, this: u64, slot: u64, text: &[u8]) {
    let entry = entry_at(this, slot);
    if valid_slot(slot) && text.len() < NAME_LEN as usize {
        let name = &mut c.object::<FeAsyncEntry>(entry).name;
        name[..text.len()].copy_from_slice(text);
        name[text.len()] = 0;
        return;
    }
    let len = text.len() as u32 + 1;
    c.lend_span(entry, len, |c| {
        for (i, &byte) in text.iter().chain(&[0]).enumerate() {
            c.bus.write8(entry.wrapping_add(i as u32), byte);
        }
    });
}

/// The common tail of the three requests: the parameter stored and the request marked queued.
fn queue_request(c: &mut Cpu, this: u64, slot: u64, param: u64) {
    write_entry_word(c, this, slot, EntryWord::Param, param as u32);
    fe_async_manager_set_state(c, this, slot, 1);
}

/// `cFEAsyncManager_RequestTexture(this, slot, param)` (0x1a36e8): the entry's name is
/// `"%s%s"` of the texture folder (the string at the gp word `gp - 0x1700`) and `".ssh"`,
/// formatted in Rust (`sprintf_guest_format`, the old `sprintf` call folded), then the parameter
/// is stored and the request queued.
pub fn fe_async_manager_request_texture(c: &mut Cpu, this: u64, slot: u64, param: u64) -> Flow {
    let folder = c.lw(global(c, -0x1700)) as u32;
    let text = sprintf_guest_format(
        c,
        NAME_FORMAT,
        &[Arg::GuestStr(folder), Arg::GuestStr(NAME_SUFFIX)],
    );
    store_entry_name(c, this, slot, &text);
    queue_request(c, this, slot, param);
    Ok(())
}

/// `cFEAsyncManager_RequestPeakMap(this, peak, slot, param)` (0x1a3768): the entry's name is
/// `"%s%s"` of the peak's map name (the word `peak` of the table at `0x441258`, read as the old
/// body read it, wrapping) and `".ssh"`; then the parameter and the queued state.
pub fn fe_async_manager_request_peak_map(
    c: &mut Cpu,
    this: u64,
    peak: u64,
    slot: u64,
    param: u64,
) -> Flow {
    let name = c.lw(((peak as u32) << 2).wrapping_add(PEAK_TABLE)) as u32;
    let text = sprintf_guest_format(
        c,
        NAME_FORMAT,
        &[Arg::GuestStr(name), Arg::GuestStr(NAME_SUFFIX)],
    );
    store_entry_name(c, this, slot, &text);
    queue_request(c, this, slot, param);
    Ok(())
}

/// `cFEAsyncManager_RequestSessionTexture(this, session, slot, param)` (0x1a37f8): nothing for a
/// negative session index. Otherwise the session's name from the back end's interface 0xa, and
/// the entry's name `"%s%s%s"` of `"|"`, that name and `".ssh"`; then the parameter and the
/// queued state.
pub fn fe_async_manager_request_session_texture(
    c: &mut Cpu,
    this: u64,
    session: u64,
    slot: u64,
    param: u64,
) -> Flow {
    if (session as i64) < 0 {
        return Ok(());
    }
    // The first call still carries the incoming registers.
    let be = call(c, GET_BE, &[this, session, slot, param])?;
    let interface = call(c, BE_INTERFACE, &[be, 0xa])?;
    let name = call(c, SESSION_NAME, &[interface, session])?;
    let text = sprintf_guest_format(
        c,
        SESSION_FORMAT,
        &[
            Arg::GuestStr(SESSION_PREFIX),
            Arg::GuestStr(name as u32),
            Arg::GuestStr(NAME_SUFFIX),
        ],
    );
    store_entry_name(c, this, slot, &text);
    queue_request(c, this, slot, param);
    Ok(())
}

/// `cFEAsyncManager_Cancel(this, slot)`: drop a queued or running request, or schedule the
/// expiry of a finished one.
pub fn fe_async_manager_cancel(c: &mut Cpu, this: u64, slot: u64) -> Flow {
    if fe_async_manager_get_state(c, this, slot) == 1 {
        fe_async_manager_set_state(c, this, slot, 0);
        return Ok(());
    }
    if fe_async_manager_get_state(c, this, slot) == 2 {
        let handle = read_entry_word(c, this, slot, EntryWord::Handle);
        call(c, ASYNC_RELEASE, &[sx(handle), 0, 0])?;
        // Unregister can finish the request: the old body reads data again before freeing it.
        let data = read_entry_word(c, this, slot, EntryWord::Data);
        if data != 0 {
            call(c, FREE, &[sx(data)])?;
        }
        write_entry_word(c, this, slot, EntryWord::Data, 0);
        fe_async_manager_set_state(c, this, slot, 0);
        return Ok(());
    }
    if fe_async_manager_get_state(c, this, slot) == 3 {
        let engine = c.lw(global(c, ENGINE_GP));
        let now = vcall(c, engine, ENGINE_TABLE, ENGINE_NOW, &[])?;
        write_entry_word(
            c,
            this,
            slot,
            EntryWord::Expiry,
            (now as u32).wrapping_add(0xe),
        );
        fe_async_manager_set_state(c, this, slot, 0);
    }
    Ok(())
}

/// `cFEAsyncManager_GetState(this, slot)`.
pub fn fe_async_manager_get_state(c: &mut Cpu, this: u64, slot: u64) -> u64 {
    sx(read_entry_word(c, this, slot, EntryWord::State))
}

/// `cFEAsyncManager_SetState(this, slot, state)`.
pub fn fe_async_manager_set_state(c: &mut Cpu, this: u64, slot: u64, state: u64) {
    write_entry_word(c, this, slot, EntryWord::State, state as u32);
}

/// The entry is past its expiry time: with the engine's clock at `gp - 0x854`.
fn expired(c: &mut Cpu, entry: u32) -> Result<bool, Unwound> {
    let engine = c.lw(global(c, ENGINE_GP));
    let now = vcall(c, engine, ENGINE_TABLE, ENGINE_NOW, &[])?;
    let expiry = c.read_object::<FeAsyncEntry, _>(entry, |e| e.expiry);
    Ok(i64::from(expiry) < (now as i64))
}

/// `cFEAsyncManager_Update(this)`: per entry, expire idle data, start due loads and collect
/// finished ones.
pub fn fe_async_manager_update(c: &mut Cpu, this: u64) -> Flow {
    for index in 0..entry::COUNT {
        let slot = index as u64;
        let entry = at(this, index * entry::STRIDE);
        let idle = fe_async_manager_get_state(c, this, slot) == 0
            || fe_async_manager_get_state(c, this, slot) == 1;
        if idle && expired(c, entry)? {
            let (data, texture_id) =
                c.read_object::<FeAsyncEntry, _>(entry, |e| (e.data, e.texture_id));
            if data != 0 {
                let engine = c.lw(global(c, ENGINE_GP));
                vcall(
                    c,
                    engine,
                    ENGINE_TABLE,
                    ENGINE_RELEASE,
                    &[sx(texture_id as u32)],
                )?;
                // The virtual release can retire the request, so data is read again for free.
                let data = c.read_object::<FeAsyncEntry, _>(entry, |e| e.data);
                if data != 0 {
                    call(c, FREE, &[sx(data)])?;
                }
                let e = c.object::<FeAsyncEntry>(entry);
                e.data = 0;
                e.expiry = 0;
                e.texture_id = -1;
            }
        }
        if fe_async_manager_get_state(c, this, slot) == 1 && expired(c, entry)? {
            fe_async_manager_load_slot(c, this, slot)?;
        }
        if fe_async_manager_get_state(c, this, slot) == 2 {
            let handle = c.read_object::<FeAsyncEntry, _>(entry, |e| e.handle);
            if call(c, ASYNC_IS_DONE, &[sx(handle as u32)])? == 1 {
                fe_async_manager_set_state(c, this, slot, 3);
                let handle = c.read_object::<FeAsyncEntry, _>(entry, |e| e.handle);
                call(c, ASYNC_RELEASE, &[sx(handle as u32), 0, 0])?;
                let engine = c.lw(global(c, ENGINE_GP));
                let data = c.read_object::<FeAsyncEntry, _>(entry, |e| e.data);
                let (receiver, target) = vslot(c, engine, ENGINE_TABLE, ENGINE_LOAD);
                let name = c.lw(at(sx(data), 0x14));
                let id = call(
                    c,
                    target,
                    &[
                        receiver,
                        sx(at(sx(data), 0).wrapping_add(name as u32)),
                        LOAD_TAG as u64,
                        0,
                        0,
                        u64::MAX,
                    ],
                )?;
                c.object::<FeAsyncEntry>(entry).texture_id = id as i32;
            }
        }
    }
    Ok(())
}

/// `cFEAsyncManager_FindFreeSlot(this)`: the first idle entry, or -1.
pub fn fe_async_manager_find_free_slot(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    for slot in 0..entry::COUNT as u64 {
        if fe_async_manager_get_state(c, this, slot) == 0 {
            return Ok(slot);
        }
    }
    Ok(u64::MAX)
}

/// `cFEAsyncManager_FreeAll(this)`: release every entry's data and reset its id and expiry.
pub fn fe_async_manager_free_all(c: &mut Cpu, this: u64) -> Flow {
    for index in 0..entry::COUNT {
        let entry = at(this, index * entry::STRIDE);
        if c.read_object::<FeAsyncEntry, _>(entry, |e| e.data) == 0 {
            continue;
        }
        let engine = c.lw(global(c, ENGINE_GP));
        let texture_id = c.read_object::<FeAsyncEntry, _>(entry, |e| e.texture_id);
        vcall(
            c,
            engine,
            ENGINE_TABLE,
            ENGINE_RELEASE,
            &[sx(texture_id as u32)],
        )?;
        let data = c.read_object::<FeAsyncEntry, _>(entry, |e| e.data);
        if data != 0 {
            call(c, FREE, &[sx(data)])?;
        }
        let e = c.object::<FeAsyncEntry>(entry);
        e.data = 0;
        e.expiry = 0;
        e.texture_id = -1;
    }
    Ok(())
}

/// `cFEAsyncManager_LoadSlot(this, slot)` (`LoadDataFile`): allocate the 0x109a0-byte buffer and
/// start the (asynchronous or immediate) read.
pub fn fe_async_manager_load_slot(c: &mut Cpu, this: u64, slot: u64) -> Flow {
    let entry = entry_at(this, slot);
    write_entry_word(c, this, slot, EntryWord::Size, LOAD_BUFFER_SIZE);
    let buffer = call(
        c,
        NEW_BUFFER,
        &[
            LOAD_BUFFER_SIZE as u64,
            LOAD_BUFFER_NAME as u64,
            0x2500_0000,
            0,
        ],
    )?;
    write_entry_word(c, this, slot, EntryWord::Data, buffer as u32);
    fe_async_manager_set_state(c, this, slot, 2);
    // The AsyncFile callees read the filename (the entry's `name`, at its own address) as a C
    // string: the calls see it through a peek of the name.
    if read_entry_word(c, this, slot, EntryWord::Param) != 0 {
        fe_async_manager_set_state(c, this, slot, 2);
        let data = read_entry_word(c, this, slot, EntryWord::Data);
        let size = read_entry_word(c, this, slot, EntryWord::Size);
        let handle = c.peek_span(entry, NAME_LEN, |c| {
            call(c, ASYNC_LOAD_INTO, &[sx(entry), sx(data), sx(size)])
        })?;
        write_entry_word(c, this, slot, EntryWord::Handle, handle as u32);
    } else {
        let data = read_entry_word(c, this, slot, EntryWord::Data);
        let size = read_entry_word(c, this, slot, EntryWord::Size);
        c.peek_span(entry, NAME_LEN, |c| {
            call(c, ASYNC_LOAD_SYNC, &[sx(entry), sx(data), sx(size)])
        })?;
        fe_async_manager_set_state(c, this, slot, 3);
    }
    Ok(())
}

pub fn fe_async_manager_request_texture_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_request_texture_a_entry)
}

fn fe_async_manager_request_texture_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    let param = a.d(2);
    fe_async_manager_request_texture(c, this, slot, param)?;
    Ok(Out::VOID)
}

pub fn fe_async_manager_request_peak_map_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_request_peak_map_a_entry)
}

fn fe_async_manager_request_peak_map_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let peak = a.d(1);
    let slot = a.d(2);
    let param = a.d(3);
    fe_async_manager_request_peak_map(c, this, peak, slot, param)?;
    Ok(Out::VOID)
}

pub fn fe_async_manager_request_session_texture_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_request_session_texture_a_entry)
}

fn fe_async_manager_request_session_texture_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let session = a.d(1);
    let slot = a.d(2);
    let param = a.d(3);
    fe_async_manager_request_session_texture(c, this, session, slot, param)?;
    Ok(Out::VOID)
}

pub fn fe_async_manager_cancel_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_cancel_a_entry)
}

fn fe_async_manager_cancel_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    fe_async_manager_cancel(c, this, slot)?;
    Ok(Out::VOID)
}

pub fn fe_async_manager_get_state_a(c: &mut Cpu) {
    let (this, slot) = (abi::arg64(c, 0), abi::arg64(c, 1));
    c.g[V0][0] = fe_async_manager_get_state(c, this, slot);
    abi::ret(c);
}
pub fn fe_async_manager_set_state_a(c: &mut Cpu) {
    let (this, slot, state) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    fe_async_manager_set_state(c, this, slot, state);
    abi::ret(c);
}
pub fn fe_async_manager_update_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_update_a_entry)
}

fn fe_async_manager_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fe_async_manager_update(c, this)?;
    Ok(Out::VOID)
}

pub fn fe_async_manager_find_free_slot_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_find_free_slot_a_entry)
}

fn fe_async_manager_find_free_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_async_manager_find_free_slot(c, this)?))
}

pub fn fe_async_manager_free_all_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_free_all_a_entry)
}

fn fe_async_manager_free_all_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    fe_async_manager_free_all(c, this)?;
    Ok(Out::VOID)
}

pub fn fe_async_manager_load_slot_a(c: &mut Cpu) {
    adapt(c, fe_async_manager_load_slot_a_entry)
}

fn fe_async_manager_load_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    fe_async_manager_load_slot(c, this, slot)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// cFEStateNetConfig.

/// Fields of the state object (`this`).
mod net {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const F6A8: u32 = 0x6a8;
    pub const LIST: u32 = 0x6d0;
    pub const F6D4: u32 = 0x6d4;
    pub const F6D8: u32 = 0x6d8;
    pub const F6DC: u32 = 0x6dc;
    pub const RETRIES: u32 = 0x6e0;
    pub const F6E4: u32 = 0x6e4;
    pub const F6E8: u32 = 0x6e8;
    pub const F6EC: u32 = 0x6ec;
    pub const F6F4: u32 = 0x6f4;
    pub const F6F8: u32 = 0x6f8;
    pub const F6FC: u32 = 0x6fc;
    pub const F700: u32 = 0x700;
    pub const BUFFER_704: u32 = 0x704;
    pub const STATE: u32 = 0x708;
    pub const ERROR: u32 = 0x70c;
    pub const BUFFER_710: u32 = 0x710;
    pub const BUFFER_714: u32 = 0x714;
    pub const BUFFER_718: u32 = 0x718;
    pub const TEXT: u32 = 0x71c;
}

/// The network connection object (`D_004A1B78`) and the card-scan toggle (`D_004A1B80`).
const NET_CONN_GP: i32 = -0x1578;
const NET_TOGGLE_GP: i32 = -0x1570;
/// The string table owner (`D_004A28A8`) with the localisation object at +0x8c.
const STRINGS_GP: i32 = -0x848;
const POPUP_OWNER_GP: i32 = -0x204;
const NET_SLOT_UPDATE: u32 = 0x18;
const NET_SLOT_IDLE_QUERY: u32 = 0x58;
const NET_SLOT_ACTION: u32 = 0x28;
const NET_SLOT_V53: u32 = 0x1a8;
const NET_SLOT_V55: u32 = 0x1b8;
const NET_VTABLE: u32 = 0x0046_8b00;
const NET_KIND: u32 = 0x31;

const UI_STATE_CTOR: u32 = 0x001a_8500;
const UI_STATE_DTOR: u32 = 0x001a_85d0;
const UI_STATE_UPDATE: u32 = 0x001a_8770;
const NET_INSTANCE: u32 = 0x002c_22c8;
const NET_RELEASE: u32 = 0x002c_2300;
const NET_START: u32 = 0x002c_67e8;
const HASH: u32 = 0x0031_7670;
const ADD_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const POPUP_BUILD: u32 = 0x001a_9c50;
const POPUP_SHOW: u32 = 0x001a_9bc0;
const POPUP_SET_HASH: u32 = 0x001c_57c0;
const STRING_FORMAT: u32 = 0x002c_26d0;
const NET_LIST_VISIBLE: u32 = 0x001b_5068;
const NET_ERROR_POPUP: u32 = 0x001b_4888;
const NET_LOAD_ERROR: u32 = 0x001b_4fa0;
const NET_LOAD_LIST: u32 = 0x001b_4cd8;
const NET_START_CARD_SCAN: u32 = 0x001b_5268;
const NET_SCAN_NEXT_CARD: u32 = 0x001b_4470;
const NET_CHECK_CARD: u32 = 0x001b_43a8;
const NET_START_CONNECT: u32 = 0x001b_45e8;
const NET_CHECKING_POPUP: u32 = 0x001b_47c0;
const UI_STATE_SHUTDOWN: u32 = 0x0039_e4a0;
const UI_STACK_POP: u32 = 0x0039_f698;
const SCREEN_INIT_A: u32 = 0x0025_6c50;
const CURRENT_ENGINE: u32 = 0x0028_b180;
const ENGINE_ENTER: u32 = 0x0028_fc38;
const ENGINE_LEAVE: u32 = 0x0028_fc58;
const POPUP_MANAGER: u32 = 0x0025_91b8;
const POPUP_MANAGER_SET: u32 = 0x0026_36a8;

fn net_conn(c: &mut Cpu) -> u64 {
    c.lw(global(c, NET_CONN_GP))
}

/// A parameterless virtual query of the network connection object.
fn net_query(c: &mut Cpu, slot: u32) -> Result<u64, Unwound> {
    let conn = net_conn(c);
    vcall(c, conn, 0, slot, &[])
}

/// `cFEStateNetConfig_ctor(this, ui)`.
pub fn net_config_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, UI_STATE_CTOR, &[this, ui, 0])?;
    for field in [
        net::LIST,
        net::F6D4,
        net::F6D8,
        net::F6E4,
        net::F6E8,
        net::F6F4,
        net::F6F8,
        net::F6FC,
        net::F700,
        net::BUFFER_704,
        net::STATE,
        net::BUFFER_710,
        net::BUFFER_714,
        net::BUFFER_718,
        net::F6A8,
    ] {
        wr(c, this, field, 0);
    }
    wr(c, this, net::VTABLE, sx(NET_VTABLE));
    wr(c, this, net::KIND, NET_KIND as u64);
    let conn = call(c, NET_INSTANCE, &[])?;
    let table = rd(c, conn, 0);
    c.sw(global(c, NET_CONN_GP), conn);
    let delta = c.lh(at(table, 0x10));
    let target = c.lw(at(table, 0x14)) as u32;
    call(c, target, &[sx((conn as u32).wrapping_add(delta as u32))])?;
    wr(c, this, net::RETRIES, u64::MAX);
    Ok(this)
}

/// `cFEStateNetConfig_dtor(this, flags)`: free the buffers and the connection, run the base.
pub fn net_config_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, net::VTABLE, sx(NET_VTABLE));
    for field in [
        net::BUFFER_710,
        net::BUFFER_714,
        net::BUFFER_718,
        net::BUFFER_704,
    ] {
        let buffer = rd(c, this, field);
        if buffer != 0 {
            call(c, FREE, &[buffer])?;
            wr(c, this, field, 0);
        }
    }
    let conn = net_conn(c);
    if conn != 0 {
        call(c, NET_RELEASE, &[conn])?;
        c.sw(global(c, NET_CONN_GP), 0);
    }
    call(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateNetConfig_Init(this)`: add the screen and start the card scan.
pub fn net_config_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, net::ENGINE);
    let hash = call(c, HASH, &[0x0046_3ed0])?;
    let screen = call(c, ADD_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, net::SCREEN, screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    if c.lw(global(c, POPUP_OWNER_GP)) != 0 {
        call(c, SCREEN_INIT_A, &[])?;
    }
    call(c, NET_START_CARD_SCAN, &[this, 0])?;
    let current = call(c, CURRENT_ENGINE, &[])?;
    call(c, ENGINE_ENTER, &[current])?;
    Ok(())
}

/// `cFEStateNetConfig_Shutdown(this)`. The old body calls the base shutdown first, so the
/// incoming `a1..a3` reach it unchanged; they are forwarded whole (the base shutdown reaches
/// virtual deletes of list nodes, which the argument audit cannot bound).
pub fn net_config_shutdown(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> Flow {
    call(c, UI_STATE_SHUTDOWN, &[this, a1, a2, a3])?;
    let current = call(c, CURRENT_ENGINE, &[])?;
    call(c, ENGINE_LEAVE, &[current])?;
    Ok(())
}

/// `cFEStateNetConfig_SetState6(this)`.
pub fn net_config_set_state6(c: &mut Cpu, this: u64) {
    wr(c, this, net::STATE, 6);
}

/// The idle step of the connection state machine (state 0, also the tail of state 5): while the
/// connection is quiet, run its action slot with the toggle.
fn net_idle_step(c: &mut Cpu) -> Flow {
    if net_query(c, NET_SLOT_IDLE_QUERY)? == 0 {
        let conn = net_conn(c);
        let toggle = c.lw(global(c, NET_TOGGLE_GP));
        vcall(c, conn, 0, NET_SLOT_ACTION, &[toggle])?;
    }
    Ok(())
}

/// State 2 and 7: start the connection once it is quiet, then advance to `next`.
fn net_start_step(c: &mut Cpu, this: u64, next: u64) -> Flow {
    if net_query(c, NET_SLOT_IDLE_QUERY)? == 0 {
        let conn = net_conn(c);
        let toggle = c.lw(global(c, NET_TOGGLE_GP));
        call(c, NET_START, &[conn, toggle])?;
        wr(c, this, net::STATE, next);
    }
    Ok(())
}

/// `cFEStateNetConfig_Update(this)`: the connection state machine.
pub fn net_config_update(c: &mut Cpu, this: u64) -> Flow {
    let conn = net_conn(c);
    if conn != 0 {
        vcall(c, conn, 0, NET_SLOT_UPDATE, &[])?;
    }
    let state = rd(c, this, net::STATE);
    if state < 9 {
        match state {
            0 => net_idle_step(c)?,
            1 => wr(c, this, net::STATE, 2),
            2 => net_start_step(c, this, 3)?,
            3 => {
                if net_query(c, NET_SLOT_IDLE_QUERY)? == 0 {
                    call(c, NET_SCAN_NEXT_CARD, &[this])?;
                }
            }
            4 => {
                call(c, NET_CHECK_CARD, &[this])?;
            }
            5 => {
                let retries = rd(c, this, net::RETRIES);
                wr(c, this, net::RETRIES, sx((retries as u32).wrapping_sub(1)));
                if (retries as i64) >= 0 {
                    net_idle_step(c)?;
                } else {
                    if net_query(c, NET_SLOT_V53)? == 0 {
                        call(c, NET_LIST_VISIBLE, &[this, u64::MAX])?;
                        let toggle = c.lw(global(c, NET_TOGGLE_GP));
                        call(c, NET_ERROR_POPUP, &[this, 0x842, 0x18, toggle])?;
                    } else {
                        let engine = rd(c, this, net::ENGINE);
                        call(c, UI_STACK_POP, &[sx((engine as u32).wrapping_add(0x18))])?;
                    }
                    wr(c, this, net::STATE, 0);
                }
            }
            6 => wr(c, this, net::STATE, 7),
            7 => net_start_step(c, this, 8)?,
            _ => {
                if net_query(c, NET_SLOT_IDLE_QUERY)? == 0 {
                    call(c, NET_START_CONNECT, &[this])?;
                }
            }
        }
    }
    call(c, UI_STATE_UPDATE, &[this])?;
    Ok(())
}

/// The error popup the scan states show: reset the state, hide the list, show `(code, kind)`.
fn net_scan_error(c: &mut Cpu, this: u64, code: u64, kind: u64, arg: u64) -> Flow {
    call(c, NET_LIST_VISIBLE, &[this, u64::MAX])?;
    call(c, NET_ERROR_POPUP, &[this, code, kind, arg])?;
    Ok(())
}

/// `cFEStateNetConfig_CheckCard(this)`.
pub fn net_config_check_card(c: &mut Cpu, this: u64) -> Flow {
    let present = net_query(c, NET_SLOT_V53)?;
    let ready = net_query(c, NET_SLOT_V55)?;
    if ready == 0 {
        wr(c, this, net::STATE, 0);
        return net_scan_error(c, this, 0x840, 0x14, u64::MAX);
    }
    if present != 0 {
        call(c, NET_LOAD_LIST, &[this])?;
        return Ok(());
    }
    wr(c, this, net::STATE, 0);
    net_scan_error(c, this, 0x840, 2, u64::MAX)
}

/// The scan toggle's next value: `(k + 1) % 2` with C remainder semantics.
fn next_toggle(toggle: u64) -> u64 {
    sx(((toggle as i32).wrapping_add(1) % 2) as u32)
}

/// `cFEStateNetConfig_ScanNextCard(this)`.
pub fn net_config_scan_next_card(c: &mut Cpu, this: u64) -> Flow {
    if net_query(c, NET_SLOT_V53)? == 0 {
        let toggle = c.lw(global(c, NET_TOGGLE_GP));
        if toggle == 0 {
            c.sw(global(c, NET_TOGGLE_GP), 1);
            call(c, NET_CHECKING_POPUP, &[this, 2])?;
            wr(c, this, net::STATE, 2);
            return Ok(());
        }
        let error = rd(c, this, net::ERROR);
        wr(c, this, net::STATE, 0);
        if error != 1 {
            c.sw(global(c, NET_TOGGLE_GP), next_toggle(toggle));
            call(c, NET_LOAD_ERROR, &[this, error])?;
            return Ok(());
        }
        return net_scan_error(c, this, 0x840, 2, u64::MAX);
    }
    if net_query(c, NET_SLOT_V55)? != 0 {
        wr(c, this, net::STATE, 4);
        return Ok(());
    }
    let toggle = c.lw(global(c, NET_TOGGLE_GP));
    if toggle == 0 {
        wr(c, this, net::ERROR, (-200i64) as u64);
        c.sw(global(c, NET_TOGGLE_GP), 1);
        call(c, NET_CHECKING_POPUP, &[this, 2])?;
        wr(c, this, net::STATE, 2);
        return Ok(());
    }
    let error = rd(c, this, net::ERROR);
    wr(c, this, net::STATE, 0);
    if error != 1 {
        c.sw(global(c, NET_TOGGLE_GP), next_toggle(toggle));
        call(c, NET_LOAD_ERROR, &[this, error])?;
    } else {
        call(c, NET_ERROR_POPUP, &[this, 0x841, 0x14, 1])?;
    }
    call(c, NET_LIST_VISIBLE, &[this, u64::MAX])?;
    Ok(())
}

/// The localised string `name` of the string owner at `gp - 0x848` (`owner[0x8c]`, slot 4 of
/// its table at +4). The table and the adjustment are read before the hash call, the target
/// after it, as in the old body.
fn localised(c: &mut Cpu, name: u32) -> Result<u64, Unwound> {
    let owner = c.lw(global(c, STRINGS_GP));
    let strings = rd(c, owner, 0x8c);
    let table = rd(c, strings, 4) as u32;
    let delta = c.lh(table.wrapping_add(0x20));
    let receiver = sx((strings as u32).wrapping_add(delta as u32));
    let hash = call(c, HASH, &[name as u64])?;
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    call(c, target, &[receiver, hash])
}

/// `cFEStateNetConfig_StartConnect(this)`: confirm popup, or the failure popup when the
/// connection is not quiet.
pub fn net_config_start_connect(c: &mut Cpu, this: u64) -> Flow {
    if net_query(c, NET_SLOT_V53)? == 0 {
        wr(c, this, net::STATE, 0);
        call(c, NET_LIST_VISIBLE, &[this, u64::MAX])?;
        let text = sx(at(this, net::TEXT));
        let popup = call(c, POPUP_BUILD, &[this])?;
        // The owner and its string slot are read again for the second string, as the old body
        // did, after the first one's hash and lookup calls.
        let first = localised(c, 0x0046_3f08)?;
        let second = localised(c, 0x0046_3f20)?;
        let toggle = c.lw(global(c, NET_TOGGLE_GP));
        call(
            c,
            STRING_FORMAT,
            &[text, second, sx((toggle as u32).wrapping_add(1)), first],
        )?;
        wr(c, popup, 0xc4, text);
        wr(c, popup, 0xbc, 1);
        wr(c, popup, 0xc0, 1);
        let hash = call(c, HASH, &[0x0045_f7e0])?;
        call(c, POPUP_SET_HASH, &[sx(at(popup, 0xbc)), 0, hash])?;
        wr(c, popup, 0x164, 0);
        wr(c, popup, 0x150, 0x843);
        call(c, POPUP_SHOW, &[this, popup])?;
    } else {
        let popup = call(c, POPUP_BUILD, &[this])?;
        wr(c, popup, 0xbc, 1);
        let hash = call(c, HASH, &[0x0046_3f38])?;
        wr(c, popup, 0xc0, 3);
        wr(c, popup, 0x150, 0x80e);
        wr(c, popup, 0xc4, hash);
        let hash = call(c, HASH, &[0x0046_2c88])?;
        call(c, POPUP_SET_HASH, &[sx(at(popup, 0xbc)), 0, hash])?;
        call(c, POPUP_SHOW, &[this, popup])?;
        let manager = call(c, POPUP_MANAGER, &[])?;
        let list = rd(c, this, net::LIST);
        call(c, POPUP_MANAGER_SET, &[manager, list])?;
        wr(c, this, net::STATE, 0);
    }
    Ok(())
}

pub fn net_config_ctor_a(c: &mut Cpu) {
    adapt(c, net_config_ctor_a_entry)
}

fn net_config_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(net_config_ctor(c, this, ui)?))
}

pub fn net_config_dtor_a(c: &mut Cpu) {
    adapt(c, net_config_dtor_a_entry)
}

fn net_config_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    net_config_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn net_config_init_a(c: &mut Cpu) {
    adapt(c, net_config_init_a_entry)
}

fn net_config_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_init(c, this)?;
    Ok(Out::VOID)
}

pub fn net_config_shutdown_a(c: &mut Cpu) {
    adapt(c, net_config_shutdown_a_entry)
}

fn net_config_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    net_config_shutdown(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

pub fn net_config_set_state6_a(c: &mut Cpu) {
    adapt(c, net_config_set_state6_a_entry)
}

fn net_config_set_state6_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_set_state6(c, this);
    Ok(Out::VOID)
}
pub fn net_config_update_a(c: &mut Cpu) {
    adapt(c, net_config_update_a_entry)
}

fn net_config_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_update(c, this)?;
    Ok(Out::VOID)
}

pub fn net_config_check_card_a(c: &mut Cpu) {
    adapt(c, net_config_check_card_a_entry)
}

fn net_config_check_card_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_check_card(c, this)?;
    Ok(Out::VOID)
}

pub fn net_config_scan_next_card_a(c: &mut Cpu) {
    adapt(c, net_config_scan_next_card_a_entry)
}

fn net_config_scan_next_card_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_scan_next_card(c, this)?;
    Ok(Out::VOID)
}

pub fn net_config_start_connect_a(c: &mut Cpu) {
    adapt(c, net_config_start_connect_a_entry)
}

fn net_config_start_connect_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_start_connect(c, this)?;
    Ok(Out::VOID)
}

/// The `"%d"` format (`D_004A12C0`) of the card number, an ASCII string.
const CHECKING_CARD_NUMBER_FORMAT: u32 = 0x004a_12c0;
/// `"kT_MEMFECheckingCardPS2"` (`D_00463F58`): the localised line, a wide format with one `%s`.
const CHECKING_CARD_LINE: u32 = 0x0046_3f58;
const CHECKING_CARD_POPUP_ID: u64 = 0x83f;

/// `cFEStateNetConfig_ShowCheckingCardPopup(this, name)` (0x1b47c0): format the card number
/// (`name`, `"%d"`) into a Rust value, put it into the localised "checking card" line and write
/// that into the state's wide text buffer (`this + 0x71c`, which the popup keeps a pointer to),
/// then show the 0x83f popup. Both formatting steps are the owned UTF-16 formatter: the old
/// private 0x20-byte stack buffer between them is a `Vec<u16>`.
pub fn net_config_show_checking_card_popup(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let mut number_format = Vec::new();
    loop {
        let byte = c.lbu(CHECKING_CARD_NUMBER_FORMAT + number_format.len() as u32) as u8;
        if byte == 0 {
            break;
        }
        number_format.push(byte);
    }
    let Ok(number) = ustr_sprintf_ascii_checked(&number_format, &[WArg::Int(name as u32)]) else {
        c.fatal(
            NET_CHECKING_POPUP,
            "ShowCheckingCardPopup: card number format fault",
        );
        return Ok(());
    };
    let line = localised(c, CHECKING_CARD_LINE)?;
    let text = ustr_sprintf_guest_format(c, line as u32, &[WArg::Wide(Some(number.as_slice()))]);
    let text_address = at(this, net::TEXT);
    for (k, &unit) in text.iter().enumerate() {
        c.sh(text_address.wrapping_add(2 * k as u32), u64::from(unit));
    }
    c.sh(text_address.wrapping_add(2 * text.len() as u32), 0);

    let popup = call(c, POPUP_BUILD, &[this])?;
    wr(c, popup, 0xc4, sx(text_address));
    wr(c, popup, 0x154, 1);
    wr(c, popup, 0x150, CHECKING_CARD_POPUP_ID);
    wr(c, popup, 0xbc, 0);
    wr(c, popup, 0xc0, 1);
    wr(c, popup, 0x164, 0);
    wr(c, popup, 0x168, 0);
    call(c, POPUP_SHOW, &[this, popup])?;
    Ok(())
}
pub fn net_config_show_checking_card_popup_a(c: &mut Cpu) {
    adapt(c, net_config_show_checking_card_popup_a_entry)
}

fn net_config_show_checking_card_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    net_config_show_checking_card_popup(c, this, name)?;
    Ok(Out::VOID)
}

const BASE_POPUP_EVENT: u32 = 0x001a_97b8;
const MENU_SET_SELECTED: u32 = 0x0039_b960;
const WIDGET_RESET: u32 = 0x0039_a670;
const MENU_SET_COUNT: u32 = 0x001d_a528;
const MENU_SET_TITLE: u32 = 0x001d_a530;
const MENU_SET_ITEM: u32 = 0x001d_a510;
const ALLOC: u32 = 0x0031_7d70;
const POPUP_SESSION: u32 = 0x001b_6288;
const POPUP_PUSH: u32 = 0x0039_f290;
const SESSION_GP: i32 = 0x238;
const SESSION_OWNER_GP: i32 = -0xc8;
const SESSION_CREATE: u32 = 0x0026_0f80;
const SESSION_BUSY: u32 = 0x0026_1460;
const SESSION_CLOSE: u32 = 0x0026_13c8;
const SESSION_RELEASE: u32 = 0x0026_1408;
const OWNER_RESET: u32 = 0x0025_b800;
const POPUP_LOCK: u32 = 0x0026_36f0;
const WIDGET_SET_STATIC: u32 = 0x40;
const WIDGET_SET_VISIBLE: u32 = 0x48;
const WIDGET_SET_ENABLED: u32 = 0x30;
const WIDGET_SET_COLOUR: u32 = 0x58;
const WIDGET_ACTIVATE: u32 = 0xc0;
const COLOUR_ERROR: u64 = 0x004c_66c8;

/// A virtual call on a widget (its table pointer is at +8).
fn widget_call(c: &mut Cpu, widget: u64, slot: u32, argument: u64) -> Result<u64, Unwound> {
    vcall(c, widget, 8, slot, &[argument])
}

/// `cFEStateNetConfig_OnPopupEventPassthrough(this, popup, kind)`: every kind goes to the base.
pub fn net_config_on_popup_event_passthrough(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    call(c, BASE_POPUP_EVENT, &[this, popup, kind])
}

/// `cFEStateNetConfig_OnRetryPopupEvent(this, popup, kind)`: the retry choice restarts the scan.
/// The incoming `a3` (the old body never touches it) reaches the checking-popup builder, whose
/// message formatting the argument audit cannot bound, so it is forwarded whole.
pub fn net_config_on_retry_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
    a3: u64,
) -> Result<u64, Unwound> {
    if kind != 0xf {
        return call(c, BASE_POPUP_EVENT, &[this, popup, kind]);
    }
    c.sw(global(c, NET_TOGGLE_GP), 0);
    wr(c, this, net::ERROR, 1);
    let result = call(c, NET_CHECKING_POPUP, &[this, 1, kind, a3])?;
    wr(c, this, net::STATE, 1);
    Ok(result)
}

/// `cFEStateNetConfig_HandleLoadError(this, error)`: the popup for a card/config load error,
/// then back to the list.
pub fn net_config_handle_load_error(c: &mut Cpu, this: u64, error: u64) -> Flow {
    let code = error as i64;
    if code == -15 {
        call(c, NET_ERROR_POPUP, &[this, 0x841, 6, u64::MAX])?;
    } else if code < -14 {
        if code == -200 {
            call(c, NET_ERROR_POPUP, &[this, 0x841, 0x14, 0])?;
        } else if code >= -21 {
            let toggle = c.lw(global(c, NET_TOGGLE_GP));
            call(c, NET_ERROR_POPUP, &[this, 0x842, 0x18, toggle])?;
        }
    } else if code < 0 {
        let toggle = c.lw(global(c, NET_TOGGLE_GP));
        call(c, NET_ERROR_POPUP, &[this, 0x842, 0x18, toggle])?;
    } else if code == 0 {
        let engine = rd(c, this, net::ENGINE);
        call(c, UI_STACK_POP, &[sx((engine as u32).wrapping_add(0x18))])?;
    }
    call(c, NET_LIST_VISIBLE, &[this, u64::MAX])?;
    Ok(())
}

/// `cFEStateNetConfig_SetListVisible(this, mode)`: `mode <= 0` hides the list and shows the
/// message line, anything else the opposite.
pub fn net_config_set_list_visible(c: &mut Cpu, this: u64, mode: u64) -> Flow {
    if (mode as i64) > 0 {
        for (field, slot, argument) in [
            (net::F6EC, WIDGET_SET_STATIC, 0),
            (net::F6E8, WIDGET_SET_STATIC, 0),
            (net::F6E4, WIDGET_SET_STATIC, 0),
            (net::F6E8, WIDGET_SET_VISIBLE, 1),
            (net::F6E4, WIDGET_SET_VISIBLE, 1),
            (net::F6F8, WIDGET_SET_VISIBLE, 1),
            (net::F6FC, WIDGET_SET_VISIBLE, 0),
        ] {
            let widget = rd(c, this, field);
            widget_call(c, widget, slot, argument)?;
        }
        let menu = rd(c, this, net::F6F4);
        call(c, MENU_SET_SELECTED, &[menu, 1])?;
        return Ok(());
    }
    for field in [net::F6E4, net::F6E8] {
        let widget = rd(c, this, field);
        call(c, WIDGET_RESET, &[widget])?;
    }
    for (field, slot, argument) in [
        (net::F6E8, WIDGET_SET_STATIC, 1),
        (net::F6E4, WIDGET_SET_STATIC, 1),
        (net::F6EC, WIDGET_SET_STATIC, 1),
        (net::F6E8, WIDGET_SET_VISIBLE, 0),
        (net::F6E4, WIDGET_SET_VISIBLE, 0),
        (net::F6F8, WIDGET_SET_VISIBLE, 0),
        (net::F6FC, WIDGET_SET_VISIBLE, 1),
        (net::F6FC, WIDGET_SET_COLOUR, COLOUR_ERROR),
    ] {
        let widget = rd(c, this, field);
        widget_call(c, widget, slot, argument)?;
    }
    let menu = rd(c, this, net::F6F4);
    call(c, MENU_SET_SELECTED, &[menu, 0])?;
    Ok(())
}

/// `cFEStateNetConfig_StartCardScan(this)`.
pub fn net_config_start_card_scan(c: &mut Cpu, this: u64) -> Flow {
    let menu = rd(c, this, net::F6F4);
    call(c, MENU_SET_SELECTED, &[menu, 0])?;
    c.sw(global(c, NET_TOGGLE_GP), 0);
    let widget = rd(c, this, net::F6E4);
    wr(c, this, net::ERROR, 1);
    call(c, WIDGET_RESET, &[widget])?;
    let widget = rd(c, this, net::F6E8);
    call(c, WIDGET_RESET, &[widget])?;
    call(c, NET_CHECKING_POPUP, &[this, 1])?;
    wr(c, this, net::STATE, 1);
    Ok(())
}

/// `cFEStateNetConfig_OnWidgetCreated(this, item)`: bind the screen's widgets by name hash.
pub fn net_config_on_widget_created(c: &mut Cpu, this: u64, item: u64) -> Flow {
    const NAMES: [u32; 10] = [
        0x0046_3f98,
        0x0046_1520,
        0x0046_3fb0,
        0x0046_3fc0,
        0x0046_3f88,
        0x0046_3fd8,
        0x0046_3ff0,
        0x0046_4000,
        0x0046_4010,
        0x0046_4020,
    ];
    for (index, name) in NAMES.into_iter().enumerate() {
        let id = rd(c, item, 0x38);
        let hash = call(c, HASH, &[name as u64])?;
        if id != hash {
            continue;
        }
        match index {
            0 => {
                wr(c, item, 0x18, 1);
                widget_call(c, item, WIDGET_SET_VISIBLE, 1)?;
                widget_call(c, item, WIDGET_SET_ENABLED, 1)?;
            }
            1 | 3 => {
                wr(c, item, 0x18, u64::MAX);
                widget_call(c, item, WIDGET_SET_VISIBLE, 1)?;
                widget_call(c, item, WIDGET_SET_ENABLED, 0)?;
            }
            2 => {
                wr(c, item, 0x18, u64::MAX);
                widget_call(c, item, WIDGET_SET_VISIBLE, 0)?;
                widget_call(c, item, WIDGET_SET_ENABLED, 0)?;
            }
            4 => {
                wr(c, item, 0x18, 0x64);
                wr(c, this, net::F6E8, item);
                widget_call(c, item, WIDGET_ACTIVATE, 1)?;
            }
            5 => wr(c, this, net::F6F8, item),
            6 => wr(c, this, net::F6FC, item),
            7 => {
                wr(c, item, 0x18, 0x65);
                wr(c, this, net::F6E4, item);
                widget_call(c, item, WIDGET_ACTIVATE, 1)?;
            }
            8 => {
                wr(c, this, net::F6F4, item);
                wr(c, item, 0x18, u64::MAX);
                let flags = rd(c, item, 0x14);
                wr(c, item, 0x14, flags | 0x80);
            }
            _ => wr(c, this, net::F6EC, item),
        }
        return Ok(());
    }
    Ok(())
}

/// `cFEStateNetConfig_v25(this, menu)`: the menu's five entries.
pub fn net_config_menu_setup(c: &mut Cpu, menu: u64) -> Flow {
    call(c, MENU_SET_COUNT, &[menu, 5])?;
    let hash = call(c, HASH, &[0x0046_4030])?;
    wr(c, menu, 0x54, hash);
    let hash = call(c, HASH, &[0x0046_4048])?;
    call(c, MENU_SET_TITLE, &[menu, 0, hash])?;
    for (index, (name, value)) in [
        (0x0045_fe60_u32, 3),
        (0x0045_fe40, 4),
        (0x0046_2c50, 0),
        (0x0046_4068, 2),
        (0x0046_14e8, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let hash = call(c, HASH, &[name as u64])?;
        call(c, MENU_SET_ITEM, &[menu, index as u64, hash, value])?;
    }
    Ok(())
}

/// Release the pending network session: create it when missing, close it when idle and reset
/// the popup owner around it.
fn session_cycle(c: &mut Cpu) -> Flow {
    if c.lw(global(c, SESSION_GP)) == 0 {
        call(c, SESSION_CREATE, &[])?;
    }
    let session = c.lw(global(c, SESSION_GP));
    let busy = call(c, SESSION_BUSY, &[session])?;
    let mut session = c.lw(global(c, SESSION_GP));
    if busy == 0 {
        let current = c.lw(global(c, SESSION_GP));
        call(c, SESSION_CLOSE, &[current])?;
        session = c.lw(global(c, SESSION_GP));
    }
    if session == 0 {
        let owner = c.lw(global(c, SESSION_OWNER_GP));
        call(c, OWNER_RESET, &[owner])?;
    }
    let session = c.lw(global(c, SESSION_GP));
    call(c, SESSION_RELEASE, &[session])?;
    let owner = c.lw(global(c, SESSION_OWNER_GP));
    call(c, OWNER_RESET, &[owner])?;
    Ok(())
}

/// `session_cycle`, then unlock the popup layer (the sequence shared by the popup-event handlers
/// that end a connection attempt).
fn net_close_session(c: &mut Cpu) -> Flow {
    session_cycle(c)?;
    let manager = call(c, POPUP_MANAGER, &[])?;
    call(c, POPUP_LOCK, &[manager, 0])?;
    Ok(())
}

/// `cFEStateNetConfig_OnConnectingPopupEvent(this, popup, kind)`: 15/20 end the connecting
/// popup, 22 builds the failure popup.
pub fn net_config_on_connecting_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    if kind == 0xf || kind == 0x14 {
        let widget = rd(c, this, net::F6EC);
        wr(c, this, net::F6D8, 1);
        widget_call(c, widget, WIDGET_SET_STATIC, 0)?;
        net_close_session(c)?;
        return call(c, BASE_POPUP_EVENT, &[this, popup, kind]);
    }
    if kind == 0x16 {
        if rd(c, this, net::F6D8) != 0 {
            wr(c, this, net::F6D8, 0);
        } else {
            let object = call(c, ALLOC, &[0x700, 0x0046_4080, 0, 0])?;
            let engine = rd(c, this, net::ENGINE);
            let view = call(c, POPUP_SESSION, &[object, engine, this])?;
            wr(c, view, 0x18, 0x81a);
            let screen = rd(c, this, net::SCREEN);
            let list = rd(c, screen, 0xd0);
            let stack = rd(c, list, 0x10);
            call(
                c,
                POPUP_PUSH,
                &[sx((stack as u32).wrapping_add(0x18)), view],
            )?;
            wr(c, this, net::F6D8, 0);
        }
        return call(c, BASE_POPUP_EVENT, &[this, popup, 0x16]);
    }
    call(c, BASE_POPUP_EVENT, &[this, popup, kind])
}

pub fn net_config_on_popup_event_passthrough_a(c: &mut Cpu) {
    adapt(c, net_config_on_popup_event_passthrough_a_entry)
}

fn net_config_on_popup_event_passthrough_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_popup_event_passthrough(
        c, this, popup, kind,
    )?))
}

pub fn net_config_on_retry_popup_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_retry_popup_event_a_entry)
}

fn net_config_on_retry_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(net_config_on_retry_popup_event(
        c, this, popup, kind, a3,
    )?))
}

pub fn net_config_handle_load_error_a(c: &mut Cpu) {
    adapt(c, net_config_handle_load_error_a_entry)
}

fn net_config_handle_load_error_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let error = a.d(1);
    net_config_handle_load_error(c, this, error)?;
    Ok(Out::VOID)
}

pub fn net_config_set_list_visible_a(c: &mut Cpu) {
    adapt(c, net_config_set_list_visible_a_entry)
}

fn net_config_set_list_visible_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let mode = a.d(1);
    net_config_set_list_visible(c, this, mode)?;
    Ok(Out::VOID)
}

pub fn net_config_start_card_scan_a(c: &mut Cpu) {
    adapt(c, net_config_start_card_scan_a_entry)
}

fn net_config_start_card_scan_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_start_card_scan(c, this)?;
    Ok(Out::VOID)
}

pub fn net_config_on_widget_created_a(c: &mut Cpu) {
    adapt(c, net_config_on_widget_created_a_entry)
}

fn net_config_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    net_config_on_widget_created(c, this, item)?;
    Ok(Out::VOID)
}

pub fn net_config_menu_setup_a(c: &mut Cpu) {
    adapt(c, net_config_menu_setup_a_entry)
}

fn net_config_menu_setup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    net_config_menu_setup(c, menu)?;
    Ok(Out::VOID)
}

pub fn net_config_on_connecting_popup_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_connecting_popup_event_a_entry)
}

fn net_config_on_connecting_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_connecting_popup_event(
        c, this, popup, kind,
    )?))
}

const SET_HASH_LIST: u32 = 0x001a_8a40;
const STATE_STACK_CLEAR: u32 = 0x0039_f190;
const POPUP_VIEW_AUTH: u32 = 0x001b_6ab8;
const POPUP_VIEW_LOGIN: u32 = 0x001b_6ed0;
const POPUP_VIEW_CREATE: u32 = 0x001b_ee30;
const NEW_OBJECT: u32 = 0x0031_7e30;
const USTR_LENGTH: u32 = 0x003d_bca0;
const USTR_COPY: u32 = 0x003d_be20;
const STRING_COPY: u32 = 0x002c_2508;
const NET_ERROR_TEXT: u32 = 0x001a_af90;
const BASE_WIDGET_COMMAND: u32 = 0x001a_8e40;
const BASE_WIDGET_ACTION: u32 = 0x001a_8918;
const SET_ONLINE_MODE: u32 = 0x001a_86e8;
const MENU_SET_INDEX: u32 = 0x0039_a7a8;
const PEAK_SCREEN: u32 = 0x0019_4a60;
const NET_SET_STATE6: u32 = 0x001b_4198;
const NET_CHILD_CLOSED: u32 = 0x001b_5cf8;
const NET_CONNECTING: u32 = 0x001b_55b0;
const NET_DISCONNECT: u32 = 0x001b_5740;
const NET_AUTH: u32 = 0x001b_5830;
const NET_LOGIN: u32 = 0x001b_5a58;
const NET_RETRY: u32 = 0x001b_4c40;
const NET_PASSTHROUGH: u32 = 0x001b_4c00;
const NET_CREATE_CONFIG: u32 = 0x001b_5bd8;

/// `cFEStateNetConfig_OnDisconnectPopupEvent(this, popup, kind)`.
pub fn net_config_on_disconnect_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    if kind == 0xf || kind == 0x14 {
        net_close_session(c)?;
        let widget = rd(c, this, net::F6EC);
        widget_call(c, widget, WIDGET_SET_STATIC, 0)?;
    }
    call(c, BASE_POPUP_EVENT, &[this, popup, kind])
}

/// Show a created popup view: push it onto the engine's popup stack (`engine + 0x18`).
fn push_popup_view(c: &mut Cpu, this: u64, view: u64, id: u64) -> Result<u64, Unwound> {
    wr(c, view, 0x18, id);
    let screen = rd(c, this, net::SCREEN);
    let list = rd(c, screen, 0xd0);
    let stack = rd(c, list, 0x10);
    call(
        c,
        POPUP_PUSH,
        &[sx((stack as u32).wrapping_add(0x18)), view],
    )
}

/// `cFEStateNetConfig_OnAuthPopupEvent(this, popup, kind)`.
pub fn net_config_on_auth_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    match kind {
        0xf => {
            let result = call(c, BASE_POPUP_EVENT, &[this, popup, 0xf])?;
            wr(c, this, net::F700, 0);
            Ok(result)
        }
        0x10 => {
            wr(c, this, net::F700, 1);
            call(c, BASE_POPUP_EVENT, &[this, popup, 0x10])
        }
        0x14 => {
            net_close_session(c)?;
            let widget = rd(c, this, net::F6EC);
            wr(c, this, net::F6D8, 1);
            widget_call(c, widget, WIDGET_SET_STATIC, 0)?;
            call(c, BASE_POPUP_EVENT, &[this, popup, 0x14])
        }
        0x16 => {
            call(c, BASE_POPUP_EVENT, &[this, popup, 0x16])?;
            let result;
            if rd(c, this, net::F700) != 0 {
                let object = call(c, ALLOC, &[0x6e8, 0x0046_4098, 0, 0])?;
                let engine = rd(c, this, net::ENGINE);
                let third = rd(c, this, net::BUFFER_714);
                let fifth = rd(c, this, net::BUFFER_718);
                let sixth = rd(c, this, net::BUFFER_710);
                let view = call(
                    c,
                    POPUP_VIEW_AUTH,
                    &[object, engine, this, third, fifth, sixth],
                )?;
                result = push_popup_view(c, this, view, 0x81b)?;
                wr(c, this, net::F6D8, 0);
            } else if rd(c, this, net::F6D8) != 0 {
                // No call follows: the old body's v0 is the word it just loaded.
                result = rd(c, this, net::F6D8);
                wr(c, this, net::F6D8, 0);
            } else {
                let object = call(c, ALLOC, &[0xb10, 0x0046_2d10, 0, 0])?;
                let engine = rd(c, this, net::ENGINE);
                let view = call(c, POPUP_VIEW_LOGIN, &[object, engine, this, 0, 0, 0])?;
                result = push_popup_view(c, this, view, 0x82c)?;
                wr(c, this, net::F6D8, 0);
            }
            wr(c, this, net::F700, 0);
            Ok(result)
        }
        _ => call(c, BASE_POPUP_EVENT, &[this, popup, kind]),
    }
}

/// `cFEStateNetConfig_OnLoginPopupEvent(this, popup, kind)`.
pub fn net_config_on_login_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    let index = sx((kind as u32).wrapping_sub(0xf));
    if index >= 8 {
        return call(c, BASE_POPUP_EVENT, &[this, popup, kind]);
    }
    match index {
        0 => {
            call(c, BASE_POPUP_EVENT, &[this, popup, kind])?;
            wr(c, this, net::F6DC, 1);
            // The old body leaves the stored constant in v0, not the call's result.
            Ok(1)
        }
        1 | 5 => {
            call(c, BASE_POPUP_EVENT, &[this, popup, kind])?;
            net_close_session(c)?;
            let widget = rd(c, this, net::F6EC);
            widget_call(c, widget, WIDGET_SET_STATIC, 0)
        }
        6 => {
            wr(c, this, net::F6DC, 0);
            call(c, BASE_POPUP_EVENT, &[this, popup, kind])
        }
        7 => {
            if rd(c, this, net::F6DC) != 0 {
                let object = call(c, ALLOC, &[0x6d4, 0x0046_1cd8, 0, 0])?;
                let engine = rd(c, this, net::ENGINE);
                let view = call(c, POPUP_VIEW_CREATE, &[object, engine])?;
                call(c, SET_HASH_LIST, &[this, view])?;
            }
            call(c, BASE_POPUP_EVENT, &[this, popup, kind])
        }
        _ => call(c, BASE_POPUP_EVENT, &[this, popup, kind]),
    }
}

/// `cFEStateNetConfig_OnInfoPopupClosed(this, popup, kind)`.
pub fn net_config_on_info_popup_closed(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    if kind != 0x16 {
        return call(c, BASE_POPUP_EVENT, &[this, popup, kind]);
    }
    call(c, BASE_POPUP_EVENT, &[this, popup, 0x16])?;
    let widget = rd(c, this, net::F6EC);
    widget_call(c, widget, WIDGET_SET_STATIC, 0)
}

const ENGINE_AUDIO_PURGE: u32 = 0x0028_6200;
const FE_ASSET_REFRESH: u32 = 0x0025_6088;
const SCREEN_GET_OBJECT_BY_HASH: u32 = 0x0039_d860;
const CREATE_CONFIG_TEXT_NAME: u64 = 0x0046_3f98;
/// `cFEStateNetConfig_OnCreateConfigPopupEvent(this, popup, kind)` (0x1b5bd8): every kind goes to
/// the base popup handler first (the incoming `a3` rides along, the old body never touches it);
/// kind 0xf (the 64-bit compare) then purges the front-end audio, refreshes the assets, greys out
/// the "create config" text (disabled, colour `(1.0, 0.5, 0.5, 0.5)`) and sets the screen mode 7.
pub fn net_config_on_create_config_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
    a3: u64,
) -> Flow {
    call(c, BASE_POPUP_EVENT, &[this, popup, kind, a3])?;
    if kind != 0xf {
        return Ok(());
    }
    let engine = call(c, CURRENT_ENGINE, &[])?;
    call(c, ENGINE_AUDIO_PURGE, &[engine])?;
    call(c, FE_ASSET_REFRESH, &[])?;
    let name = call(c, HASH, &[CREATE_CONFIG_TEXT_NAME])?;
    let screen = rd(c, this, net::SCREEN);
    let text = call(c, SCREEN_GET_OBJECT_BY_HASH, &[screen, name])?;
    if text != 0 {
        vcall(c, text, 8, WIDGET_SET_ENABLED, &[0])?;
        // The colour vector is a real boundary: typed code fills a 16-byte `sColourF`, lends it
        // to the virtual `setColour` and never reads it back.
        let table = rd(c, text, 8) as u32;
        let delta = c.lh(table.wrapping_add(WIDGET_SET_COLOUR));
        let target = c.lw(table.wrapping_add(WIDGET_SET_COLOUR + 4)) as u32;
        let receiver = sx((text as u32).wrapping_add(delta as u32));
        lend(c, 0x10, |c, colour| {
            c.sw(colour, 0x3f80_0000);
            c.sw(colour.wrapping_add(4), 0x3f00_0000);
            c.sw(colour.wrapping_add(8), 0x3f00_0000);
            c.sw(colour.wrapping_add(0xc), 0x3f00_0000);
            call(c, target, &[receiver, sx(colour)])
        })?;
    }
    let flags = rd(c, this, 0x1c) as u32;
    wr(c, this, 0x1c, sx((flags & 0xffff_c0ff) | 0x700));
    Ok(())
}

pub fn net_config_on_create_config_popup_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_create_config_popup_event_a_entry)
}

fn net_config_on_create_config_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    let a3 = a.d(3);
    net_config_on_create_config_popup_event(c, this, popup, kind, a3)?;
    Ok(Out::VOID)
}

/// `cFEStateNetConfig_OnChildEvent(this, popup, kind)`: route a popup's event by its id.
pub fn net_config_on_child_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    let id = rd(c, popup, 0x18);
    let index = sx((id as u32).wrapping_sub(0x80e));
    let target = if index < 0x37 {
        match 0x80e + index {
            0x80e => NET_CONNECTING,
            0x81a => NET_AUTH,
            0x81b => NET_DISCONNECT,
            0x81c => NET_CHILD_CLOSED,
            0x82c => NET_LOGIN,
            0x840..=0x842 => NET_RETRY,
            0x843 => NET_PASSTHROUGH,
            0x844 => NET_CREATE_CONFIG,
            _ => BASE_POPUP_EVENT,
        }
    } else {
        BASE_POPUP_EVENT
    };
    // The old body parks `this` in a3 (`daddu a3,a0,zero`, in the delay slot of the range check)
    // before every handler call, so every handler sees a3 = this.
    call(c, target, &[this, popup, kind, this])
}

/// `cFEStateNetConfig_v21`.
pub fn net_config_v21() -> u64 {
    0x101
}

/// `cFEStateNetConfig_onWidgetListBox(this, _, key)`: 0x101, or 0 for a navigation key when the
/// list has at most one entry.
pub fn net_config_on_widget_list_box(c: &mut Cpu, this: u64, key: u64) -> u64 {
    if key < 2 {
        let count = rd(c, this, net::F6D4);
        if !(1 < count as i64) {
            return 0;
        }
    }
    0x101
}

/// `cFEStateNetConfig_GetErrorText(this, message)`: the localised text of a message's tag, or 0.
pub fn net_config_get_error_text(c: &mut Cpu, message: u64) -> Result<u64, Unwound> {
    let tag = rd(c, message, 8) as u32;
    let name = match tag {
        0x2d64_6966 => 0x0046_2688,
        0x2d64_6576 => 0x0046_26a0,
        0x2d63_6667 => 0x0046_26b8,
        0x2d69_6e69 => 0x0046_26d0,
        0x2d74_6f6e => 0x0046_26e8,
        0x2d62_7379 => 0x0046_2700,
        0x2d63_6f6e => 0x0046_2710,
        0x2d3f_3f3f | 0x2d64_6e73 | 0x7469_6d65 => 0x0046_2728,
        0x2d61_7468 => 0x0046_2740,
        _ => return Ok(0),
    };
    let hash = call(c, HASH, &[name])?;
    let owner = c.lw(global(c, STRINGS_GP));
    let strings = rd(c, owner, 0x8c);
    vcall(c, strings, 4, 0x20, &[hash])
}

/// `cFEStateNetConfig_v31(this, id, message)`: the widget-command handler; the 0x115/0x116
/// commands show the info popup with the message's text.
pub fn net_config_widget_command(
    c: &mut Cpu,
    this: u64,
    id: u64,
    message: u64,
) -> Result<u64, Unwound> {
    if id == 0x105 {
        if rd(c, this, 0x1c) & 6 != 0 {
            let engine = rd(c, this, net::ENGINE);
            call(
                c,
                STATE_STACK_CLEAR,
                &[sx((engine as u32).wrapping_add(0x18)), 1],
            )?;
        }
        return Ok(0);
    }
    if (id as i64) < 261 || !((id as i64) < 279) || (id as i64) < 277 {
        return call(c, BASE_WIDGET_COMMAND, &[this, id, message]);
    }
    let tag = rd(c, message, 8);
    if tag == 0 {
        return Ok(0);
    }
    let known = matches!(
        tag as u32,
        0x2d64_6576 | 0x2d61_7468 | 0x2d63_6667 | 0x2d69_6e69 | 0x2d64_6966 | 0x2d74_6f6e
    );
    let name = if known { 0x0046_41b0 } else { 0x0046_41d0 };
    let fallback = localised(c, name)?;
    let old = rd(c, this, net::BUFFER_704);
    if old != 0 {
        call(c, FREE, &[old])?;
        wr(c, this, net::BUFFER_704, 0);
    }
    let text = call(c, NET_ERROR_TEXT, &[this, message])?;
    if text != 0 {
        let length = call(c, USTR_LENGTH, &[text])?;
        let bytes = sx((length as u32).wrapping_add(1) << 1);
        let buffer = call(c, NEW_OBJECT, &[bytes, 0x0046_0688, 0x100, 0])?;
        wr(c, this, net::BUFFER_704, buffer);
        call(c, USTR_COPY, &[buffer, text])?;
    } else {
        let length = call(c, USTR_LENGTH, &[fallback])?;
        let bytes = sx((length as u32).wrapping_add(1) << 1);
        let buffer = call(c, NEW_OBJECT, &[bytes, 0x0046_0688, 0x100, 0])?;
        wr(c, this, net::BUFFER_704, buffer);
        call(c, STRING_COPY, &[buffer, fallback])?;
    }
    let popup = call(c, POPUP_BUILD, &[this])?;
    wr(c, popup, 0xbc, 1);
    let hash = call(c, HASH, &[0x0046_1618])?;
    call(c, POPUP_SET_HASH, &[sx(at(popup, 0xbc)), 0, hash])?;
    let text = rd(c, this, net::BUFFER_704);
    wr(c, popup, 0xc0, 1);
    wr(c, popup, 0xc4, text);
    wr(c, popup, 0x150, 0x81c);
    call(c, POPUP_SHOW, &[this, popup])?;
    Ok(0)
}

/// `cFEStateNetConfig_OnWidgetAction(this, widget, message)`.
pub fn net_config_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    message: u64,
) -> Result<Option<u64>, Unwound> {
    if widget == 0 {
        return Ok(None);
    }
    match message {
        5 => {
            let kind = rd(c, widget, 0x18);
            if kind == 0 {
                let target = rd(c, this, net::F6EC);
                widget_call(c, target, WIDGET_SET_STATIC, 1)?;
                return call(c, NET_SET_STATE6, &[this]).map(Some);
            }
            if kind == 1 {
                let popup = call(c, POPUP_BUILD, &[this])?;
                wr(c, popup, 0xbc, 2);
                let list = sx(at(popup, 0xbc));
                let hash = call(c, HASH, &[0x0045_dcc8])?;
                call(c, POPUP_SET_HASH, &[list, 0, hash])?;
                let hash = call(c, HASH, &[0x0045_fcd8])?;
                call(c, POPUP_SET_HASH, &[list, 1, hash])?;
                let hash = call(c, HASH, &[0x0046_41f0])?;
                wr(c, popup, 0x150, 0x844);
                wr(c, popup, 0x168, kind);
                wr(c, popup, 0xc4, hash);
                wr(c, popup, 0xc0, 3);
                return call(c, POPUP_SHOW, &[this, popup]).map(Some);
            }
            // `li v0, 1` for the `kind == 1` compare is still in v0 when no case matches.
            Ok(Some(1))
        }
        6 => {
            call(c, SET_ONLINE_MODE, &[0])?;
            let object = call(c, ALLOC, &[0x58, 0x0046_0ba8, 0, 0])?;
            let engine = rd(c, this, net::ENGINE);
            let view = call(c, PEAK_SCREEN, &[object, engine])?;
            call(c, SET_HASH_LIST, &[this, view]).map(Some)
        }
        8 => call(c, NET_START_CARD_SCAN, &[this, 0]).map(Some),
        9 => {
            let id = rd(c, widget, 0x38);
            let hash = call(c, HASH, &[0x0046_3f88])?;
            if id != hash {
                return Ok(Some(hash));
            }
            let value = c.lbu(at(widget, 0x319));
            let list = rd(c, this, net::F6E4);
            wr(c, this, net::LIST, value);
            let index = c.lbu(at(this, net::LIST));
            call(c, MENU_SET_INDEX, &[list, index]).map(Some)
        }
        _ => call(c, BASE_WIDGET_ACTION, &[this, widget, message]).map(Some),
    }
}

pub fn net_config_on_disconnect_popup_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_disconnect_popup_event_a_entry)
}

fn net_config_on_disconnect_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_disconnect_popup_event(
        c, this, popup, kind,
    )?))
}

pub fn net_config_on_auth_popup_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_auth_popup_event_a_entry)
}

fn net_config_on_auth_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_auth_popup_event(
        c, this, popup, kind,
    )?))
}

pub fn net_config_on_login_popup_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_login_popup_event_a_entry)
}

fn net_config_on_login_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_login_popup_event(
        c, this, popup, kind,
    )?))
}

pub fn net_config_on_info_popup_closed_a(c: &mut Cpu) {
    adapt(c, net_config_on_info_popup_closed_a_entry)
}

fn net_config_on_info_popup_closed_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_info_popup_closed(
        c, this, popup, kind,
    )?))
}

pub fn net_config_on_child_event_a(c: &mut Cpu) {
    adapt(c, net_config_on_child_event_a_entry)
}

fn net_config_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(net_config_on_child_event(c, this, popup, kind)?))
}

pub fn net_config_v21_a(c: &mut Cpu) {
    c.g[V0][0] = net_config_v21();
    abi::ret(c);
}
pub fn net_config_on_widget_list_box_a(c: &mut Cpu) {
    let (this, key) = (abi::arg64(c, 0), abi::arg64(c, 2));
    c.g[V0][0] = net_config_on_widget_list_box(c, this, key);
    abi::ret(c);
}
pub fn net_config_get_error_text_a(c: &mut Cpu) {
    adapt(c, net_config_get_error_text_a_entry)
}

fn net_config_get_error_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let message = a.d(1);
    Ok(Out::raw(net_config_get_error_text(c, message)?))
}

pub fn net_config_widget_command_a(c: &mut Cpu) {
    adapt(c, net_config_widget_command_a_entry)
}

fn net_config_widget_command_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let message = a.d(2);
    Ok(Out::raw(net_config_widget_command(c, this, id, message)?))
}

pub fn net_config_on_widget_action_a(c: &mut Cpu) {
    adapt(c, net_config_on_widget_action_a_entry)
}

fn net_config_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let message = a.d(2);
    Ok(net_config_on_widget_action(c, this, widget, message)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// cFEStateCreateDuplicate.

mod dup {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const F69C: u32 = 0x69c;
    pub const F6A0: u32 = 0x6a0;
    pub const F6A8: u32 = 0x6a8;
    pub const EXISTING: u32 = 0x6d0;
    pub const F6D4: u32 = 0x6d4;
    pub const STRINGS: u32 = 0x6d8;
}

const DUP_VTABLE: u32 = 0x0046_84a0;
const DUP_KIND: u32 = 0x4f;
const DUP_FILL_NAMES: u32 = 0x001b_c400;
const DUP_SUBMIT_ACCOUNT: u32 = 0x001b_c290;
const DUP_SUBMIT_NAME: u32 = 0x001b_c300;
const DUP_ON_SAVE_ANSWER: u32 = 0x001b_c818;
const DUP_ON_ERROR_POPUP: u32 = 0x001b_c728;
const DUP_ON_CREATED_POPUP: u32 = 0x001b_c990;
const UI_STATE_INIT: u32 = 0x001a_8768;
const STRING_ASSIGN: u32 = 0x0031_8448;
const STRING_SET: u32 = 0x0031_84e8;
const STRLEN: u32 = 0x0041_6810;
const ACCOUNT_OWNER_GP: i32 = -0xc8;
const ACCOUNT_SUBMIT: u32 = 0x0025_d1b8;
const ACCOUNT_SET: u32 = 0x0025_b9c8;
const ACCOUNT_SHOW_NAMES: u32 = 0x0025_c610;
const ACCOUNT_CLEAR: u32 = 0x0026_0f10;
const DUP_MENU_LIST: u32 = 0x001a_d130;
const POPUP_MESSAGE: u32 = 0x001a_9150;
const POPUP_BUTTON: u32 = 0x001c_e3c8;
const POPUP_TEXT_PTR: u32 = 0x004a_1408;

/// `cFEStateCreateDuplicate_ctor(this, ui, existing)`.
pub fn dup_ctor(c: &mut Cpu, this: u64, ui: u64, existing: u64) -> Result<u64, Unwound> {
    call(c, UI_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, dup::EXISTING, existing);
    wr(c, this, dup::VTABLE, sx(DUP_VTABLE));
    wr(c, this, dup::KIND, DUP_KIND as u64);
    wr(c, this, dup::F6A8, 0);
    Ok(this)
}

/// `cFEStateCreateDuplicate_Init(this)`.
pub fn dup_init(c: &mut Cpu, this: u64) -> Flow {
    let owner = c.lw(global(c, ACCOUNT_OWNER_GP));
    let strings = sx((owner as u32).wrapping_add(0x260));
    let engine = rd(c, this, dup::ENGINE);
    wr(c, this, dup::STRINGS, strings);
    let hash = call(c, HASH, &[0x0046_4c50])?;
    let screen = call(c, ADD_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, dup::SCREEN, screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    call(c, DUP_FILL_NAMES, &[this])?;
    call(c, UI_STATE_INIT, &[this])?;
    Ok(())
}

/// `cFEStateCreateDuplicate_Update(this)`: a plain tail call of the base update, so the incoming
/// `a1..a3` reach it unchanged and are forwarded whole.
pub fn dup_update(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> Flow {
    call(c, UI_STATE_UPDATE, &[this, a1, a2, a3])?;
    Ok(())
}

/// One menu entry: `hash(name)` as the title of entry `index` with `value`.
fn menu_item(c: &mut Cpu, menu: u64, index: u64, name: u32, value: u64) -> Flow {
    let hash = call(c, HASH, &[name as u64])?;
    call(c, MENU_SET_ITEM, &[menu, index, hash, value])?;
    Ok(())
}

/// `cFEStateCreateDuplicate_v25(this, menu)`.
pub fn dup_menu_setup(c: &mut Cpu, this: u64, menu: u64) -> Flow {
    call(c, MENU_SET_COUNT, &[menu, 3])?;
    let (title, heading) = if rd(c, this, dup::EXISTING) == 0 {
        (0x0046_4d30, 0x0046_4d50)
    } else {
        (0x0046_4ce8, 0x0046_4d08)
    };
    let hash = call(c, HASH, &[title])?;
    wr(c, menu, 0x54, hash);
    let hash = call(c, HASH, &[heading])?;
    call(c, MENU_SET_TITLE, &[menu, 0, hash])?;
    menu_item(c, menu, 0, 0x0045_fe60, 3)?;
    menu_item(c, menu, 1, 0x0046_2c50, 0)?;
    menu_item(c, menu, 2, 0x0046_14e8, 1)?;
    Ok(())
}

/// `cFEStateCreateDuplicate_SubmitAccount(this)`.
pub fn dup_submit_account(c: &mut Cpu, this: u64) -> Flow {
    let popup = call(c, POPUP_BUILD, &[this])?;
    wr(c, popup, 0xbc, 0);
    let hash = call(c, HASH, &[0x0046_4a38])?;
    wr(c, popup, 0x164, 0);
    wr(c, popup, 0xc4, hash);
    wr(c, popup, 0xc0, 3);
    wr(c, popup, 0x150, 0x820);
    call(c, POPUP_SHOW, &[this, popup])?;
    let owner = c.lw(global(c, ACCOUNT_OWNER_GP));
    call(
        c,
        ACCOUNT_SET,
        &[owner, sx((owner as u32).wrapping_add(0x260))],
    )?;
    Ok(())
}

/// `cFEStateCreateDuplicate_SubmitPersonaName(this, name)`: a name shorter than three characters
/// is refused with a popup.
pub fn dup_submit_persona_name(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let length = call(c, STRLEN, &[name])?;
    if (length as i64) < 3 {
        let popup = call(c, POPUP_BUILD, &[this])?;
        wr(c, popup, 0xbc, 1);
        let hash = call(c, HASH, &[0x0046_15f8])?;
        wr(c, popup, 0xc0, 3);
        wr(c, popup, 0xc4, hash);
        let hash = call(c, HASH, &[0x0046_1618])?;
        call(c, POPUP_SET_HASH, &[sx(at(popup, 0xbc)), 0, hash])?;
        wr(c, popup, 0x150, 0x814);
        call(c, POPUP_SHOW, &[this, popup])?;
    } else {
        let popup = call(c, POPUP_BUILD, &[this])?;
        wr(c, popup, 0xbc, 0);
        let hash = call(c, HASH, &[0x0046_2de0])?;
        wr(c, popup, 0x164, 0);
        wr(c, popup, 0xc4, hash);
        wr(c, popup, 0xc0, 3);
        wr(c, popup, 0x150, 0x815);
        call(c, POPUP_SHOW, &[this, popup])?;
        let owner = c.lw(global(c, ACCOUNT_OWNER_GP));
        call(c, ACCOUNT_SUBMIT, &[owner, name])?;
    }
    Ok(())
}

/// A message popup: `(this, 0, hash(name), text, 0, -1, width)`, then two buttons of the dialog
/// object it created at `+0x69c`.
fn dup_message(c: &mut Cpu, this: u64, name: u32, width: u64) -> Flow {
    let hash = call(c, HASH, &[name as u64])?;
    call(
        c,
        POPUP_MESSAGE,
        &[this, 0, hash, POPUP_TEXT_PTR as u64, 0, u64::MAX, width],
    )?;
    let dialog = rd(c, this, dup::F69C);
    wr(c, dialog, 0x58, 1);
    let dialog = rd(c, this, dup::F69C);
    call(c, POPUP_BUTTON, &[dialog, 0x4b, 1, 2])?;
    let dialog = rd(c, this, dup::F69C);
    call(c, POPUP_BUTTON, &[dialog, 0x35, 0, 2])?;
    Ok(())
}

/// Build and push the `0xb10`-byte login-style popup view (no extra arguments) with `id`.
fn push_login_view(c: &mut Cpu, this: u64, id: u64) -> Result<u64, Unwound> {
    let object = call(c, ALLOC, &[0xb10, 0x0046_2d10, 0, 0])?;
    let engine = rd(c, this, dup::ENGINE);
    let view = call(c, POPUP_VIEW_LOGIN, &[object, engine, this, 0, 0, 0])?;
    push_popup_view(c, this, view, id)
}

/// `cFEStateCreateDuplicate_OnWidgetAction(this, widget, message)`.
pub fn dup_on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64) -> Flow {
    match message {
        5 => {
            let id = rd(c, widget, 0x18);
            if id == 4 {
                if rd(c, this, dup::EXISTING) != 0 {
                    dup_message(c, this, 0x0046_4cc8, 0x10)?;
                } else {
                    dup_message(c, this, 0x0046_4c78, 0xc)?;
                }
            } else if rd(c, this, dup::EXISTING) != 0 {
                let strings = rd(c, this, dup::STRINGS);
                let entry =
                    sx((strings as u32).wrapping_add(((id as u32) << 2).wrapping_add(0x14)));
                call(c, STRING_ASSIGN, &[strings, entry])?;
                call(c, DUP_SUBMIT_ACCOUNT, &[this])?;
            } else {
                let strings = rd(c, this, dup::STRINGS);
                let name = c.lw(((id as u32) << 2)
                    .wrapping_add(strings as u32)
                    .wrapping_add(0x14));
                call(c, DUP_SUBMIT_NAME, &[this, name])?;
            }
        }
        6 => {
            if rd(c, this, dup::EXISTING) == 0 {
                let object = call(c, ALLOC, &[0x6d8, 0x0046_2d68, 0, 0])?;
                let engine = rd(c, this, dup::ENGINE);
                let view = call(c, DUP_MENU_LIST, &[object, engine])?;
                call(c, SET_HASH_LIST, &[this, view])?;
            } else {
                session_cycle(c)?;
                push_login_view(c, this, 0x832)?;
            }
        }
        0xd => {
            if rd(c, this, dup::EXISTING) == 0 {
                let dialog = rd(c, this, dup::F69C);
                call(
                    c,
                    DUP_SUBMIT_NAME,
                    &[this, sx((dialog as u32).wrapping_add(0x74))],
                )?;
            } else {
                let dialog = rd(c, this, dup::F69C);
                let strings = rd(c, this, dup::STRINGS);
                call(
                    c,
                    STRING_SET,
                    &[strings, sx((dialog as u32).wrapping_add(0x74))],
                )?;
                call(c, DUP_SUBMIT_ACCOUNT, &[this])?;
            }
        }
        _ => {
            call(c, BASE_WIDGET_ACTION, &[this, widget, message])?;
        }
    }
    Ok(())
}

/// `cFEStateCreateDuplicate_v31(this, id, message)`: widget commands.
pub fn dup_widget_command(c: &mut Cpu, this: u64, id: u64, message: u64) -> Result<u64, Unwound> {
    match id {
        0xcb => {
            let popup = call(c, POPUP_BUILD, &[this])?;
            wr(c, popup, 0xbc, 2);
            let list = sx(at(popup, 0xbc));
            let hash = call(c, HASH, &[0x0046_4ad0])?;
            wr(c, popup, 0xc0, 3);
            wr(c, popup, 0xc4, hash);
            let hash = call(c, HASH, &[0x0045_dcc8])?;
            call(c, POPUP_SET_HASH, &[list, 0, hash])?;
            let hash = call(c, HASH, &[0x0045_fcd8])?;
            call(c, POPUP_SET_HASH, &[list, 1, hash])?;
            wr(c, popup, 0x164, 0);
            wr(c, popup, 0x150, 0x81f);
            call(c, POPUP_SHOW, &[this, popup])?;
            Ok(u64::MAX)
        }
        0xd4 | 0xd6 => {
            if id == 0xd4 {
                let owner = c.lw(global(c, ACCOUNT_OWNER_GP));
                call(c, ACCOUNT_CLEAR, &[owner])?;
            }
            let object = call(c, ALLOC, &[0x6d8, 0x0046_2d68, 0, 0])?;
            let engine = rd(c, this, dup::ENGINE);
            let view = call(c, DUP_MENU_LIST, &[object, engine])?;
            call(c, SET_HASH_LIST, &[this, view])?;
            Ok(u64::MAX)
        }
        0x102 => {
            if rd(c, message, 8) == 0x6475_706c {
                let current = rd(c, this, dup::F6A0);
                if current != 0 {
                    let kind = rd(c, current, 0x18);
                    if kind == 0x820 || kind == 0x815 {
                        let engine = rd(c, this, dup::ENGINE);
                        call(
                            c,
                            STATE_STACK_CLEAR,
                            &[sx((engine as u32).wrapping_add(0x18)), 1],
                        )?;
                    }
                }
                call(c, DUP_FILL_NAMES, &[this])?;
            } else {
                call(c, BASE_WIDGET_COMMAND, &[this, 0x102, message])?;
            }
            Ok(u64::MAX)
        }
        _ => call(c, BASE_WIDGET_COMMAND, &[this, id, message]),
    }
}

/// `cFEStateCreateDuplicate_OnChildEvent(this, popup, kind)`.
pub fn dup_on_child_event(c: &mut Cpu, this: u64, popup: u64, kind: u64) -> Result<u64, Unwound> {
    let target = match rd(c, popup, 0x18) {
        0x81f => DUP_ON_SAVE_ANSWER,
        0x80e => DUP_ON_ERROR_POPUP,
        0x82c => DUP_ON_CREATED_POPUP,
        _ => BASE_POPUP_EVENT,
    };
    call(c, target, &[this, popup, kind])
}

/// `cFEStateCreateDuplicate_OnErrorPopupEvent(this, popup, kind)`.
pub fn dup_on_error_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    if kind == 0xf || kind == 0x14 {
        call(c, BASE_POPUP_EVENT, &[this, popup, kind])?;
        session_cycle(c)?;
        return push_login_view(c, this, 0x832);
    }
    call(c, BASE_POPUP_EVENT, &[this, popup, kind])
}

/// The popup that reports the names the save answer carries (`owner + 0x48/0x4c`).
fn show_saved_names(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let popup = call(c, POPUP_BUILD, &[this])?;
    wr(c, popup, 0xbc, 1);
    let hash = call(c, HASH, &[0x0046_2c70])?;
    wr(c, popup, 0xc0, 3);
    wr(c, popup, 0xc4, hash);
    let hash = call(c, HASH, &[0x0046_2c88])?;
    call(c, POPUP_SET_HASH, &[sx(at(popup, 0xbc)), 0, hash])?;
    wr(c, popup, 0x150, 0x80e);
    call(c, POPUP_SHOW, &[this, popup])?;
    for (offset, field) in [(0x48u32, 0u32), (0x4c, 4)] {
        let strings = rd(c, this, dup::STRINGS);
        let owner = c.lw(global(c, ACCOUNT_OWNER_GP));
        let text = rd(c, strings, field);
        call(
            c,
            STRING_SET,
            &[sx((owner as u32).wrapping_add(offset)), text],
        )?;
    }
    let owner = c.lw(global(c, ACCOUNT_OWNER_GP));
    call(c, ACCOUNT_SHOW_NAMES, &[owner])
}

/// `cFEStateCreateDuplicate_OnSaveAccountAnswer(this, popup, kind)`.
pub fn dup_on_save_account_answer(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    match kind {
        0xf => {
            call(c, BASE_POPUP_EVENT, &[this, popup, 0xf])?;
            let object = call(c, ALLOC, &[0xb10, 0x0046_2d10, 0, 0])?;
            let strings = rd(c, this, dup::STRINGS);
            let engine = rd(c, this, dup::ENGINE);
            let sixth = rd(c, strings, 4);
            let fifth = rd(c, strings, 0);
            let view = call(
                c,
                POPUP_VIEW_LOGIN,
                &[object, engine, this, 1, fifth, sixth],
            )?;
            push_popup_view(c, this, view, 0x82c)
        }
        0x10 | 0x14 => {
            call(c, BASE_POPUP_EVENT, &[this, popup, kind])?;
            show_saved_names(c, this)
        }
        _ => call(c, BASE_POPUP_EVENT, &[this, popup, kind]),
    }
}

/// `cFEStateCreateDuplicate_OnCreatedPopupEvent(this, popup, kind)`.
pub fn dup_on_created_popup_event(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    kind: u64,
) -> Result<u64, Unwound> {
    let index = sx((kind as u32).wrapping_sub(0xf));
    if index < 8 {
        match index {
            0 | 1 | 5 => {
                wr(c, this, dup::F6D4, 0);
                return call(c, BASE_POPUP_EVENT, &[this, popup, kind]);
            }
            2 => {
                wr(c, this, dup::F6D4, 1);
                return call(c, BASE_POPUP_EVENT, &[this, popup, kind]);
            }
            7 => {
                call(c, BASE_POPUP_EVENT, &[this, popup, kind])?;

                let last = if rd(c, this, dup::F6D4) != 0 {
                    let built = call(c, POPUP_BUILD, &[this])?;
                    wr(c, built, 0xbc, 2);
                    let list = sx(at(built, 0xbc));
                    let hash = call(c, HASH, &[0x0046_2d80])?;
                    wr(c, built, 0xc0, 3);
                    wr(c, built, 0xc4, hash);
                    let hash = call(c, HASH, &[0x0045_dcc8])?;
                    call(c, POPUP_SET_HASH, &[list, 0, hash])?;
                    let hash = call(c, HASH, &[0x0045_fcd8])?;
                    call(c, POPUP_SET_HASH, &[list, 1, hash])?;
                    wr(c, built, 0x168, 0);
                    wr(c, built, 0x164, 0);
                    wr(c, built, 0x150, 0x81f);
                    call(c, POPUP_SHOW, &[this, built])?
                } else {
                    show_saved_names(c, this)?
                };
                wr(c, this, dup::F6D4, 0);
                return Ok(last);
            }
            _ => {}
        }
    }
    call(c, BASE_POPUP_EVENT, &[this, popup, kind])
}

pub fn dup_ctor_a(c: &mut Cpu) {
    adapt(c, dup_ctor_a_entry)
}

fn dup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    let existing = a.d(2);
    Ok(Out::raw(dup_ctor(c, this, ui, existing)?))
}

pub fn dup_init_a(c: &mut Cpu) {
    adapt(c, dup_init_a_entry)
}

fn dup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    dup_init(c, this)?;
    Ok(Out::VOID)
}

pub fn dup_update_a(c: &mut Cpu) {
    adapt(c, dup_update_a_entry)
}

fn dup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    dup_update(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

pub fn dup_menu_setup_a(c: &mut Cpu) {
    adapt(c, dup_menu_setup_a_entry)
}

fn dup_menu_setup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let menu = a.d(1);
    dup_menu_setup(c, this, menu)?;
    Ok(Out::VOID)
}

pub fn dup_submit_account_a(c: &mut Cpu) {
    adapt(c, dup_submit_account_a_entry)
}

fn dup_submit_account_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    dup_submit_account(c, this)?;
    Ok(Out::VOID)
}

pub fn dup_submit_persona_name_a(c: &mut Cpu) {
    adapt(c, dup_submit_persona_name_a_entry)
}

fn dup_submit_persona_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    dup_submit_persona_name(c, this, name)?;
    Ok(Out::VOID)
}

pub fn dup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, dup_on_widget_action_a_entry)
}

fn dup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let message = a.d(2);
    dup_on_widget_action(c, this, widget, message)?;
    Ok(Out::VOID)
}

pub fn dup_widget_command_a(c: &mut Cpu) {
    adapt(c, dup_widget_command_a_entry)
}

fn dup_widget_command_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let message = a.d(2);
    Ok(Out::raw(dup_widget_command(c, this, id, message)?))
}

pub fn dup_on_child_event_a(c: &mut Cpu) {
    adapt(c, dup_on_child_event_a_entry)
}

fn dup_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(dup_on_child_event(c, this, popup, kind)?))
}

pub fn dup_on_error_popup_event_a(c: &mut Cpu) {
    adapt(c, dup_on_error_popup_event_a_entry)
}

fn dup_on_error_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(dup_on_error_popup_event(c, this, popup, kind)?))
}

pub fn dup_on_save_account_answer_a(c: &mut Cpu) {
    adapt(c, dup_on_save_account_answer_a_entry)
}

fn dup_on_save_account_answer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(dup_on_save_account_answer(c, this, popup, kind)?))
}

pub fn dup_on_created_popup_event_a(c: &mut Cpu) {
    adapt(c, dup_on_created_popup_event_a_entry)
}

fn dup_on_created_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    let kind = a.d(2);
    Ok(Out::raw(dup_on_created_popup_event(c, this, popup, kind)?))
}

// `cFEStateCreateDuplicate_OnWidgetCreated(this, item)` (0x1bbe00): the screen's name text
// selects the account-name widget by the hash of its name. The `SelectName%d` names are formatted
// by the owned printf engine into a Rust value (no guest scratch), hashed natively and handed to
// the text setter by value.
const DUP_NAME_SELECT_NEW: u32 = 0x0046_4c68; // "SelectNew"
const DUP_NAME_TEXT_TITLE: u32 = 0x0046_1520; // "TextTitle"
const DUP_ID_TITLE: u32 = 0x0046_4c78; // "kT_TITLEDuplicateUser"
const DUP_NAME_STATIC_MENU: u32 = 0x0046_4c90; // "StaticMenuName"
const DUP_ID_SUGGESTED: u32 = 0x0046_4ca0; // "kT_212SuggestedUser"
const DUP_FORMAT_SELECT_NAME: u32 = 0x0046_4cb8; // "SelectName%d"
/// `UIObject`'s hash of its own name, and the slot the choice is stored in.
const ITEM_NAME_HASH: u32 = 0x38;
const ITEM_CHOICE: u32 = 0x18;

/// `cFEStateCreateDuplicate_OnWidgetCreated(this, item)`: "SelectNew" gets choice 4; with no
/// existing account "TextTitle" and "StaticMenuName" get their locale text ids; otherwise the
/// widget named `SelectName0..3` stores that number as its choice and takes its own name as text.
pub fn dup_on_widget_created(c: &mut Cpu, this: u64, item: u64) -> Flow {
    let name = rd(c, item, ITEM_NAME_HASH) as u32;
    if name == crate::ui_boundaries::str_hash(c, DUP_NAME_SELECT_NEW) {
        wr(c, item, ITEM_CHOICE, 4);
        return Ok(());
    }
    // The account word is read again after the first hash compare, as the old body did.
    if rd(c, this, dup::EXISTING) == 0 {
        let name = rd(c, item, ITEM_NAME_HASH) as u32;
        if name == crate::ui_boundaries::str_hash(c, DUP_NAME_TEXT_TITLE) {
            let id = crate::ui_boundaries::str_hash(c, DUP_ID_TITLE);
            return crate::text_support::set_text_id(c, item, u64::from(id));
        }
        if rd(c, this, dup::EXISTING) == 0 {
            let name = rd(c, item, ITEM_NAME_HASH) as u32;
            if name == crate::ui_boundaries::str_hash(c, DUP_NAME_STATIC_MENU) {
                let id = crate::ui_boundaries::str_hash(c, DUP_ID_SUGGESTED);
                return crate::text_support::set_text_id(c, item, u64::from(id));
            }
        }
    }
    for choice in 0..4u64 {
        let text = sprintf_guest_format(c, DUP_FORMAT_SELECT_NAME, &[Arg::Int(choice)]);
        let name = rd(c, item, ITEM_NAME_HASH) as u32;
        if name == crate::ui_boundaries::str_hash_bytes(&text) {
            crate::text_support::set_string_bytes(c, item, &text)?;
            wr(c, item, ITEM_CHOICE, choice);
            return Ok(());
        }
    }
    Ok(())
}
pub fn dup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, dup_on_widget_created_a_entry)
}

fn dup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    dup_on_widget_created(c, this, item)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// n47 f7c: the card error popup, the config list, the name suggestions and `AsyncFile_Shutdown`.

/// The NUL-terminated UTF-16 text at `address` (at most 0x4000 units).
fn wide_text_at(c: &mut Cpu, address: u32) -> Vec<u16> {
    let mut text = Vec::new();
    while text.len() < 0x4000 {
        let unit = c.lhu(address.wrapping_add(2 * text.len() as u32)) as u16;
        if unit == 0 {
            break;
        }
        text.push(unit);
    }
    text
}

/// Store `text` and its terminator at `address` (a buffer the guest keeps a pointer to, or one
/// lent to a single call).
fn store_wide_text(c: &mut Cpu, address: u32, text: &[u16]) {
    for (k, &unit) in text.iter().enumerate() {
        c.sh(address.wrapping_add(2 * k as u32), u64::from(unit));
    }
    c.sh(address.wrapping_add(2 * text.len() as u32), 0);
}

/// The ASCII text at `address` up to its NUL (at most `limit` bytes).
fn ascii_text_at(c: &mut Cpu, address: u32, limit: u32) -> Vec<u8> {
    let mut text = Vec::new();
    while (text.len() as u32) < limit {
        let byte = c.lbu(address.wrapping_add(text.len() as u32)) as u8;
        if byte == 0 {
            break;
        }
        text.push(byte);
    }
    text
}

/// `"kT_..."` names of the card error popup (hashed by `StrHash`; the localised strings are looked
/// up through the string owner by `localised`).
const CARD_ERR_NAME: u32 = 0x0046_3f08;
const CARD_ERR_FORMAT_NOT_DETECTED: u32 = 0x0046_3f20;
const CARD_ERR_FORMAT_NOT_FORMATTED: u32 = 0x0045_dc90;
const CARD_ERR_FORMAT_CORRUPT: u32 = 0x0046_3f70;
const CARD_ERR_KEY_DIFFERENT: u32 = 0x0046_2688;
const CARD_ERR_KEY_RETRY: u32 = 0x0045_dcd8;
const CARD_ERR_KEY_CONTINUE: u32 = 0x0045_f7e0;
const CARD_ERR_KEY_CANCEL: u32 = 0x0046_2c88;

/// `cFEStateNetConfig_ShowCardErrorPopup(this, popup_id, error, slot)` (0x1b4888): fill the
/// popup of `cFEStateNet_GetPopup` with the message for a memory card error (2 not detected, 0x14
/// not formatted, 0x18 corrupt, 6 a different card; anything else leaves the text as it was),
/// give it the Retry button and a Continue (or, after a numbered card, Cancel) button, and show
/// it. The texts are the owned UTF-16 formatter's: the card number (`"%d"` of `slot + 1`) is a
/// Rust value, the localised strings are read as values, and the result is written once into
/// the state's wide text buffer (`this + 0x71c`), which the popup keeps a pointer to. `slot` is
/// compared as the whole 64-bit register (-1 means "no card number"), as the old body did.
pub fn net_config_show_card_error_popup(
    c: &mut Cpu,
    this: u64,
    popup_id: u64,
    error: u64,
    slot: u64,
) -> Flow {
    let popup = call(c, POPUP_BUILD, &[this])?;
    let info = sx(at(popup, 0xbc));
    let text_address = at(this, net::TEXT);
    let mut numbered = false;
    let number = (slot as u32).wrapping_add(1);
    match error {
        2 => {
            let (count, later) = if slot == u64::MAX {
                (1, false)
            } else {
                (number, true)
            };
            numbered = later;
            let name = localised(c, CARD_ERR_NAME)?;
            let format = localised(c, CARD_ERR_FORMAT_NOT_DETECTED)?;
            let name_text = wide_text_at(c, name as u32);
            let text = ustr_sprintf_guest_format(
                c,
                format as u32,
                &[WArg::Int(count), WArg::Wide(Some(name_text.as_slice()))],
            );
            store_wide_text(c, text_address, &text);
            wr(c, popup, 0xc4, sx(text_address));
            wr(c, popup, 0xc0, 1);
        }
        0x14 => {
            let Some(card) = card_number_text(c, number) else {
                return Ok(());
            };
            let format = localised(c, CARD_ERR_FORMAT_NOT_FORMATTED)?;
            let text =
                ustr_sprintf_guest_format(c, format as u32, &[WArg::Wide(Some(card.as_slice()))]);
            store_wide_text(c, text_address, &text);
            wr(c, popup, 0xc4, sx(text_address));
            wr(c, popup, 0xc0, 1);
        }
        0x18 => {
            let Some(card) = card_number_text(c, number) else {
                return Ok(());
            };
            let name = localised(c, CARD_ERR_NAME)?;
            let format = localised(c, CARD_ERR_FORMAT_CORRUPT)?;
            let name_text = wide_text_at(c, name as u32);
            let text = ustr_sprintf_guest_format(
                c,
                format as u32,
                &[
                    WArg::Wide(Some(name_text.as_slice())),
                    WArg::Wide(Some(card.as_slice())),
                ],
            );
            store_wide_text(c, text_address, &text);
            wr(c, popup, 0xc4, sx(text_address));
            wr(c, popup, 0xc0, 1);
        }
        6 => {
            let hash = call(c, HASH, &[u64::from(CARD_ERR_KEY_DIFFERENT)])?;
            wr(c, popup, 0xc4, hash);
            wr(c, popup, 0xc0, 3);
        }
        _ => {}
    }
    wr(c, popup, 0xbc, 2);
    let hash = call(c, HASH, &[u64::from(CARD_ERR_KEY_RETRY)])?;
    call(c, POPUP_SET_HASH, &[info, 0, hash])?;
    let second = if numbered {
        CARD_ERR_KEY_CANCEL
    } else {
        CARD_ERR_KEY_CONTINUE
    };
    let hash = call(c, HASH, &[u64::from(second)])?;
    call(c, POPUP_SET_HASH, &[info, 1, hash])?;
    wr(c, info, 0x94, popup_id);
    wr(c, info, 0xa8, 0);
    call(c, POPUP_SHOW, &[this, popup])?;
    Ok(())
}
pub fn net_config_show_card_error_popup_a(c: &mut Cpu) {
    adapt(c, net_config_show_card_error_popup_a_entry)
}

fn net_config_show_card_error_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup_id = a.d(1);
    let error = a.d(2);
    let slot = a.d(3);
    net_config_show_card_error_popup(c, this, popup_id, error, slot)?;
    Ok(Out::VOID)
}

/// `UStr_SprintfAsciiFmt(buf, "%d", number)` as an owned text; a format fault halts the machine.
fn card_number_text(c: &mut Cpu, number: u32) -> Option<Vec<u16>> {
    let format = ascii_text_at(c, CHECKING_CARD_NUMBER_FORMAT, 0x400);
    match ustr_sprintf_ascii_checked(&format, &[WArg::Int(number)]) {
        Ok(text) => Some(text),
        Err(_) => {
            c.fatal(
                NET_ERROR_POPUP,
                "ShowCardErrorPopup: card number format fault",
            );
            None
        }
    }
}

const LOAD_QUERY_CONNECTIONS: u32 = 0x0025_5f20;
/// `gp - 0x1560`: one word per card (the toggle selects it); `gp - 0x238`: the query owner;
/// `gp - 0x234`: the number of configurations the query found.
const LOAD_CARD_TABLE_GP: i32 = -0x1560;
const LOAD_QUERY_OWNER_GP: i32 = -0x238;
const LOAD_FOUND_GP: i32 = -0x234;
/// `"List"` (the screen's list widget name) and the row number format (`"%d "`).
const LOAD_LIST_NAME: u32 = 0x0046_3f88;
const LOAD_ROW_NUMBER_FORMAT: u32 = 0x004a_1b98;
const FIND_WIDGET: u32 = 0x0039_d860;
/// The list widget's size query (virtual slot `0xa0`: `(this, &out_width)`).
const LIST_SIZE_SLOT: u32 = 0xa0;
const LIST_FONT: u32 = 0x0039_9920;
const FONT_MEASURE: u32 = 0x0039_1fb0;
const LIST_ADD_WIDE: u32 = 0x0039_a4b0;
const LIST_ADD_ASCII: u32 = 0x0039_a3f8;
/// The configurations' names (UTF-8) and their ASCII rows, `0x100` bytes each.
const CONFIG_NAMES: u32 = 0x0053_67d2;
const CONFIG_ROWS: u32 = 0x0053_6794;
/// The list's rows hold 0x40 UTF-16 units.
const ROW_UNITS: u32 = 0x40;
const NET_CONFIG_POPUP_DELAY_FRAMES: u32 = 15;

/// `Utf8_GetSeqLen(lead)`: one more than the lead byte's leading one bits, at most 7.
fn utf8_seq_len(lead: u8) -> u32 {
    let mut v1 = u32::from(lead);
    let mut count = 1u32;
    if v1 & 0x80 != 0 {
        v1 = (v1 << 1) as i32 as u32;
        loop {
            count += 1;
            let within = count < 7;
            v1 &= 0xff;
            if !within {
                break;
            }
            let cont = v1 & 0x80 != 0;
            v1 = (v1 << 1) as i32 as u32;
            if !cont {
                break;
            }
        }
    }
    count
}

/// `Utf8DecodeToUCS2(dst, 0x40, src)` as an owned value: the UCS-2 units (without the
/// terminator) of the NUL-terminated UTF-8 `bytes`, at most `ROW_UNITS - 1` of them. A sequence of
/// four or more bytes stores no unit (the SDK's width of a four-byte lead is 5) and does not
/// advance the output; a stray continuation byte as a lead (width 2) advances it without storing:
/// the old buffer word stays, which is undefined data (not reproduced: it is a zero unit here and
/// the fixtures keep to well-formed text).
fn utf8_name_units(bytes: &[u8]) -> Vec<u16> {
    let byte = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let limit = (ROW_UNITS - 1) as usize;
    let mut out = Vec::new();
    let mut offset = 0usize;
    if byte(0) != 0 {
        loop {
            let first = u32::from(byte(offset));
            let (width, unit) = if first & 0x80 == 0 {
                (1u32, Some(first as u16))
            } else if first & 0xe0 == 0xc0 {
                let b1 = u32::from(byte(offset + 1));
                (2, Some((((first & 0x1f) << 6) | (b1 & 0x3f)) as u16))
            } else if first & 0xf0 == 0xe0 {
                let b1 = u32::from(byte(offset + 1));
                let b2 = u32::from(byte(offset + 2));
                (
                    3,
                    Some((((first & 0x0f) << 12) | ((b1 & 0x3f) << 6) | (b2 & 0x3f)) as u16),
                )
            } else {
                (utf8_seq_len(first as u8), None)
            };
            offset += width as usize;
            if width <= 3 {
                out.push(unit.unwrap_or(0));
            }
            if byte(offset) == 0 || out.len() >= limit {
                break;
            }
        }
    }
    out
}

/// One row of the configuration list (`i` is the row, `count` the number of configurations): the
/// wide row is the `"<n> "` prefix (several configurations only) and the UTF-8 name wrapped to the
/// width left after it, added to the list with data `i + 0x14`; the ASCII row follows with data
/// `i + 0x1e`. `scale` are the list font scale words the old body copied out of the list widget
/// before the loop, `width` the list's width word the size query wrote.
fn load_config_row(
    c: &mut Cpu,
    this: u64,
    i: u64,
    count: u64,
    scale: (u32, u32),
    width: u32,
) -> Flow {
    let name_address = CONFIG_NAMES.wrapping_add((i as u32) << 8);
    let ascii_address = CONFIG_ROWS.wrapping_add((i as u32) << 8);
    let name_bytes = ascii_text_at(c, name_address, 0x103);
    let (prefix, room) = if (count as i64) < 2 {
        (Vec::new(), width)
    } else {
        let prefix = sprintf_guest_format(c, LOAD_ROW_NUMBER_FORMAT, &[Arg::Int(i + 1)]);
        let widget = rd(c, this, net::F6E8);
        let font = call(c, LIST_FONT, &[widget])?;
        c.f[12] = scale.0;
        c.f[13] = scale.1;
        // The number text and the callee's out cell, lent to the one measuring call.
        lend(c, 0x40, |c, buffer| {
            for (k, &byte) in prefix.iter().enumerate() {
                c.sb(buffer.wrapping_add(k as u32), u64::from(byte));
            }
            c.sb(buffer.wrapping_add(prefix.len() as u32), 0);
            call(
                c,
                FONT_MEASURE,
                &[font, sx(buffer), sx(buffer.wrapping_add(0x20)), 1],
            )
        })?;
        let measured = c.f[0];
        (prefix, ssx3_ee_rt::float::value::sub(width, measured))
    };
    let name_units = utf8_name_units(&name_bytes);
    let prefix_units = crate::ui_runtime_support::ui_ascii_to_wide_bytes(&prefix);
    let widget = rd(c, this, net::F6E8);
    let font = call(c, LIST_FONT, &[widget])?;
    let max = ROW_UNITS.wrapping_sub(prefix.len() as u32);
    lend(c, 0x100, |c, buffer| {
        let row = buffer;
        let name = buffer.wrapping_add(0x80);
        store_wide_text(c, row, &prefix_units);
        store_wide_text(c, name, &name_units);
        ssx3_game_render::font_5::font_find_line_break_w(
            c,
            font as u32,
            sx(name),
            row.wrapping_add(2 * prefix.len() as u32),
            max,
            ssx3_game_base::ps2f::FpuF32(scale.0),
            ssx3_game_base::ps2f::FpuF32(room),
        );
        // The scale and the width stay in f12/f13 for the register-level callee that follows,
        // as the old body left them.
        c.f[12] = scale.0;
        c.f[13] = room;
        let list = rd(c, this, net::F6E8);
        call(c, LIST_ADD_WIDE, &[list, sx(row), i + 0x14])
    })?;
    // The old body compared the first row text with a global string (`strcmp`, a pure libc
    // call) and added the ASCII row on both outcomes: the compare has no effect.
    let list = rd(c, this, net::F6E4);
    call(c, LIST_ADD_ASCII, &[list, sx(ascii_address), i + 0x1e])?;
    Ok(())
}

/// `cFEStateNetConfig_LoadConfigList(this)` (0x1b4cd8): query the configurations of the selected
/// card (the count is capped at 4 and kept at `+0x6d4`) and fill the list: none or an error on
/// the first try selects card 1 and shows the "checking card" popup; no configurations arm the
/// popup delay (state 5); an error after a retry shows the load error popup, else goes back to
/// card 0 with the delay; otherwise one list row per configuration, then the list is shown. The
/// list widget's width (a float the size query writes into a lent cell: a virtual slot is a real
/// boundary) and the font scale words are Rust values.
pub fn net_config_load_config_list(c: &mut Cpu, this: u64) -> Flow {
    let toggle = c.lw(global(c, NET_TOGGLE_GP));
    let table = global(c, LOAD_CARD_TABLE_GP);
    let card = c.lw((toggle as u32).wrapping_shl(2).wrapping_add(table));
    let owner = c.lw(global(c, LOAD_QUERY_OWNER_GP));
    call(c, LOAD_QUERY_CONNECTIONS, &[owner, card])?;
    let found = c.lw(global(c, LOAD_FOUND_GP));
    wr(c, this, net::F6D4, found);
    if (found as i64) >= 5 {
        wr(c, this, net::F6D4, 4);
    }
    let count = rd(c, this, net::F6D4);
    let delay = u64::from(ssx3_game_base::tick::ticks_from_frames60(
        c,
        NET_CONFIG_POPUP_DELAY_FRAMES,
    ));
    if (count as i64) <= 0 {
        if c.lw(global(c, NET_TOGGLE_GP)) == 0 {
            // First try: card 1 and the "checking card" popup.
            c.sw(global(c, NET_TOGGLE_GP), 1);
            call(c, NET_CHECKING_POPUP, &[this, 2])?;
            let queried = rd(c, this, net::F6D4);
            wr(c, this, net::STATE, 1);
            wr(c, this, net::ERROR, queried);
            return Ok(());
        }
        if count != 0 {
            if rd(c, this, net::ERROR) != 0 {
                // The old body leaves the (negative) configuration count in `a1`: the error code.
                call(c, NET_LOAD_ERROR, &[this, count])?;
                wr(c, this, net::STATE, 0);
            } else {
                c.sw(global(c, NET_TOGGLE_GP), 0);
                wr(c, this, net::STATE, 5);
                wr(c, this, net::RETRIES, delay);
            }
            return Ok(());
        }
    } else {
        let hash = call(c, HASH, &[u64::from(LOAD_LIST_NAME)])?;
        let screen = rd(c, this, net::SCREEN);
        let list = call(c, FIND_WIDGET, &[screen, hash])?;
        // The size query writes the list's width into a lent cell; read it back.
        let width = lend(c, 0x10, |c, out| -> Result<u32, Unwound> {
            vcall(c, list, 8, LIST_SIZE_SLOT, &[sx(out)])?;
            Ok(c.lw(out) as u32)
        })?;
        let font_widget = rd(c, this, net::F6E8);
        let scale = (
            c.lw(at(font_widget, 0x50)) as u32,
            c.lw(at(font_widget, 0x54)) as u32,
        );
        if (rd(c, this, net::F6D4) as i64) >= 5 {
            wr(c, this, net::F6D4, 4);
        }
        let mut count = rd(c, this, net::F6D4);
        if (count as i64) > 0 {
            let mut i = 0u64;
            loop {
                load_config_row(c, this, i, count, scale, width)?;
                count = rd(c, this, net::F6D4);
                i += 1;
                if !((i as i64) < (count as i64)) {
                    break;
                }
            }
        }
        let shown = rd(c, this, net::F6D4);
        call(c, NET_LIST_VISIBLE, &[this, shown])?;
    }
    // State 5 with the popup delay.
    wr(c, this, net::RETRIES, delay);
    wr(c, this, net::STATE, 5);
    Ok(())
}
pub fn net_config_load_config_list_a(c: &mut Cpu) {
    adapt(c, net_config_load_config_list_a_entry)
}

fn net_config_load_config_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_config_load_config_list(c, this)?;
    Ok(Out::VOID)
}

const DUP_NAME_SUGGESTION_FORMAT: u32 = 0x0046_4cb8; // "SelectName%d"
const WIDGET_SET_TEXT: u32 = 0x003a_0c50;
/// The state's suggestion table (`+0x6d8`): the word count at `+0x24`, the words from `+0x14`.
const DUP_SUGGESTION_COUNT: u32 = 0x24;
const DUP_SUGGESTION_WORDS: u32 = 0x14;

/// `cFEStateCreateDuplicate_FillNameSuggestions(this)` (0x1bc400): for the four widgets
/// `SelectName0..3` of the screen (the names are formatted and hashed natively) set the text of
/// each to the matching suggestion and show it, or to the placeholder text and hide it when
/// there are fewer suggestions.
pub fn dup_fill_name_suggestions(c: &mut Cpu, this: u64) -> Flow {
    for i in 0..4u64 {
        let name = sprintf_guest_format(c, DUP_NAME_SUGGESTION_FORMAT, &[Arg::Int(i)]);
        let hash = sx(crate::ui_boundaries::str_hash_bytes(&name));
        let screen = rd(c, this, dup::SCREEN);
        let widget = call(c, FIND_WIDGET, &[screen, hash])?;
        if widget == 0 {
            continue;
        }
        let suggestions = rd(c, this, dup::STRINGS);
        let available = rd(c, suggestions, DUP_SUGGESTION_COUNT);
        if (i as i64) < (available as i64) {
            let word = c.lw(at(suggestions, DUP_SUGGESTION_WORDS).wrapping_add((i as u32) << 2));
            call(c, WIDGET_SET_TEXT, &[widget, word])?;
            widget_call(c, widget, WIDGET_SET_STATIC, 0)?;
        } else {
            call(c, WIDGET_SET_TEXT, &[widget, sx(POPUP_TEXT_PTR)])?;
            widget_call(c, widget, WIDGET_SET_STATIC, 1)?;
        }
    }
    Ok(())
}
pub fn dup_fill_name_suggestions_a(c: &mut Cpu) {
    adapt(c, dup_fill_name_suggestions_a_entry)
}

fn dup_fill_name_suggestions_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    dup_fill_name_suggestions(c, this)?;
    Ok(Out::VOID)
}

const ASYNC_CANCEL: u32 = 0x003d_faf0;
const ASYNC_SHUTDOWN: u32 = 0x003d_f570;
/// How many times `AsyncFile_Shutdown` yields for a request that does not complete before the
/// machine halts.
const SHUTDOWN_ROUNDS: u32 = 0x4000;

/// `AsyncFile_Shutdown()` (0x3df570): without a pool nothing happens; otherwise cancel every
/// request record, wait until none has a live operation (servicing the EA timer callbacks when on
/// the current thread, then yielding: both are the native EA thread/timer library), free the pool
/// through the allocator hook and destroy the file mutex. A wait nothing completes halts.
pub fn async_file_shutdown(c: &mut Cpu) -> Flow {
    let pool = c.lw(POOL_BASE);
    if pool == 0 {
        return Ok(());
    }
    if (c.lw(POOL_COUNT) as i64) > 0 {
        let mut done = 0i64;
        let mut offset = 0u32;
        let mut base = pool;
        loop {
            done += 1;
            let id = c.lw((base as u32).wrapping_add(offset));
            offset = offset.wrapping_add(req::SIZE);
            call(c, ASYNC_CANCEL, &[id])?;
            let count = c.lw(POOL_COUNT) as i64;
            base = c.lw(POOL_BASE);
            if !(done < count) {
                break;
            }
        }
    }
    let mut rounds = 0u32;
    loop {
        let mut busy = false;
        if (c.lw(POOL_COUNT) as i64) > 0 {
            let mut record = c.lw(POOL_BASE) as u32;
            let count = c.lw(POOL_COUNT) as u32;
            for _ in 0..count {
                if c.lw(record.wrapping_add(req::OP)) != 0 {
                    busy = true;
                }
                record = record.wrapping_add(req::SIZE);
            }
        }
        if !busy {
            break;
        }
        rounds += 1;
        if rounds > SHUTDOWN_ROUNDS {
            c.fatal(
                ASYNC_SHUTDOWN,
                "AsyncFile_Shutdown: a request never completes",
            );
            return Ok(());
        }
        if ssx3_game_sys::eafile::ea_thread_is_current(c, 0) != 0 {
            ssx3_game_sys::ealib::timer_service_callbacks(c, 0)?;
        }
        ssx3_game_sys::eafile::ea_thread_yield(c, 0)?;
    }
    let free = c.lw(MEM_FREE) as u32;
    let pool = c.lw(POOL_BASE);
    call(c, free, &[pool])?;
    ssx3_game_sys::eafile::ea_mutex_destroy(c, FILE_MUTEX);
    c.sw(POOL_BASE, 0);
    Ok(())
}
pub fn async_file_shutdown_a(c: &mut Cpu) {
    adapt(c, async_file_shutdown_a_entry)
}

fn async_file_shutdown_a_entry(c: &mut Cpu, _: &Args) -> Done {
    async_file_shutdown(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit are not installed yet: the orchestrator installs after the
/// combined qualification (`CANDIDATES`).
/// FEAsyncManager_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fe_async_manager_update_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a39f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fe_async_manager_update_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        if fe_async_manager_update(c, this).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FEAsyncManager_FreeAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fe_async_manager_free_all_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a3c50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fe_async_manager_free_all_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        if fe_async_manager_free_all(c, this).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AsyncFile_Load called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_async_file_load_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003df690;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(async_file_load_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let name = ssx3_ee_rt::cpu::sx(x0);
        let hint = ssx3_ee_rt::cpu::sx(x1);
        if let Ok(value) = async_file_load(c, name, hint) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AsyncFile_LoadInto called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_async_file_load_into_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003df748;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(async_file_load_into_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let name = ssx3_ee_rt::cpu::sx(x0);
        let buffer = ssx3_ee_rt::cpu::sx(x1);
        let size = ssx3_ee_rt::cpu::sx(x2);
        if let Ok(value) = async_file_load_into(c, name, buffer, size) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AsyncFile_Cancel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_async_file_cancel_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003dfaf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(async_file_cancel_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let id = ssx3_ee_rt::cpu::sx(x0);
        if let Ok(value) = async_file_cancel(c, id) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_36e8,
        fe_async_manager_request_texture_a,
        "FEAsyncManager_RequestTexture",
    ),
    (
        0x001a_3768,
        fe_async_manager_request_peak_map_a,
        "FEAsyncManager_RequestPeakMap",
    ),
    (
        0x001a_37f8,
        fe_async_manager_request_session_texture_a,
        "FEAsyncManager_RequestSessionTexture",
    ),
    (
        0x001a_38c0,
        fe_async_manager_cancel_a,
        "FEAsyncManager_Cancel",
    ),
    (
        0x001a_39c0,
        fe_async_manager_get_state_a,
        "FEAsyncManager_GetState",
    ),
    (
        0x001a_39d8,
        fe_async_manager_set_state_a,
        "FEAsyncManager_SetState",
    ),
    (
        0x001a_39f0,
        fe_async_manager_update_a,
        "FEAsyncManager_Update",
    ),
    (
        0x001a_3bf0,
        fe_async_manager_find_free_slot_a,
        "FEAsyncManager_FindFreeSlot",
    ),
    (
        0x001a_3c50,
        fe_async_manager_free_all_a,
        "FEAsyncManager_FreeAll",
    ),
    (
        0x001a_3cd8,
        fe_async_manager_load_slot_a,
        "FEAsyncManager_LoadSlot",
    ),
    (
        0x001a_af90,
        net_config_get_error_text_a,
        "cFEStateNetConfig_GetErrorText",
    ),
    (0x001b_3f78, net_config_ctor_a, "cFEStateNetConfig_ctor"),
    (0x001b_4018, net_config_dtor_a, "cFEStateNetConfig_dtor"),
    (
        0x001b_4168,
        net_config_shutdown_a,
        "cFEStateNetConfig_Shutdown",
    ),
    (
        0x001b_4198,
        net_config_set_state6_a,
        "cFEStateNetConfig_SetState6",
    ),
    (
        0x001b_43a8,
        net_config_check_card_a,
        "cFEStateNetConfig_CheckCard",
    ),
    (
        0x001b_4470,
        net_config_scan_next_card_a,
        "cFEStateNetConfig_ScanNextCard",
    ),
    (
        0x001b_45e8,
        net_config_start_connect_a,
        "cFEStateNetConfig_StartConnect",
    ),
    (
        0x001b_4c00,
        net_config_on_popup_event_passthrough_a,
        "cFEStateNetConfig_OnPopupEventPassthrough",
    ),
    (
        0x001b_4c40,
        net_config_on_retry_popup_event_a,
        "cFEStateNetConfig_OnRetryPopupEvent",
    ),
    (
        0x001b_4fa0,
        net_config_handle_load_error_a,
        "cFEStateNetConfig_HandleLoadError",
    ),
    (
        0x001b_5068,
        net_config_set_list_visible_a,
        "cFEStateNetConfig_SetListVisible",
    ),
    (
        0x001b_5268,
        net_config_start_card_scan_a,
        "cFEStateNetConfig_StartCardScan",
    ),
    (
        0x001b_52c8,
        net_config_on_widget_created_a,
        "cFEStateNetConfig_OnWidgetCreated",
    ),
    (
        0x001b_54b8,
        net_config_menu_setup_a,
        "cFEStateNetConfig_v25",
    ),
    (
        0x001b_55b0,
        net_config_on_connecting_popup_event_a,
        "cFEStateNetConfig_OnConnectingPopupEvent",
    ),
    (
        0x001b_5740,
        net_config_on_disconnect_popup_event_a,
        "cFEStateNetConfig_OnDisconnectPopupEvent",
    ),
    (
        0x001b_5830,
        net_config_on_auth_popup_event_a,
        "cFEStateNetConfig_OnAuthPopupEvent",
    ),
    (
        0x001b_5cf8,
        net_config_on_info_popup_closed_a,
        "cFEStateNetConfig_OnInfoPopupClosed",
    ),
    (
        0x001b_5d58,
        net_config_on_child_event_a,
        "cFEStateNetConfig_OnChildEvent",
    ),
    (
        0x001b_5e28,
        net_config_widget_command_a,
        "cFEStateNetConfig_v31",
    ),
    (0x001b_6078, net_config_v21_a, "cFEStateNetConfig_v21"),
    (
        0x001b_6080,
        net_config_on_widget_list_box_a,
        "cFEStateNetConfig_onWidgetListBox",
    ),
    (0x001b_bd08, dup_ctor_a, "cFEStateCreateDuplicate_ctor"),
    (0x001b_bd60, dup_init_a, "cFEStateCreateDuplicate_Init"),
    (0x001b_bde0, dup_update_a, "cFEStateCreateDuplicate_Update"),
    (0x001b_c190, dup_menu_setup_a, "cFEStateCreateDuplicate_v25"),
    (
        0x001b_c290,
        dup_submit_account_a,
        "cFEStateCreateDuplicate_SubmitAccount",
    ),
    (
        0x001b_c300,
        dup_submit_persona_name_a,
        "cFEStateCreateDuplicate_SubmitPersonaName",
    ),
    (
        0x001b_c6a0,
        dup_on_child_event_a,
        "cFEStateCreateDuplicate_OnChildEvent",
    ),
    (
        0x001b_c728,
        dup_on_error_popup_event_a,
        "cFEStateCreateDuplicate_OnErrorPopupEvent",
    ),
    (
        0x001b_c818,
        dup_on_save_account_answer_a,
        "cFEStateCreateDuplicate_OnSaveAccountAnswer",
    ),
    (
        0x001b_c990,
        dup_on_created_popup_event_a,
        "cFEStateCreateDuplicate_OnCreatedPopupEvent",
    ),
    (0x003d_ee70, async_file_pool_push_a, "AsyncFile_PoolPush"),
    (0x003d_eed8, async_file_pool_pop_a, "AsyncFile_PoolPop"),
    (
        0x003d_ef40,
        async_file_assign_serial_a,
        "AsyncFile_AssignSerial",
    ),
    (0x003d_efc0, async_file_free_a, "AsyncFile_Free"),
    (0x003d_f028, async_file_finish_a, "AsyncFile_Finish"),
    (0x003d_f0b8, async_file_on_close_a, "AsyncFile_OnClose"),
    (
        0x003d_f0f0,
        async_file_on_read_chunk_a,
        "AsyncFile_OnReadChunk",
    ),
    (0x003d_f1e0, async_file_on_size_a, "AsyncFile_OnSize"),
    (0x003d_f2c0, async_file_on_open_a, "AsyncFile_OnOpen"),
    (
        0x003d_f3c0,
        async_file_on_read_range_chunk_a,
        "AsyncFile_OnReadRangeChunk",
    ),
    (0x003d_f488, async_file_init_a, "AsyncFile_Init"),
    (0x003d_f690, async_file_load_a, "AsyncFile_Load"),
    (0x003d_f748, async_file_load_into_a, "AsyncFile_LoadInto"),
    (0x003d_f808, async_file_read_range_a, "AsyncFile_ReadRange"),
    (
        0x003d_f8e8,
        async_file_set_callback_a,
        "AsyncFile_SetCallback",
    ),
    (0x003d_faf0, async_file_cancel_a, "AsyncFile_Cancel"),
    (
        0x001bbe00,
        dup_on_widget_created_a,
        "cFEStateCreateDuplicate_OnWidgetCreated",
    ),
    (
        0x001b_47c0,
        net_config_show_checking_card_popup_a,
        "cFEStateNetConfig_ShowCheckingCardPopup",
    ),
    (0x001b_40d0, net_config_init_a, "cFEStateNetConfig_Init"),
    (0x001b_41a8, net_config_update_a, "cFEStateNetConfig_Update"),
    (
        0x001b_5a58,
        net_config_on_login_popup_event_a,
        "cFEStateNetConfig_OnLoginPopupEvent",
    ),
    (
        0x001b_60a8,
        net_config_on_widget_action_a,
        "cFEStateNetConfig_OnWidgetAction",
    ),
    (
        0x001b_bf18,
        dup_on_widget_action_a,
        "cFEStateCreateDuplicate_OnWidgetAction",
    ),
    (
        0x001b_c4f0,
        dup_widget_command_a,
        "cFEStateCreateDuplicate_v31",
    ),
    (
        0x001b_5bd8,
        net_config_on_create_config_popup_event_a,
        "cFEStateNetConfig_OnCreateConfigPopupEvent",
    ),
    (
        0x001b_4888,
        net_config_show_card_error_popup_a,
        "cFEStateNetConfig_ShowCardErrorPopup",
    ),
    (
        0x001b_4cd8,
        net_config_load_config_list_a,
        "cFEStateNetConfig_LoadConfigList",
    ),
    (
        0x001b_c400,
        dup_fill_name_suggestions_a,
        "cFEStateCreateDuplicate_FillNameSuggestions",
    ),
    (0x003d_f570, async_file_shutdown_a, "AsyncFile_Shutdown"),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_36e8,
        fe_async_manager_request_texture_a,
        "FEAsyncManager_RequestTexture",
    ),
    (
        0x001a_3768,
        fe_async_manager_request_peak_map_a,
        "FEAsyncManager_RequestPeakMap",
    ),
    (
        0x001a_37f8,
        fe_async_manager_request_session_texture_a,
        "FEAsyncManager_RequestSessionTexture",
    ),
    (
        0x001a_38c0,
        fe_async_manager_cancel_a,
        "FEAsyncManager_Cancel",
    ),
    (
        0x001a_39c0,
        fe_async_manager_get_state_a,
        "FEAsyncManager_GetState",
    ),
    (
        0x001a_39d8,
        fe_async_manager_set_state_a,
        "FEAsyncManager_SetState",
    ),
    (
        0x001a_39f0,
        fe_async_manager_update_a,
        "FEAsyncManager_Update",
    ),
    (
        0x001a_3bf0,
        fe_async_manager_find_free_slot_a,
        "FEAsyncManager_FindFreeSlot",
    ),
    (
        0x001a_3c50,
        fe_async_manager_free_all_a,
        "FEAsyncManager_FreeAll",
    ),
    (
        0x001a_3cd8,
        fe_async_manager_load_slot_a,
        "FEAsyncManager_LoadSlot",
    ),
    (
        0x001a_af90,
        net_config_get_error_text_a,
        "cFEStateNetConfig_GetErrorText",
    ),
    (0x001b_3f78, net_config_ctor_a, "cFEStateNetConfig_ctor"),
    (0x001b_4018, net_config_dtor_a, "cFEStateNetConfig_dtor"),
    (0x001b_40d0, net_config_init_a, "cFEStateNetConfig_Init"),
    (
        0x001b_4168,
        net_config_shutdown_a,
        "cFEStateNetConfig_Shutdown",
    ),
    (
        0x001b_4198,
        net_config_set_state6_a,
        "cFEStateNetConfig_SetState6",
    ),
    (0x001b_41a8, net_config_update_a, "cFEStateNetConfig_Update"),
    (
        0x001b_43a8,
        net_config_check_card_a,
        "cFEStateNetConfig_CheckCard",
    ),
    (
        0x001b_4470,
        net_config_scan_next_card_a,
        "cFEStateNetConfig_ScanNextCard",
    ),
    (
        0x001b_45e8,
        net_config_start_connect_a,
        "cFEStateNetConfig_StartConnect",
    ),
    (
        0x001b_4c00,
        net_config_on_popup_event_passthrough_a,
        "cFEStateNetConfig_OnPopupEventPassthrough",
    ),
    (
        0x001b_4c40,
        net_config_on_retry_popup_event_a,
        "cFEStateNetConfig_OnRetryPopupEvent",
    ),
    (
        0x001b_4fa0,
        net_config_handle_load_error_a,
        "cFEStateNetConfig_HandleLoadError",
    ),
    (
        0x001b_5068,
        net_config_set_list_visible_a,
        "cFEStateNetConfig_SetListVisible",
    ),
    (
        0x001b_5268,
        net_config_start_card_scan_a,
        "cFEStateNetConfig_StartCardScan",
    ),
    (
        0x001b_52c8,
        net_config_on_widget_created_a,
        "cFEStateNetConfig_OnWidgetCreated",
    ),
    (
        0x001b_54b8,
        net_config_menu_setup_a,
        "cFEStateNetConfig_v25",
    ),
    (
        0x001b_55b0,
        net_config_on_connecting_popup_event_a,
        "cFEStateNetConfig_OnConnectingPopupEvent",
    ),
    (
        0x001b_5740,
        net_config_on_disconnect_popup_event_a,
        "cFEStateNetConfig_OnDisconnectPopupEvent",
    ),
    (
        0x001b_5830,
        net_config_on_auth_popup_event_a,
        "cFEStateNetConfig_OnAuthPopupEvent",
    ),
    (
        0x001b_5a58,
        net_config_on_login_popup_event_a,
        "cFEStateNetConfig_OnLoginPopupEvent",
    ),
    (
        0x001b_5bd8,
        net_config_on_create_config_popup_event_a,
        "cFEStateNetConfig_OnCreateConfigPopupEvent",
    ),
    (
        0x001b_5cf8,
        net_config_on_info_popup_closed_a,
        "cFEStateNetConfig_OnInfoPopupClosed",
    ),
    (
        0x001b_5d58,
        net_config_on_child_event_a,
        "cFEStateNetConfig_OnChildEvent",
    ),
    (
        0x001b_5e28,
        net_config_widget_command_a,
        "cFEStateNetConfig_v31",
    ),
    (0x001b_6078, net_config_v21_a, "cFEStateNetConfig_v21"),
    (
        0x001b_6080,
        net_config_on_widget_list_box_a,
        "cFEStateNetConfig_onWidgetListBox",
    ),
    (
        0x001b_60a8,
        net_config_on_widget_action_a,
        "cFEStateNetConfig_OnWidgetAction",
    ),
    (0x001b_bd08, dup_ctor_a, "cFEStateCreateDuplicate_ctor"),
    (0x001b_bd60, dup_init_a, "cFEStateCreateDuplicate_Init"),
    (0x001b_bde0, dup_update_a, "cFEStateCreateDuplicate_Update"),
    (
        0x001b_be00,
        dup_on_widget_created_a,
        "cFEStateCreateDuplicate_OnWidgetCreated",
    ),
    (
        0x001b_bf18,
        dup_on_widget_action_a,
        "cFEStateCreateDuplicate_OnWidgetAction",
    ),
    (0x001b_c190, dup_menu_setup_a, "cFEStateCreateDuplicate_v25"),
    (
        0x001b_c290,
        dup_submit_account_a,
        "cFEStateCreateDuplicate_SubmitAccount",
    ),
    (
        0x001b_c300,
        dup_submit_persona_name_a,
        "cFEStateCreateDuplicate_SubmitPersonaName",
    ),
    (
        0x001b_c4f0,
        dup_widget_command_a,
        "cFEStateCreateDuplicate_v31",
    ),
    (
        0x001b_c6a0,
        dup_on_child_event_a,
        "cFEStateCreateDuplicate_OnChildEvent",
    ),
    (
        0x001b_c728,
        dup_on_error_popup_event_a,
        "cFEStateCreateDuplicate_OnErrorPopupEvent",
    ),
    (
        0x001b_c818,
        dup_on_save_account_answer_a,
        "cFEStateCreateDuplicate_OnSaveAccountAnswer",
    ),
    (
        0x001b_c990,
        dup_on_created_popup_event_a,
        "cFEStateCreateDuplicate_OnCreatedPopupEvent",
    ),
    (0x003d_ee70, async_file_pool_push_a, "AsyncFile_PoolPush"),
    (0x003d_eed8, async_file_pool_pop_a, "AsyncFile_PoolPop"),
    (
        0x003d_ef40,
        async_file_assign_serial_a,
        "AsyncFile_AssignSerial",
    ),
    (0x003d_efc0, async_file_free_a, "AsyncFile_Free"),
    (0x003d_f028, async_file_finish_a, "AsyncFile_Finish"),
    (0x003d_f0b8, async_file_on_close_a, "AsyncFile_OnClose"),
    (
        0x003d_f0f0,
        async_file_on_read_chunk_a,
        "AsyncFile_OnReadChunk",
    ),
    (0x003d_f1e0, async_file_on_size_a, "AsyncFile_OnSize"),
    (0x003d_f2c0, async_file_on_open_a, "AsyncFile_OnOpen"),
    (
        0x003d_f3c0,
        async_file_on_read_range_chunk_a,
        "AsyncFile_OnReadRangeChunk",
    ),
    (0x003d_f488, async_file_init_a, "AsyncFile_Init"),
    (0x003d_f690, async_file_load_a, "AsyncFile_Load"),
    (0x003d_f748, async_file_load_into_a, "AsyncFile_LoadInto"),
    (0x003d_f808, async_file_read_range_a, "AsyncFile_ReadRange"),
    (
        0x003d_f8e8,
        async_file_set_callback_a,
        "AsyncFile_SetCallback",
    ),
    (0x003d_faf0, async_file_cancel_a, "AsyncFile_Cancel"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    // Fixture map (this unit's assigned range 0x0108_0000..0x010c_0000, gate 0x0108_f000).
    const BASE: u32 = 0x0108_0000;
    const GATE: u32 = 0x0108_f000;
    const MAGIC: u32 = 0x4e31_3503;
    const CTRL: u32 = BASE + 0x1_0000;
    const CALL_COUNT: u32 = CTRL;
    const ENTRY_WORD: u32 = CTRL + 4;
    const UNWIND_AT: u32 = CTRL + 8;
    const RESULT: u32 = CTRL + 0x10;
    const ANSWERS: u32 = CTRL + 0x100;
    const JOURNAL: u32 = CTRL + 0x1000;
    const LIST: u32 = BASE + 0x1_8000;
    const NODE: u32 = BASE + 0x1_8100;
    const NODE2: u32 = BASE + 0x1_8200;
    const THIS: u32 = BASE + 0x2_0000;
    const ITEM: u32 = BASE + 0x2_2000;
    const MSG: u32 = BASE + 0x2_3000;
    const SCRATCH: u32 = BASE + 0x2_4000;
    const ENGINE: u32 = BASE + 0x2_8000;
    const ENGINE_TABLE: u32 = BASE + 0x2_8400;
    const CONN: u32 = BASE + 0x2_8800;
    const CONN_TABLE: u32 = BASE + 0x2_8c00;
    const STRINGS_OWNER: u32 = BASE + 0x2_9000;
    const STRINGS_MANAGER: u32 = BASE + 0x2_9400;
    const STRINGS_TABLE: u32 = BASE + 0x2_9800;
    const WIDGETS: u32 = BASE + 0x2_a000;
    const WIDGET_TABLE: u32 = BASE + 0x2_9c00;
    const ACCOUNT: u32 = BASE + 0x2_b000;
    const SESSION: u32 = BASE + 0x2_b400;
    const POOL: u32 = BASE + 0x3_0000;
    /// The names the three requests format (see `request_strings`).
    const NAMES: u32 = BASE + 0x2_c000;
    const MAX_CALLS: u32 = 240;
    const SPRINTF: u32 = 0x0041_7828;
    /// The requests whose `sprintf` the typed side folds into Rust.
    const REQUESTS: [u32; 3] = [0x001a_36e8, 0x001a_3768, 0x001a_37f8];

    const KINDS: [u64; 14] = [
        0xf,
        0x10,
        0x11,
        0x14,
        0x15,
        0x16,
        0x17,
        0xe,
        5,
        6,
        0x1_0000_0016,
        0xffff_ffff_ffff_fff1,
        0x13,
        0x12,
    ];
    const IDS: [u64; 14] = [
        0x80e,
        0x81a,
        0x81b,
        0x81c,
        0x82c,
        0x840,
        0x841,
        0x842,
        0x843,
        0x844,
        0x81f,
        0x820,
        0x7ff,
        0xffff_ffff,
    ];
    const ERRORS: [u64; 16] = [
        0,
        1,
        u64::MAX,
        (-14i64) as u64,
        (-15i64) as u64,
        (-16i64) as u64,
        (-21i64) as u64,
        (-22i64) as u64,
        (-199i64) as u64,
        (-200i64) as u64,
        (-201i64) as u64,
        5,
        0x1_0000_0000,
        (-13i64) as u64,
        (-2i64) as u64,
        0xffff_ffff,
    ];
    const COMMANDS: [u64; 9] = [
        0x105,
        0x115,
        0x116,
        0x114,
        0x117,
        0x200,
        u64::MAX,
        0x105,
        0x1_0000_0115,
    ];
    const TAGS: [u32; 14] = [
        0,
        0x2d64_6576,
        0x2d61_7468,
        0x2d63_6667,
        0x2d69_6e69,
        0x2d64_6966,
        0x2d74_6f6e,
        0x2d62_7379,
        0x2d63_6f6e,
        0x2d3f_3f3f,
        0x2d64_6e73,
        0x7469_6d65,
        0x1234,
        0x8000_0000,
    ];
    const WIDGET_NAMES: [u32; 12] = [
        0x0046_3f98,
        0x0046_1520,
        0x0046_3fb0,
        0x0046_3fc0,
        0x0046_3f88,
        0x0046_3fd8,
        0x0046_3ff0,
        0x0046_4000,
        0x0046_4010,
        0x0046_4020,
        0,
        0,
    ];

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    gated_fakes!(
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_00154760,
            ssx3_ee::s01::OVERRIDE_00154760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_4760
        ),
        (
            fake_00194a60,
            ssx3_ee::s02::OVERRIDE_00194A60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_4a60
        ),
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            ssx3_ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ),
        (
            fake_001a86e8,
            ssx3_ee::s03::OVERRIDE_001A86E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_86e8
        ),
        (
            fake_001a8768,
            ssx3_ee::s03::OVERRIDE_001A8768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8768
        ),
        (
            fake_001a8770,
            ssx3_ee::s03::OVERRIDE_001A8770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8770
        ),
        (
            fake_001a8918,
            ssx3_ee::s03::OVERRIDE_001A8918,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8918
        ),
        (
            fake_001a8a40,
            ssx3_ee::s03::OVERRIDE_001A8A40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8a40
        ),
        (
            fake_001a8e40,
            ssx3_ee::s03::OVERRIDE_001A8E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8e40
        ),
        (
            fake_001a9150,
            ssx3_ee::s03::OVERRIDE_001A9150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9150
        ),
        (
            fake_001a97b8,
            ssx3_ee::s03::OVERRIDE_001A97B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_97b8
        ),
        (
            fake_001a9bc0,
            ssx3_ee::s03::OVERRIDE_001A9BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9bc0
        ),
        (
            fake_001a9c50,
            ssx3_ee::s03::OVERRIDE_001A9C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9c50
        ),
        (
            fake_001aaf90,
            ssx3_ee::s03::OVERRIDE_001AAF90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_af90
        ),
        (
            fake_001ad130,
            ssx3_ee::s03::OVERRIDE_001AD130,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d130
        ),
        (
            fake_001b4198,
            ssx3_ee::s03::OVERRIDE_001B4198,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4198
        ),
        (
            fake_001b43a8,
            ssx3_ee::s03::OVERRIDE_001B43A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_43a8
        ),
        (
            fake_001b4470,
            ssx3_ee::s03::OVERRIDE_001B4470,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4470
        ),
        (
            fake_001b45e8,
            ssx3_ee::s03::OVERRIDE_001B45E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_45e8
        ),
        (
            fake_001b47c0,
            ssx3_ee::s03::OVERRIDE_001B47C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_47c0
        ),
        (
            fake_001b4888,
            ssx3_ee::s03::OVERRIDE_001B4888,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4888
        ),
        (
            fake_001b4c00,
            ssx3_ee::s03::OVERRIDE_001B4C00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4c00
        ),
        (
            fake_001b4c40,
            ssx3_ee::s03::OVERRIDE_001B4C40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4c40
        ),
        (
            fake_001b4cd8,
            ssx3_ee::s03::OVERRIDE_001B4CD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4cd8
        ),
        (
            fake_001b4fa0,
            ssx3_ee::s03::OVERRIDE_001B4FA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4fa0
        ),
        (
            fake_001b5068,
            ssx3_ee::s03::OVERRIDE_001B5068,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5068
        ),
        (
            fake_001b5268,
            ssx3_ee::s03::OVERRIDE_001B5268,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5268
        ),
        (
            fake_001b55b0,
            ssx3_ee::s03::OVERRIDE_001B55B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_55b0
        ),
        (
            fake_001b5740,
            ssx3_ee::s03::OVERRIDE_001B5740,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5740
        ),
        (
            fake_001b5830,
            ssx3_ee::s03::OVERRIDE_001B5830,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5830
        ),
        (
            fake_001b5a58,
            ssx3_ee::s03::OVERRIDE_001B5A58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5a58
        ),
        (
            fake_001b5bd8,
            ssx3_ee::s03::OVERRIDE_001B5BD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5bd8
        ),
        (
            fake_001b5cf8,
            ssx3_ee::s03::OVERRIDE_001B5CF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5cf8
        ),
        (
            fake_001b6288,
            ssx3_ee::s03::OVERRIDE_001B6288,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_6288
        ),
        (
            fake_001b6ab8,
            ssx3_ee::s03::OVERRIDE_001B6AB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_6ab8
        ),
        (
            fake_001b6ed0,
            ssx3_ee::s03::OVERRIDE_001B6ED0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_6ed0
        ),
        (
            fake_001bc290,
            ssx3_ee::s03::OVERRIDE_001BC290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_c290
        ),
        (
            fake_001bc300,
            ssx3_ee::s03::OVERRIDE_001BC300,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_c300
        ),
        (
            fake_001bc400,
            ssx3_ee::s03::OVERRIDE_001BC400,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_c400
        ),
        (
            fake_001bc728,
            ssx3_ee::s03::OVERRIDE_001BC728,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_c728
        ),
        (
            fake_001bc818,
            ssx3_ee::s03::OVERRIDE_001BC818,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_c818
        ),
        (
            fake_001bc990,
            ssx3_ee::s03::OVERRIDE_001BC990,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_c990
        ),
        (
            fake_001bee30,
            ssx3_ee::s03::OVERRIDE_001BEE30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ee30
        ),
        (
            fake_001c57c0,
            ssx3_ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ),
        (
            fake_001ce3c8,
            ssx3_ee::s04::OVERRIDE_001CE3C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_e3c8
        ),
        (
            fake_001da510,
            ssx3_ee::s04::OVERRIDE_001DA510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a510
        ),
        (
            fake_001da528,
            ssx3_ee::s04::OVERRIDE_001DA528,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a528
        ),
        (
            fake_001da530,
            ssx3_ee::s04::OVERRIDE_001DA530,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a530
        ),
        (
            fake_00255f20,
            ssx3_ee::s06::OVERRIDE_00255F20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5f20
        ),
        (
            fake_00256088,
            ssx3_ee::s06::OVERRIDE_00256088,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6088
        ),
        (
            fake_00256c50,
            ssx3_ee::s06::OVERRIDE_00256C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6c50
        ),
        (
            fake_002591b8,
            ssx3_ee::s06::OVERRIDE_002591B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_91b8
        ),
        (
            fake_0025b800,
            ssx3_ee::s06::OVERRIDE_0025B800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b800
        ),
        (
            fake_0025b9c8,
            ssx3_ee::s06::OVERRIDE_0025B9C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b9c8
        ),
        (
            fake_0025c610,
            ssx3_ee::s06::OVERRIDE_0025C610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_c610
        ),
        (
            fake_0025d1b8,
            ssx3_ee::s06::OVERRIDE_0025D1B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d1b8
        ),
        (
            fake_00260f10,
            ssx3_ee::s06::OVERRIDE_00260F10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_0f10
        ),
        (
            fake_00260f80,
            ssx3_ee::s06::OVERRIDE_00260F80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_0f80
        ),
        (
            fake_002613c8,
            ssx3_ee::s06::OVERRIDE_002613C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_13c8
        ),
        (
            fake_00261408,
            ssx3_ee::s06::OVERRIDE_00261408,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1408
        ),
        (
            fake_00261460,
            ssx3_ee::s06::OVERRIDE_00261460,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1460
        ),
        (
            fake_002636a8,
            ssx3_ee::s07::OVERRIDE_002636A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_36a8
        ),
        (
            fake_002636f0,
            ssx3_ee::s07::OVERRIDE_002636F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_36f0
        ),
        (
            fake_00286200,
            ssx3_ee::s07::OVERRIDE_00286200,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_6200
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_b180
        ),
        (
            fake_0028fc38,
            ssx3_ee::s07::OVERRIDE_0028FC38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_fc38
        ),
        (
            fake_0028fc58,
            ssx3_ee::s07::OVERRIDE_0028FC58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_fc58
        ),
        (
            fake_002c22c8,
            ssx3_ee::s08::OVERRIDE_002C22C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_22c8
        ),
        (
            fake_002c2300,
            ssx3_ee::s08::OVERRIDE_002C2300,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2300
        ),
        (
            fake_002c2508,
            ssx3_ee::s08::OVERRIDE_002C2508,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2508
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ),
        (
            fake_002c2718,
            ssx3_ee::s08::OVERRIDE_002C2718,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2718
        ),
        (
            fake_002c67e8,
            ssx3_ee::s08::OVERRIDE_002C67E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_67e8
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ),
        (
            fake_00317e30,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            ssx3_ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e98
        ),
        (
            fake_00318448,
            ssx3_ee::s10::OVERRIDE_00318448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8448
        ),
        (
            fake_003184e8,
            ssx3_ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00391fb0,
            ssx3_ee::s12::OVERRIDE_00391FB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1fb0
        ),
        (
            fake_00392680,
            ssx3_ee::s12::OVERRIDE_00392680,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_2680
        ),
        (
            fake_00397ad8,
            ssx3_ee::s13::OVERRIDE_00397AD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7ad8
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_00399920,
            ssx3_ee::s13::OVERRIDE_00399920,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_9920
        ),
        (
            fake_0039a3f8,
            ssx3_ee::s13::OVERRIDE_0039A3F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a3f8
        ),
        (
            fake_0039a4b0,
            ssx3_ee::s13::OVERRIDE_0039A4B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a4b0
        ),
        (
            fake_0039a670,
            ssx3_ee::s13::OVERRIDE_0039A670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a670
        ),
        (
            fake_0039a7a8,
            ssx3_ee::s13::OVERRIDE_0039A7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7a8
        ),
        (
            fake_0039b960,
            ssx3_ee::s13::OVERRIDE_0039B960,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b960
        ),
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            fake_0039e4a0,
            ssx3_ee::s13::OVERRIDE_0039E4A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e4a0
        ),
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f190
        ),
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_0039f698,
            ssx3_ee::s13::OVERRIDE_0039F698,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f698
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_003dbca0,
            ssx3_ee::s14::OVERRIDE_003DBCA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_bca0
        ),
        (
            fake_003dbe20,
            ssx3_ee::s14::OVERRIDE_003DBE20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_be20
        ),
        (
            fake_003dcf70,
            ssx3_ee::s14::OVERRIDE_003DCF70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_cf70
        ),
        (
            fake_003dd148,
            ssx3_ee::s14::OVERRIDE_003DD148,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d148
        ),
        (
            fake_003dd1d8,
            ssx3_ee::s14::OVERRIDE_003DD1D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d1d8
        ),
        (
            fake_003dd310,
            ssx3_ee::s14::OVERRIDE_003DD310,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d310
        ),
        (
            fake_003dd4e8,
            ssx3_ee::s14::OVERRIDE_003DD4E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d4e8
        ),
        (
            fake_003dd5a0,
            ssx3_ee::s14::OVERRIDE_003DD5A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d5a0
        ),
        (
            fake_003dd648,
            ssx3_ee::s14::OVERRIDE_003DD648,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d648
        ),
        (
            fake_003dd7e0,
            ssx3_ee::s14::OVERRIDE_003DD7E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_d7e0
        ),
        (
            fake_003dee70,
            ssx3_ee::s14::OVERRIDE_003DEE70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_ee70
        ),
        (
            fake_003deed8,
            ssx3_ee::s14::OVERRIDE_003DEED8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_eed8
        ),
        (
            fake_003def40,
            ssx3_ee::s14::OVERRIDE_003DEF40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_ef40
        ),
        (
            fake_003def70,
            ssx3_ee::s14::OVERRIDE_003DEF70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_ef70
        ),
        (
            fake_003defc0,
            ssx3_ee::s14::OVERRIDE_003DEFC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_efc0
        ),
        (
            fake_003df028,
            ssx3_ee::s14::OVERRIDE_003DF028,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_f028
        ),
        (
            fake_003df748,
            ssx3_ee::s14::OVERRIDE_003DF748,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_f748
        ),
        (
            fake_003df980,
            ssx3_ee::s14::OVERRIDE_003DF980,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_f980
        ),
        (
            fake_003df9d8,
            ssx3_ee::s14::OVERRIDE_003DF9D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_f9d8
        ),
        (
            fake_003dfaf0,
            ssx3_ee::s14::OVERRIDE_003DFAF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_faf0
        ),
        (
            fake_003e1bb8,
            ssx3_ee::s14::OVERRIDE_003E1BB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_1bb8
        ),
        (
            fake_003e5398,
            ssx3_ee::s14::OVERRIDE_003E5398,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5398
        ),
        (
            fake_003e5440,
            ssx3_ee::s14::OVERRIDE_003E5440,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5440
        ),
        (
            fake_003e5698,
            ssx3_ee::s14::OVERRIDE_003E5698,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5698
        ),
        (
            fake_003e56e0,
            ssx3_ee::s14::OVERRIDE_003E56E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_56e0
        ),
        (
            fake_003e5700,
            ssx3_ee::s14::OVERRIDE_003E5700,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5700
        ),
        (
            fake_003e5760,
            ssx3_ee::s14::OVERRIDE_003E5760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5760
        ),
        (
            fake_003e5928,
            ssx3_ee::s14::OVERRIDE_003E5928,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5928
        ),
        (
            fake_003efa48,
            ssx3_ee::s14::OVERRIDE_003EFA48,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_fa48
        ),
        (
            fake_004165a8,
            ssx3_ee::s15::OVERRIDE_004165A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_65a8
        ),
        (
            fake_00416810,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
    );

    fn hash_of(name: u32) -> u64 {
        sx((fakes::mix(name as u64 ^ 0x5a5a) as u32 & 0x7fff_ffff) | 1)
    }

    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn word(r: &mut difftest::Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4 => 3,
            5 | 6 => SCRATCH + (r.next_u32() & 0x3ff0),
            _ => r.next_u32() & 0xff,
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn miss_jump(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
        fake(c, pc);
    }

    // A callee: record it (whole supplied ABI values, plus the extended arguments of the few
    // callees the typed side prepares them for), answer from the scripted table, clobber the
    // caller-saved registers, and optionally unwind.
    fn fake(c: &mut Cpu, target: u32) {
        if target == SPRINTF && REQUESTS.contains(&c.bus.read32(ENTRY_WORD)) {
            // The typed requests format the name in Rust: the old body's `sprintf` runs for real
            // and leaves the comparison (its RAM effect, the name, stays in the diff).
            return fakes::fold(c, real_sprintf);
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let entry = c.bus.read32(ENTRY_WORD);
        let a0 = c.g[A0][0];
        let a2 = c.g[A2][0];
        let record = JOURNAL + n * 0x20;
        c.bus.write32(record, target);
        let t_count = match target {
            0x003d_d648 | 0x001b_6ab8 | 0x001b_6ed0 => 2,
            0x001a_9150 => 3,
            _ if entry == 0x001a_39f0 && a2 as u32 == 0x004a_1a18 => 2,
            _ => 0,
        };
        for (i, reg) in [T0, T1, T2].into_iter().take(t_count).enumerate() {
            c.bus.write64(record + 8 + 8 * i as u32, c.g[reg][0]);
        }
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            0x0031_7670 => answer = hash_of(a0 as u32),
            0x003d_d1d8 => c.bus.write32(ITEM + 0x1c, 0),
            t if t == fakes::FAKE + 0x30 => answer = POOL as u64,
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    // Shared guest objects: the engine clock/sound table, the connection object, the string
    // owner, the account owner, the session and the widgets of the state object.
    fn common(c: &mut Cpu, r: &mut difftest::Rng, seed: u32) {
        let gp = c.g[GP][0] as u32;
        let slots = |c: &mut Cpu, table: u32, offsets: &[u32], base: u32| {
            for (i, &slot) in offsets.iter().enumerate() {
                c.bus.write16(table + slot, ((i as i16 % 3 - 1) * 4) as u16);
                c.bus.write32(
                    table + slot + 4,
                    fakes::FAKE + 0x100 + base + 0x10 * i as u32,
                );
            }
        };
        c.bus.write32(gp - 0x854, ENGINE);
        c.bus.write32(ENGINE + 0x10d8, ENGINE_TABLE);
        slots(c, ENGINE_TABLE, &[0x390, 0x190, 0x170], 0);
        c.bus.write32(gp - 0x1578, CONN);
        c.bus.write32(CONN, CONN_TABLE);
        slots(
            c,
            CONN_TABLE,
            &[0x10, 0x18, 0x28, 0x58, 0x1a8, 0x1b8],
            0x100,
        );
        c.bus.write32(gp - 0x1570, seed % 3);
        c.bus.write32(gp - 0x1700, word(r));
        c.bus.write32(gp - 0x848, STRINGS_OWNER);
        c.bus.write32(STRINGS_OWNER + 0x8c, STRINGS_MANAGER);
        c.bus.write32(STRINGS_MANAGER + 4, STRINGS_TABLE);
        slots(c, STRINGS_TABLE, &[0x20], 0x200);
        c.bus.write32(gp - 0xc8, ACCOUNT);
        c.bus
            .write32(gp + 0x238, if seed % 4 == 3 { 0 } else { SESSION });
        for (i, field) in [0x6e4u32, 0x6e8, 0x6ec, 0x6f4, 0x6f8, 0x6fc]
            .into_iter()
            .enumerate()
        {
            let widget = WIDGETS + 0x100 * i as u32;
            c.bus.write32(THIS + field, widget);
            c.bus.write32(widget + 8, WIDGET_TABLE);
        }
        c.bus.write32(ITEM + 8, WIDGET_TABLE);
        slots(c, WIDGET_TABLE, &[0x30, 0x40, 0x48, 0x58, 0xc0], 0x300);
        c.bus.write32(THIS + 0x10, SCRATCH + 0x200);
        c.bus.write32(THIS + 0x40, SCRATCH + 0x300);
        c.bus.write32(SCRATCH + 0x300 + 0xd0, SCRATCH + 0x400);
        c.bus.write32(SCRATCH + 0x400 + 0x10, SCRATCH + 0x500);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3503_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.hooks.jump_out = miss_jump;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(CTRL + offset, 0);
        }
        c.bus.write32(ENTRY_WORD, entry);
        c.bus.write32(
            UNWIND_AT,
            if seed % 5 == 4 {
                (seed / 5) % 12
            } else {
                u32::MAX
            },
        );
        for (base, size) in [
            (THIS, 0x2000u32),
            (ITEM, 0x1000),
            (MSG, 0x100),
            (SCRATCH, 0x4000),
            (LIST, 0x300),
        ] {
            for offset in (0..size).step_by(4) {
                c.bus.write32(base + offset, word(&mut r));
            }
        }
        common(c, &mut r, seed);
        let list = answers(entry);
        for n in 0..MAX_CALLS {
            let answer = if list.is_empty() {
                let generic = [
                    0u64,
                    1,
                    2,
                    3,
                    u64::MAX,
                    0x14,
                    CONN as u64,
                    SCRATCH as u64 + 0x40,
                    SCRATCH as u64 + 0x40,
                    0x1_0000_0001,
                    0x100,
                    5,
                ];
                generic[(r.next_u32() as usize) % generic.len()]
            } else {
                list[(r.next_u32() as usize) % list.len()]
            };
            c.bus.write64(ANSWERS + 8 * n, answer);
        }
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(ITEM, seed + 1);
        c.g[A2][0] = wide(MSG, seed + 2);
        c.g[A3][0] = r.next_u32() as u64;
        fixture(c, seed, entry);
    }

    fn answers(entry: u32) -> Vec<u64> {
        match entry {
            0x001a_38c0 => [0, 1, 2, 3, 3, 1, 0x1_0000_0001, 5].to_vec(),
            0x001a_39f0 => [0, 1, 2, 3, 1, 2, 0, 1, 3].to_vec(),
            0x001a_3bf0 => [1, 2, 3, 0, 1, 0x1_0000_0000, 5].to_vec(),
            0x001a_3cd8 => [ITEM as u64, 0, 1, 2, 3].to_vec(),
            0x001b_3f78 => [CONN as u64, 0, 1, SCRATCH as u64].to_vec(),
            0x001b_40d0 => [0, SCRATCH as u64, 1, 0x1_0000_0000].to_vec(),
            0x001b_41a8 => [0, 1, 0, 2, 1, 0, 3].to_vec(),
            0x001b_43a8 => [0, 1, 0, 2, 0, 1].to_vec(),
            0x001b_4470 => [0, 1, 0, 2, 1, 0, 0, 1].to_vec(),
            0x001b_45e8 => [0, 1, 0, 2, SCRATCH as u64, 1].to_vec(),
            0x001b_55b0 => [0, 1, 0, 2, SCRATCH as u64, 1].to_vec(),
            0x001b_5740 => [0, 1, 0, 2, SCRATCH as u64, 1].to_vec(),
            0x001b_5830 => [0, 1, 0, 2, SCRATCH as u64, 1].to_vec(),
            0x001b_5a58 => [0, 1, 0, 2, SCRATCH as u64, 1].to_vec(),
            0x001b_5bd8 => [
                0,
                WIDGETS as u64 + 0x100,
                WIDGETS as u64 + 0x200,
                WIDGETS as u64 + 0x100,
                1,
                WIDGETS as u64 + 0x300,
            ]
            .to_vec(),
            0x001b_5cf8 => [0, 1, 0, 2, SCRATCH as u64, 1].to_vec(),
            0x001b_5e28 => [0, SCRATCH as u64, 0, 1, 7, 0x1_0000_0000].to_vec(),
            0x001b_60a8 => [0, 1, 0, SCRATCH as u64, 2].to_vec(),
            0x001b_bd60 => [0, SCRATCH as u64, 1, 0x1_0000_0000].to_vec(),
            0x001b_bf18 => [0, 1, 0, 2, SCRATCH as u64].to_vec(),
            0x001b_c300 => [0, 1, 2, 3, 5, 0x1_0000_0003, u64::MAX].to_vec(),
            0x001b_c4f0 => [0, 1, 0, 2, SCRATCH as u64].to_vec(),
            0x001b_c728 => [0, 1, 0, 2, SCRATCH as u64].to_vec(),
            0x001b_c818 => [0, 1, 0, 2, SCRATCH as u64].to_vec(),
            0x001b_c990 => [0, 1, 0, 2, SCRATCH as u64].to_vec(),
            0x003d_f0f0 => [0x100, 0x8000, 0x7fff, 0x1_0000, 0, 0x1_0000_8000, 0x40].to_vec(),
            0x003d_f1e0 => [0x100, 0x8000, 0x7fff, 0x1_0000, 0, 0x1_0000_8000, 0x40].to_vec(),
            0x003d_f2c0 => [0, 0x1234, 0x40, 0, 1, 0x1_0000_0000, 0x7000].to_vec(),
            0x003d_f3c0 => [0x100, 0x8000, 0x7fff, 0x1_0000, 0, 0x1_0000_8000, 0x40].to_vec(),
            0x003d_f690 => [0, ITEM as u64, ITEM as u64, 7, 0x1_0000_0000, 1].to_vec(),
            0x003d_f748 => [0, ITEM as u64, ITEM as u64, 7, 0x1_0000_0000, 1].to_vec(),
            0x003d_f808 => [0, ITEM as u64, ITEM as u64, 7, 0x1_0000_0000, 1].to_vec(),
            0x003d_f8e8 => [ITEM as u64, 0, ITEM as u64, ITEM as u64].to_vec(),
            0x003d_faf0 => [ITEM as u64, ITEM as u64, 0, 1, 5].to_vec(),
            _ => Vec::new(),
        }
    }

    /// `sprintf` (newlib's, the generated body) with the gate open, so the callees inside run
    /// their real code too.
    fn real_sprintf(c: &mut Cpu) {
        c.bus.write32(GATE, 0);
        ssx3_game_base::difftest::fakes::deleted_body(c);
        c.bus.write32(GATE, MAGIC);
    }

    /// The strings the requests format: the two formats, the prefix and the suffix at their
    /// addresses in the executable (the synthetic image has none), the peak table, and the names
    /// the `%s` arguments point at (a short one, an empty one, one of 0x100 bytes that runs into
    /// the entry's words with the suffix, a null pointer printing `(null)`). Returns the name the
    /// seed picks.
    fn request_strings(c: &mut Cpu, seed: u32) -> u32 {
        let put = |c: &mut Cpu, at: u32, text: &[u8]| {
            for (i, &byte) in text.iter().chain(&[0]).enumerate() {
                c.bus.write8(at + i as u32, byte);
            }
        };
        put(c, NAME_FORMAT, b"%s%s");
        put(c, NAME_SUFFIX, b".ssh");
        put(c, SESSION_FORMAT, b"%s%s%s");
        put(c, SESSION_PREFIX, b"|");
        put(c, NAMES, b"textures/fe_tex");
        put(c, NAMES + 0x40, b"");
        put(c, NAMES + 0x80, b"pk2_map");
        put(c, NAMES + 0x100, &[b'n'; 0x100]);
        // The peak table: three names and, as in the game, a null fourth entry.
        for (k, name) in [NAMES + 0x80, NAMES + 0x100, NAMES + 0x40, 0]
            .into_iter()
            .enumerate()
        {
            c.bus.write32(PEAK_TABLE + 4 * k as u32, name);
        }
        let names = [NAMES, NAMES + 0x80, NAMES + 0x40, NAMES + 0x100, 0];
        names[fakes::mix(u64::from(seed) ^ 0x1a36_e800) as usize % names.len()]
    }

    fn fixture(c: &mut Cpu, seed: u32, entry: u32) {
        match entry {
            0x001a_36e8 => {
                c.g[A1][0] = seed as u64 % 6;
                c.g[A2][0] = wide(7, seed);
                let name = request_strings(c, seed);
                let gp = c.g[GP][0] as u32;
                c.bus.write32(gp - 0x1700, name);
            }
            0x001a_3768 => {
                c.g[A1][0] = seed as u64 % 4;
                c.g[A2][0] = seed as u64 % 6;
                c.g[A3][0] = wide(7, seed);
                request_strings(c, seed);
            }
            0x001a_37f8 => {
                c.g[A1][0] = [u64::MAX, 0, 3, 0x1_0000_0000, 0xffff_ffff][seed as usize % 5];
                c.g[A2][0] = seed as u64 % 6;
                c.g[A3][0] = wide(7, seed);
                // The session name: the third call's answer (`GetBE`, the interface, the name).
                let name = request_strings(c, seed);
                c.bus.write64(ANSWERS + 16, wide(name, seed / 3));
            }
            0x001a_38c0 => {
                c.g[A1][0] = seed as u64 % 5;
            }
            0x001a_39c0 => {
                c.g[A1][0] = seed as u64 % 6;
            }
            0x001a_39d8 => {
                c.g[A1][0] = seed as u64 % 6;
                c.g[A2][0] = wide(3, seed);
            }
            0x001a_39f0 => {}
            0x001a_3bf0 => {}
            0x001a_3c50 => {}
            0x001a_3cd8 => {
                c.g[A1][0] = seed as u64 % 5;
                c.bus
                    .write32(THIS + 0x108 + 0x11c * (seed % 5), seed / 5 % 2);
            }
            0x001a_af90 => {
                c.g[A1][0] = wide(MSG, seed);
                c.bus.write32(MSG + 8, TAGS[seed as usize % TAGS.len()]);
            }
            0x001b_3f78 => {
                c.g[A1][0] = wide(SCRATCH, seed);
            }
            0x001b_4018 => {
                c.g[A1][0] = seed as u64 % 4;
                c.bus.write32(
                    c.g[GP][0] as u32 - 0x1578,
                    if seed % 4 < 2 { 0 } else { CONN },
                );
            }
            0x001b_40d0 => {
                c.bus.write32(c.g[GP][0] as u32 - 0x204, seed % 2);
            }
            0x001b_4168 => {}
            0x001b_4198 => {}
            0x001b_41a8 => {
                c.bus.write32(THIS + 0x708, seed % 11);
                c.bus.write32(
                    THIS + 0x6e0,
                    [0xffff_ffff, 0, 1, 0xffff_fffe][seed as usize / 11 % 4],
                );
                c.bus.write32(
                    c.g[GP][0] as u32 - 0x1578,
                    if seed % 13 == 12 { 0 } else { CONN },
                );
            }
            0x001b_43a8 => {}
            0x001b_4470 => {
                c.bus.write32(
                    c.g[GP][0] as u32 - 0x1570,
                    [0, 1, 2, 0xffff_ffff, 0x7fff_ffff][seed as usize % 5],
                );
                c.bus
                    .write32(THIS + 0x70c, [1, 0, 0xffff_ff38, 5][seed as usize / 5 % 4]);
            }
            0x001b_45e8 => {}
            0x001b_4c00 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
            }
            0x001b_4c40 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
            }
            0x001b_4fa0 => {
                c.g[A1][0] = ERRORS[seed as usize % ERRORS.len()];
            }
            0x001b_5068 => {
                c.g[A1][0] =
                    [u64::MAX, 0, 1, 5, 0x1_0000_0000, 0xffff_ffff_0000_0001][seed as usize % 6];
            }
            0x001b_5268 => {
                c.g[A1][0] = 0;
            }
            0x001b_52c8 => {
                c.g[A1][0] = wide(ITEM, seed);
                if seed % 12 < 10 {
                    c.bus.write32(
                        ITEM + 0x38,
                        hash_of(WIDGET_NAMES[seed as usize % 12]) as u32,
                    );
                }
            }
            0x001b_54b8 => {
                c.g[A1][0] = wide(ITEM, seed);
            }
            0x001b_55b0 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x700, seed / 8 % 2);
                c.bus.write32(THIS + 0x6dc, seed / 4 % 2);
                c.bus.write32(THIS + 0x6d8, seed / 16 % 2);
            }
            0x001b_5740 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x700, seed / 8 % 2);
                c.bus.write32(THIS + 0x6dc, seed / 4 % 2);
                c.bus.write32(THIS + 0x6d8, seed / 16 % 2);
            }
            0x001b_5830 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x700, seed / 8 % 2);
                c.bus.write32(THIS + 0x6dc, seed / 4 % 2);
                c.bus.write32(THIS + 0x6d8, seed / 16 % 2);
            }
            0x001b_5a58 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x700, seed / 8 % 2);
                c.bus.write32(THIS + 0x6dc, seed / 4 % 2);
                c.bus.write32(THIS + 0x6d8, seed / 16 % 2);
            }
            // Branches: kind 0xf (the audio purge, asset refresh and widget lookup) with the widget
            // missing or present (both slots called) and any other kind (base handler only); the
            // incoming a3 is random and must reach the base handler; every call unwinds in turn.
            // Not covered: the colour vector's contents (the fake callee reads no memory).
            0x001b_5bd8 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
            }
            0x001b_5cf8 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x700, seed / 8 % 2);
                c.bus.write32(THIS + 0x6dc, seed / 4 % 2);
                c.bus.write32(THIS + 0x6d8, seed / 16 % 2);
            }
            0x001b_5d58 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus
                    .write32(ITEM + 0x18, IDS[seed as usize % IDS.len()] as u32);
            }
            0x001b_5e28 => {
                c.g[A1][0] = COMMANDS[seed as usize % COMMANDS.len()];
                c.g[A2][0] = wide(MSG, seed);
                c.bus
                    .write32(THIS + 0x1c, [0, 2, 4, 8][seed as usize / 8 % 4]);
                c.bus.write32(MSG + 8, TAGS[seed as usize / 3 % TAGS.len()]);
            }
            0x001b_6078 => {}
            0x001b_6080 => {
                c.g[A2][0] = [0, 1, 2, 5, u64::MAX, 0x1_0000_0000][seed as usize % 6];
                c.bus.write32(
                    THIS + 0x6d4,
                    [0, 1, 2, 5, 0xffff_ffff, 0x8000_0000][seed as usize / 6 % 6],
                );
            }
            0x001b_60a8 => {
                c.g[A1][0] = [0, ITEM as u64, ITEM as u64, ITEM as u64][seed as usize % 4];
                c.g[A2][0] = [5, 6, 8, 9, 7, 0x1_0000_0005][seed as usize / 4 % 6];
                c.bus.write32(ITEM + 0x18, seed / 24 % 3);
                if seed % 5 < 3 {
                    c.bus.write32(ITEM + 0x38, hash_of(0x0046_3f88) as u32);
                }
                c.bus.write32(ITEM + 0x319, seed);
            }
            0x001b_bd08 => {
                c.g[A1][0] = wide(SCRATCH, seed);
                c.g[A2][0] = wide(seed as u32 & 1, seed);
            }
            0x001b_bd60 => {}
            0x001b_bde0 => {}
            0x001b_bf18 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = [5, 6, 0xd, 7, 5, 0x1_0000_0005][seed as usize % 6];
                c.bus
                    .write32(ITEM + 0x18, [4, 0, 1, 2][seed as usize / 6 % 4]);
                c.bus.write32(THIS + 0x6d0, seed / 24 % 2);
                c.bus.write32(THIS + 0x6d8, SCRATCH + 0x100);
            }
            0x001b_c190 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.bus.write32(THIS + 0x6d0, seed % 2);
            }
            0x001b_c290 => {}
            0x001b_c300 => {
                c.g[A1][0] = wide(SCRATCH, seed);
            }
            0x001b_c4f0 => {
                c.g[A1][0] = [0xcb, 0xd4, 0xd6, 0x102, 5, 0x1_0000_00cb, 0x102][seed as usize % 7];
                c.g[A2][0] = wide(MSG, seed);
                c.bus.write32(
                    MSG + 8,
                    [0x6475_706c, 0x1234, 0x6475_706c, 0][seed as usize / 7 % 4],
                );
                c.bus
                    .write32(THIS + 0x6a0, if seed % 3 == 2 { 0 } else { ITEM });
                c.bus
                    .write32(ITEM + 0x18, [0x820, 0x815, 7][seed as usize / 4 % 3]);
            }
            0x001b_c6a0 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus
                    .write32(ITEM + 0x18, [0x81f, 0x80e, 0x82c, 0x800][seed as usize % 4]);
            }
            0x001b_c728 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x6d4, seed / 8 % 2);
                c.bus.write32(THIS + 0x6d8, SCRATCH + 0x100);
            }
            0x001b_c818 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x6d4, seed / 8 % 2);
                c.bus.write32(THIS + 0x6d8, SCRATCH + 0x100);
            }
            0x001b_c990 => {
                c.g[A1][0] = wide(ITEM, seed);
                c.g[A2][0] = KINDS[seed as usize % KINDS.len()];
                c.bus.write32(THIS + 0x6d4, seed / 8 % 2);
                c.bus.write32(THIS + 0x6d8, SCRATCH + 0x100);
            }
            0x003d_ee70 => {
                c.g[A0][0] = wide(LIST, seed);
                c.g[A1][0] = wide(ITEM, seed + 1);
                c.bus.write32(LIST, if seed % 2 == 0 { 0 } else { NODE });
                c.bus.write32(LIST + 4, NODE);
            }
            0x003d_eed8 => {
                c.g[A0][0] = wide(LIST, seed);
                c.bus.write32(LIST, if seed % 3 == 0 { 0 } else { NODE });
                c.bus.write32(NODE + 4, NODE2);
            }
            0x003d_ef40 => {
                c.g[A0][0] = wide(ITEM, seed);
                c.bus.write32(
                    0x0051_9c00,
                    [0, 0xffff_ff00, 0x1234_5600, 0x100, 0xffff_ffff][seed as usize % 5],
                );
            }
            0x003d_efc0 => {
                c.g[A0][0] = wide(ITEM, seed);
                c.bus.write32(ITEM + 0x10, seed % 2);
                c.bus.write32(
                    ITEM + 0x14,
                    [0, 1, 2, 0x1234, 0xffff_ff00][seed as usize / 2 % 5],
                );
                c.bus.write32(0x0045_0c18, fakes::FAKE + 0x10);
            }
            0x003d_f028 => {
                c.g[A0][0] = wide(ITEM, seed);
                c.bus.write32(ITEM + 0x10, seed % 2);
                c.bus.write32(ITEM + 0xc, seed / 2 % 2);
                c.bus.write32(
                    ITEM + 0x18,
                    if seed / 4 % 2 == 0 {
                        0
                    } else {
                        fakes::FAKE + 0x20
                    },
                );
            }
            0x003d_f0b8 => {
                c.g[A2][0] = wide(ITEM, seed);
            }
            0x003d_f0f0 => {
                c.g[A2][0] = wide(ITEM, seed);
                c.bus.write32(ITEM + 0x10, seed % 2);
                c.bus.write32(
                    ITEM + 0x28,
                    [0x100, 0x8000, 0x20000, 0x7000][seed as usize / 2 % 4],
                );
                c.bus.write32(ITEM + 0x1c, 5);
            }
            0x003d_f1e0 => {
                c.g[A2][0] = wide(ITEM, seed);
                c.bus.write32(ITEM + 0x10, seed % 2);
                c.bus.write32(
                    ITEM + 0x28,
                    [0x100, 0x8000, 0x20000, 0x7000][seed as usize / 2 % 4],
                );
                c.bus.write32(ITEM + 0x1c, 5);
                c.bus.write32(0x0045_0c14, fakes::FAKE + 0x30);
            }
            0x003d_f2c0 => {
                c.g[A2][0] = wide(ITEM, seed);
                c.bus.write32(ITEM + 0x10, seed % 2);
                c.bus.write32(ITEM + 0x14, seed / 2 % 2 * 5);
                c.bus.write32(ITEM + 0x1c, 5);
            }
            0x003d_f3c0 => {
                c.g[A2][0] = wide(ITEM, seed);
                c.bus.write32(ITEM + 0x10, seed % 2);
                c.bus.write32(
                    ITEM + 0x28,
                    [0x100, 0x8000, 0x20000, 0x7000][seed as usize / 2 % 4],
                );
                c.bus.write32(ITEM + 0x1c, 5);
            }
            0x003d_f488 => {
                c.g[A0][0] =
                    [0, 1, 3, 16, 256, 257, u64::MAX, 0x1_0000_0003, 2, 5][seed as usize % 10];
                c.g[A1][0] = wide(0x1234, seed);
                c.bus
                    .write32(0x0045_0c34, if seed % 7 == 6 { 0x1234 } else { 0 });
                c.bus.write32(0x0045_0c14, fakes::FAKE + 0x30);
            }
            0x003d_f690 => {
                c.g[A0][0] = wide(SCRATCH, seed);
                c.g[A1][0] = [0, 0x100, 0x2500_0000, 7][seed as usize % 4];
            }
            0x003d_f748 => {
                c.g[A0][0] = wide(SCRATCH, seed);
                c.g[A1][0] = wide(SCRATCH + 0x100, seed);
                c.g[A2][0] = [0, 0x100, 0x8000, 0x20000][seed as usize % 4];
            }
            0x003d_f808 => {
                c.g[A0][0] = wide(0x1234, seed);
                c.g[A1][0] = 0x40 + seed as u64;
                c.g[A2][0] = wide(SCRATCH, seed);
                c.g[A3][0] = [0, 0x7fff, 0x8000, 0x8001, 0x20000, u64::MAX, 0x1_0000_0000]
                    [seed as usize % 7];
            }
            0x003d_f8e8 => {
                c.g[A0][0] = wide(0x77, seed);
                c.g[A1][0] = [
                    0,
                    fakes::FAKE as u64 + 0x40,
                    0x1_0000_0000,
                    fakes::FAKE as u64 + 0x50,
                ][seed as usize % 4];
                c.bus
                    .write32(ITEM + 0x18, [0, 0, 5, 0][seed as usize / 2 % 4]);
                c.bus.write32(ITEM + 0x1c, seed / 4 % 2 * 3);
            }
            0x003d_faf0 => {
                c.g[A0][0] = wide(0x77, seed);
                c.bus.write32(ITEM + 0x10, seed / 8 % 2);
                c.bus.write32(ITEM + 0x1c, seed / 2 % 2 * 3);
                c.bus.write32(ITEM + 0xc, seed / 4 % 2);
            }
            _ => {}
        }
    }

    fn boundary(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary(new, seeds, &|c, seed| setup(c, seed, entry));
    }

    /// The manager's own GetState/SetState/LoadSlot calls: the old body calls them by
    /// address and the generated bodies run for real on the fixture RAM; the typed side
    /// calls the Rust functions directly, so those calls are not compared.
    fn async_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x001a_39c0 | 0x001a_39d8 | 0x001a_3cd8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    thread_local! {
        /// Set while the old side runs: the manager's own callees run their generated bodies.
        static RAW_MANAGER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    macro_rules! raw_manager_callees {
        ($(($fake:ident, $slot:ident, $generated:ident)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if RAW_MANAGER.with(|r| r.get()) {
                        return ssx3_game_base::difftest::fakes::deleted_body(c);
                    }
                    fakes::fall_back(c);
                }
            )*

            fn install_raw_manager_callees() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s03::$slot)), $fake);)*
            }
        };
    }

    // The old body's GetState/SetState/LoadSlot calls go through their override slots, where the
    // typed ports would adopt the entry while the generated caller keeps writing its bytes raw
    // (and the typed entry, flushed last, would undo those writes). On the old side they run
    // their generated bodies on the fixture RAM instead.
    raw_manager_callees!(
        (raw_get_state, OVERRIDE_001A39C0, f_001a39c0__generated),
        (raw_set_state, OVERRIDE_001A39D8, f_001a39d8__generated),
        (raw_load_slot, OVERRIDE_001A3CD8, f_001a3cd8__generated),
    );

    fn boundary_async(new: GuestFn, entry: u32, seeds: u32) {
        install_raw_manager_callees();
        fakes::boundary_mapped(new, seeds, &|c, seed| setup(c, seed, entry), async_map, &[]);
    }

    fn boundary_leaf(new: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            new,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! return_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    return_pair!(new_001a39c0, fe_async_manager_get_state_a);
    return_pair!(new_001a3bf0, fe_async_manager_find_free_slot_a);
    return_pair!(new_001aaf90, net_config_get_error_text_a);
    return_pair!(new_001b3f78, net_config_ctor_a);
    return_pair!(new_001b4c00, net_config_on_popup_event_passthrough_a);
    return_pair!(new_001b4c40, net_config_on_retry_popup_event_a);
    return_pair!(new_001b55b0, net_config_on_connecting_popup_event_a);
    return_pair!(new_001b5740, net_config_on_disconnect_popup_event_a);
    return_pair!(new_001b5830, net_config_on_auth_popup_event_a);
    return_pair!(new_001b5a58, net_config_on_login_popup_event_a);
    return_pair!(new_001b5cf8, net_config_on_info_popup_closed_a);
    return_pair!(new_001b5d58, net_config_on_child_event_a);
    return_pair!(new_001b5e28, net_config_widget_command_a);
    return_pair!(new_001b6080, net_config_on_widget_list_box_a);
    return_pair!(new_001b60a8, net_config_on_widget_action_a);
    return_pair!(new_001bbd08, dup_ctor_a);
    return_pair!(new_001bc4f0, dup_widget_command_a);
    return_pair!(new_001bc6a0, dup_on_child_event_a);
    return_pair!(new_001bc728, dup_on_error_popup_event_a);
    return_pair!(new_001bc818, dup_on_save_account_answer_a);
    return_pair!(new_001bc990, dup_on_created_popup_event_a);
    return_pair!(new_003deed8, async_file_pool_pop_a);
    return_pair!(new_003df690, async_file_load_a);
    return_pair!(new_003df748, async_file_load_into_a);
    return_pair!(new_003df808, async_file_read_range_a);
    return_pair!(new_003dfaf0, async_file_cancel_a);

    return_pair!(new_001b6078, net_config_v21_a);

    #[test]
    fn t_001a36e8_feasyncmanagerrequesttexture() {
        boundary_async(fe_async_manager_request_texture_a, 0x001a_36e8, 24);
    }

    #[test]
    fn t_001a3768_feasyncmanagerrequestpeakmap() {
        boundary_async(fe_async_manager_request_peak_map_a, 0x001a_3768, 24);
    }

    #[test]
    fn t_001a37f8_feasyncmanagerrequestsessiontexture() {
        boundary_async(fe_async_manager_request_session_texture_a, 0x001a_37f8, 32);
    }

    #[test]
    fn t_001a38c0_feasyncmanagercancel() {
        boundary_async(fe_async_manager_cancel_a, 0x001a_38c0, 64);
    }

    #[test]
    fn t_001a39c0_feasyncmanagergetstate() {
        boundary_leaf(new_001a39c0, 0x001a_39c0, 16);
    }

    #[test]
    fn t_001a39d8_feasyncmanagersetstate() {
        boundary_leaf(fe_async_manager_set_state_a, 0x001a_39d8, 16);
    }

    #[test]
    fn t_001a39f0_feasyncmanagerupdate() {
        boundary_async(fe_async_manager_update_a, 0x001a_39f0, 96);
    }

    #[test]
    fn t_001a3bf0_feasyncmanagerfindfreeslot() {
        boundary_async(new_001a3bf0, 0x001a_3bf0, 32);
    }

    #[test]
    fn t_001a3c50_feasyncmanagerfreeall() {
        boundary(fe_async_manager_free_all_a, 0x001a_3c50, 48);
    }

    #[test]
    fn t_001a3cd8_feasyncmanagerloadslot() {
        boundary_async(fe_async_manager_load_slot_a, 0x001a_3cd8, 48);
    }

    #[test]
    fn t_001aaf90_cfestatenetconfiggeterrortext() {
        boundary(new_001aaf90, 0x001a_af90, 64);
    }

    #[test]
    fn t_001b3f78_cfestatenetconfigctor() {
        boundary(new_001b3f78, 0x001b_3f78, 24);
    }

    #[test]
    fn t_001b4018_cfestatenetconfigdtor() {
        boundary(net_config_dtor_a, 0x001b_4018, 32);
    }

    #[test]
    fn t_001b40d0_cfestatenetconfiginit() {
        boundary(net_config_init_a, 0x001b_40d0, 32);
    }

    #[test]
    fn t_001b4168_cfestatenetconfigshutdown() {
        boundary(net_config_shutdown_a, 0x001b_4168, 16);
    }

    #[test]
    fn t_001b4198_cfestatenetconfigsetstate6() {
        boundary_leaf(net_config_set_state6_a, 0x001b_4198, 8);
    }

    #[test]
    fn t_001b41a8_cfestatenetconfigupdate() {
        boundary(net_config_update_a, 0x001b_41a8, 120);
    }

    #[test]
    fn t_001b43a8_cfestatenetconfigcheckcard() {
        boundary(net_config_check_card_a, 0x001b_43a8, 48);
    }

    #[test]
    fn t_001b4470_cfestatenetconfigscannextcard() {
        boundary(net_config_scan_next_card_a, 0x001b_4470, 96);
    }

    #[test]
    fn t_001b45e8_cfestatenetconfigstartconnect() {
        boundary(net_config_start_connect_a, 0x001b_45e8, 48);
    }

    #[test]
    fn t_001b4c00_cfestatenetconfigonpopupeventpassthrough() {
        boundary(new_001b4c00, 0x001b_4c00, 16);
    }

    #[test]
    fn t_001b4c40_cfestatenetconfigonretrypopupevent() {
        boundary(new_001b4c40, 0x001b_4c40, 32);
    }

    #[test]
    fn t_001b4fa0_cfestatenetconfighandleloaderror() {
        boundary(net_config_handle_load_error_a, 0x001b_4fa0, 48);
    }

    #[test]
    fn t_001b5068_cfestatenetconfigsetlistvisible() {
        boundary(net_config_set_list_visible_a, 0x001b_5068, 24);
    }

    #[test]
    fn t_001b5268_cfestatenetconfigstartcardscan() {
        boundary(net_config_start_card_scan_a, 0x001b_5268, 16);
    }

    #[test]
    fn t_001b52c8_cfestatenetconfigonwidgetcreated() {
        boundary(net_config_on_widget_created_a, 0x001b_52c8, 72);
    }

    #[test]
    fn t_001b54b8_cfestatenetconfigv25() {
        boundary(net_config_menu_setup_a, 0x001b_54b8, 16);
    }

    #[test]
    fn t_001b55b0_cfestatenetconfigonconnectingpopupevent() {
        boundary(new_001b55b0, 0x001b_55b0, 64);
    }

    #[test]
    fn t_001b5740_cfestatenetconfigondisconnectpopupevent() {
        boundary(new_001b5740, 0x001b_5740, 64);
    }

    #[test]
    fn t_001b5830_cfestatenetconfigonauthpopupevent() {
        boundary(new_001b5830, 0x001b_5830, 96);
    }

    #[test]
    fn t_001b5a58_cfestatenetconfigonloginpopupevent() {
        boundary(new_001b5a58, 0x001b_5a58, 96);
    }

    #[test]
    fn t_001b5bd8_cfestatenetconfigoncreateconfigpopupevent() {
        boundary(net_config_on_create_config_popup_event_a, 0x001b_5bd8, 96);
    }

    #[test]
    fn t_001b5cf8_cfestatenetconfigoninfopopupclosed() {
        boundary(new_001b5cf8, 0x001b_5cf8, 32);
    }

    #[test]
    fn t_001b5d58_cfestatenetconfigonchildevent() {
        boundary(new_001b5d58, 0x001b_5d58, 96);
    }

    #[test]
    fn t_001b5e28_cfestatenetconfigv31() {
        boundary(new_001b5e28, 0x001b_5e28, 96);
    }

    #[test]
    fn t_001b6078_cfestatenetconfigv21() {
        boundary_leaf(new_001b6078, 0x001b_6078, 4);
    }

    #[test]
    fn t_001b6080_cfestatenetconfigonwidgetlistbox() {
        boundary_leaf(new_001b6080, 0x001b_6080, 32);
    }

    #[test]
    fn t_001b60a8_cfestatenetconfigonwidgetaction() {
        boundary(new_001b60a8, 0x001b_60a8, 96);
    }

    #[test]
    fn t_001bbd08_cfestatecreateduplicatector() {
        boundary(new_001bbd08, 0x001b_bd08, 16);
    }

    #[test]
    fn t_001bbd60_cfestatecreateduplicateinit() {
        boundary(dup_init_a, 0x001b_bd60, 24);
    }

    #[test]
    fn t_001bbde0_cfestatecreateduplicateupdate() {
        boundary(dup_update_a, 0x001b_bde0, 8);
    }

    #[test]
    fn t_001bbf18_cfestatecreateduplicateonwidgetaction() {
        boundary(dup_on_widget_action_a, 0x001b_bf18, 96);
    }

    #[test]
    fn t_001bc190_cfestatecreateduplicatev25() {
        boundary(dup_menu_setup_a, 0x001b_c190, 24);
    }

    #[test]
    fn t_001bc290_cfestatecreateduplicatesubmitaccount() {
        boundary(dup_submit_account_a, 0x001b_c290, 16);
    }

    #[test]
    fn t_001bc300_cfestatecreateduplicatesubmitpersonaname() {
        boundary(dup_submit_persona_name_a, 0x001b_c300, 32);
    }

    #[test]
    fn t_001bc4f0_cfestatecreateduplicatev31() {
        boundary(new_001bc4f0, 0x001b_c4f0, 64);
    }

    #[test]
    fn t_001bc6a0_cfestatecreateduplicateonchildevent() {
        boundary(new_001bc6a0, 0x001b_c6a0, 48);
    }

    #[test]
    fn t_001bc728_cfestatecreateduplicateonerrorpopupevent() {
        boundary(new_001bc728, 0x001b_c728, 64);
    }

    #[test]
    fn t_001bc818_cfestatecreateduplicateonsaveaccountanswer() {
        boundary(new_001bc818, 0x001b_c818, 64);
    }

    #[test]
    fn t_001bc990_cfestatecreateduplicateoncreatedpopupevent() {
        boundary(new_001bc990, 0x001b_c990, 64);
    }

    #[test]
    fn t_003dee70_asyncfilepoolpush() {
        boundary(async_file_pool_push_a, 0x003d_ee70, 32);
    }

    #[test]
    fn t_003deed8_asyncfilepoolpop() {
        boundary(new_003deed8, 0x003d_eed8, 32);
    }

    #[test]
    fn t_003def40_asyncfileassignserial() {
        boundary_leaf(async_file_assign_serial_a, 0x003d_ef40, 32);
    }

    #[test]
    fn t_003defc0_asyncfilefree() {
        boundary(async_file_free_a, 0x003d_efc0, 48);
    }

    #[test]
    fn t_003df028_asyncfilefinish() {
        boundary(async_file_finish_a, 0x003d_f028, 48);
    }

    #[test]
    fn t_003df0b8_asyncfileonclose() {
        boundary(async_file_on_close_a, 0x003d_f0b8, 24);
    }

    #[test]
    fn t_003df0f0_asyncfileonreadchunk() {
        boundary(async_file_on_read_chunk_a, 0x003d_f0f0, 64);
    }

    #[test]
    fn t_003df1e0_asyncfileonsize() {
        boundary(async_file_on_size_a, 0x003d_f1e0, 64);
    }

    #[test]
    fn t_003df2c0_asyncfileonopen() {
        boundary(async_file_on_open_a, 0x003d_f2c0, 64);
    }

    #[test]
    fn t_003df3c0_asyncfileonreadrangechunk() {
        boundary(async_file_on_read_range_chunk_a, 0x003d_f3c0, 64);
    }

    #[test]
    fn t_003df488_asyncfileinit() {
        boundary(async_file_init_a, 0x003d_f488, 48);
    }

    #[test]
    fn t_003df690_asyncfileload() {
        boundary(new_003df690, 0x003d_f690, 48);
    }

    #[test]
    fn t_003df748_asyncfileloadinto() {
        boundary(new_003df748, 0x003d_f748, 48);
    }

    #[test]
    fn t_003df808_asyncfilereadrange() {
        boundary(new_003df808, 0x003d_f808, 64);
    }

    #[test]
    fn t_003df8e8_asyncfilesetcallback() {
        boundary(async_file_set_callback_a, 0x003d_f8e8, 48);
    }

    #[test]
    fn t_003dfaf0_asyncfilecancel() {
        boundary(new_003dfaf0, 0x003d_faf0, 64);
    }
}

/// `cFEStateCreateDuplicate_OnWidgetCreated` (0x1bbe00) against its generated twin. The old side
/// runs the real `sprintf` and `StrHash` bodies on its stack buffer; its text setters
/// (`UIText_SetString`, `UIText_SetTextId`) run the installed typed setters of `text_support`
/// (their own boundary tests prove them against the old bodies), and the setters' guest callees
/// (`FreeText`, `Allocate`, `CountLines`) are the standard fakes on both sides. Dropped records:
/// the libc chain of `sprintf` and `StrHash` and the setters' entries and `strlen`, which only the
/// old side calls; their RAM effect stays in the whole-RAM diff (except the stack window and the
/// printf chain's own statics).
#[cfg(test)]
mod widget_created_tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::A1;

    // Fixture map: the tail of this unit's assigned range 0x0108_0000..0x010c_0000, own gate.
    const BASE: u32 = 0x010b_c000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x4e31_3535;
    const THIS: u32 = BASE + 0x1000;
    const ITEM: u32 = BASE + 0x2000;
    const TABLE: u32 = BASE + 0x2400;
    const ENTRY: u32 = 0x001b_be00;
    const SETTER_DIRTY_SLOT: u32 = 0x28;
    const SETTER_STYLE_SLOT: u32 = 0xc0;

    const SET_STRING: u32 = 0x003a_0c50;
    const SET_TEXT_ID: u32 = 0x003a_1000;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const ALLOCATE: u32 = 0x0031_7e30;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const ASCII_LENGTH: u32 = 0x0041_6810;
    const STR_HASH: u32 = 0x0031_7670;
    const STR_HASH_ELF: u32 = 0x0031_7618;
    /// The libc range `sprintf` runs through on the old side.
    const LIBC: std::ops::Range<u32> = 0x0041_5000..0x0043_0000;
    /// Statics only the old `sprintf` chain writes (`FloatToStr` digits and both iov blocks).
    const PRINTF_STATICS: std::ops::Range<u32> = 0x0052_adf0..0x0052_afa0;

    fn set_string_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let (this, text, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
        if crate::text_support::set_string(c, this, text).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn set_text_id_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let (this, id, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
        if crate::text_support::set_text_id(c, this, id).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn free_text(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fake_call(c, FREE_TEXT);
    }

    fn allocate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fake_call(c, ALLOCATE);
    }

    fn count_lines(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fake_call(c, COUNT_LINES);
    }

    fn install() {
        fakes::hook(0x003a_0c50, set_string_old);
        fakes::hook(0x003a_1000, set_text_id_old);
        fakes::hook(0x003a_0b38, free_text);
        fakes::hook(0x0031_7e30, allocate);
        fakes::hook(0x003a_0b90, count_lines);
    }

    fn created_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if LIBC.contains(&target)
            || matches!(
                target,
                SET_STRING | SET_TEXT_ID | ASCII_LENGTH | STR_HASH | STR_HASH_ELF
            )
        {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, call)
    }

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn hash(name: &[u8]) -> u32 {
        crate::ui_boundaries::str_hash_bytes(name)
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3535_0000_0000, 14);
        difftest::elf_image(c);
        // The names, text ids and format the old body hashes and formats from the image (the
        // values the typed code documents), and the C library's locale for `sprintf`.
        difftest::c_library(c);
        for (at, text) in [
            (DUP_NAME_SELECT_NEW, "SelectNew"),
            (DUP_NAME_TEXT_TITLE, "TextTitle"),
            (DUP_ID_TITLE, "kT_TITLEDuplicateUser"),
            (DUP_NAME_STATIC_MENU, "StaticMenuName"),
            (DUP_ID_SUGGESTED, "kT_212SuggestedUser"),
            (DUP_FORMAT_SELECT_NAME, "SelectName%d"),
        ] {
            difftest::put_c_str(c, at, text);
        }
        install();
        c.bus.write32(GATE, MAGIC);
        c.pc = ENTRY;
        for offset in (0..0x800).step_by(4) {
            c.bus.write32(THIS + offset, r.next_u32());
        }
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(ITEM + offset, r.next_u32());
        }
        c.bus.write16(TABLE + SETTER_DIRTY_SLOT, 8);
        c.bus
            .write32(TABLE + SETTER_DIRTY_SLOT + 4, fakes::FAKE + 0x10);
        c.bus.write16(TABLE + SETTER_STYLE_SLOT, 0xfff8);
        c.bus
            .write32(TABLE + SETTER_STYLE_SLOT + 4, fakes::FAKE + 0x20);
        c.bus.write32(ITEM + 8, TABLE);
        // Name of the widget and whether an account exists (the word is a whole `lw`, so a
        // negative value and one with only the sign bit count as existing too).
        let existing = [0, 1, 0x8000_0000, 0xffff_ffff][(seed / 10) as usize % 4];
        let (name, existing): (Vec<u8>, u32) = match seed % 10 {
            // "SelectNew" wins before the account is looked at.
            0 => (b"SelectNew".to_vec(), existing),
            // The two named text widgets need no account.
            1 => (b"TextTitle".to_vec(), 0),
            2 => (b"StaticMenuName".to_vec(), 0),
            // With an account the two fall through to the loop and match nothing.
            3 => (b"TextTitle".to_vec(), existing | 1),
            4 => (b"StaticMenuName".to_vec(), existing | 1),
            // The numbered widgets, with and without an account.
            5 => (b"SelectName0".to_vec(), 0),
            6 => (b"SelectName1".to_vec(), existing | 1),
            7 => (b"SelectName2".to_vec(), 0),
            8 => (b"SelectName3".to_vec(), existing | 1),
            // A name nothing matches (neither SelectName4 nor a random hash).
            _ => (
                if seed % 20 < 10 {
                    b"SelectName4".to_vec()
                } else {
                    b"Unrelated".to_vec()
                },
                0,
            ),
        };
        c.bus.write32(ITEM + ITEM_NAME_HASH, hash(&name));
        c.bus.write32(THIS + dup::EXISTING, existing);
        c.bus.write32(ITEM + ITEM_CHOICE, r.next_u32() | 0x100);
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = wide(seed + 1, ITEM);
    }

    // Branches reached: "SelectNew" (choice 4); "TextTitle" and "StaticMenuName" without an
    // account (text ids through UIText_SetTextId); both names with an account (they fall to the
    // loop and match nothing); "SelectName0..3" with and without an account (UIText_SetString,
    // then the choice store); a name no branch matches (all four loop rounds). The account word is
    // zero, 1, the sign bit or -1; every fake call (the setters' virtual slots, `FreeText`,
    // `Allocate`, `CountLines`) can unwind in turn. Not reached: an account word that changes
    // between the compares (no callee between them writes it).
    #[test]
    fn dup_on_widget_created_boundary() {
        fakes::boundary_mapped(
            dup_on_widget_created_a,
            60,
            &setup,
            created_map,
            &[PRINTF_STATICS],
        );
    }
}

/// `cFEStateNetConfig_ShowCheckingCardPopup` (0x1b47c0) against its generated twin. The old side
/// runs the real `UStr_SprintfAsciiFmt` (0x2c2718) and `UStr_Sprintf` (0x2c26d0) chains on its
/// private stack buffer, folded (`fakes::fold`: neither their entries nor their callees are
/// recorded; their RAM effect, the text written at `this + 0x71c`, stays in the whole-RAM diff).
/// `StrHash` runs real code on both sides. The popup builder and `Show` are fakes; the localised
/// string slot is a fake that answers a wide format chosen by the seed.
#[cfg(test)]
mod checking_card_tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::A1;

    // Fixture map: inside this unit's assigned range 0x0108_0000..0x010c_0000, own gate.
    const BASE: u32 = 0x010b_8000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x4e31_3536;
    const THIS: u32 = BASE + 0x1000;
    const POPUP: u32 = BASE + 0x2000;
    const OWNER: u32 = BASE + 0x2400;
    const MANAGER: u32 = BASE + 0x2440;
    const TABLE: u32 = BASE + 0x2480;
    const FORMATS: u32 = BASE + 0x3000;
    const SLOT_TARGET: u32 = fakes::FAKE + 0x10;
    const ENTRY: u32 = 0x001b_47c0;

    fn build(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fake_call(c, POPUP_BUILD);
        c.g[V0][0] = u64::from(POPUP);
    }

    fn show(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fake_call(c, POPUP_SHOW);
    }

    fn format_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn ascii_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn install() {
        fakes::hook(0x001a_9c50, build);
        fakes::hook(0x001a_9bc0, show);
        fakes::hook(0x002c_26d0, format_old);
        fakes::hook(0x002c_2718, ascii_old);
    }

    /// The localised line: the slot answers the wide format the seed selected.
    fn miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == SLOT_TARGET {
            let format = c.bus.read32(BASE + 4);
            c.g[V0][0] = u64::from(format);
        }
    }

    const LINES: [&str; 8] = [
        "Checking card %s ...",
        "%s",
        "no conversion at all",
        "[%10s]",
        "%-12s|",
        "%%%s%%",
        "",
        "x%sy",
    ];
    const NAMES: [u64; 8] = [
        0,
        1,
        5,
        123_456,
        0xffff_ffff,
        0x1_0000_0007,
        0x8000_0000,
        0xffff_ffff_ffff_fffe,
    ];

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x4e31_3536_0000_0000, 3);
        difftest::elf_image(c);
        difftest::put_c_str(c, CHECKING_CARD_NUMBER_FORMAT, "%d");
        install();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = ENTRY;
        for offset in (0..0x800).step_by(4) {
            c.bus.write32(THIS + offset, r.next_u32());
        }
        for offset in (0..0x200).step_by(4) {
            c.bus.write32(POPUP + offset, r.next_u32());
        }
        for (k, line) in LINES.iter().enumerate() {
            let at = FORMATS + 0x100 * k as u32;
            for (i, unit) in line.encode_utf16().enumerate() {
                c.bus.write16(at + 2 * i as u32, unit);
            }
            c.bus
                .write16(at + 2 * line.encode_utf16().count() as u32, 0);
        }
        c.bus.write32(BASE + 4, FORMATS + 0x100 * ((seed / 8) % 8));
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_sub(0x848), OWNER);
        c.bus.write32(OWNER + 0x8c, MANAGER);
        c.bus.write32(MANAGER + 4, TABLE);
        c.bus
            .write16(TABLE + 0x20, [0xfff8u16, 0, 8][(seed % 3) as usize]);
        c.bus.write32(TABLE + 0x24, SLOT_TARGET);
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = NAMES[(seed % 8) as usize];
    }

    // Branches reached: eight card numbers (zero, small, large, negative as 32-bit, with high
    // register bits) against eight localised lines (one `%s`, padded and left-justified fields,
    // `%%`, no conversion, empty, `x%sy`), three receiver deltas of the string slot, and every
    // fake call (slot, builder, `Show`) unwinding in turn. Not reached: a card number or line
    // the formatter faults on (the old body would overflow its 0x20-byte buffer).
    #[test]
    fn show_checking_card_popup_boundary() {
        fakes::boundary(net_config_show_checking_card_popup_a, 64, &setup);
    }
}

/// n47 f7c: `ShowCardErrorPopup` (0x1b4888), `LoadConfigList` (0x1b4cd8),
/// `FillNameSuggestions` (0x1bc400) and `AsyncFile_Shutdown` (0x3df570) against their generated
/// twins (authored without a build: the orchestrator compiles and runs them).
///
/// Shared fixture: one gate (`MAGIC` at `BASE`) arms the fakes; the callees the typed side keeps
/// as address bridges (the popup builder, `Show`, `SetHash`, the text setters, the list widget
/// calls, `AsyncFile_Cancel`) are fakes on both sides. The producers the typed side folds into
/// Rust (`sprintf`, `UStr_Sprintf`, `StrHash`, `Utf8DecodeToUCS2`, `UI_AsciiToWide`, `strcmp`,
/// `Font_FindLineBreakW`) run real code on the old side and are dropped from the comparison.
#[cfg(test)]
mod f7c_tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    // Fixture map inside this unit's range 0x0108_0000..0x010c_0000; every test owns its machine,
    // so the area may overlap the other modules' (their gates differ).
    const BASE: u32 = 0x010b_4000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x4e31_3547;
    const ENTRY_WORD: u32 = BASE + 4;
    const SLOT_N: u32 = BASE + 8;
    const FIND_N: u32 = BASE + 0xc;
    const MEASURE_N: u32 = BASE + 0x10;
    const FIND_MASK: u32 = BASE + 0x14;
    const WIDTH_WORD: u32 = BASE + 0x18;
    const CURRENT: u32 = BASE + 0x1c;
    const SCRIPT: u32 = BASE + 0x20;
    const THIS: u32 = BASE + 0x400;
    const POPUP: u32 = BASE + 0xc00;
    const OWNER: u32 = BASE + 0xe00;
    const MANAGER: u32 = BASE + 0xe40;
    const TABLE: u32 = BASE + 0xe80;
    const WTABLE: u32 = BASE + 0xf00;
    const WIDGETS: u32 = BASE + 0x1000;
    const LISTW: u32 = BASE + 0x1400;
    const FONTW: u32 = BASE + 0x1500;
    const FONT: u32 = BASE + 0x1600;
    const SUGG: u32 = BASE + 0x1700;
    const SCREEN: u32 = BASE + 0x1800;
    const STR: u32 = BASE + 0x2000;
    const GLYPHS: u32 = BASE + 0x3000;
    const SLOT_TARGET: u32 = fakes::FAKE + 0x10;
    const VSLOT_TARGET: u32 = fakes::FAKE + 0x20;
    const SIZE_TARGET: u32 = fakes::FAKE + 0x30;
    const FREE_TARGET: u32 = fakes::FAKE + 0x40;

    const BUILD: u32 = 0x001a_9c50;
    const FIND: u32 = 0x0039_d860;
    const LIST_FONT_ENTRY: u32 = 0x0039_9920;
    const MEASURE: u32 = 0x0039_1fb0;
    /// The libc range `sprintf`/`strcmp` run through on the old side.
    const LIBC: std::ops::Range<u32> = 0x0041_5000..0x0043_0000;
    const PRINTF_STATICS: std::ops::Range<u32> = 0x0052_adf0..0x0052_afa0;
    const FILE_BLOCK: u32 = 0x0045_0dfc;
    const TIMERS: u32 = 0x0051_ed98;
    const TIMER_NOW: u32 = 0x0045_0dd0;
    const TBLK: u32 = TIMERS + 0xc;

    /// The fake's answer for `target` (`a1` is the argument register before the call).
    fn answer(c: &mut Cpu, target: u32, a1: u64) {
        let n = |c: &mut Cpu, at: u32| {
            let n = c.bus.read32(at);
            c.bus.write32(at, n + 1);
            n
        };
        match target {
            BUILD => c.g[V0][0] = u64::from(POPUP),
            SLOT_TARGET => {
                let k = n(c, SLOT_N);
                c.g[V0][0] = u64::from(c.bus.read32(SCRIPT + 4 * k));
            }
            FIND => {
                let k = n(c, FIND_N);
                let hidden = c.bus.read32(FIND_MASK) >> k & 1 != 0;
                let entry = c.bus.read32(ENTRY_WORD);
                c.g[V0][0] = match (entry, hidden) {
                    (_, true) => 0,
                    (0x001b_c400, _) => u64::from(WIDGETS + 0x100 * k),
                    _ => u64::from(LISTW),
                };
            }
            SIZE_TARGET => {
                let width = c.bus.read32(WIDTH_WORD);
                c.bus.write32(a1 as u32, width);
            }
            LIST_FONT_ENTRY => c.g[V0][0] = u64::from(FONT),
            MEASURE => {
                let k = n(c, MEASURE_N);
                c.f[0] = [0x4120_0000, 0, 0x42c8_0000, 0x3f00_0000, 0xc0a0_0000][k as usize % 5];
            }
            0x003d_faf0 => c.g[V0][0] = 1,
            _ => {}
        }
    }

    macro_rules! gated {
        ($(($name:ident, $prev:ident, $slot:path, $generated:path, $addr:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    let a1 = c.g[A1][0];
                    fakes::fake_call(c, $addr);
                    answer(c, $addr, a1);
                }
            )*
            fn install_fakes() {
                $( fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
            }
        };
    }

    gated!(
        (
            f_build,
            P_BUILD,
            ssx3_ee::s03::OVERRIDE_001A9C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9c50
        ),
        (
            f_show,
            P_SHOW,
            ssx3_ee::s03::OVERRIDE_001A9BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9bc0
        ),
        (
            f_set_hash,
            P_SET_HASH,
            ssx3_ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ),
        (
            f_find,
            P_FIND,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            f_set_text,
            P_SET_TEXT,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            f_query,
            P_QUERY,
            ssx3_ee::s06::OVERRIDE_00255F20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_5f20
        ),
        (
            f_checking,
            P_CHECKING,
            ssx3_ee::s03::OVERRIDE_001B47C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_47c0
        ),
        (
            f_load_error,
            P_LOAD_ERROR,
            ssx3_ee::s03::OVERRIDE_001B4FA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_4fa0
        ),
        (
            f_visible,
            P_VISIBLE,
            ssx3_ee::s03::OVERRIDE_001B5068,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_5068
        ),
        (
            f_list_font,
            P_LIST_FONT,
            ssx3_ee::s13::OVERRIDE_00399920,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_9920
        ),
        (
            f_measure,
            P_MEASURE,
            ssx3_ee::s12::OVERRIDE_00391FB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1fb0
        ),
        (
            f_add_wide,
            P_ADD_WIDE,
            ssx3_ee::s13::OVERRIDE_0039A4B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a4b0
        ),
        (
            f_add_ascii,
            P_ADD_ASCII,
            ssx3_ee::s13::OVERRIDE_0039A3F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a3f8
        ),
        (
            f_cancel,
            P_CANCEL,
            ssx3_ee::s14::OVERRIDE_003DFAF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_faf0
        ),
        (
            f_is_current,
            P_IS_CURRENT,
            ssx3_ee::s14::OVERRIDE_003E5440,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_5440
        ),
    );

    fn format_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn ascii_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    /// The old `Font_FindLineBreakW` runs for real; `f12`/`f13` (the scale and width the typed
    /// side leaves in the registers for the callee that follows) are put back afterwards.
    fn break_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let (scale, width) = (c.f[12], c.f[13]);
        ssx3_game_base::difftest::fakes::deleted_body(c);
        c.f[12] = scale;
        c.f[13] = width;
    }

    fn install() {
        install_fakes();
        fakes::hook(0x002c_26d0, format_old);
        fakes::hook(0x002c_2718, ascii_old);
        fakes::hook(0x0039_2680, break_old);
    }

    fn miss(c: &mut Cpu, target: u32) {
        let a1 = c.g[A1][0];
        fakes::fake_call(c, target);
        answer(c, target, a1);
    }

    /// The old body's real producers are not compared; thread/timer natives are the typed side's
    /// direct calls; everything else is as the kernel boundary maps it.
    fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if LIBC.contains(&target)
            || matches!(
                target,
                0x0031_7670
                    | 0x0031_7618
                    | 0x003e_fa48
                    | 0x0039_7ad8
                    | 0x0039_2680
                    | 0x003e_5928
                    | 0x003e_5398
                    | 0x003e_56e0
                    // `Utf8_DecodeCodePt`: the typed list-row code decodes the names natively.
                    | 0x003e_f640
                    | 0x003e_f600
            )
        {
            return fakes::Map::Drop(0);
        }
        if target == 0x003e_5440 {
            return fakes::Map::Drop(u64::from(c.bus.read32(CURRENT)));
        }
        fakes::kernel_map(c, call)
    }

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn put_wide(c: &mut Cpu, at: u32, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        for (k, unit) in units.iter().enumerate() {
            c.bus.write16(at + 2 * k as u32, *unit);
        }
        c.bus.write16(at + 2 * units.len() as u32, 0);
    }

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (k, byte) in bytes.iter().enumerate() {
            c.bus.write8(at + k as u32, *byte);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> difftest::Rng {
        let r = fakes::machine(c, seed, 0x4e31_3547_0000_0000 ^ entry as u64, calls);
        difftest::elf_image(c);
        if entry == 0x001b_4cd8 {
            difftest::put_c_str(c, 0x004a_1b98, "%d: ");
        }
        install();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY_WORD, entry);
        for at in [SLOT_N, FIND_N, MEASURE_N, FIND_MASK, WIDTH_WORD, CURRENT] {
            c.bus.write32(at, 0);
        }
        c.pc = entry;
        r
    }

    /// The string owner chain of `localised` (`gp - 0x848`): slot 4 of the table answers the
    /// scripted pointers.
    fn strings_chain(c: &mut Cpu) {
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_sub(0x848), OWNER);
        c.bus.write32(OWNER + 0x8c, MANAGER);
        c.bus.write32(MANAGER + 4, TABLE);
        c.bus.write16(TABLE + 0x20, 8);
        c.bus.write32(TABLE + 0x24, SLOT_TARGET);
    }

    fn fill(c: &mut Cpu, r: &mut difftest::Rng, at: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(at + offset, r.next_u32());
        }
    }

    // ---- ShowCardErrorPopup. ----------------------------------------------------------------

    const NAMES: [&str; 4] = ["A", "", "Memory Card (8MB)(PS2)", "Slot \u{e9}"];
    const FORMAT_INT_WIDE: [&str; 5] = ["Card %d: %s", "%d%s", "[%3d] %-8s|", "%%%d %s", "none"];
    const FORMAT_WIDE: [&str; 5] = ["Card: %s", "%s", "x%sy", "[%10s]", "none"];
    const FORMAT_WIDE_WIDE: [&str; 5] = ["%s / %s", "%s%s", "%s", "none", "[%-6s] %5s"];
    /// (error, slot): every case, both slot paths of 2, 64-bit compares that must not match.
    const CASES: [(u64, u64); 12] = [
        (2, u64::MAX),
        (2, 0),
        (2, 7),
        (2, 0xffff_ffff),
        (0x14, 4),
        (0x14, u64::MAX),
        (0x18, 0),
        (0x18, 0xffff_ffff),
        (6, 1),
        (0, 1),
        (0x1_0000_0014, 2),
        (u64::MAX, 3),
    ];

    fn card_error_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x001b_4888, 12);
        // The card number's ASCII format (`"%d"`, `CHECKING_CARD_NUMBER_FORMAT`), which the old
        // body hands to the real `UStr_SprintfAsciiFmt` for errors 0x14 and 0x18.
        difftest::put_c_str(c, CHECKING_CARD_NUMBER_FORMAT, "%d");
        fill(c, &mut r, THIS, 0x800);
        fill(c, &mut r, POPUP, 0x200);
        strings_chain(c);
        let (error, slot) = CASES[seed as usize % CASES.len()];
        let pick = (seed / CASES.len() as u32) as usize;
        for (k, name) in NAMES.iter().enumerate() {
            put_wide(c, STR + 0x100 * k as u32, name);
        }
        for k in 0..5u32 {
            put_wide(c, STR + 0x400 + 0x80 * k, FORMAT_INT_WIDE[k as usize]);
            put_wide(c, STR + 0x600 + 0x80 * k, FORMAT_WIDE[k as usize]);
            put_wide(c, STR + 0x800 + 0x80 * k, FORMAT_WIDE_WIDE[k as usize]);
        }
        let name = STR + 0x100 * (pick % 4) as u32;
        let script: &[u32] = match error {
            2 => &[name, STR + 0x400 + 0x80 * (pick % 5) as u32],
            0x14 => &[STR + 0x600 + 0x80 * (pick % 5) as u32],
            0x18 => &[name, STR + 0x800 + 0x80 * (pick % 5) as u32],
            _ => &[],
        };
        for (k, word) in script.iter().enumerate() {
            c.bus.write32(SCRIPT + 4 * k as u32, *word);
        }
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = wide(seed + 1, 0x840 + seed);
        c.g[A2][0] = error;
        c.g[A3][0] = slot;
    }

    // Branches reached: error 2 with and without a card number (slot -1, 0, 7 and a 32-bit -1),
    // 0x14 and 0x18 with five formats each, 6, an error that matches nothing and two that only
    // differ in the upper register half; every fake call unwinds in turn. Not reproduced: a
    // format the engine faults on (the old buffer would overflow).
    #[test]
    fn show_card_error_popup_boundary() {
        fakes::boundary_mapped(
            net_config_show_card_error_popup_a,
            96,
            &card_error_setup,
            map,
            &[],
        );
    }

    // ---- FillNameSuggestions. ---------------------------------------------------------------

    fn names_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x001b_c400, 12);
        // The widgets' name format the old body hands to the real `sprintf` (the typed code's
        // documented value) and the C library's locale it reads.
        difftest::c_library(c);
        difftest::put_c_str(c, DUP_NAME_SUGGESTION_FORMAT, "SelectName%d");
        fill(c, &mut r, THIS, 0x800);
        c.bus.write32(THIS + 0x40, SCREEN);
        c.bus.write32(THIS + 0x6d8, SUGG);
        fill(c, &mut r, SUGG, 0x40);
        c.bus.write32(SUGG + 0x24, seed % 6);
        c.bus.write32(FIND_MASK, seed / 6 % 16);
        for i in 0..4u32 {
            let widget = WIDGETS + 0x100 * i;
            c.bus.write32(widget + 8, WTABLE);
        }
        c.bus
            .write16(WTABLE + 0x40, [0u16, 8, 0xfff8][(seed % 3) as usize]);
        c.bus.write32(WTABLE + 0x44, VSLOT_TARGET);
        c.g[A0][0] = wide(seed, THIS);
    }

    // Branches reached: every suggestion count 0..5 (text from the table or the placeholder,
    // shown or hidden), every subset of the four widgets missing, three receiver deltas, and each
    // fake call unwinding in turn.
    #[test]
    fn fill_name_suggestions_boundary() {
        fakes::boundary_mapped(
            dup_fill_name_suggestions_a,
            96,
            &names_setup,
            map,
            &[PRINTF_STATICS],
        );
    }

    // ---- LoadConfigList. --------------------------------------------------------------------

    const CONFIG_TEXT: [&str; 6] = [
        "Config",
        "A very long network configuration name that will certainly need wrapping across rows",
        "caf\u{e9} \u{f1}",
        "",
        "x y z  w",
        "\u{1F600}smile",
    ];

    fn load_list_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x001b_4cd8, 24);
        fill(c, &mut r, THIS, 0x800);
        let gp = c.g[GP][0] as u32;
        let found = [u32::MAX, 0, 1, 2, 3, 4, 5, 9, 2, 3, 1, 4][seed as usize % 12];
        let toggle = seed / 12 % 2;
        c.bus.write32(gp.wrapping_sub(0x1570), toggle);
        c.bus
            .write32(gp.wrapping_sub(0x1560) + 4 * toggle, r.next_u32());
        c.bus.write32(gp.wrapping_sub(0x238), r.next_u32());
        c.bus.write32(gp.wrapping_sub(0x234), found);
        c.bus.write32(THIS + 0x40, SCREEN);
        c.bus.write32(THIS + 0x6e4, WIDGETS);
        c.bus.write32(THIS + 0x6e8, FONTW);
        c.bus.write32(THIS + 0x70c, seed / 24 % 2);
        c.bus.write32(
            FONTW + 0x50,
            [0x3f80_0000, 0x3f00_0000, 0x4000_0000][(seed % 3) as usize],
        );
        c.bus.write32(
            FONTW + 0x54,
            [0x3f80_0000, 0x3e80_0000, 0x3fc0_0000][(seed / 3 % 3) as usize],
        );
        c.bus.write32(LISTW + 8, WTABLE);
        c.bus
            .write16(WTABLE + 0xa0, [0u16, 8, 0xfff8][(seed % 3) as usize]);
        c.bus.write32(WTABLE + 0xa4, SIZE_TARGET);
        c.bus.write32(
            WIDTH_WORD,
            [0x4220_0000, 0, 0x4400_0000, 0x49f4_2400][(seed / 2 % 4) as usize],
        );
        // A font whose glyph table is indexed directly (every unit below `last`).
        c.bus.write32(FONT, 0);
        c.bus.write32(FONT + 4, GLYPHS);
        c.bus.write32(FONT + 8, 0);
        c.bus.write32(FONT + 0xc, 0x20);
        c.bus.write32(FONT + 0x10, 0x1_0000);
        c.bus.write32(
            FONT + 0x28,
            [0, 0x4000_0000, 0xc0a0_0000][(seed % 3) as usize],
        );
        for offset in 0..0xd00u32 {
            c.bus.write8(GLYPHS + offset, (r.next_u32() % 9) as u8);
        }
        for i in 0..4u32 {
            let text = CONFIG_TEXT[((seed + i) % 6) as usize];
            put_bytes(c, 0x0053_67d2 + 0x100 * i, text.as_bytes());
        }
        c.g[A0][0] = wide(seed, THIS);
    }

    // Branches reached: no configuration or an error, first try (toggle 0: card 1 and the
    // checking popup) and later (error word set: the load error popup; clear: back to card 0);
    // count 0; one to four configurations (the count of nine and five are capped at 4), with
    // and without the numbered prefix, plain, accented, empty, wrapped (long) and four-byte
    // names; list widths zero, small, large; three receiver deltas; each fake call unwinding in
    // turn. Not reproduced: a continuation byte as a lead byte (the old buffer word is stale),
    // the old body's event delivery at the loop back edge and the pure `strcmp`.
    #[test]
    fn load_config_list_boundary() {
        fakes::boundary_mapped(
            net_config_load_config_list_a,
            144,
            &load_list_setup,
            map,
            &[PRINTF_STATICS],
        );
    }

    // ---- AsyncFile_Shutdown. ----------------------------------------------------------------

    fn shutdown_setup(c: &mut Cpu, seed: u32) {
        let _r = base(c, seed, 0x003d_f570, 0);
        let mode = seed % 7;
        let (count, busy, current) = match mode {
            0 | 1 => (0, false, false),
            2 => (1, false, false),
            3 => (2, false, false),
            4 | 6 => (1, true, true),
            _ => (2, true, true),
        };
        // The timer table (`EATimer_ServiceCallbacks`): timer 2 overlays the block's request
        // word; while busy the first service pass runs it and reschedules it, which clears it.
        for i in 0..0x40u32 {
            c.bus.write32(TIMERS + 4 * i, 0);
        }
        c.bus.write32(TIMER_NOW, 0x100);
        if busy {
            c.bus.write32(TIMERS + 0x20, fakes::FAKE);
            c.bus.write32(TIMERS + 0x24, 0xffff_ff00);
            c.bus.write32(TIMERS + 0x28, 0x42);
        }
        c.bus.write32(CURRENT, current as u32);
        // The thread the native `EAThread_IsCurrent(0)` compares with: equal ids when current.
        c.bus.write32(FILE_BLOCK, 0x7777_0001);
        c.hooks.thread_id = |c| {
            if c.bus.read32(CURRENT) != 0 {
                0x7777_0001
            } else {
                0x7777_0002
            }
        };
        c.bus.write32(POOL_BASE, if mode == 0 { 0 } else { TBLK });
        c.bus.write32(POOL_COUNT, count);
        c.bus.write32(MEM_FREE, FREE_TARGET);
    }

    // Branches reached: no pool; an empty pool; one or two idle records (cancelled, then torn
    // down, the current-thread answer either way); one or two busy records that the wait loop
    // services (the timer pass clears the request word, then the yield). Not reached: a wait on
    // another thread's request (nothing here would complete it: the typed side halts after 0x4000
    // rounds). Not reproduced: the old body's event delivery in its loops (native code charges no
    // cycles).
    #[test]
    fn async_file_shutdown_boundary() {
        fakes::boundary_mapped(async_file_shutdown_a, 28, &shutdown_setup, map, &[]);
    }
}
