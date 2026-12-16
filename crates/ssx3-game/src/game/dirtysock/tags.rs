//! `src/dirtysock/tags.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::at as at_2;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::open;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::spv;
pub(crate) use crate::game::fe::feasyncfile::p;
pub(crate) use crate::game::fe::festaterewards::r;
pub(crate) use crate::game::main::gamemode::low;

use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x003e_b840, tag_field_find_2, "TagFieldFind2"),
    (0x003e_be40, tag_field_set_number, "TagFieldSetNumber"),
    (0x003e_bf28, tag_field_set_flags, "TagFieldSetFlags"),
    (0x003e_bfc8, tag_field_set_address, "TagFieldSetAddress"),
    (0x003e_c0f8, tag_field_set_token, "TagFieldSetToken"),
    (0x003e_c180, tag_field_set_string, "TagFieldSetString"),
    (0x003e_c300, tag_field_set_binary, "TagFieldSetBinary"),
    (0x003e_c3c0, tag_field_set_structure, "TagFieldSetStructure"),
    (0x003e_c6d0, tag_field_set_encoded, "TagFieldSetEncoded"),
    (0x003e_c7e0, tag_field_set_date, "TagFieldSetDate"),
];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::callee::TAG_FIELD_COPY;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::callee::TAG_FIELD_SET_RAW;

    pub(crate) use crate::game::fe::festaterewards::callee::TAG_FIELD_COPY_TAG;
    pub(crate) use crate::game::fe::festaterewards::callee::TAG_FIELD_SET_RAW as TAG_FIELD_SET_RAW_2;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::TAG_FIELD_FIND;
    pub(crate) use crate::game::fe::festatetrophyroom::callee::MEMSET;
    pub(crate) use crate::game::fe::festatetrophyroom::callee::SPRINTF;
    pub(crate) use crate::game::fe::ovstatehud::callee::STRCPY;
    pub(crate) use crate::game::lib::libc::callee::MEMCPY;

    pub(crate) use crate::game::movie::movieplayer::callee::TAG_FIELD_GET_STRING;

    use crate::call::Callee;
    use ssx3_ee as ee;

    pub const TAG_FIELD_DELETE: Callee = Callee {
        addr: 0x003e_b918,
        f: ee::s14::TagFieldDelete,
    };
    pub const TAG_FIELD_SET_NUMBER: Callee = Callee {
        addr: 0x003e_be40,
        f: ee::s14::TagFieldSetNumber,
    };

    pub const TAG_FIELD_SET_ADDRESS: Callee = Callee {
        addr: 0x003e_bfc8,
        f: ee::s14::TagFieldSetAddress,
    };
    pub const TAG_FIELD_SET_STRING: Callee = Callee {
        addr: 0x003e_c180,
        f: ee::s14::TagFieldSetString,
    };

    pub const DS_SECSTOTIME: Callee = Callee {
        addr: 0x003e_aeb8,
        f: ee::s14::ds_secstotime,
    };

    pub const DS_TIMEINSECS: Callee = Callee {
        addr: 0x003e_f088,
        f: ee::s14::ds_timeinsecs,
    };

    pub const STRCAT: Callee = Callee {
        addr: 0x0041_62d0,
        f: ee::s15::strcat,
    };
}

// ---------------------------------------------------------------------------
// Tag-record tables and globals (addresses from the reference's `D_` names).

/// Character-class table `D_004964C0`: class 1 = delimiter, >= 2 = name
/// chars (meaning inferred: values >= 2 act as per-character keys, since
/// the compare is `a == b`).
const CLASS_TABLE: u32 = 0x0049_64c0;
/// Byte-equivalence/fold table folded from `0x490000 + 0x63c0` in
/// `TagFieldFind` (name inferred: indexed by the raw byte, compared as
/// `tbl[name[i]] == tbl[record[i]]`).
#[cfg(test)]
const TAG_CHAR_CLASS: u32 = 0x0049_63c0;
/// Field-separator byte (`D_004A4A70`), at gp+0x1980.
#[cfg(test)]
const FIELD_SEP_GP: u32 = 0x1980;
/// `sprintf` format for `TagFieldSetDate` (`D_00496A40`).
const DATE_FMT: u32 = 0x0049_6a40;

/// Default decode key `D_004A4A88` for a null/empty key.
const TAG_FALLBACK_KEY: u32 = 0x004a_4a88;
/// Byte -> high hex char table (`D_00495FC0`; encode).
const HEX_ENCODE_HI: u32 = 0x0049_5fc0;
/// Byte -> low hex char table (`D_004960C0`; encode).
const HEX_ENCODE_LO: u32 = 0x0049_60c0;
/// `%xx` decode table for the first hex digit (`D_004961C0`).
#[cfg(test)]
const HEX_DECODE_HI: u32 = 0x0049_61c0;
/// `%xx` decode table for the second hex digit (`D_004962C0`); also the
/// table `TagFieldGetBinary` uses for every hex digit of its `b`/`w`/`l`
/// values.
#[cfg(test)]
const HEX_DECODE_LO: u32 = 0x0049_62c0;
/// Month-length table `D_004969E0` that `ds_secstotime` walks (plain year,
/// then the leap row at word 12).
const MONTH_DAYS: u32 = 0x0049_69e0;
/// `lui` page of the read-only tag tables above (`CLASS_TABLE`, `HEX_*`,
/// `DATE_FMT`, `MONTH_DAYS`).
const TAG_TABLE_PAGE: u64 = 0x0049_0000;
/// `lui` page of the tag-name strings (`TAG_NAME_ADDR`, `EMPTY_NAME`,
/// `TAG_FALLBACK_KEY`).
const TAG_STRING_PAGE: u64 = 0x004a_0000;

// `sDsTmK2` broken-down time fields (reference field order).
const TM_SEC: u32 = 0x00;
const TM_MIN: u32 = 0x04;
const TM_HOUR: u32 = 0x08;
const TM_MDAY: u32 = 0x0c;
const TM_MON: u32 = 0x10;
const TM_YEAR: u32 = 0x14;
const TM_YDAY: u32 = 0x1c;
const TM_ISDST: u32 = 0x20;

/// Calendar year of `tm_year` 0.
const YEAR_BASE: u32 = 1900;
/// Unix epoch year (the zero point of the seconds counts).
const EPOCH_YEAR: u32 = 1970;

// ---------------------------------------------------------------------------
// Dirtysock tag fields.

/// `lb off(reg)` (zero-extended).
#[inline]
pub(crate) fn lbu_r(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(low(c, reg).wrapping_add(off)).lbu(c)
}

// ---------------------------------------------------------------------------
// Tag fields.

/// `void TagFieldSetToken(TagField* self, u32 id, char* str, u32 token)`
/// (0x3ec0f8): copy the current tag into a stack buffer, append the token as
/// up to three characters (big-endian order) and set the field.
pub fn tag_field_set_token(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        open(c, 0x160);
        let sp0 = spv(c);
        c.sq(17, at_2(sp0, 0x140));
        c.sq(18, at_2(sp0, 0x130));
        c.g[S1][0] = c.g[A0][0];
        c.sq(16, at_2(sp0, 0x150));
        c.g[S2][0] = c.g[A1][0];
        c.sd(at_2(sp0, 0x120), c.g[RA][0]);
        c.g[S0][0] = c.g[A3][0];
        c.g[A1][0] = c.g[SP][0];
        callee::TAG_FIELD_COPY.call(c, 0x003e_c120)?;
        c.g[V1][0] = c.g[V0][0];
        let token = c.g[S0][0];
        if token != 0 {
            c.cycles += 4;
            c.g[A0][0] = 0x20ff_ffff;
            c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[S0][0] as i64)) as u64;
            loop {
                c.cycles += 2;
                let skip = c.g[V0][0] == 0;
                c.g[V0][0] = sx((((c.g[S0][0] as u32) as i32) >> 24) as u32);
                if !skip {
                    c.cycles += 2;
                    c.sb(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = sx(at_2(c.g[V1][0] as u32, 1));
                }
                c.cycles += 3;
                c.g[S0][0] = sx((c.g[S0][0] as u32) << 8);
                let more = c.g[S0][0] != 0;
                c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003e_c138);
                }
            }
        }
        c.cycles += 11;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S2][0];
        c.sb(c.g[V1][0] as u32, 0);
        c.g[A2][0] = c.g[SP][0];
        callee::TAG_FIELD_SET_RAW.call(c, 0x003e_c168)?;
        c.lq(16, at_2(sp0, 0x150));
        c.lq(17, at_2(sp0, 0x140));
        c.lq(18, at_2(sp0, 0x130));
        c.g[RA][0] = c.ld(at_2(sp0, 0x120));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx(at_2(sp0, 0x160));
        c.pc = ra;
        Ok(())
    })
}

/// `void TagFieldSetFlags(Tag tag, int flags, void* format, int value)`
/// (0x3ebf28): copy `tag` to a stack buffer, append the value's base-32 digits
/// from the table at `0x4965c0` and set the flags field with the result.
pub fn tag_field_set_flags(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x160);
        frame.save(c, S1, 0x140);
        frame.save(c, S2, 0x130);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x150);
        c.g[S2][0] = c.g[A1][0];
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x120);
        c.g[S0][0] = c.g[A3][0];
        call_ptr(c, 0x003e_b198, 0x003e_bf50)?; // TagFieldCopyTag
        c.g[A1][0] = 0x0049_0000;
        c.g[V1][0] = c.g[V0][0];
        let no_value = c.g[S0][0] == 0;
        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x65c0));
        // `zero` means the common tail (A0 = S1) runs; `add_one` is its +1.
        let mut zero = no_value;
        let mut add_one = no_value;
        if !no_value {
            c.cycles += 3;
            c.g[V0][0] = Addr(c.g[A0][0] as u32).lb(c);
            if c.g[V0][0] == 0 {
                zero = true;
            } else {
                c.cycles += 1;
                c.g[V0][0] = c.g[S0][0] & 1;
                loop {
                    c.cycles += 2;
                    let bit_clear = c.g[V0][0] == 0;
                    c.g[S0][0] = sx(((c.g[S0][0] as u32) as i32 >> 1) as u32);
                    if !bit_clear {
                        c.cycles += 3;
                        c.g[V0][0] = Addr(c.g[A0][0] as u32).lbu(c);
                        c.sb(c.g[V1][0] as u32, c.g[V0][0]);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                    }
                    c.cycles += 2;
                    let end = c.g[S0][0] == 0;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
                    if end {
                        zero = true;
                        add_one = true;
                        break;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = Addr(c.g[A0][0] as u32).lb(c);
                    let cont = c.g[V0][0] != 0;
                    c.g[V0][0] = c.g[S0][0] & 1;
                    if !cont {
                        zero = true;
                        add_one = true;
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_bf70);
                    }
                }
            }
        }
        if zero {
            if add_one {
                c.cycles += 1;
            }
            c.g[A0][0] = c.g[S1][0];
        }
        c.cycles += 10;
        c.g[A1][0] = c.g[S2][0];
        c.sb(c.g[V1][0] as u32, 0);
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x003e_b1e0, 0x003e_bfac)?; // TagFieldSetRaw
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore_ra(c, 0x120);
        frame.close(c);
        Ok(())
    });
}

/// `lbu` of `a + off`.
#[inline(always)]
pub(crate) fn lbu(c: &mut Cpu, a: u32, off: u32) -> u64 {
    Addr(p(a, off)).lbu(c)
}
// D_004960C0: low nibble -> character

pub fn tag_field_set_binary(c: &mut Cpu) {
    guest(c, |c| {
        'b_3ec38c: {
            c.cycles += 17;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1150));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1120));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1110));
            c.g[S2][0] = c.g[A0][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x1140));
            c.g[S3][0] = c.g[A1][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x1130));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x1100), c.g[RA][0]);
            c.g[S1][0] = c.g[T0][0];
            c.g[S0][0] = c.g[A3][0];
            c.g[RA][0] = sx(0x003ec330);
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, 0x003eb198, 0x003ec330)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[V0][0] = 0x24;
            c.sb(c.g[A0][0] as u32, c.g[V0][0]);
            let t = (c.g[S1][0] as i64) <= 0;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
            if t {
                break 'b_3ec38c;
            } else {
                c.cycles += 5;
                c.g[V0][0] = 0x490000;
                c.g[V1][0] = 0x490000;
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5fc0));
                c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x60c0));
                'l_3ec358: loop {
                    c.cycles += 13;
                    c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                    c.sb(c.g[A0][0] as u32, c.g[V1][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                    c.sb(c.g[A0][0] as u32, c.g[V1][0]);
                    let t = (c.g[S1][0] as i64) > 0;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if crate::events::event_due(c) {
                            crate::events::deliver_event_here(c, 0x003ec358);
                        }
                        continue 'l_3ec358;
                    } else {
                        break 'b_3ec38c;
                    }
                }
            }
        }
        c.cycles += 12;
        c.sb(c.g[A0][0] as u32, 0u64);
        c.g[A1][0] = c.g[S3][0];
        c.g[A0][0] = c.g[S2][0];
        c.g[RA][0] = sx(0x003ec3a0);
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x003eb1e0, 0x003ec3a0)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x1140));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x1130));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1120));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1110));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1100));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1150));
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Tag fields.

// ---------------------------------------------------------------------------
// Tag fields.

/// `void TagFieldSetNumber(TagField* record, char* out, ...)` (0x3ebe40):
/// format `value` in decimal into a temporary buffer and store it through the
/// tag field's append/terminate helpers. This one is a resume point list: the
/// two division/character loops can be re-entered after a host-thread unwind,
/// so every `pc` the generated dispatcher can continue at is accepted.
pub fn tag_field_set_number(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc;
        loop {
            match pc {
                0x003e_be40 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx(r(c, SP).wrapping_sub(0x160));
                    c.sq(17, p(r(c, SP), 0x140));
                    c.sq(18, p(r(c, SP), 0x130));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(16, p(r(c, SP), 0x150));
                    c.g[S2][0] = c.g[A1][0];
                    c.sd(p(r(c, SP), 0x120), c.g[RA][0]);
                    c.g[S0][0] = c.g[A3][0];
                    c.g[A1][0] = c.g[SP][0];
                    callee::TAG_FIELD_COPY_TAG.call(c, 0x003e_be68)?;
                    let non_negative = (c.g[S0][0] as i64) >= 0;
                    c.g[A2][0] = c.g[V0][0];
                    pc = if non_negative {
                        0x003e_be80
                    } else {
                        0x003e_be70
                    };
                }
                0x003e_be70 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x2d;
                    c.g[S0][0] = sx(0u32.wrapping_sub(r(c, S0)));
                    c.sb(r(c, A2), c.g[V0][0]);
                    c.g[A2][0] = sx(p(r(c, A2), 0x1));
                    pc = 0x003e_be80;
                }
                0x003e_be80 => {
                    c.cycles += 3;
                    c.g[A0][0] = sx(p(r(c, A2), 0x1f));
                    let no_digits = (c.g[S0][0] as i64) <= 0;
                    c.sb(p(r(c, A2), 0x1f), 0);
                    pc = if no_digits { 0x003e_bec8 } else { 0x003e_be8c };
                }
                0x003e_be8c => {
                    c.cycles += 3;
                    c.g[A1][0] = 0xa;
                    c.g[A3][0] = 0;
                    c.div(0, 16, 5);
                    pc = 0x003e_be98;
                }
                0x003e_be98 => {
                    c.cycles += 2;
                    if c.g[A1][0] == c.g[A3][0] {
                        pc = 0x003e_bea0;
                    } else {
                        pc = 0x003e_bea0;
                    }
                }
                0x003e_bea0 => {
                    c.cycles += 8;
                    c.g[A0][0] = sx(r(c, A0).wrapping_sub(0x1));
                    c.g[V0][0] = c.hi[0];
                    c.g[V1][0] = c.lo[0];
                    c.g[V0][0] = sx(r(c, V0).wrapping_add(0x30));
                    c.g[S0][0] = c.g[V1][0];
                    c.sb(r(c, A0), c.g[V0][0]);
                    if c.g[A1][0] == c.g[A3][0] {
                        pc = 0x003e_bec0;
                    } else {
                        pc = 0x003e_bec0;
                    }
                }
                0x003e_bec0 => {
                    c.cycles += 2;
                    if (c.g[S0][0] as i64) > 0 {
                        c.div(0, 16, 5);
                        if event_due(c) && deliver_event(c, 0x003e_be98) {
                            return Ok(());
                        }
                        pc = 0x003e_be98;
                    } else {
                        pc = 0x003e_bec8;
                    }
                }
                0x003e_bec8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lbu(r(c, A0));
                    if c.g[V0][0] != 0 {
                        c.g[V0][0] = c.lbu(r(c, A0));
                        pc = 0x003e_bee4;
                    } else {
                        pc = 0x003e_bed4;
                    }
                }
                0x003e_bed4 => {
                    c.cycles += 3;
                    c.g[A0][0] = sx(r(c, A0).wrapping_sub(0x1));
                    c.g[V0][0] = 0x30;
                    c.sb(r(c, A0), c.g[V0][0]);
                    pc = 0x003e_bee0;
                }
                0x003e_bee0 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lbu(r(c, A0));
                    pc = 0x003e_bee4;
                }
                0x003e_bee4 => {
                    c.cycles += 6;
                    c.g[A0][0] = sx(p(r(c, A0), 0x1));
                    c.sb(r(c, A2), c.g[V0][0]);
                    c.g[V0][0] = c.lbu(r(c, A0));
                    let more = c.g[V0][0] != 0;
                    c.g[A2][0] = sx(p(r(c, A2), 0x1));
                    if more {
                        if event_due(c) && deliver_event(c, 0x003e_bee0) {
                            return Ok(());
                        }
                        pc = 0x003e_bee0;
                    } else {
                        pc = 0x003e_befc;
                    }
                }
                0x003e_befc => {
                    c.cycles += 11;
                    c.sb(r(c, A2), 0);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A2][0] = c.g[SP][0];
                    callee::TAG_FIELD_SET_RAW_2.call(c, 0x003e_bf10)?;
                    frame_lq_3(c, 0x150, 0x140, 0x130);
                    c.g[RA][0] = c.ld(p(r(c, SP), 0x120));
                    let ra = r(c, RA);
                    c.g[SP][0] = sx(r(c, SP).wrapping_add(0x160));
                    c.pc = ra;
                    return Ok(());
                }
                other => {
                    c.jump_out(other, 0x003e_be40, 0x003e_bf28);
                    return Ok(());
                }
            }
        }
    })
}

/// `lq s0/s1/s2, off(sp)` in that order.
#[inline(always)]
pub(crate) fn frame_lq_3(c: &mut Cpu, a: u32, b: u32, d: u32) {
    c.lq(16, p(r(c, SP), a));
    c.lq(17, p(r(c, SP), b));
    c.lq(18, p(r(c, SP), d));
}

/// `char* TagFieldFind2(char* record, const char* prefix, const char* name)`
/// (0x3eb840): find `name` (or `prefix`, or `prefix+name` concatenated) in the
/// record.
pub fn tag_field_find_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x130);
        frame.save(c, S0, 0x120);
        frame.save(c, S1, 0x110);
        c.g[S0][0] = c.g[A2][0];
        frame.save_ra(c, 0x100);
        let prefix_present = c.g[A1][0] != 0u64;
        c.g[S1][0] = c.g[A0][0];
        if !prefix_present {
            c.cycles += 4;
            c.g[A1][0] = c.g[S0][0];
            callee::TAG_FIELD_FIND.call(c, 0x003e_b864)?;
            frame.restore(c, S0, 0x120);
        } else {
            c.cycles += 2;
            if c.g[S0][0] == 0u64 {
                c.cycles += 4;
                c.g[A0][0] = c.g[S1][0];
                callee::TAG_FIELD_FIND.call(c, 0x003e_b87c)?;
                frame.restore(c, S0, 0x120);
            } else {
                c.cycles += 9;
                c.g[A0][0] = c.g[SP][0];
                callee::STRCPY.call(c, 0x003e_b88c)?;
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = c.g[SP][0];
                callee::STRCAT.call(c, 0x003e_b898)?;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[SP][0];
                callee::TAG_FIELD_FIND.call(c, 0x003e_b8a4)?;
                frame.restore(c, S0, 0x120);
            }
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `int TagFieldSetAddress(char* record, int len, const char* name, unsigned int addr)`
/// (0x3ebfc8): store an IPv4 address field in dotted-decimal form.
pub fn tag_field_set_address(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x180);
        frame.save(c, S1, 0x160);
        frame.save(c, S2, 0x150);
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        frame.save(c, S3, 0x140);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S0, 0x170);
        c.g[S3][0] = c.g[A1][0];
        c.g[S0][0] = c.g[A3][0];
        frame.save_ra(c, 0x130);
        c.g[A1][0] = c.g[S1][0];
        callee::TAG_FIELD_COPY_TAG.call(c, 0x003e_bff8)?;
        c.sb((c.g[SP][0] as u32).wrapping_add(0x3), c.g[S0][0]);
        c.g[A2][0] = c.g[S1][0];
        c.g[S0][0] = sx((c.g[S0][0] as u32) >> 8);
        c.g[T2][0] = b'.' as u64;
        c.sb((c.g[SP][0] as u32).wrapping_add(0x2), c.g[S0][0]);
        c.g[T1][0] = 0x64; // 100
        c.g[S0][0] = sx((c.g[S0][0] as u32) >> 8);
        c.g[T0][0] = 0u64;
        c.sb((c.g[SP][0] as u32).wrapping_add(0x1), c.g[S0][0]);
        c.g[A3][0] = 0xa; // 10
        c.g[S0][0] = sx((c.g[S0][0] as u32) >> 8);
        c.g[A0][0] = c.g[V0][0];
        c.sb(c.g[SP][0] as u32, c.g[S0][0]);
        c.g[A1][0] = 0u64;
        // Emit the four stack bytes (SP+0..SP+3) as dotted decimal.
        loop {
            c.cycles += 3;
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[A1][0] as u32));
            let first = (c.g[A1][0] as i64) <= 0;
            c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
            if !first {
                c.cycles += 2;
                c.sb(c.g[A0][0] as u32, c.g[T2][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
            }
            c.cycles += 3;
            c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
            let single_digit = c.g[V0][0] != 0u64;
            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(b'0' as u32));
            if !single_digit {
                c.cycles += 3;
                c.g[V0][0] = (c.g[V1][0] < 0x64u64) as u64;
                if c.g[V0][0] != 0u64 {
                    c.divu(0, 3, 7); // /10 (divisor in A3): quotient -> lo, remainder -> hi
                } else {
                    c.cycles += 3;
                    c.divu(0, 3, 9); // /100 (divisor in T1): quotient -> lo, remainder -> hi
                    c.cycles += 7;
                    c.g[V0][0] = c.lo[0];
                    c.g[V1][0] = c.hi[0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(b'0' as u32));
                    c.g[V1][0] = c.g[V1][0] & 0xff;
                    c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                    c.cycles += 2;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.divu(0, 3, 7); // /10 (divisor in A3): quotient -> lo, remainder -> hi
                }
                // Kept split, not merged to += 9: +2 is the 0x003e_c094 fall-through and +7 is
                // 0x003e_c0b0; both follow the divu arms above, and keeping them split keeps each
                // generated block's charge visible before the lo/hi read that follows.
                c.cycles += 2;
                c.cycles += 7;
                c.g[V0][0] = c.lo[0];
                c.g[V1][0] = c.hi[0];
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(b'0' as u32));
                c.g[V1][0] = c.g[V1][0] & 0xff;
                c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                c.cycles += 2;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(b'0' as u32));
            }
            c.cycles += 5;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
            c.sb(c.g[A0][0] as u32, c.g[V0][0]);
            c.g[V1][0] = ((c.g[A1][0] as i64) < 4i64) as u64;
            let more = c.g[V1][0] != 0u64;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x003e_c030);
                }
                continue;
            }
            c.cycles += 11;
            c.sb(c.g[A0][0] as u32, 0u64);
            c.g[A1][0] = c.g[S3][0];
            c.g[A0][0] = c.g[S2][0];
            callee::TAG_FIELD_SET_RAW.call(c, 0x003e_c0dc)?;
            frame.restore(c, S0, 0x170);
            frame.restore(c, S1, 0x160);
            frame.restore(c, S2, 0x150);
            frame.restore(c, S3, 0x140);
            frame.restore_ra(c, 0x130);
            frame.close(c);
            return Ok(());
        }
    })
}

/// `int TagFieldSetString(char* record, int len, const char* name, const char* value)`
/// (0x3ec180): store a string value, quoting it when it contains a space
/// byte (0x20); a null value deletes the field. `=`, `"`, `:` and `%` itself
/// (and any byte outside 0x20..=0x7e) are written as `%` followed by the two
/// hex encode-table chars of the byte, whether or not the value is quoted.
pub fn tag_field_set_string(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0xa40);
        frame.save(c, S2, 0xa10);
        frame.save(c, S0, 0xa30);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0xa20);
        c.g[A1][0] = c.g[A2][0];
        frame.save_ra(c, 0xa00);
        c.g[S0][0] = c.g[A3][0];
        let has_value = c.g[S0][0] != 0u64;
        c.g[S1][0] = c.g[A0][0];
        if !has_value {
            c.cycles += 4;
            callee::TAG_FIELD_DELETE.call(c, 0x003e_c1b0)?;
            c.g[V0][0] = 0u64;
        } else {
            c.cycles += 8;
            c.g[A2][0] = c.g[A1][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[SP][0];
            callee::TAG_FIELD_COPY_TAG.call(c, 0x003e_c1c8)?;
            c.g[A2][0] = c.g[S0][0];
            c.g[V1][0] = c.lbu(c.g[A2][0] as u32);
            let empty = c.g[V1][0] == 0u64;
            c.g[A0][0] = c.g[V0][0];
            // Decide whether the value needs quoting (any space in it).
            let mut open_quote = false;
            if empty {
                c.cycles += 3;
                c.g[V0][0] = b' ' as u64;
                if c.g[V1][0] != c.g[V0][0] {
                    c.g[A1][0] = c.lbu(c.g[S0][0] as u32);
                } else {
                    open_quote = true;
                }
            } else {
                c.cycles += 3;
                c.g[V0][0] = b' ' as u64;
                let first_is_space = c.g[V1][0] == c.g[V0][0];
                c.g[V1][0] = b' ' as u64;
                if first_is_space {
                    open_quote = true;
                } else {
                    c.cycles += 1;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    loop {
                        c.cycles += 3;
                        c.g[V0][0] = c.lbu(c.g[A2][0] as u32);
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = c.lbu(c.g[A2][0] as u32);
                            break;
                        }
                        c.cycles += 2;
                        if c.g[V0][0] != c.g[V1][0] {
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                            if event_due(c) {
                                deliver_event_here(c, 0x003e_c1e8);
                            }
                            continue;
                        }
                        c.cycles += 1;
                        c.g[V1][0] = c.lbu(c.g[A2][0] as u32);
                        break;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = b' ' as u64;
                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[A1][0] = c.lbu(c.g[S0][0] as u32);
                    } else {
                        open_quote = true;
                    }
                }
            }
            if open_quote {
                c.cycles += 4;
                c.g[V0][0] = b'"' as u64;
                c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                c.g[A1][0] = c.lbu(c.g[S0][0] as u32);
            }
            // Copy the value, %-escaping the special chars.
            c.cycles += 2;
            let value_done = c.g[A1][0] == 0u64;
            c.g[V0][0] = TAG_TABLE_PAGE;
            if !value_done {
                c.cycles += 9;
                c.g[V1][0] = TAG_TABLE_PAGE;
                c.g[T5][0] = sx(HEX_ENCODE_HI);
                c.g[T4][0] = sx(HEX_ENCODE_LO);
                c.g[T3][0] = b'=' as u64;
                c.g[T2][0] = b'"' as u64;
                c.g[T1][0] = b':' as u64;
                c.g[T0][0] = b'%' as u64;
                c.g[A3][0] = b'%' as u64;
                loop {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_sub(b' ' as u32));
                    c.g[V0][0] = (c.g[V0][0] < 0x5fu64) as u64;
                    let out_of_range = c.g[V0][0] == 0u64; // (byte - b' ') >= 0x5f, i.e. outside 0x20..=0x7e
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    let mut hex_encode = false;
                    let mut shared_percent = false;
                    if out_of_range {
                        shared_percent = true;
                        hex_encode = true;
                    } else {
                        c.cycles += 2;
                        if c.g[V0][0] == c.g[T3][0] {
                            c.sb(c.g[A0][0] as u32, c.g[A3][0]);
                            hex_encode = true;
                        } else {
                            c.cycles += 2;
                            if c.g[V0][0] == c.g[T2][0] {
                                c.sb(c.g[A0][0] as u32, c.g[A3][0]);
                                hex_encode = true;
                            } else {
                                c.cycles += 2;
                                if c.g[V0][0] == c.g[T1][0] {
                                    c.sb(c.g[A0][0] as u32, c.g[A3][0]);
                                    hex_encode = true;
                                } else {
                                    c.cycles += 2;
                                    if c.g[V0][0] != c.g[T0][0] {
                                        c.sb(c.g[A0][0] as u32, c.g[A1][0]);
                                    } else {
                                        shared_percent = true;
                                        hex_encode = true;
                                    }
                                }
                            }
                        }
                    }
                    if shared_percent {
                        c.cycles += 1;
                        c.sb(c.g[A0][0] as u32, c.g[A3][0]);
                    }
                    if hex_encode {
                        c.cycles += 10;
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T5][0] as u32));
                        c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                        c.sb(c.g[A0][0] as u32, c.g[V1][0]);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T4][0] as u32));
                        c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                        c.sb(c.g[A0][0] as u32, c.g[V1][0]);
                    }
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = c.lbu(c.g[S0][0] as u32);
                    let more = c.g[A1][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, 0x003e_c248);
                        }
                        continue;
                    }
                    break;
                }
            }
            c.cycles += 4;
            c.g[V1][0] = c.lbu(c.g[A2][0] as u32);
            c.g[V0][0] = b' ' as u64;
            if c.g[V1][0] != c.g[V0][0] {
                c.sb(c.g[A0][0] as u32, 0u64);
            } else {
                c.cycles += 4;
                c.g[V0][0] = b'"' as u64;
                c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                c.sb(c.g[A0][0] as u32, 0u64);
            }
            c.cycles += 4;
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = c.g[SP][0];
            callee::TAG_FIELD_SET_RAW.call(c, 0x003e_c2e4)?;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0xa30);
        frame.restore(c, S1, 0xa20);
        frame.restore(c, S2, 0xa10);
        frame.restore_ra(c, 0xa00);
        frame.close(c);
        Ok(())
    })
}

/// `int TagFieldSetStructure(char* record, int len, const char* name, void* data, int size, const char* fmt)`
/// (0x3ec3c0): store a structure field by walking template `fmt` (`#...`,
/// a count, then `b`/`w`/`l`/`s`) and hex-encoding the matching data.
pub fn tag_field_set_structure(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0xa70);
        frame.save(c, S0, 0xa60);
        frame.save(c, S1, 0xa50);
        c.g[S0][0] = c.g[T1][0];
        frame.save(c, S2, 0xa40);
        c.g[S1][0] = c.g[A3][0];
        frame.save(c, S4, 0xa20);
        c.g[S2][0] = 0;
        frame.save(c, S5, 0xa10);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S3, 0xa30);
        c.g[S5][0] = c.g[A1][0];
        let count_nonneg = (c.g[T0][0] as i64) >= 0;
        frame.save_ra(c, 0xa00);
        if count_nonneg {
            c.cycles += 1;
            c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[T0][0] as u32));
        } else {
            c.cycles += 3;
            c.g[V0][0] = 0x10000;
            c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        }
        // CopyTag writes "name=" into the stack buffer; A1 is its end.
        let mut filled = false;
        {
            c.cycles += 7;
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = c.g[S4][0];
            callee::TAG_FIELD_COPY_TAG.call(c, 0x003e_c414)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V1][0] = c.lb(c.g[S0][0] as u32);
            let template_empty = c.g[V1][0] == 0;
            c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
            if !template_empty {
                c.cycles += 3;
                c.g[T6][0] = b'a' as u64;
                c.g[T5][0] = b',' as u64;
                c.g[T4][0] = TAG_TABLE_PAGE; // kept for exactness
                'tmpl: loop {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                    c.g[V1][0] = b'#' as u64;
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    if c.g[V0][0] == c.g[V1][0] {
                        // `b'#'` prefix: skip through the `b'='`; the decimal count is parsed after it.
                        c.cycles += 3;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        c.g[V1][0] = b'=' as u64;
                        loop {
                            c.cycles += 3;
                            c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                            if c.g[V0][0] == 0 {
                                c.g[A2][0] = c.lbu(c.g[S0][0] as u32);
                                break;
                            }
                            c.cycles += 2;
                            let more = c.g[V0][0] != c.g[V1][0];
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                            if more {
                                if event_due(c) {
                                    deliver_event_here(c, 0x003e_c450);
                                }
                                continue;
                            }
                            c.cycles += 1;
                            c.g[A2][0] = c.lbu(c.g[S0][0] as u32);
                            break;
                        }
                    } else {
                        c.g[A2][0] = c.lbu(c.g[S0][0] as u32);
                    }
                    // Optional decimal repeat count into T0.
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 0xa) as u64;
                    let has_count = c.g[V0][0] != 0;
                    c.g[T0][0] = 0;
                    if has_count {
                        c.cycles += 2;
                        c.g[A3][0] = 0xa;
                        loop {
                            c.cycles += 8;
                            c.g[A0][0] = c.g[A2][0] & 0xf;
                            c.mult(0, 3, 8, 7);
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                            c.g[A2][0] = c.lbu(c.g[S0][0] as u32);
                            c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x30));
                            c.g[V0][0] = (c.g[V0][0] < 0xa) as u64;
                            let more = c.g[V0][0] != 0;
                            c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            if more {
                                if event_due(c) {
                                    deliver_event_here(c, 0x003e_c480);
                                }
                                continue;
                            }
                            break;
                        }
                    }
                    // `b'a'` advances the data cursor without emitting.
                    c.cycles += 5;
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    c.g[A2][0] = 0;
                    c.g[T2][0] = 0;
                    let not_a = c.g[V0][0] != c.g[T6][0];
                    c.g[V1][0] = c.lbu(c.g[S0][0] as u32);
                    if !not_a {
                        c.cycles += 2;
                        if c.g[T0][0] == 0 {
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                        } else {
                            c.cycles += 1;
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[T0][0] as u32));
                        }
                    }
                    // Type letter in A0: `b'b'`/`b'w'`/`b'l'` read 1/2/4 bytes, `b's'` a string.
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 24);
                    c.g[V1][0] = b'b' as u64;
                    c.g[A0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    let not_b = c.g[A0][0] != c.g[V1][0];
                    c.g[V0][0] = b'w' as u64;
                    if !not_b {
                        c.cycles += 3;
                        c.g[S2][0] = c.lbu(c.g[S1][0] as u32);
                        c.g[A2][0] = 0x2;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    }
                    c.cycles += 2;
                    let not_w = c.g[A0][0] != c.g[V0][0];
                    c.g[V0][0] = b'l' as u64;
                    if !not_w {
                        c.cycles += 3;
                        c.g[S2][0] = c.lhu(c.g[S1][0] as u32);
                        c.g[A2][0] = 0x4;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2));
                    }
                    c.cycles += 2;
                    let not_l = c.g[A0][0] != c.g[V0][0];
                    c.g[V0][0] = b's' as u64;
                    if !not_l {
                        c.cycles += 3;
                        c.g[S2][0] = c.lw(c.g[S1][0] as u32);
                        c.g[A2][0] = 0x8;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                    }
                    c.cycles += 2;
                    let not_s = c.g[A0][0] != c.g[V0][0];
                    c.g[V0][0] = (c.g[S3][0] < c.g[S1][0]) as u64;
                    if !not_s {
                        c.cycles += 3;
                        c.g[T2][0] = c.g[S1][0];
                        c.g[S1][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[T0][0] as u32));
                        c.g[V0][0] = (c.g[S3][0] < c.g[S1][0]) as u64;
                    }
                    c.cycles += 2;
                    if c.g[V0][0] != 0 {
                        // Data cursor passed the end of the data buffer (S3 = data + size): stop, V1 already reloaded.
                        c.g[V1][0] = c.lb((c.g[A1][0] as u32).wrapping_sub(0x1));
                        filled = true;
                        break 'tmpl;
                    }
                    // Emit the numeric value as lowercase hex digits, then a comma; a value that exactly fills its width writes no comma.
                    c.cycles += 2;
                    let has_digits = (c.g[A2][0] as i64) > 0;
                    c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if has_digits {
                        c.cycles += 4;
                        c.g[V0][0] = 0xffff_ffff_ffff_0000;
                        c.g[V0][0] = (c.g[V0][0] < c.g[S2][0]) as u64;
                        // Unsigned S2 > 0xffff_ffff_ffff_0000: only -65535..-1 get '-'.
                        let is_small_negative = c.g[V0][0] != 0;
                        c.g[V0][0] = b'-' as u64;
                        if is_small_negative {
                            c.cycles += 3;
                            c.g[S2][0] = sx(0u32.wrapping_sub(c.g[S2][0] as u32));
                            c.sb(c.g[A1][0] as u32, c.g[V0][0]);
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                        }
                        c.cycles += 4;
                        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[A3][0] = c.g[A0][0];
                        let zero_value = c.g[S2][0] == 0;
                        c.sb(c.g[A0][0] as u32, 0);
                        if !zero_value {
                            c.cycles += 2;
                            c.g[A2][0] = sx(HEX_ENCODE_LO);
                            loop {
                                c.cycles += 7;
                                c.g[V1][0] = c.g[S2][0] & 0xf;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                c.g[S2][0] = sx((c.g[S2][0] as u32) >> 4);
                                c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                                let more = c.g[S2][0] != 0;
                                c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                                if more {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x003e_c560);
                                    }
                                    continue;
                                }
                                break;
                            }
                        }
                        c.cycles += 2;
                        if c.g[A1][0] != c.g[A0][0] {
                            c.g[V0][0] = c.lb(c.g[A0][0] as u32);
                            c.cycles += 2;
                            let digit_end = c.g[V0][0] == 0;
                            c.g[V1][0] = c.lbu(c.g[A0][0] as u32);
                            if !digit_end {
                                c.cycles += 1;
                                loop {
                                    c.cycles += 7;
                                    c.sb(c.g[A1][0] as u32, c.g[V1][0]);
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = c.lb(c.g[A0][0] as u32);
                                    let more = c.g[V0][0] != 0;
                                    c.g[V1][0] = c.lbu(c.g[A0][0] as u32);
                                    if more {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x003e_c598);
                                        }
                                        continue;
                                    }
                                    break;
                                }
                            }
                            c.cycles += 2;
                            c.sb(c.g[A1][0] as u32, c.g[T5][0]);
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                        } else {
                            c.cycles += 2;
                            c.g[A1][0] = c.g[A3][0];
                        }
                    }
                    // Emit the string value, %-escaping bytes whose class
                    // table entry is zero, then a comma.
                    c.cycles += 2;
                    let no_string = c.g[T2][0] == 0;
                    c.g[S0][0] = c.g[T1][0];
                    if !no_string {
                        c.cycles += 3;
                        c.g[V0][0] = c.lbu(c.g[T2][0] as u32);
                        let empty_string = c.g[V0][0] == 0;
                        c.g[V1][0] = TAG_TABLE_PAGE;
                        if !empty_string {
                            c.cycles += 6;
                            c.g[V0][0] = TAG_TABLE_PAGE;
                            c.g[T3][0] = sx(CLASS_TABLE);
                            c.g[T0][0] = sx(HEX_ENCODE_HI);
                            c.g[A3][0] = b'%' as u64;
                            c.g[A2][0] = sx(HEX_ENCODE_LO);
                            loop {
                                c.cycles += 5;
                                c.g[S2][0] = c.lbu(c.g[T2][0] as u32);
                                c.g[V0][0] =
                                    sx((c.g[S2][0] as u32).wrapping_add(c.g[T3][0] as u32));
                                c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                                let escape = c.g[V1][0] == 0;
                                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x1));
                                if escape {
                                    c.cycles += 9;
                                    c.g[V0][0] =
                                        sx((c.g[S2][0] as u32).wrapping_add(c.g[T0][0] as u32));
                                    c.sb(c.g[A1][0] as u32, c.g[A3][0]);
                                    c.g[A0][0] = c.lbu(c.g[V0][0] as u32);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] =
                                        sx((c.g[S2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                    c.sb(c.g[A1][0] as u32, c.g[A0][0]);
                                    c.g[V1][0] = c.lbu(c.g[V0][0] as u32);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.sb(c.g[A1][0] as u32, c.g[V1][0]);
                                } else {
                                    c.cycles += 2;
                                    c.sb(c.g[A1][0] as u32, c.g[S2][0]);
                                }
                                c.cycles += 3;
                                c.g[V0][0] = c.lbu(c.g[T2][0] as u32);
                                let more = c.g[V0][0] != 0;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                if more {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x003e_c5e8);
                                    }
                                    continue;
                                }
                                break;
                            }
                        }
                        c.cycles += 3;
                        c.sb(c.g[A1][0] as u32, c.g[T5][0]);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                        c.g[S0][0] = c.g[T1][0];
                    }
                    // Next template char; a trailing `b'*'` steps back one.
                    c.cycles += 7;
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = c.g[V0][0] ^ b'*' as u64;
                    if c.g[V0][0] == 0 {
                        c.g[S0][0] = c.g[V1][0];
                    }
                    c.g[A0][0] = c.lb(c.g[S0][0] as u32);
                    let more = c.g[A0][0] != 0;
                    c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, 0x003e_c430);
                        }
                        continue 'tmpl;
                    }
                    break 'tmpl;
                }
            }
        }
        if !filled {
            c.cycles += 1;
            c.g[V1][0] = c.lb((c.g[A1][0] as u32).wrapping_sub(0x1));
        }
        // Drop a trailing comma, terminate, and store the field.
        c.cycles += 3;
        c.g[V0][0] = b',' as u64;
        if c.g[V1][0] != c.g[V0][0] {
            c.sb(c.g[A1][0] as u32, 0);
        } else {
            c.cycles += 3;
            c.g[V1][0] = b',' as u64;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
            loop {
                c.cycles += 7;
                c.g[V0][0] = c.lb((c.g[A1][0] as u32).wrapping_sub(0x1));
                if c.g[V0][0] == c.g[V1][0] {
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_c678);
                    }
                    continue;
                }
                c.cycles += 1;
                c.sb(c.g[A1][0] as u32, 0);
                break;
            }
        }
        c.cycles += 13;
        c.g[A0][0] = c.g[S4][0];
        c.g[A1][0] = c.g[S5][0];
        c.g[A2][0] = c.g[SP][0];
        callee::TAG_FIELD_SET_RAW.call(c, 0x003e_c6a8)?;
        frame.restore(c, S0, 0xa60);
        frame.restore(c, S1, 0xa50);
        frame.restore(c, S2, 0xa40);
        frame.restore(c, S3, 0xa30);
        frame.restore(c, S4, 0xa20);
        frame.restore(c, S5, 0xa10);
        frame.restore_ra(c, 0xa00);
        frame.close(c);
        Ok(())
    })
}

/// `int TagFieldSetEncoded(char* record, int len, const char* name, const char* key, const char* str)`
/// (0x3ec6d0): store plaintext `str` encrypted (the `TagFieldSetCrypt`
/// encryption): the stored form starts with `$`; each byte is xor-chained
/// with the previous cipher byte, rotated, xored with the cycling key bytes,
/// then written as two hex encode-table chars. A null or empty `key` selects
/// the default key `D_004A4A88`; nothing deletes.
pub fn tag_field_set_encoded(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x1160);
        frame.save(c, S2, 0x1130);
        frame.save(c, S0, 0x1150);
        c.g[S2][0] = c.g[T0][0];
        frame.save(c, S1, 0x1140);
        c.g[S0][0] = c.g[A3][0];
        frame.save(c, S3, 0x1120);
        c.g[S1][0] = c.g[S2][0];
        frame.save(c, S4, 0x1110);
        c.g[S3][0] = c.g[A0][0];
        frame.save_ra(c, 0x1100);
        let key_is_null = c.g[S0][0] == 0u64;
        c.g[S4][0] = c.g[A1][0];
        let mut fallback = false;
        if key_is_null {
            fallback = true;
        } else {
            c.cycles += 3;
            c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
            let key_nonempty = c.g[V0][0] != 0u64;
            c.g[A0][0] = c.g[S3][0];
            if !key_nonempty {
                fallback = true;
            }
        }
        if fallback {
            c.cycles += 3;
            c.g[V0][0] = TAG_STRING_PAGE;
            c.g[S0][0] = sx(TAG_FALLBACK_KEY);
            c.g[A0][0] = c.g[S3][0];
        }
        c.cycles += 10;
        c.g[A1][0] = c.g[SP][0];
        callee::TAG_FIELD_COPY_TAG.call(c, 0x003e_c724)?;
        c.g[A2][0] = c.g[V0][0];
        c.g[T1][0] = 0u64;
        c.g[V0][0] = b'$' as u64;
        c.g[A3][0] = c.g[S0][0];
        c.sb(c.g[A2][0] as u32, c.g[V0][0]);
        c.g[T0][0] = c.lbu(c.g[S2][0] as u32);
        let has_bytes = c.g[T0][0] != 0u64;
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
        if has_bytes {
            c.cycles += 5;
            c.g[V0][0] = TAG_TABLE_PAGE;
            c.g[V1][0] = TAG_TABLE_PAGE;
            c.g[T3][0] = sx(HEX_ENCODE_HI);
            c.g[T2][0] = sx(HEX_ENCODE_LO);
            loop {
                c.cycles += 21;
                c.g[V0][0] = c.g[T0][0] ^ c.g[T1][0];
                c.g[A0][0] = c.lbu(c.g[A3][0] as u32);
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 5);
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                c.g[A1][0] = c.lbu(c.g[A3][0] as u32);
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                c.g[A0][0] = c.g[A0][0] ^ c.g[V0][0];
                if c.g[A1][0] == 0 {
                    c.g[A3][0] = c.g[S0][0];
                }
                c.g[T1][0] = c.g[A0][0] & 0xff;
                c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[T3][0] as u32));
                c.g[V1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[T2][0] as u32));
                c.g[A0][0] = c.lbu(c.g[V0][0] as u32);
                c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                c.sb(c.g[A2][0] as u32, c.g[A0][0]);
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                c.sb(c.g[A2][0] as u32, c.g[V0][0]);
                c.g[T0][0] = c.lbu(c.g[S1][0] as u32);
                let more = c.g[T0][0] != 0u64;
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_c758);
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 13;
        c.sb(c.g[A2][0] as u32, 0u64);
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = c.g[S4][0];
        c.g[A2][0] = c.g[SP][0];
        callee::TAG_FIELD_SET_RAW.call(c, 0x003e_c7c0)?;
        frame.restore(c, S0, 0x1150);
        frame.restore(c, S1, 0x1140);
        frame.restore(c, S2, 0x1130);
        frame.restore(c, S3, 0x1120);
        frame.restore(c, S4, 0x1110);
        frame.restore_ra(c, 0x1100);
        frame.close(c);
        Ok(())
    })
}

/// `int TagFieldSetDate(char* record, int len, const char* name, u32 epoch)`
/// (0x3ec7e0): store a calendar date/time by formatting the epoch seconds.
pub fn tag_field_set_date(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x1b0);
        c.g[A3][0] = c.g[A3][0] << 32;
        frame.save(c, S4, 0x160);
        frame.save(c, S2, 0x180);
        c.g[S4][0] = c.g[A1][0];
        frame.save(c, S3, 0x170);
        c.g[S2][0] = c.g[A2][0];
        frame.save(c, S0, 0x1a0);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S1, 0x190);
        c.g[A1][0] = c.g[A3][0] >> 32;
        let epoch_given = c.g[A1][0] != 0u64;
        frame.save_ra(c, 0x150);
        if !epoch_given {
            c.cycles += 4;
            callee::DS_TIMEINSECS.call(c, 0x003e_c81c)?;
            c.g[V0][0] = c.g[V0][0] << 32;
            c.g[A1][0] = c.g[V0][0] >> 32;
        }
        c.cycles += 5;
        c.g[A0][0] = c.g[SP][0];
        callee::DS_SECSTOTIME.call(c, 0x003e_c82c)?;
        c.g[S1][0] = c.g[V0][0];
        let tm_missing = c.g[S1][0] == 0u64;
        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        if tm_missing {
            c.cycles += 2;
            c.g[V0][0] = 0xffff_ffff_ffff_ffff;
            frame.restore(c, S0, 0x1a0);
        } else {
            c.cycles += 22;
            c.g[A2][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S0][0];
            c.g[A0][0] = c.g[S3][0];
            callee::TAG_FIELD_COPY_TAG.call(c, 0x003e_c848)?;
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(TM_YEAR));
            c.g[A1][0] = TAG_TABLE_PAGE;
            c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(TM_MON));
            c.g[A0][0] = c.g[V0][0];
            c.g[T3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(TM_SEC));
            c.g[A1][0] = sx(DATE_FMT);
            c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(TM_MDAY));
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(YEAR_BASE));
            c.g[T1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(TM_HOUR));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
            c.g[T2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(TM_MIN));
            callee::SPRINTF.call(c, 0x003e_c878)?;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[S4][0];
            c.g[A2][0] = c.g[S0][0];
            callee::TAG_FIELD_SET_RAW.call(c, 0x003e_c888)?;
            frame.restore(c, S0, 0x1a0);
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x190);
        frame.restore(c, S2, 0x180);
        frame.restore(c, S3, 0x170);
        frame.restore(c, S4, 0x160);
        frame.restore_ra(c, 0x150);
        frame.close(c);
        Ok(())
    })
}

/// `void* ds_secstotime(void* out /*a0*/, int secs /*a1*/)` (0x3eaeb8):
/// split seconds into a date/time record: seconds, minutes, hours, the year
/// day count walked down through the leap-year table, then the month loop.
/// Returns `out`.
pub fn ds_secstotime(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc;
        loop {
            match pc {
                0x003e_aeb8 => {
                    c.cycles += 9;
                    c.g[V1][0] = 0x10000;
                    c.g[A1][0] = c.g[A1][0] << 32;
                    c.g[A1][0] = ((c.g[A1][0] as i64) >> 32) as u64;
                    c.g[V1][0] = c.g[V1][0] | 0x5180;
                    c.g[A2][0] = 0x3c;
                    c.divu(0, 5, 3);
                    c.g[V0][0] = 0x10000;
                    pc = 0x003e_aedc;
                }
                0x003e_aedc => {
                    c.cycles += 20;
                    c.g[V0][0] = c.g[V0][0] | 0x5180;
                    c.g[T6][0] = c.g[A0][0];
                    c.g[T0][0] = 0x3c;
                    c.g[T1][0] = 0x3c;
                    c.g[T2][0] = 0x3c;
                    c.g[T5][0] = EPOCH_YEAR as u64;
                    c.g[A1][0] = c.lo[0];
                    c.g[A3][0] = c.hi[0];
                    c.g[T4][0] = c.g[A1][0];
                    c.div(0, 7, 6);
                    c.g[V1][0] = c.hi[0];
                    c.g[V0][0] = c.lo[0];
                    c.sw(c.g[T6][0] as u32, c.g[V1][0]);
                    c.div(0, 2, 6);
                    c.g[A0][0] = c.hi[0];
                    c.g[V0][0] = c.lo[0];
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_MIN), c.g[A0][0]);
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_HOUR), c.g[V0][0]);
                    c.g[T7][0] = TAG_TABLE_PAGE;
                    pc = 0x003e_afdc;
                }
                0x003e_af2c => {
                    c.cycles += 1;
                    pc = 0x003e_af30;
                }
                0x003e_af30 => {
                    c.cycles += 10;
                    c.g[V1][0] = 0x16e;
                    c.g[A2][0] = sx((c.g[T5][0] as u32).wrapping_sub(0x1));
                    c.div(0, 12, 3);
                    c.g[T0][0] = 0x64;
                    c.g[T1][0] = 0x190;
                    c.g[T2][0] = 0xffffffffffffffff;
                    c.g[V0][0] = ((c.g[T2][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[T5][0] as u32).wrapping_add(0x2));
                    pc = 0x003e_af58;
                }
                0x003e_af58 => {
                    c.cycles += 33;
                    if c.g[V0][0] != 0 {
                        c.g[A1][0] = c.g[A2][0];
                    }
                    c.g[V0][0] = 0x64;
                    c.g[V1][0] = 0x190;
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 2) as u32);
                    c.g[T3][0] = 0x16d;
                    c.g[A0][0] = c.lo[0];
                    c.div(0, 6, 8);
                    c.g[A0][0] = sx((c.g[T5][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.g[A0][0] ^ c.g[T5][0];
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if c.g[V1][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2));
                    c.g[T2][0] = ((c.g[T2][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if c.g[T2][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 2) as u32);
                    c.g[A3][0] = c.lo[0];
                    c.div(0, 6, 9);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                    c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[T5][0] as u32));
                    c.g[T5][0] = c.g[A0][0];
                    c.g[A2][0] = c.lo[0];
                    c.div(0, 3, 8);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[T0][0] = c.lo[0];
                    c.div(0, 3, 9);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[T0][0] as u32));
                    c.g[V1][0] = c.lo[0];
                    c.mult(0, 7, 7, 11);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_sub(c.g[A3][0] as u32));
                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    pc = 0x003e_afdc;
                }
                0x003e_afdc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[T5][0] & 0x3;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = 0x16d;
                    if t {
                        pc = 0x003e_b024;
                    } else {
                        pc = 0x003e_afe8;
                    }
                }
                0x003e_afe8 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x64;
                    c.div(0, 13, 2);
                    pc = 0x003e_aff8;
                }
                0x003e_aff8 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.hi[0];
                    let t = c.g[V1][0] != 0u64;
                    c.g[A0][0] = 0x16e;
                    if t {
                        pc = 0x003e_b024;
                    } else {
                        pc = 0x003e_b004;
                    }
                }
                0x003e_b004 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x190;
                    c.div(0, 13, 2);
                    pc = 0x003e_b014;
                }
                0x003e_b014 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.hi[0];
                    let t = c.g[V1][0] != 0u64;
                    c.g[A0][0] = 0x16d;
                    if t {
                        pc = 0x003e_b024;
                    } else {
                        pc = 0x003e_b020;
                    }
                }
                0x003e_b020 => {
                    c.cycles += 1;
                    c.g[A0][0] = 0x16e;
                    pc = 0x003e_b024;
                }
                0x003e_b024 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[T4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x30;
                    if t {
                        if back_edge_unwinds(c, 0x003e_af30) {
                            return Ok(());
                        }
                        pc = 0x003e_af30;
                    } else {
                        pc = 0x003e_b030;
                    }
                }
                0x003e_b030 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.g[A0][0] & 0x1;
                    c.mult(0, 4, 4, 2);
                    c.g[V1][0] = sx((c.g[T5][0] as u32).wrapping_sub(YEAR_BASE));
                    c.g[V0][0] =
                        sx((c.g[T7][0] as u32).wrapping_add(MONTH_DAYS - TAG_TABLE_PAGE as u32));
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_YEAR), c.g[V1][0]);
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_YDAY), c.g[T4][0]);
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_MON), 0u64);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    pc = 0x003e_b068;
                }
                0x003e_b054 => {
                    c.cycles += 1;
                    pc = 0x003e_b058;
                }
                0x003e_b058 => {
                    c.cycles += 4;
                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_MON), c.g[V0][0]);
                    pc = 0x003e_b068;
                }
                0x003e_b068 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V0][0] = ((c.g[T4][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[T6][0] as u32).wrapping_add(TM_MON));
                        if back_edge_unwinds(c, 0x003e_b058) {
                            return Ok(());
                        }
                        pc = 0x003e_b058;
                    } else {
                        pc = 0x003e_b078;
                    }
                }
                0x003e_b078 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.g[T6][0];
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_MDAY), c.g[V1][0]);
                    let t = c.g[RA][0] as u32;
                    c.sw((c.g[T6][0] as u32).wrapping_add(TM_ISDST), 0u64);
                    c.pc = t;
                    return Ok(());
                }
                pc => {
                    c.jump_out(pc, 0x003e_aeb8, 0x003e_b08c);
                    return Ok(());
                }
            }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;
    use crate::difftest::events::{driven, schedule};
    use crate::difftest::GAME_GP;
    use crate::game::dirtysock::lobbyapi::tests::{check_resumes, count_resume};

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) use crate::game::ai::computer::tests::wb;

    pub(crate) use crate::game::bx::bxstring::tests::heap;
    pub(crate) use crate::game::bx::bxstring::tests::put_str_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::strict;

    pub(crate) use crate::game::fe::festaterewards::tests::base_9 as base_4;

    pub(crate) use crate::game::fe::festaterewards::tests::strict as strict_2;

    pub(crate) use crate::game::wscript::wscriptman::tests::base_6 as base_2;
    pub(crate) use crate::game::wscript::wscriptman::tests::clear_5 as clear;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x3ebb60 TagFieldStrnzcpy.

    // -----------------------------------------------------------------------
    // 0x3ecfb0 TagFieldGetFlags.

    pub(crate) fn put_str(c: &mut Cpu, a: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            wb(c, a + i as u32, *b);
        }
        wb(c, a + s.len() as u32, 0);
    }

    // ------------------------------------------------------------------
    // Tag fields.

    #[test]
    fn tag_field_set_token_matches() {
        check(
            ee::s14::f_003ec0f8__generated,
            tag_field_set_token,
            40,
            &|c, seed| {
                let _r = machine(c, seed, 0x3ec0f8, 2);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = (seed % 4) as u64;
                c.g[A3][0] = [0u64, 1, 0x414243, u32::MAX as u64][seed as usize % 4];
            },
        );
    }

    #[test]
    fn tag_field_set_flags_matches() {
        check(
            ssx3_ee::s14::f_003ebf28__generated,
            tag_field_set_flags,
            12,
            &|c, seed| {
                let _ = base_2(c, seed, 0x003e_bf28);
                heap(c);
                let tag = DATA + 0x100;
                clear(c, tag, 0x120);
                put_str_2(c, 0x0049_65c0, "0123456789abcdefghijklmnopqrstuv");
                c.g[A0][0] = sx(tag);
                c.g[A1][0] = (seed % 0x10000) as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    // wrapping: the game profile wraps, the dev profile
                    // (overflow checks on) panicked here.
                    _ => seed.wrapping_mul(2654435761) as u64,
                };
            },
        );
    }

    #[test]
    fn tag_field_set_binary_matches() {
        strict(
            ee::s14::f_003ec300__generated,
            tag_field_set_binary,
            120,
            &|c, seed| {
                let mut r = Rng(0x003e_c300 ^ (seed as u64) << 12);
                scramble(c, &mut r);
                let record = DATA;
                c.bus.write32(record, 0);
                let name = DATA + 0x100;
                let len = if seed % 3 == 0 {
                    0
                } else {
                    1 + (r.next_u32() % 6) as usize
                };
                for i in 0..len {
                    c.bus
                        .write8(name + i as u32, b'A' + (r.next_u32() % 26) as u8);
                }
                c.bus.write8(name + len as u32, 0);
                c.bus.write8(name + len as u32 + 1, b'Q');
                for i in 0..16u32 {
                    c.bus
                        .write8(DATA + 0x200 + i, (r.next_u32() % 40 + 32) as u8);
                }
                let size: i32 = [0, 1, 3, -1][(seed / 2 % 4) as usize];
                c.g[A0][0] = sx(record);
                c.g[A1][0] = 0;
                c.g[A2][0] = if seed % 3 == 0 { 0 } else { sx(name) };
                c.g[A3][0] = sx(DATA + 0x200);
                c.g[T0][0] = sx(size as u32);
            },
        );
    }

    // ----------------------------------------------------------- tag fields

    #[test]
    fn tag_field_set_number_matches() {
        strict_2(
            ee::s14::f_003ebe40__generated,
            tag_field_set_number,
            90,
            &|c, seed| {
                let _ = base_4(c, seed, 0x3ebe, 6);
                let value = match seed % 5 {
                    0 => 0,
                    1 => 7,
                    2 => 12345,
                    3 => 0x7fff_ffff,
                    _ => (seed % 1000) + 1,
                };
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = 8;
                c.g[A2][0] = (DATA + 0x900) as u64;
                c.g[A3][0] = if seed % 2 == 0 {
                    value as u64
                } else {
                    (-(value as i64)) as u64
                };
                for (i, b) in b"name\0".iter().enumerate() {
                    c.bus.write8(DATA + 0x900 + i as u32, *b);
                }
                c.pc = 0x003e_be40;
            },
        );
    }

    /// The tag helpers read these tables at fixed addresses: the field
    /// separator (`FIELD_SEP_GP`), the name-class table (`CLASS_TABLE`),
    /// Find's byte-fold table (`TAG_CHAR_CLASS`) and the `HEX_DECODE_*` /
    /// `HEX_ENCODE_*` tables. Stand-in values, not game strings.
    /// `ds_secstotime` walks the month-length table `MONTH_DAYS`, subtracting
    /// entries from the day count (plain row first, leap row at word 12);
    /// without game rodata the scan reads zeros and never terminates, so
    /// stand in the real month lengths (calendar facts, not game data).
    fn tables(c: &mut Cpu) {
        c.bus.write8(GAME_GP + FIELD_SEP_GP, b'\n');
        for (i, days) in [
            31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 31, 29, 31, 30, 31, 30, 31, 31, 30, 31,
            30, 31,
        ]
        .iter()
        .enumerate()
        {
            c.bus.write32(MONTH_DAYS + i as u32 * 4, *days);
        }
        for i in 0..256u32 {
            let cls = if (b'a'..=b'z').contains(&(i as u8))
                || (b'A'..=b'Z').contains(&(i as u8))
                || (b'0'..=b'9').contains(&(i as u8))
                || i == b'_' as u32
                || i == b'-' as u32
                || i == b'.' as u32
            {
                2
            } else if i == b'=' as u32 || i == b':' as u32 {
                1
            } else {
                0
            };
            c.bus.write8(CLASS_TABLE + i, cls);
            // Find compares folded bytes for equality only, so folding
            // a-z up to A-Z (the fold at `TAG_CHAR_CLASS`) makes its name compare
            // case-insensitive; without this the zeroed table would match
            // every name against the first field.
            c.bus
                .write8(TAG_CHAR_CLASS + i, (i as u8).to_ascii_uppercase());
            let v = (i as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(HEX_DECODE_HI + i, v << 4);
            c.bus.write8(HEX_DECODE_LO + i, v);
            c.bus
                .write8(HEX_ENCODE_HI + i, b"0123456789abcdef"[(i >> 4) as usize]);
            c.bus
                .write8(HEX_ENCODE_LO + i, b"0123456789abcdef"[(i & 15) as usize]);
        }
    }

    // 0x3eb198 TagFieldCopyTag.

    // 0x3eb1e0 TagFieldSetRaw.

    driven!(gen_set_raw, ssx3_ee::s14::f_003eb1e0__generated);

    // Re-enter `tag_field_set_raw` at every loop head: the seed class
    // (seed % 21) / 3 picks the input whose first back edge is that head,
    // with the delay skipping the earlier edges on paths that have them.
    // The common-prefix compare (3eb338), end scan (3eb390), skip (3eb3c0),
    // term-length (3eb450) and record-end (3eb488) classes run long inputs
    // so the target loop is still running when the event fires.

    // 0x3eb6d8 TagFieldFind.

    driven!(gen_find, ssx3_ee::s14::f_003eb6d8__generated);

    // Re-enter `tag_field_find` at every loop head: the seed class
    // (seed % 12) / 3 picks the input whose first back edge is that head.
    // The back-match class (3eb798) walks back over a 50-char match, so the
    // back loop is still running when the event fires past the name-walk,
    // scan and match-attempt edges.

    // 0x3eb840 TagFieldFind2.
    #[test]
    fn tag_field_find_2_matches() {
        check(
            ee::s14::f_003eb840__generated,
            tag_field_find_2,
            64,
            &|c, seed| {
                let _ = machine(c, seed, 0x3eb840, 0);
                tables(c);
                c.pc = 0x003eb840;
                let rec = DATA;
                let prefix = DATA + 0x200;
                let name = DATA + 0x400;
                c.g[A0][0] = sx(rec);
                c.g[A1][0] = if seed % 3 == 0 { 0 } else { sx(prefix) };
                c.g[A2][0] = if seed % 5 == 0 { 0 } else { sx(name) };
                put_str(c, rec, b"abc=1\nab=2\n");
                put_str(c, prefix, b"a");
                put_str(c, name, b"bc");
            },
        );
    }

    // 0x3eb8b8 TagFieldFindSkipWs.
    //
    // The tag name lives at TAG_NAME_ADDR: without it TagFieldFind returns
    // 0 on every seed and the skip loop is never compared. The byte after
    // `=` is steered across the 0x20/0x21 boundary: `!` (0x21) stops the
    // loop under `<` but not under `<=` (mutation tags.rs:2344 `<` -> `<=`).

    driven!(gen_find_skip_ws, ssx3_ee::s14::f_003eb8b8__generated);

    // 0x3eb918 TagFieldDelete.

    driven!(gen_delete, ssx3_ee::s14::f_003eb918__generated);

    // Re-enter `tag_field_delete` at every loop head: every delay is past
    // the Find call's return (an event due inside Find would unwind at one
    // of Find's own heads), and the seed class (seed % 12) / 3 picks the
    // input and delay landing the first unwind in each of Delete's loops.
    // The walk (3eb940), value (3eb960) and separator (3eb988) classes run
    // long loops so the target loop is still running when the event fires.

    // 0x3eb9e8 TagFieldRename.

    // 0x3ebfc8 TagFieldSetAddress.
    #[test]
    fn tag_field_set_address_matches() {
        check(
            ee::s14::f_003ebfc8__generated,
            tag_field_set_address,
            48,
            &|c, seed| {
                let _ = machine(c, seed, 0x3ebfc8, 0);
                tables(c);
                c.pc = 0x003ebfc8;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = 0x100;
                c.g[A2][0] = sx(DATA + 0x200);
                c.g[A3][0] =
                    [0u64, 0x7f000001, 0xffffffff, 0x7f000064, 0x0a00000a][seed as usize % 5];
                put_str(c, DATA + 0x200, b"ip");
                put_str(c, DATA, b"");
            },
        );
    }

    // 0x3ec180 TagFieldSetString.
    #[test]
    fn tag_field_set_string_matches() {
        // One digit per steering value: seed%5 value, seed/5%2 null default,
        // seed/10%2 length argument (20 seeds = the full 5x2x2 cross).
        const SEEDS: u32 = 20;
        assert_eq!(SEEDS, 5 * 2 * 2, "value x null default x length");
        check(
            ee::s14::f_003ec180__generated,
            tag_field_set_string,
            SEEDS,
            &|c, seed| {
                let _ = machine(c, seed, 0x3ec180, 0);
                tables(c);
                c.pc = 0x003ec180;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = if (seed / 10) % 2 == 0 { 0x200 } else { 8 };
                c.g[A2][0] = sx(DATA + 0x200);
                c.g[A3][0] = if (seed / 5) % 2 == 0 {
                    0
                } else {
                    sx(DATA + 0x400)
                };
                put_str(c, DATA + 0x200, b"key");
                put_str(
                    c,
                    DATA + 0x400,
                    match seed % 5 {
                        0 => b"plain",
                        1 => b"two words",
                        2 => b"%41%42",
                        3 => b"plain\x7f",
                        _ => b"",
                    },
                );
                put_str(c, DATA, b"");
            },
        );
    }

    // 0x3ec3c0 TagFieldSetStructure.
    #[test]
    fn tag_field_set_structure_matches() {
        // One digit per steering value: seed%10 template, seed/10%5 data
        // size, seed/50%3 data contents (150 seeds = the full 10x5x3 cross).
        // The extra templates are a ':' after a count digit, a count-less
        // trailing letter, a ':' at the start of an item, 'a' skips with and
        // without a count, and a '*' repeat. Sizes 1 and 5 end the data
        // exactly at the first 'b' and the first '4s' of "4b4s4"; "l*" ends
        // exactly at every size.
        const SEEDS: u32 = 150;
        assert_eq!(SEEDS, 10 * 5 * 3, "template x data size x contents");
        check(
            ee::s14::f_003ec3c0__generated,
            tag_field_set_structure,
            SEEDS,
            &|c, seed| {
                let _ = machine(c, seed, 0x3ec3c0, 0);
                tables(c);
                c.pc = 0x003ec3c0;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = 0x200;
                c.g[A2][0] = sx(DATA + 0x200);
                c.g[A3][0] = sx(DATA + 0x400);
                c.g[T0][0] = [0x40u64, 0x100, 0x200, 1, 5][(seed / 10) as usize % 5];
                c.g[T1][0] = sx(DATA + 0x600);
                put_str(c, DATA + 0x200, b"struct");
                put_str(
                    c,
                    DATA + 0x600,
                    match seed % 10 {
                        0 => b"#4b4s4",
                        1 => b"#2w2l4",
                        2 => b"#1s8",
                        3 => b"4b4s4",
                        4 => b"4b4s4:",
                        5 => b"4b4s4s",
                        6 => b"4b4s4 ",
                        7 => b"b:3aw",
                        8 => b"ab",
                        _ => b"l*",
                    },
                );
                // The data repeats one 16-byte block: zeros; words of
                // fewer digits than their width, a small negative, the
                // 0xffff0000 edge and a large negative; or NUL-terminated
                // strings with a byte that needs escaping.
                let block: [u8; 16] = match (seed / 50) % 3 {
                    0 => [0; 16],
                    1 => [
                        0x45, 0x23, 0x01, 0x00, 0x00, 0x00, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff,
                        0xef, 0xcd, 0xab, 0x89,
                    ],
                    _ => *b"a b\0x y\0ok!\0z%q\0",
                };
                for i in 0..0x200u32 {
                    wb(c, DATA + 0x400 + i, block[i as usize % 16]);
                }
                put_str(c, DATA, b"");
            },
        );
    }

    // 0x3ec6d0 TagFieldSetEncoded.
    #[test]
    fn tag_field_set_encoded_matches() {
        // One digit per steering value: seed%2 null key, seed/2%4 plaintext
        // (8 seeds = the full 2x4 cross).
        const SEEDS: u32 = 8;
        assert_eq!(SEEDS, 2 * 4, "key x plaintext");
        check(
            ee::s14::f_003ec6d0__generated,
            tag_field_set_encoded,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3ec6d0, 0);
                tables(c);
                c.pc = 0x003ec6d0;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = 0x200;
                c.g[A2][0] = sx(DATA + 0x200);
                c.g[A3][0] = if seed % 2 == 0 { 0 } else { sx(DATA + 0x400) };
                // The plaintext is the fifth argument: a real string, not a
                // small integer, so the cipher loop actually runs.
                c.g[T0][0] = sx(DATA + 0x600);
                put_str(c, DATA + 0x200, b"crypt");
                put_str(
                    c,
                    DATA + 0x600,
                    match (seed / 2) % 4 {
                        0 => b"plaintext",
                        1 => b"a",
                        2 => b"two words",
                        _ => b"",
                    },
                );
                for i in 0..6u32 {
                    c.bus
                        .write8(DATA + 0x400 + i, (b'a' + (r.next_u32() % 26) as u8) as u8);
                }
                put_str(c, DATA, b"");
            },
        );
    }

    // 0x3ec7e0 TagFieldSetDate.
    #[test]
    fn tag_field_set_date_matches() {
        check(
            ee::s14::f_003ec7e0__generated,
            tag_field_set_date,
            16,
            &|c, seed| {
                let _ = machine(c, seed, 0x3ec7e0, 0);
                tables(c);
                c.pc = 0x003ec7e0;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = 0x200;
                c.g[A2][0] = sx(DATA + 0x200);
                c.g[A3][0] = [0u64, 1, 1000000000, 2000000000][seed as usize % 4];
                put_str(c, DATA + 0x200, b"date");
                put_str(c, DATA, b"");
            },
        );
    }

    // 0x3ec8b8 TagFieldSetDateYMDHMS.

    // 0x3ec9a0 TagFieldSetDatePacked.

    // 0x3eca88 TagFieldCopyField.

    // 0x3ecbd8 TagFieldPrintf.

    driven!(gen_printf, ssx3_ee::s14::f_003ecbd8__generated);

    // Re-enter `tag_field_printf` at every loop head: the seed class
    // (seed % 9) / 3 picks the format whose first back edge is that head.
    // All formats stay within plain characters, whitespace runs and `%r`
    // (whose raw-copy loop is printf's own): no conversion in any class
    // calls another port before the first unwind lands.

    // 0x3ed0f8 TagFieldGetDelim.

    driven!(gen_get_delim, ssx3_ee::s14::f_003ed0f8__generated);

    // Re-enter `tag_field_get_delim` at every loop head: the seed class
    // (seed % 18) / 3 picks the input whose first back edge is that head,
    // each with the event due 4 cycles in. Buffers stay non-null on every
    // path that reaches the default copy (the null-buffer default path
    // would call STRLEN, whose own back edges would unwind mid-call).

    // 0x3ed378 TagFieldGetString.

    driven!(gen_get_string, ssx3_ee::s14::f_003ed378__generated);

    // Re-enter `tag_field_get_string` at every loop head: the seed class
    // (seed % 9) / 3 picks the input whose first back edge is that head,
    // each with the event due 4 cycles in. The buffer stays non-null on
    // the default path (the null-buffer default path would call STRLEN,
    // whose own back edges would unwind mid-call).

    // 0x3ed678 TagFieldGetBinary.

    // A '*' after a letter repeats that letter until the buffer is full.
    // Kept apart from the fixture above: its size -1 would repeat 0xffff
    // times. One digit per steering value: seed%4 size argument, seed/4%2
    // null buffer, seed/8%2 data longer or shorter than the repeat.

    driven!(gen_get_binary, ssx3_ee::s14::f_003ed678__generated);

    // Re-enter `tag_field_get_binary` at every loop head: the seed class
    // (seed % 18) / 3 picks a format whose first back edge is that head
    // (skip, digit, hex, `s` copy, zero fill, next format letter), with an
    // `s` letter and a `%`-escaped value in the copy classes. The event is
    // due a few cycles in (later for the fill class, whose copy loop must
    // finish first), so an unwind seed re-enters at the target head.

    // 0x3ed970 TagFieldGetEncoded.

    driven!(gen_get_encoded, ssx3_ee::s14::f_003ed970__generated);

    // Re-enter `tag_field_get_encoded` at both loop heads: the seed class
    // (seed % 6) / 3 picks the null-buffer pair count (3ed9d8, a pure loop
    // over 50 hex pairs) or the decode loop (3eda60, the previous shape),
    // each with the event due 4 cycles in.

    // 0x3edb08 TagFieldGetDate.

    // 0x3edd70 TagFieldGetDateYMDHMS.

    // 0x3ede80 TagFieldGetDatePacked.

    driven!(secstotime_gen, ee::s14::f_003eaeb8__generated);

    /// `ds_secstotime`, counting its own re-entries at its loop heads.
    fn secstotime_counted(c: &mut Cpu) {
        count_resume(c, 0x003e_aeb8);
        ds_secstotime(c);
    }

    driven!(secstotime_hand, secstotime_counted);

    /// `ds_secstotime`: seconds (seed % 13: 0/59/3600/day/month/year/leap/
    /// decade/negative/max, then March 1st of 1972, 2000 and 2100) with the
    /// game image loaded (its month table), event delay (seed / 13 % 4)
    /// landing the first unwind on the year loop 0x3eaf30 or the month loop
    /// 0x3eb058; the hand side must resume at both.
    #[test]
    fn ds_secstotime_matches() {
        let heads = [0x003e_af30, 0x003e_b058];
        check_resumes(
            "ds_secstotime",
            secstotime_gen,
            secstotime_hand,
            104,
            &heads,
            &|c, seed| {
                let mut r = Rng(0xaeb8 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                elf_image(c);
                let secs = match seed % 13 {
                    0 => 0,
                    1 => 59,
                    2 => 3600,
                    3 => 86400,
                    4 => 30 * 86400,
                    5 => 365 * 86400,
                    6 => 366 * 86400,
                    7 => 10 * 365 * 86400 + 12345,
                    8 => 0xffff_ffffu32,
                    9 => 0x7fff_ffffu32,
                    // 1972-03-01 (after a leap February), 2000-03-01 (a leap
                    // century), 2100-03-01 (not a leap year).
                    10 => 790 * 86400,
                    11 => 11017 * 86400,
                    _ => 47541 * 86400,
                };
                let out = DATA + 0x5000;
                for w in 0..9u32 {
                    c.bus.write32(out + 4 * w, 0x5858_5858);
                }
                c.g[A0][0] = sx(out);
                c.g[A1][0] = sx(secs);
                let mode = schedule(c, &mut r, seed, 0x003e_aeb8);
                c.g[A0][0] = sx(out);
                c.g[A1][0] = sx(secs);
                // Steer the first event onto each head across seeds. Keep every
                // value inside even the shortest run (the 600/6000 values used
                // to overshoot short dates and starve the delivery count).
                c.next_event = c.cycles + [4u64, 30, 60, 120][(seed / 13 % 4) as usize];
                c.pc = 0x003e_aeb8;
                mode
            },
        );
    }
}
