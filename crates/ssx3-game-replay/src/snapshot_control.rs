//! The replay's snapshot list and the calls that stop, cancel and finish a replay, native.
//!
//! Registers a call does not set reach the callee as they came in, and `v0` holds what the
//! original has in it at that point, so a callee that sets no result hands the same value on.
//! Pointers are whole 64-bit registers where the original passes them on as such.
//!
//! Left out on purpose: cycle charges, the saved registers, the scratch registers, the stack
//! frames (nothing reads them) and event delivery in the two-slot loop.

use crate::abi::{arg, arg64};
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::replay::{
    FRAME_LIST_AT, FREE_FRAME_LIST_AT, read_frame, read_frame_list, read_replay, replay_state,
    with_replay,
};

/// `void RunList_Seek(RunList* list, void* position)`.
const RUN_LIST_SEEK: u32 = 0x0026_d4d8;
/// `void WorldStateStream_Reset(Snapshot* snapshot)`.
const STREAM_RESET: u32 = 0x0026_d628;
/// `void SnapshotList_PushBack(SnapshotList* list, Snapshot* snapshot)`.
const LIST_PUSH_BACK: u32 = 0x0026_e5d0;
/// `void SnapshotList_Remove(SnapshotList* list, Snapshot* snapshot)`.
const LIST_REMOVE: u32 = 0x0026_e608;
/// `Snapshot* SnapshotList_FindByFrame(SnapshotList* list, int frame)`.
const LIST_FIND_BY_FRAME: u32 = 0x0026_e6a0;
/// `void Replay_SetState(Replay* replay, int state)`.
const SET_STATE: u32 = 0x0026_f4a0;
/// `void Replay_EndPlayback(Replay* replay)`.
const END_PLAYBACK: u32 = 0x0026_f980;

/// The two states of playback, in which nothing is being recorded, and the state of a replay that
/// has finished.
const PLAYBACK_STATES: [u32; 2] = [0xe, 0xf];
const STATE_FINISHED: u64 = 0xd;

/// The game module's address, below the global pointer, and the way from the module to the flag
/// that calls a waiting instant replay off.
const GAME_MODULE_BELOW_GP: u32 = 0x848;
const MODULE_WORLD: u32 = 0x84;

/// A field's address as the original computes it, for a register.
fn field(replay: u64, offset: u32) -> u64 {
    sx((replay as u32).wrapping_add(offset))
}

/// `void Replay_AddSnapshot(Replay* replay, Snapshot* snapshot)` (0x26d740). `a1` must still
/// hold the snapshot, which goes on in it.
fn add_snapshot(c: &mut Cpu, replay: u64) -> Flow {
    c.g[A0][0] = field(replay, FRAME_LIST_AT);
    call_ptr(c, LIST_PUSH_BACK, JOB_RA)
}

/// `Snapshot* Replay_FindSnapshot(Replay* replay, int frame)` (0x26e448). `a1` must still
/// hold the frame, which goes on in it. The snapshot comes back as a whole register.
fn find_snapshot(c: &mut Cpu, replay: u64) -> Result<u64, Unwound> {
    c.g[A0][0] = field(replay, FRAME_LIST_AT);
    call_ptr(c, LIST_FIND_BY_FRAME, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `bool Replay_StopRecording(Replay* replay)` (0x26fa50): ask for the end of the recording,
/// unless a replay is playing. Returns true either way.
fn stop_recording(c: &mut Cpu, replay: u32) -> bool {
    if !PLAYBACK_STATES.contains(&replay_state(c, replay)) {
        with_replay(c, replay, |r| r.end_replay = 1);
    }
    true
}

/// `void Replay_FreeSnapshot(Replay* replay, Snapshot* snapshot)` (0x270238): move a snapshot to
/// the free list and empty its stream.
fn free_snapshot(c: &mut Cpu, replay: u64, snapshot: u64) -> Flow {
    let frames = field(replay, FRAME_LIST_AT);
    icall(c, LIST_REMOVE, &Args::whole(&[frames, snapshot]))?;
    icall(c, STREAM_RESET, &Args::whole(&[snapshot]))?;
    let free = field(replay, FREE_FRAME_LIST_AT);
    icall(c, LIST_PUSH_BACK, &Args::whole(&[free, snapshot])).map(|_| ())
}

/// `void Replay_SeekToSnapshot(Replay* replay, Snapshot* snapshot)` (0x2702f8): playback goes on
/// from the start of `snapshot`, or of the first one when it is null. Both run lists follow. The
/// second list is read after the first one has moved.
fn seek_to_snapshot(c: &mut Cpu, replay: u32, snapshot: u64) -> Flow {
    with_replay(c, replay, |r| r.next_frame = 0);
    let current = if snapshot != 0 {
        snapshot as u32
    } else {
        read_frame_list(c, replay.wrapping_add(FRAME_LIST_AT), |l| l.tail)
    };
    with_replay(c, replay, |r| r.playback_frame = current);
    let start = read_frame(c, current, |f| f.frame_start_tick);
    with_replay(c, replay, |r| r.playback_tick = start);
    for i in 0..2 {
        let list = sx(read_replay(c, replay, |r| r.input_cache[i]));
        c.g[V0][0] = list;
        if list != 0 {
            let tick = read_replay(c, replay, |r| r.playback_tick);
            icall(c, RUN_LIST_SEEK, &Args::whole(&[list, sx(tick as u32)]))?;
        }
    }
    Ok(())
}

/// `void Replay_CancelInstantReplay(Replay* replay)` (0x270628): a waiting instant replay is
/// called off when the race does not allow one. With one waiting, `v0` is left holding the
/// module's world.
fn cancel_instant_replay(c: &mut Cpu, replay: u32) {
    if read_replay(c, replay, |r| r.instant_replay_frame) == 0 {
        return;
    }
    let module = Addr((c.g[GP][0] as u32).wrapping_sub(GAME_MODULE_BELOW_GP)).read_u32(c);
    let world = Addr(module).off(MODULE_WORLD).read_u32(c);
    c.g[V0][0] = sx(world);
    let race = c.read_object::<GameModule, _>(world, |g| g.ai);
    if c.read_object::<Ai, _>(race, |a| a.players_allocated) == 1 {
        with_replay(c, replay, |r| r.instant_replay_frame = 0);
    }
}

/// `void Replay_Finish(Replay* replay)` (0x2706f0). The end of playback gets the replay in `a0`
/// (where the original leaves it) and `a1`..`a3` as they came in.
fn finish(c: &mut Cpu, replay: u64) -> Flow {
    let playing = read_replay(c, replay as u32, |r| r.auto_replay);
    c.g[V0][0] = sx(playing);
    if playing != 0 {
        icall(c, END_PLAYBACK, &Args::whole(&[replay]))?;
    }
    icall(c, SET_STATE, &Args::whole(&[replay, STATE_FINISHED])).map(|_| ())
}

/// Return to the caller at `ra`; an unwind leaves the machine as it is.
fn done(c: &mut Cpu, ra: u64, flow: Flow) {
    if flow.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_add_snapshot(c: &mut Cpu) {
    adapt(c, e_add_snapshot)
}

fn e_add_snapshot(c: &mut Cpu, a: &Args) -> Done {
    add_snapshot(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_find_snapshot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let flow = find_snapshot(c, arg64(c, 0)).map(|snapshot| c.g[V0][0] = snapshot);
    done(c, ra, flow);
}

fn a_stop_recording(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c.g[V0][0] = stop_recording(c, arg(c, 0)) as u64;
    done(c, ra, Ok(()));
}

fn a_free_snapshot(c: &mut Cpu) {
    adapt(c, e_free_snapshot)
}

fn e_free_snapshot(c: &mut Cpu, a: &Args) -> Done {
    free_snapshot(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_seek_to_snapshot(c: &mut Cpu) {
    adapt(c, e_seek_to_snapshot)
}

fn e_seek_to_snapshot(c: &mut Cpu, a: &Args) -> Done {
    seek_to_snapshot(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_cancel_instant_replay(c: &mut Cpu) {
    let ra = c.g[RA][0];
    cancel_instant_replay(c, arg(c, 0));
    done(c, ra, Ok(()));
}

fn a_finish(c: &mut Cpu) {
    adapt(c, e_finish)
}

fn e_finish(c: &mut Cpu, a: &Args) -> Done {
    finish(c, a.d(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// Replay_StopRecording called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_recording(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026fa50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_recording)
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
        c.g[V0][0] = stop_recording(c, x0) as u64;
        done(c, ra, Ok(()));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_CancelInstantReplay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cancel_instant_replay(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270628;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cancel_instant_replay)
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
        cancel_instant_replay(c, x0);
        done(c, ra, Ok(()));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_FreeSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_snapshot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00270238;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_snapshot)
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
        let ra = c.g[RA][0];
        let flow = free_snapshot(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done(c, ra, flow);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SeekToSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_seek_to_snapshot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002702f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_seek_to_snapshot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let flow = seek_to_snapshot(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done(c, ra, flow);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_Finish called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_finish(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002706f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_finish)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let flow = finish(c, ssx3_ee_rt::cpu::sx(x0));
        done(c, ra, flow);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_AddSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_snapshot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026d740;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_snapshot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let flow = add_snapshot(c, ssx3_ee_rt::cpu::sx(x0));
        done(c, ra, flow);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_FindSnapshot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_snapshot(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_snapshot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let flow = find_snapshot(c, ssx3_ee_rt::cpu::sx(x0)).map(|snapshot| c.g[V0][0] = snapshot);
        done(c, ra, flow);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_d740, a_add_snapshot, "Replay_AddSnapshot"),
    (0x0026_e448, a_find_snapshot, "Replay_FindSnapshot"),
    (0x0026_fa50, a_stop_recording, "Replay_StopRecording"),
    (0x0027_0238, a_free_snapshot, "Replay_FreeSnapshot"),
    (0x0027_02f8, a_seek_to_snapshot, "Replay_SeekToSnapshot"),
    (
        0x0027_0628,
        a_cancel_instant_replay,
        "Replay_CancelInstantReplay",
    ),
    (0x0027_06f0, a_finish, "Replay_Finish"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, store32};
    use ssx3_game_base::replay::{adopt_replay, adopt_replay_frame};

    const RACE_NO_REPLAY: u32 = 0x7c;
    // The replay's words the fixtures and fakes touch.
    const R_STATE: u32 = 0x0;
    const R_LIVE_LIST: u32 = 0x3b0;
    const R_INSTANT_PENDING: u32 = 0x3d4;
    const R_PLAYBACK_TICK: u32 = 0x484;
    const R_PLAYBACK_FRAME: u32 = 0x488;
    const R_CACHES: [u32; 2] = [0x48c, 0x490];
    const R_NEXT_FRAME: u32 = 0x604;
    const R_AUTO_REPLAY: u32 = 0x61c;

    const WORLD_RACE: u32 = 0xc;

    const SEEDS: u32 = 600;
    /// The fakes' gate, their call counter, the call index one unwinds at (all ones: none), what
    /// the wrappers keep, and by call index the answers and the journal.
    const GATE: u32 = DATA + 0x8380;
    const COUNTER: u32 = GATE + 0x4;
    const UNWIND_AT: u32 = GATE + 0x8;
    const RESULT: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x40;
    const JOURNAL: u32 = GATE + 0x100;
    const MAGIC: u32 = 0x5e0a_4c25;
    /// The answer that leaves `v0` as the caller had it.
    const KEEP_V0: u64 = 0x5e0a_4c4c_5e0a_4c4c;

    /// A result left alone, null, small, negative, zero under junk, and junk.
    const ANSWER_SCRIPT: [u64; 6] = [
        KEEP_V0,
        0,
        1,
        0xffff_ffff_8000_1234,
        0x1234_5678_0000_0000,
        0x0102_0304_a5b6_c7d8,
    ];

    /// Where playback stands. The first seek also moves the tick and replaces the second list, so
    /// that a value read too early shows.
    fn probe(c: &mut Cpu, target: u32) -> [u32; 3] {
        // The typed side may hold the replay's words in its objects: the raw reads and writes
        // below see them only after a flush, and the writes go into the live object.
        c.flush_objects();
        let words =
            [R_NEXT_FRAME, R_PLAYBACK_FRAME, R_PLAYBACK_TICK].map(|f| c.bus.read32(REPLAY + f));
        if target == RUN_LIST_SEEK && c.bus.read32(COUNTER) == 1 {
            let list = c.bus.read32(SECOND_LIST);
            store32(c, REPLAY + R_CACHES[1], list);
            store32(c, REPLAY + R_PLAYBACK_TICK, !words[2]);
        }
        words
    }

    /// The frames below the fixture's `sp`, and `sp` itself: where a callee's `sp` is. The old
    /// body lowers `sp` by its frame, the typed side keeps no frame, so a callee's `sp` counts
    /// as one token.
    const STACK: std::ops::Range<u32> = crate::difftest::SP - 0x4000..crate::difftest::SP + 1;
    /// What [`keep`] records for `sp` after an unwind (the old body leaves its frame open).
    const UNWOUND_SP: u64 = 0x5ac_0000_0000_5ac;

    /// Keep the whole `v0`, `sp` and `pc` a function ends with, returned or unwound (`sp` only
    /// when it returned).
    fn keep(c: &mut Cpu, f: GuestFn) {
        let ra = c.g[RA][0] as u32;
        f(c);
        let sp = if c.pc == ra { c.g[SP][0] } else { UNWOUND_SP };
        let ends = [c.g[V0][0], sp, c.pc as u64];
        for (i, v) in ends.into_iter().enumerate() {
            c.bus.write64(RESULT + 8 * i as u32, v);
        }
    }

    /// Journal the call: its entry `pc`, every whole register a callee may read and the words of
    /// [`probe`]. Then clobber the caller-saved registers, answer from the script, and return or
    /// unwind.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let mut registers = [V0, A0, A1, A2, A3, T0, T1, T2, T3, SP].map(|r| c.g[r][0]);
        registers[9] = crate::difftest::vectors::value_or_stack(registers[9], &STACK);
        let probes = probe(c, target).map(u64::from);
        let entry = [target as u64, c.pc as u64];
        let journal = entry.into_iter().chain(registers).chain(probes);
        for (i, v) in journal.enumerate() {
            c.bus.write64(JOURNAL + 0x80 * n + 8 * i as u32, v);
        }
        for r in [
            AT, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ] {
            c.g[r][0] = fakes::mix((n << 8 | r as u32) as u64);
        }
        let v = c.bus.read64(ANSWERS + 8 * n);
        if v != KEEP_V0 {
            c.g[V0][0] = v;
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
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
        (fake_seek, RUN_LIST_SEEK, ssx3_ee::s07::OVERRIDE_0026D4D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reset, STREAM_RESET, ssx3_ee::s07::OVERRIDE_0026D628, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_push_back, LIST_PUSH_BACK, ssx3_ee::s07::OVERRIDE_0026E5D0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_remove, LIST_REMOVE, ssx3_ee::s07::OVERRIDE_0026E608, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_find, LIST_FIND_BY_FRAME, ssx3_ee::s07::OVERRIDE_0026E6A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_set_state, SET_STATE, ssx3_ee::s07::OVERRIDE_0026F4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_end_playback, END_PLAYBACK, ssx3_ee::s07::OVERRIDE_0026F980, ssx3_game_base::difftest::fakes::deleted_body),
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register with `v` in its low word and junk above.
    fn junk_above(r: &mut Rng, v: u32) -> u64 {
        (r.next_u32() as u64) << 32 | v as u64
    }

    /// A machine at `entry` with the fakes armed, scripted answers and the unwinding call by
    /// seed, then `fix`.
    fn scripted(entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) -> impl Fn(&mut Cpu, u32) + '_ {
        move |c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            c.bus.write32(COUNTER, 0);
            for i in 0..4 {
                let v = pick(&mut r, &ANSWER_SCRIPT);
                c.bus.write64(ANSWERS + 8 * i, v);
            }
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, u32::MAX, 1, 2][seed as usize % 5]);
            fix(c, &mut r, seed);
        }
    }

    const REPLAY: u32 = DATA + 0x1_0014;
    const SNAPSHOT: u32 = DATA + 0x1_1028;
    const FIRST_SNAPSHOT: u32 = DATA + 0x1_113c;
    const LIST: u32 = DATA + 0x1_2054;
    /// What the first seek stores as the second run list.
    const SECOND_LIST: u32 = DATA + 0x1_3000;

    /// Two pointers with junk above them, as the arguments.
    fn replay_and_snapshot(c: &mut Cpu, r: &mut Rng, _: u32) {
        fill(c, r, REPLAY, 0x190);
        c.g[A0][0] = junk_above(r, REPLAY);
        c.g[A1][0] = junk_above(r, SNAPSHOT);
    }

    /// On every other seed the typed side adopts the replay and the frames the fixture uses; the
    /// harness releases them for the old body. Called last, after the fixture's raw writes.
    fn adopt_on_even(c: &mut Cpu, seed: u32, frames: &[u32]) {
        if seed % 2 == 0 {
            adopt_replay(c, REPLAY);
            for &frame in frames {
                adopt_replay_frame(c, frame);
            }
        }
    }

    fn compare(typed: GuestFn, entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, 2 * SEEDS, &scripted(entry, fix));
    }

    #[test]
    fn add_snapshot_boundary() {
        compare(|c| keep(c, a_add_snapshot), 0x0026_d740, &|c, r, seed| {
            replay_and_snapshot(c, r, seed);
            adopt_on_even(c, seed, &[SNAPSHOT]);
        });
    }

    #[test]
    fn find_snapshot_boundary() {
        compare(|c| keep(c, a_find_snapshot), 0x0026_e448, &|c, r, seed| {
            replay_and_snapshot(c, r, seed);
            adopt_on_even(c, seed, &[SNAPSHOT]);
        });
    }

    #[test]
    fn free_snapshot_boundary() {
        compare(|c| keep(c, a_free_snapshot), 0x0027_0238, &|c, r, seed| {
            replay_and_snapshot(c, r, seed);
            adopt_on_even(c, seed, &[SNAPSHOT]);
        });
    }

    /// Every state from 0 to 17 and words that only a wrong width takes for a playback state.
    #[test]
    fn stop_recording_boundary() {
        fakes::boundary_mapped(
            |c| keep(c, a_stop_recording),
            SEEDS,
            &scripted(0x0026_fa50, &|c, r, seed| {
                replay_and_snapshot(c, r, seed);
                let state = match seed % 20 {
                    18 => 0x8000_000e,
                    19 => u32::MAX,
                    n => n,
                };
                c.bus.write32(REPLAY + R_STATE, state);
                adopt_on_even(c, seed, &[]);
            }),
            fakes::kernel_map,
            &[],
        );
    }

    /// The given snapshot or the first one, both run lists present or not, the second one
    /// appearing or going away during the first seek, and either seek unwinding.
    #[test]
    fn seek_to_snapshot_boundary() {
        compare(
            |c| keep(c, a_seek_to_snapshot),
            0x0027_02f8,
            &|c, r, seed| {
                replay_and_snapshot(c, r, seed);
                fill(c, r, SNAPSHOT, 0x10);
                fill(c, r, FIRST_SNAPSHOT, 0x10);
                c.bus.write32(REPLAY + R_LIVE_LIST, FIRST_SNAPSHOT);
                for list in R_CACHES
                    .map(|f| REPLAY + f)
                    .into_iter()
                    .chain([SECOND_LIST])
                {
                    let v = pick(r, &[0, LIST, LIST + 0x40, 0x8000_0000]);
                    c.bus.write32(list, v);
                }
                let given = c.g[A1][0];
                c.g[A1][0] = pick(r, &[0, SNAPSHOT as u64, given, 1 << 32]);
                adopt_on_even(c, seed, &[SNAPSHOT, FIRST_SNAPSHOT]);
            },
        );
    }

    /// A waiting replay or none, and a race that forbids it, allows it or holds another word.
    /// Two fixed cases come back every few seeds: a waiting replay and no saved frame in the word
    /// before, as the game has it, and a waiting word of 4.
    #[test]
    fn cancel_instant_replay_boundary() {
        const MODULE: u32 = DATA + 0x1_4000;
        const WORLD: u32 = DATA + 0x1_5000;
        const RACE: u32 = DATA + 0x1_6000;
        const R_SAVED_FRAME: u32 = 0x3d0;
        fakes::boundary_mapped(
            |c| keep(c, a_cancel_instant_replay),
            SEEDS,
            &scripted(0x0027_0628, &|c, r, seed| {
                replay_and_snapshot(c, r, seed);
                for at in [MODULE, WORLD, RACE] {
                    fill(c, r, at, 0x30);
                }
                c.bus.write32(GAME_GP - GAME_MODULE_BELOW_GP, MODULE);
                c.bus.write32(MODULE + MODULE_WORLD, WORLD);
                c.bus.write32(WORLD + WORLD_RACE, RACE);
                let forbids = pick(r, &[0, 1, 1, 2, 0x8000_0001, u32::MAX]);
                let saved = pick(r, &[0, 1, 0x0080_1104]);
                let pending = pick(r, &[0, 1, 0x8000_0000]);
                let (forbids, saved, pending) = match seed % 8 {
                    0 => (1, 0, 0x0080_1104),
                    1 => (1, saved, 4),
                    2 => (1, 0x0080_1104, 0),
                    _ => (forbids, saved, pending),
                };
                c.bus.write32(RACE + RACE_NO_REPLAY, forbids);
                c.bus.write32(REPLAY + R_SAVED_FRAME, saved);
                c.bus.write32(REPLAY + R_INSTANT_PENDING, pending);
                adopt_on_even(c, seed, &[]);
            }),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn finish_boundary() {
        compare(|c| keep(c, a_finish), 0x0027_06f0, &|c, r, seed| {
            replay_and_snapshot(c, r, seed);
            let playing = pick(r, &[0, 1, 0x8000_0000]);
            c.bus.write32(REPLAY + R_AUTO_REPLAY, playing);
            adopt_on_even(c, seed, &[]);
        });
    }
}
