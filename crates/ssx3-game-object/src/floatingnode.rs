//! `floatingnode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-floatingnode-1`): the floating modifier's bound-box helpers, its damped
//! tilt step, its replay-frame serialiser, the animation-matrix builder, the contact force and
//! the intersect-info contribution.
//!
//! The floating node, its instance, model, part matrices, bound box and the transform matrices
//! stay in guest RAM where the register-level code still reads them, through the named offsets
//! below. Calls into code that is still register-level go through `call_full` by address with
//! whole 64-bit argument lanes (same-unit calls included, so the call logs match the generated
//! bodies').
//!
//! `Floating_v15` is plain scalar FPU arithmetic on [`FpuF32`] in the old operation order (no
//! guest calls). `Floating_BuildMatrices` folds the three `Math_SinCos` calls into the same
//! pure PS2 sin/cos core as `ssx3_game_util::math_sincos` (mirrored here because this crate does
//! not depend on `ssx3-game-util`); its matrices are multiplied with the VU0 MAC operation
//! order on [`VuF32`]. The two VU0 matrix/vector bodies (`applyForce` and
//! `updateIntersectInfo`) use the same lane arithmetic; the old VU0 register leftovers are not
//! reproduced (no consumer is known, the boundary oracle compares RAM and calls). The two
//! scratch frames (`Floating_v49`'s bound-box pair and `Floating_save`'s four-byte flag) are
//! filled by typed code and lent to one call each (accepted Rule 4 bridge).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from those
//! two scratch buffers), the old VU0 register/VF/ACC leftovers, the FPU register leftovers,
//! event delivery in the `BuildMatrices` loop (the 60 Hz boundary fixtures never make an event
//! due), and the stale argument registers left for callees that do not read them. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete` (0x317e50).
const DELETE: u32 = 0x0031_7e50;
/// `EA_MemAllocNamed(size, name, flags, 0)` (0x317d70).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `WorldObj_GetBoundBox(self, box, box_end)` (0x350570).
const WORLD_OBJ_GET_BOUND_BOX: u32 = 0x0035_0570;
/// `ModObj_v49(self)` (0x3567e0).
const MOD_OBJ_V49: u32 = 0x0035_67e0;
/// `World_GetNash()` (0x2d1be0).
const WORLD_GET_NASH: u32 = 0x002d_1be0;
/// `SpatialHash_Update(key, 0, id, box, old)` (0x3291e0).
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
/// `Floating_FreeBoundBox(this)` (0x34ef08, same unit; called by address).
const FLOATING_FREE_BOUND_BOX: u32 = 0x0034_ef08;
/// `ModObj_Save(this, stream)` (0x356b30).
const MOD_OBJ_SAVE: u32 = 0x0035_6b30;
/// `cMoveNode::updateIntersectInfo(this, intInfo)` (0x356ae0; generated name `ModObj_v42`).
const BASE_UPDATE_INTERSECT_INFO: u32 = 0x0035_6ae0;

// --- Guest layouts. ----------------------------------------------------------------------------

/// A `cFloatingNode`: the v-table, the bound box pointer, the flags halfword, the instance,
/// the tilt state (`self + 0x2c`, fields reached at +0x28/+0x38 -> `self + 0x54`/`0x64`), the
/// floating field `f50`, the force accumulator `f44`, the torque fields `f60`/`f70` and the
/// matrix cache.
const NODE_VTABLE: u32 = 0x0c;
const NODE_FLAGS: u32 = 0x12;
const NODE_INSTANCE: u32 = 0x18;
const NODE_BOX: u32 = 0x78;
const NODE_F50: u32 = 0x50;
const NODE_F44: u32 = 0x44;
const NODE_F60: u32 = 0x60;
const NODE_F70: u32 = 0x70;
/// The v-table slot 24 (`getRootTransform()`): signed halfword `this` delta, then the method.
const VT_GET_ROOT_TRANSFORM: u32 = 24 * 8;

/// The tilt state fields (`self + 0x2c` is its base): `pos`/`vel`/spring terms at the offsets the
/// old body reads and writes directly from `self`.
const TILT_K: u32 = 0x2c;
const TILT_DAMP2: u32 = 0x30;
const TILT_F34: u32 = 0x34;
const TILT_IN1: u32 = 0x38;
const TILT_DAMP: u32 = 0x3c;
const TILT_GAIN: u32 = 0x40;
const TILT_IN2: u32 = 0x44;
const TILT_IN3: u32 = 0x48;
const TILT_REST1: u32 = 0x4c;
const TILT_POS1: u32 = 0x50;
const TILT_POS2: u32 = 0x54;
const TILT_VEL2: u32 = 0x5c;
const TILT_K2: u32 = 0x60;
const TILT_POS3: u32 = 0x64;
const TILT_VEL3: u32 = 0x6c;
const TILT_POS4: u32 = 0x70;

/// The instance (`self + 0x18`): the model pointer at +0x80, the scale at +0x84.
const INST_MODEL: u32 = 0x80;
const INST_SCALE: u32 = 0x84;

/// The model: the part count at +4, the sample/part entry array pointer at +8. Each entry is
/// 0x10 bytes: the parent index at +0 (0xffffffff means root), the part-matrix pointer at +0xc.
const MODEL_COUNT: u32 = 4;
const MODEL_ENTRIES: u32 = 8;
const ENTRY_STRIDE: u32 = 0x10;
const ENTRY_INDEX: u32 = 0x0;
const ENTRY_PART: u32 = 0xc;
const MATRIX_BYTES: u32 = 0x40;
const MATRIX_ROW: u32 = 0x10;

/// The frame counter object (`gp + 0x2a74`): the frame delta integer at +0x10.
const GP_FRAME_COUNTER: u32 = 0x2a74;
const FRAME_DELTA: u32 = 0x10;
/// The `.lit4` clamp limits (+-80 degrees) at `gp - 0x2a98` and `gp - 0x2a94`.
const GP_CLAMP_HIGH: u32 = 0x2a98;
const GP_CLAMP_LOW: u32 = 0x2a94;
/// The static transform axes read by `applyForce` and `updateIntersectInfo`: X at 0x4ff140,
/// Y at 0x4ff150.
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Y: u32 = 0x004f_f150;
/// `tIntersectInfo` fields: the contact point (`+0`), the force dot source (`+0x10`), the two
/// accumulated vectors (`+0x20`, `+0x30`).
const INFO_POINT: u32 = 0x00;
const INFO_FORCE_AXIS: u32 = 0x10;
const INFO_VEL_ACC: u32 = 0x20;
const INFO_ANG_ACC: u32 = 0x30;
/// The bound-box record (0x20 bytes: `min`, `max`) and the instance bounds it is built from
/// (`+0x60`..`+0x74`).
const BOX_MAX: u32 = 0x10;
const BOX_BYTES: u32 = 0x20;
const INST_MIN: u32 = 0x60;
const INST_MAX: u32 = 0x6c;
/// The serialiser's v-table slot: signed halfword delta at +8, method at +0xc.
const STREAM_VTABLE_DELTA: u32 = 0x08;
const STREAM_VTABLE_FN: u32 = 0x0c;
/// `Floating_Save`'s 0x48-byte replay block starts at `self + 0x2c`.
const SAVE_BLOCK: u32 = 0x2c;
const SAVE_BLOCK_LEN: u32 = 0x48;
/// The allocation name/flags and the 0x30-byte box size.
const BOX_ALLOC_SIZE: u64 = 0x30;
const BOX_ALLOC_NAME: u64 = 0x0048_e890;
const BOX_ALLOC_FLAGS: u64 = 0x2000_0000;

/// The pure `Math_SinCos` core constants (the same as `ssx3_game_util::math_sincos`).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq` / `sqc2`: the low four address bits are ignored).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four rows of the matrix at `mat`.
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(MATRIX_ROW)),
        rdq(c, mat.wrapping_add(2 * MATRIX_ROW)),
        rdq(c, mat.wrapping_add(3 * MATRIX_ROW)),
    ]
}

/// The rows `rows` weighted by the four lanes of `v`, lane by lane: the old VU0 `mula` /
/// `madda` / `madda` / `madd` sequence (`row_combine(rows, v)[l]`).
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// The VU0 `oc604_mat4_columns` product: `result[k] = row_combine(a, b[k])` (the old asm's
/// `d = b * a`).
fn vu_mul(a: [V4; 4], b: [V4; 4]) -> [V4; 4] {
    std::array::from_fn(|k| row_combine(a, b[k]))
}

/// `a - b` lane by lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// The VU0 cross product `a x b`, w lane zero (`opmula`/`opmsub` + `vsub.w`).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The old `oc604_axis_pass` dot product of `a` and `b`, plus its lane-wise product `a * b`.
fn vdot_parts(a: V4, b: V4) -> (VuF32, V4) {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let dot = VuF32::madd(acc, VuF32::ONE, p[3]);
    (dot, p)
}

/// The old `oc604_axis_pass` dot product alone.
fn vdot(a: V4, b: V4) -> VuF32 {
    vdot_parts(a, b).0
}

/// The pure `Math_SinCos` core (the same operation order as `Math_SinCos`'s typed owner).
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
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

/// The clamp helper of `Floating_v15`: `if low <= x { min(x, high) } else { low }`.
fn clamp_fpu(x: FpuF32, low: FpuF32, high: FpuF32) -> FpuF32 {
    if low.le(x) {
        x.min(high)
    } else {
        low
    }
}

// --- Floating_FreeBoundBox. --------------------------------------------------------------------

/// `void Floating_FreeBoundBox(Floating* self)` (0x34ef08): delete the bounding box at `+0x78`
/// and clear the pointer; the pointer is the sign-extended word the old `lw` left.
pub fn floating_free_bound_box(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let box_ptr = c.lw(this_lo.wrapping_add(NODE_BOX));
    if box_ptr != 0 {
        call_full(c, DELETE, [box_ptr, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this_lo.wrapping_add(NODE_BOX), 0);
    }
    Ok(())
}

// --- Floating_v49. -----------------------------------------------------------------------------

/// `void Floating_v49(Floating* self)` (0x34f048): refresh the bound box from the instance's
/// min/max and notify the spatial hash, or run the base update when there is no box info.
pub fn floating_v49(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    with_frame(c, 0x80, |c, frame| {
        let info_full = c.lw(this_lo.wrapping_add(NODE_BOX));
        if info_full == 0 {
            call_full(c, MOD_OBJ_V49, [this, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
        let info = info_full as u32;
        let old_min = rdq(c, info);
        let inst1_full = c.lw(this_lo.wrapping_add(NODE_INSTANCE));
        let old_max = rdq(c, info.wrapping_add(BOX_MAX));
        let inst1 = inst1_full as u32;
        wrq(c, frame.wrapping_add(0x20), old_min);
        wrq(c, frame.wrapping_add(0x30), old_max);
        let min = [
            VuF32(rd32(c, inst1.wrapping_add(INST_MIN))),
            VuF32(rd32(c, inst1.wrapping_add(INST_MIN + 4))),
            VuF32(rd32(c, inst1.wrapping_add(INST_MIN + 8))),
            VuF32(FpuF32::ONE.0),
        ];
        wrq(c, frame, min);
        let max = [
            VuF32(rd32(c, inst1.wrapping_add(INST_MAX))),
            VuF32(rd32(c, inst1.wrapping_add(INST_MAX + 4))),
            VuF32(rd32(c, inst1.wrapping_add(INST_MAX + 8))),
            VuF32(FpuF32::ONE.0),
        ];
        wrq(c, frame.wrapping_add(BOX_MAX), max);
        wrq(c, info, min);
        wrq(c, info.wrapping_add(BOX_MAX), max);
        let inst2_full = c.lw(this_lo.wrapping_add(NODE_INSTANCE));
        // `World_GetNash` takes no arguments (it reads its singleton from `gp`); the old body
        // calls it with whatever `lq` left in `a0`/`a1` from the scratch quad.
        let base = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [
                base,
                0,
                inst2_full,
                sx(frame),
                sx(frame.wrapping_add(0x20)),
                0,
                0,
                0,
            ],
        )?;
        call_full(c, FLOATING_FREE_BOUND_BOX, [this, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- Floating_v15. -----------------------------------------------------------------------------

/// `int Floating_v15(Floating* self)` (0x34f930): one step of the three-axis damped spring of
/// `sFloatTilt`, clamp the two lean angles to +-80 degrees, clear the inputs and set flag bit
/// 0; returns 1. All arithmetic keeps the old scalar FPU operation order.
pub fn floating_v15(c: &mut Cpu, this: u32) -> u32 {
    let m50 = rdf(c, this.wrapping_add(TILT_POS1));
    let f2 = -rdf(c, this.wrapping_add(TILT_K));
    let f0 = rdf(c, this.wrapping_add(TILT_REST1));
    let f1 = -rdf(c, this.wrapping_add(TILT_IN1));
    let f0 = m50 - f0;
    let f13 = rdf(c, this.wrapping_add(TILT_POS3));
    let f12 = rdf(c, this.wrapping_add(TILT_POS2));
    let f7 = rdf(c, this.wrapping_add(TILT_GAIN));
    let f3 = rdf(c, this.wrapping_add(TILT_K2));
    let f2 = f2 * f0;
    let f5 = f1 * f13;
    let f4 = rdf(c, this.wrapping_add(TILT_DAMP));
    let frame = c.lw((c.g[GP][0] as u32).wrapping_add(GP_FRAME_COUNTER));
    let f3 = f7 * f3;
    let f9 = rdf(c, this.wrapping_add(TILT_IN2));
    let f1 = f1 * f12;
    let f0 = rdf(c, this.wrapping_add(TILT_POS4));
    let f4 = -f4;
    let f8 = rdf(c, this.wrapping_add(TILT_F34));
    let dt = FpuF32::from_i32(rd32(c, (frame as u32).wrapping_add(FRAME_DELTA)) as i32);
    let f6 = rdf(c, this.wrapping_add(TILT_DAMP2));
    let f7 = f7 * f0;
    let f11 = rdf(c, this.wrapping_add(TILT_VEL3));
    let f8 = f8 * f9;
    let f6 = -f6;
    let f9 = rdf(c, this.wrapping_add(TILT_IN3));
    let f10 = rdf(c, this.wrapping_add(TILT_VEL2));
    let f1 = f1 + f3;
    let inv_dt = FpuF32::ONE.div(dt);
    let f3 = f4 * f11;
    let f4 = f4 * f10;
    let f2 = f2 + f8;
    let f5 = f5 + f7;
    let clamp_high = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_CLAMP_HIGH));
    let f6 = f6 * f9;
    let clamp_low = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_CLAMP_LOW));
    let f1 = f1 + f4;
    let f5 = f5 + f3;
    let f2 = f2 + f6;
    let f9_dt = f9 * inv_dt;
    let f10_dt = f10 * inv_dt;
    let f2_dt = f2 * inv_dt;
    let f5_dt = f5 * inv_dt;
    let f1_dt = f1 * inv_dt;
    let f0_dt = f11 * inv_dt;
    let m50n = m50 + f9_dt;
    let m48n = f9 + f2_dt;
    let m64n = f13 + f0_dt;
    let m54n = f12 + f10_dt;
    wrf(c, this.wrapping_add(TILT_POS1), m50n);
    let m5cn = f10 + f1_dt;
    wrf(c, this.wrapping_add(TILT_IN3), m48n);
    let m6cn = f11 + f5_dt;
    wrf(c, this.wrapping_add(TILT_POS3), m64n);
    wrf(c, this.wrapping_add(TILT_POS2), m54n);
    wrf(c, this.wrapping_add(TILT_VEL2), m5cn);
    wrf(c, this.wrapping_add(TILT_VEL3), m6cn);
    let clamped2 = clamp_fpu(rdf(c, this.wrapping_add(TILT_POS2)), clamp_low, clamp_high);
    wrf(c, this.wrapping_add(TILT_POS2), clamped2);
    let clamped3 = clamp_fpu(rdf(c, this.wrapping_add(TILT_POS3)), clamp_low, clamp_high);
    let flags = c.lhu(this.wrapping_add(NODE_FLAGS)) | 1;
    wrf(c, this.wrapping_add(TILT_POS3), clamped3);
    c.sw(this.wrapping_add(TILT_IN2), 0);
    c.sh(this.wrapping_add(NODE_FLAGS), flags);
    c.sw(this.wrapping_add(TILT_K2), 0);
    c.sw(this.wrapping_add(TILT_POS4), 0);
    1
}

// --- Floating_Save. ---------------------------------------------------------------------------

/// `void Floating_Save(Floating* self, Stream* stream)` (0x34fa88): save the modifier base,
/// write a 4-byte flag (`self + 0x78 != 0`) into a scratch frame word and pass it to the
/// stream's virtual `Write(this, src, size)` slot, then the 0x48-byte block at `self + 0x2c`.
/// Both slot reads are fresh (the first `Write` may change the stream's v-table).
pub fn floating_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let this_lo = this as u32;
    let stream_lo = stream as u32;
    with_frame(c, 0x40, |c, frame| {
        call_full(c, MOD_OBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])?;
        let vt = c.lw(stream_lo) as u32;
        let has = (0u64 < c.lw(this_lo.wrapping_add(NODE_BOX))) as u64;
        let delta = c.lh(vt.wrapping_add(STREAM_VTABLE_DELTA));
        let target_full = c.lw(vt.wrapping_add(STREAM_VTABLE_FN));
        let a0 = sx(stream_lo.wrapping_add(delta as u32));
        c.sw(frame, has);
        call_full(
            c,
            target_full as u32,
            [a0, sx(frame), 4, target_full, 0, 0, 0, 0],
        )?;
        let vt = c.lw(stream_lo) as u32;
        let delta = c.lh(vt.wrapping_add(STREAM_VTABLE_DELTA));
        let target_full2 = c.lw(vt.wrapping_add(STREAM_VTABLE_FN));
        let a0 = sx(stream_lo.wrapping_add(delta as u32));
        call_full(
            c,
            target_full2 as u32,
            [
                a0,
                sx(this_lo.wrapping_add(SAVE_BLOCK)),
                SAVE_BLOCK_LEN as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })
}

// --- Floating_AllocBoundBox. -------------------------------------------------------------------

/// `void Floating_AllocBoundBox(Floating* self)` (0x34eeb8): allocate the 0x30-byte bound box
/// into `self + 0x78`, then fill it with `WorldObj_GetBoundBox(self, box, box + 0x20)`.
pub fn floating_alloc_bound_box(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let box_ptr = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            BOX_ALLOC_SIZE,
            BOX_ALLOC_NAME,
            BOX_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this_lo.wrapping_add(NODE_BOX), box_ptr);
    call_full(
        c,
        WORLD_OBJ_GET_BOUND_BOX,
        [
            this,
            box_ptr,
            sx((box_ptr as u32).wrapping_add(BOX_BYTES)),
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Floating_BuildMatrices. -------------------------------------------------------------------

/// Scale the translation row `row` by the instance scale `scale` (the old scalar FPU `mul_s`
/// with the 1.0f fourth lane).
fn scale_translation(row: V4, scale: FpuF32) -> V4 {
    [
        VuF32((FpuF32(row[0].0) * scale).0),
        VuF32((FpuF32(row[1].0) * scale).0),
        VuF32((FpuF32(row[2].0) * scale).0),
        VuF32((FpuF32(row[3].0) * FpuF32::ONE).0),
    ]
}

fn write_matrix(c: &mut Cpu, base: u32, rows: [V4; 4]) {
    for (k, row) in rows.into_iter().enumerate() {
        wrq(c, base.wrapping_add(MATRIX_ROW * k as u32), row);
    }
}

/// `void Floating_BuildMatrices(Floating* self, const Matrix* world, Matrix* out)`
/// (0x34f120): build the tilt rotation matrix `M` from the two angles and the world's
/// translation, then for each model sample either `part * out[parent]` (a real parent index)
/// or `part * (M * world)` (the root, index -1); clears flag bit 0 and leaves the new flags
/// halfword in `v0`. The three `Math_SinCos` calls are folded into the pure PS2 core.
pub fn floating_node_build_matrices(c: &mut Cpu, this: u64, world: u64, out: u64) -> R<u64> {
    let this_lo = this as u32;
    let world_lo = world as u32;
    let out_lo = out as u32;
    let root_row3 = rdq(c, world_lo.wrapping_add(3 * MATRIX_ROW));
    let f50 = rdf(c, this_lo.wrapping_add(NODE_F50));
    let r0 = rdf(c, this_lo.wrapping_add(TILT_POS2));
    let trans_z = f50 - FpuF32(root_row3[2].0);
    let r1 = rdf(c, this_lo.wrapping_add(TILT_POS3));
    let (sx, cx) = sin_cos(r0);
    let (sy, cy) = sin_cos(r1);
    let (sz, cz) = sin_cos(FpuF32::ZERO);
    let sxsy = sx * sy;
    let cxsy = cx * sy;
    let cxsz = cx * sz;
    let neg_sx = -sx;
    let neg_cy = -cy;
    let sxsy_sz = sxsy * sz;
    let cxsy_cz = cxsy * cz;
    let cxsz_sy = cxsz * sy;
    let sx_cz = sx * cz;
    let r0x = cy * cz;
    let r0y = neg_cy * sz;
    let r1x = (sxsy * cz) + cxsz;
    let r1y = (cx * cz) - sxsy_sz;
    let r1z = neg_sx * cy;
    let r2x = (sx * sz) - cxsy_cz;
    let r2y = cxsz_sy + sx_cz;
    let r2z = cx * cy;
    let lane = |v: FpuF32| VuF32(v.0);
    let m_rows: [V4; 4] = [
        [lane(r0x), lane(r0y), lane(sy), VuF32::ZERO],
        [lane(r1x), lane(r1y), lane(r1z), VuF32::ZERO],
        [lane(r2x), lane(r2y), lane(r2z), VuF32::ZERO],
        [VuF32::ZERO, VuF32::ZERO, lane(trans_z), lane(FpuF32::ONE)],
    ];

    let inst = c.lw(this_lo.wrapping_add(NODE_INSTANCE)) as u32;
    let model = c.lw(inst.wrapping_add(INST_MODEL)) as u32;
    let scale = rdf(c, inst.wrapping_add(INST_SCALE));
    let mut entries = c.lw(model.wrapping_add(MODEL_ENTRIES)) as u32;
    let count = c.lw(model.wrapping_add(MODEL_COUNT)) as i64;
    let mut t0 = out_lo;
    let mut t1 = out_lo;
    let mut t7: u32 = 0;
    if count > 0 {
        loop {
            let idx = c.lw(entries.wrapping_add(ENTRY_INDEX));
            let skip_root = idx == u64::MAX;
            let shifted = (idx as u32) << 6;
            let count_now;
            if !skip_root {
                let part_ptr = c.lw(entries.wrapping_add(ENTRY_PART)) as u32;
                let part = rows_at(c, part_ptr);
                let local = [part[0], part[1], part[2], scale_translation(part[3], scale)];
                let parent = rows_at(c, out_lo.wrapping_add(shifted));
                let product = vu_mul(parent, local);
                write_matrix(c, t0, product);
                count_now = c.lw(model.wrapping_add(MODEL_COUNT)) as i64;
            } else {
                let root = rows_at(c, world_lo);
                let tt = vu_mul(root, m_rows);
                let part_ptr = c.lw(entries.wrapping_add(ENTRY_PART)) as u32;
                let part = rows_at(c, part_ptr);
                let local = [part[0], part[1], part[2], scale_translation(part[3], scale)];
                let product = vu_mul(tt, local);
                write_matrix(c, t1, product);
                count_now = c.lw(model.wrapping_add(MODEL_COUNT)) as i64;
            }
            t7 = t7.wrapping_add(1);
            t1 = t1.wrapping_add(MATRIX_BYTES);
            t0 = t0.wrapping_add(MATRIX_BYTES);
            let more = ((t7 as i32) as i64) < count_now;
            entries = entries.wrapping_add(ENTRY_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0034_f2c0);
            }
        }
    }
    let flags = (c.lhu(this_lo.wrapping_add(NODE_FLAGS)) & 0xfffe) as u64;
    c.sh(this_lo.wrapping_add(NODE_FLAGS), flags);
    Ok(flags)
}

// --- cFloatingNode::applyForce. ----------------------------------------------------------------

/// `void cFloatingNode::applyForce(const tIntersectInfo&, const t4Vector&)` (0x34f600): call
/// the node's slot-24 `getRootTransform()`, take the arm from the contact point to the
/// transform's translation row, rotate the two static axes by that transform and add the
/// force dot product / torques to `f44`, `f60` and `f70`.
pub fn floating_node_apply_force(c: &mut Cpu, this: u64, int_info: u64, force: u64) -> R<()> {
    let this_lo = this as u32;
    let info = int_info as u32;
    let force_lo = force as u32;
    let vtable = c.lw(this_lo.wrapping_add(NODE_VTABLE));
    let slot = VSlot::read(c, vtable, VT_GET_ROOT_TRANSFORM);
    let adjusted = sx(this_lo.wrapping_add(slot.delta as u32));
    let m = call_full(c, slot.func as u32, [adjusted, 0, 0, 0, 0, 0, 0, 0])?;
    let m_lo = m as u32;
    let pos = rdq(c, m_lo.wrapping_add(3 * MATRIX_ROW));
    let a0vec = rdq(c, info.wrapping_add(INFO_POINT));
    let d = vsub(a0vec, pos);
    let axis_x = rdq(c, AXIS_X);
    let m_rows = rows_at(c, m_lo);
    let u = row_combine(m_rows, axis_x);
    let axis_y = rdq(c, AXIS_Y);
    let m_rows = rows_at(c, m_lo);
    let v = row_combine(m_rows, axis_y);
    let f44 = FpuF32(rd32(c, this_lo.wrapping_add(NODE_F44)));
    let force1 = rdq(c, force_lo);
    let info_axis = rdq(c, info.wrapping_add(INFO_FORCE_AXIS));
    let dot_force = vdot(force1, info_axis);
    wrf(c, this_lo.wrapping_add(NODE_F44), f44 + FpuF32(dot_force.0));
    let force2 = rdq(c, force_lo);
    let cvec = vcross(force2, d);
    let f60 = FpuF32(rd32(c, this_lo.wrapping_add(NODE_F60)));
    let dot_u = vdot(cvec, u);
    wrf(c, this_lo.wrapping_add(NODE_F60), f60 + FpuF32(dot_u.0));
    let f70 = FpuF32(rd32(c, this_lo.wrapping_add(NODE_F70)));
    let dot_v = vdot(cvec, v);
    wrf(c, this_lo.wrapping_add(NODE_F70), f70 + FpuF32(dot_v.0));
    Ok(())
}

// --- cFloatingNode::updateIntersectInfo. -------------------------------------------------------

/// `void cFloatingNode::updateIntersectInfo(tIntersectInfo&)` (0x34f790): run the base
/// `cMoveNode::updateIntersectInfo`, then add the node's arm, angular velocity (the two
/// transformed axes scaled by `WX`/`WY`), linear velocity (`Vel`) and `arm x angVel` to
/// `intInfo[2]` and `intInfo[3]`.
pub fn floating_node_update_intersect_info(c: &mut Cpu, this: u64, int_info: u64) -> R<()> {
    let this_lo = this as u32;
    let info = int_info as u32;
    call_full(
        c,
        BASE_UPDATE_INTERSECT_INFO,
        [this, int_info, 0, 0, 0, 0, 0, 0],
    )?;
    let vtable = c.lw(this_lo.wrapping_add(NODE_VTABLE));
    let slot = VSlot::read(c, vtable, VT_GET_ROOT_TRANSFORM);
    let adjusted = sx(this_lo.wrapping_add(slot.delta as u32));
    let m = call_full(c, slot.func as u32, [adjusted, 0, 0, 0, 0, 0, 0, 0])?;
    let m_lo = m as u32;
    let pos = rdq(c, m_lo.wrapping_add(3 * MATRIX_ROW));
    let a0vec = rdq(c, info.wrapping_add(INFO_POINT));
    let arm = vsub(a0vec, pos);
    let axis_x = rdq(c, AXIS_X);
    let m_rows = rows_at(c, m_lo);
    let axis_x = row_combine(m_rows, axis_x);
    let axis_y = rdq(c, AXIS_Y);
    let m_rows = rows_at(c, m_lo);
    let axis_y = row_combine(m_rows, axis_y);
    let wx = VuF32(rd32(c, this_lo.wrapping_add(0x5c)));
    let x_scaled = [
        axis_x[0] * wx,
        axis_x[1] * wx,
        axis_x[2] * wx,
        axis_x[3] * wx,
    ];
    let wy = VuF32(rd32(c, this_lo.wrapping_add(0x6c)));
    let y_scaled = [
        axis_y[0] * wy,
        axis_y[1] * wy,
        axis_y[2] * wy,
        axis_y[3] * wy,
    ];
    let ang_vel = [
        x_scaled[0] + y_scaled[0],
        x_scaled[1] + y_scaled[1],
        x_scaled[2] + y_scaled[2],
        x_scaled[3] + y_scaled[3],
    ];
    let vel = VuF32(rd32(c, this_lo.wrapping_add(0x48)));
    let vel_vec = [VuF32::ZERO, VuF32::ZERO, vel, VuF32::ZERO];
    let cross = vcross(arm, ang_vel);
    let total = [
        vel_vec[0] + cross[0],
        vel_vec[1] + cross[1],
        vel_vec[2] + cross[2],
        vel_vec[3] + cross[3],
    ];
    let old_vel = rdq(c, info.wrapping_add(INFO_VEL_ACC));
    let new_vel = [
        old_vel[0] + total[0],
        old_vel[1] + total[1],
        old_vel[2] + total[2],
        old_vel[3] + total[3],
    ];
    wrq(c, info.wrapping_add(INFO_VEL_ACC), new_vel);
    let old_ang = rdq(c, info.wrapping_add(INFO_ANG_ACC));
    let new_ang = [
        old_ang[0] + ang_vel[0],
        old_ang[1] + ang_vel[1],
        old_ang[2] + ang_vel[2],
        old_ang[3] + ang_vel[3],
    ];
    wrq(c, info.wrapping_add(INFO_ANG_ACC), new_ang);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_floating_free_bound_box(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_free_bound_box(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_floating_v49(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_v49(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_floating_v15(c: &mut Cpu) {
    let v = floating_v15(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_floating_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_floating_alloc_bound_box(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_alloc_bound_box(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_floating_node_build_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_node_build_matrices(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_floating_node_apply_force(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_node_apply_force(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_floating_node_update_intersect_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_node_update_intersect_info(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_ef08,
        a_floating_free_bound_box,
        "Floating_FreeBoundBox",
    ),
    (0x0034_f048, a_floating_v49, "Floating_v49"),
    (0x0034_f930, a_floating_v15, "Floating_v15"),
    (0x0034_fa88, a_floating_save, "Floating_Save"),
    (
        0x0034_eeb8,
        a_floating_alloc_bound_box,
        "Floating_AllocBoundBox",
    ),
    (
        0x0034_f120,
        a_floating_node_build_matrices,
        "Floating_BuildMatrices",
    ),
    (
        0x0034_f600,
        a_floating_node_apply_force,
        "cFloatingNode_applyForce",
    ),
    (
        0x0034_f790,
        a_floating_node_update_intersect_info,
        "cFloatingNode_updateIntersectInfo",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `floatingnode`).
    const GATE: u32 = DATA + 0x2c50;
    const MAGIC: u32 = 0x5e22_0016;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;

    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_BBOX_RET: u32 = 0x08;
    const CFG_DELETE_RET: u32 = 0x10;
    const CFG_NASH_RET: u32 = 0x18;
    const CFG_SHUPDATE_RET: u32 = 0x20;
    const CFG_FREEBOX_RET: u32 = 0x28;
    const CFG_MODSAVE_RET: u32 = 0x30;
    const CFG_MODSAVE_HAS: u32 = 0x38;
    const CFG_MODV49_RET: u32 = 0x40;
    const CFG_BASE_RET: u32 = 0x48;
    const CFG_GETMAT_RET: u32 = 0x50;
    const CFG_MUT_ADDR: u32 = 0x58;
    const CFG_MUT_VAL: u32 = 0x5c;
    const CFG_WRITE_RET: u32 = 0x60;
    const CFG_STREAM_PTR: u32 = 0x68;
    const CFG_STREAM_NEW_VT: u32 = 0x6c;

    const SIN_COS_ADDR: u32 = 0x0031_be50;
    const GET_ROOT_TRANSFORM: u32 = 0x0035_6078;
    const REPLAY_STREAM_WRITE: u32 = 0x0026_e9d0;
    /// `Math_SinCos`'s `.lit4` constants (used by the real generated leaf in the boundary test).
    const GP_TWO_OVER_PI: u32 = 0x2ec0;
    const GP_HALF_PI: u32 = 0x2ebc;
    const GP_SIN_POLY: u32 = 0x2eb8;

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

    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, mode: u32) {
        for i in 0..words {
            let v = match mode {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            };
            c.bus.write32(at.wrapping_add(4 * i), v);
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn set_v0(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x80 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x100 / 4 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_world_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
            let v = c.bus.read64(CFG + CFG_NASH_RET);
            set_v0(c, v)
        };
        fake_mem_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let v = c.bus.read64(CFG + CFG_ALLOC_RET);
            set_v0(c, v)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let v = c.bus.read64(CFG + CFG_DELETE_RET);
            set_v0(c, v)
        };
        fake_spatial_hash_update s10 OVERRIDE_003291E0 f_003291e0__generated |c| {
            let a3 = c.g[A3][0] as u32;
            let t0 = c.g[T0][0] as u32;
            for i in 0..8u32 {
                let nb = c.bus.read32(a3.wrapping_add(4 * i));
                c.bus.write32(JOURNAL + 4 * i, nb);
                let old = c.bus.read32(t0.wrapping_add(4 * i));
                c.bus.write32(JOURNAL + 0x20 + 4 * i, old);
            }
            let v = c.bus.read64(CFG + CFG_SHUPDATE_RET);
            set_v0(c, v)
        };
        fake_world_obj_get_bound_box s11 OVERRIDE_00350570 f_00350570__generated |c| {
            let v = c.bus.read64(CFG + CFG_BBOX_RET);
            set_v0(c, v)
        };
        fake_floating_free_bound_box s11 OVERRIDE_0034EF08 f_0034ef08__generated |c| {
            let this = c.g[A0][0] as u32;
            if c.bus.read32(this.wrapping_add(NODE_BOX)) != 0 {
                c.bus.write32(this.wrapping_add(NODE_BOX), 0);
            }
            let v = c.bus.read64(CFG + CFG_FREEBOX_RET);
            set_v0(c, v)
        };
        fake_mod_obj_v49 s11 OVERRIDE_003567E0 f_003567e0__generated |c| {
            let v = c.bus.read64(CFG + CFG_MODV49_RET);
            set_v0(c, v)
        };
        fake_base_update_intersect_info s11 OVERRIDE_00356AE0 f_00356ae0__generated |c| {
            let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
            if addr != 0 {
                let val = c.bus.read32(CFG + CFG_MUT_VAL);
                c.bus.write32(addr, val);
            }
            let v = c.bus.read64(CFG + CFG_BASE_RET);
            set_v0(c, v)
        };
        fake_mod_obj_save s11 OVERRIDE_00356B30 f_00356b30__generated |c| {
            let this = c.g[A0][0] as u32;
            let field = c.bus.read32(CFG + CFG_MODSAVE_HAS);
            c.bus.write32(this.wrapping_add(NODE_BOX), field);
            let v = c.bus.read64(CFG + CFG_MODSAVE_RET);
            set_v0(c, v)
        };
        fake_get_root_transform s11 OVERRIDE_00356078 f_00356078__generated |c| {
            let v = c.bus.read64(CFG + CFG_GETMAT_RET);
            set_v0(c, v)
        };
        fake_replay_stream_write s07 OVERRIDE_0026E9D0 f_0026e9d0__generated |c| {
            let src = c.g[A1][0] as u32;
            let len = c.g[A2][0] as u32;
            if len == 4 {
                for i in 0..4u32 {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(JOURNAL + i, b);
                }
            } else if len == 0x48 {
                for i in 0..0x48u32 {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(JOURNAL + 0x10 + i, b);
                }
            }
            let new_vt = c.bus.read32(CFG + CFG_STREAM_NEW_VT);
            if new_vt != 0 && len == 4 {
                let stream = c.bus.read32(CFG + CFG_STREAM_PTR);
                if stream != 0 {
                    c.bus.write32(stream, new_vt);
                }
            }
            let v = c.bus.read64(CFG + CFG_WRITE_RET);
            set_v0(c, v)
        };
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

    // --- Floating_FreeBoundBox. ---------------------------------------------------------------
    // Branches: no box (pointer zero, no call, pointer untouched) and box present (sign-extended
    // pointer passed to `operator delete`, field cleared).

    pair_void!(
        old_free_bound_box,
        new_free_bound_box,
        ssx3_ee::s11::f_0034ef08__generated,
        a_floating_free_bound_box
    );

    #[test]
    fn floating_free_bound_box_boundary() {
        fakes::boundary(old_free_bound_box, new_free_bound_box, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_ef08, 0);
            let this = DATA + 0x20000;
            fill(c, &mut r, this, 0x80 / 4);
            let box_ptr = match seed % 4 {
                0 => 0,
                1 => DATA + 0x21000,
                2 => 0x8000_0000u32 | (DATA + 0x21000),
                _ => r.next_u32(),
            };
            put32(c, this + NODE_BOX, box_ptr);
            put64(c, CFG + CFG_DELETE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        });
    }

    // --- Floating_v49. ------------------------------------------------------------------------
    // Branches: no box info (`ModObj_v49`), box info present (old box copied to the scratch
    // pair, min/max rebuilt from the instance bounds at +0x60..+0x74 with w=1, written to the
    // box, `World_GetNash`, `SpatialHash_Update`, `Floating_FreeBoundBox`); one seed class makes
    // the box pointer alias `self + 0x18` (the instance pointer is read before the box write and
    // again after it), and the `SpatialHash_Update` fake journals both scratch quadwords.

    pair_void!(
        old_v49,
        new_v49,
        ssx3_ee::s11::f_0034f048__generated,
        a_floating_v49
    );

    #[test]
    fn floating_v49_boundary() {
        fakes::boundary(old_v49, new_v49, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_f048, 0);
            let this = DATA + 0x20000;
            let inst = DATA + 0x21000;
            let info = DATA + 0x22000;
            fill(c, &mut r, this, 0x100 / 4);
            fill_floats(c, &mut r, inst + INST_MIN, 8, seed % 3);
            fill(c, &mut r, info, 0x40 / 4);
            let has_info = seed % 3 != 0;
            let info_ptr = if !has_info {
                0
            } else if seed % 9 == 4 {
                this + NODE_INSTANCE
            } else {
                info
            };
            put32(c, this + NODE_BOX, info_ptr);
            put32(c, this + NODE_INSTANCE, inst);
            put64(c, CFG + CFG_MODV49_RET, full64(&mut r));
            let base = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                2 => full64(&mut r),
                _ => 0x8000_0000_0000_0001,
            };
            put64(c, CFG + CFG_NASH_RET, base);
            put64(c, CFG + CFG_SHUPDATE_RET, full64(&mut r));
            put64(c, CFG + CFG_FREEBOX_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Floating_v15. ------------------------------------------------------------------------
    // Branches: both clamp comparisons, each taken below the -80 degree bound, between the
    // bounds and above the +80 degree bound (even seeds zero the velocities and choose the two
    // post-update angles from {-2.0, 0.5, 2.0}; odd seeds use edge/random floats for the whole
    // spring step).

    pair_u64!(
        old_v15,
        new_v15,
        ssx3_ee::s11::f_0034f930__generated,
        a_floating_v15
    );

    #[test]
    fn floating_v15_boundary() {
        fakes::boundary_mapped(
            old_v15,
            new_v15,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_f930, 0);
                let this = DATA + 0x20000;
                fill_floats(c, &mut r, this, 0x80 / 4, seed % 3);
                let frame_obj = DATA + 0x21000;
                if seed % 2 == 0 {
                    put32(c, this + TILT_DAMP2, 0);
                    put32(c, this + TILT_DAMP, 0);
                    put32(c, this + TILT_VEL2, 0);
                    put32(c, this + TILT_VEL3, 0);
                    let vals = [0.5f32, 2.0f32, -2.0f32];
                    let a = ((seed / 2) % 3) as usize;
                    let b = ((seed / 6) % 3) as usize;
                    put32(c, this + TILT_POS2, vals[a].to_bits());
                    put32(c, this + TILT_POS3, vals[b].to_bits());
                }
                put32(c, GAME_GP + GP_FRAME_COUNTER, frame_obj);
                put32(c, frame_obj + FRAME_DELTA, 24 + (seed % 6));
                put32(c, GAME_GP - GP_CLAMP_HIGH, 1.396_263_5f32.to_bits());
                put32(c, GAME_GP - GP_CLAMP_LOW, (-1.396_263_5f32).to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Floating_Save. ----------------------------------------------------------------------
    // Straight line (no branches): the first virtual `Write` gets the four-byte `has` flag in a
    // scratch frame word (journaled by the fake) and may repoint the stream's v-table to a
    // second slot with a different signed delta for the second `Write` (the 0x48-byte block at
    // `self + 0x2c` is journaled); `ModObj_Save` rewrites `self + 0x78` so the flag is read
    // after it (zero, negative, positive and random values).

    pair_void!(
        old_save,
        new_save,
        ssx3_ee::s11::f_0034fa88__generated,
        a_floating_save
    );

    #[test]
    fn floating_save_boundary() {
        fakes::boundary(old_save, new_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_fa88, 0);
            let this = DATA + 0x20000;
            let stream = DATA + 0x22000;
            let vt1 = DATA + 0x23000;
            let vt2 = DATA + 0x23100;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            put32(c, vt1 + STREAM_VTABLE_FN, REPLAY_STREAM_WRITE);
            put32(c, vt2 + STREAM_VTABLE_FN, REPLAY_STREAM_WRITE);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            c.bus.write16(vt1 + STREAM_VTABLE_DELTA, d1 as u16);
            c.bus.write16(vt2 + STREAM_VTABLE_DELTA, d2 as u16);
            put64(c, CFG + CFG_MODSAVE_RET, full64(&mut r));
            let field = match seed % 4 {
                0 => 0,
                1 => 0x8000_0000,
                2 => DATA + 0x24000,
                _ => r.next_u32() | 1,
            };
            put32(c, CFG + CFG_MODSAVE_HAS, field);
            put64(c, CFG + CFG_WRITE_RET, full64(&mut r));
            put32(c, CFG + CFG_STREAM_PTR, stream);
            let new_vt = if seed % 3 == 0 { vt2 } else { 0 };
            put32(c, CFG + CFG_STREAM_NEW_VT, new_vt);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Floating_AllocBoundBox. -------------------------------------------------------------
    // Straight line (no branches): whole 64-bit allocation result forwarded in `a1` and the
    // sign-extended `box + 0x20` in `a2` to `WorldObj_GetBoundBox`; the low word is stored at
    // `self + 0x78`.

    pair_void!(
        old_alloc_bound_box,
        new_alloc_bound_box,
        ssx3_ee::s11::f_0034eeb8__generated,
        a_floating_alloc_bound_box
    );

    #[test]
    fn floating_alloc_bound_box_boundary() {
        fakes::boundary(old_alloc_bound_box, new_alloc_bound_box, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_eeb8, 0);
            let this = DATA + 0x20000;
            fill(c, &mut r, this, 0x100 / 4);
            let box_ptr = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_1000,
                2 => 0xffff_ffff_8000_2000,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_ALLOC_RET, box_ptr);
            put64(c, CFG + CFG_BBOX_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        });
    }

    // --- Floating_BuildMatrices. -------------------------------------------------------------
    // Branches: model count zero or negative (no loop), positive with a root entry (index -1)
    // and parent entries (indices into the output array, including the first output reading
    // itself before writing), multiple iterations, and both the clear and set bit 0 of the
    // flags halfword. The old body's three `Math_SinCos` calls are dropped from the call log;
    // the typed body calls the pure core inline. Event delivery at the loop back-edge is not
    // reached in the 60 Hz fixtures.

    pair_u64!(
        old_build_matrices,
        new_build_matrices,
        ssx3_ee::s11::f_0034f120__generated,
        a_floating_node_build_matrices
    );

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SIN_COS_ADDR {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn floating_build_matrices_boundary() {
        fakes::boundary_mapped(
            old_build_matrices,
            new_build_matrices,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_f120, 0);
                let this = DATA + 0x20000;
                let inst = DATA + 0x21000;
                let model = DATA + 0x22000;
                let entries = DATA + 0x23000;
                let parts = DATA + 0x24000;
                let out = DATA + 0x25000;
                let root = DATA + 0x26000;
                fill_floats(c, &mut r, this, 0x80 / 4, seed % 3);
                fill_floats(c, &mut r, inst, 0x100 / 4, seed % 3);
                fill_floats(c, &mut r, model, 0x40 / 4, seed % 3);
                fill_floats(c, &mut r, entries, 0x80 / 4, seed % 3);
                fill_floats(c, &mut r, parts, 0x200 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, out, 0x200 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, root, 0x40 / 4, (seed / 3) % 3);
                let flags = if seed % 2 == 0 {
                    0xffffu16
                } else {
                    r.next_u32() as u16
                };
                c.bus.write16(this + NODE_FLAGS, flags);
                put32(c, this + NODE_INSTANCE, inst);
                put32(c, inst + INST_MODEL, model);
                put32(c, inst + INST_SCALE, r.f32(2.0));
                let count = match seed % 8 {
                    0 => 0i32,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 1,
                    6 => 2,
                    _ => 4,
                };
                put32(c, model + MODEL_COUNT, count as u32);
                put32(c, model + MODEL_ENTRIES, entries);
                for j in 0..count.max(0) as u32 {
                    let index = if (seed.wrapping_add(j)) % 3 == 0 {
                        u32::MAX
                    } else {
                        (seed / 2 + j) % (count as u32)
                    };
                    put32(c, entries + ENTRY_STRIDE * j + ENTRY_INDEX, index);
                    let part = parts + MATRIX_BYTES * ((j + seed) % 8);
                    put32(c, entries + ENTRY_STRIDE * j + ENTRY_PART, part);
                }
                put32(c, GAME_GP - GP_TWO_OVER_PI, 0x3f22_f983);
                put32(c, GAME_GP - GP_HALF_PI, 0x3fc9_0fdb);
                put32(c, GAME_GP - GP_SIN_POLY, 0x3638_ef1f);
                put32(c, GAME_GP - GP_SIN_POLY + 4, 0xb950_0d03);
                put32(c, GAME_GP - GP_SIN_POLY + 8, 0x3c08_8889);
                put32(c, GAME_GP - GP_SIN_POLY + 12, 0xbe2a_aaab);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | root as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out as u64;
            },
            drop_sin_cos,
            &[],
        );
    }

    // --- cFloatingNode_applyForce. -----------------------------------------------------------
    // Straight line (no branches): the slot-24 virtual call with signed delta extremes, the
    // static axes random in RAM, transform rows, contact point and force random/edge floats,
    // the transform pointer carrying high bits, and every fifth seed pointing the force at
    // `self + 0x44` (the force is read again for the cross product after `f44` is stored).

    pair_void!(
        old_apply_force,
        new_apply_force,
        ssx3_ee::s11::f_0034f600__generated,
        a_floating_node_apply_force
    );

    #[test]
    fn floating_node_apply_force_boundary() {
        fakes::boundary(old_apply_force, new_apply_force, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_f600, 0);
            let node = DATA + 0x20000;
            let info = DATA + 0x21000;
            let force = DATA + 0x22000;
            let mat = DATA + 0x23000;
            let vt = DATA + 0x24000;
            fill_floats(c, &mut r, node, 0x100 / 4, seed % 3);
            fill_floats(c, &mut r, info, 0x80 / 4, seed % 3);
            fill_floats(c, &mut r, force, 0x40 / 4, (seed / 3) % 3);
            fill_floats(c, &mut r, mat, 0x40 / 4, (seed / 3) % 3);
            fill_floats(c, &mut r, vt, 0x100 / 4, seed % 3);
            fill_floats(c, &mut r, AXIS_X, 4, (seed / 2) % 3);
            fill_floats(c, &mut r, AXIS_Y, 4, (seed / 2) % 3);
            put32(c, node + NODE_VTABLE, vt);
            c.bus
                .write16(vt + VT_GET_ROOT_TRANSFORM, delta_for(seed, &mut r) as u16);
            put32(c, vt + VT_GET_ROOT_TRANSFORM + 4, GET_ROOT_TRANSFORM);
            let m = match seed % 4 {
                0 => mat as u64,
                1 => 0x0000_0001_0000_0000u64 | mat as u64,
                2 => 0x8000_0000_0000_0000u64 | mat as u64,
                _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | mat as u64,
            };
            put64(c, CFG + CFG_GETMAT_RET, m);
            let force_ptr = if seed % 5 == 0 {
                node + NODE_F44
            } else {
                force
            };
            c.g[A0][0] = high_bits(&mut r, seed) | node as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | info as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | force_ptr as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFloatingNode_updateIntersectInfo. --------------------------------------------------
    // Branches: none inside the body. The base update fake may rewrite `intInfo[0]` or the
    // node's v-table pointer after the base call (both are read afterwards); the slot-24 call
    // uses two v-tables with different signed deltas, the static axes and self/target fields are
    // random/edge floats, and every seventh seed passes `self` as `intInfo` (aliasing the object
    // reads and the two output vector writes).

    pair_void!(
        old_update_intersect_info,
        new_update_intersect_info,
        ssx3_ee::s11::f_0034f790__generated,
        a_floating_node_update_intersect_info
    );

    #[test]
    fn floating_node_update_intersect_info_boundary() {
        fakes::boundary(
            old_update_intersect_info,
            new_update_intersect_info,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_f790, 0);
                let node = DATA + 0x20000;
                let info = DATA + 0x21000;
                let mat = DATA + 0x22000;
                let vt1 = DATA + 0x23000;
                let vt2 = DATA + 0x23100;
                fill_floats(c, &mut r, node, 0x100 / 4, seed % 3);
                fill_floats(c, &mut r, info, 0x80 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, mat, 0x40 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, vt1, 0x100 / 4, seed % 3);
                fill_floats(c, &mut r, vt2, 0x100 / 4, (seed / 4) % 3);
                fill_floats(c, &mut r, AXIS_X, 4, (seed / 2) % 3);
                fill_floats(c, &mut r, AXIS_Y, 4, (seed / 2) % 3);
                put32(c, node + NODE_VTABLE, vt1);
                c.bus
                    .write16(vt1 + VT_GET_ROOT_TRANSFORM, delta_for(seed, &mut r) as u16);
                put32(c, vt1 + VT_GET_ROOT_TRANSFORM + 4, GET_ROOT_TRANSFORM);
                c.bus.write16(
                    vt2 + VT_GET_ROOT_TRANSFORM,
                    delta_for(seed / 3, &mut r) as u16,
                );
                put32(c, vt2 + VT_GET_ROOT_TRANSFORM + 4, GET_ROOT_TRANSFORM);
                let m = match seed % 4 {
                    0 => mat as u64,
                    1 => 0x0000_0001_0000_0000u64 | mat as u64,
                    2 => 0x8000_0000_0000_0000u64 | mat as u64,
                    _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | mat as u64,
                };
                put64(c, CFG + CFG_GETMAT_RET, m);
                put64(c, CFG + CFG_BASE_RET, full64(&mut r));
                let info_ptr = if seed % 7 == 0 { node } else { info };
                let (mut_addr, mut_val) = match seed % 5 {
                    0 => (info_ptr, r.next_u32()),
                    1 => (node + NODE_VTABLE, vt2),
                    _ => (0, 0),
                };
                put32(c, CFG + CFG_MUT_ADDR, mut_addr);
                put32(c, CFG + CFG_MUT_VAL, mut_val);
                c.g[A0][0] = high_bits(&mut r, seed) | node as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | info_ptr as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
