//! `beintecon_2` (backend), native: the character-profile reset/bolt-map/flags helpers, the
//! economy attribute purchase and the event reward points lookup.
//!
//! The character profile, economy records, bolt items, event reward table, jump table and
//! vtable objects stay in guest RAM at their real layouts (the named offsets below). The
//! profile's bolt id lookup (`mpBoltsMap`, "Profile Bolts Map") is typed state
//! (`ssx3_game_base::profile_bolts`): `BE_InitCharProfileBoltMap` adopts it when it allocates it,
//! and every slot read or write goes through `bolt_slot`/`set_bolt_slot`.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit calls included, so the call logs match the generated
//! bodies'). `BE_ApplyBoltDependencies` calls the owned core `bolts_find_table2_entries_value`
//! directly (the link count is a Rust value; no guest word is lent).
//!
//! Floats: none. Kernel services: none. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers, event back-edge delivery (the 60 Hz boundary fixtures never make
//! an event due), the private stack blank-score copy in `BE_InitCharProfile` (folded to its
//! constant and dropped from the old log by the test map), stale argument registers for callees
//! that ignore them, and `lo`/`hi` side effects.

use crate::abi::{arg, arg64, set_ret};
use crate::belibrary_6::bolts_find_table2_entries_value;
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::{
    ProfileBoltsMap, adopt_profile_bolts_map, bolt_slot, set_bolt_slot,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_INIT_CHAR_PROFILE_BOLT_MAP: u32 = 0x0015_1a88;
const BE_RESET_CHAR_RIVALRIES: u32 = 0x0015_19e0;
const BEBAGT_INIT_DEFAULT_TRICKS: u32 = 0x0015_0558;
const BE_APPLY_DEFAULT_CHAR_PROFILE_BOLTS: u32 = 0x0015_13b8;
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;
const BE_APPLY_BOLT_DEPENDENCIES: u32 = 0x0015_1ef0;
const BE_SET_CHAR_PROFILE_BOLT_EQUIPPED: u32 = 0x0015_1c90;
const BOLTS_FIND_BOLT_INDEX: u32 = 0x0014_d448;
const BE_ECON_INT_GET_ATTRIBUTE_COST: u32 = 0x0015_0e50;
const BE_CHAR_INT_GET_INSTANCE: u32 = 0x0014_7f78;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BENEW_RACE_INT_GET_SPECIAL_EVENT_SCORE: u32 = 0x0014_5630;
const MEMSET: u32 = 0x0041_6210;
const MEM_FILL: u32 = 0x003e_6448;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `D_004A6750`: the bolt database.
const BOLT_DB: u32 = 0x004a_6750;
/// `gp - 0x1f08`: `kBolt_Num`, the number of shorts in the id lookup.
const G_K_BOLT_NUM: u32 = 0x1f08;
/// Allocation tag for the profile bolt lookup (`0x460000 - 0x5858`).
const PROFILE_BOLTS_TAG: u64 = 0x0045_a7a8;

/// Character profile fields.
const PROFILE_HEAD_WORD: u32 = 0x000;
const PROFILE_MISSIONS: u32 = 0x118;
const PROFILE_MISSION_COUNT: u32 = 88;
const PROFILE_MISSION_STRIDE: u32 = 4;
/// `cBELibrary_missionInfo` at `0x43ee10` (`0x440000 - 0x11f0`), `0x24` bytes per mission.
const MISSION_INFO: u32 = 0x0043_ee10;
const MISSION_START_LOCKED: u32 = 0x1a;
const MISSION_START_SHOW_ICON: u32 = 0x1b;
const MISSION_RECORD_STRIDE: u32 = 0x24;
/// Peak/state 64-bit word, `locLastHub` high word and the 16-bit state fields.
const PROFILE_PEAK_FLAGS: u32 = 0x278;
const PROFILE_LOC_LAST_HUB: u32 = 0x27c;
const PROFILE_STATE_280: u32 = 0x280;
const PROFILE_STATE_282: u32 = 0x282;
const PROFILE_STATE_284: u32 = 0x284;
const PROFILE_STATE_286: u32 = 0x286;
const PROFILE_LOOKUP: u32 = 0x288;
const PROFILE_COUNT: u32 = 0x28c;
const PROFILE_ITEMS: u32 = 0x290;
const BOLT_MAP_SLOTS: i64 = 525;
const PROFILE_VISIT_FLAGS: u32 = 0xacc;
const PROFILE_MONEY: u32 = 0xac4;
const PROFILE_TOTAL_EARNED: u32 = 0xac8;
const PROFILE_PEAK_MEDALS: u32 = 0xba0;
const PROFILE_PEAK_MEDAL_BYTES: u32 = 0x18;
const PROFILE_CAREER_HIGHLIGHTS: u32 = 0xbb8;
const PROFILE_CAREER_HIGHLIGHT_BYTES: u32 = 8;
const PROFILE_KIND: u32 = 0xbc0;
const PROFILE_STAT_DB: u32 = 0xbdf;
const PROFILE_STAT_BYTES: u32 = 7;
const PROFILE_TRICK_CHOICES: u32 = 0xbe6;
const PROFILE_RIDER_BEST: u32 = 0xde4;
const PROFILE_RIDER_BEST_BYTES: u32 = 0x54;
/// The 17x26 blank score records at `+0xad0` (8 bytes each).
const PROFILE_SCORE_STATS: u32 = 0xad0;
const SCORE_ROWS: u32 = 17;
const SCORE_COLS: u32 = 26;
const SCORE_RECORD_BYTES: u32 = 8;
const BLANK_SCORE: u64 = 0x0000_0000_0000_ff00;
/// The 23 12-byte collectible records starting at `+4` (total byte at `+4`, 8-byte bits at `+8`).
const PROFILE_COLLECTIBLES: u32 = 0x4;
const COLLECTIBLE_COUNT: u32 = 23;
const COLLECTIBLE_STRIDE: u32 = 0xc;
const COLLECTIBLE_BITS: u32 = 0x8;
const COLLECTIBLE_BITS_BYTES: u32 = 8;
/// The 25 8-byte message records at `+0xe38`, message read bits at `+0xf00`, count byte at
/// `+0xf04`, the 61-bit group flags at `+0xf08`, awards/rewards at `+0xf28`/`+0xf30`, radio word
/// at `+0xf80`.
const PROFILE_MESSAGES: u32 = 0xe38;
const MESSAGE_COUNT: u32 = 25;
const MESSAGE_STRIDE: u32 = 8;
const PROFILE_MSG_READ_BITS: u32 = 0xf00;
const PROFILE_MSG_COUNT: u32 = 0xf04;
const PROFILE_MSG_GROUP_FLAGS: u32 = 0xf08;
const MSG_GROUP_COUNT: u32 = 61;
const PROFILE_AWARDS: u32 = 0xf28;
const PROFILE_AWARDS_BYTES: u32 = 4;
const PROFILE_REWARDS: u32 = 0xf30;
const PROFILE_REWARDS_BYTES: u32 = 0x50;
const PROFILE_RADIO: u32 = 0xf80;
const PROFILE_LOC_LAST_HUB_DEFAULT: u64 = 0x11;
/// `D_005308D9` (`cBELibrary_statDefault` + 1): 15-byte character stat rows.
const STAT_DEFAULT_TABLE: u32 = 0x0053_08d9;
const STAT_DEFAULT_STRIDE: u32 = 15;

/// Economy records (`D_004A6CA8`) and the seven stat bytes at `+0xbdf`..`+0xbe5`.
const ECON_DB: u32 = 0x004a_6ca8;
const ECON_RIDER_STRIDE: u32 = 0x9b50;
const ECON_CHAR_STRIDE: u32 = 0xf88;
const ECON_MONEY: u32 = 0xac4;
const ECON_STAT_BYTES: u32 = 0xbdf;
const BE_ATTR_COUNT: u64 = 7;
const BE_ATTR_JUMP_TABLE: u32 = 0x0045_a730;
const BE_ATTR_JMP_0: u32 = 0x0015_0ca0;
const BE_ATTR_JMP_1: u32 = 0x0015_0cc4;
const BE_ATTR_JMP_2: u32 = 0x0015_0ce8;
const BE_ATTR_JMP_3: u32 = 0x0015_0d0c;
const BE_ATTR_JMP_4: u32 = 0x0015_0d30;
const BE_ATTR_JMP_5: u32 = 0x0015_0d54;
const BE_ATTR_JMP_6: u32 = 0x0015_0d78;
const BE_ATTR_JMP_ENTRY: u32 = 0x0015_0c20;
const BE_ATTR_JMP_END: u32 = 0x0015_0e50;
const BE_ATTR_MAX_LEVEL: u64 = 0x37;
const BE_ATTR_LEVEL_COST_DIV: i32 = 5;

/// Event reward table (`D_004405A0`): 17 records of 0x14 bytes (`key` at +0, four prizes).
const REWARD_EVENT_TABLE: u32 = 0x0044_05a0;
const REWARD_EVENT_COUNT: u32 = 17;
const REWARD_EVENT_STRIDE: u32 = 0x14;
const REWARD_PRIZE_0: u32 = 0x4;
const REWARD_PRIZE_1: u32 = 0x8;
const REWARD_PRIZE_2: u32 = 0xc;
const REWARD_PRIZE_3: u32 = 0x10;
const REWARD_PRIZE_SCALE: i32 = 100;
const SPECIAL_EVENT_PLACE_FIRST: u32 = 6;
const SPECIAL_EVENT_PLACE_COUNT: u32 = 6;

/// Bolt definition list stride and exclusive/owned flag bits.
const BOLT_DEF_STRIDE: u32 = 0x38;
const BOLT_DEF_ID: u32 = 0x4;
const BOLT_DEF_FLAGS: u32 = 0x34;
/// Link record (`0xc` bytes) of `Bolts_FindTable2EntriesByFlag`: condition value, condition id,
/// wanted state and target id.
const LINK_STRIDE: u32 = 0xc;
const LINK_COND_VALUE: u32 = 0x5;
const LINK_COND_ID: u32 = 0x6;
const LINK_ON: u32 = 0x9;
const LINK_TARGET: u32 = 0xa;
/// `D_004A6750 + 4`: the bolt definitions array pointer.
const DB_DEFS: u32 = 0x4;
const BOLT_DEF_FLAG_DEFAULT_OFF: u64 = 0x8;
const BOLT_DEF_EXCLUSIVE: u64 = 0x1000;
const ITEM_FLAGS: u32 = 0x2;
const ITEM_OWNED: u64 = 0x10;

/// gcc 2.9x virtual slot of the character interface (`delta` at +0x10, `fn` at +0x14).
const CHAR_IFACE_VTABLE: u32 = 0x0c;
const CHAR_IFACE_SLOT: u32 = 0x10;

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

/// A `gp`-relative guest address.
#[inline]
fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

// --- BE_InitCharProfile (0x151600). ------------------------------------------------------------

/// `void BE_InitCharProfile(CharProfile* self, int k, int reload)` (0x151600): optionally reload
/// the bolt map, reset the peak/state words, clear the medal/score/collectible/message/reward
/// tables, copy the 88 mission flags from the mission table, initialise the stats from the
/// character's default row (after the `memset(&statDB, 1, 7)` call), reset the rivalries and
/// default tricks, and set the final hub pointer to 17.
pub fn be_init_char_profile(c: &mut Cpu, this: u64, kind: u64, reload: u64) -> R<()> {
    let at = this as u32;
    if reload != 0 {
        let _ = call_full(
            c,
            BE_INIT_CHAR_PROFILE_BOLT_MAP,
            [this, kind, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let peak = c.ld(at.wrapping_add(PROFILE_PEAK_FLAGS));
    let peak = (peak & !0x3f) | 0x0000_0000_000f_ffc0;
    c.sd(at.wrapping_add(PROFILE_PEAK_FLAGS), peak);
    c.sw(at.wrapping_add(PROFILE_HEAD_WORD), 1);
    c.sh(at.wrapping_add(PROFILE_STATE_280), 1);
    c.sh(at.wrapping_add(PROFILE_STATE_282), 0);
    c.sh(at.wrapping_add(PROFILE_STATE_284), 1);
    c.sh(at.wrapping_add(PROFILE_STATE_286), 0);
    c.sw(at.wrapping_add(PROFILE_VISIT_FLAGS), 0);

    let medals = sx(at.wrapping_add(PROFILE_PEAK_MEDALS));
    let _ = call_full(
        c,
        MEMSET,
        [medals, 0, PROFILE_PEAK_MEDAL_BYTES as u64, 0, 0, 0, 0, 0],
    )?;

    // The old body memsets an 8-byte stack blank record and, for each of its 17 outer rows,
    // copies the 26-record blank row to `+0xad0` (the outer loop reuses the same base, so the
    // row is written 17 times over `+0xad0..+0xb9f`); the constant bytes are written directly.
    let blank = BLANK_SCORE.to_le_bytes();
    let score_base = at.wrapping_add(PROFILE_SCORE_STATS);
    for _row in 0..SCORE_ROWS {
        for i in 0..SCORE_COLS {
            let p = score_base.wrapping_add(SCORE_RECORD_BYTES.wrapping_mul(i));
            for (k, b) in blank.into_iter().enumerate() {
                c.sb(p.wrapping_add(k as u32), b as u64);
            }
        }
    }

    // 23 collectible records: zero the total byte at +4 and memset 8 bytes at +8.
    for j in 0..COLLECTIBLE_COUNT {
        let bits = sx(at
            .wrapping_add(COLLECTIBLE_BITS)
            .wrapping_add(COLLECTIBLE_STRIDE.wrapping_mul(j)));
        let _ = call_full(
            c,
            MEMSET,
            [bits, 0, COLLECTIBLE_BITS_BYTES as u64, 0, 0, 0, 0, 0],
        )?;
        c.sb(
            at.wrapping_add(PROFILE_COLLECTIBLES)
                .wrapping_add(COLLECTIBLE_STRIDE.wrapping_mul(j)),
            0,
        );
    }

    // 88 mission records: bit 0 = start locked, bit 1 = ready, bits 2/3 = 0, bit 4 = show icon.
    for i in 0..PROFILE_MISSION_COUNT {
        let def = MISSION_INFO.wrapping_add(MISSION_RECORD_STRIDE.wrapping_mul(i));
        let locked = (c.bus.read8(def.wrapping_add(MISSION_START_LOCKED)) & 1) as u32;
        let show = (c.bus.read8(def.wrapping_add(MISSION_START_SHOW_ICON)) & 1) as u32;
        let word_at = at
            .wrapping_add(PROFILE_MISSIONS)
            .wrapping_add(PROFILE_MISSION_STRIDE.wrapping_mul(i));
        let old = c.lw(word_at) as u32;
        let next = (old & !0x1f) | locked | 2 | (show << 4);
        c.sw(word_at, next as u64);
    }

    let stat_db = sx(at.wrapping_add(PROFILE_STAT_DB));
    let _ = call_full(
        c,
        MEMSET,
        [stat_db, 1, PROFILE_STAT_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    let row = STAT_DEFAULT_TABLE.wrapping_add((kind as u32).wrapping_mul(STAT_DEFAULT_STRIDE));
    for i in 0..PROFILE_STAT_BYTES {
        let b = c.bus.read8(row.wrapping_add(i));
        c.sb(at.wrapping_add(PROFILE_STAT_DB).wrapping_add(i), b as u64);
    }

    c.sw(at.wrapping_add(PROFILE_MONEY), 0);
    let stored_kind = c.lb(at.wrapping_add(PROFILE_KIND));
    c.sw(at.wrapping_add(PROFILE_TOTAL_EARNED), 0);
    let _ = call_full(
        c,
        BE_RESET_CHAR_RIVALRIES,
        [this, stored_kind, 0, 0, 0, 0, 0, 0],
    )?;
    let stored_kind = c.lb(at.wrapping_add(PROFILE_KIND));
    let tricks = sx(at.wrapping_add(PROFILE_TRICK_CHOICES));
    let _ = call_full(
        c,
        BEBAGT_INIT_DEFAULT_TRICKS,
        [stored_kind, tricks, 0, 0, 0, 0, 0, 0],
    )?;

    let highlights = sx(at.wrapping_add(PROFILE_CAREER_HIGHLIGHTS));
    let _ = call_full(
        c,
        MEMSET,
        [
            highlights,
            0,
            PROFILE_CAREER_HIGHLIGHT_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let rider_best = sx(at.wrapping_add(PROFILE_RIDER_BEST));
    let _ = call_full(
        c,
        MEMSET,
        [
            rider_best,
            0,
            PROFILE_RIDER_BEST_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sb(at.wrapping_add(PROFILE_MSG_COUNT), 0);

    // 25 message records: clear the low word of each and clear the read bit.
    for i in 0..MESSAGE_COUNT {
        c.sw(
            at.wrapping_add(PROFILE_MESSAGES)
                .wrapping_add(MESSAGE_STRIDE.wrapping_mul(i)),
            0,
        );
        let word = (c.lw(at.wrapping_add(PROFILE_MSG_READ_BITS)) as u32) & !(1u32 << (i & 31));
        c.sw(at.wrapping_add(PROFILE_MSG_READ_BITS), word as u64);
    }

    // 61 message group bits across two 32-bit words.
    let groups = at.wrapping_add(PROFILE_MSG_GROUP_FLAGS);
    for i in 0..MSG_GROUP_COUNT {
        let at_word = groups.wrapping_add((i >> 5).wrapping_mul(4));
        let word = (c.lw(at_word) as u32) & !(1u32 << (i & 31));
        c.sw(at_word, word as u64);
    }

    let awards = sx(at.wrapping_add(PROFILE_AWARDS));
    let _ = call_full(
        c,
        MEM_FILL,
        [awards, 0, PROFILE_AWARDS_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    let rewards = sx(at.wrapping_add(PROFILE_REWARDS));
    let _ = call_full(
        c,
        MEM_FILL,
        [rewards, 0, PROFILE_REWARDS_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    c.sw(at.wrapping_add(PROFILE_RADIO), 0);
    c.sw(
        at.wrapping_add(PROFILE_LOC_LAST_HUB),
        PROFILE_LOC_LAST_HUB_DEFAULT,
    );
    Ok(())
}

// --- BE_InitCharProfileBoltMap (0x151a88). ----------------------------------------------------

/// `void BE_InitCharProfileBoltMap(profile, kind)` (0x151a88): fetch the character's bolt list
/// and count from the bolt database, record `kind` and the count, allocate the id lookup on
/// first use (the "Profile Bolts Map", adopted as typed state right after the allocation: this
/// is its creator), fill it with -1, fill the item entries with flags 0 and their ids and lookup
/// indices, clear the remaining slots to id -1, then apply the default bolts. The lookup slots go
/// through `ssx3_game_base::profile_bolts` (the typed map when one holds the address, else the
/// guest halfwords: an existing pointer the save loader copied in is never adopted here).
pub fn be_init_char_profile_bolt_map(c: &mut Cpu, profile: u64, kind: u64) -> R<()> {
    let at = profile as u32;
    let db = BOLT_DB as u64;
    let bolts = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, kind, 0, 0, 0, 0, 0, 0])?;
    let count = call_full(c, BOLTS_GET_CHAR_BOLT_COUNT, [db, kind, 0, 0, 0, 0, 0, 0])?;
    c.sb(at.wrapping_add(PROFILE_KIND), kind);
    let existing_lookup = c.lw(at.wrapping_add(PROFILE_LOOKUP));
    c.sw(at.wrapping_add(PROFILE_COUNT), count);
    if existing_lookup == 0 {
        let total = c.lw(global(c, G_K_BOLT_NUM));
        let size = sx((total as u32).wrapping_shl(1));
        let lookup = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [size, PROFILE_BOLTS_TAG, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(at.wrapping_add(PROFILE_LOOKUP), lookup);
        // The map is typed from here on (nothing when the allocation is in no live block).
        adopt_profile_bolts_map(c, lookup as u32);
    }
    // Nothing below writes the profile's lookup word or `kBolt_Num`: read them once.
    let lookup = c.lw(at.wrapping_add(PROFILE_LOOKUP)) as u32;

    // lookup[0..kBolt_Num] = -1 (signed count).
    let total = c.lw(global(c, G_K_BOLT_NUM)) as i64;
    if total > 0 {
        let n = total as u32;
        let filled = c.live_array::<ProfileBoltsMap>(lookup).is_some_and(|m| {
            let fits = m.len() >= n;
            if fits {
                m.slots_mut()[..n as usize].fill(-1);
            }
            fits
        });
        if !filled {
            for i in 0..n {
                set_bolt_slot(c, lookup, i, -1);
            }
        }
    }

    // Items 0..count from the bolt list: lookup[id] = index.
    let count_i64 = count as i64;
    let mut index: i32 = 0;
    if count_i64 > 0 {
        let mut def = bolts as u32;
        while (sx(index as u32) as i64) < count_i64 {
            let item = at
                .wrapping_add(PROFILE_ITEMS)
                .wrapping_add((index as u32).wrapping_mul(4));
            c.sh(item.wrapping_add(ITEM_FLAGS), 0);
            let id = c.lh(def.wrapping_add(BOLT_DEF_ID));
            c.sh(item, id);
            let id2 = c.lh(def.wrapping_add(BOLT_DEF_ID));
            set_bolt_slot(c, lookup, id2 as u32, index as i16);
            index = sx((index as u32).wrapping_add(1)) as i32;
            def = def.wrapping_add(BOLT_DEF_STRIDE);
        }
    }

    // Remaining slots count..525: id -1, flags 0.
    let mut next = count;
    if (next as i64) < BOLT_MAP_SLOTS {
        let mut slot = sx(at
            .wrapping_add(PROFILE_ITEMS)
            .wrapping_add((next as u32).wrapping_shl(2)));
        loop {
            c.sh(slot as u32, u64::MAX);
            next = sx((next as u32).wrapping_add(1));
            c.sh((slot as u32).wrapping_add(ITEM_FLAGS), 0);
            let more = (next as i64) < BOLT_MAP_SLOTS;
            slot = sx((slot as u32).wrapping_add(4));
            if !more {
                break;
            }
        }
    }

    let _ = call_full(
        c,
        BE_APPLY_DEFAULT_CHAR_PROFILE_BOLTS,
        [profile, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- BE_ApplyBoltDependencies (0x151ef0). -----------------------------------------------------

/// The item address of bolt `id` in `this`'s lookup (`lookup[id]`, items from `+0x290`, 4 bytes
/// each), or 0 when the lookup holds a negative index.
fn lookup_item(c: &mut Cpu, this: u32, lookup: u32, id: u32) -> u32 {
    let index = bolt_slot(c, lookup, id);
    if index < 0 {
        0
    } else {
        this.wrapping_add(PROFILE_ITEMS)
            .wrapping_add((index as u32).wrapping_shl(2))
    }
}

/// `int BE_ApplyBoltDependencies(self, int id, int on)` (0x151ef0): switching bolt `id` on or
/// off follows its dependency links from the bolt database (`Bolts_FindTable2EntriesByFlag`):
/// a link is skipped without a target or when its condition item is not owned as the link
/// wants; the target item is either `id` itself (set or clear its `0x10` flag, item address 0
/// when `id` has no item: the old body then touched address 2) or another bolt switched through
/// `BE_SetCharProfileBoltEquipped`; a target in the wanted state is skipped, and so is an unowned
/// one whose definition lacks flag 8. Returns 0 as soon as a switch fails, else 1.
pub fn be_apply_bolt_dependencies(c: &mut Cpu, this: u64, id: u64, on: u64) -> R<u32> {
    let at = this as u32;
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let kind = c.lb(at.wrapping_add(PROFILE_KIND));
    let (links, count) = bolts_find_table2_entries_value(c, db as u32, kind as u32, id, on);
    let count = count as i32 as i64;
    let lookup = c.lw(at.wrapping_add(PROFILE_LOOKUP)) as u32;
    let own_item = lookup_item(c, at, lookup, id as u32);
    if count <= 0 {
        return Ok(1);
    }
    let mut link = links;
    let mut i: i64 = 0;
    loop {
        'link: {
            let target = c.lh(link.wrapping_add(LINK_TARGET));
            if target == u64::MAX {
                break 'link;
            }
            let lookup = c.lw(at.wrapping_add(PROFILE_LOOKUP)) as u32;
            let cond_id = c.lh(link.wrapping_add(LINK_COND_ID));
            if cond_id != u64::MAX {
                let cond_item = lookup_item(c, at, lookup, cond_id as u32);
                let owned = c.lhu(cond_item.wrapping_add(ITEM_FLAGS)) & ITEM_OWNED != 0;
                let wanted = c.lb(link.wrapping_add(LINK_COND_VALUE)) != 0;
                if owned != wanted {
                    break 'link;
                }
            }
            let target_id = target as u16 as i16 as i64 as u64;
            let link_on = c.lb(link.wrapping_add(LINK_ON)) != 0;
            // The target's item: `lookup[target]` unchecked (a negative index is read as is).
            let index = bolt_slot(c, lookup, target_id as u32) as i32 as u32;
            let item = at
                .wrapping_add(PROFILE_ITEMS)
                .wrapping_add(index.wrapping_shl(2));
            let has = c.lhu(item.wrapping_add(ITEM_FLAGS)) & ITEM_OWNED != 0;
            if has == link_on {
                if has {
                    break 'link;
                }
                // Not owned and the link wants it off: only a definition with flag 8 goes on.
                let kind = c.lb(at.wrapping_add(PROFILE_KIND));
                let index = call_full(
                    c,
                    BOLTS_FIND_BOLT_INDEX,
                    [db, kind, target_id, 0, 0, 0, 0, 0],
                )?;
                let def = if (index as i64) >= 0 {
                    (c.lw((db as u32).wrapping_add(DB_DEFS)) as u32)
                        .wrapping_add((index as u32).wrapping_mul(BOLT_DEF_STRIDE))
                } else {
                    0
                };
                if c.lw(def.wrapping_add(BOLT_DEF_FLAGS)) & BOLT_DEF_FLAG_DEFAULT_OFF == 0 {
                    break 'link;
                }
            }
            let item_id = c.lh(item);
            if item_id != id {
                let ok = call_full(
                    c,
                    BE_SET_CHAR_PROFILE_BOLT_EQUIPPED,
                    [this, item_id, link_on as u64, 0, 0, 0, 0, 0],
                )?;
                if ok == 0 {
                    return Ok(0);
                }
            } else {
                let flags = c.lhu(own_item.wrapping_add(ITEM_FLAGS));
                let flags = if link_on {
                    flags | ITEM_OWNED
                } else {
                    flags & 0xffef
                };
                c.sh(own_item.wrapping_add(ITEM_FLAGS), flags);
            }
        }
        i += 1;
        link = link.wrapping_add(LINK_STRIDE);
        if i >= count {
            return Ok(1);
        }
    }
}

// --- BE_TestCharProfileBoltFlags (0x152368). --------------------------------------------------

/// `int BE_TestCharProfileBoltFlags(self, id, mask)` (0x152368): whether every bit of the whole
/// 64-bit `mask` is set in the 16-bit flags of bolt item `self->lookup[id]` (flags at
/// `self + 4 * index + 0x292`). Returns 1 when `(~flags & mask) == 0` over all 64 bits.
pub fn be_test_char_profile_bolt_flags(c: &mut Cpu, this: u32, id: u32, mask: u64) -> u32 {
    let lookup = c.lw(this.wrapping_add(PROFILE_LOOKUP)) as u32;
    let index = bolt_slot(c, lookup, id) as i32 as u32;
    let at = this.wrapping_add(index.wrapping_shl(2)).wrapping_add(0x292);
    let flags = c.lhu(at);
    (((!flags) & mask) == 0) as u32
}

// --- BEEconInt_BuyAttribute (0x150c20). -------------------------------------------------------

/// `int BEEconInt_BuyAttribute(self, human, character, attribute)` (0x150c20): if the human
/// (signed whole 64-bit) is below 2, resolve the attribute byte (only when the whole 64-bit
/// attribute is below 7; otherwise the null pointer word is read), compute the level cost
/// `GetAttributeCost(level / 5 - 1)` and reject when the current money (signed 64-bit) is below
/// the cost or the byte is 55; otherwise deduct the cost, increment the byte, notify the stat
/// interface through its virtual slot and return 1.
pub fn be_econ_int_buy_attribute(
    c: &mut Cpu,
    this: u64,
    human: u64,
    character: u32,
    attribute: u64,
) -> R<u32> {
    if (human as i64) >= 2 {
        return Ok(0);
    }
    let rec = ECON_DB
        .wrapping_add(character.wrapping_mul(ECON_CHAR_STRIDE))
        .wrapping_add((human as u32).wrapping_mul(ECON_RIDER_STRIDE));
    let cur = c.lw(rec.wrapping_add(ECON_MONEY));

    let mut byte_ptr: u32 = 0;
    if attribute < BE_ATTR_COUNT {
        let slot = BE_ATTR_JUMP_TABLE.wrapping_add((attribute as u32).wrapping_shl(2));
        let target = c.lw(slot) as u32;
        byte_ptr = match target {
            BE_ATTR_JMP_0 => rec.wrapping_add(ECON_STAT_BYTES),
            BE_ATTR_JMP_1 => rec.wrapping_add(ECON_STAT_BYTES).wrapping_add(1),
            BE_ATTR_JMP_2 => rec.wrapping_add(ECON_STAT_BYTES).wrapping_add(2),
            BE_ATTR_JMP_3 => rec.wrapping_add(ECON_STAT_BYTES).wrapping_add(3),
            BE_ATTR_JMP_4 => rec.wrapping_add(ECON_STAT_BYTES).wrapping_add(4),
            BE_ATTR_JMP_5 => rec.wrapping_add(ECON_STAT_BYTES).wrapping_add(5),
            BE_ATTR_JMP_6 => rec.wrapping_add(ECON_STAT_BYTES).wrapping_add(6),
            other => {
                c.jump_out(other, BE_ATTR_JMP_ENTRY, BE_ATTR_JMP_END);
                return Err(Unwound);
            }
        };
    }

    let level_before = c.lb(byte_ptr) as u32 as i32;
    let cost_index = sx((level_before / BE_ATTR_LEVEL_COST_DIV).wrapping_sub(1) as u32);
    let cost = call_full(
        c,
        BE_ECON_INT_GET_ATTRIBUTE_COST,
        [this, cost_index, 0, 0, 0, 0, 0, 0],
    )?;
    if (cur as i64) < (cost as i64) {
        return Ok(0);
    }
    if c.lb(byte_ptr) == BE_ATTR_MAX_LEVEL {
        return Ok(0);
    }

    let money = c.lw(rec.wrapping_add(ECON_MONEY));
    c.sw(
        rec.wrapping_add(ECON_MONEY),
        sx((money as u32).wrapping_sub(cost as u32)),
    );
    let level = c.lbu(byte_ptr);
    c.sb(byte_ptr, sx((level as u32).wrapping_add(1)));

    let object = call_full(c, BE_CHAR_INT_GET_INSTANCE, [0; 8])?;
    let vtable = c.lw((object as u32).wrapping_add(CHAR_IFACE_VTABLE));
    let slot = VSlot::read(c, vtable, CHAR_IFACE_SLOT);
    let adjusted = slot.this(object);
    let _ = call_full(c, slot.func as u32, [adjusted, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

// --- BERewardInt_GetEventRewardPoints (0x151040). ---------------------------------------------

/// `int BERewardInt_GetEventRewardPoints(self, medal, key, place)` (0x151040): for low-32 place
/// values 6..11 call the race interface's `GetSpecialEventScore` with mode 2 (medal 0/1), 1
/// (medal 2) or 0 (medal 3) and return its whole 64-bit result; otherwise scan the 17-event
/// prize table matching the whole 64-bit key, take the whole-64-bit medal's prize word, scale
/// it by 100 with the signed 32-bit multiply and return the last match (or 0).
pub fn be_reward_int_get_event_reward_points(
    c: &mut Cpu,
    this: u64,
    medal: u64,
    key: u64,
    place: u64,
) -> R<u64> {
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let iface = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let place_rel = sx((place as u32).wrapping_sub(SPECIAL_EVENT_PLACE_FIRST)) as u64;
    if place_rel < SPECIAL_EVENT_PLACE_COUNT as u64 {
        let mode = if medal == 2 {
            1u64
        } else if (medal as i64) < 3 {
            if (medal as i64) < 0 {
                return Ok(0);
            }
            2u64
        } else if medal == 3 {
            0u64
        } else {
            return Ok(0);
        };
        return call_full(
            c,
            BENEW_RACE_INT_GET_SPECIAL_EVENT_SCORE,
            [iface, place, mode, 0, 0, 0, 0, 0],
        );
    }

    let mut result: u64 = 0;
    for i in 0..REWARD_EVENT_COUNT {
        let entry = REWARD_EVENT_TABLE.wrapping_add(REWARD_EVENT_STRIDE.wrapping_mul(i));
        if c.lw(entry) != key {
            continue;
        }
        let offset = if medal == 1 {
            Some(REWARD_PRIZE_1)
        } else if (medal as i64) < 2 {
            if medal == 0 {
                Some(REWARD_PRIZE_0)
            } else {
                None
            }
        } else if medal == 2 {
            Some(REWARD_PRIZE_2)
        } else if medal == 3 {
            Some(REWARD_PRIZE_3)
        } else {
            None
        };
        if let Some(off) = offset {
            let prize = c.lw(entry.wrapping_add(off)) as i32;
            result = sx(prize.wrapping_mul(REWARD_PRIZE_SCALE) as u32);
        }
    }
    Ok(result)
}

// --- BE_ValidateExclusiveBolts (0x1520e8). ----------------------------------------------------

/// `int BE_ValidateExclusiveBolts(profile, changed)` (0x1520e8): walk the character's bolt
/// definitions; for each exclusive def (flag 0x1000) whose mapped item has flag 0x10, set
/// `*changed = 1` and re-apply it with `BE_ApplyBoltDependencies(profile, id, 1)`. Returns 0 as
/// soon as a re-apply returns zero (whole 64-bit), else 1.
pub fn be_validate_exclusive_bolts(c: &mut Cpu, profile: u64, changed: u32) -> R<u32> {
    validate_exclusive_walk(c, profile, |c, v| c.sw(changed, v as u64))
}

/// Owned result of `BE_ValidateExclusiveBolts`: the result and the value the old body leaves in
/// its `*changed` word, for typed callers that need no out-pointer.
pub fn validate_exclusive_bolts_value(c: &mut Cpu, profile: u64) -> R<(u32, u32)> {
    let mut changed = 0;
    let result = validate_exclusive_walk(c, profile, |_, v| changed = v)?;
    Ok((result, changed))
}

fn validate_exclusive_walk(
    c: &mut Cpu,
    profile: u64,
    mut set_changed: impl FnMut(&mut Cpu, u32),
) -> R<u32> {
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let at = profile as u32;
    let kind = c.lb(at.wrapping_add(PROFILE_KIND));
    let count = call_full(c, BOLTS_GET_CHAR_BOLT_COUNT, [db, kind, 0, 0, 0, 0, 0, 0])?;
    let kind = c.lb(at.wrapping_add(PROFILE_KIND));
    let bolts = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, kind, 0, 0, 0, 0, 0, 0])?;
    set_changed(c, 0);
    if (count as i64) <= 0 {
        return Ok(1);
    }

    let mut i: i32 = 0;
    let mut def = bolts as u32;
    loop {
        let flags = c.lw(def.wrapping_add(BOLT_DEF_FLAGS));
        if (flags & BOLT_DEF_EXCLUSIVE) != 0 {
            let id = c.lh(def.wrapping_add(BOLT_DEF_ID));
            let lookup = c.lw(at.wrapping_add(PROFILE_LOOKUP)) as u32;
            let index = bolt_slot(c, lookup, id as u32);
            let item = if index < 0 {
                0u32
            } else {
                at.wrapping_add(PROFILE_ITEMS)
                    .wrapping_add((index as u32).wrapping_shl(2))
            };
            if (c.lhu(item.wrapping_add(ITEM_FLAGS)) & ITEM_OWNED) != 0 {
                set_changed(c, 1);
                let result = call_full(
                    c,
                    BE_APPLY_BOLT_DEPENDENCIES,
                    [profile, id, 1, 0, 0, 0, 0, 0],
                )?;
                if result == 0 {
                    return Ok(0);
                }
            }
        }
        i = sx((i as u32).wrapping_add(1)) as i32;
        if !((i as i64) < (count as i64)) {
            break;
        }
        def = def.wrapping_add(BOLT_DEF_STRIDE);
    }
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void_v0(c: &mut Cpu, ra: u64, v0: u64, r: R<()>) {
    if r.is_ok() {
        c.g[V0][0] = v0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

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

fn a_be_init_char_profile(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_init_char_profile(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void_v0(c, ra, 0x11, r);
}

fn a_be_init_char_profile_bolt_map(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_init_char_profile_bolt_map(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_be_test_char_profile_bolt_flags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_test_char_profile_bolt_flags(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_u32(c, ra, Ok(r));
}

fn a_be_econ_int_buy_attribute(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_econ_int_buy_attribute(c, arg64(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_be_reward_int_get_event_reward_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_reward_int_get_event_reward_points(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
    );
    done_u64(c, ra, r);
}

fn a_be_apply_bolt_dependencies(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_apply_bolt_dependencies(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_be_validate_exclusive_bolts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_validate_exclusive_bolts(c, arg64(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_1600, a_be_init_char_profile, "BE_InitCharProfile"),
    (
        0x0015_1a88,
        a_be_init_char_profile_bolt_map,
        "BE_InitCharProfileBoltMap",
    ),
    (
        0x0015_2368,
        a_be_test_char_profile_bolt_flags,
        "BE_TestCharProfileBoltFlags",
    ),
    (
        0x0015_0c20,
        a_be_econ_int_buy_attribute,
        "BEEconInt_BuyAttribute",
    ),
    (
        0x0015_1040,
        a_be_reward_int_get_event_reward_points,
        "BERewardInt_GetEventRewardPoints",
    ),
    (
        0x0015_1ef0,
        a_be_apply_bolt_dependencies,
        "BE_ApplyBoltDependencies",
    ),
    (
        0x0015_20e8,
        a_be_validate_exclusive_bolts,
        "BE_ValidateExclusiveBolts",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintecon_2`).
    const GATE: u32 = DATA + 0x30a0;
    const MAGIC: u32 = 0x5e23_000b;

    /// Private fixture range: DATA + 0x980000 .. DATA + 0x9c0000.
    const F: u32 = DATA + 0x98_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_CALLS: u32 = CFG + 0x00;
    const CFG_UNWIND: u32 = CFG + 0x04;
    const CFG_ANSWER_A: u32 = CFG + 0x08;
    const CFG_BOLTS: u32 = CFG + 0x20;
    const CFG_COUNT: u32 = CFG + 0x28;
    const CFG_NEW_PTR: u32 = CFG + 0x30;
    const CFG_DB: u32 = CFG + 0x38;
    const CFG_APPLY_RET: u32 = CFG + 0x40;
    const CFG_COST: u32 = CFG + 0x48;
    const CFG_OBJ: u32 = CFG + 0x50;
    const CFG_BE: u32 = CFG + 0x58;
    const CFG_IFACE: u32 = CFG + 0x60;
    const CFG_SCORE: u32 = CFG + 0x68;
    const CFG_JUMP_COUNT: u32 = CFG + 0x70;
    const CFG_FIND_INDEX: u32 = CFG + 0x80;
    const CFG_SET_EQUIPPED: u32 = CFG + 0x88;
    const JOURNAL: u32 = F + 0x4000;
    const PROFILE: u32 = F + 0x10000;
    const RETURN: u32 = 0x0040_0000;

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

    fn journal_reg(c: &mut Cpu, off: u32, reg: usize) {
        let v = c.g[reg][0];
        c.bus.write64(JOURNAL + off, v);
    }

    /// Count one fake call and unwind when it is the configured index.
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

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_bolt_map(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bolt_map),
                ssx3_ee::s01::f_00151a88__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x00, A0);
        journal_reg(c, 0x08, A1);
        c.g[V0][0] = c.bus.read64(CFG_ANSWER_A);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_rivalries(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_rivalries),
                ssx3_ee::s01::f_001519e0__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x10, A0);
        journal_reg(c, 0x18, A1);
        c.g[V0][0] = c.bus.read64(CFG_ANSWER_A);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_default_tricks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_default_tricks),
                ssx3_ee::s01::f_00150558__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x20, A0);
        journal_reg(c, 0x28, A1);
        c.g[V0][0] = c.bus.read64(CFG_ANSWER_A);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_apply_default_bolts(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_apply_default_bolts),
                ssx3_ee::s01::f_001513b8__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x30, A0);
        c.g[V0][0] = c.bus.read64(CFG_ANSWER_A);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_char_bolts(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_char_bolts),
                ssx3_ee::s01::f_0014d998__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x50, A0);
        journal_reg(c, 0x58, A1);
        c.g[V0][0] = c.bus.read64(CFG_BOLTS);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_char_bolt_count(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_char_bolt_count),
                ssx3_ee::s01::f_0014d988__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x40, A0);
        journal_reg(c, 0x48, A1);
        c.g[V0][0] = c.bus.read64(CFG_COUNT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x60, A0);
        journal_reg(c, 0x68, A1);
        journal_reg(c, 0x70, A2);
        journal_reg(c, 0x78, A3);
        c.g[V0][0] = c.bus.read64(CFG_NEW_PTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_db(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_db),
                ssx3_ee::s01::f_0014bdb8__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_DB);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_bolt_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_bolt_index),
                ssx3_ee::s01::f_0014d448__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_FIND_INDEX);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_equipped(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_equipped),
                ssx3_ee::s01::f_00151c90__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0xb0, A0);
        journal_reg(c, 0xb8, A1);
        journal_reg(c, 0xc0, A2);
        c.g[V0][0] = c.bus.read64(CFG_SET_EQUIPPED);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_apply_dependencies(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_apply_dependencies),
                ssx3_ee::s01::f_00151ef0__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x80, A0);
        journal_reg(c, 0x88, A1);
        journal_reg(c, 0x90, A2);
        c.g[V0][0] = c.bus.read64(CFG_APPLY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_attribute_cost(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_attribute_cost),
                ssx3_ee::s01::f_00150e50__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0x98, A0);
        journal_reg(c, 0xa0, A1);
        c.g[V0][0] = c.bus.read64(CFG_COST);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_char_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_char_get_instance),
                ssx3_ee::s01::f_00147f78__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_OBJ);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_be_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_be_instance),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_BE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_be_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_be_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0xb0, A0);
        c.g[V0][0] = c.bus.read64(CFG_IFACE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_special_event_score(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_special_event_score),
                ssx3_ee::s01::f_00145630__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        journal_reg(c, 0xb8, A0);
        journal_reg(c, 0xc0, A1);
        journal_reg(c, 0xc8, A2);
        c.g[V0][0] = c.bus.read64(CFG_SCORE);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151A88),
            fake_bolt_map,
            prev_cell(fake_bolt_map),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001519E0),
            fake_reset_rivalries,
            prev_cell(fake_reset_rivalries),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00150558),
            fake_init_default_tricks,
            prev_cell(fake_init_default_tricks),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001513B8),
            fake_apply_default_bolts,
            prev_cell(fake_apply_default_bolts),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D998),
            fake_get_char_bolts,
            prev_cell(fake_get_char_bolts),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D988),
            fake_get_char_bolt_count,
            prev_cell(fake_get_char_bolt_count),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_operator_new_named,
            prev_cell(fake_operator_new_named),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014BDB8),
            fake_get_db,
            prev_cell(fake_get_db),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D448),
            fake_find_bolt_index,
            prev_cell(fake_find_bolt_index),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151C90),
            fake_set_equipped,
            prev_cell(fake_set_equipped),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00151EF0),
            fake_apply_dependencies,
            prev_cell(fake_apply_dependencies),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00150E50),
            fake_get_attribute_cost,
            prev_cell(fake_get_attribute_cost),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147F78),
            fake_char_get_instance,
            prev_cell(fake_char_get_instance),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
            fake_get_be_instance,
            prev_cell(fake_get_be_instance),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
            fake_get_be_interface,
            prev_cell(fake_get_be_interface),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145630),
            fake_get_special_event_score,
            prev_cell(fake_get_special_event_score),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(RETURN);
        put64(c, RESULT, 0);
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        for i in 0..0x100 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn record_result(c: &mut Cpu) {
        if c.pc == RETURN {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    // --- BE_InitCharProfile. ------------------------------------------------------------------
    // Branches reached: reload zero/one/high-only nonzero (bolt-map call skipped/called), every
    // mission start lock/show bit combination (0/1), all character stat rows k 0..7 with high
    // bits in k, random peak words and mission/collectible/message tables, each internal call
    // unwound (bolt map, reset rivalries, default tricks). The private stack memset is dropped
    // from the old call log by the fixture map. Not reached: event back-edge delivery (60 Hz
    // fixtures never make an event due).

    fn old_init_char_profile(c: &mut Cpu) {
        ssx3_ee::s01::f_00151600__generated(c);
        record_result(c);
    }

    fn new_init_char_profile(c: &mut Cpu) {
        a_be_init_char_profile(c);
        record_result(c);
    }

    fn map_drop_stack_memset(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == MEMSET {
            let a0 = r[1] as u32;
            if a0 >= SP.wrapping_sub(0x1000) && a0 < SP {
                return fakes::Map::Drop(0);
            }
        }
        fakes::kernel_map(c, r)
    }

    #[test]
    fn be_init_char_profile_boundary() {
        fakes::boundary_mapped(
            old_init_char_profile,
            new_init_char_profile,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_1600);
                fill(c, &mut r, PROFILE, 0x1900 / 4);
                for i in 0..PROFILE_MISSION_COUNT {
                    let def = MISSION_INFO.wrapping_add(MISSION_RECORD_STRIDE.wrapping_mul(i));
                    let locked = ((seed.wrapping_add(i)) & 1) as u8;
                    let show = ((seed / 2).wrapping_add(i.wrapping_mul(3)) & 1) as u8;
                    c.bus.write8(def.wrapping_add(MISSION_START_LOCKED), locked);
                    c.bus
                        .write8(def.wrapping_add(MISSION_START_SHOW_ICON), show);
                }
                for row in 0..11u32 {
                    for j in 0..7u32 {
                        let b = (seed
                            .wrapping_mul(13)
                            .wrapping_add(row.wrapping_mul(7))
                            .wrapping_add(j * 3)
                            & 0xff) as u8;
                        c.bus.write8(
                            STAT_DEFAULT_TABLE
                                .wrapping_add(row.wrapping_mul(STAT_DEFAULT_STRIDE))
                                .wrapping_add(j),
                            b,
                        );
                    }
                }
                let kind_byte = (seed % 11) as u8;
                c.bus.write8(PROFILE + PROFILE_KIND, kind_byte);
                let k = (seed % 8) as u64;
                let kind_full = high_bits(&mut r, seed / 3) | k;
                let (reload, unwind) = match seed % 12 {
                    0 => (0u64, u32::MAX),
                    1 => (1, 0),
                    2 => (1, 1),
                    3 => (1, 2),
                    4 => (0, 0),
                    5 => (0, 1),
                    6 => (1u64 << 32, u32::MAX),
                    _ => ((seed % 3) as u64, u32::MAX),
                };
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = high_bits(&mut r, seed) | PROFILE as u64;
                c.g[A1][0] = kind_full;
                c.g[A2][0] = reload;
                c.g[A3][0] = full64(&mut r);
                c.g[V0][0] = full64(&mut r);
            },
            map_drop_stack_memset,
            &[],
        );
    }

    // --- BE_InitCharProfileBoltMap. -----------------------------------------------------------
    // Branches reached: existing lookup versus allocation; kBolt_Num 0, positive and negative
    // (0xffff_ffff); item counts 0, 1, 3, 6, 9 and negative (sign-extended -1, filling all 525
    // unused slots); item ids; each call unwound (GetCharBolts, GetCharBoltCount, operator new,
    // ApplyDefaultBolts) with both lookup paths. The whole 64-bit lanes of the callees are
    // journaled. Half of the seeds note the map's block: a new map is adopted by the typed side
    // (the creator), an existing one by the fixture, so the fill and the slot writes go to a live
    // typed "Profile Bolts Map" (the -1 fill through its slots, ids past its end raw).

    fn old_bolt_map(c: &mut Cpu) {
        ssx3_ee::s01::f_00151a88__generated(c);
        record_result(c);
    }

    fn new_bolt_map(c: &mut Cpu) {
        a_be_init_char_profile_bolt_map(c);
        record_result(c);
    }

    #[test]
    fn be_init_char_profile_bolt_map_boundary() {
        const BOLTS: u32 = F + 0x20000;
        const LOOKUP: u32 = F + 0x30000;
        /// The map's block on the adopting seeds: room for the 40 ids the fixture uses.
        const LOOKUP_BYTES: u32 = 0x100;
        fakes::boundary(old_bolt_map, new_bolt_map, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_1a88);
            fill(c, &mut r, PROFILE, 0x400);
            let total = [0u32, 1, 12, 30, 40, 0xffff_ffff][((seed / 3) % 6) as usize];
            put32(c, GAME_GP - G_K_BOLT_NUM, total);
            let count_full = match (seed / 5) % 7 {
                0 => 0u64,
                1 => 1,
                2 => 3,
                3 => 6,
                4 => 9,
                5 => BOLT_MAP_SLOTS as u64,
                _ => u64::MAX,
            };
            let lookup_zero = seed % 3 == 0;
            let n = count_full.min(9) as u32;
            for i in 0..n {
                let id = (r.next_u32() % 40) as u16;
                c.bus.write16(BOLTS + BOLT_DEF_STRIDE * i + BOLT_DEF_ID, id);
            }
            put32(
                c,
                PROFILE + PROFILE_LOOKUP,
                if lookup_zero { 0 } else { LOOKUP },
            );
            put64(c, CFG_BOLTS, high_bits(&mut r, seed) | BOLTS as u64);
            put64(c, CFG_COUNT, count_full);
            put64(c, CFG_NEW_PTR, high_bits(&mut r, seed / 2) | LOOKUP as u64);
            put64(c, CFG_ANSWER_A, 0x0000_0000_1234_5678);
            let calls = if lookup_zero { 4 } else { 3 };
            let unwind = if seed % 11 == 10 {
                (seed / 11 + 2) % calls
            } else {
                u32::MAX
            };
            put32(c, CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed / 2) | PROFILE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | (seed % 4) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // Half of the seeds give the map a block (a fixture-sized allocation): the creator
            // adopts a new map there, an existing one is adopted here after every raw write.
            if seed % 4 >= 2 {
                c.note_block(LOOKUP, LOOKUP_BYTES);
                if !lookup_zero {
                    adopt_profile_bolts_map(c, LOOKUP);
                }
            }
        });
    }

    // --- BE_TestCharProfileBoltFlags. ---------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches
    // reached: lookup indices 0..63 and -1, flags words with the mask bits set/clear, whole
    // 64-bit masks zero/full/high-only/flags-copy, high bits in self and id ignored by the
    // 32-bit address/shift, the lookup typed (half of the seeds) or guest halfwords. Not
    // reached: none.

    fn old_bolt_flags(c: &mut Cpu) {
        ssx3_ee::s01::f_00152368__generated(c);
        record_result(c);
    }

    fn new_bolt_flags(c: &mut Cpu) {
        a_be_test_char_profile_bolt_flags(c);
        record_result(c);
    }

    #[test]
    fn be_test_char_profile_bolt_flags_boundary() {
        fakes::boundary_mapped(
            old_bolt_flags,
            new_bolt_flags,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_2368);
                fill(c, &mut r, PROFILE, 0x400);
                let this = PROFILE;
                let map = F + 0x11000;
                put32(c, this + PROFILE_LOOKUP, map);
                let id = r.next_u32() % 64;
                let index = if seed % 7 == 6 {
                    0xffffu16
                } else {
                    (r.next_u32() % 64) as u16
                };
                c.bus.write16(map + 2 * id, index);
                let idx_i = index as i16 as i32 as u32;
                let flags_at = this.wrapping_add(idx_i.wrapping_shl(2)).wrapping_add(0x292);
                let mask = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => full64(&mut r),
                    2 => c.bus.read16(flags_at) as u64,
                    _ => full64(&mut r) | 1u64 << 32,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id as u64;
                c.g[A2][0] = mask;
                c.g[A3][0] = full64(&mut r);
                c.g[V0][0] = full64(&mut r);
                // Half of the seeds read the slot from a live typed map (64 slots).
                if (seed / 3) % 2 == 1 {
                    c.note_block(map, 0x80);
                    adopt_profile_bolts_map(c, map);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEEconInt_BuyAttribute. --------------------------------------------------------------
    // Branches reached: human whole-64 signed < 2 and >= 2 (including high-word-only values),
    // attribute whole-64 < 7 and >= 7 (null stat byte at address 0), all seven jump-table
    // targets, unknown jump-table target (jump_out recorded by the fixture hook), cost less
    // than money / equal / greater (signed 64-bit cost high words), level byte 55 vs other
    // values including 0xff wrapping, money subtraction wrapping, GetAttributeCost and
    // GetInstance and the virtual call unwound; all vtable deltas. Not reached: event
    // back-edge delivery.

    fn old_buy_attribute(c: &mut Cpu) {
        ssx3_ee::s01::f_00150c20__generated(c);
        record_result(c);
    }

    fn new_buy_attribute(c: &mut Cpu) {
        a_be_econ_int_buy_attribute(c);
        record_result(c);
    }

    fn jump_hook(c: &mut Cpu, pc: u32, start: u32, end: u32) {
        let n = c.bus.read32(CFG_JUMP_COUNT);
        c.bus.write32(CFG_JUMP_COUNT, n.wrapping_add(1));
        let at = JOURNAL + 0xd0 + 12 * n;
        c.bus.write32(at, pc);
        c.bus.write32(at + 4, start);
        c.bus.write32(at + 8, end);
        c.pc = 0xdead_0001;
    }

    #[test]
    fn be_econ_int_buy_attribute_boundary() {
        const OBJ: u32 = F + 0x30000;
        const VT: u32 = F + 0x31000;
        const JUMP_TARGETS: [u32; 7] = [
            BE_ATTR_JMP_0,
            BE_ATTR_JMP_1,
            BE_ATTR_JMP_2,
            BE_ATTR_JMP_3,
            BE_ATTR_JMP_4,
            BE_ATTR_JMP_5,
            BE_ATTR_JMP_6,
        ];
        fakes::boundary(old_buy_attribute, new_buy_attribute, 360, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_0c20);
            c.hooks.jump_out = jump_hook;
            for (i, target) in JUMP_TARGETS.into_iter().enumerate() {
                put32(c, BE_ATTR_JUMP_TABLE + 4 * i as u32, target);
            }
            let case = seed % 12;
            let force_unwind = seed % 11 == 10;
            let unwind_want = (seed / 11) % 3;
            let human_full: u64 = if force_unwind {
                0
            } else {
                match case {
                    0 => 0,
                    1 => 1,
                    2 => 0,
                    3 => 1,
                    4 => 2,
                    5 => 0,
                    6 => 1u64 << 32 | 1,
                    7 => 1u64 << 63 | 1,
                    8 => 0,
                    9 => 1,
                    10 => 0,
                    _ => 1,
                }
            };
            let ch = (r.next_u32() % 6) as u32;
            let attr_full: u64 = if force_unwind {
                0
            } else {
                match case {
                    4 => (r.next_u32() % 2 + 2) as u64,
                    5 => 7 + (r.next_u32() % 2) as u64,
                    6 => 2,
                    7 => 0,
                    8 => 1u64 << 32 | 2,
                    9 => 0,
                    10 => 3,
                    11 => 4,
                    _ => (r.next_u32() % 7) as u64,
                }
            };
            let rec = ECON_DB
                .wrapping_add(ch.wrapping_mul(ECON_CHAR_STRIDE))
                .wrapping_add((human_full as u32).wrapping_mul(ECON_RIDER_STRIDE));
            fill(c, &mut r, rec + 0xb80, 0x140 / 4);
            let level = if force_unwind {
                10u8
            } else {
                match (seed / 12) % 8 {
                    0 => 0u8,
                    1 => 3,
                    2 => 10,
                    3 => 40,
                    4 => 54,
                    5 => 55,
                    6 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                }
            };
            if attr_full >= 7 {
                c.bus.write8(
                    0,
                    if case == 5 && seed % 2 == 0 {
                        55
                    } else {
                        level
                    },
                );
            } else {
                let a = attr_full as u32;
                c.bus.write8(rec + ECON_STAT_BYTES + a, level);
                for i in 0..7u32 {
                    if i != a {
                        c.bus
                            .write8(rec + ECON_STAT_BYTES + i, (r.next_u32() & 0xff) as u8);
                    }
                }
            }
            let cost = if force_unwind {
                100u64
            } else {
                match (seed / 12) % 5 {
                    0 => 0u64,
                    1 => 100u64,
                    2 => 0x0000_0000_ffff_ffff,
                    3 => 1u64 << 32 | 5,
                    _ => full64(&mut r),
                }
            };
            let money = if force_unwind {
                1000u32
            } else {
                match (seed / 12) % 4 {
                    0 => 0u32,
                    1 => cost as u32,
                    2 => (cost as u32).wrapping_sub(1),
                    _ => (cost as u32).wrapping_add(5000),
                }
            };
            put32(c, rec + ECON_MONEY, money);
            put64(c, CFG_COST, cost);
            put64(c, CFG_OBJ, high_bits(&mut r, seed / 2) | OBJ as u64);
            put64(c, CFG_ANSWER_A, 0x0000_0000_0000_00a5);
            put32(c, OBJ + CHAR_IFACE_VTABLE, VT);
            let delta = match (seed / 4) % 5 {
                0 => 0i32,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                _ => (r.next_u32() as i16 as i32) & !3,
            };
            c.bus.write16(VT + CHAR_IFACE_SLOT, delta as i16 as u16);
            put32(
                c,
                VT + CHAR_IFACE_SLOT + 4,
                BE_APPLY_DEFAULT_CHAR_PROFILE_BOLTS,
            );
            // Unknown jump-table target for case 11: a valid attribute slot is overwritten.
            let jump_out = case == 11 && !force_unwind;
            if jump_out {
                let slot = attr_full as u32;
                put32(c, BE_ATTR_JUMP_TABLE + 4 * slot, 0x0015_0f00);
            }
            let unwind = if force_unwind { unwind_want } else { u32::MAX };
            put32(c, CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed / 5) | (F + 0x32000) as u64;
            c.g[A1][0] = human_full;
            c.g[A2][0] = ch as u64;
            c.g[A3][0] = attr_full;
        });
    }

    // --- BERewardInt_GetEventRewardPoints. ----------------------------------------------------
    // Branches reached: place low-32 in 6..11 vs 12/5/0/0xffff_ffff/high-word variants; medal
    // 0/1/2/3/4/negative/high-word; GetInstance, GetInterface and GetSpecialEventScore unwound;
    // prize table keys matched at first/middle/last/duplicate entries and unmatched (whole
    // 64-bit key comparisons incl. negative sign-extended and high-word mismatch); prize words
    // scaled with signed 32-bit multiply/wrap. Not reached: event back-edge delivery.

    fn old_reward_points(c: &mut Cpu) {
        ssx3_ee::s01::f_00151040__generated(c);
        record_result(c);
    }

    fn new_reward_points(c: &mut Cpu) {
        a_be_reward_int_get_event_reward_points(c);
        record_result(c);
    }

    #[test]
    fn be_reward_int_get_event_reward_points_boundary() {
        const KEYS: [u32; 17] = [
            0x1111,
            0x2222,
            0x3333,
            0x8000_0000,
            0x4444,
            0x5555,
            0x5555,
            0x6666,
            0x7777,
            0x8888,
            0x9999,
            0xaaaa,
            0x5555,
            0xbbbb,
            0xcccc,
            0xdddd,
            0xeeee,
        ];
        const PRIZES: [[u32; 4]; 17] = [
            [10, 20, 30, 40],
            [1, 2, 3, 4],
            [0x7fff_ffff, 0x8000_0000, 0xffff_ffff, 0x0001_0000],
            [100, 200, 300, 400],
            [11, 22, 33, 44],
            [5, 6, 7, 8],
            [9, 10, 11, 12],
            [13, 14, 15, 16],
            [17, 18, 19, 20],
            [21, 22, 23, 24],
            [25, 26, 27, 28],
            [29, 30, 31, 32],
            [33, 34, 35, 36],
            [37, 38, 39, 40],
            [41, 42, 43, 44],
            [45, 46, 47, 48],
            [49, 50, 51, 52],
        ];
        fakes::boundary(old_reward_points, new_reward_points, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_1040);
            for i in 0..REWARD_EVENT_COUNT {
                let entry = REWARD_EVENT_TABLE.wrapping_add(REWARD_EVENT_STRIDE * i);
                put32(c, entry, KEYS[i as usize]);
                for j in 0..4u32 {
                    put32(c, entry + 4 + 4 * j, PRIZES[i as usize][j as usize]);
                }
            }
            let key_case = (seed / 4) % 7;
            let key = match key_case {
                0 => 0xdead_beefu64,
                1 => KEYS[0] as u64,
                2 => KEYS[16] as u64,
                3 => KEYS[5] as u64,
                4 => sx(KEYS[3]),
                5 => 1u64 << 32 | KEYS[0] as u64,
                _ => (KEYS[3] as u64) | 0x0000_0001_0000_0000,
            };
            let medal = match (seed / 28) % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => 0xffff_ffff,
                6 => u64::MAX,
                _ => 1u64 << 32 | 1,
            };
            let place = match (seed % 4) % 4 {
                0 => 6 + (r.next_u32() % 6) as u64,
                1 => [12u64, 5, 0, 0xffff_ffff][(r.next_u32() % 4) as usize],
                2 => 1u64 << 32 | 7,
                _ => 0xdead_beef_0000_000bu64,
            };
            let place_rel = sx((place as u32).wrapping_sub(6)) as u64;
            let special = place_rel < 6;
            let calls = if special { 3 } else { 2 };
            let unwind = if seed % 11 == 10 {
                (seed / 11) % calls
            } else {
                u32::MAX
            };
            put64(c, CFG_BE, high_bits(&mut r, seed / 2) | 0x004a_6ca8);
            put64(
                c,
                CFG_IFACE,
                high_bits(&mut r, seed / 3) | (F + 0x30000) as u64,
            );
            put64(c, CFG_SCORE, full64(&mut r));
            put64(c, CFG_ANSWER_A, 0x55aa);
            put32(c, CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed / 5) | (F + 0x31000) as u64;
            c.g[A1][0] = medal;
            c.g[A2][0] = key;
            c.g[A3][0] = place;
        });
    }

    // --- BE_ApplyBoltDependencies. ------------------------------------------------------------
    // Real `Bolts_FindTable2EntriesByFlag` over a small table-2 (its entry is dropped from the
    // old log: the typed side calls the Rust function). Branches reached: no links (want lane
    // mismatch or no matching entry), links without target (-1), with condition item (absent
    // lookup, owned/unowned against the wanted value, condition -1), target item owned equal to
    // the link (skipped when owned; unowned and off: bolt-index lookup found/not found, definition
    // flag 8 clear (skip) / set), target `id` itself (flag set / clear, item address 0 touches
    // address 2) and another bolt (equip answer zero returns 0, nonzero continues), the
    // noncanonical `id` lane, and each fake call unwound; the lookup typed (half of the seeds)
    // or guest halfwords. Not reached: none.

    fn old_apply_dependencies(c: &mut Cpu) {
        ssx3_ee::s01::f_00151ef0__generated(c);
        record_result(c);
    }

    fn new_apply_dependencies(c: &mut Cpu) {
        a_be_apply_bolt_dependencies(c);
        record_result(c);
    }

    fn map_drop_find_table2(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0014_db40 {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    #[test]
    fn be_apply_bolt_dependencies_boundary() {
        const DBX: u32 = F + 0x18000;
        const LOOKUP: u32 = F + 0x12000;
        const TABLE2: u32 = F + 0x1a000;
        const DEFS: u32 = F + 0x1c000;
        fakes::boundary_mapped(
            old_apply_dependencies,
            new_apply_dependencies,
            400,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_1ef0);
                fill(c, &mut r, PROFILE, 0x400);
                for i in 0..0x400u32 {
                    put32(c, DBX + 4 * i, 0);
                }
                for i in 0..0x80u32 {
                    put32(c, DEFS + 4 * i, r.next_u32() & 8);
                }
                put32(c, DBX + 8, TABLE2);
                put32(c, DBX + DB_DEFS, DEFS);
                let kind = (seed % 4) as u8;
                c.bus.write8(PROFILE + PROFILE_KIND, kind);
                put32(c, PROFILE + PROFILE_LOOKUP, LOOKUP);
                // Bolts 0..3: lookup index (or -1), item id and flags (owned bit random).
                for i in 0..4u32 {
                    let idx: u16 = if (seed / 3 + i) % 5 == 0 {
                        0xffff
                    } else {
                        i as u16
                    };
                    c.bus.write16(LOOKUP + 2 * i, idx);
                    c.bus.write16(PROFILE + PROFILE_ITEMS + 4 * i, i as u16);
                    let owned = ((seed / 5).wrapping_add(i * 7) & 1) as u16 * 0x10;
                    c.bus
                        .write16(PROFILE + PROFILE_ITEMS + 4 * i + ITEM_FLAGS, owned | 0x2);
                }
                let id = ((seed / 7) % 4) as u64;
                let on = ((seed / 11) % 2) as u64;
                let nlinks = (seed % 5) as u32;
                // Group `kind`: `nlinks` matching links first, then one entry of another key.
                put32(c, DBX + 0x20c + 4 * kind as u32, nlinks + 1);
                put32(c, DBX + 0x284 + 4 * kind as u32, 0);
                for i in 0..(nlinks + 1) {
                    let e = TABLE2 + LINK_STRIDE * i;
                    for k in 0..LINK_STRIDE {
                        c.bus.write8(e + k, 0);
                    }
                    if i < nlinks {
                        c.bus.write16(e + 2, id as u16);
                        c.bus.write8(e + 1, on as u8);
                        let target: u16 =
                            [0xffff, id as u16, 0, 1, 2, 3][((seed / 13 + i * 3) % 6) as usize];
                        let cond: u16 =
                            [0xffff, 0xffff, 0, 1, 2, 3][((seed / 17 + i) % 6) as usize];
                        c.bus
                            .write8(e + LINK_COND_VALUE, ((seed / 19 + i) & 1) as u8);
                        c.bus.write16(e + LINK_COND_ID, cond);
                        c.bus.write8(e + LINK_ON, ((seed / 23 + i) & 1) as u8);
                        c.bus.write16(e + LINK_TARGET, target);
                    } else {
                        c.bus.write16(e + 2, 9);
                    }
                }
                put64(c, CFG_DB, DBX as u64 | high_bits(&mut r, seed / 2));
                let find = [u64::MAX, 0, 1, 3][(seed % 4) as usize];
                put64(c, CFG_FIND_INDEX, find);
                put64(
                    c,
                    CFG_SET_EQUIPPED,
                    [1u64, 1, 0, 1u64 << 32][((seed / 29) % 4) as usize],
                );
                put32(
                    c,
                    CFG_UNWIND,
                    if seed % 9 == 8 {
                        (seed / 9) % 4
                    } else {
                        u32::MAX
                    },
                );
                let id_lane = if seed % 13 == 12 {
                    id | 0x1_0000_0000
                } else {
                    id
                };
                let on_lane = if seed % 17 == 16 {
                    on | 0x1_0000_0000
                } else {
                    on
                };
                c.g[A0][0] = high_bits(&mut r, seed / 5) | PROFILE as u64;
                c.g[A1][0] = id_lane;
                c.g[A2][0] = on_lane;
                c.g[A3][0] = full64(&mut r);
                // Half of the seeds read the lookup from a live typed map (32 slots).
                if (seed / 31) % 2 == 1 {
                    c.note_block(LOOKUP, 0x40);
                    adopt_profile_bolts_map(c, LOOKUP);
                }
            },
            map_drop_find_table2,
            &[],
        );
    }

    // --- BE_ValidateExclusiveBolts. -----------------------------------------------------------
    // Branches reached: count zero and negative (sign-extended -1) early return, loop over
    // definitions with non-exclusive/exclusive flags, missing lookup index (-1 -> null item
    // reads lhu(2)), item owned bit clear/set, ApplyBoltDependencies result zero/high-only
    // nonzero/negative nonzero, second definition after a skipped one, two applicable
    // definitions, every call unwound (GetDB, GetCharBoltCount, GetCharBolts, first/second
    // ApplyBoltDependencies), whole-64 profile/db/kind/id/changed lanes journaled; the lookup
    // typed (half of the seeds) or guest halfwords. Not reached: event back-edge delivery.

    fn old_validate_exclusive(c: &mut Cpu) {
        ssx3_ee::s01::f_001520e8__generated(c);
        record_result(c);
    }

    fn new_validate_exclusive(c: &mut Cpu) {
        a_be_validate_exclusive_bolts(c);
        record_result(c);
    }

    #[test]
    fn be_validate_exclusive_bolts_boundary() {
        const BOLTS: u32 = F + 0x14000;
        const LOOKUP: u32 = F + 0x12000;
        const CHANGED: u32 = F + 0x10800;
        const DB: u32 = F + 0x16000;
        fakes::boundary(
            old_validate_exclusive,
            new_validate_exclusive,
            300,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_20e8);
                fill(c, &mut r, PROFILE, 0x400);
                fill(c, &mut r, BOLTS, 4 * BOLT_DEF_STRIDE / 4);
                fill(c, &mut r, LOOKUP, 0x40 / 4);
                put32(c, PROFILE + PROFILE_LOOKUP, LOOKUP);
                c.bus.write8(PROFILE + PROFILE_KIND, (seed * 37) as u8);
                put32(c, CHANGED, 0xdead_beef);
                let variant = seed / 6;
                let (count_full, apply_ret, defs) = match seed % 6 {
                    0 => (0u64, 1u64, 0u32),
                    1 => (u64::MAX, 1, 0),
                    2 => {
                        put32(c, BOLTS + BOLT_DEF_FLAGS, 0);
                        (1u64, 1, 1)
                    }
                    3 => {
                        put32(c, BOLTS + BOLT_DEF_ID, 0);
                        put32(c, BOLTS + BOLT_DEF_FLAGS, BOLT_DEF_EXCLUSIVE as u32);
                        c.bus.write16(LOOKUP, 0xffff);
                        (1u64, 1, 1)
                    }
                    4 => {
                        put32(c, BOLTS + BOLT_DEF_ID, 0);
                        put32(c, BOLTS + BOLT_DEF_FLAGS, BOLT_DEF_EXCLUSIVE as u32);
                        c.bus.write16(LOOKUP, 0);
                        c.bus.write16(PROFILE + PROFILE_ITEMS + ITEM_FLAGS, 0);
                        let ret = match variant % 4 {
                            0 => 1,
                            1 => 0,
                            2 => 1u64 << 32,
                            _ => u64::MAX,
                        };
                        (1u64, ret, 1)
                    }
                    _ => {
                        if variant % 2 == 0 {
                            for i in 0..2u32 {
                                put32(c, BOLTS + BOLT_DEF_STRIDE * i + BOLT_DEF_ID, i as u32);
                                put32(
                                    c,
                                    BOLTS + BOLT_DEF_STRIDE * i + BOLT_DEF_FLAGS,
                                    BOLT_DEF_EXCLUSIVE as u32,
                                );
                                c.bus.write16(LOOKUP + 2 * i as u32, i as u16);
                                c.bus
                                    .write16(PROFILE + PROFILE_ITEMS + 4 * i + ITEM_FLAGS, 0x10);
                            }
                            let ret = if variant % 4 == 1 {
                                0
                            } else {
                                1 | (variant as u64 >> 3)
                            };
                            (2u64, ret, 2)
                        } else {
                            put32(c, BOLTS + BOLT_DEF_FLAGS, 0);
                            put32(c, BOLTS + BOLT_DEF_STRIDE + BOLT_DEF_ID, 0);
                            put32(
                                c,
                                BOLTS + BOLT_DEF_STRIDE + BOLT_DEF_FLAGS,
                                BOLT_DEF_EXCLUSIVE as u32,
                            );
                            c.bus.write16(LOOKUP, 0);
                            c.bus.write16(PROFILE + PROFILE_ITEMS + ITEM_FLAGS, 0x10);
                            (2u64, 1, 2)
                        }
                    }
                };
                let max_calls = match seed % 6 {
                    0 | 1 | 2 | 3 => 3u32,
                    4 => 4,
                    _ => {
                        if defs == 2 && variant % 2 == 0 && apply_ret != 0 {
                            5
                        } else {
                            4
                        }
                    }
                };
                let unwind = if variant % 7 == 6 {
                    (variant / 7) % max_calls
                } else {
                    u32::MAX
                };
                put64(c, CFG_DB, high_bits(&mut r, seed / 2) | DB as u64);
                put64(c, CFG_COUNT, count_full);
                put64(c, CFG_BOLTS, high_bits(&mut r, seed / 3) | BOLTS as u64);
                put64(c, CFG_APPLY_RET, apply_ret);
                put64(c, CFG_ANSWER_A, 0x1234);
                put32(c, CFG_UNWIND, unwind);
                c.g[A0][0] = high_bits(&mut r, seed / 5) | PROFILE as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 7) | CHANGED as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // Half of the seeds read the lookup from a live typed map (32 slots).
                if seed % 4 >= 2 {
                    c.note_block(LOOKUP, 0x40);
                    adopt_profile_bolts_map(c, LOOKUP);
                }
            },
        );
    }
}
