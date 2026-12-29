//! Questions about the race as a whole: its clock, and whether every rider is loaded or finished.

use crate::abi::{arg, ret};
use crate::guest_calls::{R, answer, call};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::vbase::vbase;

/// AI_AllPlayersFinished called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_all_players_finished(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012a250;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(all_players_finished)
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
        c.g[V0][0] = ai_all_players_finished(c, x0) as u64;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_GetFrameCounter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_frame_counter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001298c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(frame_counter)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        c.g[V0][0] = ai_get_frame_counter(c, c.g[GP][0] as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AI_AreAllRidersLoaded called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_all_riders_loaded(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012a180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(all_riders_loaded)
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
        let ai = x0;
        answer(c, |c| Ok(ai_are_all_riders_loaded(c, ai)? as u64));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0012_98c8, frame_counter, "AI_GetFrameCounter"),
    (0x0012_a180, all_riders_loaded, "AI_AreAllRidersLoaded"),
    (0x0012_a250, all_players_finished, "AI_AllPlayersFinished"),
];

/// `Rider_IsLoaded(rider)`.
const RIDER_IS_LOADED: u32 = 0x0011_d640;

const APP_GP: u32 = 0x848;
const APP_GAME_MODULE: u32 = 0x84;

/// A player's rider handler `_vb$6cRider` word (the ground motion's, `OBJ_VBASE`): `vbase`.
const PLAYER_RIDER: u32 = 0x18;

fn ai_get_frame_counter(c: &mut Cpu, gp: u32) -> u64 {
    let app = c.lw(gp.wrapping_sub(APP_GP)) as u32;
    let module = c.lw(app.wrapping_add(APP_GAME_MODULE)) as u32;
    let ai = c.read_object::<GameModule, _>(module, |g| g.ai);
    sx(c.read_object::<Ai, _>(ai, |a| a.tick) as u32)
}

/// A rider or player slot past its table is a state the game never reaches.
fn halt_slot(c: &mut Cpu, pc: u32, what: &str) {
    (c.hooks.fatal)(c, pc, what);
}

/// Every rider is asked, even after one that is not loaded. The count is read again each time: a
/// call can change it.
fn ai_are_all_riders_loaded(c: &mut Cpu, ai: u32) -> R<bool> {
    let mut all = true;
    let mut asked = 0usize;
    let mut more = c.read_object::<Ai, _>(ai, |a| a.riders_allocated) > 0;
    while more {
        let Some(rider) = c.read_object::<Ai, _>(ai, |a| a.riders.get(asked).copied()) else {
            halt_slot(
                c,
                0x0012_a180,
                "AI_AreAllRidersLoaded: rider slot past the table",
            );
            return Ok(all);
        };
        all &= call(c, RIDER_IS_LOADED, &[(A0, sx(rider))])? != 0;
        asked += 1;
        more = (asked as i64) < c.read_object::<Ai, _>(ai, |a| a.riders_allocated) as i64;
    }
    Ok(all)
}

fn ai_all_players_finished(c: &mut Cpu, ai: u32) -> bool {
    let count = c.read_object::<Ai, _>(ai, |a| a.players_allocated);
    for i in 0..count.max(0) as usize {
        let Some(player) = c.read_object::<Ai, _>(ai, |a| a.players.get(i).copied()) else {
            halt_slot(
                c,
                0x0012_a250,
                "AI_AllPlayersFinished: player slot past the table",
            );
            return false;
        };
        let rider = vbase(c, player.wrapping_add(PLAYER_RIDER));
        // Negative until the rider crosses the line.
        let time = FpuF32::from_f32(read_rider(c, rider, |r| r.finish_time));
        if !FpuF32::ZERO.le(time) {
            return false;
        }
    }
    true
}

fn frame_counter(c: &mut Cpu) {
    c.g[V0][0] = ai_get_frame_counter(c, c.g[GP][0] as u32);
    ret(c);
}

fn all_riders_loaded(c: &mut Cpu) {
    let ai = arg(c, 0);
    answer(c, |c| Ok(ai_are_all_riders_loaded(c, ai)? as u64));
}

fn all_players_finished(c: &mut Cpu) {
    c.g[V0][0] = ai_all_players_finished(c, arg(c, 0)) as u64;
    ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, RA as CALLER, adopt_stale};
    use ssx3_game_base::vbase::VbPtr;

    /// The fake runs while this word holds `MAGIC`; the real body runs otherwise.
    const GATE: u32 = DATA + 0x100;
    const MAGIC: u32 = 0x51e6_0129;
    const CALLS: u32 = DATA + 0x104;
    const EXPECTED: u32 = DATA + 0x108;
    /// The call that unwinds, or `NEVER`.
    const STOP_AT: u32 = DATA + 0x10c;
    const NEVER: u32 = u32::MAX;
    /// Set when the calls leave `v0` alone.
    const QUIET: u32 = DATA + 0x110;
    /// What each call answers, and the rider count it leaves.
    const ANSWERS: u32 = DATA + 0x120;
    const COUNTS: u32 = DATA + 0x160;
    const SEEN: u32 = DATA + 0x200;
    const RESULT: u32 = DATA + 0x400;
    const AI: u32 = DATA + 0x1000;
    const PLAYER: u32 = DATA + 0x2000;
    const RIDER: u32 = DATA + 0x4000;
    const UNWOUND: u32 = 0xdead_0000;

    /// `sp` (or a pointer into the stack) as one token: the old body lowers `sp` for its frame,
    /// the typed one keeps no frame.
    fn stack_token(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        let on_stack = v == v as u32 as i32 as u64 && (sp - 0x4000..=sp).contains(&(v as u32));
        if on_stack { 0x5ac } else { v }
    }

    fn fake_is_loaded(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_is_loaded));
        }
        let k = c.bus.read32(CALLS);
        c.bus.write32(CALLS, k + 1);
        // v0/v1 are leftover register garbage the typed body does not reproduce on purpose.
        for (i, r) in [A0, A1, A2, A3, SP].into_iter().enumerate() {
            c.bus
                .write64(SEEN + 0x40 * k + 8 * i as u32, stack_token(c.g[r][0]));
        }
        let count = c.bus.read32(COUNTS + 4 * k);
        c.bus.write32(AI + 0x78, count);
        // The next rider is only right from now on.
        c.bus.write32(AI + 0x28 + 4 * (k + 1), 0x9000_0000 + k);
        if c.bus.read32(QUIET) == 0 {
            c.g[V0][0] = c.bus.read64(ANSWERS + 8 * k);
        }
        // No caller may count on an argument register after a call.
        c.g[A0][0] = 0x5a5a_5a5a_0bad_0000 | k as u64;
        c.pc = if k == c.bus.read32(STOP_AT) {
            UNWOUND | k
        } else {
            c.g[RA][0] as u32
        };
    }

    fn journal(c: &mut Cpu) {
        let (calls, stop) = (c.bus.read32(CALLS), c.bus.read32(STOP_AT));
        let expected = c.bus.read32(EXPECTED);
        if stop < expected {
            assert_eq!((c.pc, calls), (UNWOUND | stop, stop + 1));
            // An unwound call leaves `v0` as register garbage (the old body's loaded count, the
            // typed body's nothing): not reproduced on purpose, so it is not compared.
            c.bus.write64(RESULT + 8, stack_token(c.g[SP][0]));
            return;
        } else {
            assert_eq!((c.pc, calls), (CALLER, expected));
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, stack_token(c.g[SP][0]));
    }

    fn check(typed: GuestFn, entry: u32, seeds: u32, fixture: &dyn Fn(&mut Cpu, u32)) {
        let setup = |c: &mut Cpu, seed: u32| {
            fakes::machine(c, seed, 0x4129, 0);
            c.pc = entry;
            c.bus.write32(STOP_AT, NEVER);
            c.g[A0][0] = AI as u64;
            fixture(c, seed);
        };
        fakes::boundary_mapped(typed, seeds, &setup, fakes::kernel_map, &[]);
    }

    #[test]
    fn ai_get_frame_counter_boundary() {
        const FRAMES: [u32; 4] = [0, 1, 0x7fff_ffff, 0x8000_0000];
        check(
            |c| {
                frame_counter(c);
                journal(c)
            },
            0x0012_98c8,
            4,
            &|c, seed| {
                // Another manager in a0, which the function does not take.
                c.g[A0][0] = PLAYER as u64 + 0x100;
                c.bus.write32(PLAYER + 0x108, !FRAMES[seed as usize]);
                c.bus.write32(GAME_GP - 0x848, PLAYER);
                c.bus.write32(PLAYER + 0x84, RIDER);
                c.bus.write32(RIDER + 0xc, AI);
                c.bus.write32(AI + 8, FRAMES[seed as usize]);
            },
        );
    }

    /// Steady, growing, shrinking and emptied counts, each with every rider loaded and with each
    /// one missing, then with calls that have no result; then every call of the longest one
    /// unwinding, with and without a result.
    #[test]
    fn ai_are_all_riders_loaded_boundary() {
        /// The count at the start, the counts the calls leave, and how many calls that makes.
        const COUNTS_LEFT: [(u32, [u32; 6], u32); 8] = [
            (0, [9; 6], 0),
            (u32::MAX, [9; 6], 0),
            (1, [1; 6], 1),
            (6, [6; 6], 6),
            (1, [2, 3, 3, 3, 3, 3], 3),
            (6, [6, 3, 3, 3, 3, 3], 3),
            (4, [0; 6], 1),
            (4, [4, 0x8000_0000, 4, 4, 4, 4], 2),
        ];
        const LOADED: [u64; 4] = [1, 0x5a5a_0000_0000_0000, u64::MAX, 0x8000_0000];
        let run = |seeds, stop| {
            check(
                |c| {
                    all_riders_loaded(c);
                    journal(c)
                },
                0x0012_a180,
                seeds,
                &|c, seed| {
                    hook(0x0011_d640, fake_is_loaded, prev_cell(fake_is_loaded));
                    c.bus.write32(GATE, MAGIC);
                    c.bus.write32(STOP_AT, stop);
                    // The longest one first, for the unwinds.
                    let (count, left, calls) = COUNTS_LEFT[(seed as usize + 3) % 8];
                    c.bus.write32(EXPECTED, calls);
                    c.bus.write32(AI + 0x78, count);
                    let missing = seed / 8;
                    c.bus.write32(QUIET, (missing == 7) as u32);
                    for k in 0..6 {
                        let answer = LOADED[(seed + k) as usize % 4];
                        let answer = if k == missing { 0 } else { answer };
                        c.bus.write64(ANSWERS + 8 * k, answer);
                        c.bus.write32(COUNTS + 4 * k, left[k as usize]);
                        c.bus.write32(AI + 0x28 + 4 * k, 0x0bad_0000 + k);
                    }
                },
            );
        };
        run(64, NEVER);
        for stop in 0..6 {
            run(57, stop);
        }
    }

    /// Every finish time for each player, the others having finished at zero.
    #[test]
    fn ai_all_players_finished_boundary() {
        /// Zeros, denormals (zero on the PS2), one step either side of them, one, infinities and
        /// NaN patterns (ordinary numbers on the PS2).
        const TIMES: [u32; 14] = [
            0,
            0x8000_0000,
            0x0000_0001,
            0x807f_ffff,
            0x0080_0000,
            0x8080_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x7f80_0000,
            0xff80_0000,
            0x7fc0_0000,
            0xffc0_0000,
            0x7fff_ffff,
            0xffff_ffff,
        ];
        // `players` is a 2-word table (computers follow at +0x48): the game never has a larger count.
        const COUNTS: [u32; 5] = [2, 2, 1, 0, u32::MAX];
        check(
            |c| {
                all_players_finished(c);
                journal(c)
            },
            0x0012_a250,
            14 * 2 * 5,
            &|c, seed| {
                let (time, player) = (TIMES[seed as usize % 14], seed / 14 % 2);
                c.bus.write32(AI + 0x7c, COUNTS[seed as usize / 28]);
                for i in 0..2 {
                    c.bus.write32(AI + 0x40 + 4 * i, PLAYER + 0x100 * i);
                    c.bus.write32(PLAYER + 0x100 * i + 0x18, RIDER + 0x1000 * i);
                    let time = if i == player { time } else { 0 };
                    c.bus.write32(RIDER + 0x1000 * i + 0x470, time);
                }
                // About half the seeds: the players' `_vb$6cRider` words are live typed words with
                // wrong bytes behind them (after every raw write).
                for i in 0..2 {
                    if (seed ^ (seed >> 3) ^ i) & 1 == 1 {
                        adopt_stale::<VbPtr>(c, PLAYER + 0x100 * i + 0x18);
                    }
                }
            },
        );
    }
}
