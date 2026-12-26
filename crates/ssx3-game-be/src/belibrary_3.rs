//! `belibrary_3` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-belibrary-3`): the game-bolt builder, the two character table getters and the
//! bolts file loader from `src/be/belibrary.cpp`.
//!
//! The DB header, the 0x38-byte bolt entries, the record tables (`0x004a6ca8` per rider slot,
//! `0x004ba348` per character) and the file image stay in guest RAM at their real addresses and
//! layouts; every field is reached through the named offsets below. Calls into code that is
//! still register-level stay whole-lane `call_full` calls by address (same-unit calls included,
//! so the call logs match the generated bodies'). `Bolts_BuildGameBolts` keeps its accumulators
//! (source string length sum and kept-bolt count) and its loop cursors in Rust locals instead of
//! the old guest stack slots.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never
//! make an event due), and stale argument registers for callees that ignore them (the old
//! `BELibrary_GetInstance` call leaves `a0` as the incoming `self`; the builder forwards it
//! whole). The adapters leave the values the old epilogues left in `v0`: the builder returns
//! `self`, the table getters their pointer (or zero), and `Bolts_ReadFile` the last loop result
//! (`0`) or the header-offset / incremented flag word when no entries were relocated. Kernel
//! services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BENEWPLAYER_GET_ALT_CHARACTER: u32 = 0x0014_74c8;
const BENEWPLAYER_GET_CHARACTER: u32 = 0x0014_7488;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d9d0;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_FREE_DB: u32 = 0x0014_d240;
const FILE_GET_PATH_SIZE: u32 = 0x0031_7f60;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const FILE_LOADATZ: u32 = 0x003e_1bb8;
const MEM_COPY: u32 = 0x003e_6574;
const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp-0x1f24`: the bolts data path string pointer (`D_004A11CC`).
const GP_BOLTS_PATH: u32 = 0x1f24;
/// `gp-0x1f08`: the loaded file's first word (`D_004A11E8`).
const GP_BOLTS_FLAGS: u32 = 0x1f08;

/// Allocator tags the old bodies pass to `operator new` (`0x460000 - 0x5a00/0x59d8`).
const NEW_TAG_READ_FILE: u32 = 0x45_a600;
const NEW_TAG_BUILD: u32 = 0x45_a628;

/// `Bolts` DB header fields.
const DB_BUF: u32 = 0x00;
const DB_BOLTS: u32 = 0x04;
const DB_TABLE1: u32 = 0x08;
const DB_TABLE2: u32 = 0x0c;
const DB_TABLE3: u32 = 0x10;
const DB_STRINGS: u32 = 0x14;
const DB_N0: u32 = 0x1c;
const DB_N1: u32 = 0x20;
const DB_N2: u32 = 0x24;
const DB_N3: u32 = 0x28;

/// Bolt entry layout (0x38 bytes).
const BOLT_KEY: u32 = 0x04;
const BOLT_NAME: u32 = 0x14;
const BOLT_SUBNAMES: u32 = 0x18;
const BOLT_NAME28: u32 = 0x28;
const BOLT_NAME2C: u32 = 0x2c;
const BOLT_SCRATCH30: u32 = 0x30;
const BOLT_FLAGS: u32 = 0x34;
const BOLT_STRIDE: u32 = 0x38;
const BOLT_MARK: u32 = 0x80;

/// Character-bolt record layout: key table pointer at `+0x288`, four 4-byte entries from
/// `+0x290`, each with its flags halfword at `+2`.
const RECORD_KEY_TABLE: u32 = 0x288;
const RECORD_ENTRIES: u32 = 0x290;
const RECORD_SLOT_BASE: u32 = 0x004a_6ca8;
const RECORD_SLOT_STRIDE: u32 = 0x9b50;
const RECORD_PLAIN_BASE: u32 = 0x004b_a348;
const RECORD_CHAR_STRIDE: u32 = 0xf88;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

// --- Bolts_GetCharTable3 / Bolts_GetCharTable4 (0x14dc10 / 0x14dc50). -------------------------

/// Entry `i` of the character table `table` (count at `self + i*4 + count`,
/// index at `self + i*4 + index`, table pointer at `self + table`, 8-byte entries).
fn bolts_get_char_table(c: &mut Cpu, this: u32, i: u32, count: u32, index: u32, table: u32) -> u32 {
    let at = this.wrapping_add(i.wrapping_shl(2));
    if (rd32(c, at.wrapping_add(count)) as i32) > 0 {
        let row = rd32(c, at.wrapping_add(index));
        let base = rd32(c, this.wrapping_add(table));
        base.wrapping_add(row.wrapping_shl(3))
    } else {
        0
    }
}

/// `sBoltEntry* Bolts_GetCharTable3(Bolts* self, int i)` (0x14dc10): table at `+0xc`
/// (counts `+0x2fc`, indexes `+0x374`).
pub fn bolts_get_char_table3(c: &mut Cpu, this: u32, i: u32) -> u32 {
    bolts_get_char_table(c, this, i, 0x2fc, 0x374, 0x0c)
}

/// `sBoltEntry* Bolts_GetCharTable4(Bolts* self, int i)` (0x14dc50): table at `+0x10`
/// (counts `+0x3ec`, indexes `+0x464`).
pub fn bolts_get_char_table4(c: &mut Cpu, this: u32, i: u32) -> u32 {
    bolts_get_char_table(c, this, i, 0x3ec, 0x464, 0x10)
}

// --- Bolts_ReadFile (0x14be70). ---------------------------------------------------------------

fn relocate_pointer(c: &mut Cpu, this: u32, at: u32) {
    let offset = rd32(c, at);
    if offset != 0 {
        let strings = rd32(c, this.wrapping_add(DB_STRINGS));
        wr32(c, at, strings.wrapping_add(offset.wrapping_sub(1)));
    }
}

/// `void Bolts_ReadFile(BoltsLib* self)` (0x14be70): query the size of the bolts file at
/// `gp-0x1f24`, allocate it with tag `0x45a600`, load it into `self->buf`, point the DB's tables
/// into the image (two header words, `n0` 0x38-byte entries, `n1` 12-byte rows, `n2` 8-byte rows,
/// `n3` 8-byte rows and a trailing word before the string pool), write the first word to
/// `gp-0x1f08` (incremented when odd), and relocate every entry pointer (`+0x14`, `+0x28`,
/// `+0x2c`, `+0x30` and the four sub-names `+0x18..+0x24`) into the strings. Returns the value
/// the old epilogue left in `v0`.
pub fn bolts_read_file(c: &mut Cpu, this: u32) -> R<u32> {
    let path = c.lw(gp(c).wrapping_sub(GP_BOLTS_PATH));
    let size = call_full(c, FILE_GET_PATH_SIZE, [path, 0, 0, 0, 0, 0, 0, 0])?;
    let buf = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, sx(NEW_TAG_READ_FILE), 0, 0, 0, 0, 0, 0],
    )?;
    let path = c.lw(gp(c).wrapping_sub(GP_BOLTS_PATH));
    wr32(c, this, buf as u32);
    let _ = call_full(c, FILE_LOADATZ, [path, buf, size, 0, 0, 0, 0, 0])?;

    let buf_at = rd32(c, this);
    let word0 = rd32(c, buf_at);
    let flags_at = gp(c).wrapping_sub(GP_BOLTS_FLAGS);
    wr32(c, flags_at, word0);
    let odd = (word0 & 1) != 0;
    let n0_raw = c.lw(buf_at.wrapping_add(4));
    let entries = buf_at.wrapping_add(8);
    wr32(c, this.wrapping_add(DB_BOLTS), entries);
    let n0_mul = BOLT_STRIDE.wrapping_mul(n0_raw as u32);
    wr32(c, this.wrapping_add(DB_N0), n0_raw as u32);

    let at_entries_end = buf_at.wrapping_add(n0_mul);
    let mut off = n0_mul.wrapping_add(0x0c);
    let n1 = c.lw(at_entries_end.wrapping_add(8));
    wr32(c, this.wrapping_add(DB_TABLE1), buf_at.wrapping_add(off));
    let n1_mul = 0x0cu32.wrapping_mul(n1 as u32);
    wr32(c, this.wrapping_add(DB_N1), n1 as u32);

    off = off.wrapping_add(n1_mul);
    let n2 = c.lw(buf_at.wrapping_add(off));
    off = off.wrapping_add(4);
    wr32(c, this.wrapping_add(DB_TABLE2), buf_at.wrapping_add(off));
    let n2_mul = (n2 as u32).wrapping_shl(3);
    wr32(c, this.wrapping_add(DB_N2), n2 as u32);
    off = off.wrapping_add(n2_mul);

    let n3 = c.lw(buf_at.wrapping_add(off));
    off = off.wrapping_add(4);
    wr32(c, this.wrapping_add(DB_TABLE3), buf_at.wrapping_add(off));
    let n3_mul = (n3 as u32).wrapping_shl(3);
    wr32(c, this.wrapping_add(DB_N3), n3 as u32);
    off = off.wrapping_add(n3_mul);

    off = off.wrapping_add(4);
    let strings = buf_at.wrapping_add(off);
    wr32(c, this.wrapping_add(DB_STRINGS), strings);
    let mut final_v0 = if odd {
        let bumped = word0.wrapping_add(1);
        wr32(c, flags_at, bumped);
        bumped
    } else {
        off
    };

    if (n0_raw as i64) > 0 {
        final_v0 = 0;
        let mut idx = 0u32;
        let mut offset = 0u32;
        loop {
            let bolt = rd32(c, this.wrapping_add(DB_BOLTS)).wrapping_add(offset);
            relocate_pointer(c, this, bolt.wrapping_add(BOLT_NAME));
            let bolt = rd32(c, this.wrapping_add(DB_BOLTS)).wrapping_add(offset);
            relocate_pointer(c, this, bolt.wrapping_add(BOLT_NAME28));
            let bolt = rd32(c, this.wrapping_add(DB_BOLTS)).wrapping_add(offset);
            relocate_pointer(c, this, bolt.wrapping_add(BOLT_NAME2C));
            let bolt = rd32(c, this.wrapping_add(DB_BOLTS)).wrapping_add(offset);
            relocate_pointer(c, this, bolt.wrapping_add(BOLT_SCRATCH30));

            let entry_off = idx.wrapping_mul(BOLT_STRIDE);
            idx = idx.wrapping_add(1);
            for j in 0..4u32 {
                let entries = rd32(c, this.wrapping_add(DB_BOLTS));
                let at = entries
                    .wrapping_add(entry_off)
                    .wrapping_add(BOLT_SUBNAMES)
                    .wrapping_add(j.wrapping_shl(2));
                relocate_pointer(c, this, at);
                if j < 3 && event_due(c) {
                    deliver_event_here(c, 0x0014_c008);
                }
            }
            let bound = c.lw(this.wrapping_add(DB_N0));
            if ((idx as i32) as i64) < (bound as i64) {
                offset = idx.wrapping_mul(BOLT_STRIDE);
                if event_due(c) {
                    deliver_event_here(c, 0x0014_bf78);
                }
            } else {
                break;
            }
        }
    }
    Ok(final_v0)
}

// --- Bolts_BuildGameBolts (0x14c7a0). ---------------------------------------------------------

fn bgb_strlen_add(c: &mut Cpu, strings_len: &mut u32, name: u64) -> R<()> {
    let next = strings_len.wrapping_add(1);
    let len = call_full(c, STRLEN, [name, 0, 0, 0, 0, 0, 0, 0])?;
    *strings_len = next.wrapping_add(len as u32);
    Ok(())
}

fn bgb_names(c: &mut Cpu, strings_len: &mut u32, bolt: u32, head: u32) -> R<()> {
    let mut at = bolt.wrapping_add(BOLT_SUBNAMES);
    for j in 0..4u32 {
        let name = c.lw(at);
        if name != 0 {
            bgb_strlen_add(c, strings_len, name)?;
        }
        if j < 3 && event_due(c) {
            deliver_event_here(c, head);
        }
        at = at.wrapping_add(4);
    }
    Ok(())
}

fn bgb_tail(
    c: &mut Cpu,
    strings_len: &mut u32,
    kept: &mut u32,
    next_kept: u32,
    bolt: u32,
) -> R<()> {
    let name2c = c.lw(bolt.wrapping_add(BOLT_NAME2C));
    if name2c != 0 {
        bgb_strlen_add(c, strings_len, name2c)?;
    }
    let name28 = c.lw(bolt.wrapping_add(BOLT_NAME28));
    if name28 != 0 {
        bgb_strlen_add(c, strings_len, name28)?;
    }
    let flags = rd32(c, bolt.wrapping_add(BOLT_FLAGS));
    *kept = next_kept;
    wr32(c, bolt.wrapping_add(BOLT_FLAGS), flags | BOLT_MARK);
    Ok(())
}

fn bgb_entry(c: &mut Cpu, base: u32, bolt: u32) -> u32 {
    let key = c.lh(bolt.wrapping_add(BOLT_KEY)) as u32;
    let table = rd32(c, base.wrapping_add(RECORD_KEY_TABLE));
    let index = c.lh(table.wrapping_add(key.wrapping_shl(1))) as i32;
    if index < 0 {
        0
    } else {
        base.wrapping_add(RECORD_ENTRIES)
            .wrapping_add((index as u32).wrapping_shl(2))
    }
}

fn bgb_tally(c: &mut Cpu, strings_len: &mut u32, kept: &mut u32, bolt: u32, head: u32) -> R<()> {
    let next_kept = kept.wrapping_add(1);
    bgb_names(c, strings_len, bolt, head)?;
    bgb_tail(c, strings_len, kept, next_kept, bolt)
}

fn bgb_pass1_low(
    c: &mut Cpu,
    strings_len: &mut u32,
    kept: &mut u32,
    self_arg: u64,
    slot: u32,
    char_full: u64,
) -> R<()> {
    let bolts = call_full(
        c,
        BOLTS_GET_CHAR_BOLTS,
        [self_arg, char_full, 0, 0, 0, 0, 0, 0],
    )? as u32;
    let count_raw = call_full(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        [self_arg, char_full, 0, 0, 0, 0, 0, 0],
    )?;
    let count = sx(count_raw as u32) as i64;
    let record_base = RECORD_SLOT_BASE
        .wrapping_add(RECORD_SLOT_STRIDE.wrapping_mul(slot))
        .wrapping_add(RECORD_CHAR_STRIDE.wrapping_mul(char_full as u32));
    if count <= 0 {
        return Ok(());
    }
    let mut idx = 0u32;
    let mut bolt = bolts;
    loop {
        let flags = rd32(c, bolt.wrapping_add(BOLT_FLAGS));
        let marked = (flags & BOLT_MARK) != 0;
        let next_idx = idx.wrapping_add(1);
        let next_bolt = bolt.wrapping_add(BOLT_STRIDE);
        if !marked {
            let entry = bgb_entry(c, record_base, bolt);
            let check = c.lhu(entry.wrapping_add(2)) as u32;
            let plain = (flags & 0x0f00) == 0;
            if !plain {
                if (check & 0x10) != 0 || (check & 0x2) == 0 {
                    let name = c.lw(bolt.wrapping_add(BOLT_NAME));
                    if name != 0 {
                        bgb_strlen_add(c, strings_len, name)?;
                    }
                    bgb_tally(c, strings_len, kept, bolt, 0x0014_c9b0)?;
                }
            } else if (check & 0x10) != 0 {
                bgb_tally(c, strings_len, kept, bolt, 0x0014_c9f8)?;
            }
        }
        idx = next_idx;
        bolt = next_bolt;
        if !((sx(idx) as i64) < count) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0014_c8e8);
        }
    }
    Ok(())
}

fn bgb_pass1_high(
    c: &mut Cpu,
    strings_len: &mut u32,
    kept: &mut u32,
    self_arg: u64,
    char_full: u64,
) -> R<()> {
    let diff = sx((char_full as u32).wrapping_sub(10));
    if diff < 0x14 {
        let bolts = call_full(
            c,
            BOLTS_GET_CHAR_BOLTS,
            [self_arg, char_full, 0, 0, 0, 0, 0, 0],
        )? as u32;
        let count_raw = call_full(
            c,
            BOLTS_GET_CHAR_BOLT_COUNT,
            [self_arg, char_full, 0, 0, 0, 0, 0, 0],
        )?;
        let count = sx(count_raw as u32) as i64;
        if (count_raw as i64) > 0 {
            let mut idx = 0u32;
            let mut bolt = bolts;
            loop {
                let byte = c.lbu(bolt.wrapping_add(BOLT_FLAGS)) as u32;
                let next_idx = idx.wrapping_add(1);
                let next_bolt = bolt.wrapping_add(BOLT_STRIDE);
                if (byte >> 7) == 0 {
                    bgb_tally(c, strings_len, kept, bolt, 0x0014_cad8)?;
                }
                idx = next_idx;
                bolt = next_bolt;
                if !((sx(idx) as i64) < count) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0014_cab8);
                }
            }
        }
    }
    Ok(())
}

fn bgb_pass2(c: &mut Cpu, strings_len: &mut u32, kept: &mut u32, self_arg: u64) -> R<()> {
    let mut ch = 0u32;
    loop {
        let record_base = RECORD_PLAIN_BASE.wrapping_add(RECORD_CHAR_STRIDE.wrapping_mul(ch));
        let char_arg = sx(ch);
        let bolts = call_full(
            c,
            BOLTS_GET_CHAR_BOLTS,
            [self_arg, char_arg, 0, 0, 0, 0, 0, 0],
        )? as u32;
        let count_raw = call_full(
            c,
            BOLTS_GET_CHAR_BOLT_COUNT,
            [self_arg, char_arg, 0, 0, 0, 0, 0, 0],
        )?;
        let count = sx(count_raw as u32) as i64;
        if (count_raw as i64) > 0 {
            let mut idx = 0u32;
            let mut bolt = bolts;
            loop {
                let byte = c.lbu(bolt.wrapping_add(BOLT_FLAGS)) as u32;
                let next_idx = idx.wrapping_add(1);
                let next_bolt = bolt.wrapping_add(BOLT_STRIDE);
                if (byte >> 7) == 0 {
                    let entry = bgb_entry(c, record_base, bolt);
                    let rec_flags = c.lhu(entry.wrapping_add(2)) as u32;
                    if (rec_flags & 0x10) != 0 {
                        bgb_tally(c, strings_len, kept, bolt, 0x0014_cc18)?;
                    }
                }
                idx = next_idx;
                bolt = next_bolt;
                if !((sx(idx) as i64) < count) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0014_cbb0);
                }
            }
        }
        let next_ch = ch.wrapping_add(1);
        if (sx(next_ch) as i64) < 10 {
            ch = next_ch;
            if event_due(c) {
                deliver_event_here(c, 0x0014_cb68);
            }
        } else {
            break;
        }
    }
    Ok(())
}

fn bgb_pass3(c: &mut Cpu, strings_len: &mut u32, kept: &mut u32, self_arg: u64) -> R<()> {
    let mut ch = 10u32;
    loop {
        let char_arg = sx(ch);
        let bolts = call_full(
            c,
            BOLTS_GET_CHAR_BOLTS,
            [self_arg, char_arg, 0, 0, 0, 0, 0, 0],
        )? as u32;
        let count_raw = call_full(
            c,
            BOLTS_GET_CHAR_BOLT_COUNT,
            [self_arg, char_arg, 0, 0, 0, 0, 0, 0],
        )?;
        let count = sx(count_raw as u32) as i64;
        if (count_raw as i64) > 0 {
            let mut idx = 0u32;
            let mut bolt = bolts;
            loop {
                let byte = c.lbu(bolt.wrapping_add(BOLT_FLAGS)) as u32;
                let next_idx = idx.wrapping_add(1);
                let next_bolt = bolt.wrapping_add(BOLT_STRIDE);
                if (byte >> 7) == 0 {
                    bgb_tally(c, strings_len, kept, bolt, 0x0014_ccf8)?;
                }
                idx = next_idx;
                bolt = next_bolt;
                if !((sx(idx) as i64) < count) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0014_ccd8);
                }
            }
        }
        let next_ch = ch.wrapping_add(1);
        if (sx(next_ch) as i64) < 30 {
            ch = next_ch;
            if event_due(c) {
                deliver_event_here(c, 0x0014_cca8);
            }
        } else {
            break;
        }
    }
    Ok(())
}

fn bgb_copy_string(c: &mut Cpu, cursor: u32, name: u64) -> R<()> {
    let _ = call_full(c, STRCPY, [sx(cursor), name, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `strcpy(cursor, name)`, store the cursor into `dst`, re-read `name` from `name_addr` for
/// `strlen`, and advance the cursor past the copied string (the old sequence).
fn bgb_copy_named(c: &mut Cpu, cursor: &mut u32, dst: u32, name_addr: u32, name: u64) -> R<()> {
    bgb_copy_string(c, *cursor, name)?;
    wr32(c, dst, *cursor);
    let again = c.lw(name_addr);
    let len = call_full(c, STRLEN, [again, 0, 0, 0, 0, 0, 0, 0])?;
    *cursor = (*cursor).wrapping_add((len as u32).wrapping_add(1));
    Ok(())
}

fn bgb_pass4(c: &mut Cpu, self_: u32, strings_len: u32, kept: u32, n2_word: u32) -> R<()> {
    let n2_bytes = sx(n2_word.wrapping_shl(3));
    let alloc_size = sx(BOLT_STRIDE
        .wrapping_mul(kept)
        .wrapping_add(strings_len)
        .wrapping_add(n2_bytes as u32));
    let new_block = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [alloc_size, sx(NEW_TAG_BUILD), 0, 0, 0, 0, 0, 0],
    )? as u32;
    let table2_dst = new_block.wrapping_add(BOLT_STRIDE.wrapping_mul(kept));
    let strings_ptr = table2_dst.wrapping_add(n2_bytes as u32);
    let mut cursor = strings_ptr;
    let old_n0 = c.lw(self_.wrapping_add(DB_N0));
    let mut old_ptr = rd32(c, self_.wrapping_add(DB_BOLTS));
    let mut old_index = 0u32;
    let mut new_index = 0u32;

    if (old_n0 as i64) > 0 {
        loop {
            let byte = c.lbu(old_ptr.wrapping_add(BOLT_FLAGS)) as u32;
            let next_old_index = old_index.wrapping_add(1);
            let next_old_ptr = old_ptr.wrapping_add(BOLT_STRIDE);
            if (byte >> 7) != 0 {
                let dst = new_block.wrapping_add(BOLT_STRIDE.wrapping_mul(new_index));
                let old = old_ptr;
                c.ldl(3, old.wrapping_add(0x7));
                c.ldr(3, old);
                c.ldl(5, old.wrapping_add(0xf));
                c.ldr(5, old.wrapping_add(0x8));
                c.ldl(6, old.wrapping_add(0x17));
                c.ldr(6, old.wrapping_add(0x10));
                c.ldl(7, old.wrapping_add(0x1f));
                c.ldr(7, old.wrapping_add(0x18));
                c.sdl(3, dst.wrapping_add(0x7));
                c.sdr(3, dst);
                c.sdl(5, dst.wrapping_add(0xf));
                c.sdr(5, dst.wrapping_add(0x8));
                c.sdl(6, dst.wrapping_add(0x17));
                c.sdr(6, dst.wrapping_add(0x10));
                c.sdl(7, dst.wrapping_add(0x1f));
                c.sdr(7, dst.wrapping_add(0x18));
                c.ldl(3, old.wrapping_add(0x27));
                c.ldr(3, old.wrapping_add(0x20));
                c.ldl(5, old.wrapping_add(0x2f));
                c.ldr(5, old.wrapping_add(0x28));
                c.ldl(6, old.wrapping_add(0x37));
                c.ldr(6, old.wrapping_add(0x30));
                c.sdl(3, dst.wrapping_add(0x27));
                c.sdr(3, dst.wrapping_add(0x20));
                c.sdl(5, dst.wrapping_add(0x2f));
                c.sdr(5, dst.wrapping_add(0x28));
                c.sdl(6, dst.wrapping_add(0x37));
                c.sdr(6, dst.wrapping_add(0x30));

                let copied_flags = rd32(c, dst.wrapping_add(BOLT_FLAGS));
                wr32(c, dst.wrapping_add(BOLT_FLAGS), copied_flags & !BOLT_MARK);
                let src_flags = rd32(c, old_ptr.wrapping_add(BOLT_FLAGS));
                if (src_flags & 0x0f00) != 0 {
                    let name = c.lw(old_ptr.wrapping_add(BOLT_NAME));
                    if name != 0 {
                        bgb_copy_named(
                            c,
                            &mut cursor,
                            dst.wrapping_add(BOLT_NAME),
                            old_ptr.wrapping_add(BOLT_NAME),
                            name,
                        )?;
                    }
                } else {
                    wr32(c, dst.wrapping_add(BOLT_NAME), 0);
                }

                let next_kept = new_index.wrapping_add(1);
                let mut sub_dst = dst.wrapping_add(BOLT_SUBNAMES);
                let mut sub_src = old_ptr.wrapping_add(BOLT_SUBNAMES);
                for j in 0..4u32 {
                    let name = c.lw(sub_src);
                    if name != 0 {
                        bgb_copy_named(c, &mut cursor, sub_dst, sub_src, name)?;
                    }
                    sub_dst = sub_dst.wrapping_add(4);
                    sub_src = sub_src.wrapping_add(4);
                    if j < 3 && event_due(c) {
                        deliver_event_here(c, 0x0014_cf18);
                    }
                }

                let name2c = c.lw(old_ptr.wrapping_add(BOLT_NAME2C));
                if name2c != 0 {
                    bgb_copy_named(
                        c,
                        &mut cursor,
                        dst.wrapping_add(BOLT_NAME2C),
                        old_ptr.wrapping_add(BOLT_NAME2C),
                        name2c,
                    )?;
                }
                let name28 = c.lw(old_ptr.wrapping_add(BOLT_NAME28));
                if name28 != 0 {
                    bgb_copy_named(
                        c,
                        &mut cursor,
                        dst.wrapping_add(BOLT_NAME28),
                        old_ptr.wrapping_add(BOLT_NAME28),
                        name28,
                    )?;
                }
                wr32(c, dst.wrapping_add(BOLT_SCRATCH30), 0);
                new_index = next_kept;
                old_index = next_old_index;
            } else {
                old_index = next_old_index;
            }
            old_ptr = next_old_ptr;
            let bound = c.lw(self_.wrapping_add(DB_N0));
            if !(((old_index as i32) as i64) < (bound as i64)) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0014_cde0);
            }
        }
    }

    if (n2_word as i32 as i64) > 0 {
        let table2_src = rd32(c, self_.wrapping_add(DB_TABLE2));
        let n2_again = rd32(c, self_.wrapping_add(DB_N2));
        let len = sx(n2_again.wrapping_shl(3));
        let _ = call_full(
            c,
            MEM_COPY,
            [sx(table2_dst), sx(table2_src), len, 0, 0, 0, 0, 0],
        )?;
    }

    let _ = call_full(c, BOLTS_FREE_DB, [sx(self_), 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, self_.wrapping_add(DB_BOLTS), new_block);
    wr32(c, self_.wrapping_add(DB_N0), kept);
    wr32(c, self_.wrapping_add(DB_N2), n2_word);
    wr32(c, self_.wrapping_add(DB_STRINGS), strings_ptr);
    wr32(c, self_.wrapping_add(DB_BUF), new_block);
    wr32(c, self_.wrapping_add(DB_TABLE2), table2_dst);
    Ok(())
}

/// `void Bolts_BuildGameBolts(Bolts* self)` (0x14c7a0): rebuild the game bolt database:
/// clear every bolt's 0x80 mark; tally the qualifying bolts for the two rider slots (pass 1),
/// characters 0..9 (pass 2) and 10..29 (pass 3), summing their string lengths and setting
/// their marks; then allocate one block (`0x38 * kept + strings + 8 * n2`), copy the marked
/// bolts and their strings, copy table 2, free the old DB and install the new pointers.
/// Leaves `self` (sign-extended) in `v0`.
pub fn bolts_build_game_bolts(c: &mut Cpu, this: u64) -> R<u32> {
    let self_ = this as u32;
    let self_arg = sx(self_);
    let mut strings_len = 0u32;
    let mut kept = 0u32;

    let instance = call_full(c, BELIBRARY_GET_INSTANCE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let iface_raw = call_full(c, BELIBRARY_GET_INTERFACE, [instance, 1, 0, 0, 0, 0, 0, 0])?;
    let iface_arg = sx(iface_raw as u32);
    let n2_word = rd32(c, self_.wrapping_add(DB_N2));

    let n0_raw = c.lw(self_.wrapping_add(DB_N0));
    if (n0_raw as i64) > 0 {
        let mut idx = 0u32;
        let mut offset = 0u32;
        loop {
            let next = idx.wrapping_add(1);
            let bolts = rd32(c, self_.wrapping_add(DB_BOLTS));
            let bolt = bolts.wrapping_add(offset);
            let flags = rd32(c, bolt.wrapping_add(BOLT_FLAGS));
            wr32(c, bolt.wrapping_add(BOLT_FLAGS), flags & !BOLT_MARK);
            let bound = c.lw(self_.wrapping_add(DB_N0));
            let more = ((next as i32) as i64) < (bound as i64);
            idx = next;
            offset = offset.wrapping_add(BOLT_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0014_c810);
            }
        }
    }

    let mut slot = 0u32;
    loop {
        let slot_arg = sx(slot);
        let alt = call_full(
            c,
            BENEWPLAYER_GET_ALT_CHARACTER,
            [iface_arg, slot_arg, 0, 0, 0, 0, 0, 0],
        )?;
        let mut char_full = alt;
        let alt_ok = sx((char_full as u32).wrapping_sub(10)) < 0x14;
        let low = if alt_ok {
            char_full < 10
        } else {
            char_full = call_full(
                c,
                BENEWPLAYER_GET_CHARACTER,
                [iface_arg, slot_arg, 0, 0, 0, 0, 0, 0],
            )?;
            char_full < 10
        };
        if low {
            bgb_pass1_low(c, &mut strings_len, &mut kept, self_arg, slot, char_full)?;
        } else {
            bgb_pass1_high(c, &mut strings_len, &mut kept, self_arg, char_full)?;
        }
        slot = slot.wrapping_add(1);
        if !((slot as i64) < 2) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0014_c858);
        }
    }

    bgb_pass2(c, &mut strings_len, &mut kept, self_arg)?;
    bgb_pass3(c, &mut strings_len, &mut kept, self_arg)?;
    bgb_pass4(c, self_, strings_len, kept, n2_word)?;
    Ok(self_)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bolts_build_game_bolts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = bolts_build_game_bolts(c, this);
    done_u32(c, ra, r);
}

fn a_bolts_get_char_table3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let i = arg(c, 1);
    let r = bolts_get_char_table3(c, this, i);
    done_u32(c, ra, Ok(r));
}

fn a_bolts_get_char_table4(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let i = arg(c, 1);
    let r = bolts_get_char_table4(c, this, i);
    done_u32(c, ra, Ok(r));
}

fn a_bolts_read_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = bolts_read_file(c, this);
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_c7a0,
        a_bolts_build_game_bolts,
        "Bolts_BuildGameBolts",
    ),
    (0x0014_dc10, a_bolts_get_char_table3, "Bolts_GetCharTable3"),
    (0x0014_dc50, a_bolts_get_char_table4, "Bolts_GetCharTable4"),
    (0x0014_be70, a_bolts_read_file, "Bolts_ReadFile"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv`
    /// row `belibrary_3`).
    const GATE: u32 = DATA + 0x3230;
    const MAGIC: u32 = 0x5e23_0024;

    // Private fixture range: DATA + 0xfc_0000 .. DATA + 0x100_0000.
    const F: u32 = DATA + 0xfc_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x200;
    const DB: u32 = F + 0x400;
    const PATH: u32 = F + 0x600;
    const IMAGE: u32 = F + 0x1000;
    const NEW_BLOCK: u32 = F + 0x4000;
    const STRINGS: u32 = F + 0x9000;
    const TABLE2: u32 = F + 0x9200;
    const KEY_TABLE: u32 = F + 0x9300;
    const BOLTS_OLD: u32 = F + 0x10000;
    const CHAR_COUNTS: u32 = F + 0x12000;
    const CHAR_BOLT_PTRS: u32 = F + 0x12080;

    // CFG words.
    const CFG_SIZE_LO: u32 = 0x00;
    const CFG_SIZE_HI: u32 = 0x04;
    const CFG_NEW_LO: u32 = 0x08;
    const CFG_NEW_HI: u32 = 0x0c;
    const CFG_GET_INSTANCE_LO: u32 = 0x10;
    const CFG_GET_INSTANCE_HI: u32 = 0x14;
    const CFG_GET_IFACE_LO: u32 = 0x18;
    const CFG_GET_IFACE_HI: u32 = 0x1c;
    const CFG_SLOT_ALT: u32 = 0x20; // two signed bytes
    const CFG_SLOT_CHAR: u32 = 0x24; // two signed bytes
    const CFG_CALLS: u32 = 0x28;
    const CFG_UNWIND_AT: u32 = 0x2c;
    const NEVER: u32 = 0xffff_ffff;

    // Fixture objects.
    const LIB_FIX: u32 = F + 0x300;
    const IFACE_FIX: u32 = F + 0x320;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn clear_cfg(c: &mut Cpu) {
        for i in 0..(0x40u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put64(c, RESULT, 0);
    }

    fn should_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        n == c.bus.read32(CFG + CFG_UNWIND_AT)
    }

    fn unwind(c: &mut Cpu) {
        c.pc = 0xdead_0000;
    }

    /// Gated fake callees: each answers only while the machine's gate word is this module's
    /// magic, otherwise falls back to the previous override.
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let lo = c.bus.read32(CFG + CFG_GET_INSTANCE_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_GET_INSTANCE_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let lo = c.bus.read32(CFG + CFG_GET_IFACE_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_GET_IFACE_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_alt_character s01 OVERRIDE_001474C8 f_001474c8__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let slot = c.g[A1][0] as u32;
            let v = if slot < 2 {
                c.bus.read8(CFG + CFG_SLOT_ALT + slot) as i8 as i32
            } else {
                0
            };
            c.g[V0][0] = sx(v as u32);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_character s01 OVERRIDE_00147488 f_00147488__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let slot = c.g[A1][0] as u32;
            let v = if slot < 2 {
                c.bus.read8(CFG + CFG_SLOT_CHAR + slot) as i8 as i32
            } else {
                0
            };
            c.g[V0][0] = sx(v as u32);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_char_bolts s01 OVERRIDE_0014D9D0 f_0014d9d0__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let ch = c.g[A1][0] as u32;
            let ptr = if ch < 30 {
                c.bus.read32(CHAR_BOLT_PTRS + 4 * ch)
            } else {
                BOLTS_OLD
            };
            c.g[V0][0] = sx(ptr);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_char_bolt_count s01 OVERRIDE_0014D988 f_0014d988__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let ch = c.g[A1][0] as u32;
            let count = if ch < 30 { c.bus.read32(CHAR_COUNTS + 4 * ch) } else { 0 };
            c.g[V0][0] = sx(count);
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_db s01 OVERRIDE_0014D240 f_0014d240__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            c.pc = c.g[RA][0] as u32;
        };
        fake_file_size s10 OVERRIDE_00317F60 f_00317f60__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let lo = c.bus.read32(CFG + CFG_SIZE_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_SIZE_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let lo = c.bus.read32(CFG + CFG_NEW_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_NEW_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_file_load s14 OVERRIDE_003E1BB8 f_003e1bb8__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_memcpy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            let mut i = 0u32;
            while i < n && i < 0x40000 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                i += 1;
            }
            c.g[V0][0] = sx(dst);
            c.pc = c.g[RA][0] as u32;
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            while i < 0x2000 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                i += 1;
                if b == 0 {
                    break;
                }
            }
            c.g[V0][0] = sx(dst);
            c.pc = c.g[RA][0] as u32;
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            if should_unwind(c) { unwind(c); return; }
            let src = c.g[A0][0] as u32;
            let mut n = 0u32;
            while n < 0x2000 && c.bus.read8(src.wrapping_add(n)) != 0 {
                n += 1;
            }
            c.g[V0][0] = sx(n);
            c.pc = c.g[RA][0] as u32;
        };
    }

    // --- Bolts_GetCharTable3 / Bolts_GetCharTable4. --------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel map and no skipped ranges). Branches reached:
    // count zero, positive (index*8 added to the table pointer) and negative; high bits in `self`
    // and index ignored by the 32-bit address/shift; both table entry points. Not reached: none.

    fn old_ct3(c: &mut Cpu) {
        ssx3_ee::s01::f_0014dc10__generated(c);
        put64(c, RESULT, c.g[V0][0]);
    }

    fn new_ct3(c: &mut Cpu) {
        a_bolts_get_char_table3(c);
        put64(c, RESULT, c.g[V0][0]);
    }

    fn old_ct4(c: &mut Cpu) {
        ssx3_ee::s01::f_0014dc50__generated(c);
        put64(c, RESULT, c.g[V0][0]);
    }

    fn new_ct4(c: &mut Cpu) {
        a_bolts_get_char_table4(c);
        put64(c, RESULT, c.g[V0][0]);
    }

    fn table_setup(c: &mut Cpu, seed: u32, count: u32, index: u32, table: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ count as u64, 0);
        clear_cfg(c);
        fill(c, &mut r, F + 0x1000, 0x400 / 4);
        let me = F + 0x1040;
        let i = r.next_u32() % 8;
        c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
        c.g[A1][0] = (r.next_u32() as u64) << 32 | i as u64;
        let n = match seed % 4 {
            0 => 0,
            1 => 1 + r.next_u32() % 5,
            2 => 0u32.wrapping_sub(1 + (r.next_u32() % 5)),
            _ => r.next_u32(),
        };
        put32(c, me + 4 * i + count, n);
        put32(c, me + 4 * i + index, r.next_u32() % 100);
        put32(c, me + table, F + 0x2000 + 8 * (r.next_u32() % 16));
    }

    #[test]
    fn bolts_get_char_table3_boundary() {
        fakes::boundary_mapped(
            old_ct3,
            new_ct3,
            96,
            &|c, seed| {
                c.pc = 0x0014_dc10;
                table_setup(c, seed, 0x2fc, 0x374, 0x0c)
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn bolts_get_char_table4_boundary() {
        fakes::boundary_mapped(
            old_ct4,
            new_ct4,
            96,
            &|c, seed| {
                c.pc = 0x0014_dc50;
                table_setup(c, seed, 0x3ec, 0x464, 0x10)
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_ReadFile. ------------------------------------------------------------------------
    // Branches reached: path size query, allocation with tag 0x45a600, buffer load with the whole
    // size lane, first-word global write (odd and even, increment path), n0 = 0 and 1..3 with
    // every relocated entry pointer zero/nonzero, four sub-name pointers zero/nonzero, n1/n2/n3
    // counts 0..2, and an unwind out of each call. Not reached: event back-edge delivery (the
    // 60 Hz fixtures never make an event due).

    fn old_read(c: &mut Cpu) {
        ssx3_ee::s01::f_0014be70__generated(c);
    }

    fn new_read(c: &mut Cpu) {
        a_bolts_read_file(c);
    }

    #[test]
    fn bolts_read_file_boundary() {
        fakes::boundary(old_read, new_read, 64, &|c, seed| {
            c.pc = 0x0014_be70;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14be70, 0);
            clear_cfg(c);
            arm(c);
            let this = DB;
            put32(c, CFG + CFG_SIZE_LO, r.next_u32());
            put32(c, CFG + CFG_SIZE_HI, (high_bits(&mut r, seed) >> 32) as u32);
            put32(c, CFG + CFG_NEW_LO, IMAGE);
            put32(
                c,
                CFG + CFG_NEW_HI,
                (high_bits(&mut r, seed.wrapping_add(1)) >> 32) as u32,
            );
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 8 == 5 { seed % 3 } else { NEVER },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            put32(c, GAME_GP.wrapping_sub(GP_BOLTS_PATH), PATH);
            for (i, b) in b"data.bin\0".iter().enumerate() {
                c.bus.write8(PATH + i as u32, *b);
            }
            fill(c, &mut r, IMAGE, 0x400 / 4);
            let n0 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 3,
            };
            let mut at = IMAGE;
            let flags = (r.next_u32() & !1) | (seed & 1);
            put32(c, at, flags);
            put32(c, at + 4, n0);
            at += 8;
            for e in 0..n0 {
                for k in 0..14u32 {
                    let v = if (k + e) % 5 == 0 || r.next_u32() % 3 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 0x40
                    };
                    put32(c, at + 4 * k, v);
                }
                at += 0x38;
            }
            for row in [12u32, 8, 8] {
                let n = r.next_u32() % 3;
                put32(c, at, n);
                at += 4;
                for k in 0..n * row / 4 {
                    put32(c, at + 4 * k, r.next_u32());
                }
                at += n * row;
            }
            put32(c, at, r.next_u32());
        });
    }

    // --- Bolts_BuildGameBolts. ------------------------------------------------------------------
    // Branches reached: the clear-mark loop and its n0 = 0 skip; both rider slots with alt
    // in-range/high, low character, high character and out-of-range character; pass 1 low
    // (marked/unmarked, name-class bits 0, 0x100, 0x200, 0x400, 0x800, combination, record entry
    // negative and positive, record flags bit 0x10 set/clear and bit 0x2 set/clear, +0x14 name
    // zero/nonzero, sub-name and tail pointers zero/nonzero), pass 1 high, pass 2 and pass 3
    // (count zero and positive, marked/unmarked, record bit 0x10 set/clear, names and tail), and
    // pass 4 (empty and non-empty old DB, copied and skipped bolts, name classes, all sub/tail
    // pointers, table-2 copy with n2 = 0 and 1..3, free call and final DB stores), plus an unwind
    // out of each fake callee. Not reached: event back-edge delivery (the 60 Hz fixtures never
    // make an event due).

    fn old_build(c: &mut Cpu) {
        ssx3_ee::s01::f_0014c7a0__generated(c);
    }

    fn new_build(c: &mut Cpu) {
        a_bolts_build_game_bolts(c);
    }

    fn record(c: &mut Cpu, r: &mut Rng, base: u32) {
        put32(c, base + RECORD_KEY_TABLE, KEY_TABLE);
        for i in 0..4u32 {
            let mut flags = r.next_u32() as u16 & 0xff00;
            if r.next_u32() % 2 == 0 {
                flags |= 0x10;
            }
            if r.next_u32() % 2 == 0 {
                flags |= 0x2;
            }
            put16(c, base + RECORD_ENTRIES + 4 * i + 2, flags);
        }
    }

    #[test]
    fn bolts_build_game_bolts_boundary() {
        fakes::boundary(old_build, new_build, 96, &|c, seed| {
            c.pc = 0x0014_c7a0;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14c7a0, 0);
            clear_cfg(c);
            arm(c);
            // Fixture objects and strings.
            fill(c, &mut r, NEW_BLOCK, 0x3000 / 4);
            fill(c, &mut r, BOLTS_OLD, 0x1000 / 4);
            fill(c, &mut r, TABLE2, 0x100 / 4);
            for k in 0..8u32 {
                let len = r.next_u32() % 13;
                for i in 0..len {
                    c.bus
                        .write8(STRINGS + 0x20 * k + i, b'a' + (r.next_u32() % 26) as u8);
                }
                c.bus.write8(STRINGS + 0x20 * k + len, 0);
            }
            for k in 0..8u32 {
                let v = [-1i16, 0, 1, 2, 3, 0, -1, 2][k as usize];
                put16(c, KEY_TABLE + 2 * k, v as u16);
            }
            for slot in 0..2u32 {
                for ch in 0..10u32 {
                    record(
                        c,
                        &mut r,
                        RECORD_SLOT_BASE + slot * RECORD_SLOT_STRIDE + ch * RECORD_CHAR_STRIDE,
                    );
                }
            }
            for ch in 0..10u32 {
                record(c, &mut r, RECORD_PLAIN_BASE + ch * RECORD_CHAR_STRIDE);
            }

            // The rider slots' characters: low+alternate, low/none, high/none, out of range.
            let mut alts = [0u8, 0];
            let mut chars = [0u8, 0];
            for slot in 0..2u32 {
                let mode = (seed >> (2 * slot)) % 4;
                let (ch, alt): (i8, i8) = if seed % 8 == 1 {
                    (0, -1)
                } else {
                    match mode {
                        0 => (r.next_u32() as i8 % 10, 10 + (r.next_u32() % 20) as i8),
                        1 => ((r.next_u32() % 10) as i8, -1),
                        2 => (10 + (r.next_u32() % 20) as i8, -1),
                        _ => (if r.next_u32() % 2 == 0 { 40 } else { -1 }, 35),
                    }
                };
                chars[slot as usize] = ch as u8;
                alts[slot as usize] = alt as u8;
            }
            put32(
                c,
                CFG + CFG_SLOT_ALT,
                (alts[0] as u32) | ((alts[1] as u32) << 8),
            );
            put32(
                c,
                CFG + CFG_SLOT_CHAR,
                (chars[0] as u32) | ((chars[1] as u32) << 8),
            );

            // The bolts and per-character lists. Some seeds use an empty DB.
            let empty = seed % 16 == 0;
            let mut n = 0u32;
            for ch in 0..30u32 {
                let cnt = if empty {
                    0
                } else if r.next_u32() % 4 == 0 {
                    0
                } else {
                    r.next_u32() % 3
                };
                put32(c, CHAR_COUNTS + 4 * ch, cnt);
                put32(c, CHAR_BOLT_PTRS + 4 * ch, BOLTS_OLD + BOLT_STRIDE * n);
                put32(c, DB + 0x2c + 4 * ch, cnt);
                put32(c, DB + 0xa4 + 4 * ch, n);
                n += cnt;
            }
            if !empty && n == 0 {
                put32(c, CHAR_COUNTS, 1);
                put32(c, DB + 0x2c, 1);
                n = 1;
            }
            if !empty {
                n += r.next_u32() % 3;
            }
            for ch in 30..32u32 {
                put32(c, CHAR_COUNTS + 4 * ch, 0);
                put32(c, CHAR_BOLT_PTRS + 4 * ch, BOLTS_OLD);
            }
            let classes = [0u32, 0, 0, 0x100, 0x200, 0x400, 0x800, 0x300, 0xf00];
            for i in 0..n {
                let b = BOLTS_OLD + BOLT_STRIDE * i;
                put16(c, b + BOLT_KEY, (r.next_u32() % 8) as u16);
                let mut flags = r.next_u32() & 0x7f;
                if r.next_u32() % 3 == 0 {
                    flags |= 0x80;
                }
                flags |= classes[((i + seed) as usize) % classes.len()];
                put32(c, b + BOLT_FLAGS, flags);
                for off in [
                    BOLT_NAME,
                    BOLT_SUBNAMES,
                    BOLT_SUBNAMES + 4,
                    BOLT_SUBNAMES + 8,
                    BOLT_SUBNAMES + 12,
                    BOLT_NAME28,
                    BOLT_NAME2C,
                ] {
                    let p = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        STRINGS + 0x20 * (r.next_u32() % 8)
                    };
                    put32(c, b + off, p);
                }
                put32(c, b + BOLT_SCRATCH30, r.next_u32());
            }
            let n2 = [0u32, 1, 2, 3][(seed % 4) as usize];
            for i in 0..n2 * 2 {
                put32(c, TABLE2 + 4 * i, r.next_u32());
            }
            put32(c, DB + DB_BUF, 0);
            put32(c, DB + DB_BOLTS, BOLTS_OLD);
            put32(c, DB + DB_TABLE2, TABLE2);
            put32(c, DB + DB_STRINGS, 0);
            put32(c, DB + 0x18, 0);
            put32(c, DB + DB_N0, n);
            put32(c, DB + DB_N2, n2);

            // Fake callee answers.
            put32(c, CFG + CFG_GET_INSTANCE_LO, LIB_FIX);
            put32(
                c,
                CFG + CFG_GET_INSTANCE_HI,
                (high_bits(&mut r, seed) >> 32) as u32,
            );
            put32(c, CFG + CFG_GET_IFACE_LO, IFACE_FIX);
            put32(
                c,
                CFG + CFG_GET_IFACE_HI,
                (high_bits(&mut r, seed.wrapping_add(2)) >> 32) as u32,
            );
            put32(c, CFG + CFG_NEW_LO, NEW_BLOCK + 0x40 * (seed % 4));
            put32(c, CFG + CFG_NEW_HI, 0);
            put32(
                c,
                CFG + CFG_UNWIND_AT,
                if seed % 13 == 5 { seed % 40 } else { NEVER },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
        });
    }
}
