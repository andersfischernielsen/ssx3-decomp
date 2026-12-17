//! `beintreward_3` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintreward-3`): the reward-interface new-reward counters, the rewards-file
//! constructor/destructor/parser, the two next-threshold searches, reward-tracking setup, the
//! audio-system getter and the poster unlock, from `src/be/beintreward.cpp`.
//!
//! The live rewards file at `0x004c_3e98`, the new-reward object at `0x004c_3ef0`, the
//! `cBERewardInterface` fields, the threshold tables at `0x0045_afe8` / `0x0045_b018`, the
//! reward-threshold globals at `0x0044_0f48` / `0x0044_0f58` and the `gp`-relative singleton
//! slots stay in guest RAM at their real addresses and layouts, reached through the named
//! offsets below. The rewards-file parser folds its `.rodata` type jump table (`0x0045_ab50`)
//! into a direct match on the type word and mirrors the old body's store order, sign-extended
//! `lw`/`lh`/`lb` results and whole-64-bit compares.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (every lane the old body leaves live at the call is passed). Floats:
//! none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! LO/HI leftovers of the old `mult`s, stale argument registers for callees that ignore them,
//! jump-table reads folded into the typed matches, and event back-edge timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services:
//! none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const NEW_REWARDS_SET_BIT: u32 = 0x0015_a5b0;
const REWARDS_FILE_UNLOAD: u32 = 0x0015_ae00;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const GET_COLLECTIBLE_TIER: u32 = 0x0015_89b0;
const GET_MISSION_TIER: u32 = 0x0015_8a50;
const IS_BETTER_PLACE: u32 = 0x0015_6a60;
const CLEAR_NEW_REWARDS: u32 = 0x0015_a510;
const FIND_RIDER_BY_PROFILE: u32 = 0x0014_a130;
const GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const GET_NEXT_POINTS_THRESHOLD: u32 = 0x0015_8be0;
const GET_NEXT_COLLECTIBLE_THRESHOLD: u32 = 0x0015_8c80;
const GET_NEXT_MISSION_THRESHOLD: u32 = 0x0015_8d58;
const GET_AUDIO_SYSTEM: u32 = 0x0028_b180;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const REWARD_SET_BIT: u32 = 0x0015_73f0;
const GET_REWARDS_FILE: u32 = 0x0015_a478;
const SPEND_MONEY: u32 = 0x0015_0b48;
const COUNT_UNLOCKED_POSTERS: u32 = 0x0015_75c0;
const GET_POSTER_COUNT: u32 = 0x0015_72b0;
const UNLOCK_RIDER_ITEM: u32 = 0x0015_8618;
const GET_MONEY: u32 = 0x0015_0928;

// --- Guest data, layouts and offsets. ----------------------------------------------------------

const NEW_REWARDS: u32 = 0x004c_3ef0;
const NEW_REWARDS_COUNTS: u32 = 0x0000_0006;
const NEW_REWARDS_TYPE_STRIDE: u32 = 0x0a;
const NEW_REWARDS_INDEX8_VALUE: u32 = 0x0e;
const NEW_REWARDS_INDEX9_FLAG: u32 = 0x0f;
const NEW_REWARDS_BITS_WORD: u32 = 0x174;
const NEW_REWARDS_FLAG_WORD: u32 = 0x04;
const NEW_REWARDS_TYPES: i64 = 32;
const NEW_REWARDS_TYPE_FIELDS: i64 = 10;

const REWARDS_BASE: u32 = 0x04;
const REWARDS_STRINGS: u32 = 0x2c;
const REWARDS_FILE_DEFAULT_WORD: u32 = 0xffff_ffff;

/// The `cBERewardInterface` fields written by reward tracking / reward unlock.
const INTERFACE_SINGLETON_GP: u32 = 0x1e8c;
const EARNINGS_THRESHOLD_GP: u32 = 0x1e90;
const INTERFACE_NEXT_POINTS: u32 = 0x10;
const INTERFACE_LAST_REWARD: u32 = 0x14;
const COLLECTIBLE_THRESHOLDS: u32 = 0x0044_0f48;
const MISSION_THRESHOLDS: u32 = 0x0044_0f58;

const COLLECTIBLE_TABLE_BASE: u32 = 0x0045_afe8;
const MISSION_TABLE_BASE: u32 = 0x0045_b018;

const REWARD_RECORD_BASE: u32 = 0x004a_6ca8;
const REWARD_RECORD_PROFILE_STRIDE: u32 = 0x9b50;
const REWARD_RECORD_INDEX_STRIDE: u32 = 0xf88;
const REWARD_RECORD_POSTER_BITS: u32 = 0x0f30;
const REWARDS_FILE_POSTER_TABLE: u32 = 0x14;
const POSTER_ENTRY_STRIDE: u32 = 0x10;
const POSTER_ENTRY_PRICE: u32 = 0x0c;
const POSTER_RIDER_ITEM_BONUS: u64 = 0x14;
const POSTER_PRICE_STRIDE: u32 = 10;

const REWARD_INTERFACE_ID: u32 = 0x0b;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`. Unspecified lanes are zeroed.
fn call_full(c: &mut Cpu, target: u32, regs: &[u64]) -> R<u64> {
    for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
        c.g[r][0] = regs.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- 1. BERewardInt_NewRewardsTestBit (0x0015a5f0). -------------------------------------------

/// `bool BERewardInt_NewRewardsTestBit(self, bit, const uint8_t* bits)` (0x15a5f0): bit test on
/// the new-reward bitset. The signed whole-64-bit index selects the compiler's
/// two's-complement rounding path; the byte address uses the logical low-word shift, as the
/// original does.
pub fn reward_new_rewards_test_bit(c: &mut Cpu, index: u64, bits: u64) -> u32 {
    let low = index as u32;
    let base = bits as u32;
    let index_word = if (index as i64) >= 0 {
        low
    } else {
        low.wrapping_add(7)
    };
    let group = (index_word as i32 >> 3) as u32;
    let shift = low.wrapping_sub(group.wrapping_shl(3)) & 31;
    let byte = c.lbu(base.wrapping_add(low >> 3)) as u32;
    (((byte as i32) >> shift) & 1) as u32
}

// --- 2. BERewardInt_AddNewReward (0x0015a628). ------------------------------------------------

/// `void BERewardInt_AddNewReward(self, value, index, value2)` (0x15a628): index 8 stores
/// `value` at `self + value2*0xa + 0xe`; indices 0..7 set the bit in the bitset word at
/// `self + 0x174 + index*4` and bump the per-type counter byte at `self + 6 + value2*0xa +
/// index`; index 9 sets the flag byte at `self + 0xf + value2*0xa` and stores `value` at
/// `self + 4`; other indices do nothing. Leaves the old body's final `v0` in the result word.
pub fn be_reward_int_add_new_reward(
    c: &mut Cpu,
    this: u64,
    type_arg: u64,
    index: u64,
    value: u64,
) -> R<u32> {
    let self_low = this as u32;
    let type_low = type_arg as u32;
    let index_low = index as u32;
    let v0;
    if index == 8 {
        let scaled = type_low.wrapping_mul(NEW_REWARDS_TYPE_STRIDE);
        let at = self_low.wrapping_add(scaled);
        c.sb(at.wrapping_add(NEW_REWARDS_INDEX8_VALUE), value);
        v0 = at;
    } else if (index as i64) < 9 {
        if (index as i64) < 0 {
            v0 = index_low.wrapping_shl(2);
        } else {
            let bits_addr = self_low
                .wrapping_add(index_low.wrapping_shl(2))
                .wrapping_add(NEW_REWARDS_BITS_WORD);
            let bits = c.lw(bits_addr);
            let _ = call_full(c, NEW_REWARDS_SET_BIT, &[this, value, bits, value])?;
            let counter = self_low
                .wrapping_add(NEW_REWARDS_COUNTS)
                .wrapping_add(type_low.wrapping_mul(NEW_REWARDS_TYPE_STRIDE))
                .wrapping_add(index_low);
            let next = (c.lbu(counter) as u32).wrapping_add(1);
            c.sb(counter, next as u64);
            v0 = next;
        }
    } else if index == 9 {
        let scaled = type_low.wrapping_mul(NEW_REWARDS_TYPE_STRIDE);
        let at = self_low.wrapping_add(scaled);
        c.sb(at.wrapping_add(NEW_REWARDS_INDEX9_FLAG), 1);
        c.sh(self_low.wrapping_add(NEW_REWARDS_FLAG_WORD), value);
        v0 = at;
    } else {
        v0 = 9;
    }
    Ok(v0)
}

// --- 3. BERewardInt_CountNewRewards (0x0015a6f0). ---------------------------------------------

/// `int BERewardInt_CountNewRewards(const uint8_t* bits)` (0x15a6f0): sum the 0xa signed bytes of
/// each of the 32 reward types starting at `bits + 6`.
pub fn be_reward_int_count_new_rewards(c: &mut Cpu, bits: u64) -> u32 {
    let base = bits as u32;
    let mut total: u32 = 0;
    for ty in 0..NEW_REWARDS_TYPES {
        let row = base
            .wrapping_add(NEW_REWARDS_COUNTS)
            .wrapping_add((ty as u32).wrapping_mul(NEW_REWARDS_TYPE_STRIDE));
        for field in 0..NEW_REWARDS_TYPE_FIELDS {
            let byte = c.lb(row.wrapping_add(field as u32)) as i8;
            total = total.wrapping_add(byte as i32 as u32);
        }
    }
    total
}

// --- 4. BERewardInt_GetNewRewardCount (0x0015a750). ------------------------------------------

/// `int BERewardInt_GetNewRewardCount(self, reward, sub)` (0x15a750): the signed byte at
/// `self + reward*0xa + sub + 6`.
pub fn be_reward_int_get_new_reward_count(c: &mut Cpu, this: u64, reward: u64, sub: u64) -> u32 {
    let at = (this as u32)
        .wrapping_add((reward as u32).wrapping_mul(NEW_REWARDS_TYPE_STRIDE))
        .wrapping_add(sub as u32)
        .wrapping_add(NEW_REWARDS_COUNTS);
    c.lb(at) as u32
}

// --- 5. BERewardInt_GetNewRewardBits (0x0015a768). -------------------------------------------

/// `int BERewardInt_GetNewRewardBits(self, reward)` (0x15a768): the word at
/// `self + reward*4 + 0x174`.
pub fn be_reward_int_get_new_reward_bits(c: &mut Cpu, this: u64, reward: u64) -> u32 {
    let at = (this as u32)
        .wrapping_add((reward as u32).wrapping_shl(2))
        .wrapping_add(NEW_REWARDS_BITS_WORD);
    c.lw(at) as u32
}

// --- 6. RewardsFile_ctor (0x0015a778). -------------------------------------------------------

/// `RewardsFile* RewardsFile_ctor(RewardsFile* self)` (0x15a778): clear the record, set its
/// first word to -1 (`+4` zero first), skip `+0x28`, and return `self` whole 64-bit.
pub fn rewards_file_ctor(c: &mut Cpu, this: u64) -> u64 {
    let at = this as u32;
    c.sw(at.wrapping_add(4), 0);
    c.sw(at, REWARDS_FILE_DEFAULT_WORD as u64);
    for off in [
        0x8u32, 0xc, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x24, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40, 0x44,
        0x48, 0x4c,
    ] {
        c.sw(at.wrapping_add(off), 0);
    }
    this
}

// --- 7. RewardsFile_dtor (0x0015a7d0). -------------------------------------------------------

/// `void RewardsFile_dtor(RewardsFile* self, int flags)` (0x15a7d0): unload the file, then
/// `operator delete(self)` when `flags & 1`; returns the last callee's whole `v0`.
pub fn rewards_file_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let last = call_full(c, REWARDS_FILE_UNLOAD, &[this])?;
    let delete = (flags & 1) != 0;
    if !delete {
        return Ok(last);
    }
    call_full(c, OPERATOR_DELETE, &[this])
}

// --- 8. RewardsFile_Parse (0x0015a818). ------------------------------------------------------

/// Fix one string-offset word at `at`: when non-zero, replace it with
/// `strings + word - 1` (the strings pointer is re-read from `self + 0x2c` for each word).
fn rewards_fixup_word(c: &mut Cpu, self_low: u32, at: u32) {
    let word = c.lw(at);
    if word != 0 {
        let strings = c.lw(self_low.wrapping_add(REWARDS_STRINGS)) as u32;
        let pointer = strings.wrapping_add((word as u32).wrapping_sub(1));
        c.sw(at, sx(pointer));
    }
}

/// Fix the entries of one table in place. Returns the old body's final `v0`: the loaded count
/// when the table count is non-positive, zero when the fixup loop ran and finished.
fn rewards_fixup_table(
    c: &mut Cpu,
    self_low: u32,
    tbl_off: u32,
    cnt_off: u32,
    stride: u32,
    words: u32,
) -> u64 {
    let head = c.lw(self_low.wrapping_add(cnt_off));
    if (head as i64) <= 0 {
        return head;
    }
    let mut index: u64 = 0;
    let mut offset: u32 = 0;
    loop {
        let table = c.lw(self_low.wrapping_add(tbl_off)) as u32;
        let entry = table.wrapping_add(offset);
        rewards_fixup_word(c, self_low, entry);
        rewards_fixup_word(c, self_low, entry.wrapping_add(4));
        if words >= 3 {
            rewards_fixup_word(c, self_low, entry.wrapping_add(8));
        }
        let count = c.lw(self_low.wrapping_add(cnt_off)) as i64;
        index = sx((index as u32).wrapping_add(1));
        let more = (index as i64) < count;
        offset = sx((offset as u32).wrapping_add(stride)) as u32;
        if !more {
            return 0;
        }
    }
}

/// `void RewardsFile_Parse(RewardsFile* self, int* data)` (0x15a818): parse a rewards file in
/// place. Each of the nine headers is `(type, count)`, followed by `count` entries (12 bytes for
/// types 0/1, 8 for type 2, 16 for the rest); the header stores the table pointer and count in
/// `self`, then the string pool pointer is stored and every non-zero string word in each table
/// becomes a pointer. Returns the old body's final `v0`.
pub fn rewards_file_parse(c: &mut Cpu, this: u64, data: u64) -> u64 {
    let self_low = this as u32;
    let mut a1 = data as u32;
    c.sw(self_low.wrapping_add(REWARDS_BASE), a1 as u64);
    let mut v1 = c.lw(a1);
    let mut t0: u64 = 0;
    loop {
        a1 = a1.wrapping_add(4);
        let a2 = c.lw(a1);
        let empty = a2 == 0;
        a1 = a1.wrapping_add(4);
        if !empty && v1 < 9 {
            let ty = v1 as u32;
            match ty {
                0 => {
                    let advance = (a2 as u32).wrapping_mul(12);
                    c.sw(self_low.wrapping_add(0x08), a1 as u64);
                    c.sw(self_low.wrapping_add(0x30), a2);
                    a1 = a1.wrapping_add(advance);
                }
                1 => {
                    let advance = (a2 as u32).wrapping_mul(12);
                    c.sw(self_low.wrapping_add(0x0c), a1 as u64);
                    c.sw(self_low.wrapping_add(0x34), a2);
                    a1 = a1.wrapping_add(advance);
                }
                2 => {
                    let advance = (a2 as u32).wrapping_shl(3);
                    c.sw(self_low.wrapping_add(0x10), a1 as u64);
                    a1 = a1.wrapping_add(advance);
                    c.sw(self_low.wrapping_add(0x38), a2);
                }
                3 => {
                    let advance = (a2 as u32).wrapping_shl(4);
                    c.sw(self_low.wrapping_add(0x14), a1 as u64);
                    a1 = a1.wrapping_add(advance);
                    c.sw(self_low.wrapping_add(0x3c), a2);
                }
                4 => {
                    let advance = (a2 as u32).wrapping_shl(4);
                    c.sw(self_low.wrapping_add(0x18), a1 as u64);
                    a1 = a1.wrapping_add(advance);
                    c.sw(self_low.wrapping_add(0x40), a2);
                }
                5 => {
                    let advance = (a2 as u32).wrapping_shl(4);
                    c.sw(self_low.wrapping_add(0x1c), a1 as u64);
                    a1 = a1.wrapping_add(advance);
                    c.sw(self_low.wrapping_add(0x44), a2);
                }
                6 => {
                    let advance = (a2 as u32).wrapping_shl(4);
                    c.sw(self_low.wrapping_add(0x24), a1 as u64);
                    a1 = a1.wrapping_add(advance);
                    c.sw(self_low.wrapping_add(0x4c), a2);
                }
                7 => {
                    let advance = (a2 as u32).wrapping_shl(4);
                    c.sw(self_low.wrapping_add(0x20), a1 as u64);
                    a1 = a1.wrapping_add(advance);
                    c.sw(self_low.wrapping_add(0x48), a2);
                }
                _ => {
                    let advance = (a2 as u32).wrapping_shl(4);
                    c.sw(self_low.wrapping_add(0x28), a1 as u64);
                    c.sw(self_low.wrapping_add(0x50), a2);
                    a1 = a1.wrapping_add(advance);
                }
            }
        }
        t0 = sx((t0 as u32).wrapping_add(1));
        if (t0 as i64) >= 9 {
            break;
        }
        v1 = c.lw(a1);
    }
    a1 = a1.wrapping_add(4);
    let _first_count = c.lw(self_low.wrapping_add(0x30));
    c.sw(self_low.wrapping_add(REWARDS_STRINGS), sx(a1));
    let _ = rewards_fixup_table(c, self_low, 0x08, 0x30, 0x0c, 3);
    let _ = rewards_fixup_table(c, self_low, 0x0c, 0x34, 0x0c, 3);
    let _ = rewards_fixup_table(c, self_low, 0x10, 0x38, 0x08, 2);
    let _ = rewards_fixup_table(c, self_low, 0x14, 0x3c, 0x10, 3);
    let _ = rewards_fixup_table(c, self_low, 0x18, 0x40, 0x10, 3);
    let _ = rewards_fixup_table(c, self_low, 0x1c, 0x44, 0x10, 3);
    let _ = rewards_fixup_table(c, self_low, 0x24, 0x4c, 0x10, 3);
    let _ = rewards_fixup_table(c, self_low, 0x20, 0x48, 0x10, 3);
    rewards_fixup_table(c, self_low, 0x28, 0x50, 0x10, 3)
}

// --- 9/10. BERewardInt_GetNext*Threshold (0x00158c80 / 0x00158d58). ---------------------------

/// Shared body of the two next-threshold searches: call the tier getter with all four incoming
/// lanes, then walk the four thresholds of `kind` (`0x460000 - table_off` + `kind*16` + `i*4`),
/// keeping the lowest threshold whose place is better than the current one.
fn next_threshold(
    c: &mut Cpu,
    tier_target: u32,
    table_base: u32,
    this: u64,
    a1: u64,
    a2: u64,
    kind: u64,
) -> R<u64> {
    let tier = call_full(c, tier_target, &[this, a1, a2, kind])?;
    let kind_off = (kind as u32).wrapping_shl(4);
    let mut row_addr = table_base.wrapping_add(kind_off);
    let mut col_off: u32 = 0;
    let mut counter: u64 = 0;
    let mut best: u64 = 0;
    loop {
        let better = call_full(c, IS_BETTER_PLACE, &[this, tier, counter])?;
        if better == 0 {
            counter = sx((counter as u32).wrapping_add(1));
        } else {
            let take = if best == 0 {
                true
            } else {
                (c.lw(row_addr) as i64) < (best as i64)
            };
            if take {
                let at = col_off.wrapping_add(kind_off).wrapping_add(table_base);
                best = c.lw(at);
            }
            counter = sx((counter as u32).wrapping_add(1));
        }
        col_off = col_off.wrapping_add(4);
        let more = (counter as i64) < 4;
        row_addr = row_addr.wrapping_add(4);
        if !more {
            break;
        }
    }
    Ok(best)
}

/// `int BERewardInt_GetNextCollectibleThreshold(self, profile, character, kind)` (0x158c80).
pub fn be_reward_int_get_next_collectible_threshold(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    kind: u64,
) -> R<u64> {
    next_threshold(
        c,
        GET_COLLECTIBLE_TIER,
        COLLECTIBLE_TABLE_BASE,
        this,
        profile,
        character,
        kind,
    )
}

/// `int BERewardInt_GetNextMissionThreshold(self, profile, character, kind)` (0x158d58).
pub fn be_reward_int_get_next_mission_threshold(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    kind: u64,
) -> R<u64> {
    next_threshold(
        c,
        GET_MISSION_TIER,
        MISSION_TABLE_BASE,
        this,
        profile,
        character,
        kind,
    )
}

// --- 11. BERewardInt_BeginRewardTracking (0x00158e30). ----------------------------------------

/// `int BERewardInt_BeginRewardTracking(BERewardInt* self)` (0x158e30): clear the new rewards,
/// find the first rider's character, store the next earnings threshold, the three collectible
/// thresholds and the three mission thresholds, then reset the reward interface's counters.
/// Leaves `v0 = -1`.
pub fn be_reward_int_begin_reward_tracking(c: &mut Cpu, this: u64) -> R<u64> {
    let _ = call_full(c, CLEAR_NEW_REWARDS, &[NEW_REWARDS as u64])?;
    let rider = call_full(c, FIND_RIDER_BY_PROFILE, &[0])?;
    let character = call_full(c, GET_RIDER_CHARACTER, &[rider])?;
    let points = call_full(c, GET_NEXT_POINTS_THRESHOLD, &[this, 0, character])?;
    let gp_low = c.g[GP][0] as u32;
    c.sw(gp_low.wrapping_sub(EARNINGS_THRESHOLD_GP), points);
    for i in 0..3u32 {
        let v = call_full(
            c,
            GET_NEXT_COLLECTIBLE_THRESHOLD,
            &[this, 0, character, i as u64],
        )?;
        c.sw(COLLECTIBLE_THRESHOLDS.wrapping_add(i.wrapping_mul(4)), v);
    }
    for i in 0..3u32 {
        let v = call_full(
            c,
            GET_NEXT_MISSION_THRESHOLD,
            &[this, 0, character, i as u64],
        )?;
        c.sw(MISSION_THRESHOLDS.wrapping_add(i.wrapping_mul(4)), v);
    }
    let iface = c.lw(gp_low.wrapping_sub(INTERFACE_SINGLETON_GP)) as u32;
    c.sw(iface.wrapping_add(INTERFACE_LAST_REWARD), u64::MAX);
    c.sw(iface.wrapping_add(INTERFACE_NEXT_POINTS), 0);
    Ok(u64::MAX)
}

// --- 12. BERewardInt_GetAudioSystemField504 (0x00157350). -------------------------------------

/// `int BERewardInt_GetAudioSystemField504(void)` (0x157350): call the audio-system getter with
/// the four incoming lanes and return the signed word at `+0x504` of its result.
pub fn be_reward_int_get_audio_system_field504(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let obj = call_full(c, GET_AUDIO_SYSTEM, &[a0, a1, a2, a3])?;
    Ok(c.lw((obj as u32).wrapping_add(0x504)))
}

// --- 13. BERewardInt_UnlockPoster (0x00157fd0). -----------------------------------------------

/// `void BERewardInt_UnlockPoster(self, profile, index, bit, award)` (0x157fd0): set the poster
/// unlock bit, charge the poster's price when `award` is non-zero, count the unlocked posters,
/// grant the rider-item bonus when the count equals the poster total, and query the money.
/// Returns the final money query's whole `v0`.
pub fn reward_unlock_poster(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    index: u64,
    bit: u64,
    award: u64,
) -> R<u64> {
    let bit_low = bit as u32;
    let instance = call_full(c, BE_LIBRARY_GET_INSTANCE, &[this])?;
    let interface = call_full(
        c,
        BE_LIBRARY_GET_INTERFACE,
        &[instance, REWARD_INTERFACE_ID as u64],
    )?;
    let bits = REWARD_RECORD_BASE
        .wrapping_add((index as u32).wrapping_mul(REWARD_RECORD_INDEX_STRIDE))
        .wrapping_add((profile as u32).wrapping_mul(REWARD_RECORD_PROFILE_STRIDE))
        .wrapping_add(REWARD_RECORD_POSTER_BITS);
    let _ = call_full(c, REWARD_SET_BIT, &[this, bit, sx(bits)])?;
    if award != 0 {
        let file = call_full(c, GET_REWARDS_FILE, &[this])?;
        let table = c.lw((file as u32).wrapping_add(REWARDS_FILE_POSTER_TABLE)) as u32;
        let entry = table.wrapping_add(bit_low.wrapping_mul(POSTER_ENTRY_STRIDE));
        let price = c.lh(entry.wrapping_add(POSTER_ENTRY_PRICE)) as i64;
        let spend = if price > 0 {
            sx((price as u32).wrapping_mul(POSTER_PRICE_STRIDE))
        } else {
            sx(price as u32)
        };
        let _ = call_full(c, SPEND_MONEY, &[interface, profile, index, spend])?;
    }
    let unlocked = call_full(c, COUNT_UNLOCKED_POSTERS, &[this, profile, index])?;
    let total = call_full(c, GET_POSTER_COUNT, &[this])?;
    if unlocked == total {
        let _ = call_full(
            c,
            UNLOCK_RIDER_ITEM,
            &[this, profile, index, POSTER_RIDER_ITEM_BONUS, 0],
        )?;
    }
    call_full(c, GET_MONEY, &[interface, profile, index])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_leaf_u32(c: &mut Cpu, v: u32) {
    set_ret(c, v);
    ret(c);
}

fn done_leaf_u64(c: &mut Cpu, v: u64) {
    c.g[V0][0] = v;
    ret(c);
}

fn a_reward_new_rewards_test_bit(c: &mut Cpu) {
    let v = reward_new_rewards_test_bit(c, arg64(c, 1), arg64(c, 2));
    done_leaf_u32(c, v);
}

fn a_be_reward_int_add_new_reward(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_add_new_reward(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_reward_int_count_new_rewards(c: &mut Cpu) {
    let v = be_reward_int_count_new_rewards(c, arg64(c, 0));
    done_leaf_u32(c, v);
}

fn a_be_reward_int_get_new_reward_count(c: &mut Cpu) {
    let v = be_reward_int_get_new_reward_count(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_leaf_u32(c, v);
}

fn a_be_reward_int_get_new_reward_bits(c: &mut Cpu) {
    let v = be_reward_int_get_new_reward_bits(c, arg64(c, 0), arg64(c, 1));
    done_leaf_u32(c, v);
}

fn a_rewards_file_ctor(c: &mut Cpu) {
    let v = rewards_file_ctor(c, arg64(c, 0));
    done_leaf_u64(c, v);
}

fn a_rewards_file_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rewards_file_dtor(c, arg64(c, 0), arg64(c, 1));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_rewards_file_parse(c: &mut Cpu) {
    let v = rewards_file_parse(c, arg64(c, 0), arg64(c, 1));
    done_leaf_u64(c, v);
}

fn a_be_reward_int_get_next_collectible_threshold(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_next_collectible_threshold(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_reward_int_get_next_mission_threshold(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_next_mission_threshold(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_reward_int_begin_reward_tracking(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_begin_reward_tracking(c, arg64(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_reward_int_get_audio_system_field504(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_audio_system_field504(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_reward_unlock_poster(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reward_unlock_poster(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_a5f0,
        a_reward_new_rewards_test_bit,
        "BERewardInt_NewRewardsTestBit",
    ),
    (
        0x0015_a628,
        a_be_reward_int_add_new_reward,
        "BERewardInt_AddNewReward",
    ),
    (
        0x0015_a6f0,
        a_be_reward_int_count_new_rewards,
        "BERewardInt_CountNewRewards",
    ),
    (
        0x0015_a750,
        a_be_reward_int_get_new_reward_count,
        "BERewardInt_GetNewRewardCount",
    ),
    (
        0x0015_a768,
        a_be_reward_int_get_new_reward_bits,
        "BERewardInt_GetNewRewardBits",
    ),
    (0x0015_a778, a_rewards_file_ctor, "RewardsFile_ctor"),
    (0x0015_a7d0, a_rewards_file_dtor, "RewardsFile_dtor"),
    (0x0015_a818, a_rewards_file_parse, "RewardsFile_Parse"),
    (
        0x0015_8c80,
        a_be_reward_int_get_next_collectible_threshold,
        "BERewardInt_GetNextCollectibleThreshold",
    ),
    (
        0x0015_8d58,
        a_be_reward_int_get_next_mission_threshold,
        "BERewardInt_GetNextMissionThreshold",
    ),
    (
        0x0015_8e30,
        a_be_reward_int_begin_reward_tracking,
        "BERewardInt_BeginRewardTracking",
    ),
    (
        0x0015_7350,
        a_be_reward_int_get_audio_system_field504,
        "BERewardInt_GetAudioSystemField504",
    ),
    (
        0x0015_7fd0,
        a_reward_unlock_poster,
        "BERewardInt_UnlockPoster",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintreward_3`).
    const GATE: u32 = DATA + 0x3190;
    const MAGIC: u32 = 0x5e23_001a;

    /// This module's private fixture range: DATA + 0xd4_0000 .. DATA + 0xd8_0000.
    const FIX: u32 = DATA + 0xd4_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_MASK: u32 = CFG;
    const CFG_AUDIO_OBJ: u32 = CFG + 0x08;
    const CFG_REWARDS: u32 = CFG + 0x10;
    const CFG_COUNT1: u32 = CFG + 0x18;
    const CFG_COUNT2: u32 = CFG + 0x20;
    const JOURNAL: u32 = CFG + 0x28;
    const BUF: u32 = FIX + 0x1000;
    const SELF: u32 = FIX + 0x2000;
    const REWARDS_FILE_OBJ: u32 = FIX + 0x3000;
    const REWARD_TABLE: u32 = FIX + 0x4000;
    const AUDIO_OBJ: u32 = FIX + 0x5000;
    const DATA_BUF: u32 = FIX + 0x10000;
    const SAFE_TABLE: u32 = FIX + 0x20000;

    /// `RewardsFile_Parse`'s jump table in `.rodata` (`0x460000 - 0x54b0`) and its real targets.
    const PARSE_TABLE: u32 = 0x0045_ab50;
    const PARSE_TARGETS: [u32; 9] = [
        0x0015_a85c,
        0x0015_a874,
        0x0015_a88c,
        0x0015_a8a0,
        0x0015_a8b4,
        0x0015_a8c8,
        0x0015_a8dc,
        0x0015_a8f0,
        0x0015_a904,
    ];

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair {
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

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_new_rewards_set_bit(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_new_rewards_set_bit),
                ssx3_ee::s01::f_0015a5b0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(11) ^ a2.rotate_left(29) ^ a3.rotate_left(47));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rewards_file_unload(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rewards_file_unload),
                ssx3_ee::s01::f_0015ae00__generated,
            );
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ 0x1111_2222_3333_4444);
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
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ 0x5555_6666_7777_8888);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_collectible_tier(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collectible_tier),
                ssx3_ee::s01::f_001589b0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(13) ^ a2.rotate_left(37) ^ a3.rotate_left(53));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mission_tier(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mission_tier),
                ssx3_ee::s01::f_00158a50__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(31) ^ a3.rotate_left(41));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_better_place(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_better_place),
                ssx3_ee::s01::f_00156a60__generated,
            );
        }
        let mask = c.bus.read32(CFG_MASK);
        let i = c.g[A2][0] as u32;
        c.g[V0][0] = if i < 4 && ((mask >> i) & 1) != 0 {
            0x0000_0001_0000_0000
        } else {
            0
        };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clear_new_rewards(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clear_new_rewards),
                ssx3_ee::s01::f_0015a510__generated,
            );
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ 0x0f0f_1e1e_2d2d_3c3c);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_rider_by_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_rider_by_profile),
                ssx3_ee::s01::f_0014a130__generated,
            );
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ 0x1020_3040_5060_7080);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_rider_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_rider_character),
                ssx3_ee::s01::f_0014a080__generated,
            );
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ 0x90a0_b0c0_d0e0_f001);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_next_points_threshold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_next_points_threshold),
                ssx3_ee::s01::f_00158be0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(23) ^ a2.rotate_left(43));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_next_collectible_threshold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_next_collectible_threshold),
                ssx3_ee::s01::f_00158c80__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(19) ^ a2.rotate_left(41) ^ a3.rotate_left(59));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_next_mission_threshold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_next_mission_threshold),
                ssx3_ee::s01::f_00158d58__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(29) ^ a2.rotate_left(47) ^ a3.rotate_left(61));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_system(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_audio_system),
                ssx3_ee::s07::f_0028b180__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_AUDIO_OBJ);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_belibrary_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_belibrary_get_instance),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ 0x0102_0304_0506_0708);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_belibrary_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_belibrary_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0].rotate_left(19) ^ c.g[A1][0] ^ 0x1112_1314_1516_1718);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reward_set_bit(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reward_set_bit),
                ssx3_ee::s01::f_001573f0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] =
            fakes::mix(a0 ^ a1.rotate_left(23) ^ a2.rotate_left(37) ^ 0x191a_1b1c_1d1e_1f20);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_rewards_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_rewards_file),
                ssx3_ee::s01::f_0015a478__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_REWARDS);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spend_money(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spend_money),
                ssx3_ee::s01::f_00150b48__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(11) ^ a2.rotate_left(31) ^ a3.rotate_left(53));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_count_unlocked_posters(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_count_unlocked_posters),
                ssx3_ee::s01::f_001575c0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_COUNT1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_poster_count(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_poster_count),
                ssx3_ee::s01::f_001572b0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_COUNT2);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_unlock_rider_item(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_unlock_rider_item),
                ssx3_ee::s01::f_00158618__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        let t0 = c.g[T0][0];
        c.bus.write64(JOURNAL, t0);
        c.g[V0][0] =
            fakes::mix(a0 ^ a1.rotate_left(13) ^ a2.rotate_left(29) ^ a3.rotate_left(43) ^ t0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_money(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_money),
                ssx3_ee::s01::f_00150928__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] =
            fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(41) ^ 0x2122_2324_2526_2728);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A5B0),
                fake_new_rewards_set_bit,
                prev_cell(fake_new_rewards_set_bit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015AE00),
                fake_rewards_file_unload,
                prev_cell(fake_rewards_file_unload),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001589B0),
                fake_collectible_tier,
                prev_cell(fake_collectible_tier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158A50),
                fake_mission_tier,
                prev_cell(fake_mission_tier),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156A60),
                fake_is_better_place,
                prev_cell(fake_is_better_place),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A510),
                fake_clear_new_rewards,
                prev_cell(fake_clear_new_rewards),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A130),
                fake_find_rider_by_profile,
                prev_cell(fake_find_rider_by_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
                fake_get_rider_character,
                prev_cell(fake_get_rider_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158BE0),
                fake_next_points_threshold,
                prev_cell(fake_next_points_threshold),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158C80),
                fake_next_collectible_threshold,
                prev_cell(fake_next_collectible_threshold),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158D58),
                fake_next_mission_threshold,
                prev_cell(fake_next_mission_threshold),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_system,
                prev_cell(fake_audio_system),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_belibrary_get_instance,
                prev_cell(fake_belibrary_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_belibrary_get_interface,
                prev_cell(fake_belibrary_get_interface),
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001575C0),
                fake_count_unlocked_posters,
                prev_cell(fake_count_unlocked_posters),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001572B0),
                fake_get_poster_count,
                prev_cell(fake_get_poster_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158618),
                fake_unlock_rider_item,
                prev_cell(fake_unlock_rider_item),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00150928),
                fake_get_money,
                prev_cell(fake_get_money),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- 1. BERewardInt_NewRewardsTestBit. ----------------------------------------------------
    pair!(
        old_new_rewards_test_bit,
        new_new_rewards_test_bit,
        ssx3_ee::s01::f_0015a5f0__generated,
        a_reward_new_rewards_test_bit
    );

    // Branches: the signed whole-64-bit index >= 0 path and the negative path (two's-complement
    // rounding), with low words 0, 1, 7, 8, 31, 63, 3 and the high bit set; high words 0,
    // 0xdeadbeef (negative signed), 1 and 0x7fffffff (positive signed with low word 3/7);
    // bits pointer high word ignored; byte bit positions 0..7 and the top bit (masked shift).
    #[test]
    fn bereward_int_new_rewards_test_bit_boundary() {
        const ENTRY: u32 = 0x0015_a5f0;
        fakes::boundary_mapped(
            old_new_rewards_test_bit,
            new_new_rewards_test_bit,
            28,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let index: u64 = match seed % 14 {
                    0 => 0,
                    1 => 1,
                    2 => 7,
                    3 => 8,
                    4 => 31,
                    5 => 63,
                    6 => u64::MAX,
                    7 => (-8i64) as u64,
                    8 => 0xdead_beef_0000_0003,
                    9 => 0x0000_0001_0000_0003,
                    10 => 0xffff_ffff_8000_0007,
                    11 => 0x7fff_ffff_ffff_ffff,
                    12 => 0x0000_0001_8000_0007,
                    _ => 0x0000_0002_ffff_fffe,
                };
                let low = index as u32;
                let base = BUF.wrapping_sub(low >> 3);
                for i in 0..16u32 {
                    c.bus.write8(BUF.wrapping_add(i), (r.next_u32() ^ i) as u8);
                }
                c.g[A1][0] = index;
                c.g[A2][0] = 0xdead_beef_0000_0000u64 | base as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 2. BERewardInt_AddNewReward. ---------------------------------------------------------
    pair!(
        old_add_new_reward,
        new_add_new_reward,
        ssx3_ee::s01::f_0015a628__generated,
        a_be_reward_int_add_new_reward
    );

    // Branches: index 8 (value store at +0xe), index 9 (flag byte +0xf and value halfword at
    // +4), indices 0..7 (NewRewardsSetBit call with whole self/value/bits/value lanes and the
    // per-type counter byte bump), negative signed-64 indices (skipped, v0 = index<<2),
    // positive non-canonical indices > 9 (v0 = 9), and whole-64 index vs low-word index (high
    // word 0xdeadbeef/1 with low 2/8/3). Self/type/value carry non-canonical high words; bitset
    // words have the sign bit set and clear.
    #[test]
    fn bereward_int_add_new_reward_boundary() {
        const ENTRY: u32 = 0x0015_a628;
        fakes::boundary(old_add_new_reward, new_add_new_reward, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x400 / 4);
            let case = seed % 15;
            let index: u64 = match case {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 5,
                6 => 6,
                7 => 7,
                8 => 8,
                9 => 9,
                10 => 10,
                11 => u64::MAX,
                12 => 0xdead_beef_0000_0002,
                13 => 0x0000_0001_0000_0008,
                _ => 0x0000_0001_0000_0003,
            };
            let type_arg = (seed % 4) as u64
                | if seed % 5 == 0 {
                    0x0000_0007_0000_0000
                } else {
                    0
                };
            let value = (seed as u64 * 37) ^ 0x1122_3344_5566_7700;
            let this = 0x0000_0002_0000_0000u64 | SELF as u64;
            let low_idx = if (index as i64) >= 0 && (index as u64) < 8 {
                index as u32
            } else {
                0
            };
            put32(
                c,
                SELF.wrapping_add(low_idx.wrapping_shl(2))
                    .wrapping_add(NEW_REWARDS_BITS_WORD),
                if seed % 2 == 0 {
                    0x8000_0005
                } else {
                    0x0000_0003
                },
            );
            c.g[A0][0] = this;
            c.g[A1][0] = type_arg;
            c.g[A2][0] = index;
            c.g[A3][0] = value;
        });
    }

    // --- 3. BERewardInt_CountNewRewards. ------------------------------------------------------
    pair!(
        old_count_new_rewards,
        new_count_new_rewards,
        ssx3_ee::s01::f_0015a6f0__generated,
        a_be_reward_int_count_new_rewards
    );

    // Branches: the full 32 x 10 signed-byte sum with zero, positive and negative (>0x7f)
    // bytes; pointer high word ignored; result sign-extended from the wrapping low word.
    #[test]
    fn bereward_int_count_new_rewards_boundary() {
        const ENTRY: u32 = 0x0015_a6f0;
        fakes::boundary_mapped(
            old_count_new_rewards,
            new_count_new_rewards,
            24,
            &|c, seed| {
                let _r = prepare(c, seed, ENTRY);
                let ptr = BUF + 0x100;
                for i in 0..0x200u32 {
                    c.bus.write8(
                        ptr.wrapping_add(i),
                        (seed.wrapping_mul(31).wrapping_add(i.wrapping_mul(7))) as u8,
                    );
                }
                c.g[A0][0] = 0x0000_0005_0000_0000u64 | ptr as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 4. BERewardInt_GetNewRewardCount. ----------------------------------------------------
    pair!(
        old_get_new_reward_count,
        new_get_new_reward_count,
        ssx3_ee::s01::f_0015a750__generated,
        a_be_reward_int_get_new_reward_count
    );

    // Branches: none (straight-line address arithmetic); reward 0..5, sub 0..9, signed byte
    // with high bit set and clear; self/reward/sub high words ignored; result sign-extended.
    #[test]
    fn bereward_int_get_new_reward_count_boundary() {
        const ENTRY: u32 = 0x0015_a750;
        fakes::boundary_mapped(
            old_get_new_reward_count,
            new_get_new_reward_count,
            20,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, BUF, 0x100 / 4);
                let reward = (seed % 6) as u64;
                let sub = (seed % 10) as u64;
                c.g[A0][0] = 0x0000_0003_0000_0000u64 | BUF as u64;
                c.g[A1][0] = 0xdead_beef_0000_0000u64 | reward;
                c.g[A2][0] = 0x0000_0002_0000_0000u64 | sub;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 5. BERewardInt_GetNewRewardBits. -----------------------------------------------------
    pair!(
        old_get_new_reward_bits,
        new_get_new_reward_bits,
        ssx3_ee::s01::f_0015a768__generated,
        a_be_reward_int_get_new_reward_bits
    );

    // Branches: none (straight-line); reward 0..7, loaded word sign-extended; self/reward high
    // words ignored.
    #[test]
    fn bereward_int_get_new_reward_bits_boundary() {
        const ENTRY: u32 = 0x0015_a768;
        fakes::boundary_mapped(
            old_get_new_reward_bits,
            new_get_new_reward_bits,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, BUF, 0x200 / 4);
                c.g[A0][0] = 0x0000_0004_0000_0000u64 | BUF as u64;
                c.g[A1][0] = 0xdead_beef_0000_0000u64 | ((seed % 8) as u64);
                c.g[A2][0] = (r.next_u32() as u64) << 32;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. RewardsFile_ctor. -----------------------------------------------------------------
    pair!(
        old_rewards_file_ctor,
        new_rewards_file_ctor,
        ssx3_ee::s01::f_0015a778__generated,
        a_rewards_file_ctor
    );

    // Branches: none (straight-line); all 17 zero stores plus the -1 and zero words, +0x28 and
    // bytes past +0x4c untouched, and the whole 64-bit self returned in v0 (high word 0,
    // 0xdeadbeef, 0x00000001 or random).
    #[test]
    fn rewards_file_ctor_boundary() {
        const ENTRY: u32 = 0x0015_a778;
        fakes::boundary_mapped(
            old_rewards_file_ctor,
            new_rewards_file_ctor,
            20,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x60 / 4);
                let high = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000u64,
                    2 => 0x0000_0001_0000_0000u64,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A0][0] = high | SELF as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. RewardsFile_dtor. -----------------------------------------------------------------
    pair!(
        old_rewards_file_dtor,
        new_rewards_file_dtor,
        ssx3_ee::s01::f_0015a7d0__generated,
        a_rewards_file_dtor
    );

    // Branches: flags low bit clear (no delete; v0 = unload's whole answer) and set (operator
    // delete with the whole self lane; v0 = delete's whole answer), with flags 0, 1, 2, 3,
    // 0xdeadbeef00000000/1 and u64::MAX; self high word forwarded whole to both callees.
    #[test]
    fn rewards_file_dtor_boundary() {
        const ENTRY: u32 = 0x0015_a7d0;
        fakes::boundary(
            old_rewards_file_dtor,
            new_rewards_file_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = (if seed % 3 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                }) | SELF as u64;
                let flags = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xdead_beef_0000_0000,
                    5 => 0xdead_beef_0000_0001,
                    6 => u64::MAX,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A0][0] = this;
                c.g[A1][0] = flags;
                c.g[A2][0] = (r.next_u32() as u64) << 32;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- 8. RewardsFile_Parse. ----------------------------------------------------------------
    pair!(
        old_rewards_file_parse,
        new_rewards_file_parse,
        ssx3_ee::s01::f_0015a818__generated,
        a_rewards_file_parse
    );

    fn build_rewards_data(c: &mut Cpu, seed: u32, data_base: u32) {
        let mut ptr = data_base;
        for i in 0..9u32 {
            let ty = if seed % 11 == 10 && i == 0 {
                0xffff_ffffu32
            } else {
                (seed + i) % 10
            };
            put32(c, ptr, ty);
            ptr = ptr.wrapping_add(4);
            let count = match (seed + i) % 4 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                _ => 1,
            };
            put32(c, ptr, count);
            ptr = ptr.wrapping_add(4);
            if ty < 9 && count != 0 {
                let stride_words = match ty {
                    0 | 1 => 3u32,
                    2 => 2,
                    _ => 4,
                };
                for e in 0..count {
                    for w in 0..stride_words {
                        let val = if e == 0 && w == 0 {
                            0
                        } else {
                            match (seed
                                .wrapping_mul(7)
                                .wrapping_add(ty.wrapping_mul(3))
                                .wrapping_add(e.wrapping_mul(5))
                                .wrapping_add(w))
                                % 5
                            {
                                0 => 0,
                                1 => 1,
                                2 => 2 + w,
                                3 => 0x8000_0000u32.wrapping_add(e.wrapping_add(1)),
                                _ => 0x0000_0010u32.wrapping_add(w),
                            }
                        };
                        put32(c, ptr, val);
                        ptr = ptr.wrapping_add(4);
                    }
                }
            }
        }
        put32(c, ptr, 0);
    }

    // Branches: all nine type jump-table targets (0..8), out-of-range type 9 and 0xffffffff,
    // zero-count headers (handler skipped), non-zero count pointer/count stores, string-pool
    // pointer store, both fixup strides (12/8/16-byte), 2-word and 3-word fixup loops, zero
    // and non-zero string words, positive and non-positive table head counts (initial self
    // fields for skipped types), and final v0 = 0 vs non-positive last-table count. The table
    // words come from orig/SLUS_207.72.
    #[test]
    fn rewards_file_parse_boundary() {
        const ENTRY: u32 = 0x0015_a818;
        fakes::boundary_mapped(
            old_rewards_file_parse,
            new_rewards_file_parse,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for (i, target) in PARSE_TARGETS.iter().enumerate() {
                    put32(c, PARSE_TABLE + 4 * i as u32, *target);
                }
                fill(c, &mut r, SELF, 0x60 / 4);
                fill(c, &mut r, DATA_BUF, 0x1000 / 4);
                let fields: [(u32, u32); 9] = [
                    (0x08, 0x30),
                    (0x0c, 0x34),
                    (0x10, 0x38),
                    (0x14, 0x3c),
                    (0x18, 0x40),
                    (0x1c, 0x44),
                    (0x24, 0x4c),
                    (0x20, 0x48),
                    (0x28, 0x50),
                ];
                for (t, &(tbl, cnt)) in fields.iter().enumerate() {
                    put32(c, SELF.wrapping_add(tbl), SAFE_TABLE);
                    let init = match (seed as usize + t) % 3 {
                        0 => 0xffff_fffeu32,
                        1 => 0,
                        _ => 1,
                    };
                    put32(c, SELF.wrapping_add(cnt), init);
                }
                put32(c, SAFE_TABLE, 0);
                put32(c, SAFE_TABLE + 4, 1);
                put32(c, SAFE_TABLE + 8, 0x8000_0002);
                put32(c, SAFE_TABLE + 12, 0);
                build_rewards_data(c, seed, DATA_BUF);
                c.g[A0][0] = 0x0000_0003_0000_0000u64 | SELF as u64;
                c.g[A1][0] = 0xdead_beef_0000_0000u64 | DATA_BUF as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 9/10. BERewardInt_GetNext*Threshold. -------------------------------------------------
    pair!(
        old_next_collectible_threshold,
        new_next_collectible_threshold,
        ssx3_ee::s01::f_00158c80__generated,
        a_be_reward_int_get_next_collectible_threshold
    );
    pair!(
        old_next_mission_threshold,
        new_next_mission_threshold,
        ssx3_ee::s01::f_00158d58__generated,
        a_be_reward_int_get_next_mission_threshold
    );

    fn threshold_fixture(c: &mut Cpu, seed: u32, entry: u32, table_base: u32) -> Rng {
        let r = prepare(c, seed, entry);
        let mask = if seed % 16 == 0 {
            0
        } else {
            (((seed.wrapping_mul(5).wrapping_add(1)) & 0xf) | 1) as u32
        };
        put32(c, CFG_MASK, mask);
        for row in 0..4u32 {
            for col in 0..4u32 {
                let val: i32 = match ((seed + row + col) % 5) as u32 {
                    0 => 0,
                    1 => 10,
                    2 => -1,
                    3 => 0x7fff_fff0,
                    _ => (seed as i32)
                        .wrapping_mul(13)
                        .wrapping_add((col as i32).wrapping_mul(7)),
                };
                put32(
                    c,
                    table_base
                        .wrapping_add(row.wrapping_mul(16))
                        .wrapping_add(col.wrapping_mul(4)),
                    val as u32,
                );
            }
        }
        let kind = (seed % 3) as u64;
        c.g[A0][0] = 0x0000_0001_0000_0000u64 | SELF as u64;
        c.g[A1][0] = 0xdead_beef_0000_0000u64 | ((seed % 4) as u64);
        c.g[A2][0] = 0x0000_0002_0000_0000u64 | ((seed % 8) as u64);
        c.g[A3][0] = 0x0000_0003_0000_0000u64 | kind;
        r
    }

    // Branches: tier getter called with all four whole incoming lanes (high words non-canonical);
    // IsBetterPlace answer 0 (skip), non-zero with high-only bit (whole 64-bit compare); first
    // candidate with best 0; later candidate compared signed-64 against the previous best
    // (true and false, including zero and negative table words); four-column loop bounded.
    #[test]
    fn bereward_int_get_next_collectible_threshold_boundary() {
        const ENTRY: u32 = 0x0015_8c80;
        fakes::boundary(
            old_next_collectible_threshold,
            new_next_collectible_threshold,
            48,
            &|c, seed| {
                let _ = threshold_fixture(c, seed, ENTRY, COLLECTIBLE_TABLE_BASE);
            },
        );
    }

    #[test]
    fn bereward_int_get_next_mission_threshold_boundary() {
        const ENTRY: u32 = 0x0015_8d58;
        fakes::boundary(
            old_next_mission_threshold,
            new_next_mission_threshold,
            48,
            &|c, seed| {
                let _ = threshold_fixture(c, seed, ENTRY, MISSION_TABLE_BASE);
            },
        );
    }

    // --- 11. BERewardInt_BeginRewardTracking. -------------------------------------------------
    pair!(
        old_begin_reward_tracking,
        new_begin_reward_tracking,
        ssx3_ee::s01::f_00158e30__generated,
        a_be_reward_int_begin_reward_tracking
    );

    // Branches: straight-line chain — ClearNewRewards(0x4c3ef0), FindRiderByProfile(0),
    // GetRiderCharacter(whole rider), GetNextPointsThreshold(self, 0, whole character) stored at
    // gp-0x1e90, three collectible and three mission calls with kind 0..2 stored at
    // 0x440f48/0x440f58, then the interface pointer from gp-0x1e8c gets +0x14=-1 and +0x10=0;
    // final v0 = -1. GP/high pointer words and the self/character lanes are non-canonical.
    #[test]
    fn bereward_int_begin_reward_tracking_boundary() {
        const ENTRY: u32 = 0x0015_8e30;
        fakes::boundary(
            old_begin_reward_tracking,
            new_begin_reward_tracking,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..7u32 {
                    put32(c, 0x0044_0f48u32.wrapping_add(4 * i), r.next_u32());
                }
                fill(c, &mut r, SELF, 0x30 / 4);
                put32(c, GAME_GP.wrapping_sub(EARNINGS_THRESHOLD_GP), r.next_u32());
                put32(c, GAME_GP.wrapping_sub(INTERFACE_SINGLETON_GP), SELF);
                if seed % 4 == 0 {
                    c.g[GP][0] = 0x0000_0004_0000_0000u64 | GAME_GP as u64;
                }
                let this = if seed % 3 == 0 {
                    0x0000_0001_0000_0000u64 | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A0][0] = this;
                c.g[A1][0] = 0xdead_beef_0000_0000u64 | r.next_u32() as u64;
                c.g[A2][0] = 0x0000_0002_0000_0000u64 | r.next_u32() as u64;
                c.g[A3][0] = 0x0000_0003_0000_0000u64 | r.next_u32() as u64;
            },
        );
    }

    // --- 12. BERewardInt_GetAudioSystemField504. ----------------------------------------------
    pair!(
        old_get_audio_system_field504,
        new_get_audio_system_field504,
        ssx3_ee::s01::f_00157350__generated,
        a_be_reward_int_get_audio_system_field504
    );

    // Branches: none (straight-line); the audio-system getter receives all four whole incoming
    // lanes; its returned pointer's whole upper word is ignored for +0x504; the loaded word is
    // sign-extended into whole v0.
    #[test]
    fn bereward_int_get_audio_system_field504_boundary() {
        const ENTRY: u32 = 0x0015_7350;
        fakes::boundary(
            old_get_audio_system_field504,
            new_get_audio_system_field504,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, AUDIO_OBJ, 0x520 / 4);
                put32(
                    c,
                    AUDIO_OBJ.wrapping_add(0x504),
                    if seed % 2 == 0 {
                        0x8000_0000 | (seed & 0xff)
                    } else {
                        r.next_u32()
                    },
                );
                put64(
                    c,
                    CFG_AUDIO_OBJ,
                    (if seed % 3 == 0 {
                        0xdead_beef_0000_0000u64
                    } else {
                        0
                    }) | AUDIO_OBJ as u64,
                );
                c.g[A0][0] = 0x0000_0001_0000_0000u64 | r.next_u32() as u64;
                c.g[A1][0] = 0xdead_beef_0000_0000u64 | r.next_u32() as u64;
                c.g[A2][0] = 0x0000_0002_0000_0000u64 | r.next_u32() as u64;
                c.g[A3][0] = 0x0000_0003_0000_0000u64 | r.next_u32() as u64;
            },
        );
    }

    // --- 13. BERewardInt_UnlockPoster. --------------------------------------------------------
    pair!(
        old_unlock_poster,
        new_unlock_poster,
        ssx3_ee::s01::f_00157fd0__generated,
        a_reward_unlock_poster
    );

    // Branches: award == 0 (skip price lookup and SpendMoney) and award != 0 (positive price
    // multiplied by 10, zero and negative halfword prices passed unchanged); counts equal
    // (UnlockRiderItem with a3=0x14 and t0=0 journaled) and different (whole-64 compare catches
    // equal low words with different high words); all nine calls with whole self/profile/index/
    // bit lanes and the computed `0x4a6ca8 + index*0xf88 + profile*0x9b50 + 0xf30` bit address;
    // final v0 = GetMoney's whole answer.
    #[test]
    fn bereward_int_unlock_poster_boundary() {
        const ENTRY: u32 = 0x0015_7fd0;
        fakes::boundary(old_unlock_poster, new_unlock_poster, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, REWARDS_FILE_OBJ, 0x20 / 4);
            fill(c, &mut r, REWARD_TABLE, 0x100 / 4);
            put32(
                c,
                REWARDS_FILE_OBJ.wrapping_add(REWARDS_FILE_POSTER_TABLE),
                REWARD_TABLE,
            );
            let bit_low = (seed % 4) as u32;
            let price: u16 = match (seed / 4) % 5 {
                0 => 0,
                1 => 1,
                2 => (r.next_u32() % 200 + 1) as u16,
                3 => 0xffff,
                _ => 0x8000,
            };
            put16(
                c,
                REWARD_TABLE
                    .wrapping_add(bit_low.wrapping_mul(POSTER_ENTRY_STRIDE))
                    .wrapping_add(POSTER_ENTRY_PRICE),
                price,
            );
            put64(
                c,
                CFG_REWARDS,
                (if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                }) | REWARDS_FILE_OBJ as u64,
            );
            let equal = seed % 2 == 0;
            let low_count = (seed % 7) as u64;
            let c1 = (if seed % 3 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                0
            }) | low_count;
            let c2 = if equal {
                c1
            } else if seed % 4 == 0 {
                c1 ^ 0x0000_0001_0000_0000u64
            } else {
                c1 ^ 1
            };
            put64(c, CFG_COUNT1, c1);
            put64(c, CFG_COUNT2, c2);
            put64(c, JOURNAL, 0x1111_2222_3333_4444);
            let this = (if seed % 5 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                0
            }) | SELF as u64;
            let profile = (if seed % 7 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            }) | ((seed % 3) as u64);
            let index = (if seed % 6 == 0 {
                0x0000_0002_0000_0000u64
            } else {
                0
            }) | ((seed % 4) as u64);
            let bit = (if seed % 4 == 0 {
                0x0000_0003_0000_0000u64
            } else {
                0
            }) | bit_low as u64;
            let award = match (seed / 4) % 4 {
                0 => 0,
                1 => 1,
                _ => (r.next_u32() as u64) | 0x0000_0001_0000_0000u64,
            };
            c.g[A0][0] = this;
            c.g[A1][0] = profile;
            c.g[A2][0] = index;
            c.g[A3][0] = bit;
            c.g[T0][0] = award;
        });
    }
}
