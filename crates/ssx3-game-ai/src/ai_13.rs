//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-13`): the wipeout sub-state's update (`RiderWipeoutSub_UpdatePhase1`), the
//! natural-air sub-state's input (`RiderNaturalAirSub_HandleInput`) and the gate sub-state's
//! enter, input dispatch and charge update (`RiderGateSub_Enter`, `_HandleInput`,
//! `_UpdateCharge`).
//!
//! The sub-states are the typed handler parts (`WipeoutControl`, `GateControl`,
//! `NaturalAirControl`, and the owner's `WipeoutMotion`: `read_*` / `with_*`); a part handed to a
//! register-level callee is lent (`lend_whole`). The animation controller and the sequences stay in
//! guest RAM where the register-level code still reads them, through the named offsets below;
//! the rider's named fields go through the typed `Rider` (`read_rider` / `with_rider`). Everything the old
//! bodies call (the animation controller, the rider helpers, the audio system, the gate and
//! wipeout sub-state's other methods, the maths library) is still register-level:
//! `gcall`/`gvcall` by address, so the call logs match the old bodies' (the gate sub-state's
//! `UpdateCharge` is called by address from `HandleInput`, as the old body does).
//!
//! Floats go through `FpuF32` in the old operation order (the old bodies use the FPU; only the
//! wipeout get-up's dot products, length and projection are VU0 macro code: `vdot`, `vlength`,
//! `vscale` as in `ai_10`). `f12` is set where the old bodies set it (the impact length for the
//! rider's vtable slot 0x88, `speed * progress` for `AnimSequence_SetTrackTime`, `y / x` for the
//! arctangent, `-1.0` for `PlayAnim`, half the gate angle for `Math_SinCos`) and left alone
//! otherwise, so the callees see the same `f12` as from the old bodies.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the scratch copies of the VU0 results the old bodies bounce through their
//! stack, the stale argument registers the old bodies leave behind for callees that do not read
//! them, the FPU condition bit and the FPU leftovers. The gate enter's sine/cosine buffer is a
//! real scratch frame (`framed`), because `Math_SinCos` writes through its two pointers.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    WIPEOUT_MOTION, read_gate_control, read_natural_air_control, read_wipeout_control,
    read_wipeout_motion, with_gate_control, with_natural_air_control, with_wipeout_control,
};
use ssx3_game_base::race::{read_rider, with_rider};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `AnimController_Reset(ctrl)`, `AnimController_PlayAnim(ctrl, anim, flags)` (blend in `f12`),
/// `GetLayerAnimId(ctrl, layer)`, `GetLayerAnimEntry(ctrl, layer)` (a 64-bit answer),
/// `GetLayerProgress` (answers `f0`), `IsLayerAnimFinished`, `GetLayerSequence` and
/// `AnimSequence_SetTrackTime(seq, track)` (time in `f12`).
const ANIM_RESET: u32 = 0x0031_1a50;
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
const ANIM_LAYER_ID: u32 = 0x0031_2aa0;
const ANIM_LAYER_ENTRY: u32 = 0x0031_1ae8;
const ANIM_LAYER_PROGRESS: u32 = 0x0031_2ab0;
const ANIM_LAYER_FINISHED: u32 = 0x0031_2ae8;
const ANIM_LAYER_SEQUENCE: u32 = 0x0031_1b20;
const ANIM_SEQ_SET_TRACK_TIME: u32 = 0x0031_3cf0;
/// `Math_SinCos(&sin, &cos, angle)` (angle in `f12`) and `Math_Atan(x)` (`f12`, answers `f0`).
const MATH_SIN_COS: u32 = 0x0031_be50;
const MATH_ATAN: u32 = 0x0031_c228;
/// `Rider_HandleBoostInput(rider, a, b)`, `Rider_CheckResetPath(rider, pressed, mode)`,
/// `Rider_TryStartRailslide(rider)`, `Rider_TryStartHandplant(rider, flag)`,
/// `Rider_UpdateTweakLayerAnim(rider, a, b)`, `Rider_SetSubState(rider, state)`,
/// `Rider_GetGateChargeAngle(rider)` (answers `f0`) and `Rider_AddWipeoutRecoveryBoost(rider, f)`.
const RIDER_HANDLE_BOOST_INPUT: u32 = 0x0011_4130;
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
const RIDER_TRY_START_RAILSLIDE: u32 = 0x0010_6848;
const RIDER_TRY_START_HANDPLANT: u32 = 0x0010_7578;
const RIDER_UPDATE_TWEAK_LAYER_ANIM: u32 = 0x0011_63b0;
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
const RIDER_GATE_CHARGE_ANGLE: u32 = 0x0011_5ab0;
const RIDER_ADD_WIPEOUT_RECOVERY_BOOST: u32 = 0x0010_f280;
/// The gate sub-state's methods: `IsStartTimeReached(sub)`, `CanStart(sub)` and the four
/// per-mode updates `UpdateCharge`, `UpdateLaunch`, `UpdateWaitPush`, `UpdatePush(sub, pad)`.
const GATE_IS_START_TIME_REACHED: u32 = 0x0012_c028;
const GATE_CAN_START: u32 = 0x0012_c078;
const GATE_UPDATE_CHARGE: u32 = 0x0012_c230;
const GATE_UPDATE_LAUNCH: u32 = 0x0012_c408;
const GATE_UPDATE_WAIT_PUSH: u32 = 0x0012_c0c0;
const GATE_UPDATE_PUSH: u32 = 0x0012_c130;
/// The wipeout sub-state's methods: `UpdateAnimSpeed`, `StartGetUp`, `PlayFinalAnim`,
/// `SwitchToAnimSetA`, `SwitchToAnimSetB`, `PlayEndAnimB` (all `(sub)`).
const WIPEOUT_UPDATE_ANIM_SPEED: u32 = 0x0012_e528;
const WIPEOUT_START_GET_UP: u32 = 0x0012_e010;
const WIPEOUT_PLAY_FINAL_ANIM: u32 = 0x0012_e468;
const WIPEOUT_SWITCH_ANIM_SET_A: u32 = 0x0012_dd98;
const WIPEOUT_SWITCH_ANIM_SET_B: u32 = 0x0012_dcb0;
const WIPEOUT_PLAY_END_ANIM_B: u32 = 0x0012_de80;
/// `SSXAudioSystem_GetInstance()`, `StartWipeoutLoop(audio, sub)`, `StartWipeoutLoop2(audio,
/// sub)` and `PlayWipeoutImpact(audio, rider)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_START_WIPEOUT_LOOP: u32 = 0x0029_6868;
const AUDIO_START_WIPEOUT_LOOP2: u32 = 0x0029_6e80;
const AUDIO_PLAY_WIPEOUT_IMPACT: u32 = 0x0029_6310;

// --- Guest data. -------------------------------------------------------------------------------

/// The rider's vtable (`+0x6c0`, handed to `gvcall`).
const RIDER_VTABLE: u32 = 0x6c0;
/// The animation controller's facing word (`+0x18`) and the two quadwords the gate enter sets
/// (`+0x30`, `+0x40`); a sequence's speed (`+0x10`).
const ANIM_FACING: u32 = 0x18;
const ANIM_QUAD_A: u32 = 0x30;
const ANIM_QUAD_B: u32 = 0x40;
const SEQ_SPEED: u32 = 0x10;
/// The wipeout, gate and natural-air sub-states are the typed `WipeoutControl`, `GateControl` and
/// `NaturalAirControl` parts; the wipeout's rider (`+0x80`), the gate's and the natural air's
/// (`+0x14`) are virtual-base pointers and stay raw.
const WIPEOUT_RIDER: u32 = 0x80;
const GATE_RIDER: u32 = 0x14;
const NAT_RIDER: u32 = 0x14;
/// The pad: the buttons and left stick word (`+0`), the second axis word (`+4`) and the held
/// id byte (`+2`).
const PAD_BUTTONS: u32 = 0x0;
const PAD_AXIS: u32 = 0x4;
const PAD_ID_BYTE: u32 = 0x2;
/// The animation layer and the special animation entries/ids.
const LAYER: u32 = 2;
const ENTRY_LOOP_A: u64 = 0x1d;
const ENTRY_LOOP_B: u64 = 0x19;
const ENTRY_AIR_A: u64 = 9;
const ID_AIR_IDLE: u64 = 0x11f;
/// The rider vtable slot 0x88 (the impact length in `f12`).
const RIDER_SLOT_IMPACT: u32 = 0x88 / 8;
/// The globals the gate enter reads: a quadword copied into the controller and the axis whose
/// components the half-angle sine scales.
const GATE_QUAD: u32 = 0x004f_f130;
const GATE_AXIS: u32 = 0x004f_f160;
/// The `.lit4` constants (`gp - off`).
const LIT_GATE_PI: u32 = 0x7844;
const LIT_CHARGE_AXIS: u32 = 0x7834;
const LIT_CHARGE_UP: u32 = 0x7830;
const LIT_CHARGE_MID: u32 = 0x782c;
const LIT_CHARGE_NEAR: u32 = 0x7828;
const LIT_CHARGE_SLOW: u32 = 0x7824;
const LIT_CHARGE_DT: u32 = 0x7820;
const LIT_CHARGE_TIME_DT: u32 = 0x781c;
const LIT_CHARGE_WINDOW: u32 = 0x7818;
const LIT_CHARGE_SCALE: u32 = 0x7814;
const LIT_CHARGE_MIN: u32 = 0x7810;
const LIT_GETUP_UP: u32 = 0x77ac;
const LIT_GETUP_NEG: u32 = 0x77a8;
const LIT_NAT_AXIS: u32 = 0x7704;
const LIT_NAT_NEG_HALF_PI: u32 = 0x7700;
const LIT_NAT_HALF_PI_POS: u32 = 0x76fc;
const LIT_NAT_PI_ADD: u32 = 0x76f8;
const LIT_NAT_PI_SUB: u32 = 0x76f4;
const LIT_NAT_INV_TWO_PI: u32 = 0x76f0;
const LIT_NAT_TWO_PI: u32 = 0x76ec;
const LIT_NAT_HALF_PI: u32 = 0x76e8;
const LIT_NAT_RATE: u32 = 0x76e4;

const MINUS_ONE: u32 = 0xbf80_0000;
const HALF: FpuF32 = FpuF32(0x3f00_0000);
/// `4.5f` (the charge rate's factor, loaded with `lui`).
const FOUR_AND_A_HALF: FpuF32 = FpuF32(0x4090_0000);
const NO_ARGS: [u32; 0] = [];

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

/// A `.lit4` constant or global float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A call that answers the full `v0` (the old bodies compare some answers as 64-bit values).
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// The owner's wipeout motion state word (`owner + 0x30`; zero: a human rider).
fn wipeout_motion_state(c: &mut Cpu, owner: u32) -> u32 {
    read_wipeout_motion(c, owner + WIPEOUT_MOTION, |m| m.wipeout_motion_state) as u32
}

/// `gcall` with the part at `part` lent to the callee (it reads and writes the part's fields).
fn lent_call(c: &mut Cpu, part: u32, f: u32, args: impl AsRef<[u32]>) -> R<u32> {
    c.lend_whole(&[part], |c| gcall(c, f, args))
}

/// A quadword store (`sq` / `sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// `a * s`, every lane times the scalar (`vmulx` with `vf3.x = s`).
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

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// writes through its pointer arguments); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- RiderGateSub_Enter. -----------------------------------------------------------------------

/// `void RiderGateSub_Enter(RiderGateSub* self)` (0x12be20): enter the gate sub-state. The rider's
/// trick word takes its twin, the animation controller is reset and told the facing; the
/// controller's two quadwords are set (a global quadword, and the global axis scaled by the sine
/// of half the angle `-(facing ? pi : 0)` with the cosine in w), the idle animation plays (mode
/// 2: animation 1, otherwise animation 0 and the mode goes to 0), and the timer, charge, low
/// and high words are cleared (the high word first when the animation plays).
pub fn rider_gate_sub_enter(c: &mut Cpu, this: u32) -> R<()> {
    let rider = rd32(c, this + GATE_RIDER);
    let twin = read_rider(c, rider, |r| r.is_goofy_stance);
    with_rider(c, rider, |r| r.is_riding_fakie = twin);
    let rider = rd32(c, this + GATE_RIDER);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    gcall(c, ANIM_RESET, [anim])?;
    let rider = rd32(c, this + GATE_RIDER);
    let (anim, facing) = read_rider(c, rider, |r| (r.rider_anim, r.is_riding_fakie as u32));
    wr32(c, anim + ANIM_FACING, facing);
    let rider = rd32(c, this + GATE_RIDER);
    let facing = read_rider(c, rider, |r| r.is_riding_fakie);
    let angle = if facing == 0 {
        -FpuF32::ZERO
    } else {
        -lit(c, LIT_GATE_PI)
    };
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let quad = c.bus.read128(GATE_QUAD);
    c.bus.write128(anim + ANIM_QUAD_A, quad);
    let half_angle = angle * HALF;
    c.f[12] = half_angle.0;
    let (sin, cos) = framed(c, 0x10, |c, buf| {
        gcall(c, MATH_SIN_COS, [buf, buf + 4])?;
        Ok((rdf(c, buf), rdf(c, buf + 4)))
    })?;
    let ax = rdf(c, GATE_AXIS);
    let ay = rdf(c, GATE_AXIS + 4);
    let az = rdf(c, GATE_AXIS + 8);
    let quad = [
        VuF32((sin * ax).0),
        VuF32((sin * ay).0),
        VuF32((sin * az).0),
        VuF32(cos.0),
    ];
    wrq(c, anim + ANIM_QUAD_B, quad);
    let mode = read_gate_control(c, this, |g| g.gate_state);
    let rider = rd32(c, this + GATE_RIDER);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    c.f[12] = MINUS_ONE;
    if mode == 2 {
        gcall(c, ANIM_PLAY_ANIM, [anim, 1, 0])?;
        with_gate_control(c, this, |g| g.cur_thrust_max = 0.0);
    } else {
        gcall(c, ANIM_PLAY_ANIM, [anim, 0, 0])?;
        with_gate_control(c, this, |g| {
            g.gate_state = 0;
            g.cur_thrust_max = 0.0;
        });
    }
    with_gate_control(c, this, |g| {
        g.gate_anticipate = 0.0;
        g.held_at_extreme_sec = 0.0;
        g.cur_thrust_min = 0.0;
    });
    Ok(())
}

// --- RiderGateSub_HandleInput. -----------------------------------------------------------------

/// `void RiderGateSub_HandleInput(RiderGateSub* self, Pad* pad)` (0x12bf68): feed the boost input
/// nothing, then run the update of the current mode: 0 charge, 1 launch, 2 wait for the push,
/// 3 push (another mode does nothing more).
pub fn rider_gate_sub_handle_input(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    let rider = rd32(c, this + GATE_RIDER);
    gcall(c, RIDER_HANDLE_BOOST_INPUT, [rider, 0, 0])?;
    match read_gate_control(c, this, |g| g.gate_state) {
        0 => lent_call(c, this, GATE_UPDATE_CHARGE, [this, pad])?,
        1 => lent_call(c, this, GATE_UPDATE_LAUNCH, [this, pad])?,
        2 => lent_call(c, this, GATE_UPDATE_WAIT_PUSH, [this, pad])?,
        3 => lent_call(c, this, GATE_UPDATE_PUSH, [this, pad])?,
        _ => 0,
    };
    Ok(())
}

// --- RiderGateSub_UpdateCharge. ----------------------------------------------------------------

/// `void RiderGateSub_UpdateCharge(RiderGateSub* self, Pad* pad)` (0x12c230): the charge. The
/// stick (the signed six bits at bit 12) picks the target charge (up, down or the middle), the
/// rider's gate angle words are set from `Rider_GetGateChargeAngle`, the charge approaches the
/// target at a rate of `|target - charge| * 4.5` (0.9 when closer than 0.2) per tick, and the
/// timer runs (reset, and the low or high extreme taken, when the charge changed). When the start
/// time is reached and the rider can start, the high word becomes `max(min, (high - low) * k *
/// (1 - charge) / (timer + 1))` (zero before the max unless the target is above 0.5 and the
/// timer under 0.4) and the mode becomes 1.
pub fn rider_gate_sub_update_charge(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    let buttons = rd32(c, pad + PAD_BUTTONS);
    let scale = lit(c, LIT_CHARGE_AXIS);
    let stick = ((buttons << 14) as i32) >> 26;
    let fy = FpuF32::from_i32(stick) * scale;
    let target = if FpuF32::ZERO.lt(fy) {
        lit(c, LIT_CHARGE_UP)
    } else if fy.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else {
        lit(c, LIT_CHARGE_MID)
    };
    let old = FpuF32::from_f32(read_gate_control(c, this, |g| g.gate_anticipate));
    let rider = rd32(c, this + GATE_RIDER);
    gcall(c, RIDER_GATE_CHARGE_ANGLE, [rider])?;
    let angle = FpuF32(c.f[0]);
    let rider = rd32(c, this + GATE_RIDER);
    with_rider(c, rider, |r| {
        let charge = &mut r.slewed[18];
        charge.cur = angle.to_f32();
        charge.rate = f32::from_bits(0);
        charge.target = angle.to_f32();
    });
    let near = lit(c, LIT_CHARGE_NEAR);
    let charge = FpuF32::from_f32(read_gate_control(c, this, |g| g.gate_anticipate));
    let distance = (target - charge).abs();
    let rate = if near.le(distance) {
        distance * FOUR_AND_A_HALF
    } else {
        lit(c, LIT_CHARGE_SLOW)
    };
    let dt = lit(c, LIT_CHARGE_DT);
    let step = rate * dt;
    let charge = FpuF32::from_f32(read_gate_control(c, this, |g| g.gate_anticipate));
    let new = if (target + step).lt(charge) {
        charge - step
    } else if charge.lt(target - step) {
        charge + step
    } else {
        target
    };
    let timer = FpuF32::from_f32(read_gate_control(c, this, |g| g.held_at_extreme_sec));
    let time_dt = lit(c, LIT_CHARGE_TIME_DT);
    with_gate_control(c, this, |g| {
        g.gate_anticipate = new.to_f32();
        g.held_at_extreme_sec = (timer + time_dt).to_f32();
    });
    if !old.eq_s(new) {
        with_gate_control(c, this, |g| {
            g.held_at_extreme_sec = 0.0;
            if old.lt(new) {
                g.cur_thrust_max = new.to_f32();
            } else {
                g.cur_thrust_min = new.to_f32();
            }
        });
    }
    if lent_call(c, this, GATE_IS_START_TIME_REACHED, [this])? == 0 {
        return Ok(());
    }
    if lent_call(c, this, GATE_CAN_START, [this])? == 0 {
        return Ok(());
    }
    let mut launch = FpuF32::ZERO;
    if HALF.lt(target) {
        let elapsed = FpuF32::from_f32(read_gate_control(c, this, |g| g.held_at_extreme_sec));
        let window = lit(c, LIT_CHARGE_WINDOW);
        if elapsed.lt(window) {
            let low = FpuF32::from_f32(read_gate_control(c, this, |g| g.cur_thrust_min));
            let high = FpuF32::from_f32(read_gate_control(c, this, |g| g.cur_thrust_max));
            let k = lit(c, LIT_CHARGE_SCALE);
            let charge = FpuF32::from_f32(read_gate_control(c, this, |g| g.gate_anticipate));
            let span = (high - low) * k;
            launch = (span * (FpuF32::ONE - charge)).div(elapsed + FpuF32::ONE);
        }
    }
    let min = lit(c, LIT_CHARGE_MIN);
    if launch.lt(min) {
        launch = min;
    }
    with_gate_control(c, this, |g| {
        g.cur_thrust_max = launch.to_f32();
        g.gate_state = 1;
    });
    Ok(())
}

// --- RiderWipeoutSub_UpdatePhase1. -------------------------------------------------------------

/// `void RiderWipeoutSub_UpdatePhase1(RiderWipeoutSub* self)` (0x12d4e8): the airborne phase of
/// the wipeout. It starts with `UpdateAnimSpeed`. On the first update (`+0x54` set), a human
/// rider whose ground normal points up (z above 0.9) and whom the impact vector pushes
/// against it (`impact . normal < |impact| * -0.9`) starts to get up (`StartGetUp`, its velocity
/// projected onto the normal, mode 4); otherwise the tumble animation set A starts (mode 2, with
/// the loop audio for entry 0x1d or 0x19, else with the track time `speed * progress`); the
/// impact audio plays for the rider in both cases; the flag is cleared and the impact length is
/// handed to the rider's vtable slot 0x88. On later updates, once the layer-2 animation has
/// finished (or plays entry 0x1d or 0x19): when the timer is at least 1 or the rider is not
/// behind the start the rider recovers (a grounded rider checks the reset path and gets the
/// recovery boost, else the boost and the end animation B, mode 3), otherwise a human rider
/// switches to animation set A (mode 2) and a computer rider to set B when the animation is
/// done.
pub fn rider_wipeout_sub_update_phase1(c: &mut Cpu, this: u32) -> R<()> {
    lent_call(c, this, WIPEOUT_UPDATE_ANIM_SPEED, [this])?;
    if read_wipeout_control(c, this, |w| w.is_new_impact) != 0 {
        let rider = rd32(c, this + WIPEOUT_RIDER);
        let owner = read_rider(c, rider, |r| r.rider_handler);
        if wipeout_motion_state(c, owner) == 0 {
            let up = lit(c, LIT_GETUP_UP);
            let normal_z = FpuF32::from_f32(read_rider(c, rider, |r| r.ground_normal[2]));
            let mut gets_up = false;
            if up.lt(normal_z) {
                let neg = lit(c, LIT_GETUP_NEG);
                let impact = lanes(read_wipeout_control(c, this, |w| w.latest_impact));
                let length = fp(vlength(impact));
                let normal = lanes(read_rider(c, rider, |r| r.ground_normal));
                let along = fp(vdot(impact, normal));
                gets_up = along.lt(length * neg);
            }
            if gets_up {
                lent_call(c, this, WIPEOUT_START_GET_UP, [this])?;
                let rider = rd32(c, this + WIPEOUT_RIDER);
                let (normal, velocity) =
                    read_rider(c, rider, |r| (lanes(r.ground_normal), lanes(r.velocity)));
                let along = vdot(normal, velocity);
                let projected = floats(vscale(normal, along));
                with_rider(c, rider, |r| r.velocity = projected);
                with_wipeout_control(c, this, |w| w.rider_state = 4);
            } else {
                let rider = rd32(c, this + WIPEOUT_RIDER);
                let anim = read_rider(c, rider, |r| r.rider_anim);
                let entry = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])?;
                let mut looped = entry == ENTRY_LOOP_A;
                if !looped {
                    let rider = rd32(c, this + WIPEOUT_RIDER);
                    let anim = read_rider(c, rider, |r| r.rider_anim);
                    let entry = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])?;
                    looped = entry == ENTRY_LOOP_B;
                }
                if looped {
                    lent_call(c, this, WIPEOUT_PLAY_FINAL_ANIM, [this])?;
                    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
                    lent_call(c, this, AUDIO_START_WIPEOUT_LOOP, [audio, this])?;
                } else {
                    let rider = rd32(c, this + WIPEOUT_RIDER);
                    let anim = read_rider(c, rider, |r| r.rider_anim);
                    gcall(c, ANIM_LAYER_PROGRESS, [anim, LAYER])?;
                    let progress = FpuF32(c.f[0]);
                    lent_call(c, this, WIPEOUT_SWITCH_ANIM_SET_A, [this])?;
                    let rider = rd32(c, this + WIPEOUT_RIDER);
                    let anim = read_rider(c, rider, |r| r.rider_anim);
                    let seq = gcall(c, ANIM_LAYER_SEQUENCE, [anim, LAYER])?;
                    let rider = rd32(c, this + WIPEOUT_RIDER);
                    let speed = rdf(c, seq + SEQ_SPEED);
                    let anim = read_rider(c, rider, |r| r.rider_anim);
                    let seq = gcall(c, ANIM_LAYER_SEQUENCE, [anim, LAYER])?;
                    c.f[12] = (speed * progress).0;
                    gcall(c, ANIM_SEQ_SET_TRACK_TIME, [seq, 0])?;
                    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
                    lent_call(c, this, AUDIO_START_WIPEOUT_LOOP2, [audio, this])?;
                }
                with_wipeout_control(c, this, |w| w.rider_state = 2);
            }
            let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
            let rider = rd32(c, this + WIPEOUT_RIDER);
            gcall(c, AUDIO_PLAY_WIPEOUT_IMPACT, [audio, rider])?;
        }
        with_wipeout_control(c, this, |w| w.is_new_impact = 0);
        let rider = rd32(c, this + WIPEOUT_RIDER);
        let impact = lanes(read_wipeout_control(c, this, |w| w.latest_impact));
        c.f[12] = vlength(impact).0;
        gvcall(c, rider, RIDER_VTABLE, RIDER_SLOT_IMPACT, &[rider])?;
        return Ok(());
    }
    let rider = rd32(c, this + WIPEOUT_RIDER);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let mut go = gcall64(c, ANIM_LAYER_FINISHED, &[anim, LAYER])? != 0;
    if !go {
        let rider = rd32(c, this + WIPEOUT_RIDER);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        go = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])? == ENTRY_LOOP_A;
        if !go {
            let rider = rd32(c, this + WIPEOUT_RIDER);
            let anim = read_rider(c, rider, |r| r.rider_anim);
            go = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])? == ENTRY_LOOP_B;
        }
    }
    if !go {
        return Ok(());
    }
    let timer = FpuF32::from_f32(read_wipeout_control(c, this, |w| w.recover_percent));
    let rider = rd32(c, this + WIPEOUT_RIDER);
    let mut recovers = FpuF32::ONE.le(timer);
    if !recovers {
        let progress = FpuF32::from_f32(read_rider(c, rider, |r| r.finish_time));
        recovers = FpuF32::ZERO.le(progress);
    }
    if recovers {
        if read_rider(c, rider, |r| r.use_root_pose_override) == 1 {
            gcall(c, RIDER_CHECK_RESET_PATH, [rider, 0, 3])?;
            let rider = rd32(c, this + WIPEOUT_RIDER);
            gcall(c, RIDER_ADD_WIPEOUT_RECOVERY_BOOST, [rider, 1])?;
        } else {
            gcall(c, RIDER_ADD_WIPEOUT_RECOVERY_BOOST, [rider, 1])?;
            lent_call(c, this, WIPEOUT_PLAY_END_ANIM_B, [this])?;
            with_wipeout_control(c, this, |w| w.rider_state = 3);
        }
        return Ok(());
    }
    let owner = read_rider(c, rider, |r| r.rider_handler);
    if wipeout_motion_state(c, owner) == 0 {
        lent_call(c, this, WIPEOUT_SWITCH_ANIM_SET_A, [this])?;
        with_wipeout_control(c, this, |w| w.rider_state = 2);
    } else {
        let anim = read_rider(c, rider, |r| r.rider_anim);
        if gcall64(c, ANIM_LAYER_FINISHED, &[anim, LAYER])? != 0 {
            lent_call(c, this, WIPEOUT_SWITCH_ANIM_SET_B, [this])?;
        }
    }
    Ok(())
}

// --- RiderNaturalAirSub_HandleInput. -----------------------------------------------------------

/// `void RiderNaturalAirSub_HandleInput(RiderNaturalAirSub* self, Pad* pad)` (0x12f730): the
/// input of a rider in the natural-air state, once per tick. A path reset (pad bit 12), the
/// tweak-layer call when the button flag is set (buttons 14/15 update the flag), a handplant (bit
/// 13) and a rail start end the function. The stick (x: the signed six bits at bit 24, y: those
/// of the second word) is held while the held id byte (`pad + 2`) matches; the heading of the
/// stick (an arctangent, the quadrant fixed up) must be within a quarter turn of the stored
/// heading and the stick at least as big as the timer less 0.5, else the stick counts as zero and
/// the timer restarts at -1. The rider's slews are set from it, and the idle animation 0x11f
/// plays when the rider is still (sub-state 5), else animation 9 or 10 follows the lean (the
/// animation is left alone while entry 9 plays).
pub fn rider_natural_air_sub_handle_input(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    let buttons = rd32(c, pad + PAD_BUTTONS);
    let rider = rd32(c, this + NAT_RIDER);
    let pressed = (buttons as i32 >> 12) as u32 & 1;
    if gcall64(c, RIDER_CHECK_RESET_PATH, &[rider, pressed, 0])? != 0 {
        return Ok(());
    }
    let rider = rd32(c, this + NAT_RIDER);
    if read_natural_air_control(c, this, |n| n.is_punch_held) != 0 {
        let buttons = rd32(c, pad + PAD_BUTTONS);
        let held = (buttons & 0xc000 != 0) as i32;
        with_natural_air_control(c, this, |n| n.is_punch_held = held);
        let buttons = rd32(c, pad + PAD_BUTTONS);
        let b14 = (buttons as i32 >> 14) as u32 & 1;
        let b15 = (buttons as i32 >> 15) as u32 & 1;
        if gcall64(c, RIDER_UPDATE_TWEAK_LAYER_ANIM, &[rider, b14, b15])? != 0 {
            return Ok(());
        }
    } else {
        gcall(c, RIDER_UPDATE_TWEAK_LAYER_ANIM, [rider, 0, 0])?;
    }

    // The stick.
    let buttons = rd32(c, pad + PAD_BUTTONS);
    let axis_word = rd32(c, pad + PAD_AXIS);
    let x_bits = ((buttons << 2) as i32) >> 26;
    let y_bits = ((axis_word << 26) as i32) >> 26;
    let axis_scale = lit(c, LIT_NAT_AXIS);
    let mut x = FpuF32::from_i32(x_bits) * axis_scale;
    let mut y = FpuF32::from_i32(y_bits) * axis_scale;
    if buttons & 0x2000 != 0 {
        let flag = HALF.lt(y) as u32;
        let rider = rd32(c, this + NAT_RIDER);
        if gcall64(c, RIDER_TRY_START_HANDPLANT, &[rider, flag])? != 0 {
            return Ok(());
        }
        y = FpuF32::ONE;
    }
    let rider = rd32(c, this + NAT_RIDER);
    if gcall64(c, RIDER_TRY_START_RAILSLIDE, &[rider])? != 0 {
        return Ok(());
    }
    let rider = rd32(c, this + NAT_RIDER);
    gcall(c, RIDER_HANDLE_BOOST_INPUT, [rider, 0, 0])?;

    // The held id.
    let byte = c.lb(pad + PAD_ID_BYTE) as i64;
    let (hold, held_id) = read_natural_air_control(c, this, |n| (n.is_grab_held, n.init_grab_held));
    if hold != 0 && held_id == -1 {
        with_natural_air_control(c, this, |n| n.init_grab_held = byte as i32);
    }
    let id = read_natural_air_control(c, this, |n| n.init_grab_held) as i64;
    if byte != id || byte == -1 {
        with_natural_air_control(c, this, |n| n.is_grab_held = 0);
    }
    let (hold, held_id) = read_natural_air_control(c, this, |n| (n.is_grab_held, n.init_grab_held));
    if hold == 0 && held_id != -1 {
        with_natural_air_control(c, this, |n| n.limit_mag = f32::from_bits(MINUS_ONE));
    }

    // The size and heading of the stick.
    let abs_x = x.abs();
    let size = if y.le(abs_x) { abs_x } else { y };
    let angle = if x.eq_s(FpuF32::ZERO) {
        if y.eq_s(FpuF32::ZERO) {
            y
        } else if FpuF32::ZERO.le(y) {
            lit(c, LIT_NAT_HALF_PI_POS)
        } else {
            lit(c, LIT_NAT_NEG_HALF_PI)
        }
    } else {
        let slope = y.div(x);
        c.f[12] = slope.0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let mut a = FpuF32(c.f[0]);
        if x.lt(FpuF32::ZERO) {
            if FpuF32::ZERO.lt(y) {
                a = a + lit(c, LIT_NAT_PI_ADD);
            } else {
                a = a - lit(c, LIT_NAT_PI_SUB);
            }
        }
        a
    };
    let timer = FpuF32::from_f32(read_natural_air_control(c, this, |n| n.limit_mag));
    let reset = if timer.lt(FpuF32::ZERO) {
        true
    } else {
        let floor = (timer - HALF).max(FpuF32::ZERO);
        if size.le(floor) {
            true
        } else {
            // The turn since the stored heading, wrapped to [-pi, pi).
            let heading = FpuF32::from_f32(read_natural_air_control(c, this, |n| n.limit_ang));
            let turn = angle - heading;
            let inv_two_pi = lit(c, LIT_NAT_INV_TWO_PI);
            let turns = turn * inv_two_pi + HALF;
            let mut whole = FpuF32::from_i32(turns.to_i32());
            if turns.lt(whole) {
                whole = whole - FpuF32::ONE;
            }
            let two_pi = lit(c, LIT_NAT_TWO_PI);
            let half_pi = lit(c, LIT_NAT_HALF_PI);
            let wrapped = turn - whole * two_pi;
            half_pi.lt(wrapped.abs())
        }
    };
    if reset {
        with_natural_air_control(c, this, |n| n.limit_mag = f32::from_bits(MINUS_ONE));
        y = FpuF32::ZERO;
        x = y;
    }

    // The rider's slews.
    let rider = rd32(c, this + NAT_RIDER);
    let rate = lit(c, LIT_NAT_RATE);
    with_rider(c, rider, |r| {
        r.slewed[0].target = x.to_f32();
        r.slewed[0].rate = rate.to_f32();
        // The lean channel's target follows its own current value.
        r.slewed[1].rate = rate.to_f32();
        r.slewed[1].target = r.slewed[0].cur;
        r.slewed[4].rate = rate.to_f32();
        r.slewed[4].target = y.to_f32();
        r.slewed[3].rate = rate.to_f32();
        r.slewed[3].target = f32::from_bits(0);
    });

    // The animation.
    let rider = rd32(c, this + NAT_RIDER);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    let current = gcall64(c, ANIM_LAYER_ID, &[anim, LAYER])?;
    let rider = rd32(c, this + NAT_RIDER);
    let (v220, v214, lean) = read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.slewed[4].cur),
            FpuF32::from_f32(r.slewed[3].cur),
            FpuF32::from_f32(r.slewed[0].cur),
        )
    });
    let still = v220.eq_s(FpuF32::ZERO)
        && v214.eq_s(FpuF32::ZERO)
        && lean.eq_s(FpuF32::ZERO)
        && read_natural_air_control(c, this, |n| n.is_grab_held) == 0;
    if still {
        if current != ID_AIR_IDLE {
            let anim = read_rider(c, rider, |r| r.rider_anim);
            let entry = gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])?;
            if entry != ENTRY_AIR_A {
                let rider = rd32(c, this + NAT_RIDER);
                let anim = read_rider(c, rider, |r| r.rider_anim);
                c.f[12] = MINUS_ONE;
                gcall(c, ANIM_PLAY_ANIM, [anim, ID_AIR_IDLE as u32, 0])?;
            }
        }
        let rider = rd32(c, this + NAT_RIDER);
        gcall(c, RIDER_SET_SUB_STATE, [rider, 5])?;
        return Ok(());
    }
    let anim = read_rider(c, rider, |r| r.rider_anim);
    if gcall64(c, ANIM_LAYER_ENTRY, &[anim, LAYER])? == ENTRY_AIR_A {
        return Ok(());
    }
    let rider = rd32(c, this + NAT_RIDER);
    let (lean, v220) = read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.slewed[0].cur).abs(),
            FpuF32::from_f32(r.slewed[4].cur),
        )
    });
    let limit = (FpuF32::ONE - lean) * HALF;
    let wanted: u32 = if v220.le(limit) { 9 } else { 10 };
    if wanted as u64 == current {
        return Ok(());
    }
    let anim = read_rider(c, rider, |r| r.rider_anim);
    c.f[12] = MINUS_ONE;
    gcall(c, ANIM_PLAY_ANIM, [anim, wanted, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls and has no result: put the caller's return address back
/// (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! void_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_void(c, ra, r);
        }
    };
}

void_adapter!(a_rider_gate_sub_enter, rider_gate_sub_enter, 0);
void_adapter!(
    a_rider_gate_sub_handle_input,
    rider_gate_sub_handle_input,
    0,
    1
);
void_adapter!(
    a_rider_gate_sub_update_charge,
    rider_gate_sub_update_charge,
    0,
    1
);
void_adapter!(
    a_rider_wipeout_sub_update_phase1,
    rider_wipeout_sub_update_phase1,
    0
);
void_adapter!(
    a_rider_natural_air_sub_handle_input,
    rider_natural_air_sub_handle_input,
    0,
    1
);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_d4e8,
        a_rider_wipeout_sub_update_phase1,
        "RiderWipeoutSub_UpdatePhase1",
    ),
    (
        0x0012_f730,
        a_rider_natural_air_sub_handle_input,
        "RiderNaturalAirSub_HandleInput",
    ),
    (
        0x0012_c230,
        a_rider_gate_sub_update_charge,
        "RiderGateSub_UpdateCharge",
    ),
    (0x0012_be20, a_rider_gate_sub_enter, "RiderGateSub_Enter"),
    (
        0x0012_bf68,
        a_rider_gate_sub_handle_input,
        "RiderGateSub_HandleInput",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use ssx3_game_base::difftest::Portable as _;
    // The raw layouts of the typed parts the fixtures write.
    const OWNER_AI: u32 = 0x30;
    const GATE_MODE: u32 = 0x0;
    const GATE_TIMER: u32 = 0x4;
    const GATE_LOW: u32 = 0x8;
    const GATE_HIGH: u32 = 0xc;
    const GATE_CHARGE: u32 = 0x10;
    const WIPEOUT_IMPACT: u32 = 0x60;
    const WIPEOUT_STARTED: u32 = 0x54;
    const WIPEOUT_TIMER: u32 = 0x70;
    const NAT_HEADING: u32 = 0x0;
    const NAT_TIMER: u32 = 0x4;
    const NAT_FLAG: u32 = 0x8;
    const NAT_HOLD: u32 = 0xc;
    const NAT_ID: u32 = 0x10;
    // The rider's guest layout the fixtures write (the code reads `race::rider::Rider`).
    const RIDER_TRICK_B: u32 = 0x324;
    const RIDER_OWNER: u32 = 0x77c;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_NORMAL: u32 = 0x370;
    const RIDER_NORMAL_Z: u32 = 0x378;
    const RIDER_PROGRESS: u32 = 0x470;
    const RIDER_GROUNDED: u32 = 0x150;
    const RIDER_LEAN: u32 = 0x1f0;
    const RIDER_VALUE_214: u32 = 0x214;
    const RIDER_VALUE_220: u32 = 0x220;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 400;
    const SEEDS_BIG: u32 = 900;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6130;
    const MAGIC: u32 = 0x5e07_0013;
    /// The call counter and the scripts of random words the scripted callees answer from
    /// (integer and float).
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const FSCRIPT: u32 = DATA + 0x10fa0;
    /// Fixture data.
    const SELF: u32 = DATA + 0x20000;
    const PAD: u32 = DATA + 0x20400;
    const RIDER: u32 = DATA + 0x21000;
    const OWNER: u32 = DATA + 0x22000;
    const VT_RIDER: u32 = DATA + 0x22400;
    const ANIM: u32 = DATA + 0x22800;
    const SEQS: u32 = DATA + 0x22c00;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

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

    /// A random multiple of 4 that fits an `i16` (a vtable `this` delta).
    fn delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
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

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated scripted;
        fake_anim_reset s10 OVERRIDE_00311A50 f_00311a50__generated scripted;
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_layer_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| {
            [0x11f, 9, 10, 0x11f, 5, 0, 0x11f, 9][(scripted(c) >> 2) as usize % 8]
        };
        fake_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            [0x17, 0x1d, 0x19, 9, 5, 0x11f, 0, 9][(scripted(c) >> 3) as usize % 8]
        };
        fake_progress s10 OVERRIDE_00312AB0 f_00312ab0__generated |c| {
            let w = scripted(c);
            c.f[0] = fscripted(c);
            w
        };
        fake_finished s10 OVERRIDE_00312AE8 f_00312ae8__generated |c| scripted(c) % 3 / 2;
        fake_sequence s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let w = scripted(c);
            SEQS + 0x100 * (w & 1)
        };
        fake_track_time s10 OVERRIDE_00313CF0 f_00313cf0__generated scripted;
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let w = scripted(c);
            let n = c.bus.read32(COUNTER).wrapping_sub(1);
            let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let s = c.bus.read32(FSCRIPT + 4 * (n % 16));
            let k = c.bus.read32(FSCRIPT + 4 * ((n + 1) % 16));
            c.bus.write32(a0, s);
            c.bus.write32(a1, k);
            w
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let f12 = f32::from_bits(c.f[12]);
            c.f[0] = f12.patan().to_bits();
            0
        };
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated scripted;
        fake_loop s08 OVERRIDE_00296868 f_00296868__generated scripted;
        fake_loop2 s08 OVERRIDE_00296E80 f_00296e80__generated scripted;
        fake_impact s08 OVERRIDE_00296310 f_00296310__generated scripted;
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated scripted;
        fake_reset_path s00 OVERRIDE_00116120 f_00116120__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_railslide s00 OVERRIDE_00106848 f_00106848__generated |c| {
            (scripted(c) % 7 == 0) as u32
        };
        fake_handplant s00 OVERRIDE_00107578 f_00107578__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_tweak s00 OVERRIDE_001163B0 f_001163b0__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_charge_angle s00 OVERRIDE_00115AB0 f_00115ab0__generated |c| {
            let w = scripted(c);
            c.f[0] = fscripted(c);
            w
        };
        fake_add_boost s00 OVERRIDE_0010F280 f_0010f280__generated scripted;
        fake_start_time s00 OVERRIDE_0012C028 f_0012c028__generated |c| {
            (scripted(c) % 4 != 0) as u32
        };
        fake_can_start s00 OVERRIDE_0012C078 f_0012c078__generated |c| {
            (scripted(c) % 4 != 0) as u32
        };
        fake_gate_charge s00 OVERRIDE_0012C230 f_0012c230__generated scripted;
        fake_gate_launch s00 OVERRIDE_0012C408 f_0012c408__generated scripted;
        fake_gate_wait_push s00 OVERRIDE_0012C0C0 f_0012c0c0__generated scripted;
        fake_gate_push s00 OVERRIDE_0012C130 f_0012c130__generated scripted;
        fake_anim_speed s00 OVERRIDE_0012E528 f_0012e528__generated scripted;
        fake_get_up s00 OVERRIDE_0012E010 f_0012e010__generated scripted;
        fake_final_anim s00 OVERRIDE_0012E468 f_0012e468__generated scripted;
        fake_anim_set_a s00 OVERRIDE_0012DD98 f_0012dd98__generated scripted;
        fake_anim_set_b s00 OVERRIDE_0012DCB0 f_0012dcb0__generated scripted;
        fake_end_anim_b s00 OVERRIDE_0012DE80 f_0012de80__generated scripted;
    }

    /// A scrambled machine at `entry`, the fakes armed with scripts of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0013 ^ entry as u64, 0);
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
                        &[0.0, -0.0, 0.25, 0.5, 0.9, 1.0, -0.5, 2.0, 0.7, -1.2, 3.0],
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

    /// The `.lit4` constants the bodies load through `gp`, and the gate enter's globals (a
    /// quadword and the axis).
    fn constants(c: &mut Cpu) {
        for (off, v) in [
            (LIT_GATE_PI, 0x4049_0fdbu32),
            (LIT_CHARGE_AXIS, 0x3d04_2108),
            (LIT_CHARGE_UP, 0x3f1e_b852),
            (LIT_CHARGE_MID, 0x3e9e_b852),
            (LIT_CHARGE_NEAR, 0x3e4c_cccd),
            (LIT_CHARGE_SLOW, 0x3f66_6667),
            (LIT_CHARGE_DT, 0x3c88_8889),
            (LIT_CHARGE_TIME_DT, 0x3c88_8889),
            (LIT_CHARGE_WINDOW, 0x3ecc_cccd),
            (LIT_CHARGE_SCALE, 0x44fd_78e4),
            (LIT_CHARGE_MIN, 0x440a_e38e),
            (LIT_GETUP_UP, 0x3f66_6666),
            (LIT_GETUP_NEG, 0xbf66_6666),
            (LIT_NAT_AXIS, 0x3d04_2108),
            (LIT_NAT_NEG_HALF_PI, 0xbfc9_0fdb),
            (LIT_NAT_HALF_PI_POS, 0x3fc9_0fdb),
            (LIT_NAT_PI_ADD, 0x4049_0fdb),
            (LIT_NAT_PI_SUB, 0x4049_0fdb),
            (LIT_NAT_INV_TWO_PI, 0x3e22_f983),
            (LIT_NAT_TWO_PI, 0x40c9_0fdb),
            (LIT_NAT_HALF_PI, 0x3fc9_0fdb),
            (LIT_NAT_RATE, 0x3d4c_cccd),
        ] {
            put32(c, GAME_GP.wrapping_sub(off), v);
        }
        let mut r = Rng(0x5e07_0013);
        vector(c, &mut r, GATE_QUAD);
        for i in 0..3 {
            let v = r.f32(1.0);
            put32(c, GATE_AXIS + 4 * i, v);
        }
    }

    /// The rider and the objects around it: the owner (its `+0x30` word), the animation
    /// controller, the sequences and the rider vtable (slot 0x88).
    fn rider_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, 0x2d2);
        put32(c, RIDER + RIDER_OWNER, OWNER);
        put32(c, RIDER + RIDER_ANIM, ANIM);
        put32(c, RIDER + RIDER_VTABLE, VT_RIDER);
        let v = fpick(r, &[-1.0, -0.0, 0.0, 0.5, 3.0]);
        put32(c, RIDER + RIDER_PROGRESS, v);
        vector(c, r, RIDER + RIDER_VELOCITY);
        fill(c, r, OWNER, 0x40);
        let v = pick(r, &[0, 0, 1, 1, 2, 5, 0xffff_ffff]);
        put32(c, OWNER + OWNER_AI, v);
        fill(c, r, ANIM, 0x40);
        for k in 0..2 {
            let seq = SEQS + 0x100 * k;
            fill(c, r, seq, 0x40);
            let v = fpick(r, &[0.5, 1.0, 2.0, 4.0, 0.0]);
            put32(c, seq + SEQ_SPEED, v);
        }
        // The rider vtable: slot 0x88 is `{ delta; fn }`.
        fill(c, r, VT_RIDER, 0x60);
        let d = delta(r);
        c.bus.write16(VT_RIDER + 8 * RIDER_SLOT_IMPACT, d);
        put32(c, VT_RIDER + 8 * RIDER_SLOT_IMPACT + 4, VMETH);
        constants(c);
    }

    // --- RiderGateSub_Enter. --------------------------------------------------------------------

    // Branches: the facing word (the twin of `+0x324`, random) zero (angle -0) or not (-pi); the
    // mode 2 (animation 1, only the high word cleared there) or another mode (animation 0, mode
    // and high word cleared); the sine and cosine come from the script through the buffer the
    // typed body gives `Math_SinCos`.
    #[test]
    fn rider_gate_sub_enter_boundary() {
        run(
            ssx3_ee::s00::f_0012be20__generated,
            a_rider_gate_sub_enter,
            0x0012_be20,
            SEEDS,
            &|c, r, _| {
                rider_fixture(c, r);
                let t = pick(r, &[0, 0, 1, 0xffff_ffff, 7]);
                put32(c, RIDER + RIDER_TRICK_B, t);
                fill(c, r, SELF, 8);
                put32(c, SELF + GATE_RIDER, RIDER);
                put32(c, SELF + GATE_MODE, pick(r, &[0, 1, 2, 2, 3]));
                args(c, &[SELF]);
            },
        );
    }

    // --- RiderGateSub_HandleInput. --------------------------------------------------------------

    // Branches: the mode 0, 1, 2 and 3 (the four updates, called with the pad), other modes
    // (4, 7, -1: nothing after the boost input).
    #[test]
    fn rider_gate_sub_handle_input_boundary() {
        run(
            ssx3_ee::s00::f_0012bf68__generated,
            a_rider_gate_sub_handle_input,
            0x0012_bf68,
            SEEDS,
            &|c, r, _| {
                rider_fixture(c, r);
                fill(c, r, SELF, 8);
                put32(c, SELF + GATE_RIDER, RIDER);
                put32(
                    c,
                    SELF + GATE_MODE,
                    pick(r, &[0, 1, 2, 3, 0, 1, 2, 3, 4, 7, 0xffff_ffff]),
                );
                args(c, &[SELF, PAD]);
            },
        );
    }

    // --- RiderGateSub_UpdateCharge. -------------------------------------------------------------

    // Branches: the stick up (target 0.62), down (0) or centred (0.31); the distance to the target
    // at least 0.2 (rate 4.5 * distance) or less (0.9); the charge above, below or within the
    // step of the target; the charge changed (the timer reset, the high or low extreme taken) or
    // not (the timer runs on); the start time not reached / the rider cannot start (ends); both
    // true: the target above 0.5 with the timer under 0.4 (the launch value from the extremes)
    // or not (zero), the minimum clamp, and the mode 1.
    #[test]
    fn rider_gate_sub_update_charge_boundary() {
        run(
            ssx3_ee::s00::f_0012c230__generated,
            a_rider_gate_sub_update_charge,
            0x0012_c230,
            SEEDS_BIG,
            &|c, r, _| {
                rider_fixture(c, r);
                fill(c, r, SELF, 8);
                put32(c, SELF + GATE_RIDER, RIDER);
                // The charge is mostly at one of the targets (equal) or near them.
                let v = fpick(
                    r,
                    &[
                        0.0, 0.31, 0.62, 0.3, 0.61, 0.5, 1.0, 0.0001, 0.62001, -0.0, 0.7, 0.2,
                    ],
                );
                put32(c, SELF + GATE_CHARGE, v);
                let v = fpick(r, &[0.0, 0.1, 0.3, 0.39, 0.4, 0.5, 2.0, -0.0]);
                put32(c, SELF + GATE_TIMER, v);
                let v = fpick(r, &[0.0, 0.2, 0.31, 0.5, 0.62, 1.0]);
                put32(c, SELF + GATE_LOW, v);
                let v = fpick(r, &[0.0, 0.31, 0.62, 0.5, 1.0, -0.2]);
                put32(c, SELF + GATE_HIGH, v);
                put32(c, SELF + GATE_MODE, pick(r, &[0, 0, 2]));
                put32(c, PAD + PAD_BUTTONS, r.next_u32());
                args(c, &[SELF, PAD]);
            },
        );
    }

    // --- RiderWipeoutSub_UpdatePhase1. ----------------------------------------------------------

    /// The wipeout sub-state, the rider and the ground normal: z around 0.9, the impact vector
    /// half of the time against the normal (so that the get-up test passes).
    fn wipeout_fixture(c: &mut Cpu, r: &mut Rng) {
        rider_fixture(c, r);
        fill(c, r, SELF, 0x30);
        put32(c, SELF + WIPEOUT_RIDER, RIDER);
        put32(c, SELF + WIPEOUT_STARTED, pick(r, &[0, 1, 1, 0xffff_ffff]));
        let v = fpick(r, &[0.0, 0.5, 1.0, 1.5, 0.99, -0.0]);
        put32(c, SELF + WIPEOUT_TIMER, v);
        vector(c, r, RIDER + RIDER_NORMAL);
        let z = fpick(r, &[0.5, 0.85, 0.91, 0.95, 1.0, -0.5]);
        put32(c, RIDER + RIDER_NORMAL_Z, z);
        if r.next_u32() % 2 == 0 {
            let k = [0.5f32, 1.0, 2.0][r.next_u32() as usize % 3];
            for i in 0..4 {
                let n = f32::from_bits(c.bus.read32(RIDER + RIDER_NORMAL + 4 * i));
                put32(c, SELF + WIPEOUT_IMPACT + 4 * i, (-n * k).to_bits());
            }
        } else {
            vector(c, r, SELF + WIPEOUT_IMPACT);
        }
        put32(c, RIDER + RIDER_GROUNDED, pick(r, &[0, 1, 1, 2]));
    }

    // Branches (random scripted answers over 900 seeds): the first update (a human rider: the
    // normal's z above 0.9 or not, the impact against the normal or not; get-up with the
    // velocity projected onto the normal, mode 4; else the entry 0x1d or 0x19 (final animation,
    // loop audio) or the other (set A, progress, track time, loop 2), mode 2; then the impact
    // audio; a computer rider skips all that), the flag cleared and the impact length given to
    // slot 0x88; later updates: nothing finished / entry loop (ends), timer at least 1 or the
    // progress not behind (grounded: reset path and boost; else boost, end animation B, mode
    // 3), else a human rider (set A, mode 2) or a computer rider (set B once finished).
    #[test]
    fn rider_wipeout_sub_update_phase1_boundary() {
        run(
            ssx3_ee::s00::f_0012d4e8__generated,
            a_rider_wipeout_sub_update_phase1,
            0x0012_d4e8,
            SEEDS_BIG,
            &|c, r, _| {
                wipeout_fixture(c, r);
                args(c, &[SELF]);
            },
        );
    }

    // --- RiderNaturalAirSub_HandleInput. --------------------------------------------------------

    // Branches (random scripted answers over 900 seeds): the path reset, tweak-layer, handplant
    // (bit 13: the second axis above or below 0.5, y set to 1) and rail start ending the
    // function; the button flag set (updated from bits 14/15) or clear; the held id (set from
    // the byte when held with id -1; cleared when the byte differs or is -1; the timer restarted
    // at -1 when not held with an id); the stick x zero (y zero: angle y; y positive or
    // negative: plus or minus a quarter turn) or not (the arctangent, the quadrant fixed up for
    // x < 0 with y positive or not); the timer negative, the stick smaller than the timer less
    // 0.5 or the heading turn over a quarter turn (reset) or none (kept); the idle path (the
    // three words zero and no hold: the animation id 0x11f or not, entry 9 or not; sub-state 5)
    // and the moving path (entry 9 ends; animation 9 or 10 from the lean, played unless it
    // already plays).
    #[test]
    fn rider_natural_air_sub_handle_input_boundary() {
        run(
            ssx3_ee::s00::f_0012f730__generated,
            a_rider_natural_air_sub_handle_input,
            0x0012_f730,
            SEEDS_BIG,
            &|c, r, _| {
                rider_fixture(c, r);
                // Slew words: all three zero about half the time (the idle path).
                let idle = r.next_u32() % 2 == 0;
                for off in [RIDER_LEAN, RIDER_VALUE_214, RIDER_VALUE_220] {
                    let v = if idle {
                        pick(r, &[0, 0x8000_0000])
                    } else {
                        fpick(r, &[0.0, 0.25, 0.5, 1.0, -0.5, 0.0, 0.75])
                    };
                    put32(c, RIDER + off, v);
                }
                // The pad: bit 12 (reset), 13 (handplant), 14/15, the stick bits, the id byte.
                let mut w = r.next_u32();
                if r.next_u32() % 8 == 0 {
                    w &= !(0x3f << 24);
                }
                let mut w2 = r.next_u32();
                if r.next_u32() % 8 == 0 {
                    w2 &= !0x3f;
                }
                put32(c, PAD + PAD_BUTTONS, w);
                put32(c, PAD + PAD_AXIS, w2);
                let byte = (w >> 16) as u8 as i8 as i32 as u32;
                fill(c, r, SELF, 8);
                put32(c, SELF + NAT_RIDER, RIDER);
                let v = fpick(r, &[0.0, 1.0, -1.0, 2.0, 3.0, -3.0, 0.5]);
                put32(c, SELF + NAT_HEADING, v);
                let v = fpick(r, &[-1.0, 0.0, 0.3, 0.6, 1.0, 2.0]);
                put32(c, SELF + NAT_TIMER, v);
                put32(c, SELF + NAT_FLAG, pick(r, &[0, 1]));
                put32(c, SELF + NAT_HOLD, pick(r, &[0, 1, 1]));
                let id = [byte, byte, 0xffff_ffff, 0, 5][r.next_u32() as usize % 5];
                put32(c, SELF + NAT_ID, id);
                args(c, &[SELF, PAD]);
            },
        );
    }
}
