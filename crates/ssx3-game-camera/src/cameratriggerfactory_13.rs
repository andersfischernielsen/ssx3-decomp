//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-13`): the superpipe chase-camera destructor and the
//! post-race chase-camera destructor.
//!
//! Both destructors install the derived class's method table at `this + 0x10` and tail-call the
//! shared base destructor `ChaseCameraAlgorithm_dtor(this, flags)` (0x162458), which remains a
//! `call_ptr` by address so the call logs match the old bodies'. The incoming `flags` lane is
//! forwarded in all 64 bits, and the callee's whole 64-bit `v0` is returned unchanged.
//!
//! The superpipe chase camera's eye, look-at and update, and the post-race chase camera's
//! constructor are typed as well. Their hidden-return vec4s are Rust values (`V4`): the target's
//! virtual `GetPos` slot (`+0x8`) and the rider's direction slots (`+0x18`, `+0x20`) are real
//! boundaries, so each call lends one 16-byte `with_stack` buffer to the slot and reads it back
//! (the accepted ABI view). `ComputeDesiredEye` and `ComputeLookAt` have owned `*_value` cores
//! the typed `Update` calls directly; their register adapters store the same bytes at `a0`.
//! `Update` lends its sCamInfo block only to `ChaseCameraAlgorithm_GatherRiderState` (0x162568),
//! reached by address with the eight tuning floats in `f12..f19`; it never reads the block back.
//!
//! The VU0 macro code (subtract, add, scale by a broadcast lane, the four-lane dot product built
//! from `adda`/`madda`/`madd`, `sqrt`, `rsqrt`, `div` by `vf0.w`) goes through [`VuF32`] lane by
//! lane in the old order; scalar compares and divides through [`FpuF32`].
//!
//! Not reproduced on purpose: cycle charges, stack frames, register leftovers (`v1`/`s0`), and
//! the stale argument registers the base destructor does not read. Kernel services: none.

use crate::abi::{arg, arg64, set_reg};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::cameratriggerman_4::with_stack;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_chase, with_chase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `ChaseCameraAlgorithm_dtor(this, flags)` (0x162458).
const CHASE_CAMERA_ALGORITHM_DTOR: u32 = 0x0016_2458;

/// `ChaseCameraAlgorithm_ctor(this)` (0x162318).
const CHASE_CAMERA_ALGORITHM_CTOR: u32 = 0x0016_2318;
/// `ChaseCameraAlgorithm_GatherRiderState(this, info, f12..f19)` (0x162568).
const GATHER_RIDER_STATE: u32 = 0x0016_2568;

// --- Guest data. -------------------------------------------------------------------------------

/// The image base the vtables are formed from (`0x460000 - offset`).
const TABLE_BASE: u32 = 0x0046_0000;
/// `SuperpipeChaseCameraAlgorithm`'s method table (`0x460000 - 0x33b0`).
const SUPERPIPE_CHASE_VTABLE: u32 = TABLE_BASE - 0x33b0;
/// `Post_Race_1ChaseCameraAlgorithm`'s method table (`0x460000 - 0x3428`).
const POST_RACE_CHASE_VTABLE: u32 = TABLE_BASE - 0x3428;

/// An algorithm's method-table pointer word.
const ALGORITHM_VTABLE: u32 = 0x10;

/// `gp` as the game runs (the `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The zero direction `D_004FF140`, and the look-ahead vector `D_004FF160`.
const ZERO_DIRECTION: u32 = 0x004f_f140;
const LOOK_AHEAD_VECTOR: u32 = 0x004f_f160;

// Superpipe / post-race chase camera object.
const ANCHOR_BACK: u32 = 0x3a0;
/// The camera's anchor point (`+0x390`), its back point (`+0x3a0`); the post-race constructor
/// keeps its start direction in the anchor's quad.
const ANCHOR: u32 = 0x390;
const ANCHOR_Z: u32 = 0x398;
/// The camera's `cCamAlgo` type word the post-race constructor stores at `+0xc`.
const POST_RACE_KIND: u32 = 0x44;

/// Slots of the target: position at `+0x8`, direction at `+0x18`, fallback direction at `+0x20`
/// (byte offsets of `{ short delta; short; fn }` entries: delta at `slot`, function at `slot + 4`).
const SLOT_POSITION: u32 = 0x8;
const SLOT_DIRECTION: u32 = 0x18;
const SLOT_DIRECTION_ALT: u32 = 0x20;

/// `.lit4` constants (`gp - off`).
const LIT_DESIRED_EYE_DISTANCE: u32 = 0x5dac;
const LIT_TUNING_FIRST: u32 = 0x5da8;
const LIT_ALGORITHM_FIELD_0: u32 = 0x5d88;
const LIT_MIN_DIRECTION_LENGTH: u32 = 0x5d80;
/// `-100.0f`, `1.0f` and `600.0f` as the old bodies form them with `lui`.
const LOOK_AHEAD_SCALE: u32 = 0xc2c8_0000;
const MAX_LOOK_DISTANCE: u32 = 0x4416_0000;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_sub(off)))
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

/// `vmulx.xyzw` / `vmulq.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q), as an FPU value (`cfc2` + `mtc1`).
fn vlength(a: V4) -> FpuF32 {
    FpuF32(VuF32::sqrt(vdot(a, a)).0)
}

/// `a * rsqrt(dot(a, a))` (`vrsqrt Q, vf0w, vf4x` then `vmulq`).
fn vnormalize(a: V4) -> V4 {
    vscale(a, VuF32::rsqrt(VuF32::ONE, vdot(a, a)))
}

/// A hidden-return vec4 virtual method of `obj`: `fn(out, obj + delta)` from the slot at
/// `vtable + slot`. Real boundary: one 16-byte `with_stack` buffer is lent to the slot and read
/// back (the accepted ABI view of a virtual call).
fn target_slot_vec(c: &mut Cpu, obj: u32, slot: u32) -> R<V4> {
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = rd32(c, vt.wrapping_add(slot + 4));
    with_stack(c, 0x10, |c, out| {
        gcall(c, f, [out, obj.wrapping_add(delta)])?;
        Ok(rdq(c, out))
    })
}

/// The camera's rider target position (slot `+0x8` of `*(this + 0x30)`).
fn target_position(c: &mut Cpu, this: u32) -> R<V4> {
    let obj = read_chase(c, this, |a| a.target);
    target_slot_vec(c, obj, SLOT_POSITION)
}

/// Shared destructor body: install `vtable` at `this + 0x10` (leaving its sign-extended word in
/// `v0`, as the old body does) and call the base destructor with the whole 64-bit `flags` lane;
/// return the callee's full 64-bit `v0`.
fn chase_algorithm_deleting_dtor(c: &mut Cpu, this: u32, flags: u64, vtable: u32) -> R<u64> {
    set_reg(c, V0, sx(vtable));
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), vtable);
    c.g[A0][0] = sx(this);
    c.g[A1][0] = flags;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, CHASE_CAMERA_ALGORITHM_DTOR, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `void SuperpipeChaseCameraAlgorithm_dtor(SuperpipeChaseCameraAlgorithm* this, uint flags)`
/// (0x178588): vtable `D_0045CC50` at `+0x10`, then `ChaseCameraAlgorithm_dtor(this, flags)`.
pub fn superpipe_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_algorithm_deleting_dtor(c, this, flags, SUPERPIPE_CHASE_VTABLE)
}

/// `void Post_Race_1ChaseCameraAlgorithm_dtor(Post_Race_1ChaseCameraAlgorithm* this,
/// uint flags)` (0x178b70): vtable `D_0045CBD8` at `+0x10`, then
/// `ChaseCameraAlgorithm_dtor(this, flags)`.
pub fn post_race_1_chase_camera_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    chase_algorithm_deleting_dtor(c, this, flags, POST_RACE_CHASE_VTABLE)
}

/// `t4Vector SuperpipeChaseCameraAlgorithm_ComputeDesiredEye(this)` (0x1785f0), the owned core:
/// the unit direction `n` from the back point to the anchor; the anchor plus the target's
/// offset along `n` (`dot(pos - anchor, n) / dot(n, n)`); minus `n * 1500.0f`.
pub fn superpipe_chase_camera_algorithm_compute_desired_eye_value(c: &mut Cpu, this: u32) -> R<V4> {
    let anchor = rdq(c, this.wrapping_add(ANCHOR));
    let back = rdq(c, this.wrapping_add(ANCHOR_BACK));
    let dir = vnormalize(vsub(anchor, back));
    let pos = target_position(c, this)?;
    let anchor = rdq(c, this.wrapping_add(ANCHOR));
    let rel = vsub(pos, anchor);
    let distance = lit(c, LIT_DESIRED_EYE_DISTANCE);
    let along = FpuF32(vdot(rel, dir).0).div(FpuF32(vdot(dir, dir).0));
    let on_line = vadd(anchor, vscale(dir, VuF32(along.0)));
    Ok(vsub(on_line, vscale(dir, VuF32(distance.0))))
}

/// `t4Vector SuperpipeChaseCameraAlgorithm_ComputeDesiredEye(this)` (0x1785f0): the register
/// form stores the value at the hidden return `out`.
pub fn superpipe_chase_camera_algorithm_compute_desired_eye(
    c: &mut Cpu,
    out: u32,
    this: u32,
) -> R<()> {
    let v = superpipe_chase_camera_algorithm_compute_desired_eye_value(c, this)?;
    wrq(c, out, v);
    Ok(())
}

/// `t4Vector SuperpipeChaseCameraAlgorithm_ComputeLookAt(this)` (0x178758), the owned core: the
/// target's position plus `D_004FF160 * -100.0f`.
pub fn superpipe_chase_camera_algorithm_compute_look_at_value(c: &mut Cpu, this: u32) -> R<V4> {
    let pos = target_position(c, this)?;
    let ahead = rdq(c, LOOK_AHEAD_VECTOR);
    Ok(vadd(pos, vscale(ahead, VuF32(LOOK_AHEAD_SCALE))))
}

/// `t4Vector SuperpipeChaseCameraAlgorithm_ComputeLookAt(this)` (0x178758): stores the value at
/// the hidden return `out`.
pub fn superpipe_chase_camera_algorithm_compute_look_at(c: &mut Cpu, out: u32, this: u32) -> R<()> {
    let v = superpipe_chase_camera_algorithm_compute_look_at_value(c, this)?;
    wrq(c, out, v);
    Ok(())
}

/// `void SuperpipeChaseCameraAlgorithm_Update(this)` (0x1787e0): gather the rider state (into a
/// lent info block, never read back) with this camera's eight tuning floats, store the first
/// literal at `this + 0`, then the eye at `this + 0x40` and the look-at at `this + 0x20`. If the
/// look-at is `1.0f` or more away from the eye but farther than `600.0f`, pull the eye back to
/// `600.0f` from the look-at along their line.
pub fn superpipe_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    // `sCamInfo` is 0x68 bytes; the register-level gatherer fills it.
    with_stack(c, 0x70, |c, info| {
        for i in 0..8 {
            let v = lit(c, LIT_TUNING_FIRST - 4 * i);
            c.f[12 + i as usize] = v.0;
        }
        gcall(c, GATHER_RIDER_STATE, [this, info])?;
        let field = lit(c, LIT_ALGORITHM_FIELD_0);
        with_chase(c, this, |a| a.fov = field.0);
        let eye = superpipe_chase_camera_algorithm_compute_desired_eye_value(c, this)?;
        with_chase(c, this, |a| a.position = eye.map(|v| v.0));
        let look_at = superpipe_chase_camera_algorithm_compute_look_at_value(c, this)?;
        with_chase(c, this, |a| a.target_pos = look_at.map(|v| v.0));

        let (look_at, eye) = read_chase(c, this, |a| {
            (a.target_pos.map(VuF32), a.position.map(VuF32))
        });
        let d = vsub(look_at, eye);
        let len = vlength(d);
        let max = FpuF32(MAX_LOOK_DISTANCE);
        // Under `1.0f` nothing is stored (the old body only forms a scratch vector).
        if !len.lt(FpuF32::ONE) && max.lt(len) {
            let d = vscale(d, VuF32(max.div(len).0));
            let look_at = read_chase(c, this, |a| a.target_pos.map(VuF32));
            let eye = vsub(look_at, d);
            with_chase(c, this, |a| a.position = eye.map(|v| v.0));
        }
        Ok(())
    })
}

/// `Post_Race_1ChaseCameraAlgorithm* Post_Race_1ChaseCameraAlgorithm_ctor(this, rider)`
/// (0x1789e8): the base constructor, kind `0x44`, the post-race method table, then the start
/// direction at `this + 0x390`: the rider's direction slot (`+0x18`) normalised when it is longer
/// than `1.0f`, else its fallback slot (`+0x20`); its `z` lane cleared, and normalised again
/// (times `1 / length`), or the zero direction `D_004FF140` when it is `0.01f` or shorter.
pub fn post_race_1_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    gcall(c, CHASE_CAMERA_ALGORITHM_CTOR, [this])?;
    with_chase(c, this, |a| a.algorithm_type = POST_RACE_KIND as i32);
    wr32(
        c,
        this.wrapping_add(ALGORITHM_VTABLE),
        POST_RACE_CHASE_VTABLE,
    );
    wr32(c, this.wrapping_add(ANCHOR_BACK), 0);
    let first = target_slot_vec(c, rider, SLOT_DIRECTION)?;
    let dir = if FpuF32::ONE.lt(vlength(first)) {
        vnormalize(target_slot_vec(c, rider, SLOT_DIRECTION)?)
    } else {
        target_slot_vec(c, rider, SLOT_DIRECTION_ALT)?
    };
    wrq(c, this.wrapping_add(ANCHOR), dir);
    wr32(c, this.wrapping_add(ANCHOR_Z), 0);
    let dir = rdq(c, this.wrapping_add(ANCHOR));
    let len = vlength(dir);
    let min = lit(c, LIT_MIN_DIRECTION_LENGTH);
    if min.lt(len) {
        let inverse = VuF32::div(VuF32::ONE, VuF32(len.0));
        wrq(c, this.wrapping_add(ANCHOR), vscale(dir, inverse));
    } else {
        let zero = rdq(c, ZERO_DIRECTION);
        wrq(c, this.wrapping_add(ANCHOR), zero);
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_superpipe_chase_camera_algorithm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = superpipe_chase_camera_algorithm_dtor(c, this, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_post_race_1_chase_camera_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = post_race_1_chase_camera_dtor(c, this, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_superpipe_chase_camera_algorithm_compute_desired_eye(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out_raw = c.g[A0][0];
    let r = superpipe_chase_camera_algorithm_compute_desired_eye(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r.map(|()| out_raw));
}

fn a_superpipe_chase_camera_algorithm_compute_look_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out_raw = c.g[A0][0];
    let r = superpipe_chase_camera_algorithm_compute_look_at(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r.map(|()| out_raw));
}

fn a_superpipe_chase_camera_algorithm_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = superpipe_chase_camera_algorithm_update(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_post_race_1_chase_camera_algorithm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this_raw = c.g[A0][0];
    let r = post_race_1_chase_camera_algorithm_ctor(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r.map(|()| this_raw));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_85f0,
        a_superpipe_chase_camera_algorithm_compute_desired_eye,
        "SuperpipeChaseCameraAlgorithm_ComputeDesiredEye",
    ),
    (
        0x0017_8758,
        a_superpipe_chase_camera_algorithm_compute_look_at,
        "SuperpipeChaseCameraAlgorithm_ComputeLookAt",
    ),
    (
        0x0017_87e0,
        a_superpipe_chase_camera_algorithm_update,
        "SuperpipeChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_89e8,
        a_post_race_1_chase_camera_algorithm_ctor,
        "Post_Race_1ChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_8588,
        a_superpipe_chase_camera_algorithm_dtor,
        "SuperpipeChaseCameraAlgorithm_dtor",
    ),
    (
        0x0017_8b70,
        a_post_race_1_chase_camera_dtor,
        "Post_Race_1ChaseCameraAlgorithm_dtor",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill, put_vec};

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_13`).
    const GATE: u32 = DATA + 0x4810;
    const MAGIC: u32 = 0x5e32_0012;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const OBJ: u32 = FIX + 0x100;
    const RESULT: u32 = FIX + 0x300;

    /// Gated `ChaseCameraAlgorithm_dtor(this, flags)` fake: its answer uses both arguments and
    /// carries nonzero upper 32 bits, so a narrowed or dropped lane shows up in RAM.
    fn fake_chase_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_chase_dtor),
                ssx3_ee::s01::f_00162458__generated,
            );
        }
        let this = c.g[A0][0];
        let flags = c.g[A1][0];
        let v = 0x9e37_79b9_7f4a_7c15u64
            ^ this.wrapping_mul(0x0000_0001_0000_01b3)
            ^ flags.rotate_left(17);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Fakes of the camera methods' callees (gated by the same word). ------------------------

    // The camera's rider target and its fixtures.
    const CAM: u32 = FIX + 0x1400;
    const TARGET_OBJ: u32 = FIX + 0x2000;
    /// `cCameraAlgorithm`'s target pointer.
    const TARGET: u32 = 0x30;
    const TARGET_VT: u32 = FIX + 0x2100;
    const RIDER_OBJ: u32 = FIX + 0x2200;
    const RIDER_VT: u32 = FIX + 0x2300;
    /// The quads the slot fakes write to their hidden return.
    const Q_POSITION: u32 = FIX + 0x2400;
    const Q_DIRECTION: u32 = FIX + 0x2410;
    const Q_DIRECTION_ALT: u32 = FIX + 0x2420;
    /// The hidden return of the register-level entries.
    const OUT: u32 = FIX + 0x2500;
    /// The gatherer's journal: call count and the eight tuning floats of every call.
    const GATHER_N: u32 = FIX + 0x2600;
    const GATHER_LOG: u32 = FIX + 0x2610;

    /// The target's position slot (`+0x8`), direction slot (`+0x18`) and fallback slot
    /// (`+0x20`) point at these three fake bodies.
    const FN_POSITION: u32 = 0x0015_f568;
    const FN_DIRECTION: u32 = 0x0015_f5b0;
    const FN_DIRECTION_ALT: u32 = 0x0015_f5f8;

    fn answer(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// A hidden-return slot fake: copy the quad at `src` to `a0`.
    fn write_quad(c: &mut Cpu, src: u32) {
        let out = c.g[A0][0] as u32;
        let q = c.bus.read128(src);
        c.bus.write128(out, q);
        answer(c);
    }

    fn fake_position(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_position),
                ssx3_ee::s01::f_0015f568__generated,
            );
        }
        write_quad(c, Q_POSITION)
    }

    fn fake_direction(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_direction),
                ssx3_ee::s01::f_0015f5b0__generated,
            );
        }
        write_quad(c, Q_DIRECTION)
    }

    fn fake_direction_alt(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_direction_alt),
                ssx3_ee::s01::f_0015f5f8__generated,
            );
        }
        write_quad(c, Q_DIRECTION_ALT)
    }

    /// `GatherRiderState`: journal `f12..f19` (the tuning the camera passes).
    fn fake_gather(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gather),
                ssx3_ee::s01::f_00162568__generated,
            );
        }
        let n = c.bus.read32(GATHER_N);
        c.bus.write32(GATHER_N, n + 1);
        for i in 0..8u32 {
            let v = c.f[12 + i as usize];
            c.bus.write32(GATHER_LOG + 0x20 * (n % 4) + 4 * i, v);
        }
        answer(c)
    }

    /// `ChaseCameraAlgorithm_ctor(this)`: nothing.
    fn fake_base_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_base_ctor),
                ssx3_ee::s01::f_00162318__generated,
            );
        }
        answer(c)
    }

    /// The old `Update` enters `ComputeDesiredEye` / `ComputeLookAt` by address; the typed one
    /// calls their owned cores. Their own entries are dropped from the trace here (the old
    /// bodies then run for real, so the target slot call they make is still compared).
    fn fake_eye_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eye_entry),
                ssx3_ee::s02::f_001785f0__generated,
            );
        }
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s02::f_001785f0__generated(c)
    }

    fn fake_look_at_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_look_at_entry),
                ssx3_ee::s02::f_00178758__generated,
            );
        }
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s02::f_00178758__generated(c)
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_001785F0),
            fake_eye_entry,
            prev_cell(fake_eye_entry),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00178758),
            fake_look_at_entry,
            prev_cell(fake_look_at_entry),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162458),
            fake_chase_dtor,
            prev_cell(fake_chase_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015F568),
            fake_position,
            prev_cell(fake_position),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015F5B0),
            fake_direction,
            prev_cell(fake_direction),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015F5F8),
            fake_direction_alt,
            prev_cell(fake_direction_alt),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162568),
            fake_gather,
            prev_cell(fake_gather),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162318),
            fake_base_ctor,
            prev_cell(fake_base_ctor),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_superpipe_dtor(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s02::f_00178588__generated);
    }

    fn typed_superpipe_dtor(c: &mut Cpu) {
        store_v0(c, a_superpipe_chase_camera_algorithm_dtor);
    }

    fn old_post_race_dtor(c: &mut Cpu) {
        store_v0(c, ssx3_ee::s02::f_00178b70__generated);
    }

    fn typed_post_race_dtor(c: &mut Cpu) {
        store_v0(c, a_post_race_1_chase_camera_dtor);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Fixture: random object bytes, and flags covering zero, odd/even, sign-bit and noncanonical
    /// 64-bit high words so the whole forwarded `a1` lane and the full `v0` answer are exercised.
    fn fixture_dtor(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        const FLAGS: [u64; 8] = [
            0,
            1,
            2,
            0xffff_ffff,
            0x8000_0000,
            0x1234_5678,
            0xdead_beef_0000_0001,
            0x0000_0001_ffff_fffe,
        ];
        fill(c, r, OBJ, 0x40 / 4);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = FLAGS[(r.next_u32() as usize) % FLAGS.len()];
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// Straight-line destructor (no branches): vtable `D_0045CC50` at `+0x10` and the base
    /// destructor called with `(this, flags)`; the whole 64-bit callee result is kept.
    #[test]
    fn superpipe_chase_camera_algorithm_dtor_boundary() {
        run(
            old_superpipe_dtor,
            typed_superpipe_dtor,
            0x0017_8588,
            &fixture_dtor,
        );
    }

    /// Straight-line destructor (no branches): vtable `D_0045CBD8` at `+0x10` and the base
    /// destructor called with `(this, flags)`; the whole 64-bit callee result is kept.
    #[test]
    fn post_race_1_chase_camera_dtor_boundary() {
        run(
            old_post_race_dtor,
            typed_post_race_dtor,
            0x0017_8b70,
            &fixture_dtor,
        );
    }

    // --- Camera methods. -------------------------------------------------------------------------

    /// A moderate float: ordinary values, zeros and signs, occasionally edge bits.
    fn rf(r: &mut Rng) -> u32 {
        const OF: [f32; 12] = [
            0.0, 0.25, 0.5, 1.0, -1.0, 2.0, -2.0, 5.0, 10.0, 0.125, 3.5, -0.5,
        ];
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            OF[r.next_u32() as usize % OF.len()].to_bits()
        }
    }

    fn rvec(r: &mut Rng) -> [u32; 4] {
        [rf(r), rf(r), rf(r), rf(r)]
    }

    fn fv(v: [f32; 4]) -> [u32; 4] {
        v.map(f32::to_bits)
    }

    /// Fill a virtual table's three slots (`delta`, `fn`) for an object at `obj`; the deltas are
    /// random multiples of four so the `this` the slot gets differs from the object.
    fn put_slots(c: &mut Cpu, r: &mut Rng, obj: u32, vt: u32, slots: &[(u32, u32)]) {
        c.bus.write32(obj, vt);
        for &(slot, f) in slots {
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            c.bus.write16(vt + slot, delta);
            c.bus.write32(vt + slot + 4, f);
        }
    }

    /// A superpipe camera: random bytes, target at `+0x30`, anchor and back points.
    fn put_superpipe(c: &mut Cpu, r: &mut Rng, anchor: [u32; 4], back: [u32; 4], pos: [u32; 4]) {
        fill(c, r, CAM, 0x3c0 / 4);
        c.bus.write32(CAM + TARGET, TARGET_OBJ);
        put_vec(c, CAM + ANCHOR, anchor);
        put_vec(c, CAM + ANCHOR_BACK, back);
        put_slots(c, r, TARGET_OBJ, TARGET_VT, &[(SLOT_POSITION, FN_POSITION)]);
        put_vec(c, Q_POSITION, pos);
    }

    /// Eye and look-at fixture: random geometry (zeros, signs and edge floats), the dot products
    /// of the direction both zero and nonzero, and an anchor equal to the back point.
    fn fixture_eye(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let anchor = rvec(r);
        let back = if seed % 7 == 0 { anchor } else { rvec(r) };
        let third = rvec(r);
        put_superpipe(c, r, anchor, back, third);
        fill(c, r, OUT, 4);
        c.g[A0][0] = sx(OUT);
        c.g[A1][0] = sx(CAM);
    }

    /// Straight-line (no branches): the target's position through its slot, the old direction
    /// maths on the VU lanes, the result stored at the hidden return.
    #[test]
    fn superpipe_chase_camera_algorithm_compute_desired_eye_boundary() {
        run(
            ssx3_ee::s02::f_001785f0__generated,
            a_superpipe_chase_camera_algorithm_compute_desired_eye,
            0x0017_85f0,
            &fixture_eye,
        );
    }

    /// Straight-line: the target's position through its slot plus `D_004FF160 * -100.0f`.
    #[test]
    fn superpipe_chase_camera_algorithm_compute_look_at_boundary() {
        run(
            ssx3_ee::s02::f_00178758__generated,
            a_superpipe_chase_camera_algorithm_compute_look_at,
            0x0017_8758,
            &|c, r, seed| {
                fixture_eye(c, r, seed);
                put_vec(c, LOOK_AHEAD_VECTOR, rvec(r));
            },
        );
    }

    /// Update fixture. The anchor is one unit from the back point along x, so the eye comes out
    /// at `(pos.x - 1500, anchor.y, anchor.z, 0)`; `D_004FF160 = (15, 0, 0, 0)` makes the
    /// look-at `(pos.x - 1500, pos.y, pos.z, 0)`, so their distance is `|pos.yz - anchor.yz|`:
    /// under `1.0f` (nothing stored), between `1.0f` and `600.0f` (nothing stored), over
    /// `600.0f` (the eye pulled back). Every fourth seed is fully random instead.
    fn fixture_update(c: &mut Cpu, r: &mut Rng, seed: u32) {
        match seed % 4 {
            3 => {
                let (anchor, back, pos) = (rvec(r), rvec(r), rvec(r));
                put_superpipe(c, r, anchor, back, pos);
                put_vec(c, LOOK_AHEAD_VECTOR, rvec(r));
            }
            k => {
                let ex = (r.next_u32() % 200) as f32 - 100.0;
                let anchor = fv([ex, 2.0, -3.0, 0.0]);
                let back = fv([ex - 1.0, 2.0, -3.0, 0.0]);
                let (dy, dz) = [(0.25f32, 0.25f32), (30.0, 40.0), (600.0, 800.0)][k as usize];
                let px = (r.next_u32() % 200) as f32 - 100.0;
                let pos = fv([px, 2.0 + dy, -3.0 + dz, 0.0]);
                put_superpipe(c, r, anchor, back, pos);
                put_vec(c, LOOK_AHEAD_VECTOR, fv([15.0, 0.0, 0.0, 0.0]));
            }
        }
        c.bus.write32(GATHER_N, 0);
        c.g[A0][0] = sx(CAM);
    }

    /// Branches: look-at/eye distance under `1.0f`, between `1.0f` and `600.0f`, over `600.0f`
    /// (clamped), and random geometry; the gatherer's tuning (`f12..f19`, journalled by its
    /// fake), `this + 0`, the eye and the look-at are compared in RAM.
    #[test]
    fn superpipe_chase_camera_algorithm_update_boundary() {
        run(
            ssx3_ee::s02::f_001787e0__generated,
            a_superpipe_chase_camera_algorithm_update,
            0x0017_87e0,
            &fixture_update,
        );
    }

    /// Constructor fixture: `seed % 8` picks the direction slot's quad: long (normalised), long
    /// with a `w` lane, long along `z` only (cleared to zero: the zero direction), exactly `1.0f`
    /// (fallback slot), short with a long fallback, short with a tiny fallback (zero direction),
    /// and random.
    fn fixture_post_race_ctor(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let (direction, alt) = match seed % 8 {
            0 => (fv([3.0, 4.0, 0.0, 0.0]), rvec(r)),
            1 => (fv([1.0, 1.0, 2.0, 7.0]), rvec(r)),
            2 => (fv([0.0, 0.0, 5.0, 0.0]), rvec(r)),
            3 => (fv([1.0, 0.0, 0.0, 0.0]), fv([0.0, 2.0, 3.0, 0.5])),
            4 => (fv([0.3, 0.0, 0.2, 0.0]), fv([0.5, 0.25, 9.0, 1.0])),
            5 => (fv([0.3, 0.0, 0.2, 0.0]), fv([0.001, 0.002, 0.5, 0.0])),
            _ => (rvec(r), rvec(r)),
        };
        fill(c, r, CAM, 0x3c0 / 4);
        put_slots(
            c,
            r,
            RIDER_OBJ,
            RIDER_VT,
            &[
                (SLOT_DIRECTION, FN_DIRECTION),
                (SLOT_DIRECTION_ALT, FN_DIRECTION_ALT),
            ],
        );
        put_vec(c, Q_DIRECTION, direction);
        put_vec(c, Q_DIRECTION_ALT, alt);
        c.g[A0][0] = sx(CAM);
        c.g[A1][0] = sx(RIDER_OBJ);
    }

    /// Branches: direction slot longer than `1.0f` (normalised, called twice) or not (fallback
    /// slot); the stored direction longer than `0.01f` (scaled by `1 / length`) or not (the zero
    /// direction); the `z` lane cleared and the `w` lane kept.
    #[test]
    fn post_race_1_chase_camera_algorithm_ctor_boundary() {
        run(
            ssx3_ee::s02::f_001789e8__generated,
            a_post_race_1_chase_camera_algorithm_ctor,
            0x0017_89e8,
            &fixture_post_race_ctor,
        );
    }
}
