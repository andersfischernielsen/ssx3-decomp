//! `src/wscript/wscriptman.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-wscript-wscriptman-1`): the world script manager's process and mission handling,
//! its event queue, the object-script lookups and the Luno table calls.
//!
//! The manager, the objects embedded in it (the menu queue, the three process lists, the collect
//! pool), the processes and the cache entries are typed state (`ssx3_game_base::wscript_state`,
//! issue #407): the functions read and change them through `read_*`/`with_*`. The event posts,
//! the queue push and the collect pool's item scan keep what the old bodies did with an index
//! past their array (a state the game never reaches): those stores and loads go through a
//! window into whatever object owns the word. The mission constructor adopts the mission's tail
//! ([`ssx3_game_base::wscript_state::WScriptMissionPart`]) after the process constructor. The
//! save and load streams read and write the state block and the collect pool through windows;
//! the vptrs (manager `+0x494`, process `+0x5c`) stay guest words.
//!
//! Calls into code that is still register-level (the process lists, the Luno VM, the
//! allocator, the mission constructor, the object-script lookup, the playback manager) are
//! `gcall`s / `gvcall`s by address, the functions of this file that call each other included, so
//! the call logs match the old bodies'. Every argument register the old body leaves set for a
//! callee is passed on (the node to `Contains`, the object to `World_GetObjectScriptFunc`, ...);
//! the registers only the caller's own garbage would fill (`a2`/`a3` of two-argument methods)
//! are not. The Luno registers and the id cell the VM calls fill are guest memory lent for the
//! duration of the calls (`scratch::lend`, the old frames' sizes and offsets).
//!
//! Floats: `GetHudTargetHeight` subtracts two floats and compares with zero through [`FpuF32`]
//! (PS2 rounding), latching the FCC bit as the old body did.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the scratch
//! values the old bodies left in registers, and the stack words the event-queue writers copied
//! into the unused words of an entry (a trigger's third word, the second and third word of the
//! jump, wipeout and reset events): they are written as zero.

const SAVE_PROCESS_LIST: u32 = 0x0030_bc80;
const RIDER_ON_MISSION_COMPLETED: u32 = 0x0010_f2d8;
/// `WScriptMan_EventQueueReset(queue)`.
#[cfg(test)]
const EVENT_QUEUE_RESET: u32 = 0x0030_c790;
/// `WScriptMan_EventQueuePop(queue)` / `WScriptMan_EventQueuePeek(queue)`.
#[cfg(test)]
const EVENT_QUEUE_POP: u32 = 0x0030_c820;
#[cfg(test)]
const EVENT_QUEUE_PEEK: u32 = 0x0030_c870;
/// `World_GetSectionScriptFunc(cache)`.
#[cfg(test)]
const WORLD_GET_SECTION_SCRIPT_FUNC: u32 = 0x003a_6d18;
#[cfg(test)]
const RUN_OBJ_SCRIPT1: u32 = 0x0030_a298;
#[cfg(test)]
const PROCESS_SAVE_STATE: u32 = 0x0030_8038;
#[cfg(test)]
const PROCESS_LIST_COUNT: u32 = 0x0030_b228;
/// `WScriptProcess_ctor(mem, man, section, data)`.
#[cfg(test)]
const PROCESS_CTOR: u32 = 0x0030_7598;
/// `PlaybackMan_StopPlayback(playback)`.
#[cfg(test)]
const PLAYBACK_STOP_PLAYBACK: u32 = 0x0026_cd20;
/// `PlaybackMan_StopRecording(playback)`.
#[cfg(test)]
const PLAYBACK_STOP_RECORDING: u32 = 0x0026_cdd0;
/// `PlaybackMan_Stop(playback)` (typed above; called by address, as the old bodies do).
#[cfg(test)]
const PLAYBACK_MAN_STOP: u32 = 0x0026_cdf8;
/// `PlaybackMan_LoadPlayback(playback, mission)` (set the preview of a mission up; non-zero
/// when it is ready).
#[cfg(test)]
const PLAYBACK_LOAD_PLAYBACK: u32 = 0x0026_caf8;
/// `PlaybackMan_ClearWorldStateSaved(playback)`.
#[cfg(test)]
const PLAYBACK_CLEAR_WORLD_STATE_SAVED: u32 = 0x0026_cbb0;
/// `Replay_Reset(replay)`.
#[cfg(test)]
const REPLAY_RESET: u32 = 0x0026_f228;
/// `Replay_AdvanceFromState10(replay)`.
#[cfg(test)]
const REPLAY_ADVANCE_FROM_STATE10: u32 = 0x0026_f7b8;
/// `Rider_ForceReset(rider)`.
#[cfg(test)]
const RIDER_FORCE_RESET: u32 = 0x0012_35f8;
#[cfg(test)]
const LUNO_TABLE_CLEAR: u32 = 0x0022_4f68;
#[cfg(test)]
const LUNO_TABLE_READ: u32 = 0x0022_59a8;
#[cfg(test)]
const COLLECT_SET_SAVE: u32 = 0x0030_c6c8;
#[cfg(test)]
const COLLECT_SET_LOAD: u32 = 0x0030_c700;
#[cfg(test)]
const LOAD_PROCESS_LIST: u32 = 0x0030_bee8;
#[cfg(test)]
const PROCESS_DTOR: u32 = 0x0030_7738;
#[cfg(test)]
const PROCESS_START: u32 = 0x0030_7c40;
#[cfg(test)]
const MAN_LOOKUP_FUNC: u32 = 0x0030_9b70;
#[cfg(test)]
const MAN_IS_PROCESS_ACTIVE: u32 = 0x0030_b898;
#[cfg(test)]
const MAN_RUN_MISSION_SETUP: u32 = 0x0030_8db8;
#[cfg(test)]
const MAN_DEACTIVATE_MISSION: u32 = 0x0030_9b00;
#[cfg(test)]
const RIDER_RESET_MISSION_METRIX: u32 = 0x0010_f2b8;
use crate::abi::{arg, ret, set_fcc, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim_model::{
    AnimModel, LodRef, ModelPart, read_model, read_record, with_model,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::scratch;
use ssx3_game_base::section_cache::streamer;
use ssx3_game_base::world::{
    Resource, find_instance, world_cache, world_resource, world_script_cache,
};
use ssx3_game_base::wscript_state::{
    CollectPool, MissionMenuQueue, WScriptMan, adopt_mission_part, cache_entry_at,
    process_list_head, process_next, read_cache_entry, read_collect_pool, read_menu_queue,
    read_mission_part, read_process, read_task, read_wscript_man, set_process_list_head,
    set_process_next, with_collect_pool, with_menu_queue, with_mission_part, with_process,
    with_wscript_man,
};
use ssx3_game_world::wscriptcache::read_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `cLunoTable_dtor(table, flags)`: destroys (and, with bit 0, frees) the owned object.
#[cfg(test)]
const LUNO_TABLE_DTOR: u32 = 0x0022_4df0;
/// `LunoVMRegister_AsId(reg)`: the cell the register's id is stored in.
#[cfg(test)]
const LUNO_AS_ID: u32 = 0x0022_6620;
/// `cLunoTable_Find(table, reg)`: the table entry of the key.
#[cfg(test)]
const LUNO_TABLE_FIND: u32 = 0x0022_5248;
/// `LunoVM_PassThrough(out)`.
#[cfg(test)]
const LUNO_VM_PASS_THROUGH: u32 = 0x0022_24a8;
/// `LunoVM_Call(out, arg, function, result)`.
#[cfg(test)]
const LUNO_VM_CALL: u32 = 0x0022_24b8;
/// `LunoVMRegister_dtor(reg, flags)`.
#[cfg(test)]
const LUNO_REGISTER_DTOR: u32 = 0x0022_5b90;
/// `EA_MemAllocNamed(size, name, flags, align)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `WScriptMission_ctor(mem, man, a, b, c)`.
const WSCRIPT_MISSION_CTOR: u32 = 0x0030_7128;
/// `WScriptProcessList_PushFront_2(list, node)` (the create path's entry of the push).
#[cfg(test)]
const PROCESS_LIST_PUSH_FRONT_2: u32 = 0x0030_b2c0;
/// `WScriptProcessList_PushFront(list, node)`.
#[cfg(test)]
const PROCESS_LIST_PUSH_FRONT: u32 = 0x0030_b260;
/// `WScriptProcessList_Remove(list, node)`.
#[cfg(test)]
const PROCESS_LIST_REMOVE: u32 = 0x0030_b2d0;
/// `WScriptProcessList_Contains(list, node)`.
#[cfg(test)]
const PROCESS_LIST_CONTAINS: u32 = 0x0030_b428;
/// `WScriptMan_DeactivateProcess(man, node)`.
#[cfg(test)]
const MAN_DEACTIVATE_PROCESS: u32 = 0x0030_9aa0;
/// `World_GetObjectScriptFunc(cache, key, class)`: -1 when there is none.
#[cfg(test)]
const WORLD_GET_OBJECT_SCRIPT_FUNC: u32 = 0x003a_6b78;
/// `WScriptMan_CallFunc(man, &func)`.
#[cfg(test)]
const MAN_CALL_FUNC: u32 = 0x0030_9c88;
/// `WScriptMan_HasObjScript1(man, obj)`.
#[cfg(test)]
const MAN_HAS_OBJ_SCRIPT1: u32 = 0x0030_a270;
/// `WScriptMan_HasObjScript3(man, obj)`.
#[cfg(test)]
const MAN_HAS_OBJ_SCRIPT3: u32 = 0x0030_a2e8;

// --- Guest data. -------------------------------------------------------------------------------

// The playback manager.
const PM_STATE: u32 = 0x70;
const PM_PLAYING: i32 = 1;
const PM_RECORDING: i32 = 2;

// A script process.
#[cfg(test)]
const WP_STATE: u32 = 0x0;
#[cfg(test)]
const WP_MAN: u32 = 0x10;
#[cfg(test)]
const WP_OWNED: u32 = 0x1c;
const WP_VTABLE: u32 = 0x5c;
/// The state a terminated process is left in.
const WP_DEAD: i32 = 3;
/// The vtable slots (`{ i16 delta; i16; u32 fn }`, 8 bytes each) of start and stop.
const WP_SLOT_START: u32 = 4;
const WP_SLOT_STOP: u32 = 6;
/// The flags `cLunoTable_dtor` is called with.
const DELETE_FLAGS: u32 = 3;

// The manager.
#[cfg(test)]
const WM_HUD_TARGET: u32 = 0x28;
#[cfg(test)]
const WM_HUD_HANDLE: u32 = 0x2c;
#[cfg(test)]
const WM_HUD_PLAYER: u32 = 0x30;
#[cfg(test)]
const WM_QUEUE_COUNT: u32 = 0x40;
const WM_QUEUE: u32 = 0x44;
#[cfg(test)]
const WM_CACHE: u32 = 0x28c;
#[cfg(test)]
const WM_RUNNING_ID: u32 = 0x290;
#[cfg(test)]
const WM_CURRENT_MISSION: u32 = 0x2a0;
#[cfg(test)]
const WM_CURRENT_PROCESS: u32 = 0x2a4;
const WM_TABLES: u32 = 0x3cc;

/// An event queue entry: the code and two argument words.
const EVENT_SIZE: u32 = 12;
const EVENT_TRIGGER: u32 = 0x7_0000;
const EVENT_JUMP: u32 = 0x7_0001;
const EVENT_TRICK: u32 = 0x7_0003;
const EVENT_WIPEOUT: u32 = 0x7_0004;
const EVENT_RESET: u32 = 0x7_0005;

/// The mission object (`WScriptMission`): its size and allocation tag (`0x490000 - 0x66e8`).
const MISSION_SIZE: u32 = 0x78;
const MISSION_ALLOC_NAME: u32 = 0x0048_9918;
const ALLOC_FLAGS: u32 = 0x2000_0000;

// The object-script cache, the lookup classes and the scripted-instance table.
const CLASS_SCRIPT0: u32 = 0;
const CLASS_SCRIPT1: u32 = 1;
const CLASS_KILL: u32 = 4;
const NO_SCRIPT: u64 = u64::MAX;
#[cfg(test)]
const TABLE_RECORDS: u32 = 0x4;
#[cfg(test)]
const RECORD_SIZE: u32 = 12;
const RECORD_TYPE_SCRIPTED: u32 = 3;
const OBJ_VIRTUAL: u32 = 0xc;
const OBJ_SCRIPT_ID: u32 = 0x78;

/// A Luno register (16 bytes): the value, then the type tag at `+8`.
const REG_TAG: u32 = 0x8;
const REG_TAG_ID: u32 = 3;
/// The type tag of a table entry and the tag of a function.
const ENTRY_TAG: u32 = 0x8;
const ENTRY_TAG_FUNCTION: u32 = 5;
/// The flags the Luno registers are destroyed with.
const REG_DTOR_FLAGS: u32 = 2;

// The HUD target height: the cache's handle table, the `SSXApp` chain (`gp - 0x848`) and the
// players' objects.
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_PLAYERS: u32 = 0xc;
#[cfg(test)]
const PLAYER_OBJECT: u32 = 0x28;
/// The sub-object of the player's object whose vtable answers the target and the slot of the
/// query.
const OBJECT_TARGET_SUB: u32 = 0x6c0;
const TARGET_SLOT: u32 = 5;
/// The point (a quadword) the result is measured from, at `+0x40` of the handle's record; its
/// third word is the base height.
const RECORD_POINT: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}
#[cfg(test)]
const DEAD_NODE_CTOR: u32 = 0x0035_06d8;

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// 4 bytes at any alignment (the `lwl`/`lwr` pair of the old body).
fn rd32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0;
    for i in 0..4 {
        v |= (c.lbu(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// A store the old body made past the array of a typed object (an index the game never
/// reaches): through a window, into whatever typed object owns the word (or the guest word).
fn spill32(c: &mut Cpu, at: u32, v: u32) {
    c.lend_span(at, 4, |c| wr32(c, at, v));
}

/// A load the old body made past the array of a typed object: through a window.
fn peek32(c: &mut Cpu, at: u32) -> u32 {
    c.peek_span(at, 4, |c| rd32(c, at))
}

/// The full 64-bit `v0` the last callee left (the old bodies compare it whole).
fn v0_64(c: &Cpu) -> u64 {
    c.g[V0][0]
}

// --- Playback and process lifetime. ------------------------------------------------------------

/// `void PlaybackMan_Stop(PlaybackMan* this)` (0x26cdf8): stop playback (state 1) or recording
/// (state 2); any other state is left alone.
pub fn playback_man_stop(c: &mut Cpu, this: u32) -> R<()> {
    match rd32(c, this + PM_STATE) as i32 {
        PM_PLAYING => {
            ssx3_game_replay::playbackman::call_stop_playback(c, this)?;
        }
        PM_RECORDING => {
            ssx3_game_replay::playbackman::call_stop_recording(c, this)?;
        }
        _ => {}
    }
    Ok(())
}

/// `void WScriptProcess_Terminate(WScriptProcess* this)` (0x307d78): mark the process dead,
/// detach it from its manager and release the owned object.
pub fn wscript_process_terminate(c: &mut Cpu, this: u32) -> R<()> {
    let man = with_process(c, this, |p| {
        p.state = WP_DEAD;
        p.manager
    });
    call_wscript_man_deactivate_process(c, man, this)?;
    let local = read_process(c, this, |p| p.local);
    if local != 0 {
        ssx3_game_luno::lunovm::call_table_dtor(c, local, DELETE_FLAGS)?;
    }
    with_process(c, this, |p| p.local = 0);
    Ok(())
}

/// `WScriptMission* WScriptMan_CreateMission(WScriptMan* this, a, b, c, bool front)` (0x309568):
/// allocate and construct a mission script, push it on the front or the inactive process list
/// and return it.
pub fn wscript_man_create_mission(
    c: &mut Cpu,
    this: u32,
    p1: u32,
    p2: u32,
    p3: u32,
    front: u32,
) -> R<u32> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        MISSION_SIZE,
        MISSION_ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    // The constructor's fifth argument (`t0`).
    c.g[T0][0] = sx(p3);
    let mission = gcall(c, WSCRIPT_MISSION_CTOR, [mem, this, p1, p2])?;
    let list = if front != 0 {
        WScriptMan::ADD_LIST
    } else {
        WScriptMan::IDLE_LIST
    };
    call_wscript_process_list_push_front_2(c, this.wrapping_add(list), mission)?;
    Ok(mission)
}

/// `void WScriptMan_StartProcess(man, process)` (0x309750): make `process` the manager's
/// current process, call its `start` slot and restore the previous current process.
pub fn wscript_man_start_process(c: &mut Cpu, man: u32, process: u32) -> R<()> {
    run_as_current(c, man, process, WP_SLOT_START)
}

/// Make `process` the manager's current process for the call of its vtable `slot`, then put the
/// previous current process back.
fn run_as_current(c: &mut Cpu, man: u32, process: u32, slot: u32) -> R<()> {
    let previous = with_wscript_man(c, man, |m| {
        std::mem::replace(&mut m.current_process, process)
    });
    gvcall(c, process, WP_VTABLE, slot, &[process])?;
    with_wscript_man(c, man, |m| m.current_process = previous);
    Ok(())
}

/// `void WScriptMan_StopProcess(man, process)` (0x309798): as [`wscript_man_start_process`] with
/// the `stop` slot.
pub fn wscript_man_stop_process(c: &mut Cpu, man: u32, process: u32) -> R<()> {
    run_as_current(c, man, process, WP_SLOT_STOP)
}

// --- The event queue. --------------------------------------------------------------------------

/// Append an entry (`code` and two argument words) to the queue. A count of 32 or more (the game
/// never posts that many in a frame) writes the entry past the event list, as the old body did.
fn post_event(c: &mut Cpu, this: u32, code: u32, w1: u32, w2: u32) {
    let n = read_wscript_man(c, this, |m| m.num_events) as u32;
    if (n as usize) < WScriptMan::MAX_EVENTS {
        with_wscript_man(c, this, |m| {
            let e = &mut m.events[n as usize];
            e.event_id = code;
            e.inst_id = w1;
            e.arg = w2;
            m.num_events = n.wrapping_add(1) as i32;
        });
        return;
    }
    let entry = this
        .wrapping_add(WM_QUEUE)
        .wrapping_add(n.wrapping_mul(EVENT_SIZE));
    for (k, w) in [code, w1, w2].into_iter().enumerate() {
        spill32(c, entry.wrapping_add(4 * k as u32), w);
    }
    with_wscript_man(c, this, |m| m.num_events = n.wrapping_add(1) as i32);
}

/// `void WScriptMan_PostTriggerEvent(WScriptMan* this, int value)` (0x3097e0).
pub fn wscript_man_post_trigger_event(c: &mut Cpu, this: u32, value: u32) {
    post_event(c, this, EVENT_TRIGGER, value, 0);
}

/// `void WScriptMan_PostJumpEvent(WScriptMan* this)` (0x309848).
pub fn wscript_man_post_jump_event(c: &mut Cpu, this: u32) {
    post_event(c, this, EVENT_JUMP, 0, 0);
}

/// `void WScriptMan_PostTrickEvent(WScriptMan* this, const void* trick)` (0x309918): the entry
/// carries the first two words of the trick record (any alignment).
pub fn wscript_man_post_trick_event(c: &mut Cpu, this: u32, trick: u32) {
    // The record is the caller's (a rider's trick id, possibly inside a typed object): read
    // through a window.
    let (w1, w2) = c.peek_span(trick, 8, |c| {
        (
            rd32_unaligned(c, trick),
            rd32_unaligned(c, trick.wrapping_add(4)),
        )
    });
    post_event(c, this, EVENT_TRICK, w1, w2);
}

/// `void WScriptMan_PostWipeoutEvent(WScriptMan* this)` (0x309990).
pub fn wscript_man_post_wipeout_event(c: &mut Cpu, this: u32) {
    post_event(c, this, EVENT_WIPEOUT, 0, 0);
}

/// `void WScriptMan_PostResetEvent(WScriptMan* this)` (0x3099f8).
pub fn wscript_man_post_reset_event(c: &mut Cpu, this: u32) {
    post_event(c, this, EVENT_RESET, 0, 0);
}

// --- Process lists. ----------------------------------------------------------------------------

/// `void WScriptMan_ActivateProcess(man, node)` (0x309a60): move the process from the inactive
/// list to the active list.
pub fn wscript_man_activate_process(c: &mut Cpu, man: u32, node: u32) -> R<()> {
    call_wscript_process_list_remove(c, man.wrapping_add(WScriptMan::IDLE_LIST), node)?;
    call_wscript_process_list_push_front(c, man.wrapping_add(WScriptMan::ACTIVE_LIST), node)?;
    Ok(())
}

/// Move `node` from the active list to the front of the idle list, if it is active at all.
fn deactivate(c: &mut Cpu, man: u32, node: u32) -> R<()> {
    let active = man.wrapping_add(WScriptMan::ACTIVE_LIST);
    call_wscript_process_list_contains(c, active, node)?;
    if v0_64(c) != 0 {
        call_wscript_process_list_remove(c, active, node)?;
        call_wscript_process_list_push_front(c, man.wrapping_add(WScriptMan::IDLE_LIST), node)?;
    }
    Ok(())
}

/// `void WScriptMan_DeactivateProcess(man, node)` (0x309aa0): move a node from the active list
/// to the front of the inactive list, if it is active at all.
pub fn wscript_man_deactivate_process(c: &mut Cpu, man: u32, node: u32) -> R<()> {
    deactivate(c, man, node)
}

/// `void WScriptMan_DeactivateMission(man, node)` (0x309b00): as
/// [`wscript_man_deactivate_process`], then clear the current mission id (-1).
pub fn wscript_man_deactivate_mission(c: &mut Cpu, man: u32, node: u32) -> R<()> {
    deactivate(c, man, node)?;
    with_wscript_man(c, man, |m| m.local_mission_id = NO_MISSION);
    Ok(())
}

// --- The HUD target height. --------------------------------------------------------------------

/// `float WScriptMan_GetHudTargetHeight(WScriptMan* this)` (0x309ba8): how far the player's
/// target is above the handle's base height, or 0 when it is not above (or there is no target).
///
/// The handle (`+0x2c`: record index in the high 24 bits, table index in the low byte) is looked
/// up in the cache; its record holds a point whose third word is the base height; the player's
/// object answers the target position through a vtable slot, and the result is its height
/// (`+8`) minus the base height, if that is not negative.
pub fn wscript_man_get_hud_target_height(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let (enabled, world, handle, player) = read_wscript_man(c, this, |m| {
        (
            m.mission_height_enable,
            m.world,
            m.mission_height_inst_id,
            m.mission_height_being as u32,
        )
    });
    if enabled == 0 {
        return Ok(FpuF32(0));
    }
    let record = world_resource(c, world, Resource::Instance, handle);
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app + APP_GAME);
    let players = c.read_object::<GameModule, _>(game, |g| g.ai);
    let object = ai_rider(c, players, player);
    gvcall(
        c,
        object.wrapping_add(OBJECT_TARGET_SUB),
        0,
        TARGET_SLOT,
        &[],
    )?;
    let target = v0_64(c) as u32;
    let height = FpuF32(c.peek_at(&[target], |c| rd32(c, target + 8)));
    // The third word of the quadword at `record + 0x40` (a quadword load ignores the low four
    // address bits).
    let quad = c.bus.read128(record.wrapping_add(RECORD_POINT));
    let base = FpuF32((quad >> 64) as u32);
    let above = height - base;
    let not_below = FpuF32(0).le(above);
    set_fcc(c, not_below);
    Ok(if not_below { above } else { FpuF32(0) })
}

// --- Luno table calls. -------------------------------------------------------------------------

/// The manager's Luno table `table` (`GlobalTables[table]`). An index past the 50 tables (which
/// the game never asks for) reads the word there, as the old bodies did, through a window.
fn global_table(c: &mut Cpu, man: u32, table: u32) -> u32 {
    match read_wscript_man(c, man, |m| m.global_tables.get(table as usize).copied()) {
        Some(t) => t,
        None => peek32(c, man.wrapping_add(WM_TABLES).wrapping_add(table << 2)),
    }
}

/// `bool WScriptMan_TableHasFunction(WScriptMan* this, int table, UStr* name)` (0x309dd0): the
/// table has an entry for the name and it is a function.
pub fn wscript_man_table_has_function(c: &mut Cpu, this: u32, table: u32, name: u32) -> R<bool> {
    if global_table(c, this, table) == 0 {
        return Ok(false);
    }
    scratch::lend(c, 0x10, |c, reg| {
        wr32(c, reg + REG_TAG, REG_TAG_ID);
        let key = ssx3_game_luno::lunovm::call_pass_through_226620(c, reg)?;
        wr32(c, key, name);
        let func_table = global_table(c, this, table);
        let entry = ssx3_game_luno::lunovm::call_table_find(c, func_table, reg)?;
        let tag = rd32(c, entry + ENTRY_TAG);
        ssx3_game_luno::lunovm::call_register_dtor(c, reg, REG_DTOR_FLAGS)?;
        Ok(tag == ENTRY_TAG_FUNCTION)
    })
}

/// `void WScriptMan_CallTableFunction(WScriptMan* this, int table, int value)` (0x309e50):
/// marshal the value into a key, look the function up in the table and call it with the entry's
/// first doubleword as its argument, then destroy the temporaries.
pub fn wscript_man_call_table_function(c: &mut Cpu, this: u32, table: u32, value: u32) -> R<()> {
    scratch::lend(c, 0x40, |c, buf| {
        // The key register, the argument register, the result register and the pass-through
        // output, 0x10 bytes each.
        let (key_reg, arg_reg, result_reg, out) = (buf, buf + 0x10, buf + 0x20, buf + 0x30);
        wr32(c, key_reg + REG_TAG, REG_TAG_ID);
        let key = ssx3_game_luno::lunovm::call_pass_through_226620(c, key_reg)?;
        wr32(c, key, value);
        let func_table = global_table(c, this, table);
        let entry = ssx3_game_luno::lunovm::call_table_find(c, func_table, key_reg)?;
        // The entry's first doubleword (any alignment) becomes the argument register's value.
        let lo = rd32_unaligned(c, entry);
        let hi = rd32_unaligned(c, entry.wrapping_add(4));
        c.sd(arg_reg, (lo as u64) | ((hi as u64) << 32));
        wr32(c, result_reg + 8, 0);
        wr32(c, result_reg, 0);
        ssx3_game_luno::lunovm::call_pass_through_2224a8(c, out)?;
        let func_table = global_table(c, this, table);
        ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, func_table, result_reg)?;
        ssx3_game_luno::lunovm::call_register_dtor(c, result_reg, REG_DTOR_FLAGS)?;
        ssx3_game_luno::lunovm::call_register_dtor(c, key_reg, REG_DTOR_FLAGS)?;
        Ok(())
    })
}

// --- Object scripts. ---------------------------------------------------------------------------

/// Whether the object-script cache has a script of `class` for `key`.
fn script_exists(c: &mut Cpu, man: u32, key: u32, class: u32) -> R<bool> {
    let world = read_wscript_man(c, man, |m| m.world);
    crate::object_script::call_world_get_object_script_func(c, world, key, class)?;
    Ok(v0_64(c) != NO_SCRIPT)
}

/// `bool WScriptMan_HasObjScript1(WScriptMan* man, WScriptObj* obj)` (0x30a270): whether the
/// object has a slot 1 script (the lookup answers anything but -1).
pub fn wscript_man_has_obj_script1(c: &mut Cpu, man: u32, obj: u32) -> R<bool> {
    script_exists(c, man, obj, CLASS_SCRIPT1)
}

/// `bool WScriptMan_IsScriptedInstance(WScriptMan* man, WorldObj* obj)` (0x30a310): true if the
/// object has a virtual at `+0xc`, or its 12-byte script record (indexed by the object's `+0x78`
/// byte) is of type 3 and the object has a script 1 or script 3.
pub fn wscript_man_is_scripted_instance(c: &mut Cpu, man: u32, obj: u32) -> R<bool> {
    if rd32(c, obj + OBJ_VIRTUAL) != 0 {
        return Ok(true);
    }
    let world = read_wscript_man(c, man, |m| m.world);
    let id = c.lbu(obj + OBJ_SCRIPT_ID) as u32;
    let scripts = world_script_cache(c, world);
    let record = cache_entry_at(read_cache(c, scripts).entries, id);
    if read_cache_entry(c, record, |e| e.state) as i32 as u32 != RECORD_TYPE_SCRIPTED {
        return Ok(false);
    }
    call_wscript_man_has_obj_script1(c, man, obj)?;
    if v0_64(c) != 0 {
        return Ok(true);
    }
    crate::object_script3::call_has_obj_script3(c, man, obj)?;
    Ok(v0_64(c) != 0)
}

/// `bool WScriptMan_HasKillScript(WScriptMan* man, int id)` (0x30a598): whether the lookup of
/// the kill script (class 4) answers anything but -1.
pub fn wscript_man_has_kill_script(c: &mut Cpu, man: u32, id: u32) -> R<bool> {
    script_exists(c, man, id, CLASS_KILL)
}

/// `void WScriptMan_RunObjScript0(WScriptMan* man, int id)` (0x30a610): set the running id, look
/// the script up and run it when it resolved, then clear the running id.
pub fn wscript_man_run_obj_script0(c: &mut Cpu, man: u32, id: u32) -> R<()> {
    let world = with_wscript_man(c, man, |m| {
        m.inst = id;
        m.world
    });
    crate::object_script::call_world_get_object_script_func(c, world, id, CLASS_SCRIPT0)?;
    let func = v0_64(c);
    if func != NO_SCRIPT {
        scratch::lend(c, 0x10, |c, cell| {
            wr32(c, cell, func as u32);
            call_wscript_man_call_func(c, man, cell)
        })?;
    }
    with_wscript_man(c, man, |m| m.inst = 0);
    Ok(())
}

// --- Process lists, task jumps and mission requests (list `n6-wscript-wscriptman-2`). ---------

/// `WScriptProcessList_PopFront(list)`.
#[cfg(test)]
const PROCESS_LIST_POP_FRONT: u32 = 0x0030_b208;
/// `WScriptProcessList_FindById(list, id)`.
#[cfg(test)]
const PROCESS_LIST_FIND_BY_ID: u32 = 0x0030_b320;
/// `WScriptProcessList_FindMissionById(list, id)`.
#[cfg(test)]
const PROCESS_LIST_FIND_MISSION_BY_ID: u32 = 0x0030_b388;
/// `WScriptProcess_Terminate(process)`.
#[cfg(test)]
const PROCESS_TERMINATE: u32 = 0x0030_7d78;
/// `WScriptProcess_JumpToTask(process, task)`.
#[cfg(test)]
const PROCESS_JUMP_TO_TASK: u32 = 0x0030_7ec0;
/// `WScriptProcess_GotoTask(process, task)`.
#[cfg(test)]
const PROCESS_GOTO_TASK: u32 = 0x0030_7f58;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;

/// A list node: the next pointer, the id (`FindById`) and the section key (`DeleteBySection`).
#[cfg(test)]
const LN_NEXT: u32 = 0x18;
#[cfg(test)]
const LN_ID: u32 = 0x20;
#[cfg(test)]
const LN_SECTION: u32 = 0x24;
/// The vtable slots of a process: the deleting destructor and "is this a mission".
const WP_SLOT_DELETE: u32 = 1;
const WP_SLOT_IS_MISSION: u32 = 3;

// The manager's pending request (`+0x2ac`: what, `+0x2b0`: which mission), the second event
// queue and the rider index of the first word.
#[cfg(test)]
const WM_REQUEST: u32 = 0x2ac;
#[cfg(test)]
const WM_REQUEST_MISSION: u32 = 0x2b0;
#[cfg(test)]
const WM_RIDER: u32 = 0x0;
const REQUEST_NONE: u32 = 0;
const REQUEST_START: u32 = 1;
const REQUEST_RESTART: u32 = 2;
const REQUEST_CANCEL: u32 = 3;
/// "No mission" in the manager's mission words.
const NO_MISSION: u32 = u32::MAX;
// The game object's members the requests reset.
#[cfg(test)]
const GAME_REPLAY: u32 = 0x28;
#[cfg(test)]
const GAME_PLAYBACK: u32 = 0x34;
// The flag of the manager's pending-rider config.
#[cfg(test)]
const WM_PENDING_FLAG: u32 = 0x34;

/// The game object (`SSXApp` at `gp - 0x848`, then `+0x84`), read afresh at every use as the old
/// bodies did.
fn game_object(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    rd32(c, app + APP_GAME)
}

/// `void WScriptMan_JumpToTask(WScriptMan* this, int task)` (0x30a6d8): the manager's process
/// jumps to its task. `task` is the caller's second argument, handed on.
pub fn wscript_man_jump_to_task(c: &mut Cpu, this: u32, task: u32) -> R<()> {
    let process = read_wscript_man(c, this, |m| m.current_process);
    if process != 0 {
        crate::wscriptprocess::call_jump_to_task(c, process, task)?;
    }
    Ok(())
}

/// `void WScriptMan_GotoTask(WScriptMan* this, int task)` (0x30a700): as
/// [`wscript_man_jump_to_task`] with the goto flavour.
pub fn wscript_man_goto_task(c: &mut Cpu, this: u32, task: u32) -> R<()> {
    let process = read_wscript_man(c, this, |m| m.current_process);
    if process != 0 {
        crate::wscriptprocess::call_goto_task(c, process, task)?;
    }
    Ok(())
}

/// `WScriptProcess* WScriptMan_GetCurrentMission(WScriptMan* this)` (0x30aeb8): the current
/// process when its vtable slot 3 says it is a mission, else 0. The slot gets the process as its
/// second argument (the register the old body left set).
pub fn wscript_man_get_current_mission(c: &mut Cpu, this: u32) -> R<u32> {
    let process = read_wscript_man(c, this, |m| m.current_process);
    if process == 0 {
        return Ok(0);
    }
    gvcall(c, process, WP_VTABLE, WP_SLOT_IS_MISSION, &[process])?;
    if v0_64(c) == 0 {
        return Ok(0);
    }
    Ok(read_wscript_man(c, this, |m| m.current_process))
}

/// `WScriptProcessList* WScriptProcessList_ctor(WScriptProcessList* this)` (0x30b058): an empty
/// list; returns `this`.
pub fn wscript_process_list_ctor(c: &mut Cpu, this: u32) -> u32 {
    set_process_list_head(c, this, 0);
    this
}

/// Delete one process through its vtable (slot 1, flags 3).
fn delete_process(c: &mut Cpu, process: u32) -> R<()> {
    gvcall(c, process, WP_VTABLE, WP_SLOT_DELETE, &[DELETE_FLAGS])?;
    Ok(())
}

/// `void WScriptProcessList_dtor(WScriptProcessList* this, int flags)` (0x30b068): delete every
/// process (each unlinks itself, so the next pointer is read first), then free the list when
/// bit 0 of `flags` is set.
pub fn w_script_process_list_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let mut node = process_list_head(c, this);
    while node != 0 {
        let next = process_next(c, node);
        delete_process(c, node)?;
        node = next;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void WScriptProcessList_DeleteBySection(WScriptProcessList* this, int section)` (0x30b0e8):
/// delete the leading run of processes of the section (the head word follows the run), then the
/// processes after the head while their section matches. The nodes unlink themselves in their
/// destructors, so every next pointer is read before the delete and the head word is read
/// afresh.
pub fn wscript_process_list_delete_by_section(c: &mut Cpu, this: u32, section: u32) -> R<()> {
    let head = process_list_head(c, this);
    if head == 0 {
        return Ok(());
    }
    let (key, mut next) = section_and_next(c, head);
    if key == section {
        loop {
            let doomed = process_list_head(c, this);
            if doomed != 0 {
                delete_process(c, doomed)?;
            }
            set_process_list_head(c, this, next);
            if next == 0 {
                return Ok(());
            }
            let (key, after) = section_and_next(c, next);
            next = after;
            if key != section {
                break;
            }
        }
    }
    let first = process_list_head(c, this);
    if first == 0 {
        return Ok(());
    }
    let mut node = process_next(c, first);
    while node != 0 {
        let (key, next) = section_and_next(c, node);
        if key != section {
            break;
        }
        delete_process(c, node)?;
        node = next;
    }
    Ok(())
}

/// A process's section and the process after it.
fn section_and_next(c: &mut Cpu, p: u32) -> (u32, u32) {
    read_process(c, p, |p| (p.section_id, p.next))
}

/// `void WScriptProcessList_DeleteAll(WScriptProcessList* this)` (0x30b1b8): pop and delete
/// processes until the list is empty.
pub fn wscript_process_list_delete_all(c: &mut Cpu, this: u32) -> R<()> {
    loop {
        let popped = call_wscript_process_list_pop_front(c, this)?;
        if v0_64(c) == 0 {
            return Ok(());
        }
        delete_process(c, popped)?;
    }
}

/// `WScriptProcess* WScriptProcessList_PopFront(WScriptProcessList* this)` (0x30b208): unlink
/// and return the head (0 when empty).
pub fn wscript_process_list_pop_front(c: &mut Cpu, this: u32) -> u32 {
    let head = process_list_head(c, this);
    if head != 0 {
        let next = process_next(c, head);
        set_process_list_head(c, this, next);
    }
    head
}

/// `WScriptProcess* WScriptProcessList_PushFront(this, node)` (0x30b260): link `node` before the
/// head; returns the previous head.
pub fn wscript_process_list_push_front(c: &mut Cpu, this: u32, node: u32) -> u32 {
    let head = process_list_head(c, this);
    set_process_next(c, node, head);
    set_process_list_head(c, this, node);
    head
}

/// `void WScriptProcessList_PushBack(this, node)` (0x30b270): append `node` as the last node.
pub fn wscript_process_list_push_back(c: &mut Cpu, this: u32, node: u32) {
    set_process_next(c, node, 0);
    let mut last = process_list_head(c, this);
    if last == 0 {
        set_process_list_head(c, this, node);
        return;
    }
    loop {
        let next = process_next(c, last);
        if next == 0 {
            break;
        }
        last = next;
    }
    set_process_next(c, last, node);
}

/// `WScriptProcess* WScriptProcessList_PushFront_2(this, node)` (0x30b2c0): the create path's
/// twin of [`wscript_process_list_push_front`].
pub fn wscript_process_list_push_front_2(c: &mut Cpu, this: u32, node: u32) -> u32 {
    wscript_process_list_push_front(c, this, node)
}

/// `bool WScriptProcessList_Remove(this, node)` (0x30b2d0): unlink `node`; 1 when it was found.
pub fn wscript_process_list_remove(c: &mut Cpu, this: u32, node: u32) -> u32 {
    let head = process_list_head(c, this);
    if head == node {
        let next = process_next(c, node);
        set_process_list_head(c, this, next);
        return 1;
    }
    let mut prev = head;
    while prev != 0 {
        let cur = process_next(c, prev);
        if cur == node {
            let next = process_next(c, cur);
            set_process_next(c, prev, next);
            return 1;
        }
        prev = cur;
    }
    0
}

/// `WScriptProcess* WScriptProcessList_FindById(this, id)` (0x30b320): the node whose id matches
/// (0 when none).
pub fn wscript_process_list_find_by_id(c: &mut Cpu, this: u32, id: u32) -> u32 {
    let mut node = process_list_head(c, this);
    while node != 0 {
        let (process_id, next) = read_process(c, node, |p| (p.process_id, p.next));
        if process_id == id {
            return node;
        }
        node = next;
    }
    0
}

/// `WScriptProcess* WScriptProcessList_FindMissionById(this, id)` (0x30b388): the node of the
/// id when its vtable slot 3 says it is a mission, else 0 (and 0 for the id -1).
pub fn wscript_process_list_find_mission_by_id(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    if id == NO_MISSION {
        return Ok(0);
    }
    call_wscript_process_list_find_by_id(c, this, id)?;
    let node = v0_64(c) as u32;
    if v0_64(c) == 0 {
        return Ok(0);
    }
    gvcall(c, node, WP_VTABLE, WP_SLOT_IS_MISSION, &[id])?;
    Ok(if v0_64(c) != 0 { node } else { 0 })
}

/// `bool WScriptProcessList_Contains(this, node)` (0x30b428).
pub fn wscript_process_list_contains(c: &mut Cpu, this: u32, node: u32) -> u32 {
    let mut cur = process_list_head(c, this);
    while cur != 0 {
        if cur == node {
            return 1;
        }
        cur = process_next(c, cur);
    }
    0
}

/// `void WScriptMan_SetPendingRiderConfig(this, const cWScriptPair* src)` (0x30b520): set the
/// pending flag and copy the 8-byte pair (any alignment of either) into `+0x38`.
pub fn wscript_man_set_pending_rider_config(c: &mut Cpu, this: u32, src: u32) {
    let trick = [
        rd32_unaligned(c, src),
        rd32_unaligned(c, src.wrapping_add(4)),
    ];
    with_wscript_man(c, this, |m| {
        m.mission_trick_enable = 1;
        m.mission_trick = trick;
    });
}

/// Arm the pending request: `what` for the current mission.
fn arm_request(c: &mut Cpu, this: u32, what: u32) {
    with_wscript_man(c, this, |m| arm(m, what));
}

/// [`arm_request`] on the manager's value.
fn arm(m: &mut WScriptMan, what: u32) {
    m.local_mission_cmd = what as i32;
    m.local_mission_cmd_id = m.local_mission_id;
}

/// `ai.riders[index]`, the rider object of a player slot. A slot past the table is a state the
/// game never reaches.
fn ai_rider(c: &mut Cpu, ai: u32, index: u32) -> u32 {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(index as usize).copied()) {
        Some(rider) => rider,
        None => {
            (c.hooks.fatal)(c, 0x0030_a060, "rider slot past the AI rider table");
            0
        }
    }
}

/// Stop the game object's playback manager.
fn stop_playback(c: &mut Cpu) -> R<()> {
    let game = game_object(c);
    let playback = c.read_object::<GameModule, _>(game, |g| g.playback_man);
    call_playback_man_stop(c, playback)?;
    Ok(())
}

/// `void WScriptMan_RequestMissionStart(WScriptMan* this)` (0x30b540): stop the playback, reset
/// the replay and arm the start request.
pub fn wscript_man_request_mission_start(c: &mut Cpu, this: u32) -> R<()> {
    stop_playback(c)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_reset(c, replay)?;
    arm_request(c, this, REQUEST_START);
    Ok(())
}

/// `void WScriptMan_RequestMissionRestart(WScriptMan* this)` (0x30b6f8): as the start request,
/// with the replay advanced from state 10 and the restart request armed.
pub fn w_script_man_request_mission_restart(c: &mut Cpu, this: u32) -> R<()> {
    stop_playback(c)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_reset(c, replay)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_advance_from_state10(c, replay)?;
    arm_request(c, this, REQUEST_RESTART);
    Ok(())
}

/// `void WScriptMan_RequestMissionCancel(WScriptMan* this)` (0x30b658): stop the playback, clear
/// its saved world state, reset the replay, advance it from state 10, force-reset the rider
/// whose index is the manager's first word, arm the cancel request for the current mission and
/// clear the current mission.
pub fn wscript_man_request_mission_cancel(c: &mut Cpu, this: u32) -> R<()> {
    stop_playback(c)?;
    let game = game_object(c);
    let playback = c.read_object::<GameModule, _>(game, |g| g.playback_man);
    ssx3_game_replay::playbackman::call_clear_ws_saved(c, playback)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_reset(c, replay)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_advance_from_state10(c, replay)?;
    let rider = read_wscript_man(c, this, |m| m.being) as u32;
    let game = game_object(c);
    let players = c.read_object::<GameModule, _>(game, |g| g.ai);
    let object = ai_rider(c, players, rider);
    ssx3_game_ai::rider_12::call_rider_force_reset(c, object)?;
    with_wscript_man(c, this, |m| {
        arm(m, REQUEST_CANCEL);
        m.local_mission_id = NO_MISSION;
    });
    Ok(())
}

/// `void WScriptMan_DeactivateAll(WScriptMan* this)` (0x30b7f8): terminate the current mission
/// process and clear the pending request, move every active process to the front of the
/// inactive list (state 0) and reset the command queue.
pub fn wscript_man_deactivate_all(c: &mut Cpu, this: u32) -> R<()> {
    let active = this.wrapping_add(WScriptMan::ACTIVE_LIST);
    let id = read_wscript_man(c, this, |m| m.local_mission_id);
    if id != NO_MISSION {
        call_wscript_process_list_find_mission_by_id(c, active, id)?;
        let mission = v0_64(c);
        if mission != 0 {
            call_wscript_process_terminate(c, mission as u32)?;
        }
        with_wscript_man(c, this, |m| {
            m.local_mission_id = NO_MISSION;
            m.local_mission_cmd = REQUEST_NONE as i32;
            m.local_mission_cmd_id = NO_MISSION;
        });
    }
    loop {
        let node = call_wscript_process_list_pop_front(c, active)?;
        if v0_64(c) == 0 {
            break;
        }
        with_process(c, node, |p| p.state = 0);
        call_wscript_process_list_push_front(c, this.wrapping_add(WScriptMan::IDLE_LIST), node)?;
    }
    call_wscript_man_event_queue_reset(c, this.wrapping_add(WScriptMan::MENU_QUEUE))?;
    Ok(())
}

// --- List n6-wscript-wscriptman-3: the collect set, the queues, small constructors and the
// object trigger / focus handlers. ---------------------------------------------------------------

/// `LunoVMRegister_SetRaw(reg, value, tag)`.
const LUNO_REGISTER_SET_RAW: u32 = 0x0022_6600;
/// `cLunoTable_ctor(mem, size)`.
#[cfg(test)]
const LUNO_TABLE_CTOR: u32 = 0x0022_4da0;
/// `WScriptMan_PostTriggerEvent(man, id)`.
#[cfg(test)]
const POST_TRIGGER_EVENT: u32 = 0x0030_97e0;
/// `WorldObj_ctor(this, a, b, c)`.
#[cfg(test)]
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
/// `operator_new_named(size, name, a, b)`.
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `EA_MemSet(dst, value, size)`.
#[cfg(test)]
const EA_MEMSET: u32 = 0x003e_6448;
/// `BELibrary_GetInstance()`.
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(library, index)`.
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BEMissionInt_SetCollected(interface, a, index, id)`.
const BE_MISSION_SET_COLLECTED: u32 = 0x0015_3b00;
/// `BEMissionInt_GetCollectedCount(interface, a, id)`.
const BE_MISSION_GET_COLLECTED_COUNT: u32 = 0x0015_3498;
/// `SSXAudioSystem_GetInstance()`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_PlayMultiplierSfx(audio, sfx, a, float volume)`.
#[cfg(test)]
const AUDIO_PLAY_MULTIPLIER_SFX: u32 = 0x0029_ced8;
/// `BENewRaceInt_GetTrackPeak(race)`.
const BE_TRACK_PEAK: u32 = 0x0014_4c98;
/// `BERewardInt_GetCollectItemPoints(reward, peak)`.
const BE_COLLECT_ITEM_POINTS: u32 = 0x0015_1178;
/// `Rider_OnItemCollected(rider, peak, points)`.
#[cfg(test)]
const RIDER_ON_ITEM_COLLECTED: u32 = 0x0010_f338;
/// `WScriptProcessList_PushBack(list, node)`.
#[cfg(test)]
const PROCESS_LIST_PUSH_BACK: u32 = 0x0030_b270;
/// `WScriptProcess_LoadState(process, stream)`.
#[cfg(test)]
const PROCESS_LOAD_STATE: u32 = 0x0030_8118;
/// `WScriptMan_CollectSetMarkItem(set, item)`.
#[cfg(test)]
const COLLECT_SET_MARK_ITEM: u32 = 0x0030_c3e0;
/// `WScriptMan_CollectSetGetCount(set)`.
const COLLECT_SET_GET_COUNT: u32 = 0x0030_c468;
/// `WScriptMan_CollectSetAddItems(set, a, b)`.
const COLLECT_SET_ADD_ITEMS: u32 = 0x0030_c4a8;
/// `WScriptMan_ResetCollectSet(set)`.
#[cfg(test)]
const COLLECT_SET_RESET: u32 = 0x0030_c390;
/// `WScriptMan_ResetCommandQueue(queue)`.
#[cfg(test)]
const COMMAND_QUEUE_RESET: u32 = 0x0030_c760;

/// The manager's collect set (one slot, at `+0x2c0`): the id (`-1` while free), the target count,
/// the number of items and 64 item words.
#[cfg(test)]
const WM_COLLECT_SET: u32 = 0x2c0;
#[cfg(test)]
const CS_ID: u32 = 0x0;
#[cfg(test)]
const CS_COUNT: u32 = 0x8;
const CS_ITEMS: u32 = 0xc;
const CS_FREE: u32 = u32::MAX;
/// The size of a collect set (the stream read of `CollectSetLoad`).
const CS_SIZE: u32 = 0x10c;
/// The interfaces of the BE library the collect code asks for.
const BE_INTERFACE_NEW_RACE: u32 = 0;
const BE_INTERFACE_MISSION: u32 = 0xa;
const BE_INTERFACE_REWARD: u32 = 0xb;
/// The sound played when an item is collected, and its volume (1.0).
const SFX_COLLECT: u32 = 5;
const UNIT_F32: u32 = 0x3f80_0000;
const HALF_F32: u32 = 0x3f00_0000;

/// The event ring (also the command queue's shape): the write index at `+4`, 12-byte records
/// from `+8`, 16 to a page; the command queue is the same words, cleared with 0xc0 bytes.
#[cfg(test)]
const EQ_INDEX: u32 = 0x4;
const EQ_RECORDS: u32 = 0x8;
const EQ_RECORD_SIZE: u32 = 12;
const EQ_PAGE: i32 = 16;
const EQ_CLEAR_SIZE: u32 = 0xc0;

/// A stream's vtable slot 2: `read(dest, size)`.
const STREAM_SLOT_READ: u32 = 2;

/// The sub-object vtables and allocation names (`0x490000 - x`, `0x490000 + x`).
const SUB_OBJ_VTABLE: u32 = 0x0049_0000 - 0x6520;
const SUB_OBJ_VTABLE_FIELD: u32 = 0x40;
const DEAD_NODE_VTABLE: u32 = 0x0049_0000 + 0x1b00;
const MODEL_REFS_NAME: u32 = 0x0049_0000 - 0x6390;
const MODEL_REF_SIZE: u32 = 0x58;
const LUNO_TABLE_NAME: u32 = 0x0049_0000 - 0x6728;

/// The manager's object-trigger state (the fixtures' offsets): the previous "current" word
/// (`being`) and the current task (`+0x2a8`), whose process is at `+0x3c`.
#[cfg(test)]
const WM_CURRENT_ID: u32 = 0x0;
#[cfg(test)]
const WM_OWNER_MISSION: u32 = 0x2a8;
#[cfg(test)]
const MISSION_PROCESS: u32 = 0x3c;
/// A trigger volume's trigger (`+0x50`), a trigger's id (`+0x78`) and effect object (`+0xc`).
const VOLUME_TRIGGER: u32 = 0x50;
const TRIGGER_ID: u32 = 0x78;
const TRIGGER_EFFECT: u32 = 0xc;
/// The object's vtable (at `+0`) slots 7 (`id`) and 8 (posts the trigger event); the effect's
/// vtable (at `+0xc`) slot 41 (`play(volume)`).
const OBJ_SLOT_ID: u32 = 7;
const OBJ_SLOT_POSTS_EVENT: u32 = 8;
const EFFECT_VTABLE: u32 = 0xc;
const EFFECT_SLOT_PLAY: u32 = 41;
/// The rider whose interface sits at `+0x6c0` of the object.
const OBJ_RIDER_DELTA: u32 = 0x6c0;
/// Where the old body looked for the finished word of a null object (`0 + 0x480`).
const RIDER_FINISHED_ADDR: u32 = 0x480;
/// The game's event mode (`+0x214`) in which the finished rider still posts.
#[cfg(test)]
const GAME_EVENT_MODE: u32 = 0x214;
const EVENT_MODE_RIDER: u32 = 4;
/// The lookup class of a trigger's function.
const CLASS_TRIGGER: u32 = 2;
/// The Luno temporaries of the trigger call: the argument register, the result register and the
/// pass-through output (`+0x20`; the function cell lies at `+0x24` inside it).
const TRIGGER_FRAME: u32 = 0x30;
const TRIGGER_CELL: u32 = 0x24;

/// The collect set of a manager.
fn collect_set(man: u32) -> u32 {
    man.wrapping_add(WScriptMan::COLLECT_POOL)
}

/// The id of the collect pool at `set` (`PoolId`).
fn pool_id(c: &mut Cpu, set: u32) -> u32 {
    read_collect_pool(c, set, |p| p.pool_id)
}

/// `void WScriptMan_DefineCollectSet(WScriptMan* man, int id, int arg)` (0x30b928): the (only)
/// collect set slot: nothing when it already has the id, a free slot (-1) is reset and takes the
/// id and the argument, a slot of another id is left alone.
pub fn wscript_man_define_collect_set(c: &mut Cpu, man: u32, id: u32, arg: u32) -> R<()> {
    let set = collect_set(man);
    let slot = pool_id(c, set);
    if slot == id {
        return Ok(());
    }
    if slot == CS_FREE {
        call_wscript_man_reset_collect_set(c, set)?;
        with_collect_pool(c, set, |p| {
            p.size = arg as i32;
            p.pool_id = id;
        });
    }
    Ok(())
}

/// `void WScriptMan_CollectItem(WScriptMan* man, int player, int id, int item)` (0x30b9a0): when
/// the collect set has the id, mark the item, play the collect sound, ask the BE library for the
/// track peak and the item's points and tell the player's rider.
pub fn w_script_man_collect_item(c: &mut Cpu, man: u32, player: u32, id: u32, item: u32) -> R<()> {
    let set = collect_set(man);
    if pool_id(c, set) != id {
        return Ok(());
    }
    call_wscript_man_collect_set_mark_item(c, set, item)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let audio = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
    ssx3_game_sound::soundsys_24::call_ssx_audio_system_play_multiplier_sfx(
        c,
        audio,
        SFX_COLLECT,
        0,
        UNIT_F32,
    )?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let race = gcall(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, BE_INTERFACE_NEW_RACE],
    )?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let reward = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_REWARD])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let peak = gcall(c, BE_TRACK_PEAK, [race])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let points = gcall(c, BE_COLLECT_ITEM_POINTS, [reward, peak])?;
    let app = rd32(c, SSX_APP);
    let game = rd32(c, app + APP_GAME);
    let players = c.read_object::<GameModule, _>(game, |g| g.ai);
    let rider = ai_rider(c, players, player);
    ssx3_game_ai::computer_3::call_rider_on_item_collected(c, rider, peak, points)?;
    Ok(())
}

/// `int WScriptMan_GetCollectedCount(WScriptMan* man, uint id)` (0x30ba80): the collected count
/// of the collect set when it has the id, else 0.
pub fn wscript_man_get_collected_count(c: &mut Cpu, man: u32, id: u32) -> R<u32> {
    let set = collect_set(man);
    if pool_id(c, set) != id {
        return Ok(0);
    }
    // The callee is handed the id in its second register, as the old body left it.
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, COLLECT_SET_GET_COUNT, [set, id])
}

/// `void WScriptMan_AddCollectItems(WScriptMan* man, uint id, int a, int b)` (0x30bac8): add
/// items to the collect set when it has the id (the callee also sees `b` in its fourth
/// register, where the caller left it).
pub fn wscript_man_add_collect_items(c: &mut Cpu, man: u32, id: u32, a: u32, b: u32) -> R<()> {
    let set = collect_set(man);
    if pool_id(c, set) == id {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, COLLECT_SET_ADD_ITEMS, [set, a, b, b])?;
    }
    Ok(())
}

/// `void WScriptMan_LoadProcessList(WScriptMan* man, WScriptProcessList* list, Stream* stream)`
/// (0x30bee8): read a count, then for each process its id; the process of that id leaves the
/// idle list, loads its state from the stream and is appended to `list`. The count and the ids
/// are read into a frame buffer the stream fills.
pub fn wscriptman_load_process_list(c: &mut Cpu, man: u32, list: u32, stream: u32) -> R<()> {
    scratch::lend(c, 0x10, |c, buf| {
        gvcall(c, stream, 0, STREAM_SLOT_READ, &[buf, 4])?;
        let count = rd32(c, buf) as i32;
        let inactive = man.wrapping_add(WScriptMan::IDLE_LIST);
        let mut i: i32 = 0;
        if count > 0 {
            loop {
                gvcall(c, stream, 0, STREAM_SLOT_READ, &[buf + 4, 4])?;
                i = i.wrapping_add(1);
                let id = rd32(c, buf + 4);
                let node = call_wscript_process_list_find_by_id(c, inactive, id)?;
                call_wscript_process_list_remove(c, inactive, node)?;
                crate::wscriptprocess::call_process_load_state(c, node, stream, 0)?;
                call_wscript_process_list_push_back(c, list, node)?;
                if i >= count {
                    break;
                }
            }
        }
        Ok(())
    })
}

/// `void WScriptMan_ResetCollectSet(CollectSet* set)` (0x30c390): free (-1), no argument, no
/// items, and the 64 item words -1.
pub fn wscript_man_reset_collect_set(c: &mut Cpu, set: u32) {
    with_collect_pool(c, set, |p| {
        p.size = 0;
        p.pool_id = CS_FREE;
        p.num_inst_ids = 0;
        p.inst_ids = [CS_FREE; CollectPool::MAX_INST_IDS];
    });
}

/// `void WScriptMan_CollectSetMarkItem(CollectSet* set, int item)` (0x30c3e0): the first item
/// word equal to `item` (of `NumInstIds`) is marked collected through the BE mission interface
/// (its index and the set's id). A count past the 64 ids (never in the game) reads the words
/// after them, as the old body did, through a window.
pub fn wscript_man_collect_set_mark_item(c: &mut Cpu, set: u32, item: u32) -> R<()> {
    let (count, ids) = read_collect_pool(c, set, |p| (p.num_inst_ids, p.inst_ids));
    for index in 0..count.max(0) {
        let word = match ids.get(index as usize) {
            Some(&w) => w,
            None => peek32(
                c,
                set.wrapping_add(CS_ITEMS)
                    .wrapping_add((index as u32).wrapping_mul(4)),
            ),
        };
        if word == item {
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            let mission = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_MISSION])?;
            let id = pool_id(c, set);
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            gcall(c, BE_MISSION_SET_COLLECTED, [mission, 0, index as u32, id])?;
            return Ok(());
        }
    }
    Ok(())
}

/// `int WScriptMan_CollectSetGetCount(CollectSet* set)` (0x30c468): the collected count of the
/// set's id in the BE mission interface.
pub fn wscript_man_collect_set_get_count(c: &mut Cpu, set: u32) -> R<u32> {
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let mission = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_MISSION])?;
    let id = pool_id(c, set);
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, BE_MISSION_GET_COLLECTED_COUNT, [mission, 0, id])
}

/// `void WScriptMan_CollectSetLoad(CollectSet* set, Stream* stream)` (0x30c700): the stream
/// reads the whole set (slot 2; the stream is also its own fourth argument). The stream writes
/// the pool's bytes: the typed pool is lent to it for the call.
pub fn wscript_man_collect_set_load(c: &mut Cpu, set: u32, stream: u32) -> R<()> {
    c.lend_span(set, CS_SIZE, |c| {
        gvcall(c, stream, 0, STREAM_SLOT_READ, &[set, CS_SIZE, stream])
    })?;
    Ok(())
}

/// `WScriptMan* WScriptMan_CmdQueueCtor(WScriptMan* this)` (0x30c738): reset the command queue;
/// returns `this`.
pub fn wscript_man_cmd_queue_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_wscript_man_reset_command_queue(c, this)?;
    Ok(this)
}

/// Empty a menu queue: read and write index zero and the 0xc0 bytes of records cleared (the
/// `EA_MemSet` call is kept; the typed queue is lent to it).
fn clear_queue(c: &mut Cpu, this: u32) -> R<()> {
    with_menu_queue(c, this, |q| {
        q.current = 0;
        q.next = 0;
    });
    let records = this.wrapping_add(MissionMenuQueue::QUEUE);
    c.lend_span(records, EQ_CLEAR_SIZE, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, records, 0, EQ_CLEAR_SIZE)
    })?;
    Ok(())
}

/// `void WScriptMan_ResetCommandQueue(WScriptMan* m)` (0x30c760).
pub fn wscript_man_reset_command_queue(c: &mut Cpu, this: u32) -> R<()> {
    clear_queue(c, this)
}

/// `void WScriptMan_EventQueueReset(WScriptMan* m)` (0x30c790).
pub fn wscript_man_event_queue_reset(c: &mut Cpu, this: u32) -> R<()> {
    clear_queue(c, this)
}

/// `void WScriptMan_EventQueuePush(tMissionMenuQueue* this, int missionId, int cmd, int being)`
/// (0x30c7c0): store the entry at the ring slot of the write index (`Next`), then advance the
/// index modulo 16 (C's signed remainder: a negative index counts down towards zero).
pub fn wscript_man_event_queue_push(c: &mut Cpu, this: u32, a: u32, b: u32, d: u32) {
    let index = read_menu_queue(c, this, |q| q.next);
    if (0..EQ_PAGE).contains(&index) {
        with_menu_queue(c, this, |q| {
            let e = &mut q.queue[index as usize];
            e.mission_id = a;
            e.cmd = b as i32;
            e.being = d as i32;
            q.next = (index + 1) % EQ_PAGE;
        });
        return;
    }
    // An index outside the ring (never in the game): the old stores, each through a window,
    // with the index read afresh before each (an index of -1 puts the third word on it).
    for (k, word) in [a, b, d].into_iter().enumerate() {
        let index = read_menu_queue(c, this, |q| q.next) as u32;
        let record = this
            .wrapping_add(index.wrapping_mul(EQ_RECORD_SIZE))
            .wrapping_add(EQ_RECORDS);
        spill32(c, record.wrapping_add(4 * k as u32), word);
    }
    let index = read_menu_queue(c, this, |q| q.next) as u32;
    let next = index.wrapping_add(1);
    let rounded = if (next as i32) >= 0 {
        next
    } else {
        index.wrapping_add(EQ_PAGE as u32)
    };
    let page = (((rounded as i32) >> 4) << 4) as u32;
    with_menu_queue(c, this, |q| q.next = next.wrapping_sub(page) as i32);
}

/// `void WScriptMan_SubObjDtor_d420(Sub* this, int flags)` (0x30d420): put the sub-object's
/// vtable back; delete it when bit 0 of `flags` says so.
pub fn wscript_man_sub_obj_dtor_d420(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + SUB_OBJ_VTABLE_FIELD, SUB_OBJ_VTABLE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `RiderModel* RiderModel_ctor(RiderModel* this)` (`cAnimModel::cAnimModel`, 0x30d4b8): adopt the
/// model, clear its pointers and counts, set the scale (`+0x140`, 1.0 four times) and clear the
/// four blend tables of `lodInfo` (`+0x44`, `+0x4c`, `+0x54`, `+0x5c`). The model is 16-byte
/// aligned (the old quadword store ignored the low four address bits).
pub fn rider_model_ctor(c: &mut Cpu, this: u32) -> u32 {
    c.object::<AnimModel>(this);
    with_model(c, this, |m| {
        m.inv_default_matrices = 0;
        m.skel_matrices = 0;
        m.skel_matrices_scaled = 0;
        m.scale = [f32::from_bits(UNIT_F32); 4];
        m.bones = 0;
        m.parts = 0;
        m.part_index = 0;
        m.morph_channels = 0;
        m.num_parts = 0;
        m.num_texture_refs = 0;
        m.texture_refs = 0;
        m.local_pos = 0;
        m.local_rot = 0;
        m.bone_channel_index = 0;
        for lod in &mut m.lod_info {
            lod[1] = 0;
        }
    });
    this
}

/// `void RiderModel_AllocModelRefs(RiderModel* this, int count, int a)` (0x30d840): remember the
/// count and `a`, allocate `count` 0x58-byte model references, clear them and store the block;
/// the model pointer and the fill count restart at zero.
pub fn rider_model_alloc_model_refs(c: &mut Cpu, this: u32, count: u32, a: u32) -> R<()> {
    with_model(c, this, |m| {
        m.num_lod_refs = a as i32;
        m.max_parts = count as i32;
    });
    let size = count.wrapping_mul(MODEL_REF_SIZE);
    let block = ssx3_game_mem::allocate::call_operator_new_named_a(c, size, MODEL_REFS_NAME, 0, 0)?;
    let size = with_model(c, this, |m| {
        m.parts = block;
        (m.max_parts as u32).wrapping_mul(MODEL_REF_SIZE)
    });
    ssx3_game_libc::mem::call_ea_mem_set(c, block, 0, size)?;
    with_model(c, this, |m| {
        m.num_texture_files = 0;
        m.num_parts = 0;
    });
    Ok(())
}

/// `DeadNode* DeadNode_ctor(DeadNode* this, int a)` (0x3506d8): construct the world object (kind
/// 8, size 6), set the vtable, clear bits 5 and 6 of the node's first flag word and set bit 2 /
/// clear bit 1 of the second (both are the object at `+0x18`).
pub fn dead_node_ctor(c: &mut Cpu, this: u32, a: u32) -> R<u32> {
    ssx3_game_intersect::object_process::call_world_obj_ctor(c, this, 8, 6, a)?;
    wr32(c, this + 0xc, DEAD_NODE_VTABLE);
    let node = rd32(c, this + 0x18);
    let flags = rd32(c, node + 8) & 0xffff_ff9f;
    wr32(c, node + 8, flags);
    let node = rd32(c, this + 0x18);
    let flags = (rd32(c, node + 8) & 0xffff_fffd) | 4;
    wr32(c, node + 8, flags);
    Ok(this)
}

/// The script function `handle` names (a 64-bit Luno value: `World_GetSectionScriptFunc(cache,
/// handle)` answers the whole register) wrapped into the register `reg`
/// (`LunoVMRegister_SetRaw(reg, value, 0)`; the value goes through all 64 bits of `a1`, which
/// `gcall` cannot pass).
fn set_section_function(c: &mut Cpu, man: u32, handle: u32, reg: u32) -> R<()> {
    let world = read_wscript_man(c, man, |m| m.world);
    crate::object_slots::call_world_get_section_script_func(c, world, handle)?;
    let value = v0_64(c);
    icall(
        c,
        LUNO_REGISTER_SET_RAW,
        &Args::whole(&[sx(reg), value, 0, 0]),
    )?;
    Ok(())
}

/// `void WScriptMan_CallFunc(WScriptMan* man, ScriptHandle* handle)` (0x309c88): look the
/// section's script function up, wrap it in a Luno register and call it on the section's table
/// (the handle's first byte indexes the manager's tables) with an empty result register, which
/// is destroyed afterwards.
pub fn wscript_man_call_func(c: &mut Cpu, man: u32, handle: u32) -> R<()> {
    scratch::lend(c, 0x30, |c, buf| {
        let (arg_reg, result_reg, out) = (buf, buf + 0x10, buf + 0x20);
        set_section_function(c, man, handle, arg_reg)?;
        let section = c.lbu(handle) as u32;
        wr32(c, buf + 0x18, 0);
        wr32(c, buf + 0x10, 0);
        let table = global_table(c, man, section);
        ssx3_game_luno::lunovm::call_pass_through_2224a8(c, out)?;
        ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, table, result_reg)?;
        ssx3_game_luno::lunovm::call_register_dtor(c, result_reg, REG_DTOR_FLAGS)?;
        Ok(())
    })
}

/// Run the trigger's script function (the lookup of class 2, -1 for none). Without a current
/// process (`+0x2a4`) and a second owner (`+0x2a8`) `WScriptMan_CallFunc` does it; otherwise the
/// function is called through the Luno VM on the owner's table (the second owner's process,
/// else the current process), or on a table made for the call and deleted after.
fn run_trigger_func(c: &mut Cpu, this: u32) -> R<()> {
    let (cache, trigger) = read_wscript_man(c, this, |m| (m.world, m.inst));
    crate::object_script::call_world_get_object_script_func(c, cache, trigger, CLASS_TRIGGER)?;
    let func = v0_64(c);
    if func == NO_SCRIPT {
        return Ok(());
    }
    scratch::lend(c, TRIGGER_FRAME, |c, buf| {
        wr32(c, buf + TRIGGER_CELL, func as u32);
        let (current, task) = read_wscript_man(c, this, |m| (m.current_process, m.current_task));
        if current == 0 && task == 0 {
            call_wscript_man_call_func(c, this, buf + TRIGGER_CELL)?;
            return Ok(());
        }
        let (arg_reg, result_reg, out) = (buf, buf + 0x10, buf + 0x20);
        set_section_function(c, this, buf + TRIGGER_CELL, arg_reg)?;
        wr32(c, buf + 0x18, 0);
        wr32(c, buf + 0x10, 0);
        ssx3_game_luno::lunovm::call_pass_through_2224a8(c, out)?;
        let (current, task) = read_wscript_man(c, this, |m| (m.current_process, m.current_task));
        let owner = if task == 0 {
            current
        } else {
            read_task(c, task, |t| t.process)
        };
        let table = read_process(c, owner, |p| p.local);
        if table != 0 {
            ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, table, result_reg)?;
        } else {
            let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                4,
                LUNO_TABLE_NAME,
                ALLOC_FLAGS,
                0,
            )?;
            let made = ssx3_game_luno::lunovm::call_table_ctor(c, mem, 8)?;
            ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, made, result_reg)?;
            if made != 0 {
                ssx3_game_luno::lunovm::call_table_dtor(c, made, DELETE_FLAGS)?;
            }
        }
        ssx3_game_luno::lunovm::call_register_dtor(c, result_reg, REG_DTOR_FLAGS)?;
        Ok(())
    })
}

/// `void WScriptMan_OnObjectTrigger(WScriptMan* this, void* source, TriggerVolume* volume,
/// Object* obj)` (0x30a060): an object entered a trigger volume. The object's id (vtable slot 7)
/// becomes the manager's current word, the trigger, source and volume are recorded; an object
/// that says so (slot 8) posts the trigger event, unless it is a rider that has finished while
/// the game is not in event mode 4 (then nothing else happens and the previous current word is
/// put back). Then the trigger's function runs, its effect (if any) is played at 0.5 (slot 41),
/// the previous current word is put back and the trigger state is cleared.
pub fn wscript_man_on_object_trigger(
    c: &mut Cpu,
    this: u32,
    source: u32,
    volume: u32,
    obj: u32,
) -> R<()> {
    let previous = read_wscript_man(c, this, |m| m.being);
    // The id slot still sees the caller's argument registers.
    gvcall(c, obj, 0, OBJ_SLOT_ID, &[source, volume, obj])?;
    let id = v0_64(c) as u32;
    let trigger = rd32(c, volume + VOLUME_TRIGGER);
    with_wscript_man(c, this, |m| {
        m.being = id as i32;
        m.collide_info = source;
        m.inst = trigger;
        m.intersect_info = volume;
    });
    gvcall(c, obj, 0, OBJ_SLOT_POSTS_EVENT, &[])?;
    let posts = v0_64(c) != 0;
    let mut run = true;
    if posts {
        let app = rd32(c, SSX_APP);
        let game = rd32(c, app + APP_GAME);
        let mode = c.read_object::<GameModule, _>(game, |g| g.current_state_id as u32);
        if mode != EVENT_MODE_RIDER {
            let finished = if obj == 0 {
                // No object: the old body read the word at address 0x480 (not a rider).
                rd32(c, RIDER_FINISHED_ADDR) != 0
            } else {
                let rider = obj.wrapping_sub(OBJ_RIDER_DELTA);
                read_rider(c, rider, |x| x.did_not_finish) != 0
            };
            if finished {
                with_wscript_man(c, this, |m| m.being = previous);
                run = false;
            }
        }
        if run {
            let trigger = read_wscript_man(c, this, |m| m.inst);
            let trigger_id = rd32(c, trigger + TRIGGER_ID);
            call_post_trigger_event(c, this, trigger_id)?;
        }
    }
    if run {
        run_trigger_func(c, this)?;
        let trigger = read_wscript_man(c, this, |m| m.inst);
        let effect = rd32(c, trigger + TRIGGER_EFFECT);
        if effect != 0 {
            c.f[12] = HALF_F32;
            gvcall(c, effect, EFFECT_VTABLE, EFFECT_SLOT_PLAY, &[effect])?;
        }
        with_wscript_man(c, this, |m| m.being = previous);
    }
    with_wscript_man(c, this, |m| {
        m.inst = 0;
        m.collide_info = 0;
        m.intersect_info = 0;
    });
    Ok(())
}

/// The object's controller (`+0xc`), its vtable (at `+0xc`) slots 20 (handles focus itself), 22
/// (focus leave), 35 (default focus leave), its kind (`+0x10`, 6 = passive) and its owner
/// (`+0x18`).
const OBJ_CONTROLLER: u32 = 0xc;
const CTL_VTABLE: u32 = 0xc;
const CTL_SLOT_HANDLES_FOCUS: u32 = 20;

// --- List n6-wscript-wscriptman-4: saving, shutdown, commands, mission commands. ---------------

/// `cWScriptCache_GetData(cache, index)`.
#[cfg(test)]
const CACHE_GET_DATA: u32 = 0x003a_ca38;
/// `cLunoTable_Write(table, stream, data)`.
#[cfg(test)]
const LUNO_TABLE_WRITE: u32 = 0x0022_57e0;
/// `Avalanche_DestroyAll(man)`.
const AVALANCHE_DESTROY_ALL: u32 = 0x002d_9b40;
/// `cWorldCache_StreamerGetSectionCount(info)`.
#[cfg(test)]
const STREAMER_SECTION_COUNT: u32 = 0x003a_9800;
/// `World_GetSectionShutdownFuncs(world, section)` and its count.
#[cfg(test)]
const SECTION_SHUTDOWN_FUNCS: u32 = 0x003a_6bd8;
#[cfg(test)]
const SECTION_SHUTDOWN_COUNT: u32 = 0x003a_6ba8;
/// `EA_MemFree(p)`.
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
/// `StrHash(name)`.
const STR_HASH: u32 = 0x0031_7670;
/// `WScriptProcess_NextTask(process)`.
const PROCESS_NEXT_TASK: u32 = 0x0030_7e10;
#[cfg(test)]
const MAN_START_PROCESS: u32 = 0x0030_9750;
#[cfg(test)]
const MAN_STOP_PROCESS: u32 = 0x0030_9798;
#[cfg(test)]
const MAN_PROCESS_COMMAND: u32 = 0x0030_a728;
#[cfg(test)]
const MAN_GET_CURRENT_MISSION: u32 = 0x0030_aeb8;
#[cfg(test)]
const EVENT_QUEUE_PUSH: u32 = 0x0030_c7c0;
#[cfg(test)]
const MAN_MISSION_TYPE2_ACTIVE: u32 = 0x0030_b8c0;
/// The BE mission interface queries (`iface, id`).
const MC_QUERY_FLAG1: u32 = 0x0015_3dd0;
const MC_QUERY_FLAG0: u32 = 0x0015_3e28;
const MC_QUERY_FLAG2: u32 = 0x0015_3e80;
const MC_QUERY_COMPLETE: u32 = 0x0015_3d78;
const MC_QUERY_PREREQ: u32 = 0x0015_3fd8;
#[cfg(test)]
const MC_QUERY_FLAG4: u32 = 0x0015_3ed8;
/// `BEMissionInt_IsCollected(iface, 0, index, pool id)`.
const MISSION_IS_COLLECTED: u32 = 0x0015_38e8;
/// The sound system's mission calls (`audio, id`).
#[cfg(test)]
const AUDIO_ON_MISSION_START: u32 = 0x0029_d6e0;
#[cfg(test)]
const AUDIO_ON_MISSION_ABORT: u32 = 0x0029_dbb0;

const CLASS_SCRIPT5: u32 = 5;
const EVENT_AIR: u32 = 0x7_0002;
/// The slot of a stream's write method.
const STREAM_SLOT_WRITE: u32 = 1;
const TABLE_COUNT: u32 = 50;
/// The plain state block written first.
const STATE_SIZE: u32 = 0x28c;

const SECTION_TYPE_SHUTDOWN: u32 = 3;

/// The game-path flag byte and the mission-mode byte.
const GAME_PATH_BYTE: u32 = 0x0053_5c11;
const MISSION_MODE_BYTE: u32 = 0x0053_5c10;
const MISSION_MODE: u32 = 4;
/// The players block word that is 1 while a race runs.
#[cfg(test)]
const PLAYERS_RACE_STATE: u32 = 0x7c;
/// The object's active node (`+0xc`); its vtable (`+0xc`) slot 1 is the destructor.
const OBJ_ACTIVE_NODE: u32 = 0xc;
const DEAD_NODE_NAME: u32 = 0x0049_0000 - 0x6948;
const DEAD_NODE_SIZE: u32 = 0x1c;

/// `void WScriptMan_FocusEnter(WScriptMan* man, WorldObj* obj)` (0x30a3a0): a controller that
/// handles focus itself (slot 20) gets slot 21 with the object; without a controller an object
/// of scripted type (3) runs its script 1 if it has one. The controller is read afresh from the
/// object at each step, as the old body did.
pub fn wscript_man_focus_enter(c: &mut Cpu, man: u32, obj: u32) -> R<()> {
    let ctl = rd32(c, obj + OBJ_CONTROLLER);
    if ctl != 0 {
        gvcall(c, ctl, CTL_VTABLE, CTL_SLOT_HANDLES_FOCUS, &[ctl])?;
        if v0_64(c) != 0 {
            let ctl = rd32(c, obj + OBJ_CONTROLLER);
            gvcall(c, ctl, CTL_VTABLE, CTL_SLOT_FOCUS_ENTER, &[obj])?;
        }
        return Ok(());
    }
    let world = read_wscript_man(c, man, |m| m.world);
    let id = c.lbu(obj + OBJ_SCRIPT_ID) as u32;
    let scripts = world_script_cache(c, world);
    let record = cache_entry_at(read_cache(c, scripts).entries, id);
    if read_cache_entry(c, record, |e| e.state) as i32 as u32 != RECORD_TYPE_SCRIPTED {
        return Ok(());
    }
    call_wscript_man_has_obj_script1(c, man, obj)?;
    if v0_64(c) != 0 {
        call_wscript_man_run_obj_script1(c, man, obj)?;
    }
    Ok(())
}
const CTL_SLOT_FOCUS_ENTER: u32 = 21;

/// The active, idle and add lists, in the order the unlink and the mission lookup search them.
const LISTS_ACTIVE_IDLE_ADD: [u32; 3] = [
    WScriptMan::ACTIVE_LIST,
    WScriptMan::IDLE_LIST,
    WScriptMan::ADD_LIST,
];

/// One write through the stream's vtable (slot 1): `(buffer, size)`, plus the fourth word the
/// caller left in `a3` where the old body set one.
fn stream_write(c: &mut Cpu, stream: u32, args: &[u32]) -> R<u32> {
    gvcall(c, stream, 0, STREAM_SLOT_WRITE, args)
}

/// `void WScriptMan_SaveState(WScriptMan* this, cPbStream* stream)` (0x30bb10): the first 0x28c
/// bytes, the collect set, both process lists, then the number of live Luno tables and, for each,
/// its index and the table (with the script cache's data of that index). The stream reads the
/// state block (the manager's words and the menu queue) through a window into the two objects.
pub fn wscript_man_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    c.peek_span(this, STATE_SIZE, |c| {
        stream_write(c, stream, &[this, STATE_SIZE])
    })?;
    let set = this.wrapping_add(WScriptMan::COLLECT_POOL);
    call_wscript_man_collect_set_save(c, set, stream)?;
    let active = this.wrapping_add(WScriptMan::ACTIVE_LIST);
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, SAVE_PROCESS_LIST, [this, active, stream])?;
    let front = this.wrapping_add(WScriptMan::ADD_LIST);
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, SAVE_PROCESS_LIST, [this, front, stream])?;
    let live = read_wscript_man(c, this, |m| {
        m.global_tables.iter().filter(|&&t| t != 0).count() as u32
    });
    scratch::lend(c, 0x10, |c, buf| {
        wr32(c, buf, live);
        stream_write(c, stream, &[buf, 4])?;
        wr32(c, buf + 4, 0);
        for j in 0..TABLE_COUNT {
            let table = global_table(c, this, j);
            if table != 0 {
                stream_write(c, stream, &[buf + 4, 4])?;
                let world = read_wscript_man(c, this, |m| m.world);
                let cache = world_script_cache(c, world);
                let data =
                    ssx3_game_world::wscriptcache::call_c_wscript_cache_get_data(c, cache, j)?;
                let table = global_table(c, this, j);
                ssx3_game_luno::lunovm::call_table_write(c, table, stream, data)?;
            }
            wr32(c, buf + 4, j + 1);
        }
        Ok(())
    })
}

/// `void WScriptMan_SaveProcessList(WScriptMan*, WScriptProcessList* list, Stream* stream)`
/// (0x30bc80): the number of processes, then for each its script id and its state.
pub fn wscript_man_save_process_list(c: &mut Cpu, list: u32, stream: u32) -> R<()> {
    let count = call_wscript_process_list_count(c, list)?;
    scratch::lend(c, 0x10, |c, buf| {
        wr32(c, buf, count);
        stream_write(c, stream, &[buf, 4])?;
        let mut node = process_list_head(c, list);
        while node != 0 {
            let id = read_process(c, node, |p| p.process_id);
            wr32(c, buf + 4, id);
            stream_write(c, stream, &[buf + 4, 4, id])?;
            crate::wscriptprocess::call_process_save_state(c, node, stream)?;
            node = process_next(c, node);
        }
        Ok(())
    })
}

/// Run the script function of `class` for `key` (`WScriptMan_RunObjScript1`/`RunKillScript`):
/// publish `key` as the running id, look the function up and call it with a frame cell holding
/// the handle when there is one, then clear the running id.
fn run_class_script(c: &mut Cpu, man: u32, key: u32, class: u32) -> R<()> {
    let cache = with_wscript_man(c, man, |m| {
        m.inst = key;
        m.world
    });
    crate::object_script::call_world_get_object_script_func(c, cache, key, class)?;
    let func = v0_64(c);
    if func != NO_SCRIPT {
        scratch::lend(c, 0x10, |c, cell| {
            wr32(c, cell, func as u32);
            call_wscript_man_call_func(c, man, cell)
        })?;
    }
    with_wscript_man(c, man, |m| m.inst = 0);
    Ok(())
}

/// `void WScriptMan_RunObjScript1(WScriptMan* man, WObj* obj)` (0x30a298).
pub fn wscript_man_run_obj_script1(c: &mut Cpu, man: u32, obj: u32) -> R<()> {
    run_class_script(c, man, obj, CLASS_SCRIPT1)
}

/// `void WScriptMan_RunKillScript(WScriptMan* man, int id)` (0x30a5c0).
pub fn wscript_man_run_kill_script(c: &mut Cpu, man: u32, id: u32) -> R<()> {
    run_class_script(c, man, id, CLASS_KILL)
}

/// `bool WScriptMan_HasObjScript5(WScriptMan* man, int id)` (0x30a660).
pub fn wscript_man_has_obj_script5(c: &mut Cpu, man: u32, id: u32) -> R<bool> {
    script_exists(c, man, id, CLASS_SCRIPT5)
}

/// `void WScriptMan_PostAirEvent(WScriptMan* this)` (0x3098b0).
pub fn wscript_man_post_air_event(c: &mut Cpu, this: u32) {
    post_event(c, this, EVENT_AIR, 0, 0);
}

/// `int WScriptProcessList_Count(WScriptProcessList* this)` (0x30b228).
pub fn wscript_process_list_count(c: &mut Cpu, this: u32) -> u32 {
    let mut n = 0u32;
    let mut node = process_list_head(c, this);
    while node != 0 {
        n = n.wrapping_add(1);
        node = process_next(c, node);
    }
    n
}

/// `int WScriptMan_CollectSetSave(cCollectPool* set, cPbStream* stream)` (0x30c6c8):
/// `stream->write(set, 0x10c)`, with the stream in `a3` as the old body left it. The stream reads
/// the pool through a window.
pub fn wscript_man_collect_set_save(c: &mut Cpu, set: u32, stream: u32) -> R<u32> {
    c.peek_span(set, CS_SIZE, |c| {
        gvcall(c, stream, 0, STREAM_SLOT_WRITE, &[set, CS_SIZE, stream])
    })
}

/// `WScriptProcess* WScriptProcessList_FindByName(list, name)` (0x30b350): the node whose id
/// is the name's hash (the hash function is handed the name in `a1` too).
pub fn wscript_process_list_find_by_name(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let hash = gcall(c, STR_HASH, [name, name])?;
    call_wscript_process_list_find_by_id(c, this, hash)
}

/// `void WScriptMan_UnlinkProcess(WScriptMan* this, WScriptProcess* node)` (0x3096f0): take
/// `node` out of the first of the active, inactive and front lists that holds it.
pub fn wscript_man_unlink_process(c: &mut Cpu, this: u32, node: u32) -> R<()> {
    for list in LISTS_ACTIVE_IDLE_ADD {
        call_wscript_process_list_remove(c, this.wrapping_add(list), node)?;
        if v0_64(c) != 0 {
            break;
        }
    }
    Ok(())
}

/// `void WScriptMan_CallFuncOnInstance(WScriptMan* this, u8* handle, int value)` (0x309d20):
/// as `CallFunc`, with the running id (`+0x290`) set to `value` meanwhile.
pub fn wscript_man_call_func_on_instance_2(
    c: &mut Cpu,
    this: u32,
    handle: u32,
    value: u32,
) -> R<()> {
    scratch::lend(c, 0x30, |c, buf| {
        let (arg_reg, result_reg, out) = (buf, buf + 0x10, buf + 0x20);
        let saved = with_wscript_man(c, this, |m| std::mem::replace(&mut m.inst, value));
        set_section_function(c, this, handle, arg_reg)?;
        let section = c.lbu(handle) as u32;
        wr32(c, buf + 0x18, 0);
        wr32(c, buf + 0x10, 0);
        let table = global_table(c, this, section);
        ssx3_game_luno::lunovm::call_pass_through_2224a8(c, out)?;
        ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, table, result_reg)?;
        with_wscript_man(c, this, |m| m.inst = saved);
        ssx3_game_luno::lunovm::call_register_dtor(c, result_reg, REG_DTOR_FLAGS)?;
        Ok(())
    })
}

/// `void WScriptMan_Shutdown(WScriptMan* this)` (0x309f18): destroy the Avalanche objects, reset
/// the collect set, then run the shutdown functions of every world section of type 3 with the
/// busy state cleared (and the current id set to -1, put back after).
pub fn wscript_man_shutdown(c: &mut Cpu, this: u32) -> R<()> {
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, AVALANCHE_DESTROY_ALL, [this])?;
    let set = this.wrapping_add(WScriptMan::COLLECT_POOL);
    call_wscript_man_reset_collect_set(c, set)?;
    let (saved_id, world) = with_wscript_man(c, this, |m| {
        let saved = std::mem::replace(&mut m.being, -1);
        clear_call_state(m);
        (saved, m.world)
    });
    let cache = world_cache(c, world);
    ssx3_game_world::view_streaming::call_section_count(c, streamer(cache))?;
    let sections = v0_64(c) as i64;
    let mut i: i32 = 0;
    if sections > 0 {
        loop {
            let world = read_wscript_man(c, this, |m| m.world);
            let scripts = world_script_cache(c, world);
            let record = cache_entry_at(read_cache(c, scripts).entries, i as u32);
            let kind = read_cache_entry(c, record, |e| e.state) as i32 as u32;
            if kind == SECTION_TYPE_SHUTDOWN {
                let funcs = ssx3_game_world::world::call_world_get_section_shutdown_funcs(
                    c, world, i as u32,
                )?;
                if funcs != 0 {
                    let world = read_wscript_man(c, this, |m| m.world);
                    ssx3_game_world::world::call_world_get_section_shutdown_func_count(
                        c, world, i as u32,
                    )?;
                    let n = v0_64(c);
                    if (n as i64) > 0 {
                        let mut left = n as u32;
                        let mut func = funcs;
                        loop {
                            call_wscript_man_call_func(c, this, func)?;
                            left = left.wrapping_sub(1);
                            func = func.wrapping_add(4);
                            if left == 0 {
                                break;
                            }
                        }
                    }
                }
            }
            i = i.wrapping_add(1);
            if !((i as i64) < sections) {
                break;
            }
        }
    }
    with_wscript_man(c, this, |m| {
        m.being = saved_id;
        clear_call_state(m);
    });
    Ok(())
}

/// The call fields the shutdown clears: the instance, the collide and intersect infos, the
/// current process and the current task.
fn clear_call_state(m: &mut WScriptMan) {
    m.inst = 0;
    m.collide_info = 0;
    m.intersect_info = 0;
    m.current_process = 0;
    m.current_task = 0;
}

/// The process of `id` (`-1`: the current process) found in the list at `list`.
fn command_target(c: &mut Cpu, this: u32, id: u32, list: u32) -> R<u32> {
    if id != u32::MAX {
        return call_wscript_process_list_find_by_id(c, this.wrapping_add(list), id);
    }
    Ok(read_wscript_man(c, this, |m| m.current_process))
}

/// `void WScriptMan_ProcessCommand(WScriptMan* this, u32 id, int kind)` (0x30a728): kind 1 starts
/// an inactive process, 0 stops an active one, 2 ends its task and 18 terminates it; `id == -1`
/// is the current process.
pub fn wscript_man_process_command(c: &mut Cpu, this: u32, id: u32, kind: u32) -> R<()> {
    match kind as i32 {
        1 => {
            let node = command_target(c, this, id, WScriptMan::IDLE_LIST)?;
            if node != 0 {
                call_wscript_man_start_process(c, this, node)?;
            }
        }
        0 => {
            let node = command_target(c, this, id, WScriptMan::ACTIVE_LIST)?;
            if node != 0 {
                call_wscript_man_stop_process(c, this, node)?;
            }
        }
        2 => {
            let node = command_target(c, this, id, WScriptMan::ACTIVE_LIST)?;
            if node != 0 {
                // Stays on `gcall`: a test's fake records the argument a direct call would drop.
                gcall(c, PROCESS_NEXT_TASK, [node, node])?;
            }
        }
        0x12 => {
            let node = command_target(c, this, id, WScriptMan::ACTIVE_LIST)?;
            if node != 0 {
                call_wscript_process_terminate(c, node)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The manager's current task (`task`) or current process.
fn current_slot(m: &mut WScriptMan, task: bool) -> &mut u32 {
    if task {
        &mut m.current_task
    } else {
        &mut m.current_process
    }
}

/// Run a Luno function (`data`) with `obj` as the current task (`task`) or process and the
/// running id kept, on the owner's table (a table made for the call and deleted after when there
/// is none); a task's owner is its process.
fn run_script(c: &mut Cpu, man: u32, task: bool, obj: u32, data: u32) -> R<()> {
    scratch::lend(c, 0x30, |c, buf| {
        let (arg_reg, result_reg, out) = (buf, buf + 0x10, buf + 0x20);
        let (saved_current, saved_id) = with_wscript_man(c, man, |m| {
            (std::mem::replace(current_slot(m, task), obj), m.inst)
        });
        ssx3_game_luno::lunovm::call_register_set_raw(c, arg_reg, data, 0)?;
        wr32(c, buf + 0x18, 0);
        wr32(c, buf + 0x10, 0);
        ssx3_game_luno::lunovm::call_pass_through_2224a8(c, out)?;
        let cur = read_wscript_man(c, man, |m| {
            if task {
                m.current_task
            } else {
                m.current_process
            }
        });
        let process = if task {
            read_task(c, cur, |t| t.process)
        } else {
            cur
        };
        let owner = read_process(c, process, |p| p.local);
        if owner != 0 {
            ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, owner, result_reg)?;
        } else {
            let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                4,
                LUNO_TABLE_NAME,
                ALLOC_FLAGS,
                0,
            )?;
            let table = ssx3_game_luno::lunovm::call_table_ctor(c, mem, 8)?;
            let made = v0_64(c) != 0;
            ssx3_game_luno::lunovm::call_vm_call(c, out, arg_reg, table, result_reg)?;
            if made {
                ssx3_game_luno::lunovm::call_table_dtor(c, table, DELETE_FLAGS)?;
            }
        }
        with_wscript_man(c, man, |m| {
            m.inst = saved_id;
            *current_slot(m, task) = saved_current;
        });
        ssx3_game_luno::lunovm::call_register_dtor(c, result_reg, REG_DTOR_FLAGS)?;
        Ok(())
    })
}

/// `void WScriptMan_CallProcessFunc(WScriptMan* this, WScriptProcess* obj, u8* data)` (0x30ac98).
pub fn wscript_man_call_process_func(c: &mut Cpu, this: u32, obj: u32, data: u32) -> R<()> {
    run_script(c, this, false, obj, data)
}

/// `void WScriptMan_CallTaskFunc(WScriptMan* this, WScriptTask* obj, u8* data)` (0x30ada8).
pub fn wscript_man_call_task_func(c: &mut Cpu, this: u32, obj: u32, data: u32) -> R<()> {
    run_script(c, this, true, obj, data)
}

/// `int WScriptMan_GetEventArg(WScriptMan* this, _, int which)` (0x30af08): the field `which`
/// (0..15, third argument) of the current trick's flag record (`+0x29c`); 0 for no record, an
/// out-of-range index or the unused index 12.
pub fn wscript_man_get_event_arg(c: &mut Cpu, this: u32, which: u32) -> u32 {
    let rec = read_wscript_man(c, this, |m| m.trick_def);
    if rec == 0 || which >= 16 {
        return 0;
    }
    // (word offset, shift, mask) of the bit-field extractors.
    const FIELDS: [(u32, u32, u32); 16] = [
        (0, 0, 0x7),
        (0, 3, 0xf),
        (0, 7, 0x7),
        (0, 10, 0x3),
        (0, 12, 0xf),
        (0, 0, 0), // 5: the halfword at +2
        (0, 19, 0x7),
        (0, 22, 0x3f),
        (0, 28, u32::MAX),
        (4, 0, 0x7),
        (4, 3, 0x7f),
        (4, 10, 0x1),
        (0, 0, 0), // 12: none
        (4, 18, 0x3),
        (0, 0, 0), // 14: the byte at +7
        (4, 20, 0xf),
    ];
    match which {
        5 => c.lhu(rec + 2) as u32 & 0x7,
        12 => 0,
        14 => c.lbu(rec + 7) as u32 & 0x7,
        _ => {
            let (off, shift, mask) = FIELDS[which as usize];
            (rd32(c, rec + off) >> shift) & mask
        }
    }
}
#[cfg(test)]
const WM_TRICK: u32 = 0x29c;

/// `void WScriptMan_CollectSetAddItems(pool, int* ids, int n)` (0x30c4a8): append each valid
/// (not -1) instance id to the pool and, on a game path or when the mission interface says the
/// entry is collected, respawn the instance: its active node is deleted and a dead node made.
pub fn wscript_man_collect_set_add_items(c: &mut Cpu, pool: u32, ids: u32, n: u32) -> R<()> {
    let library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_MISSION])?;
    let mut left = n as i32;
    if left <= 0 {
        return Ok(());
    }
    let mut ids = ids;
    while left != 0 {
        let id = rd32(c, ids);
        if id != u32::MAX {
            let count = read_collect_pool(c, pool, |p| p.num_inst_ids) as u32;
            if (count as usize) < CollectPool::MAX_INST_IDS {
                with_collect_pool(c, pool, |p| p.inst_ids[count as usize] = id);
            } else {
                // A full pool (never in the game): the old store past the array.
                spill32(c, pool.wrapping_add(count << 2).wrapping_add(CS_ITEMS), id);
            }
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            gcall(
                c,
                BE_LIBRARY_GET_INTERFACE,
                [library, BE_INTERFACE_NEW_RACE],
            )?;
            if c.lbu(GAME_PATH_BYTE) == 0 {
                let (count, pool_id) =
                    read_collect_pool(c, pool, |p| (p.num_inst_ids as u32, p.pool_id));
                // Stays on `gcall`: a test's fake records the argument a direct call would drop.
                gcall(c, MISSION_IS_COLLECTED, [iface, 0, count, pool_id])?;
                if v0_64(c) != 0 {
                    let id = rd32(c, ids);
                    respawn_instance(c, id)?;
                }
            } else {
                let id = rd32(c, ids);
                respawn_instance(c, id)?;
            }
            with_collect_pool(c, pool, |p| p.num_inst_ids = p.num_inst_ids.wrapping_add(1));
        }
        left = left.wrapping_sub(1);
        ids = ids.wrapping_add(4);
    }
    Ok(())
}

/// Replace the world instance of the packed reference `id` (section in the low byte, slot above)
/// by a dead node: delete its active node through the virtual destructor (flags 3), allocate a
/// `DeadNode` and construct it for the object.
fn respawn_instance(c: &mut Cpu, id: u32) -> R<()> {
    let obj = find_instance(c, id);
    let node = rd32(c, obj + OBJ_ACTIVE_NODE);
    if node != 0 {
        gvcall(c, node, EFFECT_VTABLE, 1, &[DELETE_FLAGS])?;
    }
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let mem = gcall(
        c,
        EA_MEM_ALLOC_NAMED,
        [DEAD_NODE_SIZE, DEAD_NODE_NAME, ALLOC_FLAGS, 0],
    )?;
    call_dead_node_ctor(c, mem, obj)?;
    Ok(())
}

/// `void RiderModel_dtor(RiderModel* this, int flags)` (0x30d540, `cAnimModel::~cAnimModel`):
/// free the inverse matrices (`+0x38`); when there are parts (`+0xc`), for each of the four LOD
/// slots free its table (`+0x44 + 8k`) and, per part (88 bytes) and variant (16 bytes, `+0x1c`
/// of the part's slot), the blend table, the model (through the graphics manager's purge slot)
/// and the refs; then release the texture ids, free the plain buffers and, with bit 0 of
/// `flags`, delete the object.
pub fn rider_model_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    const MSG: &str = "RiderModel_dtor: parts or refs array missing or entry past its block";
    let free = |c: &mut Cpu, p: u32| -> R<()> {
        if p != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, p)?;
        }
        Ok(())
    };
    // The part `j`'s refs of LOD slot `k`, read again at each use (the callees can change them).
    let lod_refs = |c: &mut Cpu, j: i32, k: usize| -> u32 {
        let parts = read_model(c, this, |m| m.parts);
        read_record(c, parts, j as u32, |p: &ModelPart| p.lods[k].refs).unwrap_or_else(|| {
            (c.hooks.fatal)(c, RIDER_MODEL_DTOR, MSG);
            0
        })
    };
    // The ref of variant `v` in `refs`.
    let lod_ref = |c: &mut Cpu, refs: u32, v: i32| -> (u32, u32) {
        read_record(c, refs, v as u32, |r: &LodRef| (r.part, r.blend_table)).unwrap_or_else(|| {
            (c.hooks.fatal)(c, RIDER_MODEL_DTOR, MSG);
            (0, 0)
        })
    };
    let p = read_model(c, this, |m| m.inv_default_matrices);
    let gfx = rd32(c, GFX_MAN);
    free(c, p)?;
    let flags = flags & 1;
    if read_model(c, this, |m| m.parts) != 0 {
        for k in 0..4usize {
            let table = read_model(c, this, |m| m.lod_info[k][1]);
            free(c, table)?;
            let groups = read_model(c, this, |m| m.num_parts);
            if groups > 0 {
                let mut j: i32 = 0;
                loop {
                    let variants = read_model(c, this, |m| m.num_lod_refs);
                    if variants > 0 {
                        let mut v: i32 = 0;
                        loop {
                            let refs = lod_refs(c, j, k);
                            let (_, blend) = lod_ref(c, refs, v);
                            free(c, blend)?;
                            let refs = lod_refs(c, j, k);
                            let (model, _) = lod_ref(c, refs, v);
                            gvcall(c, gfx, GFX_VTABLE, GFX_SLOT_PURGE, &[model])?;
                            let refs = lod_refs(c, j, k);
                            let (model, _) = lod_ref(c, refs, v);
                            free(c, model)?;
                            let variants = read_model(c, this, |m| m.num_lod_refs);
                            v = v.wrapping_add(1);
                            if !(v < variants) {
                                break;
                            }
                        }
                    }
                    let refs = lod_refs(c, j, k);
                    free(c, refs)?;
                    let groups = read_model(c, this, |m| m.num_parts);
                    j = j.wrapping_add(1);
                    if !(j < groups) {
                        break;
                    }
                }
            }
        }
    }
    if read_model(c, this, |m| m.texture_refs) != 0 {
        let count = read_model(c, this, |m| m.num_texture_refs);
        let mut i: i32 = 0;
        let mut off: u32 = 0;
        if count > 0 {
            loop {
                let textures = read_model(c, this, |m| m.texture_refs);
                let id = rd32(c, textures.wrapping_add(off));
                if (id as i32) >= 0 {
                    gvcall(c, gfx, GFX_VTABLE, GFX_SLOT_REMOVE_TEXTURE, &[id])?;
                }
                let count = read_model(c, this, |m| m.num_texture_refs);
                i = i.wrapping_add(1);
                off = off.wrapping_add(RM_TEXTURE_SIZE);
                if !(i < count) {
                    break;
                }
            }
        }
    }
    for field in RM_PLAIN_BUFFERS {
        let p = read_model(c, this, field);
        free(c, p)?;
    }
    // The destructor ends the model's typed life.
    c.release_object(this);
    if flags != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}
const RIDER_MODEL_DTOR: u32 = 0x0030_d540;
const RM_TEXTURE_SIZE: u32 = 0xc;
/// The buffers freed last, in order: skeleton matrices (and scaled), bones, parts, part index,
/// morph channels, texture refs, local positions, local rotations, bone channel index.
const RM_PLAIN_BUFFERS: [fn(&AnimModel) -> u32; 10] = [
    |m| m.skel_matrices,
    |m| m.skel_matrices_scaled,
    |m| m.bones,
    |m| m.parts,
    |m| m.part_index,
    |m| m.morph_channels,
    |m| m.texture_refs,
    |m| m.local_pos,
    |m| m.local_rot,
    |m| m.bone_channel_index,
];
/// `cGraphicsMan_TheGraphicsMan` (`gp + 0x2a90`), its vtable pointer (`+0x10d8`) and the purge and
/// remove-texture slots (`0x380`, `0x190` over 8).
const GFX_MAN: u32 = 0x004a_30f0 + 0x2a90;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_SLOT_PURGE: u32 = 0x70;
const GFX_SLOT_REMOVE_TEXTURE: u32 = 0x32;

// --- The mission command. ----------------------------------------------------------------------

#[cfg(test)]
const MC_MODE: u32 = 0x2ac;
#[cfg(test)]
const MC_MISSION_ID: u32 = 0x20;
const MC_MISSION_VTABLE: u32 = 0x5c;
/// The mission methods' vtable slots (start, stop, abort, restart) and the lists searched.
const MC_SLOT_START: u32 = 0x88 / 8;
const MC_SLOT_STOP: u32 = 0x10 / 8;
const MC_SLOT_ABORT: u32 = 0x98 / 8;
const MC_SLOT_RESTART: u32 = 0xa0 / 8;

/// A mission method (`start`/`stop`/`abort`/`restart`, commands 3/4/5/17): the mission `id` (-1:
/// the current one) is looked up in the active list and, if `also_inactive`, in the inactive one;
/// its vtable method runs. Start and abort then tell the sound system.
fn mission_method(
    c: &mut Cpu,
    man: u32,
    id: u32,
    current: u32,
    slot: u32,
    also_inactive: bool,
) -> R<()> {
    let mut mission = current;
    if id != u32::MAX {
        let active = man.wrapping_add(WScriptMan::ACTIVE_LIST);
        mission = call_wscript_process_list_find_mission_by_id(c, active, id)?;
        if mission == 0 && also_inactive {
            let idle = man.wrapping_add(WScriptMan::IDLE_LIST);
            mission = call_wscript_process_list_find_mission_by_id(c, idle, id)?;
        }
    }
    if mission == 0 {
        return Ok(());
    }
    gvcall(c, mission, MC_MISSION_VTABLE, slot, &[])?;
    match slot {
        MC_SLOT_START => {
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            ssx3_game_sound::soundsys_30::call_ssx_audio_system_on_mission_end(c, audio, id)?;
        }
        MC_SLOT_ABORT => {
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            ssx3_game_sound::soundsys_2::call_on_mission_abort(c, audio, 0)?;
        }
        _ => {}
    }
    Ok(())
}

/// The mission `id`, or the current mission's id for -1 (-1 stays when there is none).
fn mission_id(c: &mut Cpu, id: u32, current: u32) -> u32 {
    if id == u32::MAX && current != 0 {
        return read_process(c, current, |p| p.process_id);
    }
    id
}

/// `int WScriptMan_MissionCommand(WScriptMan* man, int id, int cmd, int ctx)` (0x30a868): mission
/// command `cmd` on mission `id` (-1: the current one) under context `ctx` (-1: keep). Unless
/// `cmd` is 15 or 19 it needs the mission game mode and a running race (else 0). 0-2 and 18 go to
/// `ProcessCommand`, 8, 9 and 11 to the event queue (unless the replay is in 1..9), 3, 4, 5 and 17
/// run the mission's methods and 12-16 and 19 ask the BE mission interface. The context is put
/// back; the answer is 0 or 1.
pub fn wscript_man_mission_command(c: &mut Cpu, man: u32, id: u32, cmd: u32, ctx: u32) -> R<u32> {
    let forced = cmd == 15 || cmd == 19;
    let library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, BE_INTERFACE_NEW_RACE],
    )?;
    if !forced {
        if c.lbu(MISSION_MODE_BYTE) as u32 != MISSION_MODE {
            return Ok(0);
        }
        let app = rd32(c, SSX_APP);
        let game = rd32(c, app + APP_GAME);
        let players = c.read_object::<GameModule, _>(game, |g| g.ai);
        if c.read_object::<Ai, _>(players, |a| a.players_allocated as u32) != 1 {
            return Ok(0);
        }
    }
    let saved = with_wscript_man(c, man, |m| {
        let saved = m.being;
        if ctx != u32::MAX {
            m.being = ctx as i32;
        }
        saved
    });
    match cmd {
        0 | 1 | 2 | 18 => {
            call_wscript_man_process_command(c, man, id, cmd)?;
        }
        8 | 9 | 11 => {
            let app = rd32(c, SSX_APP);
            let game = rd32(c, app + APP_GAME);
            let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
            let busy = is_playback(replay_state(c, replay));
            if !busy {
                let current = read_wscript_man(c, man, |m| m.being) as u32;
                let queue = man.wrapping_add(WScriptMan::MENU_QUEUE);
                call_wscript_man_event_queue_push(c, queue, id, cmd, current)?;
            }
        }
        _ => {}
    }
    call_wscript_man_get_current_mission(c, man)?;
    let current = c.g[V0][0] as u32;
    let library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_MISSION])?;
    let mut answer = 0u32;
    match cmd {
        3 => mission_method(c, man, id, current, MC_SLOT_START, true)?,
        4 => mission_method(c, man, id, current, MC_SLOT_STOP, false)?,
        5 => mission_method(c, man, id, current, MC_SLOT_ABORT, false)?,
        17 => mission_method(c, man, id, current, MC_SLOT_RESTART, true)?,
        12 | 13 | 14 | 15 | 19 => {
            let id = mission_id(c, id, current);
            if id != u32::MAX {
                let query = match cmd {
                    12 => MC_QUERY_FLAG1,
                    13 => MC_QUERY_FLAG0,
                    14 => MC_QUERY_FLAG2,
                    15 => MC_QUERY_COMPLETE,
                    _ => MC_QUERY_PREREQ,
                };
                gcall(c, query, [iface, id])?;
                let v = v0_64(c);
                answer = if cmd == 19 {
                    (v == u64::MAX) as u32
                } else {
                    (v != 0) as u32
                };
            }
        }
        16 => {
            let id = mission_id(c, id, current);
            if id != u32::MAX {
                let mode = read_wscript_man(c, man, |m| m.local_mission_cmd);
                if mode != 1 {
                    ssx3_game_fe::festatesmisc::call_wscript_is_mission_type2_active_a(c, man)?;
                    if v0_64(c) == 0 {
                        ssx3_game_be::beintmission::call_be_mission_int_get_mission_flag4(
                            c, iface, id,
                        )?;
                        answer = (v0_64(c) != 0) as u32;
                    }
                }
            }
        }
        _ => {}
    }
    with_wscript_man(c, man, |m| m.being = saved);
    Ok(answer)
}

// --- List n6-wscript-wscriptman-5: mission lookups and requests, process lifetime, the gate. --

/// `WScriptMan_CallProcessFunc(man, obj, data)` / `WScriptMan_CallTaskFunc(man, obj, data)`.
#[cfg(test)]
const MAN_CALL_PROCESS_FUNC: u32 = 0x0030_ac98;
#[cfg(test)]
const MAN_CALL_TASK_FUNC: u32 = 0x0030_ada8;
/// `WScriptMan_StaticInit(init, prio)`.
#[cfg(test)]
const STATIC_INIT: u32 = 0x0030_c8d8;

/// `gp` of the game (the globals the old bodies reach as `gp + offset`).
const GAME_GP: u32 = 0x004a_30f0;

/// A process's size and the name its allocation is made under.
const PROCESS_SIZE: u32 = 0x60;
const PROCESS_ALLOC_NAME: u32 = 0x0049_0000 - 0x66f8;

/// The pending request codes (`+0x2ac`): end, playback and abort.
const REQUEST_END: u32 = 4;
const REQUEST_PLAYBACK: u32 = 5;
const REQUEST_ABORT: u32 = 6;

/// The word of a HUD copied into the manager (`+0x2c`).
const HUD_HANDLE_WORD: u32 = 0x78;

/// The rider gate: the vtable slot of the being (`cBeing::isIntersecting`), the two scale
/// constants (`gp - 0x3364` before the first limit, `gp - 0x3360` before the second) and the
/// bits of 1.5f used when a neighbouring gate is missing.
const BEING_SLOT_IS_INTERSECTING: u32 = 3;
const GATE_SCALE_PREV: u32 = 0x3364;
const GATE_SCALE_NEXT: u32 = 0x3360;
const ONE_AND_A_HALF: u32 = 0x3fc0_0000;

/// `WScriptProcess* WScriptProcessList_FindMissionByName(this, name)` (0x30b3f0): the mission
/// of the name's hash (the hash function is handed the name in `a1` too).
pub fn wscript_process_list_find_mission_by_name(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let hash = gcall(c, STR_HASH, [name, name])?;
    call_wscript_process_list_find_mission_by_id(c, this, hash)
}

/// `WScriptProcess* WScriptMan_FindMissionById(WScriptMan* man, int id)` (0x30b458): the mission
/// `id` in the active list, else the inactive list, else the front list (the last answer is the
/// result).
pub fn wscript_man_find_mission_by_id(c: &mut Cpu, man: u32, id: u32) -> R<u32> {
    for list in LISTS_ACTIVE_IDLE_ADD {
        call_wscript_process_list_find_mission_by_id(c, man.wrapping_add(list), id)?;
        if v0_64(c) != 0 {
            break;
        }
    }
    Ok(v0_64(c) as u32)
}

/// One of the mission HUD's three counters: its enable flag, its value and its limit (points and
/// goal, count and maximum, ticks and direction).
#[derive(Clone, Copy)]
enum MissionCounter {
    Points,
    Count,
    Ticks,
}

/// Turn the counter on with its value `a` and its limit `b`.
fn set_pending_request(c: &mut Cpu, this: u32, which: MissionCounter, a: u32, b: u32) {
    with_wscript_man(c, this, |m| {
        let (enable, value, limit) = match which {
            MissionCounter::Points => (
                &mut m.mission_points_enable,
                &mut m.mission_points,
                &mut m.mission_points_goal,
            ),
            MissionCounter::Count => (
                &mut m.mission_count_enable,
                &mut m.mission_count,
                &mut m.mission_count_max,
            ),
            MissionCounter::Ticks => (
                &mut m.mission_ticks_enable,
                &mut m.mission_ticks,
                &mut m.mission_ticks_dir,
            ),
        };
        *limit = b as i32;
        *enable = 1;
        *value = a as i32;
    });
}

/// `void WScriptMan_SetPendingRequestA(WScriptMan* this, int a, int b)` (0x30b4c0): the points.
pub fn wscript_man_set_pending_request_a(c: &mut Cpu, this: u32, a: u32, b: u32) {
    set_pending_request(c, this, MissionCounter::Points, a, b);
}

/// `void WScriptMan_SetPendingRequestB(WScriptMan* this, int a, int b)` (0x30b4d8): the count.
pub fn wscript_man_set_pending_request_b(c: &mut Cpu, this: u32, a: u32, b: u32) {
    set_pending_request(c, this, MissionCounter::Count, a, b);
}

/// `void WScriptMan_SetPendingRequestC(WScriptMan* this, int a, int b)` (0x30b4f0): the ticks.
pub fn wscript_man_set_pending_request_c(c: &mut Cpu, this: u32, a: u32, b: u32) {
    set_pending_request(c, this, MissionCounter::Ticks, a, b);
}

/// `void WScriptMan_SetHudHeightTarget(WScriptMan* this, int player, Hud* hud)` (0x30b508): the
/// player (`+0x30`), the target flag (`+0x28`) and the HUD's word at `+0x78` (as the handle,
/// `+0x2c`).
pub fn wscript_man_set_hud_height_target(c: &mut Cpu, this: u32, player: u32, hud: u32) {
    let handle = rd32(c, hud + HUD_HANDLE_WORD);
    with_wscript_man(c, this, |m| {
        m.mission_height_being = player as i32;
        m.mission_height_enable = 1;
        m.mission_height_inst_id = handle;
    });
}

/// `void WScriptMan_RequestMissionAbort(WScriptMan* this)` (0x30b608): stop the playback, clear
/// its saved world state and arm the abort request for the current mission.
pub fn wscript_man_request_mission_abort(c: &mut Cpu, this: u32) -> R<()> {
    stop_playback(c)?;
    let game = game_object(c);
    let playback = c.read_object::<GameModule, _>(game, |g| g.playback_man);
    ssx3_game_replay::playbackman::call_clear_ws_saved(c, playback)?;
    arm_request(c, this, REQUEST_ABORT);
    Ok(())
}

/// `void WScriptMan_RequestMissionEnd(WScriptMan* this)` (0x30b758): as the cancel request
/// (stop and clear the playback, reset and advance the replay, force-reset the rider whose index
/// is the manager's first word), arming the end request and clearing the current mission.
pub fn wscript_man_request_mission_end_2(c: &mut Cpu, this: u32) -> R<()> {
    stop_playback(c)?;
    let game = game_object(c);
    let playback = c.read_object::<GameModule, _>(game, |g| g.playback_man);
    ssx3_game_replay::playbackman::call_clear_ws_saved(c, playback)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_reset(c, replay)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_advance_from_state10(c, replay)?;
    let rider = read_wscript_man(c, this, |m| m.being) as u32;
    let game = game_object(c);
    let players = c.read_object::<GameModule, _>(game, |g| g.ai);
    let object = ai_rider(c, players, rider);
    ssx3_game_ai::rider_12::call_rider_force_reset(c, object)?;
    with_wscript_man(c, this, |m| {
        let mission = std::mem::replace(&mut m.local_mission_id, NO_MISSION);
        m.local_mission_cmd = REQUEST_END as i32;
        m.local_mission_cmd_id = mission;
    });
    Ok(())
}

/// `bool WScriptMan_IsProcessActive(WScriptMan* this, WScriptProcess* process)` (0x30b898):
/// the process's id is in the active list.
pub fn wscript_man_is_process_active(c: &mut Cpu, this: u32, process: u32) -> R<bool> {
    let id = read_process(c, process, |p| p.process_id);
    let active = this.wrapping_add(WScriptMan::ACTIVE_LIST);
    call_wscript_process_list_find_by_id(c, active, id)?;
    Ok(v0_64(c) != 0)
}

/// `int WScriptMan_DebugPrintf(WScriptMan* this, ...)` (0x30c898): the release build's printf
/// stub; it returns `this`.
pub fn wscriptman_debugprintf(this: u32) -> u32 {
    this
}

/// How `WScriptMan_StaticInit` writes one static: a word, a byte, a word copied from the `gp`
/// pool (the value is the offset from `gp`) or a float constant (its bits).
#[derive(Clone, Copy)]
enum StaticOp {
    Word,
    Byte,
    Pool,
    Bits,
}

/// The statics of wscriptman.cpp, in the order the constructor wrote them: 56 four-float
/// colour tables from `0x4fc080` (and the unit's own pair at `0x4fc400`/`0x4fc410`), the key at
/// `0x4a58c8` (index and id -1), the pair at `0x4a58d0` (zero) and the 14 keys from `0x4a58d8`
/// (numbered 0 to 13), with the bytes and words at `gp + 0x27d8..0x2850`. `(op, address, value)`.
const STATIC_INIT_OPS: &[(StaticOp, u32, u32)] = &[
    (StaticOp::Pool, 0x4fc090, 0xffffcca4),
    (StaticOp::Pool, 0x4fc0a0, 0xffffcca8),
    (StaticOp::Pool, 0x4fc0b0, 0xffffccac),
    (StaticOp::Pool, 0x4fc0bc, 0xffffccb0),
    (StaticOp::Pool, 0x4fc0c0, 0xffffccb4),
    (StaticOp::Pool, 0x4fc0d0, 0xffffccb8),
    (StaticOp::Pool, 0x4fc0e0, 0xffffccbc),
    (StaticOp::Pool, 0x4fc0ec, 0xffffccc0),
    (StaticOp::Pool, 0x4fc0f0, 0xffffccc4),
    (StaticOp::Pool, 0x4fc100, 0xffffccc8),
    (StaticOp::Bits, 0x4fc080, 0x3f800000),
    (StaticOp::Bits, 0x4fc08c, 0x3f000000),
    (StaticOp::Word, 0x4fc09c, 0x0),
    (StaticOp::Word, 0x4fc0ac, 0x0),
    (StaticOp::Pool, 0x4fc0b4, 0xffffcccc),
    (StaticOp::Pool, 0x4fc0b8, 0xffffccd0),
    (StaticOp::Pool, 0x4fc0c4, 0xffffccd4),
    (StaticOp::Pool, 0x4fc0c8, 0xffffccd8),
    (StaticOp::Word, 0x4fc0cc, 0x0),
    (StaticOp::Word, 0x4fc0dc, 0x0),
    (StaticOp::Pool, 0x4fc0e4, 0xffffccdc),
    (StaticOp::Pool, 0x4fc0e8, 0xffffcce0),
    (StaticOp::Pool, 0x4fc0f4, 0xffffcce4),
    (StaticOp::Bits, 0x4fc0fc, 0x3f800000),
    (StaticOp::Bits, 0x4fc084, 0x3f800000),
    (StaticOp::Bits, 0x4fc088, 0x3f800000),
    (StaticOp::Bits, 0x4fc094, 0x3f800000),
    (StaticOp::Bits, 0x4fc098, 0x3f800000),
    (StaticOp::Bits, 0x4fc0a4, 0x3f800000),
    (StaticOp::Bits, 0x4fc0a8, 0x3f800000),
    (StaticOp::Bits, 0x4fc0d4, 0x3f800000),
    (StaticOp::Bits, 0x4fc0d8, 0x3f800000),
    (StaticOp::Bits, 0x4fc0f8, 0x3f800000),
    (StaticOp::Pool, 0x4fc104, 0xffffcce8),
    (StaticOp::Pool, 0x4fc110, 0xffffccec),
    (StaticOp::Pool, 0x4fc11c, 0xffffccf0),
    (StaticOp::Pool, 0x4fc14c, 0xffffccf4),
    (StaticOp::Pool, 0x4fc108, 0xffffccf8),
    (StaticOp::Word, 0x4fc10c, 0x0),
    (StaticOp::Pool, 0x4fc114, 0xffffccfc),
    (StaticOp::Pool, 0x4fc118, 0xffffcd00),
    (StaticOp::Bits, 0x4fc120, 0x3f800000),
    (StaticOp::Bits, 0x4fc12c, 0x3f800000),
    (StaticOp::Bits, 0x4fc130, 0x3f800000),
    (StaticOp::Word, 0x4fc13c, 0x0),
    (StaticOp::Bits, 0x4fc140, 0x3f800000),
    (StaticOp::Pool, 0x4fc148, 0xffffcd04),
    (StaticOp::Bits, 0x4fc150, 0x3f800000),
    (StaticOp::Bits, 0x4fc15c, 0x3f800000),
    (StaticOp::Bits, 0x4fc160, 0x3f800000),
    (StaticOp::Bits, 0x4fc16c, 0x3f800000),
    (StaticOp::Bits, 0x4fc170, 0x3f800000),
    (StaticOp::Word, 0x4fc17c, 0x0),
    (StaticOp::Bits, 0x4fc180, 0x3f800000),
    (StaticOp::Bits, 0x4fc124, 0x3f800000),
    (StaticOp::Bits, 0x4fc128, 0x3f800000),
    (StaticOp::Word, 0x4fc134, 0x0),
    (StaticOp::Word, 0x4fc138, 0x0),
    (StaticOp::Pool, 0x4fc144, 0xffffccf4),
    (StaticOp::Bits, 0x4fc154, 0x3f800000),
    (StaticOp::Bits, 0x4fc158, 0x3f800000),
    (StaticOp::Bits, 0x4fc164, 0x3f800000),
    (StaticOp::Bits, 0x4fc168, 0x3f800000),
    (StaticOp::Word, 0x4fc174, 0x0),
    (StaticOp::Word, 0x4fc178, 0x0),
    (StaticOp::Word, 0x4fc184, 0x0),
    (StaticOp::Word, 0x4fc188, 0x0),
    (StaticOp::Word, 0x4fc18c, 0x0),
    (StaticOp::Pool, 0x4fc1dc, 0xffffcd08),
    (StaticOp::Pool, 0x4fc1f0, 0xffffcd0c),
    (StaticOp::Bits, 0x4fc190, 0x3f800000),
    (StaticOp::Bits, 0x4fc19c, 0x3f800000),
    (StaticOp::Bits, 0x4fc1a0, 0x3f800000),
    (StaticOp::Bits, 0x4fc1ac, 0x3f000000),
    (StaticOp::Bits, 0x4fc1b0, 0x3f800000),
    (StaticOp::Bits, 0x4fc1bc, 0x3f000000),
    (StaticOp::Bits, 0x4fc1c0, 0x3f800000),
    (StaticOp::Bits, 0x4fc1cc, 0x3f000000),
    (StaticOp::Bits, 0x4fc1d0, 0x3f800000),
    (StaticOp::Pool, 0x4fc1d4, 0xffffcd10),
    (StaticOp::Pool, 0x4fc1d8, 0xffffcd14),
    (StaticOp::Bits, 0x4fc1e0, 0x3f800000),
    (StaticOp::Pool, 0x4fc1e8, 0xffffcd18),
    (StaticOp::Word, 0x4fc1ec, 0x0),
    (StaticOp::Pool, 0x4fc1f4, 0xffffcd1c),
    (StaticOp::Pool, 0x4fc1f8, 0xffffcd20),
    (StaticOp::Word, 0x4fc1fc, 0x0),
    (StaticOp::Bits, 0x4fc200, 0x3f800000),
    (StaticOp::Bits, 0x4fc20c, 0x3f800000),
    (StaticOp::Bits, 0x4fc210, 0x3f800000),
    (StaticOp::Bits, 0x4fc194, 0x3f800000),
    (StaticOp::Bits, 0x4fc198, 0x3f800000),
    (StaticOp::Bits, 0x4fc1a4, 0x3f000000),
    (StaticOp::Bits, 0x4fc1a8, 0x3f800000),
    (StaticOp::Bits, 0x4fc1b4, 0x3f000000),
    (StaticOp::Bits, 0x4fc1b8, 0x3f800000),
    (StaticOp::Bits, 0x4fc1c4, 0x3f000000),
    (StaticOp::Bits, 0x4fc1c8, 0x3f800000),
    (StaticOp::Bits, 0x4fc1e4, 0x3f800000),
    (StaticOp::Bits, 0x4fc204, 0x3f800000),
    (StaticOp::Bits, 0x4fc208, 0x3f800000),
    (StaticOp::Bits, 0x4fc214, 0x3f800000),
    (StaticOp::Pool, 0x4fc23c, 0xffffcd24),
    (StaticOp::Pool, 0x4fc25c, 0xffffcd28),
    (StaticOp::Pool, 0x4fc218, 0xffffcd34),
    (StaticOp::Word, 0x4fc21c, 0x0),
    (StaticOp::Bits, 0x4fc220, 0x3f800000),
    (StaticOp::Pool, 0x4fc228, 0xffffcd3c),
    (StaticOp::Pool, 0x4fc224, 0xffffcd38),
    (StaticOp::Word, 0x4fc22c, 0x0),
    (StaticOp::Bits, 0x4fc230, 0x3f800000),
    (StaticOp::Pool, 0x4fc234, 0xffffcd40),
    (StaticOp::Pool, 0x4fc238, 0xffffcd44),
    (StaticOp::Bits, 0x4fc240, 0x3f800000),
    (StaticOp::Pool, 0x4fc248, 0xffffcd2c),
    (StaticOp::Bits, 0x4fc24c, 0x3f800000),
    (StaticOp::Bits, 0x4fc250, 0x3f800000),
    (StaticOp::Pool, 0x4fc254, 0xffffcd30),
    (StaticOp::Bits, 0x4fc260, 0x3f800000),
    (StaticOp::Bits, 0x4fc26c, 0x3f800000),
    (StaticOp::Bits, 0x4fc270, 0x3f800000),
    (StaticOp::Bits, 0x4fc27c, 0x3f800000),
    (StaticOp::Bits, 0x4fc280, 0x3f800000),
    (StaticOp::Pool, 0x4fc284, 0xffffcd48),
    (StaticOp::Pool, 0x4fc288, 0xffffcd4c),
    (StaticOp::Word, 0x4fc28c, 0x0),
    (StaticOp::Bits, 0x4fc290, 0x3f800000),
    (StaticOp::Pool, 0x4fc244, 0xffffcd50),
    (StaticOp::Bits, 0x4fc258, 0x3f800000),
    (StaticOp::Bits, 0x4fc264, 0x3f800000),
    (StaticOp::Bits, 0x4fc268, 0x3f800000),
    (StaticOp::Bits, 0x4fc274, 0x3f800000),
    (StaticOp::Bits, 0x4fc278, 0x3f800000),
    (StaticOp::Bits, 0x4fc294, 0x3f800000),
    (StaticOp::Bits, 0x4fc298, 0x3f800000),
    (StaticOp::Bits, 0x4fc29c, 0x3f800000),
    (StaticOp::Pool, 0x4fc2d0, 0xffffcd54),
    (StaticOp::Pool, 0x4fc2ec, 0xffffcd58),
    (StaticOp::Pool, 0x4fc2fc, 0xffffcd5c),
    (StaticOp::Pool, 0x4fc31c, 0xffffcd60),
    (StaticOp::Bits, 0x4fc2a0, 0x3f800000),
    (StaticOp::Pool, 0x4fc2a4, 0xffffcd64),
    (StaticOp::Word, 0x4fc2ac, 0x0),
    (StaticOp::Bits, 0x4fc2b0, 0x3f800000),
    (StaticOp::Bits, 0x4fc2bc, 0x3f800000),
    (StaticOp::Bits, 0x4fc2c0, 0x3f800000),
    (StaticOp::Word, 0x4fc2cc, 0x0),
    (StaticOp::Word, 0x4fc2dc, 0x0),
    (StaticOp::Bits, 0x4fc2e0, 0x3f800000),
    (StaticOp::Pool, 0x4fc2e4, 0xffffcd68),
    (StaticOp::Pool, 0x4fc2e8, 0xffffcd6c),
    (StaticOp::Bits, 0x4fc2f0, 0x3f800000),
    (StaticOp::Pool, 0x4fc2f4, 0xffffcd70),
    (StaticOp::Bits, 0x4fc300, 0x3f800000),
    (StaticOp::Pool, 0x4fc308, 0xffffcd74),
    (StaticOp::Word, 0x4fc30c, 0x0),
    (StaticOp::Bits, 0x4fc310, 0x3f800000),
    (StaticOp::Pool, 0x4fc314, 0xffffcd78),
    (StaticOp::Bits, 0x4fc320, 0x3f800000),
    (StaticOp::Bits, 0x4fc2a8, 0x3f800000),
    (StaticOp::Bits, 0x4fc2b4, 0x3f800000),
    (StaticOp::Bits, 0x4fc2b8, 0x3f800000),
    (StaticOp::Bits, 0x4fc2c4, 0x3f800000),
    (StaticOp::Word, 0x4fc2c8, 0x0),
    (StaticOp::Word, 0x4fc2d4, 0x0),
    (StaticOp::Word, 0x4fc2d8, 0x0),
    (StaticOp::Bits, 0x4fc2f8, 0x3f800000),
    (StaticOp::Bits, 0x4fc304, 0x3f800000),
    (StaticOp::Bits, 0x4fc318, 0x3f800000),
    (StaticOp::Bits, 0x4fc324, 0x3f800000),
    (StaticOp::Pool, 0x4fc33c, 0xffffcd50),
    (StaticOp::Pool, 0x4fc37c, 0xffffcd7c),
    (StaticOp::Pool, 0x4fc38c, 0xffffcd80),
    (StaticOp::Bits, 0x4fc32c, 0x3f800000),
    (StaticOp::Bits, 0x4fc330, 0x3f800000),
    (StaticOp::Bits, 0x4fc340, 0x3f800000),
    (StaticOp::Word, 0x4fc34c, 0x0),
    (StaticOp::Bits, 0x4fc350, 0x3f800000),
    (StaticOp::Word, 0x4fc35c, 0x0),
    (StaticOp::Bits, 0x4fc360, 0x3f800000),
    (StaticOp::Word, 0x4fc36c, 0x0),
    (StaticOp::Bits, 0x4fc370, 0x3f800000),
    (StaticOp::Pool, 0x4fc374, 0xffffcd84),
    (StaticOp::Bits, 0x4fc380, 0x3f800000),
    (StaticOp::Pool, 0x4fc388, 0xffffcd88),
    (StaticOp::Bits, 0x4fc390, 0x3f800000),
    (StaticOp::Pool, 0x4fc398, 0xffffcd8c),
    (StaticOp::Word, 0x4fc39c, 0x0),
    (StaticOp::Bits, 0x4fc3a0, 0x3f800000),
    (StaticOp::Pool, 0x4fc3a4, 0xffffcd90),
    (StaticOp::Pool, 0x4fc3a8, 0xffffcd94),
    (StaticOp::Bits, 0x4fc328, 0x3f800000),
    (StaticOp::Pool, 0x4fc334, 0xffffcd50),
    (StaticOp::Bits, 0x4fc338, 0x3f800000),
    (StaticOp::Bits, 0x4fc344, 0x3f800000),
    (StaticOp::Word, 0x4fc348, 0x0),
    (StaticOp::Bits, 0x4fc354, 0x3f800000),
    (StaticOp::Word, 0x4fc358, 0x0),
    (StaticOp::Bits, 0x4fc364, 0x3f800000),
    (StaticOp::Word, 0x4fc368, 0x0),
    (StaticOp::Bits, 0x4fc378, 0x3f800000),
    (StaticOp::Bits, 0x4fc384, 0x3f800000),
    (StaticOp::Bits, 0x4fc394, 0x3f800000),
    (StaticOp::Word, 0x4fc3ac, 0x0),
    (StaticOp::Byte, 0x4a58c8, 0xff),
    (StaticOp::Byte, 0x4a58d8, 0x0),
    (StaticOp::Byte, 0x4a58e0, 0x1),
    (StaticOp::Byte, 0x4a58e8, 0x2),
    (StaticOp::Pool, 0x4fc3cc, 0xffffcd98),
    (StaticOp::Pool, 0x4fc3dc, 0xffffcd9c),
    (StaticOp::Bits, 0x4fc3b0, 0x3f800000),
    (StaticOp::Pool, 0x4fc3b4, 0xffffcda0),
    (StaticOp::Pool, 0x4fc3b8, 0xffffcda4),
    (StaticOp::Word, 0x4fc3bc, 0x0),
    (StaticOp::Bits, 0x4fc3c0, 0x3f800000),
    (StaticOp::Pool, 0x4fc3c4, 0xffffcda8),
    (StaticOp::Pool, 0x4fc3c8, 0xffffcdac),
    (StaticOp::Bits, 0x4fc3d0, 0x3f800000),
    (StaticOp::Pool, 0x4fc3d4, 0xffffcdb0),
    (StaticOp::Pool, 0x4fc3d8, 0xffffcdb4),
    (StaticOp::Bits, 0x4fc3e0, 0x3f800000),
    (StaticOp::Word, 0x4fc3ec, 0x0),
    (StaticOp::Bits, 0x4fc3f0, 0x3f800000),
    (StaticOp::Word, 0x4fc3fc, 0x0),
    (StaticOp::Word, 0x4a58c8, 0xffffffff),
    (StaticOp::Word, 0x4a58d8, 0x0),
    (StaticOp::Word, 0x4a58e0, 0x101),
    (StaticOp::Word, 0x4fc3e4, 0x0),
    (StaticOp::Bits, 0x4fc3e8, 0x3f800000),
    (StaticOp::Bits, 0x4fc3f4, 0x3f800000),
    (StaticOp::Word, 0x4fc3f8, 0x0),
    (StaticOp::Word, 0x4a58d4, 0x0),
    (StaticOp::Word, 0x4a58d0, 0x0),
    (StaticOp::Word, 0x4a58e8, 0x202),
    (StaticOp::Byte, 0x4a58f0, 0x3),
    (StaticOp::Byte, 0x4a58f8, 0x4),
    (StaticOp::Byte, 0x4a5900, 0x5),
    (StaticOp::Byte, 0x4a5928, 0xa),
    (StaticOp::Byte, 0x4a5930, 0xb),
    (StaticOp::Byte, 0x4a5920, 0x9),
    (StaticOp::Byte, 0x4a5938, 0xc),
    (StaticOp::Byte, 0x4a5940, 0xd),
    (StaticOp::Byte, 0x4a5918, 0x8),
    (StaticOp::Byte, 0x4a5908, 0x6),
    (StaticOp::Byte, 0x4a5910, 0x7),
    (StaticOp::Word, 0x4a5920, 0x909),
    (StaticOp::Word, 0x4a5918, 0x808),
    (StaticOp::Word, 0x4a5908, 0x606),
    (StaticOp::Word, 0x4a58f0, 0x303),
    (StaticOp::Word, 0x4a58f8, 0x404),
    (StaticOp::Word, 0x4a5900, 0x505),
    (StaticOp::Word, 0x4a5910, 0x707),
    (StaticOp::Word, 0x4a5928, 0xa0a),
    (StaticOp::Word, 0x4a5930, 0xb0b),
    (StaticOp::Word, 0x4a5938, 0xc0c),
    (StaticOp::Word, 0x4a5940, 0xd0d),
    (StaticOp::Bits, 0x4fc400, 0x3f800000),
    (StaticOp::Pool, 0x4fc40c, 0xffffcdb8),
    (StaticOp::Bits, 0x4fc410, 0x3f000000),
    (StaticOp::Pool, 0x4fc41c, 0xffffcdbc),
    (StaticOp::Pool, 0x4fc408, 0xffffcdc0),
    (StaticOp::Pool, 0x4fc404, 0xffffcdc0),
    (StaticOp::Pool, 0x4fc414, 0xffffcdbc),
    (StaticOp::Pool, 0x4fc418, 0xffffcdbc),
];

/// `void WScriptMan_StaticInit(int init, int prio)` (0x30c8d8): when `init` is non-zero and
/// `prio` is 0xffff (compared whole), build the unit's static constants. Nothing else happens.
pub fn wscript_man_static_init(c: &mut Cpu, init: u64, prio: u64) {
    if prio != 0xffff || init == 0 {
        return;
    }
    for &(op, at, value) in STATIC_INIT_OPS {
        match op {
            StaticOp::Word | StaticOp::Bits => wr32(c, at, value),
            StaticOp::Byte => c.sb(at, value as u64),
            StaticOp::Pool => {
                let bits = rd32(c, GAME_GP.wrapping_add(value));
                wr32(c, at, bits);
            }
        }
    }
}

/// `void WScriptMan_PopEvent(WScriptMan* this)` (0x30d348): pop the next entry of the queue at
/// `this + 0x1c4`; the answer of the callee stays in `v0`.
pub fn wscriptman_pop_event(c: &mut Cpu, this: u32) -> R<u32> {
    crate::event_ring::call_event_queue_pop(c, this.wrapping_add(WScriptMan::MENU_QUEUE))
}

/// `void WScriptMan_PeekEvent(WScriptMan* this)` (0x30d368): look at the next entry of the queue.
pub fn wscriptman_peek_event(c: &mut Cpu, this: u32) -> R<u32> {
    crate::event_ring::call_event_queue_peek(c, this.wrapping_add(WScriptMan::MENU_QUEUE))
}

/// `void WScriptProcess_RunCallback(WScriptProcess* this, void* obj, int data)` (0x30d3e0): run
/// the process function of the process's manager (`+0x10`) for the object and data it was given.
pub fn wscriptprocess_run_callback(c: &mut Cpu, this: u32, obj: u32, data: u32) -> R<u32> {
    let man = read_process(c, this, |p| p.manager);
    call_wscript_man_call_process_func(c, man, obj, data)
}

/// `void WScriptTask_RunCallback(WScriptProcess* this, void* obj, int data)` (0x30d400): as
/// [`wscriptprocess_run_callback`] with the task function.
pub fn wscripttask_run_callback(c: &mut Cpu, this: u32, obj: u32, data: u32) -> R<u32> {
    let man = read_process(c, this, |p| p.manager);
    call_wscript_man_call_task_func(c, man, obj, data)
}

/// `void WScriptMan_GlobalCtors(void)` (0x30d498): `StaticInit(1, 0xffff)`; what it returns
/// stays in `v0`.
pub fn wscriptman_global_ctors(c: &mut Cpu) -> R<u32> {
    call_wscript_man_static_init(c, 1, 0xffff)
}

/// `WScriptProcess* WScriptMan_CreateProcess(man, section, data, front)` (0x3094c8): allocate
/// and construct a process, push it on the front list (`front` set) or the inactive list.
pub fn wscript_man_create_process_2(
    c: &mut Cpu,
    man: u32,
    section: u32,
    data: u32,
    front: u32,
) -> R<u32> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        PROCESS_SIZE,
        PROCESS_ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    let process = crate::wscriptprocess::call_process_ctor(c, mem, man, section, data)?;
    let list = if front != 0 {
        WScriptMan::ADD_LIST
    } else {
        WScriptMan::IDLE_LIST
    };
    call_wscript_process_list_push_front(c, man.wrapping_add(list), process)?;
    Ok(process)
}

/// `int WScriptMan_DeleteProcessById(man, id)` (0x309618): the process of the id from the active
/// list, else the front list, else the inactive list is taken out of it and deleted through its
/// destructor (flags 3). The last answer stays in `v0`.
pub fn wscript_man_delete_process_by_id(c: &mut Cpu, man: u32, id: u32) -> R<u32> {
    for list in [
        WScriptMan::ACTIVE_LIST,
        WScriptMan::ADD_LIST,
        WScriptMan::IDLE_LIST,
    ] {
        let list = man.wrapping_add(list);
        let node = call_wscript_process_list_find_by_id(c, list, id)?;
        if v0_64(c) != 0 {
            call_wscript_process_list_remove(c, list, node)?;
            delete_process(c, node)?;
            break;
        }
    }
    Ok(v0_64(c) as u32)
}

/// `int WScriptMan_RequestMissionPlayback(man)` (0x30b590): stop the playback, reset the replay
/// and set the preview of the current mission up; when that succeeds arm the playback request
/// and answer 1, else 0.
pub fn wscript_man_request_mission_playback_2(c: &mut Cpu, this: u32) -> R<u32> {
    stop_playback(c)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_reset(c, replay)?;
    let mission = read_wscript_man(c, this, |m| m.local_mission_id);
    let game = game_object(c);
    let playback = c.read_object::<GameModule, _>(game, |g| g.playback_man);
    ssx3_game_replay::playbackman::call_load_playback(c, playback, mission)?;
    if v0_64(c) == 0 {
        return Ok(0);
    }
    arm_request(c, this, REQUEST_PLAYBACK);
    Ok(1)
}

/// The instance behind the packed id (set in the low byte, slot above; -1 = none) in the world
/// cache: the set's reference array holds the object's address shifted right by two, above a
/// flag byte. 0 when there is no set or no reference.
fn gate_instance(c: &mut Cpu, id: u64) -> u32 {
    if id == u64::MAX {
        return 0;
    }
    find_instance(c, id as u32)
}

/// The vector at `at` (a quadword load ignores the low four address bits).
fn vector_at(c: &mut Cpu, at: u32) -> [u32; 4] {
    let q = c.bus.read128(at);
    [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
}

/// `Vec4Length(a - b)` on VU0, as bits: the four lane differences, their squares, the sum
/// `((x*x + y*y) + z*z) + w*w` (the macro code adds the lanes through the accumulator) and its
/// square root (the Q register).
fn vu_distance(a: [u32; 4], b: [u32; 4]) -> u32 {
    use crate::ps2f::VuF32;
    let sq = [0, 1, 2, 3].map(|i| {
        let d = VuF32(a[i]) - VuF32(b[i]);
        d * d
    });
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, sq[3]);
    VuF32::sqrt(sum).0
}

/// `int WScriptMan_CheckRiderGate(int* who, id0, id1, id2)` (0x30bfc0, `cWScriptMan_checkGate`):
/// the previous gate, the gate and the next gate are instance ids (-1, compared whole, = none).
/// 1 when the being of rider `*who` is intersecting the gate; else 0 when the rider is near
/// (its distance to the previous gate, or to the gate when there is none, within the scaled
/// distance of the neighbours; then its distance to the gate within the scaled distance of the
/// next gate, or of the previous one when there is none), and -1 when it missed.
pub fn wscript_man_check_rider_gate(c: &mut Cpu, who: u32, id0: u64, id1: u64, id2: u64) -> R<u32> {
    let prev = gate_instance(c, id0);
    let inst = gate_instance(c, id1);
    let next = gate_instance(c, id2);
    let game = game_object(c);
    // `who` may point at a manager's `Being`: read through a window.
    let rider = c.peek_at(&[who], |c| rd32(c, who));
    let players = c.read_object::<GameModule, _>(game, |g| g.ai);
    let being = ai_rider(c, players, rider);
    let sub = being.wrapping_add(OBJECT_TARGET_SUB);
    gvcall(c, sub, 0, BEING_SLOT_IS_INTERSECTING, &[inst])?;
    if v0_64(c) != 0 {
        return Ok(1);
    }
    gvcall(c, sub, 0, TARGET_SLOT, &[])?;
    let at = v0_64(c) as u32;
    let pos = c.peek_at(&[at], |c| vector_at(c, at));
    let point = |c: &mut Cpu, o: u32| vector_at(c, o.wrapping_add(RECORD_POINT));
    // The distance of the rider to `a`, against the distance of `b` to `c` times `scale`.
    let near = |c: &mut Cpu, a: u32, b: u32, d: u32, scale: u32| {
        let (pa, pb, pd) = (point(c, a), point(c, b), point(c, d));
        let dist = FpuF32(vu_distance(pos, pa));
        let seg = FpuF32(vu_distance(pb, pd)) * FpuF32(scale);
        let inside = dist.le(seg);
        set_fcc(c, inside);
        inside
    };
    let scale = rd32(c, GAME_GP - GATE_SCALE_PREV);
    let inside = if prev != 0 {
        near(c, prev, inst, prev, scale)
    } else {
        near(c, inst, next, inst, ONE_AND_A_HALF)
    };
    if inside {
        return Ok(0);
    }
    let scale = rd32(c, GAME_GP - GATE_SCALE_NEXT);
    let inside = if next != 0 {
        near(c, inst, next, inst, scale)
    } else {
        near(c, inst, inst, prev, ONE_AND_A_HALF)
    };
    Ok(if inside { 0 } else { u32::MAX })
}

// --- List n6-wscript-wscriptman-6: load state, the mission script's methods, leaves. -----------

#[cfg(test)]
const AUDIO_ON_MISSION_COMPLETE: u32 = 0x0029_d8e0;
#[cfg(test)]
const MC_SET_FLAG0: u32 = 0x0015_4010;
#[cfg(test)]
const MC_SET_FLAG1: u32 = 0x0015_4080;
#[cfg(test)]
const MC_SET_FLAG2: u32 = 0x0015_40f0;
#[cfg(test)]
const MC_SET_COMPLETE: u32 = 0x0015_4160;
#[cfg(test)]
const MC_SET_FLAG4: u32 = 0x0015_41d0;
#[cfg(test)]
const MC_GET_FIELD18: u32 = 0x0015_3fa0;
const REWARD_GET_POINTS: u32 = 0x0015_11b0;

/// The mission script's vtable (`0x490000 - 0x65d0`).
const MISSION_VTABLE: u32 = 0x0049_0000 - 0x65d0;
/// The definition the constructor reads: four function-name hashes from `+0x40` and a word at
/// `+0x50`.
const DEF_NAMES: u32 = 0x40;
const DEF_WORD: u32 = 0x50;
/// The mission's four looked-up functions (`MissionScriptCode`): 1 pass, 2 complete, 3 restart.
const MS_FUNC_PASS: usize = 1;
const MS_FUNC_COMPLETE: usize = 2;
const MS_FUNC_RESTART: usize = 3;
const MS_FUNC_COUNT: u32 = 4;
const MS_SLOT_COMPLETE: u32 = 18;
const MS_SLOT_STEP: u32 = 20;
const STATE_UPDATE: u32 = 2;

/// `void WScriptMan_LoadState(WScriptMan* this, cPbStream* stream)` (0x30bd20): read the first
/// 0x28c bytes and the collect set, move the processes of the active and front lists back to the
/// inactive list, load both lists from the stream, clear the fifty Luno tables and read the saved
/// tables (an index each, the table with the script cache's data of that index); the current
/// call fields are cleared.
pub fn wscript_man_load_state(c: &mut Cpu, man: u32, stream: u32) -> R<()> {
    // The stream writes the state block (the manager's words and the menu queue) through a
    // window into the two objects.
    c.lend_span(man, STATE_SIZE, |c| {
        gvcall(c, stream, 0, STREAM_SLOT_READ, &[man, STATE_SIZE])
    })?;
    let set = man.wrapping_add(WScriptMan::COLLECT_POOL);
    call_wscript_man_collect_set_load(c, set, stream)?;
    let active = man.wrapping_add(WScriptMan::ACTIVE_LIST);
    let front = man.wrapping_add(WScriptMan::ADD_LIST);
    let idle = man.wrapping_add(WScriptMan::IDLE_LIST);
    for list in [active, front] {
        loop {
            let node = call_wscript_process_list_pop_front(c, list)?;
            if node == 0 {
                break;
            }
            with_process(c, node, |p| p.state = 0);
            call_wscript_process_list_push_front(c, idle, node)?;
        }
    }
    call_wscriptman_load_process_list(c, man, active, stream)?;
    call_wscriptman_load_process_list(c, man, front, stream)?;
    for i in 0..TABLE_COUNT {
        let table = global_table(c, man, i);
        if table != 0 {
            ssx3_game_luno::lunovm::call_table_clear(c, table)?;
        }
    }
    scratch::lend(c, 0x10, |c, buf| -> R<()> {
        gvcall(c, stream, 0, STREAM_SLOT_READ, &[buf, 4])?;
        let count = rd32(c, buf) as i32;
        if count > 0 {
            let mut i: i32 = 0;
            loop {
                gvcall(c, stream, 0, STREAM_SLOT_READ, &[buf + 4, 4])?;
                i = i.wrapping_add(1);
                let world = read_wscript_man(c, man, |m| m.world);
                let cache = world_script_cache(c, world);
                let index = rd32(c, buf + 4);
                let data =
                    ssx3_game_world::wscriptcache::call_c_wscript_cache_get_data(c, cache, index)?;
                let table = global_table(c, man, index);
                ssx3_game_luno::lunovm::call_table_read(c, table, stream, data)?;
                if i >= count {
                    break;
                }
            }
        }
        Ok(())
    })?;
    with_wscript_man(c, man, |m| {
        m.current_task = 0;
        m.inst = 0;
        m.collide_info = 0;
        m.intersect_info = 0;
        m.current_process = 0;
    });
    Ok(())
}

/// `WScriptMission* WScriptMission_ctor(this, man, section, def, flag)` (0x307128): the process
/// constructor, the mission vtable, the definition's word and the flag, then the four functions
/// of the definition's names looked up in the manager. Returns `this`.
pub fn wscript_mission_ctor(
    c: &mut Cpu,
    this: u32,
    man: u32,
    section: u32,
    def: u32,
    flag: u32,
) -> R<u32> {
    crate::wscriptprocess::call_process_ctor(c, this, man, section, def)?;
    // The vptr stays a guest word (the virtual calls read it).
    wr32(c, this + WP_VTABLE, MISSION_VTABLE);
    let scope = rd32(c, def + DEF_WORD);
    let mission = adopt_mission_part(c, this);
    mission.sort_key = flag as i32;
    mission.scope = scope as i32;
    for i in 0..MS_FUNC_COUNT {
        let name = rd32(c, def + DEF_NAMES + 4 * i);
        let man = read_process(c, this, |p| p.manager);
        let func = crate::wscriptprocess::call_man_lookup_func(c, man, name)?;
        with_mission_part(c, this, |m| m.mission_script_code[i as usize] = func);
    }
    Ok(this)
}

/// `void WScriptMission_dtor(this, flags)` (0x3071c8): the mission vtable, then the process
/// destructor (with the caller's flags).
pub fn wscript_mission_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + WP_VTABLE, MISSION_VTABLE);
    crate::wscriptprocess::call_process_dtor(c, this, flags)?;
    Ok(())
}

/// The rider object of the manager's current player (`game->players[man->current]`, read at
/// `+0x28` past the element).
fn mission_rider(c: &mut Cpu, man: u32) -> u32 {
    let game = game_object(c);
    let player = read_wscript_man(c, man, |m| m.being) as u32;
    let players = c.read_object::<GameModule, _>(game, |g| g.ai);
    ai_rider(c, players, player)
}

/// `void WScriptMission_v04(this)` (0x3071f0, `processStart`): the rider's mission metrics are
/// reset, then the process starts.
pub fn wscript_mission_v04(c: &mut Cpu, this: u32) -> R<()> {
    let man = read_process(c, this, |p| p.manager);
    let rider = mission_rider(c, man);
    ssx3_game_ai::computer_13::call_rider_reset_mission_metrix(c, rider)?;
    crate::wscriptprocess::call_process_v04(c, this)?;
    Ok(())
}

/// `void WScriptMission_v02(this)` (0x307240, `processComplete`): when the manager's active list
/// has the process, its stop and complete methods run, then the audio system is told.
pub fn wscript_mission_v02(c: &mut Cpu, this: u32) -> R<()> {
    let man = read_process(c, this, |p| p.manager);
    call_wscript_man_is_process_active(c, man, this)?;
    if v0_64(c) != 0 {
        gvcall(c, this, WP_VTABLE, WP_SLOT_STOP, &[])?;
        gvcall(c, this, WP_VTABLE, MS_SLOT_COMPLETE, &[])?;
        let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
        ssx3_game_sound::soundsys_31::call_ssx_audio_system_on_mission_start(c, audio)?;
    }
    Ok(())
}

/// `void WScriptMission_v17(this)` (0x3072b0, `missionRestart`): the stop method while the process
/// is in the update state (2), then the start method.
pub fn wscript_mission_v17(c: &mut Cpu, this: u32) -> R<()> {
    if read_process(c, this, |p| p.state) as u32 == STATE_UPDATE {
        gvcall(c, this, WP_VTABLE, WP_SLOT_STOP, &[])?;
    }
    gvcall(c, this, WP_VTABLE, WP_SLOT_START, &[])?;
    Ok(())
}

/// `void WScriptMission_v18(this)` (0x307308, `missionPass`): when the mission is not complete
/// yet it is completed (its reward points are asked for); the rider is told, the prerequisite
/// mission's flags are set, the pass function runs, the setup scripts run and the mission is
/// deactivated; the replay is reset and advanced.
pub fn wscript_mission_v18(c: &mut Cpu, this: u32) -> R<()> {
    let library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let missions = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_MISSION])?;
    let id = read_process(c, this, |p| p.process_id);
    ssx3_game_be::beintmission::call_be_mission_int_is_mission_complete(c, missions, id)?;
    let mut points = 0u32;
    if v0_64(c) == 0 {
        let id = read_process(c, this, |p| p.process_id);
        ssx3_game_be::beintmission::call_be_mission_int_set_mission_complete(c, missions, id, 1)?;
        let id = read_process(c, this, |p| p.process_id);
        let field =
            ssx3_game_be::beintmission::call_be_mission_int_get_mission_field18(c, missions, id)?;
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        let library = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        let reward = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_REWARD])?;
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        points = gcall(c, REWARD_GET_POINTS, [reward, field])?;
    }
    let library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let new_race = gcall(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, BE_INTERFACE_NEW_RACE],
    )?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let peak = gcall(c, BE_TRACK_PEAK, [new_race])?;
    let man = read_process(c, this, |p| p.manager);
    let rider = mission_rider(c, man);
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, RIDER_ON_MISSION_COMPLETED, [rider, peak, points, man])?;
    let id = read_process(c, this, |p| p.process_id);
    ssx3_game_be::beintmission::call_be_mission_int_get_mission_prereq(c, missions, id)?;
    let prereq = v0_64(c);
    if prereq == NO_SCRIPT {
        let func = read_mission_part(c, this, |m| m.mission_script_code[MS_FUNC_PASS]);
        if func != 0 {
            let man = read_process(c, this, |p| p.manager);
            call_wscript_man_call_process_func(c, man, this, func)?;
        }
    } else {
        let prereq = prereq as u32;
        let id = read_process(c, this, |p| p.process_id);
        ssx3_game_be::beintmission::call_be_mission_int_set_mission_flag4(c, missions, id, 0)?;
        let func = read_mission_part(c, this, |m| m.mission_script_code[MS_FUNC_PASS]);
        if func != 0 {
            let man = read_process(c, this, |p| p.manager);
            call_wscript_man_call_process_func(c, man, this, func)?;
        }
        ssx3_game_be::beintmission::call_be_mission_int_get_mission_flag0(c, missions, prereq)?;
        if v0_64(c) != 0 {
            ssx3_game_be::beintmission::call_be_mission_int_set_mission_flag0(
                c, missions, prereq, 0,
            )?;
            ssx3_game_be::beintmission::call_be_mission_int_set_mission_flag1(
                c, missions, prereq, 1,
            )?;
            ssx3_game_be::beintmission::call_be_mission_int_set_mission_flag4(
                c, missions, prereq, 1,
            )?;
        }
    }
    let man = read_process(c, this, |p| p.manager);
    crate::wscriptprocess::call_man_run_mission_setup_scripts(c, man)?;
    let man = read_process(c, this, |p| p.manager);
    call_wscript_man_deactivate_mission(c, man, this)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_reset(c, replay)?;
    let game = game_object(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    ssx3_game_replay::frameptr::call_advance_from_state10(c, replay)?;
    Ok(())
}

/// `void WScriptMission_v19(this)` (0x3074c0): the mission's flag 2 is set when it is not yet,
/// the complete function runs (else the step method), and a process in the update state is
/// terminated.
pub fn wscript_mission_v19(c: &mut Cpu, this: u32) -> R<()> {
    let library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let missions = gcall(c, BE_LIBRARY_GET_INTERFACE, [library, BE_INTERFACE_MISSION])?;
    let id = read_process(c, this, |p| p.process_id);
    ssx3_game_be::beintmission::call_be_mission_int_get_mission_flag2(c, missions, id)?;
    if v0_64(c) == 0 {
        let id = read_process(c, this, |p| p.process_id);
        ssx3_game_be::beintmission::call_be_mission_int_set_mission_flag2(c, missions, id, 1)?;
    }
    let func = read_mission_part(c, this, |m| m.mission_script_code[MS_FUNC_COMPLETE]);
    if func != 0 {
        let man = read_process(c, this, |p| p.manager);
        call_wscript_man_call_process_func(c, man, this, func)?;
    } else {
        gvcall(c, this, WP_VTABLE, MS_SLOT_STEP, &[])?;
    }
    if read_process(c, this, |p| p.state) as u32 == STATE_UPDATE {
        call_wscript_process_terminate(c, this)?;
    }
    Ok(())
}

/// `void WScriptMission_v20(this)` (0x307568): the restart function, when there is one, runs
/// through the manager.
pub fn wscript_mission_v20(c: &mut Cpu, this: u32) -> R<()> {
    let func = read_mission_part(c, this, |m| m.mission_script_code[MS_FUNC_RESTART]);
    if func != 0 {
        let man = read_process(c, this, |p| p.manager);
        call_wscript_man_call_process_func(c, man, this, func)?;
    }
    Ok(())
}

/// `void WScriptMan_Render()` (0x30b4b8): nothing.
pub fn wscript_man_render() {}

/// `bool WScriptProcess_IsMission()` (0x30d3d8): a plain process is not a mission.
pub fn wscript_process_is_mission() -> bool {
    false
}

/// `bool WScriptMission_IsMission()` (0x30d480): a mission is.
pub fn wscript_mission_is_mission() -> bool {
    true
}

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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    done(c, ra, r.map(|()| 0));
}

fn a_playback_man_stop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = playback_man_stop(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_process_terminate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_process_terminate(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_create_mission(c: &mut Cpu) {
    adapt(c, e_wscript_man_create_mission)
}

fn e_wscript_man_create_mission(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_create_mission(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_wscript_man_start_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_start_process(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_stop_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_stop_process(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_post_trigger_event(c: &mut Cpu) {
    adapt(c, e_post_trigger_event)
}

fn e_post_trigger_event(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_post_trigger_event(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_post_jump_event(c: &mut Cpu) {
    adapt(c, e_post_jump_event)
}

fn e_post_jump_event(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_post_jump_event(c, a.w(0));
    Ok(Out::VOID)
}

fn a_post_trick_event(c: &mut Cpu) {
    adapt(c, e_post_trick_event)
}

fn e_post_trick_event(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_post_trick_event(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_post_wipeout_event(c: &mut Cpu) {
    adapt(c, e_post_wipeout_event)
}

fn e_post_wipeout_event(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_post_wipeout_event(c, a.w(0));
    Ok(Out::VOID)
}

fn a_post_reset_event(c: &mut Cpu) {
    adapt(c, e_post_reset_event)
}

fn e_post_reset_event(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_post_reset_event(c, a.w(0));
    Ok(Out::VOID)
}

fn a_wscript_man_activate_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_activate_process(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_deactivate_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_deactivate_process(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_deactivate_mission(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_deactivate_mission(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_get_hud_target_height(c: &mut Cpu) {
    adapt(c, e_wscript_man_get_hud_target_height)
}

fn e_wscript_man_get_hud_target_height(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(wscript_man_get_hud_target_height(c, a.w(0))?))
}

fn a_wscript_man_table_has_function(c: &mut Cpu) {
    adapt(c, e_wscript_man_table_has_function)
}

fn e_wscript_man_table_has_function(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        wscript_man_table_has_function(c, a.w(0), a.w(1), a.w(2)).map(u32::from)?,
    ))
}

fn a_wscript_man_call_table_function(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_call_table_function(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_has_obj_script1(c: &mut Cpu) {
    adapt(c, e_wscript_man_has_obj_script1)
}

fn e_wscript_man_has_obj_script1(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        wscript_man_has_obj_script1(c, a.w(0), a.w(1)).map(u32::from)?,
    ))
}

fn a_wscript_man_is_scripted_instance(c: &mut Cpu) {
    adapt(c, e_wscript_man_is_scripted_instance)
}

fn e_wscript_man_is_scripted_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        wscript_man_is_scripted_instance(c, a.w(0), a.w(1)).map(u32::from)?,
    ))
}

fn a_wscript_man_has_kill_script(c: &mut Cpu) {
    adapt(c, e_wscript_man_has_kill_script)
}

fn e_wscript_man_has_kill_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        wscript_man_has_kill_script(c, a.w(0), a.w(1)).map(u32::from)?,
    ))
}

fn a_wscript_man_run_obj_script0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_run_obj_script0(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_jump_to_task(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_jump_to_task(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_goto_task(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_goto_task(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_get_current_mission(c: &mut Cpu) {
    adapt(c, e_wscript_man_get_current_mission)
}

fn e_wscript_man_get_current_mission(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_get_current_mission(c, a.w(0))?))
}

fn a_wscript_process_list_ctor(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_ctor)
}

fn e_wscript_process_list_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_ctor(c, a.w(0))))
}

fn a_w_script_process_list_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_process_list_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_process_list_delete_by_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_process_list_delete_by_section(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_process_list_delete_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_process_list_delete_all(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_process_list_pop_front(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_pop_front)
}

fn e_wscript_process_list_pop_front(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_pop_front(c, a.w(0))))
}

fn a_wscript_process_list_push_front(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_push_front)
}

fn e_wscript_process_list_push_front(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_push_front(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_wscript_process_list_push_back(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_push_back)
}

fn e_wscript_process_list_push_back(c: &mut Cpu, a: &Args) -> Done {
    wscript_process_list_push_back(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_wscript_process_list_push_front_2(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_push_front_2)
}

fn e_wscript_process_list_push_front_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_push_front_2(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_wscript_process_list_remove(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_remove)
}

fn e_wscript_process_list_remove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_remove(c, a.w(0), a.w(1))))
}

fn a_wscript_process_list_find_by_id(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_find_by_id)
}

fn e_wscript_process_list_find_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_find_by_id(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_wscript_process_list_find_mission_by_id(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_find_mission_by_id)
}

fn e_wscript_process_list_find_mission_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_find_mission_by_id(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_wscript_process_list_contains(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_contains)
}

fn e_wscript_process_list_contains(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_contains(c, a.w(0), a.w(1))))
}

fn a_wscript_man_set_pending_rider_config(c: &mut Cpu) {
    adapt(c, e_wscript_man_set_pending_rider_config)
}

fn e_wscript_man_set_pending_rider_config(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_set_pending_rider_config(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_wscript_man_request_mission_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_request_mission_start(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_request_mission_cancel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_request_mission_cancel(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_w_script_man_request_mission_restart(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_man_request_mission_restart(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_deactivate_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_deactivate_all(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_define_collect_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_define_collect_set(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_w_script_man_collect_item(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = w_script_man_collect_item(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_wscript_man_get_collected_count(c: &mut Cpu) {
    adapt(c, e_wscript_man_get_collected_count)
}

fn e_wscript_man_get_collected_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_get_collected_count(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_wscript_man_add_collect_items(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_add_collect_items(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_wscriptman_load_process_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscriptman_load_process_list(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_reset_collect_set(c: &mut Cpu) {
    adapt(c, e_wscript_man_reset_collect_set)
}

fn e_wscript_man_reset_collect_set(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_reset_collect_set(c, a.w(0));
    Ok(Out::VOID)
}

fn a_wscript_man_collect_set_mark_item(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_collect_set_mark_item(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_collect_set_get_count(c: &mut Cpu) {
    adapt(c, e_wscript_man_collect_set_get_count)
}

fn e_wscript_man_collect_set_get_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_collect_set_get_count(c, a.w(0))?))
}

fn a_wscript_man_collect_set_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_collect_set_load(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_cmd_queue_ctor(c: &mut Cpu) {
    adapt(c, e_wscript_man_cmd_queue_ctor)
}

fn e_wscript_man_cmd_queue_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_cmd_queue_ctor(c, a.w(0))?))
}

fn a_wscript_man_reset_command_queue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_reset_command_queue(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_event_queue_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_event_queue_reset(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_event_queue_push(c: &mut Cpu) {
    adapt(c, e_wscript_man_event_queue_push)
}

fn e_wscript_man_event_queue_push(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_event_queue_push(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_wscript_man_sub_obj_dtor_d420(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_sub_obj_dtor_d420(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_rider_model_ctor(c: &mut Cpu) {
    adapt(c, e_rider_model_ctor)
}

fn e_rider_model_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_model_ctor(c, a.w(0))))
}

fn a_rider_model_alloc_model_refs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_model_alloc_model_refs(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_dead_node_ctor(c: &mut Cpu) {
    adapt(c, e_dead_node_ctor)
}

fn e_dead_node_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(dead_node_ctor(c, a.w(0), a.w(1))?))
}

fn a_wscript_man_call_func(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_call_func(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_on_object_trigger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_on_object_trigger(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_wscript_man_focus_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_focus_enter(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_save_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_save_process_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_save_process_list(c, arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_run_obj_script1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_run_obj_script1(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_run_kill_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_run_kill_script(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_has_obj_script5(c: &mut Cpu) {
    adapt(c, e_wscript_man_has_obj_script5)
}

fn e_wscript_man_has_obj_script5(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        wscript_man_has_obj_script5(c, a.w(0), a.w(1)).map(u32::from)?,
    ))
}

fn a_wscript_man_collect_set_save(c: &mut Cpu) {
    adapt(c, e_wscript_man_collect_set_save)
}

fn e_wscript_man_collect_set_save(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_collect_set_save(c, a.w(0), a.w(1))?))
}

fn a_wscript_process_list_find_by_name(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_find_by_name)
}

fn e_wscript_process_list_find_by_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_find_by_name(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_wscript_man_unlink_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_unlink_process(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_call_func_on_instance_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_call_func_on_instance_2(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_shutdown(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_process_command(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_process_command(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_call_process_func(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_call_process_func(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_call_task_func(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_call_task_func(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_wscript_man_collect_set_add_items(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_collect_set_add_items(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_rider_model_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_model_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_man_mission_command(c: &mut Cpu) {
    adapt(c, e_wscript_man_mission_command)
}

fn e_wscript_man_mission_command(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_mission_command(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_wscript_man_post_air_event(c: &mut Cpu) {
    adapt(c, e_wscript_man_post_air_event)
}

fn e_wscript_man_post_air_event(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_post_air_event(c, a.w(0));
    Ok(Out::VOID)
}

fn a_wscript_process_list_count(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_count)
}

fn e_wscript_process_list_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_count(c, a.w(0))))
}

fn a_wscript_man_get_event_arg(c: &mut Cpu) {
    adapt(c, e_wscript_man_get_event_arg)
}

fn e_wscript_man_get_event_arg(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_get_event_arg(c, a.w(0), a.w(2))))
}

// The adapters of list n6-wscript-wscriptman-5.

fn a_wscript_process_list_find_mission_by_name(c: &mut Cpu) {
    adapt(c, e_wscript_process_list_find_mission_by_name)
}

fn e_wscript_process_list_find_mission_by_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_process_list_find_mission_by_name(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_wscript_man_find_mission_by_id(c: &mut Cpu) {
    adapt(c, e_wscript_man_find_mission_by_id)
}

fn e_wscript_man_find_mission_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_find_mission_by_id(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_wscript_man_set_pending_request_a(c: &mut Cpu) {
    adapt(c, e_wscript_man_set_pending_request_a)
}

fn e_wscript_man_set_pending_request_a(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_set_pending_request_a(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_wscript_man_set_pending_request_b(c: &mut Cpu) {
    adapt(c, e_wscript_man_set_pending_request_b)
}

fn e_wscript_man_set_pending_request_b(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_set_pending_request_b(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_wscript_man_set_pending_request_c(c: &mut Cpu) {
    adapt(c, e_wscript_man_set_pending_request_c)
}

fn e_wscript_man_set_pending_request_c(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_set_pending_request_c(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_wscript_man_set_hud_height_target(c: &mut Cpu) {
    adapt(c, e_wscript_man_set_hud_height_target)
}

fn e_wscript_man_set_hud_height_target(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_set_hud_height_target(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_wscript_man_request_mission_abort(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_request_mission_abort(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_request_mission_end_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_request_mission_end_2(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_is_process_active(c: &mut Cpu) {
    adapt(c, e_wscript_man_is_process_active)
}

fn e_wscript_man_is_process_active(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        wscript_man_is_process_active(c, a.w(0), a.w(1)).map(u32::from)?,
    ))
}

fn a_wscriptman_debugprintf(c: &mut Cpu) {
    adapt(c, e_wscriptman_debugprintf)
}

fn e_wscriptman_debugprintf(c: &mut Cpu, a: &Args) -> Done {
    let v = wscriptman_debugprintf(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_wscript_man_static_init(c: &mut Cpu) {
    adapt(c, e_wscript_man_static_init)
}

fn e_wscript_man_static_init(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_static_init(c, a.d(0), a.d(1));
    Ok(Out::VOID)
}

fn a_wscriptman_pop_event(c: &mut Cpu) {
    adapt(c, e_wscriptman_pop_event)
}

fn e_wscriptman_pop_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscriptman_pop_event(c, a.w(0))?))
}

fn a_wscriptman_peek_event(c: &mut Cpu) {
    adapt(c, e_wscriptman_peek_event)
}

fn e_wscriptman_peek_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscriptman_peek_event(c, a.w(0))?))
}

fn a_wscriptprocess_run_callback(c: &mut Cpu) {
    adapt(c, e_wscriptprocess_run_callback)
}

fn e_wscriptprocess_run_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscriptprocess_run_callback(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_wscripttask_run_callback(c: &mut Cpu) {
    adapt(c, e_wscripttask_run_callback)
}

fn e_wscripttask_run_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscripttask_run_callback(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_wscriptman_global_ctors(c: &mut Cpu) {
    adapt(c, e_wscriptman_global_ctors)
}

fn e_wscriptman_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(wscriptman_global_ctors(c)?))
}

fn a_wscript_man_create_process_2(c: &mut Cpu) {
    adapt(c, e_wscript_man_create_process_2)
}

fn e_wscript_man_create_process_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_create_process_2(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_wscript_man_delete_process_by_id(c: &mut Cpu) {
    adapt(c, e_wscript_man_delete_process_by_id)
}

fn e_wscript_man_delete_process_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_delete_process_by_id(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_wscript_man_request_mission_playback_2(c: &mut Cpu) {
    adapt(c, e_wscript_man_request_mission_playback_2)
}

fn e_wscript_man_request_mission_playback_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_man_request_mission_playback_2(
        c,
        a.w(0),
    )?))
}

fn a_wscript_man_check_rider_gate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a1, a2, a3) = (
        crate::abi::arg64(c, 1),
        crate::abi::arg64(c, 2),
        crate::abi::arg64(c, 3),
    );
    let r = wscript_man_check_rider_gate(c, arg(c, 0), a1, a2, a3);
    done(c, ra, r);
}

fn a_wscript_man_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_man_load_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_mission_ctor(c: &mut Cpu) {
    adapt(c, e_wscript_mission_ctor)
}

fn e_wscript_mission_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_mission_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_wscript_mission_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_wscript_mission_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_v04(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_mission_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_v02(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_mission_v17(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_v17(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_mission_v18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_v18(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_mission_v19(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_v19(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_mission_v20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_mission_v20(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_wscript_man_render(c: &mut Cpu) {
    wscript_man_render();
    ret(c);
}

fn a_wscript_process_is_mission(c: &mut Cpu) {
    adapt(c, e_wscript_process_is_mission)
}

fn e_wscript_process_is_mission(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, wscript_process_is_mission() as u32);
    Ok(Out::VOID)
}

fn a_wscript_mission_is_mission(c: &mut Cpu) {
    adapt(c, e_wscript_mission_is_mission)
}

fn e_wscript_mission_is_mission(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, wscript_mission_is_mission() as u32);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// WScriptProcess_Terminate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_terminate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307d78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_terminate)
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
        let r = wscript_process_terminate(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CreateProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_create_process_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003094c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_create_process_2)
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
        let r = wscript_man_create_process_2(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_StartProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_start_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309750;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_start_process)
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
        let r = wscript_man_start_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_ActivateProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_activate_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309a60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_activate_process)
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
        let r = wscript_man_activate_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CallFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_call_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309c88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_call_func)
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
        let r = wscript_man_call_func(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_MissionCommand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_mission_command(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030a868;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_mission_command)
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
        let r = wscript_man_mission_command(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CallProcessFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_call_process_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030ac98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_call_process_func)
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
        let r = wscript_man_call_process_func(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CallTaskFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_call_task_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030ada8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_call_task_func)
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
        let r = wscript_man_call_task_func(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b058;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_ctor)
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
        let v = wscript_process_list_ctor(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_w_script_process_list_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b068;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_w_script_process_list_dtor)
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
        let r = w_script_process_list_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_DeleteBySection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_delete_by_section(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b0e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_delete_by_section)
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
        let r = wscript_process_list_delete_by_section(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_DeleteAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_delete_all(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b1b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_delete_all)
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
        let r = wscript_process_list_delete_all(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_PopFront called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_pop_front(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_pop_front)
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
        let v = wscript_process_list_pop_front(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_PushFront called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_push_front(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_push_front)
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
        let v = wscript_process_list_push_front(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_IsProcessActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_is_process_active(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_is_process_active)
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
        let r = wscript_man_is_process_active(c, x0, x1);
        done(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_ResetCollectSet called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_reset_collect_set(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_reset_collect_set)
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
        wscript_man_reset_collect_set(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CmdQueueCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_cmd_queue_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c738;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_cmd_queue_ctor)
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
        let r = wscript_man_cmd_queue_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_ResetCommandQueue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_reset_command_queue(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_reset_command_queue)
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
        let r = wscript_man_reset_command_queue(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PlaybackMan_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_playback_man_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026cdf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_playback_man_stop)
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
        let r = playback_man_stop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_StopProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_stop_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309798;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_stop_process)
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
        let r = wscript_man_stop_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_PostTriggerEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_post_trigger_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003097e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_post_trigger_event)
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
        wscript_man_post_trigger_event(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_DeactivateProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_deactivate_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_deactivate_process)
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
        let r = wscript_man_deactivate_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_DeactivateMission called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_deactivate_mission(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309b00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_deactivate_mission)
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
        let r = wscript_man_deactivate_mission(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CallTableFunction called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_call_table_function(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_call_table_function)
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
        let r = wscript_man_call_table_function(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_Shutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_shutdown(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309f18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_shutdown)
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
        let r = wscript_man_shutdown(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_HasObjScript1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_has_obj_script1(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030a270;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_has_obj_script1)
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
        let r = wscript_man_has_obj_script1(c, x0, x1);
        done(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_RunObjScript1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_run_obj_script1(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030a298;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_run_obj_script1)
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
        let r = wscript_man_run_obj_script1(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_ProcessCommand called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_process_command(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030a728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_process_command)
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
        let r = wscript_man_process_command(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_GetCurrentMission called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_get_current_mission(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030aeb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_get_current_mission)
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
        let r = wscript_man_get_current_mission(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_Count called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_count(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_count)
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
        let v = wscript_process_list_count(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_PushBack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_push_back(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b270;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_push_back)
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
        wscript_process_list_push_back(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_Remove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_remove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b2d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_remove)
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
        let v = wscript_process_list_remove(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_FindById called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_find_by_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_find_by_id)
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
        let v = wscript_process_list_find_by_id(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_FindMissionById called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_find_mission_by_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b388;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_find_mission_by_id)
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
        let r = wscript_process_list_find_mission_by_id(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_Contains called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_contains(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_contains)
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
        let v = wscript_process_list_contains(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_LoadProcessList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscriptman_load_process_list(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030bee8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscriptman_load_process_list)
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
        let r = wscriptman_load_process_list(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CollectSetMarkItem called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_collect_set_mark_item(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c3e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_collect_set_mark_item)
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
        let r = wscript_man_collect_set_mark_item(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CollectSetSave called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_collect_set_save(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c6c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_collect_set_save)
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
        let r = wscript_man_collect_set_save(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CollectSetLoad called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_collect_set_load(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c700;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_collect_set_load)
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
        let r = wscript_man_collect_set_load(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_EventQueuePush called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_event_queue_push(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c7c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_event_queue_push)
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
        wscript_man_event_queue_push(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c8d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_static_init)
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
        wscript_man_static_init(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DeadNode_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dead_node_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003506d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dead_node_ctor)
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
        let r = dead_node_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CreateMission called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_create_mission(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309568;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_create_mission)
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
        let r = wscript_man_create_mission(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMission_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_mission_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_mission_ctor)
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
        let r = wscript_mission_ctor(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcessList_PushFront_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_process_list_push_front_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b2c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_process_list_push_front_2)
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
        let v = wscript_process_list_push_front_2(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_SaveProcessList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_save_process_list(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030bc80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_save_process_list)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = wscript_man_save_process_list(c, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CollectSetGetCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_collect_set_get_count(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_collect_set_get_count)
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
        let r = wscript_man_collect_set_get_count(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CollectSetAddItems called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_collect_set_add_items(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c4a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_collect_set_add_items)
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
        let r = wscript_man_collect_set_add_items(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_EventQueueReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_man_event_queue_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_wscript_man_event_queue_reset)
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
        let r = wscript_man_event_queue_reset(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_cdf8, a_playback_man_stop, "PlaybackMan_Stop"),
    (
        0x0030_7d78,
        a_wscript_process_terminate,
        "WScriptProcess_Terminate",
    ),
    (
        0x0030_9568,
        a_wscript_man_create_mission,
        "WScriptMan_CreateMission",
    ),
    (
        0x0030_9750,
        a_wscript_man_start_process,
        "WScriptMan_StartProcess",
    ),
    (
        0x0030_9798,
        a_wscript_man_stop_process,
        "WScriptMan_StopProcess",
    ),
    (
        0x0030_97e0,
        a_post_trigger_event,
        "WScriptMan_PostTriggerEvent",
    ),
    (0x0030_9848, a_post_jump_event, "WScriptMan_PostJumpEvent"),
    (0x0030_9918, a_post_trick_event, "WScriptMan_PostTrickEvent"),
    (
        0x0030_9990,
        a_post_wipeout_event,
        "WScriptMan_PostWipeoutEvent",
    ),
    (0x0030_99f8, a_post_reset_event, "WScriptMan_PostResetEvent"),
    (
        0x0030_9a60,
        a_wscript_man_activate_process,
        "WScriptMan_ActivateProcess",
    ),
    (
        0x0030_9aa0,
        a_wscript_man_deactivate_process,
        "WScriptMan_DeactivateProcess",
    ),
    (
        0x0030_9b00,
        a_wscript_man_deactivate_mission,
        "WScriptMan_DeactivateMission",
    ),
    (
        0x0030_9ba8,
        a_wscript_man_get_hud_target_height,
        "WScriptMan_GetHudTargetHeight",
    ),
    (
        0x0030_9dd0,
        a_wscript_man_table_has_function,
        "WScriptMan_TableHasFunction",
    ),
    (
        0x0030_9e50,
        a_wscript_man_call_table_function,
        "WScriptMan_CallTableFunction",
    ),
    (
        0x0030_a270,
        a_wscript_man_has_obj_script1,
        "WScriptMan_HasObjScript1",
    ),
    (
        0x0030_a310,
        a_wscript_man_is_scripted_instance,
        "WScriptMan_IsScriptedInstance",
    ),
    (
        0x0030_a598,
        a_wscript_man_has_kill_script,
        "WScriptMan_HasKillScript",
    ),
    (
        0x0030_a610,
        a_wscript_man_run_obj_script0,
        "WScriptMan_RunObjScript0",
    ),
    (
        0x0030_a6d8,
        a_wscript_man_jump_to_task,
        "WScriptMan_JumpToTask",
    ),
    (0x0030_a700, a_wscript_man_goto_task, "WScriptMan_GotoTask"),
    (
        0x0030_aeb8,
        a_wscript_man_get_current_mission,
        "WScriptMan_GetCurrentMission",
    ),
    (
        0x0030_b058,
        a_wscript_process_list_ctor,
        "WScriptProcessList_ctor",
    ),
    (
        0x0030_b068,
        a_w_script_process_list_dtor,
        "WScriptProcessList_dtor",
    ),
    (
        0x0030_b0e8,
        a_wscript_process_list_delete_by_section,
        "WScriptProcessList_DeleteBySection",
    ),
    (
        0x0030_b1b8,
        a_wscript_process_list_delete_all,
        "WScriptProcessList_DeleteAll",
    ),
    (
        0x0030_b208,
        a_wscript_process_list_pop_front,
        "WScriptProcessList_PopFront",
    ),
    (
        0x0030_b260,
        a_wscript_process_list_push_front,
        "WScriptProcessList_PushFront",
    ),
    (
        0x0030_b270,
        a_wscript_process_list_push_back,
        "WScriptProcessList_PushBack",
    ),
    (
        0x0030_b2c0,
        a_wscript_process_list_push_front_2,
        "WScriptProcessList_PushFront_2",
    ),
    (
        0x0030_b2d0,
        a_wscript_process_list_remove,
        "WScriptProcessList_Remove",
    ),
    (
        0x0030_b320,
        a_wscript_process_list_find_by_id,
        "WScriptProcessList_FindById",
    ),
    (
        0x0030_b388,
        a_wscript_process_list_find_mission_by_id,
        "WScriptProcessList_FindMissionById",
    ),
    (
        0x0030_b428,
        a_wscript_process_list_contains,
        "WScriptProcessList_Contains",
    ),
    (
        0x0030_b520,
        a_wscript_man_set_pending_rider_config,
        "WScriptMan_SetPendingRiderConfig",
    ),
    (
        0x0030_b540,
        a_wscript_man_request_mission_start,
        "WScriptMan_RequestMissionStart",
    ),
    (
        0x0030_b658,
        a_wscript_man_request_mission_cancel,
        "WScriptMan_RequestMissionCancel",
    ),
    (
        0x0030_b6f8,
        a_w_script_man_request_mission_restart,
        "WScriptMan_RequestMissionRestart",
    ),
    (
        0x0030_b7f8,
        a_wscript_man_deactivate_all,
        "WScriptMan_DeactivateAll",
    ),
    (
        0x0030_b928,
        a_wscript_man_define_collect_set,
        "WScriptMan_DefineCollectSet",
    ),
    (
        0x0030_b9a0,
        a_w_script_man_collect_item,
        "WScriptMan_CollectItem",
    ),
    (
        0x0030_ba80,
        a_wscript_man_get_collected_count,
        "WScriptMan_GetCollectedCount",
    ),
    (
        0x0030_bac8,
        a_wscript_man_add_collect_items,
        "WScriptMan_AddCollectItems",
    ),
    (
        0x0030_bee8,
        a_wscriptman_load_process_list,
        "WScriptMan_LoadProcessList",
    ),
    (
        0x0030_c390,
        a_wscript_man_reset_collect_set,
        "WScriptMan_ResetCollectSet",
    ),
    (
        0x0030_c3e0,
        a_wscript_man_collect_set_mark_item,
        "WScriptMan_CollectSetMarkItem",
    ),
    (
        0x0030_c468,
        a_wscript_man_collect_set_get_count,
        "WScriptMan_CollectSetGetCount",
    ),
    (
        0x0030_c700,
        a_wscript_man_collect_set_load,
        "WScriptMan_CollectSetLoad",
    ),
    (
        0x0030_c738,
        a_wscript_man_cmd_queue_ctor,
        "WScriptMan_CmdQueueCtor",
    ),
    (
        0x0030_c760,
        a_wscript_man_reset_command_queue,
        "WScriptMan_ResetCommandQueue",
    ),
    (
        0x0030_c790,
        a_wscript_man_event_queue_reset,
        "WScriptMan_EventQueueReset",
    ),
    (
        0x0030_c7c0,
        a_wscript_man_event_queue_push,
        "WScriptMan_EventQueuePush",
    ),
    (
        0x0030_d420,
        a_wscript_man_sub_obj_dtor_d420,
        "WScriptMan_SubObjDtor_d420",
    ),
    (0x0030_d4b8, a_rider_model_ctor, "RiderModel_ctor"),
    (
        0x0030_d840,
        a_rider_model_alloc_model_refs,
        "RiderModel_AllocModelRefs",
    ),
    (0x0035_06d8, a_dead_node_ctor, "DeadNode_ctor"),
    (0x0030_9c88, a_wscript_man_call_func, "WScriptMan_CallFunc"),
    (
        0x0030_a060,
        a_wscript_man_on_object_trigger,
        "WScriptMan_OnObjectTrigger",
    ),
    (
        0x0030_a3a0,
        a_wscript_man_focus_enter,
        "WScriptMan_FocusEnter",
    ),
    (
        0x0030_bb10,
        a_wscript_man_save_state,
        "WScriptMan_SaveState",
    ),
    (
        0x0030_bc80,
        a_wscript_man_save_process_list,
        "WScriptMan_SaveProcessList",
    ),
    (
        0x0030_a298,
        a_wscript_man_run_obj_script1,
        "WScriptMan_RunObjScript1",
    ),
    (
        0x0030_98b0,
        a_wscript_man_post_air_event,
        "WScriptMan_PostAirEvent",
    ),
    (
        0x0030_b228,
        a_wscript_process_list_count,
        "WScriptProcessList_Count",
    ),
    (
        0x0030_c6c8,
        a_wscript_man_collect_set_save,
        "WScriptMan_CollectSetSave",
    ),
    (
        0x0030_a5c0,
        a_wscript_man_run_kill_script,
        "WScriptMan_RunKillScript",
    ),
    (
        0x0030_a868,
        a_wscript_man_mission_command,
        "WScriptMan_MissionCommand",
    ),
    (
        0x0030_c4a8,
        a_wscript_man_collect_set_add_items,
        "WScriptMan_CollectSetAddItems",
    ),
    (0x0030_d540, a_rider_model_dtor, "RiderModel_dtor"),
    (0x0030_9f18, a_wscript_man_shutdown, "WScriptMan_Shutdown"),
    (
        0x0030_96f0,
        a_wscript_man_unlink_process,
        "WScriptMan_UnlinkProcess",
    ),
    (
        0x0030_9d20,
        a_wscript_man_call_func_on_instance_2,
        "WScriptMan_CallFuncOnInstance",
    ),
    (
        0x0030_a660,
        a_wscript_man_has_obj_script5,
        "WScriptMan_HasObjScript5",
    ),
    (
        0x0030_a728,
        a_wscript_man_process_command,
        "WScriptMan_ProcessCommand",
    ),
    (
        0x0030_ac98,
        a_wscript_man_call_process_func,
        "WScriptMan_CallProcessFunc",
    ),
    (
        0x0030_ada8,
        a_wscript_man_call_task_func,
        "WScriptMan_CallTaskFunc",
    ),
    (
        0x0030_af08,
        a_wscript_man_get_event_arg,
        "WScriptMan_GetEventArg",
    ),
    (
        0x0030_b350,
        a_wscript_process_list_find_by_name,
        "WScriptProcessList_FindByName",
    ),
    (
        0x0030_b3f0,
        a_wscript_process_list_find_mission_by_name,
        "WScriptProcessList_FindMissionByName",
    ),
    (
        0x0030_b458,
        a_wscript_man_find_mission_by_id,
        "WScriptMan_FindMissionById",
    ),
    (
        0x0030_b4c0,
        a_wscript_man_set_pending_request_a,
        "WScriptMan_SetPendingRequestA",
    ),
    (
        0x0030_b4d8,
        a_wscript_man_set_pending_request_b,
        "WScriptMan_SetPendingRequestB",
    ),
    (
        0x0030_b4f0,
        a_wscript_man_set_pending_request_c,
        "WScriptMan_SetPendingRequestC",
    ),
    (
        0x0030_b508,
        a_wscript_man_set_hud_height_target,
        "WScriptMan_SetHudHeightTarget",
    ),
    (
        0x0030_b608,
        a_wscript_man_request_mission_abort,
        "WScriptMan_RequestMissionAbort",
    ),
    (
        0x0030_b758,
        a_wscript_man_request_mission_end_2,
        "WScriptMan_RequestMissionEnd",
    ),
    (
        0x0030_b898,
        a_wscript_man_is_process_active,
        "WScriptMan_IsProcessActive",
    ),
    (
        0x0030_c898,
        a_wscriptman_debugprintf,
        "WScriptMan_DebugPrintf",
    ),
    (
        0x0030_c8d8,
        a_wscript_man_static_init,
        "WScriptMan_StaticInit",
    ),
    (0x0030_d348, a_wscriptman_pop_event, "WScriptMan_PopEvent"),
    (0x0030_d368, a_wscriptman_peek_event, "WScriptMan_PeekEvent"),
    (
        0x0030_d3e0,
        a_wscriptprocess_run_callback,
        "WScriptProcess_RunCallback",
    ),
    (
        0x0030_d400,
        a_wscripttask_run_callback,
        "WScriptTask_RunCallback",
    ),
    (
        0x0030_d498,
        a_wscriptman_global_ctors,
        "WScriptMan_GlobalCtors",
    ),
    (
        0x0030_94c8,
        a_wscript_man_create_process_2,
        "WScriptMan_CreateProcess",
    ),
    (
        0x0030_9618,
        a_wscript_man_delete_process_by_id,
        "WScriptMan_DeleteProcessById",
    ),
    (
        0x0030_b590,
        a_wscript_man_request_mission_playback_2,
        "WScriptMan_RequestMissionPlayback",
    ),
    (
        0x0030_bfc0,
        a_wscript_man_check_rider_gate,
        "WScriptMan_CheckRiderGate",
    ),
    (
        0x0030_bd20,
        a_wscript_man_load_state,
        "WScriptMan_LoadState",
    ),
    (0x0030_7128, a_wscript_mission_ctor, "WScriptMission_ctor"),
    (0x0030_71c8, a_wscript_mission_dtor, "WScriptMission_dtor"),
    (0x0030_71f0, a_wscript_mission_v04, "WScriptMission_v04"),
    (0x0030_7240, a_wscript_mission_v02, "WScriptMission_v02"),
    (0x0030_72b0, a_wscript_mission_v17, "WScriptMission_v17"),
    (0x0030_7308, a_wscript_mission_v18, "WScriptMission_v18"),
    (0x0030_74c0, a_wscript_mission_v19, "WScriptMission_v19"),
    (0x0030_7568, a_wscript_mission_v20, "WScriptMission_v20"),
    (0x0030_b4b8, a_wscript_man_render, "WScriptMan_Render"),
    (
        0x0030_d3d8,
        a_wscript_process_is_mission,
        "WScriptProcess_IsMission",
    ),
    (
        0x0030_d480,
        a_wscript_mission_is_mission,
        "WScriptMission_IsMission",
    ),
    // WScriptMan_FocusLeave (0x30a460) stays on its old body: its boundary test differs on
    // seed 47 (target/gate/native/open.tsv).
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::maybe_stale;
    use crate::difftest::store32;
    use crate::difftest::{DATA, Rng};
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::{
        ProcessList, WScriptCacheEntry, WScriptMissionPart, WScriptProcess, WScriptTask,
    };

    const CACHE_TABLE: u32 = 0x4;
    const WORLD_INFO: u32 = 0x0;
    const WORLD_CACHE: u32 = 0x4;

    const CACHE_HANDLES: u32 = 0x0;
    const HANDLES_BY_LOW: u32 = 0x8;
    const HANDLE_ENTRY_TABLE: u32 = 0x1c;
    const WORLD_PTR: u32 = 0x004a_30f0 + 0x16c8;
    const SECTION_REFS: u32 = 0x1c;

    const SEEDS: u32 = 300;
    /// The manager fields the shutdown clears (`+0x290`..`+0x2a8`).
    const SHUTDOWN_CLEARED: [u32; 5] = [0x290, 0x294, 0x298, 0x2a4, 0x2a8];
    /// Where the wrappers store `v0` / `f0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fake callees (the real bodies run when it is off), their call counter,
    /// the script of the answers (64-bit, by call index) and the log of the calls (the target
    /// and the arguments the callee takes, by call index; stack addresses are normalised).
    const GATE: u32 = DATA + 0x5000;
    const COUNTER: u32 = DATA + 0x5004;
    const ANSWERS: u32 = DATA + 0x5010;
    const LOG: u32 = DATA + 0x5100;
    const MAGIC: u32 = 0x5d00_0106;
    /// What a pointer into the stack is logged as.
    const STACK_MARK: u32 = 0x5ac0_0000;

    /// The playback manager, the process, its vtable, the trick record, a list node.
    const PM: u32 = DATA + 0x100;
    const PROC: u32 = DATA + 0x200;
    const VT: u32 = DATA + 0x400;
    const TRICK: u32 = DATA + 0x500;
    const NODE: u32 = DATA + 0x600;
    /// The manager (up to `+0x500`).
    const MAN: u32 = DATA + 0x1000;
    /// An object, the cache, its script table and the records, the key cell and the entry the
    /// Luno table answers.
    const OBJ: u32 = DATA + 0x1600;
    const CACHE: u32 = DATA + 0x1700;
    const SCRIPTS: u32 = DATA + 0x1740;
    const RECORDS: u32 = DATA + 0x1780;
    const KEY_CELL: u32 = DATA + 0x1a00;
    const LUNO_ENTRY: u32 = DATA + 0x1a40;
    /// The handle tables of the HUD lookup.
    const HANDLES: u32 = DATA + 0x1800;
    const BY_LOW: u32 = DATA + 0x1840;
    const ENTRY: u32 = DATA + 0x1900;
    const ENTRY_TABLE: u32 = DATA + 0x1940;
    /// The `SSXApp` chain, the players' array and object, its vtable, the answered target and the
    /// base of the records the point is read from.
    const APP: u32 = DATA + 0x7000;
    const GAME: u32 = DATA + 0x7100;
    const PLAYERS: u32 = DATA + 0x7200;
    const PLAYER_OBJ: u32 = DATA + 0x7400;
    const PLAYER_VT: u32 = DATA + 0x7d00;
    const TARGET: u32 = DATA + 0x7e00;
    const POINTS: u32 = DATA + 0x7f00;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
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

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 9] = [0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 100.0, -77.25, -0.0];
        if r.next_u32() % 7 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 9) as usize].to_bits()
        }
    }

    /// The answers of the fake callees, by call index (the rest are zero).
    fn answers(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.bus.write64(ANSWERS + 8 * i as u32, *v);
        }
    }

    /// Zero the stack words the old bodies copy (never written by them) so that both sides
    /// read the same thing.
    fn zero_stack(c: &mut Cpu) {
        let sp = c.g[SP][0] as u32;
        for a in (sp - 0x400..sp).step_by(4) {
            c.bus.write32(a, 0);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let setup = |c: &mut Cpu, seed: u32| prepare(c, seed, entry, fix);
        fakes::boundary_mapped(typed, seeds, &setup, fakes::kernel_map, &[]);
    }

    /// [`run`], and `seeds` more machines on which one of the first `calls` calls does not come
    /// back, each in turn.
    fn run_stops(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run(typed, entry, seeds, fix);
        let setup = |c: &mut Cpu, seed: u32| prepare(c, seed, entry, fix);
        fakes::boundary_mapped_unwinding(typed, seeds, calls, &setup, fakes::kernel_map, &[]);
    }

    /// A scrambled machine at `entry` with the fakes armed, then `fix`.
    fn prepare(c: &mut Cpu, seed: u32, entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let mut r = fakes::machine(c, seed, 0x5d00_0100 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        fix(c, &mut r, seed);
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// A logged value: pointers into the test stack (buffers the two sides lay out differently)
    /// are all the same.
    fn norm(v: u32) -> u32 {
        let sp = crate::difftest::SP;
        if (sp - 0x4000..sp + 0x100).contains(&v) {
            STACK_MARK
        } else {
            v
        }
    }

    /// How many argument registers the callee takes (the others hold the old body's stale
    /// values, which are not logged).
    fn takes(target: u32) -> usize {
        match target {
            PLAYBACK_STOP_PLAYBACK
            | PLAYBACK_STOP_RECORDING
            | LUNO_AS_ID
            | LUNO_VM_PASS_THROUGH
            | PLAYBACK_MAN_STOP
            | PLAYBACK_CLEAR_WORLD_STATE_SAVED
            | REPLAY_RESET
            | REPLAY_ADVANCE_FROM_STATE10
            | RIDER_FORCE_RESET
            | EVENT_QUEUE_RESET
            | PROCESS_LIST_POP_FRONT
            | PROCESS_TERMINATE
            | BUILTIN_DELETE
            | EVENT_QUEUE_POP
            | EVENT_QUEUE_PEEK => 1,
            WORLD_GET_OBJECT_SCRIPT_FUNC | MAN_CALL_PROCESS_FUNC | MAN_CALL_TASK_FUNC => 3,
            EA_MEM_ALLOC_NAMED | LUNO_VM_CALL | PROCESS_CTOR => 4,
            AUDIO_GET_INSTANCE | BE_LIBRARY_GET_INSTANCE => 0,
            COLLECT_SET_RESET | COMMAND_QUEUE_RESET | BE_TRACK_PEAK => 1,
            AUDIO_PLAY_MULTIPLIER_SFX
            | RIDER_ON_ITEM_COLLECTED
            | LUNO_REGISTER_SET_RAW
            | BE_MISSION_GET_COLLECTED_COUNT
            | EA_MEMSET => 3,
            BE_MISSION_SET_COLLECTED
            | COLLECT_SET_ADD_ITEMS
            | WORLD_OBJ_CTOR
            | OPERATOR_NEW_NAMED => 4,
            WSCRIPT_MISSION_CTOR => 5,
            AVALANCHE_DESTROY_ALL
            | MEM_FREE
            | PROCESS_LIST_COUNT
            | MAN_GET_CURRENT_MISSION
            | MAN_MISSION_TYPE2_ACTIVE
            | STREAMER_SECTION_COUNT => 1,
            MAN_PROCESS_COMMAND | SAVE_PROCESS_LIST | LUNO_TABLE_WRITE => 3,
            EVENT_QUEUE_PUSH | MISSION_IS_COLLECTED => 4,
            LUNO_TABLE_CLEAR
            | PROCESS_START
            | RIDER_RESET_MISSION_METRIX
            | AUDIO_ON_MISSION_COMPLETE
            | MAN_RUN_MISSION_SETUP => 1,
            LOAD_PROCESS_LIST | LUNO_TABLE_READ | MC_SET_FLAG0 | MC_SET_FLAG1 | MC_SET_FLAG2
            | MC_SET_COMPLETE | MC_SET_FLAG4 => 3,
            RIDER_ON_MISSION_COMPLETED => 4,
            _ => 2,
        }
    }

    /// Answer the call: log the target and arguments, answer from the script, return.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let at = LOG + 0x20 * (n % 16);
        c.bus.write32(at, target);
        for (i, reg) in [A0, A1, A2, A3, T0]
            .into_iter()
            .enumerate()
            .take(takes(target))
        {
            let v = norm(c.g[reg][0] as u32);
            c.bus.write32(at + 4 + 4 * i as u32, v);
        }
        if target == WORLD_GET_OBJECT_SCRIPT_FUNC && c.bus.read32(STREAM_MODE) == 1 {
            // A stream read: the answer's low word lands in the buffer (the second argument).
            let buf = c.g[A1][0] as u32;
            let v = c.bus.read64(ANSWERS + 8 * (n % 8)) as u32;
            c.bus.write32(buf, v);
        }
        if target == EA_MEMSET && c.bus.read32(MEMSET_MODE) == 1 {
            // The fill itself (the queue clears): the bytes the callee writes.
            let (dst, v, n) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), v);
            }
        }
        if target == LUNO_REGISTER_SET_RAW {
            // The whole 64-bit value register (the function value).
            let hi = (c.g[A1][0] >> 32) as u32;
            c.bus.write32(at + 0x1c, hi);
        }
        if target == MAN_CALL_FUNC {
            // The function cell the caller passes (a frame word).
            let p = c.g[A1][0] as u32;
            let v = c.bus.read32(p);
            c.bus.write32(at + 0x18, v);
        }
        c.g[V0][0] = c.bus.read64(ANSWERS + 8 * (n % 8));
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    macro_rules! gates {
        ($(($name:ident, $addr:expr, $slot:expr, $gen:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_stop_playback, PLAYBACK_STOP_PLAYBACK, ssx3_ee::s07::OVERRIDE_0026CD20, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_stop_recording, PLAYBACK_STOP_RECORDING, ssx3_ee::s07::OVERRIDE_0026CDD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_table_dtor, LUNO_TABLE_DTOR, ssx3_ee::s05::OVERRIDE_00224DF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_as_id, LUNO_AS_ID, ssx3_ee::s05::OVERRIDE_00226620, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_find, LUNO_TABLE_FIND, ssx3_ee::s05::OVERRIDE_00225248, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_pass_through, LUNO_VM_PASS_THROUGH, ssx3_ee::s05::OVERRIDE_002224A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_vm_call, LUNO_VM_CALL, ssx3_ee::s05::OVERRIDE_002224B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reg_dtor, LUNO_REGISTER_DTOR, ssx3_ee::s05::OVERRIDE_00225B90, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_alloc, EA_MEM_ALLOC_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mission_ctor, WSCRIPT_MISSION_CTOR, ssx3_ee::s10::OVERRIDE_00307128, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_push_front_2, PROCESS_LIST_PUSH_FRONT_2, ssx3_ee::s10::OVERRIDE_0030B2C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_push_front, PROCESS_LIST_PUSH_FRONT, ssx3_ee::s10::OVERRIDE_0030B260, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_remove, PROCESS_LIST_REMOVE, ssx3_ee::s10::OVERRIDE_0030B2D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_contains, PROCESS_LIST_CONTAINS, ssx3_ee::s10::OVERRIDE_0030B428, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_deactivate, MAN_DEACTIVATE_PROCESS, ssx3_ee::s10::OVERRIDE_00309AA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_call_func, MAN_CALL_FUNC, ssx3_ee::s10::OVERRIDE_00309C88, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_has_script1, MAN_HAS_OBJ_SCRIPT1, ssx3_ee::s10::OVERRIDE_0030A270, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_has_script3, MAN_HAS_OBJ_SCRIPT3, ssx3_ee::s10::OVERRIDE_0030A2E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_script_func, WORLD_GET_OBJECT_SCRIPT_FUNC, ssx3_ee::s13::OVERRIDE_003A6B78, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_playback_stop, PLAYBACK_MAN_STOP, ssx3_ee::s07::OVERRIDE_0026CDF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_clear_world, PLAYBACK_CLEAR_WORLD_STATE_SAVED, ssx3_ee::s07::OVERRIDE_0026CBB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_replay_reset, REPLAY_RESET, ssx3_ee::s07::OVERRIDE_0026F228, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_replay_advance, REPLAY_ADVANCE_FROM_STATE10, ssx3_ee::s07::OVERRIDE_0026F7B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_force_reset, RIDER_FORCE_RESET, ssx3_ee::s00::OVERRIDE_001235F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_queue_reset, EVENT_QUEUE_RESET, ssx3_ee::s10::OVERRIDE_0030C790, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_pop_front, PROCESS_LIST_POP_FRONT, ssx3_ee::s10::OVERRIDE_0030B208, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_find_by_id, PROCESS_LIST_FIND_BY_ID, ssx3_ee::s10::OVERRIDE_0030B320, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_find_mission, PROCESS_LIST_FIND_MISSION_BY_ID, ssx3_ee::s10::OVERRIDE_0030B388, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_terminate, PROCESS_TERMINATE, ssx3_ee::s10::OVERRIDE_00307D78, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_jump, PROCESS_JUMP_TO_TASK, ssx3_ee::s10::OVERRIDE_00307EC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_goto, PROCESS_GOTO_TASK, ssx3_ee::s10::OVERRIDE_00307F58, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_delete, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_section_func, WORLD_GET_SECTION_SCRIPT_FUNC, ssx3_ee::s13::OVERRIDE_003A6D18, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_raw, LUNO_REGISTER_SET_RAW, ssx3_ee::s05::OVERRIDE_00226600, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_table_ctor, LUNO_TABLE_CTOR, ssx3_ee::s05::OVERRIDE_00224DA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_post_trigger, POST_TRIGGER_EVENT, ssx3_ee::s10::OVERRIDE_003097E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_world_obj_ctor, WORLD_OBJ_CTOR, ssx3_ee::s11::OVERRIDE_0034FB00, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_new_named, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_memset, EA_MEMSET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_be_instance, BE_LIBRARY_GET_INSTANCE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_be_interface, BE_LIBRARY_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_collected, BE_MISSION_SET_COLLECTED, ssx3_ee::s01::OVERRIDE_00153B00, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_get_collected, BE_MISSION_GET_COLLECTED_COUNT, ssx3_ee::s01::OVERRIDE_00153498, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_audio_instance, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_play_sfx, AUDIO_PLAY_MULTIPLIER_SFX, ssx3_ee::s08::OVERRIDE_0029CED8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_track_peak, BE_TRACK_PEAK, ssx3_ee::s01::OVERRIDE_00144C98, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_item_points, BE_COLLECT_ITEM_POINTS, ssx3_ee::s01::OVERRIDE_00151178, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_item_collected, RIDER_ON_ITEM_COLLECTED, ssx3_ee::s00::OVERRIDE_0010F338, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_push_back, PROCESS_LIST_PUSH_BACK, ssx3_ee::s10::OVERRIDE_0030B270, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_load_state, PROCESS_LOAD_STATE, ssx3_ee::s10::OVERRIDE_00308118, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mark_item, COLLECT_SET_MARK_ITEM, ssx3_ee::s10::OVERRIDE_0030C3E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_count, COLLECT_SET_GET_COUNT, ssx3_ee::s10::OVERRIDE_0030C468, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_add_items, COLLECT_SET_ADD_ITEMS, ssx3_ee::s10::OVERRIDE_0030C4A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reset_set, COLLECT_SET_RESET, ssx3_ee::s10::OVERRIDE_0030C390, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reset_cmd_queue, COMMAND_QUEUE_RESET, ssx3_ee::s10::OVERRIDE_0030C760, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_destroy_all, AVALANCHE_DESTROY_ALL, ssx3_ee::s09::OVERRIDE_002D9B40, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_section_count, STREAMER_SECTION_COUNT, ssx3_ee::s13::OVERRIDE_003A9800, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_shutdown_funcs, SECTION_SHUTDOWN_FUNCS, ssx3_ee::s13::OVERRIDE_003A6BD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_shutdown_count, SECTION_SHUTDOWN_COUNT, ssx3_ee::s13::OVERRIDE_003A6BA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_save_process, PROCESS_SAVE_STATE, ssx3_ee::s10::OVERRIDE_00308038, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_list_count, PROCESS_LIST_COUNT, ssx3_ee::s10::OVERRIDE_0030B228, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_cache_data, CACHE_GET_DATA, ssx3_ee::s13::OVERRIDE_003ACA38, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_table_write, LUNO_TABLE_WRITE, ssx3_ee::s05::OVERRIDE_002257E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mem_free, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_str_hash, STR_HASH, ssx3_ee::s10::OVERRIDE_00317670, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_next_task, PROCESS_NEXT_TASK, ssx3_ee::s10::OVERRIDE_00307E10, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_start_process, MAN_START_PROCESS, ssx3_ee::s10::OVERRIDE_00309750, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_stop_process, MAN_STOP_PROCESS, ssx3_ee::s10::OVERRIDE_00309798, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_collect_save, COLLECT_SET_SAVE, ssx3_ee::s10::OVERRIDE_0030C6C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_save_list, SAVE_PROCESS_LIST, ssx3_ee::s10::OVERRIDE_0030BC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_run_script1, RUN_OBJ_SCRIPT1, ssx3_ee::s10::OVERRIDE_0030A298, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_process_command, MAN_PROCESS_COMMAND, ssx3_ee::s10::OVERRIDE_0030A728, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_current_mission, MAN_GET_CURRENT_MISSION, ssx3_ee::s10::OVERRIDE_0030AEB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_queue_push, EVENT_QUEUE_PUSH, ssx3_ee::s10::OVERRIDE_0030C7C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_type2_active, MAN_MISSION_TYPE2_ACTIVE, ssx3_ee::s10::OVERRIDE_0030B8C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_q_flag1, MC_QUERY_FLAG1, ssx3_ee::s01::OVERRIDE_00153DD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_q_flag0, MC_QUERY_FLAG0, ssx3_ee::s01::OVERRIDE_00153E28, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_q_flag2, MC_QUERY_FLAG2, ssx3_ee::s01::OVERRIDE_00153E80, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_q_complete, MC_QUERY_COMPLETE, ssx3_ee::s01::OVERRIDE_00153D78, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_q_prereq, MC_QUERY_PREREQ, ssx3_ee::s01::OVERRIDE_00153FD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_q_flag4, MC_QUERY_FLAG4, ssx3_ee::s01::OVERRIDE_00153ED8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_is_collected, MISSION_IS_COLLECTED, ssx3_ee::s01::OVERRIDE_001538E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mission_start_snd, AUDIO_ON_MISSION_START, ssx3_ee::s08::OVERRIDE_0029D6E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mission_abort_snd, AUDIO_ON_MISSION_ABORT, ssx3_ee::s08::OVERRIDE_0029DBB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_dead_ctor, DEAD_NODE_CTOR, ssx3_ee::s11::OVERRIDE_003506D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_process_ctor, PROCESS_CTOR, ssx3_ee::s10::OVERRIDE_00307598, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_load_playback, PLAYBACK_LOAD_PLAYBACK, ssx3_ee::s07::OVERRIDE_0026CAF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_queue_pop, EVENT_QUEUE_POP, ssx3_ee::s10::OVERRIDE_0030C820, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_queue_peek, EVENT_QUEUE_PEEK, ssx3_ee::s10::OVERRIDE_0030C870, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_call_process_func, MAN_CALL_PROCESS_FUNC, ssx3_ee::s10::OVERRIDE_0030AC98, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_call_task_func, MAN_CALL_TASK_FUNC, ssx3_ee::s10::OVERRIDE_0030ADA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_static_init, STATIC_INIT, ssx3_ee::s10::OVERRIDE_0030C8D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_table_clear, LUNO_TABLE_CLEAR, ssx3_ee::s05::OVERRIDE_00224F68, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_table_read, LUNO_TABLE_READ, ssx3_ee::s05::OVERRIDE_002259A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_load, COLLECT_SET_LOAD, ssx3_ee::s10::OVERRIDE_0030C700, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_load_list, LOAD_PROCESS_LIST, ssx3_ee::s10::OVERRIDE_0030BEE8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_process_dtor, PROCESS_DTOR, ssx3_ee::s10::OVERRIDE_00307738, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_process_start, PROCESS_START, ssx3_ee::s10::OVERRIDE_00307C40, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_lookup_func, MAN_LOOKUP_FUNC, ssx3_ee::s10::OVERRIDE_00309B70, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_is_process_active, MAN_IS_PROCESS_ACTIVE, ssx3_ee::s10::OVERRIDE_0030B898, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_run_setup, MAN_RUN_MISSION_SETUP, ssx3_ee::s10::OVERRIDE_00308DB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_deactivate_mission, MAN_DEACTIVATE_MISSION, ssx3_ee::s10::OVERRIDE_00309B00, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reset_metrix, RIDER_RESET_MISSION_METRIX, ssx3_ee::s00::OVERRIDE_0010F2B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mission_completed, RIDER_ON_MISSION_COMPLETED, ssx3_ee::s00::OVERRIDE_0010F2D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mission_complete_snd, AUDIO_ON_MISSION_COMPLETE, ssx3_ee::s08::OVERRIDE_0029D8E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_flag0, MC_SET_FLAG0, ssx3_ee::s01::OVERRIDE_00154010, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_flag1, MC_SET_FLAG1, ssx3_ee::s01::OVERRIDE_00154080, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_flag2, MC_SET_FLAG2, ssx3_ee::s01::OVERRIDE_001540F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_complete, MC_SET_COMPLETE, ssx3_ee::s01::OVERRIDE_00154160, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_flag4, MC_SET_FLAG4, ssx3_ee::s01::OVERRIDE_001541D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_get_field18, MC_GET_FIELD18, ssx3_ee::s01::OVERRIDE_00153FA0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reward_points, REWARD_GET_POINTS, ssx3_ee::s01::OVERRIDE_001511B0, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Every state: playing, recording, idle, and others on both sides of the compares.
    #[test]
    fn playback_man_stop_boundary() {
        run(a_playback_man_stop, 0x0026_cdf8, SEEDS, &|c, r, _| {
            put32(
                c,
                PM + PM_STATE,
                pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]),
            );
            args(c, &[PM]);
        });
    }

    /// With and without an owned object; the manager and the object are random pointers.
    #[test]
    fn wscript_process_terminate_boundary() {
        run(
            a_wscript_process_terminate,
            0x0030_7d78,
            SEEDS,
            &|c, r, _| {
                put32(c, PROC + WP_STATE, r.next_u32());
                let man = r.next_u32();
                put32(c, PROC + WP_MAN, man);
                put32(c, PROC + WP_OWNED, pick(r, &[0, 0x0090_0000, 0x0123_4560]));
                args(c, &[PROC]);
                maybe_stale::<WScriptProcess>(c, r, PROC);
            },
        );
    }

    /// Front and back lists (flag zero and non-zero); the allocation and constructor answers
    /// are random pointers.
    #[test]
    fn wscript_man_create_mission_boundary() {
        store_v0!(t, a_wscript_man_create_mission);
        run(t, 0x0030_9568, SEEDS, &|c, r, _| {
            let (mem, mission) = (r.next_u32(), r.next_u32());
            answers(c, &[sx(mem), sx(mission)]);
            let (p1, p2, p3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[MAN, p1, p2, p3, pick(r, &[0, 1, 1, 0x40])]);
        });
    }

    /// The vtable slot is `{delta; fn}` with a positive, zero and negative delta; the previous
    /// current process comes back.
    fn process_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, PROC + WP_VTABLE, VT);
        for slot in [WP_SLOT_START, WP_SLOT_STOP] {
            put32(c, VT + 8 * slot, pick(r, &[0, 0x10, 0xfff0, 0x7ffc]));
            put32(c, VT + 8 * slot + 4, MAN_HAS_OBJ_SCRIPT1);
        }
        put32(c, MAN + WM_CURRENT_PROCESS, r.next_u32());
        answers(c, &[r.next_u32() as u64]);
        args(c, &[MAN, PROC]);
        maybe_stale::<WScriptMan>(c, r, MAN);
    }

    #[test]
    fn wscript_man_start_process_boundary() {
        run(
            a_wscript_man_start_process,
            0x0030_9750,
            SEEDS,
            &|c, r, _| process_fixture(c, r),
        );
    }

    #[test]
    fn wscript_man_stop_process_boundary() {
        run(
            a_wscript_man_stop_process,
            0x0030_9798,
            SEEDS,
            &|c, r, _| process_fixture(c, r),
        );
    }

    /// Empty, partly filled and long queues.
    fn queue_fixture(c: &mut Cpu, r: &mut Rng) {
        zero_stack(c);
        put32(c, MAN + WM_QUEUE_COUNT, pick(r, &[0, 1, 2, 7, 40]));
    }

    #[test]
    fn wscript_man_post_trigger_event_boundary() {
        run(a_post_trigger_event, 0x0030_97e0, SEEDS, &|c, r, _| {
            queue_fixture(c, r);
            let v = r.next_u32();
            args(c, &[MAN, v]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    #[test]
    fn wscript_man_post_jump_event_boundary() {
        run(a_post_jump_event, 0x0030_9848, SEEDS, &|c, r, _| {
            queue_fixture(c, r);
            args(c, &[MAN]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The trick record at every alignment, random bytes.
    #[test]
    fn wscript_man_post_trick_event_boundary() {
        run(a_post_trick_event, 0x0030_9918, SEEDS, &|c, r, _| {
            queue_fixture(c, r);
            for i in 0..4 {
                let v = r.next_u32();
                put32(c, TRICK + 4 * i, v);
            }
            let trick = TRICK + pick(r, &[0, 0, 1, 2, 3]);
            args(c, &[MAN, trick]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    #[test]
    fn wscript_man_post_wipeout_event_boundary() {
        run(a_post_wipeout_event, 0x0030_9990, SEEDS, &|c, r, _| {
            queue_fixture(c, r);
            args(c, &[MAN]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    #[test]
    fn wscript_man_post_reset_event_boundary() {
        run(a_post_reset_event, 0x0030_99f8, SEEDS, &|c, r, _| {
            queue_fixture(c, r);
            args(c, &[MAN]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    #[test]
    fn wscript_man_activate_process_boundary() {
        run(
            a_wscript_man_activate_process,
            0x0030_9a60,
            SEEDS,
            &|c, _, _| {
                args(c, &[MAN, NODE]);
            },
        );
    }

    /// `Contains` answers zero (nothing moves), one, a value with only upper bits set and
    /// another non-zero value (the old body tests the whole register).
    fn contains_fixture(c: &mut Cpu, r: &mut Rng) {
        let a = pick(r, &[0, 1, 1, 0x80]) as u64;
        let a = if r.next_u32() % 5 == 0 { 1 << 32 } else { a };
        answers(c, &[a]);
        put32(c, MAN + WM_CURRENT_MISSION, r.next_u32());
        args(c, &[MAN, NODE]);
        maybe_stale::<WScriptMan>(c, r, MAN);
    }

    #[test]
    fn wscript_man_deactivate_process_boundary() {
        run(
            a_wscript_man_deactivate_process,
            0x0030_9aa0,
            SEEDS,
            &|c, r, _| contains_fixture(c, r),
        );
    }

    #[test]
    fn wscript_man_deactivate_mission_boundary() {
        run(
            a_wscript_man_deactivate_mission,
            0x0030_9b00,
            SEEDS,
            &|c, r, _| contains_fixture(c, r),
        );
    }

    /// No target (zero); no entry, an entry whose record word is zero and ones that point at
    /// the quadword (aligned and not); the answered height above, equal, below the base, zeros,
    /// negative zero and random bits; handles with several low bytes and record indices.
    #[test]
    fn wscript_man_get_hud_target_height_boundary() {
        store_f0!(t, a_wscript_man_get_hud_target_height);
        run(t, 0x0030_9ba8, 600, &|c, r, _| {
            put32(c, MAN + WM_HUD_TARGET, pick(r, &[0, 1, 0x1234, 1, 1]));
            put32(c, MAN + WM_CACHE, CACHE);
            let (low, rec) = (r.next_u32() % 3, r.next_u32() % 3);
            put32(c, MAN + WM_HUD_HANDLE, (rec << 8) | low);
            put32(c, MAN + WM_HUD_PLAYER, r.next_u32() % 3);
            put32(c, CACHE + CACHE_HANDLES, HANDLES);
            hold_live::<World>(c, CACHE);
            put32(c, HANDLES + HANDLES_BY_LOW, BY_LOW);
            for i in 0..3 {
                put32(c, BY_LOW + 4 * i, pick(r, &[0, ENTRY, ENTRY]));
                let s0 = POINTS + pick(r, &[0, 4, 8, 0xc]);
                let packed = (s0 >> 2) << 8;
                put32(c, ENTRY_TABLE + 4 * i, pick(r, &[0, packed, packed]));
            }
            put32(c, ENTRY + HANDLE_ENTRY_TABLE, ENTRY_TABLE);
            for i in 0..8 {
                let v = rf(r);
                put32(c, POINTS + 0x40 + 4 * i, v);
            }
            put32(c, SSX_APP, APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_PLAYERS, PLAYERS);
            for i in 0..3 {
                put32(c, PLAYERS + PLAYER_OBJECT + 4 * i, PLAYER_OBJ);
            }
            put32(c, PLAYER_OBJ + OBJECT_TARGET_SUB, PLAYER_VT);
            put32(c, PLAYER_VT + 8 * TARGET_SLOT, pick(r, &[0, 0x20, 0xffe0]));
            put32(c, PLAYER_VT + 8 * TARGET_SLOT + 4, PLAYBACK_STOP_RECORDING);
            let h = rf(r);
            put32(c, TARGET + 8, h);
            answers(c, &[TARGET as u64]);
            args(c, &[MAN]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The Luno table slot is empty or set; the entry's tag is a function (5) or something
    /// else; the name is random.
    #[test]
    fn wscript_man_table_has_function_boundary() {
        store_v0!(t, a_wscript_man_table_has_function);
        run(t, 0x0030_9dd0, SEEDS, &|c, r, _| {
            let table = r.next_u32() % 3;
            put32(
                c,
                MAN + WM_TABLES + 4 * table,
                pick(r, &[0, 0x0090_0100, 0x0090_0200]),
            );
            put32(
                c,
                LUNO_ENTRY + ENTRY_TAG,
                pick(r, &[5, 5, 0, 3, 4, 0xffff_ffff]),
            );
            answers(c, &[KEY_CELL as u64, LUNO_ENTRY as u64]);
            let name = r.next_u32();
            args(c, &[MAN, table, name]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The entry at every alignment (the argument doubleword is copied byte-wise), random
    /// table pointers and values.
    #[test]
    fn wscript_man_call_table_function_boundary() {
        run(
            a_wscript_man_call_table_function,
            0x0030_9e50,
            SEEDS,
            &|c, r, _| {
                let table = r.next_u32() % 3;
                put32(
                    c,
                    MAN + WM_TABLES + 4 * table,
                    pick(r, &[0, 0x0090_0100, 0x0090_0200]),
                );
                for i in 0..4 {
                    let v = r.next_u32();
                    put32(c, LUNO_ENTRY + 4 * i, v);
                }
                let entry = LUNO_ENTRY + pick(r, &[0, 0, 1, 2, 3]);
                answers(c, &[KEY_CELL as u64, entry as u64]);
                let value = r.next_u32();
                args(c, &[MAN, table, value]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// The lookup answers -1 (none, the whole register), other values, and -1 as an unsigned
    /// 32-bit value (the old body sees that as a script).
    fn lookup_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, MAN + WM_CACHE, pick(r, &[CACHE, 0x0090_0300]));
        let a = pick(r, &[0, 5, 0xffff_ffff, 0x1234_5678]) as u64;
        let a = if r.next_u32() % 3 == 0 { u64::MAX } else { a };
        answers(c, &[a, r.next_u32() as u64]);
        let key = r.next_u32();
        args(c, &[MAN, key]);
    }

    #[test]
    fn wscript_man_has_obj_script1_boundary() {
        store_v0!(t, a_wscript_man_has_obj_script1);
        run(t, 0x0030_a270, SEEDS, &|c, r, _| {
            lookup_fixture(c, r);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    #[test]
    fn wscript_man_has_kill_script_boundary() {
        store_v0!(t, a_wscript_man_has_kill_script);
        run(t, 0x0030_a598, SEEDS, &|c, r, _| {
            lookup_fixture(c, r);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The function cell the script call receives is a frame word holding the lookup's answer.
    #[test]
    fn wscript_man_run_obj_script0_boundary() {
        run(
            a_wscript_man_run_obj_script0,
            0x0030_a610,
            SEEDS,
            &|c, r, _| {
                put32(c, MAN + WM_RUNNING_ID, r.next_u32());
                lookup_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// With a virtual (true at once); without, the record of the object's script id of type 3 or
    /// another type (halfword, sign included); each of the two script lookups answering 0, 1 or
    /// a value with only upper bits set.
    #[test]
    fn wscript_man_is_scripted_instance_boundary() {
        store_v0!(t, a_wscript_man_is_scripted_instance);
        run(t, 0x0030_a310, 600, &|c, r, _| {
            put32(c, MAN + WM_CACHE, CACHE);
            put32(c, CACHE + CACHE_TABLE, SCRIPTS);
            hold_live::<World>(c, CACHE);
            put32(c, SCRIPTS + TABLE_RECORDS, RECORDS);
            put32(c, OBJ + OBJ_VIRTUAL, pick(r, &[0, 0, 0, 0x0090_0400]));
            let id = r.next_u32() % 3;
            c.bus.write8(OBJ + OBJ_SCRIPT_ID, id as u8);
            for i in 0..3 {
                let rec = pick(r, &[3, 3, 3, 1, 0x1_0003, 0xffff_fffd]);
                put32(c, RECORDS + RECORD_SIZE * i, rec);
            }
            let mut a = [0u64; 2];
            for v in &mut a {
                *v = pick(r, &[0, 1, 1, 7]) as u64;
                if r.next_u32() % 6 == 0 {
                    *v = 1 << 40;
                }
            }
            answers(c, &a);
            args(c, &[MAN, OBJ]);
            maybe_stale::<WScriptMan>(c, r, MAN);
            for i in 0..3 {
                maybe_stale::<WScriptCacheEntry>(c, r, RECORDS + RECORD_SIZE * i);
            }
        });
    }

    // --- List n6-wscript-wscriptman-2: process lists, task jumps, mission requests. -------------

    /// A pool of six list nodes, the head word of a free-standing list, and a source pair.
    const LIST_NODES: u32 = DATA + 0x2000;
    const LIST_HEAD: u32 = DATA + 0x2f00;
    const PAIR: u32 = DATA + 0x2c00;

    fn lnode(i: u32) -> u32 {
        LIST_NODES + 0x100 * i
    }

    /// A chain of `n` of the six nodes, in random order, hanging off the head word `head`;
    /// every node gets random ids, sections, a state and the process vtable. Returns the chain
    /// and a node that is not in it.
    fn build_chain(c: &mut Cpu, r: &mut Rng, head: u32, n: u32) -> (Vec<u32>, u32) {
        let mut pool: Vec<u32> = (0..6).map(lnode).collect();
        let mut chain = Vec::new();
        for _ in 0..n {
            let i = r.next_u32() as usize % pool.len();
            chain.push(pool.remove(i));
        }
        put32(c, head, chain.first().copied().unwrap_or(0));
        for (k, &nd) in chain.iter().enumerate() {
            put32(c, nd + LN_NEXT, chain.get(k + 1).copied().unwrap_or(0));
        }
        for i in 0..6 {
            let nd = lnode(i);
            put32(c, nd + LN_ID, pick(r, &[1, 2, 3, 0xffff_ffff]));
            put32(c, nd + LN_SECTION, pick(r, &[1, 1, 2, 3]));
            put32(c, nd + WP_VTABLE, VT);
            put32(c, nd + WP_STATE, r.next_u32());
        }
        (chain, pool.first().copied().unwrap_or(0))
    }

    /// The process vtable: slots 1 (delete) and 3 (mission test) with a positive, zero and
    /// negative delta, both pointing at a faked callee.
    fn vtable_fixture(c: &mut Cpu, r: &mut Rng) {
        for slot in [WP_SLOT_DELETE, WP_SLOT_IS_MISSION] {
            put32(c, VT + 8 * slot, pick(r, &[0, 0x10, 0xfff0, 0x7ffc]));
            put32(c, VT + 8 * slot + 4, LUNO_REGISTER_DTOR);
        }
    }

    /// A node of the chain, the outside node, or null.
    fn some_node(r: &mut Rng, chain: &[u32], outside: u32) -> u32 {
        let k = r.next_u32();
        match k % 4 {
            0 => 0,
            1 => outside,
            _ if chain.is_empty() => outside,
            _ => chain[(k >> 2) as usize % chain.len()],
        }
    }

    /// Adopt the list head and each of the six nodes, each half of the time (after the
    /// fixture's last raw write).
    fn stale_chain(c: &mut Cpu, r: &mut Rng) {
        maybe_stale::<ProcessList>(c, r, LIST_HEAD);
        for i in 0..6 {
            maybe_stale::<WScriptProcess>(c, r, lnode(i));
        }
    }

    /// With and without a current process; the task is random and handed on.
    #[test]
    fn wscript_man_jump_to_task_boundary() {
        run(
            a_wscript_man_jump_to_task,
            0x0030_a6d8,
            SEEDS,
            &|c, r, _| {
                put32(c, MAN + WM_CURRENT_PROCESS, pick(r, &[0, PROC, PROC]));
                let task = r.next_u32();
                args(c, &[MAN, task]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_man_goto_task_boundary() {
        run(a_wscript_man_goto_task, 0x0030_a700, SEEDS, &|c, r, _| {
            put32(c, MAN + WM_CURRENT_PROCESS, pick(r, &[0, PROC, PROC]));
            let task = r.next_u32();
            args(c, &[MAN, task]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// No process; a process whose slot 3 answers 0, 1 or a value with only upper bits set.
    #[test]
    fn wscript_man_get_current_mission_boundary() {
        store_v0!(t, a_wscript_man_get_current_mission);
        run(t, 0x0030_aeb8, SEEDS, &|c, r, _| {
            put32(c, MAN + WM_CURRENT_PROCESS, pick(r, &[0, PROC, PROC, PROC]));
            put32(c, PROC + WP_VTABLE, VT);
            vtable_fixture(c, r);
            answers(
                c,
                &[pick(r, &[0, 1, 5]) as u64 | ((r.next_u32() as u64 % 2) << 33)],
            );
            args(c, &[MAN]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The head word is overwritten with random bits.
    #[test]
    fn wscript_process_list_ctor_boundary() {
        store_v0!(t, a_wscript_process_list_ctor);
        run(t, 0x0030_b058, SEEDS, &|c, r, _| {
            let v = r.next_u32();
            put32(c, LIST_HEAD, v);
            args(c, &[LIST_HEAD]);
            maybe_stale::<ProcessList>(c, r, LIST_HEAD);
        });
    }

    /// Empty and longer lists, flags with and without bit 0 (and other bits); each node's
    /// destructor slot is a faked callee.
    #[test]
    fn w_script_process_list_dtor_boundary() {
        run(
            a_w_script_process_list_dtor,
            0x0030_b068,
            SEEDS,
            &|c, r, _| {
                let n = r.next_u32() % 5;
                build_chain(c, r, LIST_HEAD, n);
                vtable_fixture(c, r);
                let flags = pick(r, &[0, 1, 2, 3, 0x8000_0001]);
                args(c, &[LIST_HEAD, flags]);
                stale_chain(c, r);
            },
        );
    }

    /// Chains of 0 to 6 nodes with sections from {1, 2, 3}; the section asked for matches the
    /// head, a later node, none, or all (leading run, a run after a non-matching head, the stop
    /// at the first non-matching node). The nodes' destructors are faked and do not unlink.
    #[test]
    fn wscript_process_list_delete_by_section_boundary() {
        run(
            a_wscript_process_list_delete_by_section,
            0x0030_b0e8,
            600,
            &|c, r, _| {
                let n = r.next_u32() % 7;
                build_chain(c, r, LIST_HEAD, n);
                vtable_fixture(c, r);
                let section = pick(r, &[1, 1, 2, 3, 4]);
                args(c, &[LIST_HEAD, section]);
                stale_chain(c, r);
            },
        );
    }

    /// The pops answer nodes and then zero (script of 8 answers; the last is zero).
    #[test]
    fn wscript_process_list_delete_all_boundary() {
        run(
            a_wscript_process_list_delete_all,
            0x0030_b1b8,
            SEEDS,
            &|c, r, _| {
                build_chain(c, r, LIST_HEAD, 0);
                vtable_fixture(c, r);
                let mut a = [0u64; 8];
                let k = r.next_u32() % 6;
                for v in a.iter_mut().take(k as usize) {
                    *v = lnode(r.next_u32() % 6) as u64;
                }
                answers(c, &a);
                args(c, &[LIST_HEAD]);
                stale_chain(c, r);
            },
        );
    }

    /// Empty and non-empty lists.
    #[test]
    fn wscript_process_list_pop_front_boundary() {
        store_v0!(t, a_wscript_process_list_pop_front);
        run(t, 0x0030_b208, SEEDS, &|c, r, _| {
            let n = r.next_u32() % 5;
            build_chain(c, r, LIST_HEAD, n);
            args(c, &[LIST_HEAD]);
            stale_chain(c, r);
        });
    }

    #[test]
    fn wscript_process_list_push_front_boundary() {
        store_v0!(t, a_wscript_process_list_push_front);
        run(t, 0x0030_b260, SEEDS, &|c, r, _| {
            let n = r.next_u32() % 5;
            let (_, outside) = build_chain(c, r, LIST_HEAD, n);
            args(c, &[LIST_HEAD, outside]);
            stale_chain(c, r);
        });
    }

    #[test]
    fn wscript_process_list_push_front_2_boundary() {
        store_v0!(t, a_wscript_process_list_push_front_2);
        run(t, 0x0030_b2c0, SEEDS, &|c, r, _| {
            let n = r.next_u32() % 5;
            let (_, outside) = build_chain(c, r, LIST_HEAD, n);
            args(c, &[LIST_HEAD, outside]);
            stale_chain(c, r);
        });
    }

    /// Empty list, one node, several nodes.
    #[test]
    fn wscript_process_list_push_back_boundary() {
        run(
            a_wscript_process_list_push_back,
            0x0030_b270,
            SEEDS,
            &|c, r, _| {
                let n = r.next_u32() % 5;
                let (_, outside) = build_chain(c, r, LIST_HEAD, n);
                args(c, &[LIST_HEAD, outside]);
                stale_chain(c, r);
            },
        );
    }

    /// The node is the head, a later node, the last node, outside the list, or null; the list
    /// is empty now and then.
    #[test]
    fn wscript_process_list_remove_boundary() {
        store_v0!(t, a_wscript_process_list_remove);
        run(t, 0x0030_b2d0, 600, &|c, r, _| {
            let n = r.next_u32() % 5;
            let (chain, outside) = build_chain(c, r, LIST_HEAD, n);
            let node = some_node(r, &chain, outside);
            args(c, &[LIST_HEAD, node]);
            stale_chain(c, r);
        });
    }

    /// Ids from {1, 2, 3, -1} in a chain; the id asked for is one of those, 0 or absent.
    #[test]
    fn wscript_process_list_find_by_id_boundary() {
        store_v0!(t, a_wscript_process_list_find_by_id);
        run(t, 0x0030_b320, SEEDS, &|c, r, _| {
            let n = r.next_u32() % 6;
            build_chain(c, r, LIST_HEAD, n);
            let id = pick(r, &[1, 2, 3, 0xffff_ffff, 0, 9]);
            args(c, &[LIST_HEAD, id]);
            stale_chain(c, r);
        });
    }

    /// The id -1 (nothing); no node (the lookup answers 0); a node whose slot 3 answers 0, 1
    /// or a value with only upper bits set.
    #[test]
    fn wscript_process_list_find_mission_by_id_boundary() {
        store_v0!(t, a_wscript_process_list_find_mission_by_id);
        run(t, 0x0030_b388, SEEDS, &|c, r, _| {
            build_chain(c, r, LIST_HEAD, 2);
            vtable_fixture(c, r);
            let found = pick(r, &[0, lnode(0), lnode(1), lnode(5)]) as u64;
            let verdict = pick(r, &[0, 1, 5]) as u64 | ((r.next_u32() as u64 % 2) << 33);
            answers(c, &[found, verdict]);
            let id = pick(r, &[0xffff_ffff, 1, 2, 3]);
            args(c, &[LIST_HEAD, id]);
            stale_chain(c, r);
        });
    }

    #[test]
    fn wscript_process_list_contains_boundary() {
        store_v0!(t, a_wscript_process_list_contains);
        run(t, 0x0030_b428, 600, &|c, r, _| {
            let n = r.next_u32() % 5;
            let (chain, outside) = build_chain(c, r, LIST_HEAD, n);
            let node = some_node(r, &chain, outside);
            args(c, &[LIST_HEAD, node]);
            stale_chain(c, r);
        });
    }

    /// The source pair at every alignment, random bytes; the flag word starts random.
    #[test]
    fn wscript_man_set_pending_rider_config_boundary() {
        run(
            a_wscript_man_set_pending_rider_config,
            0x0030_b520,
            SEEDS,
            &|c, r, _| {
                for i in 0..4 {
                    let v = r.next_u32();
                    put32(c, PAIR + 4 * i, v);
                }
                let v = r.next_u32();
                put32(c, MAN + WM_PENDING_FLAG, v);
                let src = PAIR + pick(r, &[0, 0, 1, 2, 3, 4, 5, 7]);
                args(c, &[MAN, src]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// The `SSXApp` chain, the playback and replay objects, the riders' array and the manager's
    /// mission and rider words that the requests read.
    fn request_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        let (playback, replay) = (r.next_u32(), r.next_u32());
        put32(c, GAME + GAME_PLAYBACK, playback);
        put32(c, GAME + GAME_REPLAY, replay);
        put32(c, GAME + GAME_PLAYERS, PLAYERS);
        for i in 0..3 {
            let obj = r.next_u32();
            put32(c, PLAYERS + PLAYER_OBJECT + 4 * i, obj);
        }
        put32(c, MAN + WM_RIDER, pick(r, &[0, 1, 2]));
        put32(c, MAN + WM_CURRENT_MISSION, r.next_u32());
        put32(c, MAN + WM_REQUEST, r.next_u32());
        put32(c, MAN + WM_REQUEST_MISSION, r.next_u32());
        args(c, &[MAN]);
    }

    #[test]
    fn wscript_man_request_mission_start_boundary() {
        run(
            a_wscript_man_request_mission_start,
            0x0030_b540,
            SEEDS,
            &|c, r, _| {
                request_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_man_request_mission_cancel_boundary() {
        run(
            a_wscript_man_request_mission_cancel,
            0x0030_b658,
            SEEDS,
            &|c, r, _| {
                request_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn w_script_man_request_mission_restart_boundary() {
        run(
            a_w_script_man_request_mission_restart,
            0x0030_b6f8,
            SEEDS,
            &|c, r, _| {
                request_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// No current mission (-1) or one; the lookup answers 0 or a node; the pops answer nodes and
    /// then zero (the lists themselves are faked away); the old pending request is random.
    #[test]
    fn wscript_man_deactivate_all_boundary() {
        run(
            a_wscript_man_deactivate_all,
            0x0030_b7f8,
            SEEDS,
            &|c, r, _| {
                put32(c, MAN + WM_CURRENT_MISSION, pick(r, &[0xffff_ffff, 5, 7]));
                put32(c, MAN + WM_REQUEST, r.next_u32());
                put32(c, MAN + WM_REQUEST_MISSION, r.next_u32());
                let mut a = [0u64; 8];
                a[0] = pick(r, &[0, lnode(0), lnode(2)]) as u64;
                // The pops see answers at indices that depend on the path; a[6] and a[7] are
                // zero, so every path ends within a few rounds.
                for v in a.iter_mut().take(6).skip(1) {
                    let k = r.next_u32();
                    *v = if k % 4 == 0 {
                        0
                    } else {
                        lnode((k >> 2) % 6) as u64
                    };
                }
                answers(c, &a);
                args(c, &[MAN]);
                maybe_stale::<WScriptMan>(c, r, MAN);
                for i in 0..6 {
                    maybe_stale::<WScriptProcess>(c, r, lnode(i));
                }
            },
        );
    }

    // --- List n6-wscript-wscriptman-3: the collect set, the queues, constructors, triggers. ----

    /// Non-zero: the fake of `WORLD_GET_OBJECT_SCRIPT_FUNC` is a stream read, which stores the
    /// answer's low word at its second argument (the buffer).
    const STREAM_MODE: u32 = GATE + 8;
    /// 1: the fake of `EA_MEMSET` fills the bytes (the queue clears, whose records are typed).
    const MEMSET_MODE: u32 = GATE + 0xc;
    const SET: u32 = MAN + WM_COLLECT_SET;
    const QUEUE: u32 = MAN + 0x100;
    const STREAM: u32 = DATA + 0x3000;
    const STREAM_VT: u32 = DATA + 0x3100;
    const LIST: u32 = DATA + 0x3200;
    const HANDLE: u32 = DATA + 0x3300;
    const VOLUME: u32 = DATA + 0x3600;
    const TRIGGER: u32 = DATA + 0x3700;
    const EFFECT: u32 = DATA + 0x3800;
    const EFFECT_VT: u32 = DATA + 0x3900;
    const MISSION: u32 = DATA + 0x3a00;
    const PROC2: u32 = DATA + 0x3b00;
    const TABLE_A: u32 = DATA + 0x3c00;
    const TRIG_OBJ: u32 = DATA + 0x4000;
    const TRIG_OBJ_VT: u32 = DATA + 0x4100;
    const FOCUS_OBJ: u32 = DATA + 0x4200;
    const CONTROLLER: u32 = DATA + 0x4300;
    const CONTROLLER_VT: u32 = DATA + 0x4400;
    const GAME2: u32 = DATA + 0x8c00;
    const RIDER_MODEL: u32 = DATA + 0x8000;
    const RIDER_MODEL2: u32 = DATA + 0x8400;
    const DEAD_NODE: u32 = DATA + 0x8800;
    const DEAD_INNER: u32 = DATA + 0x8900;
    const SUB_OBJ: u32 = DATA + 0x8a00;

    /// A 64-bit answer that is zero, one, random, or non-zero only in its upper word.
    fn flag64(r: &mut Rng) -> u64 {
        match r.next_u32() % 4 {
            0 => 0,
            1 => 1,
            2 => r.next_u32() as u64 | 1,
            _ => 1 << 33,
        }
    }

    /// Eight random 64-bit answers.
    fn random_answers(c: &mut Cpu, r: &mut Rng) {
        let a: Vec<u64> = (0..8)
            .map(|_| (r.next_u32() as u64) | ((r.next_u32() as u64) << 32))
            .collect();
        answers(c, &a);
    }

    /// [`random_answers`] of callees that return a pointer or an `int`.
    fn random_words(c: &mut Cpu, r: &mut Rng) {
        let a: Vec<u64> = (0..8).map(|_| sx(r.next_u32())).collect();
        answers(c, &a);
    }

    /// Fill `n` words from `at` with random words.
    fn fill_random(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for i in 0..n {
            let v = r.next_u32();
            put32(c, at + 4 * i, v);
        }
    }

    /// The collect set holds the id, is free (-1), or holds another id (and sometimes `id` is -1
    /// itself, which matches first).
    fn collect_fixture(c: &mut Cpu, r: &mut Rng) -> u32 {
        let id = pick(r, &[1, 7, 0xffff_ffff, 0x8000_0000]);
        let slot = pick(r, &[id, id, CS_FREE, 3, 0]);
        put32(c, SET + CS_ID, slot);
        id
    }

    /// The slot has the id (nothing happens), is free (reset, argument, id), or is another id
    /// (left alone). The fake reset leaves the words alone.
    #[test]
    fn wscript_man_define_collect_set_boundary() {
        run(
            a_wscript_man_define_collect_set,
            0x0030_b928,
            SEEDS,
            &|c, r, _| {
                let id = collect_fixture(c, r);
                fill_random(c, r, SET + 4, 3);
                let arg = r.next_u32();
                random_answers(c, r);
                args(c, &[MAN, id, arg]);
                maybe_stale::<CollectPool>(c, r, SET);
            },
        );
    }

    /// The set has the id or not; the players are 0, 1 and 2 with random rider pointers; every
    /// callee answers random 64-bit values.
    #[test]
    fn w_script_man_collect_item_boundary() {
        run(
            a_w_script_man_collect_item,
            0x0030_b9a0,
            SEEDS,
            &|c, r, _| {
                let id = collect_fixture(c, r);
                put32(c, SSX_APP, APP);
                put32(c, APP + APP_GAME, GAME);
                put32(c, GAME + GAME_PLAYERS, PLAYERS);
                for i in 0..3 {
                    let v = r.next_u32();
                    put32(c, PLAYERS + PLAYER_OBJECT + 4 * i, v);
                }
                random_answers(c, r);
                let (player, item) = (r.next_u32() % 3, r.next_u32());
                args(c, &[MAN, player, id, item]);
                maybe_stale::<CollectPool>(c, r, SET);
            },
        );
    }

    /// The set has the id (the callee's answer is returned) or not (0).
    #[test]
    fn wscript_man_get_collected_count_boundary() {
        store_v0!(t, a_wscript_man_get_collected_count);
        run(t, 0x0030_ba80, SEEDS, &|c, r, _| {
            let id = collect_fixture(c, r);
            random_words(c, r);
            args(c, &[MAN, id]);
            maybe_stale::<CollectPool>(c, r, SET);
        });
    }

    /// The set has the id (the callee gets both items and the second one again) or not.
    #[test]
    fn wscript_man_add_collect_items_boundary() {
        run(
            a_wscript_man_add_collect_items,
            0x0030_bac8,
            SEEDS,
            &|c, r, _| {
                let id = collect_fixture(c, r);
                random_answers(c, r);
                let (a, b) = (r.next_u32(), r.next_u32());
                args(c, &[MAN, id, a, b]);
                maybe_stale::<CollectPool>(c, r, SET);
            },
        );
    }

    /// The stream vtable's slot 2 `{delta; fn}` is the (faked) read; every read stores its scripted
    /// answer. Counts 0, 1, 2, 3, -1 and the smallest negative; ids, nodes and the callees'
    /// answers random.
    fn stream_fixture(c: &mut Cpu, r: &mut Rng, target: u32, mode: u32) {
        put32(c, STREAM, STREAM_VT);
        put32(
            c,
            STREAM_VT + 8 * STREAM_SLOT_READ,
            pick(r, &[0, 0x10, 0xfff0, 0x7ffc]),
        );
        put32(c, STREAM_VT + 8 * STREAM_SLOT_READ + 4, target);
        put32(c, STREAM_MODE, mode);
    }

    #[test]
    fn wscriptman_load_process_list_boundary() {
        run(
            a_wscriptman_load_process_list,
            0x0030_bee8,
            SEEDS,
            &|c, r, _| {
                stream_fixture(c, r, WORLD_GET_OBJECT_SCRIPT_FUNC, 1);
                let count = pick(r, &[0, 1, 2, 3, 3, 0xffff_ffff, 0x8000_0000]) as u64;
                let mut a: Vec<u64> = (0..8).map(|_| r.next_u32() as u64).collect();
                a[0] = count;
                answers(c, &a);
                args(c, &[MAN, LIST, STREAM]);
            },
        );
    }

    /// The whole set (and the bytes around it) is random; every word comes back -1 or zero.
    #[test]
    fn wscript_man_reset_collect_set_boundary() {
        run(
            a_wscript_man_reset_collect_set,
            0x0030_c390,
            SEEDS,
            &|c, r, _| {
                fill_random(c, r, SET - 0x10, 0x10c / 4 + 8);
                args(c, &[SET]);
                maybe_stale::<CollectPool>(c, r, SET);
            },
        );
    }

    /// Counts <= 0 (nothing), 1..5; the items come from a small set so the item is found at any
    /// index or not at all; the id is random.
    #[test]
    fn wscript_man_collect_set_mark_item_boundary() {
        run(
            a_wscript_man_collect_set_mark_item,
            0x0030_c3e0,
            SEEDS,
            &|c, r, _| {
                put32(c, SET + CS_COUNT, pick(r, &[0, 0xffff_ffff, 1, 2, 3, 5, 5]));
                for i in 0..8 {
                    let v = 1 + r.next_u32() % 4;
                    put32(c, SET + CS_ITEMS + 4 * i, v);
                }
                let id = r.next_u32();
                put32(c, SET + CS_ID, id);
                random_answers(c, r);
                let item = pick(r, &[1, 2, 3, 4, 9, 0xffff_ffff]);
                args(c, &[SET, item]);
                maybe_stale::<CollectPool>(c, r, SET);
            },
        );
    }

    #[test]
    fn wscript_man_collect_set_get_count_boundary() {
        store_v0!(t, a_wscript_man_collect_set_get_count);
        run(t, 0x0030_c468, SEEDS, &|c, r, _| {
            let id = r.next_u32();
            put32(c, SET + CS_ID, id);
            random_words(c, r);
            args(c, &[SET]);
            maybe_stale::<CollectPool>(c, r, SET);
        });
    }

    /// The stream read (slot 2) with a positive, zero and negative delta; the fake stores its
    /// answer's low word at the buffer (the pool's id).
    #[test]
    fn wscript_man_collect_set_load_boundary() {
        run(
            a_wscript_man_collect_set_load,
            0x0030_c700,
            SEEDS,
            &|c, r, _| {
                stream_fixture(c, r, WORLD_GET_OBJECT_SCRIPT_FUNC, 1);
                random_answers(c, r);
                args(c, &[SET, STREAM]);
                maybe_stale::<CollectPool>(c, r, SET);
            },
        );
    }

    /// Returns `this`; the reset (faked) is handed `this`.
    #[test]
    fn wscript_man_cmd_queue_ctor_boundary() {
        store_v0!(t, a_wscript_man_cmd_queue_ctor);
        run(t, 0x0030_c738, SEEDS, &|c, r, _| {
            random_answers(c, r);
            args(c, &[QUEUE]);
        });
    }

    /// The queue words are random; both indices are zeroed and the faked `EA_MemSet` is handed
    /// the records and the 0xc0 bytes, and clears them.
    fn queue_reset_fixture(c: &mut Cpu, r: &mut Rng) {
        fill_random(c, r, QUEUE - 0x10, 0x30);
        random_answers(c, r);
        put32(c, MEMSET_MODE, 1);
        args(c, &[QUEUE]);
        maybe_stale::<MissionMenuQueue>(c, r, QUEUE);
    }

    #[test]
    fn wscript_man_reset_command_queue_boundary() {
        run(
            a_wscript_man_reset_command_queue,
            0x0030_c760,
            SEEDS,
            &|c, r, _| queue_reset_fixture(c, r),
        );
    }

    #[test]
    fn wscript_man_event_queue_reset_boundary() {
        run(
            a_wscript_man_event_queue_reset,
            0x0030_c790,
            SEEDS,
            &|c, r, _| queue_reset_fixture(c, r),
        );
    }

    /// Write indices below and above the page (16), at its edges and negative (the signed
    /// remainder branch), with random words.
    #[test]
    fn wscript_man_event_queue_push_boundary() {
        run(
            a_wscript_man_event_queue_push,
            0x0030_c7c0,
            600,
            &|c, r, _| {
                let index = pick(
                    r,
                    &[
                        0,
                        1,
                        5,
                        14,
                        15,
                        16,
                        17,
                        31,
                        40,
                        0xffff_ffff,
                        0xffff_fffe,
                        0xffff_fff0,
                        0xffff_ffec,
                        0xffff_ffe0,
                    ],
                );
                put32(c, QUEUE + EQ_INDEX, index);
                let (a, b, d) = (r.next_u32(), r.next_u32(), r.next_u32());
                args(c, &[QUEUE, a, b, d]);
                maybe_stale::<MissionMenuQueue>(c, r, QUEUE);
            },
        );
    }

    /// Flags with and without bit 0; the vtable word is random before; the delete is faked.
    #[test]
    fn wscript_man_sub_obj_dtor_d420_boundary() {
        run(
            a_wscript_man_sub_obj_dtor_d420,
            0x0030_d420,
            SEEDS,
            &|c, r, _| {
                fill_random(c, r, SUB_OBJ, 0x20);
                random_answers(c, r);
                let flags = pick(r, &[0, 1, 2, 3, 0x8000_0000, 0xffff_ffff]);
                args(c, &[SUB_OBJ, flags]);
            },
        );
    }

    /// The object is random before (the stores must clear it); the model is 16-byte aligned
    /// (the typed scale sits at `+0x140`, the old quadword store ignored the low four bits).
    #[test]
    fn rider_model_ctor_boundary() {
        store_v0!(t, a_rider_model_ctor);
        run(t, 0x0030_d4b8, SEEDS, &|c, r, _| {
            fill_random(c, r, RIDER_MODEL - 0x10, 0x90);
            args(c, &[RIDER_MODEL]);
        });
    }

    /// Counts 0, small, huge and negative (the size wraps); the allocation answers a random
    /// 64-bit value (the block pointer is stored as its low word).
    #[test]
    fn rider_model_alloc_model_refs_boundary() {
        run(
            a_rider_model_alloc_model_refs,
            0x0030_d840,
            SEEDS,
            &|c, r, _| {
                fill_random(c, r, RIDER_MODEL2, 0x20);
                random_answers(c, r);
                let count = pick(r, &[0, 1, 7, 0x1234, 0x8000_0000, 0xffff_ffff]);
                let a = r.next_u32();
                args(c, &[RIDER_MODEL2, count, a]);
            },
        );
    }

    /// The inner object's flag word is random; the constructor is faked.
    #[test]
    fn dead_node_ctor_boundary() {
        store_v0!(t, a_dead_node_ctor);
        run(t, 0x0035_06d8, SEEDS, &|c, r, _| {
            fill_random(c, r, DEAD_NODE, 0x20);
            fill_random(c, r, DEAD_INNER, 0x10);
            put32(c, DEAD_NODE + 0x18, DEAD_INNER);
            random_answers(c, r);
            let a = r.next_u32();
            args(c, &[DEAD_NODE, a]);
        });
    }

    /// Every section byte (0..3, and one with the high bit set and a table slot that is empty);
    /// all callees answer random values.
    #[test]
    fn wscript_man_call_func_boundary() {
        run(a_wscript_man_call_func, 0x0030_9c88, SEEDS, &|c, r, _| {
            put32(c, MAN + WM_CACHE, CACHE);
            for i in 0..4 {
                let v = pick(r, &[0, 0x0090_0100, 0x0090_0200, 0x0090_0300]);
                put32(c, MAN + WM_TABLES + 4 * i, v);
            }
            let section = r.next_u32() % 4;
            put32(c, HANDLE, section | (r.next_u32() << 8));
            random_answers(c, r);
            args(c, &[MAN, HANDLE]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// Object, trigger, effect and controller-style fixtures for the handlers: vtable slots
    /// `{delta; fn}` with a positive, zero and negative delta pointing at faked callees.
    fn slot(c: &mut Cpu, r: &mut Rng, vt: u32, index: u32, target: u32) {
        put32(c, vt + 8 * index, pick(r, &[0, 0x10, 0xfff0, 0x7ffc]));
        put32(c, vt + 8 * index + 4, target);
    }

    /// Every branch: the object posts (slot 8 answers zero, one, random, or non-zero only in its
    /// upper word) or not; the event mode is 4 or not and the rider has finished or not; the
    /// trigger's function is none (-1) or some; no process and no mission owner (`CallFunc`), a
    /// process, a mission owner; the owner's table set or empty (a table is made, called and
    /// deleted, or it fails to be made); the trigger has an effect or not.
    #[test]
    fn wscript_man_on_object_trigger_boundary() {
        run(
            a_wscript_man_on_object_trigger,
            0x0030_a060,
            800,
            &|c, r, _| {
                zero_stack(c);
                let prev = r.next_u32();
                put32(c, MAN + WM_CURRENT_ID, prev);
                put32(c, MAN + WM_CACHE, CACHE);
                put32(c, MAN + WM_CURRENT_PROCESS, pick(r, &[0, PROC, PROC]));
                put32(c, MAN + WM_OWNER_MISSION, pick(r, &[0, 0, MISSION]));
                put32(
                    c,
                    MISSION + MISSION_PROCESS,
                    pick(r, &[PROC2, PROC, 0x0090_0400]),
                );
                put32(c, PROC + WP_OWNED, pick(r, &[0, TABLE_A]));
                put32(c, PROC2 + WP_OWNED, pick(r, &[0, TABLE_A]));
                put32(c, 0x0090_0400 + WP_OWNED, pick(r, &[0, TABLE_A]));
                // The object, its vtable (slots 7 and 8) and the rider's finished word.
                put32(c, TRIG_OBJ, TRIG_OBJ_VT);
                slot(c, r, TRIG_OBJ_VT, OBJ_SLOT_ID, EA_MEM_ALLOC_NAMED);
                slot(
                    c,
                    r,
                    TRIG_OBJ_VT,
                    OBJ_SLOT_POSTS_EVENT,
                    PLAYBACK_STOP_PLAYBACK,
                );
                put32(
                    c,
                    TRIG_OBJ - OBJ_RIDER_DELTA + RIDER_FINISHED_ADDR,
                    pick(r, &[0, 1, 0x8000_0000]),
                );
                // The volume, its trigger and the trigger's effect.
                put32(c, VOLUME + VOLUME_TRIGGER, TRIGGER);
                let id = r.next_u32();
                put32(c, TRIGGER + TRIGGER_ID, id);
                put32(c, TRIGGER + TRIGGER_EFFECT, pick(r, &[0, EFFECT, EFFECT]));
                put32(c, EFFECT + EFFECT_VTABLE, EFFECT_VT);
                slot(c, r, EFFECT_VT, EFFECT_SLOT_PLAY, LUNO_TABLE_DTOR);
                // The game's event mode.
                put32(c, SSX_APP, APP);
                put32(c, APP + APP_GAME, GAME2);
                put32(c, GAME2 + GAME_EVENT_MODE, pick(r, &[4, 4, 0, 2]));
                // The answers: the id, the post flag, then the script function lookup (at call 2
                // or 3, depending on the post) is -1 or some value.
                let func = pick(r, &[0, 5, 0xffff_ffff, 0x1234_5678]) as u64;
                let func = if r.next_u32() % 3 == 0 {
                    u64::MAX
                } else {
                    func
                };
                let mut a: Vec<u64> = (0..8)
                    .map(|_| (r.next_u32() as u64) | ((r.next_u32() as u64) << 32))
                    .collect();
                a[0] = pick(r, &[0, 0x77]) as u64;
                a[1] = flag64(r);
                a[2] = func;
                a[3] = func;
                answers(c, &a);
                let source = r.next_u32();
                args(c, &[MAN, source, VOLUME, TRIG_OBJ]);
                maybe_stale::<WScriptMan>(c, r, MAN);
                maybe_stale::<WScriptTask>(c, r, MISSION);
                for p in [PROC, PROC2, 0x0090_0400] {
                    maybe_stale::<WScriptProcess>(c, r, p);
                }
            },
        );
    }

    // --- List n6-wscript-wscriptman-4: saving, shutdown, commands, mission commands. ------------

    /// Fixture area of this list.
    const W: u32 = DATA + 0x10000;

    /// A stream whose write slot (1) is a faked three-argument callee.
    fn write_stream(c: &mut Cpu, r: &mut Rng) {
        put32(c, STREAM, STREAM_VT);
        put32(
            c,
            STREAM_VT + 8 * STREAM_SLOT_WRITE,
            pick(r, &[0, 0x10, 0xfff0, 0x7ffc]),
        );
        put32(
            c,
            STREAM_VT + 8 * STREAM_SLOT_WRITE + 4,
            LUNO_REGISTER_SET_RAW,
        );
    }

    /// Adopt the manager and the three script records, each half of the time (after the
    /// fixture's last raw write).
    fn stale_records(c: &mut Cpu, r: &mut Rng) {
        maybe_stale::<WScriptMan>(c, r, MAN);
        for i in 0..3 {
            maybe_stale::<WScriptCacheEntry>(c, r, RECORDS + RECORD_SIZE * i);
        }
    }

    fn lookup_tables(c: &mut Cpu, r: &mut Rng) {
        put32(c, MAN + WM_CACHE, CACHE);
        put32(c, CACHE + CACHE_TABLE, SCRIPTS);
        hold_live::<World>(c, CACHE);
        put32(c, SCRIPTS + TABLE_RECORDS, RECORDS);
        for i in 0..3 {
            let rec = pick(r, &[3, 3, 1, 0x1_0003]);
            put32(c, RECORDS + RECORD_SIZE * i, rec);
        }
    }

    /// No controller (scripted type or not, script 1 or not); a controller that handles focus
    /// (slot 21 gets the object) or not.
    #[test]
    fn wscript_man_focus_enter_boundary() {
        run(a_wscript_man_focus_enter, 0x0030_a3a0, SEEDS, &|c, r, _| {
            lookup_tables(c, r);
            c.bus
                .write8(FOCUS_OBJ + OBJ_SCRIPT_ID, (r.next_u32() % 3) as u8);
            put32(
                c,
                FOCUS_OBJ + OBJ_CONTROLLER,
                pick(r, &[0, CONTROLLER, CONTROLLER]),
            );
            put32(c, CONTROLLER + CTL_VTABLE, CONTROLLER_VT);
            slot(c, r, CONTROLLER_VT, CTL_SLOT_HANDLES_FOCUS, LUNO_TABLE_DTOR);
            slot(
                c,
                r,
                CONTROLLER_VT,
                CTL_SLOT_FOCUS_ENTER,
                LUNO_REGISTER_DTOR,
            );
            let a: Vec<u64> = (0..8).map(|_| flag64(r)).collect();
            answers(c, &a);
            args(c, &[MAN, FOCUS_OBJ]);
            stale_records(c, r);
        });
    }

    /// Dead and live tables (none, few, all fifty); the count, the data and the writes are faked.
    #[test]
    fn wscript_man_save_state_boundary() {
        run(a_wscript_man_save_state, 0x0030_bb10, SEEDS, &|c, r, _| {
            zero_stack(c);
            write_stream(c, r);
            put32(c, MAN + WM_CACHE, CACHE);
            let v = r.next_u32();
            put32(c, CACHE + WORLD_CACHE, v);
            hold_live::<World>(c, CACHE);
            let live = pick(r, &[0, 1, 5, 50]);
            for i in 0..50 {
                let t = if r.next_u32() % 50 < live { TABLE_A } else { 0 };
                put32(c, MAN + WM_TABLES + 4 * i, t);
            }
            random_answers(c, r);
            args(c, &[MAN, STREAM]);
            maybe_stale::<WScriptMan>(c, r, MAN);
            maybe_stale::<MissionMenuQueue>(c, r, MAN + WScriptMan::MENU_QUEUE);
        });
    }

    /// Empty and longer lists.
    #[test]
    fn wscript_man_save_process_list_boundary() {
        run(
            a_wscript_man_save_process_list,
            0x0030_bc80,
            SEEDS,
            &|c, r, _| {
                zero_stack(c);
                write_stream(c, r);
                let n = r.next_u32() % 6;
                build_chain(c, r, LIST_HEAD, n);
                random_answers(c, r);
                args(c, &[MAN, LIST_HEAD, STREAM]);
                stale_chain(c, r);
            },
        );
    }

    #[test]
    fn wscript_man_run_obj_script1_boundary() {
        run(
            a_wscript_man_run_obj_script1,
            0x0030_a298,
            SEEDS,
            &|c, r, _| {
                put32(c, MAN + WM_RUNNING_ID, r.next_u32());
                lookup_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_man_run_kill_script_boundary() {
        run(
            a_wscript_man_run_kill_script,
            0x0030_a5c0,
            SEEDS,
            &|c, r, _| {
                put32(c, MAN + WM_RUNNING_ID, r.next_u32());
                lookup_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_man_has_obj_script5_boundary() {
        store_v0!(t, a_wscript_man_has_obj_script5);
        run(t, 0x0030_a660, SEEDS, &|c, r, _| {
            lookup_fixture(c, r);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// Empty, partly filled and long queues.
    #[test]
    fn wscript_man_post_air_event_boundary() {
        run(
            a_wscript_man_post_air_event,
            0x0030_98b0,
            SEEDS,
            &|c, r, _| {
                queue_fixture(c, r);
                args(c, &[MAN]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_process_list_count_boundary() {
        store_v0!(t, a_wscript_process_list_count);
        run(t, 0x0030_b228, SEEDS, &|c, r, _| {
            let n = r.next_u32() % 7;
            build_chain(c, r, LIST_HEAD, n);
            args(c, &[LIST_HEAD]);
            stale_chain(c, r);
        });
    }

    /// The object's write slot with a positive, zero and negative delta; the answer comes back.
    #[test]
    fn wscript_man_collect_set_save_boundary() {
        store_v0!(t, a_wscript_man_collect_set_save);
        run(t, 0x0030_c6c8, SEEDS, &|c, r, _| {
            write_stream(c, r);
            random_answers(c, r);
            let stream = r.next_u32();
            args(c, &[stream, STREAM]);
        });
    }

    #[test]
    fn wscript_process_list_find_by_name_boundary() {
        store_v0!(t, a_wscript_process_list_find_by_name);
        run(t, 0x0030_b350, SEEDS, &|c, r, _| {
            random_answers(c, r);
            let name = r.next_u32();
            args(c, &[LIST_HEAD, name]);
        });
    }

    /// Found in the first, the second, the third list or in none.
    #[test]
    fn wscript_man_unlink_process_boundary() {
        run(
            a_wscript_man_unlink_process,
            0x0030_96f0,
            SEEDS,
            &|c, r, _| {
                let a: Vec<u64> = (0..8).map(|_| flag64(r)).collect();
                answers(c, &a);
                let node = r.next_u32();
                args(c, &[MAN, node]);
            },
        );
    }

    #[test]
    fn wscript_man_call_func_on_instance_2_boundary() {
        run(
            a_wscript_man_call_func_on_instance_2,
            0x0030_9d20,
            SEEDS,
            &|c, r, _| {
                put32(c, MAN + WM_CACHE, CACHE);
                put32(c, MAN + WM_RUNNING_ID, r.next_u32());
                for i in 0..4 {
                    let v = pick(r, &[0, 0x0090_0100, 0x0090_0200, 0x0090_0300]);
                    put32(c, MAN + WM_TABLES + 4 * i, v);
                }
                c.bus.write8(HANDLE, (r.next_u32() % 4) as u8);
                random_answers(c, r);
                let value = r.next_u32();
                args(c, &[MAN, HANDLE, value]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// Zero to three sections of which each is of the shutdown type or not; the section count,
    /// the function lists (none or some) and their counts (none, one to three, negative) are
    /// small scripted answers.
    #[test]
    fn wscript_man_shutdown_boundary() {
        run(a_wscript_man_shutdown, 0x0030_9f18, SEEDS, &|c, r, _| {
            lookup_tables(c, r);
            put32(c, MAN, r.next_u32());
            let info = r.next_u32();
            store32(c, CACHE, info);
            for off in SHUTDOWN_CLEARED {
                put32(c, MAN + off, r.next_u32());
            }
            let a: Vec<u64> = (0..8)
                .map(|_| pick(r, &[0, 1, 2, 3, 3, 0xffff_ffff]) as u64)
                .collect();
            let a: Vec<u64> = a
                .into_iter()
                .map(|v| if v == 0xffff_ffff { u64::MAX } else { v })
                .collect();
            answers(c, &a);
            args(c, &[MAN]);
            stale_records(c, r);
        });
    }

    /// Every kind (start, stop, next task, terminate, others, negative), the id -1 or an id; the
    /// lookup answers a node or none.
    #[test]
    fn wscript_man_process_command_boundary() {
        run(
            a_wscript_man_process_command,
            0x0030_a728,
            SEEDS,
            &|c, r, _| {
                put32(
                    c,
                    MAN + WM_CURRENT_PROCESS,
                    pick(r, &[0, PROC, 0x0090_0500]),
                );
                let a: Vec<u64> = (0..4)
                    .map(|_| pick(r, &[0, lnode(1), 0x0123_4560]) as u64)
                    .collect();
                answers(c, &a);
                let id = pick(r, &[0xffff_ffff, 1, 7]);
                let kind = pick(r, &[0, 1, 2, 0x12, 3, 0xffff_ffff, 0x13, 5, 0x8000_0000]);
                args(c, &[MAN, id, kind]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// The owner's table is none (a table is made, called and deleted, or fails to be made) or
    /// set; `task` goes through the task's process.
    fn run_script_fixture(c: &mut Cpu, r: &mut Rng, obj: u32) {
        put32(c, MAN + WM_RUNNING_ID, r.next_u32());
        put32(c, MAN + WM_CURRENT_PROCESS, r.next_u32());
        put32(c, MAN + WM_OWNER_MISSION, r.next_u32());
        put32(c, PROC + WP_OWNED, pick(r, &[0, TABLE_A]));
        put32(c, MISSION + MISSION_PROCESS, PROC2);
        put32(c, PROC2 + WP_OWNED, pick(r, &[0, TABLE_A]));
        let mut a: Vec<u64> = (0..8).map(|_| r.next_u32() as u64).collect();
        a[3] = pick(r, &[0, 0x0090_0700]) as u64 | ((r.next_u32() as u64 % 2) << 33);
        answers(c, &a);
        let data = r.next_u32();
        args(c, &[MAN, obj, data]);
        maybe_stale::<WScriptMan>(c, r, MAN);
        maybe_stale::<WScriptTask>(c, r, MISSION);
        maybe_stale::<WScriptProcess>(c, r, PROC);
        maybe_stale::<WScriptProcess>(c, r, PROC2);
    }

    #[test]
    fn wscript_man_call_process_func_boundary() {
        run(
            a_wscript_man_call_process_func,
            0x0030_ac98,
            SEEDS,
            &|c, r, _| run_script_fixture(c, r, PROC),
        );
    }

    #[test]
    fn wscript_man_call_task_func_boundary() {
        run(
            a_wscript_man_call_task_func,
            0x0030_ada8,
            SEEDS,
            &|c, r, _| run_script_fixture(c, r, MISSION),
        );
    }

    /// The jump table of the old body, from the image.
    fn put_words(c: &mut Cpu, at: u32, w: &[u32]) {
        for (i, v) in w.iter().enumerate() {
            put32(c, at + 4 * i as u32, *v);
        }
    }

    /// Every index (also 16 and above, the unused 12 and the odd-sized fields), a trick record
    /// with random bytes or none; the high bits of the index are junk-free as sign-extended.
    #[test]
    fn wscript_man_get_event_arg_boundary() {
        store_v0!(t, a_wscript_man_get_event_arg);
        run(t, 0x0030_af08, 600, &|c, r, _| {
            put_words(
                c,
                0x0048_99d0,
                &[
                    0x30af38, 0x30af48, 0x30af5c, 0x30af70, 0x30af84, 0x30af98, 0x30afa8, 0x30afbc,
                    0x30afd0, 0x30afe0, 0x30aff0, 0x30b004, 0x30b050, 0x30b018, 0x30b02c, 0x30b03c,
                ],
            );
            put32(c, MAN + WM_TRICK, pick(r, &[W, W, W, 0]));
            fill_random(c, r, W, 4);
            let junk = r.next_u32();
            let which = pick(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    13,
                    14,
                    15,
                    15,
                    16,
                    17,
                    0xffff_ffff,
                    0x8000_0000,
                ],
            );
            args(c, &[MAN, junk, which]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The pool, its ids (valid and -1, of two sections and four slots, objects with and
    /// without an active node), on a game path or not, the collected query answering yes or no.
    #[test]
    fn wscript_man_collect_set_add_items_boundary() {
        const SECTIONS: u32 = W + 0x500;
        const SECT_A: u32 = W + 0x600;
        const SECT_B: u32 = W + 0x700;
        const REFS_A: u32 = W + 0x800;
        const REFS_B: u32 = W + 0x900;
        const OBJ0: u32 = W + 0xa00;
        const OBJ1: u32 = W + 0xb00;
        const NODE_X: u32 = W + 0xc00;
        const NODE_VT: u32 = W + 0xd00;
        const WORLD_X: u32 = W + 0xe00;
        const WCACHE: u32 = W + 0xe80;
        const IDS: u32 = W + 0x1000;
        run(
            a_wscript_man_collect_set_add_items,
            0x0030_c4a8,
            600,
            &|c, r, _| {
                put32(c, WORLD_PTR, WORLD_X);
                put32(c, WORLD_X, WCACHE);
                hold_live::<World>(c, WORLD_X);
                put32(c, WCACHE + HANDLES_BY_LOW, SECTIONS);
                put32(c, SECTIONS, pick(r, &[SECT_A, SECT_A, 0]));
                put32(c, SECTIONS + 4, pick(r, &[SECT_B, 0]));
                put32(c, SECT_A + SECTION_REFS, REFS_A);
                put32(c, SECT_B + SECTION_REFS, REFS_B);
                for i in 0..4 {
                    for refs in [REFS_A, REFS_B] {
                        let obj = pick(r, &[OBJ0, OBJ1, 0]);
                        let low = r.next_u32() & 0xff;
                        let packed = if obj == 0 { low } else { (obj >> 2) << 8 | low };
                        put32(c, refs + 4 * i, packed);
                    }
                }
                for obj in [OBJ0, OBJ1] {
                    put32(c, obj + OBJ_ACTIVE_NODE, pick(r, &[0, NODE_X]));
                }
                put32(c, NODE_X + EFFECT_VTABLE, NODE_VT);
                slot(c, r, NODE_VT, 1, LUNO_TABLE_DTOR);
                c.bus.write8(GAME_PATH_BYTE, pick(r, &[0, 1]) as u8);
                let pool = SET;
                put32(c, pool + CS_ID, r.next_u32());
                put32(c, pool + CS_COUNT, pick(r, &[0, 1, 10]));
                let n = pick(r, &[0, 1, 2, 5, 5, 0xffff_ffff, 0x8000_0000]);
                for i in 0..5 {
                    let id = if r.next_u32() % 4 == 0 {
                        0xffff_ffff
                    } else {
                        (r.next_u32() % 3) | ((r.next_u32() % 4) << 8)
                    };
                    put32(c, IDS + 4 * i, id);
                }
                let a: Vec<u64> = (0..8).map(|_| flag64(r)).collect();
                answers(c, &a);
                args(c, &[pool, IDS, n]);
                maybe_stale::<CollectPool>(c, r, pool);
            },
        );
    }

    /// The model's counts (zero to two parts and variants, a negative count), with and without
    /// parts and textures, buffers set or null, texture ids negative or not, flags with bit 0 or
    /// without; every callee is faked.
    #[test]
    fn rider_model_dtor_boundary() {
        const PARTS: u32 = W + 0x2000;
        const REFS: u32 = W + 0x2200;
        const TEXS: u32 = W + 0x3000;
        const GFX_OBJ: u32 = W + 0x5000;
        const GFX_VT_AT: u32 = W + 0x7000;
        const RM_INV_MATRICES: u32 = 0x38;
        const RM_PARTS: u32 = 0xc;
        const RM_NUM_PARTS: u32 = 0x8;
        const RM_NUM_VARIANTS: u32 = 0x4;
        const RM_LOD_TABLES: u32 = 0x44;
        const RM_PART_SIZE: u32 = 0x58;
        const RM_LOD_REFS: u32 = 0x1c;
        const RM_REF_BLEND: u32 = 0xc;
        const RM_TEXTURES: u32 = 0x130;
        const RM_NUM_TEXTURES: u32 = 0x12c;
        const RM_PLAIN_BUFFERS: [u32; 10] =
            [0x30, 0x34, 0x2c, 0xc, 0x1c, 0x3c, 0x130, 0x24, 0x28, 0x20];
        let m = RIDER_MODEL;
        run(a_rider_model_dtor, 0x0030_d540, SEEDS, &|c, r, _| {
            for off in RM_PLAIN_BUFFERS.into_iter().chain([RM_INV_MATRICES]) {
                put32(c, m + off, pick(r, &[0, 0x0090_a000 + off]));
            }
            // The parts and the refs are typed arrays of two records each.
            c.note_block(PARTS, 2 * RM_PART_SIZE);
            c.note_block(REFS, 2 * 16);
            let variants = pick(r, &[0, 1, 2, 2, 0xffff_ffff]);
            put32(c, m + RM_NUM_VARIANTS, variants);
            put32(c, m + RM_NUM_PARTS, pick(r, &[0, 1, 2, 2, 0xffff_ffff]));
            put32(c, m + RM_PARTS, pick(r, &[0, PARTS, PARTS]));
            for k in 0..4 {
                put32(c, m + RM_LOD_TABLES + 8 * k, pick(r, &[0, 0x0090_b000 + k]));
            }
            put32(c, m + RM_TEXTURES, pick(r, &[0, TEXS, TEXS]));
            put32(c, m + RM_NUM_TEXTURES, pick(r, &[0, 1, 3, 0xffff_ffff]));
            for j in 0..2 {
                for k in 0..4 {
                    // Variants to visit need the refs array (a null one halts).
                    let refs = if variants as i32 > 0 {
                        REFS
                    } else {
                        pick(r, &[0, REFS, REFS])
                    };
                    put32(c, PARTS + j * RM_PART_SIZE + 8 * k + RM_LOD_REFS, refs);
                }
            }
            for e in 0..2 {
                let model = pick(r, &[0, 0x0090_c000 + e]);
                put32(c, REFS + 16 * e, model);
                let blend = pick(r, &[0, 0x0090_d000 + e]);
                put32(c, REFS + 16 * e + RM_REF_BLEND, blend);
            }
            for t in 0..3 {
                let id = pick(r, &[5, 0xffff_ffff, 0, 0x8000_0000]);
                put32(c, TEXS + RM_TEXTURE_SIZE * t, id);
            }
            put32(c, GFX_MAN, GFX_OBJ);
            put32(c, GFX_OBJ + GFX_VTABLE, GFX_VT_AT);
            slot(c, r, GFX_VT_AT, GFX_SLOT_PURGE, LUNO_TABLE_DTOR);
            slot(c, r, GFX_VT_AT, GFX_SLOT_REMOVE_TEXTURE, LUNO_REGISTER_DTOR);
            random_answers(c, r);
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[m, flags]);
        });
    }

    /// The jump tables of `MissionCommand`, from the image.
    fn mission_tables(c: &mut Cpu) {
        put_words(
            c,
            0x0048_9930,
            &[
                0x30a938, 0x30a938, 0x30a938, 0x30a988, 0x30a988, 0x30a988, 0x30a988, 0x30a988,
                0x30a950, 0x30a950, 0x30a988, 0x30a950, 0x30a988, 0x30a988, 0x30a988, 0x30a988,
                0x30a988, 0x30a988, 0x30a938,
            ],
        );
        put_words(
            c,
            0x0048_9980,
            &[
                0x30ac68, 0x30ac68, 0x30ac68, 0x30a9d0, 0x30aa3c, 0x30aa70, 0x30ac68, 0x30ac68,
                0x30ac68, 0x30ac68, 0x30ac68, 0x30ac68, 0x30ab50, 0x30ab20, 0x30ac0c, 0x30ac3c,
                0x30ab80, 0x30aac4, 0x30ac68, 0x30abd8,
            ],
        );
    }

    /// The mission, its vtable (start, stop, abort and restart slots, each with a positive, zero
    /// or negative delta, pointing at a one-argument fake), the game, the players and the replay
    /// word.
    fn mission_fixture(c: &mut Cpu, r: &mut Rng, cmd: u32, id: u32, ctx: u32) {
        const MC_VT: u32 = W + 0x100;
        const REPLAY_CELL: u32 = W + 0x400;
        mission_tables(c);
        put32(c, MAN, r.next_u32());
        put32(c, MAN + MC_MODE, pick(r, &[0, 1, 2]));
        c.bus
            .write8(MISSION_MODE_BYTE, pick(r, &[4, 4, 4, 0, 2]) as u8);
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_PLAYERS, PLAYERS);
        put32(c, PLAYERS + PLAYERS_RACE_STATE, pick(r, &[1, 1, 1, 0, 2]));
        put32(c, GAME + GAME_REPLAY, REPLAY_CELL);
        put32(
            c,
            REPLAY_CELL,
            pick(r, &[0, 1, 5, 9, 10, 11, 0xffff_ffff, 0x8000_0000]),
        );
        // Half of the seeds hold the replay as a live typed object (its state is read).
        if r.next_u32() % 2 == 0 {
            adopt_replay(c, REPLAY_CELL);
        }
        put32(c, MISSION + MC_MISSION_ID, pick(r, &[0xffff_ffff, 3, 0x44]));
        put32(c, MISSION + MC_MISSION_VTABLE, MC_VT);
        for s in [MC_SLOT_START, MC_SLOT_STOP, MC_SLOT_ABORT, MC_SLOT_RESTART] {
            slot(c, r, MC_VT, s, PLAYBACK_STOP_PLAYBACK);
        }
        args(c, &[MAN, id, cmd, ctx]);
        maybe_stale::<WScriptMan>(c, r, MAN);
        maybe_stale::<WScriptProcess>(c, r, MISSION);
    }

    /// Every command (also the unused ones and those past the tables), ids -1 and others, with
    /// and without a context; the answers are the mission or none.
    #[test]
    fn wscript_man_mission_command_boundary() {
        run(
            a_wscript_man_mission_command,
            0x0030_a868,
            1200,
            &|c, r, _| {
                let a: Vec<u64> = (0..8)
                    .map(|_| pick(r, &[0, MISSION, MISSION, MISSION]) as u64)
                    .collect();
                answers(c, &a);
                let cmd = r.next_u32() % 22;
                let id = pick(r, &[0xffff_ffff, 3, 4]);
                let ctx = pick(r, &[0xffff_ffff, 7, 9]);
                mission_fixture(c, r, cmd, id, ctx);
            },
        );
    }

    /// Command 19 asks "is it the last mission": the answer is -1 (whole register), zero or
    /// another value, for the given id or the current mission's.
    #[test]
    fn wscript_man_mission_command_last_boundary() {
        run(
            a_wscript_man_mission_command,
            0x0030_a868,
            SEEDS,
            &|c, r, _| {
                let mut a = [0u64; 8];
                a[2] = pick(r, &[0, MISSION, MISSION]) as u64;
                a[5] = pick(r, &[0, 1, 0xffff_ffff, MISSION]) as u64;
                if a[5] == 0xffff_ffff {
                    a[5] = u64::MAX;
                }
                answers(c, &a);
                let id = pick(r, &[0xffff_ffff, 3]);
                mission_fixture(c, r, 19, id, 0xffff_ffff);
            },
        );
    }

    // --- List n6-wscript-wscriptman-5: lookups, requests, process lifetime, the rider gate. -----

    /// The hash and the mission lookup answer random words.
    #[test]
    fn wscript_process_list_find_mission_by_name_boundary() {
        store_v0!(t, a_wscript_process_list_find_mission_by_name);
        run(t, 0x0030_b3f0, SEEDS, &|c, r, _| {
            random_answers(c, r);
            let name = r.next_u32();
            args(c, &[MAN, name]);
        });
    }

    /// Found in the first, the second or the third list, or in none; the answers include words
    /// with only upper bits set (the old body tests the whole register).
    #[test]
    fn wscript_man_find_mission_by_id_boundary() {
        store_v0!(t, a_wscript_man_find_mission_by_id);
        run(t, 0x0030_b458, SEEDS, &|c, r, _| {
            let a: Vec<u64> = (0..3).map(|_| flag64(r)).collect();
            answers(c, &a);
            let id = r.next_u32();
            args(c, &[MAN, id]);
        });
    }

    fn pending_request_boundary(typed: fn(&mut Cpu), entry: u32) {
        run(typed, entry, SEEDS, &|c, r, _| {
            fill_random(c, r, MAN, 0xa);
            let (a, b) = (r.next_u32(), r.next_u32());
            args(c, &[MAN, a, b]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    #[test]
    fn wscript_man_set_pending_request_a_boundary() {
        pending_request_boundary(a_wscript_man_set_pending_request_a, 0x0030_b4c0);
    }

    #[test]
    fn wscript_man_set_pending_request_b_boundary() {
        pending_request_boundary(a_wscript_man_set_pending_request_b, 0x0030_b4d8);
    }

    #[test]
    fn wscript_man_set_pending_request_c_boundary() {
        pending_request_boundary(a_wscript_man_set_pending_request_c, 0x0030_b4f0);
    }

    /// Random old values in the manager and a random word in the HUD.
    #[test]
    fn wscript_man_set_hud_height_target_boundary() {
        run(
            a_wscript_man_set_hud_height_target,
            0x0030_b508,
            SEEDS,
            &|c, r, _| {
                fill_random(c, r, MAN + WM_HUD_TARGET, 3);
                put32(c, OBJ + HUD_HANDLE_WORD, r.next_u32());
                let player = r.next_u32();
                args(c, &[MAN, player, OBJ]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_man_request_mission_abort_boundary() {
        run(
            a_wscript_man_request_mission_abort,
            0x0030_b608,
            SEEDS,
            &|c, r, _| {
                request_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    #[test]
    fn wscript_man_request_mission_end_2_boundary() {
        run(
            a_wscript_man_request_mission_end_2,
            0x0030_b758,
            SEEDS,
            &|c, r, _| {
                request_fixture(c, r);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// The list lookup answers zero, one, a value with only upper bits set or a random word; the
    /// process's id is random.
    #[test]
    fn wscript_man_is_process_active_boundary() {
        store_v0!(t, a_wscript_man_is_process_active);
        run(t, 0x0030_b898, SEEDS, &|c, r, _| {
            put32(c, NODE + LN_ID, r.next_u32());
            answers(c, &[flag64(r)]);
            args(c, &[MAN, NODE]);
            maybe_stale::<WScriptProcess>(c, r, NODE);
        });
    }

    /// Every argument register random: `this` comes back (the variadic spills are in the frame).
    #[test]
    fn wscriptman_debugprintf_boundary() {
        store_v0!(t, a_wscriptman_debugprintf);
        run(t, 0x0030_c898, SEEDS, &|c, r, _| {
            let a: Vec<u32> = (0..8).map(|_| r.next_u32()).collect();
            args(c, &a);
        });
    }

    /// `init` zero and not, `prio` 0xffff (mostly) and other values (the constructor runs only for
    /// `init != 0 && prio == 0xffff`); the pool the floats are copied from is random. Every static
    /// the constructor writes is compared (all of RAM).
    #[test]
    fn wscript_man_static_init_boundary() {
        run(a_wscript_man_static_init, 0x0030_c8d8, SEEDS, &|c, r, _| {
            let first = GAME_GP - 0x335c;
            for i in 0..=((0x335c - 0x3240) / 4) {
                let v = r.next_u32();
                put32(c, first + 4 * i, v);
            }
            let init = pick(r, &[0, 1, 1, 7, 0x8000_0000]);
            let prio = pick(r, &[0xffff, 0xffff, 0xffff, 0, 1, 0xfffe, 0xffff_ffff]);
            args(c, &[init, prio]);
        });
    }

    /// The queue's answer comes back; the other argument registers are random.
    #[test]
    fn wscriptman_pop_event_boundary() {
        store_v0!(t, a_wscriptman_pop_event);
        run(t, 0x0030_d348, SEEDS, &|c, r, _| {
            random_answers(c, r);
            let junk = r.next_u32();
            args(c, &[MAN, junk]);
        });
    }

    #[test]
    fn wscriptman_peek_event_boundary() {
        store_v0!(t, a_wscriptman_peek_event);
        run(t, 0x0030_d368, SEEDS, &|c, r, _| {
            random_answers(c, r);
            let junk = r.next_u32();
            args(c, &[MAN, junk]);
        });
    }

    /// A random manager pointer in the process; the object and data are handed on.
    #[test]
    fn wscriptprocess_run_callback_boundary() {
        store_v0!(t, a_wscriptprocess_run_callback);
        run(t, 0x0030_d3e0, SEEDS, &|c, r, _| {
            put32(c, PROC + WP_MAN, r.next_u32());
            random_answers(c, r);
            let (obj, data) = (r.next_u32(), r.next_u32());
            args(c, &[PROC, obj, data]);
            maybe_stale::<WScriptProcess>(c, r, PROC);
        });
    }

    #[test]
    fn wscripttask_run_callback_boundary() {
        store_v0!(t, a_wscripttask_run_callback);
        run(t, 0x0030_d400, SEEDS, &|c, r, _| {
            put32(c, PROC + WP_MAN, r.next_u32());
            random_answers(c, r);
            let (obj, data) = (r.next_u32(), r.next_u32());
            args(c, &[PROC, obj, data]);
            maybe_stale::<WScriptProcess>(c, r, PROC);
        });
    }

    /// `StaticInit(1, 0xffff)` and its answer.
    #[test]
    fn wscriptman_global_ctors_boundary() {
        store_v0!(t, a_wscriptman_global_ctors);
        run(t, 0x0030_d498, SEEDS, &|c, r, _| {
            random_answers(c, r);
            args(c, &[]);
        });
    }

    /// Front list (flag non-zero) and inactive list (zero); the allocation and the constructor
    /// answer random pointers.
    #[test]
    fn wscript_man_create_process_2_boundary() {
        store_v0!(t, a_wscript_man_create_process_2);
        run(t, 0x0030_94c8, SEEDS, &|c, r, _| {
            random_words(c, r);
            let (section, data) = (r.next_u32(), r.next_u32());
            args(c, &[MAN, section, data, pick(r, &[0, 1, 1, 0x40])]);
        });
    }

    /// Found in the active list, the front list, the inactive list or nowhere (the lookups answer
    /// a node or zero by call index); the nodes have the process vtable (delete slot with a
    /// positive, zero or negative delta).
    #[test]
    fn wscript_man_delete_process_by_id_boundary() {
        store_v0!(t, a_wscript_man_delete_process_by_id);
        run(t, 0x0030_9618, SEEDS, &|c, r, _| {
            for i in 0..6 {
                put32(c, lnode(i) + WP_VTABLE, VT);
            }
            vtable_fixture(c, r);
            let a: Vec<u64> = (0..8)
                .map(|_| {
                    let k = r.next_u32();
                    if k % 3 == 0 {
                        0
                    } else {
                        lnode((k >> 2) % 6) as u64
                    }
                })
                .collect();
            answers(c, &a);
            let id = r.next_u32();
            args(c, &[MAN, id]);
        });
    }

    /// The preview setup answers zero, one, a word with only upper bits set or a random one; the
    /// current mission is random.
    #[test]
    fn wscript_man_request_mission_playback_2_boundary() {
        store_v0!(t, a_wscript_man_request_mission_playback_2);
        run(t, 0x0030_b590, SEEDS, &|c, r, _| {
            request_fixture(c, r);
            answers(c, &[r.next_u32() as u64, r.next_u32() as u64, flag64(r)]);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }

    /// The rider gate's world: the cache, the sets (two of three present), their reference arrays
    /// (some references empty or flag-only) and four instances with a position at `+0x40`.
    const G_WORLD: u32 = DATA + 0x4_0000;
    const G_CACHE: u32 = DATA + 0x4_0100;
    const G_SETS: u32 = DATA + 0x4_0140;
    const G_SET: u32 = DATA + 0x4_0200;
    const G_REFS: u32 = DATA + 0x4_0400;
    const G_WHO: u32 = DATA + 0x4_0600;
    const G_POS: u32 = DATA + 0x4_0700;
    const G_PLAYER_VT: u32 = DATA + 0x4_0800;
    const G_OBJS: u32 = DATA + 0x4_1000;

    fn gate_id(r: &mut Rng) -> u32 {
        if r.next_u32() % 4 == 0 {
            0xffff_ffff
        } else {
            ((r.next_u32() % 4) << 8) | (r.next_u32() % 4)
        }
    }

    /// The being intersects the gate (the first answer) or not; each of the three ids is none, an
    /// instance or an id with no set or no reference; the rider's position is at an aligned or a
    /// misaligned address; the vectors and the scales are ordinary values, zeros and random bits,
    /// so the rider is near (0) or missed (-1) on either of the two checks.
    #[test]
    fn wscript_man_check_rider_gate_boundary() {
        store_v0!(t, a_wscript_man_check_rider_gate);
        run(t, 0x0030_bfc0, 600, &|c, r, _| {
            put32(c, WORLD_PTR, G_WORLD);
            put32(c, G_WORLD + WORLD_INFO, G_CACHE);
            hold_live::<World>(c, G_WORLD);
            put32(c, G_CACHE + HANDLES_BY_LOW, G_SETS);
            put32(c, G_SETS + 12, 0);
            for i in 0..3u32 {
                let set = G_SET + 0x40 * i;
                put32(c, G_SETS + 4 * i, pick(r, &[0, set, set]));
                put32(c, set + SECTION_REFS, G_REFS + 0x40 * i);
                for k in 0..4u32 {
                    let obj = G_OBJS + 0x100 * (r.next_u32() % 4);
                    let packed = ((obj >> 2) << 8) | (r.next_u32() & 0xff);
                    put32(
                        c,
                        G_REFS + 0x40 * i + 4 * k,
                        pick(r, &[0, 0x5a, packed, packed, packed]),
                    );
                }
            }
            for o in 0..4u32 {
                for w in 0..4u32 {
                    let v = rf(r);
                    put32(c, G_OBJS + 0x100 * o + RECORD_POINT + 4 * w, v);
                }
            }
            for w in 0..4u32 {
                let v = rf(r);
                put32(c, G_POS + 4 * w, v);
            }
            put32(c, SSX_APP, APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_PLAYERS, PLAYERS);
            for i in 0..3 {
                put32(c, PLAYERS + PLAYER_OBJECT + 4 * i, PLAYER_OBJ);
            }
            put32(c, PLAYER_OBJ + OBJECT_TARGET_SUB, G_PLAYER_VT);
            for (slot, target) in [
                (BEING_SLOT_IS_INTERSECTING, MAN_HAS_OBJ_SCRIPT1),
                (TARGET_SLOT, LUNO_AS_ID),
            ] {
                put32(c, G_PLAYER_VT + 8 * slot, pick(r, &[0, 0x20, 0xffe0]));
                put32(c, G_PLAYER_VT + 8 * slot + 4, target);
            }
            put32(c, G_WHO, pick(r, &[0, 1, 2]));
            for off in [GATE_SCALE_PREV, GATE_SCALE_NEXT] {
                let any = rf(r);
                let v = pick(r, &[0x3f8c_cccd, 0x3fc0_0000, 0x3f80_0000, 0, any]);
                put32(c, GAME_GP - off, v);
            }
            let pos = G_POS + pick(r, &[0, 0, 4, 8]);
            answers(c, &[flag64(r), pos as u64]);
            let (a, b, d) = (gate_id(r), gate_id(r), gate_id(r));
            args(c, &[G_WHO, a, b, d]);
        });
    }

    // --- List n6-wscript-wscriptman-6: load state, the mission script's methods, leaves. ------

    /// The mission script object, its vtable, its definition and the game objects of this list.
    const MS: u32 = DATA + 0x2_0000;
    const MS_VT: u32 = DATA + 0x2_0200;
    const MS_DEF: u32 = DATA + 0x2_0400;

    /// The word of the mission's function `i` (`MissionScriptCode[i]`, from `+0x68`).
    fn ms_func(i: usize) -> u32 {
        MS + 0x68 + 4 * i as u32
    }

    /// A 64-bit answer: zero, one, -1, random, or non-zero only in its upper word.
    fn answer64(r: &mut Rng) -> u64 {
        match r.next_u32() % 6 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => r.next_u32() as u64 | 1,
            4 => 1 << 33,
            _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
        }
    }

    /// The manager (`MAN`) the mission belongs to, the `SSXApp` chain to the players and the
    /// rider object of the manager's current player (0..=3).
    fn rider_fixture(c: &mut Cpu, r: &mut Rng) {
        put32(c, SSX_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_PLAYERS, PLAYERS);
        put32(c, MAN + WM_CURRENT_ID, r.next_u32() % 4);
        for i in 0..4 {
            let obj = r.next_u32() & !3;
            put32(c, PLAYERS + PLAYER_OBJECT + 4 * i, obj);
        }
        let replay = r.next_u32();
        put32(c, GAME + GAME_REPLAY, replay);
    }

    /// Adopt the mission's process and mission parts and the manager, each half of the time
    /// (after the fixture's last raw write).
    fn stale_mission(c: &mut Cpu, r: &mut Rng) {
        maybe_stale::<WScriptProcess>(c, r, MS);
        maybe_stale::<WScriptMissionPart>(c, r, MS);
        maybe_stale::<WScriptMan>(c, r, MAN);
    }

    /// The mission's vtable with the given slots (positive, zero and negative deltas, each at a
    /// one-argument fake).
    fn mission_vtable(c: &mut Cpu, r: &mut Rng, slots: &[u32]) {
        put32(c, MS + WP_VTABLE, MS_VT);
        for &s in slots {
            slot(c, r, MS_VT, s, PLAYBACK_STOP_PLAYBACK);
        }
    }

    /// Both the zero-answer paths and the others: a first read of the header (the answer's low
    /// word lands in the manager), the collect set, the pops answer nodes (low addresses, so
    /// that an answer used as a count stays small) and then zero, any of fifty tables are live,
    /// the count and the table indices are answers (zero, or small multiples of 0x40), the cache
    /// is random. The stream's read slot (a faked callee with the answer as the stored word).
    #[test]
    fn wscript_man_load_state_boundary() {
        run_stops(
            a_wscript_man_load_state,
            0x0030_bd20,
            600,
            32,
            &|c, r, _| {
                zero_stack(c);
                stream_fixture(c, r, WORLD_GET_OBJECT_SCRIPT_FUNC, 1);
                put32(c, MAN + WM_CACHE, CACHE);
                let v = r.next_u32();
                put32(c, CACHE + WORLD_CACHE, v);
                hold_live::<World>(c, CACHE);
                let live = pick(r, &[0, 1, 5, 50]);
                for i in 0..50 {
                    let t = if r.next_u32() % 50 < live { TABLE_A } else { 0 };
                    put32(c, MAN + WM_TABLES + 4 * i, t);
                }
                let mut a = [0u64; 8];
                for v in a.iter_mut() {
                    *v = pick(r, &[0, 0x40, 0x80, 0xc0, 0x40]) as u64;
                }
                // The pop loops end by index 7 whatever their parity.
                a[6] = 0;
                a[7] = 0;
                answers(c, &a);
                args(c, &[MAN, STREAM]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// No node moves (the pops answer zero) and no table is live, so the call indices are fixed:
    /// the count is the answer at 6 (zero, -1, the smallest negative, 1, 2, 3: the loop is
    /// skipped for the first three), the table indices the answers 7, 2 and 5 (0..=3).
    #[test]
    fn wscript_man_load_state_counts_boundary() {
        run_stops(
            a_wscript_man_load_state,
            0x0030_bd20,
            400,
            32,
            &|c, r, _| {
                zero_stack(c);
                stream_fixture(c, r, WORLD_GET_OBJECT_SCRIPT_FUNC, 1);
                put32(c, MAN + WM_CACHE, CACHE);
                let v = r.next_u32();
                put32(c, CACHE + WORLD_CACHE, v);
                hold_live::<World>(c, CACHE);
                for i in 0..50 {
                    put32(c, MAN + WM_TABLES + 4 * i, 0);
                }
                // The answers are 0..=3 (a[2], a[3] are the pops' zero), a[6] the count.
                let mut a = [0u64; 8];
                for v in a.iter_mut() {
                    *v = (r.next_u32() % 4) as u64;
                }
                a[2] = 0;
                a[3] = 0;
                a[6] = pick(r, &[0, 0xffff_ffff, 0x8000_0000, 1, 2, 3]) as u64;
                answers(c, &a);
                args(c, &[MAN, STREAM]);
                maybe_stale::<WScriptMan>(c, r, MAN);
            },
        );
    }

    /// The four names and the word of the definition are random, as are the manager of the
    /// mission (the constructor of the process is faked), the section, the flag and the answers
    /// of the four lookups. `this` comes back.
    #[test]
    fn wscript_mission_ctor_boundary() {
        store_v0!(t, a_wscript_mission_ctor);
        run(t, 0x0030_7128, SEEDS, &|c, r, _| {
            fill_random(c, r, MS_DEF + DEF_NAMES, 5);
            put32(c, MS + WP_MAN, MAN);
            random_answers(c, r);
            let a: Vec<u32> = vec![MS, MAN, r.next_u32(), MS_DEF, r.next_u32()];
            args(c, &a);
            // The process constructor adopts the process (faked here: half of the seeds).
            maybe_stale::<WScriptProcess>(c, r, MS);
        });
    }

    /// Any flags; the mission's vtable word and the process destructor's call.
    #[test]
    fn wscript_mission_dtor_boundary() {
        run(a_wscript_mission_dtor, 0x0030_71c8, SEEDS, &|c, r, _| {
            put32(c, MS + WP_VTABLE, r.next_u32());
            random_answers(c, r);
            let flags = pick(r, &[0, 1, 3, 0xffff_ffff]);
            args(c, &[MS, flags]);
        });
    }

    /// Players 0..=3, a random rider object each.
    #[test]
    fn wscript_mission_v04_boundary() {
        run(a_wscript_mission_v04, 0x0030_71f0, SEEDS, &|c, r, _| {
            put32(c, MS + WP_MAN, MAN);
            rider_fixture(c, r);
            random_answers(c, r);
            args(c, &[MS]);
            stale_mission(c, r);
        });
    }

    /// The process is in the active list or not (the answer is zero, one, -1, random or non-zero
    /// only in its upper word); the stop and complete slots and the audio hook.
    #[test]
    fn wscript_mission_v02_boundary() {
        run(a_wscript_mission_v02, 0x0030_7240, SEEDS, &|c, r, _| {
            put32(c, MS + WP_MAN, MAN);
            mission_vtable(c, r, &[WP_SLOT_STOP, MS_SLOT_COMPLETE]);
            let a: Vec<u64> = (0..8).map(|_| answer64(r)).collect();
            answers(c, &a);
            args(c, &[MS]);
            stale_mission(c, r);
        });
    }

    /// The process is in the update state (2) or another one (0, 1, 3, a large word).
    #[test]
    fn wscript_mission_v17_boundary() {
        run(a_wscript_mission_v17, 0x0030_72b0, SEEDS, &|c, r, _| {
            put32(
                c,
                MS + WP_STATE,
                pick(r, &[2, 2, 0, 1, 3, 0x1_0002, 0xffff_fffe]),
            );
            mission_vtable(c, r, &[WP_SLOT_START, WP_SLOT_STOP]);
            random_answers(c, r);
            args(c, &[MS]);
            stale_mission(c, r);
        });
    }

    /// Complete or not (the answers at 2 decide, the later ones depend on the path: all are
    /// zero, one, -1, random or upper-word-only), the prerequisite -1 or another, a pass function
    /// or none, rider objects 0..=3.
    #[test]
    fn wscript_mission_v18_boundary() {
        run(a_wscript_mission_v18, 0x0030_7308, 1500, &|c, r, _| {
            put32(c, MS + WP_MAN, MAN);
            put32(c, MS + LN_ID, pick(r, &[0, 3, 0xffff_ffff, 0x44]));
            put32(
                c,
                ms_func(MS_FUNC_PASS),
                pick(r, &[0, 0, 0x30_1000, 0x30_2000]),
            );
            rider_fixture(c, r);
            let a: Vec<u64> = (0..8).map(|_| answer64(r)).collect();
            answers(c, &a);
            args(c, &[MS]);
            stale_mission(c, r);
        });
    }

    /// Flag 2 already set or not, a complete function or none (the step slot then), the state 2
    /// (the process is terminated) or another.
    #[test]
    fn wscript_mission_v19_boundary() {
        run(a_wscript_mission_v19, 0x0030_74c0, SEEDS, &|c, r, _| {
            put32(c, MS + WP_MAN, MAN);
            put32(c, MS + WP_STATE, pick(r, &[2, 2, 0, 1, 3]));
            put32(c, MS + LN_ID, pick(r, &[0, 3, 0xffff_ffff]));
            put32(
                c,
                ms_func(MS_FUNC_COMPLETE),
                pick(r, &[0, 0, 0x30_1000, 0x30_2000]),
            );
            mission_vtable(c, r, &[MS_SLOT_STEP]);
            let a: Vec<u64> = (0..8).map(|_| answer64(r)).collect();
            answers(c, &a);
            args(c, &[MS]);
            stale_mission(c, r);
        });
    }

    /// With and without a restart function.
    #[test]
    fn wscript_mission_v20_boundary() {
        run(a_wscript_mission_v20, 0x0030_7568, SEEDS, &|c, r, _| {
            put32(c, MS + WP_MAN, MAN);
            put32(
                c,
                ms_func(MS_FUNC_RESTART),
                pick(r, &[0, 0, 0x30_1000, 0xffff_ffff]),
            );
            random_answers(c, r);
            args(c, &[MS]);
            stale_mission(c, r);
        });
    }

    /// Every argument register random; nothing happens.
    #[test]
    fn wscript_man_render_boundary() {
        run(a_wscript_man_render, 0x0030_b4b8, SEEDS, &|c, r, _| {
            let a: Vec<u32> = (0..8).map(|_| r.next_u32()).collect();
            args(c, &a);
        });
    }

    /// Every argument register random; zero comes back.
    #[test]
    fn wscript_process_is_mission_boundary() {
        store_v0!(t, a_wscript_process_is_mission);
        run(t, 0x0030_d3d8, SEEDS, &|c, r, _| {
            let a: Vec<u32> = (0..8).map(|_| r.next_u32()).collect();
            args(c, &a);
        });
    }

    /// Every argument register random; one comes back.
    #[test]
    fn wscript_mission_is_mission_boundary() {
        store_v0!(t, a_wscript_mission_is_mission);
        run(t, 0x0030_d480, SEEDS, &|c, r, _| {
            let a: Vec<u32> = (0..8).map(|_| r.next_u32()).collect();
            args(c, &a);
        });
    }
}
