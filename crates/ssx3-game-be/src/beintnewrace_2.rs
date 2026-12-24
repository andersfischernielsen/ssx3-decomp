//! `beintnewrace_2` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintnewrace-2`): the record-target table lookup, the peak-rival character
//! choice, the new-race singleton purge, the extra-rider count bookkeeping, the event-type
//! jump-table mapper and the target-score scan.
//!
//! The new-race record at `0x00535bc8` (rider count words at `+0x30`/`+0x34`/`+0x38`/`+0x3c`),
//! the selected-track word at `0x00535c08`, the record table at `0x00440e80`, the score table
//! at `0x00440b38` (30 16-byte records: key at `+0`, kind at `+2`, six `i16` prizes at `+4`),
//! the event-type jump table at `0x0045a150` and the `gp - 0x1f3c` singleton pointer stay in
//! guest RAM at their real layouts, reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), so the call logs match the generated bodies'
//! (including the no-argument `GameRand_Next`). Floats in `BENewRaceInt_GetTargetScore` run on
//! [`FpuF32`] in the old FPU operation order (`cvt.s.w`, `mul.s`, `cvt.w.s` and the exact
//! `0.9`/`1.2`/`0.0005` bit patterns).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! `mult`/`div` LO/HI leftovers, stale argument registers for callees that ignore them, and
//! event back-edge unwind/resume (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BENEW_PLAYER_GET_INSTANCE: u32 = 0x0014_5970;
const BENEW_PLAYER_GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const BENEW_PLAYER_GET_CHARACTER: u32 = 0x0014_7398;
const BENEW_RACE_GET_TRACK_PEAK: u32 = 0x0014_4c78;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const GAME_RAND_NEXT: u32 = 0x0023_7cd8;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// The 4-byte record table (`D_00440E80`): 16-bit values, the base entry value at `+2` and
/// the mode-5 value three entries later at `+0xe`.
const EVENT_RECORD_TABLE: u32 = 0x0044_0e80;
const EVENT_RECORD_VALUE: u32 = 0x02;
const EVENT_RECORD_MODE5_VALUE: u32 = 0x0e;

/// The selected-track word passed to `BENewRaceInt_GetTrackPeakByIndex`.
const SELECTED_TRACK: u32 = 0x0053_5c08;

/// `gp - 0x1f3c`: `cBENewRaceInterface_instance`.
const NEW_RACE_INSTANCE_GP: u32 = 0x1f3c;

/// The new-race record (`0x00535bc8`) rider-count words.
const RACE_INFO: u32 = 0x0053_5bc8;
const RACE_RIDERS_TOTAL: u32 = 0x30;
const RACE_RIDERS_BASE: u32 = 0x34;
const RACE_RIDERS_EXTRA: u32 = 0x38;
const RACE_RIDERS_LOCAL: u32 = 0x3c;

/// The event-type jump table (`0x460000 - 0x5eb0`) and its valid index bound.
const MAP_EVENT_TABLE: u32 = 0x0045_a150;
const MAP_EVENT_LIMIT: u64 = 0x11;
const MAP_EVENT_DEFAULT: u32 = 0x0c;
const MAP_EVENT_ENTRY: u32 = 0x0014_5870;
const MAP_EVENT_END: u32 = 0x0014_58c4;
const MAP_TARGET_DEFAULT: u32 = 0x0014_5894;
const MAP_TARGET_ZERO: u32 = 0x0014_589c;
const MAP_TARGET_ONE: u32 = 0x0014_58a4;
const MAP_TARGET_THREE: u32 = 0x0014_58ac;
const MAP_TARGET_TWO: u32 = 0x0014_58b4;

/// The score table (`D_00440B38`) and its record layout.
const SCORE_TABLE: u32 = 0x0044_0b38;
const SCORE_COUNT: u32 = 30;
const SCORE_STRIDE: u32 = 0x10;
const SCORE_KIND: u32 = 0x02;
const SCORE_PRIZE: u32 = 0x04;
const SCORE_PRIZE_SCALE: i32 = 100;
const SCORE_RAND_MODULUS: u32 = 200;
const SCORE_RAND_BIAS: i32 = 100;
const SCORE_ROUNDING: i32 = 20;
/// The gp-relative `.lit4` literals (`gp - 0x6e18`, `gp - 0x6e10`, `gp - 0x6e14`).
const SCALE_ONE: u32 = 0x3f80_0000;
const SCALE_MODE0: u32 = 0x3f66_6666;
const SCALE_MODE2: u32 = 0x3f99_999a;
const SCALE_RAND: u32 = 0x3a03_126f;
/// Loop/check heads of the generated target-score scanner.
const TARGET_SCORE_FOUND_HEAD: u32 = 0x0014_5408;
const TARGET_SCORE_LOOP_HEAD: u32 = 0x0014_54b8;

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

// --- BENewRaceInt_GetEventRecordTarget (0x001456a0). ------------------------------------------

/// `int BENewRaceInt_GetEventRecordTarget(self, row, mode)` (0x1456a0): modes whose low word is
/// 9, 10 or 11 and whole-64 modes 6, 7 and 8 return -1. Rows signed-64 below 14 use the entry's
/// base value for mode 0 and `value * 100` otherwise; rows 14 and above accept only mode 4
/// (base value) and mode 5 (the value three entries later, `* 100`). The entry offset is
/// `(i16)row * 4`.
pub fn benew_race_int_get_event_record_target(c: &mut Cpu, row_full: u64, mode_full: u64) -> u32 {
    let mode_low = mode_full as u32;
    if mode_low.wrapping_sub(9) < 3 || mode_full == 6 || mode_full == 7 || mode_full == 8 {
        return u32::MAX;
    }
    let index_offset = (((row_full as u32).wrapping_shl(16)) as i32 >> 14) as u32;
    let entry = EVENT_RECORD_TABLE.wrapping_add(index_offset);
    if (row_full as i64) < 14 {
        if mode_full == 0 {
            return c.lh(entry.wrapping_add(EVENT_RECORD_VALUE)) as u32;
        }
        let value = c.lh(entry.wrapping_add(EVENT_RECORD_VALUE)) as i32;
        return value.wrapping_mul(SCORE_PRIZE_SCALE) as u32;
    }
    if mode_full == 4 {
        return c.lh(entry.wrapping_add(EVENT_RECORD_VALUE)) as u32;
    }
    if mode_full == 5 {
        let value = c.lh(entry.wrapping_add(EVENT_RECORD_MODE5_VALUE)) as i32;
        return value.wrapping_mul(SCORE_PRIZE_SCALE) as u32;
    }
    u32::MAX
}

// --- BENewRaceInt_GetPeakRivalCharacter (0x00145750). -----------------------------------------

/// `int BENewRaceInt_GetPeakRivalCharacter(BENewRaceInt* self)` (0x145750): the rival character
/// for the human rider on the race's current peak. Reads the player singleton twice, asks for
/// human rider 0's character, passes the race's selected-track word to
/// `BENewRaceInt_GetTrackPeakByIndex`, and selects by the whole 64-bit peak value:
/// peak 1 -> `character == 7 ? 4 : 7`, peak 0 -> `character == 3 ? 5 : 3`,
/// peak 2 -> `character == 8 ? 6 : 8`, anything else 3.
pub fn benew_race_int_get_peak_rival_character(c: &mut Cpu, this: u64) -> R<u32> {
    let first_instance = call_full(c, BENEW_PLAYER_GET_INSTANCE, [0; 8])?;
    let players = call_full(c, BENEW_PLAYER_GET_INSTANCE, [0; 8])?;
    let rider = call_full(
        c,
        BENEW_PLAYER_GET_HUMAN_RIDER,
        [players, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let character = call_full(
        c,
        BENEW_PLAYER_GET_CHARACTER,
        [first_instance, rider, 0, 0, 0, 0, 0, 0],
    )?;
    let key = c.lw(SELECTED_TRACK);
    let peak = call_full(c, BENEW_RACE_GET_TRACK_PEAK, [this, key, 0, 0, 0, 0, 0, 0])?;
    Ok(match peak {
        0 => {
            if character == 3 {
                5
            } else {
                3
            }
        }
        1 => {
            if character == 7 {
                4
            } else {
                7
            }
        }
        2 => {
            if character == 8 {
                6
            } else {
                8
            }
        }
        _ => 3,
    })
}

// --- BENewRaceInt_DestroyInstance (0x0015bb20). -----------------------------------------------

/// `void BENewRaceInt_DestroyInstance(void)` (0x15bb20): load the singleton at `gp - 0x1f3c`,
/// pass it (whole `lw` value) to `operator delete`, then clear its 32-bit slot. Leaves the
/// callee's whole `v0` live.
pub fn be_new_race_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(NEW_RACE_INSTANCE_GP);
    let instance = c.lw(slot);
    let _ = call_full(c, OPERATOR_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(slot, 0);
    Ok(())
}

// --- BENewRaceInt_SetNumExtraRiders (0x00144af8). ---------------------------------------------

/// `void BENewRaceInt_SetNumExtraRiders(int unused, int n)` (0x144af8): store the low word of
/// `n` at `+0x38` and `base (+0x34) + local (+0x3c) + n` at `+0x30` of the new-race record;
/// returns the sign-extended 32-bit total.
pub fn be_new_race_int_set_num_extra_riders(c: &mut Cpu, n_full: u64) -> u32 {
    let base = c.lw(RACE_INFO.wrapping_add(RACE_RIDERS_BASE)) as u32;
    let local = c.lw(RACE_INFO.wrapping_add(RACE_RIDERS_LOCAL)) as u32;
    c.sw(RACE_INFO.wrapping_add(RACE_RIDERS_EXTRA), n_full);
    let total = base.wrapping_add(local).wrapping_add(n_full as u32);
    c.sw(RACE_INFO.wrapping_add(RACE_RIDERS_TOTAL), total as u64);
    total
}

// --- BENewRaceInt_MapEventType (0x00145870). --------------------------------------------------

/// `int BENewRaceInt_MapEventType(int kind)` (0x145870): kinds below 17 (whole 64-bit unsigned
/// compare) index the `0x45a150` jump table; its five case targets return 12, 0, 1, 3 and 2
/// respectively. Any other kind returns 12 directly; an unknown table word leaves through
/// `jump_out`, with the loaded target in `a0` as in the old body.
pub fn be_new_race_int_map_event_type(c: &mut Cpu, kind_full: u64) -> R<u32> {
    if kind_full >= MAP_EVENT_LIMIT {
        return Ok(MAP_EVENT_DEFAULT);
    }
    let slot = MAP_EVENT_TABLE.wrapping_add((kind_full as u32).wrapping_shl(2));
    let target = c.lw(slot) as u32;
    let result = match target {
        MAP_TARGET_DEFAULT => MAP_EVENT_DEFAULT,
        MAP_TARGET_ZERO => 0,
        MAP_TARGET_ONE => 1,
        MAP_TARGET_THREE => 3,
        MAP_TARGET_TWO => 2,
        _ => {
            c.g[A0][0] = sx(target);
            c.jump_out(target, MAP_EVENT_ENTRY, MAP_EVENT_END);
            return Err(Unwound);
        }
    };
    Ok(result)
}

// --- BENewRaceInt_GetTargetScore (0x001453d0). ------------------------------------------------

/// `int BENewRaceInt_GetTargetScore(self, kind, place, mode)` (0x1453d0): scan the 30 score
/// records for the selected-track key (whole 64-bit `lw` value) and kind (whole 64-bit `kind`,
/// with 0 meaning 1). The record's `prize[place]` is scaled by 100, by the mode/place float
/// factor (`0.9` for mode 0 with nonzero place, `1.2` for mode 2 with nonzero place, else `1.0`)
/// and truncated; `GameRand_Next() % 200` then perturbs it by
/// `base * (r - 100) * 0.0005f`, truncated, and the answer is `base - base % 20`. Returns -1
/// when no record matches.
pub fn be_new_race_int_get_target_score(
    c: &mut Cpu,
    kind_full: u64,
    place_full: u64,
    mode_full: u64,
) -> R<u32> {
    let kind = if kind_full != 0 { kind_full } else { 1 };
    let scale = if mode_full == 0 && place_full != 0 {
        FpuF32(SCALE_MODE0)
    } else if mode_full == 2 && place_full != 0 {
        FpuF32(SCALE_MODE2)
    } else {
        FpuF32(SCALE_ONE)
    };
    let key = c.lw(SELECTED_TRACK);
    let place_offset = (place_full as u32).wrapping_shl(1);
    let mut i = 0u32;
    loop {
        let entry = SCORE_TABLE.wrapping_add(i.wrapping_mul(SCORE_STRIDE));
        if c.lh(entry) == key && c.lh(entry.wrapping_add(SCORE_KIND)) == kind {
            if event_due(c) {
                deliver_event_here(c, TARGET_SCORE_FOUND_HEAD);
            }
            let prize_at = entry.wrapping_add(place_offset).wrapping_add(SCORE_PRIZE);
            let prize = c.lh(prize_at) as i32;
            let multiplied = prize.wrapping_mul(SCORE_PRIZE_SCALE);
            let scaled = (FpuF32::from_i32(multiplied) * scale).to_i32();
            let rand_full = call_full(c, GAME_RAND_NEXT, [0; 8])?;
            let r = (rand_full as u32) % SCORE_RAND_MODULUS;
            let factor = (r as i32).wrapping_sub(SCORE_RAND_BIAS);
            let delta =
                (FpuF32::from_i32(scaled.wrapping_mul(factor)) * FpuF32(SCALE_RAND)).to_i32();
            let base = (scaled as u32).wrapping_add(delta as u32);
            let remainder = (base as i32) % SCORE_ROUNDING;
            return Ok(base.wrapping_sub(remainder as u32));
        }
        i = i.wrapping_add(1);
        if !((i as i64) < SCORE_COUNT as i64) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, TARGET_SCORE_LOOP_HEAD);
        }
    }
    Ok(u32::MAX)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, value: u32) {
    set_ret(c, value);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(value) = r {
        done_u32(c, ra, value);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_benew_race_int_get_event_record_target(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = benew_race_int_get_event_record_target(c, arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, value);
}

fn a_benew_race_int_get_peak_rival_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = benew_race_int_get_peak_rival_character(c, arg64(c, 0));
    done_u32_result(c, ra, r);
}

fn a_be_new_race_int_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_race_int_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_new_race_int_set_num_extra_riders(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = be_new_race_int_set_num_extra_riders(c, arg64(c, 1));
    done_u32(c, ra, value);
}

fn a_be_new_race_int_map_event_type(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_race_int_map_event_type(c, arg64(c, 1));
    done_u32_result(c, ra, r);
}

fn a_be_new_race_int_get_target_score(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_race_int_get_target_score(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32_result(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_56a0,
        a_benew_race_int_get_event_record_target,
        "BENewRaceInt_GetEventRecordTarget",
    ),
    (
        0x0014_5750,
        a_benew_race_int_get_peak_rival_character,
        "BENewRaceInt_GetPeakRivalCharacter",
    ),
    (
        0x0015_bb20,
        a_be_new_race_int_destroy_instance,
        "BENewRaceInt_DestroyInstance",
    ),
    (
        0x0014_4af8,
        a_be_new_race_int_set_num_extra_riders,
        "BENewRaceInt_SetNumExtraRiders",
    ),
    (
        0x0014_5870,
        a_be_new_race_int_map_event_type,
        "BENewRaceInt_MapEventType",
    ),
    (
        0x0014_53d0,
        a_be_new_race_int_get_target_score,
        "BENewRaceInt_GetTargetScore",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintnewrace_2`).
    const GATE: u32 = DATA + 0x3110;
    const MAGIC: u32 = 0x5e23_0012;

    /// Private fixture range: DATA + 0xb4_0000 .. DATA + 0xb8_0000.
    const F: u32 = DATA + 0xb4_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_INSTANCE1: u32 = CFG + 0x00;
    const CFG_INSTANCE2: u32 = CFG + 0x08;
    const CFG_RIDER: u32 = CFG + 0x10;
    const CFG_CHAR: u32 = CFG + 0x18;
    const CFG_PEAK: u32 = CFG + 0x20;
    const CFG_RAND: u32 = CFG + 0x28;
    const CFG_UNWIND: u32 = CFG + 0x30;
    const CFG_CALLS: u32 = CFG + 0x34;
    const CFG_GI_CALLS: u32 = CFG + 0x38;

    const UNKNOWN_MAP_TARGET: u32 = 0x0014_5900;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_cfg64(c: &mut Cpu, a: u32, v: u64) {
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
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
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_instance),
                ssx3_ee::s01::f_00145970__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let n = c.bus.read32(CFG_GI_CALLS);
        c.bus.write32(CFG_GI_CALLS, n.wrapping_add(1));
        c.g[V0][0] = if n == 0 {
            cfg64(c, CFG_INSTANCE1)
        } else {
            cfg64(c, CFG_INSTANCE2)
        };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_human_rider(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_human_rider),
                ssx3_ee::s01::f_00146e98__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_RIDER);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_character),
                ssx3_ee::s01::f_00147398__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_CHAR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_track_peak(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_track_peak),
                ssx3_ee::s01::f_00144c78__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_PEAK);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let a0 = c.g[A0][0];
        let slot = (c.g[GP][0] as u32).wrapping_sub(NEW_RACE_INSTANCE_GP);
        c.bus.write32(slot, 0x5a5a_5a5a);
        c.g[V0][0] = a0.rotate_left(17) ^ 0x8000_0000_1234_5678;
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_game_rand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_rand),
                ssx3_ee::s06::f_00237cd8__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_RAND);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145970),
                fake_get_instance,
                prev_cell(fake_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00146E98),
                fake_get_human_rider,
                prev_cell(fake_get_human_rider),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147398),
                fake_get_character,
                prev_cell(fake_get_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144C78),
                fake_get_track_peak,
                prev_cell(fake_get_track_peak),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00237CD8),
                fake_game_rand,
                prev_cell(fake_game_rand),
            );
        });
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x80 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put32(c, GATE, MAGIC);
        install_fakes();
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    let v = c.g[V0][0];
                    c.bus.write64(RESULT, v);
                }
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    let v = c.g[V0][0];
                    c.bus.write64(RESULT, v);
                }
            }
        };
    }

    // --- BENewRaceInt_GetEventRecordTarget. ---------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: every
    // row index from -1 through 17 (including the negative i16 sign extension and row >= 14), a
    // row whose upper halfword is truncated by the signed-16 index shift, and every mode 0..11,
    // including noncanonical high-word modes 0/4/5/6/7/8 whose whole-64 compares differ from the
    // invalid low-word check.

    pair!(
        old_event_record_target,
        new_event_record_target,
        ssx3_ee::s01::f_001456a0__generated,
        a_benew_race_int_get_event_record_target
    );

    #[test]
    fn benew_race_int_get_event_record_target_boundary() {
        fakes::boundary_mapped(
            old_event_record_target,
            new_event_record_target,
            360,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_56a0);
                for idx in -1i32..=20 {
                    let at = (0x0044_0e80i32 + idx * 4 + 2) as u32;
                    c.bus.write16(at, (r.next_u32() & 0xffff) as u16);
                }
                let rows = [
                    0u64,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    13,
                    14,
                    15,
                    16,
                    17,
                    0x0005_0003,
                    0xffff_ffff_ffff_ffff,
                ];
                let modes = [
                    0u64,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    0x1_0000_0000,
                    0x1_0000_0004,
                    0x1_0000_0005,
                    0x1_0000_0006,
                    0x1_0000_0007,
                    0x1_0000_0008,
                ];
                let row = rows[(seed as usize) % rows.len()];
                let mode = modes[(seed as usize / rows.len()) % modes.len()];
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = row;
                c.g[A2][0] = mode;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BENewRaceInt_GetPeakRivalCharacter. --------------------------------------------------
    // Branches: both GetInstance calls (distinct whole-64 answers), human-rider and character
    // forwarding; whole-64 peak values 0, 1, 2, 3, -1 and high-word variants; whole-64 character
    // values matching and not matching each pair (including high-word-only differences); the
    // selected-track word read after the earlier calls; unwinds at each of the five call
    // positions.

    pair!(
        old_peak_rival,
        new_peak_rival,
        ssx3_ee::s01::f_00145750__generated,
        a_benew_race_int_get_peak_rival_character
    );

    #[test]
    fn benew_race_int_get_peak_rival_character_boundary() {
        fakes::boundary(old_peak_rival, new_peak_rival, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_5750);
            let peaks = [0u64, 1, 2, 3, u64::MAX, 0x1_0000_0000, 0x1_0000_0002];
            let chars = [
                3u64,
                7,
                8,
                0,
                0x1_0000_0003,
                0xdead_beef_0000_0007,
                0xffff_ffff_0000_0008,
                0x1234_5678_9abc_def0,
            ];
            let peak = peaks[(seed as usize) % peaks.len()];
            let character = chars[((seed as usize) / peaks.len()) % chars.len()];
            put_cfg64(c, CFG_INSTANCE1, full64(&mut r));
            put_cfg64(c, CFG_INSTANCE2, full64(&mut r));
            put_cfg64(c, CFG_RIDER, full64(&mut r));
            put_cfg64(c, CFG_CHAR, character);
            put_cfg64(c, CFG_PEAK, peak);
            let key = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, SELECTED_TRACK, key);
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, (seed / 8) % 5);
            }
            c.g[A0][0] = high_bits(&mut r, seed / 3)
                | (if seed % 11 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                })
                | (r.next_u32() as u64 & 0xffff);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewRaceInt_DestroyInstance. --------------------------------------------------------
    // Branches: singleton zero, fixture pointer, sign-extended negative and random words; GP
    // high bits ignored; the callee overwrites the slot after the load and the body clears it
    // afterwards (low word only, next word intact); the callee's whole 64-bit v0 left live; a
    // callee unwind leaves the slot as the callee wrote it.

    pair!(
        old_destroy,
        new_destroy,
        ssx3_ee::s01::f_0015bb20__generated,
        a_be_new_race_int_destroy_instance
    );

    #[test]
    fn be_new_race_int_destroy_instance_boundary() {
        fakes::boundary(old_destroy, new_destroy, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_bb20);
            let gp_hi = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[GP][0] = gp_hi | GAME_GP as u64;
            let slot = GAME_GP.wrapping_sub(NEW_RACE_INSTANCE_GP);
            let instance = match seed % 5 {
                0 => 0,
                1 => DATA + 0x10_0000,
                2 => 0x8000_1000,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, slot, instance);
            put32(c, slot + 4, 0xa5a5_a5a5);
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewRaceInt_SetNumExtraRiders. ------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // extra count zero, one, -1, high-word-only, high-word plus low word, and random; random
    // base/local words; the low-word stores to +0x38 and +0x30 and sign-extended sum return;
    // surrounding and following words stay untouched.

    pair!(
        old_extra_riders,
        new_extra_riders,
        ssx3_ee::s01::f_00144af8__generated,
        a_be_new_race_int_set_num_extra_riders
    );

    #[test]
    fn be_new_race_int_set_num_extra_riders_boundary() {
        fakes::boundary_mapped(
            old_extra_riders,
            new_extra_riders,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4af8);
                fill(c, &mut r, RACE_INFO, 0x40 / 4);
                put32(c, RACE_INFO.wrapping_add(0x40), r.next_u32());
                let extra = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x1_0000_0000,
                    4 => 0xdead_beef_ffff_ffff,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = extra;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BENewRaceInt_MapEventType. -----------------------------------------------------------
    // Branches: in-range kinds 0..16 (all 17 real jump-table words, mapping to 12/0/1/3/2); an
    // in-table unknown target through jump_out (with the loaded target in a0 and the incoming
    // argument lanes preserved); out-of-range kinds 17, 0x11, u64::MAX, a high-word-only kind,
    // and 0xffff_ffff_ffff_ffff. The old body's jump_out call is compared in the fake log.

    pair!(
        old_map_event,
        new_map_event,
        ssx3_ee::s01::f_00145870__generated,
        a_be_new_race_int_map_event_type
    );

    #[test]
    fn be_new_race_int_map_event_type_boundary() {
        const REAL: [u32; 17] = [
            0x0014_589c,
            0x0014_589c,
            0x0014_589c,
            0x0014_589c,
            0x0014_589c,
            0x0014_58a4,
            0x0014_58a4,
            0x0014_58a4,
            0x0014_58ac,
            0x0014_58ac,
            0x0014_58ac,
            0x0014_58b4,
            0x0014_58b4,
            0x0014_58b4,
            0x0014_5894,
            0x0014_5894,
            0x0014_5894,
        ];
        fakes::boundary_mapped(
            old_map_event,
            new_map_event,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5870);
                c.pc = 0x0014_5870;
                put_words(c, MAP_EVENT_TABLE, &REAL);
                let idx = if seed % 10 == 0 {
                    let out = [
                        17u64,
                        0x11,
                        u64::MAX,
                        0x1_0000_0000,
                        0xffff_ffff_ffff_ffff,
                        0xdead_beef_0000_0005,
                    ];
                    out[((seed / 10) as usize) % out.len()]
                } else {
                    let i = (seed as usize) % 17;
                    if seed % 13 == 1 {
                        put32(c, MAP_EVENT_TABLE + 4 * i as u32, UNKNOWN_MAP_TARGET);
                    }
                    i as u64
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = idx;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BENewRaceInt_GetTargetScore. ---------------------------------------------------------
    // Branches: key found at first/middle/last record and not found (unrepresentable key and
    // all-kind-mismatch); decoy record before the match with the right key and wrong kind; later
    // duplicate record that must not win; kind 0 -> 1, 1, 2, 3, -1; places 0..5 and high-word
    // variants (whole-place scale test with low-word prize offset); modes 0, 1, 2, 3, high-word
    // 0 and high-word 2, -1 (0.9/1.2/1.0 scale paths); prize extremes (0, 1, -1, 100, 32767,
    // -32768, random); random low-word values around the 200 modulus with high words set;
    // callee unwind at the random call. Event back-edges are not reached at 60 Hz.

    pair!(
        old_target_score,
        new_target_score,
        ssx3_ee::s01::f_001453d0__generated,
        a_be_new_race_int_get_target_score
    );

    #[test]
    fn be_new_race_int_get_target_score_boundary() {
        fakes::boundary(old_target_score, new_target_score, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_53d0);
            c.pc = 0x0014_53d0;
            // The old body reads its scale literals from the gp-relative `.lit4`
            // words; seed the real bit patterns so both sides compute with them.
            put32(c, GAME_GP.wrapping_sub(0x6e18), SCALE_MODE0);
            put32(c, GAME_GP.wrapping_sub(0x6e14), SCALE_RAND);
            put32(c, GAME_GP.wrapping_sub(0x6e10), SCALE_MODE2);
            fill(c, &mut r, SCORE_TABLE, SCORE_COUNT * SCORE_STRIDE / 4);

            let not_found_key = seed % 9 == 7;
            let not_found_kind = seed % 9 == 8;
            let found = !not_found_key && !not_found_kind;

            let key_word = if not_found_key {
                0x7fff_ffff
            } else if (seed / 4) % 2 == 0 {
                1
            } else {
                0xffff_ffff
            };
            let key_i16 = if key_word == 1 { 1u16 } else { 0xffffu16 };
            let kind_full = match (seed / 6) % 5 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => u64::MAX,
                _ => 3,
            };
            let kind_i16 = match kind_full {
                0 | 1 => 1u16,
                2 => 2,
                3 => 3,
                u64::MAX => 0xffffu16,
                _ => 0,
            };
            let match_i = match (seed / 11) % 5 {
                0 => 0u32,
                1 => 29,
                2 => 15,
                3 => 1,
                _ => ((seed / 7) % 30) as u32,
            };
            for i in 0..SCORE_COUNT {
                let entry = SCORE_TABLE.wrapping_add(i.wrapping_mul(SCORE_STRIDE));
                if found {
                    let key = if i == match_i || i == match_i.wrapping_add(1) || i + 1 == match_i {
                        key_i16
                    } else {
                        0x0007
                    };
                    let kind = if i == match_i || i == match_i.wrapping_add(1) {
                        kind_i16
                    } else if i + 1 == match_i {
                        kind_i16 ^ 1
                    } else {
                        0x0008
                    };
                    put16(c, entry, key);
                    put16(c, entry + SCORE_KIND, kind);
                } else if not_found_kind {
                    put16(c, entry, key_i16);
                    put16(c, entry + SCORE_KIND, kind_i16 ^ 0x10);
                } else {
                    put16(c, entry, 0x0002);
                    put16(c, entry + SCORE_KIND, 0x0001);
                }
            }
            if found {
                for p in 0..6u32 {
                    let prize: i16 = match (seed / (p + 3)) % 7 {
                        0 => 0,
                        1 => 1,
                        2 => -1,
                        3 => 100,
                        4 => 32767,
                        5 => -32768,
                        _ => r.next_u32() as i16,
                    };
                    put16(
                        c,
                        SCORE_TABLE + match_i * SCORE_STRIDE + SCORE_PRIZE + 2 * p,
                        prize as u16,
                    );
                }
            }

            let mode_full = match (seed / 2) % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                5 => 0x1_0000_0002,
                6 => u64::MAX,
                _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
            };
            let place_full = match (seed / 13) % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 5,
                6 => 0x1_0000_0000,
                _ => 0xdead_beef_0000_0002,
            };
            let rand_low = match (seed / 8) % 10 {
                0 => 0,
                1 => 1,
                2 => 99,
                3 => 100,
                4 => 101,
                5 => 199,
                6 => 200,
                7 => 1999,
                8 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            let rand_full = ((r.next_u32() as u64) << 32) | rand_low as u64;
            put_cfg64(c, CFG_RAND, rand_full);
            put32(c, SELECTED_TRACK, key_word);
            if found && seed % 17 == 16 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = kind_full;
            c.g[A2][0] = place_full;
            c.g[A3][0] = mode_full;
        });
    }
}
