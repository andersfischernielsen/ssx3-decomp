//! `bedbprofile` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-bedbprofile-1`): the character-profile score/flag/record/place helpers.
//!
//! The character profile stays in guest RAM at its real layout: the flag word at `+0xacc`,
//! the `0x1a` eight-byte stat records from `+0xad0` (`done`, `best`, `count`, `value`), the
//! medal counters from `+0xba0` (category stride 8, race mode `a` at `+0`, other modes `b` at
//! `+4`), the mask table `D_0045A7C0`, and the 100-byte event records `D_0043D950` (category
//! at `+0x54`). All fields are reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address
//! (`BE_GetEventRecordIndex` at 0x0014ab68) with whole 64-bit argument lanes, so the call logs
//! match the generated bodies'. Not reproduced on purpose: cycle charges, guest stack frames
//! and saved registers, and the private stack copy of the three masks in
//! `BE_TestCharProfileFlag` (folded into a direct read of the mask table; kinds 0..2 are the
//! table's extent). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_EVENT_RECORD_INDEX: u32 = 0x0014_ab68;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `sProfileChar` fields.
const PROFILE_FLAGS: u32 = 0xacc;
const PROFILE_STATS: u32 = 0xad0;
const PROFILE_MEDALS: u32 = 0xba0;
const MEDALS_B: u32 = PROFILE_MEDALS + 4;
const STAT_BEST: u32 = 1;
const STAT_COUNT: u32 = 2;
const STAT_VALUE: u32 = 4;
const MEDAL_STRIDE: u32 = 8;

/// `D_0045A7C0`: the three profile flag masks, indexed by kind.
pub(crate) const CHAR_PROFILE_MASKS_207: u32 = 0x0045_a7c0;

/// `D_0043D950`: 100-byte event records, the medal category at `+0x54`.
const OC631_LOCATION_DB: u32 = 0x0043_d950;
const LOCATION_CATEGORY: u32 = 0x54;
const LOCATION_STRIDE: u32 = 100;

/// `BE_GetEventRecordIndex`'s answer for an event type it does not know.
const EVENT_UNKNOWN: u64 = 0x1a;

/// The whole 64-bit `place` word that records nothing.
const PLACE_NONE: u64 = u64::MAX;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The stat record of score type `type_full` in `profile`.
#[inline]
fn stat_record(profile: u32, type_full: u64) -> u32 {
    profile
        .wrapping_add(PROFILE_STATS)
        .wrapping_add((type_full as u32) << 3)
}

/// Increment the 32-bit medal counter at `at`.
#[inline]
fn increment_medal(c: &mut Cpu, at: u32) {
    let next = (c.lw(at) as u32).wrapping_add(1);
    c.sw(at, next as u64);
}

// --- BE_RecordCharProfileEventScore (0x152460). -----------------------------------------------

/// `int BE_RecordCharProfileEventScore(profile, a, stat, value)` (0x152460): look up the score
/// type with `BE_GetEventRecordIndex(a, stat)`; an unknown type (whole 64-bit `0x1a`) or a zero
/// whole 64-bit `value` records nothing. Otherwise the type's stat record takes the low word
/// of `value` when its stored score is zero, or when `value` beats it: for stat kinds
/// `0/4/6/7/8` a smaller unsigned 64-bit value wins, otherwise a larger one. Returns 1 when the
/// score was written, else 0.
pub fn be_record_char_profile_event_score(
    c: &mut Cpu,
    profile: u32,
    a_full: u64,
    stat_full: u64,
    value_full: u64,
) -> R<u32> {
    let type_full = call_full(
        c,
        BE_GET_EVENT_RECORD_INDEX,
        [a_full, stat_full, 0, 0, 0, 0, 0, 0],
    )?;
    if type_full == EVENT_UNKNOWN || value_full == 0 {
        return Ok(0);
    }
    let record = stat_record(profile, type_full);
    let stored = c.lw(record.wrapping_add(STAT_VALUE));
    let better = match stat_full {
        0 | 4 | 6 | 7 | 8 => value_full < stored,
        _ => stored < value_full,
    };
    if stored == 0 || better {
        c.sw(record.wrapping_add(STAT_VALUE), value_full);
        return Ok(1);
    }
    Ok(0)
}

// --- BE_TestCharProfileFlag (0x1523e8). -------------------------------------------------------

/// `int BE_TestCharProfileFlag(profile, kind)` (0x1523e8): whether any bit of mask `kind`
/// from the mask table `D_0045A7C0` is set in the profile's flag word (`+0xacc`). The old body
/// copied the three masks to a private stack slot and indexed it with `kind << 2`; the table
/// read is folded into a direct read, exact for the table's kinds 0..2.
pub fn be_test_char_profile_flag(c: &mut Cpu, profile: u32, kind: u32) -> u32 {
    let flags = c.lw(profile.wrapping_add(PROFILE_FLAGS));
    let mask = c.lw(CHAR_PROFILE_MASKS_207.wrapping_add(kind.wrapping_mul(4)));
    ((flags & mask) != 0) as u32
}

// --- BE_GetCharProfileEventRecord (0x152398). -------------------------------------------------

/// `EventRecord* BE_GetCharProfileEventRecord(profile, a, b)` (0x152398): the record
/// `profile + 0xad0 + type * 8` for the type `BE_GetEventRecordIndex(a, b)` returns, or null
/// when the whole 64-bit answer is `0x1a` (not found). The returned 32-bit address is
/// sign-extended, as the old body leaves it.
pub fn be_get_char_profile_event_record(
    c: &mut Cpu,
    profile: u32,
    a_full: u64,
    b_full: u64,
) -> R<u32> {
    let type_full = call_full(
        c,
        BE_GET_EVENT_RECORD_INDEX,
        [a_full, b_full, 0, 0, 0, 0, 0, 0],
    )?;
    if type_full == EVENT_UNKNOWN {
        return Ok(0);
    }
    let offset = ((type_full as u32) << 3).wrapping_add(PROFILE_STATS);
    Ok(profile.wrapping_add(offset))
}

// --- BE_SetCharProfileFlag (0x152430). -------------------------------------------------------

/// `void BE_SetCharProfileFlag(profile, bit, on)` (0x152430): sets (whole 64-bit `on != 0`)
/// or clears bit `bit & 31` of the profile's flag word (`+0xacc`). Returns the sign-extended
/// 32-bit word written (the old body leaves it in `v0`).
pub fn be_set_char_profile_flag(c: &mut Cpu, profile: u32, bit: u32, on_full: u64) -> u32 {
    let mask = 1u32 << (bit & 31);
    let at = profile.wrapping_add(PROFILE_FLAGS);
    let word = c.lw(at) as u32;
    let next = if on_full == 0 {
        word & !mask
    } else {
        word | mask
    };
    c.sw(at, next as u64);
    next
}

// --- BE_RecordCharProfileEventPlace (0x152528). ----------------------------------------------

/// `int BE_RecordCharProfileEventPlace(profile, event, mode, place)` (0x152528): record a
/// finishing place (whole 64-bit `-1` records nothing). Looks up the event's type with
/// `BE_GetEventRecordIndex(event, mode)`; an unknown type (whole 64-bit `0x1a`) records nothing.
/// Writes `done = 1` and increments the gold/platinum count when unsigned 64-bit `place < 2`.
/// If the stat already has a best place (`best != -1`), a signed 64-bit `place < best` replaces
/// it and returns 1, otherwise returns 0. The first place (`best == -1`) counts the event's
/// category `D_0043D950[event].category`: race mode 0 counts `medals[cat].a`, modes whose
/// sign-extended low word minus one is below 3 count `medals[cat].b`; then `best` is replaced
/// (low byte of `place`) and 1 returned.
pub fn be_record_char_profile_event_place_medals(
    c: &mut Cpu,
    profile: u32,
    event_full: u64,
    mode_full: u64,
    place_full: u64,
) -> R<u32> {
    if place_full == PLACE_NONE {
        return Ok(0);
    }
    let type_full = call_full(
        c,
        BE_GET_EVENT_RECORD_INDEX,
        [event_full, mode_full, 0, 0, 0, 0, 0, 0],
    )?;
    if type_full == EVENT_UNKNOWN {
        return Ok(0);
    }

    let record = stat_record(profile, type_full);
    c.sb(record, 1);
    if place_full < 2 {
        let count = (c.lhu(record.wrapping_add(STAT_COUNT)) as u32).wrapping_add(1);
        c.sh(record.wrapping_add(STAT_COUNT), count as u64);
    }

    let best = c.lb(record.wrapping_add(STAT_BEST)) as i64;
    if best != -1 {
        if (place_full as i64) < best {
            c.sb(record.wrapping_add(STAT_BEST), place_full);
            return Ok(1);
        }
        return Ok(0);
    }

    let category_at = OC631_LOCATION_DB
        .wrapping_add(LOCATION_CATEGORY)
        .wrapping_add((event_full as u32).wrapping_mul(LOCATION_STRIDE));
    let category = c.lw(category_at) as u32;
    let medal_offset = category.wrapping_mul(MEDAL_STRIDE);
    if mode_full == 0 {
        increment_medal(
            c,
            profile
                .wrapping_add(PROFILE_MEDALS)
                .wrapping_add(medal_offset),
        );
    } else if sx((mode_full as u32).wrapping_sub(1)) < 3 {
        increment_medal(c, profile.wrapping_add(MEDALS_B).wrapping_add(medal_offset));
    }
    c.sb(record.wrapping_add(STAT_BEST), place_full);
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_value(c: &mut Cpu, ra: u64, value: u32) {
    set_ret(c, value);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        done_value(c, ra, v);
    }
}

fn a_be_record_char_profile_event_score(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_record_char_profile_event_score(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_be_test_char_profile_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_test_char_profile_flag(c, arg(c, 0), arg(c, 1));
    done_value(c, ra, r);
}

fn a_be_get_char_profile_event_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_get_char_profile_event_record(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_be_set_char_profile_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_set_char_profile_flag(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_value(c, ra, r);
}

fn a_be_record_char_profile_event_place_medals(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_record_char_profile_event_place_medals(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_2460,
        a_be_record_char_profile_event_score,
        "BE_RecordCharProfileEventScore",
    ),
    (
        0x0015_23e8,
        a_be_test_char_profile_flag,
        "BE_TestCharProfileFlag",
    ),
    (
        0x0015_2398,
        a_be_get_char_profile_event_record,
        "BE_GetCharProfileEventRecord",
    ),
    (
        0x0015_2430,
        a_be_set_char_profile_flag,
        "BE_SetCharProfileFlag",
    ),
    (
        0x0015_2528,
        a_be_record_char_profile_event_place_medals,
        "BE_RecordCharProfileEventPlace",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x3010;
    const MAGIC: u32 = 0x5e23_0002;

    /// Private fixture range: DATA + 0x740000 .. DATA + 0x780000.
    const RESULT: u32 = DATA + 0x740000;
    const CFG: u32 = DATA + 0x740100;
    const CFG_TYPE: u32 = CFG;
    const PROFILE: u32 = DATA + 0x741000;
    const PROFILE_LEN: u32 = 0x1000;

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

    fn fake_be_get_event_record_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_be_get_event_record_index),
                ssx3_ee::s01::f_0014ab68__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_TYPE);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AB68),
            fake_be_get_event_record_index,
            prev_cell(fake_be_get_event_record_index),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put64(c, CFG_TYPE, 0);
        r
    }

    macro_rules! pair_u32 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- BE_RecordCharProfileEventScore. ------------------------------------------------------
    // Branches: unknown type exact 0x1a; noncanonical type (high word set, low 0x1a) treated as
    // found; zero whole-64 value; stored zero; IsBetter for stat kinds 0/4/6/7/8 with value
    // smaller vs not smaller, and default kinds 1/3/5/9 with stored smaller vs equal vs not;
    // full-64 stat values (high word only, -1, 6 with high bits); full-64 value with high bits
    // only and negative stored word; both score write (return 1) and no write (return 0).

    pair_u32!(
        old_score,
        new_score,
        ssx3_ee::s01::f_00152460__generated,
        a_be_record_char_profile_event_score
    );

    #[test]
    fn be_record_char_profile_event_score_boundary() {
        fakes::boundary(old_score, new_score, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2460);
            arm(c);
            let g = seed / 8; // 0..19
            let type_full: u64 = match g {
                0 => 0x1a,
                1 => 0x1_0000_001a,
                _ => {
                    let low = ((g * 3 + 1) % 26) as u64;
                    let hi = if g % 3 == 0 { 1u64 << 32 } else { 0 };
                    hi | low
                }
            };
            put64(c, CFG_TYPE, type_full);
            let (stat_full, stored, value_full): (u64, u32, u64) = match g {
                0 | 1 => (0, 0, 3),
                2 => (0, 5, 3),
                3 => (0, 2, 3),
                4 => (4, 5, 3),
                5 => (4, 2, 5),
                6 => (6, 7, 5),
                7 => (7, 4, 5),
                8 => (8, 9, 8),
                9 => (1, 5, 7),
                10 => (5, 5, 7),
                11 => (9, 5, 5),
                12 => (0x1_0000_0000, 5, 7),
                13 => (u64::MAX, 5, 3),
                14 => (0x1_0000_0006, 5, 7),
                15 => (3, 0, 3),
                16 => (3, 5, 0),
                17 => (0, 5, 0x1_0000_0003),
                18 => (1, 5, 0x1_0000_0003),
                19 => (0, 0x8000_0000, 3),
                _ => (0, 0, 0),
            };
            fill(c, &mut r, PROFILE, PROFILE_LEN / 4);
            let idx = type_full as u32;
            if idx <= 0x1a {
                let rec = stat_record(PROFILE, type_full);
                put32(c, rec.wrapping_add(STAT_VALUE), stored);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | PROFILE as u64;
            c.g[A1][0] = if g % 5 == 4 {
                full64(&mut r)
            } else {
                ((seed + 3) as u64) | (1u64 << 32)
            };
            c.g[A2][0] = stat_full;
            c.g[A3][0] = value_full;
        });
    }

    // --- BE_TestCharProfileFlag. --------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // kinds 0..2 selecting each table word; flags zero, exactly the mask, the complement of
    // the mask, and random (both true and false results); high bits in `self` and `kind`
    // ignored by the 32-bit address/shift. The old stack copy is not compared (stack window).

    pair_u32!(
        old_flag,
        new_flag,
        ssx3_ee::s01::f_001523e8__generated,
        a_be_test_char_profile_flag
    );

    #[test]
    fn be_test_char_profile_flag_boundary() {
        fakes::boundary_mapped(
            old_flag,
            new_flag,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_23e8);
                let kind = (seed % 3) as u32;
                let masks = [
                    if seed % 4 == 0 { 0 } else { r.next_u32() },
                    r.next_u32() | 1,
                    r.next_u32() & 0x00ff_ffff,
                ];
                for (i, m) in masks.iter().enumerate() {
                    put32(c, CHAR_PROFILE_MASKS_207.wrapping_add(4 * i as u32), *m);
                }
                let flags = match (seed / 3) % 4 {
                    0 => 0,
                    1 => masks[kind as usize],
                    2 => !masks[kind as usize],
                    _ => r.next_u32(),
                };
                put32(c, PROFILE.wrapping_add(PROFILE_FLAGS), flags);
                c.g[A0][0] = high_bits(&mut r, seed) | PROFILE as u64;
                c.g[A1][0] = if seed % 7 == 0 {
                    (1u64 << 32) | kind as u64
                } else {
                    kind as u64
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_GetCharProfileEventRecord. --------------------------------------------------------
    // Branches: exact unknown 0x1a (returns null); noncanonical 0x1a with high word set treated
    // as found; record slots 0..25 including high-word type variants; 0xffff_ffff low word;
    // whole 64-bit a/b forwarded to the callee.

    pair_u32!(
        old_record,
        new_record,
        ssx3_ee::s01::f_00152398__generated,
        a_be_get_char_profile_event_record
    );

    #[test]
    fn be_get_char_profile_event_record_boundary() {
        fakes::boundary(old_record, new_record, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2398);
            arm(c);
            let type_full = match seed % 8 {
                0 => 0x1a,
                1 => 0x1_0000_001a,
                2 => (1u64 << 32) | 5,
                3 => 0xffff_ffff_ffff_ffff,
                4 => (seed % 26) as u64,
                5 => 0x7fff_ffff_0000_0000 | (seed % 26) as u64,
                6 => 0x1_0000_0000,
                _ => (seed % 27) as u64,
            };
            put64(c, CFG_TYPE, type_full);
            c.g[A0][0] = high_bits(&mut r, seed) | PROFILE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_SetCharProfileFlag. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // clear (`on` whole-64 zero) vs set (on nonzero including high-word-only and u64::MAX);
    // bits 0, 1, 30, 31, 32 and 0xffffffc0 (masked & 31); random flag words; sign-extended
    // written word return; high bits in `self` and `bit` ignored.

    pair_u32!(
        old_set,
        new_set,
        ssx3_ee::s01::f_00152430__generated,
        a_be_set_char_profile_flag
    );

    #[test]
    fn be_set_char_profile_flag_boundary() {
        fakes::boundary_mapped(
            old_set,
            new_set,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_2430);
                let bit = match seed % 8 {
                    0 => 0,
                    1 => 31,
                    2 => 1,
                    3 => 30,
                    4 => 32,
                    5 => 0xffff_ffc0,
                    _ => r.next_u32(),
                };
                let on = match (seed / 8) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => u64::MAX,
                    _ => full64(&mut r),
                };
                put32(c, PROFILE.wrapping_add(PROFILE_FLAGS), r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | PROFILE as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | bit as u64;
                c.g[A2][0] = on;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_RecordCharProfileEventPlace. ------------------------------------------------------
    // Branches: place whole-64 -1 (no call); place 0x00000000ffffffff (not -1), negative huge,
    // high-word-only, -2 and 0/1/2/3/5; unknown type exact 0x1a (call then return 0) and
    // noncanonical type with low 0x1a (stat overlaps medal[0]); done written always; count
    // increment/wrap for unsigned place < 2; existing best (0, 5, 0x80) with signed place
    // smaller (store, return 1) vs not smaller/equal (return 0); unset best (-1) with mode 0
    // (medal a), modes 1/2/3 (medal b), mode 4 and high-word-only/0xffffffff modes (no medal);
    // event high-word variants still indexing by the low word; category 0 overlap ordering;
    // random event/category/profile high bits.

    pair_u32!(
        old_place,
        new_place,
        ssx3_ee::s01::f_00152528__generated,
        a_be_record_char_profile_event_place_medals
    );

    #[test]
    fn be_record_char_profile_event_place_medals_boundary() {
        fakes::boundary(old_place, new_place, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_2528);
            arm(c);
            let scenario = seed % 24;
            let round = seed / 24;
            let event_low = (seed % 8) as u32;
            let event_high = match round % 3 {
                0 => 1u64 << 32,
                1 => 0xdead_beef_0000_0000,
                _ => 0,
            };
            let event_full = event_high | event_low as u64;
            let type_full: u64 = match scenario {
                2 => 0x1a,
                3 => 0x1_0000_001a,
                22 => 0x1_0000_0005,
                23 => ((round as u64 % 2) << 32) | 7,
                _ => {
                    let low = ((scenario * 7 + round) % 26) as u64;
                    if round % 4 == 1 {
                        (1u64 << 32) | low
                    } else {
                        low
                    }
                }
            };
            let place_full: u64 = match scenario {
                0 => u64::MAX,
                1 | 17 => 0x0000_0000_ffff_ffff,
                2 | 5 | 6 | 14 | 18 => 1,
                3 | 4 | 13 | 21 => 0,
                7 | 10 | 22 => 2,
                8 | 9 | 20 => 3,
                11 | 12 => 5,
                15 | 19 => 0xffff_ffff_8000_0000,
                16 => 0x1_0000_0000,
                23 => 0xffff_ffff_ffff_fffe,
                _ => 0,
            };
            let mode_full: u64 = match scenario {
                5 => 1,
                10 | 20 => 2,
                6 | 23 => 3,
                7 => 4,
                8 => 0x1_0000_0000,
                9 => 0xffff_ffff,
                _ => 0,
            };
            let best: u8 = match scenario {
                10 | 11 | 14 | 15 | 17 => 5,
                12 | 13 => 0,
                18 | 19 => 0x80,
                _ => 0xff,
            };
            let count: u16 = match scenario {
                14 => 7,
                21 => 0xffff,
                _ => 0,
            };
            put64(c, CFG_TYPE, type_full);
            fill(c, &mut r, PROFILE, PROFILE_LEN / 4);
            let category = if scenario == 3 {
                0
            } else {
                (seed / 7) as u32 % 8
            };
            put32(
                c,
                OC631_LOCATION_DB
                    .wrapping_add(LOCATION_CATEGORY)
                    .wrapping_add(event_low.wrapping_mul(LOCATION_STRIDE)),
                category,
            );
            let rec = stat_record(PROFILE, type_full);
            put32(c, rec, (best as u32) << 8 | (count as u32) << 16);
            c.g[A0][0] = high_bits(&mut r, seed) | PROFILE as u64;
            c.g[A1][0] = event_full;
            c.g[A2][0] = mode_full;
            c.g[A3][0] = place_full;
        });
    }
}
