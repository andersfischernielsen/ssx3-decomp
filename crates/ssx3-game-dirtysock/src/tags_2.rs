//! `tags_2` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tags-2`): the tag field date setters (the calendar-time and packed
//! variants), the field copier and the record merger.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes, returning the callee's whole 64-bit `v0` where the old body keeps it.
//!
//! The two date setters build an `sDsTmK2` broken-down time (0x24 bytes) in a scratch frame of
//! the old size (`0xd0` / `0xa0`) and lend it to `ds_timetosecs` (0x003eb090). Typed code fills
//! every word of the record itself (including the zero day-of-year/reserved words and the -1
//! `tm_isdst`) and omits the old `memset` (0x00416210) call; this is the accepted Rule 4 bridge:
//! a buffer typed code fills and lends to one call.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by typed code or passed across calls):
//!
//! - `TagFieldSetToken` (0x003ec0f8): its `0x160`-byte frame's tag buffer at `sp+0` is written by
//!   legacy `TagFieldCopyTag` (0x003eb198); typed code would append the token bytes and a NUL
//!   there and pass `sp` to legacy `TagFieldSetRaw` (0x003eb1e0).
//! - `TagFieldSetString` (0x003ec180): its `0xa40`-byte frame's buffer at `sp+0` is written by
//!   legacy `TagFieldCopyTag`, then scanned (the value's quoting decision), appended to and
//!   passed to legacy `TagFieldSetRaw`.
//! - `TagFieldSetBinary` (0x003ec300): its `0x1150`-byte frame's buffer at `sp+0` is written by
//!   legacy `TagFieldCopyTag`, then hex-appended and passed to legacy `TagFieldSetRaw`.
//! - `TagFieldSetStructure` (0x003ec3c0): its `0xa70`-byte frame's buffer at `sp+0` is written by
//!   legacy `TagFieldCopyTag`, then formatted into (with the type-letter hex/string encoders)
//!   and passed to legacy `TagFieldSetRaw`.
//! - `TagFieldSetEncoded` (0x003ec6d0): its `0x1160`-byte frame's buffer at `sp+0` is written by
//!   legacy `TagFieldCopyTag`, then `$`-encoded into and passed to legacy `TagFieldSetRaw`.
//! - `TagFieldSetDate` (0x003ec7e0): its `0x1b0`-byte frame holds the `sDsTmK2` at `sp+0` written
//!   by legacy `ds_secstotime` (0x003eaeb8) and read back by typed code for the date fields, then
//!   the formatted tag buffer at `sp+0x30` written by legacy `TagFieldCopyTag` and legacy
//!   `sprintf` (0x00417828) and passed to legacy `TagFieldSetRaw`.
//!
//! Frontier for all six: a native tag-text owner replacing `TagFieldCopyTag`/`TagFieldSetRaw`
//! (and a native date formatter replacing `ds_secstotime`/`ds_timeinsecs`/`sprintf` for
//! `TagFieldSetDate`), so the buffers are Rust values rather than caller stack frames.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event delivery in the scan loops (the 60 Hz boundary fixtures never make an event due), and
//! stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_SET_RAW: u32 = 0x003e_b1e0;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_SET_DATE: u32 = 0x003e_c7e0;
const DS_TIMETOSECS: u32 = 0x003e_b090;

// --- `sDsTmK2` record and calendar constants. --------------------------------------------------

const TM_SEC: u32 = 0x00;
const TM_MIN: u32 = 0x04;
const TM_HOUR: u32 = 0x08;
const TM_MDAY: u32 = 0x0c;
const TM_MON: u32 = 0x10;
const TM_YEAR: u32 = 0x14;
const TM_RESERVED: u32 = 0x18;
const TM_YDAY: u32 = 0x1c;
const TM_ISDST: u32 = 0x20;
const YEAR_BASE: u32 = 1900;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Fill the `sDsTmK2` record at `base` with the old `memset`-zeroed tail and the written fields.
fn write_tm(c: &mut Cpu, base: u32, sec: u32, min: u32, hour: u32, mday: u32, mon: u32, year: u32) {
    c.sw(base.wrapping_add(TM_SEC), sec as u64);
    c.sw(base.wrapping_add(TM_MIN), min as u64);
    c.sw(base.wrapping_add(TM_HOUR), hour as u64);
    c.sw(base.wrapping_add(TM_MDAY), mday as u64);
    c.sw(base.wrapping_add(TM_MON), mon as u64);
    c.sw(base.wrapping_add(TM_YEAR), year as u64);
    c.sw(base.wrapping_add(TM_RESERVED), 0);
    c.sw(base.wrapping_add(TM_YDAY), 0);
    c.sw(base.wrapping_add(TM_ISDST), 0xffff_ffff);
}

// --- Tag field date setters. -------------------------------------------------------------------

/// `int TagFieldSetDateYMDHMS(char* record, int len, const char* name, int y, int mo, int d,
/// int h, int mi, int s, int adj)` (0x3ec8b8): fill the broken-down time, convert it to epoch
/// seconds with `ds_timetosecs`, and store it through `TagFieldSetDate` shifted back by `adj`
/// when the result is nonzero.
pub fn tag_field_set_date_ymdhms(
    c: &mut Cpu,
    record: u64,
    len: u64,
    name: u64,
    y: u32,
    mo: u32,
    d: u32,
    h: u32,
    mi: u32,
    s: u32,
    adj: u32,
) -> R<u64> {
    with_stack(c, 0xd0, |c, base| {
        write_tm(
            c,
            base,
            s,
            mi,
            h,
            d,
            mo.wrapping_sub(1),
            y.wrapping_sub(YEAR_BASE),
        );
        let ret = call_full(c, DS_TIMETOSECS, [sx(base), 0, 0, 0, 0, 0, 0, 0])?;
        let secs = (ret as u32) as i32 as i64;
        let adj3 = if secs != 0 {
            sx((secs as u32).wrapping_sub(adj))
        } else {
            0
        };
        call_full(c, TAG_FIELD_SET_DATE, [record, len, name, adj3, 0, 0, 0, 0])
    })
}

/// `int TagFieldSetDatePacked(char* record, int len, const char* name, int date, int time,
/// int adj)` (0x3ec9a0): unpack the year/month/day and hour/minute/second bitfields into the
/// broken-down time, convert with `ds_timetosecs`, and forward to `TagFieldSetDate`.
pub fn tag_field_set_date_packed(
    c: &mut Cpu,
    record: u64,
    len: u64,
    name: u64,
    date: u32,
    time: u32,
    adj: u32,
) -> R<u64> {
    with_stack(c, 0xa0, |c, base| {
        let year = (date >> 16).wrapping_sub(YEAR_BASE);
        let mon = (((date as i32 >> 8) as u32) & 0xff).wrapping_sub(1);
        let mday = date & 0xff;
        let hour = ((time as i32 >> 16) as u32) & 0xff;
        let min = ((time as i32 >> 8) as u32) & 0xff;
        let sec = time & 0xff;
        write_tm(c, base, sec, min, hour, mday, mon, year);
        let ret = call_full(c, DS_TIMETOSECS, [sx(base), 0, 0, 0, 0, 0, 0, 0])?;
        let secs = (ret as u32) as i32 as i64;
        let adj3 = if secs != 0 {
            sx((secs as u32).wrapping_sub(adj))
        } else {
            0
        };
        call_full(c, TAG_FIELD_SET_DATE, [record, len, name, adj3, 0, 0, 0, 0])
    })
}

// --- Field copy and merge. ---------------------------------------------------------------------

/// `int TagFieldCopyField(char* record, int len, const char* name, char* data)` (0x3eca88):
/// find `name` in `data`, back the field start up over field bytes (>= 0x20) until a control
/// byte (< 0x20) or the start of `data`, and copy the whole field into the record with
/// `TagFieldSetRaw`; returns 0 when the field is absent or the callee's answer otherwise.
pub fn tag_field_copy_field(c: &mut Cpu, record: u64, len: u64, name: u64, data: u64) -> R<u64> {
    let found = call_full(c, TAG_FIELD_FIND, [data, name, name, data, 0, 0, 0, 0])?;
    if found == 0 {
        return Ok(0);
    }
    let mut ptr = found;
    loop {
        if ptr == data {
            break;
        }
        if c.lbu((ptr as u32).wrapping_sub(1)) < 0x20 {
            break;
        }
        ptr = sx((ptr as u32).wrapping_sub(1));
        if event_due(c) {
            deliver_event_here(c, 0x003e_cac0);
        }
    }
    call_full(c, TAG_FIELD_SET_RAW, [record, len, ptr, 0, 0, 0, 0, 0])
}

/// `int TagFieldMerge(void* record, void* len, char* data)` (0x3ecb00): walk the whitespace-
/// separated fields of `data`, pass each token starting with a byte above 0x20 (and not `=` or
/// `:`) to `TagFieldSetRaw`, count the accepted fields (signed 64-bit positive answer), and stop
/// at the end, an `=`- or `:`-prefixed token, or a token the callee zeroes.
pub fn tag_field_merge(c: &mut Cpu, record: u64, len: u64, data: u64) -> R<u32> {
    let mut ptr = data;
    let mut count: u32 = 0;
    loop {
        let b = c.lbu(ptr as u32);
        if b == 0 {
            break;
        }
        if b <= 0x20 {
            ptr = sx((ptr as u32).wrapping_add(1));
            if event_due(c) {
                deliver_event_here(c, 0x003e_cb84);
            }
            continue;
        }
        if b == b'=' as u64 || b == b':' as u64 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003e_cb40);
        }
        let v = call_full(c, TAG_FIELD_SET_RAW, [record, len, ptr, 0, 0, 0, 0, 0])?;
        if (v as i64) > 0 {
            count = count.wrapping_add(1);
        }
        if c.lbu(ptr as u32) < 0x20 {
            continue;
        }
        ptr = sx((ptr as u32).wrapping_add(1));
        loop {
            let b = c.lbu(ptr as u32);
            if b < 0x20 {
                break;
            }
            ptr = sx((ptr as u32).wrapping_add(1));
            if event_due(c) {
                deliver_event_here(c, 0x003e_cb68);
            }
        }
    }
    Ok(count)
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

fn a_tag_field_set_date_ymdhms(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let s = c.lw(sp) as u32;
    let adj = c.lw(sp.wrapping_add(8)) as u32;
    let r = tag_field_set_date_ymdhms(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
        s,
        adj,
    );
    done_u64(c, ra, r);
}

fn a_tag_field_set_date_packed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_set_date_packed(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_u64(c, ra, r);
}

fn a_tag_field_copy_field(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_copy_field(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_tag_field_merge(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tag_field_merge(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_c8b8,
        a_tag_field_set_date_ymdhms,
        "TagFieldSetDateYMDHMS",
    ),
    (
        0x003e_c9a0,
        a_tag_field_set_date_packed,
        "TagFieldSetDatePacked",
    ),
    (0x003e_ca88, a_tag_field_copy_field, "TagFieldCopyField"),
    (0x003e_cb00, a_tag_field_merge, "TagFieldMerge"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tags_2`).
    const GATE: u32 = DATA + 0x2930;
    const MAGIC: u32 = 0x5e21_0024;

    // Script/config words: DATA + 0x10000 .. 0x10200.
    const CFG: u32 = DATA + 0x10000;
    const C_RAW_CNT: u32 = 0x00;
    const CFG_FIND: u32 = 0x08;
    const CFG_MUTATE: u32 = 0x10;
    const CFG_RAW_RET: u32 = 0x18; // 16 u64
    const CFG_TS_RET: u32 = 0x98;
    const CFG_DATE_RET: u32 = 0xa0;

    // Call journals: DATA + 0x11000 .. 0x11400.
    const JOURNAL: u32 = DATA + 0x11000; // 16 * (a0, a1, a2) u64
    const J_FIND: u32 = DATA + 0x11200; // a0, a1
    const J_TS: u32 = DATA + 0x11240; // 9 tm words
    const J_DATE: u32 = DATA + 0x11300; // a0..a3

    const RESULT: u32 = DATA + 0x12000;

    // Fixture buffers: DATA + 0x20000 .. 0x24000.
    const RECORD: u32 = DATA + 0x20000;
    const NAME: u32 = DATA + 0x21000;
    const DATA_BUF: u32 = DATA + 0x22000;

    fn journal(c: &mut Cpu, at: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at.wrapping_add(8 * i as u32), *v);
        }
    }

    fn next_count(c: &mut Cpu, off: u32) -> u32 {
        let n = c.bus.read32(CFG + off);
        c.bus.write32(CFG + off, n.wrapping_add(1));
        n
    }

    fn reset(c: &mut Cpu) {
        for i in 0..(0x200u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x400u32 / 8) {
            c.bus.write64(DATA + 0x11000 + 8 * i, 0);
        }
        c.bus.write64(RESULT, 0);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_tag_field_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_find),
                ssx3_ee::s14::f_003eb6d8__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        journal(c, J_FIND, &[a0, a1]);
        let ans = c.bus.read64(CFG + CFG_FIND);
        // Caller-saved scratch (a real TagFieldFind clobbers these).
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tag_field_set_raw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_set_raw),
                ssx3_ee::s14::f_003eb1e0__generated,
            );
        }
        let n = next_count(c, C_RAW_CNT);
        let slot = n % 16;
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        journal(c, JOURNAL + 24 * slot, &[a0, a1, a2]);
        if c.bus.read32(CFG + CFG_MUTATE) != 0 {
            c.bus.write8(a2 as u32, 0);
        }
        let ans = c.bus.read64(CFG + CFG_RAW_RET + 8 * slot);
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ds_timetosecs(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ds_timetosecs),
                ssx3_ee::s14::f_003eb090__generated,
            );
        }
        let p = c.g[A0][0] as u32;
        let mut tm = [0u64; 9];
        for (i, w) in tm.iter_mut().enumerate() {
            *w = c.bus.read32(p.wrapping_add(4 * i as u32)) as u64;
        }
        journal(c, J_TS, &tm);
        let ans = c.bus.read64(CFG + CFG_TS_RET);
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tag_field_set_date(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_set_date),
                ssx3_ee::s14::f_003ec7e0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        journal(c, J_DATE, &[a0, a1, a2, a3]);
        let ans = c.bus.read64(CFG + CFG_DATE_RET);
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB6D8),
                fake_tag_field_find,
                prev_cell(fake_tag_field_find),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB1E0),
                fake_tag_field_set_raw,
                prev_cell(fake_tag_field_set_raw),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB090),
                fake_ds_timetosecs,
                prev_cell(fake_ds_timetosecs),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC7E0),
                fake_tag_field_set_date,
                prev_cell(fake_tag_field_set_date),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        reset(c);
        arm(c);
        r
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // The `memset` (0x00416210) call in the old date setters zeroes their private stack
    // `sDsTmK2`; the typed body writes the same words itself, so the old call record is dropped.
    fn drop_memset(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_6210 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    // --- TagFieldSetDateYMDHMS. ----------------------------------------------------------------
    // Branches: ds_timetosecs low word zero with nonzero high word (V0==0 -> a3 = 0) and nonzero
    // signed low word (a3 = epoch - adj wrapped and sign-extended); adj 0, +, -, 0x80000000;
    // y/mo/day/hour/min/sec edge values; record/len/name whole 64-bit pass-through. The tm record
    // journal checks all nine words (sec/min/hour/mday/mon/year/zero/zero/-1) and the call log
    // checks the ds_timetosecs stack pointer and the TagFieldSetDate argument lanes.

    wrapped!(old_set_date_ymdhms, ssx3_ee::s14::f_003ec8b8__generated);
    wrapped!(new_set_date_ymdhms, a_tag_field_set_date_ymdhms);

    #[test]
    fn tag_field_set_date_ymdhms_boundary() {
        const ENTRY: u32 = 0x003e_c8b8;
        fakes::boundary_mapped(
            old_set_date_ymdhms,
            new_set_date_ymdhms,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let ts_ret = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0x7fff_ffff,
                    5 => 0xffff_ffff_8000_0000,
                    6 => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                    _ => 0x8000_0000_0000_0001,
                };
                let date_ret = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x1234_5678_9abc_def0,
                    4 => 0x0000_0001_0000_0000,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(CFG + CFG_TS_RET, ts_ret);
                c.bus.write64(CFG + CFG_DATE_RET, date_ret);
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let record = hi | RECORD as u64;
                let len = if seed % 3 == 0 {
                    0xffff_ffff_0000_0100u64
                } else {
                    sx(0x100u32)
                };
                let name = hi ^ NAME as u64;
                let y = [1900u32, 1970, 2000, 0xffff_ffff, 0, r.next_u32()][(seed % 6) as usize];
                let mo = [1u32, 0, 12, 0xffff_ffff, 2, r.next_u32()][((seed / 2) % 6) as usize];
                let d = [1u32, 0, 31, 0xffff_ffff, r.next_u32()][((seed / 3) % 5) as usize];
                let h = [0u32, 23, 0xffff_ffff, r.next_u32()][((seed / 4) % 4) as usize];
                let mi = [0u32, 59, 0x8000_0000, r.next_u32()][((seed / 5) % 4) as usize];
                let s = [0u32, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, r.next_u32()]
                    [((seed / 2) % 6) as usize];
                let adj = [0u32, 1, 0xffff_ffff, 60, 0x8000_0000, r.next_u32()]
                    [((seed / 3) % 6) as usize];
                c.g[A0][0] = record;
                c.g[A1][0] = len;
                c.g[A2][0] = name;
                c.g[A3][0] = hi | sx(y);
                c.g[T0][0] = sx(mo);
                c.g[T1][0] = sx(d);
                c.g[T2][0] = sx(h);
                c.g[T3][0] = sx(mi);
                let sp = c.g[SP][0] as u32;
                c.bus.write64(sp, s as u64);
                c.bus.write64(sp.wrapping_add(8), adj as u64);
            },
            drop_memset,
            &[],
        );
    }

    // --- TagFieldSetDatePacked. ---------------------------------------------------------------
    // Branches: date/time bitfields across year/month/day/hour/minute/second edges (including
    // negative high bits), ds_timetosecs low word zero with high garbage vs nonzero signed word,
    // adj 0/+/-, and record/len/name whole 64-bit pass-through; the tm journal checks all nine
    // words and the TagFieldSetDate journal checks a0..a3.

    wrapped!(old_set_date_packed, ssx3_ee::s14::f_003ec9a0__generated);
    wrapped!(new_set_date_packed, a_tag_field_set_date_packed);

    #[test]
    fn tag_field_set_date_packed_boundary() {
        const ENTRY: u32 = 0x003e_c9a0;
        fakes::boundary_mapped(
            old_set_date_packed,
            new_set_date_packed,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let ts_ret = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0x7fff_ffff,
                    5 => 0xffff_ffff_8000_0000,
                    6 => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                    _ => 0x8000_0000_0000_0001,
                };
                let date_ret = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x1234_5678_9abc_def0,
                    4 => 0x0000_0001_0000_0000,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.bus.write64(CFG + CFG_TS_RET, ts_ret);
                c.bus.write64(CFG + CFG_DATE_RET, date_ret);
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let record = hi | RECORD as u64;
                let len = if seed % 3 == 0 {
                    0xffff_ffff_0000_0100u64
                } else {
                    sx(0x100u32)
                };
                let name = hi ^ NAME as u64;
                let date = match seed % 6 {
                    0 => (2000u32 << 16) | (12 << 8) | 31,
                    1 => (1900u32 << 16) | (1 << 8) | 1,
                    2 => (0xffffu32 << 16) | (0xff << 8) | 0xff,
                    3 => 0,
                    _ => r.next_u32(),
                };
                let time = match (seed / 3) % 4 {
                    0 => 0,
                    1 => (23u32 << 16) | (59 << 8) | 59,
                    2 => 0x00ff_ffff,
                    _ => r.next_u32(),
                };
                let adj =
                    [0u32, 1, 0xffff_ffff, 0x8000_0000, 60, r.next_u32()][(seed / 2) as usize % 6];
                c.g[A0][0] = record;
                c.g[A1][0] = len;
                c.g[A2][0] = name;
                c.g[A3][0] = hi | sx(date);
                c.g[T0][0] = sx(time);
                c.g[T1][0] = sx(adj);
            },
            drop_memset,
            &[],
        );
    }

    // --- TagFieldCopyField. --------------------------------------------------------------------
    // Branches: TagFieldFind returns 0 (return 0, no SetRaw); returns the data start (no
    // back-up); returns a pointer preceded by a control byte (< 0x20, no back-up); backs up over
    // one or several field bytes (>= 0x20) to a control byte or to the data start; the SetRaw
    // answer passes through whole 64 bits; record/len/name whole 64-bit lanes reach both callees.
    // The fake TagFieldFind clobbers a2/a3 so the old body's leftover lanes are zeroed too.

    wrapped!(old_copy_field, ssx3_ee::s14::f_003eca88__generated);
    wrapped!(new_copy_field, a_tag_field_copy_field);

    #[test]
    fn tag_field_copy_field_boundary() {
        const ENTRY: u32 = 0x003e_ca88;
        fakes::boundary(old_copy_field, new_copy_field, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            // Data bytes: field bytes [abna], controls [0x01, 0x1f], field "me=1x",
            // control 0x09, space, NUL.
            let bytes: [u8; 16] = [
                b'a', b'b', b'n', b'a', 0x01, 0x1f, b'm', b'e', b'=', b'1', b'x', 0x09, b' ', 0, 0,
                0,
            ];
            for (i, b) in bytes.iter().enumerate() {
                c.bus.write8(DATA_BUF + i as u32, *b);
            }
            fill(c, &mut r, DATA_BUF + 16, 0x40 / 4);
            let find = match seed % 6 {
                0 => 0,
                1 => DATA_BUF as u64,
                2 => (DATA_BUF + 3) as u64,
                3 => (DATA_BUF + 10) as u64,
                4 => (DATA_BUF + 6) as u64,
                _ => (DATA_BUF + 13) as u64,
            };
            c.bus.write64(CFG + CFG_FIND, find);
            let raw_ret = match (seed / 3) % 8 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0xffff_ffff_8000_0000,
                4 => 0x0000_0001_0000_0000,
                5 => 0x1234_5678_9abc_def0,
                6 => 0x7fff_ffff,
                _ => 0xffff_ffff,
            };
            c.bus.write64(CFG + CFG_RAW_RET, raw_ret);
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            let record = hi | RECORD as u64;
            let len = if seed % 2 == 0 {
                hi | 0x100u64
            } else {
                sx(0x100u32)
            };
            let name = hi ^ NAME as u64;
            c.g[A0][0] = record;
            c.g[A1][0] = len;
            c.g[A2][0] = name;
            c.g[A3][0] = sx(DATA_BUF);
            c.g[T0][0] = 0;
            c.g[T1][0] = 0;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0;
        });
    }

    // --- TagFieldMerge. ------------------------------------------------------------------------
    // Branches: empty/whitespace-only data (return 0); one and several tokens; whitespace skip
    // (<= 0x20) and token-rest skip (>= 0x20); '='-prefixed and ':'-prefixed stop tokens; the
    // post-SetRaw byte reread seeing a zeroed token start (fake mutates the data byte when
    // CFG_MUTATE is set) and a normal byte; SetRaw answers signed-positive, zero, signed-negative
    // and high-word-only-positive (full 64-bit compare); data pointer high half preserved into
    // the first SetRaw call and cleared after increment; whole 64-bit record/len lanes.

    wrapped!(old_merge, ssx3_ee::s14::f_003ecb00__generated);
    wrapped!(new_merge, a_tag_field_merge);

    #[test]
    fn tag_field_merge_boundary() {
        const ENTRY: u32 = 0x003e_cb00;
        fakes::boundary(old_merge, new_merge, 160, &|c, seed| {
            let _ = prepare(c, seed, ENTRY);
            let script: &[u8] = match seed % 10 {
                0 => b"" as &[u8],
                1 => b"a=1" as &[u8],
                2 => b"  a=1\tb=2" as &[u8],
                3 => b"  a=1   =   " as &[u8],
                4 => b"a=1 : tail" as &[u8],
                5 => b"a=1 b=2 c=3" as &[u8],
                6 => b"=start" as &[u8],
                7 => b":start" as &[u8],
                8 => b"\x01\x1fa=1\x02b=2\x03" as &[u8],
                _ => b"x=1=y" as &[u8],
            };
            for i in 0..0x80u32 {
                c.bus.write8(DATA_BUF + i, 0);
            }
            for (i, b) in script.iter().enumerate() {
                c.bus.write8(DATA_BUF + i as u32, *b);
            }
            // Answers rotate by seed so the first call sees every signedness case.
            let answers: [u64; 8] = [
                1,
                0,
                u64::MAX,
                0x0000_0000_8000_0000,
                0x0000_0001_0000_0000,
                0xffff_ffff_8000_0000,
                2,
                0x7fff_ffff_ffff_ffff,
            ];
            for i in 0..16usize {
                let v = answers[(i + seed as usize) % answers.len()];
                c.bus.write64(CFG + CFG_RAW_RET + 8 * i as u32, v);
            }
            c.bus.write32(CFG + CFG_MUTATE, (seed % 7 == 0) as u32);
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            let record = hi | RECORD as u64;
            let len = if seed % 2 == 0 {
                hi | 0x100u64
            } else {
                sx(0x100u32)
            };
            let data_hi = if seed % 5 == 0 {
                0x1234_5600_0000_0000u64
            } else {
                0
            };
            let data = data_hi | DATA_BUF as u64;
            c.g[A0][0] = record;
            c.g[A1][0] = len;
            c.g[A2][0] = data;
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            c.g[T1][0] = 0;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0;
        });
    }
}
