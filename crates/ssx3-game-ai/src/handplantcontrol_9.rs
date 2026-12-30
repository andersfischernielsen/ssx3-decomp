//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-9`): the hand-plant and wipeout-sub state constructors
//! (`cHandplantMotion::cHandplantMotion`, `cWipeoutControl::cWipeoutControl`), `RiderAnim_dtor`,
//! `RiderHandplantState_Setup` (`cHandplantMotion_init`) and `RiderHandplantState_Exit`.
//!
//! Guest state stays in guest RAM at its address and layout (the register-level rider code still
//! reads it), through the named offsets below; the rider's named fields go through the typed
//! rider (`read_rider`/`with_rider`). Calls into code that is still register-level are
//! `gcall`s by address, so the call logs match the old bodies'.
//!
//! The constructors: a gcc 2.9x constructor of an object with a virtual `cRider` base. With the
//! in-charge flag the rider base is constructed in place (`this + rider_at`, linked at
//! `this + rider_ptr`); then the rider's three vtable words are pointed at the class' own. As a
//! base subobject (flag zero) the script-object vtable (0x48 bytes) and the rider vtable (0xb0
//! bytes) are copied into lent guest memory ([`ssx3_game_base::scratch::lend`], `+0` and
//! `+0x50`), their `this` deltas (the halfword at `+8` of each) adjusted by the subobject offset,
//! and the rider's vtable words (`+0x6e8`, `+0x6c0`) pointed at the copies. The rider keeps
//! pointers into that memory after the constructor returned (their values are observable guest
//! state), so the lent block has the old frame's size (0x130) and the copies its offsets.
//!
//! `Setup`: the rider's pose and the spline end points are copied into the state, the
//! approach direction, tangent speed and rail flag are computed, the toeside side comes from the
//! forward vector of the ideal orientation and the flattened spline normal, and the snap rotation
//! (axis, angle and rate over the duration) from the rider's orientation to the ideal one. The
//! two words `Math_SinCos` writes are lent for each call and read back at once; the rest of the
//! old frame's scratch is Rust values.
//!
//! Floats: FPU arithmetic and compares go through [`FpuF32`], the VU0 macro code (the subtract,
//! the four-lane dot, `vsqrt`, `vrsqrt` normalise, the outer product, the quaternion product, the
//! scale by `Q`) through [`VuF32`] lane by lane in the old instruction order. `f12` is set exactly
//! where the old body sets it for `Math_Asin`, `Math_SinCos` and `Math_Sin`.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`/`ra`/`f20`-`f22`, VU0
//! register / accumulator / Q leftovers, event delivery inside the vtable copy loops, and the
//! stale argument registers the callees do not read (`a1`-`a3` of the math calls, `a1` and up of
//! `UpdateVelocity`). Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{read_handplant_motion, with_handplant_motion};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_Asin(f12)` (the result in `f0`), `Math_SinCos(&sin, &cos)` (the angle in `f12`) and
/// `Math_Sin(f12)` (the result in `f0`).
const MATH_ASIN: u32 = 0x0031_c128;
const MATH_SIN_COS: u32 = 0x0031_be50;
const MATH_SIN: u32 = 0x0031_bf60;

// --- Constructors. -----------------------------------------------------------------------------

/// What differs between the constructors: where the `cRider` lives in the object, where the
/// pointer to it is kept (the part's `_vb$6cRider` word: `set_vbase`/`vbase`), and the class'
/// own vtables (`0x460000 - script_vt`, `- rider_vt`).
struct CtorLayout {
    rider_at: u32,
    rider_ptr: u32,
    script_vt: u32,
    rider_vt: u32,
}

const HANDPLANT_LAYOUT: CtorLayout = CtorLayout {
    rider_at: 0xb0,
    rider_ptr: 0xa0,
    script_vt: 0x6a40,
    rider_vt: 0x69f8,
};

const WIPEOUT_SUB_LAYOUT: CtorLayout = CtorLayout {
    rider_at: 0x90,
    rider_ptr: 0x80,
    script_vt: 0x73f0,
    rider_vt: 0x73a8,
};

/// The base the vtables are addressed from (`lui 0x46`).
const VT_BASE: u32 = 0x46_0000;
/// The script rider's vtable (shared by every class), `VT_BASE - 0x6470`.
const SCRIPT_RIDER_VT: u32 = 0x6470;
/// The rider's vtable words: the script object, the script rider and the rider itself.
const R_SCRIPT_OBJ_VT: u32 = 0x6e8;
const R_SCRIPT_RIDER_VT: u32 = 0x6d0;
const R_VT: u32 = 0x6c0;
/// The constructor's lent block (the old frame's size, so the dangling links keep their values),
/// and what is copied into it: the script-object vtable (0x48 bytes) at `+0`, the rider vtable
/// (0xb0 bytes) at `+0x50`; the `this` delta is the halfword at `+8`.
const CTOR_FRAME: u32 = 0x130;
const SCRIPT_VT_SIZE: u32 = 0x48;
const RIDER_VT_COPY: u32 = 0x50;
const RIDER_VT_SIZE: u32 = 0xb0;
const VT_DELTA: u32 = 0x8;

/// `T* T_ctor(T* this, bool inChrg)`: the rider base and its vtables; returns `this`.
fn rider_ctor(c: &mut Cpu, this: u32, in_chrg: u32, l: &CtorLayout) -> R<u32> {
    if in_chrg != 0 {
        let rider = this.wrapping_add(l.rider_at);
        set_vbase(c, this.wrapping_add(l.rider_ptr), rider);
        crate::rider_24::call_rider_ctor(c, rider)?;
    }
    let rider = vbase(c, this.wrapping_add(l.rider_ptr));
    let script_vt = VT_BASE.wrapping_sub(l.script_vt);
    let rider_vt = VT_BASE.wrapping_sub(l.rider_vt);
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), script_vt);
    wr32(
        c,
        rider.wrapping_add(R_SCRIPT_RIDER_VT),
        VT_BASE.wrapping_sub(SCRIPT_RIDER_VT),
    );
    wr32(c, rider.wrapping_add(R_VT), rider_vt);
    if in_chrg == 0 {
        // A base subobject: where the whole object starts, from the rider's address.
        let delta = this.wrapping_sub(rider.wrapping_sub(l.rider_at));
        lend(c, CTOR_FRAME, |c, buf| {
            // The script-object vtable to `buf`, its delta adjusted; the rider points at the copy.
            for i in 0..SCRIPT_VT_SIZE / 4 {
                let w = rd32(c, script_vt.wrapping_add(4 * i));
                wr32(c, buf.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), buf);
            let d = c.lhu(script_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(buf.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
            // The rider vtable to `buf + 0x50`, likewise.
            let copy = buf.wrapping_add(RIDER_VT_COPY);
            for i in 0..RIDER_VT_SIZE / 4 {
                let w = rd32(c, rider_vt.wrapping_add(4 * i));
                wr32(c, copy.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_VT), copy);
            let d = c.lhu(rider_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(copy.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
        });
    }
    Ok(this)
}

/// `RiderWipeoutSub* RiderWipeoutSub_ctor(this, bool inChrg)` (0x142388,
/// `cWipeoutControl::cWipeoutControl`): the rider base at `this+0x90` (linked at `this+0x80`).
pub fn rider_wipeout_sub_ctor(c: &mut Cpu, this: u32, in_chrg: u32) -> R<u32> {
    rider_ctor(c, this, in_chrg, &WIPEOUT_SUB_LAYOUT)
}

/// `RiderHandplantState* RiderHandplantState_ctor(this, bool inChrg)` (0x141480,
/// `cHandplantMotion::cHandplantMotion`): the rider base at `this+0xb0` (linked at `this+0xa0`).
pub fn rider_handplant_state_ctor(c: &mut Cpu, this: u32, in_chrg: u32) -> R<u32> {
    rider_ctor(c, this, in_chrg, &HANDPLANT_LAYOUT)
}

// --- RiderAnim_dtor. ---------------------------------------------------------------------------

/// `void cRiderAnim::~cRiderAnim(this, flags)` (0x144610): runs the `AnimController` destructor
/// on `this`; the flags register goes on to it untouched. Returns what it returned.
pub fn rider_anim_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    ssx3_game_animation::rideranimbase::call_anim_controller_dtor(c, this, flags)
}

// --- RiderHandplantState_Exit. -----------------------------------------------------------------

/// `RiderHandplantState` (`HandplantMotion`): the rider (`+0xa0`) is the part's `_vb$6cRider`
/// word, read with `vbase` (typed once the handler adopts it).
const S_RIDER: u32 = 0xa0;

/// `void RiderHandplantState_Exit(RiderHandplantState* self)` (0x139178): runs
/// `RiderHandplantState_UpdateVelocity` and stores the quad it leaves at `this+0x10` into the
/// rider's velocity.
pub fn rider_handplant_state_exit(c: &mut Cpu, this: u32) -> R<()> {
    c.lend_whole(&[this], |c| {
        crate::handplantcontrol_15::call_update_velocity(c, this)
    })?;
    let q = lanes(read_handplant_motion(c, this, |m| m.exit_vel));
    let rider = vbase(c, this.wrapping_add(S_RIDER));
    with_rider(c, rider, |x| x.velocity = floats(q));
    Ok(())
}

// --- RiderHandplantState_Setup. ----------------------------------------------------------------

/// The pose's bone list (0x20-byte entries), and the spline hit's fields.
#[cfg(test)]
const MODEL_BONES: u32 = ssx3_game_animation::animmodel::MODEL_BONES;
const HIT_POS: u32 = 0x0;
const HIT_NORMAL: u32 = 0x10;
const HIT_OBJ: u32 = 0x58;
const OBJ_FLAGS: u32 = 0x1c;

/// Game constants at fixed addresses: the exit velocity, the rider's X axis (`t4vect_XAxis`) and
/// the cross operand.
const EXIT_VEL_CONST: u32 = 0x004f_f120;
const X_AXIS_CONST: u32 = 0x004f_f140;
const CROSS_AXIS_CONST: u32 = 0x004f_f160;

/// `.lit4` constants at `gp - off`: 0.001 (the axis length threshold), then pi/2 and 1e-5 for the
/// snap angle (the negative-`w` branch reads its own copies).
const LIT_LEN_EPS: u32 = 0x7218;
const LIT_HALF_PI: u32 = 0x7214;
const LIT_ANGLE_EPS: u32 = 0x7210;
const LIT_HALF_PI_NEG: u32 = 0x720c;
const LIT_ANGLE_EPS_NEG: u32 = 0x7208;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const NEG_HALF: FpuF32 = FpuF32(0xbf00_0000);
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);

/// One rotation step: `ideal = (sin(a) * axis, cos(a)) * ideal` with `a = asin(min(len, 1)) / 2`
/// and `axis = raw / len` (through `Q = 1 / len`); `Math_SinCos` fills two lent words.
fn snap_step(c: &mut Cpu, raw: V4, len: FpuF32, ideal: V4) -> R<V4> {
    let q = VuF32::div(VuF32::ONE, vu(len));
    let axis = [raw[0] * q, raw[1] * q, raw[2] * q];
    c.f[12] = len.min(FpuF32::ONE).0;
    gcall(c, MATH_ASIN, NO_ARGS)?;
    let asin = FpuF32(c.f[0]);
    c.f[12] = (asin * HALF).0;
    let (sin, cos) = lend(c, 0x10, |c, at| {
        gcall(c, MATH_SIN_COS, [at, at.wrapping_add(4)])?;
        Ok((rdf(c, at), rdf(c, at.wrapping_add(4))))
    })?;
    let rot: V4 = [
        vu(sin * fp(axis[0])),
        vu(sin * fp(axis[1])),
        vu(sin * fp(axis[2])),
        vu(cos),
    ];
    Ok(qmul(rot, ideal))
}

/// `void RiderHandplantState_Setup(RiderHandplantState* this, sHit* hit, float duration /*f12*/)`
/// (`cHandplantMotion_init`, 0x138ba0). Copies the rider's pose and the spline end points into
/// the state, the approach direction, the tangent speed and rail flag, the toeside side from the
/// forward vector and the spline normal, and the snap rotation (axis, angle and rate over the
/// duration) from the rider's orientation to the ideal one.
pub fn rider_handplant_state_setup(c: &mut Cpu, this: u32, hit: u32, duration: FpuF32) -> R<()> {
    // The spline's copies.
    let rider = vbase(c, this.wrapping_add(S_RIDER));
    let init_pos = read_rider(c, rider, |x| x.position);
    let exit_vel = rdq(c, EXIT_VEL_CONST);
    let spline_dir = rdq(c, hit.wrapping_add(HIT_NORMAL));
    let spline_pos = rdq(c, hit.wrapping_add(HIT_POS));
    with_handplant_motion(c, this, |m| {
        m.init_pos = init_pos;
        m.exit_vel = floats(exit_vel);
        m.spline_dir = floats(spline_dir);
        m.spline_pos = floats(spline_pos);
    });

    // ApproachDir = Normalize(SplinePos - bone), bone = pose bones[index].
    let (pose, index) = read_rider(c, rider, |x| (x.anim_model, x.bone_head as u32));
    let Some(bone) = skel_bone(c, pose, index) else {
        (c.hooks.fatal)(
            c,
            0x0013_8ba0,
            "RiderHandplantState_Setup: skeleton array missing or bone past its block",
        );
        return Ok(());
    };
    let bone_pos = [
        VuF32(bone[0]),
        VuF32(bone[1]),
        VuF32(bone[2]),
        VuF32(bone[3]),
    ];
    let approach = vnormalize(vsub(spline_pos, bone_pos));
    with_handplant_motion(c, this, |m| {
        m.enter_sec = duration.to_f32();
        m.approach_dir = floats(approach);
        m.elapsed_sec = 0.0;
    });

    // InitTangentSpeed = Dot(rider velocity, SplineDir).
    let velocity = lanes(read_rider(c, rider, |x| x.velocity));
    let tangent_speed = f32::from_bits(vdot(velocity, spline_dir).0);
    with_handplant_motion(c, this, |m| m.init_tangent_speed = tangent_speed);

    // IsRailSpline = hit->obj ? hit->obj->flags & 1 : 0.
    let obj = rd32(c, hit.wrapping_add(HIT_OBJ));
    let rail = if obj == 0 {
        0
    } else {
        rd32(c, obj.wrapping_add(OBJ_FLAGS)) & 1
    };
    with_handplant_motion(c, this, |m| m.is_rail_spline = rail as i32);

    // The ideal orientation starts as the rider's; the first rotation turns it about
    // Cross(up, cross operand) when that axis is longer than 0.001.
    let len_eps = lit(c, LIT_LEN_EPS);
    let (orient, up) = read_rider(c, rider, |x| (x.rotation, x.matrix[2]));
    let mut ideal = lanes(orient);
    let up = lanes(up);
    let cross_operand = rdq(c, CROSS_AXIS_CONST);
    let cross = vcross(up, cross_operand);
    let len = fp(VuF32::sqrt(vdot(cross, cross)));
    if len_eps.lt(len) {
        ideal = snap_step(c, cross, len, ideal)?;
    }

    // fwd from the ideal orientation, the flat spline normal n, and
    // IsToeside = Dot(n, fwd) < 0.
    let (ix, iy, iz, iw) = (fp(ideal[0]), fp(ideal[1]), fp(ideal[2]), fp(ideal[3]));
    let yy_zz = iy * iy + iz * iz;
    let fwd_x = FpuF32::ONE - (yy_zz + yy_zz);
    let xz_wy = ix * iz - iw * iy;
    let fwd_z = xz_wy + xz_wy;
    let xy_wz = ix * iy + iw * iz;
    let fwd_y = xy_wz + xy_wz;
    let fwd: V4 = [vu(fwd_x), vu(fwd_y), vu(fwd_z), VuF32::ZERO];
    let dir = spline_dir;
    let flat = [dir[0], dir[1], VuF32::ZERO, dir[3]];
    let mut normal = vnormalize(flat);
    let toeside = fp(vdot(normal, fwd)).lt(FpuF32::ZERO);
    with_handplant_motion(c, this, |m| m.is_toeside = toeside as i32);
    if toeside {
        let flip = vu(MINUS_ONE);
        normal = [
            normal[0] * flip,
            normal[1] * flip,
            normal[2] * flip,
            normal[3] * flip,
        ];
    }
    // The rider's flag flips the toeside side.
    if read_rider(c, rider, |x| x.is_riding_fakie) != 0 {
        with_handplant_motion(c, this, |m| m.is_toeside ^= 1);
    }

    // axis = Cross(fwd, n); the second rotation turns fwd onto n when that axis is longer
    // than 0.001.
    let cross2 = vcross(fwd, normal);
    let len2 = fp(VuF32::sqrt(vdot(cross2, cross2)));
    if len_eps.lt(len2) {
        ideal = snap_step(c, cross2, len2, ideal)?;
    }

    // Snap rotation: delta = ideal * Conj(rider orientation); its angle from w.
    let o = lanes(read_rider(c, rider, |x| x.rotation));
    let conj: V4 = [vu(-fp(o[0])), vu(-fp(o[1])), vu(-fp(o[2])), o[3]];
    let delta = qmul(ideal, conj);
    let w = fp(delta[3]);
    let (angle, to_axis, factor) = if FpuF32::ZERO.lt(w) {
        // w > 0: ang = (pi/2 - Asin(min(w, 1))) * 2.
        c.f[12] = w.min(FpuF32::ONE).0;
        gcall(c, MATH_ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        let half_pi = lit(c, LIT_HALF_PI);
        let eps = lit(c, LIT_ANGLE_EPS);
        let d = half_pi - asin;
        let angle = d + d;
        (angle, eps.le(angle), HALF)
    } else {
        // w <= 0: ang = (pi/2 - Asin(-max(w, -1))) * 2.
        c.f[12] = (-w.max(MINUS_ONE)).0;
        gcall(c, MATH_ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        let half_pi = lit(c, LIT_HALF_PI_NEG);
        let eps = lit(c, LIT_ANGLE_EPS_NEG);
        let d = half_pi - asin;
        let angle = d + d;
        (angle, eps.le(angle), NEG_HALF)
    };
    with_handplant_motion(c, this, |m| m.snap_rotation_rate = angle.to_f32());
    if to_axis {
        // SnapRotationAxis = deltaRot.xyz / Sin(ang * +-0.5).
        c.f[12] = (angle * factor).0;
        gcall(c, MATH_SIN, NO_ARGS)?;
        let sin = FpuF32(c.f[0]);
        let q = VuF32::div(VuF32::ONE, vu(sin));
        let axis: V4 = [delta[0] * q, delta[1] * q, delta[2] * q, VuF32::ZERO * q];
        with_handplant_motion(c, this, |m| m.snap_rotation_axis = floats(axis));
    } else {
        // SnapRotationAxis = t4vect_XAxis.
        let x_axis = rdq(c, X_AXIS_CONST);
        with_handplant_motion(c, this, |m| m.snap_rotation_axis = floats(x_axis));
    }

    // SnapRotationRate /= EnterSec.
    with_handplant_motion(c, this, |m| {
        let rate = FpuF32::from_f32(m.snap_rotation_rate);
        let enter = FpuF32::from_f32(m.enter_sec);
        m.snap_rotation_rate = rate.div(enter).to_f32();
    });
    Ok(())
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    rdf(c, a)
}

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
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

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// The four-lane dot product the old code builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `a / |a|` through `vrsqrt` (Q = 1 / sqrt(dot)) and a scale by Q.
fn vnormalize(a: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(a, a));
    [a[0] * q, a[1] * q, a[2] * q, a[3] * q]
}

/// `opmula` then `opmsub` and `w = w - w`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the old body builds in `vf8`: the vector part is
/// `a.xyz * b.w + b.xyz * a.w + a.xyz x b.xyz` (accumulated in that order), `w` is
/// `a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

// --- Register adapters. ------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_handplant_state_ctor(c: &mut Cpu) {
    adapt(c, e_rider_handplant_state_ctor)
}

fn e_rider_handplant_state_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_handplant_state_ctor(c, a.w(0), a.w(1))?))
}

fn a_rider_wipeout_sub_ctor(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_ctor)
}

fn e_rider_wipeout_sub_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_wipeout_sub_ctor(c, a.w(0), a.w(1))?))
}

fn a_rider_anim_dtor(c: &mut Cpu) {
    adapt(c, e_rider_anim_dtor)
}

fn e_rider_anim_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_anim_dtor(c, a.w(0), a.w(1))?))
}

fn a_rider_handplant_state_setup(c: &mut Cpu) {
    adapt(c, e_rider_handplant_state_setup)
}

fn e_rider_handplant_state_setup(c: &mut Cpu, a: &Args) -> Done {
    let duration = a.f(0);
    rider_handplant_state_setup(c, a.w(0), a.w(1), duration)?;
    Ok(Out::VOID)
}

fn a_rider_handplant_state_exit(c: &mut Cpu) {
    adapt(c, e_rider_handplant_state_exit)
}

fn e_rider_handplant_state_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_state_exit(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderHandplantState_Setup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_handplant_state_setup(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00138ba0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_handplant_state_setup)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let duration = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_handplant_state_setup(c, x0, x1, duration);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_1480,
        a_rider_handplant_state_ctor,
        "RiderHandplantState_ctor",
    ),
    (
        0x0014_2388,
        a_rider_wipeout_sub_ctor,
        "RiderWipeoutSub_ctor",
    ),
    (0x0014_4610, a_rider_anim_dtor, "RiderAnim_dtor"),
    (
        0x0013_8ba0,
        a_rider_handplant_state_setup,
        "RiderHandplantState_Setup",
    ),
    (
        0x0013_9178,
        a_rider_handplant_state_exit,
        "RiderHandplantState_Exit",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, elf_image, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::vbase::VbPtr;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x63e0;
    const MAGIC: u32 = 0x5e07_003e;

    /// The state, its rider, the pose model, the bones, the spline hit and its object.
    const THIS: u32 = DATA + 0x2_0000;
    /// `HandplantMotion` offsets the fixtures read and write raw.
    const S_EXIT_VEL: u32 = 0x10;
    const S_SNAP_AXIS: u32 = 0x70;
    const S_IS_TOESIDE: u32 = 0x94;
    const RIDER: u32 = DATA + 0x2_1000;
    const MODEL: u32 = DATA + 0x2_2000;
    const BONES: u32 = DATA + 0x2_3000;
    const HIT: u32 = DATA + 0x2_4000;
    const OBJ: u32 = DATA + 0x2_5000;
    /// The constructor fixtures: the object and the rider a base subobject points at.
    const CTHIS: u32 = DATA + 0x2_6000;
    const CRIDER: u32 = DATA + 0x2_7000;
    /// Where the wrappers leave the result register for the oracle.
    const RESULT: u32 = DATA + 0x2_8000;
    /// When nonzero, the answer (`f0`) of the `Math_Asin` fake.
    const FX_ASIN: u32 = DATA + 0x2_8100;

    const SEEDS: u32 = 400;

    /// Half the seeds: the part's `_vb$6cRider` word at `at` is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw access of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    /// The rider offsets the fixtures write raw.
    const RD_INIT_POS: u32 = 0x110;
    const RD_ORIENT: u32 = 0x120;
    const RD_UP: u32 = 0x1c0;
    const RD_TOESIDE_FLIP: u32 = 0x320;
    const RD_POSE: u32 = 0x780;
    const RD_BONE_INDEX: u32 = 0x8a8;
    const RD_VELOCITY: u32 = 0x1e0;

    thread_local! {
        /// The callees of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert(target);
        });
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fb(x: u32) -> f64 {
        f32::from_bits(x) as f64
    }

    fn bf(x: f64) -> u32 {
        (x as f32).to_bits()
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    record($addr);
                    $body
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake answers from its arguments only (the oracle compares the target, `a0`-`a3`,
    // `f12` and `f13` of every call); `UpdateVelocity` writes the exit velocity the state's
    // `Exit` hands on, `Math_SinCos` the sine and cosine the setup reads back.
    gated_fakes! {
        fake_rider_ctor s00 OVERRIDE_0011B698 f_0011b698__generated 0x0011_b698 |c| answer(c, 0);
        fake_update_velocity s01 OVERRIDE_00139548 f_00139548__generated 0x0013_9548 |c| {
            let this = c.g[A0][0] as u32;
            for i in 0..4u32 {
                let w = fakes::mix((this as u64) << 8 ^ i as u64) as u32;
                c.bus.write32(this + S_EXIT_VEL + 4 * i, w);
            }
            answer(c, 0)
        };
        fake_anim_dtor s10 OVERRIDE_00311958 f_00311958__generated 0x0031_1958 |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated 0x0031_c128 |c| {
            let f12 = c.f[12];
            let fixed = c.bus.read32(FX_ASIN);
            c.f[0] = if fixed != 0 {
                fixed
            } else {
                bf(fb(f12).clamp(-1.0, 1.0).pasin())
            };
            answer(c, 0)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated 0x0031_be50 |c| {
            let (a0, a1, f12) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.f[12]);
            c.bus.write32(a0, bf(fb(f12).psin()));
            c.bus.write32(a1, bf(fb(f12).pcos()));
            answer(c, 0)
        };
        fake_sin s10 OVERRIDE_0031BF60 f_0031bf60__generated 0x0031_bf60 |c| {
            let f12 = c.f[12];
            c.f[0] = bf(fb(f12).psin());
            answer(c, 0)
        };
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    // --- The constructors. -----------------------------------------------------------------

    /// The fixture: the object at a random 16-byte offset in its window; odd seeds in charge
    /// (`a1` nonzero: the rider base built in place), even seeds a base subobject (`a1` zero, the
    /// rider pointer at the rider fixture at a random offset). Random vtable sources (the
    /// script-object 0x48 bytes and the rider 0xb0 bytes, so the delta halfwords and the copies
    /// are checked) and a random stack.
    fn ctor_setup(c: &mut Cpu, seed: u32, pc: u32, l: &CtorLayout) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        arm(c);
        c.pc = pc;
        let this = CTHIS + 0x10 * (r.next_u32() % 8);
        fill(c, &mut r, this, 0x100);
        fill(c, &mut r, CRIDER, 0x800);
        fill(c, &mut r, VT_BASE - l.script_vt, SCRIPT_VT_SIZE);
        fill(c, &mut r, VT_BASE - l.rider_vt, RIDER_VT_SIZE);
        let in_charge = seed % 2 == 1;
        if !in_charge {
            let rider = CRIDER + 0x10 * (r.next_u32() % 16);
            c.bus.write32(this + l.rider_ptr, rider);
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = if in_charge {
            sx(1 + r.next_u32() % 3)
        } else {
            0
        };
        stale_vbase(c, &mut r, this + l.rider_ptr);
    }

    fn store_result(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    fn new_handplant_ctor(c: &mut Cpu) {
        a_rider_handplant_state_ctor(c);
        store_result(c);
    }

    fn new_wipeout_ctor(c: &mut Cpu) {
        a_rider_wipeout_sub_ctor(c);
        store_result(c);
    }

    /// `RiderHandplantState_ctor`: in charge (the rider constructed at `this+0xb0`, the pointer
    /// stored) and as a base subobject (both vtable copies and their delta halfwords, the
    /// rider's vtable words pointing into the 0x130 frame); the result is `this`.
    #[test]
    fn rider_handplant_state_ctor_boundary() {
        fakes::boundary_mapped(
            new_handplant_ctor,
            SEEDS,
            &|c, seed| ctor_setup(c, seed, 0x0014_1480, &HANDPLANT_LAYOUT),
            fakes::kernel_map,
            &[],
        );
    }

    /// `RiderWipeoutSub_ctor`: the same two paths with this class' offsets and vtables.
    #[test]
    fn rider_wipeout_sub_ctor_boundary() {
        fakes::boundary_mapped(
            new_wipeout_ctor,
            SEEDS,
            &|c, seed| ctor_setup(c, seed, 0x0014_2388, &WIPEOUT_SUB_LAYOUT),
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderAnim_dtor. -------------------------------------------------------------------

    fn new_dtor(c: &mut Cpu) {
        a_rider_anim_dtor(c);
        store_result(c);
    }

    /// `RiderAnim_dtor`: forwards `this` and the flags register to the `AnimController` dtor
    /// (flags zero and nonzero) and returns its answer.
    #[test]
    fn rider_anim_dtor_boundary() {
        fakes::boundary_mapped(
            new_dtor,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x144610, 0);
                arm(c);
                c.pc = 0x0014_4610;
                c.g[A0][0] = sx(CTHIS + 0x10 * (r.next_u32() % 64));
                c.g[A1][0] = if seed % 3 == 0 {
                    0
                } else {
                    sx(r.next_u32() & 7)
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderHandplantState_Exit. ---------------------------------------------------------

    fn new_exit(c: &mut Cpu) {
        a_rider_handplant_state_exit(c);
    }

    /// `Exit`: `UpdateVelocity` (its fake writes a new exit velocity into the state) and the
    /// copy of that quad into the rider's velocity.
    #[test]
    fn rider_handplant_state_exit_boundary() {
        fakes::boundary_mapped(
            new_exit,
            100,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x139178, 0);
                arm(c);
                c.pc = 0x0013_9178;
                fill(c, &mut r, THIS, 0x100);
                fill(c, &mut r, RIDER, 0x300);
                c.bus.write32(THIS + S_RIDER, RIDER);
                c.g[A0][0] = sx(THIS);
                stale_vbase(c, &mut r, THIS + S_RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderHandplantState_Setup. --------------------------------------------------------

    fn rand_vec(r: &mut Rng) -> [u32; 4] {
        [r.f32(4.0), r.f32(4.0), r.f32(4.0), r.f32(4.0)]
    }

    fn rand_quat(r: &mut Rng) -> [u32; 4] {
        [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)]
    }

    /// Twice the game's cross operand (its cross product with it is zero).
    fn cross_axis_doubled(c: &mut Cpu) -> [u32; 4] {
        let mut v = [0u32; 4];
        for (i, lane) in v.iter_mut().take(3).enumerate() {
            let d = f32::from_bits(c.bus.read32(CROSS_AXIS_CONST + 4 * i as u32));
            *lane = (d * 2.0).to_bits();
        }
        v
    }

    /// By `seed % 6` (and `seed / 6` for the rider's flip flag):
    /// - 0 and 5: random orientation, `up`, normal and the rest;
    /// - 1: the rider's orientation is the identity (so is the ideal one), `up` along the cross
    ///   operand (the first rotation off) and the normal along +X (the second one off, not
    ///   toeside): `w = 1`, the angle below 1e-5, the X axis;
    /// - 2: the orientation is zero (so `w = 0`: the negative-`w` branch), `up` and the normal as
    ///   in 1, and the `Math_Asin` fake answers the branch's own pi/2 (the angle is zero: the X
    ///   axis);
    /// - 3: as 1 with the normal along -X (the toeside side, the normal flipped);
    /// - 4: the orientation is zero with a random `up` and normal (`w = 0`, a big angle: the
    ///   axis from `Math_Sin`, the rotations on).
    fn setup_fixture(c: &mut Cpu, seed: u32) {
        setup_fixture_with(c, seed, false);
    }

    /// The constants `Setup` documents, for the typed-side checks that need the game's values
    /// (the synthetic image holds hash words there, and the axes are zero): 0.001, pi/2 and 1e-5
    /// (both branches' copies, equal as in the game), `t4vect_XAxis` and the cross operand
    /// `t4vect_ZAxis`.
    fn put_setup_constants(c: &mut Cpu) {
        let gp = c.g[GP][0] as u32;
        crate::difftest::put_equal_floats(
            c,
            &[
                (gp - LIT_LEN_EPS, 0.001),
                (gp - LIT_HALF_PI, std::f32::consts::FRAC_PI_2),
                (gp - LIT_ANGLE_EPS, 1e-5),
                (gp - LIT_HALF_PI_NEG, std::f32::consts::FRAC_PI_2),
                (gp - LIT_ANGLE_EPS_NEG, 1e-5),
            ],
        );
        put_vec(c, X_AXIS_CONST, [0x3f80_0000, 0, 0, 0]);
        put_vec(c, CROSS_AXIS_CONST, [0, 0, 0x3f80_0000, 0]);
    }

    /// [`setup_fixture`], with the game's constants written first when `constants` is set.
    fn setup_fixture_with(c: &mut Cpu, seed: u32, constants: bool) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x138ba0, 0);
        elf_image(c);
        if constants {
            put_setup_constants(c);
        }
        arm(c);
        c.pc = 0x0013_8ba0;
        fill(c, &mut r, THIS, 0xb0);
        fill(c, &mut r, RIDER, 0x900);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(HIT);
        // Duration: positive, and zero on some seeds (the final division by zero).
        c.f[12] = if seed % 11 == 0 {
            0
        } else {
            (0.25f32 + (seed % 8) as f32 * 0.5).to_bits()
        };

        let mode = seed % 6;
        let (orientation, up, dir) = match mode {
            1 => (
                [0, 0, 0, 0x3f80_0000],
                cross_axis_doubled(c),
                [0x3f80_0000, 0, 0, 0],
            ),
            2 => ([0; 4], cross_axis_doubled(c), [0x3f80_0000, 0, 0, 0]),
            3 => (
                [0, 0, 0, 0x3f80_0000],
                cross_axis_doubled(c),
                [0xbf80_0000, 0, 0, 0],
            ),
            4 => ([0; 4], rand_vec(&mut r), rand_vec(&mut r)),
            _ => (rand_quat(&mut r), rand_vec(&mut r), rand_vec(&mut r)),
        };
        let fixed_asin = if mode == 2 {
            let gp = c.g[GP][0] as u32;
            c.bus.read32(gp - LIT_HALF_PI_NEG)
        } else {
            0
        };
        c.bus.write32(FX_ASIN, fixed_asin);
        put_vec(c, RIDER + RD_ORIENT, orientation);
        put_vec(c, RIDER + RD_INIT_POS, rand_vec(&mut r));
        put_vec(c, RIDER + RD_VELOCITY, rand_vec(&mut r));
        put_vec(c, RIDER + RD_UP, up);
        c.bus
            .write32(RIDER + RD_TOESIDE_FLIP, u32::from((seed / 6) % 2 == 1));
        c.bus.write32(RIDER + RD_POSE, MODEL);
        c.bus.write32(RIDER + RD_BONE_INDEX, r.next_u32() % 3);
        c.bus.write32(MODEL + MODEL_BONES, BONES);
        c.note_block(BONES, 0x100);
        for i in 0..0x40 {
            c.bus.write32(BONES + 4 * i, r.f32(4.0));
        }
        c.bus.write32(THIS + S_RIDER, RIDER);
        // The spline hit: position, normal, and an object (random flags) or none.
        put_vec(c, HIT + HIT_POS, rand_vec(&mut r));
        put_vec(c, HIT + HIT_NORMAL, dir);
        let obj = if seed % 3 == 0 { 0 } else { OBJ };
        c.bus.write32(HIT + HIT_OBJ, obj);
        c.bus.write32(OBJ + OBJ_FLAGS, r.next_u32());
        stale_vbase(c, &mut r, THIS + S_RIDER);
    }

    fn new_setup(c: &mut Cpu) {
        a_rider_handplant_state_setup(c);
    }

    /// `Setup`. By seed: the rail flag from no object, an object with bit 0 set and one with it
    /// clear (random flags); the first rotation on (random `up`) and off (`up` along the cross
    /// operand); the toeside side from the sign of the dot product (random seeds, and the fixed
    /// -X normal), with the rider's flip flag set and clear; the second rotation on (random
    /// normals) and off (identity or zero ideal, normal along +-X); the snap angle from `w > 0`
    /// (random orientations, the identity) and `w <= 0` (the zero orientation); the axis from
    /// `Math_Sin` (a big angle) and from the X axis constant (an angle below 1e-5, in both
    /// branches); a zero duration. Not reached: `w <= 0` from a nonzero orientation (the old
    /// code's products are `|q|^2` times a cosine of at most a half turn).
    #[test]
    fn rider_handplant_state_setup_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(new_setup, SEEDS, &setup_fixture, fakes::kernel_map, &[]);
        if !matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        ) {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [0x0031_c128u32, 0x0031_be50, 0x0031_bf60] {
                assert!(h.contains(&target), "{target:#x} not reached");
            }
        });
    }

    /// Typed side only: the identity and zero cases keep the X axis; the toeside side is the
    /// mode's (3) xor the rider's flip flag.
    #[test]
    fn rider_handplant_state_setup_identity() {
        for seed in [1u32, 7, 13, 2, 8, 3, 9] {
            let mut c = crate::difftest::fresh();
            setup_fixture_with(&mut c, seed, true);
            a_rider_handplant_state_setup(&mut c);
            let x_axis: Vec<u32> = (0..4).map(|i| c.bus.read32(X_AXIS_CONST + 4 * i)).collect();
            let axis: Vec<u32> = (0..4)
                .map(|i| c.bus.read32(THIS + S_SNAP_AXIS + 4 * i))
                .collect();
            assert_eq!(axis, x_axis, "seed {seed}");
            let toeside = c.bus.read32(THIS + S_IS_TOESIDE);
            let flip = c.bus.read32(RIDER + RD_TOESIDE_FLIP);
            let expect = u32::from(seed % 6 == 3) ^ flip;
            assert_eq!(toeside, expect, "seed {seed}");
        }
    }
}
