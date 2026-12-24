//! `beintreward` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintreward-1`): the reward singleton, the loaded-reward-file accessors, the
//! reward bit helpers and counts, and the peak/rival completion queries.
//!
//! The reward file object (`0x4c3e98`, its fields at `+8`..`+0x50`), the reward record array
//! (`0x4a6ca8`, profile stride `0x9b50`, character stride `0xf88`, peak bits at `+0x278`), and
//! the read-only dispatch tables (`0x45a970`, `0x45a990`, `0x45a9b0`, `0x45aad8`) stay in guest
//! RAM at their real addresses and layouts, reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies' (same-unit calls
//! included). Whole incoming lanes the old bodies compare (`IsBetterPlace`'s two places,
//! `IsRivalRewardPendingFor`'s peak, `IsPeakGoalComplete`'s kind) or forward unchanged are kept
//! whole. The `IsRewardUnlocked` / `CountUnlocked` / `GetRewardTypeCount` jump-table words are
//! read from guest memory and an unknown word leaves through `jump_out` with the loaded target
//! in `a0`. Floats: none.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, LO/HI leftovers of `mult`, and event
//! back-edge timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due). Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_REWARDS_FILE: u32 = 0x0015_a478;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const TEST_BIT: u32 = 0x0015_7430;
const COUNT_SET_BITS: u32 = 0x0015_7390;
const IS_PEAK_COMPLETE: u32 = 0x0015_7a78;
const IS_PEAK_GOAL_COMPLETE: u32 = 0x0015_7bf0;
const IS_RIVAL_REWARD_PENDING_FOR: u32 = 0x0015_7b70;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const IS_BETTER_PLACE: u32 = 0x0015_6a60;
const GET_EVENT_BEST_PLACE: u32 = 0x0015_8910;
const GET_COLLECTIBLE_TIER: u32 = 0x0015_89b0;
const GET_MISSION_TIER: u32 = 0x0015_8a50;
const HAS_POINTS_TIER: u32 = 0x0015_8af0;

const GET_POSTER_COUNT: u32 = 0x0015_72b0;
const GET_TRADING_CARD_COUNT: u32 = 0x0015_72d0;
const GET_CONCEPT_ART_COUNT: u32 = 0x0015_72f0;
const GET_TOY_COUNT: u32 = 0x0015_7310;
const GET_VIDEO_COUNT: u32 = 0x0015_7330;

const COUNT_UNLOCKED_POSTERS: u32 = 0x0015_75c0;
const COUNT_UNLOCKED_TRADING_CARDS: u32 = 0x0015_7620;
const COUNT_UNLOCKED_CONCEPT_ARTS: u32 = 0x0015_7680;
const COUNT_UNLOCKED_TOYS: u32 = 0x0015_76e0;
const COUNT_UNLOCKED_VIDEOS: u32 = 0x0015_7740;
const COUNT_UNLOCKED_RIDER_ITEMS: u32 = 0x0015_77a0;

const IS_POSTER_UNLOCKED: u32 = 0x0015_7d60;
const IS_TRADING_CARD_UNLOCKED: u32 = 0x0015_7da0;
const IS_CONCEPT_ART_UNLOCKED: u32 = 0x0015_7de0;
const IS_VIDEO_UNLOCKED: u32 = 0x0015_7e60;
const IS_TOY_UNLOCKED: u32 = 0x0015_7e20;
const IS_RIDER_ITEM_UNLOCKED: u32 = 0x0015_7ee0;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `BERewardInt` singleton pointer (`gp - 0x1e8c`) and its allocation constants.
const GP_INSTANCE_OFFSET: u32 = 0x1e8c;
const INSTANCE_SIZE: u64 = 0x18;
const INSTANCE_NAME: u32 = 0x0045_a938;
const INSTANCE_VTABLE: u32 = 0x0045_ae88;
const INSTANCE_FLAG_OFF: u32 = 0x08;
const INSTANCE_VTABLE_OFF: u32 = 0x0c;

/// The loaded reward file object (`0x4c3e98`) and its fields.
const REWARDS_FILE_OBJECT: u32 = 0x004c_3e98;
const REWARDS_FILE_OPEN_COUNT: u32 = 0x04;
const REWARDS_SECTION0: u32 = 0x08;
const REWARDS_SECTION1: u32 = 0x0c;
const REWARDS_SECTION2: u32 = 0x10;
const REWARDS_POSTER_TABLE: u32 = 0x14;
const REWARDS_TRADING_CARD_TABLE: u32 = 0x18;
const REWARDS_CONCEPT_ART_TABLE: u32 = 0x1c;
const REWARDS_TOY_TABLE: u32 = 0x20;
const REWARDS_VIDEO_TABLE: u32 = 0x24;
const REWARDS_POSTER_COUNT: u32 = 0x3c;
const REWARDS_TRADING_CARD_COUNT: u32 = 0x40;
const REWARDS_CONCEPT_ART_COUNT: u32 = 0x44;
const REWARDS_TOY_COUNT: u32 = 0x48;
const REWARDS_VIDEO_COUNT: u32 = 0x4c;
const REWARDS_CHEAT_CHAR_COUNT: u32 = 0x50;

/// The reward record array (`D_004A6CA8`).
const REWARD_BASE: u32 = 0x004a_6ca8;
const REWARD_PROFILE_STRIDE: u32 = 0x9b50;
const REWARD_CHAR_STRIDE: u32 = 0xf88;
const REWARD_PEAK_BITS: u32 = 0x278;

/// Jump tables (`.rodata`).
const REWARD_TYPE_COUNT_TABLE: u32 = 0x0045_a970;
const REWARD_UNLOCKED_TABLE: u32 = 0x0045_a990;
const REWARD_COUNT_UNLOCKED_TABLE: u32 = 0x0045_a9b0;
const PEAK_TRACK_TABLE: u32 = 0x0045_aad8;

/// Table entry / branch words.
const TYPE_COUNT_ENTRY: u32 = 0x0015_7210;
const TYPE_COUNT_END: u32 = 0x0015_72ac;
const UNLOCKED_ENTRY: u32 = 0x0015_7468;
const UNLOCKED_END: u32 = 0x0015_7514;
const COUNT_UNLOCKED_ENTRY: u32 = 0x0015_7518;
const COUNT_UNLOCKED_END: u32 = 0x0015_75bc;

/// Loop back-edge heads.
const COUNT_SET_BITS_OUTER_HEAD: u32 = 0x0015_73a0;
const COUNT_SET_BITS_INNER_HEAD: u32 = 0x0015_73b8;
const PEAKS_LOOP_HEAD: u32 = 0x0015_78d0;
const PEAK_GOALS_LOOP_HEAD: u32 = 0x0015_7ab0;
const PEAK_TRACKS_LOOP_HEAD: u32 = 0x0015_7c68;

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

/// `BERewardInt_GetRewardsFile()` then the word at `off` of the returned object.
fn rewards_field(c: &mut Cpu, off: u32) -> R<u32> {
    let file = call_full(c, GET_REWARDS_FILE, [0; 8])?;
    Ok(c.lw((file as u32).wrapping_add(off)) as u32)
}

/// `BERewardInt_IsXUnlocked(self, profile, character, item)` with a per-type bit offset.
fn is_unlocked_at(
    c: &mut Cpu,
    self_full: u64,
    profile: u64,
    character: u64,
    item: u64,
    extra: u32,
) -> R<u64> {
    let offset = REWARD_BASE
        .wrapping_add((profile as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(REWARD_CHAR_STRIDE))
        .wrapping_add(extra);
    call_full(c, TEST_BIT, [self_full, item, sx(offset), 0, 0, 0, 0, 0])
}

/// `BERewardInt_CountUnlockedX(self, profile, character)` with a count field and bit offset.
fn count_unlocked_field(
    c: &mut Cpu,
    self_full: u64,
    profile: u64,
    character: u64,
    field: u32,
    extra: u32,
) -> R<u64> {
    let file = call_full(c, GET_REWARDS_FILE, [0; 8])?;
    let count_word = c.lw((file as u32).wrapping_add(field));
    let offset = REWARD_BASE
        .wrapping_add((profile as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(REWARD_CHAR_STRIDE))
        .wrapping_add(extra);
    call_full(
        c,
        COUNT_SET_BITS,
        [self_full, count_word, sx(offset), 0, 0, 0, 0, 0],
    )
}

// --- BERewardInt_GetInstance (0x1569c0). -------------------------------------------------------

/// `BERewardInt* BERewardInt_GetInstance(void)` (0x1569c0): the `BERewardInt` singleton,
/// allocated with `EA_MemAllocNamed(0x18, "BERewardInt", 0, 0)` when the GP-relative slot is
/// null. The new block's `+8` flag is cleared and its `+0xc` vtable installed; the reloaded
/// singleton word is returned (sign-extended `lw`).
pub fn be_reward_int_get_instance(c: &mut Cpu) -> R<u32> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_INSTANCE_OFFSET);
    if (c.lw(slot) as u32) == 0 {
        let block = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [INSTANCE_SIZE, INSTANCE_NAME as u64, 0, 0, 0, 0, 0, 0],
        )? as u32;
        c.sw(block.wrapping_add(INSTANCE_FLAG_OFF), 0);
        c.sw(
            block.wrapping_add(INSTANCE_VTABLE_OFF),
            INSTANCE_VTABLE as u64,
        );
        c.sw(slot, block as u64);
    }
    Ok(c.lw(slot) as u32)
}

// --- BERewardInt_IsRewardsFileLoaded (0x156a38). ------------------------------------------------

/// `bool BERewardInt_IsRewardsFileLoaded(BERewardInt* self)` (0x156a38): the loaded-file handle
/// at `0x4c3e98` equals `-1` (sign-extended `lw`) and the open count at `+4` is nonzero.
pub fn be_reward_int_is_rewards_file_loaded(c: &mut Cpu) -> u32 {
    let handle = c.lw(REWARDS_FILE_OBJECT);
    if handle == u64::MAX {
        (c.lw(REWARDS_FILE_OBJECT + REWARDS_FILE_OPEN_COUNT) != 0) as u32
    } else {
        0
    }
}

// --- BERewardInt_IsBetterPlace (0x156a60). ----------------------------------------------------

/// `bool BERewardInt_IsBetterPlace(self, int oldPlace, int newPlace)` (0x156a60): false when
/// `newPlace` is -1, true when `oldPlace` is -1, else `newPlace < oldPlace`, compared as whole
/// 64-bit signed registers.
pub fn be_reward_int_is_better_place(_c: &mut Cpu, old_place: u64, new_place: u64) -> u32 {
    if new_place == u64::MAX {
        return 0;
    }
    if old_place == u64::MAX {
        return 1;
    }
    ((new_place as i64) < (old_place as i64)) as u32
}

// --- Reward section entries (0x156a90, 0x156ae0, 0x156b28). ------------------------------------

/// `BERewardInt_GetSection0Entry(file, a, b)` (0x156a90): the word at section 0 (`file+8`)
/// indexed by `(b * 3 + a) * 0xc`.
pub fn be_reward_int_get_section0_entry(c: &mut Cpu, a: u64, b: u64) -> R<u32> {
    let file = call_full(c, GET_REWARDS_FILE, [0; 8])?;
    let base = c.lw((file as u32).wrapping_add(REWARDS_SECTION0)) as u32;
    let index = (b as u32).wrapping_mul(3).wrapping_add(a as u32);
    let offset = index.wrapping_mul(0xc);
    Ok(base.wrapping_add(offset))
}

/// `BERewardInt_GetSection1Entry(file, a, b)` (0x156ae0): the word at section 1 (`file+0xc`)
/// indexed by `(a * 4 + b) * 0xc`.
pub fn be_reward_int_get_section1_entry(c: &mut Cpu, a: u64, b: u64) -> R<u32> {
    let file = call_full(c, GET_REWARDS_FILE, [0; 8])?;
    let base = c.lw((file as u32).wrapping_add(REWARDS_SECTION1)) as u32;
    let index = (a as u32).wrapping_mul(4).wrapping_add(b as u32);
    let offset = index.wrapping_mul(0xc);
    Ok(base.wrapping_add(offset))
}

/// `BERewardInt_GetSection2Entry(file, a, b)` (0x156b28): the word at section 2 (`file+0x10`)
/// indexed by `(b * 3 + a) * 8`.
pub fn be_reward_int_get_section2_entry(c: &mut Cpu, a: u64, b: u64) -> R<u32> {
    let file = call_full(c, GET_REWARDS_FILE, [0; 8])?;
    let base = c.lw((file as u32).wrapping_add(REWARDS_SECTION2)) as u32;
    let index = (b as u32).wrapping_mul(3).wrapping_add(a as u32);
    let offset = index.wrapping_shl(3);
    Ok(base.wrapping_add(offset))
}

// --- Reward file field getters. ----------------------------------------------------------------

/// `BERewardInt_GetSection0()` (0x156b70): rewards file +8.
pub fn be_reward_int_get_section0(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_SECTION0)
}

/// `BERewardInt_GetSection1()` (0x156b90): rewards file +0xc.
pub fn be_reward_int_get_section1(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_SECTION1)
}

/// `BERewardInt_GetSection2()` (0x156bb0): rewards file +0x10.
pub fn be_reward_int_get_section2(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_SECTION2)
}

/// `BERewardInt_GetPosterTable()` (0x156bd0): rewards file +0x14.
pub fn be_reward_int_get_poster_table(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_POSTER_TABLE)
}

/// `BERewardInt_GetTradingCardTable()` (0x156bf0): rewards file +0x18.
pub fn be_reward_int_get_trading_card_table(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_TRADING_CARD_TABLE)
}

/// `BERewardInt_GetConceptArtTable()` (0x156c10): rewards file +0x1c.
pub fn be_reward_int_get_concept_art_table(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_CONCEPT_ART_TABLE)
}

/// `BERewardInt_GetToyTable()` (0x156c30): rewards file +0x20.
pub fn be_reward_int_get_toy_table(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_TOY_TABLE)
}

/// `BERewardInt_GetVideoTable()` (0x156c50): rewards file +0x24.
pub fn be_reward_int_get_video_table(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_VIDEO_TABLE)
}

// --- BERewardInt_GetRewardTypeCount (0x157210). -----------------------------------------------

/// `BERewardInt_GetRewardTypeCount(self, type)` (0x157210): dispatch on `type - 3` through the
/// seven-word table at `0x45a970` to the matching count getter; entries 5 and 6 return 0x14
/// and 0 without a call. An unknown table word leaves through `jump_out`.
pub fn be_reward_int_get_reward_type_count(c: &mut Cpu, self_full: u64, ty: u64) -> R<u64> {
    let rel = (ty as u32).wrapping_sub(3) as i32;
    if !(0..=6).contains(&rel) {
        return Ok(0);
    }
    let slot = REWARD_TYPE_COUNT_TABLE.wrapping_add((rel as u32) << 2);
    let target = c.lw(slot) as u32;
    let result = match target {
        0x0015_7244 => call_full(c, GET_POSTER_COUNT, [self_full, 0, 0, 0, 0, 0, 0, 0])?,
        0x0015_7254 => call_full(c, GET_TRADING_CARD_COUNT, [self_full, 0, 0, 0, 0, 0, 0, 0])?,
        0x0015_7264 => call_full(c, GET_CONCEPT_ART_COUNT, [self_full, 0, 0, 0, 0, 0, 0, 0])?,
        0x0015_7274 => call_full(c, GET_VIDEO_COUNT, [self_full, 0, 0, 0, 0, 0, 0, 0])?,
        0x0015_7284 => call_full(c, GET_TOY_COUNT, [self_full, 0, 0, 0, 0, 0, 0, 0])?,
        0x0015_7294 => 0x14,
        0x0015_729c => 0,
        other => {
            c.g[A0][0] = sx(other);
            c.jump_out(other, TYPE_COUNT_ENTRY, TYPE_COUNT_END);
            return Err(Unwound);
        }
    };
    Ok(result)
}

// --- Reward file count getters. ----------------------------------------------------------------

/// `BERewardInt_GetPosterCount()` (0x1572b0): rewards file +0x3c.
pub fn be_reward_int_get_poster_count(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_POSTER_COUNT)
}

/// `BERewardInt_GetTradingCardCount()` (0x1572d0): rewards file +0x40.
pub fn be_reward_int_get_trading_card_count(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_TRADING_CARD_COUNT)
}

/// `BERewardInt_GetConceptArtCount()` (0x1572f0): rewards file +0x44.
pub fn be_reward_int_get_concept_art_count(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_CONCEPT_ART_COUNT)
}

/// `BERewardInt_GetToyCount()` (0x157310): rewards file +0x48.
pub fn be_reward_int_get_toy_count(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_TOY_COUNT)
}

/// `BERewardInt_GetVideoCount()` (0x157330): rewards file +0x4c.
pub fn be_reward_int_get_video_count(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_VIDEO_COUNT)
}

/// `BERewardInt_GetCheatCharCount()` (0x157370): rewards file +0x50.
pub fn be_reward_int_get_cheat_char_count(c: &mut Cpu) -> R<u32> {
    rewards_field(c, REWARDS_CHEAT_CHAR_COUNT)
}

// --- BERewardInt_CountSetBits (0x157390). ------------------------------------------------------

/// `int BERewardInt_CountSetBits(data, bits)` (0x157390): count the set bits in the first
/// `bits` bits of `data`, reading a signed byte at a time (the loop counters keep the old
/// 32-bit wrapping); `bits <= 0` (whole 64-bit signed) returns 0.
pub fn be_reward_int_count_set_bits(c: &mut Cpu, bits: u64, data: u64) -> u32 {
    let limit = bits as i64;
    let mut t0: u32 = 0;
    let mut count: u32 = 0;
    let mut at = data as u32;
    if limit > 0 {
        let mut byte = c.lb(at) as u32;
        'outer: loop {
            let mut a0: u32 = 0;
            let done = !((t0 as i32 as i64) < limit);
            at = at.wrapping_add(1);
            if done {
                break 'outer;
            }
            let mut v1 = ((byte as i32) >> (a0 & 31)) as u32;
            loop {
                t0 = t0.wrapping_add(1);
                v1 &= 1;
                a0 = a0.wrapping_add(1);
                let byte_done = !((a0 as i32 as i64) < 8);
                count = count.wrapping_add(v1);
                if byte_done {
                    break;
                }
                if (t0 as i32 as i64) < limit {
                    v1 = ((byte as i32) >> (a0 & 31)) as u32;
                    if event_due(c) {
                        deliver_event_here(c, COUNT_SET_BITS_INNER_HEAD);
                    }
                } else {
                    break;
                }
            }
            if (t0 as i32 as i64) < limit {
                byte = c.lb(at) as u32;
                if event_due(c) {
                    deliver_event_here(c, COUNT_SET_BITS_OUTER_HEAD);
                }
                continue 'outer;
            } else {
                break 'outer;
            }
        }
    }
    count
}

// --- BERewardInt_SetBit / TestBit (0x1573f0 / 0x157430). ---------------------------------------

/// Bit index / byte index / shift decomposition shared by `SetBit` and `TestBit`: the old
/// bodies keep the signed-64 whole-bit check while the address uses the logical low-32 `>> 3`.
fn bit_byte_and_mask(bit: u64) -> (u32, u32) {
    let low = bit as u32;
    let adjusted: u32 = if (bit as i64) >= 0 {
        low
    } else {
        low.wrapping_add(7)
    };
    let byte_index = low >> 3;
    let block = ((adjusted as i32) >> 3).wrapping_shl(3) as u32;
    let shift = low.wrapping_sub(block) & 31;
    (byte_index, shift)
}

/// `void BERewardInt_SetBit(self, bit, bits)` (0x1573f0): set `bit` (mod 8) in the byte at
/// `bits + bit>>3`. Leaves `1 << shift` (sign-extended) in `v0` as the old epilogue does.
pub fn be_reward_int_set_bit(c: &mut Cpu, bit: u64, bits: u64) -> u32 {
    let (byte_index, shift) = bit_byte_and_mask(bit);
    let addr = (bits as u32).wrapping_add(byte_index);
    let mask = 1u32 << shift;
    let old = c.lbu(addr) as u32;
    c.sb(addr, (old | mask) as u64);
    mask
}

/// `bool BERewardInt_TestBit(self, bit, bits)` (0x157430): whether `bit` (mod 8) is set in the
/// byte at `bits + bit>>3`.
pub fn be_reward_int_test_bit(c: &mut Cpu, bit: u64, bits: u64) -> u32 {
    let (byte_index, shift) = bit_byte_and_mask(bit);
    let addr = (bits as u32).wrapping_add(byte_index);
    let byte = (c.lb(addr) as u32) as i32;
    ((byte >> shift) & 1) as u32
}

// --- BERewardInt_IsRewardUnlocked (0x157468). --------------------------------------------------

/// `bool BERewardInt_IsRewardUnlocked(self, a, b, type, item)` (0x157468): dispatch on
/// `type - 3` through the six-word table at `0x45a990` to the matching `IsXUnlocked`, with the
/// item taken from the incoming fifth register `t0`; the rider-item target adds 0xa to it
/// (low 32, sign-extended).
pub fn be_reward_int_is_reward_unlocked(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
    ty: u64,
    item: u64,
) -> R<u64> {
    let rel = (ty as u32).wrapping_sub(3) as i32;
    if !(0..=5).contains(&rel) {
        return Ok(0);
    }
    let slot = REWARD_UNLOCKED_TABLE.wrapping_add((rel as u32) << 2);
    let target = c.lw(slot) as u32;
    let (addr, add) = match target {
        0x0015_74a0 => (IS_POSTER_UNLOCKED, 0u32),
        0x0015_74b0 => (IS_TRADING_CARD_UNLOCKED, 0),
        0x0015_74c0 => (IS_CONCEPT_ART_UNLOCKED, 0),
        0x0015_74d0 => (IS_VIDEO_UNLOCKED, 0),
        0x0015_74e0 => (IS_TOY_UNLOCKED, 0),
        0x0015_74f0 => (IS_RIDER_ITEM_UNLOCKED, 10),
        other => {
            c.g[A0][0] = sx(other);
            c.jump_out(other, UNLOCKED_ENTRY, UNLOCKED_END);
            return Err(Unwound);
        }
    };
    let item_arg = if add != 0 {
        sx((item as u32).wrapping_add(add))
    } else {
        item
    };
    call_full(c, addr, [self_full, a, b, item_arg, 0, 0, 0, 0])
}

// --- BERewardInt_CountUnlocked (0x157518). -----------------------------------------------------

/// `int BERewardInt_CountUnlocked(self, a, b, type)` (0x157518): dispatch on `type - 3` through
/// the six-word table at `0x45a9b0` to the matching `CountUnlockedX`.
pub fn be_reward_int_count_unlocked(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
    ty: u64,
) -> R<u64> {
    let rel = (ty as u32).wrapping_sub(3) as i32;
    if !(0..=5).contains(&rel) {
        return Ok(0);
    }
    let slot = REWARD_COUNT_UNLOCKED_TABLE.wrapping_add((rel as u32) << 2);
    let target = c.lw(slot) as u32;
    let addr = match target {
        0x0015_754c => COUNT_UNLOCKED_POSTERS,
        0x0015_755c => COUNT_UNLOCKED_TRADING_CARDS,
        0x0015_756c => COUNT_UNLOCKED_CONCEPT_ARTS,
        0x0015_757c => COUNT_UNLOCKED_VIDEOS,
        0x0015_758c => COUNT_UNLOCKED_TOYS,
        0x0015_759c => COUNT_UNLOCKED_RIDER_ITEMS,
        other => {
            c.g[A0][0] = sx(other);
            c.jump_out(other, COUNT_UNLOCKED_ENTRY, COUNT_UNLOCKED_END);
            return Err(Unwound);
        }
    };
    call_full(c, addr, [self_full, a, b, ty, 0, 0, 0, 0])
}

// --- BERewardInt_CountUnlockedX family. -------------------------------------------------------

/// `BERewardInt_CountUnlockedPosters` (0x1575c0): count set bits at +0xf30 with field 0x3c.
pub fn be_reward_int_count_unlocked_posters(c: &mut Cpu, self_full: u64, a: u64, b: u64) -> R<u64> {
    count_unlocked_field(c, self_full, a, b, REWARDS_POSTER_COUNT, 0xf30)
}

/// `BERewardInt_CountUnlockedTradingCards` (0x157620): +0xf36 with field 0x40.
pub fn be_reward_int_count_unlocked_trading_cards(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
) -> R<u64> {
    count_unlocked_field(c, self_full, a, b, REWARDS_TRADING_CARD_COUNT, 0xf36)
}

/// `BERewardInt_CountUnlockedConceptArts` (0x157680): +0xf45 with field 0x44.
pub fn be_reward_int_count_unlocked_concept_arts(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
) -> R<u64> {
    count_unlocked_field(c, self_full, a, b, REWARDS_CONCEPT_ART_COUNT, 0xf45)
}

/// `BERewardInt_CountUnlockedToys` (0x1576e0): +0xf53 with field 0x48.
pub fn be_reward_int_count_unlocked_toys(c: &mut Cpu, self_full: u64, a: u64, b: u64) -> R<u64> {
    count_unlocked_field(c, self_full, a, b, REWARDS_TOY_COUNT, 0xf53)
}

/// `BERewardInt_CountUnlockedVideos` (0x157740): +0xf52 with field 0x4c.
pub fn be_reward_int_count_unlocked_videos(c: &mut Cpu, self_full: u64, a: u64, b: u64) -> R<u64> {
    count_unlocked_field(c, self_full, a, b, REWARDS_VIDEO_COUNT, 0xf52)
}

// --- BERewardInt_AreAllPeaksComplete (0x1578a0). ------------------------------------------------

/// `bool BERewardInt_AreAllPeaksComplete(self, profile, ctx)` (0x1578a0): true when each of the
/// three peak indices (whole 64-bit non-null answer from `IsPeakComplete`) is complete.
pub fn be_reward_int_are_all_peaks_complete(
    c: &mut Cpu,
    self_full: u64,
    profile_full: u64,
    ctx_full: u64,
) -> R<u32> {
    let mut index: u32 = 0;
    loop {
        let complete = call_full(
            c,
            IS_PEAK_COMPLETE,
            [self_full, profile_full, ctx_full, sx(index), 0, 0, 0, 0],
        )?;
        index = index.wrapping_add(1);
        if complete == 0 {
            return Ok(0);
        }
        if !((sx(index) as i64) < 3) {
            return Ok(1);
        }
        if event_due(c) {
            deliver_event_here(c, PEAKS_LOOP_HEAD);
        }
    }
}

// --- BERewardInt_IsPeakComplete (0x157a78). ----------------------------------------------------

/// `bool BERewardInt_IsPeakComplete(self, a, b, c)` (0x157a78): true when each of the four
/// goal kinds (passed in `t0`) is complete.
pub fn be_reward_int_is_peak_complete(
    c: &mut Cpu,
    self_full: u64,
    a_full: u64,
    b_full: u64,
    c_arg: u64,
) -> R<u32> {
    let mut goal: u32 = 0;
    loop {
        let done = call_full(
            c,
            IS_PEAK_GOAL_COMPLETE,
            [self_full, a_full, b_full, c_arg, sx(goal), 0, 0, 0],
        )?;
        goal = goal.wrapping_add(1);
        if done == 0 {
            return Ok(0);
        }
        if !((sx(goal) as i64) < 4) {
            return Ok(1);
        }
        if event_due(c) {
            deliver_event_here(c, PEAK_GOALS_LOOP_HEAD);
        }
    }
}

// --- BERewardInt_IsRivalRewardPending (0x157b08). ---------------------------------------------

/// `int BERewardInt_IsRivalRewardPending(self, rider, peak)` (0x157b08): resolve the rider's
/// profile and character (both whole 64-bit answers), then test the peak's rival bit through
/// `IsRivalRewardPendingFor(self, profile, character, peak)`.
pub fn be_reward_int_is_rival_reward_pending(
    c: &mut Cpu,
    self_full: u64,
    rider_full: u64,
    peak_full: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        IS_RIVAL_REWARD_PENDING_FOR,
        [self_full, profile, character, peak_full, 0, 0, 0, 0],
    )
}

// --- BERewardInt_IsRivalRewardPendingFor (0x157b70). -------------------------------------------

/// `int BERewardInt_IsRivalRewardPendingFor(self, a, b, peak)` (0x157b70): bit 12 (peak 1) or
/// bit 13 (peak 2) of the 64-bit word at `0x4a6ca8 + 0xf88*b + 0x9b50*a + 0x278`; 0 for any
/// other peak (whole 64-bit compare against 1 and 2).
pub fn berewardint_is_rival_reward_pending_for(
    c: &mut Cpu,
    profile: u64,
    character: u64,
    peak: u64,
) -> u32 {
    let shift = match peak {
        1 => 20u32,
        2 => 19u32,
        _ => return 0,
    };
    let addr = REWARD_BASE
        .wrapping_add((character as u32).wrapping_mul(REWARD_CHAR_STRIDE))
        .wrapping_add((profile as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
        .wrapping_add(REWARD_PEAK_BITS);
    let word = c.ld(addr);
    ((((word << shift) as i64) >> 32) as u64 & 1) as u32
}

// --- BERewardInt_IsPeakGoalComplete (0x157bf0). -----------------------------------------------

/// `bool BERewardInt_IsPeakGoalComplete(self, a, b, c, kind)` (0x157bf0): kind 0/1 walks up to
/// five two-byte track entries at `0x45aad8 + kind*10 + c*0x28` (track < 0 terminates) and
/// checks each track's medal via `GetEventBestPlace(self, a, b, track, entryKind)` and
/// `IsBetterPlace(self, -1, medal)`; kind 2 checks collectible and mission tiers; kind 3 checks
/// the earnings tier; any other (or negative) kind is false.
pub fn be_reward_int_is_peak_goal_complete(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
    c_arg: u64,
    kind: u64,
) -> R<u64> {
    if kind == 2 {
        let collectible = call_full(
            c,
            GET_COLLECTIBLE_TIER,
            [self_full, a, b, c_arg, 0, 0, 0, 0],
        )?;
        let better = call_full(
            c,
            IS_BETTER_PLACE,
            [self_full, u64::MAX, collectible, 0, 0, 0, 0, 0],
        )?;
        if better == 0 {
            return Ok(0);
        }
        let mission = call_full(c, GET_MISSION_TIER, [self_full, a, b, c_arg, 0, 0, 0, 0])?;
        let mission_better = call_full(
            c,
            IS_BETTER_PLACE,
            [self_full, u64::MAX, mission, 0, 0, 0, 0, 0],
        )?;
        return Ok((mission_better != 0) as u64);
    }
    if (kind as i64) < 3 {
        if (kind as i64) < 0 {
            return Ok(0);
        }
        let mut entry = PEAK_TRACK_TABLE
            .wrapping_add((kind as u32).wrapping_mul(10))
            .wrapping_add((c_arg as u32).wrapping_mul(0x28));
        let mut count: u32 = 0;
        loop {
            let track = c.lb(entry);
            let entry_kind = c.lb(entry.wrapping_add(1));
            if (track as i64) < 0 {
                return Ok(1);
            }
            let medal = call_full(
                c,
                GET_EVENT_BEST_PLACE,
                [self_full, a, b, track, entry_kind, 0, 0, 0],
            )?;
            let better = call_full(
                c,
                IS_BETTER_PLACE,
                [self_full, u64::MAX, medal, 0, 0, 0, 0, 0],
            )?;
            count = count.wrapping_add(1);
            if better == 0 {
                return Ok(0);
            }
            let more = (sx(count) as i64) < 5;
            entry = entry.wrapping_add(2);
            if !more {
                return Ok(1);
            }
            if event_due(c) {
                deliver_event_here(c, PEAK_TRACKS_LOOP_HEAD);
            }
        }
    }
    if kind == 3 {
        let earnings = call_full(c, HAS_POINTS_TIER, [self_full, a, b, c_arg, 0, 0, 0, 0])?;
        return call_full(
            c,
            IS_BETTER_PLACE,
            [self_full, u64::MAX, earnings, 0, 0, 0, 0, 0],
        );
    }
    Ok(0)
}

// --- BERewardInt_IsPosterUnlocked / IsTradingCardUnlocked (0x157d60 / 0x157da0). --------------

/// `bool BERewardInt_IsPosterUnlocked(self, a, b, item)` (0x157d60): test bit at +0xf30.
pub fn be_reward_int_is_poster_unlocked(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
    item: u64,
) -> R<u64> {
    is_unlocked_at(c, self_full, a, b, item, 0xf30)
}

/// `bool BERewardInt_IsTradingCardUnlocked(self, a, b, item)` (0x157da0): test bit at +0xf36.
pub fn be_reward_int_is_trading_card_unlocked(
    c: &mut Cpu,
    self_full: u64,
    a: u64,
    b: u64,
    item: u64,
) -> R<u64> {
    is_unlocked_at(c, self_full, a, b, item, 0xf36)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_r_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_r_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_reward_int_get_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_instance(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_is_rewards_file_loaded(c: &mut Cpu) {
    let v = be_reward_int_is_rewards_file_loaded(c);
    set_ret(c, v);
    ret(c);
}

fn a_be_reward_int_is_better_place(c: &mut Cpu) {
    let v = be_reward_int_is_better_place(c, arg64(c, 1), arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_be_reward_int_get_section0_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_section0_entry(c, arg64(c, 1), arg64(c, 2));
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_section1_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_section1_entry(c, arg64(c, 1), arg64(c, 2));
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_section2_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_section2_entry(c, arg64(c, 1), arg64(c, 2));
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_section0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_section0(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_section1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_section1(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_section2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_section2(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_poster_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_poster_table(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_trading_card_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_trading_card_table(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_concept_art_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_concept_art_table(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_toy_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_toy_table(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_video_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_video_table(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_reward_type_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_reward_type_count(c, arg64(c, 0), arg64(c, 1));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_get_poster_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_poster_count(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_trading_card_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_trading_card_count(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_concept_art_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_concept_art_count(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_toy_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_toy_count(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_video_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_video_count(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_get_cheat_char_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_cheat_char_count(c);
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_count_set_bits(c: &mut Cpu) {
    let v = be_reward_int_count_set_bits(c, arg64(c, 1), arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_be_reward_int_set_bit(c: &mut Cpu) {
    let v = be_reward_int_set_bit(c, arg64(c, 1), arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_be_reward_int_test_bit(c: &mut Cpu) {
    let v = be_reward_int_test_bit(c, arg64(c, 1), arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_be_reward_int_is_reward_unlocked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_is_reward_unlocked(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_count_unlocked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_count_unlocked(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_count_unlocked_posters(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_count_unlocked_posters(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_count_unlocked_trading_cards(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_count_unlocked_trading_cards(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_count_unlocked_concept_arts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_count_unlocked_concept_arts(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_count_unlocked_toys(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_count_unlocked_toys(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_count_unlocked_videos(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_count_unlocked_videos(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_are_all_peaks_complete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_are_all_peaks_complete(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_is_peak_complete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_is_peak_complete(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u32(c, ra, r);
}

fn a_be_reward_int_is_rival_reward_pending(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_is_rival_reward_pending(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_r_u64(c, ra, r);
}

fn a_berewardint_is_rival_reward_pending_for(c: &mut Cpu) {
    let v = berewardint_is_rival_reward_pending_for(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    set_ret(c, v);
    ret(c);
}

fn a_be_reward_int_is_peak_goal_complete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_is_peak_goal_complete(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_is_poster_unlocked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_is_poster_unlocked(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_r_u64(c, ra, r);
}

fn a_be_reward_int_is_trading_card_unlocked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_is_trading_card_unlocked(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_r_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_69c0,
        a_be_reward_int_get_instance,
        "BERewardInt_GetInstance",
    ),
    (
        0x0015_6a38,
        a_be_reward_int_is_rewards_file_loaded,
        "BERewardInt_IsRewardsFileLoaded",
    ),
    (
        0x0015_6a60,
        a_be_reward_int_is_better_place,
        "BERewardInt_IsBetterPlace",
    ),
    (
        0x0015_6a90,
        a_be_reward_int_get_section0_entry,
        "BERewardInt_GetSection0Entry",
    ),
    (
        0x0015_6ae0,
        a_be_reward_int_get_section1_entry,
        "BERewardInt_GetSection1Entry",
    ),
    (
        0x0015_6b28,
        a_be_reward_int_get_section2_entry,
        "BERewardInt_GetSection2Entry",
    ),
    (
        0x0015_6b70,
        a_be_reward_int_get_section0,
        "BERewardInt_GetSection0",
    ),
    (
        0x0015_6b90,
        a_be_reward_int_get_section1,
        "BERewardInt_GetSection1",
    ),
    (
        0x0015_6bb0,
        a_be_reward_int_get_section2,
        "BERewardInt_GetSection2",
    ),
    (
        0x0015_6bd0,
        a_be_reward_int_get_poster_table,
        "BERewardInt_GetPosterTable",
    ),
    (
        0x0015_6bf0,
        a_be_reward_int_get_trading_card_table,
        "BERewardInt_GetTradingCardTable",
    ),
    (
        0x0015_6c10,
        a_be_reward_int_get_concept_art_table,
        "BERewardInt_GetConceptArtTable",
    ),
    (
        0x0015_6c30,
        a_be_reward_int_get_toy_table,
        "BERewardInt_GetToyTable",
    ),
    (
        0x0015_6c50,
        a_be_reward_int_get_video_table,
        "BERewardInt_GetVideoTable",
    ),
    (
        0x0015_7210,
        a_be_reward_int_get_reward_type_count,
        "BERewardInt_GetRewardTypeCount",
    ),
    (
        0x0015_72b0,
        a_be_reward_int_get_poster_count,
        "BERewardInt_GetPosterCount",
    ),
    (
        0x0015_72d0,
        a_be_reward_int_get_trading_card_count,
        "BERewardInt_GetTradingCardCount",
    ),
    (
        0x0015_72f0,
        a_be_reward_int_get_concept_art_count,
        "BERewardInt_GetConceptArtCount",
    ),
    (
        0x0015_7310,
        a_be_reward_int_get_toy_count,
        "BERewardInt_GetToyCount",
    ),
    (
        0x0015_7330,
        a_be_reward_int_get_video_count,
        "BERewardInt_GetVideoCount",
    ),
    (
        0x0015_7370,
        a_be_reward_int_get_cheat_char_count,
        "BERewardInt_GetCheatCharCount",
    ),
    (
        0x0015_7390,
        a_be_reward_int_count_set_bits,
        "BERewardInt_CountSetBits",
    ),
    (0x0015_73f0, a_be_reward_int_set_bit, "BERewardInt_SetBit"),
    (0x0015_7430, a_be_reward_int_test_bit, "BERewardInt_TestBit"),
    (
        0x0015_7468,
        a_be_reward_int_is_reward_unlocked,
        "BERewardInt_IsRewardUnlocked",
    ),
    (
        0x0015_7518,
        a_be_reward_int_count_unlocked,
        "BERewardInt_CountUnlocked",
    ),
    (
        0x0015_75c0,
        a_be_reward_int_count_unlocked_posters,
        "BERewardInt_CountUnlockedPosters",
    ),
    (
        0x0015_7620,
        a_be_reward_int_count_unlocked_trading_cards,
        "BERewardInt_CountUnlockedTradingCards",
    ),
    (
        0x0015_7680,
        a_be_reward_int_count_unlocked_concept_arts,
        "BERewardInt_CountUnlockedConceptArts",
    ),
    (
        0x0015_76e0,
        a_be_reward_int_count_unlocked_toys,
        "BERewardInt_CountUnlockedToys",
    ),
    (
        0x0015_7740,
        a_be_reward_int_count_unlocked_videos,
        "BERewardInt_CountUnlockedVideos",
    ),
    (
        0x0015_78a0,
        a_be_reward_int_are_all_peaks_complete,
        "BERewardInt_AreAllPeaksComplete",
    ),
    (
        0x0015_7a78,
        a_be_reward_int_is_peak_complete,
        "BERewardInt_IsPeakComplete",
    ),
    (
        0x0015_7b08,
        a_be_reward_int_is_rival_reward_pending,
        "BERewardInt_IsRivalRewardPending",
    ),
    (
        0x0015_7b70,
        a_berewardint_is_rival_reward_pending_for,
        "BERewardInt_IsRivalRewardPendingFor",
    ),
    (
        0x0015_7bf0,
        a_be_reward_int_is_peak_goal_complete,
        "BERewardInt_IsPeakGoalComplete",
    ),
    (
        0x0015_7d60,
        a_be_reward_int_is_poster_unlocked,
        "BERewardInt_IsPosterUnlocked",
    ),
    (
        0x0015_7da0,
        a_be_reward_int_is_trading_card_unlocked,
        "BERewardInt_IsTradingCardUnlocked",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintreward`).
    const GATE: u32 = DATA + 0x3170;
    const MAGIC: u32 = 0x5e23_0018;

    /// Private fixture range: DATA + 0xcc_0000 .. DATA + 0xd0_0000.
    const FIX: u32 = DATA + 0xcc_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_PROFILE: u32 = CFG + 0x00;
    const CFG_CHARACTER: u32 = CFG + 0x08;
    const CFG_PENDING: u32 = CFG + 0x10;
    const CFG_ALLOC: u32 = CFG + 0x18;
    const CFG_BETTER_MASK: u32 = CFG + 0x1c;
    const CFG_COLLECT: u32 = CFG + 0x20;
    const CFG_MISSION: u32 = CFG + 0x24;
    const CFG_EARNINGS: u32 = CFG + 0x28;
    const CFG_PEAK_MASK: u32 = CFG + 0x2c;
    const CFG_BETTER_TRUE: u32 = CFG + 0x30;
    const CFG_DISPATCH: u32 = CFG + 0x38;
    const JOURNAL: u32 = FIX + 0x400;
    const JUMP: u32 = FIX + 0x800;
    const DATA_FIX: u32 = FIX + 0x2000;
    const RETURN: u32 = 0x0040_0000;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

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

    fn edge_word(seed: u32, r: &mut Rng) -> u32 {
        match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x8000_0000,
            4 => r.next_u32(),
            _ => r.next_u32() & 0x7fff_ffff,
        }
    }

    fn journal_pair(c: &mut Cpu, a: u64, b: u64) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x10 + 16 * n;
        put64(c, at, a);
        put64(c, at + 8, b);
        put32(c, JOURNAL, n + 1);
    }

    fn jump_hook(c: &mut Cpu, pc: u32, start: u32, end: u32) {
        let n = c.bus.read32(JUMP);
        let at = JUMP + 0x10 + 0x20 * n;
        put32(c, at, pc);
        put32(c, at + 4, start);
        put32(c, at + 8, end);
        put64(c, at + 0x10, c.g[A0][0]);
        put32(c, JUMP, n + 1);
        c.pc = 0xdead_0001;
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! answer_fake {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                c.g[V0][0] = c.bus.read64(CFG_DISPATCH);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    answer_fake!(fake_poster_unlocked, ssx3_ee::s01::f_00157d60__generated);
    answer_fake!(
        fake_trading_card_unlocked,
        ssx3_ee::s01::f_00157da0__generated
    );
    answer_fake!(
        fake_concept_art_unlocked,
        ssx3_ee::s01::f_00157de0__generated
    );
    answer_fake!(fake_video_unlocked, ssx3_ee::s01::f_00157e60__generated);
    answer_fake!(fake_toy_unlocked, ssx3_ee::s01::f_00157e20__generated);
    answer_fake!(
        fake_rider_item_unlocked,
        ssx3_ee::s01::f_00157ee0__generated
    );
    answer_fake!(fake_count_posters, ssx3_ee::s01::f_001575c0__generated);
    answer_fake!(fake_count_trading, ssx3_ee::s01::f_00157620__generated);
    answer_fake!(fake_count_concept, ssx3_ee::s01::f_00157680__generated);
    answer_fake!(fake_count_videos, ssx3_ee::s01::f_00157740__generated);
    answer_fake!(fake_count_toys, ssx3_ee::s01::f_001576e0__generated);
    answer_fake!(fake_count_rider_items, ssx3_ee::s01::f_001577a0__generated);
    answer_fake!(fake_poster_count, ssx3_ee::s01::f_001572b0__generated);
    answer_fake!(fake_trading_count, ssx3_ee::s01::f_001572d0__generated);
    answer_fake!(fake_concept_count, ssx3_ee::s01::f_001572f0__generated);
    answer_fake!(fake_video_count, ssx3_ee::s01::f_00157330__generated);
    answer_fake!(fake_toy_count, ssx3_ee::s01::f_00157310__generated);

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(CFG_ALLOC) as u64;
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
        let new = c.g[A2][0] as u32;
        let mask = c.bus.read32(CFG_BETTER_MASK);
        let answer = if (mask >> (new & 31)) & 1 != 0 {
            c.bus.read64(CFG_BETTER_TRUE)
        } else {
            0
        };
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_event_best_place(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_event_best_place),
                ssx3_ee::s01::f_00158910__generated,
            );
        }
        let track = c.g[A3][0];
        let kind = c.g[T0][0];
        journal_pair(c, track, kind);
        let answer = ((track as u32).wrapping_add(kind as u32)) & 0x1f;
        c.g[V0][0] = sx(answer);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_collectible(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collectible),
                ssx3_ee::s01::f_001589b0__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_COLLECT));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mission(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mission),
                ssx3_ee::s01::f_00158a50__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_MISSION));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_earnings(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_earnings),
                ssx3_ee::s01::f_00158af0__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_EARNINGS));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_peak_goal_complete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_peak_goal_complete),
                ssx3_ee::s01::f_00157bf0__generated,
            );
        }
        let goal = c.g[T0][0];
        journal_pair(c, goal, c.g[A1][0]);
        let mask = c.bus.read32(CFG_PEAK_MASK);
        let answer = ((mask >> ((goal as u32) & 31)) & 1) as u64;
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_peak_complete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_peak_complete),
                ssx3_ee::s01::f_00157a78__generated,
            );
        }
        let index = c.g[A3][0];
        let mask = c.bus.read32(CFG_PEAK_MASK);
        let answer = ((mask >> ((index as u32) & 31)) & 1) as u64;
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_profile),
                ssx3_ee::s01::f_0014a0e0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_character),
                ssx3_ee::s01::f_0014a080__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_CHARACTER);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_rival_pending_for(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_rival_pending_for),
                ssx3_ee::s01::f_00157b70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_PENDING);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156A60),
                fake_is_better_place,
                prev_cell(fake_is_better_place),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158910),
                fake_get_event_best_place,
                prev_cell(fake_get_event_best_place),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001589B0),
                fake_collectible,
                prev_cell(fake_collectible),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158A50),
                fake_mission,
                prev_cell(fake_mission),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158AF0),
                fake_earnings,
                prev_cell(fake_earnings),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157BF0),
                fake_is_peak_goal_complete,
                prev_cell(fake_is_peak_goal_complete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157A78),
                fake_is_peak_complete,
                prev_cell(fake_is_peak_complete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0E0),
                fake_get_profile,
                prev_cell(fake_get_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
                fake_get_character,
                prev_cell(fake_get_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157B70),
                fake_is_rival_pending_for,
                prev_cell(fake_is_rival_pending_for),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157D60),
                fake_poster_unlocked,
                prev_cell(fake_poster_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157DA0),
                fake_trading_card_unlocked,
                prev_cell(fake_trading_card_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157DE0),
                fake_concept_art_unlocked,
                prev_cell(fake_concept_art_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157E60),
                fake_video_unlocked,
                prev_cell(fake_video_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157E20),
                fake_toy_unlocked,
                prev_cell(fake_toy_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157EE0),
                fake_rider_item_unlocked,
                prev_cell(fake_rider_item_unlocked),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001575C0),
                fake_count_posters,
                prev_cell(fake_count_posters),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157620),
                fake_count_trading,
                prev_cell(fake_count_trading),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157680),
                fake_count_concept,
                prev_cell(fake_count_concept),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157740),
                fake_count_videos,
                prev_cell(fake_count_videos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001576E0),
                fake_count_toys,
                prev_cell(fake_count_toys),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001577A0),
                fake_count_rider_items,
                prev_cell(fake_count_rider_items),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001572B0),
                fake_poster_count,
                prev_cell(fake_poster_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001572D0),
                fake_trading_count,
                prev_cell(fake_trading_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001572F0),
                fake_concept_count,
                prev_cell(fake_concept_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157330),
                fake_video_count,
                prev_cell(fake_video_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157310),
                fake_toy_count,
                prev_cell(fake_toy_count),
            );
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        put32(c, GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, with_fakes: bool) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(RETURN);
        c.hooks.jump_out = jump_hook;
        for i in 0..0x1000u32 {
            put32(c, FIX + 4 * i, 0);
        }
        if with_fakes {
            arm(c);
        } else {
            put32(c, GATE, 0);
        }
        r
    }

    fn record_result(c: &mut Cpu) {
        if c.pc == RETURN {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                record_result(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                record_result(c);
            }
        };
    }

    // --- BERewardInt_GetInstance. -------------------------------------------------------------
    // Branches: singleton null (alloc call with 0x18/0x45a938/0/0, +8 cleared, +0xc vtable
    // installed, slot updated) and non-null; returned lw sign-extension for positive, negative
    // and 0xffffffff words.

    pair!(
        old_get_instance,
        new_get_instance,
        ssx3_ee::s01::f_001569c0__generated,
        a_be_reward_int_get_instance
    );

    #[test]
    fn be_reward_int_get_instance_boundary() {
        fakes::boundary(old_get_instance, new_get_instance, 64, &|c, seed| {
            let _r = prepare(c, seed, 0x0015_69c0, true);
            let slot = GAME_GP.wrapping_sub(GP_INSTANCE_OFFSET);
            let existing = match seed % 4 {
                0 => 0,
                1 => DATA_FIX + 0x3000,
                2 => 0x8000_0000,
                _ => 0xffff_ffff,
            };
            put32(c, slot, existing);
            put32(c, CFG_ALLOC, DATA_FIX);
        });
    }

    // --- BERewardInt_IsRewardsFileLoaded. -----------------------------------------------------
    // Leaf. Branches: handle == -1 / other, open count zero / nonzero (including high-bit).

    pair!(
        old_loaded,
        new_loaded,
        ssx3_ee::s01::f_00156a38__generated,
        a_be_reward_int_is_rewards_file_loaded
    );

    #[test]
    fn be_reward_int_is_rewards_file_loaded_boundary() {
        fakes::boundary_mapped(
            old_loaded,
            new_loaded,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_6a38, false);
                let handle = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0xffff_fffe,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let open = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, REWARDS_FILE_OBJECT, handle);
                put32(c, REWARDS_FILE_OBJECT + REWARDS_FILE_OPEN_COUNT, open);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_IsBetterPlace. -----------------------------------------------------------
    // Leaf. Branches: new == -1, old == -1, signed whole-64 new < old and new >= old including
    // high-word-only and 0x8000_0000_0000_0000 values.

    pair!(
        old_is_better_place,
        new_is_better_place,
        ssx3_ee::s01::f_00156a60__generated,
        a_be_reward_int_is_better_place
    );

    #[test]
    fn be_reward_int_is_better_place_boundary() {
        fakes::boundary_mapped(
            old_is_better_place,
            new_is_better_place,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_6a60, false);
                let edges = [
                    u64::MAX,
                    0,
                    1,
                    u64::MAX - 1,
                    0x8000_0000_0000_0000,
                    0x0000_0001_0000_0000,
                ];
                let new_place = if seed % 3 == 0 {
                    u64::MAX
                } else if seed % 5 == 0 {
                    edges[((seed / 5) as usize) % edges.len()]
                } else {
                    full64(&mut r)
                };
                let old_place = if seed % 4 == 0 {
                    u64::MAX
                } else if seed % 7 == 0 {
                    edges[((seed / 7) as usize) % edges.len()]
                } else {
                    full64(&mut r)
                };
                c.g[A1][0] = old_place;
                c.g[A2][0] = new_place;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Section entries. --------------------------------------------------------------------
    // Branches: rewards-file call + indexed pointer arithmetic with signed base words and
    // high-word argument bits ignored (low 32 only), wrapping address add.

    pair!(
        old_section0_entry,
        new_section0_entry,
        ssx3_ee::s01::f_00156a90__generated,
        a_be_reward_int_get_section0_entry
    );

    #[test]
    fn be_reward_int_get_section0_entry_boundary() {
        fakes::boundary(old_section0_entry, new_section0_entry, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6a90, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_SECTION0,
                edge_word(seed, &mut r),
            );
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 8) as u64;
        });
    }

    pair!(
        old_section1_entry,
        new_section1_entry,
        ssx3_ee::s01::f_00156ae0__generated,
        a_be_reward_int_get_section1_entry
    );

    #[test]
    fn be_reward_int_get_section1_entry_boundary() {
        fakes::boundary(old_section1_entry, new_section1_entry, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6ae0, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_SECTION1,
                edge_word(seed, &mut r),
            );
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 8) as u64;
        });
    }

    pair!(
        old_section2_entry,
        new_section2_entry,
        ssx3_ee::s01::f_00156b28__generated,
        a_be_reward_int_get_section2_entry
    );

    #[test]
    fn be_reward_int_get_section2_entry_boundary() {
        fakes::boundary(old_section2_entry, new_section2_entry, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6b28, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_SECTION2,
                edge_word(seed, &mut r),
            );
            c.g[A1][0] = high_bits(&mut r, seed) | (r.next_u32() % 8) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | (r.next_u32() % 8) as u64;
        });
    }

    // --- Reward file field getters. ----------------------------------------------------------
    // Branches: one rewards-file call, sign-extended field word (0/1/negative/extreme/random).

    pair!(
        old_section0,
        new_section0,
        ssx3_ee::s01::f_00156b70__generated,
        a_be_reward_int_get_section0
    );
    #[test]
    fn be_reward_int_get_section0_boundary() {
        fakes::boundary(old_section0, new_section0, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6b70, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_SECTION0,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_section1,
        new_section1,
        ssx3_ee::s01::f_00156b90__generated,
        a_be_reward_int_get_section1
    );
    #[test]
    fn be_reward_int_get_section1_boundary() {
        fakes::boundary(old_section1, new_section1, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6b90, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_SECTION1,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_section2,
        new_section2,
        ssx3_ee::s01::f_00156bb0__generated,
        a_be_reward_int_get_section2
    );
    #[test]
    fn be_reward_int_get_section2_boundary() {
        fakes::boundary(old_section2, new_section2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6bb0, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_SECTION2,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_poster_table,
        new_poster_table,
        ssx3_ee::s01::f_00156bd0__generated,
        a_be_reward_int_get_poster_table
    );
    #[test]
    fn be_reward_int_get_poster_table_boundary() {
        fakes::boundary(old_poster_table, new_poster_table, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6bd0, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_POSTER_TABLE,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_trading_card_table,
        new_trading_card_table,
        ssx3_ee::s01::f_00156bf0__generated,
        a_be_reward_int_get_trading_card_table
    );
    #[test]
    fn be_reward_int_get_trading_card_table_boundary() {
        fakes::boundary(
            old_trading_card_table,
            new_trading_card_table,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_6bf0, false);
                put32(
                    c,
                    REWARDS_FILE_OBJECT + REWARDS_TRADING_CARD_TABLE,
                    edge_word(seed, &mut r),
                );
            },
        );
    }

    pair!(
        old_concept_art_table,
        new_concept_art_table,
        ssx3_ee::s01::f_00156c10__generated,
        a_be_reward_int_get_concept_art_table
    );
    #[test]
    fn be_reward_int_get_concept_art_table_boundary() {
        fakes::boundary(
            old_concept_art_table,
            new_concept_art_table,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_6c10, false);
                put32(
                    c,
                    REWARDS_FILE_OBJECT + REWARDS_CONCEPT_ART_TABLE,
                    edge_word(seed, &mut r),
                );
            },
        );
    }

    pair!(
        old_toy_table,
        new_toy_table,
        ssx3_ee::s01::f_00156c30__generated,
        a_be_reward_int_get_toy_table
    );
    #[test]
    fn be_reward_int_get_toy_table_boundary() {
        fakes::boundary(old_toy_table, new_toy_table, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6c30, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_TOY_TABLE,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_video_table,
        new_video_table,
        ssx3_ee::s01::f_00156c50__generated,
        a_be_reward_int_get_video_table
    );
    #[test]
    fn be_reward_int_get_video_table_boundary() {
        fakes::boundary(old_video_table, new_video_table, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_6c50, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_VIDEO_TABLE,
                edge_word(seed, &mut r),
            );
        });
    }

    // --- BERewardInt_GetRewardTypeCount. -----------------------------------------------------
    // Branches: each of the seven table cases (five count getters, 0x14, 0), unknown table
    // target (jump_out), out-of-range type (0, 2, 9, 10, -1) and high-word-only type bits;
    // whole 64-bit getter answer forwarded (high bits set).

    pair!(
        old_type_count,
        new_type_count,
        ssx3_ee::s01::f_00157210__generated,
        a_be_reward_int_get_reward_type_count
    );

    #[test]
    fn be_reward_int_get_reward_type_count_boundary() {
        fakes::boundary(old_type_count, new_type_count, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7210, true);
            put64(c, CFG_DISPATCH, 0x1234_5678_9abc_def0);
            let targets = [
                0x0015_7244u32,
                0x0015_7254,
                0x0015_7264,
                0x0015_7274,
                0x0015_7284,
                0x0015_7294,
                0x0015_729c,
            ];
            for (i, t) in targets.into_iter().enumerate() {
                put32(c, REWARD_TYPE_COUNT_TABLE + 4 * i as u32, t);
            }
            let scenario = seed % 16;
            let idx = ((seed / 16) % 7) as u32;
            let ty_low: u32 = match scenario {
                0 => 0,
                1 => 2,
                2 => 10,
                3 => 0xffff_ffff,
                4 => 9,
                _ => 3 + idx,
            };
            if scenario == 15 {
                put32(c, REWARD_TYPE_COUNT_TABLE + 4 * idx, 0x0015_7300);
            }
            let high = high_bits(&mut r, seed);
            c.g[A0][0] = high | DATA_FIX as u64;
            c.g[A1][0] = high ^ ty_low as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Count getters. ----------------------------------------------------------------------
    // Branches: one rewards-file call, sign-extended field word (0/1/negative/extreme/random).

    pair!(
        old_poster_count,
        new_poster_count,
        ssx3_ee::s01::f_001572b0__generated,
        a_be_reward_int_get_poster_count
    );
    #[test]
    fn be_reward_int_get_poster_count_boundary() {
        fakes::boundary(old_poster_count, new_poster_count, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_72b0, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_POSTER_COUNT,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_trading_count,
        new_trading_count,
        ssx3_ee::s01::f_001572d0__generated,
        a_be_reward_int_get_trading_card_count
    );
    #[test]
    fn be_reward_int_get_trading_card_count_boundary() {
        fakes::boundary(old_trading_count, new_trading_count, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_72d0, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_TRADING_CARD_COUNT,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_concept_count,
        new_concept_count,
        ssx3_ee::s01::f_001572f0__generated,
        a_be_reward_int_get_concept_art_count
    );
    #[test]
    fn be_reward_int_get_concept_art_count_boundary() {
        fakes::boundary(old_concept_count, new_concept_count, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_72f0, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_CONCEPT_ART_COUNT,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_toy_count,
        new_toy_count,
        ssx3_ee::s01::f_00157310__generated,
        a_be_reward_int_get_toy_count
    );
    #[test]
    fn be_reward_int_get_toy_count_boundary() {
        fakes::boundary(old_toy_count, new_toy_count, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7310, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_TOY_COUNT,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_video_count,
        new_video_count,
        ssx3_ee::s01::f_00157330__generated,
        a_be_reward_int_get_video_count
    );
    #[test]
    fn be_reward_int_get_video_count_boundary() {
        fakes::boundary(old_video_count, new_video_count, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7330, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_VIDEO_COUNT,
                edge_word(seed, &mut r),
            );
        });
    }

    pair!(
        old_cheat_count,
        new_cheat_count,
        ssx3_ee::s01::f_00157370__generated,
        a_be_reward_int_get_cheat_char_count
    );
    #[test]
    fn be_reward_int_get_cheat_char_count_boundary() {
        fakes::boundary(old_cheat_count, new_cheat_count, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7370, false);
            put32(
                c,
                REWARDS_FILE_OBJECT + REWARDS_CHEAT_CHAR_COUNT,
                edge_word(seed, &mut r),
            );
        });
    }

    // --- BERewardInt_CountSetBits. -----------------------------------------------------------
    // Leaf. Branches: bits <= 0 (0, -1, high-bit negative), positive counts 1..64 crossing
    // 8-bit byte boundaries and ending mid-byte, inner 8-bit loop done and more, outer loop
    // more and done, signed byte bits. Not reached: event back-edge delivery.

    pair!(
        old_count_set_bits,
        new_count_set_bits,
        ssx3_ee::s01::f_00157390__generated,
        a_be_reward_int_count_set_bits
    );

    #[test]
    fn be_reward_int_count_set_bits_boundary() {
        fakes::boundary_mapped(
            old_count_set_bits,
            new_count_set_bits,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7390, false);
                let bits = match seed % 12 {
                    0 => 0,
                    1 => 1,
                    2 => 7,
                    3 => 8,
                    4 => 9,
                    5 => 31,
                    6 => 32,
                    7 => 64,
                    8 => (-1i64) as u64,
                    9 => 0x8000_0000_0000_0000,
                    10 => 0xffff_ffff_0000_0000,
                    _ => (seed % 90) as u64,
                };
                c.g[A1][0] = bits;
                c.g[A2][0] = DATA_FIX as u64;
                for i in 0..32u32 {
                    put8(c, DATA_FIX + i, r.next_u32() as u8);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_SetBit / TestBit. -------------------------------------------------------
    // Leaf. Branches: whole-64 positive and negative bit indices (the signed adjustment path),
    // low-32 byte indices 0..31 and bit shifts 0..7, byte read/set and read test.

    pair!(
        old_set_bit,
        new_set_bit,
        ssx3_ee::s01::f_001573f0__generated,
        a_be_reward_int_set_bit
    );

    #[test]
    fn be_reward_int_set_bit_boundary() {
        fakes::boundary_mapped(
            old_set_bit,
            new_set_bit,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_73f0, false);
                let low = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 7,
                    3 => 8,
                    4 => 31,
                    5 => 64,
                    6 => 255,
                    _ => (seed as u64 / 8) % 256,
                };
                let bit = if seed % 3 == 0 {
                    0x8000_0000_0000_0000u64 | low
                } else {
                    low
                };
                c.g[A1][0] = bit;
                c.g[A2][0] = DATA_FIX as u64;
                for i in 0..64u32 {
                    put8(c, DATA_FIX + i, r.next_u32() as u8);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_test_bit,
        new_test_bit,
        ssx3_ee::s01::f_00157430__generated,
        a_be_reward_int_test_bit
    );

    #[test]
    fn be_reward_int_test_bit_boundary() {
        fakes::boundary_mapped(
            old_test_bit,
            new_test_bit,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7430, false);
                let low = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 7,
                    3 => 8,
                    4 => 31,
                    5 => 64,
                    6 => 255,
                    _ => (seed as u64 / 8) % 256,
                };
                let bit = if seed % 3 == 0 {
                    0x8000_0000_0000_0000u64 | low
                } else {
                    low
                };
                c.g[A1][0] = bit;
                c.g[A2][0] = DATA_FIX as u64;
                for i in 0..64u32 {
                    put8(c, DATA_FIX + i, r.next_u32() as u8);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_IsRewardUnlocked. -------------------------------------------------------
    // Branches: all six table targets (poster, trading card, concept art, video, toy, rider
    // item with +0xa adjustment), out-of-range type (0, 2, -1, 9) and high-word-only type bits,
    // unknown table target (jump_out), item passed whole in t0; whole 64-bit answer forwarded.

    pair!(
        old_is_reward_unlocked,
        new_is_reward_unlocked,
        ssx3_ee::s01::f_00157468__generated,
        a_be_reward_int_is_reward_unlocked
    );

    #[test]
    fn be_reward_int_is_reward_unlocked_boundary() {
        fakes::boundary(
            old_is_reward_unlocked,
            new_is_reward_unlocked,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7468, true);
                put64(c, CFG_DISPATCH, 0xfeed_face_0000_0001);
                let targets = [
                    0x0015_74a0u32,
                    0x0015_74b0,
                    0x0015_74c0,
                    0x0015_74d0,
                    0x0015_74e0,
                    0x0015_74f0,
                ];
                for (i, t) in targets.into_iter().enumerate() {
                    put32(c, REWARD_UNLOCKED_TABLE + 4 * i as u32, t);
                }
                let scenario = seed % 16;
                let idx = ((seed / 16) % 6) as u32;
                let ty_low: u32 = match scenario {
                    0 => 0,
                    1 => 2,
                    2 => 9,
                    3 => 0xffff_ffff,
                    4 => 3 + (idx + 1) % 6,
                    _ => 3 + idx,
                };
                if scenario == 15 {
                    put32(c, REWARD_UNLOCKED_TABLE + 4 * idx, 0x0015_7500);
                }
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = high | DATA_FIX as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = high ^ ty_low as u64;
                c.g[T0][0] = full64(&mut r);
            },
        );
    }

    // --- BERewardInt_CountUnlocked. ----------------------------------------------------------
    // Branches: all six table targets, out-of-range type, unknown table target (jump_out),
    // whole 64-bit a1/a2/type lanes forwarded, whole 64-bit answer forwarded.

    pair!(
        old_count_unlocked,
        new_count_unlocked,
        ssx3_ee::s01::f_00157518__generated,
        a_be_reward_int_count_unlocked
    );

    #[test]
    fn be_reward_int_count_unlocked_boundary() {
        fakes::boundary(old_count_unlocked, new_count_unlocked, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7518, true);
            put64(c, CFG_DISPATCH, 0x0bad_c0de_1234_5678);
            let targets = [
                0x0015_754cu32,
                0x0015_755c,
                0x0015_756c,
                0x0015_757c,
                0x0015_758c,
                0x0015_759c,
            ];
            for (i, t) in targets.into_iter().enumerate() {
                put32(c, REWARD_COUNT_UNLOCKED_TABLE + 4 * i as u32, t);
            }
            let scenario = seed % 16;
            let idx = ((seed / 16) % 6) as u32;
            let ty_low: u32 = match scenario {
                0 => 0,
                1 => 2,
                2 => 9,
                3 => 0xffff_ffff,
                4 => 3 + (idx + 1) % 6,
                _ => 3 + idx,
            };
            if scenario == 15 {
                put32(c, REWARD_COUNT_UNLOCKED_TABLE + 4 * idx, 0x0015_77c0);
            }
            let high = high_bits(&mut r, seed);
            c.g[A0][0] = high | DATA_FIX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = high ^ ty_low as u64;
        });
    }

    // --- CountUnlockedX family. --------------------------------------------------------------
    // Branches: rewards-file count word zero, tiny, byte-boundary, negative and u32-high-bit,
    // bit array seeded at the profile/character offset; two calls per fixture.

    macro_rules! count_family_test {
        ($old:ident, $new:ident, $gen:path, $adm:ident, $test:ident, $entry:expr, $field:ident, $extra:expr) => {
            pair!($old, $new, $gen, $adm);
            #[test]
            fn $test() {
                fakes::boundary($old, $new, 64, &|c, seed| {
                    let mut r = prepare(c, seed, $entry, false);
                    let count = match seed % 8 {
                        0 => 0,
                        1 => 1,
                        2 => 7,
                        3 => 8,
                        4 => 31,
                        5 => 63,
                        6 => 0xffff_ffff,
                        _ => 0x8000_0000,
                    };
                    put32(c, REWARDS_FILE_OBJECT + $field, count);
                    let a1 = high_bits(&mut r, seed) | (r.next_u32() % 3) as u64;
                    let a2 = high_bits(&mut r, seed / 2) | (r.next_u32() % 3) as u64;
                    let base = REWARD_BASE
                        .wrapping_add((a1 as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
                        .wrapping_add((a2 as u32).wrapping_mul(REWARD_CHAR_STRIDE))
                        .wrapping_add($extra);
                    for i in 0..16u32 {
                        put8(c, base + i, r.next_u32() as u8);
                    }
                    c.g[A0][0] = full64(&mut r);
                    c.g[A1][0] = a1;
                    c.g[A2][0] = a2;
                });
            }
        };
    }

    count_family_test!(
        old_count_posters,
        new_count_posters,
        ssx3_ee::s01::f_001575c0__generated,
        a_be_reward_int_count_unlocked_posters,
        be_reward_int_count_unlocked_posters_boundary,
        0x0015_75c0,
        REWARDS_POSTER_COUNT,
        0xf30
    );
    count_family_test!(
        old_count_trading,
        new_count_trading,
        ssx3_ee::s01::f_00157620__generated,
        a_be_reward_int_count_unlocked_trading_cards,
        be_reward_int_count_unlocked_trading_cards_boundary,
        0x0015_7620,
        REWARDS_TRADING_CARD_COUNT,
        0xf36
    );
    count_family_test!(
        old_count_concept,
        new_count_concept,
        ssx3_ee::s01::f_00157680__generated,
        a_be_reward_int_count_unlocked_concept_arts,
        be_reward_int_count_unlocked_concept_arts_boundary,
        0x0015_7680,
        REWARDS_CONCEPT_ART_COUNT,
        0xf45
    );
    count_family_test!(
        old_count_toys,
        new_count_toys,
        ssx3_ee::s01::f_001576e0__generated,
        a_be_reward_int_count_unlocked_toys,
        be_reward_int_count_unlocked_toys_boundary,
        0x0015_76e0,
        REWARDS_TOY_COUNT,
        0xf53
    );
    count_family_test!(
        old_count_videos,
        new_count_videos,
        ssx3_ee::s01::f_00157740__generated,
        a_be_reward_int_count_unlocked_videos,
        be_reward_int_count_unlocked_videos_boundary,
        0x0015_7740,
        REWARDS_VIDEO_COUNT,
        0xf52
    );

    // --- BERewardInt_AreAllPeaksComplete. ----------------------------------------------------
    // Branches: IsPeakComplete false at index 0/1/2, all three true, whole 64-bit self/profile/
    // ctx forwarding and index in a3. Not reached: event back-edge delivery.

    pair!(
        old_all_peaks,
        new_all_peaks,
        ssx3_ee::s01::f_001578a0__generated,
        a_be_reward_int_are_all_peaks_complete
    );

    #[test]
    fn be_reward_int_are_all_peaks_complete_boundary() {
        fakes::boundary(old_all_peaks, new_all_peaks, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_78a0, true);
            let mask = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 3,
                3 => 7,
                4 => 5,
                _ => r.next_u32(),
            };
            put32(c, CFG_PEAK_MASK, mask);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_IsPeakComplete. ---------------------------------------------------------
    // Branches: IsPeakGoalComplete false at goal 0/1/2/3, all four true, goal index passed in
    // t0 (journaled), whole 64-bit self/a/b/c forwarding. Not reached: event back-edge delivery.

    pair!(
        old_peak_complete,
        new_peak_complete,
        ssx3_ee::s01::f_00157a78__generated,
        a_be_reward_int_is_peak_complete
    );

    #[test]
    fn be_reward_int_is_peak_complete_boundary() {
        fakes::boundary(old_peak_complete, new_peak_complete, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7a78, true);
            let mask = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 3,
                3 => 7,
                4 => 0xf,
                5 => 5,
                _ => r.next_u32(),
            };
            put32(c, CFG_PEAK_MASK, mask);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_IsRivalRewardPending. ---------------------------------------------------
    // Branches: profile and character lookups with whole rider forwarding, pending query with
    // (self, profile answer, character answer, peak) whole; whole 64-bit answer preserved.

    pair!(
        old_rival_pending,
        new_rival_pending,
        ssx3_ee::s01::f_00157b08__generated,
        a_be_reward_int_is_rival_reward_pending
    );

    #[test]
    fn be_reward_int_is_rival_reward_pending_boundary() {
        fakes::boundary(old_rival_pending, new_rival_pending, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7b08, true);
            put64(c, CFG_PROFILE, 0x1111_2222_3333_4444 ^ full64(&mut r));
            put64(c, CFG_CHARACTER, 0x5555_6666_7777_8888 ^ full64(&mut r));
            put64(c, CFG_PENDING, 0x8000_0000_0000_0001 ^ (seed as u64 & 3));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_IsRivalRewardPendingFor. ------------------------------------------------
    // Leaf. Branches: whole 64-bit peak == 1 (bit 12), == 2 (bit 13), other (0, 3, -1, high-word
    // variants) returning 0; profile/character low-32 scaling and random 64-bit flag word.

    pair!(
        old_rival_pending_for,
        new_rival_pending_for,
        ssx3_ee::s01::f_00157b70__generated,
        a_berewardint_is_rival_reward_pending_for
    );

    #[test]
    fn berewardint_is_rival_reward_pending_for_boundary() {
        fakes::boundary_mapped(
            old_rival_pending_for,
            new_rival_pending_for,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7b70, false);
                let a1 = high_bits(&mut r, seed) | (r.next_u32() % 4) as u64;
                let a2 = high_bits(&mut r, seed / 2) | (r.next_u32() % 4) as u64;
                let peak = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => u64::MAX,
                    5 => 0x0000_0001_0000_0001,
                    6 => 0x0000_0001_0000_0002,
                    7 => 0xffff_ffff_0000_0001,
                    8 => 0x0000_0002_0000_0002,
                    _ => (r.next_u32() % 5) as u64,
                };
                let addr = REWARD_BASE
                    .wrapping_add((a2 as u32).wrapping_mul(REWARD_CHAR_STRIDE))
                    .wrapping_add((a1 as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
                    .wrapping_add(REWARD_PEAK_BITS);
                put64(c, addr, full64(&mut r));
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                c.g[A3][0] = peak;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_IsPeakGoalComplete. -----------------------------------------------------
    // Branches: kind 0/1 track table (negative terminator, five tracks all better, early
    // failure at various tracks), kind 2 (collectible not better, mission not better, both
    // better), kind 3 earnings better/not and whole answer, invalid and negative kinds; track
    // and kind-byte passed in a3/t0 (journaled); whole 64-bit answers preserved.

    pair!(
        old_peak_goal_complete,
        new_peak_goal_complete,
        ssx3_ee::s01::f_00157bf0__generated,
        a_be_reward_int_is_peak_goal_complete
    );

    #[test]
    fn be_reward_int_is_peak_goal_complete_boundary() {
        fakes::boundary(
            old_peak_goal_complete,
            new_peak_goal_complete,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7bf0, true);
                put64(c, CFG_BETTER_TRUE, 0x0000_0001_0000_0001);
                let peak = ((seed / 3) % 3) as u32;
                let table_base = PEAK_TRACK_TABLE.wrapping_add(peak.wrapping_mul(0x28));
                let term_at = if seed % 9 == 0 {
                    ((seed / 9) % 5) as u32
                } else {
                    5
                };
                for kk in 0..2u32 {
                    for j in 0..5u32 {
                        let track = if j == term_at {
                            0xffu8
                        } else {
                            (j as u8).wrapping_add((seed % 3) as u8)
                        };
                        let kbyte = ((kk as u8).wrapping_add(((seed / 5) % 2) as u8)) & 1;
                        put8(c, table_base + kk * 10 + 2 * j, track);
                        put8(c, table_base + kk * 10 + 2 * j + 1, kbyte);
                    }
                }
                let better_mask = match seed % 7 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 0x1,
                    3 => 0x3,
                    4 => 0x5555_5555,
                    5 => 0xaaaa_aaaa,
                    _ => r.next_u32(),
                };
                put32(c, CFG_BETTER_MASK, better_mask);
                put32(c, CFG_COLLECT, 0);
                put32(c, CFG_MISSION, 1);
                put32(c, CFG_EARNINGS, 0);
                let kind = match (seed / 17) % 12 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => u64::MAX,
                    6 => 0xffff_ffff_ffff_fffe,
                    7 => 0x0000_0001_0000_0000,
                    8 => 0x0000_0001_0000_0002,
                    9 => 0x0000_0001_0000_0003,
                    10 => 0,
                    _ => 1,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = high_bits(&mut r, seed) | peak as u64;
                c.g[T0][0] = kind;
            },
        );
    }

    // --- BERewardInt_IsPosterUnlocked / IsTradingCardUnlocked. -------------------------------
    // Branches: TestBit called with (self, item, address +0xf30/+0xf36) where profile/character
    // low-32 scaling and whole item forwarding select the bit; hit and miss bits, high-word item
    // variants (signed adjustment path), byte offsets across 32 bytes.

    pair!(
        old_poster_unlocked,
        new_poster_unlocked,
        ssx3_ee::s01::f_00157d60__generated,
        a_be_reward_int_is_poster_unlocked
    );

    #[test]
    fn be_reward_int_is_poster_unlocked_boundary() {
        fakes::boundary(old_poster_unlocked, new_poster_unlocked, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_7d60, false);
            let a1 = high_bits(&mut r, seed) | (r.next_u32() % 3) as u64;
            let a2 = high_bits(&mut r, seed / 2) | (r.next_u32() % 3) as u64;
            let low_item = (r.next_u32() % 32) as u64;
            let item = high_bits(&mut r, seed / 3) | low_item;
            let base = REWARD_BASE
                .wrapping_add((a1 as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
                .wrapping_add((a2 as u32).wrapping_mul(REWARD_CHAR_STRIDE))
                .wrapping_add(0xf30);
            for i in 0..32u32 {
                put8(c, base + i, r.next_u32() as u8);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = a1;
            c.g[A2][0] = a2;
            c.g[A3][0] = item;
        });
    }

    pair!(
        old_trading_unlocked,
        new_trading_unlocked,
        ssx3_ee::s01::f_00157da0__generated,
        a_be_reward_int_is_trading_card_unlocked
    );

    #[test]
    fn be_reward_int_is_trading_card_unlocked_boundary() {
        fakes::boundary(
            old_trading_unlocked,
            new_trading_unlocked,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_7da0, false);
                let a1 = high_bits(&mut r, seed) | (r.next_u32() % 3) as u64;
                let a2 = high_bits(&mut r, seed / 2) | (r.next_u32() % 3) as u64;
                let low_item = (r.next_u32() % 32) as u64;
                let item = high_bits(&mut r, seed / 3) | low_item;
                let base = REWARD_BASE
                    .wrapping_add((a1 as u32).wrapping_mul(REWARD_PROFILE_STRIDE))
                    .wrapping_add((a2 as u32).wrapping_mul(REWARD_CHAR_STRIDE))
                    .wrapping_add(0xf36);
                for i in 0..32u32 {
                    put8(c, base + i, r.next_u32() as u8);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                c.g[A3][0] = item;
            },
        );
    }
}
