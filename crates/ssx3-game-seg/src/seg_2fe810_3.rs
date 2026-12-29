//! `seg_2fe810_3` (seg, `seg/seg_2FE810`), native (`docs/plans/single-loop.md`, cluster n31,
//! list `list-n31-seg-seg_2fe810-3`): libmpeg's picture decode loop, frame/field dispatchers,
//! held-picture output, scratchpad setup, IPU reset, error reporting and input DMA chain.
//!
//! The MPEG handle and the decoder state stay in guest RAM at their real layouts (`MPEG_DECODER`
//! at `+0x40`, the decoder fields below), reached through the named offsets. Calls to every other
//! function stay `call_full` calls by address (same-unit functions included) with whole 64-bit
//! argument lanes, so the call logs match the generated twins'. Hardware registers (the IPU, the
//! DMAC channels) are written/read through the bus in the old order. Kernel services:
//! `DIntr`, `EIntr`, `FlushCache` and `scePrintf` stay guest calls; `sceIpuSync`,
//! `libmpeg_SetIpuMpeg1Bit` and the libmpeg helpers are called by address through their slots.
//!
//! `libmpeg_Errorf` (0x00403470) formats its message with the owned `sprintf`
//! (`ssx3_game_sys::printf::sprintf_entry`) into a `0x100`-byte buffer at the start of a lent
//! `0x120`-byte block (`scratch::lend`, the old frame size) and hands the buffer to
//! `libmpeg_Error`; the buffer is lent to that one call (the accepted bridge), no register-level
//! callee writes it. The varargs `a2`/`a3`/`t0`..`t3` are forwarded as the register slots, the
//! stack slots are read from the buffer start as the old body's `sprintf` did (its caller's `sp`
//! was the buffer start).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (the
//! `{0, message}` block `libmpeg_Error` gives `libmpeg_DispatchCallback` and the `libmpeg_Errorf`
//! buffer are lent guest memory), stale argument registers for callees that ignore them, and dead
//! `v0` leftovers of void functions whose old epilogue leaves a computed/callee result (the
//! `0x70001800` leftover of `libmpeg_InitSprBuffers`, the callee results of `libmpeg_ResetIpu`/
//! `libmpeg_DefaultErrorPrint`/`libmpeg_AddBsDmaChain`/`libmpeg_OutputLastPicture`/
//! `libmpeg_Error`). Event back-edge delivery in the 60 Hz fixtures is never due because native
//! code charges no cycles; the old loop heads remain. Floats: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::sprintf_entry;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBMPEG_CALLBACK_NODATA: u32 = 0x0040_2c80;
const LIBMPEG_DISPATCH_CALLBACK: u32 = 0x0040_2c30;
const LIBMPEG_DECODE_FRAME: u32 = 0x0040_2f80;
const LIBMPEG_DECODE_PICTURE: u32 = 0x0040_3098;
const LIBMPEG_DECODE_FIELD: u32 = 0x0040_30e0;
const LIBMPEG_FLUSH_PENDING: u32 = 0x0040_3240;
const LIBMPEG_OUTPUT_LAST: u32 = 0x0040_32b8;
const LIBMPEG_PRINT_ERROR: u32 = 0x0040_3460;
const LIBMPEG_ERRORF: u32 = 0x0040_3470;
const LIBMPEG_ERROR: u32 = 0x0040_34a8;
const LIBMPEG_SET_IPU_MPEG1: u32 = 0x0040_5b48;
const LIBMPEG_GET_HEADER: u32 = 0x0040_7520;
const LIBMPEG_DECODE_SLICES: u32 = 0x0040_7dc0;
const LIBMPEG_OUTPUT_PICTURE: u32 = 0x0040_7e90;
const LIBMPEG_SETUP_REF_FRAMES: u32 = 0x0040_7f20;
const LIBMPEG_OUTPUT_FRAME: u32 = 0x0040_86c0;
const LIBMPEG_OUTPUT_FIELD_PAIR: u32 = 0x0040_87d0;
const LIBMPEG_IPU_SYNC: u32 = 0x0040_9638;
const LIBMPEG_FLUSH_CACHE: u32 = 0x0042_4020;
const LIBMPEG_SCE_PRINTF: u32 = 0x0042_5c60;
const LIBMPEG_DINTR: u32 = 0x0042_c078;
const LIBMPEG_EINTR: u32 = 0x0042_c0c0;

// --- Guest layouts, offsets and constants. -----------------------------------------------------

/// MPEG handle: the decoder-state pointer.
const MPEG_DECODER: u32 = 0x40;
/// MPEG handle: frame number (`mpeg[2]`).
const MPEG_FRAME_NO: u32 = 0x08;

/// Decoder state offsets (`DecState` / `P_2E10`, `P_2F80`, `P_30E0`).
const DEC_END: u32 = 0x00;
const DEC_F4: u32 = 0x04;
const DEC_F8: u32 = 0x08;
const DEC_CB_FLAG: u32 = 0x0c;
const DEC_LIMIT_I: u32 = 0x94;
const DEC_LIMIT_P: u32 = 0x98;
const DEC_LIMIT_B: u32 = 0x9c;
const DEC_COUNT_I: u32 = 0xa0;
const DEC_COUNT_P: u32 = 0xa4;
const DEC_COUNT_B: u32 = 0xa8;
const DEC_AC: u32 = 0xac;
const DEC_D4: u32 = 0xd4;
const DEC_OUTPUT_ADDR: u32 = 0xd8;
const DEC_FRAMES: u32 = 0x118;
const DEC_F120: u32 = 0x120;
const DEC_STRUCT: u32 = 0x174;
const DEC_PIC_FIRST: u32 = 0x1bc;
const DEC_FIELD_FIRST: u32 = 0x1cc;
const DEC_FIELD_SECOND: u32 = 0x1dc;
const DEC_OUTPUT_FLAG: u32 = 0x820;
const DEC_MPEG1: u32 = 0x848;
const DEC_CALLBACK: u32 = 0x858;

/// Scratchpad buffer slots laid out by `libmpeg_InitSprBuffers`.
const DEC_SPR0: u32 = 0x590;
const DEC_SPR1: u32 = 0x594;
const DEC_SPR2: u32 = 0x6d0;
const DEC_SPR3: u32 = 0x6d4;

/// Stop/reset fields of `libmpeg_ResetIpu`.
const DEC_F1B0: u32 = 0x1b0;
const DEC_RESET_FLAG: u32 = 0x818;

/// Reference-block slot table used by `libmpeg_FetchRefBlocks`.
const DEC_SLOT_INDEX: u32 = 0x810;
const REF_SLOT_STRIDE: u32 = 0x140;
const REF_F0: u32 = 0x590;
const REF_SLOT_FIRST: u32 = 0x598;
const REF_SLOT_SECOND: u32 = 0x5a8;
const REF_SLOT_COUNT: u32 = 0x6bc;

/// Hardware registers.
const D_ENABLER: u32 = 0x1000_f520;
const D_ENABLEW: u32 = 0x1000_f590;
const D3_CHCR: u32 = 0x1000_b000;
const D3_QWC: u32 = 0x1000_b020;
const D4_CHCR: u32 = 0x1000_b400;
const D4_QWC: u32 = 0x1000_b420;
const D4_TADR: u32 = 0x1000_b430;
const D9_CHCR: u32 = 0x1000_d400;
const D9_QWC: u32 = 0x1000_d420;
const D9_TADR: u32 = 0x1000_d430;
const D9_SADR: u32 = 0x1000_d480;
const IPU_CTRL: u32 = 0x1000_2010;

/// Error message strings (`.rodata`).
const MSG_ALIGNMENT: u32 = 0x0049_7c68;
const MSG_SECOND_FIELD_MISSING: u32 = 0x0049_7cc8;
const FMT_MPEG_ERROR: u32 = 0x0049_7ce8;

/// Loop back-edge heads (events resume at the old heads).
const GET_PICTURE_HEADER_HEAD: u32 = 0x0040_2e70;
const GET_PICTURE_LOOP_HEAD: u32 = 0x0040_2e68;
const BS_DMA_LOOP_HEAD: u32 = 0x0040_3540;
const FETCH_REF_LOOP_HEAD: u32 = 0x0040_89e8;

/// DMA tag chain constants.
const DMA_ADDR_MASK: u32 = 0x0fff_ffff;
const DMA_CHUNK: u32 = 0x000f_ff40;
const REF_TAG_ADDR: u32 = 0x2052_6fc0;
const REF_TAGR_ADDR: u32 = 0x0052_6fc0;
const REF_TAG_FIRST_WORD: u64 = 0x3000_0030;
const REF_TAG_SECOND_WORD: u64 = 0x30;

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

/// `libmpeg_Errorf`'s lent block: the old body's `0x120`-byte frame, the `0x100`-byte message
/// buffer at its start (the slack keeps an overlong message out of the caller's frame).
const ERRORF_BUFFER: u32 = 0x120;

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

// --- libmpeg_GetPictureCommon (0x00402e10). ----------------------------------------------------

/// `int libmpeg_decodeUntilPicture(Mpeg* mpeg)` (0x402e10): clear the end flag, reject a
/// misaligned output address through `libmpeg_Errorf` (returning -1), then loop: find the next
/// picture header (types 0..4, with the decoder's header-match/MPEG-1 retry), dispatch type 0
/// to `libmpeg_FlushPendingPicture`, types 1/2/3/4 to `libmpeg_DecodePicture` with the per-type
/// counters and limits, and return 1 once a picture is output (`+0x820`) or the end flag (`+0`)
/// is set.
pub fn libmpeg_get_picture_common(c: &mut Cpu, mpeg_full: u64) -> R<u64> {
    let mpeg = mpeg_full as u32;
    let dec = c.lw(mpeg.wrapping_add(MPEG_DECODER)) as u32;
    let dec_full = sx(dec);
    let d8 = c.lw(dec.wrapping_add(DEC_OUTPUT_ADDR));
    c.sw(dec.wrapping_add(DEC_END), 0);
    if (d8 & 0x3f) != 0 {
        call_full(
            c,
            LIBMPEG_ERRORF,
            [dec_full, MSG_ALIGNMENT as u64, d8, 0, 0, 0, 0, 0],
        )?;
        return Ok(u64::MAX);
    }
    c.sw(dec.wrapping_add(DEC_OUTPUT_FLAG), 0);
    let mut pic_result: u64 = 0;
    let mut pic_type: u64 = 1;
    loop {
        if pic_result != u64::MAX {
            loop {
                pic_type = call_full(c, LIBMPEG_GET_HEADER, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
                if pic_type == 0 {
                    break;
                }
                if c.lw(dec.wrapping_add(DEC_STRUCT)) == c.lw(dec.wrapping_add(DEC_D4)) {
                    break;
                }
                if c.lw(dec.wrapping_add(DEC_MPEG1)) == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, GET_PICTURE_HEADER_HEAD);
                }
            }
        }
        if pic_type < 5 {
            match pic_type {
                0 => {
                    call_full(c, LIBMPEG_FLUSH_PENDING, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
                    c.sw(dec.wrapping_add(DEC_END), 1);
                }
                1 => {
                    c.sw(dec.wrapping_add(DEC_COUNT_B), 0);
                    c.sw(dec.wrapping_add(DEC_COUNT_P), 0);
                    c.sw(dec.wrapping_add(DEC_COUNT_I), 0);
                    let limit = c.lw(dec.wrapping_add(DEC_LIMIT_I));
                    pic_result = call_full(
                        c,
                        LIBMPEG_DECODE_PICTURE,
                        [mpeg_full, 0, limit, 0, 0, 0, 0, 0],
                    )?;
                    let n = c.lw(dec.wrapping_add(DEC_COUNT_I)) as u32;
                    c.sw(dec.wrapping_add(DEC_COUNT_I), sx(n.wrapping_add(1)));
                }
                2 => {
                    let index = c.lw(dec.wrapping_add(DEC_COUNT_P));
                    let limit = c.lw(dec.wrapping_add(DEC_LIMIT_P));
                    pic_result = call_full(
                        c,
                        LIBMPEG_DECODE_PICTURE,
                        [mpeg_full, index, limit, 0, 0, 0, 0, 0],
                    )?;
                    let n = c.lw(dec.wrapping_add(DEC_COUNT_P)) as u32;
                    c.sw(dec.wrapping_add(DEC_COUNT_P), sx(n.wrapping_add(1)));
                }
                3 | 4 => {
                    let index = c.lw(dec.wrapping_add(DEC_COUNT_B));
                    let limit = c.lw(dec.wrapping_add(DEC_LIMIT_B));
                    pic_result = call_full(
                        c,
                        LIBMPEG_DECODE_PICTURE,
                        [mpeg_full, index, limit, 0, 0, 0, 0, 0],
                    )?;
                    let n = c.lw(dec.wrapping_add(DEC_COUNT_B)) as u32;
                    c.sw(dec.wrapping_add(DEC_COUNT_B), sx(n.wrapping_add(1)));
                }
                _ => {}
            }
        }
        if c.lw(dec.wrapping_add(DEC_OUTPUT_FLAG)) != 0 {
            return Ok(1);
        }
        if c.lw(dec.wrapping_add(DEC_END)) != 0 {
            return Ok(1);
        }
        if event_due(c) {
            deliver_event_here(c, GET_PICTURE_LOOP_HEAD);
        }
    }
}

// --- libmpeg_DecodeFramePic (0x00402f80). ------------------------------------------------------

/// `int libmpeg_decodeFramePicture(Mpeg* mpeg, int picIndex, int picLimit)` (0x402f80): a picture
/// within the limit (or with limit -1) initialises the decoder counter, sets up the reference
/// frames and decodes the slices through `libmpeg_DecodePictureSlices`; past the limit it only
/// sets up the reference frames and raises the needs-data callback. Then it queues the output
/// picture, advances/toggles the picture counters and returns the decode result.
pub fn libmpeg_decode_frame_pic(
    c: &mut Cpu,
    mpeg_full: u64,
    arg1_full: u64,
    arg2_full: u64,
) -> R<u64> {
    let mpeg = mpeg_full as u32;
    let dec = c.lw(mpeg.wrapping_add(MPEG_DECODER)) as u32;
    let dec_full = sx(dec);
    let mut flag: u64 = 0;

    let ret: u64 = if arg2_full == u64::MAX || (arg1_full as i64) < (arg2_full as i64) {
        let counted = c.lw(dec.wrapping_add(DEC_F8)) != 0;
        if !counted {
            c.sw(mpeg.wrapping_add(MPEG_FRAME_NO), 0);
            c.sw(dec.wrapping_add(DEC_F8), 1);
        }
        let setup = call_full(c, LIBMPEG_SETUP_REF_FRAMES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        let mut slices = 0u64;
        if setup != 0 {
            let r = call_full(c, LIBMPEG_DECODE_SLICES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
            slices = (0u64 < r) as u64;
        }
        slices
    } else {
        let r = call_full(c, LIBMPEG_SETUP_REF_FRAMES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        flag = 1;
        call_full(c, LIBMPEG_CALLBACK_NODATA, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
        r
    };
    let frames = c.lw(dec.wrapping_add(DEC_FRAMES));
    let frame_count = c.lw(dec.wrapping_add(DEC_F4));
    call_full(
        c,
        LIBMPEG_OUTPUT_PICTURE,
        [dec_full, frames, frame_count, 0, 0, 0, 0, 0],
    )?;
    let base = if c.lw(dec.wrapping_add(DEC_STRUCT)) == 3 {
        c.lw(dec.wrapping_add(DEC_AC))
    } else if flag != 0 {
        c.lw(dec.wrapping_add(DEC_AC))
    } else {
        let v = c.lw(dec.wrapping_add(DEC_F120));
        c.sw(dec.wrapping_add(DEC_F120), (v < 1) as u64);
        c.lw(dec.wrapping_add(DEC_AC))
    };
    let frames_now = c.lw(dec.wrapping_add(DEC_FRAMES));
    let diff = sx((frames_now as u32).wrapping_sub(base as u32));
    c.sw(mpeg.wrapping_add(MPEG_FRAME_NO), diff);
    if c.lw(dec.wrapping_add(DEC_F120)) == 0 {
        let next_frames = sx((c.lw(dec.wrapping_add(DEC_FRAMES)) as u32).wrapping_add(1));
        let next_count = sx((c.lw(dec.wrapping_add(DEC_F4)) as u32).wrapping_add(1));
        c.sw(dec.wrapping_add(DEC_FRAMES), next_frames);
        c.sw(dec.wrapping_add(DEC_F4), next_count);
    }
    Ok(ret)
}

// --- libmpeg_DecodePicture (0x00403098). -------------------------------------------------------

/// `int libmpeg_decodePicture(Mpeg* mpeg, int picIndex, int picLimit)` (0x403098): frame pictures
/// (`+0x174 == 3`) go to `libmpeg_DecodeFramePic`, all other structures to
/// `libmpeg_DecodeFieldPic`, forwarding the whole `mpeg`, `picIndex` and `picLimit` lanes.
pub fn libmpeg_decode_picture(c: &mut Cpu, mpeg_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let mpeg = mpeg_full as u32;
    let dec = c.lw(mpeg.wrapping_add(MPEG_DECODER)) as u32;
    let target = if c.lw(dec.wrapping_add(DEC_STRUCT)) == 3 {
        LIBMPEG_DECODE_FRAME
    } else {
        LIBMPEG_DECODE_FIELD
    };
    call_full(c, target, [mpeg_full, a1_full, a2_full, 0, 0, 0, 0, 0])
}

// --- libmpeg_DecodeFieldPic (0x004030e0). ------------------------------------------------------

/// `int libmpeg_decodeFieldPair(Mpeg* mpeg, int picIndex, int picLimit)` (0x4030e0): decodes the
/// first field (within the limit), finds the next picture header (a failed header flushes the
/// held picture and returns 0), checks the second field's expected structure (`2` when `+0xd4`
/// is 1, else `1`; mismatch returns -1), decodes the second field when the limit allows, queues
/// the output, advances the counters and raises the needs-data callback when the pair was
/// skipped. Returns 1 when the second field was decoded, else 0.
pub fn libmpeg_decode_field_pic(c: &mut Cpu, mpeg_full: u64, a1_full: u64, a2_full: u64) -> R<u64> {
    let mpeg = mpeg_full as u32;
    let dec = c.lw(mpeg.wrapping_add(MPEG_DECODER)) as u32;
    let dec_full = sx(dec);
    c.sw(dec.wrapping_add(DEC_F120), 0);
    let flag = a2_full == u64::MAX || (a1_full as i64) < (a2_full as i64);
    let counted = c.lw(dec.wrapping_add(DEC_F8)) != 0;
    if !counted {
        c.sw(mpeg.wrapping_add(MPEG_FRAME_NO), 0);
        c.sw(dec.wrapping_add(DEC_F8), 1);
    }
    let setup1 = call_full(c, LIBMPEG_SETUP_REF_FRAMES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    if setup1 != 0 && flag {
        call_full(c, LIBMPEG_DECODE_SLICES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(dec.wrapping_add(DEC_F120), 1);
    let header = call_full(c, LIBMPEG_GET_HEADER, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mut s4 = 0u64;
    let ret = if header == 0 {
        call_full(c, LIBMPEG_FLUSH_PENDING, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_END), 1);
        0u64
    } else {
        let d4 = c.lw(dec.wrapping_add(DEC_D4));
        let expected = if (d4 ^ 1) != 0 { 1u64 } else { 2u64 };
        if c.lw(dec.wrapping_add(DEC_STRUCT)) != expected {
            u64::MAX
        } else {
            let setup2 = call_full(c, LIBMPEG_SETUP_REF_FRAMES, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
            if setup2 != 0 && flag {
                let r = call_full(c, LIBMPEG_DECODE_SLICES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
                if r != 0 {
                    s4 = 1;
                }
            }
            let frames = c.lw(dec.wrapping_add(DEC_FRAMES));
            let f4 = c.lw(dec.wrapping_add(DEC_F4));
            call_full(
                c,
                LIBMPEG_OUTPUT_PICTURE,
                [dec_full, frames, f4, 0, 0, 0, 0, 0],
            )?;
            let frames_now = c.lw(dec.wrapping_add(DEC_FRAMES));
            let ac = c.lw(dec.wrapping_add(DEC_AC));
            c.sw(dec.wrapping_add(DEC_F120), 0);
            let diff = sx((frames_now as u32).wrapping_sub(ac as u32));
            c.sw(mpeg.wrapping_add(MPEG_FRAME_NO), diff);
            let next_frames = sx((c.lw(dec.wrapping_add(DEC_FRAMES)) as u32).wrapping_add(1));
            let next_count = sx((c.lw(dec.wrapping_add(DEC_F4)) as u32).wrapping_add(1));
            c.sw(dec.wrapping_add(DEC_FRAMES), next_frames);
            c.sw(dec.wrapping_add(DEC_F4), next_count);
            if !flag {
                call_full(c, LIBMPEG_CALLBACK_NODATA, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
            }
            s4
        }
    };
    Ok(ret)
}

// --- libmpeg_ResetMpeg1Flag (0x004032a8). ------------------------------------------------------

/// `void libmpeg_resetToMpeg1(int* dec)` (0x4032a8): clear the MPEG-1 flag (`+0x848`) and tail-call
/// `libmpeg_SetIpuMpeg1Bit(1)`.
pub fn libmpeg_reset_mpeg1_flag(c: &mut Cpu, this: u32) -> R<()> {
    c.sw(this.wrapping_add(DEC_MPEG1), 0);
    call_full(c, LIBMPEG_SET_IPU_MPEG1, [1, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- libmpeg_OutputLastPicture (0x004032b8). ---------------------------------------------------

/// `void libmpeg_outputHeldPicture(int* dec)` (0x4032b8): when the incomplete-field flag
/// (`+0x120`) is set report the missing second field through `libmpeg_Error`; otherwise output the
/// held frame (`libmpeg_OutputFrame` for structure 3) or field pair (`libmpeg_OutputFieldPair`)
/// with picture index `+0x118` minus one; clear the flag.
pub fn libmpeg_output_last_picture(c: &mut Cpu, dec_full: u64) -> R<()> {
    let dec = dec_full as u32;
    let pending_error = c.lw(dec.wrapping_add(DEC_F120));
    let frames = c.lw(dec.wrapping_add(DEC_FRAMES));
    if pending_error != 0 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, MSG_SECOND_FIELD_MISSING as u64, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(dec.wrapping_add(DEC_F120), 0);
    } else {
        let last = sx((frames as u32).wrapping_sub(1));
        if c.lw(dec.wrapping_add(DEC_STRUCT)) == 3 {
            let first = c.lw(dec.wrapping_add(DEC_PIC_FIRST));
            call_full(
                c,
                LIBMPEG_OUTPUT_FRAME,
                [dec_full, first, last, 0, 0, 0, 0, 0],
            )?;
            c.sw(dec.wrapping_add(DEC_F120), 0);
        } else {
            let first = c.lw(dec.wrapping_add(DEC_FIELD_FIRST));
            let second = c.lw(dec.wrapping_add(DEC_FIELD_SECOND));
            call_full(
                c,
                LIBMPEG_OUTPUT_FIELD_PAIR,
                [dec_full, first, second, last, 0, 0, 0, 0],
            )?;
            c.sw(dec.wrapping_add(DEC_F120), 0);
        }
    }
    Ok(())
}

// --- libmpeg_InitSprBuffers (0x00403338). ------------------------------------------------------

/// `void libmpeg_setupScratchpad(int* dec)` (0x403338): switch the IPU to MPEG-1
/// (`libmpeg_SetIpuMpeg1Bit(1)`), point the four scratchpad buffer slots at `0x70000000`,
/// `0x70001800`, `0x70001b00` and `0x70003300`, and clear the slot index at `+0x810`.
pub fn libmpeg_init_spr_buffers(c: &mut Cpu, this: u32) -> R<()> {
    call_full(c, LIBMPEG_SET_IPU_MPEG1, [1, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(DEC_SPR0), 0x7000_0000);
    c.sw(this.wrapping_add(DEC_SPR1), 0x7000_1800);
    c.sw(this.wrapping_add(DEC_SPR2), 0x7000_1b00);
    c.sw(this.wrapping_add(DEC_SPR3), 0x7000_3300);
    c.sw(this.wrapping_add(DEC_SLOT_INDEX), 0);
    Ok(())
}

// --- libmpeg_FlushPendingPicture (0x00403240). -------------------------------------------------

/// `int libmpeg_flushHeldPicture(Mpeg* mpeg)` (0x403240): when the decoder's held-picture words
/// (`+4` and `+8`) are both set, output it with `libmpeg_OutputLastPicture`, set the handle frame
/// number (`mpeg+8`) to `dec[0x118] - dec[0xac]`, clear `dec+4` and return 1; otherwise 0.
pub fn libmpeg_flush_pending_picture(c: &mut Cpu, this: u32) -> R<u64> {
    let dec = c.lw(this.wrapping_add(MPEG_DECODER)) as u32;
    if c.lw(dec.wrapping_add(DEC_F4)) != 0 && c.lw(dec.wrapping_add(DEC_F8)) != 0 {
        call_full(c, LIBMPEG_OUTPUT_LAST, [sx(dec), 0, 0, 0, 0, 0, 0, 0])?;
        let frames = c.lw(dec.wrapping_add(DEC_FRAMES));
        let ac = c.lw(dec.wrapping_add(DEC_AC));
        let diff = sx((frames as u32).wrapping_sub(ac as u32));
        c.sw(this.wrapping_add(MPEG_FRAME_NO), diff);
        c.sw(dec.wrapping_add(DEC_F4), 0);
        Ok(1)
    } else {
        Ok(0)
    }
}

// --- libmpeg_FetchRefBlocks (0x00408988). ------------------------------------------------------

/// `void libmpeg_startPredictionDma(DecState* dec)` (0x408988): build the two 16-byte DMA tags
/// per reference-block row of slot `+0x810` (stride `0x140`: first/second address lists at
/// `+0x598`/`+0x5a8`, count at `+0x6bc`) at the uncached chain `0x20526fc0`, coding the last
/// row's tag id as 0 and the others as 3, then start the to-scratchpad DMA with interrupts masked
/// (`DIntr`/`EIntr`).
pub fn libmpeg_fetch_ref_blocks(c: &mut Cpu, this: u32) -> R<()> {
    let slot = c.lw(this.wrapping_add(DEC_SLOT_INDEX)) as u32;
    let slot_off = sx(slot.wrapping_mul(REF_SLOT_STRIDE));
    let entry = sx(this.wrapping_add(slot_off as u32));
    let count = c.lw((entry as u32).wrapping_add(REF_SLOT_COUNT));
    let n = count as i64;
    let mut tag_ptr = REF_TAG_ADDR;
    if n > 0 {
        let first_base = sx(this.wrapping_add(REF_SLOT_FIRST));
        let second_base = sx(this.wrapping_add(REF_SLOT_SECOND));
        let last_index = sx((count as u32).wrapping_sub(1));
        let mut i: u64 = 0;
        loop {
            let last = i == last_index;
            let code: u64 = if last { 0 } else { 3 };
            let off = sx((i as u32) << 2);
            let idx = sx((off as u32).wrapping_add(slot_off as u32));
            let second_addr = sx((second_base as u32).wrapping_add(idx as u32));
            let first_addr = sx((first_base as u32).wrapping_add(idx as u32));
            i = sx((i as u32).wrapping_add(1));
            let second = c.lw(second_addr as u32) & DMA_ADDR_MASK as u64;
            let first = c.lw(first_addr as u32) & DMA_ADDR_MASK as u64;
            let more = (i as i64) < n;
            let word0 = (first << 32) | REF_TAG_FIRST_WORD;
            let word1 = (second << 32) | (code << 28) | REF_TAG_SECOND_WORD;
            c.sd(tag_ptr, word0);
            c.sd(tag_ptr.wrapping_add(0x10), word1);
            tag_ptr = tag_ptr.wrapping_add(0x20);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FETCH_REF_LOOP_HEAD);
            }
        }
    }
    let base_f0 = sx(this.wrapping_add(REF_F0));
    let intr = call_full(c, LIBMPEG_DINTR, [0; 8])?;
    let slot2 = c.lw(this.wrapping_add(DEC_SLOT_INDEX)) as u32;
    let slot_off2 = sx(slot2.wrapping_mul(REF_SLOT_STRIDE));
    let entry2 = sx((base_f0 as u32).wrapping_add(slot_off2 as u32));
    let f0 = c.lw(entry2 as u32);
    c.sw(D9_SADR, f0);
    c.sw(D9_TADR, REF_TAGR_ADDR as u64);
    c.sw(D9_QWC, 0);
    c.sw(D9_CHCR, 0x105);
    if intr != 0 {
        call_full(c, LIBMPEG_EINTR, [0; 8])?;
    }
    Ok(())
}

// --- libmpeg_ResetIpu (0x00403398). ------------------------------------------------------------

/// `void libmpeg_stopIpu(DecState* dec)` (0x403398): set `+0x818`, clear `+0x1b0`, mask
/// interrupts (`DIntr`), suspend the DMAC and clear channel 3/4/to-scratchpad CHCRs, resume the
/// DMAC, re-enable interrupts (`EIntr`) when they were on, clear their QWCs, reset the IPU
/// (`IPU_CTRL = 0x40000000`) and tail-call `sceIpuSync(0, 0)`.
pub fn libmpeg_reset_ipu(c: &mut Cpu, this: u32) -> R<()> {
    c.sw(this.wrapping_add(DEC_RESET_FLAG), 1);
    c.sw(this.wrapping_add(DEC_F1B0), 0);
    let intr = call_full(c, LIBMPEG_DINTR, [0; 8])?;
    let enabled = c.lw(D_ENABLER);
    c.sw(D_ENABLEW, enabled | 0x1_0000);
    c.sw(D3_CHCR, 0);
    c.sw(D4_CHCR, 0);
    c.sw(D9_CHCR, 0);
    let enabled = c.lw(D_ENABLER);
    c.sw(D_ENABLEW, enabled & 0xffff_ffff_fffe_ffff);
    if intr != 0 {
        call_full(c, LIBMPEG_EINTR, [0; 8])?;
    }
    c.sw(D3_QWC, 0);
    c.sw(D4_QWC, 0);
    c.sw(D9_QWC, 0);
    c.sw(IPU_CTRL, 0x4000_0000);
    call_full(c, LIBMPEG_IPU_SYNC, [0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- libmpeg_DefaultErrorPrint (0x00403460). ---------------------------------------------------

/// `void libmpeg_printError(int message)` (0x403460): tail-call `scePrintf` with the
/// `"[MPEG ERROR]%s\n"` format and the whole message lane.
pub fn libmpeg_default_error_print(c: &mut Cpu, message_full: u64) -> R<()> {
    call_full(
        c,
        LIBMPEG_SCE_PRINTF,
        [FMT_MPEG_ERROR as u64, message_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- libmpeg_Errorf (0x00403470). --------------------------------------------------------------

/// `void libmpeg_Errorf(Mpeg *m, const char *fmt, ...)` (0x403470): format `fmt` with the
/// forwarded varargs (`a2`, `a3`, `t0`..`t3`) into a `0x100`-byte buffer at the start of a lent
/// `0x120`-byte block and report it through `libmpeg_Error(m, buffer)`. The buffer is lent to
/// that one call.
pub fn libmpeg_errorf(c: &mut Cpu, mpeg_full: u64, fmt_full: u64, varargs: [u64; 6]) -> R<()> {
    lend(c, ERRORF_BUFFER, |c, buf| {
        // The old `sprintf` read its stack argument slots from the caller's `sp`, which is the
        // buffer start.
        sprintf_entry(c, buf, fmt_full as u32, &varargs, buf);
        call_full(c, LIBMPEG_ERROR, [mpeg_full, sx(buf), 0, 0, 0, 0, 0, 0])
    })?;
    Ok(())
}

fn a_libmpeg_errorf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let varargs = [
        c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
    ];
    let r = libmpeg_errorf(c, arg64(c, 0), arg64(c, 1), varargs);
    done_void(c, ra, r);
}

// --- libmpeg_Error (0x004034a8). ---------------------------------------------------------------

/// `void libmpeg_reportError(int* dec, const char* message)` (0x4034a8): when the decoder links
/// back to a handle (`dec+0x858`), the decoder pointer is non-null and the callback flag (`+0xc`)
/// is set, queue the message through `libmpeg_DispatchCallback` in an 8-byte `{0, message}`
/// lent block; otherwise print it through `libmpeg_DefaultErrorPrint`.
pub fn libmpeg_error(c: &mut Cpu, dec_full: u64, message_full: u64) -> R<()> {
    let dec = dec_full as u32;
    let link = c.lw(dec.wrapping_add(DEC_CALLBACK));
    if link != 0 && dec_full != 0 && c.lw(dec.wrapping_add(DEC_CB_FLAG)) != 0 {
        lend(c, 8, |c, block| {
            c.sw(block.wrapping_add(4), message_full);
            c.sw(block, 0);
            call_full(
                c,
                LIBMPEG_DISPATCH_CALLBACK,
                [link, sx(block), 0, 0, 0, 0, 0, 0],
            )
        })?;
    } else {
        call_full(c, LIBMPEG_PRINT_ERROR, [message_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- libmpeg_AddBsDmaChain (0x00403500). -------------------------------------------------------

/// `void libmpeg_startInputDma(DecState* base, u32 addr, int n)` (0x403500): build a chain of
/// 16-byte DMA tags at the 16-byte-aligned `base + 0x880` area (chunks of at most `0xfff40`
/// bytes, id 3 on all but the last chunk, id 0 on the last), then `FlushCache(0)`, mask
/// interrupts (`DIntr`), point D4_TADR at the chain (`& 0x0fffffff`), clear D4_QWC and start
/// D4_CHCR with `0x105`, re-enabling interrupts (`EIntr`) when they were on.
pub fn libmpeg_add_bs_dma_chain(c: &mut Cpu, base: u32, addr: u32, n_full: u64) -> R<()> {
    let tag_base = ((base.wrapping_add(0x88f)) >> 4) << 4;
    let mut tag_ptr = tag_base;
    let mut addr_cur = addr;
    let mut n = n_full;
    if (n as i64) > 0 {
        loop {
            let chunk = if (DMA_CHUNK as i64) < (n as i64) {
                DMA_CHUNK
            } else {
                n as u32
            };
            let qwords = ((chunk.wrapping_add(0xf) as i32) >> 4) as u32;
            n = sx((n as u32).wrapping_sub(chunk));
            let id: u64 = if n != 0 { 3 } else { 0 };
            let hi = (addr_cur & DMA_ADDR_MASK) as u64;
            let word = (hi << 32) | (id << 28) | (qwords as u64);
            c.sd(tag_ptr, word);
            addr_cur = addr_cur.wrapping_add(chunk);
            let more = (n as i64) > 0;
            tag_ptr = tag_ptr.wrapping_add(0x10);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, BS_DMA_LOOP_HEAD);
            }
        }
    }
    call_full(c, LIBMPEG_FLUSH_CACHE, [0; 8])?;
    let intr = call_full(c, LIBMPEG_DINTR, [0; 8])?;
    c.sw(D4_TADR, (tag_base & DMA_ADDR_MASK) as u64);
    c.sw(D4_QWC, 0);
    c.sw(D4_CHCR, 0x105);
    if intr != 0 {
        call_full(c, LIBMPEG_EINTR, [0; 8])?;
    }
    Ok(())
}

// --- libmpeg_SetPictureSize (0x00403600). ------------------------------------------------------

/// `int libmpeg_setPictureSize(int* picInfo, int width, int height)` (0x403600): store width,
/// height and both in 16-pixel macroblocks (`>> 4`) into `+4`, `+8`, `+0xc`, `+0x10`, and return
/// 1.
pub fn libmpeg_set_picture_size(c: &mut Cpu, pic: u32, width: u32, height: u32) -> R<u64> {
    let w_mb = ((width as i32) >> 4) as u32;
    let h_mb = ((height as i32) >> 4) as u32;
    c.sw(pic.wrapping_add(0xc), sx(w_mb));
    c.sw(pic.wrapping_add(0x10), sx(h_mb));
    c.sw(pic.wrapping_add(0x4), width as u64);
    c.sw(pic.wrapping_add(0x8), height as u64);
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_libmpeg_get_picture_common(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_get_picture_common(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_libmpeg_decode_frame_pic(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_frame_pic(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_libmpeg_decode_picture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_picture(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_libmpeg_decode_field_pic(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_field_pic(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_libmpeg_reset_mpeg1_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_reset_mpeg1_flag(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_output_last_picture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_output_last_picture(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_init_spr_buffers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_init_spr_buffers(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_flush_pending_picture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_flush_pending_picture(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_libmpeg_fetch_ref_blocks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_fetch_ref_blocks(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_reset_ipu(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_reset_ipu(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_default_error_print(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_default_error_print(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_error(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_libmpeg_add_bs_dma_chain(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_add_bs_dma_chain(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_libmpeg_set_picture_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_set_picture_size(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_3470, a_libmpeg_errorf, "libmpeg_Errorf"),
    (
        0x0040_2e10,
        a_libmpeg_get_picture_common,
        "libmpeg_GetPictureCommon",
    ),
    (
        0x0040_2f80,
        a_libmpeg_decode_frame_pic,
        "libmpeg_DecodeFramePic",
    ),
    (
        0x0040_3098,
        a_libmpeg_decode_picture,
        "libmpeg_DecodePicture",
    ),
    (
        0x0040_30e0,
        a_libmpeg_decode_field_pic,
        "libmpeg_DecodeFieldPic",
    ),
    (
        0x0040_32a8,
        a_libmpeg_reset_mpeg1_flag,
        "libmpeg_ResetMpeg1Flag",
    ),
    (
        0x0040_32b8,
        a_libmpeg_output_last_picture,
        "libmpeg_OutputLastPicture",
    ),
    (
        0x0040_3338,
        a_libmpeg_init_spr_buffers,
        "libmpeg_InitSprBuffers",
    ),
    (
        0x0040_3240,
        a_libmpeg_flush_pending_picture,
        "libmpeg_FlushPendingPicture",
    ),
    (
        0x0040_8988,
        a_libmpeg_fetch_ref_blocks,
        "libmpeg_FetchRefBlocks",
    ),
    (0x0040_3398, a_libmpeg_reset_ipu, "libmpeg_ResetIpu"),
    (
        0x0040_3460,
        a_libmpeg_default_error_print,
        "libmpeg_DefaultErrorPrint",
    ),
    (0x0040_34a8, a_libmpeg_error, "libmpeg_Error"),
    (
        0x0040_3500,
        a_libmpeg_add_bs_dma_chain,
        "libmpeg_AddBsDmaChain",
    ),
    (
        0x0040_3600,
        a_libmpeg_set_picture_size,
        "libmpeg_SetPictureSize",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::vectors::{self, Digest};
    use crate::difftest::{DATA, Rng, SP, elf_image, fill, fresh};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_3`).
    const GATE: u32 = DATA + 0x45c0;
    const MAGIC: u32 = 0x5e31_001a;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_DEC_EXIT_AT: u32 = CFG;
    const CFG_DINTR: u32 = CFG + 8;
    /// Nonzero: the sprintf fake runs the owned `sprintf` (folded, as the typed side does).
    const CFG_REAL_SPRINTF: u32 = CFG + 16;
    const FMT: u32 = F + 0x6000;
    const STR_ARG: u32 = F + 0x6100;
    const JOURNAL: u32 = F + 0x200;
    const JOURNAL_CB: u32 = F + 0x240;
    const JOURNAL_ERR: u32 = F + 0x250;
    const SCR_GET_HEADER: u32 = F + 0x1000;
    const SCR_DECODE_PICTURE: u32 = F + 0x1100;
    const SCR_SETUP_REF: u32 = F + 0x1200;
    const SCR_DECODE_SLICES: u32 = F + 0x1300;
    const SCR_DECODE_FRAME: u32 = F + 0x1400;
    const SCR_DECODE_FIELD: u32 = F + 0x1500;
    const PIC: u32 = F + 0x3000;
    const MPEG: u32 = F + 0x4000;
    const DEC: u32 = F + 0x5000;
    const CB_OBJ: u32 = F + 0x7000;
    const TAG_AREA: u32 = F + 0x20000;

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

    fn script_reset(c: &mut Cpu, base: u32, vals: &[u64]) {
        c.bus.write32(base, 0);
        for i in 0..16 {
            c.bus
                .write64(base + 8 + 8 * i as u32, vals.get(i).copied().unwrap_or(0));
        }
    }

    fn script_next(c: &mut Cpu, base: u32) -> u64 {
        let n = c.bus.read32(base);
        c.bus.write32(base, n.wrapping_add(1));
        if n < 16 {
            c.bus.read64(base + 8 + 8 * n as u32)
        } else {
            0
        }
    }

    fn armed(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn clear_caller(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        let ra = c.g[RA][0];
        clear_caller(c);
        c.g[V0][0] = v;
        c.pc = ra as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! leaf_fake {
        ($name:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if !armed(c) {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                answer(c, 0);
            }
        };
    }

    macro_rules! script_fake {
        ($name:ident, $gen:ident, $scr:expr) => {
            fn $name(c: &mut Cpu) {
                if !armed(c) {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                let v = script_next(c, $scr);
                answer(c, v);
            }
        };
    }

    leaf_fake!(fake_errorf, f_00403470__generated);
    leaf_fake!(fake_flush_pending, f_00403240__generated);
    leaf_fake!(fake_output_picture, f_00407e90__generated);
    leaf_fake!(fake_callback_nodata, f_00402c80__generated);
    leaf_fake!(fake_output_frame, f_004086c0__generated);
    leaf_fake!(fake_output_field_pair, f_004087d0__generated);
    leaf_fake!(fake_output_last, f_004032b8__generated);
    leaf_fake!(fake_set_ipu, f_00405b48__generated);
    leaf_fake!(fake_eintr, f_0042c0c0__generated);
    leaf_fake!(fake_sce_ipu_sync, f_00409638__generated);
    leaf_fake!(fake_flush_cache, f_00424020__generated);
    leaf_fake!(fake_sce_printf, f_00425c60__generated);
    leaf_fake!(fake_default_error_print, f_00403460__generated);

    script_fake!(fake_get_header, f_00407520__generated, SCR_GET_HEADER);
    script_fake!(fake_decode_frame, f_00402f80__generated, SCR_DECODE_FRAME);
    script_fake!(fake_decode_field, f_004030e0__generated, SCR_DECODE_FIELD);
    script_fake!(fake_setup_ref, f_00407f20__generated, SCR_SETUP_REF);
    script_fake!(fake_decode_slices, f_00407dc0__generated, SCR_DECODE_SLICES);

    fn fake_decode_picture(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_decode_picture),
                ssx3_ee::s15::f_00403098__generated,
            );
        }
        let n = c.bus.read32(SCR_DECODE_PICTURE);
        let mpeg = c.g[A0][0] as u32;
        let exit_at = c.bus.read32(CFG_DEC_EXIT_AT);
        let v = script_next(c, SCR_DECODE_PICTURE);
        if exit_at != 0 && n.wrapping_add(1) == exit_at {
            let dec = c.bus.read32(mpeg.wrapping_add(MPEG_DECODER));
            c.bus.write32(dec.wrapping_add(DEC_OUTPUT_FLAG), 1);
        }
        answer(c, v);
    }

    fn fake_dispatch_callback(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_dispatch_callback),
                ssx3_ee::s15::f_00402c30__generated,
            );
        }
        let ptr = c.g[A1][0] as u32;
        let w0 = c.bus.read32(ptr);
        let w1 = c.bus.read32(ptr.wrapping_add(4));
        c.bus.write64(JOURNAL_CB, w0 as u64);
        c.bus.write64(JOURNAL_CB + 8, w1 as u64);
        answer(c, 0);
    }

    fn fake_error(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s15::f_004034a8__generated,
            );
        }
        let ptr = c.g[A1][0] as u32;
        let w = if ptr != 0 { c.bus.read32(ptr) } else { 0 };
        // The whole C string (FNV-1a), so a changed message text shows up in the comparison.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        if ptr != 0 {
            for k in 0..0x200u32 {
                let b = c.bus.read8(ptr.wrapping_add(k));
                if b == 0 {
                    break;
                }
                h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
            }
        }
        c.bus.write64(JOURNAL_ERR, h);
        c.bus.write64(JOURNAL_ERR + 8, w as u64);
        answer(c, 0);
    }

    /// The owned `sprintf` the typed `libmpeg_Errorf` runs natively, as the old side's callee.
    fn real_sprintf(c: &mut Cpu) {
        let (dest, fmt) = (arg(c, 0), arg(c, 1));
        let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
        let slots = [A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let n = ssx3_game_sys::printf::sprintf_entry(c, dest, fmt, &slots, sp);
        c.g[V0][0] = n as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sprintf(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        if c.bus.read32(CFG_REAL_SPRINTF) != 0 {
            return fakes::fold(c, real_sprintf);
        }
        let dest = c.g[A0][0] as u32;
        c.bus.write32(dest, 0x1234_5678);
        let lanes = [
            c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
        ];
        for (i, v) in lanes.iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, *v);
        }
        answer(c, 0);
    }

    fn fake_dintr(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_dintr),
                ssx3_ee::s15::f_0042c078__generated,
            );
        }
        let v = c.bus.read64(CFG_DINTR);
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403470),
                fake_errorf,
                prev_cell(fake_errorf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407520),
                fake_get_header,
                prev_cell(fake_get_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403240),
                fake_flush_pending,
                prev_cell(fake_flush_pending),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403098),
                fake_decode_picture,
                prev_cell(fake_decode_picture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402F80),
                fake_decode_frame,
                prev_cell(fake_decode_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004030E0),
                fake_decode_field,
                prev_cell(fake_decode_field),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407F20),
                fake_setup_ref,
                prev_cell(fake_setup_ref),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407DC0),
                fake_decode_slices,
                prev_cell(fake_decode_slices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407E90),
                fake_output_picture,
                prev_cell(fake_output_picture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C80),
                fake_callback_nodata,
                prev_cell(fake_callback_nodata),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
                fake_dispatch_callback,
                prev_cell(fake_dispatch_callback),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004086C0),
                fake_output_frame,
                prev_cell(fake_output_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004087D0),
                fake_output_field_pair,
                prev_cell(fake_output_field_pair),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
                fake_error,
                prev_cell(fake_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004032B8),
                fake_output_last,
                prev_cell(fake_output_last),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00405B48),
                fake_set_ipu,
                prev_cell(fake_set_ipu),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C078),
                fake_dintr,
                prev_cell(fake_dintr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C0C0),
                fake_eintr,
                prev_cell(fake_eintr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409638),
                fake_sce_ipu_sync,
                prev_cell(fake_sce_ipu_sync),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424020),
                fake_flush_cache,
                prev_cell(fake_flush_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00425C60),
                fake_sce_printf,
                prev_cell(fake_sce_printf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403460),
                fake_default_error_print,
                prev_cell(fake_default_error_print),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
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

    fn check_hw(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
        regs: &[u32],
    ) {
        for seed in 0..seeds {
            // The old body runs only with the oracle; the typed side's registers are the
            // seed's outcome (the harness's RAM digest does not see them).
            let mut a = (!vectors::replay()).then(|| {
                let mut a = fresh();
                setup(&mut a, seed);
                old(&mut a);
                a
            });
            let mut b = fresh();
            setup(&mut b, seed);
            typed(&mut b);
            let mut d = Digest::default();
            for &reg in regs {
                let value = b.bus.read32(reg);
                d.u64((reg as u64) << 32 | value as u64);
                if let Some(a) = &mut a {
                    assert_eq!(
                        a.bus.read32(reg),
                        value,
                        "seed {seed}: hardware register {reg:#x}"
                    );
                }
            }
            vectors::check_outcome(seed, &d);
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

    // --- libmpeg_GetPictureCommon. -------------------------------------------------------------
    // Reached: misaligned output address error path (including high-bit value lane); switch cases
    // 0, 1, 2, 3 and 4; header type >= 5 (no switch) including noncanonical high-only nonzero;
    // header retry loop (dec[0x848] nonzero: two headers then 0) and header match break
    // (dec[0x174] == dec[0xd4]); decoder returning -1 (re-dispatch without finding a header);
    // exit through dec[0x820] set by the decoder and through dec[0] set by case 0. Not reached:
    // event back-edge delivery (native code charges no cycles, so no event is due).

    pair_u64!(
        old_get_picture_common,
        new_get_picture_common,
        ssx3_ee::s15::f_00402e10__generated,
        a_libmpeg_get_picture_common
    );

    #[test]
    fn libmpeg_get_picture_common_boundary() {
        const ENTRY: u32 = 0x0040_2e10;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            elf_image(c);
            put32(c, MPEG + MPEG_DECODER, DEC);
            fill(c, &mut r, DEC, 0x850 / 4);
            let scenario = seed % 12;
            let d8 = if scenario == 0 {
                let low = 1 + seed % 63;
                if (seed / 12) % 2 == 0 {
                    0x8000_0000 | low
                } else {
                    (r.next_u32() & !0x3f) | low
                }
            } else {
                r.next_u32() & !0x3f
            };
            put32(c, DEC + DEC_OUTPUT_ADDR, d8);
            put32(c, DEC + DEC_OUTPUT_FLAG, r.next_u32() | 1);
            put32(c, DEC, r.next_u32() | 1);
            let counter = r.next_u32() % 6;
            put32(c, DEC + DEC_D4, counter);
            let structure = if scenario == 9 { counter } else { counter ^ 1 };
            put32(c, DEC + DEC_STRUCT, structure);
            put32(
                c,
                DEC + DEC_MPEG1,
                if scenario == 8 {
                    1
                } else if scenario == 9 {
                    5
                } else {
                    0
                },
            );
            put32(c, CFG_DEC_EXIT_AT, 0);
            script_reset(c, SCR_GET_HEADER, &[]);
            script_reset(c, SCR_DECODE_PICTURE, &[]);
            match scenario {
                1 => script_reset(c, SCR_GET_HEADER, &[0]),
                2 => {
                    script_reset(c, SCR_GET_HEADER, &[1, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0]);
                }
                3 => {
                    script_reset(c, SCR_GET_HEADER, &[2, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0]);
                }
                4 => {
                    script_reset(c, SCR_GET_HEADER, &[3, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0]);
                }
                5 => {
                    script_reset(c, SCR_GET_HEADER, &[4, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0]);
                }
                6 => {
                    script_reset(c, SCR_GET_HEADER, &[1, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[u64::MAX, 0]);
                }
                7 => {
                    script_reset(c, SCR_GET_HEADER, &[2]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0]);
                    put32(c, CFG_DEC_EXIT_AT, 1);
                }
                8 => {
                    script_reset(c, SCR_GET_HEADER, &[2, 2, 0]);
                }
                9 => {
                    script_reset(c, SCR_GET_HEADER, &[3, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0]);
                }
                10 => {
                    script_reset(c, SCR_GET_HEADER, &[2, 0]);
                    script_reset(c, SCR_DECODE_PICTURE, &[0x1_0000_0000]);
                }
                11 => {
                    script_reset(c, SCR_GET_HEADER, &[0x1_0000_0000, 0]);
                }
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | MPEG as u64;
        };
        fakes::boundary(old_get_picture_common, new_get_picture_common, 48, &setup);
    }

    // --- libmpeg_DecodeFramePic. ---------------------------------------------------------------
    // Reached: unlimited (limit -1), in-limit (a1 < a2 signed, including negative and high-only
    // lanes) and skipped (equal, greater, low-word-equal high-word greater) paths; decoder
    // counted/uncounted init storing mpeg+8; setup result zero/nonzero; slices result zero,
    // one and high-only nonzero (unsigned whole compare); output type 3 and non-3; toggling
    // dec[0x120] for non-skipped non-3, with dec[0x120] both zero and nonzero; counter advance
    // only when dec[0x120] is zero.

    pair_u64!(
        old_decode_frame_pic,
        new_decode_frame_pic,
        ssx3_ee::s15::f_00402f80__generated,
        a_libmpeg_decode_frame_pic
    );

    #[test]
    fn libmpeg_decode_frame_pic_boundary() {
        const ENTRY: u32 = 0x0040_2f80;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            put32(c, MPEG + MPEG_DECODER, DEC);
            fill(c, &mut r, DEC, 0x200 / 4);
            put32(c, MPEG + MPEG_FRAME_NO, r.next_u32());
            let dec8_zero = (seed / 8) % 2 == 0;
            put32(
                c,
                DEC + DEC_F8,
                if dec8_zero { 0 } else { r.next_u32() | 1 },
            );
            put32(
                c,
                DEC + DEC_STRUCT,
                if (seed / 4) % 2 == 0 {
                    3
                } else {
                    r.next_u32() % 5
                },
            );
            put32(
                c,
                DEC + DEC_F120,
                if (seed / 2) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            put32(c, DEC + DEC_F4, r.next_u32());
            put32(c, DEC + DEC_AC, r.next_u32());
            put32(c, DEC + DEC_FRAMES, r.next_u32());
            let setup1: u64 = if (seed / 16) % 2 == 0 {
                0
            } else if seed % 2 == 0 {
                1
            } else {
                0x1_0000_0000
            };
            let slices: u64 = if (seed / 32) % 2 == 0 {
                0
            } else if seed % 2 == 0 {
                1
            } else {
                0x1_0000_0000
            };
            script_reset(c, SCR_SETUP_REF, &[setup1]);
            script_reset(c, SCR_DECODE_SLICES, &[slices]);
            let (a1, a2) = match seed % 8 {
                0 => (full64(&mut r), u64::MAX),
                1 => {
                    let x = 1 + r.next_u32() % 0x1000;
                    (x as u64 - 1, x as u64)
                }
                2 => (0xffff_ffff_ffff_ffef, 0xffff_ffff_ffff_fff0),
                3 => (5, 0x1_0000_0005),
                4 => (7, 7),
                5 => (8, 7),
                6 => (0x1_0000_0005, 5),
                _ => (u64::MAX, 0),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | MPEG as u64;
            c.g[A1][0] = a1;
            c.g[A2][0] = a2;
        };
        fakes::boundary(old_decode_frame_pic, new_decode_frame_pic, 64, &setup);
    }

    // --- libmpeg_DecodePicture. -----------------------------------------------------------------
    // Reached: structure 3 (frame) and other structures (field), forwarding whole a0/a1/a2 lanes
    // and returning the chosen callee's whole v0.

    pair_u64!(
        old_decode_picture,
        new_decode_picture,
        ssx3_ee::s15::f_00403098__generated,
        a_libmpeg_decode_picture
    );

    #[test]
    fn libmpeg_decode_picture_boundary() {
        const ENTRY: u32 = 0x0040_3098;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            put32(c, MPEG + MPEG_DECODER, DEC);
            fill(c, &mut r, DEC, 0x200 / 4);
            let structure = if seed % 2 == 0 {
                3
            } else {
                [0u32, 1, 2, 4, 0xffff_ffff][(seed / 2 % 5) as usize]
            };
            put32(c, DEC + DEC_STRUCT, structure);
            script_reset(c, SCR_DECODE_FRAME, &[full64(&mut r)]);
            script_reset(c, SCR_DECODE_FIELD, &[full64(&mut r)]);
            c.g[A0][0] = high_bits(&mut r, seed) | MPEG as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
        };
        fakes::boundary(old_decode_picture, new_decode_picture, 64, &setup);
    }

    // --- libmpeg_DecodeFieldPic. ---------------------------------------------------------------
    // Reached: limit -1, in-limit and over-limit (whole signed a1/a2 lanes, including low-word
    // equal high-word cases); dec[8] zero/nonzero init; setup1 result zero/nonzero and slice
    // call when the pair is in limit; header failure (flush + end flag, return 0) and header
    // success with noncanonical nonzero; matching and mismatching second-field structure for
    // d4 = 0/1/2; setup2 result zero/nonzero; second slices result zero/nonzero; output picture
    // and counter stores; missing callback only when over the limit.

    pair_u64!(
        old_decode_field_pic,
        new_decode_field_pic,
        ssx3_ee::s15::f_004030e0__generated,
        a_libmpeg_decode_field_pic
    );

    #[test]
    fn libmpeg_decode_field_pic_boundary() {
        const ENTRY: u32 = 0x0040_30e0;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            put32(c, MPEG + MPEG_DECODER, DEC);
            fill(c, &mut r, DEC, 0x200 / 4);
            put32(c, MPEG + MPEG_FRAME_NO, r.next_u32());
            let mut x = seed;
            let limit_mode = x % 3;
            x /= 3;
            let dec8_zero = x % 2 == 0;
            x /= 2;
            let setup1_zero = x % 2 == 0;
            x /= 2;
            let header_fail = x % 2 == 0;
            x /= 2;
            let match_struct = x % 2 == 0;
            x /= 2;
            let setup2_zero = x % 2 == 0;
            x /= 2;
            let slices2_zero = x % 2 == 0;
            put32(
                c,
                DEC + DEC_F8,
                if dec8_zero { 0 } else { r.next_u32() | 1 },
            );
            let d4 = [0u32, 1, 2][(seed / 2 % 3) as usize];
            put32(c, DEC + DEC_D4, d4);
            let expected = if d4 == 1 { 2u32 } else { 1u32 };
            let structure = if match_struct {
                expected
            } else if seed % 2 == 0 {
                expected.wrapping_add(1)
            } else {
                0xffff_ffff
            };
            put32(c, DEC + DEC_STRUCT, structure);
            put32(c, DEC, r.next_u32());
            put32(c, DEC + DEC_F4, r.next_u32());
            put32(c, DEC + DEC_AC, r.next_u32());
            put32(c, DEC + DEC_FRAMES, r.next_u32());
            put32(c, DEC + DEC_F120, r.next_u32());
            let setup1: u64 = if setup1_zero {
                0
            } else if seed % 2 == 0 {
                1
            } else {
                0x1_0000_0000
            };
            let setup2: u64 = if setup2_zero {
                0
            } else if seed % 2 == 0 {
                1
            } else {
                0x1_0000_0000
            };
            let slices2: u64 = if slices2_zero {
                0
            } else if seed % 2 == 0 {
                1
            } else {
                0x1_0000_0000
            };
            let header: u64 = if header_fail {
                0
            } else if seed % 2 == 0 {
                1
            } else {
                0x1_0000_0000
            };
            script_reset(c, SCR_SETUP_REF, &[setup1, setup2]);
            script_reset(c, SCR_DECODE_SLICES, &[0x1_0000_0000, slices2]);
            script_reset(c, SCR_GET_HEADER, &[header]);
            let (a1, a2) = match limit_mode {
                0 => (full64(&mut r), u64::MAX),
                1 => {
                    if seed % 2 == 0 {
                        (5, 0x1_0000_0005)
                    } else {
                        (0xffff_ffff_ffff_ffef, 0xffff_ffff_ffff_fff0)
                    }
                }
                _ => {
                    if seed % 2 == 0 {
                        (0x1_0000_0005, 5)
                    } else {
                        (0xffff_ffff_ffff_fff0, 0xffff_ffff_ffff_ffef)
                    }
                }
            };
            c.g[A0][0] = high_bits(&mut r, seed) | MPEG as u64;
            c.g[A1][0] = a1;
            c.g[A2][0] = a2;
        };
        fakes::boundary(old_decode_field_pic, new_decode_field_pic, 192, &setup);
    }

    // --- libmpeg_ResetMpeg1Flag. ---------------------------------------------------------------
    // Reached: the single straight-line path (clear +0x848, tail-call SetIpuMpeg1Bit(1)); incoming
    // high bits ignored.

    pair_void!(
        old_reset_mpeg1,
        new_reset_mpeg1,
        ssx3_ee::s15::f_004032a8__generated,
        a_libmpeg_reset_mpeg1_flag
    );

    #[test]
    fn libmpeg_reset_mpeg1_flag_boundary() {
        const ENTRY: u32 = 0x0040_32a8;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            put32(c, DEC + DEC_MPEG1, r.next_u32() | 1);
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
        };
        fakes::boundary(old_reset_mpeg1, new_reset_mpeg1, 32, &setup);
    }

    // --- libmpeg_OutputLastPicture. ------------------------------------------------------------
    // Reached: pending-error report path; frame output (structure 3); field-pair output (all other
    // structures); flag (+0x120) cleared after every path; whole dec lane forwarded.

    pair_void!(
        old_output_last,
        new_output_last,
        ssx3_ee::s15::f_004032b8__generated,
        a_libmpeg_output_last_picture
    );

    #[test]
    fn libmpeg_output_last_picture_boundary() {
        const ENTRY: u32 = 0x0040_32b8;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0x250 / 4);
            let scenario = seed % 3;
            put32(
                c,
                DEC + DEC_F120,
                if scenario == 0 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, DEC + DEC_FRAMES, r.next_u32());
            put32(
                c,
                DEC + DEC_STRUCT,
                if scenario == 1 {
                    3
                } else if scenario == 2 {
                    [0u32, 1, 2, 4][(seed / 3 % 4) as usize]
                } else {
                    r.next_u32()
                },
            );
            put32(c, DEC + DEC_PIC_FIRST, r.next_u32());
            put32(c, DEC + DEC_FIELD_FIRST, r.next_u32());
            put32(c, DEC + DEC_FIELD_SECOND, r.next_u32());
            c.bus.write64(JOURNAL_ERR, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
        };
        fakes::boundary(old_output_last, new_output_last, 48, &setup);
    }

    // --- libmpeg_InitSprBuffers. ---------------------------------------------------------------
    // Reached: the single straight-line path (SetIpuMpeg1Bit(1) then the four scratchpad slots
    // and +0x810 cleared); incoming high bits ignored.

    pair_void!(
        old_init_spr,
        new_init_spr,
        ssx3_ee::s15::f_00403338__generated,
        a_libmpeg_init_spr_buffers
    );

    #[test]
    fn libmpeg_init_spr_buffers_boundary() {
        const ENTRY: u32 = 0x0040_3338;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0x850 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
        };
        fakes::boundary(old_init_spr, new_init_spr, 32, &setup);
    }

    // --- libmpeg_FlushPendingPicture. ----------------------------------------------------------
    // Reached: dec[4] zero (no call, returns 0); dec[4] nonzero and dec[8] zero (no call, returns
    // 0); both nonzero (calls output-held, stores mpeg frame number and clears dec[4], returns 1).

    pair_u64!(
        old_flush_pending,
        new_flush_pending,
        ssx3_ee::s15::f_00403240__generated,
        a_libmpeg_flush_pending_picture
    );

    #[test]
    fn libmpeg_flush_pending_picture_boundary() {
        const ENTRY: u32 = 0x0040_3240;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            put32(c, MPEG + MPEG_DECODER, DEC);
            fill(c, &mut r, DEC, 0x200 / 4);
            put32(c, MPEG + MPEG_FRAME_NO, r.next_u32());
            let scenario = seed % 4;
            put32(
                c,
                DEC + DEC_F4,
                if scenario == 0 { 0 } else { r.next_u32() | 1 },
            );
            put32(
                c,
                DEC + DEC_F8,
                if scenario == 0 || scenario == 1 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            put32(c, DEC + DEC_FRAMES, r.next_u32());
            put32(c, DEC + DEC_AC, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | MPEG as u64;
        };
        fakes::boundary(old_flush_pending, new_flush_pending, 48, &setup);
    }

    // --- libmpeg_FetchRefBlocks. ---------------------------------------------------------------
    // Reached: no rows (count 0, -1, -16, min) and positive rows 1..4 (one and several rows,
    // last-row tag id 0 versus 3), slots 0..2 with stride 0x140, address masks over high bits;
    // DIntr answer zero/nonzero (whole 64-bit low-word-zero high-only and full all-ones too),
    // EIntr tail only when nonzero. Not reached: event back-edge delivery (native no cycles).
    // Hardware registers D9_SADR/D9_TADR/D9_QWC/D9_CHCR are compared explicitly after the run.

    pair_void!(
        old_fetch_ref,
        new_fetch_ref,
        ssx3_ee::s15::f_00408988__generated,
        a_libmpeg_fetch_ref_blocks
    );

    #[test]
    fn libmpeg_fetch_ref_blocks_boundary() {
        const ENTRY: u32 = 0x0040_8988;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0xb00 / 4);
            let slot = seed % 3;
            put32(c, DEC + DEC_SLOT_INDEX, slot);
            let rows =
                [0u32, 0xffff_ffff, 0xffff_fff0, 0x8000_0000, 1, 2, 3, 4][(seed / 3 % 8) as usize];
            put32(c, DEC + slot * REF_SLOT_STRIDE + REF_SLOT_COUNT, rows);
            let intr = [0u64, 1, 0x1_0000_0000, 0xffff_ffff_0000_0001][(seed / 24 % 4) as usize];
            c.bus.write64(CFG_DINTR, intr);
            for reg in [D9_SADR, D9_TADR, D9_QWC, D9_CHCR] {
                c.bus.write32(reg, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
        };
        fakes::boundary(old_fetch_ref, new_fetch_ref, 96, &setup);
        check_hw(
            old_fetch_ref,
            new_fetch_ref,
            96,
            &setup,
            &[D9_SADR, D9_TADR, D9_QWC, D9_CHCR],
        );
    }

    // --- libmpeg_ResetIpu. ---------------------------------------------------------------------
    // Reached: interrupts on (DIntr nonzero -> EIntr) and off (zero), with whole 64-bit DIntr
    // results including low-word-zero high-only; hardware writes to D_ENABLEW, D3/D4/D9 CHCR,
    // D3/D4/D9 QWC and IPU_CTRL, compared explicitly after the run; tail sceIpuSync(0,0).

    pair_void!(
        old_reset_ipu,
        new_reset_ipu,
        ssx3_ee::s15::f_00403398__generated,
        a_libmpeg_reset_ipu
    );

    #[test]
    fn libmpeg_reset_ipu_boundary() {
        const ENTRY: u32 = 0x0040_3398;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0x850 / 4);
            c.bus.write64(
                CFG_DINTR,
                [0u64, 1, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(seed % 4) as usize],
            );
            for reg in [
                D_ENABLER, D_ENABLEW, D3_CHCR, D4_CHCR, D9_CHCR, D3_QWC, D4_QWC, D9_QWC, IPU_CTRL,
            ] {
                c.bus.write32(reg, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
        };
        fakes::boundary(old_reset_ipu, new_reset_ipu, 32, &setup);
        check_hw(
            old_reset_ipu,
            new_reset_ipu,
            32,
            &setup,
            &[
                D_ENABLER, D_ENABLEW, D3_CHCR, D4_CHCR, D9_CHCR, D3_QWC, D4_QWC, D9_QWC, IPU_CTRL,
            ],
        );
    }

    // --- libmpeg_DefaultErrorPrint. ------------------------------------------------------------
    // Reached: the single tail call to scePrintf with the MPEG error format and the whole message
    // lane (including high-only and zero message values).

    pair_void!(
        old_default_error_print,
        new_default_error_print,
        ssx3_ee::s15::f_00403460__generated,
        a_libmpeg_default_error_print
    );

    #[test]
    fn libmpeg_default_error_print_boundary() {
        const ENTRY: u32 = 0x0040_3460;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            let message = match seed % 4 {
                0 => 0,
                1 => full64(&mut r),
                2 => 0x1_0000_0000,
                _ => r.next_u32() as u64,
            };
            c.g[A0][0] = message;
        };
        fakes::boundary(old_default_error_print, new_default_error_print, 32, &setup);
    }

    // --- libmpeg_Errorf. -----------------------------------------------------------------------
    // Reached: formats with the owned `sprintf` (folded on the old side) from a guest format with
    // `%d`, `%s`, `%x`, `%u`, `%c` and `%%` directives over the forwarded a2/a3/t0..t3 lanes
    // (a null `%s` pointer, an empty format, a message of about 0xe0 bytes), then
    // `libmpeg_Error(m, buffer)` with the whole `a0` lane; the Error fake journals the buffer's
    // text. Not reproduced: reading the stack slots past the sixth vararg (both sides read the
    // frame start, which the fixtures never reach).

    pair_void!(
        old_errorf,
        new_errorf,
        ssx3_ee::s15::f_00403470__generated,
        a_libmpeg_errorf
    );

    #[test]
    fn libmpeg_errorf_boundary() {
        const ENTRY: u32 = 0x0040_3470;
        const FORMATS: [&[u8]; 6] = [
            b"mpeg: %d %s %x %u %c %%\0",
            b"%d|%s\0",
            b"plain\0",
            b"\0",
            b"%08x:%-6d:%5u\0",
            b"%d %s %x %u %c %s\0",
        ];
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            c.bus.write32(CFG_REAL_SPRINTF, 1);
            for i in 0..0x100u32 {
                c.bus.write32(SP - 0x400 + 4 * i, 0xa5a5_a5a5);
            }
            c.bus.write64(JOURNAL_ERR, 0);
            c.bus.write64(JOURNAL_ERR + 8, 0);
            for i in 0..8 {
                c.bus.write64(JOURNAL + 8 * i, 0);
            }
            let fmt = FORMATS[(seed as usize) % FORMATS.len()];
            for (i, &b) in fmt.iter().enumerate() {
                c.bus.write8(FMT + i as u32, b);
            }
            // A short string, or one that makes the message about 0xe0 bytes long.
            let text: Vec<u8> = if seed % 5 == 0 {
                (0..0x60u8).map(|k| b'a' + k % 26).chain([0]).collect()
            } else {
                b"snow\0".to_vec()
            };
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(STR_ARG + i as u32, b);
            }
            let fmt_ptr = FMT;
            let str_ptr: u64 = if seed % 7 == 6 { 0 } else { STR_ARG as u64 };
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = fmt_ptr as u64;
            let ints = [
                r.next_u32() as u64,
                r.next_u32() as u64,
                r.next_u32() as u64,
                r.next_u32() as u64,
            ];
            // `%d %s %x %u %c`: a2 int, a3 string, t0 int, t1 uint, t2 char; t3 spare.
            c.g[A2][0] = ints[0];
            c.g[A3][0] = str_ptr;
            c.g[T0][0] = ints[1];
            c.g[T1][0] = ints[2];
            c.g[T2][0] = 0x41 + (ints[3] % 26);
            c.g[T3][0] = str_ptr;
        };
        fakes::boundary(old_errorf, new_errorf, 36, &setup);
    }

    // --- libmpeg_Error. ------------------------------------------------------------------------
    // Reached: null decoder (fallback print); decoder with no callback link (fallback); decoder
    // with link but clear callback flag (fallback); linked decoder with callback flag (dispatch
    // with the 8-byte stack callback block, journaled by the DispatchCallback fake); whole
    // message lane forwarded to the fallback printer.

    pair_void!(
        old_error,
        new_error,
        ssx3_ee::s15::f_004034a8__generated,
        a_libmpeg_error
    );

    #[test]
    fn libmpeg_error_boundary() {
        const ENTRY: u32 = 0x0040_34a8;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0x860 / 4);
            for i in 0..0x100u32 {
                c.bus.write32(SP - 0x400 + 4 * i, 0xa5a5_a5a5);
            }
            c.bus.write64(JOURNAL_CB, 0);
            c.bus.write64(JOURNAL_CB + 8, 0);
            let scenario = seed % 4;
            let mpeg_full = if scenario == 0 {
                0
            } else {
                high_bits(&mut r, seed) | DEC as u64
            };
            let link = if scenario >= 2 { CB_OBJ } else { 0 };
            let flag = if scenario == 3 { r.next_u32() | 1 } else { 0 };
            put32(c, DEC + DEC_CALLBACK, link);
            put32(c, DEC + DEC_CB_FLAG, flag);
            c.g[A0][0] = mpeg_full;
            c.g[A1][0] = full64(&mut r);
        };
        fakes::boundary(old_error, new_error, 64, &setup);
    }

    // --- libmpeg_AddBsDmaChain. ----------------------------------------------------------------
    // Reached: n <= 0 (zero, negative, high-bit negative) and positive chains of one chunk,
    // exactly 0xfff40, a split 0xfff50 (two tags: id 3 then 0), and the wrap from a high-only
    // 0x1_0000_0000 count; base alignments 0..3; DIntr answer zero/nonzero (whole 64-bit) and
    // EIntr tail. Not reached: event back-edge delivery (native no cycles). Hardware registers
    // D4_TADR/D4_QWC/D4_CHCR are compared explicitly after the run; tags are in RAM.

    pair_void!(
        old_bs_dma,
        new_bs_dma,
        ssx3_ee::s15::f_00403500__generated,
        a_libmpeg_add_bs_dma_chain
    );

    #[test]
    fn libmpeg_add_bs_dma_chain_boundary() {
        const ENTRY: u32 = 0x0040_3500;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            let n_values = [
                0u64,
                u64::MAX,
                0xffff_ffff_ffff_0000,
                1,
                0xf,
                0xfff40,
                0xfff50,
                0x1_0000_0000,
            ];
            let n = n_values[(seed % 8) as usize];
            let base = TAG_AREA + 0x880 + ((seed / 8) % 4) as u32;
            c.bus.write64(
                CFG_DINTR,
                [0u64, 1, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(seed / 32 % 4) as usize],
            );
            for reg in [D4_TADR, D4_QWC, D4_CHCR] {
                c.bus.write32(reg, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | base as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = n;
        };
        fakes::boundary(old_bs_dma, new_bs_dma, 128, &setup);
        check_hw(
            old_bs_dma,
            new_bs_dma,
            128,
            &setup,
            &[D4_TADR, D4_QWC, D4_CHCR],
        );
    }

    // --- libmpeg_SetPictureSize. ---------------------------------------------------------------
    // Reached: the single leaf path (four stores and return 1); no calls; whole width/height low
    // words and high bits ignored.

    pair_u64!(
        old_set_picture_size,
        new_set_picture_size,
        ssx3_ee::s15::f_00403600__generated,
        a_libmpeg_set_picture_size
    );

    #[test]
    fn libmpeg_set_picture_size_boundary() {
        const ENTRY: u32 = 0x0040_3600;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, PIC, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | PIC as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
        };
        fakes::boundary_mapped(
            old_set_picture_size,
            new_set_picture_size,
            64,
            &setup,
            fakes::kernel_map,
            &[],
        );
    }
}
