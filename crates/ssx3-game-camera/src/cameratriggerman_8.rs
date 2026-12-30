//! `src/camera/trigger/cameratriggerman.cpp` (`doTriggerAction`) and `src/seg/seg_6D428.cpp`
//! (the trigger file reader), native (cluster n32, list
//! `list-n32-camera-cameratriggerman-8`): the camera trigger action dispatch, the trigger
//! reader and its volume / bound-object / action steps.
//!
//! The rider, action and trigger objects stay in guest RAM where the register-level code still
//! reads them, through named offsets: an action is `{ Type (+0x0), vptr (+0x4), child (+0x8),
//! BlendTime (+0xc) }`; a trigger is `{ word0 (+0x0), word1 (+0x4), Volume (+0x8), EnterAction
//! (+0xc), ExitAction (+0x10) }`. The trigger reader's trigger slot (`*trigger`) is re-read
//! before every step, as the old bodies do, because a callee can repoint it. The dispatch chain
//! `SSXApp -> Game -> GameViewMan -> GameCamera -> ChaseCamController` is read through named
//! offsets; the rider's `viewIndex` is a sign-extended word.
//!
//! Calls into code that is still register-level (the serializer read, the trigger's volume /
//! action / bound-object steps, the action and spline readers, and
//! `ChaseCamController_switchCamera_Volume` at 0x162060) stay `gcall`s by address so the call
//! logs match the old bodies'. The volume and bound-object steps forward the cookie lane the
//! old bodies pass along even though their callees ignore it. Every status and result keeps
//! the whole 64-bit `v0` the old bodies compare and return, including the action dispatch's
//! invalid-type leftovers (`1` for a negative type, `2` for any other unhandled type).
//!
//! Floats: the blend rate (`1.0 / BlendTime * 1/60`, or `1.0` when `BlendTime == 0`) goes
//! through [`FpuF32`] in the old FPU order (`c.eq.s`, `div.s` from `1.0`, `mul.s` with the
//! `.lit4` word) and the three `.lit4` constants are read from guest memory where the old
//! bodies read them (`gp - 0x6444` bounded, `gp - 0x6448` spline, `gp - 0x6440` switch). The
//! switch-type table is a Rust table in the old body's order (its old jump table at 0x45bf80 is
//! only read by the register-level oracle).
//!
//! Not reproduced on purpose: cycle charges, stack frames and callee-saved spills, and the
//! stale `a3`/`t` register lanes the old bodies leave for callees that do not read them.
//! Kernel services: none.

use crate::abi::set_reg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{GameCamera, GameModule, read_rider};
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Serialize_ReadU32_2(void** cursor, u32* out)` (`get_uint`).
const GET_UINT: u32 = 0x002d_2558;
/// `CameraTriggerMan_ReadTriggerVolume(cursor, out, cookie)` (`readVolume`).
const READ_TRIGGER_VOLUME: u32 = 0x0016_c4c8;
/// `CameraTriggerMan_ReadTriggerAction(cursor, action_out, cookie)` (`readAction`).
const READ_TRIGGER_ACTION: u32 = 0x0016_c518;
/// `CameraTriggerMan_ReadBoundObjAction(cursor, out, cookie)` (`readBoundObj`).
const READ_BOUND_OBJ_ACTION: u32 = 0x0016_c4f0;
/// `CameraTrigger_ReadSphereTrigger(cursor, out)` (`get_camvolume`).
const GET_CAMVOLUME: u32 = 0x0017_2e18;
/// `CameraTrigger_ReadBoundObj(cursor, out)` (`get_camboundobj`).
const GET_CAMBOUNDOBJ: u32 = 0x0017_1690;
/// `CameraTrigger_ReadAction(cursor, action_out, cookie)` (`get_camaction`).
const GET_CAMACTION: u32 = 0x0017_12b0;
/// `CameraTrigger_ReadSpline(cursor, out)` (`get_camspline`).
const GET_CAMSPLINE: u32 = 0x0017_1d58;
/// `ChaseCamController_switchCamera_Volume(controller, mode, action)` (0x162060; the blend
/// rate is in `f12`, which this callee forwards to `ChaseCamController_SetAlgorithm`).
const SWITCH_CAMERA_VOLUME: u32 = 0x0016_2060;

// --- Guest data. ------------------------------------------------------------------------------

/// The `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;

/// `SSXApp`'s slot (`gp - 0x848`), `SSXApp->Game` and `Game->ViewMan`.
const SSX_APP: u32 = GP_BASE - 0x848;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_CAMERAS: u32 = 0x84;

// `GameViewMan`: the `GameCamera*` array at +0x4; a `GameCamera`'s chase controller at +0xa8.
#[cfg(test)]
const VIEW_CAMERAS: u32 = 0x4;
#[cfg(test)]
const CAMERA_CHASE: u32 = 0xa8;

// `cCTAction` and its derived actions (`Type` is at +0x0).
const ACTION_SWITCH_TYPE: u32 = 0x8;
/// `cCTActionBoundedCam::BoundObj` and `cCTActionSpline::Spline` both live at +0x8.
const ACTION_CHILD: u32 = 0x8;
const ACTION_BLEND_TIME: u32 = 0xc;

// Trigger fields (`tCameraTrigger`) written/read by the reader's steps.
const TRIGGER_VOLUME: u32 = 0x8;
const TRIGGER_ENTER_ACTION: u32 = 0xc;
const TRIGGER_EXIT_ACTION: u32 = 0x10;

/// The `.lit4` words of the blend-rate multiplier (`1/60`), one per action kind.
const LIT_BOUNDED_RATE: u32 = 0x6444;
const LIT_SPLINE_RATE: u32 = 0x6448;
const LIT_SWITCH_RATE: u32 = 0x6440;

/// `eCamAlgoType` values the action dispatch passes to `switchCamera_Volume`.
const CAMERA_ALGORITHM_CHASE_MID: u32 = 0;
const CAMERA_ALGORITHM_TRIGGER_BOUNDED: u32 = 91;
const CAMERA_ALGORITHM_TRIGGER_SPLINE: u32 = 92;

/// `eCTSwitchType` (0..75) mapped to `eCamAlgoType`, in the old body's jump-table order:
/// mostly the same-name algorithm one higher; Mid/Custom/unknown go to CHASE_MID; Matrix is
/// 41; Relative (34..41) are one lower (33..40); Preferred is 76; from ARA1 (44) on they are
/// two lower.
const SWITCH_MODES: [u32; 76] = [
    0, 2, 1, 4, 7, 5, 6, 3, 8, 10, 9, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 29, 30, 31, 32, 41, 33, 34, 35, 36, 37, 38, 39, 40, 76, 0, 42, 43, 44, 45, 46, 47,
    48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71,
    72, 73,
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Call a register-level callee with `a0..` and keep its whole 64-bit `v0`.
fn call_v0(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

/// A `.lit4` float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// The old FPU blend rate: `1.0` when `BlendTime` compares equal to zero, else
/// `(1.0 / BlendTime) * lit4` in that instruction order.
fn blend_rate(c: &mut Cpu, blend_bits: u32, lit_off: u32) -> FpuF32 {
    let blend = FpuF32(blend_bits);
    if blend.eq_s(FpuF32::ZERO) {
        FpuF32::ONE
    } else {
        FpuF32::ONE.div(blend) * lit(c, lit_off)
    }
}

fn switch_mode(switch_type: u32) -> u32 {
    if switch_type >= SWITCH_MODES.len() as u32 {
        CAMERA_ALGORITHM_CHASE_MID
    } else {
        SWITCH_MODES[switch_type as usize]
    }
}

// --- CameraTrigger_ApplyAction (0x0016e1d8). --------------------------------------------------

/// `void doTriggerAction(cCTAction* action, cRider* rider)` (0x0016e1d8): look up the rider's
/// chase controller and switch it to the action's camera. Type 0 (switch cam) maps
/// `SwitchType` to an algorithm mode and passes `a2 = 0`; type 1 (bounded cam) and type 2
/// (spline) pass the action pointer and modes 91 / 92. Returns the callee's whole `v0`, or
/// the old invalid-type leftover (`1` for a negative type, `2` for any other unhandled type).
pub fn camera_trigger_apply_action(c: &mut Cpu, action: u32, rider: u32) -> R<u64> {
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let view_index = read_rider(c, rider, |r| r.view_index) as u32;
    // An index past the two cameras reads the neighbouring word, as the raw word did.
    let camera = view_camera(c, view_man, view_index);
    let chase = c.read_object::<GameCamera, _>(camera, |g| g.chase_controller);

    let action_type = c.lw(action);
    match action_type {
        0 => {
            let blend_time = rd32(c, action.wrapping_add(ACTION_BLEND_TIME));
            let rate = blend_rate(c, blend_time, LIT_SWITCH_RATE);
            let switch_type = rd32(c, action.wrapping_add(ACTION_SWITCH_TYPE));
            let mode = switch_mode(switch_type);
            c.f[12] = rate.0;
            call_v0(c, SWITCH_CAMERA_VOLUME, &[chase, mode, 0])
        }
        1 => {
            let blend_time = rd32(c, action.wrapping_add(ACTION_BLEND_TIME));
            let rate = blend_rate(c, blend_time, LIT_BOUNDED_RATE);
            c.f[12] = rate.0;
            call_v0(
                c,
                SWITCH_CAMERA_VOLUME,
                &[chase, CAMERA_ALGORITHM_TRIGGER_BOUNDED, action],
            )
        }
        2 => {
            let blend_time = rd32(c, action.wrapping_add(ACTION_BLEND_TIME));
            let rate = blend_rate(c, blend_time, LIT_SPLINE_RATE);
            c.f[12] = rate.0;
            call_v0(
                c,
                SWITCH_CAMERA_VOLUME,
                &[chase, CAMERA_ALGORITHM_TRIGGER_SPLINE, action],
            )
        }
        _ => Ok(if (action_type as i64) < 2 { 1u64 } else { 2u64 }),
    }
}

// --- CameraTriggerMan_ReadTrigger (0x0016c428). -----------------------------------------------

/// `int CameraTriggerMan_ReadTrigger(void* buffer, void** trigger, int cookie)` (0x16c428):
/// read two uints into the trigger's first two words, then its volume (`+0x8`) and, while
/// each step returns 0, its enter (`+0xc`) and exit (`+0x10`) actions. The trigger pointer
/// slot `*trigger` is re-read before every step. Returns the first non-zero step result (the
/// whole 64-bit `v0`), or 0 from the last action read.
pub fn camera_trigger_man_read_trigger(
    c: &mut Cpu,
    buffer: u32,
    trigger: u32,
    cookie: u32,
) -> R<u64> {
    let target = rd32(c, trigger);
    call_v0(c, GET_UINT, &[buffer, target])?;
    let target = rd32(c, trigger).wrapping_add(4);
    call_v0(c, GET_UINT, &[buffer, target])?;
    let target = rd32(c, trigger).wrapping_add(TRIGGER_VOLUME);
    let status = call_v0(c, READ_TRIGGER_VOLUME, &[buffer, target, cookie])?;
    if status != 0 {
        return Ok(status);
    }
    let target = rd32(c, trigger).wrapping_add(TRIGGER_ENTER_ACTION);
    let status = call_v0(c, READ_TRIGGER_ACTION, &[buffer, target, cookie])?;
    if status != 0 {
        return Ok(status);
    }
    let target = rd32(c, trigger).wrapping_add(TRIGGER_EXIT_ACTION);
    call_v0(c, READ_TRIGGER_ACTION, &[buffer, target, cookie])
}

// --- CameraTriggerMan_ReadTriggerVolume (0x0016c4c8). ------------------------------------------

/// `int CameraTriggerMan_ReadTriggerVolume(void* reader, void** out, int cookie)` (0x16c4c8):
/// read the trigger's volume through `CameraTrigger_ReadSphereTrigger`; returns 0 when the
/// reader reports a volume (any whole-register non-zero `v0`), else 4.
pub fn camera_trigger_man_read_trigger_volume(
    c: &mut Cpu,
    reader: u32,
    out: u32,
    cookie: u32,
) -> R<u64> {
    let found = call_v0(c, GET_CAMVOLUME, &[reader, out, cookie])?;
    Ok(if found != 0 { 0 } else { 4 })
}

// --- CameraTriggerMan_ReadBoundObjAction (0x0016c4f0). ----------------------------------------

/// `int CameraTriggerMan_ReadBoundObjAction(void* reader, void** out, int cookie)` (0x16c4f0):
/// read a bounded action's bound object through `CameraTrigger_ReadBoundObj`; returns 0 when
/// the reader reports one (any whole-register non-zero `v0`), else 5.
pub fn camera_trigger_man_read_bound_obj_action(
    c: &mut Cpu,
    reader: u32,
    out: u32,
    cookie: u32,
) -> R<u64> {
    let found = call_v0(c, GET_CAMBOUNDOBJ, &[reader, out, cookie])?;
    Ok(if found != 0 { 0 } else { 5 })
}

// --- CameraTriggerMan_ReadTriggerAction (0x0016c518). -----------------------------------------

/// `int CameraTriggerMan_ReadTriggerAction(void* cursor, cCTAction** action_out, int cookie)`
/// (0x16c518): read an action through `CameraTrigger_ReadAction`; when it returns 0, return 6.
/// Otherwise re-read `*action_out` and dispatch on its type: 1 reads the bound object at
/// `action + 0x8` through `ReadBoundObjAction` and returns that result; 2 reads the spline at
/// `action + 0x8` through `CameraTrigger_ReadSpline` and returns 0; any other type returns 0.
pub fn camera_trigger_man_read_trigger_action(
    c: &mut Cpu,
    cursor: u32,
    action_out: u32,
    cookie: u32,
) -> R<u64> {
    let loaded = call_v0(c, GET_CAMACTION, &[cursor, action_out, cookie])?;
    if loaded == 0 {
        return Ok(6);
    }
    let action = rd32(c, action_out);
    let action_type = c.lw(action);
    if action_type == 1 {
        let out = action.wrapping_add(ACTION_CHILD);
        return call_v0(c, READ_BOUND_OBJ_ACTION, &[cursor, out, cookie]);
    }
    if action_type == 2 {
        let out = action.wrapping_add(ACTION_CHILD);
        call_v0(c, GET_CAMSPLINE, &[cursor, out])?;
        return Ok(0);
    }
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_trigger_apply_action(c: &mut Cpu) {
    adapt(c, e_camera_trigger_apply_action)
}

fn e_camera_trigger_apply_action(c: &mut Cpu, a: &Args) -> Done {
    let action = a.w(0);
    let rider = a.w(1);
    Ok(Out::raw(camera_trigger_apply_action(c, action, rider)?))
}

fn a_camera_trigger_man_read_trigger(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_read_trigger)
}

fn e_camera_trigger_man_read_trigger(c: &mut Cpu, a: &Args) -> Done {
    let buffer = a.w(0);
    let trigger = a.w(1);
    let cookie = a.w(2);
    Ok(Out::raw(camera_trigger_man_read_trigger(
        c, buffer, trigger, cookie,
    )?))
}

fn a_camera_trigger_man_read_trigger_volume(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_read_trigger_volume)
}

fn e_camera_trigger_man_read_trigger_volume(c: &mut Cpu, a: &Args) -> Done {
    let reader = a.w(0);
    let out = a.w(1);
    let cookie = a.w(2);
    Ok(Out::raw(camera_trigger_man_read_trigger_volume(
        c, reader, out, cookie,
    )?))
}

fn a_camera_trigger_man_read_bound_obj_action(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_read_bound_obj_action)
}

fn e_camera_trigger_man_read_bound_obj_action(c: &mut Cpu, a: &Args) -> Done {
    let reader = a.w(0);
    let out = a.w(1);
    let cookie = a.w(2);
    Ok(Out::raw(camera_trigger_man_read_bound_obj_action(
        c, reader, out, cookie,
    )?))
}

fn a_camera_trigger_man_read_trigger_action(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_read_trigger_action)
}

fn e_camera_trigger_man_read_trigger_action(c: &mut Cpu, a: &Args) -> Done {
    let cursor = a.w(0);
    let action_out = a.w(1);
    let cookie = a.w(2);
    Ok(Out::raw(camera_trigger_man_read_trigger_action(
        c, cursor, action_out, cookie,
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTriggerMan_ReadTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_read_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_read_trigger)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let buffer = x0;
        let trigger = x1;
        let cookie = x2;
        let r = camera_trigger_man_read_trigger(c, buffer, trigger, cookie);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTrigger_ApplyAction called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_apply_action(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016e1d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_apply_action)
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
        let action = x0;
        let rider = x1;
        let r = camera_trigger_apply_action(c, action, rider);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_e1d8,
        a_camera_trigger_apply_action,
        "CameraTrigger_ApplyAction",
    ),
    (
        0x0016_c428,
        a_camera_trigger_man_read_trigger,
        "CameraTriggerMan_ReadTrigger",
    ),
    (
        0x0016_c4c8,
        a_camera_trigger_man_read_trigger_volume,
        "CameraTriggerMan_ReadTriggerVolume",
    ),
    (
        0x0016_c4f0,
        a_camera_trigger_man_read_bound_obj_action,
        "CameraTriggerMan_ReadBoundObjAction",
    ),
    (
        0x0016_c518,
        a_camera_trigger_man_read_trigger_action,
        "CameraTriggerMan_ReadTriggerAction",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;

    // The offsets of typed fields, to fill the block.
    const RIDER_VIEW_INDEX: u32 = 0x870;

    const SEEDS: u32 = 128;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_8`).
    const GATE: u32 = DATA + 0x48e0;
    const MAGIC: u32 = 0x5e32_001f;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;

    /// Fake controls and 64-bit answer mailboxes, all inside the private fixture range.
    const CTRL: u32 = FIX + 0x3f000;
    const CTRL_UNWIND: u32 = CTRL;
    const CTRL_UNWIND_N: u32 = CTRL + 4;
    const CTRL_UNWIND_V: u32 = CTRL + 8;
    const CTRL_MUTATE: u32 = CTRL + 0x10;
    const CTRL_TRIG_SLOT: u32 = CTRL + 0x14;
    const CTRL_ALT_TRIG: u32 = CTRL + 0x18;
    const CTRL_NEW_ACTION: u32 = CTRL + 0x1c;
    const CTRL_GU_CALLS: u32 = CTRL + 0x20;
    const CTRL_RV_CALLS: u32 = CTRL + 0x24;
    const CTRL_RA_CALLS: u32 = CTRL + 0x28;
    const CTRL_CV_CALLS: u32 = CTRL + 0x2c;
    const CTRL_CB_CALLS: u32 = CTRL + 0x30;
    const CTRL_CA_CALLS: u32 = CTRL + 0x34;
    const CTRL_RB_CALLS: u32 = CTRL + 0x38;
    const CTRL_GS_CALLS: u32 = CTRL + 0x3c;
    const CTRL_SW_CALLS: u32 = CTRL + 0x40;
    const CTRL_VOLUME_ANSWER: u32 = CTRL + 0x48;
    const CTRL_ACTION_ANSWER0: u32 = CTRL + 0x50;
    const CTRL_ACTION_ANSWER1: u32 = CTRL + 0x58;
    const CTRL_CAMVOLUME_ANSWER: u32 = CTRL + 0x60;
    const CTRL_CAMBOUND_ANSWER: u32 = CTRL + 0x68;
    const CTRL_CAMACTION_ANSWER: u32 = CTRL + 0x70;
    const CTRL_BOUND_ANSWER: u32 = CTRL + 0x78;
    const CTRL_SPLINE_ANSWER: u32 = CTRL + 0x80;
    const CTRL_SWITCH_ANSWER: u32 = CTRL + 0x88;

    /// The old dispatch's `.rodata` jump table (`eCTSwitchType` -> case address), which the
    /// register-level oracle reads; the fixture writes it into RAM for the old side.
    const SWITCH_TABLE: u32 = 0x0045_bf80;
    const SWITCH_TABLE_WORDS: [u32; 76] = [
        0x0016e540, 0x0016e338, 0x0016e340, 0x0016e328, 0x0016e348, 0x0016e350, 0x0016e358,
        0x0016e330, 0x0016e360, 0x0016e370, 0x0016e368, 0x0016e378, 0x0016e380, 0x0016e388,
        0x0016e390, 0x0016e398, 0x0016e3a0, 0x0016e3a8, 0x0016e3b0, 0x0016e3b8, 0x0016e3c0,
        0x0016e3c8, 0x0016e3d0, 0x0016e3d8, 0x0016e3e0, 0x0016e3e8, 0x0016e3f0, 0x0016e3f8,
        0x0016e400, 0x0016e408, 0x0016e410, 0x0016e418, 0x0016e420, 0x0016e428, 0x0016e430,
        0x0016e430, 0x0016e430, 0x0016e430, 0x0016e430, 0x0016e430, 0x0016e430, 0x0016e430,
        0x0016e538, 0x0016e540, 0x0016e438, 0x0016e440, 0x0016e448, 0x0016e450, 0x0016e458,
        0x0016e460, 0x0016e468, 0x0016e470, 0x0016e478, 0x0016e480, 0x0016e488, 0x0016e490,
        0x0016e498, 0x0016e4a0, 0x0016e4a8, 0x0016e4b0, 0x0016e4b8, 0x0016e4c0, 0x0016e4c8,
        0x0016e4d0, 0x0016e4d8, 0x0016e4e0, 0x0016e4e8, 0x0016e4f0, 0x0016e4f8, 0x0016e500,
        0x0016e508, 0x0016e510, 0x0016e518, 0x0016e520, 0x0016e528, 0x0016e530,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_raw(c: &mut Cpu, a: usize, v: u64) {
        c.g[a][0] = v;
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    store_v0!(apply_typed, a_camera_trigger_apply_action);
    store_v0!(read_trigger_typed, a_camera_trigger_man_read_trigger);
    store_v0!(read_volume_typed, a_camera_trigger_man_read_trigger_volume);
    store_v0!(read_bound_typed, a_camera_trigger_man_read_bound_obj_action);
    store_v0!(read_action_typed, a_camera_trigger_man_read_trigger_action);

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n.wrapping_add(1));
        n
    }

    fn maybe_unwind(c: &mut Cpu, target: u32, n: u32) -> bool {
        let unwind = c.bus.read32(CTRL_UNWIND);
        let which = c.bus.read32(CTRL_UNWIND_N);
        if unwind == target && which == n {
            let v = c.bus.read64(CTRL_UNWIND_V);
            c.g[V0][0] = v;
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    /// Repoint the trigger slot at `CTRL_ALT_TRIG` (a guest callee changing `*trigger`).
    fn mutate_trigger(c: &mut Cpu) {
        let slot = c.bus.read32(CTRL_TRIG_SLOT);
        if slot != 0 {
            let alt = c.bus.read32(CTRL_ALT_TRIG);
            c.bus.write32(slot, alt);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_uint s09 OVERRIDE_002D2558 f_002d2558__generated |c| {
            let n = next_call(c, CTRL_GU_CALLS);
            let out = c.g[A1][0] as u32;
            if out != 0 {
                c.bus.write32(out, 0x1111_0000u32.wrapping_add(n));
            }
            if n == 0 && c.bus.read32(CTRL_MUTATE) == 1 {
                mutate_trigger(c);
            }
            if maybe_unwind(c, GET_UINT, n) {
                return;
            }
            answer64(c, 4);
        };
        fake_read_volume s02 OVERRIDE_0016C4C8 f_0016c4c8__generated |c| {
            let n = next_call(c, CTRL_RV_CALLS);
            if n == 0 && c.bus.read32(CTRL_MUTATE) == 2 {
                mutate_trigger(c);
            }
            if maybe_unwind(c, READ_TRIGGER_VOLUME, n) {
                return;
            }
            let v = c.bus.read64(CTRL_VOLUME_ANSWER);
            answer64(c, v);
        };
        fake_read_action s02 OVERRIDE_0016C518 f_0016c518__generated |c| {
            let n = next_call(c, CTRL_RA_CALLS);
            if n == 0 && c.bus.read32(CTRL_MUTATE) == 3 {
                mutate_trigger(c);
            }
            if maybe_unwind(c, READ_TRIGGER_ACTION, n) {
                return;
            }
            let at = if n == 0 {
                CTRL_ACTION_ANSWER0
            } else {
                CTRL_ACTION_ANSWER1
            };
            let v = c.bus.read64(at);
            answer64(c, v);
        };
        fake_get_camvolume s02 OVERRIDE_00172E18 f_00172e18__generated |c| {
            let n = next_call(c, CTRL_CV_CALLS);
            if maybe_unwind(c, GET_CAMVOLUME, n) {
                return;
            }
            let v = c.bus.read64(CTRL_CAMVOLUME_ANSWER);
            answer64(c, v);
        };
        fake_get_camboundobj s02 OVERRIDE_00171690 f_00171690__generated |c| {
            let n = next_call(c, CTRL_CB_CALLS);
            if maybe_unwind(c, GET_CAMBOUNDOBJ, n) {
                return;
            }
            let v = c.bus.read64(CTRL_CAMBOUND_ANSWER);
            answer64(c, v);
        };
        fake_get_camaction s02 OVERRIDE_001712B0 f_001712b0__generated |c| {
            let n = next_call(c, CTRL_CA_CALLS);
            let slot = c.g[A1][0] as u32;
            let newp = c.bus.read32(CTRL_NEW_ACTION);
            if slot != 0 && newp != 0 {
                c.bus.write32(slot, newp);
            }
            if maybe_unwind(c, GET_CAMACTION, n) {
                return;
            }
            let v = c.bus.read64(CTRL_CAMACTION_ANSWER);
            answer64(c, v);
        };
        fake_read_bound_action s02 OVERRIDE_0016C4F0 f_0016c4f0__generated |c| {
            let n = next_call(c, CTRL_RB_CALLS);
            if maybe_unwind(c, READ_BOUND_OBJ_ACTION, n) {
                return;
            }
            let v = c.bus.read64(CTRL_BOUND_ANSWER);
            answer64(c, v);
        };
        fake_get_camspline s02 OVERRIDE_00171D58 f_00171d58__generated |c| {
            let n = next_call(c, CTRL_GS_CALLS);
            if maybe_unwind(c, GET_CAMSPLINE, n) {
                return;
            }
            let v = c.bus.read64(CTRL_SPLINE_ANSWER);
            answer64(c, v);
        };
        fake_switch_camera s01 OVERRIDE_00162060 f_00162060__generated |c| {
            let n = next_call(c, CTRL_SW_CALLS);
            if maybe_unwind(c, SWITCH_CAMERA_VOLUME, n) {
                return;
            }
            let v = c.bus.read64(CTRL_SWITCH_ANSWER);
            answer64(c, v);
        };
    }

    /// Boundary run: a scrambled machine at `entry` with the fakes gated on, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CameraTrigger_ApplyAction. ------------------------------------------------------------

    fn blend_bits(seed: u32, r: &mut Rng) -> u32 {
        if seed % 7 == 0 {
            r.edge_f32()
        } else {
            const BLENDS: [u32; 10] = [
                0x0000_0000,
                0x8000_0000,
                0x3f80_0000,
                0x3f00_0000,
                0x4000_0000,
                0xbf00_0000,
                0x3c88_8889,
                0x4270_0000,
                0x0000_0001,
                0x3e80_0000,
            ];
            BLENDS[((seed / 4) as usize) % BLENDS.len()]
        }
    }

    /// Reached: type 0 with every switch type 0..75 and out-of-range values (0x4c, 0xffff,
    /// 0x7fffffff, 0x80000000, 0xffffffff), types 1 and 2, and invalid types (3, 4, 5, 0x100,
    /// 0x7fffffff, 0x80000000, 0xffffffff) whose leftover `v0` is 2 (positive) or 1 (negative);
    /// zero, -0, normal, denormal and edge blend times (the cut and divide/multiply arms);
    /// the three `.lit4` constants real and varied; view indices 0, 1, -1 and a shifting-out
    /// 0x40000000; whole 64-bit callee answers including non-canonical high words; unwind at
    /// `switchCamera_Volume` on each of the three call paths. Not reached: null action/rider
    /// pointers (not valid game calls).
    #[test]
    fn camera_trigger_apply_action_boundary() {
        const APP: u32 = FIX + 0x2000;
        const GAME: u32 = FIX + 0x2100;
        const VIEWMAN: u32 = FIX + 0x2200;
        const CAM0: u32 = FIX + 0x2300;
        const CAM1: u32 = FIX + 0x2400;
        const CAMNEG: u32 = FIX + 0x2480;
        const CHASE0: u32 = FIX + 0x2500;
        const CHASE1: u32 = FIX + 0x2600;
        const CHASENEG: u32 = FIX + 0x2680;
        const RIDER: u32 = FIX + 0x1_0000;
        const ACTION: u32 = FIX + 0x2800;
        const APPLY_SEEDS: u32 = 1024;
        run(apply_typed, 0x0016_e1d8, APPLY_SEEDS, &|c, r, seed| {
            for (i, w) in SWITCH_TABLE_WORDS.iter().enumerate() {
                put32(c, SWITCH_TABLE + 4 * i as u32, *w);
            }
            if seed % 11 == 0 {
                put32(c, GP_BASE.wrapping_sub(LIT_BOUNDED_RATE), 0x3e00_0000);
                put32(c, GP_BASE.wrapping_sub(LIT_SPLINE_RATE), 0x3f00_0000);
                put32(c, GP_BASE.wrapping_sub(LIT_SWITCH_RATE), 0x4000_0000);
            } else {
                for off in [LIT_BOUNDED_RATE, LIT_SPLINE_RATE, LIT_SWITCH_RATE] {
                    put32(c, GP_BASE.wrapping_sub(off), 0x3c88_8889);
                }
            }

            put32(c, SSX_APP, APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_CAMERAS, VIEWMAN);
            put32(c, VIEWMAN + 0, CAMNEG);
            put32(c, VIEWMAN + VIEW_CAMERAS, CAM0);
            put32(c, VIEWMAN + VIEW_CAMERAS + 4, CAM1);
            put32(c, CAM0 + CAMERA_CHASE, CHASE0);
            put32(c, CAM1 + CAMERA_CHASE, CHASE1);
            put32(c, CAMNEG + CAMERA_CHASE, CHASENEG);
            let idx = [0u32, 1, 0xffff_ffff, 0x4000_0000][((seed / 4) % 4) as usize];
            put32(c, RIDER + RIDER_VIEW_INDEX, idx);
            hold_live::<Rider>(c, RIDER);

            fill(c, r, ACTION, 0x10);
            let kind = seed % 4;
            let blend = blend_bits(seed, r);
            let action_type = match kind {
                0 => {
                    let mut st = seed / 4;
                    st = match st {
                        76 => 0xffff_ffff,
                        77 => 0x8000_0000,
                        78 => 0x7fff_ffff,
                        79 => 0x0000_004c,
                        _ => st,
                    };
                    put32(c, ACTION + ACTION_SWITCH_TYPE, st);
                    0u32
                }
                1 => 1u32,
                2 => 2u32,
                _ => [3u32, 4, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 0x100]
                    [((seed / 4) % 7) as usize],
            };
            put32(c, ACTION, action_type);
            put32(c, ACTION + ACTION_BLEND_TIME, blend);

            const ANSWERS: [u64; 5] = [
                0,
                0x1_0000_0000,
                0xdead_beef_cafe_babe,
                0xffff_ffff_ffff_ffff,
                2,
            ];
            put64(c, CTRL_SWITCH_ANSWER, ANSWERS[((seed / 4) % 5) as usize]);
            put32(c, CTRL_SW_CALLS, 0);
            let unwind = if kind < 3 && (seed / 4) % 16 == 15 {
                SWITCH_CAMERA_VOLUME
            } else {
                0
            };
            put32(c, CTRL_UNWIND, unwind);
            put32(c, CTRL_UNWIND_N, 0);
            put64(c, CTRL_UNWIND_V, 0x0123_4567_89ab_cdefu64 ^ seed as u64);

            put_raw(c, A0, sx(ACTION));
            put_raw(c, A1, sx(RIDER));
            // Half the seeds: the view manager is a live typed object with wrong bytes
            // behind it (index -1 reads its `num_players` word).
            if (seed / 16) % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, VIEWMAN);
            }
        });
    }

    // --- CameraTriggerMan_ReadTrigger. ---------------------------------------------------------

    /// Reached: the two `get_uint` reads into the trigger's first two words; the trigger slot
    /// repointed after the first `get_uint`, after `readVolume` and after the first
    /// `readAction` (later steps re-read `*trigger`); `readVolume` non-zero (early return),
    /// zero then first `readAction` non-zero (early return), and both actions read with final
    /// 0 and non-zero results; statuses with non-canonical high words and negatives (whole
    /// `v0` checks and returns); cookie 0, 7 and -1; unwind at the first and second `get_uint`,
    /// `readVolume`, and the first and second `readAction`. Not reached: none.
    #[test]
    fn camera_trigger_man_read_trigger_boundary() {
        const BUFFER: u32 = FIX + 0x1000;
        const SLOT: u32 = FIX + 0x1100;
        const TRIG0: u32 = FIX + 0x1200;
        const TRIG1: u32 = FIX + 0x1300;
        run(read_trigger_typed, 0x0016_c428, SEEDS, &|c, _r, seed| {
            put32(c, SLOT, TRIG0);
            put32(c, CTRL_TRIG_SLOT, SLOT);
            put32(c, CTRL_ALT_TRIG, TRIG1);
            for at in [CTRL_GU_CALLS, CTRL_RV_CALLS, CTRL_RA_CALLS] {
                put32(c, at, 0);
            }
            let mutation = seed % 4;
            let flow = (seed / 4) % 4;
            let nonzero = [
                1u64,
                4,
                0x1_0000_0000,
                0xffff_ffff_ffff_ffff,
                0x0123_4567_89ab_cdef,
            ][((seed / 8) % 5) as usize];
            let (vol, act0, act1) = match flow {
                0 => (nonzero, 0u64, 0u64),
                1 => (0, nonzero, 0),
                2 => (0, 0, 0),
                _ => (0, 0, nonzero),
            };
            let special = seed % 16 == 15;
            let (vol, act0, act1, target, n) = if special {
                let which = (seed / 16) % 5;
                let (target, n) = match which {
                    0 => (GET_UINT, 0),
                    1 => (GET_UINT, 1),
                    2 => (READ_TRIGGER_VOLUME, 0),
                    3 => (READ_TRIGGER_ACTION, 0),
                    _ => (READ_TRIGGER_ACTION, 1),
                };
                (0u64, 0u64, 12u64, target, n)
            } else {
                (vol, act0, act1, 0, 0)
            };
            put32(c, CTRL_MUTATE, mutation);
            put64(c, CTRL_VOLUME_ANSWER, vol);
            put64(c, CTRL_ACTION_ANSWER0, act0);
            put64(c, CTRL_ACTION_ANSWER1, act1);
            put32(c, CTRL_UNWIND, target);
            put32(c, CTRL_UNWIND_N, n);
            put64(c, CTRL_UNWIND_V, 0x0102_0304_0506_0708u64 ^ seed as u64);
            let cookie = [7u32, 0, 0xffff_ffff][((seed / 32) % 3) as usize];
            put_raw(c, A0, sx(BUFFER));
            put_raw(c, A1, sx(SLOT));
            put_raw(c, A2, sx(cookie));
        });
    }

    // --- CameraTriggerMan_ReadTriggerVolume. ---------------------------------------------------

    /// Reached: `CameraTrigger_ReadSphereTrigger` reporting zero (returns 4) and non-zero
    /// (returns 0), including a non-canonical high-word-only result and -1; cookie 0, 7 and
    /// -1; unwind at the volume reader. Not reached: none.
    #[test]
    fn camera_trigger_man_read_trigger_volume_boundary() {
        const READER: u32 = FIX + 0x1000;
        const OUT: u32 = FIX + 0x1100;
        const ANSWERS: [u64; 6] = [
            0,
            1,
            0xffff_ffff_ffff_ffff,
            0x1_0000_0000,
            0x8000_0000_0000_0000,
            7,
        ];
        run(read_volume_typed, 0x0016_c4c8, SEEDS, &|c, _r, seed| {
            put32(c, CTRL_CV_CALLS, 0);
            put64(
                c,
                CTRL_CAMVOLUME_ANSWER,
                ANSWERS[(seed as usize) % ANSWERS.len()],
            );
            put32(
                c,
                CTRL_UNWIND,
                if seed % 16 == 15 { GET_CAMVOLUME } else { 0 },
            );
            put32(c, CTRL_UNWIND_N, 0);
            put64(c, CTRL_UNWIND_V, 0x0123_4567_89ab_cdefu64 ^ seed as u64);
            let cookie = [0u32, 7, 0xffff_ffff][((seed / 16) % 3) as usize];
            put_raw(c, A0, sx(READER));
            put_raw(c, A1, sx(OUT));
            put_raw(c, A2, sx(cookie));
        });
    }

    // --- CameraTriggerMan_ReadBoundObjAction. --------------------------------------------------

    /// Reached: `CameraTrigger_ReadBoundObj` reporting zero (returns 5) and non-zero
    /// (returns 0), including a non-canonical high-word-only result and -1; cookie 0, 7 and
    /// -1; unwind at the bound-object reader. Not reached: none.
    #[test]
    fn camera_trigger_man_read_bound_obj_action_boundary() {
        const READER: u32 = FIX + 0x1000;
        const OUT: u32 = FIX + 0x1100;
        const ANSWERS: [u64; 6] = [
            0,
            1,
            0xffff_ffff_ffff_ffff,
            0x1_0000_0000,
            0x8000_0000_0000_0000,
            7,
        ];
        run(read_bound_typed, 0x0016_c4f0, SEEDS, &|c, _r, seed| {
            put32(c, CTRL_CB_CALLS, 0);
            put64(
                c,
                CTRL_CAMBOUND_ANSWER,
                ANSWERS[(seed as usize) % ANSWERS.len()],
            );
            put32(
                c,
                CTRL_UNWIND,
                if seed % 16 == 15 { GET_CAMBOUNDOBJ } else { 0 },
            );
            put32(c, CTRL_UNWIND_N, 0);
            put64(c, CTRL_UNWIND_V, 0x0123_4567_89ab_cdefu64 ^ seed as u64);
            let cookie = [0u32, 7, 0xffff_ffff][((seed / 16) % 3) as usize];
            put_raw(c, A0, sx(READER));
            put_raw(c, A1, sx(OUT));
            put_raw(c, A2, sx(cookie));
        });
    }

    // --- CameraTriggerMan_ReadTriggerAction. ---------------------------------------------------

    /// Reached: `get_camaction` returning zero (returns 6) and non-zero including a
    /// high-word-only result; `*action_out` repointed by `get_camaction` (the action is
    /// re-read from the slot); action type 1 (bound object read, returning its whole result
    /// including non-canonical values), type 2 (spline read, returns 0), and other/negative
    /// types (returns 0); cookie 0, 7 and -1; unwind at each of the three callees. Not
    /// reached: none.
    #[test]
    fn camera_trigger_man_read_trigger_action_boundary() {
        const CURSOR: u32 = FIX + 0x1000;
        const SLOT: u32 = FIX + 0x1100;
        const ACT0: u32 = FIX + 0x1200;
        const ACT1: u32 = FIX + 0x1300;
        run(read_action_typed, 0x0016_c518, SEEDS, &|c, r, seed| {
            put32(c, SLOT, ACT0);
            put32(c, ACT0, 3);
            put32(c, ACT1 + 8, r.next_u32());
            put32(c, CTRL_NEW_ACTION, ACT1);
            for at in [CTRL_CA_CALLS, CTRL_RB_CALLS, CTRL_GS_CALLS] {
                put32(c, at, 0);
            }

            let ca = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 4,
                3 => 0x1_0000_0000,
                4 => 0xffff_ffff_ffff_ffff,
                _ => 2,
            };
            let bound = [0u64, 5, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][((seed / 6) % 4) as usize];
            let action_type =
                [0u32, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000][((seed / 4) % 7) as usize];
            let unwind_target = match seed % 24 {
                20 => GET_CAMACTION,
                21 => READ_BOUND_OBJ_ACTION,
                22 => GET_CAMSPLINE,
                _ => 0,
            };
            let (ca, action_type) = match unwind_target {
                GET_CAMACTION => (if ca == 0 { 1 } else { ca }, action_type),
                READ_BOUND_OBJ_ACTION => (if ca == 0 { 1 } else { ca }, 1),
                GET_CAMSPLINE => (if ca == 0 { 1 } else { ca }, 2),
                _ => (ca, action_type),
            };
            put32(c, ACT1, action_type);
            put64(c, CTRL_CAMACTION_ANSWER, ca);
            put64(c, CTRL_BOUND_ANSWER, bound);
            put64(c, CTRL_SPLINE_ANSWER, 0x7777);
            put32(c, CTRL_UNWIND, unwind_target);
            put32(c, CTRL_UNWIND_N, 0);
            put64(c, CTRL_UNWIND_V, 0x0123_4567_89ab_cdefu64 ^ seed as u64);
            let cookie = [7u32, 0, 0xffff_ffff][((seed / 32) % 3) as usize];
            put_raw(c, A0, sx(CURSOR));
            put_raw(c, A1, sx(SLOT));
            put_raw(c, A2, sx(cookie));
        });
    }
}
