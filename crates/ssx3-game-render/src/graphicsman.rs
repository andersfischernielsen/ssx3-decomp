//! `graphicsman` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-1`): the graphics manager's blended-matrix comparison and
//! sway-matrix shear (`PS2GraphicsMan_MatchBlendedMatrix`, `PS2GraphicsMan_v94`), the depth-fog
//! CLUT packet emitter and depth-fog parameter reset (`PS2GraphicsMan_EmitDepthFogClutUpload`,
//! `PS2GraphicsMan_ResetDepthFogParams`), and the particle-emitter descriptor curve/path/time
//! setters (`Emitter_SetDescCurveA`, `Emitter_SetDescCurveB`, `Emitter_SetDescPathCoeffs`,
//! `Emitter_ResetDescAccel`, `Emitter_SetDescPathCoeffsScaled`, `Emitter_SetDescTime`,
//! `Emitter_AdvanceDescTime`).
//!
//! Guest objects, the graphics manager's fog record array (`+0x6c64`), the emitter descriptor,
//! the blended-matrix records/components and the depth-fog palette stay in guest RAM at their
//! real layouts, reached through the named offsets below. `PS2GraphicsMan_v94` copies the
//! caller's matrix third row into its old `0xb0`-byte frame's `+0x40` vector and lends it to the
//! still-legacy `VfxPlants_GetSwayMatrix` call (accepted Rule 4 bridge: typed-filled scratch, one
//! call, not read back by the caller); the call is made through `call_full` by address with whole
//! 64-bit argument lanes and its whole 64-bit `v0` is kept. `PS2GraphicsMan_EmitDepthFogClutUpload`
//! reloads the `*pp` cursor before each packet store, as the old body does, so a cursor cell that
//! aliases the packet keeps the same behaviour.
//!
//! Floats: scalar FPU arithmetic (`sub.s`, `mul.s`, `add.s`) runs on [`FpuF32`] in the old
//! operation order; VU0 vector arithmetic runs on [`VuF32`] in the old add/sub/mul/madd order.
//! The depth-fog reset copies raw words/bytes and `Emitter_ResetDescAccel` copies the real
//! `D_004FF120` quad from guest memory, as the old bodies do. VU0 register/FMAC leftovers and
//! the `lq`/`sq` GPR-pair scratch leftovers of the two path-coefficient setters are not
//! reproduced (no consumer is known; the boundary oracle compares RAM and calls). The
//! deterministic live `v0` values (`MatchBlendedMatrix`, `v94`, `EmitDepthFogClutUpload`,
//! `ResetDescAccel`) are preserved.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the `v94` scratch frame), FPU/GPR scratch leftovers, stale argument registers for callees that
//! ignore them, and event back-edge delivery timing (native code charges no cycles; the 60 Hz
//! boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cPlants_getDeformationMatrix(const Vec4* pos)` (0x0038f2a8).
const VFX_PLANTS_GET_SWAY_MATRIX: u32 = 0x0038_f2a8;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `D_004FF120`: the constant 16-byte acceleration vector.
const ZERO_ACCEL: u32 = 0x004f_f120;
/// `D_00504720`: the 0x10-byte per-fog palette/tail copied into the fog record at `+0x10`.
const DEPTH_FOG_PALETTE: u32 = 0x0050_4720;

/// `gp + 0x123c..0x123c` (`D_004A432C..D_004A4338`): the four default depth-fog words.
const GP_DEFAULT_FOG_NEAR_Z: u32 = 0x123c;
const GP_DEFAULT_FOG_FAR_Z: u32 = 0x1240;
const GP_DEFAULT_FOG_MODE: u32 = 0x1244;
const GP_DEFAULT_FOG_DENSITY: u32 = 0x1248;

/// `cPS2GraphicsMan` fields used here.
const GM_SWAY_DATA: u32 = 0xa4;
const GM_FOG_BASE: u32 = 0x6c64;
#[cfg(all(test, feature = "ee-reference"))]
const GM_FOG_STRIDE: u32 = 0x20;

/// Depth-fog record fields.
const FOG_NEAR_Z: u32 = 0x0;
const FOG_FAR_Z: u32 = 0x4;
const FOG_MODE: u32 = 0x8;
const FOG_DENSITY: u32 = 0xc;
const FOG_PALETTE: u32 = 0x10;

/// `tMdfBlendedMatrix` record and component layout.
const BLENDED_COUNT: u32 = 0x0;
const BLENDED_LIST: u32 = 0x4;
const COMPONENT_STRIDE: u32 = 0x4;
const COMPONENT_WEIGHT: u32 = 0x0;
const COMPONENT_ID: u32 = 0x2;

/// `EmitterDesc` fields used here.
const EMITTER_TIME: u32 = 0x08;
const EMITTER_CURVE_A_C: u32 = 0x10;
const EMITTER_CURVE_B_HOLD: u32 = 0x14;
const EMITTER_CURVE_A_START: u32 = 0x18;
const EMITTER_CURVE_B_START: u32 = 0x1c;
const EMITTER_CURVE_A_SPAN: u32 = 0x20;
const EMITTER_RATE: u32 = 0x4c;
const EMITTER_V70: u32 = 0x70;
const EMITTER_V80: u32 = 0x80;
const EMITTER_V90: u32 = 0x90;
const EMITTER_VA0: u32 = 0xa0;
const EMITTER_COEFF_B0: u32 = 0xb0;
const EMITTER_COEFF_C0: u32 = 0xc0;
const EMITTER_COEFF_D0: u32 = 0xd0;
const EMITTER_ACCEL: u32 = 0xe0;

/// `PS2GraphicsMan_v94`'s old frame and the vector it lends to the sway-matrix query.
const V94_FRAME_BYTES: u32 = 0xb0;
const V94_POS_OFFSET: u32 = 0x40;
const MATRIX_COL3: u32 = 0x30;

/// VU constants.
const ONE_POINT_FIVE_BITS: u32 = 0x3fc0_0000;
const TWO_BITS: u32 = 0x4000_0000;
const THREE_BITS: u32 = 0x4040_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd16u(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
}

#[inline]
fn rd16s(c: &mut Cpu, a: u32) -> i16 {
    c.lh(a) as i16
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

fn vadd(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] + b[i])
}

fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn vmul(a: V4, s: VuF32) -> V4 {
    std::array::from_fn(|i| a[i] * s)
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` accumulation, lane by lane.
fn row_combine(rows: &Mat4, v: V4) -> V4 {
    let acc: V4 = std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        VuF32::madd(acc, rows[2][l], v[2])
    });
    std::array::from_fn(|l| VuF32::madd(acc[l], rows[3][l], v[3]))
}

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|i| row_combine(a, b[i]))
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        rdq(c, at),
        rdq(c, at.wrapping_add(0x10)),
        rdq(c, at.wrapping_add(0x20)),
        rdq(c, at.wrapping_add(0x30)),
    ]
}

fn write_mat(c: &mut Cpu, at: u32, m: Mat4) {
    for (i, row) in m.into_iter().enumerate() {
        wrq(c, at.wrapping_add(0x10 * i as u32), row);
    }
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when `f` unwinds (the old prologue/epilogue).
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn component_weight(c: &mut Cpu, list: u32, idx: u32) -> i32 {
    let at = list
        .wrapping_add(idx.wrapping_mul(COMPONENT_STRIDE))
        .wrapping_add(COMPONENT_WEIGHT);
    rd16s(c, at) as i32
}

fn component_id(c: &mut Cpu, list: u32, idx: u32) -> u16 {
    let at = list
        .wrapping_add(idx.wrapping_mul(COMPONENT_STRIDE))
        .wrapping_add(COMPONENT_ID);
    rd16u(c, at)
}

fn abs_diff(l: i32, r: i32) -> i32 {
    let d = l.wrapping_sub(r);
    if d < 0 {
        d.wrapping_neg()
    } else {
        d
    }
}

// --- PS2GraphicsMan_MatchBlendedMatrix (0x369a78). --------------------------------------------

/// `int PS2GraphicsMan_MatchBlendedMatrix(lhs, rhs, tol0, tol1, tol2)` (0x369a78): do two
/// blended-matrix records name the same matrices with weights within the tolerances? The count
/// and first component id must match; counts 1 and 2 have exact shortcuts; otherwise the second
/// and third ids are compared in order (or swapped) and the weight differences checked against
/// the whole 64-bit tolerance registers.
pub fn ps2_graphics_man_match_blended_matrix(
    c: &mut Cpu,
    lhs: u32,
    rhs: u32,
    tol0: u64,
    tol1: u64,
    tol2: u64,
) -> u32 {
    let count = rd32(c, lhs.wrapping_add(BLENDED_COUNT));
    if count != rd32(c, rhs.wrapping_add(BLENDED_COUNT)) {
        return 0;
    }
    let llist = rd32(c, lhs.wrapping_add(BLENDED_LIST));
    let rlist = rd32(c, rhs.wrapping_add(BLENDED_LIST));
    if component_id(c, llist, 0) != component_id(c, rlist, 0) {
        return 0;
    }
    match count as i32 {
        1 => {
            if component_weight(c, llist, 0) == component_weight(c, rlist, 0) {
                return 1;
            }
        }
        2 => {
            if component_weight(c, llist, 0) == component_weight(c, rlist, 0)
                && component_id(c, llist, 1) == component_id(c, rlist, 1)
                && component_weight(c, llist, 1) == component_weight(c, rlist, 1)
            {
                return 1;
            }
        }
        3 => {}
        _ => return 0,
    }
    let within = |tol: u64, d: i32| !((tol as i64) < (d as i64));
    if component_id(c, llist, 1) == component_id(c, rlist, 1)
        && component_id(c, llist, 2) == component_id(c, rlist, 2)
    {
        let d0 = abs_diff(component_weight(c, llist, 0), component_weight(c, rlist, 0));
        if !within(tol0, d0) {
            return 0;
        }
        let d1 = abs_diff(component_weight(c, llist, 1), component_weight(c, rlist, 1));
        if !within(tol1, d1) {
            return 0;
        }
        let d2 = abs_diff(component_weight(c, llist, 2), component_weight(c, rlist, 2));
        if !within(tol2, d2) {
            return 0;
        }
        return 1;
    }
    if component_id(c, llist, 2) == component_id(c, rlist, 1)
        && component_id(c, llist, 1) == component_id(c, rlist, 2)
    {
        let d0 = abs_diff(component_weight(c, llist, 0), component_weight(c, rlist, 0));
        if !within(tol0, d0) {
            return 0;
        }
        let d1 = abs_diff(component_weight(c, llist, 2), component_weight(c, rlist, 1));
        if !within(tol1, d1) {
            return 0;
        }
        let d2 = abs_diff(component_weight(c, llist, 1), component_weight(c, rlist, 2));
        if !within(tol2, d2) {
            return 0;
        }
        return 1;
    }
    0
}

// --- PS2GraphicsMan_v94 (0x36a2c0). ------------------------------------------------------------

/// `void PS2GraphicsMan_v94(PS2GraphicsMan* self, float* mtx)` (0x36a2c0): when the object's
/// sway-data pointer at `+0xa4` is non-null, copy `mtx`'s third row into the old scratch vector,
/// ask `VfxPlants_GetSwayMatrix` for a sway matrix and store `mtx * sway` back into `mtx`.
/// Returns the old body's whole `v0` (0 on the null path, the callee's whole `v0` otherwise).
pub fn ps2_graphics_man_v94(c: &mut Cpu, this: u32, mtx: u32) -> R<u64> {
    if rd32(c, this.wrapping_add(GM_SWAY_DATA)) == 0 {
        return Ok(0);
    }
    with_frame(c, V94_FRAME_BYTES, |c, frame| -> R<u64> {
        let pos_at = frame.wrapping_add(V94_POS_OFFSET);
        let pos = c.bus.read128(mtx.wrapping_add(MATRIX_COL3));
        c.bus.write128(pos_at, pos);
        let sway = call_full(
            c,
            VFX_PLANTS_GET_SWAY_MATRIX,
            [sx(pos_at) as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let m = read_mat(c, mtx);
        let s = read_mat(c, sway as u32);
        let result = mat_mul(&m, &s);
        write_mat(c, mtx, result);
        Ok(sway)
    })
}

// --- PS2GraphicsMan_EmitDepthFogClutUpload (0x36aa60). ----------------------------------------

/// `void PS2GraphicsMan_EmitDepthFogClutUpload(void*, int x, int y, char*** pp)` (0x36aa60):
/// append the 0xb0-byte depth/fog CLUT-upload packet at `*pp` and advance `*pp` past it. Each
/// store reloads the cursor from `pp`, as the old body does; returns the old body's live `v0`
/// (the sign-extended new cursor).
pub fn ps2_graphics_man_emit_depth_fog_clut_upload(c: &mut Cpu, x: u32, y: u32, pp: u32) -> u32 {
    let cursor = |c: &mut Cpu| rd32(c, pp);
    let p = cursor(c);
    c.bus.write128(p, 0x0000_0000_1000_0006u128);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x10), 0x1000_0000_0000_0004);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x18), 0xe);
    let p = cursor(c);
    c.bus
        .write64(p.wrapping_add(0x20), ((y as u64) << 32) | (0x8000u64 << 33));
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x28), 0x50);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x30), 0);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x38), 0x51);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x40), (0x10u64 << 32) | 0x10);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x48), 0x52);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x50), 0);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x58), 0x53);
    let p = cursor(c);
    c.bus
        .write128(p.wrapping_add(0x60), 0x0800_0000_0000_0040u128);
    let p = cursor(c);
    c.bus
        .write64(p.wrapping_add(0x70), ((x as u64) << 32) | 0x3000_0040);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x78), 0);
    let p = cursor(c);
    c.bus.write128(p.wrapping_add(0x80), 0x1000_0002u128);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x90), 0x1000_0000_0000_0001);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0x98), 0xe);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0xa0), 0);
    let p = cursor(c);
    c.bus.write64(p.wrapping_add(0xa8), 0x3f);
    let old = cursor(c);
    let next = old.wrapping_add(0xb0);
    c.sw(pp, next as u64);
    next
}

/// [`ps2_graphics_man_emit_depth_fog_clut_upload`] on a cursor value: the packet is appended at
/// `cursor` and the cursor past it is returned. The pointer form keeps its per-store reload of
/// `*pp` (a cell that aliases the packet changes what it writes), so it stays a separate body;
/// for a cell outside the packet both write the same bytes.
pub fn ps2_graphics_man_emit_depth_fog_clut_upload_value(
    c: &mut Cpu,
    x: u32,
    y: u32,
    cursor: u32,
) -> u32 {
    let p = cursor;
    c.bus.write128(p, 0x0000_0000_1000_0006u128);
    c.bus.write64(p.wrapping_add(0x10), 0x1000_0000_0000_0004);
    c.bus.write64(p.wrapping_add(0x18), 0xe);
    c.bus
        .write64(p.wrapping_add(0x20), ((y as u64) << 32) | (0x8000u64 << 33));
    c.bus.write64(p.wrapping_add(0x28), 0x50);
    c.bus.write64(p.wrapping_add(0x30), 0);
    c.bus.write64(p.wrapping_add(0x38), 0x51);
    c.bus.write64(p.wrapping_add(0x40), (0x10u64 << 32) | 0x10);
    c.bus.write64(p.wrapping_add(0x48), 0x52);
    c.bus.write64(p.wrapping_add(0x50), 0);
    c.bus.write64(p.wrapping_add(0x58), 0x53);
    c.bus
        .write128(p.wrapping_add(0x60), 0x0800_0000_0000_0040u128);
    c.bus
        .write64(p.wrapping_add(0x70), ((x as u64) << 32) | 0x3000_0040);
    c.bus.write64(p.wrapping_add(0x78), 0);
    c.bus.write128(p.wrapping_add(0x80), 0x1000_0002u128);
    c.bus.write64(p.wrapping_add(0x90), 0x1000_0000_0000_0001);
    c.bus.write64(p.wrapping_add(0x98), 0xe);
    c.bus.write64(p.wrapping_add(0xa0), 0);
    c.bus.write64(p.wrapping_add(0xa8), 0x3f);
    p.wrapping_add(0xb0)
}

// --- PS2GraphicsMan_ResetDepthFogParams (0x36aba0). --------------------------------------------

/// `void PS2GraphicsMan_ResetDepthFogParams(PS2GraphicsMan* man, int index)` (0x36aba0): fill the
/// 0x20-byte depth-fog record at `man + index * 0x20 + 0x6c64` from the four `gp + 0x123c`
/// defaults and the 0x10-byte palette at `0x00504720`.
pub fn ps2_graphics_man_reset_depth_fog_params(c: &mut Cpu, this: u32, index: u32) {
    let gp = c.g[GP][0] as u32;
    let dst = this
        .wrapping_add(index.wrapping_shl(5))
        .wrapping_add(GM_FOG_BASE);
    let near_z = rdf(c, gp.wrapping_add(GP_DEFAULT_FOG_NEAR_Z));
    wrf(c, dst.wrapping_add(FOG_NEAR_Z), near_z);
    let far_z = rdf(c, gp.wrapping_add(GP_DEFAULT_FOG_FAR_Z));
    wrf(c, dst.wrapping_add(FOG_FAR_Z), far_z);
    let mode = rd32(c, gp.wrapping_add(GP_DEFAULT_FOG_MODE));
    wr32(c, dst.wrapping_add(FOG_MODE), mode);
    let density = rdf(c, gp.wrapping_add(GP_DEFAULT_FOG_DENSITY));
    wrf(c, dst.wrapping_add(FOG_DENSITY), density);
    let lo = Addr(DEPTH_FOG_PALETTE).read_u64_unaligned(c);
    let hi = Addr(DEPTH_FOG_PALETTE.wrapping_add(8)).read_u64_unaligned(c);
    Addr(dst.wrapping_add(FOG_PALETTE)).write_u64_unaligned(c, lo);
    Addr(dst.wrapping_add(FOG_PALETTE + 8)).write_u64_unaligned(c, hi);
}

// --- Emitter_SetDescCurveA (0x36ce00). ----------------------------------------------------------

/// `void Emitter_SetDescCurveA(EmitterDesc* d, float a, float b, float c)` (0x36ce00): store the
/// third value, the `b - a` span and `a - 1.5 * c` into the curve descriptor at `+0x10`,
/// `+0x20` and `+0x18`.
pub fn emitter_set_desc_curve_a(c: &mut Cpu, this: u32, a: FpuF32, b: FpuF32, c3: FpuF32) {
    let span = b - a;
    wrf(c, this.wrapping_add(EMITTER_CURVE_A_C), c3);
    let scaled = c3 * FpuF32(ONE_POINT_FIVE_BITS);
    wrf(c, this.wrapping_add(EMITTER_CURVE_A_SPAN), span);
    let start = a - scaled;
    wrf(c, this.wrapping_add(EMITTER_CURVE_A_START), start);
}

// --- Emitter_SetDescCurveB (0x36ce28). ----------------------------------------------------------

/// `void Emitter_SetDescCurveB(Emitter* e, float a, float b)` (0x36ce28): scale the descriptor
/// curve by the emitter's rate (`+0x4c`) and store `+0x14 = (b - a) * s`,
/// `+0x1c = a * s - (b - a) * s`.
pub fn emitter_set_desc_curve_b(c: &mut Cpu, this: u32, a: FpuF32, b: FpuF32) {
    let span = b - a;
    let rate = rdf(c, this.wrapping_add(EMITTER_RATE));
    let a_scaled = a * rate;
    let span_scaled = span * rate;
    let start = a_scaled - span_scaled;
    wrf(c, this.wrapping_add(EMITTER_CURVE_B_HOLD), span_scaled);
    wrf(c, this.wrapping_add(EMITTER_CURVE_B_START), start);
}

// --- Emitter_SetDescPathCoeffs (0x36cef8). ------------------------------------------------------

/// `void Emitter_SetDescPathCoeffs(Emitter* e, const Vec4* a, const Vec4* b, const Vec4* c)`
/// (0x36cef8): store `a - 3 * (b + c)` at `+0xb0`, `2 * b` at `+0xc0` and `2 * c` at `+0xd0`.
pub fn emitter_set_desc_path_coeffs(c: &mut Cpu, this: u32, a: u32, b: u32, cc: u32) {
    let va = rdq(c, a);
    let vb = rdq(c, b);
    let vc = rdq(c, cc);
    let sum = vadd(vb, vc);
    let three_sum = vmul(sum, VuF32(THREE_BITS));
    let coeff_b0 = vsub(va, three_sum);
    let coeff_c0 = vmul(vb, VuF32(TWO_BITS));
    let coeff_d0 = vmul(vc, VuF32(TWO_BITS));
    wrq(c, this.wrapping_add(EMITTER_COEFF_B0), coeff_b0);
    wrq(c, this.wrapping_add(EMITTER_COEFF_C0), coeff_c0);
    wrq(c, this.wrapping_add(EMITTER_COEFF_D0), coeff_d0);
}

// --- Emitter_ResetDescAccel (0x36d008). ---------------------------------------------------------

/// `void Emitter_ResetDescAccel(Emitter* e)` (0x36d008): copy the constant quad at
/// `D_004FF120` into the descriptor's acceleration at `+0xe0`. Returns the old body's live `v0`
/// (the constant source address).
pub fn emitter_reset_desc_accel(c: &mut Cpu, this: u32) -> u32 {
    let q = c.bus.read128(ZERO_ACCEL);
    c.bus.write128(this.wrapping_add(EMITTER_ACCEL), q);
    ZERO_ACCEL
}

// --- Emitter_SetDescPathCoeffsScaled (0x36d1f0). ------------------------------------------------

/// `void Emitter_SetDescPathCoeffsScaled(Emitter* e, const Vec4* a, const Vec4* b,
/// const Vec4* c, const Vec4* d)` (0x36d1f0): store `b/scale` at `+0x80`, `c/scale` at `+0x90`,
/// `d/scale` at `+0xa0` and `a/scale - 1.5 * (v80 + v90 + vA0)` at `+0x70`, with each divide the
/// old VU `DIV` + `MUL` sequence (reciprocal of `e + 0x4c`). Inputs are read at their original
/// points between the stores so aliasing inputs observe the writes.
pub fn emitter_set_desc_path_coeffs_scaled(
    c: &mut Cpu,
    this: u32,
    a: u32,
    b: u32,
    cc: u32,
    d: u32,
) {
    let scale = rd32(c, this.wrapping_add(EMITTER_RATE));
    let inv = VuF32::div(VuF32::ONE, VuF32(scale));
    let vb = vmul(rdq(c, b), inv);
    wrq(c, this.wrapping_add(EMITTER_V80), vb);
    let vc = vmul(rdq(c, cc), inv);
    wrq(c, this.wrapping_add(EMITTER_V90), vc);
    let vd = vmul(rdq(c, d), inv);
    wrq(c, this.wrapping_add(EMITTER_VA0), vd);
    let va = vmul(rdq(c, a), inv);
    let sum80_90 = vadd(
        rdq(c, this.wrapping_add(EMITTER_V80)),
        rdq(c, this.wrapping_add(EMITTER_V90)),
    );
    let sum = vadd(sum80_90, rdq(c, this.wrapping_add(EMITTER_VA0)));
    let scaled_sum = vmul(sum, VuF32(ONE_POINT_FIVE_BITS));
    let v70 = vsub(va, scaled_sum);
    wrq(c, this.wrapping_add(EMITTER_V70), v70);
}

// --- Emitter_SetDescTime (0x36d3d8). ------------------------------------------------------------

/// `void Emitter_SetDescTime(Emitter* e, float time)` (0x36d3d8): store `time * rate` at `+0x8`.
pub fn emitter_set_desc_time(c: &mut Cpu, this: u32, time: FpuF32) {
    let rate = rdf(c, this.wrapping_add(EMITTER_RATE));
    let result = time * rate;
    wrf(c, this.wrapping_add(EMITTER_TIME), result);
}

// --- Emitter_AdvanceDescTime (0x36d3e8). --------------------------------------------------------

/// `void Emitter_AdvanceDescTime(Emitter* e, float dt)` (0x36d3e8): add `dt * rate` to the
/// description time at `+0x8`.
pub fn emitter_advance_desc_time(c: &mut Cpu, this: u32, dt: FpuF32) {
    let rate = rdf(c, this.wrapping_add(EMITTER_RATE));
    let current = rdf(c, this.wrapping_add(EMITTER_TIME));
    let delta = dt * rate;
    let result = current + delta;
    wrf(c, this.wrapping_add(EMITTER_TIME), result);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_match_blended_matrix(c: &mut Cpu) {
    let v = ps2_graphics_man_match_blended_matrix(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_v94(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v94(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_emit_depth_fog_clut_upload(c: &mut Cpu) {
    let v = ps2_graphics_man_emit_depth_fog_clut_upload(c, arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_reset_depth_fog_params(c: &mut Cpu) {
    ps2_graphics_man_reset_depth_fog_params(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_set_desc_curve_a(c: &mut Cpu) {
    emitter_set_desc_curve_a(c, arg(c, 0), farg(c, 0), farg(c, 1), farg(c, 2));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_set_desc_curve_b(c: &mut Cpu) {
    emitter_set_desc_curve_b(c, arg(c, 0), farg(c, 0), farg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_set_desc_path_coeffs(c: &mut Cpu) {
    emitter_set_desc_path_coeffs(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_reset_desc_accel(c: &mut Cpu) {
    let v = emitter_reset_desc_accel(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_set_desc_path_coeffs_scaled(c: &mut Cpu) {
    emitter_set_desc_path_coeffs_scaled(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_set_desc_time(c: &mut Cpu) {
    emitter_set_desc_time(c, arg(c, 0), farg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

fn a_emitter_advance_desc_time(c: &mut Cpu) {
    emitter_advance_desc_time(c, arg(c, 0), farg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_9a78,
        a_ps2_graphics_man_match_blended_matrix,
        "PS2GraphicsMan_MatchBlendedMatrix",
    ),
    (0x0036_a2c0, a_ps2_graphics_man_v94, "PS2GraphicsMan_v94"),
    (
        0x0036_aa60,
        a_ps2_graphics_man_emit_depth_fog_clut_upload,
        "PS2GraphicsMan_EmitDepthFogClutUpload",
    ),
    (
        0x0036_aba0,
        a_ps2_graphics_man_reset_depth_fog_params,
        "PS2GraphicsMan_ResetDepthFogParams",
    ),
    (
        0x0036_ce00,
        a_emitter_set_desc_curve_a,
        "Emitter_SetDescCurveA",
    ),
    (
        0x0036_ce28,
        a_emitter_set_desc_curve_b,
        "Emitter_SetDescCurveB",
    ),
    (
        0x0036_cef8,
        a_emitter_set_desc_path_coeffs,
        "Emitter_SetDescPathCoeffs",
    ),
    (
        0x0036_d008,
        a_emitter_reset_desc_accel,
        "Emitter_ResetDescAccel",
    ),
    (
        0x0036_d1f0,
        a_emitter_set_desc_path_coeffs_scaled,
        "Emitter_SetDescPathCoeffsScaled",
    ),
    (0x0036_d3d8, a_emitter_set_desc_time, "Emitter_SetDescTime"),
    (
        0x0036_d3e8,
        a_emitter_advance_desc_time,
        "Emitter_AdvanceDescTime",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `graphicsman`).
    const GATE: u32 = DATA + 0x37a0;
    const MAGIC: u32 = 0x5e25_000b;
    /// This module's private fixture block, inside `DATA + 0x98_0000 .. DATA + 0x9c_0000`.
    const FIX: u32 = DATA + 0x98_0000;
    const RESULT: u32 = FIX;

    // MatchBlendedMatrix fixture.
    const MATCH_A: u32 = FIX + 0x1000;
    const MATCH_B: u32 = FIX + 0x1020;
    const MATCH_LA: u32 = FIX + 0x2000;
    const MATCH_LB: u32 = FIX + 0x2040;

    // v94 fixture.
    const V94_MTX: u32 = FIX + 0x3000;
    const V94_SWAY: u32 = FIX + 0x3100;
    const V94_THIS: u32 = FIX + 0x3200;
    const V94_RETCELL: u32 = FIX + 0x3300;
    const V94_JOURNAL: u32 = FIX + 0x3310;

    // Depth-fog CLUT packet fixture.
    const CLUT_DST: u32 = FIX + 0x4000;
    const CLUT_PP: u32 = FIX + 0x4200;

    // Depth-fog record fixture (object base; records start at +0x6c64).
    const FOG_SELF: u32 = FIX + 0x8000;

    // Emitter descriptor fixture objects.
    const CURVE_A_DESC: u32 = FIX + 0xf000;
    const CURVE_B_DESC: u32 = FIX + 0xf100;
    const PATH_SELF: u32 = FIX + 0xf200;
    const PATH_A: u32 = FIX + 0xf400;
    const PATH_B: u32 = PATH_A + 0x10;
    const PATH_C: u32 = PATH_A + 0x20;
    const ACCEL_SELF: u32 = FIX + 0xf600;
    const SCALED_SELF: u32 = FIX + 0x10400;
    const SCALED_A: u32 = FIX + 0x10800;
    const SCALED_B: u32 = SCALED_A + 0x10;
    const SCALED_C: u32 = SCALED_A + 0x20;
    const SCALED_D: u32 = SCALED_A + 0x30;
    const TIME_DESC: u32 = FIX + 0x11000;
    const ADVANCE_DESC: u32 = FIX + 0x11100;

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

    fn put_component(c: &mut Cpu, list: u32, idx: u32, weight: i16, id: u16) {
        let at = list.wrapping_add(4 * idx);
        c.bus.write16(at, weight as u16);
        c.bus.write16(at + 2, id);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, 0);
        r
    }

    // --- Gated fake callee. -------------------------------------------------------------------

    fn fake_vfx_plants_get_sway_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_vfx_plants_get_sway_matrix),
                ssx3_ee::s12::f_0038f2a8__generated,
            );
        }
        let pos = c.g[A0][0] as u32;
        for i in 0..4u32 {
            let w = c.bus.read32(pos.wrapping_add(4 * i));
            c.bus.write32(V94_JOURNAL + 4 * i, w);
        }
        c.g[V0][0] = c.bus.read64(V94_RETCELL);
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare_armed(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = prepare(c, seed, entry);
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F2A8),
            fake_vfx_plants_get_sway_matrix,
            prev_cell(fake_vfx_plants_get_sway_matrix),
        );
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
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

    // --- PS2GraphicsMan_MatchBlendedMatrix. ---------------------------------------------------
    // Classes 0..23 cover: count mismatch, first-key mismatch, count-1 equal shortcut, count-2
    // exact shortcut, count-3 same-order within tolerances, same-order tol0/tol1/tol2 excess,
    // swapped ids within tolerances, swapped tol0/tol1/tol2 excess, both id orders mismatched,
    // counts 0/4/negative default fail, count-1 and count-2 inexact fallthrough (match and
    // swapped), count-2 weight mismatch fail, a negative whole-64 tolerance register, and random
    // count-3 fuzz. High pointer halves and whole 64-bit tolerance words vary with the seed.

    pair!(
        old_match_blended_matrix,
        new_match_blended_matrix,
        ssx3_ee::s12::f_00369a78__generated,
        a_ps2_graphics_man_match_blended_matrix
    );

    #[test]
    fn ps2_graphics_man_match_blended_matrix_boundary() {
        const ENTRY: u32 = 0x0036_9a78;
        fakes::boundary_mapped(
            old_match_blended_matrix,
            new_match_blended_matrix,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, FIX + 0x1000, 0x500);
                let class = seed % 24;
                let mut aw = [10i16, 20, 30];
                let mut bw = aw;
                let mut ai = [1u16, 2, 3];
                let mut bi = ai;
                let mut count = 3u32;
                let mut count_b = 3u32;
                let mut tol = [1u64, 1, 1];
                match class {
                    0 => count_b = 2,
                    1 => ai[0] = 9,
                    2 | 16 | 17 => {
                        count = 1;
                        count_b = 1;
                        if class == 16 || class == 17 {
                            aw[0] = 11;
                        }
                        if class == 17 {
                            bi = [1, 3, 2];
                            bw = [10, 30, 20];
                        }
                    }
                    3 | 18 | 19 | 20 => {
                        count = 2;
                        count_b = 2;
                        if class == 18 {
                            aw[0] = 11;
                        }
                        if class == 19 {
                            bi = [1, 3, 2];
                            bw = [10, 30, 20];
                        }
                        if class == 20 {
                            aw[1] = 22;
                        }
                    }
                    4 => {}
                    5 => aw[0] = 12,
                    6 => aw[1] = 22,
                    7 => aw[2] = 32,
                    8 => {
                        ai = [1, 4, 5];
                        bi = [1, 5, 4];
                        bw = [10, 30, 20];
                    }
                    9 => {
                        ai = [1, 4, 5];
                        bi = [1, 5, 4];
                        aw[0] = 12;
                        bw = [10, 30, 20];
                    }
                    10 => {
                        ai = [1, 4, 5];
                        bi = [1, 5, 4];
                        bw = [10, 27, 20];
                    }
                    11 => {
                        ai = [1, 4, 5];
                        bi = [1, 5, 4];
                        bw = [10, 30, 17];
                    }
                    12 => {
                        ai = [1, 2, 3];
                        bi = [1, 4, 5];
                    }
                    13 => {
                        count = 0;
                        count_b = 0;
                    }
                    14 => {
                        count = 4;
                        count_b = 4;
                    }
                    15 => {
                        count = 0x8000_0000;
                        count_b = 0x8000_0000;
                    }
                    21 => tol[0] = u64::MAX,
                    22 => {
                        for i in 0..3 {
                            aw[i] = r.next_u32() as i16;
                            bw[i] = r.next_u32() as i16;
                            ai[i] = (r.next_u32() % 4) as u16;
                            bi[i] = (r.next_u32() % 4) as u16;
                        }
                        tol = [full64(&mut r), full64(&mut r), full64(&mut r)];
                    }
                    23 => {
                        for i in 0..3 {
                            let w = (r.next_u32() % 5) as i16;
                            let id = (r.next_u32() % 4) as u16;
                            aw[i] = w;
                            bw[i] = w;
                            ai[i] = id;
                            bi[i] = id;
                        }
                        tol = [full64(&mut r), full64(&mut r), full64(&mut r)];
                    }
                    _ => {}
                }
                put32(c, MATCH_A, count);
                put32(c, MATCH_A + 4, MATCH_LA);
                put32(c, MATCH_B, count_b);
                put32(c, MATCH_B + 4, MATCH_LB);
                for i in 0..3 {
                    put_component(c, MATCH_LA, i, aw[i as usize], ai[i as usize]);
                    put_component(c, MATCH_LB, i, bw[i as usize], bi[i as usize]);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | MATCH_A as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | MATCH_B as u64;
                c.g[A2][0] = tol[0];
                c.g[A3][0] = tol[1];
                c.g[T0][0] = tol[2];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v94. ------------------------------------------------------------------
    // Branches: sway pointer `/ *this+0xa4` zero (early return v0 = 0) and non-zero (scratch
    // vector copied from mtx row 3, VfxPlants_GetSwayMatrix called with the stack vector, mtx
    // replaced by mtx * sway); the callee's whole 64-bit v0 (with high halves) is returned and
    // the fake journals the 16 bytes it received through a0. Gated fake never unwinds.

    pair!(
        old_ps2_graphics_man_v94,
        new_ps2_graphics_man_v94,
        ssx3_ee::s12::f_0036a2c0__generated,
        a_ps2_graphics_man_v94
    );

    #[test]
    fn ps2_graphics_man_v94_boundary() {
        const ENTRY: u32 = 0x0036_a2c0;
        fakes::boundary(
            old_ps2_graphics_man_v94,
            new_ps2_graphics_man_v94,
            64,
            &|c, seed| {
                let mut r = prepare_armed(c, seed, ENTRY);
                fill(c, &mut r, FIX + 0x3000, 0x400 / 4);
                let has_sway = seed % 4 != 0;
                put32(
                    c,
                    V94_THIS + GM_SWAY_DATA,
                    if has_sway { V94_SWAY } else { 0 },
                );
                let ret = if has_sway {
                    high_bits(&mut r, seed) | V94_SWAY as u64
                } else {
                    0
                };
                put64(c, V94_RETCELL, ret);
                for i in 0..16u32 {
                    put32(c, V94_MTX + 4 * i, r.edge_f32());
                    put32(c, V94_SWAY + 4 * i, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | V94_THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | V94_MTX as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- PS2GraphicsMan_EmitDepthFogClutUpload. -----------------------------------------------
    // Straight-line packet stores; x/y high halves ignored (low 32 shifted into the high half).
    // Every fourth seed aliases the cursor cell to the packet's final `+0xa8` store so the
    // reload-before-each-store order changes both the final `+0xa8` word and the returned v0.

    pair!(
        old_emit_depth_fog_clut_upload,
        new_emit_depth_fog_clut_upload,
        ssx3_ee::s12::f_0036aa60__generated,
        a_ps2_graphics_man_emit_depth_fog_clut_upload
    );

    #[test]
    fn ps2_graphics_man_emit_depth_fog_clut_upload_boundary() {
        const ENTRY: u32 = 0x0036_aa60;
        fakes::boundary_mapped(
            old_emit_depth_fog_clut_upload,
            new_emit_depth_fog_clut_upload,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, FIX + 0x4000, 0x400 / 4);
                let pp = if seed % 4 == 0 {
                    CLUT_DST + 0xa8
                } else {
                    CLUT_PP
                };
                put32(c, pp, CLUT_DST);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = high_bits(&mut r, seed) | pp as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The cursor-value core against the old body, cell outside the packet.
    fn new_emit_depth_fog_clut_upload_value(c: &mut Cpu) {
        let (x, y, pp) = (arg(c, 1), arg(c, 2), arg(c, 3));
        let cursor = c.lw(pp) as u32;
        let next = ps2_graphics_man_emit_depth_fog_clut_upload_value(c, x, y, cursor);
        c.sw(pp, next as u64);
        set_ret(c, next);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn ps2_graphics_man_emit_depth_fog_clut_upload_value_boundary() {
        const ENTRY: u32 = 0x0036_aa60;
        fakes::boundary_mapped(
            old_emit_depth_fog_clut_upload,
            new_emit_depth_fog_clut_upload_value,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, FIX + 0x4000, 0x400 / 4);
                put32(c, CLUT_PP, CLUT_DST);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = high_bits(&mut r, seed) | CLUT_PP as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_ResetDepthFogParams. --------------------------------------------------
    // Branches: none (straight-line record fill). Indices 0..3 and both 4- and 0-offset object
    // bases cover aligned and 8-byte-misaligned destinations for the old `sdl`/`sdr` palette copy;
    // surrounding words are prefilled so over-copy shows. The real `gp+0x123c..0x124b` defaults
    // and the `0x00504720` palette are seeded from the RNG.

    pair_void!(
        old_reset_depth_fog_params,
        new_reset_depth_fog_params,
        ssx3_ee::s12::f_0036aba0__generated,
        a_ps2_graphics_man_reset_depth_fog_params
    );

    #[test]
    fn ps2_graphics_man_reset_depth_fog_params_boundary() {
        const ENTRY: u32 = 0x0036_aba0;
        fakes::boundary_mapped(
            old_reset_depth_fog_params,
            new_reset_depth_fog_params,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let idx = (seed % 4) as u32;
                let misalign = if (seed / 4) % 2 == 0 { 0u32 } else { 4u32 };
                let self_at = FOG_SELF + misalign;
                let dst = self_at
                    .wrapping_add(GM_FOG_BASE)
                    .wrapping_add(idx.wrapping_mul(GM_FOG_STRIDE));
                fill(c, &mut r, dst.wrapping_sub(0x20), 0x80 / 4);
                for (i, off) in [
                    GP_DEFAULT_FOG_NEAR_Z,
                    GP_DEFAULT_FOG_FAR_Z,
                    GP_DEFAULT_FOG_MODE,
                    GP_DEFAULT_FOG_DENSITY,
                ]
                .into_iter()
                .enumerate()
                {
                    let w = if i == 2 { r.next_u32() } else { r.edge_f32() };
                    put32(c, GAME_GP + off, w);
                }
                for i in 0..4u32 {
                    put32(c, DEPTH_FOG_PALETTE + 4 * i, r.next_u32());
                }
                c.g[GP][0] = GAME_GP as u64;
                c.g[A0][0] = high_bits(&mut r, seed) | self_at as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescCurveA. ---------------------------------------------------------------
    // Branches: none (straight-line three float stores with PS2 sub/mul order); a/b/c cover
    // edge floats (zeros, denormals, signs, exponent-255 patterns, small integers/halves).

    pair_void!(
        old_set_desc_curve_a,
        new_set_desc_curve_a,
        ssx3_ee::s12::f_0036ce00__generated,
        a_emitter_set_desc_curve_a
    );

    #[test]
    fn emitter_set_desc_curve_a_boundary() {
        const ENTRY: u32 = 0x0036_ce00;
        fakes::boundary_mapped(
            old_set_desc_curve_a,
            new_set_desc_curve_a,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, CURVE_A_DESC, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | CURVE_A_DESC as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescCurveB. ---------------------------------------------------------------
    // Branches: none (straight-line sub/mul/sub with the descriptor rate at +0x4c); a, b and the
    // rate cover edge floats.

    pair_void!(
        old_set_desc_curve_b,
        new_set_desc_curve_b,
        ssx3_ee::s12::f_0036ce28__generated,
        a_emitter_set_desc_curve_b
    );

    #[test]
    fn emitter_set_desc_curve_b_boundary() {
        const ENTRY: u32 = 0x0036_ce28;
        fakes::boundary_mapped(
            old_set_desc_curve_b,
            new_set_desc_curve_b,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, CURVE_B_DESC, 0x80 / 4);
                put32(c, CURVE_B_DESC + EMITTER_RATE, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | CURVE_B_DESC as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescPathCoeffs. -----------------------------------------------------------
    // Branches: none (four-lane VU add/mul/sub for a - 3*(b+c), 2*b, 2*c); all three input quads
    // carry edge floats and the destination surroundings are prefilled.

    pair_void!(
        old_set_desc_path_coeffs,
        new_set_desc_path_coeffs,
        ssx3_ee::s12::f_0036cef8__generated,
        a_emitter_set_desc_path_coeffs
    );

    #[test]
    fn emitter_set_desc_path_coeffs_boundary() {
        const ENTRY: u32 = 0x0036_cef8;
        fakes::boundary_mapped(
            old_set_desc_path_coeffs,
            new_set_desc_path_coeffs,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, PATH_SELF, 0x120 / 4);
                for i in 0..12u32 {
                    put32(c, PATH_A + 4 * i, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | PATH_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | PATH_A as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PATH_B as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | PATH_C as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_ResetDescAccel. --------------------------------------------------------------
    // Branches: none (16-byte copy from guest `0x004ff120` into `self+0xe0`, live v0 constant).

    pair!(
        old_reset_desc_accel,
        new_reset_desc_accel,
        ssx3_ee::s12::f_0036d008__generated,
        a_emitter_reset_desc_accel
    );

    #[test]
    fn emitter_reset_desc_accel_boundary() {
        const ENTRY: u32 = 0x0036_d008;
        fakes::boundary_mapped(
            old_reset_desc_accel,
            new_reset_desc_accel,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, ACCEL_SELF, 0x120 / 4);
                for i in 0..4u32 {
                    put32(c, ZERO_ACCEL + 4 * i, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | ACCEL_SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescPathCoeffsScaled. -----------------------------------------------------
    // Branches: none. Scales cover 0, denormals, ±1, max finite and edge floats; the last 32
    // seeds alias inputs to `+0x80`/`+0x90` so the original read-before/after-write order for b,
    // c and a changes the outputs (and the final reads of v80/v90/vA0 observe the stores).

    pair_void!(
        old_set_desc_path_coeffs_scaled,
        new_set_desc_path_coeffs_scaled,
        ssx3_ee::s12::f_0036d1f0__generated,
        a_emitter_set_desc_path_coeffs_scaled
    );

    #[test]
    fn emitter_set_desc_path_coeffs_scaled_boundary() {
        const ENTRY: u32 = 0x0036_d1f0;
        fakes::boundary_mapped(
            old_set_desc_path_coeffs_scaled,
            new_set_desc_path_coeffs_scaled,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SCALED_SELF, 0x180 / 4);
                for i in 0..16u32 {
                    put32(c, SCALED_A + 4 * i, r.edge_f32());
                    put32(c, SCALED_SELF + EMITTER_V70 + 4 * i, r.edge_f32());
                }
                let scale = match seed % 8 {
                    0 | 5 => 0u32,
                    1 => 0x0000_0001u32,
                    2 => 0x3f80_0000u32,
                    3 => 0xbf80_0000u32,
                    4 => 0x7f7f_ffffu32,
                    _ => r.edge_f32(),
                };
                put32(c, SCALED_SELF + EMITTER_RATE, scale);
                let (mut pa, mut pb, mut pc) = (SCALED_A, SCALED_B, SCALED_C);
                match (seed / 8) % 4 {
                    1 => pa = SCALED_SELF + EMITTER_V80,
                    2 => {
                        pb = SCALED_SELF + EMITTER_V80;
                        pc = SCALED_SELF + EMITTER_V80;
                    }
                    3 => {
                        pa = SCALED_SELF + EMITTER_V80;
                        pb = SCALED_SELF + EMITTER_V90;
                        pc = SCALED_SELF + EMITTER_V90;
                    }
                    _ => {}
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SCALED_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | pa as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | pb as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | pc as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 7) | SCALED_D as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescTime. -----------------------------------------------------------------
    // Branches: none (straight-line `time * rate` PS2 FPU multiply into `+0x8`); time and rate
    // cover edge floats.

    pair_void!(
        old_set_desc_time,
        new_set_desc_time,
        ssx3_ee::s12::f_0036d3d8__generated,
        a_emitter_set_desc_time
    );

    #[test]
    fn emitter_set_desc_time_boundary() {
        const ENTRY: u32 = 0x0036_d3d8;
        fakes::boundary_mapped(
            old_set_desc_time,
            new_set_desc_time,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, TIME_DESC, 0x80 / 4);
                put32(c, TIME_DESC + EMITTER_RATE, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | TIME_DESC as u64;
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_AdvanceDescTime. -------------------------------------------------------------
    // Branches: none (straight-line `current + dt * rate` with the PS2 mul then add order into
    // `+0x8`); current, dt and rate cover edge floats.

    pair_void!(
        old_advance_desc_time,
        new_advance_desc_time,
        ssx3_ee::s12::f_0036d3e8__generated,
        a_emitter_advance_desc_time
    );

    #[test]
    fn emitter_advance_desc_time_boundary() {
        const ENTRY: u32 = 0x0036_d3e8;
        fakes::boundary_mapped(
            old_advance_desc_time,
            new_advance_desc_time,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, ADVANCE_DESC, 0x80 / 4);
                put32(c, ADVANCE_DESC + EMITTER_RATE, r.edge_f32());
                put32(c, ADVANCE_DESC + EMITTER_TIME, r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | ADVANCE_DESC as u64;
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }
}
