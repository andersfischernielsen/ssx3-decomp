//! `misc_21` (`misc`), native (cluster n32, list `list-n32-misc-misc-21`): the EA allocator
//! wrappers and mutex/stats helpers, the RefPack size sniffer, the exit/handler/fatal-error
//! utilities, the memory move/validity/CRC helpers, the object-interface serializers and the
//! EACore global constructor, in list order.
//!
//! Guest objects, tables, stream cursors, buffers and globals stay in guest RAM at their real
//! layouts through the named offsets below. Calls into code that is still register-level stay
//! `gcall`/`call_full` calls by address, so the call logs match the old bodies'. The allocator
//! wrappers keep whole 64-bit argument and result lanes. `Serialize_WriteString` is a resumable
//! dispatcher-shaped loop: `WStrState` carries its loop state and caller `ra` across an event
//! back-edge unwind at `0x002d_2420`. `Serialize_ReadDataBlock` keeps the old reload order of
//! `*out`, the block's `Size` and `Data` across the legacy calls.
//!
//! Floats: none (the serializers move raw float bit patterns through `f12`). Not reproduced on
//! purpose: cycle charges, guest stack frames and saved registers, stale argument registers for
//! callees that ignore them, and event back-edge delivery timing (native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due). `EA_Abort` and `EA_AssertNotBusy`
//! keep their old trap as a fatal `break` (`c.brk`), which halts the machine in the real run and
//! is recorded by the test hook. Kernel services: none.
//!
//! `EA_DebugMessage` (0x003e6070) and `EA_FatalError` (0x003e60e8) format with the owned printf
//! (`ssx3_game_sys::printf::sprintf_slots`: the saved `a1..t3` slots, then the caller's stack
//! words) into a Rust `Vec`; the message goes to the guest in a lent stack buffer filled by the
//! typed code (the abort-message hook is a registered function pointer, a real boundary; the
//! `Debug_Printf` calls only read it). `Serialize_ReadVec3` (0x002d25a0),
//! `Serialize_ReadQuat` (0x002d26f8) and `Serialize_ReadString` (0x002d27b0) read the stream
//! words and bytes with an owned stream reader (`stream_next_u32` / `stream_next_u8`: what
//! `Serialize_ReadU32` / `Serialize_ReadU8` do to `*stream`, without their out-pointer store),
//! so no stack scratch is lent to those register-level callees; the string bytes still land in
//! the global buffer `0x004d49b8`, which `strcpy` reads.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::sprintf_slots;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_REPORT_STATS_LOCKED: u32 = 0x0031_9cc8;
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
const EA_RUN_FATAL_HANDLERS: u32 = 0x003e_49b8;
const EA_MEM_COPY: u32 = 0x003e_6574;
const STRLEN: u32 = 0x0041_6810;
const SERIALIZE_WRITE_U32: u32 = 0x002d_21d0;
const SERIALIZE_WRITE_U32_2: u32 = 0x002d_2210;
const SERIALIZE_WRITE_U8: u32 = 0x002d_23c8;
const SERIALIZE_READ_U32: u32 = 0x002d_2510;
const SERIALIZE_READ_U32_2: u32 = 0x002d_2558;
const SERIALIZE_READ_U8: u32 = 0x002d_2790;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `EA_MemAllocDefault` / `EA_MemAllocTagged`: the default allocation name and the gp-relative
/// default tag word (`gp + 0xd94`).
const EA_ALLOC_DEFAULT_NAME: u64 = 0x004a_3e88;
const EA_DEFAULT_TAG_GP: u32 = 0xd94;

/// `EA_MemSyncLock`: the global EA memory mutex (`0x540000 - 0x7500`).
const EA_MEM_MUTEX: u32 = 0x0053_8b00;

/// `EA_RunFatalHandlers`: the 64-slot handler table (`0x0045_0c78`; slot 63 at `+0xfc`).
const FATAL_HANDLER_TABLE: u32 = 0x0045_0c78;
const FATAL_SLOTS: u32 = 0x40;
const FATAL_LOOP_HEAD: u32 = 0x003e_49d8;

/// `EA_Abort`: trap pc/code.
const EA_ABORT_TRAP_PC: u32 = 0x003e_4a20;

/// `EA_AddShutdownHandler`: table, scan heads and slot count.
const SHUTDOWN_TABLE: u32 = 0x0045_0c78;
const SHUTDOWN_SLOTS: i32 = 0x40;
const SHUTDOWN_SCAN_HEAD: u32 = 0x003e_4a40;
const SHUTDOWN_EMPTY_HEAD: u32 = 0x003e_4a74;

/// `EA_MemMove`: the backward loop's event head.
const MEM_MOVE_BACK_HEAD: u32 = 0x003e_61d0;

/// `EA_AssertNotBusy`: the busy flag and trap pc/code.
const BUSY_FLAG: u32 = 0x0045_0da4;
const ASSERT_BUSY_TRAP_PC: u32 = 0x003e_62c0;
const ASSERT_BUSY_TRAP_CODE: u32 = 6;

/// `EA_Crc16`: the 256-entry halfword CRC table and the byte-loop event head.
const CRC_TABLE: u32 = 0x0045_1018;
const CRC_LOOP_HEAD: u32 = 0x003e_62f0;

/// `Serialize_WriteDataBlock`: data block fields (`Size` at `+0`, `Data` at `+4`) and the loop
/// event head.
const COMM_BLOCK_SIZE: u32 = 0x0;
const COMM_BLOCK_DATA: u32 = 0x4;
const WRITE_DATA_BLOCK_HEAD: u32 = 0x002d_24c0;

/// `Serialize_WriteString`: entry, resume head and end (dispatcher range), plus the
/// `Serialize_ReadDataBlock` names, flags and read-loop event head.
const WRITE_STRING_ENTRY: u32 = 0x002d_23e8;
const WRITE_STRING_HEAD: u32 = 0x002d_2420;
const WRITE_STRING_END: u32 = 0x002d_2478;
const COMM_DATA_BLOCK_NAME: u32 = 0x0048_6778;
const COMM_DATA_NAME: u32 = 0x0048_6788;
const COMM_ALLOC_FLAGS: u32 = 0x100;
const READ_DATA_BLOCK_HEAD: u32 = 0x002d_28f8;

/// `Serialize_ReadVec4` / `Serialize_ReadMatrix`: loop heads.
const READ_VEC4_HEAD: u32 = 0x002d_2650;

/// `Serialize_ReadVec3` loop head, `Serialize_ReadString` loop head, the global string buffer it
/// fills (1000 bytes), its heap allocation name, and the `strcpy` it ends with.
const READ_VEC3_HEAD: u32 = 0x002d_25d0;
const READ_STRING_HEAD: u32 = 0x002d_27e8;
const READ_STRING_BUF: u32 = 0x004d_49b8;
const READ_STRING_MAX: u32 = 1000;
const READ_STRING_ALLOC_NAME: u32 = 0x0048_6768;
const READ_STRING_ALLOC_FLAGS: u32 = 0x100;
const STRCPY: u32 = 0x0041_66f4;

/// `EA_DebugMessage` / `EA_FatalError`: the abort-message hook word, the `"%s"` argument the hook
/// gets, the `Debug_Printf` formats (`"ERROR %s"`, `"FILE %s LINE %d"`), the abort file name and
/// line words, and the old message buffer size.
const ABORT_HOOK: u32 = 0x0045_0dd8;
const ABORT_HOOK_FMT: u32 = 0x0049_5ee8;
const FATAL_ERROR_FMT: u32 = 0x0049_5ef0;
const FATAL_FILE_FMT: u32 = 0x0049_5f00;
const ABORT_FILE_NAME: u32 = 0x0045_100c;
const ABORT_LINE_NUM: u32 = 0x0045_1010;
const FATAL_CHANNEL: u32 = 2;
const MESSAGE_BUF: u32 = 0x200;
const DEBUG_PRINTF: u32 = 0x003e_5d30;
const EA_ABORT: u32 = 0x003e_4a10;
const READ_MATRIX_HEAD: u32 = 0x002d_26b8;

// --- Helpers. ----------------------------------------------------------------------------------

/// `gcall` returning the callee's whole 64-bit `v0`.
fn gcall64(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

/// Call `target` with whole 64-bit argument lanes (a0..a3, t0..t3) through the function
/// table, returning the whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- EA_MemAllocDefault (0x00317d20) and EA_MemAllocTagged (0x00317d48). ----------------------

/// The shared body of both allocator wrappers: read the default tag word from `gp + 0xd94` and
/// call `EA_MemAllocNamed(size, "0x4a3e88", tag, 0)`, returning its whole 64-bit result.
fn mem_alloc_default_named(c: &mut Cpu, size: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let tag = c.lw(gp.wrapping_add(EA_DEFAULT_TAG_GP));
    call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [size, EA_ALLOC_DEFAULT_NAME, tag, 0, 0, 0, 0, 0],
    )
}

/// `void *EA_MemAllocDefault(size_t size)` (0x317d20).
pub fn ea_mem_alloc_default(c: &mut Cpu, size: u64) -> R<u64> {
    mem_alloc_default_named(c, size)
}

fn a_ea_mem_alloc_default(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 0);
    if let Ok(v) = ea_mem_alloc_default(c, size) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void *EA_MemAllocTagged(size_t size, ...)` (0x317d48).
pub fn ea_mem_alloc_tagged(c: &mut Cpu, size: u64) -> R<u64> {
    mem_alloc_default_named(c, size)
}

fn a_ea_mem_alloc_tagged(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 0);
    if let Ok(v) = ea_mem_alloc_tagged(c, size) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EA_MemSyncLock (0x00317ee0). -------------------------------------------------------------

/// `void EA_MemSyncLock(void)` (0x317ee0): lock then unlock the global EA memory mutex,
/// returning the whole 64-bit value the unlock leaves in `v0`.
pub fn ea_mem_sync_lock(c: &mut Cpu) -> R<u64> {
    let _ = gcall64(c, EA_MUTEX_LOCK, &[EA_MEM_MUTEX])?;
    gcall64(c, EA_MUTEX_UNLOCK, &[EA_MEM_MUTEX])
}

fn a_ea_mem_sync_lock(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ea_mem_sync_lock(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EA_MemReportStats_Wrapper (0x00317f18). --------------------------------------------------

/// `void EA_MemReportStats_Wrapper(void)` (0x317f18): call the locked pool-statistics
/// reporter with no arguments and return its whole 64-bit `v0`.
pub fn ea_mem_report_stats_wrapper(c: &mut Cpu) -> R<u64> {
    gcall64(c, MEM_REPORT_STATS_LOCKED, &[])
}

fn a_ea_mem_report_stats_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ea_mem_report_stats_wrapper(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EAC_GetUnpackedSize (0x003b4818). --------------------------------------------------------

fn eac_get24(c: &mut Cpu, p: u32) -> u64 {
    let b0 = c.lbu(p.wrapping_add(2)) as u32;
    let b1 = c.lbu(p.wrapping_add(3)) as u32;
    let b2 = c.lbu(p.wrapping_add(4)) as u32;
    ((b0 << 16) | (b1 << 8) | b2) as u64
}

fn eac_get32(c: &mut Cpu, p: u32) -> u64 {
    let b0 = c.lbu(p.wrapping_add(2)) as u32;
    let b1 = c.lbu(p.wrapping_add(3)) as u32;
    let b2 = c.lbu(p.wrapping_add(4)) as u32;
    let b3 = c.lbu(p.wrapping_add(5)) as u32;
    let v = (b0 << 24) | (b1 << 16) | (b2 << 8) | b3;
    sx(v)
}

/// `int EAC_GetUnpackedSize(void* data)` (0x3b4818): the unpacked size from an EAC/RefPack
/// header. Byte 1 must be `0xFB`; the low-bit-masked tag selects the 24-bit short form
/// (`0x10`, `0x18`, `0x1A`, `0x1E`, `0x30`, `0x32`, `0x34`, `0x46`), the 32-bit long form
/// (`0x90`, `0x98`, `0x9A`, `0x9E`, `0xB0`, `0xB2`, `0xB4`, `0xC6`, sign-extended), or 0
/// (`0xC0` and every other tag). Returns the full 64-bit `v0`.
pub fn eac_get_unpacked_size(c: &mut Cpu, data: u32) -> u64 {
    if c.lbu(data.wrapping_add(1)) != 0xfb {
        return 0;
    }
    let tag = (c.lbu(data) as u32) & 0xfe;
    match tag {
        0x10 | 0x18 | 0x1a | 0x1e | 0x30 | 0x32 | 0x34 | 0x46 => eac_get24(c, data),
        0x90 | 0x98 | 0x9a | 0x9e | 0xb0 | 0xb2 | 0xb4 | 0xc6 => eac_get32(c, data),
        _ => 0,
    }
}

fn a_eac_get_unpacked_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let data = arg(c, 0);
    let v = eac_get_unpacked_size(c, data);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- EA_RunFatalHandlers (0x003e49b8). --------------------------------------------------------

/// `void EA_RunFatalHandlers(void)` (0x3e49b8): call every set handler in the 64-slot table
/// from slot 63 down to slot 0, clearing each slot after it runs (or is skipped). Returns the
/// final `v0` (the last slot's handler word, or the last handler's answer when slot 0 is set).
pub fn ea_run_fatal_handlers(c: &mut Cpu) -> R<u64> {
    let mut slot = FATAL_HANDLER_TABLE.wrapping_add(4 * (FATAL_SLOTS - 1));
    let mut remaining = FATAL_SLOTS as i32 - 1;
    let mut v0 = 0u64;
    let _ = v0;
    loop {
        let word = c.lw(slot);
        let handler = word as u32;
        remaining -= 1;
        v0 = word;
        if handler != 0 {
            v0 = gcall64(c, handler, &[])?;
        }
        c.sw(slot, 0);
        let more = remaining >= 0;
        slot = slot.wrapping_sub(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FATAL_LOOP_HEAD);
        }
    }
    Ok(v0)
}

fn a_ea_run_fatal_handlers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ea_run_fatal_handlers(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EA_Abort (0x003e4a10). --------------------------------------------------------------------

/// `void EA_Abort(void)` (0x3e4a10): run the fatal handlers, then trap (`break 0xffff`).
/// The trap is the old fatal `break`; the adapter leaves `pc` as the trap hook sets it.
pub fn ea_abort(c: &mut Cpu) -> R<u64> {
    let v = gcall64(c, EA_RUN_FATAL_HANDLERS, &[])?;
    c.pc = EA_ABORT_TRAP_PC;
    c.brk(EA_ABORT_TRAP_PC, 65535);
    Ok(v)
}

fn a_ea_abort(c: &mut Cpu) {
    if let Ok(v) = ea_abort(c) {
        c.g[V0][0] = v;
    }
}

// --- EA_AddShutdownHandler (0x003e4a30). ------------------------------------------------------

/// `void EA_AddShutdownHandler(void (*fn)(void))` (0x3e4a30): register `fn` in the 64-slot
/// table at `0x450c78` unless already present; otherwise insert into the first empty slot
/// (slot 0 written directly when free) and silently keep a full table. Returns the old body's
/// final `v0` (the matching word, 0 for the direct slot-0 write, or `0x450c78`).
pub fn ea_add_shutdown_handler(c: &mut Cpu, handler: u64) -> u64 {
    let mut slot = SHUTDOWN_TABLE;
    let mut count = 0u32;
    loop {
        let word = c.lw(slot);
        count = count.wrapping_add(1);
        if word == handler {
            return word;
        }
        let more = (sx(count) as i64) < SHUTDOWN_SLOTS as i64;
        slot = sx(slot.wrapping_add(4)) as u32;
        if more {
            if event_due(c) {
                deliver_event_here(c, SHUTDOWN_SCAN_HEAD);
            }
            continue;
        }
        break;
    }
    if c.lw(SHUTDOWN_TABLE) == 0 {
        c.sw(SHUTDOWN_TABLE, handler);
        return 0;
    }
    let mut i = 1u32;
    loop {
        let more = (sx(i) as i64) < SHUTDOWN_SLOTS as i64;
        if !more {
            return sx(SHUTDOWN_TABLE);
        }
        let addr = sx(SHUTDOWN_TABLE.wrapping_add(i.wrapping_shl(2))) as u32;
        let word = c.lw(addr);
        i = sx(i.wrapping_add(1)) as u32;
        if word != 0 {
            if event_due(c) {
                deliver_event_here(c, SHUTDOWN_EMPTY_HEAD);
            }
            continue;
        }
        c.sw(addr, handler);
        return sx(SHUTDOWN_TABLE);
    }
}

fn a_ea_add_shutdown_handler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let handler = arg64(c, 0);
    let v = ea_add_shutdown_handler(c, handler);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- EA_MemMove (0x003e6188). ------------------------------------------------------------------

/// `void EA_MemMove(void* dst, const void* src, size_t n)` (0x3e6188): copy `n` bytes,
/// backwards from the ends when `dst` overlaps the tail of `[src, src+n)`, otherwise forward
/// through `EA_MemCopy`. Whole 64-bit address comparisons and lanes are preserved; the
/// backward loop yields the last copied byte (or -1 when its zero-length guard skips it).
pub fn ea_mem_move(c: &mut Cpu, dst: u64, src: u64, n: u64) -> R<u64> {
    let n_low = n as u32;
    // The old twin leaves the false compare result in `v0` on both forward arms;
    // `EA_MemCopy` does not write `v0`, so it reaches the epilogue as the result.
    if !(src < dst) {
        c.g[V0][0] = 0;
        return call_full(c, EA_MEM_COPY, [dst, src, n, 0, 0, 0, 0, 0]);
    }
    let src_end = sx((src as u32).wrapping_add(n_low));
    if !(dst < src_end) {
        c.g[V0][0] = 0;
        return call_full(c, EA_MEM_COPY, [dst, src, n, 0, 0, 0, 0, 0]);
    }
    let mut d = sx((dst as u32).wrapping_add(n_low));
    let mut s = src_end;
    let mut remaining = sx(n_low.wrapping_sub(1));
    let mut v0 = 0xffff_ffff_ffff_ffffu64;
    if remaining != 0xffff_ffff_ffff_ffff {
        loop {
            s = sx((s as u32).wrapping_sub(1));
            d = sx((d as u32).wrapping_sub(1));
            v0 = c.lbu(s as u32);
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = remaining != 0xffff_ffff_ffff_ffff;
            c.sb(d as u32, v0);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MEM_MOVE_BACK_HEAD);
            }
        }
    }
    Ok(v0)
}

fn a_ea_mem_move(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let dst = arg64(c, 0);
    let src = arg64(c, 1);
    let n = arg64(c, 2);
    if let Ok(v) = ea_mem_move(c, dst, src, n) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EA_IsValidPointer (0x003e6240). ----------------------------------------------------------

fn ptr_in_range(addr: u32, base: u32, max_delta: u32) -> bool {
    sx(addr.wrapping_sub(base)) <= max_delta as u64
}

/// `int EA_IsValidPointer(void* p)` (0x3e6240): nonzero when `p` lies in one of the mapped
/// ranges: `[0x00100000, 0x07FFFFFF]`, `[0x10000000, 0x14000000]`,
/// `[0x20100000, 0x27FFFFFF]`, `[0x30100000, 0x37FFFFFF]` or `[0x70000000, 0x70003FFF]`.
pub fn ea_is_valid_pointer(addr: u32) -> u64 {
    let valid = ptr_in_range(addr, 0x0010_0000, 0x07ef_ffff)
        || ptr_in_range(addr, 0x1000_0000, 0x0400_0000)
        || ptr_in_range(addr, 0x2010_0000, 0x07ef_ffff)
        || ptr_in_range(addr, 0x3010_0000, 0x07ef_ffff)
        || ptr_in_range(addr, 0x7000_0000, 0x3fff);
    valid as u64
}

fn a_ea_is_valid_pointer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let addr = arg(c, 0);
    let v = ea_is_valid_pointer(addr);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- EA_AssertNotBusy (0x003e62b0). -----------------------------------------------------------

/// `void EA_AssertNotBusy(void)` (0x3e62b0): trap unless the busy flag at `0x450da4` is
/// clear. Returns whether it was idle; the adapter leaves `v0 = 0x450000` and returns only
/// when idle (otherwise the trap hook has set `pc`).
pub fn ea_assert_not_busy(c: &mut Cpu) -> bool {
    if c.lw(BUSY_FLAG) != 0 {
        c.brk(ASSERT_BUSY_TRAP_PC, ASSERT_BUSY_TRAP_CODE);
        false
    } else {
        true
    }
}

fn a_ea_assert_not_busy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c.g[V0][0] = 0x0045_0000;
    if ea_assert_not_busy(c) {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EA_Crc16 (0x003e62d0). -------------------------------------------------------------------

/// `int EA_Crc16(void* buf, int size, int seed)` (0x3e62d0): CRC-16 over `size` bytes with
/// the table at `0x451018`, seeded with `seed & 0xFFFF`; an empty (or backwards) range returns
/// the seed unchanged.
pub fn ea_crc16(c: &mut Cpu, buf: u64, size: u32, seed: u64) -> u64 {
    let end = sx((buf as u32).wrapping_add(size));
    let mut cursor = buf;
    let mut crc = seed & 0xffff;
    if cursor < end {
        loop {
            let byte = c.lbu(cursor as u32);
            let hi = sx((crc as u32) >> 8);
            cursor = sx((cursor as u32).wrapping_add(1));
            let cont = cursor < end;
            let idx = ((byte ^ crc) & 0xff) as u32;
            let entry = c.lhu(CRC_TABLE.wrapping_add(idx.wrapping_shl(1)));
            crc = entry ^ hi;
            if !cont {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, CRC_LOOP_HEAD);
            }
        }
    }
    crc & 0xffff
}

fn a_ea_crc16(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let buf = arg64(c, 0);
    let size = arg(c, 1);
    let seed = arg64(c, 2);
    let v = ea_crc16(c, buf, size, seed);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- Serialize_WriteVec3 / WriteVec4 / WriteMatrix (0x002d2248 / 22a8 / 2308). ----------------

fn serialize_write_floats(
    c: &mut Cpu,
    stream: u32,
    vec: u32,
    count: u32,
    ret: u64,
    head: u32,
) -> R<u64> {
    let mut ptr = vec;
    c.f[12] = c.lw(ptr) as u32;
    let mut remaining = count as i32;
    loop {
        let _ = gcall(c, SERIALIZE_WRITE_U32, [stream])?;
        ptr = ptr.wrapping_add(4);
        remaining = remaining.wrapping_sub(1);
        if remaining >= 0 {
            c.f[12] = c.lw(ptr) as u32;
            if event_due(c) {
                deliver_event_here(c, head);
            }
        } else {
            return Ok(ret);
        }
    }
}

/// `int Serialize_WriteVec3(void* stream, float* v)` (0x2d2248): write the 3 words of `v`.
pub fn serialize_write_vec3(c: &mut Cpu, stream: u32, vec: u32) -> R<u64> {
    serialize_write_floats(c, stream, vec, 2, 0xc, 0x002d_2270)
}

fn a_serialize_write_vec3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let vec = arg(c, 1);
    if let Ok(v) = serialize_write_vec3(c, stream, vec) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int Serialize_WriteVec4(void* stream, float* v)` (0x2d22a8): write the 4 words of `v`.
pub fn serialize_write_vec4(c: &mut Cpu, stream: u32, vec: u32) -> R<u64> {
    serialize_write_floats(c, stream, vec, 3, 0x10, 0x002d_22d0)
}

fn a_serialize_write_vec4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let vec = arg(c, 1);
    if let Ok(v) = serialize_write_vec4(c, stream, vec) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int Serialize_WriteMatrix(void* stream, float* m)` (0x2d2308): write the 16 words of `m`.
pub fn serialize_write_matrix(c: &mut Cpu, stream: u32, vec: u32) -> R<u64> {
    serialize_write_floats(c, stream, vec, 0xf, 0x40, 0x002d_2330)
}

fn a_serialize_write_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let vec = arg(c, 1);
    if let Ok(v) = serialize_write_matrix(c, stream, vec) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Serialize_WriteQuat (0x002d2368). --------------------------------------------------------

/// `int Serialize_WriteQuat(void* stream, float* q)` (0x2d2368): write the four words of `q`
/// in the order `q[3]`, `q[0]`, `q[1]`, `q[2]`.
pub fn serialize_write_quat(c: &mut Cpu, stream: u32, quat: u32) -> R<u64> {
    for off in [0xcu32, 0, 4, 8] {
        c.f[12] = c.lw(quat.wrapping_add(off)) as u32;
        let _ = gcall(c, SERIALIZE_WRITE_U32, [stream])?;
    }
    Ok(0x10)
}

fn a_serialize_write_quat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let quat = arg(c, 1);
    if let Ok(v) = serialize_write_quat(c, stream, quat) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Serialize_WriteString (0x002d23e8). ------------------------------------------------------

/// Resumable state of `Serialize_WriteString` at the event back-edge head `0x002d_2420`.
#[derive(Default, Clone, Copy)]
struct WStrState {
    stream: u32,
    base: u32,
    cursor: u32,
    index: u32,
    sum: u32,
    ch: u32,
    ra: u32,
}

/// `int Serialize_WriteString(void* stream, char* s)` (0x2d23e8): write the string bytes and
/// its terminator, returning the accumulated write count plus one. Resumes at
/// `0x002d_2420` from [`WStrState`] after an event unwind.
pub fn serialize_write_string(c: &mut Cpu) -> R<Option<u64>> {
    let ra;
    let stream;
    let base;
    let mut cursor;
    let mut index;
    let mut sum;
    match c.pc {
        WRITE_STRING_ENTRY => {
            ra = c.g[RA][0] as u32;
            stream = arg(c, 0);
            base = arg(c, 1);
            cursor = base;
            index = 0;
            sum = 0;
        }
        WRITE_STRING_HEAD => {
            let st = *c.state::<WStrState>();
            ra = st.ra;
            stream = st.stream;
            base = st.base;
            cursor = st.cursor;
            index = st.index;
            sum = st.sum;
            cursor = sx(cursor.wrapping_add(1)) as u32;
            index = sx(index.wrapping_add(1)) as u32;
            let ret = gcall(c, SERIALIZE_WRITE_U8, [stream, st.ch])?;
            sum = sx(sum.wrapping_add(ret)) as u32;
        }
        pc => {
            c.jump_out(pc, WRITE_STRING_ENTRY, WRITE_STRING_END);
            return Ok(None);
        }
    }
    loop {
        let len_full = gcall64(c, STRLEN, &[base])?;
        if (sx(index) as u64) < len_full {
            let ch = c.lb(cursor as u32) as u32;
            if event_due(c) {
                *c.state::<WStrState>() = WStrState {
                    stream,
                    base,
                    cursor,
                    index,
                    sum,
                    ch,
                    ra,
                };
                if back_edge_unwinds(c, WRITE_STRING_HEAD) {
                    return Err(Unwound);
                }
            }
            cursor = sx(cursor.wrapping_add(1)) as u32;
            index = sx(index.wrapping_add(1)) as u32;
            let ret = gcall(c, SERIALIZE_WRITE_U8, [stream, ch])?;
            sum = sx(sum.wrapping_add(ret)) as u32;
        } else {
            let _ = gcall(c, SERIALIZE_WRITE_U8, [stream, 0])?;
            return Ok(Some(sx(sum.wrapping_add(1))));
        }
    }
}

fn a_serialize_write_string(c: &mut Cpu) {
    let ra = if c.pc == WRITE_STRING_HEAD {
        c.state::<WStrState>().ra
    } else {
        c.g[RA][0] as u32
    };
    if let Ok(Some(v)) = serialize_write_string(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra as u64;
        c.pc = ra;
    }
}

// --- Serialize_WriteDataBlock (0x002d2478). ---------------------------------------------------

/// `int Serialize_WriteDataBlock(void* stream, tCommDataBlock** pp)` (0x2d2478): write the
/// block's `Size` word then its `Size` data bytes, returning the total.
pub fn serialize_write_data_block(c: &mut Cpu, stream: u32, pp: u32) -> R<u64> {
    let block = c.lw(pp) as u32;
    let size = c.lw(block.wrapping_add(COMM_BLOCK_SIZE)) as u32;
    let first = gcall64(c, SERIALIZE_WRITE_U32_2, &[stream, size])?;
    let mut total = first;
    let block_now = c.lw(pp) as u32;
    if c.lw(block_now.wrapping_add(COMM_BLOCK_SIZE)) == 0 {
        return Ok(total);
    }
    let mut cursor = 0u32;
    let mut data = c.lw(block_now.wrapping_add(COMM_BLOCK_DATA)) as u32;
    loop {
        let addr = data.wrapping_add(cursor);
        let byte = c.lb(addr) as u32;
        cursor = sx(cursor.wrapping_add(1)) as u32;
        let ret = gcall(c, SERIALIZE_WRITE_U8, [stream, byte])?;
        let block_iter = c.lw(pp) as u32;
        total = sx((total as u32).wrapping_add(ret));
        let size_now = c.lw(block_iter.wrapping_add(COMM_BLOCK_SIZE));
        let more = (sx(cursor) as u64) < size_now;
        if more {
            data = c.lw(block_iter.wrapping_add(COMM_BLOCK_DATA)) as u32;
            if event_due(c) {
                deliver_event_here(c, WRITE_DATA_BLOCK_HEAD);
            }
        } else {
            return Ok(total);
        }
    }
}

fn a_serialize_write_data_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let pp = arg(c, 1);
    if let Ok(v) = serialize_write_data_block(c, stream, pp) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Serialize_ReadVec4 (0x002d2628) and Serialize_ReadMatrix (0x002d2690). -------------------

fn serialize_read_words(c: &mut Cpu, stream: u32, out: u32, count: u32, head: u32) -> R<u64> {
    let mut cursor = out;
    let mut sum = 0u32;
    for i in 0..count {
        let v = gcall(c, SERIALIZE_READ_U32, [stream, cursor])?;
        cursor = sx(cursor.wrapping_add(4)) as u32;
        sum = sx(sum.wrapping_add(v)) as u32;
        if i + 1 < count && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    Ok(sx(sum))
}

/// `int Serialize_ReadVec4(void* stream, float* v)` (0x2d2628): read 4 words into `v`.
pub fn serialize_read_vec4(c: &mut Cpu, stream: u32, out: u32) -> R<u64> {
    serialize_read_words(c, stream, out, 4, READ_VEC4_HEAD)
}

fn a_serialize_read_vec4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let out = arg(c, 1);
    if let Ok(v) = serialize_read_vec4(c, stream, out) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int Serialize_ReadMatrix(void* stream, float* m)` (0x2d2690): read 16 words into `m`.
pub fn serialize_read_matrix(c: &mut Cpu, stream: u32, out: u32) -> R<u64> {
    serialize_read_words(c, stream, out, 16, READ_MATRIX_HEAD)
}

fn a_serialize_read_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let out = arg(c, 1);
    if let Ok(v) = serialize_read_matrix(c, stream, out) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Serialize_ReadDataBlock (0x002d2868). ----------------------------------------------------

/// `int Serialize_ReadDataBlock(void* stream, tCommDataBlock** out)` (0x2d2868): allocate a
/// data block and its byte buffer, store the block to `*out`, read the `Size` word and the
/// `Size` bytes, returning the total. Reloads `*out` and the block fields at the old points.
pub fn serialize_read_data_block(c: &mut Cpu, stream: u32, out: u32) -> R<u64> {
    let block = gcall64(
        c,
        EA_MEM_ALLOC_NAMED,
        &[8, COMM_DATA_BLOCK_NAME, COMM_ALLOC_FLAGS, 0],
    )? as u32;
    c.sw(block.wrapping_add(COMM_BLOCK_SIZE), 0);
    c.sw(block.wrapping_add(COMM_BLOCK_DATA), 0);
    c.sw(out, block as u64);
    let size_ret = gcall64(c, SERIALIZE_READ_U32_2, &[stream, block])?;
    let block_after = c.lw(out) as u32;
    let size = c.lw(block_after.wrapping_add(COMM_BLOCK_SIZE)) as u32;
    let data = gcall64(
        c,
        OPERATOR_NEW_NAMED,
        &[size, COMM_DATA_NAME, COMM_ALLOC_FLAGS, 0],
    )?;
    c.sw(block_after.wrapping_add(COMM_BLOCK_DATA), data);
    let mut total = size_ret;
    let current = c.lw(out) as u32;
    if c.lw(current.wrapping_add(COMM_BLOCK_SIZE)) == 0 {
        return Ok(total);
    }
    let mut i = 0u32;
    let mut data_ptr = c.lw(current.wrapping_add(COMM_BLOCK_DATA)) as u32;
    loop {
        let addr = data_ptr.wrapping_add(i);
        let ret = gcall(c, SERIALIZE_READ_U8, [stream, addr])?;
        i = sx(i.wrapping_add(1)) as u32;
        let current_now = c.lw(out) as u32;
        total = sx((total as u32).wrapping_add(ret));
        let size_now = c.lw(current_now.wrapping_add(COMM_BLOCK_SIZE));
        let more = (sx(i) as u64) < size_now;
        if more {
            data_ptr = c.lw(current_now.wrapping_add(COMM_BLOCK_DATA)) as u32;
            if event_due(c) {
                deliver_event_here(c, READ_DATA_BLOCK_HEAD);
            }
        } else {
            return Ok(total);
        }
    }
}

fn a_serialize_read_data_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stream = arg(c, 0);
    let out = arg(c, 1);
    if let Ok(v) = serialize_read_data_block(c, stream, out) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EACoreGlobal_ctor (0x0031ff20). ----------------------------------------------------------

/// `EACoreGlobal* EACoreGlobal_ctor(EACoreGlobal* self)` (0x31ff20): zero the four words of
/// `self` and return its whole 64-bit pointer argument in `v0`.
pub fn eacore_global_ctor(c: &mut Cpu, this_ptr: u64) -> u64 {
    let p = this_ptr as u32;
    c.sw(p.wrapping_add(4), 0);
    c.sw(p.wrapping_add(8), 0);
    c.sw(p.wrapping_add(0xc), 0);
    c.sw(p, 0);
    this_ptr
}

fn a_eacore_global_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this_ptr = arg64(c, 0);
    let v = eacore_global_ctor(c, this_ptr);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- Serialize_ReadVec3 / Serialize_ReadQuat / Serialize_ReadString. ---------------------------

/// What `Serialize_ReadU32` does to the stream, as a value: the little-endian word at `*stream`
/// (all four bytes loaded first), then `*stream += 4`.
fn stream_next_u32(c: &mut Cpu, stream: u32) -> u32 {
    let buf = c.lw(stream) as u32;
    let b3 = c.lbu(buf.wrapping_add(3)) as u32;
    let b2 = c.lbu(buf.wrapping_add(2)) as u32;
    let b1 = c.lbu(buf.wrapping_add(1)) as u32;
    let b0 = c.lbu(buf) as u32;
    let next = (c.lw(stream) as u32).wrapping_add(4);
    c.sw(stream, next as u64);
    (b3 << 24) | (b2 << 16) | (b1 << 8) | b0
}

/// What `Serialize_ReadU8` does to the stream, as a value: the byte at `*stream`, then
/// `*stream += 1`.
fn stream_next_u8(c: &mut Cpu, stream: u32) -> u8 {
    let buf = c.lw(stream) as u32;
    let byte = c.lbu(buf) as u8;
    let next = (c.lw(stream) as u32).wrapping_add(1);
    c.sw(stream, next as u64);
    byte
}

/// `int Serialize_ReadVec3(void* stream, float* v)` (0x2d25a0): read 3 words and store them to
/// `v` (the first 8 bytes byte-exactly as the old `sdl`/`sdr`, then the third word); returns the
/// sum of the three reads' results (12).
pub fn serialize_read_vec3(c: &mut Cpu, stream: u32, out: u32) -> u64 {
    let mut words = [0u32; 3];
    for i in 0..3 {
        words[i] = stream_next_u32(c, stream);
        if i < 2 && event_due(c) {
            deliver_event_here(c, READ_VEC3_HEAD);
        }
    }
    let low = u64::from(words[0]) | (u64::from(words[1]) << 32);
    for k in 0..8u32 {
        c.sb(out.wrapping_add(k), low >> (8 * k));
    }
    c.sw(out.wrapping_add(8), u64::from(words[2]));
    12
}

fn a_serialize_read_vec3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = serialize_read_vec3(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// `int Serialize_ReadQuat(void* stream, float* q)` (0x2d26f8): read 4 words `w0..w3` and store
/// the quad `[w1, w2, w3, w0]` to `q` (a 128-bit store, address rounded down to 16); returns the
/// sum of the four reads' results (16).
pub fn serialize_read_quat(c: &mut Cpu, stream: u32, out: u32) -> u64 {
    let w: [u32; 4] = std::array::from_fn(|_| stream_next_u32(c, stream));
    let quad = u128::from(w[1])
        | (u128::from(w[2]) << 32)
        | (u128::from(w[3]) << 64)
        | (u128::from(w[0]) << 96);
    c.bus.write128(out, quad);
    16
}

fn a_serialize_read_quat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = serialize_read_quat(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// `int Serialize_ReadString(void* stream, char** out)` (0x2d27b0): read bytes from the stream
/// into the global buffer `0x4d49b8` up to and including a NUL or 1000 bytes (a 1000-byte read
/// gets a NUL at offset 999), allocate a named copy (`operator new`), store its pointer at
/// `*out` and `strcpy` the buffer into it; returns the byte count (including the NUL).
pub fn serialize_read_string(c: &mut Cpu, stream: u32, out: u32) -> R<u64> {
    let mut count = 0u32;
    loop {
        let byte = stream_next_u8(c, stream);
        count += 1;
        c.sb(READ_STRING_BUF.wrapping_add(count - 1), u64::from(byte));
        if byte == 0 || count >= READ_STRING_MAX {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, READ_STRING_HEAD);
        }
    }
    if count == READ_STRING_MAX {
        c.sb(READ_STRING_BUF.wrapping_add(READ_STRING_MAX - 1), 0);
    }
    let copy = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            u64::from(count),
            u64::from(READ_STRING_ALLOC_NAME),
            u64::from(READ_STRING_ALLOC_FLAGS),
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(out, copy);
    call_full(
        c,
        STRCPY,
        [copy, u64::from(READ_STRING_BUF), 0, 0, 0, 0, 0, 0],
    )?;
    Ok(u64::from(count))
}

fn a_serialize_read_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = serialize_read_string(c, arg(c, 0), arg(c, 1)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EA_DebugMessage (0x003e6070) and EA_FatalError (0x003e60e8). ------------------------------

/// Run `f` with a scratch buffer of at least `MESSAGE_BUF` bytes below `sp`, holding `message`
/// and a NUL (typed code fills it; the callees only read it). The old frame stays lowered when a
/// callee unwinds.
fn with_message<T>(c: &mut Cpu, message: &[u8], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let size = (message.len() as u32 + 1).max(MESSAGE_BUF).wrapping_add(15) & !15;
    let base = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    for (k, &b) in message.iter().enumerate() {
        c.sb(base.wrapping_add(k as u32), u64::from(b));
    }
    c.sb(base.wrapping_add(message.len() as u32), 0);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// The formatted message of a varargs call: empty for a null (whole 64-bit) `fmt`, else `fmt`
/// formatted with the saved argument slots `regs` (`a1..a3`, `t0..t3`) and then the caller's
/// stack words from `sp`.
fn abort_message(c: &mut Cpu, fmt_full: u64, regs: &[u64; 7], sp: u32) -> Vec<u8> {
    if fmt_full == 0 {
        Vec::new()
    } else {
        sprintf_slots(c, fmt_full as u32, regs, sp)
    }
}

/// `void EA_DebugMessage(const char* fmt, ...)` (0x3e6070): format the message and hand it to the
/// abort-message hook (`*0x450dd8`) as `hook("%s"-format, message)`.
pub fn ea_debug_message(c: &mut Cpu, fmt_full: u64, regs: &[u64; 7], sp: u32) -> R<()> {
    let message = abort_message(c, fmt_full, regs, sp);
    with_message(c, &message, |c, buf| {
        let hook = c.lw(ABORT_HOOK) as u32;
        // The hook is a registered function pointer: the lent buffer is an ABI view.
        gcall(c, hook, [ABORT_HOOK_FMT, buf])?;
        Ok(())
    })
}

fn varargs_slots(c: &Cpu) -> [u64; 7] {
    [A1, A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0])
}

fn a_ea_debug_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = varargs_slots(c);
    let sp = c.g[SP][0] as u32;
    if ea_debug_message(c, arg64(c, 0), &regs, sp).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void EA_FatalError(const char* fmt, ...)` (0x3e60e8): format the message, print
/// `"ERROR %s"` and, when an abort file name is set, `"FILE %s LINE %d"` through `Debug_Printf`
/// (channel 2), then `EA_Abort`.
pub fn ea_fatal_error(c: &mut Cpu, fmt_full: u64, regs: &[u64; 7], sp: u32) -> R<()> {
    let message = abort_message(c, fmt_full, regs, sp);
    with_message(c, &message, |c, buf| {
        gcall(c, DEBUG_PRINTF, [FATAL_CHANNEL, FATAL_ERROR_FMT, buf])?;
        let file = c.lw(ABORT_FILE_NAME) as u32;
        if file != 0 {
            let line = c.lw(ABORT_LINE_NUM) as u32;
            gcall(c, DEBUG_PRINTF, [FATAL_CHANNEL, FATAL_FILE_FMT, file, line])?;
        }
        gcall(c, EA_ABORT, [0u32; 0])?;
        Ok(())
    })
}

fn a_ea_fatal_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = varargs_slots(c);
    let sp = c.g[SP][0] as u32;
    if ea_fatal_error(c, arg64(c, 0), &regs, sp).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_7d20, a_ea_mem_alloc_default, "EA_MemAllocDefault"),
    (0x0031_7d48, a_ea_mem_alloc_tagged, "EA_MemAllocTagged"),
    (0x0031_7ee0, a_ea_mem_sync_lock, "EA_MemSyncLock"),
    (
        0x0031_7f18,
        a_ea_mem_report_stats_wrapper,
        "EA_MemReportStats_Wrapper",
    ),
    (0x003b_4818, a_eac_get_unpacked_size, "EAC_GetUnpackedSize"),
    (0x003e_49b8, a_ea_run_fatal_handlers, "EA_RunFatalHandlers"),
    (0x003e_4a10, a_ea_abort, "EA_Abort"),
    (
        0x003e_4a30,
        a_ea_add_shutdown_handler,
        "EA_AddShutdownHandler",
    ),
    (0x003e_6070, a_ea_debug_message, "EA_DebugMessage"),
    (0x003e_60e8, a_ea_fatal_error, "EA_FatalError"),
    (0x003e_6188, a_ea_mem_move, "EA_MemMove"),
    (0x003e_6240, a_ea_is_valid_pointer, "EA_IsValidPointer"),
    (0x003e_62b0, a_ea_assert_not_busy, "EA_AssertNotBusy"),
    (0x003e_62d0, a_ea_crc16, "EA_Crc16"),
    (0x002d_2248, a_serialize_write_vec3, "Serialize_WriteVec3"),
    (0x002d_22a8, a_serialize_write_vec4, "Serialize_WriteVec4"),
    (
        0x002d_2308,
        a_serialize_write_matrix,
        "Serialize_WriteMatrix",
    ),
    (0x002d_2368, a_serialize_write_quat, "Serialize_WriteQuat"),
    (
        0x002d_23e8,
        a_serialize_write_string,
        "Serialize_WriteString",
    ),
    (
        0x002d_2478,
        a_serialize_write_data_block,
        "Serialize_WriteDataBlock",
    ),
    (0x002d_25a0, a_serialize_read_vec3, "Serialize_ReadVec3"),
    (0x002d_26f8, a_serialize_read_quat, "Serialize_ReadQuat"),
    (0x002d_27b0, a_serialize_read_string, "Serialize_ReadString"),
    (0x002d_2628, a_serialize_read_vec4, "Serialize_ReadVec4"),
    (0x002d_2690, a_serialize_read_matrix, "Serialize_ReadMatrix"),
    (
        0x002d_2868,
        a_serialize_read_data_block,
        "Serialize_ReadDataBlock",
    ),
    (0x0031_ff20, a_eacore_global_ctor, "EACoreGlobal_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_21`).
    const GATE: u32 = DATA + 0x4a50;
    const MAGIC: u32 = 0x5e32_0036;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const RESULT_PC: u32 = FIX + 8;
    const STREAM: u32 = FIX + 0x100;
    const BUF: u32 = FIX + 0x200;
    const OUT: u32 = FIX + 0x600;
    const VEC: u32 = FIX + 0x800;
    const HDR: u32 = FIX + 0xa00;
    const STR: u32 = FIX + 0xb00;
    const PP: u32 = FIX + 0xe00;
    const BLOCK: u32 = FIX + 0xe10;
    const DATA_BYTES: u32 = FIX + 0xf00;
    const ALLOC_BLOCK: u32 = FIX + 0x2000;
    const ALLOC_DATA: u32 = FIX + 0x3000;
    const HANDLER_BASE: u32 = FIX + 0x4000;
    const MOVE_BASE: u32 = FIX + 0x5000;
    const HALT_PC: u32 = 0xdead_0000;
    /// Test mode word (`MODE_*`) and the `Debug_Printf` message journal.
    const MODE: u32 = FIX + 0x40;
    const JOURNAL: u32 = FIX + 0x7000;
    const FMT: u32 = FIX + 0x1000;
    const ARG_STR: u32 = FIX + 0x1400;
    const LONG: u32 = FIX + 0x10000;
    /// 1: fold the real `Serialize_ReadU32`/`ReadU8` (the typed readers call neither). 2: fold the
    /// real `vsprintf` and journal the messages `Debug_Printf` (and the abort hook) get.
    const MODE_READERS: u32 = 1;
    const MODE_MESSAGES: u32 = 2;

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_mem_alloc_named(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc_named),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let size = c.g[A0][0] as u32;
        let name = c.g[A1][0] as u32;
        let ret = if size == 8 && name == COMM_DATA_BLOCK_NAME {
            ALLOC_BLOCK as u64
        } else {
            0x1234_5678_9abc_def1
        };
        c.g[V0][0] = ret;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new_named(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_operator_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        c.g[V0][0] = ALLOC_DATA as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_report_stats(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_report_stats),
                ssx3_ee::s10::f_00319cc8__generated,
            );
        }
        c.g[V0][0] = 0x2222_3333_4444_5555;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mutex_lock(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mutex_lock),
                ssx3_ee::s14::f_003e5700__generated,
            );
        }
        c.g[V0][0] = 0x1111_2222_3333_4444;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mutex_unlock(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mutex_unlock),
                ssx3_ee::s14::f_003e5760__generated,
            );
        }
        c.g[V0][0] = 0x5555_6666_7777_8888;
        c.pc = c.g[RA][0] as u32;
    }

    fn mode(c: &mut Cpu, want: u32) -> bool {
        gated(c) && c.bus.read32(MODE) == want
    }

    fn fake_read_u32(c: &mut Cpu) {
        if mode(c, MODE_READERS) {
            return fakes::fold(c, ssx3_ee::s09::f_002d2510__generated);
        }
        fall_back(
            c,
            prev_cell(fake_read_u32),
            ssx3_ee::s09::f_002d2510__generated,
        );
    }

    fn fake_read_u8(c: &mut Cpu) {
        if mode(c, MODE_READERS) {
            return fakes::fold(c, ssx3_ee::s09::f_002d2790__generated);
        }
        fall_back(
            c,
            prev_cell(fake_read_u8),
            ssx3_ee::s09::f_002d2790__generated,
        );
    }

    fn fake_vsprintf(c: &mut Cpu) {
        if mode(c, MODE_MESSAGES) {
            return fakes::fold(c, ssx3_ee::s15::f_004186c8__generated);
        }
        fall_back(
            c,
            prev_cell(fake_vsprintf),
            ssx3_ee::s15::f_004186c8__generated,
        );
    }

    /// `Debug_Printf(2, fmt, message, ..)` and the abort hook `(fmt, message)`: journal the
    /// message text (the buffer both sides lend), answer and return.
    fn fake_debug_printf(c: &mut Cpu) {
        if !mode(c, MODE_MESSAGES) {
            return fall_back(
                c,
                prev_cell(fake_debug_printf),
                ssx3_ee::s14::f_003e5d30__generated,
            );
        }
        let text = if c.g[A0][0] == 2 {
            c.g[A2][0]
        } else {
            c.g[A1][0]
        } as u32;
        let n = c.bus.read32(JOURNAL);
        c.bus.write32(JOURNAL, n + 1);
        let dst = JOURNAL + 0x10 + n * 0x240;
        let mut k = 0u32;
        while k < 0x23f {
            let b = c.bus.read8(text.wrapping_add(k));
            c.bus.write8(dst + k, b);
            if b == 0 {
                break;
            }
            k += 1;
        }
        c.bus.write8(dst + k, 0);
        c.g[V0][0] = 0x7777_0000 + u64::from(n);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D2510),
                fake_read_u32,
                prev_cell(fake_read_u32),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D2790),
                fake_read_u8,
                prev_cell(fake_read_u8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004186C8),
                fake_vsprintf,
                prev_cell(fake_vsprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5D30),
                fake_debug_printf,
                prev_cell(fake_debug_printf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc_named,
                prev_cell(fake_mem_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319CC8),
                fake_report_stats,
                prev_cell(fake_report_stats),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
            );
        });
    }

    fn rec_fatal(c: &mut Cpu, _: u32, _: &str) {
        c.pc = HALT_PC;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    pair!(
        old_mem_alloc_default,
        new_mem_alloc_default,
        ssx3_ee::s10::f_00317d20__generated,
        a_ea_mem_alloc_default
    );
    pair!(
        old_mem_alloc_tagged,
        new_mem_alloc_tagged,
        ssx3_ee::s10::f_00317d48__generated,
        a_ea_mem_alloc_tagged
    );
    pair!(
        old_mem_sync_lock,
        new_mem_sync_lock,
        ssx3_ee::s10::f_00317ee0__generated,
        a_ea_mem_sync_lock
    );
    pair!(
        old_mem_report_stats,
        new_mem_report_stats,
        ssx3_ee::s10::f_00317f18__generated,
        a_ea_mem_report_stats_wrapper
    );
    pair!(
        old_eac_get_unpacked_size,
        new_eac_get_unpacked_size,
        ssx3_ee::s13::f_003b4818__generated,
        a_eac_get_unpacked_size
    );
    pair!(
        old_run_fatal_handlers,
        new_run_fatal_handlers,
        ssx3_ee::s14::f_003e49b8__generated,
        a_ea_run_fatal_handlers
    );
    pair!(
        old_abort,
        new_abort,
        ssx3_ee::s14::f_003e4a10__generated,
        a_ea_abort
    );
    pair!(
        old_add_shutdown_handler,
        new_add_shutdown_handler,
        ssx3_ee::s14::f_003e4a30__generated,
        a_ea_add_shutdown_handler
    );
    pair!(
        old_mem_move,
        new_mem_move,
        ssx3_ee::s14::f_003e6188__generated,
        a_ea_mem_move
    );
    pair!(
        old_is_valid_pointer,
        new_is_valid_pointer,
        ssx3_ee::s14::f_003e6240__generated,
        a_ea_is_valid_pointer
    );
    pair!(
        old_assert_not_busy,
        new_assert_not_busy,
        ssx3_ee::s14::f_003e62b0__generated,
        a_ea_assert_not_busy
    );
    pair!(
        old_crc16,
        new_crc16,
        ssx3_ee::s14::f_003e62d0__generated,
        a_ea_crc16
    );
    pair!(
        old_write_vec3,
        new_write_vec3,
        ssx3_ee::s09::f_002d2248__generated,
        a_serialize_write_vec3
    );
    pair!(
        old_write_vec4,
        new_write_vec4,
        ssx3_ee::s09::f_002d22a8__generated,
        a_serialize_write_vec4
    );
    pair!(
        old_write_matrix,
        new_write_matrix,
        ssx3_ee::s09::f_002d2308__generated,
        a_serialize_write_matrix
    );
    pair!(
        old_write_quat,
        new_write_quat,
        ssx3_ee::s09::f_002d2368__generated,
        a_serialize_write_quat
    );
    pair!(
        old_write_string,
        new_write_string,
        ssx3_ee::s09::f_002d23e8__generated,
        a_serialize_write_string
    );
    pair!(
        old_write_data_block,
        new_write_data_block,
        ssx3_ee::s09::f_002d2478__generated,
        a_serialize_write_data_block
    );
    pair!(
        old_read_vec4,
        new_read_vec4,
        ssx3_ee::s09::f_002d2628__generated,
        a_serialize_read_vec4
    );
    pair!(
        old_read_matrix,
        new_read_matrix,
        ssx3_ee::s09::f_002d2690__generated,
        a_serialize_read_matrix
    );
    pair!(
        old_read_data_block,
        new_read_data_block,
        ssx3_ee::s09::f_002d2868__generated,
        a_serialize_read_data_block
    );
    pair!(
        old_read_vec3,
        new_read_vec3,
        ssx3_ee::s09::f_002d25a0__generated,
        a_serialize_read_vec3
    );
    pair!(
        old_read_quat,
        new_read_quat,
        ssx3_ee::s09::f_002d26f8__generated,
        a_serialize_read_quat
    );
    pair!(
        old_read_string,
        new_read_string,
        ssx3_ee::s09::f_002d27b0__generated,
        a_serialize_read_string
    );
    pair!(
        old_debug_message,
        new_debug_message,
        ssx3_ee::s14::f_003e6070__generated,
        a_ea_debug_message
    );
    pair!(
        old_fatal_error,
        new_fatal_error,
        ssx3_ee::s14::f_003e60e8__generated,
        a_ea_fatal_error
    );
    pair!(
        old_eacore_global_ctor,
        new_eacore_global_ctor,
        ssx3_ee::s10::f_0031ff20__generated,
        a_eacore_global_ctor
    );

    // --- EA_MemAllocDefault / EA_MemAllocTagged. ----------------------------------------------
    // Branches: straight-line wrapper; tag words varied including a negative sign-extended tag,
    // varied sizes and noncanonical argument registers; the gated allocator returns a whole
    // 64-bit pointer marker with a nonzero high word. Not reached: unwinding callee (the fake
    // returns).

    #[test]
    fn ea_mem_alloc_default_boundary() {
        arm();
        fakes::boundary(
            old_mem_alloc_default,
            new_mem_alloc_default,
            32,
            &|c, seed| {
                prepare(c, seed, 0x0031_7d20);
                let tags = [0x0000_0001u32, 0x0000_0401, 0x0100_0001, 0x8000_0001];
                c.bus.write32(GAME_GP + 0xd94, tags[(seed % 4) as usize]);
                let sizes = [
                    0x10u64, 0x11, 0x40, 0x100, 0x1000, 0x8000, 0x20000, 0x100000,
                ];
                let hi = if seed % 3 == 0 {
                    0x0010_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | sizes[(seed % 8) as usize];
                c.g[A1][0] = 0xdead_beef_0000_0001;
                c.g[A2][0] = 0xfeed_face_0000_0002;
                c.g[A3][0] = 0x1234_5678_0000_0003;
            },
        );
    }

    #[test]
    fn ea_mem_alloc_tagged_boundary() {
        arm();
        fakes::boundary(
            old_mem_alloc_tagged,
            new_mem_alloc_tagged,
            32,
            &|c, seed| {
                prepare(c, seed, 0x0031_7d48);
                let tags = [0x0000_0001u32, 0x0000_0401, 0x0100_0001, 0xffff_ffff];
                c.bus
                    .write32(GAME_GP + 0xd94, tags[((seed / 2) % 4) as usize]);
                let size = 0x20u64 + (seed as u64) * 0x100;
                c.g[A0][0] = size;
                c.g[A1][0] = 0xabcd_ef01_0000_0010;
                c.g[A2][0] = 0x55aa_55aa_0000_0020;
                c.g[A3][0] = 0x0000_0000_0000_0030;
            },
        );
    }

    // --- EA_MemSyncLock. -----------------------------------------------------------------------
    // Branches: straight-line lock then unlock of the global mutex; both gated fakes answer
    // whole 64-bit markers, so the returned unlock value proves the full v0 lane is kept.

    #[test]
    fn ea_mem_sync_lock_boundary() {
        arm();
        fakes::boundary(old_mem_sync_lock, new_mem_sync_lock, 16, &|c, seed| {
            prepare(c, seed, 0x0031_7ee0);
        });
    }

    // --- EA_MemReportStats_Wrapper. ------------------------------------------------------------
    // Branches: straight-line no-argument call into the locked reporter; the gated fake's
    // full 64-bit answer is returned. Not reached: callee unwind.

    #[test]
    fn ea_mem_report_stats_wrapper_boundary() {
        arm();
        fakes::boundary(
            old_mem_report_stats,
            new_mem_report_stats,
            24,
            &|c, seed| {
                prepare(c, seed, 0x0031_7f18);
            },
        );
    }

    // --- EAC_GetUnpackedSize. ------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: header byte 1 tagged (0xFB) and untagged (0, 0xFA, 0xFC);
    // every tag byte 0..255 in both groups, covering every short-form tag, every long-form tag,
    // 0xC0 and all default leaves, plus the low-bit-mask odd neighbours; data bytes force both
    // the 24-bit positive and 32-bit sign-extended results; pointer high words ignored.

    #[test]
    fn eac_get_unpacked_size_boundary() {
        fakes::boundary_mapped(
            old_eac_get_unpacked_size,
            new_eac_get_unpacked_size,
            512,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003b_4818);
                let tag = (seed & 0xff) as u8;
                let b1 = if seed < 256 {
                    0xfb
                } else {
                    [0x00u8, 0xfa, 0xfc][((seed / 256) % 3) as usize]
                };
                c.bus.write8(HDR, tag);
                c.bus.write8(HDR + 1, b1);
                for i in 2..6u32 {
                    c.bus.write8(HDR + i, r.next_u32() as u8);
                }
                let b0 = match seed % 9 {
                    0 => 0xff,
                    1 => 0x80,
                    2 => 0x00,
                    _ => r.next_u32() as u8,
                };
                c.bus.write8(HDR + 2, b0);
                c.g[A0][0] = HDR as u64
                    | if seed % 3 == 0 {
                        0xffff_ffff_0000_0000
                    } else {
                        0
                    };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- EA_RunFatalHandlers. ------------------------------------------------------------------
    // Branches: no handler, one handler, two handlers, handler at slot 0 (last call's v0 is
    // returned), handlers at varying slots (synthetic targets inside FIX, logged by the miss
    // fake); every slot cleared. Not reached: event back edge (no cycles due at 60 Hz).

    #[test]
    fn ea_run_fatal_handlers_boundary() {
        fakes::boundary(
            old_run_fatal_handlers,
            new_run_fatal_handlers,
            64,
            &|c, seed| {
                prepare(c, seed, 0x003e_49b8);
                for i in 0..64u32 {
                    c.bus.write32(FATAL_HANDLER_TABLE + 4 * i, 0);
                }
                let mode = seed % 4;
                let a = HANDLER_BASE + (seed / 4 % 16) * 0x10;
                let b = HANDLER_BASE + 0x200 + (seed / 4 % 16) * 0x10;
                if mode == 1 {
                    c.bus.write32(FATAL_HANDLER_TABLE + 4 * (seed / 4 % 64), a);
                } else if mode == 2 {
                    c.bus.write32(FATAL_HANDLER_TABLE + 4 * (seed / 4 % 64), a);
                    c.bus
                        .write32(FATAL_HANDLER_TABLE + 4 * ((seed / 4 + 32) % 64), b);
                } else if mode == 3 {
                    c.bus.write32(FATAL_HANDLER_TABLE, a);
                }
            },
        );
    }

    // --- EA_Abort. -----------------------------------------------------------------------------
    // Branches: fatal-handler call, then the `break 0xffff` trap; the trap hook records a halt
    // pc without unwinding. Not reached: callee unwind.

    #[test]
    fn ea_abort_boundary() {
        fakes::boundary(old_abort, new_abort, 8, &|c, seed| {
            prepare(c, seed, 0x003e_4a10);
            c.hooks.fatal = rec_fatal;
            for i in 0..64u32 {
                c.bus.write32(FATAL_HANDLER_TABLE + 4 * i, 0);
            }
        });
    }

    // --- EA_AddShutdownHandler. ----------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: found at slot 0 and slot 63, direct empty slot 0,
    // first empty at slot 1 and slot 5, full table, high-bit handler matching a sign-extended
    // table word, and an absent high-bit handler in a full table. Not reached: event back edges.

    #[test]
    fn ea_add_shutdown_handler_boundary() {
        fakes::boundary_mapped(
            old_add_shutdown_handler,
            new_add_shutdown_handler,
            128,
            &|c, seed| {
                prepare(c, seed, 0x003e_4a30);
                let mode = seed % 8;
                let canonical = 0x0100_00a0u64 + (seed / 8 % 16) as u64;
                let high = 0xffff_ffff_8000_1234u64;
                let handler = if mode == 6 {
                    high
                } else if mode == 7 {
                    0xffff_ffff_8000_5678
                } else {
                    canonical
                };
                for i in 0..64u32 {
                    let used = 0x0200_0101u64 + i as u64;
                    let v = match mode {
                        0 => {
                            if i == 0 {
                                handler as u32
                            } else {
                                used as u32
                            }
                        }
                        1 => {
                            if i == 63 {
                                handler as u32
                            } else {
                                used as u32
                            }
                        }
                        2 => {
                            if i == 0 {
                                0
                            } else {
                                used as u32
                            }
                        }
                        3 => {
                            if i == 0 {
                                used as u32
                            } else if i == 1 {
                                0
                            } else {
                                used as u32
                            }
                        }
                        4 => {
                            if i < 5 {
                                used as u32
                            } else if i == 5 {
                                0
                            } else {
                                used as u32
                            }
                        }
                        6 => {
                            if i == (seed / 8 % 64) as u32 {
                                0x8000_1234
                            } else {
                                used as u32
                            }
                        }
                        _ => used as u32,
                    };
                    c.bus.write32(SHUTDOWN_TABLE + 4 * i, v);
                }
                c.g[A0][0] = handler;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- EA_MemMove. ---------------------------------------------------------------------------
    // Branches: forward disjoint (`src > dst`), forward overlapping (`dst < src`), backward
    // overlapping copy, the zero-length backward empty guard (noncanonical addresses, returns
    // -1), and forward with a noncanonical high word on `src`. The real `EA_MemCopy` runs on
    // both sides for forward arms. Not reached: backward event back edge.

    #[test]
    fn ea_mem_move_boundary() {
        fakes::boundary(old_mem_move, new_mem_move, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x003e_6188);
            fill(c, &mut r, MOVE_BASE, 64);
            let n = (seed / 5) % 25;
            let (dst, src, len) = match seed % 5 {
                0 => (MOVE_BASE as u64, (MOVE_BASE + 0x20) as u64, n as u64),
                1 => (MOVE_BASE as u64, (MOVE_BASE + 8) as u64, n as u64),
                2 => (
                    (MOVE_BASE + 8) as u64,
                    MOVE_BASE as u64,
                    (1 + (seed / 5) % 24) as u64,
                ),
                3 => (0x1_0000_0000u64, 0x8000_0000u64, 0),
                _ => (
                    MOVE_BASE as u64,
                    0x0000_0001_0000_0000u64 | (MOVE_BASE + 0x40) as u64,
                    n as u64,
                ),
            };
            c.g[A0][0] = dst;
            c.g[A1][0] = src;
            c.g[A2][0] = len;
        });
    }

    // --- EA_IsValidPointer. --------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: every mapped range hit at both edges and misses just
    // outside, plus zero, all-ones, high-bit and random addresses; high register words ignored.

    #[test]
    fn ea_is_valid_pointer_boundary() {
        fakes::boundary_mapped(
            old_is_valid_pointer,
            new_is_valid_pointer,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003e_6240);
                let edges = [
                    0x000f_ffffu32,
                    0x0010_0000,
                    0x07ff_ffff,
                    0x0800_0000,
                    0x0fff_ffff,
                    0x1000_0000,
                    0x13ff_ffff,
                    0x1400_0000,
                    0x1400_0001,
                    0x200f_ffff,
                    0x2010_0000,
                    0x27ff_ffff,
                    0x2800_0000,
                    0x300f_ffff,
                    0x3010_0000,
                    0x37ff_ffff,
                    0x3800_0000,
                    0x6fff_ffff,
                    0x7000_0000,
                    0x7000_3fff,
                    0x7000_4000,
                    0x0000_0000,
                    0xffff_ffff,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x008e_ffff,
                    0x0090_0000,
                    0x07ef_ffff,
                ];
                let addr = if seed % 2 == 0 {
                    edges[(seed as usize / 2) % edges.len()]
                } else {
                    r.next_u32()
                };
                c.g[A0][0] = addr as u64
                    | if seed % 3 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- EA_AssertNotBusy. ---------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: busy flag clear (returns with v0=0x450000, pc=ra) and
    // set (takes the `break 6` trap; the fatal hook records a halt pc, v0 stays 0x450000).

    #[test]
    fn ea_assert_not_busy_boundary() {
        fakes::boundary_mapped(
            old_assert_not_busy,
            new_assert_not_busy,
            32,
            &|c, seed| {
                prepare(c, seed, 0x003e_62b0);
                c.hooks.fatal = rec_fatal;
                let busy = if seed % 4 == 0 { 1 + seed } else { 0 };
                c.bus.write32(BUSY_FLAG, busy);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- EA_Crc16. -----------------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: empty range (size 0 and negative size), byte loops of
    // 1..24 bytes, high-bit and noncanonical buffer words, varied seeds; table and buffer
    // filled from the fixture RNG. Not reached: byte-loop event back edge.

    #[test]
    fn ea_crc16_boundary() {
        fakes::boundary_mapped(
            old_crc16,
            new_crc16,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003e_62d0);
                fill(c, &mut r, CRC_TABLE, 128);
                fill(c, &mut r, BUF, 8);
                let len = seed % 25;
                let neg = seed / 25 % 2 == 1;
                c.g[A0][0] = BUF as u64
                    | if seed / 50 % 2 == 1 {
                        0xffff_0000_0000_0000
                    } else {
                        0
                    };
                c.g[A1][0] = if neg {
                    0xffff_ffff_ffff_fff8
                } else {
                    len as u64
                };
                c.g[A2][0] = seed as u64 * 0x1_2345;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Serialize_WriteVec3 / WriteVec4 / WriteMatrix. ----------------------------------------
    // Branches: fixed 3-, 4- and 16-word loops writing raw float bit patterns through `f12`
    // into the stream buffer; vector words include zeros, ones, edge floats and random bits.
    // Not reached: loop event back edges.

    fn vec_write_fixture(c: &mut Cpu, seed: u32, entry: u32, words: usize) {
        let mut r = prepare(c, seed, entry);
        c.bus.write32(STREAM, BUF);
        for i in 0..0x80u32 {
            c.bus.write32(BUF + 4 * i, r.next_u32());
        }
        for i in 0..words as u32 {
            let w = match (seed + i) % 5 {
                0 => 0,
                1 => 0x3f80_0000,
                2 => [0x7f80_0000, 0xff80_0000, 0x7fc0_0000, 0x0080_0000]
                    [(r.next_u32() % 4) as usize],
                3 => 0x4049_0fdb,
                _ => r.next_u32(),
            };
            c.bus.write32(VEC + 4 * i, w);
        }
        c.g[A0][0] = STREAM as u64
            | if seed % 3 == 0 {
                0xffff_0000_0000_0000
            } else {
                0
            };
        c.g[A1][0] = VEC as u64;
    }

    #[test]
    fn serialize_write_vec3_boundary() {
        fakes::boundary(old_write_vec3, new_write_vec3, 32, &|c, seed| {
            vec_write_fixture(c, seed, 0x002d_2248, 3);
        });
    }

    #[test]
    fn serialize_write_vec4_boundary() {
        fakes::boundary(old_write_vec4, new_write_vec4, 32, &|c, seed| {
            vec_write_fixture(c, seed, 0x002d_22a8, 4);
        });
    }

    #[test]
    fn serialize_write_matrix_boundary() {
        fakes::boundary(old_write_matrix, new_write_matrix, 32, &|c, seed| {
            vec_write_fixture(c, seed, 0x002d_2308, 16);
        });
    }

    // --- Serialize_WriteQuat. ------------------------------------------------------------------
    // Branches: straight-line four writes in order q[3], q[0], q[1], q[2] with distinct raw
    // float values. Not reached: callee unwind.

    #[test]
    fn serialize_write_quat_boundary() {
        fakes::boundary(old_write_quat, new_write_quat, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_2368);
            c.bus.write32(STREAM, BUF);
            for i in 0..0x40u32 {
                c.bus.write32(BUF + 4 * i, r.next_u32());
            }
            for i in 0..4u32 {
                c.bus.write32(
                    VEC + 4 * i,
                    0x3f80_0000 + i * 0x0101_0101 + r.next_u32() % 7,
                );
            }
            c.g[A0][0] = STREAM as u64;
            c.g[A1][0] = VEC as u64;
        });
    }

    // --- Serialize_WriteString. ----------------------------------------------------------------
    // Branches: empty, short and longer NUL-terminated strings (including bytes with the high
    // bit set so the signed `lb` argument sign-extends) through the real `strlen` and
    // `put_char`; terminator write and length+1 return. Not reached: the 0x2d2420 event
    // back-edge unwind/re-entry.

    #[test]
    fn serialize_write_string_boundary() {
        fakes::boundary(old_write_string, new_write_string, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_23e8);
            c.bus.write32(STREAM, BUF);
            for i in 0..0x100u32 {
                c.bus.write32(BUF + 4 * i, r.next_u32());
            }
            let len = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 7,
                3 => 31,
                4 => 32,
                _ => 40 + (r.next_u32() % 40) as usize,
            };
            for i in 0..len {
                let b = if (seed as usize + i) % 3 == 0 {
                    (r.next_u32() | 0x80) as u8
                } else {
                    (0x61 + (i % 26) as u8) as u8
                };
                c.bus.write8(STR + i as u32, b);
            }
            c.bus.write8(STR + len as u32, 0);
            c.g[A0][0] = STREAM as u64;
            c.g[A1][0] = STR as u64;
        });
    }

    // --- Serialize_WriteDataBlock. -------------------------------------------------------------
    // Branches: zero-size block (only the Size word written, returns 4), and blocks of 1..40
    // bytes (Size word then each byte, accumulating the total). Not reached: loop event back
    // edge.

    #[test]
    fn serialize_write_data_block_boundary() {
        fakes::boundary(
            old_write_data_block,
            new_write_data_block,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_2478);
                c.bus.write32(STREAM, BUF);
                for i in 0..0x80u32 {
                    c.bus.write32(BUF + 4 * i, r.next_u32());
                }
                let n = match seed % 4 {
                    0 => 0usize,
                    1 => 1 + (r.next_u32() % 7) as usize,
                    2 => 8 + (r.next_u32() % 8) as usize,
                    _ => 1 + (r.next_u32() % 31) as usize,
                };
                c.bus.write32(PP, BLOCK);
                c.bus.write32(BLOCK, n as u32);
                c.bus.write32(BLOCK + 4, DATA_BYTES);
                for i in 0..n {
                    c.bus.write8(DATA_BYTES + i as u32, (0x41 + i % 26) as u8);
                }
                c.g[A0][0] = STREAM as u64;
                c.g[A1][0] = PP as u64;
            },
        );
    }

    // --- Serialize_ReadVec4 / Serialize_ReadMatrix. --------------------------------------------
    // Branches: fixed 4- and 16-word read loops writing words from the stream into the out
    // buffer; returns the accumulated word sum (16 / 64). Not reached: loop event back edges.

    fn read_words_fixture(c: &mut Cpu, seed: u32, entry: u32, words: usize) {
        let mut r = prepare(c, seed, entry);
        c.bus.write32(STREAM, BUF);
        for i in 0..0x40u32 {
            c.bus.write32(
                BUF + 4 * i,
                0x1111_0000 + i * 0x0101_0101 + r.next_u32() % 7,
            );
        }
        for i in 0..words as u32 {
            c.bus.write32(OUT + 4 * i, 0x2222_0000 + i);
        }
        c.g[A0][0] = STREAM as u64;
        c.g[A1][0] = OUT as u64
            | if seed % 3 == 0 {
                0x0000_0001_0000_0000
            } else {
                0
            };
    }

    #[test]
    fn serialize_read_vec4_boundary() {
        fakes::boundary(old_read_vec4, new_read_vec4, 32, &|c, seed| {
            read_words_fixture(c, seed, 0x002d_2628, 4);
        });
    }

    #[test]
    fn serialize_read_matrix_boundary() {
        fakes::boundary(old_read_matrix, new_read_matrix, 32, &|c, seed| {
            read_words_fixture(c, seed, 0x002d_2690, 16);
        });
    }

    // --- Serialize_ReadDataBlock. --------------------------------------------------------------
    // Branches: Size = 0 (allocation and size word only, returns 4) and Size = 1..30 (Data
    // allocation, per-byte read loop, returns 4+Size). The gated allocator fakes return
    // fixture blocks; the real `Serialize_ReadU32_2`/`Serialize_ReadU8` fill them. Not reached:
    // loop event back edge.

    #[test]
    fn serialize_read_data_block_boundary() {
        arm();
        fakes::boundary(old_read_data_block, new_read_data_block, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_2868);
            c.bus.write32(STREAM, BUF);
            let n = match seed % 4 {
                0 => 0usize,
                1 => 1 + (r.next_u32() % 7) as usize,
                2 => 8 + (r.next_u32() % 8) as usize,
                _ => 1 + (r.next_u32() % 30) as usize,
            };
            c.bus.write32(BUF, n as u32);
            for i in 0..n {
                c.bus.write8(BUF + 4 + i as u32, (0x41 + i % 26) as u8);
            }
            c.bus.write32(OUT, 0xdead_beef);
            c.g[A0][0] = STREAM as u64;
            c.g[A1][0] = OUT as u64;
        });
    }

    // --- Serialize_ReadVec3 / Serialize_ReadQuat. ----------------------------------------------
    // The typed readers call no `Serialize_ReadU32`: the old side runs the real one folded
    // (`MODE_READERS`). Leaves (boundary_mapped). Branches: fixed 3- / 4-word reads; out pointers
    // 4-byte offset (the old `sdl`/`sdr` store is byte-exact) and, for the quad, off 16 (the
    // 128-bit store rounds down); varied stream words and the stream pointer's high lane. Not
    // reached: the Vec3 loop back edge (no cycles due at 60 Hz).

    fn read_stream_fixture(c: &mut Cpu, seed: u32, entry: u32, out: u32) {
        let mut r = prepare(c, seed, entry);
        arm();
        c.bus.write32(MODE, MODE_READERS);
        c.bus.write32(STREAM, BUF + 4 * (seed % 5));
        for i in 0..0x40u32 {
            c.bus.write32(BUF + 4 * i, r.next_u32());
        }
        for i in 0..8u32 {
            c.bus.write32(OUT + 4 * i, 0x2222_0000 + i);
        }
        c.g[A0][0] = if seed % 3 == 0 {
            0x0000_0001_0000_0000 | STREAM as u64
        } else {
            STREAM as u64
        };
        c.g[A1][0] = out as u64;
    }

    #[test]
    fn serialize_read_vec3_boundary() {
        fakes::boundary_mapped(
            old_read_vec3,
            new_read_vec3,
            48,
            &|c, seed| {
                read_stream_fixture(
                    c,
                    seed,
                    0x002d_25a0,
                    OUT + 4 * (seed % 2) + 0x10 * (seed % 3),
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn serialize_read_quat_boundary() {
        fakes::boundary_mapped(
            old_read_quat,
            new_read_quat,
            48,
            &|c, seed| {
                read_stream_fixture(
                    c,
                    seed,
                    0x002d_26f8,
                    OUT + 0x10 * (seed % 2) + 4 * (seed % 4),
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Serialize_ReadString. -----------------------------------------------------------------
    // Branches: short string, empty string (one NUL), 999 bytes then NUL, 1000 non-NUL bytes (the
    // cap: a NUL at offset 999), 1100 bytes (cut at 1000) and random lengths; the allocator fake
    // answers a fixture block and the real `strcpy` copies the global buffer. Not reached: the
    // loop back edge (no cycles due at 60 Hz).

    #[test]
    fn serialize_read_string_boundary() {
        arm();
        fakes::boundary(old_read_string, new_read_string, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_27b0);
            arm();
            c.bus.write32(MODE, MODE_READERS);
            let len = match seed % 6 {
                0 => 5,
                1 => 0,
                2 => 999,
                3 => 1000,
                4 => 1100,
                _ => 1 + (r.next_u32() % 400) as usize,
            };
            for i in 0..1200u32 {
                c.bus.write8(LONG + i, 1 + (r.next_u32() % 200) as u8);
            }
            if len < 1000 {
                c.bus.write8(LONG + len as u32, 0);
            }
            for i in 0..0x400u32 {
                c.bus.write8(READ_STRING_BUF + i, 0xee);
            }
            c.bus.write32(STREAM, LONG);
            c.bus.write32(OUT, 0xdead_beef);
            c.g[A0][0] = if seed % 4 == 1 {
                0x0000_0007_0000_0000 | STREAM as u64
            } else {
                STREAM as u64
            };
            c.g[A1][0] = OUT as u64;
        });
    }

    // --- EA_DebugMessage / EA_FatalError. ------------------------------------------------------
    // The old side runs the real `vsprintf` folded and the `Debug_Printf` fake journals the text
    // both sides lend (`MODE_MESSAGES`); the abort hook points at the same fake. Branches: null
    // format (empty message, also with a high lane set), plain text, ints/strings/hex, chars and a
    // double from a register slot, eight ints (the eighth from the caller's stack word), a long
    // message; for the fatal error also abort file name unset / set with a line. Not reached:
    // `%n`, a null `%s` pointer (the owned formatter halts where the old read garbage).

    /// The old `vsprintf`'s private statics (the float digit buffer and the `BufferedWrite` iov
    /// blocks): only it writes and reads them, the owned formatter does not use them.
    const PRINTF_STATICS: std::ops::Range<u32> = 0x0052_adf0..0x0052_afa0;

    fn message_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        // The folded `vsprintf` reads its tables and `.lit4` constants from the image.
        crate::difftest::elf_image(c);
        arm();
        c.bus.write32(MODE, MODE_MESSAGES);
        c.hooks.fatal = rec_fatal;
        c.bus.write32(JOURNAL, 0);
        c.bus.write32(ABORT_HOOK, 0x003e_5d30);
        for i in 0..64u32 {
            c.bus.write32(FATAL_HANDLER_TABLE + 4 * i, 0);
        }
        let put = |c: &mut Cpu, at: u32, text: &str| {
            for (k, b) in text.bytes().enumerate() {
                c.bus.write8(at + k as u32, b);
            }
            c.bus.write8(at + text.len() as u32, 0);
        };
        put(c, ARG_STR, "text-arg");
        put(c, ARG_STR + 0x40, "other");
        let long: String = (0..300).map(|i| (b'a' + (i % 26) as u8) as char).collect();
        put(c, ARG_STR + 0x100, &long);
        let sp = c.g[SP][0] as u32;
        c.bus.write64(sp, 99);
        let slot = |r: &mut Rng| r.next_u32() as u64;
        let (fmt, a): (Option<&str>, [u64; 7]) = match seed % 6 {
            0 => (None, [slot(&mut r), 0, 0, 0, 0, 0, 0]),
            1 => (Some("plain message"), [slot(&mut r), 0, 0, 0, 0, 0, 0]),
            2 => (
                Some("n=%d s=%s x=%x"),
                [
                    42 + seed as u64,
                    ARG_STR as u64,
                    0xbeef,
                    slot(&mut r),
                    0,
                    0,
                    0,
                ],
            ),
            3 => (
                Some("%c%c %5.1f|%-6d|%s"),
                [
                    b'A' as u64,
                    b'b' as u64,
                    (2.5f64 + seed as f64).to_bits(),
                    7,
                    (ARG_STR + 0x40) as u64,
                    0,
                    0,
                ],
            ),
            4 => (Some("%d %d %d %d %d %d %d %d"), [1, 2, 3, 4, 5, 6, 7]),
            _ => (
                Some("long: %s!"),
                [(ARG_STR + 0x100) as u64, 0, 0, 0, 0, 0, 0],
            ),
        };
        c.g[A0][0] = match fmt {
            None => 0,
            Some(text) => {
                put(c, FMT, text);
                if seed % 5 == 1 {
                    0x0000_0003_0000_0000 | FMT as u64
                } else {
                    FMT as u64
                }
            }
        };
        for (reg, v) in [A1, A2, A3, T0, T1, T2, T3].into_iter().zip(a) {
            c.g[reg][0] = v;
        }
        // The file name and line the fatal error prints (the debug message ignores them).
        if seed % 4 < 2 {
            c.bus.write32(ABORT_FILE_NAME, 0);
        } else {
            put(c, ARG_STR + 0x80, "game.c");
            c.bus.write32(ABORT_FILE_NAME, ARG_STR + 0x80);
        }
        c.bus.write32(ABORT_LINE_NUM, 100 + seed);
    }

    #[test]
    fn ea_debug_message_boundary() {
        arm();
        fakes::boundary_mapped(
            old_debug_message,
            new_debug_message,
            48,
            &|c, seed| {
                message_fixture(c, seed, 0x003e_6070);
            },
            |_, _| fakes::Map::Keep,
            &[PRINTF_STATICS],
        );
    }

    #[test]
    fn ea_fatal_error_boundary() {
        arm();
        fakes::boundary_mapped(
            old_fatal_error,
            new_fatal_error,
            48,
            &|c, seed| {
                message_fixture(c, seed, 0x003e_60e8);
            },
            |_, _| fakes::Map::Keep,
            &[PRINTF_STATICS],
        );
    }

    // --- EACoreGlobal_ctor. --------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: straight-line zeroing of self's four words and return
    // of the whole 64-bit pointer argument (including a noncanonical high word).

    #[test]
    fn eacore_global_ctor_boundary() {
        fakes::boundary_mapped(
            old_eacore_global_ctor,
            new_eacore_global_ctor,
            32,
            &|c, seed| {
                prepare(c, seed, 0x0031_ff20);
                let this = FIX + 0x1000;
                c.bus.write32(this, 0x1111_1111);
                c.bus.write32(this + 4, 0x2222_2222);
                c.bus.write32(this + 8, 0x3333_3333);
                c.bus.write32(this + 0xc, 0x4444_4444);
                c.g[A0][0] = this as u64
                    | if seed % 2 == 1 {
                        0xffff_0000_0000_0000
                    } else {
                        0
                    };
            },
            fakes::kernel_map,
            &[],
        );
    }
}
