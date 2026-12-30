//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-8`): the script engine's small members (the skip-delay and
//! view/camera setters, the list-entry and aux-list wrappers, the list transfer, the movie spawn
//! by id, the view-object removal, the bank unload, the view activation), `Shutdown` (the engine
//! purge) and the end-of-race cut-scene queue (`cSSXScriptEngine::AppendEndEventSequence`).
//!
//! The engine's own fields are typed (`ssx3_game_base::script_engine`, issue #407): the master
//! table (`master_table_header` points at a count word, `master_table` at 12-byte records with the
//! movie key at `+4`), the NIS lists (`nis_lists`: an array of 0xcc-byte `ScriptList` records, its
//! count at `-0x10`; `idle_lists` the same layout), the setup-info heap and its free list, and
//! `num_frames_no_skip`. The camera managers (`+0x6d0`, `+0x7f0`) are `ScriptObjCamMgr`s
//! (`view_index`, `use_focus_box`; the header and `mFocusBox` stay guest: FocusMan keeps the box's
//! address), a scripted camera a `ScriptObjCamera` (`camera_manager`, `view_index`). The
//! sub-objects' addresses go to their guest methods as before. Script objects keep their kind in
//! the guest header at `+0`.
//!
//! Calls into code that is still register-level (including functions of other lists of this
//! unit) are `gcall`s by address, so the call logs match the old bodies'. The argument registers
//! the old body hands on untouched (`a1`..`a3` of the entry, a stale `a1` the previous call left)
//! are passed on where the callee may read them. Where the old body leaves path-dependent garbage
//! in registers for a callee whose arity is known (the BE library getters, `EA_MemFree`, the
//! script-surface setter, the virtual calls that take only `this`), only the real arguments are
//! passed: the oracle (`same_call`) ignores stale trailing registers.
//!
//! `QueueRaceCutscene` is a dispatcher whose back edges are loops; it is a plain function here.
//! Its stack locals (the three cast indices, the table copy, the 0x64-byte copy of the location
//! record of which only `segmentID` is read) are Rust values; the record is read once, as the
//! copy was.
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loop back edges, stack frames
//! and saved registers, the scratch values the old bodies left in registers (and `v0` of the
//! void functions beyond what the last callee answered), the `HI`/`LO` the `mult`s left.

/// `ScriptEngine_GetInstance()`: the live script database.
#[cfg(test)]
const GET_INSTANCE: u32 = 0x0027_d2e8;
/// `ScriptEngine_SetObjBindingFilter(engine, index, filter)`.
#[cfg(test)]
const SET_OBJ_BINDING_FILTER: u32 = 0x0027_d0c0;
/// `ScriptViewObj_Reset(view)`.
#[cfg(test)]
const VIEW_RESET: u32 = 0x0028_1a50;
/// `ScriptEngine_GetSeqInstance(engine, key)`.
#[cfg(test)]
const GET_SEQ_INSTANCE: u32 = 0x0028_2c18;
/// `ScriptEngine_IsPlayingScript(engine, seq)`.
#[cfg(test)]
const IS_PLAYING_SCRIPT: u32 = 0x0027_9370;
/// `FocusMan_AddFocusBox(manager, box)`.
#[cfg(test)]
const FOCUS_ADD_BOX: u32 = 0x0010_33b0;
/// `ScriptObj_Activate(obj, flag)`.
#[cfg(test)]
const SCRIPT_OBJ_ACTIVATE: u32 = 0x0028_3430;
/// `ScriptEngine_FindBankSlotById(engine, id, 2)`.
#[cfg(test)]
const FIND_BANK_SLOT_BY_ID: u32 = 0x0027_b578;
/// `ScriptEngine_UnloadBank(engine, slot)`.
#[cfg(test)]
const UNLOAD_BANK: u32 = 0x0027_b410;
use crate::abi::ret;
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::script_engine::{
    ScriptEngine, ScriptObjCamMgr, read_script_engine, read_script_obj_camera, script_engine,
    with_cam_mgr, with_script_engine, with_script_obj_camera,
};
use ssx3_game_base::view_man::view_count;

type R<T> = Result<T, Unwound>;

/// No arguments (the callee takes none).
const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptEngine_ListAddChoice(engine, index, category, bits, now, main, support0, support1)`.
const ENGINE_LIST_ADD_CHOICE: u32 = 0x0027_8e50;
/// `ScriptEngine_StopAll(engine)`.
#[cfg(test)]
const STOP_ALL: u32 = 0x0027_8a98;
/// `ScriptEngine_KillAllProcesses(engine)`.
#[cfg(test)]
const KILL_ALL_PROCESSES: u32 = 0x0028_23f0;
/// `ScriptObj_Unregister(obj)`: the view objects and the two objects at `+0x91c`, `+0x938`.
#[cfg(test)]
const OBJ_UNREGISTER: u32 = 0x0028_32d8;
/// `ScriptEngine_UnloadWorldScripts(engine)`.
#[cfg(test)]
const UNLOAD_WORLD_SCRIPTS: u32 = 0x0027_8cd8;
/// `DataInstanceMan_RemoveAll(manager)`.
#[cfg(test)]
const DATA_INSTANCES_REMOVE_ALL: u32 = 0x0027_5b08;
/// `ScriptMovie_Stop(movie)`.
#[cfg(test)]
const MOVIE_STOP: u32 = 0x0028_3818;
/// `ScriptList_dtor(list, 0)`.
#[cfg(test)]
const LIST_DTOR: u32 = 0x0027_5d90;
/// `EA_MemFree(ptr)`.
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
/// `WorldPainter_SetScriptSurfaceMode(mode)`.
#[cfg(test)]
const SET_SCRIPT_SURFACE_MODE: u32 = 0x002e_f368;
/// `ScriptEngine_ExitScriptMode(engine)`.
#[cfg(test)]
const EXIT_SCRIPT_MODE: u32 = 0x0027_bf90;
/// `ScriptList_TakeFrom(dst, src)`.
#[cfg(test)]
const LIST_TAKE_FROM: u32 = 0x0027_6198;
/// `ScriptList_GetEntryExtType(list, entry)` / `ScriptList_GetEntryScriptIndex(list, entry)`.
const LIST_GET_ENTRY_EXT_TYPE: u32 = 0x0027_6a08;
const LIST_GET_ENTRY_SCRIPT_INDEX: u32 = 0x0027_6a78;
/// `ScriptList_IsNextReady(list)`.
#[cfg(test)]
const LIST_IS_NEXT_READY: u32 = 0x0027_7100;
/// `ScriptList_AddChoice(list, category, bits, now, main, support0, support1)`.
const LIST_ADD_CHOICE: u32 = 0x0027_5ed0;
/// `ScriptList_Prepare(list, mode)`.
#[cfg(test)]
const LIST_PREPARE: u32 = 0x0027_6270;
/// `ScriptList_Start(list, a, b)`.
#[cfg(test)]
const LIST_START: u32 = 0x0027_6388;
/// `ScriptList_Stop(list, 1)`.
#[cfg(test)]
const LIST_STOP: u32 = 0x0027_6868;
/// `ScriptEngine_PollAsyncLoads(engine)`.
#[cfg(test)]
const POLL_ASYNC_LOADS: u32 = 0x0027_8918;
/// `ScriptList_GetState(list)`.
#[cfg(test)]
const LIST_GET_STATE: u32 = 0x0027_6b98;
/// `ScriptEngine_SpawnScript(engine, index)`.
const SPAWN_SCRIPT: u32 = 0x0027_95d0;
/// `ScriptEngine_GetScriptObj(engine, index)`.
#[cfg(test)]
const GET_SCRIPT_OBJ: u32 = 0x0027_d320;
/// `ScriptViewObj_RemoveCam(view, obj)`.
#[cfg(test)]
const VIEW_REMOVE_CAM: u32 = 0x0028_11e8;
/// `ScriptViewObj_SetTransition(view, 0)`.
#[cfg(test)]
const VIEW_SET_TRANSITION: u32 = 0x0028_12e0;
/// `ScriptEngine_RemoveScriptObj(engine, index)`.
#[cfg(test)]
const REMOVE_SCRIPT_OBJ: u32 = 0x0027_cf88;
/// `BELibrary_GetInstance()` / `BELibrary_GetInterface(instance, id)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
#[cfg(test)]
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BE_GetRiderAltCharacter(index)` (`cBELibrary::getCheatCharacterID`).
#[cfg(test)]
const BE_GET_CHEAT_CHARACTER: u32 = 0x0014_a0b0;
/// `BENewRaceInt_GetTrackInfo(race)` (`cBENewRaceInterface::getLocation`): the location record.
#[cfg(test)]
const BE_GET_LOCATION: u32 = 0x0014_4bc0;
/// `BENewPlayerInt_GetHumanRider(players, 0)`.
#[cfg(test)]
const BE_GET_HUMAN_RIDER: u32 = 0x0014_6e98;
/// `BENewPlayerInt_GetPeakFlag(players, index, segment, first)` (`isRivalChallengePlayed`).
#[cfg(test)]
const BE_IS_RIVAL_PLAYED: u32 = 0x0014_6150;
/// `BENewPlayerInt_GetCharacter(players, index)` (`getRiderCharID`).
#[cfg(test)]
const BE_GET_RIDER_CHAR: u32 = 0x0014_7398;
/// `BENewPlayerInt_GetPeakFlagB(players, index, char, segment, first)` (`isRivalEventLocked`).
const BE_IS_RIVAL_LOCKED: u32 = 0x0014_64d0;
/// `BENewPlayerInt_SetPeakFlag(players, index, segment, first, value)`
/// (`setRivalChallengePlayed`).
const BE_SET_RIVAL_PLAYED: u32 = 0x0014_6320;

// --- Guest data. -------------------------------------------------------------------------------

/// The world (`gp - 0x848`).
const GP_WORLD: u32 = 0x848;

/// A `ScriptList`; the bank slots to unload.
const LIST_SIZE: u32 = 0xcc;
const BANK_SLOTS: u32 = 10;
/// A list array keeps its element count 0x10 bytes before its first element.
const ARRAY_HEADER: u32 = 0x10;
/// A movie-list record: size and the key's offset.
const MOVIE_SIZE: u32 = 0xc;
const MOVIE_KEY: u32 = 0x4;
/// `FindBankSlotById`'s third argument.
const BANK_MODE: u32 = 2;

/// A script object: the kind (`+0`: 1 a camera, 2 a view), the view's class record (`+0xc`)
/// whose `+0x48` is the `this` delta and `+0x4c` the callback that gives the view slot (a
/// camera's view slot is `ScriptObjCamera::view_index`).
const OBJ_KIND: u32 = 0x0;
const KIND_CAMERA: u32 = 1;
const KIND_VIEW: u32 = 2;
const OBJ_CLASS: u32 = 0xc;
const CLASS_DELTA: u32 = 0x48;
const CLASS_CALLBACK: u32 = 0x4c;

/// A view object (`ScriptViewObj`, a `ScriptObjCamMgr`): the object index in its guest header
/// (`+4`).
const VIEW_OBJ_INDEX: u32 = 0x4;

// The world (`gp - 0x848`): the game-mode manager (`+0xc0`, `GameModeMan::is_last_heat`) and the
// game (`+0x84`: the view manager `+0x84` with `GameViewMan::num_view`, the AI `+0xc`, whose
// `+0xa4` is the focus manager).
const W_GAME_MODE_MAN: u32 = 0xc0;
#[cfg(test)]
const GMM_LAST_HEAT: u32 = 0x98;
const W_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_VIEW_MAN: u32 = 0x84;
#[cfg(test)]
const VIEW_MAN_COUNT: u32 = 0x10;
#[cfg(test)]
const GAME_AI: u32 = 0xc;
#[cfg(test)]
const AI_FOCUS: u32 = 0xa4;
// The AI: the riders by AI index (`+0x28`, six), the slots (`+0x40`), the first slot (`+0x48`),
// the other slot (`+0x5c`), the counts (`+0x78` riders, `+0x7c` slots, `+0x80` first, `+0x84`
// other). A slot keeps its rider at `+0x18`; a rider's sub-object (its vtable pointer) is at
// `+0x6c0`: slot 7 gives the AI index, slot 8 whether the rider is human.
const AI_RIDERS: u32 = 0x28;
const AI_SLOTS: u32 = 0x40;
#[cfg(test)]
const AI_FIRST: u32 = 0x48;
#[cfg(test)]
const AI_OTHER: u32 = 0x5c;
#[cfg(test)]
const AI_RIDER_COUNT: u32 = 0x78;
#[cfg(test)]
const AI_SLOT_COUNT: u32 = 0x7c;
#[cfg(test)]
const AI_FIRST_COUNT: u32 = 0x80;
#[cfg(test)]
const AI_OTHER_COUNT: u32 = 0x84;
const SLOT_RIDER: u32 = 0x18;
const RIDER_SUB: u32 = 0x6c0;
const SUB_SLOT_AI_INDEX: u32 = 7;
const SUB_SLOT_HUMAN: u32 = 8;
/// The race record (`cBENewRaceInterface_newRace`): the game mode (signed byte `+0x48`; 4 is
/// free ride) and the game path (byte `+0x49`; 0 the career); the location record's segment id
/// is at `+0x54` of that record.
const NEW_RACE: u32 = 0x0053_5bc8;
const RACE_MODE: u32 = 0x48;
const RACE_PATH: u32 = 0x49;
const MODE_FREE_RIDE: i64 = 4;
const LOCATION_SEGMENT: u32 = 0x54;
/// The ranking by AI index (`cGameModeMan_iRanking`), the AI index by rank
/// (`cGameModeMan_iCharRank`) and the podium script category table (`D_00481E90`, four words:
/// by the best human rank, 3 is "none").
const RANKING: u32 = 0x0053_6730;
const CHAR_RANK: u32 = 0x0053_6708;
const PODIUM_TABLE: u32 = 0x0048_1e90;
/// Script categories: the champion's podium, with a cheat character, and the two rival scenes.
const CATEGORY_PODIUM_CHAMPION: u32 = 9;
const CATEGORY_PODIUM_CHAMPION_CHEAT: u32 = 10;
const CATEGORY_RIVAL_A: u32 = 0x18;
const CATEGORY_RIVAL_B: u32 = 0x19;
/// `BELibrary_GetInterface` ids: the race and the players.
const BE_RACE: u32 = 0;
const BE_PLAYERS: u32 = 1;
/// The NIS list the cut-scenes are added to.
const NIS_MAIN: u32 = 0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A word at any alignment (the old body copied the record with `ldl`/`ldr`).
fn rd32_any(c: &mut Cpu, a: u32) -> u32 {
    if a & 3 == 0 {
        return rd32(c, a);
    }
    let mut v = 0;
    for i in 0..4u32 {
        v |= (c.lbu(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// The world (`gp - 0x848`).
fn world(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(GP_WORLD))
}

/// Word `index` of the run the old bodies indexed from `Ai+0x28`: the riders, the players, the
/// computers, then the actors (`+0x28..+0x70`, 18 words). An index past it is a state the game
/// never reaches and halts.
fn ai_run_word(c: &mut Cpu, ai: u32, index: u32) -> R<u32> {
    let word = c.read_object::<Ai, _>(ai, |a| {
        // A rank of -1 (past the riders) reads the word before `riders`: `podium_actors[1]`.
        if (index as i32) == -1 {
            return Some(a.podium_actors[1]);
        }
        if (index as i32) == -2 {
            return Some(a.podium_actors[0]);
        }
        let i = index as usize;
        if i < 6 {
            Some(a.riders[i])
        } else if i < 8 {
            Some(a.players[i - 6])
        } else if i < 13 {
            Some(a.computers[i - 8])
        } else if i < 18 {
            Some(a.actors[i - 13])
        } else {
            None
        }
    });
    match word {
        Some(w) => Ok(w),
        None => {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "ScriptEngine_QueueRaceCutscene: index past the AI tables",
            );
            Err(Unwound)
        }
    }
}

/// A call with the registers `t0..t3` (the fifth to eighth argument) set too.
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 4]) -> R<u32> {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
    gcall(c, f, a)
}

/// The engine's NIS lists (`mpNISLists`) and idle lists (`mpIdleLists`).
fn nis_lists(e: &ScriptEngine) -> u32 {
    e.nis_lists
}

fn idle_lists(e: &ScriptEngine) -> u32 {
    e.idle_lists
}

/// The entry `index` of the engine's list array `table` (the 32-bit product wraps, as the `mult`
/// does).
fn list_entry(c: &mut Cpu, engine: u32, table: fn(&ScriptEngine) -> u32, index: u32) -> u32 {
    let base = read_script_engine(c, engine, table);
    base.wrapping_add(index.wrapping_mul(LIST_SIZE))
}

// --- Setters. ----------------------------------------------------------------------------------

/// `void ScriptEngine_ClearSkipDelayOnEnter(engine)` (0x278710): the skip delay cleared.
pub fn script_engine_clear_skip_delay_on_enter(c: &mut Cpu, this: u32) {
    with_script_engine(c, this, |e| e.num_frames_no_skip = 0);
}

/// `void ScriptEngine_ClearSkipDelayOnExit(engine)` (0x278718): the skip delay cleared.
pub fn script_engine_clear_skip_delay_on_exit(c: &mut Cpu, this: u32) {
    with_script_engine(c, this, |e| e.num_frames_no_skip = 0);
}

/// `void ScriptEngine_SetSkipDelay(engine, delay)` (0x278de8): the skip delay (60 Hz frames).
pub fn script_engine_set_skip_delay(c: &mut Cpu, this: u32, delay: u32) {
    with_script_engine(c, this, |e| e.num_frames_no_skip = delay as i32);
}

/// `void ScriptObjCam_SetOwner(cam, owner)` (0x27d680, `SetCameraManager`): the camera's manager.
pub fn script_obj_cam_set_owner(c: &mut Cpu, this: u32, owner: u32) {
    with_script_obj_camera(c, this, |m| m.camera_manager = owner);
}

/// `void ScriptViewObj_SetViewIndex(view, index)` (0x281160).
pub fn script_view_obj_set_view_index(c: &mut Cpu, this: u32, index: u32) {
    with_cam_mgr(c, this, |m| m.view_index = index as i32);
}

// --- The list wrappers. ------------------------------------------------------------------------

/// `int ScriptEngine_ListTransfer(engine, from, to)` (0x278ff8): 1 when the lists are the same,
/// else `ScriptList_TakeFrom(list[from], list[to])` (`to` stays in `a2`, the array base is left
/// in `a3`).
pub fn script_engine_list_transfer(c: &mut Cpu, this: u32, from: u32, to: u32) -> R<u32> {
    if from == to {
        return Ok(1);
    }
    let base = read_script_engine(c, this, nis_lists);
    let dst = to.wrapping_mul(LIST_SIZE).wrapping_add(base);
    let src = from.wrapping_mul(LIST_SIZE).wrapping_add(base);
    crate::datamanager::call_script_list_take_from(c, src, dst, to, base)
}

/// The entry of list array A at `index` handed to `f` with `a1 = a2` (`a2`, `a3` stay).
fn list_entry_call(c: &mut Cpu, f: u32, this: u32, index: u32, a2: u32, a3: u32) -> R<u32> {
    let entry = list_entry(c, this, nis_lists, index);
    gcall(c, f, [entry, a2, a2, a3])
}

/// `int ScriptEngine_ListGetEntryExtType(engine, index, a2)` (0x279178): the extended type of the
/// list entry (`ScriptList_GetEntryExtType(entry, a2)`).
pub fn script_engine_list_get_entry_ext_type(
    c: &mut Cpu,
    this: u32,
    index: u32,
    a2: u32,
    a3: u32,
) -> R<u32> {
    list_entry_call(c, LIST_GET_ENTRY_EXT_TYPE, this, index, a2, a3)
}

/// `int ScriptEngine_ListGetEntryScriptIndex(engine, index, a2)` (0x2791a8): the script index of
/// the list entry.
pub fn script_engine_list_get_entry_script_index(
    c: &mut Cpu,
    this: u32,
    index: u32,
    a2: u32,
    a3: u32,
) -> R<u32> {
    list_entry_call(c, LIST_GET_ENTRY_SCRIPT_INDEX, this, index, a2, a3)
}

/// `bool ScriptEngine_ListIsNextReady(engine, index)` (0x279270): `ScriptList_IsNextReady` on the
/// list entry (`a1` carries the entry's byte offset, as the compiled code left it).
pub fn script_engine_list_is_next_ready(
    c: &mut Cpu,
    this: u32,
    index: u32,
    a2: u32,
    a3: u32,
) -> R<u32> {
    let entry = list_entry(c, this, nis_lists, index);
    crate::datamanager::call_script_list_is_next_ready(c, entry, a2, a3)
}

// --- The aux lists. ----------------------------------------------------------------------------

/// `void ScriptEngine_AuxListAdd(engine, index, choice, flag)` (0x2793b8): `ScriptList_AddChoice`
/// on the aux entry with `a2` = 8 for a nonzero `flag` (else 0) and `a3` = 0; the entry's `t0..t2`
/// are the callee's remaining arguments and `t3` holds the entry's byte offset.
pub fn script_engine_aux_list_add(
    c: &mut Cpu,
    this: u32,
    index: u32,
    choice: u32,
    flag: u32,
    t: [u32; 3],
) -> R<u32> {
    let offset = index.wrapping_mul(LIST_SIZE);
    let list = list_entry(c, this, idle_lists, index);
    let a2 = if flag != 0 { 8 } else { 0 };
    gcall_t(
        c,
        LIST_ADD_CHOICE,
        [list, choice, a2, 0],
        [t[0], t[1], t[2], offset],
    )
}

/// `void ScriptEngine_AuxListPrepare(engine, index, flag)` (0x2793f8): `ScriptList_Prepare` on the
/// aux entry with mode 2, or 0 when `flag` is zero.
pub fn script_engine_aux_list_prepare(
    c: &mut Cpu,
    this: u32,
    index: u32,
    flag: u32,
    a3: u32,
) -> R<u32> {
    let entry = list_entry(c, this, idle_lists, index);
    let mode = if flag == 0 { 0 } else { 2 };
    crate::datamanager::call_script_list_prepare(c, entry, mode, flag, a3)
}

/// `void ScriptEngine_AuxListStart(engine, index)` (0x279428): `ScriptList_Start(entry, 0, 0)`.
pub fn script_engine_aux_list_start(c: &mut Cpu, this: u32, index: u32, a3: u32) -> R<u32> {
    let entry = list_entry(c, this, idle_lists, index);
    crate::datamanager::call_script_list_start(c, entry, 0, 0, a3)
}

/// `void ScriptEngine_AuxListStop(engine, index)` (0x279458): `ScriptList_Stop(entry, 1)`.
pub fn script_engine_aux_list_stop(c: &mut Cpu, this: u32, index: u32, a2: u32, a3: u32) -> R<u32> {
    let entry = list_entry(c, this, idle_lists, index);
    crate::datamanager::call_script_list_stop(c, entry, 1, a2, a3)
}

/// `int ScriptEngine_AuxListGetState(engine, index)` (0x2794e0): pump the async loaders, then
/// `ScriptList_GetState` on the aux entry.
pub fn script_engine_aux_list_get_state(
    c: &mut Cpu,
    this: u32,
    index: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    crate::ssxscriptengine_6::call_poll_async_loads(c, this)?;
    let entry = list_entry(c, this, idle_lists, index);
    crate::datamanager::call_script_list_get_state(c, entry)
}

// --- Spawn by id, view-object removal, bank unload. ---------------------------------------------

/// `int ScriptEngine_SpawnScriptById(engine, id)` (0x2796b8): `ScriptEngine_SpawnScript(engine,
/// i)` for the first record of the movie list whose key is `id` (its answer); -1 when none is.
pub fn script_engine_spawn_script_by_id(
    c: &mut Cpu,
    this: u32,
    id: u32,
    a2: u32,
    a3: u32,
) -> R<u32> {
    // Nothing in the search writes the engine: one read of the two pointers.
    let (header, base) = read_script_engine(c, this, |e| (e.master_table_header, e.master_table));
    if (rd32(c, header) as i32) > 0 {
        let mut i = 0u32;
        loop {
            let record = base.wrapping_add(i.wrapping_mul(MOVIE_SIZE));
            if rd32(c, record.wrapping_add(MOVIE_KEY)) == id {
                return gcall(c, SPAWN_SCRIPT, [this, i, a2, a3]);
            }
            i = i.wrapping_add(1);
            if (i as i32) >= (rd32(c, header) as i32) {
                break;
            }
        }
    }
    Ok(u32::MAX)
}

/// `void ScriptEngine_v03(engine, index)` (0x279da8): the removal of the script object in slot
/// `index`. A camera object (kind 1) removes its view object's camera; a view object (kind 2)
/// runs its class callback (it gives the view slot) and clears that view's transition; then the
/// object itself is removed.
pub fn script_engine_v03(c: &mut Cpu, this: u32, index: u32, a2: u32, a3: u32) -> R<()> {
    let obj = crate::ssxscriptengine_4::call_get_script_obj(c, this, index)?;
    let view_of = |slot: u32| {
        slot.wrapping_mul(ScriptObjCamMgr::SIZE)
            .wrapping_add(ScriptEngine::CAM_MGR[0])
            .wrapping_add(this)
    };
    let kind = rd32(c, obj.wrapping_add(OBJ_KIND));
    if kind == KIND_CAMERA {
        let slot = read_script_obj_camera(c, obj, |m| m.view_index as u32);
        crate::ssxscriptengine_10::call_remove_cam(c, view_of(slot), obj)?;
    } else if kind == KIND_VIEW {
        let class = rd32(c, obj.wrapping_add(OBJ_CLASS));
        let delta = c.lh(class.wrapping_add(CLASS_DELTA)) as u32;
        let callback = rd32(c, class.wrapping_add(CLASS_CALLBACK));
        let slot = gcall(c, callback, [obj.wrapping_add(delta), obj, a2, a3])?;
        crate::ssxscriptengine_5::call_view_set_transition(c, view_of(slot), 0)?;
    }
    crate::ssxscriptengine_4::call_remove_script_obj(c, this, index)?;
    Ok(())
}

/// `void ScriptEngine_UnloadScriptBank(engine, id)` (0x279888): the bank slot of `id`
/// (`FindBankSlotById(engine, id, 2)`); when found (not negative), `UnloadBank(engine, slot)`.
pub fn script_engine_unload_script_bank(c: &mut Cpu, this: u32, id: u32, _a3: u32) -> R<()> {
    let slot = crate::ssxscriptengine_3::call_find_bank_slot_by_id(c, this, id, BANK_MODE)?;
    if (slot as i32) >= 0 {
        crate::ssxscriptengine_3::call_unload_bank(c, this, slot)?;
    }
    Ok(())
}

/// `void ScriptViewObj_Activate(view, flag)` (0x281370): bind the object filter in the script
/// engine, reset the view and, when the global engine's sequence is playing, add the focus box
/// (`+0x100`, guest: FocusMan keeps its address) to the focus manager and set `use_focus_box`;
/// then activate the base `ScriptObj`.
pub fn script_view_obj_activate(c: &mut Cpu, this: u32, flag: u32, _a2: u32, a3: u32) -> R<()> {
    let engine = crate::ssxscriptengine_4::call_get_instance(c)?;
    let index = rd32(c, this.wrapping_add(VIEW_OBJ_INDEX));
    crate::ssxscriptengine_4::call_set_obj_binding_filter(c, engine, index, flag)?;
    crate::ssxscriptengine_5::call_view_reset(c, this)?;
    let global = script_engine(c);
    let seq = crate::bxscriptengine::call_get_seq_instance(c, global, flag)?;
    let global = script_engine(c);
    let playing = crate::ssxscriptengine::call_is_playing_script(c, global, seq, a3)?;
    let w = world(c);
    if playing != 0 {
        let game = rd32(c, w.wrapping_add(W_GAME));
        let ai = c.read_object::<GameModule, _>(game, |g| g.ai);
        let focus = c.read_object::<Ai, _>(ai, |a| a.focus_man);
        ssx3_game_ui::focusman::call_focus_man_add_focus_box(
            c,
            focus,
            this.wrapping_add(ScriptObjCamMgr::FOCUS_BOX),
        )?;
        with_cam_mgr(c, this, |m| m.use_focus_box = 1);
    }
    crate::bxscriptengine::call_script_obj_activate(c, this)?;
    Ok(())
}

// --- Shutdown. ---------------------------------------------------------------------------------

/// The teardown of the engine's list array `field` (the NIS or the idle lists): when there is
/// one, `ScriptList_dtor` on its elements from the last down to the first, then the array's block
/// (`array - 0x10`) is freed. The pointer is read again after each destructor, as the old body
/// did.
fn purge_table(
    c: &mut Cpu,
    engine: u32,
    field: fn(&ScriptEngine) -> u32,
    _a2: u32,
    _a3: u32,
) -> R<()> {
    let table = read_script_engine(c, engine, field);
    if table == 0 {
        return Ok(());
    }
    let count = rd32(c, table.wrapping_sub(ARRAY_HEADER));
    let end = count.wrapping_mul(LIST_SIZE).wrapping_add(table);
    if table != end {
        let mut at = end.wrapping_sub(LIST_SIZE);
        loop {
            crate::datamanager::call_script_list_dtor(c, at, 0)?;
            let head = read_script_engine(c, engine, field);
            let more = head != at;
            at = at.wrapping_sub(LIST_SIZE);
            if !more {
                break;
            }
        }
    }
    let head = read_script_engine(c, engine, field);
    ssx3_game_mem::delete::call_ea_mem_free_a(c, head.wrapping_sub(ARRAY_HEADER))?;
    Ok(())
}

/// `void ScriptEngine_Shutdown(engine)` (0x278590; `cSSXScriptEngine::Purge`): stop every script,
/// kill the processes, unregister the view objects and the two objects after them, unload the
/// world's scripts and the ten banks, remove the data instances, stop the movie, tear down both
/// list arrays (and free the setup-info heap), leave script mode and clear the two list
/// pointers, the setup-info heap and its free list. `a1..a3` of the entry reach the first calls
/// as they were; the bank unloads take the bank index in `a1`, the two calls after them its end
/// (10).
pub fn script_engine_shutdown(c: &mut Cpu, this: u32, a1: u32, a2: u32, a3: u32) -> R<()> {
    crate::ssxscriptengine::call_stop_all(c, this, a1, a2, a3)?;
    crate::bxscriptengine::call_kill_all_processes(c, this)?;
    for view in ScriptEngine::CAM_MGR {
        ssx3_game_visualfx::boardwakefx::call_script_obj_unregister(c, this.wrapping_add(view))?;
    }
    ssx3_game_visualfx::boardwakefx::call_script_obj_unregister(
        c,
        this.wrapping_add(ScriptEngine::OBJ_GS_OBJECT),
    )?;
    ssx3_game_visualfx::boardwakefx::call_script_obj_unregister(
        c,
        this.wrapping_add(ScriptEngine::OBJ_EVENT_OBJECT),
    )?;
    crate::ssxscriptengine::call_unload_world_scripts(c, this, a1, a2, a3)?;
    for slot in 0..BANK_SLOTS {
        crate::ssxscriptengine_3::call_unload_bank(c, this, slot)?;
    }
    crate::datamanager::call_data_instance_man_remove_all(
        c,
        this.wrapping_add(ScriptEngine::DATA_MANAGER),
    )?;
    crate::datamanager::call_script_movie_stop(
        c,
        this.wrapping_add(ScriptEngine::VID_ENGINE),
        a2,
        a3,
    )?;
    purge_table(c, this, nis_lists, a2, a3)?;
    let free = read_script_engine(c, this, |e| e.setup_info_heap);
    if free != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, free)?;
    }
    purge_table(c, this, idle_lists, a2, a3)?;
    ssx3_game_visualfx::renderstateman::call_world_painter_set_script_surface_mode(c, 0)?;
    crate::ssxscriptengine_3::call_exit_script_mode(c, this)?;
    with_script_engine(c, this, |e| {
        e.idle_lists = 0;
        e.nis_lists = 0;
        e.setup_info_heap = 0;
        e.setup_info_unused = 0;
    });
    Ok(())
}

// --- The end-of-race cut-scenes. -----------------------------------------------------------------

/// A virtual call of a rider's sub-object (`rider + 0x6c0`): `this` only.
fn rider_call(c: &mut Cpu, rider: u32, slot: u32) -> R<u32> {
    gvcall(c, rider.wrapping_add(RIDER_SUB), 0, slot, &[])
}

/// Whether the value is one of the 11 cheat characters 10..=20.
fn is_cheat_range(v: u32) -> bool {
    v.wrapping_sub(10) < 11
}

/// `void ScriptEngine_QueueRaceCutscene()` (0x27ac60; `cSSXScriptEngine::AppendEndEventSequence`):
/// when a race (not free ride) is over on the last heat with one view, queue the podium script in
/// NIS list 0 if a human finished in the top three (career path only): the category by the best
/// human rank, the champion's one replaced when the champion is a cheat character, with the
/// first three riders by rank as the cast. Then, on the career path for the race modes below 4,
/// queue the rival scenes (categories 0x18 and 0x19, cast: the first AI index) unless the rival
/// challenge was played or is locked or the human is a cheat character, and mark it played.
pub fn script_engine_queue_race_cutscene(c: &mut Cpu) -> R<()> {
    let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let _econ = ssx3_game_be::library::call_be_library_get_interface(c, BE_RACE)?;
    let mode = c.lb(NEW_RACE + RACE_MODE) as i8 as i64;
    if mode == MODE_FREE_RIDE {
        return Ok(());
    }
    let w = world(c);
    let gmm = rd32(c, w.wrapping_add(W_GAME_MODE_MAN));
    if read_game_mode_man(c, gmm, |m| m.is_last_heat) == 0 {
        return Ok(());
    }
    let game = rd32(c, w.wrapping_add(W_GAME));
    let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
    if view_count(c, view_man) != 1 {
        return Ok(());
    }
    let ai = c.read_object::<GameModule, _>(game, |g| g.ai);

    // A human in the top three of the ranking (career path only).
    let mut found = false;
    if c.lb(NEW_RACE + RACE_PATH) == 0 && c.read_object::<Ai, _>(ai, |a| a.players_allocated) > 0 {
        let mut i = 0u32;
        loop {
            let slot = ai_run_word(c, ai, (AI_SLOTS - AI_RIDERS) / 4 + i)?;
            let rider = rd32(c, slot.wrapping_add(SLOT_RIDER));
            let index = rider_call(c, rider, SUB_SLOT_AI_INDEX)?;
            i += 1;
            let rank = rd32(c, RANKING.wrapping_add(index << 2)) as i32;
            if rank < 3 {
                found = true;
                break;
            }
            if (i as i32) >= c.read_object::<Ai, _>(ai, |a| a.players_allocated) {
                break;
            }
        }
    }

    if found {
        // The cast: the AI index at each of the first three ranks (-1 past the riders); `best`
        // is the last rank whose rider is human (3 for none).
        let mut ids = [0u32; 3];
        let mut best = 3u32;
        for (j, id) in ids.iter_mut().enumerate() {
            let rank = rd32(c, CHAR_RANK.wrapping_add(4 * j as u32));
            *id = rank;
            let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
            if (rank as i32) >= count {
                *id = u32::MAX;
            } else {
                let rider = ai_run_word(c, ai, rank)?;
                if rider_call(c, rider, SUB_SLOT_HUMAN)? != 0 {
                    best = j as u32;
                }
            }
        }
        let category = if best != 0 {
            rd32(c, PODIUM_TABLE.wrapping_add(4 * best))
        } else {
            let champion = ai_run_word(c, ai, ids[0])?;
            let index = rider_call(c, champion, SUB_SLOT_AI_INDEX)?;
            let cheat = ssx3_game_be::belibrary_2::call_be_get_rider_alt_character(c, index)?;
            if is_cheat_range(cheat) || cheat == 0x1c {
                CATEGORY_PODIUM_CHAMPION_CHEAT
            } else {
                CATEGORY_PODIUM_CHAMPION
            }
        };
        let engine = script_engine(c);
        gcall_t(
            c,
            ENGINE_LIST_ADD_CHOICE,
            [engine, NIS_MAIN, category, 1],
            [0, ids[0], ids[1], ids[2]],
        )?;
    }

    // The rival scenes: career path, race modes 0..=3.
    if c.lb(NEW_RACE + RACE_PATH) != 0 || (mode as u64) >= 4 {
        return Ok(());
    }
    let _be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let players = ssx3_game_be::library::call_be_library_get_interface(c, BE_PLAYERS)?;
    let location = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let segment = rd32_any(c, location.wrapping_add(LOCATION_SEGMENT));
    let first = (mode == 0) as u32;
    let human = ssx3_game_be::player_queries::call_human_rider(c, 0)?;
    let played =
        ssx3_game_be::beintplayer_4::call_bne_player_int_get_peak_flag(c, human, segment, first)?;
    let cheat = ssx3_game_be::belibrary_2::call_be_get_rider_alt_character(c, human)?;
    if is_cheat_range(cheat) {
        return Ok(());
    }
    let character = ssx3_game_be::player_queries::call_character(c, human)?;
    let locked = gcall_t(
        c,
        BE_IS_RIVAL_LOCKED,
        [players, human, character, segment],
        [first, 0, 0, 0],
    )?;
    if locked != 0 || played != 0 {
        return Ok(());
    }
    let mut rival = u32::MAX;
    if c.read_object::<Ai, _>(ai, |a| a.computers_allocated) > 0 {
        let slot = c.read_object::<Ai, _>(ai, |a| a.computers[0]);
        let rider = rd32(c, slot.wrapping_add(SLOT_RIDER));
        rival = rider_call(c, rider, SUB_SLOT_AI_INDEX)?;
    } else if c.read_object::<Ai, _>(ai, |a| a.actors_allocated) > 0 {
        let slot = c.read_object::<Ai, _>(ai, |a| a.actors[0]);
        let rider = rd32(c, slot.wrapping_add(SLOT_RIDER));
        rival = rider_call(c, rider, SUB_SLOT_AI_INDEX)?;
    }
    let engine = script_engine(c);
    gcall_t(
        c,
        ENGINE_LIST_ADD_CHOICE,
        [engine, NIS_MAIN, CATEGORY_RIVAL_A, 1],
        [0, rival, u32::MAX, u32::MAX],
    )?;
    let engine = script_engine(c);
    gcall_t(
        c,
        ENGINE_LIST_ADD_CHOICE,
        [engine, NIS_MAIN, CATEGORY_RIVAL_B, 3],
        [0, rival, u32::MAX, u32::MAX],
    )?;
    gcall_t(
        c,
        BE_SET_RIVAL_PLAYED,
        [players, human, segment, first],
        [1, 0, 0, 0],
    )?;
    Ok(())
}

// --- Adapters for the override table. ------------------------------------------------------------

fn a_clear_skip_delay_on_enter(c: &mut Cpu) {
    adapt(c, e_clear_skip_delay_on_enter)
}

fn e_clear_skip_delay_on_enter(c: &mut Cpu, a: &Args) -> Done {
    script_engine_clear_skip_delay_on_enter(c, a.w(0));
    Ok(Out::VOID)
}

fn a_clear_skip_delay_on_exit(c: &mut Cpu) {
    adapt(c, e_clear_skip_delay_on_exit)
}

fn e_clear_skip_delay_on_exit(c: &mut Cpu, a: &Args) -> Done {
    script_engine_clear_skip_delay_on_exit(c, a.w(0));
    Ok(Out::VOID)
}

fn a_set_skip_delay(c: &mut Cpu) {
    adapt(c, e_set_skip_delay)
}

fn e_set_skip_delay(c: &mut Cpu, a: &Args) -> Done {
    script_engine_set_skip_delay(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_cam_set_owner(c: &mut Cpu) {
    adapt(c, e_cam_set_owner)
}

fn e_cam_set_owner(c: &mut Cpu, a: &Args) -> Done {
    script_obj_cam_set_owner(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_view_set_view_index(c: &mut Cpu) {
    adapt(c, e_view_set_view_index)
}

fn e_view_set_view_index(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_set_view_index(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_list_transfer(c: &mut Cpu) {
    adapt(c, e_list_transfer)
}

fn e_list_transfer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_transfer(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_list_get_entry_ext_type(c: &mut Cpu) {
    adapt(c, e_list_get_entry_ext_type)
}

fn e_list_get_entry_ext_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_get_entry_ext_type(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_get_entry_script_index(c: &mut Cpu) {
    adapt(c, e_list_get_entry_script_index)
}

fn e_list_get_entry_script_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_get_entry_script_index(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_is_next_ready(c: &mut Cpu) {
    adapt(c, e_list_is_next_ready)
}

fn e_list_is_next_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_is_next_ready(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_aux_list_add(c: &mut Cpu) {
    adapt(c, e_aux_list_add)
}

fn e_aux_list_add(c: &mut Cpu, a: &Args) -> Done {
    let t = [a.w(4), a.w(5), a.w(6)];
    Ok(Out::word(script_engine_aux_list_add(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        t,
    )?))
}

fn a_aux_list_prepare(c: &mut Cpu) {
    adapt(c, e_aux_list_prepare)
}

fn e_aux_list_prepare(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_aux_list_prepare(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_aux_list_start(c: &mut Cpu) {
    adapt(c, e_aux_list_start)
}

fn e_aux_list_start(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_aux_list_start(
        c,
        a.w(0),
        a.w(1),
        a.w(3),
    )?))
}

fn a_aux_list_stop(c: &mut Cpu) {
    adapt(c, e_aux_list_stop)
}

fn e_aux_list_stop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_aux_list_stop(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_aux_list_get_state(c: &mut Cpu) {
    adapt(c, e_aux_list_get_state)
}

fn e_aux_list_get_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_aux_list_get_state(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_spawn_script_by_id(c: &mut Cpu) {
    adapt(c, e_spawn_script_by_id)
}

fn e_spawn_script_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_spawn_script_by_id(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_v03(c: &mut Cpu) {
    adapt(c, e_v03)
}

fn e_v03(c: &mut Cpu, a: &Args) -> Done {
    script_engine_v03(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_unload_script_bank(c: &mut Cpu) {
    adapt(c, e_unload_script_bank)
}

fn e_unload_script_bank(c: &mut Cpu, a: &Args) -> Done {
    script_engine_unload_script_bank(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_view_activate(c: &mut Cpu) {
    adapt(c, e_view_activate)
}

fn e_view_activate(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_activate(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_shutdown(c: &mut Cpu) {
    adapt(c, e_shutdown)
}

fn e_shutdown(c: &mut Cpu, a: &Args) -> Done {
    script_engine_shutdown(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_queue_race_cutscene(c: &mut Cpu) {
    adapt(c, e_queue_race_cutscene)
}

fn e_queue_race_cutscene(c: &mut Cpu, _: &Args) -> Done {
    script_engine_queue_race_cutscene(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptObjCam_SetOwner called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_set_owner(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d680;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_set_owner)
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
        script_obj_cam_set_owner(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_SetViewIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_view_set_view_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281160;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_view_set_view_index)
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
        script_view_obj_set_view_index(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_1370, a_view_activate, "ScriptViewObj_Activate"),
    (
        0x0027_8710,
        a_clear_skip_delay_on_enter,
        "ScriptEngine_ClearSkipDelayOnEnter",
    ),
    (
        0x0027_9888,
        a_unload_script_bank,
        "ScriptEngine_UnloadScriptBank",
    ),
    (0x0027_d680, a_cam_set_owner, "ScriptObjCam_SetOwner"),
    (
        0x0028_1160,
        a_view_set_view_index,
        "ScriptViewObj_SetViewIndex",
    ),
    (
        0x0027_ac60,
        a_queue_race_cutscene,
        "ScriptEngine_QueueRaceCutscene",
    ),
    (0x0027_8590, a_shutdown, "ScriptEngine_Shutdown"),
    (
        0x0027_8718,
        a_clear_skip_delay_on_exit,
        "ScriptEngine_ClearSkipDelayOnExit",
    ),
    (0x0027_8de8, a_set_skip_delay, "ScriptEngine_SetSkipDelay"),
    (0x0027_8ff8, a_list_transfer, "ScriptEngine_ListTransfer"),
    (
        0x0027_9178,
        a_list_get_entry_ext_type,
        "ScriptEngine_ListGetEntryExtType",
    ),
    (
        0x0027_91a8,
        a_list_get_entry_script_index,
        "ScriptEngine_ListGetEntryScriptIndex",
    ),
    (
        0x0027_9270,
        a_list_is_next_ready,
        "ScriptEngine_ListIsNextReady",
    ),
    (0x0027_93b8, a_aux_list_add, "ScriptEngine_AuxListAdd"),
    (
        0x0027_93f8,
        a_aux_list_prepare,
        "ScriptEngine_AuxListPrepare",
    ),
    (0x0027_9428, a_aux_list_start, "ScriptEngine_AuxListStart"),
    (0x0027_9458, a_aux_list_stop, "ScriptEngine_AuxListStop"),
    (
        0x0027_94e0,
        a_aux_list_get_state,
        "ScriptEngine_AuxListGetState",
    ),
    (
        0x0027_96b8,
        a_spawn_script_by_id,
        "ScriptEngine_SpawnScriptById",
    ),
    (0x0027_9da8, a_v03, "ScriptEngine_v03"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, maybe_stale};
    use ssx3_game_base::script_engine::{GP_SCRIPT_ENGINE, ScriptObjCamera};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x5c00;
    /// This file's gate word of the fake callees (the real bodies run when it is off), their
    /// call counter, the counter of the virtual calls, the table of scripted answers (one word
    /// per entry of `FAKED`; `HASHV` means "a pointer from a hash of the call index and
    /// target") and the answers of the virtual calls (by call index modulo 16).
    const GATE: u32 = DATA + 0x5800;
    const COUNTER: u32 = GATE + 4;
    const VCOUNT: u32 = GATE + 0xc;
    const ANS_TABLE: u32 = GATE + 0x40;
    const ANS_SEQ: u32 = GATE + 0x200;
    const MAGIC: u32 = 0x5e08_0008;
    const HASHV: u32 = 0x5eed_5eed;

    /// The engine fields the fixtures write raw (`ScriptEngine`: `master_table_header`,
    /// `master_table`, `setup_info_heap`, `nis_lists`, `idle_lists`) and a camera's view slot
    /// (`ScriptObjCamera::view_index`).
    const E_MOVIES_HDR: u32 = 0x52c;
    const E_MOVIES: u32 = 0x530;
    const E_LISTS_FREE: u32 = 0x544;
    const E_LISTS_A: u32 = 0x54c;
    const E_LISTS_B: u32 = 0x624;
    const OBJ_CAM_SLOT: u32 = 0x7c;

    // Fixture data in `DATA + 0xd000..0xde00`. Tests use disjoint subsets of these roles: the
    // engine (with the list arrays' headers, the movie table, the script object of the removal
    // and the view object), or the race fixture (world, game-mode manager, game, view manager,
    // AI, two slots and riders with their vtables, the location record).
    const ENGINE: u32 = DATA + 0xd000;
    const VIEW_OBJ: u32 = DATA + 0xd600;
    const WORLD: u32 = DATA + 0xd000;
    const GMM: u32 = DATA + 0xd100;
    const GAME: u32 = DATA + 0xd200;
    const VIEW_MAN: u32 = DATA + 0xd300;
    const AI: u32 = DATA + 0xd400;
    const SLOT_A: u32 = DATA + 0xd500;
    const SLOT_B: u32 = DATA + 0xd520;
    const OBJ: u32 = DATA + 0xd980;
    const OBJ_CLASS_AT: u32 = DATA + 0xda00;
    const MOVIES_HDR: u32 = DATA + 0xdb00;
    const MOVIES: u32 = DATA + 0xdb20;
    /// A rider's only read word is `+0x6c0` (the sub-object's vtable pointer): the riders sit
    /// so that it lands on 0xd900 and 0xd910.
    const RIDER_A: u32 = DATA + 0xd900 - RIDER_SUB;
    const RIDER_B: u32 = DATA + 0xd910 - RIDER_SUB;
    const SUB_VT_A: u32 = DATA + 0xd920;
    const SUB_VT_B: u32 = DATA + 0xd980;
    const TABLE_A: u32 = DATA + 0xdc10;
    const TABLE_B: u32 = DATA + 0xdd10;
    const LOCATION: u32 = DATA + 0xdc00;
    const ENGINE_G: u32 = DATA + 0xdd00;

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

    /// The eight argument registers as the compiled caller leaves 32-bit values (sign-extended):
    /// `first`, then random words (the registers the functions hand on untouched).
    fn args8(c: &mut Cpu, r: &mut Rng, first: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            let v = match first.get(i) {
                Some(v) => *v,
                None => r.next_u32(),
            };
            c.g[reg][0] = sx(v);
        }
    }

    /// The virtual and function-pointer calls (target `FAKE`) answer the word of `ANS_SEQ`
    /// picked by their call index.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == fakes::FAKE {
            let n = c.bus.read32(VCOUNT);
            c.bus.write32(VCOUNT, n + 1);
            let v = c.bus.read32(ANS_SEQ + 4 * (n & 15));
            Map::AsWith(*r, v as u64)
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
                let mut r = fakes::machine(c, seed, 0x5e08_0008 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    const FAKED: &[u32] = &[
        GET_INSTANCE,
        SET_OBJ_BINDING_FILTER,
        VIEW_RESET,
        GET_SEQ_INSTANCE,
        IS_PLAYING_SCRIPT,
        FOCUS_ADD_BOX,
        SCRIPT_OBJ_ACTIVATE,
        FIND_BANK_SLOT_BY_ID,
        UNLOAD_BANK,
        ENGINE_LIST_ADD_CHOICE,
        STOP_ALL,
        KILL_ALL_PROCESSES,
        OBJ_UNREGISTER,
        UNLOAD_WORLD_SCRIPTS,
        DATA_INSTANCES_REMOVE_ALL,
        MOVIE_STOP,
        LIST_DTOR,
        MEM_FREE,
        SET_SCRIPT_SURFACE_MODE,
        EXIT_SCRIPT_MODE,
        LIST_TAKE_FROM,
        LIST_GET_ENTRY_EXT_TYPE,
        LIST_GET_ENTRY_SCRIPT_INDEX,
        LIST_IS_NEXT_READY,
        LIST_ADD_CHOICE,
        LIST_PREPARE,
        LIST_START,
        LIST_STOP,
        POLL_ASYNC_LOADS,
        LIST_GET_STATE,
        SPAWN_SCRIPT,
        GET_SCRIPT_OBJ,
        VIEW_REMOVE_CAM,
        VIEW_SET_TRANSITION,
        REMOVE_SCRIPT_OBJ,
        BE_GET_INSTANCE,
        BE_GET_INTERFACE,
        BE_GET_CHEAT_CHARACTER,
        BE_GET_LOCATION,
        BE_GET_HUMAN_RIDER,
        BE_IS_RIVAL_PLAYED,
        BE_GET_RIDER_CHAR,
        BE_IS_RIVAL_LOCKED,
        BE_SET_RIVAL_PLAYED,
    ];

    /// What a fake callee answers: the scripted word for its target, else a pointer from a hash
    /// of the call index and the target (both sides make the same calls in the same order).
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let slot = FAKED
            .iter()
            .position(|a| *a == addr)
            .expect("a faked callee");
        let scripted = c.bus.read32(ANS_TABLE + 4 * slot as u32);
        let v0 = if scripted == HASHV {
            0x0080_0000 + (h as u32 & 0x3fff0)
        } else {
            scripted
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
            /// this machine, every answer unscripted, the virtual calls answering 0.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                c.bus.write32(VCOUNT, 0);
                for i in 0..FAKED.len() as u32 {
                    c.bus.write32(ANS_TABLE + 4 * i, HASHV);
                }
                for i in 0..16 {
                    c.bus.write32(ANS_SEQ + 4 * i, 0);
                }
            }
        };
    }

    gate_fakes! {
        (fk_get_instance, PV_GET_INSTANCE, GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0027D2E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_obj_binding_filter, PV_SET_OBJ_BINDING_FILTER, SET_OBJ_BINDING_FILTER, ssx3_ee::s07::OVERRIDE_0027D0C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_reset, PV_VIEW_RESET, VIEW_RESET, ssx3_ee::s07::OVERRIDE_00281A50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_seq_instance, PV_GET_SEQ_INSTANCE, GET_SEQ_INSTANCE, ssx3_ee::s07::OVERRIDE_00282C18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_playing_script, PV_IS_PLAYING_SCRIPT, IS_PLAYING_SCRIPT, ssx3_ee::s07::OVERRIDE_00279370, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_focus_add_box, PV_FOCUS_ADD_BOX, FOCUS_ADD_BOX, ssx3_ee::s00::OVERRIDE_001033B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_script_obj_activate, PV_SCRIPT_OBJ_ACTIVATE, SCRIPT_OBJ_ACTIVATE, ssx3_ee::s07::OVERRIDE_00283430, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_bank_slot_by_id, PV_FIND_BANK_SLOT_BY_ID, FIND_BANK_SLOT_BY_ID, ssx3_ee::s07::OVERRIDE_0027B578, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unload_bank, PV_UNLOAD_BANK, UNLOAD_BANK, ssx3_ee::s07::OVERRIDE_0027B410, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_list_add_choice, PV_ENGINE_LIST_ADD_CHOICE, ENGINE_LIST_ADD_CHOICE, ssx3_ee::s07::OVERRIDE_00278E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop_all, PV_STOP_ALL, STOP_ALL, ssx3_ee::s07::OVERRIDE_00278A98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_kill_all_processes, PV_KILL_ALL_PROCESSES, KILL_ALL_PROCESSES, ssx3_ee::s07::OVERRIDE_002823F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_unregister, PV_OBJ_UNREGISTER, OBJ_UNREGISTER, ssx3_ee::s07::OVERRIDE_002832D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unload_world_scripts, PV_UNLOAD_WORLD_SCRIPTS, UNLOAD_WORLD_SCRIPTS, ssx3_ee::s07::OVERRIDE_00278CD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_data_instances_remove_all, PV_DATA_INSTANCES_REMOVE_ALL, DATA_INSTANCES_REMOVE_ALL, ssx3_ee::s07::OVERRIDE_00275B08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_movie_stop, PV_MOVIE_STOP, MOVIE_STOP, ssx3_ee::s07::OVERRIDE_00283818, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_dtor, PV_LIST_DTOR, LIST_DTOR, ssx3_ee::s07::OVERRIDE_00275D90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_script_surface_mode, PV_SET_SCRIPT_SURFACE_MODE, SET_SCRIPT_SURFACE_MODE, ssx3_ee::s09::OVERRIDE_002EF368, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_exit_script_mode, PV_EXIT_SCRIPT_MODE, EXIT_SCRIPT_MODE, ssx3_ee::s07::OVERRIDE_0027BF90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_take_from, PV_LIST_TAKE_FROM, LIST_TAKE_FROM, ssx3_ee::s07::OVERRIDE_00276198, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_entry_ext_type, PV_LIST_GET_ENTRY_EXT_TYPE, LIST_GET_ENTRY_EXT_TYPE, ssx3_ee::s07::OVERRIDE_00276A08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_entry_script_index, PV_LIST_GET_ENTRY_SCRIPT_INDEX, LIST_GET_ENTRY_SCRIPT_INDEX, ssx3_ee::s07::OVERRIDE_00276A78, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_is_next_ready, PV_LIST_IS_NEXT_READY, LIST_IS_NEXT_READY, ssx3_ee::s07::OVERRIDE_00277100, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_add_choice, PV_LIST_ADD_CHOICE, LIST_ADD_CHOICE, ssx3_ee::s07::OVERRIDE_00275ED0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_prepare, PV_LIST_PREPARE, LIST_PREPARE, ssx3_ee::s07::OVERRIDE_00276270, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_start, PV_LIST_START, LIST_START, ssx3_ee::s07::OVERRIDE_00276388, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_stop, PV_LIST_STOP, LIST_STOP, ssx3_ee::s07::OVERRIDE_00276868, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_poll_async_loads, PV_POLL_ASYNC_LOADS, POLL_ASYNC_LOADS, ssx3_ee::s07::OVERRIDE_00278918, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_state, PV_LIST_GET_STATE, LIST_GET_STATE, ssx3_ee::s07::OVERRIDE_00276B98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_spawn_script, PV_SPAWN_SCRIPT, SPAWN_SCRIPT, ssx3_ee::s07::OVERRIDE_002795D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_script_obj, PV_GET_SCRIPT_OBJ, GET_SCRIPT_OBJ, ssx3_ee::s07::OVERRIDE_0027D320, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_remove_cam, PV_VIEW_REMOVE_CAM, VIEW_REMOVE_CAM, ssx3_ee::s07::OVERRIDE_002811E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_set_transition, PV_VIEW_SET_TRANSITION, VIEW_SET_TRANSITION, ssx3_ee::s07::OVERRIDE_002812E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_remove_script_obj, PV_REMOVE_SCRIPT_OBJ, REMOVE_SCRIPT_OBJ, ssx3_ee::s07::OVERRIDE_0027CF88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_instance, PV_BE_GET_INSTANCE, BE_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_interface, PV_BE_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_cheat_character, PV_BE_GET_CHEAT_CHARACTER, BE_GET_CHEAT_CHARACTER, ssx3_ee::s01::OVERRIDE_0014A0B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_location, PV_BE_GET_LOCATION, BE_GET_LOCATION, ssx3_ee::s01::OVERRIDE_00144BC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_human_rider, PV_BE_GET_HUMAN_RIDER, BE_GET_HUMAN_RIDER, ssx3_ee::s01::OVERRIDE_00146E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_is_rival_played, PV_BE_IS_RIVAL_PLAYED, BE_IS_RIVAL_PLAYED, ssx3_ee::s01::OVERRIDE_00146150, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_rider_char, PV_BE_GET_RIDER_CHAR, BE_GET_RIDER_CHAR, ssx3_ee::s01::OVERRIDE_00147398, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_is_rival_locked, PV_BE_IS_RIVAL_LOCKED, BE_IS_RIVAL_LOCKED, ssx3_ee::s01::OVERRIDE_001464D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_set_rival_played, PV_BE_SET_RIVAL_PLAYED, BE_SET_RIVAL_PLAYED, ssx3_ee::s01::OVERRIDE_00146320, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Script the answer of the callee at `addr`.
    fn ans(c: &mut Cpu, addr: u32, v: u32) {
        let slot = FAKED
            .iter()
            .position(|a| *a == addr)
            .expect("a faked callee");
        c.bus.write32(ANS_TABLE + 4 * slot as u32, v);
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// A machine with the fakes armed, the engine words random and `gp - 0x848` / `gp - 0x84c`
    /// pointing at the world and the global engine.
    fn engine(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        noise(c, r, ENGINE, 0x258);
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, GAME_GP - GP_SCRIPT_ENGINE, ENGINE_G);
    }

    /// A list array at `table` with `count` elements (its header word).
    fn array(c: &mut Cpu, table: u32, count: u32) {
        put32(c, table - ARRAY_HEADER, count);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// The five setters, each with a random object and value.
    #[test]
    fn clear_skip_delay_on_enter_boundary() {
        run(
            a_clear_skip_delay_on_enter,
            0x0027_8710,
            SEEDS,
            &|c, r, _| {
                engine(c, r);
                args8(c, r, &[ENGINE]);
                maybe_stale::<ScriptEngine>(c, r, ENGINE);
            },
        );
    }

    #[test]
    fn clear_skip_delay_on_exit_boundary() {
        run(
            a_clear_skip_delay_on_exit,
            0x0027_8718,
            SEEDS,
            &|c, r, _| {
                engine(c, r);
                args8(c, r, &[ENGINE]);
                maybe_stale::<ScriptEngine>(c, r, ENGINE);
            },
        );
    }

    #[test]
    fn set_skip_delay_boundary() {
        run(a_set_skip_delay, 0x0027_8de8, SEEDS, &|c, r, _| {
            engine(c, r);
            let delay = r.next_u32();
            args8(c, r, &[ENGINE, delay]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    #[test]
    fn cam_set_owner_boundary() {
        run(a_cam_set_owner, 0x0027_d680, SEEDS, &|c, r, _| {
            engine(c, r);
            let owner = r.next_u32();
            args8(c, r, &[ENGINE, owner]);
            maybe_stale::<ScriptObjCamera>(c, r, ENGINE);
        });
    }

    #[test]
    fn view_set_view_index_boundary() {
        run(a_view_set_view_index, 0x0028_1160, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32();
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptObjCamMgr>(c, r, ENGINE);
        });
    }

    /// The same array (no transfer, answer 1) and two different ones (the callee called with the
    /// two entries, `to` and the array base).
    #[test]
    fn list_transfer_boundary() {
        store_v0!(t, a_list_transfer);
        run(t, 0x0027_8ff8, SEEDS, &|c, r, _| {
            engine(c, r);
            let from = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
            let to = pick(r, &[from, 0, 3, 7]);
            args8(c, r, &[ENGINE, from, to]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// Both entry-reading wrappers: random list base, index and `a2`/`a3`.
    #[test]
    fn list_get_entry_ext_type_boundary() {
        store_v0!(t, a_list_get_entry_ext_type);
        run(t, 0x0027_9178, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    #[test]
    fn list_get_entry_script_index_boundary() {
        store_v0!(t, a_list_get_entry_script_index);
        run(t, 0x0027_91a8, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// `a1` of the callee is the entry's byte offset.
    #[test]
    fn list_is_next_ready_boundary() {
        store_v0!(t, a_list_is_next_ready);
        run(t, 0x0027_9270, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// `flag` zero and nonzero (`a2` 0 or 8), random `t0..t2`.
    #[test]
    fn aux_list_add_boundary() {
        store_v0!(t, a_aux_list_add);
        run(t, 0x0027_93b8, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            let choice = r.next_u32();
            let flag = pick(r, &[0, 1, 0x1234]);
            args8(c, r, &[ENGINE, index, choice, flag]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// `flag` zero (mode 0) and nonzero (mode 2).
    #[test]
    fn aux_list_prepare_boundary() {
        store_v0!(t, a_aux_list_prepare);
        run(t, 0x0027_93f8, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            let flag = pick(r, &[0, 1, 0x1234]);
            args8(c, r, &[ENGINE, index, flag]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    #[test]
    fn aux_list_start_boundary() {
        store_v0!(t, a_aux_list_start);
        run(t, 0x0027_9428, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    #[test]
    fn aux_list_stop_boundary() {
        store_v0!(t, a_aux_list_stop);
        run(t, 0x0027_9458, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// The poll, then the state of the entry (the poll's registers handed on).
    #[test]
    fn aux_list_get_state_boundary() {
        store_v0!(t, a_aux_list_get_state);
        run(t, 0x0027_94e0, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 4, 0xffff_ffff]);
            args8(c, r, &[ENGINE, index]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// The movie table: no records, a negative count (no search) and 1, 3 or 5 records; the id
    /// the first, a middle or the last record's, or none (-1).
    #[test]
    fn spawn_script_by_id_boundary() {
        store_v0!(t, a_spawn_script_by_id);
        run(t, 0x0027_96b8, SEEDS, &|c, r, _| {
            engine(c, r);
            put32(c, ENGINE + E_MOVIES_HDR, MOVIES_HDR);
            put32(c, ENGINE + E_MOVIES, MOVIES);
            let count = pick(r, &[0, 1, 3, 5, 5, 0xffff_fffe]);
            put32(c, MOVIES_HDR, count);
            for k in 0..5u32 {
                let rec = MOVIES + k * MOVIE_SIZE;
                noise(c, r, rec, 3);
                put32(c, rec + MOVIE_KEY, 0x100 + k);
            }
            let id = 0x100 + pick(r, &[0, 1, 2, 3, 4, 9]);
            args8(c, r, &[ENGINE, id]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    /// The script object of a camera (kind 1, a random view slot), a view (kind 2: the class
    /// record with a random delta and the callback, answered a random view slot), another kind
    /// and kind 0; then the removal.
    #[test]
    fn v03_boundary() {
        run(a_v03, 0x0027_9da8, SEEDS, &|c, r, _| {
            engine(c, r);
            ans(c, GET_SCRIPT_OBJ, OBJ);
            noise(c, r, OBJ, 0x20);
            let kind = pick(r, &[1, 2, 3, 0, 1, 2]);
            put32(c, OBJ + OBJ_KIND, kind);
            let slot = pick(r, &[0, 1, 5]);
            put32(c, OBJ + OBJ_CAM_SLOT, slot);
            put32(c, OBJ + OBJ_CLASS, OBJ_CLASS_AT);
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(OBJ_CLASS_AT + CLASS_DELTA, delta as u16);
            put32(c, OBJ_CLASS_AT + CLASS_CALLBACK, fakes::FAKE);
            let view = pick(r, &[0, 1, 2, 7]);
            put32(c, ANS_SEQ, view);
            let index = r.next_u32();
            args8(c, r, &[ENGINE, index]);
            // Half the seeds: the object is a live scripted camera (read for kind 1 only).
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    /// The slot found (0, 5, the top positive) and not found (negative): the unload with it.
    #[test]
    fn unload_script_bank_boundary() {
        run(a_unload_script_bank, 0x0027_9888, SEEDS, &|c, r, _| {
            engine(c, r);
            let slot = pick(r, &[0, 5, 0x7fff_ffff, 0xffff_ffff, 0x8000_0000]);
            ans(c, FIND_BANK_SLOT_BY_ID, slot);
            let id = r.next_u32();
            args8(c, r, &[ENGINE, id]);
        });
    }

    /// The view object (an index word, a focus-manager chain behind the world), the sequence
    /// playing (a nonzero answer: the focus box added, `+0x110` set) and not.
    #[test]
    fn view_activate_boundary() {
        run(a_view_activate, 0x0028_1370, SEEDS, &|c, r, _| {
            engine(c, r);
            put32(c, WORLD + W_GAME, GAME);
            put32(c, GAME + GAME_AI, AI);
            noise(c, r, AI + AI_FOCUS, 1);
            let playing = pick(r, &[0, 1, 0x1234, 0xffff_ffff]);
            ans(c, IS_PLAYING_SCRIPT, playing);
            let flag = pick(r, &[0, 1, 0xdead]);
            args8(c, r, &[VIEW_OBJ, flag]);
            maybe_stale::<ScriptObjCamMgr>(c, r, VIEW_OBJ);
        });
    }

    /// Both list arrays absent or present with 0, 1 or 2 elements (the destructors from the last
    /// down), the free-list block present or not; random `a1..a3`.
    #[test]
    fn shutdown_boundary() {
        run(a_shutdown, 0x0027_8590, SEEDS, &|c, r, _| {
            engine(c, r);
            for (field, table) in [(E_LISTS_A, TABLE_A), (E_LISTS_B, TABLE_B)] {
                let present = pick(r, &[0, 1, 1]) != 0;
                put32(c, ENGINE + field, if present { table } else { 0 });
                array(c, table, pick(r, &[0, 1, 2]));
            }
            let free = pick(r, &[0, 1]);
            put32(
                c,
                ENGINE + E_LISTS_FREE,
                if free != 0 { DATA + 0xdd80 } else { 0 },
            );
            args8(c, r, &[ENGINE]);
            maybe_stale::<ScriptEngine>(c, r, ENGINE);
        });
    }

    // --- The race cut-scene queue. ---------------------------------------------------------------

    /// The race fixture: the world chain, the AI with its riders (a rider's sub-object vtable has
    /// slots 7 and 8 set to fakes with a random delta), two slots, the race record, the ranking,
    /// the rank-to-AI table and the podium script table, the location record (aligned or not),
    /// the answers of the virtual calls (the sequence) and of the callees.
    fn race(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, GAME_GP - GP_SCRIPT_ENGINE, ENGINE_G);
        put32(c, WORLD + W_GAME_MODE_MAN, GMM);
        put32(c, WORLD + W_GAME, GAME);
        put32(c, GAME + GAME_VIEW_MAN, VIEW_MAN);
        put32(c, GAME + GAME_AI, AI);
        // The last heat usually, one view usually.
        put32(c, GMM + GMM_LAST_HEAT, pick(r, &[1, 1, 1, 0]));
        put32(c, VIEW_MAN + VIEW_MAN_COUNT, pick(r, &[1, 1, 1, 2]));
        // Riders by AI index (also index -1), two slots, the vtables.
        for k in 0..7u32 {
            let rider = if k % 2 == 0 { RIDER_A } else { RIDER_B };
            put32(c, AI + AI_RIDERS - 4 + 4 * k, rider);
        }
        put32(c, AI + AI_SLOTS, SLOT_A);
        put32(c, AI + AI_SLOTS + 4, SLOT_B);
        put32(c, AI + AI_SLOTS + 8, SLOT_A);
        put32(c, AI + AI_FIRST, SLOT_A);
        put32(c, AI + AI_OTHER, SLOT_B);
        put32(c, SLOT_A + SLOT_RIDER, RIDER_A);
        put32(c, SLOT_B + SLOT_RIDER, RIDER_B);
        put32(c, RIDER_A + RIDER_SUB, SUB_VT_A);
        put32(c, RIDER_B + RIDER_SUB, SUB_VT_B);
        for vt in [SUB_VT_A, SUB_VT_B] {
            for slot in [SUB_SLOT_AI_INDEX, SUB_SLOT_HUMAN] {
                let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
                c.bus.write16(vt + 8 * slot, delta as u16);
                put32(c, vt + 8 * slot + 4, fakes::FAKE);
            }
        }
        put32(c, AI + AI_RIDER_COUNT, pick(r, &[0, 1, 3, 6]));
        put32(c, AI + AI_SLOT_COUNT, pick(r, &[0, 1, 2, 3, 3]));
        put32(c, AI + AI_FIRST_COUNT, pick(r, &[0, 1, 2]));
        put32(c, AI + AI_OTHER_COUNT, pick(r, &[0, 1, 2]));
        // The race record: mode (-1, 0..=5), path (career mostly).
        let mode = pick(r, &[0, 1, 2, 3, 0, 4, 5, 0xffff_ffff]);
        c.bus.write8(NEW_RACE + RACE_MODE, mode as u8);
        c.bus
            .write8(NEW_RACE + RACE_PATH, pick(r, &[0, 0, 0, 1]) as u8);
        // The ranking by AI index (the answers of slot 7 are 0..=7), who stands where, the table.
        for k in 0..8u32 {
            put32(
                c,
                RANKING + 4 * k,
                pick(r, &[0, 1, 2, 3, 4, 5, 0xffff_ffff]),
            );
        }
        for k in 0..3u32 {
            put32(
                c,
                CHAR_RANK + 4 * k,
                pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5]),
            );
        }
        noise(c, r, PODIUM_TABLE, 4);
        // The virtual calls' answers: small indices and booleans.
        for k in 0..16u32 {
            put32(c, ANS_SEQ + 4 * k, pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]));
        }
        // The location record, aligned to 8 or only to 4.
        let loc = LOCATION + pick(r, &[0, 4]);
        noise(c, r, LOCATION, 0x1c);
        ans(c, BE_GET_LOCATION, loc);
        ans(c, BE_GET_HUMAN_RIDER, pick(r, &[0, 1, 2, 9]));
        ans(
            c,
            BE_GET_CHEAT_CHARACTER,
            pick(r, &[0, 9, 10, 15, 20, 21, 0x1c, 0xffff_ffff]),
        );
        ans(c, BE_IS_RIVAL_PLAYED, pick(r, &[0, 0, 1]));
        ans(c, BE_IS_RIVAL_LOCKED, pick(r, &[0, 0, 1]));
        ans(c, BE_GET_RIDER_CHAR, pick(r, &[0, 3, 12]));
    }

    /// Free ride, not the last heat, two views, a negative mode (nothing), a career race with a
    /// human in the top three (the podium choice: a category from the table by the best human
    /// rank, the champion's cheat check at rank 0), the rival scenes (played, locked, a cheat
    /// character: nothing; first or other rider as the rival) and non-career paths. Random
    /// entry registers. A callee that unwinds is not reached.
    #[test]
    fn queue_race_cutscene_boundary() {
        run(a_queue_race_cutscene, 0x0027_ac60, 600, &|c, r, _| {
            race(c, r);
            args8(c, r, &[]);
            // Half the seeds: the game mode manager, and independently the view manager, are
            // live typed objects with wrong bytes behind them.
            if r.next_u32() % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, GMM);
            }
            if r.next_u32() % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, VIEW_MAN);
            }
        });
    }
}
