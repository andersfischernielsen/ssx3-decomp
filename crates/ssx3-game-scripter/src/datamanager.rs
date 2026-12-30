//! `src/scripter/datamanager.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-datamanager-1`): the data manager's instance pool (constructor, destructor,
//! free list, BIG-archive attach, detach-all) and the NIS script list's constructor, destructor,
//! queue accessors, per-frame update and sequence callbacks.
//!
//! The script engine family is typed state (`ssx3_game_base::script_engine`, issue #407):
//! `ScriptEngine_ctor` adopts the engine at its first statement, then its 16 requests and 10 bank
//! slots; `DataInstanceMan_ctor` adopts the `DataManager` (engine + 0x51c). The engine's own
//! fields, the data manager (count, record heap, free list head), the video engine (engine +
//! 0x500, adopted by `ScriptMovie_ctor`), the bank slots and the sequence players
//! (`ssx3_game_base::inseq_state`) are read and changed through their accessors; the vptrs stay
//! guest words.
//!
//! The rest stays in guest RAM, through named offsets (the C++ names, `cDataManager` /
//! `tNISList` in `devvydont-ssx3`):
//!
//! - A `cDataManager` record (`tDataInstanceInfo`, 0x18 bytes): the user words at `+0` and
//!   `+4`, the data at `+8`, its size at `+0xc`, the root flag at `+0x10` and the next record at
//!   `+0x14` (free list and BIG-member chain).
//! - `tNISList` (`ScriptList`, 0xcc bytes): the script engine at `+0`, the command queue at
//!   `+0xc` (entries of 0x1c bytes behind `ScriptCmdQueue_*`), then the state at `+0xa4`
//!   (1 loading, 2 ready, 3 playing), the paused-on-loading flag at `+0xa8`, the start
//!   transition flag at `+0xac`, the in-transition flag at `+0xb0`, the play-on-ready mode at
//!   `+0xb4`, the transition wait at `+0xb8`, the pending entry at `+0xbc`, the nested pause
//!   count at `+0xc4` and the skip countdown at `+0xc8`.
//!
//! Calls into code that is still register-level (the command queue, the script engine, the
//! other `ScriptList_*` entries, the allocator, the BIG file library) are `gcall`s / `gvcall`s by
//! address, the functions of this file that call each other included, with every argument
//! register the old bodies leave set at the call (the call logs compare `a0`..`a3`, so a
//! pass-through `a1` / `a2` is a real argument here); `t0` / `t1` are set by hand for the two
//! calls that take five and six arguments.
//!
//! The two countdowns of `ScriptList_Update` (`+0xb8`, `+0xc8`) count 60 Hz frames: they go
//! through `tick::frame60_due` / `frame60_ran` as the old body does, so at another game rate
//! they last the same wall time; at 60 they are the plain decrement.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (apart from the two small buffers the old bodies hand to register-level
//! callees: the queue entry `ScriptList_Add` pushes and the offset / size pair of
//! `DataInstanceMan_AddBigEntries`, which are lent guest memory, `scratch::lend`), and the scratch
//! values the old bodies left in registers (`v0` of the void functions, `v1`, `s*`).

#[cfg(test)]
const QUEUE_IS_FULL: u32 = 0x0028_3c58;
#[cfg(test)]
const QUEUE_PUSH: u32 = 0x0028_3c80;
#[cfg(test)]
const QUEUE_IS_EMPTY: u32 = 0x0028_3da0;
#[cfg(test)]
const QUEUE_POP: u32 = 0x0028_3dc0;
#[cfg(test)]
const QUEUE_COUNT: u32 = 0x0028_3d28;
#[cfg(test)]
const QUEUE_AT: u32 = 0x0028_3d70;
#[cfg(test)]
const PROCESS_SCRIPT_ID: u32 = 0x0028_27f8;
#[cfg(test)]
const MOVIE_SET_PAUSED: u32 = 0x0028_3b78;
#[cfg(test)]
const ENGINE_KILL_PROCESS: u32 = 0x0028_2540;
#[cfg(test)]
const ENGINE_GET_PROCESS_IN_SEQ: u32 = 0x0028_2bf0;
#[cfg(test)]
const ENGINE_GET_PROCESS_STATE: u32 = 0x0028_2798;
#[cfg(test)]
const ENGINE_RESUME_PROCESS: u32 = 0x0028_2720;
#[cfg(test)]
const ENGINE_PAUSE_PROCESS: u32 = 0x0028_26d8;
#[cfg(test)]
const ENGINE_IS_PROCESS_FINISHED: u32 = 0x0028_2838;
#[cfg(test)]
const MOVIE_START: u32 = 0x0028_39a8;
#[cfg(test)]
const MOVIE_GET_ID: u32 = 0x0028_3bb8;
#[cfg(test)]
const LIST_START_TRANSITION: u32 = 0x0027_7980;
#[cfg(test)]
const CUTSCENE_SET_PAUSED: u32 = 0x002e_a8b8;
#[cfg(test)]
const TRANSITION_SET_PAUSED: u32 = 0x002e_4638;
#[cfg(test)]
const TRANSITION_START_OUT: u32 = 0x002e_44f0;
#[cfg(test)]
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
#[cfg(test)]
const QUEUE_CTOR: u32 = 0x0028_3c30;
#[cfg(test)]
const QUEUE_CLEAR: u32 = 0x0028_3c20;
#[cfg(test)]
const LIST_PREPARE: u32 = 0x0027_6270;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::inseq_state::read_script_player;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{
    BANK_SLOT_COUNT, DataManager, adopt_data_manager, adopt_script_engine, adopt_slots,
    bank_slot_at, read_data_manager, read_script_engine, read_vid_engine, with_bank_slot,
    with_data_manager, with_script_engine, with_vid_engine,
};
use ssx3_game_base::tick;

use crate::ps2f::FpuF32;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const LIST_TRY_ADVANCE: u32 = 0x0027_7800;
#[cfg(test)]
const LIST_NEXT_ENTRY: u32 = 0x0027_7838;
#[cfg(test)]
const LIST_SET_PAUSED: u32 = 0x0027_7c08;
#[cfg(test)]
const LIST_START: u32 = 0x0027_6388;
#[cfg(test)]
const LIST_PREPARE_ENTRY: u32 = 0x0027_7450;
#[cfg(test)]
const LIST_CHECK_NEXT_READY: u32 = 0x0027_76e0;
#[cfg(test)]
const LIST_POLL_LOADING: u32 = 0x0027_7778;
#[cfg(test)]
const LIST_IS_MOVIE_ENTRY: u32 = 0x0027_7dd8;
#[cfg(test)]
const LIST_IS_PLAYING_SCRIPT: u32 = 0x0027_71c8;
#[cfg(test)]
const LIST_STOP: u32 = 0x0027_6868;
#[cfg(test)]
const SCRIPT_DATA_GET_INFO: u32 = 0x0027_c070;
#[cfg(test)]
const IN_SEQ_REMAINING_STEPS: u32 = 0x0027_4d08;
#[cfg(test)]
const INSTANCE_REMOVE_DATA: u32 = 0x0027_5a20;
#[cfg(test)]
const INSTANCE_FREE_INFO: u32 = 0x0027_5cd0;
#[cfg(test)]
const INSTANCE_ALLOC_INFO: u32 = 0x0027_5cf8;
#[cfg(test)]
const INSTANCE_ADD_BIG_ENTRIES: u32 = 0x0027_5b98;
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
#[cfg(test)]
const OPERATOR_DELETE: u32 = 0x0031_7e50;
#[cfg(test)]
const MESSAGE_CENTER_MESSAGE: u32 = 0x002e_f378;
#[cfg(test)]
const TRANSITION_STOP: u32 = 0x002e_4578;
#[cfg(test)]
const GET_TRANSITION_MAN: u32 = 0x0023_0698;
const BIG_LOCATE_ENTRY: u32 = 0x003e_2768;
#[cfg(test)]
const BIG_SIZEOF_HEADER: u32 = 0x003e_2580;

// --- Guest data. -------------------------------------------------------------------------------

// `cDataManager`: its vptr (raw; the fields are `DataManager`'s).
const DM_VTABLE: u32 = 0xc;
/// `_vt$12cDataManager` (the base vtable both the constructor and the destructor install).
const DM_VTABLE_VALUE: u32 = 0x0048_25a0;
/// The allocation tag `"tDataInstanceInfo"`.
const INFO_TAG: u32 = 0x0048_1ab8;
/// The vtable slot of `OnAttachData` (`+0x10`: `{ delta, fn }`).
const VSLOT_ON_ATTACH: u32 = 2;

// `tDataInstanceInfo` (0x18 bytes).
const INFO_USER1: u32 = 0x0;
const INFO_USER2: u32 = 0x4;
const INFO_DATA: u32 = 0x8;
const INFO_DATA_SIZE: u32 = 0xc;
const INFO_ROOT: u32 = 0x10;
const INFO_NEXT: u32 = 0x14;
const INFO_SIZE: u32 = 0x18;

/// `REALabortflag`: cleared around `BIG_sizeofheader` so a non-BIG block does not abort.
const REAL_ABORT_FLAG: u32 = 0x0045_0dd4;

// `tNISList`.
const NL_ENGINE: u32 = 0x0;
const NL_QUEUE: u32 = 0xc;
const NL_STATE: u32 = 0xa4;
const NL_PAUSED_ON_LOADING: u32 = 0xa8;
const NL_START_TRANSITION: u32 = 0xac;
const NL_IN_TRANSITION: u32 = 0xb0;
const NL_PLAY_ON_READY: u32 = 0xb4;
const NL_WAIT_FRAMES: u32 = 0xb8;
const NL_NEXT_PENDING: u32 = 0xbc;
const NL_NUM_PAUSE: u32 = 0xc4;
const NL_DO_SKIP: u32 = 0xc8;
/// The state values.
const STATE_LOADING: u32 = 1;
const STATE_READY: u32 = 2;
const STATE_PLAYING: u32 = 3;
/// The entries of the list the constructor clears (all but the queue, `+0xbc` and `+4`).
const NL_CLEARED: [u32; 11] = [
    0xa4, 0xa8, 0xc8, 0xb0, 0xac, 0xb8, 0xc0, 0xc4, 0x0, 0xb4, 0x8,
];
const NL_IS_CUT_SCENE_HANDLER: u32 = 0x4;

// A queue entry (`tNISListEntry`, 0x1c bytes).
const ENTRY_CONTROL: u32 = 0x8;
const ENTRY_HANDLE: u32 = 0xc;
/// The category from which an entry is a video (`GetEntryType` answers 0x1c for those).
const SCRIPT_CATEGORY_NUM: i32 = 28;
const NO_CATEGORY: u32 = 0x1c;

/// The play state of a script's process (`cScriptPlayerMain::mPlayState`) that is ending.
const PROC_ENDING: i32 = 4;
/// The movie player inside the script engine.
const ENGINE_MOVIE: u32 = 0x500;
/// The script data record `ScriptData_GetInfo` returns: the name flag byte at `+0` and the
/// step count halfword at `+0x12`.
const INFO_NAMED: u32 = 0x0;
const INFO_STEPS: u32 = 0x12;
/// The transition manager: `+0x44` is set while a transition plays.
const TM_PLAYING: u32 = 0x44;

/// `SSXApp` (`gp - 0x848`): its `Game` is at `+0x84`.
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
/// The script engine global (`gp - 0x84c`).
const ENGINE_GLOBAL: u32 = 0x004a_28a4;
/// The message center target `ScriptList_OnSeqStart` posts to (`0x4a0000 + 0x34a8`).
const MESSAGE_TARGET: u32 = 0x004a_34a8;

// --- List 2: more guest functions called by address. -------------------------------------------

#[cfg(test)]
const LIST_GET_MOVIE_INFO: u32 = 0x0027_7de8;
#[cfg(test)]
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
#[cfg(test)]
const MOVIE_STOP: u32 = 0x0028_3818;
#[cfg(test)]
const VID_PLAYER_DTOR: u32 = 0x0025_3418;
#[cfg(test)]
const AUDIO_RESUME_SFX: u32 = 0x0029_ce70;
#[cfg(test)]
const CUTSCENE_FORCE_ON: u32 = 0x002e_a860;
#[cfg(test)]
const CUTSCENE_FORCE_OFF: u32 = 0x002e_a820;
#[cfg(test)]
const CUTSCENE_START_IN: u32 = 0x002e_a6b8;
#[cfg(test)]
const CUTSCENE_START_OUT: u32 = 0x002e_a780;
#[cfg(test)]
const STR_HASH: u32 = 0x0031_7670;
const UI_FIND_STATE: u32 = 0x0039_f9d8;
const PLAY_SCRIPT_INSTANCE: u32 = 0x0027_9720;
#[cfg(test)]
const MAKE_TRANSITION: u32 = 0x0027_a4a0;
const TRANSITION_START: u32 = 0x002e_4370;
#[cfg(test)]
const TRANSITION_SCREEN_GRAB: u32 = 0x002e_4540;
#[cfg(test)]
const TRANSITION_TIME_LEFT: u32 = 0x002e_4678;
#[cfg(test)]
const MOVIE_UPDATE: u32 = 0x0028_3aa0;
#[cfg(test)]
const MOVIE_OPEN: u32 = 0x0028_38e8;
const SPAWN_SCRIPT: u32 = 0x0027_95d0;
const SPAWN_CHOSEN_SCRIPT: u32 = 0x0027_9528;
const FIND_SCRIPT_INDEX: u32 = 0x0027_97a0;
#[cfg(test)]
const SCRIPT_DB_CTOR: u32 = 0x0028_1e80;
#[cfg(test)]
const MOVIE_CTOR: u32 = 0x0028_3798;
#[cfg(test)]
const INSTANCE_CTOR: u32 = 0x0027_5828;
#[cfg(test)]
const VIEW_CTOR: u32 = 0x0028_1018;
#[cfg(test)]
const DUMMY_CTOR: u32 = 0x0027_bfd0;
#[cfg(test)]
const AUDIO_OBJ_CTOR: u32 = 0x0028_05b8;
#[cfg(test)]
const ANIM_BANK_CTOR: u32 = 0x0027_53b8;
#[cfg(test)]
const SOUND_BANK_CTOR: u32 = 0x0028_3450;
#[cfg(test)]
const BANK_SLOT_CLEAR: u32 = 0x0027_7f08;
#[cfg(test)]
const VIEW_SET_INDEX: u32 = 0x0028_1160;
#[cfg(test)]
const FILE_LOAD: u32 = 0x003e_1908;
#[cfg(test)]
const CREATE_SCRIPT_DB: u32 = 0x0028_1f30;
#[cfg(test)]
const DESTROY_SCRIPT_DB: u32 = 0x0028_2020;
#[cfg(test)]
const MEMORY_FREE: u32 = 0x0025_23a8;
#[cfg(test)]
const SOUND_BANK_DTOR: u32 = 0x0028_3518;
#[cfg(test)]
const ANIM_BANK_DTOR: u32 = 0x0027_5498;
#[cfg(test)]
const OBJECT_DTOR: u32 = 0x0028_3228;
#[cfg(test)]
const INSTANCE_DTOR: u32 = 0x0027_58c0;
#[cfg(test)]
const MOVIE_DTOR: u32 = 0x0028_37c8;
#[cfg(test)]
const SCRIPT_DB_DTOR: u32 = 0x0028_1ed8;
#[cfg(test)]
const UNLOAD_MASTER: u32 = 0x0027_8308;
#[cfg(test)]
const LIST_POP_ENTRIES: u32 = 0x0027_7598;

// --- List 2: guest data. -------------------------------------------------------------------------

/// `gp` of the game (`SSXApp` is `gp - 0x848`): the words at `gp + 0x3a4` / `+ 0x3a8` are the
/// master table file names, `gp + 0x3c0` the engine instance, `gp - 0x4804` / `- 0x4800` two
/// `1/60` constants, `gp - 0x69c` / `- 0x6a0` / `- 0x854` the movie-stop depth, slot and the
/// audio object.
const GAME_GP_ADDR: u32 = 0x004a_30f0;
/// The `hud` string hashed to find the HUD UI state (`0x4a0000 + 0x34a0`).
const STR_HUD: u32 = 0x004a_34a0;
/// `Game`: the UI (`+0x48`, its state stack at `+0x18`) and the cut-scene transition manager (`+0x64`).
#[cfg(test)]
const GAME_UI: u32 = 0x48;
const UI_STATE_STACK: u32 = 0x18;
#[cfg(test)]
const GAME_CUTSCENE: u32 = 0x64;
/// The HUD UI state: its vtable at `+8`, the event slot 24.
const HUD_VTABLE: u32 = 0x8;
const VSLOT_HUD_EVENT: u32 = 24;
/// `tNISList`: the view index at `+8`, the skip position at `+0xc0`.
const NL_VIEW_INDEX: u32 = 0x8;
const NL_SKIP_POS: u32 = 0xc0;
/// The script engine: the vtable at `+0x2a8` (slot 6, `ForcePlayUpdate`).
const ENGINE_VTABLE: u32 = 0x2a8;
const VSLOT_FORCE_PLAY: u32 = 6;
/// A queue entry: the script index at `+4` and the category at `+0`; the AI rider words at `+0x10`..`+0x18`.
const ENTRY_SCRIPT_INDEX: u32 = 0x4;
const ENTRY_AI_MAIN: u32 = 0x10;
const ENTRY_AI_SUPPORT0: u32 = 0x14;
const ENTRY_AI_SUPPORT1: u32 = 0x18;
/// The video record: the skip / end music events.
const VIDEO_MUSIC_SKIP: u32 = 0x14;
const VIDEO_MUSIC_END: u32 = 0x18;
/// The audio system instance: its vtable at `+0x5558` (slot 4 at `+0x20`), called with `this = +0x118`.
const AUDIO_VTABLE: u32 = 0x5558;
const AUDIO_THIS: u32 = 0x118;
/// The script data record (`ScriptData_GetInfo`): the transition type, colour and the in / hold /
/// out frame counts.
const INFO_TRANS_TYPE: u32 = 0x8;
const INFO_TRANS_COLOUR: u32 = 0x9;
const INFO_TRANS_IN: u32 = 0xa;
const INFO_TRANS_HOLD: u32 = 0xc;
const INFO_TRANS_OUT: u32 = 0xe;
/// The transition type that is a screen grab (cross fade).
const TRANS_CROSS_FADE: u32 = 7;
/// The movie stack counters (`ScriptMovie_Stop`).
const MOVIE_STACK_DEPTH: u32 = 0x004a_2a54;
const MOVIE_STACK_SLOT: u32 = 0x004a_2a50;
const AUDIO_OBJECT_PTR: u32 = 0x004a_289c;
const MOVIE_STACK_BASE: u32 = 0x0053_66e8;
const MOVIE_SLOT_TABLE: u32 = 0x0044_28f0;
const AUDIO_OBJ_VTABLE: u32 = 0x10d8;
const VSLOT_AUDIO_OBJ: u32 = 40;
/// The script engine's embedded objects (`SSXScriptEngine`; its fields are `ScriptEngine`'s).
const SE_VIEW0: u32 = 0x6d0;
const SE_VIEW_SIZE: u32 = 0x120;
const SE_DUMMY: u32 = 0x910;
const SE_AUDIO_OBJ: u32 = 0x92c;
const SE_ANIM_BANKS: u32 = 0xa28;
const SE_SOUND_BANKS: u32 = 0xa38;
const SE_DATA_MANAGER: u32 = 0x51c;
const VSLOT_ON_ATTACH_BIG: u32 = 4;
const VSLOT_ON_DETACH: u32 = 3;
const VSLOT_ON_DETACH_BIG: u32 = 5;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The play state of the script player `proc` (`GetProcessInSeq`'s answer: a pool node's
/// player, typed).
fn play_state(c: &mut Cpu, proc: u32) -> i32 {
    read_script_player(c, proc, |p| p.play_state)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// One update of a countdown that counts 60 Hz frames: at 60 it goes down by 1 when not 0;
/// above 60 only on a 60 Hz frame of its own (`tick::frame60_due`, keyed by the field's
/// address). Returns the value after (`None` when it was 0, nothing stored).
fn countdown60(c: &mut Cpu, field: u32) -> Option<u32> {
    let v = rd32(c, field);
    if v == 0 {
        return None;
    }
    let next = if tick::frame60_due(c, field, v) {
        v.wrapping_sub(1)
    } else {
        v
    };
    wr32(c, field, next);
    tick::frame60_ran(c, field, next);
    Some(next)
}

// --- The data manager. -------------------------------------------------------------------------

/// `cDataManager::cDataManager(int memFlags, int maxDataInstances)` (0x275828,
/// `DataInstanceMan_ctor`): the record heap (`count * 0x18` bytes, tag `tDataInstanceInfo`),
/// every record put on the free list through `DataInstanceMan_FreeInfo`; `this`.
pub fn data_instance_man_ctor(c: &mut Cpu, this: u32, mem_flags: u32, count: u32) -> R<u32> {
    adopt_data_manager(c, this).max_data_instances = count as i32;
    wr32(c, this + DM_VTABLE, DM_VTABLE_VALUE);
    let heap = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        count.wrapping_mul(INFO_SIZE),
        INFO_TAG,
        mem_flags,
        0,
    )?;
    with_data_manager(c, this, |m| {
        m.data_instance_heap = heap;
        m.empty_data_instance_list = 0;
    });
    if (count as i32) > 0 {
        let mut left = count;
        let mut off = 0u32;
        loop {
            left = left.wrapping_sub(1);
            // `a2` is still the memory flags here.
            call_data_instance_man_free_info(c, this, heap.wrapping_add(off))?;
            off = off.wrapping_add(INFO_SIZE);
            if left == 0 {
                break;
            }
        }
    }
    Ok(this)
}

/// `cDataManager::~cDataManager()` (0x2758c0, `DataInstanceMan_dtor(this, flags)`): the base
/// vtable back in, the record heap freed, the object deleted when bit 0 of `flags` is set.
/// `flags` is still in `a1` for both calls.
pub fn data_instance_man_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + DM_VTABLE, DM_VTABLE_VALUE);
    let heap = read_data_manager(c, this, |m| m.data_instance_heap);
    if heap != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, heap)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `cDataManager::DetachAll()` (0x275b08, `DataInstanceMan_RemoveAll`): every record with its
/// root flag set goes through `DataInstanceMan_RemoveData(this, record)`. The count and the heap
/// are read again after each record, as the old body does.
pub fn data_instance_man_remove_all(c: &mut Cpu, this: u32) -> R<()> {
    let sizes = |m: &DataManager| (m.max_data_instances, m.data_instance_heap);
    let (mut count, mut heap) = read_data_manager(c, this, sizes);
    if count <= 0 {
        return Ok(());
    }
    let mut i = 0i32;
    let mut off = 0u32;
    loop {
        let info = off.wrapping_add(heap);
        if rd32(c, info + INFO_ROOT) != 0 {
            call_data_instance_man_remove_data(c, this, info)?;
        }
        (count, heap) = read_data_manager(c, this, sizes);
        i = i.wrapping_add(1);
        off = off.wrapping_add(INFO_SIZE);
        if i >= count {
            return Ok(());
        }
    }
}

/// `cDataManager::AttachDataFromBigfile(char* big, tDataInstanceInfo* prev)` (0x275b98,
/// `DataInstanceMan_AddBigEntries(this, big, prev)`): every member of the BIG archive becomes a
/// record chained after `prev` (nested archives recurse); the last record.
///
/// `BIG_locateentryz(big, 0, index, &offset, &size)` fills the offset / size pair in a scratch
/// frame; only the first call passes the size pointer (`t0`), so every member records the first
/// member's size (the C++ notes the same). `a2` of `BIG_sizeofheader` and of `AllocInfo` is
/// still the index of the last locate call, `a3` the buffer.
pub fn data_instance_man_add_big_entries(c: &mut Cpu, this: u32, big: u32, prev: u32) -> R<u32> {
    // The offset / size pair `BIG_locateentryz` fills (and the stale `a3` of the calls after
    // it): guest memory.
    lend(c, 0x10, |c, buf| -> R<u32> {
        let mut prev = prev;
        wr32(c, buf, 0);
        wr32(c, buf + 4, 0);
        c.g[T0][0] = sx(buf | 4);
        let mut name = gcall(c, BIG_LOCATE_ENTRY, [big, 0, 0, buf])?;
        let mut index = 1u32;
        let mut _last = 0u32;
        while name != 0 {
            let off = rd32(c, buf);
            let sub = big.wrapping_add(off);
            let saved = rd32(c, REAL_ABORT_FLAG);
            wr32(c, REAL_ABORT_FLAG, 0);
            let header = ssx3_game_bx::bigfile::call_big_file_get_header_size(c, sub)?;
            wr32(c, REAL_ABORT_FLAG, saved);
            if header != 0 {
                prev = call_data_instance_man_add_big_entries(c, this, sub, prev)?;
            } else {
                let node = call_data_instance_man_alloc_info(c, this)?;
                let size = rd32(c, buf + 4);
                wr32(c, node + INFO_DATA, sub);
                wr32(c, node + INFO_DATA_SIZE, size);
                wr32(c, prev + INFO_NEXT, node);
                prev = node;
                // OnAttachData(name, sub, size, &record.user1 (t0), &record.user2 (t1)).
                c.g[T0][0] = sx(node.wrapping_add(INFO_USER1));
                c.g[T1][0] = sx(node.wrapping_add(INFO_USER2));
                gvcall(c, this, DM_VTABLE, VSLOT_ON_ATTACH, &[name, sub, size])?;
            }
            c.g[T0][0] = 0;
            name = gcall(c, BIG_LOCATE_ENTRY, [big, 0, index, buf])?;
            _last = index;
            index = index.wrapping_add(1);
        }
        Ok(prev)
    })
}

/// `cDataManager::AddToEmptyInstanceList(void* node)` (0x275cd0, `DataInstanceMan_FreeInfo(this,
/// info)`): the record cleared (data, size, root flag, both user words) and pushed on the free
/// list through its next word.
pub fn data_instance_man_free_info(c: &mut Cpu, this: u32, info: u32) {
    wr32(c, info + INFO_DATA, 0);
    wr32(c, info + INFO_DATA_SIZE, 0);
    wr32(c, info + INFO_ROOT, 0);
    wr32(c, info + INFO_USER1, 0);
    wr32(c, info + INFO_USER2, 0);
    let head = with_data_manager(c, this, |m| {
        std::mem::replace(&mut m.empty_data_instance_list, info)
    });
    wr32(c, info + INFO_NEXT, head);
}

/// `void* cDataManager::GetEmptyInstance()` (0x275cf8, `DataInstanceMan_AllocInfo`): the first
/// record of the free list, taken off with its next word cleared (an empty list is not checked).
pub fn data_instance_man_alloc_info(c: &mut Cpu, this: u32) -> u32 {
    let head = read_data_manager(c, this, |m| m.empty_data_instance_list);
    let next = rd32(c, head + INFO_NEXT);
    with_data_manager(c, this, |m| m.empty_data_instance_list = next);
    wr32(c, head + INFO_NEXT, 0);
    head
}

// --- The script list: construction, queue accessors. ------------------------------------------

/// `tNISList::tNISList()` (0x275d10, `ScriptList_ctor`): the command queue built and cleared,
/// no pending entry (-1), the cut-scene handler flag set, everything else 0; `this`.
pub fn script_list_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    crate::videngine::call_queue_ctor(c, queue)?;
    crate::videngine::call_queue_clear(c, queue)?;
    wr32(c, this + NL_NEXT_PENDING, 0xffff_ffff);
    wr32(c, this + NL_IS_CUT_SCENE_HANDLER, 1);
    for off in NL_CLEARED {
        wr32(c, this + off, 0);
    }
    Ok(this)
}

/// `tNISList::~tNISList()` (0x275d90, `ScriptList_dtor(this, flags)`): the list stopped
/// (`ScriptList_Stop(this, 1)`), the engine word cleared, the object deleted when bit 0 of
/// `flags` is set (`a1` is still 1 for the delete).
pub fn script_list_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    call_script_list_stop(c, this, 1, 0, 0)?;
    wr32(c, this + NL_ENGINE, 0);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `bool tNISList::AddByVideoCategory(int category, int controlBits)` (0x275dd8, `ScriptList_Add`):
/// 0 when the queue is full; else the entry `{ category, -1, controlBits, -1, -1, -1, -1 }` is
/// pushed. A list that is active (state not 0) and has no pending entry (`+0xbc` negative)
/// prepares the new entry as the pending one; a playing list whose head script is ending
/// (process state 4) then checks whether to wait. Always 1 then.
pub fn script_list_add(c: &mut Cpu, this: u32, category: u32, control: u32) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    if crate::videngine::call_queue_is_full(c, queue)? != 0 {
        return Ok(0);
    }
    // The entry `Queue_Push` copies (and the stale `a1` after it): guest memory.
    lend(c, 0x20, |c, buf| -> R<u32> {
        wr32(c, buf, category);
        wr32(c, buf + 0x4, 0xffff_ffff);
        wr32(c, buf + ENTRY_CONTROL, control);
        wr32(c, buf + ENTRY_HANDLE, 0xffff_ffff);
        wr32(c, buf + 0x10, 0xffff_ffff);
        wr32(c, buf + 0x14, 0xffff_ffff);
        wr32(c, buf + 0x18, 0xffff_ffff);
        crate::videngine::call_queue_push(c, queue, buf)?;
        if rd32(c, this + NL_STATE) == 0 {
            return Ok(1);
        }
        if (rd32(c, this + NL_NEXT_PENDING) as i32) >= 0 {
            return Ok(1);
        }
        let count = crate::videngine::call_queue_count(c, queue)?;
        let pending = call_script_list_prepare_entry(c, this, count.wrapping_sub(1), 0, 0)?;
        wr32(c, this + NL_NEXT_PENDING, pending);
        if rd32(c, this + NL_STATE) == STATE_PLAYING {
            let head = crate::videngine::call_queue_at(c, queue, 0)?;
            let handle = rd32(c, head + ENTRY_HANDLE);
            let engine = rd32(c, this + NL_ENGINE);
            let proc = crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)?;
            if play_state(c, proc) == PROC_ENDING {
                call_script_list_check_next_ready(c, this, 0, 0)?;
            }
        }
        Ok(1)
    })
}

/// `int tNISList::GetScriptCategory(int i)` (0x276998, `ScriptList_GetEntryType`): the category
/// of entry `i` when it is in range and a script (below 28), else 0x1c.
pub fn script_list_get_entry_type(c: &mut Cpu, this: u32, i: u32) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    let count = crate::videngine::call_queue_count(c, queue)? as i32;
    if (i as i32) < count {
        let entry = crate::videngine::call_queue_at(c, queue, i)?;
        if (rd32(c, entry) as i32) < SCRIPT_CATEGORY_NUM {
            let entry = crate::videngine::call_queue_at(c, queue, i)?;
            return Ok(rd32(c, entry));
        }
    }
    Ok(NO_CATEGORY)
}

/// `int tNISList::GetState()` (0x276b98, `ScriptList_GetState`): the state, polled once first
/// while it is loading.
pub fn script_list_get_state(c: &mut Cpu, this: u32) -> R<u32> {
    let state = rd32(c, this + NL_STATE);
    if state != STATE_LOADING {
        return Ok(state);
    }
    call_script_list_poll_loading(c, this, 0, 0)?;
    Ok(rd32(c, this + NL_STATE))
}

// --- The script list: update. ------------------------------------------------------------------

/// `void tNISList::Update()` (0x276cc8, `ScriptList_Update`): one update of a script list.
///
/// A loading list polls its loader. A ready list with a play-on-ready mode starts
/// (`ScriptList_Start(this, mode == 1, 0)`), which may make it playing. A playing list that is
/// not nested-paused: in a transition the wait (`+0xb8`) runs down, and when it ends the
/// pending resume either advances (no start transition) or resumes the head (a movie starts
/// its player, a script resumes its process), and once the transition manager is idle and the
/// wait over the two transition flags clear; a list paused on loading moves on to its pending
/// entry as soon as that entry is ready; else the skip countdown (`+0xc8`) runs down (ending a
/// running transition, then advancing), or the list advances once the head's script has
/// finished or its movie has an id (the movie then starts its transition first).
///
/// `a1` is tracked as the old body leaves it for the next call (`ScriptList_TryAdvance`'s second
/// register is whatever the last call had set).
pub fn script_list_update(c: &mut Cpu, this: u32) -> R<()> {
    let queue = this.wrapping_add(NL_QUEUE);
    let mut a1 = 0u32;
    let state = rd32(c, this + NL_STATE);
    if state == STATE_LOADING {
        call_script_list_poll_loading(c, this, 0, 0)?;
        return Ok(());
    }
    if state == STATE_READY {
        let mode = rd32(c, this + NL_PLAY_ON_READY);
        if mode != 0 {
            a1 = (mode == 1) as u32;
            call_script_list_start(c, this, a1, 0, 0)?;
            wr32(c, this + NL_PLAY_ON_READY, 0);
        }
    }
    if rd32(c, this + NL_STATE) != STATE_PLAYING {
        return Ok(());
    }
    if rd32(c, this + NL_NUM_PAUSE) != 0 {
        return Ok(());
    }
    if rd32(c, this + NL_IN_TRANSITION) != 0 {
        let item = crate::videngine::call_queue_at(c, queue, 0)?;
        a1 = 0;
        let app = rd32(c, SSX_APP);
        let game = rd32(c, app + APP_GAME);
        let manager = ssx3_game_main::gameload::call_game_module_get_transition_man(c, game, 0)?;
        if countdown60(c, this + NL_WAIT_FRAMES) == Some(0) {
            if rd32(c, this + NL_START_TRANSITION) == 0 {
                call_script_list_try_advance(c, this, a1, 0, 0)?;
                return Ok(());
            }
            let movie = call_script_list_is_movie_entry(c, item)?;
            a1 = item;
            let engine = rd32(c, this + NL_ENGINE);
            if movie != 0 {
                crate::videngine::call_start(c, engine.wrapping_add(ENGINE_MOVIE))?;
            } else {
                let handle = rd32(c, item + ENTRY_HANDLE);
                a1 = handle;
                crate::bxscriptengine::call_resume_process(c, engine, handle)?;
            }
        }
        if rd32(c, manager + TM_PLAYING) == 0 && rd32(c, this + NL_WAIT_FRAMES) == 0 {
            wr32(c, this + NL_START_TRANSITION, 0);
            wr32(c, this + NL_IN_TRANSITION, 0);
        }
    }
    if rd32(c, this + NL_PAUSED_ON_LOADING) != 0 {
        // Paused: move on once the pending entry is ready (a movie when it has a handle, a
        // script when its process is in state 2).
        let pending = rd32(c, this + NL_NEXT_PENDING);
        let entry = crate::videngine::call_queue_at(c, queue, pending)?;
        let movie = call_script_list_is_movie_entry(c, entry)?;
        let ready = if movie != 0 {
            (rd32(c, entry + ENTRY_HANDLE) as i32) >= 0
        } else {
            let pending = rd32(c, this + NL_NEXT_PENDING);
            let entry = crate::videngine::call_queue_at(c, queue, pending)?;
            let handle = rd32(c, entry + ENTRY_HANDLE);
            let engine = rd32(c, this + NL_ENGINE);
            crate::bxscriptengine::call_get_process_state(c, engine, handle)? == 2
        };
        if ready {
            call_script_list_set_paused(c, this, 0, 1, 0)?;
            call_script_list_next_entry(c, this, 1, 0)?;
        }
        return Ok(());
    }
    if countdown60(c, this + NL_DO_SKIP) == Some(0) {
        // A skip ran out: end a running transition, advance.
        if rd32(c, this + NL_IN_TRANSITION) != 0 {
            let app = rd32(c, SSX_APP);
            let game = rd32(c, app + APP_GAME);
            let manager =
                ssx3_game_main::gameload::call_game_module_get_transition_man(c, game, 0)?;
            ssx3_game_visualfx::angerfx_2::call_transition_stop(c, manager)?;
            a1 = 0;
            wr32(c, this + NL_START_TRANSITION, 0);
            wr32(c, this + NL_IN_TRANSITION, 0);
            wr32(c, this + NL_WAIT_FRAMES, 0);
        }
        call_script_list_try_advance(c, this, a1, 0, 0)?;
        return Ok(());
    }
    // The head: advance once its script finished or its movie has an id.
    let item = crate::videngine::call_queue_at(c, queue, 0)?;
    let movie = call_script_list_is_movie_entry(c, item)?;
    a1 = item;
    let engine = rd32(c, this + NL_ENGINE);
    let mut advance = false;
    if movie != 0 {
        if crate::videngine::call_get_id(c, engine.wrapping_add(ENGINE_MOVIE))? != 0 {
            advance = true;
            call_script_list_start_transition(c, this, 0, 0)?;
        }
    } else {
        let handle = rd32(c, item + ENTRY_HANDLE);
        a1 = handle;
        if crate::bxscriptengine::call_get_process_state(c, engine, handle)? == 2 {
            advance = true;
        } else {
            let handle = rd32(c, item + ENTRY_HANDLE);
            if crate::bxscriptengine::call_is_process_finished(c, engine, handle)? != 0 {
                advance = true;
            }
        }
    }
    if advance {
        call_script_list_try_advance(c, this, a1, 0, 0)?;
    }
    Ok(())
}

// --- The script list: predicates. --------------------------------------------------------------

/// `bool tNISList::IsSkipAllowed()` (0x277060, `ScriptList_CanSkip`): a playing list whose head
/// entry has the skippable bit (control bit 0) and no pending pause flag.
pub fn script_list_can_skip(c: &mut Cpu, this: u32) -> R<u32> {
    if rd32(c, this + NL_STATE) != STATE_PLAYING {
        return Ok(0);
    }
    let head = crate::videngine::call_queue_at(c, this.wrapping_add(NL_QUEUE), 0)?;
    if rd32(c, head + ENTRY_CONTROL) & 1 == 0 {
        return Ok(0);
    }
    Ok((rd32(c, this + NL_PAUSED_ON_LOADING) == 0) as u32)
}

/// `bool tNISList::IsPauseMenuAllowed()` (0x2770c0, `ScriptList_IsCurrentSkippable`): 1 unless
/// the list is playing; then control bit 2 of the head entry.
pub fn script_list_is_current_skippable(c: &mut Cpu, this: u32) -> R<u32> {
    if rd32(c, this + NL_STATE) != STATE_PLAYING {
        return Ok(1);
    }
    let head = crate::videngine::call_queue_at(c, this.wrapping_add(NL_QUEUE), 0)?;
    let control = rd32(c, head + ENTRY_CONTROL) as i32;
    Ok(((control >> 2) & 1) as u32)
}

/// `bool tNISList::IsPlayingScriptOwner(cScriptPlayerMain* obj)` (0x2771c8,
/// `ScriptList_IsPlayingScript`): 0 unless the list is playing and its head is a script (not a
/// movie); then whether `proc` is the process the engine runs for the head's handle.
pub fn scriptlist_is_playing_script(c: &mut Cpu, this: u32, proc: u32) -> R<u32> {
    if rd32(c, this + NL_STATE) != STATE_PLAYING {
        return Ok(0);
    }
    let head = crate::videngine::call_queue_at(c, this.wrapping_add(NL_QUEUE), 0)?;
    if call_script_list_is_movie_entry(c, head)? != 0 {
        return Ok(0);
    }
    let handle = rd32(c, head + ENTRY_HANDLE);
    let engine = rd32(c, ENGINE_GLOBAL);
    let running = crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)?;
    Ok((running == proc) as u32)
}

/// `bool tNISList::IsPausedPendingNextScript()` (0x277298, `ScriptList_IsPaused`): playing and
/// paused on the next script's loading.
pub fn script_list_is_paused(c: &mut Cpu, this: u32) -> u32 {
    if rd32(c, this + NL_STATE) != STATE_PLAYING {
        return 0;
    }
    (rd32(c, this + NL_PAUSED_ON_LOADING) != 0) as u32
}

// --- The script list: sequence callbacks. ------------------------------------------------------

/// `void tNISList::OnScriptPlay(int, cScriptPlayerMain* obj)` (0x2772c0, `ScriptList_OnSeqStart`):
/// when `obj` is the playing script and its script data is named (byte `+0`), the message
/// center is told (`0x4a34a8`). `a1` / `a2` are `obj` for all three calls.
pub fn script_list_on_seq_start(c: &mut Cpu, this: u32, obj: u32) -> R<()> {
    if call_scriptlist_is_playing_script(c, this, obj)? == 0 {
        return Ok(());
    }
    let info = crate::ssxscriptengine_7::call_data_get_info(c, obj)?;
    if c.lb(info.wrapping_add(INFO_NAMED)) != 0 {
        ssx3_game_visualfx::renderstateman::call_world_painter_set_irradiance_override(
            c,
            MESSAGE_TARGET,
        )?;
    }
    Ok(())
}

/// `void tNISList::OnScriptUpdate(int, cScriptPlayerMain* obj)` (0x277310,
/// `ScriptList_OnSeqAdvance`): when `obj` is the playing script, the list is the cut-scene
/// handler (`+4`) and `obj` does not loop (`mLoopScript`), its remaining steps (plus one) not
/// above the step count of its data start the transition to the next entry.
pub fn script_list_on_seq_advance(c: &mut Cpu, this: u32, obj: u32) -> R<()> {
    if call_scriptlist_is_playing_script(c, this, obj)? == 0 {
        return Ok(());
    }
    if rd32(c, this + NL_IS_CUT_SCENE_HANDLER) == 0 {
        return Ok(());
    }
    if read_script_player(c, obj, |p| p.loop_script) != 0 {
        return Ok(());
    }
    let info = crate::ssxscriptengine_7::call_data_get_info(c, obj)?;
    let remaining = ssx3_game_replay::replaycache::call_a5_instance_get_remaining_steps(c, obj)?;
    let steps = c.lh(info.wrapping_add(INFO_STEPS)) as i32;
    let next = (remaining as i32).wrapping_add(1);
    if steps >= next {
        call_script_list_start_transition(c, this, obj, 0)?;
    }
    Ok(())
}

/// `void tNISList::OnScriptStopping(int, cScriptPlayerMain* obj)` (0x2773a0,
/// `ScriptList_OnSeqEnd(this, a1, obj)`): when `obj` is the playing script, a transition wait in
/// progress (`+0xb8`) pauses the engine's process `a1`, then the next entry is checked
/// (`ScriptList_CheckNextReady`; its `a1` is `obj`, or `a1` after the pause call).
pub fn script_list_on_seq_end(c: &mut Cpu, this: u32, a1: u32, obj: u32) -> R<()> {
    if call_scriptlist_is_playing_script(c, this, obj)? == 0 {
        return Ok(());
    }
    let mut _second = obj;
    if rd32(c, this + NL_WAIT_FRAMES) != 0 {
        let engine = rd32(c, this + NL_ENGINE);
        crate::bxscriptengine::call_pause_process(c, engine, a1)?;
        _second = a1;
    }
    call_script_list_check_next_ready(c, this, obj, 0)?;
    Ok(())
}

/// `void tNISList::OnScriptStop(int, cScriptPlayerMain* obj)` (0x277400,
/// `ScriptList_OnSeqStopped`): when `obj` is the playing script and its script data is named
/// (byte `+0`), the message center is told 0 (`0x2ef378`). `a1` / `a2` are `obj` for all calls.
pub fn script_list_on_seq_stopped(c: &mut Cpu, this: u32, obj: u32) -> R<()> {
    if call_scriptlist_is_playing_script(c, this, obj)? == 0 {
        return Ok(());
    }
    let info = crate::ssxscriptengine_7::call_data_get_info(c, obj)?;
    if c.lb(info.wrapping_add(INFO_NAMED)) != 0 {
        ssx3_game_visualfx::renderstateman::call_world_painter_set_irradiance_override(c, 0)?;
    }
    Ok(())
}

// --- List 2: helpers. ----------------------------------------------------------------------------

fn rd(c: &mut Cpu, base: u32, off: u32) -> u32 {
    rd32(c, base.wrapping_add(off))
}

fn wr(c: &mut Cpu, base: u32, off: u32, v: u32) {
    wr32(c, base.wrapping_add(off), v);
}

/// `lh` (sign-extended to 32 bits).
fn rdh(c: &mut Cpu, base: u32, off: u32) -> u32 {
    c.lh(base.wrapping_add(off)) as u32
}

/// `lb` (sign-extended to 32 bits).
fn rdb(c: &mut Cpu, base: u32, off: u32) -> u32 {
    c.lb(base.wrapping_add(off)) as u32
}

/// `SSXApp->Game`.
fn game(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    rd(c, app, APP_GAME)
}

/// The HUD UI state: `cUIStateStack_findState(&Game->UI->mStateStack, GetHashValue32("hud"))`,
/// with the argument registers `a1`..`a3` the old bodies have set at that point (0 when the
/// state is not up).
fn find_hud(c: &mut Cpu, _a1: u32, a2: u32, a3: u32) -> R<u32> {
    let g = game(c);
    let ui = c.read_object::<GameModule, _>(g, |m| m.ui_engine);
    let stack = ui.wrapping_add(UI_STATE_STACK);
    let hash = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, STR_HUD)?;
    gcall(c, UI_FIND_STATE, [stack, hash, a2, a3])
}

// --- List 2: the script list. --------------------------------------------------------------------

/// `void tNISList::WaitOnPendingNextScript()` (0x2776e0, `ScriptList_CheckNextReady`): with an
/// entry pending (`+0xbc` not negative), the list is paused on loading (`ScriptList_SetPaused(this,
/// 1, 1)`) while that entry is still loading: a movie with no handle, a script whose process is
/// in state 1. `a2` / `a3` are passed on to every callee.
pub fn script_list_check_next_ready(c: &mut Cpu, this: u32, _a2: u32, a3: u32) -> R<()> {
    let pending = rd(c, this, NL_NEXT_PENDING);
    if (pending as i32) < 0 {
        return Ok(());
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let entry = crate::videngine::call_queue_at(c, queue, pending)?;
    let movie = call_script_list_is_movie_entry(c, entry)?;
    let loading = if movie != 0 {
        (rd(c, entry, ENTRY_HANDLE) as i32) < 0
    } else {
        let pending = rd(c, this, NL_NEXT_PENDING);
        let entry = crate::videngine::call_queue_at(c, queue, pending)?;
        let handle = rd(c, entry, ENTRY_HANDLE);
        let engine = rd(c, this, NL_ENGINE);
        crate::bxscriptengine::call_get_process_state(c, engine, handle)? == 1
    };
    if loading {
        call_script_list_set_paused(c, this, 1, 1, a3)?;
    }
    Ok(())
}

/// `void tNISList::CheckOnLoading()` (0x277778, `ScriptList_PollLoading`): a loading list (state 1)
/// becomes ready (2) once its head is a movie or its script's process is in state 2.
/// `a2` / `a3` are passed on to every callee.
pub fn script_list_poll_loading(c: &mut Cpu, this: u32, _a2: u32, _a3: u32) -> R<()> {
    if rd(c, this, NL_STATE) != STATE_LOADING {
        return Ok(());
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let item = crate::videngine::call_queue_at(c, queue, 0)?;
    let movie = call_script_list_is_movie_entry(c, item)?;
    if movie != 0 {
        wr(c, this, NL_STATE, STATE_READY);
        return Ok(());
    }
    let handle = rd(c, item, ENTRY_HANDLE);
    let engine = rd(c, this, NL_ENGINE);
    if crate::bxscriptengine::call_get_process_state(c, engine, handle)? == 2 {
        wr(c, this, NL_STATE, STATE_READY);
    }
    Ok(())
}

/// `bool tNISList::IsVideo(void* entry)` (0x277dd8, `ScriptList_IsMovieEntry`): the category
/// (signed) is 29 or more.
pub fn script_list_is_movie_entry(c: &mut Cpu, entry: u32) -> u32 {
    ((rd32(c, entry) as i32) >= 29) as u32
}

/// `tSSXScriptBankInfo_Clear(void* slot)` (0x277f08, `ScriptBankSlot_Clear`): the attach
/// handle, the async handle and the dynamic-memory flag zeroed, the data identifier set to -1.
pub fn script_bank_slot_clear(c: &mut Cpu, slot: u32) {
    with_bank_slot(c, slot, |s| {
        s.dynamic_mem = 0;
        s.data_identifier = -1;
        s.attach_handle = 0;
        s.async_handle = 0;
    });
}

/// `int tNISList::GetPlayState()` (0x276bd8, `ScriptList_GetPlayStatus`): 0 unless playing; 3
/// while paused (`+0xc4`); without a skip in progress (`+0xc8`) a head with control bit 3 is 2
/// (loop) while no transition runs or more than one wait frame is left, any other head is 1 while
/// its process has not finished; else 4, or 5 with no entry pending (`+0xbc` negative).
/// `a2` / `a3` are passed on to every callee.
pub fn script_list_get_play_status(c: &mut Cpu, this: u32, _a2: u32, _a3: u32) -> R<u32> {
    if rd(c, this, NL_STATE) != STATE_PLAYING {
        return Ok(0);
    }
    if rd(c, this, NL_NUM_PAUSE) != 0 {
        return Ok(3);
    }
    if rd(c, this, NL_DO_SKIP) == 0 {
        let queue = this.wrapping_add(NL_QUEUE);
        let head = crate::videngine::call_queue_at(c, queue, 0)?;
        if rd(c, head, ENTRY_CONTROL) & 8 != 0 {
            if rd(c, this, NL_IN_TRANSITION) == 0 {
                return Ok(2);
            }
            if (rd(c, this, NL_WAIT_FRAMES) as i32).wrapping_sub(1) > 0 {
                return Ok(2);
            }
        } else {
            let head = crate::videngine::call_queue_at(c, queue, 0)?;
            let handle = rd(c, head, ENTRY_HANDLE);
            let engine = rd(c, this, NL_ENGINE);
            if crate::bxscriptengine::call_is_process_finished(c, engine, handle)? == 0 {
                return Ok(1);
            }
        }
    }
    let pending = rd(c, this, NL_NEXT_PENDING) as i32;
    Ok(if pending >= 0 { 4 } else { 5 })
}

/// `int tNISList::Play(int fade, int notify)` (0x276388, `ScriptList_Start`): the list is polled
/// while loading; unless it is then ready (2) its state is returned. Else the state becomes
/// playing (3), the HUD state is told to hide (slot 24, `(0, 0)`), and the head entry starts:
///
/// - a script: `PlayScriptInstance(engine, +8, handle, 0, control bit 3)`; on the cut-scene list
///   (`+4`) the running transition is stopped and, from the script data's in / hold / out frames
///   (the in and hold only with `fade`), a transition is started (a cross fade is a screen
///   grab of the in time; others two transition objects over the in, hold and out seconds, the
///   in and hold frames becoming the wait at `+0xb8`); with a wait the process is paused,
///   `+0xb0` and `+0xac` set and `notify` dropped; then the cut scene starts over the in time
///   (0.5 s when that is not positive). `notify` calls the engine's slot 6 (`ForcePlayUpdate`).
/// - a movie: the cut-scene mode is forced on the cut-scene list, the movie starts and, with
///   `notify`, updates once.
///
/// The seconds are frames times the `1/60` constants at `gp - 0x4804` / `- 0x4800` (they follow
/// the game rate), through the PS2 float helpers; `f12` / `f13` carry the float arguments of the
/// transition calls as the old body leaves them. `a3` is passed on, then the HUD state's.
#[allow(unused_assignments)]
pub fn script_list_start(c: &mut Cpu, this: u32, fade: u32, notify: u32, a3: u32) -> R<u32> {
    let mut state = rd(c, this, NL_STATE);
    if state == STATE_LOADING {
        call_script_list_poll_loading(c, this, notify, a3)?;
        state = rd(c, this, NL_STATE);
    }
    if state != STATE_READY {
        return Ok(state);
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let item = crate::videngine::call_queue_at(c, queue, 0)?;
    wr(c, this, NL_STATE, STATE_PLAYING);
    let hud = find_hud(c, 0, notify, a3)?;
    let mut _a2 = notify;
    if hud != 0 {
        gvcall(c, hud, HUD_VTABLE, VSLOT_HUD_EVENT, &[0, 0, hud])?;
        _a2 = 0;
    }
    let _a3 = hud;
    let movie = call_script_list_is_movie_entry(c, item)?;
    if movie != 0 {
        if rd(c, this, NL_IS_CUT_SCENE_HANDLER) != 0 {
            let g = game(c);
            let cut = c.read_object::<GameModule, _>(g, |m| m.cut_scene_transition_man);
            ssx3_game_visualfx::boardtrailfx_3::call_c_cut_scene_transition_man_force_on(c, cut)?;
        }
        let engine = rd(c, this, NL_ENGINE);
        crate::videngine::call_start(c, engine.wrapping_add(ENGINE_MOVIE))?;
        if notify != 0 {
            let engine = rd(c, this, NL_ENGINE);
            crate::videngine::call_update(c, engine.wrapping_add(ENGINE_MOVIE))?;
        }
        return Ok(rd(c, this, NL_STATE));
    }
    // A script.
    let engine = rd(c, this, NL_ENGINE);
    let view = rd(c, this, NL_VIEW_INDEX);
    let handle = rd(c, item, ENTRY_HANDLE);
    let control = rd(c, item, ENTRY_CONTROL);
    c.g[T0][0] = ((control >> 3) & 1) as u64;
    gcall(c, PLAY_SCRIPT_INSTANCE, [engine, view, handle, 0])?;
    let (mut a1, mut _a2, mut a3) = (view, handle, 0u32);
    let mut notify = notify;
    if rd(c, this, NL_IS_CUT_SCENE_HANDLER) != 0 {
        let g = game(c);
        let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
        if rd(c, tm, TM_PLAYING) != 0 {
            ssx3_game_visualfx::angerfx_2::call_transition_stop(c, tm)?;
        }
        let engine = rd(c, this, NL_ENGINE);
        let handle = rd(c, item, ENTRY_HANDLE);
        a1 = handle;
        let proc = crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)?;
        let info = crate::ssxscriptengine_7::call_data_get_info(c, proc)?;
        let (mut t_in, mut t_hold) = (0u32, 0u32);
        if fade != 0 {
            t_in = rdh(c, info, INFO_TRANS_IN);
            t_hold = rdh(c, info, INFO_TRANS_HOLD);
        }
        // The cut-scene time (`f20`): no transition time yet.
        let mut cut_time = FpuF32::ZERO;
        wr(c, this, NL_WAIT_FRAMES, 0);
        let wait = t_in.wrapping_add(t_hold);
        let out = rdh(c, info, INFO_TRANS_OUT);
        if (wait.wrapping_add(out) as i32) > 0 {
            let kind = rdb(c, info, INFO_TRANS_TYPE);
            if kind != TRANS_CROSS_FADE {
                a1 = kind;
                let engine = rd(c, this, NL_ENGINE);
                _a2 = rdb(c, info, INFO_TRANS_COLOUR);
                let first =
                    crate::ssxscriptengine_7::call_get_transition_target(c, engine, kind, _a2)?;
                if first != 0 {
                    let engine = rd(c, this, NL_ENGINE);
                    a1 = rdb(c, info, INFO_TRANS_TYPE);
                    _a2 = rdb(c, info, INFO_TRANS_COLOUR);
                    let second =
                        crate::ssxscriptengine_7::call_get_transition_target(c, engine, a1, _a2)?;
                    let step = FpuF32(rd32(c, GAME_GP_ADDR.wrapping_sub(0x4804)));
                    let secs_in = FpuF32::from_i32(t_in as i32) * step;
                    let secs_hold = FpuF32::from_i32(t_hold as i32) * step;
                    let secs_out = FpuF32::from_i32(out as i32) * step;
                    c.f[12] = secs_in.0;
                    c.f[13] = secs_hold.0;
                    c.f[14] = secs_out.0;
                    cut_time = secs_in;
                    a1 = 2;
                    _a2 = first;
                    a3 = second;
                    c.g[T0][0] = 0;
                    c.g[T1][0] = 0;
                    gcall(c, TRANSITION_START, [tm, 2, first, second])?;
                    wr(c, this, NL_WAIT_FRAMES, wait);
                }
            } else {
                a1 = TRANS_CROSS_FADE;
                if t_in != 0 {
                    _a2 = rdb(c, info, INFO_TRANS_COLOUR);
                    let engine = rd32(c, ENGINE_GLOBAL);
                    let grab = crate::ssxscriptengine_7::call_get_transition_target(
                        c,
                        engine,
                        TRANS_CROSS_FADE,
                        _a2,
                    )?;
                    let step = FpuF32(rd32(c, GAME_GP_ADDR.wrapping_sub(0x4800)));
                    let secs_in = FpuF32::from_i32(t_in as i32) * step;
                    c.f[12] = secs_in.0;
                    cut_time = secs_in;
                    a1 = 2;
                    _a2 = grab;
                    a3 = 0;
                    ssx3_game_visualfx::boardwakefx_4::call_c_transition_man_start_captured(
                        c, tm, 2, grab, 0, c.f[12],
                    )?;
                }
            }
            if (rd(c, this, NL_WAIT_FRAMES) as i32) > 0 {
                notify = 0;
                a1 = handle;
                crate::bxscriptengine::call_pause_process(c, engine, handle)?;
                wr(c, this, NL_IN_TRANSITION, 1);
                wr(c, this, NL_START_TRANSITION, 1);
            }
        }
        if cut_time.le(FpuF32::ZERO) {
            cut_time = FpuF32(0x3f00_0000);
        }
        let g = game(c);
        let cut = c.read_object::<GameModule, _>(g, |m| m.cut_scene_transition_man);
        ssx3_game_visualfx::boardtrailfx_3::call_c_cut_scene_transition_man_start_in(
            c, cut, cut_time.0,
        )?;
    }
    if notify != 0 {
        let engine = rd(c, this, NL_ENGINE);
        let handle = rd(c, item, ENTRY_HANDLE);
        gvcall(
            c,
            engine,
            ENGINE_VTABLE,
            VSLOT_FORCE_PLAY,
            &[handle, engine, a3],
        )?;
    }
    Ok(rd(c, this, NL_STATE))
}

/// `int tNISList::SetupNextScript(int index, int skipFlagged)` (0x277450,
/// `ScriptList_PrepareEntry`): the index of the first entry from `start` that is ready to play,
/// or -1. Entries with control bit 1 are passed over when `skip`; an entry with a handle (`+0xc`
/// not negative) is ready; a script entry requests its script by index (`+4`) or, with a
/// negative index, by category (`+0`), with the AI words `+0x10`..`+0x18`, and keeps the handle
/// it gets (the entry is the one returned when that is not negative); a movie entry opens its
/// video when the movie player is idle (the handle then 0) and is returned. `a3` is passed on;
/// `a2` is `skip` until a request call leaves the AI words in it.
pub fn script_list_prepare_entry(c: &mut Cpu, this: u32, start: u32, skip: u32, a3: u32) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    let (mut a2, mut a3) = (skip, a3);
    let count = crate::videngine::call_queue_count(c, queue)? as i32;
    let mut i = start as i32;
    if i >= count {
        return Ok(0xffff_ffff);
    }
    loop {
        let entry = crate::videngine::call_queue_at(c, queue, i as u32)?;
        let skipped = skip != 0 && rd(c, entry, ENTRY_CONTROL) & 2 != 0;
        if !skipped {
            if (rd(c, entry, ENTRY_HANDLE) as i32) >= 0 {
                return Ok(i as u32);
            }
            let movie = call_script_list_is_movie_entry(c, entry)?;
            if movie != 0 {
                let engine = rd(c, this, NL_ENGINE);
                let vid = engine.wrapping_add(ENGINE_MOVIE);
                if read_vid_engine(c, vid, |v| v.player) != 0 {
                    return Ok(i as u32);
                }
                let info = call_script_list_get_movie_info(c, this, entry, a2, a3)?;
                let name = rd32(c, info);
                let engine = rd(c, this, NL_ENGINE);
                let opened =
                    crate::videngine::call_open(c, engine.wrapping_add(ENGINE_MOVIE), name)?;
                if opened != 0 {
                    wr(c, entry, ENTRY_HANDLE, 0);
                }
                return Ok(i as u32);
            }
            let index = rd(c, entry, ENTRY_SCRIPT_INDEX);
            let engine = rd(c, this, NL_ENGINE);
            let handle = if (index as i32) >= 0 {
                a2 = rd(c, entry, ENTRY_AI_MAIN);
                a3 = rd(c, entry, ENTRY_AI_SUPPORT0);
                c.g[T0][0] = sx(rd(c, entry, ENTRY_AI_SUPPORT1));
                gcall(c, SPAWN_SCRIPT, [engine, index, a2, a3])?
            } else {
                let category = rd32(c, entry);
                a2 = rd(c, entry, ENTRY_AI_MAIN);
                a3 = rd(c, entry, ENTRY_AI_SUPPORT0);
                c.g[T0][0] = sx(rd(c, entry, ENTRY_AI_SUPPORT1));
                gcall(c, SPAWN_CHOSEN_SCRIPT, [engine, category, a2, a3])?
            };
            wr(c, entry, ENTRY_HANDLE, handle);
            if (rd(c, entry, ENTRY_HANDLE) as i32) >= 0 {
                return Ok(i as u32);
            }
        }
        i = i.wrapping_add(1);
        if i >= count {
            return Ok(0xffff_ffff);
        }
    }
}

/// `void tNISList::RemoveFromHead(int n)` (0x277598, `ScriptList_PopEntries`): up to `n`
/// entries are taken off the head of the queue, each released first when it has a handle (not
/// negative): a script entry's request is released; a movie entry, while the movie player is
/// playing (`engine + 0x504`), tells the audio system the video record's end music event (the
/// movie on its last frame) or skip event (through the audio system's slot 4), when that is not
/// negative; then the movie player is stopped. The queue's first `a1` is `n`, later 0; `a2` is
/// the entry's last word (the old body copies the entry to the stack and leaves that word in
/// `a2`), or the audio call's function after a music event.
pub fn script_list_pop_entries(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<()> {
    if n == 0 {
        return Ok(());
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let (mut left, mut _a1, mut _a2) = (n, n, a2);
    loop {
        if crate::videngine::call_queue_is_empty(c, queue)? != 0 {
            return Ok(());
        }
        let entry = crate::videngine::call_queue_at(c, queue, 0)?;
        let mut words = [0u32; 7];
        for (i, w) in words.iter_mut().enumerate() {
            *w = rd(c, entry, 4 * i as u32);
        }
        // The entry's copy the movie calls read: guest memory.
        _a2 = lend(c, 0x20, |c, buf| -> R<u32> {
            for (i, w) in words.iter().enumerate() {
                wr(c, buf, 4 * i as u32, *w);
            }
            let mut _a2 = words[6];
            let handle = words[3];
            if (handle as i32) >= 0 {
                if call_script_list_is_movie_entry(c, buf)? == 0 {
                    let engine = rd(c, this, NL_ENGINE);
                    crate::bxscriptengine::call_kill_process(c, engine, handle)?;
                } else {
                    let mut _a1 = buf;
                    let engine = rd(c, this, NL_ENGINE);
                    let vid = engine.wrapping_add(ENGINE_MOVIE);
                    if read_vid_engine(c, vid, |v| v.is_playing) != 0 {
                        let record = call_script_list_get_movie_info(c, this, buf, _a2, a3)?;
                        let engine = rd(c, this, NL_ENGINE);
                        let last =
                            crate::videngine::call_get_id(c, engine.wrapping_add(ENGINE_MOVIE))?;
                        let event = if last == 0 {
                            VIDEO_MUSIC_SKIP
                        } else {
                            VIDEO_MUSIC_END
                        };
                        let music = rd(c, record, event);
                        if (music as i32) >= 0 {
                            let audio =
                                ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
                            let vtable = rd(c, audio, AUDIO_VTABLE);
                            let delta = rdh(c, vtable, 0x20);
                            let f = rd(c, vtable, 0x24);
                            _a1 = music;
                            _a2 = f;
                            let obj = audio.wrapping_add(AUDIO_THIS).wrapping_add(delta);
                            gcall(c, f, [obj, music, f, a3])?;
                        }
                    }
                    let engine = rd(c, this, NL_ENGINE);
                    call_script_movie_stop(c, engine.wrapping_add(ENGINE_MOVIE), _a2, a3)?;
                }
            }
            Ok(_a2)
        })?;
        _a1 = 0;
        crate::videngine::call_queue_pop(c, queue, 0)?;
        left = left.wrapping_sub(1);
        if left == 0 {
            return Ok(());
        }
    }
}

/// `cDataManager::AttachData(const char* name, void* data, int size)` (0x275920,
/// `DataInstanceMan_AddData`): a record off the free list gets the data, its size and the root
/// flag; `BIG_sizeofheader` (with `REALabortflag` cleared around it) says whether `data` is a
/// BIG archive: then `OnAttachDataBigFile` (slot 4) and `AttachDataFromBigfile`, else
/// `OnAttachData` (slot 2) with `t0` / `t1` the record's two user words; the record.
pub fn data_instance_man_add_data(
    c: &mut Cpu,
    this: u32,
    name: u32,
    data: u32,
    size: u32,
) -> R<u32> {
    let node = call_data_instance_man_alloc_info(c, this)?;
    let saved = rd32(c, REAL_ABORT_FLAG);
    wr(c, node, INFO_DATA, data);
    wr(c, node, INFO_ROOT, 1);
    wr(c, node, INFO_DATA_SIZE, size);
    wr32(c, REAL_ABORT_FLAG, 0);
    let big = ssx3_game_bx::bigfile::call_big_file_get_header_size(c, data)?;
    wr32(c, REAL_ABORT_FLAG, saved);
    c.g[T0][0] = sx(node.wrapping_add(INFO_USER1));
    c.g[T1][0] = sx(node.wrapping_add(INFO_USER2));
    if big != 0 {
        gvcall(c, this, DM_VTABLE, VSLOT_ON_ATTACH_BIG, &[name, data, size])?;
        call_data_instance_man_add_big_entries(c, this, data, node)?;
    } else {
        gvcall(c, this, DM_VTABLE, VSLOT_ON_ATTACH, &[name, data, size])?;
    }
    Ok(node)
}

/// `bool tNISList::AddByScriptCategory(int category, int control, int lookup, int aiMain, int
/// aiSupport0, int aiSupport1)` (0x275ed0, `ScriptList_AddChoice`): 0 when the queue is full or
/// the lookup (`FindScriptIndex(engine, category, aiMain, aiSupport0, t0 = aiSupport1)`) finds no
/// script; else the entry `{ category, index (-1 without a lookup), control, -1, aiMain,
/// aiSupport0, aiSupport1 }` is pushed. An active list with nothing pending prepares it as the
/// pending entry; a playing list whose head is ending (a movie on its last frame, a script in
/// state 4) then checks whether to wait. Always 1 then.
///
/// The queue calls get `a2` / `a3` as the old body leaves them: `control` / `lookup`, or
/// `aiMain` / `aiSupport0` after a lookup.
#[allow(clippy::too_many_arguments)]
pub fn script_list_add_choice(
    c: &mut Cpu,
    this: u32,
    category: u32,
    control: u32,
    lookup: u32,
    ai_main: u32,
    ai_support0: u32,
    ai_support1: u32,
) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    if crate::videngine::call_queue_is_full(c, queue)? != 0 {
        return Ok(0);
    }
    // The entry `Queue_Push` copies (and the stale `a1` after it): guest memory.
    lend(c, 0x20, |c, buf| -> R<u32> {
        wr(c, buf, 0x8, control);
        wr(c, buf, ENTRY_HANDLE, 0xffff_ffff);
        wr(c, buf, 0x0, category);
        wr(c, buf, ENTRY_SCRIPT_INDEX, 0xffff_ffff);
        wr(c, buf, ENTRY_AI_MAIN, ai_main);
        wr(c, buf, ENTRY_AI_SUPPORT0, ai_support0);
        wr(c, buf, ENTRY_AI_SUPPORT1, ai_support1);
        let (mut _a2, mut a3) = (control, lookup);
        if lookup != 0 {
            let engine = rd(c, this, NL_ENGINE);
            c.g[T0][0] = sx(ai_support1);
            let index = gcall(
                c,
                FIND_SCRIPT_INDEX,
                [engine, category, ai_main, ai_support0],
            )?;
            _a2 = ai_main;
            a3 = ai_support0;
            if (index as i32) < 0 {
                return Ok(0);
            }
            wr(c, buf, ENTRY_SCRIPT_INDEX, index);
        }
        crate::videngine::call_queue_push(c, queue, buf)?;
        if rd(c, this, NL_STATE) == 0 {
            return Ok(1);
        }
        if (rd(c, this, NL_NEXT_PENDING) as i32) >= 0 {
            return Ok(1);
        }
        let count = crate::videngine::call_queue_count(c, queue)?;
        let pending = call_script_list_prepare_entry(c, this, count.wrapping_sub(1), 0, a3)?;
        wr(c, this, NL_NEXT_PENDING, pending);
        if rd(c, this, NL_STATE) != STATE_PLAYING {
            return Ok(1);
        }
        let head = crate::videngine::call_queue_at(c, queue, 0)?;
        let movie = call_script_list_is_movie_entry(c, head)?;
        let (ending, _a1) = if movie != 0 {
            let engine = rd(c, this, NL_ENGINE);
            let id = crate::videngine::call_get_id(c, engine.wrapping_add(ENGINE_MOVIE))?;
            (id != 0, head)
        } else {
            let head = crate::videngine::call_queue_at(c, queue, 0)?;
            let handle = rd(c, head, ENTRY_HANDLE);
            let engine = rd(c, this, NL_ENGINE);
            let proc = crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)?;
            (play_state(c, proc) == PROC_ENDING, handle)
        };
        if ending {
            call_script_list_check_next_ready(c, this, 0, a3)?;
        }
        Ok(1)
    })
}

/// `void tNISList::Reset(int resetTransition)` (0x276868, `ScriptList_Stop`): a list paused on
/// loading is resumed (`ScriptList_SetPaused(this, 0, 1)`), nested pauses are reset to one and
/// resumed (`(this, 0, 0)`); a playing cut-scene list, with `reset`, forces the regular mode
/// (`cCutSceneTransitionMan_ForceOff`) and stops a running transition, and in any case tells the
/// HUD state (slot 24, `(1, 0)`); then every entry (5) is popped and the state words cleared
/// (pending -1). `a2` / `a3` are as the old body leaves them for its callees.
pub fn script_list_stop(c: &mut Cpu, this: u32, reset: u32, a2: u32, a3: u32) -> R<()> {
    let (mut a1, mut a2, mut a3) = (reset, a2, a3);
    if rd(c, this, NL_PAUSED_ON_LOADING) != 0 {
        call_script_list_set_paused(c, this, 0, 1, a3)?;
        a1 = 0;
        a2 = 1;
    }
    if rd(c, this, NL_NUM_PAUSE) != 0 {
        wr(c, this, NL_NUM_PAUSE, 1);
        call_script_list_set_paused(c, this, 0, 0, a3)?;
        a1 = 0;
        a2 = 0;
    }
    if rd(c, this, NL_IS_CUT_SCENE_HANDLER) != 0 && rd(c, this, NL_STATE) == STATE_PLAYING {
        let g = game(c);
        let cut = c.read_object::<GameModule, _>(g, |m| m.cut_scene_transition_man);
        if reset != 0 {
            ssx3_game_fe::ui_runtime_support::call_force_off_a(c, cut)?;
            if rd(c, this, NL_IN_TRANSITION) != 0 {
                let g = game(c);
                a1 = 0;
                let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
                ssx3_game_visualfx::angerfx_2::call_transition_stop(c, tm)?;
            }
        }
        let hud = find_hud(c, a1, a2, a3)?;
        a3 = hud;
        if hud != 0 {
            gvcall(c, hud, HUD_VTABLE, VSLOT_HUD_EVENT, &[1, 0, hud])?;
            a2 = 0;
        }
    }
    call_script_list_pop_entries(c, this, 5, a2, a3)?;
    wr(c, this, NL_PLAY_ON_READY, 0);
    wr(c, this, NL_NEXT_PENDING, 0xffff_ffff);
    wr(c, this, NL_STATE, 0);
    wr(c, this, NL_DO_SKIP, 0);
    wr(c, this, NL_IN_TRANSITION, 0);
    wr(c, this, NL_WAIT_FRAMES, 0);
    wr(c, this, NL_START_TRANSITION, 0);
    wr(c, this, NL_SKIP_POS, 0);
    wr(c, this, NL_NUM_PAUSE, 0);
    Ok(())
}

/// `int tNISList::ReadyList(int playOnReady)` (0x276270, `ScriptList_Prepare`): a loading list
/// is polled; a list that is not idle returns its state. Else the play-on-ready mode is stored;
/// an empty queue gives 0; the first entry that can play (`PrepareEntry(this, 0, 0)`) is looked
/// for, with none the list is stopped (`ScriptList_Stop(this, 1)`) and its state returned; the
/// entries before it are popped, the state becomes loading (1) while the head is a movie with no
/// handle or a script whose process is in state 1, else ready (2), and the entry after it is
/// prepared as the pending one (`PrepareEntry(this, index + 1, 0)`). The state.
/// `a2` / `a3` are passed on; `a2` is 0 from the first prepare call on.
pub fn script_list_prepare(c: &mut Cpu, this: u32, play_on_ready: u32, a2: u32, a3: u32) -> R<u32> {
    let mut state = rd(c, this, NL_STATE);
    if state == STATE_LOADING {
        call_script_list_poll_loading(c, this, a2, a3)?;
        state = rd(c, this, NL_STATE);
    }
    if state != 0 {
        return Ok(state);
    }
    wr(c, this, NL_PLAY_ON_READY, play_on_ready);
    let queue = this.wrapping_add(NL_QUEUE);
    let count = crate::videngine::call_queue_count(c, queue)?;
    if count == 0 {
        return Ok(0);
    }
    let index = call_script_list_prepare_entry(c, this, 0, 0, a3)?;
    if (index as i32) < 0 {
        call_script_list_stop(c, this, 1, 0, a3)?;
        return Ok(rd(c, this, NL_STATE));
    }
    call_script_list_pop_entries(c, this, index, 0, a3)?;
    let item = crate::videngine::call_queue_at(c, queue, 0)?;
    let movie = call_script_list_is_movie_entry(c, item)?;
    let new_state = if movie != 0 {
        if (rd(c, item, ENTRY_HANDLE) as i32) >= 0 {
            STATE_READY
        } else {
            STATE_LOADING
        }
    } else {
        let handle = rd(c, item, ENTRY_HANDLE);
        let engine = rd(c, this, NL_ENGINE);
        if crate::bxscriptengine::call_get_process_state(c, engine, handle)? == 1 {
            STATE_LOADING
        } else {
            STATE_READY
        }
    };
    wr(c, this, NL_STATE, new_state);
    let pending = call_script_list_prepare_entry(c, this, index.wrapping_add(1), 0, a3)?;
    wr(c, this, NL_NEXT_PENDING, pending);
    Ok(rd(c, this, NL_STATE))
}

/// `void ScriptList_SkipCurrent(ScriptList*)` (0x276f48): when the list plays, no skip is
/// running and the head is skippable (control bit 0), the skip is marked (`+0xc8` = 1) and the
/// pending entry re-prepared skipping flagged ones (`PrepareEntry(this, pending, 1)`; with no
/// pending entry `PrepareEntry(this, 1, 1)` and done). A changed pending entry's old one is
/// released (a script: `KillProcess`, handle -1; a movie with a handle: `ScriptMovie_Stop`) and
/// the new index stored; a new pending entry then advances (`ScriptList_TryAdvance`). `a2` is 1
/// from the first prepare call on; `a1` of the last call is as the old body leaves it.
pub fn script_list_skip_current(c: &mut Cpu, this: u32, _a2: u32, a3: u32) -> R<()> {
    if rd(c, this, NL_STATE) != STATE_PLAYING {
        return Ok(());
    }
    if rd(c, this, NL_DO_SKIP) != 0 {
        return Ok(());
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let head = crate::videngine::call_queue_at(c, queue, 0)?;
    if (rd(c, head, ENTRY_CONTROL) ^ 1) & 1 != 0 {
        return Ok(());
    }
    let pending = rd(c, this, NL_NEXT_PENDING);
    wr(c, this, NL_DO_SKIP, 1);
    if (pending as i32) < 0 {
        call_script_list_prepare_entry(c, this, 1, 1, a3)?;
        return Ok(());
    }
    let new_pending = call_script_list_prepare_entry(c, this, pending, 1, a3)?;
    let mut a1 = rd(c, this, NL_NEXT_PENDING);
    if new_pending != a1 {
        let entry = crate::videngine::call_queue_at(c, queue, a1)?;
        let movie = call_script_list_is_movie_entry(c, entry)?;
        a1 = entry;
        if movie == 0 {
            let engine = rd(c, this, NL_ENGINE);
            let handle = rd(c, entry, ENTRY_HANDLE);
            a1 = handle;
            crate::bxscriptengine::call_kill_process(c, engine, handle)?;
            wr(c, entry, ENTRY_HANDLE, 0xffff_ffff);
        } else if (rd(c, entry, ENTRY_HANDLE) as i32) >= 0 {
            let engine = rd(c, this, NL_ENGINE);
            call_script_movie_stop(c, engine.wrapping_add(ENGINE_MOVIE), 1, a3)?;
        }
        wr(c, this, NL_NEXT_PENDING, new_pending);
    }
    if (new_pending as i32) >= 0 {
        call_script_list_try_advance(c, this, a1, 1, a3)?;
    }
    Ok(())
}

/// `void tNISList::PlayNextScript()` (0x277838, `ScriptList_NextEntry`): with a pending entry
/// (`+0xbc` above 0) the skip countdown is cleared, that many entries popped, the skip position
/// and pending index cleared (-1), and the new head started: a script through
/// `PlayScriptInstance(engine, +8, handle, 0, control bit 3)` and the engine's slot 6; a movie
/// through `ScriptMovie_Start`; the start-transition flag (`+0xac`) set while a transition runs
/// (`+0xb0`), and the next entry (`PrepareEntry(this, 1, 0)`) pending. Without one the list is
/// stopped (`ScriptList_Stop(this, 0)`) and a cut-scene list starts its cut-scene out: over the
/// transition manager's time left when a transition was running and still is (`f12` takes the
/// callee's `f0`), else over 0.5 s. `a2` / `a3` are passed on to the callees up to the script start.
pub fn script_list_next_entry(c: &mut Cpu, this: u32, a2: u32, a3: u32) -> R<()> {
    let pending = rd(c, this, NL_NEXT_PENDING);
    let queue = this.wrapping_add(NL_QUEUE);
    if (pending as i32) > 0 {
        wr(c, this, NL_DO_SKIP, 0);
        call_script_list_pop_entries(c, this, pending, a2, a3)?;
        wr(c, this, NL_SKIP_POS, 0);
        wr(c, this, NL_NEXT_PENDING, 0xffff_ffff);
        let item = crate::videngine::call_queue_at(c, queue, 0)?;
        let movie = call_script_list_is_movie_entry(c, item)?;
        let mut a3 = a3;
        if movie == 0 {
            let engine = rd(c, this, NL_ENGINE);
            let control = rd(c, item, ENTRY_CONTROL);
            let view = rd(c, this, NL_VIEW_INDEX);
            let handle = rd(c, item, ENTRY_HANDLE);
            c.g[T0][0] = ((control >> 3) & 1) as u64;
            gcall(c, PLAY_SCRIPT_INSTANCE, [engine, view, handle, 0])?;
            a3 = 0;
            let engine = rd(c, this, NL_ENGINE);
            let handle = rd(c, item, ENTRY_HANDLE);
            gvcall(
                c,
                engine,
                ENGINE_VTABLE,
                VSLOT_FORCE_PLAY,
                &[handle, engine, a3],
            )?;
        } else {
            let engine = rd(c, this, NL_ENGINE);
            crate::videngine::call_start(c, engine.wrapping_add(ENGINE_MOVIE))?;
        }
        if rd(c, this, NL_IN_TRANSITION) != 0 {
            wr(c, this, NL_START_TRANSITION, 1);
        }
        let next = call_script_list_prepare_entry(c, this, 1, 0, a3)?;
        wr(c, this, NL_NEXT_PENDING, next);
        return Ok(());
    }
    let was_on = rd(c, this, NL_IN_TRANSITION);
    call_script_list_stop(c, this, 0, a2, a3)?;
    if rd(c, this, NL_IS_CUT_SCENE_HANDLER) == 0 {
        return Ok(());
    }
    let g = game(c);
    let cut = c.read_object::<GameModule, _>(g, |m| m.cut_scene_transition_man);
    let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
    if was_on != 0 && rd(c, tm, TM_PLAYING) != 0 {
        ssx3_game_visualfx::boardwakefx_4::call_c_transition_man_get_time_remaining(c, tm)?;
        c.f[12] = c.f[0];
    } else {
        c.f[12] = 0x3f00_0000;
    }
    ssx3_game_visualfx::boardtrailfx_3::call_c_cut_scene_transition_man_start_out(c, cut, c.f[12])?;
    Ok(())
}

// --- List 2: the data manager, the movie and the script engine. ---------------------------------

/// `cDataManager::DetachData(tDataInstanceInfo* entry)` (0x275a20, `DataInstanceMan_RemoveData`):
/// every record chained after `entry` (`+0x14`) goes through `OnDetachData` (slot 3, with `t0`
/// the second user word) and back to the free list (`DataInstanceMan_FreeInfo`); the entry
/// itself then gets `OnDetachDataBigFile` (slot 5) when it had a chain, else `OnDetachData`, and
/// is freed too. The entry's data pointer. `FreeInfo`'s `a2` / `a3` are the record's size and
/// first user word, as the old body leaves them.
pub fn data_instance_man_remove_data(c: &mut Cpu, this: u32, entry: u32) -> R<u32> {
    let first = rd(c, entry, INFO_NEXT);
    let detach = |c: &mut Cpu, slot: u32, node: u32| -> R<(u32, u32)> {
        let data = rd(c, node, INFO_DATA);
        let size = rd(c, node, INFO_DATA_SIZE);
        let user1 = rd(c, node, INFO_USER1);
        let user2 = rd(c, node, INFO_USER2);
        c.g[T0][0] = sx(user2);
        gvcall(c, this, DM_VTABLE, slot, &[data, size, user1])?;
        Ok((size, user1))
    };
    let mut node = first;
    while node != 0 {
        let next = rd(c, node, INFO_NEXT);
        let (_size, _user1) = detach(c, VSLOT_ON_DETACH, node)?;
        call_data_instance_man_free_info(c, this, node)?;
        node = next;
    }
    let slot = if first != 0 {
        VSLOT_ON_DETACH_BIG
    } else {
        VSLOT_ON_DETACH
    };
    let (_size, _user1) = detach(c, slot, entry)?;
    let data = rd(c, entry, INFO_DATA);
    call_data_instance_man_free_info(c, this, entry)?;
    Ok(data)
}

/// `void cVidEngine::Stop()` (0x283818, `ScriptMovie_Stop`, `this` the `VidEngine`): a movie
/// with a player has it destroyed (`VidEnginePlayer_dtor(player, 3)`); while playing
/// (`is_playing`) the movie sound stack is popped (the depth at `gp - 0x69c` down by one, the
/// slot at `gp - 0x6a0` loaded from the stack tables), the audio system resumed
/// (`SSXAudioSystem_ResumeSfx`) and the audio object's slot 40 called with the saved display
/// format; a cut-scene mode to restore is cleared and `cCutSceneTransitionMan_ForceOn` called.
/// The pause count is cleared and the player, playing and frame-updated words zeroed. The
/// fields are read where the old body reads them (after the calls before them). `a2` / `a3`
/// are passed on to every callee (`a2` is the audio object from the slot call on).
pub fn script_movie_stop(c: &mut Cpu, this: u32, _a2: u32, a3: u32) -> R<()> {
    let player = read_vid_engine(c, this, |v| v.player);
    if player != 0 {
        ssx3_game_mem::memstd::call_vid_engine_player_dtor(c, player, 3)?;
        if read_vid_engine(c, this, |v| v.is_playing) != 0 {
            let depth = rd32(c, MOVIE_STACK_DEPTH).wrapping_sub(1);
            wr32(c, MOVIE_STACK_DEPTH, depth);
            let index = rd(c, MOVIE_STACK_BASE, depth << 2);
            let slot = rd(c, MOVIE_SLOT_TABLE, index << 2);
            wr32(c, MOVIE_STACK_SLOT, slot);
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            ssx3_game_fe::menu_audio_support::call_resume_sfx_adapter(c, audio)?;
            let object = rd32(c, AUDIO_OBJECT_PTR);
            let arg = read_vid_engine(c, this, |v| v.saved_display_format) as u32;
            gvcall(
                c,
                object,
                AUDIO_OBJ_VTABLE,
                VSLOT_AUDIO_OBJ,
                &[arg, object, a3],
            )?;
            let restore = with_vid_engine(c, this, |v| {
                std::mem::take(&mut v.restore_cut_scene_mode) != 0
            });
            if restore {
                let g = game(c);
                let cut = c.read_object::<GameModule, _>(g, |m| m.cut_scene_transition_man);
                ssx3_game_visualfx::boardtrailfx_3::call_c_cut_scene_transition_man_force_on(
                    c, cut,
                )?;
            }
        }
    }
    with_vid_engine(c, this, |v| {
        v.num_pause = 0;
        v.player = 0;
        v.is_playing = 0;
        v.frame_updated = 0;
    });
    Ok(())
}

/// `cSSXScriptEngine::cSSXScriptEngine()` (0x277f20, `ScriptEngine_ctor`): the script database
/// base, the movie, the data manager (`(this + 0x51c, 0, 0x100)`) and the two view objects
/// built, the vtable words installed, the dummy, audio, animation bank (`(.., 0, 10, 0xf0)`)
/// and sound bank (`(.., 0, 10, 17)`) objects built; the master table words, anchor table (50
/// words from `+0x558`) cleared, the engine instance set (`gp + 0x3c0`), the attaching bank (10)
/// and playing list (2) set, the ten bank slots cleared and the views numbered. `this`.
/// `a1`..`a3` are passed on to the first two constructors; `a1` is `0x4821b8` (the last vtable
/// word loaded) for the view, dummy and audio constructors.
///
/// The engine is adopted first, then its requests and bank slots; each member constructor
/// adopts its own object.
pub fn script_engine_ctor(c: &mut Cpu, this: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    adopt_script_engine(c, this);
    adopt_slots(c, this);
    crate::ssxscriptengine_5::call_script_db_ctor(c, this)?;
    crate::scsndmgr::call_movie_ctor(c, this.wrapping_add(ENGINE_MOVIE))?;
    call_data_instance_man_ctor(c, this.wrapping_add(SE_DATA_MANAGER), 0, 0x100)?;
    wr(c, this, 0x2ac, 0x0048_2100);
    wr(c, this, 0x518, 0x0048_21a0);
    wr(c, this, 0x528, 0x0048_2168);
    wr(c, this, 0x2a8, 0x0048_21b8);
    for view in 0..2u32 {
        let at = this.wrapping_add(SE_VIEW0 + SE_VIEW_SIZE * view);
        crate::ssxscriptengine_7::call_view_obj_ctor(c, at)?;
    }
    crate::ssxscriptengine_3::call_dummy_obj_ctor(c, this.wrapping_add(SE_DUMMY))?;
    crate::ssxscriptengine_5::call_audio_ctor(c, this.wrapping_add(SE_AUDIO_OBJ))?;
    crate::scanimmgr::call_ctor(c, this.wrapping_add(SE_ANIM_BANKS), 0, 0xa, 0xf0)?;
    crate::scsndmgr::call_ctor(c, this.wrapping_add(SE_SOUND_BANKS), 0, 0xa, 0x11)?;
    with_script_engine(c, this, |e| {
        e.master_table_header = 0;
        e.master_table = 0;
        e.master_table_debug = 0;
        e.filter_table_async_handle = 0;
        e.filter_table_header = 0;
        e.category_filter_table = 0;
        e.setup_info_heap = 0;
        e.setup_info_unused = 0;
        e.curr_attaching_bank_num = 10;
        e.playing_nis_list = 2;
        e.nis_lists = 0;
        e.num_frames_no_skip = 0;
        e.num_asyncs = 0;
        e.idle_lists = 0;
        e.anchor_table_db = [0; 50];
    });
    wr32(c, GAME_GP_ADDR + 0x3c0, this);
    for slot in 0..BANK_SLOT_COUNT {
        call_script_bank_slot_clear(c, bank_slot_at(this, slot))?;
    }
    for view in 0..2u32 {
        let at = this.wrapping_add(SE_VIEW0 + SE_VIEW_SIZE * view);
        crate::ssxscriptengine_8::call_view_set_view_index(c, at, view)?;
    }
    Ok(this)
}

/// `cSSXScriptEngine::InitOnce()` counterpart `ScriptEngine_LoadMaster` (0x278210): the master
/// table file (`gp + 0x3a4`) is loaded as the master table header (the entries, 0xc bytes each
/// after the 4-byte count, are the master table), then the debug file (`gp + 0x3a8`) as the
/// debug table; every entry's name word (`+8`) is rebased on the debug file, or cleared without
/// one. The no-skip frame count and the async count are cleared and the script database created
/// (`(this, count, 10, 0x4000)`). `a2` / `a3` are passed on to the file loads.
pub fn script_engine_load_master(c: &mut Cpu, this: u32, _a2: u32, _a3: u32) -> R<()> {
    let name = rd32(c, GAME_GP_ADDR + 0x3a4);
    let header = ssx3_game_sys::eafile::call_adapt_load_file(c, name, 0)?;
    let table = header.wrapping_add(4);
    with_script_engine(c, this, |e| {
        e.master_table_header = header;
        e.master_table = table;
    });
    let debug_name = rd32(c, GAME_GP_ADDR + 0x3a8);
    let debug = ssx3_game_sys::eafile::call_adapt_load_file(c, debug_name, 0)?;
    with_script_engine(c, this, |e| e.master_table_debug = debug);
    let count = rd32(c, header) as i32;
    for i in 0..count {
        let at = table.wrapping_add(0xc * i as u32).wrapping_add(8);
        let name = if debug != 0 {
            debug.wrapping_add(rd32(c, at))
        } else {
            0
        };
        wr32(c, at, name);
    }
    with_script_engine(c, this, |e| {
        e.num_frames_no_skip = 0;
        e.num_asyncs = 0;
    });
    let count = rd32(c, header);
    crate::bxscriptengine::call_create_script_database(c, this, count, 0xa, 0x4000)?;
    Ok(())
}

/// `ScriptEngine_UnloadMaster` (0x278308): the script database destroyed, the master table
/// header block freed and the debug block when there is one, the no-skip frame count and the
/// three table words cleared. `a1`..`a3` are passed on to every callee. The two blocks are read
/// once after the database is gone (freeing file blocks does not touch the engine).
pub fn script_engine_unload_master(c: &mut Cpu, this: u32, _a1: u32, _a2: u32, _a3: u32) -> R<()> {
    crate::bxscriptengine::call_destroy_script_database(c, this)?;
    let (header, debug) =
        read_script_engine(c, this, |e| (e.master_table_header, e.master_table_debug));
    ssx3_game_mem::block_alloc::call_free(c, header)?;
    if debug != 0 {
        ssx3_game_mem::block_alloc::call_free(c, debug)?;
    }
    with_script_engine(c, this, |e| {
        e.num_frames_no_skip = 0;
        e.master_table_header = 0;
        e.master_table = 0;
        e.master_table_debug = 0;
    });
    Ok(())
}

/// `cSSXScriptEngine::~cSSXScriptEngine(int flags)` (0x2780b8, `ScriptEngine_dtor`): the base
/// vtable words back in; a loaded master table unloaded; the engine instance cleared; the
/// sound banks (`(+0xa38, 2)`), animation banks (`(+0xa28, 2)`), audio and dummy objects (their
/// vtable words reset, `ScriptObj_dtor(.., 0)`), the two views (last first, their destructor,
/// slot 1, with 0), data manager (`(+0x51c, 0)`) and movie (`(+0x500, 0)`) destroyed, then the
/// script database base with `flags`. `a2` is `0x4821b8` and `a3` the master table block for
/// every callee, as the old body leaves them (`a1` is `flags` for the unload).
pub fn script_engine_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let header = read_script_engine(c, this, |e| e.master_table_header);
    wr(c, this, 0x2ac, 0x0048_2100);
    wr(c, this, 0x518, 0x0048_21a0);
    wr(c, this, 0x528, 0x0048_2168);
    wr(c, this, 0x2a8, 0x0048_21b8);
    let (a2, a3) = (0x0048_21b8u32, header);
    if header != 0 {
        call_script_engine_unload_master(c, this, flags, a2, a3)?;
    }
    wr32(c, GAME_GP_ADDR + 0x3c0, 0);
    crate::scsndmgr::call_dtor(c, this.wrapping_add(SE_SOUND_BANKS), 2)?;
    crate::scanimmgr::call_dtor(c, this.wrapping_add(SE_ANIM_BANKS), 2)?;
    wr(c, this, 0x944, 0x0048_2298);
    wr(c, this, SE_AUDIO_OBJ, 0x0048_2260);
    crate::bxscriptengine::call_script_obj_dtor(c, this.wrapping_add(0x938), 0)?;
    wr(c, this, 0x928, 0x0048_2318);
    wr(c, this, SE_DUMMY, 0x0048_22e0);
    crate::bxscriptengine::call_script_obj_dtor(c, this.wrapping_add(0x91c), 0)?;
    let first = this.wrapping_add(SE_VIEW0);
    let mut view = this.wrapping_add(SE_DUMMY);
    if first != 0 && first != view {
        view = view.wrapping_sub(SE_VIEW_SIZE);
        loop {
            gvcall(c, view, 0xc, 1, &[0, a2, a3])?;
            let more = first != view;
            view = view.wrapping_sub(SE_VIEW_SIZE);
            if !more {
                break;
            }
        }
    }
    call_data_instance_man_dtor(c, this.wrapping_add(SE_DATA_MANAGER), 0)?;
    crate::scsndmgr::call_movie_dtor(c, this.wrapping_add(ENGINE_MOVIE), 0)?;
    crate::ssxscriptengine_6::call_script_db_dtor(c, this, flags)?;
    Ok(())
}

// --- List 3: the rest of the script list. ------------------------------------------------------
//
// Register flow as in the earlier lists: `a1`..`a3` are real arguments of every callee the old
// bodies leave them set for, so each function here takes (and tracks) the ones it passes on.
// `t0` / `t1` are never touched by `gcall`, so they reach the callees as they came in.

/// The table whose first word (masked with 0x300000) picks the movie record array.
const MOVIE_TABLE: u32 = 0x0053_5610;
const MOVIE_RECORDS_A: u32 = 0x0048_247c;
const MOVIE_RECORDS_B: u32 = 0x0048_23dc;
const MOVIE_RECORD_SIZE: u32 = 0x1c;
/// A movie record (`ScriptList_GetMovieInfo`): the transition kind, its target and the duration (float).
const MOVIE_INFO_KIND: u32 = 0x4;
const MOVIE_INFO_TARGET: u32 = 0x8;
const MOVIE_INFO_DURATION: u32 = 0xc;
/// A script data record (`ScriptData_GetInfo`), as `ScriptList_StartTransition` reads it: the
/// transition kind and target (bytes) and the in / hold / out frame counts (halfwords).
const TI_KIND: u32 = 0x10;
const TI_TARGET: u32 = 0x11;
const TI_IN: u32 = 0x12;
const TI_HOLD: u32 = 0x14;
const TI_OUT: u32 = 0x16;
/// The frame-to-second steps (`.lit4` entries, they follow the game rate) of the captured
/// transition and of the other kinds.
const STEP_CAPTURED: u32 = GAME_GP_ADDR - 0x47f8;
const STEP_TRANSITION: u32 = GAME_GP_ADDR - 0x47fc;
/// The transition kind that is a screen grab.
const KIND_CAPTURED: u32 = 7;

/// `int ScriptList_GetFieldB0(tNISList*)` (0x2772b8, `tNISList_IsInTransition`): the in-transition flag.
pub fn script_list_get_field_b0(c: &mut Cpu, this: u32) -> u32 {
    rd(c, this, NL_IN_TRANSITION)
}

/// `void tNISList_PlayNextScriptOnAvailable()` (0x277800, `ScriptList_TryAdvance`): the next
/// entry is checked (`ScriptList_CheckNextReady`); unless the list is paused on loading
/// (`+0xa8`) it moves on (`ScriptList_NextEntry`). `a1`..`a3` are passed on to both.
pub fn script_list_try_advance(c: &mut Cpu, this: u32, _a1: u32, a2: u32, a3: u32) -> R<()> {
    call_script_list_check_next_ready(c, this, a2, a3)?;
    if rd(c, this, NL_PAUSED_ON_LOADING) == 0 {
        call_script_list_next_entry(c, this, a2, a3)?;
    }
    Ok(())
}

/// `bool tNISList::AddByScriptIndex(int controlBits, int scriptIndex, int a, int b, int c)`
/// (0x276048, `ScriptList_AddMovie`): 0 when the queue is full; else the entry `{ 0x1c, a1, a2,
/// -1, a3, t0, t1 }` is pushed. An active list (state not 0) without a pending entry (`+0xbc`
/// negative) prepares the new entry as the pending one; a playing list (state 3) then checks
/// whether to wait when the head is a movie that has an id (`ScriptMovie_GetId`) or a script
/// whose process is ending (state 4). Always 1 then.
pub fn script_list_add_movie(
    c: &mut Cpu,
    this: u32,
    a1: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    if crate::videngine::call_queue_is_full(c, queue)? != 0 {
        return Ok(0);
    }
    // The entry `Queue_Push` copies (and the stale `a1` after it): guest memory.
    lend(c, 0x20, |c, buf| -> R<u32> {
        wr32(c, buf, 0x1c);
        wr32(c, buf + 0x4, a1);
        wr32(c, buf + ENTRY_CONTROL, a2);
        wr32(c, buf + ENTRY_HANDLE, 0xffff_ffff);
        wr32(c, buf + 0x10, a3);
        wr32(c, buf + 0x14, t0);
        wr32(c, buf + 0x18, t1);
        crate::videngine::call_queue_push(c, queue, buf)?;
        if rd(c, this, NL_STATE) == 0 {
            return Ok(1);
        }
        if (rd(c, this, NL_NEXT_PENDING) as i32) >= 0 {
            return Ok(1);
        }
        let count = crate::videngine::call_queue_count(c, queue)?;
        let pending = call_script_list_prepare_entry(c, this, count.wrapping_sub(1), 0, a3)?;
        wr(c, this, NL_NEXT_PENDING, pending);
        if rd(c, this, NL_STATE) != STATE_PLAYING {
            return Ok(1);
        }
        let head = crate::videngine::call_queue_at(c, queue, 0)?;
        let movie = call_script_list_is_movie_entry(c, head)?;
        let (waiting, _a1) = if movie != 0 {
            let engine = rd(c, this, NL_ENGINE);
            let id = crate::videngine::call_get_id(c, engine.wrapping_add(ENGINE_MOVIE))?;
            (id != 0, head)
        } else {
            let head = crate::videngine::call_queue_at(c, queue, 0)?;
            let handle = rd(c, head, ENTRY_HANDLE);
            let engine = rd(c, this, NL_ENGINE);
            let proc = crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)?;
            (play_state(c, proc) == PROC_ENDING, handle)
        };
        if waiting {
            call_script_list_check_next_ready(c, this, 0, a3)?;
        }
        Ok(1)
    })
}

/// `bool tNISList::TransferFromNISList(tNISList* from)` (0x276198, `ScriptList_TakeFrom`): 0 when
/// the source is playing (state 3); 1 when its queue is empty; else every entry of the source
/// moves over (pop, push), the source is stopped (`ScriptList_Stop(from, 1)`) and an active
/// list without a pending entry prepares the entry that was the first of the moved ones
/// (`PrepareEntry(this, old count, 0)`). 1 then. `a2` / `a3` are passed on.
pub fn script_list_take_from(c: &mut Cpu, this: u32, from: u32, a2: u32, a3: u32) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    let count = crate::videngine::call_queue_count(c, queue)?;
    if rd(c, from, NL_STATE) == STATE_PLAYING {
        return Ok(0);
    }
    let from_queue = from.wrapping_add(NL_QUEUE);
    if crate::videngine::call_queue_count(c, from_queue)? == 0 {
        return Ok(1);
    }
    // The entry `Queue_Pop` fills and `Queue_Push` copies: guest memory.
    lend(c, 0x20, |c, buf| -> R<u32> {
        while crate::videngine::call_queue_pop(c, from_queue, buf)? != 0 {
            crate::videngine::call_queue_push(c, queue, buf)?;
        }
        call_script_list_stop(c, from, 1, a2, a3)?;
        if rd(c, this, NL_STATE) == 0 {
            return Ok(1);
        }
        if (rd(c, this, NL_NEXT_PENDING) as i32) >= 0 {
            return Ok(1);
        }
        let pending = call_script_list_prepare_entry(c, this, count, 0, a3)?;
        wr(c, this, NL_NEXT_PENDING, pending);
        Ok(1)
    })
}

/// `void tNISList_Pause(tNISList*, int on)` (0x2766b0, `ScriptList_SetPausedNested`):
/// `ScriptList_SetPaused(this, on, 0)`, the nested (counted) kind.
pub fn script_list_set_paused_nested(c: &mut Cpu, this: u32, on: u32, a3: u32) -> R<()> {
    call_script_list_set_paused(c, this, on, 0, a3)?;
    Ok(())
}

/// `int tNISList::GetVideoCategory(int i)` (0x276a08, `ScriptList_GetEntryExtType`): the category
/// of entry `i` when it is in range and a video (29 or more), else 0x20.
pub fn script_list_get_entry_ext_type(
    c: &mut Cpu,
    this: u32,
    i: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    let count = crate::videngine::call_queue_count(c, queue)? as i32;
    if (i as i32) < count {
        let entry = crate::videngine::call_queue_at(c, queue, i)?;
        if (rd32(c, entry) as i32) >= 29 {
            let entry = crate::videngine::call_queue_at(c, queue, i)?;
            return Ok(rd32(c, entry));
        }
    }
    Ok(0x20)
}

/// `int tNISList::GetScriptIndex(int i)` (0x276a78, `ScriptList_GetEntryScriptIndex`): -1 when `i`
/// is out of range or the entry is a movie; the entry's script index (`+4`) when it is not
/// negative; else the script id of the process its handle (`+0xc`) names
/// (`ScriptEngine_GetProcessScriptId`), -1 without a handle.
pub fn script_list_get_entry_script_index(
    c: &mut Cpu,
    this: u32,
    i: u32,
    _a2: u32,
    _a3: u32,
) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    let count = crate::videngine::call_queue_count(c, queue)? as i32;
    if (i as i32) >= count {
        return Ok(0xffff_ffff);
    }
    let entry = crate::videngine::call_queue_at(c, queue, i)?;
    if call_script_list_is_movie_entry(c, entry)? != 0 {
        return Ok(0xffff_ffff);
    }
    let index = rd(c, entry, ENTRY_SCRIPT_INDEX);
    if (index as i32) >= 0 {
        return Ok(index);
    }
    let handle = rd(c, entry, ENTRY_HANDLE);
    if (handle as i32) < 0 {
        return Ok(0xffff_ffff);
    }
    let engine = rd(c, this, NL_ENGINE);
    crate::bxscriptengine::call_get_process_script_id(c, engine, handle)
}

/// `cScriptPlayerMain* tNISList::GetScriptPlayer(int i)` (0x276b08, `ScriptList_GetEntryScript`):
/// the process of entry `i` (`ScriptEngine_GetProcessInSeq` of its handle) when `i` is in range,
/// the entry is not a movie and has a handle (`+0xc` not negative); else 0.
pub fn script_list_get_entry_script(c: &mut Cpu, this: u32, i: u32, _a2: u32, _a3: u32) -> R<u32> {
    let queue = this.wrapping_add(NL_QUEUE);
    let count = crate::videngine::call_queue_count(c, queue)? as i32;
    if (i as i32) >= count {
        return Ok(0);
    }
    let entry = crate::videngine::call_queue_at(c, queue, i)?;
    if call_script_list_is_movie_entry(c, entry)? != 0 {
        return Ok(0);
    }
    let handle = rd(c, entry, ENTRY_HANDLE);
    if (handle as i32) < 0 {
        return Ok(0);
    }
    let engine = rd(c, this, NL_ENGINE);
    crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)
}

/// `int tNISList::GetLength()` (0x276ca8, `ScriptList_Count`): the queue's count.
pub fn script_list_count(c: &mut Cpu, this: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::videngine::call_queue_count(c, this.wrapping_add(NL_QUEUE))
}

/// `bool tNISList::IsPendingScriptReady()` (0x277100, `ScriptList_IsNextReady`): 0 while the list
/// is loading (state 1), 1 without a pending entry (`+0xbc` negative); else the pending entry:
/// a movie is ready with a handle (`+0xc` not negative), a script when its process is in state 2.
/// `a2` / `a3` are passed on (`a1` is the pending index for the first queue lookup).
pub fn script_list_is_next_ready(c: &mut Cpu, this: u32, _a2: u32, _a3: u32) -> R<u32> {
    if rd(c, this, NL_STATE) == STATE_LOADING {
        return Ok(0);
    }
    let pending = rd(c, this, NL_NEXT_PENDING);
    if (pending as i32) < 0 {
        return Ok(1);
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let entry = crate::videngine::call_queue_at(c, queue, pending)?;
    if call_script_list_is_movie_entry(c, entry)? != 0 {
        return Ok(((rd(c, entry, ENTRY_HANDLE) as i32) >= 0) as u32);
    }
    let pending = rd(c, this, NL_NEXT_PENDING);
    let entry = crate::videngine::call_queue_at(c, queue, pending)?;
    let engine = rd(c, this, NL_ENGINE);
    let handle = rd(c, entry, ENTRY_HANDLE);
    let state = crate::bxscriptengine::call_get_process_state(c, engine, handle)?;
    Ok((state == 2) as u32)
}

/// `bool tNISList::IsListFull()` (0x2771a8, `ScriptList_IsFull`): the queue's full test.
pub fn script_list_is_full(c: &mut Cpu, this: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::videngine::call_queue_is_full(c, this.wrapping_add(NL_QUEUE))
}

/// `bool tNISList::IsPlayingVideo()` (0x277248, `ScriptList_IsPlayingMovie`): 0 unless the list is
/// playing; then whether its head is a movie entry.
pub fn script_list_is_playing_movie(c: &mut Cpu, this: u32, _a2: u32, _a3: u32) -> R<u32> {
    if rd(c, this, NL_STATE) != STATE_PLAYING {
        return Ok(0);
    }
    let head = crate::videngine::call_queue_at(c, this.wrapping_add(NL_QUEUE), 0)?;
    call_script_list_is_movie_entry(c, head)
}

/// `void tNISList::DoTransitionToNext()` (0x277980, `ScriptList_StartTransition`): in a transition
/// (`+0xb0`): 1 while the start flag (`+0xac`) is clear, else the transition manager is stopped
/// and 0. Otherwise the head starts its transition (a movie's or a script's) and the list's
/// in-transition flag is returned; 0 when a script's transition target cannot be made.
/// `a2` / `a3` are passed on.
pub fn script_list_start_transition(c: &mut Cpu, this: u32, a2: u32, a3: u32) -> R<u32> {
    if rd(c, this, NL_IN_TRANSITION) != 0 {
        if rd(c, this, NL_START_TRANSITION) == 0 {
            return Ok(1);
        }
        let g = game(c);
        let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
        ssx3_game_visualfx::angerfx_2::call_transition_stop(c, tm)?;
        return Ok(0);
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let entry = crate::videngine::call_queue_at(c, queue, 0)?;
    let movie = call_script_list_is_movie_entry(c, entry)?;
    let finished = if movie != 0 {
        start_transition_movie(c, this, entry, a2, a3)?;
        true
    } else {
        start_transition_script(c, this, entry, a2, a3)?
    };
    if finished {
        return Ok(rd(c, this, NL_IN_TRANSITION));
    }
    Ok(0)
}

/// A movie head: its record gives the kind (`+4`), the target (`+8`) and the duration (`+0xc`,
/// a float); a running transition is stopped first; a duration above 0 starts the transition
/// (a screen grab for the captured kind, else a transition out) and clears the wait.
fn start_transition_movie(c: &mut Cpu, this: u32, entry: u32, a2: u32, a3: u32) -> R<()> {
    let info = call_script_list_get_movie_info(c, this, entry, a2, a3)?;
    let g = game(c);
    let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
    if rd(c, tm, TM_PLAYING) != 0 {
        ssx3_game_visualfx::angerfx_2::call_transition_stop(c, tm)?;
    }
    c.f[1] = rd(c, info, MOVIE_INFO_DURATION);
    c.f[0] = 0;
    if !crate::abi::c_lt_s(c, FpuF32(0), FpuF32(c.f[1])) {
        return Ok(());
    }
    let kind = rd(c, info, MOVIE_INFO_KIND);
    let target = rd(c, info, MOVIE_INFO_TARGET);
    if kind == KIND_CAPTURED {
        let engine = rd32(c, ENGINE_GLOBAL);
        let made =
            crate::ssxscriptengine_7::call_get_transition_target(c, engine, KIND_CAPTURED, target)?;
        let arg1 = rd(c, info, MOVIE_INFO_DURATION);
        ssx3_game_visualfx::boardwakefx_4::call_c_transition_man_start_captured(
            c, tm, 2, made, 0, arg1,
        )?;
    } else {
        let engine = rd(c, this, NL_ENGINE);
        let made = crate::ssxscriptengine_7::call_get_transition_target(c, engine, kind, target)?;
        let arg0 = rd(c, info, MOVIE_INFO_DURATION);
        ssx3_game_visualfx::boardwakefx_4::call_c_transition_man_start_out(c, tm, 2, made, arg0)?;
    }
    wr(c, this, NL_WAIT_FRAMES, 0);
    Ok(())
}

/// A script head: its process gives the data record (`ScriptData_GetInfo`) with the kind
/// (`+0x10`), target (`+0x11`) and the in / hold / out frames (`+0x12`, `+0x14`, `+0x16`); a
/// running transition is stopped first; frames adding up to 0 or less start nothing. The
/// captured kind makes a screen grab over the in frames; any other kind a transition over all
/// three (`false` when its target cannot be made). The list then waits (`+0xb8`) for it and
/// flags the transition when the wait is above 0.
fn start_transition_script(c: &mut Cpu, this: u32, entry: u32, _a2: u32, _a3: u32) -> R<bool> {
    let handle = rd(c, entry, ENTRY_HANDLE);
    let engine = rd32(c, ENGINE_GLOBAL);
    let proc = crate::bxscriptengine::call_get_process_in_seq(c, engine, handle)?;
    let info = crate::ssxscriptengine_7::call_data_get_info(c, proc)?;
    let g = game(c);
    let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
    if rd(c, tm, TM_PLAYING) != 0 {
        ssx3_game_visualfx::angerfx_2::call_transition_stop(c, tm)?;
    }
    let frames = (rdh(c, info, TI_IN) as i32)
        .wrapping_add(rdh(c, info, TI_HOLD) as i32)
        .wrapping_add(rdh(c, info, TI_OUT) as i32);
    if frames <= 0 {
        return Ok(true);
    }
    let kind = rdb(c, info, TI_KIND);
    let engine = rd32(c, ENGINE_GLOBAL);
    if kind == KIND_CAPTURED {
        let target = rdb(c, info, TI_TARGET);
        let made =
            crate::ssxscriptengine_7::call_get_transition_target(c, engine, KIND_CAPTURED, target)?;
        let frames_in = rdh(c, info, TI_IN) as i32;
        c.f[0] = rd32(c, STEP_CAPTURED);
        ssx3_game_visualfx::boardwakefx_4::call_c_transition_man_start_captured(
            c,
            tm,
            2,
            made,
            0,
            (FpuF32::from_i32(frames_in) * FpuF32(c.f[0])).0,
        )?;
        wr(c, this, NL_WAIT_FRAMES, 0);
    } else {
        let target = rdb(c, info, TI_TARGET);
        let list_engine = rd(c, this, NL_ENGINE);
        let probe =
            crate::ssxscriptengine_7::call_get_transition_target(c, list_engine, kind, target)?;
        if probe == 0 {
            return Ok(false);
        }
        let kind = rdb(c, info, TI_KIND);
        let target = rdb(c, info, TI_TARGET);
        let list_engine = rd(c, this, NL_ENGINE);
        let made =
            crate::ssxscriptengine_7::call_get_transition_target(c, list_engine, kind, target)?;
        let frames_in = rdh(c, info, TI_IN) as i32;
        let frames_hold = rdh(c, info, TI_HOLD) as i32;
        let frames_out = rdh(c, info, TI_OUT) as i32;
        c.f[0] = rd32(c, STEP_TRANSITION);
        c.f[12] = (FpuF32::from_i32(frames_in) * FpuF32(c.f[0])).0;
        c.f[13] = (FpuF32::from_i32(frames_hold) * FpuF32(c.f[0])).0;
        c.f[14] = (FpuF32::from_i32(frames_out) * FpuF32(c.f[0])).0;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        gcall(c, TRANSITION_START, [tm, 2, probe, made])?;
        let frames_hold = rdh(c, info, TI_HOLD);
        let frames_in = rdh(c, info, TI_IN);
        wr(c, this, NL_WAIT_FRAMES, frames_in.wrapping_add(frames_hold));
    }
    if (rd(c, this, NL_WAIT_FRAMES) as i32) > 0 {
        wr(c, this, NL_START_TRANSITION, 0);
        wr(c, this, NL_IN_TRANSITION, 1);
    }
    Ok(true)
}

/// `void tNISList::DoPause(bool on, bool hard)` (0x277c08, `ScriptList_SetPaused`): only a playing
/// list. A hard request stores the paused flag (`+0xa8`; unchanged: nothing more) and goes on
/// when no nested count (`+0xc4`) is held; a soft one counts the pauses (the first pause or
/// the last resume goes on) and goes on when the flag is clear. Then the head is paused
/// (`on`) or resumed: a movie through `ScriptMovie_SetPaused`, a script's process through the
/// engine (paused in states 3 to 5, resumed in state 5); a cut-scene list pauses its transition
/// manager too. `hard` stays in `a2` for the callees.
pub fn script_list_set_paused(c: &mut Cpu, this: u32, on: u32, hard: u32, _a3: u32) -> R<()> {
    if rd(c, this, NL_STATE) != STATE_PLAYING {
        return Ok(());
    }
    if hard != 0 {
        if rd(c, this, NL_PAUSED_ON_LOADING) == on {
            return Ok(());
        }
        wr(c, this, NL_PAUSED_ON_LOADING, on);
        if rd(c, this, NL_NUM_PAUSE) != 0 {
            return Ok(());
        }
    } else {
        let count = rd(c, this, NL_NUM_PAUSE);
        if on != 0 {
            wr(c, this, NL_NUM_PAUSE, count.wrapping_add(1));
            if count != 0 {
                return Ok(());
            }
        } else {
            if (count as i32) <= 0 {
                return Ok(());
            }
            wr(c, this, NL_NUM_PAUSE, count.wrapping_sub(1));
            if count.wrapping_sub(1) != 0 {
                return Ok(());
            }
        }
        if rd(c, this, NL_PAUSED_ON_LOADING) != 0 {
            return Ok(());
        }
    }
    let flag = (on != 0) as u32;
    let queue = this.wrapping_add(NL_QUEUE);
    let entry = crate::videngine::call_queue_at(c, queue, 0)?;
    let movie = call_script_list_is_movie_entry(c, entry)?;
    let engine = rd(c, this, NL_ENGINE);
    if movie != 0 {
        crate::videngine::call_set_paused(c, engine.wrapping_add(ENGINE_MOVIE), flag)?;
    } else {
        let handle = rd(c, entry, ENTRY_HANDLE);
        let state = crate::bxscriptengine::call_get_process_state(c, engine, handle)?;
        if flag != 0 {
            if state.wrapping_sub(3) < 3 {
                let handle = rd(c, entry, ENTRY_HANDLE);
                let engine = rd(c, this, NL_ENGINE);
                crate::bxscriptengine::call_pause_process(c, engine, handle)?;
            }
        } else if state == 5 {
            let handle = rd(c, entry, ENTRY_HANDLE);
            let engine = rd(c, this, NL_ENGINE);
            crate::bxscriptengine::call_resume_process(c, engine, handle)?;
        }
    }
    if rd(c, this, NL_IS_CUT_SCENE_HANDLER) == 0 {
        return Ok(());
    }
    let g = game(c);
    let cut = c.read_object::<GameModule, _>(g, |m| m.cut_scene_transition_man);
    ssx3_game_visualfx::boardtrailfx_3::call_c_cut_scene_transition_man_set_paused(c, cut, flag)?;
    let g = game(c);
    let tm = ssx3_game_main::gameload::call_game_module_get_transition_man(c, g, 0)?;
    if rd(c, tm, TM_PLAYING) != 0 {
        ssx3_game_visualfx::boardwakefx_4::call_c_transition_man_set_paused(c, tm, flag)?;
    }
    Ok(())
}

/// `tVideoDBRecord* tNISList::GetVideoDBRecord(tNISListEntry* key)` (0x277de8,
/// `ScriptList_GetMovieInfo`): the record of the video `*key` in the array that the table at
/// 0x535610 selects (its first word masked with 0x300000 equal to 0x200000: the second array,
/// else the first); 0x1c bytes per record. The BE library's interface (whose result is not
/// used) is fetched first, as the old body does.
pub fn script_list_get_movie_info(c: &mut Cpu, _this: u32, key: u32, a2: u32, a3: u32) -> R<u32> {
    let be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    gcall(c, BE_GET_INTERFACE, [be, 4, a2, a3])?;
    let base = if rd32(c, MOVIE_TABLE) & 0x0030_0000 != 0x0020_0000 {
        MOVIE_RECORDS_A
    } else {
        MOVIE_RECORDS_B
    };
    let video = rd32(c, key);
    Ok(base.wrapping_add(video.wrapping_mul(MOVIE_RECORD_SIZE)))
}

/// `int tNISList::SkipForward(int delta, bool force)` (0x2766d0, `ScriptList_Skip`): moves the
/// skip position (`+0xc0`) by `delta` (nothing to do for 0) and returns the state. The new
/// position is not below the pending entry. A list that is not playing: past the queue the list
/// is stopped (`ScriptList_Stop(this, 1)`), else the entries before the position are removed,
/// the pending entry cleared, the list made idle and (if it was not) prepared again with its
/// play-on-ready mode. A playing list stores the position; a pending entry before it is killed
/// (a script) or stopped (a movie with a handle other than 0), its handle and the pending index
/// cleared, the pause lifted (`SetPaused(this, 0, 1)`) when the paused flag is set and the next
/// entry from the position prepared; with the flag clear, a forced skip starts the transition
/// (done when that returns non-0), then a pending entry advances the list, none stops it.
/// `a1` / `a2` are tracked for the callees as the old body leaves them.
pub fn script_list_skip_2(c: &mut Cpu, this: u32, delta: u32, force: u32, a3: u32) -> R<u32> {
    let position = rd(c, this, NL_SKIP_POS);
    let target = delta.wrapping_add(position);
    if target == position {
        return Ok(rd(c, this, NL_STATE));
    }
    let queue = this.wrapping_add(NL_QUEUE);
    let pending = rd(c, this, NL_NEXT_PENDING);
    let mut target = target;
    if (target as i32) < (pending as i32) {
        target = pending;
    }
    let count = crate::videngine::call_queue_count(c, queue)?;
    if rd(c, this, NL_STATE) != STATE_PLAYING {
        wr(c, this, NL_SKIP_POS, 0);
        if (target as i32) >= (count as i32) {
            call_script_list_stop(c, this, 1, force, a3)?;
            return Ok(rd(c, this, NL_STATE));
        }
        call_script_list_pop_entries(c, this, target, force, a3)?;
        let was = rd(c, this, NL_STATE);
        wr(c, this, NL_NEXT_PENDING, 0xffff_ffff);
        wr(c, this, NL_STATE, 0);
        if was != 0 {
            let mode = rd(c, this, NL_PLAY_ON_READY);
            call_script_list_prepare(c, this, mode, force, a3)?;
        }
        return Ok(rd(c, this, NL_STATE));
    }
    let pending = rd(c, this, NL_NEXT_PENDING);
    wr(c, this, NL_SKIP_POS, target);
    let (mut a1, mut a2) = (pending, force);
    if (pending as i32) > 0 && (pending as i32) < (target as i32) {
        let entry = crate::videngine::call_queue_at(c, queue, pending)?;
        let movie = call_script_list_is_movie_entry(c, entry)?;
        if movie == 0 {
            let engine = rd(c, this, NL_ENGINE);
            let handle = rd(c, entry, ENTRY_HANDLE);
            crate::bxscriptengine::call_kill_process(c, engine, handle)?;
        } else if rd(c, entry, ENTRY_HANDLE) != 0 {
            let engine = rd(c, this, NL_ENGINE);
            call_script_movie_stop(c, engine.wrapping_add(ENGINE_MOVIE), a2, a3)?;
        }
        wr(c, entry, ENTRY_HANDLE, 0xffff_ffff);
        wr(c, this, NL_NEXT_PENDING, 0xffff_ffff);
        if rd(c, this, NL_PAUSED_ON_LOADING) != 0 {
            call_script_list_set_paused(c, this, 0, 1, a3)?;
        }
        let next = call_script_list_prepare_entry(c, this, target, 0, a3)?;
        wr(c, this, NL_NEXT_PENDING, next);
        a1 = target;
        a2 = 0;
    }
    if rd(c, this, NL_PAUSED_ON_LOADING) != 0 {
        return Ok(rd(c, this, NL_STATE));
    }
    let next = if force == 0 {
        rd(c, this, NL_NEXT_PENDING)
    } else {
        if call_script_list_start_transition(c, this, a2, a3)? != 0 {
            return Ok(rd(c, this, NL_STATE));
        }
        rd(c, this, NL_NEXT_PENDING)
    };
    if (next as i32) < 0 {
        call_script_list_stop(c, this, 1, a2, a3)?;
    } else {
        call_script_list_try_advance(c, this, a1, a2, a3)?;
    }
    Ok(rd(c, this, NL_STATE))
}

/// The four empty vtable slots of `cDataManager` (0x2847a8 `OnAttachData`, 0x2847b0
/// `OnDetachData`, 0x2847b8 `OnAttachDataBigFile`, 0x2847c0 `OnDetachDataBigFile`): return at once.
pub fn data_instance_man_nop(_c: &mut Cpu) {}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_data_instance_man_ctor(c: &mut Cpu) {
    adapt(c, e_data_instance_man_ctor)
}

fn e_data_instance_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(data_instance_man_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_data_instance_man_dtor(c: &mut Cpu) {
    adapt(c, e_data_instance_man_dtor)
}

fn e_data_instance_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    data_instance_man_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_data_instance_man_remove_all(c: &mut Cpu) {
    adapt(c, e_data_instance_man_remove_all)
}

fn e_data_instance_man_remove_all(c: &mut Cpu, a: &Args) -> Done {
    data_instance_man_remove_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_data_instance_man_add_big_entries(c: &mut Cpu) {
    adapt(c, e_data_instance_man_add_big_entries)
}

fn e_data_instance_man_add_big_entries(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(data_instance_man_add_big_entries(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_data_instance_man_free_info(c: &mut Cpu) {
    adapt(c, e_data_instance_man_free_info)
}

fn e_data_instance_man_free_info(c: &mut Cpu, a: &Args) -> Done {
    data_instance_man_free_info(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_data_instance_man_alloc_info(c: &mut Cpu) {
    adapt(c, e_data_instance_man_alloc_info)
}

fn e_data_instance_man_alloc_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(data_instance_man_alloc_info(c, a.w(0))))
}

fn a_script_list_ctor(c: &mut Cpu) {
    adapt(c, e_script_list_ctor)
}

fn e_script_list_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_ctor(c, a.w(0))?))
}

fn a_script_list_dtor(c: &mut Cpu) {
    adapt(c, e_script_list_dtor)
}

fn e_script_list_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_list_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_scriptlist_add(c: &mut Cpu) {
    adapt(c, e_scriptlist_add)
}

fn e_scriptlist_add(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_add(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_script_list_get_entry_type(c: &mut Cpu) {
    adapt(c, e_script_list_get_entry_type)
}

fn e_script_list_get_entry_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_entry_type(c, a.w(0), a.w(1))?))
}

fn a_script_list_get_state(c: &mut Cpu) {
    adapt(c, e_script_list_get_state)
}

fn e_script_list_get_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_state(c, a.w(0))?))
}

fn a_script_list_update(c: &mut Cpu) {
    adapt(c, e_script_list_update)
}

fn e_script_list_update(c: &mut Cpu, a: &Args) -> Done {
    script_list_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_script_list_can_skip(c: &mut Cpu) {
    adapt(c, e_script_list_can_skip)
}

fn e_script_list_can_skip(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_can_skip(c, a.w(0))?))
}

fn a_script_list_is_current_skippable(c: &mut Cpu) {
    adapt(c, e_script_list_is_current_skippable)
}

fn e_script_list_is_current_skippable(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_is_current_skippable(c, a.w(0))?))
}

fn a_scriptlist_is_playing_script(c: &mut Cpu) {
    adapt(c, e_scriptlist_is_playing_script)
}

fn e_scriptlist_is_playing_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(scriptlist_is_playing_script(c, a.w(0), a.w(1))?))
}

fn a_script_list_is_paused(c: &mut Cpu) {
    adapt(c, e_script_list_is_paused)
}

fn e_script_list_is_paused(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_is_paused(c, a.w(0))))
}

fn a_script_list_on_seq_start(c: &mut Cpu) {
    adapt(c, e_script_list_on_seq_start)
}

fn e_script_list_on_seq_start(c: &mut Cpu, a: &Args) -> Done {
    script_list_on_seq_start(c, a.w(0), a.w(2))?;
    Ok(Out::VOID)
}

fn a_script_list_on_seq_advance(c: &mut Cpu) {
    adapt(c, e_script_list_on_seq_advance)
}

fn e_script_list_on_seq_advance(c: &mut Cpu, a: &Args) -> Done {
    script_list_on_seq_advance(c, a.w(0), a.w(2))?;
    Ok(Out::VOID)
}

fn a_script_list_on_seq_end(c: &mut Cpu) {
    adapt(c, e_script_list_on_seq_end)
}

fn e_script_list_on_seq_end(c: &mut Cpu, a: &Args) -> Done {
    script_list_on_seq_end(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_script_list_on_seq_stopped(c: &mut Cpu) {
    adapt(c, e_script_list_on_seq_stopped)
}

fn e_script_list_on_seq_stopped(c: &mut Cpu, a: &Args) -> Done {
    script_list_on_seq_stopped(c, a.w(0), a.w(2))?;
    Ok(Out::VOID)
}

// --- List 2 adapters. ---------------------------------------------------------------------------

fn a_script_list_check_next_ready(c: &mut Cpu) {
    adapt(c, e_script_list_check_next_ready)
}

fn e_script_list_check_next_ready(c: &mut Cpu, a: &Args) -> Done {
    script_list_check_next_ready(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_poll_loading(c: &mut Cpu) {
    adapt(c, e_script_list_poll_loading)
}

fn e_script_list_poll_loading(c: &mut Cpu, a: &Args) -> Done {
    script_list_poll_loading(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_is_movie_entry(c: &mut Cpu) {
    adapt(c, e_script_list_is_movie_entry)
}

fn e_script_list_is_movie_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_is_movie_entry(c, a.w(1))))
}

fn a_script_bank_slot_clear(c: &mut Cpu) {
    adapt(c, e_script_bank_slot_clear)
}

fn e_script_bank_slot_clear(c: &mut Cpu, a: &Args) -> Done {
    script_bank_slot_clear(c, a.w(0));
    Ok(Out::VOID)
}

fn a_script_engine_dtor(c: &mut Cpu) {
    adapt(c, e_script_engine_dtor)
}

fn e_script_engine_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_engine_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_script_engine_unload_master(c: &mut Cpu) {
    adapt(c, e_script_engine_unload_master)
}

fn e_script_engine_unload_master(c: &mut Cpu, a: &Args) -> Done {
    script_engine_unload_master(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_movie_stop(c: &mut Cpu) {
    adapt(c, e_script_movie_stop)
}

fn e_script_movie_stop(c: &mut Cpu, a: &Args) -> Done {
    script_movie_stop(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_get_play_status(c: &mut Cpu) {
    adapt(c, e_script_list_get_play_status)
}

fn e_script_list_get_play_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_play_status(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_start(c: &mut Cpu) {
    adapt(c, e_script_list_start)
}

fn e_script_list_start(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_start(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_prepare_entry(c: &mut Cpu) {
    adapt(c, e_script_list_prepare_entry)
}

fn e_script_list_prepare_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_prepare_entry(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_pop_entries(c: &mut Cpu) {
    adapt(c, e_script_list_pop_entries)
}

fn e_script_list_pop_entries(c: &mut Cpu, a: &Args) -> Done {
    script_list_pop_entries(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_data_instance_man_add_data(c: &mut Cpu) {
    adapt(c, e_data_instance_man_add_data)
}

fn e_data_instance_man_add_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(data_instance_man_add_data(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_add_choice(c: &mut Cpu) {
    adapt(c, e_script_list_add_choice)
}

fn e_script_list_add_choice(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_add_choice(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
    )?))
}

fn a_script_list_stop(c: &mut Cpu) {
    adapt(c, e_script_list_stop)
}

fn e_script_list_stop(c: &mut Cpu, a: &Args) -> Done {
    script_list_stop(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_engine_ctor(c: &mut Cpu) {
    adapt(c, e_script_engine_ctor)
}

fn e_script_engine_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_data_instance_man_remove_data(c: &mut Cpu) {
    adapt(c, e_data_instance_man_remove_data)
}

fn e_data_instance_man_remove_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(data_instance_man_remove_data(c, a.w(0), a.w(1))?))
}

fn a_script_list_prepare(c: &mut Cpu) {
    adapt(c, e_script_list_prepare)
}

fn e_script_list_prepare(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_prepare(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_skip_current(c: &mut Cpu) {
    adapt(c, e_script_list_skip_current)
}

fn e_script_list_skip_current(c: &mut Cpu, a: &Args) -> Done {
    script_list_skip_current(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_next_entry(c: &mut Cpu) {
    adapt(c, e_script_list_next_entry)
}

fn e_script_list_next_entry(c: &mut Cpu, a: &Args) -> Done {
    script_list_next_entry(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_engine_load_master(c: &mut Cpu) {
    adapt(c, e_script_engine_load_master)
}

fn e_script_engine_load_master(c: &mut Cpu, a: &Args) -> Done {
    script_engine_load_master(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_get_field_b0(c: &mut Cpu) {
    adapt(c, e_script_list_get_field_b0)
}

fn e_script_list_get_field_b0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_field_b0(c, a.w(0))))
}

fn a_script_list_try_advance(c: &mut Cpu) {
    adapt(c, e_script_list_try_advance)
}

fn e_script_list_try_advance(c: &mut Cpu, a: &Args) -> Done {
    script_list_try_advance(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_add_movie(c: &mut Cpu) {
    adapt(c, e_script_list_add_movie)
}

fn e_script_list_add_movie(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_add_movie(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}

fn a_script_list_take_from(c: &mut Cpu) {
    adapt(c, e_script_list_take_from)
}

fn e_script_list_take_from(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_take_from(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_set_paused_nested(c: &mut Cpu) {
    adapt(c, e_script_list_set_paused_nested)
}

fn e_script_list_set_paused_nested(c: &mut Cpu, a: &Args) -> Done {
    script_list_set_paused_nested(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_get_entry_ext_type(c: &mut Cpu) {
    adapt(c, e_script_list_get_entry_ext_type)
}

fn e_script_list_get_entry_ext_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_entry_ext_type(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_get_entry_script_index(c: &mut Cpu) {
    adapt(c, e_script_list_get_entry_script_index)
}

fn e_script_list_get_entry_script_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_entry_script_index(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_get_entry_script(c: &mut Cpu) {
    adapt(c, e_script_list_get_entry_script)
}

fn e_script_list_get_entry_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_entry_script(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_count(c: &mut Cpu) {
    adapt(c, e_script_list_count)
}

fn e_script_list_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_count(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_is_next_ready(c: &mut Cpu) {
    adapt(c, e_script_list_is_next_ready)
}

fn e_script_list_is_next_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_is_next_ready(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_is_full(c: &mut Cpu) {
    adapt(c, e_script_list_is_full)
}

fn e_script_list_is_full(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_is_full(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_is_playing_movie(c: &mut Cpu) {
    adapt(c, e_script_list_is_playing_movie)
}

fn e_script_list_is_playing_movie(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_is_playing_movie(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_start_transition(c: &mut Cpu) {
    adapt(c, e_script_list_start_transition)
}

fn e_script_list_start_transition(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_start_transition(
        c,
        a.w(0),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_set_paused(c: &mut Cpu) {
    adapt(c, e_script_list_set_paused)
}

fn e_script_list_set_paused(c: &mut Cpu, a: &Args) -> Done {
    script_list_set_paused(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_script_list_get_movie_info(c: &mut Cpu) {
    adapt(c, e_script_list_get_movie_info)
}

fn e_script_list_get_movie_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_get_movie_info(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_script_list_skip_2(c: &mut Cpu) {
    adapt(c, e_script_list_skip_2)
}

fn e_script_list_skip_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_list_skip_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_data_instance_man_nop(c: &mut Cpu) {
    adapt(c, e_data_instance_man_nop)
}

fn e_data_instance_man_nop(c: &mut Cpu, _: &Args) -> Done {
    data_instance_man_nop(c);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptList_GetPlayStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_get_play_status(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276bd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_get_play_status)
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
        let r = script_list_get_play_status(c, x0, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_CanSkip called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_can_skip(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277060;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_can_skip)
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
        let r = script_list_can_skip(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptBankSlot_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_bank_slot_clear(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277f08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_bank_slot_clear)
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
        script_bank_slot_clear(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_engine_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277f20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_engine_ctor)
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
        let r = script_engine_ctor(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_LoadMaster called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_engine_load_master(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_engine_load_master)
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
        let r = script_engine_load_master(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275d10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_ctor)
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
        let r = script_list_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_TakeFrom called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_take_from(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276198;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_take_from)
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
        let r = script_list_take_from(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_Prepare called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_prepare(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276270;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_prepare)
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
        let r = script_list_prepare(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_Skip called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_skip_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002766d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_skip_2)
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
        let r = script_list_skip_2(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_stop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276868;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_stop)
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
        let r = script_list_stop(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_PopEntries called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_pop_entries(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_pop_entries)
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
        let r = script_list_pop_entries(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_PollLoading called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_poll_loading(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277778;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_poll_loading)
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
        let r = script_list_poll_loading(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_TryAdvance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_try_advance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_try_advance)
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
        let r = script_list_try_advance(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_SetPaused called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_set_paused(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277c08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_set_paused)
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
        let r = script_list_set_paused(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_GetMovieInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_get_movie_info(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277de8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_get_movie_info)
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
        let r = script_list_get_movie_info(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_UnloadMaster called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_engine_unload_master(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278308;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_engine_unload_master)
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
        let r = script_engine_unload_master(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_AddData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_add_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275920;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_add_data)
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
        let r = data_instance_man_add_data(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_RemoveData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_remove_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275a20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_remove_data)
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
        let r = data_instance_man_remove_data(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_Start called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276388;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_start)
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
        let r = script_list_start(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_PrepareEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_prepare_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_prepare_entry)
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
        let r = script_list_prepare_entry(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_NextEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_next_entry(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_next_entry)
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
        let r = script_list_next_entry(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275828;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_ctor)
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
        let r = data_instance_man_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002758c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_dtor)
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
        let r = data_instance_man_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_RemoveAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_remove_all(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275b08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_remove_all)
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
        let r = data_instance_man_remove_all(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_AddBigEntries called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_add_big_entries(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275b98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_add_big_entries)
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
        let r = data_instance_man_add_big_entries(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_FreeInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_free_info(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275cd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_free_info)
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
        data_instance_man_free_info(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DataInstanceMan_AllocInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_data_instance_man_alloc_info(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275cf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_data_instance_man_alloc_info)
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
        let info = data_instance_man_alloc_info(c, x0);
        set_ret(c, info);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275d90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_dtor)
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
        let r = script_list_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_Add called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_scriptlist_add(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00275dd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_scriptlist_add)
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
        let r = script_list_add(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_SetPausedNested called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_set_paused_nested(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002766b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_set_paused_nested)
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
        let r = script_list_set_paused_nested(c, x0, x1, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_GetEntryType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_get_entry_type(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_get_entry_type)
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
        let r = script_list_get_entry_type(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_GetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_get_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276b98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_get_state)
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
        let r = script_list_get_state(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276cc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_update)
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
        let r = script_list_update(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_SkipCurrent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_skip_current(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00276f48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_skip_current)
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
        let r = script_list_skip_current(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_IsCurrentSkippable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_is_current_skippable(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002770c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_is_current_skippable)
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
        let r = script_list_is_current_skippable(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_IsNextReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_is_next_ready(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277100;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_is_next_ready)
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
        let r = script_list_is_next_ready(c, x0, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_IsPlayingScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_scriptlist_is_playing_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002771c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_scriptlist_is_playing_script)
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
        let r = scriptlist_is_playing_script(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_IsPaused called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_is_paused(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277298;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_is_paused)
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
        let paused = script_list_is_paused(c, x0);
        set_ret(c, paused);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_GetFieldB0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_get_field_b0(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002772b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_get_field_b0)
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
        let v = script_list_get_field_b0(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_OnSeqStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_on_seq_start(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002772c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_on_seq_start)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_list_on_seq_start(c, x0, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_OnSeqAdvance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_on_seq_advance(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_on_seq_advance)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_list_on_seq_advance(c, x0, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_OnSeqEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_on_seq_end(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002773a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_on_seq_end)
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
        let r = script_list_on_seq_end(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_OnSeqStopped called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_on_seq_stopped(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_on_seq_stopped)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, 0, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_list_on_seq_stopped(c, x0, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_CheckNextReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_check_next_ready(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002776e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_check_next_ready)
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
        let r = script_list_check_next_ready(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_StartTransition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_start_transition(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277980;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_start_transition)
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
        let r = script_list_start_transition(c, x0, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptList_IsMovieEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_list_is_movie_entry(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00277dd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_list_is_movie_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let movie = script_list_is_movie_entry(c, x1);
        set_ret(c, movie);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptMovie_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_movie_stop(
    c: &mut Cpu,
    x0: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283818;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_movie_stop)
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
        let r = script_movie_stop(c, x0, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0027_5828,
        a_data_instance_man_ctor,
        "DataInstanceMan_ctor",
    ),
    (
        0x0027_58c0,
        a_data_instance_man_dtor,
        "DataInstanceMan_dtor",
    ),
    (
        0x0027_5b08,
        a_data_instance_man_remove_all,
        "DataInstanceMan_RemoveAll",
    ),
    (
        0x0027_5b98,
        a_data_instance_man_add_big_entries,
        "DataInstanceMan_AddBigEntries",
    ),
    (
        0x0027_5cd0,
        a_data_instance_man_free_info,
        "DataInstanceMan_FreeInfo",
    ),
    (
        0x0027_5cf8,
        a_data_instance_man_alloc_info,
        "DataInstanceMan_AllocInfo",
    ),
    (0x0027_5d10, a_script_list_ctor, "ScriptList_ctor"),
    (0x0027_5d90, a_script_list_dtor, "ScriptList_dtor"),
    (0x0027_5dd8, a_scriptlist_add, "ScriptList_Add"),
    (
        0x0027_6998,
        a_script_list_get_entry_type,
        "ScriptList_GetEntryType",
    ),
    (0x0027_6b98, a_script_list_get_state, "ScriptList_GetState"),
    (0x0027_6cc8, a_script_list_update, "ScriptList_Update"),
    (0x0027_7060, a_script_list_can_skip, "ScriptList_CanSkip"),
    (
        0x0027_70c0,
        a_script_list_is_current_skippable,
        "ScriptList_IsCurrentSkippable",
    ),
    (
        0x0027_71c8,
        a_scriptlist_is_playing_script,
        "ScriptList_IsPlayingScript",
    ),
    (0x0027_7298, a_script_list_is_paused, "ScriptList_IsPaused"),
    (
        0x0027_72c0,
        a_script_list_on_seq_start,
        "ScriptList_OnSeqStart",
    ),
    (
        0x0027_7310,
        a_script_list_on_seq_advance,
        "ScriptList_OnSeqAdvance",
    ),
    (0x0027_73a0, a_script_list_on_seq_end, "ScriptList_OnSeqEnd"),
    (
        0x0027_7400,
        a_script_list_on_seq_stopped,
        "ScriptList_OnSeqStopped",
    ),
    (
        0x0027_76e0,
        a_script_list_check_next_ready,
        "ScriptList_CheckNextReady",
    ),
    (
        0x0027_7778,
        a_script_list_poll_loading,
        "ScriptList_PollLoading",
    ),
    (
        0x0027_7dd8,
        a_script_list_is_movie_entry,
        "ScriptList_IsMovieEntry",
    ),
    (
        0x0027_7f08,
        a_script_bank_slot_clear,
        "ScriptBankSlot_Clear",
    ),
    (0x0027_80b8, a_script_engine_dtor, "ScriptEngine_dtor"),
    (
        0x0027_8308,
        a_script_engine_unload_master,
        "ScriptEngine_UnloadMaster",
    ),
    (0x0028_3818, a_script_movie_stop, "ScriptMovie_Stop"),
    (
        0x0027_6bd8,
        a_script_list_get_play_status,
        "ScriptList_GetPlayStatus",
    ),
    (0x0027_6388, a_script_list_start, "ScriptList_Start"),
    (
        0x0027_7450,
        a_script_list_prepare_entry,
        "ScriptList_PrepareEntry",
    ),
    (
        0x0027_7598,
        a_script_list_pop_entries,
        "ScriptList_PopEntries",
    ),
    (
        0x0027_5920,
        a_data_instance_man_add_data,
        "DataInstanceMan_AddData",
    ),
    (
        0x0027_5ed0,
        a_script_list_add_choice,
        "ScriptList_AddChoice",
    ),
    (0x0027_6868, a_script_list_stop, "ScriptList_Stop"),
    (0x0027_7f20, a_script_engine_ctor, "ScriptEngine_ctor"),
    (
        0x0027_5a20,
        a_data_instance_man_remove_data,
        "DataInstanceMan_RemoveData",
    ),
    (0x0027_6270, a_script_list_prepare, "ScriptList_Prepare"),
    (
        0x0027_6f48,
        a_script_list_skip_current,
        "ScriptList_SkipCurrent",
    ),
    (
        0x0027_7838,
        a_script_list_next_entry,
        "ScriptList_NextEntry",
    ),
    (
        0x0027_8210,
        a_script_engine_load_master,
        "ScriptEngine_LoadMaster",
    ),
    (
        0x0027_72b8,
        a_script_list_get_field_b0,
        "ScriptList_GetFieldB0",
    ),
    (
        0x0027_7800,
        a_script_list_try_advance,
        "ScriptList_TryAdvance",
    ),
    (0x0027_6048, a_script_list_add_movie, "ScriptList_AddMovie"),
    (0x0027_6198, a_script_list_take_from, "ScriptList_TakeFrom"),
    (
        0x0027_66b0,
        a_script_list_set_paused_nested,
        "ScriptList_SetPausedNested",
    ),
    (
        0x0027_6a08,
        a_script_list_get_entry_ext_type,
        "ScriptList_GetEntryExtType",
    ),
    (
        0x0027_6a78,
        a_script_list_get_entry_script_index,
        "ScriptList_GetEntryScriptIndex",
    ),
    (
        0x0027_6b08,
        a_script_list_get_entry_script,
        "ScriptList_GetEntryScript",
    ),
    (0x0027_6ca8, a_script_list_count, "ScriptList_Count"),
    (
        0x0027_7100,
        a_script_list_is_next_ready,
        "ScriptList_IsNextReady",
    ),
    (0x0027_71a8, a_script_list_is_full, "ScriptList_IsFull"),
    (
        0x0027_7248,
        a_script_list_is_playing_movie,
        "ScriptList_IsPlayingMovie",
    ),
    (
        0x0027_7980,
        a_script_list_start_transition,
        "ScriptList_StartTransition",
    ),
    (
        0x0027_7c08,
        a_script_list_set_paused,
        "ScriptList_SetPaused",
    ),
    (
        0x0027_7de8,
        a_script_list_get_movie_info,
        "ScriptList_GetMovieInfo",
    ),
    (0x0027_66d0, a_script_list_skip_2, "ScriptList_Skip"),
    (
        0x0028_47a8,
        a_data_instance_man_nop,
        "DataInstanceMan_OnDataAdded",
    ),
    (
        0x0028_47b0,
        a_data_instance_man_nop,
        "DataInstanceMan_OnDataRemoved",
    ),
    (0x0028_47b8, a_data_instance_man_nop, "DataInstanceMan_v04"),
    (0x0028_47c0, a_data_instance_man_nop, "DataInstanceMan_v05"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, maybe_stale};
    use ssx3_game_base::inseq_state::{NODE_PLAYER, ScriptMainNode};
    use ssx3_game_base::script_engine::{DataManager, ScriptBankInfo, ScriptEngine, VidEngine};

    const SEEDS: u32 = 300;
    /// The offsets the fixtures write raw (the typed side reads them through the accessors):
    /// `cDataManager`'s count, heap and free list head; the player's `mLoopScript`; the engine's
    /// master table header and debug block; the video engine's player, playing flag and
    /// cut-scene mode to restore.
    const DM_COUNT: u32 = 0x0;
    const DM_HEAP: u32 = 0x4;
    const DM_FREE: u32 = 0x8;
    const OBJ_FLAG: u32 = 0x1c;
    const SE_MASTER_HDR: u32 = 0x52c;
    const SE_MASTER_DEBUG: u32 = 0x534;
    const MOVIE_PLAYER: u32 = 0x0;
    const MOVIE_SOUND_ON: u32 = 0x4;
    const MOVIE_FORCED: u32 = 0x14;
    const ENGINE_MOVIE_PLAYING: u32 = 0x504;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fake callees (the real bodies run when it is off), their call counter,
    /// the bits the boolean callees answer from (by call index), the count the queue reports and
    /// the number of members `BIG_locateentryz` finds.
    const GATE: u32 = DATA + 0x5000;
    const COUNTER: u32 = DATA + 0x5004;
    const BITS: u32 = DATA + 0x5008;
    const QUEUE_COUNT_WORD: u32 = DATA + 0x500c;
    const BIG_ENTRIES: u32 = DATA + 0x5010;
    const MAGIC: u32 = 0x5d06_0003;
    /// The manager or the list (0xd0 bytes), the manager's record heap, the queue entries
    /// (0x20 apart), the processes (0x40), the script data records (0x20), the transition
    /// manager, the app and its game, the script object, the vtable, the BIG archive, the
    /// previous record of a chain, the records `AllocInfo` hands out (0x20 apart) and the
    /// memory the other fakes point at.
    const THIS: u32 = DATA + 0x100;
    const HEAP: u32 = DATA + 0x1100;
    const ENTRIES: u32 = DATA + 0x400;
    const PROCS: u32 = DATA + 0x600;
    /// The process's play state (`cScriptPlayerMain::mPlayState`), where the fixtures write it.
    const PROC_STATE: u32 = 0x20;
    const INFOS: u32 = DATA + 0x700;
    const TM: u32 = DATA + 0x800;
    const APP: u32 = DATA + 0x840;
    const GAME: u32 = DATA + 0x880;
    const ENGINE: u32 = DATA + 0x900;
    const OBJ: u32 = DATA + 0x1800;
    const VTABLE: u32 = DATA + 0x1400;
    const BIG: u32 = DATA + 0x2000;
    const PREV: u32 = DATA + 0x2f00;
    const NODES: u32 = DATA + 0x3000;
    const SCRATCH: u32 = DATA + 0x10000;

    // --- List 2: the addresses of its fixtures (all clear of the ones above). ------------------

    /// While set, `ScriptEngine_GetProcessState` answers every state (1 loading too).
    const WIDE_STATES: u32 = DATA + 0x5020;
    /// While set, `ScriptEngine_GetProcessState` answers the states a pause acts on (3 to 5) and others.
    const WIDE_PAUSE: u32 = DATA + 0x5024;
    /// Where the entries handed to `ScriptCmdQueue_Push` are recorded (0x20 each, by call index).
    const PUSHED: u32 = DATA + 0x5200;
    /// `f14` / `f15` at each `cTransitionMan_Start` (the out time and the spare float argument:
    /// the call log compares `f12` / `f13` only).
    const TRANSITION_FLOATS: u32 = DATA + 0x5100;
    /// The source list of `TakeFrom` and the video key of `GetMovieInfo`.
    const SRC: u32 = DATA + 0x7000;
    const KEY: u32 = DATA + 0x7200;
    /// The script engine under construction / destruction, the master table header (the count,
    /// then 0xc-byte entries) and the debug file; the master file names.
    const ENG: u32 = DATA + 0x20000;
    const HDR: u32 = DATA + 0x21000;
    const DBG: u32 = DATA + 0x22000;
    const NAME1: u32 = 0x1111_1110;
    const NAME2: u32 = 0x2222_2220;
    /// The vtables the typed bodies call through: the audio system (slot 4), the audio object
    /// (slot 40), the HUD state (slot 24), the script engine of the lists (slot 6), a view (slot 1).
    const VT_AUDIO: u32 = DATA + 0x24000;
    const AUDIO_OBJ: u32 = DATA + 0x25000;
    const VT_AUDIO_OBJ: u32 = DATA + 0x26000;
    const HUD: u32 = DATA + 0x27000;
    const VT_HUD: u32 = DATA + 0x27800;
    const VT_ENGINE: u32 = DATA + 0x28000;
    const VT_VIEW: u32 = DATA + 0x29000;
    /// The video records (0x20 each), the movie object, the UI and cut-scene manager of the game
    /// and the audio system instance.
    const VIDEOS: u32 = DATA + 0x2a000;
    const MOVIE: u32 = DATA + 0x2b000;
    const UI_OBJ: u32 = DATA + 0x2c000;
    const CUT: u32 = DATA + 0x2d000;
    const AUDIO: u32 = DATA + 0x40000;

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
    /// others are zero (the old bodies pass entry registers on to their callees, which the call
    /// log compares).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d06_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers, from the call index, the target and the callee's real
    /// arguments only: the queue its count and the entries (by index), the boolean callees a bit
    /// of the script, the engine a process (in state 4 or not), `GetInfo` a record (named or
    /// not), `BIG_locateentryz` the members of the archive (their offset and, with `t0`, the size),
    /// the loader poll and the list start the state they leave (2 and 3); everything else a hash.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let bit = (c.bus.read32(BITS) >> (n % 32)) & 1;
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64) as u32;
        let (a0, a1, a2, a3) = (
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            c.g[A2][0] as u32,
            c.g[A3][0] as u32,
        );
        // The entry a push is handed is recorded (outside the stack), and a pop fills its buffer
        // from the call index, so the entries that travel from one queue to the other are compared.
        if addr == QUEUE_PUSH {
            let at = PUSHED + 0x20 * (n % 8);
            for w in 0..7u32 {
                let v = c.bus.read32(a1.wrapping_add(4 * w));
                c.bus.write32(at + 4 * w, v);
            }
        }
        if addr == TRANSITION_START {
            let at = TRANSITION_FLOATS + 8 * (n % 8);
            c.bus.write32(at, c.f[14]);
            c.bus.write32(at + 4, c.f[15]);
        }
        if addr == QUEUE_POP && a1 != 0 {
            for w in 0..7u32 {
                c.bus
                    .write32(a1.wrapping_add(4 * w), h.rotate_left(5 * w) ^ w);
            }
        }
        let v0 = match addr {
            ENGINE_GET_PROCESS_STATE if c.bus.read32(WIDE_PAUSE) != 0 => {
                [3, 4, 5, 2, 0, 5, 1][(h >> 9) as usize % 7]
            }
            QUEUE_POP => (bit != 0 && n < 12) as u32,
            ENGINE_GET_PROCESS_STATE if c.bus.read32(WIDE_STATES) != 0 => {
                [1, 2, 0, 1, 3, 1][(h >> 9) as usize % 6]
            }
            QUEUE_IS_EMPTY | MOVIE_OPEN => bit,
            LIST_GET_MOVIE_INFO => VIDEOS + 0x20 * ((h >> 5) & 1),
            AUDIO_GET_INSTANCE => AUDIO,
            UI_FIND_STATE => {
                if bit != 0 {
                    HUD
                } else {
                    0
                }
            }
            SPAWN_SCRIPT | SPAWN_CHOSEN_SCRIPT | FIND_SCRIPT_INDEX => {
                ((h >> 11) & 7).wrapping_sub(3)
            }
            MAKE_TRANSITION => {
                if (h >> 13) & 1 == 0 {
                    0
                } else {
                    SCRATCH + (h & 0xfff0)
                }
            }
            FILE_LOAD => {
                if a0 == NAME1 {
                    HDR
                } else if bit != 0 {
                    DBG
                } else {
                    0
                }
            }
            QUEUE_AT => ENTRIES + 0x20 * (a1 & 3),
            QUEUE_COUNT => c.bus.read32(QUEUE_COUNT_WORD),
            QUEUE_IS_FULL
            | LIST_IS_MOVIE_ENTRY
            | LIST_IS_PLAYING_SCRIPT
            | ENGINE_IS_PROCESS_FINISHED
            | MOVIE_GET_ID
            | BIG_SIZEOF_HEADER => bit,
            ENGINE_GET_PROCESS_IN_SEQ => PROCS + 0x40 * ((h >> 7) & 1),
            ENGINE_GET_PROCESS_STATE => [2, 0, 2, 3][((h >> 9) & 3) as usize],
            SCRIPT_DATA_GET_INFO => INFOS + 0x20 * ((h >> 5) & 1),
            IN_SEQ_REMAINING_STEPS => (h >> 3) & 7,
            GET_TRANSITION_MAN => TM,
            LIST_PREPARE_ENTRY => ((h >> 11) & 7).wrapping_sub(3),
            INSTANCE_ALLOC_INFO | INSTANCE_ADD_BIG_ENTRIES => NODES + 0x20 * (n % 16),
            BIG_LOCATE_ENTRY => {
                if a2 < c.bus.read32(BIG_ENTRIES) {
                    c.bus.write32(a3, 0x100 * (a2 + 1));
                    let size_at = c.g[T0][0] as u32;
                    if size_at != 0 {
                        c.bus.write32(size_at, 0x10 * (a2 + 1));
                    }
                    SCRATCH + 0x100 * (a2 + 1)
                } else {
                    0
                }
            }
            LIST_POLL_LOADING => {
                c.bus.write32(a0 + NL_STATE, STATE_READY);
                0
            }
            LIST_START => {
                c.bus.write32(a0 + NL_STATE, STATE_PLAYING);
                0
            }
            _ => SCRATCH + (h & 0xfff0),
        };
        c.g[V0][0] = sx(v0);
        c.f[0] = h;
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
            }
        };
    }

    gate_fakes! {
        (fk_queue_ctor, PV_QUEUE_CTOR, QUEUE_CTOR, ssx3_ee::s07::OVERRIDE_00283C30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_queue_clear, PV_QUEUE_CLEAR, QUEUE_CLEAR, ssx3_ee::s07::OVERRIDE_00283C20, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_queue_is_full, PV_QUEUE_IS_FULL, QUEUE_IS_FULL, ssx3_ee::s07::OVERRIDE_00283C58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_queue_push, PV_QUEUE_PUSH, QUEUE_PUSH, ssx3_ee::s07::OVERRIDE_00283C80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_queue_count, PV_QUEUE_COUNT, QUEUE_COUNT, ssx3_ee::s07::OVERRIDE_00283D28, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_queue_at, PV_QUEUE_AT, QUEUE_AT, ssx3_ee::s07::OVERRIDE_00283D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_get_process_in_seq, PV_ENGINE_GET_PROCESS_IN_SEQ, ENGINE_GET_PROCESS_IN_SEQ, ssx3_ee::s07::OVERRIDE_00282BF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_get_process_state, PV_ENGINE_GET_PROCESS_STATE, ENGINE_GET_PROCESS_STATE, ssx3_ee::s07::OVERRIDE_00282798, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_resume_process, PV_ENGINE_RESUME_PROCESS, ENGINE_RESUME_PROCESS, ssx3_ee::s07::OVERRIDE_00282720, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_pause_process, PV_ENGINE_PAUSE_PROCESS, ENGINE_PAUSE_PROCESS, ssx3_ee::s07::OVERRIDE_002826D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_engine_is_process_finished, PV_ENGINE_IS_PROCESS_FINISHED, ENGINE_IS_PROCESS_FINISHED, ssx3_ee::s07::OVERRIDE_00282838, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_movie_start, PV_MOVIE_START, MOVIE_START, ssx3_ee::s07::OVERRIDE_002839A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_movie_get_id, PV_MOVIE_GET_ID, MOVIE_GET_ID, ssx3_ee::s07::OVERRIDE_00283BB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_start_transition, PV_LIST_START_TRANSITION, LIST_START_TRANSITION, ssx3_ee::s07::OVERRIDE_00277980, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_try_advance, PV_LIST_TRY_ADVANCE, LIST_TRY_ADVANCE, ssx3_ee::s07::OVERRIDE_00277800, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_next_entry, PV_LIST_NEXT_ENTRY, LIST_NEXT_ENTRY, ssx3_ee::s07::OVERRIDE_00277838, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_set_paused, PV_LIST_SET_PAUSED, LIST_SET_PAUSED, ssx3_ee::s07::OVERRIDE_00277C08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_start, PV_LIST_START, LIST_START, ssx3_ee::s07::OVERRIDE_00276388, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_prepare_entry, PV_LIST_PREPARE_ENTRY, LIST_PREPARE_ENTRY, ssx3_ee::s07::OVERRIDE_00277450, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_check_next_ready, PV_LIST_CHECK_NEXT_READY, LIST_CHECK_NEXT_READY, ssx3_ee::s07::OVERRIDE_002776E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_poll_loading, PV_LIST_POLL_LOADING, LIST_POLL_LOADING, ssx3_ee::s07::OVERRIDE_00277778, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_is_movie_entry, PV_LIST_IS_MOVIE_ENTRY, LIST_IS_MOVIE_ENTRY, ssx3_ee::s07::OVERRIDE_00277DD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_is_playing_script, PV_LIST_IS_PLAYING_SCRIPT, LIST_IS_PLAYING_SCRIPT, ssx3_ee::s07::OVERRIDE_002771C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_stop, PV_LIST_STOP, LIST_STOP, ssx3_ee::s07::OVERRIDE_00276868, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_script_data_get_info, PV_SCRIPT_DATA_GET_INFO, SCRIPT_DATA_GET_INFO, ssx3_ee::s07::OVERRIDE_0027C070, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_in_seq_remaining_steps, PV_IN_SEQ_REMAINING_STEPS, IN_SEQ_REMAINING_STEPS, ssx3_ee::s07::OVERRIDE_00274D08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_instance_remove_data, PV_INSTANCE_REMOVE_DATA, INSTANCE_REMOVE_DATA, ssx3_ee::s07::OVERRIDE_00275A20, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_instance_free_info, PV_INSTANCE_FREE_INFO, INSTANCE_FREE_INFO, ssx3_ee::s07::OVERRIDE_00275CD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_instance_alloc_info, PV_INSTANCE_ALLOC_INFO, INSTANCE_ALLOC_INFO, ssx3_ee::s07::OVERRIDE_00275CF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_instance_add_big_entries, PV_INSTANCE_ADD_BIG_ENTRIES, INSTANCE_ADD_BIG_ENTRIES, ssx3_ee::s07::OVERRIDE_00275B98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_operator_new_named, PV_OPERATOR_NEW_NAMED, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_mem_free, PV_MEM_FREE, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_operator_delete, PV_OPERATOR_DELETE, OPERATOR_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_message_center_message, PV_MESSAGE_CENTER_MESSAGE, MESSAGE_CENTER_MESSAGE, ssx3_ee::s09::OVERRIDE_002EF378, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_transition_stop, PV_TRANSITION_STOP, TRANSITION_STOP, ssx3_ee::s09::OVERRIDE_002E4578, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_transition_man, PV_GET_TRANSITION_MAN, GET_TRANSITION_MAN, ssx3_ee::s06::OVERRIDE_00230698, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_big_locate_entry, PV_BIG_LOCATE_ENTRY, BIG_LOCATE_ENTRY, ssx3_ee::s14::OVERRIDE_003E2768, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_big_sizeof_header, PV_BIG_SIZEOF_HEADER, BIG_SIZEOF_HEADER, ssx3_ee::s14::OVERRIDE_003E2580, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_queue_is_empty, PV2_QUEUE_IS_EMPTY, QUEUE_IS_EMPTY, ssx3_ee::s07::OVERRIDE_00283DA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_queue_pop, PV2_QUEUE_POP, QUEUE_POP, ssx3_ee::s07::OVERRIDE_00283DC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_engine_kill_process, PV2_ENGINE_KILL_PROCESS, ENGINE_KILL_PROCESS, ssx3_ee::s07::OVERRIDE_00282540, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_list_get_movie_info, PV2_LIST_GET_MOVIE_INFO, LIST_GET_MOVIE_INFO, ssx3_ee::s07::OVERRIDE_00277DE8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_audio_get_instance, PV2_AUDIO_GET_INSTANCE, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_movie_stop, PV2_MOVIE_STOP, MOVIE_STOP, ssx3_ee::s07::OVERRIDE_00283818, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_vid_player_dtor, PV2_VID_PLAYER_DTOR, VID_PLAYER_DTOR, ssx3_ee::s06::OVERRIDE_00253418, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_audio_resume_sfx, PV2_AUDIO_RESUME_SFX, AUDIO_RESUME_SFX, ssx3_ee::s08::OVERRIDE_0029CE70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_cutscene_force_on, PV2_CUTSCENE_FORCE_ON, CUTSCENE_FORCE_ON, ssx3_ee::s09::OVERRIDE_002EA860, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_cutscene_force_off, PV2_CUTSCENE_FORCE_OFF, CUTSCENE_FORCE_OFF, ssx3_ee::s09::OVERRIDE_002EA820, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_cutscene_start_in, PV2_CUTSCENE_START_IN, CUTSCENE_START_IN, ssx3_ee::s09::OVERRIDE_002EA6B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_cutscene_start_out, PV2_CUTSCENE_START_OUT, CUTSCENE_START_OUT, ssx3_ee::s09::OVERRIDE_002EA780, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_str_hash, PV2_STR_HASH, STR_HASH, ssx3_ee::s10::OVERRIDE_00317670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_ui_find_state, PV2_UI_FIND_STATE, UI_FIND_STATE, ssx3_ee::s13::OVERRIDE_0039F9D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_play_script_instance, PV2_PLAY_SCRIPT_INSTANCE, PLAY_SCRIPT_INSTANCE, ssx3_ee::s07::OVERRIDE_00279720, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_make_transition, PV2_MAKE_TRANSITION, MAKE_TRANSITION, ssx3_ee::s07::OVERRIDE_0027A4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_transition_start, PV2_TRANSITION_START, TRANSITION_START, ssx3_ee::s09::OVERRIDE_002E4370, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_transition_screen_grab, PV2_TRANSITION_SCREEN_GRAB, TRANSITION_SCREEN_GRAB, ssx3_ee::s09::OVERRIDE_002E4540, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_transition_time_left, PV2_TRANSITION_TIME_LEFT, TRANSITION_TIME_LEFT, ssx3_ee::s09::OVERRIDE_002E4678, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_movie_update, PV2_MOVIE_UPDATE, MOVIE_UPDATE, ssx3_ee::s07::OVERRIDE_00283AA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_movie_open, PV2_MOVIE_OPEN, MOVIE_OPEN, ssx3_ee::s07::OVERRIDE_002838E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_spawn_script, PV2_SPAWN_SCRIPT, SPAWN_SCRIPT, ssx3_ee::s07::OVERRIDE_002795D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_spawn_chosen_script, PV2_SPAWN_CHOSEN_SCRIPT, SPAWN_CHOSEN_SCRIPT, ssx3_ee::s07::OVERRIDE_00279528, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_find_script_index, PV2_FIND_SCRIPT_INDEX, FIND_SCRIPT_INDEX, ssx3_ee::s07::OVERRIDE_002797A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_script_db_ctor, PV2_SCRIPT_DB_CTOR, SCRIPT_DB_CTOR, ssx3_ee::s07::OVERRIDE_00281E80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_movie_ctor, PV2_MOVIE_CTOR, MOVIE_CTOR, ssx3_ee::s07::OVERRIDE_00283798, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_instance_ctor, PV2_INSTANCE_CTOR, INSTANCE_CTOR, ssx3_ee::s07::OVERRIDE_00275828, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_view_ctor, PV2_VIEW_CTOR, VIEW_CTOR, ssx3_ee::s07::OVERRIDE_00281018, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_dummy_ctor, PV2_DUMMY_CTOR, DUMMY_CTOR, ssx3_ee::s07::OVERRIDE_0027BFD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_audio_obj_ctor, PV2_AUDIO_OBJ_CTOR, AUDIO_OBJ_CTOR, ssx3_ee::s07::OVERRIDE_002805B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_anim_bank_ctor, PV2_ANIM_BANK_CTOR, ANIM_BANK_CTOR, ssx3_ee::s07::OVERRIDE_002753B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_sound_bank_ctor, PV2_SOUND_BANK_CTOR, SOUND_BANK_CTOR, ssx3_ee::s07::OVERRIDE_00283450, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_bank_slot_clear, PV2_BANK_SLOT_CLEAR, BANK_SLOT_CLEAR, ssx3_ee::s07::OVERRIDE_00277F08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_view_set_index, PV2_VIEW_SET_INDEX, VIEW_SET_INDEX, ssx3_ee::s07::OVERRIDE_00281160, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_file_load, PV2_FILE_LOAD, FILE_LOAD, ssx3_ee::s14::OVERRIDE_003E1908, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_create_script_db, PV2_CREATE_SCRIPT_DB, CREATE_SCRIPT_DB, ssx3_ee::s07::OVERRIDE_00281F30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_destroy_script_db, PV2_DESTROY_SCRIPT_DB, DESTROY_SCRIPT_DB, ssx3_ee::s07::OVERRIDE_00282020, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_memory_free, PV2_MEMORY_FREE, MEMORY_FREE, ssx3_ee::s06::OVERRIDE_002523A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_sound_bank_dtor, PV2_SOUND_BANK_DTOR, SOUND_BANK_DTOR, ssx3_ee::s07::OVERRIDE_00283518, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_anim_bank_dtor, PV2_ANIM_BANK_DTOR, ANIM_BANK_DTOR, ssx3_ee::s07::OVERRIDE_00275498, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_object_dtor, PV2_OBJECT_DTOR, OBJECT_DTOR, ssx3_ee::s07::OVERRIDE_00283228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_instance_dtor, PV2_INSTANCE_DTOR, INSTANCE_DTOR, ssx3_ee::s07::OVERRIDE_002758C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_movie_dtor, PV2_MOVIE_DTOR, MOVIE_DTOR, ssx3_ee::s07::OVERRIDE_002837C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_script_db_dtor, PV2_SCRIPT_DB_DTOR, SCRIPT_DB_DTOR, ssx3_ee::s07::OVERRIDE_00281ED8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_unload_master, PV2_UNLOAD_MASTER, UNLOAD_MASTER, ssx3_ee::s07::OVERRIDE_00278308, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_list_pop_entries, PV2_LIST_POP_ENTRIES, LIST_POP_ENTRIES, ssx3_ee::s07::OVERRIDE_00277598, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_list_prepare, PV3_LIST_PREPARE, LIST_PREPARE, ssx3_ee::s07::OVERRIDE_00276270, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_process_script_id, PV3_PROCESS_SCRIPT_ID, PROCESS_SCRIPT_ID, ssx3_ee::s07::OVERRIDE_002827F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_movie_set_paused, PV3_MOVIE_SET_PAUSED, MOVIE_SET_PAUSED, ssx3_ee::s07::OVERRIDE_00283B78, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_cutscene_set_paused, PV3_CUTSCENE_SET_PAUSED, CUTSCENE_SET_PAUSED, ssx3_ee::s09::OVERRIDE_002EA8B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_transition_set_paused, PV3_TRANSITION_SET_PAUSED, TRANSITION_SET_PAUSED, ssx3_ee::s09::OVERRIDE_002E4638, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_transition_start_out, PV3_TRANSITION_START_OUT, TRANSITION_START_OUT, ssx3_ee::s09::OVERRIDE_002E44F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_be_get_instance, PV3_BE_GET_INSTANCE, BE_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_be_get_interface, PV3_BE_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The world the fakes answer from, and the gate: random bits for the boolean callees, a
    /// queue count (empty, small, negative), BIG members (none to three), entries (script and
    /// video categories, any control bits, negative or plain handles), processes (ending or not),
    /// script data records (named or not, steps around the remaining counts), the transition
    /// manager (playing or not) and the app globals.
    fn base(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        let bits = r.next_u32();
        put32(c, BITS, bits);
        let count = pick(r, &[0, 1, 2, 5, 0xffff_ffff]);
        put32(c, QUEUE_COUNT_WORD, count);
        let members = pick(r, &[0, 1, 2, 3]);
        put32(c, BIG_ENTRIES, members);
        for e in 0..4u32 {
            let at = ENTRIES + 0x20 * e;
            for w in 0..8u32 {
                let v = r.next_u32();
                put32(c, at + 4 * w, v);
            }
            let category = pick(r, &[0, 5, 27, 28, 29, 40, 0xffff_ffff]);
            put32(c, at, category);
            let any = r.next_u32();
            let handle = pick(r, &[0xffff_ffff, 0, 5, any]);
            put32(c, at + ENTRY_HANDLE, handle);
        }
        for p in 0..2u32 {
            let state = pick(r, &[4, 4, 1, 0]);
            put32(c, PROCS + 0x40 * p + PROC_STATE, state);
        }
        for i in 0..2u32 {
            let at = INFOS + 0x20 * i;
            let named = pick(r, &[0, 0, 1, 0xff]);
            c.bus.write8(at + INFO_NAMED, named as u8);
            let steps = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 0x8000, 0xffff]);
            c.bus.write16(at + INFO_STEPS, steps as u16);
        }
        let playing = pick(r, &[0, 1]);
        put32(c, TM + TM_PLAYING, playing);
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, ENGINE_GLOBAL, ENGINE);
    }

    /// Half the seeds: one of the two processes `GetProcessInSeq` answers is a typed pool node
    /// (stale block). Their nodes (0x58 bytes, 0x40 apart) overlap, so never both.
    fn proc_stale(c: &mut Cpu, r: &mut Rng) {
        match r.next_u32() % 4 {
            2 => adopt_stale::<ScriptMainNode>(c, PROCS - NODE_PLAYER),
            3 => adopt_stale::<ScriptMainNode>(c, PROCS + 0x40 - NODE_PLAYER),
            _ => {}
        }
    }

    /// A script list with random words in it and the engine word set.
    fn list(c: &mut Cpu, r: &mut Rng) {
        for w in 0..0x34u32 {
            let v = r.next_u32();
            put32(c, THIS + 4 * w, v);
        }
        put32(c, THIS + NL_ENGINE, ENGINE);
    }

    /// The manager: random words, the heap and a vtable whose `OnAttachData` slot is
    /// `{ delta, FAKE }`.
    fn manager(c: &mut Cpu, r: &mut Rng) {
        for w in 0..4u32 {
            let v = r.next_u32();
            put32(c, THIS + 4 * w, v);
        }
        for w in 0..0x60u32 {
            let v = r.next_u32();
            put32(c, HEAP + 4 * w, v);
        }
        put32(c, THIS + DM_HEAP, HEAP);
        put32(c, THIS + DM_VTABLE, VTABLE);
        let delta = pick(r, &[0, 8, 0xfff8, 0x20]);
        c.bus.write16(VTABLE + 0x10, delta as u16);
        put32(c, VTABLE + 0x14, fakes::FAKE);
    }

    // --- List 2: fixtures. -----------------------------------------------------------------------

    /// What the typed bodies of list 2 read through the game: video records (the skip / end
    /// music events negative or not), the audio system, the HUD state, the engine's
    /// `ForcePlayUpdate` slot, the game's UI and cut-scene manager, the `1/60` constants and the
    /// master table file names. Every vtable slot is `{ delta, FAKE }`.
    fn world2(c: &mut Cpu, r: &mut Rng) {
        for i in 0..2u32 {
            let at = VIDEOS + 0x20 * i;
            let name = r.next_u32();
            let skip = pick(r, &[0xffff_ffff, 0, 5]);
            let end = pick(r, &[0xffff_ffff, 1, 7]);
            put32(c, at, name);
            put32(c, at + VIDEO_MUSIC_SKIP, skip);
            put32(c, at + VIDEO_MUSIC_END, end);
        }
        for slot in [
            VT_AUDIO + 0x20,
            VT_AUDIO_OBJ + 0x140,
            VT_HUD + 0xc0,
            VT_ENGINE + 0x30,
            VT_VIEW + 0x8,
        ] {
            let delta = pick(r, &[0, 8, 0xfff8, 0x20]);
            c.bus.write16(slot, delta as u16);
            put32(c, slot + 4, fakes::FAKE);
        }
        // The vtable pointers.
        put32(c, AUDIO + AUDIO_VTABLE, VT_AUDIO);
        put32(c, AUDIO_OBJ + AUDIO_OBJ_VTABLE, VT_AUDIO_OBJ);
        put32(c, HUD + HUD_VTABLE, VT_HUD);
        put32(c, ENGINE + ENGINE_VTABLE, VT_ENGINE);
        put32(c, GAME + GAME_UI, UI_OBJ);
        put32(c, GAME + GAME_CUTSCENE, CUT);
        put32(c, crate::difftest::GAME_GP - 0x4804, 0x3c88_8889);
        put32(c, crate::difftest::GAME_GP - 0x4800, 0x3c88_8889);
        put32(c, crate::difftest::GAME_GP + 0x3a4, NAME1);
        put32(c, crate::difftest::GAME_GP + 0x3a8, NAME2);
        put32(c, AUDIO_OBJECT_PTR, AUDIO_OBJ);
    }

    /// The script data records (`GetInfo` answers two): the transition type (a cross fade, others,
    /// negative), the colour and the in / hold / out frames (none, small, the 60 Hz second,
    /// negative).
    fn info_fields(c: &mut Cpu, r: &mut Rng) {
        for i in 0..2u32 {
            let at = INFOS + 0x20 * i;
            let kind = pick(r, &[7, 7, 0, 3, 0x87]);
            c.bus.write8(at + INFO_TRANS_TYPE, kind as u8);
            let colour = r.next_u32();
            c.bus.write8(at + INFO_TRANS_COLOUR, colour as u8);
            for off in [INFO_TRANS_IN, INFO_TRANS_HOLD, INFO_TRANS_OUT] {
                let frames = pick(r, &[0, 0, 1, 5, 60, 0xffff, 0x8000]);
                c.bus.write16(at + off, frames as u16);
            }
        }
    }

    /// A script engine with random words everywhere.
    fn engine(c: &mut Cpu, r: &mut Rng) {
        for w in 0..0x2c0u32 {
            let v = r.next_u32();
            put32(c, ENG + 4 * w, v);
        }
    }

    /// `args` with random `a1`..`a3` (the callers' leftovers the old bodies pass on).
    fn args_rand(c: &mut Cpu, r: &mut Rng, first: u32) {
        let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
        args(c, &[first, a1, a2, a3]);
    }

    // --- The data manager. ----------------------------------------------------------------------

    /// Counts of none, one, a few, sixteen, negative and the minimum; any memory flags.
    #[test]
    fn data_instance_man_ctor_boundary() {
        store_v0!(t, a_data_instance_man_ctor);
        run(t, 0x0027_5828, SEEDS, &|c, r, _| {
            base(c, r);
            manager(c, r);
            let flags = r.next_u32();
            let count = pick(r, &[0, 1, 3, 0x10, 0xffff_ffff, 0x8000_0000]);
            args(c, &[THIS, flags, count]);
        });
    }

    /// With and without a heap; flags with bit 0 clear and set (and others).
    #[test]
    fn data_instance_man_dtor_boundary() {
        run(a_data_instance_man_dtor, 0x0027_58c0, SEEDS, &|c, r, _| {
            base(c, r);
            manager(c, r);
            let heap = pick(r, &[0, HEAP]);
            put32(c, THIS + DM_HEAP, heap);
            let flags = pick(r, &[0, 1, 2, 3, 0x8000_0001]);
            args(c, &[THIS, flags]);
            maybe_stale::<DataManager>(c, r, THIS);
        });
    }

    /// No records, negative counts, and up to four records with the root flag set or clear.
    #[test]
    fn data_instance_man_remove_all_boundary() {
        run(
            a_data_instance_man_remove_all,
            0x0027_5b08,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                manager(c, r);
                let count = pick(r, &[0, 1, 3, 0xffff_fffe, 4]);
                put32(c, THIS + DM_COUNT, count);
                for i in 0..4u32 {
                    let root = pick(r, &[0, 1, 5]);
                    put32(c, HEAP + INFO_SIZE * i + INFO_ROOT, root);
                }
                args(c, &[THIS]);
                maybe_stale::<DataManager>(c, r, THIS);
            },
        );
    }

    /// An archive of none to three members (the fakes answer `BIG_sizeofheader` from the script's
    /// bits: nested archives recurse, plain members get a record and the `OnAttachData` call),
    /// vtable deltas of both signs.
    #[test]
    fn data_instance_man_add_big_entries_boundary() {
        store_v0!(t, a_data_instance_man_add_big_entries);
        run(t, 0x0027_5b98, SEEDS, &|c, r, _| {
            base(c, r);
            manager(c, r);
            for w in 0..8u32 {
                let v = r.next_u32();
                put32(c, PREV + 4 * w, v);
            }
            put32(c, REAL_ABORT_FLAG, r.next_u32());
            args(c, &[THIS, BIG, PREV]);
            maybe_stale::<DataManager>(c, r, THIS);
        });
    }

    /// A record with random words, any free list head.
    #[test]
    fn data_instance_man_free_info_boundary() {
        run(
            a_data_instance_man_free_info,
            0x0027_5cd0,
            40,
            &|c, r, _| {
                manager(c, r);
                args(c, &[THIS, HEAP + 0x30]);
                maybe_stale::<DataManager>(c, r, THIS);
            },
        );
    }

    /// A free list of records with random next words.
    #[test]
    fn data_instance_man_alloc_info_boundary() {
        store_v0!(t, a_data_instance_man_alloc_info);
        run(t, 0x0027_5cf8, 40, &|c, r, _| {
            manager(c, r);
            put32(c, THIS + DM_FREE, HEAP + 0x30);
            args(c, &[THIS]);
            maybe_stale::<DataManager>(c, r, THIS);
        });
    }

    // --- The script list. -------------------------------------------------------------------------

    #[test]
    fn script_list_ctor_boundary() {
        store_v0!(t, a_script_list_ctor);
        run(t, 0x0027_5d10, 40, &|c, r, _| {
            base(c, r);
            list(c, r);
            args(c, &[THIS]);
        });
    }

    /// Flags with bit 0 clear and set.
    #[test]
    fn script_list_dtor_boundary() {
        run(a_script_list_dtor, 0x0027_5d90, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let flags = pick(r, &[0, 1, 2, 3, 0x8000_0001]);
            args(c, &[THIS, flags]);
        });
    }

    /// A full queue (a bit of the script), an idle list, a list with a pending entry, and
    /// active lists that prepare the entry: not playing, and playing with an ending head
    /// process or not.
    #[test]
    fn script_list_add_boundary() {
        store_v0!(t, a_scriptlist_add);
        run(t, 0x0027_5dd8, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let state = pick(r, &[0, 1, 3, 3]);
            put32(c, THIS + NL_STATE, state);
            let pending = pick(r, &[0xffff_ffff, 0xffff_fffb, 0, 3]);
            put32(c, THIS + NL_NEXT_PENDING, pending);
            let category = pick(r, &[0, 5, 0xffff_ffff, 40]);
            let control = r.next_u32();
            args(c, &[THIS, category, control]);
            proc_stale(c, r);
        });
    }

    /// Indices in and out of the queue (a count of none, a few and negative), script and video
    /// categories.
    #[test]
    fn script_list_get_entry_type_boundary() {
        store_v0!(t, a_script_list_get_entry_type);
        run(t, 0x0027_6998, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let i = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[THIS, i]);
        });
    }

    /// Every state; the poll leaves the list ready.
    #[test]
    fn script_list_get_state_boundary() {
        store_v0!(t, a_script_list_get_state);
        run(t, 0x0027_6b98, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let state = pick(r, &[0, 1, 2, 3, 0x77]);
            put32(c, THIS + NL_STATE, state);
            args(c, &[THIS]);
        });
    }

    /// The whole update: loading, ready with and without a play-on-ready mode (the start makes
    /// the list playing), not playing, nested-paused, in a transition with the wait at 0, 1 and 2
    /// and the start transition flag set or clear (movie head or script head), paused on loading
    /// with a movie or script pending entry (ready or not), the skip countdown at 0, 1 and 2 with
    /// and without a transition, and the head's end checks (movie with or without an id, script
    /// in state 2, finished or not).
    #[test]
    fn script_list_update_boundary() {
        run(a_script_list_update, 0x0027_6cc8, 800, &|c, r, _| {
            base(c, r);
            list(c, r);
            let fields: [(u32, &[u32]); 10] = [
                (NL_STATE, &[1, 2, 2, 3, 3, 3, 3, 3, 0]),
                (NL_PLAY_ON_READY, &[0, 1, 2]),
                (NL_NUM_PAUSE, &[0, 0, 0, 0, 1]),
                (NL_IN_TRANSITION, &[0, 1, 1]),
                (NL_WAIT_FRAMES, &[0, 1, 2]),
                (NL_START_TRANSITION, &[0, 1]),
                (NL_PAUSED_ON_LOADING, &[0, 0, 1]),
                (NL_NEXT_PENDING, &[0xffff_ffff, 0, 1, 2, 3]),
                (NL_DO_SKIP, &[0, 1, 2]),
                (NL_ENGINE, &[ENGINE]),
            ];
            for (off, of) in fields {
                let v = pick(r, of);
                put32(c, THIS + off, v);
            }
            args(c, &[THIS]);
        });
    }

    /// Updates of a playing list until the countdown at `field` (+0xb8 the transition wait, +0xc8
    /// the skip countdown) of `frames` 60 Hz frames runs out, at game rate `hz`.
    fn wait_updates(hz: u32, field: u32, frames: u32) -> u32 {
        let mut machine = crate::difftest::fresh();
        let c = &mut *machine;
        let mut r = fakes::machine(c, 3, 0x5d06_0000, 0);
        base(c, &mut r);
        list(c, &mut r);
        put32(c, THIS + NL_STATE, STATE_PLAYING);
        put32(c, THIS + NL_PLAY_ON_READY, 0);
        put32(c, THIS + NL_NUM_PAUSE, 0);
        put32(c, THIS + NL_PAUSED_ON_LOADING, 0);
        put32(c, THIS + NL_START_TRANSITION, 1);
        put32(c, THIS + NL_IN_TRANSITION, (field == NL_WAIT_FRAMES) as u32);
        put32(
            c,
            THIS + NL_WAIT_FRAMES,
            if field == NL_WAIT_FRAMES { frames } else { 0 },
        );
        put32(
            c,
            THIS + NL_DO_SKIP,
            if field == NL_DO_SKIP { frames } else { 0 },
        );
        // The transition manager keeps playing, so the transition flags stay.
        put32(c, TM + TM_PLAYING, 1);
        tick::set_for_test(c, hz);
        let mut updates = 0;
        while c.bus.read32(THIS + field) != 0 {
            updates += 1;
            assert!(updates < 1000);
            c.g[RA][0] = sx(crate::difftest::RA);
            args(c, &[THIS]);
            a_script_list_update(c);
            assert_eq!(
                c.pc,
                crate::difftest::RA,
                "{hz} Hz: update {updates} did not return"
            );
        }
        updates
    }

    /// Both countdowns count 60 Hz frames: a 30-frame wait runs out after 30 updates at 60 Hz
    /// and after the same time at 120 / 240 Hz (its first frame on the first update, then one
    /// per `rate / 60`).
    #[test]
    fn script_list_update_waits_follow_the_rate() {
        for field in [NL_WAIT_FRAMES, NL_DO_SKIP] {
            assert_eq!(wait_updates(60, field, 30), 30, "{field:#x}");
            for hz in [120u32, 240] {
                let q = hz / 60;
                assert_eq!(
                    wait_updates(hz, field, 30),
                    30 * q - (q - 1),
                    "{field:#x} at {hz} Hz"
                );
            }
        }
    }

    /// Playing and not; the head entry's control bit 0 set or clear; the pause flag clear, set
    /// and negative.
    #[test]
    fn script_list_can_skip_boundary() {
        store_v0!(t, a_script_list_can_skip);
        run(t, 0x0027_7060, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let state = pick(r, &[3, 3, 3, 0]);
            put32(c, THIS + NL_STATE, state);
            let paused = pick(r, &[0, 0, 1, 0xffff_ffff]);
            put32(c, THIS + NL_PAUSED_ON_LOADING, paused);
            args(c, &[THIS]);
        });
    }

    /// Playing and not; every control word (bit 2 set or clear, either sign).
    #[test]
    fn script_list_is_current_skippable_boundary() {
        store_v0!(t, a_script_list_is_current_skippable);
        run(t, 0x0027_70c0, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let state = pick(r, &[3, 3, 3, 0]);
            put32(c, THIS + NL_STATE, state);
            args(c, &[THIS]);
        });
    }

    /// Playing and not; a movie head (a bit) or a script head whose running process is the
    /// asked-for one (one of the two processes the engine answers) or not.
    #[test]
    fn script_list_is_playing_script_boundary() {
        store_v0!(t, a_scriptlist_is_playing_script);
        run(t, 0x0027_71c8, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let state = pick(r, &[3, 3, 3, 1]);
            put32(c, THIS + NL_STATE, state);
            let proc = pick(r, &[PROCS, PROCS + 0x40, 0]);
            args(c, &[THIS, proc]);
        });
    }

    /// Every state and pause flag (zero, positive, negative).
    #[test]
    fn script_list_is_paused_boundary() {
        store_v0!(t, a_script_list_is_paused);
        run(t, 0x0027_7298, SEEDS, &|c, r, _| {
            list(c, r);
            let state = pick(r, &[3, 3, 0, 1]);
            put32(c, THIS + NL_STATE, state);
            let paused = pick(r, &[0, 1, 0xffff_ffff]);
            put32(c, THIS + NL_PAUSED_ON_LOADING, paused);
            args(c, &[THIS]);
        });
    }

    /// The object is the playing script or not; its data named (any non-zero byte) or not.
    #[test]
    fn script_list_on_seq_start_boundary() {
        run(
            a_script_list_on_seq_start,
            0x0027_72c0,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                list(c, r);
                let a1 = r.next_u32();
                args(c, &[THIS, a1, OBJ]);
            },
        );
    }

    /// The object is the playing script or not; the cut-scene flag, the object flag set or clear;
    /// remaining steps (0 to 8, plus one) against step counts on both sides (and negative).
    #[test]
    fn script_list_on_seq_advance_boundary() {
        run(
            a_script_list_on_seq_advance,
            0x0027_7310,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                list(c, r);
                let handler = pick(r, &[0, 1, 5]);
                put32(c, THIS + NL_IS_CUT_SCENE_HANDLER, handler);
                let flag = pick(r, &[0, 0, 1]);
                put32(c, OBJ + OBJ_FLAG, flag);
                let a1 = r.next_u32();
                args(c, &[THIS, a1, OBJ]);
                maybe_stale::<ScriptMainNode>(c, r, OBJ - NODE_PLAYER);
            },
        );
    }

    /// The object is the playing script or not; a transition wait in progress or not (the
    /// pause call with `a1`, then the next-ready check with either `a1`).
    #[test]
    fn script_list_on_seq_end_boundary() {
        run(a_script_list_on_seq_end, 0x0027_73a0, SEEDS, &|c, r, _| {
            base(c, r);
            list(c, r);
            let wait = pick(r, &[0, 0, 1, 3]);
            put32(c, THIS + NL_WAIT_FRAMES, wait);
            let a1 = r.next_u32();
            args(c, &[THIS, a1, OBJ]);
        });
    }

    /// As `OnSeqStart`, with the message 0.
    #[test]
    fn script_list_on_seq_stopped_boundary() {
        run(
            a_script_list_on_seq_stopped,
            0x0027_7400,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                list(c, r);
                let a1 = r.next_u32();
                args(c, &[THIS, a1, OBJ]);
            },
        );
    }

    // --- List 2 tests. ---------------------------------------------------------------------------

    /// The queue's pending index: none (negative), in and out of the four entry slots; a movie
    /// head (no handle waits) or a script whose process is in state 1 (waits) or not; `a1`..`a3`
    /// random (`a2` / `a3` go to every callee).
    #[test]
    fn script_list_check_next_ready_boundary() {
        run(
            a_script_list_check_next_ready,
            0x0027_76e0,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                list(c, r);
                world2(c, r);
                put32(c, WIDE_STATES, 1);
                let pending = pick(r, &[0xffff_ffff, 0xffff_fffb, 0, 1, 2, 3]);
                put32(c, THIS + NL_NEXT_PENDING, pending);
                args_rand(c, r, THIS);
            },
        );
    }

    /// Every state; a movie head (ready at once) or a script whose process is in state 2 or not.
    #[test]
    fn script_list_poll_loading_boundary() {
        run(
            a_script_list_poll_loading,
            0x0027_7778,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                list(c, r);
                world2(c, r);
                let state = pick(r, &[1, 1, 1, 0, 2, 3]);
                put32(c, THIS + NL_STATE, state);
                args_rand(c, r, THIS);
            },
        );
    }

    /// Categories either side of 29 (and negative).
    #[test]
    fn script_list_is_movie_entry_boundary() {
        store_v0!(t, a_script_list_is_movie_entry);
        run(t, 0x0027_7dd8, 60, &|c, r, _| {
            let category = pick(r, &[0, 28, 29, 30, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff]);
            put32(c, ENTRIES, category);
            args(c, &[THIS, ENTRIES]);
        });
    }

    #[test]
    fn script_bank_slot_clear_boundary() {
        run(a_script_bank_slot_clear, 0x0027_7f08, 40, &|c, r, _| {
            for w in 0..6u32 {
                let v = r.next_u32();
                put32(c, THIS + 4 * w, v);
            }
            args(c, &[THIS]);
            maybe_stale::<ScriptBankInfo>(c, r, THIS);
        });
    }

    /// A master table loaded or not (the unload), flags of both bit 0 states.
    #[test]
    fn script_engine_dtor_boundary() {
        run(a_script_engine_dtor, 0x0027_80b8, 200, &|c, r, _| {
            base(c, r);
            world2(c, r);
            engine(c, r);
            let header = pick(r, &[0, HDR]);
            put32(c, ENG + SE_MASTER_HDR, header);
            for view in 0..2u32 {
                put32(c, ENG + SE_VIEW0 + SE_VIEW_SIZE * view + 0xc, VT_VIEW);
            }
            let flags = pick(r, &[0, 1, 2, 3, 0x8000_0001]);
            args(c, &[ENG, flags]);
            maybe_stale::<ScriptEngine>(c, r, ENG);
        });
    }

    /// A debug block or none (`a1`..`a3` random: passed to every callee).
    #[test]
    fn script_engine_unload_master_boundary() {
        run(
            a_script_engine_unload_master,
            0x0027_8308,
            SEEDS,
            &|c, r, _| {
                base(c, r);
                engine(c, r);
                let header = r.next_u32();
                put32(c, ENG + SE_MASTER_HDR, header);
                let debug = pick(r, &[0, DBG]);
                put32(c, ENG + SE_MASTER_DEBUG, debug);
                args_rand(c, r, ENG);
                maybe_stale::<ScriptEngine>(c, r, ENG);
            },
        );
    }

    /// No player; a player without and with sound; the sound stack at depths 1 to 3 (the slot
    /// words random); a forced cut scene or not; `a2` / `a3` random.
    #[test]
    fn script_movie_stop_boundary() {
        run(a_script_movie_stop, 0x0028_3818, SEEDS, &|c, r, _| {
            base(c, r);
            world2(c, r);
            for w in 0..8u32 {
                let v = r.next_u32();
                put32(c, MOVIE + 4 * w, v);
            }
            let player = pick(r, &[0, 0x0012_3450]);
            put32(c, MOVIE + MOVIE_PLAYER, player);
            let sound = pick(r, &[0, 1, 1]);
            put32(c, MOVIE + MOVIE_SOUND_ON, sound);
            let forced = pick(r, &[0, 1]);
            put32(c, MOVIE + MOVIE_FORCED, forced);
            let depth = pick(r, &[1, 2, 3]);
            put32(c, MOVIE_STACK_DEPTH, depth);
            for w in 0..4u32 {
                let index = pick(r, &[0, 1, 2]);
                put32(c, MOVIE_STACK_BASE + 4 * w, index);
                let word = r.next_u32();
                put32(c, MOVIE_SLOT_TABLE + 4 * w, word);
            }
            args_rand(c, r, MOVIE);
            maybe_stale::<VidEngine>(c, r, MOVIE);
        });
    }

    /// Every state; paused (a pause count), skipping, a head with control bit 3 (a transition
    /// running or not, the wait at 0, 1, 2, 3 and negative) or a process that has finished or
    /// not; a pending entry or none.
    #[test]
    fn script_list_get_play_status_boundary() {
        store_v0!(t, a_script_list_get_play_status);
        run(t, 0x0027_6bd8, 400, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let fields: [(u32, &[u32]); 6] = [
                (NL_STATE, &[3, 3, 3, 3, 0, 1]),
                (NL_NUM_PAUSE, &[0, 0, 0, 1]),
                (NL_DO_SKIP, &[0, 0, 0, 1]),
                (NL_IN_TRANSITION, &[0, 1]),
                (NL_WAIT_FRAMES, &[0, 1, 2, 3, 0xffff_ffff]),
                (NL_NEXT_PENDING, &[0xffff_ffff, 0, 1, 5]),
            ];
            for (off, of) in fields {
                let v = pick(r, of);
                put32(c, THIS + off, v);
            }
            args_rand(c, r, THIS);
        });
    }

    /// Loading (polled to ready), ready, idle and playing lists; a movie or script head; fade and
    /// notify off and on; the cut-scene list or not (a running transition stopped or not); the HUD
    /// state up or not; every transition kind (cross fade, others, none) with in / hold / out
    /// frames none, small and negative (a wait pauses the process and drops the notify); a
    /// transition object made or not.
    #[test]
    fn script_list_start_boundary() {
        store_v0!(t, a_script_list_start);
        run(t, 0x0027_6388, 1200, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            info_fields(c, r);
            let state = pick(r, &[1, 2, 2, 2, 2, 3, 0]);
            put32(c, THIS + NL_STATE, state);
            let handler = pick(r, &[0, 1, 1, 1]);
            put32(c, THIS + NL_IS_CUT_SCENE_HANDLER, handler);
            let fade = pick(r, &[0, 1]);
            let notify = pick(r, &[0, 1]);
            let a3 = r.next_u32();
            args(c, &[THIS, fade, notify, a3]);
        });
    }

    /// Start indices before, inside and past the queue (a count of none, a few, negative);
    /// `skip` off and on against control bit 1; entries with a handle, scripts by index or by
    /// category, movies with an idle or busy player (opened or not).
    #[test]
    fn script_list_prepare_entry_boundary() {
        store_v0!(t, a_script_list_prepare_entry);
        run(t, 0x0027_7450, 800, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let player = pick(r, &[0, 0, 1]);
            put32(c, ENGINE + ENGINE_MOVIE, player);
            let start = pick(r, &[0, 0, 1, 2, 3, 0xffff_ffff]);
            let skip = pick(r, &[0, 1, 1]);
            let a3 = r.next_u32();
            args(c, &[THIS, start, skip, a3]);
            maybe_stale::<VidEngine>(c, r, ENGINE + ENGINE_MOVIE);
        });
    }

    /// Counts of none to five (the queue empty by the fake's bits); script and movie entries with
    /// and without a handle; a playing movie player (the end or skip music event, negative or
    /// not, through the audio system) or not.
    #[test]
    fn script_list_pop_entries_boundary() {
        run(a_script_list_pop_entries, 0x0027_7598, 600, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let playing = pick(r, &[0, 1, 1]);
            put32(c, ENGINE + ENGINE_MOVIE_PLAYING, playing);
            let n = pick(r, &[0, 1, 2, 3, 5]);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, n, a2, a3]);
            maybe_stale::<VidEngine>(c, r, ENGINE + ENGINE_MOVIE);
        });
    }

    /// A BIG archive (the bit of the fake) or not; any abort flag; the vtable slots 2 and 4.
    #[test]
    fn data_instance_man_add_data_boundary() {
        store_v0!(t, a_data_instance_man_add_data);
        run(t, 0x0027_5920, SEEDS, &|c, r, _| {
            base(c, r);
            manager(c, r);
            let delta = pick(r, &[0, 8, 0xfff8, 0x20]);
            c.bus.write16(VTABLE + 0x20, delta as u16);
            put32(c, VTABLE + 0x24, fakes::FAKE);
            let abort = r.next_u32();
            put32(c, REAL_ABORT_FLAG, abort);
            let (name, data, size) = (r.next_u32() & !3, r.next_u32() & !3, r.next_u32());
            args(c, &[THIS, name, data, size]);
            maybe_stale::<DataManager>(c, r, THIS);
        });
    }

    /// A full queue; no lookup, or a lookup that fails or finds a script; an idle list, one with
    /// a pending entry, an active one that prepares the entry (not playing, or playing with a
    /// movie head on its last frame or not, a script head ending or not).
    #[test]
    fn script_list_add_choice_boundary() {
        store_v0!(t, a_script_list_add_choice);
        run(t, 0x0027_5ed0, 900, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let state = pick(r, &[0, 1, 3, 3, 3]);
            put32(c, THIS + NL_STATE, state);
            let pending = pick(r, &[0xffff_ffff, 0xffff_ffff, 0, 3]);
            put32(c, THIS + NL_NEXT_PENDING, pending);
            let category = pick(r, &[0, 5, 0xffff_ffff, 40]);
            let control = r.next_u32();
            let lookup = pick(r, &[0, 1, 1]);
            let (main, support0, support1) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(
                c,
                &[THIS, category, control, lookup, main, support0, support1],
            );
            proc_stale(c, r);
        });
    }

    /// Paused on loading, nested pauses, the cut-scene list playing or not, `reset` off and on (a
    /// running transition stopped or not), the HUD state up or not.
    #[test]
    fn script_list_stop_boundary() {
        run(a_script_list_stop, 0x0027_6868, 600, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let fields: [(u32, &[u32]); 5] = [
                (NL_PAUSED_ON_LOADING, &[0, 1]),
                (NL_NUM_PAUSE, &[0, 1, 3]),
                (NL_IS_CUT_SCENE_HANDLER, &[0, 1, 1]),
                (NL_STATE, &[3, 3, 3, 0, 2]),
                (NL_IN_TRANSITION, &[0, 1]),
            ];
            for (off, of) in fields {
                let v = pick(r, of);
                put32(c, THIS + off, v);
            }
            let reset = pick(r, &[0, 1, 5]);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, reset, a2, a3]);
        });
    }

    #[test]
    fn script_engine_ctor_boundary() {
        store_v0!(t, a_script_engine_ctor);
        run(t, 0x0027_7f20, 40, &|c, r, _| {
            base(c, r);
            engine(c, r);
            args_rand(c, r, ENG);
        });
    }

    /// A chain of none to three records after the entry (the big-file slot with a chain, the
    /// plain one without); delta words either way.
    #[test]
    fn data_instance_man_remove_data_boundary() {
        store_v0!(t, a_data_instance_man_remove_data);
        run(t, 0x0027_5a20, 200, &|c, r, _| {
            base(c, r);
            manager(c, r);
            for slot in [0x18u32, 0x28] {
                let delta = pick(r, &[0, 8, 0xfff8, 0x20]);
                c.bus.write16(VTABLE + slot, delta as u16);
                put32(c, VTABLE + slot + 4, fakes::FAKE);
            }
            let chain = pick(r, &[0, 1, 2, 3]);
            let entry = NODES + 0x100;
            for i in 0..4u32 {
                let at = entry + 0x20 * i;
                for w in 0..6u32 {
                    let v = r.next_u32();
                    put32(c, at + 4 * w, v);
                }
                let next = if i < chain { at + 0x20 } else { 0 };
                put32(c, at + INFO_NEXT, next);
            }
            args(c, &[THIS, entry]);
            maybe_stale::<DataManager>(c, r, THIS);
        });
    }

    /// Idle, loading (polled), ready and playing lists; an empty queue or not; a first entry
    /// found or none (the list stopped); a movie head with or without a handle or a script whose
    /// process is loading or not.
    #[test]
    fn script_list_prepare_boundary() {
        store_v0!(t, a_script_list_prepare);
        run(t, 0x0027_6270, 800, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            put32(c, WIDE_STATES, 1);
            let state = pick(r, &[0, 0, 0, 1, 2, 3]);
            put32(c, THIS + NL_STATE, state);
            let play = pick(r, &[0, 1, 2]);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, play, a2, a3]);
        });
    }

    /// Playing or not; a skip running; a head that is skippable (control bit 0) or not; no
    /// pending entry, or one that the re-prepare keeps (the same index) or changes (a script
    /// killed, a movie with a handle stopped, one without not), with the new one negative or not.
    #[test]
    fn script_list_skip_current_boundary() {
        run(a_script_list_skip_current, 0x0027_6f48, 900, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let state = pick(r, &[3, 3, 3, 2]);
            put32(c, THIS + NL_STATE, state);
            let skip = pick(r, &[0, 0, 1]);
            put32(c, THIS + NL_DO_SKIP, skip);
            let pending = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            put32(c, THIS + NL_NEXT_PENDING, pending);
            args_rand(c, r, THIS);
        });
    }

    /// A pending entry (above 0: the new head a script or a movie, a transition running or not)
    /// or none (the list stopped; a cut-scene list with a transition that runs and still does, or
    /// not).
    #[test]
    fn script_list_next_entry_boundary() {
        run(a_script_list_next_entry, 0x0027_7838, 900, &|c, r, _| {
            base(c, r);
            list(c, r);
            world2(c, r);
            let fields: [(u32, &[u32]); 3] = [
                (NL_NEXT_PENDING, &[0xffff_ffff, 0, 1, 2, 3]),
                (NL_IN_TRANSITION, &[0, 1]),
                (NL_IS_CUT_SCENE_HANDLER, &[0, 1, 1]),
            ];
            for (off, of) in fields {
                let v = pick(r, of);
                put32(c, THIS + off, v);
            }
            args_rand(c, r, THIS);
        });
    }

    /// A table of none to three entries (or a negative count) with a debug file or without.
    #[test]
    fn script_engine_load_master_boundary() {
        run(a_script_engine_load_master, 0x0027_8210, 200, &|c, r, _| {
            base(c, r);
            world2(c, r);
            engine(c, r);
            for w in 0..0x20u32 {
                let v = r.next_u32();
                put32(c, HDR + 4 * w, v);
            }
            let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, HDR, count);
            args_rand(c, r, ENG);
            maybe_stale::<ScriptEngine>(c, r, ENG);
        });
    }

    // --- List 3: fixtures and tests. ---------------------------------------------------------------

    /// A script list with the fields the list-3 functions branch on: the state (all of 0..3 and a
    /// stray one), the flags and the pending entry.
    fn list3(c: &mut Cpu, r: &mut Rng, state: &[u32]) {
        base(c, r);
        list(c, r);
        world2(c, r);
        let state = pick(r, state);
        put32(c, THIS + NL_STATE, state);
        let fields: [(u32, &[u32]); 6] = [
            (NL_PAUSED_ON_LOADING, &[0, 0, 1, 0xffff_ffff]),
            (NL_START_TRANSITION, &[0, 1]),
            (NL_IN_TRANSITION, &[0, 1]),
            (NL_NEXT_PENDING, &[0xffff_ffff, 0, 1, 2, 3, 5]),
            (NL_NUM_PAUSE, &[0, 0, 1, 2, 0xffff_ffff]),
            (NL_IS_CUT_SCENE_HANDLER, &[0, 1, 1]),
        ];
        for (off, of) in fields {
            let v = pick(r, of);
            put32(c, THIS + off, v);
        }
    }

    /// The transition records the two start paths read: movie records (kind 7 or other, any
    /// target, the duration positive, zero, negative, NaN) and script data records (kind byte 7,
    /// other or negative, target byte, in / hold / out frames positive, zero or negative), and the
    /// frame steps (`.lit4`) the script path multiplies by.
    fn transition_records(c: &mut Cpu, r: &mut Rng) {
        for i in 0..2u32 {
            let at = VIDEOS + 0x20 * i;
            let kind = pick(r, &[7, 7, 0, 3]);
            put32(c, at + MOVIE_INFO_KIND, kind);
            let target = r.next_u32();
            put32(c, at + MOVIE_INFO_TARGET, target);
            let duration = pick(
                r,
                &[
                    0x3f80_0000,
                    0x4000_0000,
                    0,
                    0xbf80_0000,
                    0x7fc0_0000,
                    0x8000_0000,
                ],
            );
            put32(c, at + MOVIE_INFO_DURATION, duration);
            let at = INFOS + 0x20 * i;
            let kind = pick(r, &[7, 7, 0, 3, 0x87]);
            c.bus.write8(at + TI_KIND, kind as u8);
            let target = r.next_u32();
            c.bus.write8(at + TI_TARGET, target as u8);
            for off in [TI_IN, TI_HOLD, TI_OUT] {
                let frames = pick(r, &[0, 0, 1, 5, 60, 0xffff, 0x8000, 0xfff0]);
                c.bus.write16(at + off, frames as u16);
            }
        }
        put32(c, STEP_CAPTURED, 0x3c88_8889);
        put32(c, STEP_TRANSITION, 0x3c88_8889);
    }

    #[test]
    fn script_list_get_field_b0_boundary() {
        store_v0!(t, a_script_list_get_field_b0);
        run(t, 0x0027_72b8, 100, &|c, r, _| {
            list(c, r);
            args(c, &[THIS]);
        });
    }

    /// The list paused on loading (flag set: only the check) or not (the next entry too).
    #[test]
    fn script_list_try_advance_boundary() {
        run(a_script_list_try_advance, 0x0027_7800, 200, &|c, r, _| {
            list3(c, r, &[3]);
            args_rand(c, r, THIS);
        });
    }

    /// Queue full (answer) or not; state 0 (done), a pending entry (done), none: prepared; not
    /// playing (done), playing with a movie head (with and without an id) or a script head (process
    /// ending or not, the check called or not).
    #[test]
    fn script_list_add_movie_boundary() {
        store_v0!(t, a_script_list_add_movie);
        run(t, 0x0027_6048, 1200, &|c, r, _| {
            list3(c, r, &[0, 1, 2, 3, 3, 3, 3]);
            let words = [
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
                r.next_u32(),
            ];
            args(c, &[THIS, words[0], words[1], words[2], words[3], words[4]]);
            proc_stale(c, r);
        });
    }

    /// The source playing (0), not playing with an empty queue (count word 0: 1) or with entries
    /// (the loop runs a few rounds, the pushed entries are recorded), the target idle (1), with a
    /// pending entry (1) or without (prepared).
    #[test]
    fn script_list_take_from_boundary() {
        store_v0!(t, a_script_list_take_from);
        run(t, 0x0027_6198, 1200, &|c, r, _| {
            list3(c, r, &[0, 1, 2, 3]);
            for w in 0..0x34u32 {
                let v = r.next_u32();
                put32(c, SRC + 4 * w, v);
            }
            let state = pick(r, &[3, 0, 1, 2, 2]);
            put32(c, SRC + NL_STATE, state);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, SRC, a2, a3]);
        });
    }

    #[test]
    fn script_list_set_paused_nested_boundary() {
        run(
            a_script_list_set_paused_nested,
            0x0027_66b0,
            100,
            &|c, r, _| {
                base(c, r);
                list(c, r);
                args_rand(c, r, THIS);
            },
        );
    }

    /// Indices in and out of range (count word 0, 1, 2, 5, -1), categories below, at and above 29.
    #[test]
    fn script_list_get_entry_ext_type_boundary() {
        store_v0!(t, a_script_list_get_entry_ext_type);
        run(t, 0x0027_6a08, 600, &|c, r, _| {
            base(c, r);
            list(c, r);
            let i = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, i, a2, a3]);
        });
    }

    /// Out of range, a movie entry, a script entry with an index (from 0 up, or negative) and a
    /// handle (negative: -1; else its process's script id).
    #[test]
    fn script_list_get_entry_script_index_boundary() {
        store_v0!(t, a_script_list_get_entry_script_index);
        run(t, 0x0027_6a78, 800, &|c, r, _| {
            base(c, r);
            list(c, r);
            let i = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, i, a2, a3]);
        });
    }

    /// Out of range, a movie entry, no handle, a handle (the process).
    #[test]
    fn script_list_get_entry_script_boundary() {
        store_v0!(t, a_script_list_get_entry_script);
        run(t, 0x0027_6b08, 800, &|c, r, _| {
            base(c, r);
            list(c, r);
            let i = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, i, a2, a3]);
        });
    }

    #[test]
    fn script_list_count_boundary() {
        store_v0!(t, a_script_list_count);
        run(t, 0x0027_6ca8, 100, &|c, r, _| {
            base(c, r);
            list(c, r);
            args_rand(c, r, THIS);
        });
    }

    /// Loading (0), no pending entry (1), a pending movie (handle negative or not), a pending
    /// script whose process is in state 2 or not.
    #[test]
    fn script_list_is_next_ready_boundary() {
        store_v0!(t, a_script_list_is_next_ready);
        run(t, 0x0027_7100, 800, &|c, r, _| {
            list3(c, r, &[1, 2, 3, 0]);
            args_rand(c, r, THIS);
        });
    }

    #[test]
    fn script_list_is_full_boundary() {
        store_v0!(t, a_script_list_is_full);
        run(t, 0x0027_71a8, 100, &|c, r, _| {
            base(c, r);
            list(c, r);
            args_rand(c, r, THIS);
        });
    }

    /// Playing (the head is a movie or not) and not playing.
    #[test]
    fn script_list_is_playing_movie_boundary() {
        store_v0!(t, a_script_list_is_playing_movie);
        run(t, 0x0027_7248, 300, &|c, r, _| {
            list3(c, r, &[3, 3, 0, 1]);
            args_rand(c, r, THIS);
        });
    }

    /// In a transition (start flag clear: 1; set: the manager stopped, 0) and idle with a movie
    /// head (the manager playing or not; the duration positive or not; kind 7 or another) or a
    /// script head (the frames summing to nothing; kind 7 or another, the target made or not).
    #[test]
    fn script_list_start_transition_boundary() {
        store_v0!(t, a_script_list_start_transition);
        run(t, 0x0027_7980, 2500, &|c, r, _| {
            list3(c, r, &[3]);
            transition_records(c, r);
            args_rand(c, r, THIS);
        });
    }

    /// Playing or not; hard (flag equal or not, the count held or not) and soft (the first pause,
    /// a nested one, the last resume, a resume with none held; the flag set or not); the head a
    /// movie or a script (process in the states 3 to 5, 2, 0, 1); a cut-scene list whose manager
    /// plays or not; pause and resume.
    #[test]
    fn script_list_set_paused_boundary() {
        run(a_script_list_set_paused, 0x0027_7c08, 3000, &|c, r, _| {
            list3(c, r, &[3, 3, 3, 2]);
            put32(c, WIDE_PAUSE, 1);
            let on = pick(r, &[0, 1, 1, 5]);
            let hard = pick(r, &[0, 0, 1, 3]);
            let a3 = r.next_u32();
            args(c, &[THIS, on, hard, a3]);
        });
    }

    /// Both record arrays (the table word's mask equal to 0x200000 or not) and any video index.
    #[test]
    fn script_list_get_movie_info_boundary() {
        store_v0!(t, a_script_list_get_movie_info);
        run(t, 0x0027_7de8, 300, &|c, r, _| {
            base(c, r);
            list(c, r);
            let word = pick(
                r,
                &[0x20_0000, 0x30_0000, 0, 0x10_0000, 0x20_0001, 0xffcf_ffff],
            );
            put32(c, MOVIE_TABLE, word);
            let video = pick(r, &[0, 1, 5, 0x10, 0xffff_ffff]);
            put32(c, KEY, video);
            let (a2, a3) = (r.next_u32(), r.next_u32());
            args(c, &[THIS, KEY, a2, a3]);
        });
    }

    /// Delta 0 (state only); not playing (past the queue: stopped; else popped, and prepared again
    /// when the list was active); playing with the pending entry before the target (a script
    /// killed, a movie stopped with a handle other than 0 or not, the pause lifted or not),
    /// at or past it or none; forced (the transition done or not) or not; the list advanced or
    /// stopped.
    #[test]
    fn script_list_skip_2_boundary() {
        store_v0!(t, a_script_list_skip_2);
        run(t, 0x0027_66d0, 3000, &|c, r, _| {
            list3(c, r, &[3, 3, 3, 0, 1, 2]);
            let pos = pick(r, &[0, 1, 2, 0xffff_ffff]);
            put32(c, THIS + NL_SKIP_POS, pos);
            let mode = pick(r, &[0, 1, 2]);
            put32(c, THIS + NL_PLAY_ON_READY, mode);
            let delta = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff, 0xffff_fffe]);
            let force = pick(r, &[0, 1, 7]);
            let a3 = r.next_u32();
            args(c, &[THIS, delta, force, a3]);
        });
    }

    #[test]
    fn data_instance_man_on_data_added_boundary() {
        run(a_data_instance_man_nop, 0x0028_47a8, 20, &|c, r, _| {
            args_rand(c, r, THIS);
        });
    }

    #[test]
    fn data_instance_man_on_data_removed_boundary() {
        run(a_data_instance_man_nop, 0x0028_47b0, 20, &|c, r, _| {
            args_rand(c, r, THIS);
        });
    }

    #[test]
    fn data_instance_man_v04_boundary() {
        run(a_data_instance_man_nop, 0x0028_47b8, 20, &|c, r, _| {
            args_rand(c, r, THIS);
        });
    }

    #[test]
    fn data_instance_man_v05_boundary() {
        run(a_data_instance_man_nop, 0x0028_47c0, 20, &|c, r, _| {
            args_rand(c, r, THIS);
        });
    }
}
