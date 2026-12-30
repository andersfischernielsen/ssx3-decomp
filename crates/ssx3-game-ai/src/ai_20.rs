//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-20`): the wipeout sub-state's get-up animation start
//! (`RiderWipeoutSub_StartGetUp`) and the board-press sub-state's input handling, airborne
//! check, start state and held state (`RiderBoardPressSub_HandleInput`, `_HandleAirborne`,
//! `_UpdateStart`, `_UpdatePress`).
//!
//! The rider is the typed `Rider` (named fields through `read_rider`/`with_rider`); the
//! sub-states, its model, animation controller and metrix object stay in guest RAM where the
//! register-level code still reads them, through the named offsets below. Everything the
//! old bodies call (the animation controller, the rider helpers, the metrix, the press checks
//! and the other press states) is still register-level: `gcall` by address, so the call logs
//! match the old bodies' (the press sub-state's own functions too).
//!
//! The get-up start does its pose maths on the VU0 lane functions in the old operation order:
//! `vqmul` (the quaternion product), `vrot` (`v + 2 w (q x v) + 2 q x (q x v)`, built from
//! `vcross`) and the lane adds, subtracts and scales; the sampled pose and the result handed to
//! `AnimController_TransformRoots` live in lent guest memory (`scratch::lend`, 0x90 bytes: the
//! sampler writes `+0`, `RiderModel_SamplePartTransform` writes the pose at `+0x50` and reads
//! `+0`, the roots call reads the position/rotation pair at `+0x70`). The FPU parts
//! (stick scales, clamps, slew targets) go through `FpuF32`.
//!
//! The float arguments the old bodies leave in `f12`/`f13` for their callees are set where the
//! old bodies set them and are left alone otherwise. `Rider_AddBoost(rider, 1, f12)` takes `f12`
//! from `f0` after the metrix call before it (`mov.s $f12, $f0`): when the metrix function
//! leaves `f0` alone the old body's own `f0` (the absolute slew value, or the press value
//! `+0x268`) shows through, so the typed bodies put that value into `f0` first.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the stale argument registers the old bodies leave behind for callees that
//! do not read them (`a1`..`a3` of the rider checks, `a2` of the roots call), the scratch
//! copies of the VU0 results the old get-up bounces through its stack, the VU0 registers, the
//! FPU condition bit and the FPU leftovers (`f0`..`f6`, `f20`).
//!
//! Uncertain: that the metrix calls `RiderMetrix_SetPressSpin`, `_FinishBoardPress` and
//! `_StartBoardPress` really answer in `f0`; the typed bodies copy `f0` after them either way.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::local_pose_entry;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{read_board_press_control, with_board_press_control};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_GetMainState(rider)`, `Rider_SetSubState(rider, state)`.
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// The rider checks of the input handling: `Rider_TryEnterFinishLine(rider)`,
/// `Rider_CheckResetPath(rider, a, 0)`, `Rider_TryStartRailslide(rider)`,
/// `Rider_TryEnterPrewind(rider, a, b)`.
const RIDER_TRY_ENTER_FINISH_LINE: u32 = 0x0011_6378;
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
const RIDER_TRY_START_RAILSLIDE: u32 = 0x0010_6848;
const RIDER_TRY_ENTER_PREWIND: u32 = 0x0011_62c8;
const RIDER_SET_SLEW0: u32 = 0x0011_3e80;
/// The press sub-state's own functions, all `(self, input)`.
const PRESS_HANDLE_AIRBORNE: u32 = 0x0012_fff8;
const PRESS_CHECK_SWITCH: u32 = 0x0013_06b0;
const PRESS_CHECK_JUMP: u32 = 0x0013_07b8;
const PRESS_CHECK_SPIN: u32 = 0x0013_08d8;
const PRESS_UPDATE_BALANCE: u32 = 0x0013_0dd0;
const PRESS_CHECK_RELEASE: u32 = 0x0013_1200;

// --- Guest data. -------------------------------------------------------------------------------

/// The wipeout sub-state (`WipeoutControl`): the rider (`+0x80`, its virtual-base pointer, read
/// through `vbase`).
const WIPEOUT_RIDER: u32 = 0x80;
/// The board-press sub-state (`BoardPressControl`): its rider (`+0x14`, the virtual-base pointer
/// read through `vbase`: not a named field). The state (`+0x00`: 0 start, 1 press, 2 phase 2,
/// 3 end) is the typed field.
const PRESS_RIDER: u32 = 0x14;

/// The model: the node vectors (`+0x24`), the root rotations (`+0x28`) and the scale quadword
/// (`+0x140`).
const MODEL_NODES: u32 = 0x24;
const MODEL_ROOTS: u32 = 0x28;
#[cfg(test)]
const MODEL_SCALE: u32 = 0x140;
/// The word `gp + 0x1b18` handed to the pose sampler and the VU0 constant quadword (`0x4ff130`)
/// the get-up subtracts from and adds to its positions.
const GP_SAMPLE_WORD: u32 = 0x1b18;
const POSE_ORIGIN: u32 = 0x004f_f130;

/// The `.lit4` constants (`gp - off`): the input stick scales and slew rates.
const LIT_START_STICK: u32 = 0x76b4;
const LIT_START_RATE: u32 = 0x76b0;
const LIT_START_RATE2: u32 = 0x76ac;
const LIT_PRESS_RATE: u32 = 0x76a8;
const LIT_INPUT_SLEW5: u32 = 0x76dc;
const LIT_INPUT_SLEW0: u32 = 0x76d8;
const LIT_AIR_RATE_A: u32 = 0x76c8;
const LIT_AIR_LIMIT_A: u32 = 0x76c4;
const LIT_AIR_RATE_NEG: u32 = 0x76c0;
const LIT_AIR_RATE_POS: u32 = 0x76bc;
const LIT_AIR_LIMIT_B: u32 = 0x76b8;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_HALF: FpuF32 = FpuF32(0xbf00_0000);
const MINUS_ONE_BITS: u32 = 0xbf80_0000;
const SIGN: u32 = 0x8000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn ff(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A call that answers the full `v0` (the old bodies test some answers as 64-bit values).
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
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

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `a - b`, lane by lane (`vsub`).
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `a + b`, lane by lane (`vadd`).
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `a * s`, every lane times the scalar (`vmulx`).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `opmula` then `opmsub`: the cross product `a x b` in x, y, z.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a * b`: x, y, z as `a.xyz * b.w + b.xyz * a.w + a x b`, w as
/// `((a.w b.w - a.x b.x) - a.y b.y) - a.z b.z`.
fn vqmul(a: V4, b: V4) -> V4 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cr = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cr[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

/// The vector `v` rotated by the quaternion `q`: with `t = q x v` and `u = q x t`, the lanes
/// `((((v * 1 + t * q.w) + t * q.w) + u * 1) + u * 1)` (`mula`, two `madda`, `madda`, `madd`);
/// w is `x - x` = 0.
fn vrot(q: V4, v: V4) -> V4 {
    let t = vcross(q, v);
    let u = vcross(q, t);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = v[i] * VuF32::ONE;
        let acc = VuF32::madd(acc, t[i], q[3]);
        let acc = VuF32::madd(acc, t[i], q[3]);
        let acc = VuF32::madd(acc, u[i], VuF32::ONE);
        out[i] = VuF32::madd(acc, u[i], VuF32::ONE);
    }
    out
}

/// The conjugate `(-x, -y, -z, w)` as the old body builds it (`neg.s` flips the sign bit).
fn conjugate(q: V4) -> V4 {
    let neg = |v: VuF32| VuF32(v.0 ^ SIGN);
    [neg(q[0]), neg(q[1]), neg(q[2]), q[3]]
}

/// The press state (0 start, 1 press, 2 phase 2, 3 end).
fn press_state(c: &mut Cpu, this: u32) -> u32 {
    read_board_press_control(c, this, |p| p.state as u32)
}

fn set_press_state(c: &mut Cpu, this: u32, state: u32) {
    with_board_press_control(c, this, |p| p.state = state as i32);
}

/// The guest memory `StartGetUp` lends its callees: the sampled pose at 0 (0x50 bytes, as the old
/// frame gave it), the model part's position and rotation at `GET_UP_PART` (filled by the model)
/// and the inverse pose for the roots transform at `GET_UP_ROOTS` (read by it).
const GET_UP_PART: u32 = 0x50;
const GET_UP_ROOTS: u32 = 0x70;
const GET_UP_LEND: u32 = 0x90;

// --- RiderWipeoutSub_StartGetUp. ----------------------------------------------------------------

/// `void RiderWipeoutSub_StartGetUp(RiderWipeoutSub* self)` (0x12e010): start the get-up
/// animation after a wipeout (0x199, or 0x19a unless the rider's variant flag is 1): sample its
/// pose, re-anchor the rider's position and orientation to the model's root node with the
/// animation's offset, rebuild the world matrix, hand the inverse-anchored pose to the roots
/// transform and play the animation (`f12 = -1.0`).
pub fn rider_wipeout_sub_start_get_up(c: &mut Cpu, this: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, GET_UP_LEND, |c, buf| -> R<()> {
        c.f[12] = 0;
        let rider = vbase(c, this.wrapping_add(WIPEOUT_RIDER));
        let flag = read_rider(c, rider, |x| x.use_root_pose_override as u32);
        let id: u32 = if flag ^ 1 != 0 { 0x19a } else { 0x199 };
        let anim = read_rider(c, rider, |x| x.rider_anim);
        let gp = c.g[GP][0] as u32;
        let word = rd32(c, gp.wrapping_add(GP_SAMPLE_WORD));
        ssx3_game_animation::rideranimbase::call_anim_controller_sample_anim_pose(
            c, buf, anim, id, word, c.f[12],
        )?;
        let rider = vbase(c, this.wrapping_add(WIPEOUT_RIDER));
        let model = read_rider(c, rider, |x| x.anim_model);
        ssx3_game_animation::animmodel::call_sample_part_transform(
            c,
            buf.wrapping_add(GET_UP_PART),
            model,
            buf,
            0,
        )?;

        // The sampled pose (position quadword, rotation quadword) against the model's node.
        let rider = vbase(c, this.wrapping_add(WIPEOUT_RIDER));
        let model = read_rider(c, rider, |x| x.anim_model);
        let node = read_rider(c, rider, |x| x.bone_hips as u32);
        let (Some(nodes), Some(roots)) = (
            local_pose_entry(c, model, MODEL_NODES, node),
            local_pose_entry(c, model, MODEL_ROOTS, node),
        ) else {
            (c.hooks.fatal)(
                c,
                0x0012_e010,
                "RiderWipeoutSub_StartGetUp: local pose arrays missing or node past their block",
            );
            return Ok(());
        };
        let pos = rdq(c, buf.wrapping_add(GET_UP_PART));
        let q = [
            rd32(c, buf.wrapping_add(GET_UP_PART + 0x10)),
            rd32(c, buf.wrapping_add(GET_UP_PART + 0x14)),
            rd32(c, buf.wrapping_add(GET_UP_PART + 0x18)),
            rd32(c, buf.wrapping_add(GET_UP_PART + 0x1c)),
        ];
        // The node vector scaled by the model's scale quadword (FPU products).
        let model_scale = read_model(c, model, |m| m.scale);
        let mut p = [VuF32::ZERO; 4];
        for (i, lane) in p.iter_mut().enumerate() {
            let n = FpuF32(nodes[i]);
            let s = FpuF32::from_f32(model_scale[i]);
            *lane = VuF32((n * s).0);
        }
        let r = roots.map(VuF32);
        let conj = conjugate([VuF32(q[0]), VuF32(q[1]), VuF32(q[2]), VuF32(q[3])]);
        let k = rdq(c, POSE_ORIGIN);
        let minus_one = VuF32(MINUS_ONE_BITS);

        // The anchored rotation `u = r * conj(q)` and position `v = r (-(conj(q) (pos - k)) + k
        // - k) + p` (the origin is added and taken off again, as the old body does).
        let t1 = vadd(vscale(vrot(conj, vsub(pos, k)), minus_one), k);
        let u = vqmul(r, conj);
        let v = vadd(vrot(r, vsub(t1, k)), p);
        // The rider's pose moves by the anchored pose.
        let (rq, rp) = read_rider(c, rider, |x| (lanes(x.rotation), lanes(x.position)));
        let w = vqmul(rq, u);
        let z = vadd(vrot(rq, vsub(v, k)), rp);
        with_rider(c, rider, |x| {
            x.position = floats(z);
            x.rotation = floats(w);
        });
        crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

        // The inverse of the anchored pose for the roots transform.
        let n = conjugate(u);
        let pos2 = vadd(vscale(vrot(n, vsub(v, k)), minus_one), k);
        wrq(c, buf.wrapping_add(GET_UP_ROOTS), pos2);
        wrq(c, buf.wrapping_add(GET_UP_ROOTS + 0x10), n);
        let rider = vbase(c, this.wrapping_add(WIPEOUT_RIDER));
        let anim = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::rideranimbase::call_anim_controller_transform_roots(
            c,
            anim,
            buf.wrapping_add(GET_UP_ROOTS),
        )?;
        let rider = vbase(c, this.wrapping_add(WIPEOUT_RIDER));
        c.f[12] = MINUS_ONE_BITS;
        let anim = read_rider(c, rider, |x| x.rider_anim);
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, id, 0, c.f[12])?;
        Ok(())
    })
}

// --- RiderBoardPressSub_HandleInput. ------------------------------------------------------------

/// `void RiderBoardPressSub_HandleInput(RiderBoardPressSub* self, tBoardPressCmd* in)`
/// (0x12fc80): per-frame input handling of the board-press state. Stops at the first of the
/// finish-line, reset-path, rail-slide, airborne and prewind checks that takes over; otherwise
/// passes the boost buttons, sets the slew 3/4 targets to 0, drives slew 5 (with the press flag
/// set, from the command's pivot stick) or slew 0 (otherwise, from its press stick around the
/// current slew), updates the timed-event and idle-look animations and runs the state's update
/// (0 start, 1 press, 2 phase 2, 3 end).
pub fn rider_board_press_sub_handle_input(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    if gcall64(c, RIDER_TRY_ENTER_FINISH_LINE, &[rider])? != 0 {
        return Ok(());
    }
    let buttons = rd32(c, input);
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let reset = ((buttons as i32) >> 12) as u32 & 1;
    if gcall64(c, RIDER_CHECK_RESET_PATH, &[rider, reset, 0])? != 0 {
        return Ok(());
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    if gcall64(c, RIDER_TRY_START_RAILSLIDE, &[rider])? != 0 {
        return Ok(());
    }
    if c.lend_at(&[this], |c| gcall64(c, PRESS_HANDLE_AIRBORNE, &[this]))? != 0 {
        return Ok(());
    }
    let buttons = rd32(c, input);
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let a = ((buttons as i32) >> 15) as u32 & 1;
    let b = ((buttons as i32) >> 16) as u32 & 1;
    if gcall64(c, RIDER_TRY_ENTER_PREWIND, &[rider, a, b])? != 0 {
        return Ok(());
    }
    let buttons = rd32(c, input);
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let a = ((buttons as i32) >> 14) as u32 & 1;
    let b = ((buttons as i32) >> 13) as u32 & 1;
    crate::rider_13::call_rider_handle_boost_input(c, rider, a, b)?;
    c.f[12] = 0;
    c.f[13] = c.f[12];
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::rider_13::call_rider_set_slew3_and4_targets(c, rider, c.f[12], c.f[13])?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    if read_rider(c, rider, |x| x.railslide_mode as u32) != 0 {
        // Slew 5 follows the pivot stick (bits 24..29 of the command), clamped to +-0.5.
        let buttons = rd32(c, input);
        let scale = lit(c, LIT_INPUT_SLEW5);
        let stick = ((buttons << 2) as i32) >> 26;
        let f0 = FpuF32::from_i32(stick) * scale;
        c.f[12] = if MINUS_HALF.le(f0) {
            f0.min(HALF).0
        } else {
            MINUS_HALF.0
        };
        crate::rider_4::call_rider_set_slew5_target(c, rider, c.f[12])?;
    } else {
        // Slew 0 follows the press stick (bits 18..23) up to what is left of 0.5 around the
        // current slew value.
        let slew = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
        let room = if HALF.lt(slew) {
            slew - HALF
        } else {
            HALF - slew
        };
        let buttons = rd32(c, input);
        let low = -room;
        let scale = lit(c, LIT_INPUT_SLEW0);
        let stick = ((buttons << 8) as i32) >> 26;
        let f0 = FpuF32::from_i32(stick) * scale;
        c.f[12] = if low.le(f0) { f0.min(room).0 } else { low.0 };
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        gcall(c, RIDER_SET_SLEW0, [rider])?;
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::rider_4::call_rider_update_timed_event_anim(c, rider)?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::rider_5::call_rider_update_idle_look_anim(c, rider)?;
    let state = press_state(c, this) as i32;
    match state {
        0 => {
            c.lend_at(&[this], |c| {
                call_rider_board_press_sub_update_start(c, this, input)
            })?;
        }
        1 => {
            c.lend_at(&[this], |c| {
                call_rider_board_press_sub_update_press(c, this, input)
            })?;
        }
        2 => {
            c.lend_at(&[this], |c| {
                crate::ai_3::call_rider_board_press_sub_update_phase2(c, this)
            })?;
        }
        3 => {
            c.lend_at(&[this], |c| {
                crate::ai_17::call_rider_board_press_sub_update_end(c, this, input)
            })?;
        }
        _ => {}
    }
    Ok(())
}

// --- RiderBoardPressSub_HandleAirborne. ---------------------------------------------------------

/// `int RiderBoardPressSub_HandleAirborne(RiderBoardPressSub* self)` (0x12fff8): while the
/// rider's main state is 1 (otherwise 0), clear the press-start flag (running the stance hook),
/// look at the layer-2 animation. In sub-state 2 an animation 0x25/0x26 or 0x1d/0x1e sets the
/// slew 1/2 targets from the step scale and, when slew 0 is large enough, finishes the spin:
/// set it on the metrix, add a boost, finish the board press, add a boost, play animation
/// 0x11f and set sub-state 5. In the other states those animations move to state 2; otherwise
/// the landing animation (0x1b, or 0x23 unless the press mode is 1) plays and the sub-state
/// becomes 5. Answers 1 once it has passed the main-state check.
pub fn rider_board_press_sub_handle_airborne(c: &mut Cpu, this: u32) -> R<u32> {
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let main = gcall64(c, RIDER_GET_MAIN_STATE, &[rider])?;
    if main != 1 {
        return Ok(0);
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    if read_rider(c, rider, |x| x.railslide_mode as u32) != 0 {
        with_rider(c, rider, |x| x.railslide_mode = 0);
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        crate::rider_5::call_rider_empty_stance_hook(c, rider)?;
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let id = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, anim, 2)?;
    let state = press_state(c, this);
    if state != 2 {
        // Not in state 2: a spin or trick animation moves to state 2, any other lands.
        if id.wrapping_sub(0x25) < 2 || id == 0x1d || id == 0x1e {
            set_press_state(c, this, 2);
            return Ok(1);
        }
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let mode = read_rider(c, rider, |x| x.press_mode as u32);
        let anim = read_rider(c, rider, |x| x.rider_anim);
        c.f[12] = MINUS_ONE_BITS;
        let land = if mode != 1 { 0x23 } else { 0x1b };
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, land, 0, c.f[12])?;
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        crate::rider_main_state::call_rider_set_sub_state(c, rider, 5)?;
        return Ok(1);
    }
    // State 2: the spin animations set the slew targets; `spun` says slew 0 passed its limit.
    let spun = if id.wrapping_sub(0x25) < 2 {
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let rate = lit(c, LIT_AIR_RATE_A);
        let scale = ff(read_rider(c, rider, |x| x.time_scale));
        with_rider(c, rider, |x| {
            x.slewed[12].target = 0.0;
            x.slewed[12].rate = (scale * rate).to_f32();
        });
        let limit = lit(c, LIT_AIR_LIMIT_A);
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let slew = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
        c.f[0] = slew.0;
        slew.le(limit)
    } else if id.wrapping_sub(0x1d) < 2 {
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let slew = ff(read_rider(c, rider, |x| x.slewed[12].cur));
        let scale = ff(read_rider(c, rider, |x| x.time_scale));
        let (rate, dir) = if slew.lt(FpuF32::ZERO) {
            (lit(c, LIT_AIR_RATE_NEG), FpuF32(MINUS_ONE_BITS))
        } else {
            (lit(c, LIT_AIR_RATE_POS), FpuF32::ONE)
        };
        with_rider(c, rider, |x| {
            x.slewed[12].target = dir.to_f32();
            x.slewed[12].rate = (scale * rate).to_f32();
        });
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let limit = lit(c, LIT_AIR_LIMIT_B);
        let slew = ff(read_rider(c, rider, |x| x.slewed[12].cur)).abs();
        c.f[0] = slew.0;
        limit.le(slew)
    } else {
        false
    };
    if !spun {
        return Ok(1);
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let mode = read_rider(c, rider, |x| x.press_mode as u32);
    let metrix = read_rider(c, rider, |x| x.metrix);
    crate::ridermetrix_3::call_set_press_spin(c, metrix, mode)?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let metrix = read_rider(c, rider, |x| x.metrix);
    crate::ridermetrix_3::call_finish_board_press(c, metrix)?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let anim = read_rider(c, rider, |x| x.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(
        c,
        anim,
        0x11f,
        0,
        MINUS_ONE_BITS,
    )?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::rider_main_state::call_rider_set_sub_state(c, rider, 5)?;
    Ok(1)
}

// --- RiderBoardPressSub_UpdateStart. ------------------------------------------------------------

/// `void RiderBoardPressSub_UpdateStart(RiderBoardPressSub* self, tBoardPressCmd* in)`
/// (0x130228): the board press' "start" state. With the press stick (bits 0..5 of the
/// command's second word, times the scale) at rest and the pivot stick (bits 6..11) under 0.5
/// it sets the press rate to 0 and the target to twice the step scale times a rate, goes to
/// state 3 and plays the release animation (0x21 in press mode 2, else 0x19). Otherwise it
/// sets the second slew pair and the press target/rate (1.0), and once the press value has
/// reached 1.0 it starts the press on the metrix, adds a boost (`f12` from `f0`), goes to state
/// 1 and plays the press animation (0x24 with slew 0 and 2 at 1.0 in press mode 2, else 0x1c
/// with the slews cleared).
pub fn rider_board_press_sub_update_start(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    let scale = lit(c, LIT_START_STICK);
    let sticks = rd32(c, input.wrapping_add(4));
    let press = ((sticks << 26) as i32) >> 26;
    let pivot = ((sticks << 20) as i32) >> 26;
    let press = FpuF32::from_i32(press) * scale;
    let pivot = FpuF32::from_i32(pivot) * scale;
    if press.eq_s(FpuF32::ZERO) && pivot.abs().lt(HALF) {
        // At rest: release.
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let rate = lit(c, LIT_START_RATE);
        let step = ff(read_rider(c, rider, |x| x.time_scale));
        with_rider(c, rider, |x| {
            x.slewed[10].target = 0.0;
            x.slewed[10].rate = ((step + step) * rate).to_f32();
        });
        set_press_state(c, this, 3);
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        let mode = read_rider(c, rider, |x| x.press_mode as u32);
        let anim = read_rider(c, rider, |x| x.rider_anim);
        let id = if mode != 2 { 0x19 } else { 0x21 };
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(
            c,
            anim,
            id,
            0,
            MINUS_ONE_BITS,
        )?;
        return Ok(());
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let rate = lit(c, LIT_START_RATE2);
    let step = ff(read_rider(c, rider, |x| x.time_scale));
    with_rider(c, rider, |x| {
        x.slewed[11].target = HALF.to_f32();
        x.slewed[11].rate = (step * rate).to_f32();
    });
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let step = ff(read_rider(c, rider, |x| x.time_scale));
    with_rider(c, rider, |x| {
        x.slewed[10].target = 1.0;
        x.slewed[10].rate = ((step + step) * rate).to_f32();
    });
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let value = ff(read_rider(c, rider, |x| x.slewed[10].cur));
    if !value.eq_s(FpuF32::ONE) {
        return Ok(());
    }
    // The press value reached 1.0: start the press.
    let mode = read_rider(c, rider, |x| x.press_mode as u32);
    let metrix = read_rider(c, rider, |x| x.metrix);
    c.f[0] = value.0;
    crate::ridermetrix_3::call_start_board_press(c, metrix, mode)?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    crate::computer_3::call_rider_add_boost(c, rider, 1, c.f[0])?;
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    set_press_state(c, this, 1);
    let mode = read_rider(c, rider, |x| x.press_mode as u32);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    c.f[12] = MINUS_ONE_BITS;
    if mode != 2 {
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, 0x1c, 0, c.f[12])?;
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        with_rider(c, rider, |x| {
            x.slewed[12].rate = 0.0;
            x.slewed[12].target = 0.0;
            x.slewed[12].cur = 0.0;
        });
    } else {
        ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, 0x24, 0, c.f[12])?;
        let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
        with_rider(c, rider, |x| {
            x.slewed[12].cur = 1.0;
            x.slewed[12].rate = 0.0;
            x.slewed[12].target = 1.0;
        });
    }
    Ok(())
}

// --- RiderBoardPressSub_UpdatePress. ------------------------------------------------------------

/// `void RiderBoardPressSub_UpdatePress(RiderBoardPressSub* self, tBoardPressCmd* in)`
/// (0x1303e0): the board press' held state. Runs the switch, jump, spin and balance checks in
/// turn and stops at the first that answers nonzero; otherwise, when the release check fires,
/// it clears the press rate, sets the press target (twice the step scale times a rate), plays
/// the release animation (0x21 in press mode 2, else 0x19) and enters state 3.
pub fn rider_board_press_sub_update_press(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    for check in [
        PRESS_CHECK_SWITCH,
        PRESS_CHECK_JUMP,
        PRESS_CHECK_SPIN,
        PRESS_UPDATE_BALANCE,
    ] {
        if c.lend_at(&[this], |c| gcall64(c, check, &[this, input]))? != 0 {
            return Ok(());
        }
    }
    if c.lend_at(&[this], |c| gcall64(c, PRESS_CHECK_RELEASE, &[this, input]))? == 0 {
        return Ok(());
    }
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let rate = lit(c, LIT_PRESS_RATE);
    let step = ff(read_rider(c, rider, |x| x.time_scale));
    with_rider(c, rider, |x| {
        x.slewed[10].target = 0.0;
        x.slewed[10].rate = ((step + step) * rate).to_f32();
    });
    let rider = vbase(c, this.wrapping_add(PRESS_RIDER));
    let mode = read_rider(c, rider, |x| x.press_mode as u32);
    let anim = read_rider(c, rider, |x| x.rider_anim);
    let id = if mode == 2 { 0x21 } else { 0x19 };
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, id, 0, MINUS_ONE_BITS)?;
    set_press_state(c, this, 3);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_wipeout_sub_start_get_up(c: &mut Cpu) {
    adapt(c, e_rider_wipeout_sub_start_get_up)
}

fn e_rider_wipeout_sub_start_get_up(c: &mut Cpu, a: &Args) -> Done {
    rider_wipeout_sub_start_get_up(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_handle_input(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_handle_input)
}

fn e_rider_board_press_sub_handle_input(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_handle_input(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_update_start(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_update_start)
}

fn e_rider_board_press_sub_update_start(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_update_start(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_update_press(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_update_press)
}

fn e_rider_board_press_sub_update_press(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_update_press(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// `HandleAirborne` answers 1 or 0 in `v0`.
fn a_rider_board_press_sub_handle_airborne(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_handle_airborne)
}

fn e_rider_board_press_sub_handle_airborne(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(rider_board_press_sub_handle_airborne(c, this)?))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderWipeoutSub_StartGetUp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_wipeout_sub_start_get_up(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012e010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_wipeout_sub_start_get_up)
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
        let r = rider_wipeout_sub_start_get_up(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBoardPressSub_UpdateStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_update_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00130228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_update_start)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_board_press_sub_update_start(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBoardPressSub_UpdatePress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_board_press_sub_update_press(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001303e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_board_press_sub_update_press)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_board_press_sub_update_press(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_e010,
        a_rider_wipeout_sub_start_get_up,
        "RiderWipeoutSub_StartGetUp",
    ),
    (
        0x0012_fc80,
        a_rider_board_press_sub_handle_input,
        "RiderBoardPressSub_HandleInput",
    ),
    (
        0x0012_fff8,
        a_rider_board_press_sub_handle_airborne,
        "RiderBoardPressSub_HandleAirborne",
    ),
    (
        0x0013_0228,
        a_rider_board_press_sub_update_start,
        "RiderBoardPressSub_UpdateStart",
    ),
    (
        0x0013_03e0,
        a_rider_board_press_sub_update_press,
        "RiderBoardPressSub_UpdatePress",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    /// The press state's raw offset (the fixtures write raw).
    const PRESS_STATE: u32 = 0x00;

    /// Raw offsets of the rider fields the fixtures write.
    const RIDER_POS: u32 = 0x110;
    const RIDER_ROT: u32 = 0x120;
    const RIDER_GETUP_FLAG: u32 = 0x150;
    const RIDER_PRESS_VALUE: u32 = 0x268;
    const RIDER_SLEW0: u32 = 0x280;
    const RIDER_SLEW1: u32 = 0x284;
    const RIDER_SLEW2: u32 = 0x288;
    const RIDER_STEP_SCALE: u32 = 0x300;
    const RIDER_PRESS_FLAG: u32 = 0x328;
    const RIDER_PRESS_MODE: u32 = 0x330;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_METRIX: u32 = 0x790;
    const RIDER_NODE: u32 = 0x89c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x61b0;
    const MAGIC: u32 = 0x5e07_001b;
    /// The call counter, the scripts of random words the scripted callees answer from (integer
    /// and float), where the wrappers store `v0`, and the record of the roots call's pose.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FSCRIPT: u32 = DATA + 0x10fa0;
    const RESULT: u32 = DATA + 0x10ff0;
    const RECORD: u32 = DATA + 0x11000;
    /// Fixture data.
    const SELF: u32 = DATA + 0x20000;
    const INPUT: u32 = DATA + 0x20400;
    const RIDER: u32 = DATA + 0x21000;
    const MODEL: u32 = DATA + 0x22000;
    const NODES: u32 = DATA + 0x22400;
    const ROOTS: u32 = DATA + 0x22800;
    const ANIM: u32 = DATA + 0x22c00;
    const METRIX: u32 = DATA + 0x22e00;
    /// The stack frame of the get-up (the old body's, 0x1a0 bytes below `sp`).
    const FRAME: u32 = crate::difftest::SP - 0x1a0;
    /// The guest memory the typed get-up lends (`lend(c, GET_UP_LEND, ..)`).
    const LENT: u32 = (crate::difftest::SP - GET_UP_LEND) & !0xf;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    /// A vector of four floats, mostly moderate, sometimes edge cases.
    fn vector(c: &mut Cpu, r: &mut Rng, a: u32) {
        for i in 0..4 {
            let v = if r.next_u32() % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(3.0)
            };
            put32(c, a + 4 * i, v);
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The next word of the script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// The float of the script slot the last `scripted` call used.
    fn fscripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER).wrapping_sub(1);
        c.bus.read32(FSCRIPT + 4 * (n % 16))
    }

    /// A metrix call: answers a word, and with its low bit set a float in `f0`.
    fn metrix_call(c: &mut Cpu) -> u32 {
        let w = scripted(c);
        if w & 1 != 0 {
            c.f[0] = fscripted(c);
        }
        w
    }

    /// The roots call reads the pose pair through `a1`: record it.
    fn record_pose(c: &mut Cpu) {
        let a1 = c.g[A1][0] as u32;
        let q = c.bus.read128(a1);
        c.bus.write128(RECORD, q);
        let q = c.bus.read128(a1 + 0x10);
        c.bus.write128(RECORD + 0x10, q);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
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

    gated_fakes! {
        fake_sample_pose s10 OVERRIDE_00312660 f_00312660__generated scripted;
        fake_sample_part s10 OVERRIDE_0030ECD8 f_0030ecd8__generated scripted;
        fake_world_matrix s00 OVERRIDE_0011E098 f_0011e098__generated scripted;
        fake_transform_roots s10 OVERRIDE_00311BF0 f_00311bf0__generated |c| {
            record_pose(c);
            scripted(c)
        };
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_layer_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            let w = scripted(c);
            [0x25, 0x26, 0x1d, 0x1e, 0x1f, 0, 0x24, 0x27][(w >> 4) as usize % 8]
        };
        fake_get_main s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            [1, 1, 1, 0, 2, 1, 1, 3][(scripted(c) >> 4) as usize % 8]
        };
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_stance_hook s00 OVERRIDE_00116930 f_00116930__generated scripted;
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated scripted;
        fake_start_press s00 OVERRIDE_001199F8 f_001199f8__generated metrix_call;
        fake_set_spin s00 OVERRIDE_00119AD8 f_00119ad8__generated metrix_call;
        fake_finish_press s00 OVERRIDE_00119A38 f_00119a38__generated metrix_call;
        fake_enter_finish s00 OVERRIDE_00116378 f_00116378__generated |c| {
            (scripted(c) % 6 == 0) as u32
        };
        fake_reset_path s00 OVERRIDE_00116120 f_00116120__generated |c| {
            (scripted(c) % 6 == 0) as u32
        };
        fake_railslide s00 OVERRIDE_00106848 f_00106848__generated |c| {
            (scripted(c) % 6 == 0) as u32
        };
        fake_airborne s00 OVERRIDE_0012FFF8 f_0012fff8__generated |c| {
            (scripted(c) % 6 == 0) as u32
        };
        fake_prewind s00 OVERRIDE_001162C8 f_001162c8__generated |c| {
            (scripted(c) % 6 == 0) as u32
        };
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_slew34 s00 OVERRIDE_00113F88 f_00113f88__generated scripted;
        fake_slew5 s00 OVERRIDE_00113F38 f_00113f38__generated scripted;
        fake_slew0 s00 OVERRIDE_00113E80 f_00113e80__generated scripted;
        fake_timed_event s00 OVERRIDE_00115B58 f_00115b58__generated scripted;
        fake_idle_look s00 OVERRIDE_00115D48 f_00115d48__generated scripted;
        fake_update_start s00 OVERRIDE_00130228 f_00130228__generated scripted;
        fake_update_press s00 OVERRIDE_001303E0 f_001303e0__generated scripted;
        fake_update_phase2 s00 OVERRIDE_001304D0 f_001304d0__generated scripted;
        fake_update_end s00 OVERRIDE_001304E0 f_001304e0__generated scripted;
        fake_check_switch s00 OVERRIDE_001306B0 f_001306b0__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_check_jump s00 OVERRIDE_001307B8 f_001307b8__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_check_spin s00 OVERRIDE_001308D8 f_001308d8__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_balance s00 OVERRIDE_00130DD0 f_00130dd0__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_check_release s00 OVERRIDE_00131200 f_00131200__generated |c| {
            (scripted(c) % 3 != 0) as u32
        };
    }

    /// A scrambled machine at `entry`, the fakes armed with scripts of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_001b ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                    let f = fpick(
                        &mut r,
                        &[0.0, -0.0, 0.25, 0.5, 0.9, 1.0, 1.5, -0.5, 2.0, 3.0],
                    );
                    put32(c, FSCRIPT + 4 * i, f);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn typed_airborne(c: &mut Cpu) {
        a_rider_board_press_sub_handle_airborne(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// The `.lit4` constants the bodies load through `gp`.
    fn constants(c: &mut Cpu, r: &mut Rng) {
        let rates = [0.03125f32, 0.0625, 1.0, 0.5, 2.0, 0.0, 4.0, 0.2, -1.0];
        for off in [
            LIT_START_STICK,
            LIT_START_RATE,
            LIT_START_RATE2,
            LIT_PRESS_RATE,
            LIT_INPUT_SLEW5,
            LIT_INPUT_SLEW0,
            LIT_AIR_RATE_A,
            LIT_AIR_LIMIT_A,
            LIT_AIR_RATE_NEG,
            LIT_AIR_RATE_POS,
            LIT_AIR_LIMIT_B,
        ] {
            let v = fpick(r, &rates);
            put32(c, GAME_GP.wrapping_sub(off), v);
        }
    }

    /// The press sub-state, its rider and the objects around it.
    fn press_fixture(c: &mut Cpu, r: &mut Rng, state: u32) {
        fill(c, r, SELF, 0x10);
        put32(c, SELF + PRESS_STATE, state);
        put32(c, SELF + PRESS_RIDER, RIDER);
        fill(c, r, RIDER, 0x2d2);
        put32(c, RIDER + RIDER_ANIM, ANIM);
        put32(c, RIDER + RIDER_METRIX, METRIX);
        let v = pick(r, &[0, 1, 2, 0xffff_ffff, 2, 1]);
        put32(c, RIDER + RIDER_PRESS_MODE, v);
        let v = pick(r, &[0, 1, 0, 0xffff_ffff]);
        put32(c, RIDER + RIDER_PRESS_FLAG, v);
        for off in [RIDER_SLEW0, RIDER_SLEW1, RIDER_SLEW2, RIDER_STEP_SCALE] {
            let v = fpick(
                r,
                &[0.0, 0.2, -0.2, 0.4, 0.6, -0.6, 1.0, -1.0, 2.0, 0.5, 0.45],
            );
            put32(c, RIDER + off, v);
        }
        let v = fpick(r, &[1.0, 1.0, 0.0, 2.0]);
        put32(c, RIDER + RIDER_PRESS_VALUE, v);
        constants(c, r);
    }

    // --- RiderWipeoutSub_StartGetUp. ------------------------------------------------------------

    // Branches: the variant flag 1 (animation 0x199) and not (0x19a); random sampled poses (the
    // sampler's output is read from the stack), model scale, nodes, root rotations, rider pose
    // and origin quadword (all with edge-case lanes); the pose pair handed to the roots call is
    // recorded into RAM.
    #[test]
    fn rider_wipeout_sub_start_get_up_boundary() {
        run(
            a_rider_wipeout_sub_start_get_up,
            0x0012_e010,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, SELF, 0x40);
                put32(c, SELF + WIPEOUT_RIDER, RIDER);
                fill(c, r, RIDER, 0x2d2);
                let flag = pick(r, &[1, 0, 2, 1]);
                put32(c, RIDER + RIDER_GETUP_FLAG, flag);
                put32(c, RIDER + RIDER_MODEL, MODEL);
                put32(c, RIDER + RIDER_ANIM, ANIM);
                put32(c, RIDER + RIDER_NODE, seed % 4);
                vector(c, r, RIDER + RIDER_POS);
                vector(c, r, RIDER + RIDER_ROT);
                fill(c, r, MODEL, 0x80);
                put32(c, MODEL + MODEL_NODES, NODES);
                c.note_block(NODES, 16 * 4);
                put32(c, MODEL + MODEL_ROOTS, ROOTS);
                c.note_block(ROOTS, 16 * 4);
                for i in 0..4 {
                    let v = fpick(r, &[1.0, 0.5, 2.0, -1.0, 0.0]);
                    put32(c, MODEL + MODEL_SCALE + 4 * i, v);
                    vector(c, r, NODES + 0x10 * i);
                    vector(c, r, ROOTS + 0x10 * i);
                }
                vector(c, r, POSE_ORIGIN);
                // The sampled pose the model call leaves on the stack: in the old frame and the
                // same words in the typed side's lent buffer.
                vector(c, r, FRAME + 0x50);
                vector(c, r, FRAME + 0x60);
                for k in 0..8 {
                    let v = c.bus.read32(FRAME + 0x50 + 4 * k);
                    put32(c, LENT + GET_UP_PART + 4 * k, v);
                }
                let w = r.next_u32();
                put32(c, GAME_GP + GP_SAMPLE_WORD, w);
                args(c, &[SELF]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + WIPEOUT_RIDER);
            },
        );
    }

    // --- RiderBoardPressSub_HandleInput. --------------------------------------------------------

    // Branches: each of the five checks answering nonzero in turn (they answer 1 for a sixth of
    // the calls), the press flag set (slew 5 from the pivot stick, with sticks below, inside and
    // above the clamp) and clear (slew 0 around the current slew value, with the stick below,
    // inside and above its range), the four states and others (negative, 4).
    #[test]
    fn rider_board_press_sub_handle_input_boundary() {
        run(
            a_rider_board_press_sub_handle_input,
            0x0012_fc80,
            SEEDS * 2,
            &|c, r, _seed| {
                let state = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff, 1, 0]);
                press_fixture(c, r, state);
                put32(c, INPUT, r.next_u32());
                put32(c, INPUT + 4, r.next_u32());
                args(c, &[SELF, INPUT]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + PRESS_RIDER);
            },
        );
    }

    // --- RiderBoardPressSub_HandleAirborne. -----------------------------------------------------

    // Branches: the main state not 1 (answers 0), the press flag set (hook runs) and clear, the
    // sub-state 2 (spin animations 0x25/0x26 and 0x1d/0x1e with slew 0 of either sign, above and
    // below the limits: the spin finish with and without `f0` from the metrix calls; other
    // animations) and not 2 (the spin animations move to state 2; the landing animation with
    // press mode 1 and others).
    #[test]
    fn rider_board_press_sub_handle_airborne_boundary() {
        run(typed_airborne, 0x0012_fff8, SEEDS * 3, &|c, r, _seed| {
            let state = pick(r, &[0, 1, 2, 2, 2, 3]);
            press_fixture(c, r, state);
            args(c, &[SELF]);
            // Half the seeds: the part's virtual-base pointer is a live typed word.
            maybe_stale::<VbPtr>(c, r, SELF + PRESS_RIDER);
        });
    }

    // --- RiderBoardPressSub_UpdateStart. --------------------------------------------------------

    // Branches: press stick at rest with the pivot stick inside and outside 0.5 (release, with
    // press mode 2 and others), a moving press stick, the press value 1.0 and not (the press
    // start, in press mode 2 and others; `f0` from the metrix call or left alone).
    #[test]
    fn rider_board_press_sub_update_start_boundary() {
        run(
            a_rider_board_press_sub_update_start,
            0x0013_0228,
            SEEDS * 2,
            &|c, r, _seed| {
                press_fixture(c, r, 0);
                let a = pick(r, &[0, 0, 0, 1, 31, 0x3f]);
                let b = pick(r, &[0, 5, 14, 15, 16, 20, 0x2c, 31]);
                let w = (r.next_u32() & !0xfff) | b << 6 | a;
                put32(c, INPUT, r.next_u32());
                put32(c, INPUT + 4, w);
                args(c, &[SELF, INPUT]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + PRESS_RIDER);
            },
        );
    }

    // --- RiderBoardPressSub_UpdatePress. --------------------------------------------------------

    // Branches: each of the four checks answering nonzero in turn, none with the release check
    // answering zero, none with release (press mode 2 and others).
    #[test]
    fn rider_board_press_sub_update_press_boundary() {
        run(
            a_rider_board_press_sub_update_press,
            0x0013_03e0,
            SEEDS * 2,
            &|c, r, _seed| {
                press_fixture(c, r, 1);
                args(c, &[SELF, INPUT]);
                // Half the seeds: the part's virtual-base pointer is a live typed word.
                maybe_stale::<VbPtr>(c, r, SELF + PRESS_RIDER);
            },
        );
    }
}
