//! `src/sound/asyncsys.cpp` and `src/bx/seg_1BA100.cpp`, native (`docs/plans/single-loop.md`,
//! cluster n20, list `list-n20-sound-asyncsys-2`): the load queue cancellation and push, the
//! bank load, the async buffer allocation, the bank manager's queue-head notification, the queue
//! flush and the two `SndLoadQueue_FinishCurrent` wrappers.
//!
//! The queue object (`cAsyncSys`), its four 16-byte ring queues, its six 64-byte name slots and
//! its async buffer fields stay in guest RAM at their layout, through the named offsets below.
//! The bank instance (`cBankInstance`) keeps its fields where the sound driver and the other
//! register-level callers read them.
//!
//! Calls into code that is still register-level (the sound driver's bank calls, the EA file
//! layer, the allocator, the vtable methods of the sound manager, `strcpy`, `EATimer_Delay`, the
//! sibling load-queue functions) are `gcall`s by address, so the call logs match the old bodies'.
//! The helper `call_words` is the same call protocol, but takes and returns whole 64-bit
//! registers where the old bodies compare or forward them (the async buffer size and flags, the
//! bank handle loaded from the file layer, the queue argument handed to the bank manager's
//! vtable method).
//!
//! The one stack word of `SndBank_Load` (`int size`, filled by `EAFile_LoadFileGetSize` and read
//! back on the "kept the handle" path) lives in a scratch frame of the old frame's size (0x70)
//! at the old offsets. Event delivery inside the cancellation and flush loops is not
//! reproduced (native code charges no cycles); the typed bodies start at their entry address
//! only (the old resume entries belong to unwinding register-level code). The stale argument
//! registers the old bodies leave behind for callees that do not read them, cycle charges, stack
//! frames and saved registers are not reproduced.
//!
//! Uncertain: the virtual call in `SndBank_Load` (slots 0x30/0x38 of the sound manager's object
//! at `gp + 0x524`, +0x1d8) passes the receiver object in `a2` as well (it is left in the
//! register by the old body's `this` calculation) and leaves `a3` stale; the callee's signature
//! has only the adjusted `this` and the one explicit argument, so `a3` is not forwarded.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest data. -------------------------------------------------------------------------------

/// The async load queue (`SndLoadQueue`): busy (`+0x4`), the next name slot (`+0x8`), six
/// 64-byte name slots at `+0xc`, then four 16-byte ring queues at `+0x18c` (bank ids), `+0x19c`
/// (slot numbers), `+0x1ac` (memory types) and `+0x1bc` (memory flags); a ring is `{ u32 size;
/// u32 data; u32 head; u32 tail; }`. The async buffer pointer/size are at `+0x1cc`/`+0x1d0`;
/// `+0x1d4` is the sound manager object whose vtable method is used by the queue.
const Q_BUSY: u32 = 0x4;
const Q_SLOT: u32 = 0x8;
const Q_NAMES: u32 = 0xc;
const Q_RING_BANK: u32 = 0x18c;
const Q_RING_SLOT: u32 = 0x19c;
const Q_RING_TYPE: u32 = 0x1ac;
const Q_RING_FLAGS: u32 = 0x1bc;
const Q_BUFFER: u32 = 0x1cc;
const Q_BUFFER_SIZE: u32 = 0x1d0;
const Q_MANAGER: u32 = 0x1d4;

/// A ring queue's fields relative to its base.
const RING_SIZE: u32 = 0x0;
const RING_DATA: u32 = 0x4;
const RING_HEAD: u32 = 0x8;
const RING_TAIL: u32 = 0xc;

/// The sound bank instance (`cBankInstance`): the loaded flag (`+0`), the sound-driver handle
/// (`+4`), the allocation location (`+8`: 0 heap, 1 preloaded buffer, 2 stream memory, other
/// none), a stream memory field (`+0xc`), the data pointer/size (`+0x10`/`+0x14`) and the file
/// name (`+0x20`, 0x20 bytes).
const BANK_LOADED: u32 = 0x0;
const BANK_HANDLE: u32 = 0x4;
const BANK_LOCATION: u32 = 0x8;
const BANK_STREAM_FIELD: u32 = 0xc;
const BANK_DATA: u32 = 0x10;
const BANK_SIZE: u32 = 0x14;
const BANK_NAME: u32 = 0x20;

/// `gp + 0x524`: the sound manager pointer; `+0x1d8` holds a pointer to the word holding the
/// object with the vtable used by `SndBank_Load`.
const GP_SOUND_MANAGER: u32 = 0x524;
const MANAGER_OBJECT: u32 = 0x1d8;

/// The allocator name handed to `operator_new_named` (0x00482988, a string in `.rodata`).
const NEW_NAMED_NAME: u64 = 0x0048_2988;

// --- Guest functions still called by address. --------------------------------------------------

/// `SndLoadQueue_FinishCurrent(queue, flush)`.
const LOAD_QUEUE_FINISH_CURRENT: u32 = 0x0028_9df0;
/// `SndLoadQueue_StartNext(queue)`.
const LOAD_QUEUE_START_NEXT: u32 = 0x0028_a298;
/// `strcpy(dst, src)`.
const STRCPY: u32 = 0x0041_66f4;
/// `operator_new_named(size, name, flags, align)`.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `SndBank_Unload(bank)` and `SndBank_UnloadLinked(bank)`.
const BANK_UNLOAD: u32 = 0x0028_b528;
const BANK_UNLOAD_LINKED: u32 = 0x0028_b2d0;
/// `EAFile_LoadFileInto(file, buffer, size)` and `EAFile_LoadFileGetSize(file, int* size,
/// align)` (the latter returns the loaded-file handle).
const EA_FILE_LOAD_INTO: u32 = 0x003e_1bb8;
const EA_FILE_GET_SIZE: u32 = 0x003e_1a70;
/// `SND_BankAdd(bankHandleSlot, handle)`, `SND_BankGetSize(bankIndex)`,
/// `SND_BankMove(dst, bankIndex)`.
const BANK_ADD: u32 = 0x003b_6098;
const BANK_GET_SIZE: u32 = 0x003b_6528;
const BANK_MOVE: u32 = 0x003b_6548;
/// `MEM_AllocNamed128(file, size, 0)` and `MEM_Free(ptr)`.
const MEM_ALLOC_NAMED128: u32 = 0x0025_2fa0;
const MEM_FREE: u32 = 0x0025_23a8;
/// `EATimer_Delay(ticks)` and `EA_MemFree(ptr)`.
const TIMER_DELAY: u32 = 0x003e_4fb0;
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch frame of `size` bytes below `sp`, at the old body's frame base; `sp`
/// is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    c.g[SP][0] = old;
    r
}

/// The signed 32-bit `div` remainder as the EE leaves it (`HI` of `div rs, rt`); a zero divisor
/// leaves the dividend.
fn div_rem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// `jal` to an address with whole 64-bit `a0`..`a3`; returns the whole `v0`.
fn call_words(c: &mut Cpu, target: u32, args: [u64; 4]) -> R<u64> {
    let regs = [A0, A1, A2, A3];
    for (i, v) in args.into_iter().enumerate() {
        c.g[regs[i]][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Peek the tail entry of a ring queue (`0xffff_ffff` when the head equals the tail, the old
/// body's `-1`).
fn ring_peek(c: &mut Cpu, base: u32) -> u32 {
    let head = rd32(c, base.wrapping_add(RING_HEAD));
    let tail = rd32(c, base.wrapping_add(RING_TAIL));
    if head == tail {
        return 0xffff_ffff;
    }
    let data = rd32(c, base.wrapping_add(RING_DATA));
    rd32(c, data.wrapping_add(tail.wrapping_shl(2)))
}

/// Pop the tail entry of a ring queue, advancing the tail and wrapping at the size; `-1` (the
/// old body's `0xffff_ffff_ffff_ffff`) when the ring is empty. The empty sentinel is returned as
/// its low word; callers compare it sign-extended.
fn ring_pop(c: &mut Cpu, base: u32) -> u32 {
    let head = rd32(c, base.wrapping_add(RING_HEAD));
    let tail = rd32(c, base.wrapping_add(RING_TAIL));
    if head == tail {
        return 0xffff_ffff;
    }
    let tail_reloaded = rd32(c, base.wrapping_add(RING_TAIL));
    let next = (tail as i32).wrapping_add(1);
    let data = rd32(c, base.wrapping_add(RING_DATA));
    let value = rd32(c, data.wrapping_add(tail_reloaded.wrapping_shl(2)));
    let size = rd32(c, base.wrapping_add(RING_SIZE)) as i32;
    let in_range = (next as i64) < (size as i64);
    wr32(c, base.wrapping_add(RING_TAIL), next as u32);
    if !in_range {
        wr32(c, base.wrapping_add(RING_TAIL), 0);
    }
    value
}

/// Advance the tail of a ring queue without reading its entry (the matching-bank case of
/// `SndLoadQueue_CancelBank`).
fn ring_pop_discard(c: &mut Cpu, base: u32) {
    let head = rd32(c, base.wrapping_add(RING_HEAD));
    let tail = rd32(c, base.wrapping_add(RING_TAIL));
    if head == tail {
        return;
    }
    let next = (tail as i32).wrapping_add(1);
    let size = rd32(c, base.wrapping_add(RING_SIZE)) as i32;
    let in_range = (next as i64) < (size as i64);
    wr32(c, base.wrapping_add(RING_TAIL), next as u32);
    if !in_range {
        wr32(c, base.wrapping_add(RING_TAIL), 0);
    }
}

/// Push `value` at the head of a ring queue when `(head + 1) % size != tail` (the ring's one
/// free slot), then advance the head and wrap at the size.
fn ring_push(c: &mut Cpu, base: u32, value: u32) {
    let head = rd32(c, base.wrapping_add(RING_HEAD)) as i32;
    let size = rd32(c, base.wrapping_add(RING_SIZE)) as i32;
    let rem = div_rem(head.wrapping_add(1), size);
    let tail = rd32(c, base.wrapping_add(RING_TAIL)) as i32;
    if rem == tail {
        return;
    }
    let head_w = rd32(c, base.wrapping_add(RING_HEAD));
    let data = rd32(c, base.wrapping_add(RING_DATA));
    wr32(c, data.wrapping_add(head_w.wrapping_shl(2)), value);
    let head_i = rd32(c, base.wrapping_add(RING_HEAD)) as i32;
    let size_i = rd32(c, base.wrapping_add(RING_SIZE)) as i32;
    let next = head_i.wrapping_add(1);
    wr32(c, base.wrapping_add(RING_HEAD), next as u32);
    if !((next as i64) < (size_i as i64)) {
        wr32(c, base.wrapping_add(RING_HEAD), 0);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SndLoadQueue_CancelBank. ------------------------------------------------------------------

/// `void SndLoadQueue_CancelBank(Queue* q, int bank)` (0x0028_a728, the C++
/// `cAsyncSys_ASYNCSYS_Cancel`): removes `bank` from the four parallel ring queues. When the
/// queue is busy and the current load is that bank, finishes it (`flush = 0`) and returns.
/// Otherwise inspects every entry of the bank ring (rotating the non-matching ones and their
/// slot/type/flags entries to the ring heads and dropping the matching ones); at the end starts
/// the next load when no load is in flight.
pub fn snd_load_queue_cancel_bank(c: &mut Cpu, this: u32, bank: u64) -> R<()> {
    if rd32(c, this.wrapping_add(Q_BUSY)) != 0 {
        let current = ring_peek(c, this.wrapping_add(Q_RING_BANK));
        if sx(current) == bank {
            gcall(c, LOAD_QUEUE_FINISH_CURRENT, [this, 0])?;
            return Ok(());
        }
    }
    let head = rd32(c, this.wrapping_add(Q_RING_BANK + RING_HEAD)) as i32;
    let tail = rd32(c, this.wrapping_add(Q_RING_BANK + RING_TAIL)) as i32;
    let size = rd32(c, this.wrapping_add(Q_RING_BANK + RING_SIZE)) as i32;
    let count = div_rem(head.wrapping_sub(tail).wrapping_add(size), size);
    if count > 0 {
        let mut remaining = count;
        loop {
            let head_now = rd32(c, this.wrapping_add(Q_RING_BANK + RING_HEAD));
            let tail_now = rd32(c, this.wrapping_add(Q_RING_BANK + RING_TAIL));
            let entry = if head_now != tail_now {
                ring_pop(c, this.wrapping_add(Q_RING_BANK))
            } else {
                0xffff_ffff
            };
            if sx(entry) == bank {
                ring_pop_discard(c, this.wrapping_add(Q_RING_SLOT));
                ring_pop_discard(c, this.wrapping_add(Q_RING_TYPE));
                ring_pop_discard(c, this.wrapping_add(Q_RING_FLAGS));
            } else {
                ring_push(c, this.wrapping_add(Q_RING_BANK), entry);
                let v = ring_pop(c, this.wrapping_add(Q_RING_SLOT));
                ring_push(c, this.wrapping_add(Q_RING_SLOT), v);
                let v = ring_pop(c, this.wrapping_add(Q_RING_TYPE));
                ring_push(c, this.wrapping_add(Q_RING_TYPE), v);
                let v = ring_pop(c, this.wrapping_add(Q_RING_FLAGS));
                ring_push(c, this.wrapping_add(Q_RING_FLAGS), v);
            }
            remaining = remaining.wrapping_sub(1);
            if remaining == 0 {
                break;
            }
        }
    }
    if rd32(c, this.wrapping_add(Q_BUSY)) == 0 {
        gcall(c, LOAD_QUEUE_START_NEXT, [this])?;
    }
    Ok(())
}

// --- SndBank_Load. -----------------------------------------------------------------------------

/// `void SndBank_Load(Bank* self, char* file, int align)` (0x0028_b320, the C++
/// `cBankInstance_Load`): unloads the bank, loads its data from disc by allocation location
/// (heap: `EAFile_LoadFileGetSize`; preloaded buffer: `EAFile_LoadFileInto`; stream memory:
/// `EAFile_LoadFileGetSize` with align 0x100; other: no load), registers it with the sound
/// driver (`SND_BankAdd`), then either moves the buffer into the driver's memory (stream memory
/// or status 7), keeps the loaded handle and size (status 8 on the heap), or frees the handle
/// (any other status except location 1). The sound manager's vtable slot 6 prepares stream
/// memory before the add and slot 7 runs after the bank is recorded; the file name is copied to
/// `self + 0x20`.
pub fn snd_bank_load(c: &mut Cpu, this: u32, file: u32, align: u32) -> R<()> {
    framed(c, 0x70, |c, buf| bank_load_body(c, this, file, align, buf))
}

fn bank_load_body(c: &mut Cpu, this: u32, file: u32, align: u32, buf: u32) -> R<()> {
    gcall(c, BANK_UNLOAD, [this])?;
    gcall(c, BANK_UNLOAD_LINKED, [this])?;
    let location = rd32(c, this.wrapping_add(BANK_LOCATION)) as i32;
    wr32(c, buf, 0);
    let mut loaded: u64 = 0;
    if location == 1 {
        gcall(
            c,
            EA_FILE_LOAD_INTO,
            [
                file,
                rd32(c, this.wrapping_add(BANK_DATA)),
                rd32(c, this.wrapping_add(BANK_SIZE)),
            ],
        )?;
        if c.g[V0][0] == 0 {
            return Ok(());
        }
        loaded = c.lw(this.wrapping_add(BANK_DATA));
        let size = rd32(c, this.wrapping_add(BANK_SIZE));
        wr32(c, buf, size);
    } else if location < 2 {
        if location == 0 {
            gcall(c, EA_FILE_GET_SIZE, [file, buf, align])?;
            let ret = c.g[V0][0];
            if ret == 0 {
                return Ok(());
            }
            loaded = ret;
        }
    } else if location == 2 {
        gcall(c, EA_FILE_GET_SIZE, [file, buf, 0x100])?;
        let ret = c.g[V0][0];
        if ret == 0 {
            return Ok(());
        }
        loaded = ret;
    }

    let location_after = rd32(c, this.wrapping_add(BANK_LOCATION)) as i32;
    if location_after == 2 {
        let gp = c.g[GP][0] as u32;
        let manager = rd32(c, gp.wrapping_add(GP_SOUND_MANAGER));
        let slot = rd32(c, manager.wrapping_add(MANAGER_OBJECT));
        let obj = rd32(c, slot);
        let vt = rd32(c, obj);
        let delta = c.lh(vt.wrapping_add(0x30)) as u32;
        let method = rd32(c, vt.wrapping_add(0x34));
        gcall(
            c,
            method,
            [
                obj.wrapping_add(delta),
                rd32(c, this.wrapping_add(BANK_STREAM_FIELD)),
                obj,
            ],
        )?;
    }

    let bank_arg = sx(this.wrapping_add(BANK_HANDLE));
    let status = call_words(c, BANK_ADD, [bank_arg, loaded, 0, 0])?;
    if status == 7 {
        gcall(c, BANK_GET_SIZE, [rd32(c, this.wrapping_add(BANK_HANDLE))])?;
        let size64 = c.g[V0][0];
        let location_status = rd32(c, this.wrapping_add(BANK_LOCATION)) as i32;
        if location_status == 2 {
            let dst = rd32(c, this.wrapping_add(BANK_DATA));
            let bank = rd32(c, this.wrapping_add(BANK_HANDLE));
            call_words(c, BANK_MOVE, [sx(dst), sx(bank), 0, 0])?;
        } else {
            let ptr = call_words(c, MEM_ALLOC_NAMED128, [sx(file), size64, 0, 0])?;
            let bank = rd32(c, this.wrapping_add(BANK_HANDLE));
            wr32(c, this.wrapping_add(BANK_DATA), ptr as u32);
            call_words(c, BANK_MOVE, [ptr, sx(bank), 0, 0])?;
            call_words(c, MEM_FREE, [loaded, 0, 0, 0])?;
            wr32(c, this.wrapping_add(BANK_SIZE), size64 as u32);
        }
        wr32(c, this.wrapping_add(BANK_LOADED), 1);
    } else if status == 8 {
        let location_status = rd32(c, this.wrapping_add(BANK_LOCATION)) as i32;
        if location_status == 0 {
            let size = rd32(c, buf);
            wr32(c, this.wrapping_add(BANK_DATA), loaded as u32);
            wr32(c, this.wrapping_add(BANK_SIZE), size);
        }
        wr32(c, this.wrapping_add(BANK_LOADED), 1);
    } else {
        let location_status = rd32(c, this.wrapping_add(BANK_LOCATION)) as i32;
        if location_status != 1 {
            call_words(c, MEM_FREE, [loaded, 0, 0, 0])?;
        }
        wr32(c, this.wrapping_add(BANK_LOADED), 0);
    }

    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_add(GP_SOUND_MANAGER));
    let slot = rd32(c, manager.wrapping_add(MANAGER_OBJECT));
    let obj = rd32(c, slot);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(0x38)) as u32;
    let method = rd32(c, vt.wrapping_add(0x3c));
    gcall(c, method, [obj.wrapping_add(delta), obj])?;
    gcall(c, STRCPY, [this.wrapping_add(BANK_NAME), file])?;
    Ok(())
}

// --- SndLoadQueue_AllocAsyncBuffer. ------------------------------------------------------------

/// `void SndLoadQueue_AllocAsyncBuffer(this, size, flags)` (0x0028_a1e8, the C++
/// `cAsyncSys_ASYNCSYS_Init(uint size, ...)`): with a non-zero 64-bit `size`, allocates the
/// async load buffer with the named allocator (`operator_new_named(size, "...", flags, 0)`),
/// stores the size (low word) at `this + 0x1d0` and the buffer at `this + 0x1cc`. The flags and
/// size are forwarded whole; a zero size does nothing.
pub fn snd_load_queue_alloc_async_buffer(c: &mut Cpu, this: u32, size: u64, flags: u64) -> R<()> {
    if size != 0 {
        wr32(c, this.wrapping_add(Q_BUFFER_SIZE), size as u32);
        let buffer = call_words(c, OPERATOR_NEW_NAMED, [size, NEW_NAMED_NAME, flags, 0])?;
        wr32(c, this.wrapping_add(Q_BUFFER), buffer as u32);
    }
    Ok(())
}

// --- SndLoadQueue_Push. ------------------------------------------------------------------------

/// `void SndLoadQueue_Push(AsyncSys* self, int bankId, char* name, int memType, int memFlags)`
/// (0x0028_a558, the C++ `cAsyncSys::ASYNCSYS_QueueLoad`): pushes the bank id, memory type,
/// memory flags and the current name slot into the four parallel ring queues (dropping an entry
/// when its ring is full), copies the name into the current 64-byte name slot, advances the
/// name slot (wrapping at 6) and calls `SndLoadQueue_StartNext`.
pub fn snd_load_queue_push(
    c: &mut Cpu,
    this: u32,
    bank_id: u32,
    name: u32,
    mem_type: u32,
    mem_flags: u32,
) -> R<()> {
    ring_push(c, this.wrapping_add(Q_RING_BANK), bank_id);
    ring_push(c, this.wrapping_add(Q_RING_TYPE), mem_type);
    ring_push(c, this.wrapping_add(Q_RING_FLAGS), mem_flags);

    let slot = rd32(c, this.wrapping_add(Q_SLOT));
    let dst = this
        .wrapping_add(Q_NAMES)
        .wrapping_add(slot.wrapping_shl(6));
    gcall(c, STRCPY, [dst, name])?;

    let old_slot = rd32(c, this.wrapping_add(Q_SLOT));
    wr32(c, this.wrapping_add(Q_SLOT), old_slot.wrapping_add(1));
    ring_push(c, this.wrapping_add(Q_RING_SLOT), old_slot);
    let new_slot = rd32(c, this.wrapping_add(Q_SLOT)) as i32;
    if !((new_slot as i64) < 6) {
        wr32(c, this.wrapping_add(Q_SLOT), 0);
    }
    gcall(c, LOAD_QUEUE_START_NEXT, [this])?;
    Ok(())
}

// --- SndBankMan_NotifyQueueHeads. --------------------------------------------------------------

/// `void SndBankMan_NotifyQueueHeads(SndBankMan* self, int queue)` (0x0028_b0f0): picks the tail
/// entries of the bank queue (`+0x18c`) and the flag queue (`+0x1bc`) (or -1 when empty) and
/// calls vtable slot 3 of the manager object at `self + 0x1d4` with `(self + delta, first,
/// queue, second)`.
pub fn snd_bank_man_notify_queue_heads(c: &mut Cpu, this: u32, queue: u64) -> R<()> {
    let first = ring_peek(c, this.wrapping_add(Q_RING_BANK));
    let second = ring_peek(c, this.wrapping_add(Q_RING_FLAGS));
    let vt = rd32(c, this.wrapping_add(Q_MANAGER));
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let method = rd32(c, vt.wrapping_add(0x1c));
    call_words(
        c,
        method,
        [sx(this.wrapping_add(delta)), sx(first), queue, sx(second)],
    )?;
    Ok(())
}

// --- SndLoadQueue_Flush. -----------------------------------------------------------------------

/// `void SndLoadQueue_Flush(SndLoadQueue* self)` (0x0028_a230, the C++
/// `cAsyncSys_ASYNCSYS_DeInit`): calls `SndLoadQueue_FinishCurrent(self, 1)`, and while the busy
/// word remains set delays 2 ticks and calls it again; then frees the async buffer (`+0x1cc`)
/// with `EA_MemFree` and clears the buffer pointer and size.
pub fn snd_load_queue_flush(c: &mut Cpu, this: u32) -> R<()> {
    loop {
        gcall(c, LOAD_QUEUE_FINISH_CURRENT, [this, 1])?;
        if rd32(c, this.wrapping_add(Q_BUSY)) == 0 {
            break;
        }
        gcall(c, TIMER_DELAY, [2])?;
    }
    let buffer = rd32(c, this.wrapping_add(Q_BUFFER));
    if buffer != 0 {
        gcall(c, EA_MEM_FREE, [buffer])?;
        wr32(c, this.wrapping_add(Q_BUFFER_SIZE), 0);
        wr32(c, this.wrapping_add(Q_BUFFER), 0);
    }
    Ok(())
}

// --- SndLoadQueue_FinishCurrentOk / Fail. -------------------------------------------------------

/// `void SndLoadQueue_FinishCurrentOk(SndLoadQueue* a)` (0x002b_9e70): finishes the current
/// load without flushing (`flush = 0`).
pub fn snd_load_queue_finish_current_ok(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, LOAD_QUEUE_FINISH_CURRENT, [this, 0])?;
    Ok(())
}

/// `void SndLoadQueue_FinishCurrentFail(SndLoadQueue* a)` (0x002b_9e90): finishes the current
/// load with the queue flushed (`flush = 1`).
pub fn snd_load_queue_finish_current_fail(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, LOAD_QUEUE_FINISH_CURRENT, [this, 1])?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

fn a_snd_load_queue_cancel_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_cancel_bank(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_snd_bank_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_bank_load(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_snd_load_queue_alloc_async_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_alloc_async_buffer(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_snd_load_queue_push(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_push(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_void(c, ra, r);
}

fn a_snd_bank_man_notify_queue_heads(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_bank_man_notify_queue_heads(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_snd_load_queue_flush(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_flush(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_snd_load_queue_finish_current_ok(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_finish_current_ok(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_snd_load_queue_finish_current_fail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_load_queue_finish_current_fail(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_a728,
        a_snd_load_queue_cancel_bank,
        "SndLoadQueue_CancelBank",
    ),
    (0x0028_b320, a_snd_bank_load, "SndBank_Load"),
    (
        0x0028_a1e8,
        a_snd_load_queue_alloc_async_buffer,
        "SndLoadQueue_AllocAsyncBuffer",
    ),
    (0x0028_a558, a_snd_load_queue_push, "SndLoadQueue_Push"),
    (
        0x0028_b0f0,
        a_snd_bank_man_notify_queue_heads,
        "SndBankMan_NotifyQueueHeads",
    ),
    (0x0028_a230, a_snd_load_queue_flush, "SndLoadQueue_Flush"),
    (
        0x002b_9e70,
        a_snd_load_queue_finish_current_ok,
        "SndLoadQueue_FinishCurrentOk",
    ),
    (
        0x002b_9e90,
        a_snd_load_queue_finish_current_fail,
        "SndLoadQueue_FinishCurrentFail",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin, with the external callees
// faked through their override slots and the miss hook.

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee as ee;

    /// The gate word of this module's fakes (the old bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x2110;
    const MAGIC: u64 = 0x5e20_0002;

    /// Fixture region (inside DATA + 0x10000..0x40000): config words, the object structs, the
    /// ring data arrays, the vtables / manager chain, the strings and extra words.
    const CFG: u32 = DATA + 0x10000;
    const CFG_LOAD_ZERO: u32 = CFG;
    const CFG_LOAD_SIZE: u32 = CFG + 4;
    const CFG_BANK_ADD_STATUS: u32 = CFG + 8;
    const CFG_BANK_GET_SIZE: u32 = CFG + 0xc;
    const CFG_FINISH_DECREMENT: u32 = CFG + 0x10;
    const OBJ: u32 = DATA + 0x11000;
    const ARR: u32 = DATA + 0x12000;
    const EXTRA: u32 = DATA + 0x13000;
    const VTABLE: u32 = DATA + 0x14000;
    const STR: u32 = DATA + 0x15000;

    // --- Gated callee fakes. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident :: $slot:ident / $gen:ident, $addr:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC as u32 {
                    return fall_back(c, prev_cell($name), ee::$shard::$gen);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    gated_fake!(
        fake_start_next,
        s07::OVERRIDE_0028A298 / f_0028a298__generated,
        LOAD_QUEUE_START_NEXT
    );
    gated_fake!(
        fake_strcpy,
        s15::OVERRIDE_004166F4 / f_004166f4__generated,
        STRCPY
    );
    gated_fake!(
        fake_new_named,
        s10::OVERRIDE_00317E30 / f_00317e30__generated,
        OPERATOR_NEW_NAMED
    );
    gated_fake!(
        fake_bank_unload,
        s07::OVERRIDE_0028B528 / f_0028b528__generated,
        BANK_UNLOAD
    );
    gated_fake!(
        fake_bank_unload_linked,
        s07::OVERRIDE_0028B2D0 / f_0028b2d0__generated,
        BANK_UNLOAD_LINKED
    );
    gated_fake!(
        fake_load_into,
        s14::OVERRIDE_003E1BB8 / f_003e1bb8__generated,
        EA_FILE_LOAD_INTO
    );
    gated_fake!(
        fake_bank_add,
        s13::OVERRIDE_003B6098 / f_003b6098__generated,
        BANK_ADD
    );
    gated_fake!(
        fake_bank_get_size,
        s13::OVERRIDE_003B6528 / f_003b6528__generated,
        BANK_GET_SIZE
    );
    gated_fake!(
        fake_bank_move,
        s13::OVERRIDE_003B6548 / f_003b6548__generated,
        BANK_MOVE
    );
    gated_fake!(
        fake_alloc_named,
        s06::OVERRIDE_00252FA0 / f_00252fa0__generated,
        MEM_ALLOC_NAMED128
    );
    gated_fake!(
        fake_mem_free,
        s06::OVERRIDE_002523A8 / f_002523a8__generated,
        MEM_FREE
    );
    gated_fake!(
        fake_timer_delay,
        s14::OVERRIDE_003E4FB0 / f_003e4fb0__generated,
        TIMER_DELAY
    );
    gated_fake!(
        fake_ea_mem_free,
        s10::OVERRIDE_00317E98 / f_00317e98__generated,
        EA_MEM_FREE
    );

    /// `SndLoadQueue_FinishCurrent` logs the call; in the flush test it also drains the busy
    /// word (the old loop would otherwise spin on a fake that never clears it).
    fn fake_finish_current(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC as u32 {
            return fall_back(
                c,
                prev_cell(fake_finish_current),
                ee::s07::f_00289df0__generated,
            );
        }
        if c.bus.read32(CFG_FINISH_DECREMENT) != 0 {
            let this = c.g[A0][0] as u32;
            let busy = c.bus.read32(this.wrapping_add(Q_BUSY));
            if busy != 0 {
                c.bus.write32(this.wrapping_add(Q_BUSY), busy - 1);
            }
        }
        fakes::fake_call(c, LOAD_QUEUE_FINISH_CURRENT);
    }

    /// `EAFile_LoadFileGetSize` logs the call and writes the configured size through its out
    /// pointer.
    fn fake_load_get_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC as u32 {
            return fall_back(
                c,
                prev_cell(fake_load_get_size),
                ee::s14::f_003e1a70__generated,
            );
        }
        let out = c.g[A1][0] as u32;
        if out != 0 {
            c.bus.write32(out, c.bus.read32(CFG_LOAD_SIZE));
        }
        fakes::fake_call(c, EA_FILE_GET_SIZE);
    }

    fn install() {
        macro_rules! hook_fake {
            ($slot:path, $fake:ident) => {
                hook(std::ptr::addr_of_mut!($slot), $fake, prev_cell($fake));
            };
        }
        hook_fake!(ee::s07::OVERRIDE_00289DF0, fake_finish_current);
        hook_fake!(ee::s14::OVERRIDE_003E1A70, fake_load_get_size);
        hook_fake!(ee::s07::OVERRIDE_0028A298, fake_start_next);
        hook_fake!(ee::s15::OVERRIDE_004166F4, fake_strcpy);
        hook_fake!(ee::s10::OVERRIDE_00317E30, fake_new_named);
        hook_fake!(ee::s07::OVERRIDE_0028B528, fake_bank_unload);
        hook_fake!(ee::s07::OVERRIDE_0028B2D0, fake_bank_unload_linked);
        hook_fake!(ee::s14::OVERRIDE_003E1BB8, fake_load_into);
        hook_fake!(ee::s13::OVERRIDE_003B6098, fake_bank_add);
        hook_fake!(ee::s13::OVERRIDE_003B6528, fake_bank_get_size);
        hook_fake!(ee::s13::OVERRIDE_003B6548, fake_bank_move);
        hook_fake!(ee::s06::OVERRIDE_00252FA0, fake_alloc_named);
        hook_fake!(ee::s06::OVERRIDE_002523A8, fake_mem_free);
        hook_fake!(ee::s14::OVERRIDE_003E4FB0, fake_timer_delay);
        hook_fake!(ee::s10::OVERRIDE_00317E98, fake_ea_mem_free);
    }

    /// The deterministic forced results and the early-return controls of the bank-load test.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            EA_FILE_LOAD_INTO | EA_FILE_GET_SIZE => {
                if c.bus.read32(CFG_LOAD_ZERO) != 0 {
                    Map::AsWith(*r, 0)
                } else {
                    Map::Keep
                }
            }
            BANK_ADD => Map::AsWith(*r, c.bus.read32(CFG_BANK_ADD_STATUS) as u64),
            BANK_GET_SIZE => Map::AsWith(*r, c.bus.read32(CFG_BANK_GET_SIZE) as u64),
            _ => Map::Keep,
        }
    }

    fn arm(c: &mut Cpu) {
        c.bus.write32(GATE, MAGIC as u32);
    }

    // --- SndLoadQueue_CancelBank. --------------------------------------------------------------

    const RINGS: [u32; 4] = [Q_RING_BANK, Q_RING_SLOT, Q_RING_TYPE, Q_RING_FLAGS];

    /// Coherent rings of size 2-6 with 0..size-1 entries; busy 0/1; the current bank matching
    /// for the finish path on some seeds; matching entries absent, one (at a random place) or
    /// all; a few incoherent empty auxiliary rings; canonical and non-canonical bank arguments.
    /// The events inside the loop are not reached (no cycles are charged).
    fn cancel_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a72, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a728 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        fill(c, &mut r, ARR, 0x100);
        let this = OBJ;
        let empty = seed % 7 == 0;
        let sizes: [u32; 4] = [
            2 + r.next_u32() % 5,
            2 + r.next_u32() % 5,
            2 + r.next_u32() % 5,
            2 + r.next_u32() % 5,
        ];
        let tails: [u32; 4] = [
            r.next_u32() % sizes[0],
            r.next_u32() % sizes[1],
            r.next_u32() % sizes[2],
            r.next_u32() % sizes[3],
        ];
        let min_size = *sizes.iter().min().unwrap();
        let count = if empty {
            0
        } else {
            1 + r.next_u32() % (min_size - 1)
        };
        let bank = 1 + (seed % 3) as u32;
        let mut busy = if seed % 2 == 0 { 1 } else { 0 };
        let finish_case = busy == 1 && count > 0 && seed % 4 == 0;
        if !finish_case && busy == 1 && count > 0 && seed % 12 == 10 {
            busy = 0;
        }
        let match_mode = (seed / 4) % 3;
        // The bank entries in queue order (0 is the tail).
        let mut values: Vec<u32> = (0..count).map(|_| bank + 1 + r.next_u32() % 5).collect();
        if finish_case {
            values[0] = bank;
        } else if !empty {
            if match_mode == 1 {
                let pos = (r.next_u32() % count) as usize;
                values[pos] = bank;
            } else if match_mode == 2 {
                for v in values.iter_mut() {
                    *v = bank;
                }
            }
        }
        let incoherent_slot = !empty && seed % 13 == 0;
        let incoherent_type = !empty && seed % 17 == 0;
        for k in 0..4usize {
            let size = sizes[k];
            let tail = tails[k];
            let base = this.wrapping_add(RINGS[k]);
            let data = ARR + 0x40 * k as u32;
            let mut head = (tail + count) % size;
            if (k == 1 && incoherent_slot) || (k == 2 && incoherent_type) {
                head = tail;
            }
            c.bus.write32(base + RING_SIZE, size);
            c.bus.write32(base + RING_DATA, data);
            c.bus.write32(base + RING_HEAD, head);
            c.bus.write32(base + RING_TAIL, tail);
        }
        for i in 0..count {
            let v = values[i as usize];
            let idx = (tails[0] + i) % sizes[0];
            c.bus.write32(ARR + 4 * idx, v);
            for k in 1..4usize {
                let idx = (tails[k] + i) % sizes[k];
                let val = r.next_u32();
                c.bus.write32(ARR + 0x40 * k as u32 + 4 * idx, val);
            }
        }
        c.bus.write32(this + Q_BUSY, busy);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = if seed % 23 == 0 {
            (1u64 << 32) | bank as u64
        } else {
            sx(bank)
        };
        c.pc = 0x0028_a728;
    }

    /// `SndLoadQueue_CancelBank`: the finish path, the empty queue, busy and idle tails, matching
    /// entries (single, all, none) and rotation of the parallel slot/type/flags rings, including
    /// a non-canonical bank argument and incoherent auxiliary rings. Not reached: event delivery
    /// inside the loop (native code charges no cycles) and an unwinding callee.
    #[test]
    fn snd_load_queue_cancel_bank_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s07::f_0028a728__generated,
            a_snd_load_queue_cancel_bank,
            300,
            &cancel_setup,
            map,
            &[],
        );
    }

    // --- SndBank_Load. -------------------------------------------------------------------------

    /// All allocation locations (0, 1, 2, 3, 4, -1), the file-layer early returns, the three
    /// status values handled specially (7, 8, 1, other), the stream-memory vtable call and the
    /// final vtable slot/strcpy. The vtable targets are the miss fake.
    fn bank_load_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0b32, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28b320 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x60 / 4);
        let location = match seed % 6 {
            0 => 0i32,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            _ => -1,
        };
        let q = seed / 6;
        let load_zero = q % 5 == 0;
        let status = [7u32, 8, 1, 3][(q % 4) as usize];
        let load_size = 0x80 + r.next_u32() % 0x400;
        let bank_size = 0x40 + r.next_u32() % 0x200;
        c.bus.write32(CFG_LOAD_ZERO, load_zero as u32);
        c.bus.write32(CFG_LOAD_SIZE, load_size);
        c.bus.write32(CFG_BANK_ADD_STATUS, status);
        c.bus.write32(CFG_BANK_GET_SIZE, bank_size);
        c.bus.write32(CFG_FINISH_DECREMENT, 0);

        let this = OBJ;
        c.bus.write32(this + BANK_LOCATION, location as u32);
        c.bus.write32(this + BANK_HANDLE, r.next_u32());
        c.bus.write32(this + BANK_STREAM_FIELD, r.next_u32());
        c.bus.write32(this + BANK_DATA, ARR + 0x40);
        c.bus.write32(this + BANK_SIZE, r.next_u32());
        c.bus.write32(this + BANK_LOADED, r.next_u32());
        for off in (BANK_NAME..BANK_NAME + 0x20).step_by(4) {
            c.bus.write32(this + off, r.next_u32());
        }
        // The sound manager chain at gp + 0x524.
        let manager = EXTRA;
        let slot = EXTRA + 0x40;
        let obj = EXTRA + 0x80;
        let vt = EXTRA + 0x100;
        c.bus.write32(GAME_GP + GP_SOUND_MANAGER, manager);
        c.bus.write32(manager + MANAGER_OBJECT, slot);
        c.bus.write32(slot, obj);
        c.bus.write32(obj, vt);
        let d1 = ((r.next_u32() as i16) & !3_i16) as u16;
        let d2 = ((r.next_u32() as i16) & !3_i16) as u16;
        c.bus.write16(vt + 0x30, d1);
        c.bus.write32(vt + 0x34, fakes::FAKE);
        c.bus.write16(vt + 0x38, d2);
        c.bus.write32(vt + 0x3c, fakes::FAKE);
        // The fixture string area (strcpy is faked; the `file` pointer only needs to be valid
        // and aligned).
        for i in 0..32u32 {
            c.bus.write8(STR + i, b'f');
        }

        let align = match seed % 7 {
            0 => 0x100,
            3 => 0x204,
            _ => 0,
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(STR);
        c.g[A2][0] = sx(align);
        c.pc = 0x0028_b320;
    }

    /// `SndBank_Load`: all load locations, early returns of both file loaders, the three status
    /// arms and their type-dependent sub-arms, the stream vtable call and the final vtable slot
    /// and `strcpy`. Not reached: an unpredicted non-zero upper half of a returned handle
    /// through the fake (the deterministic fake's results are canonical) and unwinding callees.
    #[test]
    fn snd_bank_load_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s07::f_0028b320__generated,
            a_snd_bank_load,
            240,
            &bank_load_setup,
            map,
            &[],
        );
    }

    // --- SndLoadQueue_AllocAsyncBuffer. --------------------------------------------------------

    /// Zero and non-zero 64-bit sizes and arbitrary full 64-bit flags: the zero path skips the
    /// allocator, the other forwards whole size and flags and stores the low words.
    fn alloc_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a1e, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a1e8 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        let this = OBJ;
        let size: u64 = match seed % 4 {
            0 => 0,
            1 => (r.next_u32() & 0xffff0 | 0x10) as u64,
            2 => ((r.next_u32() as u64) << 32) | (r.next_u32() & 0xffff0 | 0x10) as u64,
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        };
        let size = if seed % 4 == 3 && size == 0 { 1 } else { size };
        let flags = if seed % 5 == 0 {
            0
        } else {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = size;
        c.g[A2][0] = flags;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.pc = 0x0028_a1e8;
    }

    /// `SndLoadQueue_AllocAsyncBuffer`: the zero-size path and non-zero sizes with whole 64-bit
    /// size and flags (including non-canonical high halves). Not reached: unwinding callees.
    #[test]
    fn snd_load_queue_alloc_async_buffer_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s07::f_0028a1e8__generated,
            a_snd_load_queue_alloc_async_buffer,
            120,
            &alloc_setup,
            map,
            &[],
        );
    }

    // --- SndLoadQueue_Push. --------------------------------------------------------------------

    /// Four rings of sizes 1-5 with independent heads/tails (each full and with room across the
    /// seeds), name slots 0-7 (wrapping at 6), arbitrary ids/types/flags and the faked `strcpy`
    /// and `StartNext`.
    fn push_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a55, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a558 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        fill(c, &mut r, ARR, 0x100);
        let this = OBJ;
        let rings = [Q_RING_BANK, Q_RING_SLOT, Q_RING_TYPE, Q_RING_FLAGS];
        for (k, base_off) in rings.into_iter().enumerate() {
            let size = 1 + r.next_u32() % 5;
            let head = r.next_u32() % size;
            let rem = (head + 1) % size;
            let full = ((seed >> k) & 1) == 1;
            let mut tail = r.next_u32() % size;
            if full {
                tail = rem;
            } else if tail == rem {
                tail = (rem + 1) % size;
                if tail == rem {
                    tail = 0;
                }
            }
            let data = ARR + 0x40 * k as u32;
            let base = this + base_off;
            c.bus.write32(base + RING_SIZE, size);
            c.bus.write32(base + RING_DATA, data);
            c.bus.write32(base + RING_HEAD, head);
            c.bus.write32(base + RING_TAIL, tail);
        }
        c.bus.write32(this + Q_SLOT, r.next_u32() % 8);
        let name = STR + 4 * (r.next_u32() % 0x40);
        let bank = r.next_u32();
        let mem_type = r.next_u32();
        let mem_flags = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = bank as u64;
        c.g[A2][0] = sx(name);
        c.g[A3][0] = mem_type as u64;
        c.g[T0][0] = mem_flags as u64;
        c.pc = 0x0028_a558;
    }

    /// `SndLoadQueue_Push`: each ring full or with room, head wrap at the size, the name-slot
    /// copy destination for slots 0-7 (wrap at 6), and the final `StartNext`. Not reached:
    /// events or unwinding callees (the fakes always return).
    #[test]
    fn snd_load_queue_push_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s07::f_0028a558__generated,
            a_snd_load_queue_push,
            240,
            &push_setup,
            map,
            &[],
        );
    }

    // --- SndBankMan_NotifyQueueHeads. ----------------------------------------------------------

    /// Both queues empty/non-empty in all four combinations, random deltas (positive and
    /// negative), the virtual slot target and canonical and non-canonical queue arguments.
    fn notify_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0b0f, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28b0f0 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        fill(c, &mut r, ARR, 0x40);
        let this = OBJ;
        let vt = VTABLE;
        let (nonempty0, nonempty1) = (seed & 1 != 0, seed & 2 != 0);
        for (k, base_off, nonempty) in [
            (0u32, Q_RING_BANK, nonempty0),
            (1u32, Q_RING_FLAGS, nonempty1),
        ] {
            let size = 2 + r.next_u32() % 4;
            let head = r.next_u32() % size;
            let tail = if nonempty {
                let mut t = r.next_u32() % size;
                if t == head {
                    t = (head + 1) % size;
                }
                t
            } else {
                head
            };
            let data = ARR + 0x40 * k;
            let base = this + base_off;
            c.bus.write32(base + RING_SIZE, size);
            c.bus.write32(base + RING_DATA, data);
            c.bus.write32(base + RING_HEAD, head);
            c.bus.write32(base + RING_TAIL, tail);
            let val = if r.next_u32() % 5 == 0 {
                0xffff_ffff
            } else {
                1 + r.next_u32() % 10
            };
            c.bus
                .write32(data + 4 * (r.next_u32() % size), r.next_u32());
            c.bus.write32(data + 4 * tail, val);
        }
        c.bus.write32(this + Q_MANAGER, vt);
        let delta = (r.next_u32() as i16) as u16;
        c.bus.write16(vt + 0x18, delta);
        c.bus.write32(vt + 0x1c, fakes::FAKE);
        let queue = if seed % 4 == 0 {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32() % 16)
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = queue;
        c.pc = 0x0028_b0f0;
    }

    /// `SndBankMan_NotifyQueueHeads`: both queues empty/non-empty, the signed vtable delta, the
    /// head entries (including -1 values and the empty sentinel) and the queue argument passed
    /// whole in `a2`. Not reached: unwinding virtual callees (the miss fake always returns).
    #[test]
    fn snd_bank_man_notify_queue_heads_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s07::f_0028b0f0__generated,
            a_snd_bank_man_notify_queue_heads,
            120,
            &notify_setup,
            map,
            &[],
        );
    }

    // --- SndLoadQueue_Flush. -------------------------------------------------------------------

    /// Busy counts 0-3 (the fake `FinishCurrent` drains one per call), with and without the
    /// async buffer; the delay rounds and the free.
    fn flush_setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ 0x0a23, 0);
        arm(c);
        let mut r = Rng(MAGIC ^ 0x28a230 ^ ((seed as u64) << 32));
        fill(c, &mut r, OBJ, 0x1e0 / 4);
        let this = OBJ;
        c.bus.write32(CFG_FINISH_DECREMENT, 1);
        c.bus.write32(this + Q_BUSY, seed % 4);
        let buffer = if (seed / 4) % 2 == 0 { 0 } else { ARR };
        c.bus.write32(this + Q_BUFFER, buffer);
        c.bus.write32(this + Q_BUFFER_SIZE, r.next_u32() | 1);
        c.g[A0][0] = sx(this);
        c.pc = 0x0028_a230;
    }

    /// `SndLoadQueue_Flush`: 0-3 busy rounds (each calls `FinishCurrent`, then `EATimer_Delay(2)`
    /// between rounds) and with/without the buffer to free. Not reached: unwinding callees and
    /// the resume entries (the typed body starts at the entry only).
    #[test]
    fn snd_load_queue_flush_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s07::f_0028a230__generated,
            a_snd_load_queue_flush,
            64,
            &flush_setup,
            map,
            &[],
        );
    }

    // --- SndLoadQueue_FinishCurrentOk / Fail. --------------------------------------------------

    fn finish_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC ^ entry as u64, 0);
        arm(c);
        c.bus.write32(CFG_FINISH_DECREMENT, 0);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = (seed as u64).wrapping_mul(0x101);
        c.pc = entry;
    }

    /// `SndLoadQueue_FinishCurrentOk`: the one call with `flush = 0` (the incoming `a1` is
    /// overwritten). Not reached: unwinding `FinishCurrent`.
    #[test]
    fn snd_load_queue_finish_current_ok_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s08::f_002b9e70__generated,
            a_snd_load_queue_finish_current_ok,
            24,
            &|c, seed| finish_setup(c, seed, 0x002b_9e70),
            map,
            &[],
        );
    }

    /// `SndLoadQueue_FinishCurrentFail`: the one call with `flush = 1`. Not reached: unwinding
    /// `FinishCurrent`.
    #[test]
    fn snd_load_queue_finish_current_fail_boundary() {
        install();
        fakes::boundary_mapped(
            ee::s08::f_002b9e90__generated,
            a_snd_load_queue_finish_current_fail,
            24,
            &|c, seed| finish_setup(c, seed, 0x002b_9e90),
            map,
            &[],
        );
    }
}
