//! `belibrary_2` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-belibrary-2`): the bolt scene-graph lookups, the character bolt
//! count/array accessors, the rider alternate-character getter and the bolt texture-name
//! builder from `src/be/belibrary.cpp`.
//!
//! The bolt database (`D_004A6750`, entries at `+4`, per-group counts at `+0x2c`, group
//! first indices at `+0xa4`, lookup tables at `+0x11c`/`+0x194`, `0x38`-byte entries with
//! the key at `+6`), the character-profile records (`+0x288` lookup table, `+0x290` flags
//! entries, owned bit `0x10` at `+2`), the rider/character tables (`0x5305b0`, `0x535b20`,
//! stride `0x1c`, alternate-character byte at `+0x12`), and the `0x38`-byte bolt entries of
//! the texture-name builder (group at `+3`, key at `+4`, name at `+0x2c`) stay in guest
//! RAM at their real addresses and layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), so the call logs match the
//! generated bodies'. Whole incoming lanes the old bodies compare or forward (`self`,
//! the profile arguments, the output buffer, the rider index) are kept whole; addresses
//! and fields use the low word. Event back-edge checks are kept in the scene-graph loops;
//! native code charges no cycles, so the 60 Hz boundary fixtures never make an event due.
//! The texture-name builder has none, and reads the profile's `+0x288` lookup (its "Profile
//! Bolts Map", typed state) through `ssx3_game_base::profile_bolts::bolt_slot`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! `mult` LO/HI leftovers, stale argument registers for callees that ignore them (the
//! singleton getter's stale `a0`), and the unreachable `*d == 0`/`*d == '.'` dispatch at
//! the start of the texture-name substitution (with a real `strchr` the loop only
//! continues when `d` still points at `$`). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::bolt_slot;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLTS_FIND_BOLT_INDEX: u32 = 0x0014_d448;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_CHAR_PROFILE_DATA: u32 = 0x0014_ad28;
const STRCPY: u32 = 0x0041_66f4;
const STRCHR: u32 = 0x0041_6404;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `sBELibTables` / `sBEGroupTable` / `BoltsDB`: entries pointer, per-group counts and first
/// indices, and the two per-group lookup pointer tables.
const TABLE_ENTRIES: u32 = 0x04;
const GROUP_COUNT: u32 = 0x2c;
const GROUP_FIRST: u32 = 0xa4;
const LOOKUP_COUNTS: u32 = 0x11c;
const LOOKUP_INDEX: u32 = 0x194;
const ENTRY_STRIDE: u32 = 0x38;
/// `sBEEntry38.field_0x6` (the key checked by `Bolts_FindFirstChild` / the parent tag walked
/// by `Bolts_IsDescendantOf`).
const ENTRY_KEY_6: u32 = 0x06;
/// `sBEEntry38.group` (the signed group byte read by `Bolts_IsDescendantOf`).
const DESCENDANT_GROUP: u32 = 0x00;

/// `D_004A6750`: the bolt database passed to `Bolts_GetCharBoltCount`/`Bolts_GetCharBolts`.
const BOLT_DB: u32 = 0x004a_6750;
/// `sBEEntry38_14B988`: signed group byte, short key, name pointer.
const BOLT_ENTRY_GROUP: u32 = 0x03;
const BOLT_ENTRY_KEY: u32 = 0x04;
const BOLT_ENTRY_NAME: u32 = 0x2c;
/// Character-profile record (`sProfile_14AFB0`): key lookup table and flag entries.
const PROFILE_INDEX: u32 = 0x288;
const PROFILE_ITEMS: u32 = 0x290;
const ITEM_FLAGS: u32 = 0x02;
const ITEM_OWNED: u16 = 0x10;

/// Rider -> character id table and character records (stride `0x1c`), with the signed
/// alternate-character byte at `+0x12`.
const BE_RIDER_CHARACTER_IDS: u32 = 0x0053_05b0;
const BE_CHARACTERS: u32 = 0x0053_5b20;
const BE_CHARACTER_STRIDE: u32 = 0x1c;
const BE_CHARACTER_ALT: u32 = 0x12;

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

// --- Bolts_FindFirstChild (0x0014d558). --------------------------------------------------------

/// `sBEEntry38* Bolts_FindFirstChild(self, group, key)` (0x14d558): when `key` is not the
/// whole-register `-1` and the group has a lookup index, return the `lookup[key]`-th entry
/// (or null when the lookup count is not positive); otherwise linear-scan the group's
/// `first..first+count` entries for the one whose `+6` key equals `key`.
pub fn bolts_find_first_child(c: &mut Cpu, self_: u32, group: u32, key: u64) -> u32 {
    let table = self_.wrapping_add(group.wrapping_mul(4));
    let lookup = c.lw(table.wrapping_add(LOOKUP_INDEX)) as u32;
    if key != u64::MAX && lookup != 0 {
        let counts = c.lw(table.wrapping_add(LOOKUP_COUNTS)) as u32;
        let key_off = (key as u32).wrapping_mul(2);
        if (c.lh(counts.wrapping_add(key_off)) as i64) <= 0 {
            return 0;
        }
        let index = c.lh(lookup.wrapping_add(key_off)) as u32;
        let entries = c.lw(self_.wrapping_add(TABLE_ENTRIES)) as u32;
        return entries.wrapping_add(index.wrapping_mul(ENTRY_STRIDE));
    }
    let first = c.lw(table.wrapping_add(GROUP_FIRST)) as i32;
    let count = c.lw(table.wrapping_add(GROUP_COUNT)) as i32;
    let end = first.wrapping_add(count);
    let entries = c.lw(self_.wrapping_add(TABLE_ENTRIES)) as u32;
    let mut i = first;
    let mut entry = entries.wrapping_add((first as u32).wrapping_mul(ENTRY_STRIDE));
    while (i as i64) < (end as i64) {
        if c.lh(entry.wrapping_add(ENTRY_KEY_6)) == key {
            return entry;
        }
        i = i.wrapping_add(1);
        entry = entry.wrapping_add(ENTRY_STRIDE);
        if (i as i64) < (end as i64) && event_due(c) {
            deliver_event_here(c, 0x0014_d5a8);
        }
    }
    0
}

// --- Bolts_IsDescendantOf (0x0014d908). --------------------------------------------------------

/// `int Bolts_IsDescendantOf(self, entry, key)` (0x14d908): walk `entry`'s ancestor chain
/// (the signed group byte is passed to `Bolts_FindBoltIndex(self, group, tag)`, whose index
/// selects the parent entry) and return 1 when the entry or an ancestor has tag `key`,
/// 0 when the entry is null, the tag is `-1`, or the parent lookup returns a negative index.
pub fn bolts_is_descendant_of(c: &mut Cpu, self_: u64, mut entry: u64, key: u64) -> R<u32> {
    loop {
        if entry == 0 {
            return Ok(0);
        }
        let tag = c.lh((entry as u32).wrapping_add(ENTRY_KEY_6));
        if tag == key {
            return Ok(1);
        }
        if tag == u64::MAX {
            return Ok(0);
        }
        let group = c.lb((entry as u32).wrapping_add(DESCENDANT_GROUP));
        let index = call_full(c, BOLTS_FIND_BOLT_INDEX, [self_, group, tag, 0, 0, 0, 0, 0])?;
        if (index as i64) < 0 {
            entry = 0;
            if event_due(c) {
                deliver_event_here(c, 0x0014_d920);
            }
            continue;
        }
        let entries = c.lw((self_ as u32).wrapping_add(TABLE_ENTRIES)) as u32;
        entry = sx(entries.wrapping_add((index as u32).wrapping_mul(ENTRY_STRIDE))) as u64;
        if event_due(c) {
            deliver_event_here(c, 0x0014_d920);
        }
    }
}

// --- Bolts_GetCharBoltCount (0x0014d988). ------------------------------------------------------

/// `int Bolts_GetCharBoltCount(db, charIndex)` (0x14d988): the signed count word at
/// `db + charIndex*4 + 0x2c`.
pub fn bolts_get_char_bolt_count(c: &mut Cpu, db: u32, char_index: u32) -> u32 {
    let record = db.wrapping_add(char_index.wrapping_shl(2));
    c.lw(record.wrapping_add(GROUP_COUNT)) as u32
}

// --- Bolts_GetCharBolts_2 (0x0014d9d0). --------------------------------------------------------

/// `BoltsBolt* Bolts_GetCharBolts_2(db, charIndex)` (0x14d9d0): null when the character's
/// count at `db + charIndex*4 + 0x2c` is not positive; otherwise the entry at
/// `*(db+4) + *(db + charIndex*4 + 0xa4) * 0x38`.
pub fn bolts_get_char_bolts_2(c: &mut Cpu, db: u32, char_index: u32) -> u32 {
    let record = db.wrapping_add(char_index.wrapping_shl(2));
    if (c.lw(record.wrapping_add(GROUP_COUNT)) as i32) <= 0 {
        return 0;
    }
    let index = c.lw(record.wrapping_add(GROUP_FIRST)) as u32;
    let base = c.lw(db.wrapping_add(TABLE_ENTRIES)) as u32;
    base.wrapping_add(index.wrapping_mul(ENTRY_STRIDE))
}

// --- BE_GetRiderAltCharacter (0x0014a0b0). ------------------------------------------------------

/// `int BE_GetRiderAltCharacter(rider)` (0x14a0b0): the signed alternate-character byte at
/// `+0x12` of `BE_CHARACTERS[BE_RIDER_CHARACTER_IDS[rider]]`.
pub fn be_get_rider_alt_character(c: &mut Cpu, rider: u32) -> u32 {
    let character = c.lw(BE_RIDER_CHARACTER_IDS.wrapping_add(rider.wrapping_shl(2))) as u32;
    let entry = BE_CHARACTERS.wrapping_add(character.wrapping_mul(BE_CHARACTER_STRIDE));
    c.lb(entry.wrapping_add(BE_CHARACTER_ALT)) as u32
}

// --- BEBoltInt_GetBoltTextureName (0x0014b988). ------------------------------------------------

/// `int BEBoltInt_GetBoltTextureName(this, a, b, const sBEEntry38_14B988* e0, char* out)`
/// (0x14b988): copy `e0->name` to `out`; if `e0` has no group (`-1`) or no name, clear
/// `out[0]` and return 0. Without a `$` placeholder in `out`, return 1. Otherwise, for each
/// bolt of character `b`, substitute the `$` characters of the name of the same-group,
/// different-key bolt whose profile flag has bit `0x10` set, advancing through the `$`
/// placeholders as the old body did; return 1 when no placeholder remains (or no bolt's
/// flags fill it) and the entry list ends.
pub fn beb_bolt_int_get_bolt_texture_name(
    c: &mut Cpu,
    a: u64,
    b: u64,
    e0: u32,
    out: u64,
) -> R<u32> {
    let group = c.lb(e0.wrapping_add(BOLT_ENTRY_GROUP)) as i8;
    if group == -1 {
        c.sb(out as u32, 0);
        return Ok(0);
    }
    if c.lw(e0.wrapping_add(BOLT_ENTRY_NAME)) == 0 {
        c.sb(out as u32, 0);
        return Ok(0);
    }
    let instance = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let interface = call_full(c, BELIBRARY_GET_INTERFACE, [instance, 9, 0, 0, 0, 0, 0, 0])?;
    let profile = call_full(
        c,
        BE_GET_CHAR_PROFILE_DATA,
        [interface, a, b, 0, 0, 0, 0, 0],
    )?;
    let name = c.lw(e0.wrapping_add(BOLT_ENTRY_NAME));
    let _ = call_full(c, STRCPY, [out, name, 0, 0, 0, 0, 0, 0])?;
    let found = call_full(c, STRCHR, [out, 0x24, 0, 0, 0, 0, 0, 0])?;
    if found == 0 {
        return Ok(1);
    }
    let count = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [BOLT_DB as u64, b, 0, 0, 0, 0, 0, 0],
    )? as i64;
    let bolts = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [BOLT_DB as u64, b, 0, 0, 0, 0, 0, 0],
    )?;
    if count <= 0 {
        return Ok(1);
    }
    let out_low = out as u32;
    let profile_low = profile as u32;
    let mut d = found as u32;
    let mut entry = bolts as u32;
    let mut i: i32 = 0;
    while (i as i64) < count {
        'entry: {
            if c.lb(entry.wrapping_add(BOLT_ENTRY_GROUP)) as i8 != group {
                break 'entry;
            }
            let name_e = c.lw(entry.wrapping_add(BOLT_ENTRY_NAME));
            if name_e == 0 {
                break 'entry;
            }
            let key_e = c.lh(entry.wrapping_add(BOLT_ENTRY_KEY));
            let key_e0 = c.lh(e0.wrapping_add(BOLT_ENTRY_KEY));
            if key_e == key_e0 {
                break 'entry;
            }
            let index_table = c.lw(profile_low.wrapping_add(PROFILE_INDEX)) as u32;
            let k = bolt_slot(c, index_table, key_e as u32);
            let item = if k < 0 {
                0
            } else {
                profile_low
                    .wrapping_add(PROFILE_ITEMS)
                    .wrapping_add((k as u32).wrapping_shl(2))
            };
            let flags = c.lhu(item.wrapping_add(ITEM_FLAGS)) as u16;
            if flags & ITEM_OWNED == 0 {
                break 'entry;
            }
            let name_low = name_e as u32;
            let mut p = d;
            let mut offset = d.wrapping_sub(out_low);
            let first = c.lb(d) as u32;
            if first != 0 && first != b'.' as u32 {
                loop {
                    let s_at = name_low.wrapping_add(offset);
                    let s_ch = c.lb(s_at) as u32;
                    let s_byte = c.lbu(s_at);
                    if s_ch != b'$' as u32 && c.lb(p) as u32 == b'$' as u32 {
                        c.sb(p, s_byte);
                    }
                    p = p.wrapping_add(1);
                    offset = offset.wrapping_add(1);
                    let next = c.lb(p) as u32;
                    if next == 0 || next == b'.' as u32 {
                        break;
                    }
                }
            }
            let mut term = c.lb(d) as u32;
            loop {
                if term == 0 || term == b'$' as u32 || term == b'.' as u32 {
                    break;
                }
                d = d.wrapping_add(1);
                term = c.lb(d) as u32;
            }
            if term != b'$' as u32 {
                return Ok(1);
            }
        }
        i = i.wrapping_add(1);
        entry = entry.wrapping_add(ENTRY_STRIDE);
    }
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        done_u32(c, ra, v);
    }
}

fn a_bolts_find_first_child(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = bolts_find_first_child(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_u32(c, ra, v);
}

fn a_bolts_is_descendant_of(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolts_is_descendant_of(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_result(c, ra, r);
}

fn a_bolts_get_char_bolt_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = bolts_get_char_bolt_count(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, v);
}

fn a_bolts_get_char_bolts_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = bolts_get_char_bolts_2(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, v);
}

fn a_be_get_rider_alt_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_get_rider_alt_character(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_beb_bolt_int_get_bolt_texture_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = beb_bolt_int_get_bolt_texture_name(c, arg64(c, 1), arg64(c, 2), arg(c, 3), arg64(c, 4));
    done_result(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// BE_GetRiderAltCharacter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_get_rider_alt_character(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014a0b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_get_rider_alt_character)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let v = be_get_rider_alt_character(c, x0);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Bolts_GetCharBoltCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_get_char_bolt_count(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014d988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_get_char_bolt_count)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let v = bolts_get_char_bolt_count(c, x0, x1);
        done_u32(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_d558,
        a_bolts_find_first_child,
        "Bolts_FindFirstChild",
    ),
    (
        0x0014_d908,
        a_bolts_is_descendant_of,
        "Bolts_IsDescendantOf",
    ),
    (
        0x0014_d988,
        a_bolts_get_char_bolt_count,
        "Bolts_GetCharBoltCount",
    ),
    (
        0x0014_d9d0,
        a_bolts_get_char_bolts_2,
        "Bolts_GetCharBolts_2",
    ),
    (
        0x0014_a0b0,
        a_be_get_rider_alt_character,
        "BE_GetRiderAltCharacter",
    ),
    (
        0x0014_b988,
        a_beb_bolt_int_get_bolt_texture_name,
        "BEBoltInt_GetBoltTextureName",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `belibrary_2`).
    const GATE: u32 = DATA + 0x3220;
    const MAGIC: u32 = 0x5e23_0023;

    // This module's private fixture range: DATA + 0xf8_0000 .. DATA + 0xfc_0000.
    const F: u32 = DATA + 0xf8_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG: u32 = F + 0x20;
    const CFG_COUNT: u32 = CFG;
    const CFG_BOLTS: u32 = CFG + 0x08;
    const CFG_INSTANCE: u32 = CFG + 0x10;
    const CFG_INTERFACE: u32 = CFG + 0x18;
    const CFG_PROFILE: u32 = CFG + 0x20;
    const CFG_CALLS: u32 = CFG + 0x30;
    const CFG_UNWIND: u32 = CFG + 0x34;
    const CFG_SCRIPT_CALLS: u32 = CFG + 0x40;
    const CFG_SCRIPT_UNWIND: u32 = CFG + 0x44;
    const CFG_SCRIPT: u32 = CFG + 0x50;
    const OUT: u32 = F + 0x400;
    const STRINGS: u32 = F + 0x800;
    const NAME_E0: u32 = STRINGS;
    const E0: u32 = F + 0x2000;
    const PROFILE: u32 = F + 0x2100;
    const INDEX_TABLE: u32 = F + 0x3000;
    const BOLTS: u32 = F + 0x4000;
    const SELF1: u32 = F + 0x5000;
    const COUNTS1: u32 = F + 0x5200;
    const LOOKUP1: u32 = F + 0x5400;
    const ENTRIES1: u32 = F + 0x6000;
    const SELF2: u32 = F + 0x7000;
    const ENTRIES2: u32 = F + 0x7200;
    const DB3: u32 = F + 0x8000;
    const DB4: u32 = F + 0x9000;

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

    fn write_string(c: &mut Cpu, addr: u32, s: &str) -> u32 {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
        addr
    }

    fn name_at(i: u32) -> u32 {
        STRINGS + 0x80 + i * 0x40
    }

    fn put_bolt(c: &mut Cpu, idx: u32, group: i8, key: u16, name: u32) {
        let at = BOLTS + idx * ENTRY_STRIDE;
        c.bus.write8(at + BOLT_ENTRY_GROUP, group as u8);
        c.bus.write16(at + BOLT_ENTRY_KEY, key);
        c.bus.write32(at + BOLT_ENTRY_NAME, name);
    }

    fn set_profile(c: &mut Cpu, key: u16, k: Option<i16>, flags: u16) {
        match k {
            Some(k) => {
                c.bus.write16(INDEX_TABLE + key as u32 * 2, k as u16);
                c.bus
                    .write16(PROFILE + PROFILE_ITEMS + k as u32 * 4 + ITEM_FLAGS, flags);
            }
            None => c.bus.write16(INDEX_TABLE + key as u32 * 2, 0xffff),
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

    // --- Gated fakes. -------------------------------------------------------------------------

    fn gate_on(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn check_unwind_texture(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.g[V0][0] = 0x1234_5678;
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            true
        } else {
            false
        }
    }

    fn fake_belibrary_get_instance(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_belibrary_get_instance));
        }
        if check_unwind_texture(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_INSTANCE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_belibrary_get_interface(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_belibrary_get_interface));
        }
        if check_unwind_texture(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_INTERFACE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_be_get_char_profile_data(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_be_get_char_profile_data));
        }
        if check_unwind_texture(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strcpy(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_strcpy));
        }
        if check_unwind_texture(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        for i in 0..0x100u32 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strchr(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_strchr));
        }
        if check_unwind_texture(c) {
            return;
        }
        let s = c.g[A0][0] as u32;
        let ch = c.g[A1][0] as u8;
        let mut found = 0u32;
        for i in 0..0x100u32 {
            let b = c.bus.read8(s.wrapping_add(i));
            if b == ch {
                found = s.wrapping_add(i);
                break;
            }
            if b == 0 {
                break;
            }
        }
        c.g[V0][0] = if found == 0 { 0 } else { sx(found) };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bolts_get_char_bolt_count(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_bolts_get_char_bolt_count));
        }
        if check_unwind_texture(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_COUNT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bolts_get_char_bolts(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_bolts_get_char_bolts));
        }
        if check_unwind_texture(c) {
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_BOLTS);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_bolt_index(c: &mut Cpu) {
        if !gate_on(c) {
            return fall_back(c, prev_cell(fake_find_bolt_index));
        }
        let n = c.bus.read32(CFG_SCRIPT_CALLS);
        c.bus.write32(CFG_SCRIPT_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_SCRIPT_UNWIND) {
            c.g[V0][0] = 0x1234_5678;
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            return;
        }
        let answer = if n < 8 {
            c.bus.read64(CFG_SCRIPT + 8 * n)
        } else {
            u64::MAX
        };
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                0x0014_d448,
                fake_find_bolt_index,
                prev_cell(fake_find_bolt_index),
            );
            hook(
                0x0014_dc80,
                fake_belibrary_get_instance,
                prev_cell(fake_belibrary_get_instance),
            );
            hook(
                0x0014_dd58,
                fake_belibrary_get_interface,
                prev_cell(fake_belibrary_get_interface),
            );
            hook(
                0x0014_ad28,
                fake_be_get_char_profile_data,
                prev_cell(fake_be_get_char_profile_data),
            );
            hook(0x0041_66f4, fake_strcpy, prev_cell(fake_strcpy));
            hook(0x0041_6404, fake_strchr, prev_cell(fake_strchr));
            hook(
                0x0014_d988,
                fake_bolts_get_char_bolt_count,
                prev_cell(fake_bolts_get_char_bolt_count),
            );
            hook(
                0x0014_d998,
                fake_bolts_get_char_bolts,
                prev_cell(fake_bolts_get_char_bolts),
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
        c.bus.write32(RESULT_PC, 0);
        r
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

    // --- Bolts_FindFirstChild. ----------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: key == -1 (whole
    // 64-bit; skips a nonzero lookup table); lookup table nonzero with count > 0 (positive and
    // negative signed entry index), count == 0 and count < 0; lookup table zero with linear scan
    // hit, miss, empty (first > end via negative count) and negative `first` (pointer before the
    // entries base); key with noncanonical high word against a matching `+6` halfword (miss and
    // lookup path); sign-extended return pointers.

    pair!(new_bolts_find_first_child, a_bolts_find_first_child);

    #[test]
    fn bolts_find_first_child_boundary() {
        fakes::boundary_mapped(
            new_bolts_find_first_child,
            110,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_d558);
                let sc = seed % 11;
                let g = r.next_u32() % 8;
                let g_off = g * 4;
                clear(c, SELF1, 0x1c0);
                put32(c, SELF1 + TABLE_ENTRIES, ENTRIES1);
                clear(c, ENTRIES1 - 0x40, 0x800);
                for idx in 0..16u32 {
                    put16(
                        c,
                        ENTRIES1 + idx * ENTRY_STRIDE + ENTRY_KEY_6,
                        (idx + 1) as u16,
                    );
                }
                put16(c, ENTRIES1 - ENTRY_STRIDE + ENTRY_KEY_6, 0x77);
                let key: u64;
                match sc {
                    0 => {
                        key = high_bits(&mut r, seed) | 2;
                        put32(c, SELF1 + LOOKUP_INDEX + g_off, LOOKUP1);
                        put32(c, SELF1 + LOOKUP_COUNTS + g_off, COUNTS1);
                        clear(c, COUNTS1, 0x80);
                        clear(c, LOOKUP1, 0x80);
                        put16(c, COUNTS1 + 4, 1);
                        put16(c, LOOKUP1 + 4, 2);
                    }
                    1 => {
                        key = high_bits(&mut r, seed) | 3;
                        put32(c, SELF1 + LOOKUP_INDEX + g_off, LOOKUP1);
                        put32(c, SELF1 + LOOKUP_COUNTS + g_off, COUNTS1);
                        clear(c, COUNTS1, 0x80);
                        clear(c, LOOKUP1, 0x80);
                        put16(c, COUNTS1 + 6, 2);
                        put16(c, LOOKUP1 + 6, 0xffff);
                    }
                    2 => {
                        key = 4;
                        put32(c, SELF1 + LOOKUP_INDEX + g_off, LOOKUP1);
                        put32(c, SELF1 + LOOKUP_COUNTS + g_off, COUNTS1);
                        clear(c, COUNTS1, 0x80);
                        clear(c, LOOKUP1, 0x80);
                        put16(c, COUNTS1 + 8, 0);
                        put16(c, LOOKUP1 + 8, 1);
                    }
                    3 => {
                        key = 5;
                        put32(c, SELF1 + LOOKUP_INDEX + g_off, LOOKUP1);
                        put32(c, SELF1 + LOOKUP_COUNTS + g_off, COUNTS1);
                        clear(c, COUNTS1, 0x80);
                        clear(c, LOOKUP1, 0x80);
                        put16(c, COUNTS1 + 10, 0xfffe);
                        put16(c, LOOKUP1 + 10, 1);
                    }
                    4 => {
                        key = 0x22;
                        put32(c, SELF1 + GROUP_FIRST + g_off, 1);
                        put32(c, SELF1 + GROUP_COUNT + g_off, 3);
                        put16(c, ENTRIES1 + ENTRY_STRIDE + ENTRY_KEY_6, 0x21);
                        put16(c, ENTRIES1 + 2 * ENTRY_STRIDE + ENTRY_KEY_6, 0x22);
                        put16(c, ENTRIES1 + 3 * ENTRY_STRIDE + ENTRY_KEY_6, 0x23);
                    }
                    5 => {
                        key = 0x55;
                        put32(c, SELF1 + GROUP_FIRST + g_off, 0);
                        put32(c, SELF1 + GROUP_COUNT + g_off, 4);
                        for i in 0..4u32 {
                            put16(
                                c,
                                ENTRIES1 + i * ENTRY_STRIDE + ENTRY_KEY_6,
                                (0x31 + i) as u16,
                            );
                        }
                    }
                    6 => {
                        key = u64::MAX;
                        put32(c, SELF1 + LOOKUP_INDEX + g_off, LOOKUP1);
                        put32(c, SELF1 + LOOKUP_COUNTS + g_off, COUNTS1);
                        put32(c, SELF1 + GROUP_FIRST + g_off, 0);
                        put32(c, SELF1 + GROUP_COUNT + g_off, 5);
                        put16(c, ENTRIES1 + 3 * ENTRY_STRIDE + ENTRY_KEY_6, 0xffff);
                    }
                    7 => {
                        key = 0x33;
                        put32(c, SELF1 + GROUP_FIRST + g_off, 2);
                        put32(c, SELF1 + GROUP_COUNT + g_off, 0xffff_ffff);
                    }
                    8 => {
                        key = 0x77;
                        put32(c, SELF1 + GROUP_FIRST + g_off, 0xffff_ffff);
                        put32(c, SELF1 + GROUP_COUNT + g_off, 3);
                    }
                    9 => {
                        key = high_bits(&mut r, seed / 2) | 1;
                        put32(c, SELF1 + LOOKUP_INDEX + g_off, LOOKUP1);
                        put32(c, SELF1 + LOOKUP_COUNTS + g_off, COUNTS1);
                        clear(c, COUNTS1, 0x80);
                        clear(c, LOOKUP1, 0x80);
                        put16(c, COUNTS1 + 2, 1);
                        put16(c, LOOKUP1 + 2, 0);
                    }
                    _ => {
                        key = 0xdead_beef_0000_0022;
                        put32(c, SELF1 + GROUP_FIRST + g_off, 0);
                        put32(c, SELF1 + GROUP_COUNT + g_off, 4);
                        for i in 0..4u32 {
                            put16(
                                c,
                                ENTRIES1 + i * ENTRY_STRIDE + ENTRY_KEY_6,
                                (0x21 + i) as u16,
                            );
                        }
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF1 as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | g as u64;
                c.g[A2][0] = key;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_IsDescendantOf. ----------------------------------------------------------------
    // Branches: entry == 0 (no call); entry with low 0 and noncanonical high word (nonzero whole);
    // tag == key (exact and noncanonical key miss); tag == -1; parent lookup returning a negative
    // index (-1, and whole-64 negative with positive low word), a found index (single step), and a
    // two-step chain ending at a match or a negative index; unwind at call 0 and after one loop
    // iteration (call 1). Calls forward the whole self lane, the sign-extended group byte and the
    // sign-extended tag.

    pair!(new_bolts_is_descendant_of, a_bolts_is_descendant_of);

    #[test]
    fn bolts_is_descendant_of_boundary() {
        fakes::boundary(new_bolts_is_descendant_of, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_d908);
            clear(c, CFG, 0x100);
            put32(c, CFG_SCRIPT_CALLS, 0);
            put32(c, CFG_SCRIPT_UNWIND, u32::MAX);
            for i in 0..8u32 {
                put64(c, CFG_SCRIPT + 8 * i, u64::MAX);
            }
            clear(c, ENTRIES2, 0x200);
            put32(c, SELF2 + TABLE_ENTRIES, ENTRIES2);
            put8(c, ENTRIES2 + DESCENDANT_GROUP, 0x11);
            put16(c, ENTRIES2 + ENTRY_KEY_6, 7);
            put8(c, ENTRIES2 + ENTRY_STRIDE + DESCENDANT_GROUP, 0x22);
            put16(c, ENTRIES2 + ENTRY_STRIDE + ENTRY_KEY_6, 8);
            put8(c, ENTRIES2 + 2 * ENTRY_STRIDE + DESCENDANT_GROUP, 0x33);
            put16(c, ENTRIES2 + 2 * ENTRY_STRIDE + ENTRY_KEY_6, 9);
            put8(c, ENTRIES2 + 3 * ENTRY_STRIDE + DESCENDANT_GROUP, 0x44);
            put16(c, ENTRIES2 + 3 * ENTRY_STRIDE + ENTRY_KEY_6, 0xffff);
            let sc = seed % 12;
            let key: u64;
            let mut entry: u64;
            match sc {
                0 => {
                    entry = 0;
                    key = 7;
                }
                1 => {
                    entry = ENTRIES2 as u64;
                    key = 7;
                }
                2 => {
                    entry = ENTRIES2 as u64;
                    key = 0xdead_beef_0000_0007;
                }
                3 => {
                    entry = (ENTRIES2 + 3 * ENTRY_STRIDE) as u64;
                    key = 7;
                }
                4 => {
                    entry = ENTRIES2 as u64;
                    key = 99;
                    put64(c, CFG_SCRIPT, u64::MAX);
                }
                5 => {
                    entry = ENTRIES2 as u64;
                    key = 99;
                    put64(c, CFG_SCRIPT, 0xdead_beef_0000_0001);
                }
                6 => {
                    entry = (ENTRIES2 + ENTRY_STRIDE) as u64;
                    key = 9;
                    put64(c, CFG_SCRIPT, 2);
                }
                7 => {
                    entry = ENTRIES2 as u64;
                    key = 9;
                    put64(c, CFG_SCRIPT, 1);
                    put64(c, CFG_SCRIPT + 8, 2);
                }
                8 => {
                    entry = ENTRIES2 as u64;
                    key = 9;
                    put64(c, CFG_SCRIPT, 1);
                    put64(c, CFG_SCRIPT + 8, u64::MAX);
                }
                9 => {
                    entry = ENTRIES2 as u64;
                    key = 99;
                    put64(c, CFG_SCRIPT, 0);
                    put32(c, CFG_SCRIPT_UNWIND, 0);
                }
                10 => {
                    entry = ENTRIES2 as u64;
                    key = 9;
                    put64(c, CFG_SCRIPT, 1);
                    put64(c, CFG_SCRIPT + 8, 0);
                    put32(c, CFG_SCRIPT_UNWIND, 1);
                }
                _ => {
                    entry = 0xdead_beef_0000_0000;
                    key = 0;
                }
            }
            if entry != 0 {
                entry |= high_bits(&mut r, seed / 5);
            }
            c.g[A0][0] = high_bits(&mut r, seed / 4) | SELF2 as u64;
            c.g[A1][0] = entry;
            c.g[A2][0] = key;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Bolts_GetCharBoltCount. --------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none in the body;
    // argument high words ignored (including shift wrap 0x40000000/0xc0000000), all count words
    // (zero, positive, negative, extremes, random) and their sign extension returned.

    pair!(new_bolts_get_char_bolt_count, a_bolts_get_char_bolt_count);

    #[test]
    fn bolts_get_char_bolt_count_boundary() {
        fakes::boundary_mapped(
            new_bolts_get_char_bolt_count,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_d988);
                fill(c, &mut r, DB3, 0x100 / 4);
                let ch = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 7,
                    3 => 0x1f,
                    4 => 0x4000_0000,
                    5 => 0xc000_0000,
                    6 => r.next_u32() & 0x0f,
                    _ => 0x10,
                };
                let word = match (seed / 8) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x7fff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let record = DB3.wrapping_add(ch.wrapping_shl(2));
                put32(c, record.wrapping_add(GROUP_COUNT), word);
                c.g[A0][0] = high_bits(&mut r, seed) | DB3 as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ch as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_GetCharBolts_2. ----------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: count <= 0 (zero,
    // negative, sign bit set) returns 0; count > 0 returns base + index*0x38 with the base word
    // and result sign-extended; argument high words ignored and shift wraps covered.

    pair!(new_bolts_get_char_bolts_2, a_bolts_get_char_bolts_2);

    #[test]
    fn bolts_get_char_bolts_2_boundary() {
        fakes::boundary_mapped(
            new_bolts_get_char_bolts_2,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_d9d0);
                clear(c, DB4, 0x180);
                let base = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, DB4 + TABLE_ENTRIES, base);
                let ch = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x0f,
                    4 => 0x4000_0000,
                    5 => 0xc000_0000,
                    6 => r.next_u32() & 0x07,
                    _ => 0x08,
                };
                let record = DB4.wrapping_add(ch.wrapping_shl(2));
                let count = match (seed / 8) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32() % 0x100,
                };
                put32(c, record.wrapping_add(GROUP_COUNT), count);
                let index = match (seed / 40) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, record.wrapping_add(GROUP_FIRST), index);
                c.g[A0][0] = high_bits(&mut r, seed) | DB4 as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ch as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BE_GetRiderAltCharacter. -------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; the rider high
    // word is ignored, rider 0..15 selects the race-table character id, and the signed
    // alternate-character byte (0, 1, 0x7f, 0x80, 0xff and random) is sign-extended.

    pair!(new_be_get_rider_alt_character, a_be_get_rider_alt_character);

    #[test]
    fn be_get_rider_alt_character_boundary() {
        fakes::boundary_mapped(
            new_be_get_rider_alt_character,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_a0b0);
                let rider = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    3 => 11,
                    4 => 15,
                    _ => r.next_u32() & 0x0f,
                };
                let character = match (seed / 6) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    3 => 11,
                    _ => 15,
                };
                put32(c, BE_RIDER_CHARACTER_IDS.wrapping_add(rider * 4), character);
                let alt = match (seed / 30) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0x7f,
                    3 => 0x80,
                    4 => 0xff,
                    5 => 0x20,
                    _ => r.next_u32() as u8,
                };
                put8(
                    c,
                    BE_CHARACTERS
                        .wrapping_add(character * BE_CHARACTER_STRIDE)
                        .wrapping_add(BE_CHARACTER_ALT),
                    alt,
                );
                c.g[A0][0] = high_bits(&mut r, seed) | rider as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEBoltInt_GetBoltTextureName fixtures. ------------------------------------------------

    fn setup_texture(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = prepare(c, seed, 0x0014_b988);
        clear(c, CFG, 0x100);
        put32(c, CFG_CALLS, 0);
        put32(c, CFG_UNWIND, u32::MAX);
        put64(c, CFG_INSTANCE, high_bits(&mut r, seed) | 0x1234);
        put64(c, CFG_INTERFACE, high_bits(&mut r, seed / 2) | 0x2345);
        put64(c, CFG_PROFILE, high_bits(&mut r, seed / 3) | PROFILE as u64);
        put64(c, CFG_BOLTS, high_bits(&mut r, seed / 4) | BOLTS as u64);
        put64(c, CFG_COUNT, 0);
        fill(c, &mut r, OUT, 0x100 / 4);
        clear(c, STRINGS, 0x400);
        clear(c, E0, 0x40);
        clear(c, BOLTS, 0x200);
        clear(c, PROFILE, 0x600);
        clear(c, INDEX_TABLE, 0x100);
        put32(c, PROFILE + PROFILE_INDEX, INDEX_TABLE);
        put8(c, E0 + BOLT_ENTRY_GROUP, 0x2a);
        let __v = write_string(c, NAME_E0, "A$B");
        put32(c, E0 + BOLT_ENTRY_NAME, __v);
        put16(c, E0 + BOLT_ENTRY_KEY, 1);

        let sc = seed % 16;
        let k = seed / 16;
        match sc {
            0 => {
                put8(c, E0 + BOLT_ENTRY_GROUP, 0xff);
            }
            1 => {
                put32(c, E0 + BOLT_ENTRY_NAME, 0);
            }
            2 => {
                write_string(c, NAME_E0, "ABCDEF");
                put64(c, CFG_COUNT, 1);
            }
            3 => {
                put64(c, CFG_COUNT, 0);
            }
            4 => {
                let count = if k % 2 == 0 {
                    0xffff_ffff_0000_0001
                } else {
                    0x8000_0000_0000_0000
                };
                put64(c, CFG_COUNT, count);
            }
            5 => {
                put64(c, CFG_COUNT, 2);
                put_bolt(c, 0, 0x2b, 2, name_at(0));
                put_bolt(c, 1, 0x2c, 3, name_at(1));
                write_string(c, name_at(0), "ABCD");
                write_string(c, name_at(1), "EFGH");
            }
            6 => {
                put64(c, CFG_COUNT, 1);
                put_bolt(c, 0, 0x2a, 2, 0);
            }
            7 => {
                put16(c, E0 + BOLT_ENTRY_KEY, 5);
                put64(c, CFG_COUNT, 1);
                let n0 = write_string(c, name_at(0), "ABCD");
                put_bolt(c, 0, 0x2a, 5, n0);
            }
            8 => {
                put64(c, CFG_COUNT, 1);
                let n0 = write_string(c, name_at(0), "ABCD");
                put_bolt(c, 0, 0x2a, 2, n0);
                set_profile(c, 2, None, 0);
            }
            9 => {
                put64(c, CFG_COUNT, 1);
                let n0 = write_string(c, name_at(0), "ABCD");
                put_bolt(c, 0, 0x2a, 2, n0);
                set_profile(c, 2, Some(2), 0);
            }
            10 => {
                write_string(c, NAME_E0, "$");
                put64(c, CFG_COUNT, 1);
                let n0 = write_string(c, name_at(0), "A");
                put_bolt(c, 0, 0x2a, 2, n0);
                set_profile(c, 2, Some(2), 0x10);
            }
            11 => {
                write_string(c, NAME_E0, "$.Y");
                put64(c, CFG_COUNT, 1);
                let n0 = write_string(c, name_at(0), "A.Z");
                put_bolt(c, 0, 0x2a, 2, n0);
                set_profile(c, 2, Some(2), 0x10);
            }
            12 => {
                write_string(c, NAME_E0, "$X$");
                put64(c, CFG_COUNT, 2);
                let n0 = write_string(c, name_at(0), "AX$");
                let n1 = write_string(c, name_at(1), "QR$");
                put_bolt(c, 0, 0x2a, 2, n0);
                put_bolt(c, 1, 0x2a, 3, n1);
                set_profile(c, 2, Some(2), 0x10);
                set_profile(c, 3, Some(3), 0x10);
            }
            13 => {
                write_string(c, NAME_E0, "$A$");
                put64(c, CFG_COUNT, 2);
                let n0 = write_string(c, name_at(0), "$X$");
                let n1 = write_string(c, name_at(1), "B$C");
                put_bolt(c, 0, 0x2a, 2, n0);
                put_bolt(c, 1, 0x2a, 3, n1);
                set_profile(c, 2, Some(2), 0x10);
                set_profile(c, 3, Some(3), 0x10);
            }
            14 => {
                write_string(c, NAME_E0, "$X");
                put64(c, CFG_COUNT, 1);
                let n0 = write_string(c, name_at(0), "AB");
                put_bolt(c, 0, 0x2a, 2, n0);
                set_profile(c, 2, Some(2), 0x10);
                put32(c, CFG_UNWIND, k % 7);
            }
            _ => {
                write_string(c, NAME_E0, "$");
                put64(c, CFG_COUNT, 6);
                let n0 = write_string(c, name_at(0), "ABCD");
                write_string(c, name_at(1), "EFGH");
                let n2 = write_string(c, name_at(2), "IJKL");
                let n3 = write_string(c, name_at(3), "MNOP");
                let n4 = write_string(c, name_at(4), "QRST");
                let n5 = write_string(c, name_at(5), "Z");
                put_bolt(c, 0, 0x2b, 2, n0);
                put_bolt(c, 1, 0x2a, 3, 0);
                put_bolt(c, 2, 0x2a, 1, n2);
                put_bolt(c, 3, 0x2a, 4, n3);
                put_bolt(c, 4, 0x2a, 5, n4);
                put_bolt(c, 5, 0x2a, 6, n5);
                set_profile(c, 4, None, 0);
                set_profile(c, 5, Some(5), 0);
                set_profile(c, 6, Some(6), 0x10);
            }
        }

        let a_full = full64(&mut r) | 1;
        let b_full = full64(&mut r) | 1;
        let out_full = high_bits(&mut r, seed / 5) | OUT as u64;
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = a_full;
        c.g[A2][0] = b_full;
        c.g[A3][0] = high_bits(&mut r, seed / 8) | E0 as u64;
        c.g[T0][0] = out_full;
        // Half of the seeds read the profile's lookup from a live typed map (128 slots).
        if k % 2 == 1 {
            c.note_block(INDEX_TABLE, 0x100);
            adopt_profile_bolts_map(c, INDEX_TABLE);
        }
        r
    }

    pair!(
        new_beb_bolt_int_get_bolt_texture_name,
        a_beb_bolt_int_get_bolt_texture_name
    );

    // Branches: group == -1 and name == 0 early returns (0, clearing out[0]); no `$` (strchr
    // null); count <= 0 (zero and whole-64 negative with positive low word); entry group
    // mismatch, null name, key equal to e0's key, profile lookup k < 0 (reads lhu at +2 of
    // address 2), profile flag 0x10 clear; substitution replacing `$`, skipping s[k] == '$',
    // skipping *p != '$', inner stop at NUL and at '.', second scan stopping at '$' (continue
    // to the next entry), at NUL and at '.', scanning ordinary characters to a later `$` or to
    // NUL, and entry-list end; unwind at each of the seven guest calls (scenario 14, call 0..6);
    // the profile's lookup typed (odd `seed / 16`) or guest halfwords.
    // Unreached: the `*d == 0`/`*d == '.'` dispatch right after strchr is dead with a real
    // strchr/d invariant; event back-edges are never due in the 60 Hz fixture.
    #[test]
    fn beb_bolt_int_get_bolt_texture_name_boundary() {
        fakes::boundary(new_beb_bolt_int_get_bolt_texture_name, 224, &|c, seed| {
            let _ = setup_texture(c, seed);
        });
    }
}
