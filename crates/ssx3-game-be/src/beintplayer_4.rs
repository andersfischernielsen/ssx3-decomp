//! `beintplayer_4` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintplayer-4`): the character-record getters/setters, the
//! rider-state/peak flag accessors, the display-name resolver and the saved
//! attribute lookup from `src/be/beintplayer.cpp`.
//!
//! The profile library (`0x4a6ca8`, per-profile `0x9b50`, per-character `0xf88`),
//! the temporary player entries (`0x534fe0`, `0x1c` bytes, character id at
//! `+0x11`), the character data table (`0x5308d8`, 15-byte records), the
//! network-name globals and the language word stay in guest RAM at their real
//! addresses through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included, so the call logs match the generated
//! bodies'). Whole incoming argument lanes the old bodies forward unchanged
//! (`index`, `profile`, `rider`, the character data destination) are passed on
//! whole; branches that compare whole 64-bit lanes (`flag`, `kind`, `stat` and
//! the `idx < 2` signed test in the display-name lookup) are kept 64-bit.
//! Unaligned 15-byte record copies reproduce the old `ldl`/`ldr`, `lwl`/`lwr`,
//! `sdl`/`sdr` and `swl`/`swr` grouping and order, including the read of the
//! final byte after the stores.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and the
//! old dispatcher/table read in `BECharInt_GetSavedAttrib` (the typed switch is
//! direct; its fixture loads the real table for the old body). Live `v0` the
//! old bodies leave (`SetDifficulty` leaves `0x4a6ca8`, `SetRiderStateFlag`
//! leaves the new 64-bit flag word, the getters leave their loaded result) is
//! returned by the typed bodies and placed in `v0` by the adapters. Kernel
//! services: none.

use crate::call::Unwound;
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `BE_GetRiderProfile(index)` (0x14a0e0).
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
/// `BENewPlayerInt_GetSlot(index)` (0x147798).
const BENEW_PLAYER_INT_GET_SLOT: u32 = 0x0014_7798;
/// `BE_GetRiderCharacter(rider)` (0x14a080).
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
/// `BELibrary_GetInstance()` / `cBE_getBE` (0x14dc80).
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(owner, kind)` (0x14dd58).
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
/// `sprintf(out, format, ...)` (0x417828).
const SPRINTF: u32 = 0x0041_7828;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// The profile library (`D_004A6CA8`): profile stride `0x9b50`, character stride `0xf88`.
const PROFILE_LIB: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHAR_STRIDE: u32 = 0xf88;
/// The per-character pair words (`sBEProfileChar.pairs[].a` / `.b`).
const PROFILE_PAIR_A: u32 = 0xba0;
const PROFILE_PAIR_B: u32 = 0xba4;
/// The difficulty / counter halfwords of a character record.
const PROFILE_DIFFICULTY_A: u32 = 0x280;
const PROFILE_DIFFICULTY_A_COUNTER: u32 = 0x282;
const PROFILE_DIFFICULTY_B: u32 = 0x284;
const PROFILE_DIFFICULTY_B_COUNTER: u32 = 0x286;
/// The 64-bit rider/peak flag word of a profile-library entry.
const PROFILE_WORD278: u32 = 0x278;
/// The first saved-attribute byte (`stat` 0..6 selects `+0xbdf..+0xbe5`).
const PROFILE_SAVED_ATTRIB: u32 = 0xbdf;

/// `cBENewPlayerInterface_tempPlayers` (`0x534fe0`): `0x1c`-byte entries, character at `+0x11`.
const TEMP_PLAYERS: u32 = 0x0053_4fe0;
const TEMP_PLAYER_STRIDE: u32 = 0x1c;
const TEMP_PLAYER_CHAR: u32 = 0x11;
/// `cBELibrary_statDefault_00148328` table (`0x5308d8`): 15 bytes per character id.
const CHAR_DATA_BASE: u32 = 0x0053_08d8;
const CHAR_DATA_STRIDE: u32 = 15;

/// `D_00534B30`: the network-name block (`+8` host flag; names at `+0x488` / `+0x498`).
const NET_GLOBAL: u32 = 0x0053_4b30;
const NET_HOST: u32 = 0x8;
const NET_NAME_0: u32 = 0x488;
const NET_NAME_1: u32 = 0x498;
/// `D_00535610`: the language word; the language id is bits 22..24.
const LANGUAGE_GLOBAL: u32 = 0x0053_5610;
/// `gp - 0x848`: the running game's `SSXApp` pointer; its `+0x78` is the interface owner.
const GAME_WORLD_GP: u32 = 0x848;
const GAME_WORLD_INTERFACE: u32 = 0x78;
/// The "PLAYER n" name format strings (`D_0045A228` .. `D_0045A258`).
const NAME_FORMAT_EN: u32 = 0x0045_a228;
const NAME_FORMAT_FR: u32 = 0x0045_a238;
const NAME_FORMAT_DE: u32 = 0x0045_a248;
const NAME_FORMAT_ES: u32 = 0x0045_a258;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The 4 bytes at unaligned `a` (the old `lwl a+3` / `lwr a` pair).
#[inline]
fn load32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let k = (a & 3) * 8;
    let aligned = a & !3;
    let lo = c.bus.read32(aligned);
    if k == 0 {
        lo
    } else {
        let hi = c.bus.read32(aligned.wrapping_add(4));
        (lo >> k) | (hi << (32 - k))
    }
}

/// Store the 4 bytes at unaligned `a` (the old `swl a+3` / `swr a` pair), preserving the
/// bytes outside the range in both touched aligned words.
#[inline]
fn store32_unaligned(c: &mut Cpu, a: u32, v: u32) {
    let k = (a & 3) * 8;
    let aligned = a & !3;
    if k == 0 {
        c.bus.write32(aligned, v);
    } else {
        let lo = c.bus.read32(aligned);
        let hi = c.bus.read32(aligned.wrapping_add(4));
        let mask = (1u32 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (32 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write32(aligned.wrapping_add(4), new_hi);
        c.bus.write32(aligned, new_lo);
    }
}

/// `bne_shifted_bit`: `((word << shift) >> 32) & 1`, the old peak-flag extraction.
#[inline]
fn shifted_bit(word: u64, shift: u32) -> u64 {
    (((word << shift) as i64) >> 32) as u64 & 1
}

/// The profile-library record address of `(profile, character)` (low 32-bit arithmetic).
#[inline]
fn profile_record(profile: u32, character: u32) -> u32 {
    PROFILE_LIB
        .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHAR_STRIDE))
}

/// The temporary-player entry address for `slot` (low 32-bit arithmetic).
#[inline]
fn temp_player(slot: u32) -> u32 {
    TEMP_PLAYERS.wrapping_add(slot.wrapping_mul(TEMP_PLAYER_STRIDE))
}

// --- BENewPlayerInt_GetCharPairA / GetCharPairB (0x147b20 / 0x147bb0). -------------------------

/// Shared body of the pair getters: the profile and slot calls on `index`
/// (whole 64-bit lane), the character byte at `tempPlayers[slot].mCharID`,
/// and the pair word at `offset` of the rider's profile/character record.
fn char_pair_get(c: &mut Cpu, index_full: u64, pair: u64, offset: u32) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [index_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let slot = call_full(
        c,
        BENEW_PLAYER_INT_GET_SLOT,
        [index_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    let character = c.lb(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR)) as u32;
    let addr = profile_record(profile, character)
        .wrapping_add((pair as u32).wrapping_shl(3))
        .wrapping_add(offset);
    Ok(c.lw(addr))
}

/// `int BENewPlayerInt_GetCharPairA(self, index, pair)` (0x147b20): the pair-A word of the
/// rider's character record.
pub fn be_new_player_int_get_char_pair_a(c: &mut Cpu, index_full: u64, pair: u64) -> R<u64> {
    char_pair_get(c, index_full, pair, PROFILE_PAIR_A)
}

/// `int BENewPlayerInt_GetCharPairB(self, index, pair)` (0x147bb0): the pair-B word of the
/// rider's character record.
pub fn be_new_player_int_get_char_pair_b(c: &mut Cpu, index_full: u64, pair: u64) -> R<u64> {
    char_pair_get(c, index_full, pair, PROFILE_PAIR_B)
}

// --- BENewPlayerInt_SetDifficulty (0x147c40). --------------------------------------------------

/// `void BENewPlayerInt_SetDifficulty(self, value, flag)` (0x147c40): ask for the
/// first player's character (`BE_GetRiderCharacter(0)`) and store `value` in
/// `+0x280` (`flag != 0`, compared whole 64-bit) or `+0x284` (`flag == 0`),
/// zeroing the following halfword. Returns the live `v0` (`0x4a6ca8`).
pub fn be_new_player_int_set_difficulty(c: &mut Cpu, value_full: u64, flag_full: u64) -> R<u64> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let record = profile_record(0, character);
    let (value_offset, zero_offset) = if flag_full == 0 {
        (PROFILE_DIFFICULTY_B, PROFILE_DIFFICULTY_B_COUNTER)
    } else {
        (PROFILE_DIFFICULTY_A, PROFILE_DIFFICULTY_A_COUNTER)
    };
    c.sh(record.wrapping_add(value_offset), value_full);
    c.sh(record.wrapping_add(zero_offset), 0);
    Ok(sx(PROFILE_LIB))
}

// --- BENewPlayerInt_GetDifficultyCounter (0x147f10). -------------------------------------------

/// `int BENewPlayerInt_GetDifficultyCounter(self, kind)` (0x147f10): the halfword
/// counter at `+0x282` of the first player's character record for a non-zero
/// `kind` (whole 64-bit), at `+0x286` otherwise; sign-extended.
pub fn be_new_player_int_get_difficulty_counter(c: &mut Cpu, kind_full: u64) -> R<u64> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let record = profile_record(0, character);
    let offset = if kind_full != 0 {
        PROFILE_DIFFICULTY_A_COUNTER
    } else {
        PROFILE_DIFFICULTY_B_COUNTER
    };
    Ok(c.lh(record.wrapping_add(offset)))
}

// --- BECharInt_GetCharData (0x148328). ---------------------------------------------------------

/// `void* BECharInt_GetCharData(dst, iface/*unused*/, rider)` (0x148328): copy the
/// 15-byte record at `0x5308d8 + 15 * character` (from `BE_GetRiderCharacter(rider)`)
/// to `dst` in the old unaligned grouping, returning the whole 64-bit `dst`.
pub fn be_char_int_get_char_data(c: &mut Cpu, dst_full: u64, rider_full: u64) -> R<u64> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let src = CHAR_DATA_BASE.wrapping_add(character.wrapping_mul(CHAR_DATA_STRIDE));
    let dst = dst_full as u32;
    let q = Addr(src).read_u64_unaligned(c);
    let w = load32_unaligned(c, src.wrapping_add(8));
    let b12 = c.lb(src.wrapping_add(0xc));
    let b13 = c.lb(src.wrapping_add(0xd));
    Addr(dst).write_u64_unaligned(c, q);
    store32_unaligned(c, dst.wrapping_add(8), w);
    c.sb(dst.wrapping_add(0xc), b12);
    c.sb(dst.wrapping_add(0xd), b13);
    let b14 = c.lb(src.wrapping_add(0xe));
    c.sb(dst.wrapping_add(0xe), b14);
    Ok(dst_full)
}

// --- BENewPlayerInt_SetRiderStateFlag (0x146070). ----------------------------------------------

/// `void BENewPlayerInt_SetRiderStateFlag(self, index, kind, value)` (0x146070):
/// set or clear bit 12 (`kind == 1`, whole 64-bit) or bit 13 (other kinds) of
/// the 64-bit word at `+0x278` of the rider's profile/character record to
/// `value & 1`. Returns the new word the old body leaves in `v0`.
pub fn bne_player_int_set_rider_state_flag(
    c: &mut Cpu,
    index_full: u64,
    kind_full: u64,
    value_full: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [index_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let slot = call_full(
        c,
        BENEW_PLAYER_INT_GET_SLOT,
        [index_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    let character = c.lb(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR)) as u32;
    let entry = profile_record(profile, character);
    let (mask, bit) = if kind_full == 1 {
        (0xffff_ffff_ffff_efff_u64, 12)
    } else {
        (0xffff_ffff_ffff_dfff_u64, 13)
    };
    let word = c.ld(entry.wrapping_add(PROFILE_WORD278));
    let new_word = (word & mask) | ((value_full & 1) << bit);
    c.sd(entry.wrapping_add(PROFILE_WORD278), new_word);
    Ok(new_word)
}

// --- BENewPlayerInt_GetPeakFlag (0x146150). ----------------------------------------------------

/// `bool BENewPlayerInt_GetPeakFlag(self, index, kind, flag)` (0x146150): with
/// `flag` whole 64-bit non-zero, the rival time-challenge bit of peak `kind`
/// (bits 3..5 of the 64-bit word at `+0x278` for kinds 0..2); otherwise the
/// rival points-challenge bit (bit 0 via `lw` for kind 0, bits 1..2 for kinds
/// 1..2). Other kinds or non-canonical kind words read as 0.
pub fn bne_player_int_get_peak_flag(
    c: &mut Cpu,
    index_full: u64,
    kind_full: u64,
    flag_full: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [index_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let slot = call_full(
        c,
        BENEW_PLAYER_INT_GET_SLOT,
        [index_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    let character = c.lb(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR)) as u32;
    let word = profile_record(profile, character).wrapping_add(PROFILE_WORD278);
    if flag_full != 0 {
        if kind_full == 0 {
            Ok(shifted_bit(c.ld(word), 29))
        } else if kind_full == 1 {
            Ok(shifted_bit(c.ld(word), 28))
        } else if kind_full == 2 {
            Ok(shifted_bit(c.ld(word), 27))
        } else {
            Ok(0)
        }
    } else if kind_full == 0 {
        Ok(c.lw(word) & 1)
    } else if kind_full == 1 {
        Ok(shifted_bit(c.ld(word), 31))
    } else if kind_full == 2 {
        Ok(shifted_bit(c.ld(word), 30))
    } else {
        Ok(0)
    }
}

// --- BENewPlayerInt_GetDisplayName (0x146f88). ------------------------------------------------

/// `char* BENewPlayerInt_GetDisplayName(self, idx)` (0x146f88): with a network
/// game running and `idx < 2` signed 64-bit, one of the two network names
/// (swapped when not host); otherwise the temporary player entry's user name,
/// filled with "PLAYER n" in the current language when empty. Always returns
/// the final temporary-player entry pointer the last `BENewPlayerInt_GetSlot`
/// selects (or the network name pointer), sign-extended from 32 bits.
pub fn be_new_player_int_get_display_name(c: &mut Cpu, index_full: u64) -> R<u64> {
    let world = c.lw((c.g[GP][0] as u32).wrapping_sub(GAME_WORLD_GP));
    let owner = c.lw((world as u32).wrapping_add(GAME_WORLD_INTERFACE));
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [owner, 7, 0, 0, 0, 0, 0, 0])?;

    let net = c.lw(NET_GLOBAL);
    if net != 0 && (index_full as i64) < 2 {
        let host = c.lw(NET_GLOBAL.wrapping_add(NET_HOST));
        let offset = if host != 0 {
            if index_full != 0 {
                NET_NAME_1
            } else {
                NET_NAME_0
            }
        } else if index_full != 0 {
            NET_NAME_0
        } else {
            NET_NAME_1
        };
        return Ok(sx(NET_GLOBAL.wrapping_add(offset)));
    }

    let slot = call_full(
        c,
        BENEW_PLAYER_INT_GET_SLOT,
        [index_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    let player = temp_player(slot);
    if c.lb(player) != 0 {
        let final_slot = call_full(
            c,
            BENEW_PLAYER_INT_GET_SLOT,
            [index_full, 0, 0, 0, 0, 0, 0, 0],
        )? as u32;
        return Ok(sx(temp_player(final_slot)));
    }

    let instance = call_full(c, BELIBRARY_GET_INSTANCE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [instance, 4, 0, 0, 0, 0, 0, 0])?;
    let lang = ((c.lw(LANGUAGE_GLOBAL) as u32) >> 22) & 7;
    if lang < 4 {
        let format_slot = call_full(
            c,
            BENEW_PLAYER_INT_GET_SLOT,
            [index_full, 0, 0, 0, 0, 0, 0, 0],
        )? as u32;
        let name = sx(temp_player(format_slot));
        let format = match lang {
            0 => NAME_FORMAT_EN,
            1 => NAME_FORMAT_FR,
            2 => NAME_FORMAT_DE,
            _ => NAME_FORMAT_ES,
        };
        let arg = sx((index_full as u32).wrapping_add(1));
        let _ = call_full(c, SPRINTF, [name, sx(format), arg, 0, 0, 0, 0, 0])?;
    }

    let final_slot = call_full(
        c,
        BENEW_PLAYER_INT_GET_SLOT,
        [index_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    Ok(sx(temp_player(final_slot)))
}

// --- BECharInt_GetSavedAttrib (0x148158). ------------------------------------------------------

/// `int BECharInt_GetSavedAttrib(self, profile, stat)` (0x148158): `stat` is
/// compared unsigned 64-bit against 7; for 0..6, the signed byte at
/// `+0xbdf + stat` of the profile's character record (from
/// `BE_GetRiderCharacter(profile)`), otherwise -1.
pub fn be_char_int_get_saved_attrib(c: &mut Cpu, profile_full: u64, stat_full: u64) -> R<u64> {
    let character = call_full(
        c,
        BE_GET_RIDER_CHARACTER,
        [profile_full, 0, 0, 0, 0, 0, 0, 0],
    )? as u32;
    if stat_full >= 7 {
        return Ok(u64::MAX);
    }
    let record = profile_record(profile_full as u32, character);
    Ok(c.lb(record.wrapping_add(PROFILE_SAVED_ATTRIB + stat_full as u32)))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_new_player_int_get_char_pair_a(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_char_pair_a)
}

fn e_be_new_player_int_get_char_pair_a(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_player_int_get_char_pair_a(
        c,
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_new_player_int_get_char_pair_b(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_char_pair_b)
}

fn e_be_new_player_int_get_char_pair_b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_player_int_get_char_pair_b(
        c,
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_new_player_int_set_difficulty(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_set_difficulty)
}

fn e_be_new_player_int_set_difficulty(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_player_int_set_difficulty(
        c,
        a.d(1),
        a.d(2),
    )?))
}

fn a_be_new_player_int_get_difficulty_counter(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_difficulty_counter)
}

fn e_be_new_player_int_get_difficulty_counter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_player_int_get_difficulty_counter(
        c,
        a.d(1),
    )?))
}

fn a_be_char_int_get_char_data(c: &mut Cpu) {
    adapt(c, e_be_char_int_get_char_data)
}

fn e_be_char_int_get_char_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_char_int_get_char_data(c, a.d(0), a.d(2))?))
}

fn a_bne_player_int_set_rider_state_flag(c: &mut Cpu) {
    adapt(c, e_bne_player_int_set_rider_state_flag)
}

fn e_bne_player_int_set_rider_state_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bne_player_int_set_rider_state_flag(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_bne_player_int_get_peak_flag(c: &mut Cpu) {
    adapt(c, e_bne_player_int_get_peak_flag)
}

fn e_bne_player_int_get_peak_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bne_player_int_get_peak_flag(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_be_new_player_int_get_display_name(c: &mut Cpu) {
    adapt(c, e_be_new_player_int_get_display_name)
}

fn e_be_new_player_int_get_display_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_player_int_get_display_name(c, a.d(1))?))
}

fn a_be_char_int_get_saved_attrib(c: &mut Cpu) {
    adapt(c, e_be_char_int_get_saved_attrib)
}

fn e_be_char_int_get_saved_attrib(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_char_int_get_saved_attrib(c, a.d(1), a.d(2))?))
}

/// The replacements of this unit: (address, adapter, name).
/// BENewPlayerInt_GetPeakFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bne_player_int_get_peak_flag(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00146150;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bne_player_int_get_peak_flag)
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
        let r = bne_player_int_get_peak_flag(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_7b20,
        a_be_new_player_int_get_char_pair_a,
        "BENewPlayerInt_GetCharPairA",
    ),
    (
        0x0014_7bb0,
        a_be_new_player_int_get_char_pair_b,
        "BENewPlayerInt_GetCharPairB",
    ),
    (
        0x0014_7c40,
        a_be_new_player_int_set_difficulty,
        "BENewPlayerInt_SetDifficulty",
    ),
    (
        0x0014_7f10,
        a_be_new_player_int_get_difficulty_counter,
        "BENewPlayerInt_GetDifficultyCounter",
    ),
    (
        0x0014_8328,
        a_be_char_int_get_char_data,
        "BECharInt_GetCharData",
    ),
    (
        0x0014_6070,
        a_bne_player_int_set_rider_state_flag,
        "BENewPlayerInt_SetRiderStateFlag",
    ),
    (
        0x0014_6150,
        a_bne_player_int_get_peak_flag,
        "BENewPlayerInt_GetPeakFlag",
    ),
    (
        0x0014_6f88,
        a_be_new_player_int_get_display_name,
        "BENewPlayerInt_GetDisplayName",
    ),
    (
        0x0014_8158,
        a_be_char_int_get_saved_attrib,
        "BECharInt_GetSavedAttrib",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintplayer_4`).
    const GATE: u32 = DATA + 0x3160;
    const MAGIC: u32 = 0x5e23_0017;

    // Private fixture range: DATA + 0xc8_0000 .. DATA + 0xcc_0000.
    const F: u32 = DATA + 0xc8_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_PROFILE: u32 = 0x00;
    const CFG_SLOT: u32 = 0x08;
    const CFG_CHAR: u32 = 0x10;
    const CFG_INSTANCE: u32 = 0x18;
    const CFG_CALLS: u32 = 0x20;
    const CFG_UNWIND: u32 = 0x24;
    const CFG_UNWIND_V0: u32 = 0x28;
    const CFG_IFACE: u32 = 0x30;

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

    fn step_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG + CFG_UNWIND) {
            c.g[V0][0] = c.bus.read64(CFG + CFG_UNWIND_V0);
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    if step_unwind($c) {
                        return;
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_rider_profile s01 OVERRIDE_0014A0E0 f_0014a0e0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_PROFILE);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_slot s01 OVERRIDE_00147798 f_00147798__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SLOT);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_rider_character s01 OVERRIDE_0014A080 f_0014a080__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CHAR);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_IFACE);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_INSTANCE);
            c.pc = c.g[RA][0] as u32;
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let out = c.g[A0][0] as u32;
            let arg = c.g[A2][0] as u32;
            c.bus.write8(out, b'P');
            c.bus.write8(out.wrapping_add(1), b'0' + (arg % 10) as u8);
            c.bus.write8(out.wrapping_add(2), 0);
            c.g[V0][0] = 2;
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG + CFG_UNWIND, u32::MAX);
        put64(c, CFG + CFG_UNWIND_V0, 0x1111_2222_3333_4444);
        arm(c);
        r
    }

    macro_rules! result_fns {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    result_fns!(new_char_pair_a, a_be_new_player_int_get_char_pair_a);
    result_fns!(new_char_pair_b, a_be_new_player_int_get_char_pair_b);
    result_fns!(new_set_difficulty, a_be_new_player_int_set_difficulty);
    result_fns!(
        new_get_difficulty_counter,
        a_be_new_player_int_get_difficulty_counter
    );
    result_fns!(new_get_char_data, a_be_char_int_get_char_data);
    result_fns!(
        new_set_rider_state_flag,
        a_bne_player_int_set_rider_state_flag
    );
    result_fns!(new_get_peak_flag, a_bne_player_int_get_peak_flag);
    result_fns!(new_get_display_name, a_be_new_player_int_get_display_name);
    result_fns!(new_get_saved_attrib, a_be_char_int_get_saved_attrib);

    // --- 1. BENewPlayerInt_GetCharPairA. -------------------------------------------------------
    // Branches reached: profile and slot calls normal; unwind at either call; profile result
    // with canonical and non-canonical high bits; character byte positive, negative and edge
    // values; pair 0..15; loaded word positive and negative. Not reached: none.
    #[test]
    fn be_new_player_int_get_char_pair_a_boundary() {
        const ENTRY: u32 = 0x0014_7b20;
        fakes::boundary(new_char_pair_a, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let index = high_bits(&mut r, seed) | ((seed % 4) as u64);
            let pair = (seed / 4) % 16;
            let profile = ((seed / 64) % 3) as u64
                | if seed % 5 == 0 {
                    high_bits(&mut r, seed.wrapping_add(1))
                } else {
                    0
                };
            let slot = (seed / 3) % 6;
            let chars = [0u8, 1, 2, 0x7f, 0x80, 0xff];
            let ch = chars[((seed / 7) % chars.len() as u32) as usize];
            put64(c, CFG + CFG_PROFILE, profile);
            put64(c, CFG + CFG_SLOT, slot as u64);
            c.bus
                .write8(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR), ch);
            let char_word = ch as i8 as i32 as u32;
            let addr = profile_record(profile as u32, char_word)
                .wrapping_add(pair << 3)
                .wrapping_add(PROFILE_PAIR_A);
            let word = if seed % 3 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32()
            };
            put32(c, addr, word);
            c.g[A1][0] = index;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | pair as u64;
            if seed % 37 == 36 {
                put32(c, CFG + CFG_UNWIND, ((seed / 37) % 2) as u32);
            }
        });
    }

    // --- 2. BENewPlayerInt_GetCharPairB. -------------------------------------------------------
    // Branches reached: same as pair A, with the pair-B word at +0xba4; profile/slot unwinds,
    // canonical/non-canonical profile result, positive/negative character byte, pair 0..15,
    // positive/negative result. Not reached: none.
    #[test]
    fn be_new_player_int_get_char_pair_b_boundary() {
        const ENTRY: u32 = 0x0014_7bb0;
        fakes::boundary(new_char_pair_b, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let index = high_bits(&mut r, seed) | ((seed % 4) as u64);
            let pair = (seed / 4) % 16;
            let profile = ((seed / 64) % 3) as u64
                | if seed % 5 == 0 {
                    high_bits(&mut r, seed.wrapping_add(1))
                } else {
                    0
                };
            let slot = (seed / 3) % 6;
            let chars = [0u8, 1, 2, 0x7f, 0x80, 0xff];
            let ch = chars[((seed / 7) % chars.len() as u32) as usize];
            put64(c, CFG + CFG_PROFILE, profile);
            put64(c, CFG + CFG_SLOT, slot as u64);
            c.bus
                .write8(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR), ch);
            let char_word = ch as i8 as i32 as u32;
            let addr = profile_record(profile as u32, char_word)
                .wrapping_add(pair << 3)
                .wrapping_add(PROFILE_PAIR_B);
            let word = if seed % 3 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32()
            };
            put32(c, addr, word);
            c.g[A1][0] = index;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | pair as u64;
            if seed % 37 == 36 {
                put32(c, CFG + CFG_UNWIND, ((seed / 37) % 2) as u32);
            }
        });
    }

    // --- 3. BENewPlayerInt_SetDifficulty. ------------------------------------------------------
    // Branches reached: `flag != 0` whole 64-bit (including a high-only word) storing +0x280 and
    // zeroing +0x282, and `flag == 0` storing +0x284 and zeroing +0x286; positive/negative
    // character id; unwind at the character call; live `v0` (0x4a6ca8). Not reached: none.
    #[test]
    fn be_new_player_int_set_difficulty_boundary() {
        const ENTRY: u32 = 0x0014_7c40;
        fakes::boundary(new_set_difficulty, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let value = full64(&mut r);
            let flag = match (seed / 3) % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => high_bits(&mut r, seed.wrapping_add(1)) | 1,
            };
            let chars = [0i8, 1, 2, 0x7f, -128, -1];
            let ch = chars[((seed / 5) % chars.len() as u32) as usize];
            let char_word = ch as i32 as u32;
            let record = profile_record(0, char_word);
            for k in 0..8u32 {
                c.bus
                    .write8(record.wrapping_add(0x280 + k), r.next_u32() as u8);
            }
            put64(c, CFG + CFG_CHAR, sx(char_word));
            c.g[A1][0] = value;
            c.g[A2][0] = flag;
            if seed % 29 == 28 {
                put32(c, CFG + CFG_UNWIND, 0);
            }
        });
    }

    // --- 4. BENewPlayerInt_GetDifficultyCounter. ----------------------------------------------
    // Branches reached: `kind != 0` whole 64-bit (including high-only) reading +0x282 and
    // `kind == 0` reading +0x286; positive/negative character id; sign-extended halfword result
    // (both signs); unwind at the character call. Not reached: none.
    #[test]
    fn be_new_player_int_get_difficulty_counter_boundary() {
        const ENTRY: u32 = 0x0014_7f10;
        fakes::boundary(new_get_difficulty_counter, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let kind = match (seed / 3) % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => high_bits(&mut r, seed.wrapping_add(1)) | 1,
            };
            let chars = [0i8, 1, 2, 0x7f, -128, -1];
            let ch = chars[((seed / 5) % chars.len() as u32) as usize];
            let char_word = ch as i32 as u32;
            let record = profile_record(0, char_word);
            put32(
                c,
                record.wrapping_add(PROFILE_DIFFICULTY_A_COUNTER),
                r.next_u32(),
            );
            put32(
                c,
                record.wrapping_add(PROFILE_DIFFICULTY_B_COUNTER),
                r.next_u32(),
            );
            put64(c, CFG + CFG_CHAR, sx(char_word));
            c.g[A1][0] = kind;
            if seed % 29 == 28 {
                put32(c, CFG + CFG_UNWIND, 0);
            }
        });
    }

    // --- 5. BECharInt_GetCharData. -------------------------------------------------------------
    // Branches reached: character ids 0..15 and negative ids (-1, -128); all eight source and
    // destination alignments (0..7, including unaligned `ldl`/`ldr`/`sdl`/`sdr` and
    // `lwl`/`lwr`/`swl`/`swr` tails); destination overlapping the source at +1 so the final
    // byte read observes the earlier store; non-canonical high word of `dst` returned whole;
    // unwind at the character call. Not reached: none.
    #[test]
    fn be_char_int_get_char_data_boundary() {
        const ENTRY: u32 = 0x0014_8328;
        fakes::boundary(new_get_char_data, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let char_mode = (seed / 3) % 18;
            let ch: i8 = match char_mode {
                0..=15 => char_mode as i8,
                16 => -1,
                _ => -128,
            };
            let char_word = ch as i32 as u32;
            let src = CHAR_DATA_BASE.wrapping_add(char_word.wrapping_mul(CHAR_DATA_STRIDE));
            for k in 0..0x28u32 {
                c.bus
                    .write8(src.wrapping_sub(8).wrapping_add(k), r.next_u32() as u8);
            }
            let dst = if seed % 16 == 15 {
                src.wrapping_add(1)
            } else {
                let base = F + 0x2000 + (seed % 8);
                for k in 0..0x28u32 {
                    c.bus
                        .write8(base.wrapping_sub(8).wrapping_add(k), r.next_u32() as u8);
                }
                base
            };
            let dst_full = high_bits(&mut r, seed.wrapping_add(1)) | dst as u64;
            let rider_full = high_bits(&mut r, seed.wrapping_add(2)) | ((seed / 2) as u64);
            put64(c, CFG + CFG_CHAR, sx(char_word));
            c.g[A0][0] = dst_full;
            c.g[A2][0] = rider_full;
            if seed % 37 == 36 {
                put32(c, CFG + CFG_UNWIND, 0);
            }
        });
    }

    // --- 6. BENewPlayerInt_SetRiderStateFlag. --------------------------------------------------
    // Branches reached: `kind == 1` (bit 12) and `kind != 1` (bit 13, including 0, 2 and
    // non-canonical high-word kinds); `value & 1` 0 and 1; positive/negative character byte;
    // profile result with canonical and non-canonical high bits; pre-existing word bits 0 and
    // 1; unwind at either call; live `v0` the new 64-bit word. Not reached: none.
    #[test]
    fn bne_player_int_set_rider_state_flag_boundary() {
        const ENTRY: u32 = 0x0014_6070;
        fakes::boundary(new_set_rider_state_flag, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let index = high_bits(&mut r, seed) | ((seed % 4) as u64);
            let kind = match (seed / 4) % 5 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 0x0000_0001_0000_0001,
                _ => 0xffff_ffff_0000_0001,
            };
            let value = full64(&mut r) | if seed % 3 == 0 { 1 } else { 0 };
            let profile = high_bits(&mut r, seed.wrapping_add(1)) | ((seed / 7) % 3) as u64;
            let slot = (seed / 3) % 6;
            let chars = [0i8, 1, 2, -1, -128, 0x7f];
            let ch = chars[((seed / 11) % chars.len() as u32) as usize];
            let char_word = ch as i32 as u32;
            put64(c, CFG + CFG_PROFILE, profile);
            put64(c, CFG + CFG_SLOT, slot as u64);
            c.bus
                .write8(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR), ch as u8);
            let word = profile_record(profile as u32, char_word).wrapping_add(PROFILE_WORD278);
            put64(c, word, full64(&mut r));
            c.g[A1][0] = index;
            c.g[A2][0] = kind;
            c.g[A3][0] = value;
            if seed % 37 == 36 {
                put32(c, CFG + CFG_UNWIND, ((seed / 37) % 2) as u32);
            }
        });
    }

    // --- 7. BENewPlayerInt_GetPeakFlag. --------------------------------------------------------
    // Branches reached: `flag != 0` whole 64-bit (zero, one, high-only and random) with kinds
    // 0, 1, 2 (bits 3, 4, 5 of `+0x278`) and other/non-canonical kinds; `flag == 0` with kinds 0
    // (`lw & 1`), 1 (bit 1), 2 (bit 2) and other kinds; both result 0 and 1; positive/negative
    // character byte; unwind at either call. Not reached: none.
    #[test]
    fn bne_player_int_get_peak_flag_boundary() {
        const ENTRY: u32 = 0x0014_6150;
        fakes::boundary(new_get_peak_flag, 384, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let index = high_bits(&mut r, seed) | ((seed % 4) as u64);
            let kind = match (seed / 4) % 5 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => 0x0000_0001_0000_0000,
            };
            let flag = match (seed / 24) % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            };
            let profile = high_bits(&mut r, seed.wrapping_add(1)) | ((seed / 7) % 3) as u64;
            let slot = (seed / 3) % 6;
            let chars = [0i8, 1, 2, -1, -128, 0x7f];
            let ch = chars[((seed / 11) % chars.len() as u32) as usize];
            let char_word = ch as i32 as u32;
            put64(c, CFG + CFG_PROFILE, profile);
            put64(c, CFG + CFG_SLOT, slot as u64);
            c.bus
                .write8(temp_player(slot).wrapping_add(TEMP_PLAYER_CHAR), ch as u8);
            let word = profile_record(profile as u32, char_word).wrapping_add(PROFILE_WORD278);
            let low = (((seed as u32) >> 2) & 0x3f) | (r.next_u32() & 0xffff_ffc0);
            let high = r.next_u32();
            put64(c, word, ((high as u64) << 32) | low as u64);
            c.g[A1][0] = index;
            c.g[A2][0] = kind;
            c.g[A3][0] = flag;
            if seed % 37 == 36 {
                put32(c, CFG + CFG_UNWIND, ((seed / 37) % 2) as u32);
            }
        });
    }

    // --- 8. BENewPlayerInt_GetDisplayName. -----------------------------------------------------
    // Branches reached: net flag zero/non-zero; `idx < 2` signed 64-bit true/false (idx 0,1,
    // 2,5, high-only, negative high words); host flag zero/non-zero with idx zero/non-zero
    // (all four network name offsets); non-network named and empty names; languages 0..7
    // (0..3 format calls and >=4 skip); final slot call; unwind at each of the seven call
    // sites. Not reached: none.
    #[test]
    fn be_new_player_int_get_display_name_boundary() {
        const ENTRY: u32 = 0x0014_6f88;
        fakes::boundary(new_get_display_name, 519, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let unwind_special = (512..519).contains(&seed);
            let idx_mode = if unwind_special { 2 } else { seed % 8 };
            let idx_full = match idx_mode {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => 0x0000_0001_0000_0000,
                5 => 0xffff_ffff_0000_0001,
                6 => 0xffff_ffff_0000_0000,
                _ => high_bits(&mut r, seed.wrapping_add(1)) | ((seed % 5) as u64),
            };
            let net = if unwind_special {
                0u32
            } else {
                ((seed / 8) % 2) as u32
            };
            let host = if unwind_special {
                0u32
            } else {
                ((seed / 16) % 2) as u32
            };
            let empty = if unwind_special {
                true
            } else {
                ((seed / 32) % 2) != 0
            };
            let lang = if unwind_special {
                ((seed - 512) % 4) as u32
            } else {
                ((seed / 64) % 8) as u32
            };
            let slot = (seed / 7) % 6;
            let world = F + 0x3000;
            let iface = F + 0x3100;
            let world_at = (c.g[GP][0] as u32).wrapping_sub(GAME_WORLD_GP);
            put32(c, world_at, world);
            put32(c, world.wrapping_add(GAME_WORLD_INTERFACE), iface);
            put32(c, NET_GLOBAL, net);
            put32(c, NET_GLOBAL.wrapping_add(NET_HOST), host);
            put32(
                c,
                LANGUAGE_GLOBAL,
                (lang << 22) | (r.next_u32() & 0x003f_ffff),
            );
            for i in 0..0x100u32 {
                c.bus
                    .write8(TEMP_PLAYERS.wrapping_add(i), r.next_u32() as u8);
            }
            let slot_ptr = temp_player(slot);
            c.bus.write8(slot_ptr, if empty { 0 } else { b'x' });
            put64(c, CFG + CFG_SLOT, slot as u64);
            put64(
                c,
                CFG + CFG_INSTANCE,
                high_bits(&mut r, seed.wrapping_add(2)) | 0x1234_5678u64,
            );
            put64(c, CFG + CFG_IFACE, 0);
            c.g[A1][0] = idx_full;
            c.g[A0][0] = full64(&mut r);
            if unwind_special {
                put32(c, CFG + CFG_UNWIND, (seed - 512) as u32);
            }
        });
    }

    // --- 9. BECharInt_GetSavedAttrib. ----------------------------------------------------------
    // Branches reached: stat 0..6 selecting the seven real jump-table targets (and byte offsets
    // +0xbdf..+0xbe5), stat >= 7 including high-word-only and negative unsigned 64-bit values;
    // signed byte results positive and negative; negative character id; profile high-word
    // forwarding; unwind at the character call. Not reached: the old dispatcher's resume/entries
    // path (`c.pc != 0x148158`), which the fixture never enters.
    #[test]
    fn be_char_int_get_saved_attrib_boundary() {
        const ENTRY: u32 = 0x0014_8158;
        const JUMP_TABLE: u32 = 0x0045_a290;
        const TARGETS: [u32; 7] = [
            0x0014_81a0,
            0x0014_81c8,
            0x0014_81f0,
            0x0014_8218,
            0x0014_8240,
            0x0014_8268,
            0x0014_8290,
        ];
        fakes::boundary(new_get_saved_attrib, 180, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            for (i, target) in TARGETS.into_iter().enumerate() {
                put32(c, JUMP_TABLE + 4 * i as u32, target);
            }
            let stat_full = match seed % 10 {
                0..=6 => (seed % 10) as u64,
                7 => 7,
                8 => 0x0000_0001_0000_0002,
                _ => 0xffff_ffff_ffff_ffff,
            };
            let profile = high_bits(&mut r, seed.wrapping_add(1)) | ((seed / 10) % 3) as u64;
            let chars = [0i8, 1, 2, 0x7f, -128, -1];
            let ch = chars[((seed / 30) % chars.len() as u32) as usize];
            let char_word = ch as i32 as u32;
            put64(c, CFG + CFG_CHAR, sx(char_word));
            let record = profile_record(profile as u32, char_word);
            for k in 0..7u32 {
                c.bus.write8(
                    record.wrapping_add(PROFILE_SAVED_ATTRIB + k),
                    r.next_u32() as u8,
                );
            }
            let picked = if stat_full < 7 {
                stat_full as u32
            } else {
                (seed % 7) as u32
            };
            let byte = match (seed / 2) % 6 {
                0 => 0u8,
                1 => 1,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => r.next_u32() as u8,
            };
            c.bus
                .write8(record.wrapping_add(PROFILE_SAVED_ATTRIB + picked), byte);
            c.g[A1][0] = profile;
            c.g[A2][0] = stat_full;
            if seed % 41 == 40 {
                put32(c, CFG + CFG_UNWIND, 0);
            }
        });
    }
}
