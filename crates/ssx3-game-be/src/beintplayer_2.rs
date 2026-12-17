//! `beintplayer_2` (be), native rewrite of the player/character interface
//! accessors, difficulty records, `BECharInt` attribute table helpers,
//! singleton destructors, the sharing query and the overall rating
//! (cluster n23, list `list-n23-be-beintplayer-2`).
//!
//! The guest player table (`0x0053_4fe0`, 0x1c-byte slots), the rider profile
//! table (`0x004a_6ca8`, 0x9b50 per profile, 0xf88 per character) and the
//! `BECharInt` attribute/stat table (`0x0053_5538`, three profiles of ten
//! 7-byte rows) stay in guest RAM at their real layouts and are reached
//! through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes, so the call logs match the generated bodies' and whole-register
//! inputs (`rider`, `index`, `bit`, `which`, `self`) are forwarded without
//! truncation. The two loops copy seven-byte rows byte-for-byte; the six
//! attribute setters share the profile/character address arithmetic but keep
//! their original `v0` leftovers (attribute 0 leaves `0x0053_5538`; attributes
//! 1..6 leave the computed row base).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, `mult` LO/HI side effects, `v0`/`v1` scratch leftovers except the
//! values the old epilogues leave live (`v0` of each function, the loops'
//! final target pointer), stale argument registers for callees that ignore
//! them, and event back-edge delivery timing (native code charges no cycles).
//! Kernel services: none (the singleton deletes reach `operator delete`
//! through the function table).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BENEW_PLAYER_INT_GET_SLOT: u32 = 0x0014_7798;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

const SET_ATTRIB0: u32 = 0x0014_83a0;
const SET_ATTRIB1: u32 = 0x0014_8470;
const SET_ATTRIB2: u32 = 0x0014_8540;
const SET_ATTRIB3: u32 = 0x0014_8610;
const SET_ATTRIB4: u32 = 0x0014_86e0;
const SET_ATTRIB5: u32 = 0x0014_87b0;
const SET_ATTRIB6: u32 = 0x0014_8880;

/// The seven attribute getters averaged by `BECharInt_GetOverallRating`, in
/// call order: attrib1, attrib3, attrib0, attrib4, attrib5, attrib6, attrib2.
const OVERALL_RATING_GETTERS: [u32; 7] = [
    0x0014_84e0,
    0x0014_8680,
    0x0014_8410,
    0x0014_8750,
    0x0014_8820,
    0x0014_88f0,
    0x0014_85b0,
];

// --- Guest data and field offsets. -------------------------------------------------------------

/// `D_00534FE0`: the per-slot player records, 0x1c bytes each.
const PLAYER_TABLE: u32 = 0x0053_4fe0;
const PLAYER_STRIDE: u32 = 0x1c;
const PLAYER_FLAGS: u32 = 0x10;
const PLAYER_CHARACTER: u32 = 0x11;

/// `D_004A6CA8`: the player-profile table (0x9b50 bytes per profile,
/// 0xf88 bytes per character record).
const PROFILES: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;
const PROFILE_INBOX: u32 = 0xe38;
const PROFILE_MESSAGE_FLAGS: u32 = 0xf08;
const PROFILE_LEVEL0: u32 = 0x280;
const PROFILE_PROGRESS0: u32 = 0x282;
const PROFILE_LEVEL1: u32 = 0x284;
const PROFILE_PROGRESS1: u32 = 0x286;

/// `D_00535538`: the BE attribute/stat table; the three characters'
/// attribute bytes are rows of 7 bytes inside each 0x46-byte profile block.
const STAT_TABLE: u32 = 0x0053_5538;
const STAT_PROFILE_STRIDE: u32 = 0x46;
const STAT_ENTRY_STRIDE: u32 = 7;

/// The three ten-row tables `BECharInt_Commit` fills from `STAT_TABLE` and
/// `BECharInt_Reset` copies back, 0xf88 bytes apart.
const STAT_SUBMIT_0: u32 = 0x004a_7887;
const STAT_SUBMIT_1: u32 = 0x004b_13d7;
const STAT_SUBMIT_2: u32 = 0x004b_af27;
const STAT_SUBMIT_ROWS: u32 = 10;
const STAT_SUBMIT_ROW_BYTES: u32 = 7;
const STAT_SUBMIT_ROW_STRIDE: u32 = 0xf88;
/// The offset between the three profile blocks in `STAT_TABLE`.
const STAT_SUBMIT_BLOCK_STRIDE: u32 = 0x46;
/// The offset between the second and third profile blocks relative to the
/// first (two profile blocks).
const STAT_SUBMIT_BLOCK2: u32 = 0x8c;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `target` with only `a0` set (whole 64-bit lane), zeroing the rest.
fn call_a0(c: &mut Cpu, target: u32, a0: u64) -> R<u64> {
    call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])
}

/// The `0x0053_4fe0 + slot*0x1c` record address for a slot returned by
/// `BENewPlayerInt_GetSlot`.
#[inline]
fn player_record(slot: u64) -> u32 {
    PLAYER_TABLE.wrapping_add((slot as u32).wrapping_mul(PLAYER_STRIDE))
}

/// The profile/character record address
/// `0x004a_6ca8 + profile*0x9b50 + character*0xf88`.
#[inline]
fn profile_record(profile: u32, character: u32) -> u32 {
    PROFILES
        .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
}

/// Copy seven bytes from `src` to `dst` (the generated `lwl`/`lwr` pair plus
/// the three trailing `lb`/`sb` bytes).
#[inline]
fn copy_row7(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; 7];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

// --- BENewPlayerInt_GetInbox (0x00147908). -----------------------------------------------------

/// `void* BENewPlayerInt_GetInbox(int index)` (0x147908): the character
/// record's inbox at `+0xe38`, selected by the profile of `index` and the
/// character byte of the player slot of `index`.
pub fn be_new_player_int_get_inbox(c: &mut Cpu, index: u64) -> R<u32> {
    let profile = call_a0(c, BE_GET_RIDER_PROFILE, index)?;
    let slot = call_a0(c, BENEW_PLAYER_INT_GET_SLOT, index)?;
    let record = player_record(slot);
    let character = c.lb(record.wrapping_add(PLAYER_CHARACTER)) as u32;
    let base = profile_record(profile as u32, character);
    Ok(base.wrapping_add(PROFILE_INBOX))
}

// --- BENewPlayerInt_IsMessageFlagSet (0x00147980). ---------------------------------------------

/// `int BENewPlayerInt_IsMessageFlagSet(int index, int bit)` (0x147980):
/// test one bit of the per-profile/per-character message flag word at
/// `+0xf08`. The whole 64-bit `bit` is compared against `-1` as the old body
/// does and the low word is used for the word index and mask.
pub fn benew_player_int_is_message_flag_set(c: &mut Cpu, index: u64, bit: u64) -> R<u32> {
    let profile = call_a0(c, BE_GET_RIDER_PROFILE, index)?;
    let slot = call_a0(c, BENEW_PLAYER_INT_GET_SLOT, index)?;
    let record = player_record(slot);
    let character = c.lb(record.wrapping_add(PLAYER_CHARACTER)) as u32;
    let base = profile_record(profile as u32, character);

    let adjusted = if (-1i64) < (bit as i64) {
        bit as u32
    } else {
        (bit as u32).wrapping_add(0x1f)
    };
    let word_index = ((adjusted as i32) >> 5) as u32;
    let word_offset = word_index.wrapping_shl(2);
    let word = c.lw(base
        .wrapping_add(word_offset)
        .wrapping_add(PROFILE_MESSAGE_FLAGS)) as u32;
    let mask = 1u32.wrapping_shl((bit as u32) & 31);
    Ok(((word & mask) != 0) as u32)
}

// --- BENewPlayerInt_GetDifficulty (0x00147cb8). ------------------------------------------------

/// `short BENewPlayerInt_GetDifficulty(int which, int unused)` (0x147cB8):
/// the current profile-0 character's difficulty halfword (`+0x280` when
/// `which != 0`, `+0x284` otherwise), sign-extended.
pub fn be_new_player_int_get_difficulty(c: &mut Cpu, which: u64) -> R<u32> {
    let character = call_a0(c, BE_GET_RIDER_CHARACTER, 0)? as u32;
    let base = profile_record(0, character);
    let offset = if which != 0 {
        PROFILE_LEVEL0
    } else {
        PROFILE_LEVEL1
    };
    Ok(c.lh(base.wrapping_add(offset)) as u32)
}

// --- BENewPlayerInt_RaiseDifficulty / LowerDifficulty (0x00147d20 / 0x00147e18). --------------

/// Shared body of the difficulty progress/level steppers. `which == 0`
/// selects the `level1`/`progress1` pair at `+0x284`/`+0x286`; any nonzero
/// `which` selects `level0`/`progress0` at `+0x280`/`+0x282`. The progress
/// halfword wraps as an `i16`; at the wrap the level steps (bounded to 2 on
/// raise, to 0 on lower) and progress resets to 0. Returns the record base the
/// old epilogue leaves in `v0`.
fn adjust_difficulty(c: &mut Cpu, which: u64, raise: bool) -> R<u32> {
    let character = call_a0(c, BE_GET_RIDER_CHARACTER, 0)? as u32;
    let base = profile_record(0, character);
    let (level_offset, progress_offset) = if which == 0 {
        (PROFILE_LEVEL1, PROFILE_PROGRESS1)
    } else {
        (PROFILE_LEVEL0, PROFILE_PROGRESS0)
    };
    let mut level = c.lh(base.wrapping_add(level_offset)) as i16;
    let mut progress = c.lh(base.wrapping_add(progress_offset)) as i16;
    if raise {
        progress = progress.wrapping_add(1);
        if progress >= 2 {
            if level < 2 {
                level = level.wrapping_add(1);
            }
            progress = 0;
        }
    } else {
        progress = progress.wrapping_sub(1);
        if progress < -1 {
            if level != 0 {
                level = level.wrapping_sub(1);
            }
            progress = 0;
        }
    }
    c.sh(base.wrapping_add(level_offset), level as i64 as u64);
    c.sh(base.wrapping_add(progress_offset), progress as i64 as u64);
    Ok(base)
}

/// `void BENewPlayerInt_RaiseDifficulty(void* self, int which)` (0x147d20).
pub fn benewplayerint_raise_difficulty(c: &mut Cpu, which: u64) -> R<u32> {
    adjust_difficulty(c, which, true)
}

/// `void BENewPlayerInt_LowerDifficulty(void* self, int which)` (0x147e18).
pub fn benewplayerint_lower_difficulty(c: &mut Cpu, which: u64) -> R<u32> {
    adjust_difficulty(c, which, false)
}

// --- BECharInt_Commit / Reset (0x00147fd8 / 0x00148098). ---------------------------------------

/// `void BECharInt_Commit(void)` (0x147fd8): publish the three profiles' ten
/// seven-byte attribute rows from `0x0053_5538` into the three submit tables.
/// Returns the final third-table pointer the old loop leaves in `v0`.
pub fn be_char_int_commit(c: &mut Cpu) -> u32 {
    let mut src = STAT_TABLE;
    let mut dst0 = STAT_SUBMIT_0;
    let mut dst1 = STAT_SUBMIT_1;
    let mut dst2 = STAT_SUBMIT_2;
    let mut count: i64 = (STAT_SUBMIT_ROWS - 1) as i64;
    loop {
        copy_row7(c, src, dst0);
        copy_row7(c, src.wrapping_add(STAT_SUBMIT_BLOCK_STRIDE), dst1);
        copy_row7(c, src.wrapping_add(STAT_SUBMIT_BLOCK2), dst2);

        dst0 = dst0.wrapping_add(STAT_SUBMIT_ROW_STRIDE);
        dst1 = dst1.wrapping_add(STAT_SUBMIT_ROW_STRIDE);
        dst2 = dst2.wrapping_add(STAT_SUBMIT_ROW_STRIDE);
        src = src.wrapping_add(STAT_SUBMIT_ROW_BYTES);
        count -= 1;
        if count >= 0 {
            if event_due(c) {
                deliver_event_here(c, 0x0014_8000);
            }
        } else {
            return dst2;
        }
    }
}

/// `void BECharInt_Reset(void)` (0x148098): copy the three submit tables back
/// into the `0x0053_5538` attribute table. Returns the final third-source
/// pointer the old loop leaves in `v0`.
pub fn be_char_int_reset(c: &mut Cpu) -> u32 {
    let mut dst = STAT_TABLE;
    let mut src0 = STAT_SUBMIT_0;
    let mut src1 = STAT_SUBMIT_1;
    let mut src2 = STAT_SUBMIT_2;
    let mut count: i64 = (STAT_SUBMIT_ROWS - 1) as i64;
    loop {
        copy_row7(c, src0, dst);
        copy_row7(c, src1, dst.wrapping_add(STAT_SUBMIT_BLOCK_STRIDE));
        copy_row7(c, src2, dst.wrapping_add(STAT_SUBMIT_BLOCK2));

        src0 = src0.wrapping_add(STAT_SUBMIT_ROW_STRIDE);
        src1 = src1.wrapping_add(STAT_SUBMIT_ROW_STRIDE);
        src2 = src2.wrapping_add(STAT_SUBMIT_ROW_STRIDE);
        dst = dst.wrapping_add(STAT_SUBMIT_ROW_BYTES);
        count -= 1;
        if count >= 0 {
            if event_due(c) {
                deliver_event_here(c, 0x0014_80c0);
            }
        } else {
            return src2;
        }
    }
}

// --- BECharInt_SetAttrib0..6 (0x001483a0 .. 0x00148880). ---------------------------------------

/// The `0x0053_5538 + profile*0x46 + character*7` row base shared by the
/// attribute setters.
fn stat_row(c: &mut Cpu, rider: u64) -> R<u32> {
    let profile = call_a0(c, BE_GET_RIDER_PROFILE, rider)? as u32;
    let character = call_a0(c, BE_GET_RIDER_CHARACTER, rider)? as u32;
    Ok(STAT_TABLE
        .wrapping_add(profile.wrapping_mul(STAT_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(STAT_ENTRY_STRIDE)))
}

/// `void BECharInt_SetAttrib0(void* self, int rider, int value)` (0x1483a0):
/// store `value` in the rider character's attribute byte 0. The old epilogue
/// leaves the table base in `v0`.
pub fn be_char_int_set_attrib0(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    let row = stat_row(c, rider)?;
    c.sb(row, value as u64);
    Ok(STAT_TABLE)
}

fn set_attrib(c: &mut Cpu, rider: u64, value: u8, index: u32) -> R<u32> {
    let row = stat_row(c, rider)?;
    c.sb(row.wrapping_add(index), value as u64);
    Ok(row)
}

/// `void BECharInt_SetAttrib1(...)` (0x148470).
pub fn be_char_int_set_attrib1(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    set_attrib(c, rider, value, 1)
}

/// `void BECharInt_SetAttrib2(...)` (0x148540).
pub fn be_char_int_set_attrib2(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    set_attrib(c, rider, value, 2)
}

/// `void BECharInt_SetAttrib3(...)` (0x148610).
pub fn be_char_int_set_attrib3(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    set_attrib(c, rider, value, 3)
}

/// `void BECharInt_SetAttrib4(...)` (0x1486e0).
pub fn be_char_int_set_attrib4(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    set_attrib(c, rider, value, 4)
}

/// `void BECharInt_SetAttrib5(...)` (0x1487b0).
pub fn be_char_int_set_attrib5(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    set_attrib(c, rider, value, 5)
}

/// `void BECharInt_SetAttrib6(...)` (0x148880).
pub fn be_char_int_set_attrib6(c: &mut Cpu, rider: u64, value: u8) -> R<u32> {
    set_attrib(c, rider, value, 6)
}

// --- BECharInt_SetAllAttribs (0x00148aa8). -----------------------------------------------------

/// `void BECharInt_SetAllAttribs(void* self, int rider, int value)`
/// (0x148aa8): write `value*5` to all seven attribute bytes through the
/// seven setters, in the old call order. Leaves the final callee's `v0`.
pub fn be_char_int_set_all_attribs(c: &mut Cpu, this: u64, rider: u64, value: u64) -> R<()> {
    let five = sx((value as u32).wrapping_mul(5));
    for target in [
        SET_ATTRIB1,
        SET_ATTRIB3,
        SET_ATTRIB0,
        SET_ATTRIB4,
        SET_ATTRIB5,
        SET_ATTRIB6,
        SET_ATTRIB2,
    ] {
        let _ = call_full(c, target, [this, rider, five, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- BECharInt_GetAttrib0..6ByChar (0x00148b78 .. 0x00148d58). --------------------------------

/// Shared body of the seven `BECharInt_GetAttribNByChar` accessors: sign-
/// extended signed byte at attribute index `field` of
/// `0x0053_5538 + profile*0x46 + character*7`.
fn get_attrib(c: &mut Cpu, profile: u32, character: u32, field: u32) -> u32 {
    let row = STAT_TABLE
        .wrapping_add(profile.wrapping_mul(STAT_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(STAT_ENTRY_STRIDE));
    c.lb(row.wrapping_add(field)) as u32
}

/// `int BECharInt_GetAttrib0ByChar(int profile, int character)` (0x148b78).
pub fn be_char_int_get_attrib0_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 0)
}

/// `int BECharInt_GetAttrib1ByChar(...)` (0x148bc8).
pub fn be_char_int_get_attrib1_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 1)
}

/// `int BECharInt_GetAttrib2ByChar(...)` (0x148c18).
pub fn be_char_int_get_attrib2_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 2)
}

/// `int BECharInt_GetAttrib3ByChar(...)` (0x148c68).
pub fn be_char_int_get_attrib3_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 3)
}

/// `int BECharInt_GetAttrib4ByChar(...)` (0x148cb8).
pub fn be_char_int_get_attrib4_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 4)
}

/// `int BECharInt_GetAttrib5ByChar(...)` (0x148d08).
pub fn be_char_int_get_attrib5_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 5)
}

/// `int BECharInt_GetAttrib6ByChar(...)` (0x148d58).
pub fn be_char_int_get_attrib6_by_char(c: &mut Cpu, profile: u32, character: u32) -> u32 {
    get_attrib(c, profile, character, 6)
}

// --- Singleton destructors (0x0015bc88 / 0x0015c678). ------------------------------------------

/// Shared body of the two singleton destructors: load the pointer from
/// `gp - gp_offset`, call `operator delete`, then clear the same global at
/// the `gp` in force after the call. Leaves the callee's whole `v0`.
fn destroy_instance(c: &mut Cpu, gp_offset: u32) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(gp_offset);
    let instance = c.lw(slot);
    let _ = call_a0(c, OPERATOR_DELETE, instance)?;
    let slot = (c.g[GP][0] as u32).wrapping_sub(gp_offset);
    c.sw(slot, 0);
    Ok(())
}

/// `void BENewPlayerInt_DestroyInstance(void)` (0x15bc88): delete and clear
/// `gp - 0x1f30`.
pub fn be_new_player_int_destroy_instance(c: &mut Cpu) -> R<()> {
    destroy_instance(c, 0x1f30)
}

/// `void BECharInt_DestroyInstance(void)` (0x15c678): delete and clear
/// `gp - 0x1f2c`.
pub fn be_char_int_destroy_instance(c: &mut Cpu) -> R<()> {
    destroy_instance(c, 0x1f2c)
}

// --- BENewPlayerInt_IsSharingCharRecord (0x001477e8). -----------------------------------------

/// `int BENewPlayerInt_IsSharingCharRecord(int player)` (0x1477e8): bit 2 of
/// the flags word at `+0x10` of the player slot's 0x1c-byte record.
pub fn be_new_player_int_is_sharing_char_record(c: &mut Cpu, player: u64) -> R<u32> {
    let slot = call_a0(c, BENEW_PLAYER_INT_GET_SLOT, player)?;
    let record = player_record(slot);
    let flags = c.lw(record.wrapping_add(PLAYER_FLAGS)) as u32;
    Ok((flags >> 2) & 1)
}

// --- BECharInt_GetOverallRating (0x00148950). -------------------------------------------------

/// `int BECharInt_GetOverallRating(BECharInt* self, int rider)` (0x148950):
/// `sum(attr / 5)` over the seven attribute getters in the old order, then
/// `sum / 7`; returns the mean when positive, otherwise 1. All divisions are
/// signed 32-bit truncating divisions and the sum wraps as a 32-bit word.
pub fn be_char_int_get_overall_rating(c: &mut Cpu, this: u64, rider: u64) -> R<u32> {
    let mut sum: i32 = 0;
    for &target in &OVERALL_RATING_GETTERS {
        let v = call_full(c, target, [this, rider, 0, 0, 0, 0, 0, 0])?;
        sum = sum.wrapping_add((v as u32 as i32) / 5);
    }
    let mean = sum / 7;
    Ok(if mean > 0 { mean as u32 } else { 1 })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_new_player_int_get_inbox(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg64(c, 1);
    let r = be_new_player_int_get_inbox(c, index);
    done_u32(c, ra, r);
}

fn a_benew_player_int_is_message_flag_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg64(c, 1);
    let bit = arg64(c, 2);
    let r = benew_player_int_is_message_flag_set(c, index, bit);
    done_u32(c, ra, r);
}

fn a_be_new_player_int_get_difficulty(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let which = arg64(c, 1);
    let r = be_new_player_int_get_difficulty(c, which);
    done_u32(c, ra, r);
}

fn a_benewplayerint_raise_difficulty(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let which = arg64(c, 1);
    let r = benewplayerint_raise_difficulty(c, which);
    done_u32(c, ra, r);
}

fn a_benewplayerint_lower_difficulty(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let which = arg64(c, 1);
    let r = benewplayerint_lower_difficulty(c, which);
    done_u32(c, ra, r);
}

fn a_be_char_int_commit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_char_int_commit(c);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_char_int_reset(c);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_set_attrib0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib0(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_attrib1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib1(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_attrib2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib2(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_attrib3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib3(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_attrib4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib4(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_attrib5(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib5(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_attrib6(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let value = arg(c, 2) as u8;
    let r = be_char_int_set_attrib6(c, rider, value);
    done_u32(c, ra, r);
}

fn a_be_char_int_set_all_attribs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rider = arg64(c, 1);
    let value = arg64(c, 2);
    let r = be_char_int_set_all_attribs(c, this, rider, value);
    done_void(c, ra, r);
}

fn a_be_char_int_get_attrib0_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib0_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_get_attrib1_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib1_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_get_attrib2_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib2_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_get_attrib3_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib3_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_get_attrib4_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib4_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_get_attrib5_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib5_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_char_int_get_attrib6_by_char(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let profile = arg(c, 1);
    let character = arg(c, 2);
    let v = be_char_int_get_attrib6_by_char(c, profile, character);
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn a_be_new_player_int_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_new_player_int_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_char_int_destroy_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_char_int_destroy_instance(c);
    done_void(c, ra, r);
}

fn a_be_new_player_int_is_sharing_char_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let player = arg64(c, 0);
    let r = be_new_player_int_is_sharing_char_record(c, player);
    done_u32(c, ra, r);
}

fn a_be_char_int_get_overall_rating(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rider = arg64(c, 1);
    let r = be_char_int_get_overall_rating(c, this, rider);
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_7908,
        a_be_new_player_int_get_inbox,
        "BENewPlayerInt_GetInbox",
    ),
    (
        0x0014_7980,
        a_benew_player_int_is_message_flag_set,
        "BENewPlayerInt_IsMessageFlagSet",
    ),
    (
        0x0014_7cb8,
        a_be_new_player_int_get_difficulty,
        "BENewPlayerInt_GetDifficulty",
    ),
    (
        0x0014_7d20,
        a_benewplayerint_raise_difficulty,
        "BENewPlayerInt_RaiseDifficulty",
    ),
    (
        0x0014_7e18,
        a_benewplayerint_lower_difficulty,
        "BENewPlayerInt_LowerDifficulty",
    ),
    (0x0014_7fd8, a_be_char_int_commit, "BECharInt_Commit"),
    (0x0014_8098, a_be_char_int_reset, "BECharInt_Reset"),
    (
        0x0014_83a0,
        a_be_char_int_set_attrib0,
        "BECharInt_SetAttrib0",
    ),
    (
        0x0014_8470,
        a_be_char_int_set_attrib1,
        "BECharInt_SetAttrib1",
    ),
    (
        0x0014_8540,
        a_be_char_int_set_attrib2,
        "BECharInt_SetAttrib2",
    ),
    (
        0x0014_8610,
        a_be_char_int_set_attrib3,
        "BECharInt_SetAttrib3",
    ),
    (
        0x0014_86e0,
        a_be_char_int_set_attrib4,
        "BECharInt_SetAttrib4",
    ),
    (
        0x0014_87b0,
        a_be_char_int_set_attrib5,
        "BECharInt_SetAttrib5",
    ),
    (
        0x0014_8880,
        a_be_char_int_set_attrib6,
        "BECharInt_SetAttrib6",
    ),
    (
        0x0014_8aa8,
        a_be_char_int_set_all_attribs,
        "BECharInt_SetAllAttribs",
    ),
    (
        0x0014_8b78,
        a_be_char_int_get_attrib0_by_char,
        "BECharInt_GetAttrib0ByChar",
    ),
    (
        0x0014_8bc8,
        a_be_char_int_get_attrib1_by_char,
        "BECharInt_GetAttrib1ByChar",
    ),
    (
        0x0014_8c18,
        a_be_char_int_get_attrib2_by_char,
        "BECharInt_GetAttrib2ByChar",
    ),
    (
        0x0014_8c68,
        a_be_char_int_get_attrib3_by_char,
        "BECharInt_GetAttrib3ByChar",
    ),
    (
        0x0014_8cb8,
        a_be_char_int_get_attrib4_by_char,
        "BECharInt_GetAttrib4ByChar",
    ),
    (
        0x0014_8d08,
        a_be_char_int_get_attrib5_by_char,
        "BECharInt_GetAttrib5ByChar",
    ),
    (
        0x0014_8d58,
        a_be_char_int_get_attrib6_by_char,
        "BECharInt_GetAttrib6ByChar",
    ),
    (
        0x0015_bc88,
        a_be_new_player_int_destroy_instance,
        "BENewPlayerInt_DestroyInstance",
    ),
    (
        0x0015_c678,
        a_be_char_int_destroy_instance,
        "BECharInt_DestroyInstance",
    ),
    (
        0x0014_77e8,
        a_be_new_player_int_is_sharing_char_record,
        "BENewPlayerInt_IsSharingCharRecord",
    ),
    (
        0x0014_8950,
        a_be_char_int_get_overall_rating,
        "BECharInt_GetOverallRating",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintplayer_2`).
    const GATE: u32 = DATA + 0x3140;
    const MAGIC: u32 = 0x5e23_0015;

    // Fixture range: DATA + 0xc0_0000 .. DATA + 0xc4_0000.
    const F: u32 = DATA + 0xc0_0000;
    const RESULT: u32 = F + 0x00;
    const CFG: u32 = F + 0x20;
    const CFG_PROFILE: u32 = CFG + 0x00;
    const CFG_CHARACTER: u32 = CFG + 0x08;
    const CFG_SLOT: u32 = CFG + 0x10;
    const CFG_DELETE_V0: u32 = CFG + 0x18;
    const CFG_UNWIND: u32 = CFG + 0x20;
    const CFG_CALLS: u32 = CFG + 0x24;
    const CFG_ATTRIBS: u32 = CFG + 0x28;
    const CFG_MUTATE_GP: u32 = CFG + 0x50;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put_cfg64(c: &mut Cpu, a: u32, v: u64) {
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x80 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put32(c, GATE, MAGIC);
        arm();
        r
    }

    fn seed_bytes(c: &mut Cpu, r: &mut Rng, addr: u32, len: u32) {
        for i in 0..len {
            c.bus.write8(addr.wrapping_add(i), r.next_u32() as u8);
        }
    }

    fn seed_stat_table(c: &mut Cpu, r: &mut Rng) {
        seed_bytes(c, r, STAT_TABLE, 3 * STAT_PROFILE_STRIDE);
    }

    fn seed_stat_copies(c: &mut Cpu, r: &mut Rng) {
        seed_stat_table(c, r);
        for base in [STAT_SUBMIT_0, STAT_SUBMIT_1, STAT_SUBMIT_2] {
            for row in 0..STAT_SUBMIT_ROWS {
                let at = base.wrapping_add(row.wrapping_mul(STAT_SUBMIT_ROW_STRIDE));
                for j in -4i32..=10 {
                    c.bus.write8(at.wrapping_add(j as u32), r.next_u32() as u8);
                }
            }
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn check_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.g[V0][0] = 0xC0DE_0000_0000_005A ^ ((n as u64) << 8);
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    fn fake_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_profile),
                ssx3_ee::s01::f_0014a0e0__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_character),
                ssx3_ee::s01::f_0014a080__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_CHARACTER);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_slot(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_slot), ssx3_ee::s01::f_00147798__generated);
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_SLOT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_DELETE_V0);
        let new_gp = c.bus.read32(CFG_MUTATE_GP);
        if new_gp != 0 {
            c.g[GP][0] = new_gp as u64;
        }
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! void_target_fake {
        ($name:ident, $value:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                if check_unwind(c) {
                    return;
                }
                c.g[V0][0] = sx($value);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    void_target_fake!(
        fake_set_attrib0,
        0xD000_0000 ^ 0x0014_83a0,
        ssx3_ee::s01::f_001483a0__generated
    );
    void_target_fake!(
        fake_set_attrib1,
        0xD000_0000 ^ 0x0014_8470,
        ssx3_ee::s01::f_00148470__generated
    );
    void_target_fake!(
        fake_set_attrib2,
        0xD000_0000 ^ 0x0014_8540,
        ssx3_ee::s01::f_00148540__generated
    );
    void_target_fake!(
        fake_set_attrib3,
        0xD000_0000 ^ 0x0014_8610,
        ssx3_ee::s01::f_00148610__generated
    );
    void_target_fake!(
        fake_set_attrib4,
        0xD000_0000 ^ 0x0014_86e0,
        ssx3_ee::s01::f_001486e0__generated
    );
    void_target_fake!(
        fake_set_attrib5,
        0xD000_0000 ^ 0x0014_87b0,
        ssx3_ee::s01::f_001487b0__generated
    );
    void_target_fake!(
        fake_set_attrib6,
        0xD000_0000 ^ 0x0014_8880,
        ssx3_ee::s01::f_00148880__generated
    );

    macro_rules! getter_fake {
        ($name:ident, $slot:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                if check_unwind(c) {
                    return;
                }
                let v = c.bus.read32(CFG_ATTRIBS + 4 * $slot) as i32;
                c.g[V0][0] = 0xdead_beef_0000_0000u64 | (v as u32 as u64);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    getter_fake!(fake_get_attrib1, 0u32, ssx3_ee::s01::f_001484e0__generated);
    getter_fake!(fake_get_attrib3, 1u32, ssx3_ee::s01::f_00148680__generated);
    getter_fake!(fake_get_attrib0, 2u32, ssx3_ee::s01::f_00148410__generated);
    getter_fake!(fake_get_attrib4, 3u32, ssx3_ee::s01::f_00148750__generated);
    getter_fake!(fake_get_attrib5, 4u32, ssx3_ee::s01::f_00148820__generated);
    getter_fake!(fake_get_attrib6, 5u32, ssx3_ee::s01::f_001488f0__generated);
    getter_fake!(fake_get_attrib2, 6u32, ssx3_ee::s01::f_001485b0__generated);

    fn arm() {
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0E0),
            fake_profile,
            prev_cell(fake_profile),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
            fake_character,
            prev_cell(fake_character),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147798),
            fake_slot,
            prev_cell(fake_slot),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001483A0),
            fake_set_attrib0,
            prev_cell(fake_set_attrib0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148470),
            fake_set_attrib1,
            prev_cell(fake_set_attrib1),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148540),
            fake_set_attrib2,
            prev_cell(fake_set_attrib2),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148610),
            fake_set_attrib3,
            prev_cell(fake_set_attrib3),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001486E0),
            fake_set_attrib4,
            prev_cell(fake_set_attrib4),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001487B0),
            fake_set_attrib5,
            prev_cell(fake_set_attrib5),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148880),
            fake_set_attrib6,
            prev_cell(fake_set_attrib6),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001484E0),
            fake_get_attrib1,
            prev_cell(fake_get_attrib1),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148680),
            fake_get_attrib3,
            prev_cell(fake_get_attrib3),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148410),
            fake_get_attrib0,
            prev_cell(fake_get_attrib0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148750),
            fake_get_attrib4,
            prev_cell(fake_get_attrib4),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148820),
            fake_get_attrib5,
            prev_cell(fake_get_attrib5),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001488F0),
            fake_get_attrib6,
            prev_cell(fake_get_attrib6),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001485B0),
            fake_get_attrib2,
            prev_cell(fake_get_attrib2),
        );
    }

    macro_rules! pair_v0 {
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

    // --- BENewPlayerInt_GetInbox. --------------------------------------------------------------
    // Branches: the two calls with whole 64-bit index lanes, unwind at either call, and the
    // signed character byte read at the slot record (0, 1, 0x7f, 0x80, 0xff, random) with
    // arbitrary profile values and high halves.

    pair_v0!(
        old_get_inbox,
        new_get_inbox,
        ssx3_ee::s01::f_00147908__generated,
        a_be_new_player_int_get_inbox
    );

    #[test]
    fn be_new_player_int_get_inbox_boundary() {
        fakes::boundary(old_get_inbox, new_get_inbox, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_7908);
            let slot = ((seed / 2) % 4) as u64;
            let profile = match (seed / 8) % 4 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put_cfg64(c, CFG_SLOT, high_bits(&mut r, seed) | slot);
            put_cfg64(c, CFG_PROFILE, high_bits(&mut r, seed / 2) | profile as u64);
            fill(c, &mut r, PLAYER_TABLE, (4 * PLAYER_STRIDE) / 4);
            let ch = match (seed / 4) % 6 {
                0 => 0u8,
                1 => 1,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => r.next_u32() as u8,
            };
            let slot_addr = PLAYER_TABLE.wrapping_add((slot as u32).wrapping_mul(PLAYER_STRIDE));
            c.bus.write8(slot_addr.wrapping_add(PLAYER_CHARACTER), ch);
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, ((seed / 8) % 2) as u32);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_IsMessageFlagSet. ------------------------------------------------------
    // Branches: the two calls with whole 64-bit index lanes, unwind at either call, the
    // whole-64-bit bit >= 0 test (including nonzero high words with small low words), the
    // arithmetic word-index shift and low-word mask, and the flag word hit/miss.

    pair_v0!(
        old_message_flag,
        new_message_flag,
        ssx3_ee::s01::f_00147980__generated,
        a_benew_player_int_is_message_flag_set
    );

    #[test]
    fn benew_player_int_is_message_flag_set_boundary() {
        fakes::boundary(old_message_flag, new_message_flag, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_7980);
            let slot = ((seed / 2) % 4) as u32;
            let profile = ((seed / 4) % 3) as u32;
            let ch = [0u8, 1, 0x7f, 0x80, 0xff][((seed / 6) % 5) as usize];
            let char_word = ch as i8 as i32 as u32;
            put_cfg64(c, CFG_SLOT, high_bits(&mut r, seed) | slot as u64);
            put_cfg64(c, CFG_PROFILE, high_bits(&mut r, seed / 3) | profile as u64);
            fill(c, &mut r, PLAYER_TABLE, (4 * PLAYER_STRIDE) / 4);
            let slot_addr = PLAYER_TABLE.wrapping_add(slot.wrapping_mul(PLAYER_STRIDE));
            c.bus.write8(slot_addr.wrapping_add(PLAYER_CHARACTER), ch);
            let base = PROFILES
                .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
                .wrapping_add(char_word.wrapping_mul(CHARACTER_STRIDE));
            let flags = base.wrapping_add(PROFILE_MESSAGE_FLAGS);
            fill(c, &mut r, flags.wrapping_sub(0x40), 0x100 / 4);
            for k in 0..8u32 {
                let w = match ((seed / 8) as u32 + k) % 3 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, flags.wrapping_sub(4).wrapping_add(4 * k), w);
            }
            let bit: u64 = match (seed / 4) % 8 {
                0 => 0,
                1 => 1,
                2 => 31,
                3 => 32,
                4 => 63,
                5 => 0xffff_ffff_ffff_ffff,
                6 => 0xffff_ffff_0000_003f,
                _ => 0x7fff_ffff_0000_0005,
            };
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, ((seed / 8) % 2) as u32);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = bit;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_GetDifficulty. ---------------------------------------------------------
    // Branches: the character lookup call with a0 = 0 (and unwind), the whole-64-bit `which != 0`
    // test (zero, low-only, high-only, all ones, random), and the signed halfword load at
    // +0x280 / +0x284.

    pair_v0!(
        old_difficulty,
        new_difficulty,
        ssx3_ee::s01::f_00147cb8__generated,
        a_be_new_player_int_get_difficulty
    );

    fn edge_halfword(r: &mut Rng, k: u32) -> u16 {
        match k % 9 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff,
            5 => 0xfffe,
            6 => 0x7fff,
            7 => 0x8000,
            _ => r.next_u32() as u16,
        }
    }

    #[test]
    fn be_new_player_int_get_difficulty_boundary() {
        fakes::boundary(old_difficulty, new_difficulty, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_7cb8);
            let character = ((seed / 2) % 4) as u32;
            put_cfg64(c, CFG_CHARACTER, high_bits(&mut r, seed) | character as u64);
            let base = profile_record(0, character);
            fill(c, &mut r, base.wrapping_add(0x280), 4);
            for i in 0..4u32 {
                let off = 0x280 + 2 * i;
                put16(c, base.wrapping_add(off), edge_halfword(&mut r, seed + i));
            }
            let which: u64 = match (seed / 4) % 5 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = which;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BENewPlayerInt_RaiseDifficulty / LowerDifficulty. -------------------------------------
    // Branches: the character lookup call with a0 = 0 (and unwind), the whole-64-bit
    // `which == 0` select of the two level/progress pairs, the i16 progress wrap, the
    // progress >= 2 / progress < -1 step test, the level < 2 / level != 0 bound, and the two
    // halfword stores. Seeds cycle the 5 which classes against the 9 progress/level edge values.

    fn difficulty_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        let character = ((seed / 2) % 4) as u32;
        put_cfg64(c, CFG_CHARACTER, high_bits(&mut r, seed) | character as u64);
        let base = profile_record(0, character);
        fill(c, &mut r, base.wrapping_add(0x27c), 4);
        for i in 0..4u32 {
            let off = 0x280 + 2 * i;
            put16(c, base.wrapping_add(off), edge_halfword(&mut r, seed + i));
        }
        let which: u64 = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            3 => 0xffff_ffff_ffff_ffff,
            _ => full64(&mut r),
        };
        if seed % 8 == 7 {
            put32(c, CFG_UNWIND, 0);
        }
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = which;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    pair_v0!(
        old_raise_difficulty,
        new_raise_difficulty,
        ssx3_ee::s01::f_00147d20__generated,
        a_benewplayerint_raise_difficulty
    );

    #[test]
    fn benewplayerint_raise_difficulty_boundary() {
        fakes::boundary(
            old_raise_difficulty,
            new_raise_difficulty,
            96,
            &|c, seed| {
                let _ = difficulty_fixture(c, seed, 0x0014_7d20);
            },
        );
    }

    pair_v0!(
        old_lower_difficulty,
        new_lower_difficulty,
        ssx3_ee::s01::f_00147e18__generated,
        a_benewplayerint_lower_difficulty
    );

    #[test]
    fn benewplayerint_lower_difficulty_boundary() {
        fakes::boundary(
            old_lower_difficulty,
            new_lower_difficulty,
            96,
            &|c, seed| {
                let _ = difficulty_fixture(c, seed, 0x0014_7e18);
            },
        );
    }

    // --- BECharInt_Commit / Reset. -------------------------------------------------------------
    // Leaf functions (no calls; boundary_mapped with the kernel map). Branches: the ten-row
    // loop back edge and final exit, three 7-byte row copies per iteration with unaligned
    // destinations (swl/swr preserving adjacent bytes), and the final third-pointer v0.
    // Not reached: the back-edge event delivery (events are off in the test machine).

    pair_v0!(
        old_commit,
        new_commit,
        ssx3_ee::s01::f_00147fd8__generated,
        a_be_char_int_commit
    );

    #[test]
    fn be_char_int_commit_boundary() {
        fakes::boundary_mapped(
            old_commit,
            new_commit,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_7fd8);
                seed_stat_copies(c, &mut r);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_v0!(
        old_reset,
        new_reset,
        ssx3_ee::s01::f_00148098__generated,
        a_be_char_int_reset
    );

    #[test]
    fn be_char_int_reset_boundary() {
        fakes::boundary_mapped(
            old_reset,
            new_reset,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_8098);
                seed_stat_copies(c, &mut r);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BECharInt_SetAttrib0..6. --------------------------------------------------------------
    // Branches: the two calls (profile then character, whole 64-bit rider lane; unwind at either),
    // signed character values wrapping in the row arithmetic, and the byte store at offset
    // 0..6 of the row. The v0 leftovers differ (attribute 0 leaves the table base; 1..6 the row
    // base).

    fn set_attrib_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        seed_stat_table(c, &mut r);
        let profile = ((seed / 2) % 3) as u32;
        let character = match (seed / 4) % 5 {
            0 => 0u32,
            1 => 1,
            2 => 4,
            3 => 0xffff_ffff,
            _ => (r.next_u32() % 10) as u32,
        };
        put_cfg64(c, CFG_PROFILE, high_bits(&mut r, seed) | profile as u64);
        put_cfg64(
            c,
            CFG_CHARACTER,
            high_bits(&mut r, seed + 1) | character as u64,
        );
        if seed % 8 == 7 {
            put32(c, CFG_UNWIND, ((seed / 8) % 2) as u32);
        }
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    macro_rules! set_attrib_test {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $boundary:ident, $entry:expr) => {
            pair_v0!($old, $new, $oldf, $adm);

            #[test]
            fn $boundary() {
                fakes::boundary($old, $new, 32, &|c, seed| {
                    let _ = set_attrib_fixture(c, seed, $entry);
                });
            }
        };
    }

    set_attrib_test!(
        old_set_attrib0,
        new_set_attrib0,
        ssx3_ee::s01::f_001483a0__generated,
        a_be_char_int_set_attrib0,
        be_char_int_set_attrib0_boundary,
        0x0014_83a0
    );
    set_attrib_test!(
        old_set_attrib1,
        new_set_attrib1,
        ssx3_ee::s01::f_00148470__generated,
        a_be_char_int_set_attrib1,
        be_char_int_set_attrib1_boundary,
        0x0014_8470
    );
    set_attrib_test!(
        old_set_attrib2,
        new_set_attrib2,
        ssx3_ee::s01::f_00148540__generated,
        a_be_char_int_set_attrib2,
        be_char_int_set_attrib2_boundary,
        0x0014_8540
    );
    set_attrib_test!(
        old_set_attrib3,
        new_set_attrib3,
        ssx3_ee::s01::f_00148610__generated,
        a_be_char_int_set_attrib3,
        be_char_int_set_attrib3_boundary,
        0x0014_8610
    );
    set_attrib_test!(
        old_set_attrib4,
        new_set_attrib4,
        ssx3_ee::s01::f_001486e0__generated,
        a_be_char_int_set_attrib4,
        be_char_int_set_attrib4_boundary,
        0x0014_86e0
    );
    set_attrib_test!(
        old_set_attrib5,
        new_set_attrib5,
        ssx3_ee::s01::f_001487b0__generated,
        a_be_char_int_set_attrib5,
        be_char_int_set_attrib5_boundary,
        0x0014_87b0
    );
    set_attrib_test!(
        old_set_attrib6,
        new_set_attrib6,
        ssx3_ee::s01::f_00148880__generated,
        a_be_char_int_set_attrib6,
        be_char_int_set_attrib6_boundary,
        0x0014_8880
    );

    // --- BECharInt_SetAllAttribs. --------------------------------------------------------------
    // Branches: the seven sequential setter calls with whole 64-bit self/rider lanes and
    // sign-extended value*5, and unwind at each of the seven call positions. The old body leaves
    // the final setter's whole v0; the fakes answer a target-dependent word.

    pair_v0!(
        old_set_all,
        new_set_all,
        ssx3_ee::s01::f_00148aa8__generated,
        a_be_char_int_set_all_attribs
    );

    #[test]
    fn be_char_int_set_all_attribs_boundary() {
        fakes::boundary(old_set_all, new_set_all, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_8aa8);
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, ((seed / 8) % 7) as u32);
            }
            let this: u64 = match seed % 6 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            let rider: u64 = match (seed / 2) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            let value: u64 = match (seed / 4) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x7fff_ffff,
                _ => full64(&mut r),
            };
            c.g[A0][0] = this;
            c.g[A1][0] = rider;
            c.g[A2][0] = value;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BECharInt_GetAttrib0..6ByChar. --------------------------------------------------------
    // Leaf accessors (no calls; boundary_mapped with the kernel map). Branchless: profile and
    // character row arithmetic with high halves in a1/a2 ignored, signed byte load at offset
    // 0..6 returned sign-extended (0, 1, 0x7f, 0x80, 0xff, random bytes).

    fn get_attrib_fixture(c: &mut Cpu, seed: u32, entry: u32, index: u32) {
        let mut r = prepare(c, seed, entry);
        seed_stat_table(c, &mut r);
        let profile = ((seed / 2) % 3) as u32;
        let character = ((seed / 6) % 10) as u32;
        let row = STAT_TABLE
            .wrapping_add(profile.wrapping_mul(STAT_PROFILE_STRIDE))
            .wrapping_add(character.wrapping_mul(STAT_ENTRY_STRIDE));
        let byte = match (seed / 3) % 6 {
            0 => 0u8,
            1 => 1,
            2 => 0x7f,
            3 => 0x80,
            4 => 0xff,
            _ => r.next_u32() as u8,
        };
        c.bus.write8(row.wrapping_add(index), byte);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = high_bits(&mut r, seed) | profile as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 2) | character as u64;
        c.g[A3][0] = full64(&mut r);
    }

    macro_rules! get_attrib_test {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $boundary:ident, $entry:expr, $index:expr) => {
            pair_v0!($old, $new, $oldf, $adm);

            #[test]
            fn $boundary() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    32,
                    &|c, seed| get_attrib_fixture(c, seed, $entry, $index),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    get_attrib_test!(
        old_get_attrib0,
        new_get_attrib0,
        ssx3_ee::s01::f_00148b78__generated,
        a_be_char_int_get_attrib0_by_char,
        be_char_int_get_attrib0_by_char_boundary,
        0x0014_8b78,
        0
    );
    get_attrib_test!(
        old_get_attrib1,
        new_get_attrib1,
        ssx3_ee::s01::f_00148bc8__generated,
        a_be_char_int_get_attrib1_by_char,
        be_char_int_get_attrib1_by_char_boundary,
        0x0014_8bc8,
        1
    );
    get_attrib_test!(
        old_get_attrib2,
        new_get_attrib2,
        ssx3_ee::s01::f_00148c18__generated,
        a_be_char_int_get_attrib2_by_char,
        be_char_int_get_attrib2_by_char_boundary,
        0x0014_8c18,
        2
    );
    get_attrib_test!(
        old_get_attrib3,
        new_get_attrib3,
        ssx3_ee::s01::f_00148c68__generated,
        a_be_char_int_get_attrib3_by_char,
        be_char_int_get_attrib3_by_char_boundary,
        0x0014_8c68,
        3
    );
    get_attrib_test!(
        old_get_attrib4,
        new_get_attrib4,
        ssx3_ee::s01::f_00148cb8__generated,
        a_be_char_int_get_attrib4_by_char,
        be_char_int_get_attrib4_by_char_boundary,
        0x0014_8cb8,
        4
    );
    get_attrib_test!(
        old_get_attrib5,
        new_get_attrib5,
        ssx3_ee::s01::f_00148d08__generated,
        a_be_char_int_get_attrib5_by_char,
        be_char_int_get_attrib5_by_char_boundary,
        0x0014_8d08,
        5
    );
    get_attrib_test!(
        old_get_attrib6,
        new_get_attrib6,
        ssx3_ee::s01::f_00148d58__generated,
        a_be_char_int_get_attrib6_by_char,
        be_char_int_get_attrib6_by_char_boundary,
        0x0014_8d58,
        6
    );

    // --- BENewPlayerInt_DestroyInstance / BECharInt_DestroyInstance. --------------------------
    // Branches: the `operator delete` call with the whole sign-extended singleton word and its
    // unwind return; loading and clearing the two different gp-relative slots; a fake that
    // changes gp during the call so the post-call clear must re-read gp.

    fn destroy_fixture(c: &mut Cpu, seed: u32, entry: u32, gp_offset: u32) {
        let mut r = prepare(c, seed, entry);
        let v = match seed % 5 {
            0 => 0,
            1 => DATA + 0x10_0000,
            2 => 0x8000_1000,
            3 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        put32(c, GAME_GP.wrapping_sub(gp_offset), v);
        put_cfg64(c, CFG_DELETE_V0, full64(&mut r));
        if seed % 6 == 5 {
            let new_gp = GAME_GP.wrapping_add(0x100);
            put32(c, CFG_MUTATE_GP, new_gp);
            put32(c, new_gp.wrapping_sub(gp_offset), r.next_u32());
        }
        if seed % 8 == 7 {
            put32(c, CFG_UNWIND, 0);
        }
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    pair_v0!(
        old_new_player_destroy,
        new_new_player_destroy,
        ssx3_ee::s01::f_0015bc88__generated,
        a_be_new_player_int_destroy_instance
    );

    #[test]
    fn be_new_player_int_destroy_instance_boundary() {
        fakes::boundary(
            old_new_player_destroy,
            new_new_player_destroy,
            32,
            &|c, seed| destroy_fixture(c, seed, 0x0015_bc88, 0x1f30),
        );
    }

    pair_v0!(
        old_char_destroy,
        new_char_destroy,
        ssx3_ee::s01::f_0015c678__generated,
        a_be_char_int_destroy_instance
    );

    #[test]
    fn be_char_int_destroy_instance_boundary() {
        fakes::boundary(old_char_destroy, new_char_destroy, 32, &|c, seed| {
            destroy_fixture(c, seed, 0x0015_c678, 0x1f2c)
        });
    }

    // --- BENewPlayerInt_IsSharingCharRecord. ---------------------------------------------------
    // Branches: the slot lookup call (whole 64-bit incoming a0 lane, unwind), the flags word
    // read at +0x10 and bit 2 extraction (clear, set, high-bit and random flag words).

    pair_v0!(
        old_is_sharing,
        new_is_sharing,
        ssx3_ee::s01::f_001477e8__generated,
        a_be_new_player_int_is_sharing_char_record
    );

    #[test]
    fn be_new_player_int_is_sharing_char_record_boundary() {
        fakes::boundary(old_is_sharing, new_is_sharing, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_77e8);
            let slot = ((seed / 2) % 4) as u32;
            put_cfg64(c, CFG_SLOT, high_bits(&mut r, seed) | slot as u64);
            fill(c, &mut r, PLAYER_TABLE, (4 * PLAYER_STRIDE) / 4);
            let base = PLAYER_TABLE.wrapping_add(slot.wrapping_mul(PLAYER_STRIDE));
            let flags = match (seed / 4) % 6 {
                0 => 0,
                1 => 1,
                2 => 4,
                3 => 0xffff_ffff,
                4 => 0x8000_0004,
                _ => r.next_u32(),
            };
            put32(c, base.wrapping_add(PLAYER_FLAGS), flags);
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BECharInt_GetOverallRating. -----------------------------------------------------------
    // Branches: the seven getter calls in order with whole 64-bit self/rider lanes, unwind at
    // each of the seven positions, signed truncating /5 divisions (including negative
    // numerators), the wrapping 32-bit sum, the signed /7 mean, and the mean > 0 / <= 0 return
    // select (positive mean, zero, negative, overflow, small sums).

    pair_v0!(
        old_overall_rating,
        new_overall_rating,
        ssx3_ee::s01::f_00148950__generated,
        a_be_char_int_get_overall_rating
    );

    #[test]
    fn be_char_int_get_overall_rating_boundary() {
        fakes::boundary(old_overall_rating, new_overall_rating, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_8950);
            if seed % 16 == 15 {
                put32(c, CFG_UNWIND, ((seed / 16) % 7) as u32);
            }
            let scenario = seed % 10;
            for k in 0..7u32 {
                let v: i32 = match scenario {
                    0 => 10 + k as i32 * 5,
                    1 => 0,
                    2 => -1 - k as i32,
                    3 => [7, -4, 9, -6, 5, -3, 8][k as usize],
                    4 => [i32::MAX, i32::MIN, 1_234_567, -7_654_321, 9, -9, 10][k as usize],
                    5 => [50, -10, 20, -30, 40, -5, 5][k as usize],
                    6 => [-50, -10, -20, -30, -40, -5, -5][k as usize],
                    7 => [
                        100_000_000,
                        100_000_000,
                        100_000_000,
                        100_000_000,
                        100_000_000,
                        100_000_000,
                        100_000_000,
                    ][k as usize],
                    8 => r.next_u32() as i32,
                    _ => full64(&mut r) as i32,
                };
                put32(c, CFG_ATTRIBS + 4 * k, v as u32);
            }
            let this: u64 = match seed % 5 {
                0 => 0,
                1 => 0x0000_0002_0000_0000,
                _ => full64(&mut r),
            };
            let rider: u64 = match (seed / 5) % 4 {
                0 => 0,
                1 => 5,
                2 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r),
            };
            c.g[A0][0] = this;
            c.g[A1][0] = rider;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
