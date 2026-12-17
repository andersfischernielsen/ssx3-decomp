//! `quadtree_4` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-4`): `LocStringTable_GetStringPtr` and `UStr_vsprintf`.
//!
//! `LocStringTable_GetStringPtr` reads the locale header and language string tables from guest
//! memory byte by byte (the tables are unaligned), maps the id through the remap table when bit 0
//! of the flags byte is set, and returns the string pointer or zero. The remap call carries its
//! whole 64-bit `v0` (the "not found" answer is `-1`), so it stays a `call_full` call by address.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back / passed on across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `UStr_vsprintf` (0x003d_c450): its `0x110`-byte frame holds the lower/upper hex digit
//!   strings at `frame+0x00..frame+0x2f` and `frame+0x30..frame+0x5f`, written by legacy
//!   `UStr_FromAscii` (0x003d_be90) and passed as `t2` to legacy `UStr_FormatNumberField`
//!   (0x003d_c148), and the output-pointer slot at `frame+0x60`, passed by address as `a0` to
//!   `UStr_FormatNumberField`, advanced by it and read back by the body. Exact frontier: the
//!   digit strings `frame+0x00..frame+0x60` and the cursor slot `frame+0x60..frame+0x64`. The typed
//!   body and its boundary test are kept below for the frontier record.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! jump-table reads (the real flag and conversion mappings are embedded as character matches),
//! event back-edge delivery timing, and stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

// --- UStr_vsprintf (0x3dc450) — held, kept for the Rule 4 frontier record. ---------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::*;
    use crate::abi::arg;

    const USTR_FROM_ASCII: u32 = 0x003d_be90;
    const USTR_FLOATSIDF: u32 = 0x0041_2550;
    const USTR_FORMAT_NUMBER_FIELD: u32 = 0x003d_c148;
    const USTR_LOWER_ASCII: u32 = 0x0049_5bc0;
    const USTR_UPPER_ASCII: u32 = 0x0049_5bd8;
    const USTR_FRAME: u32 = 0x110;
    const USTR_DST_SLOT: u32 = 0x60;
    const USTR_UPPER_DIGITS: u32 = 0x30;

    #[inline]
    fn rd32(c: &mut Cpu, a: u32) -> u32 {
        c.lw(a) as u32
    }

    #[inline]
    fn wr32(c: &mut Cpu, a: u32, v: u32) {
        c.sw(a, v as u64);
    }

    fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let old = c.g[SP][0];
        let base = (old as u32).wrapping_sub(size) & !0xf;
        c.g[SP][0] = sx(base);
        let r = f(c, base);
        if r.is_ok() {
            c.g[SP][0] = old;
        }
        r
    }

    #[inline]
    fn next_arg(args: &mut u32) -> u32 {
        let slot = *args;
        *args = (*args).wrapping_add(8);
        slot
    }

    #[inline]
    fn is_digit(ch: u16) -> bool {
        ch.wrapping_sub(0x30) < 10
    }

    #[inline]
    fn string_char(c: &mut Cpu, addr: u32, wide: bool) -> u16 {
        if wide {
            c.bus.read16(addr)
        } else {
            c.bus.read8(addr) as i8 as i16 as u16
        }
    }

    fn write_string(c: &mut Cpu, dst_slot: u32, count: &mut u32, ptr: u32, wide: bool) {
        if ptr == 0 {
            let d = rd32(c, dst_slot);
            for (i, ch) in [0x28u16, 0x6e, 0x75, 0x6c, 0x6c, 0x29].iter().enumerate() {
                c.sh(d.wrapping_add(2 * i as u32), *ch as u64);
            }
            *count = count.wrapping_add(6);
            wr32(c, dst_slot, d.wrapping_add(12));
            return;
        }
        let step = if wide { 2u32 } else { 1u32 };
        let mut src = ptr;
        let mut ch = string_char(c, src, wide);
        src = src.wrapping_add(step);
        if ch == 0 {
            return;
        }
        loop {
            let d = rd32(c, dst_slot);
            *count = count.wrapping_add(1);
            c.sh(d, ch as u64);
            wr32(c, dst_slot, d.wrapping_add(2));
            ch = string_char(c, src, wide);
            src = src.wrapping_add(step);
            if ch == 0 {
                break;
            }
        }
    }

    fn format_field(
        c: &mut Cpu,
        dst_slot: u32,
        double_bits: u64,
        base: u32,
        flags: u32,
        width: u64,
        prec: u64,
        digits: u64,
    ) -> R<u32> {
        let ret = call_full(
            c,
            USTR_FORMAT_NUMBER_FIELD,
            [
                sx(dst_slot),
                double_bits,
                base as u64,
                flags as u64,
                width,
                prec,
                digits,
                0,
            ],
        )?;
        Ok(ret as u32)
    }

    fn format_int(
        c: &mut Cpu,
        dst_slot: u32,
        int_word: u32,
        base: u32,
        flags: u32,
        width: u64,
        prec: u64,
        digits: u64,
        set: u32,
    ) -> R<u32> {
        let double_bits = call_full(c, USTR_FLOATSIDF, [sx(int_word), 0, 0, 0, 0, 0, 0, 0])?;
        format_field(
            c,
            dst_slot,
            double_bits,
            base,
            flags | set,
            width,
            prec,
            digits,
        )
    }

    /// `void UStr_vsprintf(char16* dst, const char16* fmt, va_list args)` (0x003d_c450): printf
    /// into a UTF-16 string. The typed body keeps the two digit strings and the cursor slot in
    /// the old `0x110` frame layout because legacy `UStr_FromAscii` writes the digits and legacy
    /// `UStr_FormatNumberField` reads/advances the cursor through `a0` (Rule 4 frontier).
    pub fn ustr_vsprintf(c: &mut Cpu, dst: u32, fmt: u32, args: u32) -> R<u32> {
        with_stack(c, USTR_FRAME, |c, frame| -> R<u32> {
            let dst_slot = frame.wrapping_add(USTR_DST_SLOT);
            wr32(c, dst_slot, dst);
            let mut count: u32 = 0;
            let mut fmt_ptr = fmt;
            let mut arg_ptr = args;

            call_full(
                c,
                USTR_FROM_ASCII,
                [sx(frame), USTR_LOWER_ASCII as u64, 0, 0, 0, 0, 0, 0],
            )?;
            let fp = frame.wrapping_add(USTR_UPPER_DIGITS);
            call_full(
                c,
                USTR_FROM_ASCII,
                [sx(fp), USTR_UPPER_ASCII as u64, 0, 0, 0, 0, 0, 0],
            )?;

            let mut ch = c.bus.read16(fmt_ptr);
            fmt_ptr = fmt_ptr.wrapping_add(2);
            'main: loop {
                if ch == 0 {
                    break;
                }
                if ch != 0x25 {
                    loop {
                        count = count.wrapping_add(1);
                        let d = rd32(c, dst_slot);
                        c.sh(d, ch as u64);
                        wr32(c, dst_slot, d.wrapping_add(2));
                        ch = c.bus.read16(fmt_ptr);
                        fmt_ptr = fmt_ptr.wrapping_add(2);
                        if ch == 0 {
                            break 'main;
                        }
                        if ch == 0x25 {
                            break;
                        }
                    }
                }
                if ch == 0 {
                    break;
                }
                ch = c.bus.read16(fmt_ptr);
                fmt_ptr = fmt_ptr.wrapping_add(2);
                let mut flags: u32 = 0;
                let mut width: i64 = 0;
                let mut prec: i64 = 6;
                loop {
                    let bit = match ch {
                        0x2d => 0x10u32,
                        0x2b => 0x01,
                        0x30 => 0x08,
                        0x20 => 0x04,
                        0x23 => 0x02,
                        _ => 0,
                    };
                    if bit == 0 {
                        break;
                    }
                    ch = c.bus.read16(fmt_ptr);
                    fmt_ptr = fmt_ptr.wrapping_add(2);
                    flags |= bit;
                }
                if ch == 0x2a {
                    let slot = next_arg(&mut arg_ptr);
                    width = (rd32(c, slot) as i32) as i64;
                    ch = c.bus.read16(fmt_ptr);
                    fmt_ptr = fmt_ptr.wrapping_add(2);
                } else if (0x31..=0x39).contains(&ch) {
                    let mut w: u32 = 0;
                    loop {
                        w = ((w as i32).wrapping_mul(10) as u32)
                            .wrapping_sub(0x30)
                            .wrapping_add(ch as u32);
                        ch = c.bus.read16(fmt_ptr);
                        fmt_ptr = fmt_ptr.wrapping_add(2);
                        if !is_digit(ch) {
                            break;
                        }
                    }
                    width = (w as i32) as i64;
                }
                if ch == 0x2e {
                    ch = c.bus.read16(fmt_ptr);
                    fmt_ptr = fmt_ptr.wrapping_add(2);
                    if ch == 0x2a {
                        let slot = next_arg(&mut arg_ptr);
                        prec = (rd32(c, slot) as i32) as i64;
                        ch = c.bus.read16(fmt_ptr);
                        fmt_ptr = fmt_ptr.wrapping_add(2);
                    } else if (0x31..=0x39).contains(&ch) {
                        let mut p: u32 = 0;
                        loop {
                            p = ((p as i32).wrapping_mul(10) as u32)
                                .wrapping_sub(0x30)
                                .wrapping_add(ch as u32);
                            ch = c.bus.read16(fmt_ptr);
                            fmt_ptr = fmt_ptr.wrapping_add(2);
                            if !is_digit(ch) {
                                break;
                            }
                        }
                        prec = (p as i32) as i64;
                    }
                }
                let width_word = width as u64;
                let prec_word = prec as u64;
                match ch {
                    0x63 | 0x43 => {
                        let slot = next_arg(&mut arg_ptr);
                        let d = rd32(c, dst_slot);
                        let v: u16 = if ch == 0x63 {
                            c.bus.read16(slot)
                        } else {
                            c.bus.read8(slot) as i8 as i16 as u16
                        };
                        count = count.wrapping_add(1);
                        c.sh(d, v as u64);
                        let d2 = rd32(c, dst_slot);
                        wr32(c, dst_slot, d2.wrapping_add(2));
                    }
                    0x64 | 0x69 => {
                        let slot = next_arg(&mut arg_ptr);
                        let int_word = rd32(c, slot);
                        let n = format_int(
                            c,
                            dst_slot,
                            int_word,
                            10,
                            flags,
                            width_word,
                            prec_word,
                            sx(frame),
                            0,
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x6f => {
                        let slot = next_arg(&mut arg_ptr);
                        let int_word = rd32(c, slot);
                        let n = format_int(
                            c,
                            dst_slot,
                            int_word,
                            8,
                            flags,
                            width_word,
                            prec_word,
                            sx(frame),
                            0x20,
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x75 => {
                        let slot = next_arg(&mut arg_ptr);
                        let int_word = rd32(c, slot);
                        let n = format_int(
                            c,
                            dst_slot,
                            int_word,
                            10,
                            flags,
                            width_word,
                            prec_word,
                            sx(frame),
                            0x20,
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x78 | 0x58 => {
                        let slot = next_arg(&mut arg_ptr);
                        let int_word = rd32(c, slot);
                        let digits = if ch == 0x78 { sx(frame) } else { sx(fp) };
                        let n = format_int(
                            c, dst_slot, int_word, 16, flags, width_word, prec_word, digits, 0x20,
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x70 | 0x50 => {
                        let slot = next_arg(&mut arg_ptr);
                        let int_word = rd32(c, slot);
                        let digits = if ch == 0x70 { sx(frame) } else { sx(fp) };
                        let n = format_int(
                            c, dst_slot, int_word, 16, flags, 8, prec_word, digits, 0x28,
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x65 | 0x45 => {
                        let slot = next_arg(&mut arg_ptr);
                        let double_bits = c.ld(slot);
                        let n = format_field(
                            c,
                            dst_slot,
                            double_bits,
                            10,
                            flags | 0x80,
                            width_word,
                            prec_word,
                            sx(frame),
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x67 | 0x47 => {
                        let slot = next_arg(&mut arg_ptr);
                        let double_bits = c.ld(slot);
                        let n = format_field(
                            c,
                            dst_slot,
                            double_bits,
                            10,
                            flags | 0x100,
                            width_word,
                            prec_word,
                            sx(frame),
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x66 => {
                        let slot = next_arg(&mut arg_ptr);
                        let double_bits = c.ld(slot);
                        let n = format_field(
                            c,
                            dst_slot,
                            double_bits,
                            10,
                            flags | 0x40,
                            width_word,
                            prec_word,
                            sx(frame),
                        )?;
                        count = count.wrapping_add(n);
                    }
                    0x6e => {
                        let slot = next_arg(&mut arg_ptr);
                        let ptr = rd32(c, slot);
                        c.sw(ptr, count as u64);
                    }
                    0x73 | 0x53 => {
                        let slot = next_arg(&mut arg_ptr);
                        let ptr = rd32(c, slot);
                        write_string(c, dst_slot, &mut count, ptr, ch == 0x73);
                    }
                    _ => {
                        let d = rd32(c, dst_slot);
                        count = count.wrapping_add(1);
                        c.sh(d, ch as u64);
                        wr32(c, dst_slot, d.wrapping_add(2));
                    }
                }
                ch = c.bus.read16(fmt_ptr);
                fmt_ptr = fmt_ptr.wrapping_add(2);
            }
            let term = rd32(c, dst_slot);
            c.sh(term, 0);
            let final_v0 = term.wrapping_add(2);
            wr32(c, dst_slot, final_v0);
            Ok(final_v0)
        })
    }

    pub fn a_ustr_vsprintf(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = ustr_vsprintf(c, arg(c, 0), arg(c, 1), arg(c, 2));
        if let Ok(v) = r {
            c.g[V0][0] = sx(v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }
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
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_4`).
    const GATE: u32 = DATA + 0x3b60;
    const MAGIC: u32 = 0x5e26_0004;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x3_fff8;

    const GET_ENTRY: u32 = 0x003d_bb68;
    const USTR_ENTRY: u32 = 0x003d_c450;

    const U_FMT: u32 = BASE;
    const U_ARGS: u32 = BASE + 0x2000;
    const U_STRS: u32 = BASE + 0x4000;
    const U_NOUT: u32 = BASE + 0x6000;
    const U_OUT: u32 = BASE + 0x8000;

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

    /// Builds a random UTF-16 format string with matching va_list arguments: literals,
    /// flags, digit and `*` widths and precisions (including `.` alone and the `.0` quirk that
    /// prints the `0`), every conversion of both tables, unknown conversions, `%%`, null `%s`/`%S`
    /// and sometimes a dangling `%` at the end.
    fn ustr_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ USTR_ENTRY as u64, 0);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        let mut fmt: Vec<u16> = Vec::new();
        let mut args = U_ARGS;
        let mut strs = U_STRS;
        let mut nout = U_NOUT;
        let push = |c: &mut Cpu, args: &mut u32, lo: u32, hi: u32| {
            c.bus.write32(*args, lo);
            c.bus.write32(*args + 4, hi);
            *args += 8;
        };
        let lits: &[u16] = &[
            b'a' as u16,
            b'Z' as u16,
            b' ' as u16,
            b'.' as u16,
            b'*' as u16,
            b'7' as u16,
            b'0' as u16,
            b'x' as u16,
            0x263a,
            0xff21,
        ];
        let convs = b"cCdiouxXpPeEfgGnsS%qzhDAt";
        let tokens = 1 + r.next_u32() % 6;
        for _ in 0..tokens {
            if r.next_u32() % 4 == 0 {
                for _ in 0..1 + r.next_u32() % 4 {
                    fmt.push(lits[(r.next_u32() % lits.len() as u32) as usize]);
                }
                continue;
            }
            fmt.push(b'%' as u16);
            for _ in 0..r.next_u32() % 4 {
                fmt.push(b" #+-0"[(r.next_u32() % 5) as usize] as u16);
            }
            match r.next_u32() % 4 {
                1 => {
                    fmt.push(b'1' as u16 + (r.next_u32() % 9) as u16);
                    if r.next_u32() % 2 == 0 {
                        fmt.push(b'0' as u16 + (r.next_u32() % 3) as u16);
                    }
                }
                2 => {
                    fmt.push(b'*' as u16);
                    let w = r.next_u32() % 25;
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, w, hi);
                    }
                }
                _ => {}
            }
            let mut consumes = true;
            match r.next_u32() % 6 {
                1 => {
                    fmt.push(b'.' as u16);
                    fmt.push(b'1' as u16 + (r.next_u32() % 8) as u16);
                }
                2 => {
                    fmt.push(b'.' as u16);
                    fmt.push(b'*' as u16);
                    let p = r.next_u32() % 9;
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, p, hi);
                    }
                }
                3 => fmt.push(b'.' as u16),
                4 => {
                    // ".0": the '0' is printed and the letter is literal text.
                    fmt.push(b'.' as u16);
                    fmt.push(b'0' as u16);
                    consumes = false;
                }
                _ => {}
            }
            let conv = convs[(r.next_u32() % convs.len() as u32) as usize];
            fmt.push(conv as u16);
            if !consumes {
                continue;
            }
            match conv {
                b'c' | b'C' => {
                    let ch = r.next_u32();
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, ch, hi);
                    }
                }
                b'd' | b'i' | b'o' | b'u' | b'x' | b'X' | b'p' | b'P' => {
                    let v = match r.next_u32() % 3 {
                        0 => r.next_u32() % 100,
                        1 => r.next_u32(),
                        _ => (r.next_u32() % 100_000).wrapping_neg(),
                    };
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, v, hi);
                    }
                }
                b'e' | b'E' | b'f' | b'g' | b'G' => {
                    let v = if r.next_u32() % 6 == 0 {
                        0.0
                    } else {
                        (r.next_u32() % 2_000_000) as f64 / 64.0 - 15_625.0
                    };
                    let bits = v.to_bits();
                    push(c, &mut args, bits as u32, (bits >> 32) as u32);
                }
                b'n' => {
                    let at = nout;
                    nout += 4;
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, at, hi);
                    }
                }
                b's' | b'S' => {
                    if r.next_u32() % 5 == 0 {
                        {
                            let hi = r.next_u32();
                            push(c, &mut args, 0, hi);
                        }
                    } else {
                        let at = strs;
                        let n = r.next_u32() % 7;
                        for i in 0..n {
                            if conv == b's' {
                                let ch = 0x20 + (r.next_u32() % 0x2000) as u16;
                                c.bus.write16(at + 2 * i, ch);
                            } else {
                                let ch = 1 + (r.next_u32() % 0xff) as u8;
                                c.bus.write8(at + i, ch);
                            }
                        }
                        if conv == b's' {
                            c.bus.write16(at + 2 * n, 0);
                        } else {
                            c.bus.write8(at + n, 0);
                        }
                        strs += 0x40;
                        {
                            let hi = r.next_u32();
                            push(c, &mut args, at, hi);
                        }
                    }
                }
                _ => {}
            }
        }
        if seed % 11 == 0 {
            fmt.push(b'%' as u16);
        }
        fmt.push(0);
        for (i, ch) in fmt.iter().enumerate() {
            c.bus.write16(U_FMT + 2 * i as u32, *ch);
        }
        c.g[A0][0] = sx(U_OUT);
        c.g[A1][0] = sx(U_FMT);
        c.g[A2][0] = sx(U_ARGS);
        c.pc = USTR_ENTRY;
    }

    fn old_ustr(c: &mut Cpu) {
        ssx3_ee::s14::f_003dc450__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ustr(c: &mut Cpu) {
        super::held::a_ustr_vsprintf(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // UStr_vsprintf boundary test (held under Rule 4: legacy-written digit strings and cursor
    // slot). Branches reached: literal copies, every flag, digit and `*` width/precision
    // (including `.` alone and the `.0` quirk), all conversions `c C d i o u x X p P e E g G f n
    // s S`, unknown conversions and `%%`, null and empty strings, dangling `%`, and the final
    // terminator. The real `UStr_FromAscii`, `__floatsidf` and `UStr_FormatNumberField` run on
    // the game's .rodata tables.
    #[test]
    fn ustr_vsprintf_boundary() {
        fakes::boundary(old_ustr, new_ustr, 320, &|c, seed| ustr_setup(c, seed));
    }
}
