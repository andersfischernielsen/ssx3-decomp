//! `src/wscript/wscriptprocess.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-wscript-wscriptprocess-1`): the world-script process and task methods that have no
//! script logic of their own (state changes, task stepping, the virtual forwarders), the
//! manager's destructor, reset and local-table release.
//!
//! Processes (`cWScriptProcess`, 0x60 bytes) and tasks (`cWScriptTask`, 0x44-byte records of a
//! "WScriptTasks" array, the count cookie 0x10 bytes before the first) are typed state
//! (`ssx3_game_base::wscript_state`, issue #407): `WScriptProcess_ctor` adopts the process first,
//! `WScriptTask_ctor` each task; everyone here reads and changes them through `read_process`/
//! `with_process` and `read_task`/`with_task`. The vptrs (process `+0x5c`, task `+0x40`) and the
//! array cookie stay guest words. The stream calls that take a process or a task as their buffer
//! (`SaveState`/`LoadState`) run on windows (`peek_span` for `Write`, `lend_span` for `Read`), the
//! constructors' `EA_MemSet`s too.
//!
//! The manager (`cWScriptMan`) is typed state (`ssx3_game_base::wscript_state`, issue #407):
//! `WScriptMan_ctor` adopts it and its embedded objects (menu queue, the three process lists,
//! the collect pool) first; the manager functions here read and change it through
//! `read_wscript_man`/`with_wscript_man`, the list heads, process links and section cache
//! entries through their typed helpers. The vptr stays a guest word, and the `EA_MemSet`s that
//! clear parts of the manager run on windows (`lend_span`).
//!
//! Virtual calls are `gvcall`s on the object's vtable (`{ i16 delta; i16; u32 fn }`, `this =
//! obj + delta`); the callees that are still register-level (`WScriptMan_CallProcessFunc`,
//! `WScriptMan_CallTaskFunc`, `WScriptProcess_LookupFunc`, the Luno table, the allocator) are
//! `gcall`s by address, including the functions of this file that call each other (the old
//! bodies call them through the table), so the call logs match.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saves, the scratch values the old bodies left in registers (`a1..a3`, `t0..`, `hi`/`lo`), and
//! the `this + 0x2c0 == 0` test of `WScriptMan_dtor` (the sum of a live pointer and a constant:
//! never zero). Not reached by a fixture: a callee that unwinds, and the process update whose
//! task update changed the process state (the task's virtual is a fake that does not).

use crate::abi::set_ret;
use crate::call::{Unwound, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch;
use ssx3_game_base::section_cache::streamer;
use ssx3_game_base::world::{
    Resource, current_world, world_cache, world_resource, world_script_cache,
};
use ssx3_game_base::wscript_state::{
    TASK_ARRAY_HEADER, TASK_SIZE, WScriptMan, WScriptProcess, WScriptTask, adopt_process,
    adopt_task, adopt_wscript_man_with_parts, cache_entry_at, process_list_head, process_next,
    read_cache_entry, read_process, read_task, read_wscript_man, task_at, with_collect_pool,
    with_process, with_task, with_wscript_man,
};
use ssx3_game_world::wscriptcache::read_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

// A process (`cWScriptProcess`) and a task (`cWScriptTask`, 0x44 bytes) are typed
// (`WScriptProcess`, `WScriptTask`); their vptrs stay guest words.
const P_VTABLE: u32 = WScriptProcess::VPTR;
/// `ProcessScriptCode` (12 bytes), cleared by `EA_MemSet` in the constructor.
const P_SCRIPTS: u32 = 0x28;
/// The vtable the destructor leaves (the base class's: `0x490000 - 0x6490`).
const PROCESS_VTABLE_DTOR: u32 = 0x0049_0000 - 0x6490;
/// Process vtable slots.
const PV_COMPLETE: u32 = 2;
const PV_UPDATE: u32 = 5;
const PV_END: u32 = 6;

const T_VTABLE: u32 = WScriptTask::VPTR;
/// `TaskScriptCode` (12 bytes), cleared by `EA_MemSet` in the constructor.
const T_SCRIPTS: u32 = 0x8;
/// The task vtable the constructor installs (`cWScriptTask_vtbl`).
const TASK_VTABLE: u32 = 0x0049_0000 - 0x6520;
/// Task vtable slots.
const TV_DTOR: u32 = 1;
const TV_UPDATE: u32 = 2;
const TV_EVENT: u32 = 3;
const TV_START: u32 = 4;
const TV_UPDATE_SCRIPT: u32 = 5;
const TV_END: u32 = 6;

/// A task's (and a process's) states (`tTaskState`).
const STATE_START: i32 = 1;
const STATE_UPDATE: i32 = 2;
const STATE_END: i32 = 3;

// The manager (`cWScriptMan`, 0x498 bytes) is typed (`ssx3_game_base::wscript_state`): the
// fields through `read_wscript_man`/`with_wscript_man`, the embedded menu queue, process lists
// and collect pool at their own addresses. The vptr stays a guest word.
/// The vtable the destructor leaves (`0x490000 - 0x6400`).
const MAN_VTABLE_DTOR: u32 = 0x0049_0000 - 0x6400;
/// `MissionTrick` (8 bytes) and `Events.Events` (32 events, 0x180 bytes), cleared by
/// `EA_MemSet` in `cWScriptMan::init`.
const WM_MISSION_TRICK: u32 = 0x38;
const WM_EVENTS: u32 = 0x44;
/// `GlobalTables`, cleared by `EA_MemSet` in the constructor (200 bytes).
const WM_GLOBAL_TABLES: u32 = 0x3cc;

// Globals (`gp = 0x4a30f0`).
/// `cWScriptMan::TheWScriptMan` (`gp + 0xce8`).
const THE_WSCRIPT_MAN: u32 = 0x004a_30f0 + 0xce8;

// A script stream (`cBxReplayFrame`): `Write(data, size)` is the virtual at slot 1, `Read` the
// one at slot 2.
const STREAM_VTABLE: u32 = 0;
const SV_WRITE: u32 = 1;
const SV_READ: u32 = 2;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- Process. ----------------------------------------------------------------------------------

/// `WScriptProcess_dtor(this, flags)` (0x307738): install the destructor's vtable, run the
/// destructor of each task from the last to the first (`delete[] Tasks`, the count is the cookie
/// 0x10 bytes before the array) and free the array block (the free drops the typed tasks),
/// delete the local Luno table, and free the object when `flags & 1`.
pub fn process_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + P_VTABLE, PROCESS_VTABLE_DTOR);
    let tasks = read_process(c, this, |p| p.tasks);
    if tasks != 0 {
        let count = rd32(c, tasks.wrapping_sub(TASK_ARRAY_HEADER));
        let end = task_at(tasks, count);
        if tasks != end {
            let mut t = end.wrapping_sub(TASK_SIZE);
            loop {
                gvcall(c, t, T_VTABLE, TV_DTOR, &[0])?;
                if read_process(c, this, |p| p.tasks) == t {
                    break;
                }
                t = t.wrapping_sub(TASK_SIZE);
            }
        }
        let block = read_process(c, this, |p| p.tasks);
        ssx3_game_mem::delete::call_ea_mem_free_a(c, block.wrapping_sub(TASK_ARRAY_HEADER))?;
    }
    let local = read_process(c, this, |p| p.local);
    if local != 0 {
        ssx3_game_luno::lunovm::call_table_dtor(c, local, 3)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// The running task of a process: its address when the index is below the count (signed).
fn running_task(p: &WScriptProcess) -> Option<u32> {
    (p.running_task < p.num_tasks).then(|| task_at(p.tasks, p.running_task as u32))
}

/// `cWScriptProcess::update()` (`WScriptProcess_Update`, 0x3077f8): state 1 becomes 2 and falls
/// through; in state 2 the running task (when the index is below the count) gets its virtual
/// update, and if the state is still 2 afterwards the process's virtual `processUpdate` runs.
/// Other states do nothing.
pub fn process_update(c: &mut Cpu, this: u32) -> R<()> {
    let task = with_process(c, this, |p| match p.state {
        STATE_START => {
            p.state = STATE_UPDATE;
            Some(running_task(p))
        }
        STATE_UPDATE => Some(running_task(p)),
        _ => None,
    });
    let Some(task) = task else {
        return Ok(());
    };
    if let Some(t) = task {
        gvcall(c, t, T_VTABLE, TV_UPDATE, &[])?;
    }
    if read_process(c, this, |p| p.state) == STATE_UPDATE {
        gvcall(c, this, P_VTABLE, PV_UPDATE, &[])?;
    }
    Ok(())
}

/// `cWScriptProcess::getRunningTaskId()` (`WScriptProcess_GetCurrentTaskId`, 0x3079d8): the id
/// of the running task, or -1 when the index is not below the count.
pub fn get_current_task_id(c: &mut Cpu, this: u32) -> i32 {
    match read_process(c, this, running_task) {
        Some(t) => read_task(c, t, |t| t.task_id) as i32,
        None => -1,
    }
}

/// `cWScriptProcess::dispatchTaskEvent`'s forwarder (`WScriptProcess_ForwardEventToTask`,
/// 0x307a10): the running task's virtual at slot 3 with the event, when a task is running.
pub fn forward_event_to_task(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    if let Some(t) = read_process(c, this, running_task) {
        gvcall(c, t, T_VTABLE, TV_EVENT, &[event])?;
    }
    Ok(())
}

/// `cWScriptProcess::processEnd()` (`WScriptProcess_v06`, 0x307d30): state 3, run the end script
/// through the manager if there is one, then `WScriptProcess_Terminate`.
pub fn process_end(c: &mut Cpu, this: u32) -> R<()> {
    let (script, man) = with_process(c, this, |p| {
        p.state = STATE_END;
        (p.process_script_code[2], p.manager)
    });
    if script != 0 {
        crate::wscriptman::call_wscript_man_call_process_func(c, man, this, script)?;
    }
    crate::wscriptman::call_wscript_process_terminate(c, this)?;
    Ok(())
}

/// `cWScriptProcess::processComplete()` (`WScriptProcess_v02`, 0x307dc8): when the manager still
/// has the process on its running list, the process's virtual `processEnd` (slot 6).
pub fn process_complete(c: &mut Cpu, this: u32) -> R<()> {
    let man = read_process(c, this, |p| p.manager);
    let active = crate::wscriptman::call_wscript_man_is_process_active(c, man, this)?;
    if active != 0 {
        gvcall(c, this, P_VTABLE, PV_END, &[])?;
    }
    Ok(())
}

/// `cWScriptProcess::endTask()` (`WScriptProcess_NextTask`, 0x307e10): nothing once the process
/// has ended; otherwise end the running task (slot 6), then start the next one (slot 4) and make
/// it the running task, or, after the last, the process's virtual `processComplete` (slot 2).
pub fn next_task(c: &mut Cpu, this: u32) -> R<()> {
    let (state, running, tasks) = read_process(c, this, |p| (p.state, p.running_task, p.tasks));
    if state == STATE_END {
        return Ok(());
    }
    gvcall(c, task_at(tasks, running as u32), T_VTABLE, TV_END, &[])?;
    let started = with_process(c, this, |p| {
        let next = p.running_task.wrapping_add(1);
        (next < p.num_tasks).then(|| {
            p.running_task = next;
            task_at(p.tasks, next as u32)
        })
    });
    match started {
        Some(t) => gvcall(c, t, T_VTABLE, TV_START, &[])?,
        None => gvcall(c, this, P_VTABLE, PV_COMPLETE, &[])?,
    };
    Ok(())
}

/// The index of the first of the process's tasks with the id `id` (the tasks' ids read one by
/// one, as the old loops did), if any.
fn find_task(c: &mut Cpu, count: i32, tasks: u32, id: u32) -> Option<i32> {
    (0..count.max(0)).find(|&i| read_task(c, task_at(tasks, i as u32), |t| t.task_id) == id)
}

/// `cWScriptProcess::gotoTask(int id)` (`WScriptProcess_JumpToTask`, 0x307ec0): find the first
/// task with the id; mark the running task (when valid) aborted (state 3), make the found one
/// the running task and start it (slot 4). An unknown id does nothing.
pub fn jump_to_task(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    let (count, tasks, running) =
        read_process(c, this, |p| (p.num_tasks, p.tasks, running_task(p)));
    let Some(i) = find_task(c, count, tasks, id) else {
        return Ok(());
    };
    if let Some(t) = running {
        with_task(c, t, |t| t.state = STATE_END);
    }
    let tasks = with_process(c, this, |p| {
        p.running_task = i;
        p.tasks
    });
    gvcall(c, task_at(tasks, i as u32), T_VTABLE, TV_START, &[])?;
    Ok(())
}

/// `cWScriptProcess::advanceToTask(int id)` (`WScriptProcess_GotoTask`, 0x307f58): as
/// `jump_to_task`, but the running task (when valid) is ended through its virtual `taskEnd`
/// (slot 6) instead of being marked aborted.
pub fn goto_task(c: &mut Cpu, this: u32, id: u32) -> R<()> {
    let (count, tasks, running) =
        read_process(c, this, |p| (p.num_tasks, p.tasks, running_task(p)));
    let Some(i) = find_task(c, count, tasks, id) else {
        return Ok(());
    };
    if let Some(t) = running {
        gvcall(c, t, T_VTABLE, TV_END, &[])?;
    }
    let tasks = with_process(c, this, |p| {
        p.running_task = i;
        p.tasks
    });
    gvcall(c, task_at(tasks, i as u32), T_VTABLE, TV_START, &[])?;
    Ok(())
}

/// `cWScriptProcess::writeToReplayFrame(stream)` (`WScriptProcess_SaveState`, 0x308038): the
/// first 0x10 bytes through the stream's `Write` virtual (a window on the typed process), the
/// section's script base, whether the process has a local table (a word on the stack for the
/// call) and the table itself, then each task's `WScriptTask_SaveState`.
pub fn process_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    c.peek_span(this, 0x10, |c| {
        gvcall(c, stream, STREAM_VTABLE, SV_WRITE, &[this, 0x10])
    })?;
    let world = current_world(c);
    let cache = world_script_cache(c, world);
    let section = read_process(c, this, |p| p.section_id);
    let base = ssx3_game_world::wscriptcache::call_c_wscript_cache_get_data(c, cache, section)?;
    let local = read_process(c, this, |p| p.local);
    scratch::lend(c, 0x10, |c, buf| {
        wr32(c, buf, (local != 0) as u32);
        gvcall(c, stream, STREAM_VTABLE, SV_WRITE, &[buf, 4])
    })?;
    if local != 0 {
        let table = read_process(c, this, |p| p.local);
        ssx3_game_luno::lunovm::call_table_write(c, table, stream, base)?;
    }
    let mut i: i32 = 0;
    loop {
        let (count, tasks) = read_process(c, this, |p| (p.num_tasks, p.tasks));
        if i >= count {
            break;
        }
        call_task_save_state(c, task_at(tasks, i as u32), stream)?;
        i += 1;
    }
    Ok(())
}

// --- Task. -------------------------------------------------------------------------------------

/// `cWScriptTask::cWScriptTask()` (`WScriptTask_ctor`, 0x308228): install the task vtable, clear
/// the 12 bytes of task scripts, then the process link, the id and the state. Returns `this`.
/// The task becomes typed here, first; the `EA_MemSet` runs on a window.
pub fn task_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    adopt_task(c, this);
    wr32(c, this + T_VTABLE, TASK_VTABLE);
    let scripts = this + T_SCRIPTS;
    c.lend_span(scripts, 0xc, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, scripts, 0, 0xc)
    })?;
    with_task(c, this, |t| {
        t.process = 0;
        t.task_id = 0;
        t.state = 0;
    });
    Ok(this)
}

/// `cWScriptTask::initTask(process, data)` (`WScriptTask_Init`, 0x308278): the process, the id
/// (`data[0]`), then the three task scripts (`data[1..4]`) and the ten event scripts
/// (`data[4..14]`), each resolved by `WScriptProcess_LookupFunc` on the process.
pub fn task_init(c: &mut Cpu, this: u32, process: u32, data: u32) -> R<()> {
    let id = rd32(c, data);
    with_task(c, this, |t| {
        t.process = process;
        t.task_id = id;
    });
    for k in 0..3 {
        let code = rd32(c, data + 4 + 4 * k as u32);
        let owner = read_task(c, this, |t| t.process);
        let func = call_process_lookup_func(c, owner, code)?;
        with_task(c, this, |t| t.task_script_code[k] = func);
    }
    for k in 0..10 {
        let code = rd32(c, data + 0x10 + 4 * k as u32);
        let owner = read_task(c, this, |t| t.process);
        let func = call_process_lookup_func(c, owner, code)?;
        with_task(c, this, |t| t.event_script_code[k] = func);
    }
    Ok(())
}

/// `cWScriptTask::update()` (`WScriptTask_Update`, 0x308328): state 1 becomes 2 and runs the
/// task's virtual `taskUpdate` (slot 5); state 2 just runs it; other states do nothing.
pub fn task_update(c: &mut Cpu, this: u32) -> R<()> {
    let run = with_task(c, this, |t| match t.state {
        STATE_START => {
            t.state = STATE_UPDATE;
            true
        }
        STATE_UPDATE => true,
        _ => false,
    });
    if run {
        gvcall(c, this, T_VTABLE, TV_UPDATE_SCRIPT, &[])?;
    }
    Ok(())
}

/// The shared body of `taskStart` and `taskEnd`: nothing if the task already has `state`;
/// otherwise set it and, if the task has a script in `TaskScriptCode[script]`, run it through
/// `WScriptMan_CallTaskFunc(manager, task, script)`.
fn task_set_state(c: &mut Cpu, this: u32, state: i32, script: usize) -> R<()> {
    let set = with_task(c, this, |t| {
        (t.state != state).then(|| {
            t.state = state;
            (t.task_script_code[script], t.process)
        })
    });
    if let Some((script, process)) = set
        && script != 0
    {
        let man = read_process(c, process, |p| p.manager);
        crate::wscriptman::call_wscript_man_call_task_func(c, man, this, script)?;
    }
    Ok(())
}

/// `cWScriptTask::taskStart()` (`WScriptTask_Start`, 0x3086b0).
pub fn task_start(c: &mut Cpu, this: u32) -> R<()> {
    task_set_state(c, this, STATE_START, 0)
}

/// `cWScriptTask::taskEnd()` (`WScriptTask_Stop`, 0x308720).
pub fn task_stop(c: &mut Cpu, this: u32) -> R<()> {
    task_set_state(c, this, STATE_END, 2)
}

/// `cWScriptTask::writeToReplayFrame(stream)` (`WScriptTask_SaveState`, 0x308760): 4 bytes of the
/// task (the state) through the stream's `Write` virtual (`a3` is the stream, as the old body
/// left it), on a window of the typed task.
pub fn task_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    c.peek_span(this, 4, |c| {
        gvcall(c, stream, STREAM_VTABLE, SV_WRITE, &[this, 4, stream])
    })?;
    Ok(())
}

/// `cWScriptTask::readFromReplayFrame(stream)` (`WScriptTask_LoadState`, 0x308798): the same
/// through the stream's `Read` virtual, on a window the stream writes the state into.
pub fn task_load_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    c.lend_span(this, 4, |c| {
        gvcall(c, stream, STREAM_VTABLE, SV_READ, &[this, 4, stream])
    })?;
    Ok(())
}

// --- Manager. ----------------------------------------------------------------------------------

/// `cWScriptMan::~cWScriptMan(flags)` (`WScriptMan_dtor`, 0x3088d8): install the destructor's
/// vtable, free the local tables, clear `cWScriptMan::TheWScriptMan`, destroy the three process
/// lists (add, active, idle: the members in reverse order) and free the object when
/// `flags & 1`.
pub fn man_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + WScriptMan::VPTR, MAN_VTABLE_DTOR);
    call_man_free_local_tables(c, this)?;
    wr32(c, THE_WSCRIPT_MAN, 0);
    for list in [
        WScriptMan::ADD_LIST,
        WScriptMan::ACTIVE_LIST,
        WScriptMan::IDLE_LIST,
    ] {
        crate::wscriptman::call_w_script_process_list_dtor(c, this + list, 2)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `cWScriptMan::init()` (`WScriptMan_Reset`, 0x308988): clear the current being, instance,
/// process, task and mission state, set the mission ids and counters to -1, clear
/// the trick, the command queue and the event list, and rebuild the local tables. The two
/// `EA_MemSet`s run on the typed manager's bytes (a window).
pub fn man_reset(c: &mut Cpu, this: u32) -> R<()> {
    with_wscript_man(c, this, |m| {
        m.inst = 0;
        m.being = 0;
        m.collide_info = 0;
        m.intersect_info = 0;
        m.current_process = 0;
        m.current_task = 0;
        m.trick_def = 0;
        m.local_mission_cmd = 0;
        m.mission_points_enable = 0;
        m.mission_points = 0;
        m.mission_count_enable = 0;
        m.mission_count = 0;
        m.mission_count_max = 0;
        m.mission_ticks_enable = 0;
        m.mission_ticks = 0;
        m.mission_height_enable = 0;
        m.mission_height_being = 0;
        m.mission_trick_enable = 0;
        m.mission_ticks_dir = -1;
        m.mission_points_goal = -1;
        m.mission_height_inst_id = u32::MAX;
        m.local_mission_id = u32::MAX;
        m.local_mission_cmd_id = u32::MAX;
    });
    let trick = this + WM_MISSION_TRICK;
    c.lend_span(trick, 8, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, trick, 0, 8)
    })?;
    crate::wscriptman::call_wscript_man_reset_command_queue(c, this + WScriptMan::MENU_QUEUE)?;
    with_wscript_man(c, this, |m| m.num_events = 0);
    let events = this + WM_EVENTS;
    c.lend_span(events, 0x180, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, events, 0, 0x180)
    })?;
    call_man_create_local_tables(c, this)?;
    Ok(())
}

/// `GlobalTables[i]`, addressed as the old bodies do (`man + 0x3cc + (i << 2)`, the shift drops
/// the top two bits). An index past the 50 (sections number fewer) reads the guest word that
/// address lands on, as the old body did.
fn global_table(c: &mut Cpu, man: u32, i: u32) -> u32 {
    let k = (i << 2) >> 2;
    if (k as usize) < WScriptMan::GLOBAL_TABLES {
        read_wscript_man(c, man, |m| m.global_tables[k as usize])
    } else {
        rd32(c, man.wrapping_add(WM_GLOBAL_TABLES).wrapping_add(i << 2))
    }
}

/// Set `GlobalTables[i]` (addressed as [`global_table`]).
fn set_global_table(c: &mut Cpu, man: u32, i: u32, table: u32) {
    let k = (i << 2) >> 2;
    if (k as usize) < WScriptMan::GLOBAL_TABLES {
        with_wscript_man(c, man, |m| m.global_tables[k as usize] = table);
    } else {
        wr32(
            c,
            man.wrapping_add(WM_GLOBAL_TABLES).wrapping_add(i << 2),
            table,
        );
    }
}

/// `cWScriptMan::purgeGlobalTables()` (`WScriptMan_FreeLocalTables`, 0x308a48): destroy (flags 3)
/// and clear each non-null table among the 50 at `+0x3cc`.
pub fn man_free_local_tables(c: &mut Cpu, this: u32) -> R<()> {
    let tables = read_wscript_man(c, this, |m| m.global_tables);
    for (i, table) in tables.into_iter().enumerate() {
        if table != 0 {
            ssx3_game_luno::lunovm::call_table_dtor(c, table, 3)?;
            with_wscript_man(c, this, |m| m.global_tables[i] = 0);
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As `done`, with the result in `v0`.
fn done_v0(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_process_dtor(c: &mut Cpu) {
    adapt(c, e_process_dtor)
}

fn e_process_dtor(c: &mut Cpu, a: &Args) -> Done {
    process_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_process_update(c: &mut Cpu) {
    adapt(c, e_process_update)
}

fn e_process_update(c: &mut Cpu, a: &Args) -> Done {
    process_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_current_task_id(c: &mut Cpu) {
    adapt(c, e_get_current_task_id)
}

fn e_get_current_task_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_current_task_id(c, a.w(0)) as u32))
}

fn a_forward_event_to_task(c: &mut Cpu) {
    adapt(c, e_forward_event_to_task)
}

fn e_forward_event_to_task(c: &mut Cpu, a: &Args) -> Done {
    forward_event_to_task(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_process_end(c: &mut Cpu) {
    adapt(c, e_process_end)
}

fn e_process_end(c: &mut Cpu, a: &Args) -> Done {
    process_end(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_complete(c: &mut Cpu) {
    adapt(c, e_process_complete)
}

fn e_process_complete(c: &mut Cpu, a: &Args) -> Done {
    process_complete(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_next_task(c: &mut Cpu) {
    adapt(c, e_next_task)
}

fn e_next_task(c: &mut Cpu, a: &Args) -> Done {
    next_task(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_jump_to_task(c: &mut Cpu) {
    adapt(c, e_jump_to_task)
}

fn e_jump_to_task(c: &mut Cpu, a: &Args) -> Done {
    jump_to_task(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_goto_task(c: &mut Cpu) {
    adapt(c, e_goto_task)
}

fn e_goto_task(c: &mut Cpu, a: &Args) -> Done {
    goto_task(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_process_save_state(c: &mut Cpu) {
    adapt(c, e_process_save_state)
}

fn e_process_save_state(c: &mut Cpu, a: &Args) -> Done {
    process_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_task_ctor(c: &mut Cpu) {
    adapt(c, e_task_ctor)
}

fn e_task_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(task_ctor(c, a.w(0))?))
}

fn a_task_init(c: &mut Cpu) {
    adapt(c, e_task_init)
}

fn e_task_init(c: &mut Cpu, a: &Args) -> Done {
    task_init(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_task_update(c: &mut Cpu) {
    adapt(c, e_task_update)
}

fn e_task_update(c: &mut Cpu, a: &Args) -> Done {
    task_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_start(c: &mut Cpu) {
    adapt(c, e_task_start)
}

fn e_task_start(c: &mut Cpu, a: &Args) -> Done {
    task_start(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_stop(c: &mut Cpu) {
    adapt(c, e_task_stop)
}

fn e_task_stop(c: &mut Cpu, a: &Args) -> Done {
    task_stop(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_save_state(c: &mut Cpu) {
    adapt(c, e_task_save_state)
}

fn e_task_save_state(c: &mut Cpu, a: &Args) -> Done {
    task_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_task_load_state(c: &mut Cpu) {
    adapt(c, e_task_load_state)
}

fn e_task_load_state(c: &mut Cpu, a: &Args) -> Done {
    task_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_man_dtor(c: &mut Cpu) {
    adapt(c, e_man_dtor)
}

fn e_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    man_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_man_reset(c: &mut Cpu) {
    adapt(c, e_man_reset)
}

fn e_man_reset(c: &mut Cpu, a: &Args) -> Done {
    man_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_free_local_tables(c: &mut Cpu) {
    adapt(c, e_man_free_local_tables)
}

fn e_man_free_local_tables(c: &mut Cpu, a: &Args) -> Done {
    man_free_local_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List 2: the manager's section/process/mission functions, the process constructor and
// event dispatch. -------------------------------------------------------------------------------

const MAN_CREATE_LOCAL_TABLE: u32 = 0x0030_8b78;
/// The old `WScriptMan_Update` frame: the event list copy at its base (`EVENT_LIST_BYTES`).
const MAN_UPDATE_FRAME: u32 = 0x220;

/// The most commands the list holds.
const MAX_COMMANDS: u32 = WScriptMan::MAX_EVENTS as u32;
/// The command flags and the command's id word.
const CMD_FLAGS: u32 = 0x0;
const CMD_ID: u32 = 0x4;
const CMD_SIZE: u32 = 12;
const CMD_DISPATCH: u32 = 0x20000;
const CMD_FORWARD: u32 = 0x10000;

/// The game object pointer (`gp - 0x848`) and the game mode byte (0x535c10: 4 is a race).
const GAME_PTR: u32 = 0x004a_30f0 - 0x848;
const GAME_MODE: u32 = 0x0053_5c10;
/// The names the allocations carry.
const NAME_LOCAL_TABLE: u32 = 0x0049_0000 - 0x6738;
const NAME_SETUP_TABLE: u32 = 0x0049_0000 - 0x6728;
const NAME_TASKS: u32 = 0x0049_0000 - 0x67b0;
/// The process vtable the constructor installs.
const PROCESS_VTABLE: u32 = PROCESS_VTABLE_DTOR;
/// The process definition: id, task count, task definitions, three process script ids, ten event
/// script ids; a task definition is 0x38 bytes.
const DEF_ID: u32 = 0x0;
const DEF_NUM_TASKS: u32 = 0x4;
const DEF_TASKS: u32 = 0x8;
const DEF_SCRIPT_IDS: u32 = 0xc;
const DEF_EVENT_IDS: u32 = 0x18;
const DEF_TASK_SIZE: u32 = 0x38;
/// A mission definition: 0x54 bytes, id at +0, setup script name at +0x4c.
const MISSION_DEF_SIZE: u32 = 0x54;
const MISSION_DEF_NAME: u32 = 0x4c;
/// The manager's world (`World`).
fn man_world(c: &mut Cpu, man: u32) -> u32 {
    read_wscript_man(c, man, |m| m.world)
}

/// How many sections the world has.
fn section_count(c: &mut Cpu, man: u32) -> R<i32> {
    let world = man_world(c, man);
    let cache = world_cache(c, world);
    Ok(ssx3_game_world::view_streaming::call_section_count(c, streamer(cache))? as i32)
}

/// The script cache entry of section `i` (`world->scriptCache->entries + 12 * i`).
fn section_entry(c: &mut Cpu, man: u32, i: u32) -> u32 {
    let world = man_world(c, man);
    let cache = world_script_cache(c, world);
    let entries = read_cache(c, cache).entries;
    cache_entry_at(entries, i)
}

/// Whether script section `i` has a local table: its cache entry's state is 2 or more (loaded)
/// and its script header is set.
fn section_has_table(c: &mut Cpu, man: u32, i: i32) -> bool {
    let entry = section_entry(c, man, i as u32);
    read_cache_entry(c, entry, |e| e.state >= 2 && e.script_header != 0)
}

/// `WScriptMan_CreateLocalTables(man)` (0x308aa0): free the global tables, then create a local
/// table for each section that has one.
pub fn man_create_local_tables(c: &mut Cpu, this: u32) -> R<()> {
    call_man_free_local_tables(c, this)?;
    let n = section_count(c, this)?;
    for i in 0..n {
        if section_has_table(c, this, i) {
            call_man_create_local_table(c, this, i as u32)?;
        }
    }
    Ok(())
}

/// `WScriptMan_SpawnProcesses(man, section)` (0x308be0): create each process definition of the
/// section (0x40-byte definitions) through `WScriptMan_CreateProcess`.
pub fn man_spawn_processes(c: &mut Cpu, this: u32, section: u32) -> R<()> {
    let world = man_world(c, this);
    let count =
        ssx3_game_world::world::call_world_get_section_process_count(c, world, section)? as i32;
    let mut def = ssx3_game_world::world::call_world_get_section_processes(c, world, section)?;
    for _ in 0..count {
        crate::wscriptman::call_wscript_man_create_process_2(c, this, section, def, 0)?;
        def = def.wrapping_add(0x40);
    }
    Ok(())
}

/// `WScriptMan_DeleteAllProcesses(man)` (0x308f38): empty the active, idle and pending lists.
pub fn man_delete_all_processes(c: &mut Cpu, this: u32) -> R<()> {
    for list in DELETE_ORDER {
        crate::wscriptman::call_wscript_process_list_delete_all(c, this + list)?;
    }
    Ok(())
}

/// The order `DeleteAllProcesses` and `Restart` empty the lists in: active, add, idle.
const DELETE_ORDER: [u32; 3] = [
    WScriptMan::ACTIVE_LIST,
    WScriptMan::ADD_LIST,
    WScriptMan::IDLE_LIST,
];

/// `WScriptMan_UnloadSection(man, section)` (0x308f70): drop the section's processes from the
/// three lists (idle, active, add) and destroy its global table, if any.
pub fn man_unload_section(c: &mut Cpu, this: u32, section: u32) -> R<()> {
    for list in [
        WScriptMan::IDLE_LIST,
        WScriptMan::ACTIVE_LIST,
        WScriptMan::ADD_LIST,
    ] {
        crate::wscriptman::call_wscript_process_list_delete_by_section(c, this + list, section)?;
    }
    let table = global_table(c, this, section);
    if table != 0 {
        ssx3_game_luno::lunovm::call_table_dtor(c, table, 3)?;
        set_global_table(c, this, section, 0);
    }
    Ok(())
}

/// `WScriptMan_UnloadSectionAndFree(man, section)` (0x308fe0): unload the section, then free its
/// script cache entry (`tWScriptCache_Free`, a typed callee given the entry's address).
pub fn man_unload_section_and_free(c: &mut Cpu, this: u32, section: u32) -> R<()> {
    call_man_unload_section(c, this, section)?;
    let entry = section_entry(c, this, section);
    ssx3_game_world::wscriptcache::call_t_w_script_cache_free(c, entry)?;
    Ok(())
}

/// `WScriptMan_Restart(man)` (0x309030): empty the lists, reset, then spawn the processes of
/// each section that has a local table and unload the others.
pub fn man_restart(c: &mut Cpu, this: u32) -> R<()> {
    for list in DELETE_ORDER {
        crate::wscriptman::call_wscript_process_list_delete_all(c, this + list)?;
    }
    call_man_reset(c, this)?;
    let n = section_count(c, this)?;
    for i in 0..n {
        if section_has_table(c, this, i) {
            call_man_spawn_processes(c, this, i as u32)?;
        } else {
            call_man_unload_section(c, this, i as u32)?;
        }
    }
    Ok(())
}

/// `WScriptMan_LookupFunc(man, id)` (0x309b70): the script function of `id` from the world's
/// section scripts (the id goes through a stack word); 0 for -1.
pub fn man_lookup_func(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    if id == u32::MAX {
        return Ok(0);
    }
    // The callee reads the id through its pointer argument: a lent word.
    scratch::lend(c, 0x10, |c, buf| {
        wr32(c, buf, id);
        let world = man_world(c, this);
        crate::object_slots::call_world_get_section_script_func(c, world, buf)
    })
}

/// A mission command on the queued mission (`WScriptMan_MissionCommand(man, mission, cmd,
/// forced)`), the mission read when the command is sent.
fn mission_command(c: &mut Cpu, man: u32, cmd: u32, forced: u32) -> R<u32> {
    let mission = read_wscript_man(c, man, |m| m.local_mission_cmd_id);
    crate::wscriptman::call_wscript_man_mission_command(c, man, mission, cmd, forced)
}

/// The game module (`gp - 0x848` holds the app, whose `+0x84` is the module).
fn game_module(c: &mut Cpu) -> u32 {
    let game = rd32(c, GAME_PTR);
    rd32(c, game + 0x84)
}

/// `WScriptMan_ProcessPendingRequest(man)` (0x309118): carry out the queued request (kind 1:
/// setup scripts, command 1, end the audio mission, poke the replay; 2: command 3; 3 and 4:
/// command 0x12 / 5, setup scripts, FE sound; 5: poke the playback manager, forced command 1,
/// setup scripts; 6: command 0x12, setup scripts; other kinds: nothing), then clear it (kind 0,
/// mission -1). The old body dispatches through the jump table at 0x4898f0, whose six entries
/// are these cases in order.
pub fn man_process_pending_request(c: &mut Cpu, this: u32) -> R<()> {
    match read_wscript_man(c, this, |m| m.local_mission_cmd) as u32 {
        1 => {
            call_man_run_mission_setup_scripts(c, this)?;
            mission_command(c, this, 1, 0)?;
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            let id = read_wscript_man(c, this, |m| m.local_mission_id);
            ssx3_game_sound::soundsys_30::call_ssx_audio_system_on_mission_end(c, audio, id)?;
            let replay = {
                let g = game_module(c);
                c.read_object::<GameModule, _>(g, |m| m.replay)
            };
            ssx3_game_replay::frameptr::call_advance_from_state10(c, replay)?;
        }
        2 => {
            mission_command(c, this, 3, 0)?;
        }
        kind @ (3 | 4) => {
            mission_command(c, this, if kind == 3 { 0x12 } else { 5 }, 0)?;
            call_man_run_mission_setup_scripts(c, this)?;
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            ssx3_game_sound::soundsys_2::call_on_mission_abort(c, audio, 1)?;
        }
        5 => {
            let playback = {
                let g = game_module(c);
                c.read_object::<GameModule, _>(g, |m| m.playback_man)
            };
            ssx3_game_replay::playbackman::call_start_playback(c, playback)?;
            mission_command(c, this, 1, 1)?;
            call_man_run_mission_setup_scripts(c, this)?;
        }
        6 => {
            mission_command(c, this, 0x12, 0)?;
            call_man_run_mission_setup_scripts(c, this)?;
        }
        _ => {}
    }
    with_wscript_man(c, this, |m| {
        m.local_mission_cmd = 0;
        m.local_mission_cmd_id = u32::MAX;
    });
    Ok(())
}

/// The world object a type-0 command names, as `WScriptMan_Update` inlines it: the instance
/// the command's id word (`cmd + 4`, in the stack copy) names in `world` (0 if none) goes to the
/// manager's `Inst`.
fn update_lookup(c: &mut Cpu, man: u32, world: u32, cmd: u32) {
    let id = rd32(c, cmd + CMD_ID);
    let found = world_resource(c, world, Resource::Instance, id);
    with_wscript_man(c, man, |m| m.inst = found);
}

/// The running process `p` is the manager's `CurrentProcess` (0: none).
fn set_current_process(c: &mut Cpu, man: u32, p: u32) {
    with_wscript_man(c, man, |m| m.current_process = p);
}

/// `WScriptMan_Update(man)` (0x309270): the manager's frame. Handle the pending request, clear
/// the five counters, move every process of the add list to the idle list and start it; take
/// the frame's event list (copied to a stack buffer, which the dispatch reads through its
/// pointers; the list emptied) and hand each event to every process of the active list
/// (dispatch and/or forward to its task, by the event's flags, with `CurrentProcess` the
/// process; a type-0 event first looks up its instance); finally update every active process.
/// The old body's events at the loop back edges are not reproduced, and an event count above
/// 32 (the list's size; the old body then read past its copy) is cut at 32.
pub fn man_update(c: &mut Cpu, this: u32) -> R<()> {
    // The event list copy keeps the old frame's size and offset (`sp - 0x220`): the dispatch
    // stores a pointer into it (`trick_def = event + 4`) in the manager.
    scratch::lend(c, MAN_UPDATE_FRAME, |c, buf| {
        call_man_process_pending_request(c, this)?;
        with_wscript_man(c, this, |m| {
            m.mission_points_enable = 0;
            m.mission_count_enable = 0;
            m.mission_ticks_enable = 0;
            m.mission_height_enable = 0;
            m.mission_trick_enable = 0;
        });
        loop {
            let p = crate::wscriptman::call_wscript_process_list_pop_front(
                c,
                this + WScriptMan::ADD_LIST,
            )?;
            if p == 0 {
                break;
            }
            crate::wscriptman::call_wscript_process_list_push_front(
                c,
                this + WScriptMan::IDLE_LIST,
                p,
            )?;
            crate::wscriptman::call_wscript_man_start_process(c, this, p)?;
        }
        let (events, count, world) = with_wscript_man(c, this, |m| {
            let events = m.event_list_bytes();
            let count = m.num_events;
            m.num_events = 0;
            (events, count, m.world)
        });
        c.bus.write_bytes(buf, &events);
        for i in 0..count.min(MAX_COMMANDS as i32) {
            let cmd = buf + 4 + (i as u32) * CMD_SIZE;
            if c.lhu(cmd) == 0 {
                update_lookup(c, this, world, cmd);
            }
            let mut p = process_list_head(c, this + WScriptMan::ACTIVE_LIST);
            while p != 0 {
                let next = process_next(c, p);
                set_current_process(c, this, p);
                if rd32(c, cmd + CMD_FLAGS) & CMD_DISPATCH != 0 {
                    call_process_dispatch_event(c, p, cmd)?;
                }
                if rd32(c, cmd + CMD_FLAGS) & CMD_FORWARD != 0 {
                    call_forward_event_to_task(c, p, cmd)?;
                }
                p = next;
            }
            with_wscript_man(c, this, |m| {
                m.inst = 0;
                m.current_process = 0;
            });
        }
        let mut p = process_list_head(c, this + WScriptMan::ACTIVE_LIST);
        while p != 0 {
            let next = process_next(c, p);
            set_current_process(c, this, p);
            call_process_update(c, p)?;
            p = next;
        }
        set_current_process(c, this, 0);
        Ok(())
    })
}

/// `WScriptMan_CreateLocalTable(man, i)` (0x308b78): replace the i-th table (`+0x3cc + 4 * i`):
/// destroy the old one (flags 3), allocate (named, 4 bytes) and construct a new one of 0x40
/// buckets. Returns and stores it.
pub fn man_create_local_table(c: &mut Cpu, this: u32, i: u32) -> R<u32> {
    let old = global_table(c, this, i);
    if old != 0 {
        ssx3_game_luno::lunovm::call_table_dtor(c, old, 3)?;
    }
    let mem =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 4, NAME_LOCAL_TABLE, 0x2000_0000, 0)?;
    let table = ssx3_game_luno::lunovm::call_table_ctor(c, mem, 0x40)?;
    set_global_table(c, this, i, table);
    Ok(table)
}

/// `WScriptMan_SpawnMissions(man)` (0x308c60): purge the playback location, fetch BE interface
/// 0, and, in game mode 4 with the AI object's `+0x7c` equal to 1, create every mission of
/// every section (`WScriptMan_CreateMission(man, section, def, (section << 16) + section, 0)`,
/// definitions 0x54 bytes apart) and tell the playback manager the track location; always run
/// the mission setup scripts.
pub fn man_spawn_missions(c: &mut Cpu, this: u32) -> R<()> {
    let playback = {
        let g = game_module(c);
        c.read_object::<GameModule, _>(g, |m| m.playback_man)
    };
    ssx3_game_replay::playbackman::call_free_data(c, playback)?;
    let _lib = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if (c.lb(GAME_MODE) as i8) == 4 {
        let ai = {
            let g = game_module(c);
            c.read_object::<GameModule, _>(g, |m| m.ai)
        };
        if c.read_object::<Ai, _>(ai, |a| a.players_allocated) == 1 {
            let n = section_count(c, this)?;
            for s in 0..n {
                let section = s as u32;
                let world = man_world(c, this);
                let count = ssx3_game_world::world::call_world_get_section_mission_count(
                    c, world, section,
                )? as i32;
                let mut def =
                    ssx3_game_world::world::call_world_get_section_missions(c, world, section)?;
                let id = (section << 16).wrapping_add(section);
                for _ in 0..count {
                    crate::wscriptman::call_wscript_man_create_mission(
                        c, this, section, def, id, 0,
                    )?;
                    def = def.wrapping_add(MISSION_DEF_SIZE);
                }
            }
            let playback = {
                let g = game_module(c);
                c.read_object::<GameModule, _>(g, |m| m.playback_man)
            };
            let info = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
            ssx3_game_replay::playbackman::call_init(c, playback, info.wrapping_add(0x34))?;
        }
    }
    call_man_run_mission_setup_scripts(c, this)?;
    Ok(())
}

/// `WScriptMan_RunMissionSetupScripts(man)` (0x308db8): for every section and every mission
/// definition (0x54 bytes) whose id differs from the current mission (`+0x2a0`): make a local
/// Luno table (8 buckets), look the definition's setup script up by name (`+0x4c`), and if
/// found run it through a Luno VM on the stack with the table; then destroy the table. Finally
/// clear the setup fields. The VM, its result and its scratch register live in a stack frame:
/// the Luno callees take them by pointer. The current mission is read again for every
/// definition (a setup script can change it).
pub fn man_run_mission_setup_scripts(c: &mut Cpu, this: u32) -> R<()> {
    scratch::lend(c, 0x30, |c, buf| {
        let (vm, tmp, res) = (buf, buf + 0x10, buf + 0x20);
        let n = section_count(c, this)?;
        for s in 0..n {
            let section = s as u32;
            let world = man_world(c, this);
            let count =
                ssx3_game_world::world::call_world_get_section_mission_count(c, world, section)?
                    as i32;
            let mut def =
                ssx3_game_world::world::call_world_get_section_missions(c, world, section)?;
            for _ in 0..count {
                let current = read_wscript_man(c, this, |m| m.local_mission_id);
                if rd32(c, def) != current {
                    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                        c,
                        4,
                        NAME_SETUP_TABLE,
                        0x2000_0000,
                        0,
                    )?;
                    let table = ssx3_game_luno::lunovm::call_table_ctor(c, mem, 8)?;
                    let name = rd32(c, def + MISSION_DEF_NAME);
                    let func = call_man_lookup_func(c, this, name)?;
                    if func != 0 {
                        ssx3_game_luno::lunovm::call_register_set_raw(c, vm, func, 0)?;
                        wr32(c, buf + 0x18, 0);
                        wr32(c, tmp, 0);
                        ssx3_game_luno::lunovm::call_pass_through_2224a8(c, res)?;
                        ssx3_game_luno::lunovm::call_vm_call(c, res, vm, table, tmp)?;
                        ssx3_game_luno::lunovm::call_register_dtor(c, tmp, 2)?;
                    }
                    if table != 0 {
                        ssx3_game_luno::lunovm::call_table_dtor(c, table, 3)?;
                    }
                }
                def = def.wrapping_add(MISSION_DEF_SIZE);
            }
        }
        with_wscript_man(c, this, |m| {
            m.current_task = 0;
            m.inst = 0;
            m.collide_info = 0;
            m.intersect_info = 0;
            m.current_process = 0;
        });
        Ok(())
    })
}

/// `cWScriptMan::cWScriptMan()` (`WScriptMan_ctor`, 0x3087d0): the command queue, the three
/// process lists, the collect set with its 64 words set to -1, `TheWScriptMan`, the world, the
/// global tables cleared (200 bytes), `WScriptMan_Reset`. Returns `this`. The manager and its
/// embedded objects (menu queue, process lists, collect pool) become typed here, first; the
/// vptr stays a guest word and the tables' `EA_MemSet` runs on a window.
pub fn man_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    adopt_wscript_man_with_parts(c, this).mission_height_inst_id = u32::MAX;
    crate::wscriptman::call_wscript_man_cmd_queue_ctor(c, this + WScriptMan::MENU_QUEUE)?;
    wr32(c, this + WScriptMan::VPTR, MAN_VTABLE_DTOR);
    for list in [
        WScriptMan::IDLE_LIST,
        WScriptMan::ACTIVE_LIST,
        WScriptMan::ADD_LIST,
    ] {
        crate::wscriptman::call_wscript_process_list_ctor(c, this + list)?;
    }
    let pool = this + WScriptMan::COLLECT_POOL;
    with_collect_pool(c, pool, |p| p.inst_ids = [u32::MAX; 64]);
    crate::wscriptman::call_wscript_man_reset_collect_set(c, pool)?;
    let world = current_world(c);
    wr32(c, THE_WSCRIPT_MAN, this);
    with_wscript_man(c, this, |m| m.world = world);
    let tables = this + WM_GLOBAL_TABLES;
    c.lend_span(tables, 0xc8, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, tables, 0, 0xc8)
    })?;
    call_man_reset(c, this)?;
    Ok(this)
}

/// `WScriptMan_CreateLocalTableThunk` (0x308b58): a tail call of `WScriptMan_CreateLocalTable`
/// with the same four argument registers; its result.
pub fn man_create_local_table_thunk(c: &mut Cpu, a: [u32; 4]) -> R<u32> {
    gcall(c, MAN_CREATE_LOCAL_TABLE, a)
}

/// `cWScriptProcess::cWScriptProcess(manager, sectionId, def)` (`WScriptProcess_ctor`,
/// 0x307598): the vtable, the cleared process scripts, the section and manager, the process id
/// (`def[0]`), the three process scripts (`def + 0xc`) and ten event scripts (`def + 0x18`)
/// resolved by `WScriptMan_LookupFunc`, the task array (`def[1]` tasks of 0x44 bytes behind a
/// count cookie), each task constructed and initialised from `def[2]` (0x38 bytes a task), the
/// state cleared and the running index set to the task count. Returns `this`. The process
/// becomes typed here, first (a mission's members after it, in its own constructor); the vptr
/// and the array cookie stay guest words, the `EA_MemSet` runs on a window.
pub fn process_ctor(c: &mut Cpu, this: u32, man: u32, section: u32, def: u32) -> R<u32> {
    adopt_process(c, this);
    wr32(c, this + P_VTABLE, PROCESS_VTABLE);
    let scripts = this + P_SCRIPTS;
    c.lend_span(scripts, 0xc, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, scripts, 0, 0xc)
    })?;
    let id = rd32(c, def + DEF_ID);
    with_process(c, this, |p| {
        p.section_id = section;
        p.manager = man;
        p.local = 0;
        p.process_id = id;
    });
    for k in 0..3 {
        let script = rd32(c, def + DEF_SCRIPT_IDS + 4 * k as u32);
        let owner = read_process(c, this, |p| p.manager);
        let code = call_man_lookup_func(c, owner, script)?;
        with_process(c, this, |p| p.process_script_code[k] = code);
    }
    for k in 0..10 {
        let script = rd32(c, def + DEF_EVENT_IDS + 4 * k as u32);
        let owner = read_process(c, this, |p| p.manager);
        let code = call_man_lookup_func(c, owner, script)?;
        with_process(c, this, |p| p.event_script_code[k] = code);
    }
    let count = rd32(c, def + DEF_NUM_TASKS);
    with_process(c, this, |p| p.num_tasks = count as i32);
    let size = count
        .wrapping_mul(TASK_SIZE)
        .wrapping_add(TASK_ARRAY_HEADER);
    let block =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_TASKS, 0x2000_0000, 0)?;
    let tasks = block.wrapping_add(TASK_ARRAY_HEADER);
    wr32(c, block, count);
    for k in 0..count {
        call_task_ctor(c, task_at(tasks, k))?;
    }
    with_process(c, this, |p| p.tasks = tasks);
    let defs = rd32(c, def + DEF_TASKS);
    let mut i: i32 = 0;
    loop {
        let (n, all) = read_process(c, this, |p| (p.num_tasks, p.tasks));
        if i >= n {
            break;
        }
        let task_def = defs.wrapping_add((i as u32).wrapping_mul(DEF_TASK_SIZE));
        call_task_init(c, task_at(all, i as u32), this, task_def)?;
        i += 1;
    }
    with_process(c, this, |p| {
        p.state = 0;
        p.running_task = p.num_tasks;
        p.next = 0;
    });
    Ok(this)
}

/// The virtual of slot `slot` of the object at `obj` (vptr at `obj + vptr`) called with the
/// adjusted `this` and the method's own address in `a1`, as the old dispatchers left it.
fn vcall_self(c: &mut Cpu, obj: u32, vptr: u32, slot: u32) -> R<u32> {
    let vt = rd32(c, obj + vptr);
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let f = rd32(c, at + 4);
    gcall(c, f, [obj.wrapping_add(delta), f])
}

/// `WScriptProcess_DispatchEvent(process, event)` (0x3078c0): the process's virtual for the
/// event's kind (the halfword at `event`, 0..9, slots 7..16; other kinds do nothing). Kind 3
/// (slot 10) first stores the event payload pointer (`event + 4`) in the manager's `TrickDef`
/// and clears it afterwards, and the old body leaves the method's address in `a1`; the others
/// get the event.
pub fn process_dispatch_event(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    let kind = c.lhu(event) as u32;
    if kind >= 10 {
        return Ok(());
    }
    let slot = 7 + kind;
    if kind == 3 {
        let man = read_process(c, this, |p| p.manager);
        with_wscript_man(c, man, |m| m.trick_def = event.wrapping_add(4));
        vcall_self(c, this, P_VTABLE, slot)?;
        let man = read_process(c, this, |p| p.manager);
        with_wscript_man(c, man, |m| m.trick_def = 0);
    } else {
        gvcall(c, this, P_VTABLE, slot, &[event])?;
    }
    Ok(())
}

/// The shared body of `WScriptProcess_v05` and `v07`..`v16`: when the script `script` picks is
/// set, `WScriptMan_CallProcessFunc(manager, process, script)`.
fn process_call_if_set(
    c: &mut Cpu,
    this: u32,
    script: impl FnOnce(&WScriptProcess) -> u32,
) -> R<()> {
    let (script, man) = read_process(c, this, |p| (script(p), p.manager));
    if script != 0 {
        crate::wscriptman::call_wscript_man_call_process_func(c, man, this, script)?;
    }
    Ok(())
}

/// `WScriptProcess_v07`..`v10` (0x307a60, 0x307a90, 0x307ac0, 0x307af0): the event scripts
/// `EventScriptCode[0..4]` (`+0x34`..`+0x40`).
pub fn process_v07(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[0])
}

pub fn process_v08(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[1])
}

pub fn process_v09(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[2])
}

pub fn process_v10(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[3])
}

// --- Adapters (list 2). ------------------------------------------------------------------------

fn a_man_create_local_tables(c: &mut Cpu) {
    adapt(c, e_man_create_local_tables)
}

fn e_man_create_local_tables(c: &mut Cpu, a: &Args) -> Done {
    man_create_local_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_spawn_processes(c: &mut Cpu) {
    adapt(c, e_man_spawn_processes)
}

fn e_man_spawn_processes(c: &mut Cpu, a: &Args) -> Done {
    man_spawn_processes(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_man_delete_all_processes(c: &mut Cpu) {
    adapt(c, e_man_delete_all_processes)
}

fn e_man_delete_all_processes(c: &mut Cpu, a: &Args) -> Done {
    man_delete_all_processes(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_unload_section(c: &mut Cpu) {
    adapt(c, e_man_unload_section)
}

fn e_man_unload_section(c: &mut Cpu, a: &Args) -> Done {
    man_unload_section(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_man_unload_section_and_free(c: &mut Cpu) {
    adapt(c, e_man_unload_section_and_free)
}

fn e_man_unload_section_and_free(c: &mut Cpu, a: &Args) -> Done {
    man_unload_section_and_free(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_man_restart(c: &mut Cpu) {
    adapt(c, e_man_restart)
}

fn e_man_restart(c: &mut Cpu, a: &Args) -> Done {
    man_restart(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_lookup_func(c: &mut Cpu) {
    adapt(c, e_man_lookup_func)
}

fn e_man_lookup_func(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(man_lookup_func(c, a.w(0), a.w(1))?))
}

fn a_man_process_pending_request(c: &mut Cpu) {
    adapt(c, e_man_process_pending_request)
}

fn e_man_process_pending_request(c: &mut Cpu, a: &Args) -> Done {
    man_process_pending_request(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_update(c: &mut Cpu) {
    adapt(c, e_man_update)
}

fn e_man_update(c: &mut Cpu, a: &Args) -> Done {
    man_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_create_local_table(c: &mut Cpu) {
    adapt(c, e_man_create_local_table)
}

fn e_man_create_local_table(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(man_create_local_table(c, a.w(0), a.w(1))?))
}

fn a_man_spawn_missions(c: &mut Cpu) {
    adapt(c, e_man_spawn_missions)
}

fn e_man_spawn_missions(c: &mut Cpu, a: &Args) -> Done {
    man_spawn_missions(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_run_mission_setup_scripts(c: &mut Cpu) {
    adapt(c, e_man_run_mission_setup_scripts)
}

fn e_man_run_mission_setup_scripts(c: &mut Cpu, a: &Args) -> Done {
    man_run_mission_setup_scripts(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_man_ctor(c: &mut Cpu) {
    adapt(c, e_man_ctor)
}

fn e_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(man_ctor(c, a.w(0))?))
}

fn a_man_create_local_table_thunk(c: &mut Cpu) {
    adapt(c, e_man_create_local_table_thunk)
}

fn e_man_create_local_table_thunk(c: &mut Cpu, args: &Args) -> Done {
    let a = [args.w(0), args.w(1), args.w(2), args.w(3)];
    Ok(Out::word(man_create_local_table_thunk(c, a)?))
}

fn a_process_ctor(c: &mut Cpu) {
    adapt(c, e_process_ctor)
}

fn e_process_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(process_ctor(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_process_dispatch_event(c: &mut Cpu) {
    adapt(c, e_process_dispatch_event)
}

fn e_process_dispatch_event(c: &mut Cpu, a: &Args) -> Done {
    process_dispatch_event(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_process_v07(c: &mut Cpu) {
    adapt(c, e_process_v07)
}

fn e_process_v07(c: &mut Cpu, a: &Args) -> Done {
    process_v07(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v08(c: &mut Cpu) {
    adapt(c, e_process_v08)
}

fn e_process_v08(c: &mut Cpu, a: &Args) -> Done {
    process_v08(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v09(c: &mut Cpu) {
    adapt(c, e_process_v09)
}

fn e_process_v09(c: &mut Cpu, a: &Args) -> Done {
    process_v09(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v10(c: &mut Cpu) {
    adapt(c, e_process_v10)
}

fn e_process_v10(c: &mut Cpu, a: &Args) -> Done {
    process_v10(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- List 3: the process/task script forwarders, the process's lookup, the task's event
// dispatch. ---------------------------------------------------------------------------------------

/// `WScriptProcess_v11`..`v16` (0x307b20, 0x307b50, 0x307b80, 0x307bb0, 0x307be0, 0x307c10) and
/// `WScriptProcess_v05` (0x307d00): the same body as `v07`..`v10`, for the event scripts
/// `EventScriptCode[4..10]` (`+0x44`..`+0x58`) and the update process script (`+0x2c`).
pub fn process_v11(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[4])
}

pub fn process_v12(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[5])
}

pub fn process_v13(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[6])
}

pub fn process_v14(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[7])
}

pub fn process_v15(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[8])
}

pub fn process_v16(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.event_script_code[9])
}

pub fn process_v05(c: &mut Cpu, this: u32) -> R<()> {
    process_call_if_set(c, this, |p| p.process_script_code[1])
}

/// `WScriptProcess_LookupFunc(process, id)` (0x308018): `WScriptMan_LookupFunc(manager, id)`, a
/// tail call whose result is the function.
pub fn process_lookup_func(c: &mut Cpu, this: u32, id: u32) -> R<u32> {
    let man = read_process(c, this, |p| p.manager);
    call_man_lookup_func(c, man, id)
}

/// The shared body of `WScriptTask_v07`..`v16` and `RunUpdateHandler`: when the script `script`
/// picks is set, `WScriptMan_CallTaskFunc(task->process->manager, task, script)`.
fn task_call_if_set(c: &mut Cpu, this: u32, script: impl FnOnce(&WScriptTask) -> u32) -> R<()> {
    let (script, process) = read_task(c, this, |t| (script(t), t.process));
    if script != 0 {
        let man = read_process(c, process, |p| p.manager);
        crate::wscriptman::call_wscript_man_call_task_func(c, man, this, script)?;
    }
    Ok(())
}

/// `WScriptTask_v07`..`v16` (0x3084d0 + 0x30 each): the event scripts `EventScriptCode[0..10]`
/// (`+0x14`..`+0x38`).
pub fn task_v07(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[0])
}

pub fn task_v08(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[1])
}

pub fn task_v09(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[2])
}

pub fn task_v10(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[3])
}

pub fn task_v11(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[4])
}

pub fn task_v12(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[5])
}

pub fn task_v13(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[6])
}

pub fn task_v14(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[7])
}

pub fn task_v15(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[8])
}

pub fn task_v16(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.event_script_code[9])
}

/// `WScriptTask_RunUpdateHandler` (0x3086f0): the update script `TaskScriptCode[1]` (`+0xc`).
pub fn task_run_update_handler(c: &mut Cpu, this: u32) -> R<()> {
    task_call_if_set(c, this, |t| t.task_script_code[1])
}

/// `WScriptTask_HandleEvent(task, event)` (0x3083a0): in state 2, the task's virtual for the
/// event's kind (the halfword at `event`, 0..9, slots 7..16; other kinds do nothing). Kind 3
/// (slot 10) first stores the event payload pointer (`event + 4`) in the process manager's
/// `TrickDef` and clears it afterwards, and the old body leaves the method's address in `a1`;
/// the others get the event.
pub fn task_handle_event(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    if read_task(c, this, |t| t.state) != STATE_UPDATE {
        return Ok(());
    }
    let kind = c.lhu(event) as u32;
    if kind >= 10 {
        return Ok(());
    }
    let slot = 7 + kind;
    if kind == 3 {
        let process = read_task(c, this, |t| t.process);
        let man = read_process(c, process, |p| p.manager);
        with_wscript_man(c, man, |m| m.trick_def = event.wrapping_add(4));
        vcall_self(c, this, T_VTABLE, slot)?;
        let process = read_task(c, this, |t| t.process);
        let man = read_process(c, process, |p| p.manager);
        with_wscript_man(c, man, |m| m.trick_def = 0);
    } else {
        gvcall(c, this, T_VTABLE, slot, &[event])?;
    }
    Ok(())
}

fn a_process_v11(c: &mut Cpu) {
    adapt(c, e_process_v11)
}

fn e_process_v11(c: &mut Cpu, a: &Args) -> Done {
    process_v11(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v12(c: &mut Cpu) {
    adapt(c, e_process_v12)
}

fn e_process_v12(c: &mut Cpu, a: &Args) -> Done {
    process_v12(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v13(c: &mut Cpu) {
    adapt(c, e_process_v13)
}

fn e_process_v13(c: &mut Cpu, a: &Args) -> Done {
    process_v13(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v14(c: &mut Cpu) {
    adapt(c, e_process_v14)
}

fn e_process_v14(c: &mut Cpu, a: &Args) -> Done {
    process_v14(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v15(c: &mut Cpu) {
    adapt(c, e_process_v15)
}

fn e_process_v15(c: &mut Cpu, a: &Args) -> Done {
    process_v15(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v16(c: &mut Cpu) {
    adapt(c, e_process_v16)
}

fn e_process_v16(c: &mut Cpu, a: &Args) -> Done {
    process_v16(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_v05(c: &mut Cpu) {
    adapt(c, e_process_v05)
}

fn e_process_v05(c: &mut Cpu, a: &Args) -> Done {
    process_v05(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v07(c: &mut Cpu) {
    adapt(c, e_task_v07)
}

fn e_task_v07(c: &mut Cpu, a: &Args) -> Done {
    task_v07(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v08(c: &mut Cpu) {
    adapt(c, e_task_v08)
}

fn e_task_v08(c: &mut Cpu, a: &Args) -> Done {
    task_v08(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v09(c: &mut Cpu) {
    adapt(c, e_task_v09)
}

fn e_task_v09(c: &mut Cpu, a: &Args) -> Done {
    task_v09(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v10(c: &mut Cpu) {
    adapt(c, e_task_v10)
}

fn e_task_v10(c: &mut Cpu, a: &Args) -> Done {
    task_v10(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v11(c: &mut Cpu) {
    adapt(c, e_task_v11)
}

fn e_task_v11(c: &mut Cpu, a: &Args) -> Done {
    task_v11(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v12(c: &mut Cpu) {
    adapt(c, e_task_v12)
}

fn e_task_v12(c: &mut Cpu, a: &Args) -> Done {
    task_v12(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v13(c: &mut Cpu) {
    adapt(c, e_task_v13)
}

fn e_task_v13(c: &mut Cpu, a: &Args) -> Done {
    task_v13(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v14(c: &mut Cpu) {
    adapt(c, e_task_v14)
}

fn e_task_v14(c: &mut Cpu, a: &Args) -> Done {
    task_v14(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v15(c: &mut Cpu) {
    adapt(c, e_task_v15)
}

fn e_task_v15(c: &mut Cpu, a: &Args) -> Done {
    task_v15(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_v16(c: &mut Cpu) {
    adapt(c, e_task_v16)
}

fn e_task_v16(c: &mut Cpu, a: &Args) -> Done {
    task_v16(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_task_run_update_handler(c: &mut Cpu) {
    adapt(c, e_task_run_update_handler)
}

fn e_task_run_update_handler(c: &mut Cpu, a: &Args) -> Done {
    task_run_update_handler(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_process_lookup_func(c: &mut Cpu) {
    adapt(c, e_process_lookup_func)
}

fn e_process_lookup_func(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(process_lookup_func(c, a.w(0), a.w(1))?))
}

fn a_task_handle_event(c: &mut Cpu) {
    adapt(c, e_task_handle_event)
}

fn e_task_handle_event(c: &mut Cpu, a: &Args) -> Done {
    task_handle_event(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- List 4: the replay state loader and the process activation step. -------------------------

/// The allocation name of a process's local Luno table (`0x490000 - 0x6778`).
const NAME_PROCESS_LOCAL_TABLE: u32 = 0x0049_0000 - 0x6778;

/// `cWScriptProcess::readFromReplayFrame(stream)` (`WScriptProcess_LoadState`, 0x308118): read
/// the 16-byte process header from the stream (`Read` virtual, on a window of the typed process;
/// `a3` is the caller's, which the old body hands on untouched), drop the old local Luno table,
/// read whether the process has a local table (a word on the stack) and if so build a fresh one
/// (8 buckets) and read it from the stream with the section's script base, then load each task
/// (`WScriptTask_LoadState`).
pub fn process_load_state(c: &mut Cpu, this: u32, stream: u32, a3: u32) -> R<()> {
    c.lend_span(this, 0x10, |c| {
        gvcall(c, stream, STREAM_VTABLE, SV_READ, &[this, 0x10, a3])
    })?;
    let world = current_world(c);
    let cache = world_script_cache(c, world);
    let section = read_process(c, this, |p| p.section_id);
    let base = ssx3_game_world::wscriptcache::call_c_wscript_cache_get_data(c, cache, section)?;
    let old = read_process(c, this, |p| p.local);
    if old != 0 {
        ssx3_game_luno::lunovm::call_table_dtor(c, old, 3)?;
    }
    with_process(c, this, |p| p.local = 0);
    let has = scratch::lend(c, 0x10, |c, buf| -> R<u32> {
        gvcall(c, stream, STREAM_VTABLE, SV_READ, &[buf, 4])?;
        Ok(rd32(c, buf))
    })?;
    if has != 0 {
        let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            4,
            NAME_PROCESS_LOCAL_TABLE,
            0x2000_0000,
            0,
        )?;
        let table = ssx3_game_luno::lunovm::call_table_ctor(c, mem, 8)?;
        with_process(c, this, |p| p.local = table);
        ssx3_game_luno::lunovm::call_table_read(c, table, stream, base)?;
    }
    let mut i: i32 = 0;
    loop {
        let (count, tasks) = read_process(c, this, |p| (p.num_tasks, p.tasks));
        if i >= count {
            break;
        }
        call_task_load_state(c, task_at(tasks, i as u32), stream)?;
        i += 1;
    }
    Ok(())
}

/// `WScriptProcess_v04` (0x307c40), the process's activation step: replace the local Luno table
/// (destroy the old one with flags 3, build a new one of 8 buckets), state 1, no running task;
/// run the process script `ProcessScriptCode[0]` if there is one (`WScriptMan_CallProcessFunc(
/// man, this, script)`), activate the process (`WScriptMan_ActivateProcess`) and, if the running
/// index is below the task count, call the virtual `start` (slot 4) of that task (the old body
/// leaves the method's address in `a1`).
pub fn process_v04(c: &mut Cpu, this: u32) -> R<()> {
    let old = read_process(c, this, |p| p.local);
    if old != 0 {
        ssx3_game_luno::lunovm::call_table_dtor(c, old, 3)?;
    }
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        4,
        NAME_PROCESS_LOCAL_TABLE,
        0x2000_0000,
        0,
    )?;
    let table = ssx3_game_luno::lunovm::call_table_ctor(c, mem, 8)?;
    let (script, man) = with_process(c, this, |p| {
        p.local = table;
        p.state = STATE_START;
        p.running_task = 0;
        (p.process_script_code[0], p.manager)
    });
    if script != 0 {
        crate::wscriptman::call_wscript_man_call_process_func(c, man, this, script)?;
    }
    let man = read_process(c, this, |p| p.manager);
    crate::wscriptman::call_wscript_man_activate_process(c, man, this)?;
    if let Some(task) = read_process(c, this, running_task) {
        vcall_self(c, task, T_VTABLE, TV_START)?;
    }
    Ok(())
}

fn a_process_load_state(c: &mut Cpu) {
    adapt(c, e_process_load_state)
}

fn e_process_load_state(c: &mut Cpu, a: &Args) -> Done {
    process_load_state(c, a.w(0), a.w(1), a.w(3))?;
    Ok(Out::VOID)
}

fn a_process_v04(c: &mut Cpu) {
    adapt(c, e_process_v04)
}

fn e_process_v04(c: &mut Cpu, a: &Args) -> Done {
    process_v04(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// WScriptProcess_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003077f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_update)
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
        let r = process_update(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_DispatchEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_dispatch_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003078c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_dispatch_event)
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
        let r = process_dispatch_event(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_ForwardEventToTask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_forward_event_to_task(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307a10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_forward_event_to_task)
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
        let r = forward_event_to_task(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_LookupFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_lookup_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308018;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_lookup_func)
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
        let r = process_lookup_func(c, x0, x1);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptTask_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_task_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_task_ctor)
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
        let r = task_ctor(c, x0);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptTask_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_task_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_task_init)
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
        let r = task_init(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptTask_SaveState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_task_save_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_task_save_state)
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
        let r = task_save_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptTask_LoadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_task_load_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308798;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_task_load_state)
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
        let r = task_load_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_reset)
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
        let r = man_reset(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_FreeLocalTables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_free_local_tables(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308a48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_free_local_tables)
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
        let r = man_free_local_tables(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CreateLocalTables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_create_local_tables(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308aa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_create_local_tables)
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
        let r = man_create_local_tables(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_CreateLocalTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_create_local_table(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308b78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_create_local_table)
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
        let r = man_create_local_table(c, x0, x1);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_SpawnProcesses called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_spawn_processes(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_spawn_processes)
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
        let r = man_spawn_processes(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_RunMissionSetupScripts called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_run_mission_setup_scripts(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308db8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_run_mission_setup_scripts)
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
        let r = man_run_mission_setup_scripts(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_UnloadSection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_unload_section(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308f70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_unload_section)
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
        let r = man_unload_section(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_ProcessPendingRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_process_pending_request(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309118;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_process_pending_request)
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
        let r = man_process_pending_request(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_LookupFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_lookup_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309b70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_lookup_func)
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
        let r = man_lookup_func(c, x0, x1);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_ctor)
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
        let r = process_ctor(c, x0, x1, x2, x3);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307738;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_dtor)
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
        let r = process_dtor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_v04 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_v04(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307c40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_v04)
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
        let r = process_v04(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_JumpToTask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_jump_to_task(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307ec0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_jump_to_task)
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
        let r = jump_to_task(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_GotoTask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_goto_task(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307f58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_goto_task)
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
        let r = goto_task(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_SaveState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_save_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_save_state)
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
        let r = process_save_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_LoadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_process_load_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308118;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_process_load_state)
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
        let r = process_load_state(c, x0, x1, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003087d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_ctor)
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
        let r = man_ctor(c, x0);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_SpawnMissions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_spawn_missions(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00308c60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_spawn_missions)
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
        let r = man_spawn_missions(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_Restart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_restart(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309030;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_restart)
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
        let r = man_restart(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_man_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00309270;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_man_update)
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
        let r = man_update(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptProcess_NextTask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_task(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00307e10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_next_task)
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
        let r = next_task(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_7738, a_process_dtor, "WScriptProcess_dtor"),
    (0x0030_77f8, a_process_update, "WScriptProcess_Update"),
    (
        0x0030_79d8,
        a_get_current_task_id,
        "WScriptProcess_GetCurrentTaskId",
    ),
    (
        0x0030_7a10,
        a_forward_event_to_task,
        "WScriptProcess_ForwardEventToTask",
    ),
    (0x0030_7d30, a_process_end, "WScriptProcess_v06"),
    (0x0030_7dc8, a_process_complete, "WScriptProcess_v02"),
    (0x0030_7e10, a_next_task, "WScriptProcess_NextTask"),
    (0x0030_7ec0, a_jump_to_task, "WScriptProcess_JumpToTask"),
    (0x0030_7f58, a_goto_task, "WScriptProcess_GotoTask"),
    (
        0x0030_8038,
        a_process_save_state,
        "WScriptProcess_SaveState",
    ),
    (0x0030_8228, a_task_ctor, "WScriptTask_ctor"),
    (0x0030_8278, a_task_init, "WScriptTask_Init"),
    (0x0030_8328, a_task_update, "WScriptTask_Update"),
    (0x0030_86b0, a_task_start, "WScriptTask_Start"),
    (0x0030_8720, a_task_stop, "WScriptTask_Stop"),
    (0x0030_8760, a_task_save_state, "WScriptTask_SaveState"),
    (0x0030_8798, a_task_load_state, "WScriptTask_LoadState"),
    (0x0030_88d8, a_man_dtor, "WScriptMan_dtor"),
    (0x0030_8988, a_man_reset, "WScriptMan_Reset"),
    (
        0x0030_8a48,
        a_man_free_local_tables,
        "WScriptMan_FreeLocalTables",
    ),
    (
        0x0030_8aa0,
        a_man_create_local_tables,
        "WScriptMan_CreateLocalTables",
    ),
    (
        0x0030_8be0,
        a_man_spawn_processes,
        "WScriptMan_SpawnProcesses",
    ),
    (
        0x0030_8f38,
        a_man_delete_all_processes,
        "WScriptMan_DeleteAllProcesses",
    ),
    (
        0x0030_8f70,
        a_man_unload_section,
        "WScriptMan_UnloadSection",
    ),
    (
        0x0030_8fe0,
        a_man_unload_section_and_free,
        "WScriptMan_UnloadSectionAndFree",
    ),
    (0x0030_9030, a_man_restart, "WScriptMan_Restart"),
    (0x0030_9b70, a_man_lookup_func, "WScriptMan_LookupFunc"),
    (
        0x0030_9118,
        a_man_process_pending_request,
        "WScriptMan_ProcessPendingRequest",
    ),
    (0x0030_9270, a_man_update, "WScriptMan_Update"),
    (
        0x0030_8b78,
        a_man_create_local_table,
        "WScriptMan_CreateLocalTable",
    ),
    (
        0x0030_8c60,
        a_man_spawn_missions,
        "WScriptMan_SpawnMissions",
    ),
    (
        0x0030_8db8,
        a_man_run_mission_setup_scripts,
        "WScriptMan_RunMissionSetupScripts",
    ),
    (0x0030_87d0, a_man_ctor, "WScriptMan_ctor"),
    (
        0x0030_8b58,
        a_man_create_local_table_thunk,
        "WScriptMan_CreateLocalTableThunk",
    ),
    (0x0030_7598, a_process_ctor, "WScriptProcess_ctor"),
    (
        0x0030_78c0,
        a_process_dispatch_event,
        "WScriptProcess_DispatchEvent",
    ),
    (0x0030_7a60, a_process_v07, "WScriptProcess_v07"),
    (0x0030_7a90, a_process_v08, "WScriptProcess_v08"),
    (0x0030_7ac0, a_process_v09, "WScriptProcess_v09"),
    (0x0030_7af0, a_process_v10, "WScriptProcess_v10"),
    (0x00307b20, a_process_v11, "WScriptProcess_v11"),
    (0x00307b50, a_process_v12, "WScriptProcess_v12"),
    (0x00307b80, a_process_v13, "WScriptProcess_v13"),
    (0x00307bb0, a_process_v14, "WScriptProcess_v14"),
    (0x00307be0, a_process_v15, "WScriptProcess_v15"),
    (0x00307c10, a_process_v16, "WScriptProcess_v16"),
    (0x00307d00, a_process_v05, "WScriptProcess_v05"),
    (
        0x00308018,
        a_process_lookup_func,
        "WScriptProcess_LookupFunc",
    ),
    (0x003083a0, a_task_handle_event, "WScriptTask_HandleEvent"),
    (0x003084d0, a_task_v07, "WScriptTask_v07"),
    (0x00308500, a_task_v08, "WScriptTask_v08"),
    (0x00308530, a_task_v09, "WScriptTask_v09"),
    (0x00308560, a_task_v10, "WScriptTask_v10"),
    (0x00308590, a_task_v11, "WScriptTask_v11"),
    (0x003085c0, a_task_v12, "WScriptTask_v12"),
    (0x003085f0, a_task_v13, "WScriptTask_v13"),
    (0x00308620, a_task_v14, "WScriptTask_v14"),
    (0x00308650, a_task_v15, "WScriptTask_v15"),
    (0x00308680, a_task_v16, "WScriptTask_v16"),
    (
        0x003086f0,
        a_task_run_update_handler,
        "WScriptTask_RunUpdateHandler",
    ),
    (
        0x0030_8118,
        a_process_load_state,
        "WScriptProcess_LoadState",
    ),
    (0x0030_7c40, a_process_v04, "WScriptProcess_v04"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::store32;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::{
        CACHE_ENTRY_SIZE, CollectPool, MissionMenuQueue, ProcessList, WScriptCacheEntry,
    };

    /// The manager's fields the fixtures write (`cWScriptMan`).
    const WM_WORLD: u32 = 0x28c;
    const WM_CURRENT_MISSION: u32 = 0x2a0;
    const WM_REQUEST: u32 = 0x2ac;
    const WM_MISSION: u32 = 0x2b0;
    /// `TrickDef`: the event payload pointer of a kind-3 dispatch.
    const WM_EVENT_ARG: u32 = 0x29c;

    /// The process's and the task's fields the fixtures write (`cWScriptProcess`,
    /// `cWScriptTask`).
    const P_STATE: u32 = 0x0;
    const P_NUM_TASKS: u32 = 0x4;
    const P_RUNNING_TASK: u32 = 0x8;
    const P_MANAGER: u32 = 0x10;
    const P_TASKS: u32 = 0x14;
    const P_NEXT: u32 = 0x18;
    const P_LOCAL: u32 = 0x1c;
    const P_SECTION_ID: u32 = 0x24;
    const P_END_SCRIPT: u32 = 0x30;
    const T_SIZE: u32 = TASK_SIZE;
    const T_STATE: u32 = 0x0;
    const T_ID: u32 = 0x4;
    const T_START_SCRIPT: u32 = 0x8;
    const T_END_SCRIPT: u32 = 0x10;
    const T_PROCESS: u32 = 0x3c;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// This file's gate word for its fakes, and the answer of `IsProcessActive`.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0x5d17_0001;
    const IS_ACTIVE: u32 = DATA + 0x5004;
    /// The objects: the process, its task array (the cookie 0x10 bytes before it), the manager,
    /// the vtables of the process, the task and the stream, the stream, the task definition,
    /// the world and its script cache, a local table, the global tables.
    const PROC: u32 = DATA + 0x100;
    const TASKS: u32 = DATA + 0x410;
    const MAN: u32 = DATA + 0x1000;
    const PVT: u32 = DATA + 0x2000;
    const TVT: u32 = DATA + 0x2100;
    const SVT: u32 = DATA + 0x2200;
    const STREAM: u32 = DATA + 0x2300;
    const DEF: u32 = DATA + 0x2400;
    const WORLD: u32 = DATA + 0x2500;
    const CACHE: u32 = DATA + 0x2600;
    const LOCAL: u32 = DATA + 0x2700;
    const TABLES: u32 = DATA + 0x2800;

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

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d17_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn a0(c: &Cpu) -> u32 {
        c.g[A0][0] as u32
    }

    fn a1(c: &Cpu) -> u32 {
        c.g[A1][0] as u32
    }

    /// A fake for the callee `$gen` in shard `$shard`, answering `$body(c)`.
    macro_rules! fake {
        ($name:ident, $shard:ident, $gen:ident, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v: u32 = ($body)(&mut *c);
                answer(c, v);
            }
        };
    }

    fake!(
        f_call_process_func,
        s10,
        f_0030ac98__generated,
        |_: &mut Cpu| 0
    );
    fake!(
        f_is_process_active,
        s10,
        f_0030b898__generated,
        |c: &mut Cpu| c.bus.read32(IS_ACTIVE)
    );
    fake!(
        f_call_task_func,
        s10,
        f_0030ada8__generated,
        |_: &mut Cpu| 0
    );
    fake!(f_terminate, s10, f_00307d78__generated, |_: &mut Cpu| 0);
    fake!(f_lookup_func, s10, f_00308018__generated, |c: &mut Cpu| {
        (a0(c).wrapping_mul(31) ^ a1(c)) | 0x1000_0000
    });
    fake!(
        f_task_save_state,
        s10,
        f_00308760__generated,
        |_: &mut Cpu| 0
    );
    fake!(f_free_tables, s10, f_00308a48__generated, |_: &mut Cpu| 0);
    fake!(f_create_tables, s10, f_00308aa0__generated, |_: &mut Cpu| 0);
    fake!(f_reset_queue, s10, f_0030c760__generated, |_: &mut Cpu| 0);
    fake!(f_list_dtor, s10, f_0030b068__generated, |_: &mut Cpu| 0);
    fake!(f_luno_dtor, s05, f_00224df0__generated, |_: &mut Cpu| 0);
    fake!(f_luno_write, s05, f_002257e0__generated, |_: &mut Cpu| 0);
    fake!(f_cache_data, s13, f_003aca38__generated, |c: &mut Cpu| {
        (a0(c) ^ a1(c).rotate_left(7)) | 1
    });
    // A real memset: what it clears reaches RAM (inside a typed manager only through a window).
    fake!(f_memset, s14, f_003e6448__generated, |c: &mut Cpu| {
        let (dst, v, n) = (a0(c), a1(c) as u8, c.g[A2][0] as u32);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), v);
        }
        0
    });
    fake!(f_mem_free, s10, f_00317e98__generated, |_: &mut Cpu| 0);
    fake!(f_delete, s10, f_00317e50__generated, |_: &mut Cpu| 0);

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        macro_rules! slots {
            ($(($shard:ident, $slot:ident, $f:ident)),* $(,)?) => {
                [$((ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $f as fn(&mut Cpu))),*]
            };
        }
        let list: [(u32, fn(&mut Cpu)); 16] = slots![
            (s10, OVERRIDE_0030AC98, f_call_process_func),
            (s10, OVERRIDE_0030B898, f_is_process_active),
            (s10, OVERRIDE_0030ADA8, f_call_task_func),
            (s10, OVERRIDE_00307D78, f_terminate),
            (s10, OVERRIDE_00308018, f_lookup_func),
            (s10, OVERRIDE_00308760, f_task_save_state),
            (s10, OVERRIDE_00308A48, f_free_tables),
            (s10, OVERRIDE_00308AA0, f_create_tables),
            (s10, OVERRIDE_0030C760, f_reset_queue),
            (s10, OVERRIDE_0030B068, f_list_dtor),
            (s05, OVERRIDE_00224DF0, f_luno_dtor),
            (s05, OVERRIDE_002257E0, f_luno_write),
            (s13, OVERRIDE_003ACA38, f_cache_data),
            (s14, OVERRIDE_003E6448, f_memset),
            (s10, OVERRIDE_00317E98, f_mem_free),
            (s10, OVERRIDE_00317E50, f_delete),
        ];
        for (slot, f) in list {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// A vtable of eight slots at `vt`: deltas from a small set (a negative one too), method
    /// addresses that are fake targets, one per slot.
    fn put_vtable(c: &mut Cpu, r: &mut Rng, vt: u32) {
        for s in 0..8u32 {
            let delta = pick(r, &[0, 0, 8, 0x10, 0xfff8]);
            put32(c, vt + 8 * s, delta);
            put32(c, vt + 8 * s + 4, fakes::FAKE + 0x10 * s);
        }
    }

    /// The common world: fakes armed, the vtables, the stream, the world and its script cache.
    fn base(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        put_vtable(c, r, PVT);
        put_vtable(c, r, TVT);
        put_vtable(c, r, SVT);
        put32(c, STREAM, SVT);
        put32(c, GAME_GP + 0x16c8, WORLD);
        put32(c, WORLD + 4, CACHE);
        hold_live::<World>(c, WORLD);
        let active = pick(r, &[0, 1, 1]);
        put32(c, IS_ACTIVE, active);
    }

    /// A process with `count` tasks (the cookie, the task records with their ids, states and
    /// scripts), the running index `running` and the state `state`.
    fn process(c: &mut Cpu, r: &mut Rng, count: u32, running: u32, state: u32) {
        put32(c, PROC + P_STATE, state);
        put32(c, PROC + P_NUM_TASKS, count);
        put32(c, PROC + P_RUNNING_TASK, running);
        put32(c, PROC + P_MANAGER, MAN);
        put32(c, PROC + P_TASKS, TASKS);
        let local = pick(r, &[0, LOCAL]);
        put32(c, PROC + P_LOCAL, local);
        let section = r.next_u32();
        put32(c, PROC + P_SECTION_ID, section);
        put32(c, PROC + P_VTABLE, PVT);
        let end = pick(r, &[0, 0x1234_5678]);
        put32(c, PROC + P_END_SCRIPT, end);
        put32(c, TASKS - 0x10, count);
        for i in 0..4 {
            let t = TASKS + i * T_SIZE;
            let st = pick(r, &[0, 1, 2, 3]);
            put32(c, t + T_STATE, st);
            let id = pick(r, &[0, 1, 2, 3, 5]);
            put32(c, t + T_ID, id);
            let s0 = pick(r, &[0, 0x4000_0001]);
            put32(c, t + T_START_SCRIPT, s0);
            let s1 = pick(r, &[0, 0x4000_0002]);
            put32(c, t + T_END_SCRIPT, s1);
            put32(c, t + T_PROCESS, PROC);
            put32(c, t + T_VTABLE, TVT);
        }
    }

    fn some_process(c: &mut Cpu, r: &mut Rng) {
        let count = pick(r, &[0, 1, 2, 3, 4]);
        let running = pick(r, &[0, 1, 2, count, count.wrapping_add(1), 0xffff_ffff]);
        let state = pick(r, &[0, 1, 2, 3, 3, 4]);
        process(c, r, count, running, state);
    }

    /// Last in a manager fixture, on about half the seeds: the manager and its embedded objects
    /// (menu queue, three process lists, collect pool) typed, as `WScriptMan_ctor` leaves them in
    /// the game, their blocks inverted. Whether they were.
    fn stale_man(c: &mut Cpu, r: &mut Rng) -> bool {
        if r.next_u32() % 2 != 0 {
            return false;
        }
        adopt_stale::<WScriptMan>(c, MAN);
        adopt_stale::<MissionMenuQueue>(c, MAN + WScriptMan::MENU_QUEUE);
        for list in [
            WScriptMan::IDLE_LIST,
            WScriptMan::ACTIVE_LIST,
            WScriptMan::ADD_LIST,
        ] {
            adopt_stale::<ProcessList>(c, MAN + list);
        }
        adopt_stale::<CollectPool>(c, MAN + WScriptMan::COLLECT_POOL);
        true
    }

    /// Last in a process or task fixture, on about half the seeds: the process at `PROC` and its
    /// four task records typed, as their constructors leave them in the game, their blocks
    /// inverted.
    fn stale_process(c: &mut Cpu, r: &mut Rng) {
        if r.next_u32() % 2 != 0 {
            return;
        }
        adopt_stale::<WScriptProcess>(c, PROC);
        for i in 0..4 {
            adopt_stale::<WScriptTask>(c, TASKS + i * T_SIZE);
        }
    }

    /// No tasks, one, several (the destructor loop runs once, or down the array); a null task
    /// array; with and without a local table; flags 0..3 (delete, or not).
    #[test]
    fn process_dtor_boundary() {
        run(a_process_dtor, 0x0030_7738, SEEDS, &|c, r, _| {
            base(c, r);
            let count = pick(r, &[0, 1, 2, 3, 4]);
            process(c, r, count, 0, 0);
            let tasks = pick(r, &[TASKS, TASKS, 0]);
            put32(c, PROC + P_TASKS, tasks);
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[PROC, flags]);
            stale_process(c, r);
        });
    }

    /// States 0, 1 (becomes 2), 2, 3 and negative (nothing); the running index below, at, past
    /// the count and negative. Not reached: the task update changing the process state (the
    /// task's virtual is a fake).
    #[test]
    fn process_update_boundary() {
        run(a_process_update, 0x0030_77f8, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            let s = pick(r, &[0, 1, 2, 2, 3, 0xffff_ffff]);
            put32(c, PROC + P_STATE, s);
            args(c, &[PROC]);
            stale_process(c, r);
        });
    }

    /// Running index below the count (the task's id), at the count, past it, negative.
    #[test]
    fn get_current_task_id_boundary() {
        store_v0!(t, a_get_current_task_id);
        run(t, 0x0030_79d8, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            args(c, &[PROC]);
            stale_process(c, r);
        });
    }

    /// A task running (the virtual at slot 3 gets the event), none running.
    #[test]
    fn forward_event_to_task_boundary() {
        run(a_forward_event_to_task, 0x0030_7a10, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            let ev = r.next_u32();
            args(c, &[PROC, ev]);
            stale_process(c, r);
        });
    }

    /// With and without an end script (the manager runs it), then the terminate call.
    #[test]
    fn process_end_boundary() {
        run(a_process_end, 0x0030_7d30, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            args(c, &[PROC]);
            stale_process(c, r);
        });
    }

    /// The manager answers that the process is active (the virtual at slot 6 runs) or not.
    #[test]
    fn process_complete_boundary() {
        run(a_process_complete, 0x0030_7dc8, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            args(c, &[PROC]);
            stale_process(c, r);
        });
    }

    /// Ended process (nothing); a task after the running one (it starts, the index advances);
    /// the last task (the process's `processComplete`); an index past the count.
    #[test]
    fn next_task_boundary() {
        run(a_next_task, 0x0030_7e10, SEEDS, &|c, r, _| {
            base(c, r);
            let count = pick(r, &[0, 1, 2, 3, 4]);
            let running = pick(r, &[0, 1, 2, count.wrapping_sub(1), count]);
            let state = pick(r, &[0, 1, 2, 3]);
            process(c, r, count, running, state);
            args(c, &[PROC]);
            stale_process(c, r);
        });
    }

    /// An id that matches the first, a later or no task; a running task that is valid (marked
    /// aborted or ended), at the count, past it, negative.
    fn jump_fixture(c: &mut Cpu, r: &mut Rng) {
        base(c, r);
        some_process(c, r);
        let id = pick(r, &[0, 1, 2, 3, 5, 9]);
        args(c, &[PROC, id]);
        stale_process(c, r);
    }

    #[test]
    fn jump_to_task_boundary() {
        run(a_jump_to_task, 0x0030_7ec0, SEEDS, &|c, r, _| {
            jump_fixture(c, r)
        });
    }

    /// As `jump_to_task`; the running task is ended through its virtual (slot 6).
    #[test]
    fn goto_task_boundary() {
        run(a_goto_task, 0x0030_7f58, SEEDS, &|c, r, _| {
            jump_fixture(c, r)
        });
    }

    /// With and without a local table (the table is written), zero, one and several tasks (the
    /// per-task save).
    #[test]
    fn process_save_state_boundary() {
        run(a_process_save_state, 0x0030_8038, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            args(c, &[PROC, STREAM]);
            stale_process(c, r);
        });
    }

    #[test]
    fn task_ctor_boundary() {
        store_v0!(t, a_task_ctor);
        run(t, 0x0030_8228, SEEDS, &|c, r, _| {
            base(c, r);
            for off in (0..T_SIZE).step_by(4) {
                let v = r.next_u32();
                put32(c, TASKS + off, v);
            }
            args(c, &[TASKS]);
        });
    }

    /// Random definition words: the id and 13 script ids, resolved by the faked lookup.
    #[test]
    fn task_init_boundary() {
        run(a_task_init, 0x0030_8278, SEEDS, &|c, r, _| {
            base(c, r);
            for i in 0..14 {
                let w = r.next_u32();
                let v = pick(r, &[0, 0xffff_ffff, 0x4000_0000 + i, w]);
                put32(c, DEF + 4 * i, v);
            }
            args(c, &[TASKS, PROC, DEF]);
            stale_process(c, r);
        });
    }

    /// States 0, 1, 2, 3 and others.
    #[test]
    fn task_update_boundary() {
        run(a_task_update, 0x0030_8328, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            let s = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, TASKS + T_STATE, s);
            args(c, &[TASKS]);
            stale_process(c, r);
        });
    }

    /// Already started (nothing); with a start script (the manager runs it) and without.
    #[test]
    fn task_start_boundary() {
        run(a_task_start, 0x0030_86b0, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            args(c, &[TASKS]);
            stale_process(c, r);
        });
    }

    /// Already ended (nothing); with an end script and without.
    #[test]
    fn task_stop_boundary() {
        run(a_task_stop, 0x0030_8720, SEEDS, &|c, r, _| {
            base(c, r);
            some_process(c, r);
            args(c, &[TASKS]);
            stale_process(c, r);
        });
    }

    #[test]
    fn task_save_state_boundary() {
        run(a_task_save_state, 0x0030_8760, SEEDS, &|c, r, _| {
            base(c, r);
            args(c, &[TASKS, STREAM]);
            stale_process(c, r);
        });
    }

    #[test]
    fn task_load_state_boundary() {
        run(a_task_load_state, 0x0030_8798, SEEDS, &|c, r, _| {
            base(c, r);
            args(c, &[TASKS, STREAM]);
            stale_process(c, r);
        });
    }

    /// Flags 0..3 (the object is deleted when bit 0 is set).
    #[test]
    fn man_dtor_boundary() {
        run(a_man_dtor, 0x0030_88d8, SEEDS, &|c, r, _| {
            base(c, r);
            put32(c, GAME_GP + 0xce8, MAN);
            let flags = pick(r, &[0, 1, 2, 3]);
            args(c, &[MAN, flags]);
            stale_man(c, r);
        });
    }

    /// The manager filled with random words: every cleared and set field changes.
    #[test]
    fn man_reset_boundary() {
        run(a_man_reset, 0x0030_8988, SEEDS, &|c, r, _| {
            base(c, r);
            for off in (0..0x498).step_by(4) {
                let v = r.next_u32();
                put32(c, MAN + off, v);
            }
            args(c, &[MAN]);
            stale_man(c, r);
        });
    }

    /// Some of the 50 tables set, others empty: each destroyed (flags 3) and cleared.
    #[test]
    fn man_free_local_tables_boundary() {
        run(a_man_free_local_tables, 0x0030_8a48, SEEDS, &|c, r, _| {
            base(c, r);
            for i in 0..50 {
                let v = pick(r, &[0, 0, TABLES + 0x10 * i]);
                put32(c, MAN + WM_GLOBAL_TABLES + 4 * i, v);
            }
            args(c, &[MAN]);
            stale_man(c, r);
        });
    }

    // =================================================================================
    // List 2: the manager's section/process/mission functions, the process constructor,
    // the event dispatch and the process script forwarders.
    // =================================================================================

    /// Control words of the new fakes (answers of the world queries, the list pop counter), the
    /// objects the fixtures build: the world's first object and its tables, the section
    /// descriptors, the running processes, the mission definitions, the process definitions, the
    /// game object chain, an event and the block the allocators answer.
    const NSECT: u32 = DATA + 0x5008;
    const NPROC: u32 = DATA + 0x500c;
    const NMISS: u32 = DATA + 0x5010;
    const POPS: u32 = DATA + 0x5020;
    const NSTART: u32 = DATA + 0x5024;
    const XOBJ: u32 = DATA + 0x7000;
    const XTAB: u32 = DATA + 0x7100;
    const XENT: u32 = DATA + 0x7200;
    const XWORDS: u32 = DATA + 0x7400;
    const SECARR: u32 = DATA + 0x7600;
    const PROCS: u32 = DATA + 0x7700;
    const MDEFS: u32 = DATA + 0x7900;
    const PDEFS: u32 = DATA + 0x7b00;
    const TRACK: u32 = DATA + 0x7c00;
    const GAMEP: u32 = DATA + 0x7d00;
    const G84: u32 = DATA + 0x7d40;
    const AIOBJ: u32 = DATA + 0x7d80;
    const PBACK: u32 = DATA + 0x7dc0;
    const REPLAY: u32 = DATA + 0x7de0;
    const PDEF: u32 = DATA + 0x7e00;
    const EVENT: u32 = DATA + 0x8200;
    const NEWBLK: u32 = DATA + 0x9000;
    /// The jump tables the old bodies read (from `orig/SLUS_207.72`).
    const PENDING_TABLE: u32 = 0x0048_98f0;
    const DISPATCH_TABLE: u32 = 0x0049_0000 - 0x67a0;
    /// The task's event jump table (`0x4898a0`).
    const TASK_EVENT_TABLE: u32 = 0x0049_0000 - 0x6760;

    macro_rules! fakeset {
        ($arm:ident; $(($name:ident, $shard:ident, $slot:ident, $gen:ident, $body:expr)),* $(,)?) => {
            $( fake!($name, $shard, $gen, $body); )*
            fn $arm(c: &mut Cpu) {
                let list = [$((
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name as fn(&mut Cpu),)),*];
                for (slot, f) in list {
                    hook(slot, f);
                }
                let _ = c;
            }
        };
    }

    fakeset!(arm2;
        (f2_section_count, s13, OVERRIDE_003A9800, f_003a9800__generated, |c: &mut Cpu| c.bus.read32(NSECT)),
        (f2_list_delete_all, s10, OVERRIDE_0030B1B8, f_0030b1b8__generated, |_: &mut Cpu| 0),
        (f2_list_delete_section, s10, OVERRIDE_0030B0E8, f_0030b0e8__generated, |_: &mut Cpu| 0),
        (f2_man_reset, s10, OVERRIDE_00308988, f_00308988__generated, |_: &mut Cpu| 0),
        (f2_create_local_table, s10, OVERRIDE_00308B78, f_00308b78__generated, |c: &mut Cpu| 0x0090_0000 | (a1(c) & 0xff)),
        (f2_spawn_processes, s10, OVERRIDE_00308BE0, f_00308be0__generated, |_: &mut Cpu| 0),
        (f2_unload_section, s10, OVERRIDE_00308F70, f_00308f70__generated, |_: &mut Cpu| 0),
        (f2_proc_count, s13, OVERRIDE_003A6C08, f_003a6c08__generated, |c: &mut Cpu| c.bus.read32(NPROC)),
        (f2_procs, s13, OVERRIDE_003A6C38, f_003a6c38__generated, |_: &mut Cpu| PDEFS),
        (f2_create_process, s10, OVERRIDE_003094C8, f_003094c8__generated, |_: &mut Cpu| 0),
        (f2_mission_count, s13, OVERRIDE_003A6C68, f_003a6c68__generated, |c: &mut Cpu| c.bus.read32(NMISS)),
        (f2_missions, s13, OVERRIDE_003A6C98, f_003a6c98__generated, |_: &mut Cpu| MDEFS),
        (f2_create_mission, s10, OVERRIDE_00309568, f_00309568__generated, |_: &mut Cpu| 0),
        (f2_playback_purge, s07, OVERRIDE_0026C898, f_0026c898__generated, |_: &mut Cpu| 0),
        (f2_be_instance, s01, OVERRIDE_0014DC80, f_0014dc80__generated, |_: &mut Cpu| 0x0ab0_0000),
        (f2_be_interface, s01, OVERRIDE_0014DD58, f_0014dd58__generated, |c: &mut Cpu| 0x0abd_0000 | (a1(c) & 0xff)),
        (f2_track_info, s01, OVERRIDE_00144BC0, f_00144bc0__generated, |_: &mut Cpu| TRACK),
        (f2_playback_init, s07, OVERRIDE_0026C6E8, f_0026c6e8__generated, |_: &mut Cpu| 0),
        (f2_run_setup, s10, OVERRIDE_00308DB8, f_00308db8__generated, |_: &mut Cpu| 0),
        (f2_alloc_named, s10, OVERRIDE_00317D70, f_00317d70__generated, |_: &mut Cpu| NEWBLK),
        (f2_table_ctor, s05, OVERRIDE_00224DA0, f_00224da0__generated, |c: &mut Cpu| 0x00a0_0000 + (a0(c) & 0xfff0)),
        (f2_man_lookup, s10, OVERRIDE_00309B70, f_00309b70__generated, |c: &mut Cpu| if a1(c) & 1 == 0 { 0 } else { a1(c).wrapping_mul(7) | 0x1000_0000 }),
        (f2_vm_set, s05, OVERRIDE_00226600, f_00226600__generated, |_: &mut Cpu| 0),
        (f2_vm_result, s05, OVERRIDE_002224A8, f_002224a8__generated, |_: &mut Cpu| 0),
        (f2_vm_call, s05, OVERRIDE_002224B8, f_002224b8__generated, |_: &mut Cpu| 0),
        (f2_vm_dtor, s05, OVERRIDE_00225B90, f_00225b90__generated, |_: &mut Cpu| 0),
        (f2_section_script_func, s13, OVERRIDE_003A6D18, f_003a6d18__generated, |c: &mut Cpu| { let p = a1(c); (a0(c) ^ c.bus.read32(p)) | 1 }),
        (f2_cache_free, s13, OVERRIDE_003ACC90, f_003acc90__generated, |_: &mut Cpu| 0),
        (f2_mission_command, s10, OVERRIDE_0030A868, f_0030a868__generated, |_: &mut Cpu| 0),
        (f2_audio_instance, s07, OVERRIDE_0028B180, f_0028b180__generated, |_: &mut Cpu| 0x0ab1_0000),
        (f2_audio_end, s08, OVERRIDE_0029D6E0, f_0029d6e0__generated, |_: &mut Cpu| 0),
        (f2_audio_fe, s08, OVERRIDE_0029DBB0, f_0029dbb0__generated, |_: &mut Cpu| 0),
        (f2_replay, s07, OVERRIDE_0026F7B8, f_0026f7b8__generated, |_: &mut Cpu| 0),
        (f2_playback_start, s07, OVERRIDE_0026CC48, f_0026cc48__generated, |_: &mut Cpu| 0),
        (f2_pending, s10, OVERRIDE_00309118, f_00309118__generated, |_: &mut Cpu| 0),
        (f2_pop_front, s10, OVERRIDE_0030B208, f_0030b208__generated, |c: &mut Cpu| { let n = c.bus.read32(POPS); c.bus.write32(POPS, n + 1); if n < c.bus.read32(NSTART) { PROCS + WScriptProcess::SIZE * n } else { 0 } }),
        (f2_push_front, s10, OVERRIDE_0030B260, f_0030b260__generated, |_: &mut Cpu| 0),
        (f2_start_process, s10, OVERRIDE_00309750, f_00309750__generated, |_: &mut Cpu| 0),
        (f2_dispatch_event, s10, OVERRIDE_003078C0, f_003078c0__generated, |_: &mut Cpu| 0),
        (f2_forward_event, s10, OVERRIDE_00307A10, f_00307a10__generated, |_: &mut Cpu| 0),
        (f2_process_update, s10, OVERRIDE_003077F8, f_003077f8__generated, |_: &mut Cpu| 0),
        (f2_cmdq_ctor, s10, OVERRIDE_0030C738, f_0030c738__generated, |_: &mut Cpu| 0),
        (f2_list_ctor, s10, OVERRIDE_0030B058, f_0030b058__generated, |_: &mut Cpu| 0),
        (f2_reset_collect, s10, OVERRIDE_0030C390, f_0030c390__generated, |_: &mut Cpu| 0),
        (f2_task_ctor, s10, OVERRIDE_00308228, f_00308228__generated, |_: &mut Cpu| 0),
        (f2_task_init, s10, OVERRIDE_00308278, f_00308278__generated, |_: &mut Cpu| 0),
        (f2_new_named, s10, OVERRIDE_00317E30, f_00317e30__generated, |_: &mut Cpu| NEWBLK),
    );

    /// The common world of list 2: list 1's fakes and objects, the new fakes, the world's first
    /// object and script cache, the manager's world pointer.
    fn base2(c: &mut Cpu, r: &mut Rng) {
        base(c, r);
        arm2(c);
        store32(c, WORLD, XOBJ);
        put32(c, CACHE + 4, SECARR);
        put32(c, MAN + WM_WORLD, WORLD);
    }

    /// Six section cache entries (state halfword with garbage above it: negative, 0, 1, 2, 3; the
    /// script header null or not) and a section count (zero, some, negative).
    fn sections(c: &mut Cpu, r: &mut Rng) {
        for i in 0..6 {
            let kind = pick(r, &[0xffff, 0, 1, 2, 3]);
            let hi = r.next_u32() & 0xffff_0000;
            put32(c, SECARR + CACHE_ENTRY_SIZE * i, hi | kind);
            let w = r.next_u32();
            put32(c, SECARR + CACHE_ENTRY_SIZE * i + 4, w);
            let word = pick(r, &[0, 0x55]);
            put32(c, SECARR + CACHE_ENTRY_SIZE * i + 8, word);
        }
        let n = pick(r, &[0, 1, 2, 3, 5, 0xffff_ffff]);
        put32(c, NSECT, n);
    }

    /// The game object chain (`gp - 0x848`): the mode byte, the AI object's `+0x7c`.
    fn game_chain(c: &mut Cpu, mode: u32, race: u32) {
        put32(c, GAME_GP - 0x848, GAMEP);
        put32(c, GAMEP + 0x84, G84);
        put32(c, G84 + 0x34, PBACK);
        put32(c, G84 + 0x28, REPLAY);
        put32(c, G84 + 0xc, AIOBJ);
        put32(c, AIOBJ + 0x7c, race);
        put32(c, GAME_MODE, mode);
    }

    /// Seventeen vtable slots (the process's virtuals up to `v16`): the delta (a negative one
    /// too) with garbage in the halfword above it, one fake target per slot.
    fn put_vtable17(c: &mut Cpu, r: &mut Rng, vt: u32) {
        for s in 0..17u32 {
            let delta = pick(r, &[0, 0, 8, 0x10, 0xfff8]);
            let hi = r.next_u32() & 0xffff_0000;
            put32(c, vt + 8 * s, hi | delta);
            put32(c, vt + 8 * s + 4, fakes::FAKE + 0x10 * s);
        }
    }

    /// Random words over the manager.
    fn scramble_man(c: &mut Cpu, r: &mut Rng) {
        for off in (0..0x498).step_by(4) {
            let v = r.next_u32();
            put32(c, MAN + off, v);
        }
    }

    /// [`stale_man`], and with it the six section cache entries of [`sections`] typed too.
    fn stale_man_and_sections(c: &mut Cpu, r: &mut Rng) {
        if stale_man(c, r) {
            for i in 0..6 {
                adopt_stale::<WScriptCacheEntry>(c, SECARR + CACHE_ENTRY_SIZE * i);
            }
        }
    }

    /// Section count zero, some and negative; descriptors with and without a table (kind below
    /// 2, a zero word at +8, both set): a local table is created for each that has one.
    #[test]
    fn man_create_local_tables_boundary() {
        run(a_man_create_local_tables, 0x0030_8aa0, SEEDS, &|c, r, _| {
            base2(c, r);
            sections(c, r);
            args(c, &[MAN]);
            stale_man_and_sections(c, r);
        });
    }

    /// No definitions, one, several, negative; two sections.
    #[test]
    fn man_spawn_processes_boundary() {
        run(a_man_spawn_processes, 0x0030_8be0, SEEDS, &|c, r, _| {
            base2(c, r);
            let n = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, NPROC, n);
            let section = pick(r, &[0, 1, 7]);
            args(c, &[MAN, section]);
            stale_man(c, r);
        });
    }

    #[test]
    fn man_delete_all_processes_boundary() {
        run(
            a_man_delete_all_processes,
            0x0030_8f38,
            SEEDS,
            &|c, r, _| {
                base2(c, r);
                args(c, &[MAN]);
                stale_man(c, r);
            },
        );
    }

    /// The section's table present (destroyed and cleared) or absent; sections 0, 1, 3 and the
    /// last of the 50.
    #[test]
    fn man_unload_section_boundary() {
        run(a_man_unload_section, 0x0030_8f70, SEEDS, &|c, r, _| {
            base2(c, r);
            let section = pick(r, &[0, 1, 3, 49]);
            let table = pick(r, &[0, TABLES + 0x10]);
            put32(c, MAN + WM_GLOBAL_TABLES + 4 * section, table);
            args(c, &[MAN, section]);
            stale_man(c, r);
        });
    }

    #[test]
    fn man_unload_section_and_free_boundary() {
        run(
            a_man_unload_section_and_free,
            0x0030_8fe0,
            SEEDS,
            &|c, r, _| {
                base2(c, r);
                let section = pick(r, &[0, 1, 2, 5]);
                let table = pick(r, &[0, TABLES + 0x10]);
                put32(c, MAN + WM_GLOBAL_TABLES + 4 * section, table);
                args(c, &[MAN, section]);
                stale_man(c, r);
            },
        );
    }

    /// Sections with a table (their processes are spawned) and without (unloaded), none, negative.
    #[test]
    fn man_restart_boundary() {
        run(a_man_restart, 0x0030_9030, SEEDS, &|c, r, _| {
            base2(c, r);
            sections(c, r);
            args(c, &[MAN]);
            stale_man_and_sections(c, r);
        });
    }

    /// Id -1 (0), 0, odd and even ids (the section's function through a stack word).
    #[test]
    fn man_lookup_func_boundary() {
        store_v0!(t, a_man_lookup_func);
        run(t, 0x0030_9b70, SEEDS, &|c, r, _| {
            base2(c, r);
            let w = r.next_u32();
            let id = pick(r, &[0xffff_ffff, 0, 1, 7, w]);
            args(c, &[MAN, id]);
            stale_man(c, r);
        });
    }

    /// Kinds 0 (nothing), 1..6 (each case), 7 and -1 (nothing); the request and mission fields
    /// are cleared in all of them. The jump table is written from the image.
    #[test]
    fn man_process_pending_request_boundary() {
        run(
            a_man_process_pending_request,
            0x0030_9118,
            SEEDS,
            &|c, r, _| {
                base2(c, r);
                for (i, t) in [
                    0x0030_9154u32,
                    0x0030_919c,
                    0x0030_91b8,
                    0x0030_91c4,
                    0x0030_91fc,
                    0x0030_9230,
                ]
                .into_iter()
                .enumerate()
                {
                    put32(c, PENDING_TABLE + 4 * i as u32, t);
                }
                game_chain(c, 4, 1);
                let kind = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 0xffff_ffff]);
                put32(c, MAN + WM_REQUEST, kind);
                let mission = r.next_u32();
                put32(c, MAN + WM_MISSION, mission);
                let audio = r.next_u32();
                put32(c, MAN + WM_CURRENT_MISSION, audio);
                args(c, &[MAN]);
                stale_man(c, r);
            },
        );
    }

    /// 0..2 starting processes (pushed and started), 0..3 running ones; 0..5 commands of type 0
    /// (the world lookup through a table with null and set entries) or another type, flags
    /// dispatch, forward, both or none; the update of each running process.
    #[test]
    fn man_update_boundary() {
        run(a_man_update, 0x0030_9270, SEEDS, &|c, r, _| {
            base2(c, r);
            scramble_man(c, r);
            put32(c, MAN + WM_WORLD, WORLD);
            let nrun = pick(r, &[0, 1, 2, 3]);
            for k in 0..4 {
                let next = if k + 1 < nrun {
                    PROCS + WScriptProcess::SIZE * (k + 1)
                } else {
                    0
                };
                put32(c, PROCS + WScriptProcess::SIZE * k + P_NEXT, next);
            }
            let first = if nrun > 0 { PROCS } else { 0 };
            put32(c, MAN + WScriptMan::ACTIVE_LIST, first);
            let nstart = pick(r, &[0, 1, 2]);
            put32(c, NSTART, nstart);
            put32(c, POPS, 0);
            put32(c, XOBJ + 8, XTAB);
            for k in 0..3 {
                let ent = pick(r, &[0, XENT + 0x40 * k]);
                put32(c, XTAB + 4 * k, ent);
                put32(c, XENT + 0x40 * k + 0x1c, XWORDS + 0x40 * k);
                for j in 0..4 {
                    let w = r.next_u32();
                    let v = pick(r, &[0, 0x100, w]);
                    put32(c, XWORDS + 0x40 * k + 4 * j, v);
                }
            }
            let count = pick(r, &[0, 1, 2, 3, 5]);
            put32(c, MAN + WScriptMan::EVENT_LIST, count);
            for i in 0..6 {
                let kind = pick(r, &[0, 0, 1, 5]);
                let extra = pick(r, &[0, 0x10000, 0x20000, 0x30000]);
                put32(c, MAN + 0x44 + CMD_SIZE * i, kind | extra);
                let k = pick(r, &[0, 1, 2]);
                let j = pick(r, &[0, 1, 2, 3]);
                put32(c, MAN + 0x44 + CMD_SIZE * i + 4, (j << 8) | k);
            }
            args(c, &[MAN]);
            // With the manager typed, the four processes are too (their `Next` links).
            if stale_man(c, r) {
                for k in 0..4 {
                    adopt_stale::<WScriptProcess>(c, PROCS + WScriptProcess::SIZE * k);
                }
            }
        });
    }

    /// An existing table (destroyed first) or none; a few indices.
    #[test]
    fn man_create_local_table_boundary() {
        store_v0!(t, a_man_create_local_table);
        run(t, 0x0030_8b78, SEEDS, &|c, r, _| {
            base2(c, r);
            let i = pick(r, &[0, 1, 49]);
            let table = pick(r, &[0, TABLES + 0x10]);
            put32(c, MAN + WM_GLOBAL_TABLES + 4 * i, table);
            args(c, &[MAN, i]);
            stale_man(c, r);
        });
    }

    /// Game mode 4 and not, a race (AI `+0x7c` 1) and not; no sections, some, negative; no
    /// missions, some, negative. The setup scripts run in every case.
    #[test]
    fn man_spawn_missions_boundary() {
        run(a_man_spawn_missions, 0x0030_8c60, SEEDS, &|c, r, _| {
            base2(c, r);
            let mode = pick(r, &[4, 4, 3]);
            let race = pick(r, &[1, 1, 0]);
            game_chain(c, mode, race);
            let n = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, NSECT, n);
            let m = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
            put32(c, NMISS, m);
            args(c, &[MAN]);
            stale_man(c, r);
        });
    }

    /// No sections, some; no missions, some; a definition of the current mission (skipped) and
    /// others; a setup script found (odd name: the VM runs) and not.
    #[test]
    fn man_run_mission_setup_scripts_boundary() {
        run(
            a_man_run_mission_setup_scripts,
            0x0030_8db8,
            SEEDS,
            &|c, r, _| {
                base2(c, r);
                scramble_man(c, r);
                put32(c, MAN + WM_WORLD, WORLD);
                let n = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                put32(c, NSECT, n);
                let m = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                put32(c, NMISS, m);
                let current = pick(r, &[5, 6, 7]);
                put32(c, MAN + WM_CURRENT_MISSION, current);
                for k in 0..4 {
                    let id = pick(r, &[5, 6]);
                    put32(c, MDEFS + MISSION_DEF_SIZE * k, id);
                    let name = pick(r, &[0x10, 0x11, 0x12, 0x13]);
                    put32(c, MDEFS + MISSION_DEF_SIZE * k + MISSION_DEF_NAME, name);
                }
                args(c, &[MAN]);
                stale_man(c, r);
            },
        );
    }

    /// The manager filled with random words: the fields the constructor sets change.
    #[test]
    fn man_ctor_boundary() {
        store_v0!(t, a_man_ctor);
        run(t, 0x0030_87d0, SEEDS, &|c, r, _| {
            base2(c, r);
            scramble_man(c, r);
            put32(c, GAME_GP + 0xce8, MAN ^ 0x40);
            args(c, &[MAN]);
            stale_man(c, r);
        });
    }

    /// Four argument registers passed on to `WScriptMan_CreateLocalTable` as they are.
    #[test]
    fn man_create_local_table_thunk_boundary() {
        store_v0!(t, a_man_create_local_table_thunk);
        run(t, 0x0030_8b58, SEEDS, &|c, r, _| {
            base2(c, r);
            let i = pick(r, &[0, 1, 49]);
            let (x, y) = (r.next_u32(), r.next_u32());
            args(c, &[MAN, i, x, y]);
        });
    }

    /// No tasks, one, several; process and event script ids that resolve (odd) or not (even),
    /// -1, 0; the old fields overwritten.
    #[test]
    fn process_ctor_boundary() {
        store_v0!(t, a_process_ctor);
        run(t, 0x0030_7598, SEEDS, &|c, r, _| {
            base2(c, r);
            for off in (0..0x60).step_by(4) {
                let v = r.next_u32();
                put32(c, PROC + off, v);
            }
            let id = r.next_u32();
            put32(c, PDEF + DEF_ID, id);
            let count = pick(r, &[0, 1, 2, 3]);
            put32(c, PDEF + DEF_NUM_TASKS, count);
            put32(c, PDEF + DEF_TASKS, DATA + 0x7f00);
            for k in 0..13 {
                let w = r.next_u32();
                let v = pick(r, &[0, 0xffff_ffff, 1, 2, 3, w]);
                put32(c, PDEF + DEF_SCRIPT_IDS + 4 * k, v);
            }
            let section = r.next_u32();
            args(c, &[PROC, MAN, section, PDEF]);
        });
    }

    /// Event kinds 0..9 (each slot; kind 3 stores and clears the manager's event word and gets
    /// the method address in `a1`), 10, 11 and 0xffff (nothing); vtable deltas with garbage above.
    #[test]
    fn process_dispatch_event_boundary() {
        run(
            a_process_dispatch_event,
            0x0030_78c0,
            SEEDS,
            &|c, r, seed| {
                base2(c, r);
                for (i, t) in [
                    0x0030_78f8u32,
                    0x0030_7908,
                    0x0030_7918,
                    0x0030_7928,
                    0x0030_7954,
                    0x0030_7964,
                    0x0030_7974,
                    0x0030_7984,
                    0x0030_7994,
                    0x0030_79b0,
                ]
                .into_iter()
                .enumerate()
                {
                    put32(c, DISPATCH_TABLE + 4 * i as u32, t);
                }
                some_process(c, r);
                put_vtable17(c, r, PVT);
                let w = r.next_u32();
                put32(c, MAN + WM_EVENT_ARG, w);
                let kind = if seed % 4 == 3 {
                    pick(r, &[10, 11, 0xffff])
                } else {
                    seed % 10
                };
                let hi = r.next_u32() & 0xffff_0000;
                put32(c, EVENT, hi | kind);
                let payload = r.next_u32();
                put32(c, EVENT + 4, payload);
                args(c, &[PROC, EVENT]);
                stale_process(c, r);
                stale_man(c, r);
            },
        );
    }

    /// The script at `off` set (the manager's `CallProcessFunc` runs) or null.
    fn forwarder_fixture(c: &mut Cpu, r: &mut Rng) {
        base2(c, r);
        some_process(c, r);
        for off in [0x34, 0x38, 0x3c, 0x40] {
            let s = pick(r, &[0, 0x4000_0001]);
            put32(c, PROC + off, s);
        }
        args(c, &[PROC]);
        stale_process(c, r);
    }

    #[test]
    fn process_v07_boundary() {
        run(a_process_v07, 0x0030_7a60, SEEDS, &|c, r, _| {
            forwarder_fixture(c, r)
        });
    }

    #[test]
    fn process_v08_boundary() {
        run(a_process_v08, 0x0030_7a90, SEEDS, &|c, r, _| {
            forwarder_fixture(c, r)
        });
    }

    #[test]
    fn process_v09_boundary() {
        run(a_process_v09, 0x0030_7ac0, SEEDS, &|c, r, _| {
            forwarder_fixture(c, r)
        });
    }

    #[test]
    fn process_v10_boundary() {
        run(a_process_v10, 0x0030_7af0, SEEDS, &|c, r, _| {
            forwarder_fixture(c, r)
        });
    }

    // =================================================================================
    // List 3: the process/task script forwarders, the process's lookup, the task's event
    // dispatch.
    // =================================================================================

    /// The process's script slots (`+0x28..+0x5c`) set or null: the manager's `CallProcessFunc`
    /// runs for a set one.
    fn forwarder3_fixture(c: &mut Cpu, r: &mut Rng) {
        base2(c, r);
        some_process(c, r);
        for off in (0x28..0x5c).step_by(4) {
            let s = pick(r, &[0, 0x4000_0001 + off]);
            put32(c, PROC + off, s);
        }
        args(c, &[PROC]);
        stale_process(c, r);
    }

    /// The task's script slots (`+0x8..+0x3c`) set or null: the manager's `CallTaskFunc` runs for
    /// a set one (through the task's process).
    fn task_forwarder_fixture(c: &mut Cpu, r: &mut Rng) {
        base2(c, r);
        some_process(c, r);
        for off in (0x8..0x3c).step_by(4) {
            let s = pick(r, &[0, 0x4000_0001 + off]);
            put32(c, TASKS + off, s);
        }
        args(c, &[TASKS]);
        stale_process(c, r);
    }

    macro_rules! forwarder3_tests {
        ($($name:ident, $gen:ident, $adapter:ident, $entry:expr, $fix:ident;)*) => {
            $(
                #[test]
                fn $name() {
                    run(
                        $adapter,
                        $entry,
                        SEEDS,
                        &|c, r, _| $fix(c, r),
                    );
                }
            )*
        };
    }

    // Each: the script set (the callee runs with the manager, the object and the script) and
    // null (no call). All branches are reached.
    forwarder3_tests! {
        process_v11_boundary, f_00307b20__generated, a_process_v11, 0x0030_7b20, forwarder3_fixture;
        process_v12_boundary, f_00307b50__generated, a_process_v12, 0x0030_7b50, forwarder3_fixture;
        process_v13_boundary, f_00307b80__generated, a_process_v13, 0x0030_7b80, forwarder3_fixture;
        process_v14_boundary, f_00307bb0__generated, a_process_v14, 0x0030_7bb0, forwarder3_fixture;
        process_v15_boundary, f_00307be0__generated, a_process_v15, 0x0030_7be0, forwarder3_fixture;
        process_v16_boundary, f_00307c10__generated, a_process_v16, 0x0030_7c10, forwarder3_fixture;
        process_v05_boundary, f_00307d00__generated, a_process_v05, 0x0030_7d00, forwarder3_fixture;
        task_v07_boundary, f_003084d0__generated, a_task_v07, 0x0030_84d0, task_forwarder_fixture;
        task_v08_boundary, f_00308500__generated, a_task_v08, 0x0030_8500, task_forwarder_fixture;
        task_v09_boundary, f_00308530__generated, a_task_v09, 0x0030_8530, task_forwarder_fixture;
        task_v10_boundary, f_00308560__generated, a_task_v10, 0x0030_8560, task_forwarder_fixture;
        task_v11_boundary, f_00308590__generated, a_task_v11, 0x0030_8590, task_forwarder_fixture;
        task_v12_boundary, f_003085c0__generated, a_task_v12, 0x0030_85c0, task_forwarder_fixture;
        task_v13_boundary, f_003085f0__generated, a_task_v13, 0x0030_85f0, task_forwarder_fixture;
        task_v14_boundary, f_00308620__generated, a_task_v14, 0x0030_8620, task_forwarder_fixture;
        task_v15_boundary, f_00308650__generated, a_task_v15, 0x0030_8650, task_forwarder_fixture;
        task_v16_boundary, f_00308680__generated, a_task_v16, 0x0030_8680, task_forwarder_fixture;
        task_run_update_handler_boundary, f_003086f0__generated, a_task_run_update_handler, 0x0030_86f0, task_forwarder_fixture;
    }

    /// The manager's lookup through the process's manager: ids odd and even (the faked
    /// `WScriptMan_LookupFunc` answers by `id & 1`), the result in `v0`.
    #[test]
    fn process_lookup_func_boundary() {
        store_v0!(t, a_process_lookup_func);
        run(t, 0x0030_8018, SEEDS, &|c, r, _| {
            base2(c, r);
            some_process(c, r);
            let w = r.next_u32();
            let id = pick(r, &[0, 1, 2, 7, w]);
            args(c, &[PROC, id]);
            stale_process(c, r);
        });
    }

    /// Task states 2 (dispatch) and others (nothing); event kinds 0..9 (each slot; kind 3 stores
    /// and clears the manager's event word and gets the method address in `a1`), 10, 11 and
    /// 0xffff (nothing). The jump table is written from the image.
    #[test]
    fn task_handle_event_boundary() {
        run(a_task_handle_event, 0x0030_83a0, SEEDS, &|c, r, seed| {
            base2(c, r);
            for (i, t) in [
                0x0030_83e8u32,
                0x0030_83f8,
                0x0030_8408,
                0x0030_8418,
                0x0030_844c,
                0x0030_845c,
                0x0030_846c,
                0x0030_847c,
                0x0030_848c,
                0x0030_84a8,
            ]
            .into_iter()
            .enumerate()
            {
                put32(c, TASK_EVENT_TABLE + 4 * i as u32, t);
            }
            some_process(c, r);
            put_vtable17(c, r, TVT);
            let state = if seed % 5 == 4 {
                pick(r, &[0, 1, 3, 0xffff_ffff])
            } else {
                2
            };
            put32(c, TASKS + T_STATE, state);
            let w = r.next_u32();
            put32(c, MAN + WM_EVENT_ARG, w);
            let kind = if seed % 4 == 3 {
                pick(r, &[10, 11, 0xffff])
            } else {
                seed % 10
            };
            let hi = r.next_u32() & 0xffff_0000;
            put32(c, EVENT, hi | kind);
            let payload = r.next_u32();
            put32(c, EVENT + 4, payload);
            args(c, &[TASKS, EVENT]);
            stale_process(c, r);
            stale_man(c, r);
        });
    }

    // =================================================================================
    // List 4: the replay state loader and the process activation step.
    // =================================================================================

    fakeset!(arm4;
        (f4_activate, s10, OVERRIDE_00309A60, f_00309a60__generated, |_: &mut Cpu| 0),
        (f4_luno_read, s05, OVERRIDE_002259A8, f_002259a8__generated, |_: &mut Cpu| 0),
        (f4_task_load, s10, OVERRIDE_00308798, f_00308798__generated, |_: &mut Cpu| 0),
    );

    /// List 2's world plus the fakes of list 4, and the stack window zeroed (the old body reads
    /// stack words it never writes: the `has` word).
    fn base4(c: &mut Cpu, r: &mut Rng) {
        base2(c, r);
        arm4(c);
        for k in 1..=64u32 {
            put32(c, crate::difftest::SP - 4 * k, 0);
        }
    }

    /// No tasks, one, several, negative; with and without an old local table; the `has` word
    /// (read from the stream's stack buffer, which the faked `Read` leaves alone) zero or not:
    /// the new table is built, allocated and read from the stream. The old frame keeps it at
    /// `sp - 0x60`, the typed one at `sp - 0x10`: both are written.
    #[test]
    fn process_load_state_boundary() {
        run(a_process_load_state, 0x0030_8118, SEEDS, &|c, r, seed| {
            base4(c, r);
            some_process(c, r);
            let n = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, PROC + P_NUM_TASKS, n);
            if seed % 2 == 0 {
                put32(c, crate::difftest::SP - 0x60, 1);
                put32(c, crate::difftest::SP - 0x10, 1);
            }
            let a3 = r.next_u32();
            args(c, &[PROC, STREAM]);
            c.g[A3][0] = sx(a3);
            stale_process(c, r);
        });
    }

    /// No script (`+0x28`) or one; an old local table or none; no tasks, some, negative (the
    /// first task's `start` virtual runs when the count is positive).
    #[test]
    fn process_v04_boundary() {
        run(a_process_v04, 0x0030_7c40, SEEDS, &|c, r, _| {
            base4(c, r);
            some_process(c, r);
            let n = pick(r, &[0, 1, 2, 3, 4, 0xffff_ffff]);
            put32(c, PROC + P_NUM_TASKS, n);
            let running = pick(r, &[0, 1, 5, 0xffff_ffff]);
            put32(c, PROC + P_RUNNING_TASK, running);
            let script = pick(r, &[0, 0x4000_0001]);
            put32(c, PROC + 0x28, script);
            args(c, &[PROC]);
            stale_process(c, r);
        });
    }
}
