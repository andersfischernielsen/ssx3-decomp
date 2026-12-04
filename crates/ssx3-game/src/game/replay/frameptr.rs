//! `src/replay/frameptr.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Unwound;
pub(crate) use crate::game::dirtysock::tagsunk::sw;
pub(crate) use crate::game::render::particle::at;
pub(crate) use crate::game::scripter::ssxscriptengine::p as p_4;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {

    pub(crate) use crate::game::dirtysock::tagsunk::callee::REPLAY_FREE_SNAPSHOT;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::REPLAY_RESTORE_SNAPSHOT;

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::REPLAY_STREAM_REWIND_READ;
}

// ---------------------------------------------------------------------------
// Replay stream.

// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Replay.

// ---------------------------------------------------------------------------
// World / replay streams.

/// `void Replay_RestoreResumeSnapshot(Replay* self)` (0x26f850): restore the
/// resume snapshot, then free it.
pub fn replay_restore_resume_snapshot(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        c.g[A1][0] = c.lw(at(c, S0, 0x3d0));
        if c.g[A1][0] == 0 {
            frame.restore(c, S0, 0x10);
        } else {
            c.cycles += 7;
            callee::REPLAY_RESTORE_SNAPSHOT.call(c, 0x0026_f874)?;
            c.g[A1][0] = c.lw(at(c, S0, 0x3d0));
            c.g[A0][0] = c.g[S0][0];
            callee::REPLAY_FREE_SNAPSHOT.call(c, 0x0026_f880)?;
            sw(c, r32(c, S0), 0x3d0, 0);
            frame.restore(c, S0, 0x10);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Replay.

// ---------------------------------------------------------------------------
// Replay.

/// `int ReplayStream_Decompress(ReplayStream* self, u8** pp, u8* src)`
/// (0x26eab8): decode one compressed frame: header, body, then rewind the
/// read pointer.
pub fn replay_stream_decompress(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 35;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S1, 0x20);
        c.g[S1][0] = c.g[A0][0];
        c.g[A1][0] = c.g[A2][0];
        frame.save_ra(c, 0x10);
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 4;
        call_ptr(c, 0x003e_6574, 0x0026_eae0)?;
        c.g[A1][0] = Addr(r32(c, S0)).lw(c);
        c.g[A0][0] = c.g[SP][0] | 4;
        c.g[A2][0] = 4;
        call_ptr(c, 0x003e_6574, 0x0026_eaf0)?;
        c.g[A0][0] = Addr(r32(c, S0)).lw(c);
        c.g[A1][0] = 0;
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(4));
        Addr(r32(c, S0)).sw(c, c.g[A0][0]);
        c.g[A2][0] = Addr(p_4(r32(c, S1), 4)).lw(c);
        call_ptr(c, 0x002c_85a0, 0x0026_eb08)?;
        c.g[V1][0] = Addr(p_4(r32(c, SP), 4)).lw(c);
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = Addr(r32(c, S0)).lw(c);
        c.g[A1][0] = sx(r32(c, A1).wrapping_add(r32(c, V1)));
        Addr(r32(c, S0)).sw(c, c.g[A1][0]);
        c.g[V1][0] = Addr(p_4(r32(c, S1), 4)).lw(c);
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
        Addr(p_4(r32(c, S1), 8)).sw(c, c.g[V1][0]);
        callee::REPLAY_STREAM_REWIND_READ.call(c, 0x0026_eb2c)?;
        frame.restore(c, S0, 0x30);
        c.g[V0][0] = 1;
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `ReplayStream_ReadObjectRef` (0x0026eb48).
//
// `void* ReplayStream::ReadObjectRef(self)`: read an object reference from
// the stream and resolve it against the current layer's object table.

// ---------------------------------------------------------------------------
// Replay_HandleInput (0x26fb88).

/// Where a [`replay_handle_input`] path continues (the shared tails).
enum InputExit {
    /// `+0x618 = s2`, then the result.
    Store,
    /// `v0 = s2 > 0`.
    Result,
    /// Return with `v0` as it is.
    Done,
}

/// The step hold-repeat clock key: the toggle word `+0x20`.
const REPLAY_STEP_TOGGLE: u32 = 0x20;
/// The hold delay `+0x1c` before stepping repeats (10 frames at 60 Hz).
const REPLAY_STEP_DELAY: u32 = 0x1c;

/// `InputBinding_EvalBool(player input, binding)` (0x320c48) returning to
/// `ret`: `a0` is the player's input binding (`s0`).
fn replay_binding(c: &mut Cpu, binding: u64, ret: u32) -> Flow {
    c.g[A1][0] = binding;
    call_ptr(c, 0x0032_0c48, ret)
}

/// The gate of the step and slow-motion commands (`v1` = the replay state):
/// not paused (state 3) gives 7; paused, the command's `result` unless a
/// state 1..9 replay sits on its last frame (`+0x484 == +0x3cc`), then 0.
fn replay_paused_gate(c: &mut Cpu, result: u64) -> InputExit {
    c.g[V0][0] = c.g[V1][0] ^ 3;
    if c.g[V0][0] != 0 {
        c.g[S2][0] = 7;
        return InputExit::Store;
    }
    c.cycles += 3;
    c.g[V0][0] = 0;
    c.g[A0][0] = 0;
    if c.g[V1][0] != 0 {
        c.cycles += 1;
        c.g[A0][0] = ((c.g[V1][0] as i64) < 10) as u64;
    }
    c.cycles += 2;
    c.g[S2][0] = result;
    if c.g[A0][0] != 0 {
        c.cycles += 4;
        let replay = r32(c, S1);
        c.g[V0][0] = Addr(replay).off(0x484).lw(c);
        c.g[V1][0] = Addr(replay).off(0x3cc).lw(c);
        c.g[V0][0] ^= c.g[V1][0];
        c.g[V0][0] = (c.g[V0][0] < 1) as u64;
    }
    c.cycles += 2;
    if c.g[V0][0] != 0 {
        c.g[S2][0] = 0;
    }
    InputExit::Store
}

/// The gate of the two speed commands (`v1` = the replay state): `None`
/// when not paused (`s2 = 7`), else whether the replay is at its end
/// (`+0x484 == +0x3cc`, or only `+0x484 == 0` for `at_end_only`), with
/// `v0` = the speed controller's vtable.
fn replay_speed_gate(c: &mut Cpu, at_end_only: bool) -> Option<bool> {
    c.g[V0][0] = c.g[V1][0] ^ 3;
    if c.g[V0][0] != 0 {
        c.g[S2][0] = 7;
        return None;
    }
    c.cycles += 3;
    c.g[V0][0] = 0;
    c.g[A0][0] = 0;
    if c.g[V1][0] != 0 {
        c.cycles += 1;
        c.g[A0][0] = ((c.g[V1][0] as i64) < 10) as u64;
    }
    c.cycles += 2;
    if c.g[A0][0] != 0 {
        let replay = r32(c, S1);
        if at_end_only {
            c.cycles += 2;
            c.g[V0][0] = Addr(replay).off(0x484).lw(c);
        } else {
            c.cycles += 4;
            c.g[V0][0] = Addr(replay).off(0x484).lw(c);
            c.g[V1][0] = Addr(replay).off(0x3cc).lw(c);
            c.g[V0][0] ^= c.g[V1][0];
        }
        c.g[V0][0] = (c.g[V0][0] < 1) as u64;
    }
    c.cycles += 2;
    let at_end = c.g[V0][0] != 0;
    c.g[V0][0] = Addr(r32(c, S3)).lw(c);
    Some(at_end)
}

/// The speed controller's slot `+0x10` with `a1` = 4 (at the end) or 2
/// (`s2 = command`), then the command is stored.
fn replay_set_speed(c: &mut Cpu, at_end: bool, command: u64) -> Result<InputExit, Unwound> {
    if at_end {
        c.cycles += 1;
        c.g[A1][0] = 4;
    } else {
        c.cycles += 3;
        c.g[A1][0] = 2;
        c.g[S2][0] = command;
    }
    c.cycles += 6;
    let vt = r32(c, V0);
    c.g[A0][0] = Addr(vt).off(0x10).lh(c);
    c.g[V1][0] = Addr(vt).off(0x14).lw(c);
    c.g[A0][0] = sx(r32(c, S3).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, r32(c, V1), 0x0026_fdf4)?;
    Addr(r32(c, S1)).off(0x618).sw(c, c.g[S2][0]);
    Ok(InputExit::Result)
}

/// The body of [`replay_handle_input`] up to its shared tails.
fn replay_handle_input_body(c: &mut Cpu) -> Result<InputExit, Unwound> {
    const NEXT_CAMERA: Callee = Callee {
        addr: 0x0026_ed98,
        f: ee::s07::Replay_NextCamera,
    };
    let replay = r32(c, S1);
    let world = r32(c, A3);
    c.g[A0][0] = Addr(world).off(0x84).lw(c);
    c.g[A2][0] = Addr(replay).off(0x618).lw(c);
    c.g[V1][0] = Addr(r32(c, A0)).off(0x48).lw(c);
    c.g[V0][0] = Addr(r32(c, V1)).off(0x14).lw(c);
    if c.g[V0][0] != 0 {
        c.g[S3][0] = c.g[V0][0];
    }
    c.g[V0][0] = 0;
    if c.g[A2][0] != 0 {
        // A command is still pending.
        return Ok(InputExit::Done);
    }
    c.cycles += 7;
    c.g[V0][0] = Addr(replay).off(0x28).lw(c);
    c.g[S2][0] = 0;
    c.g[V1][0] = Addr(replay).off(0x61c).lw(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx(world.wrapping_add(c.g[V0][0] as u32));
    c.g[S0][0] = Addr(r32(c, V0)).off(0xb0).lw(c);
    if c.g[V1][0] != 0 {
        return Ok(InputExit::Store);
    }
    c.cycles += 3;
    c.g[V0][0] = Addr(replay).off(0x620).lw(c);
    if c.g[V0][0] != 0 {
        Addr(replay).off(0x618).sw(c, c.g[S2][0]);
        return Ok(InputExit::Result);
    }

    // Step (0x6a pressed, 0x6b held): the first press steps at once and
    // arms a 10-frame hold delay, then a held button steps every other
    // frame.
    c.cycles += 5;
    c.g[A0][0] = c.g[S0][0];
    replay_binding(c, 0x6a, 0x0026_fc04)?;
    let pressed = c.g[V0][0] != 0;
    c.g[V0][0] = 0xa;
    if pressed {
        c.cycles += 4;
        c.g[V1][0] = Addr(replay).lw(c);
        Addr(replay).off(REPLAY_STEP_DELAY).sw(c, c.g[V0][0]);
        Addr(replay).off(REPLAY_STEP_TOGGLE).sw(c, 0);
        // Tick rate: a new hold starts its own 60 Hz clock.
        crate::tick::frame60_ran(c, replay.wrapping_add(REPLAY_STEP_TOGGLE), u32::MAX);
        c.cycles += 3;
        return Ok(replay_paused_gate(c, 5));
    }
    c.cycles += 5;
    c.g[A0][0] = c.g[S0][0];
    replay_binding(c, 0x6b, 0x0026_fc28)?;
    let held = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S0][0];
    if held {
        // Tick rate: the delay and the every-other-frame toggle are in
        // 60 Hz frames; between two 60 Hz frames of the hold nothing
        // happens (as on the ticks the original waits).
        if !crate::tick::frame60_due(c, replay.wrapping_add(REPLAY_STEP_TOGGLE), 0) {
            return Ok(InputExit::Store);
        }
        c.cycles += 3;
        let delay = Addr(replay).off(REPLAY_STEP_DELAY).lw(c);
        c.g[V0][0] = sx((delay as u32).wrapping_sub(1));
        if (delay as i64) > 0 {
            c.cycles += 1;
            Addr(replay).off(REPLAY_STEP_DELAY).sw(c, c.g[V0][0]);
        }
        c.cycles += 5;
        c.g[V0][0] = Addr(replay).off(REPLAY_STEP_TOGGLE).lw(c);
        c.g[V1][0] = Addr(replay).off(REPLAY_STEP_DELAY).lw(c);
        c.g[V0][0] ^= 1;
        Addr(replay).off(REPLAY_STEP_TOGGLE).sw(c, c.g[V0][0]);
        if (c.g[V1][0] as i64) > 0 {
            return Ok(InputExit::Store);
        }
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            Addr(replay).off(0x618).sw(c, c.g[S2][0]);
            return Ok(InputExit::Result);
        }
        c.cycles += 1;
        c.g[V1][0] = Addr(replay).lw(c);
        c.cycles += 3;
        return Ok(replay_paused_gate(c, 5));
    }

    // 0x67: command 6.
    c.cycles += 4;
    replay_binding(c, 0x67, 0x0026_fca4)?;
    let on = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S0][0];
    if on {
        c.cycles += 4;
        c.g[V1][0] = Addr(replay).lw(c);
        return Ok(replay_paused_gate(c, 6));
    }

    // 0x66: leave the replay (with `a1`: end the playback; command 8), or
    // command 7 unless paused.
    c.cycles += 4;
    replay_binding(c, 0x66, 0x0026_fcf4)?;
    let on = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S0][0];
    if on {
        c.cycles += 2;
        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
        let store = if c.g[S4][0] != 0 {
            c.cycles += 4;
            c.g[A0][0] = Addr(r32(c, V0)).off(0x84).lw(c);
            call_ptr(c, 0x0023_05c8, 0x0026_fd0c)?; // GameModule_EndReplayPlayback
            c.g[V0][0] = 8;
            true
        } else {
            c.cycles += 4;
            c.g[V0][0] = Addr(replay).lw(c);
            c.g[V0][0] ^= 3;
            let paused = c.g[V0][0] == 0;
            c.g[V0][0] = 7;
            !paused
        };
        if store {
            c.cycles += 1;
            Addr(replay).off(0x618).sw(c, c.g[V0][0]);
        }
        c.cycles += 2;
        c.g[V0][0] = 0;
        return Ok(InputExit::Done);
    }

    // 0x68 / 0x69: the speed commands 4 and 3.
    c.cycles += 4;
    replay_binding(c, 0x68, 0x0026_fd38)?;
    let on = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S0][0];
    if on {
        c.cycles += 4;
        c.g[V1][0] = Addr(replay).lw(c);
        return match replay_speed_gate(c, false) {
            None => Ok(InputExit::Store),
            Some(at_end) => replay_set_speed(c, at_end, 4),
        };
    }
    c.cycles += 4;
    replay_binding(c, 0x69, 0x0026_fd94)?;
    let on = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S0][0];
    if on {
        c.cycles += 4;
        c.g[V1][0] = Addr(replay).lw(c);
        return match replay_speed_gate(c, true) {
            None => Ok(InputExit::Store),
            Some(at_end) => replay_set_speed(c, at_end, 3),
        };
    }

    // 0x6c: the next camera (the controller's slot `+0x10` with 2 first).
    c.cycles += 4;
    replay_binding(c, 0x6c, 0x0026_fe04)?;
    let on = c.g[V0][0] != 0;
    c.g[A1][0] = 2;
    if on {
        c.cycles += 7;
        c.g[V0][0] = Addr(r32(c, S3)).lw(c);
        let vt = r32(c, V0);
        c.g[A0][0] = Addr(vt).off(0x10).lh(c);
        c.g[V1][0] = Addr(vt).off(0x14).lw(c);
        c.g[A0][0] = sx(r32(c, S3).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, r32(c, V1), 0x0026_fe20)?;
        c.g[A0][0] = c.g[S1][0];
        NEXT_CAMERA.call(c, 0x0026_fe28)?;
    }
    Ok(InputExit::Store)
}

/// `int Replay_HandleInput(Replay* self, int canExit)` (0x26fb88): read the
/// replay controls of the player watching (`world + 0xb0 + 4 * self[+0x28]`)
/// and queue one command in `+0x618` (0 none; 3/4 speed, 5 step, 6, 7
/// unpause, 8 end playback); returns whether a command was queued. Nothing
/// happens while a command is pending (`+0x618`) or input is locked
/// (`+0x61c`, `+0x620`). `canExit` lets the exit binding end the playback
/// (`GameModule_EndReplayPlayback`).
///
/// Tick rate: holding the step binding repeats after a 10-frame delay
/// (`+0x1c`) every other frame (`+0x20` toggles), both in 60 Hz frames.
/// Above 60 the hold logic runs only on the hold's own 60 Hz frames
/// ([`crate::tick::frame60_due`] keyed by `self + 0x20`, restarted by a new
/// press), so the repeat starts after 1/6 s and runs at 30 steps/s at any
/// rate. Nothing changes at 60.
pub fn replay_handle_input(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x60);
        c.g[A3][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
        frame.save(c, S1, 0x40);
        frame.save(c, S3, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S4, 0x10);
        c.g[S3][0] = sx((c.g[GP][0] as u32).wrapping_add(0x2968));
        frame.save(c, S0, 0x50);
        c.g[S4][0] = c.g[A1][0];
        frame.save(c, S2, 0x30);
        frame.save_ra(c, 0);
        let mut exit = replay_handle_input_body(c)?;
        loop {
            match exit {
                InputExit::Store => {
                    c.cycles += 1;
                    Addr(r32(c, S1)).off(0x618).sw(c, c.g[S2][0]);
                    exit = InputExit::Result;
                }
                InputExit::Result => {
                    c.cycles += 1;
                    c.g[V0][0] = (0 < c.g[S2][0]) as u64;
                    exit = InputExit::Done;
                }
                InputExit::Done => break,
            }
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

pub(crate) mod replay_callee {}

/// `sNode_EC08* ReplayStream_ReadNodeRef(stream, owner)` (0x26ec08): reads an
/// 8-byte `{id, type}` record through the stream's virtual `read`. An id of
/// -1 (`~id == 0`) gives no node and the result is 0. Otherwise the id is
/// resolved through the ref table behind `gp+0x16c8` (the same lookup as
/// `world_state_read_dead_objects`): the node's owner (+0xc) becomes `owner`
/// and its flags (+0x8) keep bits 0xFFFF0300 and take `type & 0xFCFF`.
pub fn replay_stream_read_node_ref(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = u64::MAX;
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[A2][0] = 8;
        frame.save_ra(c, 0x10);
        c.g[S1][0] = c.g[A1][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[S0][0] = 0;
        let stream = c.g[A0][0] as u32;
        c.g[A3][0] = c.lw(stream);
        let rec = sp(c);
        c.sw(rec, u64::MAX);
        // stream->read(&rec, 8)
        let vt = c.g[A3][0] as u32;
        c.g[V1][0] = c.lh(vt.wrapping_add(0x10));
        c.g[V0][0] = c.lw(vt.wrapping_add(0x14));
        let read = c.g[V0][0] as u32;
        c.g[A0][0] = sx(stream.wrapping_add(c.g[V1][0] as u32));
        call_ptr(c, read, 0x0026_ec48)?;
        let rec = sp(c);
        let id = c.lw(rec);
        c.g[A2][0] = id;
        c.g[V0][0] = !id;
        let none = c.g[V0][0] == 0;
        let ctx_slot = (c.g[GP][0] as u32).wrapping_add(0x16c8);
        c.g[A1][0] = c.lw(ctx_slot);
        if !none {
            c.cycles += 8;
            c.g[V0][0] = sx(((c.g[A2][0] & 0xff) as u32) << 2);
            let ctx = c.g[A1][0] as u32;
            c.g[V1][0] = c.lw(ctx);
            let table = c.g[V1][0] as u32;
            c.g[A0][0] = c.lw(table.wrapping_add(0x8));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            let entry_slot = c.g[V0][0] as u32;
            c.g[V1][0] = c.lw(entry_slot);
            let entry_null = c.g[V1][0] == 0;
            c.g[V0][0] = sx((c.g[A2][0] as u32) >> 8);
            // Node pointer in v0 (0 when the table holds none).
            let mut has_node = false;
            if !entry_null {
                c.cycles += 7;
                let entry = c.g[V1][0] as u32;
                c.g[A0][0] = c.lw(entry.wrapping_add(0x1c));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                let node_slot = c.g[V0][0] as u32;
                c.g[V1][0] = c.lw(node_slot);
                c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                has_node = c.g[V0][0] != 0;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            }
            if !has_node {
                c.cycles += 1;
                c.g[V0][0] = 0;
            }
            c.cycles += 10;
            c.g[S0][0] = c.g[V0][0];
            let node = c.g[S0][0] as u32;
            let owner = c.g[S1][0];
            c.sw(node.wrapping_add(0xc), owner);
            c.g[A0][0] = 0xffff_ffff_ffff_0300;
            c.g[V1][0] = c.lw(node.wrapping_add(0x8));
            let type_slot = sp(c).wrapping_add(0x4);
            c.g[V0][0] = c.lhu(type_slot);
            c.g[V1][0] &= c.g[A0][0];
            c.g[V0][0] &= 0xfcff;
            c.g[V1][0] |= c.g[V0][0];
            let flags = c.g[V1][0];
            c.sw(node.wrapping_add(0x8), flags);
        }
        c.cycles += 6;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x20);
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `Replay_ProcessCommand` (0x0026fe50): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn replay_process_command(c: &mut Cpu) {
    if c.pc != 0x0026fe50 {
        return replay_process_command_resume(c);
    }
    guest(c, |c| {
        'b_270020: {
            'b_27001c: {
                'b_26fffc: {
                    c.cycles += 10;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S0][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x618));
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[V1][0] = (c.g[A0][0] < 0x8u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[S1][0] = 0u64;
                    if t {
                        break 'b_26fffc;
                    } else {
                        'b_26ffec: {
                            'b_26ffe8: {
                                'b_26ffc8: {
                                    'b_26ffa8: {
                                        'b_26ff98: {
                                            'b_26ff70: {
                                                'b_26ff5c: {
                                                    'b_26fef0: {
                                                        'b_26fec4: {
                                                            c.cycles += 7;
                                                            c.g[V0][0] = 0x480000;
                                                            c.g[V1][0] =
                                                                sx((c.g[A0][0] as u32) << 2);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x1790));
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_add(c.g[V0][0] as u32));
                                                            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                                            let t = c.g[A0][0] as u32;
                                                            match t {
                                                                0x0026fe94 => {
                                                                    c.cycles += 10;
                                                                    c.g[A0][0] = c.g[S0][0];
                                                                    c.g[RA][0] = sx(0x0026fea0);
                                                                    c.g[A1][0] = 0u64;
                                                                    Callee { addr: 0x002702f8, f: ee::s07::Replay_SeekToSnapshot }.call(c, 0x0026fea0)?;
                                                                    c.g[S1][0] = 0x1;
                                                                    c.g[A0][0] = c.g[S0][0];
                                                                    c.g[RA][0] = sx(0x0026feb0);
                                                                    c.g[A1][0] = 0x1;
                                                                    Callee { addr: 0x002703f0, f: ee::s07::Replay_StepFrame }.call(c, 0x0026feb0)?;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[S0][0] as u32)
                                                                            .wrapping_add(0x484));
                                                                    let t = c.g[V0][0] == 0u64;
                                                                    c.g[A0][0] = c.g[S0][0];
                                                                    if t {
                                                                        break 'b_26ff5c;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        let t = true;

                                                                        if t {
                                                                            break 'b_26ff98;
                                                                        } else {
                                                                            break 'b_26fec4;
                                                                        }
                                                                    }
                                                                }
                                                                0x0026fec4 => {
                                                                    break 'b_26fec4;
                                                                }
                                                                0x0026fef0 => {
                                                                    break 'b_26fef0;
                                                                }
                                                                0x0026ff70 => {
                                                                    break 'b_26ff70;
                                                                }
                                                                0x0026ffa8 => {
                                                                    break 'b_26ffa8;
                                                                }
                                                                0x0026ffc8 => {
                                                                    break 'b_26ffc8;
                                                                }
                                                                0x0026ffe8 => {
                                                                    break 'b_26ffe8;
                                                                }
                                                                0x0027001c => {
                                                                    break 'b_27001c;
                                                                }
                                                                _ => {
                                                                    c.jump_out(
                                                                        t, 0x0026fe50, 0x00270070,
                                                                    );
                                                                    return Ok(());
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 9;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[RA][0] = sx(0x0026fed0);
                                                        c.g[S1][0] = 0x1;
                                                        Callee {
                                                            addr: 0x00270378,
                                                            f: ee::s07::Replay_SeekToEnd,
                                                        }
                                                        .call(c, 0x0026fed0)?;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[RA][0] = sx(0x0026fedc);
                                                        c.g[A1][0] = 0x1;
                                                        Callee {
                                                            addr: 0x002703f0,
                                                            f: ee::s07::Replay_StepFrame,
                                                        }
                                                        .call(c, 0x0026fedc)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x484));
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        if t {
                                                            break 'b_26ff5c;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;

                                                            if t {
                                                                break 'b_26ff98;
                                                            } else {
                                                                break 'b_26fef0;
                                                            }
                                                        }
                                                    }
                                                    'b_26ff48: {
                                                        'b_26ff28: {
                                                            c.cycles += 10;
                                                            c.g[A1][0] = c.lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x484));
                                                            c.g[A0][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x0026ff00);
                                                            c.g[S1][0] = 0x1;
                                                            Callee {
                                                                addr: 0x0026e448,
                                                                f: ee::s07::Replay_FindSnapshot,
                                                            }
                                                            .call(c, 0x0026ff00)?;
                                                            c.g[V1][0] = c.g[V0][0];
                                                            c.g[A0][0] = c.lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x484));
                                                            c.sw(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x488),
                                                                c.g[V1][0],
                                                            );
                                                            c.g[V0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x30));
                                                            if c.g[A0][0] != c.g[V0][0] {
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[V1][0] as u32)
                                                                        .wrapping_add(0x14));
                                                                break 'b_26ff28;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.g[RA][0] = sx(0x0026ff20);
                                                                c.g[A0][0] = c.g[S0][0];
                                                                Callee { addr: 0x0026e568, f: ee::s07::Replay_SeekPrevSnapshot }.call(c, 0x0026ff20)?;
                                                                let t = true;
                                                                c.g[A0][0] = c.g[S0][0];
                                                                if t {
                                                                    break 'b_26ff48;
                                                                } else {
                                                                    break 'b_26ff28;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 2;
                                                        if c.g[V0][0] == 0u64 {
                                                            c.g[A0][0] = c.g[S0][0];
                                                            break 'b_26ff48;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[V0][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x30));
                                                            let t = c.g[V0][0] != c.g[A0][0];
                                                            c.g[A0][0] = c.g[S0][0];
                                                            if t {
                                                                break 'b_26ff48;
                                                            } else {
                                                                c.cycles += 3;
                                                                c.g[RA][0] = sx(0x0026ff44);
                                                                c.g[A0][0] = c.g[S0][0];
                                                                Callee { addr: 0x0026e568, f: ee::s07::Replay_SeekPrevSnapshot }.call(c, 0x0026ff44)?;
                                                                c.g[A0][0] = c.g[S0][0];
                                                                break 'b_26ff48;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 5;
                                                    c.g[RA][0] = sx(0x0026ff50);
                                                    c.g[A1][0] = 0x1;
                                                    Callee {
                                                        addr: 0x002703f0,
                                                        f: ee::s07::Replay_StepFrame,
                                                    }
                                                    .call(c, 0x0026ff50)?;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S0][0] as u32).wrapping_add(0x484)
                                                        );
                                                    let t = c.g[V0][0] != 0u64;
                                                    c.g[A0][0] = c.g[S0][0];
                                                    if t {
                                                        break 'b_26ff98;
                                                    } else {
                                                        break 'b_26ff5c;
                                                    }
                                                }
                                                c.cycles += 5;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[RA][0] = sx(0x0026ff68);
                                                c.g[A1][0] = 0x6;
                                                Callee {
                                                    addr: 0x0026f4a0,
                                                    f: ee::s07::Replay_SetState,
                                                }
                                                .call(c, 0x0026ff68)?;
                                                let t = true;
                                                c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                                                if t {
                                                    break 'b_270020;
                                                } else {
                                                    break 'b_26ff70;
                                                }
                                            }
                                            c.cycles += 4;
                                            c.g[V1][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x488));
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[S1][0] = 0x1;
                                            if t {
                                                break 'b_27001c;
                                            } else {
                                                c.cycles += 6;
                                                c.g[RA][0] = sx(0x0026ff88);
                                                c.g[A0][0] = c.g[S0][0];
                                                Callee {
                                                    addr: 0x0026e528,
                                                    f: ee::s07::Replay_SeekNextSnapshot,
                                                }
                                                .call(c, 0x0026ff88)?;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[RA][0] = sx(0x0026ff94);
                                                c.g[A1][0] = 0x1;
                                                Callee {
                                                    addr: 0x002703f0,
                                                    f: ee::s07::Replay_StepFrame,
                                                }
                                                .call(c, 0x0026ff94)?;
                                                c.g[A0][0] = c.g[S0][0];
                                                break 'b_26ff98;
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[RA][0] = sx(0x0026ffa0);
                                        c.g[A1][0] = 0x5;
                                        Callee {
                                            addr: 0x0026f4a0,
                                            f: ee::s07::Replay_SetState,
                                        }
                                        .call(c, 0x0026ffa0)?;
                                        let t = true;
                                        c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                                        if t {
                                            break 'b_270020;
                                        } else {
                                            break 'b_26ffa8;
                                        }
                                    }
                                    c.cycles += 8;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[RA][0] = sx(0x0026ffb4);
                                    c.g[A1][0] = 0u64;
                                    Callee {
                                        addr: 0x002703f0,
                                        f: ee::s07::Replay_StepFrame,
                                    }
                                    .call(c, 0x0026ffb4)?;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[RA][0] = sx(0x0026ffc0);
                                    c.g[A1][0] = 0x4;
                                    Callee {
                                        addr: 0x0026f4a0,
                                        f: ee::s07::Replay_SetState,
                                    }
                                    .call(c, 0x0026ffc0)?;
                                    let t = true;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                                    if t {
                                        break 'b_270020;
                                    } else {
                                        break 'b_26ffc8;
                                    }
                                }
                                c.cycles += 4;
                                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                                c.g[V0][0] = 0x3;
                                let t = c.g[V1][0] != c.g[V0][0];
                                c.g[A0][0] = c.g[S0][0];
                                if t {
                                    break 'b_26ffec;
                                } else {
                                    c.cycles += 4;
                                    c.g[RA][0] = sx(0x0026ffe0);
                                    c.g[A1][0] = 0x1;
                                    Callee {
                                        addr: 0x0026f4a0,
                                        f: ee::s07::Replay_SetState,
                                    }
                                    .call(c, 0x0026ffe0)?;
                                    let t = true;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                                    if t {
                                        break 'b_270020;
                                    } else {
                                        break 'b_26ffe8;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[A0][0] = c.g[S0][0];
                            break 'b_26ffec;
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x0026fff4);
                        c.g[A1][0] = 0x3;
                        Callee {
                            addr: 0x0026f4a0,
                            f: ee::s07::Replay_SetState,
                        }
                        .call(c, 0x0026fff4)?;
                        let t = true;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                        if t {
                            break 'b_270020;
                        } else {
                            break 'b_26fffc;
                        }
                    }
                }
                c.cycles += 4;
                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V0][0] = 0x3;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x1;
                if t {
                    break 'b_27001c;
                } else {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x604), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0027001c);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0027001c)?;
                    break 'b_27001c;
                }
            }
            c.cycles += 1;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
            break 'b_270020;
        }
        'b_27005c: {
            c.cycles += 2;
            let t = c.g[S1][0] == 0u64;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            if t {
                break 'b_27005c;
            } else {
                c.cycles += 13;
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa8));
                c.g[RA][0] = sx(0x00270040);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x001620d0, 0x00270040)?;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00270054);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x00270054)?;
                c.g[RA][0] = sx(0x0027005c);
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x0022e840, 0x0027005c)?;
                break 'b_27005c;
            }
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `replay_process_command` (converted from the `entries` body): any entry
/// other than 0x0026fe50, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn replay_process_command_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0026fe50 => {
                    c.cycles += 10;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S0][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x618));
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[V1][0] = (c.g[A0][0] < 0x8u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[S1][0] = 0u64;
                    if t {
                        pc = 0x0026fffc;
                        continue;
                    }
                    pc = 0x0026fe78;
                    continue;
                }
                0x0026fe78 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1790));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0026fe94 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026fea0);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x002702f8,
                        f: ee::s07::Replay_SeekToSnapshot,
                    }
                    .call(c, 0x0026fea0)?;
                    c.g[S1][0] = 0x1;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026feb0);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0026feb0)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x484));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026ff5c;
                        continue;
                    }
                    pc = 0x0026febc;
                    continue;
                }
                0x0026febc => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0026ff98;
                        continue;
                    }
                    pc = 0x0026fec4;
                    continue;
                }
                0x0026fec4 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026fed0);
                    c.g[S1][0] = 0x1;
                    Callee {
                        addr: 0x00270378,
                        f: ee::s07::Replay_SeekToEnd,
                    }
                    .call(c, 0x0026fed0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026fedc);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0026fedc)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x484));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026ff5c;
                        continue;
                    }
                    pc = 0x0026fee8;
                    continue;
                }
                0x0026fee8 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0026ff98;
                        continue;
                    }
                    pc = 0x0026fef0;
                    continue;
                }
                0x0026fef0 => {
                    c.cycles += 10;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x484));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026ff00);
                    c.g[S1][0] = 0x1;
                    Callee {
                        addr: 0x0026e448,
                        f: ee::s07::Replay_FindSnapshot,
                    }
                    .call(c, 0x0026ff00)?;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x484));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x488), c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] != c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                        pc = 0x0026ff28;
                        continue;
                    }
                    pc = 0x0026ff18;
                    continue;
                }
                0x0026ff18 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026ff20);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0026e568,
                        f: ee::s07::Replay_SeekPrevSnapshot,
                    }
                    .call(c, 0x0026ff20)?;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026ff48;
                        continue;
                    }
                    pc = 0x0026ff28;
                    continue;
                }
                0x0026ff28 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[A0][0] = c.g[S0][0];
                        pc = 0x0026ff48;
                        continue;
                    }
                    pc = 0x0026ff30;
                    continue;
                }
                0x0026ff30 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x30));
                    let t = c.g[V0][0] != c.g[A0][0];
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026ff48;
                        continue;
                    }
                    pc = 0x0026ff3c;
                    continue;
                }
                0x0026ff3c => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0026ff44);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0026e568,
                        f: ee::s07::Replay_SeekPrevSnapshot,
                    }
                    .call(c, 0x0026ff44)?;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x0026ff48;
                    continue;
                }
                0x0026ff48 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x0026ff50);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0026ff50)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x484));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026ff98;
                        continue;
                    }
                    pc = 0x0026ff5c;
                    continue;
                }
                0x0026ff5c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026ff68);
                    c.g[A1][0] = 0x6;
                    Callee {
                        addr: 0x0026f4a0,
                        f: ee::s07::Replay_SetState,
                    }
                    .call(c, 0x0026ff68)?;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                    if t {
                        pc = 0x00270020;
                        continue;
                    }
                    pc = 0x0026ff70;
                    continue;
                }
                0x0026ff70 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x488));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = 0x1;
                    if t {
                        pc = 0x0027001c;
                        continue;
                    }
                    pc = 0x0026ff80;
                    continue;
                }
                0x0026ff80 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0026ff88);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0026e528,
                        f: ee::s07::Replay_SeekNextSnapshot,
                    }
                    .call(c, 0x0026ff88)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026ff94);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0026ff94)?;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x0026ff98;
                    continue;
                }
                0x0026ff98 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026ffa0);
                    c.g[A1][0] = 0x5;
                    Callee {
                        addr: 0x0026f4a0,
                        f: ee::s07::Replay_SetState,
                    }
                    .call(c, 0x0026ffa0)?;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                    if t {
                        pc = 0x00270020;
                        continue;
                    }
                    pc = 0x0026ffa8;
                    continue;
                }
                0x0026ffa8 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026ffb4);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0026ffb4)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026ffc0);
                    c.g[A1][0] = 0x4;
                    Callee {
                        addr: 0x0026f4a0,
                        f: ee::s07::Replay_SetState,
                    }
                    .call(c, 0x0026ffc0)?;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                    if t {
                        pc = 0x00270020;
                        continue;
                    }
                    pc = 0x0026ffc8;
                    continue;
                }
                0x0026ffc8 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[V0][0] = 0x3;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026ffec;
                        continue;
                    }
                    pc = 0x0026ffd8;
                    continue;
                }
                0x0026ffd8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026ffe0);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x0026f4a0,
                        f: ee::s07::Replay_SetState,
                    }
                    .call(c, 0x0026ffe0)?;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                    if t {
                        pc = 0x00270020;
                        continue;
                    }
                    pc = 0x0026ffe8;
                    continue;
                }
                0x0026ffe8 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x0026ffec;
                    continue;
                }
                0x0026ffec => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026fff4);
                    c.g[A1][0] = 0x3;
                    Callee {
                        addr: 0x0026f4a0,
                        f: ee::s07::Replay_SetState,
                    }
                    .call(c, 0x0026fff4)?;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                    if t {
                        pc = 0x00270020;
                        continue;
                    }
                    pc = 0x0026fffc;
                    continue;
                }
                0x0026fffc => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[V0][0] = 0x3;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0027001c;
                        continue;
                    }
                    pc = 0x0027000c;
                    continue;
                }
                0x0027000c => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x604), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0027001c);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x002703f0,
                        f: ee::s07::Replay_StepFrame,
                    }
                    .call(c, 0x0027001c)?;
                    pc = 0x0027001c;
                    continue;
                }
                0x0027001c => {
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x618), 0u64);
                    pc = 0x00270020;
                    continue;
                }
                0x00270020 => {
                    c.cycles += 2;
                    let t = c.g[S1][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x0027005c;
                        continue;
                    }
                    pc = 0x00270028;
                    continue;
                }
                0x00270028 => {
                    c.cycles += 13;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa8));
                    c.g[RA][0] = sx(0x00270040);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x001620d0, 0x00270040)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00270054);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00270054)?;
                    c.g[RA][0] = sx(0x0027005c);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x0022e840, 0x0027005c)?;
                    pc = 0x0027005c;
                    continue;
                }
                0x0027005c => {
                    c.cycles += 5;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0026fe50, 0x00270070);
                    return Ok(());
                }
            }
        }
    });
}

/// `void Replay_BeginPlayback(Replay* self, int frame, int instant, int auto)`
/// (0x26f8a0), the C++ `cReplay_startReplay`. Unless the replay is already
/// in a playback state (14 or 15): saves the resume snapshot when none is
/// loaded, enters state 7, clears the command and auto-replay words, stores
/// `instant` (+0x620), seeks to `frame`, steps one frame and sets up the
/// instant-replay or the replay cameras; a full replay that is not an auto
/// replay also tells the audio system the replay begins.
#[cfg(test)] // duplicate of oc729/oc730, kept for its test only
pub fn replay_begin_playback_4(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A2][0];
        frame.save(c, S3, 0x10);
        c.g[S2][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = Addr(c.g[S0][0] as u32).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xe));
        c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
        c.g[V0][0] ^= 0x1;
        let can_begin = c.g[V0][0] != 0;
        c.g[S3][0] = c.g[A3][0];
        // Where the epilogue chain is entered: 0 runs it all (`+1, lq s0`,
        // `+1, lq s1`, the rest), 1 skips the first step, 2 the first two.
        let mut entry = 0;
        'done: {
            if can_begin {
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x608)).lw(c);
                if c.g[V0][0] != 0 {
                    c.g[A0][0] = c.g[S0][0];
                } else {
                    c.cycles += 3;
                    call_ptr(c, 0x0026_f7f8, 0x0026_f8f0)?; // Replay_SaveResumeSnapshot
                    c.g[A0][0] = c.g[S0][0];
                }
                c.cycles += 13;
                c.g[A1][0] = 0x7;
                call_ptr(c, 0x0026_f4a0, 0x0026_f8fc)?; // Replay_SetState(self, 7)
                let this = c.g[S0][0] as u32;
                c.sw(this.wrapping_add(0x618), 0);
                c.g[A1][0] = c.g[S2][0];
                c.sw(this.wrapping_add(0x61c), 0);
                c.g[A0][0] = c.g[S0][0];
                c.sw(this.wrapping_add(0x620), c.g[S1][0]);
                call_ptr(c, 0x0027_02f8, 0x0026_f914)?; // Replay_SeekToSnapshot
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = 0x1;
                call_ptr(c, 0x0027_03f0, 0x0026_f920)?; // Replay_StepFrame(self, 1)
                if c.g[S1][0] == 0 {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0026_ee68, 0x0026_f940)?; // Replay_EnableReplayCameras
                } else {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0026_ef30, 0x0026_f930)?; // Replay_EnableInstantReplayCameras
                }
                c.cycles += 2;
                let instant = c.g[S1][0] != 0;
                frame.restore(c, S0, 0x40);
                if instant {
                    entry = 1;
                    break 'done;
                }
                c.cycles += 2;
                let auto = c.g[S3][0] != 0;
                frame.restore(c, S1, 0x30);
                if auto {
                    entry = 2;
                    break 'done;
                }
                c.cycles += 4;
                call_ptr(c, 0x0028_b180, 0x0026_f958)?; // SSXAudioSystem_GetInstance
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, 0x0028_f200, 0x0026_f960)?; // SSXAudioSystem_OnReplayBegin
            }
        }
        if entry == 0 {
            c.cycles += 1;
            frame.restore(c, S0, 0x40);
        }
        if entry <= 1 {
            c.cycles += 1;
            frame.restore(c, S1, 0x30);
        }
        c.cycles += 5;
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
// The fixtures of the dropped (uninstalled) replay ports stay with their ports.
#[allow(dead_code)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // Replay.

    // ------------------------------------------------------------- replay

    // ------------------------------------------------------------------
    // Replay.

    // --------------------------------------------------------------- replay

    // ---------------------------------------------------- Replay_HandleInput

    /// The replay controls in order of evaluation.
    const REPLAY_BINDINGS: [u32; 7] = [0x6a, 0x6b, 0x67, 0x66, 0x68, 0x69, 0x6c];

    /// Fixture of `Replay_HandleInput`: the replay at `DATA`, a world at
    /// `DATA + 0x1000` (its game `+0x84` at `DATA + 0x1200`: speed
    /// controller at `+0x48 -> +0x14`, an empty camera rider list at `+0x84`,
    /// a replay in state 14 at `+0x28` and a UI at `+0xa4` for
    /// `GameModule_EndReplayPlayback`), and every player's input binding at
    /// `DATA + 0x1800` whose input map runs, per binding, a two-word program
    /// "`v[0] = value`; stop" (the binding's result).
    fn replay_input_fixture(c: &mut Cpu, r: &mut Rng, controller: bool) -> u32 {
        // The executable's data: `InputVM_Execute` dispatches its opcodes
        // through the jump table at 0x48e330 (zero RAM would jump to 0).
        elf_image(c);
        let replay = DATA;
        for k in 0..0x1c0u32 {
            c.bus.write32(replay + 4 * k, 0);
        }
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
        crate::game::fe::feasyncfile::tests::heap_init_5(c);
        let world = DATA + 0x1000;
        let game = DATA + 0x1200;
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x84, game);
        let h = DATA + 0x1300;
        c.bus.write32(game + 0x48, h);
        let obj = DATA + 0x1700;
        c.bus.write32(h + 0x14, if controller { obj } else { 0 });
        // The controller's vtable at a fixed address (a random one may land
        // on the fixture): slot `+0x10` is a fake.
        let _ = r.next_u32();
        let vt = DATA + 0x1780;
        c.bus.write16(vt + 0x10, 0);
        c.bus.write32(vt + 0x14, FAKE);
        c.bus.write32(obj, vt);
        c.bus.write32(GAME_GP.wrapping_add(0x2968), vt);
        let list = DATA + 0x1380;
        c.bus.write32(list, 0);
        c.bus.write32(game + 0x84, list);
        let ended = DATA + 0x1400;
        c.bus.write32(ended, 14);
        c.bus.write32(game + 0x28, ended);
        // The replay UI: one menu page whose close slot is a fake.
        let ui = DATA + 0x1480;
        for k in 0..0xa0u32 {
            c.bus.write32(ui + 4 * k, 0);
        }
        c.bus.write32(game + 0xa4, ui);
        let page = DATA + 0x1500;
        let page_vt = DATA + 0x1680;
        c.bus.write32(ui, 1);
        c.bus.write32(ui + 4, page);
        c.bus.write32(page + 0x12c, page_vt);
        c.bus.write32(page_vt + 0x3c, FAKE + 0x40);
        let binding = DATA + 0x1800;
        let map = DATA + 0x1900;
        for i in 0..4u32 {
            c.bus.write32(world + 0xb0 + 4 * i, binding);
        }
        c.bus.write32(binding, r.next_u32());
        c.bus.write32(binding + 4, map);
        c.bus.write32(map + 4, DATA + 0x1a00);
        c.bus.write32(map + 0x14, DATA + 0x1c00);
        for (i, &b) in REPLAY_BINDINGS.iter().enumerate() {
            let i = i as u32;
            c.bus.write32(DATA + 0x1a00 + 4 * b, 3 * i);
            c.bus.write32(DATA + 0x1c00 + 12 * i, 0);
            c.bus.write32(DATA + 0x1c00 + 12 * i + 8, 0x20);
        }
        replay_input_set(c, &[false; 7]);
        c.g[A0][0] = sx(replay);
        replay
    }

    /// The results of the seven bindings (in [`REPLAY_BINDINGS`] order).
    fn replay_input_set(c: &mut Cpu, on: &[bool; 7]) {
        for (i, &v) in on.iter().enumerate() {
            let bits = if v { 1.0f32.to_bits() } else { 0 };
            c.bus.write32(DATA + 0x1c00 + 12 * i as u32 + 4, bits);
        }
    }

    use crate::difftest::fakes::fall_back;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC423_CTRL;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC423_MAGIC;

    use std::sync::atomic::AtomicUsize;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::oc423_fake;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::oc423_fake_call;

    oc423_fake!(
        oc423_fake_replay_set_state,
        OC423_PREV_REPLAY_SET_STATE,
        0x0026_f4a0,
        ee::s07::f_0026f4a0__generated
    );

    oc423_fake!(
        oc423_fake_replay_cache_reset,
        OC423_PREV_REPLAY_CACHE_RESET,
        0x0026_d168,
        ee::s07::f_0026d168__generated
    );

    oc423_fake!(
        oc423_fake_snapshot_clear,
        OC423_PREV_SNAPSHOT_CLEAR,
        0x0026_e5c0,
        ee::s07::f_0026e5c0__generated
    );

    oc423_fake!(
        oc423_fake_snapshot_push_back,
        OC423_PREV_SNAPSHOT_PUSH_BACK,
        0x0026_e5d0,
        ee::s07::f_0026e5d0__generated
    );

    // Fixture of `world_state_read_dead_objects`: the stream object and its
    // vtable (`read` at slot 0x14, the `this` delta at 0x10), the table chain
    // behind `gp+0x16c8`, and the script the read fake serves (fake call n
    // returns script word n: the header count, then the refs).
    pub(crate) const RDO_STREAM: u32 = DATA + 0x20_0000;

    pub(crate) const RDO_VT: u32 = DATA + 0x20_0100;

    pub(crate) const RDO_CTX: u32 = DATA + 0x20_0200;

    pub(crate) const RDO_TA: u32 = DATA + 0x20_0300;

    pub(crate) const RDO_TB: u32 = DATA + 0x20_0400;

    pub(crate) const RDO_TC: u32 = DATA + 0x20_0800;

    pub(crate) const RDO_ENTRY: u32 = DATA + 0x20_0c00;

    pub(crate) const RDO_SCRIPT: u32 = DATA + 0x20_1000;

    pub(crate) const RDO_NODES: u32 = DATA + 0x20_3000;

    /// The stream object and its vtable: `read` at slot 0x14, the `this`
    /// delta at 0x10 (the read fakes write the buffer, not `this`).
    pub(crate) fn dead_stream_fixture(c: &mut Cpu, r: &mut Rng) {
        c.bus.write16(RDO_VT + 0x10, (r.next_u32() as u16) & !3);
        c.bus.write32(RDO_VT + 0x14, fakes::FAKE);
        c.bus.write32(RDO_STREAM, RDO_VT);
    }

    /// The ref table behind `gp+0x16c8`: ctx -> table A, [+8] -> table B (by
    /// the low byte of a ref), entry +0x1c -> table C (by `ref >> 8`). Refs
    /// below 0x4000 reach the nodes at `RDO_NODES`, zero for some entries.
    pub(crate) fn dead_table_fixture(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(GAME_GP + 0x16c8, RDO_CTX);
        c.bus.write32(RDO_CTX, RDO_TA);
        c.bus.write32(RDO_TA + 8, RDO_TB);
        c.bus.write32(RDO_ENTRY + 0x1c, RDO_TC);
        for lo in 0..256u32 {
            let entry = if lo % 3 == 0 { 0 } else { RDO_ENTRY };
            c.bus.write32(RDO_TB + 4 * lo, entry);
        }
        for j in 0..64u32 {
            let word = if j % 4 == 0 {
                0
            } else {
                // `(word >> 8) << 2` is the node address RDO_NODES + 4 * j.
                (((RDO_NODES >> 2) + j) << 8) | (r.next_u32() & 0xff)
            };
            c.bus.write32(RDO_TC + 4 * j, word);
        }
    }

    /// The read fake of `replay_stream_read_node_ref`: serves the scripted id
    /// and type (`{id, type}`), then logs the call.
    pub(crate) fn rnr_miss(c: &mut Cpu, target: u32) {
        let buf = c.g[A1][0] as u32;
        let id = c.bus.read32(RDO_SCRIPT);
        let ty = c.bus.read32(RDO_SCRIPT + 4);
        c.bus.write32(buf, id);
        c.bus.write32(buf + 4, ty);
        fakes::fake_call(c, target);
    }

    pub(crate) fn rnr_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x26_ec08, 0);
        c.hooks.miss = rnr_miss;
        let id = if seed % 4 == 0 {
            u32::MAX
        } else {
            r.next_u32() & 0x3fff
        };
        c.bus.write32(RDO_SCRIPT, id);
        c.bus.write32(RDO_SCRIPT + 4, r.next_u32());
        dead_stream_fixture(c, &mut r);
        dead_table_fixture(c, &mut r);
        c.g[A0][0] = RDO_STREAM as u64;
        c.g[A1][0] = (RDO_NODES + 0x1000) as u64;
    }

    // Fixture of `replay_stream_decompress`: the stream (`Block` at +4,
    // `WriteData` at +8), the `char**` cursor and the source block: a tag at
    // `src`, then the size and the coded bytes at `*pp`.
    pub(crate) const RS_SELF: u32 = DATA + 0x20_8800;

    pub(crate) const RS_CURSOR: u32 = DATA + 0x20_8900;

    pub(crate) const RS_SRC: u32 = DATA + 0x20_8a00;

    pub(crate) const RS_BLOCK: u32 = DATA + 0x20_9000;

    pub(crate) const RS_CODED: u32 = DATA + 0x20_9800;

    pub(crate) fn replay_stream_decompress_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x26_eab8, 0);
        c.bus.write32(RS_SELF + 0x4, RS_BLOCK);
        c.bus.write32(RS_SELF + 0x8, 0);
        c.bus.write32(RS_CURSOR, RS_CODED);
        c.bus.write32(RS_SRC, r.next_u32());
        c.bus.write32(RS_CODED, 4 + seed % 8);
        for i in 0..16 {
            c.bus.write32(RS_CODED + 4 + 4 * i, r.next_u32());
        }
        c.g[A0][0] = RS_SELF as u64;
        c.g[A1][0] = RS_CURSOR as u64;
        c.g[A2][0] = RS_SRC as u64;
    }

    // The save frame of a replay sits at `self+0x3d0`; a non-zero one is
    // restored and freed (real callees on a zeroed frame).

    // The replay's stop, reset hook and buffer purge are gated fakes (the
    // gate word in RAM); the frame destructors are a vtable whose slot
    // points at the miss fake. Flags are even (no self delete here).
    pub(crate) const DTOR_THIS: u32 = DATA + 0x20_b000;

    pub(crate) const DTOR_GATE: u32 = DATA + 0x20_b800;

    pub(crate) const DTOR_MAGIC: u32 = 0x4454_5230;

    pub(crate) const DTOR_VT: u32 = DATA + 0x20_bc00;

    pub(crate) const DTOR_OBJS: u32 = DATA + 0x20_c000;

    pub(crate) static OC532_DTOR_PREV_END: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) static OC532_DTOR_PREV_RESET: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) static OC532_DTOR_PREV_PURGE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn dtor_gated(
        c: &mut Cpu,
        prev: &std::sync::atomic::AtomicUsize,
        generated: GuestFn,
        target: u32,
    ) {
        if c.bus.read32(DTOR_GATE) != DTOR_MAGIC {
            return fakes::fall_back(c, prev, generated);
        }
        fakes::fake_call(c, target);
    }

    pub(crate) fn dtor_fake_end(c: &mut Cpu) {
        dtor_gated(
            c,
            &OC532_DTOR_PREV_END,
            ee::s07::f_0026f980__generated,
            0x0026_f980,
        )
    }

    pub(crate) fn dtor_fake_reset(c: &mut Cpu) {
        dtor_gated(
            c,
            &OC532_DTOR_PREV_RESET,
            ee::s07::f_0026f498__generated,
            0x0026_f498,
        )
    }

    pub(crate) fn dtor_fake_purge(c: &mut Cpu) {
        dtor_gated(
            c,
            &OC532_DTOR_PREV_PURGE,
            ee::s07::f_0026f428__generated,
            0x0026_f428,
        )
    }

    pub(crate) fn dtor_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F980),
            dtor_fake_end,
            &OC532_DTOR_PREV_END,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F498),
            dtor_fake_reset,
            &OC532_DTOR_PREV_RESET,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F428),
            dtor_fake_purge,
            &OC532_DTOR_PREV_PURGE,
        );
    }

    pub(crate) fn replay_dtor_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x26_f088, 0);
        dtor_install();
        c.bus.write32(DTOR_GATE, DTOR_MAGIC);
        c.bus.write16(DTOR_VT + 0x38, (r.next_u32() as u16) & !3);
        c.bus.write32(DTOR_VT + 0x3c, fakes::FAKE);
        // State 0 (idle), 3 (running: stopped) or 12 (finished).
        c.bus.write32(DTOR_THIS, [0, 3, 12][(seed % 3) as usize]);
        for k in 0..14 {
            let obj = DTOR_OBJS + 0x40 * k;
            c.bus.write32(obj, DTOR_VT);
            c.bus.write32(DTOR_THIS + 0x2c + 0x38 * k, obj);
        }
        c.g[A0][0] = DTOR_THIS as u64;
        c.g[A1][0] = (r.next_u32() & !1) as u64;
    }

    // Begin-playback's callees are log-only gated fakes (the gate word in
    // RAM): with the gate set, a call is logged and returns to its caller;
    // otherwise the body the slot held runs. `StepFrame` has no slot and runs
    // as generated.
    pub(crate) const BP_SELF: u32 = DATA + 0x20_d000;

    pub(crate) const BP_GATE: u32 = DATA + 0x20_d800;

    pub(crate) const BP_MAGIC: u32 = 0x4250_4c59;

    pub(crate) static OC532_BP_PREV_26F7F8: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_26f7f8(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_26F7F8,
            ee::s07::f_0026f7f8__generated,
            0x0026f7f8,
        )
    }

    pub(crate) static OC532_BP_PREV_26F4A0: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_26f4a0(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_26F4A0,
            ee::s07::f_0026f4a0__generated,
            0x0026f4a0,
        )
    }

    pub(crate) static OC532_BP_PREV_2702F8: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_2702f8(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_2702F8,
            ee::s07::f_002702f8__generated,
            0x002702f8,
        )
    }

    pub(crate) static OC532_BP_PREV_26EF30: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_26ef30(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_26EF30,
            ee::s07::f_0026ef30__generated,
            0x0026ef30,
        )
    }

    pub(crate) static OC532_BP_PREV_26EE68: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_26ee68(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_26EE68,
            ee::s07::f_0026ee68__generated,
            0x0026ee68,
        )
    }

    pub(crate) static OC532_BP_PREV_28B180: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_28b180(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_28B180,
            ee::s07::f_0028b180__generated,
            0x0028b180,
        )
    }

    pub(crate) static OC532_BP_PREV_28F200: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn bp_fake_28f200(c: &mut Cpu) {
        bp_gated(
            c,
            &OC532_BP_PREV_28F200,
            ee::s07::f_0028f200__generated,
            0x0028f200,
        )
    }

    pub(crate) fn bp_gated(
        c: &mut Cpu,
        prev: &std::sync::atomic::AtomicUsize,
        generated: GuestFn,
        target: u32,
    ) {
        if c.bus.read32(BP_GATE) != BP_MAGIC {
            return fakes::fall_back(c, prev, generated);
        }
        fakes::fake_call(c, target);
    }

    pub(crate) fn bp_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F7F8),
            bp_fake_26f7f8,
            &OC532_BP_PREV_26F7F8,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F4A0),
            bp_fake_26f4a0,
            &OC532_BP_PREV_26F4A0,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_002702F8),
            bp_fake_2702f8,
            &OC532_BP_PREV_2702F8,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026EF30),
            bp_fake_26ef30,
            &OC532_BP_PREV_26EF30,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026EE68),
            bp_fake_26ee68,
            &OC532_BP_PREV_26EE68,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            bp_fake_28b180,
            &OC532_BP_PREV_28B180,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0028F200),
            bp_fake_28f200,
            &OC532_BP_PREV_28F200,
        );
    }

    pub(crate) fn replay_begin_playback_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x26_f8a0, 0);
        bp_install();
        c.bus.write32(BP_GATE, BP_MAGIC);
        // States 3, 7 (running) and 14, 15 (stopping: nothing starts).
        c.bus.write32(BP_SELF, [3, 14, 7, 15][(seed % 4) as usize]);
        c.bus
            .write32(BP_SELF + 0x608, if seed % 3 == 0 { 0 } else { 1 });
        c.g[A0][0] = BP_SELF as u64;
        c.g[A1][0] = (DATA + 0x20_d400 + (r.next_u32() & 0x3f0)) as u64;
        c.g[A2][0] = (seed % 2) as u64;
        c.g[A3][0] = (seed % 5 == 0) as u64;
    }

    // `Replay_UpdateCameraInput`: the input and view-manager callees are
    // gated fakes (the gate word in RAM, else the body the slot held). The
    // stick inputs answer from a script: `getValue(code)` gives the word at
    // `RUCI_VALUES + 4 * (code & 3)` as f0.
    pub(crate) const RUCI_SELF: u32 = DATA + 0x20_d900;

    pub(crate) const RUCI_APP: u32 = DATA + 0x20_da00;

    pub(crate) const RUCI_INPUT: u32 = DATA + 0x20_db00;

    pub(crate) const RUCI_VM: u32 = DATA + 0x20_dc00;

    pub(crate) const RUCI_VALUES: u32 = DATA + 0x20_dd00;

    pub(crate) const RUCI_GATE: u32 = DATA + 0x20_dd80;

    pub(crate) const RUCI_MAGIC: u32 = 0x5255_4349;

    pub(crate) const RUCI_SUBSET: u32 = 0x0044_5438;

    pub(crate) static OC532_RUCI_PREV_GETSTATE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) static OC532_RUCI_PREV_GETVALUE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) static OC532_RUCI_PREV_UPDATE: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    pub(crate) fn ruci_fake_getstate(c: &mut Cpu) {
        if c.bus.read32(RUCI_GATE) != RUCI_MAGIC {
            return fakes::fall_back(c, &OC532_RUCI_PREV_GETSTATE, ee::s10::f_00320c48__generated);
        }
        fakes::fake_call(c, 0x0032_0c48);
    }

    pub(crate) fn ruci_fake_getvalue(c: &mut Cpu) {
        if c.bus.read32(RUCI_GATE) != RUCI_MAGIC {
            return fakes::fall_back(c, &OC532_RUCI_PREV_GETVALUE, ee::s10::f_00320bf0__generated);
        }
        let value = c.bus.read32(RUCI_VALUES + 4 * (c.g[A1][0] as u32 & 3));
        fakes::fake_call(c, 0x0032_0bf0);
        c.f[0] = value;
    }

    pub(crate) fn ruci_fake_update(c: &mut Cpu) {
        if c.bus.read32(RUCI_GATE) != RUCI_MAGIC {
            return fakes::fall_back(c, &OC532_RUCI_PREV_UPDATE, ee::s05::f_0022e840__generated);
        }
        fakes::fake_call(c, 0x0022_e840);
    }

    pub(crate) fn ruci_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00320C48),
            ruci_fake_getstate,
            &OC532_RUCI_PREV_GETSTATE,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00320BF0),
            ruci_fake_getvalue,
            &OC532_RUCI_PREV_GETVALUE,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s05::OVERRIDE_0022E840),
            ruci_fake_update,
            &OC532_RUCI_PREV_UPDATE,
        );
    }

    pub(crate) fn replay_update_camera_input_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x26_fa78, 0);
        ruci_install();
        c.bus.write32(RUCI_GATE, RUCI_MAGIC);
        // State 3 runs the body; 7 leaves at once.
        c.bus.write32(RUCI_SELF, [3, 7, 3, 3][(seed % 4) as usize]);
        let idx = seed % 2;
        c.bus.write32(RUCI_SELF + 0x28, idx);
        c.bus.write32(RUCI_SELF + 0x630, idx);
        // Camera subset 11 (or another) for that index.
        c.bus
            .write32(RUCI_SUBSET + 4 * idx, if seed % 3 == 0 { 5 } else { 11 });
        c.bus.write32(GAME_GP - 0x848, RUCI_APP);
        c.bus.write32(RUCI_APP + 0xb0 + 4 * idx, RUCI_INPUT);
        c.bus.write32(RUCI_APP + 0x84, RUCI_VM);
        c.bus.write32(RUCI_VM + 0x84, r.next_u32());
        for k in 0..4 {
            c.bus.write32(RUCI_VALUES + 4 * k, 0);
        }
        if seed % 2 == 0 {
            c.bus
                .write32(RUCI_VALUES + 4 * ((seed / 2) % 4), 0x3f80_0000);
        }
        c.g[A0][0] = RUCI_SELF as u64;
    }

    /// The entry return address the fixtures give every call.
    pub(crate) const RET: u64 = crate::difftest::RA as u64;

    /// The gp-relative world pointer (`GAME_GP - 0x848`).
    pub(crate) const GAME_GP_848: u32 = crate::difftest::GAME_GP - 0x848;

    pub(crate) use crate::game::replay::playbackman::tests::oc683_in_child;
    pub(crate) use crate::game::replay::playbackman::tests::oc683_machine;

    pub(crate) use crate::game::replay::playbackman::tests::OC683_STREAM;

    pub(crate) use crate::game::replay::playbackman::tests::oc683_world;
    pub(crate) use crate::game::replay::playbackman::tests::OC683_STATE;

    // The stream of `ReplayStream_Decompress`: the block pointer at +4 and
    // the write pointer at +8, the `u8 **` cursor and the source tag.
    pub(crate) const OC683_RS_SELF: u32 = DATA + 0x20_8000;

    pub(crate) const OC683_RS_CURSOR: u32 = DATA + 0x20_8100;

    pub(crate) const OC683_RS_SRC: u32 = DATA + 0x20_8200;

    pub(crate) const OC683_RS_BLOCK: u32 = DATA + 0x20_9000;

    pub(crate) const OC683_RS_CODED: u32 = DATA + 0x20_9800;

    /// `ReplayStream_Decompress(self, &p, src)`: tag, size and Huffman body
    /// (the copies and the decoder are logged fakes), then the rewind.
    #[test]
    fn replay_stream_decompress_matches() {
        oc683_in_child("replay_stream_decompress_matches", &|| {
            check(
                ee::s07::f_0026eab8__generated,
                replay_stream_decompress,
                100,
                &|c, seed| {
                    let mut r = oc683_machine(c, seed, 0x0026_eab8, 4);
                    c.bus.write32(OC683_RS_SELF + 0x4, OC683_RS_BLOCK);
                    c.bus.write32(OC683_RS_SELF + 0x8, r.next_u32());
                    c.bus.write32(OC683_RS_CURSOR, OC683_RS_CODED);
                    c.bus.write32(OC683_RS_SRC, r.next_u32());
                    c.bus.write32(OC683_RS_CODED, 4 + seed % 8);
                    for i in 0..16 {
                        c.bus.write32(OC683_RS_CODED + 4 + 4 * i, r.next_u32());
                    }
                    c.g[A0][0] = sx(OC683_RS_SELF);
                    c.g[A1][0] = sx(OC683_RS_CURSOR);
                    c.g[A2][0] = sx(OC683_RS_SRC);
                    c.pc = 0x0026_eab8;
                },
            );
        });
    }

    /// `Replay_RestoreResumeSnapshot(self)`: with a resume snapshot at `+0x3d0`
    /// it is restored (the real `Replay_RestoreSnapshot` chain), freed and
    /// cleared; without one nothing is called.
    #[test]
    fn replay_restore_resume_snapshot_matches() {
        oc683_in_child("replay_restore_resume_snapshot_matches", &|| {
            check(
                ee::s07::f_0026f850__generated,
                replay_restore_resume_snapshot,
                60,
                &|c, seed| {
                    let _ = oc683_machine(c, seed, 0x0026_f850, 40);
                    oc683_world(c);
                    let snapshot = if seed % 3 == 0 { 0 } else { OC683_STREAM };
                    c.bus.write32(OC683_STATE + 0x3d0, snapshot);
                    c.g[A0][0] = sx(OC683_STATE);
                    c.pc = 0x0026_f850;
                },
            );
        });
    }

    pub(crate) use crate::game::sound::asyncsys::tests::oc738_install_fakes;
    pub(crate) use crate::game::sound::asyncsys::tests::oc738_machine;

    /// Gate for the replay callee fakes: they run the real callee (the slot's
    /// previous body) unless this word holds the magic value in the machine's
    /// RAM. Each test's fixture sets it on both sides.
    pub(crate) const OC729_RBP_CTRL: u32 = DATA + 0x2000;

    pub(crate) const OC729_RBP_MAGIC: u32 = 0x729b_0a1d;

    #[inline]
    pub(crate) fn oc729_rbp_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC729_RBP_CTRL) == OC729_RBP_MAGIC
    }

    pub(crate) fn oc729_fake_save_resume(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc729_fake_save_resume),
                ee::s07::f_0026f7f8,
            );
        }
        fakes::fake_call(c, 0x0026_f7f8)
    }

    pub(crate) fn oc729_fake_set_state(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc729_fake_set_state),
                ee::s07::f_0026f4a0,
            );
        }
        fakes::fake_call(c, 0x0026_f4a0)
    }

    pub(crate) fn oc729_fake_seek(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(c, fakes::prev_cell(oc729_fake_seek), ee::s07::f_002702f8);
        }
        fakes::fake_call(c, 0x0027_02f8)
    }

    pub(crate) fn oc729_fake_step(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(c, fakes::prev_cell(oc729_fake_step), ee::s07::f_002703f0);
        }
        fakes::fake_call(c, 0x0027_03f0)
    }

    pub(crate) fn oc729_fake_enable_instant(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc729_fake_enable_instant),
                ee::s07::f_0026ef30,
            );
        }
        fakes::fake_call(c, 0x0026_ef30)
    }

    pub(crate) fn oc729_fake_enable_cameras(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc729_fake_enable_cameras),
                ee::s07::f_0026ee68,
            );
        }
        fakes::fake_call(c, 0x0026_ee68)
    }

    pub(crate) fn oc729_fake_audio_instance(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc729_fake_audio_instance),
                ee::s07::f_0028b180,
            );
        }
        fakes::fake_call(c, 0x0028_b180)
    }

    pub(crate) fn oc729_fake_audio_replay_begin(c: &mut Cpu) {
        if !oc729_rbp_gated(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc729_fake_audio_replay_begin),
                ee::s07::f_0028f200,
            );
        }
        fakes::fake_call(c, 0x0028_f200)
    }

    /// Hooks the eight callee fakes in their override slots (once per process).
    pub(crate) fn oc729_install_fakes() {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 8] = [
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F7F8),
                oc729_fake_save_resume,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026F4A0),
                oc729_fake_set_state,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_002702F8),
                oc729_fake_seek,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_002703F0),
                oc729_fake_step,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026EF30),
                oc729_fake_enable_instant,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0026EE68),
                oc729_fake_enable_cameras,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0028B180),
                oc729_fake_audio_instance,
            ),
            (
                std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0028F200),
                oc729_fake_audio_replay_begin,
            ),
        ];
        for (slot, fake) in slots {
            fakes::hook(slot, fake, fakes::prev_cell(fake));
        }
    }

    /// `Replay_BeginPlayback`: already playing (14, 15) or not, a loaded
    /// snapshot or not, instant or full replay, auto replay or not.
    #[test]
    fn replay_begin_playback_matches_2() {
        oc738_install_fakes();
        fakes::covered(
            ee::s07::f_0026f8a0,
            replay_begin_playback_4,
            400,
            &|c, seed| {
                let mut r = oc738_machine(c, seed, 0x26_f8a0, 8);
                let this = DATA + 0x1000;
                let state = [14u32, 15, 0, 7, 13, 16, 3][(seed % 7) as usize];
                c.bus.write32(this, state);
                c.bus.write32(this + 0x608, (seed / 7) % 2);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = ((seed / 14) % 2) as u64 * (1 + r.next_u32() as u64 % 5);
                c.g[A3][0] = ((seed / 28) % 2) as u64;
                c.pc = 0x0026_f8a0;
            },
        );
    }
}
