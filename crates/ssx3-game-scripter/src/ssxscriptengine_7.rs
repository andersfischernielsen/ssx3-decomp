//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-7`): the scripted camera manager (`ScriptViewObj`: its
//! constructor, `Apply` (the in-sequence key event), `CutToShot`, `Deactivate`), the script event
//! object's `Deactivate`, the engine's startup (`LoadMainScripts`, `LoadWorldScripts`,
//! `LoadBankSync`), the transition object factory, the script chooser, the list stop and the
//! small accessors and forwarders.
//!
//! The engine, the view objects and the script nodes stay in guest RAM where the register-level
//! code still reads them, through named offsets:
//!
//! - the engine (`ScriptEngine`): the bank slots (`+0x628`, 0x10 bytes each: the data handle, the
//!   async file, ...), the choice tables (`+0x530` master priorities, `+0x53c` filter header,
//!   `+0x540` filter table), the link pool (`+0x544`, `+0x548`), the script lists (`+0x54c`,
//!   `+0x624`), the view objects (`+0x6d0`), the anim and sound bank managers (`+0xa28`,
//!   `+0xa38`) and the data instance manager (`+0x51c`).
//! - a script view object (`ScriptViewObj`, 0x120 bytes): the entity binding (`+0x10`), nine camera
//!   bindings (`+0x1c`, 0x14 bytes each, the owner at `+0x10` of each), the camera objects
//!   (`+0xd0`), the fade transition object (`+0xd8`), the bound camera indexes (`+0xdc`), whether
//!   a shot started (`+0xe8`), a cut waiting for the beat (`+0xec`), music sync (`+0xf0`), the
//!   focus box (`+0x100`) and its flag (`+0x110`).
//! - a camera manager frame (`GetSSXCameraManagerFrame`): the count of active cameras and the
//!   list head; a node keeps the value (`+0x0`), the track (`+0x4`), the script start frame
//!   (`+0x8`), the overlap frames (`+0x10`), the custom data (`+0x14`: the transition kind,
//!   colour, hold and out frames) and the next node (`+0x18`).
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

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule};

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

/// Run `f` with `size` bytes of scratch stack at `base` (below `sp`, so callees keep off it).
fn scratch<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = saved;
    Ok(r)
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

/// `ScriptEngine_GetInstance()` / `ScriptEngine_GetBindingProcess(engine, binding)`.
const GET_INSTANCE: u32 = 0x0027_d2e8;
const GET_BINDING_PROCESS: u32 = 0x0027_d2f0;
/// `cTransitionMan_StopTransition(obj, timer, mode)` (the short form: kinds 7 and up) and
/// `cTransitionMan_StartTransition(obj, timer, mode, colour)` (the long form), floats in
/// `f12..f15`.
const STOP_TRANSITION: u32 = 0x0028_2db0;
const START_TRANSITION: u32 = 0x0028_2dd0;
/// `ScriptObjCam_SetWeight(cam)` (`f12` the weight).
const CAM_SET_WEIGHT: u32 = 0x0027_d788;
/// `ScriptViewObj_BindCamSlot(this, slot, value)` / `ScriptViewObj_GetSlotCam(this, slot)`.
const BIND_CAM_SLOT: u32 = 0x0028_1ac8;
const GET_SLOT_CAM: u32 = 0x0028_1c40;
/// `ScriptView_ReadFields(view, frame)` / `ScriptView_GetParams(view)`.
const VIEW_READ_FIELDS: u32 = 0x0027_c8e0;
const VIEW_GET_PARAMS: u32 = 0x0027_c888;
/// `ScriptViewObj_CutToShot(this, frame)` (`f12` the current frame).
const CUT_TO_SHOT: u32 = 0x0028_1c68;
/// `ScriptEngine_ClearObjBindingFilter(engine, slot)` / `ScriptObjCam_SetBinding(cam, anim)`.
const CLEAR_OBJ_BINDING_FILTER: u32 = 0x0027_d170;
const CAM_SET_BINDING: u32 = 0x0027_d688;
/// `cFocusMan_removebox(manager, box)`.
const REMOVE_BOX: u32 = 0x0010_33f8;
/// `ScriptViewObj_Reset(this)`.
const VIEW_RESET: u32 = 0x0028_1a50;
/// `ScriptObj_Deactivate(obj, player)`.
const OBJ_DEACTIVATE: u32 = 0x0028_3440;
/// `ScriptObj_ctor(obj, handle)`, `ScriptBinding_ctor(binding)`, `ScriptCamBinding_ctor(binding)`.
const OBJ_CTOR: u32 = 0x0028_3200;
const BINDING_CTOR: u32 = 0x0028_2f60;
const CAM_BINDING_CTOR: u32 = 0x0028_3088;
/// `ScriptAnimBankMan_FindBank(manager, id)` / `ScriptSoundBankMan_FindBank(manager, id)`.
const ANIM_BANK_FIND: u32 = 0x0027_5718;
const SOUND_BANK_FIND: u32 = 0x0028_36d8;
/// `InSeq_GetHeaderExtra(data)` / `ScriptEngine_GetSeqProcessScript(engine, instance)`.
const HEADER_EXTRA: u32 = 0x0027_4c38;
const SEQ_PROCESS_SCRIPT: u32 = 0x0028_2bb0;
/// `operator_new_named(size, name, a2, a3)`.
const NEW_NAMED: u32 = 0x0031_7e30;
/// `ScriptEngine_LoadBankSync(...)` and `ScriptEngine_LoadBankAsync(...)`.
const LOAD_BANK_SYNC: u32 = 0x0027_b268;
const LOAD_BANK_ASYNC: u32 = 0x0027_b370;
/// `ScriptObj_Register(obj)`, `ScriptList_ctor(list)`.
const OBJ_REGISTER: u32 = 0x0028_3298;
const LIST_CTOR: u32 = 0x0027_5d10;
/// `BE_GetInstance()`, `BE_GetInterface(be, 0)`, the race interface's track info.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const TRACK_INFO: u32 = 0x0014_4bc0;
/// The `cBXString` functions: `String(str, cstr)`, `str = prefix + string`, `str = string + cstr`,
/// `~String(str, 2)`, `str = string`.
const STR_CTOR: u32 = 0x0031_82d8;
const STR_PREFIX: u32 = 0x0031_86d0;
const STR_CAT: u32 = 0x0031_8630;
const STR_FREE: u32 = 0x0031_8260;
const STR_ASSIGN: u32 = 0x0031_8448;
/// `AsyncFile_Load(path, 0)`.
const FILE_LOAD: u32 = 0x003d_f690;
/// `ScriptList_Stop(list, 1)` / `ScriptEngine_ExitScriptMode(engine)`.
const LIST_STOP: u32 = 0x0027_6868;
const EXIT_SCRIPT_MODE: u32 = 0x0027_bf90;
/// The synchronous file reads: `FILE_loadatz(name, mem, 0)`, `FILE_loadz(name)`, `BXFILE_size(name)`.
const FILE_LOAD_INTO: u32 = 0x003e_1bb8;
const FILE_LOADZ: u32 = 0x003e_1908;
const FILE_SIZE: u32 = 0x0031_7f98;
/// `ScriptBankSlot_Clear(slot)` / `DataInstanceMan_AddData(manager, name, data, size)`.
const CLEAR_SLOT: u32 = 0x0027_7f08;
const ADD_DATA: u32 = 0x0027_5920;
/// `ScriptEngine_EvalChoiceParams(engine, flags)`, `Rand_NextMain()`, `free(ptr)`.
const EVAL_CHOICE_PARAMS: u32 = 0x0027_bdb8;
const RAND_NEXT: u32 = 0x0031_77f0;
const MEM_FREE: u32 = 0x0031_7e98;
/// The transition objects: `operator_new(size)`, the fade constructor, the wipe constructor
/// `(obj, colour, dx, dy)` and the random wipe's `(obj, colour)`.
const TRANSITION_NEW: u32 = 0x002e_4ce8;
const TRANSITION_CTOR: u32 = 0x002e_4d70;
const WIPE_CTOR: u32 = 0x002e_bba8;
const CIRCLE_CTOR: u32 = 0x002e_be20;
/// `cWScriptMan_runFunc(manager, section, hash)`.
const RUN_FUNC: u32 = 0x0030_9e50;
/// `SSXAudioSystem_GetInstance()`, the speech stop `(audio)`, the bank monitor's
/// `StopHandle(monitor, handle, 1)` (`f12` the fade), `ScriptAudio_ReadFields(audio, out)`.
const AUDIO_INSTANCE: u32 = 0x0028_b180;
const SPEECH_STOP: u32 = 0x002a_1bd0;
const STOP_HANDLE: u32 = 0x002a_d5f0;
const AUDIO_READ_FIELDS: u32 = 0x0027_cc28;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` offsets: the world (`gp - 0x848`), the world script manager, a flag the event object
/// clears, the script file name the engine's startup loads the first bank from.
const GP_WORLD: u32 = 0x848;
const GP_WSCRIPT_MAN: u32 = 0xce8;
const GP_EVENT_FLAG: u32 = 0xa70;
const GP_MAIN_BANK_NAME: u32 = 0x3ac;
/// The world's manager (`+0x84`), its rider table (`+0xc`) and the table's focus manager (`+0xa4`).
const W_MANAGER: u32 = 0x84;
#[cfg(test)]
const M_RIDERS: u32 = 0xc;
#[cfg(test)]
const RIDERS_FOCUS: u32 = 0xa4;

/// The engine.
const E_DATA_INSTANCES: u32 = 0x51c;
const E_MASTER_TABLE: u32 = 0x530;
const E_FILTER_HEADER: u32 = 0x53c;
const E_FILTER_TABLE: u32 = 0x540;
const E_LINK_POOL: u32 = 0x544;
const E_FREE_LINK: u32 = 0x548;
const E_LISTS_A: u32 = 0x54c;
const E_ACTIVE: u32 = 0x550;
const E_LOAD_FILE: u32 = 0x538;
const E_PENDING_LOADS: u32 = 0x620;
const E_LISTS_B: u32 = 0x624;
const E_BANK_SLOTS: u32 = 0x628;
const E_VIEWS: u32 = 0x6d0;
const E_EVENT_OBJ: u32 = 0x91c;
const E_AUDIO_OBJ: u32 = 0x938;
const E_ANIM_BANKS: u32 = 0xa28;
const E_SOUND_BANKS: u32 = 0xa38;
const E_BANK_STATE: u32 = 0xa48;
const VIEW_SIZE: u32 = 0x120;
const LIST_SIZE: u32 = 0xcc;
/// The link pool: ten links of 0x14 bytes (four ids and the next link).
const POOL_SIZE: u32 = 0xc8;
const LINK_SIZE: u32 = 0x14;
const LINK_COUNT: u32 = 10;
const LINK_NEXT: u32 = 0x10;
/// A bank slot: the data handle (`+0x0`), the load key (`+0x4`), the plain-load flag (`+0xc`).
const SLOT_SHIFT: u32 = 4;
const SLOT_DATA: u32 = 0x0;
const SLOT_KEY: u32 = 0x4;
const SLOT_PLAIN: u32 = 0xc;
/// The bank state value a finished synchronous load leaves.
const BANK_STATE_LOADED: u32 = 10;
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

/// A script view object: the entity binding, the camera bindings, the cameras, the fade, ...
const V_ENTITY: u32 = 0x4;
const V_VTABLE: u32 = 0xc;
const V_BINDING: u32 = 0x10;
const V_CAM_BINDINGS: u32 = 0x1c;
const CAM_BINDING_SIZE: u32 = 0x14;
const CAM_BINDING_COUNT: u32 = 9;
const CAM_BINDING_OWNER: u32 = 0x10;
const V_CAMS: u32 = 0xd0;
const V_FADE: u32 = 0xd8;
const V_CAM_INDEX: u32 = 0xdc;
const V_STARTED: u32 = 0xe8;
const V_CUT_PENDING: u32 = 0xec;
const V_MUSIC_SYNC: u32 = 0xf0;
const V_FOCUS_BOX: u32 = 0x100;
const V_FOCUS_ON: u32 = 0x110;
const V_FOCUS_ID: u32 = 0xf8;
const V_CAM_WORDS: u32 = 2;
/// The vtables of the script object base's binding and of the camera manager.
const BINDING_VTABLE: u32 = 0x0048_2360;
const VIEW_VTABLE: u32 = 0x0048_2398;
/// The camera slot value that frees a slot.
const SLOT_FREE: u32 = 9;
/// The frame of active cameras `ScriptView_ReadFields` fills: the count and the list head.
const FRAME_SIZE: u32 = 0x10;
const FRAME_COUNT: u32 = 0x0;
const FRAME_HEAD: u32 = 0x4;
/// An active camera node.
const N_VALUE: u32 = 0x0;
const N_TRACK: u32 = 0x4;
const N_START: u32 = 0x8;
const N_OVERLAP: u32 = 0x10;
const N_CUSTOM: u32 = 0x14;
const N_NEXT: u32 = 0x18;
/// The node's custom data: the transition kind (byte), colour (byte), hold frames (`i16`) and
/// out frames (`i16` at `+0x4`).
const C_KIND: u32 = 0x0;
const C_COLOUR: u32 = 0x1;
const C_HOLD: u32 = 0x2;
const C_OUT: u32 = 0x4;
/// The transition kind of a cut (no fade), and the first kind that has no colour (the short
/// form).
const KIND_CUT: i8 = 8;
const KIND_SHORT: i8 = 7;
/// The scripted camera view's parameters (`+0x20` of the view and the camera).
const VIEW_PARAMS: u32 = 0x20;
const CAM_MANUAL_PARAMS: u32 = 0x20;
const RIDER_PARAMS: u32 = 0x20;
/// `ScriptData`'s info word.
const DATA_INFO: u32 = 0x14;
/// A rider script object's anim bank (`+0x1c`): the count (`+0x4`), the entry array (`+0x10`).
const RIDER_BANK: u32 = 0x1c;
const BANK_COUNT: u32 = 0x4;
const BANK_ENTRIES: u32 = 0x10;

/// The script event object (`ScriptEventObj`): the base object at `+0xc`, the audio object
/// pointer (`+0x8`), the abort world scripts (`+0x1c`: section and hash, 8 bytes each, their
/// count at `+0xec`), the speech flag (`+0xf0`), the four sound slots (`+0xbc`: handle, end flag,
/// sound id, 0xc bytes each), the speech stop check (`+0xf4`) and the sound bank info (`+0xf8`).
const EV_AUDIO: u32 = 0x8;
const EV_BASE: u32 = 0xc;
const EV_ABORTS: u32 = 0x1c;
const EV_SOUNDS: u32 = 0xbc;
const EV_ABORT_COUNT: u32 = 0xec;
const EV_SPEECH: u32 = 0xf0;
const EV_SPEECH_CHECK: u32 = 0xf4;
const EV_SOUND_BANK: u32 = 0xf8;
const SOUND_SLOT_SIZE: u32 = 0xc;
const SOUND_SLOTS: u32 = 4;
const SOUND_HANDLE: u32 = 0x0;
const SOUND_END: u32 = 0x4;
const SOUND_ID: u32 = 0x8;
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
/// The fade object (0x14 bytes: the vtable, then the colour) and the wipe objects (0x1c).
const FADE_SIZE: u32 = 0x14;
const FADE_VTABLE: u32 = 0x0048_80c0;
const FADE_COLOUR: u32 = 0x4;
const WIPE_SIZE: u32 = 0x1c;
const ONE: u32 = 0x3f80_0000;

// --- Accessors and forwarders. -----------------------------------------------------------------

/// `void* ScriptData_GetInfo(ScriptData* self)` (0x27c070): the word at `+0x14`.
pub fn script_data_get_info(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(DATA_INFO))
}

/// `void* ScriptView_GetParams(ScriptView* self)` (0x27c888): the word at `+0x20`.
pub fn script_view_get_params(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(VIEW_PARAMS))
}

/// `void* ScriptCam_GetManualParams(ScriptCam* self)` (0x27c098): the word at `+0x20`.
pub fn script_cam_get_manual_params(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(CAM_MANUAL_PARAMS))
}

/// `int ScriptRider_GetParams(ScriptRider* self)` (0x27c958): the word at `+0x20`.
pub fn script_rider_get_params(c: &mut Cpu, this: u32) -> u32 {
    rd32(c, this.wrapping_add(RIDER_PARAMS))
}

/// `void* ScriptData_GetBankList(ScriptData* d)` (0x27c078): `InSeq_GetHeaderExtra(d)`.
pub fn script_data_get_bank_list(c: &mut Cpu, data: u32) -> R<u32> {
    gcall(c, HEADER_EXTRA, [data])
}

/// `ScriptEngine_GetInstanceScript(engine, inst)` (0x27a668):
/// `ScriptEngine_GetSeqProcessScript(engine, inst)`.
pub fn script_engine_get_instance_script(c: &mut Cpu, this: u32, instance: u32) -> R<u32> {
    gcall(c, SEQ_PROCESS_SCRIPT, [this, instance])
}

/// `ScriptEngine_FindAnimBank(engine, id)` (0x279ed8): `ScriptAnimBankMan_FindBank(engine + 0xa28,
/// id)`.
pub fn script_engine_find_anim_bank(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    gcall(c, ANIM_BANK_FIND, [this.wrapping_add(E_ANIM_BANKS), id])
}

/// `ScriptEngine_FindSoundBank(engine, id)` (0x279ef8): `ScriptSoundBankMan_FindBank(engine +
/// 0xa38, id)` (the id is the caller's `a1`, left untouched).
pub fn script_engine_find_sound_bank(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    gcall(c, SOUND_BANK_FIND, [this.wrapping_add(E_SOUND_BANKS), id])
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
    let lists = rd32(c, this.wrapping_add(E_LISTS_A));
    let list = lists.wrapping_add(index.wrapping_mul(LIST_SIZE));
    gcall(c, LIST_STOP, [list, 1])?;
    if rd32(c, this.wrapping_add(E_ACTIVE)) == index {
        gcall(c, EXIT_SCRIPT_MODE, [this])?;
    }
    Ok(())
}

// --- The camera manager's view object. ---------------------------------------------------------

/// `ScriptViewObj* ScriptViewObj_ctor(ScriptViewObj* self)` (0x281018): the script object base,
/// the binding at `+0x10`, nine camera bindings (0x14 bytes each from `+0x1c`), the vtables
/// (`+0xc`, `+0x10`), the two camera words at `+0xd0`/`+0xd4` zeroed, every binding's owner set
/// to `self`, the fade (`+0xd8`) cleared, the focus id (`+0xf8`) -1 and the object reset.
pub fn script_view_obj_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    gcall(c, OBJ_CTOR, [this, 0])?;
    gcall(c, BINDING_CTOR, [this.wrapping_add(V_BINDING)])?;
    wr32(c, this.wrapping_add(V_BINDING), BINDING_VTABLE);
    wr32(c, this.wrapping_add(V_VTABLE), VIEW_VTABLE);
    for i in 0..CAM_BINDING_COUNT {
        let binding = this
            .wrapping_add(V_CAM_BINDINGS)
            .wrapping_add(CAM_BINDING_SIZE * i);
        gcall(c, CAM_BINDING_CTOR, [binding])?;
    }
    for i in (0..V_CAM_WORDS).rev() {
        wr32(c, this.wrapping_add(V_CAMS + 4 * i), 0);
    }
    for i in 0..CAM_BINDING_COUNT {
        let binding = this
            .wrapping_add(V_CAM_BINDINGS)
            .wrapping_add(CAM_BINDING_SIZE * i);
        wr32(c, binding.wrapping_add(CAM_BINDING_OWNER), this);
    }
    wr32(c, this.wrapping_add(V_FADE), 0);
    wr32(c, this.wrapping_add(V_FOCUS_ID), u32::MAX);
    gcall(c, VIEW_RESET, [this])?;
    Ok(this)
}

/// `void ScriptViewObj_Deactivate(ScriptViewObj* self, int player)` (0x281400): clear the
/// engine's binding filter of the object's owner slot, release the (up to two) camera bindings,
/// stop the fade transition (kind 9, all float arguments 0), remove the focus box when it is on,
/// reset the view object and deactivate it as a script object.
pub fn script_view_obj_deactivate(c: &mut Cpu, this: u32, player: u32) -> R<()> {
    let engine = gcall(c, GET_INSTANCE, [])?;
    let owner = rd32(c, this.wrapping_add(V_ENTITY));
    gcall(c, CLEAR_OBJ_BINDING_FILTER, [engine, owner])?;
    for k in 0..V_CAM_WORDS {
        let at = this.wrapping_add(V_CAM_INDEX + 4 * k);
        let index = rd32(c, at);
        if (index as i32) >= 0 {
            let cam = rd32(
                c,
                this.wrapping_add(V_CAMS)
                    .wrapping_add(index.wrapping_shl(2)),
            );
            gcall(c, CAM_SET_BINDING, [cam, 0])?;
            wr32(c, at, u32::MAX);
        }
    }
    let fade = rd32(c, this.wrapping_add(V_FADE));
    if fade != 0 {
        zero_floats(c);
        gcall(c, STOP_TRANSITION, [fade, u32::MAX, SLOT_FREE])?;
    }
    if rd32(c, this.wrapping_add(V_FOCUS_ON)) != 0 {
        let gp = c.g[GP][0] as u32;
        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let manager = rd32(c, world.wrapping_add(W_MANAGER));
        let riders = c.read_object::<GameModule, _>(manager, |g| g.ai);
        let focus = c.read_object::<Ai, _>(riders, |a| a.focus_man);
        gcall(c, REMOVE_BOX, [focus, this.wrapping_add(V_FOCUS_BOX)])?;
        wr32(c, this.wrapping_add(V_FOCUS_ON), 0);
    }
    gcall(c, VIEW_RESET, [this])?;
    gcall(c, OBJ_DEACTIVATE, [this, player])?;
    Ok(())
}

/// `void ScriptViewObj_CutToShot(ScriptViewObj* self, void* frame, float currFrame)` (0x281c68):
/// switch the script view to the shot node `frame[1]`: the camera slot of the other track is
/// freed (a kind of 7 or more) or its camera's weight set to 0.0, the node's track is bound to
/// the node's value, and when the node plays for a length (not a cut, a non-zero overlap) its
/// transition starts through the fade object (`+0xd8`): the short form for kind 7 and up, the
/// long form with the node's colour, out and hold frames for kinds 1 to 6. `+0xe8` tells whether
/// it started. The frames count from the node's script start; all of the callee's floats are
/// computed as the old body did (`FpuF32`).
pub fn script_view_obj_cut_to_shot(c: &mut Cpu, this: u32, frame: u32, curr: FpuF32) -> R<()> {
    let node = rd32(c, frame.wrapping_add(FRAME_HEAD));
    let track = rd32(c, node.wrapping_add(N_TRACK));
    for slot in 0..2u32 {
        if slot == track {
            continue;
        }
        let custom = rd32(c, node.wrapping_add(N_CUSTOM));
        if (c.lb(custom.wrapping_add(C_KIND)) as i8) < KIND_SHORT {
            let cam = gcall(c, GET_SLOT_CAM, [this, slot])?;
            if cam != 0 {
                c.f[12] = 0;
                gcall(c, CAM_SET_WEIGHT, [cam])?;
            }
        } else {
            gcall(c, BIND_CAM_SLOT, [this, slot, SLOT_FREE])?;
        }
    }
    let value = rd32(c, node.wrapping_add(N_VALUE));
    gcall(c, BIND_CAM_SLOT, [this, track, value])?;
    wr32(c, this.wrapping_add(V_STARTED), 0);
    let custom = rd32(c, node.wrapping_add(N_CUSTOM));
    let kind = c.lb(custom.wrapping_add(C_KIND)) as i8;
    if kind == KIND_CUT {
        return Ok(());
    }
    if rd32(c, node.wrapping_add(N_OVERLAP)) == 0 {
        return Ok(());
    }
    wr32(c, this.wrapping_add(V_STARTED), 1);
    let custom = rd32(c, node.wrapping_add(N_CUSTOM));
    let kind = c.lb(custom.wrapping_add(C_KIND)) as i8;
    if kind <= 0 {
        return Ok(());
    }
    let fade_at = this.wrapping_add(V_FADE);
    if rd32(c, fade_at) == 0 {
        wr32(c, this.wrapping_add(V_STARTED), 0);
        return Ok(());
    }
    let engine = gcall(c, GET_INSTANCE, [])?;
    let process = gcall(
        c,
        GET_BINDING_PROCESS,
        [engine, this.wrapping_add(V_BINDING)],
    )?;
    let start = FpuF32::from_i32(rd32(c, node.wrapping_add(N_START)) as i32);
    let custom = rd32(c, node.wrapping_add(N_CUSTOM));
    let overlap = rd32(c, node.wrapping_add(N_OVERLAP));
    let kind = c.lb(custom.wrapping_add(C_KIND)) as u32;
    let frames = curr - start;
    let fade = rd32(c, fade_at);
    if (kind as i8) >= KIND_SHORT {
        c.f[12] = frames.0;
        c.f[13] = cvt_unsigned(overlap).0;
        c.f[14] = 0;
        c.f[15] = 0;
        gcall(c, STOP_TRANSITION, [fade, process, kind])?;
    } else {
        let out = c.lh(custom.wrapping_add(C_OUT)) as u32 as i32;
        let colour = c.lb(custom.wrapping_add(C_COLOUR)) as u32;
        let hold = c.lh(custom.wrapping_add(C_HOLD)) as u32 as i32;
        c.f[12] = frames.0;
        c.f[13] = FpuF32::from_i32(out).0;
        c.f[14] = cvt_unsigned(overlap).0;
        c.f[15] = FpuF32::from_i32(hold).0;
        gcall(c, START_TRANSITION, [fade, process, kind, colour])?;
    }
    Ok(())
}

/// `void ScriptViewObj_Apply(ScriptViewObj* self, ScriptView* view, int type, int flags, float
/// currFrame)` (0x2814f8): apply a script view node. Flags bits 2 and 3 (0xc) read the view's
/// camera frame. Bit 2: cut to the shot (`CutToShot`), unless the view has parameters, music
/// sync is off (`+0xf0`), two or more cameras are active and the first has the cut kind (8): then
/// the cut waits for the beat (`+0xec` set). Bit 3: with no active cameras, stop the fade (kind 9)
/// and free both camera slots; otherwise do the pending cut and free the slots whose track no
/// active camera uses.
pub fn script_view_obj_apply(c: &mut Cpu, this: u32, view: u32, flags: u32, curr: FpuF32) -> R<()> {
    if flags & 0xc == 0 {
        return Ok(());
    }
    scratch(c, FRAME_SIZE, |c, frame| {
        gcall(c, VIEW_READ_FIELDS, [view, frame])?;
        if flags & 4 != 0 {
            let params = gcall(c, VIEW_GET_PARAMS, [view])?;
            let mut cut = true;
            if c.lb(params) != 0 {
                let count = rd32(c, frame.wrapping_add(FRAME_COUNT)) as i32;
                let head = rd32(c, frame.wrapping_add(FRAME_HEAD));
                if count >= 2 && rd32(c, this.wrapping_add(V_MUSIC_SYNC)) == 0 {
                    let custom = rd32(c, head.wrapping_add(N_CUSTOM));
                    if c.lb(custom.wrapping_add(C_KIND)) as i8 == KIND_CUT {
                        wr32(c, this.wrapping_add(V_CUT_PENDING), 1);
                        cut = false;
                    }
                }
            }
            if cut {
                c.f[12] = curr.0;
                gcall(c, CUT_TO_SHOT, [this, frame])?;
            }
        }
        if flags & 8 != 0 {
            if rd32(c, frame.wrapping_add(FRAME_COUNT)) == 0 {
                let fade = rd32(c, this.wrapping_add(V_FADE));
                if fade != 0 {
                    zero_floats(c);
                    gcall(c, STOP_TRANSITION, [fade, u32::MAX, SLOT_FREE])?;
                }
                for slot in 0..2u32 {
                    gcall(c, BIND_CAM_SLOT, [this, slot, SLOT_FREE])?;
                }
                return Ok(());
            }
            if rd32(c, this.wrapping_add(V_CUT_PENDING)) != 0 {
                c.f[12] = curr.0;
                gcall(c, CUT_TO_SHOT, [this, frame])?;
                wr32(c, this.wrapping_add(V_CUT_PENDING), 0);
            }
            let mut mask = 0u32;
            let mut node = rd32(c, frame.wrapping_add(FRAME_HEAD));
            while node != 0 {
                let track = rd32(c, node.wrapping_add(N_TRACK));
                node = rd32(c, node.wrapping_add(N_NEXT));
                mask |= 1u32 << (track & 31);
            }
            for slot in 0..2u32 {
                if (mask as i32 >> slot) & 1 == 0 {
                    gcall(c, BIND_CAM_SLOT, [this, slot, SLOT_FREE])?;
                }
            }
        }
        Ok(())
    })
}

// --- The script event object. ------------------------------------------------------------------

/// `void ScriptAudioObj_Deactivate(ScriptAudioObj* self, int player)` (0x2807b0): deactivate the
/// base object (`self + 0xc`, for `player`), run the abort world scripts (`+0x1c`, `+0xec` of
/// them), stop the speech when it was triggered, stop the sound slots that hold a handle and
/// reset all four (handle -1, end flag 0, sound id -1), clear the global at `gp + 0xa70` when the
/// audio fields reader reports so, and clear the object's counters.
pub fn script_audio_obj_deactivate(c: &mut Cpu, this: u32, player: u32) -> R<()> {
    gcall(c, OBJ_DEACTIVATE, [this.wrapping_add(EV_BASE), player])?;
    let gp = c.g[GP][0] as u32;
    if (rd32(c, this.wrapping_add(EV_ABORT_COUNT)) as i32) > 0 {
        let mut record = this.wrapping_add(EV_ABORTS);
        let mut ran = 0i32;
        loop {
            ran = ran.wrapping_add(1);
            let manager = rd32(c, gp.wrapping_add(GP_WSCRIPT_MAN));
            let hash = rd32(c, record);
            let section = rd32(c, record.wrapping_add(4));
            gcall(c, RUN_FUNC, [manager, section, hash])?;
            record = record.wrapping_add(8);
            if ran >= rd32(c, this.wrapping_add(EV_ABORT_COUNT)) as i32 {
                break;
            }
        }
    }
    if rd32(c, this.wrapping_add(EV_SPEECH)) != 0 {
        let audio = gcall(c, AUDIO_INSTANCE, [])?;
        gcall(c, SPEECH_STOP, [audio])?;
    }
    for k in 0..SOUND_SLOTS {
        let slot = this
            .wrapping_add(EV_SOUNDS)
            .wrapping_add(SOUND_SLOT_SIZE * k);
        let handle = rd32(c, slot.wrapping_add(SOUND_HANDLE));
        if (handle as i32) >= 0 {
            let audio = gcall(c, AUDIO_INSTANCE, [])?;
            let monitor = rd32(c, audio.wrapping_add(AUDIO_MONITOR));
            let bank = rd32(c, monitor).wrapping_add(MONITOR_BANK);
            c.f[12] = 0;
            gcall(c, STOP_HANDLE, [bank, handle, 1])?;
        }
        wr32(c, slot.wrapping_add(SOUND_ID), u32::MAX);
        wr32(c, slot.wrapping_add(SOUND_HANDLE), u32::MAX);
        wr32(c, slot.wrapping_add(SOUND_END), 0);
    }
    scratch(c, AUDIO_FRAME, |c, frame| {
        let audio = rd32(c, this.wrapping_add(EV_AUDIO));
        gcall(c, AUDIO_READ_FIELDS, [audio, frame])?;
        if rd32(c, frame.wrapping_add(AUDIO_FRAME_FLAG)) != 0 {
            wr32(c, gp.wrapping_add(GP_EVENT_FLAG), 0);
        }
        Ok(())
    })?;
    wr32(c, this.wrapping_add(EV_SOUND_BANK), 0);
    wr32(c, this.wrapping_add(EV_ABORT_COUNT), 0);
    wr32(c, this.wrapping_add(EV_SPEECH), 0);
    wr32(c, this.wrapping_add(EV_SPEECH_CHECK), 0);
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
    scratch(c, 0x20, |c, buf| {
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
                let obj = gcall(c, TRANSITION_NEW, [FADE_SIZE])?;
                gcall(c, TRANSITION_CTOR, [obj])?;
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
                let obj = gcall(c, TRANSITION_NEW, [WIPE_SIZE])?;
                gcall(c, WIPE_CTOR, [obj, buf, dir, 0])
            }
            TRANSITION_WIPE_UP | TRANSITION_WIPE_DOWN => {
                let dir = if target == TRANSITION_WIPE_UP {
                    u32::MAX
                } else {
                    1
                };
                let obj = gcall(c, TRANSITION_NEW, [WIPE_SIZE])?;
                gcall(c, WIPE_CTOR, [obj, buf, 0, dir])
            }
            TRANSITION_WIPE_RANDOM => {
                let obj = gcall(c, TRANSITION_NEW, [WIPE_SIZE])?;
                gcall(c, CIRCLE_CTOR, [obj, buf])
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
    if rd32(c, this.wrapping_add(E_FILTER_HEADER)) == 0 {
        return Ok(0);
    }
    let table = rd32(c, this.wrapping_add(E_FILTER_TABLE));
    let entry = table.wrapping_add(category.wrapping_mul(FILTER_ENTRY_SIZE));
    if rd32(c, entry) == 0 {
        return Ok(0);
    }
    scratch(c, CHOICE_FRAME, |c, flags| {
        // The old body leaves the three indices in `a2`, `a3` and `t0` (the `jal` at 0x27b108).
        // `gcall` would keep the caller's `t0` if the last one were left out, so name all five.
        gcall(
            c,
            EVAL_CHOICE_PARAMS,
            [this, flags, main, support0, support1],
        )?;
        let mut best = BEST_NONE;
        let mut candidates = 0u32;
        let list = gcall(
            c,
            NEW_NAMED,
            [CHOICE_LIST_SIZE, NAME_CHOICES, CHOICE_LIST_ALIGN, 0],
        )?;
        let table = rd32(c, this.wrapping_add(E_FILTER_TABLE));
        let entry = table.wrapping_add(category.wrapping_mul(FILTER_ENTRY_SIZE));
        let count = rd32(c, entry) as i32;
        let scripts = rd32(c, entry.wrapping_add(4));
        let master = rd32(c, this.wrapping_add(E_MASTER_TABLE));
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
                let word = rd32(c, flags.wrapping_add(4 * k));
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
            let r = gcall(c, RAND_NEXT, [])?;
            rd32(c, list.wrapping_add((r % candidates) << 2))
        };
        if list != 0 {
            gcall(c, MEM_FREE, [list])?;
        }
        Ok(chosen)
    })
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
    let slot = this
        .wrapping_add(bank.wrapping_shl(SLOT_SHIFT))
        .wrapping_add(E_BANK_SLOTS);
    if rd32(c, slot.wrapping_add(SLOT_DATA)) != 0 {
        return Ok(());
    }
    wr32(c, slot.wrapping_add(SLOT_KEY), key);
    let mut size = 0;
    let data;
    if mem != 0 {
        let read = gcall(c, FILE_LOAD_INTO, [name, mem, 0])?;
        data = if read != 0 { mem } else { 0 };
    } else {
        data = gcall(c, FILE_LOADZ, [name, a3])?;
        if data != 0 {
            size = gcall(c, FILE_SIZE, [name, a3])?;
        }
    }
    if data == 0 {
        gcall(c, CLEAR_SLOT, [slot])?;
        return Ok(());
    }
    wr32(c, this.wrapping_add(E_BANK_STATE), bank);
    let handle = gcall(
        c,
        ADD_DATA,
        [this.wrapping_add(E_DATA_INSTANCES), name, data, size],
    )?;
    wr32(c, slot.wrapping_add(SLOT_DATA), handle);
    wr32(c, this.wrapping_add(E_BANK_STATE), BANK_STATE_LOADED);
    wr32(c, slot.wrapping_add(SLOT_PLAIN), 1);
    if mem != 0 {
        wr32(c, slot.wrapping_add(SLOT_PLAIN), 0);
    }
    Ok(())
}

/// `void ScriptEngine_LoadWorldScripts(self)` (0x278b98): start loading the current track's
/// script data. The name (a `cBXString` made from the race interface's track info at `+0x34`)
/// gives the filter table's path (`"data/scripts/scdat_big/data/scripts/scfi" + name + ".dat"`):
/// its async load handle goes to `self + 0x538` and, when it started, `self + 0x620` counts one
/// more pending load. The script bank follows: `ScriptEngine_LoadBankAsync(self, 1,
/// "data/scripts/scdat_big/data/scripts/scda" + name + ".big", 0, -1, 0, 0)`. The string
/// temporaries are 0x10-byte objects of the `cBXString` library (still register-level), laid on
/// the scratch stack as the old frame had them.
pub fn script_engine_load_world_scripts(c: &mut Cpu, this: u32) -> R<()> {
    scratch(c, STR_FRAME, |c, base| {
        let name = base.wrapping_add(STR_NAME);
        let path = base.wrapping_add(STR_PATH);
        let tmp = base.wrapping_add(STR_TMP);
        let tmp2 = base.wrapping_add(STR_TMP2);
        let be = gcall(c, BE_GET_INSTANCE, [])?;
        let interface = gcall(c, BE_GET_INTERFACE, [be, 0])?;
        let track = gcall(c, TRACK_INFO, [interface])?;
        gcall(c, STR_CTOR, [name, track.wrapping_add(TRACK_NAME)])?;
        gcall(c, STR_PREFIX, [tmp, FILTER_PREFIX, name])?;
        gcall(c, STR_CAT, [path, tmp, EXT_DAT])?;
        gcall(c, STR_FREE, [tmp, 2])?;
        let file = rd32(c, path);
        let handle = gcall(c, FILE_LOAD, [file, 0])?;
        wr32(c, this.wrapping_add(E_LOAD_FILE), handle);
        if handle != 0 {
            let pending = rd32(c, this.wrapping_add(E_PENDING_LOADS));
            wr32(
                c,
                this.wrapping_add(E_PENDING_LOADS),
                pending.wrapping_add(1),
            );
        }
        gcall(c, STR_PREFIX, [tmp2, BANK_PREFIX, name])?;
        gcall(c, STR_CAT, [tmp, tmp2, EXT_BIG])?;
        gcall(c, STR_ASSIGN, [path, tmp])?;
        gcall(c, STR_FREE, [tmp, 2])?;
        gcall(c, STR_FREE, [tmp2, 2])?;
        let file = rd32(c, path);
        gcall_t(
            c,
            LOAD_BANK_ASYNC,
            [this, WORLD_BANK, file, 0],
            [u32::MAX, 0, 0, 0],
        )?;
        gcall(c, STR_FREE, [path, 2])?;
        gcall(c, STR_FREE, [name, 2])?;
        Ok(())
    })
}

/// `void ScriptEngine_LoadMainScripts(ScriptEngine* self)` (0x278358): set up the engine's pools.
/// The 200-byte link pool (`+0x544`: ten 20-byte links, four `-1` ids and the next link, the last
/// one's next null) with its first link as the free link (`+0x548`); script bank 0 loaded
/// synchronously (`ScriptEngine_LoadBankSync`); the four script objects registered (the two view
/// objects at `+0x6d0`, the event object `+0x91c`, the audio object `+0x938`); the two
/// `ScriptList` arrays of two lists each (0x1a8 bytes: the count, 12 pad bytes, the lists), at
/// `+0x54c` and `+0x624`, each list pointing back to `self` (the second array with a null word and
/// its index too).
pub fn script_engine_load_main_scripts(c: &mut Cpu, this: u32) -> R<()> {
    let pool = gcall(c, NEW_NAMED, [POOL_SIZE, NAME_POOL, 0, 0])?;
    wr32(c, this.wrapping_add(E_LINK_POOL), pool);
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
    wr32(c, this.wrapping_add(E_FREE_LINK), pool);
    let name = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_MAIN_BANK_NAME));
    gcall_t(c, LOAD_BANK_SYNC, [this, 0, name, 0], [u32::MAX, 0, 0, 0])?;
    for i in 0..2 {
        gcall(
            c,
            OBJ_REGISTER,
            [this.wrapping_add(E_VIEWS + VIEW_SIZE * i)],
        )?;
    }
    gcall(c, OBJ_REGISTER, [this.wrapping_add(E_EVENT_OBJ)])?;
    gcall(c, OBJ_REGISTER, [this.wrapping_add(E_AUDIO_OBJ)])?;
    let block = gcall(c, NEW_NAMED, [2 * LIST_SIZE + 0x10, NAME_LISTS_A, 0, 0])?;
    wr32(c, block, 2);
    let lists = block.wrapping_add(0x10);
    for i in 0..2 {
        gcall(c, LIST_CTOR, [lists.wrapping_add(LIST_SIZE * i)])?;
    }
    wr32(c, this.wrapping_add(E_LISTS_A), lists);
    for i in 0..2 {
        let at = rd32(c, this.wrapping_add(E_LISTS_A)).wrapping_add(LIST_SIZE * i);
        wr32(c, at, this);
    }
    let block = gcall(c, NEW_NAMED, [2 * LIST_SIZE + 0x10, NAME_LISTS_B, 0, 0])?;
    wr32(c, block, 2);
    let lists = block.wrapping_add(0x10);
    for i in 0..2 {
        gcall(c, LIST_CTOR, [lists.wrapping_add(LIST_SIZE * i)])?;
    }
    wr32(c, this.wrapping_add(E_LISTS_B), lists);
    for i in 0..2 {
        let at = rd32(c, this.wrapping_add(E_LISTS_B)).wrapping_add(LIST_SIZE * i);
        wr32(c, at, this);
        wr32(c, at.wrapping_add(4), 0);
        wr32(c, at.wrapping_add(8), i);
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_data_get_info(c: &mut Cpu) {
    let v = script_data_get_info(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_view_get_params(c: &mut Cpu) {
    let v = script_view_get_params(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_cam_get_manual_params(c: &mut Cpu) {
    let v = script_cam_get_manual_params(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_rider_get_params(c: &mut Cpu) {
    let v = script_rider_get_params(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_data_get_bank_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_data_get_bank_list(c, arg(c, 0));
    done(c, ra, r);
}

fn a_get_instance_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_get_instance_script(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_find_anim_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_find_anim_bank(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_find_sound_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_find_sound_bank(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_rider_get_anim_bank_entry(c: &mut Cpu) {
    rider_script_obj_get_anim_bank_entry(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_list_stop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_list_stop_2(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_view_obj_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_view_obj_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_view_obj_deactivate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_view_obj_deactivate(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_cut_to_shot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let curr = FpuF32(c.f[12]);
    let r = script_view_obj_cut_to_shot(c, arg(c, 0), arg(c, 1), curr);
    done_void(c, ra, r);
}

fn a_view_obj_apply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let curr = FpuF32(c.f[12]);
    let r = script_view_obj_apply(c, arg(c, 0), arg(c, 1), arg(c, 3), curr);
    done_void(c, ra, r);
}

fn a_audio_obj_deactivate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_audio_obj_deactivate(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_get_transition_target(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_get_transition_target(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_choose_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_choose_script(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

fn a_load_bank_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_load_bank_sync(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_void(c, ra, r);
}

fn a_load_world_scripts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_load_world_scripts(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_load_main_scripts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = script_engine_load_main_scripts(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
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
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TEST_SP};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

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
    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            old,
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
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, &$prev, $generated);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine, every answer unscripted, the stack below `sp` zeroed.
            fn arm(c: &mut Cpu) {
                $( hook(addr_of_mut!($slot), $fake, &$prev); )*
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
        (fk_get_instance, PV_GET_INSTANCE, GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0027D2E8, ssx3_ee::s07::f_0027d2e8__generated),
        (fk_get_binding_process, PV_GET_BINDING_PROCESS, GET_BINDING_PROCESS, ssx3_ee::s07::OVERRIDE_0027D2F0, ssx3_ee::s07::f_0027d2f0__generated),
        (fk_stop_transition, PV_STOP_TRANSITION, STOP_TRANSITION, ssx3_ee::s07::OVERRIDE_00282DB0, ssx3_ee::s07::f_00282db0__generated),
        (fk_start_transition, PV_START_TRANSITION, START_TRANSITION, ssx3_ee::s07::OVERRIDE_00282DD0, ssx3_ee::s07::f_00282dd0__generated),
        (fk_cam_set_weight, PV_CAM_SET_WEIGHT, CAM_SET_WEIGHT, ssx3_ee::s07::OVERRIDE_0027D788, ssx3_ee::s07::f_0027d788__generated),
        (fk_bind_cam_slot, PV_BIND_CAM_SLOT, BIND_CAM_SLOT, ssx3_ee::s07::OVERRIDE_00281AC8, ssx3_ee::s07::f_00281ac8__generated),
        (fk_get_slot_cam, PV_GET_SLOT_CAM, GET_SLOT_CAM, ssx3_ee::s07::OVERRIDE_00281C40, ssx3_ee::s07::f_00281c40__generated),
        (fk_view_read_fields, PV_VIEW_READ_FIELDS, VIEW_READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027C8E0, ssx3_ee::s07::f_0027c8e0__generated),
        (fk_view_get_params, PV_VIEW_GET_PARAMS, VIEW_GET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C888, ssx3_ee::s07::f_0027c888__generated),
        (fk_cut_to_shot, PV_CUT_TO_SHOT, CUT_TO_SHOT, ssx3_ee::s07::OVERRIDE_00281C68, ssx3_ee::s07::f_00281c68__generated),
        (fk_clear_obj_binding_filter, PV_CLEAR_OBJ_BINDING_FILTER, CLEAR_OBJ_BINDING_FILTER, ssx3_ee::s07::OVERRIDE_0027D170, ssx3_ee::s07::f_0027d170__generated),
        (fk_cam_set_binding, PV_CAM_SET_BINDING, CAM_SET_BINDING, ssx3_ee::s07::OVERRIDE_0027D688, ssx3_ee::s07::f_0027d688__generated),
        (fk_remove_box, PV_REMOVE_BOX, REMOVE_BOX, ssx3_ee::s00::OVERRIDE_001033F8, ssx3_ee::s00::f_001033f8__generated),
        (fk_view_reset, PV_VIEW_RESET, VIEW_RESET, ssx3_ee::s07::OVERRIDE_00281A50, ssx3_ee::s07::f_00281a50__generated),
        (fk_obj_deactivate, PV_OBJ_DEACTIVATE, OBJ_DEACTIVATE, ssx3_ee::s07::OVERRIDE_00283440, ssx3_ee::s07::f_00283440__generated),
        (fk_obj_ctor, PV_OBJ_CTOR, OBJ_CTOR, ssx3_ee::s07::OVERRIDE_00283200, ssx3_ee::s07::f_00283200__generated),
        (fk_binding_ctor, PV_BINDING_CTOR, BINDING_CTOR, ssx3_ee::s07::OVERRIDE_00282F60, ssx3_ee::s07::f_00282f60__generated),
        (fk_cam_binding_ctor, PV_CAM_BINDING_CTOR, CAM_BINDING_CTOR, ssx3_ee::s07::OVERRIDE_00283088, ssx3_ee::s07::f_00283088__generated),
        (fk_anim_bank_find, PV_ANIM_BANK_FIND, ANIM_BANK_FIND, ssx3_ee::s07::OVERRIDE_00275718, ssx3_ee::s07::f_00275718__generated),
        (fk_sound_bank_find, PV_SOUND_BANK_FIND, SOUND_BANK_FIND, ssx3_ee::s07::OVERRIDE_002836D8, ssx3_ee::s07::f_002836d8__generated),
        (fk_header_extra, PV_HEADER_EXTRA, HEADER_EXTRA, ssx3_ee::s07::OVERRIDE_00274C38, ssx3_ee::s07::f_00274c38__generated),
        (fk_seq_process_script, PV_SEQ_PROCESS_SCRIPT, SEQ_PROCESS_SCRIPT, ssx3_ee::s07::OVERRIDE_00282BB0, ssx3_ee::s07::f_00282bb0__generated),
        (fk_new_named, PV_NEW_NAMED, NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_ee::s10::f_00317e30__generated),
        (fk_load_bank_sync, PV_LOAD_BANK_SYNC, LOAD_BANK_SYNC, ssx3_ee::s07::OVERRIDE_0027B268, ssx3_ee::s07::f_0027b268__generated),
        (fk_load_bank_async, PV_LOAD_BANK_ASYNC, LOAD_BANK_ASYNC, ssx3_ee::s07::OVERRIDE_0027B370, ssx3_ee::s07::f_0027b370__generated),
        (fk_obj_register, PV_OBJ_REGISTER, OBJ_REGISTER, ssx3_ee::s07::OVERRIDE_00283298, ssx3_ee::s07::f_00283298__generated),
        (fk_list_ctor, PV_LIST_CTOR, LIST_CTOR, ssx3_ee::s07::OVERRIDE_00275D10, ssx3_ee::s07::f_00275d10__generated),
        (fk_be_get_instance, PV_BE_GET_INSTANCE, BE_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_ee::s01::f_0014dc80__generated),
        (fk_be_get_interface, PV_BE_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_ee::s01::f_0014dd58__generated),
        (fk_track_info, PV_TRACK_INFO, TRACK_INFO, ssx3_ee::s01::OVERRIDE_00144BC0, ssx3_ee::s01::f_00144bc0__generated),
        (fk_str_ctor, PV_STR_CTOR, STR_CTOR, ssx3_ee::s10::OVERRIDE_003182D8, ssx3_ee::s10::f_003182d8__generated),
        (fk_str_prefix, PV_STR_PREFIX, STR_PREFIX, ssx3_ee::s10::OVERRIDE_003186D0, ssx3_ee::s10::f_003186d0__generated),
        (fk_str_cat, PV_STR_CAT, STR_CAT, ssx3_ee::s10::OVERRIDE_00318630, ssx3_ee::s10::f_00318630__generated),
        (fk_str_free, PV_STR_FREE, STR_FREE, ssx3_ee::s10::OVERRIDE_00318260, ssx3_ee::s10::f_00318260__generated),
        (fk_str_assign, PV_STR_ASSIGN, STR_ASSIGN, ssx3_ee::s10::OVERRIDE_00318448, ssx3_ee::s10::f_00318448__generated),
        (fk_file_load, PV_FILE_LOAD, FILE_LOAD, ssx3_ee::s14::OVERRIDE_003DF690, ssx3_ee::s14::f_003df690__generated),
        (fk_list_stop, PV_LIST_STOP, LIST_STOP, ssx3_ee::s07::OVERRIDE_00276868, ssx3_ee::s07::f_00276868__generated),
        (fk_exit_script_mode, PV_EXIT_SCRIPT_MODE, EXIT_SCRIPT_MODE, ssx3_ee::s07::OVERRIDE_0027BF90, ssx3_ee::s07::f_0027bf90__generated),
        (fk_file_load_into, PV_FILE_LOAD_INTO, FILE_LOAD_INTO, ssx3_ee::s14::OVERRIDE_003E1BB8, ssx3_ee::s14::f_003e1bb8__generated),
        (fk_file_loadz, PV_FILE_LOADZ, FILE_LOADZ, ssx3_ee::s14::OVERRIDE_003E1908, ssx3_ee::s14::f_003e1908__generated),
        (fk_file_size, PV_FILE_SIZE, FILE_SIZE, ssx3_ee::s10::OVERRIDE_00317F98, ssx3_ee::s10::f_00317f98__generated),
        (fk_clear_slot, PV_CLEAR_SLOT, CLEAR_SLOT, ssx3_ee::s07::OVERRIDE_00277F08, ssx3_ee::s07::f_00277f08__generated),
        (fk_add_data, PV_ADD_DATA, ADD_DATA, ssx3_ee::s07::OVERRIDE_00275920, ssx3_ee::s07::f_00275920__generated),
        (fk_eval_choice_params, PV_EVAL_CHOICE_PARAMS, EVAL_CHOICE_PARAMS, ssx3_ee::s07::OVERRIDE_0027BDB8, ssx3_ee::s07::f_0027bdb8__generated),
        (fk_rand_next, PV_RAND_NEXT, RAND_NEXT, ssx3_ee::s10::OVERRIDE_003177F0, ssx3_ee::s10::f_003177f0__generated),
        (fk_mem_free, PV_MEM_FREE, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_ee::s10::f_00317e98__generated),
        (fk_transition_new, PV_TRANSITION_NEW, TRANSITION_NEW, ssx3_ee::s09::OVERRIDE_002E4CE8, ssx3_ee::s09::f_002e4ce8__generated),
        (fk_transition_ctor, PV_TRANSITION_CTOR, TRANSITION_CTOR, ssx3_ee::s09::OVERRIDE_002E4D70, ssx3_ee::s09::f_002e4d70__generated),
        (fk_wipe_ctor, PV_WIPE_CTOR, WIPE_CTOR, ssx3_ee::s09::OVERRIDE_002EBBA8, ssx3_ee::s09::f_002ebba8__generated),
        (fk_circle_ctor, PV_CIRCLE_CTOR, CIRCLE_CTOR, ssx3_ee::s09::OVERRIDE_002EBE20, ssx3_ee::s09::f_002ebe20__generated),
        (fk_run_func, PV_RUN_FUNC, RUN_FUNC, ssx3_ee::s10::OVERRIDE_00309E50, ssx3_ee::s10::f_00309e50__generated),
        (fk_audio_instance, PV_AUDIO_INSTANCE, AUDIO_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_ee::s07::f_0028b180__generated),
        (fk_speech_stop, PV_SPEECH_STOP, SPEECH_STOP, ssx3_ee::s08::OVERRIDE_002A1BD0, ssx3_ee::s08::f_002a1bd0__generated),
        (fk_stop_handle, PV_STOP_HANDLE, STOP_HANDLE, ssx3_ee::s08::OVERRIDE_002AD5F0, ssx3_ee::s08::f_002ad5f0__generated),
        (fk_audio_read_fields, PV_AUDIO_READ_FIELDS, AUDIO_READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027CC28, ssx3_ee::s07::f_0027cc28__generated),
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
        store_v0!(o, ssx3_ee::s07::f_0027c070__generated);
        store_v0!(t, a_data_get_info);
        run(o, t, 0x0027_c070, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
        });
    }

    #[test]
    fn view_get_params_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0027c888__generated);
        store_v0!(t, a_view_get_params);
        run(o, t, 0x0027_c888, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
        });
    }

    #[test]
    fn cam_get_manual_params_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0027c098__generated);
        store_v0!(t, a_cam_get_manual_params);
        run(o, t, 0x0027_c098, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
        });
    }

    #[test]
    fn rider_get_params_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0027c958__generated);
        store_v0!(t, a_rider_get_params);
        run(o, t, 0x0027_c958, &|c, r| {
            arm(c);
            noise(c, r, BASE, 16);
            args(c, &[BASE]);
        });
    }

    /// The forwarders: the header call gets `a0` only, a random answer comes back.
    #[test]
    fn data_get_bank_list_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0027c078__generated);
        store_v0!(t, a_data_get_bank_list);
        run(o, t, 0x0027_c078, &|c, r| {
            arm(c);
            let a0 = r.next_u32();
            args(c, &[a0]);
        });
    }

    /// The sequence process script call gets the engine and the instance.
    #[test]
    fn get_instance_script_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0027a668__generated);
        store_v0!(t, a_get_instance_script);
        run(o, t, 0x0027_a668, &|c, r| {
            arm(c);
            let (a0, a1) = (r.next_u32(), r.next_u32());
            args(c, &[a0, a1]);
        });
    }

    /// The anim bank manager (`engine + 0xa28`) gets the id.
    #[test]
    fn find_anim_bank_boundary() {
        store_v0!(o, ssx3_ee::s07::f_00279ed8__generated);
        store_v0!(t, a_find_anim_bank);
        run(o, t, 0x0027_9ed8, &|c, r| {
            arm(c);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// The sound bank manager (`engine + 0xa38`) gets the id.
    #[test]
    fn find_sound_bank_boundary() {
        store_v0!(o, ssx3_ee::s07::f_00279ef8__generated);
        store_v0!(t, a_find_sound_bank);
        run(o, t, 0x0027_9ef8, &|c, r| {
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
        run(
            ssx3_ee::s07::f_00280520__generated,
            a_rider_get_anim_bank_entry,
            0x0028_0520,
            &|c, r| {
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
            },
        );
    }

    /// The list to stop (0, 1 or 2) and the playing list: the same (script mode is left), the
    /// next or a third.
    #[test]
    fn list_stop_boundary() {
        run(
            ssx3_ee::s07::f_002790a0__generated,
            a_list_stop,
            0x0027_90a0,
            &|c, r| {
                arm(c);
                noise(c, r, ENGINE, 0x300);
                put32(c, ENGINE + E_LISTS_A, LISTS);
                let index = pick(r, &[0, 1, 2]);
                let playing = pick(r, &[index, index + 1, 5]);
                put32(c, ENGINE + E_ACTIVE, playing);
                args(c, &[ENGINE, index]);
            },
        );
    }

    /// The constructor: the object random, the nine camera bindings' owners and the cleared
    /// words written; the base, binding, nine camera binding constructors and the reset called.
    #[test]
    fn view_obj_ctor_boundary() {
        store_v0!(o, ssx3_ee::s07::f_00281018__generated);
        store_v0!(t, a_view_obj_ctor);
        run(o, t, 0x0028_1018, &|c, r| {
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
        run(
            ssx3_ee::s07::f_00281400__generated,
            a_view_obj_deactivate,
            0x0028_1400,
            &|c, r| {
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
            },
        );
    }

    /// Every branch of the shot: the track 0, 1, 2 or -1 (one or both other slots handled); the
    /// kind of the node -1, 0, 1, 2, 6, 7, 8, 9 (the slot freed or weighted, no camera answer
    /// for the weight half the time; a cut and kind 0 and below return; the fade object absent or
    /// not); the overlap 0, small, huge or with the top bit set (the unsigned conversion); the
    /// float arguments of the long and the short transition logged through RAM.
    #[test]
    fn view_obj_cut_to_shot_boundary() {
        run(
            ssx3_ee::s07::f_00281c68__generated,
            a_cut_to_shot,
            0x0028_1c68,
            &|c, r| {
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
            },
        );
    }

    /// The flags 0, 1, 4, 8, 0xc, 0x14 or all (bit 2 cuts to the shot or, with parameters, music
    /// sync off, two cameras and a first camera of kind 8, waits for the beat; bit 3 with no
    /// active camera stops the fade and frees both slots, otherwise runs a pending cut and frees
    /// the slots no node's track uses: the tracks 0, 1, 2, 5, 33 and -1); the camera count 0 to
    /// 3; the view's parameter byte 0, 1 or 0x80.
    #[test]
    fn view_obj_apply_boundary() {
        run(
            ssx3_ee::s07::f_002814f8__generated,
            a_view_obj_apply,
            0x0028_14f8,
            &|c, r| {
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
            },
        );
    }

    /// The event object: the abort scripts 0, 1, 3 or a negative count; the speech flag; each
    /// sound slot's handle -1, 0, 5 or large (stopped when not negative, with a zero fade); the
    /// audio fields flag (the global cleared or not); the player random.
    #[test]
    fn audio_obj_deactivate_boundary() {
        run(
            ssx3_ee::s07::f_002807b0__generated,
            a_audio_obj_deactivate,
            0x0028_07b0,
            &|c, r| {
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
            },
        );
    }

    /// The kinds 0 to 8 (every table entry: none, fade, four wipes, the random wipe, the white
    /// fade, none), 9 and 0xfffffff0 (none); the modes 0 (red), 1 (white) and 2 (the old body
    /// reads stale stack words: the stack is zero here, and typed leaves zero). The jump
    /// table holds the game's arms.
    #[test]
    fn get_transition_target_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0027a4a0__generated);
        store_v0!(t, a_get_transition_target);
        run(o, t, 0x0027_a4a0, &|c, r| {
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
        store_v0!(o, ssx3_ee::s07::f_0027b0c0__generated);
        store_v0!(t, a_choose_script);
        run(o, t, 0x0027_b0c0, &|c, r| {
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
        });
    }

    /// The bank slot taken (nothing happens) or free; with a buffer (`FILE_loadatz`: answered 0
    /// clears the slot, a pointer loads) or without (`FILE_loadz` answered 0 clears, otherwise
    /// the size is asked); `a3`, the key and the name random (the file calls get `a3`).
    #[test]
    fn load_bank_sync_boundary() {
        run(
            ssx3_ee::s07::f_0027b268__generated,
            a_load_bank_sync,
            0x0027_b268,
            &|c, r| {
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
            },
        );
    }

    /// The world scripts: the filter file's async load answered 0 (not counted) or a handle
    /// (counted in `+0x620`); the string library's results written through the temporaries.
    #[test]
    fn load_world_scripts_boundary() {
        run(
            ssx3_ee::s07::f_00278b98__generated,
            a_load_world_scripts,
            0x0027_8b98,
            &|c, r| {
                arm(c);
                noise(c, r, ENGINE + 0x500, 0x50);
                let file = pick(r, &[0, HASHV]);
                ans(c, FILE_LOAD, file);
                args(c, &[ENGINE]);
            },
        );
    }

    /// The engine start: the pool and the lists come from the allocator's own area; the bank
    /// loader gets bank 0, the main bank name from `gp + 0x3ac` and `-1, 0, 0` in `t0..t2`
    /// (logged through RAM); the link pool, the lists' back pointers and indexes are compared.
    #[test]
    fn load_main_scripts_boundary() {
        run(
            ssx3_ee::s07::f_00278358__generated,
            a_load_main_scripts,
            0x0027_8358,
            &|c, r| {
                arm(c);
                noise(c, r, ENGINE, 0x2c0);
                let name = r.next_u32();
                put32(c, GAME_GP + GP_MAIN_BANK_NAME, name);
                args(c, &[ENGINE]);
            },
        );
    }
}
