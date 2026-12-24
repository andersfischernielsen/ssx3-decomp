//! `wscriptcache_9` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-wscriptcache-9`): the RCMP AV player's initialization, start, frame clock,
//! chunk pump and stream callback.
//!
//! The `RCMP_AV_PLAYER` record stays in guest RAM at its real layout (`+0x00` audio, `+0x04`/
//! `+0x08` allocator results, `+0x0c`/`+0x10` source arguments, `+0x14` has-audio, `+0x18`
//! source type, `+0x1c` sound flag, `+0x20`/`+0x28` async size/done words, `+0x24`/`+0x2c` async
//! handles, `+0x30`/`+0x34` stream handles, `+0x38`/`+0x3c` queue results, `+0x40` clock base,
//! `+0x44` frame threshold, `+0x48` scaled presentation time, `+0x4c` clock offset, `+0x50` last
//! observed position, `+0x54` sound-enabled flag, `+0x58` drift, `+0x5c` timer, `+0x60` callback
//! context, `+0x64` decoder, `+0x70` subtitles, `+0x74` current frame), reached through the named
//! offsets below. Calls into code that is still register-level stay `call_full` calls by address
//! with whole 64-bit argument lanes, so the call logs match the generated twins'. The allocator
//! singleton `D_00509430` (`0x0050_9430` alloc entry, `0x0050_9434` free/can-alloc word, `0x0050_9438`
//! flags) is read at its original address before each call, as the old bodies do.
//!
//! `AV_Player_Start` (0x003ae450) and `AV_Player_GetTimeMs` (0x003ae9a0) keep no guest frame:
//! the async results and the sound stream's status and request records come back by value
//! (`ssx3_game_sys::ea_stream_file::async_file_get_result_value`,
//! `ssx3_game_sys::sndstrm::{get_status_value, get_request_status_value}`, reached through the
//! [`PlayerQueries`] seam so the boundary tests can answer them from the fixture), and the
//! decoder callback key is four Rust words (what `RCMP_MakeCallbacks` stores) written into a
//! 16-byte buffer that is lent to the one `RCMP_DECODER_ctor` call. `RCMP_DECODER_GetChunk`
//! (0x003b06b0, moved here from `wscriptcache_2`) calls the read callback it was given through
//! the typed core of `AV_Player_GetChunkCallback` (the only callback `AV_Player_Start` installs)
//! and keeps the chunk it answers as a Rust value; any other callback halts with a message.
//!
//! Floats: `AV_Player_IsFrameDue` converts the unsigned 32-bit sum and threshold through the
//! old halving/doubling `cvt.s.w` sequence (`FpuF32::from_i32`, `add.s`, `mul.s`) and compares
//! with the PS2 total order (`abi::c_lt_s`); the product is stored at `+0x48` before the
//! comparison. Not reproduced on purpose: cycle charges, guest stack frames and saved registers
//! stale argument lanes for callees that ignore them, the
//! dead stack local the plain-chunk `AV_Player_OnChunk` path stores before releasing its chunk,
//! the old V0 of the void `AV_Player_Init` path that does no type dispatch, and FPU/register
//! leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::ea_stream_file::async_file_get_result_value;
use ssx3_game_sys::sndstrm::{
    get_request_status_value, get_status_value, RequestStatus, StreamStatus,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SND_IS_INITIALIZED: u32 = 0x003b_5440;
const EA_MEM_SET: u32 = 0x003e_6448;
const EA_ASSERT_NOT_BUSY: u32 = 0x003e_62b0;
const STREAM_FILE_CREATE: u32 = 0x003e_06d8;
const STREAM_FILE_SET_PRIORITY: u32 = 0x003e_0ad8;
const STREAM_FILE_SET_CHANNEL_FILTER: u32 = 0x003e_0948;
const STREAM_FILE_GET_CHANNEL: u32 = 0x003e_0bf8;
const STREAM_FILE_QUEUE_RANGE: u32 = 0x003e_0c88;
const STREAM_FILE_QUEUE_FILE: u32 = 0x003e_0d80;
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;
const AV_PLAYER_GET_TIME_MS: u32 = 0x003a_e9a0;
const RCMP_DECODER_GET_FRAME_RATE: u32 = 0x003b_05c0;
const STREAM_FILE_GET_CHUNK: u32 = 0x003e_12e0;
const EA_TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
const AV_CHUNK_INIT: u32 = 0x003b_0720;
const RCMP_IS_MPEG_CHUNK_TAG: u32 = 0x003b_11f0;
const PS2_SONY_CODEC_INTERNAL_CREATE: u32 = 0x003b_11a0;
const RCMP_DECODER_SET_CODEC: u32 = 0x003b_04f8;
const RCMP_DECODER_RELEASE_CODEC: u32 = 0x003b_0538;
const STREAM_FILE_RELEASE_CHUNK: u32 = 0x003e_13e8;
const STREAM_FILE_IS_IDLE: u32 = 0x003e_1530;
const AV_PLAYER_ON_CHUNK: u32 = 0x003a_ead0;

const AV_AUDIO_INIT: u32 = 0x003a_ed40;
const AV_AUDIO_START: u32 = 0x003a_eef8;
const AV_PLAYER_SET_RATE: u32 = 0x003a_e888;
const RCMP_DECODER_CTOR: u32 = 0x003b_0430;
const RCMP_DECODER_DECODE_FRAME: u32 = 0x003b_0600;
const EA_TIMER_GET_TICKS: u32 = 0x003e_4e98;
const EA_TIMER_GET_TICK_RATE: u32 = 0x003e_5008;
const RCMP_AV_MS_TIMER_UPDATE: u32 = 0x0042_e508;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SND_GET_OUTPUT_LATENCY: u32 = 0x003b_5f60;
/// The only read callback `AV_Player_Start` installs (`AV_Player_GetChunkCallback`).
const AV_PLAYER_GET_CHUNK_CALLBACK: u32 = 0x003a_ecb8;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `D_00509430`: the RCMP allocator singleton.
const ALLOC_FN: u32 = 0x0050_9430;
const ALLOC_FREE: u32 = 0x0050_9434;
const ALLOC_FLAGS: u32 = 0x0050_9438;
/// Allocation tags for `AV_Player_Init` / the audio and chunk allocations.
const ALLOC_TAG_STREAM_A: u32 = 0x0049_5218;
const ALLOC_TAG_STREAM_B: u32 = 0x0049_5230;
const ALLOC_TAG_AUDIO: u32 = 0x0049_5210;

/// `RCMP_AV_PLAYER` fields.
const AV_PLAYER_AUDIO: u32 = 0x00;
const AV_PLAYER_ALLOC_A: u32 = 0x04;
const AV_PLAYER_ALLOC_B: u32 = 0x08;
const AV_PLAYER_A1: u32 = 0x0c;
const AV_PLAYER_A4: u32 = 0x10;
const AV_PLAYER_HAS_AUDIO: u32 = 0x14;
const AV_PLAYER_TYPE: u32 = 0x18;
const AV_PLAYER_SND_FLAG: u32 = 0x1c;
const AV_PLAYER_ASYNC_A: u32 = 0x20;
const AV_PLAYER_ASYNC_HANDLE_A: u32 = 0x24;
const AV_PLAYER_ASYNC_B: u32 = 0x28;
const AV_PLAYER_ASYNC_HANDLE_B: u32 = 0x2c;
const AV_PLAYER_STREAM_A: u32 = 0x30;
const AV_PLAYER_STREAM_B: u32 = 0x34;
const AV_PLAYER_FILE_A: u32 = 0x38;
const AV_PLAYER_FILE_B: u32 = 0x3c;
const AV_PLAYER_BASE: u32 = 0x40;
const AV_PLAYER_THRESHOLD: u32 = 0x44;
const AV_PLAYER_PRODUCT: u32 = 0x48;
const AV_PLAYER_TIMER: u32 = 0x5c;
const AV_PLAYER_DECODER: u32 = 0x64;
const AV_PLAYER_SUBTITLES: u32 = 0x70;
const AV_PLAYER_CURR_FRAME: u32 = 0x74;

const AV_PLAYER_OFFSET: u32 = 0x4c;
const AV_PLAYER_LAST: u32 = 0x50;
const AV_PLAYER_ENABLED: u32 = 0x54;
const AV_PLAYER_DRIFT: u32 = 0x58;
const AV_PLAYER_STREAMER: u32 = 0x60;

/// `RCMP_DECODER` codec field (`+0x14`), read by `AV_Player_OnChunk`.
const DECODER_CODEC: u32 = 0x14;
/// `AV_CHUNK` fields written by the MPEG chunk path.
const AV_CHUNK_LINK: u32 = 0x00;
const AV_CHUNK_DATA: u32 = 0x04;
const AV_CHUNK_TAG: u32 = 0x08;

// --- Callback key buffer and timer offsets. ---------------------------------------------------

/// The decoder callback key (`RCMP_CODEC_IDATA`: context, two callbacks, argument).
const KEY_BYTES: u32 = 0x10;
const TIMER_TICKS: u32 = 0x00;
const TIMER_ACCUM: u32 = 0x08;
const TIMER_PERIOD: u32 = 0x10;

/// The loop back-edge head of `AV_Player_OnChunk`.
const ON_CHUNK_LOOP_HEAD: u32 = 0x003a_eb20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a scratch frame of `bytes` bytes below `sp` (the held functions' old frames);
/// `sp` is restored on success and left lowered on an unwind.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// The big-endian four-byte tag at `at`, sign-extended as the old byte assembly leaves it.
fn read_tag(c: &mut Cpu, at: u32) -> u64 {
    let b0 = c.lbu(at) as u32;
    let b1 = c.lbu(at.wrapping_add(1)) as u32;
    let b2 = c.lbu(at.wrapping_add(2)) as u32;
    let b3 = c.lbu(at.wrapping_add(3)) as u32;
    sx((b0 << 24) | (b1 << 16) | (b2 << 8) | b3)
}

/// The little-endian four-byte word at `at`, sign-extended as the old second-tag assembly
/// leaves it (`b7<<24 | b6<<16 | b5<<8 | b4`).
fn read_tag_le(c: &mut Cpu, at: u32) -> u64 {
    let b0 = c.lbu(at) as u32;
    let b1 = c.lbu(at.wrapping_add(1)) as u32;
    let b2 = c.lbu(at.wrapping_add(2)) as u32;
    let b3 = c.lbu(at.wrapping_add(3)) as u32;
    sx((b3 << 24) | (b2 << 16) | (b1 << 8) | b0)
}

/// The old unsigned 32-bit to float conversion: `cvt.s.w` directly when non-negative, otherwise
/// the halving rounding `(x >> 1) | (x & 1)`, conversion, and doubling.
fn u32_to_f32(x: u32) -> FpuF32 {
    if (x as i32) < 0 {
        let half = ((x >> 1) | (x & 1)) as i32;
        let f = FpuF32::from_i32(half);
        f + f
    } else {
        FpuF32::from_i32(x as i32)
    }
}

// --- AV_Player_Init (0x003adec8). --------------------------------------------------------------

/// `void AV_Player_Init(AV_Player* self, int a1, int a2, int a3, int a4, int a5, int a6, int a7,
/// int a8)` (0x3adec8): clear the record, store the constructor arguments and sound flag, then
/// build the stream pair (with audio: two allocator results and two streams; without: one
/// allocator result, one stream and its second channel), set the priorities and filters, and by
/// type queue the async loads (1), ranges (0) or files (2). Returns early after reporting busy
/// when the allocator singleton is absent or has no free entry.
#[allow(clippy::too_many_arguments)]
pub fn av_player_init(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
    a4_full: u64,
    a5_full: u64,
    a6_full: u64,
    a7_full: u64,
    a8_full: u64,
) -> R<()> {
    let me = self_full as u32;

    let snd_init = call_full(c, SND_IS_INITIALIZED, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let snd_flag = if snd_init == 0 { 1 } else { a8_full };
    call_full(c, EA_MEM_SET, [self_full, 0, 0x78, 0, 0, 0, 0, 0])?;

    wr32(c, me.wrapping_add(AV_PLAYER_TYPE), a7_full as u32);
    wr32(c, me.wrapping_add(AV_PLAYER_SND_FLAG), snd_flag as u32);
    wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_A), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_B), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_A), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_B), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_THRESHOLD), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_TIMER), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_DECODER), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_AUDIO), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_SUBTITLES), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_CURR_FRAME), 0);
    wr32(c, me.wrapping_add(AV_PLAYER_A1), a1_full as u32);
    wr32(c, me.wrapping_add(AV_PLAYER_A4), a4_full as u32);

    let alloc_fn = c.lw(ALLOC_FN);
    let can_alloc = if alloc_fn == 0 {
        false
    } else {
        c.lw(ALLOC_FREE) != 0
    };
    if !can_alloc {
        call_full(c, EA_ASSERT_NOT_BUSY, [0, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }

    if a4_full != 0 {
        wr32(c, me.wrapping_add(AV_PLAYER_HAS_AUDIO), 1);

        let flags = c.lw(ALLOC_FLAGS);
        let target = c.lw(ALLOC_FN) as u32;
        let alloc_a = call_full(
            c,
            target,
            [ALLOC_TAG_STREAM_A as u64, a3_full, 0, 0, flags, 0, 0, 0],
        )?;
        wr32(c, me.wrapping_add(AV_PLAYER_ALLOC_A), alloc_a as u32);

        let flags = c.lw(ALLOC_FLAGS);
        let target = c.lw(ALLOC_FN) as u32;
        let alloc_b = call_full(
            c,
            target,
            [ALLOC_TAG_STREAM_B as u64, a6_full, 0, 0, flags, 0, 0, 0],
        )?;
        let block_a = c.lw(me.wrapping_add(AV_PLAYER_ALLOC_A));
        wr32(c, me.wrapping_add(AV_PLAYER_ALLOC_B), alloc_b as u32);
        let stream_a = call_full(c, STREAM_FILE_CREATE, [2, 2, 1, block_a, a3_full, 0, 0, 0])?;
        let block_b = c.lw(me.wrapping_add(AV_PLAYER_ALLOC_B));
        wr32(c, me.wrapping_add(AV_PLAYER_STREAM_A), stream_a as u32);
        let stream_b = call_full(c, STREAM_FILE_CREATE, [2, 2, 1, block_b, a6_full, 0, 0, 0])?;
        wr32(c, me.wrapping_add(AV_PLAYER_STREAM_B), stream_b as u32);

        call_full(
            c,
            STREAM_FILE_SET_PRIORITY,
            [stream_b, 0x98, 0x34, 0, 0, 0, 0, 0],
        )?;
        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        call_full(
            c,
            STREAM_FILE_SET_PRIORITY,
            [stream_a, 0x98, 0x34, 0, 0, 0, 0, 0],
        )?;

        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        call_full(
            c,
            STREAM_FILE_SET_CHANNEL_FILTER,
            [stream_a, 1, 0xff, 0x4d, 1, 0, 0, 0],
        )?;
        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        call_full(
            c,
            STREAM_FILE_SET_CHANNEL_FILTER,
            [stream_a, 2, 0, 0, u64::MAX - 1, 0, 0, 0],
        )?;

        let snd_flag = c.lw(me.wrapping_add(AV_PLAYER_SND_FLAG));
        let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
        if snd_flag != 0 {
            call_full(
                c,
                STREAM_FILE_SET_CHANNEL_FILTER,
                [stream_b, 1, 0xffff, 0x4353, u64::MAX, 0, 0, 0],
            )?;
        } else {
            call_full(
                c,
                STREAM_FILE_SET_CHANNEL_FILTER,
                [stream_b, 1, 0xffff, 0x4353, 1, 0, 0, 0],
            )?;
        }
        let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
        call_full(
            c,
            STREAM_FILE_SET_CHANNEL_FILTER,
            [stream_b, 2, 0, 0, u64::MAX - 1, 0, 0, 0],
        )?;

        let ty = c.lw(me.wrapping_add(AV_PLAYER_TYPE)) as u32;
        if ty == 1 {
            let flags = c.lw(ALLOC_FLAGS);
            let first = call_full(c, ASYNC_FILE_LOAD, [a4_full, flags, 0, 0, 0, 0, 0, 0])?;
            wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_B), first as u32);
            let flags = c.lw(ALLOC_FLAGS);
            let second = call_full(c, ASYNC_FILE_LOAD, [a1_full, flags, 0, 0, 0, 0, 0, 0])?;
            wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_A), second as u32);
        } else if ty == 0 {
            let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
            let r = call_full(
                c,
                STREAM_FILE_QUEUE_RANGE,
                [stream_b, a4_full, 0, 0, 0, 0, 0, 0],
            )?;
            wr32(c, me.wrapping_add(AV_PLAYER_FILE_B), r as u32);
            let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
            let r = call_full(
                c,
                STREAM_FILE_QUEUE_RANGE,
                [stream_a, a1_full, 0, 0, 0, 0, 0, 0],
            )?;
            wr32(c, me.wrapping_add(AV_PLAYER_FILE_A), r as u32);
        } else if ty == 2 {
            let a2 = sx(a2_full as u32);
            let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
            let a1 = c.lw(me.wrapping_add(AV_PLAYER_A1));
            let r = call_full(c, STREAM_FILE_QUEUE_FILE, [stream_a, a1, a2, 0, 0, 0, 0, 0])?;
            wr32(c, me.wrapping_add(AV_PLAYER_FILE_A), r as u32);
            let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
            let a4 = c.lw(me.wrapping_add(AV_PLAYER_A4));
            let r = call_full(
                c,
                STREAM_FILE_QUEUE_FILE,
                [stream_b, a4, a5_full, 0, 0, 0, 0, 0],
            )?;
            wr32(c, me.wrapping_add(AV_PLAYER_FILE_B), r as u32);
        }
    } else {
        wr32(c, me.wrapping_add(AV_PLAYER_HAS_AUDIO), 0);

        let flags = c.lw(ALLOC_FLAGS);
        let target = c.lw(ALLOC_FN) as u32;
        let alloc_a = call_full(
            c,
            target,
            [ALLOC_TAG_STREAM_A as u64, a3_full, 0, 0, flags, 0, 0, 0],
        )?;
        wr32(c, me.wrapping_add(AV_PLAYER_ALLOC_B), 0);
        wr32(c, me.wrapping_add(AV_PLAYER_ALLOC_A), alloc_a as u32);
        let stream_a = call_full(c, STREAM_FILE_CREATE, [2, 3, 2, alloc_a, a3_full, 0, 0, 0])?;
        wr32(c, me.wrapping_add(AV_PLAYER_STREAM_A), stream_a as u32);
        let stream_b = call_full(c, STREAM_FILE_GET_CHANNEL, [stream_a, 2, 0, 0, 0, 0, 0, 0])?;
        wr32(c, me.wrapping_add(AV_PLAYER_STREAM_B), stream_b as u32);

        call_full(
            c,
            STREAM_FILE_SET_PRIORITY,
            [stream_b, 0x98, 0x34, 0, 0, 0, 0, 0],
        )?;
        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        call_full(
            c,
            STREAM_FILE_SET_PRIORITY,
            [stream_a, 0x98, 0x34, 0, 0, 0, 0, 0],
        )?;

        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        call_full(
            c,
            STREAM_FILE_SET_CHANNEL_FILTER,
            [stream_a, 1, 0xff, 0x4d, 1, 0, 0, 0],
        )?;
        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        call_full(
            c,
            STREAM_FILE_SET_CHANNEL_FILTER,
            [stream_a, 3, 0, 0, u64::MAX - 1, 0, 0, 0],
        )?;

        let snd_flag = c.lw(me.wrapping_add(AV_PLAYER_SND_FLAG));
        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        if snd_flag != 0 {
            call_full(
                c,
                STREAM_FILE_SET_CHANNEL_FILTER,
                [stream_a, 2, 0xffff, 0x4353, u64::MAX, 0, 0, 0],
            )?;
        } else {
            call_full(
                c,
                STREAM_FILE_SET_CHANNEL_FILTER,
                [stream_a, 2, 0xffff, 0x4353, 2, 0, 0, 0],
            )?;
        }

        let ty = c.lw(me.wrapping_add(AV_PLAYER_TYPE)) as u32;
        if ty == 1 {
            let flags = c.lw(ALLOC_FLAGS);
            let r = call_full(c, ASYNC_FILE_LOAD, [a1_full, flags, 0, 0, 0, 0, 0, 0])?;
            wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_A), r as u32);
        } else if ty == 0 {
            let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
            let r = call_full(
                c,
                STREAM_FILE_QUEUE_RANGE,
                [stream_a, a1_full, 0, 0, 0, 0, 0, 0],
            )?;
            wr32(c, me.wrapping_add(AV_PLAYER_FILE_A), r as u32);
        } else if ty == 2 {
            let a2 = sx(a2_full as u32);
            let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
            let a1 = c.lw(me.wrapping_add(AV_PLAYER_A1));
            let r = call_full(c, STREAM_FILE_QUEUE_FILE, [stream_a, a1, a2, 0, 0, 0, 0, 0])?;
            wr32(c, me.wrapping_add(AV_PLAYER_FILE_A), r as u32);
        }
    }
    Ok(())
}

// --- The file and sound queries of Start and GetTimeMs. ----------------------------------------

/// What `AV_Player_Start` and `AV_Player_GetTimeMs` ask the async file layer and the sound
/// streams, by value. The installed answers are the owned cores of `ssx3-game-sys`
/// ([`Real`]); the boundary tests answer from the fixture.
pub(crate) trait PlayerQueries {
    /// `AsyncFile_GetResult(handle)`: the data pointer and byte count, or `None` for a handle the
    /// file layer does not know (or a request cancelled before the call).
    fn async_result(&mut self, c: &mut Cpu, handle: u64) -> R<Option<(u32, u32)>>;
    /// `SNDSTRM_GetStatus(id)` under the sound lock.
    fn stream_status(&mut self, c: &mut Cpu, id: u64) -> R<StreamStatus>;
    /// `SNDSTRM_GetRequestStatus(handle)` under the sound lock.
    fn request_status(&mut self, c: &mut Cpu, handle: u64) -> R<RequestStatus>;
}

struct Real;

impl PlayerQueries for Real {
    fn async_result(&mut self, c: &mut Cpu, handle: u64) -> R<Option<(u32, u32)>> {
        Ok(async_file_get_result_value(c, handle)?
            .read
            .map(|r| (r.data, r.bytes)))
    }

    fn stream_status(&mut self, c: &mut Cpu, id: u64) -> R<StreamStatus> {
        get_status_value(c, id as u32)
    }

    fn request_status(&mut self, c: &mut Cpu, handle: u64) -> R<RequestStatus> {
        get_request_status_value(c, handle as u32)
    }
}

/// The async layer answered for a handle it does not know: the old body went on with whatever
/// its private frame held; stop with a message instead.
fn unknown_async_request(c: &mut Cpu, pc: u32) {
    (c.hooks.fatal)(
        c,
        pc,
        "AV_Player_Start: AsyncFile_GetResult for an unknown request",
    );
}

// --- AV_Player_Start (0x003ae450). -------------------------------------------------------------

/// `int AV_Player_Start(AV_Player* self, int a1, int a2)` (0x3ae450): set both stream priorities,
/// resolve pending async reads into queued files, create the audio object when the sound flag is
/// clear, make the decoder callbacks and decoder, decode the first frame, start the millisecond
/// timer and set the playback rate. Returns the first decoded frame number at `+0x74`.
pub fn av_player_start(c: &mut Cpu, self_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    av_player_start_with(c, self_full, a1_full, a2_full, &mut Real)
}

pub(crate) fn av_player_start_with(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
    q: &mut impl PlayerQueries,
) -> R<u64> {
    let me = self_full as u32;
    let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
    call_full(
        c,
        STREAM_FILE_SET_PRIORITY,
        [stream_b, 0x97, 0x33, 0, 0, 0, 0, 0],
    )?;
    let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
    call_full(
        c,
        STREAM_FILE_SET_PRIORITY,
        [stream_a, 0x97, 0x33, 0, 0, 0, 0, 0],
    )?;

    let mut handle = c.lw(me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_A));
    if handle == 0 {
        handle = c.lw(me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_B));
    } else {
        let Some((data, size)) = q.async_result(c, handle)? else {
            unknown_async_request(c, 0x003a_e450);
            return Ok(0);
        };
        wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_A), data);
        let stream_a = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
        let data = c.lw(me.wrapping_add(AV_PLAYER_ASYNC_A));
        let r = call_full(
            c,
            STREAM_FILE_QUEUE_FILE,
            [stream_a, data, sx(size), 0, 0, 0, 0, 0],
        )?;
        wr32(c, me.wrapping_add(AV_PLAYER_FILE_A), r as u32);
        handle = c.lw(me.wrapping_add(AV_PLAYER_ASYNC_HANDLE_B));
    }

    let mut v0;
    if handle == 0 {
        v0 = c.lw(me.wrapping_add(AV_PLAYER_HAS_AUDIO));
    } else {
        let Some((data, size)) = q.async_result(c, handle)? else {
            unknown_async_request(c, 0x003a_e450);
            return Ok(0);
        };
        wr32(c, me.wrapping_add(AV_PLAYER_ASYNC_B), data);
        let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
        let data = c.lw(me.wrapping_add(AV_PLAYER_ASYNC_B));
        let r = call_full(
            c,
            STREAM_FILE_QUEUE_FILE,
            [stream_b, data, sx(size), 0, 0, 0, 0, 0],
        )?;
        wr32(c, me.wrapping_add(AV_PLAYER_FILE_B), r as u32);
        v0 = c.lw(me.wrapping_add(AV_PLAYER_HAS_AUDIO));
    }

    if v0 != 0 {
        v0 = c.lw(me.wrapping_add(AV_PLAYER_SND_FLAG));
    } else {
        v0 = c.lw(me.wrapping_add(AV_PLAYER_FILE_A));
        wr32(c, me.wrapping_add(AV_PLAYER_FILE_B), v0 as u32);
        v0 = c.lw(me.wrapping_add(AV_PLAYER_SND_FLAG));
    }

    if v0 != 0 {
        wr32(c, me.wrapping_add(AV_PLAYER_ENABLED), 0);
    } else {
        let flags = c.lw(ALLOC_FLAGS);
        let target = c.lw(ALLOC_FN) as u32;
        let audio_mem = call_full(
            c,
            target,
            [ALLOC_TAG_AUDIO as u64, 0x14, 0, 0, flags, 0, 0, 0],
        )?;
        let stream_b = c.lw(me.wrapping_add(AV_PLAYER_STREAM_B));
        let file_b = c.lw(me.wrapping_add(AV_PLAYER_FILE_B));
        let audio = call_full(
            c,
            AV_AUDIO_INIT,
            [audio_mem, stream_b, file_b, 0, 0, 0, 0, 0],
        )?;
        wr32(c, me.wrapping_add(AV_PLAYER_AUDIO), audio as u32);
        let word = c.lw((audio as u32).wrapping_add(0x0c));
        let enabled = (((word as u32) >> 31) == 0) as u64;
        wr32(c, me.wrapping_add(AV_PLAYER_ENABLED), enabled as u32);
    }

    wr32(c, me.wrapping_add(AV_PLAYER_DECODER), 0);

    let mut callbacks = 0u64;
    if c.lw(ALLOC_FN) != 0 {
        let free = c.lw(ALLOC_FREE);
        callbacks = (0u64 < free) as u64;
    }
    if callbacks != 0 {
        wr32(c, me.wrapping_add(AV_PLAYER_STREAMER), self_full as u32);
        // `RCMP_MakeCallbacks(key, context, get_chunk, release_chunk, a1)` stores its four
        // arguments in this order.
        let key = [
            me.wrapping_add(AV_PLAYER_STREAMER),
            AV_PLAYER_GET_CHUNK_CALLBACK,
            0x003a_ed20,
            a1_full as u32,
        ];
        let flags = c.lw(ALLOC_FLAGS);
        let target = c.lw(ALLOC_FN) as u32;
        let decoder_mem = call_full(
            c,
            target,
            [ALLOC_TAG_AUDIO as u64, 0x1c, 0, 0, flags, 0, 0, 0],
        )?;
        let decoder = with_frame(c, KEY_BYTES, |c, buffer| {
            for (i, word) in key.into_iter().enumerate() {
                wr32(c, buffer.wrapping_add(4 * i as u32), word);
            }
            call_full(
                c,
                RCMP_DECODER_CTOR,
                [decoder_mem, sx(buffer), 0, 0, 0, 0, 0, 0],
            )
        })?;
        wr32(c, me.wrapping_add(AV_PLAYER_DECODER), decoder as u32);
    }

    let decoder = c.lw(me.wrapping_add(AV_PLAYER_DECODER));
    let frame_number = call_full(c, RCMP_DECODER_DECODE_FRAME, [decoder, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(
        c,
        me.wrapping_add(AV_PLAYER_CURR_FRAME),
        frame_number as u32,
    );

    let flags = c.lw(ALLOC_FLAGS);
    let target = c.lw(ALLOC_FN) as u32;
    let timer = call_full(
        c,
        target,
        [ALLOC_TAG_AUDIO as u64, 0x18, 0, 0, flags, 0, 0, 0],
    )?;
    let timer_addr = timer as u32;
    c.sd(timer_addr.wrapping_add(TIMER_ACCUM), 0);
    let ticks = call_full(c, EA_TIMER_GET_TICKS, [0, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, timer_addr.wrapping_add(TIMER_TICKS), ticks as u32);
    wr32(c, timer_addr.wrapping_add(TIMER_PERIOD), 0x1000);
    wr32(c, me.wrapping_add(AV_PLAYER_TIMER), timer as u32);
    call_full(c, RCMP_AV_MS_TIMER_UPDATE, [timer, 0, 0, 0, 0, 0, 0, 0])?;
    let tick_rate = call_full(c, EA_TIMER_GET_TICK_RATE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let accum = c.ld(timer_addr.wrapping_add(TIMER_ACCUM));

    let audio = c.lw(me.wrapping_add(AV_PLAYER_AUDIO));
    let mut v = accum << 5;
    wr32(c, me.wrapping_add(AV_PLAYER_BASE), a2_full as u32);
    v = v.wrapping_sub(accum);
    wr32(c, me.wrapping_add(AV_PLAYER_LAST), 0);
    v = v << 2;
    wr32(c, me.wrapping_add(AV_PLAYER_DRIFT), 0);
    v = v.wrapping_add(accum);
    v = v << 35;
    v = ((v as i64) >> 32) as u64;
    let (quot, _) = crate::abi::divu(c, v as u32, tick_rate as u32);
    wr32(c, me.wrapping_add(AV_PLAYER_OFFSET), quot);

    if audio != 0 {
        call_full(c, AV_AUDIO_START, [audio, 0, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, AV_PLAYER_SET_RATE, [self_full, 0x1000, 0, 0, 0, 0, 0, 0])?;
    Ok(c.lw(me.wrapping_add(AV_PLAYER_CURR_FRAME)))
}

// --- AV_Player_IsFrameDue (0x003ae780). --------------------------------------------------------

/// `int AV_Player_IsFrameDue(AV_Player* this)` (0x3ae780): media time plus the base at `+0x40`
/// scaled by 0.001 and the codec frame rate is stored at `+0x48`; returns 0 while it is below the
/// threshold at `+0x44` plus 1.0, else 1.
pub fn av_player_is_frame_due(c: &mut Cpu, this_full: u64) -> R<u64> {
    let me = this_full as u32;
    let time_full = call_full(c, AV_PLAYER_GET_TIME_MS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let decoder = c.lw(me.wrapping_add(AV_PLAYER_DECODER));
    let _ = call_full(
        c,
        RCMP_DECODER_GET_FRAME_RATE,
        [decoder, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let rate = FpuF32(c.f[0]);

    let base = rd32(c, me.wrapping_add(AV_PLAYER_BASE));
    let sum = (time_full as u32).wrapping_add(base);
    let sum_f = u32_to_f32(sum);
    let scaled = (sum_f * FpuF32(0x3a83_126f)) * rate;
    let threshold = rd32(c, me.wrapping_add(AV_PLAYER_THRESHOLD));
    wr32(c, me.wrapping_add(AV_PLAYER_PRODUCT), scaled.0);
    let threshold_f = u32_to_f32(threshold);
    let limit = threshold_f + FpuF32::ONE;
    let below = crate::abi::c_lt_s(c, scaled, limit);
    Ok(if below { 0 } else { 1 })
}

// --- AV_Player_GetTimeMs (0x003ae9a0). ---------------------------------------------------------

/// `int AV_Player_GetTimeMs(AV_Player* this)` (0x3ae9a0): milliseconds from the timer accumulator
/// (`accum * 1000 / tick_rate`, low 32 bits) minus the drift offset; when enabled, sample the
/// stream and request status under the sound lock, fold the output-latency-corrected position
/// error into the drift and, past 264 ms, subtract an eighth of the drift from the offset.
pub fn av_player_get_time_ms(c: &mut Cpu, this_full: u64) -> R<u64> {
    av_player_get_time_ms_with(c, this_full, &mut Real)
}

pub(crate) fn av_player_get_time_ms_with(
    c: &mut Cpu,
    this_full: u64,
    q: &mut impl PlayerQueries,
) -> R<u64> {
    let me = this_full as u32;
    let timer = c.lw(me.wrapping_add(AV_PLAYER_TIMER));
    call_full(c, RCMP_AV_MS_TIMER_UPDATE, [timer, 0, 0, 0, 0, 0, 0, 0])?;
    let tick_rate = call_full(c, EA_TIMER_GET_TICK_RATE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let accum = c.ld((timer as u32).wrapping_add(TIMER_ACCUM));
    let mut v = accum << 5;
    v = v.wrapping_sub(accum);
    v = v << 2;
    v = v.wrapping_add(accum);
    v = v << 35;
    v = ((v as i64) >> 32) as u64;
    let (quot, _) = crate::abi::divu(c, v as u32, tick_rate as u32);
    let s2 = sx(quot);
    let offset = c.lw(me.wrapping_add(AV_PLAYER_OFFSET));
    let mut s0 = sx((s2 as u32).wrapping_sub(offset as u32));
    let enabled = c.lw(me.wrapping_add(AV_PLAYER_ENABLED));
    if enabled != 0 {
        call_full(c, SND_LOCK, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let owner = c.lw(me);
        let id = c.lw((owner as u32).wrapping_add(0x0c));
        let status = q.stream_status(c, id)?;
        // The record's second word is the current request's handle.
        let status_field = sx(status.request_handle);
        let request = q.request_status(c, status_field)?;
        call_full(c, SND_UNLOCK, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let latency = call_full(c, SND_GET_OUTPUT_LATENCY, [0, 0, 0, 0, 0, 0, 0, 0])?;
        // The request record's second word is the position in milliseconds.
        let request_field = sx(request.position_ms);
        let last = c.lw(me.wrapping_add(AV_PLAYER_LAST));
        let d = sx((request_field as u32).wrapping_sub(latency as u32));
        let behind = (last as i64) < (d as i64);
        let a1 = sx((d as u32).wrapping_sub(s0 as u32));
        if behind {
            let drift = c.lw(me.wrapping_add(AV_PLAYER_DRIFT));
            wr32(c, me.wrapping_add(AV_PLAYER_LAST), d as u32);
            let nonneg = -1i64 < (drift as i64);
            let mut v = sx((drift as u32).wrapping_add(7));
            if nonneg {
                v = drift;
            }
            let octant = sx(((v as u32 as i32) >> 3) as u32);
            let mut new_drift = sx((drift as u32).wrapping_sub(octant as u32));
            new_drift = sx((new_drift as u32).wrapping_add(a1 as u32));
            let mut abs_v = sx(0u32.wrapping_sub(new_drift as u32));
            if (abs_v as i64) < (new_drift as i64) {
                abs_v = new_drift;
            }
            let settled = (abs_v as i64) < 265;
            wr32(c, me.wrapping_add(AV_PLAYER_DRIFT), new_drift as u32);
            if !settled {
                let nonneg2 = -1i64 < (new_drift as i64);
                let mut v1 = sx((new_drift as u32).wrapping_add(7));
                if nonneg2 {
                    v1 = new_drift;
                }
                wr32(c, me.wrapping_add(AV_PLAYER_DRIFT), 0);
                let offset = c.lw(me.wrapping_add(AV_PLAYER_OFFSET));
                let step = sx(((v1 as u32 as i32) >> 3) as u32);
                let new_offset = sx((offset as u32).wrapping_sub(step as u32));
                wr32(c, me.wrapping_add(AV_PLAYER_OFFSET), new_offset as u32);
                s0 = sx((s2 as u32).wrapping_sub(new_offset as u32));
            }
        }
    }
    Ok(s0)
}

// --- AV_Player_OnChunk (0x003aead0). -----------------------------------------------------------

/// `int AV_Player_OnChunk(AV_Player* this, void* decoder, void** out)` (0x3aead0): poll the stream
/// for a chunk, service timer callbacks, classify the four-byte tag, release plain chunks and loop
/// while the stream is idle, or wrap MPEG chunks in a new `AV_CHUNK` (linking the original chunk,
/// the data pointer and the second tag word) and hand them to the decoder's codec. Returns the
/// live `v0` of each exit: the idle result on the drain paths, the encoded word at `decoder+0x14`
/// when nonzero, the codec-set result when it is 2, or the codec-release result otherwise.
pub fn av_player_on_chunk(c: &mut Cpu, this_full: u64, decoder_full: u64, out_full: u64) -> R<u64> {
    av_player_on_chunk_into(c, this_full, decoder_full, &mut |c, v| {
        wr32(c, out_full as u32, v)
    })
}

/// [`av_player_on_chunk`] with the chunk word it stores through `out` handed to `store` at the
/// same points (first 0, then the new chunk), so a typed caller keeps it as a value.
pub(crate) fn av_player_on_chunk_into(
    c: &mut Cpu,
    this_full: u64,
    decoder_full: u64,
    store: &mut dyn FnMut(&mut Cpu, u32),
) -> R<u64> {
    let me = this_full as u32;
    let decoder = decoder_full as u32;
    let stream = c.lw(me.wrapping_add(AV_PLAYER_STREAM_A));
    store(c, 0);

    let mut mpeg_flag = 0u64;
    loop {
        let chunk_full = call_full(c, STREAM_FILE_GET_CHUNK, [stream, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, EA_TIMER_SERVICE_CALLBACKS, [0, 0, 0, 0, 0, 0, 0, 0])?;
        if chunk_full == 0 {
            let idle = call_full(c, STREAM_FILE_IS_IDLE, [stream, 0, 0, 0, 0, 0, 0, 0])?;
            if idle == 0 {
                if event_due(c) {
                    deliver_event_here(c, ON_CHUNK_LOOP_HEAD);
                }
                continue;
            }
            return Ok(idle);
        }

        let chunk = chunk_full as u32;
        let tag = read_tag(c, chunk);
        let is_mpeg = call_full(c, RCMP_IS_MPEG_CHUNK_TAG, [tag, 0, 0, 0, 0, 0, 0, 0])?;
        if is_mpeg != 0 {
            mpeg_flag = 3;
        }
        if mpeg_flag == 0 {
            call_full(
                c,
                STREAM_FILE_RELEASE_CHUNK,
                [stream, chunk_full, 0, 0, 0, 0, 0, 0],
            )?;
            let idle = call_full(c, STREAM_FILE_IS_IDLE, [stream, 0, 0, 0, 0, 0, 0, 0])?;
            if idle == 0 {
                if event_due(c) {
                    deliver_event_here(c, ON_CHUNK_LOOP_HEAD);
                }
                continue;
            }
            return Ok(idle);
        }

        let flags = c.lw(ALLOC_FLAGS);
        let target = c.lw(ALLOC_FN) as u32;
        let chunk_mem = call_full(
            c,
            target,
            [ALLOC_TAG_AUDIO as u64, 0x0c, 0, 0, flags, 0, 0, 0],
        )?;
        let new_full = call_full(c, AV_CHUNK_INIT, [chunk_mem, 0, 0, 0, 0, 0, 0, 0])?;
        let new = new_full as u32;
        store(c, new_full as u32);
        wr32(c, new.wrapping_add(AV_CHUNK_LINK), chunk_full as u32);
        let second_tag = read_tag_le(c, chunk.wrapping_add(4));
        wr32(c, new.wrapping_add(AV_CHUNK_DATA), chunk.wrapping_add(8));
        wr32(c, new.wrapping_add(AV_CHUNK_TAG), second_tag as u32);

        let encoded = c.lw(decoder.wrapping_add(DECODER_CODEC));
        if encoded != 0 {
            return Ok(encoded);
        }
        if mpeg_flag != 3 {
            return Ok(0);
        }
        let codec = call_full(c, PS2_SONY_CODEC_INTERNAL_CREATE, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let set_result = call_full(
            c,
            RCMP_DECODER_SET_CODEC,
            [decoder_full, codec, new_full, 0, 0, 0, 0, 0],
        )?;
        if set_result == 2 {
            return Ok(set_result);
        }
        return call_full(
            c,
            RCMP_DECODER_RELEASE_CODEC,
            [decoder_full, 0, 0, 0, 0, 0, 0, 0],
        );
    }
}

// --- AV_Player_GetChunkCallback (0x003aecb8). --------------------------------------------------

/// `void AV_Player_GetChunkCallback(AV_Player* this, void* user)` (0x3aecb8): call
/// `AV_Player_OnChunk(*user, this, out, a3)` with the whole incoming lanes and return its `v0`.
pub fn av_player_get_chunk_callback(
    c: &mut Cpu,
    this_full: u64,
    user_full: u64,
    out_full: u64,
    a3_full: u64,
) -> R<u64> {
    let user = c.lw(user_full as u32);
    call_full(
        c,
        AV_PLAYER_ON_CHUNK,
        [user, this_full, out_full, a3_full, 0, 0, 0, 0],
    )
}

// --- RCMP_DECODER_GetChunk (0x003b06b0). -------------------------------------------------------

/// `int RCMP_DECODER_GetChunk(sReq* self)` (0x3b06b0): answer the pending chunk word at `+0`
/// (clearing it) when set, else ask the read callback at `+8` with `(self, self->arg at +4)` for
/// the next chunk and answer what it stores. The callback `AV_Player_Start` installs is
/// `AV_Player_GetChunkCallback`, whose typed core hands the stored word back by value; no
/// other callback exists in the game, so another one halts with a message.
pub fn rcmp_decoder_get_chunk(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    let pending = c.lw(this);
    if pending != 0 {
        wr32(c, this, 0);
        return Ok(pending);
    }
    let callback = rd32(c, this.wrapping_add(8));
    let arg = c.lw(this.wrapping_add(4));
    if callback != AV_PLAYER_GET_CHUNK_CALLBACK {
        (c.hooks.fatal)(
            c,
            0x003b_06b0,
            "RCMP_DECODER_GetChunk: read callback is not AV_Player_GetChunkCallback",
        );
        return Ok(0);
    }
    let (_, chunk) = av_player_get_chunk_callback_value(c, self_full, arg)?;
    Ok(sx(chunk))
}

/// `AV_Player_GetChunkCallback(this, user, &chunk)` with the chunk word it stores answered by
/// value: `(v0, chunk)`. The incoming `a3` lane of the old body is not read by `AV_Player_OnChunk`.
pub(crate) fn av_player_get_chunk_callback_value(
    c: &mut Cpu,
    this_full: u64,
    user_full: u64,
) -> R<(u64, u32)> {
    let user = c.lw(user_full as u32);
    let mut chunk = 0u32;
    let v0 = av_player_on_chunk_into(c, user, this_full, &mut |_, v| chunk = v)?;
    Ok((v0, chunk))
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_av_player_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a8 = c.lw(c.g[SP][0] as u32);
    let r = av_player_init(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        a8,
    );
    done_void(c, ra, r);
}

fn a_av_player_is_frame_due(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_is_frame_due(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_av_player_on_chunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_on_chunk(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_rcmp_decoder_get_chunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rcmp_decoder_get_chunk(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_av_player_get_chunk_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_get_chunk_callback(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_av_player_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_start(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_av_player_get_time_ms(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = av_player_get_time_ms(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_dec8, a_av_player_init, "AV_Player_Init"),
    (
        0x003a_e780,
        a_av_player_is_frame_due,
        "AV_Player_IsFrameDue",
    ),
    (0x003a_ead0, a_av_player_on_chunk, "AV_Player_OnChunk"),
    (
        0x003a_ecb8,
        a_av_player_get_chunk_callback,
        "AV_Player_GetChunkCallback",
    ),
    (0x003a_e450, a_av_player_start, "AV_Player_Start"),
    (0x003a_e9a0, a_av_player_get_time_ms, "AV_Player_GetTimeMs"),
    (
        0x003b_06b0,
        a_rcmp_decoder_get_chunk,
        "RCMP_DECODER_GetChunk",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row
    /// `wscriptcache_9`).
    const GATE: u32 = DATA + 0x43e0;
    const MAGIC: u32 = 0x5e30_0013;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const JOURNAL: u32 = BASE + 0x100;
    const CFG: u32 = BASE + 0x1000;

    const CFG_SND: u32 = 0x00;
    const CFG_TICKS: u32 = 0x04;
    const CFG_TICK_RATE: u32 = 0x08;
    const CFG_ACCUM: u32 = 0x10;
    const CFG_AUDIO_WORD: u32 = 0x18;
    const CFG_FRAME_NUM: u32 = 0x1c;
    const CFG_TIME_MS: u32 = 0x20;
    const CFG_RATE: u32 = 0x24;
    const CFG_LATENCY: u32 = 0x28;
    const CFG_STATUS: u32 = 0x30;
    const CFG_REQ: u32 = 0x40;
    const CFG_ASYNC_A: u32 = 0x54;
    const CFG_ASYNC_B: u32 = 0x58;
    const CFG_MPEG_TAG: u32 = 0x5c;
    const CFG_SET_CODEC: u32 = 0x64;
    const CFG_RELEASE_CODEC: u32 = 0x68;
    const CFG_RELEASE_CHUNK: u32 = 0x6c;
    const CFG_SERVICE_RET: u32 = 0x70;
    const CFG_COUNTERS: u32 = 0x80;
    const CFG_ONCHUNK_RET: u32 = 0xa0;

    const GETCHUNK_SCRIPT: u32 = BASE + 0x2000;
    const GETCHUNK_POS: u32 = BASE + 0x2040;
    const IDLE_SCRIPT: u32 = BASE + 0x2100;
    const IDLE_POS: u32 = BASE + 0x2140;
    const SCRIPT_LEN: u32 = 8;

    const PLAYER: u32 = BASE + 0x4000;
    const DECODER: u32 = BASE + 0x4100;
    const STREAM: u32 = BASE + 0x4200;
    const CHUNK: u32 = BASE + 0x4300;
    const OUT: u32 = BASE + 0x4400;
    const HOLDER: u32 = BASE + 0x4500;
    const TIMER: u32 = BASE + 0x4600;
    const OWNER: u32 = BASE + 0x4700;
    const ALLOC_ARENA: u32 = BASE + 0x1_0000;
    const ALLOCATOR_TARGET: u32 = 0x003a_ed20;

    const ENTRY_INIT: u32 = 0x003a_dec8;
    const ENTRY_START: u32 = 0x003a_e450;
    const ENTRY_IS_FRAME_DUE: u32 = 0x003a_e780;
    const ENTRY_GET_TIME_MS: u32 = 0x003a_e9a0;
    const ENTRY_ON_CHUNK: u32 = 0x003a_ead0;
    const ENTRY_CHUNK_CALLBACK: u32 = 0x003a_ecb8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x10 + n.wrapping_mul(0x40);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(JOURNAL, n.wrapping_add(1));
    }

    fn next_value(c: &mut Cpu, idx: u32, base: u32, step: u32) -> u32 {
        let a = CFG + CFG_COUNTERS + 4 * idx;
        let n = c.bus.read32(a);
        c.bus.write32(a, n.wrapping_add(1));
        base.wrapping_add(n.wrapping_mul(step))
    }

    fn script_next(c: &mut Cpu, pos: u32, script: u32) -> u32 {
        let n = c.bus.read32(pos);
        c.bus.write32(pos, n.wrapping_add(1));
        if n < SCRIPT_LEN {
            c.bus.read32(script + 4 * n)
        } else {
            0
        }
    }

    fn set_script(c: &mut Cpu, script: u32, pos: u32, vals: &[u32]) {
        for (i, v) in vals.iter().enumerate() {
            put32(c, script + 4 * i as u32, *v);
        }
        put32(c, pos, 0);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_snd_initialized(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_snd_initialized),
                ssx3_ee::s13::f_003b5440__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_SND));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_set(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_set),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let len = c.g[A2][0] as u32;
        let mut i = 0u32;
        while i < len {
            c.bus.write8(dst.wrapping_add(i), val);
            i = i.wrapping_add(1);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_assert_not_busy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_assert_not_busy),
                ssx3_ee::s14::f_003e62b0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_stream_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stream_create),
                ssx3_ee::s14::f_003e06d8__generated,
            );
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        let p = next_value(c, 0, BASE + 0x2_0000, 0x10);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_priority(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_priority),
                ssx3_ee::s14::f_003e0ad8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_filter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_filter),
                ssx3_ee::s14::f_003e0948__generated,
            );
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_channel(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_channel),
                ssx3_ee::s14::f_003e0bf8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        let p = next_value(c, 1, BASE + 0x2_1000, 0x10);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_queue_range(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_queue_range),
                ssx3_ee::s14::f_003e0c88__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let p = next_value(c, 2, BASE + 0x2_2000, 4);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_queue_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_queue_file),
                ssx3_ee::s14::f_003e0d80__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        let p = next_value(c, 3, BASE + 0x2_3000, 4);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_async_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_async_load),
                ssx3_ee::s14::f_003df690__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        let p = next_value(c, 4, BASE + 0x2_4000, 4);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_async_get_result(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_async_get_result),
                ssx3_ee::s14::f_003df9d8__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let out_ptr = c.g[A1][0] as u32;
        let size_ptr = c.g[A2][0] as u32;
        let async_a = c.bus.read32(CFG + CFG_ASYNC_A);
        let async_b = c.bus.read32(CFG + CFG_ASYNC_B);
        put32(c, out_ptr, async_a);
        put32(c, size_ptr, async_b);
        c.g[V0][0] = 1;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_audio_init),
                ssx3_ee::s13::f_003aed40__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let audio = c.g[A0][0];
        let audio_word = c.bus.read32(CFG + CFG_AUDIO_WORD);
        put32(c, (audio as u32).wrapping_add(0x0c), audio_word);
        c.g[V0][0] = audio;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_audio_start),
                ssx3_ee::s13::f_003aeef8__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_rate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_rate),
                ssx3_ee::s13::f_003ae888__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_ticks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_ticks),
                ssx3_ee::s14::f_003e4e98__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_TICKS));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_tick_rate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_tick_rate),
                ssx3_ee::s14::f_003e5008__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_TICK_RATE));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ms_timer_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ms_timer_update),
                ssx3_ee::s15::f_0042e508__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let timer = c.g[A0][0] as u32;
        let accum = c.bus.read64(CFG + CFG_ACCUM);
        put64(c, timer.wrapping_add(0x08), accum);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_make_callbacks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_make_callbacks),
                ssx3_ee::s13::f_003b0758__generated,
            );
        }
        let key = c.g[A0][0] as u32;
        put32(c, key, c.g[A1][0] as u32);
        put32(c, key.wrapping_add(4), c.g[A2][0] as u32);
        put32(c, key.wrapping_add(8), c.g[A3][0] as u32);
        put32(c, key.wrapping_add(0x0c), c.g[T0][0] as u32);
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_decoder_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_decoder_ctor),
                ssx3_ee::s13::f_003b0430__generated,
            );
        }
        // The key words (what `RCMP_MakeCallbacks` stored), not the key buffer's address.
        let key = c.g[A1][0] as u32;
        let words = [
            c.g[A0][0],
            c.bus.read32(key) as u64,
            c.bus.read32(key.wrapping_add(4)) as u64,
            c.bus.read32(key.wrapping_add(8)) as u64,
            c.bus.read32(key.wrapping_add(12)) as u64,
        ];
        journal(c, &words);
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_decode_frame(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_decode_frame),
                ssx3_ee::s13::f_003b0600__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_FRAME_NUM));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_allocator(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_allocator),
                ssx3_ee::s13::f_003aed20__generated,
            );
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        let p = next_value(c, 5, ALLOC_ARENA, 0x100);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_chunk_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_chunk_init),
                ssx3_ee::s13::f_003b0720__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let chunk = c.g[A0][0] as u32;
        put32(c, chunk, 0);
        put32(c, chunk.wrapping_add(4), 0);
        put32(c, chunk.wrapping_add(8), 0);
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_mpeg_tag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_mpeg_tag),
                ssx3_ee::s13::f_003b11f0__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let tag = c.g[A0][0] as u32;
        let expect = c.bus.read32(CFG + CFG_MPEG_TAG);
        c.g[V0][0] = (tag == expect) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_codec_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_codec_create),
                ssx3_ee::s13::f_003b11a0__generated,
            );
        }
        let p = next_value(c, 6, BASE + 0x2_5000, 0x10);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_codec(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_codec),
                ssx3_ee::s13::f_003b04f8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_SET_CODEC));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_release_codec(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_release_codec),
                ssx3_ee::s13::f_003b0538__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_RELEASE_CODEC));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_stream_get_chunk(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stream_get_chunk),
                ssx3_ee::s14::f_003e12e0__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let v = script_next(c, GETCHUNK_POS, GETCHUNK_SCRIPT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_service_callbacks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_service_callbacks),
                ssx3_ee::s14::f_003e5928__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_SERVICE_RET));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_release_chunk(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_release_chunk),
                ssx3_ee::s14::f_003e13e8__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_RELEASE_CHUNK));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_stream_is_idle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stream_is_idle),
                ssx3_ee::s14::f_003e1530__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let v = script_next(c, IDLE_POS, IDLE_SCRIPT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_time_ms(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_time_ms),
                ssx3_ee::s13::f_003ae9a0__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_TIME_MS));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_frame_rate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_frame_rate),
                ssx3_ee::s13::f_003b05c0__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        c.f[0] = c.bus.read32(CFG + CFG_RATE);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_snd_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_snd_lock),
                ssx3_ee::s13::f_003b58a0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_snd_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_snd_unlock),
                ssx3_ee::s13::f_003b58d8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_status),
                ssx3_ee::s13::f_003b7b48__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let out = c.g[A1][0] as u32;
        for i in 0..4u32 {
            let status = c.bus.read32(CFG + CFG_STATUS + 4 * i);
            put32(c, out.wrapping_add(4 * i), status);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_request_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_request_status),
                ssx3_ee::s13::f_003b7c40__generated,
            );
        }
        journal(c, &[c.g[A0][0]]);
        let out = c.g[A1][0] as u32;
        for i in 0..4u32 {
            let req = c.bus.read32(CFG + CFG_REQ + 4 * i);
            put32(c, out.wrapping_add(4 * i), req);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_latency(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_latency),
                ssx3_ee::s13::f_003b5f60__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_LATENCY));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_on_chunk(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_on_chunk),
                ssx3_ee::s13::f_003aead0__generated,
            );
        }
        journal(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ONCHUNK_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5440),
                fake_snd_initialized,
                prev_cell(fake_snd_initialized),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_set,
                prev_cell(fake_mem_set),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E62B0),
                fake_assert_not_busy,
                prev_cell(fake_assert_not_busy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E06D8),
                fake_stream_create,
                prev_cell(fake_stream_create),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0AD8),
                fake_priority,
                prev_cell(fake_priority),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0948),
                fake_filter,
                prev_cell(fake_filter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0BF8),
                fake_get_channel,
                prev_cell(fake_get_channel),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0C88),
                fake_queue_range,
                prev_cell(fake_queue_range),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E0D80),
                fake_queue_file,
                prev_cell(fake_queue_file),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF690),
                fake_async_load,
                prev_cell(fake_async_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF9D8),
                fake_async_get_result,
                prev_cell(fake_async_get_result),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AED40),
                fake_audio_init,
                prev_cell(fake_audio_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AEEF8),
                fake_audio_start,
                prev_cell(fake_audio_start),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AE888),
                fake_set_rate,
                prev_cell(fake_set_rate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E4E98),
                fake_get_ticks,
                prev_cell(fake_get_ticks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5008),
                fake_get_tick_rate,
                prev_cell(fake_get_tick_rate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042E508),
                fake_ms_timer_update,
                prev_cell(fake_ms_timer_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0758),
                fake_make_callbacks,
                prev_cell(fake_make_callbacks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0430),
                fake_decoder_ctor,
                prev_cell(fake_decoder_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0600),
                fake_decode_frame,
                prev_cell(fake_decode_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AED20),
                fake_allocator,
                prev_cell(fake_allocator),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AE9A0),
                fake_get_time_ms,
                prev_cell(fake_get_time_ms),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B05C0),
                fake_get_frame_rate,
                prev_cell(fake_get_frame_rate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_snd_lock,
                prev_cell(fake_snd_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_snd_unlock,
                prev_cell(fake_snd_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7B48),
                fake_get_status,
                prev_cell(fake_get_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7C40),
                fake_get_request_status,
                prev_cell(fake_get_request_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5F60),
                fake_get_latency,
                prev_cell(fake_get_latency),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B11F0),
                fake_is_mpeg_tag,
                prev_cell(fake_is_mpeg_tag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B11A0),
                fake_codec_create,
                prev_cell(fake_codec_create),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B04F8),
                fake_set_codec,
                prev_cell(fake_set_codec),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0538),
                fake_release_codec,
                prev_cell(fake_release_codec),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B0720),
                fake_chunk_init,
                prev_cell(fake_chunk_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AECB8),
                fake_chunk_callback,
                prev_cell(fake_chunk_callback),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003AEAD0),
                fake_on_chunk,
                prev_cell(fake_on_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E12E0),
                fake_stream_get_chunk,
                prev_cell(fake_stream_get_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5928),
                fake_service_callbacks,
                prev_cell(fake_service_callbacks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E13E8),
                fake_release_chunk,
                prev_cell(fake_release_chunk),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E1530),
                fake_stream_is_idle,
                prev_cell(fake_stream_is_idle),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(JOURNAL, 0);
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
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

    /// The typed side's answers to the file and sound queries, from the same fixture words the
    /// old side's fakes write through their pointers (and the same journal entries, minus the
    /// stack addresses of the out buffers).
    struct FixtureQ;

    impl PlayerQueries for FixtureQ {
        fn async_result(&mut self, c: &mut Cpu, handle: u64) -> R<Option<(u32, u32)>> {
            journal(c, &[handle]);
            Ok(Some((
                c.bus.read32(CFG + CFG_ASYNC_A),
                c.bus.read32(CFG + CFG_ASYNC_B),
            )))
        }

        fn stream_status(&mut self, c: &mut Cpu, id: u64) -> R<StreamStatus> {
            journal(c, &[id]);
            Ok(StreamStatus {
                code: 0,
                state: c.bus.read32(CFG + CFG_STATUS),
                request_handle: c.bus.read32(CFG + CFG_STATUS + 4),
                buffered_ms: c.bus.read32(CFG + CFG_STATUS + 8),
            })
        }

        fn request_status(&mut self, c: &mut Cpu, handle: u64) -> R<RequestStatus> {
            journal(c, &[handle]);
            Ok(RequestStatus {
                code: 0,
                state: c.bus.read32(CFG + CFG_REQ),
                position_ms: c.bus.read32(CFG + CFG_REQ + 4),
                remaining_ms: c.bus.read32(CFG + CFG_REQ + 8),
                outstanding_ms: c.bus.read32(CFG + CFG_REQ + 12),
            })
        }
    }

    fn a_av_player_start_fixture(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = av_player_start_with(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), &mut FixtureQ);
        done_u64(c, ra, r);
    }

    fn a_av_player_get_time_ms_fixture(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = av_player_get_time_ms_with(c, arg64(c, 0), &mut FixtureQ);
        done_u64(c, ra, r);
    }

    /// The old body's calls the typed one answers itself: the result and status queries, the key
    /// `RCMP_MakeCallbacks` makes (the key words are journalled by the `ctor` fake instead).
    fn start_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003d_f9d8 | 0x003b_7b48 | 0x003b_7c40 | 0x003b_0758 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// The read callback the old `RCMP_DECODER_GetChunk` calls: it runs the typed core the new
    /// side calls directly and stores the chunk word through `a2`, so only the wrapper differs.
    fn fake_chunk_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_chunk_callback),
                ssx3_ee::s13::f_003aecb8__generated,
            );
        }
        let ra = c.g[RA][0];
        let out = c.g[A2][0] as u32;
        let (this, user) = (c.g[A0][0], c.g[A1][0]);
        match av_player_get_chunk_callback_value(c, this, user) {
            Ok((v0, chunk)) => {
                put32(c, out, chunk);
                c.g[V0][0] = v0;
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
            Err(_) => {}
        }
    }

    /// The callback's own record is not compared (the typed side makes no such call).
    fn chunk_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003a_ecb8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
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

    // --- AV_Player_Init. ----------------------------------------------------------------------
    // Branches: allocator absent, present with free word zero (busy return), present; SND
    // initialized zero/nonzero; sound flag a8 zero, one and arbitrary; audio a4 zero/nonzero;
    // type 0/1/2/other in both the audio and no-audio paths. Whole 64-bit incoming lanes are
    // varied and journaled through the fakes (including allocator flags in t0).

    pair_void!(
        old_init,
        new_init,
        ssx3_ee::s13::f_003adec8__generated,
        a_av_player_init
    );

    #[test]
    fn av_player_init_boundary() {
        fakes::boundary(old_init, new_init, 144, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_INIT);
            for i in 0..0x78 / 4 {
                put32(c, PLAYER + 4 * i, r.next_u32() | 1);
            }
            let snd_on = seed & 1;
            let alloc = (seed / 2) % 3;
            let audio = (seed / 6) & 1;
            let flag = (seed / 12) % 3;
            let ty = (seed / 36) % 4;

            put32(
                c,
                CFG + CFG_SND,
                if snd_on == 0 {
                    0
                } else if (seed / 2) & 1 == 0 {
                    1
                } else {
                    0xffff_ffff
                },
            );
            match alloc {
                0 => {
                    put32(c, ALLOC_FN, 0);
                    put32(c, ALLOC_FREE, 0);
                }
                1 => {
                    put32(c, ALLOC_FN, ALLOCATOR_TARGET);
                    put32(c, ALLOC_FREE, 0);
                }
                _ => {
                    put32(c, ALLOC_FN, ALLOCATOR_TARGET);
                    put32(c, ALLOC_FREE, 0x1234_5678 | seed);
                }
            }
            put32(c, ALLOC_FLAGS, r.next_u32() | 0x8000_0000);

            let a8 = match flag {
                0 => 0u32,
                1 => 1,
                _ => 0x1a2b_3c4d,
            };
            put32(c, c.g[SP][0] as u32, a8);
            c.g[A0][0] = high_bits(&mut r, seed) | PLAYER as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = if audio == 0 { 0 } else { full64(&mut r) | 1 };
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | ty as u64;
        });
    }

    // --- AV_Player_Start. ---------------------------------------------------------------------
    // Branches: async handle A/B zero/nonzero combinations (both async blocks), has-audio word
    // zero/nonzero (copy of file A into file B), sound flag nonzero (skip audio init) vs zero
    // (allocator + AV_Audio_Init; audio word sign bit gives enabled 0/1), allocator entry absent
    // vs present with free word zero/nonzero (callbacks skipped vs key + decoder ctor), audio
    // pointer zero/nonzero for AV_Audio_Start, tick rate zero/nonzero. The typed side answers the
    // async results from the fixture (`FixtureQ`: what the old side's `GetResult` fake writes
    // through its pointers) and writes the callback key into its own 16-byte buffer: the old
    // `GetResult`/`MakeCallbacks` records are dropped, and the `ctor` fake journals the key words.

    pair_u64!(
        old_start,
        new_start,
        ssx3_ee::s13::f_003ae450__generated,
        a_av_player_start_fixture
    );

    #[test]
    fn av_player_start_boundary() {
        fakes::boundary_mapped(
            old_start,
            new_start,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_START);
                for i in 0..0x90 / 4 {
                    put32(c, PLAYER + 4 * i, r.next_u32() | 1);
                }
                let sound_flag = (seed & 1) as u32;
                let async_a = ((seed >> 1) & 1) as u32;
                let async_b = ((seed >> 2) & 1) as u32;
                let has_audio = ((seed >> 3) & 1) as u32;
                let callbacks = ((seed >> 4) & 1) == 1;
                let audio_word = if (seed >> 5) & 1 == 0 {
                    0x1234_5678
                } else {
                    0x8abc_def0
                };

                put32(
                    c,
                    PLAYER + AV_PLAYER_ASYNC_HANDLE_A,
                    if async_a != 0 { 0x1111 } else { 0 },
                );
                put32(
                    c,
                    PLAYER + AV_PLAYER_ASYNC_HANDLE_B,
                    if async_b != 0 { 0x2222 } else { 0 },
                );
                put32(c, PLAYER + AV_PLAYER_HAS_AUDIO, has_audio);
                put32(c, PLAYER + AV_PLAYER_SND_FLAG, sound_flag);
                put32(
                    c,
                    PLAYER + AV_PLAYER_AUDIO,
                    if sound_flag != 0 && (seed >> 6) & 1 == 0 {
                        0
                    } else {
                        PLAYER + 0x200
                    },
                );
                put32(c, PLAYER + 0x74, 0xdead_beef);

                let alloc_fn = if sound_flag == 0 || callbacks {
                    ALLOCATOR_TARGET
                } else {
                    0
                };
                let alloc_free = if callbacks { 1 } else { 0 };
                put32(c, ALLOC_FN, alloc_fn);
                put32(c, ALLOC_FREE, alloc_free);
                put32(c, ALLOC_FLAGS, r.next_u32() | 0x8000_0000);

                put32(c, CFG + CFG_TICKS, r.next_u32());
                let tick_rate = if (seed / 7) % 5 == 0 {
                    1000
                } else if (seed / 7) % 5 == 1 {
                    0
                } else {
                    1 + (r.next_u32() % 2000)
                };
                put32(c, CFG + CFG_TICK_RATE, tick_rate);
                put64(
                    c,
                    CFG + CFG_ACCUM,
                    full64(&mut r)
                        | if seed & 2 == 0 {
                            0x0000_0000_1000_0000
                        } else {
                            1
                        },
                );
                put32(c, CFG + CFG_FRAME_NUM, r.next_u32());
                put32(c, CFG + CFG_AUDIO_WORD, audio_word);
                put32(c, CFG + CFG_ASYNC_A, r.next_u32());
                put32(c, CFG + CFG_ASYNC_B, r.next_u32());

                c.g[A0][0] = high_bits(&mut r, seed) | PLAYER as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
            start_map,
            &[],
        );
    }

    // --- AV_Player_IsFrameDue. ----------------------------------------------------------------
    // Branches: clock sum nonnegative/negative (both unsigned-to-float conversions), threshold
    // nonnegative/negative (both conversions), scaled time below/equal/above threshold+1, frame
    // rate 1.0/0.1/0.0/edge bits. The product at +0x48 is stored before the compare.

    pair_u64!(
        old_is_frame_due,
        new_is_frame_due,
        ssx3_ee::s13::f_003ae780__generated,
        a_av_player_is_frame_due
    );

    #[test]
    fn av_player_is_frame_due_boundary() {
        fakes::boundary(old_is_frame_due, new_is_frame_due, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_IS_FRAME_DUE);
            for i in 0..0x80 / 4 {
                put32(c, PLAYER + 4 * i, r.next_u32());
            }
            let base = r.next_u32();
            put32(c, PLAYER + AV_PLAYER_BASE, base);
            let target_sum = match seed % 6 {
                0 => 0u32,
                1 => 5,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                4 => 0x1234_5678,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_TIME_MS, target_sum.wrapping_sub(base));
            let threshold = match (seed / 6) % 4 {
                0 => 0u32,
                1 => 0xffff_ffff,
                2 => 1,
                _ => r.next_u32(),
            };
            put32(c, PLAYER + AV_PLAYER_THRESHOLD, threshold);
            let rate = match (seed / 24) % 4 {
                0 => 0x3f80_0000u32,
                1 => 0x3dcc_cccd,
                2 => 0,
                _ => r.edge_f32(),
            };
            put32(c, CFG + CFG_RATE, rate);
            put32(c, PLAYER + AV_PLAYER_DECODER, DECODER);
            c.g[A0][0] = high_bits(&mut r, seed) | PLAYER as u64;
        });
    }

    // --- AV_Player_GetTimeMs. -----------------------------------------------------------------
    // Branches: enabled 0/1; sound path behind false, behind true settled (small/absent drift)
    // and unsettled (drift reset and offset step) with positive and negative drift; random
    // timer/rate/status values including tick rate zero (divu zero path). The typed side answers
    // the status and request queries from the fixture words the old side's fakes write through
    // their pointers (`FixtureQ`); the old status calls' records are dropped.

    pair_u64!(
        old_get_time_ms,
        new_get_time_ms,
        ssx3_ee::s13::f_003ae9a0__generated,
        a_av_player_get_time_ms_fixture
    );

    #[test]
    fn av_player_get_time_ms_boundary() {
        fakes::boundary_mapped(
            old_get_time_ms,
            new_get_time_ms,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_TIME_MS);
                for i in 0..0x80 / 4 {
                    put32(c, PLAYER + 4 * i, r.next_u32());
                }
                put32(c, PLAYER + AV_PLAYER_AUDIO, OWNER);
                put32(c, PLAYER + AV_PLAYER_TIMER, TIMER);
                put32(c, OWNER + 0x0c, r.next_u32());

                let enabled: u32;
                let accum: u64;
                let tick_rate: u32;
                let offset: u32;
                let latency: u32;
                let req1: u32;
                let last: u32;
                let drift: u32;
                match seed % 8 {
                    0 => {
                        enabled = 0;
                        accum = full64(&mut r);
                        tick_rate = 1 + (r.next_u32() % 2000);
                        offset = r.next_u32();
                        latency = r.next_u32();
                        req1 = r.next_u32();
                        last = r.next_u32();
                        drift = r.next_u32();
                    }
                    1 => {
                        enabled = 1;
                        accum = 0;
                        tick_rate = 1000;
                        offset = 0;
                        latency = 0;
                        req1 = 0;
                        last = 0x0010_0000;
                        drift = r.next_u32();
                    }
                    2 => {
                        enabled = 1;
                        accum = 0;
                        tick_rate = 1000;
                        offset = 0;
                        latency = 0;
                        req1 = 0;
                        last = 0xffff_ffff;
                        drift = 0;
                    }
                    3 => {
                        enabled = 1;
                        accum = 0;
                        tick_rate = 1000;
                        offset = 0;
                        latency = 7;
                        req1 = 1007;
                        last = 0;
                        drift = 0;
                    }
                    4 => {
                        enabled = 1;
                        accum = 0;
                        tick_rate = 1000;
                        offset = 0;
                        latency = 7;
                        req1 = 1007;
                        last = 0;
                        drift = 0xffff_ff9c;
                    }
                    5 => {
                        enabled = 1;
                        accum = 0;
                        tick_rate = 1000;
                        offset = 0;
                        latency = 0;
                        req1 = 0;
                        last = 0xffff_ffff;
                        drift = 0xffff_fffb;
                    }
                    6 => {
                        enabled = 1;
                        accum = full64(&mut r);
                        tick_rate = 1 + (r.next_u32() % 2000);
                        offset = r.next_u32();
                        latency = r.next_u32();
                        req1 = r.next_u32();
                        last = r.next_u32();
                        drift = r.next_u32();
                    }
                    _ => {
                        enabled = 1;
                        accum = full64(&mut r);
                        tick_rate = 0;
                        offset = r.next_u32();
                        latency = r.next_u32();
                        req1 = r.next_u32();
                        last = r.next_u32();
                        drift = r.next_u32();
                    }
                }
                put32(c, PLAYER + AV_PLAYER_ENABLED, enabled);
                put32(c, PLAYER + AV_PLAYER_OFFSET, offset);
                put32(c, PLAYER + AV_PLAYER_LAST, last);
                put32(c, PLAYER + AV_PLAYER_DRIFT, drift);
                put64(c, CFG + CFG_ACCUM, accum);
                put32(c, CFG + CFG_TICK_RATE, tick_rate);
                put32(c, CFG + CFG_LATENCY, latency);
                put32(c, CFG + CFG_REQ, r.next_u32());
                put32(c, CFG + CFG_REQ + 4, req1);
                put32(c, CFG + CFG_REQ + 8, r.next_u32());
                put32(c, CFG + CFG_REQ + 0x0c, r.next_u32());
                for i in 0..4u32 {
                    put32(c, CFG + CFG_STATUS + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | PLAYER as u64;
            },
            start_map,
            &[],
        );
    }

    // --- RCMP_DECODER_GetChunk. ---------------------------------------------------------------
    // Branches: pending chunk word nonzero (cleared and answered, positive and negative) and zero
    // (the callback runs: the old side calls the `AV_Player_GetChunkCallback` fake at `self+8`
    // which stores the typed core's chunk word through `a2`; the typed side calls the core
    // directly); the `OnChunk` callees answer from the call index and scripts as in its own test
    // (no chunk with the stream idle / not idle, plain and MPEG chunks, codec present or absent).
    // Not reached: a callback other than `AV_Player_GetChunkCallback` (halts with a message).

    const ENTRY_GET_CHUNK: u32 = 0x003b_06b0;

    pair_u64!(
        old_get_chunk,
        new_get_chunk,
        ssx3_ee::s13::f_003b06b0__generated,
        a_rcmp_decoder_get_chunk
    );

    #[test]
    fn rcmp_decoder_get_chunk_boundary() {
        fakes::boundary_mapped(
            old_get_chunk,
            new_get_chunk,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_CHUNK);
                for i in 0..0x80 / 4 {
                    put32(c, PLAYER + 4 * i, r.next_u32() | 1);
                }
                // The request object: pending word, argument (the holder of the player), callback.
                let pending = match seed % 4 {
                    0 => 0u32,
                    1 => 0x8000_1234,
                    2 => 0,
                    _ => r.next_u32() | 1,
                };
                put32(c, DECODER, pending);
                put32(c, DECODER + 4, HOLDER);
                put32(c, DECODER + 8, ENTRY_CHUNK_CALLBACK);
                put32(c, HOLDER, PLAYER);
                put32(c, PLAYER + AV_PLAYER_STREAM_A, STREAM);
                put32(
                    c,
                    DECODER + DECODER_CODEC,
                    if seed & 8 != 0 { 0 } else { 0x1234 },
                );
                put32(c, ALLOC_FN, ALLOCATOR_TARGET);
                put32(c, ALLOC_FREE, 1);
                put32(c, ALLOC_FLAGS, r.next_u32());
                put32(c, CFG + CFG_MPEG_TAG, 0x4d50_4547);
                put32(c, CFG + CFG_SERVICE_RET, r.next_u32());
                put32(c, CFG + CFG_SET_CODEC, if seed & 16 != 0 { 2 } else { 0 });
                put32(c, CFG + CFG_RELEASE_CODEC, r.next_u32());
                put32(c, CFG + CFG_RELEASE_CHUNK, r.next_u32());
                // Stream script: a chunk (MPEG tag in the chunk's first word) then idle.
                let tag = if seed & 4 != 0 {
                    0x4d50_4547u32.swap_bytes()
                } else {
                    0x1111_2222
                };
                put32(c, CHUNK, tag);
                put32(c, CHUNK + 4, r.next_u32());
                set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, 0]);
                set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 1]);
                c.g[A0][0] = high_bits(&mut r, seed) | DECODER as u64;
            },
            chunk_map,
            &[],
        );
    }

    // --- AV_Player_OnChunk. -------------------------------------------------------------------
    // Branches: null chunk followed by idle true; null chunk with idle false looping to a second
    // null chunk and idle true; plain chunk (tag mismatch) released and drained; plain chunks
    // looping once; MPEG chunk with encoded word nonzero (sign-extended return), encoded zero
    // with codec set result 2 (return 2) and with set result other (release codec result), high
    // bit in the first tag byte (sign-extended tag lane), nonzero second tag bytes.

    pair_u64!(
        old_on_chunk,
        new_on_chunk,
        ssx3_ee::s13::f_003aead0__generated,
        a_av_player_on_chunk
    );

    #[test]
    fn av_player_on_chunk_boundary() {
        fakes::boundary(old_on_chunk, new_on_chunk, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ON_CHUNK);
            for i in 0..0x80 / 4 {
                put32(c, PLAYER + 4 * i, r.next_u32() | 1);
            }
            for i in 0..0x40 / 4 {
                put32(c, DECODER + 4 * i, r.next_u32());
            }
            for i in 0..0x20 / 4 {
                put32(c, STREAM + 4 * i, r.next_u32());
            }
            for i in 0..0x40 / 4 {
                put32(c, CHUNK + 4 * i, r.next_u32());
            }
            put32(c, PLAYER + AV_PLAYER_STREAM_A, STREAM);
            put32(c, OUT, 0xdead_beef);

            let mode = seed % 8;
            let first_byte: u8 = if seed & 1 == 0 { 0x4d } else { 0x8d };
            let tag = ((first_byte as u32) << 24) | 0x0050_4368;
            c.bus.write8(CHUNK, first_byte);
            c.bus.write8(CHUNK + 1, 0x50);
            c.bus.write8(CHUNK + 2, 0x43);
            c.bus.write8(CHUNK + 3, 0x68);
            put32(c, CHUNK + 4, r.next_u32());
            put32(c, CHUNK + 8, r.next_u32());
            put32(c, CFG + CFG_MPEG_TAG, tag);
            let encoded = match (seed / 8) % 4 {
                0 => 0x1234_5678u32,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            put32(c, DECODER + DECODER_CODEC, 0);
            match mode {
                0 => {
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[0, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 0]);
                }
                1 => {
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[0, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[0, 1]);
                }
                2 => {
                    put32(c, CFG + CFG_MPEG_TAG, tag ^ 1);
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 0]);
                }
                3 => {
                    put32(c, DECODER + DECODER_CODEC, encoded);
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 0]);
                }
                4 => {
                    put32(c, CFG + CFG_SET_CODEC, 2);
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 0]);
                }
                5 => {
                    put32(c, CFG + CFG_SET_CODEC, 1);
                    put32(c, CFG + CFG_RELEASE_CODEC, 0x55);
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 0]);
                }
                6 => {
                    put32(c, CFG + CFG_SET_CODEC, 0);
                    put32(c, CFG + CFG_RELEASE_CODEC, 0xffff_fffe);
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[1, 0]);
                }
                _ => {
                    put32(c, CFG + CFG_MPEG_TAG, tag ^ 1);
                    set_script(c, GETCHUNK_SCRIPT, GETCHUNK_POS, &[CHUNK, CHUNK, 0]);
                    set_script(c, IDLE_SCRIPT, IDLE_POS, &[0, 1, 0]);
                }
            }
            put32(c, CFG + CFG_RELEASE_CHUNK, r.next_u32());
            put32(c, CFG + CFG_SERVICE_RET, r.next_u32());
            put32(c, ALLOC_FN, ALLOCATOR_TARGET);
            put32(c, ALLOC_FREE, 1);
            put32(c, ALLOC_FLAGS, r.next_u32() | 0x8000_0000);

            c.g[A0][0] = high_bits(&mut r, seed) | PLAYER as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | DECODER as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | OUT as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AV_Player_GetChunkCallback. ----------------------------------------------------------
    // Branches: none (straight-line tail into AV_Player_OnChunk); whole incoming this/a2/a3
    // lanes and the loaded *user are journaled and returned whole.

    pair_u64!(
        old_chunk_callback,
        new_chunk_callback,
        ssx3_ee::s13::f_003aecb8__generated,
        a_av_player_get_chunk_callback
    );

    #[test]
    fn av_player_get_chunk_callback_boundary() {
        fakes::boundary(old_chunk_callback, new_chunk_callback, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CHUNK_CALLBACK);
            put32(c, HOLDER, r.next_u32() | 1);
            put64(c, CFG + CFG_ONCHUNK_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | PLAYER as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | HOLDER as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | OUT as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }
}
