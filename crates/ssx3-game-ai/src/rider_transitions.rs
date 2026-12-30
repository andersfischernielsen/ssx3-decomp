//! The rider's state changes and the small state handlers around them. The
//! owner of a rider holds a main state (ground, air, wipeout, ...) and a sub
//! state (cruise, board press, prewind, ...).

use crate::abi::{arg, arg64, farg, ret, set_fret};
use crate::guest_calls::{R, answer, call};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::{
    Cpu,
    cpu::{
        reg::{A0, A1, GP, V0, V1},
        sx,
    },
    funcs::GuestFn,
};
use ssx3_game_base::race::rider_handler::{
    BOARD_PRESS_CONTROL, CHEAT_FX, RIDER_HANDLER_STATE, WIPEOUT_MOTION, read_spin_control,
    read_wipeout_motion, with_rider_handler_state,
};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

/// RiderSpinSub_GetHUDAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_get_hud_angle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001360c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_spin_sub_get_hud_angle)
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
        let (centred, angle) = get_hud_angle(c, c.g[GP][0] as u32, x0, x1);
        c.g[V0][0] = centred as u64;
        set_fret(c, angle);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SetAnimTimeScale called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_anim_time_scale(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120090;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_set_anim_time_scale)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let scale = set_anim_time_scale(c, c.g[GP][0] as u32, x0, ssx3_game_base::ps2f::FpuF32(f0));
        c.f[12] = scale.0;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderBase_SetMainState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_set_main_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001112b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_base_set_main_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let state = ssx3_ee_rt::cpu::sx(x1);
        adapt(c, ssx3_ee_rt::cpu::sx(x0), |c, owner| {
            set_main_state(c, owner, state)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_TryEnterPrewind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_try_enter_prewind(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001162c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_try_enter_prewind)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (jump, cheat) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        adapt(c, ssx3_ee_rt::cpu::sx(x0), |c, rider| {
            try_enter_prewind(c, rider, jump, cheat)
        });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_IsOnGround called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_is_on_ground(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001231a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_is_on_ground)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, ssx3_ee_rt::cpu::sx(x0), is_on_ground);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderCruiseSub_CheckAirborne called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_cruise_sub_check_airborne(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00131cc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rider_cruise_sub_check_airborne)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, ssx3_ee_rt::cpu::sx(x0), check_airborne);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_12b8,
        rider_base_set_main_state,
        "RiderBase_SetMainState",
    ),
    (
        0x0011_62c8,
        rider_try_enter_prewind,
        "Rider_TryEnterPrewind",
    ),
    (
        0x0012_0090,
        rider_set_anim_time_scale,
        "Rider_SetAnimTimeScale",
    ),
    (0x0012_31a8, rider_is_on_ground, "Rider_IsOnGround"),
    (
        0x0013_1cc0,
        rider_cruise_sub_check_airborne,
        "RiderCruiseSub_CheckAirborne",
    ),
    (
        0x0013_60c8,
        rider_spin_sub_get_hud_angle,
        "RiderSpinSub_GetHUDAngle",
    ),
    (
        0x0013_6e98,
        rider_wipeout_state_update,
        "RiderWipeoutState_Update",
    ),
    (
        0x0013_6ee0,
        rider_wipeout_state_post_update,
        "RiderWipeoutState_PostUpdate",
    ),
    (
        0x0013_9528,
        rider_handplant_state_post_update,
        "RiderHandplantState_PostUpdate",
    ),
];

const EXIT_MAIN_STATE: u32 = 0x0011_12f8;
const ENTER_MAIN_STATE: u32 = 0x0011_1380;
const UPDATE_BOUNDS: u32 = 0x0011_e150;
const GET_MAIN_STATE: u32 = 0x0011_fe98;
const SET_SUB_STATE: u32 = 0x0011_fec8;
const GET_SUB_STATE: u32 = 0x0011_fee8;
const BOARD_PRESS_CANCEL: u32 = 0x0013_1348;
const WIPEOUT_UPDATE_ROOT_POSE: u32 = 0x0013_6f30;
const WIPEOUT_POST_UPDATE_ROOT_POSE: u32 = 0x0013_7138;
const WIPEOUT_UPDATE_AIR: u32 = 0x0013_7750;
const WIPEOUT_POST_UPDATE_AIR: u32 = 0x0013_7860;
const WIPEOUT_UPDATE_GROUND: u32 = 0x0013_7d18;
const WIPEOUT_POST_UPDATE_GROUND: u32 = 0x0013_8640;
const RECORD_CHEAT_CODE_INPUT: u32 = 0x002f_6ac8;

const MAIN_GROUND: u64 = 0;
const MAIN_AIR: u64 = 1;
const MAIN_WIPEOUT: u64 = 2;

const SUB_BOARD_PRESS: u64 = 1;
const SUB_PREWIND: u64 = 2;
const SUB_NATURAL_AIR: u64 = 4;

// Rider fields the tests place by offset.
#[cfg(test)]
const TIME_SCALE: u32 = 0x300;
/// 1.0 once the jump button was up, 0.0 while a new press may start a jump.
#[cfg(test)]
const JUMP_REARM: u32 = 0x360;
#[cfg(test)]
const OWNER: u32 = 0x77c;

// Fields of the rider's owner the tests place by offset.
/// The first word of the wipeout state: 0 on the ground, else in the air.
#[cfg(test)]
const OWNER_WIPEOUT_AIRBORNE: u32 = 0x30;
#[cfg(test)]
const OWNER_MAIN_STATE: u32 = 0xde0;
#[cfg(test)]
const SPIN_ANGLE: u32 = 0x50;

/// The handplant part's `_vb$6cRider` word (read with `vbase`: typed once the handler adopts it).
const HANDPLANT_RIDER: u32 = 0xa0;

// Constants below gp.
const TIME_SCALE_STEP_GP: u32 = 0x795c;
/// The angle that stands for a centred stick (1e30).
const STICK_CENTRED_GP: u32 = 0x7308;

/// Run `body` on `object` (the whole register `a0`).
fn adapt(c: &mut Cpu, object: u64, body: impl FnOnce(&mut Cpu, u64) -> R<u64>) {
    answer(c, |c| body(c, object));
}

/// Leave the current main state and enter `state`. The enter handler gets the
/// state that was current after the exit handler ran.
fn set_main_state(c: &mut Cpu, owner: u64, state: u64) -> R<u64> {
    let at = owner as u32;
    call(c, EXIT_MAIN_STATE, &[(A0, owner), (A1, state)])?;
    let old = with_rider_handler_state(c, at.wrapping_add(RIDER_HANDLER_STATE), |s| {
        let old = sx(s.motion_state as u32);
        s.motion_state = state as i32;
        old
    });
    call(c, ENTER_MAIN_STATE, &[(A0, owner), (A1, old)])
}

fn rider_base_set_main_state(c: &mut Cpu) {
    let state = arg64(c, 1);
    adapt(c, arg64(c, 0), |c, owner| set_main_state(c, owner, state));
}

/// Start a jump on a fresh press or when a cheat input forces it, cancelling a
/// board press first. Otherwise mark the jump button as up. Returns whether
/// the jump started. The cheat detector runs before the rearm value is read.
fn try_enter_prewind(c: &mut Cpu, rider: u64, jump: u64, cheat: u64) -> R<u64> {
    let at = rider as u32;
    if cheat != 0 {
        let owner = read_rider(c, at, |r| r.rider_handler);
        let cheat_fx = owner.wrapping_add(CHEAT_FX);
        let detector = sx(cheat_fx);
        c.lend_at(&[cheat_fx], |c| {
            call(c, RECORD_CHEAT_CODE_INPUT, &[(A0, detector), (A1, 1)])
        })?;
    }
    let rearm = FpuF32::from_f32(read_rider(c, at, |r| r.jump_held_sec));
    let fresh = rearm.eq_s(FpuF32::ZERO) && jump != 0;
    if !fresh && cheat == 0 {
        with_rider(c, at, |r| r.jump_held_sec = FpuF32::ONE.to_f32());
        return Ok(0);
    }
    let sub_state = call(c, GET_SUB_STATE, &[(A0, rider)])?;
    c.g[V1][0] = SUB_BOARD_PRESS;
    if sub_state == SUB_BOARD_PRESS {
        let owner = read_rider(c, at, |r| r.rider_handler);
        let press_at = owner.wrapping_add(BOARD_PRESS_CONTROL);
        let press = sx(press_at);
        c.lend_at(&[press_at], |c| call(c, BOARD_PRESS_CANCEL, &[(A0, press)]))?;
    }
    call(c, SET_SUB_STATE, &[(A0, rider), (A1, SUB_PREWIND)])?;
    Ok(1)
}

fn rider_try_enter_prewind(c: &mut Cpu) {
    let (jump, cheat) = (arg64(c, 1), arg64(c, 2));
    adapt(c, arg64(c, 0), |c, rider| {
        try_enter_prewind(c, rider, jump, cheat)
    });
}

/// The step `x` (a per-60-Hz-tick amount) as the amount of one tick at the
/// game's rate (`x` itself at 60).
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

/// Move the time scale of the rider's animation towards `target` by at most
/// one step; the new scale.
fn set_anim_time_scale(c: &mut Cpu, gp: u32, rider: u32, target: FpuF32) -> FpuF32 {
    let step = FpuF32(c.bus.read32(gp.wrapping_sub(TIME_SCALE_STEP_GP)));
    let step = rate_step_60(c, step);
    let current = FpuF32::from_f32(read_rider(c, rider, |r| r.time_scale));
    let scale = if (target + step).lt(current) {
        current - step
    } else if current.lt(target - step) {
        current + step
    } else {
        target
    };
    with_rider(c, rider, |r| r.time_scale = scale.to_f32());
    scale
}

/// The new scale stays in `f12`, which callers pass on to their next call.
fn rider_set_anim_time_scale(c: &mut Cpu) {
    let scale = set_anim_time_scale(c, c.g[GP][0] as u32, arg(c, 0), farg(c, 0));
    c.f[12] = scale.0;
    ret(c);
}

/// Whether the rider rides on the ground or slides on it in a wipeout.
fn is_on_ground(c: &mut Cpu, rider: u64) -> R<u64> {
    if call(c, GET_MAIN_STATE, &[(A0, rider)])? == MAIN_GROUND {
        return Ok(1);
    }
    if call(c, GET_MAIN_STATE, &[(A0, rider)])? != MAIN_WIPEOUT {
        return Ok(0);
    }
    let owner = read_rider(c, rider as u32, |r| r.rider_handler);
    let airborne = read_wipeout_motion(c, owner.wrapping_add(WIPEOUT_MOTION), |m| {
        m.wipeout_motion_state
    }) != 0;
    Ok(!airborne as u64)
}

fn rider_is_on_ground(c: &mut Cpu) {
    adapt(c, arg64(c, 0), is_on_ground);
}

/// Leave the cruise for the natural air sub state once the rider is in the
/// air; whether it did. The sub state's first word is its `_vb$6cRider` word
/// (`vbase`), read again after the state call as the old body does.
fn check_airborne(c: &mut Cpu, sub: u64) -> R<u64> {
    let sub = sub as u32;
    let rider = sx(vbase(c, sub));
    if call(c, GET_MAIN_STATE, &[(A0, rider)])? != MAIN_AIR {
        return Ok(0);
    }
    let rider = sx(vbase(c, sub));
    let args = [(A0, rider), (A1, SUB_NATURAL_AIR), (V0, 0), (V1, MAIN_AIR)];
    call(c, SET_SUB_STATE, &args)?;
    Ok(1)
}

fn rider_cruise_sub_check_airborne(c: &mut Cpu) {
    adapt(c, arg64(c, 0), check_airborne);
}

/// The stick angle for the spin display, 0 while the stick is centred, and
/// whether it is centred. The flag is stored before the angle is read again.
fn get_hud_angle(c: &mut Cpu, gp: u32, sub: u32, centred_out: u32) -> (bool, FpuF32) {
    let mark = FpuF32(c.bus.read32(gp.wrapping_sub(STICK_CENTRED_GP)));
    let angle =
        |c: &mut Cpu| read_spin_control(c, sub, |s| FpuF32::from_f32(s.flip_spin_input_ang));
    let centred = angle(c).eq_s(mark);
    c.bus.write32(centred_out, centred as u32);
    let shown = if centred { FpuF32::ZERO } else { angle(c) };
    (centred, shown)
}

fn rider_spin_sub_get_hud_angle(c: &mut Cpu) {
    let (centred, angle) = get_hud_angle(c, c.g[GP][0] as u32, arg(c, 0), arg(c, 1));
    c.g[V0][0] = centred as u64;
    set_fret(c, angle);
    ret(c);
}

/// Run a wipeout step: the root pose, then the ground or the air part. The
/// root pose may change which one is due.
fn wipeout_step(c: &mut Cpu, state: u64, root_pose: u32, ground: u32, air: u32) -> R<u64> {
    call(c, root_pose, &[(A0, state)])?;
    let airborne = sx(read_wipeout_motion(c, state as u32, |m| m.wipeout_motion_state) as u32);
    let part = if airborne != 0 { air } else { ground };
    call(c, part, &[(A0, state), (V0, airborne)])
}

fn rider_wipeout_state_update(c: &mut Cpu) {
    adapt(c, arg64(c, 0), |c, state| {
        wipeout_step(
            c,
            state,
            WIPEOUT_UPDATE_ROOT_POSE,
            WIPEOUT_UPDATE_GROUND,
            WIPEOUT_UPDATE_AIR,
        )
    });
}

fn rider_wipeout_state_post_update(c: &mut Cpu) {
    adapt(c, arg64(c, 0), |c, state| {
        wipeout_step(
            c,
            state,
            WIPEOUT_POST_UPDATE_ROOT_POSE,
            WIPEOUT_POST_UPDATE_GROUND,
            WIPEOUT_POST_UPDATE_AIR,
        )
    });
}

/// Update the bounds of the rider doing a handplant.
fn handplant_post_update(c: &mut Cpu, state: u64) -> R<u64> {
    let rider = sx(vbase(c, (state as u32).wrapping_add(HANDPLANT_RIDER)));
    call(c, UPDATE_BOUNDS, &[(A0, rider), (A1, 0)])
}

fn rider_handplant_state_post_update(c: &mut Cpu) {
    adapt(c, arg64(c, 0), handplant_post_update);
}

/// The tick rate has no counterpart in the generated code.
#[cfg(test)]
mod rate_tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, fresh};

    const OBJECT: u32 = DATA + 0x1_0000;
    const ONE: u32 = 0x3f80_0000;
    const QUARTER: u32 = 0x3e80_0000;

    /// A step shrinks with the tick length at 120 and 240 Hz,
    /// up and down, to a target one ulp past the band and for the game's own step.
    #[test]
    fn set_anim_time_scale_rate() {
        // 0.25, and the game's own step (0.05 / 60).
        const GAME_STEP: u32 = 0x3a5a_740f;
        let run = |hz: u32, step: u32, current: u32, target: u32| {
            let mut c = fresh();
            tick::set_for_test(&mut c, hz);
            c.bus.write32(GAME_GP - TIME_SCALE_STEP_GP, step);
            c.bus.write32(OBJECT + TIME_SCALE, current);
            c.g[GP][0] = GAME_GP as u64;
            c.g[A0][0] = sx(OBJECT);
            c.f[12] = target;
            rider_set_anim_time_scale(&mut c);
            assert_eq!(c.f[12], c.bus.read32(OBJECT + TIME_SCALE));
            c.f[12]
        };
        // Results from 1.0 towards 2.0 and 0.0, and the game's step from 0.0.
        for (hz, up, down, game_step) in [
            (60, 0x3fa0_0000, 0x3f40_0000, GAME_STEP),
            (120, 0x3f90_0000, 0x3f60_0000, 0x39da_740f),
            (240, 0x3f88_0000, 0x3f70_0000, 0x395a_740f),
        ] {
            assert_eq!(run(hz, QUARTER, ONE, 0x4000_0000), up, "{hz} Hz up");
            assert_eq!(run(hz, QUARTER, ONE, 0), down, "{hz} Hz down");
            assert_eq!(run(hz, QUARTER, ONE, up + 1), up, "{hz} Hz band");
            assert_eq!(run(hz, GAME_STEP, 0, ONE), game_step, "{hz} Hz step");
        }
        // Rates beside 60 are converted like any other.
        for (hz, up) in [(56, 0x3e89_2492), (60, QUARTER), (61, 0x3e7b_cda4)] {
            assert_eq!(run(hz, QUARTER, 0, ONE), up, "{hz} Hz");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fakes, fill};
    use crate::rider_frame::scripted::{ANSWERS, Call, Entry, WORDS, entry_tests, pointer, put};
    use ssx3_ee_rt::cpu::reg::A2;
    use ssx3_game_base::vbase::VbPtr;

    /// The rider, its owner or the state object under test.
    const OBJECT: u32 = DATA + 0x1_0000;
    const OBJECT_WORDS: u32 = 0xe00 / 4;
    const OTHER_OWNER: u32 = DATA + 0x2_0000;
    const LAST_OWNER: u32 = DATA + 0x2_1000;
    /// What a leaf's fixture expects, checked on both sides.
    const EXPECTED: u32 = DATA + 0x3_0000;
    const FLOAT_RESULT: u32 = DATA + 0x3_0010;
    const CENTRED: u32 = DATA + 0x3_0020;
    const SIGN: u32 = 0x8000_0000;

    /// The object, half of the time in a register with a dirty upper half.
    fn object(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, OBJECT, OBJECT_WORDS);
        c.g[A0][0] = pointer(r, OBJECT);
    }

    fn word(seed: u32) -> u32 {
        WORDS[seed as usize % 4]
    }

    /// The exit handler replaces the current state. Some enter handlers replace
    /// the new one, which shows that it was stored before the call, and some
    /// have no result.
    fn main_state(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const STATES: [u64; 4] = [0, 5, 0xffff_ffff_8000_0000, 0x1_0000_0002];
        const AFTER_EXIT: [u32; 5] = [0, 1, 5, SIGN, u32::MAX];
        object(c, r);
        c.g[A1][0] = STATES[seed as usize % 4];
        let field = OBJECT + OWNER_MAIN_STATE;
        let mut enter = Call::new(ENTER_MAIN_STATE).quiet_if(seed >= 40);
        if seed / 20 == 1 {
            enter = enter.writes(field, 0x5555_aaaa);
        }
        vec![
            Call::new(EXIT_MAIN_STATE).writes(field, AFTER_EXIT[seed as usize / 4 % 5]),
            enter,
        ]
    }

    /// Every rearm value against both flags, whose high halves alone also count
    /// as set. The cheat call replaces the rearm value and the sub state call
    /// the owner. The inner objects of both owners lie past the sign bit.
    fn prewind(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const FLAGS: [u64; 3] = [0, 1, 1 << 32];
        // Both zeros and a denormal are zero, the smallest normal is not.
        const REARMS: [(u32, bool); 5] = [
            (0, true),
            (SIGN, true),
            (1, true),
            (0x0080_0000, false),
            (0x7fc0_0000, false),
        ];
        const SUB_STATES: [u64; 4] = [SUB_BOARD_PRESS, 0, SUB_PREWIND, 0x1_0000_0001];
        object(c, r);
        let mut i = seed as usize;
        let mut pick = |n: usize| {
            let k = i % n;
            i /= n;
            k
        };
        let cheat = FLAGS[pick(3)];
        let jump = FLAGS[pick(3)];
        let (rearm, zero) = REARMS[pick(5)];
        let sub_state = SUB_STATES[pick(4)];
        c.g[A1][0] = jump;
        c.g[A2][0] = cheat;
        put(c, OBJECT + OWNER, 0x7fff_f800);
        let mut calls = vec![];
        if cheat == 0 {
            put(c, OBJECT + JUMP_REARM, rearm);
        } else {
            put(c, OBJECT + JUMP_REARM, if zero { FpuF32::ONE.0 } else { 0 });
            calls.push(Call::new(RECORD_CHEAT_CODE_INPUT).writes(OBJECT + JUMP_REARM, rearm));
        }
        if cheat != 0 || (zero && jump != 0) {
            calls.push(
                Call::new(GET_SUB_STATE)
                    .answers(sub_state)
                    .writes(OBJECT + OWNER, 0x7fff_ff00),
            );
            if sub_state == SUB_BOARD_PRESS {
                calls.push(Call::new(BOARD_PRESS_CANCEL));
            }
            calls.push(Call::new(SET_SUB_STATE).answers(ANSWERS[seed as usize % 4]));
        }
        calls
    }

    /// The second state call replaces the owner by one with the opposite flag.
    fn on_ground(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const FIRST: [u64; 3] = [MAIN_GROUND, 1 << 32, 3];
        const SECOND: [u64; 4] = [MAIN_WIPEOUT, 0x1_0000_0002, 1, u64::MAX];
        object(c, r);
        let first = FIRST[seed as usize % 3];
        let second = SECOND[seed as usize / 3 % 4];
        let airborne = [0, 1, SIGN][seed as usize / 12 % 3];
        put(c, OBJECT + OWNER, OTHER_OWNER);
        put(
            c,
            OTHER_OWNER + OWNER_WIPEOUT_AIRBORNE,
            (airborne == 0) as u32,
        );
        put(c, LAST_OWNER + OWNER_WIPEOUT_AIRBORNE, airborne);
        let mut calls = vec![Call::new(GET_MAIN_STATE).answers(first)];
        if first != MAIN_GROUND {
            calls.push(
                Call::new(GET_MAIN_STATE)
                    .answers(second)
                    .writes(OBJECT + OWNER, LAST_OWNER),
            );
        }
        calls
    }

    /// The state call replaces the rider that the sub state change gets. About
    /// half the seeds make the `_vb$6cRider` word a live typed word with wrong
    /// bytes behind it instead; the call then leaves it alone (the scripted
    /// write is raw, and the game never changes the word after the handler
    /// adopts it).
    fn airborne(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        const STATES: [u64; 5] = [MAIN_AIR, 0, 2, 0x1_0000_0001, u64::MAX];
        object(c, r);
        put(c, OBJECT, word(seed));
        let state = STATES[seed as usize % 5];
        let stale = r.next_u32() % 2 == 1;
        let mut first = Call::new(GET_MAIN_STATE).answers(state);
        if stale {
            adopt_stale::<VbPtr>(c, OBJECT);
        } else {
            first = first.writes(OBJECT, 0x9000_0010);
        }
        let mut calls = vec![first];
        if state == MAIN_AIR {
            calls.push(Call::new(SET_SUB_STATE));
        }
        calls
    }

    /// The root pose flips between the ground and the air part.
    fn wipeout(c: &mut Cpu, r: &mut Rng, seed: u32, targets: [u32; 3]) -> Vec<Call> {
        let [root_pose, ground, air] = targets;
        object(c, r);
        let airborne = word(seed);
        put(c, OBJECT, (airborne == 0) as u32);
        vec![
            Call::new(root_pose).writes(OBJECT, airborne),
            Call::new(if airborne == 0 { ground } else { air }).quiet_if(seed >= 4),
        ]
    }

    /// About half the seeds make the `_vb$6cRider` word a live typed word with
    /// wrong bytes behind it.
    fn handplant(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        object(c, r);
        put(c, OBJECT + HANDPLANT_RIDER, word(seed));
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, OBJECT + HANDPLANT_RIDER);
        }
        vec![Call::new(UPDATE_BOUNDS).quiet_if(seed >= 4)]
    }

    entry_tests! {
        set_main_state_boundary set_main_state_unwinds
            0x0011_12b8 s00 f_001112b8__generated rider_base_set_main_state 60 main_state;
        try_enter_prewind_boundary try_enter_prewind_unwinds
            0x0011_62c8 s00 f_001162c8__generated rider_try_enter_prewind 180 prewind;
        is_on_ground_boundary is_on_ground_unwinds
            0x0012_31a8 s00 f_001231a8__generated rider_is_on_ground 36 on_ground;
        check_airborne_boundary check_airborne_unwinds
            0x0013_1cc0 s00 f_00131cc0__generated rider_cruise_sub_check_airborne 20 airborne;
        wipeout_update_boundary wipeout_update_unwinds
            0x0013_6e98 s01 f_00136e98__generated rider_wipeout_state_update 8
            |c, r, seed| wipeout(
                c,
                r,
                seed,
                [WIPEOUT_UPDATE_ROOT_POSE, WIPEOUT_UPDATE_GROUND, WIPEOUT_UPDATE_AIR],
            );
        wipeout_post_update_boundary wipeout_post_update_unwinds
            0x0013_6ee0 s01 f_00136ee0__generated rider_wipeout_state_post_update 8
            |c, r, seed| wipeout(
                c,
                r,
                seed,
                [
                    WIPEOUT_POST_UPDATE_ROOT_POSE,
                    WIPEOUT_POST_UPDATE_GROUND,
                    WIPEOUT_POST_UPDATE_AIR,
                ],
            );
        handplant_post_update_boundary handplant_post_update_unwinds
            0x0013_9528 s01 f_00139528__generated rider_handplant_state_post_update 8 handplant;
    }

    const ONE: u32 = 0x3f80_0000;
    const QUARTER: u32 = 0x3e80_0000;

    /// Current scale, target and result for a step of 0.25: the target one ulp
    /// below, at and above each end of the band, then zeros, a denormal and
    /// patterns that are ordinary large numbers on the PS2.
    const TIME_SCALES: [(u32, u32, u32); 12] = [
        (ONE, 0x3f3f_ffff, 0x3f40_0000),
        (ONE, 0x3f40_0000, 0x3f40_0000),
        (ONE, 0x3f40_0001, 0x3f40_0001),
        (ONE, 0x3f9f_ffff, 0x3f9f_ffff),
        (ONE, 0x3fa0_0000, 0x3fa0_0000),
        (ONE, 0x3fa0_0001, 0x3fa0_0000),
        (QUARTER, SIGN, SIGN),
        (0, 1, 1),
        (ONE, 0x7f80_0000, 0x3fa0_0000),
        (ONE, 0x7fc0_0001, 0x3fa0_0000),
        (ONE, 0xff80_0000, 0x3f40_0000),
        // On the lower end only after rounding: a step up would miss the target.
        (0xbe80_8000, 0xba80_0001, 0xba80_0001),
    ];

    /// The table, then edge floats in all three inputs, without an expected result.
    fn time_scale(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        object(c, r);
        let known = TIME_SCALES.get(seed as usize);
        let (current, target, result) = match known {
            Some(&row) => row,
            None => (r.edge_f32(), r.edge_f32(), 0),
        };
        let step = known.map_or_else(|| r.edge_f32(), |_| QUARTER);
        put(c, GAME_GP - TIME_SCALE_STEP_GP, step);
        put(c, OBJECT + TIME_SCALE, current);
        c.f[12] = target;
        put(c, EXPECTED, known.is_some() as u32);
        put(c, EXPECTED + 4, result);
        vec![]
    }

    fn check_time_scale(c: &mut Cpu) {
        let stored = c.bus.read32(OBJECT + TIME_SCALE);
        assert_eq!(c.f[12], stored);
        if c.bus.read32(EXPECTED) != 0 {
            assert_eq!(stored, c.bus.read32(EXPECTED + 4));
        }
    }

    #[test]
    fn set_anim_time_scale_boundary() {
        Entry {
            address: 0x0012_0090,
            old: |c| {
                ssx3_game_base::difftest::fakes::deleted_body(c);
                check_time_scale(c);
            },
            typed: |c| {
                rider_set_anim_time_scale(c);
                check_time_scale(c);
            },
            seeds: 80,
            fixture: time_scale,
            map: fakes::kernel_map,
        }
        .boundary();
    }

    /// Mark, angle and whether they count as equal: one ulp either side, both
    /// signs, and zeros, a denormal and large patterns as marks.
    const ANGLES: [(u32, u32, bool); 11] = [
        (0x7149_f2ca, 0x7149_f2ca, true),
        (0x7149_f2ca, 0x7149_f2c9, false),
        (0x7149_f2ca, 0x7149_f2cb, false),
        (0x7149_f2ca, 0x7149_f2ca | SIGN, false),
        (0x7149_f2ca, 0, false),
        (0, SIGN, true),
        (0, 1, true),
        (0, 0x0080_0000, false),
        (0x7f80_0000, 0x7f80_0000, true),
        (0x7f80_0000, 0x7f80_0001, false),
        (0x7fc0_0001, 0x7fc0_0001, true),
    ];

    /// The second half stores the flag over the angle, which is then read as 0.
    fn hud_angle(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<Call> {
        let (mark, angle, centred) = ANGLES[seed as usize % ANGLES.len()];
        let aliased = seed as usize >= ANGLES.len();
        object(c, r);
        put(c, GAME_GP - STICK_CENTRED_GP, mark);
        put(c, OBJECT + SPIN_ANGLE, angle);
        let out = if aliased {
            OBJECT + SPIN_ANGLE
        } else {
            CENTRED
        };
        c.g[A1][0] = sx(out);
        put(c, EXPECTED, centred as u32);
        put(c, EXPECTED + 4, if centred || aliased { 0 } else { angle });
        vec![]
    }

    fn check_hud_angle(c: &mut Cpu) {
        assert_eq!(c.g[V0][0], c.bus.read32(EXPECTED) as u64);
        assert_eq!(c.f[0], c.bus.read32(EXPECTED + 4));
        c.bus.write32(FLOAT_RESULT, c.f[0]);
    }

    #[test]
    fn get_hud_angle_boundary() {
        Entry {
            address: 0x0013_60c8,
            old: |c| {
                ssx3_game_base::difftest::fakes::deleted_body(c);
                check_hud_angle(c);
            },
            typed: |c| {
                rider_spin_sub_get_hud_angle(c);
                check_hud_angle(c);
            },
            seeds: 22,
            fixture: hud_angle,
            map: fakes::kernel_map,
        }
        .boundary();
    }
}
