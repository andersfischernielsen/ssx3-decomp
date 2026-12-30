//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-1`): the script engine's list front end (the per-slot
//! script lists, their start, pause, skip and queries), its per-frame update, the locator table,
//! the load/unload of the world's scripts and the process tick.
//!
//! List `list-n6-scripter-ssxscriptengine-2` adds the second batch: the list queries (play
//! status, count, active-list field, playing), the aux-list stop, the script spawns (chosen,
//! by key, play instance, find index), the bank load/cancel/data-removed handlers, the
//! sequence events (`OnSeq*`) and the intro-script queue. After a callee the old bodies leave
//! the argument registers as the callee found them (the call oracle's fakes do not clobber),
//! so the typed bodies hand the entry values on to the next call where the old body did.
//!
//! The engine's own fields are typed (`ssx3_game_base::script_engine::ScriptEngine`, issue #407):
//! the master (movie) table (`master_table_header`: a count word; `master_table`: 12-byte records
//! with the movie key at `+4`), the world-script filter file, header and table
//! (`filter_table_async_handle`, `filter_table_header`, `category_filter_table`), the NIS lists
//! (`nis_lists`, `ScriptList` records of 0xcc bytes), the playing list (`playing_nis_list`, 2 is
//! "script mode off"), the skip delay (`num_frames_no_skip`, in 60 Hz frames), the locator table
//! (`anchor_table_db`, one word per logical section), the async count (`num_asyncs`) and the
//! idle lists (`idle_lists`). What stays guest: the listener (`+0x2a8`, the vptr of a gcc 2.9x
//! vtable; slot 4 (`+0x20`) is the "accept a view command" call of `ScriptEngine_v06`) and each
//! camera manager's cScriptObject header word `+4`; the embedded objects (the video engine, the
//! camera managers, the event object, the bank managers) only go to their methods by address.
//! - The world (`gp - 0x848`): `+0x84` is the section/rider manager, whose `+0xc` is the rider
//!   table (`+0x7c` count, `+0x40` slots of rider pointers), `+0x48` the HUD state owner, `+0x78`
//!   the logical section name and `+0x94` the HUD flag target. A rider's `+0xdf0` is its input
//!   map.
//!
//! Calls into code that is still register-level are `gcall`s by address (the list functions,
//! `ScriptEngine_*` helpers of this file too, so the call logs match the old bodies'). Every
//! argument register the old body leaves set for a callee is passed on: `a1..a3` (and `t0..t3`
//! for the two wide wrappers) of the entry are real parameters of the typed functions where the
//! old body hands them on untouched, as the call log compares them.
//!
//! Floats: none; the skip delay is an integer. The delay counts 60 Hz frames: above 60 Hz it goes
//! down once per 60 Hz frame (`tick::frame60_due`), as the old body did.
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loop back edges (and with it
//! the resume entries of `ScriptEngine_Update`), stack frames and saved registers, the scratch
//! values the old bodies left in registers.

/// `ScriptEngine_StopMainLists(engine)`.
#[cfg(test)]
const STOP_MAIN_LISTS: u32 = 0x0027_90f8;
/// `ScriptEngine_StopAuxLists(engine)`.
#[cfg(test)]
const STOP_AUX_LISTS: u32 = 0x0027_9488;
/// `ScriptEngine_StopAllProcessSeqs(engine)`.
#[cfg(test)]
const STOP_ALL_PROCESS_SEQS: u32 = 0x0028_2390;
/// `ScriptList_SetPausedNested(list, paused)`.
#[cfg(test)]
const SET_PAUSED_NESTED: u32 = 0x0027_66b0;
/// `ScriptList_GetEntryType(list, entry)`.
#[cfg(test)]
const GET_ENTRY_TYPE: u32 = 0x0027_6998;
/// `ScriptList_Add(list, cmd, arg)`.
#[cfg(test)]
const LIST_ADD: u32 = 0x0027_5dd8;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::input::read_input;
use ssx3_game_base::inseq_state::read_script_player_entity;
use ssx3_game_base::race::rider_owner::read_player_fields;
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{
    ScriptEngine, read_script_engine, script_engine, with_script_engine,
};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptList_Skip(list, arg)`.
#[cfg(test)]
const LIST_SKIP: u32 = 0x0027_66d0;
/// `ScriptList_AddMovie(list, ...)` (seven arguments).
const LIST_ADD_MOVIE: u32 = 0x0027_6048;
/// `ScriptList_AddChoice(list, ...)` (seven arguments).
const LIST_ADD_CHOICE: u32 = 0x0027_5ed0;
/// `SectionMan_FindLogicalSection(name)`: the locator table index.
#[cfg(test)]
const FIND_LOGICAL_SECTION: u32 = 0x0022_e0e0;
/// `ScriptEngine_PollAsyncLoads(engine)`.
#[cfg(test)]
const POLL_ASYNC_LOADS: u32 = 0x0027_8918;
/// `ScriptEngine_IsBankSlotLoaded(engine, slot)`.
#[cfg(test)]
const IS_BANK_SLOT_LOADED: u32 = 0x0027_bf50;
/// `ScriptList_IsCurrentSkippable(list)`.
#[cfg(test)]
const IS_CURRENT_SKIPPABLE: u32 = 0x0027_70c0;
/// `ScriptList_GetState(list)`.
#[cfg(test)]
const LIST_GET_STATE: u32 = 0x0027_6b98;
/// `ScriptList_Start(list, a, b)`.
#[cfg(test)]
const LIST_START: u32 = 0x0027_6388;
/// `WorldPainter_SetScriptSurfaceMode(mode)`.
#[cfg(test)]
const SET_SCRIPT_SURFACE_MODE: u32 = 0x002e_f368;
/// `ScriptEngine_UnloadBank(engine, slot)`.
#[cfg(test)]
const UNLOAD_BANK: u32 = 0x0027_b410;
/// `AsyncFile_Cancel(file)`.
#[cfg(test)]
const ASYNC_FILE_CANCEL: u32 = 0x003d_faf0;
/// `AsyncFile_GetResult(file, a, b)`.
#[cfg(test)]
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
/// `MEM_Free(ptr)`.
#[cfg(test)]
const MEM_FREE: u32 = 0x0025_23a8;
/// `ScriptEngine_ListStop(engine, index)`.
#[cfg(test)]
const ENGINE_LIST_STOP: u32 = 0x0027_90a0;
/// `ScriptEngine_ListAddMovie(engine, list, ...)`.
const ENGINE_LIST_ADD_MOVIE: u32 = 0x0027_8e90;
/// `ScriptEngine_TickProcess(engine, key)`.
#[cfg(test)]
const TICK_PROCESS: u32 = 0x0028_2450;
/// `ScriptEngine_GetProcessInSeq(engine, key)`.
#[cfg(test)]
const GET_PROCESS_IN_SEQ: u32 = 0x0028_2bf0;
/// `ScriptViewObj_Update(view)`.
#[cfg(test)]
const VIEW_UPDATE: u32 = 0x0028_1100;
/// `ScriptList_Update(list)`.
#[cfg(test)]
const LIST_UPDATE: u32 = 0x0027_6cc8;
/// `ScriptEngine_UpdateProcesses(engine)`.
#[cfg(test)]
const UPDATE_PROCESSES: u32 = 0x0028_20b0;
/// `ScriptMovie_Update(movie)`.
#[cfg(test)]
const MOVIE_UPDATE: u32 = 0x0028_3aa0;
/// `ScriptAudioObj_UpdateSounds(audio)`.
#[cfg(test)]
const AUDIO_UPDATE: u32 = 0x0028_0640;
/// `ScriptList_CanSkip(list)`.
#[cfg(test)]
const CAN_SKIP: u32 = 0x0027_7060;
/// `ScriptEngine_ExitScriptMode(engine)`.
#[cfg(test)]
const EXIT_SCRIPT_MODE: u32 = 0x0027_bf90;
/// `ScriptList_IsPaused(list)`.
#[cfg(test)]
const IS_PAUSED: u32 = 0x0027_7298;
/// `ScriptList_SkipCurrent(list)`.
#[cfg(test)]
const SKIP_CURRENT: u32 = 0x0027_6f48;
/// `StrHash(name)` (through the function table).
#[cfg(test)]
const STR_HASH: u32 = 0x0031_7670;
/// `UIStateMgr_FindState(owner, hash)`.
const UI_STATE_FIND: u32 = 0x0039_f9d8;
/// `LoadIndicator_SetBusy(target, 1)` / `LoadIndicator_ClearBusy(target, 1)`.
const HUD_BUSY_SET: u32 = 0x001f_36c0;
const HUD_BUSY_CLEAR: u32 = 0x001f_36d8;
/// `InputBinding_EvalBool(binding, id)`.
#[cfg(test)]
const INPUT_EVAL_BOOL: u32 = 0x0032_0c48;
/// `ScriptList_GetPlayStatus(list, offset)`.
const LIST_GET_PLAY_STATUS: u32 = 0x0027_6bd8;
/// `ScriptList_Count(list, offset)`.
const LIST_COUNT: u32 = 0x0027_6ca8;
/// `ScriptList_GetFieldB0(list, engine)`.
#[cfg(test)]
const LIST_GET_FIELD_B0: u32 = 0x0027_72b8;
/// `ScriptList_IsPlayingScript(list, ...)`.
#[cfg(test)]
const LIST_IS_PLAYING_SCRIPT: u32 = 0x0027_71c8;
/// `ScriptList_Stop(list, 1)`.
#[cfg(test)]
const LIST_STOP: u32 = 0x0027_6868;
/// `ScriptEngine_ChooseScript(engine, category, ...)`: the chosen script record, or null.
const CHOOSE_SCRIPT: u32 = 0x0027_b0c0;
/// `ScriptEngine_PopFreeNode(engine)` / `ScriptEngine_PushFreeNode(engine, node)`.
#[cfg(test)]
const POP_FREE_NODE: u32 = 0x0027_bd78;
#[cfg(test)]
const PUSH_FREE_NODE: u32 = 0x0027_bd90;
/// `ScriptEngine_StartScript(engine, script, node)`: negative on failure.
#[cfg(test)]
const START_SCRIPT: u32 = 0x0028_21a0;
/// `ScriptEngine_GetInstanceScript(engine, process)`.
#[cfg(test)]
const GET_INSTANCE_SCRIPT: u32 = 0x0027_a668;
/// `ScriptEngine_RunProcess(engine, key, a, b)`.
#[cfg(test)]
const RUN_PROCESS: u32 = 0x0028_22a0;
/// `sprintf(buffer, format, ...)`.
const SPRINTF: u32 = 0x0041_7828;
/// `ScriptEngine_FindFreeBankSlot(engine)`.
#[cfg(test)]
const FIND_FREE_BANK_SLOT: u32 = 0x0027_b528;
/// `ScriptEngine_LoadBankAsync(engine, slot, name, size, id, 0, 0)`.
const LOAD_BANK_ASYNC: u32 = 0x0027_b370;
/// `ScriptEngine_FindBankSlotById(engine, id, 2)`.
#[cfg(test)]
const FIND_BANK_SLOT_BY_ID: u32 = 0x0027_b578;
/// `ScriptEngine_CancelBankLoad(engine, slot, id)`.
#[cfg(test)]
const CANCEL_BANK_LOAD: u32 = 0x0027_b4b8;
/// `ScriptData_GetBankList(data, id)`.
#[cfg(test)]
const GET_BANK_LIST: u32 = 0x0027_c078;
/// `ScriptEngine_UnregisterScript(engine, handle)`.
#[cfg(test)]
const UNREGISTER_SCRIPT: u32 = 0x0028_2178;
/// `ScriptAnimBankMan_RemoveBank(manager, id)`, `ScriptSoundBankMan_RemoveBank(manager, id)`.
#[cfg(test)]
const ANIM_BANK_REMOVE: u32 = 0x0027_5650;
#[cfg(test)]
const SOUND_BANK_REMOVE: u32 = 0x0028_3610;
/// `ScriptEngine_SeqListenerOnStart(engine, seq)` / `...OnStop(engine, seq)`.
#[cfg(test)]
const SEQ_LISTENER_ON_START: u32 = 0x0028_29d0;
#[cfg(test)]
const SEQ_LISTENER_ON_STOP: u32 = 0x0028_2a18;
/// `ScriptEngine_GetSeqProcessId(engine, seq)`.
#[cfg(test)]
const GET_SEQ_PROCESS_ID: u32 = 0x0028_2be0;
/// `ScriptList_OnSeqStart/OnSeqAdvance/OnSeqEnd/OnSeqStopped(list, process, seq, ...)`.
#[cfg(test)]
const LIST_ON_SEQ_START: u32 = 0x0027_72c0;
#[cfg(test)]
const LIST_ON_SEQ_ADVANCE: u32 = 0x0027_7310;
#[cfg(test)]
const LIST_ON_SEQ_END: u32 = 0x0027_73a0;
#[cfg(test)]
const LIST_ON_SEQ_STOPPED: u32 = 0x0027_7400;
/// `ScriptEngine_ListGetEntryType(engine, index, entry)` (typed in this unit, called by address).
#[cfg(test)]
const ENGINE_LIST_GET_ENTRY_TYPE: u32 = 0x0027_9148;
/// `ScriptEngine_ListAddChoice(engine, index, a, b, c, d, e, f)` (typed in this unit).
const ENGINE_LIST_ADD_CHOICE: u32 = 0x0027_8e50;
/// `BELibrary_GetInstance()` / `BELibrary_GetInterface(instance, id)`.
#[cfg(test)]
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `SectionMan_GetWorldSectionIndex(name, section)`.
#[cfg(test)]
const SECTION_WORLD_INDEX: u32 = 0x0022_e0c8;

/// The rider table's rider limit (`+0x78`; `+0x7c` is the other count).
#[cfg(test)]
const R_LIMIT: u32 = 0x78;
/// A script node: three rider indices (`+0`, `+4`, `+8`).
const NODE_RIDER_B: u32 = 0x4;
const NODE_RIDER_C: u32 = 0x8;
/// The instance script's field `ScriptEngine_PlayScriptInstance` sets.
const INSTANCE_FIELD: u32 = 0xc;
/// A bank list's script handle.
const BANK_LIST_HANDLE: u32 = 0x18;
/// `OnDataRemoved` kinds: a script bank, an animation bank and a sound bank.
const DATA_SCRIPT: u32 = 0;
const DATA_ANIM: u32 = 1;
const DATA_SOUND: u32 = 2;
/// The bank file name format and its argument string (literals of the game).
const BANK_FORMAT: u32 = 0x0048_1c68;
const BANK_PREFIX: u32 = 0x0048_1c78;
/// The name buffer's size (also passed to the loader).
const BANK_NAME_SIZE: u32 = 0x100;
/// The finish-line entry types (`ScriptEngine_IsFinishScriptActive`) and the list they play in.
const FINISH_TYPES: [u32; 6] = [0x12, 0x0c, 0x13, 0x0d, 0x14, 0x0e];
const FINISH_LIST: i32 = 1;
/// The intro choice table: a byte picks one of the pointers at `0x445488` (each to pairs
/// `<kind>, <arg>` ended by a negative kind); a flag word swaps in the table at `0x481e80`.
const CHOICE_SELECT: u32 = 0x0053_5c11;
const CHOICE_TABLES: u32 = 0x0044_5488;
const CHOICE_ALT_FLAG: u32 = 0x0053_4b30;
const CHOICE_ALT_TABLE: u32 = 0x0048_1e80;
/// The `BELibrary_GetInterface` id asked for with the world's section name.
const BE_SECTION_ID: u32 = 7;
/// The world's section name (`world + 0x78`) and the section id of `GetWorldSection2B`.
const W_SECTION_NAME: u32 = 0x78;
const WORLD_SECTION_2B: u32 = 0x2b;

// --- Guest data. -------------------------------------------------------------------------------

// The engine.
/// The listener's vptr (raw: the virtual call reads it).
const E_LISTENER: u32 = 0x2a8;
/// `num_frames_no_skip`'s address keys its 60 Hz clock (`tick::frame60_due`).
const E_SKIP_DELAY: u32 = 0x554;
/// `anchor_table_db` (50 slots); an index past it reaches the words after it.
const E_LOCATORS: u32 = 0x558;
const LOCATOR_SLOTS: u32 = 50;
/// A `ScriptList`.
const LIST_SIZE: u32 = 0xcc;
/// "Script mode off".
const ACTIVE_NONE: i32 = 2;
/// The list state of a script that is playing.
const LIST_PLAYING: u32 = 3;
/// A movie-list record: size and the key's offset.
const MOVIE_SIZE: u32 = 0xc;
const MOVIE_KEY: u32 = 0x4;

// The listener's vtable slot 4 (`{ i16 delta; i16; u32 fn }`).
const SLOT_VIEW_CMD_DELTA: u32 = 0x20;
const SLOT_VIEW_CMD_FN: u32 = 0x24;
/// A view object's word at `+4` (handed to the listener's call).
const VIEW_WORD: u32 = 0x4;

// The world (`gp - 0x848`).
const GP_WORLD: u32 = 0x848;
const W_MANAGER: u32 = 0x84;
#[cfg(test)]
const M_RIDERS: u32 = 0xc;
#[cfg(test)]
const R_COUNT: u32 = 0x7c;
#[cfg(test)]
const R_SLOTS: u32 = 0x40;
/// A rider's input map, and the HUD owner's state table offset.
const RIDER_INPUT: u32 = 0xdf0;
const HUD_OWNER_STATES: u32 = 0x18;
/// The name hashed to find the HUD state (a string in the literal pool).
const HUD_STATE_NAME: u32 = 0x004a_34a0;
/// The skip button's input id.
const INPUT_SKIP: u32 = 0x6f;

/// A block shorter than this has no payload; the payload follows the 8-byte header.
const BLOCK_MIN: u32 = 9;
const BLOCK_HEADER: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The script list `index` of the array at `lists` (the 32-bit product wraps, as the `mult`
/// does).
fn nth_list(lists: u32, index: u32) -> u32 {
    lists.wrapping_add(index.wrapping_mul(LIST_SIZE))
}

/// The engine's NIS list `index`.
fn list_at(c: &mut Cpu, engine: u32, index: u32) -> u32 {
    let lists = read_script_engine(c, engine, |e| e.nis_lists);
    nth_list(lists, index)
}

/// The world (`gp - 0x848`).
fn world(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(GP_WORLD))
}

/// The world's manager (`world + 0x84`).
fn manager(c: &mut Cpu) -> u32 {
    let w = world(c);
    rd32(c, w.wrapping_add(W_MANAGER))
}

/// The AI's word `index` of the run the old bodies indexed from `+0x40`: the players, then the
/// computers, then the actors (`+0x40..+0x70`). An index past the run is a state the game never
/// reaches and halts.
fn player_at(c: &mut Cpu, ai: u32, index: u32) -> R<u32> {
    let word = c.read_object::<Ai, _>(ai, |a| {
        let i = index as usize;
        if i < 2 {
            Some(a.players[i])
        } else if i < 7 {
            Some(a.computers[i - 2])
        } else if i < 12 {
            Some(a.actors[i - 7])
        } else {
            None
        }
    });
    match word {
        Some(rider) => Ok(rider),
        None => {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "ScriptEngine_Update: rider slot past the AI tables");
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

// --- The script entity. ------------------------------------------------------------------------

/// `void* InSeq_ChannelGetBlockPayload(cScriptPlayerEntity* self, int block)` (0x2742e0): the
/// payload of block `block` (`data + variation_table[block] + 8`) when the block is at least nine bytes, else null.
pub fn inseq_channel_get_block_payload(c: &mut Cpu, this: u32, block: u32) -> u32 {
    let (table, base) = read_script_player_entity(c, this, |e| (e.variation_table, e.data));
    let offset = rd32(c, (block << 2).wrapping_add(table));
    let block_at = base.wrapping_add(offset);
    let size = c.lhu(block_at) as u32;
    if size < BLOCK_MIN {
        0
    } else {
        block_at.wrapping_add(BLOCK_HEADER)
    }
}

// --- Stopping. ---------------------------------------------------------------------------------

/// `void ScriptEngine_StopLists(ScriptEngine* engine)` (0x2789e0): stop the main and the
/// auxiliary lists. `a1..a3` are the caller's, passed on untouched.
pub fn script_engine_stop_lists(c: &mut Cpu, this: u32, _a1: u32, a2: u32, a3: u32) -> R<()> {
    call_stop_main_lists(c, this, a2, a3)?;
    call_stop_aux_lists(c, this, a2, a3)?;
    Ok(())
}

/// `void ScriptEngine_StopAll(ScriptEngine* self)` (0x278a98): stop the main and the auxiliary
/// lists and every process sequence.
pub fn script_engine_stop_all(c: &mut Cpu, this: u32, _a1: u32, a2: u32, a3: u32) -> R<()> {
    call_stop_main_lists(c, this, a2, a3)?;
    call_stop_aux_lists(c, this, a2, a3)?;
    crate::bxscriptengine::call_stop_all_process_seqs(c, this)?;
    Ok(())
}

/// `void ScriptEngine_StopMainLists(ScriptEngine* self)` (0x2790f8): stop the main lists 0 and 1.
pub fn script_engine_stop_main_lists(c: &mut Cpu, this: u32, _a2: u32, _a3: u32) -> R<()> {
    for index in 0..2 {
        crate::ssxscriptengine_7::call_list_stop(c, this, index)?;
    }
    Ok(())
}

// --- The locator table. ------------------------------------------------------------------------

/// `void ScriptEngine_SetLocatorTable(self, key, value)` (0x278a10): `value` in the locator table
/// slot of the current world's logical section (`self + index * 4 + 0x558`). `key` stays in `a1`
/// (and `a3` in `a3`) for the section lookup, as the old body left them.
pub fn script_engine_set_locator_table(
    c: &mut Cpu,
    this: u32,
    key: u32,
    value: u32,
    _a3: u32,
) -> R<()> {
    let m = manager(c);
    let _name = c.read_object::<GameModule, _>(m, |g| g.section_man);
    let index = ssx3_game_world::section_lookup::call_section_man_find_logical_section(c, key)?;
    set_locator(c, this, index, value);
    Ok(())
}

/// `value` in locator slot `index`. An index past the table writes the word the old body's
/// `self + index * 4 + 0x558` reached, through a window over whatever object holds it.
fn set_locator(c: &mut Cpu, this: u32, index: u32, value: u32) {
    if index < LOCATOR_SLOTS {
        with_script_engine(c, this, |e| e.anchor_table_db[index as usize] = value);
    } else {
        let slot = this.wrapping_add(index << 2).wrapping_add(E_LOCATORS);
        c.lend_span(slot, 4, |c| wr32(c, slot, value));
    }
}

/// `void ScriptEngine_ClearLocatorTable(ScriptEngine* self, int key)` (0x278a58): zero the locator
/// table slot of the current world's logical section.
pub fn script_engine_clear_locator_table(
    c: &mut Cpu,
    this: u32,
    key: u32,
    _a2: u32,
    _a3: u32,
) -> R<()> {
    let m = manager(c);
    let _name = c.read_object::<GameModule, _>(m, |g| g.section_man);
    let index = ssx3_game_world::section_lookup::call_section_man_find_logical_section(c, key)?;
    set_locator(c, this, index, 0);
    Ok(())
}

// --- The lists. --------------------------------------------------------------------------------

/// `void ScriptEngine_ListAdd(ScriptEngine* self, int index, void* cmd, void* arg)` (0x278e20):
/// append a command to list `index`. `arg` stays in `a3` too.
pub fn script_engine_list_add(c: &mut Cpu, this: u32, index: u32, cmd: u32, arg: u32) -> R<()> {
    let list = list_at(c, this, index);
    crate::datamanager::call_scriptlist_add(c, list, cmd, arg)?;
    Ok(())
}

/// `void ScriptEngine_ListAddChoice(ScriptEngine* self, int index, a, b, c, d, f, g)`
/// (0x278e50): add a choice to list `index`; the arguments move down one register (`t3` stays in
/// `t3` as well).
pub fn script_engine_list_add_choice(c: &mut Cpu, this: u32, index: u32, args: [u32; 6]) -> R<()> {
    let [a2, a3, t0, t1, t2, t3] = args;
    let list = list_at(c, this, index);
    gcall_t(c, LIST_ADD_CHOICE, [list, a2, a3, t0], [t1, t2, t3, t3])?;
    Ok(())
}

/// `void ScriptEngine_ListAddMovie(ScriptEngine* self, int list, a, b, c, d, f)` (0x278e90): add
/// a movie to list `index`; the arguments move down one register (`t2` and `t3` stay as well).
pub fn script_engine_list_add_movie(
    c: &mut Cpu,
    this: u32,
    index: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
    t2: u32,
    t3: u32,
) -> R<()> {
    let list = list_at(c, this, index);
    gcall_t(c, LIST_ADD_MOVIE, [list, a2, a3, t0], [t1, t2, t2, t3])?;
    Ok(())
}

/// `void ScriptEngine_ListAddMovieById(ScriptEngine* self, int list, int id, ...)` (0x278ed0):
/// scan the movie list for the record whose key is `id` and add that movie (`ListAddMovie` gets
/// the record's index in `a2`, the entry's `a1` and `a3` as they were).
pub fn script_engine_list_add_movie_by_id(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    id: u32,
    a3: u32,
) -> R<()> {
    let (header, movies) = read_script_engine(c, this, |e| (e.master_table_header, e.master_table));
    // The table is loaded data: the count and the keys do not change during the scan.
    let count = rd32(c, header) as i32;
    for index in 0..count.max(0) as u32 {
        let record = movies.wrapping_add(index.wrapping_mul(MOVIE_SIZE));
        if rd32(c, record.wrapping_add(MOVIE_KEY)) == id {
            gcall(c, ENGINE_LIST_ADD_MOVIE, [this, a1, index, a3])?;
            return Ok(());
        }
    }
    Ok(())
}

/// `int ScriptEngine_ListStart(ScriptEngine* self, int index, void* a, void* b)` (0x278f68): make
/// `index` the active list, switch the script surface mode on, start the list and publish its
/// state: unless the start finished at once (3), script mode goes back to off (2) and the
/// surface mode off. The list's start result.
pub fn script_engine_list_start(c: &mut Cpu, this: u32, index: u32, a: u32, b: u32) -> R<u32> {
    with_script_engine(c, this, |e| e.playing_nis_list = index as i32);
    ssx3_game_visualfx::renderstateman::call_world_painter_set_script_surface_mode(c, 1)?;
    let list = list_at(c, this, index);
    let result = crate::datamanager::call_script_list_start(c, list, a, b, b)?;
    if result != LIST_PLAYING {
        with_script_engine(c, this, |e| e.playing_nis_list = ACTIVE_NONE);
        ssx3_game_visualfx::renderstateman::call_world_painter_set_script_surface_mode(c, 0)?;
    }
    Ok(result)
}

/// `void ScriptEngine_ListSetPaused(ScriptEngine* engine, int index, bool paused)` (0x279040):
/// pause or resume list `index` (and its nested lists); the callee's result.
pub fn script_engine_list_set_paused(
    c: &mut Cpu,
    this: u32,
    index: u32,
    paused: u32,
    a3: u32,
) -> R<u32> {
    let list = list_at(c, this, index);
    crate::datamanager::call_script_list_set_paused_nested(c, list, paused, a3)
}

/// `void ScriptEngine_ListSkip(ScriptEngine* self, int index, void* arg)` (0x279070): skip in list
/// `index` (`arg` stays in `a3` too).
pub fn script_engine_list_skip(c: &mut Cpu, this: u32, index: u32, arg: u32, a3: u32) -> R<()> {
    let list = list_at(c, this, index);
    crate::datamanager::call_script_list_skip_2(c, list, arg, a3, a3)?;
    Ok(())
}

/// `int ScriptEngine_ListGetEntryType(ScriptEngine* self, int index, int entry)` (0x279148): the
/// entry type of list `index`'s entry.
pub fn script_engine_list_get_entry_type(
    c: &mut Cpu,
    this: u32,
    index: u32,
    entry: u32,
    _a3: u32,
) -> R<u32> {
    let list = list_at(c, this, index);
    crate::datamanager::call_script_list_get_entry_type(c, list, entry)
}

/// `int ScriptEngine_ListGetState(ScriptEngine* self, int index)` (0x2791d8): pump the async
/// loaders, then the state of list `index`.
pub fn script_engine_list_get_state(
    c: &mut Cpu,
    this: u32,
    index: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    crate::ssxscriptengine_6::call_poll_async_loads(c, this)?;
    let list = list_at(c, this, index);
    crate::datamanager::call_script_list_get_state(c, list)
}

/// `bool ScriptEngine_IsActiveListSkippable(ScriptEngine* self)` (0x278da0): true while script
/// mode is off, else whether the active list's current entry can be skipped.
pub fn script_engine_is_active_list_skippable(
    c: &mut Cpu,
    this: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    match active_list(c, this) {
        None => Ok(1),
        Some(list) => crate::datamanager::call_script_list_is_current_skippable(c, list),
    }
}

/// `bool ScriptEngine_IsLoadDone(ScriptEngine* self)` (0x278d58): pump the async loaders; true
/// when no world-script file is pending and bank slot 1 is not loaded.
pub fn script_engine_is_load_done(c: &mut Cpu, this: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::ssxscriptengine_6::call_poll_async_loads(c, this)?;
    if read_script_engine(c, this, |e| e.filter_table_async_handle) != 0 {
        return Ok(0);
    }
    let loaded = crate::ssxscriptengine_3::call_is_bank_slot_loaded(c, this, 1)?;
    Ok((loaded == 0) as u32)
}

/// `void ScriptEngine_UnloadWorldScripts(ScriptEngine* self)` (0x278cd8): release the world
/// script file (when there is one), unload bank slot 1, free the buffer and forget all three.
pub fn script_engine_unload_world_scripts(
    c: &mut Cpu,
    this: u32,
    _a1: u32,
    a2: u32,
    _a3: u32,
) -> R<()> {
    let mut _a2 = a2;
    let file = read_script_engine(c, this, |e| e.filter_table_async_handle);
    if file != 0 {
        ssx3_game_fe::feasyncfile_3::call_async_file_cancel_a(c, file)?;
        let file = read_script_engine(c, this, |e| e.filter_table_async_handle);
        ssx3_game_sys::ea_stream_file::call_get_result(c, file, 0, 0)?;
        with_script_engine(c, this, |e| e.num_asyncs = e.num_asyncs.wrapping_sub(1));
        _a2 = 0;
    }
    crate::ssxscriptengine_3::call_unload_bank(c, this, 1)?;
    let buffer = read_script_engine(c, this, |e| e.filter_table_header);
    if buffer != 0 {
        ssx3_game_mem::block_alloc::call_free(c, buffer)?;
    }
    with_script_engine(c, this, |e| {
        e.category_filter_table = 0;
        e.filter_table_async_handle = 0;
        e.filter_table_header = 0;
    });
    Ok(())
}

// --- The tick and the update. ------------------------------------------------------------------

/// `int ScriptEngine_v06(this, key)` (0x278ad0): tick the process `key` and, when that returned
/// non-zero, hand it to the two view objects through the listener's slot-4 call, updating the
/// view while the call accepts. The tick's result. `a2`/`a3` stay as the caller left them.
pub fn script_engine_v06(c: &mut Cpu, this: u32, key: u32, a2: u32, a3: u32) -> R<u32> {
    let result = crate::bxscriptengine::call_tick_process(c, this, key)?;
    if result == 0 {
        return Ok(result);
    }
    // `a2` keeps the previous round's process word for the next lookup.
    let mut _a2 = a2;
    for view in ScriptEngine::CAM_MGR.map(|at| this.wrapping_add(at)) {
        // The listener's vptr and the view's header word are guest words (not typed).
        let listener = rd32(c, this.wrapping_add(E_LISTENER));
        let view_word = rd32(c, view.wrapping_add(VIEW_WORD));
        let delta = c.lh(listener.wrapping_add(SLOT_VIEW_CMD_DELTA)) as i16 as i32 as u32;
        let target = this.wrapping_add(delta);
        let process = crate::bxscriptengine::call_get_process_in_seq(c, this, key)?;
        let handler = rd32(c, listener.wrapping_add(SLOT_VIEW_CMD_FN));
        // The process's player (`mID`, an InSeq node's word): a getter's answer.
        let process_word = c.peek_at(&[process], |c| rd32(c, process));
        _a2 = process_word;
        let accepted = gcall(c, handler, [target, view_word, process_word, a3])?;
        if accepted != 0 {
            crate::ssxscriptengine_5::call_view_update(c, view)?;
        }
    }
    Ok(result)
}

/// `void ScriptEngine_Update(ScriptEngine* self)` (0x278720): one update of the script engine:
/// its four script lists, the processes, the movie, the two view objects and the script sounds;
/// then, while a list is active (`playing_nis_list` is not 2), a rider pressing skip skips the
/// list's current entry (once the skip delay is over), the engine leaves script mode when the
/// list stopped playing, and the HUD busy flag follows the list's pause. The skip delay
/// (`num_frames_no_skip`) counts down 60 Hz frames: above 60 Hz one per 60 Hz frame
/// (`tick::frame60_due`), so it lasts the same wall time.
///
/// `a1` is the caller's `a1` (the list calls see it until the active index replaces it), `a2`
/// and `a3` stay as the caller left them.
pub fn script_engine_update(c: &mut Cpu, this: u32, _a1: u32, a2: u32, a3: u32) -> R<()> {
    // The lists, the processes, the movie, the views and the sounds. The list arrays are made
    // once by the constructor: one read.
    let (nis, idle) = read_script_engine(c, this, |e| (e.nis_lists, e.idle_lists));
    for lists in [nis, idle] {
        for index in 0..2u32 {
            crate::datamanager::call_script_list_update(c, nth_list(lists, index))?;
        }
    }
    crate::bxscriptengine::call_update_processes(c, this)?;
    crate::videngine::call_update(c, this.wrapping_add(ScriptEngine::VID_ENGINE))?;
    for view in ScriptEngine::CAM_MGR {
        crate::ssxscriptengine_5::call_view_update(c, this.wrapping_add(view))?;
    }
    crate::ssxscriptengine_6::call_update_sounds(c, this.wrapping_add(ScriptEngine::OBJ_EVENT))?;

    let (active, lists) = read_script_engine(c, this, |e| (e.playing_nis_list, e.nis_lists));
    if active != ACTIVE_NONE {
        // `a1` now holds the active index; the skip button's id replaces it at the first
        // evaluation.
        let mut a1 = active as u32;
        let list = nth_list(lists, a1);
        let skippable = crate::datamanager::call_script_list_can_skip(c, list)?;
        if skippable != 0 {
            let m = manager(c);
            let riders = c.read_object::<GameModule, _>(m, |g| g.ai);
            let count = c.read_object::<Ai, _>(riders, |a| a.players_allocated);
            if count > 0 {
                // The input calls below do not touch the engine: one read of the delay.
                let no_delay = read_script_engine(c, this, |e| e.num_frames_no_skip == 0);
                let mut seen = 0i32;
                loop {
                    let rider = player_at(c, riders, seen as u32)?;
                    let input = read_player_fields(c, rider.wrapping_add(RIDER_INPUT), |f| f.input);
                    // The binding's pad (`cInput::Pad`) has buttons.
                    let pad = read_input(c, input, |i| i.pad);
                    let has_input = ssx3_game_input::pad::read(c, pad, |p| p.count != 0);
                    let mut pressed = false;
                    if has_input && no_delay {
                        a1 = INPUT_SKIP;
                        pressed = ssx3_game_fe::menu_input_async_support::call_binding_bool_adapter(
                            c, input, a1,
                        )? != 0;
                    }
                    seen += 1;
                    if pressed {
                        crate::datamanager::call_script_list_skip_current(c, list, a2, a3)?;
                        break;
                    }
                    if seen >= count {
                        break;
                    }
                }
            }
        }
        // The list's state; script mode ends when it is not playing.
        let state = crate::datamanager::call_script_list_get_state(c, list)?;
        if state != LIST_PLAYING {
            crate::ssxscriptengine_3::call_exit_script_mode(c, this)?;
        }
        // The HUD busy flag, when the HUD state is on the UI stack.
        let m = manager(c);
        let owner = c.read_object::<GameModule, _>(m, |g| g.ui_engine);
        let states = owner.wrapping_add(HUD_OWNER_STATES);
        let hash = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, HUD_STATE_NAME)?;
        a1 = hash;
        if gcall(c, UI_STATE_FIND, [states, a1, a2, a3])? != 0 {
            let paused = crate::datamanager::call_script_list_is_paused(c, list)? != 0;
            let m = manager(c);
            let target = c.read_object::<GameModule, _>(m, |g| g.load_indicator);
            let f = if paused { HUD_BUSY_SET } else { HUD_BUSY_CLEAR };
            gcall(c, f, [target, 1, a2, a3])?;
        }
    }
    // The skip delay goes down by one 60 Hz frame (read again: the exit above may set it).
    let delay = read_script_engine(c, this, |e| e.num_frames_no_skip);
    if delay > 0 {
        let key = this.wrapping_add(E_SKIP_DELAY);
        let left = if tick::frame60_due(c, key, delay as u32) {
            delay - 1
        } else {
            delay
        };
        with_script_engine(c, this, |e| e.num_frames_no_skip = left);
        tick::frame60_ran(c, key, left as u32);
    }
    Ok(())
}

// --- The list queries (second list). -------------------------------------------------------------

/// Call `f(list, index * 0xcc, a2, a3)` with `list` the engine's list `index`: the `mult` of the
/// old bodies leaves the scaled index in `a1`.
fn list_scaled(c: &mut Cpu, f: u32, this: u32, index: u32, a2: u32, a3: u32) -> R<u32> {
    let list = list_at(c, this, index);
    gcall(c, f, [list, index.wrapping_mul(LIST_SIZE), a2, a3])
}

/// `int ScriptEngine_ListGetPlayStatus(ScriptEngine* eng, int list)` (0x279220): the play status
/// of list `index`.
pub fn script_engine_list_get_play_status(
    c: &mut Cpu,
    this: u32,
    index: u32,
    a2: u32,
    a3: u32,
) -> R<u32> {
    list_scaled(c, LIST_GET_PLAY_STATUS, this, index, a2, a3)
}

/// `int ScriptEngine_ListCount(ScriptEngine* eng, int list)` (0x279248): the number of pending
/// commands in list `index`.
pub fn script_engine_list_count(c: &mut Cpu, this: u32, index: u32, a2: u32, a3: u32) -> R<u32> {
    list_scaled(c, LIST_COUNT, this, index, a2, a3)
}

/// The playing NIS list, unless script mode is off.
fn active_list(c: &mut Cpu, this: u32) -> Option<u32> {
    let (active, lists) = read_script_engine(c, this, |e| (e.playing_nis_list, e.nis_lists));
    (active != ACTIVE_NONE).then(|| nth_list(lists, active as u32))
}

/// `int ScriptEngine_GetActiveListFieldB0(ScriptEngine* self)` (0x279298): field `0xb0` of the
/// active list (0 while script mode is off). The list's callee gets the engine in `a1`.
pub fn script_engine_get_active_list_field_b0(
    c: &mut Cpu,
    this: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    match active_list(c, this) {
        None => Ok(0),
        Some(list) => crate::datamanager::call_script_list_get_field_b0(c, list),
    }
}

/// `bool ScriptEngine_IsPlayingScript(ScriptEngine* self, int a)` (0x279370): whether the active
/// list is playing a script (0 while script mode is off). `a1` is the caller's, the engine goes
/// in `a2`.
pub fn script_engine_is_playing_script(c: &mut Cpu, this: u32, a1: u32, _a3: u32) -> R<u32> {
    match active_list(c, this) {
        None => Ok(0),
        Some(list) => crate::datamanager::call_scriptlist_is_playing_script(c, list, a1),
    }
}

/// `void ScriptEngine_StopAuxLists(ScriptEngine* self)` (0x279488): stop the two auxiliary
/// lists (`idle_lists`), `a2` and `a3` the caller's.
pub fn script_engine_stop_aux_lists(c: &mut Cpu, this: u32, a2: u32, a3: u32) -> R<()> {
    let lists = read_script_engine(c, this, |e| e.idle_lists);
    for k in 0..2 {
        crate::datamanager::call_script_list_stop(c, nth_list(lists, k), 1, a2, a3)?;
    }
    Ok(())
}

// --- Spawning scripts. ---------------------------------------------------------------------------

/// Fill a node from the free list and start `script` in it; a failed start (negative) returns
/// the node. The start's result.
fn start_in_node(
    c: &mut Cpu,
    this: u32,
    _pop_a1: u32,
    _pop_a2: u32,
    _a3: u32,
    riders: [u32; 3],
    script: impl FnOnce(&mut Cpu) -> u32,
) -> R<u32> {
    let node = crate::ssxscriptengine_3::call_pop_free_node(c, this)?;
    wr32(c, node, riders[0]);
    wr32(c, node.wrapping_add(NODE_RIDER_B), riders[1]);
    wr32(c, node.wrapping_add(NODE_RIDER_C), riders[2]);
    let script = script(c);
    let started = crate::bxscriptengine::call_start_script(c, this, script, node)?;
    if (started as i32) < 0 {
        crate::ssxscriptengine_3::call_push_free_node(c, this, node)?;
    }
    Ok(started)
}

/// `int ScriptEngine_SpawnChosenScript(engine, category, a, b, c)` (0x279528): choose a script
/// for `category` (`t0` goes to the chooser too), take a free node, fill it with `a`, `b`, `c`
/// and start the chosen script; -1 when nothing was chosen, else the start's result (the node
/// goes back to the free list when the start failed).
pub fn script_engine_spawn_chosen_script(
    c: &mut Cpu,
    this: u32,
    category: u32,
    a2: u32,
    a3: u32,
    t0: u32,
) -> R<u32> {
    let chosen = gcall_t(c, CHOOSE_SCRIPT, [this, category, a2, a3], [t0, 0, 0, 0])?;
    if chosen == 0 {
        return Ok(u32::MAX);
    }
    start_in_node(c, this, category, a2, a3, [a2, a3, t0], |c| rd32(c, chosen))
}

/// `int ScriptEngine_SpawnScript(ScriptEngine* self, int key, int a, int b, int c)` (0x2795d0):
/// clamp the three rider indices `a`, `b`, `c` to `[-1, limit)` (the rider table's limit), take
/// a free node, fill it and start script `key`; the start's result.
pub fn script_engine_spawn_script(
    c: &mut Cpu,
    this: u32,
    key: u32,
    a2: u32,
    a3: u32,
    t0: u32,
) -> R<u32> {
    let m = manager(c);
    let riders = c.read_object::<GameModule, _>(m, |g| g.ai);
    let limit = c.read_object::<Ai, _>(riders, |a| a.riders_allocated);
    let clamp = |x: u32| -> u32 {
        if (x as i32) < 0 || (x as i32) >= limit {
            u32::MAX
        } else {
            x
        }
    };
    start_in_node(
        c,
        this,
        key,
        a2,
        a3,
        [clamp(a2), clamp(a3), clamp(t0)],
        |_| key,
    )
}

/// `void ScriptEngine_PlayScriptInstance(self, key, val, b, c)` (0x279720): look the process of
/// sequence `a2` up, store `a1` in its instance script's field and run it (`a3`, `t0` go to
/// the run).
pub fn script_engine_play_script_instance(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    t0: u32,
) -> R<()> {
    let process = crate::bxscriptengine::call_get_process_in_seq(c, this, a2)?;
    let instance = crate::ssxscriptengine_7::call_get_instance_script(c, this, process)?;
    wr32(c, instance.wrapping_add(INSTANCE_FIELD), a1);
    crate::bxscriptengine::call_run_process(c, this, a2, a3, t0)?;
    Ok(())
}

/// `int ScriptEngine_FindScriptIndex(eng, category, ...)` (0x2797a0): the id (first word) of the
/// chosen script record, or -1 when none is chosen.
pub fn script_engine_find_script_index(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    t0: u32,
) -> R<u32> {
    let chosen = gcall_t(c, CHOOSE_SCRIPT, [this, a1, a2, a3], [t0, 0, 0, 0])?;
    if chosen == 0 {
        Ok(u32::MAX)
    } else {
        Ok(rd32(c, chosen))
    }
}

// --- Script banks. -------------------------------------------------------------------------------

/// `int ScriptEngine_LoadScriptBank(ScriptEngine* self, int id)` (0x2797c8): format the bank's
/// file name and load it asynchronously into the first free bank slot. Returns 1. The slot
/// search gets the registers `sprintf` left (format, prefix, id).
pub fn script_engine_load_script_bank(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    // The name `sprintf` fills and the async load reads: guest memory.
    lend(c, BANK_NAME_SIZE, |c, name| -> R<u32> {
        gcall(c, SPRINTF, [name, BANK_FORMAT, BANK_PREFIX, id])?;
        let slot = crate::ssxscriptengine_3::call_find_free_bank_slot(c, this)?;
        gcall_t(
            c,
            LOAD_BANK_ASYNC,
            [this, slot, name, BANK_NAME_SIZE],
            [id, 0, 0, 0],
        )?;
        Ok(1)
    })
}

/// `void ScriptEngine_CancelScriptBank(ScriptEngine* self, int id)` (0x279840): find the bank
/// slot of `id` and cancel its load.
pub fn script_engine_cancel_script_bank(c: &mut Cpu, this: u32, id: u32, _a3: u32) -> R<()> {
    let slot = crate::ssxscriptengine_3::call_find_bank_slot_by_id(c, this, id, 2)?;
    crate::ssxscriptengine_3::call_cancel_bank_load(c, this, slot)?;
    Ok(())
}

/// `void ScriptEngine_OnDataRemoved(self, obj, a2, type, id)` (0x2799e0): release what data of
/// `kind` 0 (a script bank: unregister the script of the bank list of `obj`), 1 (the animation
/// bank `id`) or 2 (the sound bank `id`) held; anything else does nothing. `a2` and the kind
/// stay in their registers for the callees.
pub fn script_engine_on_data_removed(
    c: &mut Cpu,
    this: u32,
    obj: u32,
    _a2: u32,
    kind: u32,
    id: u32,
) -> R<()> {
    match kind {
        DATA_SCRIPT => {
            let banks = crate::ssxscriptengine_7::call_data_get_bank_list(c, obj)?;
            let handle = rd32(c, banks.wrapping_add(BANK_LIST_HANDLE));
            crate::bxscriptengine::call_unregister_script(c, this, handle)?;
        }
        DATA_ANIM => {
            crate::scanimmgr::call_remove_bank(c, this.wrapping_add(ScriptEngine::ANIM_BANKS), id)?;
        }
        DATA_SOUND => {
            crate::scsndmgr::call_remove_bank(c, this.wrapping_add(ScriptEngine::SOUND_BANKS), id)?;
        }
        _ => {}
    }
    Ok(())
}

/// `void ScriptEngine_v12(this, unused, Node *node)` (0x279ce0): give `node` back to the free
/// list (`PushFreeNode(this, node)`).
pub fn script_engine_v12(c: &mut Cpu, this: u32, a2: u32, _a3: u32) -> R<()> {
    crate::ssxscriptengine_3::call_push_free_node(c, this, a2)?;
    Ok(())
}

/// `int ScriptEngine_GetWorldSection2B(void)` (0x27a688): the world section 0x2b of the current
/// section name (`a2` and `a3` are the caller's registers).
pub fn script_engine_get_world_section2b(c: &mut Cpu, _a2: u32, _a3: u32) -> R<u32> {
    let m = manager(c);
    let _name = c.read_object::<GameModule, _>(m, |g| g.section_man);
    ssx3_game_main::game::call_section_man_get_world_section_index(c, WORLD_SECTION_2B)
}

// --- Sequence events. ------------------------------------------------------------------------------

/// `void ScriptEngine_OnSeqStart(ScriptEngine* e, ScriptList* list)` (0x27a6b0): tell the
/// listener the sequence started and, unless script mode is off, the active list.
pub fn script_engine_on_seq_start(c: &mut Cpu, this: u32, seq: u32, _a2: u32, _a3: u32) -> R<()> {
    crate::bxscriptengine::call_seq_listener_on_start(c, this, seq)?;
    if let Some(list) = active_list(c, this) {
        let _process = crate::bxscriptengine::call_get_seq_process_id(c, seq)?;
        crate::datamanager::call_script_list_on_seq_start(c, list, seq)?;
    }
    Ok(())
}

/// `void ScriptEngine_OnSeqAdvance(self, a1, float x, float y)` (0x27a720): unless script mode
/// is off, advance the active list to the sequence's process; the two floats (raw bits of `f12`
/// and `f13`) go through.
pub fn script_engine_on_seq_advance(
    c: &mut Cpu,
    this: u32,
    seq: u32,
    _a2: u32,
    _a3: u32,
    f12: u32,
    f13: u32,
) -> R<()> {
    if let Some(list) = active_list(c, this) {
        c.f[12] = f12;
        c.f[13] = f13;
        let _process = crate::bxscriptengine::call_get_seq_process_id(c, seq)?;
        c.f[12] = f12;
        c.f[13] = f13;
        crate::datamanager::call_script_list_on_seq_advance(c, list, seq)?;
    }
    Ok(())
}

/// `void ScriptEngine_OnSeqEnd(ScriptEngine* e, void* seq)` (0x27a798): tell the active list
/// (unless script mode is off) that the sequence ended.
pub fn script_engine_on_seq_end(c: &mut Cpu, this: u32, seq: u32, _a2: u32, _a3: u32) -> R<()> {
    if let Some(list) = active_list(c, this) {
        let process = crate::bxscriptengine::call_get_seq_process_id(c, seq)?;
        crate::datamanager::call_script_list_on_seq_end(c, list, process, seq)?;
    }
    Ok(())
}

/// `void ScriptEngine_OnSeqStopped(ScriptEngine* e, ScriptList* list)` (0x27a7f0): tell the
/// active list (unless script mode is off) and then the listener that the sequence stopped.
/// The listener's call gets `seq` in `a2` when the list was told (the register the list call
/// set), else the caller's `a2`.
pub fn script_engine_on_seq_stopped(c: &mut Cpu, this: u32, seq: u32, a2: u32, _a3: u32) -> R<()> {
    let mut _a2_now = a2;
    if let Some(list) = active_list(c, this) {
        let _process = crate::bxscriptengine::call_get_seq_process_id(c, seq)?;
        crate::datamanager::call_script_list_on_seq_stopped(c, list, seq)?;
        _a2_now = seq;
    }
    crate::bxscriptengine::call_seq_listener_on_stop(c, this, seq)?;
    Ok(())
}

/// `bool ScriptEngine_IsFinishScriptActive(ScriptEngine* self)` (0x27aa80): true while the
/// active list is the finish list and its first entry is one of the finish-line types.
pub fn script_engine_is_finish_script_active(c: &mut Cpu, this: u32, a3: u32) -> R<u32> {
    if read_script_engine(c, this, |e| e.playing_nis_list) != FINISH_LIST {
        return Ok(0);
    }
    let kind = call_list_get_entry_type(c, this, 1, 0, a3)?;
    Ok(FINISH_TYPES.contains(&kind) as u32)
}

// --- The intro scripts. ----------------------------------------------------------------------------

/// `ScriptEngine_ListAddChoice(engine, 0, kind, arg, 0, -1, -1, -1)` on the global engine.
fn add_intro_choice(c: &mut Cpu, kind: u32, arg: u32) -> R<()> {
    let engine = script_engine(c);
    gcall_t(
        c,
        ENGINE_LIST_ADD_CHOICE,
        [engine, 0, kind, arg],
        [0, u32::MAX, u32::MAX, u32::MAX],
    )?;
    Ok(())
}

/// `void func_0027AAF8(void* engine, int state)` (0x27aaf8): queue the intro script choices for
/// the script state `mode`. Mode 0 asks the BE library for the world's section interface and
/// walks the choice table (pairs `<kind>, <arg>` ended by a negative kind: the table the
/// selector byte picks, or the alternate one while its flag is set); modes 1 and 2 queue choice
/// 5, mode 3 queues 4 (with 3) and then 5; any other mode does nothing. `a2` and `a3` are the
/// caller's registers the BE calls see.
pub fn script_engine_queue_intro_scripts(c: &mut Cpu, mode: u32, a2: u32, a3: u32) -> R<()> {
    match mode as i32 {
        0 => {
            let _engine = script_engine(c);
            let instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
            gcall(c, BE_GET_INTERFACE, [instance, 0, a2, a3])?;
            let gp = c.g[GP][0] as u32;
            let world = rd32(c, gp.wrapping_sub(GP_WORLD));
            let select = c.lb(CHOICE_SELECT) as u32;
            let name = rd32(c, world.wrapping_add(W_SECTION_NAME));
            let mut table = rd32(c, CHOICE_TABLES.wrapping_add(select << 2));
            gcall(c, BE_GET_INTERFACE, [name, BE_SECTION_ID, a2, a3])?;
            if rd32(c, CHOICE_ALT_FLAG) != 0 {
                table = CHOICE_ALT_TABLE;
            }
            if table == 0 || (rd32(c, table) as i32) < 0 {
                return Ok(());
            }
            loop {
                let kind = rd32(c, table);
                let arg = rd32(c, table.wrapping_add(4));
                add_intro_choice(c, kind, arg)?;
                table = table.wrapping_add(8);
                if (rd32(c, table) as i32) < 0 {
                    return Ok(());
                }
            }
        }
        1 | 2 => add_intro_choice(c, 5, 0),
        3 => {
            add_intro_choice(c, 4, 3)?;
            add_intro_choice(c, 5, 0)
        }
        _ => Ok(()),
    }
}

// --- Adapters for the override table. ------------------------------------------------------------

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

fn a_inseq_channel_get_block_payload(c: &mut Cpu) {
    adapt(c, e_inseq_channel_get_block_payload)
}

fn e_inseq_channel_get_block_payload(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(inseq_channel_get_block_payload(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_update(c: &mut Cpu) {
    adapt(c, e_update)
}

fn e_update(c: &mut Cpu, a: &Args) -> Done {
    script_engine_update(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_stop_lists(c: &mut Cpu) {
    adapt(c, e_stop_lists)
}

fn e_stop_lists(c: &mut Cpu, a: &Args) -> Done {
    script_engine_stop_lists(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_set_locator_table(c: &mut Cpu) {
    adapt(c, e_set_locator_table)
}

fn e_set_locator_table(c: &mut Cpu, a: &Args) -> Done {
    script_engine_set_locator_table(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_clear_locator_table(c: &mut Cpu) {
    adapt(c, e_clear_locator_table)
}

fn e_clear_locator_table(c: &mut Cpu, a: &Args) -> Done {
    script_engine_clear_locator_table(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_stop_all(c: &mut Cpu) {
    adapt(c, e_stop_all)
}

fn e_stop_all(c: &mut Cpu, a: &Args) -> Done {
    script_engine_stop_all(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_v06(c: &mut Cpu) {
    adapt(c, e_v06)
}

fn e_v06(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_v06(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_unload_world_scripts(c: &mut Cpu) {
    adapt(c, e_unload_world_scripts)
}

fn e_unload_world_scripts(c: &mut Cpu, a: &Args) -> Done {
    script_engine_unload_world_scripts(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_is_load_done(c: &mut Cpu) {
    adapt(c, e_is_load_done)
}

fn e_is_load_done(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_load_done(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_is_active_list_skippable(c: &mut Cpu) {
    adapt(c, e_is_active_list_skippable)
}

fn e_is_active_list_skippable(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_active_list_skippable(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_add(c: &mut Cpu) {
    adapt(c, e_list_add)
}

fn e_list_add(c: &mut Cpu, a: &Args) -> Done {
    script_engine_list_add(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_list_add_choice(c: &mut Cpu) {
    adapt(c, e_list_add_choice)
}

fn e_list_add_choice(c: &mut Cpu, a: &Args) -> Done {
    let rest = [a.w(2), a.w(3), a.w(4), a.w(5), a.w(6), a.w(7)];
    script_engine_list_add_choice(c, a.w(0), a.w(1), rest)?;
    Ok(Out::VOID)
}

fn a_list_add_movie(c: &mut Cpu) {
    adapt(c, e_list_add_movie)
}

fn e_list_add_movie(c: &mut Cpu, a: &Args) -> Done {
    script_engine_list_add_movie(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
        a.w(7),
    )?;
    Ok(Out::VOID)
}

fn a_list_add_movie_by_id(c: &mut Cpu) {
    adapt(c, e_list_add_movie_by_id)
}

fn e_list_add_movie_by_id(c: &mut Cpu, a: &Args) -> Done {
    script_engine_list_add_movie_by_id(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_list_start(c: &mut Cpu) {
    adapt(c, e_list_start)
}

fn e_list_start(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_start(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_set_paused(c: &mut Cpu) {
    adapt(c, e_list_set_paused)
}

fn e_list_set_paused(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_set_paused(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_skip(c: &mut Cpu) {
    adapt(c, e_list_skip)
}

fn e_list_skip(c: &mut Cpu, a: &Args) -> Done {
    script_engine_list_skip(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_stop_main_lists(c: &mut Cpu) {
    adapt(c, e_stop_main_lists)
}

fn e_stop_main_lists(c: &mut Cpu, a: &Args) -> Done {
    script_engine_stop_main_lists(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_list_get_entry_type(c: &mut Cpu) {
    adapt(c, e_list_get_entry_type)
}

fn e_list_get_entry_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_get_entry_type(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_get_state(c: &mut Cpu) {
    adapt(c, e_list_get_state)
}

fn e_list_get_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_get_state(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_get_play_status(c: &mut Cpu) {
    adapt(c, e_list_get_play_status)
}

fn e_list_get_play_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_get_play_status(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_list_count(c: &mut Cpu) {
    adapt(c, e_list_count)
}

fn e_list_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_list_count(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_get_active_list_field_b0(c: &mut Cpu) {
    adapt(c, e_get_active_list_field_b0)
}

fn e_get_active_list_field_b0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_active_list_field_b0(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_is_playing_script(c: &mut Cpu) {
    adapt(c, e_is_playing_script)
}

fn e_is_playing_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_playing_script(
        c,
        a.w(0),
        a.w(1),
        a.w(3),
    )?))
}

fn a_stop_aux_lists(c: &mut Cpu) {
    adapt(c, e_stop_aux_lists)
}

fn e_stop_aux_lists(c: &mut Cpu, a: &Args) -> Done {
    script_engine_stop_aux_lists(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_spawn_chosen_script(c: &mut Cpu) {
    adapt(c, e_spawn_chosen_script)
}

fn e_spawn_chosen_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_spawn_chosen_script(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_spawn_script(c: &mut Cpu) {
    adapt(c, e_spawn_script)
}

fn e_spawn_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_spawn_script(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_play_script_instance(c: &mut Cpu) {
    adapt(c, e_play_script_instance)
}

fn e_play_script_instance(c: &mut Cpu, a: &Args) -> Done {
    script_engine_play_script_instance(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_find_script_index(c: &mut Cpu) {
    adapt(c, e_find_script_index)
}

fn e_find_script_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_find_script_index(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_load_script_bank(c: &mut Cpu) {
    adapt(c, e_load_script_bank)
}

fn e_load_script_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_load_script_bank(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_cancel_script_bank(c: &mut Cpu) {
    adapt(c, e_cancel_script_bank)
}

fn e_cancel_script_bank(c: &mut Cpu, a: &Args) -> Done {
    script_engine_cancel_script_bank(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_on_data_removed(c: &mut Cpu) {
    adapt(c, e_on_data_removed)
}

fn e_on_data_removed(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_data_removed(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_v12(c: &mut Cpu) {
    adapt(c, e_v12)
}

fn e_v12(c: &mut Cpu, a: &Args) -> Done {
    script_engine_v12(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_get_world_section2b(c: &mut Cpu) {
    adapt(c, e_get_world_section2b)
}

fn e_get_world_section2b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_world_section2b(
        c,
        a.w(2),
        a.w(3),
    )?))
}

fn a_on_seq_start(c: &mut Cpu) {
    adapt(c, e_on_seq_start)
}

fn e_on_seq_start(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_seq_start(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_on_seq_advance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (f12, f13) = (c.f[12], c.f[13]);
    let r = script_engine_on_seq_advance(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), f12, f13);
    done_void(c, ra, r);
}

fn a_on_seq_end(c: &mut Cpu) {
    adapt(c, e_on_seq_end)
}

fn e_on_seq_end(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_seq_end(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_on_seq_stopped(c: &mut Cpu) {
    adapt(c, e_on_seq_stopped)
}

fn e_on_seq_stopped(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_seq_stopped(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_is_finish_script_active(c: &mut Cpu) {
    adapt(c, e_is_finish_script_active)
}

fn e_is_finish_script_active(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_finish_script_active(
        c,
        a.w(0),
        a.w(3),
    )?))
}

fn a_queue_intro_scripts(c: &mut Cpu) {
    adapt(c, e_queue_intro_scripts)
}

fn e_queue_intro_scripts(c: &mut Cpu, a: &Args) -> Done {
    script_engine_queue_intro_scripts(c, a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptEngine_ListSkip called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_skip(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279070;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_skip)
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
        let r = script_engine_list_skip(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_StopAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_all(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278a98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_all)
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
        let r = script_engine_stop_all(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_UnloadWorldScripts called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_world_scripts(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278cd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unload_world_scripts)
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
        let r = script_engine_unload_world_scripts(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ListStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278f68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_start)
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
        let r = script_engine_list_start(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ListGetEntryType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_get_entry_type(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279148;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_get_entry_type)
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
        let r = script_engine_list_get_entry_type(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InSeq_ChannelGetBlockPayload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_inseq_channel_get_block_payload(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002742e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_inseq_channel_get_block_payload)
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
        let v = inseq_channel_get_block_payload(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_StopMainLists called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_main_lists(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002790f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_main_lists)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_stop_main_lists(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_IsPlayingScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_playing_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279370;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_playing_script)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, 0, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_is_playing_script(c, x0, x1, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_StopAuxLists called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_aux_lists(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_aux_lists)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_stop_aux_lists(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_SpawnChosenScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spawn_chosen_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spawn_chosen_script)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_spawn_chosen_script(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_SpawnScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spawn_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002795d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spawn_script)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_spawn_script(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_PlayScriptInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_play_script_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279720;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_play_script_instance)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_play_script_instance(c, x0, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_FindScriptIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_script_index(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002797a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_script_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_find_script_index(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetWorldSection2B called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_world_section2b(
    c: &mut Cpu,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027a688;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_world_section2b)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, 0, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_get_world_section2b(c, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0027_42e0,
        a_inseq_channel_get_block_payload,
        "InSeq_ChannelGetBlockPayload",
    ),
    (0x0027_8720, a_update, "ScriptEngine_Update"),
    (0x0027_89e0, a_stop_lists, "ScriptEngine_StopLists"),
    (
        0x0027_8a10,
        a_set_locator_table,
        "ScriptEngine_SetLocatorTable",
    ),
    (
        0x0027_8a58,
        a_clear_locator_table,
        "ScriptEngine_ClearLocatorTable",
    ),
    (0x0027_8a98, a_stop_all, "ScriptEngine_StopAll"),
    (0x0027_8ad0, a_v06, "ScriptEngine_v06"),
    (
        0x0027_8cd8,
        a_unload_world_scripts,
        "ScriptEngine_UnloadWorldScripts",
    ),
    (0x0027_8d58, a_is_load_done, "ScriptEngine_IsLoadDone"),
    (
        0x0027_8da0,
        a_is_active_list_skippable,
        "ScriptEngine_IsActiveListSkippable",
    ),
    (0x0027_8e20, a_list_add, "ScriptEngine_ListAdd"),
    (0x0027_8e50, a_list_add_choice, "ScriptEngine_ListAddChoice"),
    (0x0027_8e90, a_list_add_movie, "ScriptEngine_ListAddMovie"),
    (
        0x0027_8ed0,
        a_list_add_movie_by_id,
        "ScriptEngine_ListAddMovieById",
    ),
    (0x0027_8f68, a_list_start, "ScriptEngine_ListStart"),
    (0x0027_9040, a_list_set_paused, "ScriptEngine_ListSetPaused"),
    (0x0027_9070, a_list_skip, "ScriptEngine_ListSkip"),
    (0x0027_90f8, a_stop_main_lists, "ScriptEngine_StopMainLists"),
    (
        0x0027_9148,
        a_list_get_entry_type,
        "ScriptEngine_ListGetEntryType",
    ),
    (0x0027_91d8, a_list_get_state, "ScriptEngine_ListGetState"),
    (
        0x0027_9220,
        a_list_get_play_status,
        "ScriptEngine_ListGetPlayStatus",
    ),
    (0x0027_9248, a_list_count, "ScriptEngine_ListCount"),
    (
        0x0027_9298,
        a_get_active_list_field_b0,
        "ScriptEngine_GetActiveListFieldB0",
    ),
    (
        0x0027_9370,
        a_is_playing_script,
        "ScriptEngine_IsPlayingScript",
    ),
    (0x0027_9488, a_stop_aux_lists, "ScriptEngine_StopAuxLists"),
    (
        0x0027_9528,
        a_spawn_chosen_script,
        "ScriptEngine_SpawnChosenScript",
    ),
    (0x0027_95d0, a_spawn_script, "ScriptEngine_SpawnScript"),
    (
        0x0027_9720,
        a_play_script_instance,
        "ScriptEngine_PlayScriptInstance",
    ),
    (
        0x0027_97a0,
        a_find_script_index,
        "ScriptEngine_FindScriptIndex",
    ),
    (
        0x0027_97c8,
        a_load_script_bank,
        "ScriptEngine_LoadScriptBank",
    ),
    (
        0x0027_9840,
        a_cancel_script_bank,
        "ScriptEngine_CancelScriptBank",
    ),
    (0x0027_99e0, a_on_data_removed, "ScriptEngine_OnDataRemoved"),
    (0x0027_9ce0, a_v12, "ScriptEngine_v12"),
    (
        0x0027_a688,
        a_get_world_section2b,
        "ScriptEngine_GetWorldSection2B",
    ),
    (0x0027_a6b0, a_on_seq_start, "ScriptEngine_OnSeqStart"),
    (0x0027_a720, a_on_seq_advance, "ScriptEngine_OnSeqAdvance"),
    (0x0027_a798, a_on_seq_end, "ScriptEngine_OnSeqEnd"),
    (0x0027_a7f0, a_on_seq_stopped, "ScriptEngine_OnSeqStopped"),
    (
        0x0027_aa80,
        a_is_finish_script_active,
        "ScriptEngine_IsFinishScriptActive",
    ),
    (
        0x0027_aaf8,
        a_queue_intro_scripts,
        "ScriptEngine_QueueIntroScripts",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_game_base::input::Input;
    use ssx3_game_base::inseq_state::ScriptPlayerEntity;
    use ssx3_game_base::script_engine::GP_SCRIPT_ENGINE;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6100;
    /// This file's gate word of the fake callees (the real bodies run when it is off), their
    /// call counter, the listener call's answer and the table of scripted answers (one word per
    /// entry of `FAKED`; `HASHV` means "a pointer from a hash of the call index and target").
    const GATE: u32 = DATA + 0x5f00;
    const COUNTER: u32 = GATE + 4;
    const ANS_VCALL: u32 = GATE + 8;
    const ANS_TABLE: u32 = GATE + 0x40;
    const MAGIC: u32 = 0x5d00_0ce5;
    const HASHV: u32 = 0x5eed_5eed;

    /// The engine, the list arrays, the world and its manager, the rider table, the listener's
    /// vtable, the riders (0x1000 apart), their input maps, the movie list, the script entity.
    const ENGINE: u32 = DATA + 0x1000;
    const LISTS_A: u32 = DATA + 0x2000;
    const LISTS_B: u32 = DATA + 0x2400;
    const WORLD: u32 = DATA + 0x2800;
    const XMAN: u32 = DATA + 0x2900;
    const RIDERS: u32 = DATA + 0x2a00;
    const VT: u32 = DATA + 0x2b00;
    const MAPS: u32 = DATA + 0x2c00;
    const MAPPS: u32 = DATA + 0x2d00;
    const MOVIES_HDR: u32 = DATA + 0x3c00;
    const MOVIES: u32 = DATA + 0x3d00;
    const CH: u32 = DATA + 0x3800;
    const TBL: u32 = DATA + 0x3900;
    const BASE: u32 = DATA + 0x4000;
    const RIDER_BASE: u32 = DATA + 0x10000;

    /// The engine words the fixtures write (`ScriptEngine`'s `master_table_header`,
    /// `master_table`, `filter_table_async_handle`, `filter_table_header`, `nis_lists`,
    /// `playing_nis_list`, `idle_lists`).
    const E_MOVIES_HDR: u32 = 0x52c;
    const E_MOVIES: u32 = 0x530;
    const E_LOAD_FILE: u32 = 0x538;
    const E_LOAD_BUF: u32 = 0x53c;
    const E_LISTS_A: u32 = 0x54c;
    const E_ACTIVE: u32 = 0x550;
    const E_LISTS_B: u32 = 0x624;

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

    /// The listener's call answers from `ANS_VCALL` (the miss hook cannot answer zero).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == fakes::FAKE {
            Map::AsWith(*r, c.bus.read32(ANS_VCALL) as u64)
        } else {
            Map::Keep
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`;
    /// on odd seeds the engine is then adopted with stale guest bytes under it.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_with(typed, entry, seeds, true, fix);
    }

    /// [`run`] with the engine left in guest RAM: for the functions that read no engine field
    /// but read or write raw through hash pointers of the fakes, which can land in the engine.
    fn run_raw(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_with(typed, entry, seeds, false, fix);
    }

    fn run_with(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        adopt: bool,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0ce5 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
                if adopt && seed % 2 == 1 {
                    crate::difftest::adopt_stale::<ScriptEngine>(c, ENGINE);
                }
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    const FAKED: &[u32] = &[
        STOP_MAIN_LISTS,
        STOP_AUX_LISTS,
        STOP_ALL_PROCESS_SEQS,
        SET_PAUSED_NESTED,
        GET_ENTRY_TYPE,
        LIST_ADD,
        LIST_SKIP,
        LIST_ADD_MOVIE,
        LIST_ADD_CHOICE,
        FIND_LOGICAL_SECTION,
        POLL_ASYNC_LOADS,
        IS_BANK_SLOT_LOADED,
        IS_CURRENT_SKIPPABLE,
        LIST_GET_STATE,
        LIST_START,
        SET_SCRIPT_SURFACE_MODE,
        UNLOAD_BANK,
        ASYNC_FILE_CANCEL,
        ASYNC_FILE_GET_RESULT,
        MEM_FREE,
        ENGINE_LIST_STOP,
        ENGINE_LIST_ADD_MOVIE,
        TICK_PROCESS,
        GET_PROCESS_IN_SEQ,
        VIEW_UPDATE,
        LIST_UPDATE,
        UPDATE_PROCESSES,
        MOVIE_UPDATE,
        AUDIO_UPDATE,
        CAN_SKIP,
        EXIT_SCRIPT_MODE,
        IS_PAUSED,
        SKIP_CURRENT,
        STR_HASH,
        UI_STATE_FIND,
        HUD_BUSY_SET,
        HUD_BUSY_CLEAR,
        INPUT_EVAL_BOOL,
        LIST_GET_PLAY_STATUS,
        LIST_COUNT,
        LIST_GET_FIELD_B0,
        LIST_IS_PLAYING_SCRIPT,
        LIST_STOP,
        CHOOSE_SCRIPT,
        POP_FREE_NODE,
        PUSH_FREE_NODE,
        START_SCRIPT,
        GET_INSTANCE_SCRIPT,
        RUN_PROCESS,
        SPRINTF,
        FIND_FREE_BANK_SLOT,
        LOAD_BANK_ASYNC,
        FIND_BANK_SLOT_BY_ID,
        CANCEL_BANK_LOAD,
        GET_BANK_LIST,
        UNREGISTER_SCRIPT,
        ANIM_BANK_REMOVE,
        SOUND_BANK_REMOVE,
        SEQ_LISTENER_ON_START,
        SEQ_LISTENER_ON_STOP,
        GET_SEQ_PROCESS_ID,
        LIST_ON_SEQ_START,
        LIST_ON_SEQ_ADVANCE,
        LIST_ON_SEQ_END,
        LIST_ON_SEQ_STOPPED,
        ENGINE_LIST_GET_ENTRY_TYPE,
        ENGINE_LIST_ADD_CHOICE,
        BE_GET_INSTANCE,
        BE_GET_INTERFACE,
        SECTION_WORLD_INDEX,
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
            /// this machine, every answer unscripted.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                c.bus.write32(ANS_VCALL, 0);
                for i in 0..FAKED.len() as u32 {
                    c.bus.write32(ANS_TABLE + 4 * i, HASHV);
                }
            }
        };
    }

    gate_fakes! {
        (fk_stop_main_lists, PV_STOP_MAIN_LISTS, STOP_MAIN_LISTS, ssx3_ee::s07::OVERRIDE_002790F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop_aux_lists, PV_STOP_AUX_LISTS, STOP_AUX_LISTS, ssx3_ee::s07::OVERRIDE_00279488, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop_all_process_seqs, PV_STOP_ALL_PROCESS_SEQS, STOP_ALL_PROCESS_SEQS, ssx3_ee::s07::OVERRIDE_00282390, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_paused_nested, PV_SET_PAUSED_NESTED, SET_PAUSED_NESTED, ssx3_ee::s07::OVERRIDE_002766B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_entry_type, PV_GET_ENTRY_TYPE, GET_ENTRY_TYPE, ssx3_ee::s07::OVERRIDE_00276998, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_add, PV_LIST_ADD, LIST_ADD, ssx3_ee::s07::OVERRIDE_00275DD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_skip, PV_LIST_SKIP, LIST_SKIP, ssx3_ee::s07::OVERRIDE_002766D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_add_movie, PV_LIST_ADD_MOVIE, LIST_ADD_MOVIE, ssx3_ee::s07::OVERRIDE_00276048, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_add_choice, PV_LIST_ADD_CHOICE, LIST_ADD_CHOICE, ssx3_ee::s07::OVERRIDE_00275ED0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_logical_section, PV_FIND_LOGICAL_SECTION, FIND_LOGICAL_SECTION, ssx3_ee::s05::OVERRIDE_0022E0E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_poll_async_loads, PV_POLL_ASYNC_LOADS, POLL_ASYNC_LOADS, ssx3_ee::s07::OVERRIDE_00278918, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_bank_slot_loaded, PV_IS_BANK_SLOT_LOADED, IS_BANK_SLOT_LOADED, ssx3_ee::s07::OVERRIDE_0027BF50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_current_skippable, PV_IS_CURRENT_SKIPPABLE, IS_CURRENT_SKIPPABLE, ssx3_ee::s07::OVERRIDE_002770C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_state, PV_LIST_GET_STATE, LIST_GET_STATE, ssx3_ee::s07::OVERRIDE_00276B98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_start, PV_LIST_START, LIST_START, ssx3_ee::s07::OVERRIDE_00276388, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_script_surface_mode, PV_SET_SCRIPT_SURFACE_MODE, SET_SCRIPT_SURFACE_MODE, ssx3_ee::s09::OVERRIDE_002EF368, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unload_bank, PV_UNLOAD_BANK, UNLOAD_BANK, ssx3_ee::s07::OVERRIDE_0027B410, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_async_file_cancel, PV_ASYNC_FILE_CANCEL, ASYNC_FILE_CANCEL, ssx3_ee::s14::OVERRIDE_003DFAF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_async_file_get_result, PV_ASYNC_FILE_GET_RESULT, ASYNC_FILE_GET_RESULT, ssx3_ee::s14::OVERRIDE_003DF9D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, MEM_FREE, ssx3_ee::s06::OVERRIDE_002523A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_list_stop, PV_ENGINE_LIST_STOP, ENGINE_LIST_STOP, ssx3_ee::s07::OVERRIDE_002790A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_list_add_movie, PV_ENGINE_LIST_ADD_MOVIE, ENGINE_LIST_ADD_MOVIE, ssx3_ee::s07::OVERRIDE_00278E90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_tick_process, PV_TICK_PROCESS, TICK_PROCESS, ssx3_ee::s07::OVERRIDE_00282450, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_process_in_seq, PV_GET_PROCESS_IN_SEQ, GET_PROCESS_IN_SEQ, ssx3_ee::s07::OVERRIDE_00282BF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_update, PV_VIEW_UPDATE, VIEW_UPDATE, ssx3_ee::s07::OVERRIDE_00281100, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_update, PV_LIST_UPDATE, LIST_UPDATE, ssx3_ee::s07::OVERRIDE_00276CC8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_update_processes, PV_UPDATE_PROCESSES, UPDATE_PROCESSES, ssx3_ee::s07::OVERRIDE_002820B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_movie_update, PV_MOVIE_UPDATE, MOVIE_UPDATE, ssx3_ee::s07::OVERRIDE_00283AA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_update, PV_AUDIO_UPDATE, AUDIO_UPDATE, ssx3_ee::s07::OVERRIDE_00280640, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_can_skip, PV_CAN_SKIP, CAN_SKIP, ssx3_ee::s07::OVERRIDE_00277060, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_exit_script_mode, PV_EXIT_SCRIPT_MODE, EXIT_SCRIPT_MODE, ssx3_ee::s07::OVERRIDE_0027BF90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_paused, PV_IS_PAUSED, IS_PAUSED, ssx3_ee::s07::OVERRIDE_00277298, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_skip_current, PV_SKIP_CURRENT, SKIP_CURRENT, ssx3_ee::s07::OVERRIDE_00276F48, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_hash, PV_STR_HASH, STR_HASH, ssx3_ee::s10::OVERRIDE_00317670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_ui_state_find, PV_UI_STATE_FIND, UI_STATE_FIND, ssx3_ee::s13::OVERRIDE_0039F9D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_hud_busy_set, PV_HUD_BUSY_SET, HUD_BUSY_SET, ssx3_ee::s04::OVERRIDE_001F36C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_hud_busy_clear, PV_HUD_BUSY_CLEAR, HUD_BUSY_CLEAR, ssx3_ee::s04::OVERRIDE_001F36D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_input_eval_bool, PV_INPUT_EVAL_BOOL, INPUT_EVAL_BOOL, ssx3_ee::s10::OVERRIDE_00320C48, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_play_status, PV_LIST_GET_PLAY_STATUS, LIST_GET_PLAY_STATUS, ssx3_ee::s07::OVERRIDE_00276BD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_count, PV_LIST_COUNT, LIST_COUNT, ssx3_ee::s07::OVERRIDE_00276CA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_field_b0, PV_LIST_GET_FIELD_B0, LIST_GET_FIELD_B0, ssx3_ee::s07::OVERRIDE_002772B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_is_playing_script, PV_LIST_IS_PLAYING_SCRIPT, LIST_IS_PLAYING_SCRIPT, ssx3_ee::s07::OVERRIDE_002771C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_stop, PV_LIST_STOP, LIST_STOP, ssx3_ee::s07::OVERRIDE_00276868, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_choose_script, PV_CHOOSE_SCRIPT, CHOOSE_SCRIPT, ssx3_ee::s07::OVERRIDE_0027B0C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pop_free_node, PV_POP_FREE_NODE, POP_FREE_NODE, ssx3_ee::s07::OVERRIDE_0027BD78, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_push_free_node, PV_PUSH_FREE_NODE, PUSH_FREE_NODE, ssx3_ee::s07::OVERRIDE_0027BD90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_start_script, PV_START_SCRIPT, START_SCRIPT, ssx3_ee::s07::OVERRIDE_002821A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_instance_script, PV_GET_INSTANCE_SCRIPT, GET_INSTANCE_SCRIPT, ssx3_ee::s07::OVERRIDE_0027A668, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_run_process, PV_RUN_PROCESS, RUN_PROCESS, ssx3_ee::s07::OVERRIDE_002822A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sprintf, PV_SPRINTF, SPRINTF, ssx3_ee::s15::OVERRIDE_00417828, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_free_bank_slot, PV_FIND_FREE_BANK_SLOT, FIND_FREE_BANK_SLOT, ssx3_ee::s07::OVERRIDE_0027B528, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load_bank_async, PV_LOAD_BANK_ASYNC, LOAD_BANK_ASYNC, ssx3_ee::s07::OVERRIDE_0027B370, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_bank_slot_by_id, PV_FIND_BANK_SLOT_BY_ID, FIND_BANK_SLOT_BY_ID, ssx3_ee::s07::OVERRIDE_0027B578, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cancel_bank_load, PV_CANCEL_BANK_LOAD, CANCEL_BANK_LOAD, ssx3_ee::s07::OVERRIDE_0027B4B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_bank_list, PV_GET_BANK_LIST, GET_BANK_LIST, ssx3_ee::s07::OVERRIDE_0027C078, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unregister_script, PV_UNREGISTER_SCRIPT, UNREGISTER_SCRIPT, ssx3_ee::s07::OVERRIDE_00282178, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_anim_bank_remove, PV_ANIM_BANK_REMOVE, ANIM_BANK_REMOVE, ssx3_ee::s07::OVERRIDE_00275650, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sound_bank_remove, PV_SOUND_BANK_REMOVE, SOUND_BANK_REMOVE, ssx3_ee::s07::OVERRIDE_00283610, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_seq_listener_on_start, PV_SEQ_LISTENER_ON_START, SEQ_LISTENER_ON_START, ssx3_ee::s07::OVERRIDE_002829D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_seq_listener_on_stop, PV_SEQ_LISTENER_ON_STOP, SEQ_LISTENER_ON_STOP, ssx3_ee::s07::OVERRIDE_00282A18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_seq_process_id, PV_GET_SEQ_PROCESS_ID, GET_SEQ_PROCESS_ID, ssx3_ee::s07::OVERRIDE_00282BE0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_on_seq_start, PV_LIST_ON_SEQ_START, LIST_ON_SEQ_START, ssx3_ee::s07::OVERRIDE_002772C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_on_seq_advance, PV_LIST_ON_SEQ_ADVANCE, LIST_ON_SEQ_ADVANCE, ssx3_ee::s07::OVERRIDE_00277310, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_on_seq_end, PV_LIST_ON_SEQ_END, LIST_ON_SEQ_END, ssx3_ee::s07::OVERRIDE_002773A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_on_seq_stopped, PV_LIST_ON_SEQ_STOPPED, LIST_ON_SEQ_STOPPED, ssx3_ee::s07::OVERRIDE_00277400, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_list_get_entry_type, PV_ENGINE_LIST_GET_ENTRY_TYPE, ENGINE_LIST_GET_ENTRY_TYPE, ssx3_ee::s07::OVERRIDE_00279148, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_list_add_choice, PV_ENGINE_LIST_ADD_CHOICE, ENGINE_LIST_ADD_CHOICE, ssx3_ee::s07::OVERRIDE_00278E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_instance, PV_BE_GET_INSTANCE, BE_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_interface, PV_BE_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_section_world_index, PV_SECTION_WORLD_INDEX, SECTION_WORLD_INDEX, ssx3_ee::s05::OVERRIDE_0022E0C8, ssx3_game_base::difftest::fakes::deleted_body),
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

    fn rider_at(k: u32) -> u32 {
        RIDER_BASE + 0x1000 * k
    }

    fn map_at(k: u32) -> u32 {
        MAPS + 0x20 * k
    }

    fn mapp_at(k: u32) -> u32 {
        MAPPS + 0x10 * k
    }

    /// The world: the manager (every word random, then the rider table), the rider count
    /// (negative, zero, one to four) and four riders whose input map says "has input" or not.
    fn world_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, WORLD + W_MANAGER, XMAN);
        for w in 0..0x40 {
            let v = r.next_u32();
            put32(c, XMAN + 4 * w, v);
            let v = r.next_u32();
            put32(c, RIDERS + 4 * w, v);
        }
        put32(c, XMAN + M_RIDERS, RIDERS);
        let count = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
        put32(c, RIDERS + R_COUNT, count);
        for k in 0..4 {
            put32(c, RIDERS + R_SLOTS + 4 * k, rider_at(k));
            put32(c, rider_at(k) + RIDER_INPUT, map_at(k));
            let any = r.next_u32();
            if any & 8 != 0 {
                // A live typed input holds the pad pointer over a stale word in RAM.
                put32(c, map_at(k), !mapp_at(k));
                c.object::<Input>(map_at(k)).pad = mapp_at(k);
            } else {
                put32(c, map_at(k), mapp_at(k));
            }
            let has = pick(r, &[0, 1, 1, any]);
            put32(c, mapp_at(k), has);
        }
    }

    /// The engine: every word random, then the listener, the list arrays, the active list
    /// (0 to 3, 2 is "off"), the skip delay (zero, positive, negative) and the world. The fakes
    /// are armed with every answer unscripted.
    fn engine(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        for w in 0..0x280 {
            let v = r.next_u32();
            put32(c, ENGINE + 4 * w, v);
        }
        put32(c, ENGINE + E_LISTENER, VT);
        put32(c, ENGINE + E_LISTS_A, LISTS_A);
        put32(c, ENGINE + E_LISTS_B, LISTS_B);
        let active = pick(r, &[0, 1, 2, 2, 3]);
        put32(c, ENGINE + E_ACTIVE, active);
        let delay = pick(r, &[0, 0, 1, 2, 100, 0xffff_ffff]);
        put32(c, ENGINE + E_SKIP_DELAY, delay);
        world_fixture(c, r);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Four blocks at table offsets of 0x10 to 0xc0 (alike now and then), sizes 0, 8, 9, 0x40 and
    /// 0xffff: no payload (too small) and a payload.
    #[test]
    fn inseq_channel_get_block_payload_boundary() {
        store_v0!(t, a_inseq_channel_get_block_payload);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0ce5 ^ 0x2742e0, 0);
                c.pc = 0x0027_42e0;
                put32(c, CH + 0x14, TBL); // variation_table
                put32(c, CH + 0x4, BASE); // data
                for k in 0..4 {
                    let off = pick(&mut r, &[0x10, 0x40, 0x80, 0xc0]);
                    put32(c, TBL + 4 * k, off);
                    let size = pick(&mut r, &[0, 8, 9, 0x40, 0xffff]);
                    c.bus.write16(BASE + off, size as u16);
                }
                crate::difftest::adopt_stale::<ScriptPlayerEntity>(c, CH);
                let block = pick(&mut r, &[0, 1, 2, 3]);
                args8(c, &mut r, &[CH, block]);
            },
            map,
            &[],
        );
    }

    /// A random engine; the caller's `a1..a3` (random) must reach both calls.
    #[test]
    fn stop_lists_boundary() {
        run(a_stop_lists, 0x0027_89e0, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The section lookup answers an index of 0, 3, 17, 49 or 50 (`key`, `value` and `a3` random
    /// and handed to the lookup); the value lands in that locator slot.
    #[test]
    fn set_locator_table_boundary() {
        run(a_set_locator_table, 0x0027_8a10, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 3, 17, 49, 50]);
            ans(c, FIND_LOGICAL_SECTION, index);
            args8(c, r, &[ENGINE]);
        });
    }

    /// As the setter: the slot is zeroed.
    #[test]
    fn clear_locator_table_boundary() {
        run(a_clear_locator_table, 0x0027_8a58, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 3, 17, 49, 50]);
            ans(c, FIND_LOGICAL_SECTION, index);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A random engine; the three stops with the caller's `a1..a3`.
    #[test]
    fn stop_all_boundary() {
        run(a_stop_all, 0x0027_8a98, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The tick answers 0 (nothing more), 1 or a pointer; the listener's slot-4 call (a vtable
    /// slot whose delta is 0, 8, 0x10, -8 or 0x7ffc) accepts (1, 2) or not (0), so the view update
    /// runs or not; the process in the sequence is a hash pointer whose word is read.
    #[test]
    fn v06_boundary() {
        store_v0!(t, a_v06);
        run(t, 0x0027_8ad0, SEEDS, &|c, r, _| {
            engine(c, r);
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0x7ffc]);
            c.bus.write16(VT + SLOT_VIEW_CMD_DELTA, delta as u16);
            put32(c, VT + SLOT_VIEW_CMD_FN, fakes::FAKE);
            let tick = pick(r, &[0, 1, HASHV]);
            ans(c, TICK_PROCESS, tick);
            let accept = pick(r, &[0, 1, 2]);
            put32(c, ANS_VCALL, accept);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A pending world-script file or none (the cancel, the result fetch and the bank count
    /// decrement, or not), a buffer or none (freed or not); `a1..a3` random.
    #[test]
    fn unload_world_scripts_boundary() {
        run(a_unload_world_scripts, 0x0027_8cd8, SEEDS, &|c, r, _| {
            engine(c, r);
            let file = pick(r, &[0, 0x0080_0100]);
            put32(c, ENGINE + E_LOAD_FILE, file);
            let buffer = pick(r, &[0, 0x0080_0200]);
            put32(c, ENGINE + E_LOAD_BUF, buffer);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A pending file (false at once) or none; bank slot 1 loaded (0, 1) or a pointer.
    #[test]
    fn is_load_done_boundary() {
        store_v0!(t, a_is_load_done);
        run(t, 0x0027_8d58, SEEDS, &|c, r, _| {
            engine(c, r);
            let file = pick(r, &[0, 0, 0x0080_0100]);
            put32(c, ENGINE + E_LOAD_FILE, file);
            let loaded = pick(r, &[0, 1, HASHV]);
            ans(c, IS_BANK_SLOT_LOADED, loaded);
            args8(c, r, &[ENGINE]);
        });
    }

    /// Script mode off (true), or a list index 0, 1, 3 with the list answering 0, 1 or a pointer.
    #[test]
    fn is_active_list_skippable_boundary() {
        store_v0!(t, a_is_active_list_skippable);
        run(t, 0x0027_8da0, SEEDS, &|c, r, _| {
            engine(c, r);
            let answer = pick(r, &[0, 1, HASHV]);
            ans(c, IS_CURRENT_SKIPPABLE, answer);
            args8(c, r, &[ENGINE]);
        });
    }

    /// Lists 0 to 3; `cmd` and `arg` random (`arg` in `a3` too).
    #[test]
    fn list_add_boundary() {
        run(a_list_add, 0x0027_8e20, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// Lists 0 to 3; six random argument words (the registers move down one; `t1`..`t3` are
    /// not compared by the oracle, `a3` is the old `t0`).
    #[test]
    fn list_add_choice_boundary() {
        run(a_list_add_choice, 0x0027_8e50, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// Lists 0 to 3; six random argument words (as for the choice).
    #[test]
    fn list_add_movie_boundary() {
        run(a_list_add_movie, 0x0027_8e90, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// A movie list with a count of -1, 0, 1, 3 or 5 and records (keys: the id, another, a
    /// third) so that the id is found at some index, or not found; the match calls
    /// `ListAddMovie` with the index in `a2`.
    #[test]
    fn list_add_movie_by_id_boundary() {
        run(a_list_add_movie_by_id, 0x0027_8ed0, SEEDS, &|c, r, _| {
            engine(c, r);
            put32(c, ENGINE + E_MOVIES_HDR, MOVIES_HDR);
            put32(c, ENGINE + E_MOVIES, MOVIES);
            let count = pick(r, &[0xffff_ffff, 0, 1, 3, 5]);
            put32(c, MOVIES_HDR, count);
            let id = pick(r, &[5, 0x77, 0xffff_ffff]);
            for e in 0..6 {
                let any = r.next_u32();
                let key = pick(r, &[id, any, 0x1234]);
                put32(c, MOVIES + MOVIE_SIZE * e + MOVIE_KEY, key);
            }
            let a1 = r.next_u32();
            args8(c, r, &[ENGINE, a1, id]);
        });
    }

    /// Lists 0 to 3; the start finishing at once (3), 0, 1 or answering a pointer (script mode
    /// goes off, the surface mode too).
    #[test]
    fn list_start_boundary() {
        store_v0!(t, a_list_start);
        run(t, 0x0027_8f68, SEEDS, &|c, r, _| {
            engine(c, r);
            let state = pick(r, &[3, 3, 0, 1, HASHV]);
            ans(c, LIST_START, state);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// Lists 0 to 3; `paused` 0, 1 or random (passed in `a1` and `a2`).
    #[test]
    fn list_set_paused_boundary() {
        store_v0!(t, a_list_set_paused);
        run(t, 0x0027_9040, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            let any = r.next_u32();
            let paused = pick(r, &[0, 1, any]);
            args8(c, r, &[ENGINE, index, paused]);
        });
    }

    /// Lists 0 to 3; `arg` random (in `a1` and `a3` as well for the old call).
    #[test]
    fn list_skip_boundary() {
        run(a_list_skip, 0x0027_9070, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// A random engine; lists 0 and 1.
    #[test]
    fn stop_main_lists_boundary() {
        run(a_stop_main_lists, 0x0027_90f8, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// Lists 0 to 3; `entry` random (in `a1` and `a2`).
    #[test]
    fn list_get_entry_type_boundary() {
        store_v0!(t, a_list_get_entry_type);
        run(t, 0x0027_9148, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// Lists 0 to 3.
    #[test]
    fn list_get_state_boundary() {
        store_v0!(t, a_list_get_state);
        run(t, 0x0027_91d8, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// The active list 0, 1, 3 (the update of the lists, the processes, the movie, the views and
    /// the sounds, and the skip logic) or 2 (off: only the updates); `CanSkip` 0 or 1; the rider
    /// count -1 to 4 with riders with and without input and the skip delay zero or not, the
    /// button pressed or not (the skip); the list playing (3) or not (the exit); the HUD state
    /// found or not, the list paused or not (set and clear); the skip delay -1, 0, 1, 2, 100
    /// (counted down when positive).
    #[test]
    fn update_boundary() {
        run(a_update, 0x0027_8720, SEEDS, &|c, r, _| {
            update_fixture(c, r)
        });
    }

    /// The same with an event due in one of the two loops over the script lists, delivered there or,
    /// under the generated body, unwinding and coming back at the loop's head.
    #[test]
    fn update_events() {
        use crate::difftest::events::{driven, schedule, take_resumes};
        driven!(generated, ssx3_game_base::difftest::fakes::deleted_body);
        take_resumes();
        run(a_update, 0x0027_8720, SEEDS, &|c, r, seed| {
            update_fixture(c, r);
            let gp = c.g[GP];
            schedule(c, r, seed, 0x0027_8720);
            c.g[GP] = gp;
            if seed % 3 != 0 {
                c.next_event = c.cycles + [0, 20, 40, 60][(seed / 3 % 4) as usize];
            }
        });
    }

    fn update_fixture(c: &mut Cpu, r: &mut Rng) {
        engine(c, r);
        let can_skip = pick(r, &[0, 1, 1, 1]);
        ans(c, CAN_SKIP, can_skip);
        let pressed = pick(r, &[0, 1]);
        ans(c, INPUT_EVAL_BOOL, pressed);
        let state = pick(r, &[3, 3, 0, 1, HASHV]);
        ans(c, LIST_GET_STATE, state);
        let found = pick(r, &[0, 1, HASHV]);
        ans(c, UI_STATE_FIND, found);
        let paused = pick(r, &[0, 1]);
        ans(c, IS_PAUSED, paused);
        args8(c, r, &[ENGINE]);
    }

    // --- The second list. -------------------------------------------------------------------------

    /// The pointers of the intro choice tables (one per selector value), the pair arrays they
    /// point to and the alternate table.
    const PAIRS: u32 = DATA + 0x4400;

    /// A word of the argument kinds the clamps and tests below use.
    fn small(r: &mut Rng) -> u32 {
        pick(r, &[0xffff_ffff, 0, 1, 2, 3, 5, 0x8000_0000])
    }

    /// Lists 0 to 3 (the scaled index goes in `a1`), `a2`/`a3` random.
    #[test]
    fn list_get_play_status_boundary() {
        store_v0!(t, a_list_get_play_status);
        run(t, 0x0027_9220, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// As the play status: lists 0 to 3.
    #[test]
    fn list_count_boundary() {
        store_v0!(t, a_list_count);
        run(t, 0x0027_9248, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 2, 3]);
            args8(c, r, &[ENGINE, index]);
        });
    }

    /// The active list 0, 1, 3 (the list's field) or 2 (off: 0, no call).
    #[test]
    fn get_active_list_field_b0_boundary() {
        store_v0!(t, a_get_active_list_field_b0);
        run(t, 0x0027_9298, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The active list 0, 1, 3 (the list's answer) or 2 (off: 0, no call); `a1` random (handed
    /// on), the engine in `a2`.
    #[test]
    fn is_playing_script_boundary() {
        store_v0!(t, a_is_playing_script);
        run(t, 0x0027_9370, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A random engine; both auxiliary lists stopped with the caller's `a2`/`a3`.
    #[test]
    fn stop_aux_lists_boundary() {
        run(a_stop_aux_lists, 0x0027_9488, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// Nothing chosen (-1) or a script record (a hash pointer); the start failing (-1), answering
    /// 0, 5 or a pointer (the node goes back to the free list only when it failed).
    #[test]
    fn spawn_chosen_script_boundary() {
        store_v0!(t, a_spawn_chosen_script);
        run_raw(t, 0x0027_9528, SEEDS, &|c, r, _| {
            engine(c, r);
            let chosen = pick(r, &[0, HASHV, HASHV]);
            ans(c, CHOOSE_SCRIPT, chosen);
            let started = pick(r, &[0xffff_ffff, 0, 5, HASHV]);
            ans(c, START_SCRIPT, started);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The rider limit -1, 0, 1, 2 or 3; the three rider indices -1, 0 to 3, 5 or 0x80000000
    /// (clamped to -1 when negative or not below the limit); the start failing, 0, 5 or a
    /// pointer.
    #[test]
    fn spawn_script_boundary() {
        store_v0!(t, a_spawn_script);
        run_raw(t, 0x0027_95d0, SEEDS, &|c, r, _| {
            engine(c, r);
            let limit = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            put32(c, RIDERS + R_LIMIT, limit);
            let started = pick(r, &[0xffff_ffff, 0, 5, HASHV]);
            ans(c, START_SCRIPT, started);
            let key = r.next_u32();
            let (a2, a3, t0) = (small(r), small(r), small(r));
            args8(c, r, &[ENGINE, key, a2, a3, t0]);
        });
    }

    /// Random process and instance pointers (hash pointers); the instance's field is written.
    #[test]
    fn play_script_instance_boundary() {
        run_raw(a_play_script_instance, 0x0027_9720, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// Nothing chosen (-1) or a record (its first word).
    #[test]
    fn find_script_index_boundary() {
        store_v0!(t, a_find_script_index);
        run_raw(t, 0x0027_97a0, SEEDS, &|c, r, _| {
            engine(c, r);
            let chosen = pick(r, &[0, HASHV]);
            ans(c, CHOOSE_SCRIPT, chosen);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The name buffer on the stack (the two sides' buffers count as equal); the load's slot is
    /// a hash pointer; the result 1.
    #[test]
    fn load_script_bank_boundary() {
        store_v0!(t, a_load_script_bank);
        run(t, 0x0027_97c8, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The slot search answers a hash pointer; the cancel gets slot and id.
    #[test]
    fn cancel_script_bank_boundary() {
        run(a_cancel_script_bank, 0x0027_9840, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The kinds 0 (bank list, then the unregister of its handle), 1 (animation banks), 2 (sound
    /// banks), 3, 7 and -1 (nothing).
    #[test]
    fn on_data_removed_boundary() {
        run_raw(a_on_data_removed, 0x0027_99e0, SEEDS, &|c, r, _| {
            engine(c, r);
            let kind = pick(r, &[0, 1, 2, 3, 7, 0xffff_ffff, 0, 1, 2]);
            let (obj, a2) = (r.next_u32(), r.next_u32());
            args8(c, r, &[ENGINE, obj, a2, kind]);
        });
    }

    /// The node (`a2`) goes back to the free list.
    #[test]
    fn v12_boundary() {
        run(a_v12, 0x0027_9ce0, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A random section name; the lookup's answer.
    #[test]
    fn get_world_section2b_boundary() {
        store_v0!(t, a_get_world_section2b);
        run(t, 0x0027_a688, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[]);
        });
    }

    /// The active list 0, 1, 3 (the list is told, with the sequence's process) or 2 (off: only
    /// the listener).
    #[test]
    fn on_seq_start_boundary() {
        run(a_on_seq_start, 0x0027_a6b0, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// As the start, with random `f12`/`f13` going through to the list.
    #[test]
    fn on_seq_advance_boundary() {
        run(a_on_seq_advance, 0x0027_a720, SEEDS, &|c, r, _| {
            engine(c, r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            args8(c, r, &[ENGINE]);
        });
    }

    /// The active list 0, 1, 3 (told) or 2 (off: no call).
    #[test]
    fn on_seq_end_boundary() {
        run(a_on_seq_end, 0x0027_a798, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The active list 0, 1, 3 (list told, the listener's `a2` is the sequence) or 2 (off: only
    /// the listener, `a2` the caller's).
    #[test]
    fn on_seq_stopped_boundary() {
        run(a_on_seq_stopped, 0x0027_a7f0, SEEDS, &|c, r, _| {
            engine(c, r);
            args8(c, r, &[ENGINE]);
        });
    }

    /// The active list 0 to 3 (only 1 asks for the entry type); the entry type each of the six
    /// finish types, a near miss on either side or a pointer.
    #[test]
    fn is_finish_script_active_boundary() {
        store_v0!(t, a_is_finish_script_active);
        run(t, 0x0027_aa80, SEEDS, &|c, r, _| {
            engine(c, r);
            let active = pick(r, &[0, 1, 1, 1, 1, 2, 3]);
            put32(c, ENGINE + E_ACTIVE, active);
            let kind = pick(
                r,
                &[
                    0x12,
                    0x0c,
                    0x13,
                    0x0d,
                    0x14,
                    0x0e,
                    0,
                    0x0b,
                    0x0f,
                    0x11,
                    0x15,
                    0xffff_ffff,
                    HASHV,
                ],
            );
            ans(c, ENGINE_LIST_GET_ENTRY_TYPE, kind);
            args8(c, r, &[ENGINE]);
        });
    }

    /// A choice table: `n` pairs of a positive kind and a random argument, then a negative kind.
    fn put_pairs(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for k in 0..n {
            let kind = r.next_u32() & 0x7fff_ffff;
            put32(c, at + 8 * k, kind);
            let arg = r.next_u32();
            put32(c, at + 8 * k + 4, arg);
        }
        put32(c, at + 8 * n, 0xffff_ffff);
    }

    /// Modes -1, 4 (nothing), 1, 2 (choice 5), 3 (choices 4 and 5) and 0: the BE calls, the
    /// selector byte 0 to 3 picking a table (none, empty, one to three pairs), the alternate
    /// table while its flag is set.
    #[test]
    fn queue_intro_scripts_boundary() {
        run(a_queue_intro_scripts, 0x0027_aaf8, SEEDS, &|c, r, _| {
            engine(c, r);
            put32(c, GAME_GP - GP_SCRIPT_ENGINE, ENGINE);
            let name = r.next_u32();
            put32(c, WORLD + W_SECTION_NAME, name);
            let select = pick(r, &[0, 1, 2, 3]);
            c.bus.write8(CHOICE_SELECT, select as u8);
            for k in 0..4 {
                let at = PAIRS + 0x40 * k;
                let table = pick(r, &[0, at, at]);
                put32(c, CHOICE_TABLES + 4 * k, table);
                let n = pick(r, &[0, 1, 2, 3]);
                put_pairs(c, r, at, n);
            }
            let n = pick(r, &[0, 1, 3]);
            put_pairs(c, r, CHOICE_ALT_TABLE, n);
            let flag = pick(r, &[0, 0, 1]);
            put32(c, CHOICE_ALT_FLAG, flag);
            let mode = pick(r, &[0xffff_ffff, 0, 0, 0, 0, 1, 2, 3, 4]);
            args8(c, r, &[ENGINE, mode]);
        });
    }
}
