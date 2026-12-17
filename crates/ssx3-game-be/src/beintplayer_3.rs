//! `beintplayer_3` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintplayer-3`): the BACKEND player-interface profile/character accessors,
//! the rival-challenge and event-locked flag bits, the player-slot field accessors and the
//! message-group flag setter from `src/be/beintplayer.cpp`.
//!
//! The player slots (`0x534fe0`, 28 bytes each), the profile library (`0x4a6ca8`, profile stride
//! `0x9b50`, character stride `0xf88`), the race/location table (`0x5305b0`: location index at
//! `+0x40`, mode byte at `+0x48`), the peak table (`0x43d950`, stride `0x64`, kind at `+0x54`)
//! and the 64-bit challenge word (`+0x278`) and 32-bit message-flag words (`+0xf08`) stay in
//! guest RAM at their real layouts, reached through the named offsets below. Calls into code
//! that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included), so the call logs match the generated bodies'. The
//! event-type jump tables (`0x45a1f0`, `0x45a210`) are folded into typed matches on the event
//! kind (only the low 32 bits of the kind select the case, as the generated bodies cast it).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and the jump-table reads. The adapters
//! reproduce the live `v0` each old body leaves (challenge/message word after a store, `2` or
//! `1` for an invalid kind, `0x460000` for an out-of-range event, the slot offset after the
//! slot-field setters). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `BE_GetRiderProfile(rider)` (0x14a0e0).
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
/// `BENewPlayerInt_GetSlot(index)` (0x147798).
const BENEW_PLAYER_INT_GET_SLOT: u32 = 0x0014_7798;
/// `BE_TestCharProfileFlag(profile_char, flag)` (0x1523e8).
const BE_TEST_CHAR_PROFILE_FLAG: u32 = 0x0015_23e8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Player-slot records (`D_00534FE0`), 28 bytes each.
const PLAYER_TABLE: u32 = 0x0053_4fe0;
const PLAYER_STRIDE: u32 = 0x1c;
const PLAYER_CHARACTER: u32 = 0x11;
const PLAYER_ALT_CHARACTER: u32 = 0x12;
const PLAYER_FIELD_14: u32 = 0x14;
const PLAYER_FIELD_18: u32 = 0x18;

/// Character-profile library (`D_004A6CA8`).
const PROFILE_LIB: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;
const CHALLENGE_WORD: u32 = 0x278;
const MESSAGE_FLAGS: u32 = 0xf08;

/// `D_005305B0`: race/location index at `+0x40`, mode byte at `+0x48`.
const RACE_TABLE: u32 = 0x0053_05b0;
const RACE_LOCATION_INDEX: u32 = RACE_TABLE + 0x40;
const RACE_MODE: u32 = RACE_TABLE + 0x48;

/// Peak records (`0x43d950`), 100 bytes each; the peak kind at `+0x54`.
const PEAK_TABLE: u32 = 0x0043_d950;
const PEAK_STRIDE: u32 = 0x64;
const PEAK_KIND: u32 = 0x54;

/// The out-of-range `v0` left by `BENewPlayerInt_SetEventTypeFlag`.
const EVENT_OUT_OF_RANGE_V0: u64 = 0x0046_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn player_record(slot: u32) -> u32 {
    PLAYER_TABLE.wrapping_add(slot.wrapping_mul(PLAYER_STRIDE))
}

#[inline]
fn profile_record(profile: u32, character: u32) -> u32 {
    PROFILE_LIB
        .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn rider_profile(c: &mut Cpu, index: u64) -> R<u32> {
    Ok(call_full(c, BE_GET_RIDER_PROFILE, [index, 0, 0, 0, 0, 0, 0, 0])? as u32)
}

fn player_slot(c: &mut Cpu, index: u64) -> R<u32> {
    Ok(call_full(c, BENEW_PLAYER_INT_GET_SLOT, [index, 0, 0, 0, 0, 0, 0, 0])? as u32)
}

/// The signed character id (`lb` sign-extended, low word) of a player slot's record.
fn character_id(c: &mut Cpu, slot: u32) -> u32 {
    let at = player_record(slot).wrapping_add(PLAYER_CHARACTER);
    c.lb(at) as u32
}

// --- BENewPlayerInt_CharProfileCall523e8 (0x145e68). --------------------------------------------

/// `int BENewPlayerInt_CharProfileCall523e8(self, player, kind)` (0x145e68): resolve the
/// player's profile and slot, read the slot's signed character id and forward the profile
/// record `profileLib[profile][character]` and the whole 64-bit `kind` to
/// `BE_TestCharProfileFlag`.
pub fn be_new_player_int_char_profile_call523e8(c: &mut Cpu, player: u64, kind: u64) -> R<u64> {
    let profile = rider_profile(c, player)?;
    let slot = player_slot(c, player)?;
    let character = character_id(c, slot);
    let record = profile_record(profile, character);
    call_full(
        c,
        BE_TEST_CHAR_PROFILE_FLAG,
        [sx(record), kind, 0, 0, 0, 0, 0, 0],
    )
}

// --- BENewPlayerInt_GetAltCharacter (0x147410). -----------------------------------------------

/// `s8 BENewPlayerInt_GetAltCharacter(self, index)` (0x147410): the signed alternate-character
/// byte (`+0x12`) of the player record the player in `index` uses.
pub fn be_new_player_int_get_alt_character(c: &mut Cpu, index: u64) -> R<u64> {
    let slot = player_slot(c, index)?;
    let at = player_record(slot).wrapping_add(PLAYER_ALT_CHARACTER);
    Ok(c.lb(at))
}

// --- BENewPlayerInt_GetEventTypeFlag (0x146a70). ----------------------------------------------

/// `int BENewPlayerInt_GetEventTypeFlag(self, index, character, kind)` (0x146a70): bit
/// `kind + 8` (bits 14..=19) of the 64-bit challenge word of `profileLib[profile][character]`
/// for event kinds 6..=11; other kinds return 0. Only the low word of `kind` selects the case.
pub fn be_new_player_int_get_event_type_flag(
    c: &mut Cpu,
    index: u64,
    character: u32,
    kind: u32,
) -> R<u64> {
    let profile = rider_profile(c, index)?;
    if kind.wrapping_sub(6) >= 6 {
        return Ok(0);
    }
    let record = profile_record(profile, character);
    let word = c.ld(record.wrapping_add(CHALLENGE_WORD));
    let bit = kind.wrapping_add(8);
    Ok((word >> bit) & 1)
}

// --- BENewPlayerInt_SetPeakFlag (0x146320). ---------------------------------------------------

/// `void BENewPlayerInt_SetPeakFlag(self, index, kind, flag, value)` (0x146320): set one bit
/// (kind 0..=2, time challenge bits 3..=5 when `flag` is nonzero, points bits 0..=2 otherwise)
/// of the rider's 64-bit challenge word to `value & 1`. Kinds compared whole 64-bit; other
/// kinds store nothing and leave `2` in `v0`. Returns the old body's live `v0`.
pub fn be_new_player_int_set_peak_flag(
    c: &mut Cpu,
    index: u64,
    kind: u64,
    flag: u64,
    value: u64,
) -> R<u64> {
    let profile = rider_profile(c, index)?;
    let slot = player_slot(c, index)?;
    let character = character_id(c, slot);
    let time = flag != 0;
    let shift = match kind {
        0 => {
            if time {
                3
            } else {
                0
            }
        }
        1 => {
            if time {
                4
            } else {
                1
            }
        }
        2 => {
            if time {
                5
            } else {
                2
            }
        }
        _ => return Ok(2),
    };
    let at = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
    let word = c.ld(at);
    let updated = (word & !(1u64 << shift)) | ((value & 1) << shift);
    c.sd(at, updated);
    Ok(updated)
}

// --- BENewPlayerInt_GetCurrentPeakFlagB (0x1466a0). -------------------------------------------

/// `int BENewPlayerInt_GetCurrentPeakFlagB(self, index)` (0x1466a0): bit `6..=8` (when the mode
/// byte at `0x5305f8` is 5) or `9..=11` (otherwise) of the rider's challenge word, selected by
/// the current location's peak kind (`0..=2`); other kinds return 0.
pub fn be_new_player_int_get_current_peak_flag_b(c: &mut Cpu, index: u64) -> R<u64> {
    let profile = rider_profile(c, index)?;
    let slot = player_slot(c, index)?;
    let character = character_id(c, slot);

    let location = c.lw(RACE_LOCATION_INDEX) as u32;
    let peak = PEAK_TABLE
        .wrapping_add(location.wrapping_mul(PEAK_STRIDE))
        .wrapping_add(PEAK_KIND);
    let kind = c.lw(peak) as u32 as i32;
    let base = if c.lb(RACE_MODE) == 5 { 6 } else { 9 };
    let bit = match kind {
        0 => base,
        1 => base + 1,
        2 => base + 2,
        _ => return Ok(0),
    };
    let at = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
    let word = c.ld(at);
    Ok((word >> bit) & 1)
}

// --- BENewPlayerInt_SetPeakFlagB (0x1468b0). --------------------------------------------------

/// `void BENewPlayerInt_SetPeakFlagB(self, index, character, kind, flag, value)` (0x1468b0):
/// set one bit (kinds 0..=2: bits 6..=8 when `flag` is nonzero, bits 9..=11 otherwise) of the
/// selected character's challenge word to `value & 1`. `kind` and `flag` are compared whole
/// 64-bit; other kinds store nothing and leave `1` (negative kind) or `2` (kind >= 3) in `v0`.
pub fn be_new_player_int_set_peak_flag_b(
    c: &mut Cpu,
    index: u64,
    character: u32,
    kind: u64,
    flag: u64,
    value: u64,
) -> R<u64> {
    let profile = rider_profile(c, index)?;
    let time = flag != 0;
    let shift = match kind {
        0 => {
            if time {
                6
            } else {
                9
            }
        }
        1 => {
            if time {
                7
            } else {
                10
            }
        }
        2 => {
            if time {
                8
            } else {
                11
            }
        }
        _ => {
            return Ok(if (kind as i64) < 2 { 1 } else { 2 });
        }
    };
    let at = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
    let word = c.ld(at);
    let updated = (word & !(1u64 << shift)) | ((value & 1) << shift);
    c.sd(at, updated);
    Ok(updated)
}

// --- BENewPlayerInt_SetEventTypeFlag (0x146c10). ----------------------------------------------

/// `void BENewPlayerInt_SetEventTypeFlag(self, index, character, event, value)` (0x146c10):
/// for event kinds 6..=11 (low word) set bit `event + 8` (bits 14..=19) of the selected
/// character's challenge word to `value & 1`; other events store nothing and leave
/// `0x460000` in `v0`.
pub fn be_new_player_int_set_event_type_flag(
    c: &mut Cpu,
    index: u64,
    character: u32,
    event: u32,
    value: u64,
) -> R<u64> {
    let profile = rider_profile(c, index)?;
    if event.wrapping_sub(6) >= 6 {
        return Ok(EVENT_OUT_OF_RANGE_V0);
    }
    let at = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
    let bit = event.wrapping_add(8);
    let word = c.ld(at);
    let updated = (word & !(1u64 << bit)) | ((value & 1) << bit);
    c.sd(at, updated);
    Ok(updated)
}

// --- BENewPlayerInt_GetSlotField4 / SetSlotField4 (0x147698 / 0x1476d8). -----------------------

/// `int BENewPlayerInt_GetSlotField4(self, index)` (0x147698): the word at `+0x14` of the
/// rider's slot record.
pub fn be_new_player_int_get_slot_field4(c: &mut Cpu, index: u64) -> R<u64> {
    slot_field_get(c, index, PLAYER_FIELD_14)
}

/// `void BENewPlayerInt_SetSlotField4(self, index, value)` (0x1476d8): store the low word of
/// `value` at `+0x14` of the rider's slot record. Leaves the sign-extended slot offset in `v0`.
pub fn be_new_player_int_set_slot_field4(c: &mut Cpu, index: u64, value: u32) -> R<u64> {
    slot_field_set(c, index, value, PLAYER_FIELD_14)
}

// --- BENewPlayerInt_GetSlotField8 / SetSlotField8 (0x147718 / 0x147758). -----------------------

/// `int BENewPlayerInt_GetSlotField8(self, index)` (0x147718): the word at `+0x18` of the
/// rider's slot record.
pub fn be_new_player_int_get_slot_field8(c: &mut Cpu, index: u64) -> R<u64> {
    slot_field_get(c, index, PLAYER_FIELD_18)
}

/// `void BENewPlayerInt_SetSlotField8(self, index, value)` (0x147758): store the low word of
/// `value` at `+0x18` of the rider's slot record. Leaves the sign-extended slot offset in `v0`.
pub fn be_new_player_int_set_slot_field8(c: &mut Cpu, index: u64, value: u32) -> R<u64> {
    slot_field_set(c, index, value, PLAYER_FIELD_18)
}

fn slot_field_get(c: &mut Cpu, index: u64, offset: u32) -> R<u64> {
    let slot = player_slot(c, index)?;
    let at = player_record(slot).wrapping_add(offset);
    Ok(c.lw(at))
}

fn slot_field_set(c: &mut Cpu, index: u64, value: u32, offset: u32) -> R<u64> {
    let slot = player_slot(c, index)?;
    let slot_offset = slot.wrapping_mul(PLAYER_STRIDE);
    let at = PLAYER_TABLE.wrapping_add(slot_offset).wrapping_add(offset);
    c.sw(at, value as u64);
    Ok(sx(slot_offset))
}

// --- BENewPlayerInt_SetMessageFlag (0x147a30). -----------------------------------------------

/// `void BENewPlayerInt_SetMessageFlag(self, index, bit, set)` (0x147a30): set (`set != 0`) or
/// clear bit `bit` of the 32-bit message-flag words at `+0xf08` of the selected character's
/// profile record. Word index is `bit / 32` (signed 32-bit truncating), bit `bit & 31`; the
/// sign test uses the whole 64-bit `bit`. Returns the sign-extended updated word in `v0`.
pub fn be_new_player_int_set_message_flag(c: &mut Cpu, index: u64, bit: u64, set: u64) -> R<u64> {
    let profile = rider_profile(c, index)?;
    let slot = player_slot(c, index)?;
    let character = character_id(c, slot);
    let base = profile_record(profile, character).wrapping_add(MESSAGE_FLAGS);

    let bit_low = bit as u32;
    let numerator = if (bit as i64) >= 0 {
        bit_low
    } else {
        bit_low.wrapping_add(0x1f)
    };
    let word_index = (numerator as i32) >> 5;
    let at = base.wrapping_add((word_index as u32) << 2);
    let remainder = bit_low.wrapping_sub((word_index as u32) << 5);
    let mask = 1u32.wrapping_shl(remainder & 31);
    let word = c.lw(at) as u32;
    let updated = if set == 0 { word & !mask } else { word | mask };
    c.sw(at, updated as u64);
    Ok(sx(updated))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_new_player_int_char_profile_call523e8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_char_profile_call523e8(c, arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_get_alt_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_get_alt_character(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_get_event_type_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_get_event_type_flag(c, arg64(c, 1), arg(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_set_peak_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_set_peak_flag(c, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_get_current_peak_flag_b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_get_current_peak_flag_b(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_set_peak_flag_b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_set_peak_flag_b(
        c,
        arg64(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64(c, ra, r);
}

fn a_be_new_player_int_set_event_type_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        be_new_player_int_set_event_type_flag(c, arg64(c, 1), arg(c, 2), arg(c, 3), arg64(c, 4));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_get_slot_field4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_get_slot_field4(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_set_slot_field4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_set_slot_field4(c, arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_get_slot_field8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_get_slot_field8(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_set_slot_field8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_set_slot_field8(c, arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_be_new_player_int_set_message_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_set_message_flag(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_5e68,
        a_be_new_player_int_char_profile_call523e8,
        "BENewPlayerInt_CharProfileCall523e8",
    ),
    (
        0x0014_7410,
        a_be_new_player_int_get_alt_character,
        "BENewPlayerInt_GetAltCharacter",
    ),
    (
        0x0014_6a70,
        a_be_new_player_int_get_event_type_flag,
        "BENewPlayerInt_GetEventTypeFlag",
    ),
    (
        0x0014_6320,
        a_be_new_player_int_set_peak_flag,
        "BENewPlayerInt_SetPeakFlag",
    ),
    (
        0x0014_66a0,
        a_be_new_player_int_get_current_peak_flag_b,
        "BENewPlayerInt_GetCurrentPeakFlagB",
    ),
    (
        0x0014_68b0,
        a_be_new_player_int_set_peak_flag_b,
        "BENewPlayerInt_SetPeakFlagB",
    ),
    (
        0x0014_6c10,
        a_be_new_player_int_set_event_type_flag,
        "BENewPlayerInt_SetEventTypeFlag",
    ),
    (
        0x0014_7698,
        a_be_new_player_int_get_slot_field4,
        "BENewPlayerInt_GetSlotField4",
    ),
    (
        0x0014_76d8,
        a_be_new_player_int_set_slot_field4,
        "BENewPlayerInt_SetSlotField4",
    ),
    (
        0x0014_7718,
        a_be_new_player_int_get_slot_field8,
        "BENewPlayerInt_GetSlotField8",
    ),
    (
        0x0014_7758,
        a_be_new_player_int_set_slot_field8,
        "BENewPlayerInt_SetSlotField8",
    ),
    (
        0x0014_7a30,
        a_be_new_player_int_set_message_flag,
        "BENewPlayerInt_SetMessageFlag",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintplayer_3`).
    const GATE: u32 = DATA + 0x3150;
    const MAGIC: u32 = 0x5e23_0016;

    // This module's private fixture range: DATA + 0xc4_0000 .. DATA + 0xc8_0000.
    const RESULT: u32 = DATA + 0xc4_0000;

    /// The jump tables the old bodies read (folded into typed matches).
    const EVENT_TYPE_FLAG_TABLE: u32 = 0x0045_a1f0;
    const EVENT_TYPE_FLAG_TARGETS: [u32; 6] = [
        0x0014_6abc,
        0x0014_6af0,
        0x0014_6b24,
        0x0014_6b58,
        0x0014_6b8c,
        0x0014_6bc0,
    ];
    const SET_EVENT_TYPE_FLAG_TABLE: u32 = 0x0045_a210;
    const SET_EVENT_TYPE_FLAG_TARGETS: [u32; 6] = [
        0x0014_6c64,
        0x0014_6c8c,
        0x0014_6cb8,
        0x0014_6ce4,
        0x0014_6d10,
        0x0014_6d3c,
    ];

    fn profile_for(rider: u32) -> u32 {
        rider % 3
    }

    fn slot_for(rider: u32) -> u32 {
        (rider / 3) % 4
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn lane_with_low(r: &mut Rng, low: u32) -> u64 {
        let hi = match r.next_u32() % 4 {
            0 => 0u32,
            1 => u32::MAX,
            2 => 0xdead_beef,
            _ => r.next_u32(),
        };
        ((hi as u64) << 32) | low as u64
    }

    /// The low word of a sign-extended byte (`lb` followed by `as u32`).
    fn signed_byte(byte: u8) -> u32 {
        (byte as i8 as i32) as u32
    }

    fn test_byte(seed: u32) -> u8 {
        [0u8, 1, 2, 3, 0xfc, 0xfd, 0xfe, 0xff][(seed % 8) as usize]
    }

    fn put_table(c: &mut Cpu, base: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(base + 4 * i as u32, *w);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_get_rider_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_rider_profile),
                ssx3_ee::s01::f_0014a0e0__generated,
            );
        }
        let rider = c.g[A0][0] as u32;
        c.g[V0][0] = profile_for(rider) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_slot(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_slot),
                ssx3_ee::s01::f_00147798__generated,
            );
        }
        let rider = c.g[A0][0] as u32;
        c.g[V0][0] = slot_for(rider) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_test_char_profile_flag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_test_char_profile_flag),
                ssx3_ee::s01::f_001523e8__generated,
            );
        }
        let record = c.g[A0][0] as u32;
        let flag = c.g[A1][0] as u32;
        c.g[V0][0] = (((record >> 8) ^ flag) & 1) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0E0),
                fake_get_rider_profile,
                prev_cell(fake_get_rider_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147798),
                fake_get_slot,
                prev_cell(fake_get_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001523E8),
                fake_test_char_profile_flag,
                prev_cell(fake_test_char_profile_flag),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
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

    /// The word address `SetMessageFlag` computes for `bit` (for fixture seeding only).
    fn message_word_addr(profile: u32, character: u32, bit: u64) -> u32 {
        let bit_low = bit as u32;
        let numerator = if (bit as i64) >= 0 {
            bit_low
        } else {
            bit_low.wrapping_add(0x1f)
        };
        let word_index = (numerator as i32) >> 5;
        profile_record(profile, character)
            .wrapping_add(MESSAGE_FLAGS)
            .wrapping_add((word_index as u32) << 2)
    }

    // --- BENewPlayerInt_CharProfileCall523e8. --------------------------------------------------
    // Straight-line (no branches in the body): player profile/slot getters receive the whole
    // 64-bit player lane, the slot's signed character byte selects the profile record, and the
    // whole 64-bit kind reaches BE_TestCharProfileFlag; the callee's whole v0 is returned.

    pair!(
        old_char_profile_call523e8,
        new_char_profile_call523e8,
        ssx3_ee::s01::f_00145e68__generated,
        a_be_new_player_int_char_profile_call523e8
    );

    #[test]
    fn be_new_player_int_char_profile_call523e8_boundary() {
        fakes::boundary(
            old_char_profile_call523e8,
            new_char_profile_call523e8,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5e68);
                let rider = (seed % 12) as u32;
                let slot = slot_for(rider);
                let rec = player_record(slot);
                c.bus
                    .write8(rec.wrapping_add(PLAYER_CHARACTER), test_byte(seed));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane_with_low(&mut r, rider);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BENewPlayerInt_GetAltCharacter. --------------------------------------------------------
    // Straight-line: the whole 64-bit index reaches BENewPlayerInt_GetSlot; the selected player
    // record's signed alternate-character byte (positive and negative) is returned.

    pair!(
        old_get_alt_character,
        new_get_alt_character,
        ssx3_ee::s01::f_00147410__generated,
        a_be_new_player_int_get_alt_character
    );

    #[test]
    fn be_new_player_int_get_alt_character_boundary() {
        fakes::boundary(
            old_get_alt_character,
            new_get_alt_character,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_7410);
                let rider = (seed % 12) as u32;
                let slot = slot_for(rider);
                let rec = player_record(slot);
                c.bus
                    .write8(rec.wrapping_add(PLAYER_ALT_CHARACTER), r.next_u32() as u8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane_with_low(&mut r, rider);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BENewPlayerInt_GetEventTypeFlag. ------------------------------------------------------
    // Branches: kinds 6..=11 (each of the six shift/bit reads, bits 14..=19) and out-of-range
    // kinds 0, 5, 12 and -2 (return 0). Character input low-word 0..=3 with high garbage; the old
    // body's jump table at 0x45a1f0 is supplied.

    pair!(
        old_get_event_type_flag,
        new_get_event_type_flag,
        ssx3_ee::s01::f_00146a70__generated,
        a_be_new_player_int_get_event_type_flag
    );

    #[test]
    fn be_new_player_int_get_event_type_flag_boundary() {
        fakes::boundary(
            old_get_event_type_flag,
            new_get_event_type_flag,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_6a70);
                let rider = (seed % 12) as u32;
                let profile = profile_for(rider);
                let character = ((seed / 5) % 4) as u32;
                let kind = match (seed / 12) % 10 {
                    0 => 0u32,
                    1 => 5,
                    2 => 6,
                    3 => 7,
                    4 => 8,
                    5 => 9,
                    6 => 10,
                    7 => 11,
                    8 => 12,
                    _ => 0xffff_fffe,
                };
                let word = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
                c.bus.write64(word, full64(&mut r));
                put_table(c, EVENT_TYPE_FLAG_TABLE, &EVENT_TYPE_FLAG_TARGETS);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane_with_low(&mut r, rider);
                c.g[A2][0] = lane_with_low(&mut r, character);
                c.g[A3][0] = lane_with_low(&mut r, kind);
            },
        );
    }

    // --- BENewPlayerInt_SetPeakFlag. -----------------------------------------------------------
    // Branches: flag zero (points bits 0..=2) and nonzero (time bits 3..=5) for each kind 0..=2,
    // plus invalid kinds 3, 0x1_0000_0000 (whole 64-bit compare, low word 0) and u64::MAX
    // (no store, live v0 = 2). Player character byte positive and negative; value low bit 0/1.

    pair!(
        old_set_peak_flag,
        new_set_peak_flag,
        ssx3_ee::s01::f_00146320__generated,
        a_be_new_player_int_set_peak_flag
    );

    #[test]
    fn be_new_player_int_set_peak_flag_boundary() {
        fakes::boundary(old_set_peak_flag, new_set_peak_flag, 108, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_6320);
            let rider = (seed % 12) as u32;
            let profile = profile_for(rider);
            let slot = slot_for(rider);
            let rec = player_record(slot);
            let byte = test_byte(seed);
            c.bus.write8(rec.wrapping_add(PLAYER_CHARACTER), byte);
            let case = (seed / 12) % 9;
            let (flag, kind) = match case {
                0 => (0u64, 0u64),
                1 => (0, 1),
                2 => (0, 2),
                3 => (full64(&mut r) | 1, 0),
                4 => (full64(&mut r) | 1, 1),
                5 => (full64(&mut r) | 1, 2),
                6 => (full64(&mut r) | 1, 3),
                7 => (full64(&mut r) | 1, 0x0000_0001_0000_0000),
                _ => (full64(&mut r) | 1, u64::MAX),
            };
            let word = profile_record(profile, signed_byte(byte)).wrapping_add(CHALLENGE_WORD);
            c.bus.write64(word, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = lane_with_low(&mut r, rider);
            c.g[A2][0] = kind;
            c.g[A3][0] = flag;
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_GetCurrentPeakFlagB. ---------------------------------------------------
    // Branches: mode byte 5 (bits 6..=8) and other modes including a negative byte (bits
    // 9..=11), each for peak kinds 0, 1, 2 (three bits) and kinds 3, -1, 100 (return 0).

    pair!(
        old_get_current_peak_flag_b,
        new_get_current_peak_flag_b,
        ssx3_ee::s01::f_001466a0__generated,
        a_be_new_player_int_get_current_peak_flag_b
    );

    #[test]
    fn be_new_player_int_get_current_peak_flag_b_boundary() {
        fakes::boundary(
            old_get_current_peak_flag_b,
            new_get_current_peak_flag_b,
            144,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_66a0);
                let rider = (seed % 12) as u32;
                let profile = profile_for(rider);
                let slot = slot_for(rider);
                let rec = player_record(slot);
                let byte = test_byte(seed);
                c.bus.write8(rec.wrapping_add(PLAYER_CHARACTER), byte);
                let combo = (seed / 12) % 12;
                let mode_five = combo >= 6;
                let kind = match combo % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    _ => 100,
                };
                let loc = (seed / 7) % 3;
                c.bus.write32(RACE_LOCATION_INDEX, loc);
                let mode = if mode_five {
                    5u8
                } else {
                    match seed % 3 {
                        0 => 0,
                        1 => 4,
                        _ => 0x85,
                    }
                };
                c.bus.write8(RACE_MODE, mode);
                let peak = PEAK_TABLE
                    .wrapping_add(loc.wrapping_mul(PEAK_STRIDE))
                    .wrapping_add(PEAK_KIND);
                c.bus.write32(peak, kind);
                let word = profile_record(profile, signed_byte(byte)).wrapping_add(CHALLENGE_WORD);
                c.bus.write64(word, full64(&mut r));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane_with_low(&mut r, rider);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BENewPlayerInt_SetPeakFlagB. -----------------------------------------------------------
    // Branches: flag zero (bits 9..=11) and nonzero (bits 6..=8) for kinds 0..=2, plus invalid
    // kinds 3, u64::MAX (negative, live v0 = 1) and 0x1_0000_0000 (live v0 = 2) with both flag
    // values. Character low word 0..=3 with high garbage; value bit 0/1.

    pair!(
        old_set_peak_flag_b,
        new_set_peak_flag_b,
        ssx3_ee::s01::f_001468b0__generated,
        a_be_new_player_int_set_peak_flag_b
    );

    #[test]
    fn be_new_player_int_set_peak_flag_b_boundary() {
        fakes::boundary(old_set_peak_flag_b, new_set_peak_flag_b, 144, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_68b0);
            let rider = (seed % 12) as u32;
            let profile = profile_for(rider);
            let character = (seed % 4) as u32;
            let (flag_zero, kind) = match (seed / 12) % 12 {
                0 => (true, 0u64),
                1 => (true, 1),
                2 => (true, 2),
                3 => (false, 0),
                4 => (false, 1),
                5 => (false, 2),
                6 => (true, 3),
                7 => (false, 3),
                8 => (true, u64::MAX),
                9 => (false, u64::MAX),
                10 => (true, 0x0000_0001_0000_0000),
                _ => (false, 0x0000_0001_0000_0000),
            };
            let flag = if flag_zero { 0 } else { full64(&mut r) | 1 };
            let word = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
            c.bus.write64(word, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = lane_with_low(&mut r, rider);
            c.g[A2][0] = lane_with_low(&mut r, character);
            c.g[A3][0] = kind;
            c.g[T0][0] = flag;
            c.g[T1][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_SetEventTypeFlag. ------------------------------------------------------
    // Branches: events 6..=11 (each of the six bit stores, bits 14..=19) and out-of-range events
    // 0, 5, 12 and -1 (no store, live v0 = 0x460000). Event low word selects the case with high
    // garbage; the old body's jump table at 0x45a210 is supplied.

    pair!(
        old_set_event_type_flag,
        new_set_event_type_flag,
        ssx3_ee::s01::f_00146c10__generated,
        a_be_new_player_int_set_event_type_flag
    );

    #[test]
    fn be_new_player_int_set_event_type_flag_boundary() {
        fakes::boundary(
            old_set_event_type_flag,
            new_set_event_type_flag,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_6c10);
                let rider = (seed % 12) as u32;
                let profile = profile_for(rider);
                let character = ((seed / 5) % 4) as u32;
                let event = match (seed / 12) % 10 {
                    0 => 0u32,
                    1 => 5,
                    2 => 6,
                    3 => 7,
                    4 => 8,
                    5 => 9,
                    6 => 10,
                    7 => 11,
                    8 => 12,
                    _ => 0xffff_ffff,
                };
                let word = profile_record(profile, character).wrapping_add(CHALLENGE_WORD);
                c.bus.write64(word, full64(&mut r));
                put_table(c, SET_EVENT_TYPE_FLAG_TABLE, &SET_EVENT_TYPE_FLAG_TARGETS);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane_with_low(&mut r, rider);
                c.g[A2][0] = lane_with_low(&mut r, character);
                c.g[A3][0] = lane_with_low(&mut r, event);
                c.g[T0][0] = full64(&mut r);
            },
        );
    }

    // --- BENewPlayerInt_GetSlotField4. ---------------------------------------------------------
    // Straight-line: whole 64-bit index reaches BENewPlayerInt_GetSlot and the word at +0x14
    // (positive and negative signed values) is returned sign-extended.

    pair!(
        old_get_slot_field4,
        new_get_slot_field4,
        ssx3_ee::s01::f_00147698__generated,
        a_be_new_player_int_get_slot_field4
    );

    #[test]
    fn be_new_player_int_get_slot_field4_boundary() {
        fakes::boundary(old_get_slot_field4, new_get_slot_field4, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_7698);
            let rider = (seed % 12) as u32;
            let slot = slot_for(rider);
            let rec = player_record(slot);
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_14), r.next_u32());
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_18), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = lane_with_low(&mut r, rider);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_SetSlotField4. ---------------------------------------------------------
    // Straight-line: the whole 64-bit index reaches BENewPlayerInt_GetSlot, the low word of the
    // whole 64-bit value is stored at +0x14, and the sign-extended slot offset is left in v0.

    pair!(
        old_set_slot_field4,
        new_set_slot_field4,
        ssx3_ee::s01::f_001476d8__generated,
        a_be_new_player_int_set_slot_field4
    );

    #[test]
    fn be_new_player_int_set_slot_field4_boundary() {
        fakes::boundary(old_set_slot_field4, new_set_slot_field4, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_76d8);
            let rider = (seed % 12) as u32;
            let slot = slot_for(rider);
            let rec = player_record(slot);
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_14), r.next_u32());
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_18), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = lane_with_low(&mut r, rider);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_GetSlotField8. ---------------------------------------------------------
    // Straight-line: whole 64-bit index reaches BENewPlayerInt_GetSlot and the word at +0x18
    // (positive and negative signed values) is returned sign-extended.

    pair!(
        old_get_slot_field8,
        new_get_slot_field8,
        ssx3_ee::s01::f_00147718__generated,
        a_be_new_player_int_get_slot_field8
    );

    #[test]
    fn be_new_player_int_get_slot_field8_boundary() {
        fakes::boundary(old_get_slot_field8, new_get_slot_field8, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_7718);
            let rider = (seed % 12) as u32;
            let slot = slot_for(rider);
            let rec = player_record(slot);
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_14), r.next_u32());
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_18), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = lane_with_low(&mut r, rider);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_SetSlotField8. ---------------------------------------------------------
    // Straight-line: the whole 64-bit index reaches BENewPlayerInt_GetSlot, the low word of the
    // whole 64-bit value is stored at +0x18, and the sign-extended slot offset is left in v0.

    pair!(
        old_set_slot_field8,
        new_set_slot_field8,
        ssx3_ee::s01::f_00147758__generated,
        a_be_new_player_int_set_slot_field8
    );

    #[test]
    fn be_new_player_int_set_slot_field8_boundary() {
        fakes::boundary(old_set_slot_field8, new_set_slot_field8, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_7758);
            let rider = (seed % 12) as u32;
            let slot = slot_for(rider);
            let rec = player_record(slot);
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_14), r.next_u32());
            c.bus
                .write32(rec.wrapping_add(PLAYER_FIELD_18), r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = lane_with_low(&mut r, rider);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_SetMessageFlag. --------------------------------------------------------
    // Branches: set==0 (clear) and set!=0, non-negative and negative whole 64-bit bit values
    // (word index 0/-1/-2, bit 0..31), including non-canonical high words (0x0000_0000_ffff_ffff
    // and 0x8000_0000_0000_0000) that exercise the old whole-64-bit sign test against the
    // low-word arithmetic; character byte positive and negative.

    pair!(
        old_set_message_flag,
        new_set_message_flag,
        ssx3_ee::s01::f_00147a30__generated,
        a_be_new_player_int_set_message_flag
    );

    #[test]
    fn be_new_player_int_set_message_flag_boundary() {
        fakes::boundary(
            old_set_message_flag,
            new_set_message_flag,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_7a30);
                let rider = (seed % 12) as u32;
                let profile = profile_for(rider);
                let slot = slot_for(rider);
                let rec = player_record(slot);
                let byte = test_byte(seed);
                c.bus.write8(rec.wrapping_add(PLAYER_CHARACTER), byte);
                let bit = match (seed / 12) % 8 {
                    0 => (-35i64) as u64,
                    1 => (-1i64) as u64,
                    2 => (-32i64) as u64,
                    3 => 0,
                    4 => 31,
                    5 => 32,
                    6 => 0x0000_0000_ffff_ffff,
                    _ => 0x8000_0000_0000_0000,
                };
                let set = if seed % 2 == 0 { 0 } else { full64(&mut r) | 1 };
                let at = message_word_addr(profile, signed_byte(byte), bit);
                c.bus.write32(at, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = lane_with_low(&mut r, rider);
                c.g[A2][0] = bit;
                c.g[A3][0] = set;
            },
        );
    }
}
