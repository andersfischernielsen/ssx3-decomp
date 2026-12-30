//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-7`): the scripted camera manager (`ScriptViewObj`: its
//! constructor, `Apply` (the in-sequence key event), `CutToShot`, `Deactivate`), the script event
//! object's `Deactivate`, the engine's startup (`LoadMainScripts`, `LoadWorldScripts`,
//! `LoadBankSync`), the transition object factory, the script chooser, the list stop and the
//! small accessors and forwarders.
//!
//! Typed state (`ssx3_game_base::script_engine`, `inseq_state`, issue #407): the engine's own
//! fields (`ScriptEngine`: the choice tables, the setup-info pool, the NIS lists, the async
//! count, the attaching bank), its bank slots (`ScriptBankInfo`), the camera manager
//! (`ScriptViewObj` = `cScriptObjCameraManager`, `ScriptObjCamMgr`, adopted by its constructor),
//! the event object (`ScriptAudioObj` = `cScriptObjEvent`, `ScriptObjEvent`), the active cameras
//! of a camera manager frame (`GetSSXCameraManagerFrame`: the block channel's active list,
//! `BlockEntry`), the script players (`ScriptPlayerMain`) and entities (`ScriptPlayerEntity`).
//! What stays guest: the cScriptObject headers (`+0x0..0x10`) and cScriptEntity parts, the nine
//! entity cameras of a camera manager (`+0x1c`, 0x14 bytes each, the owner at `+0x10` of each),
//! the focus box (`+0x100`: its address goes to FocusMan), the NIS lists and the setup-info pool
//! (their own blocks), the loaded script data (the choice tables, a camera's custom data: the
//! transition kind, colour, hold and out frames).
//!
//! Calls into code that is still register-level are `gcall`s by address (functions of this file
//! that call each other too), so the call logs match the old bodies'. Float arguments of a
//! callee go through `c.f[12..16]` as the compiled calls leave them (only where the old body set
//! them: the transition calls take four floats, the weight call one). Argument registers the old
//! body hands on untouched are passed on where the callee reads them (`a3` of `LoadBankSync`
//! reaches the file functions as their `a1`, the player of `ScriptAudioObj_Deactivate` reaches
//! the base deactivate, the bank id of the two bank finders reaches the managers).
//!
//! PS2 float rules: the transition frames are `FpuF32` (the old bodies' `sub.s` and `cvt.s.w`,
//! the unsigned conversion of the overlap with its halve-and-double trick) because they reach
//! the callee's float registers.
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loops' back edges, stack frames
//! and saved registers, the scratch values the old bodies left in registers (and `v0` of the
//! void functions), and the stack words `ScriptEngine_GetTransitionTarget` reads for a mode
//! other than 0 and 1 (the colour is then the stack's previous contents; here it is zero).

#[cfg(test)]
const GET_BINDING_PROCESS: u32 = 0x0027_d2f0;
/// `ScriptEngine_GetInstance()` / `ScriptEngine_GetBindingProcess(engine, binding)`.
#[cfg(test)]
const GET_INSTANCE: u32 = 0x0027_d2e8;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{
    read_block_entry, read_script_player, read_script_player_entity,
};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{
    ScriptEngine, ScriptObjCamMgr, adopt_cam_mgr, bank_slot_at, read_bank_slot, read_cam_mgr,
    read_obj_event, read_script_engine, with_bank_slot, with_cam_mgr, with_obj_event,
    with_script_engine,
};
use ssx3_game_base::wscript_state::the_wscript_man;

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// A call with the registers `t0..t3` (the fifth to eighth argument) set too.
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 4]) -> R<u32> {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
    gcall(c, f, a)
}

/// `cvt.s.w` of a 32-bit word the game treats as unsigned: a value with the top bit set is
/// halved with the low bit kept, converted and doubled (`(v >> 1 | v & 1) * 2`).
fn cvt_unsigned(v: u32) -> FpuF32 {
    if (v as i32) >= 0 {
        FpuF32::from_i32(v as i32)
    } else {
        let half = FpuF32::from_i32(((v >> 1) | (v & 1)) as i32);
        half + half
    }
}

/// Four zero float arguments (`f12..f15`).
fn zero_floats(c: &mut Cpu) {
    for i in 12..16 {
        c.f[i] = 0;
    }
}

// --- Guest functions still called by address. ------------------------------------------------

/// `cTransitionMan_StopTransition(obj, timer, mode)` (the short form: kinds 7 and up) and
/// `cTransitionMan_StartTransition(obj, timer, mode, colour)` (the long form), floats in
/// `f12..f15`.
#[cfg(test)]
const STOP_TRANSITION: u32 = 0x0028_2db0;
#[cfg(test)]
const START_TRANSITION: u32 = 0x0028_2dd0;
/// `ScriptObjCam_SetWeight(cam)` (`f12` the weight).
#[cfg(test)]
const CAM_SET_WEIGHT: u32 = 0x0027_d788;
/// `ScriptViewObj_BindCamSlot(this, slot, value)` / `ScriptViewObj_GetSlotCam(this, slot)`.
#[cfg(test)]
const BIND_CAM_SLOT: u32 = 0x0028_1ac8;
#[cfg(test)]
const GET_SLOT_CAM: u32 = 0x0028_1c40;
/// `ScriptView_ReadFields(view, frame)` / `ScriptView_GetParams(view)`.
#[cfg(test)]
const VIEW_READ_FIELDS: u32 = 0x0027_c8e0;
#[cfg(test)]
const VIEW_GET_PARAMS: u32 = 0x0027_c888;
/// `ScriptViewObj_CutToShot(this, frame)` (`f12` the current frame).
#[cfg(test)]
const CUT_TO_SHOT: u32 = 0x0028_1c68;
/// `ScriptEngine_ClearObjBindingFilter(engine, slot)` / `ScriptObjCam_SetBinding(cam, anim)`.
#[cfg(test)]
const CLEAR_OBJ_BINDING_FILTER: u32 = 0x0027_d170;
#[cfg(test)]
const CAM_SET_BINDING: u32 = 0x0027_d688;
/// `cFocusMan_removebox(manager, box)`.
#[cfg(test)]
const REMOVE_BOX: u32 = 0x0010_33f8;
/// `ScriptViewObj_Reset(this)`.
#[cfg(test)]
const VIEW_RESET: u32 = 0x0028_1a50;
/// `ScriptObj_Deactivate(obj, player)`.
#[cfg(test)]
const OBJ_DEACTIVATE: u32 = 0x0028_3440;
/// `ScriptObj_ctor(obj, handle)`, `ScriptBinding_ctor(binding)`, `ScriptCamBinding_ctor(binding)`.
#[cfg(test)]
const OBJ_CTOR: u32 = 0x0028_3200;
#[cfg(test)]
const BINDING_CTOR: u32 = 0x0028_2f60;
#[cfg(test)]
const CAM_BINDING_CTOR: u32 = 0x0028_3088;
/// `ScriptAnimBankMan_FindBank(manager, id)` / `ScriptSoundBankMan_FindBank(manager, id)`.
#[cfg(test)]
const ANIM_BANK_FIND: u32 = 0x0027_5718;
#[cfg(test)]
const SOUND_BANK_FIND: u32 = 0x0028_36d8;
/// `InSeq_GetHeaderExtra(data)` / `ScriptEngine_GetSeqProcessScript(engine, instance)`.
#[cfg(test)]
const HEADER_EXTRA: u32 = 0x0027_4c38;
#[cfg(test)]
const SEQ_PROCESS_SCRIPT: u32 = 0x0028_2bb0;
/// `operator_new_named(size, name, a2, a3)`.
#[cfg(test)]
const NEW_NAMED: u32 = 0x0031_7e30;
/// `ScriptEngine_LoadBankSync(...)` and `ScriptEngine_LoadBankAsync(...)`.
const LOAD_BANK_SYNC: u32 = 0x0027_b268;
const LOAD_BANK_ASYNC: u32 = 0x0027_b370;
/// `ScriptObj_Register(obj)`, `ScriptList_ctor(list)`.
#[cfg(test)]
const OBJ_REGISTER: u32 = 0x0028_3298;
#[cfg(test)]
const LIST_CTOR: u32 = 0x0027_5d10;
/// `BE_GetInstance()`, `BE_GetInterface(be, 0)`, the race interface's track info.
#[cfg(test)]
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
#[cfg(test)]
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
#[cfg(test)]
const TRACK_INFO: u32 = 0x0014_4bc0;
/// The `cBXString` functions: `String(str, cstr)`, `str = prefix + string`, `str = string + cstr`,
/// `~String(str, 2)`, `str = string`.
#[cfg(test)]
const STR_CTOR: u32 = 0x0031_82d8;
#[cfg(test)]
const STR_PREFIX: u32 = 0x0031_86d0;
#[cfg(test)]
const STR_CAT: u32 = 0x0031_8630;
#[cfg(test)]
const STR_FREE: u32 = 0x0031_8260;
#[cfg(test)]
const STR_ASSIGN: u32 = 0x0031_8448;
/// `AsyncFile_Load(path, 0)`.
#[cfg(test)]
const FILE_LOAD: u32 = 0x003d_f690;
/// `ScriptList_Stop(list, 1)` / `ScriptEngine_ExitScriptMode(engine)`.
#[cfg(test)]
const LIST_STOP: u32 = 0x0027_6868;
#[cfg(test)]
const EXIT_SCRIPT_MODE: u32 = 0x0027_bf90;
/// The synchronous file reads: `FILE_loadatz(name, mem, 0)`, `FILE_loadz(name)`, `BXFILE_size(name)`.
#[cfg(test)]
const FILE_LOAD_INTO: u32 = 0x003e_1bb8;
#[cfg(test)]
const FILE_LOADZ: u32 = 0x003e_1908;
#[cfg(test)]
const FILE_SIZE: u32 = 0x0031_7f98;
/// `ScriptBankSlot_Clear(slot)` / `DataInstanceMan_AddData(manager, name, data, size)`.
#[cfg(test)]
const CLEAR_SLOT: u32 = 0x0027_7f08;
#[cfg(test)]
const ADD_DATA: u32 = 0x0027_5920;
/// `ScriptEngine_EvalChoiceParams(engine, flags)`, `Rand_NextMain()`, `free(ptr)`.
#[cfg(test)]
const EVAL_CHOICE_PARAMS: u32 = 0x0027_bdb8;
#[cfg(test)]
const RAND_NEXT: u32 = 0x0031_77f0;
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
/// The transition objects: `operator_new(size)`, the fade constructor, the wipe constructor
/// `(obj, colour, dx, dy)` and the random wipe's `(obj, colour)`.
#[cfg(test)]
const TRANSITION_NEW: u32 = 0x002e_4ce8;
#[cfg(test)]
const TRANSITION_CTOR: u32 = 0x002e_4d70;
#[cfg(test)]
const WIPE_CTOR: u32 = 0x002e_bba8;
#[cfg(test)]
const CIRCLE_CTOR: u32 = 0x002e_be20;
/// `cWScriptMan_runFunc(manager, section, hash)`.
#[cfg(test)]
const RUN_FUNC: u32 = 0x0030_9e50;
/// `SSXAudioSystem_GetInstance()`, the speech stop `(audio)`, the bank monitor's
/// `StopHandle(monitor, handle, 1)` (`f12` the fade), `ScriptAudio_ReadFields(audio, out)`.
#[cfg(test)]
const AUDIO_INSTANCE: u32 = 0x0028_b180;
#[cfg(test)]
const SPEECH_STOP: u32 = 0x002a_1bd0;
#[cfg(test)]
const STOP_HANDLE: u32 = 0x002a_d5f0;
#[cfg(test)]
const AUDIO_READ_FIELDS: u32 = 0x0027_cc28;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` offsets: the world (`gp - 0x848`), a flag the event object clears, the script file name
/// the engine's startup loads the first bank from.
const GP_WORLD: u32 = 0x848;
const GP_EVENT_FLAG: u32 = 0xa70;
const GP_MAIN_BANK_NAME: u32 = 0x3ac;
/// The world's manager (`+0x84`), its rider table (`+0xc`) and the table's focus manager (`+0xa4`).
const W_MANAGER: u32 = 0x84;
#[cfg(test)]
const M_RIDERS: u32 = 0xc;
#[cfg(test)]
const RIDERS_FOCUS: u32 = 0xa4;

/// The engine's anim and sound bank managers, the size of a NIS list (`tNISList`).
const E_ANIM_BANKS: u32 = 0xa28;
const E_SOUND_BANKS: u32 = 0xa38;
const LIST_SIZE: u32 = 0xcc;
/// The setup-info pool: ten records of 0x14 bytes (four ids and the next record).
const POOL_SIZE: u32 = 0xc8;
const LINK_SIZE: u32 = 0x14;
const LINK_COUNT: u32 = 10;
const LINK_NEXT: u32 = 0x10;
/// `mCurrAttachingBankNum` when no bank is attaching (a finished synchronous load leaves it).
const BANK_STATE_LOADED: i32 = 10;
/// Names `operator_new_named` is given (`.rodata`) and the file name pieces (`.sdata`).
const NAME_POOL: u32 = 0x0048_1bd8;
const NAME_LISTS_A: u32 = 0x0048_1be8;
const NAME_LISTS_B: u32 = 0x0048_1bf8;
const NAME_CHOICES: u32 = 0x0048_1ea0;
const FILTER_PREFIX: u32 = 0x0048_1c08;
const BANK_PREFIX: u32 = 0x0048_1c38;
const EXT_DAT: u32 = 0x004a_34b8;
const EXT_BIG: u32 = 0x004a_34c0;
/// The race track info's name (`+0x34`, inline) and the bank id of the world scripts.
const TRACK_NAME: u32 = 0x34;
const WORLD_BANK: u32 = 1;
/// The cBXString temporaries of `LoadWorldScripts` (0x10 bytes each: the data pointer first).
const STR_NAME: u32 = 0x00;
const STR_PATH: u32 = 0x10;
const STR_TMP: u32 = 0x20;
const STR_TMP2: u32 = 0x30;
const STR_FRAME: u32 = 0x40;
/// The choice flags `EvalChoiceParams` writes (21 words), a category's filter entry (script
/// count, scripts), a script (id, 21 halfword masks at `+0x4`), a master record (priority first).
const CHOICE_FLAGS: u32 = 21;
const CHOICE_FRAME: u32 = 0x60;
const FILTER_ENTRY_SIZE: u32 = 8;
const SCRIPT_SIZE: u32 = 0x30;
const SCRIPT_MASKS: u32 = 0x4;
const MASTER_SIZE: u32 = 12;
const CHOICE_LIST_SIZE: u32 = 0x190;
const CHOICE_LIST_ALIGN: u32 = 0x100;
const BEST_NONE: i32 = 0xffff;

/// The camera manager's guest parts: the cScriptObject id (`+0x4`) and vptr (`+0xc`), the
/// cScriptEntity part (`+0x10`, its vptr first), the nine entity cameras (`+0x1c`, the owner at
/// `+0x10` of each); `mpCameraObjects` (`+0xd0`, typed) for an index past the two.
const V_ENTITY: u32 = 0x4;
const V_VTABLE: u32 = 0xc;
const V_BINDING: u32 = 0x10;
const V_CAM_BINDINGS: u32 = ScriptObjCamMgr::ENTITY_CAMERAS;
const CAM_BINDING_SIZE: u32 = ScriptObjCamMgr::ENTITY_CAMERA_SIZE;
const CAM_BINDING_COUNT: u32 = 9;
const CAM_BINDING_OWNER: u32 = 0x10;
const V_CAMS: u32 = 0xd0;
/// The vtables of the script object base's binding and of the camera manager.
const BINDING_VTABLE: u32 = 0x0048_2360;
const VIEW_VTABLE: u32 = 0x0048_2398;
/// The camera slot value that frees a slot.
const SLOT_FREE: u32 = 9;
/// The frame of active cameras `ScriptView_ReadFields` fills: the count and the list head.
const FRAME_SIZE: u32 = 0x10;
const FRAME_COUNT: u32 = 0x0;
const FRAME_HEAD: u32 = 0x4;
/// An active camera's custom data: the transition kind (byte), colour (byte), hold frames
/// (`i16`) and out frames (`i16` at `+0x4`).
const C_KIND: u32 = 0x0;
const C_COLOUR: u32 = 0x1;
const C_HOLD: u32 = 0x2;
const C_OUT: u32 = 0x4;
/// The transition kind of a cut (no fade), and the first kind that has no colour (the short
/// form).
const KIND_CUT: i8 = 8;
const KIND_SHORT: i8 = 7;
/// A rider script object's anim bank (`+0x1c`): the count (`+0x4`), the entry array (`+0x10`).
const RIDER_BANK: u32 = 0x1c;
const BANK_COUNT: u32 = 0x4;
const BANK_ENTRIES: u32 = 0x10;

/// The event object's guest parts: the cScriptEntity's player (`+0x8`), the cScriptObject base
/// (`+0xc`); `mAbortWorldScripts` (`+0x1c`, 8 bytes each, typed) for an index past the twenty.
const EV_AUDIO: u32 = 0x8;
const EV_BASE: u32 = 0xc;
const EV_ABORTS: u32 = 0x1c;
/// The audio object's output frame (10 words; word 9 says the music stops).
const AUDIO_FRAME: u32 = 0x30;
const AUDIO_FRAME_FLAG: u32 = 0x24;
/// The audio system's bank monitor (`+0x118`: a pointer to the monitor object; the bank is
/// `+0x1d8` into it).
const AUDIO_MONITOR: u32 = 0x118;
const MONITOR_BANK: u32 = 0x1d8;

/// The transition table (`0x481df0`, one code address per kind) and its entries.
const TRANSITION_TABLE: u32 = 0x0048_1df0;
const TRANSITION_KINDS: u32 = 9;
const TRANSITION_FADE: u32 = 0x0027_a51c;
const TRANSITION_WIPE_LEFT: u32 = 0x0027_a550;
const TRANSITION_WIPE_RIGHT: u32 = 0x0027_a568;
const TRANSITION_WIPE_UP: u32 = 0x0027_a58c;
const TRANSITION_WIPE_DOWN: u32 = 0x0027_a5b0;
const TRANSITION_WIPE_RANDOM: u32 = 0x0027_a5d4;
const TRANSITION_WHITE_FADE: u32 = 0x0027_a5f0;
const TRANSITION_NONE: u32 = 0x0027_a654;
const FADE_VTABLE: u32 = 0x0048_80c0;
const FADE_COLOUR: u32 = 0x4;
const ONE: u32 = 0x3f80_0000;

// --- Accessors and forwarders. -----------------------------------------------------------------

/// `void* ScriptData_GetInfo(ScriptData* self)` (0x27c070, `GetSSXScriptHeader`): the script
/// player's `mpDataHeader` (`+0x14`).
pub fn script_data_get_info(c: &mut Cpu, this: u32) -> u32 {
    read_script_player(c, this, |p| p.data_header)
}

/// `void* ScriptView_GetParams(ScriptView* self)` (0x27c888): the script entity's `mpHeader`
/// (`+0x20`).
pub fn script_view_get_params(c: &mut Cpu, this: u32) -> u32 {
    read_script_player_entity(c, this, |e| e.header)
}

/// `void* ScriptCam_GetManualParams(ScriptCam* self)` (0x27c098, `GetSSXCameraManualHeader`): the
/// script entity's `mpHeader` (`+0x20`).
pub fn script_cam_get_manual_params(c: &mut Cpu, this: u32) -> u32 {
    read_script_player_entity(c, this, |e| e.header)
}

/// `int ScriptRider_GetParams(ScriptRider* self)` (0x27c958, `GetSSXActorHeader`): the script
/// entity's `mpHeader` (`+0x20`).
pub fn script_rider_get_params(c: &mut Cpu, this: u32) -> u32 {
    read_script_player_entity(c, this, |e| e.header)
}

/// `void* ScriptData_GetBankList(ScriptData* d)` (0x27c078): `InSeq_GetHeaderExtra(d)`.
pub fn script_data_get_bank_list(c: &mut Cpu, data: u32) -> R<u32> {
    ssx3_game_replay::replaycache::call_a5_get_header_extra(c, data)
}

/// `ScriptEngine_GetInstanceScript(engine, inst)` (0x27a668):
/// `ScriptEngine_GetSeqProcessScript(engine, inst)`.
pub fn script_engine_get_instance_script(c: &mut Cpu, _this: u32, instance: u32) -> R<u32> {
    crate::bxscriptengine::call_get_seq_process_script(c, instance)
}

/// `ScriptEngine_FindAnimBank(engine, id)` (0x279ed8): `ScriptAnimBankMan_FindBank(engine + 0xa28,
/// id)`.
pub fn script_engine_find_anim_bank(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    crate::scanimmgr::call_find_bank(c, this.wrapping_add(E_ANIM_BANKS), id)
}

/// `ScriptEngine_FindSoundBank(engine, id)` (0x279ef8): `ScriptSoundBankMan_FindBank(engine +
/// 0xa38, id)` (the id is the caller's `a1`, left untouched).
pub fn script_engine_find_sound_bank(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    crate::scsndmgr::call_find_bank(c, this.wrapping_add(E_SOUND_BANKS), id)
}

/// `void RiderScriptObj_GetAnimBankEntry(RiderScriptObj* self, int index, int* entry, int*
/// count)` (0x280520): `*count` = field `+4` of the bank at `self + 0x1c`, `*entry` = its entry
/// `index` (array at `+0x10`). The count is stored first (the two output words may alias the
/// bank).
pub fn rider_script_obj_get_anim_bank_entry(
    c: &mut Cpu,
    this: u32,
    index: u32,
    entry: u32,
    count: u32,
) {
    let bank = rd32(c, this.wrapping_add(RIDER_BANK));
    let n = rd32(c, bank.wrapping_add(BANK_COUNT));
    wr32(c, count, n);
    let bank = rd32(c, this.wrapping_add(RIDER_BANK));
    let entries = rd32(c, bank.wrapping_add(BANK_ENTRIES));
    let v = rd32(c, entries.wrapping_add(index << 2));
    wr32(c, entry, v);
}

/// `void ScriptEngine_ListStop(ScriptEngine* self, int i)` (0x2790a0): stop NIS list `i`
/// (`ScriptList_Stop(lists + i * 0xcc, 1)`), and leave script mode when it was the playing list.
pub fn script_engine_list_stop_2(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let lists = read_script_engine(c, this, |e| e.nis_lists);
    let list = lists.wrapping_add(index.wrapping_mul(LIST_SIZE));
    crate::datamanager::call_script_list_stop(c, list, 1, 0, 0)?;
    if read_script_engine(c, this, |e| e.playing_nis_list) as u32 == index {
        crate::ssxscriptengine_3::call_exit_script_mode(c, this)?;
    }
    Ok(())
}

/// The word at `at` through a window on whatever typed object holds it: an index past one of the
/// typed arrays (a state the game never reaches) reads the word it lands on.
fn peek32(c: &mut Cpu, at: u32) -> u32 {
    c.peek_span(at, 4, |c| rd32(c, at))
}

/// `mpCameraObjects[index]` of the camera manager `this` (an index past the two reads the word
/// it lands on).
fn camera_object(c: &mut Cpu, this: u32, index: u32) -> u32 {
    match read_cam_mgr(c, this, |m| m.camera_objects.get(index as usize).copied()) {
        Some(v) => v,
        None => peek32(
            c,
            this.wrapping_add(V_CAMS)
                .wrapping_add(index.wrapping_shl(2)),
        ),
    }
}

/// `mInTransition` of the camera manager `this`.
fn set_in_transition(c: &mut Cpu, this: u32, v: i32) {
    with_cam_mgr(c, this, |m| m.in_transition = v);
}

// --- The camera manager's view object. ---------------------------------------------------------

/// `ScriptViewObj* ScriptViewObj_ctor(ScriptViewObj* self)` (0x281018,
/// `cScriptObjCameraManager`): adopts the camera manager (`ScriptObjCamMgr`) first, then the
/// script object base, the entity at `+0x10`, nine entity cameras (0x14 bytes each from `+0x1c`),
/// the vtables (`+0xc`, `+0x10`), the two camera objects zeroed, every entity camera's owner set
/// to `self`, the transition object cleared, the view index -1 and the object reset.
pub fn script_view_obj_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    adopt_cam_mgr(c, this);
    crate::bxscriptengine::call_script_obj_ctor(c, this, 0)?;
    crate::bxscriptengine::call_binding_ctor(c, this.wrapping_add(V_BINDING))?;
    wr32(c, this.wrapping_add(V_BINDING), BINDING_VTABLE);
    wr32(c, this.wrapping_add(V_VTABLE), VIEW_VTABLE);
    for i in 0..CAM_BINDING_COUNT {
        let binding = this
            .wrapping_add(V_CAM_BINDINGS)
            .wrapping_add(CAM_BINDING_SIZE * i);
        crate::bxscriptengine::call_cam_binding_ctor(c, binding)?;
    }
    for i in 0..CAM_BINDING_COUNT {
        let binding = this
            .wrapping_add(V_CAM_BINDINGS)
            .wrapping_add(CAM_BINDING_SIZE * i);
        wr32(c, binding.wrapping_add(CAM_BINDING_OWNER), this);
    }
    with_cam_mgr(c, this, |m| {
        m.camera_objects = [0; 2];
        m.transition_object = 0;
        m.view_index = -1;
    });
    crate::ssxscriptengine_5::call_view_reset(c, this)?;
    Ok(this)
}

/// `void ScriptViewObj_Deactivate(ScriptViewObj* self, int player)` (0x281400): clear the
/// engine's binding filter of the object's id, release the (up to two) attached camera objects,
/// stop the transition object (kind 9, all float arguments 0), remove the focus box when it is
/// in use, reset the camera manager and deactivate it as a script object.
pub fn script_view_obj_deactivate(c: &mut Cpu, this: u32, _player: u32) -> R<()> {
    let engine = crate::ssxscriptengine_4::call_get_instance(c)?;
    let owner = rd32(c, this.wrapping_add(V_ENTITY));
    crate::ssxscriptengine_4::call_clear_obj_binding_filter(c, engine, owner)?;
    for k in 0..2 {
        let index = read_cam_mgr(c, this, |m| m.attached_camera_object[k]);
        if index >= 0 {
            let cam = camera_object(c, this, index as u32);
            crate::ssxscriptengine_4::call_cam_set_binding(c, cam, 0)?;
            with_cam_mgr(c, this, |m| m.attached_camera_object[k] = -1);
        }
    }
    let fade = read_cam_mgr(c, this, |m| m.transition_object);
    if fade != 0 {
        zero_floats(c);
        crate::bxscriptengine::call_stop_transition(c, fade, u32::MAX, SLOT_FREE)?;
    }
    if read_cam_mgr(c, this, |m| m.use_focus_box) != 0 {
        let gp = c.g[GP][0] as u32;
        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let manager = rd32(c, world.wrapping_add(W_MANAGER));
        let riders = c.read_object::<GameModule, _>(manager, |g| g.ai);
        let focus = c.read_object::<Ai, _>(riders, |a| a.focus_man);
        let focus_box = this.wrapping_add(ScriptObjCamMgr::FOCUS_BOX);
        ssx3_game_ui::focusman::call_focus_man_remove_focus_box(c, focus, focus_box)?;
        with_cam_mgr(c, this, |m| m.use_focus_box = 0);
    }
    crate::ssxscriptengine_5::call_view_reset(c, this)?;
    crate::bxscriptengine::call_script_obj_deactivate(c, this)?;
    Ok(())
}

/// `void ScriptViewObj_CutToShot(ScriptViewObj* self, void* frame, float currFrame)` (0x281c68):
/// switch the script view to the shot node `frame[1]`: the camera slot of the other track is
/// freed (a kind of 7 or more) or its camera's weight set to 0.0, the node's track is bound to
/// the node's value, and when the node plays for a length (not a cut, a non-zero overlap) its
/// transition starts through the transition object (`mpTransitionObject`): the short form for
/// kind 7 and up, the long form with the node's colour, out and hold frames for kinds 1 to 6.
/// `mInTransition` tells whether it started. The node is the block channel's active entry
/// (`BlockEntry`), read once (the callees do not change it; its custom data is script data).
/// The frames count from the node's script start; all of the callee's floats are computed as
/// the old body did (`FpuF32`).
pub fn script_view_obj_cut_to_shot(c: &mut Cpu, this: u32, frame: u32, curr: FpuF32) -> R<()> {
    let node = rd32(c, frame.wrapping_add(FRAME_HEAD));
    let (value, track, start, overlap, custom) = read_block_entry(c, node, |n| {
        (
            n.value as u32,
            n.track as u32,
            n.script_start_frame,
            n.overlap_in_frames,
            n.custom,
        )
    });
    let kind = c.lb(custom.wrapping_add(C_KIND)) as i8;
    for slot in 0..2u32 {
        if slot == track {
            continue;
        }
        if kind < KIND_SHORT {
            let cam = crate::ssxscriptengine_5::call_view_get_slot_cam(c, this, slot)?;
            if cam != 0 {
                crate::ssxscriptengine_9::call_obj_cam_set_weight(c, cam, 0)?;
            }
        } else {
            crate::ssxscriptengine_6::call_bind_cam_slot(c, this, slot, SLOT_FREE)?;
        }
    }
    crate::ssxscriptengine_6::call_bind_cam_slot(c, this, track, value)?;
    if kind == KIND_CUT || overlap == 0 {
        set_in_transition(c, this, 0);
        return Ok(());
    }
    if kind <= 0 {
        set_in_transition(c, this, 1);
        return Ok(());
    }
    let fade = read_cam_mgr(c, this, |m| m.transition_object);
    if fade == 0 {
        set_in_transition(c, this, 0);
        return Ok(());
    }
    set_in_transition(c, this, 1);
    let engine = crate::ssxscriptengine_4::call_get_instance(c)?;
    let process = crate::ssxscriptengine_4::call_get_binding_process(
        c,
        engine,
        this.wrapping_add(V_BINDING),
    )?;
    let start = FpuF32::from_i32(start);
    let frames = curr - start;
    let kind = kind as u32;
    if (kind as i8) >= KIND_SHORT {
        c.f[12] = frames.0;
        c.f[13] = cvt_unsigned(overlap).0;
        c.f[14] = 0;
        c.f[15] = 0;
        crate::bxscriptengine::call_stop_transition(c, fade, process, kind)?;
    } else {
        let out = c.lh(custom.wrapping_add(C_OUT)) as u32 as i32;
        let colour = c.lb(custom.wrapping_add(C_COLOUR)) as u32;
        let hold = c.lh(custom.wrapping_add(C_HOLD)) as u32 as i32;
        crate::bxscriptengine::call_start_transition(
            c,
            fade,
            process,
            kind,
            colour,
            frames.0,
            FpuF32::from_i32(out).0,
            cvt_unsigned(overlap).0,
            FpuF32::from_i32(hold).0,
        )?;
    }
    Ok(())
}

/// `void ScriptViewObj_Apply(ScriptViewObj* self, ScriptView* view, int type, int flags, float
/// currFrame)` (0x2814f8): apply a script view node. Flags bits 2 and 3 (0xc) read the view's
/// camera frame. Bit 2: cut to the shot (`CutToShot`), unless the view has parameters, no beat
/// occurred (`mBeatOccurred`), two or more cameras are active and the first has the cut kind (8):
/// then the cut waits for the beat (`mCutOnBeat` set). Bit 3: with no active cameras, stop the
/// transition object (kind 9) and free both camera slots; otherwise do the pending cut and free
/// the slots whose track no active camera uses. The active cameras are the block channel's
/// entries (`BlockEntry`).
pub fn script_view_obj_apply(c: &mut Cpu, this: u32, view: u32, flags: u32, curr: FpuF32) -> R<()> {
    if flags & 0xc == 0 {
        return Ok(());
    }
    lend(c, FRAME_SIZE, |c, frame| -> R<()> {
        crate::ssxscriptengine_3::call_view_read_fields(c, view, frame)?;
        if flags & 4 != 0 {
            let params = call_view_get_params(c, view)?;
            let mut cut = true;
            if c.lb(params) != 0 {
                let count = rd32(c, frame.wrapping_add(FRAME_COUNT)) as i32;
                let head = rd32(c, frame.wrapping_add(FRAME_HEAD));
                if count >= 2 && read_cam_mgr(c, this, |m| m.beat_occurred) == 0 {
                    let custom = read_block_entry(c, head, |n| n.custom);
                    if c.lb(custom.wrapping_add(C_KIND)) as i8 == KIND_CUT {
                        with_cam_mgr(c, this, |m| m.cut_on_beat = 1);
                        cut = false;
                    }
                }
            }
            if cut {
                call_cut_to_shot(c, this, frame, curr.0)?;
            }
        }
        if flags & 8 != 0 {
            if rd32(c, frame.wrapping_add(FRAME_COUNT)) == 0 {
                let fade = read_cam_mgr(c, this, |m| m.transition_object);
                if fade != 0 {
                    zero_floats(c);
                    crate::bxscriptengine::call_stop_transition(c, fade, u32::MAX, SLOT_FREE)?;
                }
                for slot in 0..2u32 {
                    crate::ssxscriptengine_6::call_bind_cam_slot(c, this, slot, SLOT_FREE)?;
                }
                return Ok(());
            }
            if read_cam_mgr(c, this, |m| m.cut_on_beat) != 0 {
                call_cut_to_shot(c, this, frame, curr.0)?;
                with_cam_mgr(c, this, |m| m.cut_on_beat = 0);
            }
            let mut mask = 0u32;
            let mut node = rd32(c, frame.wrapping_add(FRAME_HEAD));
            while node != 0 {
                let (track, next) = read_block_entry(c, node, |n| (n.track as u32, n.next));
                node = next;
                mask |= 1u32 << (track & 31);
            }
            for slot in 0..2u32 {
                if (mask as i32 >> slot) & 1 == 0 {
                    crate::ssxscriptengine_6::call_bind_cam_slot(c, this, slot, SLOT_FREE)?;
                }
            }
        }
        Ok(())
    })
}

// --- The script event object. ------------------------------------------------------------------

/// `mAbortWorldScripts[i]` of the event object `this`: (hash, section). An index past the twenty
/// (a state the game never reaches) reads the words it lands on.
fn abort_record(c: &mut Cpu, this: u32, i: u32) -> (u32, u32) {
    let typed = read_obj_event(c, this, |e| {
        e.abort_world_scripts
            .get(i as usize)
            .map(|a| (a.hash_id, a.world_section_id as u32))
    });
    typed.unwrap_or_else(|| {
        let at = this.wrapping_add(EV_ABORTS).wrapping_add(i.wrapping_shl(3));
        (peek32(c, at), peek32(c, at.wrapping_add(4)))
    })
}

/// `void ScriptAudioObj_Deactivate(ScriptAudioObj* self, int player)` (0x2807b0,
/// `cScriptObjEvent`): deactivate the base object (`self + 0xc`, for `player`), run the abort
/// world scripts (`mNumAbortWorldScripts` of them, the count read again after each), stop the
/// speech when it was triggered, stop the sound slots that hold a handle and reset all four
/// (handle -1, end flag 0, sound id -1), clear the global at `gp + 0xa70` when the audio fields
/// reader reports so, and clear the object's counters.
pub fn script_audio_obj_deactivate(c: &mut Cpu, this: u32, _player: u32) -> R<()> {
    crate::bxscriptengine::call_script_obj_deactivate(c, this.wrapping_add(EV_BASE))?;
    let gp = c.g[GP][0] as u32;
    if read_obj_event(c, this, |e| e.num_abort_world_scripts) > 0 {
        let mut ran = 0u32;
        loop {
            let manager = the_wscript_man(c);
            let (hash, section) = abort_record(c, this, ran);
            ssx3_game_wscript::wscriptman::call_wscript_man_call_table_function(
                c, manager, section, hash,
            )?;
            ran = ran.wrapping_add(1);
            if ran as i32 >= read_obj_event(c, this, |e| e.num_abort_world_scripts) {
                break;
            }
        }
    }
    if read_obj_event(c, this, |e| e.has_triggered_speech_events) != 0 {
        let _audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
        ssx3_game_sound::soundsys_33::call_ssx_audio_system_return_true_1bd0(c)?;
    }
    for k in 0..4 {
        let handle = read_obj_event(c, this, |e| e.sounds[k].sound_handle);
        if handle >= 0 {
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            let monitor = rd32(c, audio.wrapping_add(AUDIO_MONITOR));
            let bank = rd32(c, monitor).wrapping_add(MONITOR_BANK);
            ssx3_game_sound::bank_lookup::call_bank_monitor_stop_handle(
                c,
                bank,
                handle as u32,
                1,
                0,
            )?;
        }
        with_obj_event(c, this, |e| {
            let sound = &mut e.sounds[k];
            sound.sound_id = -1;
            sound.sound_handle = -1;
            sound.end_sound = 0;
        });
    }
    let audio = rd32(c, this.wrapping_add(EV_AUDIO));
    let flag = lend(c, AUDIO_FRAME, |c, frame| -> R<u32> {
        crate::ssxscriptengine_4::call_audio_read_fields(c, audio, frame)?;
        Ok(rd32(c, frame.wrapping_add(AUDIO_FRAME_FLAG)))
    })?;
    if flag != 0 {
        wr32(c, gp.wrapping_add(GP_EVENT_FLAG), 0);
    }
    with_obj_event(c, this, |e| {
        e.sound_bank_info = 0;
        e.num_abort_world_scripts = 0;
        e.has_triggered_speech_events = 0;
        e.check_for_stop_on_speech_end = 0;
    });
    Ok(())
}

// --- The transition object factory and the chooser. --------------------------------------------

/// `TransitionObj* ScriptEngine_GetTransitionTarget(ScriptEngine*, int kind, int mode)`
/// (0x27a4a0): build the transition effect object for the script's transition `kind` (0 and 8:
/// none, 1: fade, 2 to 5: wipes in four directions, 6: the random wipe, 7: white fade). The
/// colour is red (1, 0, 0, 0) for `mode` 0 and white for `mode` 1; the old body left the stack's
/// previous contents for any other mode, here it is zero. The kind goes through the jump table
/// at `0x481df0` (read from RAM like the original; an entry that is none of the known code
/// addresses halts), and a kind of 9 or more is none. Answers the object, or 0.
pub fn script_engine_get_transition_target(
    c: &mut Cpu,
    _this: u32,
    kind: u32,
    mode: u32,
) -> R<u32> {
    let colour = match mode {
        0 => [ONE, 0, 0, 0],
        1 => [ONE; 4],
        _ => [0; 4],
    };
    if kind >= TRANSITION_KINDS {
        return Ok(0);
    }
    let target = rd32(c, TRANSITION_TABLE.wrapping_add(kind << 2));
    lend(c, 0x20, |c, buf| -> R<u32> {
        for (i, w) in colour.iter().enumerate() {
            wr32(c, buf.wrapping_add(4 * i as u32), *w);
        }
        match target {
            TRANSITION_FADE | TRANSITION_WHITE_FADE => {
                let colour = if target == TRANSITION_FADE {
                    colour
                } else {
                    [ONE; 4]
                };
                let obj = ssx3_game_visualfx::transition_pool::call_transition_alloc(c)?;
                ssx3_game_visualfx::boardwakefx_4::call_transition_effect_ctor(c, obj)?;
                wr32(c, obj, FADE_VTABLE);
                for (i, w) in colour.iter().enumerate() {
                    wr32(c, obj.wrapping_add(FADE_COLOUR + 4 * i as u32), *w);
                }
                Ok(obj)
            }
            TRANSITION_WIPE_LEFT | TRANSITION_WIPE_RIGHT => {
                let dir = if target == TRANSITION_WIPE_LEFT {
                    u32::MAX
                } else {
                    1
                };
                let obj = ssx3_game_visualfx::transition_pool::call_transition_alloc(c)?;
                ssx3_game_visualfx::boardtrailfx_4::call_transition_wipe_ctor(c, obj, buf, dir, 0)
            }
            TRANSITION_WIPE_UP | TRANSITION_WIPE_DOWN => {
                let dir = if target == TRANSITION_WIPE_UP {
                    u32::MAX
                } else {
                    1
                };
                let obj = ssx3_game_visualfx::transition_pool::call_transition_alloc(c)?;
                ssx3_game_visualfx::boardtrailfx_4::call_transition_wipe_ctor(c, obj, buf, 0, dir)
            }
            TRANSITION_WIPE_RANDOM => {
                let obj = ssx3_game_visualfx::transition_pool::call_transition_alloc(c)?;
                ssx3_game_visualfx::boardtrailfx_4::call_transition_effect_ctor_random2(c, obj, buf)
            }
            TRANSITION_NONE => Ok(0),
            _ => {
                let pc = c.pc;
                (c.hooks.fatal)(
                    c,
                    pc,
                    "ScriptEngine_GetTransitionTarget: unknown kind target",
                );
                Err(Unwound)
            }
        }
    })
}

/// `Script* ScriptEngine_ChooseScript(ScriptEngine* self, int category, int main, int support0,
/// int support1)` (0x27b0c0): pick a script of a category for the current game state and the
/// riders at the given AI indices (none when negative). With a filter header (`+0x53c`) and a
/// non-empty entry for the category in the filter table (`+0x540`, 8 bytes per category: the
/// script count and the scripts), evaluate the 21 choice flags (`ScriptEngine_EvalChoiceParams`)
/// and scan the scripts (0x30 bytes: id, then 21 halfword masks at `+0x4`): a script qualifies
/// when every non-zero mask has a bit set in the matching flag word, only the best (lowest)
/// priority of the master table (`+0x530`, 12 bytes per id) is kept (a new best empties the
/// candidate list, a tie appends). The winner is one of the candidates, `Rand_NextMain() % n`
/// (0 with none). The candidate list (100 pointers) is a temporary named allocation.
pub fn script_engine_choose_script(
    c: &mut Cpu,
    this: u32,
    category: u32,
    main: u32,
    support0: u32,
    support1: u32,
) -> R<u32> {
    let (header, table, master) = read_script_engine(c, this, |e| {
        (
            e.filter_table_header,
            e.category_filter_table,
            e.master_table,
        )
    });
    if header == 0 {
        return Ok(0);
    }
    let entry = table.wrapping_add(category.wrapping_mul(FILTER_ENTRY_SIZE));
    if rd32(c, entry) == 0 {
        return Ok(0);
    }
    // The 21 flag words `EvalChoiceParams` fills, read once after the call.
    let flags = lend(
        c,
        CHOICE_FRAME,
        |c, at| -> R<[u32; CHOICE_FLAGS as usize]> {
            // The old body leaves the three indices in `a2`, `a3` and `t0` (the `jal` at 0x27b108).
            // `gcall` would keep the caller's `t0` if the last one were left out, so name all five.
            crate::ssxscriptengine_10::call_eval_choice_params(c, at, main, support0, support1)?;
            let mut flags = [0u32; CHOICE_FLAGS as usize];
            for (k, f) in flags.iter_mut().enumerate() {
                *f = rd32(c, at.wrapping_add(4 * k as u32));
            }
            Ok(flags)
        },
    )?;
    let mut best = BEST_NONE;
    let mut candidates = 0u32;
    let list = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        CHOICE_LIST_SIZE,
        NAME_CHOICES,
        CHOICE_LIST_ALIGN,
        0,
    )?;
    let count = rd32(c, entry) as i32;
    let scripts = rd32(c, entry.wrapping_add(4));
    for i in 0..count.max(0) as u32 {
        let script = scripts.wrapping_add(i.wrapping_mul(SCRIPT_SIZE));
        let id = rd32(c, script);
        let priority = rd32(c, master.wrapping_add(id.wrapping_mul(MASTER_SIZE))) as i32;
        if best < priority {
            continue;
        }
        let mut qualifies = true;
        for k in 0..CHOICE_FLAGS {
            let mask = c.lh(script.wrapping_add(SCRIPT_MASKS + 2 * k)) as u32;
            if mask == 0 {
                continue;
            }
            let word = flags[k as usize];
            if word & mask == 0 {
                qualifies = false;
                break;
            }
        }
        if !qualifies {
            continue;
        }
        if priority < best {
            best = priority;
            candidates = 0;
        }
        wr32(c, list.wrapping_add(candidates << 2), script);
        candidates += 1;
    }
    let chosen = if candidates == 0 {
        0
    } else {
        let r = ssx3_game_bx::bxrandom::call_rand_next_main(c)?;
        rd32(c, list.wrapping_add((r % candidates) << 2))
    };
    if list != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, list)?;
    }
    Ok(chosen)
}

// --- Loading. ----------------------------------------------------------------------------------

/// `void ScriptEngine_LoadBankSync(ScriptEngine* self, int bank, const char* name, int a3, int
/// key, void* mem, ...)` (0x27b268): load a script bank synchronously and attach the data to the
/// bank slot (`+0x628 + bank * 0x10`); a slot already in use is left alone, a failed load clears
/// the slot. The key goes to the slot's `+0x4`. With a buffer (`mem`, the sixth argument) the
/// file loads into it (`FILE_loadatz`), else it loads by itself (`FILE_loadz`) and its size is
/// asked (`BXFILE_size`). `a3` reaches the two single-file calls as their `a1` (the compiled
/// call leaves it there).
pub fn script_engine_load_bank_sync(
    c: &mut Cpu,
    this: u32,
    bank: u32,
    name: u32,
    a3: u32,
    key: u32,
    mem: u32,
) -> R<()> {
    let slot = bank_slot_at(this, bank);
    if read_bank_slot(c, slot, |s| s.attach_handle) != 0 {
        return Ok(());
    }
    with_bank_slot(c, slot, |s| s.data_identifier = key as i32);
    let mut size = 0;
    let data;
    if mem != 0 {
        let read = ssx3_game_sys::eafile::call_adapt_load_file_into(c, name, mem, 0)?;
        data = if read != 0 { mem } else { 0 };
    } else {
        data = ssx3_game_sys::eafile::call_adapt_load_file(c, name, a3)?;
        if data != 0 {
            size = ssx3_game_sys::eafile::call_adapt_get_path_size(c, name)?;
        }
    }
    if data == 0 {
        crate::datamanager::call_script_bank_slot_clear(c, slot)?;
        return Ok(());
    }
    with_script_engine(c, this, |e| e.curr_attaching_bank_num = bank as i32);
    let manager = this.wrapping_add(ScriptEngine::DATA_MANAGER);
    let handle = crate::datamanager::call_data_instance_man_add_data(c, manager, name, data, size)?;
    with_bank_slot(c, slot, |s| {
        s.attach_handle = handle;
        s.dynamic_mem = (mem == 0) as i32;
    });
    with_script_engine(c, this, |e| e.curr_attaching_bank_num = BANK_STATE_LOADED);
    Ok(())
}

/// `void ScriptEngine_LoadWorldScripts(self)` (0x278b98): start loading the current track's
/// script data. The name (a `cBXString` made from the race interface's track info at `+0x34`)
/// gives the filter table's path (`"data/scripts/scdat_big/data/scripts/scfi" + name + ".dat"`):
/// its async load handle goes to `self + 0x538` and, when it started, `self + 0x620` counts one
/// more pending load. The script bank follows: `ScriptEngine_LoadBankAsync(self, 1,
/// "data/scripts/scdat_big/data/scripts/scda" + name + ".big", 0, -1, 0, 0)`. The string
/// temporaries are 0x10-byte objects of the `cBXString` library (still register-level), in lent
/// guest memory as the old frame had them.
pub fn script_engine_load_world_scripts(c: &mut Cpu, this: u32) -> R<()> {
    lend(c, STR_FRAME, |c, base| -> R<()> {
        let name = base.wrapping_add(STR_NAME);
        let path = base.wrapping_add(STR_PATH);
        let tmp = base.wrapping_add(STR_TMP);
        let tmp2 = base.wrapping_add(STR_TMP2);
        let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
        ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, name, track.wrapping_add(TRACK_NAME))?;
        ssx3_game_bx::bxstring::call_bx_string_op_plus_cstr_str(c, tmp, FILTER_PREFIX, name)?;
        ssx3_game_bx::bxstring::call_bx_string_op_plus_str_cstr(c, path, tmp, EXT_DAT)?;
        ssx3_game_bx::bxstring::call_bx_string_dtor(c, tmp, 2)?;
        let file = rd32(c, path);
        let handle = ssx3_game_fe::feasyncfile_3::call_async_file_load_a(c, file, 0)?;
        with_script_engine(c, this, |e| {
            e.filter_table_async_handle = handle;
            if handle != 0 {
                e.num_asyncs = e.num_asyncs.wrapping_add(1);
            }
        });
        ssx3_game_bx::bxstring::call_bx_string_op_plus_cstr_str(c, tmp2, BANK_PREFIX, name)?;
        ssx3_game_bx::bxstring::call_bx_string_op_plus_str_cstr(c, tmp, tmp2, EXT_BIG)?;
        ssx3_game_bx::bxstring::call_bx_string_assign(c, path, tmp)?;
        ssx3_game_bx::bxstring::call_bx_string_dtor(c, tmp, 2)?;
        ssx3_game_bx::bxstring::call_bx_string_dtor(c, tmp2, 2)?;
        let file = rd32(c, path);
        gcall_t(
            c,
            LOAD_BANK_ASYNC,
            [this, WORLD_BANK, file, 0],
            [u32::MAX, 0, 0, 0],
        )?;
        ssx3_game_bx::bxstring::call_bx_string_dtor(c, path, 2)?;
        ssx3_game_bx::bxstring::call_bx_string_dtor(c, name, 2)?;
        Ok(())
    })
}

/// `void ScriptEngine_LoadMainScripts(ScriptEngine* self)` (0x278358): set up the engine's pools.
/// The 200-byte setup-info pool (`mpSetupInfoHeap`: ten 20-byte records, four `-1` ids and the
/// next record, the last one's next null) with its first record as the free list
/// (`mpSetupInfoUnused`); script bank 0 loaded synchronously (`ScriptEngine_LoadBankSync`); the
/// four script objects registered (the two camera managers at `+0x6d0`/`+0x7f0`, the game-state
/// object's `+0x91c`, the event object's `+0x938`); the two NIS list arrays of two lists each
/// (0x1a8 bytes: the count, 12 pad bytes, the lists), `mpNISLists` and `mpIdleLists`, each list
/// pointing back to `self` (the second array with a null word and its index too).
pub fn script_engine_load_main_scripts(c: &mut Cpu, this: u32) -> R<()> {
    let pool = ssx3_game_mem::allocate::call_operator_new_named_a(c, POOL_SIZE, NAME_POOL, 0, 0)?;
    for i in 0..LINK_COUNT {
        let link = pool.wrapping_add(LINK_SIZE * i);
        for w in 0..4 {
            wr32(c, link.wrapping_add(4 * w), u32::MAX);
        }
        wr32(
            c,
            link.wrapping_add(LINK_NEXT),
            pool.wrapping_add(LINK_SIZE * (i + 1)),
        );
    }
    let last_next = pool
        .wrapping_add(LINK_SIZE * (LINK_COUNT - 1))
        .wrapping_add(LINK_NEXT);
    wr32(c, last_next, 0);
    with_script_engine(c, this, |e| {
        e.setup_info_heap = pool;
        e.setup_info_unused = pool;
    });
    let name = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_MAIN_BANK_NAME));
    gcall_t(c, LOAD_BANK_SYNC, [this, 0, name, 0], [u32::MAX, 0, 0, 0])?;
    for at in ScriptEngine::CAM_MGR {
        crate::bxscriptengine::call_script_obj_register(c, this.wrapping_add(at))?;
    }
    crate::bxscriptengine::call_script_obj_register(
        c,
        this.wrapping_add(ScriptEngine::OBJ_GS_OBJECT),
    )?;
    crate::bxscriptengine::call_script_obj_register(
        c,
        this.wrapping_add(ScriptEngine::OBJ_EVENT_OBJECT),
    )?;
    let block = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        2 * LIST_SIZE + 0x10,
        NAME_LISTS_A,
        0,
        0,
    )?;
    wr32(c, block, 2);
    let lists = block.wrapping_add(0x10);
    for i in 0..2 {
        crate::datamanager::call_script_list_ctor(c, lists.wrapping_add(LIST_SIZE * i))?;
    }
    with_script_engine(c, this, |e| e.nis_lists = lists);
    for i in 0..2 {
        wr32(c, lists.wrapping_add(LIST_SIZE * i), this);
    }
    let block = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        2 * LIST_SIZE + 0x10,
        NAME_LISTS_B,
        0,
        0,
    )?;
    wr32(c, block, 2);
    let lists = block.wrapping_add(0x10);
    for i in 0..2 {
        crate::datamanager::call_script_list_ctor(c, lists.wrapping_add(LIST_SIZE * i))?;
    }
    with_script_engine(c, this, |e| e.idle_lists = lists);
    for i in 0..2 {
        let at = lists.wrapping_add(LIST_SIZE * i);
        wr32(c, at, this);
        wr32(c, at.wrapping_add(4), 0);
        wr32(c, at.wrapping_add(8), i);
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_data_get_info(c: &mut Cpu) {
    adapt(c, e_data_get_info)
}

fn e_data_get_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_data_get_info(c, a.w(0))))
}

fn a_view_get_params(c: &mut Cpu) {
    adapt(c, e_view_get_params)
}

fn e_view_get_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_get_params(c, a.w(0))))
}

fn a_cam_get_manual_params(c: &mut Cpu) {
    adapt(c, e_cam_get_manual_params)
}

fn e_cam_get_manual_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_get_manual_params(c, a.w(0))))
}

fn a_rider_get_params(c: &mut Cpu) {
    adapt(c, e_rider_get_params)
}

fn e_rider_get_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_rider_get_params(c, a.w(0))))
}

fn a_data_get_bank_list(c: &mut Cpu) {
    adapt(c, e_data_get_bank_list)
}

fn e_data_get_bank_list(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_data_get_bank_list(c, a.w(0))?))
}

fn a_get_instance_script(c: &mut Cpu) {
    adapt(c, e_get_instance_script)
}

fn e_get_instance_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_instance_script(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_find_anim_bank(c: &mut Cpu) {
    adapt(c, e_find_anim_bank)
}

fn e_find_anim_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_find_anim_bank(c, a.w(0), a.w(1))?))
}

fn a_find_sound_bank(c: &mut Cpu) {
    adapt(c, e_find_sound_bank)
}

fn e_find_sound_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_find_sound_bank(c, a.w(0), a.w(1))?))
}

fn a_rider_get_anim_bank_entry(c: &mut Cpu) {
    adapt(c, e_rider_get_anim_bank_entry)
}

fn e_rider_get_anim_bank_entry(c: &mut Cpu, a: &Args) -> Done {
    rider_script_obj_get_anim_bank_entry(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_list_stop(c: &mut Cpu) {
    adapt(c, e_list_stop)
}

fn e_list_stop(c: &mut Cpu, a: &Args) -> Done {
    script_engine_list_stop_2(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_view_obj_ctor(c: &mut Cpu) {
    adapt(c, e_view_obj_ctor)
}

fn e_view_obj_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_ctor(c, a.w(0))?))
}

fn a_view_obj_deactivate(c: &mut Cpu) {
    adapt(c, e_view_obj_deactivate)
}

fn e_view_obj_deactivate(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_deactivate(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cut_to_shot(c: &mut Cpu) {
    adapt(c, e_cut_to_shot)
}

fn e_cut_to_shot(c: &mut Cpu, a: &Args) -> Done {
    let curr = a.f(0);
    script_view_obj_cut_to_shot(c, a.w(0), a.w(1), curr)?;
    Ok(Out::VOID)
}

fn a_view_obj_apply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let curr = FpuF32(c.f[12]);
    let r = script_view_obj_apply(c, arg(c, 0), arg(c, 1), arg(c, 3), curr);
    done_void(c, ra, r);
}

fn a_audio_obj_deactivate(c: &mut Cpu) {
    adapt(c, e_audio_obj_deactivate)
}

fn e_audio_obj_deactivate(c: &mut Cpu, a: &Args) -> Done {
    script_audio_obj_deactivate(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_get_transition_target(c: &mut Cpu) {
    adapt(c, e_get_transition_target)
}

fn e_get_transition_target(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_transition_target(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_choose_script(c: &mut Cpu) {
    adapt(c, e_choose_script)
}

fn e_choose_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_choose_script(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_load_bank_sync(c: &mut Cpu) {
    adapt(c, e_load_bank_sync)
}

fn e_load_bank_sync(c: &mut Cpu, a: &Args) -> Done {
    script_engine_load_bank_sync(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

fn a_load_world_scripts(c: &mut Cpu) {
    adapt(c, e_load_world_scripts)
}

fn e_load_world_scripts(c: &mut Cpu, a: &Args) -> Done {
    script_engine_load_world_scripts(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_load_main_scripts(c: &mut Cpu) {
    adapt(c, e_load_main_scripts)
}

fn e_load_main_scripts(c: &mut Cpu, a: &Args) -> Done {
    script_engine_load_main_scripts(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptEngine_FindAnimBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_anim_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279ed8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_anim_bank)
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
        let r = script_engine_find_anim_bank(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_FindSoundBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_sound_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279ef8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_sound_bank)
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
        let r = script_engine_find_sound_bank(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetInstanceScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_instance_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027a668;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_instance_script)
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
        let r = script_engine_get_instance_script(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptData_GetInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_get_info(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c070;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_get_info)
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
        let v = script_data_get_info(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptData_GetBankList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_get_bank_list(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_get_bank_list)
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
        let r = script_data_get_bank_list(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptRider_GetParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_params(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_params)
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
        let v = script_rider_get_params(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptView_GetParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_get_params(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c888;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_get_params)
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
        let v = script_view_get_params(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ListStop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_stop(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002790a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_stop)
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
        let r = script_engine_list_stop_2(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetTransitionTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_transition_target(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027a4a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_transition_target)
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
        let r = script_engine_get_transition_target(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_obj_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281018;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_obj_ctor)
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
        let r = script_view_obj_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_CutToShot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cut_to_shot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281c68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cut_to_shot)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let curr = ssx3_game_base::ps2f::FpuF32(f0);
        let r = script_view_obj_cut_to_shot(c, x0, x1, curr);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_1c68, a_cut_to_shot, "ScriptViewObj_CutToShot"),
    (
        0x0027_8358,
        a_load_main_scripts,
        "ScriptEngine_LoadMainScripts",
    ),
    (
        0x0027_a4a0,
        a_get_transition_target,
        "ScriptEngine_GetTransitionTarget",
    ),
    (0x0027_b0c0, a_choose_script, "ScriptEngine_ChooseScript"),
    (0x0027_c070, a_data_get_info, "ScriptData_GetInfo"),
    (
        0x0027_c098,
        a_cam_get_manual_params,
        "ScriptCam_GetManualParams",
    ),
    (0x0027_c888, a_view_get_params, "ScriptView_GetParams"),
    (0x0028_1018, a_view_obj_ctor, "ScriptViewObj_ctor"),
    (
        0x0028_1400,
        a_view_obj_deactivate,
        "ScriptViewObj_Deactivate",
    ),
    (0x0028_14f8, a_view_obj_apply, "ScriptViewObj_Apply"),
    (
        0x0027_8b98,
        a_load_world_scripts,
        "ScriptEngine_LoadWorldScripts",
    ),
    (0x0027_90a0, a_list_stop, "ScriptEngine_ListStop"),
    (0x0027_9ed8, a_find_anim_bank, "ScriptEngine_FindAnimBank"),
    (0x0027_9ef8, a_find_sound_bank, "ScriptEngine_FindSoundBank"),
    (
        0x0027_a668,
        a_get_instance_script,
        "ScriptEngine_GetInstanceScript",
    ),
    (0x0027_b268, a_load_bank_sync, "ScriptEngine_LoadBankSync"),
    (0x0027_c078, a_data_get_bank_list, "ScriptData_GetBankList"),
    (0x0027_c958, a_rider_get_params, "ScriptRider_GetParams"),
    (
        0x0028_0520,
        a_rider_get_anim_bank_entry,
        "RiderScriptObj_GetAnimBankEntry",
    ),
    (
        0x0028_07b0,
        a_audio_obj_deactivate,
        "ScriptAudioObj_Deactivate",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TEST_SP, adopt_stale, maybe_stale};
    use ssx3_game_base::inseq_state::{
        BlockEntry, NODE_PLAYER, ScriptMainNode, ScriptPlayerEntity,
    };
    use ssx3_game_base::script_engine::{ScriptBankInfo, ScriptObjEvent};

    /// The layouts the fixtures write raw (the old bodies read them): the engine's choice tables,
    /// NIS lists and bank slots; the camera manager's transition object, attached cameras,
    /// cut-on-beat and beat flags and focus box flag; a block entry; the event object's sounds,
    /// abort count and speech flag; the world-script manager's word (`gp + 0xce8`).
    const E_MASTER_TABLE: u32 = 0x530;
    const E_FILTER_HEADER: u32 = 0x53c;
    const E_FILTER_TABLE: u32 = 0x540;
    const E_LISTS_A: u32 = 0x54c;
    const E_ACTIVE: u32 = 0x550;
    const E_BANK_SLOTS: u32 = 0x628;
    const SLOT_SHIFT: u32 = 4;
    const SLOT_DATA: u32 = 0x0;
    const V_FADE: u32 = 0xd8;
    const V_CAM_INDEX: u32 = 0xdc;
    const V_CUT_PENDING: u32 = 0xec;
    const V_MUSIC_SYNC: u32 = 0xf0;
    const V_FOCUS_ON: u32 = 0x110;
    const N_TRACK: u32 = 0x4;
    const N_START: u32 = 0x8;
    const N_OVERLAP: u32 = 0x10;
    const N_CUSTOM: u32 = 0x14;
    const N_NEXT: u32 = 0x18;
    const EV_SOUNDS: u32 = 0xbc;
    const EV_ABORT_COUNT: u32 = 0xec;
    const EV_SPEECH: u32 = 0xf0;
    const SOUND_SLOT_SIZE: u32 = 0xc;
    const SOUND_SLOTS: u32 = 4;
    const GP_WSCRIPT_MAN: u32 = 0xce8;

    const SEEDS: u32 = 300;
    /// This file's gate word of the fake callees (the real bodies run when it is off; the magic is
    /// this unit's own, so the fakes of other units chained on the same slots stay out), their
    /// call counter, the word the wrappers store `v0` in, the table of scripted answers (one word
    /// per entry of `FAKED`; `HASHV` means "a pointer from a hash of the call index and target"),
    /// the allocation counter, the answers `ScriptView_ReadFields` and `ScriptAudio_ReadFields`
    /// write through their pointer, the float and `t` register logs of the transition and bank
    /// loading calls (the oracle compares `f12`/`f13` and `a0..a3` only), and the choice flags
    /// `EvalChoiceParams` writes.
    const GATE: u32 = DATA + 0x5700;
    const COUNTER: u32 = GATE + 4;
    const RES: u32 = GATE + 0x20;
    const ANS_TABLE: u32 = GATE + 0x40;
    const NEW_COUNT: u32 = GATE + 0x1b0;
    const ANS_COUNT: u32 = GATE + 0x1c0;
    const ANS_HEAD: u32 = GATE + 0x1c4;
    const ANS_FLAG: u32 = GATE + 0x1c8;
    const F_LOG: u32 = GATE + 0x1d0;
    const T_LOG: u32 = GATE + 0x1f0;
    const FLAG_SRC: u32 = GATE + 0x220;
    const MAGIC: u32 = 0x5e07_0007;
    const HASHV: u32 = 0x5eed_5eed;

    /// The fixture area (`DATA + 0xc000 ..`). Each test lays out its own objects in it.
    const BASE: u32 = DATA + 0xc000;
    /// The engine (0xb00 bytes) and the choice tables after it: the filter table (four entries),
    /// the scripts (four of 0x30 bytes) and the master table (six records of 12 bytes).
    const ENGINE: u32 = BASE;
    const FILTERS: u32 = BASE + 0xb00;
    const SCRIPTS: u32 = BASE + 0xb40;
    const MASTER: u32 = BASE + 0xc20;
    const LISTS: u32 = BASE + 0xc80;
    /// The view object (0x120 bytes), the camera frame (count, head), two nodes with their custom
    /// data, the view's parameters, the view, the fade object, the world, its manager and rider
    /// table.
    const VIEWOBJ: u32 = BASE;
    const INFO: u32 = BASE + 0x200;
    const NODE: u32 = BASE + 0x240;
    const NODE2: u32 = BASE + 0x280;
    const CUSTOM: u32 = BASE + 0x2c0;
    const CUSTOM2: u32 = BASE + 0x2e0;
    const PARAMS: u32 = BASE + 0x300;
    const VIEW: u32 = BASE + 0x320;
    const FADE: u32 = BASE + 0x340;
    const WORLD: u32 = BASE + 0x400;
    const MANAGER: u32 = BASE + 0x500;
    const RIDERS: u32 = BASE + 0x600;
    /// The event object (0x100 bytes), the audio system (0x120) and its monitor.
    const EVENT: u32 = BASE;
    const AUDIO_SYS: u32 = BASE + 0x200;
    const MONITOR: u32 = BASE + 0x340;
    const AUDIO_OBJ: u32 = BASE + 0x400;
    /// The rider object with its bank (and a second bank), the entry array and the output words.
    const RIDER: u32 = BASE;
    const RBANK: u32 = BASE + 0x100;
    const RBANK2: u32 = BASE + 0x180;
    const ENTRIES: u32 = BASE + 0x200;
    const OUT: u32 = BASE + 0x300;
    /// A buffer the bank loader is given and the memory the fake allocator hands out.
    const MEM: u32 = BASE + 0xd00;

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

    /// The argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    /// The stack words below the fixture's `sp` zero: the old frame and the typed scratch read the
    /// same thing wherever a buffer word is read but never written.
    fn zero_stack(c: &mut Cpu) {
        for w in 0..0x100 {
            put32(c, TEST_SP - 4 * (w + 1), 0);
        }
    }

    fn map(_c: &mut Cpu, _r: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0007 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the scripted word for its target, else a pointer from a hash
    /// of the call index and the target (both sides make the same calls in the same order). The
    /// allocator hands out blocks of its own area; the callees that fill a buffer or a string
    /// write the scripted words through their pointer; the transition and bank loading calls log
    /// the registers the oracle does not compare.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let slot = FAKED
            .iter()
            .position(|a| *a == addr)
            .expect("a faked callee");
        let scripted = c.bus.read32(ANS_TABLE + 4 * slot as u32);
        let mut v0 = if scripted == HASHV {
            0x0080_0000 + (h as u32 & 0x3fff0)
        } else {
            scripted
        };
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        match addr {
            STOP_TRANSITION | START_TRANSITION => {
                let at = F_LOG + if addr == START_TRANSITION { 0x10 } else { 0 };
                for i in 0..4 {
                    let f = c.f[12 + i];
                    c.bus.write32(at + 4 * i as u32, f);
                }
            }
            LOAD_BANK_SYNC | LOAD_BANK_ASYNC => {
                let at = T_LOG + if addr == LOAD_BANK_ASYNC { 0x10 } else { 0 };
                for (i, reg) in [T0, T1, T2].into_iter().enumerate() {
                    let t = c.g[reg][0] as u32;
                    c.bus.write32(at + 4 * i as u32, t);
                }
            }
            VIEW_READ_FIELDS => {
                let (count, head) = (c.bus.read32(ANS_COUNT), c.bus.read32(ANS_HEAD));
                c.bus.write32(a1, count);
                c.bus.write32(a1 + 4, head);
            }
            AUDIO_READ_FIELDS => {
                for i in 0..10u32 {
                    let w = fakes::mix(h ^ i as u64) as u32;
                    c.bus.write32(a1 + 4 * i, w);
                }
                let flag = c.bus.read32(ANS_FLAG);
                c.bus.write32(a1 + AUDIO_FRAME_FLAG, flag);
            }
            EVAL_CHOICE_PARAMS => {
                for i in 0..CHOICE_FLAGS {
                    let w = c.bus.read32(FLAG_SRC + 4 * i);
                    c.bus.write32(a1 + 4 * i, w);
                }
                for (i, reg) in [A2, A3, T0].into_iter().enumerate() {
                    let index = c.g[reg][0] as u32;
                    c.bus.write32(T_LOG + 4 * i as u32, index);
                }
            }
            STR_CTOR | STR_PREFIX | STR_CAT | STR_ASSIGN => {
                c.bus.write32(a0, h as u32 | 1);
            }
            NEW_NAMED => {
                let k = c.bus.read32(NEW_COUNT);
                c.bus.write32(NEW_COUNT, k + 1);
                v0 = DATA + 0x2_0000 + 0x400 * k;
            }
            _ => {}
        }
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
            /// this machine, every answer unscripted, the stack below `sp` zeroed.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                for i in 0..FAKED.len() as u32 {
                    c.bus.write32(ANS_TABLE + 4 * i, HASHV);
                }
                for w in [NEW_COUNT, ANS_COUNT, ANS_HEAD, ANS_FLAG] {
                    c.bus.write32(w, 0);
                }
                for w in 0..8 {
                    c.bus.write32(F_LOG + 4 * w, 0);
                    c.bus.write32(T_LOG + 4 * w, 0);
                }
                for w in 0..CHOICE_FLAGS {
                    c.bus.write32(FLAG_SRC + 4 * w, 0);
                }
                zero_stack(c);
            }
        };
    }

    const FAKED: &[u32] = &[
        GET_INSTANCE,
        GET_BINDING_PROCESS,
        STOP_TRANSITION,
        START_TRANSITION,
        CAM_SET_WEIGHT,
        BIND_CAM_SLOT,
        GET_SLOT_CAM,
        VIEW_READ_FIELDS,
        VIEW_GET_PARAMS,
        CUT_TO_SHOT,
        CLEAR_OBJ_BINDING_FILTER,
        CAM_SET_BINDING,
        REMOVE_BOX,
        VIEW_RESET,
        OBJ_DEACTIVATE,
        OBJ_CTOR,
        BINDING_CTOR,
        CAM_BINDING_CTOR,
        ANIM_BANK_FIND,
        SOUND_BANK_FIND,
        HEADER_EXTRA,
        SEQ_PROCESS_SCRIPT,
        NEW_NAMED,
        LOAD_BANK_SYNC,
        LOAD_BANK_ASYNC,
        OBJ_REGISTER,
        LIST_CTOR,
        BE_GET_INSTANCE,
        BE_GET_INTERFACE,
        TRACK_INFO,
        STR_CTOR,
        STR_PREFIX,
        STR_CAT,
        STR_FREE,
        STR_ASSIGN,
        FILE_LOAD,
        LIST_STOP,
        EXIT_SCRIPT_MODE,
        FILE_LOAD_INTO,
        FILE_LOADZ,
        FILE_SIZE,
        CLEAR_SLOT,
        ADD_DATA,
        EVAL_CHOICE_PARAMS,
        RAND_NEXT,
        MEM_FREE,
        TRANSITION_NEW,
        TRANSITION_CTOR,
        WIPE_CTOR,
        CIRCLE_CTOR,
        RUN_FUNC,
        AUDIO_INSTANCE,
        SPEECH_STOP,
        STOP_HANDLE,
        AUDIO_READ_FIELDS,
    ];

    gate_fakes! {
        (fk_get_instance, PV_GET_INSTANCE, GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0027D2E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_binding_process, PV_GET_BINDING_PROCESS, GET_BINDING_PROCESS, ssx3_ee::s07::OVERRIDE_0027D2F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop_transition, PV_STOP_TRANSITION, STOP_TRANSITION, ssx3_ee::s07::OVERRIDE_00282DB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_start_transition, PV_START_TRANSITION, START_TRANSITION, ssx3_ee::s07::OVERRIDE_00282DD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_set_weight, PV_CAM_SET_WEIGHT, CAM_SET_WEIGHT, ssx3_ee::s07::OVERRIDE_0027D788, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bind_cam_slot, PV_BIND_CAM_SLOT, BIND_CAM_SLOT, ssx3_ee::s07::OVERRIDE_00281AC8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_slot_cam, PV_GET_SLOT_CAM, GET_SLOT_CAM, ssx3_ee::s07::OVERRIDE_00281C40, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_read_fields, PV_VIEW_READ_FIELDS, VIEW_READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027C8E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_get_params, PV_VIEW_GET_PARAMS, VIEW_GET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C888, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cut_to_shot, PV_CUT_TO_SHOT, CUT_TO_SHOT, ssx3_ee::s07::OVERRIDE_00281C68, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_clear_obj_binding_filter, PV_CLEAR_OBJ_BINDING_FILTER, CLEAR_OBJ_BINDING_FILTER, ssx3_ee::s07::OVERRIDE_0027D170, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_set_binding, PV_CAM_SET_BINDING, CAM_SET_BINDING, ssx3_ee::s07::OVERRIDE_0027D688, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_remove_box, PV_REMOVE_BOX, REMOVE_BOX, ssx3_ee::s00::OVERRIDE_001033F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_reset, PV_VIEW_RESET, VIEW_RESET, ssx3_ee::s07::OVERRIDE_00281A50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_deactivate, PV_OBJ_DEACTIVATE, OBJ_DEACTIVATE, ssx3_ee::s07::OVERRIDE_00283440, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_ctor, PV_OBJ_CTOR, OBJ_CTOR, ssx3_ee::s07::OVERRIDE_00283200, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_binding_ctor, PV_BINDING_CTOR, BINDING_CTOR, ssx3_ee::s07::OVERRIDE_00282F60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_binding_ctor, PV_CAM_BINDING_CTOR, CAM_BINDING_CTOR, ssx3_ee::s07::OVERRIDE_00283088, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_anim_bank_find, PV_ANIM_BANK_FIND, ANIM_BANK_FIND, ssx3_ee::s07::OVERRIDE_00275718, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sound_bank_find, PV_SOUND_BANK_FIND, SOUND_BANK_FIND, ssx3_ee::s07::OVERRIDE_002836D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_header_extra, PV_HEADER_EXTRA, HEADER_EXTRA, ssx3_ee::s07::OVERRIDE_00274C38, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_seq_process_script, PV_SEQ_PROCESS_SCRIPT, SEQ_PROCESS_SCRIPT, ssx3_ee::s07::OVERRIDE_00282BB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_new_named, PV_NEW_NAMED, NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load_bank_sync, PV_LOAD_BANK_SYNC, LOAD_BANK_SYNC, ssx3_ee::s07::OVERRIDE_0027B268, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load_bank_async, PV_LOAD_BANK_ASYNC, LOAD_BANK_ASYNC, ssx3_ee::s07::OVERRIDE_0027B370, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_register, PV_OBJ_REGISTER, OBJ_REGISTER, ssx3_ee::s07::OVERRIDE_00283298, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_ctor, PV_LIST_CTOR, LIST_CTOR, ssx3_ee::s07::OVERRIDE_00275D10, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_instance, PV_BE_GET_INSTANCE, BE_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_interface, PV_BE_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_track_info, PV_TRACK_INFO, TRACK_INFO, ssx3_ee::s01::OVERRIDE_00144BC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_ctor, PV_STR_CTOR, STR_CTOR, ssx3_ee::s10::OVERRIDE_003182D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_prefix, PV_STR_PREFIX, STR_PREFIX, ssx3_ee::s10::OVERRIDE_003186D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_cat, PV_STR_CAT, STR_CAT, ssx3_ee::s10::OVERRIDE_00318630, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_free, PV_STR_FREE, STR_FREE, ssx3_ee::s10::OVERRIDE_00318260, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_assign, PV_STR_ASSIGN, STR_ASSIGN, ssx3_ee::s10::OVERRIDE_00318448, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_file_load, PV_FILE_LOAD, FILE_LOAD, ssx3_ee::s14::OVERRIDE_003DF690, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_stop, PV_LIST_STOP, LIST_STOP, ssx3_ee::s07::OVERRIDE_00276868, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_exit_script_mode, PV_EXIT_SCRIPT_MODE, EXIT_SCRIPT_MODE, ssx3_ee::s07::OVERRIDE_0027BF90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_file_load_into, PV_FILE_LOAD_INTO, FILE_LOAD_INTO, ssx3_ee::s14::OVERRIDE_003E1BB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_file_loadz, PV_FILE_LOADZ, FILE_LOADZ, ssx3_ee::s14::OVERRIDE_003E1908, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_file_size, PV_FILE_SIZE, FILE_SIZE, ssx3_ee::s10::OVERRIDE_00317F98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_clear_slot, PV_CLEAR_SLOT, CLEAR_SLOT, ssx3_ee::s07::OVERRIDE_00277F08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_add_data, PV_ADD_DATA, ADD_DATA, ssx3_ee::s07::OVERRIDE_00275920, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_eval_choice_params, PV_EVAL_CHOICE_PARAMS, EVAL_CHOICE_PARAMS, ssx3_ee::s07::OVERRIDE_0027BDB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rand_next, PV_RAND_NEXT, RAND_NEXT, ssx3_ee::s10::OVERRIDE_003177F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_transition_new, PV_TRANSITION_NEW, TRANSITION_NEW, ssx3_ee::s09::OVERRIDE_002E4CE8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_transition_ctor, PV_TRANSITION_CTOR, TRANSITION_CTOR, ssx3_ee::s09::OVERRIDE_002E4D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_wipe_ctor, PV_WIPE_CTOR, WIPE_CTOR, ssx3_ee::s09::OVERRIDE_002EBBA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_circle_ctor, PV_CIRCLE_CTOR, CIRCLE_CTOR, ssx3_ee::s09::OVERRIDE_002EBE20, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_run_func, PV_RUN_FUNC, RUN_FUNC, ssx3_ee::s10::OVERRIDE_00309E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_instance, PV_AUDIO_INSTANCE, AUDIO_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_speech_stop, PV_SPEECH_STOP, SPEECH_STOP, ssx3_ee::s08::OVERRIDE_002A1BD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop_handle, PV_STOP_HANDLE, STOP_HANDLE, ssx3_ee::s08::OVERRIDE_002AD5F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_read_fields, PV_AUDIO_READ_FIELDS, AUDIO_READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027CC28, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Script the answer of the callee at `addr`.
    fn ans(c: &mut Cpu, addr: u32, v: u32) {
        let slot = FAKED
            .iter()
            .position(|a| *a == addr)
            .expect("a faked callee");
        c.bus.write32(ANS_TABLE + 4 * slot as u32, v);
    }

    /// A float bit pattern: 1.0, 100.0, -1.0, 0.0 or random.
    fn float(r: &mut Rng) -> u32 {
        let v = r.next_u32();
        pick(r, &[0x3f80_0000, 0x42c8_0000, 0xbf80_0000, 0, v])
    }

    /// The camera node `node` with the custom data `custom`: random words, the given track, the
    /// custom pointer and the next node; the custom data has the kind byte `kind`, a random
    /// colour byte and random hold and out halfwords.
    #[allow(clippy::too_many_arguments)]
    fn node(c: &mut Cpu, r: &mut Rng, node: u32, custom: u32, track: u32, next: u32, kind: u32) {
        noise(c, r, node, 8);
        put32(c, node + N_TRACK, track);
        put32(c, node + N_CUSTOM, custom);
        put32(c, node + N_NEXT, next);
        let (colour, hold, out) = (r.next_u32() & 0xff, r.next_u32() & 0xffff, r.next_u32());
        put32(c, custom, kind | colour << 8 | hold << 16);
        put32(c, custom + C_OUT, out);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// A random object; the word at `+0x14`, `+0x20` is the answer (the four accessors).
    #[test]
    fn data_get_info_boundary() {
        store_v0!(t, a_data_get_info);
        run(t, 0x0027_c070, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
            maybe_stale::<ScriptMainNode>(c, r, BASE - NODE_PLAYER);
        });
    }

    #[test]
    fn view_get_params_boundary() {
        store_v0!(t, a_view_get_params);
        run(t, 0x0027_c888, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
            maybe_stale::<ScriptPlayerEntity>(c, r, BASE);
        });
    }

    #[test]
    fn cam_get_manual_params_boundary() {
        store_v0!(t, a_cam_get_manual_params);
        run(t, 0x0027_c098, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
            maybe_stale::<ScriptPlayerEntity>(c, r, BASE);
        });
    }

    #[test]
    fn rider_get_params_boundary() {
        store_v0!(t, a_rider_get_params);
        run(t, 0x0027_c958, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
            maybe_stale::<ScriptPlayerEntity>(c, r, BASE);
        });
    }

    /// The forwarders: the header call gets `a0` only, a random answer comes back.
    #[test]
    fn data_get_bank_list_boundary() {
        store_v0!(t, a_data_get_bank_list);
        run(t, 0x0027_c078, &|c, r| {
            arm(c);
            let a0 = r.next_u32();
            args(c, &[a0]);
        });
    }

    /// The sequence process script call gets the engine and the instance.
    #[test]
    fn get_instance_script_boundary() {
        store_v0!(t, a_get_instance_script);
        run(t, 0x0027_a668, &|c, r| {
            arm(c);
            let (a0, a1) = (r.next_u32(), r.next_u32());
            args(c, &[a0, a1]);
        });
    }

    /// The anim bank manager (`engine + 0xa28`) gets the id.
    #[test]
    fn find_anim_bank_boundary() {
        store_v0!(t, a_find_anim_bank);
        run(t, 0x0027_9ed8, &|c, r| {
            arm(c);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// The sound bank manager (`engine + 0xa38`) gets the id.
    #[test]
    fn find_sound_bank_boundary() {
        store_v0!(t, a_find_sound_bank);
        run(t, 0x0027_9ef8, &|c, r| {
            arm(c);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// The rider's bank (a second bank behind the count word for the aliased run, where the count
    /// output is the rider's own bank pointer: the entry then comes from the second bank), the
    /// entry index 0, 1, 3 or 7. The count is stored before the entry is read.
    #[test]
    fn rider_get_anim_bank_entry_boundary() {
        run(a_rider_get_anim_bank_entry, 0x0028_0520, &|c, r| {
            arm(c);
            noise(c, r, RIDER, 16);
            put32(c, RIDER + RIDER_BANK, RBANK);
            noise(c, r, RBANK, 8);
            noise(c, r, RBANK2, 8);
            noise(c, r, ENTRIES, 16);
            noise(c, r, OUT, 4);
            put32(c, RBANK + BANK_ENTRIES, ENTRIES);
            put32(c, RBANK2 + BANK_ENTRIES, ENTRIES + 0x20);
            let aliased = pick(r, &[0, 1]);
            if aliased != 0 {
                put32(c, RBANK + BANK_COUNT, RBANK2);
            }
            let index = pick(r, &[0, 1, 3, 7]);
            let count = if aliased != 0 {
                RIDER + RIDER_BANK
            } else {
                OUT + 4
            };
            args(c, &[RIDER, index, OUT, count]);
        });
    }

    /// The list to stop (0, 1 or 2) and the playing list: the same (script mode is left), the
    /// next or a third.
    #[test]
    fn list_stop_boundary() {
        run(a_list_stop, 0x0027_90a0, &|c, r| {
            arm(c);
            noise(c, r, ENGINE, 0x300);
            put32(c, ENGINE + E_LISTS_A, LISTS);
            let index = pick(r, &[0, 1, 2]);
            let playing = pick(r, &[index, index + 1, 5]);
            put32(c, ENGINE + E_ACTIVE, playing);
            args(c, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// The constructor: the object random, the nine camera bindings' owners and the cleared
    /// words written; the base, binding, nine camera binding constructors and the reset called.
    #[test]
    fn view_obj_ctor_boundary() {
        store_v0!(t, a_view_obj_ctor);
        run(t, 0x0028_1018, &|c, r| {
            arm(c);
            noise(c, r, VIEWOBJ, 0x48);
            args(c, &[VIEWOBJ]);
        });
    }

    /// The camera indexes -1, 0, 1 or 2 (a camera freed or not); the fade (stopped with zero
    /// floats or absent); the focus box on or off (the world, manager and rider table chained);
    /// the player random.
    #[test]
    fn view_obj_deactivate_boundary() {
        run(a_view_obj_deactivate, 0x0028_1400, &|c, r| {
            arm(c);
            noise(c, r, VIEWOBJ, 0x48);
            for k in 0..2 {
                let index = pick(r, &[u32::MAX, 0, 1, 2]);
                put32(c, VIEWOBJ + V_CAM_INDEX + 4 * k, index);
            }
            let fade = pick(r, &[0, FADE]);
            put32(c, VIEWOBJ + V_FADE, fade);
            let focus = pick(r, &[0, 1]);
            put32(c, VIEWOBJ + V_FOCUS_ON, focus);
            put32(c, GAME_GP - GP_WORLD, WORLD);
            put32(c, WORLD + W_MANAGER, MANAGER);
            put32(c, MANAGER + M_RIDERS, RIDERS);
            let box_manager = r.next_u32();
            put32(c, RIDERS + RIDERS_FOCUS, box_manager);
            let player = r.next_u32();
            args(c, &[VIEWOBJ, player]);
            maybe_stale::<ScriptObjCamMgr>(c, r, VIEWOBJ);
        });
    }

    /// Every branch of the shot: the track 0, 1, 2 or -1 (one or both other slots handled); the
    /// kind of the node -1, 0, 1, 2, 6, 7, 8, 9 (the slot freed or weighted, no camera answer
    /// for the weight half the time; a cut and kind 0 and below return; the fade object absent or
    /// not); the overlap 0, small, huge or with the top bit set (the unsigned conversion); the
    /// float arguments of the long and the short transition logged through RAM.
    #[test]
    fn view_obj_cut_to_shot_boundary() {
        run(a_cut_to_shot, 0x0028_1c68, &|c, r| {
            arm(c);
            noise(c, r, VIEWOBJ, 0x48);
            let fade = pick(r, &[0, FADE]);
            put32(c, VIEWOBJ + V_FADE, fade);
            put32(c, INFO, 2);
            put32(c, INFO + FRAME_HEAD, NODE);
            let track = pick(r, &[0, 1, 2, u32::MAX]);
            let kind = pick(r, &[0xff, 0, 1, 2, 6, 7, 8, 9]);
            node(c, r, NODE, CUSTOM, track, 0, kind);
            let small = r.next_u32() & 0xffff;
            let start = pick(r, &[0, 3, 100, small]);
            put32(c, NODE + N_START, start);
            let overlap = pick(
                r,
                &[0, 1, 7, 0x8000_0001, 0xffff_fff0, 0x7fff_ffff, 0x0100_0001],
            );
            put32(c, NODE + N_OVERLAP, overlap);
            let cam = pick(r, &[0, HASHV]);
            ans(c, GET_SLOT_CAM, cam);
            args(c, &[VIEWOBJ, INFO]);
            c.f[12] = float(r);
            maybe_stale::<ScriptObjCamMgr>(c, r, VIEWOBJ);
            maybe_stale::<BlockEntry>(c, r, NODE);
        });
    }

    /// The flags 0, 1, 4, 8, 0xc, 0x14 or all (bit 2 cuts to the shot or, with parameters, music
    /// sync off, two cameras and a first camera of kind 8, waits for the beat; bit 3 with no
    /// active camera stops the fade and frees both slots, otherwise runs a pending cut and frees
    /// the slots no node's track uses: the tracks 0, 1, 2, 5, 33 and -1); the camera count 0 to
    /// 3; the view's parameter byte 0, 1 or 0x80.
    #[test]
    fn view_obj_apply_boundary() {
        run(a_view_obj_apply, 0x0028_14f8, &|c, r| {
            arm(c);
            noise(c, r, VIEWOBJ, 0x48);
            let fade = pick(r, &[0, FADE]);
            put32(c, VIEWOBJ + V_FADE, fade);
            let (pending, sync) = (pick(r, &[0, 1]), pick(r, &[0, 1]));
            put32(c, VIEWOBJ + V_CUT_PENDING, pending);
            put32(c, VIEWOBJ + V_MUSIC_SYNC, sync);
            let first_kind = pick(r, &[0, 1, 7, 8, 8]);
            let second_kind = pick(r, &[0, 1, 7, 8]);
            let (t0, t1) = (
                pick(r, &[0, 1, 2, 5, 33, u32::MAX]),
                pick(r, &[0, 1, 2, 5, 33]),
            );
            node(c, r, NODE, CUSTOM, t0, NODE2, first_kind);
            node(c, r, NODE2, CUSTOM2, t1, 0, second_kind);
            let params = pick(r, &[0, 1, 0x80]);
            put32(c, PARAMS, params);
            ans(c, VIEW_GET_PARAMS, PARAMS);
            let count = pick(r, &[0, 1, 2, 3]);
            put32(c, ANS_COUNT, count);
            put32(c, ANS_HEAD, NODE);
            let flags = pick(r, &[0, 1, 4, 8, 0xc, 0x14, 0xffff_ffff, 0x4, 0x8]);
            let kind_arg = r.next_u32();
            args(c, &[VIEWOBJ, VIEW, kind_arg, flags]);
            c.f[12] = float(r);
            maybe_stale::<ScriptObjCamMgr>(c, r, VIEWOBJ);
            maybe_stale::<BlockEntry>(c, r, NODE);
            maybe_stale::<BlockEntry>(c, r, NODE2);
        });
    }

    /// The event object: the abort scripts 0, 1, 3 or a negative count; the speech flag; each
    /// sound slot's handle -1, 0, 5 or large (stopped when not negative, with a zero fade); the
    /// audio fields flag (the global cleared or not); the player random.
    #[test]
    fn audio_obj_deactivate_boundary() {
        run(a_audio_obj_deactivate, 0x0028_07b0, &|c, r| {
            arm(c);
            noise(c, r, EVENT, 0x40);
            put32(c, EVENT + EV_AUDIO, AUDIO_OBJ);
            let aborts = pick(r, &[0xffff_ffff, 0, 1, 3]);
            put32(c, EVENT + EV_ABORT_COUNT, aborts);
            let speech = pick(r, &[0, 1]);
            put32(c, EVENT + EV_SPEECH, speech);
            for k in 0..SOUND_SLOTS {
                let handle = pick(r, &[u32::MAX, 0, 5, 0x7fff_ffff]);
                put32(c, EVENT + EV_SOUNDS + SOUND_SLOT_SIZE * k, handle);
            }
            noise(c, r, AUDIO_SYS, 0x48);
            put32(c, AUDIO_SYS + AUDIO_MONITOR, MONITOR);
            noise(c, r, MONITOR, 4);
            ans(c, AUDIO_INSTANCE, AUDIO_SYS);
            let flag = pick(r, &[0, 1]);
            put32(c, ANS_FLAG, flag);
            let manager = r.next_u32();
            put32(c, GAME_GP + GP_WSCRIPT_MAN, manager);
            let global = r.next_u32() | 1;
            put32(c, GAME_GP + GP_EVENT_FLAG, global);
            let player = r.next_u32();
            args(c, &[EVENT, player]);
            maybe_stale::<ScriptObjEvent>(c, r, EVENT);
        });
    }

    /// The kinds 0 to 8 (every table entry: none, fade, four wipes, the random wipe, the white
    /// fade, none), 9 and 0xfffffff0 (none); the modes 0 (red), 1 (white) and 2 (the old body
    /// reads stale stack words: the stack is zero here, and typed leaves zero). The jump
    /// table holds the game's arms.
    #[test]
    fn get_transition_target_boundary() {
        store_v0!(t, a_get_transition_target);
        run(t, 0x0027_a4a0, &|c, r| {
            crate::difftest::elf_image(c);
            let arms = [
                TRANSITION_NONE,
                TRANSITION_FADE,
                TRANSITION_WIPE_LEFT,
                TRANSITION_WIPE_RIGHT,
                TRANSITION_WIPE_UP,
                TRANSITION_WIPE_DOWN,
                TRANSITION_WIPE_RANDOM,
                TRANSITION_WHITE_FADE,
                TRANSITION_NONE,
            ];
            for (i, target) in arms.into_iter().enumerate() {
                put32(c, TRANSITION_TABLE + 4 * i as u32, target);
            }
            arm(c);
            ans(c, TRANSITION_NEW, DATA + 0x2_1000);
            let kind = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xffff_fff0]);
            let mode = pick(r, &[0, 1, 2]);
            let this = r.next_u32();
            args(c, &[this, kind, mode]);
        });
    }

    /// The filter header absent, a category with no scripts (zero count), a negative count, or
    /// one to four scripts with random masks against random flags and random priorities (a better
    /// priority empties the list, a tie appends, a worse one is skipped, a failing mask
    /// disqualifies); the random pick answered 0, 5 or a pointer (modulo the candidates).
    #[test]
    fn choose_script_boundary() {
        store_v0!(t, a_choose_script);
        run(t, 0x0027_b0c0, &|c, r| {
            arm(c);
            noise(c, r, ENGINE, 0x300);
            let header = pick(r, &[0, 1, 1, 1]);
            put32(c, ENGINE + E_FILTER_HEADER, header);
            put32(c, ENGINE + E_FILTER_TABLE, FILTERS);
            put32(c, ENGINE + E_MASTER_TABLE, MASTER);
            for cat in 0..4 {
                let count = pick(r, &[0, 1, 2, 3, 4, 4, 0xffff_ffff]);
                put32(c, FILTERS + 8 * cat, count);
                put32(c, FILTERS + 8 * cat + 4, SCRIPTS);
            }
            for s in 0..4 {
                let script = SCRIPTS + SCRIPT_SIZE * s;
                let id = pick(r, &[0, 1, 2, 3, 4, 5]);
                put32(c, script, id);
                for k in 0..CHOICE_FLAGS {
                    let mask = pick(r, &[0, 0, 0, 0, 1, 2, 4, 3, 0x8000, 0xffff]);
                    c.bus.write16(script + SCRIPT_MASKS + 2 * k, mask as u16);
                }
            }
            for id in 0..6 {
                let rec = MASTER + MASTER_SIZE * id;
                noise(c, r, rec, 3);
                let priority = pick(r, &[0, 1, 2, 3, 0xffff, 0x10000, 0xffff_fffe]);
                put32(c, rec, priority);
            }
            for k in 0..CHOICE_FLAGS {
                let flag = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 5, 0x8000_0000]);
                put32(c, FLAG_SRC + 4 * k, flag);
            }
            let rand = pick(r, &[HASHV, 0, 5]);
            ans(c, RAND_NEXT, rand);
            let category = pick(r, &[0, 1, 2, 3]);
            let [main, support0, support1] =
                std::array::from_fn(|_| pick(r, &[0, 1, 5, 0xffff_ffff]));
            args(c, &[ENGINE, category, main, support0, support1]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// The bank slot taken (nothing happens) or free; with a buffer (`FILE_loadatz`: answered 0
    /// clears the slot, a pointer loads) or without (`FILE_loadz` answered 0 clears, otherwise
    /// the size is asked); `a3`, the key and the name random (the file calls get `a3`).
    #[test]
    fn load_bank_sync_boundary() {
        run(a_load_bank_sync, 0x0027_b268, &|c, r| {
            arm(c);
            noise(c, r, ENGINE, 0x2c0);
            let bank = pick(r, &[0, 1, 2, 3]);
            let slot = ENGINE + E_BANK_SLOTS + (bank << SLOT_SHIFT);
            let taken = pick(r, &[0, 0, 7]);
            put32(c, slot + SLOT_DATA, taken);
            let mem = pick(r, &[0, MEM]);
            let exists = pick(r, &[0, HASHV]);
            ans(c, FILE_LOAD_INTO, exists);
            let loadz = pick(r, &[0, HASHV]);
            ans(c, FILE_LOADZ, loadz);
            let name = r.next_u32();
            let (a3, key) = (r.next_u32(), r.next_u32());
            args(c, &[ENGINE, bank, name, a3, key, mem]);
            if r.next_u32() % 2 == 0 {
                adopt_stale::<ScriptEngine>(c, ENGINE);
                for i in 0..10 {
                    adopt_stale::<ScriptBankInfo>(c, bank_slot_at(ENGINE, i));
                }
            }
        });
    }

    /// The world scripts: the filter file's async load answered 0 (not counted) or a handle
    /// (counted in `+0x620`); the string library's results written through the temporaries.
    #[test]
    fn load_world_scripts_boundary() {
        run(a_load_world_scripts, 0x0027_8b98, &|c, r| {
            arm(c);
            noise(c, r, ENGINE + 0x500, 0x50);
            let file = pick(r, &[0, HASHV]);
            ans(c, FILE_LOAD, file);
            args(c, &[ENGINE]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// The engine start: the pool and the lists come from the allocator's own area; the bank
    /// loader gets bank 0, the main bank name from `gp + 0x3ac` and `-1, 0, 0` in `t0..t2`
    /// (logged through RAM); the link pool, the lists' back pointers and indexes are compared.
    #[test]
    fn load_main_scripts_boundary() {
        run(a_load_main_scripts, 0x0027_8358, &|c, r| {
            arm(c);
            noise(c, r, ENGINE, 0x2c0);
            let name = r.next_u32();
            put32(c, GAME_GP + GP_MAIN_BANK_NAME, name);
            args(c, &[ENGINE]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }
}
