//! `beintreward_5` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintreward-5`): the random bolt/reward pickers, the peak-gold query, the
//! video/rider-item unlock helpers, the points-award chain, the requirement-tier search and the
//! rewards-file load wrapper from `src/be/beintreward.cpp`.
//!
//! The reward record array at `0x004a6ca8` (`profile * 0x9b50 + character * 0xf88`, lookup table
//! pointer at `+0x288`, item flag halfwords at `+0x290 + index * 4`, unlock bits at `+0xf30`,
//! `+0xf36`, `+0xf45`, `+0xf52`, `+0xf53`), the reward log at `0x004c3ef0`, the rewards-file
//! pointer at `0x004c3e98`, the peak-medal table at `0x0045aad8`, the locked-reward switch table
//! at `0x0045a950` and the `gp - 0x1e90` earnings threshold stay in guest RAM at their real
//! addresses and layouts, reached through the named offsets below. Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (`a0`..`a3`, `t0`..`t3`, same-unit calls included, so the call logs match the generated
//! bodies'). Whole incoming lanes the old bodies compare or forward (`character` to the bolt
//! lookups, the unlock `index`/`award`, the player `this`/`profile`/`character`/`points` lanes,
//! the requirement event/location and the locked-reward `kind`) are kept whole; 32-bit field
//! arithmetic uses the low word. The locked-reward switch reads its jump-table word from guest
//! memory and leaves through `jump_out` with the loaded word in `a0` for an unknown target.
//!
//! Floats: none. Kernel services: none. No function here is held.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! private `before[3]` stack array of `BERewardInt_AddPoints` (written and read only by that
//! function; kept in Rust), stale argument registers for callees that ignore them, and event
//! back-edge timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::bolt_slot;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;
const BX_RAND: u32 = 0x0031_77f0;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const REWARD_SET_BIT: u32 = 0x0015_73f0;
const REWARD_GET_REWARDS_FILE: u32 = 0x0015_a478;
const ECON_SPEND_MONEY: u32 = 0x0015_0b48;
const ECON_GET_MONEY: u32 = 0x0015_0928;
const ECON_GET_TOTAL_EARNED: u32 = 0x0015_09c0;
const ECON_ADD_MONEY: u32 = 0x0015_0a90;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const REWARD_ADD_POINTS: u32 = 0x0015_9818;
const REWARD_IS_PEAK_GOAL_COMPLETE: u32 = 0x0015_7bf0;
const REWARD_GET_NEXT_POINTS_THRESHOLD: u32 = 0x0015_8be0;
const REWARD_GRANT_MEDAL_REWARD: u32 = 0x0015_9170;
const REWARD_GET_COLLECTIBLE_TIER: u32 = 0x0015_89b0;
const REWARD_GET_MISSION_TIER: u32 = 0x0015_8a50;
const REWARD_GET_EVENT_BEST_PLACE: u32 = 0x0015_8910;
const REWARD_IS_BETTER_PLACE: u32 = 0x0015_6a60;
const REWARDS_FILE_LOAD: u32 = 0x0015_ad58;
const REWARD_TYPE_COUNT: u32 = 0x0015_7210;
const REWARD_COUNT_UNLOCKED: u32 = 0x0015_7518;

// --- Guest data, layouts and offsets. ----------------------------------------------------------

const REWARD_RECORDS: u32 = 0x004a_6ca8;
const REWARD_PROFILE_STRIDE: u32 = 0x9b50;
const REWARD_CHARACTER_STRIDE: u32 = 0x0f88;
const RECORD_LOOKUP: u32 = 0x288;
const RECORD_ITEMS: u32 = 0x290;
const RECORD_COLLECT_BITS: u32 = 0x0f30;
const RECORD_MISSION_BITS: u32 = 0x0f36;
const RECORD_CONCEPT_BITS: u32 = 0x0f45;
const RECORD_VIDEO_BITS: u32 = 0x0f52;
const RECORD_TOY_BITS: u32 = 0x0f53;
const RECORD_RIDER_ITEM_BITS: u32 = 0x0f57;
const ITEM_FLAGS_OFFSET: u32 = 0x02;
const ITEM_OWNED_BIT: u64 = 0x2;
const BOLT_ENTRY_ID: u32 = 0x04;
const BOLT_ENTRY_FLAGS: u32 = 0x34;
const BOLT_ENTRY_KIND_BYTE: u32 = 0x35;
const BOLT_ENTRY_STRIDE: u32 = 0x38;
const BOLT_FLAG_800: u64 = 0x800;
const BOLT_FLAG_200: u64 = 0x200;
const BOLT_FLAG_400: u64 = 0x400;
const REWARD_INTERFACE_ID: u64 = 0x0b;
const REWARD_VIDEO_PRICE_TABLE: u32 = 0x24;
const REWARD_RIDER_PRICE_TABLE: u32 = 0x28;
const PRICE_OFFSET: u32 = 0x0c;
const PRICE_MULTIPLIER: u32 = 10;
const RIDER_ITEM_INDEX_BIAS: u32 = 0x0a;
const REWARDS_FILE_OBJECT: u32 = 0x004c_3e98;
const REWARD_LOG: u32 = 0x004c_3ef0;
const EARNINGS_THRESHOLD_GP: u32 = 0x1e90;
const MEDALS_INFO: u32 = 0x0045_aad8;
const MEDALS_TIER_STRIDE: u32 = 0x28;
const MEDALS_ROW_STRIDE: u32 = 0x0a;
const MEDALS_ROWS: i64 = 4;
const MEDALS_ENTRIES: i64 = 5;
const SPECIAL_EVENT_FIRST: u64 = 6;
const SPECIAL_EVENT_LAST: u64 = 11;
const LOCKED_SWITCH_TABLE: u32 = 0x0045_a950;

const LOCKED_REWARD_ENTRY: u32 = 0x0015_7080;
const LOCKED_REWARD_END: u32 = 0x0015_7210;
const LOCKED_CASE_COLLECT: u32 = 0x0015_714c;
const LOCKED_CASE_MISSION: u32 = 0x0015_7154;
const LOCKED_CASE_CONCEPT: u32 = 0x0015_715c;
const LOCKED_CASE_VIDEO: u32 = 0x0015_7164;
const LOCKED_CASE_TOY: u32 = 0x0015_716c;

const FLAG800_COUNT_LOOP_HEAD: u32 = 0x0015_6f58;
const FLAG800_PICK_LOOP_HEAD: u32 = 0x0015_6ff0;
const PEAK_INNER_LOOP_HEAD: u32 = 0x0015_7980;
const PEAK_OUTER_LOOP_HEAD: u32 = 0x0015_7970;
const POINTS_FIRST_LOOP_HEAD: u32 = 0x0015_98a8;
const POINTS_SECOND_LOOP_HEAD: u32 = 0x0015_9908;
const TIER_K_LOOP_HEAD: u32 = 0x0015_a3f0;
const TIER_J_LOOP_HEAD: u32 = 0x0015_a3e8;
const TIER_I_LOOP_HEAD: u32 = 0x0015_a3e0;
const BOLT_COUNT_KIND1_HEAD: u32 = 0x0015_6d14;
const BOLT_COUNT_LOOP_HEAD: u32 = 0x0015_6cf8;
const BOLT_PICK_KIND1_HEAD: u32 = 0x0015_6e0c;
const BOLT_PICK_LOOP_HEAD: u32 = 0x0015_6df0;
const LOCKED_K_OWNED_HEAD: u32 = 0x0015_71ac;
const LOCKED_K_FREE_HEAD: u32 = 0x0015_71a8;
const LOCKED_BYTE_HEAD: u32 = 0x0015_7178;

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

#[inline]
fn reward_record(profile: u32, character: u32) -> u32 {
    REWARD_RECORDS
        .wrapping_add(profile.wrapping_mul(REWARD_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(REWARD_CHARACTER_STRIDE))
}

/// The old `divu` remainder (`hi`) as the body leaves it: the unsigned low-word remainder,
/// sign-extended into the 64-bit register; a zero divisor returns the dividend.
#[inline]
fn divu_remainder(n: u32, d: u32) -> u64 {
    if d == 0 { sx(n) } else { sx(n % d) }
}

/// `Flag_6EE0` / `Flag_6C70`: the item flag entry at `record + 0x290 + s * 4` when the lookup
/// halfword `s = mpBoltsMap[id]` (the "Profile Bolts Map" at `record + 0x288`, read through
/// `ssx3_game_base::profile_bolts`) is non-negative, otherwise null (0), as the old body's signed
/// test leaves it.
#[inline]
fn flag_entry(c: &mut Cpu, record: u32, id: u64) -> u32 {
    let table = c.lw(record.wrapping_add(RECORD_LOOKUP)) as u32;
    let s = bolt_slot(c, table, id as u32);
    if s < 0 {
        0
    } else {
        let offset = sx((s as u32).wrapping_shl(2));
        record
            .wrapping_add(offset as u32)
            .wrapping_add(RECORD_ITEMS)
    }
}

#[inline]
fn item_owned(c: &mut Cpu, record: u32, id: u64) -> bool {
    let entry = flag_entry(c, record, id);
    (c.lhu(entry.wrapping_add(ITEM_FLAGS_OFFSET)) & ITEM_OWNED_BIT) != 0
}

/// The three `type` predicates of `BERewardInt_PickRandomBolt` (0x156c70).
#[inline]
fn bolt_matches_kind(c: &mut Cpu, entry: u64, kind: u64) -> bool {
    let at = entry as u32;
    if kind == 0 {
        (c.lbu(at.wrapping_add(BOLT_ENTRY_KIND_BYTE)) & 1) != 0
    } else if kind == 1 {
        (c.lw(at.wrapping_add(BOLT_ENTRY_FLAGS)) & BOLT_FLAG_200) != 0
    } else if kind == 2 {
        (c.lw(at.wrapping_add(BOLT_ENTRY_FLAGS)) & BOLT_FLAG_400) != 0
    } else {
        false
    }
}

// --- 1. BERewardInt_PickRandomBoltFlag800 (0x156ee0). -----------------------------------------

/// `int BERewardInt_PickRandomBoltFlag800(self, profile, character)` (0x156ee0): count the
/// character's bolt records with flag `0x800` whose item flag bit 1 is clear; pick one at
/// random (`BXrand % n`) and return its sign-extended id, or -1.
pub fn be_reward_int_pick_random_bolt_flag800(c: &mut Cpu, profile: u32, character: u64) -> R<u64> {
    let record = reward_record(profile, character as u32);
    let mut free_count: u64 = 0;
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let count = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [db, character, 0, 0, 0, 0, 0, 0],
    )?;
    let mut entry = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, character, 0, 0, 0, 0, 0, 0])?;
    if (count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let mut remaining = count;
    loop {
        let at = entry as u32;
        if (c.lw(at.wrapping_add(BOLT_ENTRY_FLAGS)) & BOLT_FLAG_800) != 0 {
            let id = c.lh(at.wrapping_add(BOLT_ENTRY_ID));
            if !item_owned(c, record, id) {
                free_count = sx((free_count as u32).wrapping_add(1));
            }
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        entry = sx((entry as u32).wrapping_add(BOLT_ENTRY_STRIDE));
        if remaining == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FLAG800_COUNT_LOOP_HEAD);
        }
    }
    if (free_count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let rand = call_full(c, BX_RAND, [0; 8])?;
    let mut pick = divu_remainder(rand as u32, free_count as u32);
    let mut entry = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, character, 0, 0, 0, 0, 0, 0])?;
    if (count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let mut index: u64 = 0;
    loop {
        let at = entry as u32;
        if (c.lw(at.wrapping_add(BOLT_ENTRY_FLAGS)) & BOLT_FLAG_800) != 0 {
            let id = c.lh(at.wrapping_add(BOLT_ENTRY_ID));
            if !item_owned(c, record, id) {
                pick = sx((pick as u32).wrapping_sub(1));
                if (pick as i64) < 0 {
                    return Ok(id);
                }
            }
        }
        index = sx((index as u32).wrapping_add(1));
        entry = sx((entry as u32).wrapping_add(BOLT_ENTRY_STRIDE));
        if !((index as i64) < (count as i64)) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FLAG800_PICK_LOOP_HEAD);
        }
    }
    Ok(u64::MAX)
}

// --- 2. BERewardInt_IsPeakGoldComplete (0x157920). -------------------------------------------

/// `int BERewardInt_IsPeakGoldComplete(self, profile, character, peak)` (0x157920): walk the
/// peak's 4 x 5 signed-byte entry table; negative tracks end a row, row 3 is skipped, row 2
/// requires the collectible and mission tiers to be zero, and rows 0/1 require either an
/// event place better than -1 (tracks 4..11) or a place below 2. Returns 1 when every entry
/// passes, else 0.
pub fn be_reward_int_is_peak_gold_complete(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    peak: u64,
) -> R<u64> {
    let mut row_offset = sx((peak as u32).wrapping_mul(MEDALS_TIER_STRIDE)) as u32;
    let mut row: u64 = 0;
    loop {
        let mut entry_ptr = MEDALS_INFO.wrapping_add(row_offset);
        let mut index: u64 = 0;
        loop {
            let track = c.lb(entry_ptr);
            let kind = c.lb(entry_ptr.wrapping_add(1));
            if (track as i64) < 0 {
                break;
            }
            if row == 3 {
                index = sx((index as u32).wrapping_add(1));
            } else if row == 2 {
                let collectible = call_full(
                    c,
                    REWARD_GET_COLLECTIBLE_TIER,
                    [this, profile, character, peak, 0, 0, 0, 0],
                )?;
                if collectible != 0 {
                    return Ok(0);
                }
                let mission = call_full(
                    c,
                    REWARD_GET_MISSION_TIER,
                    [this, profile, character, peak, 0, 0, 0, 0],
                )?;
                index = sx((index as u32).wrapping_add(1));
                if mission != 0 {
                    return Ok(0);
                }
            } else {
                let best = call_full(
                    c,
                    REWARD_GET_EVENT_BEST_PLACE,
                    [this, profile, character, track, kind, 0, 0, 0],
                )?;
                let span = sx((track as u32).wrapping_sub(4));
                if span < 8 {
                    let better = call_full(
                        c,
                        REWARD_IS_BETTER_PLACE,
                        [this, u64::MAX, best, 0, 0, 0, 0, 0],
                    )?;
                    index = sx((index as u32).wrapping_add(1));
                    if better == 0 {
                        return Ok(0);
                    }
                } else {
                    if !(best < 2) {
                        return Ok(0);
                    }
                    index = sx((index as u32).wrapping_add(1));
                }
            }
            let more = (index as i64) < MEDALS_ENTRIES;
            entry_ptr = entry_ptr.wrapping_add(2);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PEAK_INNER_LOOP_HEAD);
            }
        }
        row = sx((row as u32).wrapping_add(1));
        let more = (row as i64) < MEDALS_ROWS;
        row_offset = sx(row_offset.wrapping_add(MEDALS_ROW_STRIDE)) as u32;
        if more {
            if event_due(c) {
                deliver_event_here(c, PEAK_OUTER_LOOP_HEAD);
            }
            continue;
        }
        return Ok(1);
    }
}

// --- 3. BERewardInt_UnlockVideo (0x158470). ---------------------------------------------------

/// `void BERewardInt_UnlockVideo(self, profile, character, index, award)` (0x158470): set the
/// video unlock bit (record `+0xf52`), charge its price from the rewards file's `+0x24` table
/// (`price * 10` when positive) when `award` is set, and return the final money query.
pub fn be_reward_int_unlock_video(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    index: u64,
    award: u64,
) -> R<u64> {
    unlock_reward(
        c,
        this,
        profile,
        character,
        index,
        award,
        RECORD_VIDEO_BITS,
        REWARD_VIDEO_PRICE_TABLE,
    )
}

// --- 4. BERewardInt_UnlockRiderItem (0x158618). ----------------------------------------------

/// `void BERewardInt_UnlockRiderItem(self, profile, character, index, award)` (0x158618): the
/// rider-item twin of [`be_reward_int_unlock_video`]: the index is sign-extended `index - 10`,
/// the unlock bit is record `+0xf57` and the price table is at file `+0x28`.
pub fn be_reward_int_unlock_rider_item(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    index: u64,
    award: u64,
) -> R<u64> {
    let biased = sx((index as u32).wrapping_sub(RIDER_ITEM_INDEX_BIAS));
    unlock_reward(
        c,
        this,
        profile,
        character,
        biased,
        award,
        RECORD_RIDER_ITEM_BITS,
        REWARD_RIDER_PRICE_TABLE,
    )
}

fn unlock_reward(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    index: u64,
    award: u64,
    bits_offset: u32,
    price_table_offset: u32,
) -> R<u64> {
    let instance = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [instance, REWARD_INTERFACE_ID, 0, 0, 0, 0, 0, 0],
    )?;
    let record = reward_record(profile as u32, character as u32);
    let bits = sx(record.wrapping_add(bits_offset));
    let _ = call_full(c, REWARD_SET_BIT, [this, index, bits, 0, 0, 0, 0, 0])?;
    if award != 0 {
        let file = call_full(c, REWARD_GET_REWARDS_FILE, [interface, 0, 0, 0, 0, 0, 0, 0])?;
        let table = c.lw((file as u32).wrapping_add(price_table_offset)) as u32;
        let entry = table.wrapping_add((index as u32).wrapping_shl(4));
        let price = c.lh(entry.wrapping_add(PRICE_OFFSET));
        let spend = if (price as i64) > 0 {
            sx((price as u32).wrapping_mul(PRICE_MULTIPLIER))
        } else {
            price
        };
        let _ = call_full(
            c,
            ECON_SPEND_MONEY,
            [interface, profile, character, spend, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        ECON_GET_MONEY,
        [interface, profile, character, 0, 0, 0, 0, 0],
    )
}

// --- 5. BERewardInt_AddPointsForRider (0x1597b0). ---------------------------------------------

/// `void BERewardInt_AddPointsForRider(self, rider, points)` (0x1597b0): resolve the rider's
/// profile and character and call `BERewardInt_AddPoints`; returns its whole `v0`.
pub fn be_reward_int_add_points_for_rider(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    points: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        REWARD_ADD_POINTS,
        [this, profile, character, points, 0, 0, 0, 0],
    )
}

// --- 6. BERewardInt_AddPoints (0x159818). -----------------------------------------------------

/// `void BERewardInt_AddPoints(self, profile, character, points)` (0x159818): add `points` to
/// the reward log, and when the earnings threshold is set and the new total reaches it, add
/// the money, refresh the threshold, and grant each newly completed peak medal (up to three).
/// Returns 0 on the completed reward path, otherwise the final `AddMoney` call's whole `v0`.
pub fn be_reward_int_add_points(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    points: u64,
) -> R<u64> {
    let instance = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [instance, REWARD_INTERFACE_ID, 0, 0, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    let threshold_at = gp.wrapping_sub(EARNINGS_THRESHOLD_GP);
    let threshold_word = c.lw(threshold_at);
    let log = c.lw(REWARD_LOG);
    let updated = sx((log as u32).wrapping_add(points as u32));
    c.sw(REWARD_LOG, updated);
    let go_big = if threshold_word == 0 {
        false
    } else {
        let total = call_full(
            c,
            ECON_GET_TOTAL_EARNED,
            [interface, profile, character, 0, 0, 0, 0, 0],
        )?;
        let threshold = c.lw(threshold_at);
        let sum = sx((total as u32).wrapping_add(points as u32));
        !(sum < threshold)
    };
    if !go_big {
        return call_full(
            c,
            ECON_ADD_MONEY,
            [interface, profile, character, points, 0, 0, 0, 0],
        );
    }

    let mut before = [0u64; 3];
    for i in 0..3u32 {
        let answer = call_full(
            c,
            REWARD_IS_PEAK_GOAL_COMPLETE,
            [this, profile, character, sx(i), 3, 0, 0, 0],
        )?;
        before[i as usize] = sx(answer as u32);
        if i < 2 && event_due(c) {
            deliver_event_here(c, POINTS_FIRST_LOOP_HEAD);
        }
    }
    let _ = call_full(
        c,
        ECON_ADD_MONEY,
        [interface, profile, character, points, 0, 0, 0, 0],
    )?;
    let next = call_full(
        c,
        REWARD_GET_NEXT_POINTS_THRESHOLD,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    c.sw(threshold_at, next);
    for i in 0..3u32 {
        if before[i as usize] == 0 {
            let goal = call_full(
                c,
                REWARD_IS_PEAK_GOAL_COMPLETE,
                [this, profile, character, sx(i), 3, 0, 0, 0],
            )?;
            if goal != 0 {
                let _ = call_full(
                    c,
                    REWARD_GRANT_MEDAL_REWARD,
                    [this, profile, character, sx(i), 3, 0, 0, 0],
                )?;
            }
        }
        if i < 2 && event_due(c) {
            deliver_event_here(c, POINTS_SECOND_LOOP_HEAD);
        }
    }
    Ok(0)
}

// --- 7. BERewardInt_FindRequirementTier (0x15a3b8). -------------------------------------------

/// `int BERewardInt_FindRequirementTier(self, event, location)` (0x15a3b8): search the 3 x 4 x
/// 5 signed-byte `{event, location}` table for the first matching row (events 6..11 match on
/// the event alone) and return the row index, or -1.
pub fn be_reward_int_find_requirement_tier_2(c: &mut Cpu, event_id: u64, location: u64) -> u64 {
    for i in 0..3u64 {
        let mut row_offset = (i as u32).wrapping_mul(MEDALS_TIER_STRIDE);
        for j in 0..MEDALS_ROWS {
            let mut entry = MEDALS_INFO.wrapping_add(row_offset);
            let mut misses: u64 = 0;
            loop {
                let event = c.lb(entry);
                let hit = if event != event_id {
                    misses = sx((misses as u32).wrapping_add(1));
                    false
                } else {
                    let loc = c.lb(entry.wrapping_add(1));
                    let special = (SPECIAL_EVENT_FIRST..=SPECIAL_EVENT_LAST).contains(&event_id);
                    if loc == location || special {
                        true
                    } else {
                        misses = sx((misses as u32).wrapping_add(1));
                        false
                    }
                };
                if hit {
                    return sx(j as u32);
                }
                entry = entry.wrapping_add(2);
                if !((misses as i64) < MEDALS_ENTRIES) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, TIER_K_LOOP_HEAD);
                }
            }
            row_offset = row_offset.wrapping_add(MEDALS_ROW_STRIDE);
            if j + 1 >= MEDALS_ROWS {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, TIER_J_LOOP_HEAD);
            }
        }
        if i + 1 < 3 && event_due(c) {
            deliver_event_here(c, TIER_I_LOOP_HEAD);
        }
    }
    u64::MAX
}

// --- 8. BERewardInt_LoadRewardsFile (0x156a10). ----------------------------------------------

/// `void BERewardInt_LoadRewardsFile()` (0x156a10): load the rewards file at `0x004c3e98` with
/// flag 1; returns the callee's whole `v0`.
pub fn be_reward_int_load_rewards_file_3(c: &mut Cpu) -> R<u64> {
    call_full(
        c,
        REWARDS_FILE_LOAD,
        [REWARDS_FILE_OBJECT as u64, 1, 0, 0, 0, 0, 0, 0],
    )
}

// --- 9. BERewardInt_PickRandomBolt (0x156c70). ------------------------------------------------

/// `int BERewardInt_PickRandomBolt(self, profile, character, type)` (0x156c70): count the
/// character's bolt records matching `type` (0: flag byte `+0x35` bit 0, 1: flags `0x200`, 2:
/// flags `0x400`) whose item flag bit 1 is clear, pick one at random, and return its
/// sign-extended id, or -1.
pub fn be_reward_int_pick_random_bolt(
    c: &mut Cpu,
    profile: u32,
    character: u64,
    kind: u64,
) -> R<u64> {
    let record = reward_record(profile, character as u32);
    let mut free_count: u64 = 0;
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let count = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [db, character, 0, 0, 0, 0, 0, 0],
    )?;
    let mut entry = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, character, 0, 0, 0, 0, 0, 0])?;
    if (count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let mut remaining = count;
    loop {
        if bolt_matches_kind(c, entry, kind) {
            let id = c.lh((entry as u32).wrapping_add(BOLT_ENTRY_ID));
            if kind == 1 && back_edge_unwinds(c, BOLT_COUNT_KIND1_HEAD) {
                return Err(Unwound);
            }
            if !item_owned(c, record, id) {
                free_count = sx((free_count as u32).wrapping_add(1));
            }
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        entry = sx((entry as u32).wrapping_add(BOLT_ENTRY_STRIDE));
        if remaining == 0 {
            break;
        }
        if back_edge_unwinds(c, BOLT_COUNT_LOOP_HEAD) {
            return Err(Unwound);
        }
    }
    if (free_count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let rand = call_full(c, BX_RAND, [0; 8])?;
    let mut pick = divu_remainder(rand as u32, free_count as u32);
    let mut entry = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, character, 0, 0, 0, 0, 0, 0])?;
    if (count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let mut index: u64 = 0;
    loop {
        if bolt_matches_kind(c, entry, kind) {
            let id = c.lh((entry as u32).wrapping_add(BOLT_ENTRY_ID));
            if kind == 1 && back_edge_unwinds(c, BOLT_PICK_KIND1_HEAD) {
                return Err(Unwound);
            }
            if !item_owned(c, record, id) {
                pick = sx((pick as u32).wrapping_sub(1));
                if (pick as i64) < 0 {
                    return Ok(id);
                }
            }
        }
        index = sx((index as u32).wrapping_add(1));
        entry = sx((entry as u32).wrapping_add(BOLT_ENTRY_STRIDE));
        if !((index as i64) < (count as i64)) {
            break;
        }
        if back_edge_unwinds(c, BOLT_PICK_LOOP_HEAD) {
            return Err(Unwound);
        }
    }
    Ok(u64::MAX)
}

// --- 10. BERewardInt_PickRandomLockedReward (0x157080). --------------------------------------

/// `int BERewardInt_PickRandomLockedReward(self, profile, character, kind)` (0x157080): with
/// `have < total`, pick the `BXrand % (total - have)`-th clear bit of the kind's unlock-bits
/// byte array and return its bit index, or -1 when all are unlocked.
pub fn be_reward_int_pick_random_locked_reward(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    kind: u64,
) -> R<u64> {
    let total = call_full(c, REWARD_TYPE_COUNT, [this, kind, 0, 0, 0, 0, 0, 0])?;
    let have = call_full(
        c,
        REWARD_COUNT_UNLOCKED,
        [this, profile, character, kind, 0, 0, 0, 0],
    )?;
    if (have as i64) >= (total as i64) {
        return Ok(u64::MAX);
    }
    let rand = call_full(c, BX_RAND, [0; 8])?;
    let divisor = sx((total as u32).wrapping_sub(have as u32));
    let mut pick = divu_remainder(rand as u32, divisor as u32);
    let record = REWARD_RECORDS
        .wrapping_add((profile as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(REWARD_CHARACTER_STRIDE));
    let kind_index = sx((kind as u32).wrapping_sub(3));
    let mut bits: u32 = 0;
    if kind_index < 5 {
        let target =
            c.lw(LOCKED_SWITCH_TABLE.wrapping_add((kind_index as u32).wrapping_shl(2))) as u32;
        bits = match target {
            LOCKED_CASE_COLLECT => record.wrapping_add(RECORD_COLLECT_BITS),
            LOCKED_CASE_MISSION => record.wrapping_add(RECORD_MISSION_BITS),
            LOCKED_CASE_CONCEPT => record.wrapping_add(RECORD_CONCEPT_BITS),
            LOCKED_CASE_VIDEO => record.wrapping_add(RECORD_VIDEO_BITS),
            LOCKED_CASE_TOY => record.wrapping_add(RECORD_TOY_BITS),
            _ => {
                c.g[A0][0] = sx(target);
                c.jump_out(target, LOCKED_REWARD_ENTRY, LOCKED_REWARD_END);
                return Err(Unwound);
            }
        };
    }
    let mut i: u64 = 0;
    'bytes: loop {
        let byte_ptr = bits.wrapping_add(i as u32);
        let byte = c.lb(byte_ptr);
        let bit0 = (byte ^ 1) & 1;
        if bit0 != 0 {
            if pick != 0 {
                pick = sx((pick as u32).wrapping_sub(1));
            } else {
                let result = sx((i as u32).wrapping_shl(3));
                if (result as i64) < 0 {
                    i = sx((i as u32).wrapping_add(1));
                    if event_due(c) {
                        deliver_event_here(c, LOCKED_BYTE_HEAD);
                    }
                    continue 'bytes;
                }
                return Ok(result);
            }
        }
        let mut k: u64 = 1;
        loop {
            if !((k as i64) < 8) {
                break;
            }
            let byte = c.lb(byte_ptr);
            let shifted = sx(((byte as u32 as i32) >> ((k as u32) & 31)) as u32);
            let free = (shifted ^ 1) & 1;
            if free == 0 {
                k = sx((k as u32).wrapping_add(1));
                if event_due(c) {
                    deliver_event_here(c, LOCKED_K_OWNED_HEAD);
                }
                continue;
            }
            if pick != 0 {
                pick = sx((pick as u32).wrapping_sub(1));
                if event_due(c) {
                    deliver_event_here(c, LOCKED_K_FREE_HEAD);
                }
                k = sx((k as u32).wrapping_add(1));
                continue;
            }
            let result = sx(((i as u32).wrapping_shl(3)).wrapping_add(k as u32));
            if (result as i64) < 0 {
                i = sx((i as u32).wrapping_add(1));
                if event_due(c) {
                    deliver_event_here(c, LOCKED_BYTE_HEAD);
                }
                continue 'bytes;
            }
            return Ok(result);
        }
        i = sx((i as u32).wrapping_add(1));
        if event_due(c) {
            deliver_event_here(c, LOCKED_BYTE_HEAD);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_reward_int_pick_random_bolt_flag800(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_pick_random_bolt_flag800(c, arg(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_be_reward_int_is_peak_gold_complete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        be_reward_int_is_peak_gold_complete(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_be_reward_int_unlock_video(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_unlock_video(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_be_reward_int_unlock_rider_item(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_unlock_rider_item(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_be_reward_int_add_points_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_add_points_for_rider(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_be_reward_int_add_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_add_points(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_be_reward_int_find_requirement_tier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_reward_int_find_requirement_tier_2(c, arg64(c, 1), arg64(c, 2));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_be_reward_int_load_rewards_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_load_rewards_file_3(c);
    done_u64(c, ra, r);
}

fn a_be_reward_int_pick_random_bolt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_pick_random_bolt(c, arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_be_reward_int_pick_random_locked_reward(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_pick_random_locked_reward(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_6ee0,
        a_be_reward_int_pick_random_bolt_flag800,
        "BERewardInt_PickRandomBoltFlag800",
    ),
    (
        0x0015_7920,
        a_be_reward_int_is_peak_gold_complete,
        "BERewardInt_IsPeakGoldComplete",
    ),
    (
        0x0015_8470,
        a_be_reward_int_unlock_video,
        "BERewardInt_UnlockVideo",
    ),
    (
        0x0015_8618,
        a_be_reward_int_unlock_rider_item,
        "BERewardInt_UnlockRiderItem",
    ),
    (
        0x0015_97b0,
        a_be_reward_int_add_points_for_rider,
        "BERewardInt_AddPointsForRider",
    ),
    (
        0x0015_9818,
        a_be_reward_int_add_points,
        "BERewardInt_AddPoints",
    ),
    (
        0x0015_a3b8,
        a_be_reward_int_find_requirement_tier,
        "BERewardInt_FindRequirementTier",
    ),
    (
        0x0015_6a10,
        a_be_reward_int_load_rewards_file,
        "BERewardInt_LoadRewardsFile",
    ),
    (
        0x0015_6c70,
        a_be_reward_int_pick_random_bolt,
        "BERewardInt_PickRandomBolt",
    ),
    (
        0x0015_7080,
        a_be_reward_int_pick_random_locked_reward,
        "BERewardInt_PickRandomLockedReward",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintreward_5`).
    const GATE: u32 = DATA + 0x31b0;
    const MAGIC: u32 = 0x5e23_001c;

    /// Private fixture range: DATA + 0xdc_0000 .. DATA + 0xe0_0000.
    const F: u32 = DATA + 0xdc_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_CALLS: u32 = CFG + 0x00;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_DB: u32 = CFG + 0x08;
    const CFG_BOLT_COUNT: u32 = CFG + 0x10;
    const CFG_BOLTS: u32 = CFG + 0x18;
    const CFG_RAND: u32 = CFG + 0x20;
    const CFG_INSTANCE: u32 = CFG + 0x28;
    const CFG_INTERFACE: u32 = CFG + 0x30;
    const CFG_REWARDS_FILE: u32 = CFG + 0x38;
    const CFG_PROFILE: u32 = CFG + 0x40;
    const CFG_CHARACTER: u32 = CFG + 0x48;
    const CFG_ECO_TOTAL: u32 = CFG + 0x50;
    const CFG_ADD_MONEY: u32 = CFG + 0x58;
    const CFG_NEXT_THRESHOLD: u32 = CFG + 0x60;
    const CFG_COLLECT_TIER: u32 = CFG + 0x68;
    const CFG_MISSION_TIER: u32 = CFG + 0x70;
    const CFG_BEST_PLACE: u32 = CFG + 0x78;
    const CFG_BETTER: u32 = CFG + 0x80;
    const CFG_GET_MONEY: u32 = CFG + 0x88;
    const CFG_LOAD_RET: u32 = CFG + 0x90;
    const CFG_TYPE_COUNT: u32 = CFG + 0x98;
    const CFG_UNLOCKED: u32 = CFG + 0xa0;
    const CFG_ADD_POINTS_RET: u32 = CFG + 0xa8;
    const CFG_GOAL_ANSWERS: u32 = CFG + 0xb0;
    const CFG_JOURNAL_T0: u32 = CFG + 0xd0;

    const PRICE_ENTRY_STRIDE: u32 = 0x10;
    const BOLTS: u32 = F + 0x2000;
    const BOLT_LOOKUP: u32 = F + 0x3000;
    const REWARDS_OBJ: u32 = F + 0x4000;
    const VIDEO_TABLE: u32 = F + 0x5000;
    const RIDER_TABLE: u32 = F + 0x6000;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg64(c: &mut Cpu, a: u32) -> u64 {
        c.bus.read64(a)
    }

    fn put_cfg64(c: &mut Cpu, a: u32, v: u64) {
        put64(c, a, v);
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

    macro_rules! fake_callee {
        ($name:ident, $c:ident, $shard:ident, $gen:ident, $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                if check_unwind($c) {
                    return;
                }
                $body
            }
        };
    }

    fake_callee!(fake_bolts_get_db, c, s01, f_0014bdb8__generated, {
        c.g[V0][0] = cfg64(c, CFG_DB);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(
        fake_bolts_get_char_bolt_count,
        c,
        s01,
        f_0014d988__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_BOLT_COUNT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(fake_bolts_get_char_bolts, c, s01, f_0014d998__generated, {
        c.g[V0][0] = cfg64(c, CFG_BOLTS);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_bx_rand, c, s10, f_003177f0__generated, {
        c.g[V0][0] = cfg64(c, CFG_RAND);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_rider_profile, c, s01, f_0014a0e0__generated, {
        c.g[V0][0] = cfg64(c, CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_rider_character, c, s01, f_0014a080__generated, {
        c.g[V0][0] = cfg64(c, CFG_CHARACTER);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_library_get_instance, c, s01, f_0014dc80__generated, {
        c.g[V0][0] = cfg64(c, CFG_INSTANCE);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_library_get_interface, c, s01, f_0014dd58__generated, {
        c.g[V0][0] = cfg64(c, CFG_INTERFACE);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_reward_set_bit, c, s01, f_001573f0__generated, {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_rewards_file, c, s01, f_0015a478__generated, {
        c.g[V0][0] = cfg64(c, CFG_REWARDS_FILE);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_spend_money, c, s01, f_00150b48__generated, {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_money, c, s01, f_00150928__generated, {
        c.g[V0][0] = cfg64(c, CFG_GET_MONEY);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_total_earned, c, s01, f_001509c0__generated, {
        c.g[V0][0] = cfg64(c, CFG_ECO_TOTAL);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_add_money, c, s01, f_00150a90__generated, {
        c.g[V0][0] = cfg64(c, CFG_ADD_MONEY);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(
        fake_get_next_points_threshold,
        c,
        s01,
        f_00158be0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_NEXT_THRESHOLD);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(fake_is_peak_goal_complete, c, s01, f_00157bf0__generated, {
        let t0 = c.g[T0][0];
        c.bus.write64(CFG_JOURNAL_T0, t0);
        let index = c.g[A3][0] as u32;
        c.g[V0][0] = if t0 == 3 && index < 3 {
            cfg64(c, CFG_GOAL_ANSWERS + 8 * index)
        } else {
            0x0bad_0000_0000_0000
        };
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_grant_medal_reward, c, s01, f_00159170__generated, {
        c.bus.write64(CFG_JOURNAL_T0, c.g[T0][0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_collectible_tier, c, s01, f_001589b0__generated, {
        c.g[V0][0] = cfg64(c, CFG_COLLECT_TIER);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_mission_tier, c, s01, f_00158a50__generated, {
        c.g[V0][0] = cfg64(c, CFG_MISSION_TIER);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_event_best_place, c, s01, f_00158910__generated, {
        c.bus.write64(CFG_JOURNAL_T0, c.g[T0][0]);
        c.g[V0][0] = cfg64(c, CFG_BEST_PLACE);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_is_better_place, c, s01, f_00156a60__generated, {
        c.g[V0][0] = cfg64(c, CFG_BETTER);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_rewards_file_load, c, s01, f_0015ad58__generated, {
        c.g[V0][0] = cfg64(c, CFG_LOAD_RET);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_get_reward_type_count, c, s01, f_00157210__generated, {
        c.g[V0][0] = cfg64(c, CFG_TYPE_COUNT);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_count_unlocked, c, s01, f_00157518__generated, {
        c.g[V0][0] = cfg64(c, CFG_UNLOCKED);
        c.pc = c.g[RA][0] as u32;
    });

    fake_callee!(fake_add_points, c, s01, f_00159818__generated, {
        c.g[V0][0] = cfg64(c, CFG_ADD_POINTS_RET);
        c.pc = c.g[RA][0] as u32;
    });

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014BDB8),
                fake_bolts_get_db,
                prev_cell(fake_bolts_get_db),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D988),
                fake_bolts_get_char_bolt_count,
                prev_cell(fake_bolts_get_char_bolt_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D998),
                fake_bolts_get_char_bolts,
                prev_cell(fake_bolts_get_char_bolts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                fake_bx_rand,
                prev_cell(fake_bx_rand),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0E0),
                fake_get_rider_profile,
                prev_cell(fake_get_rider_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
                fake_get_rider_character,
                prev_cell(fake_get_rider_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_library_get_instance,
                prev_cell(fake_library_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_library_get_interface,
                prev_cell(fake_library_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001573F0),
                fake_reward_set_bit,
                prev_cell(fake_reward_set_bit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A478),
                fake_get_rewards_file,
                prev_cell(fake_get_rewards_file),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00150B48),
                fake_spend_money,
                prev_cell(fake_spend_money),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00150928),
                fake_get_money,
                prev_cell(fake_get_money),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001509C0),
                fake_get_total_earned,
                prev_cell(fake_get_total_earned),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00150A90),
                fake_add_money,
                prev_cell(fake_add_money),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158BE0),
                fake_get_next_points_threshold,
                prev_cell(fake_get_next_points_threshold),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157BF0),
                fake_is_peak_goal_complete,
                prev_cell(fake_is_peak_goal_complete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159170),
                fake_grant_medal_reward,
                prev_cell(fake_grant_medal_reward),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001589B0),
                fake_get_collectible_tier,
                prev_cell(fake_get_collectible_tier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158A50),
                fake_get_mission_tier,
                prev_cell(fake_get_mission_tier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158910),
                fake_get_event_best_place,
                prev_cell(fake_get_event_best_place),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156A60),
                fake_is_better_place,
                prev_cell(fake_is_better_place),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015AD58),
                fake_rewards_file_load,
                prev_cell(fake_rewards_file_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157210),
                fake_get_reward_type_count,
                prev_cell(fake_get_reward_type_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157518),
                fake_count_unlocked,
                prev_cell(fake_count_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159818),
                fake_add_points,
                prev_cell(fake_add_points),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x200u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        install_fakes();
        put32(c, GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                ($adm)(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    fn write_bolt_entry(c: &mut Cpu, i: u32, flags: u32, id: i16) {
        let at = BOLTS.wrapping_add(i.wrapping_mul(BOLT_ENTRY_STRIDE));
        put16(c, at.wrapping_add(BOLT_ENTRY_ID), id as u16);
        put32(c, at.wrapping_add(BOLT_ENTRY_FLAGS), flags);
    }

    fn setup_bolt_table(c: &mut Cpu, r: &mut Rng, profile: u32, character: u32) -> u32 {
        let record = reward_record(profile, character);
        let lookup = BOLT_LOOKUP + 0x40;
        fill(c, r, BOLTS, 0x300 / 4);
        for id in -8i32..=8 {
            let s: i16 = match id {
                -8 | 0 => -1,
                -7 | 1 | 5 => 0,
                -6 | -1 | 2 | 6 => 1,
                -5 | 3 | 7 => 2,
                -4 | 4 => -2,
                -3 => 3,
                _ => -1,
            };
            put16(
                c,
                lookup.wrapping_add((id as u32).wrapping_mul(2)),
                s as u16,
            );
        }
        for s in 0..4u32 {
            let item = record
                .wrapping_add(RECORD_ITEMS)
                .wrapping_add(s.wrapping_mul(4));
            put16(
                c,
                item.wrapping_add(ITEM_FLAGS_OFFSET),
                if s % 2 == 1 { 2 } else { 0 },
            );
        }
        put32(c, record.wrapping_add(RECORD_LOOKUP), lookup);
        record
    }

    /// Seeds 16..31 read the lookup's ids 0..15 from a live typed "Profile Bolts Map", adopted
    /// after its last raw write; the negative ids read below its block, raw.
    fn adopt_lookup_on_half(c: &mut Cpu, seed: u32) {
        if (seed / 16) % 2 == 1 {
            c.note_block(BOLT_LOOKUP + 0x40, 0x20);
            adopt_profile_bolts_map(c, BOLT_LOOKUP + 0x40);
        }
    }

    fn setup_price_tables(c: &mut Cpu, seed: u32) {
        put32(c, REWARDS_OBJ + REWARD_VIDEO_PRICE_TABLE, VIDEO_TABLE);
        put32(c, REWARDS_OBJ + REWARD_RIDER_PRICE_TABLE, RIDER_TABLE);
        for idx in 0..16u32 {
            let at = idx
                .wrapping_mul(PRICE_ENTRY_STRIDE)
                .wrapping_add(PRICE_OFFSET);
            let price = match seed % 4 {
                0 => (-3i16) as u16,
                1 => 0,
                2 => 1,
                _ => 250,
            };
            put16(c, VIDEO_TABLE.wrapping_add(at), price);
            put16(c, RIDER_TABLE.wrapping_add(at), price);
        }
    }

    // --- 1. BERewardInt_PickRandomBoltFlag800. -------------------------------------------------
    // Branches reached: count <= 0 (zero and -1), count > 0; flag bit 0x800 clear and set;
    // lookup s negative (null entry) and non-negative, typed (seeds 16..31) or guest halfwords;
    // item flag bit 1 clear and set; free
    // count zero (returns -1) and non-zero; BXrand remainder 0..; pick skips owned entries and
    // returns the selected sign-extended id; callee unwind at call positions 0..4. Not reached:
    // the second `count <= 0` check (the count was already tested before the first loop), and
    // event back-edge delivery (the 60 Hz fixtures never make an event due).

    pair!(
        old_flag800,
        new_flag800,
        ssx3_ee::s01::f_00156ee0__generated,
        a_be_reward_int_pick_random_bolt_flag800
    );

    #[test]
    fn be_reward_int_pick_random_bolt_flag800_boundary() {
        fakes::boundary(old_flag800, new_flag800, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6ee0);
            let profile = (seed % 3) as u32;
            let char_low = 1 + (seed / 3) % 4;
            let character = high_bits(&mut r, seed) | char_low as u64;
            let record = setup_bolt_table(c, &mut r, profile, char_low);
            let count: u64 = match seed % 16 {
                0 => 0,
                1 => u64::MAX,
                2 => 1,
                _ => 3 + ((seed / 3) % 4) as u64,
            };
            put_cfg64(c, CFG_DB, high_bits(&mut r, seed + 1) | (F + 0x800) as u64);
            put_cfg64(c, CFG_BOLTS, high_bits(&mut r, seed + 2) | BOLTS as u64);
            put_cfg64(c, CFG_BOLT_COUNT, count);
            put_cfg64(
                c,
                CFG_RAND,
                high_bits(&mut r, seed + 3) | ((seed % 9) as u64),
            );
            let mut flags = [0u32; 6];
            if seed % 16 == 13 {
                flags = [0; 6];
            } else {
                for (i, f) in flags.iter_mut().enumerate() {
                    *f = match (seed / 4 + i as u32) % 5 {
                        0 => 0,
                        1 => 0x800,
                        2 => 0x800 | 0x100,
                        3 => 0x800 | 0x200,
                        _ => 0x800 | 0x400,
                    };
                }
            }
            let ids = [-2i16, 0, 1, 2, 3, 5];
            for (i, (&f, &id)) in flags.iter().zip(ids.iter()).enumerate() {
                write_bolt_entry(c, i as u32, f, id);
            }
            // Ensure a flagged entry maps to a null lookup as well as to owned/free items.
            put32(c, record.wrapping_add(RECORD_LOOKUP), BOLT_LOOKUP + 0x40);
            adopt_lookup_on_half(c, seed);
            put32(
                c,
                CFG_UNWIND,
                match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 4) | (F + 0x900) as u64;
            c.g[A1][0] = profile as u64;
            c.g[A2][0] = character;
            c.g[A3][0] = high_bits(&mut r, seed + 5) | 0x1234;
        });
    }

    // --- 2. BERewardInt_IsPeakGoldComplete. ----------------------------------------------------
    // Branches reached: negative track ending a row (first entry and mid-row), row 3 skip,
    // row 2 collectible nonzero / zero + mission nonzero / zero, rows 0/1 non-special best
    // < 2 and >= 2, special tracks 4..11 with IsBetterPlace zero and nonzero, loop exhaustion
    // through all 4 rows returning 1, 3-tier table selection (low word of the peak lane with
    // non-canonical high words forwarded whole), whole 64-bit place compare, and callee unwind
    // at call positions 0..4. Not reached: event back-edge delivery (the 60 Hz fixtures never
    // make an event due).

    pair!(
        old_peak_gold,
        new_peak_gold,
        ssx3_ee::s01::f_00157920__generated,
        a_be_reward_int_is_peak_gold_complete
    );

    fn write_medals_entry(c: &mut Cpu, tier: u32, row: u32, col: u32, track: u8, kind: u8) {
        let at = MEDALS_INFO
            .wrapping_add(tier.wrapping_mul(MEDALS_TIER_STRIDE))
            .wrapping_add(row.wrapping_mul(MEDALS_ROW_STRIDE))
            .wrapping_add(col.wrapping_mul(2));
        put8(c, at, track);
        put8(c, at + 1, kind);
    }

    #[test]
    fn be_reward_int_is_peak_gold_complete_boundary() {
        fakes::boundary(old_peak_gold, new_peak_gold, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7920);
            let scenario = seed % 10;
            let tier_low = (seed % 3) as u32;
            let peak = high_bits(&mut r, seed) | tier_low as u64;
            for tier in 0..3u32 {
                for row in 0..4u32 {
                    for col in 0..5u32 {
                        write_medals_entry(
                            c,
                            tier,
                            row,
                            col,
                            (0x40 + ((row + col) % 16)) as u8,
                            (1 + row * 5 + col) as u8,
                        );
                    }
                }
            }
            let track_for = |row: u32, col: u32, seed: u32| -> u8 {
                match scenario {
                    0 => 0xff,
                    3 | 9 => (4 + ((row + col + seed) % 8)) as u8,
                    4 => {
                        if row < 2 {
                            6
                        } else {
                            0x40
                        }
                    }
                    5 => 0x7f,
                    6 => {
                        if col >= 2 {
                            0xff
                        } else {
                            0x40
                        }
                    }
                    7 => {
                        if (row + col) % 2 == 0 {
                            7
                        } else {
                            0x41
                        }
                    }
                    _ => 0x40,
                }
            };
            for row in 0..4u32 {
                for col in 0..5u32 {
                    write_medals_entry(
                        c,
                        tier_low,
                        row,
                        col,
                        track_for(row, col, seed),
                        (1 + row * 5 + col) as u8,
                    );
                }
            }
            let (collect, mission, best, better) = match scenario {
                1 => (1, 0, 0, 0),
                2 => (0, 1, 0, 0),
                4 => (0, 0, 0, 0),
                5 => (0, 0, 2, 0),
                _ => (0, 0, 0, 1),
            };
            let best_cfg = if scenario == 5 && (seed / 10) % 2 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                best as u64
            };
            put_cfg64(c, CFG_COLLECT_TIER, collect as u64);
            put_cfg64(c, CFG_MISSION_TIER, mission as u64);
            put_cfg64(c, CFG_BEST_PLACE, best_cfg);
            put_cfg64(
                c,
                CFG_BETTER,
                if better != 0 {
                    high_bits(&mut r, seed + 4) | 1
                } else {
                    0
                },
            );
            put32(
                c,
                CFG_UNWIND,
                match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 5) | (F + 0x900) as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 6) | (1 + seed % 4) as u64;
            c.g[A2][0] = high_bits(&mut r, seed + 7) | (1 + (seed / 4) % 8) as u64;
            c.g[A3][0] = peak;
        });
    }

    // --- 3. BERewardInt_UnlockVideo. -----------------------------------------------------------
    // Branches reached: award zero (skip price) and nonzero (1, u64::MAX and a high-word-only
    // nonzero lane), index high word preserved whole to SetBit and low word scaled for the
    // price; price <= 0 (no multiply) and > 0 (* 10); callee unwind at call positions 0..5.
    // Not reached: event checks (none in this function).

    pair!(
        old_unlock_video,
        new_unlock_video,
        ssx3_ee::s01::f_00158470__generated,
        a_be_reward_int_unlock_video
    );

    #[test]
    fn be_reward_int_unlock_video_boundary() {
        fakes::boundary(old_unlock_video, new_unlock_video, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8470);
            let profile = high_bits(&mut r, seed + 1) | (1 + seed % 4) as u64;
            let character = high_bits(&mut r, seed + 2) | (1 + (seed / 4) % 8) as u64;
            let index_low = (seed / 32) % 5;
            let index = high_bits(&mut r, seed + 3) | index_low as u64;
            let award = match seed % 9 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => u64::MAX,
                _ => 0x0000_0002_0000_0000 | (seed as u64 + 1),
            };
            put_cfg64(
                c,
                CFG_INSTANCE,
                high_bits(&mut r, seed + 4) | (F + 0x700) as u64,
            );
            put_cfg64(
                c,
                CFG_INTERFACE,
                high_bits(&mut r, seed + 5) | (F + 0x800) as u64,
            );
            put_cfg64(
                c,
                CFG_REWARDS_FILE,
                high_bits(&mut r, seed + 6) | REWARDS_OBJ as u64,
            );
            put_cfg64(
                c,
                CFG_GET_MONEY,
                high_bits(&mut r, seed + 7) | (0x100 + seed) as u64,
            );
            setup_price_tables(c, seed);
            let chosen = index_low
                .wrapping_mul(PRICE_ENTRY_STRIDE)
                .wrapping_add(PRICE_OFFSET);
            let chosen_price = match seed % 4 {
                0 => (-3i16) as u16,
                1 => 0,
                2 => 1,
                _ => 250,
            };
            put16(c, VIDEO_TABLE.wrapping_add(chosen), chosen_price);
            put32(
                c,
                CFG_UNWIND,
                match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 8) | (F + 0x900) as u64;
            c.g[A1][0] = profile;
            c.g[A2][0] = character;
            c.g[A3][0] = index;
            c.g[T0][0] = award;
        });
    }

    // --- 4. BERewardInt_UnlockRiderItem. -------------------------------------------------------
    // Branches reached: award zero and nonzero (including a high-word-only lane), biased index
    // low word sign-extended (`index - 10`) and forwarded whole to SetBit, price table at file
    // +0x28 with price <= 0 and > 0 (* 10), callee unwind at call positions 0..5. Not reached:
    // event checks (none) and a biased negative index's far-before-table read (fixture keeps
    // the index at 10..14, the only reachable game cases).

    pair!(
        old_unlock_rider,
        new_unlock_rider,
        ssx3_ee::s01::f_00158618__generated,
        a_be_reward_int_unlock_rider_item
    );

    #[test]
    fn be_reward_int_unlock_rider_item_boundary() {
        fakes::boundary(old_unlock_rider, new_unlock_rider, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8618);
            let profile = high_bits(&mut r, seed + 1) | (1 + seed % 4) as u64;
            let character = high_bits(&mut r, seed + 2) | (1 + (seed / 4) % 8) as u64;
            let index_low = (seed / 32) % 5;
            let index = high_bits(&mut r, seed + 3) | (10 + index_low) as u64;
            let award = match seed % 9 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => u64::MAX,
                _ => 0x0000_0002_0000_0000 | (seed as u64 + 1),
            };
            put_cfg64(
                c,
                CFG_INSTANCE,
                high_bits(&mut r, seed + 4) | (F + 0x700) as u64,
            );
            put_cfg64(
                c,
                CFG_INTERFACE,
                high_bits(&mut r, seed + 5) | (F + 0x800) as u64,
            );
            put_cfg64(
                c,
                CFG_REWARDS_FILE,
                high_bits(&mut r, seed + 6) | REWARDS_OBJ as u64,
            );
            put_cfg64(
                c,
                CFG_GET_MONEY,
                high_bits(&mut r, seed + 7) | (0x200 + seed) as u64,
            );
            setup_price_tables(c, seed);
            let chosen = index_low
                .wrapping_mul(PRICE_ENTRY_STRIDE)
                .wrapping_add(PRICE_OFFSET);
            let chosen_price = match seed % 4 {
                0 => (-3i16) as u16,
                1 => 0,
                2 => 1,
                _ => 250,
            };
            put16(c, RIDER_TABLE.wrapping_add(chosen), chosen_price);
            put32(
                c,
                CFG_UNWIND,
                match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 8) | (F + 0x900) as u64;
            c.g[A1][0] = profile;
            c.g[A2][0] = character;
            c.g[A3][0] = index;
            c.g[T0][0] = award;
        });
    }

    // --- 5. BERewardInt_AddPointsForRider. -----------------------------------------------------
    // Branches reached: straight-line profile/character resolution with whole rider/this/points
    // lanes forwarded to AddPoints, whole AddPoints `v0` returned, callee unwind at each of the
    // three call positions 0..2. Not reached: none (no other branches).

    pair!(
        old_add_points_rider,
        new_add_points_rider,
        ssx3_ee::s01::f_001597b0__generated,
        a_be_reward_int_add_points_for_rider
    );

    #[test]
    fn be_reward_int_add_points_for_rider_boundary() {
        fakes::boundary(
            old_add_points_rider,
            new_add_points_rider,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_97b0);
                put_cfg64(
                    c,
                    CFG_PROFILE,
                    high_bits(&mut r, seed + 1) | (seed % 4 + 1) as u64,
                );
                put_cfg64(
                    c,
                    CFG_CHARACTER,
                    high_bits(&mut r, seed + 2) | (seed / 4 % 8 + 1) as u64,
                );
                put_cfg64(
                    c,
                    CFG_ADD_POINTS_RET,
                    high_bits(&mut r, seed + 3) | (0x300 + seed) as u64,
                );
                put32(
                    c,
                    CFG_UNWIND,
                    match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => u32::MAX,
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed + 4) | (F + 0x900) as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 5) | (seed % 8 + 1) as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 6) | (seed as u64 * 37);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 6. BERewardInt_AddPoints. -------------------------------------------------------------
    // Branches reached: threshold word zero (skip GetTotalEarned, AddMoney), nonzero with
    // total+points < threshold (AddMoney early), nonzero with total+points >= threshold (big
    // path, including the sign-extended unsigned compare with a high-bit threshold); reward log
    // update; first loop answers whose low word is zero/nonzero (including high-word-only and
    // u64::MAX), second loop before[i] != 0 skip and == 0 with goal zero/nonzero (Grant call);
    // non-canonical AddMoney `v0` returned on the early path and 0 on the big path; callee unwind
    // at call positions 0..6. Not reached: event back-edge delivery (60 Hz fixtures).

    pair!(
        old_add_points,
        new_add_points,
        ssx3_ee::s01::f_00159818__generated,
        a_be_reward_int_add_points
    );

    #[test]
    fn be_reward_int_add_points_boundary() {
        fakes::boundary(old_add_points, new_add_points, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_9818);
            let scenario = seed % 12;
            let threshold_word: u32;
            let total_low: u32;
            let points_low: u32;
            match scenario {
                0 | 1 => {
                    threshold_word = 0;
                    total_low = r.next_u32();
                    points_low = 5;
                }
                2 | 3 => {
                    threshold_word = 10;
                    total_low = 2;
                    points_low = 1;
                }
                4..=10 => {
                    threshold_word = 10;
                    total_low = 100 + seed;
                    points_low = 5;
                }
                _ => {
                    threshold_word = 0x8000_0000;
                    total_low = 0xffff_fff0;
                    points_low = 1;
                }
            }
            put32(
                c,
                GAME_GP.wrapping_sub(EARNINGS_THRESHOLD_GP),
                threshold_word,
            );
            put32(c, REWARD_LOG, r.next_u32());
            put_cfg64(
                c,
                CFG_ECO_TOTAL,
                high_bits(&mut r, seed + 1) | total_low as u64,
            );
            put_cfg64(
                c,
                CFG_ADD_MONEY,
                high_bits(&mut r, seed + 2) | (0x400 + seed) as u64,
            );
            put_cfg64(
                c,
                CFG_NEXT_THRESHOLD,
                high_bits(&mut r, seed + 3) | (0x500 + seed) as u64,
            );
            for i in 0..3u32 {
                let answer = match (seed / 12 + i) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => u64::MAX,
                };
                put_cfg64(c, CFG_GOAL_ANSWERS + 8 * i, answer);
            }
            put32(c, CFG_JOURNAL_T0, 0);
            put32(
                c,
                CFG_UNWIND,
                match seed % 16 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 4) | (F + 0x900) as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 5) | (seed % 4 + 1) as u64;
            c.g[A2][0] = high_bits(&mut r, seed + 6) | (seed / 4 % 8 + 1) as u64;
            c.g[A3][0] = high_bits(&mut r, seed + 7) | points_low as u64;
        });
    }

    // --- 7. BERewardInt_FindRequirementTier. ---------------------------------------------------
    // Branches reached: event mismatch and match; location match; event match with location
    // mismatch for a non-special event; special events 6..11 matching on the event alone; the
    // final event 11 match; negative byte values compared as whole 64-bit registers; k row
    // exhaustion at 5 misses (including 5 event matches with mismatched locations), j row
    // exhaustion through 4 rows and i through 3 tiers returning -1; match at first/middle/last
    // entry. Not reached: event back-edge delivery (60 Hz fixtures) and integer wrap of j.

    fn old_find_tier(c: &mut Cpu) {
        ssx3_ee::s01::f_0015a3b8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_find_tier(c: &mut Cpu) {
        a_be_reward_int_find_requirement_tier(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn be_reward_int_find_requirement_tier_boundary() {
        fakes::boundary_mapped(
            old_find_tier,
            new_find_tier,
            64,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0015_a3b8);
                let case = seed % 8;
                let row = ((seed / 8) % 12) as u32;
                let base = row * 5;
                let (qev, qloc): (u64, u64) = match case {
                    0 => (3, 4),
                    1 => (6 + (seed / 8 % 6) as u64, 2),
                    2 => (13, 1),
                    3 => (u64::MAX, u64::MAX),
                    4 => (4, 0),
                    5 => (12, 2),
                    6 => (5, 3),
                    _ => (7, 1),
                };
                let mut evs = [2u8; 60];
                let mut locs = [0u8; 60];
                if case == 6 {
                    evs = [5u8; 60];
                    locs = [4u8; 60];
                }
                match case {
                    0 => {
                        evs[base as usize] = 3;
                        locs[base as usize] = 5;
                        evs[base as usize + 1] = 3;
                        locs[base as usize + 1] = 4;
                    }
                    1 => {
                        evs[base as usize] = qev as u8;
                        locs[base as usize] = 3;
                    }
                    3 => {
                        evs[base as usize + 2] = 0xff;
                        locs[base as usize + 2] = 0xff;
                    }
                    4 => {
                        evs[base as usize + 3] = 4;
                        locs[base as usize + 3] = 0;
                    }
                    5 => {
                        evs[base as usize] = 12;
                        locs[base as usize] = 3;
                        evs[base as usize + 3] = 12;
                        locs[base as usize + 3] = 2;
                    }
                    7 => {
                        evs[59] = 7;
                        locs[59] = 2;
                    }
                    _ => {}
                }
                for (idx, (&ev, &loc)) in evs.iter().zip(locs.iter()).enumerate() {
                    put8(c, MEDALS_INFO + 2 * idx as u32, ev);
                    put8(c, MEDALS_INFO + 2 * idx as u32 + 1, loc);
                }
                c.g[A0][0] = (F + 0x900) as u64;
                c.g[A1][0] = qev;
                c.g[A2][0] = qloc;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 8. BERewardInt_LoadRewardsFile. ------------------------------------------------------
    // Branches reached: the single RewardsFile_Load call with the object pointer and flag 1,
    // its whole 64-bit answer returned, and callee unwind at call position 0. Not reached: none.

    pair!(
        old_load_rewards,
        new_load_rewards,
        ssx3_ee::s01::f_00156a10__generated,
        a_be_reward_int_load_rewards_file
    );

    #[test]
    fn be_reward_int_load_rewards_file_boundary() {
        fakes::boundary(old_load_rewards, new_load_rewards, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6a10);
            put_cfg64(
                c,
                CFG_LOAD_RET,
                high_bits(&mut r, seed + 1) | (seed as u64 * 13),
            );
            put32(c, CFG_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
        });
    }

    // --- 9. BERewardInt_PickRandomBolt. -------------------------------------------------------
    // Branches reached: count <= 0 (zero and -1); kinds 0/1/2 and unknown (3, 4, u64::MAX and
    // high-word-only); candidate predicates for the three kinds false/true; item flag bit 1
    // clear/set; lookup s negative/non-negative, typed (seeds 16..31) or guest halfwords; free
    // count zero (all non-candidates) and
    // nonzero; pick decrement and selection returning the sign-extended id (including negative
    // ids); callee unwind at call positions 0..4. Not reached: the second `count <= 0` check,
    // event back-edge unwinds (60 Hz fixtures never make an event due).

    pair!(
        old_pick_bolt,
        new_pick_bolt,
        ssx3_ee::s01::f_00156c70__generated,
        a_be_reward_int_pick_random_bolt
    );

    #[test]
    fn be_reward_int_pick_random_bolt_boundary() {
        fakes::boundary(old_pick_bolt, new_pick_bolt, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6c70);
            let profile = (seed % 3) as u32;
            let char_low = 1 + (seed / 3) % 4;
            let character = high_bits(&mut r, seed) | char_low as u64;
            let kind: u64 = match seed % 12 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => u64::MAX,
                6 => 0x0000_0001_0000_0000,
                7 => 0x0000_0001_0000_0002,
                8 => 0xffff_ffff_0000_0001,
                _ => (seed % 3) as u64,
            };
            let record = setup_bolt_table(c, &mut r, profile, char_low);
            let count: u64 = match seed % 16 {
                0 => 0,
                1 => u64::MAX,
                2 => 1,
                _ => 3 + ((seed / 3) % 4) as u64,
            };
            put_cfg64(c, CFG_DB, high_bits(&mut r, seed + 1) | (F + 0x800) as u64);
            put_cfg64(c, CFG_BOLTS, high_bits(&mut r, seed + 2) | BOLTS as u64);
            put_cfg64(c, CFG_BOLT_COUNT, count);
            put_cfg64(
                c,
                CFG_RAND,
                high_bits(&mut r, seed + 3) | ((seed % 9) as u64),
            );
            let patterns = [0u32, 0x100, 0x200, 0x400, 0x100 | 0x200 | 0x400, 0x700];
            let base_pattern = patterns[(seed / 4) as usize % patterns.len()];
            let ids = [-2i16, -1, 0, 1, 2, 3];
            for i in 0..6u32 {
                let flags = if seed % 16 == 13 {
                    0
                } else if (seed + i as u32) % 3 == 0 {
                    base_pattern | 0x800
                } else {
                    base_pattern
                };
                write_bolt_entry(c, i, flags, ids[i as usize]);
            }
            put32(c, record.wrapping_add(RECORD_LOOKUP), BOLT_LOOKUP + 0x40);
            adopt_lookup_on_half(c, seed);
            put32(
                c,
                CFG_UNWIND,
                match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 4) | (F + 0x900) as u64;
            c.g[A1][0] = profile as u64;
            c.g[A2][0] = character;
            c.g[A3][0] = kind;
        });
    }

    // --- 10. BERewardInt_PickRandomLockedReward. ----------------------------------------------
    // Branches reached: have >= total (zero, equal and negative totals) returning -1; have <
    // total with BXrand remainder; kinds 3..7 through each of the five jump-table entries; kinds
    // 0..2, 8, u64::MAX and high-word-only (invalid index, bits pointer 0) plus low-word-only
    // kind lanes; table word corrupted for the jump_out path; bit 0 owned/free, inner bit k
    // owned/free with pick > 0 skipping and pick == 0 selecting, byte exhaustion past 8 bits
    // and selection in the following byte; callee unwind at call positions 0..2. Not reached:
    // the S3 < 0 outer-loop continuation (a 32-bit result with bit 31 set needs more than
    // 2^28 bytes of bits) and event back-edge delivery (the 60 Hz fixtures never make an event
    // due).

    pair!(
        old_locked_reward,
        new_locked_reward,
        ssx3_ee::s01::f_00157080__generated,
        a_be_reward_int_pick_random_locked_reward
    );

    const LOCKED_TABLE: [u32; 5] = [
        LOCKED_CASE_COLLECT,
        LOCKED_CASE_MISSION,
        LOCKED_CASE_CONCEPT,
        LOCKED_CASE_VIDEO,
        LOCKED_CASE_TOY,
    ];

    #[test]
    fn be_reward_int_pick_random_locked_reward_boundary() {
        fakes::boundary(old_locked_reward, new_locked_reward, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7080);
            let profile = seed % 3;
            let char_low = 1 + (seed / 3) % 4;
            for (i, &word) in LOCKED_TABLE.iter().enumerate() {
                put32(c, LOCKED_SWITCH_TABLE + 4 * i as u32, word);
            }
            let corrupt = seed % 17 == 16;
            if corrupt {
                let idx = ((seed / 17) % 5) as u32;
                put32(c, LOCKED_SWITCH_TABLE + 4 * idx, 0xdead_beef);
                fakes::may_not_return();
            }
            let kind: u64 = if corrupt {
                3 + ((seed / 17) % 5) as u64
            } else {
                match seed % 12 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    7 => 7,
                    8 => 8,
                    9 => u64::MAX,
                    10 => 0x0000_0001_0000_0003,
                    _ => 0xdead_beef_0000_0005,
                }
            };
            let (total, have): (u64, u64) = if corrupt {
                (4 + ((seed / 17) % 5) as u64, 0)
            } else {
                match seed % 8 {
                    0 => (10, 10),
                    1 => (10, 12),
                    2 => (0, 0),
                    3 => (1, 0),
                    4 => (0x0000_0001_0000_0005, 0),
                    _ => (5 + (seed / 8 % 5) as u64, (seed / 8 % 3) as u64),
                }
            };
            put_cfg64(c, CFG_TYPE_COUNT, total);
            put_cfg64(c, CFG_UNLOCKED, have);
            put_cfg64(
                c,
                CFG_RAND,
                high_bits(&mut r, seed + 1) | ((seed % 8) as u64),
            );
            let record = reward_record(profile, char_low);
            for &off in &[
                RECORD_COLLECT_BITS,
                RECORD_MISSION_BITS,
                RECORD_CONCEPT_BITS,
                RECORD_VIDEO_BITS,
                RECORD_TOY_BITS,
                RECORD_RIDER_ITEM_BITS,
            ] {
                let base = record.wrapping_add(off);
                let b0 = match seed % 4 {
                    0 => 0xffu8,
                    1 => 0x01,
                    2 => 0xfe,
                    _ => 0x00,
                };
                put8(c, base, b0);
                put8(c, base + 1, 0x00);
                put8(c, base + 2, 0xff);
                put8(c, base + 3, 0x00);
            }
            put32(
                c,
                CFG_UNWIND,
                match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed + 2) | (F + 0x900) as u64;
            c.g[A1][0] = high_bits(&mut r, seed + 3) | profile as u64;
            c.g[A2][0] = high_bits(&mut r, seed + 4) | char_low as u64;
            c.g[A3][0] = kind;
        });
    }
}
