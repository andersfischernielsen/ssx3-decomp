//! `seg_316fb8_2` (segment loader): `__svfscanf` (0x00417ab8), native (cluster n47, list
//! `list-n47-s3`).
//!
//! The scanf engine behind `sscanf`, as typed Rust over the guest `FILE`. The directive state
//! (format position, `va_list` position, assignments, characters consumed, width, flags, base,
//! converter) is Rust locals; the guest `FILE` keeps its layout (`_p` at `+0`, `_r` at `+4`:
//! register-level code such as `__srefill`, `fread` and `ungetc` shares it) and is read and
//! written at the points the old body did. The two scratch values the old frame held for
//! legacy callees are owned Rust values now:
//! - the `%[` class table: `ssx3_game_sys::stdio::sccl_value` builds it and the typed scan
//!   indexes it by unsigned byte;
//! - the format character and multibyte state `_mbtowc_r` wrote at `frame+0x260..0x267`:
//!   `ssx3_game_sys::stdio::mbtowc_value` returns them (the character is kept across
//!   directives like the old frame word; the state starts at 0).
//!
//! The number text (at most `0x15d` bytes) is a Rust vector; it is copied to a lent stack block
//! only for the one converter call (`strtol`/`strtoul`/`atof`, accepted bridge: typed code fills
//! it and the callee only reads it).
//!
//! Kept as calls by address: `__srefill`, `fread`, `ungetc`, the converters `strtol` (0x41e9e0),
//! `strtoul` (0x41aa50), `atof` and `__truncdfsf2`, all still register-level (`strtol`/`strtoul`
//! answer in all of `v0`: stored with `sd` for `%ld`). The jump tables the old body read
//! (conversion characters, kinds, integer and float characters) are read from guest memory the
//! same way; an entry that is none of the known arms halts with a message.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the loop back edges, saved
//! registers and stack garbage. The old body read an uninitialised `wc` slot if the first
//! `_mbtowc_r` of the format failed to store one (it never does in a tested locale); the typed
//! version starts it at 0. Writes the old `__sccl` made below its table (a `%[` member byte of
//! 0x80 or more indexes as a signed byte) are dropped. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_sys::stdio::{mbtowc_value, sccl_value};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SREFILL: u32 = 0x0041_7648;
const FREAD: u32 = 0x0042_0260;
const UNGETC: u32 = 0x0042_0378;
const ATOF: u32 = 0x0041_87a0;
const TRUNCDFSF2: u32 = 0x0041_27a8;
/// The integer converters the old body kept at `ccfn`.
const STRTOL: u32 = 0x0041_e9e0;
const STRTOUL: u32 = 0x0041_aa50;

// --- Guest data. -------------------------------------------------------------------------------

/// `_impure_ptr` and `__mb_cur_max`.
const IMPURE_PTR: u32 = 0x0045_4944;
const MB_CUR_MAX: u32 = 0x0045_5140;
/// `_ctype_ + 1`: bit 0 upper case, bit 3 white space.
const CTYPE: u32 = 0x0049_9c81;
/// `basefix[17]` (shorts): the base an octal/decimal digit switches to.
const BASEFIX: u32 = 0x0049_9d90;
/// Jump tables: conversion characters (0..0x78), conversion kinds (0..4), integer characters
/// ('+'..'x'), float characters ('+'..'e').
const SPEC_TABLE: u32 = 0x0049_9dc0;
const KIND_TABLE: u32 = 0x0049_9fb0;
const INT_TABLE: u32 = 0x0049_9fd0;
const FLOAT_TABLE: u32 = 0x0049_a110;

/// `FILE` fields: the read pointer and the bytes left.
const FP_P: u32 = 0x0;
const FP_R: u32 = 0x4;

// The arms of the old body's jump tables (code addresses there).
const SPEC_PERCENT: u32 = 0x0041_7c20;
const SPEC_SUPPRESS: u32 = 0x0041_7c8c;
const SPEC_LONG: u32 = 0x0041_7c94;
const SPEC_LONGDBL: u32 = 0x0041_7c9c;
const SPEC_SHORT: u32 = 0x0041_7ca4;
const SPEC_DIGIT: u32 = 0x0041_7cac;
const SPEC_BIG_D: u32 = 0x0041_7cc0;
const SPEC_D: u32 = 0x0041_7cc4;
const SPEC_I: u32 = 0x0041_7cd4;
const SPEC_BIG_O: u32 = 0x0041_7cec;
const SPEC_O: u32 = 0x0041_7cf0;
const SPEC_U: u32 = 0x0041_7d08;
const SPEC_X: u32 = 0x0041_7d20;
const SPEC_FLOAT: u32 = 0x0041_7d2c;
const SPEC_S: u32 = 0x0041_7d34;
const SPEC_CLASS: u32 = 0x0041_7d3c;
const SPEC_C: u32 = 0x0041_7d58;
const SPEC_P: u32 = 0x0041_7d64;
const SPEC_N: u32 = 0x0041_7d80;
const SPEC_NUL: u32 = 0x0041_7dc8;
const SPEC_DEFAULT: u32 = 0x0041_7dd0;

const KIND_CHARS: u32 = 0x0041_7ec0;
const KIND_CLASS: u32 = 0x0041_7f64;
const KIND_STRING: u32 = 0x0041_8070;
const KIND_INT: u32 = 0x0041_817c;
const KIND_FLOAT: u32 = 0x0041_83b4;

const INT_ZERO: u32 = 0x0041_81d4;
const INT_OCT: u32 = 0x0041_81f8;
const INT_DEC: u32 = 0x0041_8218;
const INT_HEX: u32 = 0x0041_8240;
const INT_SIGN: u32 = 0x0041_8254;
const INT_X: u32 = 0x0041_8268;
const INT_STOP: u32 = 0x0041_82c8;

const FLT_DIGIT: u32 = 0x0041_840c;
const FLT_SIGN: u32 = 0x0041_8418;
const FLT_DOT: u32 = 0x0041_842c;
const FLT_EXP: u32 = 0x0041_8440;
const FLT_STOP: u32 = 0x0041_849c;

// --- Conversion kinds (the index into the kind table) and flags. -------------------------------

const K_CHARS: u32 = 0;
const K_CLASS: u32 = 1;
const K_STRING: u32 = 2;
const K_INT: u32 = 3;
const K_FLOAT: u32 = 4;

const LONG: u32 = 0x1;
const LONGDBL: u32 = 0x2;
const SHORT: u32 = 0x4;
const SUPPRESS: u32 = 0x8;
const POINTER: u32 = 0x10;
const NOSKIP: u32 = 0x20;
const SIGNOK: u32 = 0x40;
const NDIGITS: u32 = 0x80;
/// Integers: a `0x` prefix is allowed; floats reuse the bit for "a decimal point is allowed".
const PFXOK: u32 = 0x100;
const DPTOK: u32 = PFXOK;
/// Integers: only zeros so far; floats reuse the bit for "an exponent is allowed".
const NZDIGITS: u32 = 0x200;
const EXPOK: u32 = NZDIGITS;

/// A number's text is at most this many bytes (`width` is clamped to `0x15c + 1`).
const NUMBER_MAX: u32 = 0x15c;
/// The stack block lent to a converter call: the text and its NUL.
const NUMBER_BLOCK: u32 = 0x180;

// --- Helpers. ----------------------------------------------------------------------------------

fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn lbu(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn sw(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn sb(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

/// The signed byte at `a` as a register value (`lb`).
fn lbs(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i8 as i32
}

/// The class bits of byte `b` in `_ctype_`.
fn ctype(c: &mut Cpu, b: u32) -> u32 {
    lbu(c, CTYPE.wrapping_add(b))
}

fn is_space(c: &mut Cpu, b: u32) -> bool {
    ctype(c, b) & 0x8 != 0
}

/// Nothing can continue: halt with `what`.
fn stuck(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, what);
    Unwound
}

/// Call `target` with whole 64-bit register arguments and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in REGS.into_iter().enumerate() {
        c.g[r][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with `size` bytes of guest stack (`sp` is restored): the memory a callee is given a
/// pointer into. `f` gets the base of the block.
fn with_block<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    c.g[SP][0] = sx((saved as u32).wrapping_sub(size));
    let base = c.g[SP][0] as u32;
    let r = f(c, base);
    c.g[SP][0] = saved;
    r
}

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- The scan state. ---------------------------------------------------------------------------

/// How a directive ends: the next one, or the scan returns.
enum Flow {
    Next,
    Return(u32),
}

/// The scan's running state (the old body's `s2`, `fmt`, `s5`, `nassigned` and `s7`).
struct Scan {
    fp: u32,
    fmt: u32,
    /// The `va_list` position: 8-byte slots whose low word is the output pointer.
    ap: u32,
    nassigned: u32,
    nread: u32,
}

impl Scan {
    /// The address of the next `va_list` slot.
    fn next_slot(&mut self) -> u32 {
        self.ap = self.ap.wrapping_add(8);
        self.ap.wrapping_sub(8)
    }

    /// `input_failure`: the assignments made so far, or EOF when there are none.
    fn input_failure(&self) -> Flow {
        Flow::Return(if self.nassigned != 0 {
            self.nassigned
        } else {
            u32::MAX
        })
    }

    /// `match_failure`: the assignments made so far.
    fn match_failure(&self) -> Flow {
        Flow::Return(self.nassigned)
    }
}

/// `__srefill(fp)`: true when it failed (end of input).
fn refill(c: &mut Cpu, fp: u32) -> R<bool> {
    Ok(gcall(c, SREFILL, [fp])? != 0)
}

/// The bytes left in the `FILE` buffer, signed.
fn left(c: &mut Cpu, fp: u32) -> i32 {
    lw(c, fp + FP_R) as i32
}

/// `int __svfscanf(FILE *fp, const char *fmt, va_list ap)` (0x417ab8): walk the format (multibyte
/// characters via `_mbtowc_r`): white space skips input white space, literals must match,
/// conversions (`*`, width, `h`/`l`/`L`, `c s [ d i o u x X p D O e f g E G n`) read from `fp`
/// and store through the `ap` slots. Returns the number of assignments, or EOF when the input
/// ran out before the first.
pub fn svfscanf(c: &mut Cpu, fp: u32, fmt: u32, ap: u32) -> R<u32> {
    let mut s = Scan {
        fp,
        fmt,
        ap,
        nassigned: 0,
        nread: 0,
    };
    let mut mbstate = 0u32;
    // The format character of the last successful `_mbtowc_r` (the old frame word).
    let mut wc = 0u16;
    loop {
        let reent = lw(c, IMPURE_PTR);
        let mb_max = lw(c, MB_CUR_MAX);
        let mb = mbtowc_value(c, reent, s.fmt, mb_max, mbstate)?;
        mbstate = mb.state;
        if let Some(w) = mb.wc {
            wc = w;
        }
        let nbytes = mb.ret;
        s.fmt = s.fmt.wrapping_add(nbytes);
        if wc == 0 {
            return Ok(s.nassigned);
        }
        let flow = if nbytes == 1 && is_space(c, wc as u32) {
            // White space in the format: skip white space in the input.
            skip_space(c, &mut s)?
        } else if wc != 0x25 {
            literal(c, &mut s, nbytes)?
        } else {
            conversion(c, &mut s, nbytes)?
        };
        match flow {
            Flow::Next => {}
            Flow::Return(v) => return Ok(v),
        }
    }
}

/// White space in the format: skip input white space.
fn skip_space(c: &mut Cpu, s: &mut Scan) -> R<Flow> {
    let fp = s.fp;
    let mut r = left(c, fp);
    loop {
        if r <= 0 && refill(c, fp)? {
            return Ok(s.match_failure());
        }
        let p = lw(c, fp + FP_P);
        let b = lbu(c, p);
        if !is_space(c, b) {
            return Ok(Flow::Next);
        }
        let have = lw(c, fp + FP_R);
        sw(c, fp + FP_P, p.wrapping_add(1));
        s.nread = s.nread.wrapping_add(1);
        sw(c, fp + FP_R, have.wrapping_sub(1));
        r = left(c, fp);
    }
}

/// A literal format character of `nbytes` bytes (ending at `fmt`): each byte must match the input
/// (a format byte of 0x80 or more never does: the old body compared it signed).
fn literal(c: &mut Cpu, s: &mut Scan, nbytes: u32) -> R<Flow> {
    let fp = s.fp;
    if (nbytes as i32) <= 0 {
        return Ok(Flow::Next);
    }
    let mut at = s.fmt.wrapping_sub(nbytes);
    let mut i = 0i32;
    loop {
        if left(c, fp) <= 0 && refill(c, fp)? {
            return Ok(s.input_failure());
        }
        let p = lw(c, fp + FP_P);
        let want = lbs(c, at);
        let got = lbu(c, p);
        if want < 0 || want as u32 != got {
            return Ok(s.match_failure());
        }
        let have = lw(c, fp + FP_R);
        i += 1;
        sw(c, fp + FP_P, p.wrapping_add(1));
        s.nread = s.nread.wrapping_add(1);
        sw(c, fp + FP_R, have.wrapping_sub(1));
        at = at.wrapping_add(1);
        if i >= nbytes as i32 {
            return Ok(Flow::Next);
        }
    }
}

/// One `%` directive: flags and width, the conversion character, then the scan of its kind.
fn conversion(c: &mut Cpu, s: &mut Scan, nbytes: u32) -> R<Flow> {
    let fp = s.fp;
    let mut width = 0u32;
    let mut flags = 0u32;
    let (target, ch) = loop {
        let ch = lbs(c, s.fmt);
        s.fmt = s.fmt.wrapping_add(1);
        let target = if (0..0x79).contains(&ch) {
            lw(c, SPEC_TABLE.wrapping_add(ch as u32 * 4))
        } else {
            SPEC_DEFAULT
        };
        match target {
            // `%%`: a literal '%'.
            SPEC_PERCENT => return literal(c, s, nbytes),
            SPEC_SUPPRESS => flags |= SUPPRESS,
            SPEC_LONG => flags |= LONG,
            SPEC_LONGDBL => flags |= LONGDBL,
            SPEC_SHORT => flags |= SHORT,
            SPEC_DIGIT => {
                width = width
                    .wrapping_mul(10)
                    .wrapping_add(ch as u32)
                    .wrapping_sub(0x30)
            }
            t => break (t, ch),
        }
    };

    // The conversion character: the kind, the base and the converter.
    let mut class = [0u8; 256];
    let kind;
    let mut base = 0i32;
    let mut ccfn = STRTOL;
    match target {
        SPEC_BIG_D | SPEC_D => {
            if target == SPEC_BIG_D {
                flags |= LONG;
            }
            kind = K_INT;
            base = 10;
        }
        SPEC_I => {
            kind = K_INT;
            base = 0;
        }
        SPEC_BIG_O | SPEC_O => {
            if target == SPEC_BIG_O {
                flags |= LONG;
            }
            kind = K_INT;
            ccfn = STRTOUL;
            base = 8;
        }
        SPEC_U => {
            kind = K_INT;
            ccfn = STRTOUL;
            base = 10;
        }
        SPEC_X | SPEC_P => {
            flags |= if target == SPEC_X {
                PFXOK
            } else {
                PFXOK | POINTER
            };
            kind = K_INT;
            ccfn = STRTOUL;
            base = 16;
        }
        SPEC_FLOAT => kind = K_FLOAT,
        SPEC_S => kind = K_STRING,
        SPEC_CLASS => {
            let (tab, next) = sccl_value(c, s.fmt);
            class = tab;
            s.fmt = next;
            flags |= NOSKIP;
            kind = K_CLASS;
        }
        SPEC_C => {
            flags |= NOSKIP;
            kind = K_CHARS;
        }
        SPEC_N => return store_nread(c, s, flags),
        // A NUL right after '%': EOF.
        SPEC_NUL => return Ok(Flow::Return(u32::MAX)),
        // Anything else: a decimal int (long when upper case).
        SPEC_DEFAULT => {
            let upper = ctype(c, ch as u32) & 1;
            flags |= upper;
            kind = K_INT;
            base = 10;
        }
        _ => return Err(stuck(c, "__svfscanf: unknown conversion arm")),
    }

    // Make sure there is input.
    if left(c, fp) <= 0 && refill(c, fp)? {
        return Ok(s.input_failure());
    }

    // Skip leading input white space unless NOSKIP.
    if flags & NOSKIP == 0 {
        let p = lw(c, fp + FP_P);
        let b = lbu(c, p);
        if is_space(c, b) {
            let mut r = left(c, fp);
            loop {
                s.nread = s.nread.wrapping_add(1);
                r = r.wrapping_sub(1);
                let p = lw(c, fp + FP_P);
                sw(c, fp + FP_R, r as u32);
                if r > 0 {
                    sw(c, fp + FP_P, p.wrapping_add(1));
                } else if refill(c, fp)? {
                    return Ok(s.input_failure());
                }
                let p = lw(c, fp + FP_P);
                let b = lbu(c, p);
                if !is_space(c, b) {
                    break;
                }
                r = left(c, fp);
            }
        }
    }

    let arm = lw(c, KIND_TABLE.wrapping_add(kind * 4));
    match arm {
        KIND_CHARS => scan_chars(c, s, flags, width),
        KIND_CLASS => scan_class(c, s, flags, width, &class),
        KIND_STRING => scan_string(c, s, flags, width),
        KIND_INT => scan_int(c, s, flags, width, base, ccfn),
        KIND_FLOAT => scan_float(c, s, flags, width),
        _ => Err(stuck(c, "__svfscanf: unknown kind arm")),
    }
}

/// `%n`: store the characters consumed (unless suppressed) as a short, a long long or an int.
fn store_nread(c: &mut Cpu, s: &mut Scan, flags: u32) -> R<Flow> {
    if flags & SUPPRESS != 0 {
        return Ok(Flow::Next);
    }
    let slot = s.next_slot();
    let dst = lw(c, slot);
    if flags & SHORT != 0 {
        c.sh(dst, s.nread as u64);
    } else if flags & LONG != 0 {
        c.sd(dst, sx(s.nread));
    } else {
        sw(c, dst, s.nread);
    }
    Ok(Flow::Next)
}

/// `%c`: `width` characters (default 1), skipped or `fread` into the output.
fn scan_chars(c: &mut Cpu, s: &mut Scan, flags: u32, width: u32) -> R<Flow> {
    let fp = s.fp;
    let width = if width == 0 { 1 } else { width };
    if flags & SUPPRESS == 0 {
        let slot = s.next_slot();
        let dst = lw(c, slot);
        let n = gcall(c, FREAD, [dst, 1, width, fp])?;
        if n == 0 {
            return Ok(s.input_failure());
        }
        s.nread = s.nread.wrapping_add(n);
        s.nassigned = s.nassigned.wrapping_add(1);
        return Ok(Flow::Next);
    }
    // Suppressed: skip whole buffers until the width is reached.
    let mut width = width;
    let mut skipped = 0u32;
    let mut have = lw(c, fp + FP_R);
    loop {
        if have >= width {
            let p = lw(c, fp + FP_P);
            sw(c, fp + FP_R, have.wrapping_sub(width));
            skipped = skipped.wrapping_add(width);
            sw(c, fp + FP_P, p.wrapping_add(width));
            s.nread = s.nread.wrapping_add(skipped);
            return Ok(Flow::Next);
        }
        let p = lw(c, fp + FP_P);
        skipped = skipped.wrapping_add(have);
        width = width.wrapping_sub(have);
        sw(c, fp + FP_P, p.wrapping_add(have));
        if refill(c, fp)? {
            break;
        }
        have = lw(c, fp + FP_R);
    }
    s.nread = s.nread.wrapping_add(skipped);
    Ok(if skipped == 0 {
        s.input_failure()
    } else {
        Flow::Next
    })
}

/// `%[...]`: characters in the class (`class[byte] != 0`), stored NUL-terminated or counted.
fn scan_class(c: &mut Cpu, s: &mut Scan, flags: u32, width: u32, class: &[u8; 256]) -> R<Flow> {
    let fp = s.fp;
    let mut width = if width == 0 { u32::MAX } else { width };
    if flags & SUPPRESS != 0 {
        let mut n = 0u32;
        let mut at = lw(c, fp + FP_P);
        loop {
            let b = lbu(c, at);
            if class[b as usize] == 0 {
                break;
            }
            let have = lw(c, fp + FP_R);
            sw(c, fp + FP_P, at.wrapping_add(1));
            n = n.wrapping_add(1);
            let have = have.wrapping_sub(1);
            width = width.wrapping_sub(1);
            sw(c, fp + FP_R, have);
            if width == 0 {
                break;
            }
            if have as i32 > 0 {
                at = lw(c, fp + FP_P);
                continue;
            }
            if !refill(c, fp)? {
                at = lw(c, fp + FP_P);
                continue;
            }
            if n == 0 {
                return Ok(s.input_failure());
            }
            break;
        }
        s.nread = s.nread.wrapping_add(n);
        return Ok(if n == 0 {
            s.match_failure()
        } else {
            Flow::Next
        });
    }

    let slot = s.next_slot();
    let start = lw(c, slot);
    let mut dst = start;
    let mut at = lw(c, fp + FP_P);
    loop {
        let b = lbu(c, at);
        if class[b as usize] == 0 {
            break;
        }
        let have = lw(c, fp + FP_R);
        width = width.wrapping_sub(1);
        sw(c, fp + FP_R, have.wrapping_sub(1));
        let ch = lbu(c, at);
        sb(c, dst, ch);
        sw(c, fp + FP_P, at.wrapping_add(1));
        dst = dst.wrapping_add(1);
        if width == 0 {
            break;
        }
        if left(c, fp) > 0 {
            at = lw(c, fp + FP_P);
            continue;
        }
        if !refill(c, fp)? {
            at = lw(c, fp + FP_P);
            continue;
        }
        if dst == start {
            return Ok(s.input_failure());
        }
        break;
    }
    let n = dst.wrapping_sub(start);
    if n == 0 {
        return Ok(s.match_failure());
    }
    sb(c, dst, 0);
    s.nassigned = s.nassigned.wrapping_add(1);
    s.nread = s.nread.wrapping_add(n);
    Ok(Flow::Next)
}

/// `%s`: the non-space characters, NUL-terminated when stored.
fn scan_string(c: &mut Cpu, s: &mut Scan, flags: u32, width: u32) -> R<Flow> {
    let fp = s.fp;
    let mut width = if width == 0 { u32::MAX } else { width };
    if flags & SUPPRESS != 0 {
        let mut n = 0u32;
        let mut at = lw(c, fp + FP_P);
        loop {
            let b = lbu(c, at);
            if is_space(c, b) {
                break;
            }
            let have = lw(c, fp + FP_R);
            sw(c, fp + FP_P, at.wrapping_add(1));
            n = n.wrapping_add(1);
            let have = have.wrapping_sub(1);
            width = width.wrapping_sub(1);
            sw(c, fp + FP_R, have);
            if width == 0 {
                break;
            }
            if have as i32 > 0 {
                at = lw(c, fp + FP_P);
                continue;
            }
            if !refill(c, fp)? {
                at = lw(c, fp + FP_P);
                continue;
            }
            break;
        }
        s.nread = s.nread.wrapping_add(n);
        return Ok(Flow::Next);
    }

    let slot = s.next_slot();
    let start = lw(c, slot);
    let mut dst = start;
    let mut at = lw(c, fp + FP_P);
    loop {
        let b = lbu(c, at);
        if is_space(c, b) {
            break;
        }
        let have = lw(c, fp + FP_R);
        width = width.wrapping_sub(1);
        sw(c, fp + FP_R, have.wrapping_sub(1));
        let ch = lbu(c, at);
        sb(c, dst, ch);
        sw(c, fp + FP_P, at.wrapping_add(1));
        dst = dst.wrapping_add(1);
        if width == 0 {
            break;
        }
        if left(c, fp) > 0 {
            at = lw(c, fp + FP_P);
            continue;
        }
        if !refill(c, fp)? {
            at = lw(c, fp + FP_P);
            continue;
        }
        break;
    }
    s.nassigned = s.nassigned.wrapping_add(1);
    s.nread = s.nread.wrapping_add(dst.wrapping_sub(start));
    sb(c, dst, 0);
    Ok(Flow::Next)
}

/// The number text's width: `min(width - 1, 0x15c) + 1` (unsigned; a zero width is "no limit").
fn number_width(width: u32) -> u32 {
    let w = width.wrapping_sub(1);
    (if w < NUMBER_MAX + 1 { w } else { NUMBER_MAX }) + 1
}

/// Take the accepted character `ch` into the text and advance the input. True when `__srefill`
/// failed (end of input).
fn take(c: &mut Cpu, fp: u32, text: &mut Vec<u8>, ch: u32) -> R<bool> {
    text.push(ch as u8);
    let r = lw(c, fp + FP_R).wrapping_sub(1);
    sw(c, fp + FP_R, r);
    if r as i32 > 0 {
        let p = lw(c, fp + FP_P).wrapping_add(1);
        sw(c, fp + FP_P, p);
        Ok(false)
    } else {
        refill(c, fp)
    }
}

/// `ungetc(ch)` of the text byte `b` (sign-extended, as the old body loaded it).
fn unget(c: &mut Cpu, fp: u32, b: u8) -> R<()> {
    gcall(c, UNGETC, [b as i8 as i32 as u32, fp])?;
    Ok(())
}

/// Copy the text with its NUL to a lent stack block and call `target(text, ...)` with it.
fn convert(c: &mut Cpu, text: &[u8], target: u32, rest: &[u64]) -> R<u64> {
    with_block(c, NUMBER_BLOCK, |c, block| {
        for (i, &b) in text.iter().enumerate() {
            sb(c, block + i as u32, b as u32);
        }
        sb(c, block + text.len() as u32, 0);
        let mut args = vec![block as u64];
        args.extend_from_slice(rest);
        call_full(c, target, &args)
    })
}

/// `%d %i %o %u %x %p ...`: collect an integer into the text, then convert it with `ccfn` and
/// store it.
fn scan_int(
    c: &mut Cpu,
    s: &mut Scan,
    flags: u32,
    width: u32,
    mut base: i32,
    ccfn: u32,
) -> R<Flow> {
    let fp = s.fp;
    let mut flags = flags | SIGNOK | NDIGITS | NZDIGITS;
    let mut width = number_width(width);
    let mut text: Vec<u8> = Vec::with_capacity(0x160);
    loop {
        let p = lw(c, fp + FP_P);
        let ch = lbu(c, p);
        let idx = ch.wrapping_sub(0x2b);
        if idx >= 0x4e {
            break;
        }
        let arm = lw(c, INT_TABLE.wrapping_add(idx * 4));
        match arm {
            // '0': base 0 becomes octal with an 0x prefix allowed.
            INT_ZERO => {
                if base == 0 {
                    base = 8;
                    flags |= PFXOK;
                }
                if flags & NZDIGITS != 0 {
                    flags &= !(SIGNOK | NDIGITS | NZDIGITS);
                } else {
                    flags &= !(SIGNOK | PFXOK | NDIGITS);
                }
            }
            // '1'..'7': base = basefix[base].
            INT_OCT => {
                flags &= !(SIGNOK | PFXOK | NDIGITS);
                base = basefix(c, base);
            }
            // '8', '9': base = basefix[base], only if above octal.
            INT_DEC => {
                base = basefix(c, base);
                if base < 9 {
                    break;
                }
                flags &= !(SIGNOK | PFXOK | NDIGITS);
            }
            // Hex letters: only in base 16.
            INT_HEX => {
                if base < 11 {
                    break;
                }
                flags &= !(SIGNOK | PFXOK | NDIGITS);
            }
            // '+', '-': only first.
            INT_SIGN => {
                if flags & SIGNOK == 0 {
                    break;
                }
                flags &= !SIGNOK;
            }
            // 'x', 'X': only right after a leading "0".
            INT_X => {
                if flags & PFXOK == 0 || text.len() != 1 {
                    break;
                }
                base = 16;
                flags &= !PFXOK;
            }
            INT_STOP => break,
            _ => return Err(stuck(c, "__svfscanf: unknown integer arm")),
        }
        if take(c, fp, &mut text, ch)? {
            break;
        }
        width = width.wrapping_sub(1);
        if width == 0 {
            break;
        }
    }

    if flags & NDIGITS != 0 {
        // No digits: push back the last character (a sign) and stop.
        if let Some(&last) = text.last() {
            unget(c, fp, last)?;
        }
        return Ok(s.match_failure());
    }

    // A trailing "x" of a lone "0x" goes back to the input.
    if let Some(&last) = text.last()
        && (last == b'x' || last == b'X')
    {
        text.pop();
        unget(c, fp, last)?;
    }
    let n = text.len() as u32;
    if flags & SUPPRESS != 0 {
        s.nread = s.nread.wrapping_add(n);
        return Ok(Flow::Next);
    }

    // res = (*ccfn)(text, NULL, base), stored as pointer / short / long long / int.
    let res = convert(c, &text, ccfn, &[0, base as i64 as u64])?;
    let slot = s.next_slot();
    let dst = lw(c, slot);
    if flags & POINTER != 0 {
        sw(c, dst, res as u32);
    } else if flags & SHORT != 0 {
        c.sh(dst, res & 0xffff);
    } else if flags & LONG != 0 {
        c.sd(dst, res);
    } else {
        sw(c, dst, res as u32);
    }
    s.nassigned = s.nassigned.wrapping_add(1);
    s.nread = s.nread.wrapping_add(n);
    Ok(Flow::Next)
}

/// `basefix[base]` (a signed short).
fn basefix(c: &mut Cpu, base: i32) -> i32 {
    c.lh(BASEFIX.wrapping_add((base as u32) << 1)) as i16 as i32
}

/// `%e %f %g %E %G`: collect a float into the text, then `atof` it and store a double
/// (`l`/`L`) or a float.
fn scan_float(c: &mut Cpu, s: &mut Scan, flags: u32, width: u32) -> R<Flow> {
    let fp = s.fp;
    let mut flags = flags | SIGNOK | NDIGITS | DPTOK | EXPOK;
    let mut width = number_width(width);
    let mut text: Vec<u8> = Vec::with_capacity(0x160);
    loop {
        let p = lw(c, fp + FP_P);
        let ch = lbu(c, p);
        let idx = ch.wrapping_sub(0x2b);
        if idx >= 0x3b {
            break;
        }
        let arm = lw(c, FLOAT_TABLE.wrapping_add(idx * 4));
        match arm {
            // Digits.
            FLT_DIGIT => flags &= !(SIGNOK | NDIGITS),
            // '+', '-': at the start or right after the exponent.
            FLT_SIGN => {
                if flags & SIGNOK == 0 {
                    break;
                }
                flags &= !SIGNOK;
            }
            // '.': once, before the exponent.
            FLT_DOT => {
                if flags & DPTOK == 0 {
                    break;
                }
                flags &= !(SIGNOK | DPTOK);
            }
            // 'e', 'E': once, after a digit.
            FLT_EXP => {
                if flags & (EXPOK | NDIGITS) != EXPOK {
                    break;
                }
                flags = (flags & !(EXPOK | DPTOK)) | SIGNOK | NDIGITS;
            }
            FLT_STOP => break,
            _ => return Err(stuck(c, "__svfscanf: unknown float arm")),
        }
        if take(c, fp, &mut text, ch)? {
            break;
        }
        width = width.wrapping_sub(1);
        if width == 0 {
            break;
        }
    }

    if flags & NDIGITS != 0 {
        if flags & EXPOK != 0 {
            // No digits at all: push everything back and stop.
            for &b in text.iter().rev() {
                unget(c, fp, b)?;
            }
            return Ok(s.match_failure());
        }
        // An exponent without digits: push back its sign and the 'e'.
        let mut b = text.pop().unwrap_or(0);
        if b != b'e' && b != b'E' {
            unget(c, fp, b)?;
            b = text.pop().unwrap_or(0);
        }
        unget(c, fp, b)?;
    }

    let n = text.len() as u32;
    if flags & SUPPRESS != 0 {
        s.nread = s.nread.wrapping_add(n);
        return Ok(Flow::Next);
    }

    let value = convert(c, &text, ATOF, &[])?;
    let slot = s.next_slot();
    if flags & (LONG | LONGDBL) != 0 {
        let dst = lw(c, slot);
        c.sd(dst, value);
    } else {
        call_full(c, TRUNCDFSF2, &[value])?;
        let dst = lw(c, slot);
        c.swc1(0, dst);
    }
    s.nassigned = s.nassigned.wrapping_add(1);
    s.nread = s.nread.wrapping_add(n);
    Ok(Flow::Next)
}

fn a_svfscanf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = svfscanf(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0041_7ab8, a_svfscanf, "__svfscanf")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, elf_image, fill, put_char_table};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_316fb8_2`).
    const GATE: u32 = DATA + 0x4660;
    const MAGIC: u32 = 0x5e31_0024;

    const ENTRY: u32 = 0x0041_7ab8;
    const RESULT: u32 = DATA + 0x7000;

    /// The string FILE, the input, the format, the va_list, its outputs, the reent.
    const T_FILE: u32 = DATA;
    const T_INPUT: u32 = DATA + 0x1000;
    const T_FMT: u32 = DATA + 0x2000;
    const T_AP: u32 = DATA + 0x3000;
    const T_OUT: u32 = DATA + 0x4000;
    const T_REENT: u32 = DATA + 0x6000;
    /// `eofread`, the string FILE's read function.
    const T_EOFREAD: u32 = 0x0041_78a8;
    /// The locale name `_mbtowc_r` reads from the reent (`"C-SJIS"` in the image).
    const LOCALE_SJIS: u32 = 0x0049_a200;

    /// (format, input) pairs reaching every directive, conversion and failure path. A format with
    /// a Shift-JIS lead byte (0x81 0x40) runs under the SJIS locale (two-byte format characters).
    const CASES: &[(&[u8], &[u8])] = &[
        (b"%d", b"  123 x"),
        (b"%i", b"0x1fz"),
        (b"%i", b"017 "),
        (b"%i", b"0xg"),
        (b"%o %O", b"777 12"),
        (b"%o", b"89"),
        (b"%u", b"+42"),
        (b"%x %X", b"dead BEEF"),
        (b"%p", b"0x1234"),
        (b"%hd %ld %D", b"-7 99 123"),
        (b"%*d %d", b"5 6"),
        (b"%3d%d", b"12345"),
        (b"%999d", b"8"),
        (b"%d", b"-z"),
        (b"%d", b"z"),
        (b"%d", b"+"),
        (b"%x", b"0x"),
        (b"%d", b"12-3"),
        (b"%d", b"9a"),
        (b"%i", b"-0x10"),
        (b"%i", b"0"),
        (b"%x", b"0X1A"),
        (b"%4i", b"0x7fff"),
        (b"%lu", b"4294967295"),
        (b"%ld", b"-2147483648"),
        (b"%f", b"3.25"),
        (b"%lf %Lf", b"-1.5e2 +.5"),
        (b"%e", b"1e"),
        (b"%g", b"1e+"),
        (b"%f", b"+."),
        (b"%*f %f", b"1.0 2.5"),
        (b"%f", b"."),
        (b"%E", b"2E5x"),
        (b"%f", b"1.2.3"),
        (b"%e", b"e5"),
        (b"%f", b"-"),
        (b"%G", b"1e5"),
        (b"%5f", b"123.456"),
        (b"%s", b"  hello world"),
        (b"%3s%s", b"abcdef"),
        (b"%*s %s", b"skip keep"),
        (b"%*s", b"tail"),
        (b"%[abc]", b"abcabd"),
        (b"%[^,],%s", b"foo,bar"),
        (b"%*[0-9]%d", b"123 45"),
        (b"%[a]", b"b"),
        (b"%*[a]", b"b"),
        (b"%2[a-z]", b"abc"),
        (b"%*2[a-z]%c", b"abc"),
        (b"%[a-z]", b"abc"),
        (b"%[]a]", b"]a]b"),
        (b"%[a-]", b"a-b"),
        (b"%[a-", b"aaa"),
        (b"%[\x80-z]", b"abc"),
        (b"%[^\x80]", b"abc"),
        (b"%c", b"x"),
        (b"%3c", b"abcd"),
        (b"%*2c%c", b"abc"),
        (b"%*5c", b"ab"),
        (b"%c", b""),
        (b"%d%n%hn%ln%*n", b"12"),
        (b"abc%d", b"abc5"),
        (b"abc%d", b"abd5"),
        (b"ab", b"a"),
        (b"%%%d", b"%7"),
        (b"%", b"1"),
        (b"%q", b"33"),
        (b"%Q", b"44"),
        (b"%\xb5", b"5"),
        (b" %d", b"\t\n 9"),
        (b" ", b"   "),
        (b"%d %d", b"1"),
        (b"%d", b""),
        (b"%s", b"   "),
        (b"%d %s %c %f %x", b"12 ab c 1.5 ff"),
        (b"%hu,%lx;%5c", b"65535,ffff;12345"),
        (b"\x81\x40%d", b"5"),
        (b"%d\x81\x40%d", b"1\x81\x40"),
        (b"\x81\x40 %s", b"\x81\x40 ok"),
    ];

    fn old_svfscanf(c: &mut Cpu) {
        ssx3_ee::s15::f_00417ab8__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT + 8, pc as u64);
    }

    fn new_svfscanf(c: &mut Cpu) {
        a_svfscanf(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT + 8, pc as u64);
    }

    /// The old body's `_mbtowc_r` and `__sccl` calls are the typed side's owned cores: not
    /// compared (what they call, `strlen`/`strcmp`, is on both sides).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0041_8958 | 0x0041_85d0 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// The four jump tables, with the game's arms.
    fn jump_tables(c: &mut Cpu) {
        let spec: &[(&[u8], u32)] = &[
            (b"\0", SPEC_NUL),
            (b"%", SPEC_PERCENT),
            (b"*", SPEC_SUPPRESS),
            (b"0123456789", SPEC_DIGIT),
            (b"D", SPEC_BIG_D),
            (b"EGefg", SPEC_FLOAT),
            (b"L", SPEC_LONGDBL),
            (b"O", SPEC_BIG_O),
            (b"Xx", SPEC_X),
            (b"[", SPEC_CLASS),
            (b"c", SPEC_C),
            (b"d", SPEC_D),
            (b"h", SPEC_SHORT),
            (b"i", SPEC_I),
            (b"l", SPEC_LONG),
            (b"n", SPEC_N),
            (b"o", SPEC_O),
            (b"p", SPEC_P),
            (b"s", SPEC_S),
            (b"u", SPEC_U),
        ];
        put_char_table(c, SPEC_TABLE, 0, 0x79, spec, SPEC_DEFAULT);
        let kinds = [KIND_CHARS, KIND_CLASS, KIND_STRING, KIND_INT, KIND_FLOAT];
        for (i, arm) in kinds.into_iter().enumerate() {
            c.bus.write32(KIND_TABLE + 4 * i as u32, arm);
        }
        let int: &[(&[u8], u32)] = &[
            (b"+-", INT_SIGN),
            (b"0", INT_ZERO),
            (b"1234567", INT_OCT),
            (b"89", INT_DEC),
            (b"ABCDEFabcdef", INT_HEX),
            (b"Xx", INT_X),
        ];
        put_char_table(c, INT_TABLE, b'+', 0x4e, int, INT_STOP);
        let float: &[(&[u8], u32)] = &[
            (b"+-", FLT_SIGN),
            (b".", FLT_DOT),
            (b"0123456789", FLT_DIGIT),
            (b"Ee", FLT_EXP),
        ];
        put_char_table(c, FLOAT_TABLE, b'+', 0x3b, float, FLT_STOP);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        elf_image(c);
        jump_tables(c);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);
        let n = CASES.len();
        let (fmt, input) = CASES[seed as usize % n];
        // Later seeds cut the input short at a random point to reach the end-of-input paths.
        let len = if seed as usize >= n && seed % 2 == 1 {
            r.next_u32() as usize % (input.len() + 1)
        } else {
            input.len()
        };
        for (i, &b) in fmt.iter().enumerate() {
            c.bus.write8(T_FMT + i as u32, b);
        }
        c.bus.write8(T_FMT + fmt.len() as u32, 0);
        for (i, &b) in input[..len].iter().enumerate() {
            c.bus.write8(T_INPUT + i as u32, b);
        }
        c.bus.write8(T_INPUT + len as u32, 0);
        // The FILE, laid out as sscanf does.
        fill(c, &mut r, T_FILE, 0x60 / 4);
        let f = T_FILE;
        c.bus.write32(f + FP_P, T_INPUT);
        c.bus.write32(f + FP_R, len as u32);
        c.bus.write16(f + 0xc, 0x4); // __SRD
        c.bus.write32(f + 0x10, T_INPUT); // _bf._base
        c.bus.write32(f + 0x14, len as u32); // _bf._size
        c.bus.write32(f + 0x20, T_EOFREAD); // _read
        c.bus.write32(f + 0x30, 0); // _ub._base
        c.bus.write32(f + 0x44, 0); // _lb._base
        c.bus.write32(f + 0x54, T_REENT); // _data
        c.bus.write32(T_REENT + 0x38, 1); // __sdidinit
        if fmt.contains(&0x81) {
            // A two-byte format character: the SJIS locale on the reent `_mbtowc_r` reads.
            c.bus.write32(IMPURE_PTR, T_REENT);
            c.bus.write32(T_REENT + 0x34, LOCALE_SJIS);
            c.bus.write32(MB_CUR_MAX, 2);
        }
        // va_list: 8-byte slots, each pointing at a 0x40-byte output.
        fill(c, &mut r, T_OUT, 0x200 / 4);
        for i in 0..8u32 {
            c.bus.write32(T_AP + 8 * i, T_OUT + 0x40 * i);
            c.bus.write32(T_AP + 8 * i + 4, 0);
        }
        c.g[A0][0] = sx(T_FILE);
        c.g[A1][0] = sx(T_FMT);
        c.g[A2][0] = sx(T_AP);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.pc = ENTRY;
    }

    /// Real callees throughout (`__srefill`/`eofread`, `fread`, `ungetc`, `strtol`, `strtoul`,
    /// `atof`, `__truncdfsf2`, `strlen`/`strcmp`); the old body's `_mbtowc_r` and `__sccl` are
    /// dropped from its calls. Branches reached: format white space (skipped, input ends while
    /// skipping), literals (match, mismatch, end of input, a format byte of 0x80 or more, two-byte
    /// characters), `%%`, every flag (`* h l L`), widths, `c`/`s`/`[`/`n`/`d`/`i`/`o`/`u`/`x`/`p`/
    /// `D`/`O`/`e f g`/unknown conversions (also upper case), a NUL after `%`, the `[` class forms
    /// (negated, ranges, a leading `]` or `-`, an unterminated class, members of 0x80 or more),
    /// suppressed and stored scans of every kind, the number scans' sign/prefix/exponent/dot arms and
    /// their push-back paths, a number cut by the width, and input ending in each scan (later
    /// seeds). Not reached: an invalid multibyte format character (the old body loops on it).
    #[test]
    fn svfscanf_boundary() {
        fakes::boundary_mapped(old_svfscanf, new_svfscanf, 400, &setup, map, &[]);
    }
}
