//! `seg_2fe810_4` (seg, `seg/seg_2FE810`), native (`docs/plans/single-loop.md`, cluster n31,
//! list `list-n31-seg-seg_2fe810-4`): the MPEG sequence header, extension and display extension
//! parsers, the default IPU restart-DMA callback, and macroblock setup.
//!
//! The `MpegDec` decoder state and its picture/work-area structures stay in guest RAM at their
//! real layouts, reached through the named offsets below. Calls to every other function stay
//! whole-lane `call_full` calls by address (same-unit functions included) so the call logs match
//! the generated bodies'. `libmpeg_SequenceHeader` falls into the frame-buffer setup of its
//! decoder context (`dec[0x858]->[0x40]` in the original) with the same `0xf0`-byte scratch frame
//! for the six stack arguments to `libmpeg_SetupFrameBuffers`; its final `libmpeg_SetPictureSize`
//! is a tail call. `libmpeg_SetupMacroblock` forwards all eight incoming argument lanes (t1..t3
//! are the `PMV`/`mvfs`/`dmv` arguments of `libmpeg_FormPredictions`) and records its per-buffer
//! entry after re-reading `dec[0x810]` at the same points. The channel-9 DMA poll advances time at
//! most one scanline per round and halts instead of spinning.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers
//! (apart from the `0xf0` frame lent to `libmpeg_SetupFrameBuffers`), stale argument registers
//! for callees that ignore them, and event back-edge delivery timing in the 60 Hz fixtures
//! (except the channel-9 busy poll, which delivers its event through the wait bound). Kernel
//! services: none; no function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::seg_2fe810_5::{lib_mpeg_form_predictions_value, read_words, MbVectors};
use crate::waits::wait_round;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBMPEG_WORK_AREA_RESTORE: u32 = 0x0040_2d78;
const LIBMPEG_WORK_AREA_ALLOC: u32 = 0x0040_2d88;
const LIBMPEG_ERRORF: u32 = 0x0040_3470;
const LIBMPEG_ERROR: u32 = 0x0040_34a8;
const LIBMPEG_SET_PICTURE_SIZE: u32 = 0x0040_3600;
const LIBMPEG_SETUP_FRAME_BUFFERS: u32 = 0x0040_39f0;
const LIBMPEG_LOAD_IQ_MATRIX: u32 = 0x0040_3ad0;
#[cfg(all(test, feature = "ee-reference"))]
const LIBMPEG_FORM_PREDICTIONS: u32 = 0x0040_4050;
const LIBMPEG_SET_IPU_MPEG1_BIT: u32 = 0x0040_5b48;
const LIBMPEG_IPU_COMMAND: u32 = 0x0040_6df0;
const LIBMPEG_IPU_WAIT_BUSY: u32 = 0x0040_6e20;
const LIBMPEG_GET_BITS: u32 = 0x0040_72e8;
const LIBMPEG_EXTENSION_AND_USER_DATA: u32 = 0x0040_76f8;
const LIBMPEG_FETCH_REF_BLOCKS: u32 = 0x0040_8988;
const SCE_IPU_RESTART_DMA: u32 = 0x0040_94e8;

// --- Guest layouts, offsets and constants. -----------------------------------------------------

/// `Mpeg` handle: decoder context / stream block pointer (`mpeg[16]`).
const MPEG_F40: u32 = 0x40;
/// IPU source DMA block inside the stream block (restart callback).
const STREAM_DMA_BLOCK: u32 = 0x4c;

/// `MpegDec` fields shared by the sequence parsers and macroblock setup.
const DEC_D4: u32 = 0xd4;
const DEC_F11C: u32 = 0x11c;
const DEC_F124: u32 = 0x124;
const DEC_F128: u32 = 0x128;
const DEC_F12C: u32 = 0x12c;
const DEC_F130: u32 = 0x130;
const DEC_F134: u32 = 0x134;
const DEC_F138: u32 = 0x138;
const DEC_F13C: u32 = 0x13c;
const DEC_F140: u32 = 0x140;
const DEC_F144: u32 = 0x144;
const DEC_F148: u32 = 0x148;
const DEC_F14C: u32 = 0x14c;
const DEC_F174: u32 = 0x174;
const DEC_F17C: u32 = 0x17c;
const DEC_F188: u32 = 0x188;
const DEC_F1C0: u32 = 0x1c0;
const DEC_F1D0: u32 = 0x1d0;
const DEC_F1E0: u32 = 0x1e0;
const DEC_F810: u32 = 0x810;
const DEC_F840: u32 = 0x840;
const DEC_F844: u32 = 0x844;
const DEC_F848: u32 = 0x848;
const DEC_F858: u32 = 0x858;

/// Decoder context reached through `dec[0x858]`.
const MPEG_CTX_DEC: u32 = 0x40;

/// Sequence-header frame-buffer setup slots.
const DEC_F_POOL_IN: u32 = 0x108;
const DEC_F_POOL0: u32 = 0x1e8;
const DEC_F_POOL1: u32 = 0x250;
const DEC_F_POOL2: u32 = 0x2b8;
const DEC_F_SHARED: u32 = 0x528;
const DEC_F_BUF0: u32 = 0xfc;
const DEC_F_BUF1: u32 = 0x100;
const DEC_F_BUF2: u32 = 0x104;
const DEC_F_PIC0: u32 = 0x320;
const DEC_F_PIC1: u32 = 0x388;
const DEC_F_PIC2: u32 = 0x3f0;
const DEC_F_PIC3: u32 = 0x458;
const DEC_F_PIC4: u32 = 0x4c0;

/// Per-buffer macroblock entry table (`dec + slot * 0x140`).
const DEC_F6B8: u32 = 0x6b8;
const DEC_F6C0: u32 = 0x6c0;
const DEC_F6C4: u32 = 0x6c4;
const DEC_F6C8: u32 = 0x6c8;
const MB_ENTRY_STRIDE: u32 = 0x140;

/// Error message/format strings.
const MSG_VERTICAL_SIZE: u32 = 0x0049_7cf8;
const MSG_CHROMA_FORMAT: u32 = 0x0049_7d10;
const MSG_PROFILE_LEVEL: u32 = 0x0049_7d38;
const FMT_INVALID_MOTION: u32 = 0x0049_7e10;

/// Channel 9 (IPU side) DMA register and busy bit, with the poll bound.
const DMA_CH9_CHCR: u32 = 0x1000_d400;
const DMA_CH9_BUSY_BIT: u32 = 8;
const WAIT_HEAD_FIRST: u32 = 0x0040_3e80;
const WAIT_HEAD_SECOND: u32 = 0x0040_3f08;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` on normal return and
/// leave it lowered when `f` unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let frame = (saved as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame)?;
    c.g[SP][0] = saved;
    Ok(r)
}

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

/// The PS2 `div` result pair `(lo, hi)` of `n / d` (including its divide-by-zero and overflow
/// answers).
fn ps2_div(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

/// Wait for channel 9's DMA busy bit to clear, advancing to the next event at most one scanline
/// per round and halting after about a second of rounds.
fn wait_dma_idle(c: &mut Cpu, head: u32, what: &str) -> R<()> {
    let mut rounds = 0u32;
    while (((c.lw(DMA_CH9_CHCR) as u32) >> DMA_CH9_BUSY_BIT) & 1) != 0 {
        if !wait_round(c, &mut rounds, head, what) {
            return Err(Unwound);
        }
    }
    Ok(())
}

#[inline]
fn mb_entry_addr(dec: u32, field: u32, slot: u32) -> u32 {
    dec.wrapping_add(field)
        .wrapping_add(slot.wrapping_mul(MB_ENTRY_STRIDE))
}

// --- libmpeg_SequenceHeader (0x00403620). ------------------------------------------------------

/// `void libmpeg_SequenceHeader(MpegDec* dec)` (0x403620): parse the sequence header from the
/// bitstream (field order into `+0x124/+0x128`, frame-rate/bit-rate into `+0x134/+0x138`, the
/// two quantiser-matrix flags `+0x840/+0x844` and their IPU/default-matrix loads, and the
/// extension/user data), then set up the decoder context `dec[0x858]->[0x40]`: default fields
/// when the MPEG-1 flag `+0x848` is clear, the macroblock width/height (`+0x12c/+0x130`), and
/// only when the rounded picture size differs from the context's (`+0/+4`) the work-area
/// allocations (`+0xfc/+0x100/+0x104`), `libmpeg_SetupFrameBuffers` with its six stack
/// arguments, the eight `libmpeg_SetPictureSize` calls and the tail call. Leaves
/// `sx(dec + 0x528)` in `v0` when the size is unchanged.
pub fn lib_mpeg_sequence_header(c: &mut Cpu, dec_full: u64) -> R<()> {
    let dec = dec_full as u32;
    c.sw(dec.wrapping_add(DEC_D4), 0);
    let h = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0x20, 0, 0, 0, 0, 0, 0])?;
    let h32 = h as u32;
    let w = (h32 >> 8) & 0xfff;
    let height = h32 >> 20;
    c.sw(dec.wrapping_add(DEC_F124), height as u64);
    c.sw(dec.wrapping_add(DEC_F128), w as u64);
    if w >= 2801 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(MSG_VERTICAL_SIZE), 0, 0, 0, 0, 0, 0],
        )?;
    }

    let h2 = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0x1e, 0, 0, 0, 0, 0, 0])?;
    let h2_32 = h2 as u32;
    let f134 = h2_32 >> 12;
    let f138 = (h2_32 >> 1) & 0x3ff;
    c.sw(dec.wrapping_add(DEC_F134), f134 as u64);
    c.sw(dec.wrapping_add(DEC_F138), f138 as u64);

    let matrix1 = call_full(c, LIBMPEG_GET_BITS, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(DEC_F840), matrix1);
    if matrix1 != 0 {
        call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            LIBMPEG_IPU_COMMAND,
            [dec_full, 0x5000_0000, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(
            c,
            LIBMPEG_LOAD_IQ_MATRIX,
            [dec_full, 0x5000_0000, 0x0045_3200, 0, 0, 0, 0, 0],
        )?;
    }

    let matrix2 = call_full(c, LIBMPEG_GET_BITS, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(DEC_F844), matrix2);
    if matrix2 != 0 {
        call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            LIBMPEG_IPU_COMMAND,
            [dec_full, 0x5800_0000, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(
            c,
            LIBMPEG_LOAD_IQ_MATRIX,
            [dec_full, 0x5800_0000, 0x0045_3240, 0, 0, 0, 0, 0],
        )?;
    }

    call_full(
        c,
        LIBMPEG_EXTENSION_AND_USER_DATA,
        [dec_full, 0, 0, 0, 0, 0, 0, 0],
    )?;

    let ctx_full = c.lw(dec.wrapping_add(DEC_F858));
    let ctx = ctx_full as u32;
    let tail = with_frame(c, 0xf0, |c, frame| -> R<Option<(u32, u64, u64)>> {
        let dec_ptr_full = c.lw(ctx.wrapping_add(MPEG_CTX_DEC));
        let dec_ptr = dec_ptr_full as u32;
        let mpeg1 = c.lw(dec_ptr.wrapping_add(DEC_F848));
        if mpeg1 == 0 {
            c.sw(dec_ptr.wrapping_add(DEC_F174), 3);
            c.sw(dec_ptr.wrapping_add(DEC_F17C), 1);
            c.sw(dec_ptr.wrapping_add(DEC_F144), 5);
            c.sw(dec_ptr.wrapping_add(DEC_F13C), 1);
            c.sw(dec_ptr.wrapping_add(DEC_F140), 1);
            c.sw(dec_ptr.wrapping_add(DEC_F188), 1);
        }
        let width_low = c.lw(dec_ptr.wrapping_add(DEC_F124)) as u32;
        let mb_w = ((width_low.wrapping_add(0xf) as i32) >> 4) as u32;
        c.sw(dec_ptr.wrapping_add(DEC_F12C), mb_w as u64);

        let mb_h = if mpeg1 == 0 {
            let height_low = c.lw(dec_ptr.wrapping_add(DEC_F128)) as u32;
            ((height_low.wrapping_add(0xf) as i32) >> 4) as u32
        } else {
            let f13c = c.lw(dec_ptr.wrapping_add(DEC_F13C));
            let height_low = c.lw(dec_ptr.wrapping_add(DEC_F128)) as u32;
            if f13c != 0 {
                ((height_low.wrapping_add(0xf) as i32) >> 4) as u32
            } else {
                let v = (height_low.wrapping_add(0x1f) as i32) >> 5;
                ((v as u32) << 1) as u32
            }
        };
        c.sw(dec_ptr.wrapping_add(DEC_F130), mb_h as u64);
        let s6 = sx(mb_h << 4);
        let width_mb = c.lw(dec_ptr.wrapping_add(DEC_F12C)) as u32;
        let old_w = c.lw(ctx);
        let s7 = sx(width_mb << 4);
        if s7 == old_w {
            let old_h = c.lw(ctx.wrapping_add(4));
            if s6 == old_h {
                c.g[V0][0] = sx(dec_ptr.wrapping_add(DEC_F_SHARED));
                return Ok(None);
            }
        }
        c.sw(ctx.wrapping_add(4), s6);
        c.sw(ctx, s7);
        let frame_bytes = sx((s6 as u32).wrapping_mul(0x180).wrapping_mul(s7 as u32) >> 8);
        let pool = sx(dec_ptr.wrapping_add(DEC_F_POOL_IN));
        let pool0 = sx(dec_ptr.wrapping_add(DEC_F_POOL0));
        let pool1 = sx(dec_ptr.wrapping_add(DEC_F_POOL1));
        let pool2 = sx(dec_ptr.wrapping_add(DEC_F_POOL2));
        let pic0 = sx(dec_ptr.wrapping_add(DEC_F_PIC0));
        let pic1 = sx(dec_ptr.wrapping_add(DEC_F_PIC1));
        let pic2 = sx(dec_ptr.wrapping_add(DEC_F_PIC2));
        let pic3 = sx(dec_ptr.wrapping_add(DEC_F_PIC3));
        let pic4 = sx(dec_ptr.wrapping_add(DEC_F_PIC4));
        let shared = sx(dec_ptr.wrapping_add(DEC_F_SHARED));
        let s2 = sx(((s6 as u32 as i32) >> 1) as u32);

        call_full(c, LIBMPEG_WORK_AREA_RESTORE, [pool, 0, 0, 0, 0, 0, 0, 0])?;
        let b0 = call_full(
            c,
            LIBMPEG_WORK_AREA_ALLOC,
            [dec_ptr_full, pool, frame_bytes, 0x40, 0, 0, 0, 0],
        )?;
        c.sw(dec_ptr.wrapping_add(DEC_F_BUF0), b0);
        let b1 = call_full(
            c,
            LIBMPEG_WORK_AREA_ALLOC,
            [dec_ptr_full, pool, frame_bytes, 0x40, 0, 0, 0, 0],
        )?;
        c.sw(dec_ptr.wrapping_add(DEC_F_BUF1), b1);
        let b2 = call_full(
            c,
            LIBMPEG_WORK_AREA_ALLOC,
            [dec_ptr_full, pool, frame_bytes, 0x40, 0, 0, 0, 0],
        )?;
        c.sw(dec_ptr.wrapping_add(DEC_F_BUF2), b2);

        c.sw(frame, shared);
        let r0 = c.lw(dec_ptr.wrapping_add(DEC_F_BUF0));
        let r1 = c.lw(dec_ptr.wrapping_add(DEC_F_BUF1));
        let r2 = c.lw(dec_ptr.wrapping_add(DEC_F_BUF2));
        c.sw(frame.wrapping_add(8), r0);
        c.sw(frame.wrapping_add(0x10), r1);
        c.sw(frame.wrapping_add(0x18), r2);
        c.sw(frame.wrapping_add(0x20), s7);
        c.sw(frame.wrapping_add(0x28), s6);
        call_full(
            c,
            LIBMPEG_SETUP_FRAME_BUFFERS,
            [pool0, pool1, pool2, pic0, pic1, pic2, pic3, pic4],
        )?;

        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pool0, s7, s6, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pool1, s7, s6, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pool2, s7, s6, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pic0, s7, s2, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pic1, s7, s2, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pic2, s7, s2, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pic3, s7, s2, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [pic4, s7, s2, 0, 0, 0, 0, 0])?;
        Ok(Some((dec_ptr, s7, s2)))
    })?;

    if let Some((dec_ptr, s7, s2)) = tail {
        let shared = sx(dec_ptr.wrapping_add(DEC_F_SHARED));
        call_full(c, LIBMPEG_SET_PICTURE_SIZE, [shared, s7, s2, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

fn a_lib_mpeg_sequence_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lib_mpeg_sequence_header(c, arg64(c, 0));
    done_void(c, ra, r);
}

// --- libmpeg_SequenceExtension (0x00403bb0). ---------------------------------------------------

/// `void libmpeg_SequenceExtension(MpegDec* dec)` (0x403bb0): mark the stream MPEG-1, read the
/// 28-bit extension (chroma format `+0x140` with its 4:2:0 error, progressive flag `+0x13c`,
/// profile/level with its accepted 0x44/0x48/0x58 check, x/y/z fields), read 16 bits for the
/// low-bit-rate `w` field, then fold those fields into `+0x124`, `+0x128`, `+0x134`, `+0x138`.
/// Leaves the updated `+0x138` word in `v0`.
pub fn libmpeg_sequence_extension(c: &mut Cpu, dec_full: u64) -> R<()> {
    let dec = dec_full as u32;
    c.sw(dec.wrapping_add(DEC_F848), 1);
    call_full(c, LIBMPEG_SET_IPU_MPEG1_BIT, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let ext_full = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0x1c, 0, 0, 0, 0, 0, 0])?;
    let e = ext_full as u32;
    let x = (e >> 1) & 0xfff;
    let chroma = (e >> 17) & 3;
    let y = (e >> 13) & 3;
    let z = (e >> 15) & 3;
    c.sw(dec.wrapping_add(DEC_F140), chroma as u64);
    if chroma != 1 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(MSG_CHROMA_FORMAT), 0, 0, 0, 0, 0, 0],
        )?;
    }
    let f13c = (e >> 19) & 1;
    c.sw(dec.wrapping_add(DEC_F13C), f13c as u64);
    let profile = e >> 20;
    let wbits = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0x10, 0, 0, 0, 0, 0, 0])?;
    let w = (wbits as u32) >> 8;
    if profile != 0x48 && profile != 0x58 && profile != 0x44 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(MSG_PROFILE_LEVEL), 0, 0, 0, 0, 0, 0],
        )?;
    }

    let old124 = c.lw(dec.wrapping_add(DEC_F124));
    let t0 = x.wrapping_shl(18);
    let old128 = c.lw(dec.wrapping_add(DEC_F128));
    let t1 = w.wrapping_shl(10);
    let old134 = c.lw(dec.wrapping_add(DEC_F134));
    let a3 = (z << 12) | ((old124 as u32) & 0xfff);
    let old138 = c.lw(dec.wrapping_add(DEC_F138));
    let a1 = (y << 12) | ((old128 as u32) & 0xfff);
    let a2 = (old134 as u32).wrapping_add(t0);
    let v0 = (old138 as u32).wrapping_add(t1);
    c.sw(dec.wrapping_add(DEC_F138), v0 as u64);
    c.sw(dec.wrapping_add(DEC_F124), a3 as u64);
    c.sw(dec.wrapping_add(DEC_F128), a1 as u64);
    c.sw(dec.wrapping_add(DEC_F134), a2 as u64);
    c.g[V0][0] = sx(v0);
    Ok(())
}

fn a_libmpeg_sequence_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_sequence_extension(c, arg64(c, 0));
    done_void(c, ra, r);
}

// --- libmpeg_SequenceDisplayExtension (0x00403ce0). --------------------------------------------

/// `void libmpeg_SequenceDisplayExtension(MpegDec* dec)` (0x403ce0): consume three bits, then
/// the 1-bit colour-description flag; when set read three 8-bit colour fields (the third stored
/// at `+0x144`), then the 14-bit width (`+0x148`), a 1-bit flag and the 14-bit height (`+0x14c`).
pub fn libmpeg_sequence_display_extension(c: &mut Cpu, dec_full: u64) -> R<()> {
    let dec = dec_full as u32;
    call_full(c, LIBMPEG_GET_BITS, [dec_full, 3, 0, 0, 0, 0, 0, 0])?;
    let has_colour = call_full(c, LIBMPEG_GET_BITS, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
    if has_colour != 0 {
        call_full(c, LIBMPEG_GET_BITS, [dec_full, 8, 0, 0, 0, 0, 0, 0])?;
        call_full(c, LIBMPEG_GET_BITS, [dec_full, 8, 0, 0, 0, 0, 0, 0])?;
        let colour = call_full(c, LIBMPEG_GET_BITS, [dec_full, 8, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(DEC_F144), colour);
    }
    let width = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0xe, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(DEC_F148), width);
    call_full(c, LIBMPEG_GET_BITS, [dec_full, 1, 0, 0, 0, 0, 0, 0])?;
    let height = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0xe, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(DEC_F14C), height);
    Ok(())
}

fn a_libmpeg_sequence_display_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_sequence_display_extension(c, arg64(c, 0));
    done_void(c, ra, r);
}

// --- libmpeg_RestartDmaCallback (0x00403dd8). --------------------------------------------------

/// `int libmpeg_RestartDmaCallback(Mpeg* mpeg)` (0x403dd8): restart the IPU source DMA of the
/// stream block at `mpeg[16]` (`mpeg+0x40`) plus `0x4c`, and return 1.
pub fn libmpeg_restart_dma_callback(c: &mut Cpu, mpeg_full: u64) -> R<u64> {
    let mpeg = mpeg_full as u32;
    let stream = c.lw(mpeg.wrapping_add(MPEG_F40));
    let arg = sx((stream as u32).wrapping_add(STREAM_DMA_BLOCK));
    call_full(c, SCE_IPU_RESTART_DMA, [arg, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

fn a_libmpeg_restart_dma_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_restart_dma_callback(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_SetupMacroblock (0x00403e00). -----------------------------------------------------

/// `int libmpeg_SetupMacroblock(dec, mbAddr, b, flags, mtype, PMV, mvfs, dmv)` (0x403e00):
/// split the macroblock address into column/row by the picture width in macroblocks
/// (`dec+0x12c`), wait for the channel-9 DMA idle, and for a non-intra block (`flags & 1` clear)
/// reject a motion type outside 1..=3 through `libmpeg_Errorf` (returning 0 after setting
/// `dec+0x11c`), otherwise forward all eight argument lanes to `libmpeg_FormPredictions`, wait
/// again and call `libmpeg_FetchRefBlocks`. Then record the per-buffer entry
/// (`dec[0x6b8..0x6c8 + slot * 0x140]`): done flag, `b == 1 && flags & 2` flag, the intra flag,
/// and the macroblock buffer address in the frame (`+0x1c0`) or the field (`+0x1e0` for
/// structure 2, `+0x1d0` otherwise). Returns 1.
pub fn lib_mpeg_setup_macroblock_value(
    c: &mut Cpu,
    dec_full: u64,
    mb_addr_full: u64,
    b_full: u64,
    flags_full: u64,
    mtype_full: u64,
    vectors: &MbVectors,
) -> R<u64> {
    let dec = dec_full as u32;
    let divisor = c.lw(dec.wrapping_add(DEC_F12C)) as i32;
    let dividend = mb_addr_full as i32;
    let (q, r) = ps2_div(dividend, divisor);
    let lo = flags_full & 1;

    if lo != 0 {
        let slot = c.lw(dec.wrapping_add(DEC_F810)) as u32;
        wait_dma_idle(
            c,
            WAIT_HEAD_FIRST,
            "libmpeg_SetupMacroblock: channel 9 DMA stays busy",
        )?;
        c.sw(mb_entry_addr(dec, DEC_F6C8, slot), 0);
    } else {
        if !matches!(mtype_full as u32, 1..=3) {
            call_full(
                c,
                LIBMPEG_ERRORF,
                [dec_full, sx(FMT_INVALID_MOTION), mtype_full, 0, 0, 0, 0, 0],
            )?;
            c.sw(dec.wrapping_add(DEC_F11C), 1);
            return Ok(0);
        }
        let x = sx((r as u32) << 4);
        let y = sx((q as u32) << 4);
        lib_mpeg_form_predictions_value(c, dec_full, x, y, flags_full as u32, mtype_full, vectors)?;
        wait_dma_idle(
            c,
            WAIT_HEAD_SECOND,
            "libmpeg_SetupMacroblock: channel 9 DMA stays busy",
        )?;
        call_full(c, LIBMPEG_FETCH_REF_BLOCKS, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        let slot = c.lw(dec.wrapping_add(DEC_F810)) as u32;
        c.sw(mb_entry_addr(dec, DEC_F6C8, slot), 1);
    }

    let slot_c4 = c.lw(dec.wrapping_add(DEC_F810)) as u32;
    let c4 = mb_entry_addr(dec, DEC_F6C4, slot_c4);
    if b_full == 1 && (flags_full & 2) != 0 {
        c.sw(c4, b_full);
    } else {
        c.sw(c4, 0);
    }

    let slot_c0 = c.lw(dec.wrapping_add(DEC_F810)) as u32;
    c.sw(mb_entry_addr(dec, DEC_F6C0, slot_c0), lo);

    let structure = c.lw(dec.wrapping_add(DEC_F174)) as u32;
    if structure == 3 {
        let slot = c.lw(dec.wrapping_add(DEC_F810)) as u32;
        let p = c.lw(dec.wrapping_add(DEC_F1C0)) as u32;
        let p4 = c.lw(p.wrapping_add(0x10));
        let target = mb_entry_addr(dec, DEC_F6B8, slot);
        let p0 = c.lw(p);
        let rp = sx((r as u32).wrapping_mul(p4 as u32));
        let add = sx((rp as u32).wrapping_add(q as u32));
        let scaled = sx((add as u32).wrapping_mul(0x180));
        let result = sx((p0 as u32).wrapping_add(scaled as u32));
        c.sw(target, result);
    } else {
        let p = if structure == 2 {
            c.lw(dec.wrapping_add(DEC_F1E0)) as u32
        } else {
            c.lw(dec.wrapping_add(DEC_F1D0)) as u32
        };
        let p4 = c.lw(p.wrapping_add(0x10));
        let slot = c.lw(dec.wrapping_add(DEC_F810)) as u32;
        let p0 = c.lw(p);
        let target = mb_entry_addr(dec, DEC_F6B8, slot);
        let rp = sx((r as u32).wrapping_mul(p4 as u32));
        let add = sx((rp as u32).wrapping_add(q as u32));
        let scaled = sx((add as u32).wrapping_mul(0x180));
        let result = sx((p0 as u32).wrapping_add(scaled as u32));
        c.sw(target, result);
    }
    Ok(1)
}

/// `int libmpeg_SetupMacroblock(dec, mbAddr, b, flags, mtype, PMV, mvfs, dmv)` (0x403e00) over
/// the guest's `PMV`/`mvfs`/`dmv` arrays: reads them into owned values (the old body only passed
/// them on to `libmpeg_FormPredictions`) and runs the core.
pub fn lib_mpeg_setup_macroblock(
    c: &mut Cpu,
    dec_full: u64,
    mb_addr_full: u64,
    b_full: u64,
    flags_full: u64,
    mtype_full: u64,
    pmv_full: u64,
    mvfs_full: u64,
    dmv_full: u64,
) -> R<u64> {
    let vectors = MbVectors {
        pmv: read_words(c, pmv_full as u32),
        field_select: read_words(c, mvfs_full as u32),
        dm_vector: read_words(c, dmv_full as u32),
    };
    lib_mpeg_setup_macroblock_value(
        c,
        dec_full,
        mb_addr_full,
        b_full,
        flags_full,
        mtype_full,
        &vectors,
    )
}

fn a_lib_mpeg_setup_macroblock(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lib_mpeg_setup_macroblock(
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
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_3620,
        a_lib_mpeg_sequence_header,
        "libmpeg_SequenceHeader",
    ),
    (
        0x0040_3bb0,
        a_libmpeg_sequence_extension,
        "libmpeg_SequenceExtension",
    ),
    (
        0x0040_3ce0,
        a_libmpeg_sequence_display_extension,
        "libmpeg_SequenceDisplayExtension",
    ),
    (
        0x0040_3dd8,
        a_libmpeg_restart_dma_callback,
        "libmpeg_RestartDmaCallback",
    ),
    (
        0x0040_3e00,
        a_lib_mpeg_setup_macroblock,
        "libmpeg_SetupMacroblock",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_4`).
    const GATE: u32 = DATA + 0x45d0;
    const MAGIC: u32 = 0x5e31_001b;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const PRED_JOURNAL: u32 = F + 0x800;
    const PMV_AREA: u32 = F + 0x5000;
    const MVFS_AREA: u32 = F + 0x5100;
    const DMV_AREA: u32 = F + 0x5200;
    const CFG_FETCH_SLOT: u32 = F + 0x84;
    const CTL_BASE: u32 = F + 0x100;
    const SCRIPT: u32 = F + 0x400;
    const JOURNAL: u32 = F + 0x600;
    const DEC: u32 = F + 0x2000;
    const DEC_CTX: u32 = F + 0x3000;
    const PICS: u32 = F + 0x4000;
    const NONE: u32 = 0xffff_ffff;

    const CTL_GET_BITS: u32 = 0;
    const CTL_ERROR: u32 = 1;
    const CTL_IPU_WAIT: u32 = 2;
    const CTL_IPU_CMD: u32 = 3;
    const CTL_LOAD_IQ: u32 = 4;
    const CTL_EXT_DATA: u32 = 5;
    const CTL_WA_RESTORE: u32 = 6;
    const CTL_WA_ALLOC: u32 = 7;
    const CTL_SETUP_FB: u32 = 8;
    const CTL_SET_PIC: u32 = 9;
    const CTL_SET_MPEG1: u32 = 10;
    const CTL_ERRORF: u32 = 11;
    const CTL_FORM_PRED: u32 = 12;
    const CTL_FETCH_REF: u32 = 13;
    const CTL_RESTART_DMA: u32 = 14;

    const ENTRY_SEQ: u32 = 0x0040_3620;
    const ENTRY_EXT: u32 = 0x0040_3bb0;
    const ENTRY_DISP: u32 = 0x0040_3ce0;
    const ENTRY_RESTART: u32 = 0x0040_3dd8;
    const ENTRY_SETUP_MB: u32 = 0x0040_3e00;

    fn armed(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    /// Advance a fake's call counter; on its configured unwind call leave the deterministic
    /// unwound `v0`/`pc` and return `None`.
    fn tick(c: &mut Cpu, idx: u32) -> Option<u32> {
        let ctl = CTL_BASE + 8 * idx;
        let n = c.bus.read32(ctl);
        c.bus.write32(ctl, n.wrapping_add(1));
        let unwind_at = c.bus.read32(ctl + 4);
        if unwind_at != 0 && n.wrapping_add(1) == unwind_at {
            c.g[V0][0] = 0x5e31_1000u64.wrapping_add(n as u64);
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            None
        } else {
            Some(n)
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn set_unwind(c: &mut Cpu, idx: u32, at: u32) {
        c.bus.write32(CTL_BASE + 8 * idx + 4, at);
    }

    fn reset_ctl(c: &mut Cpu) {
        for i in 0..15u32 {
            c.bus.write32(CTL_BASE + 8 * i, 0);
            c.bus.write32(CTL_BASE + 8 * i + 4, 0);
        }
        c.bus.write32(CFG_FETCH_SLOT, NONE);
    }

    macro_rules! leaf_fake {
        ($name:ident, $gen:ident, $idx:expr, $v:expr) => {
            fn $name(c: &mut Cpu) {
                if !armed(c) {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                if let Some(n) = tick(c, $idx) {
                    let f = $v;
                    answer(c, f(n));
                }
            }
        };
    }

    fn fake_get_bits(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_get_bits),
                ssx3_ee::s15::f_004072e8__generated,
            );
        }
        if let Some(n) = tick(c, CTL_GET_BITS) {
            let v = if n < 16 {
                c.bus.read32(SCRIPT + 4 * n)
            } else {
                fakes::mix(n as u64) as u32
            };
            answer(c, sx(v));
        }
    }

    fn fake_setup_frame_buffers(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_setup_frame_buffers),
                ssx3_ee::s15::f_004039f0__generated,
            );
        }
        if let Some(n) = tick(c, CTL_SETUP_FB) {
            for (i, reg) in [T0, T1, T2, T3].into_iter().enumerate() {
                c.bus.write64(JOURNAL + 8 * i as u32, c.g[reg][0]);
            }
            let sp = c.g[SP][0] as u32;
            for (i, off) in [0u32, 8, 0x10, 0x18, 0x20, 0x28].into_iter().enumerate() {
                let v = c.lw(sp.wrapping_add(off));
                c.bus.write64(JOURNAL + 0x20 + 8 * i as u32, v);
            }
            answer(c, fakes::mix(n as u64 ^ 0x88));
        }
    }

    /// `libmpeg_SetupPredBlock` (0x404758), which the real `libmpeg_FormPredictions` calls on the
    /// old side and the typed `lib_mpeg_form_predictions_value` calls on the new one: journals
    /// all eight register lanes and the four stack arguments (the last eight calls) and answers
    /// from the call index. `FormPredictions` itself runs real code on both sides.
    fn fake_setup_pred_block(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_setup_pred_block),
                ssx3_ee::s15::f_00404758__generated,
            );
        }
        if let Some(n) = tick(c, CTL_FORM_PRED) {
            let sp = c.g[SP][0] as u32;
            let regs = [
                c.g[A0][0],
                c.g[A1][0],
                c.g[A2][0],
                c.g[A3][0],
                c.g[T0][0],
                c.g[T1][0],
                c.g[T2][0],
                c.g[T3][0],
                c.lw(sp),
                c.lw(sp.wrapping_add(8)),
                c.lw(sp.wrapping_add(0x10)),
                c.lw(sp.wrapping_add(0x18)),
            ];
            let base = PRED_JOURNAL + (n % 8) * 0x80;
            for (i, v) in regs.into_iter().enumerate() {
                c.bus.write64(base + 8 * i as u32, v);
            }
            answer(c, fakes::mix(n as u64 ^ 0x50));
        }
    }

    fn fake_fetch_ref_blocks(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_fetch_ref_blocks),
                ssx3_ee::s15::f_00408988__generated,
            );
        }
        if let Some(n) = tick(c, CTL_FETCH_REF) {
            let slot = c.bus.read32(CFG_FETCH_SLOT);
            if slot != NONE {
                let dec = c.g[A0][0] as u32;
                c.bus.write32(dec.wrapping_add(0x810), slot);
            }
            answer(c, fakes::mix(n as u64 ^ 0x98));
        }
    }

    leaf_fake!(fake_error, f_004034a8__generated, CTL_ERROR, |_n: u32| 0u64);
    leaf_fake!(
        fake_ipu_wait,
        f_00406e20__generated,
        CTL_IPU_WAIT,
        |_n: u32| 0u64
    );
    leaf_fake!(
        fake_ipu_cmd,
        f_00406df0__generated,
        CTL_IPU_CMD,
        |_n: u32| 0u64
    );
    leaf_fake!(
        fake_load_iq,
        f_00403ad0__generated,
        CTL_LOAD_IQ,
        |_n: u32| 0u64
    );
    leaf_fake!(
        fake_ext_data,
        f_004076f8__generated,
        CTL_EXT_DATA,
        |_n: u32| 0u64
    );
    leaf_fake!(
        fake_wa_restore,
        f_00402d78__generated,
        CTL_WA_RESTORE,
        |_n: u32| 0u64
    );
    leaf_fake!(
        fake_wa_alloc,
        f_00402d88__generated,
        CTL_WA_ALLOC,
        |n: u32| sx(0x1234_0000u32 | (n & 0xff))
    );
    leaf_fake!(
        fake_set_pic,
        f_00403600__generated,
        CTL_SET_PIC,
        |n: u32| 0x1234_5678_9abc_def0u64 ^ n as u64
    );
    leaf_fake!(
        fake_set_mpeg1,
        f_00405b48__generated,
        CTL_SET_MPEG1,
        |_n: u32| 0u64
    );
    leaf_fake!(fake_errorf, f_00403470__generated, CTL_ERRORF, |_n: u32| {
        0u64
    });
    leaf_fake!(
        fake_restart_dma,
        f_004094e8__generated,
        CTL_RESTART_DMA,
        |_n: u32| 0u64
    );

    fn install_fakes() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004072E8),
                fake_get_bits,
                prev_cell(fake_get_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
                fake_error,
                prev_cell(fake_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406E20),
                fake_ipu_wait,
                prev_cell(fake_ipu_wait),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406DF0),
                fake_ipu_cmd,
                prev_cell(fake_ipu_cmd),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403AD0),
                fake_load_iq,
                prev_cell(fake_load_iq),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004076F8),
                fake_ext_data,
                prev_cell(fake_ext_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402D78),
                fake_wa_restore,
                prev_cell(fake_wa_restore),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402D88),
                fake_wa_alloc,
                prev_cell(fake_wa_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004039F0),
                fake_setup_frame_buffers,
                prev_cell(fake_setup_frame_buffers),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403600),
                fake_set_pic,
                prev_cell(fake_set_pic),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00405B48),
                fake_set_mpeg1,
                prev_cell(fake_set_mpeg1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403470),
                fake_errorf,
                prev_cell(fake_errorf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00404758),
                fake_setup_pred_block,
                prev_cell(fake_setup_pred_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408988),
                fake_fetch_ref_blocks,
                prev_cell(fake_fetch_ref_blocks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004094E8),
                fake_restart_dma,
                prev_cell(fake_restart_dma),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        install_fakes();
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0012_3450u32.wrapping_add(4 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        reset_ctl(c);
        r
    }

    fn zero_caller(c: &mut Cpu) {
        for r in [A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn dma_event(c: &mut Cpu) -> bool {
        c.bus.write32(DMA_CH9_CHCR, 0);
        false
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

    // --- libmpeg_SequenceHeader. ---------------------------------------------------------------
    // Branches reached (seeds 0..127 sweep width >= 2801 / < 2801; both quantiser-matrix
    // load/default legs; MPEG-1 flag set/clear with +0x13c set/clear and the default fields;
    // unchanged size (early return with v0 = dec+0x528), width equal/height changed, width
    // changed, and both changed; the work-area restore/allocation calls, SetupFrameBuffers
    // with t0..t3 and its six stack words journaled, the eight SetPictureSize calls and the
    // tail call); seeds 128..191 repeat combinations with a fake unwinding at a call.
    // Not reached: an event due inside a non-wait loop (native code charges no cycles); the
    // channel-9 wait is not part of this function.

    pair_u64!(
        old_seq_header,
        new_seq_header,
        ssx3_ee::s15::f_00403620__generated,
        a_lib_mpeg_sequence_header
    );

    fn seq_header_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_SEQ);
        let mut k = seed % 128;
        let mut pick = |n: u32| {
            let v = k % n;
            k /= n;
            v
        };
        let width_err = pick(2);
        let mat1 = pick(2);
        let mat2 = pick(2);
        let mpeg1 = pick(2);
        let f13c = pick(2);
        let size_case = pick(4);
        fill(c, &mut r, DEC, 0xc00 / 4);
        fill(c, &mut r, DEC_CTX, 0x40 / 4);
        c.bus.write32(DEC + DEC_F858, DEC_CTX);
        c.bus.write32(DEC_CTX + MPEG_CTX_DEC, DEC);
        let field1 = 1 + r.next_u32() % 80;
        let field2 = if width_err != 0 {
            2801 + r.next_u32() % 100
        } else {
            1 + r.next_u32() % 80
        };
        let low_byte = r.next_u32() & 0xff;
        c.bus
            .write32(SCRIPT, (field1 << 20) | (field2 << 8) | low_byte);
        for i in 1..16u32 {
            c.bus.write32(SCRIPT + 4 * i, r.next_u32());
        }
        c.bus.write32(SCRIPT + 8, mat1);
        c.bus.write32(SCRIPT + 12, mat2);
        let mpeg1_word = if mpeg1 != 0 { 1 + r.next_u32() % 7 } else { 0 };
        c.bus.write32(DEC + DEC_F848, mpeg1_word);
        c.bus.write32(DEC + DEC_F13C, f13c);
        let mb_w = field1.wrapping_add(15) >> 4;
        let mb_h = if mpeg1_word != 0 && f13c == 0 {
            ((field2.wrapping_add(31) >> 5) << 1) as u32
        } else {
            field2.wrapping_add(15) >> 4
        };
        let s7 = mb_w << 4;
        let s6 = mb_h << 4;
        let (w0, w1) = match size_case {
            0 => (s7, s6),
            1 => (s7, s6.wrapping_add(16)),
            2 => (s7.wrapping_add(16), s6),
            _ => (r.next_u32() % 2000, r.next_u32() % 2000),
        };
        c.bus.write32(DEC_CTX, w0);
        c.bus.write32(DEC_CTX + 4, w1);
        if seed >= 128 {
            if seed % 23 == 0 {
                set_unwind(c, CTL_GET_BITS, 1 + (seed / 23) % 4);
            }
            if seed % 29 == 0 {
                set_unwind(c, CTL_SET_PIC, 1 + (seed / 29) % 9);
            }
            if seed % 31 == 0 {
                set_unwind(c, CTL_WA_ALLOC, 1 + (seed / 31) % 3);
            }
            if seed % 37 == 0 {
                set_unwind(c, CTL_ERROR, 1);
            }
        }
        let mut dec_full = DEC as u64;
        if seed >= 128 && seed % 2 == 0 {
            dec_full |= high_bits(&mut r, seed);
        }
        c.g[A0][0] = dec_full;
        zero_caller(c);
    }

    #[test]
    fn lib_mpeg_sequence_header_boundary() {
        fakes::boundary(old_seq_header, new_seq_header, 192, &seq_header_setup);
    }

    // --- libmpeg_SequenceExtension. ------------------------------------------------------------
    // Branches reached (seeds 0..63 sweep chroma format 0..3 with 1 valid and the others
    // reporting the 4:2:0 error; profile 0x48/0x58/0x44 accepted and an unsupported profile
    // reporting the error; x/y/z/flag fields and the 16-bit w shift into +0x124/+0x128/
    // +0x134/+0x138; seeds 64..127 repeat with fake unwinds on GetBits/Error/SetIpuMpeg1Bit).

    pair_u64!(
        old_seq_extension,
        new_seq_extension,
        ssx3_ee::s15::f_00403bb0__generated,
        a_libmpeg_sequence_extension
    );

    fn seq_extension_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_EXT);
        let mut k = seed;
        let mut pick = |n: u32| {
            let v = k % n;
            k /= n;
            v
        };
        let chroma = pick(4);
        let profile = [0x48u32, 0x58, 0x44, 0x47, 0x80][pick(5) as usize];
        let y = pick(4);
        let z = pick(4);
        let flag = pick(2);
        let bit0 = pick(2);
        let x = r.next_u32() & 0xfff;
        let ext = (profile << 20)
            | (flag << 19)
            | (chroma << 17)
            | (z << 15)
            | (y << 13)
            | (x << 1)
            | bit0;
        fill(c, &mut r, DEC, 0x900 / 4);
        for i in 0..16u32 {
            c.bus.write32(SCRIPT + 4 * i, r.next_u32());
        }
        c.bus.write32(SCRIPT, ext);
        c.bus.write32(SCRIPT + 4, r.next_u32() & 0xffff);
        if seed >= 64 {
            if seed % 17 == 0 {
                set_unwind(c, CTL_GET_BITS, 1 + (seed / 17) % 2);
            }
            if seed % 19 == 0 {
                set_unwind(c, CTL_ERROR, 1 + (seed / 19) % 2);
            }
            if seed % 23 == 0 {
                set_unwind(c, CTL_SET_MPEG1, 1);
            }
        }
        c.g[A0][0] = DEC as u64 | high_bits(&mut r, seed);
        zero_caller(c);
    }

    #[test]
    fn libmpeg_sequence_extension_boundary() {
        fakes::boundary(
            old_seq_extension,
            new_seq_extension,
            128,
            &seq_extension_setup,
        );
    }

    // --- libmpeg_SequenceDisplayExtension. -----------------------------------------------------
    // Branches reached (seeds 0..47): the colour-description flag zero (skips the three 8-bit
    // reads, +0x144 untouched) and nonzero (whole-register nonzero including 0x8000_0000; reads
    // three 8-bit fields, stores the third at +0x144), then the 14-bit width/flag/14-bit height
    // stores; seeds 48..63 repeat with GetBits unwinding at a call.

    pair_u64!(
        old_seq_display,
        new_seq_display,
        ssx3_ee::s15::f_00403ce0__generated,
        a_libmpeg_sequence_display_extension
    );

    fn seq_display_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_DISP);
        fill(c, &mut r, DEC, 0x900 / 4);
        for i in 0..16u32 {
            c.bus.write32(SCRIPT + 4 * i, r.next_u32());
        }
        let flag = match seed % 3 {
            0 => 0u32,
            1 => 1,
            _ => 0x8000_0000,
        };
        c.bus.write32(SCRIPT + 4, flag);
        if seed >= 48 && seed % 11 == 0 {
            set_unwind(c, CTL_GET_BITS, 1 + (seed / 11) % 7);
        }
        c.g[A0][0] = DEC as u64 | high_bits(&mut r, seed);
        zero_caller(c);
    }

    #[test]
    fn libmpeg_sequence_display_extension_boundary() {
        fakes::boundary(old_seq_display, new_seq_display, 64, &seq_display_setup);
    }

    // --- libmpeg_RestartDmaCallback. -----------------------------------------------------------
    // Branches reached: stream pointer at mpeg+0x40 zero, near the 32-bit top edge (add 0x4c
    // wraps and sign-extends), negative-looking, and random; whole incoming a0 with high bits;
    // restart call normal (returns 1) and unwinding (seed % 7 == 0, leaves the fake's v0).

    pair_u64!(
        old_restart_dma,
        new_restart_dma,
        ssx3_ee::s15::f_00403dd8__generated,
        a_libmpeg_restart_dma_callback
    );

    fn restart_dma_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_RESTART);
        fill(c, &mut r, DEC, 0x100 / 4);
        let stream = match seed % 5 {
            0 => 0u32,
            1 => 0x7fff_ffc0,
            2 => 0x8000_0000u32.wrapping_sub(0x4c),
            3 => 0xffff_ff00,
            _ => r.next_u32(),
        };
        c.bus.write32(DEC + MPEG_F40, stream);
        if seed % 7 == 0 {
            set_unwind(c, CTL_RESTART_DMA, 1);
        }
        c.g[A0][0] = DEC as u64 | high_bits(&mut r, seed);
        zero_caller(c);
    }

    #[test]
    fn libmpeg_restart_dma_callback_boundary() {
        fakes::boundary(old_restart_dma, new_restart_dma, 48, &restart_dma_setup);
    }

    // --- libmpeg_SetupMacroblock. --------------------------------------------------------------
    // Branches reached (seeds 0..119): flags&1 set (intra: wait then done=0) and clear
    // (motion type 1/2/3 valid: FormPredictions (real code on both sides, its SetupPredBlock calls journaled), wait,
    // FetchRefBlocks then done=1; motion type 0/4 invalid: Errorf with whole t0, +0x11c=1 and
    // return 0); b == 1 with flags&2 set/clear, b != 1 and b with high bits; all three picture
    // structures 3/2/other with p[0]/p[4] arithmetic; divisor nonzero/zero/-1 with wrapping
    // dividend including i32::MIN; channel-9 busy poll terminating through the event hook
    // (both wait heads) and idle; FetchRefBlocks-only slot mutations
    // proving the re-read of dec+0x810; seeds 120..159 repeat with Errorf/SetupPredBlock/
    // FetchRefBlocks unwinding at a call.

    pair_u64!(
        old_setup_mb,
        new_setup_mb,
        ssx3_ee::s15::f_00403e00__generated,
        a_lib_mpeg_setup_macroblock
    );

    fn setup_mb_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_SETUP_MB);
        let lo = seed % 2;
        let mtype_sel = (seed / 2) % 5;
        let struct_sel = (seed / 10) % 3;
        let b_sel = (seed / 30) % 4;
        let flag2 = (seed / 7) % 2;
        let busy = (seed / 3) % 2;
        let div_sel = (seed / 5) % 4;
        fill(c, &mut r, DEC, 0xc00 / 4);
        fill(c, &mut r, PICS, 0x100 / 4);
        let divisor = match div_sel {
            0 => 0u32,
            1 => 0xffff_ffff,
            2 => 1,
            _ => 1 + r.next_u32() % 40,
        };
        c.bus.write32(DEC + DEC_F12C, divisor);
        c.bus.write32(DEC + DEC_F810, r.next_u32() % 4);
        let structure = [3u32, 2, 1][struct_sel as usize];
        c.bus.write32(DEC + DEC_F174, structure);
        for (i, off) in [DEC_F1C0, DEC_F1D0, DEC_F1E0].into_iter().enumerate() {
            let p = PICS + 0x40 * i as u32;
            c.bus.write32(DEC + off, p);
            c.bus.write32(p, r.next_u32());
            c.bus.write32(p + 0x10, r.next_u32());
        }
        let mb_addr = match seed % 5 {
            0 => 0x8000_0000u32,
            1 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        let mb_full = ((r.next_u32() as u64) << 32) | mb_addr as u64;
        let flags = (r.next_u32() as u64 & !3u64) | lo as u64 | ((flag2 as u64) << 1);
        let b_full = match b_sel {
            0 => 0u64,
            1 => 1,
            2 => 2,
            _ => 0x0000_0001_0000_0001,
        };
        let mtype_base = [0u32, 1, 2, 3, 4][mtype_sel as usize];
        let mtype_full = match seed % 3 {
            1 => 0xdead_beef_0000_0000u64 | mtype_base as u64,
            2 => 0xffff_ffff_0000_0000u64 | mtype_base as u64,
            _ => mtype_base as u64,
        };
        // The arrays are real (the typed side reads them): pointer lanes keep random high bits.
        fill(c, &mut r, PMV_AREA, 8);
        fill(c, &mut r, MVFS_AREA, 4);
        fill(c, &mut r, DMV_AREA, 4);
        for i in 0..4u32 {
            let v = r.next_u32() & 1;
            c.bus.write32(MVFS_AREA + 4 * i, v);
        }
        let pmv = ((r.next_u32() as u64) << 32) | PMV_AREA as u64;
        let mvfs = ((r.next_u32() as u64) << 32) | MVFS_AREA as u64;
        let dmv = ((r.next_u32() as u64) << 32) | DMV_AREA as u64;
        match seed % 7 {
            3 => {
                c.bus.write32(CFG_FETCH_SLOT, (seed / 7) % 4);
            }
            _ => {}
        }
        if busy != 0 {
            c.bus
                .write32(DMA_CH9_CHCR, 0x100 | (r.next_u32() & !0x100u32));
            c.next_event = c.cycles.wrapping_add(1);
            c.hooks.event = dma_event;
        } else {
            c.bus.write32(DMA_CH9_CHCR, 0);
        }
        if seed >= 120 {
            if seed % 13 == 0 {
                set_unwind(c, CTL_ERRORF, 1);
            }
            if seed % 17 == 0 {
                set_unwind(c, CTL_FORM_PRED, 1); // unwinds at a SetupPredBlock call
            }
            if seed % 19 == 0 {
                set_unwind(c, CTL_FETCH_REF, 1);
            }
        }
        c.g[A0][0] = DEC as u64 | high_bits(&mut r, seed);
        c.g[A1][0] = mb_full;
        c.g[A2][0] = b_full;
        c.g[A3][0] = flags;
        c.g[T0][0] = mtype_full;
        c.g[T1][0] = pmv;
        c.g[T2][0] = mvfs;
        c.g[T3][0] = dmv;
    }

    /// The typed side runs `FormPredictions` and `DualPrimeArithmetic` in Rust: the old side's
    /// real entries for them are not compared (their `SetupPredBlock`/`Errorf` calls are).
    fn drop_form_predictions(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            LIBMPEG_FORM_PREDICTIONS | 0x0040_5e30 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn lib_mpeg_setup_macroblock_boundary() {
        fakes::boundary_mapped(
            old_setup_mb,
            new_setup_mb,
            160,
            &setup_mb_setup,
            drop_form_predictions,
            &[],
        );
    }
}
