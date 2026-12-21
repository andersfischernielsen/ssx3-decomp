//! `streamman` (world state), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-streamman-1`): the world hull stream manager, its destructor, constructor,
//! read queue, rate limit, per-frame update, decompression adapter, chunk parser and cancel.
//!
//! The manager stays in guest RAM at its real layout (`+0x00` cache, `+0x84`/`+0x8c` buffers,
//! `+0x88` stream file, `+0x90` active, `+0x94` hull/group, `+0x98` remaining chunks, `+0x9c`
//! request id, `+0xa0`/`+0xa4` split header, `+0xac` pending retry, `+0xb0`/`+0xb4` buffer
//! length/cursor, `+0xb8`/`+0xbc`/`+0xc0` chunk id/key/size, `+0xc4`/`+0xc8` empty-resolve/
//! copying flags, `+0xcc` allocation, `+0xd0` destination, `+0xd4` throttled, `+0xd8`/`+0xdc`
//! rate/interval, `+0xe0`/`+0xe4` wait/last tick), reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full`/`gcall` calls by address with
//! whole 64-bit argument lanes (same-unit calls included), so the call logs match the generated
//! twins'. `cStreamMan_ParseChunks` is dispatcher-shaped with six event resume heads; its
//! resumable state (including the private 8-byte header that the old body kept in its stack
//! frame and never passed to a callee) lives in a Rust [`ParseChunksState`] reached through
//! `c.state`, and its partial-header bytes (`+0xa4`) stay in guest RAM.
//!
//! Floats: `cStreamMan_SetRate` uses [`FpuF32`] for the PS2 `cvt.s.w`, `mul.s` and `div.s`
//! sequence and the whole 64-bit signed `max(0x8000, rate)` compare; `cStreamMan_Update` uses
//! [`FpuF32`] for the throttling `sub.s` and the `c.lt.s` comparison (`abi::c_lt_s`, which also
//! leaves the FCC bit as the old body did).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, volatile `v0`/FPU register leftovers where
//! the function returns nothing or ignores the value, and event-delivery timing in the 60 Hz
//! boundary fixtures (native code charges no cycles, so the fixtures never make an event due;
//! the loop back-edge checks remain at the old heads). Kernel services: none.
//!
//! No entry is held out of `TYPED`: all eleven functions are straight-line or resumable with
//! typed state only. `cStreamMan_ParseChunks`'s private header is initialized by the function
//! itself from the caller's stream (no legacy callee writes it), so it is a Rust `[u8; 8]`
//! rather than a guest stack buffer.

use crate::abi::{arg, arg64, c_lt_s, ret, set_fpr};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const OPERATOR_NEW: u32 = 0x0031_7e30;

const SPRINTF: u32 = 0x0041_7828;

const STREAM_MAN_RESET: u32 = 0x003a_6ed8;
const STREAM_MAN_FREE_BUFFERS: u32 = 0x003a_6f38;
const STREAM_MAN_SET_RATE: u32 = 0x003a_7058;
const STREAM_MAN_DECOMPRESS: u32 = 0x003a_7218;
const STREAM_MAN_PARSE_CHUNKS: u32 = 0x003a_7238;
const WORLD_CACHE_SET_HULL_RESIDENT: u32 = 0x003a_8650;
const WORLD_CACHE_ALLOC_RESOURCE: u32 = 0x003a_8a90;
const WORLD_CACHE_RESOLVE_RESOURCE: u32 = 0x003a_8cd0;
const EAC_UNPACK: u32 = 0x003b_47f8;

const STREAM_FILE_CALC_MEM_SIZE: u32 = 0x003e_06b0;
const STREAM_FILE_CREATE: u32 = 0x003e_06d8;
const STREAM_FILE_DESTROY: u32 = 0x003e_0a28;
const STREAM_FILE_QUEUE_RANGE: u32 = 0x003e_0c88;
const STREAM_FILE_CANCEL_REQUEST: u32 = 0x003e_0e90;
const STREAM_FILE_GET_CHUNK: u32 = 0x003e_12e0;
const STREAM_FILE_RELEASE_CHUNK: u32 = 0x003e_13e8;
const STREAM_FILE_IS_IDLE: u32 = 0x003e_1530;
const EA_MEM_COPY: u32 = 0x003e_6574;

// --- Manager fields, globals and constants. ----------------------------------------------------

const CACHE: u32 = 0x00;
const NAME: u32 = 0x04;
const ALLOC_BUF: u32 = 0x84;
const FILE: u32 = 0x88;
const DECOMP_BUF: u32 = 0x8c;
const ACTIVE: u32 = 0x90;
const HULL: u32 = 0x94;
const REMAINING: u32 = 0x98;
const REQUEST_ID: u32 = 0x9c;
const PARTIAL: u32 = 0xa0;
const PARTIAL_BUF: u32 = 0xa4;
const RETRY: u32 = 0xac;
const LEFT: u32 = 0xb0;
const CURSOR: u32 = 0xb4;
const ID: u32 = 0xb8;
const KEY: u32 = 0xbc;
const SIZE: u32 = 0xc0;
const EMPTY_RESOLVE: u32 = 0xc4;
const COPYING: u32 = 0xc8;
const ALLOCATION: u32 = 0xcc;
const DEST: u32 = 0xd0;
const THROTTLED: u32 = 0xd4;
const RATE: u32 = 0xd8;
const INTERVAL: u32 = 0xdc;
const WAIT: u32 = 0xe0;
const LAST_TICK: u32 = 0xe4;

/// `gp + 0x2a74`: the audio frame clock; ticks at `+0x18`, period word at `+0x10`.
const GP_CLOCK: u32 = 0x2a74;
const CLOCK_PERIOD: u32 = 0x10;
const CLOCK_TICKS: u32 = 0x18;

/// `gp + 0x16e0` (`D_004A47D0`): fifth argument for the empty-chunk resolve.
const GP_EMPTY_RESOLVE: u32 = 0x16e0;

const QUEUE_TAG: u32 = 0x444e_4543;
const MIN_RATE: u32 = 0x8000;
const DEFAULT_RATE: u32 = 0x19000;
const RATE_SCALE_BITS: u32 = 0x3800_0000;
const STREAM_BUFFER_MAX: u32 = 0x80000;
const STREAM_BUFFER_EXTRA: u32 = 0x18000;
const STREAM_BUFFER_BASE: u32 = 0x50000;
const DECOMP_BUFFER_SIZE: u32 = 0x14000;
const STREAM_BUFFER_TAG: u32 = 0x0049_4d90;
const DECOMP_BUFFER_TAG: u32 = 0x0049_4da8;
const FORMAT_STRING: u32 = 0x004a_47d8;
const FORMAT_END: u32 = 0x004a_47e0;
const HEADER_SIZE_MASK: u64 = 0x00ff_ffff;

// --- ParseChunks resume heads and extent. ------------------------------------------------------

const PARSE_ENTRY: u32 = 0x003a_7238;
const PARSE_RETRY_HEAD: u32 = 0x003a_7280;
const PARSE_ALLOC_HEAD: u32 = 0x003a_728c;
const PARSE_COPY_PARTIAL_HEAD: u32 = 0x003a_72e0;
const PARSE_FILL_HEAD: u32 = 0x003a_7310;
const PARSE_WHOLE_HEAD: u32 = 0x003a_7378;
const PARSE_TAIL_HEAD: u32 = 0x003a_7540;
const PARSE_END: u32 = 0x003a_7594;

const UPDATE_CHUNK_HEAD: u32 = 0x003a_7140;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- cStreamMan_dtor (0x003a6e20). -------------------------------------------------------------

/// `void cStreamMan_dtor(cStreamMan* self, int flags)` (0x3a6e20): when the allocation at
/// `+0xcc` exists, the size at `+0xc0` is nonzero and the key byte at `+0xbc` is `0xff`, free
/// it; reset and free the buffers; delete `self` when bit 0 of the whole incoming `flags` is set.
pub fn c_stream_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let buf = c.lw(this.wrapping_add(ALLOCATION));
    if buf != 0 && c.lw(this.wrapping_add(SIZE)) != 0 && c.lbu(this.wrapping_add(KEY)) == 0xff {
        call_full(c, EA_MEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, STREAM_MAN_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, STREAM_MAN_FREE_BUFFERS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cStreamMan_Init (0x003a6e98). -------------------------------------------------------------

/// `int cStreamMan_Init(cStreamMan* self, const char* name, void* owner)` (0x3a6e98): store the
/// owner word at `+0`, sprintf the name into `+4` with the two format words and report success.
pub fn stream_man_init(c: &mut Cpu, this: u32, name_full: u64, owner: u32) -> R<u64> {
    c.sw(this, owner as u64);
    call_full(
        c,
        SPRINTF,
        [
            sx(this.wrapping_add(NAME)),
            FORMAT_STRING as u64,
            name_full,
            FORMAT_END as u64,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(1)
}

// --- cStreamMan_Reset (0x003a6ed8). ------------------------------------------------------------

/// `void cStreamMan_Reset(cStreamMan* self)` (0x3a6ed8): clear the streaming queues and flags,
/// store the default rate and call `cStreamMan_SetRate(self, 0x19000)`.
pub fn c_stream_man_reset(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(HULL), 0xffff_ffff);
    c.sw(this.wrapping_add(THROTTLED), 1);
    c.sw(this.wrapping_add(REMAINING), 0);
    c.sb(this.wrapping_add(NAME), 0);
    c.sw(this.wrapping_add(ACTIVE), 0);
    c.sw(this.wrapping_add(SIZE), 0);
    c.sw(this.wrapping_add(ALLOCATION), 0);
    c.sw(this.wrapping_add(DEST), 0);
    c.sw(this.wrapping_add(COPYING), 0);
    c.sw(this.wrapping_add(EMPTY_RESOLVE), 0);
    c.sw(this.wrapping_add(RETRY), 0);
    c.sw(this.wrapping_add(LEFT), 0);
    c.sw(this.wrapping_add(CURSOR), 0);
    call_full(
        c,
        STREAM_MAN_SET_RATE,
        [this_full, DEFAULT_RATE as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cStreamMan_FreeBuffers (0x003a6f38). ------------------------------------------------------

/// `void cStreamMan_FreeBuffers(cStreamMan* self)` (0x3a6f38): destroy the stream file and
/// free the stream and decompression buffers when present.
pub fn c_stream_man_free_buffers(c: &mut Cpu, this: u32) -> R<()> {
    let file = c.lw(this.wrapping_add(FILE));
    call_full(c, STREAM_FILE_DESTROY, [file, 0, 0, 0, 0, 0, 0, 0])?;
    let buf = c.lw(this.wrapping_add(ALLOC_BUF));
    if buf != 0 {
        call_full(c, EA_MEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let decomp = c.lw(this.wrapping_add(DECOMP_BUF));
    if decomp != 0 {
        call_full(c, EA_MEM_FREE, [decomp, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cStreamMan_QueueRead (0x003a6f88). --------------------------------------------------------

/// `int cStreamMan_QueueRead(cStreamMan* self, u32 offset, u32 size, u64 tag)` (0x3a6f88): when
/// no hull is streaming, queue a range read on `+0x88` with `(self+4, tag, "DNEC")`, store the
/// request id at `+0x9c`, and when the call answers non-zero clear the wait/retry state and
/// record `offset`/`size`; returns 1 when queued, 0 otherwise.
pub fn c_stream_man_queue_read(
    c: &mut Cpu,
    this: u32,
    offset: u32,
    size: u32,
    tag_full: u64,
) -> R<u64> {
    if c.lw(this.wrapping_add(ACTIVE)) == 0 {
        let file = c.lw(this.wrapping_add(FILE));
        let name = sx(this.wrapping_add(NAME));
        let result = call_full(
            c,
            STREAM_FILE_QUEUE_RANGE,
            [file, name, tag_full, QUEUE_TAG as u64, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(REQUEST_ID), result);
        if result != 0 {
            c.sw(this.wrapping_add(HULL), offset as u64);
            c.sw(this.wrapping_add(ACTIVE), 1);
            c.sw(this.wrapping_add(REMAINING), size as u64);
            c.sw(this.wrapping_add(WAIT), 0);
            c.sw(this.wrapping_add(PARTIAL), 0);
            c.sw(this.wrapping_add(EMPTY_RESOLVE), 0);
            c.sw(this.wrapping_add(LAST_TICK), 0);
            return Ok(1);
        }
    }
    Ok(0)
}

// --- cStreamMan_SetRate (0x003a7058). ----------------------------------------------------------

/// `void cStreamMan_SetRate(cStreamMan* man, int rate)` (0x3a7058): clamp the whole 64-bit
/// signed `rate` to at least `0x8000`, store it at `+0xd8`, and store the PS2 float
/// `ticks / ((float)rate * 2^-15)` at `+0xdc` (ticks from the audio clock object's `+0x10`).
pub fn cstream_man_set_rate(c: &mut Cpu, man: u32, rate_full: u64) {
    let rate = if (rate_full as i64) < (MIN_RATE as i64) {
        MIN_RATE as u64
    } else {
        rate_full
    };
    let clock = c.lw((c.g[GP][0] as u32).wrapping_add(GP_CLOCK));
    let divisor = FpuF32::from_i32(rate as u32 as i32) * FpuF32(RATE_SCALE_BITS);
    c.sw(man.wrapping_add(RATE), rate);
    let ticks = c.lw((clock as u32).wrapping_add(CLOCK_PERIOD));
    let numerator = FpuF32::from_i32(ticks as u32 as i32);
    let interval = numerator.div(divisor);
    c.sw(man.wrapping_add(INTERVAL), interval.0 as u64);
}

// --- cStreamMan_Update (0x003a7098). -----------------------------------------------------------

/// `void cStreamMan_Update(cStreamMan* self)` (0x3a7098): per-frame hull streaming. While
/// `+0x90` is set: resume a pending parse, apply the throttling wait from the audio clock, take
/// each chunk the stream file has (decompress into `+0x8c`, release it, parse the buffer,
/// marking `+0xac` and stopping when parsing stalls, and stopping after one chunk when
/// throttled), then when the stream file is idle mark the hull resident at the world cache and
/// clear `+0x90`/`+0x94`.
pub fn c_stream_man_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    if c.lw(this.wrapping_add(ACTIVE)) == 0 {
        return Ok(());
    }
    if c.lw(this.wrapping_add(RETRY)) != 0 {
        let left = sx(this.wrapping_add(LEFT));
        let cursor = sx(this.wrapping_add(CURSOR));
        let resumed = call_full(
            c,
            STREAM_MAN_PARSE_CHUNKS,
            [this_full, left, cursor, 0, 0, 0, 0, 0],
        )?;
        if resumed == 0 {
            return Ok(());
        }
    }
    let throttled = c.lw(this.wrapping_add(THROTTLED)) != 0;
    let clock = c.lw((c.g[GP][0] as u32).wrapping_add(GP_CLOCK));
    if throttled {
        let last_tick = c.lw(this.wrapping_add(LAST_TICK));
        let ticks = c.lw((clock as u32).wrapping_add(CLOCK_TICKS));
        let same = last_tick == ticks;
        let delta = sx((ticks as u32).wrapping_sub(last_tick as u32));
        if !same {
            let wait = FpuF32(c.lw(this.wrapping_add(WAIT)) as u32);
            let ticks_f = FpuF32::from_i32(delta as u32 as i32);
            set_fpr(c, 1, ticks_f);
            c.sw(this.wrapping_add(LAST_TICK), ticks);
            let wait = wait - ticks_f;
            set_fpr(c, 0, wait);
            c.sw(this.wrapping_add(WAIT), wait.0 as u64);
        }
        let wait = FpuF32(c.lw(this.wrapping_add(WAIT)) as u32);
        set_fpr(c, 1, wait);
        set_fpr(c, 0, FpuF32::ZERO);
        if c_lt_s(c, FpuF32::ZERO, wait) {
            return Ok(());
        }
    }
    let file = c.lw(this.wrapping_add(FILE));
    let mut chunk = call_full(c, STREAM_FILE_GET_CHUNK, [file, 0, 0, 0, 0, 0, 0, 0])?;
    if chunk != 0 {
        let mut interval = FpuF32(c.lw(this.wrapping_add(INTERVAL)) as u32);
        set_fpr(c, 0, interval);
        loop {
            c.sw(this.wrapping_add(WAIT), interval.0 as u64);
            let chunk_low = chunk as u32;
            let size = ((c.lbu(chunk_low.wrapping_add(7)) as u32) << 24)
                | ((c.lbu(chunk_low.wrapping_add(6)) as u32) << 16)
                | ((c.lbu(chunk_low.wrapping_add(5)) as u32) << 8)
                | (c.lbu(chunk_low.wrapping_add(4)) as u32);
            let buffer = c.lw(this.wrapping_add(DECOMP_BUF));
            let a2 = sx(size.wrapping_sub(8));
            let a3 = sx(chunk_low.wrapping_add(8));
            let left = call_full(
                c,
                STREAM_MAN_DECOMPRESS,
                [this_full, buffer, a2, a3, 0, 0, 0, 0],
            )?;
            let file = c.lw(this.wrapping_add(FILE));
            c.sw(this.wrapping_add(LEFT), left);
            call_full(
                c,
                STREAM_FILE_RELEASE_CHUNK,
                [file, chunk, 0, 0, 0, 0, 0, 0],
            )?;
            let buffer = c.lw(this.wrapping_add(DECOMP_BUF));
            c.sw(this.wrapping_add(CURSOR), buffer);
            let left_ptr = sx(this.wrapping_add(LEFT));
            let cursor_ptr = sx(this.wrapping_add(CURSOR));
            let parsed = call_full(
                c,
                STREAM_MAN_PARSE_CHUNKS,
                [this_full, left_ptr, cursor_ptr, 0, 0, 0, 0, 0],
            )?;
            if parsed == 0 {
                c.sw(this.wrapping_add(RETRY), 1);
                return Ok(());
            }
            if c.lw(this.wrapping_add(THROTTLED)) != 0 {
                break;
            }
            let file = c.lw(this.wrapping_add(FILE));
            chunk = call_full(c, STREAM_FILE_GET_CHUNK, [file, 0, 0, 0, 0, 0, 0, 0])?;
            if chunk == 0 {
                break;
            }
            interval = FpuF32(c.lw(this.wrapping_add(INTERVAL)) as u32);
            set_fpr(c, 0, interval);
            if event_due(c) {
                deliver_event_here(c, UPDATE_CHUNK_HEAD);
            }
        }
    }
    let file = c.lw(this.wrapping_add(FILE));
    let idle = call_full(c, STREAM_FILE_IS_IDLE, [file, 0, 0, 0, 0, 0, 0, 0])?;
    if idle == 0 {
        return Ok(());
    }
    let cache = c.lw(this.wrapping_add(CACHE));
    let hull = c.lw(this.wrapping_add(HULL));
    call_full(
        c,
        WORLD_CACHE_SET_HULL_RESIDENT,
        [cache, hull, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(ACTIVE), 0);
    c.sw(this.wrapping_add(HULL), 0xffff_ffff);
    Ok(())
}

// --- cStreamMan_Decompress (0x003a7218). -------------------------------------------------------

/// `int cStreamMan_Decompress(a0, a1, a2, a3)` (0x3a7218): hand `a3` to `EAC_Unpack` as its
/// source argument (keeping `a1`/`a2`/`a3` in their lanes) and return its whole `v0` result.
pub fn cstream_man_decompress(c: &mut Cpu, a1_full: u64, a2_full: u64, a3_full: u64) -> R<u64> {
    call_full(
        c,
        EAC_UNPACK,
        [a3_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )
}

// --- cStreamMan_ParseChunks (0x003a7238). ------------------------------------------------------

/// Resumable state of [`cstreamman_parse_chunks`]. The eight header bytes were private stack
/// scratch in the old body; every other field mirrors a loop value or pointer across an event
/// back-edge unwind.
#[derive(Default, Clone, Copy)]
struct ParseChunksState {
    ra: u64,
    this: u32,
    count_ptr: u32,
    data_ptr: u32,
    header: [u8; 8],
    value: u64,
    count_value: u64,
    alloc_cache: u64,
    n: u64,
    copy_index: u64,
    copy_partial: u64,
    chunk_pos: u32,
    chunk_left: i64,
    tail_index: u64,
    tail_data: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParseStage {
    Check,
    RetryHead,
    AllocRetry,
    AllocHeader,
    NewHeader,
    CopyPartial,
    PartialDone,
    FillHeader,
    WholeHeader,
    ExtractClear,
    ExtractWhole,
    CopyStart,
    SkipStart,
    ChunkBytes,
    AllChunks,
    Trailing,
    TailCopy,
    DoneZero,
    DoneOne,
}

/// Event check at a ParseChunks loop back edge: spill the resumable state when an event is
/// due, deliver it at `head`, and report whether the call must unwind.
fn parse_back_edge(c: &mut Cpu, st: &ParseChunksState, head: u32) -> bool {
    if event_due(c) {
        *c.state::<ParseChunksState>() = *st;
        back_edge_unwinds(c, head)
    } else {
        false
    }
}

/// `int cStreamMan_ParseChunks(cStreamMan* self, int* count, u8** data)` (0x3a7238): consume
/// streamed bytes: 8-byte chunk headers (id, 24-bit size, key; a split header is kept at
/// `+0xa4`), obtain each chunk's allocation from the world cache (0 skips it, -1 lets the
/// caller retry), copy (or skip) the chunk bytes, resolve completed/empty chunks and keep a
/// trailing partial header in `+0xa4`. Dispatcher-shaped: resumes at its six event back-edge
/// heads; returns `(ra, v0)` when complete and `None` when an event unwound the call.
pub fn cstreamman_parse_chunks(c: &mut Cpu) -> R<Option<(u64, u64)>> {
    let head = c.pc;
    let mut st = ParseChunksState::default();
    let mut stage: ParseStage;
    match head {
        PARSE_ENTRY => {
            st.ra = c.g[RA][0];
            st.this = arg(c, 0);
            st.count_ptr = arg(c, 1);
            st.data_ptr = arg(c, 2);
            st.count_value = c.lw(st.count_ptr);
            stage = ParseStage::Check;
        }
        PARSE_RETRY_HEAD => {
            st = *c.state::<ParseChunksState>();
            stage = ParseStage::RetryHead;
        }
        PARSE_ALLOC_HEAD => {
            st = *c.state::<ParseChunksState>();
            stage = ParseStage::AllocRetry;
        }
        PARSE_COPY_PARTIAL_HEAD => {
            st = *c.state::<ParseChunksState>();
            stage = ParseStage::CopyPartial;
        }
        PARSE_FILL_HEAD => {
            st = *c.state::<ParseChunksState>();
            stage = ParseStage::FillHeader;
        }
        PARSE_WHOLE_HEAD => {
            st = *c.state::<ParseChunksState>();
            stage = ParseStage::WholeHeader;
        }
        PARSE_TAIL_HEAD => {
            st = *c.state::<ParseChunksState>();
            stage = ParseStage::TailCopy;
        }
        _ => {
            c.jump_out(head, PARSE_ENTRY, PARSE_END);
            return Ok(None);
        }
    }
    loop {
        match stage {
            ParseStage::Check => {
                let count = st.count_value;
                if (count as i64) >= 8 {
                    st.value = c.lw(st.this.wrapping_add(RETRY));
                    if parse_back_edge(c, &st, PARSE_RETRY_HEAD) {
                        return Ok(None);
                    }
                    stage = ParseStage::RetryHead;
                } else if (count as i64) > 0 {
                    let size = c.lw(st.this.wrapping_add(SIZE));
                    let going = size != 0;
                    st.value = c.lw(st.this.wrapping_add(RETRY));
                    if going {
                        if parse_back_edge(c, &st, PARSE_RETRY_HEAD) {
                            return Ok(None);
                        }
                        stage = ParseStage::RetryHead;
                    } else if st.value != 0 {
                        st.alloc_cache = c.lw(st.this.wrapping_add(CACHE));
                        if parse_back_edge(c, &st, PARSE_ALLOC_HEAD) {
                            return Ok(None);
                        }
                        stage = ParseStage::AllocRetry;
                    } else {
                        stage = ParseStage::Trailing;
                    }
                } else {
                    st.value = c.lw(st.this.wrapping_add(RETRY));
                    if st.value != 0 {
                        st.alloc_cache = c.lw(st.this.wrapping_add(CACHE));
                        if parse_back_edge(c, &st, PARSE_ALLOC_HEAD) {
                            return Ok(None);
                        }
                        stage = ParseStage::AllocRetry;
                    } else {
                        stage = ParseStage::Trailing;
                    }
                }
            }
            ParseStage::RetryHead => {
                if st.value == 0 {
                    st.value = c.lw(st.this.wrapping_add(SIZE));
                    if st.value != 0 {
                        stage = ParseStage::ChunkBytes;
                    } else {
                        stage = ParseStage::NewHeader;
                    }
                } else {
                    st.alloc_cache = c.lw(st.this.wrapping_add(CACHE));
                    stage = ParseStage::AllocRetry;
                }
            }
            ParseStage::AllocRetry => {
                let cache = st.alloc_cache;
                let group = c.lw(st.this.wrapping_add(HULL));
                let id = c.lw(st.this.wrapping_add(ID));
                let key = c.lw(st.this.wrapping_add(KEY));
                let size = c.lw(st.this.wrapping_add(SIZE));
                let result = call_full(
                    c,
                    WORLD_CACHE_ALLOC_RESOURCE,
                    [cache, group, id, key, size, 0, 0, 0],
                )?;
                c.sw(st.this.wrapping_add(ALLOCATION), result);
                st.value = result;
                if result == u64::MAX {
                    stage = ParseStage::DoneZero;
                } else {
                    c.sw(st.this.wrapping_add(RETRY), 0);
                    if result == 0 {
                        st.value = c.lw(st.this.wrapping_add(SIZE));
                        stage = ParseStage::SkipStart;
                    } else {
                        stage = ParseStage::CopyStart;
                    }
                }
            }
            ParseStage::AllocHeader => {
                let cache = c.lw(st.this.wrapping_add(CACHE));
                let group = c.lw(st.this.wrapping_add(HULL));
                let id = c.lw(st.this.wrapping_add(ID));
                let key = c.lw(st.this.wrapping_add(KEY));
                let size = c.lw(st.this.wrapping_add(SIZE));
                let result = call_full(
                    c,
                    WORLD_CACHE_ALLOC_RESOURCE,
                    [cache, group, id, key, size, 0, 0, 0],
                )?;
                c.sw(st.this.wrapping_add(ALLOCATION), result);
                st.value = result;
                if result == u64::MAX {
                    stage = ParseStage::DoneZero;
                } else if result == 0 {
                    st.value = c.lw(st.this.wrapping_add(SIZE));
                    stage = ParseStage::SkipStart;
                } else {
                    stage = ParseStage::CopyStart;
                }
            }
            ParseStage::NewHeader => {
                let partial = c.lw(st.this.wrapping_add(PARTIAL));
                st.header[4] = 0xff;
                st.header[5] = 0xff;
                st.header[6] = 0xff;
                st.header[7] = 0xff;
                if partial == 0 {
                    st.chunk_pos = 0;
                    st.chunk_left = 7;
                    stage = ParseStage::WholeHeader;
                } else {
                    st.copy_index = 0;
                    if (partial as i64) <= 0 {
                        stage = ParseStage::PartialDone;
                    } else {
                        st.copy_partial = partial;
                        stage = ParseStage::CopyPartial;
                    }
                }
            }
            ParseStage::CopyPartial => loop {
                let idx = st.copy_index as u32;
                let src = st.this.wrapping_add(PARTIAL_BUF).wrapping_add(idx);
                let byte = c.lbu(src) as u8;
                if idx < 8 {
                    st.header[idx as usize] = byte;
                }
                let next = sx((st.copy_index as u32).wrapping_add(1));
                st.copy_index = next;
                let more = (next as i64) < (st.copy_partial as i64);
                if more {
                    if parse_back_edge(c, &st, PARSE_COPY_PARTIAL_HEAD) {
                        return Ok(None);
                    }
                } else {
                    stage = ParseStage::PartialDone;
                    break;
                }
            },
            ParseStage::PartialDone => {
                let partial = c.lw(st.this.wrapping_add(PARTIAL));
                if (partial as i64) < 8 {
                    st.copy_index = partial;
                    stage = ParseStage::FillHeader;
                } else {
                    stage = ParseStage::ExtractClear;
                }
            }
            ParseStage::FillHeader => loop {
                let idx = st.copy_index as u32;
                let data_cur = c.lw(st.data_ptr);
                let byte = c.lbu(data_cur as u32) as u8;
                let next = sx((st.copy_index as u32).wrapping_add(1));
                let more = (next as i64) < 8;
                let next_data = sx((data_cur as u32).wrapping_add(1));
                c.sw(st.data_ptr, next_data);
                if idx < 8 {
                    st.header[idx as usize] = byte;
                }
                let count = c.lw(st.count_ptr);
                let next_count = sx((count as u32).wrapping_sub(1));
                c.sw(st.count_ptr, next_count);
                st.copy_index = next;
                if more {
                    if parse_back_edge(c, &st, PARSE_FILL_HEAD) {
                        return Ok(None);
                    }
                } else {
                    stage = ParseStage::ExtractClear;
                    break;
                }
            },
            ParseStage::WholeHeader => loop {
                let data_cur = c.lw(st.data_ptr);
                let left = st.chunk_left - 1;
                let byte = c.lbu(data_cur as u32) as u8;
                let next_data = sx((data_cur as u32).wrapping_add(1));
                c.sw(st.data_ptr, next_data);
                let pos = st.chunk_pos;
                if pos < 8 {
                    st.header[pos as usize] = byte;
                }
                st.chunk_pos = pos.wrapping_add(1);
                let count = c.lw(st.count_ptr);
                c.sw(st.count_ptr, sx((count as u32).wrapping_sub(1)));
                st.chunk_left = left;
                if left >= 0 {
                    if parse_back_edge(c, &st, PARSE_WHOLE_HEAD) {
                        return Ok(None);
                    }
                } else {
                    stage = ParseStage::ExtractWhole;
                    break;
                }
            },
            ParseStage::ExtractClear | ParseStage::ExtractWhole => {
                let h = st.header;
                let id = h[0] as u64;
                let key = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
                let size = (u32::from_le_bytes([h[1], h[2], h[3], 0]) as u64) & HEADER_SIZE_MASK;
                c.sw(st.this.wrapping_add(ID), id);
                c.sw(st.this.wrapping_add(KEY), key);
                c.sw(st.this.wrapping_add(SIZE), size);
                if stage == ParseStage::ExtractClear {
                    c.sw(st.this.wrapping_add(PARTIAL), 0);
                }
                stage = ParseStage::AllocHeader;
            }
            ParseStage::CopyStart => {
                c.sw(st.this.wrapping_add(DEST), st.value);
                c.sw(st.this.wrapping_add(COPYING), 1);
                stage = ParseStage::ChunkBytes;
            }
            ParseStage::SkipStart => {
                c.sw(st.this.wrapping_add(COPYING), 0);
                if st.value == 0 {
                    c.sw(st.this.wrapping_add(EMPTY_RESOLVE), 1);
                }
                stage = ParseStage::ChunkBytes;
            }
            ParseStage::ChunkBytes => {
                let count = c.lw(st.count_ptr);
                st.n = count;
                if count == 0 {
                    stage = ParseStage::AllChunks;
                    continue;
                }
                let size = c.lw(st.this.wrapping_add(SIZE));
                let copying = c.lw(st.this.wrapping_add(COPYING));
                if (size as i64) < (st.n as i64) {
                    st.n = size;
                }
                let new_size = sx((size as u32).wrapping_sub(st.n as u32));
                c.sw(st.this.wrapping_add(SIZE), new_size);
                if copying != 0 {
                    let dest = c.lw(st.this.wrapping_add(DEST));
                    let data = c.lw(st.data_ptr);
                    call_full(c, EA_MEM_COPY, [dest, data, st.n, 0, 0, 0, 0, 0])?;
                    let dest_now = c.lw(st.this.wrapping_add(DEST));
                    let size_now = c.lw(st.this.wrapping_add(SIZE));
                    let dest_next = sx((dest_now as u32).wrapping_add(st.n as u32));
                    c.sw(st.this.wrapping_add(DEST), dest_next);
                    if size_now == 0 {
                        let cache = c.lw(st.this.wrapping_add(CACHE));
                        let group = c.lw(st.this.wrapping_add(HULL));
                        let id = c.lw(st.this.wrapping_add(ID));
                        let key = c.lw(st.this.wrapping_add(KEY));
                        let alloc = c.lw(st.this.wrapping_add(ALLOCATION));
                        call_full(
                            c,
                            WORLD_CACHE_RESOLVE_RESOURCE,
                            [cache, group, id, key, alloc, 0, 0, 0],
                        )?;
                        let rem = c.lw(st.this.wrapping_add(REMAINING));
                        c.sw(st.this.wrapping_add(ALLOCATION), 0);
                        c.sw(
                            st.this.wrapping_add(REMAINING),
                            sx((rem as u32).wrapping_sub(1)),
                        );
                    }
                } else if new_size == 0 {
                    let rem = c.lw(st.this.wrapping_add(REMAINING));
                    let flag = c.lw(st.this.wrapping_add(EMPTY_RESOLVE));
                    c.sw(
                        st.this.wrapping_add(REMAINING),
                        sx((rem as u32).wrapping_sub(1)),
                    );
                    if flag != 0 {
                        let cache = c.lw(st.this.wrapping_add(CACHE));
                        let t0 = sx((c.g[GP][0] as u32).wrapping_add(GP_EMPTY_RESOLVE));
                        let group = c.lw(st.this.wrapping_add(HULL));
                        let id = c.lw(st.this.wrapping_add(ID));
                        let key = c.lw(st.this.wrapping_add(KEY));
                        call_full(
                            c,
                            WORLD_CACHE_RESOLVE_RESOURCE,
                            [cache, group, id, key, t0, 0, 0, 0],
                        )?;
                        c.sw(st.this.wrapping_add(EMPTY_RESOLVE), 0);
                    }
                }
                let data_now = c.lw(st.data_ptr);
                let added = sx((data_now as u32).wrapping_add(st.n as u32));
                c.sw(st.data_ptr, added);
                let count_now = c.lw(st.count_ptr);
                let reduced = sx((count_now as u32).wrapping_sub(st.n as u32));
                c.sw(st.count_ptr, reduced);
                stage = ParseStage::AllChunks;
            }
            ParseStage::AllChunks => {
                let rem = c.lw(st.this.wrapping_add(REMAINING));
                if rem != 0 {
                    st.count_value = c.lw(st.count_ptr);
                    stage = ParseStage::Check;
                } else {
                    c.sw(st.count_ptr, 0);
                    stage = ParseStage::Trailing;
                }
            }
            ParseStage::Trailing => {
                let count = c.lw(st.count_ptr);
                if count == 0 {
                    stage = ParseStage::DoneOne;
                    continue;
                }
                c.sw(st.this.wrapping_add(PARTIAL), count);
                let count2 = c.lw(st.count_ptr);
                if (count2 as i64) <= 0 {
                    stage = ParseStage::DoneOne;
                    continue;
                }
                st.tail_index = 0;
                st.tail_data = c.lw(st.data_ptr);
                stage = ParseStage::TailCopy;
            }
            ParseStage::TailCopy => loop {
                let addr = st
                    .this
                    .wrapping_add(PARTIAL_BUF)
                    .wrapping_add(st.tail_index as u32);
                let next_index = sx((st.tail_index as u32).wrapping_add(1));
                let byte = c.lbu(st.tail_data as u32);
                let next_data = sx((st.tail_data as u32).wrapping_add(1));
                c.sb(addr, byte);
                c.sw(st.data_ptr, next_data);
                let count = c.lw(st.count_ptr);
                let more = (next_index as i64) < (count as i64);
                st.tail_index = next_index;
                if more {
                    st.tail_data = c.lw(st.data_ptr);
                    if parse_back_edge(c, &st, PARSE_TAIL_HEAD) {
                        return Ok(None);
                    }
                } else {
                    return Ok(Some((st.ra, 1)));
                }
            },
            ParseStage::DoneZero => return Ok(Some((st.ra, 0))),
            ParseStage::DoneOne => return Ok(Some((st.ra, 1))),
        }
    }
}

// --- cStreamMan_ctor (0x003a6d50). -------------------------------------------------------------

/// `cStreamMan* cStreamMan_ctor(cStreamMan* self)` (0x3a6d50): set the chunk key at `+0xbc` to
/// -1, size (`0x18000 + 0x50000 + StreamFile_CalcMemSize(2, 1, 1)`, capped at `0x80000`) and
/// allocate the stream buffer (`+0x84`), create the stream file (`+0x88`), clear `+0x9c`,
/// allocate the decompression buffer (`+0x8c`, `0x14000`), reset the manager and return the
/// whole incoming `self`.
pub fn c_stream_man_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(KEY), 0xffff_ffff);
    let mem = call_full(c, STREAM_FILE_CALC_MEM_SIZE, [2, 1, 1, 0, 0, 0, 0, 0])?;
    let sum = sx((mem as u32).wrapping_add(STREAM_BUFFER_EXTRA));
    let sum = sx((sum as u32).wrapping_add(STREAM_BUFFER_BASE));
    let size = if (STREAM_BUFFER_MAX as i64) < (sum as i64) {
        STREAM_BUFFER_MAX as u64
    } else {
        sum
    };
    let buf = call_full(
        c,
        OPERATOR_NEW,
        [size, STREAM_BUFFER_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(ALLOC_BUF), buf);
    let handle = call_full(c, STREAM_FILE_CREATE, [2, 1, 1, buf, size, 0, 0, 0])?;
    c.sw(this.wrapping_add(REQUEST_ID), 0);
    c.sw(this.wrapping_add(FILE), handle);
    let decomp = call_full(
        c,
        OPERATOR_NEW,
        [
            DECOMP_BUFFER_SIZE as u64,
            DECOMP_BUFFER_TAG as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(DECOMP_BUF), decomp);
    call_full(c, STREAM_MAN_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- cStreamMan_Cancel (0x003a7010). -----------------------------------------------------------

/// `void cStreamMan_Cancel(cStreamMan* self)` (0x3a7010): when a request is pending (`+0x90`
/// non-zero), call the stream's cancel with `(+0x88, +0x9c)`, then clear `+0x90` and set
/// `+0x94` to -1.
pub fn stream_man_cancel(c: &mut Cpu, this: u32) -> R<()> {
    if c.lw(this.wrapping_add(ACTIVE)) != 0 {
        let file = c.lw(this.wrapping_add(FILE));
        let request = c.lw(this.wrapping_add(REQUEST_ID));
        call_full(
            c,
            STREAM_FILE_CANCEL_REQUEST,
            [file, request, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(ACTIVE), 0);
        c.sw(this.wrapping_add(HULL), 0xffff_ffff);
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_stream_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_stream_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_stream_man_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_man_init(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_c_stream_man_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_stream_man_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_stream_man_free_buffers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_stream_man_free_buffers(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_stream_man_queue_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_stream_man_queue_read(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_cstream_man_set_rate(c: &mut Cpu) {
    cstream_man_set_rate(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

fn a_c_stream_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_stream_man_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cstream_man_decompress(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cstream_man_decompress(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_cstreamman_parse_chunks(c: &mut Cpu) {
    if let Ok(Some((ra, v))) = cstreamman_parse_chunks(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_stream_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_stream_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_stream_man_cancel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_man_cancel(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_6e20, a_c_stream_man_dtor, "cStreamMan_dtor"),
    (0x003a_6e98, a_stream_man_init, "cStreamMan_Init"),
    (0x003a_6ed8, a_c_stream_man_reset, "cStreamMan_Reset"),
    (
        0x003a_6f38,
        a_c_stream_man_free_buffers,
        "cStreamMan_FreeBuffers",
    ),
    (
        0x003a_6f88,
        a_c_stream_man_queue_read,
        "cStreamMan_QueueRead",
    ),
    (0x003a_7058, a_cstream_man_set_rate, "cStreamMan_SetRate"),
    (0x003a_7098, a_c_stream_man_update, "cStreamMan_Update"),
    (
        0x003a_7218,
        a_cstream_man_decompress,
        "cStreamMan_Decompress",
    ),
    (
        0x003a_7238,
        a_cstreamman_parse_chunks,
        "cStreamMan_ParseChunks",
    ),
    (0x003a_6d50, a_c_stream_man_ctor, "cStreamMan_ctor"),
    (0x003a_7010, a_stream_man_cancel, "cStreamMan_Cancel"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `streamman`).
    const GATE: u32 = DATA + 0x42c0;
    const MAGIC: u32 = 0x5e30_0001;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_QUEUE_RET: u32 = CFG;
    const CFG_EAC_RET: u32 = CFG + 0x08;
    const CFG_CALC_RET: u32 = CFG + 0x10;
    const CFG_CREATE_RET: u32 = CFG + 0x18;
    const JOURNAL: u32 = F + 0x200;
    const JOURNAL_START: u32 = F + 0x240;
    const JOURNAL_STRIDE: u32 = 0x40;
    const JOURNAL_MAX: u32 = 96;
    const OBJ: u32 = F + 0x2000;
    const CLOCK: u32 = F + 0x3000;
    const SCRIPT: u32 = F + 0x4000;
    const SCRATCH: u32 = F + 0x8000;
    const STREAM: u32 = F + 0x9000;
    const DEST_BUF: u32 = F + 0xa000;
    const CHUNK1: u32 = F + 0xc000;
    const CHUNK2: u32 = F + 0xc100;
    const COUNT_VAR: u32 = SCRATCH;
    const DATA_VAR: u32 = SCRATCH + 4;

    // Script slots (`0x200` bytes each: u32 position at +0, u64 values from +0x40).
    const SCR_GET_CHUNK: u32 = 0;
    const SCR_PARSE_UPDATE: u32 = 1;
    const SCR_DECOMP: u32 = 2;
    const SCR_IDLE: u32 = 3;
    const SCR_ALLOC: u32 = 4;
    const SCR_NEW: u32 = 5;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn script_reset(c: &mut Cpu, slot: u32, vals: &[u64]) {
        let base = SCRIPT + 0x200 * slot;
        c.bus.write32(base, 0);
        for (i, &v) in vals.iter().enumerate() {
            c.bus.write64(base + 0x40 + 8 * i as u32, v);
        }
    }

    fn script_next(c: &mut Cpu, slot: u32) -> u64 {
        let base = SCRIPT + 0x200 * slot;
        let n = c.bus.read32(base);
        c.bus.write32(base, n.wrapping_add(1));
        if n < 56 {
            c.bus.read64(base + 0x40 + 8 * n as u32)
        } else {
            0
        }
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        if n >= JOURNAL_MAX {
            return;
        }
        let at = JOURNAL_START + JOURNAL_STRIDE * n;
        for (i, &v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, v);
        }
        c.bus.write32(JOURNAL, n.wrapping_add(1));
    }

    fn clear_caller(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        clear_caller(c);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn armed(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_sprintf(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        answer(c, 0);
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let v = script_next(c, SCR_NEW);
        answer(c, v);
    }

    fn fake_reset(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_reset),
                ssx3_ee::s13::f_003a6ed8__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_free_buffers(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_free_buffers),
                ssx3_ee::s13::f_003a6f38__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_set_rate(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_set_rate),
                ssx3_ee::s13::f_003a7058__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        answer(c, 0);
    }

    fn fake_queue_range(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_queue_range),
                ssx3_ee::s14::f_003e0c88__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let v = c.bus.read64(CFG_QUEUE_RET);
        answer(c, v);
    }

    fn fake_get_chunk(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_get_chunk),
                ssx3_ee::s14::f_003e12e0__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let v = script_next(c, SCR_GET_CHUNK);
        answer(c, v);
    }

    fn fake_release_chunk(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_release_chunk),
                ssx3_ee::s14::f_003e13e8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        answer(c, 0);
    }

    fn fake_is_idle(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_is_idle),
                ssx3_ee::s14::f_003e1530__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let v = script_next(c, SCR_IDLE);
        answer(c, v);
    }

    fn fake_parse_chunks(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_parse_chunks),
                ssx3_ee::s13::f_003a7238__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let v = script_next(c, SCR_PARSE_UPDATE);
        answer(c, v);
    }

    fn fake_decompress(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_decompress),
                ssx3_ee::s13::f_003a7218__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let v = script_next(c, SCR_DECOMP);
        answer(c, v);
    }

    fn fake_set_hull_resident(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_set_hull_resident),
                ssx3_ee::s13::f_003a8650__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        answer(c, 0);
    }

    fn fake_alloc_resource(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_alloc_resource),
                ssx3_ee::s13::f_003a8a90__generated,
            );
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        let v = script_next(c, SCR_ALLOC);
        answer(c, v);
    }

    fn fake_resolve_resource(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_resolve_resource),
                ssx3_ee::s13::f_003a8cd0__generated,
            );
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        answer(c, 0);
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        answer(c, 0);
    }

    fn fake_eac_unpack(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_eac_unpack),
                ssx3_ee::s13::f_003b47f8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        let v = c.bus.read64(CFG_EAC_RET);
        answer(c, v);
    }

    fn fake_calc_mem_size(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_calc_mem_size),
                ssx3_ee::s14::f_003e06b0__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let v = c.bus.read64(CFG_CALC_RET);
        answer(c, v);
    }

    fn fake_stream_file_create(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_stream_file_create),
                ssx3_ee::s14::f_003e06d8__generated,
            );
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        let v = c.bus.read64(CFG_CREATE_RET);
        answer(c, v);
    }

    fn fake_stream_file_destroy(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_stream_file_destroy),
                ssx3_ee::s14::f_003e0a28__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        answer(c, 0);
    }

    fn fake_cancel_request(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_cancel_request),
                ssx3_ee::s14::f_003e0e90__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6ED8),
                fake_reset,
                prev_cell(fake_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6F38),
                fake_free_buffers,
                prev_cell(fake_free_buffers),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7058),
                fake_set_rate,
                prev_cell(fake_set_rate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7238),
                fake_parse_chunks,
                prev_cell(fake_parse_chunks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7218),
                fake_decompress,
                prev_cell(fake_decompress),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8650),
                fake_set_hull_resident,
                prev_cell(fake_set_hull_resident),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8A90),
                fake_alloc_resource,
                prev_cell(fake_alloc_resource),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8CD0),
                fake_resolve_resource,
                prev_cell(fake_resolve_resource),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fake_eac_unpack,
                prev_cell(fake_eac_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E06B0),
                fake_calc_mem_size,
                prev_cell(fake_calc_mem_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E06D8),
                fake_stream_file_create,
                prev_cell(fake_stream_file_create),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0A28),
                fake_stream_file_destroy,
                prev_cell(fake_stream_file_destroy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0C88),
                fake_queue_range,
                prev_cell(fake_queue_range),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0E90),
                fake_cancel_request,
                prev_cell(fake_cancel_request),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E12E0),
                fake_get_chunk,
                prev_cell(fake_get_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E13E8),
                fake_release_chunk,
                prev_cell(fake_release_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E1530),
                fake_is_idle,
                prev_cell(fake_is_idle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- cStreamMan_dtor. ----------------------------------------------------------------------
    // Branches: allocation null; size null; key byte != 0xff; all three satisfied (free); flags
    // bit 0 clear/set with high bits; whole incoming `self` forwarded to Reset/FreeBuffers/Delete.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s13::f_003a6e20__generated,
        a_c_stream_man_dtor
    );

    #[test]
    fn c_stream_man_dtor_boundary() {
        const ENTRY: u32 = 0x003a_6e20;
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x100 / 4);
            let scenario = seed % 4;
            let alloc = match scenario {
                0 => 0,
                _ => 0x8000_0010u32 | ((seed as u32) & 0xff),
            };
            put32(c, OBJ + ALLOCATION, alloc);
            put32(
                c,
                OBJ + SIZE,
                if scenario == 1 {
                    0
                } else {
                    1 | ((seed as u32) & 0xfe)
                },
            );
            let key_byte = if scenario == 3 {
                0xff
            } else if scenario == 2 {
                0x80 | ((seed as u8) & 0x7e)
            } else {
                (seed as u8) & 0x7f
            };
            c.bus.write8(OBJ + KEY, key_byte);
            let flags = match seed % 5 {
                0 => 0u64,
                1 => 1,
                2 => 0x1_0000_0000,
                3 => 0x1_0000_0001,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = flags;
        });
    }

    // --- cStreamMan_Init. ----------------------------------------------------------------------
    // Straight line: owner word stored (low 32 bits), whole name lane to sprintf with the two
    // format words, return 1.

    pair_u64!(
        old_init,
        new_init,
        ssx3_ee::s13::f_003a6e98__generated,
        a_stream_man_init
    );

    #[test]
    fn stream_man_init_boundary() {
        const ENTRY: u32 = 0x003a_6e98;
        fakes::boundary(old_init, new_init, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- cStreamMan_Reset. ---------------------------------------------------------------------
    // Straight line: word/byte field clears, `-1` hull, default rate 0x19000, whole incoming
    // `self` to SetRate.

    pair_void!(
        old_reset,
        new_reset,
        ssx3_ee::s13::f_003a6ed8__generated,
        a_c_stream_man_reset
    );

    #[test]
    fn c_stream_man_reset_boundary() {
        const ENTRY: u32 = 0x003a_6ed8;
        fakes::boundary(old_reset, new_reset, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x100 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- cStreamMan_FreeBuffers. ---------------------------------------------------------------
    // Branches: +0x84 and +0x8c each null/nonnull (four combinations); the file handle is always
    // destroyed; sign-extended handle/buffers reach the fakes.

    pair_void!(
        old_free_buffers,
        new_free_buffers,
        ssx3_ee::s13::f_003a6f38__generated,
        a_c_stream_man_free_buffers
    );

    #[test]
    fn c_stream_man_free_buffers_boundary() {
        const ENTRY: u32 = 0x003a_6f38;
        fakes::boundary(old_free_buffers, new_free_buffers, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(c, OBJ + FILE, 0x9000_0010u32 | ((seed as u32) & 0xff0));
            put32(
                c,
                OBJ + ALLOC_BUF,
                if seed % 2 == 0 {
                    0x8000_0004u32 | ((seed as u32) & 0xff0)
                } else {
                    0
                },
            );
            put32(
                c,
                OBJ + DECOMP_BUF,
                if seed % 4 < 2 {
                    0xf000_0010u32 | ((seed as u32) & 0xff0)
                } else {
                    0
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        });
    }

    // --- cStreamMan_QueueRead. -----------------------------------------------------------------
    // Branches: busy (no call, return 0); not busy with queue answer 0 (store +0x9c only,
    // return 0); not busy with whole non-zero answers 1, high-word-only non-zero and random
    // (fields cleared/recorded, return 1); whole incoming a3 lane and sign-extended handle.

    pair_u64!(
        old_queue,
        new_queue,
        ssx3_ee::s13::f_003a6f88__generated,
        a_c_stream_man_queue_read
    );

    #[test]
    fn c_stream_man_queue_read_boundary() {
        const ENTRY: u32 = 0x003a_6f88;
        fakes::boundary(old_queue, new_queue, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x100 / 4);
            let scenario = seed % 6;
            put32(c, OBJ + ACTIVE, if scenario == 0 { 1 } else { 0 });
            put32(c, OBJ + FILE, 0x9000_0010u32 | ((seed as u32) & 0xff0));
            let ret = match scenario {
                1 => 0u64,
                2 => 1u64,
                3 => 1u64 << 32,
                4 => 0xffff_ffff_ffff_ffffu64,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_QUEUE_RET, ret);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cStreamMan_SetRate. -------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel map and no skip). Branches: none; rate clamped
    // at 0x8000 vs kept (whole signed 64-bit compare, including non-zero high words), low-word
    // float conversion for edge rates, PS2 mul/div result bits, and the store-before-clock-read
    // order exercised by aliasing man+0xd8 with the clock tick word.

    pair_void!(
        old_set_rate,
        new_set_rate,
        ssx3_ee::s13::f_003a7058__generated,
        a_cstream_man_set_rate
    );

    #[test]
    fn cstream_man_set_rate_boundary() {
        const ENTRY: u32 = 0x003a_7058;
        fakes::boundary_mapped(
            old_set_rate,
            new_set_rate,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let aliases = seed % 6 == 5;
                let man = if aliases {
                    CLOCK.wrapping_add(CLOCK_PERIOD).wrapping_sub(RATE)
                } else {
                    OBJ
                };
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, CLOCK - 0x40, 0x100 / 4);
                put32(c, GAME_GP + GP_CLOCK, CLOCK);
                let ticks = match (seed / 6) % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x7fff_ffff,
                    4 => 0x8000_0000,
                    5 => 1000,
                    6 => r.next_u32(),
                    _ => 0xffff_8000,
                };
                put32(c, CLOCK + CLOCK_PERIOD, ticks);
                let rate = match seed % 12 {
                    0 => 0u64,
                    1 => 0x7fff,
                    2 => 0x8000,
                    3 => 0x8001,
                    4 => 0x19000,
                    5 => 0xffff_ffff,
                    6 => 0xffff_ffff_0000_0001,
                    7 => 0x0000_0001_0000_8000,
                    8 => 0x0000_0000_8000_0000,
                    9 => 0x0000_0002_0000_0000,
                    10 => 0xffff_ffff_8000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | man as u64;
                c.g[A1][0] = rate;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cStreamMan_Update. --------------------------------------------------------------------
    // Branches: inactive; pending parse returning zero (early exit) or whole non-zero with a
    // high-only word; throttled with same tick and positive wait; changed tick with positive
    // wait after the PS2 sub; changed tick whose wait falls to <= 0 and proceeds; throttled
    // chunk loop breaking after one chunk; unthrottled loop over two chunks then a zero chunk;
    // parse returning zero mid-loop (pending set and exit); parse returning high-only non-zero;
    // idle zero/non-zero with a high-only non-zero word; whole incoming this/chunk lanes and
    // sign-extended handles/destinations recorded by the fakes.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s13::f_003a7098__generated,
        a_c_stream_man_update
    );

    #[test]
    fn c_stream_man_update_boundary() {
        const ENTRY: u32 = 0x003a_7098;
        fakes::boundary(old_update, new_update, 110, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let scenario = seed % 11;
            fill(c, &mut r, OBJ, 0x100 / 4);
            let this_full = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A0][0] = this_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            put32(c, OBJ + CACHE, 0xdead_0000u32 | ((seed as u32) & 0xff));
            put32(c, OBJ + FILE, 0x9000_0010u32 | ((seed as u32) & 0xff0));
            put32(
                c,
                OBJ + DECOMP_BUF,
                0x8000_0040u32 | ((seed as u32) & 0xff0),
            );
            put32(c, OBJ + ACTIVE, if scenario == 0 { 0 } else { 1 });
            put32(c, OBJ + HULL, 0x8000_0001u32 | ((seed as u32) & 0xfe));
            put32(c, OBJ + RETRY, 0);
            put32(c, OBJ + LEFT, r.next_u32());
            put32(c, OBJ + CURSOR, r.next_u32());
            put32(c, OBJ + REMAINING, r.next_u32());
            put32(c, OBJ + INTERVAL, (2.0f32).to_bits());
            put32(c, OBJ + WAIT, (1.0f32).to_bits());
            put32(c, OBJ + LAST_TICK, 0);
            put32(c, OBJ + THROTTLED, 0);
            put32(c, GAME_GP + GP_CLOCK, CLOCK);
            put32(c, CLOCK + CLOCK_TICKS, 10);
            put32(c, CLOCK + CLOCK_PERIOD, 50);
            put32(c, CHUNK1 + 4, 8);
            put32(c, CHUNK2 + 4, 0x28);
            let chunk1 = 0xdead_beef_0000_0000u64 | CHUNK1 as u64;
            let chunk2 = 0xffff_ffff_0000_0000u64 | CHUNK2 as u64;
            match scenario {
                0 => {}
                1 => {
                    script_reset(c, SCR_GET_CHUNK, &[0]);
                    script_reset(c, SCR_IDLE, &[0]);
                }
                2 => {
                    put32(c, OBJ + RETRY, 1);
                    script_reset(c, SCR_PARSE_UPDATE, &[0]);
                }
                3 => {
                    put32(c, OBJ + RETRY, 1);
                    script_reset(c, SCR_PARSE_UPDATE, &[1u64 << 32]);
                    script_reset(c, SCR_GET_CHUNK, &[0]);
                    script_reset(c, SCR_IDLE, &[0]);
                }
                4 => {
                    put32(c, OBJ + THROTTLED, 1);
                    put32(c, OBJ + LAST_TICK, 10);
                    put32(c, CLOCK + CLOCK_TICKS, 10);
                    put32(c, OBJ + WAIT, (2.0f32).to_bits());
                }
                5 => {
                    put32(c, OBJ + THROTTLED, 1);
                    put32(c, OBJ + LAST_TICK, 10);
                    put32(c, CLOCK + CLOCK_TICKS, 8);
                    put32(c, OBJ + WAIT, (0.5f32).to_bits());
                }
                6 => {
                    put32(c, OBJ + THROTTLED, 1);
                    put32(c, OBJ + LAST_TICK, 10);
                    put32(c, CLOCK + CLOCK_TICKS, 12);
                    put32(c, OBJ + WAIT, (0.5f32).to_bits());
                    script_reset(c, SCR_GET_CHUNK, &[chunk1]);
                    script_reset(c, SCR_DECOMP, &[0x1234_5678_0000_0040]);
                    script_reset(c, SCR_PARSE_UPDATE, &[1]);
                    script_reset(c, SCR_IDLE, &[1u64 << 40]);
                }
                7 => {
                    script_reset(c, SCR_GET_CHUNK, &[chunk1, chunk2, 0]);
                    script_reset(
                        c,
                        SCR_DECOMP,
                        &[0x1111_0000_0000_0010, 0x2222_0000_0000_0020],
                    );
                    script_reset(c, SCR_PARSE_UPDATE, &[1, 1]);
                    script_reset(c, SCR_IDLE, &[0]);
                }
                8 => {
                    script_reset(c, SCR_GET_CHUNK, &[chunk1]);
                    script_reset(c, SCR_DECOMP, &[0x5555_0000_0000_0008]);
                    script_reset(c, SCR_PARSE_UPDATE, &[0]);
                }
                9 => {
                    script_reset(c, SCR_GET_CHUNK, &[chunk1, 0]);
                    script_reset(c, SCR_DECOMP, &[0x6666_0000_0000_0004]);
                    script_reset(c, SCR_PARSE_UPDATE, &[1u64 << 32]);
                    script_reset(c, SCR_IDLE, &[0]);
                }
                _ => {
                    put32(c, OBJ + THROTTLED, 1);
                    put32(c, OBJ + LAST_TICK, 10);
                    put32(c, CLOCK + CLOCK_TICKS, 12);
                    put32(c, OBJ + WAIT, (0.5f32).to_bits());
                    script_reset(c, SCR_GET_CHUNK, &[0]);
                    script_reset(c, SCR_IDLE, &[0]);
                }
            }
        });
    }

    // --- cStreamMan_Decompress. ----------------------------------------------------------------
    // Straight line: a0 is replaced by a3, a1/a2/a3 are forwarded in their lanes, and the whole
    // 64-bit EAC_Unpack result is returned.

    pair_u64!(
        old_decompress,
        new_decompress,
        ssx3_ee::s13::f_003a7218__generated,
        a_cstream_man_decompress
    );

    #[test]
    fn cstream_man_decompress_boundary() {
        const ENTRY: u32 = 0x003a_7218;
        fakes::boundary(old_decompress, new_decompress, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            c.bus.write64(CFG_EAC_RET, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cStreamMan_ParseChunks. ---------------------------------------------------------------
    // Branches reached: outer count >= 8, 1..7 with size 0, 1..7 with size nonzero, zero and
    // negative counts; whole 8-byte header; split partial header 3/7/8 bytes; alloc answers -1
    // (retry and header paths), 0 and whole nonzero blocks (including high-only); copying
    // memcpy with size remaining and size reaching zero (complete resolve); skipping with
    // empty resolve, size-remaining skip and c4 pre-set skip resolve; retry with count 0 and
    // count 8; chunk in progress with copying and skipping; multi-chunk remaining loop;
    // trailing partial copy loop and negative/zero trailing. Alloc/Resolve/memcpy fakes journal
    // all five/five/three arguments including t0 and whole lanes; their memory-copy side effect
    // is not part of this fixture (distinct destinations).

    pair_u64!(
        old_parse_chunks,
        new_parse_chunks,
        ssx3_ee::s13::f_003a7238__generated,
        a_cstreamman_parse_chunks
    );

    fn make_header(id: u8, size: u32, key: u32) -> [u8; 8] {
        let s = size.to_le_bytes();
        let k = key.to_le_bytes();
        [id, s[0], s[1], s[2], k[0], k[1], k[2], k[3]]
    }

    #[test]
    fn cstreamman_parse_chunks_boundary() {
        const ENTRY: u32 = PARSE_ENTRY;
        fakes::boundary(old_parse_chunks, new_parse_chunks, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let scenario = seed % 16;
            let variant = (seed / 16) % 4;
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(c, OBJ + CACHE, 0xdead_0000);
            put32(c, OBJ + HULL, 0x8000_0001);
            put32(c, OBJ + ID, 0x8000_0077);
            put32(c, OBJ + KEY, 0xfedc_ba98);
            let block_ptrs = [
                0xdead_beef_0000_0000u64 | DEST_BUF as u64,
                1u64 << 32,
                0xffff_ffff_0000_0000u64 | DEST_BUF as u64,
                0x10u64,
            ];
            let block = block_ptrs[variant as usize];
            let mut bytes: Vec<u8> = Vec::new();
            let mut alloc_script: Vec<u64> = Vec::new();
            let mut partial: u32 = 0;
            let mut partial_prefix: Vec<u8> = Vec::new();
            let mut retry: u32 = 0;
            let mut size_field: u32 = 0;
            let mut remaining: u32 = 1;
            let mut empty_resolve: u32 = 0;
            let mut copying: u32 = 0;
            let mut dest: u32 = DEST_BUF;
            let mut allocation: u32 = 0;
            let mut count_word: Option<u32> = None;
            match scenario {
                0 => {
                    let h = make_header(1, 4, 0x9123_4567);
                    bytes.extend_from_slice(&h);
                    bytes.extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
                    alloc_script.push(block);
                }
                1 => {
                    let h = make_header(2, 0, 0x1122_3344);
                    bytes.extend_from_slice(&h);
                    bytes.extend_from_slice(&[1, 2, 3, 4]);
                    alloc_script.push(0);
                }
                2 => {
                    let h = make_header(3, 4, 0x2233_4455);
                    bytes.extend_from_slice(&h);
                    bytes.extend_from_slice(&[5, 6, 7, 8]);
                    alloc_script.push(0);
                }
                3 => {
                    let h = make_header(4, 8, 0x3344_5566);
                    bytes.extend_from_slice(&h);
                    bytes.extend_from_slice(&[9, 10, 11, 12]);
                    alloc_script.push(0);
                    empty_resolve = 1;
                }
                4 => {
                    let h = make_header(5, 4, 0x4455_6677);
                    partial = 3;
                    partial_prefix.extend_from_slice(&h[0..3]);
                    bytes.extend_from_slice(&h[3..8]);
                    bytes.extend_from_slice(&[0x21, 0x22, 0x23, 0x24]);
                    alloc_script.push(block);
                }
                5 => {
                    let h = make_header(6, 8, 0xd566_7788);
                    partial = 7;
                    partial_prefix.extend_from_slice(&h[0..7]);
                    bytes.extend_from_slice(&h[7..8]);
                    bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
                    alloc_script.push(block);
                }
                6 => {
                    let h = make_header(7, 0, 0x6677_8899);
                    partial = 8;
                    partial_prefix.extend_from_slice(&h[0..8]);
                    bytes.extend_from_slice(&[0xaa; 8]);
                    alloc_script.push(0);
                }
                7 => {
                    retry = 1;
                    size_field = 8;
                    alloc_script.push(u64::MAX);
                }
                8 => {
                    retry = 1;
                    size_field = 8;
                    alloc_script.push(0);
                }
                9 => {
                    retry = 1;
                    size_field = 8;
                    alloc_script.push(block);
                }
                10 => {
                    retry = 1;
                    size_field = 4;
                    bytes.extend_from_slice(&[0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38]);
                    alloc_script.push(block);
                }
                11 => {
                    size_field = 8;
                    remaining = 2;
                    copying = (variant & 1) as u32;
                    dest = DEST_BUF;
                    allocation = 0x1111_1111;
                    bytes.extend_from_slice(&[0x41, 0x42, 0x43, 0x44]);
                }
                12 => {
                    let count = 3 + variant;
                    bytes.extend((0..count).map(|i| 0x50 + i as u8));
                    count_word = Some(count);
                }
                13 => {
                    count_word = Some(0xffff_ffff);
                }
                14 => {
                    let h = make_header(8, 4, 0x7788_99aa);
                    bytes.extend_from_slice(&h);
                    bytes.extend_from_slice(&[0x61, 0x62, 0x63, 0x64]);
                    alloc_script.push(u64::MAX);
                }
                _ => {
                    let h = make_header(9, 4, 0x8899_aabb);
                    bytes.extend_from_slice(&h);
                    bytes.extend_from_slice(&[0x71, 0x72, 0x73, 0x74]);
                    alloc_script.push(0);
                    empty_resolve = 1;
                }
            }
            for (i, &b) in bytes.iter().enumerate() {
                c.bus.write8(STREAM + i as u32, b);
            }
            for (i, &b) in partial_prefix.iter().enumerate() {
                c.bus.write8(OBJ + PARTIAL_BUF + i as u32, b);
            }
            put32(c, OBJ + PARTIAL, partial);
            put32(c, OBJ + RETRY, retry);
            put32(c, OBJ + SIZE, size_field);
            put32(c, OBJ + REMAINING, remaining);
            put32(c, OBJ + EMPTY_RESOLVE, empty_resolve);
            put32(c, OBJ + COPYING, copying);
            put32(c, OBJ + DEST, dest);
            put32(c, OBJ + ALLOCATION, allocation);
            put32(c, COUNT_VAR, count_word.unwrap_or(bytes.len() as u32));
            put32(c, DATA_VAR, STREAM);
            script_reset(c, SCR_ALLOC, &alloc_script);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | COUNT_VAR as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | DATA_VAR as u64;
        });
    }

    // --- cStreamMan_ctor. ----------------------------------------------------------------------
    // Branches: buffer size min below and above 0x80000, negative and wrapped sums; whole
    // buffer pointer returned by operator_new forwarded as a3 and its low word stored; five-arg
    // StreamFile_Create including t0 size; whole incoming self returned.

    pair_u64!(
        old_ctor,
        new_ctor,
        ssx3_ee::s13::f_003a6d50__generated,
        a_c_stream_man_ctor
    );

    #[test]
    fn c_stream_man_ctor_boundary() {
        const ENTRY: u32 = 0x003a_6d50;
        fakes::boundary(old_ctor, new_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x100 / 4);
            let calc = match seed % 6 {
                0 => 0x100u64,
                1 => 0x2_0000u64,
                2 => 0x0000_0001_0000_0100u64,
                3 => 0x0000_0000_ffff_ffffu64,
                4 => 0x0000_0000_7fff_ffffu64,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_CALC_RET, calc);
            let buf1 = full64(&mut r);
            let buf2 = full64(&mut r);
            script_reset(c, SCR_NEW, &[buf1, buf2]);
            c.bus.write64(CFG_CREATE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cStreamMan_Cancel. --------------------------------------------------------------------
    // Branches: inactive (no call, no stores); active (cancel call with sign-extended file and
    // request, then active 0 / hull -1); whole incoming self high bits ignored.

    pair_void!(
        old_cancel,
        new_cancel,
        ssx3_ee::s13::f_003a7010__generated,
        a_stream_man_cancel
    );

    #[test]
    fn stream_man_cancel_boundary() {
        const ENTRY: u32 = 0x003a_7010;
        fakes::boundary(old_cancel, new_cancel, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, OBJ, 0x100 / 4);
            let active = if seed % 2 == 0 {
                0u32
            } else if seed % 8 == 3 {
                0x8000_0000
            } else {
                1 | ((seed as u32) & 0x70)
            };
            put32(c, OBJ + ACTIVE, active);
            put32(c, OBJ + FILE, 0x9000_0000u32 | ((seed as u32) & 0xff));
            put32(c, OBJ + REQUEST_ID, 0xd000_0000u32 | (r.next_u32() & 0xff));
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
