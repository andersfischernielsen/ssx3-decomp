//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-20`): `Rider_ApplyScriptTrack`
//! (`cRider::DoInSeqAnimUpdate`, 0x00124788).
//!
//! The rider goes through the typed `race::Rider`, the frame's main animation record through the
//! typed InSeq `ObjectEntry` (one read); the script frame (the caller's local), the animation
//! model and the rider animation stay in guest RAM at their layout, through the named offsets
//! below. Every local of the old body is a Rust value:
//! the root-motion poses, the track delta, the scaled and rotated vectors. Only the buffers a
//! register-level callee fills (the animation lookup's two answers, the sampled pose and its
//! input, the root transform handed to the orientation offset, the Euler quaternion and the
//! bound-box vector) are lent guest memory ([`ssx3_game_base::scratch::lend`]) for the calls that
//! take them, each as large as the callee's write; what a callee fills is read back right after.
//!
//! Floats: the FPU code (`mul.s`, `sub.s`, `neg.s`, `div.s`, the compares, the unsigned
//! conversion) goes through [`FpuF32`] in the old operation order; the VU0 macro code (the
//! quaternion product, the vector rotation, the matrix times vector, the vector sums and the
//! scaling) goes through [`VuF32`] lane by lane in the order of the old instruction sequences
//! (`opmula`/`opmsub`, `mula`/`madda`/`madd`, `suba`/`msuba`/`msub`).
//!
//! Not reproduced on purpose: cycle charges, the old frame (`s0`-`s5`, `f20`-`f22`, `ra` saves),
//! the register leftovers (FPRs, FCC, the VU0 registers and flags) and the stack copies of the
//! old poses. The integer arguments a callee does not read are not passed (`gcall` zeroes them,
//! the old body left stale values there); the callees' float arguments are set only where the
//! callee takes them. Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{local_pose_entry, skel_bone};
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::read_object_entry;
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `void ScriptAnimIDToGameAnimInfo(ScriptObj* obj, int objectID, int* animID, int* sourceID)`
/// (`RiderScriptObj_GetAnimBankEntry`): the animation id as a word, the source id as a byte.
const GET_ANIM_INFO: u32 = 0x0028_0520;
/// `void cRiderAnimBase_getAIAnimFrame(void* buf, void* anim, int id, tAnimID animId, float t)`.
#[cfg(test)]
const SAMPLE_ANIM_POSE: u32 = 0x0031_2660;
/// `void func_0030ECD8(void* xf, void* model, void* buf, int a3)`: the model's root transform of
/// a sampled pose (position at `+0`, rotation at `+0x10`).
#[cfg(test)]
const MODEL_ROOT_XFORM: u32 = 0x0030_ecd8;
/// `void cRiderAnimBase_changeOrientationOffset(void* self, void* xf)`.
#[cfg(test)]
const CHANGE_ORIENT_OFFSET: u32 = 0x0031_1bf0;
/// `void cRiderAnimBase_changeHeadingOffset(void* self, float heading)`.
#[cfg(test)]
const CHANGE_HEADING_OFFSET: u32 = 0x0031_1b48;
/// `void cRiderAnimBase_playFromAnimID(void* anim, int id, tAnimID animId, float t)`.
#[cfg(test)]
const PLAY_FROM_ANIM_ID: u32 = 0x0031_29e0;
/// `cAnimSequence* cRiderAnimBase_getCurrentAnimSequence(void* anim, int sequence)`.
#[cfg(test)]
const GET_CONTROLLER: u32 = 0x0031_1b20;
/// `void cAnimSequence_setSubAnimTime(void* seq, int sub, float t)`.
#[cfg(test)]
const SET_TRACK_TIME: u32 = 0x0031_3cf0;
/// `void cRiderAnimBase_setupAnimation(void* anim, int a1)`.
#[cfg(test)]
const SETUP_ANIMATION: u32 = 0x0031_2598;
/// `void cRiderAnimBase_play(void* anim, int id, int flags, float blend)`.
#[cfg(test)]
const ANIM_PLAY: u32 = 0x0031_28e8;
/// `int tEventFlags_isSet1(void* flags, int event)`.
#[cfg(test)]
const EVENT_PENDING: u32 = 0x0014_46a0;
/// `int tEventFlags_isJustChanged(void* flags, int event)`.
#[cfg(test)]
const EVENT_FIRED: u32 = 0x0014_46b8;
/// `void tEventFlags_clear1(void* flags, int event)`.
#[cfg(test)]
const EVENT_CLEAR: u32 = 0x0014_4670;
/// `void cAnimModel_enablePart(void* model, int part, int channel)`.
#[cfg(test)]
const MODEL_EVENT_ON: u32 = 0x0030_e9e0;
/// `void cAnimModel_disablePart(void* model, int part, int channel)`.
#[cfg(test)]
const MODEL_EVENT_OFF: u32 = 0x0030_ea80;
/// `void cRider_updateOrientationImplicit(cRider*)` (`Rider_BuildWorldMatrix`).
#[cfg(test)]
const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `float cRider_getStartGateKneeOffset(cRider*)` (the result in `f0`).
#[cfg(test)]
const GATE_CHARGE_ANGLE: u32 = 0x0011_5ab0;
/// `float cRider_getStartGateHorizOffset(cRider*)` (the result in `f0`).
#[cfg(test)]
const START_POSE_ANGLE: u32 = 0x0011_5b08;
/// `void cRider::EulerToQuat(tQuaternion* out, float rx, float ry, float rz)`.
#[cfg(test)]
const QUAT_FROM_EULER: u32 = 0x0012_41c0;
/// `void cRider_updateAnimation(cRider*, float dt)` (`Rider_TickAnimation`).
#[cfg(test)]
const TICK_ANIMATION: u32 = 0x0011_eb60;
/// `void cRider_updateSkeleton(cRider*)`.
const UPDATE_SKELETON: u32 = 0x0011_eb98;
/// `void cRider_updateBoundBox(cRider*, sVec4* hips)` (`Rider_UpdateBounds`).
const UPDATE_BOUNDS: u32 = 0x0011_e150;
/// `void cRider_updateCollideInfo(cRider*)` (`Rider_UpdateSphereTree`).
const UPDATE_SPHERE_TREE: u32 = 0x0010_6828;

// --- Guest struct offsets. ---------------------------------------------------------------------

/// `Rider` fields left raw: the script object (its address goes to `GetAnimBankEntry`) and the
/// script matrix (four rows read as a block).
const R_SCRIPT_OBJ: u32 = 0x6d0;
/// The start-gate knee's channel in `Rider::slewed`.
const KNEE_SLEW: usize = 18;
const R_SCRIPT_MATRIX: u32 = 0x700;

/// The animation model: the local positions and rotations (pointers to quadword arrays), the
/// bones (`0x20` each, the position first) and the scale (x, y, z, w words).
const M_LOCAL_POS: u32 = 0x24;
const M_LOCAL_ROT: u32 = 0x28;

/// The script frame (`tSSXFrameActor`, the caller's local, filled by `GetSSXActorFrame`): the
/// number of main animations, the first one (`pMainAnimList`: the object channel's active list,
/// a typed [`ObjectEntry`](ssx3_game_base::inseq_state::ObjectEntry) in the InSeq heap), the
/// track position (x, y, z) and the Euler angles (degrees).
const F_NUM_MAIN: u32 = 0;
const F_MAIN_ANIM: u32 = 4;
const F_POS: u32 = 0x18;
const F_ROT: u32 = 0x24;

/// The main animation's custom block (`tTagCustomMainAnim`, loaded script data: bytes `+0`
/// flipped, `+1` align body, `+2` apply start-gate offsets).
const CU_FLIPPED: u32 = 0;
const CU_ALIGN_BODY: u32 = 1;
const CU_SG_OFFSETS: u32 = 2;

/// `.lit4` words (`gp`-relative, subtracted): 1/60 (object frame to seconds), pi, 1/60 (blend-in
/// frames to seconds), degrees to radians.
const LIT_RATE_STEP: u32 = 0x7890;
const LIT_PI: u32 = 0x788c;
const LIT_START_STEP: u32 = 0x7888;
const LIT_DEG2RAD: u32 = 0x7884;

/// The static origin vec4 the root-motion transforms pivot about (`0x500000 - 0xed0`).
const PIVOT: u32 = 0x0050_0000 - 0xed0;

/// The animation bank (0x1b0) the old body passes, `-1.0f`, `1.0f`, and the animation 5 played
/// when the sequence ended.
const ANIM_BANK: u32 = 0x1b0;
const MINUS_ONE: u32 = 0xbf80_0000;
const ONE_BITS: u32 = 0x3f80_0000;
const ANIM_END: u32 = 5;
/// The controller sequence the model events are read from, the offset of its event flags, and
/// the animation-model part the events switch.
const SEQUENCE: u32 = 2;
const SEQ_EVENTS: u32 = 0xb0;
const PART: u32 = 0xb;

// The lent buffers: the sampled pose (0x50 bytes) and the root transform's output (0x20, after
// it), the transform handed to the orientation offset (0x20), the Euler quaternion and the
// bound-box vector (0x10 each), the lookup's two answers (a word and a byte at `+8`).
const POSE_BUF: u32 = 0x50;
const POSE_BLOCK: u32 = 0x70;
const XF_BLOCK: u32 = 0x20;
const SOURCE_ID: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A byte as the old body's `lb` leaves it; only "zero or not" is ever asked.
fn rd8_set(c: &mut Cpu, a: u32) -> bool {
    c.lb(a) != 0
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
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

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vsub.xyzw`: `a - b`.
fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|l| a[l] - b[l])
}

/// `vadd.xyzw`: `a + b`.
fn vadd(a: V4, b: V4) -> V4 {
    std::array::from_fn(|l| a[l] + b[l])
}

/// `vmulx.xyzw`: every lane times the scalar (moved to `vf3.x` through `qmtc2`).
fn vscale(v: V4, s: VuF32) -> V4 {
    std::array::from_fn(|l| v[l] * s)
}

/// The 4x4 matrix (rows `m`) times the vector `v`, lane by lane in the accumulator order of the
/// old `vmulax`/`vmadday`/`vmaddaz`/`vmaddw` sequence.
fn mat_mul(m: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = m[0][l] * v[0];
        let acc = VuF32::madd(acc, m[1][l], v[1]);
        let acc = VuF32::madd(acc, m[2][l], v[2]);
        VuF32::madd(acc, m[3][l], v[3])
    })
}

/// `OPMULA.xyz`: `(a.y*b.z, a.z*b.x, a.x*b.y)`.
fn opmula(a: V4, b: V4) -> [VuF32; 3] {
    [a[1] * b[2], a[2] * b[0], a[0] * b[1]]
}

/// `OPMSUB.xyz`: `acc - (a.y*b.z, a.z*b.x, a.x*b.y)`.
fn opmsub(acc: [VuF32; 3], a: V4, b: V4) -> [VuF32; 3] {
    [
        VuF32::msub(acc[0], a[1], b[2]),
        VuF32::msub(acc[1], a[2], b[0]),
        VuF32::msub(acc[2], a[0], b[1]),
    ]
}

/// The vector `v` rotated by the quaternion `q` (`v + 2 q.w (q x v) + 2 q x (q x v)` through two
/// cross products and the accumulator), `w` = 0.
fn q_rotate(q: V4, v: V4) -> V4 {
    let c6 = opmsub(opmula(q, v), v, q);
    let c6l = [c6[0], c6[1], c6[2], VuF32::ZERO];
    let c7 = opmsub(opmula(q, c6l), c6l, q);
    let one = VuF32::ONE;
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let mut acc = v[i] * one;
        acc = VuF32::madd(acc, c6[i], q[3]);
        acc = VuF32::madd(acc, c6[i], q[3]);
        acc = VuF32::madd(acc, c7[i], one);
        out[i] = VuF32::madd(acc, c7[i], one);
    }
    out
}

/// The quaternion product `a * b`.
fn q_mul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = opmsub(opmula(a, b), b, a);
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

/// The conjugate (`neg.s` of x, y, z; w as it is).
fn conjugate(q: V4) -> V4 {
    let n = |x: VuF32| VuF32((-FpuF32(x.0)).0);
    [n(q[0]), n(q[1]), n(q[2]), q[3]]
}

// --- Rider_ApplyScriptTrack. -------------------------------------------------------------------

/// The new main animation's root motion (the start pose of the animation `s4`, sampled at `t`):
/// `y = node * inverse(root)` with the hips node and the model's root transform of the sampled
/// pose, the rider's transform combined with `y` (rotations about the pivot, the inverse's
/// position scaled by -1), the world matrix rebuilt, and `inverse(y)` handed to the rider
/// animation's orientation offset.
fn root_motion(c: &mut Cpu, rider: u32, s4: u32, t: FpuF32) -> R<()> {
    // The sampled pose and the root transform (lent), the transform read back at once.
    let (pose_p, pose_q) = lend(c, POSE_BLOCK, |c, buf| {
        let pose = buf.wrapping_add(POSE_BUF);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::rideranimbase::call_anim_controller_sample_anim_pose(
            c, buf, anim, ANIM_BANK, s4, t.0,
        )?;
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::animmodel::call_sample_part_transform(c, pose, model, buf, 0)?;
        Ok((rdq(c, pose), rdq(c, pose.wrapping_add(0x10))))
    })?;

    // The hips node: its local position scaled by the model's scale, its local rotation.
    let (model, hips) = read_rider(c, rider, |r| (r.anim_model, r.bone_hips as u32));
    let (Some(local_pos), Some(local_rot)) = (
        local_pose_entry(c, model, M_LOCAL_POS, hips),
        local_pose_entry(c, model, M_LOCAL_ROT, hips),
    ) else {
        (c.hooks.fatal)(
            c,
            0x0011_a0d0,
            "Rider_ApplyScriptTrack: local pose arrays missing or hips bone past their block",
        );
        return Ok(());
    };
    let scale = read_model(c, model, |m| m.scale).map(FpuF32::from_f32);
    let mut node_p = [VuF32::ZERO; 4];
    for (l, p) in node_p.iter_mut().enumerate() {
        let v = FpuF32(local_pos[l]);
        let k = scale[l];
        *p = VuF32((v * k).0);
    }
    let node_q = local_rot.map(VuF32);

    // The sampled root transform and its inverse.
    let inv_q = conjugate(pose_q);
    let pivot = rdq(c, PIVOT);
    let minus_one = VuF32(MINUS_ONE);
    let inv_p = vadd(
        vscale(q_rotate(inv_q, vsub(pose_p, pivot)), minus_one),
        pivot,
    );

    // y = node * inverse(root).
    let y_q = q_mul(node_q, inv_q);
    let y_p = vadd(q_rotate(node_q, vsub(inv_p, pivot)), node_p);

    // rider = rider * y.
    let (rot, pos) = read_rider(c, rider, |r| (lanes(r.rotation), lanes(r.position)));
    let new_q = q_mul(rot, y_q);
    let new_p = vadd(q_rotate(rot, vsub(y_p, pivot)), pos);
    with_rider(c, rider, |r| {
        r.position = floats(new_p);
        r.rotation = floats(new_q);
    });
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

    // inverse(y) to the orientation offset (position at +0, rotation at +0x10).
    let inv_yq = conjugate(y_q);
    let inv_yp = vadd(vscale(q_rotate(inv_yq, vsub(y_p, pivot)), minus_one), pivot);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    lend(c, XF_BLOCK, |c, xf| {
        wrq(c, xf, inv_yp);
        wrq(c, xf.wrapping_add(0x10), inv_yq);
        ssx3_game_animation::rideranimbase::call_anim_controller_transform_roots(c, anim, xf)
    })?;
    Ok(())
}

/// The fields of the frame's first main animation (`tMainAnim`, an
/// [`ObjectEntry`](ssx3_game_base::inseq_state::ObjectEntry)) the update uses, as words.
#[derive(Clone, Copy)]
struct MainAnim {
    object: u32,
    start_frame: i32,
    object_frame: FpuF32,
    play_rate: u32,
    blend_in: u32,
    custom: u32,
}

/// One read of the main animation record at `info`.
fn main_anim(c: &mut Cpu, info: u32) -> MainAnim {
    read_object_entry(c, info, |e| MainAnim {
        object: e.object_id as u32,
        start_frame: e.script_start_frame,
        object_frame: FpuF32(e.curr_object_frame.to_bits()),
        play_rate: e.play_rate.to_bits(),
        blend_in: e.blend_in_frames,
        custom: e.custom,
    })
}

/// The frame's new main animation (it starts on this frame): look it up, the root motion, the
/// start-gate offsets, the heading flip, then play it at its speed from its start time, set the
/// track time and update.
fn new_animation(c: &mut Cpu, rider: u32, info: MainAnim, curr: FpuF32) -> R<()> {
    let custom = info.custom;
    // The start time in seconds (f22 of the old body).
    let step = lit(c, LIT_RATE_STEP);
    let start_time = info.object_frame * step;

    c.f[12] = curr.0;
    let object = info.object;
    // The animation id and source id the lookup answers through two lent words.
    let (anim_id, source_id) = lend(c, 0x10, |c, at| {
        let source_at = at.wrapping_add(SOURCE_ID);
        gcall(
            c,
            GET_ANIM_INFO,
            [rider.wrapping_add(R_SCRIPT_OBJ), object, at, source_at],
        )?;
        Ok((rd32(c, at), c.lbu(source_at) as u32))
    })?;
    let s4 = (anim_id << 8) | source_id;

    if rd8_set(c, custom.wrapping_add(CU_ALIGN_BODY)) {
        root_motion(c, rider, s4, start_time)?;
    }

    // The drift flag (start gate): the knee slew to the charge angle, the rider pushed forward
    // by the start-pose angle.
    if rd8_set(c, custom.wrapping_add(CU_SG_OFFSETS)) {
        crate::rider_29::call_rider_get_gate_charge_angle(c, rider)?;
        let knee = FpuF32(c.f[0]);
        let front = with_rider(c, rider, |r| {
            let front = lanes(r.matrix[1]);
            let knee_slew = &mut r.slewed[KNEE_SLEW];
            knee_slew.rate = 0.0;
            knee_slew.cur = knee.to_f32();
            knee_slew.target = knee.to_f32();
            front
        });
        crate::rider_24::call_rider_get_start_pose_angle(c, rider)?;
        let horiz = FpuF32(c.f[0]);
        let push = vscale(front, VuF32(horiz.0));
        with_rider(c, rider, |r| {
            r.position = floats(vadd(lanes(r.position), push))
        });
        crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;
    }

    // Flip the animation heading when the flag changed.
    let flipped = rd8_set(c, custom.wrapping_add(CU_FLIPPED)) as u32;
    if flipped != read_rider(c, rider, |r| r.was_flipped as u32) {
        c.f[12] = if flipped != 0 { lit(c, LIT_PI).0 } else { 0 };
        let anim = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::root_rotation::call_rotate_roots(c, anim, c.f[12])?;
        with_rider(c, rider, |r| r.was_flipped = flipped as i32);
    }

    // The blend-in frames as an unsigned float.
    let blend = info.blend_in;
    let blend_f = if (blend as i32) >= 0 {
        FpuF32::from_i32(blend as i32)
    } else {
        let half = FpuF32::from_i32(((blend & 1) | (blend >> 1)) as i32);
        half + half
    };
    let rate = info.play_rate;

    // Play it at its speed, set the track time, update.
    let anim = read_rider(c, rider, |r| r.rider_anim);
    with_anim(c, anim, |a| a.frame_rate_factor = f32::from_bits(rate));
    let start_step = lit(c, LIT_START_STEP);
    c.f[12] = (blend_f * start_step).0;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::rideranimbase::call_anim_controller_play_anim_direct_2(
        c, anim, ANIM_BANK, s4, c.f[12],
    )?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let sequence =
        ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, SEQUENCE)?;
    ssx3_game_animation::anim_play::call_anim_sequence_set_track_time(
        c,
        sequence,
        0,
        start_time.0,
    )?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::anim_pose::call_anim_controller_evaluate_pose(c, anim, 0)?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    with_anim(c, anim, |a| a.frame_rate_factor = f32::from_bits(ONE_BITS));
    Ok(())
}

/// Follow the track: the track position (x, y, z, 1) and Euler angles (degrees to radians)
/// replace the stored ones; the position moves by the script matrix times the position delta;
/// the velocity is the new position minus the old; the orientation turns by the Euler delta
/// (`EulerToQuat(z, y, x)` premultiplied); world matrix, animation tick, skeleton; the
/// board-root bone's velocity when flagged; the velocity per second when `dt > 0`; the
/// controller's model events 0 and 1.
fn follow_track(c: &mut Cpu, rider: u32, frame: u32, dt: FpuF32) -> R<()> {
    let new_track = [
        VuF32(rd32(c, frame.wrapping_add(F_POS))),
        VuF32(rd32(c, frame.wrapping_add(F_POS + 4))),
        VuF32(rd32(c, frame.wrapping_add(F_POS + 8))),
        VuF32::ONE,
    ];
    let d2r = lit(c, LIT_DEG2RAD);
    let (old_track, old_x, old_y, old_z, old_pos) = read_rider(c, rider, |r| {
        (
            lanes(r.script_curr_pos_offset),
            FpuF32::from_f32(r.script_curr_rot_x),
            FpuF32::from_f32(r.script_curr_rot_y),
            FpuF32::from_f32(r.script_curr_rot_z),
            lanes(r.position),
        )
    });
    let new_x = rdf(c, frame.wrapping_add(F_ROT)) * d2r;
    let new_y = rdf(c, frame.wrapping_add(F_ROT + 4)) * d2r;
    let new_z = rdf(c, frame.wrapping_add(F_ROT + 8)) * d2r;
    with_rider(c, rider, |r| {
        r.script_curr_pos_offset = floats(new_track);
        r.script_curr_rot_x = new_x.to_f32();
        r.script_curr_rot_y = new_y.to_f32();
        r.script_curr_rot_z = new_z.to_f32();
    });

    // pos += scriptMatrix * (track - oldTrack).
    let delta = vsub(new_track, old_track);
    let m = rider.wrapping_add(R_SCRIPT_MATRIX);
    let rows = [
        rdq(c, m),
        rdq(c, m.wrapping_add(0x10)),
        rdq(c, m.wrapping_add(0x20)),
        rdq(c, m.wrapping_add(0x30)),
    ];
    let moved = mat_mul(rows, delta);
    let pos = lanes(read_rider(c, rider, |r| r.position));
    let new_pos = vadd(pos, moved);
    let vel = vsub(new_pos, old_pos);
    with_rider(c, rider, |r| {
        r.position = floats(new_pos);
        r.velocity = floats(vel);
    });

    // The Euler delta (z, y, x) as a quaternion, premultiplied.
    c.f[12] = (new_z - old_z).0;
    c.f[13] = (new_y - old_y).0;
    c.f[14] = (new_x - old_x).0;
    let turn = lend(c, 0x10, |c, at| {
        crate::rider_12::call_quat_from_euler(c, at, c.f[12], c.f[13], c.f[14])?;
        Ok(rdq(c, at))
    })?;
    with_rider(c, rider, |r| {
        r.rotation = floats(q_mul(turn, lanes(r.rotation)))
    });
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

    // The board-root bone before the animation tick.
    let (model, board) = read_rider(c, rider, |r| (r.anim_model, r.bone_board_root as u32));
    let before = bone_position(c, model, board);
    // The animation tick and the skeleton update use the typed skeleton.
    crate::rider_motion::call_tick_animation(c, rider, dt.0)?;
    gcall(c, UPDATE_SKELETON, [rider])?;
    if read_rider(c, rider, |r| r.nis_show_board_visual_fx) != 0 {
        let now = bone_position(c, model, board);
        with_rider(c, rider, |r| r.velocity = floats(vsub(now, before)));
    }

    // The velocity per second.
    if FpuF32::ZERO.lt(dt) {
        with_rider(c, rider, |r| {
            for lane in &mut r.velocity[..3] {
                *lane = FpuF32::from_f32(*lane).div(dt).to_f32();
            }
        });
    }

    // The controller's model events: 0 switches the part on, 1 off.
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let sequence =
        ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, SEQUENCE)?;
    let events = sequence.wrapping_add(SEQ_EVENTS);
    if just_set(c, events, 0)? {
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::animmodel::call_show_part(c, model, PART, 0)?;
        c.lend_at(&[events], |c| {
            crate::handplantcontrol_6::call_flags64_move_to_second(c, events, 0)
        })?;
    } else if just_set(c, events, 1)? {
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::animmodel::call_hide_part(c, model, PART, 0)?;
        c.lend_at(&[events], |c| {
            crate::handplantcontrol_6::call_flags64_move_to_second(c, events, 1)
        })?;
    }
    Ok(())
}

/// Bone `bone`'s position quad of the model's skeleton; a pointer in no live block or a bone past
/// the block halts.
fn bone_position(c: &mut Cpu, model: u32, bone: u32) -> [VuF32; 4] {
    match skel_bone(c, model, bone) {
        Some(r) => [VuF32(r[0]), VuF32(r[1]), VuF32(r[2]), VuF32(r[3])],
        None => {
            (c.hooks.fatal)(
                c,
                0x0012_4788,
                "Rider_ApplyScriptTrack: skeleton array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    }
}

/// Event `n` is set and has just changed (`isSet1`, then `isJustChanged`).
fn just_set(c: &mut Cpu, events: u32, n: u32) -> R<bool> {
    if c.peek_at(&[events], |c| {
        crate::handplantcontrol_6::call_flags64_test(c, events, n)
    })? == 0
    {
        return Ok(false);
    }
    Ok(c.peek_at(&[events], |c| {
        crate::handplantcontrol_6::call_flags64_test_second(c, events, n)
    })? != 0)
}

/// `void Rider_ApplyScriptTrack(Rider* rider, ScriptFrame* frame, int events, float currFrame,
/// float frameDelta)` (0x00124788): drives a rider from a script track (cutscene / start gate).
///
/// Event bit 0 (a new main animation on this frame): when the frame has one and it starts at
/// `currFrame`, look it up in the rider's script object; with root motion, move the rider by the
/// sampled root transform; with the drift flag, set the knee slew to the gate charge angle and
/// push the rider forward by the start-pose angle; flip the animation heading when the flag
/// changed; play it at its start time, set the track time and update. A frame with no main
/// animation, or one that starts elsewhere, ends the call there. Event bit 1 with no main
/// animation plays animation 5. Then the track is followed (the position through the script
/// matrix, the Euler angles, the velocity, the animation and skeleton, the controller's model
/// events) and the bounds and the sphere tree are updated around the hips at the rider's height.
pub fn rider_apply_script_track(
    c: &mut Cpu,
    rider: u32,
    frame: u32,
    events: u32,
    curr: FpuF32,
    dt: FpuF32,
) -> R<()> {
    if events & 1 != 0 {
        if rd32(c, frame.wrapping_add(F_NUM_MAIN)) == 0 {
            return Ok(());
        }
        let info = rd32(c, frame.wrapping_add(F_MAIN_ANIM));
        let info = main_anim(c, info);
        let start = FpuF32::from_i32(info.start_frame);
        if !start.eq_s(curr) {
            return Ok(());
        }
        new_animation(c, rider, info, curr)?;
    } else if events & 2 != 0 && rd32(c, frame.wrapping_add(F_NUM_MAIN)) == 0 {
        c.f[12] = MINUS_ONE;
        let anim = read_rider(c, rider, |r| r.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c, anim, ANIM_END, 0, c.f[12],
        )?;
    }

    follow_track(c, rider, frame, dt)?;

    // The bounds: the hips bone at the rider's height, then the sphere tree.
    let (model, hips, height) = read_rider(c, rider, |r| {
        (r.anim_model, r.bone_hips as u32, r.position[2])
    });
    let mut p = bone_position(c, model, hips);
    p[2] = VuF32::from_f32(height);
    lend(c, 0x10, |c, at| {
        wrq(c, at, p);
        gcall(c, UPDATE_BOUNDS, [rider, at])
    })?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, UPDATE_SPHERE_TREE, [rider])?;
    Ok(())
}

fn a_rider_apply_script_track(c: &mut Cpu) {
    adapt(c, e_rider_apply_script_track)
}

fn e_rider_apply_script_track(c: &mut Cpu, a: &Args) -> Done {
    rider_apply_script_track(c, a.w(0), a.w(1), a.w(2), a.f(0), a.f(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_ApplyScriptTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_apply_script_track(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00124788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_apply_script_track)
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
        let r = rider_apply_script_track(
            c,
            x0,
            x1,
            x2,
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0012_4788,
    a_rider_apply_script_track,
    "Rider_ApplyScriptTrack",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;
    const M_BONES: u32 = 0x2c;
    const M_SCALE: u32 = 0x140;
    // The rider's raw offsets the fixture writes and compares (the code reads `race::Rider`).
    const R_POS: u32 = 0x110;
    const R_ROT: u32 = 0x120;
    const R_FRONT: u32 = 0x1b0;
    const R_VEL: u32 = 0x1e0;
    const R_KNEE_SLEW: u32 = 0x2c8;
    const R_FLIPPED: u32 = 0x2d8;
    const R_ANIM_MODEL: u32 = 0x780;
    const R_RIDER_ANIM: u32 = 0x784;
    const R_BONE_HIPS: u32 = 0x89c;
    const R_BONE_BOARD_ROOT: u32 = 0x8a0;
    const R_TRACK_POS: u32 = 0xae0;
    const R_TRACK_ANG: u32 = 0xaf0;
    const R_BONE_VELOCITY: u32 = 0xafc;
    // The main animation record's offsets (`ObjectEntry`).
    const MA_OBJECT: u32 = 0;
    const MA_START_FRAME: u32 = 4;
    const MA_OBJECT_FRAME: u32 = 0x10;
    const MA_PLAY_RATE: u32 = 0x14;
    const MA_BLEND_IN: u32 = 0x18;
    const MA_CUSTOM: u32 = 0x1c;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, put_vec};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x64a0;
    const MAGIC: u32 = 0x5e07_004a;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x2_0000;
    const MODEL: u32 = DATA + 0x2_1000;
    const ANIM: u32 = DATA + 0x2_1400;
    const LPOS: u32 = DATA + 0x2_1800;
    const LROT: u32 = DATA + 0x2_1900;
    const BONES: u32 = DATA + 0x2_1a00;
    const FI: u32 = DATA + 0x2_2000;
    const INFO: u32 = DATA + 0x2_2100;
    const FLAGS: u32 = DATA + 0x2_2200;
    /// The fakes' control words: a call counter, the answers of the event queries (bit `n`
    /// answers event `n`), the lookup's answers, the angle results (by call counter), the
    /// templates the transform and Euler fakes write, and the record.
    const FX: u32 = DATA + 0x2_3000;
    const FX_CTR: u32 = FX;
    const FX_PENDING: u32 = FX + 4;
    const FX_FIRED: u32 = FX + 8;
    const FX_ANIM_ID: u32 = FX + 0xc;
    const FX_SOURCE_ID: u32 = FX + 0x10;
    const FX_ANGLES: u32 = FX + 0x20;
    const FX_POSE: u32 = FX + 0x100;
    const FX_EULER: u32 = FX + 0x140;
    const REC_NEXT: u32 = FX + 0x180;
    const REC: u32 = DATA + 0x3_0000;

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

    /// A gated fake: log the call (the boundary oracle's), then do what the callee's outputs and
    /// results need. What the callee reads through a pointer is recorded into RAM so the
    /// comparison sees it.
    fn fake_one(c: &mut Cpu, target: u32) {
        let (a0, a1, a2, a3) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            c.g[A2][0] as u32,
            c.g[A3][0] as u32,
        );
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        let n = c.bus.read32(FX_CTR);
        c.bus.write32(FX_CTR, n + 1);
        let bit = |c: &mut Cpu, at: u32| ((c.bus.read32(at) >> (a1 & 1)) & 1) as u64;
        match target {
            GET_ANIM_INFO => {
                let id = c.bus.read32(FX_ANIM_ID);
                c.bus.write32(a2, id);
                let src = c.bus.read32(FX_SOURCE_ID) as u8;
                c.bus.write8(a3, src);
            }
            MODEL_ROOT_XFORM => {
                for i in 0..8 {
                    let w = c.bus.read32(FX_POSE + 4 * i);
                    c.bus.write32(a0.wrapping_add(4 * i), w);
                }
            }
            CHANGE_ORIENT_OFFSET => {
                let w: Vec<u32> = (0..8)
                    .map(|i| c.bus.read32(a1.wrapping_add(4 * i)))
                    .collect();
                rec_words(c, &w);
            }
            UPDATE_BOUNDS => {
                let w: Vec<u32> = (0..4)
                    .map(|i| c.bus.read32(a1.wrapping_add(4 * i)))
                    .collect();
                rec_words(c, &w);
            }
            QUAT_FROM_EULER => {
                for i in 0..4 {
                    let w = c.bus.read32(FX_EULER + 4 * i);
                    c.bus.write32(a1.wrapping_add(4 * i), w);
                }
                let f14 = c.f[14];
                rec_words(c, &[f14]);
            }
            GATE_CHARGE_ANGLE | START_POSE_ANGLE => {
                c.f[0] = c.bus.read32(FX_ANGLES + 4 * (n & 7));
            }
            EVENT_PENDING => c.g[V0][0] = bit(c, FX_PENDING),
            EVENT_FIRED => c.g[V0][0] = bit(c, FX_FIRED),
            _ => {}
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_one(c, $addr);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_anim_info s07 OVERRIDE_00280520 f_00280520__generated GET_ANIM_INFO;
        fake_sample_pose s10 OVERRIDE_00312660 f_00312660__generated SAMPLE_ANIM_POSE;
        fake_root_xform s10 OVERRIDE_0030ECD8 f_0030ecd8__generated MODEL_ROOT_XFORM;
        fake_orient_offset s10 OVERRIDE_00311BF0 f_00311bf0__generated CHANGE_ORIENT_OFFSET;
        fake_heading_offset s10 OVERRIDE_00311B48 f_00311b48__generated CHANGE_HEADING_OFFSET;
        fake_play_direct s10 OVERRIDE_003129E0 f_003129e0__generated PLAY_FROM_ANIM_ID;
        fake_controller s10 OVERRIDE_00311B20 f_00311b20__generated GET_CONTROLLER;
        fake_track_time s10 OVERRIDE_00313CF0 f_00313cf0__generated SET_TRACK_TIME;
        fake_setup s10 OVERRIDE_00312598 f_00312598__generated SETUP_ANIMATION;
        fake_anim_play s10 OVERRIDE_003128E8 f_003128e8__generated ANIM_PLAY;
        fake_event_on s10 OVERRIDE_0030E9E0 f_0030e9e0__generated MODEL_EVENT_ON;
        fake_event_off s10 OVERRIDE_0030EA80 f_0030ea80__generated MODEL_EVENT_OFF;
        fake_world_matrix s00 OVERRIDE_0011E098 f_0011e098__generated BUILD_WORLD_MATRIX;
        fake_gate_angle s00 OVERRIDE_00115AB0 f_00115ab0__generated GATE_CHARGE_ANGLE;
        fake_pose_angle s00 OVERRIDE_00115B08 f_00115b08__generated START_POSE_ANGLE;
        fake_euler s00 OVERRIDE_001241C0 f_001241c0__generated QUAT_FROM_EULER;
        fake_tick s00 OVERRIDE_0011EB60 f_0011eb60__generated TICK_ANIMATION;
        fake_skeleton s00 OVERRIDE_0011EB98 f_0011eb98__generated UPDATE_SKELETON;
        fake_bounds s00 OVERRIDE_0011E150 f_0011e150__generated UPDATE_BOUNDS;
        fake_sphere_tree s00 OVERRIDE_00106828 f_00106828__generated UPDATE_SPHERE_TREE;
        fake_pending s01 OVERRIDE_001446A0 f_001446a0__generated EVENT_PENDING;
        fake_fired s01 OVERRIDE_001446B8 f_001446b8__generated EVENT_FIRED;
        fake_clear s01 OVERRIDE_00144670 f_00144670__generated EVENT_CLEAR;
    }

    /// The kernel map, and the float arguments the callees do not take zeroed (the old body
    /// leaves whatever its own float code left in `f12`/`f13` at every call; only the callees
    /// below read `f12`, only the Euler quaternion `f13`).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let (f12, f13) = match r[0] as u32 {
            SAMPLE_ANIM_POSE
            | CHANGE_HEADING_OFFSET
            | PLAY_FROM_ANIM_ID
            | SET_TRACK_TIME
            | ANIM_PLAY
            | TICK_ANIMATION => (true, false),
            QUAT_FROM_EULER => (true, true),
            GET_ANIM_INFO | MODEL_ROOT_XFORM | CHANGE_ORIENT_OFFSET | GET_CONTROLLER
            | SETUP_ANIMATION | MODEL_EVENT_ON | MODEL_EVENT_OFF | BUILD_WORLD_MATRIX
            | GATE_CHARGE_ANGLE | START_POSE_ANGLE | UPDATE_SKELETON | UPDATE_BOUNDS
            | UPDATE_SPHERE_TREE | EVENT_PENDING | EVENT_FIRED | EVENT_CLEAR => (false, false),
            _ => return fakes::kernel_map(c, r),
        };
        let mut m = *r;
        if !f12 {
            m[5] = 0;
        }
        if !f13 {
            m[6] = 0;
        }
        Map::As(m)
    }

    fn new(c: &mut Cpu) {
        a_rider_apply_script_track(c);
    }

    /// A vector of floats of magnitude `k`, now and then an edge value (denormal, huge, zero).
    fn vec4(c: &mut Cpu, r: &mut Rng, at: u32, k: f32) {
        let mut v = [0u32; 4];
        for l in v.iter_mut() {
            *l = if r.next_u32() % 16 == 0 {
                r.edge_f32()
            } else {
                r.f32(k)
            };
        }
        put_vec(c, at, v);
    }

    /// `Rider_ApplyScriptTrack`. By seed: event bits 0-3 (bit 0 with an inactive frame, with the
    /// animation starting elsewhere, and starting on this frame; bit 1 alone with and without an
    /// active frame); with the animation starting here: the three flag bytes each 0, 1 or -1
    /// (root motion on and off; the drift flag on and off; the heading flag equal to the rider's
    /// or not, set and clear), the blend-in frames with the top bit set or not, the lookup's
    /// answers; every combination of the two model-event queries (pending and fired for events 0
    /// and 1: the on, the off and the no-event paths); the board-root velocity flag set or not;
    /// the frame delta positive, zero or negative; random vectors in the rider, the pose
    /// templates, the model arrays and the matrix (a lane now and then an edge float). Every
    /// callee is a fake that logs its arguments (the sampled pose, the orientation offset, the
    /// Euler quaternion's `f14` and the bound-box vector through RAM). Not reachable: a callee
    /// unwinding (the boundary fakes never unwind).
    #[test]
    fn rider_apply_script_track_boundary() {
        fakes::boundary_mapped(
            new,
            1600,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_004a_0000 ^ 0x0012_4788, 0);
                c.pc = 0x0012_4788;
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);

                // `.lit4` constants and the pivot.
                let gp_lits = [
                    (LIT_RATE_STEP, 1.0f32 / 60.0),
                    (LIT_PI, std::f32::consts::PI),
                    (LIT_START_STEP, 1.0 / 60.0),
                    (LIT_DEG2RAD, std::f32::consts::PI / 180.0),
                ];
                for (off, v) in gp_lits {
                    c.bus.write32(GAME_GP - off, v.to_bits());
                }
                vec4(c, &mut r, PIVOT, 4.0);

                // The fakes' answers.
                for i in 0..2 {
                    vec4(c, &mut r, FX_POSE + 0x10 * i, 2.0);
                }
                vec4(c, &mut r, FX_EULER, 1.0);
                c.bus.write32(FX_PENDING, r.next_u32());
                c.bus.write32(FX_FIRED, r.next_u32());
                c.bus.write32(FX_ANIM_ID, r.next_u32() % 0x1000);
                c.bus.write32(FX_SOURCE_ID, r.next_u32() % 0x100);
                for i in 0..8 {
                    let w = r.f32(30.0);
                    c.bus.write32(FX_ANGLES + 4 * i, w);
                }

                // The rider.
                for o in [
                    R_POS,
                    R_ROT,
                    R_FRONT,
                    R_VEL,
                    R_KNEE_SLEW,
                    R_TRACK_POS,
                    R_TRACK_ANG,
                ] {
                    vec4(c, &mut r, RIDER + o, 8.0);
                }
                for i in 0..4 {
                    vec4(c, &mut r, RIDER + R_SCRIPT_MATRIX + 0x10 * i, 1.5);
                }
                c.bus.write32(RIDER + R_FLIPPED, r.next_u32() % 2);
                c.bus.write32(RIDER + R_ANIM_MODEL, MODEL);
                c.bus.write32(RIDER + R_RIDER_ANIM, ANIM);
                c.bus.write32(RIDER + R_BONE_HIPS, r.next_u32() % 4);
                c.bus.write32(RIDER + R_BONE_BOARD_ROOT, r.next_u32() % 4);
                c.bus.write32(RIDER + R_BONE_VELOCITY, r.next_u32() % 2);

                // The animation model.
                for (o, v) in [(M_LOCAL_POS, LPOS), (M_LOCAL_ROT, LROT), (M_BONES, BONES)] {
                    c.bus.write32(MODEL + o, v);
                }
                c.note_block(LPOS, 0x10 * 4);
                c.note_block(LROT, 0x10 * 4);
                c.note_block(BONES, 0x20 * 4);
                vec4(c, &mut r, MODEL + M_SCALE, 2.0);
                for i in 0..4 {
                    vec4(c, &mut r, LPOS + 0x10 * i, 3.0);
                    vec4(c, &mut r, LROT + 0x10 * i, 1.0);
                    vec4(c, &mut r, BONES + 0x20 * i, 6.0);
                    vec4(c, &mut r, BONES + 0x20 * i + 0x10, 1.0);
                }

                // The script frame and its main animation.
                let active = if r.next_u32() % 5 == 0 { 0 } else { 1 };
                c.bus.write32(FI + F_NUM_MAIN, active);
                c.bus.write32(FI + F_MAIN_ANIM, INFO);
                for o in 0..3 {
                    c.bus.write32(FI + F_POS + 4 * o, r.f32(50.0));
                    c.bus.write32(FI + F_ROT + 4 * o, r.f32(30.0));
                }
                let frame = r.next_u32() % 200;
                c.bus.write32(INFO + MA_OBJECT, r.next_u32() % 8);
                c.bus.write32(INFO + MA_START_FRAME, frame);
                c.bus.write32(INFO + MA_OBJECT_FRAME, r.f32(60.0));
                c.bus.write32(INFO + MA_PLAY_RATE, r.f32(2.0));
                let blend = match r.next_u32() % 4 {
                    0 => 0x8000_0000 | r.next_u32() % 300,
                    _ => r.next_u32() % 300,
                };
                c.bus.write32(INFO + MA_BLEND_IN, blend);
                c.bus.write32(INFO + MA_CUSTOM, FLAGS);
                for i in 0..3 {
                    let b = match r.next_u32() % 4 {
                        0 | 1 => 0u8,
                        2 => 1,
                        _ => 0xff,
                    };
                    c.bus.write8(FLAGS + i, b);
                }

                // Arguments.
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(FI);
                c.g[A2][0] = (seed % 4) as u64;
                let cur = if r.next_u32() % 5 == 0 {
                    frame + 1
                } else {
                    frame
                };
                c.f[12] = (cur as f32).to_bits();
                c.f[13] = [0.0f32, 1.0 / 60.0, 0.5, -1.0][(seed / 4 % 4) as usize].to_bits();
                // The main animation record is a typed heap object on about half the seeds.
                crate::difftest::maybe_stale::<ssx3_game_base::inseq_state::ObjectEntry>(
                    c, &mut r, INFO,
                );
            },
            map,
            &[],
        );
    }
}
