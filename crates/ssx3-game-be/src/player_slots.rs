//! Who rides in a race: each player's slot, and the rider record of that slot.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::{funcs::GuestFn, Cpu};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_7798, a_player_slot, "BENewPlayerInt_GetSlot"),
    (0x0014_a080, a_rider_character, "BE_GetRiderCharacter"),
    (0x0014_a0e0, a_rider_profile, "BE_GetRiderProfile"),
];

/// One slot index per player.
const PLAYER_SLOTS: u32 = 0x0053_05b0;
/// One rider record per slot.
const RIDER_RECORDS: u32 = 0x0053_5b20;
const RIDER_RECORD_SIZE: u32 = 0x1c;
const PROFILE_ID: u32 = 0xc;
const FLAGS: u32 = 0x10;
const CHARACTER: u32 = 0x11;

/// `PROFILE_ID` of a rider without a profile.
const NO_PROFILE: u32 = u32::MAX;
/// What [`rider_profile`] answers for such a rider.
const PROFILE_NONE: u32 = 2;

/// The race slot of `player`.
fn player_slot(c: &mut Cpu, player: u32) -> u32 {
    c.lw(PLAYER_SLOTS.wrapping_add(player << 2)) as u32
}

fn rider_record(c: &mut Cpu, player: u32) -> u32 {
    let slot = player_slot(c, player);
    RIDER_RECORDS.wrapping_add(slot.wrapping_mul(RIDER_RECORD_SIZE))
}

/// The character `player` rides as.
fn rider_character(c: &mut Cpu, player: u32) -> i8 {
    let record = rider_record(c, player);
    c.lb(record.wrapping_add(CHARACTER)) as i8
}

/// Which of the two profiles `player` uses, or [`PROFILE_NONE`].
fn rider_profile(c: &mut Cpu, player: u32) -> u32 {
    let record = rider_record(c, player);
    if c.lw(record.wrapping_add(PROFILE_ID)) as u32 == NO_PROFILE {
        return PROFILE_NONE;
    }
    c.lw(record.wrapping_add(FLAGS)) as u32 & 1
}

fn a_player_slot(c: &mut Cpu) {
    let slot = player_slot(c, arg(c, 0));
    set_ret(c, slot);
    ret(c);
}

fn a_rider_character(c: &mut Cpu) {
    let character = rider_character(c, arg(c, 0));
    set_ret(c, character as u32);
    ret(c);
}

fn a_rider_profile(c: &mut Cpu) {
    let profile = rider_profile(c, arg(c, 0));
    set_ret(c, profile);
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, require_paths, Rng, DATA, RA};
    use ssx3_ee_rt::cpu::reg::{A0, SP, V0};

    const RESULT: u32 = DATA + 0x30000;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    /// Compare both bodies over `seeds` fixtures. The old one must take every
    /// path in `paths`, named by its cycle cost.
    fn compare(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        paths: &[u64],
        fixture: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(old, typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(old, seeds, paths, &setup);
    }

    fn pick(seed: u32, of: &[u32]) -> u32 {
        of[seed as usize % of.len()]
    }

    /// Seat a player and return the address of their record. The fifteen
    /// combinations include a negative player and slot, and an index that
    /// wraps when scaled. The argument has noise above its low word.
    fn seat(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        fill(c, r, PLAYER_SLOTS - 0x10, 0x10);
        fill(c, r, RIDER_RECORDS - 0x20, 0x40);
        let player = pick(seed, &[0, 1, 5, u32::MAX, 0x4000_0003]);
        let slot = pick(seed, &[0, 5, u32::MAX]);
        c.g[A0][0] = (r.next_u32() as u64) << 32 | player as u64;
        c.bus
            .write32(PLAYER_SLOTS.wrapping_add(player.wrapping_mul(4)), slot);
        RIDER_RECORDS.wrapping_add(slot.wrapping_mul(0x1c))
    }

    #[test]
    fn player_slot_boundary() {
        compare(
            0x0014_7798,
            |c| {
                ssx3_ee::s01::f_00147798__generated(c);
                journal(c)
            },
            |c| {
                a_player_slot(c);
                journal(c)
            },
            15,
            &[6],
            &|c, r, seed| {
                seat(c, r, seed);
            },
        );
    }

    #[test]
    fn rider_character_boundary() {
        compare(
            0x0014_a080,
            |c| {
                ssx3_ee::s01::f_0014a080__generated(c);
                journal(c)
            },
            |c| {
                a_rider_character(c);
                journal(c)
            },
            60,
            &[12],
            &|c, r, seed| {
                let record = seat(c, r, seed);
                let character = pick(seed, &[0, 0x7f, 0x80, 0xff]);
                c.bus.write8(record + 0x11, character as u8);
            },
        );
    }

    #[test]
    fn rider_profile_boundary() {
        compare(
            0x0014_a0e0,
            |c| {
                ssx3_ee::s01::f_0014a0e0__generated(c);
                journal(c)
            },
            |c| {
                a_rider_profile(c);
                journal(c)
            },
            240,
            &[16, 17],
            &|c, r, seed| {
                let record = seat(c, r, seed);
                let profile = pick(seed, &[u32::MAX, u32::MAX - 1, 0, 0x7fff_ffff]);
                let flags = pick(seed / 4, &[0, 1, u32::MAX - 1, u32::MAX]);
                c.bus.write32(record + 0xc, profile);
                c.bus.write32(record + 0x10, flags);
            },
        );
    }
}
