//! `quadtree_4` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-4`): `LocStringTable_GetStringPtr`.
//!
//! `LocStringTable_GetStringPtr` reads the locale header and language string tables from guest
//! memory byte by byte (the tables are unaligned), maps the id through the remap table when bit 0
//! of the flags byte is set, and returns the string pointer or zero. The remap call carries its
//! whole 64-bit `v0` (the "not found" answer is `-1`), so it stays a `call_full` call by address.
//!
//! The UTF-16 formatter (`UStr_vsprintf`, the `UStr_sprintf`/`UStr_Sprintf`/
//! `UStr_SprintfAsciiFmt` wrappers and the number field) lives in `ssx3_game_sys::wprintf` on
//! `ssx3_printf::wide`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, and stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `LocStringTable_RemapId(short key, const u8* index)` (0x003d_bae8).
const LOC_STRING_TABLE_REMAP_ID: u32 = 0x003d_bae8;

// --- Locale header, remap and language table offsets. ------------------------------------------

/// Header fields (all read as unaligned little-endian bytes/words).
const LOC_REMAP_OFFSET: u32 = 0x04;
const LOC_FLAGS: u32 = 0x08;
const LOC_LANG_LO: u32 = 0x0e;
const LOC_LANG_HI: u32 = 0x0f;
const LOC_LANGUAGE_PTRS: u32 = 0x10;
/// Language string table fields (offsets relative to the table).
const LOC_TABLE_COUNT: u32 = 0x0c;
const LOC_TABLE_ENTRIES: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_le32(c: &mut Cpu, addr: u32) -> u32 {
    let b0 = c.bus.read8(addr) as u32;
    let b1 = c.bus.read8(addr.wrapping_add(1)) as u32;
    let b2 = c.bus.read8(addr.wrapping_add(2)) as u32;
    let b3 = c.bus.read8(addr.wrapping_add(3)) as u32;
    b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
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

// --- LocStringTable_GetStringPtr (0x3dbb68). ---------------------------------------------------

/// `const u8* LocStringTable_GetStringPtr(LocStringTable* self, int id)` (0x003d_bb68): when
/// bit 0 of the flags byte at `+8` is set, remap `id & 0xffff` through the table at
/// `self + rd_le32(self + 4)` (forwarding the whole 64-bit `v0`); then read the 16-bit language
/// at `+0xe`, take the language table offset at `self + 0x10 + 4 * lang`, and return the string
/// pointer `table + entry[id]` for a nonnegative 64-bit id `< rd_le32(table + 0xc)`, or zero.
pub fn loc_string_table_get_string_ptr(c: &mut Cpu, this_full: u64, id_full: u64) -> R<u64> {
    let this = this_full as u32;
    let mut id = id_full;
    if c.bus.read8(this.wrapping_add(LOC_FLAGS)) & 1 != 0 {
        let key = id & 0xffff;
        let remap_off = rd_le32(c, this.wrapping_add(LOC_REMAP_OFFSET));
        let index = sx(this.wrapping_add(remap_off));
        id = call_full(c, LOC_STRING_TABLE_REMAP_ID, [key, index, 0, 0, 0, 0, 0, 0])?;
    }
    let lang = ((c.bus.read8(this.wrapping_add(LOC_LANG_HI)) as u32) << 8)
        | c.bus.read8(this.wrapping_add(LOC_LANG_LO)) as u32;
    let entry_at = this
        .wrapping_add(LOC_LANGUAGE_PTRS)
        .wrapping_add(lang.wrapping_shl(2));
    let entry = rd_le32(c, entry_at);
    let table = this.wrapping_add(entry);
    let mut result = 0u64;
    if (id as i64) >= 0 {
        let count = sx(rd_le32(c, table.wrapping_add(LOC_TABLE_COUNT)));
        if id < count {
            let string_at = table
                .wrapping_add(LOC_TABLE_ENTRIES)
                .wrapping_add((id as u32).wrapping_shl(2));
            let string_off = rd_le32(c, string_at);
            result = sx(table.wrapping_add(string_off));
        }
    }
    Ok(result)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_loc_string_table_get_string_ptr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = loc_string_table_get_string_ptr(c, arg64(c, 0), arg64(c, 1)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x003d_bb68,
    a_loc_string_table_get_string_ptr,
    "LocStringTable_GetStringPtr",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_4`).
    const GATE: u32 = DATA + 0x3b60;
    const MAGIC: u32 = 0x5e26_0004;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x3_fff8;

    const GET_ENTRY: u32 = 0x003d_bb68;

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

    fn put_word(c: &mut Cpu, at: u32, v: u32) {
        for k in 0..4u32 {
            c.bus.write8(at.wrapping_add(k), (v >> (8 * k)) as u8);
        }
    }

    fn put_half(c: &mut Cpu, at: u32, v: u16) {
        c.bus.write8(at, v as u8);
        c.bus.write8(at.wrapping_add(1), (v >> 8) as u8);
    }

    fn loc_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ GET_ENTRY as u64, 0);
        c.pc = GET_ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, BASE + 0x1000, 0x2f00 / 4);
        let this = BASE + 0x1000 + (seed % 8);
        let case = seed % 12;
        let remap = matches!(case, 5..=9);
        let flags_byte = ((seed as u8) & 0xfe) | remap as u8;
        c.bus.write8(this.wrapping_add(8), flags_byte);
        let remap_at = this.wrapping_add(0x800).wrapping_add(3) & !3;
        let remap_rel = remap_at.wrapping_sub(this);
        put_word(c, this.wrapping_add(4), remap_rel);
        put_word(c, remap_at.wrapping_add(8), 6);
        for k in 0..6u32 {
            let key = (10 * (k + 1)) as u16;
            let val = (((seed / 7) + k) % 9) as u16;
            put_half(c, remap_at.wrapping_add(0x10).wrapping_add(4 * k), key);
            put_half(c, remap_at.wrapping_add(0x12).wrapping_add(4 * k), val);
        }
        let lang: u32 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 0x100,
            4 => 0x101,
            _ => 0,
        };
        c.bus.write8(this.wrapping_add(0x0e), lang as u8);
        c.bus.write8(this.wrapping_add(0x0f), (lang >> 8) as u8);
        let table_rel = 0x1800u32 + 0x100 * (lang & 3) + 0x400 * (lang >> 8);
        put_word(c, this.wrapping_add(0x10).wrapping_add(4 * lang), table_rel);
        let table = this.wrapping_add(table_rel);
        let count_word = match (seed / 12) % 3 {
            0 => 5u32,
            1 => 6,
            _ => 0x8000_0006,
        };
        put_word(c, table.wrapping_add(0x0c), count_word);
        for i in 0..12u32 {
            let off = 0x40u32.wrapping_add(3 * i).wrapping_add((seed % 3) + i);
            put_word(c, table.wrapping_add(0x10).wrapping_add(4 * i), off);
        }
        let pick_key = |k: u32| 10 * (1 + (k % 6));
        let id: u64 = match case {
            0 => 0,
            1 => (-1i64) as u64,
            2 => 5,
            3 => 0x0000_0001_0000_0003u64,
            4 => 0xffff_ffff_0000_0003u64,
            5 => pick_key(seed / 11) as u64,
            6 => 0xdead_beef_0000_0000u64 | pick_key(seed / 13) as u64,
            7 => 0x1234u64,
            8 => 0x0000_0001_0000_0000u64 | pick_key(seed / 17) as u64,
            9 => 0xffff_ffff_0000_0000u64 | pick_key(seed / 19) as u64,
            10 => 4,
            _ => (-3i64) as u64,
        };
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = id;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn old_get(c: &mut Cpu) {
        ssx3_ee::s14::f_003dbb68__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_get(c: &mut Cpu) {
        a_loc_string_table_get_string_ptr(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // LocStringTable_GetStringPtr branches reached: remap flag clear/set with other flag bits;
    // remap key present/absent with id low-word masking and high bits; language 0/1/2 and
    // 0x100/0x101 (both bytes); table counts 5/6 and 0x80000006 (the old u64 count comparison);
    // id negative (whole 64-bit), huge positive, small valid, at/over count; found and not-found
    // results; unaligned header/table addresses.
    #[test]
    fn loc_string_table_get_string_ptr_boundary() {
        fakes::boundary(old_get, new_get, 480, &|c, seed| loc_setup(c, seed));
    }
}
