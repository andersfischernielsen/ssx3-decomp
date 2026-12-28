//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-10`): `BoundedCameraAlgorithm_Update` (0x174200) and
//! `BoundedCameraAlgorithm_ResetForRider` (0x1744b0).
//!
//! The algorithm and its target/action objects stay in guest RAM where the register-level code
//! still reads them, through named offsets: the algorithm's FOV (`+0x00`), look-at point
//! (`+0x20`), target pointer (`+0x30`), eye (`+0x40`), heading/pitch (`+0x50`/`+0x54`), the four
//! action-derived fields (`+0x6c`, `+0x70`, `+0x74`, `+0x78`) and current action (`+0x80`); the
//! action record's bound object (`+0x8`), tuning fields (`+0x10`..`+0x20`), mode (`+0x24`) and
//! explicit target point (`+0x28`); the camera target's rider (`+0x4`) and v-table; and the
//! trigger bound object's v-table (`+0x24`, slot 6).
//!
//! Calls into code that is still register-level (the virtual target/bound queries, the rider's
//! index query, `BoundedCameraAlgorithmBase_ResetForRider` and `Math_Atan`) stay `gcall`s /
//! `call_ptr`s by address, so the call logs match the old bodies'. The scratch buffers the vector
//! queries fill live in a frame of the old size at its old offsets (0xb0 for the update, 0xc0 for
//! the reset).
//!
//! Floats: FPU arithmetic and comparisons go through [`FpuF32`] in the old operation order (the
//! `Math_Atan` quotient, `sqrt_s` of the horizontal length, and the `eq`/`lt`/`le` branch tests);
//! the VU0 macro arithmetic (the target/forward/world-up vector scales and adds) goes through
//! [`VuF32`] lane by lane in the old instruction order. The `.lit4` atan2 constants are read from
//! `gp - off` where the old bodies read them.
//!
//! Not reproduced on purpose: cycle charges, stack frames (except the scratch vector buffers),
//! VU0 register/accumulator/quad leftovers, FCC leftovers and the stale argument registers the
//! old bodies leave for callees that do not read them. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;

type R<T> = Result<T, Unwound>;
/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Atan(x in f12)` (result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
/// `BoundedCameraAlgorithmBase_ResetForRider(this, rider id)`.
const BASE_RESET_FOR_RIDER: u32 = 0x0017_32e8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// World up (`t4vect_ZAxis`, the `.bss` quad at 0x4ff160).
const WORLD_UP: u32 = 0x004f_f160;

// The `.lit4` atan2 bounds and corrections (`gp - off`): the update's first angle uses the
// `0x6350..0x635c` set and its second the `0x6340..0x634c` set; the reset uses `0x6330..0x633c`
// and `0x6320..0x632c`.
const LIT_UPDATE_NEG_HALF_PI_1: u32 = 0x635c;
const LIT_UPDATE_POS_HALF_PI_1: u32 = 0x6358;
const LIT_UPDATE_PI_ADD_1: u32 = 0x6354;
const LIT_UPDATE_PI_SUB_1: u32 = 0x6350;
const LIT_UPDATE_NEG_HALF_PI_2: u32 = 0x634c;
const LIT_UPDATE_POS_HALF_PI_2: u32 = 0x6348;
const LIT_UPDATE_PI_ADD_2: u32 = 0x6344;
const LIT_UPDATE_PI_SUB_2: u32 = 0x6340;
const LIT_RESET_NEG_HALF_PI_1: u32 = 0x633c;
const LIT_RESET_POS_HALF_PI_1: u32 = 0x6338;
const LIT_RESET_PI_ADD_1: u32 = 0x6334;
const LIT_RESET_PI_SUB_1: u32 = 0x6330;
const LIT_RESET_NEG_HALF_PI_2: u32 = 0x632c;
const LIT_RESET_POS_HALF_PI_2: u32 = 0x6328;
const LIT_RESET_PI_ADD_2: u32 = 0x6324;
const LIT_RESET_PI_SUB_2: u32 = 0x6320;

// The bounded camera algorithm (a `ChaseCameraAlgorithm` subclass).
const SELF_FOV: u32 = 0x00;
const SELF_LOOK_AT: u32 = 0x20;
const SELF_TARGET: u32 = 0x30;
const SELF_EYE: u32 = 0x40;
const SELF_YAW: u32 = 0x50;
const SELF_PITCH: u32 = 0x54;
/// World-up offset copied from the action's height field (`+0x18`).
const SELF_HEIGHT: u32 = 0x6c;
/// Follow distance copied from the action's `+0x10` field.
const SELF_DISTANCE: u32 = 0x70;
/// Forward-vector offset copied from the action's `+0x20` field.
const SELF_FORWARD_OFFSET: u32 = 0x74;
/// Pitch limit (degrees) copied from the action's `+0x1c` field.
const SELF_PITCH_LIMIT: u32 = 0x78;
const SELF_ACTION: u32 = 0x80;

// The bounded camera action record (`sCTActBoundedA`).
const ACT_BOUND_OBJ: u32 = 0x8;
const ACT_DISTANCE: u32 = 0x10;
const ACT_FOV: u32 = 0x14;
const ACT_HEIGHT: u32 = 0x18;
const ACT_PITCH_LIMIT: u32 = 0x1c;
const ACT_FORWARD_OFFSET: u32 = 0x20;
const ACT_MODE: u32 = 0x24;
const ACT_POINT: u32 = 0x28;

// The camera target (`camera_target::RiderCameraTarget`; the rider pointer at `+0x4`) and its
// v-table.
#[cfg(test)]
const TARGET_RIDER: u32 = 0x4;
/// The rider's `cBeing` object inside the rider (`+0x6c0`, its v-table at its first word).
const RIDER_CAMERA_OBJ: u32 = 0x6c0;

// gcc 2.9x v-table entries (`{ i16 delta; i16; u32 fn }`, 8 bytes each).
const SLOT_BYTES: u32 = 8;
const TARGET_SLOT_POSITION: u32 = 1;
const TARGET_SLOT_FORWARD: u32 = 4;
const RIDER_SLOT_INDEX: u32 = 7;
const BOUND_SLOT_CENTER: u32 = 6;
/// The trigger bound object keeps its v-table pointer at `+0x24`.
const BOUND_VTABLE: u32 = 0x24;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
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

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar (`vf3.x`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the vector buffers a register-level
/// callee fills, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Read the method-table slot `slot` of the v-table pointer at `obj + vptr_off`: the method's
/// adjusted `this` (`obj` plus the sign-extended `i16` delta) and its function address.
fn slot(c: &mut Cpu, obj: u32, vptr_off: u32, slot: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(vptr_off));
    let at = vt.wrapping_add(slot * SLOT_BYTES);
    let delta = c.lh(at) as u32;
    let func = rd32(c, at.wrapping_add(4));
    (func, obj.wrapping_add(delta))
}

/// Call `target(a0)` with zeroed `a1`..`a3` and keep all 64 bits of `v0` (the reset's slot-7
/// query returns the rider index, which the old body compares as a whole 64-bit value).
fn call_one_full(c: &mut Cpu, target: u32, a0: u32) -> R<u64> {
    c.g[A0][0] = sx(a0);
    c.g[A1][0] = 0;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `BoundedCameraAlgorithmBase_ResetForRider(this, rider)` with the rider id in all 64 bits.
fn call_base_reset(c: &mut Cpu, this: u32, rider: u64) -> R<()> {
    c.g[A0][0] = sx(this);
    c.g[A1][0] = rider;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, BASE_RESET_FOR_RIDER, JOB_RA)
}

/// Copy the action's five tuning floats into the algorithm in the old bodies' order:
/// distance (`+0x10` -> `+0x70`), height (`+0x18` -> `+0x6c`), pitch limit (`+0x1c` -> `+0x78`),
/// FOV (`+0x14` -> `+0x00`) and forward offset (`+0x20` -> `+0x74`).
fn copy_action_fields(c: &mut Cpu, this: u32, act: u32) {
    let distance = rdf(c, act + ACT_DISTANCE);
    wrf(c, this + SELF_DISTANCE, distance);
    let height = rdf(c, act + ACT_HEIGHT);
    wrf(c, this + SELF_HEIGHT, height);
    let pitch_limit = rdf(c, act + ACT_PITCH_LIMIT);
    wrf(c, this + SELF_PITCH_LIMIT, pitch_limit);
    let fov = rdf(c, act + ACT_FOV);
    wrf(c, this + SELF_FOV, fov);
    let forward = rdf(c, act + ACT_FORWARD_OFFSET);
    wrf(c, this + SELF_FORWARD_OFFSET, forward);
}

/// The explicit target point of an action whose `+0x24` mode word is 1: `(x, y, z, 1.0)`.
fn action_point(c: &mut Cpu, act: u32) -> V4 {
    let x = VuF32(rd32(c, act + ACT_POINT));
    let y = VuF32(rd32(c, act + ACT_POINT + 4));
    let z = VuF32(rd32(c, act + ACT_POINT + 8));
    [x, y, z, VuF32::ONE]
}

/// The non-shortcut look-at point: call the target's position (slot 1) into `buf + 0x20`, reload
/// the target, call its forward vector (slot 4) into `buf + 0x40`, then
/// `a + b * self+0x74 + WORLD_UP * self+0x6c` lane-wise in the old VU order.
fn look_at_from_target(c: &mut Cpu, this: u32, buf: u32) -> R<V4> {
    let target = rd32(c, this + SELF_TARGET);
    let (position, this_arg) = slot(c, target, 0, TARGET_SLOT_POSITION);
    gcall(c, position, [buf + 0x20, this_arg])?;
    let target = rd32(c, this + SELF_TARGET);
    let k1 = rdf(c, this + SELF_FORWARD_OFFSET);
    let (forward, this_arg) = slot(c, target, 0, TARGET_SLOT_FORWARD);
    gcall(c, forward, [buf + 0x40, this_arg])?;
    let b = rdq(c, buf + 0x40);
    let t = vscale(b, VuF32(k1.0));
    let a = rdq(c, buf + 0x20);
    let sum = vadd(a, t);
    let k2 = rdf(c, this + SELF_HEIGHT);
    let up = rdq(c, WORLD_UP);
    let t2 = vscale(up, VuF32(k2.0));
    Ok(vadd(sum, t2))
}

/// The inlined PS2 `atan2(y, x)` around `Math_Atan`: zeros first (`x == 0` returns `y` when
/// `y == 0`, otherwise the half-pi constants), then `y / x` through `Math_Atan` and the four
/// `.lit4` sign corrections for a negative `x`.
fn atan2(
    c: &mut Cpu,
    y: FpuF32,
    x: FpuF32,
    neg_half_off: u32,
    pos_half_off: u32,
    pi_add_off: u32,
    pi_sub_off: u32,
) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if x.eq_s(zero) {
        if y.eq_s(zero) {
            return Ok(y);
        }
        if zero.le(y) {
            return Ok(lit(c, pos_half_off));
        }
        return Ok(lit(c, neg_half_off));
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, NO_ARGS)?;
    let mut r = FpuF32(c.f[0]);
    if x.lt(zero) {
        if zero.lt(y) {
            r = r + lit(c, pi_add_off);
        } else {
            r = r - lit(c, pi_sub_off);
        }
    }
    Ok(r)
}

// --- BoundedCameraAlgorithm_Update (0x174200). ------------------------------------------------

/// `void BoundedCameraAlgorithm_Update(BoundedCameraAlgorithm* this)` (0x174200): read the
/// current action, copy its five tuning floats into the algorithm, build the look-at point (the
/// action's explicit point when its mode is 1, otherwise the target position plus its forward
/// vector times the forward offset plus world up times the height), write it to `+0x20`, ask the
/// action's bound object for the eye (`+0x40`, slot 6), then store heading and pitch (`+0x50`,
/// `+0x54`) from `look-at - eye` with two inlined `atan2`s.
pub fn bounded_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, 0xb0, |c, buf| {
        let act = rd32(c, this + SELF_ACTION);
        copy_action_fields(c, this, act);
        let mode = rd32(c, act + ACT_MODE);
        let p = if mode == 1 {
            action_point(c, act)
        } else {
            look_at_from_target(c, this, buf)?
        };
        let act = rd32(c, this + SELF_ACTION);
        wrq(c, this + SELF_LOOK_AT, p);
        let bound = rd32(c, act + ACT_BOUND_OBJ);
        let (center, this_arg) = slot(c, bound, BOUND_VTABLE, BOUND_SLOT_CENTER);
        gcall(c, center, [this_arg, this + SELF_EYE])?;
        let eye = rdq(c, this + SELF_EYE);
        let d = vsub(p, eye);
        let dx = FpuF32(d[0].0);
        let dy = FpuF32(d[1].0);
        let dz = FpuF32(d[2].0);
        let yaw = atan2(
            c,
            dy,
            dx,
            LIT_UPDATE_NEG_HALF_PI_1,
            LIT_UPDATE_POS_HALF_PI_1,
            LIT_UPDATE_PI_ADD_1,
            LIT_UPDATE_PI_SUB_1,
        )?;
        let dx2 = dx * dx;
        wrf(c, this + SELF_YAW, yaw);
        let dy2 = dy * dy;
        let sum = dx2 + dy2;
        let len = sum.sqrt();
        let pitch = atan2(
            c,
            dz,
            len,
            LIT_UPDATE_NEG_HALF_PI_2,
            LIT_UPDATE_POS_HALF_PI_2,
            LIT_UPDATE_PI_ADD_2,
            LIT_UPDATE_PI_SUB_2,
        )?;
        wrf(c, this + SELF_PITCH, pitch);
        Ok(())
    })
}

// --- BoundedCameraAlgorithm_ResetForRider (0x1744b0). -----------------------------------------

/// `void BoundedCameraAlgorithm_ResetForRider(BoundedCameraAlgorithm* this, int64 rider)`
/// (0x1744b0): when the rider's slot-7 index equals `rider` (whole 64-bit compare), build the
/// look-at point from the action, copy the action's tuning floats into the algorithm, run
/// `BoundedCameraAlgorithmBase_ResetForRider(this, rider)`, ask the (reloaded) action's bound
/// object for the eye (`+0x40`), and store heading and pitch from `look-at - eye`.
pub fn bounded_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, rider: u64) -> R<()> {
    framed(c, 0xc0, |c, buf| {
        let target = rd32(c, this + SELF_TARGET);
        let owner = target_rider(c, target);
        let being = owner + RIDER_CAMERA_OBJ;
        let (index_fn, this_arg) = slot(c, being, 0, RIDER_SLOT_INDEX);
        let got = call_one_full(c, index_fn, this_arg)?;
        if got != rider {
            return Ok(());
        }
        let act = rd32(c, this + SELF_ACTION);
        let mode = rd32(c, act + ACT_MODE);
        let p = if mode == 1 {
            action_point(c, act)
        } else {
            look_at_from_target(c, this, buf)?
        };
        let act = rd32(c, this + SELF_ACTION);
        copy_action_fields(c, this, act);
        call_base_reset(c, this, rider)?;
        let act = rd32(c, this + SELF_ACTION);
        let bound = rd32(c, act + ACT_BOUND_OBJ);
        let (center, this_arg) = slot(c, bound, BOUND_VTABLE, BOUND_SLOT_CENTER);
        gcall(c, center, [this_arg, this + SELF_EYE])?;
        let eye = rdq(c, this + SELF_EYE);
        let d = vsub(p, eye);
        let dx = FpuF32(d[0].0);
        let dy = FpuF32(d[1].0);
        let dz = FpuF32(d[2].0);
        let yaw = atan2(
            c,
            dy,
            dx,
            LIT_RESET_NEG_HALF_PI_1,
            LIT_RESET_POS_HALF_PI_1,
            LIT_RESET_PI_ADD_1,
            LIT_RESET_PI_SUB_1,
        )?;
        let dx2 = dx * dx;
        wrf(c, this + SELF_YAW, yaw);
        let dy2 = dy * dy;
        let sum = dx2 + dy2;
        let len = sum.sqrt();
        let pitch = atan2(
            c,
            dz,
            len,
            LIT_RESET_NEG_HALF_PI_2,
            LIT_RESET_POS_HALF_PI_2,
            LIT_RESET_PI_ADD_2,
            LIT_RESET_PI_SUB_2,
        )?;
        wrf(c, this + SELF_PITCH, pitch);
        Ok(())
    })
}

// --- Adapters. --------------------------------------------------------------------------------

/// Finish a void function: put the caller's return address back on success (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bounded_camera_algorithm_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_bounded_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bounded_camera_algorithm_reset_for_rider(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_4200,
        a_bounded_camera_algorithm_update,
        "BoundedCameraAlgorithm_Update",
    ),
    (
        0x0017_44b0,
        a_bounded_camera_algorithm_reset_for_rider,
        "BoundedCameraAlgorithm_ResetForRider",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, SP, adopt_stale, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::camera_target::RiderCameraTarget;

    const SEEDS: u32 = 192;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_10`).
    const GATE: u32 = DATA + 0x47e0;
    const MAGIC: u32 = 0x5e32_000f;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    /// Fixture objects.
    const SELF: u32 = F + 0x0100;
    const ACTION0: u32 = F + 0x0300;
    const ACTION_MID: u32 = F + 0x0400;
    const ACTION_END: u32 = F + 0x0500;
    const TARGET: u32 = F + 0x0600;
    const ALT_TARGET: u32 = F + 0x0640;
    const TARGET_VT: u32 = F + 0x0700;
    const ALT_TARGET_VT: u32 = F + 0x0780;
    const RIDER: u32 = F + 0x0800;
    const RIDER_VT: u32 = F + 0x1e00;
    const VEC_A: u32 = F + 0x2100;
    const VEC_B: u32 = F + 0x2110;
    const SELF_PTR: u32 = F + 0x2120;
    const BOUND0: u32 = F + 0x4400;
    const BOUND_MID: u32 = F + 0x4500;
    const BOUND_END: u32 = F + 0x4600;
    const BOUND_VT0: u32 = F + 0x5000;
    const BOUND_VT_MID: u32 = F + 0x5100;
    const BOUND_VT_END: u32 = F + 0x5200;

    /// The real implementations the fixture puts in the virtual slots.
    const TARGET_POSITION: u32 = 0x0015_f568;
    const TARGET_FORWARD: u32 = 0x0015_f5f8;
    const RIDER_INDEX: u32 = 0x0014_0b80;
    const BOUND_CENTER: u32 = 0x0017_6808;
    const RIDER_INDEX_FIELD: u32 = 0x86c;

    /// The action's `+0x10..+0x1c` and `+0x20` fields in the old order.
    const LITS: [(u32, u32); 16] = [
        (0x635c, 0xbfc0_0000),
        (0x6358, 0x3fc0_0000),
        (0x6354, 0x4040_0000),
        (0x6350, 0x4020_0000),
        (0x634c, 0xbfa0_0000),
        (0x6348, 0x3fa0_0000),
        (0x6344, 0x4050_0000),
        (0x6340, 0x4030_0000),
        (0x633c, 0xbfe0_0000),
        (0x6338, 0x3fe0_0000),
        (0x6334, 0x4060_0000),
        (0x6330, 0x4000_0000),
        (0x632c, 0xbf80_0000),
        (0x6328, 0x3f80_0000),
        (0x6324, 0x4080_0000),
        (0x6320, 0x4070_0000),
    ];

    /// The 12 direction cases for the two inlined `atan2`s: positive x, negative x with positive /
    /// non-positive y, zero x with zero / positive / negative y, zero x and zero / negative-zero y,
    /// and the horizontal length zero with z positive / negative / zero.
    const BRANCH_CASES: [[u32; 3]; 12] = [
        [0x4000_0000, 0x3f80_0000, 0x3f00_0000],
        [0xc000_0000, 0x3f80_0000, 0x3f00_0000],
        [0xc000_0000, 0xbf80_0000, 0x3f00_0000],
        [0xc000_0000, 0x0000_0000, 0x3f00_0000],
        [0x0000_0000, 0x0000_0000, 0x4000_0000],
        [0x0000_0000, 0x0000_0000, 0xc000_0000],
        [0x0000_0000, 0x0000_0000, 0x0000_0000],
        [0x0000_0000, 0x3f80_0000, 0x3f00_0000],
        [0x0000_0000, 0xbf80_0000, 0x3f00_0000],
        [0xc000_0000, 0x0000_0000, 0x0000_0000],
        [0x4000_0000, 0x0000_0000, 0x0000_0000],
        [0x0000_0000, 0x8000_0000, 0x3f00_0000],
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary edge bits.
    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            const POOL: [f32; 12] = [
                0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
            ];
            POOL[(r.next_u32() as usize) % POOL.len()].to_bits()
        }
    }

    /// A v-table `this` adjustment: zero, positive and negative multiples of four.
    fn delta_at(seed: u32, salt: u32) -> i16 {
        const DELTAS: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x20, -0x20, 0x40];
        DELTAS[((seed.wrapping_add(salt).wrapping_mul(5)) as usize) % DELTAS.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fakes at the real virtual implementations. ---------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back($c, fakes::prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        fakes::hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            fakes::prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_target_position s01 OVERRIDE_0015F568 f_0015f568__generated |c| {
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(VEC_A);
            c.bus.write128(out, q);
            let selfp = c.bus.read32(SELF_PTR);
            c.bus.write32(selfp + SELF_TARGET, ALT_TARGET);
            answer(c, out)
        };
        fake_target_forward s01 OVERRIDE_0015F5F8 f_0015f5f8__generated |c| {
            let out = c.g[A0][0] as u32;
            let q = c.bus.read128(VEC_B);
            c.bus.write128(out, q);
            let selfp = c.bus.read32(SELF_PTR);
            c.bus.write32(selfp + SELF_FORWARD_OFFSET, 0x4080_0000);
            c.bus.write32(selfp + SELF_HEIGHT, 0x3f00_0000);
            c.bus.write32(selfp + SELF_ACTION, ACTION_MID);
            answer(c, out)
        };
        fake_base_reset s02 OVERRIDE_001732E8 f_001732e8__generated |c| {
            let this = c.g[A0][0] as u32;
            c.bus.write32(this + SELF_ACTION, ACTION_END);
            answer(c, 0)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            let y = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            c.f[0] = y.0;
            c.pc = c.g[RA][0] as u32;
        };
    }

    // --- Fixtures. ------------------------------------------------------------------------------

    fn set_target(c: &mut Cpu, obj: u32, vt: u32, delta_pos: i16, delta_fwd: i16) {
        put32(c, obj, vt);
        put32(c, obj + TARGET_RIDER, RIDER);
        c.bus
            .write16(vt + TARGET_SLOT_POSITION * SLOT_BYTES, delta_pos as u16);
        put32(
            c,
            vt + TARGET_SLOT_POSITION * SLOT_BYTES + 4,
            TARGET_POSITION,
        );
        c.bus
            .write16(vt + TARGET_SLOT_FORWARD * SLOT_BYTES, delta_fwd as u16);
        put32(c, vt + TARGET_SLOT_FORWARD * SLOT_BYTES + 4, TARGET_FORWARD);
    }

    fn set_rider(c: &mut Cpu, delta: i16, index: i32) {
        let being = RIDER + RIDER_CAMERA_OBJ;
        put32(c, being, RIDER_VT);
        c.bus
            .write16(RIDER_VT + RIDER_SLOT_INDEX * SLOT_BYTES, delta as u16);
        put32(c, RIDER_VT + RIDER_SLOT_INDEX * SLOT_BYTES + 4, RIDER_INDEX);
        let at = being
            .wrapping_add(delta as i32 as u32)
            .wrapping_add(RIDER_INDEX_FIELD);
        put32(c, at, index as u32);
    }

    fn set_bound_center(c: &mut Cpu, obj: u32, delta: i16, center: [u32; 3]) {
        let at = obj.wrapping_add(delta as i32 as u32);
        put32(c, at, center[0]);
        put32(c, at + 4, center[1]);
        put32(c, at + 8, center[2]);
    }

    fn set_bound(c: &mut Cpu, obj: u32, vt: u32, delta: i16, center: [u32; 3]) {
        put32(c, obj + BOUND_VTABLE, vt);
        c.bus
            .write16(vt + BOUND_SLOT_CENTER * SLOT_BYTES, delta as u16);
        put32(c, vt + BOUND_SLOT_CENTER * SLOT_BYTES + 4, BOUND_CENTER);
        set_bound_center(c, obj, delta, center);
    }

    #[allow(clippy::too_many_arguments)]
    fn set_action(c: &mut Cpu, act: u32, bound: u32, mode: u32, point: [u32; 3], r: &mut Rng) {
        put32(c, act + ACT_BOUND_OBJ, bound);
        put32(c, act + ACT_DISTANCE, rf(r));
        put32(c, act + ACT_FOV, rf(r));
        put32(c, act + ACT_HEIGHT, rf(r));
        put32(c, act + ACT_PITCH_LIMIT, rf(r));
        put32(c, act + ACT_FORWARD_OFFSET, rf(r));
        put32(c, act + ACT_MODE, mode);
        put32(c, act + ACT_POINT, point[0]);
        put32(c, act + ACT_POINT + 4, point[1]);
        put32(c, act + ACT_POINT + 8, point[2]);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        for i in 0..0x400 / 4 {
            c.bus.write32(SP.wrapping_sub(0x400) + 4 * i, 0);
        }
        fill(c, &mut r, F, 0x6000 / 4);
        for (off, bits) in LITS {
            put32(c, GAME_GP.wrapping_sub(off), bits);
        }
        put_vec(
            c,
            WORLD_UP,
            [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)],
        );
        put32(c, SELF_PTR, SELF);
        put32(c, SELF + SELF_ACTION, ACTION0);
        put32(c, SELF + SELF_TARGET, TARGET);
        set_target(c, TARGET, TARGET_VT, delta_at(seed, 0), delta_at(seed, 1));
        set_target(
            c,
            ALT_TARGET,
            ALT_TARGET_VT,
            delta_at(seed, 0),
            delta_at(seed, 2),
        );
        set_rider(c, delta_at(seed, 3), rf(&mut r) as i32);
        put_vec(c, VEC_A, [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]);
        put_vec(c, VEC_B, [rf(&mut r), rf(&mut r), rf(&mut r), rf(&mut r)]);
        let p0 = [rf(&mut r), rf(&mut r), rf(&mut r)];
        let m0 = r.next_u32();
        set_action(c, ACTION0, BOUND0, m0, p0, &mut r);
        let p1 = [rf(&mut r), rf(&mut r), rf(&mut r)];
        let m1 = r.next_u32();
        set_action(c, ACTION_MID, BOUND_MID, m1, p1, &mut r);
        let p2 = [rf(&mut r), rf(&mut r), rf(&mut r)];
        let m2 = r.next_u32();
        set_action(c, ACTION_END, BOUND_END, m2, p2, &mut r);
        let b0 = [rf(&mut r), rf(&mut r), rf(&mut r)];
        set_bound(c, BOUND0, BOUND_VT0, delta_at(seed, 4), b0);
        let b1 = [rf(&mut r), rf(&mut r), rf(&mut r)];
        set_bound(c, BOUND_MID, BOUND_VT_MID, delta_at(seed, 5), b1);
        let b2 = [rf(&mut r), rf(&mut r), rf(&mut r)];
        set_bound(c, BOUND_END, BOUND_VT_END, delta_at(seed, 6), b2);
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = 0;
        r
    }

    fn set_point(c: &mut Cpu, act: u32, mode: u32, point: [u32; 3]) {
        put32(c, act + ACT_MODE, mode);
        put32(c, act + ACT_POINT, point[0]);
        put32(c, act + ACT_POINT + 4, point[1]);
        put32(c, act + ACT_POINT + 8, point[2]);
    }

    fn zero_bounds(c: &mut Cpu, seed: u32) {
        set_bound_center(c, BOUND0, delta_at(seed, 4), [0, 0, 0]);
        set_bound_center(c, BOUND_MID, delta_at(seed, 5), [0, 0, 0]);
        set_bound_center(c, BOUND_END, delta_at(seed, 6), [0, 0, 0]);
    }

    fn update_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0017_4200);
        let random = seed % 24 == 23;
        let shortcut = seed % 2 == 0;
        let case = BRANCH_CASES[((seed / 2) as usize) % BRANCH_CASES.len()];
        let mode = if shortcut { 1 } else { 0 };
        let point = if shortcut {
            case
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        set_point(c, ACTION0, mode, point);
        if random {
            return;
        }
        zero_bounds(c, seed);
        if !shortcut {
            put_vec(c, VEC_A, [case[0], case[1], case[2], 0x3f80_0000]);
            put_vec(c, VEC_B, [0, 0, 0, 0]);
            put_vec(c, WORLD_UP, [0, 0, 0, 0]);
        }
    }

    fn reset_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0017_44b0);
        if seed % 8 == 0 {
            let idx = match (seed / 8) % 6 {
                0 => 5,
                1 => -10,
                2 => 0,
                3 => -1,
                4 => 42,
                _ => 1000,
            };
            let id: u64 = match (seed / 8) % 6 {
                0 => 6,
                1 => 0x0000_0001_ffff_fff6,
                2 => 0x0000_0001_0000_0005,
                3 => 0x0000_0001_ffff_ffff,
                4 => 43,
                _ => 0,
            };
            set_rider(c, delta_at(seed, 3), idx);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = id;
            return;
        }
        let combo = (seed / 8) * 7 + (seed % 8 - 1);
        let random = combo % 24 == 23;
        let shortcut = (combo / 12) % 2 == 0;
        let case = BRANCH_CASES[(combo as usize) % BRANCH_CASES.len()];
        const IDXS: [i32; 6] = [5, -10, 0, -1, 1000, -123456];
        let idx = IDXS[(seed as usize / 3) % IDXS.len()];
        set_rider(c, delta_at(seed, 3), idx);
        let id = sx(idx as u32);
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = id;
        let mode = if shortcut { 1 } else { 0 };
        let point = if shortcut {
            case
        } else {
            [rf(&mut r), rf(&mut r), rf(&mut r)]
        };
        set_point(c, ACTION0, mode, point);
        if random {
            return;
        }
        zero_bounds(c, seed);
        if !shortcut {
            put_vec(c, VEC_A, [case[0], case[1], case[2], 0x3f80_0000]);
            put_vec(c, VEC_B, [0, 0, 0, 0]);
            put_vec(c, WORLD_UP, [0, 0, 0, 0]);
        }
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// `BoundedCameraAlgorithm_Update` against the generated body. Branches reached: action mode
    /// 1 (explicit target point) and not 1 (target slot 1 then slot 4; the target pointer reload
    /// after slot 1, the forward offset cached before slot 4 and the height read after it, and the
    /// action reload before slot 6); all 12 direction cases of the two `atan2`s (x > 0, x < 0 with
    /// y > 0 / y <= 0, x == 0 with y > 0 / y < 0 / y == 0 / negative zero, horizontal length zero
    /// with z > 0 / z < 0 / z == 0); random seeds exercise the full VU vector arithmetic with
    /// arbitrary lanes. Not reached: the second atan2's `x < 0` correction (the length is a
    /// non-negative square root) and callee unwind paths.
    #[test]
    fn bounded_camera_algorithm_update_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00174200__generated,
            a_bounded_camera_algorithm_update,
            SEEDS,
            &|c, seed| update_fixture(c, seed),
        );
    }

    /// `BoundedCameraAlgorithm_ResetForRider` against the generated body. Branches reached: the
    /// rider slot-7 query returning the rider id (sign-extended 32-bit match) or a mismatch with a
    /// different low word / high word / non-zero high half; v-table deltas zero, positive and
    /// negative; action mode 1 and not 1 (target slot 1 then slot 4, pointer reloads); the action
    /// reload before field copies and after the base-reset call (the base call redirects the
    /// action pointer); all 12 direction cases of both `atan2`s. Not reached: the second atan2's
    /// `x < 0` correction (the length is a non-negative square root) and callee unwind paths.
    #[test]
    fn bounded_camera_algorithm_reset_for_rider_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_001744b0__generated,
            a_bounded_camera_algorithm_reset_for_rider,
            SEEDS,
            &|c, seed| {
                reset_fixture(c, seed);
                // Half the seeds: both targets are live typed objects with wrong rider words.
                if (seed / 8 + seed) % 2 == 1 {
                    adopt_stale::<RiderCameraTarget>(c, TARGET);
                    adopt_stale::<RiderCameraTarget>(c, ALT_TARGET);
                }
            },
        );
    }
}
