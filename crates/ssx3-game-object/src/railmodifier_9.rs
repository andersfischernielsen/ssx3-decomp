//! `railmodifier_9` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-9`): the `cRigidBody` constructor stub, motion integration,
//! contact resolution, impulse application and body initialization.
//!
//! The rigid body (`pos @ +0x00`, quaternion `@ +0x10`, momenta `@ +0x20/+0x30`, inverse mass
//! `@ +0x40`, inverse inertia `@ +0x50`, velocity `@ +0x80`, angular velocity `@ +0x90`), the
//! roller modifier's body state (`+0x04` energy, `+0x28` flag, `+0x50`/`+0xb0`/`+0x60`/`+0xc0`
//! inertia-derived rows) and the `a1` descriptor (`+0x10`/`+0x20` vectors, `+0x30` scalar) stay
//! in guest RAM at their original layouts and are reached through the named offsets below.
//! Calls into code that is still register-level (`RollerModifier_ApplyImpulse` and
//! `RollerModifier_SetAngularMomentum`, same-unit included) stay `call_full` calls by address
//! with whole 64-bit argument lanes so the call logs match the generated bodies'.
//!
//! `RollerModifier_ResolveContact` and `RollerModifier_InitBody` build their old stack scratch
//! areas with `with_frame` (`0x100` and `0x90` bytes, same offsets as the old frames) and lend the
//! arm/impulse vectors to `ApplyImpulse` and the source vector to `SetAngularMomentum` (accepted
//! Rule 4 bridges: the typed code fills the buffer and passes it to one call).
//!
//! Floats: every VU0 operation (`vmul`, `vadd`, `vsub`, dot products, `vsqrt`, `vrsqrt`, `vdiv`,
//! `vopmula`/`vopmsub` cross products and the quaternion derivative) runs on [`VuF32`] in the old
//! operation order; scalar `add.s`/`mul.s`/`div.s`/`neg.s` chains and the comparisons use
//! [`FpuF32`] (PS2 total order for `c.eq.s`/`c.lt.s`). The two GP-relative float constants
//! (`gp-0x29f0` = 5000.0 and `gp-0x2a00` = 0.001) are read from guest memory where the old bodies
//! read them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted scratch frames), the old VU0/FPU register and condition-bit leftovers, the
//! incidental void `v0` leftovers (`lq`/`qmfc2` scratch words), and stale argument registers for
//! callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `RollerModifier_ApplyImpulse(body, arm, impulse)` (0x35d908).
const APPLY_IMPULSE: u32 = 0x0035_d908;
/// `RollerModifier_SetAngularMomentum(body + 0x30, source, 10.0)` (0x35cff0).
const SET_ANGULAR_MOMENTUM: u32 = 0x0035_cff0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cRigidBody` / `RollerModifier` body fields.
const BODY_POS: u32 = 0x00;
const BODY_QUAT: u32 = 0x10;
const BODY_LIN_MOMENTUM: u32 = 0x20;
const BODY_ANG_MOMENTUM: u32 = 0x30;
const BODY_INV_MASS: u32 = 0x40;
const BODY_INV_INERTIA: u32 = 0x50;
const BODY_VEL: u32 = 0x80;
const BODY_ANG_VEL: u32 = 0x90;

/// `RollerModifier_InitBody` body fields.
const BODY_ENERGY: u32 = 0x04;
const BODY_SCALE_INPUT: u32 = 0x08;
const BODY_FLAG_28: u32 = 0x28;
const BODY_SUBBODY: u32 = 0x30;
const BODY_FACTOR_70: u32 = 0x70;
const BODY_ROW_50: u32 = 0x50;
const BODY_ROW_B0: u32 = 0xb0;
const BODY_ROW_60: u32 = 0x60;
const BODY_ROW_C0: u32 = 0xc0;

/// `a1` descriptor fields read by `RollerModifier_InitBody`.
const A1_ROW_10: u32 = 0x10;
const A1_ROW_20: u32 = 0x20;
const A1_SCALAR_30: u32 = 0x30;

/// GP-relative float constants read by the old bodies.
const GP_SCALE_5000: u32 = 0x29f0;
const GP_FRICTION_EPS: u32 = 0x2a00;

/// Old scratch offsets for the `ResolveContact` frame.
const SCRATCH_ARM: u32 = 0x00;
const SCRATCH_NORMAL_IMP: u32 = 0x20;
const SCRATCH_FRICTION_IMP: u32 = 0x40;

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
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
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

/// A quadword store (`sq`/`sqc2`: the low four address bits are ignored).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// The old VU0 cross product `a x b` (`vopmula.xyz` / `vopmsub.xyz`, `w` cleared with `vsub.w`).
#[inline]
fn vcross(a: V4, b: V4) -> V4 {
    let acc_x = a[1] * b[2];
    let acc_y = a[2] * b[0];
    let acc_z = a[0] * b[1];
    [
        VuF32::msub(acc_x, b[1], a[2]),
        VuF32::msub(acc_y, b[2], a[0]),
        VuF32::msub(acc_z, b[0], a[1]),
        // A lane minus itself: +0 - +0 is +0.
        VuF32::ZERO,
    ]
}

/// The old four-lane VU0 dot product (`vmul.xyzw`, `vadday.x`, `vmaddaz.x`, `vmaddw.x`).
#[inline]
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let one = VuF32::ZERO + VuF32::ONE;
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, one, p[2]);
    VuF32::madd(acc, one, p[3])
}

#[inline]
fn vlen(v: V4) -> VuF32 {
    VuF32::sqrt(vdot(v, v))
}

/// `MulID4A0`: `body->invI * v` with the old scalar FPU `mul.s`/`add.s` chains; `w` is copied.
fn mul_inv_inertia(c: &mut Cpu, body: u32, v: V4) -> V4 {
    let x = FpuF32(v[0].0);
    let y = FpuF32(v[1].0);
    let z = FpuF32(v[2].0);
    let w = FpuF32(v[3].0);

    let i0 = rdf(c, body.wrapping_add(BODY_INV_INERTIA));
    let i1 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 4));
    let i2 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 8));
    let i3 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0xc));
    let i4 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x10));
    let i5 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x14));
    let i6 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x18));
    let i7 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x1c));
    let i8 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x20));

    let i0x = i0 * x;
    let i3y = i3 * y;
    let rx0 = i0x + i3y;
    let i6z = i6 * z;
    let rx = rx0 + i6z;

    let i1x = i1 * x;
    let i4y = i4 * y;
    let ry0 = i1x + i4y;
    let i7z = i7 * z;
    let ry = ry0 + i7z;

    let i2x = i2 * x;
    let i5y = i5 * y;
    let rz0 = i2x + i5y;
    let i8z = i8 * z;
    let rz = rz0 + i8z;

    [VuF32(rx.0), VuF32(ry.0), VuF32(rz.0), VuF32(w.0)]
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

// --- RollerModifier_MemberCtorStub (0x35cfe8). ------------------------------------------------

/// `void* cRigidBody_cRigidBody(void* self)` (0x35cfe8, `RollerModifier_MemberCtorStub`):
/// identity constructor stub returning its whole 64-bit argument unchanged.
pub fn roller_modifier_member_ctor_stub(this: u64) -> u64 {
    this
}

// --- RollerModifier_Integrate (0x35d340). -----------------------------------------------------

/// `void cRigidBody_stepMotion(RigidBody* body, const Vec4* force, const Vec4* torque,
/// float dt)` (0x35d340, `RollerModifier_Integrate`): one explicit step of a rigid body:
/// `pos += vel * dt`, `quat += (0.5 * (0, angVel) * quat) * dt` then renormalise the quaternion,
/// `linMomentum += force * dt`, `angMomentum += torque * dt`.
pub fn roller_modifier_integrate(c: &mut Cpu, body: u32, force: u32, torque: u32, dt: FpuF32) {
    let dt = VuF32(dt.0);

    // ScaleD340(vel, dt); AddEqD340(pos, tmp).
    let vel = rdq(c, body.wrapping_add(BODY_VEL));
    let step = vscale(vel, dt);
    let pos = rdq(c, body.wrapping_add(BODY_POS));
    wrq(c, body.wrapping_add(BODY_POS), vadd(pos, step));

    // QuatDerivD340: 0.5 * (0, angVel) * quat.
    let q = rdq(c, body.wrapping_add(BODY_QUAT));
    let ang_vel = rdq(c, body.wrapping_add(BODY_ANG_VEL));
    let half = VuF32(0x3f00_0000);
    // 1 - 1 is +0.
    let zero_prod = VuF32::ZERO;
    let neg_half = VuF32::msub(zero_prod, VuF32::ONE, half);
    let prod_xyz = [q[0] * ang_vel[0], q[1] * ang_vel[1], q[2] * ang_vel[2]];
    let w_scaled = [ang_vel[0] * q[3], ang_vel[1] * q[3], ang_vel[2] * q[3]];
    let cross = vcross(ang_vel, q);

    let acc_w0 = neg_half * prod_xyz[0];
    let acc_w1 = VuF32::madd(acc_w0, neg_half, prod_xyz[1]);
    let dq_w = VuF32::madd(acc_w1, neg_half, prod_xyz[2]);
    let dq = [
        VuF32::madd(w_scaled[0] * half, cross[0], half),
        VuF32::madd(w_scaled[1] * half, cross[1], half),
        VuF32::madd(w_scaled[2] * half, cross[2], half),
        dq_w,
    ];
    let dq_step = vscale(dq, dt);

    let q_now = rdq(c, body.wrapping_add(BODY_QUAT));
    let q_next = [
        FpuF32(q_now[0].0) + FpuF32(dq_step[0].0),
        FpuF32(q_now[1].0) + FpuF32(dq_step[1].0),
        FpuF32(q_now[2].0) + FpuF32(dq_step[2].0),
        FpuF32(q_now[3].0) + FpuF32(dq_step[3].0),
    ];
    wrf(c, body.wrapping_add(BODY_QUAT), q_next[0]);
    wrf(c, body.wrapping_add(BODY_QUAT + 4), q_next[1]);
    wrf(c, body.wrapping_add(BODY_QUAT + 8), q_next[2]);
    wrf(c, body.wrapping_add(BODY_QUAT + 0xc), q_next[3]);

    // NormalizeD340: q * rsqrt(1, dot(q, q)).
    let qn = rdq(c, body.wrapping_add(BODY_QUAT));
    let one = VuF32::ZERO + VuF32::ONE;
    let sq = [qn[0] * qn[0], qn[1] * qn[1], qn[2] * qn[2], qn[3] * qn[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, one, sq[2]);
    let sum = VuF32::madd(acc, one, sq[3]);
    let factor = VuF32::rsqrt(VuF32::ONE, sum);
    let norm = vscale(qn, factor);
    wrq(c, body.wrapping_add(BODY_QUAT), norm);

    // ScaleD340(force, dt); AddEqD340(linMomentum, tmp).
    let f = rdq(c, force);
    let f_step = vscale(f, dt);
    let lin = rdq(c, body.wrapping_add(BODY_LIN_MOMENTUM));
    wrq(c, body.wrapping_add(BODY_LIN_MOMENTUM), vadd(lin, f_step));

    // ScaleD340(torque, dt); AddEqD340(angMomentum, tmp).
    let t = rdq(c, torque);
    let t_step = vscale(t, dt);
    let ang = rdq(c, body.wrapping_add(BODY_ANG_MOMENTUM));
    wrq(c, body.wrapping_add(BODY_ANG_MOMENTUM), vadd(ang, t_step));
}

// --- RollerModifier_ApplyImpulse (0x35d908). --------------------------------------------------

/// `void func_0035D908(RigidBody* body, const Vec4* arm, const Vec4* impulse)` (0x35d908,
/// `RollerModifier_ApplyImpulse`): add the impulse to the linear momentum at `+0x20` and `arm x
/// impulse` to the angular momentum at `+0x30`; then update velocity (`+0x80` = momentum *
/// invMass) and angular velocity (`+0x90` = inverse inertia * angular momentum, with `w` copied
/// from `+0x3c`).
pub fn roller_modifier_apply_impulse(c: &mut Cpu, body: u32, arm: u32, impulse: u32) {
    let lin = rdq(c, body.wrapping_add(BODY_LIN_MOMENTUM));
    let imp1 = rdq(c, impulse);
    wrq(c, body.wrapping_add(BODY_LIN_MOMENTUM), vadd(lin, imp1));

    let arm_v = rdq(c, arm);
    let imp2 = rdq(c, impulse);
    let torque = vcross(arm_v, imp2);
    let ang = rdq(c, body.wrapping_add(BODY_ANG_MOMENTUM));
    wrq(c, body.wrapping_add(BODY_ANG_MOMENTUM), vadd(ang, torque));

    let inv_mass = VuF32(rd32(c, body.wrapping_add(BODY_INV_MASS)));
    let mom = rdq(c, body.wrapping_add(BODY_LIN_MOMENTUM));
    let vel = vscale(mom, inv_mass);

    let lx = rdf(c, body.wrapping_add(BODY_ANG_MOMENTUM));
    let ly = rdf(c, body.wrapping_add(BODY_ANG_MOMENTUM + 4));
    let lz = rdf(c, body.wrapping_add(BODY_ANG_MOMENTUM + 8));

    let i0 = rdf(c, body.wrapping_add(BODY_INV_INERTIA));
    let i1 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 4));
    let i2 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 8));
    let i3 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0xc));
    let i4 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x10));
    let i5 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x14));
    let i6 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x18));
    let i7 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x1c));
    let i8 = rdf(c, body.wrapping_add(BODY_INV_INERTIA + 0x20));

    let wx0 = i0 * lx + i3 * ly;
    let wx = wx0 + i6 * lz;
    let wy0 = i1 * lx + i4 * ly;
    let wy = wy0 + i7 * lz;
    let wz0 = i2 * lx + i5 * ly;
    let wz = wz0 + i8 * lz;

    wrq(c, body.wrapping_add(BODY_VEL), vel);
    let lw = rdf(c, body.wrapping_add(BODY_ANG_MOMENTUM + 0xc));
    wrq(
        c,
        body.wrapping_add(BODY_ANG_VEL),
        [VuF32(wx.0), VuF32(wy.0), VuF32(wz.0), VuF32(lw.0)],
    );
}

// --- RollerModifier_ResolveContact (0x35d4a0). ------------------------------------------------

/// `void cRigidBody_rigidImpact(RigidBody* body, const Vec4* point, const Vec4* n,
/// float restitution, float mu)` (0x35d4a0, `RollerModifier_ResolveContact`): resolve one
/// contact. With nonzero `mu` and a tangential point speed above 0.001, apply a friction
/// impulse through `RollerModifier_ApplyImpulse` and return early when the contact then
/// separates; otherwise apply the normal impulse with `(restitution + 1)`.
pub fn roller_modifier_resolve_contact(
    c: &mut Cpu,
    body_full: u64,
    point: u32,
    normal_ptr: u32,
    restitution: FpuF32,
    mu: FpuF32,
) -> R<()> {
    let body = body_full as u32;
    with_frame(c, 0x100, |c, frame| {
        // arm = point - body.pos; stored at frame+0 for the later calls.
        let arm = vsub(rdq(c, point), rdq(c, body.wrapping_add(BODY_POS)));
        wrq(c, frame.wrapping_add(SCRATCH_ARM), arm);

        // vp = vel + angVel x arm; normalVel = dot(vp, n).
        let vp = vadd(
            rdq(c, body.wrapping_add(BODY_VEL)),
            vcross(rdq(c, body.wrapping_add(BODY_ANG_VEL)), arm),
        );
        let mut normal = rdq(c, normal_ptr);
        let normal_vel = vdot(vp, normal);
        c.f[12] = normal_vel.0;

        let mut live_normal_vel = normal_vel;
        if !mu.eq_s(FpuF32::ZERO) {
            // tangentVel = vp - n * normalVel.
            let scaled_n = vscale(normal, VuF32(normal_vel.0));
            let eps = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_FRICTION_EPS));
            let tangent = vsub(vp, scaled_n);
            let speed = vlen(tangent);
            c.f[13] = speed.0;

            if eps.lt(FpuF32(speed.0)) {
                let q_inv = VuF32::div(VuF32::ONE, speed);
                let dir = vscale(tangent, q_inv);

                let num = (-mu) * FpuF32(speed.0);
                let cross1 = vcross(arm, dir);
                let mid = mul_inv_inertia(c, body, cross1);
                let cross2 = vcross(mid, arm);
                let dot = vdot(dir, cross2);
                let inv_mass = rdf(c, body.wrapping_add(BODY_INV_MASS));
                let denom = inv_mass + FpuF32(dot.0);
                let j = num.div(denom);
                let imp = vscale(dir, VuF32(j.0));
                wrq(c, frame.wrapping_add(SCRATCH_FRICTION_IMP), imp);

                call_full(
                    c,
                    APPLY_IMPULSE,
                    [
                        body_full,
                        sx(frame) as u64,
                        sx(frame.wrapping_add(SCRATCH_FRICTION_IMP)) as u64,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;

                // Recompute the point velocity after the friction impulse.
                let point2 = rdq(c, point);
                let arm2 = vsub(point2, rdq(c, body.wrapping_add(BODY_POS)));
                let vp2 = vadd(
                    rdq(c, body.wrapping_add(BODY_VEL)),
                    vcross(rdq(c, body.wrapping_add(BODY_ANG_VEL)), arm2),
                );
                normal = rdq(c, normal_ptr);
                let normal_vel2 = vdot(vp2, normal);
                c.f[12] = normal_vel2.0;
                if FpuF32::ZERO.lt(FpuF32(normal_vel2.0)) {
                    return Ok(());
                }
                live_normal_vel = normal_vel2;
            }
        }

        // Normal impulse: j = -(restitution + 1) * normalVel / (invMass + dot(...)).
        normal = rdq(c, normal_ptr);
        let cross_n = vcross(arm, normal);
        let mid = mul_inv_inertia(c, body, cross_n);
        let cross_2 = vcross(mid, arm);
        let dot = vdot(normal, cross_2);
        let inv_mass = rdf(c, body.wrapping_add(BODY_INV_MASS));
        let denom = inv_mass + FpuF32(dot.0);
        let rest_plus_one = restitution + FpuF32::ONE;
        let num = (-rest_plus_one) * FpuF32(live_normal_vel.0);
        let j = num.div(denom);
        let imp = vscale(normal, VuF32(j.0));
        wrq(c, frame.wrapping_add(SCRATCH_NORMAL_IMP), imp);

        call_full(
            c,
            APPLY_IMPULSE,
            [
                body_full,
                sx(frame) as u64,
                sx(frame.wrapping_add(SCRATCH_NORMAL_IMP)) as u64,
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

// --- RollerModifier_InitBody (0x35dde8). ------------------------------------------------------

/// `void RollerModifier_InitBody(RollerModifier* self, const void* a1)` (0x35dde8): set up the
/// body's derived terms: the clamped factor `min(5000 / self->+0x8 + 100, 600)` written into the
/// inertia row, the inverse-inertia rows from `a1` (`+0x10`, `+0x20`, `+0x30`), the call to
/// `RollerModifier_SetAngularMomentum(self + 0x30, scratch, 10.0)`, and the two dot-product rows
/// whose sum fills `+0x4`.
pub fn roller_modifier_init_body(c: &mut Cpu, this: u32, a1_full: u64) -> R<()> {
    let body = this;
    let a1 = a1_full as u32;
    with_frame(c, 0x90, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let f0 = rdf(c, gp.wrapping_sub(GP_SCALE_5000));
        let divisor = rdf(c, body.wrapping_add(BODY_SCALE_INPUT));
        let quotient = f0.div(divisor);
        let hundred = FpuF32(0x42c8_0000);
        let mut factor = quotient + hundred;
        let six_hundred = FpuF32(0x4416_0000);
        let clamp = six_hundred.lt(factor);
        wr32(c, body.wrapping_add(BODY_FLAG_28), 0);
        if clamp {
            factor = six_hundred;
        }

        // v = (a1->+0x10) * (a1->+0x30) * 0.5, then z += factor (VU add).
        let row0 = rdq(c, a1.wrapping_add(A1_ROW_10));
        let scalar = VuF32(rd32(c, a1.wrapping_add(A1_SCALAR_30)));
        let scaled0 = vscale(row0, scalar);
        let half = VuF32::div(VuF32::ONE, VuF32(0x4000_0000));
        let vec0 = vscale(scaled0, half);
        let offset = [VuF32::ZERO, VuF32::ZERO, VuF32(factor.0), VuF32::ZERO];
        let vec = vadd(vec0, offset);

        // body+0x50 = v / body+0x70; body+0xb0 = v.
        let q = VuF32::div(
            VuF32::ONE,
            VuF32(rd32(c, body.wrapping_add(BODY_FACTOR_70))),
        );
        let scaled = vscale(vec, q);
        wrq(c, body.wrapping_add(BODY_ROW_50), scaled);
        wrq(c, body.wrapping_add(BODY_ROW_B0), vec);

        // source = (a1->+0x20) * 10.0, stored at frame+0 for the call.
        let row1 = rdq(c, a1.wrapping_add(A1_ROW_20));
        let ten = VuF32(0x4120_0000);
        let source = vscale(row1, ten);
        wrq(c, frame, source);

        call_full(
            c,
            SET_ANGULAR_MOMENTUM,
            [
                sx(body.wrapping_add(BODY_SUBBODY)) as u64,
                sx(frame) as u64,
                0x4120_0000,
                a1_full,
                0,
                0,
                0,
                0,
            ],
        )?;

        let dot1 = vdot(
            rdq(c, body.wrapping_add(BODY_ROW_B0)),
            rdq(c, body.wrapping_add(BODY_ROW_50)),
        );
        let dot2 = vdot(
            rdq(c, body.wrapping_add(BODY_ROW_C0)),
            rdq(c, body.wrapping_add(BODY_ROW_60)),
        );
        wrf(
            c,
            body.wrapping_add(BODY_ENERGY),
            FpuF32(dot1.0) + FpuF32(dot2.0),
        );
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_roller_modifier_member_ctor_stub(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c.g[V0][0] = roller_modifier_member_ctor_stub(arg64(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_roller_modifier_integrate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    roller_modifier_integrate(c, arg(c, 0), arg(c, 1), arg(c, 2), farg(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_roller_modifier_apply_impulse(c: &mut Cpu) {
    let ra = c.g[RA][0];
    roller_modifier_apply_impulse(c, arg(c, 0), arg(c, 1), arg(c, 2));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_roller_modifier_resolve_contact(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_resolve_contact(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg(c, 2),
        farg(c, 0),
        farg(c, 1),
    );
    done_void(c, ra, r);
}

fn a_roller_modifier_init_body(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_init_body(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_cfe8,
        a_roller_modifier_member_ctor_stub,
        "RollerModifier_MemberCtorStub",
    ),
    (
        0x0035_d340,
        a_roller_modifier_integrate,
        "RollerModifier_Integrate",
    ),
    (
        0x0035_d4a0,
        a_roller_modifier_resolve_contact,
        "RollerModifier_ResolveContact",
    ),
    (
        0x0035_d908,
        a_roller_modifier_apply_impulse,
        "RollerModifier_ApplyImpulse",
    ),
    (
        0x0035_dde8,
        a_roller_modifier_init_body,
        "RollerModifier_InitBody",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_9`).
    const GATE: u32 = DATA + 0x2db0;
    const MAGIC: u32 = 0x5e22_002c;

    /// This module's fixture range (DATA + 0x2c0000 .. DATA + 0x2cf000).
    const F: u32 = DATA + 0x2c_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x40;
    const CFG_MUTATE: u32 = 0x00;
    const CFG_VEL: u32 = 0x10;
    const CFG_ANG: u32 = 0x20;
    const BODY: u32 = F + 0x1000;
    const POINT: u32 = F + 0x2000;
    const NORMAL: u32 = F + 0x2100;
    const ARM: u32 = F + 0x2200;
    const IMP: u32 = F + 0x2300;
    const FORCE: u32 = F + 0x2400;
    const TORQUE: u32 = F + 0x2500;
    const A1_DATA: u32 = F + 0x2600;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_q(c: &mut Cpu, a: u32, w: [u32; 4]) {
        for (i, x) in w.into_iter().enumerate() {
            c.bus.write32(a.wrapping_add(4 * i as u32), x);
        }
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

    fn mixed_word(r: &mut Rng) -> u32 {
        if r.next_u32() % 4 == 0 {
            r.edge_f32()
        } else {
            r.f32(2.0)
        }
    }

    fn mixed_vec(r: &mut Rng) -> [u32; 4] {
        [mixed_word(r), mixed_word(r), mixed_word(r), mixed_word(r)]
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x40 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_apply_impulse(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_apply_impulse),
                ssx3_ee::s11::f_0035d908__generated,
            );
        }
        if c.bus.read32(CFG + CFG_MUTATE) != 0 {
            let body = c.g[A0][0] as u32;
            for i in 0..4u32 {
                let v = c.bus.read32(CFG + CFG_VEL + 4 * i);
                c.bus
                    .write32(body.wrapping_add(BODY_VEL).wrapping_add(4 * i), v);
                let a = c.bus.read32(CFG + CFG_ANG + 4 * i);
                c.bus
                    .write32(body.wrapping_add(BODY_ANG_VEL).wrapping_add(4 * i), a);
            }
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_angular_momentum(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_angular_momentum),
                ssx3_ee::s11::f_0035cff0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035D908),
            fake_apply_impulse,
            prev_cell(fake_apply_impulse),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035CFF0),
            fake_set_angular_momentum,
            prev_cell(fake_set_angular_momentum),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- RollerModifier_MemberCtorStub. ------------------------------------------------------
    // Leaf, no branches. The whole incoming 64-bit a0 (including high garbage) is returned.

    fn old_member_ctor_stub(c: &mut Cpu) {
        ssx3_ee::s11::f_0035cfe8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_member_ctor_stub(c: &mut Cpu) {
        a_roller_modifier_member_ctor_stub(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn roller_modifier_member_ctor_stub_boundary() {
        fakes::boundary_mapped(
            old_member_ctor_stub,
            new_member_ctor_stub,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_cfe8);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0xdead_beef_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_Integrate. ------------------------------------------------------------
    // Leaf, no branches. Edge/mixed floats cover the VU scale/add, quaternion derivative and
    // renormalisation (including edge quaternion lengths), and force/torque pointers alias body
    // fields on some seeds to exercise the old read/write order.

    fn old_integrate(c: &mut Cpu) {
        ssx3_ee::s11::f_0035d340__generated(c);
    }

    fn new_integrate(c: &mut Cpu) {
        a_roller_modifier_integrate(c);
    }

    #[test]
    fn roller_modifier_integrate_boundary() {
        fakes::boundary_mapped(
            old_integrate,
            new_integrate,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_d340);
                for i in 0..0xb0 / 4 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    c.bus.write32(BODY + 4 * i, v);
                }
                for i in 0..4 {
                    let vf = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    let vt = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    c.bus.write32(FORCE + 4 * i, vf);
                    c.bus.write32(TORQUE + 4 * i, vt);
                }
                let (force, torque) = match seed % 5 {
                    1 => (BODY.wrapping_add(BODY_LIN_MOMENTUM), TORQUE),
                    2 => (FORCE, BODY.wrapping_add(BODY_ANG_MOMENTUM)),
                    3 => (BODY.wrapping_add(BODY_VEL), BODY.wrapping_add(BODY_ANG_VEL)),
                    _ => (FORCE, TORQUE),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | BODY as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | force as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | torque as u64;
                c.g[A3][0] = full64(&mut r);
                c.f[12] = match seed % 6 {
                    0 => 0,
                    1 => 1.0f32.to_bits(),
                    2 => (-0.5f32).to_bits(),
                    3 => 0.25f32.to_bits(),
                    _ => r.edge_f32(),
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_ApplyImpulse. --------------------------------------------------------
    // Leaf, no branches. Edge/mixed body and arm/impulse vectors, plus arm/impulse aliasing body
    // fields (`+0x20`, `+0x30`, `+0x80`) to exercise the re-reads between the two momentum adds.

    fn old_apply_impulse(c: &mut Cpu) {
        ssx3_ee::s11::f_0035d908__generated(c);
    }

    fn new_apply_impulse(c: &mut Cpu) {
        a_roller_modifier_apply_impulse(c);
    }

    #[test]
    fn roller_modifier_apply_impulse_boundary() {
        fakes::boundary_mapped(
            old_apply_impulse,
            new_apply_impulse,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_d908);
                for i in 0..0xa0 / 4 {
                    let v = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    c.bus.write32(BODY + 4 * i, v);
                }
                let mut arm_ptr = ARM;
                let mut imp_ptr = IMP;
                match seed % 5 {
                    1 => imp_ptr = BODY.wrapping_add(BODY_LIN_MOMENTUM),
                    2 => arm_ptr = BODY.wrapping_add(BODY_ANG_MOMENTUM),
                    3 => imp_ptr = BODY.wrapping_add(BODY_VEL),
                    4 => arm_ptr = BODY.wrapping_add(BODY_LIN_MOMENTUM),
                    _ => {}
                }
                if arm_ptr == ARM {
                    for i in 0..4 {
                        let v = if seed % 3 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(2.0)
                        };
                        c.bus.write32(ARM + 4 * i, v);
                    }
                }
                if imp_ptr == IMP {
                    for i in 0..4 {
                        let v = if seed % 3 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(2.0)
                        };
                        c.bus.write32(IMP + 4 * i, v);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | BODY as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | arm_ptr as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | imp_ptr as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_ResolveContact. ------------------------------------------------------
    // Branches: mu == 0 (mode 0); mu != 0 with tangential speed > 0.001 and normalVel > 0 after
    // the friction call (mode 1, early return); mu != 0 with speed > 0.001 and normalVel <= 0
    // after it (mode 2, normal impulse); mu != 0 with speed <= 0.001 (mode 3, no friction call,
    // f13 set); mu key-zero as -0/denormal (mode 4, c.eq.s PS2 key and f13 left untouched);
    // mixed edge-float vectors (modes 5..7).  The fake mutates body velocity/angular velocity on
    // modes 1/2 so the post-call recomputation must re-read guest memory.

    fn old_resolve_contact(c: &mut Cpu) {
        ssx3_ee::s11::f_0035d4a0__generated(c);
    }

    fn new_resolve_contact(c: &mut Cpu) {
        a_roller_modifier_resolve_contact(c);
    }

    #[test]
    #[allow(unused_assignments)]
    fn roller_modifier_resolve_contact_boundary() {
        fakes::boundary(old_resolve_contact, new_resolve_contact, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_d4a0);
            let mode = seed % 8;
            let one = 1.0f32.to_bits();
            let mut pos = [0u32; 4];
            let mut vel = [0u32; 4];
            let mut ang_vel = [0u32; 4];
            let mut point = [0u32; 4];
            let mut normal = [one, 0, 0, 0];
            let mut mu = 0.5f32.to_bits();
            let mut rest = 0.5f32.to_bits();
            let mut mutate = false;
            let mut mut_vel = [0u32; 4];
            let mut_ang = [0u32; 4];
            match mode {
                0 => {
                    pos = [0; 4];
                    vel = [one, 2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()];
                    ang_vel = [
                        0.5f32.to_bits(),
                        (-0.25f32).to_bits(),
                        0.75f32.to_bits(),
                        0.0f32.to_bits(),
                    ];
                    point = [one, one, one, one];
                    normal = [0, one, 0, 0];
                    mu = 0;
                    rest = 0.5f32.to_bits();
                }
                1 => {
                    vel = [one, one, 0, 0];
                    point = [one, 2.0f32.to_bits(), 3.0f32.to_bits(), 0];
                    normal = [0, one, 0, 0];
                    mu = 0.5f32.to_bits();
                    rest = 0.5f32.to_bits();
                    mutate = true;
                    mut_vel = [2.0f32.to_bits(), 2.0f32.to_bits(), 0, 0];
                }
                2 => {
                    vel = [one, (-1.0f32).to_bits(), 0, 0];
                    point = [one, 2.0f32.to_bits(), 3.0f32.to_bits(), 0];
                    normal = [0, one, 0, 0];
                    mu = 0.5f32.to_bits();
                    rest = 0.5f32.to_bits();
                    mutate = true;
                    mut_vel = [2.0f32.to_bits(), (-2.0f32).to_bits(), 0, 0];
                }
                3 => {
                    vel = [0; 4];
                    point = [one, 2.0f32.to_bits(), 3.0f32.to_bits(), 0];
                    normal = [0, one, 0, 0];
                    mu = 0.5f32.to_bits();
                    rest = 0.5f32.to_bits();
                }
                4 => {
                    vel = [one, 2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()];
                    ang_vel = [0.5f32.to_bits(), (-0.25f32).to_bits(), 0.75f32.to_bits(), 0];
                    point = [one, one, one, one];
                    normal = [0, one, 0, 0];
                    mu = if (seed / 8) % 2 == 0 {
                        0x8000_0000
                    } else {
                        0x0000_0001
                    };
                    rest = 0.5f32.to_bits();
                }
                _ => {
                    pos = mixed_vec(&mut r);
                    vel = mixed_vec(&mut r);
                    ang_vel = mixed_vec(&mut r);
                    point = mixed_vec(&mut r);
                    normal = mixed_vec(&mut r);
                    mu = match seed % 3 {
                        0 => one,
                        1 => r.f32(2.0),
                        _ => r.edge_f32(),
                    };
                    rest = match seed % 4 {
                        0 => 0.5f32.to_bits(),
                        1 => one,
                        _ => r.edge_f32(),
                    };
                }
            }
            put_q(c, BODY + BODY_POS, pos);
            put_q(c, BODY + BODY_VEL, vel);
            put_q(c, BODY + BODY_ANG_VEL, ang_vel);
            if mode >= 5 {
                for off in [
                    BODY_INV_MASS,
                    BODY_INV_INERTIA,
                    BODY_INV_INERTIA + 4,
                    BODY_INV_INERTIA + 8,
                    BODY_INV_INERTIA + 0xc,
                    BODY_INV_INERTIA + 0x10,
                    BODY_INV_INERTIA + 0x14,
                    BODY_INV_INERTIA + 0x18,
                    BODY_INV_INERTIA + 0x1c,
                    BODY_INV_INERTIA + 0x20,
                    BODY_ANG_MOMENTUM + 0xc,
                ] {
                    put32(c, BODY + off, r.edge_f32());
                }
            } else {
                put32(c, BODY + BODY_INV_MASS, 2.0f32.to_bits());
                let vals = [1.0f32, 0.25, -0.5, 0.75, 2.0, -1.0, 0.5, 1.5, -0.25];
                for (i, v) in vals.iter().enumerate() {
                    put32(c, BODY + BODY_INV_INERTIA + 4 * i as u32, v.to_bits());
                }
                put32(c, BODY + BODY_ANG_MOMENTUM + 0xc, 0.25f32.to_bits());
            }
            put_q(c, POINT, point);
            put_q(c, NORMAL, normal);
            c.f[12] = rest;
            c.f[13] = mu;
            put32(c, GAME_GP.wrapping_sub(GP_FRICTION_EPS), 0x3a83_126f);
            put32(c, CFG + CFG_MUTATE, mutate as u32);
            for i in 0..4u32 {
                put32(c, CFG + CFG_VEL + 4 * i, mut_vel[i as usize]);
                put32(c, CFG + CFG_ANG + 4 * i, mut_ang[i as usize]);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BODY as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | POINT as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | NORMAL as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- RollerModifier_InitBody. ------------------------------------------------------------
    // Branches: clamp `600 < 5000/body[+8] + 100` taken (body[+8] = 1), not taken (100, and
    // equality at 10), plus edge/mixed body and a1 descriptor floats and whole a1 forwarded to
    // the SetAngularMomentum call (a0..a3 and the untouched f12/f13).

    fn old_init_body(c: &mut Cpu) {
        ssx3_ee::s11::f_0035dde8__generated(c);
    }

    fn new_init_body(c: &mut Cpu) {
        a_roller_modifier_init_body(c);
    }

    #[test]
    fn roller_modifier_init_body_boundary() {
        fakes::boundary(old_init_body, new_init_body, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_dde8);
            put32(c, GAME_GP.wrapping_sub(GP_SCALE_5000), 0x459c_4000);
            for i in 0..0xd0 / 4 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(10.0)
                };
                c.bus.write32(BODY + 4 * i, v);
            }
            let mass = match seed % 4 {
                0 => 1.0f32.to_bits(),
                1 => 100.0f32.to_bits(),
                2 => 10.0f32.to_bits(),
                _ => r.edge_f32(),
            };
            put32(c, BODY + BODY_SCALE_INPUT, mass);
            for i in 0..0x40 / 4 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(5.0)
                };
                c.bus.write32(A1_DATA + 4 * i, v);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | BODY as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | A1_DATA as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
