//! `seg_2fe810_8` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_2fe810-8`): the MPEG macroblock header parser and its motion-vector
//! helpers, the IPU command-result wait, start-code alignment, slice-header tail and picture
//! header from `src/seg/seg_2fe810.cpp`.
//!
//! The `MpegDec` state and the IPU registers stay in guest RAM/hardware at their real layouts;
//! every field is reached through a named offset. The macroblock's output words (`mbtype`,
//! `motion_type`, `dct_type`, predictors, field-select flags, dual-prime vector) are an owned
//! [`MbHeader`] in the value cores (`libmpeg_decode_macroblock_value`, `motion_vectors_value`,
//! `motion_vector_value`, `decode_motion_vector_value`); the guest-pointer entries read the words
//! (the pointers must not alias each other or `dec`), call the core and store them back. Calls into code that is
//! still register-level go through whole-lane `call_full` calls by address (`a0`..`a3`,
//! `t0`..`t3`), and the calls with stack arguments write those arguments into the typed
//! frame's outgoing area at the old offsets. `libmpeg_MotionVectors` keeps its 11-argument ABI:
//! the adapter reads the three stack arguments (`sp+0`, `sp+8`, `sp+0x10`, each an `lw`) before
//! the body runs. `libmpeg_DecodeMacroblock`'s guest entry keeps a 0xd0-byte frame open (as the
//! old body's frame was left when a callee unwinds); the core uses none.
//!
//! `libmpeg_NextStartCode` is dispatcher-shaped in the generated body (the event unwind at
//! `0x0040_7480` resumes the loop there). Its adapter keeps a private 0x30-byte frame below
//! `sp` holding the sys pointer and caller `ra`, accepts re-entry at `0x0040_7480`, and
//! restores the caller exactly on normal completion; other re-entry pcs go to `jump_out`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart
//! from the two scratch frames above), register garbage, event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due),
//! and the dead LO/HI writes of the two `mult` instructions in `libmpeg_DecodeMacroblock`.
//! `libmpeg_IpuWaitCmd` raises its needs-data callback every 5002 polls and halts with a
//! message after 0x1000 callbacks instead of spinning. Kernel services: none. No function is
//! held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::seg_2fe810_5::{read_words, write_words, MbVectors};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBMPEG_GET_BITS: u32 = 0x0040_72e8;
const LIBMPEG_FLUSH_BITS: u32 = 0x0040_71f8;
const LIBMPEG_SHOW_BITS: u32 = 0x0040_70f0;
const LIBMPEG_IPU_VDEC: u32 = 0x0040_6f78;
const LIBMPEG_ERROR: u32 = 0x0040_34a8;
#[cfg(all(test, feature = "ee-reference"))]
const LIBMPEG_MOTION_VECTORS: u32 = 0x0040_6b00;
#[cfg(all(test, feature = "ee-reference"))]
const LIBMPEG_MOTION_VECTOR: u32 = 0x0040_6ca0;
#[cfg(all(test, feature = "ee-reference"))]
const LIBMPEG_DECODE_MOTION_VECTOR: u32 = 0x0040_6a78;
const LIBMPEG_DECODE_DM_VECTOR: u32 = 0x0040_5e10;
const LIBMPEG_IPU_FROM_DMA_START: u32 = 0x0040_8af8;
const LIBMPEG_IPU_WAIT_BUSY: u32 = 0x0040_6e20;
const LIBMPEG_IPU_COMMAND: u32 = 0x0040_6df0;
const LIBMPEG_CALLBACK_NODATA: u32 = 0x0040_2c80;
const LIBMPEG_EXTRA_BIT_INFO: u32 = 0x0040_7a10;
const LIBMPEG_EXT_USER_DATA: u32 = 0x0040_76f8;
const LIBMPEG_UPDATE_TEMPORAL_REF: u32 = 0x0040_7a58;

// --- Hardware registers and guest data. --------------------------------------------------------

const IPU_CMD: u32 = 0x1000_2000;
const IPU_CTRL: u32 = 0x1000_2010;
const IPU_BP: u32 = 0x1000_2020;
/// IPU command-poll event head (`libmpeg_IpuWaitCmd` loop back edge).
const IPU_WAIT_HEAD: u32 = 0x0040_6f28;
/// Invalid-macroblock-type message pointer passed to `libmpeg_Error` (`0x490000 + 0x7fc0`).
const INVALID_MB_TYPE_MSG: u64 = 0x0049_7fc0;
/// A second of polling rounds' callbacks (about 4096).
const MAX_CALLBACKS: u32 = 0x1000;

/// `MpegDec` / `MpegSys` fields.
const DEC_FAULT: u32 = 0x11c;
const DEC_PICTURE_CODING_TYPE: u32 = 0x150;
const DEC_FORWARD_FULL_PEL: u32 = 0x154;
const DEC_FORWARD_F_CODE: u32 = 0x158;
const DEC_BACKWARD_FULL_PEL: u32 = 0x15c;
const DEC_BACKWARD_F_CODE: u32 = 0x160;
const DEC_FORWARD_RSIZE_H: u32 = 0x164;
const DEC_FORWARD_RSIZE_V: u32 = 0x168;
const DEC_BACKWARD_RSIZE_H: u32 = 0x16c;
const DEC_BACKWARD_RSIZE_V: u32 = 0x170;
const DEC_PICTURE_STRUCTURE: u32 = 0x174;
const DEC_FRAME_PRED_FRAME_DCT: u32 = 0x17c;
const DEC_CONCEALMENT_MV: u32 = 0x180;
const DEC_DCT_FIELD: u32 = 0x1b0;
const DEC_QUANTISER_SCALE: u32 = 0x1b4;
const DEC_SLOT_INDEX: u32 = 0x810;
const DEC_MPEG2: u32 = 0x848;
const DEC_CALLBACK: u32 = 0x858;
#[cfg(all(test, feature = "ee-reference"))]
const DEC_RECORD_STRIDE: u32 = 0x140;
const DEC_CLEAR_OFFSET: u32 = 0x594;
const DEC_SKIP_OFFSET: u32 = 0x6cc;

/// `libmpeg_NextStartCode` resume frame and loop head.
const NEXT_START_CODE_ENTRY: u32 = 0x0040_7438;
const NEXT_START_CODE_HEAD: u32 = 0x0040_7480;
const NEXT_START_CODE_END: u32 = 0x0040_74b4;
const NEXT_START_CODE_FRAME: u32 = 0x30;
const NEXT_SAVED_SYS: u32 = 0x00;
const NEXT_SAVED_RA: u32 = 0x20;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- 1. libmpeg_DecodeMacroblock (0x4065d0). ---------------------------------------------------

/// The macroblock's header words and vectors as Rust values: what `libmpeg_DecodeMacroblock`
/// wrote through its `mbtype`, `motion_type`, `dct_type`, `pmv`, `field_select` and `dmvector`
/// pointers (`libmpeg_DecodeSlice`'s frame). `motion_type` is also read before it is written
/// (the previous macroblock's value stays when the type bits do not set it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MbHeader {
    pub mb_type: u32,
    pub motion_type: u32,
    pub dct_type: u32,
    pub vectors: MbVectors,
}

/// `int libmpeg_DecodeMacroblock(dec, mbtype, motion_type, dct_type, pmv, mvfs, dmvector)`
/// (0x4065d0) over the guest's pointers: reads the output words into an [`MbHeader`], runs the
/// owned core and stores them back (also when a callee unwinds, so a partial result is what the
/// old body had stored). The frame lent to the old `libmpeg_MotionVectors` calls (their three
/// stack arguments) is kept open the way an unwinding callee leaves it. The output pointers must
/// not alias each other or the decoder state.
pub fn libmpeg_decode_macroblock(
    c: &mut Cpu,
    dec_full: u64,
    mbtype_full: u64,
    motion_type_full: u64,
    dct_type_full: u64,
    pmv_full: u64,
    field_select_full: u64,
    dm_full: u64,
) -> R<u64> {
    let (mbtype_ptr, motion_type_ptr, dct_type_ptr) = (
        mbtype_full as u32,
        motion_type_full as u32,
        dct_type_full as u32,
    );
    let (pmv_ptr, field_ptr, dm_ptr) = (pmv_full as u32, field_select_full as u32, dm_full as u32);
    let mut io = MbHeader {
        mb_type: c.lw(mbtype_ptr) as u32,
        motion_type: c.lw(motion_type_ptr) as u32,
        dct_type: c.lw(dct_type_ptr) as u32,
        vectors: MbVectors {
            pmv: read_words(c, pmv_ptr),
            field_select: read_words(c, field_ptr),
            dm_vector: read_words(c, dm_ptr),
        },
    };
    let r = with_frame(c, 0xd0, |c, _frame| {
        libmpeg_decode_macroblock_value(c, dec_full, &mut io)
    });
    // The old body stored the macroblock type first and the vectors through its callees; every
    // word it can touch goes back (unchanged words keep their value).
    c.sw(mbtype_ptr, sx(io.mb_type));
    c.sw(motion_type_ptr, sx(io.motion_type));
    c.sw(dct_type_ptr, sx(io.dct_type));
    write_words(c, pmv_ptr, &io.vectors.pmv);
    write_words(c, field_ptr, &io.vectors.field_select);
    write_words(c, dm_ptr, &io.vectors.dm_vector);
    r
}

/// The owned core of `libmpeg_DecodeMacroblock`: parses the macroblock header from the IPU
/// stream through `io` (see [`MbHeader`]), reads the motion vectors with
/// [`motion_vectors_value`] / [`motion_vector_value`] and starts the block decode. Returns 1, or
/// 0 with the fault flag set on an error.
pub fn libmpeg_decode_macroblock_value(c: &mut Cpu, dec_full: u64, io: &mut MbHeader) -> R<u64> {
    let dec = dec_full as u32;

    let pic_type_word = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE)) as u32;
    let ctrl = (c.lw(IPU_CTRL) as u32 & 0xf8ff_ffff) | (pic_type_word << 24);
    c.sw(IPU_CTRL, ctrl as u64);

    let mb_word = call_full(c, LIBMPEG_IPU_VDEC, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
    io.mb_type = mb_word as u32;
    if mb_word == 0 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, INVALID_MB_TYPE_MSG, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(dec.wrapping_add(DEC_FAULT), 1);
        return Ok(0);
    }

    if (mb_word & 0x0c) != 0 {
        let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
        if structure == 3 && c.lw(dec.wrapping_add(DEC_FRAME_PRED_FRAME_DCT)) != 0 {
            io.motion_type = 2;
        } else {
            let v = call_full(c, LIBMPEG_GET_BITS, [dec_full, 2, 0, 0, 0, 0, 0, 0])?;
            io.motion_type = v as u32;
        }
    } else if (mb_word & 0x01) != 0 && c.lw(dec.wrapping_add(DEC_CONCEALMENT_MV)) != 0 {
        let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
        io.motion_type = if structure == 3 { 2 } else { 1 };
    }

    let picture_structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    let motion_type = io.motion_type;
    let (mv_count, mv_format) = if picture_structure != 3 {
        (if motion_type == 2 { 2u64 } else { 1u64 }, 0u64)
    } else {
        (
            if motion_type == 1 { 2u64 } else { 1u64 },
            if motion_type == 2 { 1u64 } else { 0u64 },
        )
    };
    let dmv = if motion_type == 3 { 1u64 } else { 0u64 };
    let mvscale = if mv_format == 0 && picture_structure == 3 {
        1u64
    } else {
        0u64
    };

    let mut dct_val = 0u64;
    if picture_structure == 3 {
        if c.lw(dec.wrapping_add(DEC_FRAME_PRED_FRAME_DCT)) == 0 {
            let m = io.mb_type & 3;
            if m != 0 {
                dct_val = call_full(c, LIBMPEG_GET_BITS, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }
    io.dct_type = dct_val as u32;

    if (io.mb_type & 0x10) != 0 {
        let q = call_full(c, LIBMPEG_GET_BITS, [dec_full, 5, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_QUANTISER_SCALE), q);
    }

    let need_fwd = (io.mb_type & 0x08) != 0
        || ((io.mb_type & 0x01) != 0 && c.lw(dec.wrapping_add(DEC_CONCEALMENT_MV)) != 0);
    let mut v1;
    if need_fwd {
        if c.lw(dec.wrapping_add(DEC_MPEG2)) != 0 {
            let lo = c.lw(dec.wrapping_add(DEC_FORWARD_RSIZE_V));
            let hi = c.lw(dec.wrapping_add(DEC_FORWARD_RSIZE_H));
            let rsize_v = sx((lo as u32).wrapping_sub(1));
            let rsize_h = sx((hi as u32).wrapping_sub(1));
            motion_vectors_value(
                c,
                dec_full,
                &mut io.vectors,
                0,
                mv_count,
                mv_format,
                rsize_h,
                rsize_v,
                dmv,
                mvscale,
            )?;
        } else {
            let a3_raw = c.lw(dec.wrapping_add(DEC_FORWARD_F_CODE));
            let t3 = c.lw(dec.wrapping_add(DEC_FORWARD_FULL_PEL));
            let a3 = sx((a3_raw as u32).wrapping_sub(1));
            motion_vector_value(
                c,
                dec_full,
                &mut io.vectors.pmv,
                0,
                &mut io.vectors.dm_vector,
                a3,
                a3,
                0,
                0,
                t3,
            )?;
        }
        v1 = c.lw(dec.wrapping_add(DEC_FAULT));
    } else {
        v1 = c.lw(dec.wrapping_add(DEC_FAULT));
    }
    if v1 != 0 {
        return Ok(0);
    }

    if (io.mb_type & 0x04) != 0 {
        if c.lw(dec.wrapping_add(DEC_MPEG2)) != 0 {
            let lo = c.lw(dec.wrapping_add(DEC_BACKWARD_RSIZE_V));
            let hi = c.lw(dec.wrapping_add(DEC_BACKWARD_RSIZE_H));
            let rsize_v = sx((lo as u32).wrapping_sub(1));
            let rsize_h = sx((hi as u32).wrapping_sub(1));
            motion_vectors_value(
                c,
                dec_full,
                &mut io.vectors,
                1,
                mv_count,
                mv_format,
                rsize_h,
                rsize_v,
                0,
                mvscale,
            )?;
        } else {
            let a3_raw = c.lw(dec.wrapping_add(DEC_BACKWARD_F_CODE));
            let t3 = c.lw(dec.wrapping_add(DEC_BACKWARD_FULL_PEL));
            let a3 = sx((a3_raw as u32).wrapping_sub(1));
            motion_vector_value(
                c,
                dec_full,
                &mut io.vectors.pmv,
                2,
                &mut io.vectors.dm_vector,
                a3,
                a3,
                0,
                0,
                t3,
            )?;
        }
        v1 = c.lw(dec.wrapping_add(DEC_FAULT));
    }
    if v1 != 0 {
        return Ok(0);
    }

    if (io.mb_type & 0x01) != 0 && c.lw(dec.wrapping_add(DEC_CONCEALMENT_MV)) != 0 {
        call_full(c, LIBMPEG_FLUSH_BITS, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
    }

    let v0_err;
    if (io.mb_type & 3) != 0 {
        let idx_word = c.lw(dec.wrapping_add(DEC_SLOT_INDEX));
        let prod = (idx_word as u32 as i32).wrapping_mul(0x140) as u32;
        let base = prod.wrapping_add(dec);
        let ptr = c.lw(base.wrapping_add(DEC_CLEAR_OFFSET));
        call_full(
            c,
            LIBMPEG_IPU_FROM_DMA_START,
            [ptr, 0x300, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        let quant = c.lw(dec.wrapping_add(DEC_QUANTISER_SCALE));
        let dct_field = c.lw(dec.wrapping_add(DEC_DCT_FIELD));
        let a1 = sx((io.mb_type & 1) << 27)
            | sx((quant as u32) << 16)
            | sx((dct_field as u32) << 26)
            | 0x2000_0000u64
            | sx(io.dct_type << 25);
        call_full(c, LIBMPEG_IPU_COMMAND, [dec_full, a1, 0, 0, 0, 0, 0, 0])?;
        v0_err = c.lw(dec.wrapping_add(DEC_FAULT));
    } else {
        let idx_word = c.lw(dec.wrapping_add(DEC_SLOT_INDEX));
        let prod = (idx_word as u32 as i32).wrapping_mul(0x140) as u32;
        let base = prod.wrapping_add(dec);
        c.sw(base.wrapping_add(DEC_SKIP_OFFSET), 1);
        v0_err = c.lw(dec.wrapping_add(DEC_FAULT));
    }
    c.sw(dec.wrapping_add(DEC_DCT_FIELD), 0);
    if v0_err != 0 {
        return Ok(0);
    }

    let mb0 = io.mb_type & 0x01;
    let a0;
    if mb0 != 0 {
        if c.lw(dec.wrapping_add(DEC_CONCEALMENT_MV)) != 0 {
            a0 = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE));
        } else {
            io.vectors.pmv = [0; 8];
            a0 = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE));
        }
    } else {
        c.sw(dec.wrapping_add(DEC_DCT_FIELD), 1);
        if (io.mb_type & 0x01) == 0 {
            a0 = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE));
        } else if c.lw(dec.wrapping_add(DEC_CONCEALMENT_MV)) != 0 {
            a0 = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE));
        } else {
            io.vectors.pmv = [0; 8];
            a0 = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE));
        }
    }

    if a0 != 2 {
        return Ok(1);
    }
    if (io.mb_type & 9) != 0 {
        return Ok(1);
    }

    io.vectors.pmv[0] = 0;
    io.vectors.pmv[5] = 0;
    io.vectors.pmv[4] = 0;
    io.vectors.pmv[1] = 0;
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    if structure != 3 {
        io.motion_type = 1;
        let structure2 = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
        io.vectors.field_select[0] = if structure2 == 2 { 1 } else { 0 };
    } else {
        io.motion_type = a0 as u32;
    }
    Ok(1)
}

fn a_libmpeg_decode_macroblock(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_macroblock(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 2. libmpeg_DecodeMotionVector (0x406a78). -------------------------------------------------

/// `void libmpeg_applyMotionCode(pred, r_size, motion_code, motion_residual, full_pel_vector)`
/// (0x406a78): applies a decoded motion code and residual to the predictor word at `pred`,
/// wrapping into `-16 << r_size .. (16 << r_size)` with full-pel vectors halved before and
/// doubled after. Returns the sign-extended word left in `v0` (the stored value).
pub fn libmpeg_decode_motion_vector(
    c: &mut Cpu,
    pred: u64,
    r_size_full: u64,
    motion_code_full: u64,
    residual_full: u64,
    full_pel_full: u64,
) -> u64 {
    let pred_lo = pred as u32;
    let pred_word = c.lw(pred_lo) as u32;
    let out = decode_motion_vector_value(
        pred_word,
        r_size_full,
        motion_code_full,
        residual_full,
        full_pel_full,
    );
    c.sw(pred_lo, out);
    out
}

/// The owned core of [`libmpeg_decode_motion_vector`]: the predictor word after applying the
/// motion code and residual, sign-extended as the old body left it in `v0` (its low word is
/// what it stored).
pub fn decode_motion_vector_value(
    pred_word: u32,
    r_size_full: u64,
    motion_code_full: u64,
    residual_full: u64,
    full_pel_full: u64,
) -> u64 {
    let pred_word = sx(pred_word);
    let r = (r_size_full as u32) & 31;
    let lim = sx(0x10u32 << r);
    let half = sx(((pred_word as u32) as i32 >> 1) as u32);
    let mut acc = if full_pel_full != 0 {
        (half as u32) as i32
    } else {
        (pred_word as u32) as i32
    };

    if (motion_code_full as i64) > 0 {
        let shifted = ((motion_code_full as u32).wrapping_sub(1)).wrapping_shl(r);
        let pre = (acc as u32)
            .wrapping_add(1)
            .wrapping_add(shifted)
            .wrapping_add(residual_full as u32);
        let pre_ext = sx(pre);
        if (pre_ext as i64) < (lim as i64) {
            acc = pre as i32;
        } else {
            let two_lim = sx((lim as u32).wrapping_shl(1));
            let diff = sx((pre_ext as u32).wrapping_sub(two_lim as u32));
            acc = diff as i32;
        }
    } else if (motion_code_full as i64) < 0 {
        let shifted = (!(motion_code_full as u32)).wrapping_shl(r);
        let pre = (acc as u32)
            .wrapping_sub(1)
            .wrapping_sub(shifted.wrapping_add(residual_full as u32));
        let pre_ext = sx(pre);
        let neg_lim = sx(0u32.wrapping_sub(lim as u32));
        let two_lim = sx((lim as u32).wrapping_shl(1));
        if (pre_ext as i64) < (neg_lim as i64) {
            let sum = sx((pre_ext as u32).wrapping_add(two_lim as u32));
            acc = sum as i32;
        } else {
            acc = pre as i32;
        }
    }

    if full_pel_full == 0 {
        sx(acc as u32)
    } else {
        sx((acc as u32).wrapping_shl(1))
    }
}

fn a_libmpeg_decode_motion_vector(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out = libmpeg_decode_motion_vector(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    c.g[V0][0] = out;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- 3. libmpeg_MotionVectors (0x406b00). ------------------------------------------------------

/// `void libmpeg_MotionVectors(mpegSys, x, out, fieldSelect, idx, mvCount, k, rSizeH, rSizeV,
/// dualPrime, mvScale)` (0x406b00): one or two MPEG-2 motion vectors. With one vector it reads
/// the field select (unless `k` or `dualPrime` is nonzero) into both field-select entries,
/// decodes the vector and copies its two words into the second predictor slot; with two it
/// reads both field selects and decodes each vector. The last three arguments are stack
/// arguments of the caller (`sp+0`, `sp+8`, `sp+0x10`, read as sign-extended `lw` words).
pub fn libmpeg_motion_vectors(
    c: &mut Cpu,
    mpeg_full: u64,
    x_full: u64,
    out_full: u64,
    field_full: u64,
    idx: u32,
    mv_count_full: u64,
    k_full: u64,
    rsize_h_full: u64,
    rsize_v_full: u64,
    dual_prime_full: u64,
    mv_scale_full: u64,
) -> R<()> {
    // The decoder only passes 0 (forward) and 1 (backward); the owned arrays hold two pairs.
    assert!(
        idx <= 1,
        "libmpeg_MotionVectors: predictor index {idx} out of range"
    );
    let (x_lo, out_lo, field_lo) = (x_full as u32, out_full as u32, field_full as u32);
    let mut v = MbVectors {
        pmv: read_words(c, x_lo),
        field_select: read_words(c, field_lo),
        dm_vector: read_words(c, out_lo),
    };
    let r = motion_vectors_value(
        c,
        mpeg_full,
        &mut v,
        idx as usize,
        mv_count_full,
        k_full,
        rsize_h_full,
        rsize_v_full,
        dual_prime_full,
        mv_scale_full,
    );
    write_words(c, x_lo, &v.pmv);
    write_words(c, field_lo, &v.field_select);
    write_words(c, out_lo, &v.dm_vector);
    r
}

/// The owned core of [`libmpeg_MotionVectors`](libmpeg_motion_vectors): `idx` (0 forward, 1
/// backward) selects the predictor pair `pmv[2 * idx..]` and field-select words `idx` and
/// `idx + 2`; the second vector of a pair sits four words further on.
pub fn motion_vectors_value(
    c: &mut Cpu,
    mpeg_full: u64,
    v: &mut MbVectors,
    idx: usize,
    mv_count_full: u64,
    k_full: u64,
    rsize_h_full: u64,
    rsize_v_full: u64,
    dual_prime_full: u64,
    mv_scale_full: u64,
) -> R<()> {
    let xi = 2 * idx;
    if mv_count_full != 1 {
        let bit1 = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
        v.field_select[idx] = bit1 as u32;
        motion_vector_value(
            c,
            mpeg_full,
            &mut v.pmv,
            xi,
            &mut v.dm_vector,
            rsize_h_full,
            rsize_v_full,
            dual_prime_full,
            mv_scale_full,
            0,
        )?;
        let bit2 = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
        v.field_select[idx + 2] = bit2 as u32;
        motion_vector_value(
            c,
            mpeg_full,
            &mut v.pmv,
            xi + 4,
            &mut v.dm_vector,
            rsize_h_full,
            rsize_v_full,
            dual_prime_full,
            mv_scale_full,
            0,
        )?;
    } else {
        if k_full == 0 && dual_prime_full == 0 {
            let bit = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
            v.field_select[idx + 2] = bit as u32;
            v.field_select[idx] = bit as u32;
        }
        motion_vector_value(
            c,
            mpeg_full,
            &mut v.pmv,
            xi,
            &mut v.dm_vector,
            rsize_h_full,
            rsize_v_full,
            dual_prime_full,
            mv_scale_full,
            0,
        )?;
        // The decoded vector is copied to the second slot of the pair.
        v.pmv[xi + 4] = v.pmv[xi];
        v.pmv[xi + 5] = v.pmv[xi + 1];
    }
    Ok(())
}

fn a_libmpeg_motion_vectors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let rsize_v_full = c.lw(sp);
    let dual_prime_full = c.lw(sp.wrapping_add(8));
    let mv_scale_full = c.lw(sp.wrapping_add(0x10));
    let r = libmpeg_motion_vectors(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
        rsize_v_full,
        dual_prime_full,
        mv_scale_full,
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 4. libmpeg_MotionVector (0x406ca0). -------------------------------------------------------

/// `void libmpeg_MotionVector(mpegSys, x, out, rSizeH, rSizeV, dualPrime, mvScale, z)`
/// (0x406ca0): decodes the horizontal and vertical motion components (two `IpuVdec` motion
/// codes with optional `GetBits` residuals), applies each through `DecodeMotionVector`, halves
/// and doubles `x[1]` around the vertical update when `mvScale` is nonzero, and fills `out[0]`
/// / `out[1]` through `DecodeDmVector` when `dualPrime` is nonzero.
pub fn libmpeg_motion_vector(
    c: &mut Cpu,
    mpeg_full: u64,
    x_full: u64,
    out_full: u64,
    rsize_h_full: u64,
    rsize_v_full: u64,
    dual_prime_full: u64,
    mv_scale_full: u64,
    z_full: u64,
) -> R<()> {
    // Sequential over guest memory like the old body: `x[0]` and `x[1]` are read where
    // `DecodeMotionVector` reads them (after the `IpuVdec`/`GetBits`/`DecodeDmVector` calls
    // before), so a callee that changes them is seen. (`motion_vector_value` is the same flow on
    // an owned array for callers whose vector cannot change under a callee.)
    let (x_lo, out_lo) = (x_full as u32, out_full as u32);
    let x1 = x_lo.wrapping_add(4);
    let code1 = call_full(c, LIBMPEG_IPU_VDEC, [mpeg_full, 2, 0, 0, 0, 0, 0, 0])?;
    let res1 = if rsize_h_full != 0 && code1 != 0 {
        call_full(
            c,
            LIBMPEG_GET_BITS,
            [mpeg_full, rsize_h_full, 0, 0, 0, 0, 0, 0],
        )?
    } else {
        0u64
    };
    let x0 = c.lw(x_lo) as u32;
    let v = decode_motion_vector_value(x0, rsize_h_full, code1, res1, z_full);
    c.sw(x_lo, v);
    if dual_prime_full != 0 {
        let dmv = call_full(
            c,
            LIBMPEG_DECODE_DM_VECTOR,
            [mpeg_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(out_lo, dmv);
    }

    let code2 = call_full(c, LIBMPEG_IPU_VDEC, [mpeg_full, 2, 0, 0, 0, 0, 0, 0])?;
    let res2 = if rsize_v_full != 0 && code2 != 0 {
        call_full(
            c,
            LIBMPEG_GET_BITS,
            [mpeg_full, rsize_v_full, 0, 0, 0, 0, 0, 0],
        )?
    } else {
        0u64
    };
    if mv_scale_full != 0 {
        let h = ((c.lw(x1) as u32) as i32) >> 1;
        c.sw(x1, sx(h as u32));
    }
    let y = c.lw(x1) as u32;
    let v = decode_motion_vector_value(y, rsize_v_full, code2, res2, z_full);
    c.sw(x1, v);
    if mv_scale_full != 0 {
        let d = (c.lw(x1) as u32).wrapping_shl(1);
        c.sw(x1, sx(d));
    }
    if dual_prime_full != 0 {
        let dmv = call_full(
            c,
            LIBMPEG_DECODE_DM_VECTOR,
            [mpeg_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(out_lo.wrapping_add(4), dmv);
    }
    Ok(())
}

/// The owned core of `libmpeg_MotionVector`: the vector is `pmv[xi]` / `pmv[xi + 1]` (the
/// guest's `x[0..2]`), the dual-prime differential vector goes to `dm[0]` / `dm[1]`.
pub fn motion_vector_value(
    c: &mut Cpu,
    mpeg_full: u64,
    pmv: &mut [u32; 8],
    xi: usize,
    dm: &mut [u32; 4],
    rsize_h_full: u64,
    rsize_v_full: u64,
    dual_prime_full: u64,
    mv_scale_full: u64,
    z_full: u64,
) -> R<()> {
    let code1 = call_full(c, LIBMPEG_IPU_VDEC, [mpeg_full, 2, 0, 0, 0, 0, 0, 0])?;
    let res1 = if rsize_h_full != 0 && code1 != 0 {
        call_full(
            c,
            LIBMPEG_GET_BITS,
            [mpeg_full, rsize_h_full, 0, 0, 0, 0, 0, 0],
        )?
    } else {
        0u64
    };
    pmv[xi] = decode_motion_vector_value(pmv[xi], rsize_h_full, code1, res1, z_full) as u32;
    if dual_prime_full != 0 {
        let dmv = call_full(
            c,
            LIBMPEG_DECODE_DM_VECTOR,
            [mpeg_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        dm[0] = dmv as u32;
    }

    let code2 = call_full(c, LIBMPEG_IPU_VDEC, [mpeg_full, 2, 0, 0, 0, 0, 0, 0])?;
    let res2 = if rsize_v_full != 0 && code2 != 0 {
        call_full(
            c,
            LIBMPEG_GET_BITS,
            [mpeg_full, rsize_v_full, 0, 0, 0, 0, 0, 0],
        )?
    } else {
        0u64
    };
    if mv_scale_full != 0 {
        pmv[xi + 1] = ((pmv[xi + 1] as i32) >> 1) as u32;
    }
    pmv[xi + 1] = decode_motion_vector_value(pmv[xi + 1], rsize_v_full, code2, res2, z_full) as u32;
    if mv_scale_full != 0 {
        pmv[xi + 1] = pmv[xi + 1].wrapping_shl(1);
    }
    if dual_prime_full != 0 {
        let dmv = call_full(
            c,
            LIBMPEG_DECODE_DM_VECTOR,
            [mpeg_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        dm[1] = dmv as u32;
    }
    Ok(())
}

fn a_libmpeg_motion_vector(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_motion_vector(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 5. libmpeg_IpuWaitCmd (0x406ec8). ---------------------------------------------------------

/// `long libmpeg_IpuWaitCmd(MpegDec* dec)` (0x406ec8): waits for the running IPU command's
/// 64-bit `IPU_CMD` value to become nonnegative unless `IPU_CTRL` reports the error bit, raising
/// `CallbackNodata(dec->callback)` every 5002 polls and delivering a due event at the loop
/// head. Returns the final 64-bit `IPU_CMD` value. Halts with a message after 0x1000
/// callbacks.
pub fn libmpeg_ipu_wait_cmd(c: &mut Cpu, dec: u32) -> R<u64> {
    let mut result = c.ld(IPU_CMD);
    if (result as i64) < 0 {
        let ctrl = c.lw(IPU_CTRL) as u32;
        if (ctrl & 0x4000) == 0 {
            let mut n: u32 = 0;
            let mut callbacks: u32 = 0;
            loop {
                let below = (sx(n) as i64) < 5001;
                n = n.wrapping_add(1);
                if !below {
                    let cb = c.lw(dec.wrapping_add(DEC_CALLBACK));
                    call_full(c, LIBMPEG_CALLBACK_NODATA, [cb, 0, 0, 0, 0, 0, 0, 0])?;
                    n = 0;
                    callbacks = callbacks.wrapping_add(1);
                    if callbacks > MAX_CALLBACKS {
                        let pc = c.pc;
                        (c.hooks.fatal)(c, pc, "libmpeg_IpuWaitCmd: the IPU command stays busy");
                        return Err(Unwound);
                    }
                }
                result = c.ld(IPU_CMD);
                if (result as i64) >= 0 {
                    break;
                }
                let ctrl = c.lw(IPU_CTRL) as u32;
                if (ctrl & 0x4000) != 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, IPU_WAIT_HEAD);
                }
            }
        }
    }
    Ok(result)
}

fn a_libmpeg_ipu_wait_cmd(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_wait_cmd(c, arg(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 6. libmpeg_NextStartCode (0x407438). ------------------------------------------------------

fn next_start_code_loop(c: &mut Cpu, mpeg_full: u64) -> R<()> {
    loop {
        let v = call_full(c, LIBMPEG_SHOW_BITS, [mpeg_full, 0x18, 0, 0, 0, 0, 0, 0])?;
        if v == 1 {
            return Ok(());
        }
        if back_edge_unwinds(c, NEXT_START_CODE_HEAD) {
            return Err(Unwound);
        }
        call_full(c, LIBMPEG_FLUSH_BITS, [mpeg_full, 8, 0, 0, 0, 0, 0, 0])?;
    }
}

/// `void libmpeg_NextStartCode(MpegDec* dec)` (0x407438): waits for the IPU, skips to a byte
/// boundary using `IPU_BP & 7`, then skips a byte at a time until the next 24 bits are the
/// start-code prefix `1`. The adapter resumes at the loop head `0x0040_7480` after an event
/// unwind.
pub fn libmpeg_next_start_code(c: &mut Cpu, mpeg_full: u64) -> R<()> {
    call_full(c, LIBMPEG_IPU_WAIT_BUSY, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
    let bp = c.lw(IPU_BP) as u32;
    let n = 0u32.wrapping_sub(bp & 7) & 7;
    if n != 0 {
        call_full(
            c,
            LIBMPEG_FLUSH_BITS,
            [mpeg_full, n as u64, 0, 0, 0, 0, 0, 0],
        )?;
    }
    next_start_code_loop(c, mpeg_full)
}

fn next_start_code_resume(c: &mut Cpu, mpeg_full: u64) -> R<()> {
    call_full(c, LIBMPEG_FLUSH_BITS, [mpeg_full, 8, 0, 0, 0, 0, 0, 0])?;
    next_start_code_loop(c, mpeg_full)
}

fn a_libmpeg_next_start_code(c: &mut Cpu) {
    match c.pc {
        NEXT_START_CODE_ENTRY => {
            let mpeg_full = arg64(c, 0);
            let ra = c.g[RA][0];
            let sp0 = c.g[SP][0];
            let frame = (sp0 as u32).wrapping_sub(NEXT_START_CODE_FRAME);
            c.g[SP][0] = sx(frame);
            c.sd(frame.wrapping_add(NEXT_SAVED_SYS), mpeg_full);
            c.sd(frame.wrapping_add(NEXT_SAVED_RA), ra);
            let r = libmpeg_next_start_code(c, mpeg_full);
            if r.is_ok() {
                let saved_ra = c.ld(frame.wrapping_add(NEXT_SAVED_RA));
                c.g[RA][0] = saved_ra;
                c.g[SP][0] = sx(frame.wrapping_add(NEXT_START_CODE_FRAME));
                c.pc = saved_ra as u32;
            }
        }
        NEXT_START_CODE_HEAD => {
            let frame = c.g[SP][0] as u32;
            let mpeg_full = c.ld(frame.wrapping_add(NEXT_SAVED_SYS));
            let r = next_start_code_resume(c, mpeg_full);
            if r.is_ok() {
                let saved_ra = c.ld(frame.wrapping_add(NEXT_SAVED_RA));
                c.g[RA][0] = saved_ra;
                c.g[SP][0] = sx(frame.wrapping_add(NEXT_START_CODE_FRAME));
                c.pc = saved_ra as u32;
            }
        }
        pc => c.jump_out(pc, NEXT_START_CODE_ENTRY, NEXT_START_CODE_END),
    }
}

// --- 7. libmpeg_SliceHeaderTail (0x4074b8). ----------------------------------------------------

/// `int libmpeg_readSliceHeaderRest(MpegDec* dec)` (0x4074b8): stores the 5-bit quantiser
/// scale at `dec+0x1b4`; when the following bit is set reads one more bit and skips seven bits
/// plus the extra information through `FlushBits` and `ExtraBitInformation`. Returns 0.
pub fn libmpeg_slice_header_tail(c: &mut Cpu, mpeg_full: u64) -> R<u64> {
    let dec = mpeg_full as u32;
    let bits = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 5, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(DEC_QUANTISER_SCALE), bits);
    let flag = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
    if flag != 0 {
        let _ = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_FLUSH_BITS, [mpeg_full, 7, 0, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_EXTRA_BIT_INFO, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(0)
}

fn a_libmpeg_slice_header_tail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_slice_header_tail(c, arg64(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 8. libmpeg_PictureHeader (0x407630). ------------------------------------------------------

/// `void libmpeg_parsePictureHeader(MpegDec* dec)` (0x407630): reads the 10-bit temporal
/// reference (kept whole for `UpdateTemporalRef`), the 3-bit picture coding type at
/// `dec+0x150`, the 16-bit vbv delay, the forward full-pel/f-code fields for P and B pictures
/// (`+0x154`/`+0x158`), the backward fields for B pictures (`+0x15c`/`+0x160`), then runs
/// `ExtraBitInformation`, `ExtensionAndUserData` and tail-calls `UpdateTemporalRef(dec,
/// temporalRef)`.
pub fn libmpeg_picture_header(c: &mut Cpu, mpeg_full: u64) -> R<()> {
    let dec = mpeg_full as u32;
    let temporal_ref = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 10, 0, 0, 0, 0, 0, 0])?;
    let ptype_val = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 3, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE), ptype_val);
    let _ = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 16, 0, 0, 0, 0, 0, 0])?;
    let mut ptype = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE)) as u32;
    if ptype.wrapping_sub(2) < 2 {
        let v = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_FORWARD_FULL_PEL), v);
        let v = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 3, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_FORWARD_F_CODE), v);
        ptype = c.lw(dec.wrapping_add(DEC_PICTURE_CODING_TYPE)) as u32;
    }
    if ptype == 3 {
        let v = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 1, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_BACKWARD_FULL_PEL), v);
        let v = call_full(c, LIBMPEG_GET_BITS, [mpeg_full, 3, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_BACKWARD_F_CODE), v);
    }
    call_full(c, LIBMPEG_EXTRA_BIT_INFO, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, LIBMPEG_EXT_USER_DATA, [mpeg_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        LIBMPEG_UPDATE_TEMPORAL_REF,
        [mpeg_full, temporal_ref, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_libmpeg_picture_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_picture_header(c, arg64(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_65d0,
        a_libmpeg_decode_macroblock,
        "libmpeg_DecodeMacroblock",
    ),
    (
        0x0040_6a78,
        a_libmpeg_decode_motion_vector,
        "libmpeg_DecodeMotionVector",
    ),
    (
        0x0040_6b00,
        a_libmpeg_motion_vectors,
        "libmpeg_MotionVectors",
    ),
    (0x0040_6ca0, a_libmpeg_motion_vector, "libmpeg_MotionVector"),
    (0x0040_6ec8, a_libmpeg_ipu_wait_cmd, "libmpeg_IpuWaitCmd"),
    (
        0x0040_7438,
        a_libmpeg_next_start_code,
        "libmpeg_NextStartCode",
    ),
    (
        0x0040_74b8,
        a_libmpeg_slice_header_tail,
        "libmpeg_SliceHeaderTail",
    ),
    (
        0x0040_7630,
        a_libmpeg_picture_header,
        "libmpeg_PictureHeader",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fake_call, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_8`).
    const GATE: u32 = DATA + 0x4610;
    const MAGIC: u32 = 0x5e31_001f;

    // Private fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const RESULT_PC: u32 = FIX + 8;
    const CFG: u32 = FIX + 0x10;
    const MUT_BASE: u32 = CFG + 0x80;
    const MUT_ENTRIES: u32 = 8;
    const SCRIPT_BASE: u32 = FIX + 0x400;
    const SCRIPT_STRIDE: u32 = 0x100;
    const JOURNAL: u32 = FIX + 0x2000;
    const JOURNAL_STRIDE: u32 = 0x800;
    const DEC: u32 = FIX + 0x10000;
    const DEC_SIZE: u32 = 0x2000;
    const AREA: u32 = FIX + 0x14000;

    // Per-fake call ids (counter at CFG+4*k, script at SCRIPT_BASE+0x100*k,
    // journal at JOURNAL+0x800*k).
    const K_IPU_VDEC: u32 = 0;
    const K_ERROR: u32 = 1;
    const K_GET_BITS: u32 = 2;
    const K_FLUSH_BITS: u32 = 3;
    const K_DECODE_DM_VECTOR: u32 = 7;
    const K_CALLBACK: u32 = 8;
    const K_SHOW_BITS: u32 = 9;
    const K_IPU_WAIT_BUSY: u32 = 10;
    const K_IPU_FROM_DMA: u32 = 11;
    const K_IPU_COMMAND: u32 = 12;
    const K_EXTRA_BIT: u32 = 13;
    const K_EXT_USER_DATA: u32 = 14;
    const K_UPDATE_TEMPORAL: u32 = 15;

    const IPU_IN_FIFO: u32 = 0x1000_7010;

    fn bump(c: &mut Cpu, k: u32) -> u32 {
        let p = CFG + 4 * k;
        let n = c.bus.read32(p);
        c.bus.write32(p, n.wrapping_add(1));
        n
    }

    fn answer(c: &mut Cpu, k: u32, n: u32) -> u64 {
        c.bus.read64(SCRIPT_BASE + SCRIPT_STRIDE * k + 8 * (n & 31))
    }

    fn set_answer(c: &mut Cpu, k: u32, n: u32, v: u64) {
        c.bus.write64(SCRIPT_BASE + SCRIPT_STRIDE * k + 8 * n, v);
    }

    fn journal(c: &mut Cpu, k: u32, n: u32, words: &[u64]) {
        let base = JOURNAL + JOURNAL_STRIDE * k + (n & 15) * 0x80;
        for (i, w) in words.iter().enumerate() {
            c.bus.write64(base + 8 * i as u32, *w);
        }
    }

    fn mutate(c: &mut Cpu, k: u32, n: u32) {
        for i in 0..MUT_ENTRIES {
            let b = MUT_BASE + 16 * i;
            let mk = c.bus.read32(b);
            let mc = c.bus.read32(b + 4);
            let addr = c.bus.read32(b + 8);
            if mk == k && mc == n && addr != 0 {
                let val = c.bus.read32(b + 12);
                c.sw(addr, val as u64);
            }
        }
    }

    fn set_mut(c: &mut Cpu, i: u32, k: u32, n: u32, addr: u32, val: u32) {
        let b = MUT_BASE + 16 * i;
        c.bus.write32(b, k);
        c.bus.write32(b + 4, n);
        c.bus.write32(b + 8, addr);
        c.bus.write32(b + 12, val);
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

    fn edge_word(r: &mut Rng, seed: u32) -> u32 {
        match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0x8000_0000,
            3 => 0xffff_ffff,
            4 => 0x7fff_ffff,
            _ => r.next_u32(),
        }
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $k:expr, $gen:ident, |$c:ident, $n:ident| $body:block $(,)?) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                let $n = bump($c, $k);
                $body
                let v = answer($c, $k, $n);
                fake_call($c, $target);
                $c.g[V0][0] = v;
                mutate($c, $k, $n);
            }
        };
    }

    gated_fake!(
        fake_ipu_vdec,
        LIBMPEG_IPU_VDEC,
        K_IPU_VDEC,
        f_00406f78__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_IPU_VDEC, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_error,
        LIBMPEG_ERROR,
        K_ERROR,
        f_004034a8__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_ERROR, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_get_bits,
        LIBMPEG_GET_BITS,
        K_GET_BITS,
        f_004072e8__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_GET_BITS, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_flush_bits,
        LIBMPEG_FLUSH_BITS,
        K_FLUSH_BITS,
        f_004071f8__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_FLUSH_BITS, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_decode_dm_vector,
        LIBMPEG_DECODE_DM_VECTOR,
        K_DECODE_DM_VECTOR,
        f_00405e10__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            journal(c, K_DECODE_DM_VECTOR, n, &[a0]);
        }
    );

    gated_fake!(
        fake_callback_nodata,
        LIBMPEG_CALLBACK_NODATA,
        K_CALLBACK,
        f_00402c80__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            journal(c, K_CALLBACK, n, &[a0]);
        }
    );

    gated_fake!(
        fake_show_bits,
        LIBMPEG_SHOW_BITS,
        K_SHOW_BITS,
        f_004070f0__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_SHOW_BITS, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_ipu_wait_busy,
        LIBMPEG_IPU_WAIT_BUSY,
        K_IPU_WAIT_BUSY,
        f_00406e20__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            journal(c, K_IPU_WAIT_BUSY, n, &[a0]);
        }
    );

    gated_fake!(
        fake_ipu_from_dma,
        LIBMPEG_IPU_FROM_DMA_START,
        K_IPU_FROM_DMA,
        f_00408af8__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_IPU_FROM_DMA, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_ipu_command,
        LIBMPEG_IPU_COMMAND,
        K_IPU_COMMAND,
        f_00406df0__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_IPU_COMMAND, n, &[a0, a1]);
        }
    );

    gated_fake!(
        fake_extra_bit,
        LIBMPEG_EXTRA_BIT_INFO,
        K_EXTRA_BIT,
        f_00407a10__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            journal(c, K_EXTRA_BIT, n, &[a0]);
        }
    );

    gated_fake!(
        fake_ext_user_data,
        LIBMPEG_EXT_USER_DATA,
        K_EXT_USER_DATA,
        f_004076f8__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            journal(c, K_EXT_USER_DATA, n, &[a0]);
        }
    );

    gated_fake!(
        fake_update_temporal,
        LIBMPEG_UPDATE_TEMPORAL_REF,
        K_UPDATE_TEMPORAL,
        f_00407a58__generated,
        |c, n| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, K_UPDATE_TEMPORAL, n, &[a0, a1]);
        }
    );

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406F78),
            fake_ipu_vdec,
            prev_cell(fake_ipu_vdec),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
            fake_error,
            prev_cell(fake_error),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004072E8),
            fake_get_bits,
            prev_cell(fake_get_bits),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004071F8),
            fake_flush_bits,
            prev_cell(fake_flush_bits),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00405E10),
            fake_decode_dm_vector,
            prev_cell(fake_decode_dm_vector),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C80),
            fake_callback_nodata,
            prev_cell(fake_callback_nodata),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004070F0),
            fake_show_bits,
            prev_cell(fake_show_bits),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406E20),
            fake_ipu_wait_busy,
            prev_cell(fake_ipu_wait_busy),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408AF8),
            fake_ipu_from_dma,
            prev_cell(fake_ipu_from_dma),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406DF0),
            fake_ipu_command,
            prev_cell(fake_ipu_command),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407A10),
            fake_extra_bit,
            prev_cell(fake_extra_bit),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004076F8),
            fake_ext_user_data,
            prev_cell(fake_ext_user_data),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407A58),
            fake_update_temporal,
            prev_cell(fake_update_temporal),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x100u32 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair_u64_pc {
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

    macro_rules! pair_void_pc {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let pc = c.pc;
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let pc = c.pc;
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    /// The typed side runs the motion-vector readers in Rust (`motion_vectors_value`,
    /// `motion_vector_value`, `decode_motion_vector_value`): the old side's real entries for them
    /// (not hooked any more) are not compared, only the `IpuVdec`/`GetBits`/`DecodeDmVector`
    /// calls they make.
    fn drop_vector_readers(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            LIBMPEG_MOTION_VECTORS | LIBMPEG_MOTION_VECTOR | LIBMPEG_DECODE_MOTION_VECTOR => {
                fakes::Map::Drop(0)
            }
            _ => fakes::Map::Keep,
        }
    }

    // --- 1. libmpeg_DecodeMacroblock ---------------------------------------------------------
    // Branches: macroblock type zero (Error + fault, return 0), nonzero with bits covering
    // mbtype & 0xc (GetBits motion type / forced 2), mb & 1 with concealment, all three picture
    // structures, MPEG-1 and MPEG-2 forward and backward vector calls (with t3/stack args and
    // both predictor pointer paths), fault-flag early returns after each call (mutations), DCT
    // type read (frame_pred_frame_dct and mb & 3 gates), quantiser-scale read, coded block
    // (IpuFromDmaStart / IpuWaitBusy / IpuCommand with full 64-bit sign-extended command lane)
    // and skipped block paths, fault check after the block stage, intra predictor resets, and
    // the picture-coding-type-2 / mb & 9 predictor resets with structure 2 and 3. The vector
    // readers (`MotionVectors`, `MotionVector`, `DecodeMotionVector`) run real code on the old
    // side (their entries are mapped away, the `IpuVdec`/`GetBits` calls inside are compared),
    // with scripted motion codes; faults come from `IpuVdec`/`GetBits`/`IpuCommand`/
    // `IpuFromDmaStart`/`IpuWaitBusy` mutations and `picture_coding_type` is mutated after
    // calls. The output pointers are separate (the typed core owns the words, so the old alias
    // classes are not tested). Not reached: the fault-flag nonzero branch at the non-coded block
    // stage (no call happens between the previous check and that store).

    pair_u64_pc!(
        old_decode_macroblock,
        new_decode_macroblock,
        ssx3_ee::s15::f_004065d0__generated,
        a_libmpeg_decode_macroblock
    );

    #[test]
    fn decode_macroblock_boundary() {
        fakes::boundary_mapped(
            old_decode_macroblock,
            new_decode_macroblock,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_65d0);
                let d = DEC;
                fill(c, &mut r, d, DEC_SIZE / 4);
                let ptype = [1u32, 2, 3, 0, 4, 0x8000_0002][((seed / 16) % 6) as usize];
                put32(c, d + DEC_PICTURE_CODING_TYPE, ptype);
                let st = [1u32, 2, 3, 0][((seed / 96) % 4) as usize];
                put32(c, d + DEC_PICTURE_STRUCTURE, st);
                put32(c, d + DEC_FRAME_PRED_FRAME_DCT, ((seed / 3) % 2) as u32);
                put32(c, d + DEC_CONCEALMENT_MV, ((seed / 5) % 2) as u32);
                put32(c, d + DEC_MPEG2, ((seed / 7) % 2) as u32);
                put32(c, d + DEC_DCT_FIELD, ((seed / 11) % 2) as u32);
                put32(c, d + DEC_QUANTISER_SCALE, r.next_u32());
                put32(c, d + DEC_FAULT, 0);
                put32(c, d + DEC_SLOT_INDEX, ((seed / 13) % 6) as u32);
                for off in [
                    DEC_FORWARD_FULL_PEL,
                    DEC_FORWARD_F_CODE,
                    DEC_BACKWARD_FULL_PEL,
                    DEC_BACKWARD_F_CODE,
                    DEC_FORWARD_RSIZE_H,
                    DEC_FORWARD_RSIZE_V,
                    DEC_BACKWARD_RSIZE_H,
                    DEC_BACKWARD_RSIZE_V,
                ] {
                    let v = match (seed + off) % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0000,
                        3 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, d + off, v);
                }
                for k in 0..8u32 {
                    put32(
                        c,
                        d + DEC_CLEAR_OFFSET + k * DEC_RECORD_STRIDE,
                        r.next_u32(),
                    );
                    put32(c, d + DEC_SKIP_OFFSET + k * DEC_RECORD_STRIDE, 0);
                }
                let out = AREA;
                let mbtype_ptr = out;
                let motion_type_ptr = out + 0x10;
                let dct_type_ptr = out + 0x20;
                let pmv_lo = out + 0x40;
                let field_ptr = out + 0x100;
                let dm_ptr = out + 0x140;
                // The typed core keeps the output words as Rust values, so the output pointers
                // must not alias each other or the decoder state (they never do in the game);
                // the former alias classes are gone.
                fill(c, &mut r, out, 0x200 / 4);
                let mb_val = match seed % 16 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 8,
                    5 => 0x10,
                    6 => 0x0f,
                    7 => 0x1f,
                    8 => 0x0000_0001_0000_0000,
                    9 => 0xffff_ffff_ffff_ffff,
                    10 => 3,
                    11 => 5,
                    12 => 9,
                    13 => 0x15,
                    14 => 0x1b,
                    _ => full64(&mut r),
                };
                set_answer(c, K_IPU_VDEC, 0, mb_val);
                for i in 1..16u32 {
                    let code = match (seed + i) % 6 {
                        0 => 0u64,
                        1 => 1,
                        2 => 0xffff_ffff_ffff_fffe,
                        3 => 7,
                        4 => 0xffff_ffff_ffff_fff0,
                        _ => full64(&mut r),
                    };
                    set_answer(c, K_IPU_VDEC, i, code);
                }
                for i in 0..16u32 {
                    let v = match (seed + i) % 10 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 3,
                        4 => 0xffff_ffff,
                        5 => 0x1_0000_0000,
                        6 => 0x8000_0000,
                        _ => full64(&mut r),
                    };
                    set_answer(c, K_GET_BITS, i, v);
                }
                // The motion-vector readers run for real now: the fault is raised from the
                // `IpuVdec` calls they make (call 1 is the first motion code, 3 the first
                // backward one).
                if seed % 7 == 0 {
                    set_mut(c, 0, K_IPU_VDEC, 1, d + DEC_FAULT, 1);
                }
                if seed % 11 == 1 {
                    set_mut(c, 1, K_IPU_VDEC, 3, d + DEC_FAULT, 1);
                }
                if seed % 13 == 2 {
                    set_mut(c, 2, K_IPU_COMMAND, 0, d + DEC_FAULT, 1);
                }
                if seed % 17 == 3 {
                    set_mut(c, 3, K_GET_BITS, 0, d + DEC_PICTURE_CODING_TYPE, 2);
                }
                if seed % 19 == 4 {
                    set_mut(c, 4, K_GET_BITS, 1, d + DEC_FAULT, 1);
                }
                if seed % 23 == 5 {
                    set_mut(c, 5, K_IPU_VDEC, 0, d + DEC_FAULT, 1);
                }
                if seed % 29 == 6 {
                    set_mut(c, 6, K_IPU_FROM_DMA, 0, d + DEC_FAULT, 1);
                }
                if seed % 31 == 7 {
                    set_mut(c, 7, K_IPU_WAIT_BUSY, 0, d + DEC_FAULT, 1);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | d as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | mbtype_ptr as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | motion_type_ptr as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | dct_type_ptr as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 7) | pmv_lo as u64;
                c.g[T1][0] = high_bits(&mut r, seed / 11) | field_ptr as u64;
                c.g[T2][0] = high_bits(&mut r, seed / 13) | dm_ptr as u64;
                c.g[T3][0] = full64(&mut r);
            },
            drop_vector_readers,
            &[],
        );
    }

    // --- 2. libmpeg_DecodeMotionVector -------------------------------------------------------
    // Branches: motion_code positive/zero/negative (whole 64-bit sign tests, including values
    // whose low words are negative or zero and high-only nonzero), r_size masked to 5 bits from
    // the full argument lane, positive and negative wrap-around comparisons, full-pel halving
    // and doubling, and sign-extended predictor words (edge/random). Leaf: no guest calls.

    pair_u64_pc!(
        old_apply_motion_code,
        new_apply_motion_code,
        ssx3_ee::s15::f_00406a78__generated,
        a_libmpeg_decode_motion_vector
    );

    #[test]
    fn decode_motion_vector_boundary() {
        fakes::boundary_mapped(
            old_apply_motion_code,
            new_apply_motion_code,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_6a78);
                let pred = FIX + 0x200;
                put32(c, pred, edge_word(&mut r, seed));
                let r_size_full = match (seed / 8) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x1_0000_001f,
                    _ => full64(&mut r),
                };
                let mc_full = match (seed / 2) % 10 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x0000_0000_8000_0000,
                    4 => 0x0000_0001_0000_0000,
                    5 => 0x7fff_ffff_ffff_ffff,
                    6 => 0x0000_0001_0000_0005,
                    7 => 0xffff_ffff_0000_0001,
                    8 => 2,
                    _ => full64(&mut r),
                };
                let res_full = full64(&mut r);
                let full_pel_full = match (seed / 3) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | pred as u64;
                c.g[A1][0] = r_size_full;
                c.g[A2][0] = mc_full;
                c.g[A3][0] = res_full;
                c.g[T0][0] = full_pel_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 3. libmpeg_MotionVectors ------------------------------------------------------------
    // Branches: mvCount == 1 (whole 64-bit comparison; exact 1 only enters the one-vector arm)
    // versus two vectors; in the one-vector arm k / dualPrime nonzero (whole lanes, including a
    // high-only nonzero value) skip the field-select GetBits call; otherwise both field-select
    // entries are written in the old order; two-vector arm reads two field selects and decodes
    // both vectors; the copied vector words are read after the call (mutation class changes x
    // words during the first MotionVector call); all eight register lanes and the three
    // sign-extended stack arguments are journaled. Not reached: event delivery at a loop edge
    // (none here).

    pair_void_pc!(
        old_motion_vectors,
        new_motion_vectors,
        ssx3_ee::s15::f_00406b00__generated,
        a_libmpeg_motion_vectors
    );

    #[test]
    fn motion_vectors_boundary() {
        fakes::boundary_mapped(
            old_motion_vectors,
            new_motion_vectors,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_6b00);
                let x = AREA + 0x100;
                let out = AREA + 0x200;
                let field = AREA + 0x300;
                fill(c, &mut r, AREA, 0x500 / 4);
                let mpeg_full = high_bits(&mut r, seed) | DEC as u64;
                let x_full = high_bits(&mut r, seed / 2) | x as u64;
                let out_full = high_bits(&mut r, seed / 3) | out as u64;
                let field_full = high_bits(&mut r, seed / 4) | field as u64;
                let idx_full = high_bits(&mut r, seed / 5) | ((seed / 5) % 2) as u64;
                let mv_count_full = match (seed / 2) % 6 {
                    0 => 1u64,
                    1 => 2,
                    2 => 0,
                    3 => 0x0000_0001_0000_0001,
                    4 => 0xffff_ffff_ffff_ffff,
                    _ => full64(&mut r) | 0x0000_0001_0000_0000 | 1,
                };
                let k_full = match (seed / 3) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                let rsize_h_full = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => high_bits(&mut r, seed) | r.next_u32() as u64,
                    _ => full64(&mut r),
                };
                let rv_word = match (seed / 5) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let dp_word = match (seed / 7) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let ms_word = match (seed / 11) % 4 {
                    0 => 0,
                    1 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, SP, rv_word);
                put32(c, SP + 8, dp_word);
                put32(c, SP + 0x10, ms_word);
                for i in 0..4u32 {
                    let v = match (seed + i) % 4 {
                        0 => 0u64,
                        1 => 1,
                        2 => 0x0000_0001_0000_0001,
                        _ => 0xffff_ffff_ffff_ffff,
                    };
                    set_answer(c, K_GET_BITS, i, v);
                }
                for i in 0..8u32 {
                    let code = match (seed + i) % 5 {
                        0 => 0u64,
                        1 => 3,
                        2 => 0xffff_ffff_ffff_fffd,
                        3 => 0x0000_0001_0000_0000,
                        _ => full64(&mut r),
                    };
                    set_answer(c, K_IPU_VDEC, i, code);
                }
                c.g[A0][0] = mpeg_full;
                c.g[A1][0] = x_full;
                c.g[A2][0] = out_full;
                c.g[A3][0] = field_full;
                c.g[T0][0] = idx_full;
                c.g[T1][0] = mv_count_full;
                c.g[T2][0] = k_full;
                c.g[T3][0] = rsize_h_full;
            },
            drop_vector_readers,
            &[],
        );
    }

    // --- 4. libmpeg_MotionVector -------------------------------------------------------------
    // Branches: each component's rSize zero/nonzero (whole 64-bit lane) and motion code
    // zero/nonzero (whole lane, high-only values included), residual read per component,
    // dualPrime zero/nonzero (whole lane), mvScale zero/nonzero (whole lane) with arithmetic
    // halving before the second DecodeMotionVector and doubling after it, x[1] mutated during
    // the first/second apply call (ordering), out stores at out[0]/out[1], and mutation during
    // DecodeDmVector. All five DecodeMotionVector lanes and one DecodeDmVector lane are
    // journaled; mpeg/x/out high bits are forwarded/truncated as in the old body.

    pair_void_pc!(
        old_motion_vector,
        new_motion_vector,
        ssx3_ee::s15::f_00406ca0__generated,
        a_libmpeg_motion_vector
    );

    #[test]
    fn motion_vector_boundary() {
        fakes::boundary_mapped(
            old_motion_vector,
            new_motion_vector,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_6ca0);
                let x = AREA + 0x100;
                let out = AREA + 0x180;
                fill(c, &mut r, AREA, 0x300 / 4);
                for i in 0..4u32 {
                    put32(c, x + 4 * i, edge_word(&mut r, seed + i));
                }
                let mpeg_full = high_bits(&mut r, seed) | DEC as u64;
                let x_full = high_bits(&mut r, seed / 2) | x as u64;
                let out_full = high_bits(&mut r, seed / 3) | out as u64;
                let rsize_h_full = match (seed / 4) % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0000_8000_0000,
                    3 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                let rsize_v_full = match (seed / 5) % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0000_8000_0000,
                    3 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                let dual_prime_full = match (seed / 6) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                let mv_scale_full = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                let z_full = match (seed / 9) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                for i in 0..2u32 {
                    let code = match (seed + i) % 6 {
                        0 => 0u64,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x0000_0001_0000_0000,
                        _ => full64(&mut r),
                    };
                    set_answer(c, K_IPU_VDEC, i, code);
                    let res = match (seed + i * 3) % 4 {
                        0 => 0u64,
                        1 => 1,
                        2 => 0x0000_0001_0000_0000,
                        _ => full64(&mut r),
                    };
                    set_answer(c, K_GET_BITS, i, res);
                    let dmv = full64(&mut r);
                    set_answer(c, K_DECODE_DM_VECTOR, i, dmv);
                }
                if seed % 11 == 2 {
                    let w = r.next_u32();
                    set_mut(c, 2, K_DECODE_DM_VECTOR, 0, x + 4, w);
                }
                c.g[A0][0] = mpeg_full;
                c.g[A1][0] = x_full;
                c.g[A2][0] = out_full;
                c.g[A3][0] = rsize_h_full;
                c.g[T0][0] = rsize_v_full;
                c.g[T1][0] = dual_prime_full;
                c.g[T2][0] = mv_scale_full;
                c.g[T3][0] = z_full;
            },
            drop_vector_readers,
            &[],
        );
    }

    // --- 5. libmpeg_IpuWaitCmd ---------------------------------------------------------------
    // Branches reached: IPU idle with zero command (returns 0, no call); completed FDEC command
    // with a nonzero 64-bit result (returns the result); starved VDEC command (negative 64-bit
    // IPU_CMD): 5002 polls, one CallbackNodata with the sign-extended `dec+0x858` pointer, the
    // callback's IPU reset clears the busy bit and the next reload returns 0. Not reachable on
    // this IPU model: the `IPU_CTRL & 0x4000` error-bit break and initial skip, because a bad
    // VLC sets ECD only when the command finishes and clears BUSY (the high word of the 64-bit
    // IPU_CMD read is then zero, so the command is already nonnegative). The callback-count
    // halt is not reached because the fixture's callback resets the IPU on its first call.

    pair_u64_pc!(
        old_ipu_wait_cmd,
        new_ipu_wait_cmd,
        ssx3_ee::s15::f_00406ec8__generated,
        a_libmpeg_ipu_wait_cmd
    );

    #[test]
    fn ipu_wait_cmd_boundary() {
        fakes::boundary(old_ipu_wait_cmd, new_ipu_wait_cmd, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0040_6ec8);
            let d = DEC;
            fill(c, &mut r, d, DEC_SIZE / 4);
            let cb = match seed % 3 {
                0 => 0u32,
                1 => 0x8000_1234,
                _ => r.next_u32(),
            };
            put32(c, d + DEC_CALLBACK, cb);
            match seed % 4 {
                0 => {}
                1 | 2 => {
                    let q = 0xdead_beef_89ab_cdef_0123_4567_89ab_cdefu128;
                    c.bus.write128(IPU_IN_FIFO, q);
                    c.bus.write32(IPU_CMD, 0x4000_0000);
                }
                _ => {
                    c.bus.write32(IPU_CMD, 0x3000_0001);
                    set_mut(c, 0, K_CALLBACK, 0, IPU_CTRL, 0x4000_0000);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | d as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 6. libmpeg_NextStartCode ------------------------------------------------------------
    // Branches reached: byte-aligned BP (no initial FlushBits) and unaligned BP (one
    // FlushBits(n)); ShowBits returns a non-1 value 0..3 times (including a high-only value
    // whose low word is 1, testing the whole 64-bit comparison) followed by exactly 1, each
    // non-1 call flushing 8 bits. Not reached: event delivery / loop unwinding at 0x407480 and
    // adapter re-entry there (the 60 Hz boundary fixture makes no event due), and the
    // jump-out path for foreign pcs.

    pair_void_pc!(
        old_next_start_code,
        new_next_start_code,
        ssx3_ee::s15::f_00407438__generated,
        a_libmpeg_next_start_code
    );

    #[test]
    fn next_start_code_boundary() {
        fakes::boundary(old_next_start_code, new_next_start_code, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0040_7438);
            let bit = (seed % 8) as u32;
            c.bus.write32(IPU_CMD, bit);
            let loops = ((seed / 8) % 4) as u32;
            for i in 0..5u32 {
                let v = if i < loops {
                    match (seed + i) % 4 {
                        0 => 0u64,
                        1 => 2,
                        2 => 0x0000_0001_0000_0001,
                        _ => 0xffff_ffff_ffff_ffff,
                    }
                } else if i == loops {
                    1
                } else {
                    full64(&mut r)
                };
                set_answer(c, K_SHOW_BITS, i, v);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 7. libmpeg_SliceHeaderTail ----------------------------------------------------------
    // Branches: extra-bit flag zero (two GetBits calls, returns 0) and nonzero (whole 64-bit
    // test: 1, 2, high-only 0x1_0000_0000 and all-ones all take the branch; extra GetBits(1),
    // FlushBits(7), ExtraBitInformation); the 5-bit quantiser value is stored low-word at
    // dec+0x1b4 and the mpeg pointer is forwarded whole.

    pair_u64_pc!(
        old_slice_header_tail,
        new_slice_header_tail,
        ssx3_ee::s15::f_004074b8__generated,
        a_libmpeg_slice_header_tail
    );

    #[test]
    fn slice_header_tail_boundary() {
        fakes::boundary(
            old_slice_header_tail,
            new_slice_header_tail,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0040_74b8);
                let d = DEC;
                fill(c, &mut r, d, DEC_SIZE / 4);
                set_answer(c, K_GET_BITS, 0, full64(&mut r));
                let flag = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0xffff_ffff_ffff_ffff,
                    _ => full64(&mut r) | 1,
                };
                set_answer(c, K_GET_BITS, 1, flag);
                set_answer(c, K_GET_BITS, 2, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | d as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 8. libmpeg_PictureHeader ------------------------------------------------------------
    // Branches: picture coding types 1/2/3/0/4 and high-junk low words; P and B forward field
    // reads, B backward field reads; mutation of picture_coding_type during the vbv-delay
    // GetBits and during the forward f_code GetBits (testing the reloads after each call);
    // temporalRef kept whole into UpdateTemporalRef's journaled a1; ExtraBitInformation,
    // ExtensionAndUserData and UpdateTemporalRef calls. Not reached: none (no conditional
    // branch elsewhere).

    pair_void_pc!(
        old_picture_header,
        new_picture_header,
        ssx3_ee::s15::f_00407630__generated,
        a_libmpeg_picture_header
    );

    #[test]
    fn picture_header_boundary() {
        fakes::boundary(old_picture_header, new_picture_header, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0040_7630);
            let d = DEC;
            fill(c, &mut r, d, DEC_SIZE / 4);
            let temporal = match seed % 4 {
                0 => full64(&mut r) | 0x0000_0001_0000_0000,
                1 => 0,
                2 => 1,
                _ => full64(&mut r),
            };
            set_answer(c, K_GET_BITS, 0, temporal);
            let ptype = match (seed / 2) % 8 {
                0 => 1u64,
                1 => 2,
                2 => 3,
                3 => 0,
                4 => 4,
                5 => 0x0000_0001_0000_0003,
                6 => 0x0000_0000_ffff_fffe,
                _ => full64(&mut r),
            };
            set_answer(c, K_GET_BITS, 1, ptype);
            for i in 2..10u32 {
                let v = match (seed + i) % 5 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => r.next_u32() as u64,
                    _ => full64(&mut r),
                };
                set_answer(c, K_GET_BITS, i, v);
            }
            if seed % 5 == 0 {
                let v = [1u32, 2, 3][((seed / 5) % 3) as usize];
                set_mut(c, 0, K_GET_BITS, 2, d + DEC_PICTURE_CODING_TYPE, v);
            }
            if seed % 7 == 1 {
                let v = match (seed / 7) % 3 {
                    0 => 0u32,
                    1 => 2,
                    _ => 3,
                };
                set_mut(c, 1, K_GET_BITS, 4, d + DEC_PICTURE_CODING_TYPE, v);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | d as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
