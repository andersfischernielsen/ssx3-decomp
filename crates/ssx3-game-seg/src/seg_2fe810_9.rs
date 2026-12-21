//! `seg_2fe810_9` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_2fe810-9`): the MPEG extension parsers, the output-buffer check, the raw
//! output copy and the timestamp/DMA helpers from `src/seg/seg_2fe810.cpp`.
//!
//! The `MpegDec`/`Picture`/`PicRecord` state stays in guest RAM at its real layouts, reached
//! through the named field offsets below. Calls into code that is still register-level stay
//! whole-lane `call_full` calls by address, so the call logs (including the 64-bit `__muldi3`
//! operands and results) match the generated bodies'. The parser loops call `libmpeg_GetBits`
//! and friends by address; the legacy interrupt mask functions `DIntr`/`EIntr` remain guest
//! calls around the DMA kicks, since their CP0 status manipulation is observable to the
//! surrounding generated code.
//!
//! Floats: none. Not reproduced on purpose: cycle charges (except the DMA wait rounds, which
//! advance to the next event at most one scanline so a stuck channel cannot spin forever),
//! guest stack frames and saved registers (apart from the DMA buffer frame of
//! `libmpeg_CheckOutputBuffer` and the resume frame of `libmpeg_ExtraBitInformation`), event
//! back-edge delivery timing (the 60 Hz boundary fixtures never make an event due), and stale
//! argument registers for callees that ignore them. Kernel services: none; no function is held
//! out of `TYPED`.
//!
//! `libmpeg_ExtraBitInformation` is dispatcher-shaped in the generated body (an event can unwind
//! at the loop head `0x0040_7a28`). Its adapter keeps a small private resume frame below `sp`
//! holding the sys pointer and caller `ra`, so a re-entry at `0x0040_7a28` finishes the flush and
//! resumes the loop, and restores the caller exactly as the old epilogue did.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBMPEG_GET_BITS: u32 = 0x0040_72e8;
const LIBMPEG_FLUSH_BITS: u32 = 0x0040_71f8;
const LIBMPEG_IPU_WAIT_BUSY: u32 = 0x0040_6e20;
const LIBMPEG_IPU_COMMAND: u32 = 0x0040_6df0;
const LIBMPEG_ERROR: u32 = 0x0040_34a8;
const LIBMPEG_EXTENSION_AND_USER_DATA: u32 = 0x0040_76f8;
const LIBMPEG_MULDI3: u32 = 0x0041_14d0;
const SPRINTF: u32 = 0x0041_7828;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `MpegDec` / `mpegSys` fields.
const MPEG_FD4: u32 = 0xd4;
const MPEG_FD8: u32 = 0xd8;
const MPEG_FDC: u32 = 0xdc;
const MPEG_FE0: u32 = 0xe0;
const MPEG_FE4: u32 = 0xe4;
const MPEG_FE8: u32 = 0xe8;
const MPEG_F13C: u32 = 0x13c;
const MPEG_F150: u32 = 0x150;
const MPEG_F164: u32 = 0x164;
const MPEG_F168: u32 = 0x168;
const MPEG_F16C: u32 = 0x16c;
const MPEG_F170: u32 = 0x170;
const MPEG_F174: u32 = 0x174;
const MPEG_F178: u32 = 0x178;
const MPEG_F17C: u32 = 0x17c;
const MPEG_F180: u32 = 0x180;
const MPEG_F184: u32 = 0x184;
const MPEG_F188: u32 = 0x188;
const MPEG_F18C: u32 = 0x18c;
const MPEG_F198: u32 = 0x198;
const MPEG_F1A4: u32 = 0x1a4;
const MPEG_F1A8: u32 = 0x1a8;
const MPEG_F1AC: u32 = 0x1ac;
const MPEG_F70: u32 = 0x70;
const MPEG_F78: u32 = 0x78;
const MPEG_F80: u32 = 0x80;
const MPEG_F88: u32 = 0x88;
const MPEG_F90: u32 = 0x90;
const MPEG_FF0: u32 = 0xf0;
const MPEG_FF8: u32 = 0xf8;
const MPEG_F840: u32 = 0x840;
const MPEG_F844: u32 = 0x844;
const MPEG_F84C: u32 = 0x84c;
const MPEG_F850: u32 = 0x850;
const MPEG_F854: u32 = 0x854;

/// `Picture` / `PicRecord` fields.
const PIC_WORD0: u32 = 0x00;
const PIC_F04: u32 = 0x04;
const PIC_F08: u32 = 0x08;
const PIC_F0C: u32 = 0x0c;
const PIC_F10: u32 = 0x10;
const PIC_F18: u32 = 0x18;
const PIC_F20: u32 = 0x20;
const PIC_F2C: u32 = 0x2c;
const PIC_F30: u32 = 0x30;
const PIC_F34: u32 = 0x34;
const PIC_F38: u32 = 0x38;
const PIC_F3C: u32 = 0x3c;
const PIC_F40: u32 = 0x40;

/// IPU control register and the DMA channel register windows.
const IPU_CTRL: u32 = 0x1000_2010;
const IPU_DMA_MADR: u32 = 0x1000_b010;
const IPU_DMA_QWC: u32 = 0x1000_b020;
const IPU_DMA_CHCR: u32 = 0x1000_b000;
const IPU_DMA_CHCR_START: u32 = 0x100;
const IPU_DMA_START_CMD: u32 = 0x101;

const CH8_BASE: u32 = 0x1000_d000;
const CH8_CHCR: u32 = CH8_BASE + 0x00;
const CH8_MADR: u32 = CH8_BASE + 0x10;
const CH8_QWC: u32 = CH8_BASE + 0x20;
const CH8_SADR: u32 = CH8_BASE + 0x80;

const CH9_BASE: u32 = 0x1000_d400;
const CH9_CHCR: u32 = CH9_BASE + 0x00;
const CH9_MADR: u32 = CH9_BASE + 0x10;
const CH9_QWC: u32 = CH9_BASE + 0x20;
const CH9_SADR: u32 = CH9_BASE + 0x80;

const DMA_BUSY: u32 = 0x100;
const COPY_MASK: u32 = 0x0fff_ffff;
const PIC_SIZE_ROW: i32 = 0x180;
const PIC_SIZE_FIELD: i32 = 0xc0;
const PIC_ROW_SHIFT: i32 = 4;
const COPY_FIELDS_STRIDE: i32 = 0xc0;
const TIMESTAMP_WRAP_INC: u32 = 0x400;

/// Message/format strings passed to `sprintf` and `libmpeg_Error`.
const CHECK_OUTPUT_FMT: u32 = 0x0049_80a8;
const QUANT_ERR_RESERVED: u32 = 0x0049_8010;
const QUANT_ERR_SECOND: u32 = 0x0049_8038;

/// Extra-bit-information resume frame and loop head.
const EB_ENTRY: u32 = 0x0040_7a10;
const EB_HEAD: u32 = 0x0040_7a28;
const EB_END: u32 = 0x0040_7a58;
const EB_FRAME: u32 = 0x20;
const EB_SAVED_SYS: u32 = 0x0;
const EB_SAVED_RA: u32 = 0x10;

/// DMA wait heads and one NTSC scanline of the wait-round bound (about a second of rounds).
const COPY_WAIT_TO_HEAD: u32 = 0x0040_83d0;
const COPY_WAIT_FROM_HEAD: u32 = 0x0040_8448;
const COPY_WAIT_QWC_HEAD: u32 = 0x0040_8470;
const COPY_ROW_HEAD: u32 = 0x0040_8370;
const COPY_FIELD_HEAD: u32 = 0x0040_8360;
const PICTURE_DISPLAY_HEAD: u32 = 0x0040_7cb8;
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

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

fn call1(c: &mut Cpu, target: u32, a0: u64) -> R<u64> {
    call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])
}

fn call2(c: &mut Cpu, target: u32, a0: u64, a1: u64) -> R<u64> {
    call_full(c, target, [a0, a1, 0, 0, 0, 0, 0, 0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return and
/// left lowered when `f` unwinds (the old prologue/epilogue).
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

#[inline]
fn sign_extend_low32(v: u64) -> u64 {
    sx(v as u32)
}

/// Let a polling round advance to the next event (at most one scanline) and deliver events due
/// at `head`; halt after about a second of rounds.
fn wait_round(c: &mut Cpu, round: &mut u32, head: u32, what: &str) -> bool {
    *round += 1;
    if *round > MAX_WAIT_ROUNDS {
        (c.hooks.fatal)(c, head, what);
        return false;
    }
    let step = c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC_CYCLES);
    c.cycles += step;
    if c.cycles >= c.next_event {
        deliver_event_here(c, head);
    }
    true
}

fn wait_dma_idle(c: &mut Cpu, chcr: u32, head: u32, what: &str) -> bool {
    let mut rounds = 0u32;
    while ((c.lw(chcr) as u32) & DMA_BUSY) != 0 {
        if !wait_round(c, &mut rounds, head, what) {
            return false;
        }
    }
    true
}

fn wait_dma_qwc_zero(c: &mut Cpu, qwc: u32, head: u32, what: &str) -> bool {
    let mut rounds = 0u32;
    while c.lw(qwc) != 0 {
        if !wait_round(c, &mut rounds, head, what) {
            return false;
        }
    }
    true
}

// --- Adapt-er epilogues. -----------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- libmpeg_PictureCodingExtension (0x407820). ------------------------------------------------

/// `void libmpeg_PictureCodingExtension(MpegDec* sys)` (0x407820): reads the four `f_code`
/// nibbles, the picture structure and the display/flag fields, updates the IPU control register
/// bits, and on a set extension bit reads the final four fields and the trailing 8-bit value.
/// Returns the tail `GetBits` result, or zero when the extension flag is clear.
pub fn picture_coding_extension(c: &mut Cpu, sys_full: u64) -> R<u64> {
    let sys = sys_full as u32;
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 4)?;
    c.sw(sys.wrapping_add(MPEG_F164), v);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 4)?;
    c.sw(sys.wrapping_add(MPEG_F168), v);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 4)?;
    c.sw(sys.wrapping_add(MPEG_F16C), v);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 4)?;
    c.sw(sys.wrapping_add(MPEG_F170), v);

    let field = call2(c, LIBMPEG_GET_BITS, sys_full, 2)?;
    let ctrl = (c.lw(IPU_CTRL) as u32) & 0xfffc_ffff;
    c.sw(IPU_CTRL, (ctrl | ((field as u32) << 16)) as u64);

    let field = call2(c, LIBMPEG_GET_BITS, sys_full, 2)?;
    c.sw(sys.wrapping_add(MPEG_F174), field);
    if c.lw(sys.wrapping_add(MPEG_FD4)) == 0 {
        c.sw(sys.wrapping_add(MPEG_FD4), field);
    }

    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F178), v);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F17C), v);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F180), v);

    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    let ctrl = (c.lw(IPU_CTRL) as u32) & 0xffbf_ffff;
    c.sw(IPU_CTRL, (ctrl | ((v as u32) << 22)) as u64);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    let ctrl = (c.lw(IPU_CTRL) as u32) & 0xffdf_ffff;
    c.sw(IPU_CTRL, (ctrl | ((v as u32) << 21)) as u64);
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    let ctrl = (c.lw(IPU_CTRL) as u32) & 0xffef_ffff;
    c.sw(IPU_CTRL, (ctrl | ((v as u32) << 20)) as u64);

    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F184), v);
    let _ = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    let v = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F188), v);

    let flag = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    if flag == 0 {
        return Ok(0);
    }
    let _ = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    let _ = call2(c, LIBMPEG_GET_BITS, sys_full, 3)?;
    let _ = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    let _ = call2(c, LIBMPEG_GET_BITS, sys_full, 7)?;
    call2(c, LIBMPEG_GET_BITS, sys_full, 8)
}

fn a_libmpeg_picture_coding_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = picture_coding_extension(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_ExtraBitInformation (0x407a10). ---------------------------------------------------

fn extra_bit_information_loop(c: &mut Cpu, sys_full: u64) -> R<()> {
    loop {
        let more = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
        if more == 0 {
            return Ok(());
        }
        if back_edge_unwinds(c, EB_HEAD) {
            return Err(Unwound);
        }
        call2(c, LIBMPEG_FLUSH_BITS, sys_full, 8)?;
    }
}

/// `void libmpeg_ExtraBitInformation(MpegDec* sys)` (0x407a10): while a one-bit flag reads set,
/// flush eight bits and read the next flag. The adapter handles the loop-head resume address
/// `0x0040_7a28` used after an event unwind.
pub fn extra_bit_information(c: &mut Cpu, sys_full: u64) -> R<()> {
    extra_bit_information_loop(c, sys_full)
}

fn a_libmpeg_extra_bit_information(c: &mut Cpu) {
    match c.pc {
        EB_ENTRY => {
            let sys_full = arg64(c, 0);
            let sp0 = c.g[SP][0];
            let frame = (sp0 as u32).wrapping_sub(EB_FRAME);
            c.g[SP][0] = sx(frame);
            c.sd(frame.wrapping_add(EB_SAVED_SYS), sys_full);
            c.sd(frame.wrapping_add(EB_SAVED_RA), c.g[RA][0]);
            let r = extra_bit_information(c, sys_full);
            if r.is_ok() {
                let ra = c.ld(frame.wrapping_add(EB_SAVED_RA));
                c.g[RA][0] = ra;
                c.g[SP][0] = sx((frame as u32).wrapping_add(EB_FRAME));
                c.pc = ra as u32;
            }
        }
        EB_HEAD => {
            let frame = c.g[SP][0] as u32;
            let sys_full = c.ld(frame.wrapping_add(EB_SAVED_SYS));
            let r = (|| -> R<()> {
                call2(c, LIBMPEG_FLUSH_BITS, sys_full, 8)?;
                extra_bit_information_loop(c, sys_full)
            })();
            if r.is_ok() {
                let ra = c.ld(frame.wrapping_add(EB_SAVED_RA));
                c.g[RA][0] = ra;
                c.g[SP][0] = sx((frame as u32).wrapping_add(EB_FRAME));
                c.pc = ra as u32;
            }
        }
        pc => c.jump_out(pc, EB_ENTRY, EB_END),
    }
}

// --- libmpeg_UpdateTemporalRef (0x407a58). -----------------------------------------------------

/// `int libmpeg_UpdateTemporalRef(MpegDec* sys, int temporalRef)` (0x407a58): keeps the picture's
/// absolute temporal reference (`sys+0x1ac`: the reference plus the group base `sys+0x84c`, plus
/// 0x400 after a wrap, the wrap flag in `sys+0x854`) and the running maximum `sys+0x850`, which
/// it returns. The temporal reference and anchor comparison are whole 64-bit signed values.
pub fn update_temporal_ref(c: &mut Cpu, sys: u32, temporal_ref: u64) -> R<u64> {
    let mut ref_wrapped = 0u64;
    let mut anchor = 0u64;
    let base: u64;
    if c.lw(sys.wrapping_add(MPEG_F150)) != 3 {
        if temporal_ref == 0 {
            base = c.lw(sys.wrapping_add(MPEG_F84C));
        } else {
            if (temporal_ref as i64) >= 0 {
                c.sw(sys.wrapping_add(MPEG_F854), 0);
            } else {
                let old = c.lw(sys.wrapping_add(MPEG_F854));
                ref_wrapped = (old < 1) as u64;
                c.sw(sys.wrapping_add(MPEG_F854), 0);
            }
            anchor = temporal_ref;
            base = c.lw(sys.wrapping_add(MPEG_F84C));
        }
    } else {
        base = c.lw(sys.wrapping_add(MPEG_F84C));
    }

    let f1ac = sx((base as u32).wrapping_add(temporal_ref as u32));
    c.sw(sys.wrapping_add(MPEG_F1AC), f1ac);
    if ref_wrapped != 0 && !((anchor as i64) < (temporal_ref as i64)) {
        let bumped = sx((f1ac as u32).wrapping_add(TIMESTAMP_WRAP_INC));
        c.sw(sys.wrapping_add(MPEG_F1AC), bumped);
    }

    let mut current = c.lw(sys.wrapping_add(MPEG_F850));
    let new_ref = c.lw(sys.wrapping_add(MPEG_F1AC));
    if (current as i64) < (new_ref as i64) {
        current = new_ref;
    }
    c.sw(sys.wrapping_add(MPEG_F850), current);
    Ok(current)
}

fn a_libmpeg_update_temporal_ref(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_temporal_ref(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- libmpeg_GroupOfPicturesHeader (0x407ad0). --------------------------------------------------

/// `void libmpeg_GroupOfPicturesHeader(MpegDec* sys)` (0x407ad0): clears the picture count,
/// bumps the group base, reads the group time code and closed/broken-link flags, then tail-calls
/// `ExtensionAndUserData`.
pub fn group_of_pictures_header(c: &mut Cpu, sys_full: u64) -> R<u64> {
    let sys = sys_full as u32;
    c.sw(sys.wrapping_add(MPEG_FE8), 0);
    let base = c.lw(sys.wrapping_add(MPEG_F850));
    c.sw(sys.wrapping_add(MPEG_F854), 1);
    c.sw(
        sys.wrapping_add(MPEG_F84C),
        sx((base as u32).wrapping_add(1)),
    );

    const BITS: [u64; 8] = [1, 5, 6, 1, 6, 6, 1, 1];
    for (k, n) in BITS.into_iter().enumerate() {
        let v = call2(c, LIBMPEG_GET_BITS, sys_full, n)?;
        if k == 6 {
            c.sw(sys.wrapping_add(MPEG_F1A4), v);
        } else if k == 7 {
            c.sw(sys.wrapping_add(MPEG_F1A8), v);
        }
    }
    call1(c, LIBMPEG_EXTENSION_AND_USER_DATA, sys_full)
}

fn a_libmpeg_group_of_pictures_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = group_of_pictures_header(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_QuantMatrixExtension (0x407b70). --------------------------------------------------

/// `void libmpeg_QuantMatrixExtension(MpegDec* sys)` (0x407b70): reads the load-intra and
/// load-non-intra flags and sends each selected matrix command through `IpuWaitBusy` and
/// `IpuCommand`; the third and fourth flags report reserved/second extensions through
/// `libmpeg_Error`.
pub fn quant_matrix_extension(c: &mut Cpu, sys_full: u64) -> R<u64> {
    let sys = sys_full as u32;
    let flag = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F840), flag);
    if flag != 0 {
        call1(c, LIBMPEG_IPU_WAIT_BUSY, sys_full)?;
        call2(c, LIBMPEG_IPU_COMMAND, sys_full, 0x5000_0000)?;
        call1(c, LIBMPEG_IPU_WAIT_BUSY, sys_full)?;
    }

    let flag = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    c.sw(sys.wrapping_add(MPEG_F844), flag);
    if flag != 0 {
        call1(c, LIBMPEG_IPU_WAIT_BUSY, sys_full)?;
        call2(c, LIBMPEG_IPU_COMMAND, sys_full, 0x5800_0000)?;
        call1(c, LIBMPEG_IPU_WAIT_BUSY, sys_full)?;
    }

    let reserved = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    if reserved != 0 {
        call2(c, LIBMPEG_ERROR, sys_full, QUANT_ERR_RESERVED as u64)?;
    }

    let second = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
    if second == 0 {
        return Ok(0);
    }
    call2(c, LIBMPEG_ERROR, sys_full, QUANT_ERR_SECOND as u64)
}

fn a_libmpeg_quant_matrix_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = quant_matrix_extension(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_PictureDisplayExtension (0x407c38). -----------------------------------------------

/// `void libmpeg_PictureDisplayExtension(MpegDec* sys)` (0x407c38): derives the display-offset
/// count (1..=3) from the extension flags, then reads a 16-bit horizontal, one skipped bit, a
/// 16-bit vertical and one skipped bit per offset into `sys+0x18c`/`sys+0x198`.
pub fn picture_display_extension(c: &mut Cpu, sys_full: u64) -> R<u64> {
    let sys = sys_full as u32;
    let mut last: u64;
    let n: i64;
    if c.lw(sys.wrapping_add(MPEG_F13C)) == 0 {
        let f174 = c.lw(sys.wrapping_add(MPEG_F174));
        last = 3;
        if f174 == 3 {
            last = c.lw(sys.wrapping_add(MPEG_F184));
            n = if last != 0 { 3 } else { 2 };
        } else {
            n = 1;
        }
    } else {
        last = c.lw(sys.wrapping_add(MPEG_F184));
        if last == 0 {
            n = 1;
        } else {
            let f178 = c.lw(sys.wrapping_add(MPEG_F178));
            last = 3;
            n = if f178 != 0 { 3 } else { 2 };
        }
    }

    if n <= 0 {
        return Ok(last);
    }

    let mut i: i64 = 0;
    loop {
        let bits = call2(c, LIBMPEG_GET_BITS, sys_full, 16)?;
        let off = (i as u32).wrapping_shl(2);
        let addr = sys.wrapping_add(MPEG_F18C).wrapping_add(off);
        c.sw(addr, bits);
        call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
        i += 1;
        let bits = call2(c, LIBMPEG_GET_BITS, sys_full, 16)?;
        let addr = sys.wrapping_add(MPEG_F198).wrapping_add(off);
        c.sw(addr, bits);
        last = call2(c, LIBMPEG_GET_BITS, sys_full, 1)?;
        if i < n {
            if event_due(c) {
                deliver_event_here(c, PICTURE_DISPLAY_HEAD);
            }
            continue;
        }
        break;
    }
    Ok(last)
}

fn a_libmpeg_picture_display_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = picture_display_extension(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_CopyrightExtension (0x407d30). ----------------------------------------------------

/// `void libmpeg_CopyrightExtension(MpegDec* sys)` (0x407d30): reads the copyright extension's
/// fields (1, 8, 1, 7, 1, 20, 1, 22 and 1 bits) and tail-calls `GetBits(sys, 22)`.
pub fn copyright_extension(c: &mut Cpu, sys_full: u64) -> R<u64> {
    const BITS: [u64; 10] = [1, 8, 1, 7, 1, 0x14, 1, 0x16, 1, 0x16];
    let mut last = 0u64;
    for n in BITS {
        last = call2(c, LIBMPEG_GET_BITS, sys_full, n)?;
    }
    Ok(last)
}

fn a_libmpeg_copyright_extension(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = copyright_extension(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_CheckOutputBuffer (0x4081d8). -----------------------------------------------------

/// `int libmpeg_CheckOutputBuffer(MpegDec* dec, int* picSize)` (0x4081d8): whether the picture
/// fits the decoder's output buffer; when it does not, formats the required size into the old
/// 256-byte stack buffer and reports it through `libmpeg_Error`. Returns the fits flag.
pub fn check_output_buffer(c: &mut Cpu, dec_full: u64, pic_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    let pic = pic_full as u32;
    let e0 = c.lw(dec.wrapping_add(MPEG_FE0));
    let fits = if e0 == 0 {
        let v1 = c.lw(pic.wrapping_add(PIC_F0C));
        let a0 = c.lw(pic.wrapping_add(PIC_F10));
        let v0 = c.lw(dec.wrapping_add(MPEG_FE4));
        let prod = ((v1 as u32) as i32).wrapping_mul((a0 as u32) as i32) as i64;
        let cmp = ((v0 as i64) < prod) as u64;
        cmp ^ 1
    } else {
        let width = c.lw(dec.wrapping_add(MPEG_FDC));
        let pw = c.lw(pic.wrapping_add(PIC_F04));
        if (width as i64) < (pw as i64) {
            0
        } else {
            let ph = c.lw(pic.wrapping_add(PIC_F08));
            let cmp = ((e0 as i64) < (ph as i64)) as u64;
            cmp ^ 1
        }
    };

    if fits != 0 {
        return Ok(fits);
    }
    with_frame(c, 0x130, |c, frame| {
        let a3 = c.lw(pic.wrapping_add(PIC_F08));
        let a2 = c.lw(pic.wrapping_add(PIC_F04));
        call_full(
            c,
            SPRINTF,
            [sx(frame), CHECK_OUTPUT_FMT as u64, a2, a3, 0, 0, 0, 0],
        )?;
        call_full(c, LIBMPEG_ERROR, [dec_full, sx(frame), 0, 0, 0, 0, 0, 0])?;
        Ok(fits)
    })
}

fn a_libmpeg_check_output_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = check_output_buffer(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- libmpeg_CopyOutputRaw (0x408278). ---------------------------------------------------------

/// `void libmpeg_CopyOutputRaw(MpegDec* dec, Picture* pic)` (0x408278): copies the raw decoded
/// picture through the scratchpad with DMA channels 9 (`TO_SPR`) and 8 (`FROM_SPR`), for one or
/// two fields and each macroblock row, masking the interrupts around each kick. Leaves the last
/// `dec[0xe4]` word in `v0` as the generated epilogue does.
pub fn copy_output_raw(c: &mut Cpu, dec_full: u64, pic_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    let pic = pic_full as u32;
    let mut src = (c.lw(pic.wrapping_add(PIC_WORD0)) as u32) & COPY_MASK;
    let mut dst = (c.lw(dec.wrapping_add(MPEG_FD8)) as u32) & COPY_MASK;
    let f174 = c.lw(dec.wrapping_add(MPEG_F174));
    let e0 = c.lw(dec.wrapping_add(MPEG_FE0));

    let size: i32;
    let stride: i32;
    let qwc: i32;
    let n: u32;
    if f174 == 3 || e0 == 0 {
        let pic4 = (c.lw(pic.wrapping_add(PIC_F10)) as u32) as i32;
        size = pic4.wrapping_mul(PIC_SIZE_ROW);
        qwc = size >> PIC_ROW_SHIFT;
        if e0 == 0 {
            stride = size;
        } else {
            stride = ((e0 as u32) as i32 >> PIC_ROW_SHIFT).wrapping_mul(PIC_SIZE_ROW);
        }
        n = 1;
    } else {
        let e0i = (e0 as u32) as i32;
        let pic4 = (c.lw(pic.wrapping_add(PIC_F10)) as u32) as i32;
        stride = (e0i >> PIC_ROW_SHIFT).wrapping_mul(PIC_SIZE_FIELD);
        size = (pic4 >> 1).wrapping_mul(PIC_SIZE_ROW);
        n = 2;
        qwc = size >> PIC_ROW_SHIFT;
    }

    let mut rows_a2 = c.lw(pic.wrapping_add(PIC_F0C));
    let mut last_v0 = 0u64;
    if n == 0 {
        return Ok(last_v0);
    }

    let mut field: u64 = 0;
    loop {
        let mut dst_row = dst;
        let mut i: u64 = 0;
        if (rows_a2 as i64) > 0 {
            loop {
                let intr = call_full(c, DINTR, [0; 8])?;
                c.sw(CH9_SADR, 0);
                c.sw(CH9_MADR, src as u64);
                c.sw(CH9_QWC, (qwc as u32) as u64);
                c.sw(CH9_CHCR, IPU_DMA_START_CMD as u64);
                if intr != 0 {
                    call_full(c, EINTR, [0; 8])?;
                }
                let next_src = src.wrapping_add(size as u32);
                i = sx((i as u32).wrapping_add(1));
                let next_dst_row = dst_row.wrapping_add(stride as u32);
                if !wait_dma_idle(
                    c,
                    CH9_CHCR,
                    COPY_WAIT_TO_HEAD,
                    "libmpeg_CopyOutputRaw: channel 9 never idles",
                ) {
                    return Err(Unwound);
                }

                let intr = call_full(c, DINTR, [0; 8])?;
                c.sw(CH8_SADR, 0);
                c.sw(CH8_MADR, dst_row as u64);
                c.sw(CH8_QWC, (qwc as u32) as u64);
                c.sw(CH8_CHCR, IPU_DMA_CHCR_START as u64);
                if intr != 0 {
                    call_full(c, EINTR, [0; 8])?;
                }
                rows_a2 = c.lw(pic.wrapping_add(PIC_F0C));
                if !wait_dma_idle(
                    c,
                    CH8_CHCR,
                    COPY_WAIT_FROM_HEAD,
                    "libmpeg_CopyOutputRaw: channel 8 never idles",
                ) {
                    return Err(Unwound);
                }
                if !wait_dma_qwc_zero(
                    c,
                    CH8_QWC,
                    COPY_WAIT_QWC_HEAD,
                    "libmpeg_CopyOutputRaw: channel 8 queue never drains",
                ) {
                    return Err(Unwound);
                }

                dst_row = next_dst_row;
                let more = (i as i64) < (rows_a2 as i64);
                src = next_src;
                if more {
                    if event_due(c) {
                        deliver_event_here(c, COPY_ROW_HEAD);
                    }
                    continue;
                }
                break;
            }
        }

        field += 1;
        let e4 = c.lw(dec.wrapping_add(MPEG_FE4));
        last_v0 = e4;
        let row_inc = ((e4 as u32) as i32).wrapping_mul(COPY_FIELDS_STRIDE) as u32;
        dst = dst.wrapping_add(row_inc);
        if (field as i64) < (n as i64) {
            if event_due(c) {
                deliver_event_here(c, COPY_FIELD_HEAD);
            }
            continue;
        }
        break;
    }
    Ok(last_v0)
}

fn a_libmpeg_copy_output_raw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = copy_output_raw(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- libmpeg_ComputePts (0x408530). ------------------------------------------------------------

/// `long libmpeg_ComputePts(MpegDec* dec, PicRecord* pic, long* ptsOut, long* dtsOut, long*
/// flagsOut)` (0x408530): computes the PTS (from the picture, extrapolated from `dec[0x80]` and
/// the frame-rate fields, or overridden by the pending hand-off), stores `pic[0x20]` to
/// `dtsOut`, composes the 64-bit flag word from the picture fields and returns it.
pub fn compute_pts(
    c: &mut Cpu,
    dec: u32,
    pic: u32,
    pts_out: u32,
    dts_out: u32,
    flags_out: u32,
) -> R<u64> {
    if c.lw(dec.wrapping_add(MPEG_F70)) == 0 {
        let pts = c.ld(pic.wrapping_add(PIC_F18));
        c.sd(pts_out, pts);
    } else {
        let pts = c.ld(pic.wrapping_add(PIC_F18));
        if (pts as i64) >= 0 {
            c.sd(pts_out, pts);
        } else {
            let last_pts = c.lw(dec.wrapping_add(MPEG_F80));
            if (last_pts as i64) < 0 {
                c.sd(pts_out, pts);
            } else {
                let x = sign_extend_low32(c.ld(dec.wrapping_add(MPEG_F88)));
                let f78 = c.ld(dec.wrapping_add(MPEG_F78));
                let both_odd = call_full(c, LIBMPEG_MULDI3, [x & 1, f78 & 1, 0, 0, 0, 0, 0, 0])?;
                let round_count = c.lw(dec.wrapping_add(MPEG_F90));
                let y_raw = call_full(
                    c,
                    LIBMPEG_MULDI3,
                    [both_odd, round_count & 1, 0, 0, 0, 0, 0, 0],
                )?;
                let y = sign_extend_low32(y_raw);
                let f78b = c.ld(dec.wrapping_add(MPEG_F78));
                let prod = call_full(c, LIBMPEG_MULDI3, [f78b, x, 0, 0, 0, 0, 0, 0])?;
                let shifted = prod.wrapping_shl(31);
                let half = ((shifted as i64) >> 32) as u64;
                let sum = sx((half as u32).wrapping_add(y as u32));
                let sum2 = sx((last_pts as u32).wrapping_add(sum as u32));
                c.sd(pts_out, sum2);
                let f78c = c.ld(dec.wrapping_add(MPEG_F78));
                let bump = call_full(c, LIBMPEG_MULDI3, [x & 1, f78c & 1, 0, 0, 0, 0, 0, 0])?;
                let next_round = sx((round_count as u32).wrapping_add(1));
                if bump != 0 {
                    c.sw(dec.wrapping_add(MPEG_F90), next_round);
                }
            }
        }
    }

    let flags: u64;
    if c.lw(dec.wrapping_add(MPEG_FF8)) != 2 {
        flags = c.lw(pic.wrapping_add(PIC_F40));
    } else {
        let handed = c.ld(dec.wrapping_add(MPEG_FF0));
        if (handed as i64) < 0 {
            flags = c.lw(pic.wrapping_add(PIC_F40));
        } else {
            c.sd(pts_out, handed);
            c.sw(dec.wrapping_add(MPEG_FF8), 0);
            c.sd(dec.wrapping_add(MPEG_FF0), u64::MAX);
            flags = c.lw(pic.wrapping_add(PIC_F40));
        }
    }

    let f3c = c.lw(pic.wrapping_add(PIC_F3C));
    let f34 = c.lw(pic.wrapping_add(PIC_F34));
    let f30 = c.lw(pic.wrapping_add(PIC_F30));
    let f2c = c.lw(pic.wrapping_add(PIC_F2C));
    let f38 = c.lw(pic.wrapping_add(PIC_F38));
    let dts = c.ld(pic.wrapping_add(PIC_F20));
    let flags_word = (flags.wrapping_shl(5) | f3c.wrapping_shl(6))
        | (f34.wrapping_shl(8) | f2c)
        | (f30.wrapping_shl(3) | f38.wrapping_shl(7));
    c.sd(dts_out, dts);
    c.sd(flags_out, flags_word);
    Ok(flags_word)
}

fn a_libmpeg_compute_pts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = compute_pts(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_u64(c, ra, r);
}

// --- libmpeg_IpuFromDmaStart (0x408af8). -------------------------------------------------------

/// `void libmpeg_IpuFromDmaStart(u32 dst, int byteCount)` (0x408af8): starts the IPU-to-RAM DMA
/// (channel 3) with interrupts masked, then restores them (tail `EIntr` when they were on).
pub fn ipu_from_dma_start(c: &mut Cpu, dst: u32, byte_count: u32) -> R<u64> {
    let intr = call_full(c, DINTR, [0; 8])?;
    let madr = (dst & COPY_MASK) | 0x8000_0000;
    c.sw(IPU_DMA_MADR, madr as u64);
    let qwc = ((byte_count as i32) >> PIC_ROW_SHIFT) as u32;
    c.sw(IPU_DMA_QWC, qwc as u64);
    c.sw(IPU_DMA_CHCR, IPU_DMA_CHCR_START as u64);
    if intr == 0 {
        Ok(intr)
    } else {
        call_full(c, EINTR, [0; 8])
    }
}

fn a_libmpeg_ipu_from_dma_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ipu_from_dma_start(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_7820,
        a_libmpeg_picture_coding_extension,
        "libmpeg_PictureCodingExtension",
    ),
    (
        0x0040_7a10,
        a_libmpeg_extra_bit_information,
        "libmpeg_ExtraBitInformation",
    ),
    (
        0x0040_7a58,
        a_libmpeg_update_temporal_ref,
        "libmpeg_UpdateTemporalRef",
    ),
    (
        0x0040_7ad0,
        a_libmpeg_group_of_pictures_header,
        "libmpeg_GroupOfPicturesHeader",
    ),
    (
        0x0040_7b70,
        a_libmpeg_quant_matrix_extension,
        "libmpeg_QuantMatrixExtension",
    ),
    (
        0x0040_7c38,
        a_libmpeg_picture_display_extension,
        "libmpeg_PictureDisplayExtension",
    ),
    (
        0x0040_7d30,
        a_libmpeg_copyright_extension,
        "libmpeg_CopyrightExtension",
    ),
    (
        0x0040_81d8,
        a_libmpeg_check_output_buffer,
        "libmpeg_CheckOutputBuffer",
    ),
    (
        0x0040_8278,
        a_libmpeg_copy_output_raw,
        "libmpeg_CopyOutputRaw",
    ),
    (0x0040_8530, a_libmpeg_compute_pts, "libmpeg_ComputePts"),
    (
        0x0040_8af8,
        a_libmpeg_ipu_from_dma_start,
        "libmpeg_IpuFromDmaStart",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_9`).
    const GATE: u32 = DATA + 0x4620;
    const MAGIC: u32 = 0x5e31_0020;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const CFG: u32 = FIXTURE + 0x10;
    const CFG_INTR: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 4;
    const CALL_COUNT: u32 = FIXTURE + 0x20;
    const FAKE_SEQ: u32 = FIXTURE + 0x24;
    const SCRIPT: u32 = FIXTURE + 0x100;
    const DEC: u32 = FIXTURE + 0x1000;
    const PIC: u32 = FIXTURE + 0x3000;
    const OUT: u32 = FIXTURE + 0x4000;
    const SRC: u32 = FIXTURE + 0x10000;
    const DST: u32 = FIXTURE + 0x20000;

    const E_PICTURE_CODING: u32 = 0x0040_7820;
    const E_EXTRA_BIT: u32 = 0x0040_7a10;
    const E_UPDATE_TEMPORAL: u32 = 0x0040_7a58;
    const E_GROUP_HEADER: u32 = 0x0040_7ad0;
    const E_QUANT_MATRIX: u32 = 0x0040_7b70;
    const E_PICTURE_DISPLAY: u32 = 0x0040_7c38;
    const E_COPYRIGHT: u32 = 0x0040_7d30;
    const E_CHECK_OUTPUT: u32 = 0x0040_81d8;
    const E_COPY_OUTPUT: u32 = 0x0040_8278;
    const E_COMPUTE_PTS: u32 = 0x0040_8530;
    const E_IPU_DMA_START: u32 = 0x0040_8af8;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG_INTR, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(FAKE_SEQ, 0);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_void_fake {
        ($name:ident, $target:expr, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                let seq = c.bus.read32(FAKE_SEQ);
                c.bus.write32(FAKE_SEQ, seq + 1);
                fakes::fake_call(c, $target);
                if c.bus.read32(CFG_UNWIND) == seq + 1 {
                    c.pc = 0xdead_0000;
                }
            }
        };
    }

    gated_void_fake!(fake_flush_bits, 0x0040_71f8, f_004071f8__generated);
    gated_void_fake!(fake_ipu_wait_busy, 0x0040_6e20, f_00406e20__generated);
    gated_void_fake!(fake_ipu_command, 0x0040_6df0, f_00406df0__generated);
    gated_void_fake!(fake_error, 0x0040_34a8, f_004034a8__generated);
    gated_void_fake!(
        fake_extension_and_user_data,
        0x0040_76f8,
        f_004076f8__generated
    );
    gated_void_fake!(fake_sprintf, 0x0041_7828, f_00417828__generated);
    gated_void_fake!(fake_eintr, 0x0042_c0c0, f_0042c0c0__generated);

    fn fake_get_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_bits),
                ssx3_ee::s15::f_004072e8__generated,
            );
        }
        let seq = c.bus.read32(FAKE_SEQ);
        c.bus.write32(FAKE_SEQ, seq + 1);
        let idx = c.bus.read32(CALL_COUNT);
        c.bus.write32(CALL_COUNT, idx + 1);
        let raw = if idx < 64 {
            c.bus.read32(SCRIPT + 4 * idx)
        } else {
            0
        };
        let nbits = c.g[A1][0] as u32;
        let mask = if nbits >= 32 {
            u32::MAX
        } else if nbits == 0 {
            0
        } else {
            (1u32 << nbits) - 1
        };
        let val = raw & mask;
        fakes::fake_call(c, LIBMPEG_GET_BITS);
        c.g[V0][0] = sx(val);
        if c.bus.read32(CFG_UNWIND) == seq + 1 {
            c.pc = 0xdead_0000;
        }
    }

    fn fake_dintr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dintr),
                ssx3_ee::s15::f_0042c078__generated,
            );
        }
        let seq = c.bus.read32(FAKE_SEQ);
        c.bus.write32(FAKE_SEQ, seq + 1);
        let state = (c.bus.read32(CFG_INTR) != 0) as u64;
        fakes::fake_call(c, DINTR);
        c.g[V0][0] = state;
        if c.bus.read32(CFG_UNWIND) == seq + 1 {
            c.pc = 0xdead_0000;
        }
    }

    fn fake_muldi3(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_muldi3),
                ssx3_ee::s15::f_004114d0__generated,
            );
        }
        let seq = c.bus.read32(FAKE_SEQ);
        c.bus.write32(FAKE_SEQ, seq + 1);
        let product = (c.g[A0][0] as i64).wrapping_mul(c.g[A1][0] as i64) as u64;
        fakes::fake_call(c, LIBMPEG_MULDI3);
        c.g[V0][0] = product;
        if c.bus.read32(CFG_UNWIND) == seq + 1 {
            c.pc = 0xdead_0000;
        }
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004072E8),
            fake_get_bits,
            prev_cell(fake_get_bits),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004071F8),
            fake_flush_bits,
            prev_cell(fake_flush_bits),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406E20),
            fake_ipu_wait_busy,
            prev_cell(fake_ipu_wait_busy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406DF0),
            fake_ipu_command,
            prev_cell(fake_ipu_command),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
            fake_error,
            prev_cell(fake_error),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004076F8),
            fake_extension_and_user_data,
            prev_cell(fake_extension_and_user_data),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
            fake_sprintf,
            prev_cell(fake_sprintf),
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
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004114D0),
            fake_muldi3,
            prev_cell(fake_muldi3),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn random_script(c: &mut Cpu, r: &mut Rng) {
        for k in 0..64u32 {
            c.bus.write32(SCRIPT + 4 * k, r.next_u32());
        }
    }

    fn unwind_for(seed: u32, calls: u32) -> u32 {
        if seed % 7 == 0 {
            1 + (seed / 7) % calls
        } else {
            0
        }
    }

    // --- libmpeg_PictureCodingExtension. ------------------------------------------------------
    // Branches: the extension flag clear (early return with v0 = 0) and set (the final four
    // GetBits calls and the 8-bit tail GetBits), sys+0xd4 zero (seeded) and nonzero, and a fake
    // unwind on every call site (1..21). All field stores are compared through the fixture RAM;
    // GetBits values come from the seeded script. The IPU control register write is hardware
    // state (not part of the RAM comparison) and is reproduced at the same points.

    pair!(
        old_picture_coding_extension,
        new_picture_coding_extension,
        ssx3_ee::s15::f_00407820__generated,
        a_libmpeg_picture_coding_extension
    );

    #[test]
    fn picture_coding_extension_boundary() {
        fakes::boundary(
            old_picture_coding_extension,
            new_picture_coding_extension,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, E_PICTURE_CODING);
                arm(c);
                random_script(c, &mut r);
                put32(
                    c,
                    SCRIPT + 4 * 15,
                    if seed % 7 == 0 || seed % 2 == 1 {
                        1 | r.next_u32()
                    } else {
                        0
                    },
                );
                put32(c, CALL_COUNT, 0);
                put32(c, CFG_UNWIND, unwind_for(seed, 21));
                fill(c, &mut r, DEC, 0x1000 / 4);
                put32(
                    c,
                    DEC + MPEG_FD4,
                    if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_ExtraBitInformation. ---------------------------------------------------------
    // Branches: GetBits flag clear immediately (no FlushBits), one, two and three flushes then
    // clear; a fake unwind on the GetBits/FlushBits call sites (up to 7).

    pair!(
        old_extra_bit_information,
        new_extra_bit_information,
        ssx3_ee::s15::f_00407a10__generated,
        a_libmpeg_extra_bit_information
    );

    #[test]
    fn extra_bit_information_boundary() {
        fakes::boundary(
            old_extra_bit_information,
            new_extra_bit_information,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, E_EXTRA_BIT);
                arm(c);
                random_script(c, &mut r);
                match seed % 4 {
                    0 => put32(c, SCRIPT, 0),
                    1 => {
                        put32(c, SCRIPT, 1);
                        put32(c, SCRIPT + 4, 0);
                    }
                    2 => {
                        put32(c, SCRIPT, 1);
                        put32(c, SCRIPT + 4, 1);
                        put32(c, SCRIPT + 8, 0);
                    }
                    _ => {
                        put32(c, SCRIPT, 1);
                        put32(c, SCRIPT + 4, 1);
                        put32(c, SCRIPT + 8, 1);
                        put32(c, SCRIPT + 12, 0);
                    }
                }
                put32(c, CALL_COUNT, 0);
                put32(c, CFG_UNWIND, unwind_for(seed, 7));
                fill(c, &mut r, DEC, 0x1000 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_UpdateTemporalRef. -----------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map and no skipped ranges). Branches: picture
    // coding type 3 vs not; temporal reference zero (and a non-canonical high-word nonzero),
    // positive and negative; wrap flag zero and nonzero; the running-maximum update both ways;
    // whole 64-bit temporal-reference and anchor comparisons. The unreachable true arm of the
    // anchor comparison (anchor == temporal_ref after the n < 0 branch) is covered only by the
    // false path.

    pair!(
        old_update_temporal_ref,
        new_update_temporal_ref,
        ssx3_ee::s15::f_00407a58__generated,
        a_libmpeg_update_temporal_ref
    );

    #[test]
    fn update_temporal_ref_boundary() {
        fakes::boundary_mapped(
            old_update_temporal_ref,
            new_update_temporal_ref,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, E_UPDATE_TEMPORAL);
                fill(c, &mut r, DEC, 0x1000 / 4);
                put32(c, DEC + MPEG_F150, [3u32, 0, 1, 2, 4][(seed % 5) as usize]);
                put32(
                    c,
                    DEC + MPEG_F854,
                    match seed % 6 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0000,
                        3 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                put32(c, DEC + MPEG_F84C, r.next_u32() % 5000);
                put32(c, DEC + MPEG_F1AC, r.next_u32());
                put32(
                    c,
                    DEC + MPEG_F850,
                    match seed % 4 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        2 => r.next_u32() % 5000,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = match seed % 8 {
                    0 => 0,
                    1 => 1u64 << 32,
                    2 => 0xffff_ffff_8000_0000,
                    3 => ((r.next_u32() as u64) << 32) | 0x8000_0000,
                    4 => (r.next_u32() % 5000) as u64,
                    5 => 0xdead_beef_0000_0000 | (r.next_u32() as u64),
                    6 => sx(0x8000_0000 | (r.next_u32() & 0x7fff_ffff)),
                    _ => sx(r.next_u32()),
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_GroupOfPicturesHeader. -------------------------------------------------------
    // Branches: the eight GetBits calls and the tail ExtensionAndUserData call; fake unwind on
    // each call site (1..9). No conditional branches in the body itself.

    pair!(
        old_group_of_pictures_header,
        new_group_of_pictures_header,
        ssx3_ee::s15::f_00407ad0__generated,
        a_libmpeg_group_of_pictures_header
    );

    #[test]
    fn group_of_pictures_header_boundary() {
        fakes::boundary(
            old_group_of_pictures_header,
            new_group_of_pictures_header,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, E_GROUP_HEADER);
                arm(c);
                random_script(c, &mut r);
                put32(c, CALL_COUNT, 0);
                put32(c, CFG_UNWIND, unwind_for(seed, 9));
                fill(c, &mut r, DEC, 0x1000 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_QuantMatrixExtension. --------------------------------------------------------
    // Branches: all sixteen combinations of the four one-bit flags: each of the two matrix flags
    // zero (skips its wait/command/wait) and set (takes all three calls); the reserved flag zero
    // and set (Error with 0x498010); the fourth flag zero (early return with v0 = 0) and set
    // (tail Error with 0x498038); fake unwind on call sites 1..12.

    pair!(
        old_quant_matrix_extension,
        new_quant_matrix_extension,
        ssx3_ee::s15::f_00407b70__generated,
        a_libmpeg_quant_matrix_extension
    );

    #[test]
    fn quant_matrix_extension_boundary() {
        fakes::boundary(
            old_quant_matrix_extension,
            new_quant_matrix_extension,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, E_QUANT_MATRIX);
                arm(c);
                random_script(c, &mut r);
                let unwind = unwind_for(seed, 12);
                let flags = if unwind != 0 { 15 } else { seed % 16 };
                for k in 0..4u32 {
                    put32(c, SCRIPT + 4 * k, (flags >> k) & 1);
                }
                put32(c, CALL_COUNT, 0);
                put32(c, CFG_UNWIND, unwind);
                fill(c, &mut r, DEC, 0x1000 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_PictureDisplayExtension. -----------------------------------------------------
    // Branches: all six display-offset-count selections (f13c zero with f174 != 3; f13c zero,
    // f174 == 3 and f184 zero/nonzero; f13c nonzero with f184 zero; f13c nonzero, f184 nonzero
    // and f178 zero/nonzero), giving n = 1, 2 and 3, and fake unwind on the loop call sites
    // (1..12). Store offsets f18c/f198 are compared through dec RAM.

    pair!(
        old_picture_display_extension,
        new_picture_display_extension,
        ssx3_ee::s15::f_00407c38__generated,
        a_libmpeg_picture_display_extension
    );

    #[test]
    fn picture_display_extension_boundary() {
        fakes::boundary(
            old_picture_display_extension,
            new_picture_display_extension,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, E_PICTURE_DISPLAY);
                arm(c);
                random_script(c, &mut r);
                put32(c, CALL_COUNT, 0);
                put32(c, CFG_UNWIND, unwind_for(seed, 12));
                fill(c, &mut r, DEC, 0x1000 / 4);
                let nz = |r: &mut Rng| 1 + r.next_u32() % 0x7fff_ffff;
                let sel = if seed < 36 { seed % 6 } else { 5 };
                match sel {
                    0 => {
                        put32(c, DEC + MPEG_F13C, 0);
                        put32(c, DEC + MPEG_F174, nz(&mut r));
                        put32(c, DEC + MPEG_F184, r.next_u32());
                    }
                    1 => {
                        put32(c, DEC + MPEG_F13C, 0);
                        put32(c, DEC + MPEG_F174, 3);
                        put32(c, DEC + MPEG_F184, 0);
                    }
                    2 => {
                        put32(c, DEC + MPEG_F13C, 0);
                        put32(c, DEC + MPEG_F174, 3);
                        put32(c, DEC + MPEG_F184, nz(&mut r));
                    }
                    3 => {
                        put32(c, DEC + MPEG_F13C, nz(&mut r));
                        put32(c, DEC + MPEG_F184, 0);
                    }
                    4 => {
                        put32(c, DEC + MPEG_F13C, nz(&mut r));
                        put32(c, DEC + MPEG_F184, nz(&mut r));
                        put32(c, DEC + MPEG_F178, 0);
                    }
                    _ => {
                        put32(c, DEC + MPEG_F13C, nz(&mut r));
                        put32(c, DEC + MPEG_F184, nz(&mut r));
                        put32(c, DEC + MPEG_F178, nz(&mut r));
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_CopyrightExtension. ----------------------------------------------------------
    // Branches: the ten GetBits calls and the tail 22-bit GetBits; fake unwind on call sites
    // (1..10). No conditional branches in the body itself.

    pair!(
        old_copyright_extension,
        new_copyright_extension,
        ssx3_ee::s15::f_00407d30__generated,
        a_libmpeg_copyright_extension
    );

    #[test]
    fn copyright_extension_boundary() {
        fakes::boundary(
            old_copyright_extension,
            new_copyright_extension,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, E_COPYRIGHT);
                arm(c);
                random_script(c, &mut r);
                put32(c, CALL_COUNT, 0);
                put32(c, CFG_UNWIND, unwind_for(seed, 10));
                fill(c, &mut r, DEC, 0x1000 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_CheckOutputBuffer. -----------------------------------------------------------
    // Branches: rows case (dec+e0 nonzero) with the width check failing, and passing with the
    // row check failing/passing; flat case (dec+e0 == 0) with the product fitting (including a
    // wrapping 32-bit product) and not fitting; fits == 0 taking sprintf + Error, fits != 0 no
    // calls; fake unwind on sprintf and Error.

    pair!(
        old_check_output_buffer,
        new_check_output_buffer,
        ssx3_ee::s15::f_004081d8__generated,
        a_libmpeg_check_output_buffer
    );

    #[test]
    fn check_output_buffer_boundary() {
        fakes::boundary(
            old_check_output_buffer,
            new_check_output_buffer,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, E_CHECK_OUTPUT);
                arm(c);
                let unwind = unwind_for(seed, 2);
                put32(c, CFG_UNWIND, unwind);
                fill(c, &mut r, DEC, 0x1000 / 4);
                fill(c, &mut r, PIC, 0x400 / 4);
                if unwind != 0 {
                    // Both unwind fixtures fail the width check so sprintf and Error both run.
                    put32(c, DEC + MPEG_FE0, 16);
                    put32(c, DEC + MPEG_FDC, 99);
                    put32(c, PIC + PIC_F04, 100);
                    put32(c, PIC + PIC_F08, 16);
                } else {
                    match seed % 8 {
                        0 => {
                            put32(c, DEC + MPEG_FE0, 0);
                            put32(c, DEC + MPEG_FE4, 100);
                            put32(c, PIC + PIC_F0C, 10);
                            put32(c, PIC + PIC_F10, 10);
                        }
                        1 => {
                            put32(c, DEC + MPEG_FE0, 0);
                            put32(c, DEC + MPEG_FE4, 99);
                            put32(c, PIC + PIC_F0C, 10);
                            put32(c, PIC + PIC_F10, 10);
                        }
                        2 => {
                            put32(c, DEC + MPEG_FE0, 0);
                            put32(c, DEC + MPEG_FE4, 0);
                            put32(c, PIC + PIC_F0C, 0x4000_0000);
                            put32(c, PIC + PIC_F10, 4);
                        }
                        3 => {
                            put32(c, DEC + MPEG_FE0, 16);
                            put32(c, DEC + MPEG_FDC, 100);
                            put32(c, PIC + PIC_F04, 100);
                            put32(c, PIC + PIC_F08, 16);
                        }
                        4 => {
                            put32(c, DEC + MPEG_FE0, 16);
                            put32(c, DEC + MPEG_FDC, 99);
                            put32(c, PIC + PIC_F04, 100);
                            put32(c, PIC + PIC_F08, 16);
                        }
                        5 => {
                            put32(c, DEC + MPEG_FE0, 16);
                            put32(c, DEC + MPEG_FDC, 100);
                            put32(c, PIC + PIC_F04, 100);
                            put32(c, PIC + PIC_F08, 17);
                        }
                        _ => {
                            // Mixed signed values, rows on half, flat on half.
                            if seed % 4 == 0 {
                                put32(c, DEC + MPEG_FE0, 0);
                                put32(c, DEC + MPEG_FE4, r.next_u32() % 0x2000);
                                put32(c, PIC + PIC_F0C, (r.next_u32() % 0x80) | 0x8000_0000);
                                put32(c, PIC + PIC_F10, r.next_u32() % 0x80);
                            } else {
                                put32(c, DEC + MPEG_FE0, r.next_u32() % 64);
                                put32(c, DEC + MPEG_FDC, (r.next_u32() % 0x100) | 0x8000_0000);
                                put32(c, PIC + PIC_F04, r.next_u32() % 0x100);
                                put32(c, PIC + PIC_F08, r.next_u32() % 64);
                            }
                        }
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | PIC as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- libmpeg_CopyOutputRaw. --------------------------------------------------------------
    // Branches: one-field vs two-field setup (f174 == 3, dec+e0 == 0, dec+e0 != 0); stride zero
    // and nonzero; zero/negative rows skipping the row loop and one/two-row loops; both interrupt
    // states at each DIntr; fake unwind on DIntr/EIntr call sites. The DMA copies are bounded to
    // small picture sizes and fixture buffers; the return value is the last dec+e4 load.

    pair!(
        old_copy_output_raw,
        new_copy_output_raw,
        ssx3_ee::s15::f_00408278__generated,
        a_libmpeg_copy_output_raw
    );

    #[test]
    fn copy_output_raw_boundary() {
        fakes::boundary(old_copy_output_raw, new_copy_output_raw, 128, &|c, seed| {
            let mut r = prepare(c, seed, E_COPY_OUTPUT);
            arm(c);
            fill(c, &mut r, SRC, 0x1000 / 4);
            fill(c, &mut r, DST, 0x1000 / 4);
            fill(c, &mut r, DEC, 0x1000 / 4);
            fill(c, &mut r, PIC, 0x400 / 4);
            put32(c, CFG_INTR, ((seed / 7) % 2) as u32);
            let unwind = unwind_for(seed, 16);
            put32(c, CFG_UNWIND, unwind);
            let src_word = (SRC & 0x0fff_ffff) | 0x8000_0000;
            let dst_word = (DST & 0x0fff_ffff) | 0x1000_0000;
            put32(c, PIC + PIC_WORD0, src_word);
            put32(c, DEC + MPEG_FD8, dst_word);
            if unwind != 0 {
                // The unwind fixtures use the two-field, two-row, interrupts-on shape so
                // every DIntr/EIntr call site (1..16) is reached.
                put32(c, CFG_INTR, 1);
                put32(c, DEC + MPEG_F174, 0);
                put32(c, DEC + MPEG_FE0, 0x10);
                put32(c, DEC + MPEG_FE4, 0);
                put32(c, PIC + PIC_F10, 1);
                put32(c, PIC + PIC_F0C, 2);
            } else {
                put32(
                    c,
                    DEC + MPEG_F174,
                    match seed % 4 {
                        0 => 3,
                        _ => (seed % 3) as u32,
                    },
                );
                let e0 = match (seed / 4) % 6 {
                    0 => 0,
                    1 => 0x10,
                    2 => 0x20,
                    3 => 0x30,
                    4 => 0xffff_fff0,
                    _ => 0xffff_ffe0,
                };
                put32(c, DEC + MPEG_FE0, e0);
                put32(c, DEC + MPEG_FE4, (seed % 3) as u32);
                put32(c, PIC + PIC_F10, ((seed / 24) % 3) as u32);
                put32(
                    c,
                    PIC + PIC_F0C,
                    match (seed / 3) % 4 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        2 => 1,
                        _ => 2,
                    },
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | PIC as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- libmpeg_ComputePts. -----------------------------------------------------------------
    // Branches: dec+0x70 zero (copy picture PTS) vs nonzero with picture PTS >= 0, negative and
    // last PTS negative (copy) or nonnegative (extrapolate); both-odd/odd-round combinations for
    // the bump; pending hand-off f8 != 2, f8 == 2 with f0 negative or nonnegative; dts/flags
    // stores; aliased output pointers (ptsOut into dec+f0 or dec+80, dtsOut into pic, flagsOut
    // high bits); fake unwind on each of the four muldi3 calls.

    pair!(
        old_compute_pts,
        new_compute_pts,
        ssx3_ee::s15::f_00408530__generated,
        a_libmpeg_compute_pts
    );

    #[test]
    fn compute_pts_boundary() {
        fakes::boundary(old_compute_pts, new_compute_pts, 192, &|c, seed| {
            let mut r = prepare(c, seed, E_COMPUTE_PTS);
            arm(c);
            put32(c, CFG_UNWIND, unwind_for(seed, 4));
            fill(c, &mut r, DEC, 0x1000 / 4);
            fill(c, &mut r, PIC, 0x400 / 4);
            put32(c, DEC + MPEG_F70, if seed % 5 == 0 { 0 } else { 1 });
            let pts = if seed % 3 == 0 {
                0x8000_0000_0000_0000u64 | (r.next_u32() as u64) << 16
            } else {
                ((r.next_u32() as u64) << 32) & 0x7fff_ffff_ffff_ffff
            };
            put64(c, PIC + PIC_F18, pts);
            put32(
                c,
                DEC + MPEG_F80,
                if seed % 8 == 0 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32() & 0x7fff_ffff
                },
            );
            put64(
                c,
                DEC + MPEG_F88,
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            );
            let f78 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            put64(c, DEC + MPEG_F78, f78);
            put32(c, DEC + MPEG_F90, r.next_u32());
            let f0 = match seed % 5 {
                0 => 0,
                1 => u64::MAX,
                2 => 0x0000_0000_8000_0000,
                3 => 0x8000_0000_0000_0000,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            put64(c, DEC + MPEG_FF0, f0);
            put32(
                c,
                DEC + MPEG_FF8,
                if seed % 3 == 0 { 2 } else { r.next_u32() % 5 },
            );
            for off in [PIC_F2C, PIC_F30, PIC_F34, PIC_F38, PIC_F3C, PIC_F40] {
                put32(c, PIC + off, r.next_u32());
            }
            put64(
                c,
                PIC + PIC_F20,
                ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            );

            let (pts_out, dts_out, flags_out) = match seed % 11 {
                0 => (DEC + MPEG_F80, OUT + 0x20, OUT + 0x40),
                1 => (DEC + MPEG_FF0, OUT + 0x20, OUT + 0x40),
                2 => (OUT, PIC + PIC_F38, OUT + 0x40),
                3 => (OUT, OUT + 0x20, DEC + MPEG_F70),
                _ => (OUT, OUT + 0x20, OUT + 0x40),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PIC as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | pts_out as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 4) | dts_out as u64;
            c.g[T0][0] = high_bits(&mut r, seed / 5) | flags_out as u64;
        });
    }

    // --- libmpeg_IpuFromDmaStart. ------------------------------------------------------------
    // Branches: DIntr state zero (early return with v0 = 0, no EIntr) and nonzero (tail EIntr
    // whose result is returned); MADR/QWC/CHCR writes; high bits of dst and byteCount ignored;
    // negative byte counts shift arithmetically; fake unwind at DIntr and EIntr.

    pair!(
        old_ipu_from_dma_start,
        new_ipu_from_dma_start,
        ssx3_ee::s15::f_00408af8__generated,
        a_libmpeg_ipu_from_dma_start
    );

    #[test]
    fn ipu_from_dma_start_boundary() {
        fakes::boundary(
            old_ipu_from_dma_start,
            new_ipu_from_dma_start,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, E_IPU_DMA_START);
                arm(c);
                put32(c, CFG_INTR, (seed % 2) as u32);
                put32(c, CFG_UNWIND, unwind_for(seed, 2));
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000 | ((r.next_u32() & 0x0fff_ffff) as u64),
                    2 => 0xffff_ffff_0000_0000 | (r.next_u32() as u64),
                    _ => r.next_u32() as u64,
                };
                c.g[A1][0] = match seed % 4 {
                    0 => (r.next_u32() % 0x40000) as u64,
                    1 => 0xdead_beef_0000_0000 | ((r.next_u32() % 0x40000) as u64),
                    2 => sx(0x8000_0000 | (r.next_u32() & 0x7fff_ffff)),
                    _ => r.next_u32() as u64,
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }
}
