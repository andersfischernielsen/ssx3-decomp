//! `beintreward_6` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintreward-6`): the reward unlock dispatcher, the event-result reward
//! bookkeeping and the peak-completion check from `src/be/beintreward.cpp`.
//!
//! The reward records at `0x004a6ca8` (`profile * 0x9b50 + character * 0xf88`), the medal table
//! at `0x0045aad8` (`group * 0x28 + tier * 0x0a + index * 2`), the reward state pointer at
//! `gp - 0x1e8c` and the `D_005305F9` race flag stay in guest RAM at their real layouts and are
//! reached through the named offsets below. The two `.rodata` jump tables (`0x0045a9d0` and
//! `0x0045a9f0`) are folded into typed matches on the mode word; the boundary fixtures write
//! their real words for the generated old bodies.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`, same-unit calls included, so the call logs
//! match the generated bodies'). Whole-register semantics preserved: the unlock dispatcher
//! keys on the low-word sign-extended `kind - 3` and preserves the whole `bit` lane (or its
//! low-word sign-extended `+ 10` for rider items); `IsPeakFullyCompleted` forwards the whole
//! `self`/`profile`/`context` lanes and whole answer of `IsPeakGoldComplete`; `OnEventResult`
//! keeps whole incoming lanes, the whole `GetTrackPeak` group, the whole `IsBetterPlace` /
//! `IsPeakGoalComplete` / `IsPeakFullyCompleted` / `IsRewardGranted` answers, and the low-word
//! stack round-trips of the stats/tier/money values. `OnEventResult` returns its live `v0`
//! (0, 2 or the masked flags word).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (the no-argument `BELibrary_GetInstance`
//! calls pass zero lanes), jump-table reads, and event back-edge timing in the 60 Hz boundary
//! fixtures (the checks stay at the old loop heads; native code charges no cycles). Kernel
//! services: none. No function here is held.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BEREWARD_INT_UNLOCK_POSTER: u32 = 0x0015_7fd0;
const BEREWARD_INT_UNLOCK_TRADING_CARD: u32 = 0x0015_80f8;
const BEREWARD_INT_UNLOCK_CONCEPT_ART: u32 = 0x0015_8220;
const BEREWARD_INT_UNLOCK_VIDEO: u32 = 0x0015_8470;
const BEREWARD_INT_UNLOCK_TOY: u32 = 0x0015_8348;
const BEREWARD_INT_UNLOCK_RIDER_ITEM: u32 = 0x0015_8618;

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_CHAR_PROFILE_EVENT_RECORD: u32 = 0x0015_2398;
const BEREWARD_INT_FIND_REQUIREMENT_TIER: u32 = 0x0015_a3b8;
const BEREWARD_INT_GET_TRACK_PEAK: u32 = 0x0015_a398;
const BEREWARD_INT_GET_EVENT_REWARD_POINTS: u32 = 0x0015_1040;
const BEREWARD_INT_GRANT_REWARD: u32 = 0x0015_9cd0;
const BEREWARD_INT_IS_BETTER_PLACE: u32 = 0x0015_6a60;
const BEREWARD_INT_IS_PEAK_GOAL_COMPLETE: u32 = 0x0015_7bf0;
const BEREWARD_INT_ADD_POINTS: u32 = 0x0015_9818;
const BE_RECORD_CHAR_PROFILE_EVENT_PLACE: u32 = 0x0015_2528;
const BEREWARD_INT_GRANT_MEDAL_REWARD: u32 = 0x0015_9170;
const BEREWARD_INT_IS_PEAK_FULLY_COMPLETED: u32 = 0x0015_77e0;
const BEREWARD_INT_IS_REWARD_GRANTED: u32 = 0x0015_a2e0;
const BEREWARD_INT_GET_EVENT_BEST_PLACE: u32 = 0x0015_8910;
const FUNC_001E_1DD0: u32 = 0x001e_1dd0;
const FUNC_001E_1C10: u32 = 0x001e_1c10;
const FUNC_001E_2370: u32 = 0x001e_2370;

const BEREWARD_INT_IS_PEAK_GOLD_COMPLETE: u32 = 0x0015_7920;
const BESCORE_INT_GET_RECORD_LEVEL: u32 = 0x0015_52b0;

// --- Guest data, constants and field offsets. --------------------------------------------------

const REWARD_RECORD_BASE: u32 = 0x004a_6ca8;
const REWARD_PROFILE_STRIDE: u32 = 0x9b50;
const REWARD_CHAR_STRIDE: u32 = 0x0f88;
const REWARD_RECORD_FLAGS: u32 = 0x278;
const MEDAL_TABLE: u32 = 0x0045_aad8;
const MEDAL_GROUP_STRIDE: u32 = 0x28;
const MEDAL_TIER_STRIDE: u32 = 0x0a;
const RACE_FLAG_B49: u32 = 0x0053_05f9;

const REWARD_STATE_GP: u32 = 0x1e8c;
const REWARD_STATE_MONEY: u32 = 0x10;
const REWARD_STATE_MEDAL: u32 = 0x14;
const REWARD_INTERFACE_KIND: u32 = 0x0b;

const RIDER_ITEM_BIT_BIAS: u32 = 0x0a;
const UNLOCK_KIND_FIRST: u32 = 3;

const MEDAL_GROUP_EVENT_HEAD: u32 = 0x0015_9550;

const CLEAR_A_TIER0: [u64; 3] = [
    0xffff_ffff_ffff_ffbf,
    0xffff_ffff_ffff_ff7f,
    0xffff_ffff_ffff_feff,
];
const CLEAR_A_TIER_N: [u64; 3] = [
    0xffff_ffff_ffff_fdff,
    0xffff_ffff_ffff_fbff,
    0xffff_ffff_ffff_f7ff,
];
const CLEAR_B_TIER0: [u64; 3] = [
    0xffff_ffff_ffff_bfff,
    0xffff_ffff_ffff_7fff,
    0xffff_ffff_fffe_ffff,
];
const CLEAR_B_TIER_N: [u64; 3] = [
    0xffff_ffff_fffd_ffff,
    0xffff_ffff_fffb_ffff,
    0xffff_ffff_fff7_ffff,
];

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

/// The address of the character record `profileLib[profile][character]`, sign-extended as the
/// old `mult` + `addu` chain leaves it.
#[inline]
fn reward_record(profile: u64, character: u64) -> u64 {
    sx(REWARD_RECORD_BASE
        .wrapping_add((profile as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(REWARD_CHAR_STRIDE)))
}

/// Clear the flags bits selected by `tier` (zero or nonzero) and the whole-64-bit `group`.
fn flags_mask(tier: u64, group: u64, tier0: &[u64; 3], other: &[u64; 3]) -> Option<u64> {
    let masks = if tier == 0 { tier0 } else { other };
    match group {
        0 => Some(masks[0]),
        1 => Some(masks[1]),
        2 => Some(masks[2]),
        _ => None,
    }
}

// --- BERewardInt_UnlockReward (0x00157f20). ---------------------------------------------------

/// `int BERewardInt_UnlockReward(self, a1, a2, kind, bit, give)` (0x157f20): dispatch kinds
/// 3..=8 to the poster, trading-card, concept-art, video, toy and rider-item unlock bodies;
/// return 0 for any other kind. The range check and the switch key on the low-word
/// sign-extended `kind - 3`; the whole `self`/`a1`/`a2`/`bit` lanes are preserved (rider items
/// receive the low-word sign-extended `bit + 10`) and `give` moves from `t1` to `t0`.
pub fn be_reward_int_unlock_reward(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    kind: u64,
    bit: u64,
    give: u64,
) -> R<u64> {
    let index = (kind as u32).wrapping_sub(UNLOCK_KIND_FIRST);
    let target = match index {
        0 => BEREWARD_INT_UNLOCK_POSTER,
        1 => BEREWARD_INT_UNLOCK_TRADING_CARD,
        2 => BEREWARD_INT_UNLOCK_CONCEPT_ART,
        3 => BEREWARD_INT_UNLOCK_VIDEO,
        4 => BEREWARD_INT_UNLOCK_TOY,
        5 => BEREWARD_INT_UNLOCK_RIDER_ITEM,
        _ => return Ok(0),
    };
    let bit_arg = if index == 5 {
        sx((bit as u32).wrapping_add(RIDER_ITEM_BIT_BIAS))
    } else {
        bit
    };
    call_full(c, target, [this, a1, a2, bit_arg, give, 0, 0, 0])
}

// --- BERewardInt_OnEventResult (0x001591e8). -------------------------------------------------

/// `void BERewardInt_OnEventResult(self, profile, charID, mode, event, medal)` (0x1591e8): the
/// reward bookkeeping after an event result. It looks up the character's score record, the
/// track's tier and peak group, the cash reward for the medal, grants the "first medal" award
/// or the peak foreshadow messages, awards cash (halved when the medal is no improvement) and
/// the trophy, records the place, grants the mountain-conquered award, stores the last medal
/// and cash for the result screen, and clears the record flag bits of the group's tier. Returns
/// the live `v0` the old body leaves (0, 2, or the masked flags word).
pub fn beint_reward_on_event_result(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    char_id: u64,
    mode: u64,
    event: u64,
    medal: u64,
) -> R<u64> {
    let record = reward_record(profile, char_id);

    let library = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let interface = call_full(
        c,
        BELIBRARY_GET_INTERFACE,
        [library, REWARD_INTERFACE_KIND as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let score = sx(interface as u32);

    let stats = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD,
        [record, event, mode, 0, 0, 0, 0, 0],
    )? as u32;
    let tier_word = call_full(
        c,
        BEREWARD_INT_FIND_REQUIREMENT_TIER,
        [this, mode, event, 0, 0, 0, 0, 0],
    )? as u32;
    let tier = sx(tier_word);
    let mut group = call_full(
        c,
        BEREWARD_INT_GET_TRACK_PEAK,
        [this, event, 0, 0, 0, 0, 0, 0],
    )?;

    // `oldMedal` is loaded from the stats record here, before the following calls.
    let old_medal = c.lb(stats.wrapping_add(1));

    if mode == 6 || mode == 9 {
        group = 0;
    } else if mode == 7 || mode == 10 {
        group = 1;
    } else if mode == 8 || mode == 11 {
        group = 2;
    }

    let money = call_full(
        c,
        BEREWARD_INT_GET_EVENT_REWARD_POINTS,
        [score, medal, event, mode, 0, 0, 0, 0],
    )?;
    let mut money_word = money as u32;

    let bit = if mode < 0x0e {
        match mode {
            0..=3 => sx((group as u32).wrapping_add(0x11)),
            4 => sx((group as u32).wrapping_add(0x14)),
            5 => sx((group as u32).wrapping_add(0x17)),
            6..=8 => sx((group as u32).wrapping_add(0x1a)),
            9..=11 => sx((group as u32).wrapping_add(0x1d)),
            _ => u64::MAX,
        }
    } else {
        u64::MAX
    };

    if medal < 2 {
        let count = c.lhu(stats.wrapping_add(2));
        if count == 0 {
            call_full(
                c,
                BEREWARD_INT_GRANT_REWARD,
                [this, profile, char_id, bit, 0, 0, 0, 0],
            )?;
        }
    } else if sx((mode as u32).wrapping_sub(6)) < 0x06 && c.lb(RACE_FLAG_B49) == 0 {
        if medal == 3 {
            call_full(c, FUNC_001E_1DD0, [group, mode, 0, 0, 0, 0, 0, 0])?;
        } else if medal == 2 {
            call_full(c, FUNC_001E_1DD0, [group, mode, 1, 0, 0, 0, 0, 0])?;
        }
    }

    let better = call_full(
        c,
        BEREWARD_INT_IS_BETTER_PLACE,
        [this, old_medal, medal, 0, 0, 0, 0, 0],
    )?;
    if better != 0 {
        let had = call_full(
            c,
            BEREWARD_INT_IS_PEAK_GOAL_COMPLETE,
            [this, profile, char_id, group, tier, 0, 0, 0],
        )?;
        call_full(
            c,
            BEREWARD_INT_ADD_POINTS,
            [this, profile, char_id, sx(money_word), 0, 0, 0, 0],
        )?;
        call_full(
            c,
            BE_RECORD_CHAR_PROFILE_EVENT_PLACE,
            [record, event, mode, medal, 0, 0, 0, 0],
        )?;
        let goal = call_full(
            c,
            BEREWARD_INT_IS_PEAK_GOAL_COMPLETE,
            [this, profile, char_id, group, tier, 0, 0, 0],
        )?;
        if goal != 0 && had == 0 {
            call_full(
                c,
                BEREWARD_INT_GRANT_MEDAL_REWARD,
                [this, profile, char_id, group, tier, 0, 0, 0],
            )?;
        }
    } else {
        call_full(
            c,
            BE_RECORD_CHAR_PROFILE_EVENT_PLACE,
            [record, event, mode, medal, 0, 0, 0, 0],
        )?;
        money_word = (sx(money_word) as u32) >> 1;
        call_full(
            c,
            BEREWARD_INT_ADD_POINTS,
            [this, profile, char_id, sx(money_word), 0, 0, 0, 0],
        )?;
    }

    let fully = call_full(
        c,
        BEREWARD_INT_IS_PEAK_FULLY_COMPLETED,
        [this, profile, char_id, 0, 0, 0, 0, 0],
    )?;
    if fully != 0 {
        let granted = call_full(
            c,
            BEREWARD_INT_IS_REWARD_GRANTED,
            [this, profile, char_id, 0, 0, 0, 0, 0],
        )?;
        if granted == 0 {
            call_full(
                c,
                BEREWARD_INT_GRANT_REWARD,
                [this, profile, char_id, 0, 0, 0, 0, 0],
            )?;
        }
    }

    let state = c.lw((c.g[GP][0] as u32).wrapping_sub(REWARD_STATE_GP));
    let state_at = state as u32;
    c.sw(state_at.wrapping_add(REWARD_STATE_MEDAL), medal);
    c.sw(state_at.wrapping_add(REWARD_STATE_MONEY), sx(money_word));

    let better_state = call_full(
        c,
        BEREWARD_INT_IS_BETTER_PLACE,
        [this, u64::MAX, medal, 0, 0, 0, 0, 0],
    )?;
    if better_state == 0 {
        return Ok(0);
    }

    let mut offset = tier_word
        .wrapping_mul(MEDAL_TIER_STRIDE)
        .wrapping_add((group as u32).wrapping_mul(MEDAL_GROUP_STRIDE));
    let mut count = 0u64;
    let mut any = false;
    let mut ok_a = true;
    let mut ok_b = true;
    loop {
        let entry = MEDAL_TABLE.wrapping_add(offset);
        let track = c.lb(entry);
        let kind = c.lb(entry.wrapping_add(1));
        if track == u64::MAX {
            if c.lb(RACE_FLAG_B49) == 0 {
                call_full(c, FUNC_001E_1C10, [group, 0, 0, 0, 0, 0, 0, 0])?;
            }
            break;
        }
        if (track as u32).wrapping_sub(4) < 2 {
            any = true;
            let place = call_full(
                c,
                BEREWARD_INT_GET_EVENT_BEST_PLACE,
                [this, profile, char_id, track, kind, 0, 0, 0],
            )?;
            let better = call_full(
                c,
                BEREWARD_INT_IS_BETTER_PLACE,
                [this, u64::MAX, place, 0, 0, 0, 0, 0],
            )?;
            if better == 0 {
                ok_b = false;
                break;
            }
        } else {
            let place = call_full(
                c,
                BEREWARD_INT_GET_EVENT_BEST_PLACE,
                [this, profile, char_id, track, kind, 0, 0, 0],
            )?;
            let better = call_full(
                c,
                BEREWARD_INT_IS_BETTER_PLACE,
                [this, u64::MAX, place, 0, 0, 0, 0, 0],
            )?;
            if better == 0 {
                if !any {
                    if c.lb(RACE_FLAG_B49) == 0 {
                        call_full(c, FUNC_001E_1C10, [group, 0, 0, 0, 0, 0, 0, 0])?;
                    }
                    ok_a = false;
                    ok_b = false;
                }
                break;
            }
        }
        count = sx((count as u32).wrapping_add(1));
        offset = offset.wrapping_add(2);
        if (count as i64) < 5 {
            if event_due(c) {
                deliver_event_here(c, MEDAL_GROUP_EVENT_HEAD);
            }
            continue;
        }
        break;
    }

    let flags_at = (record as u32).wrapping_add(REWARD_RECORD_FLAGS);
    if ok_a {
        if let Some(mask) = flags_mask(tier, group, &CLEAR_A_TIER0, &CLEAR_A_TIER_N) {
            let flags = c.ld(flags_at) & mask;
            c.sd(flags_at, flags);
        }
        if c.lb(RACE_FLAG_B49) == 0 {
            call_full(c, FUNC_001E_2370, [group, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    if !ok_b {
        return Ok(0);
    }
    match flags_mask(tier, group, &CLEAR_B_TIER0, &CLEAR_B_TIER_N) {
        Some(mask) => {
            let flags = c.ld(flags_at) & mask;
            c.sd(flags_at, flags);
            Ok(flags)
        }
        None => Ok(2),
    }
}

// --- BERewardInt_IsPeakFullyCompleted (0x001577e0). ------------------------------------------

/// `bool BERewardInt_IsPeakFullyCompleted(self, context, arg2)` (0x1577e0): true when all three
/// peak medals pass `BERewardInt_IsPeakGoldComplete(self, context, arg2, i)` and the eight
/// highlight levels of the score interface sum to at least 24.
pub fn oc1600_is_peak_fully_completed(c: &mut Cpu, this: u64, context: u64, arg2: u64) -> R<u64> {
    let mut index = 0u64;
    loop {
        let gold = call_full(
            c,
            BEREWARD_INT_IS_PEAK_GOLD_COMPLETE,
            [this, context, arg2, index, 0, 0, 0, 0],
        )?;
        let passed = gold != 0;
        index = sx((index as u32).wrapping_add(1));
        if !passed {
            return Ok(0);
        }
        if (index as i64) < 3 {
            if event_due(c) {
                deliver_event_here(c, 0x0015_7810);
            }
            continue;
        }
        break;
    }

    let library = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let score = call_full(c, BELIBRARY_GET_INTERFACE, [library, 8, 0, 0, 0, 0, 0, 0])?;

    let mut index = 0u64;
    let mut total = 0u64;
    loop {
        let level = call_full(
            c,
            BESCORE_INT_GET_RECORD_LEVEL,
            [score, index, 0, 0, 0, 0, 0, 0],
        )?;
        index = sx((index as u32).wrapping_add(1));
        total = sx((total as u32).wrapping_add(level as u32));
        if (index as i64) < 8 {
            if event_due(c) {
                deliver_event_here(c, 0x0015_7860);
            }
            continue;
        }
        let passed = ((total as i64) < 24) as u64;
        return Ok(passed ^ 1);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, value: u64) {
    c.g[V0][0] = value;
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(value) = r {
        done_u64(c, ra, value);
    }
}

fn a_be_reward_int_unlock_reward(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_unlock_reward(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64_result(c, ra, r);
}

fn a_beint_reward_on_event_result(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = beint_reward_on_event_result(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64_result(c, ra, r);
}

fn a_oc1600_is_peak_fully_completed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = oc1600_is_peak_fully_completed(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64_result(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_7f20,
        a_be_reward_int_unlock_reward,
        "BERewardInt_UnlockReward",
    ),
    (
        0x0015_91e8,
        a_beint_reward_on_event_result,
        "BERewardInt_OnEventResult",
    ),
    (
        0x0015_77e0,
        a_oc1600_is_peak_fully_completed,
        "BERewardInt_IsPeakFullyCompleted",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintreward_6`).
    const GATE: u32 = DATA + 0x31c0;
    const MAGIC: u32 = 0x5e23_001d;

    /// Private fixture range: DATA + 0xe0_0000 .. DATA + 0xe4_0000.
    const BASE: u32 = DATA + 0xe0_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;

    const CFG_CALL_INDEX: u32 = CFG + 0x000;
    const CFG_UNWIND: u32 = CFG + 0x004;
    const CFG_STATS: u32 = CFG + 0x008;
    const CFG_INSTANCE: u32 = CFG + 0x010;
    const CFG_INTERFACE: u32 = CFG + 0x018;
    const CFG_GOLD: u32 = CFG + 0x020;
    const CFG_LEVELS: u32 = CFG + 0x040;
    const CFG_RET: u32 = CFG + 0x080;
    const CFG_UNLOCK_RET: u32 = CFG + 0x180;
    const CFG_UNLOCK_LOG: u32 = CFG + 0x188;
    const CFG_T0_LOG: u32 = CFG + 0x1c0;

    const STATS: u32 = BASE + 0x1000;
    const STATE: u32 = BASE + 0x2000;
    const IFACE: u32 = BASE + 0x3000;

    const UNLOCK_JUMP_TABLE: u32 = 0x0045_a9d0;
    const UNLOCK_JUMP_TABLE_WORDS: [u32; 6] = [
        0x0015_7f5c,
        0x0015_7f6c,
        0x0015_7f7c,
        0x0015_7f8c,
        0x0015_7f9c,
        0x0015_7fac,
    ];
    const EVENT_JUMP_TABLE: u32 = 0x0045_a9f0;
    const EVENT_JUMP_TABLE_WORDS: [u32; 14] = [
        0x0015_932c,
        0x0015_932c,
        0x0015_932c,
        0x0015_932c,
        0x0015_9334,
        0x0015_933c,
        0x0015_9344,
        0x0015_9344,
        0x0015_9344,
        0x0015_934c,
        0x0015_934c,
        0x0015_934c,
        0x0015_9350,
        0x0015_9350,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x400 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put32(c, GATE, MAGIC);
        install_fakes();
        r
    }

    /// The next gated call: increments the call index and unwinds at the configured index.
    fn next_call(c: &mut Cpu) -> Option<u32> {
        let n = c.bus.read32(CFG_CALL_INDEX);
        c.bus.write32(CFG_CALL_INDEX, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            return None;
        }
        Some(n)
    }

    fn finish(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn shaped_answer(word: u64) -> u64 {
        match word & 3 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            _ => word | 1,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! fake_callee {
        ($name:ident, $shard:ident, $gen:ident, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                ($body)(c);
            }
        };
    }

    fn unlock_answer(c: &mut Cpu, slot: u32) {
        put64(c, CFG_UNLOCK_LOG + 8 * slot, c.g[T0][0]);
        let answer = c.bus.read64(CFG_UNLOCK_RET);
        finish(c, answer);
    }

    fake_callee!(fake_00157fd0, s01, f_00157fd0__generated, |c: &mut Cpu| {
        unlock_answer(c, 0)
    });
    fake_callee!(fake_001580f8, s01, f_001580f8__generated, |c: &mut Cpu| {
        unlock_answer(c, 1)
    });
    fake_callee!(fake_00158220, s01, f_00158220__generated, |c: &mut Cpu| {
        unlock_answer(c, 2)
    });
    fake_callee!(fake_00158470, s01, f_00158470__generated, |c: &mut Cpu| {
        unlock_answer(c, 3)
    });
    fake_callee!(fake_00158348, s01, f_00158348__generated, |c: &mut Cpu| {
        unlock_answer(c, 4)
    });
    fake_callee!(fake_00158618, s01, f_00158618__generated, |c: &mut Cpu| {
        unlock_answer(c, 5)
    });

    fake_callee!(fake_0014dc80, s01, f_0014dc80__generated, |c: &mut Cpu| {
        if next_call(&mut *c).is_some() {
            let v = c.bus.read64(CFG_INSTANCE);
            finish(c, v);
        }
    });
    fake_callee!(fake_0014dd58, s01, f_0014dd58__generated, |c: &mut Cpu| {
        if next_call(&mut *c).is_some() {
            let v = c.bus.read64(CFG_INTERFACE);
            finish(c, v);
        }
    });
    fake_callee!(fake_00152398, s01, f_00152398__generated, |c: &mut Cpu| {
        if next_call(&mut *c).is_some() {
            let v = c.bus.read64(CFG_STATS);
            finish(c, v);
        }
    });
    fake_callee!(fake_0015a3b8, s01, f_0015a3b8__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, (word & 0xffff_ffff_0000_0000) | (word & 1));
        }
    });
    fake_callee!(fake_0015a398, s01, f_0015a398__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            let v = match word & 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x0000_0001_0000_0000,
                4 => 0x0000_0002_0000_0001,
                5 => 0xffff_ffff_0000_0002,
                6 => 0xdead_beef_0000_0000,
                _ => 0x0000_0000_0000_0002,
            };
            finish(c, v);
        }
    });
    fake_callee!(fake_00151040, s01, f_00151040__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_00159cd0, s01, f_00159cd0__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_00156a60, s01, f_00156a60__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, shaped_answer(word));
        }
    });
    fake_callee!(fake_00157bf0, s01, f_00157bf0__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            c.bus.write64(CFG_T0_LOG + 8 * (n & 31), c.g[T0][0]);
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, shaped_answer(word));
        }
    });
    fake_callee!(fake_00159818, s01, f_00159818__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_00152528, s01, f_00152528__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_00159170, s01, f_00159170__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            c.bus.write64(CFG_T0_LOG + 8 * (n & 31), c.g[T0][0]);
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_001577e0, s01, f_001577e0__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, shaped_answer(word));
        }
    });
    fake_callee!(fake_0015a2e0, s01, f_0015a2e0__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, shaped_answer(word));
        }
    });
    fake_callee!(fake_00158910, s01, f_00158910__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            c.bus.write64(CFG_T0_LOG + 8 * (n & 31), c.g[T0][0]);
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_001e1dd0, s04, f_001e1dd0__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_001e1c10, s04, f_001e1c10__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });
    fake_callee!(fake_001e2370, s04, f_001e2370__generated, |c: &mut Cpu| {
        if let Some(n) = next_call(&mut *c) {
            let word = c.bus.read64(CFG_RET + 8 * (n & 31));
            finish(c, word);
        }
    });

    fake_callee!(fake_00157920, s01, f_00157920__generated, |c: &mut Cpu| {
        if next_call(&mut *c).is_some() {
            let i = c.g[A3][0] as u32;
            let v = if i < 3 {
                c.bus.read64(CFG_GOLD + 8 * i)
            } else {
                0
            };
            finish(c, v);
        }
    });
    fake_callee!(fake_001552b0, s01, f_001552b0__generated, |c: &mut Cpu| {
        if next_call(&mut *c).is_some() {
            let i = (c.g[A1][0] as u32) & 7;
            let v = c.bus.read64(CFG_LEVELS + 8 * i);
            finish(c, v);
        }
    });

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157FD0),
                fake_00157fd0,
                prev_cell(fake_00157fd0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001580F8),
                fake_001580f8,
                prev_cell(fake_001580f8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158220),
                fake_00158220,
                prev_cell(fake_00158220),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158470),
                fake_00158470,
                prev_cell(fake_00158470),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158348),
                fake_00158348,
                prev_cell(fake_00158348),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158618),
                fake_00158618,
                prev_cell(fake_00158618),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_0014dc80,
                prev_cell(fake_0014dc80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_0014dd58,
                prev_cell(fake_0014dd58),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00152398),
                fake_00152398,
                prev_cell(fake_00152398),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A3B8),
                fake_0015a3b8,
                prev_cell(fake_0015a3b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A398),
                fake_0015a398,
                prev_cell(fake_0015a398),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151040),
                fake_00151040,
                prev_cell(fake_00151040),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159CD0),
                fake_00159cd0,
                prev_cell(fake_00159cd0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156A60),
                fake_00156a60,
                prev_cell(fake_00156a60),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157BF0),
                fake_00157bf0,
                prev_cell(fake_00157bf0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159818),
                fake_00159818,
                prev_cell(fake_00159818),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00152528),
                fake_00152528,
                prev_cell(fake_00152528),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159170),
                fake_00159170,
                prev_cell(fake_00159170),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001577E0),
                fake_001577e0,
                prev_cell(fake_001577e0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A2E0),
                fake_0015a2e0,
                prev_cell(fake_0015a2e0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158910),
                fake_00158910,
                prev_cell(fake_00158910),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E1DD0),
                fake_001e1dd0,
                prev_cell(fake_001e1dd0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E1C10),
                fake_001e1c10,
                prev_cell(fake_001e1c10),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E2370),
                fake_001e2370,
                prev_cell(fake_001e2370),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157920),
                fake_00157920,
                prev_cell(fake_00157920),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001552B0),
                fake_001552b0,
                prev_cell(fake_001552b0),
            );
        });
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    // --- BERewardInt_UnlockReward. -------------------------------------------------------------
    // Branches: each kind 3..=8 dispatches to its unlock callee; low kinds 0..2 and 9..0xffffffff
    // return 0; high-word kind bits are ignored by the low-word range check; high-word bit bits
    // are forwarded whole for kinds 3..7 and sign-extended with +10 for kind 8; `give` is
    // forwarded from t1 to t0 (journaled); whole return value compared. Unwinds: none.

    pair!(
        old_be_reward_int_unlock_reward,
        new_be_reward_int_unlock_reward,
        ssx3_ee::s01::f_00157f20__generated,
        a_be_reward_int_unlock_reward
    );

    #[test]
    fn be_reward_int_unlock_reward_boundary() {
        fakes::boundary(
            old_be_reward_int_unlock_reward,
            new_be_reward_int_unlock_reward,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7f20);
                for (i, w) in UNLOCK_JUMP_TABLE_WORDS.into_iter().enumerate() {
                    put32(c, UNLOCK_JUMP_TABLE + 4 * i as u32, w);
                }
                put64(c, CFG_UNLOCK_RET, full64(&mut r));
                let low_kind =
                    [3u32, 4, 5, 6, 7, 8, 2, 9, 0, 0xffff_ffff, 3, 8][(seed % 12) as usize];
                let high = if seed % 3 == 0 {
                    full64(&mut r) & 0xffff_ffff_0000_0000
                } else {
                    0
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = high | low_kind as u64;
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
            },
        );
    }

    // --- BERewardInt_OnEventResult. ------------------------------------------------------------
    // Branches: every mode 0..=14 (and high-bit modes), every medal 0..=4 (and high-bit medals),
    // both D_005305F9 settings, stats counts zero/nonzero, medal<2 grant, mode 6..=11
    // foreshadow for medals 2/3, better/not-better place (both AddPoints and RecordPlace and
    // the halved cash), second goal complete/had flag, IsPeakFullyCompleted and
    // IsRewardGranted branches, the reward-state stores, the final IsBetterPlace gate, all five
    // medal-table entries (track -1, 4/5, other; better/not-better; any set/clear), the
    // loop-count stop, flag clearing for groups 0/1/2/other and tier zero/nonzero (all twelve
    // masks), and the live v0 values 0/2/masked flags. Callees use deterministic scripted
    // per-call 64-bit answers (shaped to hit both zero/high-word-only/nonzero); unwinds at a
    // scheduled call index on some seeds.

    pair!(
        old_beint_reward_on_event_result,
        new_beint_reward_on_event_result,
        ssx3_ee::s01::f_001591e8__generated,
        a_beint_reward_on_event_result
    );

    #[test]
    fn beint_reward_on_event_result_boundary() {
        fakes::boundary(
            old_beint_reward_on_event_result,
            new_beint_reward_on_event_result,
            450,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_91e8);
                for (i, w) in EVENT_JUMP_TABLE_WORDS.into_iter().enumerate() {
                    put32(c, EVENT_JUMP_TABLE + 4 * i as u32, w);
                }
                for i in 0..32u32 {
                    put64(c, CFG_RET + 8 * i, full64(&mut r));
                }
                for i in 0..8u32 {
                    put32(c, STATS + 4 * i, 0);
                    put32(c, STATE + 4 * i, 0);
                }
                let tracks = [0xffu8, 0, 1, 2, 3, 4, 5, 6, 0xff];
                for i in 0..0x78u32 {
                    let b = if i % 2 == 0 {
                        tracks[(r.next_u32() % 9) as usize]
                    } else {
                        (r.next_u32() % 4) as u8
                    };
                    c.bus.write8(MEDAL_TABLE + i, b);
                }
                put32(c, GAME_GP.wrapping_sub(REWARD_STATE_GP), STATE);
                c.bus.write8(
                    STATS + 1,
                    [0xff, 0, 1, 2, 3, 4][(r.next_u32() % 6) as usize],
                );
                c.bus.write16(STATS + 2, if seed % 3 == 0 { 0 } else { 2 });
                put64(
                    c,
                    CFG_STATS,
                    (full64(&mut r) & 0xffff_ffff_0000_0000) | STATS as u64,
                );
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_INTERFACE, full64(&mut r));

                let profile_low = (seed % 3) as u32;
                let char_low = ((seed / 3) % 3) as u32;
                let mode_low = (seed % 15) as u32;
                let medal_low = ((seed / 15) % 5) as u32;
                let profile_full = (full64(&mut r) & 0xffff_ffff_0000_0000) | profile_low as u64;
                let char_full = (full64(&mut r) & 0xffff_ffff_0000_0000) | char_low as u64;
                let mode_full = if seed % 6 == 0 {
                    (full64(&mut r) & 0xffff_ffff_0000_0000) | mode_low as u64
                } else {
                    mode_low as u64
                };
                let event_full = full64(&mut r);
                let medal_full = if seed % 5 == 0 {
                    (full64(&mut r) & 0xffff_ffff_0000_0000) | medal_low as u64
                } else {
                    medal_low as u64
                };
                c.bus.write8(RACE_FLAG_B49, ((seed / 75) % 2) as u8);
                let record = REWARD_RECORD_BASE
                    .wrapping_add(profile_low.wrapping_mul(REWARD_PROFILE_STRIDE))
                    .wrapping_add(char_low.wrapping_mul(REWARD_CHAR_STRIDE));
                put64(c, record + REWARD_RECORD_FLAGS, full64(&mut r));
                if seed % 23 == 17 {
                    put32(c, CFG_UNWIND, (r.next_u32() % 12) as u32);
                }
                c.pc = 0x0015_91e8;
                c.g[A0][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | IFACE as u64;
                c.g[A1][0] = profile_full;
                c.g[A2][0] = char_full;
                c.g[A3][0] = mode_full;
                c.g[T0][0] = event_full;
                c.g[T1][0] = medal_full;
            },
        );
    }

    // --- BERewardInt_IsPeakFullyCompleted. -----------------------------------------------------
    // Branches: gold fails at index 0, 1 or 2 (zero answer), all three nonzero (including
    // high-word-only nonzero), then the eight record-level calls: sums 0, 24, 40, high-word-only
    // levels (low zero) and a negative sign-extended 32-bit level sum; whole self/context/arg2
    // lanes and whole score-interface lanes forwarded; whole return value (0/1) compared.

    pair!(
        old_oc1600_is_peak_fully_completed,
        new_oc1600_is_peak_fully_completed,
        ssx3_ee::s01::f_001577e0__generated,
        a_oc1600_is_peak_fully_completed
    );

    #[test]
    fn oc1600_is_peak_fully_completed_boundary() {
        fakes::boundary(
            old_oc1600_is_peak_fully_completed,
            new_oc1600_is_peak_fully_completed,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_77e0);
                let case = seed % 8;
                let gold = match case {
                    0 => [0u64, 0xdead_beef_0000_0001, 1],
                    1 => [0xdead_beef_0000_0000, 0, 1],
                    2 => [1, 0x0000_0001_0000_0000, 0],
                    _ => [0x0000_0001_0000_0000, 1, 0xffff_ffff_0000_0001],
                };
                for i in 0..3u32 {
                    put64(c, CFG_GOLD + 8 * i, gold[i as usize]);
                }
                let levels: [u64; 8] = match case {
                    3 => [0; 8],
                    4 => [3; 8],
                    5 => [5; 8],
                    6 => [0xdead_beef_0000_0000; 8],
                    7 => {
                        let mut l = [0u64; 8];
                        l[0] = 0x0000_0000_8000_0000;
                        l
                    }
                    _ => {
                        let mut l = [0u64; 8];
                        for x in &mut l {
                            *x = full64(&mut r);
                        }
                        l
                    }
                };
                for i in 0..8u32 {
                    put64(c, CFG_LEVELS + 8 * i, levels[i as usize]);
                }
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_INTERFACE, full64(&mut r));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
        );
    }
}
