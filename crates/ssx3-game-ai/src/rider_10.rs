//! `src/ai/rider.cpp` and `src/ai/ai.cpp`, native (cluster n7, list `list-n7-ai-rider-10`):
//! `Rider_UpdateSpeedAnims` (`cRider::updateLookAnims`), `Rider_UpdateLegIKBlend`
//! (`cRider::updateLegIK`) and `Rider_RefreshOverlaps` (`cRider::updateOverlapList`).
//!
//! The rider is read and changed through the typed `Rider`; its model stays in guest RAM at its layout.
//! The look channels' enable words, local rotations and the second bone index (`+0x940..+0x9c0`,
//! `+0x8ac`) are bytes the typed rider does not name: they stay raw, through the offsets below.
//! The relative velocity, the quaternion of each look channel, the rotation rows and every other
//! temporary of the old body (it round-tripped them through its stack frame) are Rust values.
//!
//! Floats: the VU0 macro code (vector subtract and add, the four-lane dot product, `sqrt` into Q,
//! the quaternion product) goes through [`VuF32`] lane by lane in the old instruction order; the
//! FPU code (the playback rate, the rotation rows, every compare) goes through [`FpuF32`]. The
//! `.lit4` constants are read through `gp` as the old body does.
//!
//! Tick rate: `Rider_UpdateSpeedAnims` has no per-tick quantity (the rate follows the speed; the
//! "every sixth AI tick" phase is load spreading and stays in ticks). `Rider_UpdateLegIKBlend`
//! moves the blend by 0.05 per 60 Hz tick: at another rate the step is scaled by `60/rate` and the
//! settle band is `target +- step` (at 60 the `.lit4` band words are used, bit for bit).
//!
//! Not reproduced on purpose: cycle charges, the old frames (`s0`, `s1`, `f20`..`f23`, `ra`
//! saves), VU0 register/accumulator/Q leftovers, FCC and FPR leftovers, and the stack scratch the
//! old body wrote below its frame. `f12` is set to -1.0 before each `AnimController_PlayAnim`
//! call and stays there (the old body left it), so the `GetLayerAnimId` calls of the later
//! channels see it. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::anim::with_sequence;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::with_rider;
use ssx3_game_base::tick;
use ssx3_game_intersect::overlap_gather::overlap_list_gather_all_box;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `void AnimController_PlayAnim(AnimController*, int anim, int flags, float blend /*f12*/)`.
const PLAY_ANIM: u32 = 0x0031_28e8;
const UPDATE_SPEED_ANIMS_ENTRY: u32 = 0x0012_0378;
/// `int AI_GetFrameCounter()`.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `void OverlapList_GatherAll(OverlapList*, Bounds*)` (called by value: the box core).
#[cfg(test)]
const OVERLAP_LIST_GATHER_ALL: u32 = 0x0033_2db8;
/// `void Rider_FindNearbyLights(Rider*)`.
const FIND_NEARBY_LIGHTS: u32 = 0x0012_2088;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The sub-state (control state) in which the velocity gets 1000 added along z and the rider is
/// never "still" (hand plant).
const SUB_STATE_HANDPLANT: u32 = 11;
/// The animation layers whose playback rate follows the speed.
const RATE_LAYERS: [u32; 3] = [3, 4, 5];
/// How many ticks the channel pass is spread over.
const CHANNEL_PERIOD: i32 = 6;

/// `.lit4` words (`gp`-relative): the speed that maps to rate 1 (1666.67), the forward limit
/// (416.67), the up limit (888.89) and the "still" speed (138.89).
const LIT_MAX_SPEED: u32 = 0x7944;
const LIT_FWD_LIMIT: u32 = 0x7940;
const LIT_UP_LIMIT: u32 = 0x793c;
const LIT_STILL_SPEED: u32 = 0x7938;
/// The leg-IK band words: towards 0, the step and the lower edge (`-0.05`); towards 1, the upper
/// edge (`1.05`), the step and the lower edge (`0.95`).
const LIT_AIR_STEP: u32 = 0x7934;
const LIT_AIR_LOWER: u32 = 0x7930;
const LIT_GROUND_UPPER: u32 = 0x792c;
const LIT_GROUND_STEP: u32 = 0x7928;
const LIT_GROUND_LOWER: u32 = 0x7924;

/// 0.5, 2.0 and 1000.0.
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);
const LIFT: VuF32 = VuF32(0x447a_0000);
/// The animation categories (`GetLayerAnimEntry(layer 2) - 0x14 < 7`) of the air/spin animations.
const AIR_ANIM_FIRST: u32 = 0x14;
const AIR_ANIM_COUNT: u32 = 7;
/// The animation layer whose current animation decides the leg-IK target.
const LEG_IK_LAYER: u32 = 2;
/// `-1.0`: the blend of the played look animations.
const PLAY_BLEND: u32 = 0xbf80_0000;

/// Where a channel's bone index sits in the rider.
enum Bone {
    Head,
    Hips,
    /// An offset the typed rider does not name.
    Raw(u32),
}

/// One look channel: the animation layer, the first of its seven animations (still, up/down,
/// forward/back, side, upside down), the enable word, the bone index field, and the two local
/// rotations (plain, fakie).
struct Channel {
    layer: u32,
    base: u32,
    enable: u32,
    bone: Bone,
    local: u32,
    local_fakie: u32,
}

const CHANNELS: [Channel; 3] = [
    Channel {
        layer: 3,
        base: 0x19b,
        enable: 0x940,
        bone: Bone::Head,
        local: 0x950,
        local_fakie: 0x960,
    },
    Channel {
        layer: 4,
        base: 0x1a2,
        enable: 0x970,
        bone: Bone::Raw(0x8ac),
        local: 0x980,
        local_fakie: 0x990,
    },
    Channel {
        layer: 5,
        base: 0x1a9,
        enable: 0x9a0,
        bone: Bone::Hips,
        local: 0x9b0,
        local_fakie: 0x9c0,
    },
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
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

/// `vsub.xyzw` / `vadd.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`) and `w = 0`: the cross product `a x b`.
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

/// The step `x` (a per-60-Hz-tick amount) as the amount of one tick at the game's rate (`x`
/// itself at 60).
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

// --- Rider_UpdateSpeedAnims. -------------------------------------------------------------------

/// The animation of one look channel (`base + 0..6`) from where the velocity `v` lies in the
/// frame of the bone's rotation times the channel's local rotation: mostly along the up row
/// (above `up_limit`, and more than along the forward row) gives `+1` / `+2` by sign; along the
/// forward row (above `fwd_limit`) `+3` / `+4`; otherwise `+5`, or `+6` when the third row
/// points against the velocity.
fn pick_look_anim(
    c: &mut Cpu,
    r: u32,
    ch: &Channel,
    v: V4,
    up_limit: FpuF32,
    fwd_limit: FpuF32,
) -> u32 {
    let (fakie, model, head, hips) = read_rider(c, r, |x| {
        (
            x.is_riding_fakie != 0,
            x.anim_model,
            x.bone_head,
            x.bone_hips,
        )
    });
    let bone_index = match ch.bone {
        Bone::Head => head as u32,
        Bone::Hips => hips as u32,
        Bone::Raw(off) => rd32(c, r.wrapping_add(off)),
    };
    let bone = match skel_bone(c, model, bone_index) {
        Some(b) => b,
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_SPEED_ANIMS_ENTRY,
                "Rider_UpdateSpeedAnims: skeleton array missing or bone past its block",
            );
            [0; 8]
        }
    };
    let local_at = if fakie { ch.local_fakie } else { ch.local };
    let bone_rot = [
        VuF32(bone[4]),
        VuF32(bone[5]),
        VuF32(bone[6]),
        VuF32(bone[7]),
    ];
    let local = rdq(c, r.wrapping_add(local_at));
    let q = qmul(bone_rot, local);
    let (qx, qy, qz, qw) = (fpu(q[0]), fpu(q[1]), fpu(q[2]), fpu(q[3]));

    // The forward and up rows of the rotation, in the old operation order.
    let yy = qy * qy;
    let zz = qz * qz;
    let xx = qx * qx;
    let xz = qx * qz;
    let wy = qw * qy;
    let wz = qw * qz;
    let xy = qx * qy;
    let t1 = yy + zz;
    let yz = qz * qy;
    let t7 = xx + yy;
    let wx = qw * qx;
    let fwd_z = xz - wy;
    let fwd_y = xy + wz;
    let t1 = t1 + t1;
    let up_x = xz + wy;
    let up_y = yz - wx;
    let t7 = t7 + t7;
    let fwd_x = FpuF32::ONE - t1;
    let fwd_z = fwd_z + fwd_z;
    let fwd_y = fwd_y + fwd_y;
    let up_x = up_x + up_x;
    let up_z = FpuF32::ONE - t7;
    let up_y = up_y + up_y;
    let fwd_row = [vu(fwd_x), vu(fwd_y), vu(fwd_z), VuF32::ZERO];
    let up_row = [vu(up_x), vu(up_y), vu(up_z), VuF32::ZERO];
    let fwd = fpu(vdot(v, fwd_row));
    let up = fpu(vdot(v, up_row));

    let up_abs = up.abs();
    if up_limit.lt(up_abs) && fwd.abs().lt(up_abs) {
        return if FpuF32::ZERO.lt(up) {
            ch.base + 1
        } else {
            ch.base + 2
        };
    }
    if fwd_limit.lt(fwd.abs()) {
        return if fwd.lt(FpuF32::ZERO) {
            ch.base + 4
        } else {
            ch.base + 3
        };
    }

    // Still: the third row decides whether the part is upside down.
    let xx = qx * qx;
    let zz = qz * qz;
    let yz = qy * qz;
    let wx = qw * qx;
    let xy = qy * qx;
    let wz = qw * qz;
    let t0 = zz + xx;
    let t0 = t0 + t0;
    let side_z = yz + wx;
    let side_x = xy - wz;
    let side_y = FpuF32::ONE - t0;
    let side_z = side_z + side_z;
    let side_x = side_x + side_x;
    let side_row = [vu(side_x), vu(side_y), vu(side_z), VuF32::ZERO];
    let side = fpu(vdot(v, side_row));
    if side.lt(FpuF32::ZERO) {
        ch.base + 6
    } else {
        ch.base + 5
    }
}

/// `void Rider_UpdateSpeedAnims(Rider* r)` (0x120378): the playback rate of the sequences on
/// layers 3..5 is `|velocity - ground velocity| / 1666.67` clamped to `[0.5, 2]`; on the tick
/// whose frame counter modulo 6 equals the rider's AI index (`+0x86c`) each enabled look channel
/// (`+0x940`, `+0x970`, `+0x9a0`) picks its animation (the "still" one at low speed, never in the
/// hand-plant state, which also adds 1000 to the velocity's z) and plays it when it differs from
/// the layer's current one.
pub fn rider_update_speed_anims(c: &mut Cpu, r: u32) -> R<()> {
    let max_speed = lit(c, LIT_MAX_SPEED);
    let fwd_limit = lit(c, LIT_FWD_LIMIT);
    let (velocity, ground) = read_rider(c, r, |x| (lanes(x.velocity), lanes(x.ground_velocity)));
    let mut v = vsub(velocity, ground);
    let speed = fpu(vlength(v));
    let up_limit = lit(c, LIT_UP_LIMIT);

    // The playback rate of the three layers' sequences.
    let ratio = speed.div(max_speed);
    let mut rate = HALF;
    if HALF.le(ratio) {
        rate = ratio.min(TWO);
    }
    for layer in RATE_LAYERS {
        let anim = read_rider(c, r, |x| x.rider_anim);
        if ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, layer)? != 0 {
            let anim = read_rider(c, r, |x| x.rider_anim);
            let seq =
                ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, layer)?;
            with_sequence(c, seq, |s| s.time_scale = rate.to_f32());
        }
    }

    // Every sixth tick, on the rider's phase: the channels.
    let counter = gcall(c, AI_GET_FRAME_COUNTER, [0u32; 0])? as i32;
    let phase = read_rider(c, r, |x| x.ai_index);
    if counter.wrapping_rem(CHANNEL_PERIOD) != phase {
        return Ok(());
    }
    let still_speed = lit(c, LIT_STILL_SPEED);
    let mut still = speed.le(still_speed);
    if crate::rider_accessors::call_get_sub_state(c, r)? == SUB_STATE_HANDPLANT {
        still = false;
        let lift = [VuF32::ZERO, VuF32::ZERO, LIFT, VuF32::ZERO];
        v = vadd(v, lift);
    }
    for ch in &CHANNELS {
        if rd32(c, r.wrapping_add(ch.enable)) == 0 {
            continue;
        }
        let anim = read_rider(c, r, |x| x.rider_anim);
        let current = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim, ch.layer)?;
        let wanted = if still {
            ch.base
        } else {
            pick_look_anim(c, r, ch, v, up_limit, fwd_limit)
        };
        if wanted != current {
            let anim = read_rider(c, r, |x| x.rider_anim);
            c.f[12] = PLAY_BLEND;
            gcall(c, PLAY_ANIM, [anim, wanted, 0])?;
        }
    }
    Ok(())
}

fn a_rider_update_speed_anims(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_speed_anims(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_UpdateLegIKBlend. -------------------------------------------------------------------

/// `void Rider_UpdateLegIKBlend(Rider* r)` (0x120d90): the leg-IK blend (`+0x318`) approaches 0
/// while the animation category of layer 2 is `0x14..=0x1a` (air and spin animations), else 1,
/// by 0.05 per 60 Hz tick, never overshooting: above `target + step` it drops by the step, below
/// `target - step` it rises by it, inside the band it snaps to the target.
pub fn rider_update_leg_ik_blend(c: &mut Cpu, r: u32) -> R<()> {
    let anim = read_rider(c, r, |x| x.rider_anim);
    let entry = ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, LEG_IK_LAYER)?;
    let blend = FpuF32::from_f32(read_rider(c, r, |x| x.leg_ik));
    let at_60 = tick::rate(c) == 60;
    let new = if entry.wrapping_sub(AIR_ANIM_FIRST) < AIR_ANIM_COUNT {
        // Towards 0.
        let lit_step = lit(c, LIT_AIR_STEP);
        let step = rate_step_60(c, lit_step);
        if step.lt(blend) {
            blend - step
        } else {
            let lower = if at_60 {
                lit(c, LIT_AIR_LOWER)
            } else {
                FpuF32::ZERO - step
            };
            if blend.lt(lower) {
                blend + step
            } else {
                FpuF32::ZERO
            }
        }
    } else {
        // Towards 1.
        let lit_upper = lit(c, LIT_GROUND_UPPER);
        let lit_step = lit(c, LIT_GROUND_STEP);
        let step = rate_step_60(c, lit_step);
        let upper = if at_60 { lit_upper } else { FpuF32::ONE + step };
        if upper.lt(blend) {
            blend - step
        } else {
            let lower = if at_60 {
                lit(c, LIT_GROUND_LOWER)
            } else {
                FpuF32::ONE - step
            };
            if blend.lt(lower) {
                blend + step
            } else {
                FpuF32::ONE
            }
        }
    };
    with_rider(c, r, |x| x.leg_ik = new.to_f32());
    Ok(())
}

fn a_rider_update_leg_ik_blend(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_update_leg_ik_blend(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_RefreshOverlaps. --------------------------------------------------------------------

/// `void Rider_RefreshOverlaps(Rider* r)` (0x120e50): query the rider's overlap list (`+0x860`)
/// with its bounds (`bounds_min`/`bounds_max`, handed to `OverlapList_GatherAll`'s box core by
/// value), then pick the rider's nearby lights.
pub fn rider_refresh_overlaps(c: &mut Cpu, r: u32) -> R<()> {
    let (list, min, max) = read_rider(c, r, |x| (x.overlap_list, x.bounds_min, x.bounds_max));
    let corner = |v: [f32; 4]| [v[0], v[1], v[2]].map(FpuF32::from_f32);
    overlap_list_gather_all_box(c, list, corner(min), corner(max))?;
    gcall(c, FIND_NEARBY_LIGHTS, [r])?;
    Ok(())
}

fn a_rider_refresh_overlaps(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_refresh_overlaps(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_UpdateLegIKBlend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_leg_ik_blend(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120d90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_leg_ik_blend)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_update_leg_ik_blend(c, x0);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_RefreshOverlaps called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_refresh_overlaps(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_refresh_overlaps)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_refresh_overlaps(c, x0);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateSpeedAnims called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_speed_anims(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_speed_anims)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_update_speed_anims(c, x0);
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_0378,
        a_rider_update_speed_anims,
        "Rider_UpdateSpeedAnims",
    ),
    (
        0x0012_0d90,
        a_rider_update_leg_ik_blend,
        "Rider_UpdateLegIKBlend",
    ),
    (
        0x0012_0e50,
        a_rider_refresh_overlaps,
        "Rider_RefreshOverlaps",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::cells::put_root;
    use crate::difftest::cells::{INSTANCES, OTHERS, PATCHES, pick, pick_box, put_margins};
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill, hold_live};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::{OverlapList, Rider};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x63f0;
    const MAGIC: u32 = 0x5e07_003f;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x30000;
    const R_VELOCITY: u32 = 0x1e0;
    const R_GROUND_VELOCITY: u32 = 0x3d0;
    const R_LEG_BLEND: u32 = 0x318;
    const R_FAKIE: u32 = 0x320;
    const R_MODEL: u32 = 0x780;
    const R_AI_INDEX: u32 = 0x86c;
    const M_BONES: u32 = 0x2c;
    const BONE_ROT: u32 = 0x10;

    /// The rider offset of a channel's bone index field.
    fn bone_offset(b: &Bone) -> u32 {
        match b {
            Bone::Head => 0x8a8,
            Bone::Hips => 0x89c,
            Bone::Raw(o) => *o,
        }
    }
    const MODEL: u32 = DATA + 0x31000;
    const BONES: u32 = DATA + 0x32000;
    const SEQS: u32 = DATA + 0x33000;
    /// Answers of the fakes: `GetLayerSequence` and `GetLayerAnimId` by layer (`& 7`), the frame
    /// counter, the sub-state and the layer-2 animation entry.
    const FX: u32 = DATA + 0x34000;
    const FX_SEQ: u32 = FX;
    const FX_ANIM_ID: u32 = FX + 0x40;
    const FX_FRAME: u32 = FX + 0x80;
    const FX_SUB: u32 = FX + 0x84;
    const FX_ENTRY: u32 = FX + 0x88;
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

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, and `f12` (the value the old body
    // leaves in it is part of what is compared).
    gated_fakes! {
        fake_layer_seq s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[1, a0, a1, f12]);
            c.bus.read32(FX_SEQ + 4 * (a1 & 7))
        }
        fake_anim_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[2, a0, a1, f12]);
            c.bus.read32(FX_ANIM_ID + 4 * (a1 & 7))
        }
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[3, a0, a1, a2, f12]);
            0
        }
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            let f12 = c.f[12];
            rec_words(c, &[4, f12]);
            c.bus.read32(FX_FRAME)
        }
        fake_sub s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[5, a0, f12]);
            c.bus.read32(FX_SUB)
        }
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[6, a0, a1, f12]);
            c.bus.read32(FX_ENTRY)
        }
        fake_lights s00 OVERRIDE_00122088 f_00122088__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[8, a0, f12]);
            0
        }
    }

    /// The machine, the game image (the `.lit4` words), the fakes and a random rider.
    fn setup_rider(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 4);
        elf_image(c);
        arm(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for off in (0..0xa00).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(RIDER + off, w);
        }
        c.g[A0][0] = sx(RIDER);
        r
    }

    /// A signed value in `[-1, 1]`.
    fn unit(r: &mut Rng) -> f64 {
        (r.next_u32() % 20001) as f64 / 10000.0 - 1.0
    }

    /// A unit quaternion as lane bits: the identity (mode 0), a quarter turn about an axis
    /// (mode 1) or a random one.
    fn quat(r: &mut Rng, mode: u32) -> [u32; 4] {
        let q = match mode {
            0 => [0.0, 0.0, 0.0, 1.0],
            1 => {
                let h = std::f64::consts::FRAC_1_SQRT_2;
                match r.next_u32() % 6 {
                    0 => [h, 0.0, 0.0, h],
                    1 => [0.0, h, 0.0, h],
                    2 => [0.0, 0.0, h, h],
                    3 => [-h, 0.0, 0.0, h],
                    4 => [0.0, -h, 0.0, h],
                    _ => [0.0, 0.0, -h, h],
                }
            }
            _ => loop {
                let q = [unit(r), unit(r), unit(r), unit(r)];
                let n = q.iter().map(|x| x * x).sum::<f64>().sqrt();
                if n > 0.2 {
                    break [q[0] / n, q[1] / n, q[2] / n, q[3] / n];
                }
            },
        };
        [
            (q[0] as f32).to_bits(),
            (q[1] as f32).to_bits(),
            (q[2] as f32).to_bits(),
            (q[3] as f32).to_bits(),
        ]
    }

    fn put_q(c: &mut Cpu, a: u32, q: [u32; 4]) {
        let v = (q[0] as u128) | (q[1] as u128) << 32 | (q[2] as u128) << 64 | (q[3] as u128) << 96;
        c.bus.write128(a, v);
    }

    fn new_speed(c: &mut Cpu) {
        a_rider_update_speed_anims(c);
    }

    /// `Rider_UpdateSpeedAnims`. By seed: the relative velocity's length zero, below, at and just
    /// above the "still" speed, in the forward/up bands, and large (the rate below 0.5, in
    /// range, clamped to 2; still and not still); in a third of the seeds identity bone and local
    /// rotations with the velocity along an axis (the up row both signs, the forward row both
    /// signs, the third row both signs), else quarter turns or random rotations (every row mix);
    /// the fakie flag both ways (second local rotation); the bone indices 0..7 (a nonzero index
    /// shifts the bone address); the three channels enabled or not independently; the sequences
    /// present or absent per layer (the second lookup and the rate store); the current
    /// animation of each layer equal to a candidate (no play) or not (play, so `f12` is -1.0 for
    /// the later channels); the frame counter's phase equal to the rider's index or not (the
    /// channel pass skipped), negative counters included; the sub-state 11 (still forced off,
    /// z lifted) or another; nonzero w lanes of the velocities. Not reachable: none (a callee
    /// unwinding is covered by the machine's unwind index).
    #[test]
    fn rider_update_speed_anims_boundary() {
        fakes::boundary_mapped(
            new_speed,
            1600,
            &|c, seed| {
                c.pc = 0x0012_0378;
                let mut r = setup_rider(c, seed, 0x5e07_003f_0000 ^ 0x120378);
                let aligned = r.next_u32() % 3 == 0;
                let mode = |r: &mut Rng| {
                    if aligned { 0 } else { 1 + r.next_u32() % 2 }
                };
                // The model and its bones.
                c.bus.write32(RIDER + R_MODEL, MODEL);
                c.bus.write32(MODEL + M_BONES, BONES);
                c.note_block(BONES, 32 * 8);
                for i in 0..8u32 {
                    let m = mode(&mut r);
                    let q = quat(&mut r, m);
                    put_q(c, BONES + 32 * i + BONE_ROT, q);
                }
                for ch in &CHANNELS {
                    let m = mode(&mut r);
                    let q = quat(&mut r, m);
                    put_q(c, RIDER + ch.local, q);
                    let m = mode(&mut r);
                    let q = quat(&mut r, m);
                    put_q(c, RIDER + ch.local_fakie, q);
                    let bone = if r.next_u32() % 3 == 0 {
                        r.next_u32() % 8
                    } else {
                        0
                    };
                    c.bus.write32(RIDER + bone_offset(&ch.bone), bone);
                    let enable = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    c.bus.write32(RIDER + ch.enable, enable);
                }
                let fakie = r.next_u32() % 2;
                let fakie = fakie * (1 + r.next_u32() % 3);
                c.bus.write32(RIDER + R_FAKIE, fakie);
                // The velocity: direction and length.
                let lens: [f64; 14] = [
                    0.0, 100.0, 138.888_85, 139.0, 200.0, 300.0, 410.0, 420.0, 500.0, 800.0, 900.0,
                    1000.0, 2000.0, 5000.0,
                ];
                let len = lens[(r.next_u32() % 14) as usize];
                let dir: [f64; 3] = if aligned {
                    let mut d = [0.0; 3];
                    d[(r.next_u32() % 3) as usize] = if r.next_u32() % 2 == 0 { 1.0 } else { -1.0 };
                    d
                } else {
                    loop {
                        let d = [unit(&mut r), unit(&mut r), unit(&mut r)];
                        let n = d.iter().map(|x| x * x).sum::<f64>().sqrt();
                        if n > 0.2 {
                            break [d[0] / n, d[1] / n, d[2] / n];
                        }
                    }
                };
                let ground = if r.next_u32() % 2 == 0 {
                    [0.0; 3]
                } else {
                    [
                        unit(&mut r) * 50.0,
                        unit(&mut r) * 50.0,
                        unit(&mut r) * 50.0,
                    ]
                };
                let w_lane = if r.next_u32() % 5 == 0 {
                    (unit(&mut r) * 3.0) as f32
                } else {
                    0.0
                };
                let vel = [
                    (dir[0] * len + ground[0]) as f32,
                    (dir[1] * len + ground[1]) as f32,
                    (dir[2] * len + ground[2]) as f32,
                    w_lane,
                ];
                let gnd = [ground[0] as f32, ground[1] as f32, ground[2] as f32, 0.0];
                put_q(c, RIDER + R_VELOCITY, vel.map(f32::to_bits));
                put_q(c, RIDER + R_GROUND_VELOCITY, gnd.map(f32::to_bits));
                // The fakes' answers.
                for layer in 0..8u32 {
                    let seq = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        SEQS + 0x100 * layer
                    };
                    c.bus.write32(FX_SEQ + 4 * layer, seq);
                    let anim_base = match layer {
                        3 => CHANNELS[0].base,
                        4 => CHANNELS[1].base,
                        _ => CHANNELS[2].base,
                    };
                    let cur = if r.next_u32() % 3 == 0 {
                        anim_base + r.next_u32() % 7
                    } else {
                        r.next_u32() % 3
                    };
                    c.bus.write32(FX_ANIM_ID + 4 * layer, cur);
                    let w = r.next_u32();
                    c.bus.write32(SEQS + 0x100 * layer + 0x90, w);
                }
                let counter = (r.next_u32() % 40) as i32 - 10;
                c.bus.write32(FX_FRAME, counter as u32);
                let index = if r.next_u32() % 4 != 0 {
                    counter.wrapping_rem(6) as u32
                } else {
                    r.next_u32() % 7
                };
                c.bus.write32(RIDER + R_AI_INDEX, index);
                let sub = if r.next_u32() % 3 == 0 {
                    11
                } else {
                    r.next_u32() % 12
                };
                c.bus.write32(FX_SUB, sub);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_leg(c: &mut Cpu) {
        a_rider_update_leg_ik_blend(c);
    }

    /// A blend value around the band edges `target`, `target +- 0.05`, on either side of them.
    fn blend_value(r: &mut Rng) -> u32 {
        let step = 0.05f32;
        let around = [0.0f32, 1.0, step, -step, 1.0 + step, 1.0 - step];
        let b = around[(r.next_u32() % 6) as usize];
        match r.next_u32() % 8 {
            0 => b.to_bits(),
            1 => (b + 0.01).to_bits(),
            2 => (b - 0.01).to_bits(),
            3 => (b + 0.0501).to_bits(),
            4 => (b - 0.0501).to_bits(),
            5 => r.edge_f32(),
            6 => r.f32(2.0),
            _ => r.f32(0.2),
        }
    }

    /// `Rider_UpdateLegIKBlend`. By seed: the layer-2 animation entry inside `0x14..=0x1a`
    /// (towards 0), just outside it (`0x13`, `0x1b`), small or random (towards 1); the blend
    /// around each band edge on both sides (drop by the step, rise by it, snap to the target),
    /// and edge floats. Not reachable: none.
    #[test]
    fn rider_update_leg_ik_blend_boundary() {
        fakes::boundary_mapped(
            new_leg,
            1200,
            &|c, seed| {
                c.pc = 0x0012_0d90;
                let mut r = setup_rider(c, seed, 0x5e07_003f_0000 ^ 0x120d90);
                let entry = match r.next_u32() % 6 {
                    0 | 1 => 0x14 + r.next_u32() % 7,
                    2 => 0x13,
                    3 => 0x1b,
                    4 => r.next_u32() % 4,
                    _ => r.next_u32(),
                };
                c.bus.write32(FX_ENTRY, entry);
                let blend = blend_value(&mut r);
                c.bus.write32(RIDER + R_LEG_BLEND, blend);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The leg-IK band words as the typed code documents them (the synthetic image holds hash
    /// words there): towards 0 the step 0.05 and the lower edge -0.05, towards 1 the upper edge
    /// 1.05, the step 0.05 and the lower edge 0.95.
    fn put_leg_ik_constants(c: &mut Cpu) {
        let gp = c.g[GP][0] as u32;
        crate::difftest::put_equal_floats(
            c,
            &[
                (gp - LIT_AIR_STEP, 0.05),
                (gp - LIT_AIR_LOWER, -0.05),
                (gp - LIT_GROUND_UPPER, 1.05),
                (gp - LIT_GROUND_STEP, 0.05),
                (gp - LIT_GROUND_LOWER, 0.95),
            ],
        );
    }

    /// Typed only: at 120 and 240 Hz a tick carries `60/rate` of the 0.05 step, so the same
    /// wall-clock time moves the blend the same distance, towards 0 (air animation) and towards
    /// 1; and a blend inside the band of one tick snaps to the target at every rate.
    #[test]
    fn rider_update_leg_ik_blend_follows_the_rate() {
        let run = |hz: u32, entry: u32, start: f32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            let _ = setup_rider(&mut c, 1, 0x5e07_003f_0000 ^ 0x120d91);
            put_leg_ik_constants(&mut c);
            tick::set_for_test(&mut c, hz);
            c.bus.write32(FX_ENTRY, entry);
            c.bus.write32(RIDER + R_LEG_BLEND, start.to_bits());
            for _ in 0..ticks {
                rider_update_leg_ik_blend(&mut c, RIDER).unwrap();
            }
            f32::from_bits(c.bus.read32(RIDER + R_LEG_BLEND))
        };
        // 1/20 s of ticks: 3 at 60 Hz, 6 at 120, 12 at 240.
        for (entry, start) in [(0x15u32, 0.5f32), (0, 0.5), (0x15, 0.4), (0, 0.6)] {
            let at_60 = run(60, entry, start, 3);
            for hz in [120u32, 240] {
                let at = run(hz, entry, start, hz / 20);
                assert!(
                    (at - at_60).abs() < 1e-5,
                    "{hz} Hz: {at} after 1/20 s, 60 Hz: {at_60} (entry {entry:#x}, from {start})"
                );
            }
        }
        // Inside one tick's band: exactly the target.
        for hz in [60u32, 120, 240] {
            assert_eq!(run(hz, 0x15, 0.01, 1), 0.0, "{hz} Hz air");
            assert_eq!(run(hz, 0, 0.995, 1), 1.0, "{hz} Hz ground");
        }
    }

    fn new_overlaps(c: &mut Cpu) {
        a_rider_refresh_overlaps(c);
    }

    /// The overlap list, its spatial hash and the hash's cells and records.
    const LIST: u32 = DATA + 0x35000;
    const NASH: u32 = DATA + 0x36000;
    const NODES: u32 = DATA + 0x36100;
    const RECORDS: u32 = DATA + 0x20000;
    const R_BOUNDS_MIN: u32 = 0x400;
    const R_BOUNDS_MAX: u32 = 0x410;
    const R_OVERLAP_LIST: u32 = 0x860;
    /// A patch record's box.
    const PATCH_MIN: u32 = 0x158;
    const PATCH_MAX: u32 = 0x164;

    /// A box that meets `min..max`, often only just, or misses it along one axis.
    fn put_patch_box(c: &mut Cpu, r: &mut Rng, at: u32, min: [f32; 3], max: [f32; 3]) {
        let mut lo: [f32; 3] = std::array::from_fn(|i| max[i] - pick(r, &[0.0, 1.0, 5000.0]));
        let mut hi: [f32; 3] = std::array::from_fn(|i| min[i] + pick(r, &[0.0, 1.0, 5000.0]));
        let axis = r.next_u32() as usize % 3;
        match r.next_u32() % 4 {
            0 => lo[axis] = max[axis] + 1.0,
            1 => hi[axis] = min[axis] - 1.0,
            _ => {}
        }
        for i in 0..3 {
            c.bus
                .write32(at + PATCH_MIN + 4 * i, lo[i as usize].to_bits());
            c.bus
                .write32(at + PATCH_MAX + 4 * i, hi[i as usize].to_bits());
        }
    }

    /// The real `OverlapList_GatherAll` the old body calls by address is the typed side's box
    /// core, a direct call: not compared (the list it fills is).
    fn without_gather(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == OVERLAP_LIST_GATHER_ALL {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    /// `Rider_RefreshOverlaps`: the rider's overlap list over a spatial hash of eight roots (a
    /// fifth empty), each a cell with up to three patches (boxes that meet the rider's bounds,
    /// just, or miss them along one axis) and up to three typed records; the bounds of the
    /// shared test boxes (`pick_box`: covering, inside, on a child's edge); the real gather on the
    /// old side, the box core on the typed one; the lights get `(rider)`. The rider and the list
    /// are typed in half the seeds. Not reachable: none.
    #[test]
    fn rider_refresh_overlaps_boundary() {
        fakes::boundary_mapped(
            new_overlaps,
            80,
            &|c, seed| {
                c.pc = 0x0012_0e50;
                let mut r = setup_rider(c, seed, 0x5e07_003f_0000 ^ 0x120e50);
                put_margins(c);
                let levels = 1 + (seed % 2) as i32;
                let (min, max) = pick_box(&mut r, seed, levels);
                for i in 0..3 {
                    c.bus
                        .write32(RIDER + R_BOUNDS_MIN + 4 * i, min[i as usize].to_bits());
                    c.bus
                        .write32(RIDER + R_BOUNDS_MAX + 4 * i, max[i as usize].to_bits());
                }
                c.bus.write32(RIDER + R_OVERLAP_LIST, LIST);
                fill(c, &mut r, LIST, OverlapList::SIZE / 4);
                c.bus.write32(LIST, NASH);
                fill(c, &mut r, NASH, 0x30);
                let mut records = 0;
                for k in 0..8 {
                    let node = if r.next_u32() % 5 == 0 {
                        0
                    } else {
                        let at = NODES + 0x40 * k;
                        fill(c, &mut r, at, 0x10);
                        for child in 0..8 {
                            c.bus.write32(at + 4 * child, 0);
                        }
                        for (list, patches) in [(PATCHES, true), (OTHERS, false)] {
                            let mut head = 0;
                            for _ in 0..pick(&mut r, &[0, 1, 2, 3]) {
                                let rec = RECORDS + 0x180 * records;
                                records += 1;
                                fill(c, &mut r, rec, 0x60);
                                c.bus.write32(rec, head);
                                if patches {
                                    put_patch_box(c, &mut r, rec, min, max);
                                }
                                head = rec;
                            }
                            c.bus.write32(at + list, head);
                        }
                        c.bus.write32(at + INSTANCES, 0);
                        at
                    };
                    put_root(c, NASH, k, levels, node);
                }
                if (seed / 2) % 2 == 1 {
                    hold_live::<Rider>(c, RIDER);
                    hold_live::<OverlapList>(c, LIST);
                }
            },
            without_gather,
            &[],
        );
    }
}
