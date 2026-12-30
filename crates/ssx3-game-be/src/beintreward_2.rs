//! `beintreward_2` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintreward-2`): the reward unlock queries, thresholds/tiers, granted-bit
//! accessors, rival/medal reward paths, collectible/mission completion handlers and the new
//! rewards object helpers from `src/be/beintreward.cpp`.
//!
//! The reward records at `0x004a6ca8` (`profile * 0x9b50 + slot * 0xf88`), the threshold tables at
//! `0x0045afe8` / `0x0045b018` / `0x0045b048`, the collectible/mission completion targets at
//! `0x00440f48` / `0x00440f58`, the track table at `0x0043d950`, the new-rewards object at
//! `0x004c3ef0` and the rewards-file pointer at `0x004c3e98` stay in guest RAM at their real
//! layouts and are reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), returning the callee's whole 64-bit `v0`;
//! callees reached through the call table stay address calls too (including same-unit calls
//! such as `BERewardInt_HasPointsTier`). Wrappers that return a callee's value pass all 64 bits
//! through (not `set_ret` on a `u32`). The bit helpers reproduce the old signed/whole-index
//! branch (`index >= 0` uses `index >> 3`; negative indices fall back to `index + 7`) and the
//! logical-low-word byte offset with arithmetic-low-word shift. The tier loops keep the old
//! 64-bit signed comparisons, descending threshold scans and event back-edge checks.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! `mult` LO/HI leftovers, stale argument registers for callees that ignore them (only the
//! consumed lanes are passed), and event back-edge unwind/resume in the 60 Hz boundary fixtures
//! (native code charges no cycles so no event is due). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BEREWARD_INT_TEST_BIT: u32 = 0x0015_7430;
const BE_GET_CHAR_PROFILE_EVENT_RECORD: u32 = 0x0015_2398;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_MISSION_INT_COUNT_COLLECTED_BITS_ON_PEAK: u32 = 0x0015_3708;
const BE_MISSION_INT_COUNT_COMPLETED_ON_PEAK_FOR: u32 = 0x0015_44d0;
const BE_ECON_INT_GET_TOTAL_EARNED: u32 = 0x0015_09c0;
const BEREWARD_INT_HAS_POINTS_TIER: u32 = 0x0015_8af0;
const BEREWARD_INT_IS_BETTER_PLACE: u32 = 0x0015_6a60;
const BEREWARD_INT_COUNT_NEW_REWARDS: u32 = 0x0015_a6f0;
const BEREWARD_INT_ADD_NEW_REWARD: u32 = 0x0015_a628;
const BEREWARD_INT_GET_MEDAL_REWARD_ID: u32 = 0x0015_9080;
const BEREWARD_INT_IS_REWARD_GRANTED: u32 = 0x0015_a2e0;
const BEREWARD_INT_GRANT_REWARD: u32 = 0x0015_9cd0;
const BE_MISSION_INT_COUNT_COLLECTED_ON_PEAK: u32 = 0x0015_35c0;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BEREWARD_INT_IS_PEAK_GOAL_COMPLETE: u32 = 0x0015_7bf0;
const BEREWARD_INT_GET_NEXT_COLLECTIBLE_THRESHOLD: u32 = 0x0015_8c80;
const BEREWARD_INT_GRANT_MEDAL_REWARD: u32 = 0x0015_9170;
const BEREWARD_INT_IS_PEAK_FULLY_COMPLETED: u32 = 0x0015_77e0;
const BE_MISSION_INT_COUNT_COMPLETED_ON_PEAK: u32 = 0x0015_43e0;
const BEREWARD_INT_GET_NEXT_MISSION_THRESHOLD: u32 = 0x0015_8d58;
const REWARD_TEST_GRANTED_BIT: u32 = 0x0015_a320;
const BEREWARD_INT_CLEAR_NEW_REWARDS: u32 = 0x0015_a510;
const MEM_SET: u32 = 0x003e_6448;

// --- Guest data, constants and field offsets. -------------------------------------------------

const REWARD_BASE: u32 = 0x004a_6ca8;
const REWARD_PROFILE_STRIDE: u32 = 0x9b50;
const REWARD_SLOT_STRIDE: u32 = 0x0f88;

const RECORD_AUDIO_SETTING: u32 = 0x0f80;
const RECORD_GRANTED_BITS: u32 = 0x0f28;
const RECORD_FLAGS: u32 = 0x278;

const CONCEPT_ART_UNLOCK_OFFSET: u32 = 0xf45;
const TOY_UNLOCK_OFFSET: u32 = 0xf53;
const VIDEO_UNLOCK_OFFSET: u32 = 0xf52;
const RIDER_ITEM_UNLOCK_OFFSET: u32 = 0xf57;
const RIDER_ITEM_BIT_BIAS: u32 = 0x0a;

const EVENT_RECORD_PLACE_OFFSET: u32 = 1;
const EVENT_RECORD_VALUE_OFFSET: u32 = 4;

const COLLECTIBLE_THRESHOLDS: u32 = 0x0045_afe8;
const MISSION_THRESHOLDS: u32 = 0x0045_b018;
const POINTS_THRESHOLDS: u32 = 0x0045_b048;
const COLLECTIBLE_COUNT_TARGETS: u32 = 0x0044_0f48;
const MISSION_COUNT_TARGETS: u32 = 0x0044_0f58;
const REWARD_EXPECTED_WORD: u32 = 0x0c;

const TRACK_TABLE: u32 = 0x0043_d950;
const TRACK_RECORD_STRIDE: u32 = 0x64;
const TRACK_PEAK_FIELD: u32 = 0x54;

const NEW_REWARDS: u32 = 0x004c_3ef0;
const REWARDS_FILE_PTR: u32 = 0x004c_3e98;
const NEW_REWARDS_STRINGS: u32 = 0x174;
const NEW_REWARDS_STRING_COUNT: u32 = 10;
const NEW_REWARDS_CLEAR_SIZE: u32 = 0x174;
const NEW_REWARDS_GENERATION: u32 = 0x04;
const NEW_REWARDS_STRING_0: u32 = 0x146;
const NEW_REWARDS_STRING_2: u32 = 0x170;
const NEW_REWARDS_STRING_3: u32 = 0x147;
const NEW_REWARDS_STRING_4: u32 = 0x14d;
const NEW_REWARDS_STRING_5: u32 = 0x15c;
const NEW_REWARDS_STRING_7: u32 = 0x169;
const NEW_REWARDS_STRING_8: u32 = 0x16d;

const RECORD_FLAG_BIT_13: u64 = 1 << 13;
const RECORD_FLAG_BIT_12: u64 = 1 << 12;
const RECORD_FLAG_CLEAR_12: u64 = 0xffff_ffff_ffff_efff;

const COLLECTIBLE_TIER_LOOP_EVENT: u32 = 0x0015_8a10;
const MISSION_TIER_LOOP_EVENT: u32 = 0x0015_8ab0;
const NEXT_POINTS_LOOP_EVENT: u32 = 0x0015_8c18;
const NEW_REWARDS_CTOR_LOOP_EVENT: u32 = 0x0015_a4a0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn reward_record_addr(profile: u64, slot: u64) -> u32 {
    REWARD_BASE
        .wrapping_add((slot as u32).wrapping_mul(REWARD_SLOT_STRIDE))
        .wrapping_add((profile as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
}

/// The shared body of the four `IsXUnlocked` wrappers: compute the record-relative bits pointer,
/// pass the bit (rider-item bits are biased by `-10`) and forward the whole incoming `this` lane.
fn reward_is_unlocked(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    item: u64,
    extra: u32,
    rider_item: bool,
) -> R<u64> {
    let bit = if rider_item {
        sx((item as u32).wrapping_sub(RIDER_ITEM_BIT_BIAS))
    } else {
        item
    };
    let bits = sx(reward_record_addr(profile, slot).wrapping_add(extra));
    call_full(c, BEREWARD_INT_TEST_BIT, [this, bit, bits, 0, 0, 0, 0, 0])
}

/// The shared bit-test body behind `BERewardInt_TestGrantedBit` / `BERewardInt_NewRewardsTestBit`:
/// positive indices use `index >> 3`; negative (whole-register signed) indices fall back to
/// `(index_low + 7) >> 3`; the byte index is the logical low-word shift and the bit is the
/// arithmetic low-word shift, masked to `0x1`.
fn reward_test_bit_value(c: &mut Cpu, index: u64, base: u64) -> u32 {
    let positive = (u64::MAX as i64) < (index as i64);
    let mut v1 = sx((index as u32).wrapping_add(7));
    let a0 = sx((index as u32) >> 3);
    if positive {
        v1 = index;
    }
    let addr = sx((base as u32).wrapping_add(a0 as u32));
    let q = sx(((v1 as u32) as i32 >> 3) as u32);
    let byte = c.lbu(addr as u32);
    let aligned = sx((q as u32) << 3);
    let diff = sx((index as u32).wrapping_sub(aligned as u32));
    let shifted = sx(((byte as u32) as i32 >> ((diff as u32) & 31)) as u32);
    (shifted as u32) & 1
}

/// The shared bit-set body behind `BERewardInt_SetGrantedBit` / `BERewardInt_NewRewardsSetBit`:
/// `bits[index >> 3] |= 1 << shift` with the same signed/whole index rounding as the old helper,
/// returning the whole sign-extended mask that the old body leaves in `v0`.
fn reward_set_bit_value(c: &mut Cpu, bits: u64, bit: u64) -> u32 {
    let positive = (u64::MAX as i64) < (bit as i64);
    let mut v1 = sx((bit as u32).wrapping_add(7));
    let a0 = sx((bit as u32) >> 3);
    if positive {
        v1 = bit;
    }
    let addr = sx((bits as u32).wrapping_add(a0 as u32));
    let q = sx(((v1 as u32) as i32 >> 3) as u32);
    let aligned = sx((q as u32) << 3);
    let diff = sx((bit as u32).wrapping_sub(aligned as u32));
    let shift = (diff as u32) & 31;
    let mask = sx(1u32.wrapping_shl(shift));
    let old = c.lbu(addr as u32);
    c.sb(addr as u32, old | mask);
    mask as u32
}

// --- BERewardInt_IsConceptArtUnlocked (0x00157de0). ------------------------------------------

/// `bool BERewardInt_IsConceptArtUnlocked(self, profile, slot, bit)` (0x157de0).
pub fn be_reward_int_is_concept_art_unlocked(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    item: u64,
) -> R<u64> {
    reward_is_unlocked(
        c,
        this,
        profile,
        slot,
        item,
        CONCEPT_ART_UNLOCK_OFFSET,
        false,
    )
}

// --- BERewardInt_IsToyUnlocked (0x00157e20). --------------------------------------------------

/// `bool BERewardInt_IsToyUnlocked(self, profile, slot, bit)` (0x157e20).
pub fn be_reward_int_is_toy_unlocked(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    item: u64,
) -> R<u64> {
    reward_is_unlocked(c, this, profile, slot, item, TOY_UNLOCK_OFFSET, false)
}

// --- BERewardInt_IsVideoUnlocked (0x00157e60). ------------------------------------------------

/// `bool BERewardInt_IsVideoUnlocked(self, profile, slot, bit)` (0x157e60).
pub fn be_reward_int_is_video_unlocked(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    item: u64,
) -> R<u64> {
    reward_is_unlocked(c, this, profile, slot, item, VIDEO_UNLOCK_OFFSET, false)
}

// --- BERewardInt_IsRiderItemUnlocked (0x00157ee0). --------------------------------------------

/// `bool BERewardInt_IsRiderItemUnlocked(self, profile, slot, bit)` (0x157ee0): the rider-item
/// bit index is `bit - 10`.
pub fn be_reward_int_is_rider_item_unlocked(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    item: u64,
) -> R<u64> {
    reward_is_unlocked(c, this, profile, slot, item, RIDER_ITEM_UNLOCK_OFFSET, true)
}

// --- BERewardInt_GetAudioSetting (0x00158700). ------------------------------------------------

/// `int BERewardInt_GetAudioSetting(self, profile, slot)` (0x158700): the record's `+0xf80`
/// word.
pub fn be_reward_int_get_audio_setting(c: &mut Cpu, profile: u64, slot: u64) -> u32 {
    let record = reward_record_addr(profile, slot);
    c.lw(record.wrapping_add(RECORD_AUDIO_SETTING)) as u32
}

// --- BERewardInt_GetCollectibleThreshold (0x00158870). ----------------------------------------

/// `int BERewardInt_GetCollectibleThreshold(self, peak, medal)` (0x158870): word at
/// `D_0045AFE8 + peak * 16 + medal * 4`.
pub fn be_reward_int_get_collectible_threshold(c: &mut Cpu, peak: u64, medal: u64) -> u32 {
    let offset = (medal as u32)
        .wrapping_shl(2)
        .wrapping_add((peak as u32).wrapping_shl(4));
    c.lw(COLLECTIBLE_THRESHOLDS.wrapping_add(offset)) as u32
}

// --- BERewardInt_GetMissionThreshold (0x00158890). --------------------------------------------

/// `int BERewardInt_GetMissionThreshold(self, peak, medal)` (0x158890): word at
/// `D_0045B018 + peak * 16 + medal * 4`.
pub fn be_reward_int_get_mission_threshold(c: &mut Cpu, peak: u64, medal: u64) -> u32 {
    let offset = (medal as u32)
        .wrapping_shl(2)
        .wrapping_add((peak as u32).wrapping_shl(4));
    c.lw(MISSION_THRESHOLDS.wrapping_add(offset)) as u32
}

// --- BERewardInt_GetEventBestPlace (0x00158910). ----------------------------------------------

/// `int BERewardInt_GetEventBestPlace(self, profile, slot, event, extra)` (0x158910): look up the
/// profile event record at `D_004A6CA8 + profile * 0x9b50 + slot * 0xf88` and return its signed
/// `+1` byte, or `-1` when the callee returns null.
pub fn be_reward_int_get_event_best_place(
    c: &mut Cpu,
    profile: u64,
    slot: u64,
    event: u64,
    extra: u64,
) -> R<u32> {
    let record = sx(reward_record_addr(profile, slot));
    let result = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD,
        [record, extra, event, event, 0, 0, 0, 0],
    )?;
    if result == 0 {
        return Ok(u32::MAX);
    }
    Ok(c.lb((result as u32).wrapping_add(EVENT_RECORD_PLACE_OFFSET)) as u32)
}

// --- BERewardInt_GetEventRecordValue (0x00158960). --------------------------------------------

/// `int BERewardInt_GetEventRecordValue(self, profile, slot, event, extra)` (0x158960): look up
/// the profile event record and return its `+4` word, or 0 when the callee returns null.
pub fn be_reward_int_get_event_record_value(
    c: &mut Cpu,
    profile: u64,
    slot: u64,
    event: u64,
    extra: u64,
) -> R<u32> {
    let record = sx(reward_record_addr(profile, slot));
    let result = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD,
        [record, extra, event, event, 0, 0, 0, 0],
    )?;
    if result == 0 {
        return Ok(0);
    }
    Ok(c.lw((result as u32).wrapping_add(EVENT_RECORD_VALUE_OFFSET)) as u32)
}

// --- BERewardInt_GetCollectibleTier (0x001589b0). ---------------------------------------------

/// `int BERewardInt_GetCollectibleTier(self, profile, slot, peak)` (0x1589b0): count the
/// collected bits on the peak through the mission interface, then scan the four descending
/// thresholds at `D_0045AFE8 + peak * 16`; returns the first tier index whose threshold is not
/// above the count, or `-1` when all four thresholds are above it.
pub fn be_reward_int_get_collectible_tier(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    peak: u64,
) -> R<u32> {
    let library = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, 0x0a, 0, 0, 0, 0, 0, 0],
    )?;
    let count = call_full(
        c,
        BE_MISSION_INT_COUNT_COLLECTED_BITS_ON_PEAK,
        [interface, profile, slot, peak, 0, 0, 0, 0],
    )?;
    let mut index = 0u32;
    let mut ptr = COLLECTIBLE_THRESHOLDS.wrapping_add((peak as u32).wrapping_shl(4));
    loop {
        let threshold = c.lw(ptr);
        if (count as i64) < (threshold as i64) {
            index = index.wrapping_add(1);
        } else {
            return Ok(index);
        }
        ptr = ptr.wrapping_add(4);
        if (index as i64) < 4 {
            if event_due(c) {
                deliver_event_here(c, COLLECTIBLE_TIER_LOOP_EVENT);
            }
            continue;
        }
        return Ok(u32::MAX);
    }
}

// --- BERewardInt_GetMissionTier (0x00158a50). -------------------------------------------------

/// `int BERewardInt_GetMissionTier(self, profile, slot, peak)` (0x158a50): count the completed
/// challenges on the peak, then scan the four descending thresholds at `D_0045B018 + peak * 16`.
pub fn be_reward_int_get_mission_tier(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    peak: u64,
) -> R<u32> {
    let library = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, 0x0a, 0, 0, 0, 0, 0, 0],
    )?;
    let count = call_full(
        c,
        BE_MISSION_INT_COUNT_COMPLETED_ON_PEAK_FOR,
        [interface, profile, slot, peak, 0, 0, 0, 0],
    )?;
    let mut index = 0u32;
    let mut ptr = MISSION_THRESHOLDS.wrapping_add((peak as u32).wrapping_shl(4));
    loop {
        let threshold = c.lw(ptr);
        if (count as i64) < (threshold as i64) {
            index = index.wrapping_add(1);
        } else {
            return Ok(index);
        }
        ptr = ptr.wrapping_add(4);
        if (index as i64) < 4 {
            if event_due(c) {
                deliver_event_here(c, MISSION_TIER_LOOP_EVENT);
            }
            continue;
        }
        return Ok(u32::MAX);
    }
}

// --- BERewardInt_HasPointsTier (0x00158af0). -------------------------------------------------

/// `int BERewardInt_HasPointsTier(self, profile, slot, medal)` (0x158af0): compare the profile's
/// total earned money (unsigned whole 64-bit) with `D_0045B048[medal]` (sign-extended word);
/// returns `1` when earned is at least the target and `-1` otherwise.
pub fn berewardint_has_points_tier(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    medal: u64,
) -> R<u64> {
    let library = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, 0x0b, 0, 0, 0, 0, 0, 0],
    )?;
    let earned = call_full(
        c,
        BE_ECON_INT_GET_TOTAL_EARNED,
        [interface, profile, slot, 0, 0, 0, 0, 0],
    )?;
    let ptr = POINTS_THRESHOLDS.wrapping_add((medal as u32).wrapping_shl(2));
    let threshold = c.lw(ptr);
    Ok(if earned < threshold { u64::MAX } else { 1 })
}

// --- BERewardInt_GetNextPointsThreshold (0x00158be0). ----------------------------------------

/// `int BERewardInt_GetNextPointsThreshold(self, profile, slot)` (0x158be0): scan the three
/// points tiers starting at medal 0 until `IsBetterPlace(-1, tier)` is false, returning the
/// threshold at the current index; returns 0 when all three tiers are still better.
pub fn be_reward_int_get_next_points_threshold(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
) -> R<u32> {
    let mut counter = 0u32;
    let mut ptr = POINTS_THRESHOLDS;
    loop {
        let tier = call_full(
            c,
            BEREWARD_INT_HAS_POINTS_TIER,
            [this, profile, slot, sx(counter), 0, 0, 0, 0],
        )?;
        let better = call_full(
            c,
            BEREWARD_INT_IS_BETTER_PLACE,
            [this, u64::MAX, tier, 0, 0, 0, 0, 0],
        )?;
        counter = counter.wrapping_add(1);
        if better == 0 {
            return Ok(c.lw(ptr) as u32);
        }
        ptr = ptr.wrapping_add(4);
        if (counter as i64) < 3 {
            if event_due(c) {
                deliver_event_here(c, NEXT_POINTS_LOOP_EVENT);
            }
            continue;
        }
        return Ok(0);
    }
}

// --- BERewardInt_GetNewRewards (0x00158f20). -------------------------------------------------

/// `NewRewards* BERewardInt_GetNewRewards(void)` (0x158f20): the new-rewards object pointer.
pub fn be_reward_int_get_new_rewards() -> u32 {
    NEW_REWARDS
}

// --- BERewardInt_GetNewRewardTotal (0x00158f30). ----------------------------------------------

/// `int BERewardInt_GetNewRewardTotal(void)` (0x158f30): count the new rewards, forwarding the
/// whole 64-bit `v0`.
pub fn be_reward_int_get_new_reward_total(c: &mut Cpu) -> R<u64> {
    call_full(
        c,
        BEREWARD_INT_COUNT_NEW_REWARDS,
        [NEW_REWARDS as u64, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- BERewardInt_GrantRivalRewards (0x00158f60). ----------------------------------------------

/// `void BERewardInt_GrantRivalRewards(self, profile, slot, row, mode)` (0x158f60): mode 1 runs
/// the bit-12 new-reward grant, mode 2 runs the bit-13 grant first and then falls through to the
/// bit-12 grant, mode 0 and other modes return. Each set flag clears its bit in the record's
/// 64-bit `+0x278` flags word and records a new reward at `slot * 3 + {2,1}`. Returns the live
/// `v0` the old body leaves (the last callee's whole `v0` or the mask/switch word).
pub fn be_reward_int_grant_rival_rewards(
    c: &mut Cpu,
    profile: u64,
    slot: u64,
    row: u64,
    mode: u64,
) -> R<u64> {
    if mode == 1 {
        // fall through to case 1
    } else if (mode as i64) < 2 {
        return Ok(1);
    } else if mode != 2 {
        return Ok(2);
    } else {
        let record = reward_record_addr(profile, slot);
        let flags_addr = record.wrapping_add(RECORD_FLAGS);
        let flags = c.ld(flags_addr);
        if flags & RECORD_FLAG_BIT_13 != 0 {
            c.sd(flags_addr, flags & !RECORD_FLAG_BIT_13);
            let reward_index = sx((slot as u32).wrapping_mul(3).wrapping_add(2));
            let _ = call_full(
                c,
                BEREWARD_INT_ADD_NEW_REWARD,
                [NEW_REWARDS as u64, row, 2, reward_index, 0, 0, 0, 0],
            )?;
        }
    }
    let record = reward_record_addr(profile, slot);
    let flags_addr = record.wrapping_add(RECORD_FLAGS);
    let flags = c.ld(flags_addr);
    if flags & RECORD_FLAG_BIT_12 == 0 {
        return Ok(RECORD_FLAG_CLEAR_12);
    }
    c.sd(flags_addr, flags & !RECORD_FLAG_BIT_12);
    let reward_index = sx((slot as u32).wrapping_mul(3).wrapping_add(1));
    call_full(
        c,
        BEREWARD_INT_ADD_NEW_REWARD,
        [NEW_REWARDS as u64, row, 2, reward_index, 0, 0, 0, 0],
    )
}

// --- BERewardInt_GetMedalRewardId (0x00159080). ----------------------------------------------

/// `int BERewardInt_GetMedalRewardId(self, profile, slot, kind, tier)` (0x159080): `tier` in
/// 0..=3 and `kind` in 0..=2 map to `5 + tier * 3 + kind`; every other whole 64-bit value returns
/// `-1`.
pub fn bereward_int_get_medal_reward_id(tier: u64, kind: u64) -> u32 {
    let base = match tier {
        0 => 5,
        1 => 8,
        2 => 11,
        3 => 14,
        _ => return u32::MAX,
    };
    let add = match kind {
        0 => 0,
        1 => 1,
        2 => 2,
        _ => return u32::MAX,
    };
    base + add
}

// --- BERewardInt_GrantMedalReward (0x00159170). ----------------------------------------------

/// `void BERewardInt_GrantMedalReward(self, profile, slot, kind, tier)` (0x159170): resolve the
/// medal reward id, and when the bit is not yet granted grant it. Leaves the last callee's whole
/// `v0`.
pub fn be_reward_int_grant_medal_reward(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    kind: u64,
    tier: u64,
) -> R<u64> {
    let bit = call_full(
        c,
        BEREWARD_INT_GET_MEDAL_REWARD_ID,
        [this, profile, slot, kind, tier, 0, 0, 0],
    )?;
    let granted = call_full(
        c,
        BEREWARD_INT_IS_REWARD_GRANTED,
        [this, profile, slot, bit, 0, 0, 0, 0],
    )?;
    if granted != 0 {
        return Ok(granted);
    }
    call_full(
        c,
        BEREWARD_INT_GRANT_REWARD,
        [this, profile, slot, bit, 0, 0, 0, 0],
    )
}

// --- BERewardInt_OnCollectibleCollected (0x001599a0). ----------------------------------------

/// `void BERewardInt_OnCollectibleCollected(self, rider, peak)` (0x1599a0): count the peak's
/// collected bits; return while the target at `D_00440F48[peak]` is not positive or the count is
/// below it; otherwise advance the target, grant the peak medal when the previous goal state and
/// count match `D_0045AFE8[peak][3]`, and handle the full completion reward. Leaves the live
/// whole `v0`.
pub fn be_reward_int_on_collectible_collected(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    peak: u64,
) -> R<u64> {
    let library = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, 0x0a, 0, 0, 0, 0, 0, 0],
    )?;
    let cur = call_full(
        c,
        BE_MISSION_INT_COUNT_COLLECTED_ON_PEAK,
        [interface, rider, peak, 0, 0, 0, 0, 0],
    )?;
    let target_ptr = COLLECTIBLE_COUNT_TARGETS.wrapping_add((peak as u32).wrapping_shl(2));
    let limit = c.lw(target_ptr);
    let live = ((cur as i64) < (limit as i64)) as u64;
    if (limit as i64) <= 0 || live != 0 {
        return Ok(live);
    }
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let was = call_full(
        c,
        BEREWARD_INT_IS_PEAK_GOAL_COMPLETE,
        [this, profile, character, peak, 2, 0, 0, 0],
    )?;
    let next = call_full(
        c,
        BEREWARD_INT_GET_NEXT_COLLECTIBLE_THRESHOLD,
        [this, profile, character, peak, 0, 0, 0, 0],
    )?;
    c.sw(target_ptr, next);
    if was != 0 {
        let expected_ptr = COLLECTIBLE_THRESHOLDS
            .wrapping_add((peak as u32).wrapping_shl(4))
            .wrapping_add(REWARD_EXPECTED_WORD);
        let expected = c.lw(expected_ptr);
        if cur == expected {
            let _ = call_full(
                c,
                BEREWARD_INT_GRANT_MEDAL_REWARD,
                [this, profile, character, peak, 2, 0, 0, 0],
            )?;
        }
    }
    let full = call_full(
        c,
        BEREWARD_INT_IS_PEAK_FULLY_COMPLETED,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    if full == 0 {
        return Ok(full);
    }
    let granted = call_full(
        c,
        BEREWARD_INT_IS_REWARD_GRANTED,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    if granted != 0 {
        return Ok(granted);
    }
    call_full(
        c,
        BEREWARD_INT_GRANT_REWARD,
        [this, profile, character, 0, 0, 0, 0, 0],
    )
}

// --- BERewardInt_OnMissionCompleted (0x00159b08). --------------------------------------------

/// `void BERewardInt_OnMissionCompleted(self, rider, peak)` (0x159b08): count the peak's
/// completed big challenges at `D_00440F58[peak]`, then mirror the collectible completion path
/// using `D_0045B018[peak][3]` as the expected count.
pub fn be_reward_int_on_mission_completed(c: &mut Cpu, this: u64, rider: u64, peak: u64) -> R<u64> {
    let library = call_full(c, BE_LIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        [library, 0x0a, 0, 0, 0, 0, 0, 0],
    )?;
    let cur = call_full(
        c,
        BE_MISSION_INT_COUNT_COMPLETED_ON_PEAK,
        [interface, peak, 0, 0, 0, 0, 0, 0],
    )?;
    let target_ptr = MISSION_COUNT_TARGETS.wrapping_add((peak as u32).wrapping_shl(2));
    let limit = c.lw(target_ptr);
    let live = ((cur as i64) < (limit as i64)) as u64;
    if (limit as i64) <= 0 || live != 0 {
        return Ok(live);
    }
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let was = call_full(
        c,
        BEREWARD_INT_IS_PEAK_GOAL_COMPLETE,
        [this, profile, character, peak, 2, 0, 0, 0],
    )?;
    let next = call_full(
        c,
        BEREWARD_INT_GET_NEXT_MISSION_THRESHOLD,
        [this, profile, character, peak, 0, 0, 0, 0],
    )?;
    c.sw(target_ptr, next);
    if was != 0 {
        let expected_ptr = MISSION_THRESHOLDS
            .wrapping_add((peak as u32).wrapping_shl(4))
            .wrapping_add(REWARD_EXPECTED_WORD);
        let expected = c.lw(expected_ptr);
        if cur == expected {
            let _ = call_full(
                c,
                BEREWARD_INT_GRANT_MEDAL_REWARD,
                [this, profile, character, peak, 2, 0, 0, 0],
            )?;
        }
    }
    let full = call_full(
        c,
        BEREWARD_INT_IS_PEAK_FULLY_COMPLETED,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    if full == 0 {
        return Ok(full);
    }
    let granted = call_full(
        c,
        BEREWARD_INT_IS_REWARD_GRANTED,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    if granted != 0 {
        return Ok(granted);
    }
    call_full(
        c,
        BEREWARD_INT_GRANT_REWARD,
        [this, profile, character, 0, 0, 0, 0, 0],
    )
}

// --- BERewardInt_IsRewardGranted (0x0015a2e0). -----------------------------------------------

/// `bool BERewardInt_IsRewardGranted(self, profile, slot, bit)` (0x15a2e0): test the granted bit
/// at the record's `+0xf28`, forwarding the whole incoming lanes and returning the callee's
/// whole `v0`.
pub fn be_reward_int_is_reward_granted(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    slot: u64,
    bit: u64,
) -> R<u64> {
    let bits = sx(reward_record_addr(profile, slot).wrapping_add(RECORD_GRANTED_BITS));
    call_full(
        c,
        REWARD_TEST_GRANTED_BIT,
        [this, bit, bits, bit, 0, 0, 0, 0],
    )
}

// --- BERewardInt_TestGrantedBit (0x0015a320). ------------------------------------------------

/// `bool BERewardInt_TestGrantedBit(self, bit, bits)` (0x15a320): the granted-bit test.
pub fn reward_test_granted_bit(c: &mut Cpu, index: u64, base: u64) -> u32 {
    reward_test_bit_value(c, index, base)
}

// --- BERewardInt_SetGrantedBit (0x0015a358). -------------------------------------------------

/// `void BERewardInt_SetGrantedBit(self, bit, bits)` (0x15a358): set the granted bit and leave
/// the sign-extended bit mask in `v0`.
pub fn be_reward_int_set_granted_bit(c: &mut Cpu, bit: u64, bits: u64) -> u32 {
    reward_set_bit_value(c, bits, bit)
}

// --- BERewardInt_GetTrackPeak (0x0015a398). --------------------------------------------------

/// `int BERewardInt_GetTrackPeak(int index)` (0x15a398): the `+0x54` word of the `index`-th
/// 0x64-byte track record at `D_0043D950`.
pub fn be_reward_int_get_track_peak(c: &mut Cpu, index: u64) -> u32 {
    let offset = (index as u32).wrapping_mul(TRACK_RECORD_STRIDE);
    let ptr = TRACK_TABLE
        .wrapping_add(offset)
        .wrapping_add(TRACK_PEAK_FIELD);
    c.lw(ptr) as u32
}

// --- BERewardInt_GetRewardsFile (0x0015a478). ------------------------------------------------

/// `void* BERewardInt_GetRewardsFile(void)` (0x15a478): the rewards-file pointer.
pub fn be_reward_int_get_rewards_file() -> u32 {
    REWARDS_FILE_PTR
}

// --- BERewardInt_NewRewardsCtor (0x0015a488). ------------------------------------------------

/// `NewRewards* BERewardInt_NewRewardsCtor(NewRewards* self)` (0x15a488): zero the ten string
/// slots at `+0x174..+0x198`, seed the seven literal string pointers, clear the rest of the
/// object and return the whole incoming `self`.
pub fn be_reward_int_new_rewards_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let base = this as u32;
    let mut remaining: i32 = NEW_REWARDS_STRING_COUNT as i32 - 1;
    let mut offset = NEW_REWARDS_STRINGS.wrapping_add(4 * (NEW_REWARDS_STRING_COUNT - 1));
    loop {
        c.sw(base.wrapping_add(offset), 0);
        remaining -= 1;
        offset = offset.wrapping_sub(4);
        if remaining >= 0 {
            if event_due(c) {
                deliver_event_here(c, NEW_REWARDS_CTOR_LOOP_EVENT);
            }
            continue;
        }
        break;
    }
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS),
        sx(base.wrapping_add(NEW_REWARDS_STRING_0)),
    );
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS + 8),
        sx(base.wrapping_add(NEW_REWARDS_STRING_2)),
    );
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS + 0x0c),
        sx(base.wrapping_add(NEW_REWARDS_STRING_3)),
    );
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS + 0x10),
        sx(base.wrapping_add(NEW_REWARDS_STRING_4)),
    );
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS + 0x14),
        sx(base.wrapping_add(NEW_REWARDS_STRING_5)),
    );
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS + 0x1c),
        sx(base.wrapping_add(NEW_REWARDS_STRING_7)),
    );
    c.sw(
        base.wrapping_add(NEW_REWARDS_STRINGS + 0x20),
        sx(base.wrapping_add(NEW_REWARDS_STRING_8)),
    );
    let _ = call_full(
        c,
        BEREWARD_INT_CLEAR_NEW_REWARDS,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this)
}

// --- BERewardInt_ClearNewRewards (0x0015a510). -----------------------------------------------

/// `void BERewardInt_ClearNewRewards(NewRewards* self)` (0x15a510): clear the first `0x174`
/// bytes with `memset(self, 0, 0x174)` and store the `short` generation `-1` at `+4`; leaves
/// `0xffff_ffff_ffff_ffff` in `v0`.
pub fn be_reward_int_clear_new_rewards(c: &mut Cpu, this: u64) -> R<u64> {
    let _ = call_full(
        c,
        MEM_SET,
        [this, 0, NEW_REWARDS_CLEAR_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    c.sh((this as u32).wrapping_add(NEW_REWARDS_GENERATION), 0xffff);
    Ok(u64::MAX)
}

// --- BERewardInt_NewRewardsSetBit (0x0015a5b0). ----------------------------------------------

/// `void BERewardInt_NewRewardsSetBit(self, bit, bits)` (0x15a5b0): set a new-reward bit and
/// leave the sign-extended mask in `v0`.
pub fn be_reward_int_new_rewards_set_bit(c: &mut Cpu, bit: u64, bits: u64) -> u32 {
    reward_set_bit_value(c, bits, bit)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, value: u32) {
    set_ret(c, value);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u64(c: &mut Cpu, ra: u64, value: u64) {
    c.g[V0][0] = value;
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(value) = r {
        done_u32(c, ra, value);
    }
}

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(value) = r {
        done_u64(c, ra, value);
    }
}

fn a_be_reward_int_is_concept_art_unlocked(c: &mut Cpu) {
    adapt(c, e_be_reward_int_is_concept_art_unlocked)
}

fn e_be_reward_int_is_concept_art_unlocked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_is_concept_art_unlocked(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_reward_int_is_toy_unlocked(c: &mut Cpu) {
    adapt(c, e_be_reward_int_is_toy_unlocked)
}

fn e_be_reward_int_is_toy_unlocked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_is_toy_unlocked(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_reward_int_is_video_unlocked(c: &mut Cpu) {
    adapt(c, e_be_reward_int_is_video_unlocked)
}

fn e_be_reward_int_is_video_unlocked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_is_video_unlocked(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_reward_int_is_rider_item_unlocked(c: &mut Cpu) {
    adapt(c, e_be_reward_int_is_rider_item_unlocked)
}

fn e_be_reward_int_is_rider_item_unlocked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_is_rider_item_unlocked(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_reward_int_get_audio_setting(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_audio_setting)
}

fn e_be_reward_int_get_audio_setting(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_audio_setting(
        c,
        a.d(1),
        a.d(2),
    )))
}

fn a_be_reward_int_get_collectible_threshold(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_collectible_threshold)
}

fn e_be_reward_int_get_collectible_threshold(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_collectible_threshold(
        c,
        a.d(1),
        a.d(2),
    )))
}

fn a_be_reward_int_get_mission_threshold(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_mission_threshold)
}

fn e_be_reward_int_get_mission_threshold(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_mission_threshold(
        c,
        a.d(1),
        a.d(2),
    )))
}

fn a_be_reward_int_get_event_best_place(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_event_best_place)
}

fn e_be_reward_int_get_event_best_place(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_event_best_place(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_be_reward_int_get_event_record_value(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_event_record_value)
}

fn e_be_reward_int_get_event_record_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_event_record_value(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_be_reward_int_get_collectible_tier(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_collectible_tier)
}

fn e_be_reward_int_get_collectible_tier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_collectible_tier(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_reward_int_get_mission_tier(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_mission_tier)
}

fn e_be_reward_int_get_mission_tier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_mission_tier(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_berewardint_has_points_tier(c: &mut Cpu) {
    adapt(c, e_berewardint_has_points_tier)
}

fn e_berewardint_has_points_tier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(berewardint_has_points_tier(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_reward_int_get_next_points_threshold(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_next_points_threshold)
}

fn e_be_reward_int_get_next_points_threshold(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_next_points_threshold(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_reward_int_get_new_rewards(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = be_reward_int_get_new_rewards();
    done_u32(c, ra, value);
}

fn a_be_reward_int_get_new_reward_total(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_new_reward_total)
}

fn e_be_reward_int_get_new_reward_total(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(be_reward_int_get_new_reward_total(c)?))
}

fn a_be_reward_int_grant_rival_rewards(c: &mut Cpu) {
    adapt(c, e_be_reward_int_grant_rival_rewards)
}

fn e_be_reward_int_grant_rival_rewards(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_grant_rival_rewards(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_bereward_int_get_medal_reward_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = bereward_int_get_medal_reward_id(arg64(c, 4), arg64(c, 3));
    done_u32(c, ra, value);
}

fn a_be_reward_int_grant_medal_reward(c: &mut Cpu) {
    adapt(c, e_be_reward_int_grant_medal_reward)
}

fn e_be_reward_int_grant_medal_reward(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_grant_medal_reward(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_be_reward_int_on_collectible_collected(c: &mut Cpu) {
    adapt(c, e_be_reward_int_on_collectible_collected)
}

fn e_be_reward_int_on_collectible_collected(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_on_collectible_collected(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_reward_int_on_mission_completed(c: &mut Cpu) {
    adapt(c, e_be_reward_int_on_mission_completed)
}

fn e_be_reward_int_on_mission_completed(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_on_mission_completed(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_reward_int_is_reward_granted(c: &mut Cpu) {
    adapt(c, e_be_reward_int_is_reward_granted)
}

fn e_be_reward_int_is_reward_granted(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_is_reward_granted(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_reward_test_granted_bit(c: &mut Cpu) {
    adapt(c, e_reward_test_granted_bit)
}

fn e_reward_test_granted_bit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(reward_test_granted_bit(c, a.d(1), a.d(2))))
}

fn a_be_reward_int_set_granted_bit(c: &mut Cpu) {
    adapt(c, e_be_reward_int_set_granted_bit)
}

fn e_be_reward_int_set_granted_bit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_set_granted_bit(c, a.d(1), a.d(2))))
}

fn a_be_reward_int_get_track_peak(c: &mut Cpu) {
    adapt(c, e_be_reward_int_get_track_peak)
}

fn e_be_reward_int_get_track_peak(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_get_track_peak(c, a.d(1))))
}

fn a_be_reward_int_get_rewards_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = be_reward_int_get_rewards_file();
    done_u32(c, ra, value);
}

fn a_be_reward_int_new_rewards_ctor(c: &mut Cpu) {
    adapt(c, e_be_reward_int_new_rewards_ctor)
}

fn e_be_reward_int_new_rewards_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_new_rewards_ctor(c, a.d(0))?))
}

fn a_be_reward_int_clear_new_rewards(c: &mut Cpu) {
    adapt(c, e_be_reward_int_clear_new_rewards)
}

fn e_be_reward_int_clear_new_rewards(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_reward_int_clear_new_rewards(c, a.d(0))?))
}

fn a_be_reward_int_new_rewards_set_bit(c: &mut Cpu) {
    adapt(c, e_be_reward_int_new_rewards_set_bit)
}

fn e_be_reward_int_new_rewards_set_bit(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_reward_int_new_rewards_set_bit(
        c,
        a.d(1),
        a.d(2),
    )))
}

/// The replacements of this unit: (address, adapter, name).
/// BERewardInt_NewRewardsCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_int_new_rewards_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015a488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_int_new_rewards_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_reward_int_new_rewards_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_OnCollectibleCollected called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_int_on_collectible_collected(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001599a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_int_on_collectible_collected)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_reward_int_on_collectible_collected(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_OnMissionCompleted called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_int_on_mission_completed(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00159b08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_int_on_mission_completed)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_reward_int_on_mission_completed(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_GetAudioSetting called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_int_get_audio_setting(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00158700;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_int_get_audio_setting)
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
        let ra = c.g[RA][0];
        let value =
            be_reward_int_get_audio_setting(c, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        done_u32(c, ra, value);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_GetEventBestPlace called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_reward_int_get_event_best_place(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00158910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_reward_int_get_event_best_place)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_reward_int_get_event_best_place(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
        );
        done_u32_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_7de0,
        a_be_reward_int_is_concept_art_unlocked,
        "BERewardInt_IsConceptArtUnlocked",
    ),
    (
        0x0015_7e20,
        a_be_reward_int_is_toy_unlocked,
        "BERewardInt_IsToyUnlocked",
    ),
    (
        0x0015_7e60,
        a_be_reward_int_is_video_unlocked,
        "BERewardInt_IsVideoUnlocked",
    ),
    (
        0x0015_7ee0,
        a_be_reward_int_is_rider_item_unlocked,
        "BERewardInt_IsRiderItemUnlocked",
    ),
    (
        0x0015_8700,
        a_be_reward_int_get_audio_setting,
        "BERewardInt_GetAudioSetting",
    ),
    (
        0x0015_8870,
        a_be_reward_int_get_collectible_threshold,
        "BERewardInt_GetCollectibleThreshold",
    ),
    (
        0x0015_8890,
        a_be_reward_int_get_mission_threshold,
        "BERewardInt_GetMissionThreshold",
    ),
    (
        0x0015_8910,
        a_be_reward_int_get_event_best_place,
        "BERewardInt_GetEventBestPlace",
    ),
    (
        0x0015_8960,
        a_be_reward_int_get_event_record_value,
        "BERewardInt_GetEventRecordValue",
    ),
    (
        0x0015_89b0,
        a_be_reward_int_get_collectible_tier,
        "BERewardInt_GetCollectibleTier",
    ),
    (
        0x0015_8a50,
        a_be_reward_int_get_mission_tier,
        "BERewardInt_GetMissionTier",
    ),
    (
        0x0015_8af0,
        a_berewardint_has_points_tier,
        "BERewardInt_HasPointsTier",
    ),
    (
        0x0015_8be0,
        a_be_reward_int_get_next_points_threshold,
        "BERewardInt_GetNextPointsThreshold",
    ),
    (
        0x0015_8f20,
        a_be_reward_int_get_new_rewards,
        "BERewardInt_GetNewRewards",
    ),
    (
        0x0015_8f30,
        a_be_reward_int_get_new_reward_total,
        "BERewardInt_GetNewRewardTotal",
    ),
    (
        0x0015_8f60,
        a_be_reward_int_grant_rival_rewards,
        "BERewardInt_GrantRivalRewards",
    ),
    (
        0x0015_9080,
        a_bereward_int_get_medal_reward_id,
        "BERewardInt_GetMedalRewardId",
    ),
    (
        0x0015_9170,
        a_be_reward_int_grant_medal_reward,
        "BERewardInt_GrantMedalReward",
    ),
    (
        0x0015_99a0,
        a_be_reward_int_on_collectible_collected,
        "BERewardInt_OnCollectibleCollected",
    ),
    (
        0x0015_9b08,
        a_be_reward_int_on_mission_completed,
        "BERewardInt_OnMissionCompleted",
    ),
    (
        0x0015_a2e0,
        a_be_reward_int_is_reward_granted,
        "BERewardInt_IsRewardGranted",
    ),
    (
        0x0015_a320,
        a_reward_test_granted_bit,
        "BERewardInt_TestGrantedBit",
    ),
    (
        0x0015_a358,
        a_be_reward_int_set_granted_bit,
        "BERewardInt_SetGrantedBit",
    ),
    (
        0x0015_a398,
        a_be_reward_int_get_track_peak,
        "BERewardInt_GetTrackPeak",
    ),
    (
        0x0015_a478,
        a_be_reward_int_get_rewards_file,
        "BERewardInt_GetRewardsFile",
    ),
    (
        0x0015_a488,
        a_be_reward_int_new_rewards_ctor,
        "BERewardInt_NewRewardsCtor",
    ),
    (
        0x0015_a510,
        a_be_reward_int_clear_new_rewards,
        "BERewardInt_ClearNewRewards",
    ),
    (
        0x0015_a5b0,
        a_be_reward_int_new_rewards_set_bit,
        "BERewardInt_NewRewardsSetBit",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintreward_2`).
    const GATE: u32 = DATA + 0x3180;
    const MAGIC: u32 = 0x5e23_0019;

    /// Private fixture range: DATA + 0xd0_0000 .. DATA + 0xd4_0000.
    const F: u32 = DATA + 0xd0_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_CALLS: u32 = CFG + 0x00;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_EVENT_RECORD: u32 = CFG + 0x18;
    const CFG_LIBRARY_INSTANCE: u32 = CFG + 0x20;
    const CFG_LIBRARY_INTERFACE: u32 = CFG + 0x28;
    const CFG_COUNT: u32 = CFG + 0x30;
    const CFG_EARNED: u32 = CFG + 0x38;
    const CFG_TIERS: u32 = CFG + 0x40;
    const CFG_COUNT_NEW_REWARDS: u32 = CFG + 0x60;
    const CFG_PROFILE: u32 = CFG + 0x68;
    const CFG_CHARACTER: u32 = CFG + 0x70;
    const CFG_GOAL_COMPLETE: u32 = CFG + 0x78;
    const CFG_NEXT_THRESHOLD: u32 = CFG + 0x80;
    const CFG_FULLY_COMPLETE: u32 = CFG + 0x88;
    const CFG_IS_GRANTED: u32 = CFG + 0x90;
    const CFG_GRANT_RESULT: u32 = CFG + 0x98;

    const JOURNAL_GOAL_COMPLETE: u32 = CFG + 0x100;
    const JOURNAL_GRANT_MEDAL: u32 = CFG + 0x108;
    const JOURNAL_MEDAL_ID: u32 = CFG + 0x110;

    const EVENT_REC: u32 = F + 0x1000;
    const OBJECT_A: u32 = F + 0x3000;
    const OBJECT_B: u32 = F + 0x4000;
    const BYTE_AREA: u32 = F + 0x6000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg64(c: &mut Cpu, a: u32) -> u64 {
        c.bus.read32(a) as u64 | (c.bus.read32(a + 4) as u64) << 32
    }

    fn put_cfg64(c: &mut Cpu, a: u32, v: u64) {
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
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

    fn journal_t0(c: &mut Cpu, addr: u32) {
        c.bus.write64(addr, c.g[T0][0]);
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
        ($name:ident, $c:ident, $shard:ident, $ov:ident, $gen:ident, $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                if check_unwind($c) {
                    return;
                }
                $body
            }
        };
    }

    fake_callee!(
        fake_test_bit,
        c,
        s01,
        OVERRIDE_00157430,
        f_00157430__generated,
        {
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            c.g[V0][0] = fakes::mix(a1 ^ a2.rotate_left(17));
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_event_record,
        c,
        s01,
        OVERRIDE_00152398,
        f_00152398__generated,
        {
            let ptr = cfg64(c, CFG_EVENT_RECORD);
            c.g[V0][0] = ptr;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_library_instance,
        c,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_LIBRARY_INSTANCE);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_library_interface,
        c,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_LIBRARY_INTERFACE);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_count_collected_bits,
        c,
        s01,
        OVERRIDE_00153708,
        f_00153708__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_COUNT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_count_completed_for,
        c,
        s01,
        OVERRIDE_001544D0,
        f_001544d0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_COUNT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_econ_total_earned,
        c,
        s01,
        OVERRIDE_001509C0,
        f_001509c0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_EARNED);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_has_points_tier,
        c,
        s01,
        OVERRIDE_00158AF0,
        f_00158af0__generated,
        {
            let medal = c.g[A3][0];
            let answer = if medal <= 2 {
                cfg64(c, CFG_TIERS + 8 * medal as u32)
            } else {
                u64::MAX
            };
            c.g[V0][0] = answer;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_is_better_place,
        c,
        s01,
        OVERRIDE_00156A60,
        f_00156a60__generated,
        {
            let old = c.g[A1][0];
            let new = c.g[A2][0];
            let answer = if new == u64::MAX {
                0
            } else if old == u64::MAX {
                1
            } else {
                ((new as i64) < (old as i64)) as u64
            };
            c.g[V0][0] = answer;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_count_new_rewards,
        c,
        s01,
        OVERRIDE_0015A6F0,
        f_0015a6f0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_COUNT_NEW_REWARDS);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_add_new_reward,
        c,
        s01,
        OVERRIDE_0015A628,
        f_0015a628__generated,
        {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            c.g[V0][0] =
                fakes::mix(a0 ^ a1.rotate_left(13) ^ a2.rotate_left(29) ^ a3.rotate_left(41));
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_get_medal_reward_id,
        c,
        s01,
        OVERRIDE_00159080,
        f_00159080__generated,
        {
            journal_t0(c, JOURNAL_MEDAL_ID);
            let tier = c.g[T0][0];
            let kind = c.g[A3][0];
            let value = bereward_int_get_medal_reward_id(tier, kind);
            c.g[V0][0] = sx(value);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_is_reward_granted,
        c,
        s01,
        OVERRIDE_0015A2E0,
        f_0015a2e0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_IS_GRANTED);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_grant_reward,
        c,
        s01,
        OVERRIDE_00159CD0,
        f_00159cd0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_GRANT_RESULT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_count_collected_on_peak,
        c,
        s01,
        OVERRIDE_001535C0,
        f_001535c0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_COUNT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_get_rider_profile,
        c,
        s01,
        OVERRIDE_0014A0E0,
        f_0014a0e0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_PROFILE);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_get_rider_character,
        c,
        s01,
        OVERRIDE_0014A080,
        f_0014a080__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_CHARACTER);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_is_peak_goal_complete,
        c,
        s01,
        OVERRIDE_00157BF0,
        f_00157bf0__generated,
        {
            journal_t0(c, JOURNAL_GOAL_COMPLETE);
            let answer = cfg64(c, CFG_GOAL_COMPLETE);
            c.g[V0][0] = if c.g[T0][0] == 2 { answer } else { 0 };
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_get_next_collectible_threshold,
        c,
        s01,
        OVERRIDE_00158C80,
        f_00158c80__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_NEXT_THRESHOLD);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_grant_medal_reward,
        c,
        s01,
        OVERRIDE_00159170,
        f_00159170__generated,
        {
            journal_t0(c, JOURNAL_GRANT_MEDAL);
            c.g[V0][0] = cfg64(c, CFG_GRANT_RESULT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_is_peak_fully_completed,
        c,
        s01,
        OVERRIDE_001577E0,
        f_001577e0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_FULLY_COMPLETE);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_count_completed_on_peak,
        c,
        s01,
        OVERRIDE_001543E0,
        f_001543e0__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_COUNT);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_get_next_mission_threshold,
        c,
        s01,
        OVERRIDE_00158D58,
        f_00158d58__generated,
        {
            c.g[V0][0] = cfg64(c, CFG_NEXT_THRESHOLD);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_test_granted_bit,
        c,
        s01,
        OVERRIDE_0015A320,
        f_0015a320__generated,
        {
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            c.g[V0][0] = fakes::mix(a1 ^ a2.rotate_left(17));
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_clear_new_rewards,
        c,
        s01,
        OVERRIDE_0015A510,
        f_0015a510__generated,
        {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fake_callee!(
        fake_mem_set,
        c,
        s14,
        OVERRIDE_003E6448,
        f_003e6448__generated,
        {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0015_7430, fake_test_bit);
            hook(0x0015_2398, fake_event_record);
            hook(0x0014_dc80, fake_library_instance);
            hook(0x0014_dd58, fake_library_interface);
            hook(0x0015_3708, fake_count_collected_bits);
            hook(0x0015_44d0, fake_count_completed_for);
            hook(0x0015_09c0, fake_econ_total_earned);
            hook(0x0015_8af0, fake_has_points_tier);
            hook(0x0015_6a60, fake_is_better_place);
            hook(0x0015_a6f0, fake_count_new_rewards);
            hook(0x0015_a628, fake_add_new_reward);
            hook(0x0015_9080, fake_get_medal_reward_id);
            hook(0x0015_a2e0, fake_is_reward_granted);
            hook(0x0015_9cd0, fake_grant_reward);
            hook(0x0015_35c0, fake_count_collected_on_peak);
            hook(0x0014_a0e0, fake_get_rider_profile);
            hook(0x0014_a080, fake_get_rider_character);
            hook(0x0015_7bf0, fake_is_peak_goal_complete);
            hook(0x0015_8c80, fake_get_next_collectible_threshold);
            hook(0x0015_9170, fake_grant_medal_reward);
            hook(0x0015_77e0, fake_is_peak_fully_completed);
            hook(0x0015_43e0, fake_count_completed_on_peak);
            hook(0x0015_8d58, fake_get_next_mission_threshold);
            hook(0x0015_a320, fake_test_granted_bit);
            hook(0x0015_a510, fake_clear_new_rewards);
            hook(0x003e_6448, fake_mem_set);
        });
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

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    // --- BERewardInt_IsConceptArtUnlocked / IsToyUnlocked / IsVideoUnlocked / IsRiderItemUnlocked.
    // Branches: each wrapper makes one TestBit call; normal return and callee unwind at call 0;
    // profile/slot/item high words ignored where the old body uses low words, item forwarded whole
    // for the three bit wrappers and `item - 10` sign-extended for the rider-item wrapper; the
    // fake answer depends on the whole bit and bits-pointer lanes and the wrapper returns its whole
    // v0.

    fn setup_unlocked(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let profile = high_bits(&mut r, seed / 3) | (r.next_u32() % 4) as u64;
        let slot = high_bits(&mut r, seed / 5) | (r.next_u32() % 4) as u64;
        let item = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0001_ffff_ffff,
            4 => 0xffff_ffff_0000_000a,
            5 => 0xdead_beef_0000_0009,
            6 => sx((r.next_u32() % 64) as u32),
            _ => full64(&mut r),
        };
        if seed % 16 == 15 {
            put32(c, CFG_UNWIND, 0);
        }
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = profile;
        c.g[A2][0] = slot;
        c.g[A3][0] = item;
    }

    pair!(
        new_be_reward_int_is_concept_art_unlocked,
        a_be_reward_int_is_concept_art_unlocked
    );
    #[test]
    fn be_reward_int_is_concept_art_unlocked_boundary() {
        fakes::boundary(new_be_reward_int_is_concept_art_unlocked, 32, &|c, seed| {
            setup_unlocked(c, seed, 0x0015_7de0)
        });
    }

    pair!(
        new_be_reward_int_is_toy_unlocked,
        a_be_reward_int_is_toy_unlocked
    );
    #[test]
    fn be_reward_int_is_toy_unlocked_boundary() {
        fakes::boundary(new_be_reward_int_is_toy_unlocked, 32, &|c, seed| {
            setup_unlocked(c, seed, 0x0015_7e20)
        });
    }

    pair!(
        new_be_reward_int_is_video_unlocked,
        a_be_reward_int_is_video_unlocked
    );
    #[test]
    fn be_reward_int_is_video_unlocked_boundary() {
        fakes::boundary(new_be_reward_int_is_video_unlocked, 32, &|c, seed| {
            setup_unlocked(c, seed, 0x0015_7e60)
        });
    }

    pair!(
        new_be_reward_int_is_rider_item_unlocked,
        a_be_reward_int_is_rider_item_unlocked
    );
    #[test]
    fn be_reward_int_is_rider_item_unlocked_boundary() {
        fakes::boundary(new_be_reward_int_is_rider_item_unlocked, 32, &|c, seed| {
            setup_unlocked(c, seed, 0x0015_7ee0)
        });
    }

    // --- BERewardInt_GetAudioSetting. ---------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: none.
    // The seeded record word covers zero, one, high-bit, sign-extended-negative and random values;
    // profile/slot high words are ignored by the low-word stride arithmetic.

    pair!(
        new_be_reward_int_get_audio_setting,
        a_be_reward_int_get_audio_setting
    );
    #[test]
    fn be_reward_int_get_audio_setting_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_get_audio_setting,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_8700);
                let p_low = r.next_u32() % 4;
                let s_low = r.next_u32() % 4;
                let addr = REWARD_BASE
                    .wrapping_add(p_low.wrapping_mul(REWARD_PROFILE_STRIDE))
                    .wrapping_add(s_low.wrapping_mul(REWARD_SLOT_STRIDE))
                    .wrapping_add(RECORD_AUDIO_SETTING);
                let value = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, addr, value);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed / 3) | p_low as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 5) | s_low as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetCollectibleThreshold. ------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: none. The seeded table covers all
    // peak/medal index combinations; high words of both indices are ignored by the low-word
    // shifts/add.

    pair!(
        new_be_reward_int_get_collectible_threshold,
        a_be_reward_int_get_collectible_threshold
    );
    #[test]
    fn be_reward_int_get_collectible_threshold_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_get_collectible_threshold,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_8870);
                fill(c, &mut r, COLLECTIBLE_THRESHOLDS, 8 * 4);
                let peak = r.next_u32() % 8;
                let medal = r.next_u32() % 4;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | peak as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | medal as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetMissionThreshold. ----------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: none. Same fixture shape as the
    // collectible table.

    pair!(
        new_be_reward_int_get_mission_threshold,
        a_be_reward_int_get_mission_threshold
    );
    #[test]
    fn be_reward_int_get_mission_threshold_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_get_mission_threshold,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_8890);
                fill(c, &mut r, MISSION_THRESHOLDS, 8 * 4);
                let peak = r.next_u32() % 8;
                let medal = r.next_u32() % 4;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | peak as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | medal as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetEventBestPlace. ------------------------------------------------------
    // Branches: null callee return (-1) and non-null signed byte values (0, 1, 0x7f, 0x80, 0xff,
    // random); callee unwind at call 0; whole incoming event lane forwarded to both a2 and a3;
    // high pointer word ignored by the byte read at +1; profile/slot high words ignored by the
    // low-word record arithmetic.

    pair!(
        new_be_reward_int_get_event_best_place,
        a_be_reward_int_get_event_best_place
    );
    #[test]
    fn be_reward_int_get_event_best_place_boundary() {
        fakes::boundary(new_be_reward_int_get_event_best_place, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8910);
            let null = seed % 4 == 3;
            let ptr = if null {
                0
            } else {
                high_bits(&mut r, seed / 3) | EVENT_REC as u64
            };
            let byte = match seed % 6 {
                0 => 0u8,
                1 => 1,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => r.next_u32() as u8,
            };
            c.bus.write8(EVENT_REC + 1, byte);
            put_cfg64(c, CFG_EVENT_RECORD, ptr);
            if seed % 11 == 10 {
                put32(c, CFG_UNWIND, 0);
            }
            let event = high_bits(&mut r, seed / 5) | (1 + r.next_u32() % 7) as u64;
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 5) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 4) | (r.next_u32() % 5) as u64;
            c.g[A3][0] = event;
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_GetEventRecordValue. ----------------------------------------------------
    // Branches: null callee return (0) and non-null loaded +4 word (zero, one, 0x80000000,
    // 0x7fffffff, random); callee unwind at call 0; high pointer word ignored; whole event lane
    // forwarded to a2 and a3.

    pair!(
        new_be_reward_int_get_event_record_value,
        a_be_reward_int_get_event_record_value
    );
    #[test]
    fn be_reward_int_get_event_record_value_boundary() {
        fakes::boundary(new_be_reward_int_get_event_record_value, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8960);
            let null = seed % 4 == 3;
            let ptr = if null {
                0
            } else {
                high_bits(&mut r, seed / 3) | EVENT_REC as u64
            };
            let word = match seed % 6 {
                0 => 0u32,
                1 => 1,
                2 => 0x8000_0000,
                3 => 0x7fff_ffff,
                4 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, EVENT_REC + 4, word);
            put_cfg64(c, CFG_EVENT_RECORD, ptr);
            if seed % 11 == 10 {
                put32(c, CFG_UNWIND, 0);
            }
            let event = high_bits(&mut r, seed / 5) | (1 + r.next_u32() % 7) as u64;
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 5) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 4) | (r.next_u32() % 5) as u64;
            c.g[A3][0] = event;
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_GetCollectibleTier / GetMissionTier. ------------------------------------
    // Branches: all four threshold scans (count >= threshold -> returns 0..3), all four below
    // count -> exhausted -1; signed whole-64 count compare with positive and negative high-word
    // counts; descending thresholds [20, 15, 10, 5] and sign-extended threshold words; callee
    // unwind at each of the three call positions 0..2; event back-edge (0x158a10/0x158ab0) not
    // reached at 60 Hz.

    fn setup_tier(c: &mut Cpu, seed: u32, entry: u32, table: u32) {
        let mut r = prepare(c, seed, entry);
        let peak_low = (r.next_u32() % 4) as u32;
        let count = match seed % 6 {
            0 => 25u64,
            1 => 17,
            2 => 12,
            3 => 7,
            4 => 3,
            _ => {
                if (seed / 6) % 2 == 0 {
                    0x0000_0001_0000_0011
                } else {
                    u64::MAX
                }
            }
        };
        let thresholds = [20u32, 15, 10, 5];
        for i in 0..4 {
            put32(
                c,
                table
                    .wrapping_add(peak_low.wrapping_mul(16))
                    .wrapping_add(4 * i),
                thresholds[i as usize],
            );
        }
        put_cfg64(c, CFG_COUNT, count);
        put_cfg64(c, CFG_LIBRARY_INSTANCE, full64(&mut r));
        put_cfg64(c, CFG_LIBRARY_INTERFACE, full64(&mut r));
        if seed % 13 == 12 {
            put32(c, CFG_UNWIND, (seed / 13) % 3);
        }
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 4) as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 3) | (r.next_u32() % 4) as u64;
        c.g[A3][0] = high_bits(&mut r, seed / 4) | peak_low as u64;
    }

    pair!(
        new_be_reward_int_get_collectible_tier,
        a_be_reward_int_get_collectible_tier
    );
    #[test]
    fn be_reward_int_get_collectible_tier_boundary() {
        fakes::boundary(new_be_reward_int_get_collectible_tier, 96, &|c, seed| {
            setup_tier(c, seed, 0x0015_89b0, COLLECTIBLE_THRESHOLDS)
        });
    }

    pair!(
        new_be_reward_int_get_mission_tier,
        a_be_reward_int_get_mission_tier
    );
    #[test]
    fn be_reward_int_get_mission_tier_boundary() {
        fakes::boundary(new_be_reward_int_get_mission_tier, 96, &|c, seed| {
            setup_tier(c, seed, 0x0015_8a50, MISSION_THRESHOLDS)
        });
    }

    // --- BERewardInt_HasPointsTier. ----------------------------------------------------------
    // Branches: earned below target -> -1, equal -> 1, above -> 1; unsigned whole-64 compare
    // against sign-extended negative threshold words (0x80000000, 0xffffffff); high-word earned
    // values; callee unwind at each of the three call positions 0..2.

    pair!(
        new_berewardint_has_points_tier,
        a_berewardint_has_points_tier
    );
    #[test]
    fn berewardint_has_points_tier_boundary() {
        fakes::boundary(new_berewardint_has_points_tier, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8af0);
            let medal_low = (r.next_u32() % 4) as u32;
            let (threshold, earned) = match seed % 6 {
                0 => (100u32, 50u64),
                1 => (100, 100),
                2 => (0xffff_ffff, u64::MAX),
                3 => (100, 0x0000_0001_0000_0010),
                4 => (0x8000_0000, u64::MAX),
                _ => (0x8000_0000, 1),
            };
            put32(
                c,
                POINTS_THRESHOLDS.wrapping_add(medal_low.wrapping_mul(4)),
                threshold,
            );
            put_cfg64(c, CFG_EARNED, earned);
            put_cfg64(c, CFG_LIBRARY_INSTANCE, full64(&mut r));
            put_cfg64(c, CFG_LIBRARY_INTERFACE, full64(&mut r));
            if seed % 13 == 12 {
                put32(c, CFG_UNWIND, (seed / 13) % 3);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 4) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | (r.next_u32() % 4) as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 4) | medal_low as u64;
        });
    }

    // --- BERewardInt_GetNextPointsThreshold. -------------------------------------------------
    // Branches: HasPointsTier returns -1 at medal 0, 1 or 2 (returning threshold 0, 1 or 2), or
    // all three tiers are better (returns 0); non-canonical whole tier words whose low word is
    // -1 but high word is nonzero must compare unequal to u64::MAX in IsBetterPlace; callee unwind
    // at call positions 0..5; event back-edge (0x158c18) not reached at 60 Hz.

    pair!(
        new_be_reward_int_get_next_points_threshold,
        a_be_reward_int_get_next_points_threshold
    );
    #[test]
    fn be_reward_int_get_next_points_threshold_boundary() {
        fakes::boundary(
            new_be_reward_int_get_next_points_threshold,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_8be0);
                let scenario = seed % 4;
                let variant = seed / 4;
                let choices = [
                    5u64,
                    0x0000_0001_ffff_ffff,
                    0xffff_ffff_ffff_fffe,
                    0x8000_0000_0000_0000,
                ];
                let mut tiers = [
                    choices[(variant % 4) as usize],
                    choices[((variant + 1) % 4) as usize],
                    choices[((variant + 2) % 4) as usize],
                ];
                if scenario < 3 {
                    tiers[scenario as usize] = u64::MAX;
                }
                for i in 0..3 {
                    put_cfg64(c, CFG_TIERS + 8 * i as u32, tiers[i as usize]);
                }
                let values = [0x8000_0000u32, 0x7fff_ffff, r.next_u32(), 0xffff_ffff];
                for i in 0..4 {
                    put32(c, POINTS_THRESHOLDS.wrapping_add(4 * i), values[i as usize]);
                }
                if seed % 16 == 15 {
                    put32(c, CFG_UNWIND, (seed / 16) % 6);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 4) as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | (r.next_u32() % 4) as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BERewardInt_GetNewRewards. ----------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: none; constant pointer return.

    pair!(
        new_be_reward_int_get_new_rewards,
        a_be_reward_int_get_new_rewards
    );
    #[test]
    fn be_reward_int_get_new_rewards_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_get_new_rewards,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_8f20);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetNewRewardTotal. ------------------------------------------------------
    // Branches: normal one-call wrapper and callee unwind at call 0; the callee's whole 64-bit v0
    // (including nonzero high words) is returned unchanged; the a0 argument is the new-rewards
    // constant.

    pair!(
        new_be_reward_int_get_new_reward_total,
        a_be_reward_int_get_new_reward_total
    );
    #[test]
    fn be_reward_int_get_new_reward_total_boundary() {
        fakes::boundary(new_be_reward_int_get_new_reward_total, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8f30);
            let answer = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put_cfg64(c, CFG_COUNT_NEW_REWARDS, answer);
            if seed % 11 == 10 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_GrantRivalRewards. ------------------------------------------------------
    // Branches: mode 0 and negative (< 2) -> live v0 = 1; mode 3 and high-word > 2 -> live v0 = 2;
    // mode 1 with bit 12 clear (returns 0xffff_ffff_ffff_efff) or set (clears bit 12 and calls
    // AddNewReward with slot * 3 + 1); mode 2 with bit 13 clear/set and bit 12 clear/set (0, 1 or 2
    // calls with slot * 3 + 2 then slot * 3 + 1); high word of the 64-bit flags word is preserved
    // by the read-modify-write; unwind at call 0 and 1. Event back-edge not present.

    pair!(
        new_be_reward_int_grant_rival_rewards,
        a_be_reward_int_grant_rival_rewards
    );
    #[test]
    fn be_reward_int_grant_rival_rewards_boundary() {
        fakes::boundary(new_be_reward_int_grant_rival_rewards, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8f60);
            let scenario = seed % 12;
            let variant = seed / 12;
            let profile_low = (r.next_u32() % 4) as u32;
            let slot_low = (r.next_u32() % 4) as u32;
            let record = REWARD_BASE
                .wrapping_add(profile_low.wrapping_mul(REWARD_PROFILE_STRIDE))
                .wrapping_add(slot_low.wrapping_mul(REWARD_SLOT_STRIDE));
            let mode = match scenario {
                0 => 0u64,
                1 => u64::MAX,
                2 => 3,
                3 => 0x0000_0001_0000_0003,
                4 | 5 | 10 => 1,
                _ => 2,
            };
            let bits = match scenario {
                5 | 8 => 0x1000u64,
                7 => 0x2000,
                9 | 10 | 11 => 0x3000,
                _ => 0,
            };
            let flags = ((r.next_u32() as u64) << 32 | (r.next_u32() as u64 & !0x3000u64)) | bits;
            put64(c, record.wrapping_add(RECORD_FLAGS), flags);
            if (scenario == 9 || scenario == 11) && variant == 6 {
                put32(c, CFG_UNWIND, 0);
            }
            if (scenario == 9 || scenario == 11) && variant == 7 {
                put32(c, CFG_UNWIND, 1);
            }
            if matches!(scenario, 5 | 7 | 8 | 10) && variant == 7 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed / 2) | profile_low as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | slot_low as u64;
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = mode;
        });
    }

    // --- BERewardInt_GetMedalRewardId. -------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: every tier 0..3 and kind 0..2
    // combination (returns 5+tier*3+kind), default tier and default kind (returns -1); high-word
    // and negative whole values in both tier (t0) and kind (a3).

    pair!(
        new_bereward_int_get_medal_reward_id,
        a_bereward_int_get_medal_reward_id
    );
    #[test]
    fn bereward_int_get_medal_reward_id_boundary() {
        const TIERS: [u64; 10] = [
            0,
            1,
            2,
            3,
            4,
            5,
            u64::MAX,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0002,
            0xffff_ffff_0000_0001,
        ];
        const KINDS: [u64; 8] = [
            0,
            1,
            2,
            3,
            4,
            u64::MAX,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0002,
        ];
        fakes::boundary_mapped(
            new_bereward_int_get_medal_reward_id,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_9080);
                let tier = TIERS[(seed as usize) % TIERS.len()];
                let kind = KINDS[((seed as usize) / TIERS.len()) % KINDS.len()];
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = kind;
                c.g[T0][0] = tier;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GrantMedalReward. -------------------------------------------------------
    // Branches: valid tier/kind combinations 0..3 and 0..2, default tier and kind (id -1),
    // high-word whole tier/kind; IsRewardGranted nonzero (skip grant, return its whole v0) and
    // zero (grant reward, return its whole v0); the fake GetMedalRewardId records t0 and its
    // answer flows into IsRewardGranted's a3; unwind at call positions 0, 1 and 2.

    pair!(
        new_be_reward_int_grant_medal_reward,
        a_be_reward_int_grant_medal_reward
    );
    #[test]
    fn be_reward_int_grant_medal_reward_boundary() {
        fakes::boundary(new_be_reward_int_grant_medal_reward, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_9170);
            let scenario = seed % 8;
            let variant = seed / 8;
            let (tier, kind) = match scenario {
                0 => (0u64, 0u64),
                1 => (1, 1),
                2 => (2, 2),
                3 => (3, 0),
                4 => (4, 1),
                5 => (0, 4),
                6 => (0x0000_0001_0000_0000, 0),
                _ => (1, 2),
            };
            let nonzero = matches!(scenario, 0 | 2 | 4 | 6);
            let is_granted = if nonzero {
                match variant % 4 {
                    0 => 1u64,
                    1 => u64::MAX,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r) | 1,
                }
            } else {
                0
            };
            let grant_result = match variant % 5 {
                0 => 0u64,
                1 => 1,
                2 => u64::MAX,
                3 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put_cfg64(c, CFG_IS_GRANTED, is_granted);
            put_cfg64(c, CFG_GRANT_RESULT, grant_result);
            if matches!(scenario, 1 | 3 | 5 | 7) {
                match variant {
                    9 => put32(c, CFG_UNWIND, 0),
                    10 => put32(c, CFG_UNWIND, 1),
                    11 => put32(c, CFG_UNWIND, 2),
                    _ => {}
                }
            }
            if matches!(scenario, 0 | 2 | 4 | 6) && variant == 11 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = kind;
            c.g[T0][0] = tier;
        });
    }

    // --- BERewardInt_OnCollectibleCollected / OnMissionCompleted. ---------------------------
    // Branches: target word <= 0 (live compare result 0 or 1, including negative cur),
    // target positive with cur < target (returns 1), cur >= target with was == 0 / was != 0 and
    // cur == expected / cur != expected (grant-medal call), full-completion 0 (returns 0),
    // nonzero with IsRewardGranted nonzero (returns its v0) or zero (calls GrantReward, returns
    // its v0); high-word whole cur/was/full/granted values; the goal/medal fakes journal t0 = 2;
    // unwind at call positions 0..10 driven by scenario % 12. Event back-edges: none.

    fn setup_on_peak(c: &mut Cpu, seed: u32, entry: u32, targets: u32, expected_table: u32) {
        let mut r = prepare(c, seed, entry);
        let scenario = seed % 12;
        let variant = seed / 12;
        let peak_low = (r.next_u32() % 4) as u32;
        let (limit, cur, expected): (i32, u64, u32) = match scenario {
            0 => (0, 5, 0),
            1 => (-1, 0xffff_ffff_ffff_fffe, 0),
            2 => (10, 3, 0),
            3 => (10, 0x0000_0001_0000_000c, 0),
            4 | 5 => (10, 12, 0),
            6 | 7 => (10, 12, 13),
            8 | 9 | 10 => (10, 12, 12),
            _ => (10, 12, 13),
        };
        put32(
            c,
            targets.wrapping_add(peak_low.wrapping_mul(4)),
            limit as u32,
        );
        put32(
            c,
            expected_table
                .wrapping_add(peak_low.wrapping_mul(16))
                .wrapping_add(REWARD_EXPECTED_WORD),
            expected,
        );
        let was = match scenario {
            6..=11 => {
                if variant % 2 == 0 {
                    0x0000_0001_0000_0000
                } else {
                    u64::MAX
                }
            }
            _ => 0,
        };
        let full = match scenario {
            3 | 6 | 8 => 0,
            _ => match variant % 3 {
                0 => 1,
                1 => 0x0000_0001_0000_0000,
                _ => u64::MAX,
            },
        };
        let granted = match scenario {
            4 | 7 | 9 => match variant % 3 {
                0 => 1,
                1 => 0x0000_0001_0000_0000,
                _ => u64::MAX,
            },
            _ => 0,
        };
        let grant_result = match variant % 5 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => 0x0000_0001_0000_0000,
            _ => full64(&mut r),
        };
        put_cfg64(c, CFG_LIBRARY_INSTANCE, full64(&mut r) | 1);
        put_cfg64(c, CFG_LIBRARY_INTERFACE, full64(&mut r) | 1);
        put_cfg64(c, CFG_COUNT, cur);
        put_cfg64(c, CFG_PROFILE, full64(&mut r) | 1);
        put_cfg64(c, CFG_CHARACTER, full64(&mut r) | 1);
        put_cfg64(c, CFG_GOAL_COMPLETE, was);
        put_cfg64(c, CFG_NEXT_THRESHOLD, full64(&mut r));
        put_cfg64(c, CFG_FULLY_COMPLETE, full);
        put_cfg64(c, CFG_IS_GRANTED, granted);
        put_cfg64(c, CFG_GRANT_RESULT, grant_result);
        if variant == 11 {
            let pos = match scenario {
                0 => Some(0),
                1 => Some(1),
                2 => None,
                3 => Some(2),
                4 => Some(3),
                5 => Some(4),
                6 => Some(5),
                7 => Some(6),
                8 => Some(7),
                9 => Some(8),
                10 => Some(10),
                _ => Some(9),
            };
            if let Some(p) = pos {
                put32(c, CFG_UNWIND, p);
            }
        }
        let this = high_bits(&mut r, seed / 2) | r.next_u32() as u64 | 0x1000;
        let rider = high_bits(&mut r, seed / 4) | (1 + r.next_u32() % 7) as u64;
        let peak = high_bits(&mut r, seed / 5) | peak_low as u64;
        c.g[A0][0] = this;
        c.g[A1][0] = rider;
        c.g[A2][0] = peak;
        c.g[A3][0] = full64(&mut r);
    }

    pair!(
        new_be_reward_int_on_collectible_collected,
        a_be_reward_int_on_collectible_collected
    );
    #[test]
    fn be_reward_int_on_collectible_collected_boundary() {
        fakes::boundary(
            new_be_reward_int_on_collectible_collected,
            144,
            &|c, seed| {
                setup_on_peak(
                    c,
                    seed,
                    0x0015_99a0,
                    COLLECTIBLE_COUNT_TARGETS,
                    COLLECTIBLE_THRESHOLDS,
                )
            },
        );
    }

    pair!(
        new_be_reward_int_on_mission_completed,
        a_be_reward_int_on_mission_completed
    );
    #[test]
    fn be_reward_int_on_mission_completed_boundary() {
        fakes::boundary(new_be_reward_int_on_mission_completed, 144, &|c, seed| {
            setup_on_peak(
                c,
                seed,
                0x0015_9b08,
                MISSION_COUNT_TARGETS,
                MISSION_THRESHOLDS,
            )
        });
    }

    // --- BERewardInt_IsRewardGranted. --------------------------------------------------------
    // Branches: normal straight-line TestGrantedBit call and callee unwind at call 0; whole
    // incoming bit lane forwarded to a1 and a3, whole this to a0, sign-extended record pointer
    // (+0xf28) to a2 with high-word profile/slot arithmetic ignored; the fake answer depends on
    // the whole a1/a2 lanes and its whole v0 is returned unchanged.

    pair!(
        new_be_reward_int_is_reward_granted,
        a_be_reward_int_is_reward_granted
    );
    #[test]
    fn be_reward_int_is_reward_granted_boundary() {
        fakes::boundary(new_be_reward_int_is_reward_granted, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_a2e0);
            let bits = [
                0u64,
                1,
                u64::MAX,
                0x0000_0001_0000_0000,
                0x0000_0001_ffff_ffff,
                0xffff_ffff_0000_0003,
                5,
                8,
                32,
            ];
            let bit = bits[((seed as usize) / 8) % bits.len()];
            if seed % 13 == 12 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r) | 0x1000;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 4) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | (r.next_u32() % 4) as u64;
            c.g[A3][0] = bit;
        });
    }

    // --- BERewardInt_TestGrantedBit. ---------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: whole-signed index >= 0 (uses
    // index >> 3) versus negative (falls back to (low + 7) >> 3); shifts 0..7 for positive
    // indices and 0, 1, 25, 31 derived shifts for negative whole indices; base high word ignored;
    // filled fixture bytes cover zero/high-bit patterns.

    pair!(new_reward_test_granted_bit, a_reward_test_granted_bit);
    #[test]
    fn reward_test_granted_bit_boundary() {
        const INDICES: [u64; 20] = [
            0,
            1,
            2,
            7,
            8,
            9,
            15,
            16,
            31,
            32,
            63,
            0x0000_0001_0000_0005,
            0x1234_5678_0000_0003,
            0xffff_ffff_0000_0000,
            0xffff_ffff_0000_0001,
            0xffff_ffff_0000_0007,
            0xffff_ffff_0000_000f,
            0x8000_0000_0000_0000,
            0x8000_0000_0000_0008,
            0xdead_beef_0000_0037,
        ];
        fakes::boundary_mapped(
            new_reward_test_granted_bit,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_a320);
                fill(c, &mut r, BYTE_AREA, 0x200 / 4);
                let index = INDICES[(seed as usize) % INDICES.len()];
                let base = high_bits(&mut r, seed / 20) | BYTE_AREA as u64;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = index;
                c.g[A2][0] = base;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_SetGrantedBit / NewRewardsSetBit. ---------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: whole-signed bit >= 0 (uses bit
    // whole in the shift calculation) versus negative whole bit (falls back to low + 7); mask
    // shifts 0..7 for positive bits and 0, 1, 25, 31 for negative whole bits; the byte write
    // covers the low 8 bits of the OR, and the returned whole v0 is the sign-extended mask; base
    // high word ignored.

    fn setup_reward_bit(c: &mut Cpu, seed: u32, entry: u32) {
        const BITS: [u64; 20] = [
            0,
            1,
            2,
            7,
            8,
            9,
            15,
            16,
            31,
            32,
            63,
            0x0000_0001_0000_0005,
            0x1234_5678_0000_0003,
            0xffff_ffff_0000_0000,
            0xffff_ffff_0000_0001,
            0xffff_ffff_0000_0007,
            0xffff_ffff_0000_000f,
            0x8000_0000_0000_0000,
            0x8000_0000_0000_0008,
            0xdead_beef_0000_0037,
        ];
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, BYTE_AREA, 0x200 / 4);
        let bit = BITS[(seed as usize) % BITS.len()];
        let base = high_bits(&mut r, seed / 20) | BYTE_AREA as u64;
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = bit;
        c.g[A2][0] = base;
        c.g[A3][0] = full64(&mut r);
    }

    pair!(
        new_be_reward_int_set_granted_bit,
        a_be_reward_int_set_granted_bit
    );
    #[test]
    fn be_reward_int_set_granted_bit_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_set_granted_bit,
            80,
            &|c, seed| setup_reward_bit(c, seed, 0x0015_a358),
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetTrackPeak. -----------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: none. The seeded eight 0x64-byte
    // track records cover the stride and +0x54 field; index high words are ignored and the loaded
    // word is sign-extended in v0.

    pair!(
        new_be_reward_int_get_track_peak,
        a_be_reward_int_get_track_peak
    );
    #[test]
    fn be_reward_int_get_track_peak_boundary() {
        const INDICES: [u64; 12] = [
            0,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            0x0000_0001_0000_0003,
            0xdead_beef_0000_0006,
            0xffff_0000_0000_0002,
            0x0000_0000_0000_0007,
        ];
        fakes::boundary_mapped(
            new_be_reward_int_get_track_peak,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_a398);
                fill(c, &mut r, TRACK_TABLE, 8 * TRACK_RECORD_STRIDE / 4);
                let index = INDICES[(seed as usize / 4) % INDICES.len()];
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = index;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GetRewardsFile. ---------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: none; constant pointer return.

    pair!(
        new_be_reward_int_get_rewards_file,
        a_be_reward_int_get_rewards_file
    );
    #[test]
    fn be_reward_int_get_rewards_file_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_get_rewards_file,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0015_a478);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_NewRewardsCtor. ---------------------------------------------------------
    // Branches: all ten zero-loop iterations (0x198 down to 0x174), seven literal pointer stores,
    // ClearNewRewards call, normal return of the whole self (including nonzero high word) and
    // callee unwind at call 0; object low-word addressing with high-word self preserved in the
    // returned lane. Event back-edge (0x15a4a0) not reached at 60 Hz.

    pair!(
        new_be_reward_int_new_rewards_ctor,
        a_be_reward_int_new_rewards_ctor
    );
    #[test]
    fn be_reward_int_new_rewards_ctor_boundary() {
        fakes::boundary(new_be_reward_int_new_rewards_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_a488);
            let this_low = OBJECT_A + (seed % 4) * 0x100;
            fill(c, &mut r, this_low, 0x1a0 / 4);
            if seed % 9 == 8 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed / 3) | this_low as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_ClearNewRewards. --------------------------------------------------------
    // Branches: memset call and 16-bit generation store of -1; callee unwind at call 0 (no store,
    // no v0 change); whole self lane forwarded to a0, 0 and 0x174 to a1/a2; returned whole v0 is
    // 0xffff_ffff_ffff_ffff.

    pair!(
        new_be_reward_int_clear_new_rewards,
        a_be_reward_int_clear_new_rewards
    );
    #[test]
    fn be_reward_int_clear_new_rewards_boundary() {
        fakes::boundary(new_be_reward_int_clear_new_rewards, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_a510);
            let this_low = OBJECT_B + (seed % 4) * 0x100;
            fill(c, &mut r, this_low, 0x40 / 4);
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed / 3) | this_low as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_NewRewardsSetBit. -------------------------------------------------------
    // Same fixture and branch shape as SetGrantedBit.

    pair!(
        new_be_reward_int_new_rewards_set_bit,
        a_be_reward_int_new_rewards_set_bit
    );
    #[test]
    fn be_reward_int_new_rewards_set_bit_boundary() {
        fakes::boundary_mapped(
            new_be_reward_int_new_rewards_set_bit,
            80,
            &|c, seed| setup_reward_bit(c, seed, 0x0015_a5b0),
            fakes::kernel_map,
            &[],
        );
    }
}
