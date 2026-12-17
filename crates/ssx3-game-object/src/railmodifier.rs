//! `railmodifier` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-1`): the roller modifier's rigid-body helpers, replay save/load
//! bodies, pose, update and translation, and the texture-flip modifier constructor.
//!
//! The roller modifier, its rigid body/state, the replay stream, the texture-flip description and
//! the owner record stay in guest RAM at their original layouts and are reached through the named
//! offsets below. Calls into code that is still register-level (same-unit calls included) stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies'. `RollerModifier_Update` lends two private `with_frame` scratch vectors to
//! `RollerModifier_Translate`/`RollerModifier_Integrate`/`RollerModifier_GetPose` and reads the
//! pose back to build the transform matrix; the typed unit owns both that scratch buffer and the
//! producers (`RollerModifier_GetPose` and the matrix builder are in this unit).
//!
//! Floats: the roller's scalar `mul.s`/`add.s`/`sub.s`/`div.s`/`min.s`/`cvt.*`/`c.*.s` operations
//! run on [`FpuF32`] in the original order; the VU0 vector/quaternion/matrix operations use
//! [`VuF32`] in the original `vadd`/`vsub`/`vmul`/`vmula`/`vmadd`/`vopmula`/`vopmsub` order. The
//! `.lit4` constants are read from guest memory at their real `gp`-relative entries (so the
//! configurable tick step and damping decay stay visible), and read-only constants are embedded
//! at their real bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the update's `0xa0`-byte scratch frame), VU0/FPU register leftovers, stale argument registers
//! for callees that ignore them, and the old void-path `v0` leftovers. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_core::detmath;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const ROLLER_MODIFIER_SAVE_BODY: u32 = 0x0035_da00;
const ROLLER_MODIFIER_TRANSLATE: u32 = 0x0035_ed90;
const ROLLER_MODIFIER_GET_POSE: u32 = 0x0035_e770;
const ROLLER_MODIFIER_INTEGRATE: u32 = 0x0035_d340;
const ROLLER_MODIFIER_UPDATE_INERTIA: u32 = 0x0035_e248;
const ROLLER_MODIFIER_UPDATE_MOMENTUM: u32 = 0x0035_d288;
const ROLLER_MODIFIER_COLLIDE_WORLD: u32 = 0x0035_edc8;
const SPHERE_TREE_SET_TRANSFORM: u32 = 0x0032_c648;
const SPHERE_TREE_TRANSLATE: u32 = 0x0032_c630;
const BXRAND: u32 = 0x0031_77f0;
const TEX_FLIP_MODIFIER_INIT: u32 = 0x0035_f218;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004A5B64`: the app-manager pointer read through `gp + 0x2a74`.
const APPMAN_PTR_GP: u32 = 0x2a74;
/// `RollerModifier` fields.
const ROLLER_ENERGY_AVG: u32 = 0x04;
const ROLLER_TIMER: u32 = 0x20;
const ROLLER_DAMPING: u32 = 0x28;
const ROLLER_MOMENTUM: u32 = 0x50;
const ROLLER_ANGULAR: u32 = 0x60;
const ROLLER_MASS: u32 = 0x70;
const ROLLER_VELOCITY: u32 = 0xb0;
const ROLLER_SPIN: u32 = 0xc0;
const ROLLER_TREE: u32 = 0xe0;
const ROLLER_TRANSFORM: u32 = 0x240;
/// `sRmXform`/rigid-body pose offsets.
const POSE_POS: u32 = 0x00;
const POSE_QUAT: u32 = 0x10;
const ROLLER_BODY_POS: u32 = 0x30;
const ROLLER_POSE_QUAT: u32 = 0x40;
const ROLLER_COM: u32 = 0x2b0;
/// `cRigidBody` offsets relative to its base (`RollerModifier + 0x30`).
const BODY_P: u32 = 0x20;
const BODY_L: u32 = 0x30;
const BODY_INVM: u32 = 0x40;
const BODY_INV_MOI: u32 = 0x50;
const BODY_V: u32 = 0x80;
const BODY_W: u32 = 0x90;

/// `.lit4` entries read through `gp`: the blend weights, stop energy, damping decay and the
/// integrate step (`1/60` at 60 Hz).
const GP_STEP: u32 = 0x29ec;
const GP_ENERGY_NEW: u32 = 0x29e8;
const GP_ENERGY_KEEP: u32 = 0x29e4;
const GP_STOP_ENERGY: u32 = 0x29e0;
const GP_DAMPING_DECAY: u32 = 0x29dc;
const GP_INTEGRATE_STEP: u32 = 0x29d8;

/// Texture-flip fields.
const TEX_FLIP_TYPE: u32 = 0x00;
const TEX_FLIP_FIELD_04: u32 = 0x04;
const TEX_FLIP_SPEED: u32 = 0x08;
const TEX_FLIP_BASE_SPEED: u32 = 0x0c;
const TEX_FLIP_DIR: u32 = 0x10;
const TEX_FLIP_INDEX: u32 = 0x14;
const TEX_FLIP_OWNER: u32 = 0x18;
const TEX_FLIP_COUNT: u32 = 0x1c;
const TEX_FLIP_MATERIAL: u32 = 0x20;

/// Texture-flip description (`tAddTexFlipData`) fields.
const DESC_TYPE: u32 = 0x04;
const DESC_START: u32 = 0x08;
const DESC_FIELD_0C: u32 = 0x0c;
const DESC_RATE: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn write_words(c: &mut Cpu, a: u32, words: [u32; 4]) {
    for (i, w) in words.into_iter().enumerate() {
        c.bus.write32(a.wrapping_add(4 * i as u32), w);
    }
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when the body unwinds (the old prologue/epilogue).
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

/// The VU0 cross product `a x b` with the w lane zero (`opmula` / `opmsub`).
#[inline]
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The old four-lane VU0 dot product (`vaddw`/`vmul`/`vadday`/`vmaddaz`/`vmaddw`).
#[inline]
fn vu_dot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `vu0QuatRotToRM`: rotate `v` by quaternion `q` with the old `opmula`/`opmsub`/`vmulaw`/
/// `vmaddaw` sequence; the w lane is zero (from the opening `vsub.w`).
fn quat_rot(q: V4, v: V4) -> V4 {
    let c1 = vcross(q, v);
    let c2 = vcross(q, c1);
    let mut acc = [v[0] * VuF32::ONE, v[1] * VuF32::ONE, v[2] * VuF32::ONE];
    for i in 0..3 {
        acc[i] = VuF32::madd(acc[i], c1[i], q[3]);
        acc[i] = VuF32::madd(acc[i], c1[i], q[3]);
        acc[i] = VuF32::madd(acc[i], c2[i], VuF32::ONE);
    }
    [
        VuF32::madd(acc[0], c2[0], VuF32::ONE),
        VuF32::madd(acc[1], c2[1], VuF32::ONE),
        VuF32::madd(acc[2], c2[2], VuF32::ONE),
        VuF32::ZERO,
    ]
}

/// The VU0 pose-to-matrix sequence (`roller_pose_matrix`): rows 0..2 are the rotation of the
/// quaternion at `pose + 0x10`, row 3 is the raw position quad at `pose`.
fn roller_pose_matrix(c: &mut Cpu, pose: u32, out: u32) {
    let q = rdq(c, pose.wrapping_add(POSE_QUAT));
    let pos = rdq(c, pose.wrapping_add(POSE_POS));
    let [x, y, z, w] = q;
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let sq = [x2 * x, y2 * y, z2 * z];
    let sw = [x2 * w, y2 * w, z2 * w];
    let cross = [
        VuF32::madd(y2 * z, zero, zero),
        VuF32::madd(z2 * x, zero, zero),
        VuF32::madd(x2 * y, zero, zero),
    ];
    let m00 = VuF32::msub(one - sq[1], one, sq[2]);
    let m11 = VuF32::msub(one - sq[2], one, sq[0]);
    let m22 = VuF32::msub(one - sq[0], one, sq[1]);
    let m01 = VuF32::madd(zero + cross[2], one, sw[2]);
    let m12 = VuF32::madd(zero + cross[0], one, sw[0]);
    let m10 = VuF32::msub(zero + cross[2], one, sw[2]);
    let m02 = VuF32::msub(zero + cross[1], one, sw[1]);
    let m21 = VuF32::msub(zero + cross[0], one, sw[0]);
    let m20 = VuF32::madd(zero + cross[1], one, sw[1]);
    wrq(c, out.wrapping_add(0x30), pos);
    wrq(c, out, [m00, m01, m02, zero]);
    wrq(c, out.wrapping_add(0x10), [m10, m11, m12, zero]);
    wrq(c, out.wrapping_add(0x20), [m20, m21, m22, zero]);
}

/// Forward `(this, obj)` through `obj->vt[slot]` (`{i16 delta; i16; u32 fn}`) with
/// `a1 = this`, `a2 = 0x50`, `a3 = obj`, `a0 = obj + delta`.
fn forward_arg_vtable(c: &mut Cpu, this_full: u64, obj_full: u64, slot: u32) -> R<()> {
    let obj = obj_full as u32;
    let vt = c.lw(obj) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot).wrapping_add(4)) as u32;
    call_full(
        c,
        func,
        [
            sx(obj.wrapping_add(delta)),
            this_full,
            0x50,
            obj_full,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- RollerModifier_SetAngularMomentum (0x35cff0). --------------------------------------------

/// `void RollerModifier_SetAngularMomentum(cRigidBody* self, const Vec4* newW)` (0x35cff0,
/// `cRigidBody::setW`): store `*newW` as W, invert the 3x3 inverse-inertia matrix at `+0x50` by
/// the cofactor expansion, and store `L = inverse * W` (keeping W.w) at `+0x30`.
pub fn roller_modifier_set_angular_momentum(c: &mut Cpu, this: u32, new_w: u32) {
    let new_w_bits = c.bus.read128(new_w);
    c.bus.write128(this.wrapping_add(BODY_W), new_w_bits);

    let m: [FpuF32; 9] =
        std::array::from_fn(|i| rdf(c, this.wrapping_add(BODY_INV_MOI + 4 * i as u32)));
    let adj0 = m[4] * m[8] - m[5] * m[7];
    let adj1 = m[7] * m[2] - m[8] * m[1];
    let adj2 = m[1] * m[5] - m[2] * m[4];
    let det = m[0] * adj0 + m[3] * adj1 + m[6] * adj2;
    let inv_det = FpuF32::ONE.div(det);
    let adj3 = m[6] * m[5] - m[8] * m[3];
    let adj4 = m[0] * m[8] - m[2] * m[6];
    let adj5 = m[3] * m[2] - m[5] * m[0];
    let adj6 = m[3] * m[7] - m[4] * m[6];
    let adj7 = m[6] * m[1] - m[7] * m[0];
    let adj8 = m[0] * m[4] - m[1] * m[3];
    let inv = [
        adj0 * inv_det,
        adj1 * inv_det,
        adj2 * inv_det,
        adj3 * inv_det,
        adj4 * inv_det,
        adj5 * inv_det,
        adj6 * inv_det,
        adj7 * inv_det,
        adj8 * inv_det,
    ];

    let wx = rdf(c, this.wrapping_add(BODY_W));
    let wy = rdf(c, this.wrapping_add(BODY_W + 4));
    let wz = rdf(c, this.wrapping_add(BODY_W + 8));
    let ww = rdf(c, this.wrapping_add(BODY_W + 12));
    let rx = (inv[0] * wx + inv[3] * wy) + inv[6] * wz;
    let ry = (inv[1] * wx + inv[4] * wy) + inv[7] * wz;
    let rz = (inv[2] * wx + inv[5] * wy) + inv[8] * wz;
    wrq(
        c,
        this.wrapping_add(BODY_L),
        [VuF32(rx.0), VuF32(ry.0), VuF32(rz.0), VuF32(ww.0)],
    );
}

// --- RollerModifier_UpdateMomentum (0x35d288). ------------------------------------------------

/// `void RollerModifier_UpdateMomentum(cRigidBody* self)` (0x35d288,
/// `cRigidBody::updateImplicit`): `V = P * InvM` (VU0 scale) and `W = InvMOI * L` keeping L.w.
pub fn roller_modifier_update_momentum(c: &mut Cpu, this: u32) {
    let inv_m = rdf(c, this.wrapping_add(BODY_INVM));
    let p = rdq(c, this.wrapping_add(BODY_P));
    let v: V4 = std::array::from_fn(|i| p[i] * VuF32(inv_m.0));

    let lx = rdf(c, this.wrapping_add(BODY_L));
    let ly = rdf(c, this.wrapping_add(BODY_L + 4));
    let inv0 = rdf(c, this.wrapping_add(BODY_INV_MOI));
    let inv3 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x0c));
    let inv1 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x04));
    let t0 = inv0 * lx;
    let inv4 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x10));
    let t8 = inv3 * ly;
    let inv2 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x08));
    let t1 = inv1 * lx;
    let inv5 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x14));
    let t6 = inv4 * ly;
    let t0b = inv2 * lx;
    let lz = rdf(c, this.wrapping_add(BODY_L + 8));
    let t3 = inv5 * ly;
    let inv6 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x18));
    let inv7 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x1c));
    let s2 = t0 + t8;
    let inv8 = rdf(c, this.wrapping_add(BODY_INV_MOI + 0x20));
    let s1 = t1 + t6;
    let s0 = t0b + t3;
    let lw = rdf(c, this.wrapping_add(BODY_L + 12));
    let t4 = inv8 * lz;
    let t9 = inv6 * lz;
    let t5 = inv7 * lz;
    wrq(c, this.wrapping_add(BODY_V), v);
    let rz = s0 + t4;
    let rx = s2 + t9;
    let ry = s1 + t5;
    wrq(
        c,
        this.wrapping_add(BODY_W),
        [VuF32(rx.0), VuF32(ry.0), VuF32(rz.0), VuF32(lw.0)],
    );
}

// --- RollerModifier_SaveBody / LoadBody (0x35da00 / 0x35da38). --------------------------------

/// `void RollerModifier_SaveBody(RollerModifier* mod, sWScriptStream* stream)` (0x35da00):
/// forward `(mod, stream)` through the stream's vtable slot 8 with size `0x50`.
pub fn roller_modifier_save_body(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<()> {
    forward_arg_vtable(c, this_full, obj_full, 8)
}

/// `void RollerModifier_LoadBody(RollerModifier* mod, sWScriptStream* stream)` (0x35da38):
/// forward `(mod, stream)` through the stream's vtable slot `0x10` with size `0x50`.
pub fn roller_modifier_load_body(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<()> {
    forward_arg_vtable(c, this_full, obj_full, 0x10)
}

// --- RollerModifier_Save (0x35e1e0). ----------------------------------------------------------

/// `void RollerModifier_Save(RollerModifier* self, Stream* obj)` (0x35e1e0): serialize the rigid
/// body at `self+0x30` through `RollerModifier_SaveBody`, write the `0x28`-byte roller state
/// through stream slot 8, and write the instance pointer (`self+0xd0`) through slot `0x28`.
pub fn roller_modifier_save(c: &mut Cpu, self_full: u64, obj_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let obj_lo = obj_full as u32;
    call_full(
        c,
        ROLLER_MODIFIER_SAVE_BODY,
        [
            sx(self_lo.wrapping_add(ROLLER_BODY_POS)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let vt = c.lw(obj_lo) as u32;
    let delta = c.lh(vt.wrapping_add(8)) as u32;
    let func = c.lw(vt.wrapping_add(0x0c)) as u32;
    call_full(
        c,
        func,
        [
            sx(obj_lo.wrapping_add(delta)),
            sx(self_lo.wrapping_add(4)),
            0x28,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let vt = c.lw(obj_lo) as u32;
    let instance = c.lw(self_lo.wrapping_add(0xd0)) as u32;
    let delta = c.lh(vt.wrapping_add(0x28)) as u32;
    let func = c.lw(vt.wrapping_add(0x2c)) as u32;
    call_full(
        c,
        func,
        [
            sx(obj_lo.wrapping_add(delta)),
            sx(instance),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- RollerModifier_GetPose (0x35e770). -------------------------------------------------------

/// `void RollerModifier_GetPose(sRmXform* out, RollerModifier* self)` (0x35e770): return the
/// body pose at `self+0x30` with its position shifted by the rotated, negated, re-rotated
/// centre-of-mass offset (`self+0x2b0`). Returns the incoming `out` pointer.
pub fn rollermodifier_get_pose(c: &mut Cpu, dest_full: u64, self_full: u32) -> u64 {
    let dest = dest_full as u32;
    let quat = rdq(c, self_full.wrapping_add(ROLLER_POSE_QUAT));
    let pos = rdq(c, self_full.wrapping_add(ROLLER_BODY_POS));
    let com = rdq(c, self_full.wrapping_add(ROLLER_COM));
    let rot1 = quat_rot(quat, com);
    let neg = [
        rot1[0] * VuF32(0xbf80_0000),
        rot1[1] * VuF32(0xbf80_0000),
        rot1[2] * VuF32(0xbf80_0000),
        rot1[3] * VuF32(0xbf80_0000),
    ];
    let rot2 = quat_rot(quat, neg);
    let out_pos = [
        pos[0] + rot2[0],
        pos[1] + rot2[1],
        pos[2] + rot2[2],
        pos[3] + rot2[3],
    ];
    wrq(c, dest, out_pos);
    wrq(c, dest.wrapping_add(POSE_QUAT), quat);
    dest_full
}

// --- RollerModifier_Translate (0x35ed90). -----------------------------------------------------

/// `void RollerModifier_Translate(RollerModifier* self, const Vec4* off)` (0x35ed90): add `*off`
/// to the body position (`self+0x30`) and move the collision sphere tree (`self+0xe0`) by it.
pub fn roller_modifier_translate(c: &mut Cpu, this: u32, off_full: u64) -> R<()> {
    let off = off_full as u32;
    let pos = rdq(c, this.wrapping_add(ROLLER_BODY_POS));
    let b = rdq(c, off);
    let sum = [pos[0] + b[0], pos[1] + b[1], pos[2] + b[2], pos[3] + b[3]];
    wrq(c, this.wrapping_add(ROLLER_BODY_POS), sum);
    call_full(
        c,
        SPHERE_TREE_TRANSLATE,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            off_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- RollerModifier_Update (0x35e850). --------------------------------------------------------

/// The roller stops: timer 11, momenta cleared, velocities zero (the old body still computes
/// `zero * mass` and the inertia product via VU0/FPU).
fn roller_stop(c: &mut Cpu, this: u32) {
    c.bus.write32(this.wrapping_add(ROLLER_TIMER), 0x4130_0000);
    c.bus.write128(this.wrapping_add(ROLLER_MOMENTUM), 0);
    let mass = rdf(c, this.wrapping_add(ROLLER_MASS));
    let scalar = VuF32(mass.0);
    let zero_scaled: V4 = std::array::from_fn(|_| VuF32::ZERO * scalar);
    c.bus.write128(this.wrapping_add(ROLLER_ANGULAR), 0);

    let f3 = rdf(c, this.wrapping_add(0x80));
    let f9 = rdf(c, this.wrapping_add(0x8c));
    let f2 = rdf(c, this.wrapping_add(0x60));
    let f4 = rdf(c, this.wrapping_add(0x64));
    let f0 = rdf(c, this.wrapping_add(0x84));
    let f3 = f3 * f2;
    let f7 = rdf(c, this.wrapping_add(0x90));
    let f9 = f9 * f4;
    let f1 = rdf(c, this.wrapping_add(0x88));
    let f0 = f0 * f2;
    let f8 = rdf(c, this.wrapping_add(0x94));
    let f7 = f7 * f4;
    let f6 = rdf(c, this.wrapping_add(0x68));
    let f1 = f1 * f2;
    let f5 = rdf(c, this.wrapping_add(0x98));
    let f8 = f8 * f4;
    let f2b = rdf(c, this.wrapping_add(0x9c));
    let f3 = f3 + f9;
    let f4b = rdf(c, this.wrapping_add(0xa0));
    let f5 = f5 * f6;
    let f0 = f0 + f7;
    let f2b = f2b * f6;
    let f1 = f1 + f8;
    wrq(c, this.wrapping_add(ROLLER_VELOCITY), zero_scaled);
    let f4b = f4b * f6;
    let f3 = f3 + f5;
    let f0 = f0 + f2b;
    let f1 = f1 + f4b;
    let fw = rdf(c, this.wrapping_add(0x6c));
    wrq(
        c,
        this.wrapping_add(ROLLER_SPIN),
        [VuF32(f3.0), VuF32(f0.0), VuF32(f1.0), VuF32(fw.0)],
    );
}

/// One simulation step (0x35eb28..0x35ed6c): decay damping, build the linear/angular force
/// vectors at `base`/`base+0x10`, integrate, update inertia/momentum, collide and rebuild the
/// transform twice.
fn roller_step(
    c: &mut Cpu,
    this_full: u64,
    this: u32,
    base: u32,
    damping: FpuF32,
    timer: FpuF32,
    ten: FpuF32,
) -> R<()> {
    let decay = rdf(c, gp_minus(c, GP_DAMPING_DECAY));
    let zero = FpuF32::ZERO;
    let damping2 = damping * decay;
    let one = FpuF32::ONE;
    let two = FpuF32(0x4000_0000);
    let mut drag_scale = zero;
    let scaled = damping2 * ten;
    let positive = zero.le(scaled);
    c.bus.write32(this.wrapping_add(ROLLER_DAMPING), damping2.0);
    if positive {
        drag_scale = scaled.min(two);
    }

    let mass = rdf(c, this.wrapping_add(ROLLER_MASS));
    let mut f0 = timer + timer;
    let grav = FpuF32(0xc475_0000).div(mass);
    f0 = f0 + one;
    let integrate_step = rdf(c, gp_minus(c, GP_INTEGRATE_STEP));
    let factor = (drag_scale * f0).0;
    let mom = rdq(c, this.wrapping_add(ROLLER_MOMENTUM));
    let scaled_mom: V4 = std::array::from_fn(|i| mom[i] * VuF32(factor));
    let grav_vec = [VuF32::ZERO, VuF32::ZERO, VuF32(grav.0), VuF32::ZERO];
    let delta_lin: V4 = std::array::from_fn(|i| grav_vec[i] - scaled_mom[i]);
    let ang = rdq(c, this.wrapping_add(ROLLER_ANGULAR));
    let scaled_ang: V4 = std::array::from_fn(|i| ang[i] * VuF32(factor));
    let delta_ang: V4 = std::array::from_fn(|i| VuF32::ZERO - scaled_ang[i]);
    write_words(
        c,
        base,
        [
            delta_lin[0].0,
            delta_lin[1].0,
            delta_lin[2].0,
            delta_lin[3].0,
        ],
    );
    write_words(
        c,
        base.wrapping_add(0x10),
        [
            delta_ang[0].0,
            delta_ang[1].0,
            delta_ang[2].0,
            delta_ang[3].0,
        ],
    );
    c.f[12] = integrate_step.0;
    call_full(
        c,
        ROLLER_MODIFIER_INTEGRATE,
        [
            sx(this.wrapping_add(ROLLER_BODY_POS)),
            sx(base),
            sx(base.wrapping_add(0x10)),
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_UPDATE_INERTIA,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_UPDATE_MOMENTUM,
        [sx(this.wrapping_add(ROLLER_BODY_POS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_GET_POSE,
        [sx(base.wrapping_add(0x20)), this_full, 0, 0, 0, 0, 0, 0],
    )?;
    roller_pose_matrix(
        c,
        base.wrapping_add(0x20),
        this.wrapping_add(ROLLER_TRANSFORM),
    );
    c.f[12] = 0x3f80_0000;
    call_full(
        c,
        SPHERE_TREE_SET_TRANSFORM,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            sx(this.wrapping_add(ROLLER_TRANSFORM)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_COLLIDE_WORLD,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_GET_POSE,
        [sx(base.wrapping_add(0x20)), this_full, 0, 0, 0, 0, 0, 0],
    )?;
    roller_pose_matrix(
        c,
        base.wrapping_add(0x20),
        this.wrapping_add(ROLLER_TRANSFORM),
    );
    Ok(())
}

/// The energy average and then the stop or the simulation step (0x35e974..0x35ed70).
fn roller_update_body(c: &mut Cpu, this_full: u64, this: u32, base: u32) -> R<()> {
    let mass = rdf(c, this.wrapping_add(ROLLER_MASS));
    let lin = vu_dot(
        rdq(c, this.wrapping_add(ROLLER_VELOCITY)),
        rdq(c, this.wrapping_add(ROLLER_MOMENTUM)),
    );
    let ang = vu_dot(
        rdq(c, this.wrapping_add(ROLLER_SPIN)),
        rdq(c, this.wrapping_add(ROLLER_ANGULAR)),
    );
    let energy = FpuF32(lin.0) + FpuF32(ang.0);
    let inv_mass = if mass.eq_s(FpuF32::ZERO) {
        FpuF32(0xbf80_0000)
    } else {
        FpuF32::ONE.div(mass)
    };

    let hz = ssx3_game_base::tick::rate(c);
    let (lin_weight, avg_weight) = if hz == 60 {
        (
            rdf(c, gp_minus(c, GP_ENERGY_NEW)),
            rdf(c, gp_minus(c, GP_ENERGY_KEEP)),
        )
    } else {
        let k = f32::from_bits(c.bus.read32(gp_minus(c, GP_ENERGY_KEEP)));
        let k = detmath::powf(k, 60.0 / hz as f32);
        (FpuF32::from_f32(1.0 - k), FpuF32::from_f32(k))
    };
    let avg_old = rdf(c, this.wrapping_add(ROLLER_ENERGY_AVG));
    let weighted = energy * lin_weight;
    let threshold = rdf(c, gp_minus(c, GP_STOP_ENERGY));
    let kept = avg_old * avg_weight;
    let term = weighted.div(inv_mass);
    let avg_new = kept + term;
    let slow = avg_new.lt(threshold);
    c.bus
        .write32(this.wrapping_add(ROLLER_ENERGY_AVG), avg_new.0);
    let ten = FpuF32(0x4120_0000);
    let (stop, timer) = if slow {
        (true, FpuF32::ZERO)
    } else {
        let timer = rdf(c, this.wrapping_add(ROLLER_TIMER));
        (ten.le(timer), timer)
    };
    if stop {
        roller_stop(c, this);
    } else {
        let damping = rdf(c, this.wrapping_add(ROLLER_DAMPING));
        roller_step(c, this_full, this, base, damping, timer, ten)?;
    }
    Ok(())
}

/// `void RollerModifier_Update(RollerModifier* self)` (0x35e850): advance the state timer, wait
/// and reset (translate back 10, rebuild the transform), or update the energy average and run
/// the simulation step. At non-60 Hz the energy-avg blend keeps its time constant through the
/// `tick` rate (the timer and integrate step come from the patchable `.lit4` entries).
pub fn roller_modifier_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, 0xa0, |c, base| {
        let dt = rdf(c, gp_minus(c, GP_STEP));
        let timer = rdf(c, this.wrapping_add(ROLLER_TIMER)) + dt;
        let waiting = FpuF32(0x4130_0000).le(timer);
        c.bus.write32(this.wrapping_add(ROLLER_TIMER), timer.0);
        if waiting {
            let reset = FpuF32(0x4180_0000).le(timer);
            if reset {
                write_words(c, base, [0, 0, 0xc120_0000, 0]);
                call_full(
                    c,
                    ROLLER_MODIFIER_TRANSLATE,
                    [this_full, sx(base), 0, 0, 0, 0, 0, 0],
                )?;
                call_full(
                    c,
                    ROLLER_MODIFIER_GET_POSE,
                    [sx(base.wrapping_add(0x10)), this_full, 0, 0, 0, 0, 0, 0],
                )?;
                roller_pose_matrix(
                    c,
                    base.wrapping_add(0x10),
                    this.wrapping_add(ROLLER_TRANSFORM),
                );
                c.f[12] = 0x3f80_0000;
                call_full(
                    c,
                    SPHERE_TREE_SET_TRANSFORM,
                    [
                        sx(this.wrapping_add(ROLLER_TREE)),
                        sx(this.wrapping_add(ROLLER_TRANSFORM)),
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
            }
        } else {
            roller_update_body(c, this_full, this, base)?;
        }
        Ok(())
    })
}

// --- TexFlipModifier_ctor (0x35f0b8). ---------------------------------------------------------

/// `TexFlipModifier* TexFlipModifier_ctor(TexFlipModifier* self, void* desc, void* owner)`
/// (0x35f0b8): initialise the frame timer from the description, derive the playback rate from
/// `desc+0x10` and the app-manager frame ticks, pick a random start frame for a negative start
/// at `desc+8`, run `TexFlipModifier_Init`, and return the whole incoming `self`.
pub fn tex_flip_modifier_ctor(
    c: &mut Cpu,
    this_full: u64,
    desc_full: u64,
    owner_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    let clock = c.lw((c.g[GP][0] as u32).wrapping_add(APPMAN_PTR_GP)) as u32;
    c.sw(this.wrapping_add(TEX_FLIP_OWNER), owner_full);
    c.sw(this.wrapping_add(TEX_FLIP_INDEX), 0);
    c.sw(this.wrapping_add(TEX_FLIP_COUNT), 0);
    c.sw(this.wrapping_add(TEX_FLIP_MATERIAL), 0);
    let type_v = rd32(c, desc.wrapping_add(DESC_TYPE));
    c.sw(this.wrapping_add(TEX_FLIP_TYPE), type_v as u64);
    let ticks = FpuF32::from_i32(rd32(c, clock.wrapping_add(0x10)) as i32);
    let rate_raw = rd32(c, desc.wrapping_add(DESC_RATE));
    let inv_ticks = FpuF32::ONE.div(ticks);
    let rate = FpuF32(rate_raw) * inv_ticks;
    c.bus.write32(this.wrapping_add(TEX_FLIP_SPEED), rate.0);
    let dir = rd32(c, desc.wrapping_add(DESC_FIELD_0C));
    c.bus
        .write32(this.wrapping_add(TEX_FLIP_BASE_SPEED), rate.0);
    c.sw(this.wrapping_add(TEX_FLIP_FIELD_04), 0);
    c.sw(this.wrapping_add(TEX_FLIP_DIR), dir as u64);
    let zero_f = rdf(c, this.wrapping_add(TEX_FLIP_FIELD_04));
    let start_raw = rd32(c, desc.wrapping_add(DESC_START));
    let start_f = FpuF32::from_i32(start_raw as i32);
    if !start_f.lt(zero_f) {
        c.sw(this.wrapping_add(TEX_FLIP_INDEX), start_raw as u64);
    } else {
        call_full(c, BXRAND, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let rand = c.g[V0][0] as u32;
        let bits = (rand & 0x007f_ffff) | 0x3f80_0000;
        let f2 = FpuF32(bits);
        let f0 = (f2 - FpuF32::ONE) * FpuF32(0x4100_0000);
        let t = FpuF32::from_i32(f0.to_i32());
        let t = if t.lt(f0) { t + FpuF32::ONE } else { t };
        c.bus
            .write32(this.wrapping_add(TEX_FLIP_INDEX), t.to_i32() as u32);
    }
    call_full(c, TEX_FLIP_MODIFIER_INIT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_roller_modifier_set_angular_momentum(c: &mut Cpu) {
    roller_modifier_set_angular_momentum(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_roller_modifier_update_momentum(c: &mut Cpu) {
    roller_modifier_update_momentum(c, arg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

fn a_roller_modifier_save_body(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_save_body(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_roller_modifier_load_body(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_load_body(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_roller_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rollermodifier_get_pose(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rollermodifier_get_pose(c, arg64(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_roller_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_roller_modifier_translate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_translate(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_tex_flip_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_cff0,
        a_roller_modifier_set_angular_momentum,
        "RollerModifier_SetAngularMomentum",
    ),
    (
        0x0035_d288,
        a_roller_modifier_update_momentum,
        "RollerModifier_UpdateMomentum",
    ),
    (
        0x0035_da00,
        a_roller_modifier_save_body,
        "RollerModifier_SaveBody",
    ),
    (
        0x0035_da38,
        a_roller_modifier_load_body,
        "RollerModifier_LoadBody",
    ),
    (0x0035_e1e0, a_roller_modifier_save, "RollerModifier_Save"),
    (
        0x0035_e770,
        a_rollermodifier_get_pose,
        "RollerModifier_GetPose",
    ),
    (
        0x0035_e850,
        a_roller_modifier_update,
        "RollerModifier_Update",
    ),
    (
        0x0035_ed90,
        a_roller_modifier_translate,
        "RollerModifier_Translate",
    ),
    (
        0x0035_f0b8,
        a_tex_flip_modifier_ctor,
        "TexFlipModifier_ctor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier`).
    const GATE: u32 = DATA + 0x2d30;
    const MAGIC: u32 = 0x5e22_0024;

    /// This module's fixture range: `DATA + 0x3a0000 .. DATA + 0x3c0000`.
    const BASE: u32 = DATA + 0x3a_0000;
    const CFG: u32 = BASE + 0x20;
    const CFG_MODE: u32 = 0x00;
    const CFG_RAND: u32 = 0x04;
    const CFG_POSE: u32 = 0x40;
    const CFG_SLOT_OBJ: u32 = 0x60;
    const CFG_NEW_VT: u32 = 0x64;
    const CFG_INT1: u32 = 0x80;
    const CFG_INT2: u32 = 0xa0;
    const CFG_INT_F12: u32 = 0xc0;
    const CFG_VEC: u32 = 0xd0;

    const F: u32 = BASE + 0x1000;
    const SELF: u32 = F;
    const OBJ: u32 = F + 0x1000;
    const VT1: u32 = F + 0x2000;
    const VT2: u32 = F + 0x3000;
    const DESC: u32 = F + 0x4000;
    const THIS_CTOR: u32 = F + 0x5000;
    const OWNER: u32 = F + 0x6000;
    const CLOCK: u32 = F + 0x7000;
    const OUT: u32 = F + 0x8000;
    const SELF_MOM: u32 = F + 0x9000;
    const SELF_POSE: u32 = F + 0xa000;
    const DEST: u32 = F + 0xb000;
    const OFF: u32 = F + 0xc000;

    const MODE_NONE: u32 = 0;
    const MODE_UPDATE: u32 = 1;
    const MODE_SAVE: u32 = 2;

    const ENTRY_SET_W: u32 = 0x0035_cff0;
    const ENTRY_MOMENTUM: u32 = 0x0035_d288;
    const ENTRY_SAVE_BODY: u32 = 0x0035_da00;
    const ENTRY_LOAD_BODY: u32 = 0x0035_da38;
    const ENTRY_SAVE: u32 = 0x0035_e1e0;
    const ENTRY_GET_POSE: u32 = 0x0035_e770;
    const ENTRY_UPDATE: u32 = 0x0035_e850;
    const ENTRY_TRANSLATE: u32 = 0x0035_ed90;
    const ENTRY_TEX_CTOR: u32 = 0x0035_f0b8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn f32bits(v: f32) -> u32 {
        v.to_bits()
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

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_save_body(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_save_body),
                ssx3_ee::s11::f_0035da00__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bxrand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bxrand),
                ssx3_ee::s10::f_003177f0__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_RAND);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_init), ssx3_ee::s12::f_0035f218__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_translate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_translate),
                ssx3_ee::s11::f_0035ed90__generated,
            );
        }
        if c.bus.read32(CFG + CFG_MODE) == MODE_UPDATE {
            let v = c.g[A1][0] as u32;
            for i in 0..4 {
                let w = c.bus.read32(v.wrapping_add(4 * i));
                c.bus.write32(CFG + CFG_VEC + 4 * i, w);
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_pose(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_pose),
                ssx3_ee::s11::f_0035e770__generated,
            );
        }
        match c.bus.read32(CFG + CFG_MODE) {
            MODE_UPDATE => {
                let dst = c.g[A0][0] as u32;
                for i in 0..8 {
                    let w = c.bus.read32(CFG + CFG_POSE + 4 * i);
                    c.bus.write32(dst.wrapping_add(4 * i), w);
                }
            }
            MODE_SAVE => {
                let obj = c.bus.read32(CFG + CFG_SLOT_OBJ);
                let vt = c.bus.read32(CFG + CFG_NEW_VT);
                c.bus.write32(obj, vt);
            }
            _ => {}
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_integrate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_integrate),
                ssx3_ee::s11::f_0035d340__generated,
            );
        }
        if c.bus.read32(CFG + CFG_MODE) == MODE_UPDATE {
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            for i in 0..4 {
                let w1 = c.bus.read32(a1.wrapping_add(4 * i));
                let w2 = c.bus.read32(a2.wrapping_add(4 * i));
                c.bus.write32(CFG + CFG_INT1 + 4 * i, w1);
                c.bus.write32(CFG + CFG_INT2 + 4 * i, w2);
            }
            c.bus.write32(CFG + CFG_INT_F12, c.f[12]);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_inertia(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_inertia),
                ssx3_ee::s11::f_0035e248__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_momentum(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_momentum),
                ssx3_ee::s11::f_0035d288__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_collide_world(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collide_world),
                ssx3_ee::s11::f_0035edc8__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sphere_set_transform(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sphere_set_transform),
                ssx3_ee::s10::f_0032c648__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035DA00),
            fake_save_body,
            prev_cell(fake_save_body),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
            fake_bxrand,
            prev_cell(fake_bxrand),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0035F218),
            fake_init,
            prev_cell(fake_init),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035ED90),
            fake_translate,
            prev_cell(fake_translate),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035E770),
            fake_get_pose,
            prev_cell(fake_get_pose),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035D340),
            fake_integrate,
            prev_cell(fake_integrate),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035E248),
            fake_update_inertia,
            prev_cell(fake_update_inertia),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035D288),
            fake_update_momentum,
            prev_cell(fake_update_momentum),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035EDC8),
            fake_collide_world,
            prev_cell(fake_collide_world),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_0032C648),
            fake_sphere_set_transform,
            prev_cell(fake_sphere_set_transform),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x40u32 {
            put32(c, BASE + 4 * i, 0);
        }
        put32(c, CFG + CFG_MODE, MODE_NONE);
        arm(c);
        r
    }

    fn old_set_w(c: &mut Cpu) {
        ssx3_ee::s11::f_0035cff0__generated(c);
    }

    fn new_set_w(c: &mut Cpu) {
        a_roller_modifier_set_angular_momentum(c);
    }

    fn old_momentum(c: &mut Cpu) {
        ssx3_ee::s11::f_0035d288__generated(c);
    }

    fn new_momentum(c: &mut Cpu) {
        a_roller_modifier_update_momentum(c);
    }

    fn old_save_body(c: &mut Cpu) {
        ssx3_ee::s11::f_0035da00__generated(c);
    }

    fn new_save_body(c: &mut Cpu) {
        a_roller_modifier_save_body(c);
    }

    fn old_load_body(c: &mut Cpu) {
        ssx3_ee::s11::f_0035da38__generated(c);
    }

    fn new_load_body(c: &mut Cpu) {
        a_roller_modifier_load_body(c);
    }

    fn old_save(c: &mut Cpu) {
        ssx3_ee::s11::f_0035e1e0__generated(c);
    }

    fn new_save(c: &mut Cpu) {
        a_roller_modifier_save(c);
    }

    fn old_get_pose(c: &mut Cpu) {
        ssx3_ee::s11::f_0035e770__generated(c);
    }

    fn new_get_pose(c: &mut Cpu) {
        a_rollermodifier_get_pose(c);
    }

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s11::f_0035e850__generated(c);
    }

    fn new_update(c: &mut Cpu) {
        a_roller_modifier_update(c);
    }

    fn old_translate(c: &mut Cpu) {
        ssx3_ee::s11::f_0035ed90__generated(c);
    }

    fn new_translate(c: &mut Cpu) {
        a_roller_modifier_translate(c);
    }

    fn old_tex_ctor(c: &mut Cpu) {
        ssx3_ee::s12::f_0035f0b8__generated(c);
    }

    fn new_tex_ctor(c: &mut Cpu) {
        a_tex_flip_modifier_ctor(c);
    }

    // --- RollerModifier_SetAngularMomentum. ---------------------------------------------------
    // Branches/straight-line: copy *newW to W, cofactor matrix inverse (determinant and nine
    // adjugates, including singular/zero and edge floats), then L = inverse * W with W.w kept.
    // Fixture pointers include whole high garbage; output/input aliases include the matrix and
    // W storage (the input is read before W, the matrix after W).

    #[test]
    fn roller_modifier_set_angular_momentum_boundary() {
        fakes::boundary_mapped(
            old_set_w,
            new_set_w,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SET_W);
                let this = SELF;
                fill(c, &mut r, this, 0x100 / 4);
                for i in 0..0x24u32 {
                    put32(c, this + 0x50 + 4 * i, r.edge_f32());
                }
                for i in 0..8u32 {
                    put32(c, this + 0x90 + 4 * i, r.edge_f32());
                    put32(c, this + 0x30 + 4 * i, r.edge_f32());
                }
                let out = match seed % 4 {
                    0 => OUT,
                    1 => this + 0x50,
                    2 => this + 0x90,
                    _ => OUT + 0x10,
                };
                for i in 0..4u32 {
                    put32(c, out + 4 * i, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_UpdateMomentum. -----------------------------------------------------
    // Straight-line VU0 scale P*InvM and FPU inertia product InvMOI*L with L.w kept. Fixture
    // covers random edge floats in InvM, P, L and the 3x3 inverse-inertia matrix, and high
    // garbage in the pointer lane.

    #[test]
    fn roller_modifier_update_momentum_boundary() {
        fakes::boundary_mapped(
            old_momentum,
            new_momentum,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_MOMENTUM);
                let this = SELF_MOM;
                fill(c, &mut r, this, 0x100 / 4);
                for off in (0x20..0x74).step_by(4) {
                    put32(c, this + off, r.edge_f32());
                }
                for off in (0x80..0x9c).step_by(4) {
                    put32(c, this + off, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_SaveBody / LoadBody. --------------------------------------------------
    // Straight-line: whole 64-bit object/self pointers, sign-extended slot delta, function target,
    // a1=this whole, a2=0x50, a3=obj whole. The fixture has decoy data in the other slot.

    #[test]
    fn roller_modifier_save_body_boundary() {
        fakes::boundary(old_save_body, new_save_body, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SAVE_BODY);
            let obj = OBJ;
            let vt = VT1;
            put32(c, obj, vt);
            for i in 0..0x40u32 {
                put32(c, vt + 4 * i, r.next_u32());
            }
            let delta = match seed % 6 {
                0 => 0,
                1 => (-4i16) as u16 as u32,
                2 => 0x7ffc,
                3 => 0x8000,
                4 => (seed as i16 & !3) as u16 as u32,
                _ => ((-(seed as i16) & !3) as u16) as u32,
            };
            c.bus.write16(vt + 8, delta as u16);
            put32(c, vt + 0xc, fakes::FAKE + 0x40 + 0x10 * (seed % 3));
            c.bus.write16(vt + 0x10, (0x1234i16) as u16);
            put32(c, vt + 0x14, fakes::FAKE + 0x80);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = 0x1111_2222;
            c.g[A3][0] = full64(&mut r);
        });
    }

    #[test]
    fn roller_modifier_load_body_boundary() {
        fakes::boundary(old_load_body, new_load_body, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_LOAD_BODY);
            let obj = OBJ;
            let vt = VT2;
            put32(c, obj, vt);
            for i in 0..0x40u32 {
                put32(c, vt + 4 * i, r.next_u32());
            }
            let delta = match seed % 6 {
                0 => 0,
                1 => (-8i16) as u16 as u32,
                2 => 0x7ffc,
                3 => 0x8000,
                4 => (seed as i16 & !3) as u16 as u32,
                _ => ((-(seed as i16) & !3) as u16) as u32,
            };
            c.bus.write16(vt + 0x10, delta as u16);
            put32(c, vt + 0x14, fakes::FAKE + 0x60 + 0x10 * (seed % 3));
            c.bus.write16(vt + 8, (0x4321i16) as u16);
            put32(c, vt + 0xc, fakes::FAKE + 0xa0);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = 0x3333_4444;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RollerModifier_GetPose. --------------------------------------------------------------
    // Straight-line: snapshot pos/quat/COM, two quaternion rotations with the -1 scale and the
    // VU add, output at `dest` with the original quaternion. Fixture covers edge floats in all
    // inputs and destinations, plus whole high garbage in a0/a1 and aliasing destinations.

    #[test]
    fn rollermodifier_get_pose_boundary() {
        fakes::boundary_mapped(
            old_get_pose,
            new_get_pose,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_POSE);
                let this = SELF_POSE;
                fill(c, &mut r, this, 0x2b0 / 4 + 0x10 / 4);
                for off in [
                    0x30u32, 0x34, 0x38, 0x3c, 0x40, 0x44, 0x48, 0x4c, 0x2b0, 0x2b4, 0x2b8, 0x2bc,
                ] {
                    put32(c, this + off, r.edge_f32());
                }
                let dest = match seed % 4 {
                    0 => DEST,
                    1 => this + 0x30,
                    2 => this + 0x40,
                    _ => DEST + 0x10,
                };
                for i in 0..0x10u32 {
                    put32(c, dest + 4 * i, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | dest as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | this as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_Save. -----------------------------------------------------------------
    // Calls: SaveBody with a0=sx(self+0x30), a1=obj whole; stream slot 8 with sign-extended delta
    // and a2=0x28; then re-reads obj's vtable after that call (the gated fake mutates the vtable
    // pointer to VT2), reads the instance at self+0xd0 (sign-extended), and calls slot 0x28 with
    // its own delta/target. Whole high garbage is forwarded in self/obj.

    #[test]
    fn roller_modifier_save_boundary() {
        fakes::boundary(old_save, new_save, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SAVE);
            let (self_, obj) = (SELF, OBJ);
            put32(c, CFG + CFG_MODE, MODE_SAVE);
            put32(c, CFG + CFG_SLOT_OBJ, obj);
            put32(c, CFG + CFG_NEW_VT, VT2);
            put32(c, self_ + 0xd0, r.next_u32());
            put32(c, obj, VT1);
            for i in 0..0x40u32 {
                put32(c, VT1 + 4 * i, 0);
                put32(c, VT2 + 4 * i, 0);
            }
            // VT1: slot 8 calls GetPose (which mutates obj->vt to VT2).
            let d1 = match seed % 5 {
                0 => (-8i16) as u16 as u32,
                1 => 0x7ffc,
                2 => (seed as i16 & !3) as u16 as u32,
                3 => 0x8000,
                _ => 0,
            };
            c.bus.write16(VT1 + 8, d1 as u16);
            put32(c, VT1 + 0xc, ROLLER_MODIFIER_GET_POSE);
            c.bus.write16(VT1 + 0x28, 0x1234);
            put32(c, VT1 + 0x2c, fakes::FAKE + 0x70);
            // VT2 becomes the live vtable after the slot-8 call: slot 0x28 calls a miss target.
            let d2 = match seed % 5 {
                0 => 0x7ffc,
                1 => (-16i16) as u16 as u32,
                2 => 0x8000,
                3 => 0,
                _ => (seed as i16 & !3) as u16 as u32,
            };
            c.bus.write16(VT2 + 0x28, d2 as u16);
            put32(c, VT2 + 0x2c, fakes::FAKE + 0x90 + 0x10 * (seed % 3));
            c.bus.write16(VT2 + 8, 0x2222);
            put32(c, VT2 + 0xc, fakes::FAKE + 0xd0);
            c.g[A0][0] = high_bits(&mut r, seed) | self_ as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RollerModifier_Translate. ------------------------------------------------------------
    // Straight-line VU0 add of *off into self+0x30 followed by SphereTree_Translate (the real
    // generated leaf, which adds *off into self+0x160). Fixture covers edge floats, pointer
    // aliasing (off == self+0x30) and whole high garbage in a0/a1.

    #[test]
    fn roller_modifier_translate_boundary() {
        fakes::boundary(old_translate, new_translate, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TRANSLATE);
            let this = SELF;
            fill(c, &mut r, this, 0x200 / 4);
            for off in [0x30u32, 0x34, 0x38, 0x3c, 0x160, 0x164, 0x168, 0x16c] {
                put32(c, this + off, r.edge_f32());
            }
            let off_addr = if seed % 4 == 0 { this + 0x30 } else { OFF };
            for i in 0..4u32 {
                put32(c, off_addr + 4 * i, r.edge_f32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | off_addr as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RollerModifier_Update. ---------------------------------------------------------------
    // Branches: waiting (11 <= timer) and not waiting; reset (16 <= timer) vs wait; energy avg
    // slow (stop by energy) and fast; timer >= 10 stop by time vs step; mass zero vs non-zero;
    // damping negative vs positive min clamp; reset/step paths with captured stack vectors and
    // pose matrix built from varied poses; VU dot products with varied momenta/velocities. All
    // callees are gated fakes; the 60 Hz fixtures never make an event due.

    #[test]
    fn roller_modifier_update_boundary() {
        fakes::boundary(old_update, new_update, 144, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UPDATE);
            let this = SELF;
            put32(c, CFG + CFG_MODE, MODE_UPDATE);
            // The `.lit4` constants the old body reads through gp.
            put32(c, GAME_GP.wrapping_sub(GP_STEP), 0x3c88_8889);
            put32(c, GAME_GP.wrapping_sub(GP_ENERGY_NEW), 0x3d4c_cccd);
            put32(c, GAME_GP.wrapping_sub(GP_ENERGY_KEEP), 0x3f73_3333);
            put32(c, GAME_GP.wrapping_sub(GP_STOP_ENERGY), 0x461c_4000);
            put32(c, GAME_GP.wrapping_sub(GP_DAMPING_DECAY), 0x3f55_5555);
            put32(c, GAME_GP.wrapping_sub(GP_INTEGRATE_STEP), 0x3c88_8889);
            put32(c, 0x004a_5b64, 0);

            fill(c, &mut r, this, 0x2c0 / 4);
            for off in (0x30..0x50).step_by(4) {
                put32(c, this + off, r.edge_f32());
            }
            for off in (0x2b0..0x2c0).step_by(4) {
                put32(c, this + off, r.edge_f32());
            }
            for i in 0..8u32 {
                put32(c, CFG + CFG_POSE + 4 * i, r.edge_f32());
            }
            for i in 0..4u32 {
                put32(c, this + 0x50 + 4 * i, r.edge_f32());
                put32(c, this + 0x60 + 4 * i, r.edge_f32());
                put32(c, this + 0xb0 + 4 * i, r.edge_f32());
                put32(c, this + 0xc0 + 4 * i, r.edge_f32());
            }

            let kind = seed % 12;
            let (old_timer, avg_old, mass, zero_mom) = match kind {
                0 => (0.0f32, 1.0e6f32, 1.0 + (seed % 5) as f32, false),
                1 => (9.0, 1.0e6, 0.0, false),
                2 => (9.99, 1.0e6, 2.0 + (seed % 3) as f32, false),
                3 => (10.99, 50000.0, 1.5, false),
                4 => (15.5, 50000.0, 1.0, false),
                5 => (15.99, 50000.0, 3.0, false),
                6 => (12.0, 50000.0, 0.0, false),
                7 => (16.5, 50000.0, 1.0, false),
                8 => (1.0, 0.0, 1.0, true),
                9 => (1.0, 0.0, 0.0, true),
                10 => (1.0, 1.0e6, if seed % 3 == 0 { 0.0 } else { 2.5 }, false),
                _ => (1.0, 1.0e6, 1.0, false),
            };
            put32(c, this + ROLLER_TIMER, f32bits(old_timer));
            put32(c, this + ROLLER_ENERGY_AVG, f32bits(avg_old));
            put32(c, this + ROLLER_MASS, f32bits(mass));
            let damping = match seed % 7 {
                0 => -2.0f32,
                1 => 0.0,
                2 => 0.05,
                3 => 0.5,
                _ => 1.0,
            };
            put32(c, this + ROLLER_DAMPING, f32bits(damping));
            if zero_mom {
                for off in [0x50u32, 0x60, 0xb0, 0xc0] {
                    for k in 0..4u32 {
                        put32(c, this + off + 4 * k, 0);
                    }
                }
            } else if kind == 10 {
                for off in (0x50..0x74).step_by(4) {
                    put32(c, this + off, r.edge_f32());
                }
                for off in (0xb0..0xd0).step_by(4) {
                    put32(c, this + off, r.edge_f32());
                }
            } else {
                for off in [0x50u32, 0x54, 0x58, 0x5c, 0x60, 0x64, 0x68, 0x6c] {
                    put32(c, this + off, f32bits(0.25 + ((seed + off) % 5) as f32));
                }
                for off in [0xb0u32, 0xb4, 0xb8, 0xbc, 0xc0, 0xc4, 0xc8, 0xcc] {
                    put32(c, this + off, f32bits(0.5 + ((seed + off) % 3) as f32));
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexFlipModifier_ctor. ----------------------------------------------------------------
    // Branches: non-negative start id stored directly; negative start id picks a random frame
    // through BXrand (both trunc/ceil branches, including an exact-integer value); rate = desc
    // rate / (float)frameTicks with zero/large/negative ticks; the final Init call with the whole
    // self pointer and the returned whole self pointer.

    #[test]
    fn tex_flip_modifier_ctor_boundary() {
        fakes::boundary(old_tex_ctor, new_tex_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TEX_CTOR);
            let (this, desc, owner, clock) = (THIS_CTOR, DESC, OWNER, CLOCK);
            put32(c, GAME_GP.wrapping_add(APPMAN_PTR_GP), clock);
            let ticks = match seed % 6 {
                0 => 60,
                1 => 1,
                2 => 0,
                3 => 300,
                4 => u32::MAX,
                _ => r.next_u32() | 1,
            };
            put32(c, clock + 0x10, ticks);
            fill(c, &mut r, desc, 0x20 / 4);
            put32(c, desc + DESC_TYPE, r.next_u32());
            put32(c, desc + DESC_FIELD_0C, r.next_u32());
            put32(c, desc + DESC_RATE, r.edge_f32());
            let start = match seed % 8 {
                0 => 0,
                1 => 1 + (seed % 8),
                2 => u32::MAX,
                3 => 0x8000_0000,
                4 => 0x7fff_ffff,
                _ => (r.next_u32() % 0x1000) as u32,
            };
            put32(c, desc + DESC_START, start);
            let rand = match seed % 6 {
                0 => 0,
                1 => 0x7f_ffff,
                2 => 0x80_0000,
                3 => 0xffff_ffff,
                4 => 0x1234_5678,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_RAND, rand);
            fill(c, &mut r, this, 0x30 / 4);
            fill(c, &mut r, owner, 0x10 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | desc as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | owner as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }
}
