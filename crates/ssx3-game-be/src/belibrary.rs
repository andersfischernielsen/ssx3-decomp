//! `belibrary` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-belibrary-1`): the bolt-DB loader/teardown and indexing helpers, the score-type and
//! rider-by-profile lookups, the rider profile/character/bolt-state getters and the equipped-flag
//! save/sum/unlock helpers from `src/be/belibrary.cpp`.
//!
//! The bolt database (`0x4a6750`), the per-profile records (`0x4a6ca8`, rider stride `0x9b50`,
//! character stride `0xf88`, key table at `+0x288`, flag entries at `+0x290`), the bolt entries
//! (`0x38` bytes, key at `+4`, value at `+0xc`, scale field at `+0xe`), the rider/character
//! tables (`0x5305b0`, `0x535b20`, stride `0x1c`, profile word at `+0x10`), the score-type map
//! (`0x45a2f8`, 16-byte rows, keys at `+0`/`+8`, types at `+4`/`+0xc`) and the high-score table
//! (`0x535c18`, stride `0x64`) stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), so the
//! call logs match the generated bodies' (same-unit calls included). Whole incoming lanes that
//! the old bodies compare or forward (`self`, `rider`, `character`, `key`, `profile`, `free`) are
//! kept whole; addresses and fields use the low word. Event back-edge checks are kept in the
//! loops (not in `BEBoltInt_SumEquippedBoltValue`'s); native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due. The profile's key table (`+0x288`, the "Profile
//! Bolts Map") is typed state, read through `ssx3_game_base::profile_bolts`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult`
//! LO/HI leftovers, stale argument registers for callees that ignore them, and the old
//! `BEBoltInt_UnlockBolt` frame slot that spills `t0` (the typed body keeps the low-word flag in a
//! Rust local).
//!
//! `BEBoltInt_GetRiderBoltStates` (0x0014ae60) takes the rider's profile and character from the
//! owned core `rider_profile_and_char_value` (the `BEBoltInt_GetRiderProfileAndChar` body without
//! its out-pointer store) and calls the typed `be_bolt_int_get_bolt_states` directly: no stack
//! word is lent to a register-level callee. No kernel services are used by the converted bodies.

use crate::abi::ret;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::profile_bolts::bolt_slot;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLTS_FREE_DB: u32 = 0x0014_d240;
const BOLTS_READ_FILE: u32 = 0x0014_be70;
const BOLTS_INDEX_BOLTS: u32 = 0x0014_c2b0;
const BOLTS_INDEX_TABLE2: u32 = 0x0014_c320;
const BOLTS_INDEX_TABLE3: u32 = 0x0014_c3c8;
const BOLTS_INDEX_TABLE4: u32 = 0x0014_c488;
const BE_GET_EVENT_RECORD_INDEX: u32 = 0x0014_ab68;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BEBOLTINT_GET_RIDER_PROFILE: u32 = 0x0014_ac50;
const BEBOLTINT_GET_RIDER_CHARACTER: u32 = 0x0014_ac30;
const BE_GET_CHAR_PROFILE_DATA: u32 = 0x0014_ad28;
const EA_MEM_COPY: u32 = 0x003e_6574;
const EA_MEM_SET: u32 = 0x003e_6448;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_SET_CHAR_PROFILE_BOLT_OWNED: u32 = 0x0015_1c48;
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_FIND_BOLT_INDEX: u32 = 0x0014_d448;
const BE_RIDER_BOLT_UNLOCK_FREE: u32 = 0x0015_0928;
const BE_RIDER_BOLT_UNLOCK_PAID: u32 = 0x0015_0b48;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004A6750`: the bolt DB header passed to the count/array getters.
const BOLT_DB: u32 = 0x004a_6750;
/// `D_004A6CA8`: per-profile character records.
const BOLT_LIB_BASE: u32 = 0x004a_6ca8;
const PROFILE_SLOT_STRIDE: u32 = 0x9b50;
const PROFILE_CHAR_STRIDE: u32 = 0xf88;
const PROFILE_KEY_TABLE: u32 = 0x288;
const PROFILE_COUNT: u32 = 0x28c;
const PROFILE_ENTRIES: u32 = 0x290;
const PROFILE_ENTRY_SIZE: u32 = 0x04;
const PROFILE_ENTRY_FLAGS: u32 = 0x02;
const PROFILE_FLAG_OWNED: u16 = 0x10;
const PROFILE_FLAG_ACTIVE: u16 = 0x04;

/// `sBEEntry38` fields (0x38 bytes).
const BOLT_STRIDE: u32 = 0x38;
const BOLT_KEY: u32 = 0x04;
const BOLT_VALUE: u32 = 0x0c;
const BOLT_SCALE: u32 = 0x0e;

/// `sBELibTables` header fields.
const DB_ENTRIES: u32 = 0x04;
const DB_LOADED: u32 = 0x10;
const GROUP_COUNT: u32 = 0x2c;
const GROUP_FIRST: u32 = 0xa4;
const GROUP_SLOT_INDEX: u32 = 0x4dc;

/// Character index table headers.
const TABLE2_COUNT: u32 = 0x20;
const TABLE2_ENTRIES: u32 = 0x08;
const TABLE2_GROUP_COUNT: u32 = 0x20c;
const TABLE2_GROUP_FIRST: u32 = 0x284;
const TABLE2_STRIDE: u32 = 0x0c;
const TABLE3_COUNT: u32 = 0x24;
const TABLE3_ENTRIES: u32 = 0x0c;
const TABLE3_GROUP_COUNT: u32 = 0x2fc;
const TABLE3_GROUP_FIRST: u32 = 0x374;
const TABLE3_STRIDE: u32 = 0x08;
const TABLE4_COUNT: u32 = 0x28;
const TABLE4_ENTRIES: u32 = 0x10;
const TABLE4_GROUP_COUNT: u32 = 0x3ec;
const TABLE4_GROUP_FIRST: u32 = 0x464;
const TABLE4_STRIDE: u32 = 0x08;

/// `BoltsDB` header words cleared by `Bolts_InitDB`.
const DB_HEADER_WORDS: u32 = 0x2c;
/// Header words cleared by `Bolts_FreeDB` (the sub-block memset covers `0x2c`).
const FREE_DB_HEAD: [u32; 9] = [0x4, 0x8, 0xc, 0x10, 0x14, 0x1c, 0x20, 0x24, 0x28];
/// The eleven 0x78-byte sub-blocks cleared by `Bolts_FreeDB`.
const BOLT_SUB_BLOCKS: [u32; 11] = [
    0x02c, 0x0a4, 0x11c, 0x194, 0x20c, 0x284, 0x2fc, 0x374, 0x3ec, 0x464, 0x4dc,
];

/// `gp - 0x1f28`: the lazily built `BEBoltInt` singleton word.
const GP_BOLT_INSTANCE: u32 = 0x1f28;
/// The `BEBoltInt` allocation: size 0x10, allocation tag `0x460000 - 0x5bf8`, interface
/// vtable `0x460000 - 0x5178`.
const BOLT_INSTANCE_SIZE: u32 = 0x10;
const NEW_TAG_BOLT_INTERFACE: u32 = 0x45_a408;
const INTERFACE_VTABLE: u32 = 0x45_ae88;
const INSTANCE_ACTIVE: u32 = 0x08;
const INSTANCE_VTABLE: u32 = 0x0c;

/// Rider -> character id table (`0x005305b0`) and the character records (`0x00535b20`, stride
/// 0x1c, profile word at +0x10 whose low bit is the profile id).
const BE_RIDER_CHARACTER_IDS: u32 = 0x0053_05b0;
const BE_CHARACTERS: u32 = 0x0053_5b20;
const BE_CHARACTER_STRIDE: u32 = 0x1c;
const BE_CHARACTER_PROFILE: u32 = 0x10;

/// Score-type map (`0x0045a2f8`, 16-byte rows of `{key, type}` pairs) and high-score table
/// (`0x00535c18`, 0x64-byte records).
const SCORE_TYPE_MAP: u32 = 0x0045_a2f8;
const HIGH_SCORES: u32 = 0x0053_5c18;
const HIGH_SCORE_STRIDE: u32 = 0x64;
const NO_SCORE_TYPE: u32 = 26;

/// Loop heads for the event back-edge checks.
const FIND_RIDER_HEAD: u32 = 0x0014_a148;
const EVENT_RECORD_SCAN_HEAD: u32 = 0x0014_abb8;
const LOAD_DB_FLAG_HEAD: u32 = 0x0014_c748;
const LOAD_DB_INNER_HEAD: u32 = 0x0014_c728;
const LOAD_DB_OUTER_HEAD: u32 = 0x0014_c718;
const SAVE_FLAGS_HEAD: u32 = 0x0014_aee0;
const UNLOCK_LOOP_HEAD: u32 = 0x0014_b620;
const INDEX_BOLTS_HEAD: u32 = 0x0014_c2d0;
const INDEX_TABLE2_HEAD: u32 = 0x0014_c368;
const INDEX_TABLE3_HEAD: u32 = 0x0014_c428;
const INDEX_TABLE4_HEAD: u32 = 0x0014_c4e8;
const FIND_BOLT_INDEX_HEAD: u32 = 0x0014_d490;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// `scale10_14B560(field)`: positive signed halfwords are multiplied by ten (low word,
/// sign-extended), non-positive values are returned sign-extended unchanged.
fn scale10(field: u64) -> u64 {
    if (field as i64) > 0 {
        sx((field as u32).wrapping_mul(10))
    } else {
        field
    }
}

// --- Bolts_LoadDB (0x0014c6a0). ----------------------------------------------------------------

/// `void* Bolts_LoadDB(Bolts* self)` (0x14c6a0): when the loaded/table flag at `+0x10` is clear,
/// remember whether `+4` was zero, run free/read/index(1..4), and unless `+4` was zero set bit
/// `0x10` from bit `0x4` on every flag entry of the 3 x 10 profile records. Returns the old
/// epilogue's `v0`: the loaded word on the early path, the fourth index call's `v0` when the
/// flag sweep is skipped, and zero when the sweep runs.
pub fn bolts_load_db(c: &mut Cpu, self_: u64) -> R<u64> {
    let this = self_ as u32;
    let loaded = c.lw(this.wrapping_add(DB_LOADED));
    if loaded != 0 {
        return Ok(loaded);
    }
    let none = c.lw(this.wrapping_add(DB_ENTRIES)) == 0;
    let _ = call_full(c, BOLTS_FREE_DB, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_READ_FILE, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_BOLTS, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_TABLE2, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BOLTS_INDEX_TABLE3, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    let index4 = call_full(c, BOLTS_INDEX_TABLE4, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    if none {
        return Ok(index4);
    }
    for slot in 0..3u32 {
        for ch in 0..10u32 {
            let record = BOLT_LIB_BASE
                .wrapping_add(slot.wrapping_mul(PROFILE_SLOT_STRIDE))
                .wrapping_add(ch.wrapping_mul(PROFILE_CHAR_STRIDE));
            let count = c.lw(record.wrapping_add(PROFILE_COUNT));
            if (count as i64) > 0 {
                let mut remaining = count as u32;
                let mut entry = record.wrapping_add(PROFILE_ENTRIES);
                while remaining != 0 {
                    let flags = c.lhu(entry.wrapping_add(PROFILE_ENTRY_FLAGS)) as u32;
                    let next = if flags & PROFILE_FLAG_ACTIVE as u32 != 0 {
                        flags | PROFILE_FLAG_OWNED as u32
                    } else {
                        flags & !(PROFILE_FLAG_OWNED as u32)
                    };
                    c.sh(entry.wrapping_add(PROFILE_ENTRY_FLAGS), next as u64);
                    remaining = remaining.wrapping_sub(1);
                    entry = entry.wrapping_add(PROFILE_ENTRY_SIZE);
                    if remaining != 0 && event_due(c) {
                        deliver_event_here(c, LOAD_DB_FLAG_HEAD);
                    }
                }
            }
            if ch < 9 && event_due(c) {
                deliver_event_here(c, LOAD_DB_INNER_HEAD);
            }
        }
        if slot < 2 && event_due(c) {
            deliver_event_here(c, LOAD_DB_OUTER_HEAD);
        }
    }
    Ok(0)
}

// --- BE_FindRiderByProfile (0x0014a130). -------------------------------------------------------

/// `int BE_FindRiderByProfile(int profile)` (0x14a130): the index 0..5 of the first rider whose
/// character record has the profile bit, or whole-register `-1`.
pub fn be_find_rider_by_profile(c: &mut Cpu, profile: u64) -> u64 {
    for i in 0..6u32 {
        let character = c.lw(BE_RIDER_CHARACTER_IDS.wrapping_add(i.wrapping_shl(2)));
        let entry =
            BE_CHARACTERS.wrapping_add((character as u32).wrapping_mul(BE_CHARACTER_STRIDE));
        let word = c.lw(entry.wrapping_add(BE_CHARACTER_PROFILE)) & 1;
        if word == profile {
            return i as u64;
        }
        if i + 1 < 6 && event_due(c) {
            deliver_event_here(c, FIND_RIDER_HEAD);
        }
    }
    u64::MAX
}

// --- BEScoreInt_GetHighScoreTable (0x0014ab20). ----------------------------------------------

/// `int* BEScoreInt_GetHighScoreTable(int location, int event)` (0x14ab20): map the pair to its
/// score type, null for `26`, otherwise the `0x64`-byte high-score record at `0x535c18`.
pub fn be_score_int_get_high_score_table(c: &mut Cpu, location: u64, event: u64) -> R<u32> {
    let ty = call_full(
        c,
        BE_GET_EVENT_RECORD_INDEX,
        [location, event, 0, 0, 0, 0, 0, 0],
    )?;
    if ty == NO_SCORE_TYPE as u64 {
        return Ok(0);
    }
    Ok(HIGH_SCORES.wrapping_add((ty as u32).wrapping_mul(HIGH_SCORE_STRIDE)))
}

// --- BE_GetEventRecordIndex (0x0014ab68). -----------------------------------------------------

/// `int BE_GetEventRecordIndex(int location, int event)` (0x14ab68): the score type for the
/// event, 26 when unknown: events 6..8 return `event-6`, 9..11 return `event-9+3`, else the
/// location's two `{key, type}` rows are scanned.
pub fn be_get_event_record_index(c: &mut Cpu, location: u64, game_event: u64) -> u32 {
    if (location as i64) >= 17 {
        return NO_SCORE_TYPE;
    }
    let a2 = sx((game_event as u32).wrapping_sub(6));
    if a2 < 3 {
        return a2 as u32;
    }
    let b9 = sx((game_event as u32).wrapping_sub(9));
    if b9 < 3 {
        return a2 as u32;
    }
    let mut at = (location as u32)
        .wrapping_shl(4)
        .wrapping_add(SCORE_TYPE_MAP);
    for i in 0..2u32 {
        if c.lw(at) == game_event {
            return c.lw(at.wrapping_add(4)) as u32;
        }
        at = at.wrapping_add(8);
        if i == 0 && event_due(c) {
            deliver_event_here(c, EVENT_RECORD_SCAN_HEAD);
        }
    }
    NO_SCORE_TYPE
}

// --- BEBoltInt_GetInstance (0x0014abe0). ----------------------------------------------------

/// `BEBoltInt* BEBoltInt_GetInstance(void)` (0x14abe0): the `gp-0x1f28` singleton, allocated
/// with tag `0x45a408` and initialised with inactive flag and the interface vtable.
pub fn be_bolt_int_get_instance(c: &mut Cpu) -> R<u32> {
    let slot = gp(c).wrapping_sub(GP_BOLT_INSTANCE);
    let have = c.lw(slot);
    if have != 0 {
        return Ok(have as u32);
    }
    let mem = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            BOLT_INSTANCE_SIZE as u64,
            sx(NEW_TAG_BOLT_INTERFACE),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let at = mem as u32;
    c.sw(at.wrapping_add(INSTANCE_ACTIVE), 0);
    c.sw(at.wrapping_add(INSTANCE_VTABLE), INTERFACE_VTABLE as u64);
    c.sw(slot, mem);
    Ok(c.lw(slot) as u32)
}

// --- BEBoltInt_GetRiderCharacter (0x0014ac30). ------------------------------------------------

/// `BEBoltInt_GetRiderCharacter(self, rider)` (0x14ac30): forwards `a0` unchanged to
/// `BE_GetRiderCharacter` (the callee reads `a0`) and returns its whole result.
pub fn beb_bolt_int_get_rider_character(c: &mut Cpu, rider: u64) -> R<u64> {
    call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])
}

// --- BEBoltInt_GetRiderProfile (0x0014ac50). --------------------------------------------------

/// `BEBoltInt_GetRiderProfile(self, rider)` (0x14ac50): forwards `a0` unchanged to
/// `BE_GetRiderProfile` (the callee reads `a0`) and returns its whole result.
pub fn beb_bolt_int_get_rider_profile(c: &mut Cpu, rider: u64) -> R<u64> {
    call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])
}

// --- BEBoltInt_GetRiderProfileAndChar (0x0014ac70). -------------------------------------------

/// `RiderProfile* BEBoltInt_GetRiderProfileAndChar(self, rider, Character** out)`
/// (0x14ac70): store the low word of the rider's character at `*out`, then return the rider's
/// profile (whole `v0`).
pub fn beb_bolt_int_get_rider_profile_and_char(c: &mut Cpu, rider: u64, out: u32) -> R<u64> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(out, character);
    call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])
}

/// Owned result of `BEBoltInt_GetRiderProfileAndChar`: the rider's whole profile result and the
/// low word of its character, for typed callers that need no out-pointer.
pub fn rider_profile_and_char_value(c: &mut Cpu, rider: u64) -> R<(u64, u32)> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    Ok((profile, character as u32))
}

// --- BEBoltInt_SetBoltStates (0x0014acb0). ---------------------------------------------------

/// `void BEBoltInt_SetBoltStates(self, slot, character, src)` (0x14acb0): copy `0x834` bytes
/// from `src` into the profile record's flag entries at `0x4a6ca8 + slot*0x9b50 +
/// character*0xf88 + 0x290`.
pub fn beb_bolt_int_set_bolt_states(c: &mut Cpu, slot: u32, character: u32, src: u64) -> R<u64> {
    let record = BOLT_LIB_BASE
        .wrapping_add(slot.wrapping_mul(PROFILE_SLOT_STRIDE))
        .wrapping_add(character.wrapping_mul(PROFILE_CHAR_STRIDE))
        .wrapping_add(PROFILE_ENTRIES);
    call_full(c, EA_MEM_COPY, [sx(record), src, 0x834, 0, 0, 0, 0, 0])
}

// --- BEBoltInt_GetRiderProfileData (0x0014ad50). ---------------------------------------------

/// `void BEBoltInt_GetRiderProfileData(self, rider)` (0x14ad50): resolve the rider's profile
/// and character through the two bolt-interface getters and return `BE_GetCharProfileData`
/// (`self`, profile, character) whole.
pub fn beb_bolt_int_get_rider_profile_data(c: &mut Cpu, self_: u64, rider: u64) -> R<u64> {
    let profile = call_full(c, BEBOLTINT_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(
        c,
        BEBOLTINT_GET_RIDER_CHARACTER,
        [rider, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        BE_GET_CHAR_PROFILE_DATA,
        [self_, profile, character, 0, 0, 0, 0, 0],
    )
}

// --- BEBoltInt_GetBoltStates (0x0014ae28). ---------------------------------------------------

/// `sBEFlagEntry* BEBoltInt_GetBoltStates(self, profile, character, int* out)` (0x14ae28):
/// store the profile record's count word at `*out` and return the sign-extended address of its
/// `0x290` entries (`0x4a6ca8 + profile*0x9b50 + character*0xf88 + 0x290`).
pub fn be_bolt_int_get_bolt_states(c: &mut Cpu, profile: u32, character: u32, out: u32) -> u32 {
    let record = BOLT_LIB_BASE
        .wrapping_add(profile.wrapping_mul(PROFILE_SLOT_STRIDE))
        .wrapping_add(character.wrapping_mul(PROFILE_CHAR_STRIDE));
    let count = c.lw(record.wrapping_add(PROFILE_COUNT));
    c.sw(out, count);
    sx(record.wrapping_add(PROFILE_ENTRIES)) as u32
}

// --- BEBoltInt_GetRiderBoltStates (0x0014ae60). ----------------------------------------------

/// `int* BEBoltInt_GetRiderBoltStates(self, rider, int* out)` (0x14ae60): the rider's profile and
/// character, then `BEBoltInt_GetBoltStates(self, profile, character, out)`; returns its entries
/// pointer. The character is a Rust value (no stack word).
pub fn beb_bolt_int_get_rider_bolt_states(c: &mut Cpu, rider: u64, out: u32) -> R<u32> {
    let (profile, character) = rider_profile_and_char_value(c, rider)?;
    Ok(be_bolt_int_get_bolt_states(
        c,
        profile as u32,
        character,
        out,
    ))
}

// --- BEBoltInt_SaveEquipFlags (0x0014aea8). --------------------------------------------------

/// `void BEBoltInt_SaveEquipFlags(unused, slot, character)` (0x14aea8): for each flag entry of
/// the profile record (stride 4, flags halfword at `+2`), set bit 2 when bit 4 is set and clear
/// it otherwise. Returns the old `v0`: the count word when the loop is skipped, otherwise the
/// last flags value written.
pub fn be_bolt_int_save_equip_flags(c: &mut Cpu, slot: u32, character: u32) -> u64 {
    let record = BOLT_LIB_BASE
        .wrapping_add(slot.wrapping_mul(PROFILE_SLOT_STRIDE))
        .wrapping_add(character.wrapping_mul(PROFILE_CHAR_STRIDE));
    let count = c.lw(record.wrapping_add(PROFILE_COUNT));
    if (count as i64) <= 0 {
        return count;
    }
    let mut remaining = count as u32;
    let mut entry = record.wrapping_add(PROFILE_ENTRIES);
    let mut last: u64;
    loop {
        let flags = c.lhu(entry.wrapping_add(PROFILE_ENTRY_FLAGS));
        let next = if flags & PROFILE_FLAG_OWNED as u64 != 0 {
            flags | PROFILE_FLAG_ACTIVE as u64
        } else {
            flags & !(PROFILE_FLAG_ACTIVE as u64)
        };
        c.sh(entry.wrapping_add(PROFILE_ENTRY_FLAGS), next);
        last = next;
        remaining = remaining.wrapping_sub(1);
        entry = entry.wrapping_add(PROFILE_ENTRY_SIZE);
        if remaining == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SAVE_FLAGS_HEAD);
        }
    }
    last
}

// --- BEBoltInt_SumEquippedBoltValue (0x0014b478). --------------------------------------------

/// `int BEBoltInt_SumEquippedBoltValue(unused, slot, character)` (0x14b478): sum the signed
/// `+0xc` values (32-bit wrapping) of the character's bolts whose profile flag entry (indexed
/// by the key table at `+0x288` through the bolt key at `+4`) has bit `0x10`. The key table is
/// the profile's "Profile Bolts Map", read through `ssx3_game_base::profile_bolts`.
pub fn be_bolt_int_sum_equipped_bolt_value(c: &mut Cpu, slot: u32, character: u64) -> R<u32> {
    let record = BOLT_LIB_BASE
        .wrapping_add(slot.wrapping_mul(PROFILE_SLOT_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(PROFILE_CHAR_STRIDE));
    let count = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [BOLT_DB as u64, character, 0, 0, 0, 0, 0, 0],
    )?;
    let bolts = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [BOLT_DB as u64, character, 0, 0, 0, 0, 0, 0],
    )?;
    if (count as i64) <= 0 {
        return Ok(0);
    }
    let key_table = c.lw(record.wrapping_add(PROFILE_KEY_TABLE)) as u32;
    let mut sum = 0u32;
    let mut remaining = count as u32;
    let mut bolt = bolts as u32;
    loop {
        let key = c.lh(bolt.wrapping_add(BOLT_KEY)) as i16;
        let index = bolt_slot(c, key_table, key as i32 as u32);
        let item = if index < 0 {
            0u32
        } else {
            record
                .wrapping_add(PROFILE_ENTRIES)
                .wrapping_add((index as u32).wrapping_shl(2))
        };
        let flags = c.lhu(item.wrapping_add(PROFILE_ENTRY_FLAGS)) as u32;
        remaining = remaining.wrapping_sub(1);
        if flags & PROFILE_FLAG_OWNED as u32 != 0 {
            let value = c.lh(bolt.wrapping_add(BOLT_VALUE)) as i32 as u32;
            sum = sum.wrapping_add(value);
        }
        if remaining == 0 {
            break;
        }
        bolt = bolt.wrapping_add(BOLT_STRIDE);
    }
    Ok(sx(sum) as u32)
}

// --- BEBoltInt_UnlockBolt (0x0014b560). ------------------------------------------------------

/// `void BEBoltInt_UnlockBolt(void* self, int rider, int chr, int key, int flag)` (0x14b560):
/// mark the character profile's bolt `key` owned, mark owned every bolt of the character whose
/// `scale10(+0xe)` equals `-key`, resolve the key's entry, then call the paid (`flag` low word
/// nonzero, with the entry's `scale10(+0xe)`) or free unlock tail on the interface. Returns
/// the whole `v0` of the tail call.
pub fn be_bolt_int_unlock_bolt(
    c: &mut Cpu,
    rider: u64,
    character: u64,
    key: u64,
    flag: u64,
) -> R<u64> {
    let instance = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let iface = call_full(
        c,
        BELIBRARY_GET_INTERFACE,
        [instance, 0xb, 0, 0, 0, 0, 0, 0],
    )?;
    let record = BOLT_LIB_BASE
        .wrapping_add((character as u32).wrapping_mul(PROFILE_CHAR_STRIDE))
        .wrapping_add((rider as u32).wrapping_mul(PROFILE_SLOT_STRIDE));
    let record_full = sx(record);
    let _ = call_full(
        c,
        BE_SET_CHAR_PROFILE_BOLT_OWNED,
        [record_full, key, 1, 0, 0, 0, 0, 0],
    )?;
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let bolts = call_full(c, BOLTS_GET_CHAR_BOLTS, [db, character, 0, 0, 0, 0, 0, 0])?;
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let count = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [db, character, 0, 0, 0, 0, 0, 0],
    )?;
    if (count as i64) > 0 {
        let mut remaining = count as u32;
        let mut bolt = bolts;
        let key_neg = sx(0u32.wrapping_sub(key as u32));
        loop {
            let field = c.lh((bolt as u32).wrapping_add(BOLT_SCALE));
            let scale = scale10(field);
            if scale != key_neg {
                remaining = remaining.wrapping_sub(1);
            } else {
                let bolt_key = c.lh((bolt as u32).wrapping_add(BOLT_KEY));
                let _ = call_full(
                    c,
                    BE_SET_CHAR_PROFILE_BOLT_OWNED,
                    [record_full, bolt_key, 1, 0, 0, 0, 0, 0],
                )?;
                remaining = remaining.wrapping_sub(1);
            }
            bolt = sx((bolt as u32).wrapping_add(BOLT_STRIDE));
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, UNLOCK_LOOP_HEAD);
            }
        }
    }
    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let index = call_full(
        c,
        BOLTS_FIND_BOLT_INDEX,
        [db, character, key, 0, 0, 0, 0, 0],
    )?;
    let entry = if (index as i64) >= 0 {
        let base = c.lw((db as u32).wrapping_add(DB_ENTRIES)) as u32;
        sx(base.wrapping_add((index as u32).wrapping_mul(BOLT_STRIDE)))
    } else {
        0
    };
    if (flag as u32) == 0 {
        call_full(
            c,
            BE_RIDER_BOLT_UNLOCK_FREE,
            [iface, rider, character, 0, 0, 0, 0, 0],
        )
    } else {
        let field = c.lh((entry as u32).wrapping_add(BOLT_SCALE));
        let scale = scale10(field);
        call_full(
            c,
            BE_RIDER_BOLT_UNLOCK_PAID,
            [iface, rider, character, scale, 0, 0, 0, 0],
        )
    }
}

// --- Bolts_IndexBoltsByChar (0x0014c2b0). ----------------------------------------------------

/// `void Bolts_IndexBoltsByChar(Bolts* self)` (0x14c2b0): count the bolts per character group
/// byte and remember each group's first index. Returns the old `v0`: the count word when the
/// loop is skipped, zero after it runs.
pub fn bolts_index_bolts_by_char(c: &mut Cpu, self_: u32) -> u64 {
    let count = c.lw(self_.wrapping_add(0x1c));
    if (count as i64) <= 0 {
        return count;
    }
    let counts = sx(self_.wrapping_add(GROUP_COUNT)) as u32;
    let firsts = sx(self_.wrapping_add(GROUP_FIRST)) as u32;
    let mut last = u64::MAX;
    let mut i = 0u32;
    let mut offset = 0u32;
    loop {
        let entries = c.lw(self_.wrapping_add(DB_ENTRIES)) as u32;
        let entry = offset.wrapping_add(entries);
        let group = c.lb(entry);
        let g_off = (group as u32).wrapping_shl(2);
        let slot = counts.wrapping_add(g_off);
        let next = sx((c.lw(slot) as u32).wrapping_add(1));
        let same = last == group;
        c.sw(slot, next);
        if !same {
            last = group;
            c.sw(firsts.wrapping_add(g_off), sx(i));
        }
        i = i.wrapping_add(1);
        let total = c.lw(self_.wrapping_add(0x1c));
        let more = (sx(i) as i64) < (total as i64);
        offset = offset.wrapping_add(BOLT_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INDEX_BOLTS_HEAD);
        }
    }
    0
}

// --- Bolts_IndexTable2ByChar (0x0014c320). ---------------------------------------------------

/// Shared indexing loop for the three 30-group tables: clear the group counts, count the group
/// bytes of the `stride`-byte entries and record each group's first index. Returns the old `v0`
/// (count word if the count is not positive, zero otherwise).
fn index_table_by_char(
    c: &mut Cpu,
    self_: u32,
    count_off: u32,
    entries_off: u32,
    counts_off: u32,
    firsts_off: u32,
    stride: u32,
    head: u32,
    clear_firsts: bool,
) -> R<u64> {
    let counts = sx(self_.wrapping_add(counts_off)) as u32;
    let _ = call_full(c, EA_MEM_SET, [sx(counts), 0, 0x78, 0, 0, 0, 0, 0])?;
    let firsts = sx(self_.wrapping_add(firsts_off)) as u32;
    if clear_firsts {
        let _ = call_full(c, EA_MEM_SET, [sx(firsts), 0, 0x78, 0, 0, 0, 0, 0])?;
    }
    let count = c.lw(self_.wrapping_add(count_off));
    if (count as i64) <= 0 {
        return Ok(count);
    }
    let mut last = if clear_firsts { u64::MAX } else { 0x1e };
    let mut i = 0u32;
    let mut offset = 0u32;
    let mut entries = c.lw(self_.wrapping_add(entries_off)) as u32;
    loop {
        let entry = offset.wrapping_add(entries);
        let group = c.lb(entry);
        let g_off = (group as u32).wrapping_shl(2);
        let slot = counts.wrapping_add(g_off);
        let next = sx((c.lw(slot) as u32).wrapping_add(1));
        let same = last == group;
        c.sw(slot, next);
        if !same {
            last = group;
            c.sw(firsts.wrapping_add(g_off), sx(i));
        }
        i = i.wrapping_add(1);
        let total = c.lw(self_.wrapping_add(count_off));
        let more = (sx(i) as i64) < (total as i64);
        offset = offset.wrapping_add(stride);
        if !more {
            break;
        }
        entries = c.lw(self_.wrapping_add(entries_off)) as u32;
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    Ok(0)
}

/// `void Bolts_IndexTable2ByChar(Bolts* self)` (0x14c320): the 12-byte-entry table; clears only
/// the count table and starts the last-group sentinel at 30.
pub fn bolts_index_table2_by_char(c: &mut Cpu, self_: u32) -> R<u64> {
    index_table_by_char(
        c,
        self_,
        TABLE2_COUNT,
        TABLE2_ENTRIES,
        TABLE2_GROUP_COUNT,
        TABLE2_GROUP_FIRST,
        TABLE2_STRIDE,
        INDEX_TABLE2_HEAD,
        false,
    )
}

// --- Bolts_IndexTable3ByChar (0x0014c3c8). ---------------------------------------------------

/// `void Bolts_IndexTable3ByChar(Bolts* self)` (0x14c3c8): the 8-byte-entry table at `+0xc`,
/// clearing both count and first arrays.
pub fn bolts_index_table3_by_char(c: &mut Cpu, self_: u32) -> R<u64> {
    index_table_by_char(
        c,
        self_,
        TABLE3_COUNT,
        TABLE3_ENTRIES,
        TABLE3_GROUP_COUNT,
        TABLE3_GROUP_FIRST,
        TABLE3_STRIDE,
        INDEX_TABLE3_HEAD,
        true,
    )
}

// --- Bolts_IndexTable4ByChar (0x0014c488). ---------------------------------------------------

/// `void Bolts_IndexTable4ByChar(Bolts* self)` (0x14c488): the 8-byte-entry table at `+0x10`,
/// clearing both count and first arrays.
pub fn bolts_index_table4_by_char(c: &mut Cpu, self_: u32) -> R<u64> {
    index_table_by_char(
        c,
        self_,
        TABLE4_COUNT,
        TABLE4_ENTRIES,
        TABLE4_GROUP_COUNT,
        TABLE4_GROUP_FIRST,
        TABLE4_STRIDE,
        INDEX_TABLE4_HEAD,
        true,
    )
}

// --- Bolts_InitDB (0x0014c620). --------------------------------------------------------------

/// `BoltsDB* Bolts_InitDB(BoltsDB* db)` (0x14c620): clear the eleven header words
/// (`0x00..0x28`) and return the whole incoming `db` (`a0`).
pub fn bolts_init_db(c: &mut Cpu, self_: u64) -> u64 {
    let db = self_ as u32;
    for off in (0..DB_HEADER_WORDS).step_by(4) {
        c.sw(db.wrapping_add(off), 0);
    }
    self_
}

// --- Bolts_DestroyDB (0x0014c658). -----------------------------------------------------------

/// `void Bolts_DestroyDB(Bolts* self, u32 flags)` (0x14c658): free the bolt DB and, when bit 0
/// of `flags` is set, delete the object itself. Returns the last call's whole `v0`.
pub fn bolts_destroy_db(c: &mut Cpu, self_: u64, flags: u64) -> R<u64> {
    let v0 = call_full(c, BOLTS_FREE_DB, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    if flags & 1 != 0 {
        call_full(c, BUILTIN_DELETE, [self_, 0, 0, 0, 0, 0, 0, 0])
    } else {
        Ok(v0)
    }
}

// --- Bolts_FreeDB (0x0014d240). --------------------------------------------------------------

/// `void Bolts_FreeDB(BoltsDB* db)` (0x14d240): free the database buffer (`+0`), zero the
/// header words, clear the eleven 0x78-byte sub-blocks, then free `+0x18`. Returns the last
/// call's whole `v0` (the second free's when present, otherwise the last memset's).
pub fn bolts_free_db(c: &mut Cpu, db: u32) -> R<u64> {
    let mut last = 0u64;
    let first = c.lw(db);
    if first != 0 {
        last = call_full(c, EA_MEM_FREE, [first, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(db, 0);
    for off in FREE_DB_HEAD {
        c.sw(db.wrapping_add(off), 0);
    }
    for off in BOLT_SUB_BLOCKS {
        let dest = sx(db.wrapping_add(off));
        last = call_full(c, EA_MEM_SET, [dest, 0, 0x78, 0, 0, 0, 0, 0])?;
    }
    let second = c.lw(db.wrapping_add(0x18));
    if second != 0 {
        last = call_full(c, EA_MEM_FREE, [second, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(db.wrapping_add(0x18), 0);
    Ok(last)
}

// --- Bolts_FindBoltIndex (0x0014d448). -------------------------------------------------------

/// `int Bolts_FindBoltIndex(self, group, key)` (0x14d448): when the group has a non-null
/// lookup table at `+0x4dc + group*4`, return the whole sign-extended short at
/// `table[key*2]`; otherwise scan entries `first..first+count` (`first + count` wrapped in 32
/// bits and sign-extended) and return the sign-extended index or whole `-1`.
pub fn bolts_find_bolt_index(c: &mut Cpu, self_: u32, group: u32, key: u64) -> u64 {
    let slot = self_.wrapping_add(group.wrapping_shl(2));
    let table = c.lw(slot.wrapping_add(GROUP_SLOT_INDEX)) as u32;
    if table != 0 {
        return c.lh(table.wrapping_add((key as u32).wrapping_shl(1)));
    }
    let first = c.lw(slot.wrapping_add(GROUP_FIRST));
    let count = c.lw(slot.wrapping_add(GROUP_COUNT));
    let end = sx((first as u32).wrapping_add(count as u32));
    let base = c.lw(self_.wrapping_add(DB_ENTRIES));
    let mut index = first;
    let offset = (first as u32).wrapping_mul(BOLT_STRIDE);
    let mut entry = sx((base as u32).wrapping_add(offset));
    if (first as i64) >= (end as i64) {
        return u64::MAX;
    }
    loop {
        if c.lh((entry as u32).wrapping_add(BOLT_KEY)) == key {
            return index;
        }
        index = sx((index as u32).wrapping_add(1));
        let more = (index as i64) < (end as i64);
        entry = sx((entry as u32).wrapping_add(BOLT_STRIDE));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FIND_BOLT_INDEX_HEAD);
        }
    }
    u64::MAX
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        done_u64(c, ra, v);
    }
}

fn a_bolts_load_db(c: &mut Cpu) {
    adapt(c, e_bolts_load_db)
}

fn e_bolts_load_db(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_load_db(c, a.d(0))?))
}

fn a_be_find_rider_by_profile(c: &mut Cpu) {
    adapt(c, e_be_find_rider_by_profile)
}

fn e_be_find_rider_by_profile(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_find_rider_by_profile(c, a.d(0))))
}

fn a_be_score_int_get_high_score_table(c: &mut Cpu) {
    adapt(c, e_be_score_int_get_high_score_table)
}

fn e_be_score_int_get_high_score_table(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_score_int_get_high_score_table(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_be_get_event_record_index(c: &mut Cpu) {
    adapt(c, e_be_get_event_record_index)
}

fn e_be_get_event_record_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_get_event_record_index(c, a.d(0), a.d(1))))
}

fn a_be_bolt_int_get_instance(c: &mut Cpu) {
    adapt(c, e_be_bolt_int_get_instance)
}

fn e_be_bolt_int_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_bolt_int_get_instance(c)?))
}

fn a_beb_bolt_int_get_rider_character(c: &mut Cpu) {
    adapt(c, e_beb_bolt_int_get_rider_character)
}

fn e_beb_bolt_int_get_rider_character(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(beb_bolt_int_get_rider_character(c, a.d(0))?))
}

fn a_beb_bolt_int_get_rider_profile(c: &mut Cpu) {
    adapt(c, e_beb_bolt_int_get_rider_profile)
}

fn e_beb_bolt_int_get_rider_profile(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(beb_bolt_int_get_rider_profile(c, a.d(0))?))
}

fn a_beb_bolt_int_get_rider_profile_and_char(c: &mut Cpu) {
    adapt(c, e_beb_bolt_int_get_rider_profile_and_char)
}

fn e_beb_bolt_int_get_rider_profile_and_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(beb_bolt_int_get_rider_profile_and_char(
        c,
        a.d(1),
        a.w(2),
    )?))
}

fn a_beb_bolt_int_get_rider_bolt_states(c: &mut Cpu) {
    adapt(c, e_beb_bolt_int_get_rider_bolt_states)
}

fn e_beb_bolt_int_get_rider_bolt_states(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(beb_bolt_int_get_rider_bolt_states(
        c,
        a.d(1),
        a.w(2),
    )?))
}

fn a_beb_bolt_int_set_bolt_states(c: &mut Cpu) {
    adapt(c, e_beb_bolt_int_set_bolt_states)
}

fn e_beb_bolt_int_set_bolt_states(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(beb_bolt_int_set_bolt_states(
        c,
        a.w(1),
        a.w(2),
        a.d(3),
    )?))
}

fn a_beb_bolt_int_get_rider_profile_data(c: &mut Cpu) {
    adapt(c, e_beb_bolt_int_get_rider_profile_data)
}

fn e_beb_bolt_int_get_rider_profile_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(beb_bolt_int_get_rider_profile_data(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_be_bolt_int_get_bolt_states(c: &mut Cpu) {
    adapt(c, e_be_bolt_int_get_bolt_states)
}

fn e_be_bolt_int_get_bolt_states(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_bolt_int_get_bolt_states(
        c,
        a.w(1),
        a.w(2),
        a.w(3),
    )))
}

fn a_be_bolt_int_save_equip_flags(c: &mut Cpu) {
    adapt(c, e_be_bolt_int_save_equip_flags)
}

fn e_be_bolt_int_save_equip_flags(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_bolt_int_save_equip_flags(c, a.w(1), a.w(2))))
}

fn a_be_bolt_int_sum_equipped_bolt_value(c: &mut Cpu) {
    adapt(c, e_be_bolt_int_sum_equipped_bolt_value)
}

fn e_be_bolt_int_sum_equipped_bolt_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_bolt_int_sum_equipped_bolt_value(
        c,
        a.w(1),
        a.d(2),
    )?))
}

fn a_be_bolt_int_unlock_bolt(c: &mut Cpu) {
    adapt(c, e_be_bolt_int_unlock_bolt)
}

fn e_be_bolt_int_unlock_bolt(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_bolt_int_unlock_bolt(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_bolts_index_bolts_by_char(c: &mut Cpu) {
    adapt(c, e_bolts_index_bolts_by_char)
}

fn e_bolts_index_bolts_by_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_index_bolts_by_char(c, a.w(0))))
}

fn a_bolts_index_table2_by_char(c: &mut Cpu) {
    adapt(c, e_bolts_index_table2_by_char)
}

fn e_bolts_index_table2_by_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_index_table2_by_char(c, a.w(0))?))
}

fn a_bolts_index_table3_by_char(c: &mut Cpu) {
    adapt(c, e_bolts_index_table3_by_char)
}

fn e_bolts_index_table3_by_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_index_table3_by_char(c, a.w(0))?))
}

fn a_bolts_index_table4_by_char(c: &mut Cpu) {
    adapt(c, e_bolts_index_table4_by_char)
}

fn e_bolts_index_table4_by_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_index_table4_by_char(c, a.w(0))?))
}

fn a_bolts_init_db(c: &mut Cpu) {
    adapt(c, e_bolts_init_db)
}

fn e_bolts_init_db(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_init_db(c, a.d(0))))
}

fn a_bolts_destroy_db(c: &mut Cpu) {
    adapt(c, e_bolts_destroy_db)
}

fn e_bolts_destroy_db(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_destroy_db(c, a.d(0), a.d(1))?))
}

fn a_bolts_free_db(c: &mut Cpu) {
    adapt(c, e_bolts_free_db)
}

fn e_bolts_free_db(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_free_db(c, a.w(0))?))
}

fn a_bolts_find_bolt_index(c: &mut Cpu) {
    adapt(c, e_bolts_find_bolt_index)
}

fn e_bolts_find_bolt_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bolts_find_bolt_index(c, a.w(0), a.w(1), a.d(2))))
}

/// The replacements of this unit: (address, adapter, name).
/// Bolts_InitDB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_init_db(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014c620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_init_db)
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
        let v = bolts_init_db(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Bolts_DestroyDB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_destroy_db(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014c658;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_destroy_db)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bolts_destroy_db(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBoltInt_GetRiderCharacter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_beb_bolt_int_get_rider_character(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014ac30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_beb_bolt_int_get_rider_character)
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
        let r = beb_bolt_int_get_rider_character(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBoltInt_GetRiderProfile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_beb_bolt_int_get_rider_profile(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014ac50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_beb_bolt_int_get_rider_profile)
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
        let r = beb_bolt_int_get_rider_profile(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEBoltInt_GetRiderProfileData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_beb_bolt_int_get_rider_profile_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014ad50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_beb_bolt_int_get_rider_profile_data)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = beb_bolt_int_get_rider_profile_data(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_c6a0, a_bolts_load_db, "Bolts_LoadDB"),
    (
        0x0014_a130,
        a_be_find_rider_by_profile,
        "BE_FindRiderByProfile",
    ),
    (
        0x0014_ab20,
        a_be_score_int_get_high_score_table,
        "BEScoreInt_GetHighScoreTable",
    ),
    (
        0x0014_ab68,
        a_be_get_event_record_index,
        "BE_GetEventRecordIndex",
    ),
    (
        0x0014_abe0,
        a_be_bolt_int_get_instance,
        "BEBoltInt_GetInstance",
    ),
    (
        0x0014_ac30,
        a_beb_bolt_int_get_rider_character,
        "BEBoltInt_GetRiderCharacter",
    ),
    (
        0x0014_ac50,
        a_beb_bolt_int_get_rider_profile,
        "BEBoltInt_GetRiderProfile",
    ),
    (
        0x0014_ac70,
        a_beb_bolt_int_get_rider_profile_and_char,
        "BEBoltInt_GetRiderProfileAndChar",
    ),
    (
        0x0014_acb0,
        a_beb_bolt_int_set_bolt_states,
        "BEBoltInt_SetBoltStates",
    ),
    (
        0x0014_ad50,
        a_beb_bolt_int_get_rider_profile_data,
        "BEBoltInt_GetRiderProfileData",
    ),
    (
        0x0014_ae28,
        a_be_bolt_int_get_bolt_states,
        "BEBoltInt_GetBoltStates",
    ),
    (
        0x0014_ae60,
        a_beb_bolt_int_get_rider_bolt_states,
        "BEBoltInt_GetRiderBoltStates",
    ),
    (
        0x0014_aea8,
        a_be_bolt_int_save_equip_flags,
        "BEBoltInt_SaveEquipFlags",
    ),
    (
        0x0014_b478,
        a_be_bolt_int_sum_equipped_bolt_value,
        "BEBoltInt_SumEquippedBoltValue",
    ),
    (
        0x0014_b560,
        a_be_bolt_int_unlock_bolt,
        "BEBoltInt_UnlockBolt",
    ),
    (
        0x0014_c2b0,
        a_bolts_index_bolts_by_char,
        "Bolts_IndexBoltsByChar",
    ),
    (
        0x0014_c320,
        a_bolts_index_table2_by_char,
        "Bolts_IndexTable2ByChar",
    ),
    (
        0x0014_c3c8,
        a_bolts_index_table3_by_char,
        "Bolts_IndexTable3ByChar",
    ),
    (
        0x0014_c488,
        a_bolts_index_table4_by_char,
        "Bolts_IndexTable4ByChar",
    ),
    (0x0014_c620, a_bolts_init_db, "Bolts_InitDB"),
    (0x0014_c658, a_bolts_destroy_db, "Bolts_DestroyDB"),
    (0x0014_d240, a_bolts_free_db, "Bolts_FreeDB"),
    (0x0014_d448, a_bolts_find_bolt_index, "Bolts_FindBoltIndex"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `belibrary`).
    const GATE: u32 = DATA + 0x3210;
    const MAGIC: u32 = 0x5e23_0022;

    // Private fixture range: DATA + 0xf4_0000 .. DATA + 0xf8_0000.
    const F: u32 = DATA + 0xf4_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG: u32 = F + 0x20;
    const CFG_TYPE: u32 = CFG + 0x00;
    const CFG_FREE: u32 = CFG + 0x08;
    const CFG_READ: u32 = CFG + 0x10;
    const CFG_INDEX1: u32 = CFG + 0x18;
    const CFG_INDEX2: u32 = CFG + 0x20;
    const CFG_INDEX3: u32 = CFG + 0x28;
    const CFG_INDEX4: u32 = CFG + 0x30;
    const CFG_PROFILE: u32 = CFG + 0x38;
    const CFG_CHAR: u32 = CFG + 0x40;
    const CFG_DATA: u32 = CFG + 0x48;
    const CFG_ALLOC: u32 = CFG + 0x50;
    const CFG_COUNT: u32 = CFG + 0x58;
    const CFG_BOLTS: u32 = CFG + 0x60;
    const CFG_INSTANCE: u32 = CFG + 0x68;
    const CFG_INTERFACE: u32 = CFG + 0x70;
    const CFG_DB: u32 = CFG + 0x78;
    const CFG_FIND_INDEX: u32 = CFG + 0x80;
    const CFG_DELETE: u32 = CFG + 0x88;
    const CFG_TAIL_FREE: u32 = CFG + 0x90;
    const CFG_TAIL_PAID: u32 = CFG + 0x98;
    const CFG_CALLS: u32 = CFG + 0xa0;
    const CFG_UNWIND: u32 = CFG + 0xa4;

    const SELF: u32 = F + 0x1000;
    const DB_SELF: u32 = F + 0x2000;
    const FREE_DB_FIX: u32 = F + 0x3000;
    const ALLOC_BLOCK: u32 = F + 0x4000;
    const INSTANCE_FIX: u32 = F + 0x5000;
    const IFACE_FIX: u32 = F + 0x5100;
    const PROFILE_FIX: u32 = F + 0x5200;
    const COPY_SRC: u32 = F + 0x6000;
    const BOLTS_ARRAY: u32 = F + 0x8000;
    const KEY_TABLE_FIX: u32 = F + 0x9000;
    const UNLOCK_DB: u32 = F + 0xa000;
    const UNLOCK_ENTRIES: u32 = F + 0xb000;
    const UNLOCK_BOLTS: u32 = F + 0xd000;
    const ENTRY_BASE: u32 = F + 0x10000;
    const INIT_DB: u32 = F + 0x12000;
    const TABLE_FIX: u32 = F + 0x20000;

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

    fn clear(c: &mut Cpu, addr: u32, bytes: u32) {
        let mut o = 0u32;
        while o < bytes {
            c.bus.write32(addr.wrapping_add(o), 0);
            o += 4;
        }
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

    fn full_lane(r: &mut Rng, seed: u32, ptr: u32) -> u64 {
        (high_bits(r, seed) & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn record_at(slot: u32, ch: u32) -> u32 {
        BOLT_LIB_BASE
            .wrapping_add(slot.wrapping_mul(PROFILE_SLOT_STRIDE))
            .wrapping_add(ch.wrapping_mul(PROFILE_CHAR_STRIDE))
    }

    // --- Gated fake callees. -----------------------------------------------------------------

    fn fake_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.g[V0][0] = 0x1234_5678_9abc_def0;
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            true
        } else {
            false
        }
    }

    macro_rules! gated_fake {
        ($fake:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $fake($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                if fake_unwind($c) {
                    return;
                }
                $body
            }
        };
    }

    macro_rules! answer_fake {
        ($fake:ident, $shard:ident, $slot:ident, $gen:ident, $cfg:ident) => {
            gated_fake!($fake, $shard, $slot, $gen, |c| {
                c.g[V0][0] = c.bus.read64($cfg);
                c.pc = c.g[RA][0] as u32;
            });
        };
    }

    answer_fake!(
        fake_free_db,
        s01,
        OVERRIDE_0014D240,
        f_0014d240__generated,
        CFG_FREE
    );
    answer_fake!(
        fake_read_file,
        s01,
        OVERRIDE_0014BE70,
        f_0014be70__generated,
        CFG_READ
    );
    answer_fake!(
        fake_index_bolts,
        s01,
        OVERRIDE_0014C2B0,
        f_0014c2b0__generated,
        CFG_INDEX1
    );
    answer_fake!(
        fake_index_table2,
        s01,
        OVERRIDE_0014C320,
        f_0014c320__generated,
        CFG_INDEX2
    );
    answer_fake!(
        fake_index_table3,
        s01,
        OVERRIDE_0014C3C8,
        f_0014c3c8__generated,
        CFG_INDEX3
    );
    answer_fake!(
        fake_index_table4,
        s01,
        OVERRIDE_0014C488,
        f_0014c488__generated,
        CFG_INDEX4
    );
    answer_fake!(
        fake_event_record_index,
        s01,
        OVERRIDE_0014AB68,
        f_0014ab68__generated,
        CFG_TYPE
    );
    answer_fake!(
        fake_rider_character,
        s01,
        OVERRIDE_0014A080,
        f_0014a080__generated,
        CFG_CHAR
    );
    answer_fake!(
        fake_rider_profile,
        s01,
        OVERRIDE_0014A0E0,
        f_0014a0e0__generated,
        CFG_PROFILE
    );
    answer_fake!(
        fake_bolt_profile,
        s01,
        OVERRIDE_0014AC50,
        f_0014ac50__generated,
        CFG_PROFILE
    );
    answer_fake!(
        fake_bolt_character,
        s01,
        OVERRIDE_0014AC30,
        f_0014ac30__generated,
        CFG_CHAR
    );
    answer_fake!(
        fake_char_profile_data,
        s01,
        OVERRIDE_0014AD28,
        f_0014ad28__generated,
        CFG_DATA
    );
    answer_fake!(
        fake_mem_alloc,
        s10,
        OVERRIDE_00317D70,
        f_00317d70__generated,
        CFG_ALLOC
    );
    answer_fake!(
        fake_library_instance,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        CFG_INSTANCE
    );
    answer_fake!(
        fake_library_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        CFG_INTERFACE
    );
    answer_fake!(
        fake_get_db,
        s01,
        OVERRIDE_0014BDB8,
        f_0014bdb8__generated,
        CFG_DB
    );
    answer_fake!(
        fake_get_char_bolts,
        s01,
        OVERRIDE_0014D998,
        f_0014d998__generated,
        CFG_BOLTS
    );
    answer_fake!(
        fake_get_char_count,
        s01,
        OVERRIDE_0014D988,
        f_0014d988__generated,
        CFG_COUNT
    );
    answer_fake!(
        fake_find_bolt_index,
        s01,
        OVERRIDE_0014D448,
        f_0014d448__generated,
        CFG_FIND_INDEX
    );
    answer_fake!(
        fake_unlock_free,
        s01,
        OVERRIDE_00150928,
        f_00150928__generated,
        CFG_TAIL_FREE
    );
    answer_fake!(
        fake_unlock_paid,
        s01,
        OVERRIDE_00150B48,
        f_00150b48__generated,
        CFG_TAIL_PAID
    );
    answer_fake!(
        fake_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        CFG_DELETE
    );

    gated_fake!(
        fake_mem_copy,
        s14,
        OVERRIDE_003E6574,
        f_003e6574__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            for i in 0..n {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
            c.g[V0][0] = 0x1111_2222_3333_4444;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_mem_set,
        s14,
        OVERRIDE_003E6448,
        f_003e6448__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            c.g[V0][0] = 0x2222_0000_0000_0000 | dst as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_mem_free,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated,
        |c| {
            c.g[V0][0] = 0x3333_0000_0000_0000 | (c.g[A0][0] & 0xffff_ffff);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_set_owned,
        s01,
        OVERRIDE_00151C48,
        f_00151c48__generated,
        |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_slot {
                ($shard:ident, $slot:ident, $fake:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $fake,
                    );
                };
            }
            hook_slot!(s01, OVERRIDE_0014D240, fake_free_db);
            hook_slot!(s01, OVERRIDE_0014BE70, fake_read_file);
            hook_slot!(s01, OVERRIDE_0014C2B0, fake_index_bolts);
            hook_slot!(s01, OVERRIDE_0014C320, fake_index_table2);
            hook_slot!(s01, OVERRIDE_0014C3C8, fake_index_table3);
            hook_slot!(s01, OVERRIDE_0014C488, fake_index_table4);
            hook_slot!(s01, OVERRIDE_0014AB68, fake_event_record_index);
            hook_slot!(s01, OVERRIDE_0014A080, fake_rider_character);
            hook_slot!(s01, OVERRIDE_0014A0E0, fake_rider_profile);
            hook_slot!(s01, OVERRIDE_0014AC50, fake_bolt_profile);
            hook_slot!(s01, OVERRIDE_0014AC30, fake_bolt_character);
            hook_slot!(s01, OVERRIDE_0014AD28, fake_char_profile_data);
            hook_slot!(s14, OVERRIDE_003E6574, fake_mem_copy);
            hook_slot!(s14, OVERRIDE_003E6448, fake_mem_set);
            hook_slot!(s10, OVERRIDE_00317D70, fake_mem_alloc);
            hook_slot!(s01, OVERRIDE_0014DC80, fake_library_instance);
            hook_slot!(s01, OVERRIDE_0014DD58, fake_library_interface);
            hook_slot!(s01, OVERRIDE_00151C48, fake_set_owned);
            hook_slot!(s01, OVERRIDE_0014BDB8, fake_get_db);
            hook_slot!(s01, OVERRIDE_0014D998, fake_get_char_bolts);
            hook_slot!(s01, OVERRIDE_0014D988, fake_get_char_count);
            hook_slot!(s01, OVERRIDE_0014D448, fake_find_bolt_index);
            hook_slot!(s01, OVERRIDE_00150928, fake_unlock_free);
            hook_slot!(s01, OVERRIDE_00150B48, fake_unlock_paid);
            hook_slot!(s10, OVERRIDE_00317E50, fake_delete);
            hook_slot!(s10, OVERRIDE_00317E98, fake_mem_free);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, RESULT_PC, 0);
        clear(c, CFG, 0x200);
        put32(c, CFG_UNWIND, u32::MAX);
        arm(c);
        r
    }

    fn set_unwind(c: &mut Cpu, seed: u32, calls: u32) {
        if seed % 7 == 0 {
            put32(c, CFG_UNWIND, (seed / 7) % calls);
        }
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT_PC, pc);
            }
        };
    }

    // --- Bolts_LoadDB. -----------------------------------------------------------------------
    // Branches: +0x10 nonzero with positive and sign-bit words (early return, no call); +0x10
    // zero with +4 zero (all six calls, flag sweep skipped, fourth call's whole v0 returned) and
    // with +4 one, 0x7fffffff and 0x80000000 (sweep runs); records with count 0, negative, 1..3;
    // flag entries with bit 4 set/unset and other bits preserved; unwind at calls 0..5.

    pair!(new_bolts_load_db, a_bolts_load_db);

    #[test]
    fn bolts_load_db_boundary() {
        fakes::boundary(new_bolts_load_db, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_c6a0);
            set_unwind(c, seed, 6);
            put64(c, CFG_FREE, full64(&mut r));
            put64(c, CFG_READ, full64(&mut r));
            put64(c, CFG_INDEX1, full64(&mut r));
            put64(c, CFG_INDEX2, full64(&mut r));
            put64(c, CFG_INDEX3, full64(&mut r));
            put64(c, CFG_INDEX4, full64(&mut r));
            clear(c, SELF, 0x20);
            let mode = seed % 8;
            let loaded = match mode {
                0 => 1u32,
                1 => 0x8000_0000,
                _ => 0,
            };
            put32(c, SELF.wrapping_add(DB_LOADED), loaded);
            if mode >= 2 {
                let word = match mode {
                    2 => 0u32,
                    3 => 1,
                    4 => 0x8000_0000,
                    5 => 0x7fff_ffff,
                    6 => 0x1234_5678,
                    _ => r.next_u32() | 1,
                };
                put32(c, SELF.wrapping_add(DB_ENTRIES), word);
                for slot in 0..3u32 {
                    for ch in 0..10u32 {
                        let record = record_at(slot, ch);
                        let count: i32 = match (seed + slot * 10 + ch) % 5 {
                            0 => 0,
                            1 => -1,
                            2 => 1,
                            3 => 2,
                            _ => 3,
                        };
                        put32(c, record.wrapping_add(PROFILE_COUNT), count as u32);
                        if count > 0 {
                            for j in 0..count as u32 {
                                let e = record
                                    .wrapping_add(PROFILE_ENTRIES)
                                    .wrapping_add(j * PROFILE_ENTRY_SIZE);
                                let mut flags = (r.next_u32() & 0xffff) as u16;
                                if (seed + j) % 2 == 0 {
                                    flags |= PROFILE_FLAG_OWNED;
                                } else {
                                    flags &= !PROFILE_FLAG_OWNED;
                                }
                                put16(c, e, r.next_u32() as u16);
                                put16(c, e.wrapping_add(PROFILE_ENTRY_FLAGS), flags);
                            }
                        }
                    }
                }
            }
            c.g[A0][0] = full_lane(&mut r, seed, SELF);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_FindRiderByProfile. --------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: profile 0 and 1
    // matching riders 0 and 1; profile match at rider 5; profile miss after all six riders
    // (2, u64::MAX, noncanonical high words with low 0/1); high words of the profile compared as
    // a whole lane; loop back-edge event check never due at 60 Hz.

    pair!(new_be_find_rider_by_profile, a_be_find_rider_by_profile);

    #[test]
    fn be_find_rider_by_profile_boundary() {
        fakes::boundary_mapped(
            new_be_find_rider_by_profile,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_a130);
                let mode = seed % 8;
                for i in 0..6u32 {
                    put32(c, BE_RIDER_CHARACTER_IDS.wrapping_add(i * 4), i);
                }
                let profile: u64 = match mode {
                    0 => {
                        for i in 0..6u32 {
                            let word = if i % 2 == 0 { 0 } else { 1 };
                            put32(
                                c,
                                BE_CHARACTERS
                                    .wrapping_add(i * BE_CHARACTER_STRIDE)
                                    .wrapping_add(BE_CHARACTER_PROFILE),
                                (r.next_u32() & !1) | word,
                            );
                        }
                        0
                    }
                    1 => {
                        for i in 0..6u32 {
                            let word = if i % 2 == 0 { 0 } else { 1 };
                            put32(
                                c,
                                BE_CHARACTERS
                                    .wrapping_add(i * BE_CHARACTER_STRIDE)
                                    .wrapping_add(BE_CHARACTER_PROFILE),
                                (r.next_u32() & !1) | word,
                            );
                        }
                        1
                    }
                    2 => 0xdead_beef_0000_0000,
                    3 => 0xdead_beef_0000_0001,
                    4 => 2,
                    5 => u64::MAX,
                    6 => {
                        for i in 0..6u32 {
                            let word = if i == 5 { 1 } else { 0 };
                            put32(
                                c,
                                BE_CHARACTERS
                                    .wrapping_add(i * BE_CHARACTER_STRIDE)
                                    .wrapping_add(BE_CHARACTER_PROFILE),
                                (r.next_u32() & !1) | word,
                            );
                        }
                        1
                    }
                    _ => {
                        for i in 0..6u32 {
                            let word = if i == 5 { 0 } else { 1 };
                            put32(
                                c,
                                BE_CHARACTERS
                                    .wrapping_add(i * BE_CHARACTER_STRIDE)
                                    .wrapping_add(BE_CHARACTER_PROFILE),
                                (r.next_u32() & !1) | word,
                            );
                        }
                        0
                    }
                };
                c.g[A0][0] = profile;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEScoreInt_GetHighScoreTable. -------------------------------------------------------
    // Branches: score type 26 (whole compare) returns null; non-26 types return
    // 0x535c18 + type*0x64 (sign-extended), including high-bit and noncanonical whole types;
    // call forwards whole a0/a1 lanes; unwind at the single call.

    pair!(
        new_be_score_int_get_high_score_table,
        a_be_score_int_get_high_score_table
    );

    #[test]
    fn be_score_int_get_high_score_table_boundary() {
        fakes::boundary(new_be_score_int_get_high_score_table, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ab20);
            set_unwind(c, seed, 1);
            let ty = match seed % 8 {
                0 => 26,
                1 => 0xdead_beef_0000_001a,
                2 => 0,
                3 => 1,
                4 => u64::MAX,
                5 => 0x8000_0000,
                6 => r.next_u32() as u64,
                _ => full64(&mut r),
            };
            put64(c, CFG_TYPE, ty);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_GetEventRecordIndex. -------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: location >= 17
    // (positive and noncanonical) returns 26; negative 64-bit locations scan; event 6..8 returns
    // event-6; event 9..11 returns event-6; scan hit on row 0, hit on row 1, miss (26); whole
    // 64-bit row-key compare with noncanonical event misses; sign-extended loaded types; loop
    // back-edge event check never due at 60 Hz.

    pair!(new_be_get_event_record_index, a_be_get_event_record_index);

    #[test]
    fn be_get_event_record_index_boundary() {
        fakes::boundary_mapped(
            new_be_get_event_record_index,
            168,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ab68);
                let loc: u64 = match seed % 8 {
                    0 => 17,
                    1 => u64::MAX,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_ffff_fff0,
                    4 => 0,
                    5 => 16,
                    6 => (r.next_u32() % 17) as u64,
                    _ => (r.next_u32() % 18) as u64,
                };
                let group = seed % 7;
                let b_low = if group < 6 {
                    [6u32, 7, 8, 9, 10, 11][group as usize]
                } else {
                    (seed / 7) % 6
                };
                let b_full = if group < 6 {
                    (((seed / 42) % 2) as u64) << 32 | b_low as u64
                } else if (seed / 42) % 2 == 1 {
                    1u64 << 32 | b_low as u64
                } else {
                    sx(b_low) as u64
                };
                if (loc as i64) < 17 && loc < 17 {
                    let row = SCORE_TYPE_MAP.wrapping_add((loc as u32).wrapping_shl(4));
                    let row_mode = (seed / 7) % 3;
                    let type0 = ((r.next_u32() & 0x7fff_ffff)
                        | if seed % 3 == 0 { 0x8000_0000 } else { 0 })
                        as u32;
                    let type1 = r.next_u32();
                    match row_mode {
                        0 => {
                            put32(c, row, b_low);
                            put32(c, row.wrapping_add(4), type0);
                            put32(c, row.wrapping_add(8), 0);
                            put32(c, row.wrapping_add(12), type1);
                        }
                        1 => {
                            put32(c, row, 0x1111_1111);
                            put32(c, row.wrapping_add(4), type0);
                            put32(c, row.wrapping_add(8), b_low);
                            put32(c, row.wrapping_add(12), type1);
                        }
                        _ => {
                            put32(c, row, 0x1111_1111);
                            put32(c, row.wrapping_add(4), type0);
                            put32(c, row.wrapping_add(8), 0x2222_2222);
                            put32(c, row.wrapping_add(12), type1);
                        }
                    }
                }
                c.g[A0][0] = loc;
                c.g[A1][0] = b_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_GetInstance. --------------------------------------------------------------
    // Branches: singleton slot occupied (no call; positive, pointer and sign-bit words returned
    // sign-extended) and empty (call EA_MemAllocNamed with size 0x10 and tag 0x45a408; writes
    // active flag 0 at +8 and vtable 0x45ae88 at +0xc and stores the low word at gp-0x1f28);
    // allocation answers with canonical and noncanonical high words; unwind at the call.

    pair!(new_be_bolt_int_get_instance, a_be_bolt_int_get_instance);

    #[test]
    fn be_bolt_int_get_instance_boundary() {
        fakes::boundary(new_be_bolt_int_get_instance, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_abe0);
            set_unwind(c, seed, 1);
            let slot = GAME_GP.wrapping_sub(GP_BOLT_INSTANCE);
            clear(c, ALLOC_BLOCK, 0x40);
            if seed % 3 == 0 {
                let existing = match (seed / 3) % 4 {
                    0 => 1,
                    1 => 0x0080_1000,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, slot, existing);
            } else {
                put32(c, slot, 0);
                let alloc = match (seed / 3) % 3 {
                    0 => ALLOC_BLOCK as u64,
                    1 => 0xdead_beef_0000_0000 | ALLOC_BLOCK as u64,
                    _ => full_lane(&mut r, seed / 5, ALLOC_BLOCK),
                };
                put64(c, CFG_ALLOC, alloc);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_GetRiderCharacter. -------------------------------------------------------
    // Branches: none in the body; forwards the whole a0 lane to BE_GetRiderCharacter, returns its
    // whole (canonical and noncanonical) v0; unwind at the call.

    pair!(
        new_beb_bolt_int_get_rider_character,
        a_beb_bolt_int_get_rider_character
    );

    #[test]
    fn beb_bolt_int_get_rider_character_boundary() {
        fakes::boundary(new_beb_bolt_int_get_rider_character, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ac30);
            set_unwind(c, seed, 1);
            put64(
                c,
                CFG_CHAR,
                match seed % 4 {
                    0 => 0,
                    1 => 0x0000_0001_0000_0002,
                    2 => 0xffff_ffff_8000_0000,
                    _ => full64(&mut r),
                },
            );
            c.g[A0][0] = full_lane(&mut r, seed, 0x0000_1234);
            c.g[A1][0] = full_lane(&mut r, seed / 2, 0x0000_5678);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_GetRiderProfile. ---------------------------------------------------------
    // Branches: none in the body; forwards the whole a0 lane to BE_GetRiderProfile, returns its
    // whole (canonical and noncanonical) v0; unwind at the call.

    pair!(
        new_beb_bolt_int_get_rider_profile,
        a_beb_bolt_int_get_rider_profile
    );

    #[test]
    fn beb_bolt_int_get_rider_profile_boundary() {
        fakes::boundary(new_beb_bolt_int_get_rider_profile, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ac50);
            set_unwind(c, seed, 1);
            put64(
                c,
                CFG_PROFILE,
                match seed % 4 {
                    0 => 0,
                    1 => 0x0000_0001_0000_0003,
                    2 => 0xffff_ffff_8000_0001,
                    _ => full64(&mut r),
                },
            );
            c.g[A0][0] = full_lane(&mut r, seed, 0x0000_2345);
            c.g[A1][0] = full_lane(&mut r, seed / 2, 0x0000_6789);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_GetRiderProfileAndChar. --------------------------------------------------
    // Branches: none besides the two calls and their unwinds (call 0 and call 1); the low word of
    // the character result is stored at the out pointer before the profile call; both whole
    // noncanonical results are returned/forwarded; out pointer aliases only its low word.

    pair!(
        new_beb_bolt_int_get_rider_profile_and_char,
        a_beb_bolt_int_get_rider_profile_and_char
    );

    #[test]
    fn beb_bolt_int_get_rider_profile_and_char_boundary() {
        fakes::boundary(
            new_beb_bolt_int_get_rider_profile_and_char,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ac70);
                set_unwind(c, seed, 2);
                put64(
                    c,
                    CFG_CHAR,
                    match seed % 3 {
                        0 => 0x1234_5678_9abc_def0,
                        1 => 0xffff_ffff_8000_0000,
                        _ => full64(&mut r),
                    },
                );
                put64(
                    c,
                    CFG_PROFILE,
                    match seed % 3 {
                        0 => 0x0fed_cba9_8765_4321,
                        1 => 0x0000_0001_0000_0005,
                        _ => full64(&mut r),
                    },
                );
                clear(c, PROFILE_FIX, 0x20);
                put32(c, PROFILE_FIX, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full_lane(&mut r, seed / 2, 3);
                c.g[A2][0] = full_lane(&mut r, seed / 3, PROFILE_FIX);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEBoltInt_SetBoltStates. -----------------------------------------------------------
    // Branches: none in the body; copies 0x834 bytes from whole a3 to the profile record's
    // 0x290 entry area (slot 0..2, character 0..9); call forwards the sign-extended destination,
    // whole source and length 0x834; returns the whole callee v0; unwind at the call.

    pair!(
        new_beb_bolt_int_set_bolt_states,
        a_beb_bolt_int_set_bolt_states
    );

    #[test]
    fn beb_bolt_int_set_bolt_states_boundary() {
        fakes::boundary(new_beb_bolt_int_set_bolt_states, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_acb0);
            set_unwind(c, seed, 1);
            fill(c, &mut r, COPY_SRC, 0x900 / 4);
            let slot = (seed % 3) as u32;
            let ch = ((seed / 3) % 10) as u32;
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full_lane(&mut r, seed / 2, slot);
            c.g[A2][0] = full_lane(&mut r, seed / 3, ch);
            c.g[A3][0] = full_lane(&mut r, seed / 4, COPY_SRC);
        });
    }

    // --- BEBoltInt_GetRiderProfileData. -----------------------------------------------------
    // Branches: none besides the three calls and unwinds at calls 0, 1 and 2; returns and
    // forwards whole noncanonical profile/character results and the whole self lane; the call
    // log checks self, profile and character lanes.

    pair!(
        new_beb_bolt_int_get_rider_profile_data,
        a_beb_bolt_int_get_rider_profile_data
    );

    #[test]
    fn beb_bolt_int_get_rider_profile_data_boundary() {
        fakes::boundary(new_beb_bolt_int_get_rider_profile_data, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_ad50);
            set_unwind(c, seed, 3);
            put64(
                c,
                CFG_PROFILE,
                match seed % 3 {
                    0 => 0x1111_2222_3333_4444,
                    1 => 0xdead_beef_0000_0001,
                    _ => full64(&mut r),
                },
            );
            put64(
                c,
                CFG_CHAR,
                match seed % 3 {
                    0 => 0x5555_6666_7777_8888,
                    1 => 0x8000_0000_0000_0002,
                    _ => full64(&mut r),
                },
            );
            put64(
                c,
                CFG_DATA,
                match seed % 3 {
                    0 => 0x9999_aaaa_bbbb_cccc,
                    1 => 0x0000_0001_8000_0000,
                    _ => full64(&mut r),
                },
            );
            c.g[A0][0] = full_lane(&mut r, seed / 2, 0x0000_abcd);
            c.g[A1][0] = full_lane(&mut r, seed / 3, 4);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_GetBoltStates. -----------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; slot and
    // character select the profile record (including out-of-range records), the count word is
    // stored at *out and the sign-extended entries pointer is returned.

    pair!(
        new_be_bolt_int_get_bolt_states,
        a_be_bolt_int_get_bolt_states
    );

    #[test]
    fn be_bolt_int_get_bolt_states_boundary() {
        fakes::boundary_mapped(
            new_be_bolt_int_get_bolt_states,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ae28);
                let slot = (seed % 4) as u32;
                let ch = ((seed / 4) % 4) as u32;
                let record = record_at(slot, ch);
                let count = r.next_u32();
                put32(c, record.wrapping_add(PROFILE_COUNT), count);
                clear(c, PROFILE_FIX, 0x20);
                put32(c, PROFILE_FIX, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full_lane(&mut r, seed / 2, slot);
                c.g[A2][0] = full_lane(&mut r, seed / 3, ch);
                c.g[A3][0] = full_lane(&mut r, seed / 4, PROFILE_FIX);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_GetRiderBoltStates. ------------------------------------------------------
    // Branches: none besides the two leaf calls and unwinds at call 0 and 1; the old body's
    // `GetRiderProfileAndChar` and `GetBoltStates` calls run their real bodies and are dropped
    // from the comparison (the typed side folds them into Rust); the count word is stored at
    // `*out`, the sign-extended entries pointer returned; whole noncanonical profile (low word
    // used) and character (low word used) results; slot/character select in-range records.

    fn bolt_states_map(c: &mut Cpu, a: &[u64; 7]) -> fakes::Map {
        match a[0] as u32 {
            0x0014_ac70 | 0x0014_ae28 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, a),
        }
    }

    pair!(
        new_beb_bolt_int_get_rider_bolt_states,
        a_beb_bolt_int_get_rider_bolt_states
    );

    #[test]
    fn beb_bolt_int_get_rider_bolt_states_boundary() {
        fakes::boundary_mapped(
            new_beb_bolt_int_get_rider_bolt_states,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_ae60);
                set_unwind(c, seed, 2);
                let slot = (seed % 3) as u32;
                let ch = ((seed / 3) % 4) as u32;
                put64(c, CFG_PROFILE, full_lane(&mut r, seed / 5, slot));
                put64(c, CFG_CHAR, full_lane(&mut r, seed / 7, ch));
                put32(
                    c,
                    record_at(slot, ch).wrapping_add(PROFILE_COUNT),
                    r.next_u32(),
                );
                clear(c, PROFILE_FIX, 0x20);
                put32(c, PROFILE_FIX, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full_lane(&mut r, seed / 2, 3);
                c.g[A2][0] = full_lane(&mut r, seed / 4, PROFILE_FIX);
                c.g[A3][0] = full64(&mut r);
            },
            bolt_states_map,
            &[],
        );
    }

    // --- BEBoltInt_SaveEquipFlags. ----------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: count zero and
    // negative return the sign-extended count in v0; count 1..3 runs the loop; flag entries with
    // bit 4 set (sets bit 2) and clear (clears bit 2), preserving all other bits; high words of
    // slot/character ignored; loop back-edge event check never due at 60 Hz.

    pair!(
        new_be_bolt_int_save_equip_flags,
        a_be_bolt_int_save_equip_flags
    );

    #[test]
    fn be_bolt_int_save_equip_flags_boundary() {
        fakes::boundary_mapped(
            new_be_bolt_int_save_equip_flags,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_aea8);
                let slot = (seed % 3) as u32;
                let ch = ((seed / 3) % 10) as u32;
                let record = record_at(slot, ch);
                let count: i32 = match (seed / 30) % 6 {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => -5,
                };
                put32(c, record.wrapping_add(PROFILE_COUNT), count as u32);
                if count > 0 {
                    for i in 0..count as u32 {
                        let e = record
                            .wrapping_add(PROFILE_ENTRIES)
                            .wrapping_add(i * PROFILE_ENTRY_SIZE);
                        let flags = match (seed + i as u32) % 5 {
                            0 => 0,
                            1 => 0x10,
                            2 => 0xffff,
                            3 => 0x04,
                            _ => (r.next_u32() & 0xffff) as u16,
                        };
                        put16(c, e, r.next_u32() as u16);
                        put16(c, e.wrapping_add(PROFILE_ENTRY_FLAGS), flags);
                    }
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full_lane(&mut r, seed / 2, slot);
                c.g[A2][0] = full_lane(&mut r, seed / 3, ch);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_SumEquippedBoltValue. ----------------------------------------------------
    // Branches: count <= 0 (zero, whole -1) returns 0 after both calls; count 1..3 runs the loop;
    // key-table index negative (item null) and 0..3; flags bit 4 set/unset; values positive and
    // negative with 32-bit wrapping sum; whole character lane forwarded to both calls;
    // unwinds at calls 0 and 1; the key table a live typed "Profile Bolts Map" (half of the
    // seeds, each count both ways) or guest halfwords.

    pair!(
        new_be_bolt_int_sum_equipped_bolt_value,
        a_be_bolt_int_sum_equipped_bolt_value
    );

    #[test]
    fn be_bolt_int_sum_equipped_bolt_value_boundary() {
        fakes::boundary(new_be_bolt_int_sum_equipped_bolt_value, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_b478);
            set_unwind(c, seed, 2);
            let slot = (seed % 3) as u32;
            let ch_low = ((seed / 3) % 4) as u32;
            let ch = (high_bits(&mut r, seed / 2) & 0xffff_ffff_0000_0000) | ch_low as u64;
            let record = record_at(slot, ch_low);
            let count = match (seed / 12) % 5 {
                0 => 0u64,
                1 => u64::MAX,
                2 => 1,
                3 => 2,
                _ => (1u64 << 32) | 1,
            };
            put64(c, CFG_COUNT, count);
            put64(c, CFG_BOLTS, full_lane(&mut r, seed / 3, BOLTS_ARRAY));
            clear(c, BOLTS_ARRAY, BOLT_STRIDE * 4);
            for i in 0..4u32 {
                let b = BOLTS_ARRAY.wrapping_add(i * BOLT_STRIDE);
                let key = match (seed + i as u32) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => r.next_u32() % 4,
                };
                put16(c, b.wrapping_add(BOLT_KEY), key as u16);
                let value = match (seed + i as u32) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xfffe,
                    _ => (r.next_u32() & 0xffff) as u16,
                };
                put16(c, b.wrapping_add(BOLT_VALUE), value);
            }
            clear(c, KEY_TABLE_FIX, 0x40);
            for k in 0..8u32 {
                let idx: i16 = match (seed + k) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => -1,
                    4 => 3,
                    _ => (r.next_u32() % 4) as i16,
                };
                put16(c, KEY_TABLE_FIX.wrapping_add(2 * k), idx as u16);
            }
            put32(c, record.wrapping_add(PROFILE_KEY_TABLE), KEY_TABLE_FIX);
            if (seed / 6) % 2 == 1 {
                c.note_block(KEY_TABLE_FIX, 0x40);
                adopt_profile_bolts_map(c, KEY_TABLE_FIX);
            }
            for j in 0..4u32 {
                let e = record
                    .wrapping_add(PROFILE_ENTRIES)
                    .wrapping_add(j * PROFILE_ENTRY_SIZE);
                let flags = if (seed / 6 + j as u32) % 3 == 0 {
                    0
                } else {
                    0x10 | ((r.next_u32() & 0xffff) as u16 & !0x10)
                };
                put16(c, e, r.next_u32() as u16);
                put16(c, e.wrapping_add(PROFILE_ENTRY_FLAGS), flags);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full_lane(&mut r, seed / 4, slot);
            c.g[A2][0] = ch;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEBoltInt_UnlockBolt. --------------------------------------------------------------
    // Branches: count <= 0 (zero, whole -1) skips the bolt loop; count 1..3 loops with matching
    // scale10(-key) entries (second owned call with signed key) and non-matching entries;
    // FindBoltIndex negative (null entry), positive indices 0/1/2 and a positive whole with low
    // -1 (entry base-0x38); tail free path (t0 low word 0, including nonzero high words) and paid
    // path (t0 low word 1) with entry scale positive (*10), zero and negative; unwinds across
    // the call sequence (indices 0..13).

    pair!(new_be_bolt_int_unlock_bolt, a_be_bolt_int_unlock_bolt);

    #[test]
    fn be_bolt_int_unlock_bolt_boundary() {
        fakes::boundary(new_be_bolt_int_unlock_bolt, 140, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_b560);
            if seed % 9 == 0 {
                put32(c, CFG_UNWIND, (seed / 9) % 14);
            }
            let rider_low = (seed % 3) as u32;
            let ch_low = ((seed / 3) % 10) as u32;
            let key_low = ((seed / 30) % 6) as u32;
            let rider = (high_bits(&mut r, seed / 2) & 0xffff_ffff_0000_0000) | rider_low as u64;
            let ch = (high_bits(&mut r, seed / 3) & 0xffff_ffff_0000_0000) | ch_low as u64;
            let key = (high_bits(&mut r, seed / 4) & 0xffff_ffff_0000_0000) | key_low as u64;
            let free: u64 = match (seed / 30) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_0000_0000,
                3 => 0x0000_0001_0000_0001,
                _ => full64(&mut r),
            };
            let count: u64 = match (seed / 6) % 5 {
                0 => 0,
                1 => u64::MAX,
                2 => 1,
                3 => 2,
                _ => 3,
            };
            let find_index: u64 = match (seed / 15) % 6 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x0000_0000_ffff_ffff,
                4 => 2,
                _ => (1u64 << 32) | 1,
            };
            put64(c, CFG_INSTANCE, full_lane(&mut r, seed / 5, INSTANCE_FIX));
            put64(c, CFG_INTERFACE, full_lane(&mut r, seed / 6, IFACE_FIX));
            put64(c, CFG_DB, full_lane(&mut r, seed / 5, UNLOCK_DB));
            put64(c, CFG_BOLTS, full_lane(&mut r, seed / 6, UNLOCK_BOLTS));
            put64(c, CFG_COUNT, count);
            put64(c, CFG_FIND_INDEX, find_index);
            put64(c, CFG_TAIL_FREE, full64(&mut r));
            put64(c, CFG_TAIL_PAID, full64(&mut r));
            clear(c, UNLOCK_DB, 0x40);
            put32(c, UNLOCK_DB.wrapping_add(DB_ENTRIES), UNLOCK_ENTRIES);
            clear(c, UNLOCK_ENTRIES.wrapping_sub(0x80), 0x200);
            for (idx, field) in [(-1i32, 5i16), (0, 5), (1, -3), (2, 0)] {
                let a = UNLOCK_ENTRIES.wrapping_add((idx as u32).wrapping_mul(BOLT_STRIDE));
                put16(c, a.wrapping_add(BOLT_SCALE), field as u16);
            }
            clear(c, UNLOCK_BOLTS, BOLT_STRIDE * 4);
            for i in 0..4u32 {
                let b = UNLOCK_BOLTS.wrapping_add(i * BOLT_STRIDE);
                let field: i16 = match (seed / 6 + i as u32) % 5 {
                    0 => -(key_low as i16),
                    1 => 5,
                    2 => -3,
                    3 => 0,
                    _ => (r.next_u32() % 40) as i16,
                };
                let bkey: u16 = match (seed + i as u32) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8001,
                    _ => 0x7fff,
                };
                put16(c, b.wrapping_add(BOLT_SCALE), field as u16);
                put16(c, b.wrapping_add(BOLT_KEY), bkey);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = ch;
            c.g[A3][0] = key;
            c.g[T0][0] = free;
        });
    }

    // --- Bolts_IndexBoltsByChar. -------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: count 0 and negative
    // return the sign-extended count; positive count scans 1..4 entries with repeated and
    // changing group bytes (counts increment with 32-bit wrap, first index updates only on a
    // group change); loop back-edge event check never due at 60 Hz.

    pair!(new_bolts_index_bolts_by_char, a_bolts_index_bolts_by_char);

    #[test]
    fn bolts_index_bolts_by_char_boundary() {
        fakes::boundary_mapped(
            new_bolts_index_bolts_by_char,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_c2b0);
                clear(c, SELF, 0x120);
                let count: i32 = match seed % 8 {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => (seed % 6) as i32,
                };
                put32(c, SELF.wrapping_add(0x1c), count as u32);
                put32(c, SELF.wrapping_add(DB_ENTRIES), ENTRY_BASE);
                if count > 0 {
                    let mut groups = [0u8; 4];
                    for i in 0..4u32 {
                        let group = match (seed / 8 + i) % 4 {
                            0 => 0,
                            1 => 1,
                            2 => 1,
                            _ => 2,
                        };
                        groups[i as usize] = group;
                    }
                    clear(c, ENTRY_BASE, 0x38 * 4);
                    for i in 0..count as u32 {
                        put8(
                            c,
                            ENTRY_BASE.wrapping_add(i * BOLT_STRIDE),
                            groups[(i % 4) as usize],
                        );
                    }
                }
                for i in 0..30u32 {
                    put32(c, SELF.wrapping_add(GROUP_COUNT + 4 * i), r.next_u32());
                    put32(c, SELF.wrapping_add(GROUP_FIRST + 4 * i), r.next_u32());
                }
                c.g[A0][0] = full_lane(&mut r, seed / 3, SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_IndexTable2ByChar / Table3 / Table4. -----------------------------------------
    // Shared branches: count 0 and negative return the sign-extended count; positive count scans
    // entries with repeated and changing group bytes (counts increment with wrap, first updates
    // on group change); Table2 clears only the count array and keeps stale first values, while
    // Table3/Table4 clear both arrays with two EA_MemSet calls; unwind at each memset call.

    pair!(new_bolts_index_table2_by_char, a_bolts_index_table2_by_char);

    pair!(new_bolts_index_table3_by_char, a_bolts_index_table3_by_char);

    pair!(new_bolts_index_table4_by_char, a_bolts_index_table4_by_char);

    fn table_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        count_off: u32,
        entries_off: u32,
        counts_off: u32,
        firsts_off: u32,
        stride: u32,
        size: u32,
    ) {
        clear(c, SELF, size);
        let count: i32 = match seed % 8 {
            0 => 0,
            1 => -1,
            2 => 1,
            3 => 2,
            4 => 3,
            5 => 4,
            _ => (seed % 6) as i32,
        };
        put32(c, SELF.wrapping_add(count_off), count as u32);
        put32(c, SELF.wrapping_add(entries_off), ENTRY_BASE);
        if count > 0 {
            clear(c, ENTRY_BASE, stride * 4);
            for i in 0..count as u32 {
                let group = match (seed / 8 + i) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 1,
                    _ => 2,
                };
                put8(c, ENTRY_BASE.wrapping_add(i * stride), group);
            }
        }
        for i in 0..30u32 {
            put32(c, SELF.wrapping_add(counts_off + 4 * i), r.next_u32());
            put32(c, SELF.wrapping_add(firsts_off + 4 * i), r.next_u32());
        }
        c.g[A0][0] = full_lane(r, seed / 3, SELF);
        c.g[A1][0] = full64(r);
        c.g[A2][0] = full64(r);
        c.g[A3][0] = full64(r);
    }

    #[test]
    fn bolts_index_table2_by_char_boundary() {
        fakes::boundary(new_bolts_index_table2_by_char, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_c320);
            set_unwind(c, seed, 1);
            table_fixture(
                c,
                &mut r,
                seed,
                TABLE2_COUNT,
                TABLE2_ENTRIES,
                TABLE2_GROUP_COUNT,
                TABLE2_GROUP_FIRST,
                TABLE2_STRIDE,
                0x300,
            );
        });
    }

    #[test]
    fn bolts_index_table3_by_char_boundary() {
        fakes::boundary(new_bolts_index_table3_by_char, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_c3c8);
            set_unwind(c, seed, 2);
            table_fixture(
                c,
                &mut r,
                seed,
                TABLE3_COUNT,
                TABLE3_ENTRIES,
                TABLE3_GROUP_COUNT,
                TABLE3_GROUP_FIRST,
                TABLE3_STRIDE,
                0x400,
            );
        });
    }

    #[test]
    fn bolts_index_table4_by_char_boundary() {
        fakes::boundary(new_bolts_index_table4_by_char, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_c488);
            set_unwind(c, seed, 2);
            table_fixture(
                c,
                &mut r,
                seed,
                0x28,
                TABLE4_ENTRIES,
                TABLE4_GROUP_COUNT,
                TABLE4_GROUP_FIRST,
                TABLE4_STRIDE,
                0x500,
            );
        });
    }

    // --- Bolts_InitDB. ----------------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; clears the
    // eleven header words 0x00..0x28 (not 0x2c and beyond, not the high word of the pointer) and
    // returns the whole incoming a0 lane.

    pair!(new_bolts_init_db, a_bolts_init_db);

    #[test]
    fn bolts_init_db_boundary() {
        fakes::boundary_mapped(
            new_bolts_init_db,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_c620);
                for i in 0..0x40u32 / 4 {
                    put32(c, INIT_DB.wrapping_add(4 * i), r.next_u32() | 1);
                }
                c.g[A0][0] = full_lane(&mut r, seed, INIT_DB);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_DestroyDB. -------------------------------------------------------------------
    // Branches: flags bit 0 clear (only free call, returns its whole v0) and set (free then
    // delete, returns delete's whole v0), including high words on self and flags; unwinds at the
    // free call and the delete call.

    pair!(new_bolts_destroy_db, a_bolts_destroy_db);

    #[test]
    fn bolts_destroy_db_boundary() {
        fakes::boundary(new_bolts_destroy_db, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_c658);
            let flags = match (seed / 3) % 6 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x0000_0001_0000_0001,
                _ => full64(&mut r),
            };
            put64(c, CFG_FREE, full64(&mut r));
            put64(c, CFG_DELETE, full64(&mut r));
            set_unwind(c, seed, if flags & 1 != 0 { 2 } else { 1 });
            c.g[A0][0] = full_lane(&mut r, seed / 2, DB_SELF);
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Bolts_FreeDB. ----------------------------------------------------------------------
    // Branches: first buffer null (no free) and non-null (free whole loaded word); second
    // buffer (+0x18) null and non-null; all eleven sub-block EA_MemSet calls (0x78 bytes each);
    // returns the last call's whole v0 (second free when present, else the last memset);
    // unwinds across the up to 13 calls.

    pair!(new_bolts_free_db, a_bolts_free_db);

    #[test]
    fn bolts_free_db_boundary() {
        fakes::boundary(new_bolts_free_db, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_d240);
            set_unwind(c, seed, 13);
            fill(c, &mut r, FREE_DB_FIX, 0x600 / 4);
            let first = if seed % 4 == 0 {
                0
            } else if seed % 4 == 1 {
                0x8000_0000
            } else {
                r.next_u32()
            };
            let second = if seed % 3 == 0 { 0 } else { r.next_u32() };
            put32(c, FREE_DB_FIX, first);
            put32(c, FREE_DB_FIX.wrapping_add(0x18), second);
            c.g[A0][0] = full_lane(&mut r, seed / 2, FREE_DB_FIX);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Bolts_FindBoltIndex. --------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: lookup table
    // non-null (key index shifted from low 32 bits, including wrap) returning sign-extended
    // halfwords; lookup null linear scan with first + count wrapped in 32 bits and sign-extended,
    // empty ranges, negative first (entry before the base), hit and miss, key whole-lane compare
    // with noncanonical high words, sign-extended index return; loop back-edge event check never
    // due at 60 Hz.

    pair!(new_bolts_find_bolt_index, a_bolts_find_bolt_index);

    #[test]
    fn bolts_find_bolt_index_boundary() {
        fakes::boundary_mapped(
            new_bolts_find_bolt_index,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_d448);
                clear(c, SELF, 0x520);
                let group = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x4000_0000,
                    5 => 0xc000_0000,
                    6 => r.next_u32() & 7,
                    _ => 7,
                };
                let slot = SELF.wrapping_add(group.wrapping_shl(2));
                let key_low = match (seed / 8) % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 7,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    6 => r.next_u32() & 7,
                    _ => 4,
                };
                let key_high = match (seed / 64) % 4 {
                    0 => 0u64,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => (r.next_u32() as u64) << 32,
                };
                let key = key_high | key_low as u64;
                if (seed / 32) % 2 == 0 {
                    put32(c, slot.wrapping_add(GROUP_SLOT_INDEX), TABLE_FIX);
                    let value: i16 = match (seed / 16) % 4 {
                        0 => 0,
                        1 => -1,
                        2 => 0x7fff,
                        _ => i16::MIN,
                    };
                    put16(
                        c,
                        TABLE_FIX.wrapping_add(key_low.wrapping_shl(1)),
                        value as u16,
                    );
                } else {
                    put32(c, slot.wrapping_add(GROUP_SLOT_INDEX), 0);
                    let pairs: [(u32, u32); 12] = [
                        (0, 4),
                        (1, 3),
                        (2, 2),
                        (0xffff_ffff, 4),
                        (0xffff_fffe, 3),
                        (3, 0),
                        (4, 0xffff_ffff),
                        (0x8000_0000, 4),
                        (0x8000_0000, 0),
                        (0x7fff_ffff, 1),
                        (2, 0xffff_ffff),
                        (0, 0),
                    ];
                    let (first, count) = pairs[((seed / 8) % 12) as usize];
                    put32(c, slot.wrapping_add(GROUP_FIRST), first);
                    put32(c, slot.wrapping_add(GROUP_COUNT), count);
                    put32(c, SELF.wrapping_add(DB_ENTRIES), ENTRY_BASE);
                    for idx in -4i32..8 {
                        let a = ENTRY_BASE.wrapping_add((idx as u32).wrapping_mul(BOLT_STRIDE));
                        let k = match ((seed / 256) + idx as u32) % 4 {
                            0 => key_low as u16,
                            1 => 0x7fff,
                            2 => 0x8000,
                            _ => 0,
                        };
                        put16(c, a.wrapping_add(BOLT_KEY), k);
                    }
                }
                c.g[A0][0] = full_lane(&mut r, seed / 2, SELF);
                c.g[A1][0] = full_lane(&mut r, seed / 3, group);
                c.g[A2][0] = key;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
