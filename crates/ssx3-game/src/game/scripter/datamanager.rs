//! `src/scripter/datamanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Unwound;
use crate::events::back_edge_unwinds;
pub(crate) use crate::game::main::gamestate::gw;
pub(crate) use crate::game::main::ssxapp::oc429_at;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Data instance manager.

// ---------------------------------------------------------------------------
// Script lists.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script list / data manager.

// ---------------------------------------------------------------------------
// Script engine.

// ---------------------------------------------------------------------------
// Script data manager.

// ---------------------------------------------------------------------------
// Script lists.

// ---------------------------------------------------------------------------
// Script list.

// ---------------------------------------------------------------------------
// Script lists.

// ---------------------------------------------------------------------------
// Script list update (tick rate).

/// The callees of [`script_list_update`].
mod update_callee {
    use super::{ee, Callee};
    pub(super) const POLL_LOADING: Callee = Callee {
        addr: 0x0027_7778,
        f: ee::s07::ScriptList_PollLoading,
    };
    pub(super) const START: Callee = Callee {
        addr: 0x0027_6388,
        f: ee::s07::ScriptList_Start,
    };
    pub(super) const CMD_QUEUE_AT: Callee = Callee {
        addr: 0x0028_3d70,
        f: ee::s07::ScriptCmdQueue_At,
    };
    pub(super) const IS_MOVIE_ENTRY: Callee = Callee {
        addr: 0x0027_7dd8,
        f: ee::s07::ScriptList_IsMovieEntry,
    };
    pub(super) const RESUME_PROCESS: Callee = Callee {
        addr: 0x0028_2720,
        f: ee::s07::ScriptEngine_ResumeProcess,
    };
    pub(super) const MOVIE_START: Callee = Callee {
        addr: 0x0028_39a8,
        f: ee::s07::ScriptMovie_Start,
    };
    pub(super) const GET_PROCESS_STATE: Callee = Callee {
        addr: 0x0028_2798,
        f: ee::s07::ScriptEngine_GetProcessState,
    };
    pub(super) const IS_PROCESS_FINISHED: Callee = Callee {
        addr: 0x0028_2838,
        f: ee::s07::ScriptEngine_IsProcessFinished,
    };
    pub(super) const SET_PAUSED: Callee = Callee {
        addr: 0x0027_7c08,
        f: ee::s07::ScriptList_SetPaused,
    };
    pub(super) const NEXT_ENTRY: Callee = Callee {
        addr: 0x0027_7838,
        f: ee::s07::ScriptList_NextEntry,
    };
    pub(super) const TRY_ADVANCE: Callee = Callee {
        addr: 0x0027_7800,
        f: ee::s07::ScriptList_TryAdvance,
    };
    pub(super) const MOVIE_GET_ID: Callee = Callee {
        addr: 0x0028_3bb8,
        f: ee::s07::ScriptMovie_GetId,
    };
    pub(super) const START_TRANSITION: Callee = Callee {
        addr: 0x0027_7980,
        f: ee::s07::ScriptList_StartTransition,
    };
}

/// `GameApp_GetPlayer(app, n)` (through the function table).
const APP_GET_PLAYER: u32 = 0x0023_0698;
/// The player's wake effect stop (through the function table).
const WAKE_FX_STOP: u32 = 0x002e_4578;

/// Script list fields.
mod slf {
    /// 1 loading, 2 ready, 3 playing.
    pub const STATE: u32 = 0xa4;
    pub const PAUSED: u32 = 0xa8;
    pub const RESUME_PENDING: u32 = 0xac;
    pub const TRANSITION: u32 = 0xb0;
    pub const START_PENDING: u32 = 0xb4;
    /// 60 Hz frames before the paused entry (script or movie) resumes:
    /// the transition's fade-in + hold (`ScriptList_StartTransition`,
    /// `ScriptList_Start`).
    pub const RESUME_WAIT: u32 = 0xb8;
    pub const NEXT: u32 = 0xbc;
    pub const NESTED_PAUSE: u32 = 0xc4;
    /// 60 Hz frames before a skipped entry advances (`ScriptList_SkipCurrent`
    /// sets 1).
    pub const SKIP_WAIT: u32 = 0xc8;
}

/// One update of a countdown that counts 60 Hz frames (`lw; beqz; addiu -1;
/// sw` in the original): at 60 it goes down by 1 when not 0, as the original;
/// above 60 only on a 60 Hz frame of its own (`tick::frame60_due`, keyed by
/// the field's address), so the wait lasts the same wall time. Returns the
/// value before (None when it was 0) and leaves `v0` = the value minus 1, as
/// the original's delay slot does.
fn countdown60(c: &mut Cpu, field: u32) -> Option<u32> {
    let v = Addr(field).lw(c);
    c.g[V0][0] = sx((v as u32).wrapping_sub(1));
    if v == 0 {
        return None;
    }
    let v = v as u32;
    let next = if crate::tick::frame60_due(c, field, v) {
        v.wrapping_sub(1)
    } else {
        v
    };
    c.cycles += 2;
    Addr(field).sw(c, sx(next));
    crate::tick::frame60_ran(c, field, next);
    Some(next)
}

/// `void ScriptList_Update(ScriptList* self)` (0x276cc8): one update of a
/// script list. While loading (state 1) it polls the loader; a pending start
/// (+0xb4) starts the list. While playing (state 3, not nested-paused):
/// during a transition (+0xb0) the resume wait (+0xb8) runs down and then
/// the paused script resumes (or the movie starts); a paused list (+0xa8)
/// waits for its next entry to be ready and moves on; else the skip wait
/// (+0xc8) runs down (ending the transition and advancing), or the list
/// advances when the current entry's script has finished or its movie ended.
///
/// Both waits count 60 Hz frames ([`countdown60`]): at another game rate they
/// last the same wall time (the fade-in + hold the transition shows).
pub fn script_list_update(c: &mut Cpu) {
    use update_callee as callee;
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 1;
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x10);
        frame.save_ra(c, 0);
        let this = r32(c, S0);
        let at = |off: u32| Addr(this.wrapping_add(off));
        c.g[V1][0] = at(slf::STATE).lw(c);
        let loading = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = 2;
        if loading {
            c.cycles += 4;
            callee::POLL_LOADING.call(c, 0x0027_6cf8)?;
            frame.restore(c, S0, 0x30);
            return script_list_update_leave(c, frame);
        }
        c.cycles += 2;
        if c.g[V1][0] == c.g[V0][0] {
            // Ready: start the list when asked (+0xb4: 1 = from the top).
            c.cycles += 3;
            c.g[A1][0] = at(slf::START_PENDING).lw(c);
            let pending = c.g[A1][0] != 0;
            c.g[A1][0] ^= 1;
            if pending {
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = (c.g[A1][0] < 1) as u64;
                c.g[A2][0] = 0;
                callee::START.call(c, 0x0027_6d24)?;
                at(slf::START_PENDING).sw(c, 0);
            }
            c.cycles += 1;
        }
        c.g[V1][0] = at(slf::STATE).lw(c);
        c.cycles += 3;
        c.g[V0][0] = 3;
        if c.g[V1][0] != c.g[V0][0] {
            frame.restore(c, S0, 0x30);
            return script_list_update_leave(c, frame);
        }
        c.cycles += 3;
        c.g[V0][0] = at(slf::NESTED_PAUSE).lw(c);
        if c.g[V0][0] != 0 {
            frame.restore(c, S0, 0x30);
            return script_list_update_leave(c, frame);
        }
        c.cycles += 3;
        c.g[V0][0] = at(slf::TRANSITION).lw(c);
        if c.g[V0][0] != 0 {
            // A transition: the resume wait runs down, then the paused entry
            // resumes.
            c.cycles += 12;
            c.g[A0][0] = sx(this.wrapping_add(0xc));
            c.g[A1][0] = 0;
            callee::CMD_QUEUE_AT.call(c, 0x0027_6d5c)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            c.g[V0][0] = Addr(gw(c, -0x848)).lw(c);
            c.g[A0][0] = Addr(r32(c, V0)).off(0x84).lw(c);
            call_ptr(c, APP_GET_PLAYER, 0x0027_6d70)?;
            c.g[S2][0] = c.g[V0][0];
            let mut charge = true;
            if countdown60(c, this.wrapping_add(slf::RESUME_WAIT)) == Some(0) {
                c.cycles += 3;
                c.g[V0][0] = at(slf::RESUME_PENDING).lw(c);
                c.g[A0][0] = c.g[S0][0];
                if c.g[V0][0] == 0 {
                    return script_list_update_advance(c, frame);
                }
                c.cycles += 4;
                c.g[A1][0] = c.g[S1][0];
                callee::IS_MOVIE_ENTRY.call(c, 0x0027_6d9c)?;
                c.g[A0][0] = at(0).lw(c);
                if c.g[V0][0] != 0 {
                    c.cycles += 2;
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x500));
                    callee::MOVIE_START.call(c, 0x0027_6dc0)?;
                } else {
                    c.cycles += 5;
                    c.g[A1][0] = Addr(r32(c, S1)).off(0xc).lw(c);
                    callee::RESUME_PROCESS.call(c, 0x0027_6db0)?;
                    charge = false;
                }
            }
            if charge {
                c.cycles += 1;
            }
            // The player's effect done and nothing to wait for: the
            // transition is over.
            c.g[V0][0] = Addr(r32(c, S2)).off(0x44).lw(c);
            c.cycles += 2;
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[V0][0] = at(slf::RESUME_WAIT).lw(c);
                if c.g[V0][0] == 0 {
                    c.cycles += 3;
                    at(slf::RESUME_PENDING).sw(c, 0);
                    at(slf::TRANSITION).sw(c, 0);
                }
            }
        }
        c.g[V0][0] = at(slf::PAUSED).lw(c);
        c.cycles += 2;
        let paused = c.g[V0][0] != 0;
        c.g[S2][0] = sx(this.wrapping_add(0xc));
        if paused {
            // Paused: move on once the next entry is ready.
            c.cycles += 9;
            c.g[A1][0] = at(slf::NEXT).lw(c);
            c.g[A0][0] = c.g[S2][0];
            callee::CMD_QUEUE_AT.call(c, 0x0027_6df8)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            callee::IS_MOVIE_ENTRY.call(c, 0x0027_6e08)?;
            if c.g[V0][0] != 0 {
                // A movie is ready when it has an id.
                c.g[V0][0] = Addr(r32(c, S1)).off(0xc).lw(c);
                c.cycles += 2;
                c.g[V0][0] = !c.g[V0][0];
                c.g[V0][0] = sx((c.g[V0][0] as u32) >> 31);
            } else {
                // A script when its process is ready (state 2).
                c.cycles += 9;
                c.g[A1][0] = at(slf::NEXT).lw(c);
                c.g[A0][0] = c.g[S2][0];
                callee::CMD_QUEUE_AT.call(c, 0x0027_6e1c)?;
                c.g[A1][0] = Addr(r32(c, V0)).off(0xc).lw(c);
                c.g[A0][0] = at(0).lw(c);
                callee::GET_PROCESS_STATE.call(c, 0x0027_6e28)?;
                c.g[V0][0] ^= 2;
                c.g[V0][0] = (c.g[V0][0] < 1) as u64;
            }
            c.cycles += 2;
            let ready = c.g[V0][0] != 0;
            c.g[A1][0] = 0;
            if !ready {
                c.cycles += 1;
                frame.restore(c, S0, 0x30);
                return script_list_update_leave(c, frame);
            }
            c.cycles += 7;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = 1;
            callee::SET_PAUSED.call(c, 0x0027_6e50)?;
            c.g[A0][0] = c.g[S0][0];
            callee::NEXT_ENTRY.call(c, 0x0027_6e58)?;
            frame.restore(c, S0, 0x30);
            return script_list_update_leave(c, frame);
        }
        c.cycles += 3;
        if countdown60(c, this.wrapping_add(slf::SKIP_WAIT)) == Some(0) {
            // A skip ran out: end the transition, advance.
            c.cycles += 3;
            c.g[V0][0] = at(slf::TRANSITION).lw(c);
            let transition = c.g[V0][0] != 0;
            c.g[V0][0] = Addr(gw(c, -0x848)).lw(c);
            if transition {
                c.cycles += 8;
                c.g[A1][0] = 0;
                c.g[A0][0] = Addr(r32(c, V0)).off(0x84).lw(c);
                call_ptr(c, APP_GET_PLAYER, 0x0027_6e8c)?;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, WAKE_FX_STOP, 0x0027_6e94)?;
                at(slf::RESUME_PENDING).sw(c, 0);
                at(slf::TRANSITION).sw(c, 0);
                at(slf::RESUME_WAIT).sw(c, 0);
            }
            return script_list_update_advance(c, frame);
        }
        // The current entry: advance once its script finished or its movie
        // has an id (then the transition starts).
        c.cycles += 10;
        c.g[A0][0] = sx(this.wrapping_add(0xc));
        c.g[A1][0] = 0;
        callee::CMD_QUEUE_AT.call(c, 0x0027_6ebc)?;
        c.g[S2][0] = 0;
        c.g[S1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        callee::IS_MOVIE_ENTRY.call(c, 0x0027_6ed0)?;
        let movie = c.g[V0][0] != 0;
        c.g[A0][0] = at(0).lw(c);
        if movie {
            c.cycles += 4;
            c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x500));
            callee::MOVIE_GET_ID.call(c, 0x0027_6f10)?;
            let id = c.g[V0][0] != 0;
            c.g[A0][0] = c.g[S0][0];
            if id {
                c.cycles += 2;
                c.g[S2][0] = 1;
                callee::START_TRANSITION.call(c, 0x0027_6f20)?;
            }
        } else {
            c.cycles += 5;
            c.g[A1][0] = Addr(r32(c, S1)).off(0xc).lw(c);
            callee::GET_PROCESS_STATE.call(c, 0x0027_6ee0)?;
            c.g[V1][0] = 2;
            if c.g[V0][0] == c.g[V1][0] {
                c.g[S2][0] = 1;
            } else {
                c.cycles += 5;
                c.g[A1][0] = Addr(r32(c, S1)).off(0xc).lw(c);
                c.g[A0][0] = at(0).lw(c);
                callee::IS_PROCESS_FINISHED.call(c, 0x0027_6ef8)?;
                if c.g[V0][0] != 0 {
                    c.cycles += 2;
                    c.g[S2][0] = 1;
                }
            }
        }
        c.cycles += 2;
        if c.g[S2][0] == 0 {
            frame.restore(c, S0, 0x30);
            return script_list_update_leave(c, frame);
        }
        c.cycles += 2;
        c.g[A0][0] = c.g[S0][0];
        callee::TRY_ADVANCE.call(c, 0x0027_6f30)?;
        c.cycles += 1;
        frame.restore(c, S0, 0x30);
        script_list_update_leave(c, frame)
    })
}

/// [`script_list_update`]: `ScriptList_TryAdvance(self)` (a0 = self) and
/// leave (0x276ea0).
fn script_list_update_advance(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 4;
    c.g[A0][0] = c.g[S0][0];
    update_callee::TRY_ADVANCE.call(c, 0x0027_6ea8)?;
    frame.restore(c, S0, 0x30);
    script_list_update_leave(c, frame)
}

/// [`script_list_update`]'s epilogue (0x276f34; s0 already restored).
fn script_list_update_leave(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 5;
    frame.restore(c, S1, 0x20);
    frame.restore(c, S2, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// ScriptList_GetPlayStatus (0x00276bd8)

/// `int ScriptList_AddChoice(ScriptList* self, int a1, int a2, int lookup,
/// int a4, int a5, int a6)` (0x275ed0): queue a script choice on the list's
/// command queue (`self + 0xc`). Returns 0 when the queue is full or the
/// script lookup (`ScriptEngine_FindScriptIndex`) fails, else 1; after the
/// push, a list in mode 3 whose head entry is a finished movie / request
/// player (state 4) calls `ScriptList_CheckNextReady`.
///
/// Has resume entries: a resumed pc (after an unwound callee) goes to the
/// generated `__entries` body.
pub fn script_list_add_choice(c: &mut Cpu) {
    if c.pc != 0x0027_5ed0 {
        return script_list_add_choice_resume(c);
    }
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S0, 0x90);
        frame.save(c, S1, 0x80);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x70);
        c.g[S1][0] = c.g[A2][0];
        frame.save(c, S3, 0x60);
        c.g[S2][0] = c.g[T0][0];
        frame.save(c, S4, 0x50);
        c.g[S3][0] = c.g[T1][0];
        frame.save(c, S5, 0x40);
        c.g[S4][0] = c.g[T2][0];
        frame.save(c, 22, 0x30);
        c.g[S5][0] = c.g[A1][0];
        frame.save_ra(c, 0x20);
        c.g[S6][0] = c.g[A3][0];
        c.g[A0][0] = sx(oc429_at(c.g[S0][0], 0xc));
        call_ptr(c, 0x0028_3c58, 0x0027_5f18)?; // ScriptCmdQueue_IsFull
        let full = c.g[V0][0] != 0;
        c.g[V0][0] = 0;
        if !full {
            'queued: {
                c.cycles += 9;
                c.g[V0][0] = u64::MAX;
                c.sw(oc429_at(c.g[SP][0], 8), c.g[S1][0]);
                c.sw(oc429_at(c.g[SP][0], 0xc), c.g[V0][0]);
                c.sw(sp(c), c.g[S5][0]);
                c.sw(oc429_at(c.g[SP][0], 4), c.g[V0][0]);
                c.sw(oc429_at(c.g[SP][0], 0x10), c.g[S2][0]);
                c.sw(oc429_at(c.g[SP][0], 0x14), c.g[S3][0]);
                let no_lookup = c.g[S6][0] == 0;
                c.sw(oc429_at(c.g[SP][0], 0x18), c.g[S4][0]);
                if !no_lookup {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A1][0] = c.g[S5][0];
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A3][0] = c.g[S3][0];
                    c.g[T0][0] = c.g[S4][0];
                    call_ptr(c, 0x0027_97a0, 0x0027_5f5c)?; // ScriptEngine_FindScriptIndex
                    if (c.g[V0][0] as i64) >= 0 {
                        c.sw(oc429_at(c.g[SP][0], 4), c.g[V0][0]);
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = 0;
                        break 'queued;
                    }
                }
                c.cycles += 7;
                c.g[S1][0] = sx(oc429_at(c.g[S0][0], 0xc));
                c.g[A1][0] = c.g[SP][0];
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x0028_3c80, 0x0027_5f7c)?; // ScriptCmdQueue_Push
                c.g[V1][0] = c.lw(oc429_at(c.g[S0][0], 0xa4));
                let t = c.g[V1][0] == 0;
                c.g[V0][0] = 1;
                if t {
                    break 'queued;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw(oc429_at(c.g[S0][0], 0xbc));
                let t = (c.g[V0][0] as i64) >= 0;
                c.g[V0][0] = 1;
                if t {
                    break 'queued;
                }
                'done: {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x0028_3d28, 0x0027_5f9c)?; // ScriptCmdQueue_Count
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                    c.g[A2][0] = 0;
                    call_ptr(c, 0x0027_7450, 0x0027_5fac)?; // ScriptList_PrepareEntry
                    c.g[A0][0] = c.lw(oc429_at(c.g[S0][0], 0xa4));
                    c.g[V1][0] = 3;
                    let not_mode3 = c.g[A0][0] != c.g[V1][0];
                    c.sw(oc429_at(c.g[S0][0], 0xbc), c.g[V0][0]);
                    if not_mode3 {
                        break 'done;
                    }
                    'ready: {
                        'movie: {
                            c.cycles += 8;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A1][0] = 0;
                            call_ptr(c, 0x0028_3d70, 0x0027_5fc8)?; // ScriptCmdQueue_At
                            c.g[A1][0] = c.g[V0][0];
                            c.g[A0][0] = c.g[S0][0];
                            call_ptr(c, 0x0027_7dd8, 0x0027_5fd4)?; // ScriptList_IsMovieEntry
                            if c.g[V0][0] != 0 {
                                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                                break 'movie;
                            }
                            c.cycles += 10;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A1][0] = 0;
                            call_ptr(c, 0x0028_3d70, 0x0027_5fe8)?; // ScriptCmdQueue_At
                            c.g[A1][0] = c.lw(oc429_at(c.g[V0][0], 0xc));
                            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                            call_ptr(c, 0x0028_2bf0, 0x0027_5ff4)?; // ScriptEngine_GetProcessInSeq
                            c.g[V1][0] = c.lw(oc429_at(c.g[V0][0], 0x20));
                            c.g[V1][0] ^= 0x4;
                            c.g[V0][0] = (c.g[V1][0] < 1) as u64;
                            break 'ready;
                        }
                        c.cycles += 2;
                        c.g[A0][0] = sx(oc429_at(c.g[A0][0], 0x500));
                        call_ptr(c, 0x0028_3bb8, 0x0027_600c)?; // ScriptMovie_GetId
                    }
                    c.cycles += 2;
                    let not_ready = c.g[V0][0] == 0;
                    c.g[V0][0] = 1;
                    if not_ready {
                        break 'queued;
                    }
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0027_76e0, 0x0027_601c)?; // ScriptList_CheckNextReady
                }
                c.cycles += 1;
                c.g[V0][0] = 1;
            }
        }
        c.cycles += 10;
        frame.restore(c, S0, 0x90);
        frame.restore(c, S1, 0x80);
        frame.restore(c, S2, 0x70);
        frame.restore(c, S3, 0x60);
        frame.restore(c, S4, 0x50);
        frame.restore(c, S5, 0x40);
        frame.restore(c, 22, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `script_list_add_choice` (converted from the `entries` body): any entry
/// other than 0x00275ed0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_list_add_choice_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00275ed0 => {
                    c.cycles += 20;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S0][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S1][0] = c.g[A2][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S2][0] = c.g[T0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S3][0] = c.g[T1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S4][0] = c.g[T2][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S5][0] = c.g[A1][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    c.g[S6][0] = c.g[A3][0];
                    c.g[RA][0] = sx(0x00275f18);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
                    Callee {
                        addr: 0x00283c58,
                        f: ee::s07::ScriptCmdQueue_IsFull,
                    }
                    .call(c, 0x00275f18)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00276020;
                        continue;
                    }
                    pc = 0x00275f20;
                    continue;
                }
                0x00275f20 => {
                    c.cycles += 9;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[S1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.sw(c.g[SP][0] as u32, c.g[S5][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S2][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[S3][0]);
                    let t = c.g[S6][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[S4][0]);
                    if t {
                        pc = 0x00275f6c;
                        continue;
                    }
                    pc = 0x00275f44;
                    continue;
                }
                0x00275f44 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A1][0] = c.g[S5][0];
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A3][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x00275f5c);
                    c.g[T0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x002797a0,
                        f: ee::s07::ScriptEngine_FindScriptIndex,
                    }
                    .call(c, 0x00275f5c)?;

                    if (c.g[V0][0] as i64) >= 0 {
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                        pc = 0x00275f6c;
                        continue;
                    }
                    pc = 0x00275f64;
                    continue;
                }
                0x00275f64 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00276020;
                        continue;
                    }
                    pc = 0x00275f6c;
                    continue;
                }
                0x00275f6c => {
                    c.cycles += 7;
                    c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00275f7c);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x00283c80,
                        f: ee::s07::ScriptCmdQueue_Push,
                    }
                    .call(c, 0x00275f7c)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00276020;
                        continue;
                    }
                    pc = 0x00275f88;
                    continue;
                }
                0x00275f88 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00276020;
                        continue;
                    }
                    pc = 0x00275f94;
                    continue;
                }
                0x00275f94 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x00275f9c);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x00283d28,
                        f: ee::s07::ScriptCmdQueue_Count,
                    }
                    .call(c, 0x00275f9c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[RA][0] = sx(0x00275fac);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x00277450,
                        f: ee::s07::ScriptList_PrepareEntry,
                    }
                    .call(c, 0x00275fac)?;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa4));
                    c.g[V1][0] = 0x3;
                    let t = c.g[A0][0] != c.g[V1][0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xbc), c.g[V0][0]);
                    if t {
                        pc = 0x0027601c;
                        continue;
                    }
                    pc = 0x00275fbc;
                    continue;
                }
                0x00275fbc => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00275fc8);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x00283d70,
                        f: ee::s07::ScriptCmdQueue_At,
                    }
                    .call(c, 0x00275fc8)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00275fd4);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00277dd8,
                        f: ee::s07::ScriptList_IsMovieEntry,
                    }
                    .call(c, 0x00275fd4)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                        pc = 0x00276004;
                        continue;
                    }
                    pc = 0x00275fdc;
                    continue;
                }
                0x00275fdc => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00275fe8);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x00283d70,
                        f: ee::s07::ScriptCmdQueue_At,
                    }
                    .call(c, 0x00275fe8)?;
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[RA][0] = sx(0x00275ff4);
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    Callee {
                        addr: 0x00282bf0,
                        f: ee::s07::ScriptEngine_GetProcessInSeq,
                    }
                    .call(c, 0x00275ff4)?;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x20));
                    c.g[V1][0] = c.g[V1][0] ^ 0x4;
                    let t = true;
                    c.g[V0][0] = (c.g[V1][0] < 0x1u64) as u64;
                    if t {
                        pc = 0x0027600c;
                        continue;
                    }
                    pc = 0x00276004;
                    continue;
                }
                0x00276000 => {
                    c.cycles += 1;
                    c.g[V0][0] = (c.g[V1][0] < 0x1u64) as u64;
                    pc = 0x00276004;
                    continue;
                }
                0x00276004 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0027600c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x500));
                    Callee {
                        addr: 0x00283bb8,
                        f: ee::s07::ScriptMovie_GetId,
                    }
                    .call(c, 0x0027600c)?;
                    pc = 0x0027600c;
                    continue;
                }
                0x0027600c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00276020;
                        continue;
                    }
                    pc = 0x00276014;
                    continue;
                }
                0x00276014 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0027601c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x002776e0,
                        f: ee::s07::ScriptList_CheckNextReady,
                    }
                    .call(c, 0x0027601c)?;
                    pc = 0x0027601c;
                    continue;
                }
                0x0027601c => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x00276020;
                    continue;
                }
                0x00276020 => {
                    c.cycles += 10;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00275ed0, 0x00276048);
                    return Ok(());
                }
            }
        }
    });
}

/// `ScriptList_SetPaused(list, on, hard)` (0x277c08), the body of
/// `tNISList::DoPause`. In a playing list (state 3) a hard request sets the
/// paused flag (+0xa8) and a soft one counts the pauses (+0xc4). When nothing
/// else holds the list, the current entry is paused or resumed (a movie
/// through the movie player, a script through the engine), along with the
/// cutscene transition when the list has one (+4).
pub fn script_list_set_paused(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = 3;
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        let list = c.g[S0][0] as u32;
        c.g[V1][0] = Addr(list).off(0xa4).lw(c);
        if c.g[V1][0] != c.g[V0][0] {
            set_paused_exit_s0(c, frame);
            return Ok(());
        }
        c.cycles += 2;
        if c.g[A2][0] != 0 {
            // Hard: the paused flag must change, and no count may be pending.
            c.g[V0][0] = Addr(list).off(0xa8).lw(c);
            c.cycles += 2;
            if c.g[V0][0] == c.g[A1][0] {
                set_paused_exit_s0(c, frame);
                return Ok(());
            }
            c.cycles += 2;
            c.g[V0][0] = Addr(list).off(0xc4).lw(c);
            let on = c.g[A1][0];
            Addr(list).off(0xa8).sw(c, on);
        } else {
            // Soft: count the pauses; a nested pause needs no action.
            c.cycles += 2;
            let on = c.g[A1][0] != 0;
            c.g[V1][0] = Addr(list).off(0xc4).lw(c);
            if on {
                c.cycles += 3;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                let nested = c.g[V1][0] != 0;
                let count = c.g[V0][0];
                Addr(list).off(0xc4).sw(c, count);
                if nested {
                    set_paused_exit_dc4(c, frame);
                    return Ok(());
                }
                c.cycles += 2;
                c.g[V0][0] = Addr(list).off(0xa8).lw(c);
            } else {
                c.cycles += 2;
                let none_left = (c.g[V1][0] as i64) <= 0;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
                if none_left {
                    set_paused_exit_dc4(c, frame);
                    return Ok(());
                }
                c.cycles += 2;
                let still = c.g[V0][0] != 0;
                let count = c.g[V0][0];
                Addr(list).off(0xc4).sw(c, count);
                if still {
                    set_paused_exit_dc4(c, frame);
                    return Ok(());
                }
                c.cycles += 2;
                c.g[V0][0] = Addr(list).off(0xa8).lw(c);
            }
        }
        // The paused flag (soft) or the count (hard) must be clear to go on.
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            set_paused_exit_s0(c, frame);
            return Ok(());
        }
        c.cycles += 2;
        let on = c.g[A1][0] != 0;
        c.g[A0][0] = sx(list.wrapping_add(0xc));
        if on {
            set_paused_on(c, frame, list)?;
        } else {
            set_paused_off(c, frame, list)?;
        }
        Ok(())
    });
}

/// The pause branch of [`script_list_set_paused`] (`on` != 0). Always ends
/// with the epilogue (or the one-cycle-longer `dc4` exit).
pub(crate) fn set_paused_on(c: &mut Cpu, frame: Frame, list: u32) -> Flow {
    const CMD_QUEUE_AT: Callee = Callee {
        addr: 0x0028_3d70,
        f: ee::s07::f_00283d70,
    };
    const IS_MOVIE_ENTRY: Callee = Callee {
        addr: 0x0027_7dd8,
        f: ee::s07::f_00277dd8,
    };
    const PROCESS_STATE: Callee = Callee {
        addr: 0x0028_2798,
        f: ee::s07::f_00282798,
    };
    const PAUSE_PROCESS: Callee = Callee {
        addr: 0x0028_26d8,
        f: ee::s07::f_002826d8,
    };
    const MOVIE_SET_PAUSED: Callee = Callee {
        addr: 0x0028_3b78,
        f: ee::s07::f_00283b78,
    };
    c.cycles += 8;
    c.g[A1][0] = 0;
    CMD_QUEUE_AT.call(c, 0x0027_7c90)?;
    c.g[S1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = c.g[S1][0];
    IS_MOVIE_ENTRY.call(c, 0x0027_7ca0)?;
    let movie = c.g[V0][0] != 0;
    c.g[A0][0] = Addr(list).lw(c);
    if movie {
        c.cycles += 4;
        c.g[A1][0] = 1;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x500));
        MOVIE_SET_PAUSED.call(c, 0x0027_7ce0)?;
        c.g[V0][0] = Addr(list).off(4).lw(c);
    } else {
        c.cycles += 6;
        c.g[A1][0] = Addr(c.g[S1][0] as u32).off(0xc).lw(c);
        PROCESS_STATE.call(c, 0x0027_7cb0)?;
        let state_less_3 = sx((c.g[V0][0] as u32).wrapping_sub(3));
        c.g[V0][0] = (state_less_3 < 3) as u64;
        if c.g[V0][0] == 0 {
            c.g[V0][0] = Addr(list).off(4).lw(c);
        } else {
            c.cycles += 5;
            c.g[A1][0] = Addr(c.g[S1][0] as u32).off(0xc).lw(c);
            c.g[A0][0] = Addr(list).lw(c);
            PAUSE_PROCESS.call(c, 0x0027_7ccc)?;
            c.g[V0][0] = Addr(list).off(4).lw(c);
        }
    }
    // The cutscene handler (+4) pauses its transition too.
    c.cycles += 2;
    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    if c.g[V0][0] == 0 {
        set_paused_exit_dc4(c, frame);
        return Ok(());
    }
    c.cycles += 12;
    c.g[A1][0] = 1;
    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x84)).lw(c);
    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x64)).lw(c);
    call_ptr(c, 0x002e_a8b8, 0x0027_7cfc)?;
    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    c.g[A1][0] = 0;
    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
    call_ptr(c, 0x0023_0698, 0x0027_7d0c)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x44).lw(c);
    let idle = c.g[V0][0] == 0;
    frame.restore(c, S0, 0x20);
    if idle {
        set_paused_epilogue(c, frame);
        return Ok(());
    }
    c.cycles += 4;
    c.g[A1][0] = 1;
    call_ptr(c, 0x002e_4638, 0x0027_7d24)?;
    frame.restore(c, S0, 0x20);
    set_paused_epilogue(c, frame);
    Ok(())
}

/// The resume branch of [`script_list_set_paused`] (`on` == 0).
pub(crate) fn set_paused_off(c: &mut Cpu, frame: Frame, list: u32) -> Flow {
    const CMD_QUEUE_AT: Callee = Callee {
        addr: 0x0028_3d70,
        f: ee::s07::f_00283d70,
    };
    const IS_MOVIE_ENTRY: Callee = Callee {
        addr: 0x0027_7dd8,
        f: ee::s07::f_00277dd8,
    };
    const PROCESS_STATE: Callee = Callee {
        addr: 0x0028_2798,
        f: ee::s07::f_00282798,
    };
    const RESUME_PROCESS: Callee = Callee {
        addr: 0x0028_2720,
        f: ee::s07::f_00282720,
    };
    const MOVIE_SET_PAUSED: Callee = Callee {
        addr: 0x0028_3b78,
        f: ee::s07::f_00283b78,
    };
    c.cycles += 8;
    c.g[A1][0] = 0;
    CMD_QUEUE_AT.call(c, 0x0027_7d34)?;
    c.g[S1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = c.g[S1][0];
    IS_MOVIE_ENTRY.call(c, 0x0027_7d44)?;
    let movie = c.g[V0][0] != 0;
    c.g[A0][0] = Addr(list).lw(c);
    if movie {
        c.cycles += 4;
        c.g[A1][0] = 0;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x500));
        MOVIE_SET_PAUSED.call(c, 0x0027_7d80)?;
        c.g[V0][0] = Addr(list).off(4).lw(c);
    } else {
        c.cycles += 5;
        c.g[A1][0] = Addr(c.g[S1][0] as u32).off(0xc).lw(c);
        PROCESS_STATE.call(c, 0x0027_7d54)?;
        c.g[V1][0] = 5;
        if c.g[V0][0] != c.g[V1][0] {
            c.g[V0][0] = Addr(list).off(4).lw(c);
        } else {
            c.cycles += 5;
            c.g[A1][0] = Addr(c.g[S1][0] as u32).off(0xc).lw(c);
            c.g[A0][0] = Addr(list).lw(c);
            RESUME_PROCESS.call(c, 0x0027_7d6c)?;
            c.g[V0][0] = Addr(list).off(4).lw(c);
        }
    }
    c.cycles += 2;
    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    if c.g[V0][0] == 0 {
        set_paused_exit_dc4(c, frame);
        return Ok(());
    }
    c.cycles += 12;
    c.g[A1][0] = 0;
    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x84)).lw(c);
    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x64)).lw(c);
    call_ptr(c, 0x002e_a8b8, 0x0027_7d9c)?;
    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    c.g[A1][0] = 0;
    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
    call_ptr(c, 0x0023_0698, 0x0027_7dac)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x44).lw(c);
    let idle = c.g[V0][0] == 0;
    frame.restore(c, S0, 0x20);
    if idle {
        set_paused_epilogue(c, frame);
        return Ok(());
    }
    c.cycles += 2;
    c.g[A1][0] = 0;
    call_ptr(c, 0x002e_4638, 0x0027_7dc4)?;
    set_paused_exit_dc4(c, frame);
    Ok(())
}

/// `break 'b_277dc8` after restoring s0 (the early exits of SetPaused).
pub(crate) fn set_paused_exit_s0(c: &mut Cpu, frame: Frame) {
    frame.restore(c, S0, 0x20);
    set_paused_epilogue(c, frame);
}

/// `break 'b_277dc4`: one more cycle, then the s0 exit.
pub(crate) fn set_paused_exit_dc4(c: &mut Cpu, frame: Frame) {
    c.cycles += 1;
    set_paused_exit_s0(c, frame);
}

/// The epilogue: restore s1 and ra, pop the frame, return.
pub(crate) fn set_paused_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 4;
    frame.restore(c, S1, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
}

/// `ScriptList_StartTransition(list)` (0x277980): starts the transition into
/// the list's next entry (a movie's record, or a script's process info), or
/// reports its progress. Returns the list's transition state (+0xb0) or 0/1
/// while a stop or a wait is pending.
pub fn script_list_start_transition(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        frame.save(c, S3, 0x10);
        frame.save_ra(c, 0);
        c.g[S1][0] = c.g[A0][0];
        let list = c.g[S1][0] as u32;
        c.g[V0][0] = Addr(list).off(0xb0).lw(c);
        let idle = c.g[V0][0] == 0;
        c.g[A0][0] = sx(list.wrapping_add(0xc));
        if !idle {
            c.cycles += 3;
            c.g[V0][0] = Addr(list).off(0xac).lw(c);
            let waiting = c.g[V0][0] == 0;
            c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
            if !waiting {
                // A resume is pending: stop the transition manager.
                c.cycles += 7;
                c.g[A1][0] = 0;
                c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x84).lw(c);
                call_ptr(c, 0x0023_0698, 0x0027_79c0)?;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, 0x002e_4578, 0x0027_79c8)?;
                c.g[V0][0] = 0;
                start_transition_epilogue(c, frame);
                return Ok(());
            }
            c.cycles += 2;
            c.g[V0][0] = 1;
            start_transition_epilogue(c, frame);
            return Ok(());
        }
        if start_transition_main(c)? {
            c.cycles += 1;
            c.g[V0][0] = Addr(list).off(0xb0).lw(c);
        }
        start_transition_epilogue(c, frame);
        Ok(())
    });
}

/// The idle path: the next entry of the queue. `Ok(true)` ends on the normal
/// tail (`break 'b_277be8`), `Ok(false)` returns at once with v0 set.
pub(crate) fn start_transition_main(c: &mut Cpu) -> Result<bool, Unwound> {
    const CMD_QUEUE_AT: Callee = Callee {
        addr: 0x0028_3d70,
        f: ee::s07::f_00283d70,
    };
    const IS_MOVIE_ENTRY: Callee = Callee {
        addr: 0x0027_7dd8,
        f: ee::s07::f_00277dd8,
    };
    c.cycles += 8;
    c.g[A1][0] = 0;
    CMD_QUEUE_AT.call(c, 0x0027_79e0)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S1][0];
    c.g[A1][0] = c.g[S0][0];
    IS_MOVIE_ENTRY.call(c, 0x0027_79f0)?;
    let movie = c.g[V0][0] != 0;
    c.g[A1][0] = c.g[S0][0];
    if movie {
        start_transition_movie(c)
    } else {
        start_transition_script(c)
    }
}

/// A movie entry: its record (from `ScriptList_GetMovieInfo`) gives the
/// duration (+0xc, a float), the transition kind (+4) and the target (+8).
pub(crate) fn start_transition_movie(c: &mut Cpu) -> Result<bool, Unwound> {
    const GET_MOVIE_INFO: Callee = Callee {
        addr: 0x0027_7de8,
        f: ee::s07::f_00277de8,
    };
    const TRANSITION_TARGET: Callee = Callee {
        addr: 0x0027_a4a0,
        f: ee::s07::f_0027a4a0,
    };
    c.cycles += 11;
    c.g[A0][0] = c.g[S1][0];
    GET_MOVIE_INFO.call(c, 0x0027_7b48)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
    call_ptr(c, 0x0023_0698, 0x0027_7b5c)?;
    c.g[S2][0] = c.g[V0][0];
    c.g[V0][0] = Addr(c.g[S2][0] as u32).off(0x44).lw(c);
    if c.g[V0][0] == 0 {
        c.lwc1(1, (c.g[S0][0] as u32).wrapping_add(0xc));
    } else {
        c.cycles += 3;
        c.g[A0][0] = c.g[S2][0];
        call_ptr(c, 0x002e_4578, 0x0027_7b74)?;
        c.lwc1(1, (c.g[S0][0] as u32).wrapping_add(0xc));
    }
    // The duration must be positive (`0.0 < f1`, latched in the FCC bit).
    c.cycles += 5;
    c.f[0] = 0;
    let zero = FpuF32(c.f[0]);
    let duration = FpuF32(c.f[1]);
    let positive = crate::abi::c_lt_s(c, zero, duration);
    c.g[V0][0] = 7;
    if !positive {
        return Ok(true);
    }
    c.cycles += 3;
    c.g[A1][0] = Addr(c.g[S0][0] as u32).off(4).lw(c);
    let captured = c.g[A1][0] == c.g[V0][0];
    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x84c)).lw(c);
    if captured {
        c.cycles += 10;
        c.g[A1][0] = 7;
        c.g[A2][0] = Addr(c.g[S0][0] as u32).off(8).lw(c);
        TRANSITION_TARGET.call(c, 0x0027_7bcc)?;
        c.lwc1(12, (c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = 2;
        c.g[A3][0] = 0;
        call_ptr(c, 0x002e_4540, 0x0027_7be4)?;
        Addr(c.g[S1][0] as u32).off(0xb8).sw(c, 0);
        return Ok(true);
    }
    c.cycles += 10;
    c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
    c.g[A2][0] = Addr(c.g[S0][0] as u32).off(8).lw(c);
    TRANSITION_TARGET.call(c, 0x0027_7ba4)?;
    c.lwc1(12, (c.g[S0][0] as u32).wrapping_add(0xc));
    c.g[A0][0] = c.g[S2][0];
    c.g[A2][0] = c.g[V0][0];
    c.g[A1][0] = 2;
    call_ptr(c, 0x002e_44f0, 0x0027_7bb8)?;
    Addr(c.g[S1][0] as u32).off(0xb8).sw(c, 0);
    Ok(true)
}

/// A script entry: its process (`ScriptEngine_GetProcessInSeq`) gives the
/// transition info (`ScriptData_GetInfo`): three durations (+0x12, +0x14,
/// +0x16), a kind (+0x10) and a target (+0x11).
pub(crate) fn start_transition_script(c: &mut Cpu) -> Result<bool, Unwound> {
    const PROCESS_IN_SEQ: Callee = Callee {
        addr: 0x0028_2bf0,
        f: ee::s07::f_00282bf0,
    };
    const SCRIPT_DATA_INFO: Callee = Callee {
        addr: 0x0027_c070,
        f: ee::s07::f_0027c070,
    };
    const TRANSITION_TARGET: Callee = Callee {
        addr: 0x0027_a4a0,
        f: ee::s07::f_0027a4a0,
    };
    c.cycles += 14;
    c.g[A1][0] = Addr(c.g[S0][0] as u32).off(0xc).lw(c);
    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x84c)).lw(c);
    PROCESS_IN_SEQ.call(c, 0x0027_7a04)?;
    c.g[A0][0] = c.g[V0][0];
    SCRIPT_DATA_INFO.call(c, 0x0027_7a0c)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = 0;
    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
    call_ptr(c, 0x0023_0698, 0x0027_7a20)?;
    c.g[S2][0] = c.g[V0][0];
    c.g[V0][0] = Addr(c.g[S2][0] as u32).off(0x44).lw(c);
    if c.g[V0][0] == 0 {
        c.g[V0][0] = Addr(c.g[S0][0] as u32).off(0x12).lh(c);
    } else {
        c.cycles += 3;
        c.g[A0][0] = c.g[S2][0];
        call_ptr(c, 0x002e_4578, 0x0027_7a38)?;
        c.g[V0][0] = Addr(c.g[S0][0] as u32).off(0x12).lh(c);
    }
    // The three durations: nothing to start when they sum to 0 or less.
    c.cycles += 6;
    c.g[V1][0] = Addr(c.g[S0][0] as u32).off(0x14).lh(c);
    c.g[A0][0] = Addr(c.g[S0][0] as u32).off(0x16).lh(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    let none = (c.g[V0][0] as i64) <= 0;
    c.g[V0][0] = 7;
    if none {
        return Ok(true);
    }
    c.cycles += 3;
    c.g[A1][0] = Addr(c.g[S0][0] as u32).off(0x10).lb(c);
    let captured = c.g[A1][0] == c.g[V0][0];
    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x84c)).lw(c);
    if captured {
        // A captured transition (kind 7).
        c.cycles += 14;
        c.g[A1][0] = 7;
        c.g[A2][0] = Addr(c.g[S0][0] as u32).off(0x11).lb(c);
        TRANSITION_TARGET.call(c, 0x0027_7afc)?;
        c.g[V1][0] = Addr(c.g[S0][0] as u32).off(0x12).lh(c);
        c.g[A0][0] = c.g[S2][0];
        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x47f8));
        c.g[A2][0] = c.g[V0][0];
        c.f[12] = FpuF32::from_i32(c.g[V1][0] as u32 as i32).0;
        c.g[A1][0] = 2;
        c.g[A3][0] = 0;
        c.f[12] = (FpuF32(c.f[12]) * FpuF32(c.f[0])).0;
        call_ptr(c, 0x002e_4540, 0x0027_7b24)?;
        Addr(c.g[S1][0] as u32).off(0xb8).sw(c, 0);
    } else {
        // A transition to the first target; none means it cannot start.
        c.cycles += 6;
        c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
        c.g[A2][0] = Addr(c.g[S0][0] as u32).off(0x11).lb(c);
        TRANSITION_TARGET.call(c, 0x0027_7a6c)?;
        c.g[S3][0] = c.g[V0][0];
        if c.g[S3][0] == 0 {
            c.cycles += 2;
            c.g[V0][0] = 0;
            return Ok(false);
        }
        c.g[A1][0] = Addr(c.g[S0][0] as u32).off(0x10).lb(c);
        c.cycles += 28;
        c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
        c.g[A2][0] = Addr(c.g[S0][0] as u32).off(0x11).lb(c);
        TRANSITION_TARGET.call(c, 0x0027_7a8c)?;
        c.g[A3][0] = Addr(c.g[S0][0] as u32).off(0x12).lh(c);
        c.g[A0][0] = c.g[S2][0];
        c.g[V1][0] = Addr(c.g[S0][0] as u32).off(0x14).lh(c);
        c.g[A2][0] = c.g[S3][0];
        c.g[A1][0] = Addr(c.g[S0][0] as u32).off(0x16).lh(c);
        c.f[12] = FpuF32::from_i32(c.g[A3][0] as u32 as i32).0;
        c.f[13] = FpuF32::from_i32(c.g[V1][0] as u32 as i32).0;
        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x47fc));
        c.f[14] = FpuF32::from_i32(c.g[A1][0] as u32 as i32).0;
        c.g[A3][0] = c.g[V0][0];
        c.f[12] = (FpuF32(c.f[12]) * FpuF32(c.f[0])).0;
        c.g[A1][0] = 2;
        c.f[13] = (FpuF32(c.f[13]) * FpuF32(c.f[0])).0;
        c.g[T0][0] = 0;
        c.f[14] = (FpuF32(c.f[14]) * FpuF32(c.f[0])).0;
        c.g[T1][0] = 0;
        call_ptr(c, 0x002e_4370, 0x0027_7adc)?;
        c.g[V1][0] = Addr(c.g[S0][0] as u32).off(0x14).lh(c);
        c.g[V0][0] = Addr(c.g[S0][0] as u32).off(0x12).lh(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        let frames = c.g[V0][0];
        Addr(c.g[S1][0] as u32).off(0xb8).sw(c, frames);
    }
    // The started transition's frames: the list then waits for it.
    c.cycles += 3;
    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0xb8).lw(c);
    let no_frames = (c.g[V0][0] as i64) <= 0;
    c.g[V0][0] = 1;
    if no_frames {
        return Ok(true);
    }
    c.cycles += 3;
    Addr(c.g[S1][0] as u32).off(0xac).sw(c, 0);
    let one = c.g[V0][0];
    Addr(c.g[S1][0] as u32).off(0xb0).sw(c, one);
    Ok(true)
}

/// The epilogue of [`script_list_start_transition`].
pub(crate) fn start_transition_epilogue(c: &mut Cpu, frame: Frame) {
    c.cycles += 7;
    frame.restore(c, S0, 0x40);
    frame.restore(c, S1, 0x30);
    frame.restore(c, S2, 0x20);
    frame.restore(c, S3, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
}

/// `ScriptList_TakeFrom` (0x00276198): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn script_list_take_from(c: &mut Cpu) {
    if c.pc != 0x00276198 {
        return script_list_take_from_resume(c);
    }
    guest(c, |c| {
        c.cycles += 15;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S0][0] = c.g[A0][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S1][0] = c.g[A1][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
        c.g[RA][0] = sx(0x002761c0);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        Callee {
            addr: 0x00283d28,
            f: ee::s07::ScriptCmdQueue_Count,
        }
        .call(c, 0x002761c0)?;
        c.g[S3][0] = c.g[V0][0];
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xa4));
        c.g[V0][0] = 0x3;
        let t = c.g[V1][0] != c.g[V0][0];
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0xc));
        'out: {
            if !t {
                // 0x2761d4: the source list is in state 3: nothing to take.
                c.cycles += 2;
                c.g[V0][0] = 0u64;
                break 'out;
            }
            // 0x2761dc
            c.cycles += 4;
            c.g[RA][0] = sx(0x002761e4);
            c.g[S2][0] = c.g[A0][0];
            Callee {
                addr: 0x00283d28,
                f: ee::s07::ScriptCmdQueue_Count,
            }
            .call(c, 0x002761e4)?;
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = c.g[S2][0];
            if t {
                c.cycles += 1;
                c.g[V0][0] = 0x1;
                break 'out;
            }
            // 0x2761ec (always continues at 0x276204)
            c.cycles += 2;
            loop {
                // 0x276204
                c.cycles += 4;
                c.g[RA][0] = sx(0x0027620c);
                c.g[A1][0] = c.g[SP][0];
                Callee {
                    addr: 0x00283dc0,
                    f: ee::s07::ScriptCmdQueue_Pop,
                }
                .call(c, 0x0027620c)?;
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
                if !t {
                    break;
                }
                if back_edge_unwinds(c, 0x002761f8) {
                    return Ok(());
                }
                // 0x2761f8
                c.cycles += 3;
                c.g[RA][0] = sx(0x00276200);
                c.g[A1][0] = c.g[SP][0];
                Callee {
                    addr: 0x00283c80,
                    f: ee::s07::ScriptCmdQueue_Push,
                }
                .call(c, 0x00276200)?;
                c.g[A0][0] = c.g[S2][0];
            }
            // 0x276214
            c.cycles += 6;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x00276220);
            c.g[A1][0] = 0x1;
            Callee {
                addr: 0x00276868,
                f: ee::s07::ScriptList_Stop,
            }
            .call(c, 0x00276220)?;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa4));
            let t = c.g[V0][0] == 0u64;
            c.g[V0][0] = 0x1;
            if t {
                break 'out;
            }
            // 0x27622c
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
            let t = (c.g[V0][0] as i64) >= 0;
            c.g[V0][0] = 0x1;
            if t {
                break 'out;
            }
            // 0x276238
            c.cycles += 5;
            c.g[A1][0] = c.g[S3][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x00276248);
            c.g[A2][0] = 0u64;
            Callee {
                addr: 0x00277450,
                f: ee::s07::ScriptList_PrepareEntry,
            }
            .call(c, 0x00276248)?;
            c.sw((c.g[S0][0] as u32).wrapping_add(0xbc), c.g[V0][0]);
            // 0x27624c
            c.cycles += 1;
            c.g[V0][0] = 0x1;
        }
        // 0x276250
        c.cycles += 7;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `script_list_take_from` (converted from the `generated` body): any entry
/// other than 0x00276198, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn script_list_take_from_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00276198 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S0][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    c.g[RA][0] = sx(0x002761c0);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
                    Callee {
                        addr: 0x00283d28,
                        f: ee::s07::ScriptCmdQueue_Count,
                    }
                    .call(c, 0x002761c0)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xa4));
                    c.g[V0][0] = 0x3;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0xc));
                    if t {
                        pc = 0x002761dc;
                        continue;
                    }
                    pc = 0x002761d4;
                    continue;
                }
                0x002761d4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00276250;
                        continue;
                    }
                    pc = 0x002761dc;
                    continue;
                }
                0x002761dc => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002761e4);
                    c.g[S2][0] = c.g[A0][0];
                    Callee {
                        addr: 0x00283d28,
                        f: ee::s07::ScriptCmdQueue_Count,
                    }
                    .call(c, 0x002761e4)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x0027624c;
                        continue;
                    }
                    pc = 0x002761ec;
                    continue;
                }
                0x002761ec => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00276204;
                        continue;
                    }
                    pc = 0x002761f4;
                    continue;
                }
                0x002761f4 => {
                    c.cycles += 1;
                    pc = 0x002761f8;
                    continue;
                }
                0x002761f8 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x00276200);
                    c.g[A1][0] = c.g[SP][0];
                    Callee {
                        addr: 0x00283c80,
                        f: ee::s07::ScriptCmdQueue_Push,
                    }
                    .call(c, 0x00276200)?;
                    c.g[A0][0] = c.g[S2][0];
                    pc = 0x00276204;
                    continue;
                }
                0x00276204 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027620c);
                    c.g[A1][0] = c.g[SP][0];
                    Callee {
                        addr: 0x00283dc0,
                        f: ee::s07::ScriptCmdQueue_Pop,
                    }
                    .call(c, 0x0027620c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
                    if t {
                        if back_edge_unwinds(c, 0x002761f8) {
                            return Ok(());
                        }
                        pc = 0x002761f8;
                        continue;
                    }
                    pc = 0x00276214;
                    continue;
                }
                0x00276214 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00276220);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x00276868,
                        f: ee::s07::ScriptList_Stop,
                    }
                    .call(c, 0x00276220)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00276250;
                        continue;
                    }
                    pc = 0x0027622c;
                    continue;
                }
                0x0027622c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00276250;
                        continue;
                    }
                    pc = 0x00276238;
                    continue;
                }
                0x00276238 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00276248);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x00277450,
                        f: ee::s07::ScriptList_PrepareEntry,
                    }
                    .call(c, 0x00276248)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xbc), c.g[V0][0]);
                    pc = 0x0027624c;
                    continue;
                }
                0x0027624c => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x00276250;
                    continue;
                }
                0x00276250 => {
                    c.cycles += 7;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00276198, 0x0027626c);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {

    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as TEST_RA;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;

    // ------------------------------------------------------ script engine

    // ------------------------------------------------------------------
    // Script engine.

    // ----------------------------------------------------------- script list

    // --------------------------------------------------------- script engine

    // ------------------------------------------------------------------
    // Script.

    // -----------------------------------------------------------------------
    // Script lists.

    // ------------------------------------------------------------------
    // Script list.

    // ------------------------------------------------------------------
    // Script list update.

    const SL_LIST: u32 = DATA + 0x100;
    const SL_ENGINE: u32 = DATA + 0x1000;
    const SL_INSEQ: u32 = DATA + 0x3000;
    const SL_MOVIE: u32 = DATA + 0x3800;
    const SL_WORLD: u32 = DATA + 0x5000;
    const SL_APP: u32 = DATA + 0x5100;
    const SL_PLAYER: u32 = DATA + 0x5200;
    const SL_TABLE: u32 = DATA + 0x5400;

    /// The shape of a [`script_list_fixture`].
    #[derive(Clone, Copy)]
    struct SlShape {
        state: u32,
        start_pending: u32,
        nested: u32,
        transition: u32,
        resume_wait: u32,
        resume_pending: u32,
        paused: u32,
        next: u32,
        skip_wait: u32,
        /// The engine's movie playing (`*p` = an id, active): every callee
        /// that would stop it (`ScriptList_NextEntry`) is kept off by a
        /// pausing next entry (+0xbc = 1, a movie without an id).
        movie_playing: bool,
        /// The player's effect (+0x44) running.
        player_fx: u32,
        /// The current entry is a movie (else a script).
        head_movie: bool,
        head_movie_id: u32,
        /// The script process (id -1, the record at engine+0x29c): present,
        /// its state (never 1, which launches) and its sequence's state.
        proc_present: u32,
        proc_state: u32,
        inseq_state: u32,
    }

    /// A script list at [`SL_LIST`] with a three-entry queue, its engine
    /// (one script process record, id -1, and the movie player at +0x500),
    /// the world's app with the player and an empty UI state table. Scripts
    /// in the queue have id -1, so popping them stops nothing, and an idle
    /// movie player (`p` = 0) makes starting and stopping movies no-ops.
    fn script_list_fixture(c: &mut Cpu, r: &mut Rng, s: SlShape) {
        clear(c, SL_LIST, 0x40);
        clear(c, SL_ENGINE, 0x180);
        clear(c, SL_INSEQ, 0x20);
        clear(c, SL_MOVIE, 0x10);
        clear(c, SL_WORLD, 0x200);
        clear(c, SL_TABLE, 0x20);
        w(c, GAME_GP.wrapping_sub(0x848), SL_WORLD);
        w(c, GAME_GP.wrapping_sub(0x84c), SL_ENGINE);
        w(c, SL_WORLD + 0x84, SL_APP);
        w(c, SL_APP + 0x5c, SL_PLAYER);
        w(c, SL_APP + 0x48, SL_TABLE);
        w(c, SL_PLAYER + 0x44, s.player_fx);
        w(c, SL_PLAYER + 0x6c, u32::MAX);
        // The process record of id -1.
        let rec = SL_ENGINE + 0x29c;
        w(c, rec, SL_INSEQ);
        w(c, rec + 4, s.proc_state);
        w(c, rec + 0x20, s.proc_present);
        w(c, SL_INSEQ + 0x20, s.inseq_state);
        w(c, SL_INSEQ + 0x2c, r.next_u32() % 3);
        // The movie player.
        if s.movie_playing {
            w(c, SL_ENGINE + 0x500, SL_MOVIE);
            w(c, SL_ENGINE + 0x504, 1);
            w(c, SL_MOVIE, 7);
        }
        // The list.
        let l = SL_LIST;
        w(c, l, SL_ENGINE);
        w(c, l + 8, r.next_u32() % 4);
        let fields = [
            (0xa4, s.state),
            (0xa8, s.paused),
            (0xac, s.resume_pending),
            (0xb0, s.transition),
            (0xb4, s.start_pending),
            (0xb8, s.resume_wait),
            (0xbc, s.next),
            (0xc4, s.nested),
            (0xc8, s.skip_wait),
        ];
        for (off, v) in fields {
            w(c, l + off, v);
        }
        // The queue: three entries from a random read slot; the second is a
        // movie without an id (it pauses the list when it is next), the third
        // a movie with one.
        let q = l + 0xc;
        let read = r.next_u32() % 5;
        w(c, q + 0x8c, read);
        w(c, q + 0x90, (read + 3) % 5);
        w(c, q + 0x94, 0);
        let entries = [
            if s.head_movie {
                (29 + r.next_u32() % 4, s.head_movie_id)
            } else {
                (r.next_u32() % 29, u32::MAX)
            },
            (30, u32::MAX),
            (31, 2),
        ];
        for (i, (kind, id)) in entries.into_iter().enumerate() {
            let e = q + ((read + i as u32) % 5) * 0x1c;
            w(c, e, kind);
            w(c, e + 8, r.next_u32() % 16);
            w(c, e + 0xc, id);
        }
        c.g[A0][0] = sx(l);
    }

    /// Updates of a playing list until the countdown at `field` (+0xb8 the
    /// resume wait, +0xc8 the skip wait) of `frames` 60 Hz frames runs out,
    /// at game rate `hz`.
    fn script_list_wait_updates(hz: u32, field: u32, frames: u32) -> u32 {
        let mut c = crate::difftest::fresh();
        let c = &mut *c;
        let mut r = machine(c, 3, 0x276cc8, 0);
        let s = SlShape {
            state: 3,
            start_pending: 0,
            nested: 0,
            transition: (field == 0xb8) as u32,
            resume_wait: if field == 0xb8 { frames } else { 0 },
            resume_pending: 1,
            paused: 0,
            next: u32::MAX,
            skip_wait: if field == 0xc8 { frames } else { 0 },
            movie_playing: false,
            player_fx: 1,
            head_movie: false,
            head_movie_id: 0,
            proc_present: 1,
            proc_state: 3,
            inseq_state: 0,
        };
        script_list_fixture(c, &mut r, s);
        crate::tick::set_for_test(c, hz);
        let mut updates = 0;
        while c.bus.read32(SL_LIST + field) != 0 {
            updates += 1;
            assert!(updates < 1000);
            c.g[A0][0] = sx(SL_LIST);
            script_list_update(c);
            assert_eq!(c.pc, TEST_RA, "{hz} Hz: update {updates} did not return");
        }
        updates
    }

    /// The resume and skip waits count 60 Hz frames: a 30-frame wait runs
    /// out after 30 updates at 60 Hz and after the same time at 120 / 240 Hz
    /// (its first frame on the first update, then one per `rate/60`).
    #[test]
    fn script_list_update_waits_follow_the_rate() {
        for field in [0xb8u32, 0xc8] {
            assert_eq!(script_list_wait_updates(60, field, 30), 30, "{field:#x}");
            for hz in [120u32, 240] {
                let q = hz / 60;
                assert_eq!(
                    script_list_wait_updates(hz, field, 30),
                    30 * q - (q - 1),
                    "{field:#x} at {hz} Hz"
                );
            }
        }
    }
}
