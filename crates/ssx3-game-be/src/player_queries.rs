//! Lookups in the back end's player, track and rivalry tables.

use crate::abi::{arg64, ret};
use crate::guest_calls::{R, answer, call};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// BENewRaceInt_GetTrackPeak called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_track_peak(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(track_peak)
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
        c.g[V0][0] = be_new_race_int_get_track_peak(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetHumanRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_human_rider(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00146e98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(human_rider)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let second = ssx3_ee_rt::cpu::sx(x1);
        answer(c, |c| be_new_player_int_get_human_rider(c, second));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetPadIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pad_index(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(pad_index)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let player = ssx3_ee_rt::cpu::sx(x1);
        answer(c, |c| be_new_player_int_get_pad_index(c, player));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetCharacter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_character(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(character)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let player = ssx3_ee_rt::cpu::sx(x1);
        answer(c, |c| be_new_player_int_get_character(c, player));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEAggressionInt_GetRivalLevel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rival_level(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00155b50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rival_level)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (rider, other) = (ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        answer(c, |c| be_aggression_int_get_rival_level(c, rider, other));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_4c98, track_peak, "BENewRaceInt_GetTrackPeak"),
    (0x0014_6e98, human_rider, "BENewPlayerInt_GetHumanRider"),
    (0x0014_7290, pad_index, "BENewPlayerInt_GetPadIndex"),
    (0x0014_7398, character, "BENewPlayerInt_GetCharacter"),
    (0x0015_5b50, rival_level, "BEAggressionInt_GetRivalLevel"),
];

/// `BENewPlayerInt_GetSlot(player)`.
const GET_SLOT: u32 = 0x0014_7798;
/// `BE_GetRiderProfile(player)`.
const GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
/// `BE_GetRiderCharacter(player)`.
const GET_RIDER_CHARACTER: u32 = 0x0014_a080;
/// `BENewRaceInt_GetInstance()`.
const RACE_INSTANCE: u32 = 0x0014_48d8;
/// `BENewRaceInt_GetPeakRivalCharacter(race)`.
const PEAK_RIVAL_CHARACTER: u32 = 0x0014_5750;

const CURRENT_TRACK: u32 = 0x0053_5c08;
const TRACKS: u32 = 0x0043_d950;
const TRACK_SIZE: u32 = 100;
const TRACK_PEAK: u32 = 0x54;

/// One record per slot.
const PLAYERS: u32 = 0x0053_4fe0;
const PLAYER_SIZE: u32 = 0x1c;
/// The pad, or a negative word for a CPU rider.
const PLAYER_PAD: u32 = 0xc;
const PLAYER_CHARACTER: u32 = 0x11;
const RACE_PLAYERS: u64 = 6;

/// Signed levels: how a character feels about each character of a profile.
const RIVALRY: u32 = 0x004a_6ca8 + 0xbc2;
const RIVALRY_FROM: u32 = 3;
const RIVALRY_TOWARDS: u32 = 3976;
const RIVALRY_PROFILE: u32 = 39760;

fn be_new_race_int_get_track_peak(c: &mut Cpu) -> u64 {
    let track = c.lw(CURRENT_TRACK) as u32;
    let record = TRACKS.wrapping_add(track.wrapping_mul(TRACK_SIZE));
    c.lw(record.wrapping_add(TRACK_PEAK))
}

/// The address of `player`'s record.
fn player_record(c: &mut Cpu, player: u64) -> R<u32> {
    let slot = call(c, GET_SLOT, &[(A0, player)])? as u32;
    Ok(PLAYERS.wrapping_add(slot.wrapping_mul(PLAYER_SIZE)))
}

/// The first player with a pad, or the second one when `second` is not zero; -1 if there is none.
fn be_new_player_int_get_human_rider(c: &mut Cpu, second: u64) -> R<u64> {
    let mut skip_one = second != 0;
    // What a lookup without a result would leave as the slot: half of the table's address, then
    // the answer for no player.
    c.g[V0][0] = PLAYERS as u64 & 0xffff_0000;
    for player in 0..RACE_PLAYERS {
        let record = player_record(c, player)?;
        let pad = c.lw(record.wrapping_add(PLAYER_PAD));
        if pad as i64 >= 0 {
            if !skip_one {
                return Ok(player);
            }
            skip_one = false;
        }
        (c.g[V0][0], c.g[V1][0]) = (u64::MAX, pad);
    }
    Ok(u64::MAX)
}

fn be_new_player_int_get_pad_index(c: &mut Cpu, player: u64) -> R<u64> {
    let record = player_record(c, player)?;
    Ok(c.lw(record.wrapping_add(PLAYER_PAD)))
}

fn be_new_player_int_get_character(c: &mut Cpu, player: u64) -> R<u64> {
    let record = player_record(c, player)?;
    Ok(c.lb(record.wrapping_add(PLAYER_CHARACTER)))
}

/// How much `rider` dislikes `other`. A rider playing the current peak's rival character always
/// answers level 3.
fn be_aggression_int_get_rival_level(c: &mut Cpu, rider: u64, other: u64) -> R<u64> {
    const PEAK_RIVAL_LEVEL: u64 = 3;
    let profile = call(c, GET_RIDER_PROFILE, &[(A0, other)])?;
    let from = call(c, GET_RIDER_CHARACTER, &[(A0, rider)])?;
    let towards = call(c, GET_RIDER_CHARACTER, &[(A0, other)])?;
    let race = call(c, RACE_INSTANCE, &[])?;
    if call(c, PEAK_RIVAL_CHARACTER, &[(A0, race)])? == from {
        return Ok(PEAK_RIVAL_LEVEL);
    }
    let level = (from as u32)
        .wrapping_mul(RIVALRY_FROM)
        .wrapping_add((towards as u32).wrapping_mul(RIVALRY_TOWARDS))
        .wrapping_add((profile as u32).wrapping_mul(RIVALRY_PROFILE));
    Ok(c.lb(RIVALRY.wrapping_add(level)))
}

fn track_peak(c: &mut Cpu) {
    adapt(c, track_peak_entry)
}

fn track_peak_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(be_new_race_int_get_track_peak(c)))
}

fn human_rider(c: &mut Cpu) {
    let second = arg64(c, 1);
    answer(c, |c| be_new_player_int_get_human_rider(c, second));
}

fn pad_index(c: &mut Cpu) {
    let player = arg64(c, 1);
    answer(c, |c| be_new_player_int_get_pad_index(c, player));
}

fn character(c: &mut Cpu) {
    let player = arg64(c, 1);
    answer(c, |c| be_new_player_int_get_character(c, player));
}

fn rival_level(c: &mut Cpu) {
    let (rider, other) = (arg64(c, 1), arg64(c, 2));
    answer(c, |c| be_aggression_int_get_rival_level(c, rider, other));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, RA as CALLER};
    use crate::guest_calls::stack_token;

    /// The fakes run while this word holds `MAGIC`; the real bodies run otherwise.
    const GATE: u32 = DATA + 0x100;
    const MAGIC: u32 = 0x51e6_0146;
    const CALLS: u32 = DATA + 0x104;
    const EXPECTED: u32 = DATA + 0x108;
    /// The call that unwinds, or `NEVER`.
    const STOP_AT: u32 = DATA + 0x10c;
    const NEVER: u32 = u32::MAX;
    /// What each call answers, and the word it writes before it returns.
    const ANSWERS: u32 = DATA + 0x120;
    const WRITES: u32 = DATA + 0x160;
    /// One bit for each call that leaves `v0` alone.
    const QUIET: u32 = DATA + 0x1a0;
    const SEEN: u32 = DATA + 0x200;
    const RESULT: u32 = DATA + 0x400;
    const UNWOUND: u32 = 0xdead_0000;
    const NOISE: u64 = 0x5a5a_5a5a_0000_0000;

    /// Unaligned: the rivalry levels are single bytes.
    fn put_bytes(c: &mut Cpu, addr: u32, word: u32) {
        for (i, byte) in word.to_le_bytes().into_iter().enumerate() {
            c.bus.write8(addr + i as u32, byte);
        }
    }

    /// Call `k` answers `answer` and leaves `word` at `addr`, which holds its complement until then.
    fn script(c: &mut Cpu, k: u32, answer: u64, addr: u32, word: u32) {
        c.bus.write64(ANSWERS + 8 * k, answer);
        c.bus.write32(WRITES + 8 * k, addr);
        c.bus.write32(WRITES + 8 * k + 4, word);
        if addr != 0 {
            put_bytes(c, addr, !word);
        }
    }

    fn callee(c: &mut Cpu, target: u32) {
        let k = c.bus.read32(CALLS);
        c.bus.write32(CALLS, k + 1);
        let seen = [
            target as u64,
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            stack_token(c.g[SP][0]),
            c.g[V0][0],
            c.g[V1][0],
        ];
        for (i, v) in seen.into_iter().enumerate() {
            c.bus.write64(SEEN + 0x40 * k + 8 * i as u32, v);
        }
        let addr = c.bus.read32(WRITES + 8 * k);
        let word = c.bus.read32(WRITES + 8 * k + 4);
        if addr != 0 {
            put_bytes(c, addr, word);
        }
        if c.bus.read32(QUIET) >> k & 1 == 0 {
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

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $body:ident $address:literal;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                callee(c, $address)
            })*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s01::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_slot OVERRIDE_00147798 f_00147798__generated 0x0014_7798;
        fake_profile OVERRIDE_0014A0E0 f_0014a0e0__generated 0x0014_a0e0;
        fake_character OVERRIDE_0014A080 f_0014a080__generated 0x0014_a080;
        fake_race OVERRIDE_001448D8 f_001448d8__generated 0x0014_48d8;
        fake_peak_rival OVERRIDE_00145750 f_00145750__generated 0x0014_5750;
    }

    fn journal(c: &mut Cpu) {
        let (calls, stop) = (c.bus.read32(CALLS), c.bus.read32(STOP_AT));
        let expected = c.bus.read32(EXPECTED);
        if stop < expected {
            assert_eq!((c.pc, calls), (UNWOUND | stop, stop + 1));
        } else {
            assert_eq!((c.pc, calls), (CALLER, expected));
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, stack_token(c.g[SP][0]));
    }

    /// Compare over `seeds` fixtures, then with each of the `calls` of fixture 0 unwinding. The
    /// fixture answers how many calls it makes.
    fn check(
        typed: GuestFn,
        entry: u32,
        seeds: u32,
        calls: u32,
        fixture: &dyn Fn(&mut Cpu, u32) -> u32,
    ) {
        for stop in (0..calls).chain([NEVER]) {
            fakes::boundary_mapped(
                typed,
                if stop == NEVER { seeds } else { 1 },
                &|c, seed| {
                    fakes::machine(c, seed, 0x4e98, 0);
                    arm(c);
                    c.pc = entry;
                    c.bus.write32(STOP_AT, stop);
                    let expected = fixture(c, seed);
                    assert!(stop == NEVER || stop < expected);
                    c.bus.write32(EXPECTED, expected);
                },
                fakes::kernel_map,
                &[],
            );
        }
    }

    macro_rules! journaled {
        ($run:expr) => {
            |c: &mut Cpu| {
                $run(c);
                journal(c)
            }
        };
    }

    #[test]
    fn be_new_race_int_get_track_peak_boundary() {
        const CASES: [(u32, u32); 5] = [
            (0, 0),
            (1, 2),
            (7, u32::MAX),
            (39, 0x7fff_ffff),
            (u32::MAX, 0x8000_0000),
        ];
        check(journaled!(track_peak), 0x0014_4c98, 5, 0, &|c, seed| {
            let (track, peak) = CASES[seed as usize];
            c.bus.write32(0x0053_5c08, track);
            let record = 0x0043_d950u32.wrapping_add(track.wrapping_mul(100));
            c.bus.write32(record + 0x50, 0x1111);
            c.bus.write32(record + 0x54, peak);
            c.bus.write32(record + 0x58, 0x2222);
            0
        });
    }

    /// Every set of human players, asking for the first and the second. The slots are shuffled, and
    /// a pad is only right once its own slot has been asked for. The last seeds have one lookup
    /// after the first that answers nothing, which stands for the slot before the table.
    #[test]
    fn be_new_player_int_get_human_rider_boundary() {
        const SECOND: [u64; 4] = [0, 1, NOISE, u64::MAX];
        const HUMAN: [u32; 3] = [0, 1, 0x7fff_ffff];
        const CPU: [u32; 2] = [u32::MAX, 0x8000_0000];
        check(journaled!(human_rider), 0x0014_6e98, 320, 6, &|c, seed| {
            let (humans, second) = (seed % 64, SECOND[seed as usize / 64 % 4]);
            let quiet = (seed >= 256).then_some(1 + seed % 5);
            c.bus.write32(QUIET, quiet.map_or(0, |k| 1 << k));
            c.g[A1][0] = second;
            let mut wanted = if second == 0 { 1 } else { 2 };
            let mut calls = 0;
            for player in 0..6u32 {
                let slot = (player * 5 + seed) % 6;
                let human = humans >> player & 1 != 0;
                let pad = if human {
                    HUMAN[(seed + player) as usize % 3]
                } else {
                    CPU[(seed + player) as usize % 2]
                };
                let noise = if player % 2 == 0 { 0 } else { NOISE };
                let (answer, record) = if quiet == Some(player) {
                    (0, 0x0053_4fe0 - 28)
                } else {
                    (noise | slot as u64, 0x0053_4fe0 + 28 * slot)
                };
                script(c, player, answer, record + 0xc, pad);
                if wanted > 0 {
                    calls += 1;
                    wanted -= human as u32;
                }
            }
            calls
        });
    }

    const SLOTS: [u64; 5] = [0, 1, 5, u64::MAX, NOISE | 3];

    /// One call for the slot, which leaves `word` at `field` of its record.
    fn slot_fixture(c: &mut Cpu, seed: u32, field: u32, word: u32) -> u32 {
        c.g[A1][0] = [2, u64::MAX, NOISE, NOISE | 0x8000_0000][seed as usize % 4];
        let slot = SLOTS[seed as usize % 5];
        let record = 0x0053_4fe0u32.wrapping_add((slot as u32).wrapping_mul(28));
        script(c, 0, slot, record + field, word);
        1
    }

    #[test]
    fn be_new_player_int_get_pad_index_boundary() {
        const PADS: [u32; 4] = [0, 3, u32::MAX, 0x8000_0000];
        check(journaled!(pad_index), 0x0014_7290, 20, 1, &|c, seed| {
            slot_fixture(c, seed, 0xc, PADS[seed as usize / 5])
        });
    }

    #[test]
    fn be_new_player_int_get_character_boundary() {
        const CHARACTERS: [u32; 4] = [0, 0x7f, 0x80, 0xff];
        check(journaled!(character), 0x0014_7398, 20, 1, &|c, seed| {
            let word = 0x5522_0033 | CHARACTERS[seed as usize / 5] << 8;
            slot_fixture(c, seed, 0x10, word)
        });
    }

    /// The peak rival equal to the rider's character, equal in its low half only, and one either
    /// side of it; the level is written by the last call.
    #[test]
    fn be_aggression_int_get_rival_level_boundary() {
        const FROM: [u64; 4] = [0, 9, NOISE | 4, u64::MAX];
        const TOWARDS: [u64; 3] = [0, 7, NOISE | 9];
        const PROFILES: [u64; 3] = [0, 2, NOISE | 1];
        const LEVELS: [u32; 5] = [0, 1, 4, 0x80, 0xff];
        const RACE: u64 = NOISE | 0x1230;
        check(
            journaled!(rival_level),
            0x0015_5b50,
            4 * 4 * 3 * 3,
            5,
            &|c, seed| {
                let seed = seed as usize;
                let from = FROM[seed % 4];
                let peak = match seed / 4 % 4 {
                    0 => from,
                    1 => from ^ 1 << 40,
                    2 => from.wrapping_add(1),
                    _ => from.wrapping_sub(1),
                };
                let towards = TOWARDS[seed / 16 % 3];
                let profile = PROFILES[seed / 48 % 3];
                let level = LEVELS[seed % 5];
                c.g[A1][0] = if seed % 2 == 0 { 3 } else { NOISE | 3 };
                c.g[A2][0] = if seed % 3 == 0 { 5 } else { NOISE | 5 };
                for (k, answer) in [profile, from, towards, RACE].into_iter().enumerate() {
                    script(c, k as u32, answer, 0, 0);
                }
                let at = 0x004a_786au32
                    .wrapping_add((from as u32).wrapping_mul(3))
                    .wrapping_add((towards as u32).wrapping_mul(3976))
                    .wrapping_add((profile as u32).wrapping_mul(39760));
                script(c, 4, peak, at, 0x2233_4400 | level);
                5
            },
        );
    }
}
