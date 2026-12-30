//! `src/ai/control/handplantcontrol.cpp` and `src/ai/rider.cpp`, native (cluster n7, list
//! `list-n7-ai-rider-14`): `Rider_UpdateOrientation` (`cRider_alignRiderAxis`) and
//! `Rider_DrawShadow` (`cRider_RenderShadow`).
//!
//! The rider is the typed `Rider` (named fields through `read_rider`/`with_rider`); the shadow object, the model's bone table, the graphics manager and its render
//! state stack stay in guest RAM at their layout, through the named offsets below. Every
//! temporary the old bodies round-tripped through their stack frames (quaternions, the shadow
//! centre and up vector, the colours) is a Rust value; only what a register-level callee reads or
//! writes through a pointer is lent guest memory ([`ssx3_game_base::scratch::lend`]):
//! `Rider_UpdateOrientation` lends the quaternion `Quat_FromTwoVectors` rotates in place
//! (`*quat = rotation * *quat`, so the rider's quaternion is copied in first and read back right
//! after) and the two words of each `Math_SinCos`; `Rider_DrawShadow`'s setup lends one 0xa0 block
//! for all of its calls (the centre, up, matrix, corner and colour buffers at the old frame's
//! offsets), since the graphics manager may keep a pointer it was handed until the shadow pass.
//!
//! Floats: the FPU code (the quaternion axis, the heading, the angles, the compares) goes through
//! [`FpuF32`] in the old instruction order; the VU0 macro code (the quaternion products, the
//! cross products, the heading rotated into the target frame, the axis scaled by `1 / sin`, the
//! shadow centre) through [`VuF32`] lane by lane. `.lit4` constants are read through `gp` as the
//! old bodies do (the tick step follows the tick rate by itself, so nothing is converted).
//!
//! Not reproduced on purpose: cycle charges, the old frames' saves (`s0`..`s2`, `f20`..`f24`,
//! `ra`), VU0 register/accumulator/Q leftovers, FCC and FPR leftovers, the stale argument
//! registers the old bodies left for callees that do not read them (including `t0` of the
//! vtable calls), and the stack scratch words no callee reads (the unused `w` lanes of the
//! shadow centre and up vector). Kernel services: none.

use crate::abi::{arg, farg};
use crate::call::{Unwound, gcall, gvcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::matrix_math::quat_from_two_vectors_at;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

const DRAW_SHADOW_ENTRY: u32 = 0x0012_2898;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `Quat_FromTwoVectors(Quat* quat, const Vec3* from, const Vec3* to)`: `*quat = rotation * *quat`
/// (called by value: `quat_from_two_vectors_at`).
#[cfg(test)]
const QUAT_FROM_TWO_VECTORS: u32 = 0x0031_bb30;
/// The rider's `ground_normal`: the `up` most callers pass.
const R_GROUND_NORMAL: u32 = 0x370;
/// `float Math_Atan(float)`, `Math_Asin`, `Math_Sin` (`f12` in, `f0` out).
const MATH_ATAN: u32 = 0x0031_c228;
const MATH_ASIN: u32 = 0x0031_c128;
const MATH_SIN: u32 = 0x0031_bf60;
/// `void Math_SinCos(float x /*f12*/, float* sin, float* cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `void Rider_BuildWorldMatrix(Rider*)`.
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `BoaderShadow_ComputeProjection(shadow, centre, up, light_dir, bones /*t0*/, 0 /*t1*/)`.
const SHADOW_COMPUTE_PROJECTION: u32 = 0x0037_4d00;
/// `RiderModel_RenderShadow(model, 3, &colour_a, &colour_b)`.
const RIDER_MODEL_RENDER_SHADOW: u32 = 0x0031_0948;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The model's bone table (`+0x30`, 0x40 bytes a bone, the translation at `+0x30`).
#[cfg(test)]
const M_BONES: u32 = 0x30;
/// The shadow object: projection matrix (`+0x110`, four quadwords), the two corners (`+0x150`,
/// `+0x160`) and the texture handle (`+0x170`).
const SH_MATRIX: u32 = 0x110;
const SH_MIN: u32 = 0x150;
const SH_MAX: u32 = 0x160;
const SH_TEXTURE: u32 = 0x170;
/// The graphics manager (`gp - 0x854`): the render state stack top (`+0xe84`, 0x14-byte entries)
/// and the v-table (`+0x10d8`).
const GP_RENDERER: u32 = 0x854;
const GM_STATE_TOP: u32 = 0xe84;
const GM_VTABLE: u32 = 0x10d8;
const STATE_SIZE: u32 = 0x14;
/// The light direction (0, 0, -1), built once, and the word at `gp + 0x1b10` that says it was.
const LIGHT_DIR: u32 = 0x004a_5e40;
const GP_LIGHT_BUILT: u32 = 0x1b10;

/// The static zero vector and the reference axis (`.bss`, written at boot).
const ZERO_VEC4: u32 = 0x004f_f120;
const REF_AXIS: u32 = 0x004f_f140;

/// `.lit4` words (`gp - off`): -pi/2, pi/2, pi (added), pi (subtracted), then pi/2 and 1e-5 for the
/// positive half, pi/2 and 1e-5 for the negative half, and the seconds per tick.
const LIT_NEG_HALF_PI: u32 = 0x78e8;
const LIT_HALF_PI_A: u32 = 0x78e4;
const LIT_PI_ADD: u32 = 0x78e0;
const LIT_PI_SUB: u32 = 0x78dc;
const LIT_HALF_PI_B: u32 = 0x78d8;
const LIT_EPS_A: u32 = 0x78d4;
const LIT_HALF_PI_C: u32 = 0x78d0;
const LIT_EPS_B: u32 = 0x78cc;
const LIT_TICK_STEP: u32 = 0x78c8;
/// The shadow darkness with a main state (0.3) and the second colour's channel value.
const LIT_DARKNESS: u32 = 0x78c0;
const LIT_COLOUR_B: u32 = 0x78bc;

/// 0.5, -0.5 and -1.0.
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const NEG_HALF: FpuF32 = FpuF32(0xbf00_0000);
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);

/// The block `Rider_DrawShadow`'s setup lends (the old frame held its buffers up to `sp+0xa0`).
const SHADOW_FRAME: u32 = 0xa0;
const FR_CENTRE: u32 = 0x00;
const FR_UP: u32 = 0x10;
const FR_SCRATCH: u32 = 0x20;
const FR_MIN: u32 = 0x60;
const FR_MAX: u32 = 0x70;
const FR_COLOUR_A: u32 = 0x80;
const FR_COLOUR_B: u32 = 0x90;

/// Graphics manager v-table slots (byte offsets): begin shadow state, end, texture, texture
/// matrix, projection corners, restore.
const VT_STATE_BEGIN: u32 = 0xf8;
const VT_STATE_END: u32 = 0x100;
const VT_SET_TEXTURE: u32 = 0x1a8;
const VT_AFTER_MODEL: u32 = 0x1b0;
const VT_SET_UV: u32 = 0x1b8;
const VT_SET_PROJECTION: u32 = 0x328;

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

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = gp(c).wrapping_sub(off);
    rdf(c, a)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fpu(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the cross product `a x b` (`w = 0`).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the old body builds in `vf8` (`vf4 = a`, `vf5 = b`): the
/// vector part is `a.xyz * b.w + b.xyz * a.w + a.xyz x b.xyz` (accumulated in that order), `w` is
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

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The rider's orientation quaternion (x y z w).
fn rider_rotation(c: &mut Cpu, rider: u32) -> V4 {
    lanes(read_rider(c, rider, |r| r.rotation))
}

// --- Rider_UpdateOrientation. ------------------------------------------------------------------

/// `void Rider_UpdateOrientation(Rider* rider, const Vec4* up, const Vec4* heading, float rate
/// /*f12*/, float maxTurn /*f13*/)` (0x00121aa0): turns the rider's orientation toward a target:
/// the quaternion that brings the rider's local Z axis onto `up`, then (unless `heading` is the
/// zero vector) spun about `up` to face `heading` (the atan of the heading rotated into the target
/// frame). The rotation from the current to the target orientation is limited to
/// `min(maxTurn, angle * rate)` per second (times the tick step) about its axis (the reference
/// axis when it is tiny), applied to the rider's quaternion, and the world matrix rebuilt.
pub fn rider_update_orientation(
    c: &mut Cpu,
    rider: u32,
    up: u32,
    heading: u32,
    rate: FpuF32,
    max_turn: FpuF32,
) -> R<()> {
    // The rider's local Z axis in world space (w = 0), and the quaternion the callee
    // rotates in place (lent).
    let rotation = rider_rotation(c, rider);
    let [x, y, z, w] = rotation.map(fpu);
    let xx = x * x;
    let yy = y * y;
    let zy = z * y;
    let wx = w * x;
    let zx = z * x;
    let wy = w * y;
    let sq2 = xx + yy;
    let sq2 = sq2 + sq2;
    let ay = zy - wx;
    let ay = ay + ay;
    let az = FpuF32::ONE - sq2;
    let ax = zx + wy;
    let ax = ax + ax;
    let [qx, qy, qz, qw] = rotation;
    let current = Vec4 {
        x: qx,
        y: qy,
        z: qz,
        w: qw,
    };
    c.f[12] = rate.0;
    c.f[13] = max_turn.0;
    // `Quat_FromTwoVectors` with both directions by value: the axis, and `up`, usually the
    // rider's own `ground_normal` (typed), else read through its pointer.
    let from = [ax.0, ay.0, az.0, 0];
    let to = if up == rider.wrapping_add(R_GROUND_NORMAL) {
        read_rider(c, rider, |r| r.ground_normal.map(f32::to_bits))
    } else {
        c.peek_at(&[up], |c| {
            let q = c.bus.read128(up);
            std::array::from_fn(|i| (q >> (32 * i)) as u32)
        })
    };
    let (value, mut target) = lend(c, 0x10, |c, at| {
        c.bus.write128(at, current.to_bits());
        let value = quat_from_two_vectors_at(c, at, from, to)?;
        Ok((value, rdq(c, at)))
    })?;
    // What the old callee left in `v0`.
    let q = value
        .iter()
        .rev()
        .fold(0u128, |q, &w| (q << 32) | u128::from(w));
    c.g[V0] = [q as u64, (q >> 64) as u64];

    // Is `heading` the zero vector? (It may lie inside the air predictor: guess_land_velocity.)
    let mut differs = false;
    for i in 0..4u32 {
        let h = c.peek_at(&[heading], |c| rdf(c, heading.wrapping_add(4 * i)));
        let k = rdf(c, ZERO_VEC4.wrapping_add(4 * i));
        if !h.eq_s(k) {
            differs = true;
            break;
        }
    }
    if differs {
        // The heading rotated into the target frame: h - 2 w (q x h) + 2 q x (q x h).
        let h = c.peek_at(&[heading], |c| rdq(c, heading));
        let cr = vcross(target, h);
        let d = vcross(target, cr);
        let mut rot = [FpuF32::ZERO; 2];
        for i in 0..2 {
            let acc = h[i] * VuF32::ONE;
            let acc = VuF32::msub(acc, cr[i], target[3]);
            let acc = VuF32::msub(acc, cr[i], target[3]);
            let acc = VuF32::madd(acc, d[i], VuF32::ONE);
            rot[i] = fpu(VuF32::madd(acc, d[i], VuF32::ONE));
        }
        let (hx, hy) = (rot[0], rot[1]);
        // The yaw: minus the heading angle in -pi..pi.
        let yaw = if !hy.eq_s(FpuF32::ZERO) {
            c.f[12] = hx.div(hy).0;
            gcall(c, MATH_ATAN, NO_ARGS)?;
            let mut a = FpuF32(c.f[0]);
            if hy.lt(FpuF32::ZERO) {
                if FpuF32::ZERO.lt(hx) {
                    let pi = lit(c, LIT_PI_ADD);
                    a = a + pi;
                } else {
                    let pi = lit(c, LIT_PI_SUB);
                    a = a - pi;
                }
            }
            c.f[12] = a.0;
            -a
        } else if hx.eq_s(FpuF32::ZERO) {
            -hx
        } else if FpuF32::ZERO.le(hx) {
            let k = lit(c, LIT_HALF_PI_A);
            -k
        } else {
            let k = lit(c, LIT_NEG_HALF_PI);
            -k
        };

        // Spin the target about `up` by the yaw.
        c.f[12] = (yaw * HALF).0;
        let (sin, cos) = sin_cos(c)?;
        let [ux, uy, uz] = if up == rider.wrapping_add(R_GROUND_NORMAL) {
            read_rider(c, rider, |r| {
                [0, 1, 2].map(|i| FpuF32::from_f32(r.ground_normal[i]))
            })
        } else {
            c.peek_at(&[up], |c| [0, 4, 8].map(|k| rdf(c, up.wrapping_add(k))))
        };
        let yaw_quat: V4 = [vu(sin * ux), vu(sin * uy), vu(sin * uz), vu(cos)];
        target = qmul(yaw_quat, target);
    }

    // delta = target * conj(current).
    let cur = rider_rotation(c, rider).map(fpu);
    let conj: V4 = [vu(-cur[0]), vu(-cur[1]), vu(-cur[2]), vu(cur[3])];
    let delta = qmul(target, conj);
    let dw = fpu(delta[3]);

    // Its angle (2 acos |w|) and the half-angle sign.
    let (angle, half, big) = if FpuF32::ZERO.lt(dw) {
        c.f[12] = dw.min(FpuF32::ONE).0;
        gcall(c, MATH_ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        let half_pi = lit(c, LIT_HALF_PI_B);
        let eps = lit(c, LIT_EPS_A);
        let d = half_pi - asin;
        let angle = d + d;
        (angle, HALF, eps.le(angle))
    } else {
        c.f[12] = (-dw.max(MINUS_ONE)).0;
        gcall(c, MATH_ASIN, NO_ARGS)?;
        let asin = FpuF32(c.f[0]);
        let half_pi = lit(c, LIT_HALF_PI_C);
        let eps = lit(c, LIT_EPS_B);
        let d = half_pi - asin;
        let angle = d + d;
        (angle, NEG_HALF, eps.le(angle))
    };
    // The axis: delta.xyz / sin(+-angle / 2), or the reference axis for a tiny rotation.
    let axis: V4 = if big {
        c.f[12] = (angle * half).0;
        gcall(c, MATH_SIN, NO_ARGS)?;
        let s = FpuF32(c.f[0]);
        let q = VuF32::div(VuF32::ONE, vu(s));
        [delta[0] * q, delta[1] * q, delta[2] * q, VuF32::ZERO * q]
    } else {
        rdq(c, REF_AXIS)
    };

    // Turn by min(maxTurn, angle * rate) per second.
    let step = lit(c, LIT_TICK_STEP);
    let turn = max_turn.min(angle * rate);
    let a = turn * step;
    c.f[12] = (a * HALF).0;
    let (sin, cos) = sin_cos(c)?;
    let step_quat: V4 = [
        vu(sin * fpu(axis[0])),
        vu(sin * fpu(axis[1])),
        vu(sin * fpu(axis[2])),
        vu(cos),
    ];
    // orient = step * orient
    let cur = rider_rotation(c, rider);
    let new = qmul(step_quat, cur);
    with_rider(c, rider, |r| r.rotation = floats(new));
    gcall(c, BUILD_WORLD_MATRIX, [rider])?;
    Ok(())
}

/// `Math_SinCos` (the angle already in `f12`) into a lent pair: the sine and the cosine.
fn sin_cos(c: &mut Cpu) -> R<(FpuF32, FpuF32)> {
    lend(c, 0x10, |c, at| {
        gcall(c, MATH_SIN_COS, [at, at.wrapping_add(4)])?;
        Ok((rdf(c, at), rdf(c, at.wrapping_add(4))))
    })
}

fn a_rider_update_orientation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, up, heading) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let (rate, max_turn) = (farg(c, 0), farg(c, 1));
    let r = rider_update_orientation(c, rider, up, heading, rate, max_turn);
    done_void(c, ra, r);
}

// --- Rider_DrawShadow. -------------------------------------------------------------------------

/// Call the graphics manager's v-table method at byte offset `slot` (`this = gm + delta`).
fn gm_call(c: &mut Cpu, slot: u32, args: &[u32]) -> R<u32> {
    let a = gp(c).wrapping_sub(GP_RENDERER);
    let gm = rd32(c, a);
    gvcall(c, gm, GM_VTABLE, slot / 8, args)
}

/// The translation (row 3, `+0x30`) of bone `bone`'s matrix in the model's `SkelMatrices`; a
/// pointer in no live block or a bone past the block halts.
fn bone_position(c: &mut Cpu, model: u32, bone: u32) -> V4 {
    match skel_matrix(c, model, MODEL_SKEL, bone) {
        Some(m) => [VuF32(m[12]), VuF32(m[13]), VuF32(m[14]), VuF32(m[15])],
        None => {
            (c.hooks.fatal)(
                c,
                DRAW_SHADOW_ENTRY,
                "Rider_DrawShadow: bone matrix array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    }
}

/// The once-only part of `Rider_DrawShadow`: push a render state, build the shadow projection from
/// the midpoint of two bones, the rider's up axis and the light direction, set the shadow render
/// state (blend, z-test), draw the rider model's shadow pass with the shadow texture and matrix,
/// then pop the render state.
fn draw_shadow_setup(c: &mut Cpu, rider: u32, buf: u32) -> R<()> {
    with_rider(c, rider, |r| r.shadow_rendered = 1);

    // Push: copy the top render state (0x14 bytes) one entry up.
    let a = gp(c).wrapping_sub(GP_RENDERER);
    let gm = rd32(c, a);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let lo = Addr(top).read_u64_unaligned(c);
    let mid = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
    let last = rd32(c, top.wrapping_add(0x10));
    Addr(top.wrapping_add(STATE_SIZE)).write_u64_unaligned(c, lo);
    Addr(top.wrapping_add(STATE_SIZE + 8)).write_u64_unaligned(c, mid);
    wr32(c, top.wrapping_add(STATE_SIZE + 0x10), last);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    wr32(
        c,
        gm.wrapping_add(GM_STATE_TOP),
        top.wrapping_add(STATE_SIZE),
    );

    // centre = (bone_b.pos + bone_a.pos) * 0.5.
    let (model, index_b, index_a) = read_rider(c, rider, |r| {
        (
            r.anim_model,
            r.left_leg.foot_skel_index as u32,
            r.right_leg.foot_skel_index as u32,
        )
    });
    let pos_b = bone_position(c, model, index_b);
    let pos_a = bone_position(c, model, index_a);
    let half = VuF32(HALF.0);
    for i in 0..3u32 {
        let sum = pos_b[i as usize] + pos_a[i as usize];
        wr32(c, buf.wrapping_add(FR_CENTRE + 4 * i), (sum * half).0);
    }

    // The light direction (0, 0, -1), once.
    let flag = gp(c).wrapping_add(GP_LIGHT_BUILT);
    if rd32(c, flag) == 0 {
        wr32(c, LIGHT_DIR.wrapping_add(4), 0);
        wr32(c, LIGHT_DIR.wrapping_add(8), 0xbf80_0000);
        wr32(c, flag, 1);
        wr32(c, LIGHT_DIR, 0);
    }
    // The projection: up = the rider matrix's third row.
    let up = lanes(read_rider(c, rider, |r| r.matrix[2]));
    for (i, v) in up.iter().take(3).enumerate() {
        wr32(c, buf.wrapping_add(FR_UP + 4 * i as u32), v.0);
    }
    let darkness = lit(c, LIT_DARKNESS);
    let (shadow, model) = read_rider(c, rider, |r| (r.shadow, r.anim_model));
    let bones = read_model(c, model, |m| m.skel_matrices);
    // The projection reads the bone matrices through the typed array: it stays typed.
    c.g[T0][0] = sx(bones);
    c.g[T1][0] = 0;
    gcall(
        c,
        SHADOW_COMPUTE_PROJECTION,
        [
            shadow,
            buf.wrapping_add(FR_CENTRE),
            buf.wrapping_add(FR_UP),
            LIGHT_DIR,
        ],
    )?;

    // Shadow render state in the pushed entry: +8 bits 5-9 = 1; +4: bits 23-24 = 2, bits 20-21 = 0,
    // bits 12-19 = 0x14, bit 22 = 1, bits 2-6 = 1.
    let a = gp(c).wrapping_sub(GP_RENDERER);
    let gm = rd32(c, a);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w8 = rd32(c, top.wrapping_add(8));
    wr32(c, top.wrapping_add(8), (w8 & 0xffff_fc1f) | 0x20);
    let mut w4 = rd32(c, top.wrapping_add(4));
    w4 = (w4 & 0xfe7f_ffff) | 0x0100_0000;
    w4 &= 0xffcf_ffff;
    w4 = (w4 & 0xfff0_0fff) | 0x14000;
    w4 = (w4 & 0xffbf_ffff) | 0x0040_0000;
    w4 = (w4 & 0xffff_ff83) | 4;
    wr32(c, top.wrapping_add(4), w4);
    gm_call(c, VT_STATE_BEGIN, &[])?;

    // Texture: the shadow's.
    let shadow = read_rider(c, rider, |r| r.shadow);
    let texture = rd32(c, shadow.wrapping_add(SH_TEXTURE));
    gm_call(c, VT_SET_TEXTURE, &[texture, 1])?;

    // Texture matrix with a zero vector.
    let shadow = read_rider(c, rider, |r| r.shadow);
    let texture = rd32(c, shadow.wrapping_add(SH_TEXTURE));
    let scratch = buf.wrapping_add(FR_SCRATCH);
    for i in 0..4u32 {
        wr32(c, scratch.wrapping_add(4 * i), 0);
    }
    gm_call(c, VT_SET_UV, &[texture, scratch])?;

    // Darkness: 0.3 unless the rider has no main state.
    let state = crate::rider_accessors::call_get_main_state(c, rider)?;
    let darkness = if state != 0 { darkness } else { FpuF32::ZERO };

    // The projection matrix (copied to the scratch frame) and corners to the manager.
    let shadow = read_rider(c, rider, |r| r.shadow);
    let m = shadow.wrapping_add(SH_MATRIX);
    let mut quads = [0u128; 4];
    for (i, q) in quads.iter_mut().enumerate() {
        *q = c.bus.read128(m.wrapping_add(0x10 * i as u32));
    }
    for (i, q) in quads.iter().enumerate() {
        c.bus.write128(scratch.wrapping_add(0x10 * i as u32), *q);
    }
    let shadow = read_rider(c, rider, |r| r.shadow);
    let min = c.bus.read128(shadow.wrapping_add(SH_MIN));
    c.bus.write128(buf.wrapping_add(FR_MIN), min);
    let max = c.bus.read128(shadow.wrapping_add(SH_MAX));
    c.bus.write128(buf.wrapping_add(FR_MAX), max);
    gm_call(
        c,
        VT_SET_PROJECTION,
        &[scratch, buf.wrapping_add(FR_MIN), buf.wrapping_add(FR_MAX)],
    )?;

    // The model's shadow pass with colours (1, d, d, d) and (1, k, k, k).
    let k = lit(c, LIT_COLOUR_B);
    let model = read_rider(c, rider, |r| r.anim_model);
    let colour_a = [FpuF32::ONE, darkness, darkness, darkness];
    let colour_b = [FpuF32::ONE, k, k, k];
    for i in 0..4u32 {
        wr32(
            c,
            buf.wrapping_add(FR_COLOUR_A + 4 * i),
            colour_a[i as usize].0,
        );
        wr32(
            c,
            buf.wrapping_add(FR_COLOUR_B + 4 * i),
            colour_b[i as usize].0,
        );
    }
    gcall(
        c,
        RIDER_MODEL_RENDER_SHADOW,
        [
            model,
            3,
            buf.wrapping_add(FR_COLOUR_A),
            buf.wrapping_add(FR_COLOUR_B),
        ],
    )?;

    gm_call(c, VT_AFTER_MODEL, &[])?;
    gm_call(c, VT_STATE_END, &[])?;

    // Pop the render state.
    let a = gp(c).wrapping_sub(GP_RENDERER);
    let gm = rd32(c, a);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    wr32(
        c,
        gm.wrapping_add(GM_STATE_TOP),
        top.wrapping_sub(STATE_SIZE),
    );
    Ok(())
}

/// `void Rider_DrawShadow(Rider* rider)` (0x00122898): set up the rider's projected ("boarder")
/// shadow the first time, then submit it for drawing.
pub fn rider_draw_shadow(c: &mut Cpu, rider: u32) -> R<()> {
    if read_rider(c, rider, |r| r.shadow_rendered) == 0 {
        lend(c, SHADOW_FRAME, |c, buf| draw_shadow_setup(c, rider, buf))?;
    }
    let shadow = read_rider(c, rider, |r| r.shadow);
    ssx3_game_render::particle_3::call_boader_shadow_submit(c, shadow)?;
    Ok(())
}

fn a_rider_draw_shadow(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_draw_shadow(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_UpdateOrientation called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_orientation(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00121aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_orientation)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (rider, up, heading) = (x0, x1, x2);
        let (rate, max_turn) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        let r = rider_update_orientation(c, rider, up, heading, rate, max_turn);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_1aa0,
        a_rider_update_orientation,
        "Rider_UpdateOrientation",
    ),
    (0x0012_2898, a_rider_draw_shadow, "Rider_DrawShadow"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_game_base::difftest::Portable as _;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6430;
    const MAGIC: u32 = 0x5e07_0043;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x30000;
    const R_QUAT: u32 = 0x120;
    const R_MATRIX_UP: u32 = 0x1c0;
    const R_MODEL: u32 = 0x780;
    const R_BONE_A: u32 = 0x8e8;
    const R_BONE_B: u32 = 0x918;
    const R_SHADOW_READY: u32 = 0xaa4;
    const R_SHADOW: u32 = 0xaa8;
    const UP: u32 = DATA + 0x31000;
    const HEADING: u32 = DATA + 0x31100;
    /// Fake answers: whether the spin's sine and cosine negate the rider's orientation (the
    /// delta `w` = -1 case) and the main state.
    const FX_NEGATE: u32 = DATA + 0x31200;
    const R_GROUND_NORMAL_AT: u32 = 0x370;
    const FX_STATE: u32 = DATA + 0x31204;
    const GM: u32 = DATA + 0x32000;
    const RSTACK: u32 = DATA + 0x33200;
    const SHADOW: u32 = DATA + 0x34000;
    const MODEL: u32 = DATA + 0x34400;
    const BONES: u32 = DATA + 0x34800;
    const VTABLE: u32 = DATA + 0x35000;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    fn words(c: &mut Cpu, a: u32, n: u32) -> Vec<u32> {
        (0..n).map(|i| c.bus.read32(a + 4 * i)).collect()
    }

    fn fb(x: u32) -> f64 {
        f32::from_bits(x) as f64
    }

    fn bf(x: f64) -> u32 {
        (x as f32).to_bits()
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, plus `f12`/`f13` (the values the old
    // body leaves in them are part of what is compared) and what the callee reads through its
    // pointers; the fakes' float answers depend on their arguments.
    gated_fakes! {
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[2, f12]);
            c.f[0] = bf(fb(f12).patan());
            0
        }
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[3, f12]);
            c.bus.write32(a0, bf(fb(f12).psin()));
            c.bus.write32(a1, bf(fb(f12).pcos()));
            if c.bus.read32(FX_NEGATE) != 0 {
                c.bus.write32(FX_NEGATE, 0);
                for i in 0..4 {
                    let w = c.bus.read32(RIDER + R_QUAT + 4 * i);
                    c.bus.write32(RIDER + R_QUAT + 4 * i, w ^ 0x8000_0000);
                }
            }
            0
        }
        fake_asin s10 OVERRIDE_0031C128 f_0031c128__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[4, f12]);
            c.f[0] = bf(fb(f12).clamp(-1.0, 1.0).pasin());
            0
        }
        fake_sin s10 OVERRIDE_0031BF60 f_0031bf60__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[5, f12]);
            c.f[0] = bf(fb(f12).psin());
            0
        }
        fake_build s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let (a0, f12, f13) = (reg32(c, A0), c.f[12], c.f[13]);
            rec_words(c, &[6, a0, f12, f13]);
            0
        }
        fake_proj s12 OVERRIDE_00374D00 f_00374d00__generated |c| {
            let (a0, a1, a2, a3) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3));
            let (t0, t1) = (reg32(c, T0), reg32(c, T1));
            let mut rec = vec![7, a0, a3, t0, t1];
            rec.extend(words(c, a1, 3));
            rec.extend(words(c, a2, 3));
            rec.extend(words(c, a3, 3));
            rec.push(c.f[12]);
            rec_words(c, &rec);
            let h = rec.iter().fold(0x9e37u64, |h, w| fakes::mix(h ^ *w as u64));
            for k in 0..24u32 {
                c.bus.write32(a0 + SH_MATRIX + 4 * k, fakes::mix(h + k as u64) as u32);
            }
            0
        }
        fake_submit s12 OVERRIDE_00375890 f_00375890__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[8, a0, f12]);
            0
        }
        fake_render s10 OVERRIDE_00310948 f_00310948__generated |c| {
            let (a0, a1, a2, a3) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3));
            let mut rec = vec![9, a0, a1];
            rec.extend(words(c, a2, 4));
            rec.extend(words(c, a3, 4));
            rec.push(c.f[12]);
            rec_words(c, &rec);
            0
        }
        fake_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[10, a0, f12]);
            c.bus.read32(FX_STATE)
        }
    }

    /// The v-table methods of the graphics manager are the generic fakes
    /// (`FAKE + 0x10 * index`); this hook first records what they read through their pointers.
    fn vt_miss(c: &mut Cpu, target: u32) {
        if (fakes::FAKE..fakes::FAKE + 0x60).contains(&target) {
            let (a1, a2, a3) = (reg32(c, A1), reg32(c, A2), reg32(c, A3));
            match (target - fakes::FAKE) / 0x10 {
                4 => {
                    let mut rec = vec![11];
                    rec.extend(words(c, a2, 4));
                    rec_words(c, &rec);
                }
                5 => {
                    let mut rec = vec![12];
                    rec.extend(words(c, a1, 16));
                    rec.extend(words(c, a2, 4));
                    rec.extend(words(c, a3, 4));
                    rec_words(c, &rec);
                }
                _ => {}
            }
        }
        fakes::fake_call(c, target)
    }

    fn put_q(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    /// A unit vector in the first `n` lanes, as bits.
    fn unit(r: &mut Rng, n: usize) -> [u32; 4] {
        let mut v = [0f32; 4];
        for x in v.iter_mut().take(n) {
            *x = f32::from_bits(r.f32(1.0));
        }
        let len = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-3);
        v.map(|x| (x / len).to_bits())
    }

    fn new_orient(c: &mut Cpu) {
        a_rider_update_orientation(c);
    }

    /// `Rider_UpdateOrientation`. By seed: random unit orientations, up vectors and headings
    /// (the heading zero in each lane combination: all four, a prefix of one, two or three lanes,
    /// so every compare of the zero-vector test is reached); "aligned" seeds (identity
    /// orientation, `up` the rider's own local Z axis so the real `Quat_FromTwoVectors` leaves
    /// it alone, heading on the X axis both signs, along z only (`hx = hy = 0`), a lone `w`
    /// lane, a lone `x` lane, or zero) that reach the exact-zero heading paths (`hy == 0` with
    /// `hx` positive, negative and zero) and the tiny-rotation reference axis with a positive
    /// delta `w`; seeds where the spin's sine and cosine negate the orientation (a lone `w`
    /// heading: delta `w` = -1, the negative half and its tiny-rotation axis); the angle limit
    /// both ways (random `maxTurn` below and above `angle * rate`); the heading's `y` both signs
    /// with `x` both signs (the half turn added and subtracted); `up` the rider's own
    /// `ground_normal` (1 in 3 random seeds, the rider typed in half of those). The old side
    /// runs the real `Quat_FromTwoVectors` (the typed side's direct call). Not reachable: none.
    #[test]
    fn rider_update_orientation_boundary() {
        fakes::boundary_mapped(
            new_orient,
            500,
            &|c, seed| {
                c.pc = 0x0012_1aa0;
                let mut r = fakes::machine(c, seed, 0x5e07_0043_0000 ^ 0x121aa0, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                for off in (0..0xa00).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(RIDER + off, w);
                }
                put_q(c, ZERO_VEC4, [0; 4]);
                put_q(c, REF_AXIS, unit(&mut r, 3));
                let variant = seed % 10;
                let mut heading;
                let mut own_up = false;
                if variant == 0 || variant == 5 {
                    let q = if variant == 0 {
                        [0, 0, 0, 0x3f80_0000]
                    } else {
                        unit(&mut r, 4)
                    };
                    put_q(c, RIDER + R_QUAT, q);
                    put_q(c, UP, local_z(q));
                    c.bus.write32(FX_NEGATE, (variant == 5) as u32);
                    let one = 0x3f80_0000u32;
                    let half = 0x3f00_0000u32;
                    heading = match (seed / 10) % 6 {
                        0 => [one, 0, half, 0],
                        1 => [one | 0x8000_0000, 0, half, 0],
                        2 => [0, 0, half, 0],
                        3 => [0; 4],
                        4 => [0, 0, 0, half],
                        _ => [half, 0, 0, 0],
                    };
                    if variant == 5 {
                        heading = [0, 0, 0, half];
                    }
                } else {
                    let q = unit(&mut r, 4);
                    put_q(c, RIDER + R_QUAT, q);
                    let up = unit(&mut r, 3);
                    put_q(c, UP, up);
                    c.bus.write32(FX_NEGATE, 0);
                    if seed % 3 == 1 {
                        own_up = true;
                        put_q(c, RIDER + R_GROUND_NORMAL_AT, up);
                    }
                    heading = unit(&mut r, 4);
                    match seed % 7 {
                        0 => heading = [0; 4],
                        1 => heading[0] = 0,
                        2 => (heading[0], heading[1]) = (0, 0),
                        3 => (heading[0], heading[1], heading[2]) = (0, 0, 0),
                        _ => {}
                    }
                }
                put_q(c, HEADING, heading);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(if own_up {
                    RIDER + R_GROUND_NORMAL_AT
                } else {
                    UP
                });
                c.g[A2][0] = sx(HEADING);
                c.f[12] = r.f32(20.0) & 0x7fff_ffff;
                c.f[13] = r.f32(10.0) & 0x7fff_ffff;
                if own_up && (seed / 3) % 2 == 1 {
                    crate::difftest::hold_live::<ssx3_game_base::race::Rider>(c, RIDER);
                }
            },
            without_quat,
            &[],
        );
    }

    /// The real `Quat_FromTwoVectors` the old body calls by address is the typed side's direct
    /// call (`quat_from_two_vectors_at`): not compared (what it writes and calls is).
    fn without_quat(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == QUAT_FROM_TWO_VECTORS {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    /// The rider's local Z axis for the orientation `q`, with the old body's FPU operations:
    /// as `up`, `Quat_FromTwoVectors` finds no rotation (the cross product is exactly zero).
    fn local_z(q: [u32; 4]) -> [u32; 4] {
        let [x, y, z, w] = q.map(FpuF32);
        let sq2 = x * x + y * y;
        let sq2 = sq2 + sq2;
        let ay = z * y - w * x;
        let ax = z * x + w * y;
        [(ax + ax).0, (ay + ay).0, (FpuF32::ONE - sq2).0, 0]
    }

    fn new_shadow(c: &mut Cpu) {
        a_rider_draw_shadow(c);
    }

    /// `Rider_DrawShadow`. By seed: the shadow set up already (a third of the seeds: submit only)
    /// or not (the whole setup); the light direction built already or not; the rider with a main
    /// state (nonzero answer) or without (darkness 0); the render-state stack top aligned to 4 or
    /// 8 bytes (the unaligned doubleword push); random bones (any index 0..3) and up row; random
    /// render-state words. The graphics manager's v-table methods are the generic fakes (which
    /// log the call and what they read through their pointers); the projection, the model pass,
    /// the main-state query and the submit are gated fakes recording their registers and data.
    /// Not reachable: none (a callee unwinding is covered by the machine's unwind index).
    #[test]
    fn rider_draw_shadow_boundary() {
        fakes::boundary_mapped(
            new_shadow,
            300,
            &|c, seed| {
                c.pc = 0x0012_2898;
                let mut r = fakes::machine(c, seed, 0x5e07_0043_0000 ^ 0x122898, 0);
                elf_image(c);
                arm(c);
                c.hooks.miss = vt_miss;
                let gp = c.g[GP][0] as u32;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                for off in (0..0xb00).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(RIDER + off, w);
                }
                c.bus
                    .write32(RIDER + R_SHADOW_READY, if seed % 3 == 0 { 1 } else { 0 });
                c.bus.write32(RIDER + R_SHADOW, SHADOW);
                c.bus.write32(RIDER + R_MODEL, MODEL);
                c.bus.write32(RIDER + R_BONE_A, r.next_u32() % 4);
                c.bus.write32(RIDER + R_BONE_B, r.next_u32() % 4);
                let up = [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)];
                put_q(c, RIDER + R_MATRIX_UP, up);
                c.bus.write32(MODEL + M_BONES, BONES);
                c.note_block(BONES, 0x200);
                for k in 0..0x80 {
                    c.bus.write32(BONES + 4 * k, r.f32(10.0));
                }
                for k in 0..0x60 {
                    c.bus.write32(SHADOW + 4 * k, r.f32(10.0));
                }
                c.bus.write32(SHADOW + SH_TEXTURE, r.next_u32());
                // The graphics manager, its render-state stack and its v-table.
                c.bus.write32(gp - GP_RENDERER, GM);
                c.bus.write32(GM + GM_VTABLE, VTABLE);
                let top = RSTACK + 4 * (seed % 4);
                c.bus.write32(GM + GM_STATE_TOP, top);
                for k in 0..0x20 {
                    c.bus.write32(RSTACK + 4 * k, r.next_u32());
                }
                for (i, slot) in [
                    VT_STATE_BEGIN,
                    VT_STATE_END,
                    VT_SET_TEXTURE,
                    VT_AFTER_MODEL,
                    VT_SET_UV,
                    VT_SET_PROJECTION,
                ]
                .into_iter()
                .enumerate()
                {
                    let delta = ((r.next_u32() % 200) as i32 - 100) * 4;
                    c.bus.write16(VTABLE + slot, delta as u16);
                    c.bus
                        .write32(VTABLE + slot + 4, fakes::FAKE + 0x10 * i as u32);
                }
                c.bus.write32(gp + GP_LIGHT_BUILT, seed % 2);
                for k in 0..3 {
                    c.bus.write32(LIGHT_DIR + 4 * k, r.next_u32());
                }
                c.bus.write32(gp - LIT_DARKNESS, 0.25f32.to_bits());
                c.bus.write32(gp - LIT_COLOUR_B, 0.35f32.to_bits());
                c.bus.write32(
                    FX_STATE,
                    if (seed / 2) % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    },
                );
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
