//! `src/scripter/bxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-bxscriptengine-1`): the script engine's registration table, its sixteen
//! play requests (start, run, stop, kill, tick, pause, resume, state queries, reset, launch of a
//! pending request) and the sequence player's listener callbacks.
//!
//! Typed state (issue #407, `ssx3_game_base::script_engine`, `ssx3_game_base::inseq_state`):
//!
//! - the engine's own fields ([`ScriptEngine`]: the script objects `object_database`, the
//!   registration table `script_database` and its size, the sequence player `in_seq` and its
//!   heap buffer `in_seq_heap`) through `read_script_engine` / `with_script_engine`;
//! - the play requests (`engine + 0x2c0 + 0x24 i`, one [`ScriptRequest`] each: the player, the
//!   state (1 pending, 2 ready, 3/4 playing, 5 paused, 7 reset), the script index `data`, the user
//!   data, `purge_after_play`, `load_pending`, the pending script `loading_script_index`, the
//!   pending play speed, the handle (its index) and the type (0 unused, 1 animation)) through
//!   `read_request` / `with_request`; their addresses are what `GetProcess` / `AllocProcess`
//!   answer and what the players keep as user data;
//! - the script players (`cScriptPlayerMain`, `+0x8` of an InSeq pool node), the InSeq entities
//!   (`cScriptPlayerEntity`) and the InSeq (`script_heap`, the node pool) through the InSeq
//!   readers; a camera manager's `view_index` through `read_cam_mgr`.
//!
//! What stays guest: the engine's vptrs (the listener `+0x2a8`: slot 3 releases a script object,
//! slot 7 starts a script, slots 10 and 11 are the sequence's start and stop callbacks; the comm
//! interface `+0x2ac`), the registration table's entries (a separate block, 8 bytes each: the
//! script data at `+0`, a halfword use count at `+4`), the script setup infos, the cScriptObject
//! and cScriptEntity parts (generic code on riders, transitions and cameras alike), the
//! transition objects and the script data.
//!
//! Calls into code that is still register-level are `gcall`s / `gvcall`s by address (also the
//! functions of this file that call each other, so the call logs match the old bodies'). A
//! callee's argument registers that the old body leaves set are passed on (the process id, the
//! speed and the argument words of `RunProcess`, the script argument that `StartScript` keeps in
//! `a2` for every call, ...), as the call log compares them.
//!
//! Floats: only the pending request's speed is compared with zero (`c.lt.s`, through [`FpuF32`]);
//! everything else is copied as bit patterns.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the slot loops, stack frames
//! and saved registers, the scratch values the old bodies left in registers (and the FPU
//! condition bit `LaunchPendingProcess` latched, and `f12` when no speed is applied).

/// `InSeq_StartSequence(player, data)`: the sequence handle.
#[cfg(test)]
const IN_SEQ_START_SEQUENCE: u32 = 0x0027_2938;
/// `InSeq_Play(player, handle, a, b)`.
#[cfg(test)]
const IN_SEQ_PLAY: u32 = 0x0027_2ad0;
/// `InSeq_ResumeAll(player)` (0x272c70).
#[cfg(test)]
const IN_SEQ_RESUME_ALL: u32 = 0x0027_2c70;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{
    NODE_PLAYER, ScriptMainNode, ScriptPlayerMain, read_in_seq, read_script_main_node,
    read_script_player, read_script_player_entity,
};
use ssx3_game_base::script_engine::{
    REQUEST_COUNT, ScriptEngine, ScriptRequest, read_cam_mgr, read_request, read_script_engine,
    request_at, script_engine, with_request, with_script_engine,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `InSeq_Stop(player, handle)`.
#[cfg(test)]
const IN_SEQ_STOP: u32 = 0x0027_2b58;
/// `InSeq_GetInstance(player, handle)` (the first function of this file).
#[cfg(test)]
const IN_SEQ_GET_INSTANCE: u32 = 0x0027_2cc0;
/// `InSeq_InstanceSetSpeed(instance, float speed)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_SET_SPEED: u32 = 0x0027_4808;
/// `InSeq_InstancePause(instance)`.
const IN_SEQ_INSTANCE_PAUSE: u32 = 0x0027_49e8;
/// `InSeq_InstanceResume(instance)`.
const IN_SEQ_INSTANCE_RESUME: u32 = 0x0027_4a08;
/// `InSeq_InstanceUpdate(instance)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_UPDATE: u32 = 0x0027_4a30;
/// `InSeq_InstanceSetUserData(instance, slot)`.
#[cfg(test)]
const IN_SEQ_INSTANCE_SET_USER_DATA: u32 = 0x0027_4c10;
/// `ScriptEngine_KillProcess(engine, index)`.
#[cfg(test)]
const KILL_PROCESS: u32 = 0x0028_2540;
/// `ScriptEngine_StopProcessSeq(engine, index)`.
#[cfg(test)]
const STOP_PROCESS_SEQ: u32 = 0x0028_2338;
/// `ScriptEngine_LaunchPendingProcess(engine, slot)`.
#[cfg(test)]
const LAUNCH_PENDING_PROCESS: u32 = 0x0028_2908;
/// `ScriptEngine_AllocProcess(engine, kind)`: a free slot.
#[cfg(test)]
const ALLOC_PROCESS: u32 = 0x0028_2c38;
/// `ScriptEngine_ClearProcess(engine, slot)`.
#[cfg(test)]
const CLEAR_PROCESS: u32 = 0x0028_2c88;
/// `ScriptEngine_GetProcess(engine, id)`: the slot of process `id`, or 0.
#[cfg(test)]
const GET_PROCESS: u32 = 0x0028_2cb0;

// --- Guest data. -------------------------------------------------------------------------------

/// The listener's vtable pointer (the object itself is the engine; raw).
const LISTENER: u32 = 0x2a8;

// The listener's vtable slots (`slot * 8`: `{ i16 delta; i16; u32 fn }`).
const SLOT_RELEASE: u32 = 3;
const SLOT_START_SCRIPT: u32 = 7;
const SLOT_ON_START: u32 = 10;
const SLOT_ON_STOP: u32 = 11;

// A registration table entry (`tBXScriptState`, raw): the use count halfword.
const ENTRY_USES: u32 = 0x4;

/// `ScriptRequest::request_type`'s offset, for a request index past the table (see
/// [`script_engine_get_process`]).
const REQUEST_TYPE: u32 = 0x20;

// Request states (`eScriptRequestState`).
const STATE_PENDING: i32 = 1;
const STATE_STARTED: i32 = 2;
const STATE_RUNNING: i32 = 3;
const STATE_PLAYING: i32 = 4;
const STATE_PAUSED: i32 = 5;
const STATE_DEAD: i32 = 7;
/// An animation (sequence) request.
const KIND_SEQUENCE: i32 = 1;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

/// The slot `index`'s offset from the engine (the 32-bit product wraps, as the `mult` does).
fn process_offset(index: u32) -> u32 {
    index
        .wrapping_mul(ScriptRequest::SIZE)
        .wrapping_add(ScriptEngine::REQUESTS)
}

/// The engine's sequence player (`mpInSeq`).
fn seq_player(c: &mut Cpu, engine: u32) -> u32 {
    read_script_engine(c, engine, |e| e.in_seq)
}

/// The engine's registration table entry `key` (`mpScriptDatabase + 8 key`).
fn script_entry(c: &mut Cpu, engine: u32, key: u32) -> u32 {
    read_script_engine(c, engine, |e| e.script_database).wrapping_add(key << 3)
}

/// Read the script player at `player` (`cScriptPlayerMain`, `+0x8` of its pool node): the typed
/// node when one is live, else the player's own guest bytes (a null player reads what the old
/// bodies read at address 0, and nothing before it).
fn read_player<T>(c: &mut Cpu, player: u32, f: impl FnOnce(&ScriptPlayerMain) -> T) -> T {
    if c.live_object::<ScriptMainNode>(player.wrapping_sub(NODE_PLAYER))
        .is_some()
    {
        return read_script_player(c, player, f);
    }
    let len = <ScriptPlayerMain as GuestField>::SIZE;
    let bytes = c.peek_span(player, len as u32, |c| c.bus.read_bytes(player, len));
    f(&<ScriptPlayerMain as GuestField>::from_le(&bytes))
}

// --- The sequence channel. --------------------------------------------------------------------

/// `cScriptPlayerMain* InSeq_GetInstance(cInSeq* seq, int index)` (0x272cc0): the player of pool
/// node `index` (`mpScriptHeap + 0x58 index`, the player at `+0x8`); null when the node has no
/// script data.
pub fn in_seq_get_instance(c: &mut Cpu, seq: u32, index: u32) -> u32 {
    let pool = read_in_seq(c, seq, |s| s.script_heap);
    let node = pool.wrapping_add(index.wrapping_mul(ScriptMainNode::SIZE));
    if read_script_main_node(c, node, |n| n.player.data) == 0 {
        0
    } else {
        node.wrapping_add(NODE_PLAYER)
    }
}

// --- The registration table. -------------------------------------------------------------------

/// `void ScriptEngine_RemoveAllScriptObjs(ScriptEngine* self)` (0x27d050): release (listener
/// slot 3, called with the index) each of the twenty script objects that is set.
pub fn script_engine_remove_all_script_objs(c: &mut Cpu, this: u32) -> R<()> {
    for i in 0..20 {
        // Read again each time: a release clears its entry.
        if read_script_engine(c, this, |e| e.object_database[i]) != 0 {
            gvcall(c, this, LISTENER, SLOT_RELEASE, &[i as u32])?;
        }
    }
    Ok(())
}

/// `bool ScriptEngine_RegisterScript(ScriptEngine* engine, ScriptObj* obj, int index)`
/// (0x282150): `obj` in the table slot `index`; false when the slot is taken.
pub fn script_engine_register_script(c: &mut Cpu, engine: u32, obj: u32, index: u32) -> u32 {
    let entry = script_entry(c, engine, index);
    if rd32(c, entry) == 0 {
        wr32(c, entry, obj);
        1
    } else {
        0
    }
}

/// `ScriptObj* ScriptEngine_UnregisterScript(ScriptEngine* engine, int index)` (0x282178): empty
/// the table slot `index`; the old pointer (0 when it was empty).
pub fn script_engine_unregister_script(c: &mut Cpu, engine: u32, index: u32) -> u32 {
    let entry = script_entry(c, engine, index);
    let old = rd32(c, entry);
    if old != 0 {
        wr32(c, entry, 0);
    }
    old
}

// --- Processes. --------------------------------------------------------------------------------

/// `int ScriptEngine_StartScript(ScriptEngine* engine, int key, void* arg)` (0x2821a0): start
/// the script registered under `key`: take a request, and either queue it on the sequence
/// player (the entry has data) or hand it to the listener's start slot; a refused start clears
/// the request again and gives -1. Otherwise the request's handle.
///
/// `arg` stays in `a2` through every call of the old body, so it is passed on to all of them.
pub fn script_engine_start_script(c: &mut Cpu, engine: u32, key: u32, arg: u32) -> R<u32> {
    let entry = script_entry(c, engine, key);
    let proc = call_alloc_process(c, engine, 1)?;
    if rd32(c, entry) != 0 {
        with_request(c, proc, |p| {
            p.data = key as i32;
            p.state = STATE_STARTED;
        });
        let player = seq_player(c, engine);
        let data = rd32(c, entry);
        let handle = ssx3_game_replay::replaycache::call_start_sequence(c, player, data)?;
        let instance = call_in_seq_get_instance(c, player, handle)?;
        with_request(c, proc, |p| p.player = instance);
        ssx3_game_replay::replaycache_6::call_instance_set_user_data(c, instance, proc)?;
        let uses = rd16(c, entry.wrapping_add(ENTRY_USES));
        wr16(c, entry.wrapping_add(ENTRY_USES), uses.wrapping_add(1));
        with_request(c, proc, |p| p.user_data = arg);
    } else {
        with_request(c, proc, |p| {
            p.loading_script_index = key as i32;
            p.load_pending = 1;
            p.state = STATE_PENDING;
        });
        let accepted = gvcall(c, engine, LISTENER, SLOT_START_SCRIPT, &[key, arg])?;
        if accepted != 0 {
            with_request(c, proc, |p| p.user_data = arg);
        } else {
            with_request(c, proc, |p| p.state = STATE_DEAD);
            call_clear_process(c, engine, proc)?;
            return Ok(0xffff_ffff);
        }
    }
    Ok(read_request(c, proc, |p| p.request_handle as u32))
}

/// `int ScriptEngine_RunProcess(ScriptEngine* engine, int id, short purge, int a)` (0x2822a0):
/// a ready animation request starts playing (the sequence player plays it with `a`); the
/// request's state, 0 when there is no such request. A ready request takes `purge` as its
/// `purge_after_play`.
pub fn script_engine_run_process(c: &mut Cpu, engine: u32, id: u32, speed: u32, a: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(0);
    }
    let (state, kind, instance) = read_request(c, proc, |p| (p.state, p.request_type, p.player));
    if state != STATE_STARTED {
        return Ok(state as u32);
    }
    with_request(c, proc, |p| {
        p.purge_after_play = speed as u16 as i16;
        if kind == KIND_SEQUENCE {
            p.state = STATE_RUNNING;
        }
    });
    if kind == KIND_SEQUENCE {
        let player = seq_player(c, engine);
        let handle = read_player(c, instance, |p| p.id as u32);
        // `a3` is still the caller's.
        ssx3_game_replay::replaycache::call_in_seq_play(c, player, handle, a)?;
    }
    Ok(read_request(c, proc, |p| p.state as u32))
}

/// `void ScriptEngine_StopProcessSeq(ScriptEngine* engine, int id)` (0x282338): stop the
/// sequence of an animation request whose player is playing (not stopped).
pub fn script_engine_stop_process_seq(c: &mut Cpu, engine: u32, id: u32) -> R<()> {
    let proc = call_get_process(c, engine, id)?;
    let (instance, kind) = read_request(c, proc, |p| (p.player, p.request_type));
    if instance == 0 {
        return Ok(());
    }
    let (state, handle) = read_player(c, instance, |p| (p.play_state, p.id as u32));
    if state == 0 || kind != KIND_SEQUENCE {
        return Ok(());
    }
    let player = seq_player(c, engine);
    ssx3_game_replay::replaycache::call_in_seq_stop(c, player, handle)?;
    Ok(())
}

/// `void ScriptEngine_StopAllProcessSeqs(ScriptEngine* self)` (0x282390): stop the sequence of
/// each of the sixteen requests that has a player.
pub fn script_engine_stop_all_process_seqs(c: &mut Cpu, engine: u32) -> R<()> {
    for i in 0..REQUEST_COUNT {
        let (instance, index) =
            read_request(c, request_at(engine, i), |p| (p.player, p.request_handle));
        if instance != 0 {
            call_stop_process_seq(c, engine, index as u32)?;
        }
    }
    Ok(())
}

/// `void ScriptEngine_KillAllProcesses(ScriptEngine* self)` (0x2823f0): kill each of the sixteen
/// requests whose type is set.
pub fn script_engine_kill_all_processes(c: &mut Cpu, engine: u32) -> R<()> {
    for i in 0..REQUEST_COUNT {
        let (kind, index) = read_request(c, request_at(engine, i), |p| {
            (p.request_type, p.request_handle)
        });
        if kind != 0 {
            call_kill_process(c, engine, index as u32)?;
        }
    }
    Ok(())
}

/// `bool ScriptEngine_TickProcess(ScriptEngine* engine, int id)` (0x282450): update the player
/// of a playing (state 3 or 4) request; whether it did. `a1` still holds `id` for the update
/// call.
pub fn script_engine_tick_process(c: &mut Cpu, engine: u32, id: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(0);
    }
    let (state, instance) = read_request(c, proc, |p| (p.state, p.player));
    if !(STATE_RUNNING..=STATE_PLAYING).contains(&state) {
        return Ok(0);
    }
    ssx3_game_replay::replaycache::call_a5_instance_update(c, instance)?;
    Ok(1)
}

/// `void ScriptEngine_PauseProcess(ScriptEngine* self, int index)` (0x2826d8): pause the player
/// of request `index`; a request whose player is still paused (`num_paused` above zero) is
/// marked paused. `a1` holds the request's offset from the engine for the pause call.
pub fn script_engine_pause_process(c: &mut Cpu, engine: u32, index: u32) -> R<()> {
    let offset = process_offset(index);
    let slot = engine.wrapping_add(offset);
    let instance = read_request(c, slot, |p| p.player);
    ssx3_game_replay::replaycache::call_a5_instance_pause(c, instance)?;
    let instance = read_request(c, slot, |p| p.player);
    if read_player(c, instance, |p| p.num_paused) > 0 {
        with_request(c, slot, |p| p.state = STATE_PAUSED);
    }
    Ok(())
}

/// `void ScriptEngine_ResumeProcess(ScriptEngine* self, int index)` (0x282720): resume the player
/// of request `index`; a paused request whose player is no longer paused plays again (state 4
/// when the player's state is playing or ending, else 3). `a1` holds the request's offset from
/// the engine for the resume call.
pub fn script_engine_resume_process(c: &mut Cpu, engine: u32, index: u32) -> R<()> {
    let offset = process_offset(index);
    let slot = engine.wrapping_add(offset);
    let instance = read_request(c, slot, |p| p.player);
    ssx3_game_replay::replaycache::call_a5_instance_resume(c, instance)?;
    let (state, instance) = read_request(c, slot, |p| (p.state, p.player));
    if state != STATE_PAUSED {
        return Ok(());
    }
    let (paused, play) = read_player(c, instance, |p| (p.num_paused, p.play_state));
    if paused > 0 {
        return Ok(());
    }
    let state = if (3..=4).contains(&play) {
        STATE_PLAYING
    } else {
        STATE_RUNNING
    };
    with_request(c, slot, |p| p.state = state);
    Ok(())
}

/// `int ScriptEngine_GetProcessState(ScriptEngine* self, int id)` (0x282798): a pending request
/// is launched first; the request's state, 0 when there is none.
pub fn script_engine_get_process_state(c: &mut Cpu, engine: u32, id: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(0);
    }
    if read_request(c, proc, |p| p.state) == STATE_PENDING {
        call_launch_pending_process(c, engine, proc)?;
    }
    Ok(read_request(c, proc, |p| p.state as u32))
}

/// `bool ScriptEngine_IsProcessFinished(ScriptEngine* self, int id)` (0x282838): a pending
/// request is launched first; true for a request in state 4 or 5 whose player is ending (4);
/// false for the others and when there is no such request.
pub fn script_engine_is_process_finished(c: &mut Cpu, engine: u32, id: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(0);
    }
    if read_request(c, proc, |p| p.state) == STATE_PENDING {
        call_launch_pending_process(c, engine, proc)?;
    }
    let (state, instance) = read_request(c, proc, |p| (p.state, p.player));
    if !(STATE_PLAYING..=STATE_PAUSED).contains(&state) {
        return Ok(0);
    }
    Ok((read_player(c, instance, |p| p.play_state) == 4) as u32)
}

/// `void ScriptEngine_ResetProcessTable(ScriptEngine* e)` (0x2828b8): no sequence player nor
/// heap, and the sixteen requests free: handle `i`, pending script -1, everything else 0 (the
/// script index and the user data stay).
pub fn script_engine_reset_process_table(c: &mut Cpu, engine: u32) {
    with_script_engine(c, engine, |e| {
        e.in_seq = 0;
        e.in_seq_heap = 0;
    });
    for i in 0..REQUEST_COUNT {
        with_request(c, request_at(engine, i), |p| {
            p.request_handle = i as i32;
            p.request_type = 0;
            p.player = 0;
            p.state = 0;
            p.purge_after_play = 0;
            p.load_pending = 0;
            p.play_speed_request = f32::from_bits(0);
            p.loading_script_index = -1;
        });
    }
}

/// `void ScriptEngine_LaunchPendingProcess(ScriptEngine* e, Request* proc)` (0x282908): start
/// the registered script of a pending request's script index on the sequence player: the
/// request becomes ready (index spent), gets its player and user data, a positive speed is
/// applied (and cleared), and the entry's use count goes up. An entry without data does
/// nothing.
///
/// `a2` (the key) stays set through every call; `a1` is the request from the user-data call on.
pub fn script_engine_launch_pending_process(c: &mut Cpu, engine: u32, proc: u32) -> R<()> {
    let key = read_request(c, proc, |p| p.loading_script_index as u32);
    let entry = script_entry(c, engine, key);
    if rd32(c, entry) == 0 {
        return Ok(());
    }
    with_request(c, proc, |p| {
        p.data = key as i32;
        p.state = STATE_STARTED;
        p.loading_script_index = -1;
        p.load_pending = 0;
    });
    let player = seq_player(c, engine);
    let data = rd32(c, entry);
    let handle = ssx3_game_replay::replaycache::call_start_sequence(c, player, data)?;
    let instance = call_in_seq_get_instance(c, player, handle)?;
    with_request(c, proc, |p| p.player = instance);
    ssx3_game_replay::replaycache_6::call_instance_set_user_data(c, instance, proc)?;
    let (speed, instance) = read_request(c, proc, |p| (p.play_speed_request.to_bits(), p.player));
    if FpuF32(0).lt(FpuF32(speed)) {
        // The speed travels to the setter in `f12`.
        ssx3_game_replay::replaycache_7::call_instance_set_speed(c, instance, speed)?;
        with_request(c, proc, |p| p.play_speed_request = f32::from_bits(0));
    }
    let uses = rd16(c, entry.wrapping_add(ENTRY_USES));
    wr16(c, entry.wrapping_add(ENTRY_USES), uses.wrapping_add(1));
    Ok(())
}

// --- The sequence player's listener. ------------------------------------------------------------

/// `void ScriptEngine_SeqListenerOnStart(self, player)` (0x2829d0, `OnInSeqPlay`): call the
/// listener's start slot with the player and its request's script index and user data, then
/// mark that request playing (state 4).
pub fn script_engine_seq_listener_on_start(c: &mut Cpu, engine: u32, instance: u32) -> R<()> {
    let slot = read_player(c, instance, |p| p.user_data);
    let (a, b) = read_request(c, slot, |p| (p.data as u32, p.user_data));
    gvcall(c, engine, LISTENER, SLOT_ON_START, &[instance, a, b])?;
    with_request(c, slot, |p| p.state = STATE_PLAYING);
    Ok(())
}

/// `void ScriptEngine_SeqListenerOnStop(self, player)` (0x282a18, `OnInSeqStop`): call the
/// listener's stop slot with the player and its request's script index and user data, mark the
/// request ready (state 2), and kill it when its `purge_after_play` is set (the index and the
/// user data stay in `a2` and `a3`).
pub fn script_engine_seq_listener_on_stop(c: &mut Cpu, engine: u32, msg: u32) -> R<()> {
    let slot = read_player(c, msg, |p| p.user_data);
    let (a, b) = read_request(c, slot, |p| (p.data as u32, p.user_data));
    gvcall(c, engine, LISTENER, SLOT_ON_STOP, &[msg, a, b])?;
    let (purge, index) = with_request(c, slot, |p| {
        p.state = STATE_STARTED;
        (p.purge_after_play, p.request_handle)
    });
    if purge != 0 {
        call_kill_process(c, engine, index as u32)?;
    }
    Ok(())
}

/// `void ScriptEngine_SeqListenerOnCreate(self, player)` (0x282b40,
/// `OnInSeqRemoteScriptPlayerReady`): a new animation request for `player`: ready, script index
/// -1, `player` as its player, and the request is the player's user data.
pub fn script_engine_seq_listener_on_create(c: &mut Cpu, engine: u32, obj: u32) -> R<()> {
    let slot = call_alloc_process(c, engine, 1)?;
    with_request(c, slot, |p| {
        p.data = -1;
        p.state = STATE_STARTED;
        p.player = obj;
    });
    ssx3_game_replay::replaycache_6::call_instance_set_user_data(c, obj, slot)?;
    Ok(())
}

/// `void ScriptEngine_SeqListenerOnDestroy(self, player)` (0x282b88,
/// `OnInSeqRemoteScriptPlayerDiscard`): mark the player's request reset (state 7) and clear it.
pub fn script_engine_seq_listener_on_destroy(c: &mut Cpu, engine: u32, msg: u32) -> R<()> {
    let slot = read_player(c, msg, |p| p.user_data);
    with_request(c, slot, |p| p.state = STATE_DEAD);
    call_clear_process(c, engine, slot)?;
    Ok(())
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

fn a_in_seq_get_instance(c: &mut Cpu) {
    adapt(c, e_in_seq_get_instance)
}

fn e_in_seq_get_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(in_seq_get_instance(c, a.w(0), a.w(1))))
}

fn a_remove_all_script_objs(c: &mut Cpu) {
    adapt(c, e_remove_all_script_objs)
}

fn e_remove_all_script_objs(c: &mut Cpu, a: &Args) -> Done {
    script_engine_remove_all_script_objs(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_register_script(c: &mut Cpu) {
    adapt(c, e_register_script)
}

fn e_register_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_register_script(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_unregister_script(c: &mut Cpu) {
    adapt(c, e_unregister_script)
}

fn e_unregister_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_unregister_script(
        c,
        a.w(0),
        a.w(1),
    )))
}

fn a_start_script(c: &mut Cpu) {
    adapt(c, e_start_script)
}

fn e_start_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_start_script(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_run_process(c: &mut Cpu) {
    adapt(c, e_run_process)
}

fn e_run_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_run_process(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_stop_process_seq(c: &mut Cpu) {
    adapt(c, e_stop_process_seq)
}

fn e_stop_process_seq(c: &mut Cpu, a: &Args) -> Done {
    script_engine_stop_process_seq(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_stop_all_process_seqs(c: &mut Cpu) {
    adapt(c, e_stop_all_process_seqs)
}

fn e_stop_all_process_seqs(c: &mut Cpu, a: &Args) -> Done {
    script_engine_stop_all_process_seqs(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_kill_all_processes(c: &mut Cpu) {
    adapt(c, e_kill_all_processes)
}

fn e_kill_all_processes(c: &mut Cpu, a: &Args) -> Done {
    script_engine_kill_all_processes(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_tick_process(c: &mut Cpu) {
    adapt(c, e_tick_process)
}

fn e_tick_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_tick_process(c, a.w(0), a.w(1))?))
}

fn a_pause_process(c: &mut Cpu) {
    adapt(c, e_pause_process)
}

fn e_pause_process(c: &mut Cpu, a: &Args) -> Done {
    script_engine_pause_process(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_resume_process(c: &mut Cpu) {
    adapt(c, e_resume_process)
}

fn e_resume_process(c: &mut Cpu, a: &Args) -> Done {
    script_engine_resume_process(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_get_process_state(c: &mut Cpu) {
    adapt(c, e_get_process_state)
}

fn e_get_process_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_process_state(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_is_process_finished(c: &mut Cpu) {
    adapt(c, e_is_process_finished)
}

fn e_is_process_finished(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_process_finished(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_reset_process_table(c: &mut Cpu) {
    adapt(c, e_reset_process_table)
}

fn e_reset_process_table(c: &mut Cpu, a: &Args) -> Done {
    script_engine_reset_process_table(c, a.w(0));
    Ok(Out::VOID)
}

fn a_launch_pending_process(c: &mut Cpu) {
    adapt(c, e_launch_pending_process)
}

fn e_launch_pending_process(c: &mut Cpu, a: &Args) -> Done {
    script_engine_launch_pending_process(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_seq_listener_on_start(c: &mut Cpu) {
    adapt(c, e_seq_listener_on_start)
}

fn e_seq_listener_on_start(c: &mut Cpu, a: &Args) -> Done {
    script_engine_seq_listener_on_start(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_seq_listener_on_stop(c: &mut Cpu) {
    adapt(c, e_seq_listener_on_stop)
}

fn e_seq_listener_on_stop(c: &mut Cpu, a: &Args) -> Done {
    script_engine_seq_listener_on_stop(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_seq_listener_on_create(c: &mut Cpu) {
    adapt(c, e_seq_listener_on_create)
}

fn e_seq_listener_on_create(c: &mut Cpu, a: &Args) -> Done {
    script_engine_seq_listener_on_create(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_seq_listener_on_destroy(c: &mut Cpu) {
    adapt(c, e_seq_listener_on_destroy)
}

fn e_seq_listener_on_destroy(c: &mut Cpu, a: &Args) -> Done {
    script_engine_seq_listener_on_destroy(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- List 2: process slots, transition objects, bindings and script objects. -------------------

// Guest functions of list 2 called by address.
/// `ScriptBinding_Bind(binding, channel)`.
#[cfg(test)]
const SCRIPT_BINDING_BIND: u32 = 0x0028_2fb8;
/// `ScriptObj_Unregister(obj)`.
#[cfg(test)]
const SCRIPT_OBJ_UNREGISTER: u32 = 0x0028_32d8;
/// `cTransitionMan_StopTransition(obj, timer, mode, float...)`.
#[cfg(test)]
const STOP_TRANSITION: u32 = 0x0028_2db0;
/// `ScriptEngine_GetInstance()`: the engine singleton (the old bodies leave their `a0`/`a1` set).
#[cfg(test)]
const SCRIPT_ENGINE_GET_INSTANCE: u32 = 0x0027_d2e8;
/// `ScriptEngine_ActivateBinding(engine, binding, state)`.
#[cfg(test)]
const ACTIVATE_BINDING: u32 = 0x0027_d400;
/// `ScriptEngine_DeactivateBinding(engine, binding)`.
#[cfg(test)]
const DEACTIVATE_BINDING: u32 = 0x0027_d4a0;
/// `ScriptEngine_GetInstanceScript(engine, key)`.
#[cfg(test)]
const GET_INSTANCE_SCRIPT: u32 = 0x0027_a668;
/// `InSeq_ChannelSetListener(channel, listener)`.
#[cfg(test)]
const IN_SEQ_CHANNEL_SET_LISTENER: u32 = 0x0027_4240;
/// `InSeq_ChannelGetId(channel)`.
#[cfg(test)]
const IN_SEQ_CHANNEL_GET_ID: u32 = 0x0027_43c8;
/// `ScriptCam_Get{Manual,Target,Subject,Algorithmic}Params(channel)`.
const CAM_MANUAL_PARAMS: u32 = 0x0027_c098;
const CAM_TARGET_PARAMS: u32 = 0x0027_c2a8;
const CAM_SUBJECT_PARAMS: u32 = 0x0027_c4b8;
const CAM_ALGORITHMIC_PARAMS: u32 = 0x0027_c6a0;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// A script object (`ScriptObj`): the handle, the registration id (-1 when not registered), the
// reference count and the vtable (the object's own, `0x482558`).
const O_HANDLE: u32 = 0x0;
const O_ID: u32 = 0x4;
const O_REFS: u32 = 0x8;
const O_VTABLE: u32 = 0xc;
const SCRIPT_OBJ_VTABLE: u32 = 0x0048_2558;

// A transition object (`cTransitionMan` script object, from `+0x10` on): the owner, the timer id
// (-1 none), the kind (9), the time terms (`+0x1c`, `+0x20`, `+0x24`), a spare word (`+0x28`) and
// the elapsed accumulator (`+0x2c`).
const T_OWNER: u32 = 0x10;
const T_TIMER: u32 = 0x14;
const T_KIND: u32 = 0x18;
const T_TERM_A: u32 = 0x1c;
const T_TERM_B: u32 = 0x20;
const T_TERM_C: u32 = 0x24;
const T_SPARE: u32 = 0x28;
const T_ACC: u32 = 0x2c;
const TRANSITION_VTABLE: u32 = 0x0048_2060;
const TRANSITION_KIND: u32 = 9;
/// The stop mode `AdvanceTimer` passes.
const STOP_MODE: u32 = 9;
/// The transition's two float constants, relative to `gp`.
const GP_TRANSITION_SCALE: u32 = 0x4780;
const GP_TRANSITION_BIAS: u32 = 0x477c;

// A binding (`cScriptEntity`, raw): the InSeq entity it is locked to (`+0x8`); a camera binding
// (`cScriptEntityCamera`) also has the camera sub-type (`+0xc`) and its camera manager (`+0x10`),
// whose `view_index` is what an entity matches.
const B_CHANNEL: u32 = 0x8;
const B_CAM_SLOT: u32 = 0xc;
const B_CAM_OWNER: u32 = 0x10;
const CAM_BINDING_VTABLE: u32 = 0x0048_23e0;
/// The camera object's binding id.
const CAM_BINDING_ID: u32 = 0x14;
/// A binding's vtable (`+0xc` of the binding record the object points at): slots 2 and 3.
const B_VTABLE: u32 = 0xc;
const SLOT_BINDING_PAUSE: u32 = 2;
const SLOT_BINDING_RESUME: u32 = 3;
/// Where a transition object keeps its binding.
const T_BINDING: u32 = 0x10;
/// A camera parameter record's byte (the algorithmic one is at `+0x1c`).
const CAM_PARAM_BYTE: u32 = 0x21;
const CAM_PARAM_BYTE_ALGORITHMIC: u32 = 0x1c;
/// A script setup info's view index (`tSSXScriptSetupInfo::viewIndex`, raw).
const SCRIPT_OWNER: u32 = 0xc;
/// The slot of the engine's listener that registers a script object (listener vtable slot 2).
const SLOT_REGISTER_OBJ: u32 = 2;

/// `gp` plus the (positive) offset below it.
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// `ScriptProcess* ScriptEngine_GetProcessInSeq(ScriptEngine* engine, int index)` (0x282bf0):
/// the first word (the sequence instance) of process `index`, 0 when there is no such process.
pub fn script_engine_get_process_in_seq(c: &mut Cpu, engine: u32, index: u32) -> R<u32> {
    let proc = call_get_process(c, engine, index)?;
    if proc == 0 {
        Ok(0)
    } else {
        Ok(read_request(c, proc, |p| p.player))
    }
}

/// `ScriptProcess* ScriptEngine_AllocProcess(ScriptEngine* engine, int kind)` (0x282c38): the
/// first of the sixteen slots whose kind is 0 takes `kind` (a sequence slot's script id becomes
/// -1); that slot, 0 when none is free.
pub fn script_engine_alloc_process(c: &mut Cpu, engine: u32, kind: u32) -> u32 {
    for i in 0..REQUEST_COUNT {
        let slot = request_at(engine, i);
        let took = with_request(c, slot, |p| {
            if p.request_type != 0 {
                return false;
            }
            p.request_type = kind as i32;
            if kind as i32 == KIND_SEQUENCE {
                p.data = -1;
            }
            true
        });
        if took {
            return slot;
        }
    }
    0
}

/// `void ScriptEngine_ClearProcess(ScriptEngine* engine, ScriptProcess* proc)` (0x282c88): a
/// free slot: key -1, everything else 0 (the slot's index stays).
pub fn script_engine_clear_process(c: &mut Cpu, _engine: u32, proc: u32) {
    with_request(c, proc, |p| {
        p.user_data = 0;
        p.loading_script_index = -1;
        p.player = 0;
        p.state = 0;
        p.request_type = 0;
        p.purge_after_play = 0;
        p.load_pending = 0;
        p.play_speed_request = f32::from_bits(0);
    });
}

/// `ScriptProcess* ScriptEngine_GetProcess(ScriptEngine* engine, int index)` (0x282cb0): the
/// request `index`, 0 when its type is 0. The index is not range checked (the product wraps):
/// past the table the type word is whatever lies there, read through a window (it may belong to
/// another typed part of the engine).
pub fn script_engine_get_process(c: &mut Cpu, engine: u32, index: u32) -> u32 {
    let proc = engine.wrapping_add(process_offset(index));
    let kind = if index < REQUEST_COUNT {
        read_request(c, proc, |p| p.request_type as u32)
    } else {
        let at = proc.wrapping_add(REQUEST_TYPE);
        c.peek_span(at, 4, |c| rd32(c, at))
    };
    if kind == 0 { 0 } else { proc }
}

/// `cTransitionMan* cTransitionMan_ScriptObjCtor(cTransitionMan* this)` (0x282cd0): the script
/// object base (handle 2), then the transition vtable, no timer (-1), kind 9, everything else 0.
pub fn c_transition_man_script_obj_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_script_obj_ctor(c, this, 2)?;
    wr32(c, this.wrapping_add(O_VTABLE), TRANSITION_VTABLE);
    wr32(c, this.wrapping_add(T_TIMER), 0xffff_ffff);
    wr32(c, this.wrapping_add(T_KIND), TRANSITION_KIND);
    wr32(c, this.wrapping_add(T_OWNER), 0);
    wr32(c, this.wrapping_add(T_ACC), 0);
    wr32(c, this.wrapping_add(T_TERM_A), 0);
    wr32(c, this.wrapping_add(T_TERM_B), 0);
    wr32(c, this.wrapping_add(T_TERM_C), 0);
    wr32(c, this.wrapping_add(T_SPARE), 0);
    Ok(this)
}

/// `void cTransitionMan_ScriptAdvanceTimer(cTransitionMan* this, float dt)` (0x282d30): with a
/// timer (id >= 0), the accumulator takes `dt * scale`; when `a + b + c - bias` is at most the
/// new accumulator the transition is stopped (mode 9, all float arguments 0).
///
/// PS2 float rules (`FpuF32`, the old body's operation order): the result reaches RAM and a
/// branch. `a3` is the caller's in the old body; `StopTransition` overwrites it.
pub fn c_transition_man_script_advance_timer(c: &mut Cpu, this: u32, dt: FpuF32) -> R<()> {
    let timer = rd32(c, this.wrapping_add(T_TIMER));
    if (timer as i32) < 0 {
        return Ok(());
    }
    let b = FpuF32(rd32(c, this.wrapping_add(T_TERM_B)));
    let a = FpuF32(rd32(c, this.wrapping_add(T_TERM_A)));
    let scale_at = gp_minus(c, GP_TRANSITION_SCALE);
    let scale = FpuF32(rd32(c, scale_at));
    let sum = a + b;
    let cc = FpuF32(rd32(c, this.wrapping_add(T_TERM_C)));
    let step = dt * scale;
    let acc = FpuF32(rd32(c, this.wrapping_add(T_ACC)));
    let bias_at = gp_minus(c, GP_TRANSITION_BIAS);
    let bias = FpuF32(rd32(c, bias_at));
    let sum = sum + cc;
    let acc = acc + step;
    let sum = sum - bias;
    let stop = sum.le(acc);
    wr32(c, this.wrapping_add(T_ACC), acc.0);
    if stop {
        for f in 12..16 {
            c.f[f] = 0;
        }
        call_stop_transition(c, this, timer, STOP_MODE)?;
    }
    Ok(())
}

/// `bool ScriptObjCam_HasBinding(ScriptObjCam* cam, int id)` (0x282ef0): the camera's binding id
/// (`+0x14`) is `id`.
pub fn script_obj_cam_has_binding(c: &mut Cpu, cam: u32, id: u32) -> bool {
    rd32(c, cam.wrapping_add(CAM_BINDING_ID)) == id
}

/// The binding of an object (`+0x10`) gets virtual slot `slot` of its vtable (`+0xc`), called with
/// the binding itself as the argument.
fn call_binding_slot(c: &mut Cpu, this: u32, slot: u32) -> R<()> {
    let binding = rd32(c, this.wrapping_add(T_BINDING));
    gvcall(c, binding, B_VTABLE, slot, &[binding])?;
    Ok(())
}

/// `void cTransitionMan_ScriptPause(cTransitionMan* this)` (0x282f00): the binding's pause slot
/// (vtable offset `0x10`).
pub fn c_transition_man_script_pause(c: &mut Cpu, this: u32) -> R<()> {
    call_binding_slot(c, this, SLOT_BINDING_PAUSE)
}

/// `void cTransitionMan_ScriptResume(cTransitionMan* this)` (0x282f30): the binding's resume slot
/// (vtable offset `0x18`).
pub fn c_transition_man_script_resume(c: &mut Cpu, this: u32) -> R<()> {
    call_binding_slot(c, this, SLOT_BINDING_RESUME)
}

/// `void ScriptBinding_ClearListener(ScriptBinding* self)` (0x282f90): detach the listener from
/// the bound channel, if there is one.
pub fn script_binding_clear_listener(c: &mut Cpu, this: u32) -> R<()> {
    let channel = rd32(c, this.wrapping_add(B_CHANNEL));
    if channel != 0 {
        ssx3_game_replay::replaycache::call_channel_set_listener(c, channel, 0)?;
    }
    Ok(())
}

/// `void ScriptBinding_Bind(ScriptBinding* self, cScriptPlayerEntity* entity)` (0x282fb8,
/// `cScriptEntity::OnInSeqLock`): remember the entity and mark the binding used in the engine
/// under the id of the entity's owner player. `GetInstance` still has `self`/`entity` in
/// `a0`/`a1`.
pub fn script_binding_bind(c: &mut Cpu, this: u32, channel: u32) -> R<()> {
    wr32(c, this.wrapping_add(B_CHANNEL), channel);
    let engine = crate::ssxscriptengine_4::call_get_instance(c)?;
    let owner = read_script_player_entity(c, channel, |e| e.owner);
    let state = read_player(c, owner, |p| p.id as u32);
    crate::ssxscriptengine_4::call_activate_binding(c, engine, this, state)?;
    Ok(())
}

/// `void ScriptBinding_Unbind(ScriptBinding* binding)` (0x283000): deactivate in the engine, no
/// channel.
pub fn script_binding_unbind(c: &mut Cpu, this: u32) -> R<()> {
    let engine = crate::ssxscriptengine_4::call_get_instance(c)?;
    crate::ssxscriptengine_4::call_deactivate_binding(c, engine, this)?;
    wr32(c, this.wrapping_add(B_CHANNEL), 0);
    Ok(())
}

/// The owner player of the binding's InSeq entity goes to `f`, when the binding has an entity.
fn channel_instance_call(c: &mut Cpu, this: u32, f: u32) -> R<()> {
    let channel = rd32(c, this.wrapping_add(B_CHANNEL));
    if channel != 0 {
        let instance = read_script_player_entity(c, channel, |e| e.owner);
        gcall(c, f, [instance])?;
    }
    Ok(())
}

/// `void ScriptBinding_PauseSeq(ScriptBinding* self)` (0x283038): pause the channel's sequence
/// instance.
pub fn script_binding_pause_seq(c: &mut Cpu, this: u32) -> R<()> {
    channel_instance_call(c, this, IN_SEQ_INSTANCE_PAUSE)
}

/// `void ScriptBinding_ResumeSeq(ScriptBinding* self)` (0x283060): resume it.
pub fn script_binding_resume_seq(c: &mut Cpu, this: u32) -> R<()> {
    channel_instance_call(c, this, IN_SEQ_INSTANCE_RESUME)
}

/// `ScriptCamBinding* ScriptCamBinding_ctor(ScriptCamBinding* self)` (0x283088): the base
/// constructor, then camera slot 9, the camera vtable and no owner.
pub fn script_cam_binding_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    call_binding_ctor(c, this)?;
    wr32(c, this.wrapping_add(B_CAM_SLOT), 9);
    wr32(c, this, CAM_BINDING_VTABLE);
    wr32(c, this.wrapping_add(B_CAM_OWNER), 0);
    Ok(this)
}

/// `void ScriptCamBinding_Bind(ScriptCamBinding* self, Channel* ch)` (0x2830c8): bind, then the
/// camera slot is a signed byte of the parameter record for the channel's id (0 manual, 1
/// target, 2 subject at `+0x21`; 3 algorithmic at `+0x1c`); another id leaves the slot alone.
pub fn script_cam_binding_bind(c: &mut Cpu, this: u32, channel: u32) -> R<()> {
    call_binding_bind(c, this, channel)?;
    let id = ssx3_game_replay::replaycache::call_in_seq_channel_get_id(c, channel)? as i32;
    let (getter, byte) = match id {
        0 => (CAM_MANUAL_PARAMS, CAM_PARAM_BYTE),
        1 => (CAM_TARGET_PARAMS, CAM_PARAM_BYTE),
        2 => (CAM_SUBJECT_PARAMS, CAM_PARAM_BYTE),
        3 => (CAM_ALGORITHMIC_PARAMS, CAM_PARAM_BYTE_ALGORITHMIC),
        _ => return Ok(()),
    };
    let params = gcall(c, getter, [channel])?;
    let v = c.lb(params.wrapping_add(byte)) as i8 as i32 as u32;
    wr32(c, this.wrapping_add(B_CAM_SLOT), v);
    Ok(())
}

/// `bool ScriptCamBinding_AcceptCommand(ScriptCamBinding* b, cScriptPlayerEntity* entity, int
/// type)` (0x2831b0, `cScriptEntityCamera::IsMatchingEntity`): for a camera type (`type < 4`),
/// whether the setup info the engine has for the entity's owner player is for the camera
/// manager's view. `a2` is 1 (the comparison result) for the lookup.
pub fn script_cam_binding_accept_command(c: &mut Cpu, this: u32, cmd: u32, n: u32) -> R<u32> {
    if (n as i32) >= 4 {
        return Ok(0);
    }
    let engine = script_engine(c);
    let key = read_script_player_entity(c, cmd, |e| e.owner);
    let script = crate::ssxscriptengine_7::call_get_instance_script(c, engine, key)?;
    let owner = rd32(c, this.wrapping_add(B_CAM_OWNER));
    let script_owner = rd32(c, script.wrapping_add(SCRIPT_OWNER));
    let owner_key = read_cam_mgr(c, owner, |m| m.view_index as u32);
    Ok((script_owner == owner_key) as u32)
}

/// `ScriptObj* ScriptObj_ctor(ScriptObj* obj, int handle)` (0x283200): the handle, the object
/// vtable, no registration (-1), no references.
pub fn script_obj_ctor(c: &mut Cpu, obj: u32, handle: u32) -> u32 {
    wr32(c, obj.wrapping_add(O_HANDLE), handle);
    wr32(c, obj.wrapping_add(O_VTABLE), SCRIPT_OBJ_VTABLE);
    wr32(c, obj.wrapping_add(O_ID), 0xffff_ffff);
    wr32(c, obj.wrapping_add(O_REFS), 0);
    obj
}

/// `void ScriptObj_dtor(ScriptObj* this, int flags)` (0x283228): the object vtable; a registered
/// object (id not -1 or 0) is unregistered (`a1` is still `flags`) and its id reset to -1; bit 0
/// of `flags` deletes the object.
pub fn script_obj_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(O_VTABLE), SCRIPT_OBJ_VTABLE);
    let id = rd32(c, this.wrapping_add(O_ID));
    if id.wrapping_add(1) >= 2 {
        ssx3_game_visualfx::boardwakefx::call_script_obj_unregister(c, this)?;
        wr32(c, this.wrapping_add(O_ID), 0xffff_ffff);
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void ScriptObj_Register(ScriptObj* self)` (0x283298): the engine's listener (vtable slot 2,
/// `{ i16 delta; i16; u32 fn }`, with `a2` holding `fn`) registers the object; the id it answers
/// is stored at `+4`.
pub fn script_obj_register(c: &mut Cpu, this: u32) -> R<()> {
    let engine = crate::ssxscriptengine_4::call_get_instance(c)?;
    let vt = rd32(c, engine.wrapping_add(LISTENER));
    let at = vt.wrapping_add(SLOT_REGISTER_OBJ * 8);
    let delta = c.lh(at) as i16 as i32 as u32;
    let f = rd32(c, at.wrapping_add(4));
    let id = gcall(c, f, [engine.wrapping_add(delta), this, f])?;
    wr32(c, this.wrapping_add(O_ID), id);
    Ok(())
}

// --- Adapters, list 2. --------------------------------------------------------------------------

fn a_get_process_in_seq(c: &mut Cpu) {
    adapt(c, e_get_process_in_seq)
}

fn e_get_process_in_seq(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_process_in_seq(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_alloc_process(c: &mut Cpu) {
    adapt(c, e_alloc_process)
}

fn e_alloc_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_alloc_process(c, a.w(0), a.w(1))))
}

fn a_clear_process(c: &mut Cpu) {
    adapt(c, e_clear_process)
}

fn e_clear_process(c: &mut Cpu, a: &Args) -> Done {
    script_engine_clear_process(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_get_process(c: &mut Cpu) {
    adapt(c, e_get_process)
}

fn e_get_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_process(c, a.w(0), a.w(1))))
}

fn a_transition_script_obj_ctor(c: &mut Cpu) {
    adapt(c, e_transition_script_obj_ctor)
}

fn e_transition_script_obj_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_transition_man_script_obj_ctor(c, a.w(0))?))
}

fn a_transition_advance_timer(c: &mut Cpu) {
    adapt(c, e_transition_advance_timer)
}

fn e_transition_advance_timer(c: &mut Cpu, a: &Args) -> Done {
    let dt = a.f(0);
    c_transition_man_script_advance_timer(c, a.w(0), dt)?;
    Ok(Out::VOID)
}

fn a_cam_has_binding(c: &mut Cpu) {
    adapt(c, e_cam_has_binding)
}

fn e_cam_has_binding(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        script_obj_cam_has_binding(c, a.w(0), a.w(1)) as u32
    ))
}

fn a_transition_script_pause(c: &mut Cpu) {
    adapt(c, e_transition_script_pause)
}

fn e_transition_script_pause(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_script_pause(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_transition_script_resume(c: &mut Cpu) {
    adapt(c, e_transition_script_resume)
}

fn e_transition_script_resume(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_script_resume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_binding_clear_listener(c: &mut Cpu) {
    adapt(c, e_binding_clear_listener)
}

fn e_binding_clear_listener(c: &mut Cpu, a: &Args) -> Done {
    script_binding_clear_listener(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_binding_bind(c: &mut Cpu) {
    adapt(c, e_binding_bind)
}

fn e_binding_bind(c: &mut Cpu, a: &Args) -> Done {
    script_binding_bind(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_binding_unbind(c: &mut Cpu) {
    adapt(c, e_binding_unbind)
}

fn e_binding_unbind(c: &mut Cpu, a: &Args) -> Done {
    script_binding_unbind(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_binding_pause_seq(c: &mut Cpu) {
    adapt(c, e_binding_pause_seq)
}

fn e_binding_pause_seq(c: &mut Cpu, a: &Args) -> Done {
    script_binding_pause_seq(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_binding_resume_seq(c: &mut Cpu) {
    adapt(c, e_binding_resume_seq)
}

fn e_binding_resume_seq(c: &mut Cpu, a: &Args) -> Done {
    script_binding_resume_seq(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_cam_binding_ctor(c: &mut Cpu) {
    adapt(c, e_cam_binding_ctor)
}

fn e_cam_binding_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_binding_ctor(c, a.w(0))?))
}

fn a_cam_binding_bind(c: &mut Cpu) {
    adapt(c, e_cam_binding_bind)
}

fn e_cam_binding_bind(c: &mut Cpu, a: &Args) -> Done {
    script_cam_binding_bind(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_binding_accept_command(c: &mut Cpu) {
    adapt(c, e_cam_binding_accept_command)
}

fn e_cam_binding_accept_command(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_binding_accept_command(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_script_obj_ctor(c: &mut Cpu) {
    adapt(c, e_script_obj_ctor)
}

fn e_script_obj_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_ctor(c, a.w(0), a.w(1))))
}

fn a_script_obj_dtor(c: &mut Cpu) {
    adapt(c, e_script_obj_dtor)
}

fn e_script_obj_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_obj_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_script_obj_register(c: &mut Cpu) {
    adapt(c, e_script_obj_register)
}

fn e_script_obj_register(c: &mut Cpu, a: &Args) -> Done {
    script_obj_register(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List 3: the process table's housekeeping, the transition start, the binding basics. -------

/// `InSeq_ctor(mem, buffer, size, a, player_slot)` (the fifth argument in `t0`).
const IN_SEQ_CTOR: u32 = 0x0027_2788;
/// `InSeq_dtor(player, mode)`.
#[cfg(test)]
const IN_SEQ_DTOR: u32 = 0x0027_28d0;
/// `InSeq_UpdateAll(player)`.
#[cfg(test)]
const IN_SEQ_UPDATE_ALL: u32 = 0x0027_28f8;
/// `InSeq_FreeSequence(player, handle)`.
#[cfg(test)]
const IN_SEQ_FREE_SEQUENCE: u32 = 0x0027_29a8;
/// `InSeq_PauseAll(player)`.
#[cfg(test)]
const IN_SEQ_PAUSE_ALL: u32 = 0x0027_2bf8;
/// `operator_new_named(size, name, 0, 0)`.
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `EA_MemAllocNamed(size, name, 0, 0)`.
#[cfg(test)]
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `EA_MemFree(ptr)`.
#[cfg(test)]
const MEM_FREE: u32 = 0x0031_7e98;
/// `ScriptEngine_StopAllProcessSeqs(engine)`.
#[cfg(test)]
const STOP_ALL_PROCESS_SEQS: u32 = 0x0028_2390;
/// `ScriptEngine_KillAllProcesses(engine)`.
#[cfg(test)]
const KILL_ALL_PROCESSES: u32 = 0x0028_23f0;
/// `ScriptEngine_RemoveAllScriptObjs(engine)`.
#[cfg(test)]
const REMOVE_ALL_SCRIPT_OBJS: u32 = 0x0027_d050;
/// `ScriptEngine_ResetProcessTable(engine)`.
#[cfg(test)]
const RESET_PROCESS_TABLE: u32 = 0x0028_28b8;
/// `cTransitionMan_StartTransition(this, timer, mode, spare, f12..f15)`.
#[cfg(test)]
const START_TRANSITION: u32 = 0x0028_2dd0;
/// `ScriptBinding_Unbind(binding)`.
#[cfg(test)]
const SCRIPT_BINDING_UNBIND: u32 = 0x0028_3000;
/// `ScriptBinding_PauseSeq(binding)`.
const SCRIPT_BINDING_PAUSE_SEQ: u32 = 0x0028_3038;
/// `ScriptBinding_ResumeSeq(binding)`.
const SCRIPT_BINDING_RESUME_SEQ: u32 = 0x0028_3060;

/// The allocation names the database setup passes (the game's `.rodata` strings).
const NAME_SEQ_BUFFER: u32 = 0x0048_1f48;
const NAME_SCRIPT_TABLE: u32 = 0x0048_1f58;
const NAME_SEQ_PLAYER: u32 = 0x004a_34f0;
/// The size of the sequence player object.
const SEQ_PLAYER_SIZE: u32 = 0x20;
/// `InSeq_dtor`'s mode that also frees the object.
const SEQ_DTOR_FREE: u32 = 3;

/// The listener's slots the kill path uses: release a script's table entry (8), the entry's last
/// user went (9) and the process was killed (12).
const SLOT_ENTRY_RELEASE: u32 = 8;
const SLOT_ENTRY_UNUSED: u32 = 9;
const SLOT_PROCESS_KILLED: u32 = 12;
/// `KillProcess` always answers 6.
const KILL_RESULT: u32 = 6;

/// A script object's vtable slots (`+0xc`): the number of bindings (6) and binding `i` (7).
const SLOT_OBJ_BINDING_COUNT: u32 = 6;
const SLOT_OBJ_BINDING_AT: u32 = 7;
/// A transition's vtable slots: begin the new transition (4), stop the current one (5).
const SLOT_TRANSITION_BEGIN: u32 = 4;
const SLOT_TRANSITION_STOP: u32 = 5;
/// The transition scale the start multiplies the terms with, and the lowest play rate (below
/// `gp`).
const GP_TRANSITION_START_SCALE: u32 = 0x4778;
const GP_RATE_MIN: u32 = 0x4784;

/// A binding's id (`+0x4`), and its vtable (`ScriptBinding_ctor`).
const B_ID: u32 = 0x4;
const SCRIPT_BINDING_VTABLE: u32 = 0x0048_2418;
/// The camera binding's slot once unbound.
const CAM_SLOT_UNBOUND: u32 = 9;

/// `void ScriptObj_Pause/Resume`: `f` (a binding's pause or resume) for each of the object's
/// bindings (vtable slot 6 counts them, slot 7 gives binding `i`); `a1` is still `i` for `f`.
fn each_binding(c: &mut Cpu, this: u32, f: u32) -> R<()> {
    let count = gvcall(c, this, O_VTABLE, SLOT_OBJ_BINDING_COUNT, &[])? as i32;
    if count <= 0 {
        return Ok(());
    }
    for i in 0..count as u32 {
        let binding = gvcall(c, this, O_VTABLE, SLOT_OBJ_BINDING_AT, &[i])?;
        gcall(c, f, [binding, i])?;
    }
    Ok(())
}

/// `void ScriptObj_Pause(ScriptObj* this)` (0x283320): pause the sequence of every binding.
pub fn script_obj_pause(c: &mut Cpu, this: u32) -> R<()> {
    each_binding(c, this, SCRIPT_BINDING_PAUSE_SEQ)
}

/// `void ScriptObj_Resume(ScriptObj* this)` (0x2833a8): resume the sequence of every binding.
pub fn script_obj_resume(c: &mut Cpu, this: u32) -> R<()> {
    each_binding(c, this, SCRIPT_BINDING_RESUME_SEQ)
}

/// `int ScriptObj_Activate(ScriptObj* obj)` (0x283430): one more reference; the new count.
pub fn script_obj_activate(c: &mut Cpu, obj: u32) -> u32 {
    let refs = rd32(c, obj.wrapping_add(O_REFS)).wrapping_add(1);
    wr32(c, obj.wrapping_add(O_REFS), refs);
    refs
}

/// `int ScriptObj_Deactivate(ScriptObj* obj)` (0x283440): one reference less; the new count.
pub fn script_obj_deactivate(c: &mut Cpu, obj: u32) -> u32 {
    let refs = rd32(c, obj.wrapping_add(O_REFS)).wrapping_sub(1);
    wr32(c, obj.wrapping_add(O_REFS), refs);
    refs
}

/// `void ScriptEngine_UpdateProcesses(ScriptEngine* engine)` (0x2820b0): update the sequence
/// player, then launch each pending (state 1) sequence process (kind 1) of the sixteen slots.
pub fn script_engine_update_processes(c: &mut Cpu, engine: u32) -> R<()> {
    let player = seq_player(c, engine);
    ssx3_game_replay::replaycache::call_update_all(c, player)?;
    for i in 0..REQUEST_COUNT {
        let slot = request_at(engine, i);
        let (kind, state) = read_request(c, slot, |p| (p.request_type, p.state));
        if kind == KIND_SEQUENCE && state == STATE_PENDING {
            call_launch_pending_process(c, engine, slot)?;
        }
    }
    Ok(())
}

/// `int ScriptEngine_GetSeqProcessId(void* unused, cScriptPlayerMain* seq)` (0x282be0): the
/// handle of the player's request (its user data).
pub fn script_engine_get_seq_process_id(c: &mut Cpu, seq: u32) -> u32 {
    let process = read_player(c, seq, |p| p.user_data);
    read_request(c, process, |p| p.request_handle as u32)
}

/// `void* ScriptEngine_GetSeqProcessScript(void* unused, cScriptPlayerMain* seq)` (0x282bb0):
/// the user data of the player's request.
pub fn script_engine_get_seq_process_script(c: &mut Cpu, seq: u32) -> u32 {
    let owner = read_player(c, seq, |p| p.user_data);
    read_request(c, owner, |p| p.user_data)
}

/// `void* ScriptEngine_GetSeqInstance(ScriptEngine* engine, int index)` (0x282c18):
/// `InSeq_GetInstance` of the engine's sequence player and the same index (the old body leaves
/// it in `a1` at the `jal` at 0x282c20).
pub fn script_engine_get_seq_instance(c: &mut Cpu, engine: u32, index: u32) -> R<u32> {
    let player = seq_player(c, engine);
    call_in_seq_get_instance(c, player, index)
}

/// `int ScriptEngine_KillProcess(ScriptEngine* engine, int id)` (0x282540): tear process `id`
/// down (always answers 6; a missing or free process is left alone). The speed halfword goes;
/// by state: a pending process releases its table entry through the listener when no script
/// data is set (slot 8), a running or paused one stops its sequence; then the listener hears of
/// the kill (slot 12 with the user word), the sequence instance is detached and freed, the
/// table entry's use count drops (slot 9 when it reaches zero), and the slot is marked dead and
/// cleared.
///
/// `a2` is the user word from the kill notification on (the old body never sets it again):
/// `SetUserData`, `FreeSequence`, the entry-unused call and `ClearProcess` all see it.
pub fn script_engine_kill_process(c: &mut Cpu, engine: u32, id: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(KILL_RESULT);
    }
    let Some((state, key)) = with_request(c, proc, |p| {
        if p.request_type == 0 {
            return None;
        }
        p.purge_after_play = 0;
        Some((p.state, p.loading_script_index as u32))
    }) else {
        return Ok(KILL_RESULT);
    };
    match state {
        STATE_PENDING => {
            let entry = script_entry(c, engine, key);
            if rd32(c, entry) == 0 {
                gvcall(c, engine, LISTENER, SLOT_ENTRY_RELEASE, &[key])?;
            }
        }
        STATE_RUNNING..=STATE_PAUSED => {
            call_stop_process_seq(c, engine, id)?;
        }
        _ => {}
    }
    let user = read_request(c, proc, |p| p.user_data);
    gvcall(c, engine, LISTENER, SLOT_PROCESS_KILLED, &[id, user])?;
    let instance = read_request(c, proc, |p| p.player);
    if instance != 0 {
        ssx3_game_replay::replaycache_6::call_instance_set_user_data(c, instance, 0)?;
        let instance = read_request(c, proc, |p| p.player);
        let player = seq_player(c, engine);
        let handle = read_player(c, instance, |p| p.id as u32);
        ssx3_game_replay::replaycache::call_free_sequence(c, player, handle)?;
    }
    let index = read_request(c, proc, |p| p.data);
    if index >= 0 {
        let entry = script_entry(c, engine, index as u32);
        let uses = rd16(c, entry.wrapping_add(ENTRY_USES)).wrapping_sub(1);
        wr16(c, entry.wrapping_add(ENTRY_USES), uses);
        if uses & 0xffff == 0 {
            gvcall(
                c,
                engine,
                LISTENER,
                SLOT_ENTRY_UNUSED,
                &[index as u32, user],
            )?;
        }
    }
    with_request(c, proc, |p| p.state = STATE_DEAD);
    call_clear_process(c, engine, proc)?;
    Ok(KILL_RESULT)
}

/// `void cTransitionMan_StartTransition(cTransitionMan* this, int timer, int mode, int spare,
/// float limit, float p0, float p1, float p2)` (0x282dd0); `limit`, `p0`, `p1`, `p2` come in
/// f12..f15. A transition that is not idle (kind 9) is stopped first (vtable slot 5, with the
/// current timer, `mode` and `spare` as they are). Then either the transition is reset to idle
/// (kind 9, no timer, nothing else) when `mode` is 9 or `p1 + p2 + p0 <= limit`, or it takes the
/// mode, the spare word and the timer, its three terms are the parameters times the transition
/// scale (`p1`, `p2`, `p0` at `+0x1c`, `+0x20`, `+0x24`), the accumulator is cleared, and the
/// begin slot (4) is told with `timer`, `mode`, `spare`.
///
/// PS2 float rules (`FpuF32`, the old body's operation order): the terms reach RAM.
pub fn c_transition_man_start_transition(
    c: &mut Cpu,
    this: u32,
    timer: u32,
    mode: u32,
    spare: u32,
    limit: FpuF32,
    p0: FpuF32,
    p1: FpuF32,
    p2: FpuF32,
) -> R<()> {
    if rd32(c, this.wrapping_add(T_KIND)) != TRANSITION_KIND {
        let current = rd32(c, this.wrapping_add(T_TIMER));
        gvcall(
            c,
            this,
            O_VTABLE,
            SLOT_TRANSITION_STOP,
            &[current, mode, spare],
        )?;
    }
    let idle = mode == TRANSITION_KIND || {
        let sum = (p1 + p2) + p0;
        sum.le(limit)
    };
    if idle {
        wr32(c, this.wrapping_add(T_KIND), TRANSITION_KIND);
        wr32(c, this.wrapping_add(T_TIMER), 0xffff_ffff);
        wr32(c, this.wrapping_add(T_ACC), 0);
        wr32(c, this.wrapping_add(T_TERM_A), 0);
        wr32(c, this.wrapping_add(T_TERM_B), 0);
        wr32(c, this.wrapping_add(T_TERM_C), 0);
        return Ok(());
    }
    let scale_at = gp_minus(c, GP_TRANSITION_START_SCALE);
    let scale = FpuF32(rd32(c, scale_at));
    wr32(c, this.wrapping_add(T_KIND), mode);
    wr32(c, this.wrapping_add(T_SPARE), spare);
    wr32(c, this.wrapping_add(T_ACC), 0);
    wr32(c, this.wrapping_add(T_TIMER), timer);
    wr32(c, this.wrapping_add(T_TERM_C), (p0 * scale).0);
    wr32(c, this.wrapping_add(T_TERM_A), (p1 * scale).0);
    wr32(c, this.wrapping_add(T_TERM_B), (p2 * scale).0);
    gvcall(
        c,
        this,
        O_VTABLE,
        SLOT_TRANSITION_BEGIN,
        &[timer, mode, spare],
    )?;
    Ok(())
}

/// `ScriptBinding* ScriptBinding_ctor(ScriptBinding* self)` (0x282f60): the binding vtable, id
/// -1, no channel; returns `self`.
pub fn script_binding_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(B_ID), 0xffff_ffff);
    wr32(c, this, SCRIPT_BINDING_VTABLE);
    wr32(c, this.wrapping_add(B_CHANNEL), 0);
    this
}

/// `void ScriptEngine_CreateScriptDatabase(ScriptEngine* this, int count, int a, int size)`
/// (0x281f30): allocate the sequence buffer (`size` bytes, `+0x2bc`), the sequence player
/// (constructed over the buffer with `size`, `a` and the address of `+0x2ac`; `+0x2b8`) and the
/// registration table (`count` 8-byte entries, `+0x2b0`, `+0x2b4`), and clear the entries.
///
/// `t0` (the player constructor's fifth argument) stays set for the table's allocation, as in
/// the old body.
pub fn script_engine_create_script_database(
    c: &mut Cpu,
    this: u32,
    count: u32,
    a: u32,
    size: u32,
) -> R<()> {
    let buffer =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_SEQ_BUFFER, 0, 0)?;
    with_script_engine(c, this, |e| e.in_seq_heap = buffer);
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        SEQ_PLAYER_SIZE,
        NAME_SEQ_PLAYER,
        0,
        0,
    )?;
    // The fifth argument (`t0`): the engine's comm interface.
    c.g[T0][0] = ssx3_ee_rt::cpu::sx(this.wrapping_add(ScriptEngine::COMM));
    let player = gcall(c, IN_SEQ_CTOR, [mem, buffer, size, a])?;
    with_script_engine(c, this, |e| {
        e.script_database_size = count as i32;
        e.in_seq = player;
    });
    let table =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, count << 3, NAME_SCRIPT_TABLE, 0, 0)?;
    with_script_engine(c, this, |e| e.script_database = table);
    for i in 0..(count as i32).max(0) as u32 {
        wr32(c, table.wrapping_add(i << 3), 0);
        wr16(c, table.wrapping_add(i << 3).wrapping_add(ENTRY_USES), 0);
    }
    Ok(())
}

/// `void ScriptEngine_DestroyScriptDatabase(ScriptEngine* this)` (0x282020): with a table
/// loaded, stop every process's sequence, kill every process, remove the script objects, free
/// the table, destroy the sequence player (`InSeq_dtor(player, 3)`), free its buffer and reset
/// the process table.
///
/// `a1` stays 3 after the destructor call (the buffer's free and the reset see it).
pub fn script_engine_destroy_script_database(c: &mut Cpu, this: u32) -> R<()> {
    if read_script_engine(c, this, |e| e.script_database) == 0 {
        return Ok(());
    }
    call_stop_all_process_seqs(c, this)?;
    call_kill_all_processes(c, this)?;
    call_remove_all_script_objs(c, this)?;
    let table = read_script_engine(c, this, |e| e.script_database);
    if table != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, table)?;
    }
    let player = with_script_engine(c, this, |e| {
        e.script_database = 0;
        e.script_database_size = 0;
        e.in_seq
    });
    let mut _a1 = 0;
    if player != 0 {
        ssx3_game_replay::replaycache::call_in_seq_dtor(c, player, SEQ_DTOR_FREE)?;
        _a1 = SEQ_DTOR_FREE;
    }
    let buffer = with_script_engine(c, this, |e| {
        e.in_seq = 0;
        e.in_seq_heap
    });
    if buffer != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
    }
    with_script_engine(c, this, |e| e.in_seq_heap = 0);
    call_reset_process_table(c, this)?;
    Ok(())
}

/// `void cTransitionMan_ScriptSetOwner(cTransitionMan* m, int owner)` (0x282da8).
pub fn c_transition_man_script_set_owner(c: &mut Cpu, this: u32, owner: u32) {
    wr32(c, this.wrapping_add(T_OWNER), owner);
}

/// `void cTransitionMan_StopTransition(cTransitionMan* this, int timer, int mode)` (0x282db0):
/// `StartTransition(this, timer, mode, this->spare)` with the caller's float registers as they
/// are.
pub fn c_transition_man_stop_transition(c: &mut Cpu, this: u32, timer: u32, mode: u32) -> R<()> {
    let spare = rd32(c, this.wrapping_add(T_SPARE));
    call_start_transition(
        c, this, timer, mode, spare, c.f[12], c.f[13], c.f[14], c.f[15],
    )?;
    Ok(())
}

/// `bool ScriptBinding_IsBound(ScriptBinding* b)` (0x282f80): it has a channel (`+0x8`).
pub fn script_binding_is_bound(c: &mut Cpu, this: u32) -> bool {
    rd32(c, this.wrapping_add(B_CHANNEL)) != 0
}

/// `void ScriptCamBinding_Unbind(ScriptCamBinding* b)` (0x283180): `ScriptBinding_Unbind`, then
/// the camera slot (`+0xc`) is 9.
pub fn script_cam_binding_unbind(c: &mut Cpu, this: u32) -> R<()> {
    call_binding_unbind(c, this)?;
    wr32(c, this.wrapping_add(B_CAM_SLOT), CAM_SLOT_UNBOUND);
    Ok(())
}

/// `int ScriptEngine_SetProcessSpeed(ScriptEngine* engine, int id, float rate)` (0x282498): a
/// rate below the lowest play rate is refused (0). Otherwise the process takes it: stored in the
/// process while it is pending (state 1), else handed to its sequence instance; 1. 0 without a
/// process. `a1` is still `id` for the setter.
///
/// PS2 float rules (`FpuF32`): the comparison decides the result.
pub fn script_engine_set_process_speed(c: &mut Cpu, engine: u32, id: u32, rate: FpuF32) -> R<u32> {
    let min_at = gp_minus(c, GP_RATE_MIN);
    let min = FpuF32(rd32(c, min_at));
    if rate.lt(min) {
        return Ok(0);
    }
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(0);
    }
    let pending = with_request(c, proc, |p| {
        let pending = p.state == STATE_PENDING;
        if pending {
            p.play_speed_request = f32::from_bits(rate.0);
        }
        pending
    });
    if pending {
        return Ok(1);
    }
    let instance = read_request(c, proc, |p| p.player);
    ssx3_game_replay::replaycache_7::call_instance_set_speed(c, instance, rate.0)?;
    Ok(1)
}

/// `int ScriptEngine_SetProcessUserData(ScriptEngine* engine, int id, int value)` (0x282510):
/// swap the process's user word for `value`; the old word. `a2` is still `value` for
/// `GetProcess`.
pub fn script_engine_set_process_user_data(
    c: &mut Cpu,
    engine: u32,
    id: u32,
    value: u32,
) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    Ok(with_request(c, proc, |p| {
        std::mem::replace(&mut p.user_data, value)
    }))
}

/// `void ScriptEngine_PauseAllSeqs(ScriptEngine* engine)` (0x282698): pause the sequence player.
pub fn script_engine_pause_all_seqs(c: &mut Cpu, engine: u32) -> R<()> {
    let player = seq_player(c, engine);
    ssx3_game_replay::replaycache_7::call_pause_all(c, player)?;
    Ok(())
}

// --- Adapters, list 3. --------------------------------------------------------------------------

fn a_script_obj_pause(c: &mut Cpu) {
    adapt(c, e_script_obj_pause)
}

fn e_script_obj_pause(c: &mut Cpu, a: &Args) -> Done {
    script_obj_pause(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_script_obj_resume(c: &mut Cpu) {
    adapt(c, e_script_obj_resume)
}

fn e_script_obj_resume(c: &mut Cpu, a: &Args) -> Done {
    script_obj_resume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_script_obj_activate(c: &mut Cpu) {
    adapt(c, e_script_obj_activate)
}

fn e_script_obj_activate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_activate(c, a.w(0))))
}

fn a_script_obj_deactivate(c: &mut Cpu) {
    adapt(c, e_script_obj_deactivate)
}

fn e_script_obj_deactivate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_obj_deactivate(c, a.w(0))))
}

fn a_update_processes(c: &mut Cpu) {
    adapt(c, e_update_processes)
}

fn e_update_processes(c: &mut Cpu, a: &Args) -> Done {
    script_engine_update_processes(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_seq_process_id(c: &mut Cpu) {
    adapt(c, e_get_seq_process_id)
}

fn e_get_seq_process_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_seq_process_id(c, a.w(1))))
}

fn a_get_seq_process_script(c: &mut Cpu) {
    adapt(c, e_get_seq_process_script)
}

fn e_get_seq_process_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_seq_process_script(c, a.w(1))))
}

fn a_get_seq_instance(c: &mut Cpu) {
    adapt(c, e_get_seq_instance)
}

fn e_get_seq_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_seq_instance(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_kill_process(c: &mut Cpu) {
    adapt(c, e_kill_process)
}

fn e_kill_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_kill_process(c, a.w(0), a.w(1))?))
}

fn a_start_transition(c: &mut Cpu) {
    adapt(c, e_start_transition)
}

fn e_start_transition(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_start_transition(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.f(0),
        a.f(1),
        a.f(2),
        a.f(3),
    )?;
    Ok(Out::VOID)
}

fn a_binding_ctor(c: &mut Cpu) {
    adapt(c, e_binding_ctor)
}

fn e_binding_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_binding_ctor(c, a.w(0))))
}

fn a_create_script_database(c: &mut Cpu) {
    adapt(c, e_create_script_database)
}

fn e_create_script_database(c: &mut Cpu, a: &Args) -> Done {
    script_engine_create_script_database(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_destroy_script_database(c: &mut Cpu) {
    adapt(c, e_destroy_script_database)
}

fn e_destroy_script_database(c: &mut Cpu, a: &Args) -> Done {
    script_engine_destroy_script_database(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_transition_set_owner(c: &mut Cpu) {
    adapt(c, e_transition_set_owner)
}

fn e_transition_set_owner(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_script_set_owner(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_stop_transition(c: &mut Cpu) {
    adapt(c, e_stop_transition)
}

fn e_stop_transition(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_stop_transition(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_binding_is_bound(c: &mut Cpu) {
    adapt(c, e_binding_is_bound)
}

fn e_binding_is_bound(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_binding_is_bound(c, a.w(0)) as u32))
}

fn a_cam_binding_unbind(c: &mut Cpu) {
    adapt(c, e_cam_binding_unbind)
}

fn e_cam_binding_unbind(c: &mut Cpu, a: &Args) -> Done {
    script_cam_binding_unbind(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_process_speed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rate = FpuF32(c.f[12]);
    let r = script_engine_set_process_speed(c, arg(c, 0), arg(c, 1), rate);
    done(c, ra, r);
}

fn a_set_process_user_data(c: &mut Cpu) {
    adapt(c, e_set_process_user_data)
}

fn e_set_process_user_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_set_process_user_data(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_pause_all_seqs(c: &mut Cpu) {
    adapt(c, e_pause_all_seqs)
}

fn e_pause_all_seqs(c: &mut Cpu, a: &Args) -> Done {
    script_engine_pause_all_seqs(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List 4. -------------------------------------------------------------------------------------

/// `ScriptEngine_CollectFreeBindings(engine, key, out, max)` (0x27d578): how many bindings it
/// wrote to `out`.
#[cfg(test)]
const COLLECT_FREE_BINDINGS: u32 = 0x0027_d578;
/// The most bindings `FindCommandHandler` collects.
const COLLECT_MAX: u32 = 0x1e;
/// The binding's vtable slot `AcceptCommand` (`+0x28`: `{ delta, fn }`).
const BINDING_SLOT_ACCEPT: u32 = 5;

/// `void ScriptEngine_ResumeAllSeqs(ScriptEngine* engine)` (0x2826b8): resume the sequence
/// player.
pub fn script_engine_resume_all_seqs(c: &mut Cpu, engine: u32) -> R<()> {
    let player = seq_player(c, engine);
    ssx3_game_replay::replaycache_7::call_resume_all(c, player)?;
    Ok(())
}

/// `int ScriptEngine_GetProcessScriptId(ScriptEngine* engine, int id)` (0x2827f8): the script of
/// process `id`: the key of a pending process, else its id word; -1 without a process.
pub fn script_engine_get_process_script_id(c: &mut Cpu, engine: u32, id: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    if proc == 0 {
        return Ok(0xffff_ffff);
    }
    Ok(read_request(c, proc, |p| {
        if p.state == STATE_PENDING {
            p.loading_script_index as u32
        } else {
            p.data as u32
        }
    }))
}

/// `void* ScriptEngine_GetProcessUserData(ScriptEngine* engine, int id)` (0x282bc0): the user
/// word of process `id` (the old body does not test for a missing process).
pub fn script_engine_get_process_user_data(c: &mut Cpu, engine: u32, id: u32) -> R<u32> {
    let proc = call_get_process(c, engine, id)?;
    Ok(read_request(c, proc, |p| p.user_data))
}

/// `ScriptBinding* ScriptEngine_FindCommandHandler(ScriptEngine* engine, cScriptPlayerEntity*
/// obj, int cmd)` (0x282a80, `OnInSeqRequestEntityCommInterface`): collect the free bindings of
/// the id of the entity's owner player (at most 30, into a scratch buffer the callee fills) and
/// give back the first whose `AcceptCommand` (vtable slot 5, called with the entity and the type)
/// answers true; null when none does.
///
/// The old body leaves `a3 = 30` set for the virtual calls, so it is passed on.
pub fn script_engine_find_command_handler(c: &mut Cpu, engine: u32, obj: u32, cmd: u32) -> R<u32> {
    let owner = read_script_player_entity(c, obj, |e| e.owner);
    let key = read_player(c, owner, |p| p.id as u32);
    // The bindings `CollectFreeBindings` writes: guest memory, read once after the call.
    let bindings: Vec<u32> = ssx3_game_base::scratch::lend(c, 0x100, |c, buf| -> R<Vec<u32>> {
        let count =
            crate::ssxscriptengine_4::call_collect_free_bindings(c, engine, key, buf, COLLECT_MAX)?
                as i32;
        Ok((0..count.max(0) as u32)
            .map(|i| rd32(c, buf.wrapping_add(i.wrapping_mul(4))))
            .collect())
    })?;
    for binding in bindings {
        let accepted = gvcall(c, binding, 0, BINDING_SLOT_ACCEPT, &[obj, cmd, COLLECT_MAX])?;
        if accepted != 0 {
            return Ok(binding);
        }
    }
    Ok(0)
}

/// `void ScriptBinding_Apply(...)` (0x284878): the base class does nothing.
pub fn script_binding_apply() {}

/// `void ScriptBinding_Tick(...)` (0x284880): the base class does nothing.
pub fn script_binding_tick() {}

/// `bool ScriptBinding_AcceptCommand(...)` (0x284888): the base class accepts.
pub fn script_binding_accept_command() -> u32 {
    1
}

fn a_resume_all_seqs(c: &mut Cpu) {
    adapt(c, e_resume_all_seqs)
}

fn e_resume_all_seqs(c: &mut Cpu, a: &Args) -> Done {
    script_engine_resume_all_seqs(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_process_script_id(c: &mut Cpu) {
    adapt(c, e_get_process_script_id)
}

fn e_get_process_script_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_process_script_id(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_get_process_user_data(c: &mut Cpu) {
    adapt(c, e_get_process_user_data)
}

fn e_get_process_user_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_process_user_data(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_find_command_handler(c: &mut Cpu) {
    adapt(c, e_find_command_handler)
}

fn e_find_command_handler(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_find_command_handler(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_binding_apply(c: &mut Cpu) {
    script_binding_apply();
    ret(c);
}

fn a_binding_tick(c: &mut Cpu) {
    script_binding_tick();
    ret(c);
}

fn a_binding_accept_command(c: &mut Cpu) {
    adapt(c, e_binding_accept_command)
}

fn e_binding_accept_command(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, script_binding_accept_command());
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// InSeq_GetInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_in_seq_get_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00272cc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_in_seq_get_instance)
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
        let v = in_seq_get_instance(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_RemoveAllScriptObjs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_all_script_objs(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d050;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_all_script_objs)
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
        let r = script_engine_remove_all_script_objs(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_RegisterScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282150;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_script)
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
        let v = script_engine_register_script(c, x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_StopProcessSeq called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_process_seq(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_process_seq)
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
        let r = script_engine_stop_process_seq(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_StopAllProcessSeqs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_all_process_seqs(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_all_process_seqs)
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
        let r = script_engine_stop_all_process_seqs(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_KillAllProcesses called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_kill_all_processes(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002823f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_kill_all_processes)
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
        let r = script_engine_kill_all_processes(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_KillProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_kill_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_kill_process)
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
        let r = script_engine_kill_process(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ResetProcessTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_process_table(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002828b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_process_table)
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
        script_engine_reset_process_table(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_AllocProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_process)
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
        let v = script_engine_alloc_process(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ClearProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_clear_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282c88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_clear_process)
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
        script_engine_clear_process(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_process)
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
        let v = script_engine_get_process(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_ScriptSetOwner called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_set_owner(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282da8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_set_owner)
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
        c_transition_man_script_set_owner(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_StopTransition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_transition(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282db0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_transition)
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
        let r = c_transition_man_stop_transition(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObjCam_HasBinding called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_has_binding(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282ef0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_has_binding)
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
        let v = script_obj_cam_has_binding(c, x0, x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptBinding_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282f60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_binding_ctor)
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
        let v = script_binding_ctor(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptBinding_IsBound called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_is_bound(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282f80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_binding_is_bound)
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
        let v = script_binding_is_bound(c, x0);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptBinding_Bind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_bind(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_binding_bind)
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
        let r = script_binding_bind(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptBinding_Unbind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_unbind(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283000;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_binding_unbind)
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
        let r = script_binding_unbind(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObj_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_obj_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283200;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_obj_ctor)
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
        let v = script_obj_ctor(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObj_Activate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_obj_activate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283430;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_obj_activate)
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
        let v = script_obj_activate(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObj_Deactivate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_obj_deactivate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283440;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_obj_deactivate)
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
        let v = script_obj_deactivate(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_RunProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_run_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002822a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_run_process)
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
        let r = script_engine_run_process(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ResumeProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_resume_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282720;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_resume_process)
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
        let r = script_engine_resume_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetProcessState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_process_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282798;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_process_state)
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
        let r = script_engine_get_process_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_IsProcessFinished called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_process_finished(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_process_finished)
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
        let r = script_engine_is_process_finished(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetProcessInSeq called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_process_in_seq(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282bf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_process_in_seq)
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
        let r = script_engine_get_process_in_seq(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCamBinding_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_binding_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_binding_ctor)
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
        let r = script_cam_binding_ctor(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObj_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_obj_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_obj_dtor)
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
        let r = script_obj_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObj_Register called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_obj_register(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283298;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_obj_register)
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
        let r = script_obj_register(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_CreateScriptDatabase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_create_script_database(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281f30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_create_script_database)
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
        let r = script_engine_create_script_database(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_LaunchPendingProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_launch_pending_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_launch_pending_process)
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
        let r = script_engine_launch_pending_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_DestroyScriptDatabase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_destroy_script_database(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_destroy_script_database)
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
        let r = script_engine_destroy_script_database(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_UpdateProcesses called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_processes(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002820b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_processes)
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
        let r = script_engine_update_processes(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_UnregisterScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unregister_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282178;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unregister_script)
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
        let v = script_engine_unregister_script(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_StartScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_script(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002821a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_script)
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
        let r = script_engine_start_script(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_TickProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tick_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tick_process)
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
        let r = script_engine_tick_process(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_PauseProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pause_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002826d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pause_process)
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
        let r = script_engine_pause_process(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetProcessScriptId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_process_script_id(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002827f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_process_script_id)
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
        let r = script_engine_get_process_script_id(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_SeqListenerOnStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_seq_listener_on_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002829d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_seq_listener_on_start)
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
        let r = script_engine_seq_listener_on_start(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_SeqListenerOnStop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_seq_listener_on_stop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282a18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_seq_listener_on_stop)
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
        let r = script_engine_seq_listener_on_stop(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetSeqProcessScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_seq_process_script(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282bb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_seq_process_script)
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
        let v = script_engine_get_seq_process_script(c, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetSeqProcessId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_seq_process_id(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_seq_process_id)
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
        let v = script_engine_get_seq_process_id(c, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetSeqInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_seq_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282c18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_seq_instance)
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
        let r = script_engine_get_seq_instance(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptBinding_ClearListener called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_binding_clear_listener(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282f90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_binding_clear_listener)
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
        let r = script_binding_clear_listener(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_StartTransition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_transition(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
    f1: u32,
    f2: u32,
    f3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282dd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_transition)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        c.f[15] = f3;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
        [f0, f1, f2, f3],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.f[15] = f3;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_transition_man_start_transition(
            c,
            x0,
            x1,
            x2,
            x3,
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
            ssx3_game_base::ps2f::FpuF32(f3),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_ScriptAdvanceTimer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_advance_timer(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00282d30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_advance_timer)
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
        let ra = c.g[RA][0];
        let dt = ssx3_game_base::ps2f::FpuF32(f0);
        let r = c_transition_man_script_advance_timer(c, x0, dt);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0027_2cc0, a_in_seq_get_instance, "InSeq_GetInstance"),
    (
        0x0027_d050,
        a_remove_all_script_objs,
        "ScriptEngine_RemoveAllScriptObjs",
    ),
    (
        0x0028_2150,
        a_register_script,
        "ScriptEngine_RegisterScript",
    ),
    (
        0x0028_2178,
        a_unregister_script,
        "ScriptEngine_UnregisterScript",
    ),
    (0x0028_21a0, a_start_script, "ScriptEngine_StartScript"),
    (0x0028_22a0, a_run_process, "ScriptEngine_RunProcess"),
    (
        0x0028_2338,
        a_stop_process_seq,
        "ScriptEngine_StopProcessSeq",
    ),
    (
        0x0028_2390,
        a_stop_all_process_seqs,
        "ScriptEngine_StopAllProcessSeqs",
    ),
    (
        0x0028_23f0,
        a_kill_all_processes,
        "ScriptEngine_KillAllProcesses",
    ),
    (0x0028_2450, a_tick_process, "ScriptEngine_TickProcess"),
    (0x0028_26d8, a_pause_process, "ScriptEngine_PauseProcess"),
    (0x0028_2720, a_resume_process, "ScriptEngine_ResumeProcess"),
    (
        0x0028_2798,
        a_get_process_state,
        "ScriptEngine_GetProcessState",
    ),
    (
        0x0028_2838,
        a_is_process_finished,
        "ScriptEngine_IsProcessFinished",
    ),
    (
        0x0028_28b8,
        a_reset_process_table,
        "ScriptEngine_ResetProcessTable",
    ),
    (
        0x0028_2908,
        a_launch_pending_process,
        "ScriptEngine_LaunchPendingProcess",
    ),
    (
        0x0028_29d0,
        a_seq_listener_on_start,
        "ScriptEngine_SeqListenerOnStart",
    ),
    (
        0x0028_2a18,
        a_seq_listener_on_stop,
        "ScriptEngine_SeqListenerOnStop",
    ),
    (
        0x0028_2b40,
        a_seq_listener_on_create,
        "ScriptEngine_SeqListenerOnCreate",
    ),
    (
        0x0028_2b88,
        a_seq_listener_on_destroy,
        "ScriptEngine_SeqListenerOnDestroy",
    ),
    (
        0x0028_2bf0,
        a_get_process_in_seq,
        "ScriptEngine_GetProcessInSeq",
    ),
    (0x0028_2c38, a_alloc_process, "ScriptEngine_AllocProcess"),
    (0x0028_2c88, a_clear_process, "ScriptEngine_ClearProcess"),
    (0x0028_2cb0, a_get_process, "ScriptEngine_GetProcess"),
    (
        0x0028_2cd0,
        a_transition_script_obj_ctor,
        "cTransitionMan_ScriptObjCtor",
    ),
    (
        0x0028_2d30,
        a_transition_advance_timer,
        "cTransitionMan_ScriptAdvanceTimer",
    ),
    (0x0028_2ef0, a_cam_has_binding, "ScriptObjCam_HasBinding"),
    (
        0x0028_2f00,
        a_transition_script_pause,
        "cTransitionMan_ScriptPause",
    ),
    (
        0x0028_2f30,
        a_transition_script_resume,
        "cTransitionMan_ScriptResume",
    ),
    (
        0x0028_2f90,
        a_binding_clear_listener,
        "ScriptBinding_ClearListener",
    ),
    (0x0028_2fb8, a_binding_bind, "ScriptBinding_Bind"),
    (0x0028_3000, a_binding_unbind, "ScriptBinding_Unbind"),
    (0x0028_3038, a_binding_pause_seq, "ScriptBinding_PauseSeq"),
    (0x0028_3060, a_binding_resume_seq, "ScriptBinding_ResumeSeq"),
    (0x0028_3088, a_cam_binding_ctor, "ScriptCamBinding_ctor"),
    (0x0028_30c8, a_cam_binding_bind, "ScriptCamBinding_Bind"),
    (
        0x0028_31b0,
        a_cam_binding_accept_command,
        "ScriptCamBinding_AcceptCommand",
    ),
    (0x0028_3200, a_script_obj_ctor, "ScriptObj_ctor"),
    (0x0028_3228, a_script_obj_dtor, "ScriptObj_dtor"),
    (0x0028_3298, a_script_obj_register, "ScriptObj_Register"),
    (0x0028_3320, a_script_obj_pause, "ScriptObj_Pause"),
    (0x0028_33a8, a_script_obj_resume, "ScriptObj_Resume"),
    (0x0028_3430, a_script_obj_activate, "ScriptObj_Activate"),
    (0x0028_3440, a_script_obj_deactivate, "ScriptObj_Deactivate"),
    (
        0x0028_20b0,
        a_update_processes,
        "ScriptEngine_UpdateProcesses",
    ),
    (
        0x0028_2be0,
        a_get_seq_process_id,
        "ScriptEngine_GetSeqProcessId",
    ),
    (0x0028_2540, a_kill_process, "ScriptEngine_KillProcess"),
    (
        0x0028_2dd0,
        a_start_transition,
        "cTransitionMan_StartTransition",
    ),
    (0x0028_2f60, a_binding_ctor, "ScriptBinding_ctor"),
    (
        0x0028_1f30,
        a_create_script_database,
        "ScriptEngine_CreateScriptDatabase",
    ),
    (
        0x0028_2bb0,
        a_get_seq_process_script,
        "ScriptEngine_GetSeqProcessScript",
    ),
    (
        0x0028_2c18,
        a_get_seq_instance,
        "ScriptEngine_GetSeqInstance",
    ),
    (
        0x0028_2da8,
        a_transition_set_owner,
        "cTransitionMan_ScriptSetOwner",
    ),
    (
        0x0028_2db0,
        a_stop_transition,
        "cTransitionMan_StopTransition",
    ),
    (0x0028_2f80, a_binding_is_bound, "ScriptBinding_IsBound"),
    (0x0028_3180, a_cam_binding_unbind, "ScriptCamBinding_Unbind"),
    (
        0x0028_2020,
        a_destroy_script_database,
        "ScriptEngine_DestroyScriptDatabase",
    ),
    (
        0x0028_2498,
        a_set_process_speed,
        "ScriptEngine_SetProcessSpeed",
    ),
    (
        0x0028_2510,
        a_set_process_user_data,
        "ScriptEngine_SetProcessUserData",
    ),
    (0x0028_2698, a_pause_all_seqs, "ScriptEngine_PauseAllSeqs"),
    (0x0028_26b8, a_resume_all_seqs, "ScriptEngine_ResumeAllSeqs"),
    (
        0x0028_27f8,
        a_get_process_script_id,
        "ScriptEngine_GetProcessScriptId",
    ),
    (
        0x0028_2bc0,
        a_get_process_user_data,
        "ScriptEngine_GetProcessUserData",
    ),
    (
        0x0028_2a80,
        a_find_command_handler,
        "ScriptEngine_FindCommandHandler",
    ),
    (0x0028_4878, a_binding_apply, "ScriptBinding_Apply"),
    (0x0028_4880, a_binding_tick, "ScriptBinding_Tick"),
    (
        0x0028_4888,
        a_binding_accept_command,
        "ScriptBinding_AcceptCommand",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, maybe_stale, store32};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::inseq_state::{InSeq, ScriptPlayerEntity};
    use ssx3_game_base::script_engine::ScriptObjCamMgr;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fake callees (the real bodies run when it is off), their call counter,
    /// and the answers the fixture scripts: `GetProcess`, `AllocProcess`, the listener's slot
    /// calls, and the state `LaunchPendingProcess` leaves.
    const GATE: u32 = DATA + 0x5e00;
    const COUNTER: u32 = GATE + 4;
    const ANS_PROC: u32 = GATE + 8;
    const ANS_ALLOC: u32 = GATE + 0xc;
    const ANS_VCALL: u32 = GATE + 0x10;
    const ANS_STATE: u32 = GATE + 0x14;
    /// The index `InSeq_GetInstance` was asked for.
    const LOG_INDEX: u32 = GATE + 0x50;
    const MAGIC: u32 = 0x5d00_00b6;
    /// The engine, the listener's vtable, the registration table, the sequence instances (0x80
    /// apart), the callbacks' messages and records (0x40 apart), the channel and its table.
    const ENGINE: u32 = DATA + 0x1000;
    const VT: u32 = DATA + 0x2000;
    const TABLE_SCRIPTS: u32 = DATA + 0x2400;
    const INSTS: u32 = DATA + 0x2800;
    const MSGS: u32 = DATA + 0x3200;
    const CH: u32 = DATA + 0x3800;
    const CH_RECORDS: u32 = DATA + 0x3900;

    // The layouts the fixtures write, by offset. The engine: the registration table, the
    // sequence player and its heap buffer, the requests; the twenty script objects from `+0`.
    const SCRIPTS: u32 = 0x2b0;
    const SEQ_PLAYER: u32 = 0x2b8;
    const E_SEQ_BUFFER: u32 = 0x2bc;
    const PROCESSES: u32 = ScriptEngine::REQUESTS;
    const PROCESS_SIZE: u32 = ScriptRequest::SIZE;
    const OBJECT_COUNT: u32 = 20;
    // A request: player, state, script index, user data, `purge_after_play`, pending script,
    // speed, handle, type.
    const P_INSTANCE: u32 = 0x0;
    const P_STATE: u32 = 0x4;
    const P_ID: u32 = 0x8;
    const P_USER: u32 = 0xc;
    const P_SPEED_HALF: u32 = 0x10;
    const P_KEY: u32 = 0x14;
    const P_SPEED: u32 = 0x18;
    const P_INDEX: u32 = 0x1c;
    const P_KIND: u32 = 0x20;
    // A script player: its play state, `num_paused` and user data (the request).
    const I_FIELD: u32 = 0x20;
    const I_PENDING: u32 = 0x2c;
    const MSG_PAYLOAD: u32 = 0xc;
    const SEQ_PROCESS_OWNER: u32 = 0xc;
    // The InSeq's node pool, and a node's word that is its player's script data.
    const CH_TABLE: u32 = 0x14;
    const INSTANCE_USED: u32 = 0xc;
    /// An InSeq entity's owner player.
    const CH_INSTANCE: u32 = 0x8;
    /// A camera manager's `view_index`.
    const OWNER_KEY: u32 = 0xf8;
    /// The engine pointer (`gp - 0x84c`).
    const GP_ENGINE: u32 = 0x84c;
    /// An InSeq entity's owner player (`FindCommandHandler`).
    const OBJ_KEY_PTR: u32 = 0x8;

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

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 8] = [0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 100.0, -77.25];
        if r.next_u32() % 7 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 8) as usize].to_bits()
        }
    }

    /// The listener's calls answer from `ANS_VCALL` (the miss hook cannot answer zero).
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
                let mut r = fakes::machine(c, seed, 0x5d00_b600 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// Half the seeds: the engine, its sixteen requests and the sequence instances' pool nodes
    /// typed, their blocks stale (after the fixture's last raw write).
    fn stale(c: &mut Cpu, r: &mut Rng) {
        if r.next_u32() % 2 == 0 {
            return;
        }
        adopt_stale::<ScriptEngine>(c, ENGINE);
        for k in 0..16 {
            adopt_stale::<ScriptRequest>(c, slot_at(k));
            adopt_stale::<ScriptMainNode>(c, inst_at(k) - NODE_PLAYER);
        }
    }

    /// [`run`] with [`stale`] after the fixture.
    fn run_engine(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run(typed, entry, seeds, &|c, r, seed| {
            fix(c, r, seed);
            stale(c, r);
        });
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: `GetProcess` and `AllocProcess` what the fixture scripted,
    /// `LaunchPendingProcess` leaves the scripted state in its slot (`a1`), everything else a
    /// hash of the call index and the target (`InSeq_GetInstance` also logs its index).
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        if addr == IN_SEQ_GET_INSTANCE {
            let index = c.g[A1][0] as u32;
            c.bus.write32(LOG_INDEX, index);
        }
        let v0 = match addr {
            GET_PROCESS => c.bus.read32(ANS_PROC),
            ALLOC_PROCESS => c.bus.read32(ANS_ALLOC),
            LAUNCH_PENDING_PROCESS => {
                let slot = c.g[A1][0] as u32;
                let state = c.bus.read32(ANS_STATE);
                store32(c, slot + P_STATE, state);
                0
            }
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
            }
        };
    }

    gate_fakes! {
        (fk_start_seq, PV_START_SEQ, IN_SEQ_START_SEQUENCE, ssx3_ee::s07::OVERRIDE_00272938, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_play, PV_PLAY, IN_SEQ_PLAY, ssx3_ee::s07::OVERRIDE_00272AD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop, PV_STOP, IN_SEQ_STOP, ssx3_ee::s07::OVERRIDE_00272B58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_instance, PV_GET_INSTANCE, IN_SEQ_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_00272CC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_speed, PV_SET_SPEED, IN_SEQ_INSTANCE_SET_SPEED, ssx3_ee::s07::OVERRIDE_00274808, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_pause, PV_PAUSE, IN_SEQ_INSTANCE_PAUSE, ssx3_ee::s07::OVERRIDE_002749E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_resume, PV_RESUME, IN_SEQ_INSTANCE_RESUME, ssx3_ee::s07::OVERRIDE_00274A08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_update, PV_UPDATE, IN_SEQ_INSTANCE_UPDATE, ssx3_ee::s07::OVERRIDE_00274A30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_user_data, PV_USER_DATA, IN_SEQ_INSTANCE_SET_USER_DATA, ssx3_ee::s07::OVERRIDE_00274C10, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_kill, PV_KILL, KILL_PROCESS, ssx3_ee::s07::OVERRIDE_00282540, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_stop_seq, PV_STOP_SEQ, STOP_PROCESS_SEQ, ssx3_ee::s07::OVERRIDE_00282338, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_launch, PV_LAUNCH, LAUNCH_PENDING_PROCESS, ssx3_ee::s07::OVERRIDE_00282908, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_alloc, PV_ALLOC, ALLOC_PROCESS, ssx3_ee::s07::OVERRIDE_00282C38, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_clear, PV_CLEAR, CLEAR_PROCESS, ssx3_ee::s07::OVERRIDE_00282C88, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_process, PV_GET_PROCESS, GET_PROCESS, ssx3_ee::s07::OVERRIDE_00282CB0, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The process slot `k`.
    fn slot_at(k: u32) -> u32 {
        ENGINE + PROCESSES + PROCESS_SIZE * k
    }

    /// The sequence instance `k`.
    fn inst_at(k: u32) -> u32 {
        INSTS + 0x80 * k
    }

    /// The message / record `k`.
    fn msg_at(k: u32) -> u32 {
        MSGS + 0x40 * k
    }

    /// A slot or null for the scripted `GetProcess` answer.
    fn slot_or_null(r: &mut Rng, k: u32) -> u32 {
        pick(r, &[0, slot_at(k), slot_at(k), slot_at(k)])
    }

    /// The engine: every word random, then the listener (a vtable whose slots are
    /// `{ delta, FAKE }`), the registration table (data set or not, random use counts), the
    /// sequence player, and the sixteen slots (instances set or not, any state, key, speed and
    /// kind; the instances' fields drawn from the values the functions test). The fakes are armed
    /// and the scripted answers drawn: the listener's result 0, 1 or 2, the state
    /// `LaunchPendingProcess` leaves, `GetProcess` null or a slot, `AllocProcess` a slot.
    fn engine(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        for w in 0..0x150 {
            let v = r.next_u32();
            put32(c, ENGINE + 4 * w, v);
        }
        put32(c, ENGINE + LISTENER, VT);
        put32(c, ENGINE + SCRIPTS, TABLE_SCRIPTS);
        let player = r.next_u32() | 1;
        put32(c, ENGINE + SEQ_PLAYER, player);
        for s in 0..16 {
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(VT + 8 * s, delta as u16);
            put32(c, VT + 8 * s + 4, fakes::FAKE);
        }
        for e in 0..32 {
            let data = pick(r, &[0, 0x0081_0000 + 0x40 * e, 0x0081_0000 + 0x40 * e]);
            put32(c, TABLE_SCRIPTS + 8 * e, data);
            let any = r.next_u32() & 0xffff;
            let uses = pick(r, &[0, 1, 0xffff, any]);
            c.bus
                .write16(TABLE_SCRIPTS + 8 * e + ENTRY_USES, uses as u16);
        }
        for k in 0..16 {
            let s = slot_at(k);
            let inst = pick(r, &[0, inst_at(k), inst_at(k)]);
            put32(c, s + P_INSTANCE, inst);
            let state = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]);
            put32(c, s + P_STATE, state);
            let key = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, s + P_KEY, key);
            let speed = rf(r);
            put32(c, s + P_SPEED, speed);
            put32(c, s + P_INDEX, k);
            let kind = pick(r, &[0, 1, 1, 2, 3, 4, 5]);
            put32(c, s + P_KIND, kind);
            let i = inst_at(k);
            for w in 0..0x20 {
                let v = r.next_u32();
                put32(c, i + 4 * w, v);
            }
            let field = pick(r, &[0, 1, 3, 4, 5]);
            put32(c, i + I_FIELD, field);
            let pending = pick(r, &[0xffff_ffff, 0, 1, 7]);
            put32(c, i + I_PENDING, pending);
        }
        let vcall = pick(r, &[0, 1, 2]);
        put32(c, ANS_VCALL, vcall);
        let state = pick(r, &[1, 2, 3, 4, 5]);
        put32(c, ANS_STATE, state);
        let k = r.next_u32() % 16;
        let proc = slot_or_null(r, k);
        put32(c, ANS_PROC, proc);
        let k = r.next_u32() % 16;
        put32(c, ANS_ALLOC, slot_at(k));
    }

    /// Slot `k`'s state and kind forced.
    fn set_proc(c: &mut Cpu, k: u32, state: u32, kind: u32) {
        put32(c, slot_at(k) + P_STATE, state);
        put32(c, slot_at(k) + P_KIND, kind);
    }

    /// The player of sequence instance `k`, whose user data is a request of the engine or the
    /// record `j` (random words), for the callbacks.
    fn message(c: &mut Cpu, r: &mut Rng) -> u32 {
        let k = r.next_u32() % 16;
        let j = r.next_u32() % 8;
        let record = pick(r, &[slot_at(j), slot_at(j + 8), msg_at(j)]);
        if record == msg_at(j) {
            for w in 0..16 {
                let v = r.next_u32();
                put32(c, record + 4 * w, v);
            }
        }
        put32(c, inst_at(k) + MSG_PAYLOAD, record);
        inst_at(k)
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Records 0..3 and the one before the table (an index of -1); the use flag set or not.
    #[test]
    fn in_seq_get_instance_boundary() {
        store_v0!(t, a_in_seq_get_instance);
        run(t, 0x0027_2cc0, SEEDS, &|c, r, _| {
            put32(c, CH + CH_TABLE, CH_RECORDS);
            for w in 0..0x58 * 5 / 4 {
                let v = r.next_u32();
                put32(c, CH_RECORDS - 0x58 + 4 * w, v);
            }
            for i in 0..5u32 {
                let any = r.next_u32();
                let flag = pick(r, &[0, 1, any]);
                put32(c, CH_RECORDS + 0x58 * i - 0x58 + INSTANCE_USED, flag);
            }
            let index = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[CH, index]);
            if r.next_u32() % 2 == 0 {
                adopt_stale::<InSeq>(c, CH);
                for i in 0..4 {
                    adopt_stale::<ScriptMainNode>(c, CH_RECORDS + 0x58 * i);
                }
            }
        });
    }

    /// Objects set or not (random words), the listener's release slot called with each index.
    #[test]
    fn remove_all_script_objs_boundary() {
        run_engine(a_remove_all_script_objs, 0x0027_d050, SEEDS, &|c, r, _| {
            engine(c, r);
            for i in 0..OBJECT_COUNT {
                let any = r.next_u32();
                let v = pick(r, &[0, 0, any]);
                put32(c, ENGINE + 4 * i, v);
            }
            args(c, &[ENGINE]);
        });
    }

    /// A free and a taken slot, a few indices.
    #[test]
    fn register_script_boundary() {
        store_v0!(t, a_register_script);
        run_engine(t, 0x0028_2150, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 5, 19, 31]);
            let obj = r.next_u32();
            args(c, &[ENGINE, obj, index]);
        });
    }

    /// An empty and a set slot.
    #[test]
    fn unregister_script_boundary() {
        store_v0!(t, a_unregister_script);
        run_engine(t, 0x0028_2178, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = pick(r, &[0, 1, 5, 19, 31]);
            args(c, &[ENGINE, index]);
        });
    }

    /// An entry with data (the sequence path) or without: the listener accepts (1, 2) or
    /// refuses (0, the slot is cleared and -1 returned); a script argument that is never zero.
    #[test]
    fn start_script_boundary() {
        store_v0!(t, a_start_script);
        run_engine(t, 0x0028_21a0, SEEDS, &|c, r, _| {
            engine(c, r);
            let key = pick(r, &[0, 1, 2, 3, 7]);
            let data = pick(r, &[0, 0x0082_0000, 0x0082_0000]);
            put32(c, TABLE_SCRIPTS + 8 * key, data);
            let arg = r.next_u32() | 1;
            args(c, &[ENGINE, key, arg]);
        });
    }

    /// No process; a process in each state; a started sequence process (kind 1: played) and a
    /// started one of another kind; random speed halfwords and argument words.
    #[test]
    fn run_process_boundary() {
        store_v0!(t, a_run_process);
        run_engine(t, 0x0028_22a0, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let state = pick(r, &[1, 2, 2, 2, 3]);
            let kind = pick(r, &[0, 1, 1, 1, 2]);
            set_proc(c, k, state, kind);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            let (id, speed, a) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[ENGINE, id, speed, a]);
        });
    }

    /// No process; an instance of 0; an instance whose field is 0; kinds other than 1; the stop.
    #[test]
    fn stop_process_seq_boundary() {
        run_engine(a_stop_process_seq, 0x0028_2338, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let kind = pick(r, &[0, 1, 1, 1, 2]);
            set_proc(c, k, 2, kind);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// Sixteen slots, instances set or not.
    #[test]
    fn stop_all_process_seqs_boundary() {
        run_engine(a_stop_all_process_seqs, 0x0028_2390, SEEDS, &|c, r, _| {
            engine(c, r);
            args(c, &[ENGINE]);
        });
    }

    /// Sixteen slots, kinds set or not.
    #[test]
    fn kill_all_processes_boundary() {
        run_engine(a_kill_all_processes, 0x0028_23f0, SEEDS, &|c, r, _| {
            engine(c, r);
            args(c, &[ENGINE]);
        });
    }

    /// No process; a process in states 0..7 (3 and 4 are updated); a random id (kept in `a1`).
    #[test]
    fn tick_process_boundary() {
        store_v0!(t, a_tick_process);
        run_engine(t, 0x0028_2450, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let state = pick(r, &[0, 2, 3, 3, 4, 4, 5]);
            put32(c, slot_at(k) + P_STATE, state);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// Slots 0..15; the instance's pending count negative, zero or positive.
    #[test]
    fn pause_process_boundary() {
        run_engine(a_pause_process, 0x0028_26d8, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32() % 16;
            args(c, &[ENGINE, index]);
        });
    }

    /// Slots 0..15; paused or not; pending count negative, zero or positive; the instance's
    /// field 3, 4 or other (state 4 or 3).
    #[test]
    fn resume_process_boundary() {
        run_engine(a_resume_process, 0x0028_2720, SEEDS, &|c, r, _| {
            engine(c, r);
            let index = r.next_u32() % 16;
            let state = pick(r, &[5, 5, 5, 4]);
            put32(c, slot_at(index) + P_STATE, state);
            args(c, &[ENGINE, index]);
        });
    }

    /// No process; pending (launched, leaving the scripted state) and other states.
    #[test]
    fn get_process_state_boundary() {
        store_v0!(t, a_get_process_state);
        run_engine(t, 0x0028_2798, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let state = pick(r, &[0, 1, 1, 2, 3, 5]);
            put32(c, slot_at(k) + P_STATE, state);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// No process; pending (launched) and the other states; the instance's field 4 or not.
    #[test]
    fn is_process_finished_boundary() {
        store_v0!(t, a_is_process_finished);
        run_engine(t, 0x0028_2838, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let state = pick(r, &[0, 1, 1, 2, 3, 4, 4, 5, 5]);
            put32(c, slot_at(k) + P_STATE, state);
            let field = pick(r, &[0, 3, 4, 4, 5]);
            put32(c, inst_at(k) + I_FIELD, field);
            put32(c, slot_at(k) + P_INSTANCE, inst_at(k));
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// A random engine.
    #[test]
    fn reset_process_table_boundary() {
        run_engine(a_reset_process_table, 0x0028_28b8, SEEDS, &|c, r, _| {
            engine(c, r);
            args(c, &[ENGINE]);
        });
    }

    /// An entry without data (nothing happens) or with; positive, zero, negative and arbitrary
    /// speeds (the speed setter is called and the speed cleared for the positive ones).
    #[test]
    fn launch_pending_process_boundary() {
        run_engine(a_launch_pending_process, 0x0028_2908, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let key = pick(r, &[0, 1, 2, 3]);
            put32(c, slot_at(k) + P_KEY, key);
            let data = pick(r, &[0, 0x0082_0000, 0x0082_0000, 0x0082_0000]);
            put32(c, TABLE_SCRIPTS + 8 * key, data);
            let speed = rf(r);
            put32(c, slot_at(k) + P_SPEED, speed);
            args(c, &[ENGINE, slot_at(k)]);
        });
    }

    /// A message whose payload is a slot record with random listener words.
    #[test]
    fn seq_listener_on_start_boundary() {
        run_engine(a_seq_listener_on_start, 0x0028_29d0, SEEDS, &|c, r, _| {
            engine(c, r);
            let msg = message(c, r);
            args(c, &[ENGINE, msg]);
        });
    }

    /// The record's halfword at `+0x10` zero (no kill), set, negative.
    #[test]
    fn seq_listener_on_stop_boundary() {
        run_engine(a_seq_listener_on_stop, 0x0028_2a18, SEEDS, &|c, r, _| {
            engine(c, r);
            let msg = message(c, r);
            let record = c.bus.read32(msg + MSG_PAYLOAD);
            let half = pick(r, &[0, 0, 1, 0xffff, 0x8000]);
            c.bus.write16(record + P_SPEED_HALF, half as u16);
            args(c, &[ENGINE, msg]);
        });
    }

    /// A random object; the allocator answers a slot.
    #[test]
    fn seq_listener_on_create_boundary() {
        run_engine(a_seq_listener_on_create, 0x0028_2b40, SEEDS, &|c, r, _| {
            engine(c, r);
            let obj = r.next_u32() | 1;
            args(c, &[ENGINE, obj]);
        });
    }

    /// A message whose payload is a slot record with random words.
    #[test]
    fn seq_listener_on_destroy_boundary() {
        run_engine(a_seq_listener_on_destroy, 0x0028_2b88, SEEDS, &|c, r, _| {
            engine(c, r);
            let msg = message(c, r);
            args(c, &[ENGINE, msg]);
        });
    }

    use crate::difftest::GAME_GP;

    // --- List 2: fixtures and fakes. ---------------------------------------------------------------

    /// Scripted answers of the second gate: `GetInstance`, `ChannelGetId`, the camera parameter
    /// getters and `GetInstanceScript` (fixture constants; the other fakes hash the call).
    const ANS_INST: u32 = GATE + 0x18;
    const ANS_ID: u32 = GATE + 0x1c;
    const ANS_PARAMS: u32 = GATE + 0x20;
    const ANS_SCRIPT: u32 = GATE + 0x24;
    /// The object under test, a binding, the binding's vtable, an owner record, a camera
    /// parameter record, a script record, a state word, a channel, a script object, a command,
    /// an engine record (listener at `+0x2a8`) and its listener's vtable.
    const THIS: u32 = DATA + 0x4000;
    const BIND: u32 = DATA + 0x4100;
    const VT2: u32 = DATA + 0x4200;
    const OWNER: u32 = DATA + 0x4300;
    const PARAMS_REC: u32 = DATA + 0x4500;
    const SCRIPT_REC: u32 = DATA + 0x4600;
    const WORD: u32 = DATA + 0x4700;
    const CHP: u32 = DATA + 0x4780;
    const OBJ: u32 = DATA + 0x4800;
    const CMD: u32 = DATA + 0x4900;
    const INST: u32 = DATA + 0x4a00;
    const VT3: u32 = DATA + 0x4d00;

    /// What the second gate's fake callees answer.
    fn fake_answer2(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            SCRIPT_ENGINE_GET_INSTANCE => c.bus.read32(ANS_INST),
            IN_SEQ_CHANNEL_GET_ID => c.bus.read32(ANS_ID),
            CAM_MANUAL_PARAMS | CAM_TARGET_PARAMS | CAM_SUBJECT_PARAMS | CAM_ALGORITHMIC_PARAMS => {
                c.bus.read32(ANS_PARAMS)
            }
            GET_INSTANCE_SCRIPT => c.bus.read32(ANS_SCRIPT),
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes2 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer2(c, $addr);
                }
            )*
            /// Hook the list-2 fakes into the override slots (once per process) and gate them on
            /// for this machine (the gate word is the first list's).
            fn arm2(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes2! {
        (fk2_get_instance, PV2_GET_INSTANCE, SCRIPT_ENGINE_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0027D2E8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_activate, PV2_ACTIVATE, ACTIVATE_BINDING, ssx3_ee::s07::OVERRIDE_0027D400, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_deactivate, PV2_DEACTIVATE, DEACTIVATE_BINDING, ssx3_ee::s07::OVERRIDE_0027D4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_set_listener, PV2_SET_LISTENER, IN_SEQ_CHANNEL_SET_LISTENER, ssx3_ee::s07::OVERRIDE_00274240, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_get_id, PV2_GET_ID, IN_SEQ_CHANNEL_GET_ID, ssx3_ee::s07::OVERRIDE_002743C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_manual, PV2_MANUAL, CAM_MANUAL_PARAMS, ssx3_ee::s07::OVERRIDE_0027C098, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_target, PV2_TARGET, CAM_TARGET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C2A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_subject, PV2_SUBJECT, CAM_SUBJECT_PARAMS, ssx3_ee::s07::OVERRIDE_0027C4B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_algorithmic, PV2_ALGORITHMIC, CAM_ALGORITHMIC_PARAMS, ssx3_ee::s07::OVERRIDE_0027C6A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_instance_script, PV2_INSTANCE_SCRIPT, GET_INSTANCE_SCRIPT, ssx3_ee::s07::OVERRIDE_0027A668, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_binding_bind, PV2_BINDING_BIND, SCRIPT_BINDING_BIND, ssx3_ee::s07::OVERRIDE_00282FB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_unregister, PV2_UNREGISTER, SCRIPT_OBJ_UNREGISTER, ssx3_ee::s07::OVERRIDE_002832D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_stop_transition, PV2_STOP_TRANSITION, STOP_TRANSITION, ssx3_ee::s07::OVERRIDE_00282DB0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk2_delete, PV2_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Both gates on (the first list's fakes and this list's).
    fn arm_all(c: &mut Cpu) {
        arm(c);
        arm2(c);
    }

    /// `words` random words from `at`.
    fn fill_words(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// A binding object whose vtable (`VT2`) has slots 2 and 3 set to `{ delta, FAKE }`.
    fn binding_vtable(c: &mut Cpu, r: &mut Rng) {
        arm_all(c);
        fill_words(c, r, THIS, 12);
        put32(c, THIS + T_BINDING, BIND);
        fill_words(c, r, BIND, 8);
        put32(c, BIND + B_VTABLE, VT2);
        for slot in [0x10, 0x18] {
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(VT2 + slot, delta as u16);
            put32(c, VT2 + slot + 4, fakes::FAKE);
        }
        let v = pick(r, &[0, 1, 2]);
        put32(c, ANS_VCALL, v);
    }

    // --- List 2: tests. -----------------------------------------------------------------------------

    /// No process (a null answer) and a process (its instance word, set or not).
    #[test]
    fn get_process_in_seq_boundary() {
        store_v0!(t, a_get_process_in_seq);
        run_engine(t, 0x0028_2bf0, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            let seq = r.next_u32();
            args(c, &[ENGINE, seq]);
        });
    }

    /// The first free slot at position 0, 3, 15 or none (all kinds set: 0 returned); the new
    /// kind 1 (the script id becomes -1) or another.
    #[test]
    fn alloc_process_boundary() {
        store_v0!(t, a_alloc_process);
        run_engine(t, 0x0028_2c38, SEEDS, &|c, r, _| {
            engine(c, r);
            let free = pick(r, &[0, 3, 15, 16, 7]);
            for k in 0..16 {
                let kind = if k < free {
                    pick(r, &[1, 2, 3])
                } else if k == free {
                    0
                } else {
                    pick(r, &[0, 1, 2])
                };
                put32(c, slot_at(k) + P_KIND, kind);
            }
            let kind = pick(r, &[1, 2, 3, 1, 5]);
            args(c, &[ENGINE, kind]);
        });
    }

    /// A random slot record.
    #[test]
    fn clear_process_boundary() {
        run_engine(a_clear_process, 0x0028_2c88, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let wild = r.next_u32();
            put32(c, slot_at(k) + P_USER, wild);
            args(c, &[ENGINE, slot_at(k)]);
        });
    }

    /// Slots in use or free, indices past the table and -1.
    #[test]
    fn get_process_boundary() {
        store_v0!(t, a_get_process);
        run_engine(t, 0x0028_2cb0, SEEDS, &|c, r, _| {
            engine(c, r);
            let k = r.next_u32() % 16;
            let index = pick(r, &[k, k, k, 16, 19, 0xffff_ffff]);
            args(c, &[ENGINE, index]);
        });
    }

    /// A random object; the base constructor runs for real.
    #[test]
    fn transition_script_obj_ctor_boundary() {
        store_v0!(t, a_transition_script_obj_ctor);
        run(t, 0x0028_2cd0, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 16);
            args(c, &[OBJ]);
        });
    }

    /// No timer (negative id: nothing happens); a timer, with the stop condition true or false
    /// (random floats from ordinary values, zeros, negatives and arbitrary bits); the stop call
    /// has all float arguments zero.
    #[test]
    fn transition_advance_timer_boundary() {
        run(
            a_transition_advance_timer,
            0x0028_2d30,
            SEEDS,
            &|c, r, _| {
                arm_all(c);
                fill_words(c, r, OBJ, 16);
                let timer = pick(r, &[0xffff_ffff, 0, 3, 0x7fff_ffff, 0x8000_0000, 9]);
                put32(c, OBJ + T_TIMER, timer);
                for off in [T_TERM_A, T_TERM_B, T_TERM_C, T_ACC] {
                    let v = rf(r);
                    put32(c, OBJ + off, v);
                }
                let scale = rf(r);
                put32(c, GAME_GP - GP_TRANSITION_SCALE, scale);
                let bias = rf(r);
                put32(c, GAME_GP - GP_TRANSITION_BIAS, bias);
                c.f[12] = rf(r);
                args(c, &[OBJ]);
            },
        );
    }

    /// The id equal to the camera's and not.
    #[test]
    fn cam_has_binding_boundary() {
        store_v0!(t, a_cam_has_binding);
        run(t, 0x0028_2ef0, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 16);
            let same = c.bus.read32(OBJ + CAM_BINDING_ID);
            let any = r.next_u32();
            let id = pick(r, &[same, same, any, 0]);
            args(c, &[OBJ, id]);
        });
    }

    /// Slot 2 of the binding's vtable with a random delta (the binding passes itself on).
    #[test]
    fn transition_script_pause_boundary() {
        run(a_transition_script_pause, 0x0028_2f00, SEEDS, &|c, r, _| {
            binding_vtable(c, r);
            args(c, &[THIS]);
        });
    }

    /// Slot 3 of the binding's vtable.
    #[test]
    fn transition_script_resume_boundary() {
        run(
            a_transition_script_resume,
            0x0028_2f30,
            SEEDS,
            &|c, r, _| {
                binding_vtable(c, r);
                args(c, &[THIS]);
            },
        );
    }

    /// A binding with a channel (the listener is cleared) and without.
    #[test]
    fn binding_clear_listener_boundary() {
        run(a_binding_clear_listener, 0x0028_2f90, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            let channel = pick(r, &[0, CHP, CHP]);
            put32(c, THIS + B_CHANNEL, channel);
            args(c, &[THIS]);
        });
    }

    /// A random binding and channel; the engine answers a random record.
    #[test]
    fn binding_bind_boundary() {
        run(a_binding_bind, 0x0028_2fb8, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            fill_words(c, r, BIND, 8);
            put32(c, BIND + CH_INSTANCE, WORD);
            fill_words(c, r, WORD, 2);
            let engine = r.next_u32() | 1;
            put32(c, ANS_INST, engine);
            args(c, &[THIS, BIND]);
            maybe_stale::<ScriptPlayerEntity>(c, r, BIND);
            maybe_stale::<ScriptMainNode>(c, r, WORD - NODE_PLAYER);
        });
    }

    /// A bound binding; the engine answers a random record.
    #[test]
    fn binding_unbind_boundary() {
        run(a_binding_unbind, 0x0028_3000, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            let engine = r.next_u32() | 1;
            put32(c, ANS_INST, engine);
            args(c, &[THIS]);
        });
    }

    /// A binding with a channel (its instance paused) and without.
    #[test]
    fn binding_pause_seq_boundary() {
        run(a_binding_pause_seq, 0x0028_3038, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            let channel = pick(r, &[0, CHP, CHP]);
            put32(c, THIS + B_CHANNEL, channel);
            fill_words(c, r, CHP, 4);
            args(c, &[THIS]);
            maybe_stale::<ScriptPlayerEntity>(c, r, CHP);
        });
    }

    /// As the pause: with and without a channel.
    #[test]
    fn binding_resume_seq_boundary() {
        run(a_binding_resume_seq, 0x0028_3060, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            let channel = pick(r, &[0, CHP, CHP]);
            put32(c, THIS + B_CHANNEL, channel);
            fill_words(c, r, CHP, 4);
            args(c, &[THIS]);
            maybe_stale::<ScriptPlayerEntity>(c, r, CHP);
        });
    }

    /// A random object; the base constructor runs for real.
    #[test]
    fn cam_binding_ctor_boundary() {
        store_v0!(t, a_cam_binding_ctor);
        run(t, 0x0028_3088, SEEDS, &|c, r, _| {
            fill_words(c, r, THIS, 8);
            args(c, &[THIS]);
        });
    }

    /// The channel's id -1, 0, 1, 2, 3 (each parameter getter and byte, negative bytes too), 4
    /// and a large one (nothing stored).
    #[test]
    fn cam_binding_bind_boundary() {
        run(a_cam_binding_bind, 0x0028_30c8, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            let id = pick(r, &[0, 1, 2, 3, 3, 4, 5, 0xffff_ffff, 0x7fff_ffff, 0, 1, 2]);
            put32(c, ANS_ID, id);
            fill_words(c, r, PARAMS_REC, 12);
            put32(c, ANS_PARAMS, PARAMS_REC);
            args(c, &[THIS, CHP]);
        });
    }

    /// `n` below and not below 4 (negative, 3, 4, larger); the script's owner word equal to the
    /// binding owner's `+0xf8` or not.
    #[test]
    fn cam_binding_accept_command_boundary() {
        store_v0!(t, a_cam_binding_accept_command);
        run(t, 0x0028_31b0, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            put32(c, THIS + B_CAM_OWNER, OWNER);
            fill_words(c, r, OWNER, 0x40);
            fill_words(c, r, SCRIPT_REC, 8);
            if r.next_u32() % 2 == 0 {
                let key = c.bus.read32(OWNER + OWNER_KEY);
                put32(c, SCRIPT_REC + SCRIPT_OWNER, key);
            }
            put32(c, ANS_SCRIPT, SCRIPT_REC);
            fill_words(c, r, CMD, 4);
            let engine = r.next_u32() | 1;
            put32(c, GAME_GP - GP_ENGINE, engine);
            let n = pick(r, &[0, 2, 3, 4, 7, 0xffff_ffff, 0x8000_0000]);
            args(c, &[THIS, CMD, n]);
            maybe_stale::<ScriptObjCamMgr>(c, r, OWNER);
            maybe_stale::<ScriptPlayerEntity>(c, r, CMD);
        });
    }

    /// A random object and handle.
    #[test]
    fn script_obj_ctor_boundary() {
        store_v0!(t, a_script_obj_ctor);
        run(t, 0x0028_3200, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 8);
            let handle = r.next_u32();
            args(c, &[OBJ, handle]);
        });
    }

    /// The id -1 and 0 (not registered: no unregister), 1, 7, -2 and random (unregistered, id
    /// reset); the flags with bit 0 clear and set (delete).
    #[test]
    fn script_obj_dtor_boundary() {
        run(a_script_obj_dtor, 0x0028_3228, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, OBJ, 8);
            let any = r.next_u32();
            let id = pick(r, &[0xffff_ffff, 0, 1, 7, 0xffff_fffe, any]);
            put32(c, OBJ + O_ID, id);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            args(c, &[OBJ, flags]);
        });
    }

    /// The engine's listener registers the object (a random delta, a scripted answer stored as
    /// the object's id).
    #[test]
    fn script_obj_register_boundary() {
        run(a_script_obj_register, 0x0028_3298, SEEDS, &|c, r, _| {
            arm_all(c);
            fill_words(c, r, THIS, 8);
            put32(c, ANS_INST, INST);
            put32(c, INST + LISTENER, VT3);
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(VT3 + 0x10, delta as u16);
            put32(c, VT3 + 0x14, fakes::FAKE);
            let v = pick(r, &[0, 1, 2, 0x1234]);
            put32(c, ANS_VCALL, v);
            args(c, &[THIS]);
        });
    }

    // --- List 3: the third gate's fakes. ---------------------------------------------------------

    macro_rules! gate_fakes3 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer2(c, $addr);
                }
            )*
            /// Hook the list-3 fakes into the override slots (once per process) and gate them
            /// on for this machine (the gate word is the first list's).
            fn arm3(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes3! {
        (fk3_update_all, PV3_UPDATE_ALL, IN_SEQ_UPDATE_ALL, ssx3_ee::s07::OVERRIDE_002728F8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_free_sequence, PV3_FREE_SEQUENCE, IN_SEQ_FREE_SEQUENCE, ssx3_ee::s07::OVERRIDE_002729A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_pause_all, PV3_PAUSE_ALL, IN_SEQ_PAUSE_ALL, ssx3_ee::s07::OVERRIDE_00272BF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_seq_ctor, PV3_SEQ_CTOR, IN_SEQ_CTOR, ssx3_ee::s07::OVERRIDE_00272788, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_seq_dtor, PV3_SEQ_DTOR, IN_SEQ_DTOR, ssx3_ee::s07::OVERRIDE_002728D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_new, PV3_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_alloc, PV3_ALLOC, MEM_ALLOC_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_free, PV3_FREE, MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_stop_all, PV3_STOP_ALL, STOP_ALL_PROCESS_SEQS, ssx3_ee::s07::OVERRIDE_00282390, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_kill_all, PV3_KILL_ALL, KILL_ALL_PROCESSES, ssx3_ee::s07::OVERRIDE_002823F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_remove_all, PV3_REMOVE_ALL, REMOVE_ALL_SCRIPT_OBJS, ssx3_ee::s07::OVERRIDE_0027D050, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_reset_table, PV3_RESET_TABLE, RESET_PROCESS_TABLE, ssx3_ee::s07::OVERRIDE_002828B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_start_transition, PV3_START_TRANSITION, START_TRANSITION, ssx3_ee::s07::OVERRIDE_00282DD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_unbind, PV3_UNBIND, SCRIPT_BINDING_UNBIND, ssx3_ee::s07::OVERRIDE_00283000, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_pause_seq, PV3_PAUSE_SEQ, SCRIPT_BINDING_PAUSE_SEQ, ssx3_ee::s07::OVERRIDE_00283038, ssx3_game_base::difftest::fakes::deleted_body),
        (fk3_resume_seq, PV3_RESUME_SEQ, SCRIPT_BINDING_RESUME_SEQ, ssx3_ee::s07::OVERRIDE_00283060, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// All three gates on.
    fn arm_3(c: &mut Cpu) {
        arm_all(c);
        arm3(c);
    }

    /// An object at `at` with random words, its vtable (`+0xc`, `VT2`) with the given slots set
    /// to `{ delta, FAKE }`, and the listener-style answer (`ANS_VCALL`) drawn from `answers`.
    fn object_with_slots(c: &mut Cpu, r: &mut Rng, at: u32, slots: &[u32], answers: &[u32]) {
        arm_3(c);
        fill_words(c, r, at, 16);
        put32(c, at + O_VTABLE, VT2);
        for slot in slots {
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(VT2 + 8 * slot, delta as u16);
            put32(c, VT2 + 8 * slot + 4, fakes::FAKE);
        }
        let v = pick(r, answers);
        put32(c, ANS_VCALL, v);
    }

    /// The jump tables the old bodies dispatch through (`.rodata`, zero in the test machine):
    /// `UpdateProcesses` at `0x481f70` (states 0..5) and `KillProcess` at `0x481f90` (states
    /// 0..6), from `orig/SLUS_207.72`.
    fn jump_tables(c: &mut Cpu) {
        const UPDATE: [u32; 6] = [0x282128, 0x282120, 0x282128, 0x282128, 0x282128, 0x282128];
        const KILL: [u32; 7] = [
            0x2825e4, 0x2825a4, 0x2825e4, 0x2825d8, 0x2825d8, 0x2825d8, 0x2825e4,
        ];
        for (i, w) in UPDATE.iter().enumerate() {
            put32(c, 0x0048_1f70 + 4 * i as u32, *w);
        }
        for (i, w) in KILL.iter().enumerate() {
            put32(c, 0x0048_1f90 + 4 * i as u32, *w);
        }
    }

    /// The four float registers a start-transition call carries, random.
    fn float_args(c: &mut Cpu, r: &mut Rng) {
        for i in 12..16 {
            c.f[i] = rf(r);
        }
    }

    // --- List 3: tests. ---------------------------------------------------------------------------

    /// No bindings (answer 0), one, two and three (the binding is the same answer): each
    /// gets its pause call with `a1` = its index; random delta in both slots.
    #[test]
    fn script_obj_pause_boundary() {
        run(a_script_obj_pause, 0x0028_3320, SEEDS, &|c, r, _| {
            object_with_slots(
                c,
                r,
                THIS,
                &[SLOT_OBJ_BINDING_COUNT, SLOT_OBJ_BINDING_AT],
                &[0, 1, 2, 3],
            );
            args(c, &[THIS]);
        });
    }

    /// As the pause test, with the resume call.
    #[test]
    fn script_obj_resume_boundary() {
        run(a_script_obj_resume, 0x0028_33a8, SEEDS, &|c, r, _| {
            object_with_slots(
                c,
                r,
                THIS,
                &[SLOT_OBJ_BINDING_COUNT, SLOT_OBJ_BINDING_AT],
                &[0, 1, 2, 3],
            );
            args(c, &[THIS]);
        });
    }

    /// Random reference counts, including 0 and -1 (wrap).
    #[test]
    fn script_obj_activate_boundary() {
        store_v0!(t, a_script_obj_activate);
        run(t, 0x0028_3430, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 8);
            let any = r.next_u32();
            let refs = pick(r, &[0, 0xffff_ffff, 0x7fff_ffff, any]);
            put32(c, OBJ + O_REFS, refs);
            args(c, &[OBJ]);
        });
    }

    /// As the activate test.
    #[test]
    fn script_obj_deactivate_boundary() {
        store_v0!(t, a_script_obj_deactivate);
        run(t, 0x0028_3440, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 8);
            let any = r.next_u32();
            let refs = pick(r, &[0, 1, 0x8000_0000, any]);
            put32(c, OBJ + O_REFS, refs);
            args(c, &[OBJ]);
        });
    }

    /// Sixteen slots of random kind (0, 1 and others) and state (all of 0..7): the pending
    /// sequence slots are launched (the launch fake leaves a scripted state).
    #[test]
    fn update_processes_boundary() {
        run_engine(a_update_processes, 0x0028_20b0, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            jump_tables(c);
            args(c, &[ENGINE]);
        });
    }

    /// A player (sequence instance 0) whose user data is a request of the engine or a record,
    /// with random words.
    fn seq_player_fixture(c: &mut Cpu, r: &mut Rng) {
        fill_words(c, r, inst_at(0), 16);
        let k = r.next_u32() % 16;
        let record = pick(r, &[slot_at(k), msg_at(1)]);
        put32(c, inst_at(0) + SEQ_PROCESS_OWNER, record);
        fill_words(c, r, record, 16);
        args(c, &[ENGINE, inst_at(0)]);
    }

    /// The request's handle.
    #[test]
    fn get_seq_process_id_boundary() {
        store_v0!(t, a_get_seq_process_id);
        run_engine(t, 0x0028_2be0, SEEDS, &|c, r, _| seq_player_fixture(c, r));
    }

    /// The request's user data.
    #[test]
    fn get_seq_process_script_boundary() {
        store_v0!(t, a_get_seq_process_script);
        run_engine(t, 0x0028_2bb0, SEEDS, &|c, r, _| seq_player_fixture(c, r));
    }

    /// A random engine (the sequence player word random) and instance index.
    #[test]
    fn get_seq_instance_boundary() {
        store_v0!(t, a_get_seq_instance);
        run_engine(t, 0x0028_2c18, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            let index = r.next_u32();
            args(c, &[ENGINE, index]);
        });
    }

    /// No process or a free one (answer 6 at once); every state 0..7, 9 and -1 (pending releases
    /// its entry when the data is unset, 3..5 stop the sequence, the rest nothing), instance set
    /// or not, table index -1, 0, 3, 7 or 31 (the use count reaches zero or not), a random user
    /// word; the listener answers 0, 1 or 2.
    #[test]
    fn kill_process_boundary() {
        store_v0!(t, a_kill_process);
        run_engine(t, 0x0028_2540, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            jump_tables(c);
            let k = r.next_u32() % 16;
            let state = pick(r, &[0, 1, 1, 1, 2, 3, 4, 5, 6, 7, 9, 0xffff_ffff]);
            let kind = pick(r, &[0, 1, 1, 1, 2, 3]);
            set_proc(c, k, state, kind);
            let index = pick(r, &[0xffff_ffff, 0, 3, 7, 31]);
            put32(c, slot_at(k) + P_ID, index);
            let key = pick(r, &[0, 1, 2, 3, 31]);
            put32(c, slot_at(k) + P_KEY, key);
            let user = r.next_u32();
            put32(c, slot_at(k) + P_USER, user);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            args(c, &[ENGINE, k]);
        });
    }

    /// An idle transition (kind 9) and a busy one (stopped first), the mode 9 (reset) and
    /// others, the terms' sum against the limit (random floats: ordinary values, zeros,
    /// negatives, arbitrary bits) both ways; the begin slot told only on the full path.
    #[test]
    fn start_transition_boundary() {
        run(a_start_transition, 0x0028_2dd0, SEEDS, &|c, r, _| {
            object_with_slots(
                c,
                r,
                OBJ,
                &[SLOT_TRANSITION_BEGIN, SLOT_TRANSITION_STOP],
                &[0, 1, 2],
            );
            let kind = pick(r, &[9, 9, 0, 3, 0xffff_ffff, 5]);
            put32(c, OBJ + T_KIND, kind);
            float_args(c, r);
            let scale = rf(r);
            put32(c, GAME_GP - GP_TRANSITION_START_SCALE, scale);
            let timer = r.next_u32();
            let mode = pick(r, &[9, 0, 1, 5, 2, 9]);
            let spare = r.next_u32();
            args(c, &[OBJ, timer, mode, spare]);
        });
    }

    /// A random object.
    #[test]
    fn binding_ctor_boundary() {
        store_v0!(t, a_binding_ctor);
        run(t, 0x0028_2f60, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 8);
            args(c, &[OBJ]);
        });
    }

    /// Counts -1 and 0x80000000 (no entries), 0, 1, 3 and 8; a random size and word; the
    /// allocations answer hashed addresses.
    #[test]
    fn create_script_database_boundary() {
        run_engine(a_create_script_database, 0x0028_1f30, SEEDS, &|c, r, _| {
            arm_3(c);
            fill_words(c, r, ENGINE, 0xb4);
            let count = pick(r, &[0xffff_ffff, 0x8000_0000, 0, 1, 3, 8]);
            let a = r.next_u32();
            let size = r.next_u32();
            args(c, &[ENGINE, count, a, size]);
        });
    }

    /// No table (nothing happens) and a table, with the sequence player and its buffer each set
    /// or not (`a1` is 3 for the buffer's free and the reset only after the player's
    /// destructor).
    #[test]
    fn destroy_script_database_boundary() {
        run_engine(a_destroy_script_database, 0x0028_2020, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            let table = pick(r, &[0, TABLE_SCRIPTS, TABLE_SCRIPTS]);
            put32(c, ENGINE + SCRIPTS, table);
            let player = pick(r, &[0, 0x0081_0000]);
            put32(c, ENGINE + SEQ_PLAYER, player);
            let buffer = pick(r, &[0, 0x0082_0000]);
            put32(c, ENGINE + E_SEQ_BUFFER, buffer);
            args(c, &[ENGINE]);
        });
    }

    /// A random object and owner word.
    #[test]
    fn transition_set_owner_boundary() {
        run(a_transition_set_owner, 0x0028_2da8, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 16);
            let owner = r.next_u32();
            args(c, &[OBJ, owner]);
        });
    }

    /// Random timer and mode; the float registers are the caller's and must reach the start
    /// call untouched.
    #[test]
    fn stop_transition_boundary() {
        run(a_stop_transition, 0x0028_2db0, SEEDS, &|c, r, _| {
            arm_3(c);
            fill_words(c, r, OBJ, 16);
            float_args(c, r);
            let timer = r.next_u32();
            let mode = r.next_u32();
            args(c, &[OBJ, timer, mode]);
        });
    }

    /// The channel word 0, 1, -1 and random.
    #[test]
    fn binding_is_bound_boundary() {
        store_v0!(t, a_binding_is_bound);
        run(t, 0x0028_2f80, SEEDS, &|c, r, _| {
            fill_words(c, r, OBJ, 8);
            let any = r.next_u32();
            let channel = pick(r, &[0, 1, 0xffff_ffff, any]);
            put32(c, OBJ + B_CHANNEL, channel);
            args(c, &[OBJ]);
        });
    }

    /// A random camera binding; the base unbind is faked.
    #[test]
    fn cam_binding_unbind_boundary() {
        run(a_cam_binding_unbind, 0x0028_3180, SEEDS, &|c, r, _| {
            arm_3(c);
            fill_words(c, r, OBJ, 8);
            args(c, &[OBJ]);
        });
    }

    /// Rates below the minimum (0, negative, 0.0078125; refused with 0), above it; no process
    /// (null answer), a pending process (the rate stored) and others (handed to the instance);
    /// the minimum is 0.01.
    #[test]
    fn set_process_speed_boundary() {
        store_v0!(t, a_set_process_speed);
        run_engine(t, 0x0028_2498, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            let k = r.next_u32() % 16;
            let state = pick(r, &[1, 1, 3, 4, 2]);
            let kind = pick(r, &[1, 2]);
            set_proc(c, k, state, kind);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            put32(c, GAME_GP - GP_RATE_MIN, 0.01f32.to_bits());
            c.f[12] = rf(r);
            args(c, &[ENGINE, k]);
        });
    }

    /// A process (always found) with a random user word, swapped for a random value.
    #[test]
    fn set_process_user_data_boundary() {
        store_v0!(t, a_set_process_user_data);
        run_engine(t, 0x0028_2510, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            let k = r.next_u32() % 16;
            put32(c, ANS_PROC, slot_at(k));
            let user = r.next_u32();
            put32(c, slot_at(k) + P_USER, user);
            let value = r.next_u32();
            args(c, &[ENGINE, k, value]);
        });
    }

    /// A random engine (the sequence player word random).
    #[test]
    fn pause_all_seqs_boundary() {
        run_engine(a_pause_all_seqs, 0x0028_2698, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_3(c);
            args(c, &[ENGINE]);
        });
    }

    // --- List 4: the fourth gate's fakes. ---------------------------------------------------------

    /// Scripted answers of `CollectFreeBindings` (how many bindings, and which) and of the
    /// bindings' `AcceptCommand` (one word each).
    const ANS_COUNT: u32 = GATE + 0x28;
    const ANS_BINDINGS: u32 = GATE + 0x30;
    const ANS_ACCEPT: u32 = GATE + 0x40;
    /// The four bindings (0x100 apart) and their vtables (0x80 apart).
    const BIND4: u32 = DATA + 0x5000;
    const VT4: u32 = DATA + 0x5500;

    fn bind4(k: u32) -> u32 {
        BIND4 + 0x100 * k
    }

    fn vt4(k: u32) -> u32 {
        VT4 + 0x80 * k
    }

    /// What the fourth gate's fake callees answer: `CollectFreeBindings` writes the scripted
    /// bindings to its output buffer (`a2`) and answers their count; the rest a hash.
    fn fake_answer4(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            COLLECT_FREE_BINDINGS => {
                let count = c.bus.read32(ANS_COUNT);
                let out = c.g[A2][0] as u32;
                for i in 0..count {
                    let b = c.bus.read32(ANS_BINDINGS + 4 * i);
                    c.bus.write32(out + 4 * i, b);
                }
                count
            }
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes4 {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer4(c, $addr);
                }
            )*
            /// Hook the list-4 fakes into the override slots (once per process) and gate them
            /// on for this machine (the gate word is the first list's).
            fn arm4(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes4! {
        (fk4_resume_all, PV4_RESUME_ALL, IN_SEQ_RESUME_ALL, ssx3_ee::s07::OVERRIDE_00272C70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk4_collect, PV4_COLLECT, COLLECT_FREE_BINDINGS, ssx3_ee::s07::OVERRIDE_0027D578, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The first gate's fakes (`GetProcess`) and this list's.
    fn arm_4(c: &mut Cpu) {
        arm(c);
        arm4(c);
    }

    /// The bindings' virtual calls answer from `ANS_ACCEPT`: the call's `a0` says which binding
    /// (its address plus its vtable's slot delta).
    fn map4(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 != fakes::FAKE {
            return Map::Keep;
        }
        for k in 0..4 {
            let delta = c.bus.read16(vt4(k) + 0x28) as i16 as i32 as u32;
            if r[1] as u32 == bind4(k).wrapping_add(delta) {
                return Map::AsWith(*r, c.bus.read32(ANS_ACCEPT + 4 * k) as u64);
            }
        }
        Map::AsWith(*r, 0)
    }

    // --- List 4: tests. ---------------------------------------------------------------------------

    /// A random engine (the sequence player word random).
    #[test]
    fn resume_all_seqs_boundary() {
        run_engine(a_resume_all_seqs, 0x0028_26b8, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_4(c);
            args(c, &[ENGINE]);
        });
    }

    /// No process (-1), a pending process (the key) and the other states (the id word); a random
    /// id.
    #[test]
    fn get_process_script_id_boundary() {
        store_v0!(t, a_get_process_script_id);
        run_engine(t, 0x0028_27f8, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_4(c);
            let k = r.next_u32() % 16;
            let state = pick(r, &[1, 1, 0, 2, 3, 5, 7]);
            put32(c, slot_at(k) + P_STATE, state);
            let id = r.next_u32();
            put32(c, slot_at(k) + P_ID, id ^ 0x5a5a_5a5a);
            let proc = slot_or_null(r, k);
            put32(c, ANS_PROC, proc);
            args(c, &[ENGINE, id]);
        });
    }

    /// A process (always found) with a random user word.
    #[test]
    fn get_process_user_data_boundary() {
        store_v0!(t, a_get_process_user_data);
        run_engine(t, 0x0028_2bc0, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_4(c);
            let k = r.next_u32() % 16;
            put32(c, ANS_PROC, slot_at(k));
            let user = r.next_u32();
            put32(c, slot_at(k) + P_USER, user);
            let id = r.next_u32();
            args(c, &[ENGINE, id]);
        });
    }

    /// No bindings collected, one to four; each binding's vtable delta random and its answer
    /// 0, 1 or 2, so the walk ends at the first accepting binding, or runs out (null). The key
    /// is read through the object's pointer.
    #[test]
    fn find_command_handler_boundary() {
        store_v0!(t, a_find_command_handler);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_b600 ^ 0x2a80, 0);
                c.pc = 0x0028_2a80;
                let r = &mut r;
                engine(c, r);
                arm_4(c);
                let count = pick(r, &[0, 1, 2, 3, 4, 4]);
                put32(c, ANS_COUNT, count);
                for k in 0..4 {
                    put32(c, ANS_BINDINGS + 4 * k, bind4(k));
                    fill_words(c, r, bind4(k), 8);
                    put32(c, bind4(k), vt4(k));
                    let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
                    c.bus.write16(vt4(k) + 0x28, delta as u16);
                    put32(c, vt4(k) + 0x2c, fakes::FAKE);
                    let answer = pick(r, &[0, 0, 0, 1, 2]);
                    put32(c, ANS_ACCEPT + 4 * k, answer);
                }
                put32(c, OBJ + OBJ_KEY_PTR, WORD);
                let key = r.next_u32();
                put32(c, WORD, key);
                let cmd = r.next_u32();
                args(c, &[ENGINE, OBJ, cmd]);
                stale(c, r);
                maybe_stale::<ScriptPlayerEntity>(c, r, OBJ);
                maybe_stale::<ScriptMainNode>(c, r, WORD - NODE_PLAYER);
            },
            map4,
            &[],
        );
    }

    /// The base class's stubs: nothing happens.
    #[test]
    fn binding_apply_boundary() {
        run_engine(a_binding_apply, 0x0028_4878, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_4(c);
            args(c, &[ENGINE, OBJ, 7]);
        });
    }

    #[test]
    fn binding_tick_boundary() {
        run_engine(a_binding_tick, 0x0028_4880, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_4(c);
            args(c, &[ENGINE, OBJ, 7]);
        });
    }

    /// The base class accepts every command.
    #[test]
    fn binding_accept_command_boundary() {
        store_v0!(t, a_binding_accept_command);
        run_engine(t, 0x0028_4888, SEEDS, &|c, r, _| {
            engine(c, r);
            arm_4(c);
            args(c, &[ENGINE, OBJ, 7]);
        });
    }
}
