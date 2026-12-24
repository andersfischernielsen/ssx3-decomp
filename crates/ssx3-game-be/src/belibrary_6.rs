//! `belibrary_6` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-belibrary-6`): the bolt child-table builder, the bolt child/category
//! queries, the key-table lookups and the three bolt-field setters from
//! `src/be/belibrary.cpp`.
//!
//! The bolt database (entries at `+4`, key-table entries at `+8`, group counts at
//! `+0x2c`, group first indices at `+0xa4`, child-table pointer arrays at `+0x11c` and
//! `+0x194`, the slot-index pointer array at `+0x4dc`, the table-2 counts/first arrays at
//! `+0x20c`/`+0x284`, and the `0x38`-byte entry fields below) stays in guest RAM at its
//! real layout and is reached through named offsets. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (`a0`..`a3`, `t0`..`t3`), so the call logs match the generated bodies' (same-unit
//! calls included: `Bolts_CollectByGroup` recurses by address and the field setters call
//! `Bolts_FindBoltIndex`). Whole incoming lanes the old bodies compare or forward (`self`,
//! `group`, `key`, `want`, `all`, `depth`) are kept whole; addresses and fields use the
//! low word. Event back-edge checks are kept in the loops; native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due.
//!
//! `Bolts_FindTable2Entries_Wrapper` lends one `0x20`-byte guest-stack scratch word to
//! legacy `Bolts_FindTable2Entries`, which writes its ignored out-count there (the scratch
//! is never read back by typed code or passed on: an accepted typed-owned bridge).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! `mult` LO/HI leftovers, stale argument registers for callees that ignore them, and the
//! stale `v0` the field setters left from the index multiply except the entry pointer the
//! old epilogue computed (returned by the adapters). The void `Bolts_BuildChildTables`
//! leaves the loaded count word when its final entry loop is skipped (`count <= 0`) and
//! zero when it runs; the typed body returns that word so the adapter preserves it. Kernel
//! services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLTS_FIND_BOLT_INDEX: u32 = 0x0014_d448;
const BOLTS_COLLECT_BY_GROUP: u32 = 0x0014_d7e8;
const BOLTS_FIND_TABLE2_ENTRIES: u32 = 0x0014_dac0;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_SET: u32 = 0x003e_6448;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp - 0x1f08`: `D_004A11E8`, the bolt count per group (`kBoltNum`).
const GP_BOLTS_COUNT: u32 = 0x1f08;

/// `operator new` tag `0x460000 - 0x59f0`.
const NEW_TAG: u32 = 0x0045_a610;

/// Rows allocated by `Bolts_BuildChildTables` (three 30-row tables of `kBoltNum` halfwords).
const ARENA_ROWS: u32 = 0x5a;
const GROUP_ROWS: u32 = 30;

/// Bolt database header fields.
const DB_ENTRIES: u32 = 0x04;
const DB_BUF: u32 = 0x18;
const DB_COUNT: u32 = 0x1c;
const GROUP_COUNT: u32 = 0x2c;
const GROUP_FIRST: u32 = 0xa4;
const LOOKUP_COUNTS: u32 = 0x11c;
const LOOKUP_FIRST: u32 = 0x194;
const GROUP_SLOT_INDEX: u32 = 0x4dc;

/// Key-table (table-2) fields: entries pointer and per-group count/first arrays.
const TABLE2_ENTRIES: u32 = 0x08;
const TABLE2_COUNT: u32 = 0x20c;
const TABLE2_FIRST: u32 = 0x284;

/// Bolt entry layout (`0x38` bytes).
const BOLT_STRIDE: u32 = 0x38;
const BOLT_GROUP: u32 = 0x00;
const BOLT_FLAG: u32 = 0x01;
const BOLT_CHILD: u32 = 0x04;
const BOLT_SLOT: u32 = 0x04;
const BOLT_KEY: u32 = 0x06;
const BOLT_CATEGORY: u32 = 0x08;
const BOLT_FIELD_0C: u32 = 0x0c;
const BOLT_FIELD_10: u32 = 0x10;
const BOLT_FLAGS: u32 = 0x34;
const BOLT_FIELD_01: u32 = 0x01;

/// Key-table entry layout (`0x0c` bytes): flag byte at `+1`, kind halfword at `+2`.
const TABLE2_STRIDE: u32 = 0x0c;
const TABLE2_KEY: u32 = 0x02;

/// Loop back-edge heads.
const COUNT_CHILDREN_MATCH_HEAD: u32 = 0x0014_d510;
const COUNT_CHILDREN_SCAN_HEAD: u32 = 0x0014_d514;
const COLLECT_GROUP_LOOP_HEAD: u32 = 0x0014_d868;
const TABLE2_FLAG_LOOP_HEAD: u32 = 0x0014_db88;
const BUILD_KEY_COUNT_HEAD: u32 = 0x0014_c0d8;
const BUILD_KEY_FIRST_HEAD: u32 = 0x0014_c110;
const BUILD_SLOT_MEMSET_HEAD: u32 = 0x0014_c138;
const BUILD_SLOT_FILL_HEAD: u32 = 0x0014_c178;
const BUILD_CLEAR_HEAD: u32 = 0x0014_c1c8;
const BUILD_FINAL_HEAD: u32 = 0x0014_c220;
const FIND_ENTRIES_LOOP_HEAD: u32 = 0x0014_daf8;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal completion.
fn with_scratch<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old_sp = c.g[SP][0];
    let base = (old_sp as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = sx((old_sp as u32).wrapping_add(bytes));
    }
    r
}

// --- Bolts_CountChildren (0x14d4c8). ----------------------------------------------------------

/// `int Bolts_CountChildren(db, group, key)` (0x14d4c8): if the group has a lookup table, return
/// its sign-extended halfword at `key * 2`; otherwise count the group's entries whose `+6` key
/// equals the whole 64-bit `key` (stopping when `key` is below a larger sorted key), returning
/// `0` when the group range is empty.
pub fn bolts_count_children(c: &mut Cpu, db: u32, group: u32, key: u64) -> R<u32> {
    let table = db.wrapping_add(group.wrapping_shl(2));
    let lookup = c.lw(table.wrapping_add(LOOKUP_COUNTS)) as u32;
    if lookup != 0 {
        let at = lookup.wrapping_add((key as u32).wrapping_shl(1));
        return Ok(c.lh(at) as i32 as u32);
    }
    let first = c.lw(table.wrapping_add(GROUP_FIRST)) as i32;
    let count = c.lw(table.wrapping_add(GROUP_COUNT)) as i32;
    let end = first.wrapping_add(count);
    let entries = c.lw(db.wrapping_add(DB_ENTRIES)) as u32;
    let mut i = first;
    let mut entry = entries.wrapping_add((first as u32).wrapping_mul(BOLT_STRIDE));
    let mut n: i32 = 0;
    while (i as i64) < (end as i64) {
        let parent = c.lh(entry.wrapping_add(BOLT_KEY));
        if parent == key {
            n = n.wrapping_add(1);
            if crate::events::back_edge_unwinds(c, COUNT_CHILDREN_MATCH_HEAD) {
                return Err(Unwound);
            }
            entry = entry.wrapping_add(BOLT_STRIDE);
            i = i.wrapping_add(1);
        } else if (key as i64) < (parent as i64) {
            break;
        } else {
            entry = entry.wrapping_add(BOLT_STRIDE);
            if crate::events::back_edge_unwinds(c, COUNT_CHILDREN_SCAN_HEAD) {
                return Err(Unwound);
            }
            i = i.wrapping_add(1);
        }
    }
    Ok(n as u32)
}

// --- Bolts_CollectByGroup (0x14d7e8). ---------------------------------------------------------

/// `int Bolts_CollectByGroup(db, group, key, out, depth, all)` (0x14d7e8): append to `out` every
/// entry of the group whose `+8` category equals the whole 64-bit `key`; when the whole 64-bit
/// `depth` is nonzero and the entry is not `0x20`-flagged (or `all` is nonzero), recurse with the
/// entry's `+4` child id and `depth - 1`. Returns how many pointers were written.
pub fn bolts_collect_by_group(
    c: &mut Cpu,
    db: u64,
    group: u64,
    key: u64,
    out: u64,
    depth: u64,
    all: u64,
) -> R<u32> {
    let db_low = db as u32;
    let table = db_low.wrapping_add((group as u32).wrapping_shl(2));
    let first = c.lw(table.wrapping_add(GROUP_FIRST)) as i32;
    let count = c.lw(table.wrapping_add(GROUP_COUNT)) as i32;
    let end = first.wrapping_add(count);
    let entries = c.lw(db_low.wrapping_add(DB_ENTRIES)) as u32;
    if !((first as i64) < (end as i64)) {
        return Ok(0);
    }
    let mut remaining = end.wrapping_sub(first);
    let mut entry = entries.wrapping_add((first as u32).wrapping_mul(BOLT_STRIDE));
    let mut out_full = out;
    let mut n: i32 = 0;
    while remaining != 0 {
        let category = c.lh(entry.wrapping_add(BOLT_CATEGORY));
        if category == key {
            c.sw(out_full as u32, entry as u64);
            n = n.wrapping_add(1);
            out_full = sx((out_full as u32).wrapping_add(4));
            if depth != 0 {
                let flags = c.lw(entry.wrapping_add(BOLT_FLAGS)) as u32;
                let descend = (flags & 0x20) == 0 || all != 0;
                if descend {
                    let child = c.lh(entry.wrapping_add(BOLT_CHILD));
                    let next_depth = sx((depth as u32).wrapping_sub(1));
                    let child_count = call_full(
                        c,
                        BOLTS_COLLECT_BY_GROUP,
                        [db, group, child, out_full, next_depth, all, 0, 0],
                    )?;
                    n = n.wrapping_add(child_count as i32);
                    let advance = (child_count as u32).wrapping_shl(2);
                    out_full = sx((out_full as u32).wrapping_add(advance));
                }
            }
        }
        remaining = remaining.wrapping_sub(1);
        entry = entry.wrapping_add(BOLT_STRIDE);
        if remaining != 0 && event_due(c) {
            deliver_event_here(c, COLLECT_GROUP_LOOP_HEAD);
        }
    }
    Ok(n as u32)
}

// --- Bolts_FindTable2EntriesByFlag (0x14db40). ------------------------------------------------

/// `Entry* Bolts_FindTable2EntriesByFlag(db, group, kind, want, out)` (0x14db40): clear the
/// 32-bit `*out`, then scan the group's `0x0c`-byte key-table entries; a matching whole 64-bit
/// `kind` counts when its nonzero flag byte matches the whole 64-bit `want`, recording the first
/// match, and ends the walk when a mismatch follows a match. A larger entry key (signed 64-bit
/// comparison against whole `kind`) or an empty range ends the walk.
pub fn bolts_find_table2_entries_by_flag(
    c: &mut Cpu,
    db: u32,
    group: u32,
    kind: u64,
    want: u64,
    out: u32,
) -> u32 {
    c.sw(out, 0);
    find_table2_walk(
        c,
        db,
        group,
        kind,
        want,
        &mut |c: &mut Cpu| c.lw(out) as u32,
        &mut |c: &mut Cpu, v: u32| c.sw(out, v as u64),
    )
}

/// Owned result of `Bolts_FindTable2EntriesByFlag`: the first matching entry (0 when none) and
/// the match count, for typed callers that need no out-word (the walk is the same; the count
/// lives in a Rust cell instead of `*out`).
pub fn bolts_find_table2_entries_value(
    c: &mut Cpu,
    db: u32,
    group: u32,
    kind: u64,
    want: u64,
) -> (u32, u32) {
    let count = std::cell::Cell::new(0u32);
    let first = find_table2_walk(
        c,
        db,
        group,
        kind,
        want,
        &mut |_: &mut Cpu| count.get(),
        &mut |_: &mut Cpu, v: u32| count.set(v),
    );
    (first, count.get())
}

fn find_table2_walk(
    c: &mut Cpu,
    db: u32,
    group: u32,
    kind: u64,
    want: u64,
    read_count: &mut dyn FnMut(&mut Cpu) -> u32,
    write_count: &mut dyn FnMut(&mut Cpu, u32),
) -> u32 {
    let group_off = group.wrapping_shl(2);
    let count_addr = db.wrapping_add(TABLE2_COUNT).wrapping_add(group_off);
    let count = c.lw(count_addr) as i32;
    if count <= 0 {
        return 0;
    }
    let first_addr = db.wrapping_add(TABLE2_FIRST).wrapping_add(group_off);
    let first = c.lw(first_addr) as i32;
    let end = first.wrapping_add(count);
    let mut result: u32 = 0;
    if !((first as i64) < (end as i64)) {
        return 0;
    }
    let mut offset = (first as u32).wrapping_mul(TABLE2_STRIDE);
    let mut i = first;
    loop {
        let entries = c.lw(db.wrapping_add(TABLE2_ENTRIES)) as u32;
        let entry = entries.wrapping_add(offset);
        let entry_key = c.lh(entry.wrapping_add(TABLE2_KEY));
        let first_word: u32;
        if entry_key != kind {
            if (kind as i64) < (entry_key as i64) {
                break;
            }
            first_word = c.lw(first_addr) as u32;
        } else {
            let flagged = (c.lb(entry.wrapping_add(BOLT_FLAG)) != 0) as u64;
            if flagged != want {
                if result != 0 {
                    break;
                }
                first_word = c.lw(first_addr) as u32;
            } else {
                let count_word = read_count(c);
                if result == 0 {
                    result = entry;
                }
                write_count(c, count_word.wrapping_add(1));
                first_word = c.lw(first_addr) as u32;
            }
        }
        i = i.wrapping_add(1);
        let count_now = c.lw(count_addr) as i32;
        let end_now = (first_word as i32).wrapping_add(count_now);
        let more = (i as i64) < (end_now as i64);
        offset = offset.wrapping_add(TABLE2_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, TABLE2_FLAG_LOOP_HEAD);
        }
    }
    result
}

// --- Bolts_BuildChildTables (0x14c068). -------------------------------------------------------

/// `void Bolts_BuildChildTables(db)` (0x14c068): allocate `three 30-row tables of kBoltNum
/// halfwords` with `operator new`, carve them into the key-count, key-first and slot-index
/// pointer arrays (`+0x18` holds the allocation), clear the slot-index rows with
/// `EA_MemSet`, fill `slotIndex[group][slot] = entry index`, clear the count and first rows,
/// then walk the entries: every entry with key `!= -1` increments `keyCount[group][key]` and,
/// when the key differs from the previous key (initially `kBoltNum`), stores the entry index in
/// `keyFirst[group][key]`. The typed body returns the word the old epilogue leaves in `v0`.
pub fn bolts_build_child_tables(c: &mut Cpu, db: u32) -> R<u32> {
    let kb_addr = (c.g[GP][0] as u32).wrapping_sub(GP_BOLTS_COUNT);
    let mut last = c.lw(kb_addr) as i64;
    let initial_kb = last as u32;
    let size = sx(initial_kb.wrapping_mul(ARENA_ROWS).wrapping_shl(1));
    let alloc = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, NEW_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let mut p = alloc as u32;
    c.sw(db.wrapping_add(DB_BUF), p as u64);

    let stride1 = (c.lw(kb_addr) as u32).wrapping_shl(1);
    let mut key_count_ptr = db.wrapping_add(LOOKUP_COUNTS);
    for step in 0..GROUP_ROWS {
        c.sw(key_count_ptr, p as u64);
        key_count_ptr = key_count_ptr.wrapping_add(4);
        p = p.wrapping_add(stride1);
        if step + 1 < GROUP_ROWS && event_due(c) {
            deliver_event_here(c, BUILD_KEY_COUNT_HEAD);
        }
    }

    let stride2 = (c.lw(kb_addr) as u32).wrapping_shl(1);
    let mut key_first_ptr = db.wrapping_add(LOOKUP_FIRST);
    for step in 0..GROUP_ROWS {
        c.sw(key_first_ptr, p as u64);
        key_first_ptr = key_first_ptr.wrapping_add(4);
        p = p.wrapping_add(stride2);
        if step + 1 < GROUP_ROWS && event_due(c) {
            deliver_event_here(c, BUILD_KEY_FIRST_HEAD);
        }
    }

    let mut slot_ptr = db.wrapping_add(GROUP_SLOT_INDEX);
    let mut remaining: i32 = 0x1d;
    c.sw(slot_ptr, p as u64);
    loop {
        let kb_now = c.lw(kb_addr) as u32;
        remaining = remaining.wrapping_sub(1);
        let stride = kb_now.wrapping_shl(1);
        let row = p;
        slot_ptr = slot_ptr.wrapping_add(4);
        p = p.wrapping_add(stride);
        let _ = call_full(c, EA_MEM_SET, [sx(row), 0, sx(stride), 0, 0, 0, 0, 0])?;
        if remaining < 0 {
            break;
        }
        c.sw(slot_ptr, p as u64);
        if event_due(c) {
            deliver_event_here(c, BUILD_SLOT_MEMSET_HEAD);
        }
    }

    let count_fill = c.lw(db.wrapping_add(DB_COUNT)) as i32;
    if count_fill > 0 {
        let mut index: i32 = 0;
        let mut offset: u32 = 0;
        loop {
            let entries = c.lw(db.wrapping_add(DB_ENTRIES)) as u32;
            let entry = entries.wrapping_add(offset);
            let group = c.lb(entry.wrapping_add(BOLT_GROUP)) as u32;
            let slot = c.lh(entry.wrapping_add(BOLT_SLOT)) as u32;
            let row_ptr = c.lw(db
                .wrapping_add(GROUP_SLOT_INDEX)
                .wrapping_add(group.wrapping_shl(2))) as u32;
            let at = row_ptr.wrapping_add(slot.wrapping_shl(1));
            c.sh(at, index as u64);
            index = index.wrapping_add(1);
            let count_now = c.lw(db.wrapping_add(DB_COUNT)) as i32;
            let more = (index as i64) < (count_now as i64);
            offset = offset.wrapping_add(BOLT_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, BUILD_SLOT_FILL_HEAD);
            }
        }
    }

    let mut first_ptr = db.wrapping_add(LOOKUP_FIRST);
    let mut count_ptr = db.wrapping_add(LOOKUP_COUNTS);
    let mut remaining: i32 = 0x1d;
    let mut kb_cached = c.lw(kb_addr) as u32;
    loop {
        let row_first = c.lw(first_ptr) as u32;
        remaining = remaining.wrapping_sub(1);
        let stride_first = kb_cached.wrapping_shl(1);
        first_ptr = first_ptr.wrapping_add(4);
        let _ = call_full(
            c,
            EA_MEM_SET,
            [sx(row_first), 0, sx(stride_first), 0, 0, 0, 0, 0],
        )?;
        let stride_second = (c.lw(kb_addr) as u32).wrapping_shl(1);
        let row_count = c.lw(count_ptr) as u32;
        count_ptr = count_ptr.wrapping_add(4);
        let _ = call_full(
            c,
            EA_MEM_SET,
            [sx(row_count), 0, sx(stride_second), 0, 0, 0, 0, 0],
        )?;
        let more = remaining >= 0;
        kb_cached = c.lw(kb_addr) as u32;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BUILD_CLEAR_HEAD);
        }
    }

    let count_raw = c.lw(db.wrapping_add(DB_COUNT)) as u32;
    if (count_raw as i32) <= 0 {
        return Ok(count_raw);
    }
    let mut index: i32 = 0;
    let mut offset: u32 = 0;
    loop {
        let entries = c.lw(db.wrapping_add(DB_ENTRIES)) as u32;
        let entry = entries.wrapping_add(offset);
        let key = c.lh(entry.wrapping_add(BOLT_KEY)) as i64;
        if key != -1 {
            let group = c.lb(entry.wrapping_add(BOLT_GROUP)) as u32;
            let key_off = (key as u32).wrapping_shl(1);
            let count_row = c.lw(db
                .wrapping_add(LOOKUP_COUNTS)
                .wrapping_add(group.wrapping_shl(2))) as u32;
            let cell = count_row.wrapping_add(key_off);
            let old_count = c.lhu(cell);
            let updated = old_count.wrapping_add(1);
            let same = last == key;
            c.sh(cell, updated);
            if !same {
                last = key;
                let first_row = c.lw(db
                    .wrapping_add(LOOKUP_FIRST)
                    .wrapping_add(group.wrapping_shl(2))) as u32;
                let first_cell = first_row.wrapping_add(key_off);
                c.sh(first_cell, index as u64);
            }
        }
        let count_now = c.lw(db.wrapping_add(DB_COUNT)) as i32;
        index = index.wrapping_add(1);
        let more = (index as i64) < (count_now as i64);
        offset = offset.wrapping_add(BOLT_STRIDE);
        if !more {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, BUILD_FINAL_HEAD);
        }
    }
}

// --- Bolts_SetBoltField10 / _1 / _0C (0x14c548 / 0x14c590 / 0x14c5d8). ------------------------

fn bolts_set_bolt_field(
    c: &mut Cpu,
    field: u32,
    half: bool,
    self_: u64,
    group: u64,
    key: u64,
    value: u64,
) -> R<u32> {
    let index = call_full(
        c,
        BOLTS_FIND_BOLT_INDEX,
        [self_, group, key, value, 0, 0, 0, 0],
    )?;
    let base = c.lw((self_ as u32).wrapping_add(DB_ENTRIES)) as u32;
    let entry = base.wrapping_add((index as u32).wrapping_mul(BOLT_STRIDE));
    if half {
        c.sh(entry.wrapping_add(field), value);
    } else {
        c.sb(entry.wrapping_add(field), value);
    }
    Ok(entry)
}

/// `void Bolts_SetBoltField10(self, group, key, char value)` (0x14c548): store `value`'s low
/// byte at `+0x10` of the entry for `(group, key)` found by `Bolts_FindBoltIndex`.
pub fn bolts_set_bolt_field10(c: &mut Cpu, self_: u64, group: u64, key: u64, value: u64) -> R<u32> {
    bolts_set_bolt_field(c, BOLT_FIELD_10, false, self_, group, key, value)
}

/// `void Bolts_SetBoltField1(self, group, key, char value)` (0x14c590): store `value`'s low
/// byte at `+0x1` of the entry for `(group, key)` found by `Bolts_FindBoltIndex`.
pub fn bolts_set_bolt_field1(c: &mut Cpu, self_: u64, group: u64, key: u64, value: u64) -> R<u32> {
    bolts_set_bolt_field(c, BOLT_FIELD_01, false, self_, group, key, value)
}

/// `void Bolts_SetBoltField0C(self, group, key, short value)` (0x14c5d8): store `value`'s low
/// halfword at `+0x0c` of the entry for `(group, key)` found by `Bolts_FindBoltIndex`.
pub fn bolts_set_bolt_field_0c(
    c: &mut Cpu,
    self_: u64,
    group: u64,
    key: u64,
    value: u64,
) -> R<u32> {
    bolts_set_bolt_field(c, BOLT_FIELD_0C, true, self_, group, key, value)
}

// --- Bolts_FindTable2Entries_Wrapper (0x14daa0). ----------------------------------------------

/// `Entry* Bolts_FindTable2Entries_Wrapper(db, group, key)` (0x14daa0): forward to
/// `Bolts_FindTable2Entries` with a 32-bit out-count in a `0x20`-byte scratch frame, returning
/// the callee's whole 64-bit `v0`.
pub fn bolts_find_table2_entries_wrapper(c: &mut Cpu, db: u64, group: u64, key: u64) -> R<u64> {
    with_scratch(c, 0x20, |c, base| {
        call_full(
            c,
            BOLTS_FIND_TABLE2_ENTRIES,
            [db, group, key, sx(base), 0, 0, 0, 0],
        )
    })
}

// --- Bolts_FindTable2Entries (0x14dac0). -----------------------------------------------------

/// `Entry* Bolts_FindTable2Entries(db, group, key, count)` (0x14dac0): clear the 32-bit
/// `*count`, then scan the group's `0x0c`-byte entries for entries whose whole 64-bit `+2` key
/// equals `key`, counting them in `*count`, recording the first match, and stopping at the
/// first entry whose key is above `key` (signed 64-bit comparison).
pub fn bolts_find_table2_entries(c: &mut Cpu, db: u32, group: u32, key: u64, out: u32) -> u32 {
    let group_off = group.wrapping_shl(2);
    c.sw(out, 0);
    let record = db.wrapping_add(group_off);
    let count = c.lw(record.wrapping_add(TABLE2_COUNT)) as i32;
    if count <= 0 {
        return 0;
    }
    let first = c.lw(record.wrapping_add(TABLE2_FIRST)) as i32;
    let end = first.wrapping_add(count);
    let mut result: u32 = 0;
    if !((first as i64) < (end as i64)) {
        return 0;
    }
    let mut offset = (first as u32).wrapping_mul(TABLE2_STRIDE);
    let mut i = first;
    loop {
        let entries = c.lw(db.wrapping_add(TABLE2_ENTRIES)) as u32;
        let entry = entries.wrapping_add(offset);
        let entry_key = c.lh(entry.wrapping_add(TABLE2_KEY));
        if entry_key != key {
            if (key as i64) < (entry_key as i64) {
                break;
            }
        } else {
            if result == 0 {
                result = entry;
            }
            let count_word = c.lw(out) as u32;
            c.sw(out, count_word.wrapping_add(1) as u64);
        }
        i = i.wrapping_add(1);
        let more = (i as i64) < (end as i64);
        offset = offset.wrapping_add(TABLE2_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FIND_ENTRIES_LOOP_HEAD);
        }
    }
    result
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_bolts_count_children(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let db = arg(c, 0);
    let group = arg(c, 1);
    let key = arg64(c, 2);
    let r = bolts_count_children(c, db, group, key);
    done_u32(c, ra, r);
}

fn a_bolts_collect_by_group(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let db = arg64(c, 0);
    let group = arg64(c, 1);
    let key = arg64(c, 2);
    let out = arg64(c, 3);
    let depth = arg64(c, 4);
    let all = arg64(c, 5);
    let r = bolts_collect_by_group(c, db, group, key, out, depth, all);
    done_u32(c, ra, r);
}

fn a_bolts_find_table2_entries_by_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let db = arg(c, 0);
    let group = arg(c, 1);
    let kind = arg64(c, 2);
    let want = arg64(c, 3);
    let out = arg(c, 4);
    let v = bolts_find_table2_entries_by_flag(c, db, group, kind, want, out);
    done_u32(c, ra, Ok(v));
}

fn a_bolts_build_child_tables(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let db = arg(c, 0);
    let r = bolts_build_child_tables(c, db);
    done_u32(c, ra, r);
}

fn a_bolts_set_bolt_field10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolts_set_bolt_field10(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_bolts_set_bolt_field1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolts_set_bolt_field1(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_bolts_set_bolt_field_0c(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolts_set_bolt_field_0c(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_bolts_find_table2_entries_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bolts_find_table2_entries_wrapper(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_bolts_find_table2_entries(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let db = arg(c, 0);
    let group = arg(c, 1);
    let key = arg64(c, 2);
    let out = arg(c, 3);
    let v = bolts_find_table2_entries(c, db, group, key, out);
    done_u32(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_d4c8, a_bolts_count_children, "Bolts_CountChildren"),
    (
        0x0014_d7e8,
        a_bolts_collect_by_group,
        "Bolts_CollectByGroup",
    ),
    (
        0x0014_db40,
        a_bolts_find_table2_entries_by_flag,
        "Bolts_FindTable2EntriesByFlag",
    ),
    (
        0x0014_c068,
        a_bolts_build_child_tables,
        "Bolts_BuildChildTables",
    ),
    (
        0x0014_c548,
        a_bolts_set_bolt_field10,
        "Bolts_SetBoltField10",
    ),
    (0x0014_c590, a_bolts_set_bolt_field1, "Bolts_SetBoltField1"),
    (
        0x0014_c5d8,
        a_bolts_set_bolt_field_0c,
        "Bolts_SetBoltField0C",
    ),
    (
        0x0014_daa0,
        a_bolts_find_table2_entries_wrapper,
        "Bolts_FindTable2Entries_Wrapper",
    ),
    (
        0x0014_dac0,
        a_bolts_find_table2_entries,
        "Bolts_FindTable2Entries",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `belibrary_6`).
    const GATE: u32 = DATA + 0x3260;
    const MAGIC: u32 = 0x5e23_0027;

    /// Private fixture range: DATA + 0x108_0000 .. DATA + 0x10c_0000.
    const F: u32 = DATA + 0x108_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const DB: u32 = F + 0x400;
    const ENTRIES: u32 = F + 0x2000;
    const OUT: u32 = F + 0x4000;
    const TABLE2: u32 = F + 0x6000;
    const LOOKUP: u32 = F + 0x8000;
    const ALLOC: u32 = F + 0x1_0000;

    // CFG words.
    const CFG_IDX_LO: u32 = 0x00;
    const CFG_IDX_HI: u32 = 0x04;
    const CFG_NEW_LO: u32 = 0x08;
    const CFG_NEW_HI: u32 = 0x0c;
    const CFG_T2_LO: u32 = 0x10;
    const CFG_T2_HI: u32 = 0x14;
    const CFG_CALLS: u32 = 0x18;
    const CFG_UNWIND_AT: u32 = 0x1c;
    const NEVER: u32 = 0xffff_ffff;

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
        }
    }

    gated_fakes! {
        fake_find_bolt_index s01 OVERRIDE_0014D448 f_0014d448__generated |c| {
            if should_unwind(c) {
                c.g[V0][0] = 0;
                c.pc = 0xdead_0000;
                return;
            }
            let lo = c.bus.read32(CFG + CFG_IDX_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_IDX_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            if should_unwind(c) {
                c.g[V0][0] = 0;
                c.pc = 0xdead_0000;
                return;
            }
            let lo = c.bus.read32(CFG + CFG_NEW_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_NEW_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mem_set s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            if should_unwind(c) {
                c.g[V0][0] = 0;
                c.pc = 0xdead_0000;
                return;
            }
            let dst = c.g[A0][0] as u32;
            let n = c.g[A2][0] as u32;
            let mut i = 0u32;
            while i < n && i < 0x4000 {
                c.bus.write8(dst.wrapping_add(i), 0);
                i += 1;
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_find_table2_entries s01 OVERRIDE_0014DAC0 f_0014dac0__generated |c| {
            if should_unwind(c) {
                c.g[V0][0] = 0;
                c.pc = 0xdead_0000;
                return;
            }
            let out_ptr = c.g[A3][0] as u32;
            c.bus.write32(out_ptr, 7);
            let lo = c.bus.read32(CFG + CFG_T2_LO) as u64;
            let hi = c.bus.read32(CFG + CFG_T2_HI) as u64;
            c.g[V0][0] = (hi << 32) | lo;
            c.pc = c.g[RA][0] as u32;
        };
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

    // --- Bolts_CountChildren. -----------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches reached: lookup table
    // present (positive/negative halfword answer, high key bits ignored) and absent; empty group
    // (zero/negative count, first == end, signed-wrap end before first); linear scan with parent
    // equal/mismatch-continue/break (whole 64-bit key compare including high-only bits and
    // negative keys). Not reached: event unwind (60 Hz fixtures never make an event due).

    pair!(
        old_count_children,
        new_count_children,
        ssx3_ee::s01::f_0014d4c8__generated,
        a_bolts_count_children
    );

    #[test]
    fn bolts_count_children_boundary() {
        fakes::boundary_mapped(
            old_count_children,
            new_count_children,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14d4c8, 0);
                clear_cfg(c);
                c.pc = 0x0014_d4c8;
                for i in 0..6u32 {
                    let g = DB + 4 * i;
                    put32(c, g + GROUP_COUNT, 0);
                    put32(c, g + GROUP_FIRST, 0);
                    put32(c, g + LOOKUP_COUNTS, 0);
                }
                put32(c, DB + DB_ENTRIES, ENTRIES);
                for i in 0..(0x38 * 8 / 4) {
                    put32(c, ENTRIES + 4 * i, r.next_u32());
                }
                let group = (seed % 3) as u32;
                let table = DB + 4 * group;
                if (seed / 3) % 4 == 0 {
                    put32(c, table + LOOKUP_COUNTS, LOOKUP);
                    let values: [i16; 8] = [0, 1, -1, 0x1234, -2, 0x7fff, 3, -0x1234];
                    for i in 0..8u32 {
                        put16(c, LOOKUP + 2 * i, values[i as usize] as u16);
                    }
                    let low = [0u32, 1, 3, 7][(seed / 12 % 4) as usize];
                    let key = if seed % 2 == 0 {
                        low as u64
                    } else {
                        high_bits(&mut r, seed) | low as u64
                    };
                    c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
                    c.g[A1][0] = high_bits(&mut r, seed + 1) | group as u64;
                    c.g[A2][0] = key;
                    return;
                }
                let first = match seed % 5 {
                    0 => 0i32,
                    1 => 2,
                    2 => 5,
                    3 => 0x7fff_ffff,
                    _ => 1,
                };
                let count = match (seed / 5) % 7 {
                    0 => 0i32,
                    1 => -2,
                    2 => 0,
                    3 => 0,
                    4 => 7,
                    5 => 5,
                    _ => 8,
                };
                put32(c, table + GROUP_FIRST, first as u32);
                put32(c, table + GROUP_COUNT, count as u32);
                let patterns: [[i16; 8]; 4] = [
                    [3, 7, 7, 9, 7, 11, 12, 13],
                    [-1, -1, 0, 1, 2, 3, 4, 5],
                    [0x41; 8],
                    [-2, -1, 0, 1, 2, 3, 4, 5],
                ];
                let pattern = &patterns[((seed / 35) % 4) as usize];
                for i in 0..8u32 {
                    put16(
                        c,
                        ENTRIES + BOLT_STRIDE * i + BOLT_KEY,
                        pattern[i as usize] as u16,
                    );
                }
                let key = match seed % 10 {
                    0 => 7u64,
                    1 => 3,
                    2 => 9,
                    3 => (-1i16) as i64 as u64,
                    4 => 0x41,
                    5 => 0x0000_0001_0000_0007,
                    6 => (-2i16) as i64 as u64,
                    7 => 0,
                    8 => 11,
                    _ => 0x7fff,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | group as u64;
                c.g[A2][0] = key;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_CollectByGroup. ------------------------------------------------------------------
    // Branches reached: group range empty (first >= end, zero/negative end), entries with category
    // equal/mismatch (mismatch scans the whole group), depth zero (no recurse), depth nonzero with
    // flags clear (recurse, child id from +4), flags 0x20 with all zero (skip) and all nonzero
    // (including high-only bits -> recurse), whole 64-bit key equality including high-only bits
    // (no match), multi-match out advance and recursive count/out advance, high bits in self/group/
    // out forwarded whole. Not reached: event unwind (60 Hz fixtures never make an event due).

    pair!(
        old_collect_by_group,
        new_collect_by_group,
        ssx3_ee::s01::f_0014d7e8__generated,
        a_bolts_collect_by_group
    );

    #[test]
    fn bolts_collect_by_group_boundary() {
        fakes::boundary_mapped(
            old_collect_by_group,
            new_collect_by_group,
            128,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14d7e8, 0);
                clear_cfg(c);
                arm(c);
                c.pc = 0x0014_d7e8;
                put32(c, DB + DB_ENTRIES, ENTRIES);
                for g in 0..5u32 {
                    let table = DB + 4 * g;
                    let (first, count) = match g {
                        0 => (0i32, 7i32),
                        1 => (0, 0),
                        2 => (2, 3),
                        3 => (0, -1),
                        _ => (7, 0),
                    };
                    put32(c, table + GROUP_FIRST, first as u32);
                    put32(c, table + GROUP_COUNT, count as u32);
                }
                let children: [i16; 7] = [2, 3, 4, 5, 7, 7, 2];
                let categories: [i16; 7] = [1, 1, 2, 3, 4, 2, -1];
                let flags: [u32; 7] = [0, 0, 0, 0x20, 0, 0x20, 0];
                for i in 0..7u32 {
                    let e = ENTRIES + BOLT_STRIDE * i;
                    put32(c, e, r.next_u32());
                    put16(c, e + BOLT_CHILD, children[i as usize] as u16);
                    put16(c, e + BOLT_CATEGORY, categories[i as usize] as u16);
                    put32(c, e + BOLT_FLAGS, flags[i as usize]);
                }
                for i in 7..12u32 {
                    let e = ENTRIES + BOLT_STRIDE * i;
                    put32(c, e, r.next_u32());
                    put16(c, e + BOLT_CHILD, 7);
                    put16(c, e + BOLT_CATEGORY, 0);
                    put32(c, e + BOLT_FLAGS, 0);
                }
                for i in 0..(0x1000u32 / 4) {
                    put32(c, OUT + 4 * i, 0xaaaa_aaaa);
                }
                let group = (seed % 5) as u64;
                let key = match seed % 9 {
                    0 => 1u64,
                    1 => 2,
                    2 => 3,
                    3 => 4,
                    4 => (-1i16) as i64 as u64,
                    5 => 0x41,
                    6 => 5,
                    7 => 0x0000_0001_0000_0001,
                    _ => 7,
                };
                let depth = match (seed / 9) % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => u64::MAX,
                    _ => 0x0000_0001_0000_0000,
                };
                let all = match (seed / 45) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_0000_0000,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | group;
                c.g[A2][0] = key;
                c.g[A3][0] = high_bits(&mut r, seed + 2) | OUT as u64;
                c.g[T0][0] = depth;
                c.g[T1][0] = all;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_FindTable2EntriesByFlag. ---------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches reached: count zero /
    // negative, first == end and signed-wrap empty, kind equal and mismatch below/above (continue
    // and break), whole 64-bit kind including high-only/negative, flag zero/nonzero (including
    // negative bytes) against want 0/1/other/high-only, first match recorded, multiple matches
    // counted, mismatch after a match breaks, count/entries/first field aliases through *out
    // (count cleared to zero, first cleared then incremented with reloaded first/count/entries).
    // Not reached: event unwind (60 Hz fixtures never make an event due).

    pair!(
        old_find_table2_by_flag,
        new_find_table2_by_flag,
        ssx3_ee::s01::f_0014db40__generated,
        a_bolts_find_table2_entries_by_flag
    );

    #[test]
    fn bolts_find_table2_entries_by_flag_boundary() {
        fakes::boundary_mapped(
            old_find_table2_by_flag,
            new_find_table2_by_flag,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14db40, 0);
                clear_cfg(c);
                c.pc = 0x0014_db40;
                put32(c, DB + TABLE2_ENTRIES, TABLE2);
                for i in 0..10u32 {
                    put32(c, TABLE2 + TABLE2_STRIDE * i, r.next_u32());
                    put32(c, TABLE2 + TABLE2_STRIDE * i + 4, r.next_u32());
                    put32(c, TABLE2 + TABLE2_STRIDE * i + 8, r.next_u32());
                }
                let group = (seed % 4) as u32;
                let table = DB + 4 * group;
                let count_addr = table + TABLE2_COUNT;
                let first_addr = table + TABLE2_FIRST;
                let alias = seed % 7;
                let out = match alias {
                    0 => count_addr,
                    1 => first_addr,
                    _ => OUT,
                };
                let keys_regular: [i16; 10] = [1, 1, 2, 3, 3, 4, 5, 6, 6, 7];
                let keys_all: [i16; 10] = [5; 10];
                let keys_neg: [i16; 10] = [-2, -1, -1, 0, 1, 1, 2, 2, 3, 3];
                let mut keys = match (seed / 7) % 3 {
                    0 => keys_regular,
                    1 => keys_all,
                    _ => keys_neg,
                };
                let mut count: i32 = match seed % 8 {
                    0 => 0,
                    1 => -2,
                    2 => i32::MIN,
                    3 => 1 + (r.next_u32() % 5) as i32,
                    4 => 2,
                    5 => 4,
                    6 => 6,
                    _ => 8,
                };
                let mut first: i32 = (seed / 11 % 3) as i32;
                let mut kind = match seed % 10 {
                    0 => keys[(seed % 10) as usize] as i64 as u64,
                    1 => keys[(seed / 10 % 10) as usize] as i64 as u64,
                    2 => (keys[(seed / 11 % 10) as usize] as i64 + 1) as u64,
                    3 => (keys[(seed / 12 % 10) as usize] as i64 - 1) as u64,
                    4 => 0x0000_0001_0000_0000u64 | keys[(seed / 13 % 10) as usize] as i64 as u64,
                    5 => u64::MAX,
                    6 => 2,
                    7 => 0x7fff,
                    8 => 1,
                    _ => 0,
                };
                let mut want = match (seed / 17) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    _ => 0x0000_0001_0000_0000,
                };
                if alias == 1 {
                    count = 2;
                    first = 0;
                    keys[0] = 1;
                    keys[1] = 5;
                    kind = 1;
                    want = 0;
                }
                if alias != 1 && seed % 23 == 0 {
                    first = 0x7fff_ffff;
                    count = 1;
                }
                for i in 0..10u32 {
                    put16(
                        c,
                        TABLE2 + TABLE2_STRIDE * i + TABLE2_KEY,
                        keys[i as usize] as u16,
                    );
                    let flag = match ((seed / 5 + i as u32) % 4) as usize {
                        0 => 0u8,
                        1 => 1,
                        2 => 0x7f,
                        _ => {
                            if seed % 2 == 0 {
                                0x80
                            } else {
                                0xff
                            }
                        }
                    };
                    put8(c, TABLE2 + TABLE2_STRIDE * i + BOLT_FLAG, flag);
                }
                put32(c, count_addr, count as u32);
                put32(c, first_addr, first as u32);
                put32(c, OUT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | group as u64;
                c.g[A2][0] = kind;
                c.g[A3][0] = want;
                c.g[T0][0] = high_bits(&mut r, seed + 2) | out as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_BuildChildTables. ----------------------------------------------------------------
    // Branches reached: operator new size/answer (low pointer with high-only garbage), kBoltNum
    // 0 and 1..8, the three 30-row pointer loops, slot-index memset loop (30 rows), entry loop
    // fill with groups 0..29 and slots, count <= 0 (skip fill/final loop and return the loaded
    // count word) and positive counts 1..8, final loop key -1 (skip), key equal to the initial
    // kBoltNum and to repeated previous keys (count increment only / first index only), other
    // keys, plus unwind out of operator new and out of each memset position. Not reached: event
    // unwind (60 Hz fixtures never make an event due).

    pair!(
        old_build_child_tables,
        new_build_child_tables,
        ssx3_ee::s01::f_0014c068__generated,
        a_bolts_build_child_tables
    );

    #[test]
    fn bolts_build_child_tables_boundary() {
        fakes::boundary(
            old_build_child_tables,
            new_build_child_tables,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14c068, 0);
                clear_cfg(c);
                arm(c);
                c.pc = 0x0014_c068;
                let kb = match seed % 10 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 5,
                    5 => 8,
                    6 => 4,
                    7 => 1,
                    8 => 7,
                    _ => 6,
                };
                put32(c, GAME_GP.wrapping_sub(GP_BOLTS_COUNT), kb);
                let ptr = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64 | ALLOC as u64
                } else if seed % 4 == 1 {
                    0xffff_ffff_0000_0000u64 | ALLOC as u64
                } else {
                    ALLOC as u64
                };
                put32(c, CFG + CFG_NEW_LO, ptr as u32);
                put32(c, CFG + CFG_NEW_HI, (ptr >> 32) as u32);
                let unwind = if seed % 7 == 6 {
                    (seed / 7) % 92
                } else {
                    NEVER
                };
                put32(c, CFG + CFG_UNWIND_AT, unwind);
                put32(c, DB + DB_ENTRIES, ENTRIES);
                let n = match seed % 8 {
                    0 => 0i32,
                    1 => -2,
                    2 => 1,
                    3 => 2,
                    4 => 5,
                    5 => 8,
                    6 => 3,
                    _ => 6,
                };
                put32(c, DB + DB_COUNT, n as u32);
                put32(c, DB + DB_BUF, r.next_u32());
                for i in 0..(0x400u32 / 4) {
                    put32(c, ENTRIES + 4 * i, r.next_u32());
                }
                for i in 0..(0x1000u32 / 4) {
                    put32(c, ALLOC + 4 * i, r.next_u32());
                }
                let kb_key = kb as i16;
                let keys: [i16; 8] = [-1, kb_key, 1, 2, 2, 0, 3, -1];
                for i in 0..8u32 {
                    let e = ENTRIES + BOLT_STRIDE * i;
                    let group = ((seed as u32 + i * 7) % 30) as u8;
                    put8(c, e + BOLT_GROUP, group);
                    let slot = if kb > 0 {
                        (r.next_u32() % kb) as u16
                    } else {
                        (r.next_u32() % 3) as u16
                    };
                    put16(c, e + BOLT_SLOT, slot);
                    let key = if i == 1 {
                        kb_key
                    } else {
                        keys[((i + seed / 8) % 8) as usize]
                    };
                    put16(c, e + BOLT_KEY, key as u16);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
            },
        );
    }

    // --- Bolt field setters. --------------------------------------------------------------------
    // Branches reached (each of the three): FindBoltIndex call with whole a0-a3 (self/group/key/
    // value including high garbage), returned index positive/zero/negative/large (low 32-bit
    // multiply by 0x38), byte vs halfword store at the field offset, unwound index call. Not
    // reached: none.

    fn setup_bolt_field(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        clear_cfg(c);
        arm(c);
        c.pc = salt as u32;
        put32(c, DB + DB_ENTRIES, F + 0x3000);
        let idx = match seed % 8 {
            0 => -4i32,
            1 => -1,
            2 => 0,
            3 => 1,
            4 => 5,
            5 => 8,
            6 => -2,
            _ => 3,
        };
        let hi = match seed % 3 {
            0 => 0xdead_beef_0000_0000u64,
            1 => 0xffff_ffff_0000_0000u64,
            _ => 0,
        };
        let lo = idx as u32;
        put32(c, CFG + CFG_IDX_LO, lo);
        put32(c, CFG + CFG_IDX_HI, (hi >> 32) as u32);
        put32(
            c,
            CFG + CFG_UNWIND_AT,
            if seed % 9 == 8 { 0 } else { NEVER },
        );
        c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
        c.g[A1][0] = high_bits(&mut r, seed + 1) | (seed % 5) as u64;
        c.g[A2][0] = high_bits(&mut r, seed + 2) | (seed % 7) as u64;
        c.g[A3][0] = high_bits(&mut r, seed + 3) | (0x1234u64 + seed as u64);
    }

    pair!(
        old_set_bolt_field10,
        new_set_bolt_field10,
        ssx3_ee::s01::f_0014c548__generated,
        a_bolts_set_bolt_field10
    );

    #[test]
    fn bolts_set_bolt_field10_boundary() {
        fakes::boundary(
            old_set_bolt_field10,
            new_set_bolt_field10,
            120,
            &|c, seed| {
                setup_bolt_field(c, seed, 0x0014_c548);
            },
        );
    }

    pair!(
        old_set_bolt_field1,
        new_set_bolt_field1,
        ssx3_ee::s01::f_0014c590__generated,
        a_bolts_set_bolt_field1
    );

    #[test]
    fn bolts_set_bolt_field1_boundary() {
        fakes::boundary(old_set_bolt_field1, new_set_bolt_field1, 120, &|c, seed| {
            setup_bolt_field(c, seed, 0x0014_c590);
        });
    }

    pair!(
        old_set_bolt_field_0c,
        new_set_bolt_field_0c,
        ssx3_ee::s01::f_0014c5d8__generated,
        a_bolts_set_bolt_field_0c
    );

    #[test]
    fn bolts_set_bolt_field_0c_boundary() {
        fakes::boundary(
            old_set_bolt_field_0c,
            new_set_bolt_field_0c,
            120,
            &|c, seed| {
                setup_bolt_field(c, seed, 0x0014_c5d8);
            },
        );
    }

    // --- Bolts_FindTable2Entries_Wrapper. -------------------------------------------------------
    // Branches reached: forwarding of whole a0-a2 with a3 replaced by the wrapper's 0x20-byte
    // frame pointer, callee answer returned whole 64-bit (including nonzero high word), unwound
    // callee call. Not reached: none.

    pair!(
        old_find_table2_entries_wrapper,
        new_find_table2_entries_wrapper,
        ssx3_ee::s01::f_0014daa0__generated,
        a_bolts_find_table2_entries_wrapper
    );

    #[test]
    fn bolts_find_table2_entries_wrapper_boundary() {
        fakes::boundary(
            old_find_table2_entries_wrapper,
            new_find_table2_entries_wrapper,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14daa0, 0);
                clear_cfg(c);
                arm(c);
                c.pc = 0x0014_daa0;
                let lo = r.next_u32();
                let hi = r.next_u32();
                put32(c, CFG + CFG_T2_LO, lo);
                put32(c, CFG + CFG_T2_HI, hi);
                put32(
                    c,
                    CFG + CFG_UNWIND_AT,
                    if seed % 8 == 7 { 0 } else { NEVER },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | (seed % 4) as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 2) | (seed % 5) as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- Bolts_FindTable2Entries. ---------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches reached: count zero /
    // negative / i32::MIN, first == end and signed-wrap empty, key mismatch below (break) and
    // above (continue), whole 64-bit key equality including high-only/negative keys, first match
    // recorded, multiple matches counted through *out, *out aliasing the count field (cleared ->
    // early return) and the first field (cleared, loop range fixed from count, match increments
    // the first field while entries are read through the reloaded entries pointer). Not reached:
    // event unwind (60 Hz fixtures never make an event due).

    pair!(
        old_find_table2_entries,
        new_find_table2_entries,
        ssx3_ee::s01::f_0014dac0__generated,
        a_bolts_find_table2_entries
    );

    #[test]
    fn bolts_find_table2_entries_boundary() {
        fakes::boundary_mapped(
            old_find_table2_entries,
            new_find_table2_entries,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x14dac0, 0);
                clear_cfg(c);
                c.pc = 0x0014_dac0;
                put32(c, DB + TABLE2_ENTRIES, TABLE2);
                for i in 0..12u32 {
                    let e = TABLE2 + TABLE2_STRIDE * i;
                    put32(c, e, r.next_u32());
                    put32(c, e + 4, r.next_u32());
                    put32(c, e + 8, r.next_u32());
                }
                let group = (seed % 4) as u32;
                let table = DB + 4 * group;
                let count_addr = table + TABLE2_COUNT;
                let first_addr = table + TABLE2_FIRST;
                let alias = seed % 9;
                let out = match alias {
                    0 => count_addr,
                    1 => first_addr,
                    _ => OUT,
                };
                let patterns: [[i16; 12]; 4] = [
                    [1, 1, 1, 2, 3, 3, 4, 4, 5, 6, 7, 8],
                    [2, 2, 0, 1, 2, 2, 2, 3, 4, 2, 2, 2],
                    [5, 5, 4, 3, 2, 1, 0, 2, 2, 6, 7, 8],
                    [-3, -2, -2, -1, 0, 1, 1, 2, 3, 2, 2, 2],
                ];
                let keys = &patterns[((seed / 5) % 4) as usize];
                for i in 0..12u32 {
                    put16(
                        c,
                        TABLE2 + TABLE2_STRIDE * i + TABLE2_KEY,
                        keys[i as usize] as u16,
                    );
                }
                let count: i32 = if alias == 1 {
                    2 + (seed as i32 % 5)
                } else {
                    match seed % 10 {
                        0 => 0,
                        1 => -1,
                        2 => i32::MIN,
                        3 => 1,
                        4 => 2,
                        5 => 3,
                        6 => 4,
                        7 => 5,
                        8 => 6,
                        _ => 7,
                    }
                };
                let first: i32 = if alias == 1 {
                    0
                } else if seed % 23 == 0 {
                    0x7fff_ffff
                } else {
                    (seed / 10 % 3) as i32
                };
                let mut key = match seed % 12 {
                    0 => 1u64,
                    1 => 2,
                    2 => 3,
                    3 => 0,
                    4 => (-1i16) as i64 as u64,
                    5 => (-2i16) as i64 as u64,
                    6 => 0x0000_0001_0000_0001,
                    7 => 5,
                    8 => 4,
                    9 => 0x7fff,
                    10 => 6,
                    _ => (-3i16) as i64 as u64,
                };
                if alias != 1 && seed % 13 == 12 {
                    key |= high_bits(&mut r, seed);
                }
                put32(c, count_addr, count as u32);
                put32(c, first_addr, first as u32);
                put32(c, OUT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | DB as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | group as u64;
                c.g[A2][0] = key;
                c.g[A3][0] = high_bits(&mut r, seed + 2) | out as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
