//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-5`): the scripted camera object (`ScriptObjCam`: bound
//! test, the two forwarding slots, activate and deactivate), the rider and audio script objects
//! (constructors, activate/deactivate, accept-command and the rider-slot match), the view object
//! (`ScriptViewObj`: update, binding and camera slots, transition, reset, accept-command) and the
//! script database constructor.
//!
//! Typed state (issue #407, `ssx3_game_base::script_engine`, `inseq_state`): the old names say
//! something else than the class. `ScriptObjCam_*` is `cScriptObjCamera` (a typed
//! [`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera): `+0x10` the camera
//! manager, `+0x14` the entity camera, `+0x18` the weight, `+0x7c` the view index),
//! `ScriptViewObj_*` is `cScriptObjCameraManager` (a typed [`ScriptObjCamMgr`]),
//! `ScriptAudioObj_*` is `cScriptObjEvent` (a typed [`ScriptObjEvent`], adopted by its
//! constructor here), `ScriptEngine_ScriptDbCtor` is the `cBXScriptEngine` constructor (the
//! typed engine's database words). The "message" of the accept-command functions
//! (`IsMatchingEntity`) is a typed `cScriptPlayerEntity`; its `mpOwner` is read through it. What
//! stays guest: the cScriptObject headers (`+0x8` the use count, `+0xc` the vptr) and the
//! cScriptEntity parts (`+0x8` `mpEntity`) of every object, the camera manager's focus box
//! (`+0x100`: FocusMan keeps its address), the rider script object (`cScriptObjRider`, part of
//! the rider), the transition, the setup info and the script data the getters return.
//!
//! The world chain the cam and view objects walk is `world = *(gp - 0x848)`, `race =
//! world->+0x84`, the race's view manager and its `PlayerCamera[view]`. A camera's script
//! state is its script controller (`+0x18` the "attached" flag), its chase controller (the
//! script-state cleanup argument) and its controller (called through its gcc 2.9x vtable
//! `{ i16 delta; i16; u32 fn }`).
//!
//! Calls into code that is still register-level (including the functions of this crate that
//! call each other) are `gcall`s by address, so the call logs match the old bodies'. A virtual
//! call whose compiled caller leaves `a1` holding the object passes it on where the callee may
//! read it. The identity matrix (`0x4ff1a0`, 64 bytes) is copied with plain word moves (the old
//! bodies used `lqc2`/`sqc2`; the VU0 registers they left behind are scratch), the view's
//! position vector with an aligned four-word move (`lq`/`sq` ignore the low address bits).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the scratch values the old bodies left in registers (and `v0` of the void
//! functions).

/// `ScriptEngine_GetInstance()`.
#[cfg(test)]
const GET_INSTANCE: u32 = 0x0027_d2e8;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::read_script_player_entity;
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::script_engine::{
    ScriptObjCamMgr, ScriptObjEvent, adopt_obj_event, read_cam_mgr, read_script_obj_camera,
    script_engine, with_cam_mgr, with_obj_event, with_script_engine, with_script_obj_camera,
};
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(off as u32))
}

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptEngine_BindingHasProcess(engine, binding id, process)`.
#[cfg(test)]
const BINDING_HAS_PROCESS: u32 = 0x0027_d2c8;
/// `ScriptObj_Activate(obj)` / `ScriptObj_Deactivate(obj)`.
#[cfg(test)]
const SCRIPT_OBJ_ACTIVATE: u32 = 0x0028_3430;
#[cfg(test)]
const SCRIPT_OBJ_DEACTIVATE: u32 = 0x0028_3440;
/// `ScriptObjCam_BuildMatrixFromScript(cam, anim)`.
#[cfg(test)]
const CAM_BUILD_MATRIX: u32 = 0x0027_d970;
/// `Rider_AttachScriptObject(controller, cam)` / `Rider_RemoveScriptObject(controller, cam)`.
#[cfg(test)]
const RIDER_ADD_SCRIPT_OBJECT: u32 = 0x0016_9190;
#[cfg(test)]
const RIDER_REMOVE_SCRIPT_OBJECT: u32 = 0x0016_92d8;
/// `Rider_SetScriptState(rider, state)` / `Rider_ScriptCleanup(arg)`.
#[cfg(test)]
const RIDER_SET_SCRIPT_STATE: u32 = 0x0015_dfd8;
#[cfg(test)]
const RIDER_SCRIPT_CLEANUP: u32 = 0x0016_2170;
/// `ScriptBinding_ctor(self)` / `ScriptObj_ctor(obj, kind)`.
#[cfg(test)]
const SCRIPT_BINDING_CTOR: u32 = 0x0028_2f60;
#[cfg(test)]
const SCRIPT_OBJ_CTOR: u32 = 0x0028_3200;
/// `Rider_IsLoaded(rider)` / `Rider_GetCharacter(rider)`.
#[cfg(test)]
const RIDER_IS_LOADED: u32 = 0x0011_d640;
#[cfg(test)]
const RIDER_GET_CHARACTER: u32 = 0x0012_3128;
/// `ScriptRider_GetParams(msg)`.
#[cfg(test)]
const SCRIPT_RIDER_GET_PARAMS: u32 = 0x0027_c958;
/// `RiderScriptObj_MatchesRiderSlot(self, rider, id, a3)`.
#[cfg(test)]
const RIDER_MATCHES_SLOT: u32 = 0x0028_0560;
/// `ScriptEngine_GetTargetObject(engine, index, a3)`.
#[cfg(test)]
const GET_TARGET_OBJECT: u32 = 0x0027_9f18;
/// `ScriptData_GetInfo(handle)` / `ScriptEngine_FindSoundBank(engine, id)`.
#[cfg(test)]
const SCRIPT_DATA_GET_INFO: u32 = 0x0027_c070;
#[cfg(test)]
const FIND_SOUND_BANK: u32 = 0x0027_9ef8;
/// `ScriptViewObj_BindCamSlot(view, slot, a2)`.
#[cfg(test)]
const VIEW_BIND_CAM_SLOT: u32 = 0x0028_1ac8;
/// `ScriptObjCam_SetOwner(cam, view)`.
#[cfg(test)]
const CAM_SET_OWNER: u32 = 0x0027_d680;
/// `cTransitionMan_StopTransition(transition, -1, 9, f12..f15 = 0)` /
/// `cTransitionMan_ScriptSetOwner(transition, owner)`.
#[cfg(test)]
const TRANSITION_STOP: u32 = 0x0028_2db0;
#[cfg(test)]
const TRANSITION_SET_OWNER: u32 = 0x0028_2da8;
/// `ScriptEngine_GetInstanceScript(engine, player)`: the player's setup info.
#[cfg(test)]
const GET_INSTANCE_SCRIPT: u32 = 0x0027_a668;
/// `ScriptEngine_ObjTableCtor(self)` / `ScriptEngine_ResetProcessTable(self)`.
#[cfg(test)]
const OBJ_TABLE_CTOR: u32 = 0x0027_cdd0;
#[cfg(test)]
const RESET_PROCESS_TABLE: u32 = 0x0028_28b8;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp`-relative globals: the world, a float constant of the view reset and the script database
/// pointer.
const GP_WORLD: i32 = -0x848;
const GP_VIEW_RESET_FLOAT: i32 = -0x4788;
const GP_SCRIPT_DB: i32 = 0x3f8;
/// World to race, race to the view manager (`GameModule::view_man`, `+0x84` both).
const WORLD_RACE: u32 = 0x84;
/// A camera's script controller: the attached flag (`+0x18`).
const CONTROLLER_ATTACHED: u32 = 0x18;
/// A camera's controller: the vtable (`+0x14`; slot 4 is called at the end of a script camera's
/// deactivate).
const RIDER_OBJ_VTABLE: u32 = 0x14;
const RIDER_OBJ_SLOT: u32 = 4;

/// The identity matrix (`D_004FF1A0`, 64 bytes).
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
/// The character table (`0x481bb0`, one word per character: the team mask).
const CHARACTER_TABLE: u32 = 0x0048_1bb0;

/// A cScriptObject: the use count (`mInUse`, `+0x8`), the vtable (`+0xc`); the camera
/// manager's forwarding slots (2 and 3).
const O_IN_USE: u32 = 0x8;
const O_VTABLE: u32 = 0xc;
const O_SLOT_STOP: u32 = 2;
const O_SLOT_START: u32 = 3;
/// A cScriptEntity: the database id (`mDBID`, `+0x4`; generic entity code, guest).
const ENTITY_DB_ID: u32 = 0x4;

/// The rider script object: the vtable (`+0x0`, slot 6 gives the rider), the vtable of the
/// second class (`+0x18`), two words (`+0x1c`, `+0x20`), the matrix (`+0x30`), the offsets
/// (`+0x70`, `+0x74`, `+0x78`) and its embedded script object (`+0xc`).
const RS_VTABLE: u32 = 0x0;
const RS_OBJ: u32 = 0xc;
const RS_VTABLE2: u32 = 0x18;
const RS_WORD_1C: u32 = 0x1c;
const RS_WORD_20: u32 = 0x20;
const RS_MATRIX: u32 = 0x30;
const RS_OFFSET: u32 = 0x70;
const RS_VTABLE_VALUE: u32 = 0x0048_1fd8;
const RS_VTABLE2_VALUE: u32 = 0x0048_2018;
/// The rider script object's slot 6 (give the rider).
const RS_SLOT_RIDER: u32 = 6;
/// The command the rider object accepts.
const RS_COMMAND: u32 = 5;
/// A rider's script parameters (the actor header): the slot id byte (`+0x0`), the team mask
/// halfword (`+0x2`).
const PARAMS_ID: u32 = 0x0;
const PARAMS_MASK: u32 = 0x2;

/// The event object (`cScriptObjEvent`): vtables (`+0x0`, `+0x18`), the cScriptEntity's
/// `mpEntity` (`+0x8`, a typed `cScriptPlayerEntity`) and the embedded script object (`+0xc`).
const AU_VTABLE: u32 = 0x0;
const AU_ENTITY: u32 = 0x8;
const AU_OBJ: u32 = 0xc;
const AU_VTABLE2: u32 = 0x18;
const AU_VTABLE_VALUE: u32 = 0x0048_2260;
const AU_VTABLE2_VALUE: u32 = 0x0048_2298;
/// The command the audio object accepts.
const AU_COMMAND: u32 = 7;
/// A script data info record: the sound bank id (`+0x1c`).
const INFO_BANK_ID: u32 = 0x1c;

/// The camera manager: the bindings (`+0x10`, then `+0x8 + i * 0x14`), the cScriptEntity's
/// `mpEntity` (`+0x18`), the camera objects (`+0xd0`) and the attached-camera table (`+0xdc`,
/// both typed; the offsets index past them).
const V_BINDING0: u32 = 0x10;
const V_BINDING_BASE: u32 = 0x8;
const V_BINDING_SIZE: u32 = 0x14;
const V_ENTITY: u32 = 0x18;
const V_CAM_SLOTS: u32 = 0xd0;
const V_SLOT_TABLE: u32 = 0xdc;
/// The command the view object accepts.
const V_COMMAND: u32 = 4;
/// A transition: its running count (`+0x8`).
const TRANSITION_COUNT: u32 = 0x8;
/// The setup info's view index (`+0xc`).
const SETUP_VIEW_INDEX: u32 = 0xc;

/// The script database: the object table's two vtable words (`+0x2a8`, `+0x2ac`, guest).
const DB_VTABLE: u32 = 0x2a8;
const DB_VTABLE2: u32 = 0x2ac;
const DB_VTABLE_VALUE: u32 = 0x0048_24b8;
const DB_VTABLE2_VALUE: u32 = 0x0048_2450;

// --- Helpers. ----------------------------------------------------------------------------------

/// Slot `slot` of the vtable at `obj + vtoff`: `this` for the call (`obj + delta`) and the
/// function.
fn vslot(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(vtoff));
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = rd32(c, at.wrapping_add(4));
    (obj.wrapping_add(delta), f)
}

/// The identity matrix to `dst` (`lqc2` x4, then `sqc2` x4).
fn copy_matrix(c: &mut Cpu, dst: u32) {
    let mut words = [0u32; 16];
    for (i, w) in words.iter_mut().enumerate() {
        *w = rd32(c, IDENTITY_MATRIX + 4 * i as u32);
    }
    for (i, w) in words.iter().enumerate() {
        wr32(c, dst.wrapping_add(4 * i as u32), *w);
    }
}

/// The world's race (`world->+0x84`, 0 for none).
fn world_race(c: &mut Cpu) -> u32 {
    let world = gp_word(c, GP_WORLD);
    rd32(c, world.wrapping_add(WORLD_RACE))
}

/// The camera of view `view`: `PlayerCamera[view]` of the race's view manager (an index past the
/// two cameras reads the neighbouring word, as the raw word did).
fn camera_of(c: &mut Cpu, race: u32, view: u32) -> u32 {
    let views = c.read_object::<GameModule, _>(race, |g| g.view_man);
    view_camera(c, views, view)
}

/// The guest word at `at`, read in a window (the typed object holding it written back first).
fn peek_word(c: &mut Cpu, at: u32) -> u32 {
    c.peek_span(at, 4, |c| rd32(c, at))
}

// --- The scripted camera object. ---------------------------------------------------------------

/// `bool ScriptObjCam_IsBoundToProcess(self, process)` (0x27d790): whether the binding of the
/// camera's entity camera (`mpCameraEntity`; none is false) holds `process`.
pub fn script_obj_cam_is_bound_to_process(c: &mut Cpu, this: u32, process: u32) -> R<u32> {
    let entity = read_script_obj_camera(c, this, |k| k.camera_entity);
    if entity == 0 {
        return Ok(0);
    }
    let instance = crate::ssxscriptengine_4::call_get_instance(c)?;
    let binding = rd32(c, entity.wrapping_add(ENTITY_DB_ID));
    crate::ssxscriptengine_4::call_binding_has_process(c, instance, binding, process)
}

/// Slot `slot` of the camera's manager (`mpCameraManager`), called with the manager as `this`
/// (plus its delta) and as `a1`, as the compiled call leaves it. Gives the callee's result.
fn binding_slot_call(c: &mut Cpu, this: u32, slot: u32) -> R<u32> {
    let manager = read_script_obj_camera(c, this, |k| k.camera_manager);
    let (target, f) = vslot(c, manager, O_VTABLE, slot);
    gcall(c, f, [target, manager])
}

/// `void ScriptObjCam_v02(self)` (0x27d7f0): slot 2 of the manager's vtable (script camera stop).
pub fn script_obj_cam_v02(c: &mut Cpu, this: u32) -> R<u32> {
    binding_slot_call(c, this, O_SLOT_STOP)
}

/// `void ScriptObjCam_v03(self)` (0x27d820): slot 3 of the manager's vtable (script camera
/// start).
pub fn script_obj_cam_v03(c: &mut Cpu, this: u32) -> R<u32> {
    binding_slot_call(c, this, O_SLOT_START)
}

/// `void ScriptObjCam_Activate(self)` (0x27d850, `OnStartObjectUse`): activate the script
/// object; when the world has a race, the weight 1.0, the base transform built from the entity
/// camera, the camera attached to its view's camera and, when that camera's script controller
/// is attached, the camera's script state 3.
pub fn script_obj_cam_activate(c: &mut Cpu, this: u32) -> R<()> {
    crate::bxscriptengine::call_script_obj_activate(c, this)?;
    if world_race(c) == 0 {
        return Ok(());
    }
    let entity = with_script_obj_camera(c, this, |k| {
        k.weight = 1.0;
        k.camera_entity
    });
    crate::ssxscriptengine_6::call_build_matrix(c, this, entity)?;
    let race = world_race(c);
    let view = read_script_obj_camera(c, this, |k| k.view_index) as u32;
    let camera = camera_of(c, race, view);
    let controller = c.read_object::<GameCamera, _>(camera, |k| k.script_controller);
    ssx3_game_camera::scriptcontroller_4::call_script_cam_controller_start_script_camera(
        c, controller, this,
    )?;
    let controller = c.read_object::<GameCamera, _>(camera, |k| k.script_controller);
    if rd32(c, controller.wrapping_add(CONTROLLER_ATTACHED)) != 0 {
        ssx3_game_camera::camera_dispatch::call_set_controller(c, camera, 3)?;
    }
    Ok(())
}

/// `void ScriptObjCam_Deactivate(self)` (0x27d8d8): deactivate the script object; when the world
/// has a race, the weight 0, the camera detached from its view's camera and, when that camera's
/// script controller is no longer attached, the script state 2, the cleanup and slot 4 of its
/// controller's vtable (`a1` carries the controller).
pub fn script_obj_cam_deactivate(c: &mut Cpu, this: u32) -> R<()> {
    crate::bxscriptengine::call_script_obj_deactivate(c, this)?;
    let race = world_race(c);
    if race == 0 {
        return Ok(());
    }
    let view = with_script_obj_camera(c, this, |k| {
        k.weight = 0.0;
        k.view_index
    }) as u32;
    let camera = camera_of(c, race, view);
    let controller = c.read_object::<GameCamera, _>(camera, |k| k.script_controller);
    ssx3_game_camera::scriptcontroller::call_script_cam_controller_stop_script_camera(
        c, controller, this,
    )?;
    let controller = c.read_object::<GameCamera, _>(camera, |k| k.script_controller);
    if rd32(c, controller.wrapping_add(CONTROLLER_ATTACHED)) == 0 {
        ssx3_game_camera::camera_dispatch::call_set_controller(c, camera, 2)?;
        let cleanup = c.read_object::<GameCamera, _>(camera, |k| k.chase_controller);
        ssx3_game_camera::camera::call_chase_cam_reset_to_default(c, cleanup)?;
        let obj = c.read_object::<GameCamera, _>(camera, |k| k.controller);
        let (target, f) = vslot(c, obj, RIDER_OBJ_VTABLE, RIDER_OBJ_SLOT);
        gcall(c, f, [target, obj])?;
    }
    Ok(())
}

// --- The rider script object. ------------------------------------------------------------------

/// `RiderScriptObj* RiderScriptObj_ctor(self)` (0x27f968): the binding and the embedded script
/// object (kind 3), the two vtables, the words cleared, the identity matrix and the offsets
/// cleared. Gives `self`.
pub fn rider_script_obj_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::bxscriptengine::call_binding_ctor(c, this)?;
    crate::bxscriptengine::call_script_obj_ctor(c, this.wrapping_add(RS_OBJ), 3)?;
    wr32(c, this.wrapping_add(RS_VTABLE), RS_VTABLE_VALUE);
    wr32(c, this.wrapping_add(RS_VTABLE2), RS_VTABLE2_VALUE);
    wr32(c, this.wrapping_add(RS_WORD_1C), 0);
    wr32(c, this.wrapping_add(RS_WORD_20), 0);
    copy_matrix(c, this.wrapping_add(RS_MATRIX));
    for k in 0..3 {
        wr32(c, this.wrapping_add(RS_OFFSET + 4 * k), 0);
    }
    Ok(this)
}

/// `void RiderScriptObj_Deactivate(self)` (0x2803f0): deactivate the embedded script object, the
/// identity matrix back, the words and offsets cleared.
pub fn rider_script_obj_deactivate(c: &mut Cpu, this: u32) -> R<()> {
    crate::bxscriptengine::call_script_obj_deactivate(c, this.wrapping_add(RS_OBJ))?;
    copy_matrix(c, this.wrapping_add(RS_MATRIX));
    wr32(c, this.wrapping_add(RS_WORD_20), 0);
    for k in 0..3 {
        wr32(c, this.wrapping_add(RS_OFFSET + 4 * k), 0);
    }
    wr32(c, this.wrapping_add(RS_WORD_1C), 0);
    Ok(())
}

/// `int RiderScriptObj_AcceptCommand(self, entity, type)` (0x280458, `IsMatchingEntity`): type 5
/// only; the object's rider (slot 6) must be loaded, and when the rider's character mask
/// (`table[character]`) meets the actor header's team mask (or the header has none) the slot
/// match decides (`MatchesRiderSlot(self, rider, header id, entity->mpOwner)`); a mask that
/// excludes the rider refuses. 0 otherwise.
pub fn rider_script_obj_accept_command(c: &mut Cpu, this: u32, msg: u32, cmd: u32) -> R<u32> {
    if cmd != RS_COMMAND {
        return Ok(0);
    }
    let (target, f) = vslot(c, this, RS_VTABLE, RS_SLOT_RIDER);
    let rider = gcall(c, f, [target])?;
    if ssx3_game_ai::rider_accessors::call_is_loaded(c, rider)? == 0 {
        return Ok(0);
    }
    let character = ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
    let team = rd32(c, CHARACTER_TABLE.wrapping_add(character << 2));
    let params = crate::ssxscriptengine_7::call_rider_get_params(c, msg)?;
    let mask = c.lh(params.wrapping_add(PARAMS_MASK));
    // The old body masked the sign-extended halfword with the sign-extended word, in 64 bits.
    if mask != 0 && (mask & (team as i32 as i64 as u64)) == 0 {
        return Ok(0);
    }
    let id = c.lb(params.wrapping_add(PARAMS_ID)) as u32;
    let owner = read_script_player_entity(c, msg, |e| e.owner);
    call_rider_matches_slot(c, this, rider, id, owner)
}

/// `bool RiderScriptObj_MatchesRiderSlot(self, rider, id, a3)` (0x280560): true for slot 0; false
/// for an id outside 1..=21; otherwise whether the engine's target object for `id - 1` (with
/// `a3`) is `rider`.
pub fn rider_script_obj_matches_rider_slot(
    c: &mut Cpu,
    _this: u32,
    rider: u32,
    id: u32,
    a3: u32,
) -> R<u32> {
    if id == 0 {
        return Ok(1);
    }
    let id = id as i32;
    if !(0..22).contains(&id) {
        return Ok(0);
    }
    let engine = script_engine(c);
    let target = crate::ssxscriptengine_6::call_get_target_object(c, engine, (id - 1) as u32, a3)?;
    Ok((target == rider) as u32)
}

// --- The event object (old name: audio script object). -----------------------------------------

/// The four sound slots set to "none": handle and id -1, no end sound.
fn clear_sounds(e: &mut ScriptObjEvent) {
    for s in e.sounds.iter_mut() {
        s.sound_id = -1;
        s.sound_handle = -1;
        s.end_sound = 0;
    }
}

/// `ScriptAudioObj* ScriptAudioObj_ctor(self)` (0x2805b8, `cScriptObjEvent`): adopts the event
/// object; the binding and the embedded script object (kind 5), the two vtables, the counts and
/// the sound bank cleared and the four sound slots set to "none". Gives `self`.
pub fn script_audio_obj_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    adopt_obj_event(c, this);
    crate::bxscriptengine::call_binding_ctor(c, this)?;
    crate::bxscriptengine::call_script_obj_ctor(c, this.wrapping_add(AU_OBJ), 5)?;
    wr32(c, this.wrapping_add(AU_VTABLE2), AU_VTABLE2_VALUE);
    wr32(c, this.wrapping_add(AU_VTABLE), AU_VTABLE_VALUE);
    with_obj_event(c, this, |e| {
        e.num_abort_world_scripts = 0;
        e.has_triggered_speech_events = 0;
        e.check_for_stop_on_speech_end = 0;
        e.sound_bank_info = 0;
        clear_sounds(e);
    });
    Ok(this)
}

/// `void ScriptAudioObj_Activate(self)` (0x280730, `OnStartObjectUse`): activate the embedded
/// script object, clear the three counts, resolve the sound bank of the entity's script info
/// (`ScriptData_GetInfo(mpEntity->mpOwner)`) and set the four sound slots to "none".
pub fn script_audio_obj_activate(c: &mut Cpu, this: u32) -> R<()> {
    crate::bxscriptengine::call_script_obj_activate(c, this.wrapping_add(AU_OBJ))?;
    with_obj_event(c, this, |e| {
        e.num_abort_world_scripts = 0;
        e.has_triggered_speech_events = 0;
        e.check_for_stop_on_speech_end = 0;
    });
    let entity = rd32(c, this.wrapping_add(AU_ENTITY));
    let owner = read_script_player_entity(c, entity, |e| e.owner);
    let info = crate::ssxscriptengine_7::call_data_get_info(c, owner)?;
    let bank_id = rd32(c, info.wrapping_add(INFO_BANK_ID));
    let engine = script_engine(c);
    let bank = crate::ssxscriptengine_7::call_find_sound_bank(c, engine, bank_id)?;
    with_obj_event(c, this, |e| {
        e.sound_bank_info = bank;
        clear_sounds(e);
    });
    Ok(())
}

/// `int ScriptAudioObj_AcceptCommand(self, a1, cmd)` (0x2808d8): command 7 only.
pub fn script_audio_obj_accept_command(_c: &mut Cpu, _this: u32, _a1: u32, cmd: u32) -> u32 {
    (cmd == AU_COMMAND) as u32
}

// --- The camera manager (old name: view object). -----------------------------------------------

/// `void ScriptViewObj_Update(self)` (0x281100): while the manager is in use (`mInUse > 0`),
/// copy the position of its view's camera (`PlayerCamera[mViewIndex]`, 16 bytes) to the focus
/// box (`+0x100`, guest), and while it has no entity yet (`mpEntity` 0) bind slot 0
/// (`BindCamSlot(self, 0, 0)`).
pub fn script_view_obj_update(c: &mut Cpu, this: u32) -> R<()> {
    let in_use = rd32(c, this.wrapping_add(O_IN_USE)) as i32;
    if in_use <= 0 {
        return Ok(());
    }
    let race = world_race(c);
    let view = read_cam_mgr(c, this, |m| m.view_index) as u32;
    let entity = rd32(c, this.wrapping_add(V_ENTITY));
    let camera = camera_of(c, race, view);
    // `lq`/`sq`: one aligned quadword.
    let dst = this.wrapping_add(ScriptObjCamMgr::FOCUS_BOX) & !0xf;
    let words = c.read_object::<GameCamera, _>(camera, |k| k.eye);
    for (i, w) in words.iter().enumerate() {
        wr32(c, dst.wrapping_add(4 * i as u32), *w);
    }
    if entity == 0 {
        crate::ssxscriptengine_6::call_bind_cam_slot(c, this, 0, 0)?;
    }
    Ok(())
}

/// `void* ScriptViewObj_GetBinding(self, index)` (0x281170): `this + 0x10` for index 0, else the
/// binding `this + 0x8 + index * 0x14` (the product wraps in 32 bits).
pub fn script_view_obj_get_binding(_c: &mut Cpu, this: u32, index: u32) -> u32 {
    if index == 0 {
        return this.wrapping_add(V_BINDING0);
    }
    this.wrapping_add(
        index
            .wrapping_mul(V_BINDING_SIZE)
            .wrapping_add(V_BINDING_BASE),
    )
}

/// `int ScriptViewObj_AddCam(self, cam)` (0x281190, `AddCameraObject`): put the camera in the
/// first free of the two camera objects and make the manager its owner (`SetOwner(cam, self)`);
/// gives 1, or 0 when both are taken.
pub fn script_view_obj_add_cam(c: &mut Cpu, this: u32, cam: u32) -> R<u32> {
    let added = with_cam_mgr(c, this, |m| {
        match m.camera_objects.iter_mut().find(|k| **k == 0) {
            Some(k) => {
                *k = cam;
                true
            }
            None => false,
        }
    });
    if !added {
        return Ok(0);
    }
    crate::ssxscriptengine_8::call_cam_set_owner(c, cam, this)?;
    Ok(1)
}

/// `int ScriptViewObj_SetTransition(self, obj)` (0x2812e0): with a null `obj` stop the running
/// transition (when its count `+8` is positive: `StopTransition(t, -1, 9, f12..f15 = 0)` and
/// `mInTransition` cleared), release its owner and clear it (1); with an `obj`, refuse (0) while
/// a transition is set, else take it as the transition and make the manager its owner (1).
pub fn script_view_obj_set_transition(c: &mut Cpu, this: u32, obj: u32) -> R<u32> {
    if obj == 0 {
        let mut transition = read_cam_mgr(c, this, |m| m.transition_object);
        let count = rd32(c, transition.wrapping_add(TRANSITION_COUNT)) as i32;
        if count > 0 {
            c.f[12] = 0;
            c.f[13] = 0;
            c.f[14] = 0;
            c.f[15] = 0;
            crate::bxscriptengine::call_stop_transition(c, transition, u32::MAX, 9)?;
            transition = with_cam_mgr(c, this, |m| {
                m.in_transition = 0;
                m.transition_object
            });
        }
        crate::bxscriptengine::call_transition_set_owner(c, transition, 0)?;
        with_cam_mgr(c, this, |m| m.transition_object = 0);
        return Ok(1);
    }
    let taken = with_cam_mgr(c, this, |m| {
        if m.transition_object != 0 {
            return false;
        }
        m.transition_object = obj;
        true
    });
    if !taken {
        return Ok(0);
    }
    crate::bxscriptengine::call_transition_set_owner(c, obj, this)?;
    Ok(1)
}

/// `int ScriptViewObj_AcceptCommand(self, entity, type)` (0x281a00, `IsMatchingEntity`): type 4
/// only; accepted when the setup info of the entity's player (`GetInstanceScript(engine,
/// entity->mpOwner)`) has the manager's view index.
pub fn script_view_obj_accept_command(c: &mut Cpu, this: u32, msg: u32, cmd: u32) -> R<u32> {
    if cmd != V_COMMAND {
        return Ok(0);
    }
    let owner = read_script_player_entity(c, msg, |e| e.owner);
    let engine = script_engine(c);
    let setup = crate::ssxscriptengine_7::call_get_instance_script(c, engine, owner)?;
    let view = rd32(c, setup.wrapping_add(SETUP_VIEW_INDEX));
    let own = read_cam_mgr(c, this, |m| m.view_index) as u32;
    Ok((view == own) as u32)
}

/// `void ScriptViewObj_Reset(self)` (0x281a50, `ResetScriptManagementVars`): both attached-camera
/// entries -1, `mBeatOccurred` 1, `mLastBeatTimeLeft` the float constant at `gp - 0x4788`, the
/// focus box position `(0, 0, 0, 1.0f)` (`+0x100`, an aligned quadword, guest), and
/// `mUseFocusBox`, `mMainCameraIndex`, `mInTransition`, `mCutOnBeat` cleared.
pub fn script_view_obj_reset(c: &mut Cpu, this: u32) {
    let left = gp_word(c, GP_VIEW_RESET_FLOAT);
    with_cam_mgr(c, this, |m| {
        m.attached_camera_object = [-1; 2];
        m.beat_occurred = 1;
        m.last_beat_time_left = f32::from_bits(left);
        m.use_focus_box = 0;
        m.main_camera_index = 0;
        m.in_transition = 0;
        m.cut_on_beat = 0;
    });
    let dst = this.wrapping_add(ScriptObjCamMgr::FOCUS_BOX) & !0xf;
    for (i, w) in [0u32, 0, 0, 0x3f80_0000].into_iter().enumerate() {
        wr32(c, dst.wrapping_add(4 * i as u32), w);
    }
}

/// `ScriptObj* ScriptViewObj_GetSlotCam(self, slot)` (0x281c40, `GetCameraObjectByTrack`): the
/// camera object that the attached-camera entry of track `slot` indexes; a negative entry means
/// none (0). An index past either table reads the neighbouring word, as the raw word did.
pub fn script_view_obj_get_slot_cam(c: &mut Cpu, this: u32, slot: u32) -> u32 {
    let (entries, cams) = read_cam_mgr(c, this, |m| (m.attached_camera_object, m.camera_objects));
    let entry = match entries.get(slot as usize) {
        Some(&e) => e as u32,
        None => peek_word(c, this.wrapping_add(slot << 2).wrapping_add(V_SLOT_TABLE)),
    };
    if (entry as i32) < 0 {
        return 0;
    }
    match cams.get(entry as usize) {
        Some(&k) => k,
        None => peek_word(c, this.wrapping_add(entry << 2).wrapping_add(V_CAM_SLOTS)),
    }
}

// --- The script database. ----------------------------------------------------------------------

/// `void* ScriptEngine_ScriptDbCtor(self)` (0x281e80, `cBXScriptEngine`): the object table
/// constructed, the database's two vtable words set, the live script database pointer
/// (`gp + 0x3f8`) set to `self`, the script database and its size cleared and the process
/// table reset. Gives `self`.
pub fn script_engine_script_db_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::ssxscriptengine_4::call_obj_table_ctor(c, this)?;
    wr32(c, this.wrapping_add(DB_VTABLE2), DB_VTABLE2_VALUE);
    wr32(c, this.wrapping_add(DB_VTABLE), DB_VTABLE_VALUE);
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_SCRIPT_DB as u32), this);
    with_script_engine(c, this, |e| {
        e.script_database = 0;
        e.script_database_size = 0;
    });
    crate::bxscriptengine::call_reset_process_table(c, this)?;
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_cam_is_bound(c: &mut Cpu) {
    adapt(c, e_cam_is_bound)
}

fn e_cam_is_bound(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_cam_is_bound_to_process(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_cam_v02(c: &mut Cpu) {
    adapt(c, e_cam_v02)
}

fn e_cam_v02(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_cam_v02(c, a.w(0))?))
}

fn a_cam_v03(c: &mut Cpu) {
    adapt(c, e_cam_v03)
}

fn e_cam_v03(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_cam_v03(c, a.w(0))?))
}

fn a_cam_activate(c: &mut Cpu) {
    adapt(c, e_cam_activate)
}

fn e_cam_activate(c: &mut Cpu, a: &Args) -> Done {
    script_obj_cam_activate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_cam_deactivate(c: &mut Cpu) {
    adapt(c, e_cam_deactivate)
}

fn e_cam_deactivate(c: &mut Cpu, a: &Args) -> Done {
    script_obj_cam_deactivate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_ctor(c: &mut Cpu) {
    adapt(c, e_rider_ctor)
}

fn e_rider_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_script_obj_ctor(c, a.w(0))?))
}

fn a_rider_deactivate(c: &mut Cpu) {
    adapt(c, e_rider_deactivate)
}

fn e_rider_deactivate(c: &mut Cpu, a: &Args) -> Done {
    rider_script_obj_deactivate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_accept_command(c: &mut Cpu) {
    adapt(c, e_rider_accept_command)
}

fn e_rider_accept_command(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_script_obj_accept_command(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_rider_matches_slot(c: &mut Cpu) {
    adapt(c, e_rider_matches_slot)
}

fn e_rider_matches_slot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_script_obj_matches_rider_slot(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_audio_ctor(c: &mut Cpu) {
    adapt(c, e_audio_ctor)
}

fn e_audio_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_audio_obj_ctor(c, a.w(0))?))
}

fn a_audio_activate(c: &mut Cpu) {
    adapt(c, e_audio_activate)
}

fn e_audio_activate(c: &mut Cpu, a: &Args) -> Done {
    script_audio_obj_activate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_audio_accept_command(c: &mut Cpu) {
    adapt(c, e_audio_accept_command)
}

fn e_audio_accept_command(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_audio_obj_accept_command(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_view_update(c: &mut Cpu) {
    adapt(c, e_view_update)
}

fn e_view_update(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_view_get_binding(c: &mut Cpu) {
    adapt(c, e_view_get_binding)
}

fn e_view_get_binding(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_get_binding(c, a.w(0), a.w(1))))
}

fn a_view_add_cam(c: &mut Cpu) {
    adapt(c, e_view_add_cam)
}

fn e_view_add_cam(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_add_cam(c, a.w(0), a.w(1))?))
}

fn a_view_set_transition(c: &mut Cpu) {
    adapt(c, e_view_set_transition)
}

fn e_view_set_transition(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_set_transition(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_view_accept_command(c: &mut Cpu) {
    adapt(c, e_view_accept_command)
}

fn e_view_accept_command(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_accept_command(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_view_reset(c: &mut Cpu) {
    adapt(c, e_view_reset)
}

fn e_view_reset(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_view_get_slot_cam(c: &mut Cpu) {
    adapt(c, e_view_get_slot_cam)
}

fn e_view_get_slot_cam(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_get_slot_cam(c, a.w(0), a.w(1))))
}

fn a_script_db_ctor(c: &mut Cpu) {
    adapt(c, e_script_db_ctor)
}

fn e_script_db_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_script_db_ctor(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptObjCam_IsBoundToProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_is_bound(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_is_bound)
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
        let r = script_obj_cam_is_bound_to_process(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderScriptObj_MatchesRiderSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_matches_slot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00280560;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_matches_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_script_obj_matches_rider_slot(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_AddCam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_add_cam(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_add_cam)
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
        let r = script_view_obj_add_cam(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_reset)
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
        script_view_obj_reset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_GetSlotCam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_get_slot_cam(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281c40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_get_slot_cam)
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
        let v = script_view_obj_get_slot_cam(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_SetTransition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_set_transition(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002812e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_set_transition)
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
        let r = script_view_obj_set_transition(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAudioObj_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002805b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_ctor)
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
        let r = script_audio_obj_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_update)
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
        let r = script_view_obj_update(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ScriptDbCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_db_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281e80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_db_ctor)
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
        let r = script_engine_script_db_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0027_d790, a_cam_is_bound, "ScriptObjCam_IsBoundToProcess"),
    (0x0027_d7f0, a_cam_v02, "ScriptObjCam_v02"),
    (0x0027_d820, a_cam_v03, "ScriptObjCam_v03"),
    (0x0027_d850, a_cam_activate, "ScriptObjCam_Activate"),
    (0x0027_d8d8, a_cam_deactivate, "ScriptObjCam_Deactivate"),
    (0x0027_f968, a_rider_ctor, "RiderScriptObj_ctor"),
    (0x0028_03f0, a_rider_deactivate, "RiderScriptObj_Deactivate"),
    (
        0x0028_0458,
        a_rider_accept_command,
        "RiderScriptObj_AcceptCommand",
    ),
    (
        0x0028_0560,
        a_rider_matches_slot,
        "RiderScriptObj_MatchesRiderSlot",
    ),
    (0x0028_05b8, a_audio_ctor, "ScriptAudioObj_ctor"),
    (0x0028_0730, a_audio_activate, "ScriptAudioObj_Activate"),
    (
        0x0028_08d8,
        a_audio_accept_command,
        "ScriptAudioObj_AcceptCommand",
    ),
    (0x0028_1100, a_view_update, "ScriptViewObj_Update"),
    (0x0028_1170, a_view_get_binding, "ScriptViewObj_GetBinding"),
    (0x0028_1190, a_view_add_cam, "ScriptViewObj_AddCam"),
    (
        0x0028_12e0,
        a_view_set_transition,
        "ScriptViewObj_SetTransition",
    ),
    (
        0x0028_1a00,
        a_view_accept_command,
        "ScriptViewObj_AcceptCommand",
    ),
    (0x0028_1a50, a_view_reset, "ScriptViewObj_Reset"),
    (0x0028_1c40, a_view_get_slot_cam, "ScriptViewObj_GetSlotCam"),
    (0x0028_1e80, a_script_db_ctor, "ScriptEngine_ScriptDbCtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::ScriptPlayerEntity;
    use ssx3_game_base::script_engine::{ScriptEngine, ScriptObjCamera};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x5580;
    /// This file's gate word of the fake callees (the real bodies run when it is off), their call
    /// counter and the scripted answers: the virtual calls, the rider-loaded and character
    /// calls and the target object.
    const GATE: u32 = DATA + 0x5500;
    const COUNTER: u32 = GATE + 4;
    const ANS_VCALL: u32 = GATE + 8;
    const ANS_LOADED: u32 = GATE + 0xc;
    const ANS_CHAR: u32 = GATE + 0x10;
    const ANS_TARGET: u32 = GATE + 0x14;
    const MAGIC: u32 = 0x5e05_0005;

    /// The engine pointer (`gp - 0x84c`).
    const GP_ENGINE: i32 = -0x84c;
    /// The race's view manager (`+0x84`); a camera's controller (`+0xa0`) and script controller
    /// (`+0xac`).
    const RACE_RIDERS: u32 = 0x84;
    const RIDER_SCRIPT_OBJ: u32 = 0xa0;
    const RIDER_CONTROLLER: u32 = 0xac;
    /// `cScriptObjCamera`: `mpCameraManager`, `mpCameraEntity`, `mViewIndex`.
    const CAM_BINDING: u32 = 0x10;
    const CAM_ANIM: u32 = 0x14;
    const CAM_OWNER: u32 = 0x7c;
    /// `cScriptObjCameraManager`: `mpTransitionObject`, `mViewIndex`.
    const V_TRANSITION: u32 = 0xd8;
    const V_RIDER_INDEX: u32 = 0xf8;

    /// The object under test (0x200 bytes), a binding with its vtable, the world chain (world,
    /// race, rider array, rider, controller), the rider's script object and its vtable, the
    /// engine, the instance script, a rider's parameters, a message, the script data info and
    /// holder, a transition, a rider object with its vtable, the camera's animation and a
    /// pointer that is none of those.
    const OBJ: u32 = DATA + 0xa000;
    const BIND: u32 = DATA + 0xa300;
    const BIND_VT: u32 = DATA + 0xa380;
    const WORLD: u32 = DATA + 0xa400;
    const RACE: u32 = DATA + 0xa440;
    const ARRAY: u32 = DATA + 0xa480;
    const RIDER: u32 = DATA + 0xa500;
    const CTRL: u32 = DATA + 0xa600;
    const OBJ2: u32 = DATA + 0xa640;
    const VT2: u32 = DATA + 0xa680;
    const ENGINE: u32 = DATA + 0xa700;
    const INST: u32 = DATA + 0xa740;
    const PARAMS: u32 = DATA + 0xa780;
    const MSG: u32 = DATA + 0xa7c0;
    const INFO: u32 = DATA + 0xa800;
    const HOLDER: u32 = DATA + 0xa840;
    const ANIM: u32 = DATA + 0xa880;
    const TRANS: u32 = DATA + 0xa8c0;
    const RIDER_OBJ: u32 = DATA + 0xa900;
    const RIDER_VT: u32 = DATA + 0xa940;
    const OTHER: u32 = DATA + 0xaa00;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// `words` random words from `at`.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// The virtual calls answer from `ANS_VCALL` (the miss hook cannot answer zero).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == fakes::FAKE {
            Map::AsWith(*r, c.bus.read32(ANS_VCALL) as u64)
        } else {
            Map::Keep
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e05_0500 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the scripted values for the rider calls, the match target and
    /// the lookups that give pointers; everything else a pointer from a hash of the call index
    /// and the target (both sides make the same calls in the same order).
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            RIDER_IS_LOADED => c.bus.read32(ANS_LOADED),
            RIDER_GET_CHARACTER => c.bus.read32(ANS_CHAR),
            GET_TARGET_OBJECT => c.bus.read32(ANS_TARGET),
            SCRIPT_RIDER_GET_PARAMS => PARAMS,
            GET_INSTANCE_SCRIPT => INST,
            SCRIPT_DATA_GET_INFO => INFO,
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                c.bus.write32(ANS_VCALL, 0);
                c.bus.write32(ANS_LOADED, 0);
                c.bus.write32(ANS_CHAR, 0);
                c.bus.write32(ANS_TARGET, 0);
            }
        };
    }

    gate_fakes! {
        (fk_get_instance, PV_GET_INSTANCE, GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0027D2E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_has_process, PV_HAS_PROCESS, BINDING_HAS_PROCESS, ssx3_ee::s07::OVERRIDE_0027D2C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_activate, PV_OBJ_ACTIVATE, SCRIPT_OBJ_ACTIVATE, ssx3_ee::s07::OVERRIDE_00283430, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_deactivate, PV_OBJ_DEACTIVATE, SCRIPT_OBJ_DEACTIVATE, ssx3_ee::s07::OVERRIDE_00283440, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_build_matrix, PV_BUILD_MATRIX, CAM_BUILD_MATRIX, ssx3_ee::s07::OVERRIDE_0027D970, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rider_add, PV_RIDER_ADD, RIDER_ADD_SCRIPT_OBJECT, ssx3_ee::s02::OVERRIDE_00169190, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rider_remove, PV_RIDER_REMOVE, RIDER_REMOVE_SCRIPT_OBJECT, ssx3_ee::s02::OVERRIDE_001692D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rider_state, PV_RIDER_STATE, RIDER_SET_SCRIPT_STATE, ssx3_ee::s01::OVERRIDE_0015DFD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rider_cleanup, PV_RIDER_CLEANUP, RIDER_SCRIPT_CLEANUP, ssx3_ee::s01::OVERRIDE_00162170, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_binding_ctor, PV_BINDING_CTOR, SCRIPT_BINDING_CTOR, ssx3_ee::s07::OVERRIDE_00282F60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_ctor, PV_OBJ_CTOR, SCRIPT_OBJ_CTOR, ssx3_ee::s07::OVERRIDE_00283200, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_loaded, PV_IS_LOADED, RIDER_IS_LOADED, ssx3_ee::s00::OVERRIDE_0011D640, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_character, PV_GET_CHARACTER, RIDER_GET_CHARACTER, ssx3_ee::s00::OVERRIDE_00123128, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_params, PV_GET_PARAMS, SCRIPT_RIDER_GET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C958, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_matches, PV_MATCHES, RIDER_MATCHES_SLOT, ssx3_ee::s07::OVERRIDE_00280560, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_target, PV_GET_TARGET, GET_TARGET_OBJECT, ssx3_ee::s07::OVERRIDE_00279F18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_info, PV_GET_INFO, SCRIPT_DATA_GET_INFO, ssx3_ee::s07::OVERRIDE_0027C070, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_bank, PV_FIND_BANK, FIND_SOUND_BANK, ssx3_ee::s07::OVERRIDE_00279EF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bind_cam_slot, PV_BIND_CAM_SLOT, VIEW_BIND_CAM_SLOT, ssx3_ee::s07::OVERRIDE_00281AC8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_set_owner, PV_CAM_SET_OWNER, CAM_SET_OWNER, ssx3_ee::s07::OVERRIDE_0027D680, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_trans_stop, PV_TRANS_STOP, TRANSITION_STOP, ssx3_ee::s07::OVERRIDE_00282DB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_trans_owner, PV_TRANS_OWNER, TRANSITION_SET_OWNER, ssx3_ee::s07::OVERRIDE_00282DA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_inst_script, PV_GET_INST_SCRIPT, GET_INSTANCE_SCRIPT, ssx3_ee::s07::OVERRIDE_0027A668, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_table_ctor, PV_TABLE_CTOR, OBJ_TABLE_CTOR, ssx3_ee::s07::OVERRIDE_0027CDD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_reset_table, PV_RESET_TABLE, RESET_PROCESS_TABLE, ssx3_ee::s07::OVERRIDE_002828B8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// Slots of a vtable at `vt` set to `{ delta, FAKE }` (a random delta each).
    fn fake_slots(c: &mut Cpu, r: &mut Rng, vt: u32, slots: &[u32]) {
        for slot in slots {
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(vt + 8 * slot, delta as u16);
            put32(c, vt + 8 * slot + 4, fakes::FAKE);
        }
    }

    /// The object under test: noise, the fakes armed, the gp globals (world, engine, the view
    /// reset float) set.
    fn base(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        noise(c, r, OBJ, 0x80);
        put32(c, GAME_GP.wrapping_add(GP_WORLD as u32), WORLD);
        put32(c, GAME_GP.wrapping_add(GP_ENGINE as u32), ENGINE);
        let float = r.next_u32();
        put32(c, GAME_GP.wrapping_add(GP_VIEW_RESET_FLOAT as u32), float);
    }

    /// The identity matrix (`.rodata`, zero in the test machine) random.
    fn matrix(c: &mut Cpu, r: &mut Rng) {
        noise(c, r, IDENTITY_MATRIX, 16);
    }

    /// The world chain: `world->race` (or none), the rider array holding `RIDER` for owners 0 to
    /// 9, the rider's position, controller (attached flag `attached`), script-state words and
    /// the script object `OBJ2` with its vtable (slot 4 a fake).
    fn world(c: &mut Cpu, r: &mut Rng, race: bool, attached: u32) {
        put32(c, WORLD + WORLD_RACE, if race { RACE } else { 0 });
        put32(c, RACE + RACE_RIDERS, ARRAY);
        for k in 0..12 {
            put32(c, ARRAY + 4 * k, RIDER);
        }
        noise(c, r, RIDER, 0x40);
        put32(c, RIDER + RIDER_CONTROLLER, CTRL);
        put32(c, RIDER + RIDER_SCRIPT_OBJ, OBJ2);
        noise(c, r, CTRL, 8);
        put32(c, CTRL + CONTROLLER_ATTACHED, attached);
        noise(c, r, OBJ2, 8);
        put32(c, OBJ2 + RIDER_OBJ_VTABLE, VT2);
        fake_slots(c, r, VT2, &[RIDER_OBJ_SLOT]);
        // Half the seeds: the view manager is a live typed object with wrong bytes behind it.
        if r.next_u32() % 2 == 1 {
            crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, ARRAY);
        }
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// No animation (0) or one bound; the process random: the two calls (instance, has-process)
    /// and their result.
    #[test]
    fn cam_is_bound_boundary() {
        store_v0!(t, a_cam_is_bound);
        run(t, 0x0027_d790, SEEDS, &|c, r, _| {
            base(c, r);
            let anim = pick(r, &[0, ANIM, ANIM]);
            put32(c, OBJ + CAM_ANIM, anim);
            noise(c, r, ANIM, 4);
            let process = r.next_u32();
            args(c, &[OBJ, process]);
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    /// The binding's vtable (random delta, slots 2 and 3 fakes): slot 2 of the binding is
    /// called, with a random answer.
    #[test]
    fn cam_v02_boundary() {
        store_v0!(t, a_cam_v02);
        run(t, 0x0027_d7f0, SEEDS, &|c, r, _| {
            base(c, r);
            put32(c, OBJ + CAM_BINDING, BIND);
            noise(c, r, BIND, 8);
            put32(c, BIND + O_VTABLE, BIND_VT);
            fake_slots(c, r, BIND_VT, &[2, 3]);
            let answer = r.next_u32();
            put32(c, ANS_VCALL, answer);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    /// As `v02`, slot 3.
    #[test]
    fn cam_v03_boundary() {
        store_v0!(t, a_cam_v03);
        run(t, 0x0027_d820, SEEDS, &|c, r, _| {
            base(c, r);
            put32(c, OBJ + CAM_BINDING, BIND);
            noise(c, r, BIND, 8);
            put32(c, BIND + O_VTABLE, BIND_VT);
            fake_slots(c, r, BIND_VT, &[2, 3]);
            let answer = r.next_u32();
            put32(c, ANS_VCALL, answer);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    /// The world with a race (the matrix built, the rider attached, state 3 set when the
    /// controller is attached, not when it is not) and without (only the activate call); owners
    /// 0 to 7.
    #[test]
    fn cam_activate_boundary() {
        run(a_cam_activate, 0x0027_d850, SEEDS, &|c, r, _| {
            base(c, r);
            let race = r.next_u32() % 4 != 0;
            let attached = pick(r, &[0, 1, 0x1234, 0xffff_ffff]);
            world(c, r, race, attached);
            put32(c, OBJ + CAM_OWNER, r.next_u32() % 8);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    /// As activate: the controller attached (nothing more) or detached (state 2, cleanup and
    /// the script object's slot 4 with a random delta).
    #[test]
    fn cam_deactivate_boundary() {
        run(a_cam_deactivate, 0x0027_d8d8, SEEDS, &|c, r, _| {
            base(c, r);
            let race = r.next_u32() % 4 != 0;
            let attached = pick(r, &[0, 0, 1, 0xffff_ffff]);
            world(c, r, race, attached);
            put32(c, OBJ + CAM_OWNER, r.next_u32() % 8);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    /// Random object contents: both constructors called, the vtables, the words, the matrix and
    /// the offsets set.
    #[test]
    fn rider_ctor_boundary() {
        store_v0!(t, a_rider_ctor);
        run(t, 0x0027_f968, SEEDS, &|c, r, _| {
            base(c, r);
            matrix(c, r);
            args(c, &[OBJ]);
        });
    }

    /// Random object contents: the deactivate call, the matrix and the words reset.
    #[test]
    fn rider_deactivate_boundary() {
        run(a_rider_deactivate, 0x0028_03f0, SEEDS, &|c, r, _| {
            base(c, r);
            matrix(c, r);
            args(c, &[OBJ]);
        });
    }

    /// Commands 5 (mostly) and others; the rider loaded or not; characters 0 to 7 with team
    /// masks (a mix of none, all and single bits) against the parameters' masks (none, one bit,
    /// sign bit, all): the match call (mask none or hit), the refusal (mask miss), the unloaded
    /// refusal and the wrong command; the parameters' id byte random (signed range).
    #[test]
    fn rider_accept_command_boundary() {
        store_v0!(t, a_rider_accept_command);
        run(t, 0x0028_0458, SEEDS, &|c, r, _| {
            base(c, r);
            noise(c, r, RIDER, 8);
            noise(c, r, RIDER_OBJ, 8);
            put32(c, RIDER_OBJ + RS_VTABLE, RIDER_VT);
            fake_slots(c, r, RIDER_VT, &[RS_SLOT_RIDER]);
            put32(c, ANS_VCALL, RIDER);
            let loaded = pick(r, &[0, 1, 1, 1, 7]);
            put32(c, ANS_LOADED, loaded);
            put32(c, ANS_CHAR, r.next_u32() % 8);
            for k in 0..8 {
                let team = pick(
                    r,
                    &[0, 0xffff_ffff, 1, 2, 0x8000_0000, 0x0001_0000, 0x10, 0xf0f0],
                );
                put32(c, CHARACTER_TABLE + 4 * k, team);
            }
            noise(c, r, PARAMS, 4);
            let mask = pick(r, &[0, 0, 1, 2, 0x8000, 0xffff, 0x10, 0xf0]);
            c.bus.write16(PARAMS + PARAMS_MASK, mask as u16);
            noise(c, r, MSG, 4);
            let cmd = pick(r, &[5, 5, 5, 5, 4, 0, 0xffff_fffb]);
            args(c, &[RIDER_OBJ, MSG, cmd]);
            maybe_stale::<ScriptPlayerEntity>(c, r, MSG);
        });
    }

    /// Slot 0 (true), negative ids, ids 1 to 21 with the engine's target the rider or not, 22
    /// and above (false).
    #[test]
    fn rider_matches_slot_boundary() {
        store_v0!(t, a_rider_matches_slot);
        run(t, 0x0028_0560, SEEDS, &|c, r, _| {
            base(c, r);
            let id = pick(
                r,
                &[
                    0,
                    1,
                    5,
                    21,
                    22,
                    23,
                    0xffff_ffff,
                    0x8000_0000,
                    0x7fff_ffff,
                    3,
                ],
            );
            let rider = pick(r, &[RIDER, OTHER]);
            let target = pick(r, &[rider, rider, OTHER, 0]);
            put32(c, ANS_TARGET, target);
            let a3 = r.next_u32();
            args(c, &[OBJ, rider, id, a3]);
        });
    }

    /// Random object contents: both constructors called, the vtables, the sound words and the
    /// four records set.
    #[test]
    fn audio_ctor_boundary() {
        store_v0!(t, a_audio_ctor);
        run(t, 0x0028_05b8, SEEDS, &|c, r, _| {
            base(c, r);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjEvent>(c, r, OBJ);
        });
    }

    /// The activate call, the words cleared, the info record and the sound bank looked up and
    /// stored, the four records cleared.
    #[test]
    fn audio_activate_boundary() {
        run(a_audio_activate, 0x0028_0730, SEEDS, &|c, r, _| {
            base(c, r);
            put32(c, OBJ + AU_ENTITY, HOLDER);
            noise(c, r, HOLDER, 4);
            noise(c, r, INFO, 8);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjEvent>(c, r, OBJ);
            maybe_stale::<ScriptPlayerEntity>(c, r, HOLDER);
        });
    }

    /// Command 7 (accepted) and others.
    #[test]
    fn audio_accept_command_boundary() {
        store_v0!(t, a_audio_accept_command);
        run(t, 0x0028_08d8, SEEDS, &|c, r, _| {
            base(c, r);
            let cmd = pick(r, &[7, 7, 6, 8, 0, 0xffff_fff9, 0x8000_0007]);
            args(c, &[OBJ, MSG, cmd]);
        });
    }

    /// Inactive (count 0 or negative: nothing) and active; the camera present or not (the
    /// bind call); owners 0 to 7; the rider's position copied.
    #[test]
    fn view_update_boundary() {
        run(a_view_update, 0x0028_1100, SEEDS, &|c, r, _| {
            base(c, r);
            world(c, r, true, 0);
            let active = pick(r, &[0, 0xffff_ffff, 1, 5, 0x8000_0000]);
            put32(c, OBJ + O_IN_USE, active);
            put32(c, OBJ + V_RIDER_INDEX, r.next_u32() % 8);
            let cam = pick(r, &[0, 0, 0x0090_0000]);
            put32(c, OBJ + V_ENTITY, cam);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
        });
    }

    /// Index 0 (`+0x10`), small indices, a negative and large ones (the product wraps).
    #[test]
    fn view_get_binding_boundary() {
        store_v0!(t, a_view_get_binding);
        run(t, 0x0028_1170, SEEDS, &|c, r, _| {
            base(c, r);
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 100, 0x8000_0001, 0x1999_999a]);
            args(c, &[OBJ, index]);
        });
    }

    /// Both slots free (the first taken), the first taken (the second), both taken (0).
    #[test]
    fn view_add_cam_boundary() {
        store_v0!(t, a_view_add_cam);
        run(t, 0x0028_1190, SEEDS, &|c, r, _| {
            base(c, r);
            let first = pick(r, &[0, 0x0090_0000]);
            let second = pick(r, &[0, 0x0090_0010]);
            put32(c, OBJ + V_CAM_SLOTS, first);
            put32(c, OBJ + V_CAM_SLOTS + 4, second);
            let cam = r.next_u32();
            args(c, &[OBJ, cam]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
        });
    }

    /// No `obj`: a transition set with a positive, zero or negative count (stopped, or not),
    /// the owner released; an `obj`: refused while a transition is set, taken otherwise.
    #[test]
    fn view_set_transition_boundary() {
        store_v0!(t, a_view_set_transition);
        run(t, 0x0028_12e0, SEEDS, &|c, r, _| {
            base(c, r);
            noise(c, r, TRANS, 8);
            let count = pick(r, &[1, 5, 0, 0xffff_ffff, 0x8000_0000]);
            put32(c, TRANS + TRANSITION_COUNT, count);
            let current = pick(r, &[0, TRANS, TRANS]);
            put32(c, OBJ + V_TRANSITION, current);
            let obj = pick(r, &[0, 0, OTHER]);
            args(c, &[OBJ, obj]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
        });
    }

    /// Command 4 (the instance script's process equal to the view's rider index or not) and
    /// others.
    #[test]
    fn view_accept_command_boundary() {
        store_v0!(t, a_view_accept_command);
        run(t, 0x0028_1a00, SEEDS, &|c, r, _| {
            base(c, r);
            noise(c, r, MSG, 4);
            noise(c, r, INST, 4);
            let own = pick(r, &[0, 3, 0xffff_ffff]);
            put32(c, OBJ + V_RIDER_INDEX, own);
            let process = pick(r, &[own, own, 7]);
            put32(c, INST + SETUP_VIEW_INDEX, process);
            let cmd = pick(r, &[4, 4, 4, 3, 0, 5]);
            args(c, &[OBJ, MSG, cmd]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
            maybe_stale::<ScriptPlayerEntity>(c, r, MSG);
        });
    }

    /// Random object contents and float constant: the slot table, flags, position and counters
    /// reset.
    #[test]
    fn view_reset_boundary() {
        run(a_view_reset, 0x0028_1a50, SEEDS, &|c, r, _| {
            base(c, r);
            args(c, &[OBJ]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
        });
    }

    /// Slots 0 and 1 (and 2, past the table: another word); entries 0, 1, 2, negative and the
    /// sign bit (no camera).
    #[test]
    fn view_get_slot_cam_boundary() {
        store_v0!(t, a_view_get_slot_cam);
        run(t, 0x0028_1c40, SEEDS, &|c, r, _| {
            base(c, r);
            for k in 0..3 {
                let entry = pick(r, &[0, 1, 2, 0xffff_ffff, 0x8000_0000]);
                put32(c, OBJ + V_SLOT_TABLE + 4 * k, entry);
            }
            let slot = pick(r, &[0, 1, 2]);
            args(c, &[OBJ, slot]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
        });
    }

    /// Random contents: the object table constructed, the vtable words, the live pointer, the
    /// two words and the process table.
    #[test]
    fn script_db_ctor_boundary() {
        store_v0!(t, a_script_db_ctor);
        run(t, 0x0028_1e80, SEEDS, &|c, r, _| {
            base(c, r);
            noise(c, r, OBJ + 0x100, 0x40);
            args(c, &[OBJ]);
            noise(c, r, OBJ + 0x2a0, 8);
            maybe_stale::<ScriptEngine>(c, r, OBJ);
        });
    }
}
