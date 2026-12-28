//! `boardtrailfx_2` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardtrailfx-2`): the board-trail update (`cBoardTrailFX_Update`).
//!
//! The rider is read through the typed `Rider`. The trail, the six vertex strips, the render-state colour table at `0x4fa398` and
//! the gp-relative constants stay in guest RAM at their original addresses and layouts, reached
//! through the named offsets below. The rider is found through the part's typed `_vb$6cRider`
//! word (`vbase`, read once). `cBoardTrailFX_IsActive` and `cBoardTrailFX_ShouldEmit` are typed
//! ports of this crate, called directly (no window over the part). Calls into code that is still register-level go by address
//! with whole 64-bit argument lanes (`call_full`), so the call logs match the generated bodies'.
//!
//! Floats: the VU vector arithmetic runs on [`VuF32`] in the old VU0 operation order (componentwise
//! multiply, the `x + y`, `madd 1*z`, `madd 1*w` dot product, `rsqrt` normalisation, the
//! `opmula`/`opmsub` cross product and the `sqrt`/`div` length and direction), and the scalar FPU
//! parts use [`FpuF32`] in the old FPU order (lift, side sign and clamp, atan2 ratio and clamping,
//! the blend, the snow/outer-width clamp and the colour byte clamps). The two pseudo-random
//! flare values use the old `0x18fcd` sequence over the gp word at `gp+0xa0c`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, volatile FPU/VU register leftovers, the dead
//! `x < 0` arm of `btAtan2` (its argument is `AbsF(st)` so the comparison is never true), the
//! dead `0x36 == 0` and count checks left from removed division-by-zero guards, event delivery at
//! loop back edges (dropped: native code charges no cycles), the `f12` left for the old
//! `ShouldEmit` call (its turn is passed as a value), and the void function's incidental final `v0`. Kernel services: none.

use crate::abi::arg;
use crate::boardtrailfx::c_board_trail_fx_is_active;
use crate::boardtrailfx_5::c_board_trail_fx_should_emit;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL_SCALED, skel_matrix};
use ssx3_game_base::race::rider_handler::{read_board_trail_fx, with_board_trail_fx};
use ssx3_game_base::race::{Rider, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_MAIN_STATE: u32 = 0x0011_fe98;
const ANIM_STATE: u32 = 0x0031_2aa0;
const ATAN_BLEND: u32 = 0x0031_c228;

// --- Guest data, layouts and constants. --------------------------------------------------------

const RING: u32 = 54;
const VERTEX_STRIDE: u32 = 0x30;
const VERTEX_POS: u32 = 0x20;
const VERTEX_W: u32 = 0x2c;
const VERTEX_A: u32 = 0x1c;
const VERTEX_R: u32 = 0x10;
const VERTEX_G: u32 = 0x14;
const VERTEX_B: u32 = 0x18;

/// `cBoardTrailFX`/`sBTrail_8938` fields: `S_RIDER` is the part's `_vb$6cRider` word (`vbase`).
const S_RIDER: u32 = 0x00;
#[cfg(test)]
const S_W1: u32 = 0x04;
#[cfg(test)]
const S_W2: u32 = 0x08;
#[cfg(test)]
const S_FLIP: u32 = 0x0c;
#[cfg(test)]
const S_STRIP0: u32 = 0x10;
#[cfg(test)]
const S_HEAD: u32 = 0x8c;
#[cfg(test)]
const S_COUNT: u32 = 0x90;
#[cfg(test)]
const S_STATE: u32 = 0x94;
#[cfg(test)]
const S_FADE: u32 = 0x9c;
#[cfg(test)]
const S_LIFT: u32 = 0xa0;
#[cfg(test)]
const S_LAST_DIR: u32 = 0xc0;
#[cfg(test)]
const S_SIDE: u32 = 0xd0;

/// The rider's `AI-index` getter subobject (its vtable is not a named field).
const R_SUB: u32 = 0x6c0;

/// Row offsets in a bone matrix (the array is `cAnimModel::SkelMatricesScaled`, typed).
const BONE_ROW0: u32 = 0x00;
const BONE_ROW2: u32 = 0x20;
const BONE_ROW3: u32 = 0x30;

/// The `cRider` virtual-base-like subobject holding the AI-index getter vtable.
const SUB_VSLOT_DELTA: u32 = 0x38;
const SUB_VSLOT_FN: u32 = 0x3c;

/// The render-state colour table (`cRenderStateMan_m_state + 0x28`), rows of `0xf0` bytes.
const COLOR_TABLE: u32 = 0x004f_a398;
const COLOR_ROW_STRIDE: u32 = 0xf0;

/// gp-relative globals (offset from `gp`, added as a wrapping word as the old body did).
const GP_HEIGHT_SCALE: i32 = 0x1498;
const GP_DEPTH2HEIGHT_SCALE: i32 = 0x149c;
const GP_INNER_WIDTH_SCALE: i32 = 0x1490;
const GP_OUTER_WIDTH_SCALE: i32 = 0x1494;
const GP_GROUND_OFFSET: i32 = 0xa38;
const GP_MIN_STEP: i32 = 0xa3c;
const GP_RAND_SEED: i32 = 0xa0c;
const GP_JITTER: i32 = 0x14bc;
const GP_SPEED_EPS: i32 = -0x39cc;
const GP_ATAN_PI4: i32 = -0x39b8;
const GP_ATAN_SCALE_TOP: i32 = -0x39b4;
const GP_ATAN_SCALE_BOTTOM: i32 = -0x39b0;
const GP_ATAN_PI_ADD: i32 = -0x39c0;
const GP_ATAN_PI_SUB: i32 = -0x39bc;
const GP_ATAN_HALF_POS: i32 = -0x39c4;
const GP_ATAN_HALF_NEG: i32 = -0x39c8;
const GP_SPEED_SCALE: i32 = -0x39ac;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn gp_addr(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn rdf_gp(c: &mut Cpu, off: i32) -> FpuF32 {
    let a = gp_addr(c, off);
    FpuF32(rd32(c, a))
}

#[inline]
fn gp_rd(c: &mut Cpu, off: i32) -> u32 {
    let a = gp_addr(c, off);
    rd32(c, a)
}

#[inline]
fn gp_wr(c: &mut Cpu, off: i32, v: u32) {
    let a = gp_addr(c, off);
    wr32(c, a, v);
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

/// A quadword (`lq`/`lqc2`; the low four address bits are ignored).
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

/// A quadword store (`sq`/`sqc2`; the low four address bits are ignored).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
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
fn vscale(v: V4, k: VuF32) -> V4 {
    [v[0] * k, v[1] * k, v[2] * k, v[3] * k]
}

/// VU0 four-lane dot product in the old operation order: `p = a*b`, `p.x + p.y`, then the two
/// `madd 1.0` steps adding `p.z` and `p.w`.
#[inline]
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

#[inline]
fn vlen(v: V4) -> FpuF32 {
    FpuF32(VuF32::sqrt(vdot(v, v)).0)
}

#[inline]
fn vnormalize(v: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, vdot(v, v));
    vscale(v, q)
}

/// The old `opmula`/`opmsub`/`sub` cross product with the `w` lane cleared: `a x b`, `w = 0`.
#[inline]
fn vcross(a: V4, b: V4) -> V4 {
    [
        VuF32::msub(a[1] * b[2], b[1], a[2]),
        VuF32::msub(a[2] * b[0], b[2], a[0]),
        VuF32::msub(a[0] * b[1], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// Signed remainder the old `div` left in `HI` (`sx(v) % 54`).
#[inline]
fn rem54(v: u32) -> u32 {
    ((v as i32) % RING as i32) as u32
}

/// The `0x30`-byte vertex offset of a ring index.
#[inline]
fn vertex_off(index: u32) -> u32 {
    index.wrapping_mul(VERTEX_STRIDE)
}

/// A vector field of the rider as VU lanes.
fn rider_vec(c: &mut Cpu, rider: u32, field: fn(&Rider) -> [f32; 4]) -> V4 {
    lanes(read_rider(c, rider, field))
}

/// One bone row (`row` is 0x00, 0x20 or 0x30) from the rider's scaled skeleton matrices.
fn bone_row(c: &mut Cpu, rider: u32, bone: fn(&Rider) -> i32, row: u32) -> V4 {
    let (node, index) = read_rider(c, rider, |r| (r.anim_model, bone(r) as u32));
    match skel_matrix(c, node, MODEL_SKEL_SCALED, index) {
        Some(m) => {
            let at = (row / 4) as usize;
            [
                VuF32(m[at]),
                VuF32(m[at + 1]),
                VuF32(m[at + 2]),
                VuF32(m[at + 3]),
            ]
        }
        None => {
            (c.hooks.fatal)(
                c,
                0x002e_8938,
                "cBoardTrailFX_Update: skeleton array missing or bone past its block",
            );
            [VuF32(0); 4]
        }
    }
}

/// Write a strip vertex position at `strip[index]`.
fn write_pos(c: &mut Cpu, this: u32, strip: u32, index: u32, v: V4) {
    let base = read_board_trail_fx(c, this, |x| x.buf_verts[strip as usize]);
    let addr = base
        .wrapping_add(vertex_off(index))
        .wrapping_add(VERTEX_POS);
    wrq(c, addr, v);
}

/// Project one of the four contact points onto the ground plane.
fn project_ground(pt: V4, ct: V4, normal: V4, ground_offset: FpuF32) -> V4 {
    let d = FpuF32(vdot(normal, ct).0);
    let diff = d - ground_offset;
    let scaled = vscale(normal, VuF32(diff.0));
    vsub(pt, scaled)
}

// --- cBoardTrailFX_Update (0x002e8938). --------------------------------------------------------

/// `void cBoardTrailFX_Update(cBoardTrailFX* self)` (0x002e8938): when `cBoardTrailFX_IsActive`
/// is false, close/fade the trail according to its state; otherwise rebuild the current strip
/// vertex from the rider's board frame or limbs and ground contact, blend its colour/width,
/// write the previous and head vertices of all six strips, and advance the ring head when
/// `cBoardTrailFX_ShouldEmit` says to sample.
pub fn c_board_trail_fx_update(c: &mut Cpu, this: u32) -> R<()> {
    let head0 = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    let mut prev = rem54(head0.wrapping_add(0x35));

    // `cBoardTrailFX_IsActive` and `cBoardTrailFX_ShouldEmit` are typed: called directly.
    let active = c_board_trail_fx_is_active(c, this)?;
    if active == 0 {
        let state = read_board_trail_fx(c, this, |x| x.state as u32);
        if state == 0 {
            return Ok(());
        }
        if state == 1 {
            let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
            let h = rem54(head.wrapping_add(0x33));
            with_board_trail_fx(c, this, |x| x.buf_head = h as i32);
            let count = read_board_trail_fx(c, this, |x| x.buf_len as u32);
            let v = count.wrapping_sub(3);
            let keep = -1i64 < (v as i32 as i64);
            let cval = if keep { v } else { 0 };
            with_board_trail_fx(c, this, |x| x.buf_len = cval as i32);
        } else {
            let off = vertex_off(prev);
            let s0 = read_board_trail_fx(c, this, |x| x.buf_verts[0]);
            let s1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
            let s2 = read_board_trail_fx(c, this, |x| x.buf_verts[2]);
            let s3 = read_board_trail_fx(c, this, |x| x.buf_verts[3]);
            let s4 = read_board_trail_fx(c, this, |x| x.buf_verts[4]);
            let s5 = read_board_trail_fx(c, this, |x| x.buf_verts[5]);
            let q = rdq(c, s0.wrapping_add(off).wrapping_add(VERTEX_POS));
            wrq(c, s3.wrapping_add(off).wrapping_add(VERTEX_POS), q);
            let q = rdq(c, s3.wrapping_add(off).wrapping_add(VERTEX_POS));
            wrq(c, s2.wrapping_add(off).wrapping_add(VERTEX_POS), q);
            let q = rdq(c, s1.wrapping_add(off).wrapping_add(VERTEX_POS));
            wrq(c, s4.wrapping_add(off).wrapping_add(VERTEX_POS), q);
            let q = rdq(c, s4.wrapping_add(off).wrapping_add(VERTEX_POS));
            wrq(c, s5.wrapping_add(off).wrapping_add(VERTEX_POS), q);

            for i in 0..6u32 {
                let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
                let s1p = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
                let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
                let src = s1p.wrapping_add(off);
                let dst = sp.wrapping_add(vertex_off(head));
                let q = rdq(c, src.wrapping_add(VERTEX_POS));
                wrq(c, dst.wrapping_add(VERTEX_POS), q);
                wr32(c, dst.wrapping_add(VERTEX_W), 0x3f80_0000);
                wr32(c, src.wrapping_add(VERTEX_A), 0);
                wr32(c, dst.wrapping_add(VERTEX_A), 0);
                let v = rd32(c, src.wrapping_add(VERTEX_R));
                wr32(c, dst.wrapping_add(VERTEX_R), v);
                let v = rd32(c, src.wrapping_add(VERTEX_G));
                wr32(c, dst.wrapping_add(VERTEX_G), v);
                let v = rd32(c, src.wrapping_add(VERTEX_B));
                wr32(c, dst.wrapping_add(VERTEX_B), v);
            }
        }
        with_board_trail_fx(c, this, |x| x.state = 0);
        return Ok(());
    }

    // `cBoardTrailFX_IsActive` said yes. A fresh trail (state 0) advances the ring head first.
    let state = read_board_trail_fx(c, this, |x| x.state as u32);
    if state == 0 {
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let h = rem54(head.wrapping_add(3));
        with_board_trail_fx(c, this, |x| x.buf_head = h as i32);
        prev = rem54(h.wrapping_add(0x35));
    }
    let fade = FpuF32::from_f32(read_board_trail_fx(c, this, |x| x.cur_depth));
    let height = rdf_gp(c, GP_HEIGHT_SCALE);
    let depth2height = rdf_gp(c, GP_DEPTH2HEIGHT_SCALE);
    let lift = height - fade * depth2height;
    with_board_trail_fx(c, this, |x| x.cur_height = lift.to_f32());

    // Pose from the rider's board frame (or limbs, below).
    // The part's `_vb$6cRider` word: no callee rewrites it, so it is read once.
    let rider = vbase(c, this.wrapping_add(S_RIDER));
    let pos = bone_row(c, rider, |r| r.bone_board_child, BONE_ROW3);
    let side_bone = bone_row(c, rider, |r| r.bone_board_child, BONE_ROW2);
    let fwd = bone_row(c, rider, |r| r.bone_board_child, BONE_ROW0);
    let half_length = vscale(fwd, VuF32(0x42af_0000));
    let half_width = vscale(side_bone, VuF32(0x418c_0000));

    let first_state = call_full(c, RIDER_MAIN_STATE, [sx(rider) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let use_ground = if first_state == 0 {
        true
    } else {
        let mut can_draw = false;
        let (in_nis, hidden_nis, board_fx, on_ground) = read_rider(c, rider, |r| {
            (
                r.is_in_nis,
                r.hidden_nis,
                r.nis_show_board_visual_fx,
                r.on_ground_nis,
            )
        });
        if in_nis != 0 && hidden_nis == 0 {
            can_draw = board_fx != 0;
        }
        can_draw && on_ground != 0
    };

    let mut pts: [V4; 4] = [[VuF32::ZERO; 4]; 4];
    if use_ground {
        let mut left = vsub(pos, half_length);
        let mut right = vadd(pos, half_length);
        let mut side_sign = FpuF32::ZERO;
        if read_rider(c, rider, |r| r.press_mode) != 0 {
            let anim = read_rider(c, rider, |r| r.rider_anim);
            let k = call_full(c, ANIM_STATE, [sx(anim) as u64, 2, 0, 0, 0, 0, 0, 0])?;
            let in_range = (k as u32).wrapping_sub(0x17) < 8;
            let fakie = read_rider(c, rider, |r| r.is_riding_fakie) != 0;
            side_sign = if in_range {
                if !fakie {
                    FpuF32(0xbf80_0000)
                } else {
                    FpuF32(0x3f80_0000)
                }
            } else if !fakie {
                FpuF32(0x3f80_0000)
            } else {
                FpuF32(0xbf80_0000)
            };
        }
        if FpuF32::ZERO.lt(side_sign) {
            let s = side_sign * FpuF32(0x432f_0000);
            let clamped = s.min(FpuF32(0x430c_0000));
            let delta = vscale(fwd, VuF32(clamped.0));
            left = vadd(left, delta);
        } else if side_sign.lt(FpuF32::ZERO) {
            let s = side_sign * FpuF32(0x432f_0000);
            let clamped = s.max(FpuF32(0xc30c_0000));
            let delta = vscale(fwd, VuF32(clamped.0));
            right = vadd(right, delta);
        }
        pts[0] = vadd(right, half_width);
        pts[2] = vadd(left, half_width);
        pts[1] = vsub(right, half_width);
        pts[3] = vsub(left, half_width);
    } else {
        pts[0] = bone_row(c, rider, |r| r.l_hand_skel_index, BONE_ROW3);
        pts[1] = bone_row(c, rider, |r| r.r_hand_skel_index, BONE_ROW3);
        if read_rider(c, rider, |r| r.use_root_pose_override) != 0 {
            pts[2] = bone_row(c, rider, |r| r.left_leg.foot_skel_index, BONE_ROW3);
            pts[3] = bone_row(c, rider, |r| r.right_leg.foot_skel_index, BONE_ROW3);
        } else {
            let left = vsub(pos, half_length);
            pts[2] = vadd(left, half_width);
            pts[3] = vsub(left, half_width);
        }
    }

    // Travel direction.
    let velocity = rider_vec(c, rider, |r| r.velocity);
    let speed = vlen(velocity);
    let eps = rdf_gp(c, GP_SPEED_EPS);
    let dir = if speed.lt(eps) {
        lanes(read_board_trail_fx(c, this, |x| x.last_vel))
    } else {
        let q = VuF32::div(VuF32::ONE, VuF32(speed.0));
        vscale(velocity, q)
    };

    let normal = rider_vec(c, rider, |r| r.ground_normal);
    let dot = vdot(dir, normal);
    let projected = vsub(dir, vscale(normal, dot));
    let dir = vnormalize(projected);
    let mut across = vcross(dir, normal);
    let side = lanes(read_board_trail_fx(c, this, |x| x.last_side));
    let side_dot = FpuF32(vdot(across, side).0);
    if side_dot.lt(FpuF32::ZERO) {
        across = vscale(across, VuF32(0xbf80_0000));
    }

    // Contact vectors and side distances, then the top/bottom edges.
    let contact = rider_vec(c, rider, |r| r.ground_contact_point);
    let ct1 = vsub(pts[1], contact);
    let ct0 = vsub(pts[0], contact);
    let ct3 = vsub(pts[3], contact);
    let ct2 = vsub(pts[2], contact);
    let sd1 = FpuF32(vdot(ct1, across).0);
    let sd0 = FpuF32(vdot(ct0, across).0);
    let sd3 = FpuF32(vdot(ct3, across).0);
    let sd2 = FpuF32(vdot(ct2, across).0);

    let ground_offset = rdf_gp(c, GP_GROUND_OFFSET);
    let normal = rider_vec(c, rider, |r| r.ground_normal);
    let mut top = if sd0.lt(sd1) && sd3.lt(sd1) && sd2.lt(sd1) {
        project_ground(pts[1], ct1, normal, ground_offset)
    } else if sd1.lt(sd0) && sd3.lt(sd0) && sd2.lt(sd0) {
        project_ground(pts[0], ct0, normal, ground_offset)
    } else if sd1.lt(sd3) && sd0.lt(sd3) && sd2.lt(sd3) {
        project_ground(pts[3], ct3, normal, ground_offset)
    } else {
        project_ground(pts[2], ct2, normal, ground_offset)
    };
    let mut bot = if sd1.lt(sd0) && sd1.lt(sd3) && sd1.lt(sd2) {
        project_ground(pts[1], ct1, normal, ground_offset)
    } else if sd0.lt(sd1) && sd0.lt(sd3) && sd0.lt(sd2) {
        project_ground(pts[0], ct0, normal, ground_offset)
    } else if sd3.lt(sd1) && sd3.lt(sd0) && sd3.lt(sd2) {
        project_ground(pts[3], ct3, normal, ground_offset)
    } else {
        project_ground(pts[2], ct2, normal, ground_offset)
    };

    let contact = rider_vec(c, rider, |r| r.ground_contact_point);
    let et = vsub(top, contact);
    let eb = vsub(bot, contact);
    let ft = FpuF32(vdot(et, dir).0);
    let fb = FpuF32(vdot(eb, dir).0);
    let st = FpuF32(vdot(et, across).0);
    let sb = FpuF32(vdot(eb, across).0);

    let second_state = call_full(c, RIDER_MAIN_STATE, [sx(rider) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    if second_state == 2 {
        let normal = rider_vec(c, rider, |r| r.ground_normal);
        let contact = rider_vec(c, rider, |r| r.ground_contact_point);
        let ground_offset = rdf_gp(c, GP_GROUND_OFFSET);
        let st_scaled = st * FpuF32(0x3f40_0000);
        let part = vscale(across, VuF32(st_scaled.0));
        let h = vscale(normal, VuF32(ground_offset.0));
        top = vadd(vadd(contact, part), h);
        let sb_scaled = sb * FpuF32(0x3f40_0000);
        let part = vscale(across, VuF32(sb_scaled.0));
        let h = vscale(normal, VuF32(ground_offset.0));
        bot = vadd(vadd(contact, part), h);
    }

    // Store the head positions of the six strips.
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    write_pos(c, this, 2, head, top);
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    write_pos(c, this, 0, head, top);
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    write_pos(c, this, 3, head, top);
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    write_pos(c, this, 4, head, bot);
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    write_pos(c, this, 1, head, bot);
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    write_pos(c, this, 5, head, bot);

    // btAtan2(AbsF(ft), AbsF(st)) and its clamp to [0, 1].
    let abs_ft = ft.abs();
    let abs_st = st.abs();
    let zero = FpuF32::ZERO;
    let st_zero = abs_st.eq_s(zero);

    let f12 = if !st_zero {
        let ratio = abs_ft.div(abs_st);
        c.f[12] = ratio.0;
        call_full(c, ATAN_BLEND, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let after = FpuF32(c.f[0]);
        let mut a = after;
        if abs_st.lt(zero) {
            if zero.lt(abs_ft) {
                a = a + rdf_gp(c, GP_ATAN_PI_ADD);
            } else {
                a = a - rdf_gp(c, GP_ATAN_PI_SUB);
            }
        }
        a
    } else if abs_ft.eq_s(zero) {
        abs_ft
    } else if zero.le(abs_ft) {
        rdf_gp(c, GP_ATAN_HALF_POS)
    } else {
        rdf_gp(c, GP_ATAN_HALF_NEG)
    };

    let pi4 = rdf_gp(c, GP_ATAN_PI4);
    let one = FpuF32::ONE;
    let mut k = if pi4.lt(f12) {
        let scale = rdf_gp(c, GP_ATAN_SCALE_TOP);
        let v = FpuF32(0x4000_0000) - f12 * scale;
        if zero.le(v) { v.min(one) } else { zero }
    } else {
        let scale = rdf_gp(c, GP_ATAN_SCALE_BOTTOM);
        let v = f12 * scale;
        if zero.le(v) { v.min(one) } else { zero }
    };
    let speed_scaled = speed * rdf_gp(c, GP_SPEED_SCALE);
    if speed_scaled.le(one) {
        k = k * speed_scaled;
    }

    // Mid point, top/bottom edges, normal and widths.
    let normal = rider_vec(c, rider, |r| r.ground_normal);
    let contact = rider_vec(c, rider, |r| r.ground_contact_point);
    let ground_offset = rdf_gp(c, GP_GROUND_OFFSET);
    let ground = vadd(contact, vscale(normal, VuF32(ground_offset.0)));
    let mid_scale = if ft.lt(fb) { k * ft } else { k * fb };
    let mid = vadd(ground, vscale(dir, VuF32(mid_scale.0)));
    let top_edge = vadd(mid, vscale(across, VuF32(st.0)));
    let bot_edge = vadd(mid, vscale(across, VuF32(sb.0)));
    let n = vnormalize(vsub(bot_edge, top_edge));
    let inner_scale = rdf_gp(c, GP_INNER_WIDTH_SCALE);
    let inner = vscale(n, VuF32(inner_scale.0));
    let outer_scale = rdf_gp(c, GP_OUTER_WIDTH_SCALE);
    let n_outer = vscale(n, VuF32(outer_scale.0));
    let snow = FpuF32::from_f32(read_rider(c, rider, |r| r.snow_offset));
    let min_snow = snow.min(zero);
    let outer_factor = min_snow.abs() + FpuF32(0x4120_0000);
    let outer = vscale(n_outer, VuF32(outer_factor.0));
    let lift_now = FpuF32::from_f32(read_board_trail_fx(c, this, |x| x.cur_height));
    let normal = rider_vec(c, rider, |r| r.ground_normal);
    let w = vscale(normal, VuF32(lift_now.0));
    let snow2 = FpuF32::from_f32(read_rider(c, rider, |r| r.snow_offset));
    let min_snow2 = snow2.min(zero);
    let h = vscale(normal, VuF32(min_snow2.0));

    // Previous vertex positions of the six strips.
    let prev_head = prev;
    let t = vadd(vadd(vsub(top_edge, outer), h), h);
    write_pos(c, this, 2, prev_head, t);
    let w1 = FpuF32::from_f32(read_board_trail_fx(c, this, |x| x.left_rand_width));
    let iw1 = vscale(inner, VuF32(w1.0));
    let t = vadd(vsub(top_edge, iw1), w);
    write_pos(c, this, 0, prev_head, t);
    write_pos(c, this, 3, prev_head, vadd(top_edge, h));
    write_pos(c, this, 4, prev_head, vadd(bot_edge, h));
    let w2 = FpuF32::from_f32(read_board_trail_fx(c, this, |x| x.right_rand_width));
    let iw2 = vscale(inner, VuF32(w2.0));
    let t = vadd(vadd(bot_edge, iw2), w);
    write_pos(c, this, 1, prev_head, t);
    let t = vadd(vadd(vadd(bot_edge, outer), h), h);
    write_pos(c, this, 5, prev_head, t);

    // Colour table lookup through the rider's virtual AI-index getter.
    let sub = rider.wrapping_add(R_SUB);
    let vt = rd32(c, sub);
    let delta = c.lh(vt.wrapping_add(SUB_VSLOT_DELTA)) as u32;
    let target = rd32(c, vt.wrapping_add(SUB_VSLOT_FN));
    let this_arg = sub.wrapping_add(delta);
    c.f[12] = f12.0;
    let index = call_full(c, target, [sx(this_arg) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let color_addr = COLOR_TABLE.wrapping_add((index as u32).wrapping_mul(COLOR_ROW_STRIDE));
    let mut color = [FpuF32::ZERO; 4];
    for (i, v) in color.iter_mut().enumerate() {
        *v = FpuF32(rd32(c, color_addr.wrapping_add(4 * i as u32)));
    }
    let max_byte = FpuF32(0x437f_0000);
    let clamp_byte = |v: FpuF32| -> u32 {
        let scaled = v * max_byte;
        let c = if zero.le(scaled) {
            scaled.min(max_byte)
        } else {
            zero
        };
        c.to_i32() as u32
    };

    // Colour of both the head and previous vertices, strip by strip.
    for i in 0..6u32 {
        let a = clamp_byte(color[0]);
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
        let prev_addr = sp.wrapping_add(vertex_off(prev_head));
        let head_addr = sp.wrapping_add(vertex_off(head));
        wr32(c, prev_addr.wrapping_add(VERTEX_A), a);
        wr32(c, head_addr.wrapping_add(VERTEX_A), a);
        let r = clamp_byte(color[1]);
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
        let prev_addr = sp.wrapping_add(vertex_off(prev_head));
        let head_addr = sp.wrapping_add(vertex_off(head));
        wr32(c, prev_addr.wrapping_add(VERTEX_R), r);
        wr32(c, head_addr.wrapping_add(VERTEX_R), r);
        let g = clamp_byte(color[2]);
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
        let prev_addr = sp.wrapping_add(vertex_off(prev_head));
        let head_addr = sp.wrapping_add(vertex_off(head));
        wr32(c, prev_addr.wrapping_add(VERTEX_G), g);
        wr32(c, head_addr.wrapping_add(VERTEX_G), g);
        let b = clamp_byte(color[3]);
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
        let prev_addr = sp.wrapping_add(vertex_off(prev_head));
        let head_addr = sp.wrapping_add(vertex_off(head));
        wr32(c, prev_addr.wrapping_add(VERTEX_B), b);
        wr32(c, head_addr.wrapping_add(VERTEX_B), b);
    }

    // Position w = 1.0 on every head vertex.
    for i in 0..6u32 {
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
        let addr = sp.wrapping_add(vertex_off(head)).wrapping_add(VERTEX_W);
        wr32(c, addr, 0x3f80_0000);
    }

    // Backwards steps of strips 0 and 1.
    let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
    let s0 = read_board_trail_fx(c, this, |x| x.buf_verts[0]);
    let s1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
    let step0 = vsub(
        rdq(
            c,
            s0.wrapping_add(vertex_off(head)).wrapping_add(VERTEX_POS),
        ),
        rdq(
            c,
            s0.wrapping_add(vertex_off(prev_head))
                .wrapping_add(VERTEX_POS),
        ),
    );
    let step1 = vsub(
        rdq(
            c,
            s1.wrapping_add(vertex_off(head)).wrapping_add(VERTEX_POS),
        ),
        rdq(
            c,
            s1.wrapping_add(vertex_off(prev_head))
                .wrapping_add(VERTEX_POS),
        ),
    );
    let back0 = FpuF32(vdot(step0, dir).0).lt(zero);
    let back1 = FpuF32(vdot(step1, dir).0).lt(zero);
    let min_step = rdf_gp(c, GP_MIN_STEP);
    let delta = vscale(dir, VuF32(min_step.0));
    let hoff = vertex_off(head);
    let poff = vertex_off(prev_head);
    if back0 {
        if back1 {
            let p0 = read_board_trail_fx(c, this, |x| x.buf_verts[0]);
            let p2 = read_board_trail_fx(c, this, |x| x.buf_verts[2]);
            let p3 = read_board_trail_fx(c, this, |x| x.buf_verts[3]);
            let sum = vadd(
                rdq(c, p0.wrapping_add(poff).wrapping_add(VERTEX_POS)),
                delta,
            );
            wrq(c, p3.wrapping_add(hoff).wrapping_add(VERTEX_POS), sum);
            let v = rdq(c, p3.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p2.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
            let v = rdq(c, p2.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p0.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);

            let p1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
            let p4 = read_board_trail_fx(c, this, |x| x.buf_verts[4]);
            let p5 = read_board_trail_fx(c, this, |x| x.buf_verts[5]);
            let min_step2 = rdf_gp(c, GP_MIN_STEP);
            let delta2 = vscale(dir, VuF32(min_step2.0));
            let sum = vadd(
                rdq(c, p1.wrapping_add(poff).wrapping_add(VERTEX_POS)),
                delta2,
            );
            wrq(c, p4.wrapping_add(hoff).wrapping_add(VERTEX_POS), sum);
            let v = rdq(c, p4.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p5.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
            let v = rdq(c, p5.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p1.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
        } else {
            let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
            let hoff = vertex_off(head);
            let p1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
            let p3 = read_board_trail_fx(c, this, |x| x.buf_verts[3]);
            let p0 = read_board_trail_fx(c, this, |x| x.buf_verts[0]);
            let p2 = read_board_trail_fx(c, this, |x| x.buf_verts[2]);
            let v = rdq(c, p1.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p3.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
            let v = rdq(c, p3.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p2.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
            let v = rdq(c, p2.wrapping_add(hoff).wrapping_add(VERTEX_POS));
            wrq(c, p0.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
        }
    } else if back1 {
        let head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let hoff = vertex_off(head);
        let p0 = read_board_trail_fx(c, this, |x| x.buf_verts[0]);
        let p4 = read_board_trail_fx(c, this, |x| x.buf_verts[4]);
        let p1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
        let p5 = read_board_trail_fx(c, this, |x| x.buf_verts[5]);
        let v = rdq(c, p0.wrapping_add(hoff).wrapping_add(VERTEX_POS));
        wrq(c, p4.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
        let v = rdq(c, p4.wrapping_add(hoff).wrapping_add(VERTEX_POS));
        wrq(c, p5.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
        let v = rdq(c, p5.wrapping_add(hoff).wrapping_add(VERTEX_POS));
        wrq(c, p1.wrapping_add(hoff).wrapping_add(VERTEX_POS), v);
    }

    let post_state = read_board_trail_fx(c, this, |x| x.state as u32);
    if post_state == 0 {
        let pp = rem54(prev_head.wrapping_add(0x35));
        let poff = vertex_off(prev_head);
        let pp_off = vertex_off(pp);
        for i in 0..6u32 {
            let s1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
            let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
            let src = s1.wrapping_add(poff);
            let dst = sp.wrapping_add(pp_off);
            let q = rdq(c, src.wrapping_add(VERTEX_POS));
            wrq(c, dst.wrapping_add(VERTEX_POS), q);
            let v = rd32(c, src.wrapping_add(VERTEX_R));
            wr32(c, dst.wrapping_add(VERTEX_R), v);
            let v = rd32(c, src.wrapping_add(VERTEX_G));
            wr32(c, dst.wrapping_add(VERTEX_G), v);
            let v = rd32(c, src.wrapping_add(VERTEX_B));
            wr32(c, dst.wrapping_add(VERTEX_B), v);
            wr32(c, sp.wrapping_add(poff).wrapping_add(VERTEX_A), 0);
            wr32(c, dst.wrapping_add(VERTEX_A), 0);
        }
        let p0 = read_board_trail_fx(c, this, |x| x.buf_verts[0]);
        let p3 = read_board_trail_fx(c, this, |x| x.buf_verts[3]);
        let p2 = read_board_trail_fx(c, this, |x| x.buf_verts[2]);
        let v = rdq(c, p0.wrapping_add(poff).wrapping_add(VERTEX_POS));
        wrq(c, p3.wrapping_add(poff).wrapping_add(VERTEX_POS), v);
        let v = rdq(c, p3.wrapping_add(poff).wrapping_add(VERTEX_POS));
        wrq(c, p2.wrapping_add(poff).wrapping_add(VERTEX_POS), v);
        let p1 = read_board_trail_fx(c, this, |x| x.buf_verts[1]);
        let p4 = read_board_trail_fx(c, this, |x| x.buf_verts[4]);
        let p5 = read_board_trail_fx(c, this, |x| x.buf_verts[5]);
        let v = rdq(c, p1.wrapping_add(poff).wrapping_add(VERTEX_POS));
        wrq(c, p4.wrapping_add(poff).wrapping_add(VERTEX_POS), v);
        let v = rdq(c, p4.wrapping_add(poff).wrapping_add(VERTEX_POS));
        wrq(c, p5.wrapping_add(poff).wrapping_add(VERTEX_POS), v);

        // btGrow three times.
        let a0 = read_board_trail_fx(c, this, |x| x.buf_len as u32);
        let a0u = a0;
        let a0i = a0 as i32 as i64;
        if a0i < RING as i64 {
            let v1 = a0u.wrapping_add(1);
            let v1i = v1 as i32 as i64;
            if v1i < RING as i64 {
                let v2 = a0u.wrapping_add(2);
                let v2i = v2 as i32 as i64;
                if v2i < RING as i64 {
                    with_board_trail_fx(c, this, |x| x.buf_len = a0u.wrapping_add(3) as i32);
                } else {
                    with_board_trail_fx(c, this, |x| x.buf_len = v2 as i32);
                }
            } else {
                with_board_trail_fx(c, this, |x| x.buf_len = v1 as i32);
            }
        }
        with_board_trail_fx(c, this, |x| x.state = 1);
    }

    // ShouldEmit sample check with the previous direction.
    let last_dir = lanes(read_board_trail_fx(c, this, |x| x.last_vel));
    let dir_dot = FpuF32(vdot(dir, last_dir).0);
    let emit = c_board_trail_fx_should_emit(c, this, dir_dot);
    if emit != 0 {
        let seed = gp_rd(c, GP_RAND_SEED);
        let old_head = read_board_trail_fx(c, this, |x| x.buf_head as u32);
        let new_head = rem54(old_head.wrapping_add(1));
        let mul = 0x0001_8fcd;
        let add = 0x00e9_507c;
        let mask = 0x007f_ffff;
        let one_bits = 0x3f80_0000;
        let seed1 = (seed.wrapping_mul(mul).wrapping_add(add) & mask) | one_bits;
        with_board_trail_fx(c, this, |x| x.last_side = floats(across));
        gp_wr(c, GP_RAND_SEED, seed1);
        let f_one = FpuF32(one_bits);
        let jitter = rdf_gp(c, GP_JITTER);
        let rnd1 = FpuF32(gp_rd(c, GP_RAND_SEED)) - f_one;
        let w1 = jitter * rnd1 + f_one;
        with_board_trail_fx(c, this, |x| x.left_rand_width = w1.to_f32());
        let jitter2 = rdf_gp(c, GP_JITTER);
        let seed2 = (seed1.wrapping_mul(mul).wrapping_add(add) & mask) | one_bits;
        gp_wr(c, GP_RAND_SEED, seed2);
        let rnd2 = FpuF32(gp_rd(c, GP_RAND_SEED)) - f_one;
        let w2 = jitter2 * rnd2 + f_one;
        with_board_trail_fx(c, this, |x| x.right_rand_width = w2.to_f32());

        let count = read_board_trail_fx(c, this, |x| x.buf_len as u32);
        let less = (count as i32 as i64) < RING as i64;
        with_board_trail_fx(c, this, |x| x.buf_head = new_head as i32);
        if less {
            with_board_trail_fx(c, this, |x| x.buf_len = count.wrapping_add(1) as i32);
        }

        let old_off = vertex_off(old_head);
        for i in 0..6u32 {
            let nh = read_board_trail_fx(c, this, |x| x.buf_head as u32);
            let sp = read_board_trail_fx(c, this, |x| x.buf_verts[i as usize]);
            let src = sp.wrapping_add(old_off);
            let dst = sp.wrapping_add(vertex_off(nh));
            let q = rdq(c, src.wrapping_add(VERTEX_POS));
            wrq(c, dst.wrapping_add(VERTEX_POS), q);
            let v = rd32(c, src.wrapping_add(VERTEX_A));
            wr32(c, dst.wrapping_add(VERTEX_A), v);
            let v = rd32(c, src.wrapping_add(VERTEX_R));
            wr32(c, dst.wrapping_add(VERTEX_R), v);
            let v = rd32(c, src.wrapping_add(VERTEX_G));
            wr32(c, dst.wrapping_add(VERTEX_G), v);
            let v = rd32(c, src.wrapping_add(VERTEX_B));
            wr32(c, dst.wrapping_add(VERTEX_B), v);
        }
        with_board_trail_fx(c, this, |x| x.state = 2);
    }

    let flip = read_board_trail_fx(c, this, |x| x.buf_id as u32);
    let new_flip = 1u32.wrapping_sub(flip);
    with_board_trail_fx(c, this, |x| x.buf_id = new_flip as i32);
    with_board_trail_fx(c, this, |x| x.last_vel = floats(dir));
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_c_board_trail_fx_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_board_trail_fx_update(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_8938,
    a_c_board_trail_fx_update,
    "cBoardTrailFX_Update",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_game_base::vbase::adopt_vbase;

    /// `cBoardTrailFX_IsActive` and `cBoardTrailFX_ShouldEmit`: typed ports the typed body calls
    /// directly. The old body reaches them through the slot table (their real ports run on the
    /// old side; their calls are compared) and its calls to them are dropped from its log.
    const IS_ACTIVE: u32 = 0x002e_87e8;
    const SHOULD_EMIT: u32 = 0x002e_86f0;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardtrailfx_2`).
    const GATE: u32 = DATA + 0x3d40;
    const MAGIC: u32 = 0x5e27_000c;

    // Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const CFG: u32 = FIX + 0x100;
    const THIS: u32 = FIX + 0x1000;
    const RIDER: u32 = FIX + 0x2000;

    // `cRider` offsets the fixtures write raw.
    const R_USE_ROOT_POSE: u32 = 0x150;
    const R_VELOCITY: u32 = 0x1e0;
    const R_PRESS_MODE: u32 = 0x330;
    const R_FAKIE: u32 = 0x320;
    const R_GROUND_NORMAL: u32 = 0x370;
    const R_SNOW_OFFSET: u32 = 0x454;
    const R_GROUND_CONTACT: u32 = 0x460;
    const R_SKELETON: u32 = 0x780;
    const R_ANIM: u32 = 0x784;
    const R_BOARD_BONE: u32 = 0x8a4;
    const R_HAND_LEFT: u32 = 0x8b0;
    const R_HAND_RIGHT: u32 = 0x8b8;
    const R_FOOT_LEFT: u32 = 0x918;
    const R_FOOT_RIGHT: u32 = 0x8e8;
    const R_IS_IN_NIS: u32 = 0xac4;
    const R_HIDDEN_NIS: u32 = 0xad0;
    const R_NIS_BOARD_FX: u32 = 0xafc;
    const R_ON_GROUND_NIS: u32 = 0xb00;
    const STRIPS: u32 = FIX + 0x4000;
    const SKEL_NODE: u32 = FIX + 0x8000;
    const ANIM_TABLE: u32 = FIX + 0x9000;
    const ANIM_OBJ: u32 = FIX + 0xa000;
    const VT: u32 = FIX + 0xb000;
    /// The rider handler `cBoardTrailFX_IsActive` reads the wipeout motion state of (`+0x30`).
    const HANDLER: u32 = FIX + 0xc000;
    /// The animation sequence `cRiderAnimBase_getCurrentAnimSequence` answers.
    const SEQ: u32 = FIX + 0xd000;
    const R_HANDLER: u32 = 0x77c;
    const R_SURFACE: u32 = 0x438;
    const H_WIPEOUT_STATE: u32 = 0x30;
    const STRIP_SIZE: u32 = (RING * VERTEX_STRIDE) as u32;

    const CFG_SUB1: u32 = 0x08;
    const CFG_SUB2: u32 = 0x0c;
    const CFG_SUB_COUNT: u32 = 0x10;
    const CFG_ANIM: u32 = 0x14;
    const CFG_BLEND: u32 = 0x18;
    const CFG_INDEX: u32 = 0x1c;
    const CFG_UNWIND: u32 = 0x24;
    // `cBoardTrailFX` fields `cBoardTrailFX_ShouldEmit` reads.
    const S_LAST_CEN: u32 = 0xb0;
    const S_DELAY_SAMPLING: u32 = 0xe0;
    /// `cBoardTrailFX_IsActive`'s main-state answers (one or two calls) and their count; the
    /// update's own two calls answer `CFG_SUB1`, then `CFG_SUB2`.
    const CFG_IS_ACTIVE_MAIN: u32 = 0x28;
    const CFG_IS_ACTIVE_CALLS: u32 = 0x30;

    const INDEX_TARGET: u32 = 0x0031_c040;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_vec(c: &mut Cpu, a: u32, v: [u32; 4]) {
        for (i, w) in v.into_iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, w);
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn maybe_unwind(c: &mut Cpu, bit: u32) {
        if c.bus.read32(CFG + CFG_UNWIND) & bit != 0 {
            c.pc = 0xdead_0000;
        } else {
            abi_ret(c);
        }
    }

    fn abi_ret(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_main_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_SUB_COUNT);
        c.bus.write32(CFG + CFG_SUB_COUNT, n + 1);
        let k = c.bus.read32(CFG + CFG_IS_ACTIVE_CALLS);
        let v = if n < k {
            c.bus.read32(CFG + CFG_IS_ACTIVE_MAIN + 4 * n)
        } else if n == k {
            c.bus.read32(CFG + CFG_SUB1)
        } else {
            c.bus.read32(CFG + CFG_SUB2)
        };
        c.g[V0][0] = v as u64;
        maybe_unwind(c, 1 << 1);
    }

    fn fake_anim_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anim_state),
                ssx3_ee::s10::f_00312aa0__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(CFG + CFG_ANIM) as u64;
        maybe_unwind(c, 1 << 2);
    }

    fn fake_blend(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_blend),
                ssx3_ee::s10::f_0031c228__generated,
            );
        }
        c.f[0] = c.bus.read32(CFG + CFG_BLEND);
        maybe_unwind(c, 1 << 3);
    }

    fn fake_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_index),
                ssx3_ee::s10::f_0031c040__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(CFG + CFG_INDEX) as u64;
        maybe_unwind(c, 1 << 4);
    }

    /// `cRiderAnimBase_getCurrentAnimSequence(anim, layer)` (`cBoardTrailFX_IsActive`).
    fn fake_sequence(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sequence),
                ssx3_ee::s10::f_00311b20__generated,
            );
        }
        c.g[V0][0] = SEQ as u64;
        abi_ret(c);
    }

    /// `tEventFlags_isSet1(flags, bit)` (`cBoardTrailFX_IsActive`): never set.
    fn fake_event_flags(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_flags),
                ssx3_ee::s01::f_001446a0__generated,
            );
        }
        c.g[V0][0] = 0;
        abi_ret(c);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
                fake_main_state,
                prev_cell(fake_main_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00312AA0),
                fake_anim_state,
                prev_cell(fake_anim_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031C228),
                fake_blend,
                prev_cell(fake_blend),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031C040),
                fake_index,
                prev_cell(fake_index),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311B20),
                fake_sequence,
                prev_cell(fake_sequence),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001446A0),
                fake_event_flags,
                prev_cell(fake_event_flags),
            );
        });
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2e8938, 0);
        arm();
        c.pc = 0x002e_8938;
        c.bus.write32(GATE, MAGIC);
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        // Seed the real render-state colour rows 0..7 (private table data stays in the fixture range).
        let colour_vals = [
            (-0.5f32).to_bits(),
            0.0f32.to_bits(),
            0.5f32.to_bits(),
            1.0f32.to_bits(),
            2.0f32.to_bits(),
            3.0f32.to_bits(),
            (-2.0f32).to_bits(),
            0.75f32.to_bits(),
        ];
        for row in 0..8u32 {
            for lane in 0..4u32 {
                let v = colour_vals[((row * 3 + lane * 2) % 8) as usize];
                put32(c, COLOR_TABLE + row * COLOR_ROW_STRIDE + 4 * lane, v);
            }
        }

        // gp-relative constants.
        for (off, v) in [
            (GP_SPEED_SCALE, 0x3b6bedfbu32),
            (GP_ATAN_SCALE_BOTTOM, 0x3fa2f982),
            (GP_ATAN_SCALE_TOP, 0x3fa2f982),
            (GP_ATAN_PI4, 0x3f490fdc),
            (GP_ATAN_PI_SUB, 0x40490fdb),
            (GP_ATAN_PI_ADD, 0x40490fdb),
            (GP_ATAN_HALF_POS, 0x3fc90fdb),
            (GP_ATAN_HALF_NEG, 0xbfc90fdb),
            (GP_SPEED_EPS, 0x3c23d70a),
        ] {
            put32(c, gp_at(off), v);
        }
        for off in [
            GP_HEIGHT_SCALE,
            GP_DEPTH2HEIGHT_SCALE,
            GP_INNER_WIDTH_SCALE,
            GP_OUTER_WIDTH_SCALE,
            GP_GROUND_OFFSET,
            GP_MIN_STEP,
            GP_JITTER,
        ] {
            put32(c, gp_at(off), r.edge_f32());
        }
        for off in [-0x39d0i32] {
            put32(c, gp_at(off), r.edge_f32());
        }
        put32(c, gp_at(GP_RAND_SEED), r.next_u32());

        // Fixture objects.
        let active_path = seed % 8 >= 4;
        let fade = match (seed / 5) % 6 {
            0 => 0,
            1 => 0x3f80_0000,
            2 => 0xbf80_0000,
            3 => 0x3f00_0000,
            _ => r.edge_f32(),
        };
        let state = if active_path {
            [0u32, 2, 3][((seed / 8) % 3) as usize]
        } else {
            [0u32, 1, 2, 3][(seed % 4) as usize]
        };
        put32(c, THIS + S_RIDER, RIDER);
        put32(c, THIS + S_W1, r.edge_f32());
        put32(c, THIS + S_W2, r.edge_f32());
        put32(c, THIS + S_FLIP, r.next_u32());
        for i in 0..6u32 {
            put32(c, THIS + S_STRIP0 + 4 * i, STRIPS + i * STRIP_SIZE);
        }
        let heads = [0u32, 1, 27, 52, 53];
        put32(c, THIS + S_HEAD, heads[(seed % 5) as usize]);
        let counts = [0u32, 53, 52, 3, 50, 4, 1, 51, 2, 54, 55, 6, 0x7fff_ffff];
        put32(
            c,
            THIS + S_COUNT,
            counts[((seed / 3) as usize) % counts.len()],
        );
        put32(c, THIS + S_STATE, state);
        put32(c, THIS + S_FADE, fade);
        put32(c, THIS + S_LIFT, r.edge_f32());
        put_vec(
            c,
            THIS + S_LAST_DIR,
            [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
        );
        put_vec(
            c,
            THIS + S_SIDE,
            [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
        );
        for i in 0..(6 * STRIP_SIZE / 4) {
            put32(c, STRIPS + 4 * i, r.edge_f32());
        }

        put32(c, RIDER + R_USE_ROOT_POSE, ((seed >> 3) & 1) as u32);
        put32(c, RIDER + R_FAKIE, (seed & 1) as u32);
        put32(c, RIDER + R_PRESS_MODE, ((seed / 2) % 3) as u32);
        put32(c, RIDER + R_IS_IN_NIS, (seed & 1) as u32);
        put32(c, RIDER + R_HIDDEN_NIS, ((seed >> 1) & 1) as u32);
        put32(c, RIDER + R_NIS_BOARD_FX, ((seed >> 2) & 1) as u32);
        put32(c, RIDER + R_ON_GROUND_NIS, ((seed >> 4) & 1) as u32);
        let vel: [u32; 4] = match (seed / 5) % 5 {
            0 => [0, 0, 0, 0],
            1 => [1.0e-4f32.to_bits(), 0, 0, 0],
            2 => [1.0f32.to_bits(), 0, 0, 0],
            3 => [500.0f32.to_bits(), 0, 0, 0],
            _ => [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
        };
        put_vec(c, RIDER + R_VELOCITY, vel);
        put_vec(
            c,
            RIDER + R_GROUND_NORMAL,
            [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
        );
        put_vec(
            c,
            RIDER + R_GROUND_CONTACT,
            [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
        );
        let snow = match seed % 3 {
            0 => 0,
            1 => (-1.0f32).to_bits(),
            _ => r.edge_f32(),
        };
        put32(c, RIDER + R_SNOW_OFFSET, snow);
        put32(c, RIDER + R_SKELETON, SKEL_NODE);
        put32(c, RIDER + R_ANIM, ANIM_OBJ);
        put32(c, SKEL_NODE + MODEL_SKEL_SCALED, ANIM_TABLE);
        c.note_block(ANIM_TABLE, 0x100);
        for off in [
            R_BOARD_BONE,
            R_HAND_LEFT,
            R_HAND_RIGHT,
            R_FOOT_LEFT,
            R_FOOT_RIGHT,
        ] {
            put32(c, RIDER + off, (seed.wrapping_mul(3) + off / 4) % 4);
        }
        for k in 0..4u32 {
            let e = ANIM_TABLE + 0x40 * k;
            put_vec(
                c,
                e,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            );
            put_vec(
                c,
                e + 0x20,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            );
            put_vec(
                c,
                e + 0x30,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            );
        }
        put32(c, RIDER + R_SUB, VT);
        let delta: u16 = match seed % 5 {
            0 => 0,
            1 => 4,
            2 => (-4i16) as u16,
            3 => 0x7fff,
            _ => 0x8000,
        };
        put16(c, VT + SUB_VSLOT_DELTA, delta);
        put32(c, VT + SUB_VSLOT_FN, INDEX_TARGET);

        // `cBoardTrailFX_IsActive` runs for real: its main-state answers, the handler's wipeout
        // state, the surface and the four gp depth words (all `fade`) decide `active` and the
        // depth it stores. Active: a first state of 2 with the wipeout state clear (one call),
        // or 0/5 then 0 (two calls); an active surface. Inactive: a first state of 2 with the
        // wipeout state set, or an inactive surface.
        let variant = (seed / 8) % 3;
        let (main0, wipeout) = match (active_path, variant) {
            (_, 0) => (2u32, u32::from(!active_path)),
            (_, 1) => (0, 0),
            _ => (5, 0),
        };
        let calls = if main0 == 2 { 1u32 } else { 2 };
        put32(c, CFG + CFG_IS_ACTIVE_MAIN, main0);
        put32(c, CFG + CFG_IS_ACTIVE_MAIN + 4, 0);
        put32(c, CFG + CFG_IS_ACTIVE_CALLS, calls);
        put32(c, RIDER + R_HANDLER, HANDLER);
        put32(c, HANDLER + H_WIPEOUT_STATE, wipeout);
        let surface = if active_path {
            [0u32, 1, 2, 3, 5, 6, 12, 13][((seed / 3) % 8) as usize]
        } else {
            [4u32, 7, 8, 9, 10, 11, 14, 0xffff_ffff][((seed / 3) % 8) as usize]
        };
        put32(c, RIDER + R_SURFACE, surface);
        for off in [0x14a0u32, 0x14a4, 0x14a8, 0x14ac] {
            put32(c, GAME_GP.wrapping_add(off), fade);
        }

        // Fake answers.
        put32(
            c,
            CFG + CFG_SUB1,
            [0u32, 2, 12, 1][((seed / 7) % 4) as usize],
        );
        put32(
            c,
            CFG + CFG_SUB2,
            if (seed / 11) % 3 == 0 {
                2
            } else {
                [0u32, 1, 12][((seed / 13) % 3) as usize]
            },
        );
        put32(
            c,
            CFG + CFG_ANIM,
            [0x16u32, 0x17, 0x1e, 0x1f][((seed / 4) % 4) as usize],
        );
        let blend =
            [0.0f32, 0.1, 0.5, 0.7853982448577881, 1.0, 1.5, 2.0, -0.5][((seed / 3) % 8) as usize];
        put32(c, CFG + CFG_BLEND, blend.to_bits());
        put32(c, CFG + CFG_INDEX, (seed / 2) % 8);
        let unwind = if seed % 17 == 16 {
            1u32 << ((seed / 17) % 6)
        } else {
            0
        };
        put32(c, CFG + CFG_UNWIND, unwind);

        // Two controlled active seeds force the exact-zero and nonzero `|ft|` arms of
        // btAtan2 with `|st| == 0`.
        if seed % 32 == 12 || seed % 32 == 20 {
            let simple_b = seed % 32 == 20;
            put32(c, CFG + CFG_SUB1, 0);
            put32(c, CFG + CFG_SUB2, 0);
            put32(c, RIDER + R_PRESS_MODE, 0);
            put32(c, RIDER + R_IS_IN_NIS, 0);
            put32(c, RIDER + R_HIDDEN_NIS, 0);
            put32(c, RIDER + R_NIS_BOARD_FX, 0);
            put32(c, RIDER + R_ON_GROUND_NIS, 0);
            put32(c, RIDER + R_BOARD_BONE, 0);
            put32(c, gp_at(GP_GROUND_OFFSET), 0);
            put_vec(c, RIDER + R_VELOCITY, [0, 0, 0, 0]);
            put_vec(c, RIDER + R_GROUND_NORMAL, [0, 0, 0x3f80_0000, 0]);
            put_vec(c, RIDER + R_GROUND_CONTACT, [0, 0, 0, 0]);
            put_vec(c, THIS + S_LAST_DIR, [0x3f80_0000, 0, 0, 0]);
            put_vec(c, THIS + S_SIDE, [0, 0x3f80_0000, 0, 0]);
            put_vec(c, ANIM_TABLE + BONE_ROW0, [0, 0, 0, 0]);
            put_vec(c, ANIM_TABLE + BONE_ROW2, [0, 0, 0, 0]);
            put_vec(c, ANIM_TABLE + BONE_ROW3, [0, 0, 0, 0]);
            if simple_b {
                put_vec(c, ANIM_TABLE + BONE_ROW0, [0x3f80_0000, 0, 0, 0]);
            }
        }

        // `cBoardTrailFX_ShouldEmit` runs for real: a running cooldown (no emit), a far last
        // point (emit), the last point at the contact (the turn test), or a negative cooldown
        // with a far last point. The update itself sets mode 1 (emit, cooldown) on a fresh trail.
        let contact: [u32; 4] =
            std::array::from_fn(|i| c.bus.read32(RIDER + R_GROUND_CONTACT + 4 * i as u32));
        let (cooldown, last) = match (seed / 5) % 4 {
            0 => (3u32, [0x4700_0000u32; 4]),
            1 => (0, [0x4700_0000; 4]),
            2 => (0, contact),
            _ => (0x8000_0000, [0xc700_0000; 4]),
        };
        put32(c, THIS + S_DELAY_SAMPLING, cooldown);
        put_vec(c, THIS + S_LAST_CEN, last);

        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        // A third of the seeds: the part's `_vb$6cRider` word is a live typed word (after every
        // raw write).
        if (seed / 3) % 2 == 1 {
            adopt_vbase(c, THIS + S_RIDER);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
    }

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s09::f_002e8938__generated(c);
    }

    fn new_update(c: &mut Cpu) {
        a_c_board_trail_fx_update(c);
    }

    // Branches: active 0 early return state 0; state 1 count clamp; state other copy path (both
    // loops); active path state 0 and nonzero; PressMode zero/nonzero with AnimState in/out of
    // range and fakie; ground vs hand/leg pose with root-pose flag; speed below/above epsilon
    // (lastDir vs divide), speed factor clamp; across sign flip; all four top and bottom point
    // selections; wipeout state 2 vs other; atan |st| zero/nonzero and |ft| zero/other; blend
    // results on both sides of pi/4 and all clamp arms; ft<fb vs >=; colour-table clamps below
    // zero/in range/above 255; head advance emit path; count grow branches; unwind at each
    // hooked call (the main-state, anim-state, blend and index fakes). The real
    // `cBoardTrailFX_IsActive` (first state 2 with the wipeout state set or clear, 0 and 5 then
    // 0; active and inactive surfaces; anim 0x16 through the sequence and event-flag fakes) and
    // `cBoardTrailFX_ShouldEmit` (running and negative cooldown, far last point, the turn test,
    // mode 1) on both sides; half the seeds with a typed `_vb$6cRider` word. Not
    // reached: the dead `x < 0` arm of btAtan2 and the dead 0x36==0 guards; unwinds inside the
    // two typed ports' own fakes (unwind bits 0 and 5 no longer have a fake).

    #[test]
    fn c_board_trail_fx_update_boundary() {
        fakes::boundary_mapped(
            old_update,
            new_update,
            96,
            &|c, seed| setup(c, seed),
            drop_typed_calls,
            &[],
        );
    }

    /// The typed body calls `cBoardTrailFX_IsActive` and `cBoardTrailFX_ShouldEmit` directly;
    /// the old body's calls to them (through the slot table, their real ports) are dropped.
    fn drop_typed_calls(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            IS_ACTIVE | SHOULD_EMIT => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }
}
