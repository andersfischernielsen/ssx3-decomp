//! `beintreward_4` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintreward-4`): the trading-card, concept-art and toy unlock helpers, the song
//! unlock writer, the points threshold getter, the rider reward wrapper and `BERewardInt_GrantReward`
//! from `src/be/beintreward.cpp`.
//!
//! The profile library (`0x004a6ca8`, profile stride `0x9b50`, character stride `0xf88`), the
//! rewards-file pointer block (`0x004c3e98`), the reward log (`0x004c3ef0`), the points threshold
//! table (`0x0045b048`) and the grant switch table (`0x0045aa40`, loaded from the game image by the
//! tests) stay in guest RAM at their real addresses through the named offsets below. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (`a0`..`a3`, `t0`..`t3`, same-unit calls included, so the call logs match the generated
//! bodies').
//!
//! Whole-register semantics preserved: the unlock award flag, count/total comparison, unlock bit
//! and song bit word, the rider-reward profile/character lanes, and `BERewardInt_GrantReward`'s
//! `bit < 0x20`, `bit - 17 < 3` (low-word sign-extended), early `IsRewardGranted`, item picks
//! (stored as the low word and reloaded sign-extended) and whole 64-bit reward ids are all kept
//! in 64-bit form. Card, poster, toy and concept-art picks forward the whole returned register to
//! their unlock call and the low-word sign-extended value to `AddNewReward`, as the old body does.
//! The two local arrays the old prologue copied from `.rodata`/`.data` are never read before they
//! are overwritten in the loops; they become Rust locals.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (no-argument message-center/GetRewardsFile
//! calls pass no lanes), the dead stack-table copies, and event back-edge delivery in the 60 Hz
//! boundary fixtures (the checks stay at the old loop heads; native code charges no cycles).
//! Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_ECON_INT_SPEND_MONEY: u32 = 0x0015_0b48;
const BE_ECON_INT_GET_MONEY: u32 = 0x0015_0928;
const BE_REWARD_INT_SET_BIT: u32 = 0x0015_73f0;
const BE_REWARD_INT_GET_REWARDS_FILE: u32 = 0x0015_a478;
const BE_REWARD_INT_COUNT_UNLOCKED_TRADING_CARDS: u32 = 0x0015_7620;
const BE_REWARD_INT_GET_TRADING_CARD_COUNT: u32 = 0x0015_72d0;
const BE_REWARD_INT_COUNT_UNLOCKED_CONCEPT_ARTS: u32 = 0x0015_7680;
const BE_REWARD_INT_GET_CONCEPT_ART_COUNT: u32 = 0x0015_72f0;
const BE_REWARD_INT_COUNT_UNLOCKED_TOYS: u32 = 0x0015_76e0;
const BE_REWARD_INT_GET_TOY_COUNT: u32 = 0x0015_7310;
const BE_REWARD_INT_UNLOCK_RIDER_ITEM: u32 = 0x0015_8618;

const BE_REWARD_INT_IS_REWARD_GRANTED: u32 = 0x0015_a2e0;
const BE_REWARD_INT_GRANT_REWARD: u32 = 0x0015_9cd0;
const BE_REWARD_INT_SET_GRANTED_BIT: u32 = 0x0015_a358;
const BE_REWARD_INT_ADD_NEW_REWARD: u32 = 0x0015_a628;
const BE_REWARD_INT_PICK_RANDOM_LOCKED_REWARD: u32 = 0x0015_7080;
const BE_REWARD_INT_UNLOCK_TRADING_CARD: u32 = 0x0015_80f8;
const BE_REWARD_INT_UNLOCK_POSTER: u32 = 0x0015_7fd0;
const BE_REWARD_INT_UNLOCK_TOY: u32 = 0x0015_8348;
const BE_REWARD_INT_UNLOCK_CONCEPT_ART: u32 = 0x0015_8220;
const BE_REWARD_INT_PICK_RANDOM_BOLT: u32 = 0x0015_6c70;
const BE_REWARD_INT_PICK_RANDOM_BOLT_FLAG800: u32 = 0x0015_6ee0;
const BE_REWARD_INT_GRANT_RIVAL_REWARDS: u32 = 0x0015_8f60;
const BE_REWARD_INT_IS_PEAK_FULLY_COMPLETED: u32 = 0x0015_77e0;
const BE_REWARD_INT_ARE_ALL_PEAKS_COMPLETE: u32 = 0x0015_78a0;
const BE_REWARD_INT_IS_PEAK_COMPLETE: u32 = 0x0015_7a78;
const BE_REWARD_INT_GET_MEDAL_REWARD_ID: u32 = 0x0015_9080;
const BE_REWARD_INT_IS_PEAK_GOAL_COMPLETE: u32 = 0x0015_7bf0;
const BE_REWARD_INT_GRANT_MEDAL_REWARD: u32 = 0x0015_9170;
const BE_BOLT_INT_UNLOCK_BOLT: u32 = 0x0014_b560;
const MESSAGE_CENTER_POST_PEAK_UNLOCK_MESSAGE: u32 = 0x001e_2428;
const MESSAGE_CENTER_POST_ONCE_3C: u32 = 0x001e_2518;
const MESSAGE_CENTER_POST_ONCE_38: u32 = 0x001e_2578;
const MESSAGE_CENTER_CHECK_PEAK_MESSAGES: u32 = 0x001e_38b8;

// --- Guest data, constants and field offsets. -------------------------------------------------

const PROFILE_LIB: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHAR_STRIDE: u32 = 0x0f88;
const REWARD_LOG: u32 = 0x004c_3ef0;
const POINTS_THRESHOLDS: u32 = 0x0045_b048;
const GRANT_SWITCH_TABLE: u32 = 0x0045_aa40;

const RECORD_AWARDS_RECEIVED: u32 = 0x0f28;
const RECORD_SONG_BITS: u32 = 0x0f70;

const GRANT_ENTRY: u32 = 0x0015_9cd0;
const GRANT_END: u32 = 0x0015_a2e0;

const GRANT_CASE_POST_38: u32 = 0x0015_9dd0;
const GRANT_CASE_POST_3C: u32 = 0x0015_9de0;
const GRANT_CASE_PEAK_0: u32 = 0x0015_9df0;
const GRANT_CASE_PEAK_1: u32 = 0x0015_9e04;
const GRANT_CASE_PEAK_2: u32 = 0x0015_9e18;
const GRANT_CASE_CARDS: u32 = 0x0015_9e2c;
const GRANT_CASE_TOYS: u32 = 0x0015_9f10;
const GRANT_CASE_VALUE_7: u32 = 0x0015_9ffc;
const GRANT_CASE_VALUE_10: u32 = 0x0015_a008;
const GRANT_CASE_VALUE_13: u32 = 0x0015_a014;
const GRANT_CASE_VALUE_16: u32 = 0x0015_a020;
const GRANT_CASE_BOLT_0: u32 = 0x0015_a02c;
const GRANT_CASE_BOLT_1: u32 = 0x0015_a048;
const GRANT_CASE_BOLT_2: u32 = 0x0015_a064;
const GRANT_CASE_BOLT_800: u32 = 0x0015_a080;

const CARD_LOOP_EVENT_HEAD: u32 = 0x0015_9e38;
const TOY_LOOP_EVENT_HEAD: u32 = 0x0015_9f68;
const PEAK_LOOP_EVENT_HEAD: u32 = 0x0015_a1bc;
const MEDAL_OUTER_EVENT_HEAD: u32 = 0x0015_a220;
const MEDAL_INNER_EVENT_HEAD: u32 = 0x0015_a228;

const RIDER_ITEMS_INTERFACE_KIND: u32 = 0x9;
const ECONOMY_INTERFACE_KIND: u32 = 0xb;
const SONG_UNLOCK_PRICE: u32 = 0x1388;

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
    sx(PROFILE_LIB
        .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(CHAR_STRIDE)))
}

// --- Trading card / concept art / toy unlocks. ------------------------------------------------

struct RewardUnlock {
    table: u32,
    bit_off: u32,
    count_fn: u32,
    get_fn: u32,
    rider_idx: u64,
}

const UNLOCK_TRADING_CARD: RewardUnlock = RewardUnlock {
    table: 0x18,
    bit_off: 0x0f36,
    count_fn: BE_REWARD_INT_COUNT_UNLOCKED_TRADING_CARDS,
    get_fn: BE_REWARD_INT_GET_TRADING_CARD_COUNT,
    rider_idx: 0x11,
};

const UNLOCK_CONCEPT_ART: RewardUnlock = RewardUnlock {
    table: 0x1c,
    bit_off: 0x0f45,
    count_fn: BE_REWARD_INT_COUNT_UNLOCKED_CONCEPT_ARTS,
    get_fn: BE_REWARD_INT_GET_CONCEPT_ART_COUNT,
    rider_idx: 0x16,
};

const UNLOCK_TOY: RewardUnlock = RewardUnlock {
    table: 0x20,
    bit_off: 0x0f53,
    count_fn: BE_REWARD_INT_COUNT_UNLOCKED_TOYS,
    get_fn: BE_REWARD_INT_GET_TOY_COUNT,
    rider_idx: 0x13,
};

/// The shared body of `BERewardInt_UnlockTradingCard`, `BERewardInt_UnlockConceptArt` and
/// `BERewardInt_UnlockToy`: set the bit, spend the scaled reward amount when `award` is nonzero,
/// and unlock the rider item when the unlocked count reaches the total. Returns the money word
/// `GetMoney` leaves in `v0`.
fn unlock_reward(
    c: &mut Cpu,
    spec: &RewardUnlock,
    this: u64,
    profile: u64,
    entry: u64,
    bit: u64,
    award: u64,
) -> R<u64> {
    let instance = call_full(c, BELIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let econ = call_full(
        c,
        BELIBRARY_GET_INTERFACE,
        [instance, ECONOMY_INTERFACE_KIND as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let record = sx((reward_record(profile, entry) as u32).wrapping_add(spec.bit_off));
    call_full(c, BE_REWARD_INT_SET_BIT, [this, bit, record, 0, 0, 0, 0, 0])?;

    if award != 0 {
        let rewards = call_full(
            c,
            BE_REWARD_INT_GET_REWARDS_FILE,
            [this, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let table = c.lw((rewards as u32).wrapping_add(spec.table)) as u32;
        let index_off = (bit as u32).wrapping_shl(4);
        let amount = c.lh(table.wrapping_add(index_off).wrapping_add(0xc)) as i16;
        let amount = if (amount as i64) <= 0 {
            sx(amount as i32 as u32)
        } else {
            sx((amount as i32).wrapping_mul(10) as u32)
        };
        call_full(
            c,
            BE_ECON_INT_SPEND_MONEY,
            [econ, profile, entry, amount, 0, 0, 0, 0],
        )?;
    }

    let count = call_full(c, spec.count_fn, [this, profile, entry, 0, 0, 0, 0, 0])?;
    let total = call_full(c, spec.get_fn, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if count == total {
        call_full(
            c,
            BE_REWARD_INT_UNLOCK_RIDER_ITEM,
            [this, profile, entry, spec.rider_idx, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        BE_ECON_INT_GET_MONEY,
        [econ, profile, entry, 0, 0, 0, 0, 0],
    )
}

/// `void BERewardInt_UnlockTradingCard(self, profile, c, bit, award)` (0x1580f8).
pub fn reward_unlock_trading_card(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    entry: u64,
    bit: u64,
    award: u64,
) -> R<u64> {
    unlock_reward(c, &UNLOCK_TRADING_CARD, this, profile, entry, bit, award)
}

/// `void BERewardInt_UnlockConceptArt(self, profile, c, bit, award)` (0x158220).
pub fn reward_unlock_concept_art(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    entry: u64,
    bit: u64,
    award: u64,
) -> R<u64> {
    unlock_reward(c, &UNLOCK_CONCEPT_ART, this, profile, entry, bit, award)
}

/// `void BERewardInt_UnlockToy(self, profile, c, bit, award)` (0x158348).
pub fn reward_unlock_toy(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    entry: u64,
    bit: u64,
    award: u64,
) -> R<u64> {
    unlock_reward(c, &UNLOCK_TOY, this, profile, entry, bit, award)
}

/// `void BERewardInt_UnlockSong(self, profile, c, bit, award)` (0x158558): set bit `bit` of the
/// 64-bit song word at the character record, spend 5000 when `award` is nonzero, and return the
/// money word `GetMoney` leaves in `v0`.
pub fn reward_unlock_song(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    entry: u64,
    bit: u64,
    award: u64,
) -> R<u64> {
    let instance = call_full(c, BELIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let econ = call_full(
        c,
        BELIBRARY_GET_INTERFACE,
        [instance, ECONOMY_INTERFACE_KIND as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let record = reward_record(profile, entry) as u32;
    let at = record.wrapping_add(RECORD_SONG_BITS);
    let word = c.ld(at);
    let mask = 1u64 << ((bit as u32) & 63);
    c.sd(at, word | mask);
    if award != 0 {
        call_full(
            c,
            BE_ECON_INT_SPEND_MONEY,
            [econ, profile, entry, SONG_UNLOCK_PRICE as u64, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        BE_ECON_INT_GET_MONEY,
        [econ, profile, entry, 0, 0, 0, 0, 0],
    )
}

// --- BERewardInt_GetPointsThreshold. ----------------------------------------------------------

/// `int BERewardInt_GetPointsThreshold(self, tier)` (0x1588b0): the word at
/// `0x0045b048 + tier * 4`, loaded as a sign-extended word.
pub fn be_reward_int_get_points_threshold(c: &mut Cpu, tier: u64) -> u32 {
    let at = POINTS_THRESHOLDS.wrapping_add((tier as u32).wrapping_shl(2));
    c.lw(at) as u32
}

// --- BERewardInt_GrantRewardForRider. ---------------------------------------------------------

/// `void BERewardInt_GrantRewardForRider(self, rider, bit)` (0x159c68): resolve the rider's
/// profile and character and call `GrantReward`. Returns the callee's whole `v0`.
pub fn reward_grant_reward_for_rider(c: &mut Cpu, this: u64, rider: u64, bit: u64) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BE_REWARD_INT_GRANT_REWARD,
        [this, profile, character, bit, 0, 0, 0, 0],
    )
}

// --- BERewardInt_GrantReward. ----------------------------------------------------------------

/// Bits 5, 8, 11, 14 (0x159e2c): up to four trading cards, one poster, the peak messages for bit
/// 11 and `GrantRivalRewards`. The picked values are kept in Rust locals; the old body stored
/// them in the stack array and reloaded their low sign-extended word for `AddNewReward`.
fn grant_card_bits(c: &mut Cpu, this: u64, profile: u64, character: u64, bit: u64) -> R<()> {
    let reward_log = REWARD_LOG as u64;
    let mut i = 0i64;
    while (sx(i as u32) as i64) < 4 {
        let pick = call_full(
            c,
            BE_REWARD_INT_PICK_RANDOM_LOCKED_REWARD,
            [this, profile, character, 4, 0, 0, 0, 0],
        )?;
        let found = (pick as i64) >= 0;
        if !found {
            break;
        }
        if back_edge_unwinds(c, CARD_LOOP_EVENT_HEAD) {
            return Err(Unwound);
        }
        call_full(
            c,
            BE_REWARD_INT_UNLOCK_TRADING_CARD,
            [this, profile, character, pick, 0, 0, 0, 0],
        )?;
        let stored = sx(pick as u32);
        call_full(
            c,
            BE_REWARD_INT_ADD_NEW_REWARD,
            [reward_log, bit, 4, stored, 0, 0, 0, 0],
        )?;
        i = sx(i as u32 + 1) as i64;
    }
    let poster = call_full(
        c,
        BE_REWARD_INT_PICK_RANDOM_LOCKED_REWARD,
        [this, profile, character, 3, 0, 0, 0, 0],
    )?;
    if (poster as i64) >= 0 {
        call_full(
            c,
            BE_REWARD_INT_UNLOCK_POSTER,
            [this, profile, character, poster, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            BE_REWARD_INT_ADD_NEW_REWARD,
            [reward_log, bit, 3, poster, 0, 0, 0, 0],
        )?;
    }
    if bit == 11 {
        call_full(
            c,
            MESSAGE_CENTER_CHECK_PEAK_MESSAGES,
            [profile, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        BE_REWARD_INT_GRANT_RIVAL_REWARDS,
        [this, profile, character, bit, 1, 0, 0, 0],
    )?;
    Ok(())
}

/// Bits 6, 9, 12, 15 (0x159f10): one toy, up to two concept art pieces, the peak messages for bit
/// 12 and `GrantRivalRewards`.
fn grant_toy_bits(c: &mut Cpu, this: u64, profile: u64, character: u64, bit: u64) -> R<()> {
    let reward_log = REWARD_LOG as u64;
    let toy = call_full(
        c,
        BE_REWARD_INT_PICK_RANDOM_LOCKED_REWARD,
        [this, profile, character, 7, 0, 0, 0, 0],
    )?;
    if (toy as i64) >= 0 {
        call_full(
            c,
            BE_REWARD_INT_UNLOCK_TOY,
            [this, profile, character, toy, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            BE_REWARD_INT_ADD_NEW_REWARD,
            [reward_log, bit, 7, toy, 0, 0, 0, 0],
        )?;
    }
    let mut i = 0i64;
    while (sx(i as u32) as i64) < 2 {
        let pick = call_full(
            c,
            BE_REWARD_INT_PICK_RANDOM_LOCKED_REWARD,
            [this, profile, character, 5, 0, 0, 0, 0],
        )?;
        let found = (pick as i64) >= 0;
        if !found {
            break;
        }
        if back_edge_unwinds(c, TOY_LOOP_EVENT_HEAD) {
            return Err(Unwound);
        }
        call_full(
            c,
            BE_REWARD_INT_UNLOCK_CONCEPT_ART,
            [this, profile, character, pick, 0, 0, 0, 0],
        )?;
        i = sx(i as u32 + 1) as i64;
        let stored = sx(pick as u32);
        call_full(
            c,
            BE_REWARD_INT_ADD_NEW_REWARD,
            [reward_log, bit, 5, stored, 0, 0, 0, 0],
        )?;
    }
    if bit == 12 {
        call_full(
            c,
            MESSAGE_CENTER_CHECK_PEAK_MESSAGES,
            [profile, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        BE_REWARD_INT_GRANT_RIVAL_REWARDS,
        [this, profile, character, bit, 2, 0, 0, 0],
    )?;
    Ok(())
}

/// `void BERewardInt_GrantReward(self, profile, character, bit)` (0x159cd0): grant one reward bit
/// to a character. Returns the old final `v0` (`0` on the normal medal-loop exit, the early
/// `IsRewardGranted` word when the bit is already granted).
pub fn be_reward_int_grant_reward(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    bit: u64,
) -> R<u64> {
    let record = reward_record(profile, character);
    let awards = sx((record as u32).wrapping_add(RECORD_AWARDS_RECEIVED));
    let reward_log = REWARD_LOG as u64;
    let mut cheat: u64 = 0;
    let mut item: u64 = u64::MAX;

    let skip_granted = sx((bit as u32).wrapping_sub(0x11)) < 3;
    if !skip_granted {
        let granted = call_full(
            c,
            BE_REWARD_INT_IS_REWARD_GRANTED,
            [this, profile, character, bit, 0, 0, 0, 0],
        )?;
        if granted != 0 {
            return Ok(granted);
        }
    }

    if bit < 0x20 {
        let entry = GRANT_SWITCH_TABLE.wrapping_add((bit as u32).wrapping_shl(2));
        let target = c.lw(entry) as u32;
        match target {
            GRANT_CASE_POST_38 => {
                call_full(c, MESSAGE_CENTER_POST_ONCE_38, [0; 8])?;
                cheat = 0x1d;
            }
            GRANT_CASE_POST_3C => {
                call_full(c, MESSAGE_CENTER_POST_ONCE_3C, [0; 8])?;
                cheat = 0x18;
            }
            GRANT_CASE_PEAK_0 => {
                call_full(
                    c,
                    MESSAGE_CENTER_POST_PEAK_UNLOCK_MESSAGE,
                    [0, 0, 0, 0, 0, 0, 0, 0],
                )?;
                cheat = 0x12;
            }
            GRANT_CASE_PEAK_1 => {
                call_full(
                    c,
                    MESSAGE_CENTER_POST_PEAK_UNLOCK_MESSAGE,
                    [1, 0, 0, 0, 0, 0, 0, 0],
                )?;
                cheat = 0x19;
            }
            GRANT_CASE_PEAK_2 => {
                call_full(
                    c,
                    MESSAGE_CENTER_POST_PEAK_UNLOCK_MESSAGE,
                    [2, 0, 0, 0, 0, 0, 0, 0],
                )?;
                cheat = 0x1a;
            }
            GRANT_CASE_CARDS => grant_card_bits(c, this, profile, character, bit)?,
            GRANT_CASE_TOYS => grant_toy_bits(c, this, profile, character, bit)?,
            GRANT_CASE_VALUE_7 => cheat = 0x1b,
            GRANT_CASE_VALUE_10 => cheat = 0x17,
            GRANT_CASE_VALUE_13 => cheat = 0x1c,
            GRANT_CASE_VALUE_16 => cheat = 0x15,
            GRANT_CASE_BOLT_0 | GRANT_CASE_BOLT_1 | GRANT_CASE_BOLT_2 => {
                let kind = match target {
                    GRANT_CASE_BOLT_0 => 0u64,
                    GRANT_CASE_BOLT_1 => 1,
                    _ => 2,
                };
                let pick = call_full(
                    c,
                    BE_REWARD_INT_PICK_RANDOM_BOLT,
                    [this, profile, character, kind, 0, 0, 0, 0],
                )?;
                item = sx(pick as u32);
            }
            GRANT_CASE_BOLT_800 => {
                let pick = call_full(
                    c,
                    BE_REWARD_INT_PICK_RANDOM_BOLT_FLAG800,
                    [this, profile, character, 0, 0, 0, 0, 0],
                )?;
                item = sx(pick as u32);
            }
            _ => {
                c.jump_out(target, GRANT_ENTRY, GRANT_END);
                return Ok(0);
            }
        }
    }

    call_full(
        c,
        BE_REWARD_INT_SET_GRANTED_BIT,
        [this, bit, awards, 0, 0, 0, 0, 0],
    )?;
    if cheat != 0 {
        call_full(
            c,
            BE_REWARD_INT_ADD_NEW_REWARD,
            [reward_log, bit, 8, cheat, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            BE_REWARD_INT_UNLOCK_RIDER_ITEM,
            [this, profile, character, cheat, 0, 0, 0, 0],
        )?;
    }
    if item != u64::MAX {
        let library = call_full(c, BELIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let stats = call_full(
            c,
            BELIBRARY_GET_INTERFACE,
            [library, RIDER_ITEMS_INTERFACE_KIND as u64, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            BE_REWARD_INT_ADD_NEW_REWARD,
            [reward_log, bit, 9, item, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            BE_BOLT_INT_UNLOCK_BOLT,
            [stats, profile, character, item, 0, 0, 0, 0],
        )?;
    }

    let fully = call_full(
        c,
        BE_REWARD_INT_IS_PEAK_FULLY_COMPLETED,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    if fully != 0 {
        let granted = call_full(
            c,
            BE_REWARD_INT_IS_REWARD_GRANTED,
            [this, profile, character, 0, 0, 0, 0, 0],
        )?;
        if granted == 0 {
            call_full(
                c,
                BE_REWARD_INT_GRANT_REWARD,
                [this, profile, character, 0, 0, 0, 0, 0],
            )?;
        }
    }

    let all_peaks = call_full(
        c,
        BE_REWARD_INT_ARE_ALL_PEAKS_COMPLETE,
        [this, profile, character, 0, 0, 0, 0, 0],
    )?;
    if all_peaks != 0 {
        let granted = call_full(
            c,
            BE_REWARD_INT_IS_REWARD_GRANTED,
            [this, profile, character, 1, 0, 0, 0, 0],
        )?;
        if granted == 0 {
            call_full(
                c,
                BE_REWARD_INT_GRANT_REWARD,
                [this, profile, character, 1, 0, 0, 0, 0],
            )?;
        }
    }

    let mut i = 0i64;
    loop {
        let complete = call_full(
            c,
            BE_REWARD_INT_IS_PEAK_COMPLETE,
            [this, profile, character, sx(i as u32), 0, 0, 0, 0],
        )?;
        if complete != 0 {
            let bit_i = sx((i as u32).wrapping_add(2));
            let granted = call_full(
                c,
                BE_REWARD_INT_IS_REWARD_GRANTED,
                [this, profile, character, bit_i, 0, 0, 0, 0],
            )?;
            if granted == 0 {
                call_full(
                    c,
                    BE_REWARD_INT_GRANT_REWARD,
                    [this, profile, character, bit_i, 0, 0, 0, 0],
                )?;
            }
        }
        i = sx(i as u32 + 1) as i64;
        if !(i < 3) {
            break;
        }
        if back_edge_unwinds(c, PEAK_LOOP_EVENT_HEAD) {
            return Err(Unwound);
        }
    }

    let mut kind = 0i64;
    let mut tier = 0i64;
    loop {
        let next_kind = sx((kind as u32).wrapping_add(1)) as i64;
        loop {
            let kind_arg = sx(kind as u32);
            let tier_arg = sx(tier as u32);
            let reward_id = call_full(
                c,
                BE_REWARD_INT_GET_MEDAL_REWARD_ID,
                [this, profile, character, kind_arg, tier_arg, 0, 0, 0],
            )?;
            let goal = call_full(
                c,
                BE_REWARD_INT_IS_PEAK_GOAL_COMPLETE,
                [this, profile, character, kind_arg, tier_arg, 0, 0, 0],
            )?;
            if goal != 0 {
                let granted = call_full(
                    c,
                    BE_REWARD_INT_IS_REWARD_GRANTED,
                    [this, profile, character, reward_id, 0, 0, 0, 0],
                )?;
                if granted == 0 {
                    call_full(
                        c,
                        BE_REWARD_INT_GRANT_MEDAL_REWARD,
                        [this, profile, character, kind_arg, tier_arg, 0, 0, 0],
                    )?;
                }
            }
            tier = sx(tier as u32 + 1) as i64;
            if !(tier < 4) {
                break;
            }
            if back_edge_unwinds(c, MEDAL_INNER_EVENT_HEAD) {
                return Err(Unwound);
            }
        }
        kind = next_kind;
        let more = kind < 3;
        tier = 0;
        if !more {
            break;
        }
        if back_edge_unwinds(c, MEDAL_OUTER_EVENT_HEAD) {
            return Err(Unwound);
        }
    }
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_reward_unlock_trading_card(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reward_unlock_trading_card(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_reward_unlock_concept_art(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reward_unlock_concept_art(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_reward_unlock_toy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reward_unlock_toy(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_reward_unlock_song(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reward_unlock_song(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_be_reward_int_get_points_threshold(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_reward_int_get_points_threshold(c, arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_reward_grant_reward_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reward_grant_reward_for_rider(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_be_reward_int_grant_reward(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_grant_reward(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_80f8,
        a_reward_unlock_trading_card,
        "BERewardInt_UnlockTradingCard",
    ),
    (
        0x0015_8220,
        a_reward_unlock_concept_art,
        "BERewardInt_UnlockConceptArt",
    ),
    (0x0015_8348, a_reward_unlock_toy, "BERewardInt_UnlockToy"),
    (0x0015_8558, a_reward_unlock_song, "BERewardInt_UnlockSong"),
    (
        0x0015_88b0,
        a_be_reward_int_get_points_threshold,
        "BERewardInt_GetPointsThreshold",
    ),
    (
        0x0015_9c68,
        a_reward_grant_reward_for_rider,
        "BERewardInt_GrantRewardForRider",
    ),
    (
        0x0015_9cd0,
        a_be_reward_int_grant_reward,
        "BERewardInt_GrantReward",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintreward_4`).
    const GATE: u32 = DATA + 0x31a0;
    const MAGIC: u32 = 0x5e23_001b;

    /// Private fixture range: DATA + 0xd8_0000 .. DATA + 0xdc_0000.
    const F: u32 = DATA + 0xd8_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_CALLS: u32 = CFG + 0x00;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_SALT: u32 = CFG + 0x08;
    const CFG_INSTANCE: u32 = CFG + 0x10;
    const CFG_IFACE: u32 = CFG + 0x18;
    const CFG_REWARDS_BASE: u32 = CFG + 0x20;
    const CFG_COUNT: u32 = CFG + 0x28;
    const CFG_TOTAL: u32 = CFG + 0x30;
    const CFG_MONEY: u32 = CFG + 0x38;
    const CFG_GRANT_RESULT: u32 = CFG + 0x40;
    const CFG_PROFILE: u32 = CFG + 0x48;
    const CFG_CHARACTER: u32 = CFG + 0x50;
    const CFG_CARD_COUNT: u32 = CFG + 0x58;
    const CFG_CONCEPT_COUNT: u32 = CFG + 0x5c;
    const CFG_TOY_PRESENT: u32 = CFG + 0x60;
    const CFG_POSTER_PRESENT: u32 = CFG + 0x64;
    const CFG_BOLT_MODE: u32 = CFG + 0x68;
    const CFG_BOLT800_MODE: u32 = CFG + 0x6c;
    const CFG_EARLY_GRANT: u32 = CFG + 0x70;
    const CFG_FULLY: u32 = CFG + 0x78;
    const CFG_ALL_PEAKS: u32 = CFG + 0x7c;
    const CFG_PEAK_MASK: u32 = CFG + 0x80;
    const CFG_GOAL_MASK: u32 = CFG + 0x84;
    const CFG_GRANTED_CALLS: u32 = CFG + 0x88;
    const CFG_PICK4_CALLS: u32 = CFG + 0x8c;
    const CFG_PICK5_CALLS: u32 = CFG + 0x90;

    const JOURNAL_RIDER_T0: u32 = CFG + 0x100;
    const JOURNAL_RIVAL_T0: u32 = CFG + 0x108;
    const JOURNAL_BOLT_T0: u32 = CFG + 0x110;
    const JOURNAL_UNLOCK_T0: u32 = CFG + 0x118;
    const JOURNAL_GOAL_T0: u32 = CFG + 0x120;
    const JOURNAL_MEDAL_T0: u32 = CFG + 0x128;
    const JOURNAL_ID_T0: u32 = CFG + 0x130;

    const NEVER: u32 = 0xffff_ffff;

    const REWARDS_BASE: u32 = F + 0x2000;
    const RECORD_TABLE: u32 = F + 0x3000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_cfg64(c: &mut Cpu, a: u32, v: u64) {
        put64(c, a, v);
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

    fn finish(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn journal_t0(c: &mut Cpu, addr: u32) {
        c.bus.write64(addr, c.g[T0][0]);
    }

    macro_rules! fake_callee {
        ($name:ident, $shard:ident, $ov:ident, $gen:ident, |$c:ident, $n:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let $n = $c.bus.read32(CFG_CALLS);
                $c.bus.write32(CFG_CALLS, $n.wrapping_add(1));
                if $n == $c.bus.read32(CFG_UNWIND) {
                    $c.pc = 0xdead_0000 | ($n << 4);
                    return;
                }
                $body
            }
        };
    }

    fake_callee!(
        fake_get_instance,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_INSTANCE);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_get_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_IFACE);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_set_bit,
        s01,
        OVERRIDE_001573F0,
        f_001573f0__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_get_rewards_file,
        s01,
        OVERRIDE_0015A478,
        f_0015a478__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_REWARDS_BASE);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_spend_money,
        s01,
        OVERRIDE_00150B48,
        f_00150b48__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_get_money,
        s01,
        OVERRIDE_00150928,
        f_00150928__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_MONEY);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_count_unlocked_trading_cards,
        s01,
        OVERRIDE_00157620,
        f_00157620__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_COUNT);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_count_unlocked_concept_arts,
        s01,
        OVERRIDE_00157680,
        f_00157680__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_COUNT);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_count_unlocked_toys,
        s01,
        OVERRIDE_001576E0,
        f_001576e0__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_COUNT);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_get_trading_card_count,
        s01,
        OVERRIDE_001572D0,
        f_001572d0__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_TOTAL);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_get_concept_art_count,
        s01,
        OVERRIDE_001572F0,
        f_001572f0__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_TOTAL);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_get_toy_count,
        s01,
        OVERRIDE_00157310,
        f_00157310__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_TOTAL);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_unlock_rider_item,
        s01,
        OVERRIDE_00158618,
        f_00158618__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_RIDER_T0);
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_get_rider_profile,
        s01,
        OVERRIDE_0014A0E0,
        f_0014a0e0__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_PROFILE);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_get_rider_character,
        s01,
        OVERRIDE_0014A080,
        f_0014a080__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_CHARACTER);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_grant_reward,
        s01,
        OVERRIDE_00159CD0,
        f_00159cd0__generated,
        |c, _n| {
            let __v = cfg64(c, CFG_GRANT_RESULT);
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_post_once_38,
        s04,
        OVERRIDE_001E2578,
        f_001e2578__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_post_once_3c,
        s04,
        OVERRIDE_001E2518,
        f_001e2518__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_post_peak_unlock,
        s04,
        OVERRIDE_001E2428,
        f_001e2428__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_check_peak_messages,
        s04,
        OVERRIDE_001E38B8,
        f_001e38b8__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_pick_locked_reward,
        s01,
        OVERRIDE_00157080,
        f_00157080__generated,
        |c, _n| {
            let kind = c.g[A3][0] as u32;
            let salt = cfg64(c, CFG_SALT);
            let v = match kind {
                4 => {
                    let k = c.bus.read32(CFG_PICK4_CALLS);
                    c.bus.write32(CFG_PICK4_CALLS, k.wrapping_add(1));
                    if k < c.bus.read32(CFG_CARD_COUNT) {
                        0x0000_0002_0000_0000u64 | ((fakes::mix(salt ^ k as u64) as u32) | 1) as u64
                    } else if k % 2 == 0 {
                        u64::MAX
                    } else {
                        0xffff_ffff_8000_0001
                    }
                }
                5 => {
                    let k = c.bus.read32(CFG_PICK5_CALLS);
                    c.bus.write32(CFG_PICK5_CALLS, k.wrapping_add(1));
                    if k < c.bus.read32(CFG_CONCEPT_COUNT) {
                        0x0000_0001_0000_0000u64
                            | ((fakes::mix(salt ^ 0x55 ^ k as u64) as u32) | 1) as u64
                    } else {
                        u64::MAX
                    }
                }
                7 => {
                    if c.bus.read32(CFG_TOY_PRESENT) != 0 {
                        0x0000_0001_0000_0000u64 | ((fakes::mix(salt ^ 0x77) as u32) | 1) as u64
                    } else {
                        u64::MAX
                    }
                }
                3 => {
                    if c.bus.read32(CFG_POSTER_PRESENT) != 0 {
                        0x0000_0002_0000_0000u64 | ((fakes::mix(salt ^ 0x33) as u32) | 1) as u64
                    } else {
                        0xffff_ffff_8000_0001
                    }
                }
                _ => 0,
            };
            finish(c, v);
        }
    );

    fake_callee!(
        fake_unlock_trading_card,
        s01,
        OVERRIDE_001580F8,
        f_001580f8__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_UNLOCK_T0);
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_unlock_poster,
        s01,
        OVERRIDE_00157FD0,
        f_00157fd0__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_UNLOCK_T0);
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_unlock_toy,
        s01,
        OVERRIDE_00158348,
        f_00158348__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_UNLOCK_T0);
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_unlock_concept_art,
        s01,
        OVERRIDE_00158220,
        f_00158220__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_UNLOCK_T0);
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_add_new_reward,
        s01,
        OVERRIDE_0015A628,
        f_0015a628__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_grant_rival_rewards,
        s01,
        OVERRIDE_00158F60,
        f_00158f60__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_RIVAL_T0);
            finish(c, 0);
        }
    );

    fn bolt_pick_value(mode: u32, salt: u64, low_extra: u32) -> u64 {
        let low = 0x100u32
            .wrapping_add((salt as u32) & 0xff)
            .wrapping_add(low_extra);
        match mode {
            0 => u64::MAX,
            1 => 0xdead_beef_ffff_ffff,
            2 => 0x0000_0005_0000_0000 | low as u64,
            3 => 0x1111_2222_8000_0000 | low as u64,
            _ => 0,
        }
    }

    fake_callee!(
        fake_pick_random_bolt,
        s01,
        OVERRIDE_00156C70,
        f_00156c70__generated,
        |c, _n| {
            let mode = c.bus.read32(CFG_BOLT_MODE);
            let kind = c.g[A3][0] as u32;
            let salt = cfg64(c, CFG_SALT);
            finish(c, bolt_pick_value(mode, salt, kind));
        }
    );

    fake_callee!(
        fake_pick_random_bolt_flag800,
        s01,
        OVERRIDE_00156EE0,
        f_00156ee0__generated,
        |c, _n| {
            let mode = c.bus.read32(CFG_BOLT800_MODE);
            let salt = cfg64(c, CFG_SALT);
            finish(c, bolt_pick_value(mode, salt, 0x40));
        }
    );

    fake_callee!(
        fake_set_granted_bit,
        s01,
        OVERRIDE_0015A358,
        f_0015a358__generated,
        |c, _n| {
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_unlock_bolt,
        s01,
        OVERRIDE_0014B560,
        f_0014b560__generated,
        |c, _n| {
            journal_t0(c, JOURNAL_BOLT_T0);
            finish(c, 0);
        }
    );

    fake_callee!(
        fake_is_peak_fully_completed,
        s01,
        OVERRIDE_001577E0,
        f_001577e0__generated,
        |c, _n| {
            let __v = c.bus.read32(CFG_FULLY) as u64;
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_are_all_peaks_complete,
        s01,
        OVERRIDE_001578A0,
        f_001578a0__generated,
        |c, _n| {
            let __v = c.bus.read32(CFG_ALL_PEAKS) as u64;
            finish(c, __v);
        }
    );

    fake_callee!(
        fake_is_peak_complete,
        s01,
        OVERRIDE_00157A78,
        f_00157a78__generated,
        |c, _n| {
            let i = (c.g[A3][0] as u32).min(2);
            let mask = c.bus.read32(CFG_PEAK_MASK);
            finish(c, ((mask >> i) & 1) as u64);
        }
    );

    fake_callee!(
        fake_is_reward_granted,
        s01,
        OVERRIDE_0015A2E0,
        f_0015a2e0__generated,
        |c, _n| {
            let idx = c.bus.read32(CFG_GRANTED_CALLS);
            c.bus.write32(CFG_GRANTED_CALLS, idx.wrapping_add(1));
            let bit = c.g[A3][0];
            let v = if idx == 0 {
                cfg64(c, CFG_EARLY_GRANT)
            } else {
                let h = fakes::mix(cfg64(c, CFG_SALT) ^ bit ^ ((idx as u64) << 17));
                h & 1
            };
            finish(c, v);
        }
    );

    fake_callee!(
        fake_get_medal_reward_id,
        s01,
        OVERRIDE_00159080,
        f_00159080__generated,
        |c, _n| {
            let kind = c.g[A3][0] as u32;
            let tier = c.g[T0][0];
            c.bus.write64(JOURNAL_ID_T0, tier);
            let low = 0x100u32
                .wrapping_add(kind.wrapping_mul(4))
                .wrapping_add(tier as u32);
            finish(c, 0x0000_0123_0000_0000u64 | low as u64);
        }
    );

    fake_callee!(
        fake_is_peak_goal_complete,
        s01,
        OVERRIDE_00157BF0,
        f_00157bf0__generated,
        |c, _n| {
            let kind = (c.g[A3][0] as u32).min(2);
            let tier = c.g[T0][0];
            c.bus.write64(JOURNAL_GOAL_T0, tier);
            let mask = c.bus.read32(CFG_GOAL_MASK);
            let bit = kind.wrapping_mul(4).wrapping_add(tier as u32);
            finish(c, ((mask >> (bit & 31)) & 1) as u64);
        }
    );

    fake_callee!(
        fake_grant_medal_reward,
        s01,
        OVERRIDE_00159170,
        f_00159170__generated,
        |c, _n| {
            c.bus.write64(JOURNAL_MEDAL_T0, c.g[T0][0]);
            let __v = cfg64(c, CFG_GRANT_RESULT);
            finish(c, __v);
        }
    );

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_instance,
                prev_cell(fake_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001573F0),
                fake_set_bit,
                prev_cell(fake_set_bit),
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157620),
                fake_count_unlocked_trading_cards,
                prev_cell(fake_count_unlocked_trading_cards),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157680),
                fake_count_unlocked_concept_arts,
                prev_cell(fake_count_unlocked_concept_arts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001576E0),
                fake_count_unlocked_toys,
                prev_cell(fake_count_unlocked_toys),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001572D0),
                fake_get_trading_card_count,
                prev_cell(fake_get_trading_card_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001572F0),
                fake_get_concept_art_count,
                prev_cell(fake_get_concept_art_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157310),
                fake_get_toy_count,
                prev_cell(fake_get_toy_count),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158618),
                fake_unlock_rider_item,
                prev_cell(fake_unlock_rider_item),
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159CD0),
                fake_grant_reward,
                prev_cell(fake_grant_reward),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E2578),
                fake_post_once_38,
                prev_cell(fake_post_once_38),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E2518),
                fake_post_once_3c,
                prev_cell(fake_post_once_3c),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E2428),
                fake_post_peak_unlock,
                prev_cell(fake_post_peak_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E38B8),
                fake_check_peak_messages,
                prev_cell(fake_check_peak_messages),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157080),
                fake_pick_locked_reward,
                prev_cell(fake_pick_locked_reward),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001580F8),
                fake_unlock_trading_card,
                prev_cell(fake_unlock_trading_card),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157FD0),
                fake_unlock_poster,
                prev_cell(fake_unlock_poster),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158348),
                fake_unlock_toy,
                prev_cell(fake_unlock_toy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158220),
                fake_unlock_concept_art,
                prev_cell(fake_unlock_concept_art),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A628),
                fake_add_new_reward,
                prev_cell(fake_add_new_reward),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00158F60),
                fake_grant_rival_rewards,
                prev_cell(fake_grant_rival_rewards),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156C70),
                fake_pick_random_bolt,
                prev_cell(fake_pick_random_bolt),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00156EE0),
                fake_pick_random_bolt_flag800,
                prev_cell(fake_pick_random_bolt_flag800),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A358),
                fake_set_granted_bit,
                prev_cell(fake_set_granted_bit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014B560),
                fake_unlock_bolt,
                prev_cell(fake_unlock_bolt),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001577E0),
                fake_is_peak_fully_completed,
                prev_cell(fake_is_peak_fully_completed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001578A0),
                fake_are_all_peaks_complete,
                prev_cell(fake_are_all_peaks_complete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00157A78),
                fake_is_peak_complete,
                prev_cell(fake_is_peak_complete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015A2E0),
                fake_is_reward_granted,
                prev_cell(fake_is_reward_granted),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00159080),
                fake_get_medal_reward_id,
                prev_cell(fake_get_medal_reward_id),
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
        put32(c, CFG_UNWIND, NEVER);
        put32(c, GATE, MAGIC);
        install_fakes();
        r
    }

    macro_rules! pair_result {
        ($old:ident, $new:ident, $oldf:expr, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    fn setup_unlock(c: &mut Cpu, seed: u32, entry: u32, table: u32) {
        let mut r = prepare(c, seed, entry);
        let base = REWARDS_BASE;
        put32(c, base + table, RECORD_TABLE);
        for k in 0..16u32 {
            let amount: i16 = match k % 3 {
                0 => 0,
                1 => -3,
                _ => 7 + k as i16,
            };
            c.bus.write16(RECORD_TABLE + 16 * k + 0xc, amount as u16);
        }
        put_cfg64(c, CFG_INSTANCE, high_bits(&mut r, seed) | 0x5000_0001);
        put_cfg64(c, CFG_IFACE, high_bits(&mut r, seed / 2) | 0x6000_0002);
        put_cfg64(
            c,
            CFG_REWARDS_BASE,
            high_bits(&mut r, seed / 3) | base as u64,
        );
        let count = full64(&mut r);
        let total = match (seed / 3) % 3 {
            0 => count,
            1 => count ^ (1u64 << 32),
            _ => count.wrapping_add(1),
        };
        put_cfg64(c, CFG_COUNT, count);
        put_cfg64(c, CFG_TOTAL, total);
        put_cfg64(c, CFG_MONEY, full64(&mut r));
        if seed % 19 == 18 {
            put32(c, CFG_UNWIND, ((seed / 19) % 6) as u32);
        }
        let low_bit = ((seed / 2) % 16) as u64;
        c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x5000) as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 3) | (1 + seed % 3) as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 5) | (1 + (seed / 3) % 4) as u64;
        c.g[A3][0] = high_bits(&mut r, seed / 7) | low_bit;
        c.g[T0][0] = if seed % 2 == 0 {
            0
        } else if (seed / 2) % 2 == 0 {
            1
        } else {
            0x0000_0001_0000_0000
        };
    }

    // --- BERewardInt_UnlockTradingCard. -------------------------------------------------------
    // Branches reached: award = 0 (skip GetRewardsFile/SpendMoney), award nonzero with
    // high-word-only nonzero, reward amount <= 0 and > 0 (scaled by 10), count == total (whole),
    // count != total (low differs and high-only differs), rider-item unlock with t0 = 0,
    // whole `self`/`profile`/`entry`/`bit`/`econ` lanes, unwind at each early call index.
    // Not reached: event back-edge delivery (60 Hz fixture never makes an event due).

    pair_result!(
        old_unlock_trading_card,
        new_unlock_trading_card,
        ssx3_ee::s01::f_001580f8__generated,
        a_reward_unlock_trading_card
    );

    #[test]
    fn reward_unlock_trading_card_boundary() {
        fakes::boundary(
            old_unlock_trading_card,
            new_unlock_trading_card,
            128,
            &|c, seed| setup_unlock(c, seed, 0x0015_80f8, 0x18),
        );
    }

    // --- BERewardInt_UnlockConceptArt. --------------------------------------------------------
    // Branches reached: same shape with table 0x1c, bit offset 0xf45, concept-art count/get
    // targets and rider index 0x16; all award/count/amount/whole-lane branches and unwinds.

    pair_result!(
        old_unlock_concept_art,
        new_unlock_concept_art,
        ssx3_ee::s01::f_00158220__generated,
        a_reward_unlock_concept_art
    );

    #[test]
    fn reward_unlock_concept_art_boundary() {
        fakes::boundary(
            old_unlock_concept_art,
            new_unlock_concept_art,
            128,
            &|c, seed| setup_unlock(c, seed, 0x0015_8220, 0x1c),
        );
    }

    // --- BERewardInt_UnlockToy. ---------------------------------------------------------------
    // Branches reached: same shape with table 0x20, bit offset 0xf53, toy count/get targets and
    // rider index 0x13; all award/count/amount/whole-lane branches and unwinds.

    pair_result!(
        old_unlock_toy,
        new_unlock_toy,
        ssx3_ee::s01::f_00158348__generated,
        a_reward_unlock_toy
    );

    #[test]
    fn reward_unlock_toy_boundary() {
        fakes::boundary(old_unlock_toy, new_unlock_toy, 128, &|c, seed| {
            setup_unlock(c, seed, 0x0015_8348, 0x20)
        });
    }

    // --- BERewardInt_UnlockSong. --------------------------------------------------------------
    // Branches reached: award = 0 and nonzero (including high-word-only), bit indices 0..69
    // (shift masked to 0..63), existing 64-bit song word read/OR/write, whole econ/profile/entry
    // lanes, unwind at each call. The song word is written into the real profile-library record
    // at 0x4a6ca8 (cleared in the fresh test RAM). Not reached: event delivery (none in loops).

    pair_result!(
        old_unlock_song,
        new_unlock_song,
        ssx3_ee::s01::f_00158558__generated,
        a_reward_unlock_song
    );

    #[test]
    fn reward_unlock_song_boundary() {
        fakes::boundary(old_unlock_song, new_unlock_song, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_8558);
            put_cfg64(c, CFG_INSTANCE, high_bits(&mut r, seed) | 0x5000_0001);
            put_cfg64(c, CFG_IFACE, high_bits(&mut r, seed / 2) | 0x6000_0002);
            put_cfg64(c, CFG_MONEY, full64(&mut r));
            if seed % 19 == 18 {
                put32(c, CFG_UNWIND, ((seed / 19) % 5) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x5000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | (seed % 4) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | ((seed / 4) % 4) as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 7) | ((seed as u64 * 7) % 70);
            c.g[T0][0] = if seed % 2 == 0 {
                0
            } else if (seed / 2) % 2 == 0 {
                1
            } else {
                0x0000_0001_0000_0000
            };
        });
    }

    // --- BERewardInt_GetPointsThreshold. ------------------------------------------------------
    // Leaf: no branches, no guest calls; the threshold table is the real game image loaded by
    // elf_image, tier values 0..63 with varied high halves (only the low word selects the
    // entry); the loaded word is compared through RESULT.

    pair_result!(
        old_points_threshold,
        new_points_threshold,
        ssx3_ee::s01::f_001588b0__generated,
        a_be_reward_int_get_points_threshold
    );

    #[test]
    fn be_reward_int_get_points_threshold_boundary() {
        fakes::boundary_mapped(
            old_points_threshold,
            new_points_threshold,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_88b0);
                elf_image(c);
                put32(c, GATE, MAGIC);
                c.g[A1][0] = high_bits(&mut r, seed) | (seed % 64) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BERewardInt_GrantRewardForRider. -----------------------------------------------------
    // Branches reached: straight-line calls to GetRiderProfile (rider), GetRiderCharacter
    // (rider), GrantReward (self, whole profile, whole character, whole bit); unwind at each of
    // the three calls; the last call's whole v0 is compared through RESULT.

    pair_result!(
        old_grant_for_rider,
        new_grant_for_rider,
        ssx3_ee::s01::f_00159c68__generated,
        a_reward_grant_reward_for_rider
    );

    #[test]
    fn reward_grant_reward_for_rider_boundary() {
        fakes::boundary(old_grant_for_rider, new_grant_for_rider, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_9c68);
            put_cfg64(c, CFG_PROFILE, full64(&mut r));
            put_cfg64(c, CFG_CHARACTER, full64(&mut r));
            put_cfg64(c, CFG_GRANT_RESULT, full64(&mut r));
            if seed % 11 == 10 {
                put32(c, CFG_UNWIND, ((seed / 11) % 3) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x5000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | (1 + seed % 5) as u64;
            c.g[A2][0] = full64(&mut r);
        });
    }

    // --- BERewardInt_GrantReward. -------------------------------------------------------------
    // Branches reached: bit 17..=19 skips the granted check; bit < 0x20 dispatch through the
    // real switch table for all 32 entries; bit >= 0x20 (and high-word-only bit values) skips
    // the table; initial IsRewardGranted returns 0 and nonzero (including high-word-only) for
    // the early return; all 5 message/value arms (0..4, 7, 10, 13, 16); card loop with 0..4
    // found picks then poster present/absent (whole and low-word sign-extended picks), bit 11
    // peak messages, rival rewards t0 = 1; toy present/absent, concept loop with 0..2 found
    // picks, bit 12 peak messages, rival rewards t0 = 2; bolt picks 17..=19 kinds 0/1/2 with
    // absent (-1 whole and low -1 with high bits), positive-high-truncated, negative-low
    // sign-extended and 0 items; flag800 picks 20..=31 with the same item modes; item tail with
    // GetInstance/GetInterface(9), AddNewReward(9) and UnlockBolt t0 = 0; cheat tail
    // AddNewReward(8) and UnlockRiderItem t0 = 0; IsPeakFullyCompleted both ways with
    // IsRewardGranted 0/nonzero and recursive GrantReward(0); AreAllPeaksComplete both ways with
    // bit 1 and recursive GrantReward(1); IsPeakComplete for each i both ways with bit i+2 and
    // recursive GrantReward(i+2); all 3 kinds x 4 tiers with IsPeakGoalComplete both ways,
    // whole noncanonical GetMedalRewardId forwarded to IsRewardGranted, and GrantMedalReward t0 =
    // tier; unwind at each of the early call indices; normal exit v0 = 0 and early-return v0
    // compared through RESULT. Not reached: the unknown switch-table target jump_out path (the
    // real table has 32 valid entries) and event back-edge delivery (the 60 Hz fixture never
    // makes an event due).

    pair_result!(
        old_grant_reward,
        new_grant_reward,
        ssx3_ee::s01::f_00159cd0__generated,
        a_be_reward_int_grant_reward
    );

    #[test]
    fn be_reward_int_grant_reward_boundary() {
        fakes::boundary(old_grant_reward, new_grant_reward, 360, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_9cd0);
            elf_image(c);
            put32(c, GATE, MAGIC);
            let salt = fakes::mix((seed as u64) ^ 0x159cd0);
            put_cfg64(c, CFG_SALT, salt);
            put_cfg64(c, CFG_INSTANCE, high_bits(&mut r, seed) | 0x5000_0001);
            put_cfg64(c, CFG_IFACE, high_bits(&mut r, seed / 2) | 0x6000_0002);
            put_cfg64(c, CFG_GRANT_RESULT, full64(&mut r));
            put32(c, CFG_FULLY, (seed & 1) as u32);
            put32(c, CFG_ALL_PEAKS, ((seed >> 1) & 1) as u32);
            put32(c, CFG_PEAK_MASK, (salt >> 8) as u32 & 7);
            put32(c, CFG_GOAL_MASK, (salt >> 16) as u32 & 0xfff);
            put32(c, CFG_CARD_COUNT, ((seed / 5) % 5) as u32);
            put32(c, CFG_CONCEPT_COUNT, ((seed / 7) % 3) as u32);
            put32(c, CFG_TOY_PRESENT, ((seed / 11) & 1) as u32);
            put32(c, CFG_POSTER_PRESENT, ((seed / 13) & 1) as u32);
            put32(c, CFG_BOLT_MODE, ((seed / 3) % 5) as u32);
            put32(c, CFG_BOLT800_MODE, ((seed / 4) % 5) as u32);
            if seed % 17 == 16 {
                put32(c, CFG_UNWIND, ((seed / 17) % 10) as u32);
            }
            let bit: u64 = match seed % 6 {
                0 => ((seed / 6) % 32) as u64,
                1 => (17 + (seed / 6) % 3) as u64,
                2 => (32 + (seed / 6) % 8) as u64,
                3 => 0x0000_0001_0000_0000u64 | ((seed / 6) % 32) as u64,
                4 => ((seed / 6) % 32) as u64,
                _ => (20 + (seed / 6) % 12) as u64,
            };
            let skips_granted = sx((bit as u32).wrapping_sub(0x11)) < 3;
            let early = (seed % 11 == 4) && !skips_granted;
            put_cfg64(
                c,
                CFG_EARLY_GRANT,
                if !early {
                    0
                } else {
                    match (seed / 11) % 3 {
                        0 => 1,
                        1 => 0x0000_0001_0000_0000,
                        _ => 0xffff_ffff_0000_0001,
                    }
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x5000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | (1 + seed % 3) as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | (1 + (seed / 3) % 4) as u64;
            c.g[A3][0] = bit;
        });
    }
}
