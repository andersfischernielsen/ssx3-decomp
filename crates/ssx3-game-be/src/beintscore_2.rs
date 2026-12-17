//! `beintscore_2` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintscore-2`): the event podium/placement helpers, the rider-best record update,
//! and the commit/save-state/load-state leaves.
//!
//! The race settings at `0x0053_05b0` (`event` index at `+0x40`, kind at `+0x48`, flag at `+0x49`,
//! mode at `+0x4a`), the event table at `0x0043_d950` (stride `0x64`), the profile/character
//! records at `0x004a_6ca8` (profile stride `0x9b50`, character stride `0xf88`, best records at
//! `+0xde4` with eight-byte score/event pairs and the longest-combo score at `+0x50`) and the
//! rider-stats fields stay in guest RAM at their real addresses and layouts, reached through the
//! named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`, same-unit calls included, so the call logs match
//! the generated bodies'). Whole-register semantics preserved: the profile range test is an
//! unsigned 64-bit compare, character/profile low-word products are 32-bit wrapping, event
//! indices and event times/points are compared as signed 64-bit registers, and the callee's whole
//! `v0` is forwarded where the old body leaves it live. Floats in `BEScoreInt_UpdateRecords` run
//! on [`FpuF32`] in the old FPU operation order (`lwc1`, `add.s` by `0.5f`, `cvt.w.s`, `mfc1`).
//! The event-table jump table `0x0045_a870` is not read natively (the ten-case dispatch is a Rust
//! match on the loop index); tests seed the real table words for the old bodies.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the `mult`
//! LO/HI leftovers, the `f0`/`f1` FPU leftovers of the rounded stat reads, stale argument
//! registers for callees that ignore them, and event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due). The three leaves
//! (`BEScoreInt_Commit`, `BEScoreInt_SaveState`, `BEScoreInt_LoadState`) are pure returns; their
//! adapters `jr ra`. Kernel services: none.

use crate::abi::{arg64, div, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_GET_CHAR_PROFILE_EVENT_RECORD: u32 = 0x0015_2398;
const BE_RECORD_CHAR_PROFILE_EVENT_PLACE: u32 = 0x0015_2528;
const BE_SCORE_INT_UPDATE_RECORD_LEVEL: u32 = 0x0015_5390;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `D_005305B0`: race settings.
const RACE_SETTINGS: u32 = 0x0053_05b0;
const RACE_EVENT_INDEX: u32 = 0x40;
const RACE_KIND: u32 = 0x48;
const RACE_FLAG: u32 = 0x49;
const RACE_MODE: u32 = 0x4a;

/// `D_0043D950`: event records, stride `0x64`, id at `+0`.
const EVENT_TABLE: u32 = 0x0043_d950;
const EVENT_STRIDE: u32 = 0x64;
const EVENT_DEBUG: u64 = 0x16;

/// `D_004A6CA8`: per-profile/character record table.
const PROFILE_TABLE: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;
const BEST_RECORDS_OFFSET: u32 = 0xde4;

/// One best-record slot: signed score at `+0`, event at `+4`; the extra slot's score follows ten
/// slots (`best[10].score` at `+0x50`).
const SLOT_STRIDE: u32 = 8;
const SLOT_EVENT: u32 = 4;
const BEST10_SCORE: u32 = 0x50;
const RACE_SLOTS: u32 = 10;

/// `tRiderStats` fields read by `BEScoreInt_UpdateRecords`.
const STATS_NUM_UBER: u32 = 0x18;
const STATS_NUM_SUPER_UBER: u32 = 0x1c;
const STATS_NUM_UBER_GRINDS: u32 = 0x20;
const STATS_NUM_FRAGS: u32 = 0x2c;
const STATS_AIR_TIME: u32 = 0x50;
const STATS_RAIL_DIST: u32 = 0x58;
const STATS_HANDPLANT_TIME: u32 = 0x5c;
const STATS_LONGEST_COMBO: u32 = 0x88;

/// The `0.5f` immediate and the hundred divisor of the free-style highlight score.
const HALF_BITS: u32 = 0x3f00_0000;
const DIVISOR_100: u32 = 100;

/// `BEScoreInt_UpdateRecords` loop head (event delivery point in the old body).
const UPDATE_RECORDS_LOOP_HEAD: u32 = 0x0015_5508;

/// The freeride mode value that starts the best-record scan at the race-time slot.
const MODE_FREERIDE: u64 = 0x0c;
const MODE_RACE: u64 = 0;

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

/// The profile/character record base (`0x4a6ca8 + profile*0x9b50 + character*0xf88`), wrapping
/// in 32 bits and truncated to the low word as the old multiply results are.
#[inline]
fn profile_record(profile: u64, character: u64) -> u32 {
    PROFILE_TABLE
        .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(CHARACTER_STRIDE))
}

// --- BEScoreInt_GetEventPodiumCount (0x155848). -----------------------------------------------

/// `int BEScoreInt_GetEventPodiumCount(void* self, int rider, int event, int place)`
/// (0x155848): 0 while `RACE_FLAG` is set or the rider's profile index (unsigned 64-bit compare)
/// is 3 or more; otherwise the record's unsigned halfword at `+2` for
/// `BE_GetCharProfileEventRecord(record, event, place)`, or 0 when that lookup is null.
pub fn be_score_int_get_event_podium_count(
    c: &mut Cpu,
    rider: u64,
    event: u64,
    place: u64,
) -> R<u32> {
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_FLAG)) != 0 {
        return Ok(0);
    }
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if !(profile < 3) {
        return Ok(0);
    }
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = profile_record(profile, character);
    let stats = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD,
        [sx(record), event, place, 0, 0, 0, 0, 0],
    )?;
    if stats == 0 {
        return Ok(0);
    }
    Ok(c.lhu((stats as u32).wrapping_add(2)) as u32)
}

// --- BEScoreInt_RecordEventResult (0x1559a8). -------------------------------------------------

/// `void BEScoreInt_RecordEventResult(void* self, int rider, int event, int place, int extra)`
/// (0x1559a8): record a placement through
/// `BE_RecordCharProfileEventPlace(record, event, place, extra)` unless `RACE_FLAG` is set or the
/// rider's profile index is 3 or more. Returns the live `v0`: `0x530000` when the flag is set
/// (the prologue's address constant is never overwritten on that path), 0 when the profile is out
/// of range, else the callee's whole `v0`.
pub fn be_score_int_record_event_result(
    c: &mut Cpu,
    rider: u64,
    event: u64,
    place: u64,
    extra: u64,
) -> R<u64> {
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_FLAG)) != 0 {
        return Ok(0x0053_0000);
    }
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if !(profile < 3) {
        return Ok(0);
    }
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = profile_record(profile, character);
    call_full(
        c,
        BE_RECORD_CHAR_PROFILE_EVENT_PLACE,
        [sx(record), event, place, extra, 0, 0, 0, 0],
    )
}

// --- BEScoreInt_UpdateRecords (0x155420). -----------------------------------------------------

/// The rounded stat value of a float field: `(int)(*field + 0.5f)` in PS2 float arithmetic.
#[inline]
fn rounded_from_raw(raw: u32) -> u64 {
    let f = FpuF32(raw) + FpuF32(HALF_BITS);
    sx(f.to_i32() as u32)
}

/// `void BEScoreInt_UpdateRecords(rider, stats, eventPoints, eventTime)` (0x155420): update the
/// rider's ten best-record slots (score/event pairs) from `stats` and the event values, raising a
/// record-level highlight (`BEScoreInt_UpdateRecordLevel`) for every improved category except the
/// uber-trick count, then keep the longest combo in slot 10's score. Returns the live `v0`:
/// sign-extended flag byte when `RACE_FLAG` is set, 0 when the profile is out of range, 80
/// (`0x50`, the final `(index << 3)` loop value) when `stats` is null, otherwise 1 when the
/// longest combo is below slot 10's score and 0 when it is stored.
pub fn be_score_int_update_records(
    c: &mut Cpu,
    rider: u64,
    stats: u64,
    event_points: u64,
    event_time: u64,
) -> R<u64> {
    let flag = c.lb(RACE_SETTINGS.wrapping_add(RACE_FLAG));
    if flag != 0 {
        return Ok(flag);
    }
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if !(profile < 3) {
        return Ok(0);
    }
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;

    let location = c.lw(RACE_SETTINGS.wrapping_add(RACE_EVENT_INDEX)) as u32;
    let mode = c.lb(RACE_SETTINGS.wrapping_add(RACE_MODE));
    let kind = c.lb(RACE_SETTINGS.wrapping_add(RACE_KIND));
    let event_at = EVENT_TABLE.wrapping_add(location.wrapping_mul(EVENT_STRIDE));
    let mut event = c.lw(event_at);
    if event == EVENT_DEBUG {
        event = 0;
    }
    let rec = profile_record(profile, character);
    let best = rec.wrapping_add(BEST_RECORDS_OFFSET);
    let start = if stats == 0 || mode == MODE_FREERIDE {
        8
    } else {
        0
    };
    let stats_addr = stats as u32;

    let mut i: u32 = start;
    while i < RACE_SLOTS {
        let slot = best.wrapping_add(i.wrapping_mul(SLOT_STRIDE));
        match i {
            0 => {
                let stat = c.lw(stats_addr.wrapping_add(STATS_NUM_FRAGS));
                let slot_score = c.lw(slot);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 3, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            1 => {
                let stat = c.lw(stats_addr.wrapping_add(STATS_NUM_UBER));
                let slot_score = c.lw(slot);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot, stat);
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                }
            }
            2 => {
                let stat = c.lw(stats_addr.wrapping_add(STATS_NUM_SUPER_UBER));
                let slot_score = c.lw(slot);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 5, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            3 => {
                let stat = c.lw(stats_addr.wrapping_add(STATS_NUM_UBER_GRINDS));
                let slot_score = c.lw(slot);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 4, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            4 => {
                let stat = c.lw(stats_addr.wrapping_add(STATS_LONGEST_COMBO));
                let slot_score = c.lw(slot);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 7, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            5 => {
                let raw = c.bus.read32(stats_addr.wrapping_add(STATS_HANDPLANT_TIME));
                let slot_score = c.lw(slot);
                let stat = rounded_from_raw(raw);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 1, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            6 => {
                let raw = c.bus.read32(stats_addr.wrapping_add(STATS_RAIL_DIST));
                let slot_score = c.lw(slot);
                let stat = rounded_from_raw(raw);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 0, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            7 => {
                let raw = c.bus.read32(stats_addr.wrapping_add(STATS_AIR_TIME));
                let slot_score = c.lw(slot);
                let stat = rounded_from_raw(raw);
                if (stat as i64) >= (slot_score as i64) {
                    c.sw(slot.wrapping_add(SLOT_EVENT), event);
                    c.sw(slot, stat);
                    let _ = call_full(
                        c,
                        BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                        [sx(rec), 2, stat, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            8 => {
                if (event_time as i64) > 0 && mode == MODE_RACE {
                    let slot_score = c.lw(slot);
                    let skip = slot_score != 0 && (slot_score as i64) < (event_time as i64);
                    if !skip {
                        c.sw(slot.wrapping_add(SLOT_EVENT), event);
                        c.sw(slot, event_time);
                    }
                }
            }
            9 => {
                if (event_points as i64) > 0 {
                    let in_range = sx((mode as u32).wrapping_sub(1)) < 3;
                    if in_range || kind == 6 {
                        let slot_score = c.lw(slot);
                        if (event_points as i64) >= (slot_score as i64) {
                            c.sw(slot.wrapping_add(SLOT_EVENT), event);
                            let (q, _) = div(c, event_points as u32, DIVISOR_100);
                            c.sw(slot, event_points);
                            let _ = call_full(
                                c,
                                BE_SCORE_INT_UPDATE_RECORD_LEVEL,
                                [sx(rec), 6, sx(q), 0, 0, 0, 0, 0],
                            )?;
                        }
                    }
                }
            }
            _ => {}
        }
        i = i.wrapping_add(1);
        if i < RACE_SLOTS && event_due(c) {
            deliver_event_here(c, UPDATE_RECORDS_LOOP_HEAD);
        }
    }

    let mut v0 = sx(i.wrapping_shl(3));
    if stats != 0 {
        let longest = c.lw(stats_addr.wrapping_add(STATS_LONGEST_COMBO));
        let best10_at = best.wrapping_add(BEST10_SCORE);
        let best10 = c.lw(best10_at);
        let less = ((longest as i64) < (best10 as i64)) as u64;
        if less == 0 {
            c.sw(best10_at, longest);
        }
        v0 = less;
    }
    Ok(v0)
}

// --- BEScoreInt_Commit / SaveState / LoadState (0x1549e0, 0x155380, 0x155388). ----------------

/// `void BEScoreInt_Commit(void* self)` (0x1549e0): empty leaf.
pub fn be_score_int_commit_001549e0() {}

/// `void BEScoreInt_SaveState(void* self)` (0x155380): empty leaf.
pub fn be_score_int_save_state_00155380() {}

/// `void BEScoreInt_LoadState(void* self)` (0x155388): empty leaf.
pub fn be_score_int_load_state_00155388() {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_score_int_get_event_podium_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_get_event_podium_count(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_be_score_int_record_event_result(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_record_event_result(c, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_u64(c, ra, r);
}

fn a_be_score_int_update_records(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_update_records(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_be_score_int_commit_001549e0(c: &mut Cpu) {
    be_score_int_commit_001549e0();
    ret(c);
}

fn a_be_score_int_save_state_00155380(c: &mut Cpu) {
    be_score_int_save_state_00155380();
    ret(c);
}

fn a_be_score_int_load_state_00155388(c: &mut Cpu) {
    be_score_int_load_state_00155388();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_5848,
        a_be_score_int_get_event_podium_count,
        "BEScoreInt_GetEventPodiumCount",
    ),
    (
        0x0015_59a8,
        a_be_score_int_record_event_result,
        "BEScoreInt_RecordEventResult",
    ),
    (
        0x0015_5420,
        a_be_score_int_update_records,
        "BEScoreInt_UpdateRecords",
    ),
    (
        0x0015_49e0,
        a_be_score_int_commit_001549e0,
        "BEScoreInt_Commit",
    ),
    (
        0x0015_5380,
        a_be_score_int_save_state_00155380,
        "BEScoreInt_SaveState",
    ),
    (
        0x0015_5388,
        a_be_score_int_load_state_00155388,
        "BEScoreInt_LoadState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintscore_2`).
    const GATE: u32 = DATA + 0x31f0;
    const MAGIC: u32 = 0x5e23_0020;

    /// Private fixture range: DATA + 0xec_0000 .. DATA + 0xf0_0000.
    const F: u32 = DATA + 0xec_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_CALLS: u32 = CFG + 0x00;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_PROFILE: u32 = CFG + 0x08;
    const CFG_CHAR: u32 = CFG + 0x10;
    const CFG_EVENT_RECORD: u32 = CFG + 0x18;
    const CFG_PLACE_V0: u32 = CFG + 0x20;

    const STATS: u32 = F + 0x4000;
    const STATS_WORDS: u32 = 0xac / 4;
    const RECORD: u32 = F + 0x5000;
    const NEVER: u32 = u32::MAX;

    const ENTRY_GET_EVENT_PODIUM_COUNT: u32 = 0x0015_5848;
    const ENTRY_RECORD_EVENT_RESULT: u32 = 0x0015_59a8;
    const ENTRY_UPDATE_RECORDS: u32 = 0x0015_5420;
    const ENTRY_COMMIT: u32 = 0x0015_49e0;
    const ENTRY_SAVE_STATE: u32 = 0x0015_5380;
    const ENTRY_LOAD_STATE: u32 = 0x0015_5388;

    /// The real dispatch table of `BEScoreInt_UpdateRecords`' ten cases (read by the old body,
    /// seeded into RAM because the test machine starts empty).
    const UPDATE_RECORDS_JUMP_TABLE: u32 = 0x0045_a870;
    const UPDATE_RECORDS_TARGETS: [u32; 10] = [
        0x0015_5530,
        0x0015_5564,
        0x0015_5584,
        0x0015_55b8,
        0x0015_55ec,
        0x0015_5620,
        0x0015_5668,
        0x0015_56b0,
        0x0015_56f8,
        0x0015_5728,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn cfg64(c: &mut Cpu, a: u32) -> u64 {
        c.bus.read32(a) as u64 | (c.bus.read32(a + 4) as u64) << 32
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn check_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::s01::$gen);
                    }
                    $body
                }
            )*

            fn arm() {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::s01::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
            }
        };
    }

    gated_fakes! {
        fake_get_profile OVERRIDE_0014A0E0 f_0014a0e0__generated |c| {
            if check_unwind(c) {
                return;
            }
            c.g[V0][0] = cfg64(c, CFG_PROFILE);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_character OVERRIDE_0014A080 f_0014a080__generated |c| {
            if check_unwind(c) {
                return;
            }
            c.g[V0][0] = cfg64(c, CFG_CHAR);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_event_record OVERRIDE_00152398 f_00152398__generated |c| {
            if check_unwind(c) {
                return;
            }
            c.g[V0][0] = cfg64(c, CFG_EVENT_RECORD);
            c.pc = c.g[RA][0] as u32;
        };
        fake_record_place OVERRIDE_00152528 f_00152528__generated |c| {
            if check_unwind(c) {
                return;
            }
            c.g[V0][0] = cfg64(c, CFG_PLACE_V0);
            c.pc = c.g[RA][0] as u32;
        };
        fake_update_record_level OVERRIDE_00155390 f_00155390__generated |c| {
            if check_unwind(c) {
                return;
            }
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x100u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, NEVER);
        arm();
        put32(c, GATE, MAGIC);
        r
    }

    macro_rules! pair_result {
        ($old:ident, $new:ident, $oldf:expr, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    let v = c.g[V0][0];
                    put64(c, RESULT, v);
                }
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                if c.pc == c.g[RA][0] as u32 {
                    let v = c.g[V0][0];
                    put64(c, RESULT, v);
                }
            }
        };
    }

    // --- BEScoreInt_GetEventPodiumCount. -------------------------------------------------------
    // Branches reached: RACE_FLAG set (1, 0x80, 0xff) returns 0 without calls; profile unsigned
    // 64-bit out of range (3, 4, u64::MAX, 0x1_0000_0000, 0x8000_0000_0000_0000,
    // 0xffff_ffff_0000_0000, 0xffff_ffff_0000_0003) returns 0 after the profile call; profiles
    // 0/1/2 take the character call; character low word variants (0..5, 0x7fff_ffff, 0x8000_0000,
    // 0xffff_ffff) with nonzero high words ignored by the record address; event and place whole
    // lanes forwarded to BE_GetCharProfileEventRecord; null record (whole 64 zero) returns 0;
    // non-null record with high-word bits reads the unsigned halfword at low+2 (0, 0x1234,
    // 0x8000, 0xffff, random); unwinds at the profile, character and event-record calls. Not
    // reached: none.

    pair_result!(
        old_podium,
        new_podium,
        ssx3_ee::s01::f_00155848__generated,
        a_be_score_int_get_event_podium_count
    );

    #[test]
    fn be_score_int_get_event_podium_count_boundary() {
        const PROFILES: [u64; 12] = [
            0,
            1,
            2,
            3,
            4,
            u64::MAX,
            0x1_0000_0000,
            0x8000_0000_0000_0000,
            0xffff_ffff_0000_0000,
            0xffff_ffff_0000_0003,
            2,
            1,
        ];
        const CHAR_LOWS: [u32; 9] = [0, 1, 2, 3, 4, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
        fakes::boundary(old_podium, new_podium, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_GET_EVENT_PODIUM_COUNT);
            let flag = if seed % 13 == 0 {
                match (seed / 13) % 3 {
                    0 => 1u8,
                    1 => 0x80,
                    _ => 0xff,
                }
            } else {
                0
            };
            put8(c, RACE_SETTINGS.wrapping_add(RACE_FLAG), flag);
            put64(
                c,
                CFG_PROFILE,
                PROFILES[(seed as usize / 3) % PROFILES.len()],
            );
            let char_low = CHAR_LOWS[(seed as usize / 5) % CHAR_LOWS.len()];
            put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
            let rec = if seed % 4 == 0 {
                0
            } else {
                high_bits(&mut r, seed + 2) | RECORD as u64
            };
            put64(c, CFG_EVENT_RECORD, rec);
            fill(c, &mut r, RECORD - 4, 3);
            let half = match (seed / 7) % 5 {
                0 => 0u16,
                1 => 0xffff,
                2 => 0x8000,
                3 => 0x1234,
                _ => r.next_u32() as u16,
            };
            put16(c, RECORD + 2, half);
            put32(
                c,
                CFG_UNWIND,
                match seed % 17 {
                    3 => 0,
                    4 => 1,
                    5 => 2,
                    _ => NEVER,
                },
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed + 3) | (seed as u64 + 1);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEScoreInt_RecordEventResult. ---------------------------------------------------------
    // Branches reached: RACE_FLAG set (1, 0x80, 0xff) returns the prologue constant 0x530000
    // without calls; profile unsigned 64-bit out of range returns 0 after the profile call;
    // profiles 0/1/2 take the character and placement calls; character full-64 values with
    // nonzero high words and low words 0..4, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff compute the
    // record from the low-word product; event/place lanes (a2/a3) forwarded to the callee's
    // second/third arguments and t0 forwarded as the fourth; the callee's whole 64-bit v0 is
    // returned (including nonzero high words); unwinds at the profile, character and placement
    // calls. Not reached: none.

    pair_result!(
        old_record_result,
        new_record_result,
        ssx3_ee::s01::f_001559a8__generated,
        a_be_score_int_record_event_result
    );

    #[test]
    fn be_score_int_record_event_result_boundary() {
        const PROFILES: [u64; 12] = [
            0,
            1,
            2,
            3,
            4,
            u64::MAX,
            0x1_0000_0000,
            0x8000_0000_0000_0000,
            0xffff_ffff_0000_0000,
            0xffff_ffff_0000_0003,
            2,
            1,
        ];
        const CHAR_LOWS: [u32; 8] = [0, 1, 2, 3, 4, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
        fakes::boundary(old_record_result, new_record_result, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RECORD_EVENT_RESULT);
            let flag = if seed % 13 == 0 {
                match (seed / 13) % 3 {
                    0 => 1u8,
                    1 => 0x80,
                    _ => 0xff,
                }
            } else {
                0
            };
            put8(c, RACE_SETTINGS.wrapping_add(RACE_FLAG), flag);
            put64(
                c,
                CFG_PROFILE,
                PROFILES[(seed as usize / 3) % PROFILES.len()],
            );
            let char_low = CHAR_LOWS[(seed as usize / 5) % CHAR_LOWS.len()];
            put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
            put64(c, CFG_PLACE_V0, full64(&mut r));
            put32(
                c,
                CFG_UNWIND,
                match seed % 17 {
                    3 => 0,
                    4 => 1,
                    5 => 2,
                    _ => NEVER,
                },
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed + 3) | (seed as u64 + 1);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- BEScoreInt_UpdateRecords. -------------------------------------------------------------
    // Branches reached: flag set (1, 0x80, 0xff) returns the sign-extended flag byte; profile
    // unsigned out-of-range (3, u64::MAX, 0x1_0000_0000, 0x8000_0000_0000_0000,
    // 0xffff_ffff_0000_0003) returns 0; stats null (start 8, only cases 8/9, final v0 = 0x50, no
    // stats update); mode 12 with stats valid (start 8, stats update); normal stats/mode start 0
    // visiting every case 0..9; event id 0x16 becomes 0; location index values including
    // 0x8000_0000 (wraps the stride product); each of the eight integer/float cases both skips
    // (stat < slot) and writes (stat >= slot, including equality), with signed negative/zero/
    // large ints, float raw values including denormal/PS2-max/negative/rounding edges, call
    // highlight indices 3/5/4/7/1/0/2/6; case 8 eventTime <=0, mode != 0, slot 0, slot < time and
    // slot >= time; case 9 eventPoints <=0, mode in 1..3, mode outside with kind == 6 and kind !=
    // 6, positive values with negative low word (signed division) and large whole values, slot
    // skip and write; after the loop stats-present longest-combo skip/write/equal/less/greater
    // and stats-null skip; unwinds at the profile, character and first four highlight calls.
    // Not reached: event back-edge delivery (native code charges no cycles, so the 60 Hz
    // fixtures never reach `next_event`); the dead initial/loop bound exits (`start` is always 0
    // or 8); the old unknown jump-table target (`jump_out`; the real table is seeded).

    fn seed_update_jump_table(c: &mut Cpu) {
        for (i, target) in UPDATE_RECORDS_TARGETS.iter().enumerate() {
            put32(c, UPDATE_RECORDS_JUMP_TABLE + 4 * i as u32, *target);
        }
    }

    fn setup_update_records(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_UPDATE_RECORDS);
        seed_update_jump_table(c);
        put8(c, RACE_SETTINGS.wrapping_add(RACE_FLAG), 0);
        put8(c, RACE_SETTINGS.wrapping_add(RACE_KIND), 0);
        put8(c, RACE_SETTINGS.wrapping_add(RACE_MODE), 0);
        put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT_INDEX), 0);
        put32(c, EVENT_TABLE, 0);
        put64(c, CFG_PROFILE, 0);
        put64(c, CFG_CHAR, 0);
        put32(c, CFG_UNWIND, NEVER);

        let scenario = seed % 60;
        let round = seed / 60;
        let rider = high_bits(&mut r, seed.wrapping_add(6)) | (seed as u64 + 1);

        if scenario < 3 {
            let flag = match scenario {
                0 => 1u8,
                1 => 0x80,
                _ => 0xff,
            };
            put8(c, RACE_SETTINGS.wrapping_add(RACE_FLAG), flag);
            put64(c, CFG_PROFILE, (seed % 4) as u64);
            c.g[A0][0] = rider;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | STATS as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            return;
        }

        if scenario < 6 {
            const PROFILES: [u64; 5] = [
                3,
                u64::MAX,
                0x1_0000_0000,
                0x8000_0000_0000_0000,
                0xffff_ffff_0000_0003,
            ];
            let idx = ((scenario - 3) as usize + round as usize) % PROFILES.len();
            put64(c, CFG_PROFILE, PROFILES[idx]);
            put64(c, CFG_CHAR, full64(&mut r));
            put32(
                c,
                CFG_UNWIND,
                match seed % 29 {
                    0 => 0,
                    1 => 1,
                    _ => NEVER,
                },
            );
            c.g[A0][0] = rider;
            c.g[A1][0] = high_bits(&mut r, seed + 1) | STATS as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            return;
        }

        let s = scenario.saturating_sub(14);
        let stats_is_null = (6..=9).contains(&scenario);
        let (mode, kind, event_points, event_time): (u8, u8, u64, u64) = match scenario {
            6 => (0, 0, 100, 50),
            7 => (0, 6, 100, 0),
            8 => (1, 0, 100, 50),
            9 => (
                12,
                6,
                if round % 2 == 0 {
                    0
                } else {
                    100 + round as u64
                },
                50,
            ),
            10..=13 => (
                12,
                if (round + scenario as u32) % 2 == 0 {
                    6
                } else {
                    0
                },
                100 + round as u64 * 7 + (scenario - 10) as u64,
                50,
            ),
            _ => {
                const MODES: [u8; 7] = [0, 1, 2, 3, 4, 0x80, 0xff];
                let mode = MODES[(s as usize + round as usize) % MODES.len()];
                let kind = if (s + round) % 3 == 0 {
                    6
                } else {
                    match (s + round) % 4 {
                        0 => 0,
                        1 => 1,
                        _ => 0x86,
                    }
                };
                let event_points = match (s + round) % 10 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x8000_0000_0000_0000,
                    3 => 1000,
                    4 => 0x0000_0001_8000_0000,
                    5 => 0x0000_0001_0000_0000,
                    6 => 2500,
                    7 => 1,
                    8 => 100,
                    _ => (r.next_u32() % 100_000) as u64 + 1,
                };
                let event_time = match (s + round * 2) % 9 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x8000_0000_0000_0000,
                    3 => 50,
                    4 => 0x0000_0001_0000_0005,
                    5 => 0x0000_0000_ffff_ffff,
                    6 => 1,
                    7 => 1000,
                    _ => (r.next_u32() % 100_000) as u64 + 1,
                };
                (mode, kind, event_points, event_time)
            }
        };

        let stats_full = if stats_is_null {
            0
        } else {
            high_bits(&mut r, seed.wrapping_add(7)) | STATS as u64
        };
        let profile = ((round + scenario) % 3) as u64;
        let char_low = ((scenario + round * 3) % 5) as u32;
        let char_full = high_bits(&mut r, seed.wrapping_add(8)) | char_low as u64;
        put64(c, CFG_PROFILE, profile);
        put64(c, CFG_CHAR, char_full);
        put8(c, RACE_SETTINGS.wrapping_add(RACE_MODE), mode);
        put8(c, RACE_SETTINGS.wrapping_add(RACE_KIND), kind);

        let location = match (s + round) % 9 {
            0 => 0x8000_0000u32,
            1..=5 => ((seed / 5) % 6) as u32,
            _ => ((s + round * 2) % 8) as u32,
        };
        let event_at = EVENT_TABLE.wrapping_add(location.wrapping_mul(EVENT_STRIDE));
        let event_value = match (s + round) % 5 {
            0 => 0x16u32,
            1 => 0x8000_0000u32 | (r.next_u32() & 0xffff),
            2 => 0,
            3 => r.next_u32(),
            _ => r.next_u32() & 0x1f,
        };
        put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT_INDEX), location);
        put32(c, event_at, event_value);

        let rec = profile_record(profile, char_full);
        let best = rec.wrapping_add(BEST_RECORDS_OFFSET);
        fill(c, &mut r, STATS, STATS_WORDS);
        let mut longest_stat: i32 = 0;
        for i in 0..8u32 {
            let want_write = ((round + i) % 2) == 0;
            let slot = best.wrapping_add(i.wrapping_mul(SLOT_STRIDE));
            if i <= 4 {
                let stat: i32 = match (s + round + i) % 6 {
                    0 => -5,
                    1 => 0,
                    2 => 5,
                    3 => 1000,
                    4 => -1000,
                    _ => (r.next_u32() % 2001) as i32 - 1000,
                };
                let field = match i {
                    0 => STATS_NUM_FRAGS,
                    1 => STATS_NUM_UBER,
                    2 => STATS_NUM_SUPER_UBER,
                    3 => STATS_NUM_UBER_GRINDS,
                    _ => STATS_LONGEST_COMBO,
                };
                put32(c, STATS.wrapping_add(field), stat as u32);
                if i == 4 {
                    longest_stat = stat;
                }
                let slot_score = if want_write {
                    if (seed + i) % 4 == 0 {
                        stat
                    } else {
                        stat.wrapping_sub(1)
                    }
                } else {
                    stat.wrapping_add(1)
                };
                put32(c, slot, slot_score as u32);
            } else {
                let field = match i {
                    5 => STATS_HANDPLANT_TIME,
                    6 => STATS_RAIL_DIST,
                    _ => STATS_AIR_TIME,
                };
                let raw = match (s + round + i * 3) % 14 {
                    0 => 0.0f32.to_bits(),
                    1 => 0.4f32.to_bits(),
                    2 => 0.5f32.to_bits(),
                    3 => 0.6f32.to_bits(),
                    4 => 1.9f32.to_bits(),
                    5 => (-0.4f32).to_bits(),
                    6 => (-0.5f32).to_bits(),
                    7 => (-0.6f32).to_bits(),
                    8 => (-2.5f32).to_bits(),
                    9 => 0x3f7f_ffff,
                    10 => 0x7f80_0000,
                    11 => 0x0000_0001,
                    12 => 0xbf00_0000,
                    _ => r.next_u32(),
                };
                put32(c, STATS.wrapping_add(field), raw);
                let converted =
                    (crate::ps2f::FpuF32(raw) + crate::ps2f::FpuF32(HALF_BITS)).to_i32();
                let slot_score = if want_write {
                    if (seed + i) % 4 == 0 {
                        converted
                    } else {
                        converted.saturating_sub(1)
                    }
                } else {
                    converted.saturating_add(1)
                };
                put32(c, slot, slot_score as u32);
            }
            put32(c, slot.wrapping_add(SLOT_EVENT), r.next_u32());
        }
        let best10 = match (seed / 19) % 3 {
            0 => longest_stat,
            1 => longest_stat.saturating_add(1),
            _ => longest_stat.saturating_sub(1),
        };
        put32(c, best.wrapping_add(BEST10_SCORE), best10 as u32);

        let slot8 = match round % 3 {
            0 => 0u32,
            1 => 1u32,
            _ => event_time as u32,
        };
        put32(c, best.wrapping_add(8 * SLOT_STRIDE), slot8);
        put32(
            c,
            best.wrapping_add(8 * SLOT_STRIDE + SLOT_EVENT),
            r.next_u32(),
        );

        let slot9 = match round % 4 {
            0 => i32::MIN as u32,
            1 => {
                if event_points > 0 && event_points < 0x7fff_ffffu64 {
                    (event_points as i32 + 1) as u32
                } else {
                    i32::MAX as u32
                }
            }
            2 => event_points as u32,
            _ => 0u32,
        };
        put32(c, best.wrapping_add(9 * SLOT_STRIDE), slot9);
        put32(
            c,
            best.wrapping_add(9 * SLOT_STRIDE + SLOT_EVENT),
            r.next_u32(),
        );

        let unwind = if scenario >= 14 {
            match seed % 41 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                _ => NEVER,
            }
        } else {
            match seed % 29 {
                0 => 0,
                1 => 1,
                _ => NEVER,
            }
        };
        put32(c, CFG_UNWIND, unwind);
        c.g[A0][0] = rider;
        c.g[A1][0] = stats_full;
        c.g[A2][0] = event_points;
        c.g[A3][0] = event_time;
    }

    pair_result!(
        old_update_records,
        new_update_records,
        ssx3_ee::s01::f_00155420__generated,
        a_be_score_int_update_records
    );

    #[test]
    fn be_score_int_update_records_boundary() {
        fakes::boundary(old_update_records, new_update_records, 480, &|c, seed| {
            setup_update_records(c, seed);
        });
    }

    // --- BEScoreInt_Commit / SaveState / LoadState. --------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // straight line; the incoming v0 lane is left live at normal return. Not reached: none.

    pair_result!(
        old_commit,
        new_commit,
        ssx3_ee::s01::f_001549e0__generated,
        a_be_score_int_commit_001549e0
    );

    #[test]
    fn be_score_int_commit_001549e0_boundary() {
        fakes::boundary_mapped(
            old_commit,
            new_commit,
            16,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_COMMIT as u64, 0);
                c.pc = ENTRY_COMMIT;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put64(c, RESULT, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(
        old_save_state,
        new_save_state,
        ssx3_ee::s01::f_00155380__generated,
        a_be_score_int_save_state_00155380
    );

    #[test]
    fn be_score_int_save_state_00155380_boundary() {
        fakes::boundary_mapped(
            old_save_state,
            new_save_state,
            16,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_SAVE_STATE as u64, 0);
                c.pc = ENTRY_SAVE_STATE;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put64(c, RESULT, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(
        old_load_state,
        new_load_state,
        ssx3_ee::s01::f_00155388__generated,
        a_be_score_int_load_state_00155388
    );

    #[test]
    fn be_score_int_load_state_00155388_boundary() {
        fakes::boundary_mapped(
            old_load_state,
            new_load_state,
            16,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_LOAD_STATE as u64, 0);
                c.pc = ENTRY_LOAD_STATE;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put64(c, RESULT, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
