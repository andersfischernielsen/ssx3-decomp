//! `racestate` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-racestate-1`): the three race-state handler updates (game-init, freeride and
//! countdown) and the six handler enter/exit callbacks.
//!
//! The AI race manager (`AIRaceState`) stays in guest RAM at its original layout and is reached
//! through the named offsets below: the frame counter (`+0x08`), the CPU-active flag (`+0x14`) and
//! the countdown frames (`+0x1c`). Calls into code that is still register-level go through
//! `call_full` by address with whole 64-bit argument lanes (`AI_SetRaceState` receives the whole
//! incoming `a1` object pointer in `a0`, same-unit call included so the call logs match the
//! generated twins').
//!
//! Tick rate: `RaceStateCountdown_Update` keeps the hand-written wrapper's configured-rate guard
//! on the frame counter (`ssx3_game_base::tick::frame60_by_count`): the countdown is in 60 Hz
//! frames and counts down once per `rate / 60` ticks above 60 Hz. The boundary fixtures run at
//! 60 Hz, where every call steps; the typed-only rate and snapshot tests cover 60/120/144/240 Hz.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! the stale argument registers and scratch values for callees that ignore them (the zeroed
//! `a2`..`t3` lanes), and the incidental `v0` of void paths other than the countdown decrement,
//! whose live `v0` is preserved through the adapter (the expiration call path leaves whatever the
//! callee returned). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `AI_SetRaceState(AIRaceState* race, int state)` (0x00113b10).
const AI_SET_RACE_STATE: u32 = 0x0011_3b10;

// --- Guest data and AI race-manager offsets. ---------------------------------------------------

/// `AIRaceState` fields (`world.md`: `frameCount`, `cpuActive`, `countdownFrames`).
const AI_FRAME_COUNT: u32 = 0x08;
const AI_CPU_ACTIVE: u32 = 0x14;
const AI_COUNTDOWN_FRAMES: u32 = 0x1c;

/// Race state ids passed to `AI_SetRaceState` and the countdown's initial 180 frames (`0xb4`).
const RACE_STATE_GAME_INIT: u64 = 2;
const RACE_STATE_FREERIDE: u64 = 5;
const RACE_STATE_RACE: u64 = 5;
const COUNTDOWN_INITIAL_FRAMES: u64 = 0xb4;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- RaceStateGameInit_Update (0x00113cc0). ----------------------------------------------------

/// `void RaceStateGameInit_Update(AIRaceState *state, AIRaceState *next)` (0x113cc0): set the
/// object in `a1` to race state 2, forwarding its whole 64-bit pointer as `a0` to
/// `AI_SetRaceState`; the caller's `a0` is ignored.
pub fn race_state_game_init_update(c: &mut Cpu, state_full: u64) -> R<()> {
    call_full(
        c,
        AI_SET_RACE_STATE,
        [state_full, RACE_STATE_GAME_INIT, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- RaceStateFreeride_Update (0x00113cf0). ----------------------------------------------------

/// `void RaceStateFreeride_Update(AIRaceState *state, AIRaceState *next)` (0x113cf0): set the
/// object in `a1` to race state 5, forwarding its whole 64-bit pointer as `a0` to
/// `AI_SetRaceState`; the caller's `a0` is ignored.
pub fn race_state_freeride_update(c: &mut Cpu, state_full: u64) -> R<()> {
    call_full(
        c,
        AI_SET_RACE_STATE,
        [state_full, RACE_STATE_FREERIDE, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- RaceStateCountdown_Update (0x00113d48). ---------------------------------------------------

/// `void RaceStateCountdown_Update(AIRaceState *state, AIRaceState *next)` (0x113d48): tick the
/// countdown at `+0x1c`; when it expires (pre-tick value <= 0), set the object in `a1` to race
/// state 5 through `AI_SetRaceState` with its whole 64-bit pointer in `a0`.
///
/// The hand-written wrapper's configured-rate guard stays: when the timer is positive and this
/// is not a 60 Hz frame of the frame counter at `+0x08`, nothing happens. Returns `None` when no
/// decrement store was made (the rate guard or the expiration call, where the callee's `v0`
/// stays live), or `Some(next)` with the sign-extended decremented value the old body leaves in
/// `v0` and stores.
pub fn race_state_countdown_update(c: &mut Cpu, state_full: u64) -> R<Option<u64>> {
    let state = state_full as u32;
    let value = rd32(c, state.wrapping_add(AI_COUNTDOWN_FRAMES));
    let count = rd32(c, state.wrapping_add(AI_FRAME_COUNT));
    if (value as i32) > 0 && !ssx3_game_base::tick::frame60_by_count(c, count) {
        return Ok(None);
    }
    let timer = state.wrapping_add(AI_COUNTDOWN_FRAMES);
    let remaining = c.lw(timer);
    let next = sx((remaining as u32).wrapping_sub(1));
    if (remaining as i64) > 0 {
        c.sw(timer, next);
        Ok(Some(next))
    } else {
        call_full(
            c,
            AI_SET_RACE_STATE,
            [state_full, RACE_STATE_RACE, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(None)
    }
}

// --- RaceStateGameInit_Enter (0x00113cb8). ----------------------------------------------------

/// `void RaceStateGameInit_Enter(AIRaceState *state, AIRaceState *next)` (0x113cb8): empty body.
pub fn race_state_game_init_enter() {}

// --- RaceStateGameInit_Exit (0x00113ce0). -----------------------------------------------------

/// `void RaceStateGameInit_Exit(AIRaceState *state, AIRaceState *next)` (0x113ce0): empty body.
pub fn race_state_game_init_exit() {}

// --- RaceStateFreeride_Enter (0x00113ce8). ----------------------------------------------------

/// `void RaceStateFreeride_Enter(AIRaceState *state, AIRaceState *next)` (0x113ce8): clear the
/// AI's CPU-active flag at `+0x14`.
pub fn race_state_freeride_enter(c: &mut Cpu, state_full: u64) {
    let state = state_full as u32;
    c.sw(state.wrapping_add(AI_CPU_ACTIVE), 0);
}

// --- RaceStateFreeride_Exit (0x00113d10). -----------------------------------------------------

/// `void RaceStateFreeride_Exit(AIRaceState *state, AIRaceState *next)` (0x113d10): empty body.
pub fn race_state_freeride_exit() {}

// --- RaceStateCountdown_Enter (0x00113d38). ---------------------------------------------------

/// `void RaceStateCountdown_Enter(AIRaceState *state, AIRaceState *next)` (0x113d38): set the
/// countdown at `+0x1c` to 180 frames (`0xb4`) and leave 180 in `v0`.
pub fn race_state_countdown_enter(c: &mut Cpu, state_full: u64) -> u64 {
    let state = state_full as u32;
    c.sw(
        state.wrapping_add(AI_COUNTDOWN_FRAMES),
        COUNTDOWN_INITIAL_FRAMES,
    );
    COUNTDOWN_INITIAL_FRAMES
}

// --- RaceStateCountdown_Exit (0x00113d80). ----------------------------------------------------

/// `void RaceStateCountdown_Exit(AIRaceState *state, AIRaceState *next)` (0x113d80): clear the
/// countdown at `+0x1c`.
pub fn race_state_countdown_exit(c: &mut Cpu, state_full: u64) {
    let state = state_full as u32;
    c.sw(state.wrapping_add(AI_COUNTDOWN_FRAMES), 0);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            c.g[V0][0] = v;
        }
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_race_state_game_init_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = race_state_game_init_update(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_race_state_freeride_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = race_state_freeride_update(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_race_state_countdown_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = race_state_countdown_update(c, arg64(c, 1));
    done_opt_u64(c, ra, r);
}

fn a_race_state_game_init_enter(c: &mut Cpu) {
    race_state_game_init_enter();
    ret(c);
}

fn a_race_state_game_init_exit(c: &mut Cpu) {
    race_state_game_init_exit();
    ret(c);
}

fn a_race_state_freeride_enter(c: &mut Cpu) {
    race_state_freeride_enter(c, arg64(c, 1));
    ret(c);
}

fn a_race_state_freeride_exit(c: &mut Cpu) {
    race_state_freeride_exit();
    ret(c);
}

fn a_race_state_countdown_enter(c: &mut Cpu) {
    let v = race_state_countdown_enter(c, arg64(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_race_state_countdown_exit(c: &mut Cpu) {
    race_state_countdown_exit(c, arg64(c, 1));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_3cc0,
        a_race_state_game_init_update,
        "RaceStateGameInit_Update",
    ),
    (
        0x0011_3cf0,
        a_race_state_freeride_update,
        "RaceStateFreeride_Update",
    ),
    (
        0x0011_3d48,
        a_race_state_countdown_update,
        "RaceStateCountdown_Update",
    ),
    (
        0x0011_3cb8,
        a_race_state_game_init_enter,
        "RaceStateGameInit_Enter",
    ),
    (
        0x0011_3ce0,
        a_race_state_game_init_exit,
        "RaceStateGameInit_Exit",
    ),
    (
        0x0011_3ce8,
        a_race_state_freeride_enter,
        "RaceStateFreeride_Enter",
    ),
    (
        0x0011_3d10,
        a_race_state_freeride_exit,
        "RaceStateFreeride_Exit",
    ),
    (
        0x0011_3d38,
        a_race_state_countdown_enter,
        "RaceStateCountdown_Enter",
    ),
    (
        0x0011_3d80,
        a_race_state_countdown_exit,
        "RaceStateCountdown_Exit",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x35a0;
    const MAGIC: u32 = 0x5e24_002b;

    /// This module's private fixture range: DATA + 0x118_0000 .. DATA + 0x11c_0000.
    const F: u32 = DATA + 0x118_0000;
    const RESULT: u32 = F;
    const STATE: u32 = F + 0x1000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callee. -------------------------------------------------------------------

    fn fake_ai_set_race_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_set_race_state),
                ssx3_ee::s00::f_00113b10__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, AI_SET_RACE_STATE, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00113B10),
                fake_ai_set_race_state,
                prev_cell(fake_ai_set_race_state),
            );
        });
        c.bus.write32(GATE, MAGIC);
        // In the typed-only rate tests the fake runs outside boundary mode and reads this
        // word; zero would make its first call (n == 0) unwind.
        c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = full64(&mut r) | 1;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    fn state_ptr(r: &mut Rng, seed: u32) -> u64 {
        ptr_hi(STATE + 0x10 * (seed % 8), high_bits(r, seed))
    }

    // --- RaceStateGameInit_Update (0x00113cc0). ----------------------------------------------
    // Branches: none (one unconditional AI_SetRaceState call). Fixture covers whole 64-bit `a1`
    // pointer with zero/noncanonical high words, distinct incoming `a0`, and journals the call's
    // whole `a0` and `a1 = 2`; `v0` compared.

    pair_u64!(
        old_game_init_update,
        new_game_init_update,
        ssx3_ee::s00::f_00113cc0__generated,
        a_race_state_game_init_update
    );

    #[test]
    fn race_state_game_init_update_boundary() {
        fakes::boundary(
            old_game_init_update,
            new_game_init_update,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3cc0);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
        );
    }

    // --- RaceStateFreeride_Update (0x00113cf0). ----------------------------------------------
    // Branches: none (one unconditional AI_SetRaceState call). Same fixture, call `a1 = 5`.

    pair_u64!(
        old_freeride_update,
        new_freeride_update,
        ssx3_ee::s00::f_00113cf0__generated,
        a_race_state_freeride_update
    );

    #[test]
    fn race_state_freeride_update_boundary() {
        fakes::boundary(old_freeride_update, new_freeride_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0011_3cf0);
            fill(c, &mut r, STATE, 0x40);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = state_ptr(&mut r, seed);
        });
    }

    // --- RaceStateCountdown_Update (0x00113d48). ---------------------------------------------
    // Branches: positive countdown (1, 2, 0x7fff_ffff and a random positive value) -> decrement
    // and store; zero/negative (0, -1, -2, 0x8000_0000) -> AI_SetRaceState(5) without a store.
    // The frame counter at +0x08 and the timer's other words are random; the whole 64-bit `a1`
    // pointer varies (call forwards it as whole `a0`). Not reached: the configured-rate guard
    // (60 Hz boundary) and an unwinding callee.

    pair_u64!(
        old_countdown_update,
        new_countdown_update,
        ssx3_ee::s00::f_00113d48__generated,
        a_race_state_countdown_update
    );

    #[test]
    fn race_state_countdown_update_boundary() {
        fakes::boundary(
            old_countdown_update,
            new_countdown_update,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3d48);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                let state_full = state_ptr(&mut r, seed);
                c.g[A1][0] = state_full;
                let state = state_full as u32;
                let timer = match seed % 8 {
                    0 => 1u32,
                    1 => 2,
                    2 => 0x7fff_ffff,
                    3 => 0,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    6 => 0xffff_fffe,
                    _ => 2 + r.next_u32() % 1000,
                };
                put32(c, state.wrapping_add(AI_COUNTDOWN_FRAMES), timer);
            },
        );
    }

    /// One countdown tick of the typed body; bumps the AI frame counter (+0x08) as the game's
    /// update does.
    fn countdown_tick(c: &mut Cpu, state: u32) {
        let r = race_state_countdown_update(c, state as u64);
        assert!(r.is_ok());
        let count = c.bus.read32(state + AI_FRAME_COUNT);
        c.bus.write32(state + AI_FRAME_COUNT, count.wrapping_add(1));
    }

    /// 180 frames take 3 s at 60, 120, 144 and 240 Hz: down by 60 each second.
    #[test]
    fn race_state_countdown_update_rate() {
        for hz in [60u32, 120, 144, 240] {
            let mut c = crate::difftest::fresh();
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            arm(&mut c);
            put32(&mut c, STATE + AI_COUNTDOWN_FRAMES, 180);
            put32(&mut c, STATE + AI_FRAME_COUNT, 0);
            for sec in 1..=3u32 {
                for _ in 0..hz {
                    countdown_tick(&mut c, STATE);
                }
                assert_eq!(
                    c.bus.read32(STATE + AI_COUNTDOWN_FRAMES),
                    180 - 60 * sec,
                    "{hz} Hz, {sec} s"
                );
            }
        }
    }

    /// Restored at any tick of a recorded countdown (timer and counter), it counts down on the
    /// same ticks as the recording.
    #[test]
    fn race_state_countdown_update_resumes_from_a_snapshot() {
        for hz in [120u32, 144, 240] {
            let mut live = crate::difftest::fresh();
            ssx3_game_base::tick::set_for_test(&mut live, hz);
            arm(&mut live);
            live.bus.write32(STATE + AI_COUNTDOWN_FRAMES, 180);
            live.bus.write32(STATE + AI_FRAME_COUNT, 0);
            let mut states = Vec::new();
            for _ in 0..3 * hz {
                states.push((
                    live.bus.read32(STATE + AI_COUNTDOWN_FRAMES),
                    live.bus.read32(STATE + AI_FRAME_COUNT),
                ));
                countdown_tick(&mut live, STATE);
            }
            states.push((
                live.bus.read32(STATE + AI_COUNTDOWN_FRAMES),
                live.bus.read32(STATE + AI_FRAME_COUNT),
            ));
            for start in [1usize, 2, 3, 5, hz as usize - 1, 2 * hz as usize + 1] {
                let mut replay = crate::difftest::fresh();
                ssx3_game_base::tick::set_for_test(&mut replay, hz);
                arm(&mut replay);
                replay
                    .bus
                    .write32(STATE + AI_COUNTDOWN_FRAMES, states[start].0);
                replay.bus.write32(STATE + AI_FRAME_COUNT, states[start].1);
                for (k, want) in states.iter().enumerate().skip(start) {
                    let got = (
                        replay.bus.read32(STATE + AI_COUNTDOWN_FRAMES),
                        replay.bus.read32(STATE + AI_FRAME_COUNT),
                    );
                    assert_eq!(got, *want, "{hz} Hz, restored at tick {start}, tick {k}");
                    if k + 1 < states.len() {
                        countdown_tick(&mut replay, STATE);
                    }
                }
            }
        }
    }

    // --- RaceStateGameInit_Enter (0x00113cb8). ------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip): straight-line no-op, no branches, no calls,
    // no writes; `ra` low word and the other registers vary with the seed, `v0` preserved.

    pair_u64!(
        old_game_init_enter,
        new_game_init_enter,
        ssx3_ee::s00::f_00113cb8__generated,
        a_race_state_game_init_enter
    );

    #[test]
    fn race_state_game_init_enter_boundary() {
        fakes::boundary_mapped(
            old_game_init_enter,
            new_game_init_enter,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3cb8);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateGameInit_Exit (0x00113ce0). -------------------------------------------------
    // Leaf: straight-line no-op, no branches, no calls, no writes; `ra` low word varies, `v0`
    // preserved.

    pair_u64!(
        old_game_init_exit,
        new_game_init_exit,
        ssx3_ee::s00::f_00113ce0__generated,
        a_race_state_game_init_exit
    );

    #[test]
    fn race_state_game_init_exit_boundary() {
        fakes::boundary_mapped(
            old_game_init_exit,
            new_game_init_exit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3ce0);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateFreeride_Enter (0x00113ce8). ------------------------------------------------
    // Leaf: straight-line single 32-bit store of zero at `a1 + 0x14`, no branches, no calls. The
    // pointer low word sweeps the fixture object on aligned offsets and the high word varies;
    // `v0` preserved.

    pair_u64!(
        old_freeride_enter,
        new_freeride_enter,
        ssx3_ee::s00::f_00113ce8__generated,
        a_race_state_freeride_enter
    );

    #[test]
    fn race_state_freeride_enter_boundary() {
        fakes::boundary_mapped(
            old_freeride_enter,
            new_freeride_enter,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3ce8);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateFreeride_Exit (0x00113d10). -------------------------------------------------
    // Leaf: straight-line no-op, no branches, no calls, no writes; `v0` preserved.

    pair_u64!(
        old_freeride_exit,
        new_freeride_exit,
        ssx3_ee::s00::f_00113d10__generated,
        a_race_state_freeride_exit
    );

    #[test]
    fn race_state_freeride_exit_boundary() {
        fakes::boundary_mapped(
            old_freeride_exit,
            new_freeride_exit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3d10);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateCountdown_Enter (0x00113d38). -----------------------------------------------
    // Leaf: straight-line single 32-bit store of 180 at `a1 + 0x1c`, no branches, no calls; `v0`
    // is set to 180 as the generated body leaves it. Pointer low word sweeps aligned offsets,
    // high word varies.

    pair_u64!(
        old_countdown_enter,
        new_countdown_enter,
        ssx3_ee::s00::f_00113d38__generated,
        a_race_state_countdown_enter
    );

    #[test]
    fn race_state_countdown_enter_boundary() {
        fakes::boundary_mapped(
            old_countdown_enter,
            new_countdown_enter,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3d38);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RaceStateCountdown_Exit (0x00113d80). ------------------------------------------------
    // Leaf: straight-line single 32-bit store of zero at `a1 + 0x1c`, no branches, no calls; `v0`
    // preserved. Pointer low word sweeps aligned offsets, high word varies.

    pair_u64!(
        old_countdown_exit,
        new_countdown_exit,
        ssx3_ee::s00::f_00113d80__generated,
        a_race_state_countdown_exit
    );

    #[test]
    fn race_state_countdown_exit_boundary() {
        fakes::boundary_mapped(
            old_countdown_exit,
            new_countdown_exit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0011_3d80);
                fill(c, &mut r, STATE, 0x40);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = state_ptr(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
