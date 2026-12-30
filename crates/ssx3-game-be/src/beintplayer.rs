//! `beintplayer` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintplayer-1`): the new-player interface defaults, the player-slot
//! accessors and the character-profile flag helpers.
//!
//! The player table (`0x0053_4fe0`, six `0x1c`-byte records), the player database
//! (`0x0053_5b20`, six records) and the character-profile library (`0x004a_6ca8`, profile
//! stride `0x9b50`, character stride `0xf88`) stay in guest RAM at their real layouts,
//! reached through the named offsets below. Calls into code that is still register-level
//! (including same-unit `BENewPlayerInt_GetCharStateFlag`) stay `call_full` calls by
//! address with whole 64-bit argument lanes, so the call logs match the generated bodies'.
//! The one virtual call (`BENewPlayerInt_RestoreDefaults`, vtable at `self+0xc`, slot 2)
//! goes through `gvcall`.
//!
//! Floats: none. Kernel services: none. No function here is held.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! `mult` LO/HI leftovers, stale argument registers for callees that ignore them, and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gvcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BE_GET_PLAYER_SLOT: u32 = 0x0014_7798;
const BE_GET_CHAR_STATE_FLAG: u32 = 0x0014_5f90;
const BE_GET_CHAR_PROFILE_EVENT_RECORD: u32 = 0x0015_2398;
const BE_SET_CHAR_PROFILE_FLAG: u32 = 0x0015_2430;
const STRNCPY: u32 = 0x0041_6ce0;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `D_00534FE0`: the `0x1c`-byte player records.
const PLAYER_TABLE: u32 = 0x0053_4fe0;
const PLAYER_STRIDE: u32 = 0x1c;
const PLAYER_CTRL_ID: u32 = 0x0c;
const PLAYER_FLAGS: u32 = 0x10;
const PLAYER_CHAR_ID: u32 = 0x11;
const PLAYER_ALT_CHAR: u32 = 0x12;
const PLAYER_CONTROL_MAP: u32 = 0x13;

/// `D_00535B20`: the six player-control records reset by `RestoreDefaults`.
const PLAYER_DB: u32 = 0x0053_5b20;
const PLAYER_DB_STRIDE: u32 = 0x1c;
const PLAYER_DB_FLAGS: u32 = 0x10;
const PLAYER_DB_CONTROL_MAP: u32 = 0x13;
const PLAYER_DB_COUNT: u32 = 6;

/// `D_004A6CA8`: the character-profile library (`profile * 0x9b50 + character * 0xf88`).
const PROFILE_LIB: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHAR_STRIDE: u32 = 0xf88;
const PROFILE_FIRST_TIME_WC: u32 = 0x00;
const PROFILE_STATE_WORD: u32 = 0x278;
const PROFILE_FIELD_27C: u32 = 0x27c;
const PROFILE_CHAR_FLAGS: u32 = 0xacc;

/// Loop back-edge head of `RestoreDefaults`.
const RESTORE_DEFAULTS_LOOP_HEAD: u32 = 0x0014_5bf8;

/// The interface object's vtable pointer (`self + 0xc`) and virtual slot 2 (`+0x10`/`+0x14`).
const VTABLE_POINTER: u32 = 0x0c;
const VTABLE_SLOT_2: u32 = 2;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn player_record(slot: u32) -> u32 {
    PLAYER_TABLE.wrapping_add(slot.wrapping_mul(PLAYER_STRIDE))
}

/// The character record of a player slot: profile from `BE_GetRiderProfile`, channel from
/// `BE_GetPlayerSlot`, character id from the slot's signed `+0x11` byte.
#[inline]
fn char_record(c: &mut Cpu, profile: u64, slot: u64) -> u32 {
    let record = player_record(slot as u32);
    let character = c.lb(record.wrapping_add(PLAYER_CHAR_ID)) as u32;
    PROFILE_LIB
        .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHAR_STRIDE))
}

// --- BENewPlayerInt_RestoreDefaults (0x145bd8). -----------------------------------------------

/// `void BENewPlayerInt_RestoreDefaults(BENewPlayerInt* self)` (0x145bd8): clear the control-map
/// byte and set bit 1 of the flags word of the six `0x535b20` records, then invoke the object's
/// virtual slot 2 (`*(self + 0xc)`, `{delta, fn}` at `+0x10`/`+0x14`) with `this = self + delta`.
pub fn be_new_player_int_restore_defaults(c: &mut Cpu, this: u32) -> R<()> {
    c.sb(PLAYER_DB.wrapping_add(PLAYER_DB_CONTROL_MAP), 0);
    for i in 0..PLAYER_DB_COUNT {
        let record = PLAYER_DB.wrapping_add(i.wrapping_mul(PLAYER_DB_STRIDE));
        let flags = c.lw(record.wrapping_add(PLAYER_DB_FLAGS));
        c.sw(record.wrapping_add(PLAYER_DB_FLAGS), flags | 2);
        if i + 1 < PLAYER_DB_COUNT {
            let next = record.wrapping_add(PLAYER_DB_STRIDE);
            c.sb(next.wrapping_add(PLAYER_DB_CONTROL_MAP), 0);
            if event_due(c) {
                deliver_event_here(c, RESTORE_DEFAULTS_LOOP_HEAD);
            }
        }
    }
    let _ = gvcall(c, this, VTABLE_POINTER, VTABLE_SLOT_2, &[])?;
    Ok(())
}

// --- BENewPlayerInt_GetFirstTimeWCFlag / SetFirstTimeWCFlag (0x145c38 / 0x145cb0). ------------

/// `int BENewPlayerInt_GetFirstTimeWCFlag(BENewPlayerInt* self, int rider)` (0x145c38): the
/// first-time world-circuit word (`+0`) of the rider's character record.
pub fn be_new_player_int_get_first_time_wc_flag(c: &mut Cpu, rider: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    Ok(c.lw(at.wrapping_add(PROFILE_FIRST_TIME_WC)) as u32)
}

/// `void BENewPlayerInt_SetFirstTimeWCFlag(BENewPlayerInt* self, int rider, int value)`
/// (0x145cb0): store `value` in the rider's character record at `+0`.
pub fn be_new_player_int_set_first_time_wc_flag(c: &mut Cpu, rider: u64, value: u32) -> R<()> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    c.sw(at.wrapping_add(PROFILE_FIRST_TIME_WC), value as u64);
    Ok(())
}

// --- Character-profile flag helpers (0x145d38 / 0x145dd0 / 0x145ef0). --------------------------

/// `bool BENewPlayerInt_IsCharProfileFlagClear(void* be, int rider, int bit)` (0x145d38): whether
/// bit `bit` of the character record's `+0xacc` word is clear.
pub fn benew_player_int_is_char_profile_flag_clear(c: &mut Cpu, rider: u64, bit: u32) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    let word = c.lw(at.wrapping_add(PROFILE_CHAR_FLAGS)) as u32;
    let mask = 1u32 << (bit & 31);
    Ok((word & mask == 0) as u32)
}

/// `void BENewPlayerInt_SetCharProfileFlag(void* self, bool flag, int rider, int bit)`
/// (0x145dd0): call `BE_SetCharProfileFlag(&profile[profile][char], bit, !flag)`; the rider is
/// in `a2`, the boolean flag in `a1` and the bit in `a3`.
pub fn be_new_player_int_set_char_profile_flag(
    c: &mut Cpu,
    flag: u64,
    rider: u64,
    bit: u64,
) -> R<()> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    let _ = call_full(
        c,
        BE_SET_CHAR_PROFILE_FLAG,
        [sx(at) as u64, bit, flag ^ 1, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `bool BENewPlayerInt_HasEventRecord(BENewPlayerInt* self, int rider, int a, int b)`
/// (0x145ef0): ask `BE_GetCharProfileEventRecord(&profile[profile][char], a, b)` for the record
/// byte pointer and report whether that signed byte is non-zero.
pub fn be_new_player_int_has_event_record(c: &mut Cpu, rider: u64, a: u64, b: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    let ptr = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD,
        [sx(at) as u64, a, b, 0, 0, 0, 0, 0],
    )?;
    Ok((c.lb(ptr as u32) != 0) as u32)
}

// --- Character-state flags (0x145f90 / 0x146008 / 0x1464d0). -----------------------------------

/// `int BENewPlayerInt_GetCharStateFlag(a, b, peak)` (0x145f90): bit 12 of the `+0x278` word
/// when `peak == 1`, bit 13 for any other non-zero `peak`, and 0 for `peak == 0`.
pub fn be_new_player_int_get_char_state_flag(c: &mut Cpu, a: u32, b: u32, peak: u64) -> u32 {
    if peak == 0 {
        return 0;
    }
    let at = PROFILE_LIB
        .wrapping_add(a.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(b.wrapping_mul(CHAR_STRIDE))
        .wrapping_add(PROFILE_STATE_WORD);
    let word = c.ld(at);
    let bit = if peak == 1 { 12 } else { 13 };
    ((word >> bit) & 1) as u32
}

/// `int BENewPlayerInt_GetRiderStateFlag(BENewPlayerInt* self, int rider, int peak)` (0x146008):
/// resolve the rider's profile and character, then forward `(self, profile, character, peak)`
/// to `BENewPlayerInt_GetCharStateFlag`; returns its whole 64-bit answer.
pub fn be_new_player_int_get_rider_state_flag(
    c: &mut Cpu,
    self_full: u64,
    rider: u64,
    peak: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        BE_GET_CHAR_STATE_FLAG,
        [self_full, profile, character, peak, 0, 0, 0, 0],
    )
}

/// `int BENewPlayerInt_GetPeakFlagB(void* self, int rider, int character, int kind, int flag)`
/// (0x1464d0): bit 6/7/8 of the character record's `+0x278` word for `kind` 0/1/2 when whole
/// `flag` is non-zero, bits 9/10/11 otherwise; other kinds give 0. The rider is in `a1`.
pub fn be_new_player_int_get_peak_flag_b(
    c: &mut Cpu,
    rider: u64,
    character: u32,
    kind: u64,
    flag: u64,
) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let shift = if flag != 0 {
        match kind {
            0 => 6,
            1 => 7,
            2 => 8,
            _ => return Ok(0),
        }
    } else {
        match kind {
            0 => 9,
            1 => 10,
            2 => 11,
            _ => return Ok(0),
        }
    };
    let at = PROFILE_LIB
        .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHAR_STRIDE))
        .wrapping_add(PROFILE_STATE_WORD);
    let word = c.ld(at);
    Ok(((word >> shift) & 1) as u32)
}

// --- Character-record field 0x27c (0x146d98 / 0x146e10). ---------------------------------------

/// `int BENewPlayerInt_GetCharRecordField27C(int rider)` (0x146d98): the word at `+0x27c` of
/// the rider's character record.
pub fn be_new_player_int_get_char_record_field_27c(c: &mut Cpu, rider: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    Ok(c.lw(at.wrapping_add(PROFILE_FIELD_27C)) as u32)
}

/// `void BENewPlayerInt_SetCharRecordField27C(int rider, int value)` (0x146e10): store `value`
/// in the rider's character record at `+0x27c`.
pub fn benewplayerint_set_char_record_field27c(c: &mut Cpu, rider: u64, value: u32) -> R<()> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let at = char_record(c, profile, slot);
    c.sw(at.wrapping_add(PROFILE_FIELD_27C), value as u64);
    Ok(())
}

// --- Name and pad assignment (0x146f40 / 0x147220 / 0x1472c8 / 0x147318). ----------------------

/// `void BENewPlayerInt_SetName(BENewPlayerInt* self, int rider, const char* name)` (0x146f40):
/// `strncpy(&D_00534FE0[slot].name, name, 0xc)`.
pub fn be_new_player_int_set_name(c: &mut Cpu, rider: u64, name: u64) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let dest = player_record(slot as u32);
    let _ = call_full(c, STRNCPY, [sx(dest) as u64, name, 0x0c, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void BENewPlayerInt_SetPadIndex(BENewPlayerInt* self, int rider, int pad)` (0x147220): store
/// the pad index at the slot's `+0xc`, and when the whole 64-bit `pad` is non-negative force bit
/// 0 of the flags word (`+0x10`) to the slot's parity while clearing bit 2.
pub fn be_new_player_int_set_pad_index(c: &mut Cpu, rider: u64, pad: u64) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    c.sw(record.wrapping_add(PLAYER_CTRL_ID), pad);
    if (pad as i64) >= 0 {
        let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
        let updated = ((flags & !1) | ((slot & 1) as u32)) & !4;
        c.sw(record.wrapping_add(PLAYER_FLAGS), updated as u64);
    }
    Ok(())
}

/// `void BENewPlayerInt_SetPadIndexBySlot(int slot, int pad, int value)` (0x1472c8): as above
/// with the slot index directly in `a1`.
pub fn be_new_player_int_set_pad_index_by_slot(c: &mut Cpu, slot: u32, value: u64) {
    let record = player_record(slot);
    c.sw(record.wrapping_add(PLAYER_CTRL_ID), value);
    if (value as i64) >= 0 {
        let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
        let updated = ((flags & !1) | (slot & 1)) & !4;
        c.sw(record.wrapping_add(PLAYER_FLAGS), updated as u64);
    }
}

/// `int BENewPlayerInt_GetPadIndexBySlot(int slot, int pad)` (0x147318): the slot's `+0xc` word.
pub fn be_new_player_int_get_pad_index_by_slot(c: &mut Cpu, slot: u32) -> u32 {
    let record = player_record(slot);
    c.lw(record.wrapping_add(PLAYER_CTRL_ID)) as u32
}

// --- Character/alternate/control-map/vibration accessors. -------------------------------------

/// `void BENewPlayerInt_SetCharacter(BENewPlayerInt* self, int rider, int character)`
/// (0x147338): store `character` in the slot's `+0x11` byte unless bit 2 of its flags word is
/// set, in which case copy the base record's (slot 0) unsigned character byte instead.
pub fn be_new_player_int_set_character(c: &mut Cpu, rider: u64, character: u32) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    let locked = (flags >> 2) & 1;
    if locked != 1 {
        c.sb(record.wrapping_add(PLAYER_CHAR_ID), character as u64);
    } else {
        let copied = c.lbu(PLAYER_TABLE.wrapping_add(PLAYER_CHAR_ID));
        c.sb(record.wrapping_add(PLAYER_CHAR_ID), copied);
    }
    Ok(())
}

/// `void BENewPlayerInt_SetAltCharacter(int rider, int value)` (0x1473d0): store `value` in the
/// slot's `+0x12` byte.
pub fn benew_player_int_set_alt_character(c: &mut Cpu, rider: u64, value: u32) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    c.sb(record.wrapping_add(PLAYER_ALT_CHAR), value as u64);
    Ok(())
}

/// `void BENewPlayerInt_SetCharacterBySlot(int slot, int character)` (0x147448): like
/// `SetCharacter` with the slot index directly in `a1`.
pub fn be_new_player_int_set_character_by_slot(c: &mut Cpu, slot: u32, character: u32) {
    let record = player_record(slot);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    let locked = (flags >> 2) & 1;
    if locked != 1 {
        c.sb(record.wrapping_add(PLAYER_CHAR_ID), character as u64);
    } else {
        let copied = c.lbu(PLAYER_TABLE.wrapping_add(PLAYER_CHAR_ID));
        c.sb(record.wrapping_add(PLAYER_CHAR_ID), copied);
    }
}

/// `s8 BENewPlayerInt_GetAltCharacterBySlot(int unused, int slot)` (0x1474c8): the slot's signed
/// `+0x12` byte (sign-extended in `v0`).
pub fn benewplayerint_get_alt_character_by_slot(c: &mut Cpu, slot: u32) -> u32 {
    let record = player_record(slot);
    c.lb(record.wrapping_add(PLAYER_ALT_CHAR)) as u32
}

/// `int BENewPlayerInt_GetVibration(BENewPlayerInt* self, int rider)` (0x1474e8): bit 1 of the
/// slot's flags word.
pub fn be_new_player_int_get_vibration(c: &mut Cpu, rider: u64) -> R<u32> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    Ok((flags >> 1) & 1)
}

/// `void BENewPlayerInt_SetVibration(BENewPlayerInt* self, int rider, int on)` (0x147528): set
/// bit 1 of the slot's flags word from bit 0 of the whole 64-bit `on`.
pub fn be_new_player_int_set_vibration(c: &mut Cpu, rider: u64, on: u64) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    let updated = (flags & !2) | (((on & 1) as u32) << 1);
    c.sw(record.wrapping_add(PLAYER_FLAGS), updated as u64);
    Ok(())
}

/// `int BENewPlayerInt_GetSlotFlag3(BENewPlayerInt* self, int rider)` (0x147580): bit 3 of the
/// slot's flags word.
pub fn be_new_player_int_get_slot_flag3(c: &mut Cpu, rider: u64) -> R<u32> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    Ok((flags >> 3) & 1)
}

/// `void BENewPlayerInt_SetSlotFlag3(BENewPlayerInt* self, int rider, int on)` (0x1475c0): set
/// bit 3 of the slot's flags word from bit 0 of the whole 64-bit `on`.
pub fn be_new_player_int_set_slot_flag3(c: &mut Cpu, rider: u64, on: u64) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    let updated = (flags & !8) | (((on & 1) as u32) << 3);
    c.sw(record.wrapping_add(PLAYER_FLAGS), updated as u64);
    Ok(())
}

/// `int BENewPlayerInt_GetControlMap(BENewPlayerInt* self, int rider)` (0x147618): the slot's
/// signed `+0x13` byte (sign-extended in `v0`).
pub fn be_new_player_int_get_control_map(c: &mut Cpu, rider: u64) -> R<u32> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    Ok(c.lb(record.wrapping_add(PLAYER_CONTROL_MAP)) as u32)
}

/// `void BENewPlayerInt_SetControlMap(BENewPlayerInt* self, int rider, int map)` (0x147658):
/// store `map` in the slot's `+0x13` byte.
pub fn be_new_player_int_set_control_map(c: &mut Cpu, rider: u64, map: u32) -> R<()> {
    let slot = call_full(c, BE_GET_PLAYER_SLOT, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = player_record(slot as u32);
    c.sb(record.wrapping_add(PLAYER_CONTROL_MAP), map as u64);
    Ok(())
}

// --- Shared character records (0x147828 / 0x147898). -----------------------------------------

/// `void BENewPlayerInt_ShareSlot0CharRecord(int index)` (0x147828): with `index` in `a0`, look
/// the player up twice: copy the unsigned character byte of the base record (slot 0) into the
/// first slot's `+0x11`, then set bit 2 of the second slot's flags word.
pub fn be_new_player_int_share_slot0_char_record(c: &mut Cpu, index: u64) -> R<()> {
    let slot_a = call_full(c, BE_GET_PLAYER_SLOT, [index, 0, 0, 0, 0, 0, 0, 0])?;
    let record_a = player_record(slot_a as u32);
    let copied = c.lbu(PLAYER_TABLE.wrapping_add(PLAYER_CHAR_ID));
    c.sb(record_a.wrapping_add(PLAYER_CHAR_ID), copied);
    let slot_b = call_full(c, BE_GET_PLAYER_SLOT, [index, 0, 0, 0, 0, 0, 0, 0])?;
    let record_b = player_record(slot_b as u32);
    let flags = c.lw(record_b.wrapping_add(PLAYER_FLAGS));
    c.sw(record_b.wrapping_add(PLAYER_FLAGS), flags | 4);
    Ok(())
}

/// `void BENewPlayerInt_ClearSharedCharRecord(void* self, int index)` (0x147898): with `index` in
/// `a1`, look the player up twice: clear the first slot's `+0x11` byte, then clear bit 2 of the
/// second slot's flags word.
pub fn benew_player_int_clear_shared_char_record(c: &mut Cpu, index: u64) -> R<()> {
    let slot_a = call_full(c, BE_GET_PLAYER_SLOT, [index, 0, 0, 0, 0, 0, 0, 0])?;
    let record_a = player_record(slot_a as u32);
    c.sb(record_a.wrapping_add(PLAYER_CHAR_ID), 0);
    let slot_b = call_full(c, BE_GET_PLAYER_SLOT, [index, 0, 0, 0, 0, 0, 0, 0])?;
    let record_b = player_record(slot_b as u32);
    let flags = c.lw(record_b.wrapping_add(PLAYER_FLAGS)) as u32;
    c.sw(record_b.wrapping_add(PLAYER_FLAGS), (flags & !4) as u64);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_be_new_player_int_restore_defaults(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_restore_defaults)
}

fn e_be_new_player_int_restore_defaults(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_restore_defaults(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_get_first_time_wc_flag(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_first_time_wc_flag)
}

fn e_be_new_player_int_get_first_time_wc_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_first_time_wc_flag(
        c,
        a.d(1),
    )?))
}

fn a_be_new_player_int_set_first_time_wc_flag(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_first_time_wc_flag)
}

fn e_be_new_player_int_set_first_time_wc_flag(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_first_time_wc_flag(c, a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_benew_player_int_is_char_profile_flag_clear(c: &mut Cpu) {
    adapt(c, e_benew_player_int_is_char_profile_flag_clear)
}

fn e_benew_player_int_is_char_profile_flag_clear(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(benew_player_int_is_char_profile_flag_clear(
        c,
        a.d(1),
        a.w(2),
    )?))
}

fn a_be_new_player_int_set_char_profile_flag(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_char_profile_flag)
}

fn e_be_new_player_int_set_char_profile_flag(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_char_profile_flag(c, a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_has_event_record(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_has_event_record)
}

fn e_be_new_player_int_has_event_record(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_has_event_record(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_new_player_int_get_char_state_flag(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_char_state_flag)
}

fn e_be_new_player_int_get_char_state_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_char_state_flag(
        c,
        a.w(1),
        a.w(2),
        a.d(3),
    )))
}

fn a_be_new_player_int_get_rider_state_flag(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_rider_state_flag)
}

fn e_be_new_player_int_get_rider_state_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_player_int_get_rider_state_flag(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_new_player_int_get_peak_flag_b(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_peak_flag_b)
}

fn e_be_new_player_int_get_peak_flag_b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_peak_flag_b(
        c,
        a.d(1),
        a.w(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_be_new_player_int_get_char_record_field_27c(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_char_record_field_27c)
}

fn e_be_new_player_int_get_char_record_field_27c(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_char_record_field_27c(
        c,
        a.d(1),
    )?))
}

fn a_benewplayerint_set_char_record_field27c(c: &mut Cpu) {
    adapt(c, e_benewplayerint_set_char_record_field27c)
}

fn e_benewplayerint_set_char_record_field27c(c: &mut Cpu, a: &Args) -> Done {
    benewplayerint_set_char_record_field27c(c, a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_set_name(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_name)
}

fn e_be_new_player_int_set_name(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_name(c, a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_set_pad_index(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_pad_index)
}

fn e_be_new_player_int_set_pad_index(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_pad_index(c, a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_set_pad_index_by_slot(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_pad_index_by_slot)
}

fn e_be_new_player_int_set_pad_index_by_slot(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_pad_index_by_slot(c, a.w(1), a.d(2));
    Ok(Out::VOID)
}

fn a_be_new_player_int_get_pad_index_by_slot(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_pad_index_by_slot)
}

fn e_be_new_player_int_get_pad_index_by_slot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_pad_index_by_slot(
        c,
        a.w(1),
    )))
}

fn a_be_new_player_int_set_character(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_character)
}

fn e_be_new_player_int_set_character(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_character(c, a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_benew_player_int_set_alt_character(c: &mut Cpu) {
    adapt(c, e_benew_player_int_set_alt_character)
}

fn e_benew_player_int_set_alt_character(c: &mut Cpu, a: &Args) -> Done {
    benew_player_int_set_alt_character(c, a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_set_character_by_slot(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_character_by_slot)
}

fn e_be_new_player_int_set_character_by_slot(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_character_by_slot(c, a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_benewplayerint_get_alt_character_by_slot(c: &mut Cpu) {
    adapt(c, e_benewplayerint_get_alt_character_by_slot)
}

fn e_benewplayerint_get_alt_character_by_slot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(benewplayerint_get_alt_character_by_slot(
        c,
        a.w(1),
    )))
}

fn a_be_new_player_int_get_vibration(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_vibration)
}

fn e_be_new_player_int_get_vibration(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_vibration(c, a.d(1))?))
}

fn a_be_new_player_int_set_vibration(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_vibration)
}

fn e_be_new_player_int_set_vibration(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_vibration(c, a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_get_slot_flag3(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_slot_flag3)
}

fn e_be_new_player_int_get_slot_flag3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_slot_flag3(c, a.d(1))?))
}

fn a_be_new_player_int_set_slot_flag3(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_slot_flag3)
}

fn e_be_new_player_int_set_slot_flag3(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_slot_flag3(c, a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_get_control_map(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_control_map)
}

fn e_be_new_player_int_get_control_map(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_player_int_get_control_map(c, a.d(1))?))
}

fn a_be_new_player_int_set_control_map(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_control_map)
}

fn e_be_new_player_int_set_control_map(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_set_control_map(c, a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_be_new_player_int_share_slot0_char_record(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_share_slot0_char_record)
}

fn e_be_new_player_int_share_slot0_char_record(c: &mut Cpu, a: &Args) -> Done {
    be_new_player_int_share_slot0_char_record(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_benew_player_int_clear_shared_char_record(c: &mut Cpu) {
    adapt(c, e_benew_player_int_clear_shared_char_record)
}

fn e_benew_player_int_clear_shared_char_record(c: &mut Cpu, a: &Args) -> Done {
    benew_player_int_clear_shared_char_record(c, a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BENewPlayerInt_GetRiderStateFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_get_rider_state_flag(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00146008;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_get_rider_state_flag)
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
        let r = be_new_player_int_get_rider_state_flag(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetFirstTimeWCFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_get_first_time_wc_flag(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00145c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_get_first_time_wc_flag)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_new_player_int_get_first_time_wc_flag(c, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetFirstTimeWCFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_set_first_time_wc_flag(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00145cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_set_first_time_wc_flag)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let r = be_new_player_int_set_first_time_wc_flag(c, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_IsCharProfileFlagClear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_benew_player_int_is_char_profile_flag_clear(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00145d38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_benew_player_int_is_char_profile_flag_clear)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let r = benew_player_int_is_char_profile_flag_clear(c, ssx3_ee_rt::cpu::sx(x1), x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetCharProfileFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_set_char_profile_flag(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00145dd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_set_char_profile_flag)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_new_player_int_set_char_profile_flag(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetPadIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_set_pad_index(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_set_pad_index)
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
        let r =
            be_new_player_int_set_pad_index(c, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetCharacter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_set_character(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_set_character)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let r = be_new_player_int_set_character(c, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetAltCharacter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_benew_player_int_set_alt_character(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001473d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_benew_player_int_set_alt_character)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let r = benew_player_int_set_alt_character(c, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetCharacterBySlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_set_character_by_slot(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_set_character_by_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        be_new_player_int_set_character_by_slot(c, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetVibration called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_get_vibration(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001474e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_get_vibration)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_new_player_int_get_vibration(c, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetControlMap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_get_control_map(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147618;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_get_control_map)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_new_player_int_get_control_map(c, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_SetControlMap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_player_int_set_control_map(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147658;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_player_int_set_control_map)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let r = be_new_player_int_set_control_map(c, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_5bd8,
        a_be_new_player_int_restore_defaults,
        "BENewPlayerInt_RestoreDefaults",
    ),
    (
        0x0014_5c38,
        a_be_new_player_int_get_first_time_wc_flag,
        "BENewPlayerInt_GetFirstTimeWCFlag",
    ),
    (
        0x0014_5cb0,
        a_be_new_player_int_set_first_time_wc_flag,
        "BENewPlayerInt_SetFirstTimeWCFlag",
    ),
    (
        0x0014_5d38,
        a_benew_player_int_is_char_profile_flag_clear,
        "BENewPlayerInt_IsCharProfileFlagClear",
    ),
    (
        0x0014_5dd0,
        a_be_new_player_int_set_char_profile_flag,
        "BENewPlayerInt_SetCharProfileFlag",
    ),
    (
        0x0014_5ef0,
        a_be_new_player_int_has_event_record,
        "BENewPlayerInt_HasEventRecord",
    ),
    (
        0x0014_5f90,
        a_be_new_player_int_get_char_state_flag,
        "BENewPlayerInt_GetCharStateFlag",
    ),
    (
        0x0014_6008,
        a_be_new_player_int_get_rider_state_flag,
        "BENewPlayerInt_GetRiderStateFlag",
    ),
    (
        0x0014_64d0,
        a_be_new_player_int_get_peak_flag_b,
        "BENewPlayerInt_GetPeakFlagB",
    ),
    (
        0x0014_6d98,
        a_be_new_player_int_get_char_record_field_27c,
        "BENewPlayerInt_GetCharRecordField27C",
    ),
    (
        0x0014_6e10,
        a_benewplayerint_set_char_record_field27c,
        "BENewPlayerInt_SetCharRecordField27C",
    ),
    (
        0x0014_6f40,
        a_be_new_player_int_set_name,
        "BENewPlayerInt_SetName",
    ),
    (
        0x0014_7220,
        a_be_new_player_int_set_pad_index,
        "BENewPlayerInt_SetPadIndex",
    ),
    (
        0x0014_72c8,
        a_be_new_player_int_set_pad_index_by_slot,
        "BENewPlayerInt_SetPadIndexBySlot",
    ),
    (
        0x0014_7318,
        a_be_new_player_int_get_pad_index_by_slot,
        "BENewPlayerInt_GetPadIndexBySlot",
    ),
    (
        0x0014_7338,
        a_be_new_player_int_set_character,
        "BENewPlayerInt_SetCharacter",
    ),
    (
        0x0014_73d0,
        a_benew_player_int_set_alt_character,
        "BENewPlayerInt_SetAltCharacter",
    ),
    (
        0x0014_7448,
        a_be_new_player_int_set_character_by_slot,
        "BENewPlayerInt_SetCharacterBySlot",
    ),
    (
        0x0014_74c8,
        a_benewplayerint_get_alt_character_by_slot,
        "BENewPlayerInt_GetAltCharacterBySlot",
    ),
    (
        0x0014_74e8,
        a_be_new_player_int_get_vibration,
        "BENewPlayerInt_GetVibration",
    ),
    (
        0x0014_7528,
        a_be_new_player_int_set_vibration,
        "BENewPlayerInt_SetVibration",
    ),
    (
        0x0014_7580,
        a_be_new_player_int_get_slot_flag3,
        "BENewPlayerInt_GetSlotFlag3",
    ),
    (
        0x0014_75c0,
        a_be_new_player_int_set_slot_flag3,
        "BENewPlayerInt_SetSlotFlag3",
    ),
    (
        0x0014_7618,
        a_be_new_player_int_get_control_map,
        "BENewPlayerInt_GetControlMap",
    ),
    (
        0x0014_7658,
        a_be_new_player_int_set_control_map,
        "BENewPlayerInt_SetControlMap",
    ),
    (
        0x0014_7828,
        a_be_new_player_int_share_slot0_char_record,
        "BENewPlayerInt_ShareSlot0CharRecord",
    ),
    (
        0x0014_7898,
        a_benew_player_int_clear_shared_char_record,
        "BENewPlayerInt_ClearSharedCharRecord",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fresh};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintplayer`).
    const GATE: u32 = DATA + 0x3130;
    const MAGIC: u32 = 0x5e23_0014;

    /// Private fixture range: DATA + 0xbc_0000 .. DATA + 0xc0_0000.
    const F: u32 = DATA + 0xbc_0000;
    const CFG: u32 = F;
    const CFG_PROFILE: u32 = CFG;
    const CFG_CHAR: u32 = CFG + 0x08;
    const CFG_SLOT: u32 = CFG + 0x10;
    const CFG_SLOT_CALLS: u32 = CFG + 0x20;
    const CFG_EVENT_PTR: u32 = CFG + 0x28;
    const CFG_STATE: u32 = CFG + 0x30;
    const CFG_RET: u32 = CFG + 0x38;
    const CFG_WORDS: u32 = 0x40 / 4;
    const SELF: u32 = F + 0x1000;
    const VTABLE: u32 = F + 0x1100;
    const EVENT: u32 = F + 0x1200;
    const NAME: u32 = F + 0x1300;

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
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn clear_cfg(c: &mut Cpu) {
        for i in 0..CFG_WORDS {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn seed_player_table(c: &mut Cpu, r: &mut Rng) {
        for i in 0..6u32 {
            let rec = PLAYER_TABLE.wrapping_add(i * PLAYER_STRIDE);
            for j in 0..(PLAYER_STRIDE / 4) {
                put32(c, rec.wrapping_add(4 * j), r.next_u32());
            }
        }
    }

    fn seed_profile_record(c: &mut Cpu, r: &mut Rng, at: u32) {
        for i in 0..0x300 / 4 {
            put32(c, at.wrapping_add(4 * i), r.next_u32());
        }
    }

    /// The character-record address for the fixture's configured fake answers; reads the
    /// fixture-written player table byte.
    fn fixture_char_record(c: &mut Cpu, profile: u64, slot: u64) -> u32 {
        let rec = player_record(slot as u32);
        let ch = c.bus.read8(rec.wrapping_add(PLAYER_CHAR_ID)) as i8 as i32 as u32;
        PROFILE_LIB
            .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
            .wrapping_add(ch.wrapping_mul(CHAR_STRIDE))
    }

    // --- Gated fake callees (the real bodies run when the gate is off). ----------------------

    fn fake_get_rider_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_PROFILE);
        answer(c, __v);
    }

    fn fake_get_rider_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_CHAR);
        answer(c, __v);
    }

    fn fake_get_player_slot(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CFG_SLOT_CALLS);
        c.bus.write32(CFG_SLOT_CALLS, n.wrapping_add(1));
        let v = c.bus.read64(CFG_SLOT.wrapping_add((n & 1).wrapping_mul(8)));
        answer(c, v);
    }

    fn fake_get_char_state_flag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_STATE);
        answer(c, __v);
    }

    fn fake_get_char_profile_event_record(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_EVENT_PTR);
        answer(c, __v);
    }

    fn fake_set_char_profile_flag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_RET);
        answer(c, __v);
    }

    fn fake_strncpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_RET);
        answer(c, __v);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0014_a0e0, fake_get_rider_profile);
            hook(0x0014_a080, fake_get_rider_character);
            hook(0x0014_7798, fake_get_player_slot);
            hook(0x0014_5f90, fake_get_char_state_flag);
            hook(0x0015_2398, fake_get_char_profile_event_record);
            hook(0x0015_2430, fake_set_char_profile_flag);
            hook(0x0041_6ce0, fake_strncpy);
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        clear_cfg(c);
        put32(c, GATE, MAGIC);
        arm();
        r
    }

    /// Keep the full 64-bit return even for entries without an inferred result in the boundary.
    fn same_result(typed: fn(&mut Cpu), setup: &dyn Fn(&mut Cpu, u32), seeds: u32) {
        use crate::difftest::vectors;
        let result = |body: fn(&mut Cpu), seed| {
            let mut c = fresh();
            setup(&mut c, seed);
            body(&mut c);
            c.g[V0][0]
        };
        for seed in 0..seeds {
            {
                let mut digest = vectors::Digest::default();
                digest.u64(result(typed, seed));
                vectors::check_outcome(seed, &digest);
            }
        }
    }

    // --- BENewPlayerInt_RestoreDefaults (0x145bd8). --------------------------------------------
    // Branches reached: all six player-database records (initial clear plus the five back-edge
    // clears), the loop-exit path, and the virtual slot-2 call with delta 0, +4, -4 and 0x7ffc.
    // Not reached: the loop event back-edge (never due in a 60 Hz fixture).
    #[test]
    fn be_new_player_int_restore_defaults_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5bd8);
            for i in 0..PLAYER_DB_COUNT {
                let rec = PLAYER_DB.wrapping_add(i * PLAYER_DB_STRIDE);
                for j in 0..PLAYER_DB_STRIDE / 4 {
                    put32(c, rec.wrapping_add(4 * j), r.next_u32());
                }
                put8(c, rec.wrapping_add(PLAYER_DB_CONTROL_MAP), 0xa5);
            }
            put32(c, SELF.wrapping_add(VTABLE_POINTER), VTABLE);
            let delta = match seed % 4 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                _ => 0x7ffc,
            };
            put16(c, VTABLE.wrapping_add(0x10), delta as u16);
            put32(c, VTABLE.wrapping_add(0x14), fakes::FAKE + 0x10);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_restore_defaults, 12, &setup);
    }

    // --- BENewPlayerInt_GetFirstTimeWCFlag (0x145c38). ------------------------------------------
    // Branches reached: none in the body (two callee calls, signed character ids positive,
    // negative and random, profile/slot combinations 0..5, whole 64-bit forwarded rider).
    #[test]
    fn be_new_player_int_get_first_time_wc_flag_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5c38);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xff,
                    4 => 0x80,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let slot = ((seed / 3) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let at = fixture_char_record(c, profile, slot);
            seed_profile_record(c, &mut r, at);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_get_first_time_wc_flag, 18, &setup);
        same_result(a_be_new_player_int_get_first_time_wc_flag, &setup, 18);
    }

    // --- BENewPlayerInt_SetFirstTimeWCFlag (0x145cb0). ------------------------------------------
    // Branches reached: none in the body (two callee calls, signed character ids positive,
    // negative and random, whole value high halves varied).
    #[test]
    fn be_new_player_int_set_first_time_wc_flag_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5cb0);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xfe,
                    3 => 0x7f,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let slot = ((seed / 3) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let at = fixture_char_record(c, profile, slot);
            seed_profile_record(c, &mut r, at);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | 3;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_first_time_wc_flag, 18, &setup);
    }

    // --- BENewPlayerInt_IsCharProfileFlagClear (0x145d38). --------------------------------------
    // Branches reached: no body branch; both flag-clear and flag-set words, bits 0..31 with an
    // emphasis on 0, 1, 7, 15, 16, 30 and 31, signed character ids, whole rider lanes.
    #[test]
    fn benew_player_int_is_char_profile_flag_clear_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5d38);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 4 {
                    0 => 0,
                    1 => 2,
                    2 => 0xff,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let profile = (seed % 2) as u64 | high_bits(&mut r, seed);
            let slot = ((seed / 2) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let at = fixture_char_record(c, profile, slot);
            seed_profile_record(c, &mut r, at);
            let bit = [0u32, 1, 2, 7, 15, 16, 30, 31][(seed % 8) as usize];
            let word = r.next_u32();
            let word = if seed & 1 != 0 {
                word | (1u32 << bit)
            } else {
                word & !(1u32 << bit)
            };
            put32(c, at.wrapping_add(PROFILE_CHAR_FLAGS), word);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | (seed % 7) as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(3)) | bit as u64;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_benew_player_int_is_char_profile_flag_clear, 16, &setup);
        same_result(a_benew_player_int_is_char_profile_flag_clear, &setup, 16);
    }

    // --- BENewPlayerInt_SetCharProfileFlag (0x145dd0). -----------------------------------------
    // Branches reached: none in the body beyond callee returns; flag 0/1/whole high values (the
    // callee receives `!flag`), bit 0..31, rider in a2, whole forwarded lanes.
    #[test]
    fn be_new_player_int_set_char_profile_flag_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5dd0);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 4 {
                    0 => 0,
                    1 => 3,
                    2 => 0xff,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let rider = ((seed % 6) as u64) | high_bits(&mut r, seed);
            let slot = ((seed / 6) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, rider);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            put64(c, CFG_RET, full64(&mut r));
            let at = fixture_char_record(c, rider, slot);
            seed_profile_record(c, &mut r, at);
            let flag = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xdead_beef_0000_0000,
                _ => 0xffff_ffff_ffff_ffff,
            };
            let bit = [0u64, 1, 5, 31][((seed / 4) % 4) as usize];
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = flag;
            c.g[A2][0] = (seed % 6) as u64 | high_bits(&mut r, seed.wrapping_add(2));
            c.g[A3][0] = bit | high_bits(&mut r, seed.wrapping_add(3));
        };
        fakes::boundary(a_be_new_player_int_set_char_profile_flag, 16, &setup);
    }

    // --- BENewPlayerInt_HasEventRecord (0x145ef0). ---------------------------------------------
    // Branches reached: zero, positive and negative record bytes (sign-extended `lb`; both the
    // zero and non-zero result paths), signed character ids, whole forwarded a2/a3 lanes.
    #[test]
    fn be_new_player_int_has_event_record_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5ef0);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x80,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let rider = ((seed % 5) as u64) | high_bits(&mut r, seed);
            let slot = ((seed / 5) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, rider);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            put64(
                c,
                CFG_EVENT_PTR,
                high_bits(&mut r, seed.wrapping_add(2)) | EVENT as u64,
            );
            let byte = match seed % 5 {
                0 => 0u8,
                1 => 1,
                2 => 0x7f,
                3 => 0x80,
                _ => 0xff,
            };
            put8(c, EVENT, byte);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(3)) | 2;
            c.g[A2][0] = full64(&mut r) | 1;
            c.g[A3][0] = full64(&mut r) | 1;
        };
        fakes::boundary(a_be_new_player_int_has_event_record, 16, &setup);
        same_result(a_be_new_player_int_has_event_record, &setup, 16);
    }

    // --- BENewPlayerInt_GetCharStateFlag (0x145f90). -------------------------------------------
    // Branches reached: peak 0 (early 0), peak 1 (bit 12), other non-zero peaks 2, 3, -1 and
    // 0x1_0000_0000 (bit 13); state word bits 12/13 both set and clear.
    #[test]
    fn be_new_player_int_get_char_state_flag_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_5f90);
            let a = (seed % 3) as u32;
            let b = ((seed / 3) % 4) as u32;
            let peak: u64 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_ffff,
                _ => 0x1_0000_0000,
            };
            let at = PROFILE_LIB
                .wrapping_add(a.wrapping_mul(PROFILE_STRIDE))
                .wrapping_add(b.wrapping_mul(CHAR_STRIDE))
                .wrapping_add(PROFILE_STATE_WORD);
            let bits = ((seed / 6) % 4) as u64;
            let word = ((bits & 1) << 12) | (((bits >> 1) & 1) << 13);
            let noise = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            put64(c, at, word | (noise & !0x3000));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | a as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | b as u64;
            c.g[A3][0] = peak;
        };
        fakes::boundary_mapped(
            a_be_new_player_int_get_char_state_flag,
            24,
            &setup,
            fakes::kernel_map,
            &[],
        );
        same_result(a_be_new_player_int_get_char_state_flag, &setup, 24);
    }

    // --- BENewPlayerInt_GetRiderStateFlag (0x146008). ------------------------------------------
    // Branches reached: none in the body; whole 64-bit self, profile, character and peak lanes
    // forwarded to the state-flag callee and its whole answer returned.
    #[test]
    fn be_new_player_int_get_rider_state_flag_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_6008);
            let profile = full64(&mut r);
            let character = full64(&mut r);
            let state = full64(&mut r);
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_CHAR, character);
            put64(c, CFG_STATE, state);
            let peak = match seed % 5 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_ffff,
                _ => 0x1_0000_0001,
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (seed % 7) as u64;
            c.g[A2][0] = peak;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_get_rider_state_flag, 12, &setup);
        same_result(a_be_new_player_int_get_rider_state_flag, &setup, 12);
    }

    // --- BENewPlayerInt_GetPeakFlagB (0x1464d0). -----------------------------------------------
    // Branches reached: whole flag zero/non-zero; kinds 0, 1, 2 (bits 9/10/11 and 6/7/8), kinds
    // 3, -1, 0x1_0000_0000 and -2 (0 result); profile/character offsets and all state-word bits.
    #[test]
    fn be_new_player_int_get_peak_flag_b_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_64d0);
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let character = ((seed / 3) % 4) as u32;
            put64(c, CFG_PROFILE, profile);
            let at = PROFILE_LIB
                .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
                .wrapping_add(character.wrapping_mul(CHAR_STRIDE))
                .wrapping_add(PROFILE_STATE_WORD);
            let word = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            put64(c, at, word);
            let kind: u64 = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_ffff,
                5 => 0x1_0000_0000,
                _ => 0xffff_ffff_ffff_fffe,
            };
            let flag: u64 = if (seed / 7) % 2 == 0 {
                0
            } else {
                match seed % 3 {
                    0 => 1,
                    1 => 0x1_0000_0000,
                    _ => 0xffff_ffff_ffff_ffff,
                }
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | character as u64;
            c.g[A3][0] = kind;
            c.g[T0][0] = flag;
        };
        fakes::boundary(a_be_new_player_int_get_peak_flag_b, 36, &setup);
        same_result(a_be_new_player_int_get_peak_flag_b, &setup, 36);
    }

    // --- BENewPlayerInt_GetCharRecordField27C (0x146d98). --------------------------------------
    // Branches reached: none in the body (two callee calls, signed character ids, whole rider).
    #[test]
    fn be_new_player_int_get_char_record_field_27c_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_6d98);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 4 {
                    0 => 0,
                    1 => 2,
                    2 => 0xff,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let slot = ((seed / 3) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let at = fixture_char_record(c, profile, slot);
            seed_profile_record(c, &mut r, at);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_get_char_record_field_27c, 12, &setup);
        same_result(a_be_new_player_int_get_char_record_field_27c, &setup, 12);
    }

    // --- BENewPlayerInt_SetCharRecordField27C (0x146e10). --------------------------------------
    // Branches reached: none in the body (two callee calls, signed character ids, whole value).
    #[test]
    fn benewplayerint_set_char_record_field27c_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_6e10);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let ch = match (seed + i) % 4 {
                    0 => 0,
                    1 => 3,
                    2 => 0xfe,
                    _ => r.next_u32() as u8,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CHAR_ID), ch);
            }
            let profile = (seed % 3) as u64 | high_bits(&mut r, seed);
            let slot = ((seed / 3) % 6) as u64 | high_bits(&mut r, seed.wrapping_add(1));
            put64(c, CFG_PROFILE, profile);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let at = fixture_char_record(c, profile, slot);
            seed_profile_record(c, &mut r, at);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | 2;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_benewplayerint_set_char_record_field27c, 12, &setup);
    }

    // --- BENewPlayerInt_SetName (0x146f40). ----------------------------------------------------
    // Branches reached: none in the body; slot lookup and the 12-byte strncpy call with the
    // whole 64-bit name pointer and all six slots.
    #[test]
    fn be_new_player_int_set_name_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_6f40);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | NAME as u64;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_name, 12, &setup);
    }

    // --- BENewPlayerInt_SetPadIndex (0x147220). ------------------------------------------------
    // Branches reached: whole 64-bit pad non-negative (flags updated: bit 0 = slot parity, bit 2
    // cleared) and negative (only `+0xc` stored); both slot parities and all six slots.
    #[test]
    fn be_new_player_int_set_pad_index_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7220);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                put8(
                    c,
                    player_record(i).wrapping_add(PLAYER_CHAR_ID),
                    (i * 7) as u8,
                );
            }
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let pad = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 0x7fff_ffff_ffff_ffff,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x8000_0000_0000_0000,
                5 => 0x0000_0001_0000_0005,
                6 => 0xffff_ffff_0000_0005,
                _ => full64(&mut r),
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = pad;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_pad_index, 16, &setup);
    }

    // --- BENewPlayerInt_SetPadIndexBySlot (0x1472c8). ------------------------------------------
    // Branches reached: whole 64-bit value non-negative vs negative; even/odd slots; all six
    // records and non-canonical high slot words.
    #[test]
    fn be_new_player_int_set_pad_index_by_slot_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_72c8);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u32;
            let value = match seed % 8 {
                0 => 0u64,
                1 => 2,
                2 => 0x7fff_ffff_ffff_ffff,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x8000_0000_0000_0000,
                5 => 0x0000_0001_0000_0004,
                6 => 0xffff_ffff_0000_0006,
                _ => full64(&mut r),
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | slot as u64;
            c.g[A2][0] = value;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary_mapped(
            a_be_new_player_int_set_pad_index_by_slot,
            20,
            &setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- BENewPlayerInt_GetPadIndexBySlot (0x147318). -----------------------------------------
    // Branches reached: none (all six slots, signed words).
    #[test]
    fn be_new_player_int_get_pad_index_by_slot_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7318);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u32;
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | slot as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary_mapped(
            a_be_new_player_int_get_pad_index_by_slot,
            12,
            &setup,
            fakes::kernel_map,
            &[],
        );
        same_result(a_be_new_player_int_get_pad_index_by_slot, &setup, 12);
    }

    // --- BENewPlayerInt_SetCharacter (0x147338). -----------------------------------------------
    // Branches reached: character-locked flag set (copies base record's unsigned character byte)
    // and clear (stores the argument's low byte); all six slots and signed base bytes.
    #[test]
    fn be_new_player_int_set_character_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7338);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let rec = player_record(i);
                let flags = (r.next_u32() & !4) | (((seed / 6 + i) & 1) << 2);
                put32(c, rec.wrapping_add(PLAYER_FLAGS), flags);
                put8(
                    c,
                    rec.wrapping_add(PLAYER_CHAR_ID),
                    (seed as u8).wrapping_add(i as u8),
                );
            }
            put8(c, player_record(0).wrapping_add(PLAYER_CHAR_ID), 0x5a);
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | (0x40 + seed % 60) as u64;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_character, 16, &setup);
    }

    // --- BENewPlayerInt_SetAltCharacter (0x1473d0). --------------------------------------------
    // Branches reached: none in the body (slot lookup and `+0x12` byte store).
    #[test]
    fn benew_player_int_set_alt_character_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_73d0);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r) | 0x81;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_benew_player_int_set_alt_character, 12, &setup);
    }

    // --- BENewPlayerInt_SetCharacterBySlot (0x147448). ----------------------------------------
    // Branches reached: locked flag clear (stores the argument byte) and set (copies base
    // record's unsigned byte); all six slots, both branches.
    #[test]
    fn be_new_player_int_set_character_by_slot_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7448);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let rec = player_record(i);
                let flags = (r.next_u32() & !4) | (((seed / 6 + i) & 1) << 2);
                put32(c, rec.wrapping_add(PLAYER_FLAGS), flags);
                put8(
                    c,
                    rec.wrapping_add(PLAYER_CHAR_ID),
                    (seed as u8).wrapping_add((3 * i) as u8),
                );
            }
            put8(c, player_record(0).wrapping_add(PLAYER_CHAR_ID), 0xa5);
            let slot = (seed % 6) as u32;
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | slot as u64;
            c.g[A2][0] = full64(&mut r) | 0x53;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary_mapped(
            a_be_new_player_int_set_character_by_slot,
            16,
            &setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- BENewPlayerInt_GetAltCharacterBySlot (0x1474c8). -------------------------------------
    // Branches reached: none (all six slots, positive and negative signed bytes).
    #[test]
    fn benewplayerint_get_alt_character_by_slot_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_74c8);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let v = match (seed / 6 + i) % 4 {
                    0 => 0u8,
                    1 => 0x7f,
                    2 => 0xff,
                    _ => 0x80,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_ALT_CHAR), v);
            }
            let slot = (seed % 6) as u32;
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | slot as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary_mapped(
            a_benewplayerint_get_alt_character_by_slot,
            12,
            &setup,
            fakes::kernel_map,
            &[],
        );
        same_result(a_benewplayerint_get_alt_character_by_slot, &setup, 12);
    }

    // --- BENewPlayerInt_GetVibration (0x1474e8). ----------------------------------------------
    // Branches reached: none in the body; bit 1 set and clear in all six slot flags words.
    #[test]
    fn be_new_player_int_get_vibration_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_74e8);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let rec = player_record(i);
                let flags = (r.next_u32() & !2) | (((seed / 6 + i) & 1) << 1);
                put32(c, rec.wrapping_add(PLAYER_FLAGS), flags);
            }
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_get_vibration, 12, &setup);
        same_result(a_be_new_player_int_get_vibration, &setup, 12);
    }

    // --- BENewPlayerInt_SetVibration (0x147528). ----------------------------------------------
    // Branches reached: none in the body; bit 1 cleared/set from on & 1, with zero, one and
    // whole-word high-bit variants that must be masked to bit 0.
    #[test]
    fn be_new_player_int_set_vibration_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7528);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let on = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 0x1_0000_0000,
                4 => 0x1_0000_0001,
                _ => 0xffff_ffff_ffff_ffff,
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = on;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_vibration, 16, &setup);
    }

    // --- BENewPlayerInt_GetSlotFlag3 (0x147580). ---------------------------------------------
    // Branches reached: none in the body; bit 3 set and clear in all six slot flags words.
    #[test]
    fn be_new_player_int_get_slot_flag3_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7580);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let rec = player_record(i);
                let flags = (r.next_u32() & !8) | (((seed / 6 + i) & 1) << 3);
                put32(c, rec.wrapping_add(PLAYER_FLAGS), flags);
            }
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_get_slot_flag3, 12, &setup);
        same_result(a_be_new_player_int_get_slot_flag3, &setup, 12);
    }

    // --- BENewPlayerInt_SetSlotFlag3 (0x1475c0). ----------------------------------------------
    // Branches reached: none in the body; bit 3 cleared/set from on & 1, including high-bit-only
    // values that must not affect the flag.
    #[test]
    fn be_new_player_int_set_slot_flag3_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_75c0);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            let on = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 0x1_0000_0000,
                4 => 0x1_0000_0001,
                _ => 0xffff_ffff_ffff_ffff,
            };
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = on;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_slot_flag3, 16, &setup);
    }

    // --- BENewPlayerInt_GetControlMap (0x147618). ---------------------------------------------
    // Branches reached: none in the body; signed control-map bytes (0, positive, 0x80, 0xff) in
    // all six slots, sign-extended into v0.
    #[test]
    fn be_new_player_int_get_control_map_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7618);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let v = match (seed / 6 + i) % 4 {
                    0 => 0u8,
                    1 => 0x7f,
                    2 => 0x80,
                    _ => 0xff,
                };
                put8(c, player_record(i).wrapping_add(PLAYER_CONTROL_MAP), v);
            }
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_get_control_map, 12, &setup);
        same_result(a_be_new_player_int_get_control_map, &setup, 12);
    }

    // --- BENewPlayerInt_SetControlMap (0x147658). ---------------------------------------------
    // Branches reached: none in the body (slot lookup and `+0x13` byte store, byte values with
    // high bits and sign bit).
    #[test]
    fn be_new_player_int_set_control_map_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7658);
            seed_player_table(c, &mut r);
            let slot = (seed % 6) as u64 | high_bits(&mut r, seed);
            put64(c, CFG_SLOT, slot);
            put64(c, CFG_SLOT.wrapping_add(8), slot);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r) | 0x81;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_set_control_map, 12, &setup);
    }

    // --- BENewPlayerInt_ShareSlot0CharRecord (0x147828). -------------------------------------
    // Branches reached: none in the body; two slot lookups (same and different slots across
    // call 0/1), unsigned base character copy and bit 2 set on the second slot's flags word.
    #[test]
    fn be_new_player_int_share_slot0_char_record_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7828);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let rec = player_record(i);
                put8(
                    c,
                    rec.wrapping_add(PLAYER_CHAR_ID),
                    (0x30 + i as u8).wrapping_add(seed as u8),
                );
                let flags = r.next_u32() & !4;
                put32(c, rec.wrapping_add(PLAYER_FLAGS), flags | ((seed & 1) << 2));
            }
            put8(c, player_record(0).wrapping_add(PLAYER_CHAR_ID), 0xc3);
            let slot_a = (seed % 6) as u64;
            let slot_b = ((seed / 6 + seed % 6) % 6) as u64;
            put64(
                c,
                CFG_SLOT,
                high_bits(&mut r, seed.wrapping_add(1)) | slot_a,
            );
            put64(
                c,
                CFG_SLOT.wrapping_add(8),
                high_bits(&mut r, seed.wrapping_add(2)) | slot_b,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | (seed % 7) as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_be_new_player_int_share_slot0_char_record, 24, &setup);
    }

    // --- BENewPlayerInt_ClearSharedCharRecord (0x147898). ------------------------------------
    // Branches reached: none in the body; index is taken from a1, two slot lookups (same and
    // different slots), first slot's `+0x11` cleared, second slot's flags bit 2 cleared.
    #[test]
    fn benew_player_int_clear_shared_char_record_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x0014_7898);
            seed_player_table(c, &mut r);
            for i in 0..6u32 {
                let rec = player_record(i);
                put8(
                    c,
                    rec.wrapping_add(PLAYER_CHAR_ID),
                    (0x50 + i as u8).wrapping_add(seed as u8),
                );
                let flags = (r.next_u32() & !4) | (((seed + i) & 1) << 2);
                put32(c, rec.wrapping_add(PLAYER_FLAGS), flags);
            }
            let slot_a = (seed % 6) as u64;
            let slot_b = ((seed / 6 + seed % 6) % 6) as u64;
            put64(
                c,
                CFG_SLOT,
                high_bits(&mut r, seed.wrapping_add(1)) | slot_a,
            );
            put64(
                c,
                CFG_SLOT.wrapping_add(8),
                high_bits(&mut r, seed.wrapping_add(2)) | slot_b,
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (seed % 7) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(a_benew_player_int_clear_shared_char_record, 24, &setup);
    }
}
