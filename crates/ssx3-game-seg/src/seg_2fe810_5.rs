//! `seg_2fe810_5` (seg, `seg/seg_2FE810`), native (`docs/plans/single-loop.md`, cluster n31,
//! list `list-n31-seg-seg_2fe810-5`): libmpeg's prediction descriptor setup and the
//! macroblock prediction dispatcher.
//!
//! The decoder state, the reference picture descriptor and the decoder's per-slot prediction
//! arrays stay in guest RAM at their real layouts, reached through the named offsets below.
//! Calls into code that is still register-level (including the same-unit
//! `libmpeg_SetupPredBlock`) go by address with whole 64-bit register lanes (`call_full`), so
//! the call logs match the generated bodies'. `libmpeg_FormPredictions` lends its old `0xf0`-byte
//! stack frame only for the four outgoing stack arguments of `libmpeg_SetupPredBlock` and its
//! four-word `ref[2][2]` table. The macroblock's `PMV`/`mvfs`/`dmv` arrays are an owned
//! [`MbVectors`] value (`lib_mpeg_form_predictions_value`; the guest-pointer entry reads them
//! and calls the core), and the dual-prime derivation is `dual_prime_value` (no output buffer).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, dead
//! `LO`/`HI` writes of the `mult` instructions, stale argument registers for callees that ignore
//! them, and scratch values the old body kept in its private stack frame. Floats: none. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::seg_2fe810_7::dual_prime_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `libmpeg_SetupPredBlock` (0x00404758).
const LIBMPEG_SETUP_PRED_BLOCK: u32 = 0x0040_4758;
/// `libmpeg_DualPrimeArithmetic` (0x00405e30).
#[cfg(all(test, feature = "ee-reference"))]
const LIBMPEG_DUAL_PRIME: u32 = 0x0040_5e30;
/// `libmpeg_Errorf` (0x00403470).
const LIBMPEG_ERRORF: u32 = 0x0040_3470;

// --- Decoder state layout. ---------------------------------------------------------------------

/// Per-picture prediction slot table selector at `dec+0x810` and slot stride.
const DEC_SLOT_INDEX: u32 = 0x810;
const DEC_SLOT_STRIDE: u32 = 0x140;
/// Picture structure (`1/2/3`) at `dec+0x150`.
const DEC_STRUCT: u32 = 0x150;
/// Frame/field mode at `dec+0x174` (`3` = field picture, `2` = other frame).
const DEC_FRAME_MODE: u32 = 0x174;
/// Decoder flag at `dec+0x120`.
const DEC_FLAG_120: u32 = 0x120;
/// Reference picture pointers used by `FormPredictions`.
const DEC_REF_FORWARD: u32 = 0x1b8;
const DEC_REF_BACKWARD: u32 = 0x1bc;
/// Reference picture table (`ref[2][2]`) loaded by `FormPredictions`.
const DEC_REF_TABLE: [[u32; 2]; 2] = [[0x1c8, 0x1d8], [0x1cc, 0x1dc]];
/// Reference picture base pointer read by `libmpeg_SetupPredBlock`.
const DEC_FIELD_BASE: u32 = 0x81c;

/// Per-slot prediction arrays relative to `dec + cur * 0x140`.
const SLOT_BUF: u32 = 0x590;
const SLOT_REF0: u32 = 0x598;
const SLOT_REF1: u32 = 0x5a8;
const SLOT_FA: u32 = 0x5b8;
const SLOT_FB: u32 = 0x5c8;
const SLOT_BLK: u32 = 0x5d8;
const SLOT_COUNT: u32 = 0x6bc;

/// Prediction block descriptor (`B4758`): 0x1c-byte entries, four luma and four chroma per slot.
const BLK_STRIDE: u32 = 0x1c;
const BLK_CHROMA: u32 = 0x70;
const BLK_ADDR: u32 = 0x00;
const BLK_F4: u32 = 0x04;
const BLK_F8: u32 = 0x08;
const BLK_FC: u32 = 0x0c;
const BLK_F10: u32 = 0x10;
const BLK_F14: u32 = 0x14;
const BLK_F18: u32 = 0x18;

/// Reference picture descriptor (`ref`): pixel base at `+0`, rows per macroblock at `+0x10`.
const REF_DATA: u32 = 0x00;
const REF_MBH: u32 = 0x10;

/// Interpolation selector tables indexed by `avg<<2 | xh<<1 | yh`.
const FA_TABLE: u32 = 0x0045_3280;
const FB_TABLE: u32 = 0x0045_32a0;

/// Errorf messages of the three unknown-motion-type branches.
const MSG_FORWARD_FIELD: u32 = 0x0049_7e38;
const MSG_FORWARD_FRAME: u32 = 0x0049_7e58;
const MSG_BACKWARD_FRAME: u32 = 0x0049_7e78;

/// Old frame size of `libmpeg_FormPredictions` (outgoing stack arguments, `DMV`, `ref` table).
const FORM_FRAME: u32 = 0xf0;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` on normal return (an
/// unwinding callee leaves the frame open, as the old body's early return does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = saved;
    Ok(r)
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// Store `value` into a descriptor field word.
fn put(c: &mut Cpu, addr: u32, value: u32) {
    c.sw(addr, value as u64);
}

/// Arithmetic shift right of a sign-extended 32-bit word by `n` (masked to 5 bits).
fn asr(v: u32, n: u32) -> u32 {
    ((v as i32) >> (n & 31)) as u32
}

// --- libmpeg_SetupPredBlock (0x00404758). ------------------------------------------------------

/// `void libmpeg_SetupPredBlock(dec, ref, sfield, dfield, yoff, h, bx, by, dx, dy, fld, avg)`
/// (0x404758): appends the luma and chroma prediction block descriptors for one motion vector
/// to the decoder's current prediction slot, records the reference pointers and selector tables,
/// and increments the slot count. Returns the final computed `fb` table address left in `v0`.
#[allow(clippy::too_many_arguments)]
pub fn lib_mpeg_setup_pred_block(
    c: &mut Cpu,
    dec: u32,
    reference: u32,
    sfield: u32,
    dfield: u32,
    yoff: u32,
    h: u32,
    bx: u32,
    by: u32,
    dx: u32,
    dy: u32,
    fld: u32,
    avg: u32,
) -> u32 {
    let field_base = c.lw(dec.wrapping_add(DEC_FIELD_BASE)) as u32;
    let cur0 = c.lw(dec.wrapping_add(DEC_SLOT_INDEX)) as u32;
    let slot0 = cur0.wrapping_mul(DEC_SLOT_STRIDE);
    let count_addr = dec.wrapping_add(SLOT_COUNT).wrapping_add(slot0);
    let count = c.lw(count_addr) as u32;
    let b0 = dec
        .wrapping_add(slot0)
        .wrapping_add(SLOT_BLK)
        .wrapping_add(count.wrapping_mul(BLK_STRIDE));
    let b1 = b0.wrapping_add(BLK_CHROMA);

    // Luma position and reference macroblock.
    let x = asr(dx, 1).wrapping_add(bx);
    let y_sum = yoff.wrapping_add(sfield);
    let dy_half = asr(dy, 1);
    let y_part = if fld != 0 {
        dy_half.wrapping_shl(1)
    } else {
        dy_half
    };
    let y_raw = y_part.wrapping_add(by).wrapping_add(y_sum);
    let ref_mbh = c.lw(reference.wrapping_add(REF_MBH)) as u32;
    let mbx = asr(x, 4);
    let mby = asr(y_raw, 4);
    let mb = mbx.wrapping_mul(ref_mbh).wrapping_add(mby);
    let y_luma = y_raw.wrapping_sub(mby.wrapping_shl(4));
    let yh = dy & 1;
    let xh = dx & 1;

    let b0_f4 = x.wrapping_sub(mbx.wrapping_shl(4));
    let b0_addr = field_base.wrapping_add(dfield.wrapping_add(yoff).wrapping_shl(5));
    put(c, b0.wrapping_add(BLK_F4), b0_f4);
    put(c, b0.wrapping_add(BLK_ADDR), b0_addr);

    // Luma row split across the macroblock edge.
    let luma_limit = if yh != 0 { 16i32 } else { 17i32 };
    let luma_span = y_luma.wrapping_add(h.wrapping_shl(fld & 31));
    if (luma_span as i32) < luma_limit {
        put(c, b0.wrapping_add(BLK_F8), h);
        put(c, b0.wrapping_add(BLK_FC), 0);
    } else {
        let mut n = (16i32 >> (fld & 31)) as u32 - asr(y_luma, fld);
        if yh != 0 {
            n = n.wrapping_sub(1);
        }
        put(c, b0.wrapping_add(BLK_F8), n);
        put(c, b0.wrapping_add(BLK_FC), h.wrapping_sub(n));
    }

    // Luma buffer pointers and interpolation width.
    let avg4 = avg.wrapping_shl(2);
    let y16 = y_luma.wrapping_shl(4);
    let f10_luma = 16u32 << (fld & 31);
    let cur1 = c.lw(dec.wrapping_add(DEC_SLOT_INDEX)) as u32;
    let slot1 = cur1.wrapping_mul(DEC_SLOT_STRIDE);
    let k600 = count.wrapping_mul(0x600);
    let e_ptr = c.lw(dec.wrapping_add(slot1).wrapping_add(SLOT_BUF)) as u32;
    let buf = e_ptr.wrapping_add(k600);
    put(c, b0.wrapping_add(BLK_F14), buf.wrapping_add(y16));
    put(c, b0.wrapping_add(BLK_F10), f10_luma);
    put(
        c,
        b0.wrapping_add(BLK_F18),
        buf.wrapping_add(y16).wrapping_add(0x300),
    );

    // Chroma position (half-resolution coordinates).
    let dx_s = dx.wrapping_add((dx >> 31) & 1);
    let dy_s = dy.wrapping_add((dy >> 31) & 1);
    let cdx = asr(dx_s, 1);
    let cdy = asr(dy_s, 1);
    let dx_q = asr(dx_s, 2);
    let dy_q = asr(dy_s, 2);
    let cyoff = asr(yoff, 1);
    let idx_luma = avg4 | (xh << 1) | yh;
    let x_chroma = dx_q.wrapping_add(asr(bx, 1));
    let ch = asr(h, 1);
    let cy_sum = cyoff.wrapping_add(sfield);
    let by_half = asr(by, 1);
    let y_chroma = if fld != 0 {
        dy_q.wrapping_shl(1)
            .wrapping_add(by_half)
            .wrapping_add(cy_sum)
    } else {
        dy_q.wrapping_add(by_half).wrapping_add(cy_sum)
    };

    // Chroma descriptor.
    let cmby = asr(y_chroma, 3);
    let cmbx = asr(x_chroma, 3);
    let xh_c = cdx & 1;
    let y_c = y_chroma.wrapping_sub(cmby.wrapping_shl(3));
    let yh_c = cdy & 1;
    let b1_f4 = x_chroma.wrapping_sub(cmbx.wrapping_shl(3));
    let b1_addr = field_base
        .wrapping_add(dfield.wrapping_add(cyoff).wrapping_shl(4))
        .wrapping_add(0x200);
    put(c, b1.wrapping_add(BLK_F4), b1_f4);
    put(c, b1.wrapping_add(BLK_ADDR), b1_addr);
    let chroma_limit = if yh_c != 0 { 8i32 } else { 9i32 };
    let chroma_span = y_c.wrapping_add(ch.wrapping_shl(fld & 31));
    if (chroma_span as i32) < chroma_limit {
        put(c, b1.wrapping_add(BLK_F8), ch);
        put(c, b1.wrapping_add(BLK_FC), 0);
    } else {
        let mut n = (8i32 >> (fld & 31)) as u32 - asr(y_c, fld);
        if yh_c != 0 {
            n = n.wrapping_sub(1);
        }
        put(c, b1.wrapping_add(BLK_F8), n);
        put(c, b1.wrapping_add(BLK_FC), ch.wrapping_sub(n));
    }
    put(c, b1.wrapping_add(BLK_F10), 8u32 << (fld & 31));

    // Buffer pointers of the chroma descriptor.
    let diff = cmbx
        .wrapping_sub(mbx)
        .wrapping_shl(1)
        .wrapping_add(cmby.wrapping_sub(mby));
    let cbuf = buf.wrapping_add(diff.wrapping_mul(0x180));
    let y_c8 = y_c.wrapping_shl(3);
    let b1_f14 = cbuf.wrapping_add(y_c8).wrapping_add(0x100);
    let b1_f18 = cbuf.wrapping_add(y_c8).wrapping_add(0x400);

    // Reference block pointers and interpolation selectors.
    let cur3 = c.lw(dec.wrapping_add(DEC_SLOT_INDEX)) as u32;
    let slot3 = cur3.wrapping_mul(DEC_SLOT_STRIDE);
    let fa_addr = FA_TABLE.wrapping_add(idx_luma.wrapping_shl(2));
    let ref_mbh2 = c.lw(reference.wrapping_add(REF_MBH)) as u32;
    let fa_val = c.lw(fa_addr) as u32;
    let e_k = dec.wrapping_add(slot3).wrapping_add(count.wrapping_mul(4));
    put(c, e_k.wrapping_add(SLOT_FA), fa_val);
    let ref_data = c.lw(reference.wrapping_add(REF_DATA)) as u32;
    let ref_mb = mb.wrapping_add(ref_mbh2);
    let ref1_off = ref_mb.wrapping_mul(0x180);
    put(c, b1.wrapping_add(BLK_F14), b1_f14);
    put(c, b1.wrapping_add(BLK_F18), b1_f18);
    let idx_chroma = avg4 | (xh_c << 1) | yh_c;
    let fb_addr = FB_TABLE.wrapping_add(idx_chroma.wrapping_shl(2));
    let count_ptr = dec.wrapping_add(SLOT_COUNT).wrapping_add(slot3);
    let count_now = c.lw(count_ptr) as u32;
    let fb_val = c.lw(fb_addr) as u32;
    put(
        c,
        e_k.wrapping_add(SLOT_REF0),
        ref_data.wrapping_add(mb.wrapping_mul(0x180)),
    );
    put(c, e_k.wrapping_add(SLOT_FB), fb_val);
    put(
        c,
        e_k.wrapping_add(SLOT_REF1),
        ref_data.wrapping_add(ref1_off),
    );
    put(c, count_ptr, count_now.wrapping_add(1));
    fb_addr
}

fn a_lib_mpeg_setup_pred_block(c: &mut Cpu) {
    let sp = c.g[SP][0] as u32;
    let dx = c.lw(sp) as u32;
    let dy = c.lw(sp.wrapping_add(8)) as u32;
    let fld = c.lw(sp.wrapping_add(0x10)) as u32;
    let avg = c.lw(sp.wrapping_add(0x18)) as u32;
    let v = lib_mpeg_setup_pred_block(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
        dx,
        dy,
        fld,
        avg,
    );
    set_ret(c, v);
    ret(c);
}

// --- libmpeg_FormPredictions (0x00404050). -----------------------------------------------------

/// One `libmpeg_SetupPredBlock` call with its four stack arguments written into the current
/// frame (`sp+0`, `sp+8`, `sp+0x10`, `sp+0x18`).
#[allow(clippy::too_many_arguments)]
fn call_setup_pred_block(
    c: &mut Cpu,
    dec: u64,
    reference: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    h: u64,
    bx: u64,
    by: u64,
    dx: u32,
    dy: u32,
    fld: u32,
    avg: u32,
) -> R<u64> {
    let sp = c.g[SP][0] as u32;
    c.sw(sp, dx as u64);
    c.sw(sp.wrapping_add(8), dy as u64);
    c.sw(sp.wrapping_add(0x10), fld as u64);
    c.sw(sp.wrapping_add(0x18), avg as u64);
    call_full(
        c,
        LIBMPEG_SETUP_PRED_BLOCK,
        [dec, reference, a2, a3, t0, h, bx, by],
    )
}

fn call_errorf(c: &mut Cpu, dec: u64, msg: u32, mtype: u64) -> R<u64> {
    call_full(c, LIBMPEG_ERRORF, [dec, sx(msg), mtype, 0, 0, 0, 0, 0])
}

/// The macroblock's predictor, field-select and dual-prime vectors as Rust values: what the
/// guest passed around as `pmv[8]`, `mvfs[4]` and `dmv[4]` stack arrays (`libmpeg_DecodeSlice`'s
/// frame). `pmv` is `{fwd[2], bwd[2]}` for two vectors (words 0..4, 4..8 for the second
/// vector of each direction), `field_select` the four select words.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MbVectors {
    pub pmv: [u32; 8],
    pub field_select: [u32; 4],
    pub dm_vector: [u32; 4],
}

/// Read `N` guest words from `addr`.
pub fn read_words<const N: usize>(c: &mut Cpu, addr: u32) -> [u32; N] {
    let mut out = [0u32; N];
    for (i, w) in out.iter_mut().enumerate() {
        *w = c.lw(addr.wrapping_add(4 * i as u32)) as u32;
    }
    out
}

/// Write `words` to guest memory at `addr`.
pub fn write_words(c: &mut Cpu, addr: u32, words: &[u32]) {
    for (i, w) in words.iter().enumerate() {
        c.sw(addr.wrapping_add(4 * i as u32), sx(*w));
    }
}

/// Predictor word `i`, sign-extended as an `lw` leaves it.
fn pm(v: &MbVectors, i: usize) -> u64 {
    sx(v.pmv[i])
}

/// Field-select word `i`, sign-extended.
fn fs(v: &MbVectors, i: usize) -> u64 {
    sx(v.field_select[i])
}

/// `libmpeg_FormPredictions(dec, bx, by, mbtype, mtype, PMV, mvfs, dmv)` (0x404050): clears the
/// current prediction slot count, builds the forward prediction (frame or field, one/two blocks,
/// dual prime or error) and the backward prediction, and returns the `v0` the old epilogue left
/// (`3` when the backward flag is clear, otherwise the last prediction/Errorf call's `v0`).
pub fn lib_mpeg_form_predictions_value(
    c: &mut Cpu,
    dec_full: u64,
    bx_full: u64,
    by_full: u64,
    mbtype: u32,
    mtype: u64,
    v: &MbVectors,
) -> R<u64> {
    with_stack(c, FORM_FRAME, |c, _frame| {
        let dec = dec_full as u32;
        let cur0 = c.lw(dec.wrapping_add(DEC_SLOT_INDEX)) as u32;
        let slot0 = cur0.wrapping_mul(DEC_SLOT_STRIDE);
        c.sw(dec.wrapping_add(slot0).wrapping_add(SLOT_COUNT), 0);
        let fwd = (mbtype & 8) != 0;
        let mut sel: u32 = 1;
        let mut avg: u32 = 0;
        // The backward section stores 3 in v0 before testing its flag; every backward call
        // overwrites it with its own result.
        let mut final_v0: u64 = 3;

        if fwd || c.lw(dec.wrapping_add(DEC_STRUCT)) as u32 == 2 {
            let mode = c.lw(dec.wrapping_add(DEC_FRAME_MODE)) as u32;
            if mode == 3 {
                if mtype == 2 || !fwd {
                    let p0 = pm(v, 0);
                    let p1 = pm(v, 1);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let _ = call_setup_pred_block(
                        c, dec_full, reference, 0, 0, 0, 16, bx_full, by_full, p0 as u32,
                        p1 as u32, 0, 0,
                    )?;
                } else if mtype == 1 {
                    let p1 = pm(v, 1);
                    let p0 = pm(v, 0);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let mv00 = fs(v, 0);
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        reference,
                        mv00,
                        0,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p0 as u32,
                        asr(p1 as u32, 1),
                        1,
                        0,
                    )?;
                    let p11 = pm(v, 5);
                    let p10 = pm(v, 4);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let mv10 = fs(v, 2);
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        reference,
                        mv10,
                        1,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p10 as u32,
                        asr(p11 as u32, 1),
                        1,
                        0,
                    )?;
                } else if mtype == 3 {
                    let p1 = pm(v, 1);
                    let p0 = pm(v, 0);
                    let dp = dual_prime_value(
                        c,
                        dec,
                        [v.dm_vector[0], v.dm_vector[1]],
                        p0,
                        sx(asr(p1 as u32, 1)),
                    );
                    let p1 = pm(v, 1);
                    let p0 = pm(v, 0);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        reference,
                        0,
                        0,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p0 as u32,
                        asr(p1 as u32, 1),
                        sel,
                        0,
                    )?;
                    let dmv0 = dp.out[0];
                    let dmv1 = dp.out[1];
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let _ = call_setup_pred_block(
                        c, dec_full, reference, 1, 0, 0, 8, bx_full, by_full, dmv0, dmv1, sel, sel,
                    )?;
                    let p1 = pm(v, 1);
                    let p0 = pm(v, 0);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        reference,
                        1,
                        1,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p0 as u32,
                        asr(p1 as u32, 1),
                        sel,
                        0,
                    )?;
                    let dmv20 = dp.out[2];
                    let dmv21 = dp.out[3];
                    let reference = c.lw(dec.wrapping_add(DEC_REF_FORWARD));
                    let _ = call_setup_pred_block(
                        c, dec_full, reference, 0, 1, 0, 8, bx_full, by_full, dmv20, dmv21, sel,
                        sel,
                    )?;
                } else {
                    let _ = call_errorf(c, dec_full, MSG_FORWARD_FIELD, mtype)?;
                }
                avg = 1;
            } else {
                let cur_b = (mode == 2) as u32;
                let r00 = c.lw(dec.wrapping_add(DEC_REF_TABLE[0][0])) as u32;
                let r01 = c.lw(dec.wrapping_add(DEC_REF_TABLE[0][1])) as u32;
                let r10 = c.lw(dec.wrapping_add(DEC_REF_TABLE[1][0])) as u32;
                let r11 = c.lw(dec.wrapping_add(DEC_REF_TABLE[1][1])) as u32;
                let refs = [[r00, r01], [r10, r11]];
                let structure = c.lw(dec.wrapping_add(DEC_STRUCT)) as u32;
                sel = 0;
                if structure == 2 {
                    let flag = c.lw(dec.wrapping_add(DEC_FLAG_120)) as u32;
                    if flag != 0 {
                        let mv00 = fs(v, 0) as u32;
                        sel = (cur_b != mv00) as u32;
                    }
                }
                if mtype == 1 || !fwd {
                    let which = fs(v, 0) as u32;
                    let reference = refs[sel as usize][(which & 1) as usize];
                    let p0 = pm(v, 0);
                    let p1 = pm(v, 1);
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        sx(reference),
                        0,
                        0,
                        0,
                        16,
                        bx_full,
                        by_full,
                        p0 as u32,
                        p1 as u32,
                        0,
                        0,
                    )?;
                } else if mtype == 2 {
                    let which = fs(v, 0) as u32;
                    let reference = refs[sel as usize][(which & 1) as usize];
                    let p1 = pm(v, 1);
                    let p0 = pm(v, 0);
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        sx(reference),
                        0,
                        0,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p0 as u32,
                        p1 as u32,
                        0,
                        0,
                    )?;
                    let structure2 = c.lw(dec.wrapping_add(DEC_STRUCT)) as u32;
                    let mut flag = 0u32;
                    if structure2 == 2 {
                        flag = c.lw(dec.wrapping_add(DEC_FLAG_120)) as u32;
                    }
                    let mv10 = fs(v, 2) as u32;
                    sel = if structure2 == 2 && flag != 0 && cur_b != mv10 {
                        1
                    } else {
                        0
                    };
                    let reference = refs[sel as usize][(mv10 & 1) as usize];
                    let p10 = pm(v, 4);
                    let p11 = pm(v, 5);
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        sx(reference),
                        0,
                        0,
                        8,
                        8,
                        bx_full,
                        by_full,
                        p10 as u32,
                        p11 as u32,
                        0,
                        0,
                    )?;
                } else if mtype == 3 {
                    sel = if c.lw(dec.wrapping_add(DEC_FLAG_120)) as u32 != 0 {
                        1
                    } else {
                        0
                    };
                    let p0 = pm(v, 0);
                    let p1 = pm(v, 1);
                    let dp = dual_prime_value(c, dec, [v.dm_vector[0], v.dm_vector[1]], p0, p1);
                    let p1 = pm(v, 1);
                    let p0 = pm(v, 0);
                    let reference = refs[0][(cur_b & 1) as usize];
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        sx(reference),
                        0,
                        0,
                        0,
                        16,
                        bx_full,
                        by_full,
                        p0 as u32,
                        p1 as u32,
                        0,
                        0,
                    )?;
                    let dmv0 = dp.out[0];
                    let dmv1 = dp.out[1];
                    let reference = refs[sel as usize][(1 - cur_b) as usize];
                    let _ = call_setup_pred_block(
                        c,
                        dec_full,
                        sx(reference),
                        0,
                        0,
                        0,
                        16,
                        bx_full,
                        by_full,
                        dmv0,
                        dmv1,
                        0,
                        1,
                    )?;
                } else {
                    let _ = call_errorf(c, dec_full, MSG_FORWARD_FRAME, mtype)?;
                }
                avg = 1;
            }
        }

        if (mbtype & 4) != 0 {
            let mode = c.lw(dec.wrapping_add(DEC_FRAME_MODE)) as u32;
            if mode == 3 {
                sel = 1;
                if mtype == 2 {
                    let p1 = pm(v, 3);
                    let p0 = pm(v, 2);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_BACKWARD));
                    final_v0 = call_setup_pred_block(
                        c, dec_full, reference, 0, 0, 0, 16, bx_full, by_full, p0 as u32,
                        p1 as u32, 0, avg,
                    )?;
                } else {
                    let p1 = pm(v, 3);
                    let p0 = pm(v, 2);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_BACKWARD));
                    let mv01 = fs(v, 1);
                    call_setup_pred_block(
                        c,
                        dec_full,
                        reference,
                        mv01,
                        0,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p0 as u32,
                        asr(p1 as u32, 1),
                        sel,
                        avg,
                    )?;
                    let p11 = pm(v, 7);
                    let p10 = pm(v, 6);
                    let mv11 = fs(v, 3);
                    let reference = c.lw(dec.wrapping_add(DEC_REF_BACKWARD));
                    final_v0 = call_setup_pred_block(
                        c,
                        dec_full,
                        reference,
                        mv11,
                        1,
                        0,
                        8,
                        bx_full,
                        by_full,
                        p10 as u32,
                        asr(p11 as u32, 1),
                        sel,
                        avg,
                    )?;
                }
            } else if mtype == 1 {
                let reference = if fs(v, 1) != 0 {
                    c.lw(dec.wrapping_add(DEC_REF_TABLE[1][1]))
                } else {
                    c.lw(dec.wrapping_add(DEC_REF_TABLE[1][0]))
                };
                let p1 = pm(v, 3);
                let p0 = pm(v, 2);
                final_v0 = call_setup_pred_block(
                    c, dec_full, reference, 0, 0, 0, 16, bx_full, by_full, p0 as u32, p1 as u32, 0,
                    avg,
                )?;
            } else if mtype == 2 {
                let reference = if fs(v, 1) != 0 {
                    c.lw(dec.wrapping_add(DEC_REF_TABLE[1][1]))
                } else {
                    c.lw(dec.wrapping_add(DEC_REF_TABLE[1][0]))
                };
                let p0 = pm(v, 2);
                let p1 = pm(v, 3);
                call_setup_pred_block(
                    c, dec_full, reference, 0, 0, 0, 8, bx_full, by_full, p0 as u32, p1 as u32, 0,
                    avg,
                )?;
                let reference = if fs(v, 3) != 0 {
                    c.lw(dec.wrapping_add(DEC_REF_TABLE[1][1]))
                } else {
                    c.lw(dec.wrapping_add(DEC_REF_TABLE[1][0]))
                };
                let p11 = pm(v, 7);
                let p10 = pm(v, 6);
                final_v0 = call_setup_pred_block(
                    c, dec_full, reference, 0, 0, 8, 8, bx_full, by_full, p10 as u32, p11 as u32,
                    0, avg,
                )?;
            } else {
                final_v0 = call_errorf(c, dec_full, MSG_BACKWARD_FRAME, mtype)?;
            }
        }
        Ok(final_v0)
    })
}

/// `libmpeg_FormPredictions` over the guest's pointers: reads the three arrays, runs the owned
/// core and writes nothing back (the old body only read them).
pub fn lib_mpeg_form_predictions(
    c: &mut Cpu,
    dec_full: u64,
    bx_full: u64,
    by_full: u64,
    mbtype: u32,
    mtype: u64,
    pmv: u32,
    mvfs: u32,
    dmv_full: u64,
) -> R<u64> {
    let v = MbVectors {
        pmv: read_words(c, pmv),
        field_select: read_words(c, mvfs),
        dm_vector: read_words(c, dmv_full as u32),
    };
    lib_mpeg_form_predictions_value(c, dec_full, bx_full, by_full, mbtype, mtype, &v)
}

fn a_lib_mpeg_form_predictions(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let dec = arg64(c, 0);
    let bx = arg64(c, 1);
    let by = arg64(c, 2);
    let mbtype = arg(c, 3);
    let mtype = arg64(c, 4);
    let pmv = arg(c, 5);
    let mvfs = arg(c, 6);
    let dmv = arg64(c, 7);
    let r = lib_mpeg_form_predictions(c, dec, bx, by, mbtype, mtype, pmv, mvfs, dmv);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_4050,
        a_lib_mpeg_form_predictions,
        "libmpeg_FormPredictions",
    ),
    (
        0x0040_4758,
        a_lib_mpeg_setup_pred_block,
        "libmpeg_SetupPredBlock",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP as TEST_SP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP as SP_REG, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_5`).
    const GATE: u32 = DATA + 0x45e0;
    const MAGIC: u32 = 0x5e31_001c;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const SETUP_COUNT: u32 = F + 0x100;
    const ERR_COUNT: u32 = F + 0x108;
    const CFG_UNWIND: u32 = F + 0x10c;
    const SETUP_JOURNAL: u32 = F + 0x200;
    const ERR_JOURNAL: u32 = F + 0x700;
    const DEC: u32 = F + 0x1000;
    const REF: u32 = F + 0x3000;
    const PMV: u32 = F + 0x4000;
    const MVFS: u32 = F + 0x4100;
    const REF_DATA_AT: u32 = F + 0x5000;
    const DMV: u32 = F + 0x6000;

    const ENTRY_FORM: u32 = 0x0040_4050;
    const ENTRY_SETUP: u32 = 0x0040_4758;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0012_3450u32.wrapping_add(4 * seed));
        c.g[SP_REG][0] = sx(TEST_SP);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SETUP_COUNT, 0);
        c.bus.write32(ERR_COUNT, 0);
        c.bus.write32(CFG_UNWIND, 0);
        r
    }

    fn armed(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn fake_reply(n: u32, target: u32) -> u64 {
        let h = fakes::mix((n as u64) << 32 ^ target as u64);
        0x0080_0000 + (h & 0x3fff0)
    }

    /// Publish the function's `v0` and final `pc` for the RAM comparison.
    fn old_form(c: &mut Cpu) {
        ssx3_ee::s15::f_00404050__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn new_form(c: &mut Cpu) {
        a_lib_mpeg_form_predictions(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn old_setup(c: &mut Cpu) {
        ssx3_ee::s15::f_00404758__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn new_setup(c: &mut Cpu) {
        a_lib_mpeg_setup_pred_block(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_setup_pred_block(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_setup_pred_block),
                ssx3_ee::s15::f_00404758__generated,
            );
        }
        let n = c.bus.read32(SETUP_COUNT);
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
        let base = SETUP_JOURNAL + (n % 8) * 0x80;
        for (i, v) in regs.into_iter().enumerate() {
            c.bus.write64(base + 8 * i as u32, v);
        }
        c.bus.write32(SETUP_COUNT, n.wrapping_add(1));
        c.g[V0][0] = fake_reply(n, ENTRY_SETUP);
        c.g[V1][0] = 0;
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_errorf(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(
                c,
                prev_cell(fake_errorf),
                ssx3_ee::s15::f_00403470__generated,
            );
        }
        let n = c.bus.read32(ERR_COUNT);
        let base = ERR_JOURNAL + (n % 8) * 0x18;
        for (i, v) in [c.g[A0][0], c.g[A1][0], c.g[A2][0]].into_iter().enumerate() {
            c.bus.write64(base + 8 * i as u32, v);
        }
        c.bus.write32(ERR_COUNT, n.wrapping_add(1));
        c.g[V0][0] = fake_reply(n, LIBMPEG_ERRORF);
        c.g[V1][0] = 0;
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00404758),
                fake_setup_pred_block,
                prev_cell(fake_setup_pred_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403470),
                fake_errorf,
                prev_cell(fake_errorf),
            );
        });
    }

    /// The typed side computes the dual-prime vectors in Rust (`dual_prime_value`): the old
    /// side's real `libmpeg_DualPrimeArithmetic` entry is not compared.
    fn drop_dual_prime(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == LIBMPEG_DUAL_PRIME {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    // --- libmpeg_SetupPredBlock. ---------------------------------------------------------------
    // Leaf (no guest calls): boundary_mapped with the kernel map. The fixture walks fld 0/1/2,
    // both parities of the luma row (`dy & 1`) and chroma row (`cdy & 1`), each split and
    // no-split side of the luma thresholds 16/17 and chroma thresholds 8/9, both `avg` values,
    // both fractional x/y bits, positive/negative coordinates and macroblock numbers, block
    // counts 0..3 and slot indices 0..2, and all eight entries of both selector tables. Not
    // reached: none (there are no other branches).

    #[test]
    fn lib_mpeg_setup_pred_block_boundary() {
        fakes::boundary_mapped(
            old_setup,
            new_setup,
            256,
            &|c: &mut Cpu, seed: u32| {
                let mut r = prepare(c, seed, ENTRY_SETUP);
                fill(c, &mut r, DEC, 0x400);
                fill(c, &mut r, REF_DATA_AT, 0x100);
                for i in 0..8u32 {
                    c.bus.write32(FA_TABLE + 4 * i, r.next_u32());
                    c.bus.write32(FB_TABLE + 4 * i, r.next_u32());
                }
                let cur = seed % 3;
                let k = (seed / 3) % 4;
                c.bus.write32(DEC + DEC_SLOT_INDEX, cur);
                c.bus.write32(DEC + cur * DEC_SLOT_STRIDE + SLOT_COUNT, k);
                c.bus
                    .write32(DEC + DEC_FIELD_BASE, F + 0x5000 + 0x40 * (seed % 4));
                c.bus
                    .write32(REF + REF_DATA, F + 0x6000 + 0x100 * (seed % 3));
                c.bus.write32(REF + REF_MBH, 1 + seed % 5);
                let fld = [0u32, 1, 2][((seed / 3) % 3) as usize];
                let h = [4u32, 8, 16][(seed % 3) as usize];
                let small = |r: &mut Rng, n: u32| (r.next_u32() % n) as i32 - (n / 2) as i32;
                let dx = small(&mut r, 80) as u32;
                let dy = small(&mut r, 120) as u32;
                let bx = small(&mut r, 60) as u32;
                let by = small(&mut r, 16) as u32;
                let sfield = small(&mut r, 16) as u32;
                let dfield = small(&mut r, 16) as u32;
                let yoff = small(&mut r, 16) as u32;
                let avg = ((seed / 2) & 1) as u32;
                c.bus.write32(TEST_SP, dx);
                c.bus.write32(TEST_SP + 8, dy);
                c.bus.write32(TEST_SP + 0x10, fld);
                c.bus.write32(TEST_SP + 0x18, avg);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | DEC as u64;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | REF as u64;
                c.g[A2][0] = sfield as u64;
                c.g[A3][0] = dfield as u64;
                c.g[T0][0] = yoff as u64;
                c.g[T1][0] = h as u64;
                c.g[T2][0] = bx as u64;
                c.g[T3][0] = by as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_FormPredictions. --------------------------------------------------------------
    // Branches reached by the 384-seed mixed-radix fixture (all 4 mbtype classes x 4 frame modes
    // x 4 picture structures x 6 motion-type choices, with varying `dec[0x120]`, field selects
    // and noncanonical high lanes):
    // - forward condition false / true; frame mode 3 field picture: single call (`mtype != 2`
    //   with `!fwd` and `mtype == 2`), two calls (`mtype == 1`), dual prime plus four calls
    //   (`mtype == 3`), and `Errorf` (unknown mtype);
    // - non-frame mode: `mtype == 1 || !fwd` single call, `mtype == 2` two calls with both
    //   `sel` outcomes (structure == 2 / flag / `cur != mvfs`), `mtype == 3` dual prime plus two
    //   calls with both `sel` outcomes, and `Errorf`;
    // - backward flag clear / set; field picture `mtype == 2` single call and two-call arm;
    //   non-frame `mtype == 1` single call with both field-select branches, `mtype == 2` two
    //   calls with both reference selects, and `Errorf`;
    // - whole 64-bit `mtype` high-bit values (unknown-motion arms), whole `bx`/`by`/`dec`/`dmv`
    //   lanes forwarded to the fakes, sign-extended `lw` reference pointers, and unwinding
    //   fakes (seed % 17 == 0) returning early with the old frame left open.
    // Not reached: nothing in the dispatcher's own branches.

    #[test]
    fn lib_mpeg_form_predictions_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_form,
            new_form,
            384,
            &|c: &mut Cpu, seed: u32| {
                let mut r = prepare(c, seed, ENTRY_FORM);
                fill(c, &mut r, DEC, 0x400);
                fill(c, &mut r, PMV, 16);
                fill(c, &mut r, MVFS, 8);
                fill(c, &mut r, DMV, 16);
                let mtype_sel = seed % 6;
                let mb_sel = (seed / 6) % 4;
                let mode_sel = (seed / 24) % 4;
                let structure_sel = (seed / 96) % 4;
                let mbtype = [0u32, 4, 8, 12][mb_sel as usize] | ((r.next_u32() & 0x13) << 4);
                let mode = [0u32, 1, 2, 3][mode_sel as usize];
                let structure = [0u32, 1, 2, 3][structure_sel as usize];
                let mtype = match mtype_sel {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => 0x1_0000_0001, // low word 1, high bits nonzero
                };
                let flag120 = ((seed / 13) & 1) as u32;
                c.bus.write32(DEC + DEC_SLOT_INDEX, seed % 4);
                c.bus.write32(DEC + DEC_FRAME_MODE, mode);
                c.bus.write32(DEC + DEC_STRUCT, structure);
                c.bus.write32(DEC + DEC_FLAG_120, flag120);
                for &off in &[
                    DEC_REF_FORWARD,
                    DEC_REF_BACKWARD,
                    DEC_REF_TABLE[0][0],
                    DEC_REF_TABLE[0][1],
                    DEC_REF_TABLE[1][0],
                    DEC_REF_TABLE[1][1],
                ] {
                    let ptr = F + 0x8000 + 0x100 * (off & 0xff);
                    let ptr = if ((seed.wrapping_add(off)) & 3) == 0 {
                        ptr | 0x8000_0000
                    } else {
                        ptr
                    };
                    c.bus.write32(DEC + off, ptr);
                }
                for i in 0..8u32 {
                    c.bus.write32(PMV + 4 * i, r.next_u32());
                }
                let mv_bits = (seed / 7) % 16;
                for i in 0..4u32 {
                    c.bus.write32(MVFS + 4 * i, (mv_bits >> i) & 1);
                }
                c.bus.write32(CFG_UNWIND, (seed % 17 == 0) as u32);
                let high = |r: &mut Rng| (r.next_u32() as u64) << 32;
                c.g[A0][0] = high(&mut r) | DEC as u64;
                c.g[A1][0] = high(&mut r) | (r.next_u32() as u64);
                c.g[A2][0] = high(&mut r) | (r.next_u32() as u64);
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | mbtype as u64;
                c.g[T0][0] = mtype;
                c.g[T1][0] = high(&mut r) | PMV as u64;
                c.g[T2][0] = high(&mut r) | MVFS as u64;
                c.g[T3][0] = high(&mut r) | DMV as u64;
            },
            drop_dual_prime,
            &[],
        );
    }
}
