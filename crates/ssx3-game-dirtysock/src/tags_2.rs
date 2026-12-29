//! Tag field writers, field copy and record merge.
//!
//! The writers assemble each field as owned bytes. Guest records borrow the finished text
//! for a single TagFieldSetRaw call. Native records use the same formatting methods.
//! The packed and split date setters lend a complete broken-down time to ds_timetosecs.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::tags::{TagRecord, append_text, find_in_text, store_field};
use crate::tags_3::string_in_text;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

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

// --- Field writers. -----------------------------------------------------------------------------

const HEX_HIGH: u32 = 0x0049_5fc0;
const HEX_LOW: u32 = 0x0049_60c0;
const STRUCTURE_PLAIN: u32 = 0x0049_64c0;
const DEFAULT_KEY: u32 = 0x004a_4a88;
const DATE_FORMAT: u32 = 0x0049_6a40;
#[cfg(test)]
const DS_TIMEINSECS: u32 = 0x003e_f088;
const STRING_FRAME: u32 = 0xa40;
const DATE_FRAME: u32 = 0x1b0;
const TOKEN_FRAME: u32 = 0x160;
const BINARY_FRAME: u32 = 0x1150;
const STRUCTURE_FRAME: u32 = 0xa70;
const ENCODED_FRAME: u32 = 0x1160;
const TOKEN_SHIFT: u32 = 0x003e_c138;
const STRING_SCAN: u32 = 0x003e_c1e8;
const STRING_WRITE: u32 = 0x003e_c248;
const BINARY_BYTE: u32 = 0x003e_c358;
const STRUCTURE_ITEM: u32 = 0x003e_c430;
const STRUCTURE_TRIM: u32 = 0x003e_c678;
const ENCODED_BYTE: u32 = 0x003e_c758;
const STRUCTURE_LABEL: u32 = 0x003e_c450;
const STRUCTURE_COUNT: u32 = 0x003e_c480;
const STRUCTURE_DIGIT: u32 = 0x003e_c560;
const STRUCTURE_COPY: u32 = 0x003e_c598;
const STRUCTURE_STRING: u32 = 0x003e_c5e8;
const MERGE_SPACE: u32 = 0x003e_cb84;
const MERGE_FIELD: u32 = 0x003e_cb40;
const MERGE_SKIP: u32 = 0x003e_cb68;

/// Deliver an event that is due at the loop head `head`.
pub(crate) fn poll(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

fn push_hex(c: &mut Cpu, field: &mut Vec<u8>, byte: u8) {
    field.push(c.lbu(HEX_HIGH + u32::from(byte)) as u8);
    field.push(c.lbu(HEX_LOW + u32::from(byte)) as u8);
}

/// A leading apostrophe marks a quoted value, so the text that is sent has a backquote before it.
/// `None` for any other text, which is sent as it is.
pub(crate) fn escaped_text(c: &mut Cpu, text: u32) -> Option<Vec<u8>> {
    if c.lbu(text) != u64::from(b'\'') {
        return None;
    }
    let mut escaped = vec![b'`'];
    append_text(c, &mut escaped, text);
    Some(escaped)
}

impl TagRecord {
    /// `int TagFieldSetToken(char* record, int len, const char* name, unsigned token)` (0x3ec0f8).
    /// Store a four-byte token most significant byte first, skipping spaces and controls.
    pub(crate) fn set_token(&mut self, c: &mut Cpu, name: u64, mut token: u64) -> R<u64> {
        let mut field = self.prefix(c, name);
        let empty = token == 0;
        while token != 0 {
            if (token as i64) > 0x20ff_ffff {
                field.push((token >> 24) as u8);
            }
            token = sx((token as u32) << 8);
            if token != 0 {
                poll(c, TOKEN_SHIFT);
            }
        }
        // The zero token skips the loop and leaves the end of the prefix in v0.
        let len = field.len() as u32;
        self.finish(c, field, TOKEN_FRAME, 0, |base| {
            if empty { sx(base.wrapping_add(len)) } else { 0 }
        })
    }

    /// `int TagFieldSetString(char* record, int len, const char* name, const char* value)` (0x3ec180).
    /// Set a string from guest memory. A null value removes the field.
    pub(crate) fn set_string(&mut self, c: &mut Cpu, name: u64, value: u64) -> R<u64> {
        if value == 0 {
            return self.delete(c, name);
        }
        self.write_string(c, name, |c, i| c.lbu((value as u32).wrapping_add(i)) as u8)
    }

    /// `int TagFieldSetStringEscaped(char* record, int len, const char* name, const char* value)`
    /// (0x259288), for a record of its own.
    pub(crate) fn set_string_escaped(&mut self, c: &mut Cpu, name: u64, value: u64) -> R<u64> {
        match escaped_text(c, value as u32) {
            Some(text) => self.set_bytes(c, name, &text),
            None => self.set_string(c, name, value),
        }
    }

    /// Store a formatted string directly from its bytes, stopping at any embedded NUL.
    pub(crate) fn set_bytes(&mut self, c: &mut Cpu, name: u64, value: &[u8]) -> R<u64> {
        self.write_string(c, name, |_, i| value.get(i as usize).copied().unwrap_or(0))
    }

    fn write_string(
        &mut self,
        c: &mut Cpu,
        name: u64,
        read: impl Fn(&mut Cpu, u32) -> u8,
    ) -> R<u64> {
        let mut field = self.prefix(c, name);
        let mut scan = 0u32;
        loop {
            match read(c, scan) {
                0 => break,
                b' ' => {
                    field.push(b'"');
                    break;
                }
                _ => {
                    if scan != 0 {
                        poll(c, STRING_SCAN);
                    }
                    scan = scan.wrapping_add(1);
                }
            }
        }
        let mut at = 0u32;
        let mut byte = read(c, at);
        while byte != 0 {
            if !(b' '..=b'~').contains(&byte) || matches!(byte, b'=' | b'"' | b':' | b'%') {
                field.push(b'%');
                push_hex(c, &mut field, byte);
            } else {
                field.push(byte);
            }
            at = at.wrapping_add(1);
            byte = read(c, at);
            if byte != 0 {
                poll(c, STRING_WRITE);
            }
        }
        let quoted = read(c, scan) == b' ';
        if quoted {
            field.push(b'"');
        }
        self.finish(
            c,
            field,
            STRING_FRAME,
            0,
            |_| if quoted { 0x22 } else { 0x20 },
        )
    }

    /// `int TagFieldSetBinary(char* record, int len, const char* name, const void* data, int size)` (0x3ec300).
    /// Store binary data as a dollar sign followed by a hex pair per byte.
    pub(crate) fn set_binary(&mut self, c: &mut Cpu, name: u64, data: u64, size: u64) -> R<u64> {
        let mut field = self.prefix(c, name);
        field.push(b'$');
        let mut last = u64::from(b'$');
        let mut p = data as u32;
        let mut remaining = size as i64;
        while remaining > 0 {
            let byte = c.lbu(p) as u8;
            push_hex(c, &mut field, byte);
            last = u64::from(HEX_LOW + u32::from(byte));
            p = p.wrapping_add(1);
            // Only the initial comparison uses the whole size register.
            remaining = i64::from((remaining as i32).wrapping_sub(1));
            if remaining > 0 {
                poll(c, BINARY_BYTE);
            }
        }
        self.finish(c, field, BINARY_FRAME, 0, |_| last)
    }

    /// `int TagFieldSetStructure(char* record, int len, const char* name, const void* data, int size, const char* fmt)` (0x3ec3c0).
    /// Write structure members in template order. A star repeats the preceding type up to the data limit.
    pub(crate) fn set_structure(
        &mut self,
        c: &mut Cpu,
        name: u64,
        data: u64,
        size: u64,
        template: u64,
    ) -> R<u64> {
        let size = if (size as i64) < 0 {
            0x10000
        } else {
            size as u32
        };
        let end = sx((data as u32).wrapping_add(size));
        let mut field = self.prefix(c, name);
        let mut cursor = data;
        let mut fmt = template as u32;
        while c.lbu(fmt) != 0 {
            let (kind, count) = structure_item(c, &mut fmt);
            let p = cursor as u32;
            let (step, width, number) = match kind {
                b'b' => (1, 2, c.lbu(p)),
                b'w' => (2, 4, c.lhu(p)),
                b'l' => (4, 8, c.lw(p)),
                b'a' => (count.max(1), 0, 0),
                b's' => (count, 0, 0),
                _ => (0, 0, 0),
            };
            let start = cursor;
            if matches!(kind, b'b' | b'w' | b'l' | b'a' | b's') {
                cursor = sx(p.wrapping_add(step));
            }
            if cursor > end {
                break;
            }
            if width != 0 {
                structure_number(c, &mut field, number, width);
            } else if kind == b's' && start != 0 {
                structure_string(c, &mut field, p);
            }
            let next = fmt.wrapping_add(1);
            if c.lbu(next) != u64::from(b'*') {
                fmt = next;
            }
            if c.lbu(fmt) != 0 {
                poll(c, STRUCTURE_ITEM);
            }
        }
        // A null name and empty output have no preceding byte. Never look below the buffer for a comma.
        let mut before = u64::from(b',');
        if field.last() == Some(&b',') {
            loop {
                field.pop();
                before = field.last().copied().unwrap_or(0) as i8 as i64 as u64;
                if before != u64::from(b',') {
                    break;
                }
                poll(c, STRUCTURE_TRIM);
            }
        }
        self.finish(c, field, STRUCTURE_FRAME, 0, |_| before)
    }

    /// `int TagFieldSetEncoded(char* record, int len, const char* name, const char* key, const char* text)` (0x3ec6d0).
    /// Store an encoded string with a repeating key. Null and empty keys select the lobby default.
    pub(crate) fn set_encoded(&mut self, c: &mut Cpu, name: u64, key: u64, text: u64) -> R<u64> {
        let key = if key == 0 || c.lbu(key as u32) == 0 {
            DEFAULT_KEY
        } else {
            key as u32
        };
        let mut field = self.prefix(c, name);
        field.push(b'$');
        let mut last = u64::from(b'$');
        let mut k = key;
        let mut p = text as u32;
        let mut previous = 0u8;
        let mut byte = c.lbu(p) as u8;
        while byte != 0 {
            previous = (byte ^ previous).rotate_left(3) ^ c.lbu(k) as u8;
            k = k.wrapping_add(1);
            if c.lbu(k) == 0 {
                k = key;
            }
            push_hex(c, &mut field, previous);
            last = u64::from(field[field.len() - 1]);
            p = p.wrapping_add(1);
            byte = c.lbu(p) as u8;
            if byte != 0 {
                poll(c, ENCODED_BYTE);
            }
        }
        self.finish(c, field, ENCODED_FRAME, 0, |_| last)
    }

    /// `int TagFieldSetDate(char* record, int len, const char* name, unsigned seconds)` (0x3ec7e0).
    /// Store calendar date and time, using the lobby clock when the seconds word is zero.
    pub(crate) fn set_date(&mut self, c: &mut Cpu, name: u64, seconds: u64) -> R<u64> {
        use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
        let mut seconds = seconds as u32;
        if seconds == 0 {
            seconds = crate::lobbyutil_2::call_ds_timeinsecs(c)?;
        }
        let tm = crate::tags_4::seconds_to_calendar(c, seconds);
        let mut field = self.prefix(c, name);
        let parts = [
            tm.year.wrapping_add(YEAR_BASE),
            tm.mon.wrapping_add(1),
            tm.mday,
            tm.hour,
            tm.min,
            tm.sec,
        ];
        let line = sprintf_guest_format(c, DATE_FORMAT, &parts.map(|part| Arg::Int(sx(part))));
        let len = sx(line.len() as u32);
        field.extend(line);
        self.finish(c, field, DATE_FRAME, 0x30, |_| len)
    }
}

/// Skip an optional #name= and consume the decimal size, leaving fmt at the type letter.
fn structure_item(c: &mut Cpu, fmt: &mut u32) -> (u8, u32) {
    if c.lbu(*fmt) == u64::from(b'#') {
        *fmt = fmt.wrapping_add(1);
        loop {
            let byte = c.lbu(*fmt) as u8;
            if byte == 0 {
                break;
            }
            *fmt = fmt.wrapping_add(1);
            if byte == b'=' {
                break;
            }
            poll(c, STRUCTURE_LABEL);
        }
    }
    let mut count = 0u32;
    let mut byte = c.lbu(*fmt) as u8;
    while byte.is_ascii_digit() {
        count = count.wrapping_mul(10).wrapping_add(u32::from(byte - b'0'));
        *fmt = fmt.wrapping_add(1);
        byte = c.lbu(*fmt) as u8;
        if byte.is_ascii_digit() {
            poll(c, STRUCTURE_COUNT);
        }
    }
    (byte, count)
}

fn structure_number(c: &mut Cpu, field: &mut Vec<u8>, value: u64, width: usize) {
    let mut magnitude = value as u32;
    // Only -65535 through -1 carry a minus sign. Other words use unsigned hex.
    if value > 0xffff_ffff_ffff_0000 {
        field.push(b'-');
        magnitude = magnitude.wrapping_neg();
    }
    let mut digits = [0u8; 8];
    let mut start = width;
    while magnitude != 0 {
        start -= 1;
        digits[start] = c.lbu(HEX_LOW + (magnitude & 15)) as u8;
        magnitude >>= 4;
        if magnitude != 0 {
            poll(c, STRUCTURE_DIGIT);
        }
    }
    if start == 0 {
        field.extend_from_slice(&digits[..width]);
    } else {
        // Short fields need a separator. Zero is the empty field.
        for i in start..width {
            if digits[i] == 0 {
                break;
            }
            field.push(digits[i]);
            if i + 1 < width && digits[i + 1] != 0 {
                poll(c, STRUCTURE_COPY);
            }
        }
        field.push(b',');
    }
}

fn structure_string(c: &mut Cpu, field: &mut Vec<u8>, mut p: u32) {
    while c.lbu(p) != 0 {
        let byte = c.lbu(p) as u8;
        if c.lbu(STRUCTURE_PLAIN + u32::from(byte)) == 0 {
            field.push(b'%');
            push_hex(c, field, byte);
        } else {
            field.push(byte);
        }
        p = p.wrapping_add(1);
        if c.lbu(p) != 0 {
            poll(c, STRUCTURE_STRING);
        }
    }
    field.push(b',');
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
    // The broken-down time is lent to `ds_timetosecs` (at the old frame's address).
    let ret = lend(c, 0xd0, |c, base| {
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
        call_full(c, DS_TIMETOSECS, [sx(base), 0, 0, 0, 0, 0, 0, 0])
    })?;
    let secs = (ret as u32) as i32 as i64;
    let adj3 = if secs != 0 {
        sx((secs as u32).wrapping_sub(adj))
    } else {
        0
    };
    call_full(c, TAG_FIELD_SET_DATE, [record, len, name, adj3, 0, 0, 0, 0])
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
    let year = (date >> 16).wrapping_sub(YEAR_BASE);
    let mon = (((date as i32 >> 8) as u32) & 0xff).wrapping_sub(1);
    let mday = date & 0xff;
    let hour = ((time as i32 >> 16) as u32) & 0xff;
    let min = ((time as i32 >> 8) as u32) & 0xff;
    let sec = time & 0xff;
    // The broken-down time is lent to `ds_timetosecs` (at the old frame's address).
    let ret = lend(c, 0xa0, |c, base| {
        write_tm(c, base, sec, min, hour, mday, mon, year);
        call_full(c, DS_TIMETOSECS, [sx(base), 0, 0, 0, 0, 0, 0, 0])
    })?;
    let secs = (ret as u32) as i32 as i64;
    let adj3 = if secs != 0 {
        sx((secs as u32).wrapping_sub(adj))
    } else {
        0
    };
    call_full(c, TAG_FIELD_SET_DATE, [record, len, name, adj3, 0, 0, 0, 0])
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

impl TagRecord {
    /// [`tag_field_merge`] into a record of the caller's own.
    pub(crate) fn merge(&mut self, c: &mut Cpu, mut data: u32) {
        let Self::Owned { bytes, limit } = self else {
            unreachable!("a guest record is merged by the entry");
        };
        loop {
            match c.lbu(data) as u8 {
                0 | b'=' | b':' => return,
                0x01..=b' ' => {
                    data = data.wrapping_add(1);
                    poll(c, MERGE_SPACE);
                }
                _ => {
                    poll(c, MERGE_FIELD);
                    let mut field = Vec::new();
                    append_text(c, &mut field, data);
                    store_field(c, bytes, *limit, &field);
                    data = data.wrapping_add(1);
                    while c.lbu(data) >= 0x20 {
                        data = data.wrapping_add(1);
                        poll(c, MERGE_SKIP);
                    }
                }
            }
        }
    }

    /// The text of `name` in a record of the caller's own, in at most `size - 1` characters.
    pub(crate) fn string(&self, c: &mut Cpu, name: &[u8], size: i64) -> Vec<u8> {
        let Self::Owned { bytes, .. } = self else {
            unreachable!("a guest record is read where it is");
        };
        match find_in_text(c, bytes, name) {
            Some(at) => string_in_text(c, bytes, at, size).text().to_vec(),
            None => Vec::new(),
        }
    }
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

fn a_tag_field_set_token(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut record = TagRecord::guest(arg64(c, 0), arg64(c, 1));
    let result = record.set_token(c, arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, result);
}

fn a_tag_field_set_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut record = TagRecord::guest(arg64(c, 0), arg64(c, 1));
    let result = record.set_string(c, arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, result);
}

fn a_tag_field_set_binary(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut record = TagRecord::guest(arg64(c, 0), arg64(c, 1));
    let result = record.set_binary(c, arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_u64(c, ra, result);
}

fn a_tag_field_set_structure(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut record = TagRecord::guest(arg64(c, 0), arg64(c, 1));
    let result = record.set_structure(c, arg64(c, 2), arg64(c, 3), arg64(c, 4), arg64(c, 5));
    done_u64(c, ra, result);
}

fn a_tag_field_set_encoded(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut record = TagRecord::guest(arg64(c, 0), arg64(c, 1));
    let result = record.set_encoded(c, arg64(c, 2), arg64(c, 3), arg64(c, 4));
    done_u64(c, ra, result);
}

fn a_tag_field_set_date(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mut record = TagRecord::guest(arg64(c, 0), arg64(c, 1));
    let result = record.set_date(c, arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, result);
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
/// TagFieldSetString called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_set_string(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ec180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_set_string)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let mut record = TagRecord::guest(ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let result = record.set_string(c, ssx3_ee_rt::cpu::sx(x2), ssx3_ee_rt::cpu::sx(x3));
        done_u64(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TagFieldSetDate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tag_field_set_date(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ec7e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tag_field_set_date)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let mut record = TagRecord::guest(ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let result = record.set_date(c, ssx3_ee_rt::cpu::sx(x2), ssx3_ee_rt::cpu::sx(x3));
        done_u64(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_c0f8, a_tag_field_set_token, "TagFieldSetToken"),
    (0x003e_c180, a_tag_field_set_string, "TagFieldSetString"),
    (0x003e_c300, a_tag_field_set_binary, "TagFieldSetBinary"),
    (
        0x003e_c3c0,
        a_tag_field_set_structure,
        "TagFieldSetStructure",
    ),
    (0x003e_c6d0, a_tag_field_set_encoded, "TagFieldSetEncoded"),
    (0x003e_c7e0, a_tag_field_set_date, "TagFieldSetDate"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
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
            return fall_back(c, prev_cell(fake_tag_field_find));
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
            return fall_back(c, prev_cell(fake_tag_field_set_raw));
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
            return fall_back(c, prev_cell(fake_ds_timetosecs));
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
            return fall_back(c, prev_cell(fake_tag_field_set_date));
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
            hook(
                0x003e_b6d8,
                fake_tag_field_find,
                prev_cell(fake_tag_field_find),
            );
            hook(
                0x003e_b1e0,
                fake_tag_field_set_raw,
                prev_cell(fake_tag_field_set_raw),
            );
            hook(
                0x003e_b090,
                fake_ds_timetosecs,
                prev_cell(fake_ds_timetosecs),
            );
            hook(
                0x003e_c7e0,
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

    wrapped!(new_set_date_ymdhms, a_tag_field_set_date_ymdhms);

    #[test]
    fn tag_field_set_date_ymdhms_boundary() {
        const ENTRY: u32 = 0x003e_c8b8;
        fakes::boundary_mapped(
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

    wrapped!(new_set_date_packed, a_tag_field_set_date_packed);

    #[test]
    fn tag_field_set_date_packed_boundary() {
        const ENTRY: u32 = 0x003e_c9a0;
        fakes::boundary_mapped(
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

    wrapped!(new_copy_field, a_tag_field_copy_field);

    #[test]
    fn tag_field_copy_field_boundary() {
        const ENTRY: u32 = 0x003e_ca88;
        fakes::boundary(new_copy_field, 120, &|c, seed| {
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

    wrapped!(new_merge, a_tag_field_merge);

    #[test]
    fn tag_field_merge_boundary() {
        const ENTRY: u32 = 0x003e_cb00;
        fakes::boundary(new_merge, 160, &|c, seed| {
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

    // The six field writers fold CopyTag and the private calendar and format buffers.
    // Keep the call to SetRaw (or Delete), including the bytes behind its stack pointer.
    const WRITER_MAGIC: u32 = 0x7772_6974;
    const MODE: u32 = CFG;
    const FORMAT: u32 = DATA_BUF + 0x408;
    const INPUT: u32 = DATA_BUF + 0x28;
    const FIELD: u32 = DATA + 0x13000;
    const EVENTS: u32 = DATA + 0x15000;
    const STOP: u32 = 0xdead_0040;

    fn writer_call(c: &mut Cpu) {
        let mode = c.bus.read32(MODE);
        let at = JOURNAL + if c.pc == DS_TIMEINSECS { 0 } else { 0x40 };
        let call = [c.pc as u64, crate::tags::sp_token(c.g[SP][0]), c.g[V0][0]];
        journal(c, at, &call);
        if c.pc == DS_TIMEINSECS {
            if mode == 3 {
                c.pc = STOP;
                return;
            }
            c.g[V0][0] = if mode == 2 { 0xabcd_0123_3456_789a } else { 0 };
        } else {
            journal(c, at + 24, &[arg64(c, 0), arg64(c, 1)]);
            if c.pc == TAG_FIELD_SET_RAW {
                c.bus.write64(at + 40, arg64(c, 2));
                let ptr = arg(c, 2);
                for i in 0..0x2000 {
                    assert!(ptr >= c.g[SP][0] as u32 && ptr + i < crate::difftest::SP);
                    let byte = c.bus.read8(ptr + i);
                    c.bus.write8(FIELD + i, byte);
                    if byte == 0 {
                        break;
                    }
                    assert!(i < 0x1fff, "missing field terminator");
                }
            }
            if mode == 1 {
                c.pc = STOP;
                return;
            }
            if mode >= 2 {
                c.g[V0][0] = 0x9876_5432_8000_0042;
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn writer_raw(c: &mut Cpu) {
        if c.bus.read32(GATE) != WRITER_MAGIC {
            return fall_back(c, prev_cell(writer_raw));
        }
        writer_call(c);
    }

    fn writer_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != WRITER_MAGIC {
            return fall_back(c, prev_cell(writer_delete));
        }
        writer_call(c);
    }

    fn writer_clock(c: &mut Cpu) {
        if c.bus.read32(GATE) != WRITER_MAGIC {
            return fall_back(c, prev_cell(writer_clock));
        }
        writer_call(c);
    }

    fn writer_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != WRITER_MAGIC {
            return fall_back(c, prev_cell(writer_sprintf));
        }
        let (dest, fmt, sp) = (arg(c, 0), arg(c, 1), c.g[SP][0] as u32);
        let slots = [A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let len = ssx3_game_sys::printf::sprintf_entry(c, dest, fmt, &slots, sp);
        set_ret(c, len);
        c.pc = c.g[RA][0] as u32;
    }

    fn writer_event(c: &mut Cpu) -> bool {
        // The guest clock and CopyTag have their own checks. Compare this writer's back edges.
        if (0x003e_c0f8..0x003e_c8b8).contains(&c.pc) {
            let n = c.bus.read32(EVENTS);
            assert!(n < 512);
            c.bus.write32(EVENTS + 4 + n * 4, c.pc);
            c.bus.write32(EVENTS, n + 1);
        }
        false
    }

    fn writer_setup(c: &mut Cpu, entry: u32, seed: u32) {
        use crate::difftest::SP as STACK;
        let mut rng = fakes::machine(c, seed, entry as u64, 0);
        for reg in (1..=16).chain([18, 22]) {
            c.vu0().write_ctrl(reg, rng.next_u32());
        }
        crate::difftest::elf_image(c);
        hook(0x003e_b1e0, writer_raw, prev_cell(writer_raw));
        hook(0x003e_b918, writer_delete, prev_cell(writer_delete));
        hook(0x003e_f088, writer_clock, prev_cell(writer_clock));
        hook(0x0041_7828, writer_sprintf, prev_cell(writer_sprintf));
        c.bus.write32(GATE, WRITER_MAGIC);
        c.bus.write32(MODE, seed % 4);
        c.hooks.event = writer_event;
        c.next_event = 0;
        c.pc = entry;
        c.g[V0][0] = 0x7f11_2233_6677_8899;
        c.g[A0][0] = 0x1256_789a_0000_0000 | sx(RECORD + 8);
        c.g[A1][0] = 0x2389_abcd_0000_0100;
        c.g[A2][0] = if (seed / 4) % 2 == 0 { sx(NAME + 3) } else { 0 };
        put_text(c, NAME + 3, b"TEST");
        put_text(c, RECORD + 8, b"TEST=old\n");
        // A missing NUL must reach the journal even when the output is empty.
        for i in 0..0x1160 {
            c.bus.write8(STACK - 0x1160 + i, 0xd5);
        }
        c.bus.write8(STACK - 0xa70 - 1, 0); // no comma below the structure buffer
    }

    fn put_text(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, byte);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    fn writer_result(c: &mut Cpu, body: GuestFn) {
        body(c);
        let result = [
            c.g[V0][0],
            crate::tags::sp_token(c.g[SP][0]),
            c.pc as u64,
            c.f[0] as u64,
        ];
        journal(c, RESULT, &result);
        crate::tags::journal_vectors(c, RESULT + 0x100);
    }

    fn writer_map(_: &mut Cpu, args: &[u64; 7]) -> fakes::Map {
        match args[0] as u32 {
            0x003e_b198 | 0x003e_aeb8 | 0x0041_7828 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    // Cross each case with null/non-null names and four call modes. Modes 0 and 1 preserve
    // v0 on success and unwind respectively. Mode 2 returns a wide result and mode 3
    // interrupts the date's first call, when present.
    fn writer_boundary(entry: u32, new: GuestFn, cases: u32, setup: fn(&mut Cpu, u32)) {
        use crate::difftest::SP as STACK;
        fakes::boundary_mapped(
            new,
            8 * cases,
            &|c, seed| {
                writer_setup(c, entry, seed);
                setup(c, seed / 8);
            },
            writer_map,
            &[STACK - 0x1160..STACK - 0x1000],
        );
    }

    #[test]
    fn tag_field_set_token_boundary() {
        writer_boundary(
            0x003e_c0f8,
            |c| writer_result(c, a_tag_field_set_token),
            8,
            |c, case| {
                c.g[A3][0] = [
                    0,
                    0x20ff_ffff,
                    0x2100_0000,
                    0x4142_4344,
                    0x4120_7f21,
                    u64::MAX,
                    0x0000_0001_0112_3456,
                    0xffff_ffff_4112_3456,
                ][case as usize];
            },
        );
    }

    #[test]
    fn tag_field_set_string_boundary() {
        writer_boundary(
            0x003e_c180,
            |c| writer_result(c, a_tag_field_set_string),
            10,
            |c, case| {
                let all_bytes: [u8; 255] = std::array::from_fn(|i| (i + 1) as u8);
                let bytes: &[u8] = match case {
                    0 => b"delete",
                    1 => b"",
                    2 => b"two words",
                    3 => b" first",
                    4 => b"=\x1f\"%:!~\x7f\xff",
                    5 => b"tab\tand percent%",
                    6 => b"A",
                    7 => b"alias",
                    8 => b"abc",
                    _ => &all_bytes,
                };
                put_text(c, INPUT, bytes);
                c.g[A3][0] = match case {
                    0 => 0,
                    7 => c.g[A0][0],
                    8 => 1 << 32,
                    _ => sx(INPUT),
                };
            },
        );
    }

    #[test]
    fn tag_field_set_bytes_lends_the_complete_field() {
        let mut c = crate::difftest::fresh();
        writer_setup(&mut c, 0x003e_c180, 2);
        c.next_event = u64::MAX;
        // The field divider (game data at gp + 0x1980, a newline in the game) that ends a
        // record's last field.
        let divider = (c.g[GP][0] as u32).wrapping_add(0x1980);
        c.bus.write8(divider, b'\n');
        // The hex digit tables of the escapes (game data at 0x495fc0 and 0x4960c0): a byte's
        // high and low digit.
        let digits = b"0123456789abcdef";
        for byte in 0..256u32 {
            c.bus.write8(HEX_HIGH + byte, digits[byte as usize >> 4]);
            c.bus.write8(HEX_LOW + byte, digits[byte as usize & 15]);
        }
        let mut owned = TagRecord::new(32);
        owned.set_bytes(&mut c, sx(NAME + 3), b"unquoted").unwrap();
        owned.lend(&mut c, FIELD);
        assert_eq!(
            &c.bus.ram[FIELD as usize..FIELD as usize + 15],
            b"TEST=unquoted\n\0"
        );

        // A thousand escapes alone exceed the original 0xa00-byte field area.
        let mut record = TagRecord::guest(sx(RECORD + 8), 0x100);
        let mut text = vec![b'%'; 1000];
        text.extend_from_slice(b"\0ignored");
        let result = record.set_bytes(&mut c, sx(NAME + 3), &text).unwrap();
        assert_eq!(result, 0x9876_5432_8000_0042);
        assert_eq!(c.g[SP][0], u64::from(crate::difftest::SP));
        let mut expected = b"TEST=".to_vec();
        expected.extend(b"%25".repeat(1000));
        expected.push(0);
        for (i, byte) in expected.into_iter().enumerate() {
            assert_eq!(c.bus.read8(FIELD + i as u32), byte, "field byte {i}");
        }
    }

    #[test]
    fn tag_field_set_binary_boundary() {
        writer_boundary(
            0x003e_c300,
            |c| writer_result(c, a_tag_field_set_binary),
            6,
            |c, case| {
                put_text(c, INPUT, b"\x01\x00\x89\xfe\xff");
                c.g[A3][0] = sx(INPUT);
                c.g[T0][0] = [0, 1, 5, 1 << 32, 0xffff_ffff_0000_0003, u64::MAX][case as usize];
            },
        );
    }

    #[test]
    fn tag_field_set_structure_boundary() {
        // Exact end and partial loads, small negative cutoff, short and full widths,
        // zero fields, repeat, optional labels, counts, skips and escaped strings.
        writer_boundary(
            0x003e_c3c0,
            |c| writer_result(c, a_tag_field_set_structure),
            20,
            |c, case| {
                let (fmt, size): (&[u8], u64) = match case {
                    0 => (b"", 0),
                    1 => (b"l*", 4),
                    2 => (b"l*", 7),
                    3 => (b"l*", 20),
                    4 => (b"#row=ba:w", 4),
                    5 => (b"b3al", 8),
                    6 => (b"12al", u64::MAX),
                    7 => (b"0abw", 4),
                    8 => (b"4s4s4s", 12),
                    9 => (b"4s", 3),
                    10 => (b"b:0b", 0),
                    11 => (b"w*", 8),
                    12 => (b"#unfinished", 1),
                    13 => (b"b*", 12),
                    14 => (b"l*", 12),
                    16 => (b"65536ab", u64::MAX),
                    17 => (b"l", 4),
                    18 => (b"4s", 4),
                    19 => (b"12ab", 13),
                    _ => (b"4s4s4s", 12),
                };
                put_text(c, FORMAT, fmt);
                if case == 16 {
                    c.sb(INPUT + 65536, 0x41);
                } else if case == 17 {
                    // Stop copying a short number at an embedded table NUL.
                    c.sw(INPUT, 0xa0);
                    c.sb(HEX_LOW, 0);
                } else if case == 19 {
                    c.sb(INPUT + 12, 0x4e);
                    c.sb(INPUT + 13, 0xa1);
                }
                if case == 8 || case == 9 {
                    put_text(c, INPUT, b"1 %\0x,y\0AB:\0");
                } else if case < 14 {
                    for (i, word) in [
                        0x1234_5601,
                        0xffff_0000,
                        0xffff_0001,
                        0xffff_ffff,
                        0x0abc_def0,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        c.bus.write32(INPUT + 4 * i as u32, word);
                    }
                }
                c.g[A3][0] = if case == 18 { 0 } else { sx(INPUT) };
                c.g[T0][0] = size;
                c.g[T1][0] = sx(FORMAT);
            },
        );
    }

    #[test]
    fn tag_field_set_encoded_boundary() {
        writer_boundary(
            0x003e_c6d0,
            |c| writer_result(c, a_tag_field_set_encoded),
            12,
            |c, case| {
                // A null key selects the default before reading the first byte.
                put_text(c, 0, b"z");
                put_text(c, FORMAT, b"abc");
                let bytes: &[u8] = match case / 3 {
                    0 => b"",
                    1 => b"x",
                    2 => b"repeat key",
                    _ => b"\x01\xff\xfe\x7f",
                };
                put_text(c, INPUT, bytes);
                c.g[A3][0] = [0, sx(FORMAT + 3), sx(FORMAT)][(case % 3) as usize];
                c.g[T0][0] = sx(INPUT);
            },
        );
    }

    #[test]
    fn tag_field_set_date_boundary() {
        writer_boundary(
            0x003e_c7e0,
            |c| writer_result(c, a_tag_field_set_date),
            7,
            |c, case| {
                crate::difftest::put_c_str(c, DATE_FORMAT, "%d-%d-%d %d:%02d:%02d");
                c.g[A3][0] = [
                    0,
                    1,
                    1 << 32,
                    951_827_696,
                    1_700_000_000,
                    0x8000_0000,
                    u64::MAX,
                ][case as usize];
            },
        );
    }
}
