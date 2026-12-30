//! newlib stdio (FILE streams, the `_r` reentrant syscall wrappers, the printf family), native
//! (`docs/plans/single-loop.md`, cluster n4, list `list-n4-stdio-1.txt`).
//!
//! Replaces `__sread`/`__swrite`/`__sseek`/`__sclose`/`__sflags`, `_mbtowc_r`, `vfprintf` (the
//! float/integer dispatcher), `_vfiprintf_r`, `_localeconv_r`, the `_*_r` syscall wrappers,
//! `_fstat`, `_kill`, `_fopen_r`, `_fwalk` and `_printf_r`. Every function is
//! `fn(&mut Cpu, ..) -> R<..>` over typed values; the `a_*` functions are the thin register
//! adapters of [`TYPED`].
//!
//! List `n4-stdio-3` adds `fflush`, `std`, `__sfmoreglue`, `__sfp`, `__sinit`, `fread_bcopy`,
//! `fread`, `ungetc`, the tty syscall stubs `_write`/`_read`/`_open`/`_close`/`_lseek` and the
//! float printf core `_vfprintf_r` (a sibling of `_vfiprintf_r`: same engine, its own tables and
//! `vfprintf_BufferedWrite`, plus the float arm).
//!
//! Kept on purpose:
//! - `FILE` is guest memory (`FP_*` offsets): register-level code (`fopen`, `fseek`, `sprintf`,
//!   the float formatter) reads and writes it. The `FILE` of a string stream keeps the buffer
//!   pointer (`+0`), the room (`+8`) and the flags (`+0xc`) where the old body had them.
//! - The 0x50-byte scratch frame of `_vfiprintf_r` and the va_list block of `_printf_r` are guest
//!   stack: callees take pointers into them (the digit buffer, the sign byte, the `0x` prefix, the
//!   `mbstate_t` and `wchar_t` slots, the length the thousands-separator helper writes, the
//!   register spill the float formatter reads through `ap`). The conversion state itself (flags,
//!   width, precision, the written count) is Rust locals.
//! - Calls into other register-level code (`_read_r`, `memcpy`, `vfiprintf_BufferedWrite`,
//!   `strlen`, ...) stay `gcall`s by address, so their call logs match the old body.
//! - The tables the old body read at run time (the specifier table, the JIS state tables and
//!   their jump table, the hex digit strings) are read from guest memory the same way.
//!
//! Not reproduced on purpose: cycle charges, event delivery on loop back edges, stack garbage,
//! the register-level jump table dispatch (an entry that is none of the known arms halts with a
//! message). `__udivdi3`/`__umoddi3` in the decimal digit loop are native `u64` division (the
//! tests drop their calls from the log of the old body).

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const READ_R: u32 = 0x0041_fd10;
const WRITE_R: u32 = 0x0041_fdd0;
const LSEEK_R: u32 = 0x0041_fc50;
const CLOSE_R: u32 = 0x0041_fb98;
const OPEN_R: u32 = 0x0041_fcb0;
/// The newlib syscall stubs under the `_r` wrappers.
const STUB_CLOSE: u32 = 0x0042_4488;
const STUB_OPEN: u32 = 0x0042_4460;
const STUB_READ: u32 = 0x0042_43e8;
const STUB_WRITE: u32 = 0x0042_4368;
const STUB_LSEEK: u32 = 0x0042_4498;
const STUB_FSTAT: u32 = 0x0042_4558;
const SFLAGS: u32 = 0x0042_0180;
const SFP: u32 = 0x0042_0010;
const FSEEK: u32 = 0x0041_7008;
const MBTOWC_R: u32 = 0x0041_8958;
const VFPRINTF_R: u32 = 0x0041_b728;
const VFIPRINTF_R: u32 = 0x0041_ca70;
const BUFFERED_WRITE: u32 = 0x0041_c938;
const INSERT_THOUSANDS_SEP: u32 = 0x0041_c788;

// --- Guest data. -------------------------------------------------------------------------------

/// `struct __sFILE` (newlib, this build): the offsets the stream functions use.
const FP_P: u32 = 0x0;
const FP_W: u32 = 0x8;
const FP_FLAGS: u32 = 0xc;
const FP_FILE: u32 = 0xe;
const FP_BF_SIZE: u32 = 0x14;
const FP_COOKIE: u32 = 0x1c;
const FP_READ: u32 = 0x20;
const FP_WRITE: u32 = 0x24;
const FP_SEEK: u32 = 0x28;
const FP_CLOSE: u32 = 0x2c;
const FP_OFFSET: u32 = 0x50;
const FP_DATA: u32 = 0x54;
/// Size of one `FILE` in a glue block.
const FILE_SIZE: u32 = 0x58;

/// `__SSTR`: the stream writes into a string buffer (`sprintf`).
const SSTR: u32 = 0x200;
/// `__SAPP`: append mode, seek to the end before writing.
const SAPP: u32 = 0x100;
/// The flag `__sread`/`__swrite`/`__sseek` keep in sync with the success of the last call.
const SOPT: u32 = 0x1000;

/// `struct _reent`: stdout, the glue list, the locale name used by `_mbtowc_r`.
const REENT_STDOUT: u32 = 0x8;
const REENT_GLUE: u32 = 0x1d8;
const REENT_LOCALE: u32 = 0x34;
/// The reentrant struct's `_errno` word.
const REENT_ERRNO: u32 = 0x004a_0000 + 0x5bb8;
/// The built-in C locale object.
const C_LOCALE: u32 = 0x0049_a790;

/// The three locale names `_mbtowc_r` knows (`"C-SJIS"`, `"C-EUCJP"`, `"C-JIS"`).
const LOCALE_SJIS: u32 = 0x0049_a200;
const LOCALE_EUCJP: u32 = 0x0049_a208;
const LOCALE_JIS: u32 = 0x0049_a210;
/// The JIS shift state machine: `[state][class]` action and next-state tables (9 classes per
/// row) and the table of the code addresses of the arms (indexed by action).
const JIS_ACTIONS: u32 = 0x0045_4af8;
const JIS_STATES: u32 = 0x0045_4948;
const JIS_JUMP: u32 = 0x0049_a220;
/// The arms of the JIS action jump table (code addresses in the old body).
const JIS_ONE_BYTE: u32 = 0x0041_8c00;
const JIS_TWO_BYTES: u32 = 0x0041_8c14;
const JIS_TWO_BYTES_STATE1: u32 = 0x0041_8c20;
const JIS_ADVANCE: u32 = 0x0041_8c48;
const JIS_LOOP: u32 = 0x0041_8c4c;
const JIS_RESET_ZERO: u32 = 0x0041_8bf0;
const JIS_INVALID: u32 = 0x0041_8a00;

/// `vfprintf`'s float/integer decision: the table of arms indexed by the specifier ('E'..'g'),
/// and its two arms.
const FLOAT_SPEC_TABLE: u32 = 0x0049_a320;
const FLOAT_SPEC_FIRST: u32 = 0x45;
const FLOAT_SPEC_COUNT: i32 = 0x23;
const ARM_FLOAT: u32 = 0x0041_b6e8;
const ARM_CONTINUE: u32 = 0x0041_b6fc;

/// `_vfiprintf_r`: the reent pointer and the `MB_CUR_MAX` word its `_mbtowc_r` calls take, the
/// specifier table (`' '`..`'x'`), and the constant strings the output arms use.
const REENT_PTR: u32 = 0x0045_4944;
const MB_LEN: u32 = 0x0045_5140;
const SPEC_TABLE: u32 = 0x0049_a620;
const SPEC_COUNT: i32 = 0x59;
const SPACES: u32 = 0x0049_a5a0;
const ZEROS: u32 = 0x0049_a5b0;
const HEX_LOWER: u32 = 0x0049_a5c0;
const NULL_STR: u32 = 0x0049_a5d8;
const HEX_UPPER: u32 = 0x0049_a5e0;

/// The arms of the specifier table (code addresses in the old body).
const A_SPACE: u32 = 0x0041_cc14;
const A_HASH: u32 = 0x0041_cc2c;
const A_QUOTE: u32 = 0x0041_cc34;
const A_STAR: u32 = 0x0041_cc3c;
const A_MINUS: u32 = 0x0041_cc54;
const A_PLUS: u32 = 0x0041_cc5c;
const A_DOT: u32 = 0x0041_cc68;
const A_ZERO: u32 = 0x0041_ccdc;
const A_DIGIT: u32 = 0x0041_cce4;
const A_SHORT: u32 = 0x0041_cd18;
const A_LONG: u32 = 0x0041_cd20;
const A_QUAD: u32 = 0x0041_cd34;
const A_CHAR: u32 = 0x0041_cd3c;
const A_BIG_D: u32 = 0x0041_cd68;
const A_D: u32 = 0x0041_cd6c;
const A_N: u32 = 0x0041_cdbc;
const A_BIG_O: u32 = 0x0041_ce24;
const A_O: u32 = 0x0041_ce28;
const A_P: u32 = 0x0041_ce68;
const A_S: u32 = 0x0041_ce8c;
const A_BIG_U: u32 = 0x0041_ceec;
const A_U: u32 = 0x0041_cef0;
const A_BIG_X: u32 = 0x0041_cf30;
const A_X: u32 = 0x0041_cf3c;
const A_DEFAULT: u32 = 0x0041_d134;

/// Conversion flags of this build's `_vfiprintf_r` (not newlib's bit numbers).
const ALT: u32 = 0x0001;
const HASHX: u32 = 0x0002;
const LEFT: u32 = 0x0004;
const LONGINT: u32 = 0x0010;
const LONGLONG: u32 = 0x0020;
const SHORTINT: u32 = 0x0040;
const ZEROPAD: u32 = 0x0080;
const GROUP: u32 = 0x0200;

/// The scratch frame of `_vfiprintf_r` (offsets from its base, as in the old frame): the digits
/// are built backwards from `NUMBUF`, `PREFIXBUF` is the `0x`/`0X` prefix, then the `wchar_t`
/// and `mbstate_t` slots the `_mbtowc_r` calls fill, the sign byte and the length slot (the
/// thousands-separator helper writes it through a pointer).
const FRAME: u32 = 0x50;
const NUMBUF: u32 = 0x28;
const PREFIXBUF: u32 = 0x30;
const WC: u32 = 0x40;
const SIGN: u32 = 0x42;
const MBSTATE: u32 = 0x44;
const LEN: u32 = 0x48;

// --- Helpers. ----------------------------------------------------------------------------------

fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn lh(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

fn lhu(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn lbu(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn sw(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn sh(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn sb(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Guest memory lent to `_fstat_r` for a `struct stat` (the stub writes up to `+0x50`; this is
/// the old `__smakebuf` frame, never less than the record).
const STAT_LEND: u32 = 0x90;

/// `_fstat_r(reent, fd, &st)` on a lent `struct stat`: its result, the mode word (`+4`) and the
/// size (`+0x10`), read right after the call.
fn fstat_lent(c: &mut Cpu, reent: u32, fd: u32) -> R<(u32, u32, u64)> {
    lend(c, STAT_LEND, |c, st| {
        let r = call_fstat_r(c, reent, fd, st)?;
        Ok((r, lw(c, st + 4), c.ld(st + 0x10)))
    })
}

/// Nothing can continue: halt with `what`.
fn stuck(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, what);
    Unwound
}

// --- The stream methods (`FILE.read/write/seek/close`). ----------------------------------------

/// `int __sread(void *cookie, char *buf, int n)` (0x417948): `_read_r` on the stream's fd; an
/// error clears `SOPT` in the flags, else the seek position advances by the bytes read.
pub fn sread(c: &mut Cpu, cookie: u32, buf: u32, n: u32) -> R<u32> {
    let data = lw(c, cookie + FP_DATA);
    let fd = lh(c, cookie + FP_FILE);
    let got = call_read_r(c, data, fd, buf, n)?;
    if (got as i32) < 0 {
        let flags = lhu(c, cookie + FP_FLAGS);
        sh(c, cookie + FP_FLAGS, flags & !SOPT);
    } else {
        let pos = lw(c, cookie + FP_OFFSET);
        sw(c, cookie + FP_OFFSET, pos.wrapping_add(got));
    }
    Ok(got)
}

/// `int __swrite(void *cookie, const char *buf, int n)` (0x4179b0): in append mode seek to the
/// end first, then `_write_r`; `SOPT` is cleared before the write.
pub fn swrite(c: &mut Cpu, cookie: u32, buf: u32, n: u32) -> R<u32> {
    if lhu(c, cookie + FP_FLAGS) & SAPP != 0 {
        let data = lw(c, cookie + FP_DATA);
        let fd = lh(c, cookie + FP_FILE);
        call_lseek_r(c, data, fd, 0, 2)?;
    }
    let flags = lhu(c, cookie + FP_FLAGS);
    let fd = lh(c, cookie + FP_FILE);
    let data = lw(c, cookie + FP_DATA);
    sh(c, cookie + FP_FLAGS, flags & !SOPT);
    call_write_r(c, data, fd, buf, n)
}

/// `int __sseek(void *cookie, int off, int whence)` (0x417a30): `_lseek_r`; on success store
/// the position and set `SOPT`, on failure clear it; returns what `_lseek_r` returned.
pub fn sseek(c: &mut Cpu, cookie: u32, off: u32, whence: u32) -> R<u32> {
    let data = lw(c, cookie + FP_DATA);
    let fd = lh(c, cookie + FP_FILE);
    let pos = call_lseek_r(c, data, fd, off, whence)?;
    let flags = lhu(c, cookie + FP_FLAGS);
    if pos != u32::MAX {
        sw(c, cookie + FP_OFFSET, pos);
        sh(c, cookie + FP_FLAGS, flags | SOPT);
    } else {
        sh(c, cookie + FP_FLAGS, flags & !SOPT);
    }
    Ok(pos)
}

/// `int __sclose(void *cookie)` (0x417a98): `_close_r` on the stream's fd.
pub fn sclose(c: &mut Cpu, cookie: u32) -> R<u32> {
    let data = lw(c, cookie + FP_DATA);
    let fd = lh(c, cookie + FP_FILE);
    call_close_r(c, data, fd)
}

/// `int __sflags(struct _reent *r, const char *mode, int *optr)` (0x420180): decode a stdio
/// mode ("r", "w", "a", optionally with "+" second or third): returns the `__SRD`/`__SWR`/
/// `__SRW` flags and stores the open flags through `optr`; an unknown mode stores `EINVAL`
/// (22) through `r` and returns 0.
pub fn sflags(c: &mut Cpu, reent: u32, mode: u32, optr: u32) -> u32 {
    let (stream, access, extra): (u32, u32, u32) = match c.lb(mode) as u8 {
        b'r' => (0x4, 0, 0),
        b'a' => (0x108, 1, 0x208),
        b'w' => (0x8, 1, 0x600),
        _ => {
            sw(c, reent, 22);
            return 0;
        }
    };
    let second = c.lb(mode.wrapping_add(1)) as u8;
    let plus = second == b'+' || c.lb(mode.wrapping_add(2)) as u8 == b'+';
    let (stream, access) = if plus { (0x10, 2) } else { (stream, access) };
    sw(c, optr, access | extra);
    stream
}

// --- Multibyte decoding. -----------------------------------------------------------------------

/// Where `_mbtowc_r` leaves its results: the guest slots (`pwc`, `state`) of the register-level
/// adapter, or Rust values for a typed caller ([`MbValue`]). The decoder stores in the order of
/// the old body (the state word, then the character), so a guest sink keeps the old writes.
trait MbSink {
    /// The multibyte state word (read only by the ISO-2022-JP locale).
    fn load_state(&mut self, c: &mut Cpu) -> u32;
    fn store_state(&mut self, c: &mut Cpu, v: u32);
    /// The decoded character (a 16-bit `wchar_t`; the low half of `v` is kept).
    fn store_wc(&mut self, c: &mut Cpu, v: u32);
}

/// The guest slots `pwc` (nothing is written for a null one: the old body's sink was a stack
/// slot) and `state`.
struct GuestMb {
    pwc: u32,
    state: u32,
}

impl MbSink for GuestMb {
    fn load_state(&mut self, c: &mut Cpu) -> u32 {
        lw(c, self.state)
    }
    fn store_state(&mut self, c: &mut Cpu, v: u32) {
        sw(c, self.state, v);
    }
    fn store_wc(&mut self, c: &mut Cpu, v: u32) {
        if self.pwc != 0 {
            sh(c, self.pwc, v);
        }
    }
}

/// The result of one `_mbtowc_r` call as Rust values (the owned core of the typed callers, e.g.
/// `__svfscanf`): the return value, the character if one was decoded and the new multibyte
/// state if the call set it. `state` goes in as the current multibyte state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MbValue {
    pub ret: u32,
    pub wc: Option<u16>,
    pub state: u32,
}

struct ValueMb {
    state: u32,
    wc: Option<u16>,
}

impl MbSink for ValueMb {
    fn load_state(&mut self, _c: &mut Cpu) -> u32 {
        self.state
    }
    fn store_state(&mut self, _c: &mut Cpu, v: u32) {
        self.state = v;
    }
    fn store_wc(&mut self, _c: &mut Cpu, v: u32) {
        self.wc = Some(v as u16);
    }
}

/// The C locale (and any locale name shorter than two bytes): one byte per character.
fn single_byte(c: &mut Cpu, out: &mut dyn MbSink, s: u32) -> u32 {
    if s == 0 {
        return 0;
    }
    let b = lbu(c, s);
    out.store_wc(c, b);
    (b != 0) as u32
}

/// A two-byte character at `s`: `wc = s[0] << 8 | s[1]`, 2 bytes.
fn two_bytes(c: &mut Cpu, out: &mut dyn MbSink, s: u32) -> u32 {
    let lead = lbu(c, s);
    let trail = lbu(c, s.wrapping_add(1));
    out.store_wc(c, (lead << 8).wrapping_add(trail));
    2
}

/// The JIS shift-sequence class of a byte (the column of the state tables).
fn jis_class(ch: u32) -> u32 {
    // The class of everything else: printable ASCII is 7, the rest 8.
    let other = |ch: u32| {
        let d = ch.wrapping_sub(0x21) as i32 as i64 as u64;
        if 0x5d < d { 8 } else { 7 }
    };
    if ch == 0x28 {
        return 2; // '('
    }
    if ch < 41 {
        if ch == 0x1b {
            return 0; // ESC
        }
        if ch >= 28 {
            if ch == 0x24 {
                return 1; // '$'
            }
        } else if ch == 0 {
            return 6;
        }
        other(ch)
    } else {
        if ch == 0x42 {
            return 4; // 'B'
        }
        if ch < 67 {
            if ch == 0x40 {
                return 3; // '@'
            }
        } else if ch == 0x4a {
            return 5; // 'J'
        }
        other(ch)
    }
}

/// `int _mbtowc_r(struct _reent *r, wchar_t *pwc, const char *s, size_t n, mbstate_t *state)`
/// (0x418958): decode the next character of `s` under the reent's locale (`"C-SJIS"`,
/// `"C-EUCJP"`, `"C-JIS"`; anything else is single byte), write it through `pwc` and return the
/// bytes used (-1 invalid or incomplete, 0 for a null string or the end of one).
pub fn mbtowc_r(c: &mut Cpu, reent: u32, pwc: u32, s: u32, n: u32, state: u32) -> R<u32> {
    mbtowc_with(c, reent, s, n, &mut GuestMb { pwc, state })
}

/// [`mbtowc_r`] with the results as Rust values (the owned core): `state` is the multibyte state
/// going in; `pwc` is never written, the decoded character comes back in the value.
pub fn mbtowc_value(c: &mut Cpu, reent: u32, s: u32, n: u32, state: u32) -> R<MbValue> {
    let mut out = ValueMb { state, wc: None };
    let ret = mbtowc_with(c, reent, s, n, &mut out)?;
    Ok(MbValue {
        ret,
        wc: out.wc,
        state: out.state,
    })
}

fn mbtowc_with(c: &mut Cpu, reent: u32, s: u32, n: u32, out: &mut dyn MbSink) -> R<u32> {
    let minus1 = -1i32 as u32;
    if s != 0 && n == 0 {
        return Ok(minus1);
    }
    let name = lw(c, reent + REENT_LOCALE);
    if name == 0 {
        return Ok(single_byte(c, out, s));
    }
    if ssx3_game_lib::memory::call_strlen_a(c, name)? < 2 {
        return Ok(single_byte(c, out, s));
    }
    let name = lw(c, reent + REENT_LOCALE);
    if ssx3_game_libc::mem::call_strcmp(c, name, LOCALE_SJIS)? == 0 {
        // Shift-JIS: lead 0x81..0x9f or 0xe0..0xef, trail 0x40..0x7e or 0x80..0xfc.
        if s == 0 {
            return Ok(0);
        }
        let lead = lbu(c, s);
        if !((0x81..=0x9f).contains(&lead) || (0xe0..=0xef).contains(&lead)) {
            return Ok(single_byte(c, out, s));
        }
        let trail = lbu(c, s.wrapping_add(1));
        if n < 2 {
            return Ok(minus1);
        }
        if (0x40..=0x7e).contains(&trail) || (0x80..=0xfc).contains(&trail) {
            return Ok(two_bytes(c, out, s));
        }
        return Ok(minus1);
    }
    let name = lw(c, reent + REENT_LOCALE);
    if ssx3_game_libc::mem::call_strcmp(c, name, LOCALE_EUCJP)? == 0 {
        // EUC-JP: lead and trail both 0xa1..0xfe.
        if s == 0 {
            return Ok(0);
        }
        let lead = lbu(c, s);
        if !(0xa1..=0xfe).contains(&lead) {
            return Ok(single_byte(c, out, s));
        }
        let trail = lbu(c, s.wrapping_add(1));
        if n < 2 || !(0xa1..=0xfe).contains(&trail) {
            return Ok(minus1);
        }
        return Ok(two_bytes(c, out, s));
    }
    let name = lw(c, reent + REENT_LOCALE);
    if ssx3_game_libc::mem::call_strcmp(c, name, LOCALE_JIS)? != 0 {
        return Ok(single_byte(c, out, s));
    }
    // ISO-2022-JP: a table-driven state machine over escape sequences.
    if s == 0 {
        out.store_state(c, 0);
        return Ok(1);
    }
    let mut row: u32 = if out.load_state(c) == 0 { 0 } else { 3 };
    let mut i = 0u32;
    let mut start = s;
    loop {
        let at = s.wrapping_add(i);
        let ch = lbu(c, at);
        let idx = row
            .wrapping_mul(9)
            .wrapping_add(jis_class(ch))
            .wrapping_mul(4);
        let action = lw(c, JIS_ACTIONS.wrapping_add(idx));
        row = lw(c, JIS_STATES.wrapping_add(idx));
        if action >= 8 {
            return Ok(minus1);
        }
        match lw(c, JIS_JUMP + action * 4) {
            JIS_ONE_BYTE => {
                out.store_state(c, 0);
                let b = lbu(c, start);
                out.store_wc(c, b);
                return Ok(i + 1);
            }
            JIS_TWO_BYTES => {
                out.store_state(c, 0);
                two_bytes(c, out, start);
                return Ok(i + 1);
            }
            JIS_TWO_BYTES_STATE1 => {
                out.store_state(c, 1);
                two_bytes(c, out, start);
                return Ok(start.wrapping_sub(s).wrapping_add(2));
            }
            JIS_ADVANCE => start = at.wrapping_add(1),
            JIS_LOOP => {}
            JIS_RESET_ZERO => {
                out.store_state(c, 0);
                out.store_wc(c, 0);
                return Ok(i);
            }
            JIS_INVALID => return Ok(minus1),
            _ => return Err(stuck(c, "_mbtowc_r: unknown JIS action arm")),
        }
        i += 1;
        if i >= n {
            return Ok(minus1);
        }
    }
}

// --- Small leaves. -----------------------------------------------------------------------------

/// `struct lconv *_localeconv_r(struct _reent *r)` (0x41ec08): the built-in C locale.
pub fn localeconv_r() -> u32 {
    C_LOCALE
}

/// `int _fstat(int fd, struct stat *st)` (0x424558): the stub: zero the size field, mark `st` a
/// character device (0x2000), return 0.
pub fn fstat(c: &mut Cpu, st: u32) -> u32 {
    c.sd(st + 0x48, 0);
    sw(c, st + 0x4, 0x2000);
    0
}

/// `int _kill(int pid, int sig)` (0x424578): pid 1 exits the process; any other pid reports
/// success.
pub fn kill(c: &mut Cpu, pid: u32, sig: u32) -> R<u32> {
    if pid == 1 {
        crate::kernel::call_exit_kernel_a(c, sig)?;
    }
    Ok(0)
}

// --- The reentrant syscall wrappers. -----------------------------------------------------------

/// The shared body of the `_r` wrappers: clear the reent errno, call the syscall stub with the
/// arguments after the reent, and on -1 copy a nonzero errno into `*reent`.
fn reentrant_io(c: &mut Cpu, reent: u32, stub: u32, args: &[u32]) -> R<u32> {
    sw(c, REENT_ERRNO, 0);
    let v = gcall(c, stub, args)?;
    if v == u32::MAX {
        let errno = lw(c, REENT_ERRNO);
        if errno != 0 {
            sw(c, reent, errno);
        }
    }
    Ok(v)
}

/// `int _close_r(struct _reent *r, int fd)` (0x41fb98).
pub fn close_r(c: &mut Cpu, reent: u32, fd: u32) -> R<u32> {
    reentrant_io(c, reent, STUB_CLOSE, &[fd])
}

/// `int _fstat_r(struct _reent *r, int fd, struct stat *st)` (0x41fbf0).
pub fn fstat_r(c: &mut Cpu, reent: u32, fd: u32, st: u32) -> R<u32> {
    reentrant_io(c, reent, STUB_FSTAT, &[fd, st])
}

/// `int _lseek_r(struct _reent *r, int fd, int off, int whence)` (0x41fc50).
pub fn lseek_r(c: &mut Cpu, reent: u32, fd: u32, off: u32, whence: u32) -> R<u32> {
    reentrant_io(c, reent, STUB_LSEEK, &[fd, off, whence])
}

/// `int _open_r(struct _reent *r, const char *path, int flags, int mode)` (0x41fcb0).
pub fn open_r(c: &mut Cpu, reent: u32, path: u32, flags: u32, mode: u32) -> R<u32> {
    reentrant_io(c, reent, STUB_OPEN, &[path, flags, mode])
}

/// `int _read_r(struct _reent *r, int fd, void *buf, int n)` (0x41fd10).
pub fn read_r(c: &mut Cpu, reent: u32, fd: u32, buf: u32, n: u32) -> R<u32> {
    reentrant_io(c, reent, STUB_READ, &[fd, buf, n])
}

/// `int _write_r(struct _reent *r, int fd, const void *buf, int n)` (0x41fdd0).
pub fn write_r(c: &mut Cpu, reent: u32, fd: u32, buf: u32, n: u32) -> R<u32> {
    reentrant_io(c, reent, STUB_WRITE, &[fd, buf, n])
}

// --- fopen / fwalk / printf. -------------------------------------------------------------------

/// `FILE *_fopen_r(struct _reent *reent, const char *file, const char *mode)` (0x416eb0):
/// resolve the mode with `__sflags`, take a free `FILE` from `__sfp`, open it with `_open_r`
/// (0 back on failure, after marking the `FILE` free again) and seek to the end for append.
pub fn fopen_r(c: &mut Cpu, reent: u32, file: u32, mode: u32) -> R<u32> {
    lend(c, 0x10, |c, oflags| {
        let sflags = call_sflags(c, reent, mode, oflags)?;
        if sflags == 0 {
            return Ok(0);
        }
        let fp = call_sfp(c, reent)?;
        if fp == 0 {
            return Ok(0);
        }
        let open_flags = lw(c, oflags);
        let data = lw(c, fp + FP_DATA);
        let fd = call_open_r(c, data, file, open_flags, 0x1b6)?;
        if (fd as i32) < 0 {
            sh(c, fp + FP_FLAGS, 0);
            return Ok(0);
        }
        sh(c, fp + FP_FILE, fd);
        sw(c, fp + FP_READ, 0x0041_7948);
        sw(c, fp + FP_WRITE, 0x0041_79b0);
        sw(c, fp + FP_SEEK, 0x0041_7a30);
        sw(c, fp + FP_CLOSE, 0x0041_7a98);
        sh(c, fp + FP_FLAGS, sflags);
        sw(c, fp + FP_COOKIE, fp);
        if sflags & SAPP != 0 {
            call_fseek(c, fp, 0, 2)?;
        }
        Ok(fp)
    })
}

/// `int _fwalk(struct _reent *reent, int (*fn)(FILE *))` (0x417418): call `fn` on every open
/// `FILE` (nonzero flags) of the glue list, OR-ing the results.
pub fn fwalk(c: &mut Cpu, reent: u32, f: u32) -> R<u32> {
    let mut sum = 0u32;
    let mut glue = reent.wrapping_add(REENT_GLUE);
    if glue == 0 {
        return Ok(0);
    }
    let mut count = lw(c, glue + 4) as i32;
    loop {
        let mut fp = lw(c, glue + 8);
        for _ in 0..count.max(0) {
            if lh(c, fp + FP_FLAGS) != 0 {
                sum |= gcall(c, f, [fp])?;
            }
            fp = fp.wrapping_add(FILE_SIZE);
        }
        glue = lw(c, glue);
        if glue == 0 {
            break;
        }
        count = lw(c, glue + 4) as i32;
    }
    Ok(sum)
}

/// `int _printf_r(struct _reent *reent, const char *fmt, ...)` (0x417578): spill the register
/// varargs (`a2`, `a3`, `t0`..`t3` as 8-byte slots, `f12`, `f14`, `f16`, `f18` in the four words
/// before them) into a guest va_list and call `_vfprintf_r` on the reent's stdout.
pub fn printf_r(c: &mut Cpu, reent: u32, fmt: u32, va: [u64; 6], fregs: [u32; 4]) -> R<u32> {
    lend(c, 0x40, |c, spill| {
        // The old frame's size and offsets: the va list runs on into the caller's stack
        // arguments at the old `sp`.
        for (i, v) in va.iter().enumerate() {
            c.sd(spill + 0x10 + 8 * i as u32, *v);
        }
        for (i, f) in fregs.iter().enumerate() {
            sw(c, spill + 4 * i as u32, *f);
        }
        let out = lw(c, reent + REENT_STDOUT);
        call_vfprintf_r(c, out, fmt, spill + 0x10)
    })
}

// --- vfprintf's float/integer dispatch. --------------------------------------------------------

/// Whether `fmt` has a conversion that needs the float formatter (the specifier table sends
/// 'E', 'G', 'e', 'f', 'g' to `ARM_FLOAT`): the format is scanned once, flags/width/precision
/// (bytes below 'A', signed) are skipped after each '%'.
fn needs_float(c: &mut Cpu, fmt: u32) -> R<bool> {
    if c.lb(fmt) as u8 == 0 {
        return Ok(false);
    }
    let mut cur = fmt;
    loop {
        if c.lb(cur) as u8 != b'%' {
            cur = cur.wrapping_add(1);
        } else {
            let next = c.lb(cur.wrapping_add(1)) as u8;
            cur = cur.wrapping_add(1);
            if next != 0 {
                let spec = loop {
                    if (c.lb(cur) as u8 as i8) < 65 && c.lb(cur.wrapping_add(1)) as u8 != 0 {
                        cur = cur.wrapping_add(1);
                        continue;
                    }
                    break lbu(c, cur);
                };
                let idx = spec.wrapping_sub(FLOAT_SPEC_FIRST) as u8 as i8 as i32;
                if (0..FLOAT_SPEC_COUNT).contains(&idx) {
                    match lw(c, FLOAT_SPEC_TABLE + idx as u32 * 4) {
                        ARM_FLOAT => return Ok(true),
                        ARM_CONTINUE => {}
                        _ => return Err(stuck(c, "vfprintf: unknown specifier arm")),
                    }
                }
                cur = cur.wrapping_add(1);
            }
        }
        if c.lb(cur) as u8 == 0 {
            return Ok(false);
        }
    }
}

/// `int vfprintf(FILE *fp, const char *fmt, va_list ap)` (0x41b658): `_vfprintf_r` when a float
/// conversion is present, else `_vfiprintf_r`, on the stream's reent.
pub fn vfprintf_dispatch(c: &mut Cpu, fp: u32, fmt: u32, ap: u32) -> R<u32> {
    let float = needs_float(c, fmt)?;
    let reent = lw(c, fp + FP_DATA);
    let target = if float { VFPRINTF_R } else { VFIPRINTF_R };
    gcall(c, target, [reent, fp, fmt, ap])
}

// --- The integer printf core. ------------------------------------------------------------------

/// Write `n` bytes at `src` to the stream (the old body inlined `__sfvwrite` at every site).
/// A string stream (`SSTR`) copies into its buffer: when `n` is below the room, `inline`
/// copies the bytes in place (the sign, the prefix, a 16-byte pad chunk), else `memcpy`; when
/// `n` reaches the room the room's worth is copied (the rest is dropped) and the room is 0.
/// Any other stream hands the bytes to `vfiprintf_BufferedWrite`, with fd 1 when the flag and
/// fd words are both 0.
fn emit(c: &mut Cpu, fp: u32, src: u32, n: u32, inline: bool) -> R<()> {
    if lhu(c, fp + FP_FLAGS) & SSTR != 0 {
        let room = lw(c, fp + FP_W);
        let ptr = lw(c, fp + FP_P);
        if (n as i32) < (room as i32) {
            if inline {
                for i in 0..n {
                    let b = lbu(c, src.wrapping_add(i));
                    sb(c, ptr.wrapping_add(i), b);
                }
            } else {
                ssx3_game_lib::memory::call_memcpy_a(c, ptr, src, n)?;
            }
            let p = lw(c, fp + FP_P);
            let w = lw(c, fp + FP_W);
            sw(c, fp + FP_P, p.wrapping_add(n));
            sw(c, fp + FP_W, w.wrapping_sub(n));
        } else {
            ssx3_game_lib::memory::call_memcpy_a(c, ptr, src, room)?;
            let p = lw(c, fp + FP_P);
            let w = lw(c, fp + FP_W);
            sw(c, fp + FP_W, 0);
            sw(c, fp + FP_P, p.wrapping_add(w));
        }
    } else {
        if lw(c, fp + FP_FLAGS) == 0 {
            sh(c, fp + FP_FILE, 1);
        }
        let fd = lh(c, fp + FP_FILE);
        call_vfiprintf_buffered_write(c, fd, src, n, 0)?;
    }
    Ok(())
}

/// `count` (> 0) bytes of padding from the 16-byte string at `src` (spaces or zeros): chunks of
/// 16 while more than 16 remain, then the rest.
fn pad(c: &mut Cpu, fp: u32, src: u32, count: i32) -> R<()> {
    let mut left = count;
    if left >= 17 {
        loop {
            emit(c, fp, src, 16, true)?;
            left -= 16;
            if left < 17 {
                break;
            }
        }
    }
    emit(c, fp, src, left as u32, false)
}

/// The end of the format: a stream that is not a string stream is flushed.
fn finish(c: &mut Cpu, fp: u32, written: u32) -> R<u32> {
    if lhu(c, fp + FP_FLAGS) & SSTR == 0 {
        let fd = lh(c, fp + FP_FILE);
        call_vfiprintf_buffered_write(c, fd, 0, 0, 1)?;
    }
    Ok(written)
}

/// What one conversion left to lay out.
enum Spec {
    /// A character string or one character at the address, its length in the `LEN` slot.
    Text(u32),
    /// A number: its value and the digit class (0 octal, 1 decimal, 2 hex); `clear_sign` for
    /// the unsigned conversions.
    Number {
        value: u64,
        class: u32,
        clear_sign: bool,
    },
    /// `%n`: nothing to print.
    Nothing,
    /// The format ended after a `%`.
    End,
}

/// Fetch an argument for an integer conversion as the flags ask: 8 bytes for `ll`/`l`, 16 bits
/// for `h`, else 32 bits; `signed` sign- or zero-extends the narrower ones.
fn fetch(c: &mut Cpu, ap: &mut u32, flags: u32, signed: bool) -> u64 {
    let at = *ap;
    *ap = ap.wrapping_add(8);
    if flags & (LONGLONG | LONGINT) != 0 {
        c.ld(at)
    } else if flags & SHORTINT != 0 {
        if signed { c.lh(at) } else { c.lhu(at) }
    } else if signed {
        c.lw(at)
    } else {
        c.lw(at) as u32 as u64
    }
}

/// `int _vfiprintf_r(struct _reent *r, FILE *fp, const char *fmt, va_list ap)` (0x41ca70): the
/// integer-only printf of this build. Returns the number of characters produced (a count that
/// keeps growing when a string stream is full).
pub fn vfiprintf_r(c: &mut Cpu, fp: u32, fmt: u32, ap: u32) -> R<u32> {
    lend(c, FRAME, |c, base| vfiprintf_body(c, base, fp, fmt, ap))
}

fn vfiprintf_body(c: &mut Cpu, base: u32, fp: u32, mut fmt: u32, mut ap: u32) -> R<u32> {
    let mut written = 0u32;
    sw(c, base + MBSTATE, 0);
    sw(c, base + LEN, 0);
    'format: loop {
        // The literal run up to the next '%' (or the end), one multibyte character at a time.
        let run_start = fmt;
        let n = loop {
            let reent = lw(c, REENT_PTR);
            let mb_len = lw(c, MB_LEN);
            c.g[T0][0] = sx(base + MBSTATE);
            let n = gcall(c, MBTOWC_R, [reent, base + WC, fmt, mb_len])? as i32;
            let wc = lhu(c, base + WC);
            if n <= 0 {
                break n;
            }
            fmt = fmt.wrapping_add(n as u32);
            if wc == 0x25 {
                fmt = fmt.wrapping_sub(1);
                break n;
            }
        };
        let run = fmt.wrapping_sub(run_start);
        if run != 0 {
            emit(c, fp, run_start, run, false)?;
            written = written.wrapping_add(run);
        }
        if n <= 0 {
            return finish(c, fp, written);
        }
        // A conversion follows. A string stream with no room left stops here.
        if (lw(c, fp + FP_W) as i32) <= 0 && lhu(c, fp + FP_FLAGS) & SSTR != 0 {
            return Ok(written);
        }
        sb(c, base + SIGN, 0);
        fmt = fmt.wrapping_add(1);

        let mut flags = 0u32;
        let mut width = 0i32;
        let mut prec = -1i32;
        let mut prec_slot = 0i32;
        let mut hexbase = HEX_LOWER;
        let mut ch = 0i32;
        let mut reread = true;
        let spec = loop {
            if reread {
                ch = c.lb(fmt) as u8 as i8 as i32;
                fmt = fmt.wrapping_add(1);
            }
            reread = true;
            let idx = ch - 0x20;
            let arm = if (0..SPEC_COUNT).contains(&idx) {
                lw(c, SPEC_TABLE + idx as u32 * 4)
            } else {
                A_DEFAULT
            };
            match arm {
                A_SPACE => {
                    if c.lb(base + SIGN) as u8 == 0 {
                        sb(c, base + SIGN, 0x20);
                    }
                }
                A_HASH => flags |= ALT,
                A_QUOTE => flags |= GROUP,
                A_STAR => {
                    let v = lw(c, ap) as i32;
                    ap = ap.wrapping_add(8);
                    width = v;
                    if v < 0 {
                        width = v.wrapping_neg();
                        flags |= LEFT;
                    }
                }
                A_MINUS => flags |= LEFT,
                A_PLUS => sb(c, base + SIGN, 0x2b),
                A_DOT => {
                    ch = c.lb(fmt) as u8 as i8 as i32;
                    fmt = fmt.wrapping_add(1);
                    if ch == 0x2a {
                        let v = lw(c, ap) as i32;
                        ap = ap.wrapping_add(8);
                        prec = if v > -2 { v } else { -1 };
                    } else {
                        let mut v = 0i32;
                        if (0..10).contains(&(ch - 0x30)) {
                            loop {
                                v = v.wrapping_mul(10).wrapping_add(ch - 0x30);
                                ch = c.lb(fmt) as u8 as i8 as i32;
                                fmt = fmt.wrapping_add(1);
                                if !(0..10).contains(&(ch - 0x30)) {
                                    break;
                                }
                            }
                        }
                        prec = if v > -2 { v } else { -1 };
                        reread = false;
                    }
                }
                A_ZERO => flags |= ZEROPAD,
                A_DIGIT => {
                    let mut v = 0i32;
                    loop {
                        v = v.wrapping_mul(10).wrapping_add(ch - 0x30);
                        ch = c.lb(fmt) as u8 as i8 as i32;
                        fmt = fmt.wrapping_add(1);
                        if !(0..10).contains(&(ch - 0x30)) {
                            break;
                        }
                    }
                    width = v;
                    reread = false;
                }
                A_SHORT => flags |= SHORTINT,
                A_LONG => {
                    if c.lb(fmt) as u8 != b'l' {
                        flags |= LONGINT;
                    } else {
                        fmt = fmt.wrapping_add(1);
                        flags |= LONGLONG;
                    }
                }
                A_QUAD => flags |= LONGLONG,
                A_CHAR => {
                    let v = lbu(c, ap);
                    ap = ap.wrapping_add(8);
                    sb(c, base, v);
                    sw(c, base + LEN, 1);
                    sb(c, base + SIGN, 0);
                    break Spec::Text(base);
                }
                A_BIG_D | A_D => {
                    if arm == A_BIG_D {
                        flags |= LONGINT;
                    }
                    let mut value = fetch(c, &mut ap, flags, true);
                    if (value as i64) < 0 {
                        sb(c, base + SIGN, 0x2d);
                        value = 0u64.wrapping_sub(value);
                    }
                    break Spec::Number {
                        value,
                        class: 1,
                        clear_sign: false,
                    };
                }
                A_N => {
                    let target = lw(c, ap);
                    ap = ap.wrapping_add(8);
                    if flags & (LONGLONG | LONGINT) != 0 {
                        c.sd(target, written as i32 as i64 as u64);
                    } else if flags & SHORTINT != 0 {
                        sh(c, target, written);
                    } else {
                        sw(c, target, written);
                    }
                    break Spec::Nothing;
                }
                A_BIG_O | A_O => {
                    if arm == A_BIG_O {
                        flags |= LONGINT;
                    }
                    let value = fetch(c, &mut ap, flags, false);
                    break Spec::Number {
                        value,
                        class: 0,
                        clear_sign: true,
                    };
                }
                A_P => {
                    let value = c.lw(ap);
                    ap = ap.wrapping_add(8);
                    hexbase = HEX_LOWER;
                    flags |= HASHX;
                    ch = 0x78;
                    break Spec::Number {
                        value,
                        class: 2,
                        clear_sign: true,
                    };
                }
                A_S => {
                    let mut s4 = lw(c, ap);
                    ap = ap.wrapping_add(8);
                    if s4 == 0 {
                        s4 = NULL_STR;
                    }
                    let len = if prec < 0 {
                        ssx3_game_lib::memory::call_strlen_a(c, s4)?
                    } else {
                        let found = crate::string::call_memchr(c, s4, 0, prec as u32)?;
                        if found == 0 {
                            prec as u32
                        } else {
                            let l = found.wrapping_sub(s4);
                            if prec < l as i32 { prec as u32 } else { l }
                        }
                    };
                    sw(c, base + LEN, len);
                    sb(c, base + SIGN, 0);
                    break Spec::Text(s4);
                }
                A_BIG_U | A_U => {
                    if arm == A_BIG_U {
                        flags |= LONGINT;
                    }
                    let value = fetch(c, &mut ap, flags, false);
                    break Spec::Number {
                        value,
                        class: 1,
                        clear_sign: true,
                    };
                }
                A_BIG_X | A_X => {
                    hexbase = if arm == A_BIG_X { HEX_UPPER } else { HEX_LOWER };
                    let value = fetch(c, &mut ap, flags, false);
                    if flags & ALT != 0 && value != 0 {
                        flags |= HASHX;
                    }
                    break Spec::Number {
                        value,
                        class: 2,
                        clear_sign: true,
                    };
                }
                A_DEFAULT => {
                    if ch == 0 {
                        break Spec::End;
                    }
                    sb(c, base, ch as u32);
                    sw(c, base + LEN, 1);
                    sb(c, base + SIGN, 0);
                    break Spec::Text(base);
                }
                _ => return Err(stuck(c, "_vfiprintf_r: unknown specifier arm")),
            }
        };

        let s4 = match spec {
            Spec::Nothing => continue 'format,
            Spec::End => return finish(c, fp, written),
            Spec::Text(s4) => s4,
            Spec::Number {
                mut value,
                class,
                clear_sign,
            } => {
                if clear_sign {
                    sb(c, base + SIGN, 0);
                }
                prec_slot = prec;
                if prec >= 0 {
                    flags &= !ZEROPAD;
                }
                let mut s4 = base + NUMBUF;
                // A zero value with an explicit zero precision prints no digits.
                if !(value == 0 && prec == 0) {
                    match class {
                        1 => loop {
                            s4 -= 1;
                            sb(c, s4, (value % 10) as u32 + 0x30);
                            value /= 10;
                            if value == 0 {
                                break;
                            }
                        },
                        0 => {
                            let mut last;
                            loop {
                                last = (value & 7) as u32 + 0x30;
                                s4 -= 1;
                                sb(c, s4, last);
                                value >>= 3;
                                if value == 0 {
                                    break;
                                }
                            }
                            // '#': a leading zero unless the first digit already is one.
                            if flags & ALT != 0 && last != 0x30 {
                                s4 -= 1;
                                sb(c, s4, 0x30);
                            }
                        }
                        _ => loop {
                            s4 -= 1;
                            let digit = lbu(c, hexbase + (value & 0xf) as u32);
                            sb(c, s4, digit);
                            value >>= 4;
                            if value == 0 {
                                break;
                            }
                        },
                    }
                }
                if class == 1 && flags & GROUP != 0 {
                    // The helper rewrites the digits with separators and sets the length slot.
                    call_insert_thousands_sep(c, base, s4, base + NUMBUF, base + LEN)?
                } else {
                    sw(c, base + LEN, (base + NUMBUF).wrapping_sub(s4));
                    s4
                }
            }
        };

        // Lay the conversion out: sign, prefix, padding, precision zeros, digits, left padding.
        let len = lw(c, base + LEN) as i32;
        let mut field = if len < prec_slot { prec_slot } else { len };
        if c.lb(base + SIGN) as u8 != 0 {
            field += 1;
        } else {
            field += (flags & HASHX) as i32;
        }
        let pad_mode = flags & (ZEROPAD | LEFT);
        if pad_mode == 0 {
            let n = width.wrapping_sub(field);
            if n > 0 {
                pad(c, fp, SPACES, n)?;
            }
        }
        if c.lb(base + SIGN) as u8 != 0 {
            emit(c, fp, base + SIGN, 1, true)?;
        } else if flags & HASHX != 0 {
            sb(c, base + PREFIXBUF, 0x30);
            sb(c, base + PREFIXBUF + 1, ch as u32);
            emit(c, fp, base + PREFIXBUF, 2, true)?;
        }
        if pad_mode == ZEROPAD {
            let n = width.wrapping_sub(field);
            if n > 0 {
                pad(c, fp, ZEROS, n)?;
            }
        }
        let len = lw(c, base + LEN) as i32;
        let n = prec_slot.wrapping_sub(len);
        if n > 0 {
            pad(c, fp, ZEROS, n)?;
        }
        let len = lw(c, base + LEN);
        emit(c, fp, s4, len, false)?;
        if flags & LEFT != 0 {
            let n = width.wrapping_sub(field);
            if n > 0 {
                pad(c, fp, SPACES, n)?;
            }
        }
        // The count: the field width (a full string stream reports its buffer size instead).
        let advance = (if field < width { width } else { field }) as u32;
        if (lw(c, fp + FP_W) as i32) > 0 || lhu(c, fp + FP_FLAGS) & SSTR == 0 {
            written = written.wrapping_add(advance);
        } else {
            written = lw(c, fp + FP_BF_SIZE);
        }
    }
}

// --- List n4-stdio-2: the rest of the stdio core. -----------------------------------------------

const VFPRINTF_BUFFERED_WRITE: u32 = 0x0041_b550;
const STR_REVERSE: u32 = 0x0041_ae70;
const FFLUSH: u32 = 0x0041_fe30;
const SINIT: u32 = 0x0042_00f0;
const SMAKEBUF: u32 = 0x0041_74b0;
const SREFILL: u32 = 0x0041_7648;
const LFLUSH: u32 = 0x0041_7628;
const SVFSCANF: u32 = 0x0041_7ab8;
const EOFREAD: u32 = 0x0041_78a8;
const SSEEK: u32 = 0x0041_7a30;

// `FILE` fields (newlib `struct __sFILE`) and reent fields not named above.
const FP_R: u32 = 0x4;
const FP_BF_BASE: u32 = 0x10;
const FP_LBFSIZE: u32 = 0x18;
const FP_UB_BASE: u32 = 0x30;
const FP_UP: u32 = 0x38;
const FP_UR: u32 = 0x3c;
const FP_BLKSIZE: u32 = 0x4c;
const REENT_DIDINIT: u32 = 0x38;
const REENT_LOCALE_CAT: u32 = 0x30;

/// The ctype table (`_ctype_ + 1`: indexed by the signed byte): 1 upper, 2 lower, 4 digit, 8 space.
const CTYPE: u32 = 0x0049_9c81;
/// The digit string `vfprintf_IntToStr` indexes ("0123456789abcdef").
const DIGITS: u32 = 0x0045_4cb0;
/// The locale name strings and buffers of `_setlocale_r`.
const LOCALE_C: u32 = 0x0049_a7d0;
const LOCALE_EMPTY: u32 = 0x0049_a7c0;
const LOCALE_A: u32 = 0x0049_a7d8;
const LOCALE_B: u32 = 0x0049_a7e0;
const LOCALE_D: u32 = 0x0049_a7e8;
const LOCALE_CUR: u32 = 0x0045_5148;
const LOCALE_PREV: u32 = 0x0045_5150;

/// The static 128-byte write buffer of one `BufferedWrite` copy: its fill count, its write
/// pointer and its base.
struct BwStatic {
    count: u32,
    ptr: u32,
    base: u32,
}

/// `vfprintf_BufferedWrite` (0x41b550).
const BW_VFPRINTF: BwStatic = BwStatic {
    count: 0x0045_4cd8,
    ptr: 0x0045_4cdc,
    base: 0x0052_ae98,
};
/// `vfiprintf_BufferedWrite` (0x41c938).
const BW_VFIPRINTF: BwStatic = BwStatic {
    count: 0x0045_4ce0,
    ptr: 0x0045_4ce4,
    base: 0x0052_af18,
};

fn lbs(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i8 as i32
}

/// `int sprintf_r(struct _reent *, char *buf, const char *fmt, ...)` (0x4177b0): the string
/// stream's whole output at `buf`, then the NUL, formatted by the native printf engine under the
/// global locale (the old body's `vfprintf` ignores `reent`; `crate::printf`). `va` are the register varargs (`a3`, `t0`..`t3`), the
/// next slots are the caller's stack arguments from `stack_args` (its `sp`). Not reproduced:
/// the stack `FILE` and va_list spill the old body built, `f12`..`f18`.
pub fn sprintf_r(
    c: &mut Cpu,
    _reent: u32,
    buf: u32,
    fmt: u32,
    va: [u64; 5],
    stack_args: u32,
) -> u32 {
    crate::printf::sprintf_entry(c, buf, fmt, &va, stack_args)
}

/// `int vsprintf(char *buf, const char *fmt, va_list ap)` (0x4186c8): as [`sprintf_r`] with the
/// global reent and the caller's va_list.
pub fn vsprintf(c: &mut Cpu, buf: u32, fmt: u32, ap: u32) -> u32 {
    crate::printf::sprintf_entry(c, buf, fmt, &[], ap)
}

/// `int vsnprintf(char *buf, size_t n, const char *fmt, va_list ap)` (0x418720): room `n`; the
/// bytes that fit, the NUL where the stream ended (`buf + n` when cut), the old stream's count
/// of a cut format, and -1 when that count exceeds `n` (see `crate::printf::vsnprintf_entry`).
pub fn vsnprintf(c: &mut Cpu, buf: u32, n: u32, fmt: u32, ap: u32) -> u32 {
    crate::printf::vsnprintf_entry(c, buf, n, fmt, ap)
}

/// `int printf(const char *fmt, ...)` (0x4175c8): the global reent's stdout is wired to the reent
/// and `vfprintf` formats into it. `va` are `a1`, `a2`, `a3`, `t0`..`t3` (the old body's
/// 8-byte slots from `sp+0x58`), `fregs` `f12`..`f18` in the four words before them.
pub fn printf(c: &mut Cpu, fmt: u32, va: [u64; 7], fregs: [u32; 4]) -> R<u32> {
    lend(c, 0x90, |c, f| {
        // The old frame's size and offsets: the va list runs on into the caller's stack
        // arguments at the old `sp`.
        for (i, v) in va.iter().enumerate() {
            c.sd(f + 0x58 + 8 * i as u32, *v);
        }
        for (i, v) in fregs.iter().enumerate() {
            sw(c, f + 0x48 + 4 * i as u32, *v);
        }
        let reent = lw(c, REENT_PTR);
        let out = lw(c, reent + REENT_STDOUT);
        sw(c, out + FP_DATA, reent);
        let out = lw(c, reent + REENT_STDOUT);
        call_vfprintf_dispatch(c, out, fmt, f + 0x58)
    })
}

/// `int sscanf(const char *str, const char *fmt, ...)` (0x4178b0): a stack `FILE` (`__SRD`) over
/// `str` (read function `eofread`, length measured by `strlen`) handed to `__svfscanf`. `va`
/// are `a2`, `a3`, `t0`..`t3`, `fregs` `f12`..`f18`.
pub fn sscanf(c: &mut Cpu, s: u32, fmt: u32, va: [u64; 6], fregs: [u32; 4]) -> R<u32> {
    lend(c, 0xf0, |c, f| {
        // The old frame's size and offsets: the va list runs on into the caller's stack
        // arguments at the old `sp`.
        for (i, v) in va.iter().enumerate() {
            c.sd(f + 0xc0 + 8 * i as u32, *v);
        }
        for (i, v) in fregs.iter().enumerate() {
            sw(c, f + 0xb0 + 4 * i as u32, *v);
        }
        sh(c, f + FP_FLAGS, 0x4);
        sw(c, f + FP_P, s);
        sw(c, f + FP_BF_BASE, s);
        let len = ssx3_game_lib::memory::call_strlen_a(c, s)?;
        let reent = lw(c, REENT_PTR);
        sw(c, f + FP_BF_SIZE, len);
        sw(c, f + FP_DATA, reent);
        sw(c, f + FP_READ, EOFREAD);
        sw(c, f + FP_R, len);
        sw(c, f + FP_UB_BASE, 0);
        sw(c, f + 0x44, 0);
        gcall(c, SVFSCANF, [f, fmt, f + 0xc0])
    })
}

/// `int vfiprintf(FILE *fp, const char *fmt, va_list ap)` (0x41ca40): `_vfiprintf_r` with the
/// reent stored in the `FILE`.
pub fn vfiprintf(c: &mut Cpu, fp: u32, fmt: u32, ap: u32) -> R<u32> {
    let _reent = lw(c, fp + FP_DATA);
    call_vfiprintf_r(c, fp, fmt, ap)
}

/// `int lflush(FILE *fp)` (0x417628): `fflush`.
pub fn lflush(c: &mut Cpu, fp: u32) -> R<u32> {
    call_fflush(c, fp)
}

/// `int vfprintf_FlushFile(FILE *fp)` (0x41b528): `BufferedWrite(fp->_file, 0, 0, 2)`.
pub fn vfprintf_flush_file(c: &mut Cpu, fp: u32) -> R<u32> {
    let fd = lh(c, fp + FP_FILE);
    call_vfprintf_buffered_write(c, fd, 0, 0, 2)
}

/// `BufferedWrite(fd, buf, len, mode)` over one static 128-byte buffer: mode 1 writes the
/// buffered bytes through `_write` and returns its result; otherwise `len` bytes are appended,
/// flushing through `_write` whenever the buffer fills (a flush that wrote nothing returns 0);
/// returns `len`.
fn buffered_write(c: &mut Cpu, st: &BwStatic, fd: u32, buf: u32, len: u32, mode: u32) -> R<u32> {
    if mode == 1 {
        let n = lw(c, st.count);
        let r = call_sys_write(c, fd, st.base, n)?;
        sw(c, st.count, 0);
        sw(c, st.ptr, st.base);
        return Ok(r);
    }
    if len == 0 {
        return Ok(0);
    }
    let mut i = 0u32;
    loop {
        let p = lw(c, st.ptr);
        let b = lbu(c, buf.wrapping_add(i));
        sb(c, p, b);
        let n = lw(c, st.count).wrapping_add(1);
        let p = lw(c, st.ptr).wrapping_add(1);
        sw(c, st.count, n);
        sw(c, st.ptr, p);
        if (n as i32) >= 128 {
            let r = call_sys_write(c, fd, st.base, n)?;
            sw(c, st.ptr, st.base);
            sw(c, st.count, 0);
            if r == 0 {
                return Ok(0);
            }
        }
        i = i.wrapping_add(1);
        if (i as u64) >= (len as i32 as i64 as u64) {
            return Ok(i);
        }
    }
}

/// `int vfprintf_BufferedWrite(int fd, const char *buf, size_t len, int mode)` (0x41b550).
pub fn vfprintf_buffered_write(c: &mut Cpu, fd: u32, buf: u32, len: u32, mode: u32) -> R<u32> {
    buffered_write(c, &BW_VFPRINTF, fd, buf, len, mode)
}

/// `int vfiprintf_BufferedWrite(int fd, const char *buf, size_t len, int mode)` (0x41c938).
pub fn vfiprintf_buffered_write(c: &mut Cpu, fd: u32, buf: u32, len: u32, mode: u32) -> R<u32> {
    buffered_write(c, &BW_VFIPRINTF, fd, buf, len, mode)
}

/// `char *vfprintf_StrReverse(char *s)` (0x41ae70): reverse the NUL-terminated string in place;
/// returns `s`.
pub fn vfprintf_str_reverse(c: &mut Cpu, s: u32) -> u32 {
    let mut len = 0u32;
    while c.lb(s.wrapping_add(len)) as u8 != 0 {
        len += 1;
    }
    let (mut lo, mut hi) = (0u32, len);
    while lo + 1 < hi {
        hi -= 1;
        let a = lbu(c, s.wrapping_add(lo));
        let b = lbu(c, s.wrapping_add(hi));
        sb(c, s.wrapping_add(lo), b);
        sb(c, s.wrapping_add(hi), a);
        lo += 1;
    }
    s
}

/// `char *vfprintf_IntToStr(unsigned value, char *buf, int base)` (0x41aee8): the digits of
/// `value` in `base` (a value with the sign bit set is negated first when the base is 10, and
/// gains a trailing `-` in any base), reversed by `StrReverse`; returns `buf`.
pub fn vfprintf_int_to_str(c: &mut Cpu, value: u32, buf: u32, base: u32) -> R<u32> {
    if base == 0 {
        return Err(stuck(c, "vfprintf_IntToStr: base 0"));
    }
    let negative = value >> 31 != 0;
    let mut v = if negative && base == 10 {
        0u32.wrapping_sub(value)
    } else {
        value
    };
    let mut n = 0u32;
    loop {
        let digit = lbu(c, DIGITS.wrapping_add(v % base));
        sb(c, buf.wrapping_add(n), digit);
        n += 1;
        v /= base;
        if v == 0 {
            break;
        }
    }
    if negative {
        sb(c, buf.wrapping_add(n), b'-' as u32);
        n += 1;
    }
    sb(c, buf.wrapping_add(n), 0);
    call_str_reverse(c, buf)
}

/// `char *vfprintf_InsertThousandsSep(char *dst, const char *start, const char *end, int *added)`
/// (0x41c788): copy the decimal string `start..end` (`end` is the byte the scan stops after: the
/// terminator) to `dst` with a `,` after every three digits left of the point; `*added` gets the
/// byte count. An exponent ('e'/'E') returns `start` untouched; a null argument returns 0.
pub fn vfprintf_insert_thousands_sep(
    c: &mut Cpu,
    dst: u32,
    start: u32,
    end: u32,
    added: u32,
) -> R<u32> {
    if dst == 0 || start == 0 || end == 0 {
        return Ok(0);
    }
    if end < start {
        return Err(stuck(c, "InsertThousandsSep: end before start"));
    }
    let n = end - start;
    // The digits are built in guest memory lent to `memcpy` (`n + 10` bytes at most).
    let alloc = n.wrapping_add(0x19) >> 4 << 4;
    lend(c, alloc, |c, buf| {
        // The scan: 0 plain digits, 1 a '.' seen, 2 an exponent; `point` is the '.' (or `end`).
        let mut state = 0u32;
        let mut point = end;
        let mut p = start;
        let mut ch = lbs(c, p);
        loop {
            let mut step = 0;
            let mut had = 0;
            if ch == 0x45 {
                state = 2;
                step = 1;
            } else if ch < 70 {
                had = state;
                if ch == 0x2e {
                    step = 2;
                } else {
                    p += 1;
                }
            } else if ch == 0x65 {
                state = 2;
                step = 1;
            } else {
                p += 1;
            }
            if step == 2 {
                point = p;
                if had == 0 {
                    state = 1;
                }
            }
            if step != 0 {
                p += 1;
            }
            if end < p || state == 2 {
                break;
            }
            ch = lbs(c, p);
        }
        if state == 2 {
            return Ok(start);
        }
        // Right to left into the scratch buffer, a comma after each group of three digits
        // left of the point.
        let mut room = n + 10;
        let mut at = buf + room - 1;
        let mut digits = 0u32;
        let mut p = end;
        if start < p {
            let mut b = lbu(c, p);
            loop {
                let integer = p <= point;
                sb(c, at, b);
                at -= 1;
                if integer {
                    if digits.is_multiple_of(3) {
                        let first = digits == 0;
                        digits += 1;
                        if !first {
                            sb(c, at, b',' as u32);
                            room += 1;
                            at -= 1;
                        }
                    } else {
                        digits += 1;
                    }
                }
                p -= 1;
                if start >= p {
                    break;
                }
                b = lbu(c, p);
            }
        }
        let b = lbu(c, p);
        room -= 10;
        sb(c, at, b);
        ssx3_game_lib::memory::call_memcpy_a(c, dst, at, room)?;
        sw(c, added, room);
        Ok(dst)
    })
}

/// The shared scan of `_strtoul_r`/`_strtol_r`: white space (ctype class 8), a sign, the `0x`
/// prefix and the default base, then digits accumulated in 64 bits with the overflow test
/// against `limit / base` and `limit % base` (`limit` is `ULONG_MAX`, or `LONG_MAX`/`LONG_MIN`
/// by the sign). Overflow goes on consuming digits.
struct Strto {
    negative: bool,
    value: u64,
    /// 0: no digit, 1: digits, -1: overflowed.
    state: i32,
    /// The byte after the last one consumed (or where the digits would start).
    end: u32,
}

fn strto_scan(c: &mut Cpu, s: u32, base: u32, signed: bool) -> Strto {
    let ctype = |c: &mut Cpu, ch: i32| lbu(c, CTYPE.wrapping_add(ch as u32));
    let mut p = s;
    let mut ch;
    loop {
        ch = lbs(c, p);
        p = p.wrapping_add(1);
        if ctype(c, ch) & 8 == 0 {
            break;
        }
    }
    let mut negative = false;
    if ch == 0x2d {
        ch = lbs(c, p);
        negative = true;
        p = p.wrapping_add(1);
    } else if ch == 0x2b {
        ch = lbs(c, p);
        p = p.wrapping_add(1);
    }
    let mut base = base as i32 as i64;
    if (base == 0 || base == 16) && ch == 0x30 {
        let next = lbs(c, p);
        if next == 0x78 || next == 0x58 {
            ch = lbs(c, p.wrapping_add(1));
            base = 16;
            p = p.wrapping_add(2);
        }
    }
    if base == 0 {
        base = if ch == 0x30 { 8 } else { 10 };
    }
    let limit: u64 = if !signed {
        u64::MAX
    } else if negative {
        1 << 63
    } else {
        i64::MAX as u64
    };
    let b = base as u64;
    let cutoff = limit / b;
    let cutlim = (limit % b) as u32 as i32 as i64;
    let mut value = 0u64;
    let mut state = 0i32;
    loop {
        let class = ctype(c, ch);
        let digit: i64 = if class & 4 != 0 {
            ch.wrapping_sub(0x30) as i64
        } else {
            if class & 3 == 0 {
                break;
            }
            if class & 1 != 0 {
                ch.wrapping_sub(0x37) as i64
            } else {
                ch.wrapping_sub(0x57) as i64
            }
        };
        if digit >= base {
            break;
        }
        if state < 0 || value > cutoff {
            state = -1;
        } else if value == cutoff && cutlim < digit {
            state = -1;
        } else {
            state = 1;
            value = (digit as u64).wrapping_add(value.wrapping_mul(b));
        }
        ch = lbs(c, p);
        p = p.wrapping_add(1);
    }
    Strto {
        negative,
        value,
        state,
        end: p,
    }
}

/// Store the end pointer (the start when no digit was read) and `ERANGE` as the old bodies did.
fn strto_finish(c: &mut Cpu, reent: u32, s: u32, endp: u32, r: &Strto, overflow_value: u64) -> u64 {
    let value = if r.state >= 0 {
        if r.negative {
            0u64.wrapping_sub(r.value)
        } else {
            r.value
        }
    } else {
        sw(c, reent, 0x22);
        overflow_value
    };
    if endp != 0 {
        let at = if r.state == 0 {
            s
        } else {
            r.end.wrapping_sub(1)
        };
        sw(c, endp, at);
    }
    value
}

/// `unsigned long _strtoul_r(struct _reent *, const char *s, char **end, int base)` (0x41a840).
/// The result is the 64-bit register the old body left (callers use the low word).
pub fn strtoul_r(c: &mut Cpu, reent: u32, s: u32, endp: u32, base: u32) -> u64 {
    let r = strto_scan(c, s, base, false);
    strto_finish(c, reent, s, endp, &r, u64::MAX)
}

/// `long _strtol_r(struct _reent *, const char *s, char **end, int base)` (0x41e7a8).
pub fn strtol_r(c: &mut Cpu, reent: u32, s: u32, endp: u32, base: u32) -> u64 {
    let r = strto_scan(c, s, base, true);
    let clamp = if r.negative {
        i64::MIN as u64
    } else {
        i64::MAX as u64
    };
    strto_finish(c, reent, s, endp, &r, clamp)
}

/// `char *_setlocale_r(struct _reent *, int category, const char *locale)` (0x41ea38): a null
/// `locale` queries (the current name for `LC_CTYPE` (2), "C" otherwise); only the names of
/// the pool are accepted (`LC_CTYPE` takes the set of six comparisons below, other categories
/// "C" and ""). A set stores the name through the reent (and, for `LC_ALL` (0) and `LC_CTYPE`,
/// in the name buffers, with the multibyte length: 8 for the locale at `LOCALE_A`, else 1 for a
/// name shorter than two bytes, else 2) and returns the previous name for `LC_CTYPE`, "C" else.
pub fn setlocale_r(c: &mut Cpu, reent: u32, category: u32, locale: u32) -> R<u32> {
    if locale == 0 {
        return Ok(if category == 2 { LOCALE_CUR } else { LOCALE_C });
    }
    if category != 2 {
        if ssx3_game_libc::mem::call_strcmp(c, locale, LOCALE_C)? != 0
            && ssx3_game_libc::mem::call_strcmp(c, locale, LOCALE_EMPTY)? != 0
        {
            return Ok(0);
        }
        if category != 0 {
            sw(c, reent + REENT_LOCALE, locale);
        } else {
            ssx3_game_libc::mem::call_strcpy(c, LOCALE_PREV, LOCALE_CUR)?;
            ssx3_game_libc::mem::call_strcpy(c, LOCALE_CUR, locale)?;
            sw(c, MB_LEN, 1);
            sw(c, reent + REENT_LOCALE, locale);
        }
    } else {
        let names = [
            LOCALE_C,
            LOCALE_EMPTY,
            LOCALE_C,
            LOCALE_A,
            LOCALE_B,
            LOCALE_D,
        ];
        let mut known = false;
        for name in names {
            if ssx3_game_libc::mem::call_strcmp(c, locale, name)? == 0 {
                known = true;
                break;
            }
        }
        if !known {
            return Ok(0);
        }
        ssx3_game_libc::mem::call_strcpy(c, LOCALE_PREV, LOCALE_CUR)?;
        ssx3_game_libc::mem::call_strcpy(c, LOCALE_CUR, locale)?;
        let mb = if ssx3_game_libc::mem::call_strcmp(c, locale, LOCALE_A)? == 0 {
            8
        } else if ssx3_game_lib::memory::call_strlen_a(c, locale)? < 2 {
            1
        } else {
            2
        };
        sw(c, MB_LEN, mb);
        sw(c, reent + REENT_LOCALE, locale);
    }
    sw(c, reent + REENT_LOCALE_CAT, category);
    Ok(if category == 2 { LOCALE_PREV } else { LOCALE_C })
}

/// `unsigned char *__sccl(char *tab, const unsigned char *fmt)` (0x4185d0): the `%[...]` class
/// of `scanf`: `tab[0..256]` is filled with the negate flag, then each member (a `a-z` range
/// counts, a `-` first or last is literal) gets the opposite; bytes index as signed. `]` ends
/// the class, NUL ends the format. Returns the format position past `]` (at the NUL for an
/// unterminated class).
pub fn sccl(c: &mut Cpu, tab: u32, fmt: u32) -> u32 {
    sccl_with(c, fmt, &mut |c, idx, v| {
        sb(c, tab.wrapping_add(idx as u32), v)
    })
}

/// [`sccl`] with the table as a Rust value (the owned core of `__svfscanf`): the class table of
/// the `%[...]` at `fmt` (entry `b` is 1 when the byte `b` is in the class), and the format
/// position past it. A member is indexed as a signed byte, so a byte of 0x80 or more lands on
/// the entries below the table: those writes (the old body made them on the stack below its
/// table) are dropped, a range that starts there still fills the entries it crosses.
pub fn sccl_value(c: &mut Cpu, fmt: u32) -> ([u8; 256], u32) {
    let mut tab = [0u8; 256];
    let next = sccl_with(c, fmt, &mut |_, idx, v| {
        if let Some(e) = tab.get_mut(idx as u32 as usize) {
            *e = v as u8;
        }
    });
    (tab, next)
}

/// The class scan: `put(c, index, value)` stores a table entry (the index is signed, as the old
/// body computed it), in the order of the old body.
fn sccl_with(c: &mut Cpu, fmt: u32, put: &mut dyn FnMut(&mut Cpu, i32, u32)) -> u32 {
    let mut next = fmt;
    let mut cur = lbs(c, next);
    next = next.wrapping_add(1);
    let mut negate = 0u32;
    if cur == 0x5e {
        cur = lbs(c, next);
        negate = 1;
        next = next.wrapping_add(1);
    }
    for i in 0..256u32 {
        put(c, i as i32, negate);
    }
    if cur == 0 {
        return next.wrapping_sub(1);
    }
    let member = 1 - negate;
    'class: loop {
        loop {
            put(c, cur, member);
            let mut peek = lbs(c, next);
            loop {
                next = next.wrapping_add(1);
                if peek != 0x2d {
                    cur = peek;
                    if peek < 46 {
                        if peek == 0 {
                            return next.wrapping_sub(1);
                        }
                    } else if peek == 0x5d {
                        return next;
                    }
                    break;
                }
                // A '-': a range up to the next byte, unless that ends the class or is below.
                peek = lbs(c, next);
                if peek == 0x5d || peek < cur {
                    cur = 0x2d;
                    continue 'class;
                }
                next = next.wrapping_add(1);
                loop {
                    cur += 1;
                    put(c, cur, member);
                    if cur >= peek {
                        break;
                    }
                }
                peek = lbs(c, next);
            }
        }
    }
}

/// `void __smakebuf(FILE *fp)` (0x4174b0): every stream gets the one-byte buffer at `fp + 0x43`
/// (`__SNBF`); an unbuffered one is left as it is, others also get `__SNPT` (0x800), or
/// `__SOPT` (0x400) with a block size of 0x400 for a regular file with the `__sseek` cookie.
pub fn smakebuf(c: &mut Cpu, fp: u32) -> R<()> {
    let one = fp + 0x43;
    if lhu(c, fp + FP_FLAGS) & 0x2 != 0 {
        sw(c, fp + FP_BF_SIZE, 1);
        sw(c, fp + FP_BF_BASE, one);
        sw(c, fp + FP_P, one);
        return Ok(());
    }
    let mut extra = 0x800;
    let fd = lh(c, fp + FP_FILE) as i32;
    if fd >= 0 {
        let reent = lw(c, fp + FP_DATA);
        let (r, mode, _) = fstat_lent(c, reent, fd as u32)?;
        if (r as i32) >= 0 && mode & 0xf000 == 0x8000 && lw(c, fp + FP_SEEK) == SSEEK {
            sw(c, fp + FP_BLKSIZE, 0x400);
            extra = 0x400;
        }
    }
    let flags = lhu(c, fp + FP_FLAGS);
    sh(c, fp + FP_FLAGS, flags | extra);
    let flags = lhu(c, fp + FP_FLAGS);
    sw(c, fp + FP_BF_BASE, one);
    sw(c, fp + FP_BF_SIZE, 1);
    sh(c, fp + FP_FLAGS, flags | 0x2);
    sw(c, fp + FP_P, one);
    Ok(())
}

/// `int __srefill(FILE *fp)` (0x417648): 0 with the buffer refilled (or the pushed-back bytes
/// restored), -1 at end of file or on an error.
pub fn srefill(c: &mut Cpu, fp: u32) -> R<u32> {
    if lw(c, fp + FP_DATA) == 0 {
        let r = lw(c, REENT_PTR);
        sw(c, fp + FP_DATA, r);
    }
    let reent = lw(c, fp + FP_DATA);
    if lw(c, reent + REENT_DIDINIT) == 0 {
        call_sinit(c, reent)?;
    }
    let flags = lhu(c, fp + FP_FLAGS);
    sw(c, fp + FP_R, 0);
    if flags & 0x20 != 0 {
        return Ok(u32::MAX);
    }

    let base = if flags & 0x4 == 0 {
        if flags & 0x10 == 0 {
            return Ok(u32::MAX);
        }
        if flags & 0x8 != 0 {
            if call_fflush(c, fp)? != 0 {
                return Ok(u32::MAX);
            }
            let f = lhu(c, fp + FP_FLAGS);
            sw(c, fp + FP_W, 0);
            sw(c, fp + FP_LBFSIZE, 0);
            sh(c, fp + FP_FLAGS, f & 0xfff7);
            let f = lhu(c, fp + FP_FLAGS);
            sh(c, fp + FP_FLAGS, f | 0x4);
        } else {
            sh(c, fp + FP_FLAGS, flags | 0x4);
        }
        lw(c, fp + FP_BF_BASE)
    } else if lw(c, fp + FP_UB_BASE) == 0 {
        lw(c, fp + FP_BF_BASE)
    } else {
        let ur = lw(c, fp + FP_UR);
        sw(c, fp + FP_R, ur);
        if ur != 0 {
            let up = lw(c, fp + FP_UP);
            sw(c, fp + FP_P, up);
            return Ok(0);
        }
        lw(c, fp + FP_BF_BASE)
    };
    if base == 0 {
        call_smakebuf(c, fp)?;
    }
    if lhu(c, fp + FP_FLAGS) & 0x3 != 0 {
        let reent = lw(c, fp + FP_DATA);
        call_fwalk(c, reent, LFLUSH)?;
    }
    let buf = lw(c, fp + FP_BF_BASE);
    let read = lw(c, fp + FP_READ);
    let cookie = lw(c, fp + FP_COOKIE);
    let size = lw(c, fp + FP_BF_SIZE);
    sw(c, fp + FP_P, buf);
    let got = gcall(c, read, [cookie, buf, size])?;
    let mut f = lhu(c, fp + FP_FLAGS) & 0xdfff;
    sw(c, fp + FP_R, got);
    sh(c, fp + FP_FLAGS, f);
    if (got as i32) > 0 {
        return Ok(0);
    }
    if got != 0 {
        f |= 0x40;
        sw(c, fp + FP_R, 0);
    } else {
        f |= 0x20;
    }
    sh(c, fp + FP_FLAGS, f);
    Ok(u32::MAX)
}

/// The state `fseek` carries into its positioned tail: the stream, its reent, the seek method,
/// the whence (0 or 2 there; 0 after a `SEEK_CUR` was turned into an absolute position), the
/// offset, the current position (known when `havepos`).
struct Seek {
    fp: u32,
    reent: u32,
    seek: u32,
    whence: u32,
    offset: i64,
    cur: i64,
    havepos: bool,
}

/// `int fseek(FILE *fp, long offset, int whence)` (0x417008): -1 with `errno` (29 without a
/// seek method, 22 for a bad whence) or 0.
pub fn fseek(c: &mut Cpu, fp: u32, offset: u32, whence: u32) -> R<u32> {
    fseek_body(c, fp, offset, whence)
}

fn fseek_body(c: &mut Cpu, fp: u32, offset: u32, whence: u32) -> R<u32> {
    if lw(c, fp + FP_DATA) == 0 {
        let r = lw(c, REENT_PTR);
        sw(c, fp + FP_DATA, r);
    }
    let first = lw(c, fp + FP_DATA);
    if lw(c, first + REENT_DIDINIT) == 0 {
        call_sinit(c, first)?;
    }
    let flags = lhu(c, fp + FP_FLAGS);
    let reent = lw(c, fp + FP_DATA);
    if flags & 0x108 == 0x108 {
        call_fflush(c, fp)?;
    }
    let seek = lw(c, fp + FP_SEEK);
    if seek == 0 {
        sw(c, reent, 0x1d);
        return Ok(u32::MAX);
    }
    let w = whence as i32 as i64;
    let mut k = Seek {
        fp,
        reent,
        seek,
        whence,
        offset: offset as i32 as i64,
        cur: 0,
        havepos: false,
    };
    if w == 1 {
        call_fflush(c, fp)?;
        let mut flags = lhu(c, fp + FP_FLAGS);
        let mut cur: i64;
        if flags & 0x1000 != 0 {
            cur = lw(c, fp + FP_OFFSET) as i32 as i64;
        } else {
            let cookie = lw(c, fp + FP_COOKIE);
            let r = gcall(c, seek, [cookie, 0, 1])?;
            cur = r as i32 as i64;
            if r == u32::MAX {
                return Ok(u32::MAX);
            }
            flags = lhu(c, fp + FP_FLAGS);
        }
        let base = lw(c, fp + FP_BF_BASE);
        if flags & 0x4 == 0 {
            if flags & 0x8 != 0 {
                let p = lw(c, fp + FP_P);
                if p != 0 {
                    cur = cur.wrapping_add(p.wrapping_sub(base) as i32 as i64);
                }
            }
        } else {
            cur = cur.wrapping_sub(lw(c, fp + FP_R) as i32 as i64);
            if lw(c, fp + FP_UB_BASE) != 0 {
                cur = cur.wrapping_sub(lw(c, fp + FP_UR) as i32 as i64);
            }
        }
        k.offset = k.offset.wrapping_add(cur);
        k.cur = cur;
        k.whence = 0;
        k.havepos = true;
    } else if w != 0 && w != 2 {
        sw(c, reent, 0x16);
        return Ok(u32::MAX);
    }
    fseek_positioned(c, &k)
}

/// A seek the buffer cannot satisfy or a stream that cannot be optimised: flush, then seek to
/// the target as asked and drop the buffer.
fn fseek_flushed(c: &mut Cpu, k: &Seek) -> R<u32> {
    if call_fflush(c, k.fp)? != 0 {
        return Ok(u32::MAX);
    }
    let cookie = lw(c, k.fp + FP_COOKIE);
    let r = gcall(c, k.seek, [cookie, k.offset as u32, k.whence])?;
    if r == u32::MAX {
        return Ok(u32::MAX);
    }
    let flags = lhu(c, k.fp + FP_FLAGS);
    let base = lw(c, k.fp + FP_BF_BASE);
    sw(c, k.fp + FP_R, 0);
    sh(c, k.fp + FP_FLAGS, flags & 0xffdf);
    sw(c, k.fp, base);
    Ok(0)
}

fn fseek_positioned(c: &mut Cpu, k: &Seek) -> R<u32> {
    let fp = k.fp;
    if lw(c, fp + FP_BF_BASE) == 0 {
        call_smakebuf(c, fp)?;
    }
    let flags = lhu(c, fp + FP_FLAGS);
    if flags & 0x81a != 0 {
        return fseek_flushed(c, k);
    }
    if flags & 0x400 == 0 {
        // Optimise only a regular file read through `__sseek`.
        let mut regular = false;
        if k.seek == SSEEK {
            let fd = lh(c, fp + FP_FILE) as i32;
            if fd >= 0 {
                let (r, mode, _) = fstat_lent(c, k.reent, fd as u32)?;
                if r == 0 && mode & 0xf000 == 0x8000 {
                    sw(c, fp + FP_BLKSIZE, 0x400);
                    let f = lhu(c, fp + FP_FLAGS);
                    sh(c, fp + FP_FLAGS, f | 0x400);
                    regular = true;
                }
            }
        }
        if !regular {
            let f = lhu(c, fp + FP_FLAGS);
            sh(c, fp + FP_FLAGS, f | 0x800);
            return fseek_flushed(c, k);
        }
    }
    let target: i64 = if k.whence == 0 {
        k.offset
    } else {
        let fd = lh(c, fp + FP_FILE);
        let (r, _, size) = fstat_lent(c, k.reent, fd)?;
        if r != 0 {
            return fseek_flushed(c, k);
        }
        size.wrapping_add(k.offset as u64) as i64
    };
    let mut cur = k.cur;
    if !k.havepos {
        if lhu(c, fp + FP_FLAGS) & 0x1000 != 0 {
            cur = lw(c, fp + FP_OFFSET) as i32 as i64;
        } else {
            let cookie = lw(c, fp + FP_COOKIE);
            let r = gcall(c, k.seek, [cookie, 0, 1])?;
            cur = r as i32 as i64;
            if r == u32::MAX {
                return fseek_flushed(c, k);
            }
        }
        cur = cur.wrapping_sub(lw(c, fp + FP_R) as i32 as i64);
        if lw(c, fp + FP_UB_BASE) != 0 {
            cur = cur.wrapping_sub(lw(c, fp + FP_UR) as i32 as i64);
        }
    }
    // The bytes the buffer still holds ahead of the position: `ahead` (zero-extended difference
    // for the position), `window` (the buffered span past it).
    let base = lw(c, fp + FP_BF_BASE);
    let ahead: u64;
    let window: i64;
    if lw(c, fp + FP_UB_BASE) != 0 {
        let up = lw(c, fp + FP_UP);
        let r = lw(c, fp + FP_R);
        let ur = lw(c, fp + FP_UR);
        cur = cur.wrapping_add(r as i32 as i64);
        let d = up.wrapping_sub(base);
        ahead = d as u64;
        window = d.wrapping_add(ur) as i32 as i64;
    } else {
        let p = lw(c, fp);
        let r = lw(c, fp + FP_R);
        let d = p.wrapping_sub(base);
        ahead = d as u64;
        window = d.wrapping_add(r) as i32 as i64;
    }
    cur = cur.wrapping_sub(ahead as i64);
    let flags = lhu(c, fp + FP_FLAGS);
    if flags & 0x2000 == 0 && target >= cur {
        let lim = cur.wrapping_add(window as u32 as u64 as i64);
        if target < lim {
            // Inside the buffer: move the pointer.
            sh(c, fp + FP_FLAGS, flags & 0xffdf);
            let delta = target.wrapping_sub(cur) as i32;
            let r = window.wrapping_sub(delta as i64) as u32;
            let p = base.wrapping_add(delta as u32);
            sw(c, fp + FP_R, r);
            sw(c, fp, p);
            return Ok(0);
        }
    }
    let blk = lw(c, fp + FP_BLKSIZE);
    let aligned = (0u32.wrapping_sub(blk) as i32 as i64) & target;
    let cookie = lw(c, fp + FP_COOKIE);
    let r = gcall(c, k.seek, [cookie, aligned as u32, 0])?;
    if r == u32::MAX {
        return fseek_flushed(c, k);
    }
    let skip = target.wrapping_sub(aligned) as i32 as i64;
    let flags = lhu(c, fp + FP_FLAGS);
    sw(c, fp + FP_R, 0);
    sh(c, fp + FP_FLAGS, flags & 0xffdf);
    if skip == 0 {
        return Ok(0);
    }
    if call_srefill(c, fp)? != 0 {
        return fseek_flushed(c, k);
    }
    let have = lw(c, fp + FP_R) as i32 as i64;
    if (have as u64) < (skip as u64) {
        return fseek_flushed(c, k);
    }
    let p = lw(c, fp);
    sw(c, fp + FP_R, have.wrapping_sub(skip) as u32);
    sw(c, fp, p.wrapping_add(skip as u32));
    Ok(0)
}

// --- List n4-stdio-3: fflush, the FILE pool, fread, ungetc, the tty stubs, `_vfprintf_r`. ------
//
// `fflush`, `std`, `__sfmoreglue`, `__sfp`, `__sinit`, `fread_bcopy`, `fread`, `ungetc`,
// `_write`/`_read`/`_open`/`_close`/`_lseek` (the newlib syscall stubs over the PS2 tty) and
// `_vfprintf_r` (the float printf core). As above: `FILE` and the reent are guest memory
// (register-level code still reads them), the calls to register-level code stay `gcall`s by
// address, the loops' event delivery and cycle charges are not reproduced.

const FP_UB_SIZE: u32 = 0x34;
const REENT_ERRNO_SLOT: u32 = 0;
const STD: u32 = 0x0041_ff40;
const SFMOREGLUE: u32 = 0x0041_ff98;
const FREAD_BCOPY: u32 = 0x0042_0228;
/// The word `_write`/`_read` set once the tty channel is open.
const TTY_OPEN_FLAG: u32 = 0x0045_5168;
/// The 0x44-byte message `ungetc` writes to fd 1 when the pushback buffer is full.
const UNGETC_MSG: u32 = 0x0049_a8a0;
const FLOAT_TO_STR: u32 = 0x0041_af88;
const CMPDF2: u32 = 0x0041_2500;
const SUBDF3: u32 = 0x0041_1f70;
const FLOATSIDF: u32 = 0x0041_2550;
const IEEE754_LOG10: u32 = 0x0041_f9d8;
/// `__SLBF|__SNBF`-style bits `ungetc` and `fflush` test.
const SWR: u32 = 0x8;
const SRD: u32 = 0x4;
const SRW: u32 = 0x10;
const SERR: u32 = 0x40;
/// `'L'` (long double: parsed, never read).
const LONGDBL: u32 = 0x8;

/// `int fflush(FILE *fp)` (0x41fe30): `fp == 0` flushes every stream (`_fwalk`); else wire the
/// stream's reent, and write out its buffered bytes through its write method (a short or failed
/// write sets `__SERR` and returns EOF).
pub fn fflush(c: &mut Cpu, fp: u32) -> R<u32> {
    if fp == 0 {
        let reent = lw(c, REENT_PTR);
        return call_fwalk(c, reent, FFLUSH);
    }
    if lw(c, fp + FP_DATA) == 0 {
        let r = lw(c, REENT_PTR);
        sw(c, fp + FP_DATA, r);
    }
    let reent = lw(c, fp + FP_DATA);
    if lw(c, reent + REENT_DIDINIT) == 0 {
        call_sinit(c, reent)?;
    }
    if lh(c, fp + FP_FLAGS) & SWR == 0 {
        return Ok(0);
    }
    let mut src = lw(c, fp + FP_BF_BASE);
    if src == 0 {
        return Ok(0);
    }
    let p = lw(c, fp);
    let line_or_unbuf = lhu(c, fp + FP_FLAGS) & 0x3;
    sw(c, fp, src);
    let mut left = p.wrapping_sub(src) as i32;
    let room = if line_or_unbuf == 0 {
        lw(c, fp + FP_BF_SIZE)
    } else {
        0
    };
    sw(c, fp + FP_W, room);
    while left > 0 {
        let write = lw(c, fp + FP_WRITE);
        let cookie = lw(c, fp + FP_COOKIE);
        let n = gcall(c, write, [cookie, src, left as u32])? as i32;
        left = left.wrapping_sub(n);
        if n <= 0 {
            let f = lhu(c, fp + FP_FLAGS);
            sh(c, fp + FP_FLAGS, f | SERR);
            return Ok(u32::MAX);
        }
        src = src.wrapping_add(n as u32);
    }
    Ok(0)
}

/// `void std(FILE *fp, int flags, int fd, struct _reent *r)` (0x41ff40): wire a stock stream
/// (`stdin`/`stdout`/`stderr` shape) at `fp`: the `__sread`/`__swrite`/`__sseek`/`__sclose`
/// methods, an empty buffer.
pub fn file_std(c: &mut Cpu, fp: u32, flags: u32, fd: u32, reent: u32) {
    sw(c, fp + FP_DATA, reent);
    sh(c, fp + FP_FLAGS, flags);
    sh(c, fp + FP_FILE, fd);
    sw(c, fp + FP_READ, 0x0041_7948);
    sw(c, fp + FP_WRITE, 0x0041_79b0);
    sw(c, fp + FP_SEEK, 0x0041_7a30);
    sw(c, fp + FP_CLOSE, 0x0041_7a98);
    sw(c, fp, 0);
    sw(c, fp + FP_R, 0);
    sw(c, fp + FP_W, 0);
    sw(c, fp + FP_BF_BASE, 0);
    sw(c, fp + FP_LBFSIZE, 0);
    sw(c, fp + FP_COOKIE, fp);
}

/// `struct _glue *__sfmoreglue(struct _reent *r, int n)` (0x41ff98): a glue block (next, count,
/// files pointer, then `n` zeroed `FILE`s) from `_malloc_r`; 0 when the allocation fails.
pub fn sfmoreglue(c: &mut Cpu, reent: u32, n: u32) -> R<u32> {
    let size = n.wrapping_mul(FILE_SIZE);
    let glue = crate::malloc::call_malloc_r(c, reent, size.wrapping_add(0xc))?;
    if glue == 0 {
        return Ok(0);
    }
    sw(c, glue + 4, n);
    sw(c, glue, 0);
    let files = glue.wrapping_add(0xc);
    sw(c, glue + 8, files);
    ssx3_game_libc::mem::call_memset(c, files, 0, size)?;
    Ok(glue)
}

/// `FILE *__sfp(struct _reent *r)` (0x420010): the first free (`_flags == 0`) `FILE` of the glue
/// list, claimed (`__SWR`... flags 1, fd -1, the rest zeroed, its reent set); the list grows by
/// four `FILE`s when it is full; 0 with `ENOMEM` when it cannot.
pub fn sfp(c: &mut Cpu, reent: u32) -> R<u32> {
    if lw(c, reent + REENT_DIDINIT) == 0 {
        call_sinit(c, reent)?;
    }
    let mut glue = reent.wrapping_add(REENT_GLUE);
    loop {
        let mut left = (lw(c, glue + 4) as i32).wrapping_sub(1);
        let mut fp = lw(c, glue + 8);
        if left >= 0 {
            loop {
                let flags = lh(c, fp + FP_FLAGS);
                left = left.wrapping_sub(1);
                if flags == 0 {
                    sh(c, fp + FP_FLAGS, 1);
                    sh(c, fp + FP_FILE, 0xffff);
                    sw(c, fp + FP_DATA, reent);
                    for off in [0, 8, 4, 0x10, 0x14, 0x18, 0x30, 0x34, 0x44, 0x48] {
                        sw(c, fp + off, 0);
                    }
                    return Ok(fp);
                }
                fp = fp.wrapping_add(FILE_SIZE);
                if left < 0 {
                    break;
                }
            }
        }
        let next = lw(c, glue);
        if next != 0 {
            glue = next;
            continue;
        }
        let more = call_sfmoreglue(c, reent, 4)?;
        sw(c, glue, more);
        if more == 0 {
            sw(c, reent + REENT_ERRNO_SLOT, 0xc);
            return Ok(0);
        }
        glue = lw(c, glue);
    }
}

/// `void __sinit(struct _reent *r)` (0x4200f0): the cleanup hook, `__sdidinit`, and the three
/// standard streams (`stdin` read, `stdout` write, `stderr` unbuffered write) as the first glue
/// block of three.
pub fn sinit(c: &mut Cpu, reent: u32) -> R<()> {
    sw(c, reent + 0x3c, 0x0041_6fc0);
    sw(c, reent + REENT_DIDINIT, 1);
    let stdin = reent.wrapping_add(0x1e4);
    call_std(c, stdin, 0x4, 0, reent)?;
    call_std(c, reent.wrapping_add(0x23c), 0x9, 1, reent)?;
    call_std(c, reent.wrapping_add(0x294), 0xa, 2, reent)?;
    sw(c, reent + 0x1e0, stdin);
    sw(c, reent + 0x1dc, 3);
    sw(c, reent + 0x1d8, 0);
    Ok(())
}

/// `void fread_bcopy(void *dst, const void *src, size_t n)` (0x420228): a forward byte copy.
pub fn fread_bcopy(c: &mut Cpu, dst: u32, src: u32, n: u32) {
    for i in 0..n {
        let b = lbu(c, src.wrapping_add(i));
        sb(c, dst.wrapping_add(i), b);
    }
}

/// `size_t fread(void *dst, size_t size, size_t nmemb, FILE *fp)` (0x420260): copy the buffered
/// bytes, `__srefill` and repeat until the request is met; a failed refill returns the whole
/// items copied so far.
pub fn fread(c: &mut Cpu, dst: u32, size: u32, nmemb: u32, fp: u32) -> R<u32> {
    let want = size.wrapping_mul(nmemb);
    if want == 0 {
        return Ok(0);
    }
    if (lw(c, fp + FP_R) as i32) < 0 {
        sw(c, fp + FP_R, 0);
    }
    let mut have = lw(c, fp + FP_R);
    let mut out = dst;
    let mut left = want;
    if have < left {
        loop {
            let src = lw(c, fp);
            left = left.wrapping_sub(have);
            call_fread_bcopy(c, out, src, have)?;
            out = out.wrapping_add(have);
            let p = lw(c, fp);
            sw(c, fp, p.wrapping_add(have));
            let failed = call_srefill(c, fp)? != 0;
            if failed {
                return Ok(want.wrapping_sub(left) / size);
            }
            have = lw(c, fp + FP_R);
            if have >= left {
                break;
            }
        }
    }
    let src = lw(c, fp);
    call_fread_bcopy(c, out, src, left)?;
    let r = lw(c, fp + FP_R).wrapping_sub(left);
    let p = lw(c, fp).wrapping_add(left);
    sw(c, fp + FP_R, r);
    sw(c, fp, p);
    Ok(nmemb)
}

/// `int ungetc(int ch, FILE *fp)` (0x420378): push `ch` back: onto the byte before the read
/// pointer when it is the same byte, else into the pushback buffer (`_ub`, a three-byte one in the
/// `FILE` itself when there is none); a write stream is flushed and made a read stream first.
/// EOF in, an unreadable stream or a full pushback buffer give -1 (the last also writes a
/// message to fd 1).
pub fn ungetc(c: &mut Cpu, ch: u32, fp: u32) -> R<u32> {
    if ch == u32::MAX {
        return Ok(u32::MAX);
    }
    if lw(c, fp + FP_DATA) == 0 {
        let r = lw(c, REENT_PTR);
        sw(c, fp + FP_DATA, r);
    }
    let reent = lw(c, fp + FP_DATA);
    if lw(c, reent + REENT_DIDINIT) == 0 {
        call_sinit(c, reent)?;
    }
    let flags = lhu(c, fp + FP_FLAGS) & 0xffdf;
    sh(c, fp + FP_FLAGS, flags);
    if flags & SRD == 0 {
        if flags & SRW == 0 {
            return Ok(u32::MAX);
        }
        if flags & SWR != 0 {
            if call_fflush(c, fp)? != 0 {
                return Ok(u32::MAX);
            }
            sw(c, fp + FP_W, 0);
            sw(c, fp + FP_LBFSIZE, 0);
            let f = lhu(c, fp + FP_FLAGS) & 0xfff7;
            sh(c, fp + FP_FLAGS, f);
        }
        let f = lhu(c, fp + FP_FLAGS);
        sh(c, fp + FP_FLAGS, f | SRD);
    }
    let byte = ch & 0xff;
    if lw(c, fp + FP_UB_BASE) == 0 {
        let base = lw(c, fp + FP_BF_BASE);
        let mut backed_up = false;
        if base != 0 {
            let p = lw(c, fp + FP_P);
            if base < p && lbu(c, p.wrapping_sub(1)) == byte {
                let r = lw(c, fp + FP_R);
                sw(c, fp + FP_P, p.wrapping_sub(1));
                sw(c, fp + FP_R, r.wrapping_add(1));
                backed_up = true;
            }
        }
        if !backed_up {
            // Switch to the pushback buffer: the old read state is kept in `_up`/`_ur`.
            let r = lw(c, fp + FP_R);
            let p = lw(c, fp + FP_P);
            sw(c, fp + FP_R, 1);
            sw(c, fp + FP_UR, r);
            sw(c, fp + FP_UP, p);
            sw(c, fp + FP_UB_BASE, fp + 0x40);
            sw(c, fp + FP_UB_SIZE, 3);
            sw(c, fp + FP_P, fp + 0x42);
            sb(c, fp + 0x42, byte);
        }
        return Ok(byte);
    }
    if (lw(c, fp + FP_R) as i32) < (lw(c, fp + FP_UB_SIZE) as i32) {
        let p = lw(c, fp + FP_P);
        sw(c, fp + FP_P, p.wrapping_sub(1));
        sb(c, p.wrapping_sub(1), byte);
        let r = lw(c, fp + FP_R);
        sw(c, fp + FP_R, r.wrapping_add(1));
        Ok(byte)
    } else {
        call_sys_write(c, 1, UNGETC_MSG, 0x44)?;
        Ok(u32::MAX)
    }
}

/// Open the tty channel on first use (`libkernl_TtyInit`, whose answer says whether it came up).
/// The old stubs left `buf, buf, n` in `a0..a2` for the call (the init takes no arguments).
fn tty_ready(c: &mut Cpu, _buf: u32, _n: u32) -> R<bool> {
    if lw(c, TTY_OPEN_FLAG) != 0 {
        return Ok(true);
    }
    let up = crate::kernel::call_libkernl_tty_init_a(c)? != 0;
    if up {
        sw(c, TTY_OPEN_FLAG, 1);
    }
    Ok(up)
}

/// `int _write(int fd, const void *buf, int n)` (0x424368): only fds 1 and 2 reach the tty
/// (anything else is -1); a failed channel open is -1.
pub fn sys_write(c: &mut Cpu, fd: u32, buf: u32, n: u32) -> R<u32> {
    if fd.wrapping_sub(1) >= 2 {
        return Ok(u32::MAX);
    }
    if !tty_ready(c, buf, n)? {
        return Ok(u32::MAX);
    }
    crate::kernel::call_libkernl_tty_write_a(c, buf, n)
}

/// `int _read(int fd, void *buf, int n)` (0x4243e8): only fd 0 reads the tty (anything else is
/// -1); a failed channel open is -1.
pub fn sys_read(c: &mut Cpu, fd: u32, buf: u32, n: u32) -> R<u32> {
    if fd != 0 {
        return Ok(u32::MAX);
    }
    if !tty_ready(c, buf, n)? {
        return Ok(u32::MAX);
    }
    crate::kernel::call_libkernl_tty_read_a(c, buf, n)
}

/// `int _open(const char *path, int flags, int mode)` (0x424460): no filesystem: errno 5 (`EIO`)
/// in the current reent, -1.
pub fn sys_open(c: &mut Cpu) -> R<u32> {
    let reent = crate::crt::call_getreent(c)?;
    sw(c, reent, 5);
    Ok(u32::MAX)
}

// --- `_vfprintf_r`: the float printf core. -----------------------------------------------------
//
// The same engine as `_vfiprintf_r` above (its own copies of the tables and of the inlined
// writes: `vfprintf_BufferedWrite`, the arm addresses of its own specifier table) plus the
// float arm, the `L` modifier, the `localeconv` call of its prologue.

/// The specifier table of `_vfprintf_r` (a word per character `' '..='x'`).
const FSPEC_TABLE: u32 = 0x0049_a430;
const FSPACES: u32 = 0x0049_a3b0;
const FZEROS: u32 = 0x0049_a3c0;
const FHEX_LOWER: u32 = 0x0049_a3d0;
const FNULL_STR: u32 = 0x0049_a3e8;
const FHEX_UPPER: u32 = 0x0049_a3f0;
/// The doubles 1.0 and -4.0 (`%g`'s exponent of zero and its lower bound).
const DOUBLE_ONE: u64 = 0x3ff0_0000_0000_0000;
const DOUBLE_MINUS_FOUR: u64 = 0xc010_0000_0000_0000;
// The arms of the table (code addresses inside `_vfprintf_r`).
const FA_SPACE: u32 = 0x0041_b8d4;
const FA_HASH: u32 = 0x0041_b8ec;
const FA_QUOTE: u32 = 0x0041_b8f4;
const FA_STAR: u32 = 0x0041_b8fc;
const FA_MINUS: u32 = 0x0041_b914;
const FA_PLUS: u32 = 0x0041_b91c;
const FA_DOT: u32 = 0x0041_b928;
const FA_ZERO: u32 = 0x0041_b99c;
const FA_DIGIT: u32 = 0x0041_b9a4;
const FA_LONG_DOUBLE: u32 = 0x0041_b9d8;
const FA_SHORT: u32 = 0x0041_b9e0;
const FA_LONG: u32 = 0x0041_b9e8;
const FA_QUAD: u32 = 0x0041_b9fc;
const FA_CHAR: u32 = 0x0041_ba04;
const FA_BIG_D: u32 = 0x0041_ba30;
const FA_D: u32 = 0x0041_ba34;
const FA_FLOAT: u32 = 0x0041_ba84;
const FA_N: u32 = 0x0041_bbb0;
const FA_BIG_O: u32 = 0x0041_bc18;
const FA_O: u32 = 0x0041_bc1c;
const FA_P: u32 = 0x0041_bc5c;
const FA_S: u32 = 0x0041_bc80;
const FA_BIG_U: u32 = 0x0041_bce4;
const FA_U: u32 = 0x0041_bce8;
const FA_BIG_X: u32 = 0x0041_bd28;
const FA_X: u32 = 0x0041_bd34;
const FA_OTHER: u32 = 0x0041_bf28;

/// Call `f` with full-width register arguments (`a0..a3`, `t0..t3`; the rest zeroed): its whole
/// `v0` (a `double` result or a compare's sign).
fn callx(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(a, 8))?.v0)
}

/// `vfprintf_BufferedWrite`-backed twin of [`emit`] (see there).
fn femit(c: &mut Cpu, fp: u32, src: u32, n: u32, inline: bool) -> R<()> {
    if lhu(c, fp + FP_FLAGS) & SSTR != 0 {
        let room = lw(c, fp + FP_W);
        let ptr = lw(c, fp + FP_P);
        if (n as i32) < (room as i32) {
            if inline {
                for i in 0..n {
                    let b = lbu(c, src.wrapping_add(i));
                    sb(c, ptr.wrapping_add(i), b);
                }
            } else {
                ssx3_game_lib::memory::call_memcpy_a(c, ptr, src, n)?;
            }
            let p = lw(c, fp + FP_P);
            let w = lw(c, fp + FP_W);
            sw(c, fp + FP_P, p.wrapping_add(n));
            sw(c, fp + FP_W, w.wrapping_sub(n));
        } else {
            ssx3_game_lib::memory::call_memcpy_a(c, ptr, src, room)?;
            let p = lw(c, fp + FP_P);
            let w = lw(c, fp + FP_W);
            sw(c, fp + FP_W, 0);
            sw(c, fp + FP_P, p.wrapping_add(w));
        }
    } else {
        if lw(c, fp + FP_FLAGS) == 0 {
            sh(c, fp + FP_FILE, 1);
        }
        let fd = lh(c, fp + FP_FILE);
        call_vfprintf_buffered_write(c, fd, src, n, 0)?;
    }
    Ok(())
}

/// Twin of [`pad`].
fn fpad(c: &mut Cpu, fp: u32, src: u32, count: i32) -> R<()> {
    let mut left = count;
    if left >= 17 {
        loop {
            femit(c, fp, src, 16, true)?;
            left -= 16;
            if left < 17 {
                break;
            }
        }
    }
    femit(c, fp, src, left as u32, false)
}

/// Twin of [`finish`].
fn ffinish(c: &mut Cpu, fp: u32, written: u32) -> R<u32> {
    if lhu(c, fp + FP_FLAGS) & SSTR == 0 {
        let fd = lh(c, fp + FP_FILE);
        call_vfprintf_buffered_write(c, fd, 0, 0, 1)?;
    }
    Ok(written)
}

/// The conversion `%e %E %f %g %G` of one double: the digits through `vfprintf_FloatToStr` (the
/// precision defaults to 6; `%g` picks `e` or `f` style from `log10|x|` against -4 and the
/// precision and trims zeros; `#` keeps them and turns precision 0 into 1). Returns the string
/// (grouped in place with `'`), its length is in the `LEN` slot.
fn float_conversion(
    c: &mut Cpu,
    base: u32,
    x: u64,
    flags: u32,
    mut prec: i32,
    style: i32,
) -> R<u32> {
    if prec == -1 {
        prec = 6;
    }
    let mut style = style;
    let mut trim = 0u64;
    if style == b'g' as i32 || style == b'G' as i32 {
        // log10|x| (1.0 for zero) is the exponent of the choice.
        let exponent = if callx(c, CMPDF2, &[x, 0])? == 0 {
            DOUBLE_ONE
        } else {
            let negative = (callx(c, CMPDF2, &[x, 0])? as i64) < 0;
            let magnitude = if negative {
                callx(c, SUBDF3, &[0, x])?
            } else {
                x
            };
            callx(c, IEEE754_LOG10, &[magnitude])?
        };
        let mut exponential = (callx(c, CMPDF2, &[exponent, DOUBLE_MINUS_FOUR])? as i64) < 0;
        if !exponential {
            let p = callx(c, FLOATSIDF, &[prec as i64 as u64])?;
            exponential = (callx(c, CMPDF2, &[exponent, p])? as i64) >= 0;
        }
        style = if exponential {
            if style == b'g' as i32 {
                b'e' as i32
            } else {
                b'E' as i32
            }
        } else {
            b'f' as i32
        };
        trim = 1;
    }
    if flags & ALT != 0 {
        trim = 0;
        if prec == 0 {
            prec = 1;
        }
    }
    let s = callx(
        c,
        FLOAT_TO_STR,
        &[
            x,
            prec as i64 as u64,
            style as i64 as u64,
            trim,
            sx(base + SIGN),
        ],
    )? as u32;
    let len = ssx3_game_lib::memory::call_strlen_a(c, s)?;
    sw(c, base + LEN, len);
    if flags & GROUP != 0 {
        return call_insert_thousands_sep(c, s, s, s.wrapping_add(len), base + LEN);
    }
    Ok(s)
}

/// `int _vfprintf_r(struct _reent *r, FILE *fp, const char *fmt, va_list ap)` (0x41b728):
/// newlib's printf engine with floats. As [`vfiprintf_r`] (`ap` is a block of 8-byte slots), and
/// the reent argument is unused (the multibyte decoder takes `_impure_ptr`).
pub fn vfprintf_r(c: &mut Cpu, fp: u32, fmt: u32, ap: u32) -> R<u32> {
    lend(c, FRAME, |c, base| vfprintf_r_body(c, base, fp, fmt, ap))
}

fn vfprintf_r_body(c: &mut Cpu, base: u32, fp: u32, mut fmt: u32, mut ap: u32) -> R<u32> {
    let mut written = 0u32;
    crate::string::call_localeconv(c)?;
    sw(c, base + MBSTATE, 0);
    sw(c, base + LEN, 0);
    'format: loop {
        // The literal run up to the next '%' (or the end), one multibyte character at a time.
        let run_start = fmt;
        let n = loop {
            let reent = lw(c, REENT_PTR);
            let mb_len = lw(c, MB_LEN);
            c.g[T0][0] = sx(base + MBSTATE);
            let n = gcall(c, MBTOWC_R, [reent, base + WC, fmt, mb_len])? as i32;
            let wc = lhu(c, base + WC);
            if n <= 0 {
                break n;
            }
            fmt = fmt.wrapping_add(n as u32);
            if wc == 0x25 {
                fmt = fmt.wrapping_sub(1);
                break n;
            }
        };
        let run = fmt.wrapping_sub(run_start);
        if run != 0 {
            femit(c, fp, run_start, run, false)?;
            written = written.wrapping_add(run);
        }
        if n <= 0 {
            return ffinish(c, fp, written);
        }
        // A conversion follows. A string stream with no room left stops here.
        if (lw(c, fp + FP_W) as i32) <= 0 && lhu(c, fp + FP_FLAGS) & SSTR != 0 {
            return Ok(written);
        }
        sb(c, base + SIGN, 0);
        fmt = fmt.wrapping_add(1);

        let mut flags = 0u32;
        let mut width = 0i32;
        let mut prec = -1i32;
        let mut prec_slot = 0i32;
        let mut hexbase = FHEX_LOWER;
        let mut ch = 0i32;
        let mut reread = true;
        let spec = loop {
            if reread {
                ch = c.lb(fmt) as u8 as i8 as i32;
                fmt = fmt.wrapping_add(1);
            }
            reread = true;
            let idx = ch - 0x20;
            let arm = if (0..SPEC_COUNT).contains(&idx) {
                lw(c, FSPEC_TABLE + idx as u32 * 4)
            } else {
                FA_OTHER
            };
            match arm {
                FA_SPACE => {
                    if c.lb(base + SIGN) as u8 == 0 {
                        sb(c, base + SIGN, 0x20);
                    }
                }
                FA_HASH => flags |= ALT,
                FA_QUOTE => flags |= GROUP,
                FA_STAR => {
                    let v = lw(c, ap) as i32;
                    ap = ap.wrapping_add(8);
                    width = v;
                    if v < 0 {
                        width = v.wrapping_neg();
                        flags |= LEFT;
                    }
                }
                FA_MINUS => flags |= LEFT,
                FA_PLUS => sb(c, base + SIGN, 0x2b),
                FA_DOT => {
                    ch = c.lb(fmt) as u8 as i8 as i32;
                    fmt = fmt.wrapping_add(1);
                    if ch == 0x2a {
                        let v = lw(c, ap) as i32;
                        ap = ap.wrapping_add(8);
                        prec = if v > -2 { v } else { -1 };
                    } else {
                        let mut v = 0i32;
                        if (0..10).contains(&(ch - 0x30)) {
                            loop {
                                v = v.wrapping_mul(10).wrapping_add(ch - 0x30);
                                ch = c.lb(fmt) as u8 as i8 as i32;
                                fmt = fmt.wrapping_add(1);
                                if !(0..10).contains(&(ch - 0x30)) {
                                    break;
                                }
                            }
                        }
                        prec = if v > -2 { v } else { -1 };
                        reread = false;
                    }
                }
                FA_ZERO => flags |= ZEROPAD,
                FA_DIGIT => {
                    let mut v = 0i32;
                    loop {
                        v = v.wrapping_mul(10).wrapping_add(ch - 0x30);
                        ch = c.lb(fmt) as u8 as i8 as i32;
                        fmt = fmt.wrapping_add(1);
                        if !(0..10).contains(&(ch - 0x30)) {
                            break;
                        }
                    }
                    width = v;
                    reread = false;
                }
                FA_LONG_DOUBLE => flags |= LONGDBL,
                FA_SHORT => flags |= SHORTINT,
                FA_LONG => {
                    if c.lb(fmt) as u8 != b'l' {
                        flags |= LONGINT;
                    } else {
                        fmt = fmt.wrapping_add(1);
                        flags |= LONGLONG;
                    }
                }
                FA_QUAD => flags |= LONGLONG,
                FA_CHAR => {
                    let v = lbu(c, ap);
                    ap = ap.wrapping_add(8);
                    sb(c, base, v);
                    sw(c, base + LEN, 1);
                    sb(c, base + SIGN, 0);
                    break Spec::Text(base);
                }
                FA_BIG_D | FA_D => {
                    if arm == FA_BIG_D {
                        flags |= LONGINT;
                    }
                    let mut value = fetch(c, &mut ap, flags, true);
                    if (value as i64) < 0 {
                        sb(c, base + SIGN, 0x2d);
                        value = 0u64.wrapping_sub(value);
                    }
                    break Spec::Number {
                        value,
                        class: 1,
                        clear_sign: false,
                    };
                }
                FA_FLOAT => {
                    let x = c.ld(ap);
                    ap = ap.wrapping_add(8);
                    let s = float_conversion(c, base, x, flags, prec, ch)?;
                    break Spec::Text(s);
                }
                FA_N => {
                    let target = lw(c, ap);
                    ap = ap.wrapping_add(8);
                    if flags & (LONGLONG | LONGINT) != 0 {
                        c.sd(target, written as i32 as i64 as u64);
                    } else if flags & SHORTINT != 0 {
                        sh(c, target, written);
                    } else {
                        sw(c, target, written);
                    }
                    break Spec::Nothing;
                }
                FA_BIG_O | FA_O => {
                    if arm == FA_BIG_O {
                        flags |= LONGINT;
                    }
                    let value = fetch(c, &mut ap, flags, false);
                    break Spec::Number {
                        value,
                        class: 0,
                        clear_sign: true,
                    };
                }
                FA_P => {
                    let value = c.lw(ap);
                    ap = ap.wrapping_add(8);
                    hexbase = FHEX_LOWER;
                    flags |= HASHX;
                    ch = 0x78;
                    break Spec::Number {
                        value,
                        class: 2,
                        clear_sign: true,
                    };
                }
                FA_S => {
                    let mut s4 = lw(c, ap);
                    ap = ap.wrapping_add(8);
                    if s4 == 0 {
                        s4 = FNULL_STR;
                    }
                    let len = if prec < 0 {
                        ssx3_game_lib::memory::call_strlen_a(c, s4)?
                    } else {
                        let found = crate::string::call_memchr(c, s4, 0, prec as u32)?;
                        if found == 0 {
                            prec as u32
                        } else {
                            let l = found.wrapping_sub(s4);
                            if prec < l as i32 { prec as u32 } else { l }
                        }
                    };
                    sw(c, base + LEN, len);
                    sb(c, base + SIGN, 0);
                    break Spec::Text(s4);
                }
                FA_BIG_U | FA_U => {
                    if arm == FA_BIG_U {
                        flags |= LONGINT;
                    }
                    let value = fetch(c, &mut ap, flags, false);
                    break Spec::Number {
                        value,
                        class: 1,
                        clear_sign: true,
                    };
                }
                FA_BIG_X | FA_X => {
                    hexbase = if arm == FA_BIG_X {
                        FHEX_UPPER
                    } else {
                        FHEX_LOWER
                    };
                    let value = fetch(c, &mut ap, flags, false);
                    if flags & ALT != 0 && value != 0 {
                        flags |= HASHX;
                    }
                    break Spec::Number {
                        value,
                        class: 2,
                        clear_sign: true,
                    };
                }
                FA_OTHER => {
                    if ch == 0 {
                        break Spec::End;
                    }
                    sb(c, base, ch as u32);
                    sw(c, base + LEN, 1);
                    sb(c, base + SIGN, 0);
                    break Spec::Text(base);
                }
                _ => return Err(stuck(c, "_vfprintf_r: unknown specifier arm")),
            }
        };

        let s4 = match spec {
            Spec::Nothing => continue 'format,
            Spec::End => return ffinish(c, fp, written),
            Spec::Text(s4) => s4,
            Spec::Number {
                mut value,
                class,
                clear_sign,
            } => {
                if clear_sign {
                    sb(c, base + SIGN, 0);
                }
                prec_slot = prec;
                if prec >= 0 {
                    flags &= !ZEROPAD;
                }
                let mut s4 = base + NUMBUF;
                // A zero value with an explicit zero precision prints no digits.
                if !(value == 0 && prec == 0) {
                    match class {
                        1 => loop {
                            s4 -= 1;
                            sb(c, s4, (value % 10) as u32 + 0x30);
                            value /= 10;
                            if value == 0 {
                                break;
                            }
                        },
                        0 => {
                            let mut last;
                            loop {
                                last = (value & 7) as u32 + 0x30;
                                s4 -= 1;
                                sb(c, s4, last);
                                value >>= 3;
                                if value == 0 {
                                    break;
                                }
                            }
                            // '#': a leading zero unless the first digit already is one.
                            if flags & ALT != 0 && last != 0x30 {
                                s4 -= 1;
                                sb(c, s4, 0x30);
                            }
                        }
                        _ => loop {
                            s4 -= 1;
                            let digit = lbu(c, hexbase + (value & 0xf) as u32);
                            sb(c, s4, digit);
                            value >>= 4;
                            if value == 0 {
                                break;
                            }
                        },
                    }
                }
                if class == 1 && flags & GROUP != 0 {
                    call_insert_thousands_sep(c, base, s4, base + NUMBUF, base + LEN)?
                } else {
                    sw(c, base + LEN, (base + NUMBUF).wrapping_sub(s4));
                    s4
                }
            }
        };

        // Lay the conversion out: sign, prefix, padding, precision zeros, digits, left padding.
        let len = lw(c, base + LEN) as i32;
        let mut field = if len < prec_slot { prec_slot } else { len };
        if c.lb(base + SIGN) as u8 != 0 {
            field += 1;
        } else {
            field += (flags & HASHX) as i32;
        }
        let pad_mode = flags & (ZEROPAD | LEFT);
        if pad_mode == 0 {
            let n = width.wrapping_sub(field);
            if n > 0 {
                fpad(c, fp, FSPACES, n)?;
            }
        }
        if c.lb(base + SIGN) as u8 != 0 {
            femit(c, fp, base + SIGN, 1, true)?;
        } else if flags & HASHX != 0 {
            sb(c, base + PREFIXBUF, 0x30);
            sb(c, base + PREFIXBUF + 1, ch as u32);
            femit(c, fp, base + PREFIXBUF, 2, true)?;
        }
        if pad_mode == ZEROPAD {
            let n = width.wrapping_sub(field);
            if n > 0 {
                fpad(c, fp, FZEROS, n)?;
            }
        }
        let len = lw(c, base + LEN) as i32;
        let n = prec_slot.wrapping_sub(len);
        if n > 0 {
            fpad(c, fp, FZEROS, n)?;
        }
        let len = lw(c, base + LEN);
        femit(c, fp, s4, len, false)?;
        if flags & LEFT != 0 {
            let n = width.wrapping_sub(field);
            if n > 0 {
                fpad(c, fp, FSPACES, n)?;
            }
        }
        // The count: the field width (a full string stream reports its buffer size instead).
        let advance = (if field < width { width } else { field }) as u32;
        if (lw(c, fp + FP_W) as i32) > 0 || lhu(c, fp + FP_FLAGS) & SSTR == 0 {
            written = written.wrapping_add(advance);
        } else {
            written = lw(c, fp + FP_BF_SIZE);
        }
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_sread(c: &mut Cpu) {
    adapt(c, e_sread)
}

fn e_sread(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sread(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_swrite(c: &mut Cpu) {
    adapt(c, e_swrite)
}

fn e_swrite(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(swrite(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_sseek(c: &mut Cpu) {
    adapt(c, e_sseek)
}

fn e_sseek(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sseek(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_sclose(c: &mut Cpu) {
    adapt(c, e_sclose)
}

fn e_sclose(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sclose(c, a.w(0))?))
}

fn a_sflags(c: &mut Cpu) {
    adapt(c, e_sflags)
}

fn e_sflags(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sflags(c, a.w(0), a.w(1), a.w(2))))
}

fn a_mbtowc_r(c: &mut Cpu) {
    adapt(c, e_mbtowc_r)
}

fn e_mbtowc_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mbtowc_r(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_vfprintf_dispatch(c: &mut Cpu) {
    adapt(c, e_vfprintf_dispatch)
}

fn e_vfprintf_dispatch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_dispatch(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_vfiprintf_r(c: &mut Cpu) {
    adapt(c, e_vfiprintf_r)
}

fn e_vfiprintf_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfiprintf_r(c, a.w(1), a.w(2), a.w(3))?))
}

fn a_localeconv_r(c: &mut Cpu) {
    adapt(c, e_localeconv_r)
}

fn e_localeconv_r(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, localeconv_r());
    Ok(Out::VOID)
}

fn a_close_r(c: &mut Cpu) {
    adapt(c, e_close_r)
}

fn e_close_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(close_r(c, a.w(0), a.w(1))?))
}

fn a_fstat_r(c: &mut Cpu) {
    adapt(c, e_fstat_r)
}

fn e_fstat_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fstat_r(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_lseek_r(c: &mut Cpu) {
    adapt(c, e_lseek_r)
}

fn e_lseek_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lseek_r(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_open_r(c: &mut Cpu) {
    adapt(c, e_open_r)
}

fn e_open_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(open_r(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_read_r(c: &mut Cpu) {
    adapt(c, e_read_r)
}

fn e_read_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_r(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_write_r(c: &mut Cpu) {
    adapt(c, e_write_r)
}

fn e_write_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(write_r(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_fstat(c: &mut Cpu) {
    adapt(c, e_fstat)
}

fn e_fstat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fstat(c, a.w(1))))
}

fn a_kill(c: &mut Cpu) {
    adapt(c, e_kill)
}

fn e_kill(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(kill(c, a.w(0), a.w(1))?))
}

fn a_fopen_r(c: &mut Cpu) {
    adapt(c, e_fopen_r)
}

fn e_fopen_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fopen_r(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_fwalk(c: &mut Cpu) {
    adapt(c, e_fwalk)
}

fn e_fwalk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fwalk(c, a.w(0), a.w(1))?))
}

fn a_printf_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let va = [
        c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
    ];
    let fregs = [c.f[12], c.f[14], c.f[16], c.f[18]];
    let r = printf_r(c, arg(c, 0), arg(c, 1), va, fregs);
    done(c, ra, r);
}

pub(crate) fn a_sprintf_r(c: &mut Cpu) {
    let va = [c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0]];
    let stack = c.g[SP][0] as u32;
    let r = sprintf_r(c, arg(c, 0), arg(c, 1), arg(c, 2), va, stack);
    set_ret(c, r);
    ret(c);
}

fn a_strtoul_r(c: &mut Cpu) {
    adapt(c, e_strtoul_r)
}

fn e_strtoul_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(strtoul_r(c, a.w(0), a.w(1), a.w(2), a.w(3))))
}

fn a_str_reverse(c: &mut Cpu) {
    adapt(c, e_str_reverse)
}

fn e_str_reverse(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_str_reverse(c, a.w(0))))
}

fn a_int_to_str(c: &mut Cpu) {
    adapt(c, e_int_to_str)
}

fn e_int_to_str(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_int_to_str(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_flush_file(c: &mut Cpu) {
    adapt(c, e_flush_file)
}

fn e_flush_file(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_flush_file(c, a.w(0))?))
}

fn a_vfprintf_buffered_write(c: &mut Cpu) {
    adapt(c, e_vfprintf_buffered_write)
}

fn e_vfprintf_buffered_write(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_buffered_write(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_insert_thousands_sep(c: &mut Cpu) {
    adapt(c, e_insert_thousands_sep)
}

fn e_insert_thousands_sep(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_insert_thousands_sep(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_strtol_r(c: &mut Cpu) {
    adapt(c, e_strtol_r)
}

fn e_strtol_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(strtol_r(c, a.w(0), a.w(1), a.w(2), a.w(3))))
}

fn a_setlocale_r(c: &mut Cpu) {
    adapt(c, e_setlocale_r)
}

fn e_setlocale_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(setlocale_r(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_fseek(c: &mut Cpu) {
    adapt(c, e_fseek)
}

fn e_fseek(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fseek(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_smakebuf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = smakebuf(c, arg(c, 0)).map(|()| 0);
    done(c, ra, r);
}

fn a_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let va = [
        c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
    ];
    let fregs = [c.f[12], c.f[14], c.f[16], c.f[18]];
    let r = printf(c, arg(c, 0), va, fregs);
    done(c, ra, r);
}

fn a_lflush(c: &mut Cpu) {
    adapt(c, e_lflush)
}

fn e_lflush(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lflush(c, a.w(0))?))
}

fn a_srefill(c: &mut Cpu) {
    adapt(c, e_srefill)
}

fn e_srefill(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(srefill(c, a.w(0))?))
}

fn a_sscanf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let va = [
        c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
    ];
    let fregs = [c.f[12], c.f[14], c.f[16], c.f[18]];
    let r = sscanf(c, arg(c, 0), arg(c, 1), va, fregs);
    done(c, ra, r);
}

fn a_sccl(c: &mut Cpu) {
    adapt(c, e_sccl)
}

fn e_sccl(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sccl(c, a.w(0), a.w(1))))
}

pub(crate) fn a_vsprintf(c: &mut Cpu) {
    adapt(c, e_vsprintf)
}

fn e_vsprintf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vsprintf(c, a.w(0), a.w(1), a.w(2))))
}

pub(crate) fn a_vsnprintf(c: &mut Cpu) {
    adapt(c, e_vsnprintf)
}

fn e_vsnprintf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vsnprintf(c, a.w(0), a.w(1), a.w(2), a.w(3))))
}

fn a_vfiprintf_buffered_write(c: &mut Cpu) {
    adapt(c, e_vfiprintf_buffered_write)
}

fn e_vfiprintf_buffered_write(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfiprintf_buffered_write(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_vfiprintf(c: &mut Cpu) {
    adapt(c, e_vfiprintf)
}

fn e_vfiprintf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfiprintf(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_fflush(c: &mut Cpu) {
    adapt(c, e_fflush)
}

fn e_fflush(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fflush(c, a.w(0))?))
}

fn a_std(c: &mut Cpu) {
    adapt(c, e_std)
}

fn e_std(c: &mut Cpu, a: &Args) -> Done {
    file_std(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_sfmoreglue(c: &mut Cpu) {
    adapt(c, e_sfmoreglue)
}

fn e_sfmoreglue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sfmoreglue(c, a.w(0), a.w(1))?))
}

fn a_sfp(c: &mut Cpu) {
    adapt(c, e_sfp)
}

fn e_sfp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sfp(c, a.w(0))?))
}

fn a_sinit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sinit(c, arg(c, 0)).map(|()| 0);
    done(c, ra, r);
}

fn a_fread_bcopy(c: &mut Cpu) {
    adapt(c, e_fread_bcopy)
}

fn e_fread_bcopy(c: &mut Cpu, a: &Args) -> Done {
    fread_bcopy(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_fread(c: &mut Cpu) {
    adapt(c, e_fread)
}

fn e_fread(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fread(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_ungetc(c: &mut Cpu) {
    adapt(c, e_ungetc)
}

fn e_ungetc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ungetc(c, a.w(0), a.w(1))?))
}

fn a_sys_write(c: &mut Cpu) {
    adapt(c, e_sys_write)
}

fn e_sys_write(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sys_write(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_sys_read(c: &mut Cpu) {
    adapt(c, e_sys_read)
}

fn e_sys_read(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sys_read(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_sys_open(c: &mut Cpu) {
    adapt(c, e_sys_open)
}

fn e_sys_open(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sys_open(c)?))
}

/// `_close` and `_lseek`: nothing to close or seek, -1.
fn a_sys_fail(c: &mut Cpu) {
    adapt(c, e_sys_fail)
}

fn e_sys_fail(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, u32::MAX);
    Ok(Out::VOID)
}

fn a_vfprintf_r(c: &mut Cpu) {
    adapt(c, e_vfprintf_r)
}

fn e_vfprintf_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(vfprintf_r(c, a.w(1), a.w(2), a.w(3))?))
}

/// The replacements of this unit: (address, register adapter, name).
/// _fwalk called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fwalk(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00417418;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fwalk)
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
        let r = fwalk(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// vsprintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vsprintf(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004186c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vsprintf)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = vsprintf(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _strtoul_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strtoul_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041a840;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strtoul_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = strtoul_r(c, x0, x1, x2, x3);
        c.g[V0][0] = r;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// vfprintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vfprintf_dispatch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041b658;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vfprintf_dispatch)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = vfprintf_dispatch(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _strtol_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strtol_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041e7a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strtol_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = strtol_r(c, x0, x1, x2, x3);
        c.g[V0][0] = r;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _fstat_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fstat_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fbf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fstat_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = fstat_r(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// fread called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fread(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fread)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = fread(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ungetc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ungetc(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ungetc)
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
        let r = ungetc(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// fseek called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fseek(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00417008;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fseek)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = fseek(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __smakebuf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_smakebuf(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004174b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_smakebuf)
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
        let r = smakebuf(c, x0).map(|()| 0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __srefill called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_srefill(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00417648;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_srefill)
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
        let r = srefill(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _mbtowc_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mbtowc_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00418958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mbtowc_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = mbtowc_r(c, x0, x1, x2, x3, x4);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// vfprintf_StrReverse called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_str_reverse(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ae70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_str_reverse)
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
        let r = vfprintf_str_reverse(c, x0);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// vfprintf_BufferedWrite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vfprintf_buffered_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041b550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vfprintf_buffered_write)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = vfprintf_buffered_write(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _vfprintf_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vfprintf_r(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041b728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vfprintf_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0]);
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
        let r = vfprintf_r(c, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// vfprintf_InsertThousandsSep called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_insert_thousands_sep(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041c788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_insert_thousands_sep)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = vfprintf_insert_thousands_sep(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// vfiprintf_BufferedWrite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vfiprintf_buffered_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041c938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vfiprintf_buffered_write)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = vfiprintf_buffered_write(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _vfiprintf_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vfiprintf_r(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ca70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vfiprintf_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0]);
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
        let r = vfiprintf_r(c, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _localeconv_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_localeconv_r(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ec08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_localeconv_r)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, localeconv_r());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _close_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_close_r(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fb98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_close_r)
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
        let r = close_r(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _lseek_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lseek_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fc50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lseek_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = lseek_r(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _open_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_open_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fcb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_open_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = open_r(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _read_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fd10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = read_r(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _write_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_write_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fdd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_write_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let r = write_r(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// fflush called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fflush(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fe30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fflush)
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
        let r = fflush(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// std called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_std(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ff40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_std)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        file_std(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __sfmoreglue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sfmoreglue(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ff98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sfmoreglue)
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
        let r = sfmoreglue(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __sfp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sfp(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sfp)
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
        let r = sfp(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __sinit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sinit(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004200f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sinit)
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
        let r = sinit(c, x0).map(|()| 0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __sflags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sflags(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sflags)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = sflags(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// fread_bcopy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fread_bcopy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00420228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fread_bcopy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        fread_bcopy(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _write called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sys_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sys_write)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sys_write(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_7948, a_sread, "__sread"),
    (0x0041_79b0, a_swrite, "__swrite"),
    (0x0041_7a30, a_sseek, "__sseek"),
    (0x0041_7a98, a_sclose, "__sclose"),
    (SFLAGS, a_sflags, "__sflags"),
    (MBTOWC_R, a_mbtowc_r, "_mbtowc_r"),
    (0x0041_b658, a_vfprintf_dispatch, "vfprintf"),
    (VFIPRINTF_R, a_vfiprintf_r, "_vfiprintf_r"),
    (0x0041_ec08, a_localeconv_r, "_localeconv_r"),
    (CLOSE_R, a_close_r, "_close_r"),
    (0x0041_fbf0, a_fstat_r, "_fstat_r"),
    (LSEEK_R, a_lseek_r, "_lseek_r"),
    (OPEN_R, a_open_r, "_open_r"),
    (READ_R, a_read_r, "_read_r"),
    (WRITE_R, a_write_r, "_write_r"),
    (STUB_FSTAT, a_fstat, "_fstat"),
    (0x0042_4578, a_kill, "_kill"),
    (0x0041_6eb0, a_fopen_r, "_fopen_r"),
    (0x0041_7418, a_fwalk, "_fwalk"),
    (0x0041_7578, a_printf_r, "_printf_r"),
    (0x0041_77b0, a_sprintf_r, "_sprintf_r"),
    (0x0041_a840, a_strtoul_r, "_strtoul_r"),
    (STR_REVERSE, a_str_reverse, "vfprintf_StrReverse"),
    (0x0041_aee8, a_int_to_str, "vfprintf_IntToStr"),
    (0x0041_b528, a_flush_file, "vfprintf_FlushFile"),
    (
        VFPRINTF_BUFFERED_WRITE,
        a_vfprintf_buffered_write,
        "vfprintf_BufferedWrite",
    ),
    (
        INSERT_THOUSANDS_SEP,
        a_insert_thousands_sep,
        "vfprintf_InsertThousandsSep",
    ),
    (0x0041_e7a8, a_strtol_r, "_strtol_r"),
    (0x0041_ea38, a_setlocale_r, "_setlocale_r"),
    (FSEEK, a_fseek, "fseek"),
    (SMAKEBUF, a_smakebuf, "__smakebuf"),
    (0x0041_75c8, a_printf, "printf"),
    (LFLUSH, a_lflush, "lflush"),
    (SREFILL, a_srefill, "__srefill"),
    (0x0041_78b0, a_sscanf, "sscanf"),
    (0x0041_85d0, a_sccl, "__sccl"),
    (0x0041_86c8, a_vsprintf, "vsprintf"),
    (0x0041_8720, a_vsnprintf, "vsnprintf"),
    (
        BUFFERED_WRITE,
        a_vfiprintf_buffered_write,
        "vfiprintf_BufferedWrite",
    ),
    (0x0041_ca40, a_vfiprintf, "vfiprintf"),
    (FFLUSH, a_fflush, "fflush"),
    (STD, a_std, "std"),
    (SFMOREGLUE, a_sfmoreglue, "__sfmoreglue"),
    (SFP, a_sfp, "__sfp"),
    (SINIT, a_sinit, "__sinit"),
    (FREAD_BCOPY, a_fread_bcopy, "fread_bcopy"),
    (0x0042_0260, a_fread, "fread"),
    (0x0042_0378, a_ungetc, "ungetc"),
    (STUB_WRITE, a_sys_write, "_write"),
    (STUB_READ, a_sys_read, "_read"),
    (STUB_OPEN, a_sys_open, "_open"),
    (STUB_CLOSE, a_sys_fail, "_close"),
    (STUB_LSEEK, a_sys_fail, "_lseek"),
    (VFPRINTF_R, a_vfprintf_r, "_vfprintf_r"),
];

// --- Tests. ------------------------------------------------------------------------------------

/// Boundary tests against the generated twins. The callee being tested around is faked through
/// its override slot (gated by a magic word in RAM, so other tests are not affected): the
/// stream methods' `_read_r`/`_write_r`/`_lseek_r`/`_close_r`, the syscall stubs under the `_r`
/// wrappers, `__sfp`/`_open_r`/`fseek` under `_fopen_r`, `_vfprintf_r` under `_printf_r` and
/// `vfprintf`, and `vfiprintf_BufferedWrite`/`vfprintf_InsertThousandsSep` under the printf
/// core; `memcpy`, `memchr`, `strlen`, `strcmp` and `_mbtowc_r` run as real code on both sides.
/// The result register is compared through a RAM word (`RES`). The game image is loaded
/// (`elf_image`) for the tables the old bodies read.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, put_char_table};

    const SEEDS: u32 = 200;
    /// Where the wrappers store the low word of `v0`.
    const RES: u32 = DATA + 0x3000;
    /// Gate word and the answers of the fakes.
    const GATE: u32 = DATA + 0x5000;
    const ANS: u32 = DATA + 0x5010;
    const MAGIC: u32 = 0x57d1_0001;
    /// The record of what the fakes saw (bytes handed to `BufferedWrite`, a spilled va_list).
    const CAP: u32 = DATA + 0x6000;
    /// The stream and scratch areas of the fixtures.
    const STREAM: u32 = DATA + 0x1000;
    const REENT: u32 = DATA + 0x1400;
    const BUF: u32 = DATA + 0x2000;
    const TEXT: u32 = DATA + 0x4800;
    const ARGS: u32 = DATA + 0x4000;
    const STRS: u32 = DATA + 0x4400;
    const SINK: u32 = DATA + 0x4c00;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// A gated fake of a guest function: `$body` sets `v0` and may write memory.
    ///
    /// The generated body goes through `black_box`: `_close` and `_lseek` have the same
    /// two-instruction body, which the compiler may inline into the gate-off path of their fakes
    /// and then merge the two fakes into one function. `hook` knows fakes by address, so it would
    /// skip the second one in builds with the oracle, and the `_lseek` stub would run its port.
    ///
    /// The fake's own name goes through `black_box` too: in the skeleton build every
    /// `__generated` body is the same panic stub, so fakes sharing a `$body` (the six syscall
    /// stubs, the two `va_printf` fakes) would differ in nothing and be folded into one
    /// function. A distinct string constant per fake keeps them apart; `install_fakes` asserts
    /// that their addresses differ.
    macro_rules! fake {
        ($name:ident, $gen:ident, $body:expr) => {
            fn $name(c: &mut Cpu) {
                std::hint::black_box(concat!(module_path!(), "::", stringify!($name)));
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                ($body)(c);
                c.pc = c.g[RA][0] as u32;
                fakes::may_unwind(c);
            }
        };
    }

    fn ans(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(ANS + 4 * i)
    }

    fn set_v0(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
    }

    fn answer0(c: &mut Cpu) {
        let v = ans(c, 0);
        set_v0(c, v);
    }
    fn answer1(c: &mut Cpu) {
        let v = ans(c, 1);
        set_v0(c, v);
    }
    fn answer2(c: &mut Cpu) {
        let v = ans(c, 2);
        set_v0(c, v);
    }
    fn answer3(c: &mut Cpu) {
        let v = ans(c, 3);
        set_v0(c, v);
    }
    fn answer4(c: &mut Cpu) {
        let v = ans(c, 4);
        set_v0(c, v);
    }
    fn answer5(c: &mut Cpu) {
        let v = ans(c, 5);
        set_v0(c, v);
    }
    fn answer6(c: &mut Cpu) {
        let v = ans(c, 6);
        set_v0(c, v);
    }
    fn answer7(c: &mut Cpu) {
        let v = ans(c, 7);
        set_v0(c, v);
    }

    fake!(fake_read_r, f_0041fd10__generated, answer0);
    fake!(fake_lseek_r, f_0041fc50__generated, answer1);
    fake!(fake_write_r, f_0041fdd0__generated, answer2);
    fake!(fake_close_r, f_0041fb98__generated, answer3);
    fake!(fake_open_r, f_0041fcb0__generated, answer4);
    fake!(fake_sfp, f_00420010__generated, answer5);
    fake!(fake_fseek, f_00417008__generated, answer6);
    fake!(fake_exit, f_0042c6e8__generated, answer7);

    /// The syscall stubs: the result, and the errno the stub leaves behind.
    fn stub(c: &mut Cpu) {
        let v = ans(c, 8);
        let errno = ans(c, 9);
        c.bus.write32(REENT_ERRNO, errno);
        set_v0(c, v);
    }
    fake!(fake_stub_close, f_00424488__generated, stub);
    fake!(fake_stub_open, f_00424460__generated, stub);
    fake!(fake_stub_read, f_004243e8__generated, stub);
    fake!(fake_stub_write, f_00424368__generated, stub);
    fake!(fake_stub_lseek, f_00424498__generated, stub);
    fake!(fake_stub_fstat, f_00424558__generated, stub);

    /// `_vfprintf_r` / `_vfiprintf_r` seen from `_printf_r` and `vfprintf`: record the 0x40
    /// bytes around `ap` (the spill block: four float words, then the six slots) and answer.
    fn va_printf(c: &mut Cpu) {
        let ap = c.g[A3][0] as u32;
        for i in 0..16 {
            let w = c.bus.read32(ap.wrapping_sub(0x10) + 4 * i);
            c.bus.write32(CAP + 4 * i, w);
        }
        let v = ans(c, 10);
        set_v0(c, v);
    }
    fake!(fake_vfprintf_r, f_0041b728__generated, va_printf);
    fake!(fake_vfiprintf_r, f_0041ca70__generated, va_printf);

    /// `vfiprintf_BufferedWrite(fd, src, n, flush)`: append `(fd, n, bytes)` to the capture.
    fn buffered_write(c: &mut Cpu) {
        let (fd, src, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let mut at = c.bus.read32(CAP + 0x400);
        if at == 0 {
            at = CAP + 0x410;
        }
        c.bus.write32(at, fd);
        c.bus.write32(at + 4, n);
        for i in 0..n.min(64) {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(at + 8 + i, b);
        }
        c.bus.write32(CAP + 0x400, at + 8 + n.min(64));
        c.g[V0][0] = 0;
    }
    fake!(fake_buffered_write, f_0041c938__generated, buffered_write);

    /// `vfprintf_InsertThousandsSep(buf, digits, end, lenp)`: keep the digits, write the length.
    fn thousands(c: &mut Cpu) {
        let (digits, end, lenp) = (c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        c.bus.write32(lenp, end.wrapping_sub(digits));
        set_v0(c, digits);
    }
    fake!(fake_thousands, f_0041c788__generated, thousands);

    /// `hook` knows a fake by its address: two fakes folded into one function
    /// would leave the second slot unhooked. Fail loudly instead.
    fn assert_distinct(slots: &[(u32, fn(&mut Cpu))]) {
        for (i, (_, f)) in slots.iter().enumerate() {
            for (_, g) in &slots[..i] {
                assert_ne!(
                    *f as usize, *g as usize,
                    "two stdio fakes were folded into one"
                );
            }
        }
    }

    fn install_fakes() {
        let slots: [(u32, fn(&mut Cpu)); 18] = [
            (0x0041_fd10, fake_read_r),
            (0x0041_fc50, fake_lseek_r),
            (0x0041_fdd0, fake_write_r),
            (0x0041_fb98, fake_close_r),
            (0x0041_fcb0, fake_open_r),
            (0x0042_0010, fake_sfp),
            (0x0041_7008, fake_fseek),
            (0x0042_c6e8, fake_exit),
            (0x0042_4488, fake_stub_close),
            (0x0042_4460, fake_stub_open),
            (0x0042_43e8, fake_stub_read),
            (0x0042_4368, fake_stub_write),
            (0x0042_4498, fake_stub_lseek),
            (0x0042_4558, fake_stub_fstat),
            (0x0041_b728, fake_vfprintf_r),
            (0x0041_ca70, fake_vfiprintf_r),
            (0x0041_c938, fake_buffered_write),
            (0x0041_c788, fake_thousands),
        ];
        assert_distinct(&slots);
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    // The old bodies (generated twins) and the typed adapters, each storing `v0` at `RES`.
    store_v0!(t_sread, a_sread);
    store_v0!(t_swrite, a_swrite);
    store_v0!(t_sseek, a_sseek);
    store_v0!(t_sclose, a_sclose);
    store_v0!(t_sflags, a_sflags);
    store_v0!(t_mbtowc, a_mbtowc_r);
    store_v0!(t_vfprintf, a_vfprintf_dispatch);
    store_v0!(t_vfiprintf, a_vfiprintf_r);
    store_v0!(t_localeconv, a_localeconv_r);
    store_v0!(t_close_r, a_close_r);
    store_v0!(t_fstat_r, a_fstat_r);
    store_v0!(t_lseek_r, a_lseek_r);
    store_v0!(t_open_r, a_open_r);
    store_v0!(t_read_r, a_read_r);
    store_v0!(t_write_r, a_write_r);
    store_v0!(t_fstat, a_fstat);
    store_v0!(t_kill, a_kill);
    store_v0!(t_fopen_r, a_fopen_r);
    store_v0!(t_fwalk, a_fwalk);
    store_v0!(t_printf_r, a_printf_r);

    /// Drop the 64-bit division calls of the old digit loop from its log: the typed body divides
    /// natively. (They are real code on the old side, so only the log entry goes.)
    fn map_div(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0042_dad8 | 0x0041_1538 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Boundary run: a scrambled machine with the game image loaded (the tables the old bodies
    /// read), at `entry` (the generated twin needs `pc`), the fakes gated on, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install_fakes();
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x57d1_0000 ^ entry as u64, 0);
                elf_image(c);
                c.pc = entry;
                c.bus.write32(GATE, MAGIC);
                for i in 0..16 {
                    let v = r.next_u32();
                    c.bus.write32(ANS + 4 * i, v);
                }
                fix(c, &mut r, seed);
            },
            map_div,
            &[],
        );
    }

    /// The arms of `_vfiprintf_r`'s specifier table by character (the others: `A_DEFAULT`).
    const SPEC_ARMS: &[(&[u8], u32)] = &[
        (b" ", A_SPACE),
        (b"#", A_HASH),
        (b"'", A_QUOTE),
        (b"*", A_STAR),
        (b"-", A_MINUS),
        (b"+", A_PLUS),
        (b".", A_DOT),
        (b"0", A_ZERO),
        (b"123456789", A_DIGIT),
        (b"h", A_SHORT),
        (b"l", A_LONG),
        (b"q", A_QUAD),
        (b"c", A_CHAR),
        (b"D", A_BIG_D),
        (b"di", A_D),
        (b"n", A_N),
        (b"O", A_BIG_O),
        (b"o", A_O),
        (b"p", A_P),
        (b"s", A_S),
        (b"U", A_BIG_U),
        (b"u", A_U),
        (b"X", A_BIG_X),
        (b"x", A_X),
    ];

    fn set_args(c: &mut Cpu, a: [u32; 5]) {
        for (reg, v) in [A0, A1, A2, A3, T0].into_iter().zip(a) {
            c.g[reg][0] = v as u64;
        }
    }

    /// A random answer from a small set of edge values: 0, positive, -1, other negatives.
    fn edge(r: &mut Rng) -> u32 {
        [0, 1, 7, 0x40, 0xffff_ffff, 0xffff_fffe, 0xffff_ff00, 0x1234][r.next_u32() as usize % 8]
    }

    /// Fill a `FILE` at `STREAM`: flags (with/without append and `SOPT`), fd (also negative),
    /// seek position and the reent pointer.
    fn file(c: &mut Cpu, r: &mut Rng) {
        let flags = r.next_u32() & (SAPP | SOPT | 0x8 | 0x4);
        c.bus.write16(STREAM + FP_FLAGS, flags as u16);
        let fds = [0u16, 3, 0xffff, 0x7fff];
        c.bus
            .write16(STREAM + FP_FILE, fds[r.next_u32() as usize % 4]);
        c.bus.write32(STREAM + FP_OFFSET, r.next_u32() % 100_000);
        c.bus.write32(STREAM + FP_DATA, REENT);
    }

    /// `_read_r` answers a count (>= 0) or an error (< 0): the position advances or `SOPT`
    /// clears; every flag combination.
    #[test]
    fn sread_boundary() {
        run(t_sread, 0x0041_7948, SEEDS, &|c, r, _| {
            file(c, r);
            let a = edge(r);
            c.bus.write32(ANS, a);
            set_args(c, [STREAM, BUF, r.next_u32() % 64, 0, 0]);
        });
    }

    /// `__swrite`: append mode (a seek first) or not, `SOPT` set or clear, any write result.
    #[test]
    fn swrite_boundary() {
        run(t_swrite, 0x0041_79b0, SEEDS, &|c, r, _| {
            file(c, r);
            let (a, b) = (edge(r), edge(r));
            c.bus.write32(ANS + 4, a);
            c.bus.write32(ANS + 8, b);
            set_args(c, [STREAM, BUF, r.next_u32() % 64, 0, 0]);
        });
    }

    /// `__sseek`: the position (including -1: the failure arm) and `SOPT` either way.
    #[test]
    fn sseek_boundary() {
        run(t_sseek, 0x0041_7a30, SEEDS, &|c, r, _| {
            file(c, r);
            let a = edge(r);
            c.bus.write32(ANS + 4, a);
            set_args(c, [STREAM, r.next_u32() % 1000, r.next_u32() % 3, 0, 0]);
        });
    }

    #[test]
    fn sclose_boundary() {
        run(t_sclose, 0x0041_7a98, SEEDS, &|c, r, _| {
            file(c, r);
            set_args(c, [STREAM, 0, 0, 0, 0]);
        });
    }

    /// Every mode of the pool: r, w, a, with '+' second or third ('rb+', 'r+b'), 'rb', and the
    /// invalid ones (empty, 'x', 's', 'z', a high byte): the errno arm stores 22 through `r`.
    /// `"r\0+"` reads the '+' behind the terminator, as the old body does.
    #[test]
    fn sflags_boundary() {
        const MODES: [&[u8]; 20] = [
            b"r\0", b"w\0", b"a\0", b"r+\0", b"w+\0", b"a+\0", b"rb\0", b"wb\0", b"ab\0", b"rb+\0",
            b"wb+\0", b"ab+\0", b"r+b\0", b"\0", b"x\0", b"s\0", b"z+\0", b"\xe1\0", b"rr+\0",
            b"r\0+",
        ];
        run(t_sflags, 0x0042_0180, 40, &|c, _r, seed| {
            let m = MODES[seed as usize % MODES.len()];
            for (i, b) in m.iter().enumerate() {
                c.bus.write8(DATA + 0x200 + i as u32, *b);
            }
            c.bus.write32(REENT, 0);
            c.bus.write32(DATA + 0x300, 0xdead_beef);
            set_args(c, [REENT, DATA + 0x200, DATA + 0x300, 0, 0]);
        });
    }

    #[test]
    fn localeconv_r_boundary() {
        run(t_localeconv, 0x0041_ec08, 4, &|c, _r, _| {
            set_args(c, [REENT, 0, 0, 0, 0]);
        });
    }

    #[test]
    fn fstat_boundary() {
        run(t_fstat, 0x0042_4558, 16, &|c, r, _| {
            for i in 0..0x60 {
                c.bus.write8(STREAM + i, r.next_u32() as u8);
            }
            set_args(c, [r.next_u32() % 5, STREAM, 0, 0, 0]);
        });
    }

    /// Pid 1 calls `_exit` (faked, it returns); any other pid just returns 0.
    #[test]
    fn kill_boundary() {
        run(t_kill, 0x0042_4578, 40, &|c, r, seed| {
            let pid = if seed % 2 == 0 {
                1
            } else {
                r.next_u32() % 5 + 2
            };
            set_args(c, [pid, r.next_u32() % 20, 0, 0, 0]);
        });
    }

    /// The `_r` wrappers: the stub answers a result and leaves an errno (0 or nonzero); on -1 a
    /// nonzero errno is copied through the reent pointer.
    macro_rules! reentrant_test {
        ($test:ident, $old:ident, $typed:ident, $entry:literal) => {
            #[test]
            fn $test() {
                run($typed, $entry, SEEDS, &|c, r, _| {
                    let errnos = [0, 0, 9, 22];
                    let (v, e) = (edge(r), errnos[r.next_u32() as usize % 4]);
                    c.bus.write32(ANS + 4 * 8, v);
                    c.bus.write32(ANS + 4 * 9, e);
                    c.bus.write32(REENT, 0x1111_1111);
                    set_args(c, [REENT, r.next_u32(), r.next_u32(), r.next_u32() % 9, 0]);
                });
            }
        };
    }
    reentrant_test!(close_r_boundary, o_close_r, t_close_r, 0x0041_fb98);
    reentrant_test!(fstat_r_boundary, o_fstat_r, t_fstat_r, 0x0041_fbf0);
    reentrant_test!(lseek_r_boundary, o_lseek_r, t_lseek_r, 0x0041_fc50);
    reentrant_test!(open_r_boundary, o_open_r, t_open_r, 0x0041_fcb0);
    reentrant_test!(read_r_boundary, o_read_r, t_read_r, 0x0041_fd10);
    reentrant_test!(write_r_boundary, o_write_r, t_write_r, 0x0041_fdd0);

    /// `_fopen_r`: every mode (and the invalid ones: no `__sfp` call), no free FILE (0), an
    /// open that fails (the FILE is released) or succeeds (descriptor 0, 3, 100); append modes
    /// also call `fseek`.
    #[test]
    fn fopen_r_boundary() {
        const MODES: [&[u8]; 10] = [
            b"r\0", b"w\0", b"a\0", b"r+\0", b"w+\0", b"a+\0", b"rb\0", b"ab+\0", b"x\0", b"\0",
        ];
        run(t_fopen_r, 0x0041_6eb0, SEEDS, &|c, r, seed| {
            let m = MODES[seed as usize % MODES.len()];
            for (i, b) in m.iter().enumerate() {
                c.bus.write8(DATA + 0x200 + i as u32, *b);
            }
            let frees = [0, STREAM, STREAM, STREAM];
            let fds = [0xffff_ffff, 0, 3, 100, 0xffff_ffed];
            let free = frees[(seed / 10) as usize % 4];
            let fd = fds[(seed / 3) as usize % 5];
            c.bus.write32(ANS + 4 * 5, free);
            c.bus.write32(ANS + 4 * 4, fd);
            c.bus.write32(STREAM + FP_DATA, REENT);
            c.bus.write16(STREAM + FP_FLAGS, r.next_u32() as u16);
            set_args(c, [REENT, DATA + 0x400, DATA + 0x200, 0, 0]);
        });
    }

    /// `_fwalk`: a glue list of 1..3 blocks of 0..3 FILEs, some free (flags 0), the callback an
    /// unmapped address (the miss hook logs the calls and answers from the call index).
    #[test]
    fn fwalk_boundary() {
        run(t_fwalk, 0x0041_7418, SEEDS, &|c, r, _| {
            // The first block is inside the reent at +0x1d8.
            let mut block = REENT + 0x1d8;
            let blocks = r.next_u32() % 3 + 1;
            let mut files = DATA + 0x2800;
            for b in 0..blocks {
                let n = r.next_u32() % 4;
                c.bus.write32(block + 4, n);
                c.bus.write32(block + 8, files);
                for i in 0..n {
                    let flags = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 0x300
                    };
                    c.bus
                        .write16(files + i * FILE_SIZE + FP_FLAGS, flags as u16);
                }
                files += n * FILE_SIZE + 0x10;
                if b + 1 < blocks {
                    let next = DATA + 0x3800 + 0x20 * b;
                    c.bus.write32(block, next);
                    block = next;
                } else {
                    c.bus.write32(block, 0);
                }
            }
            set_args(c, [REENT, fakes::FAKE, 0, 0, 0]);
        });
    }

    /// `_printf_r`: random argument registers and float registers; the fake `_vfprintf_r`
    /// records the spilled va_list block (floats, then the six slots) and answers.
    #[test]
    fn printf_r_boundary() {
        run(t_printf_r, 0x0041_7578, SEEDS, &|c, r, _| {
            c.bus.write32(REENT + REENT_STDOUT, STREAM);
            set_args(c, [REENT, TEXT, r.next_u32(), r.next_u32(), r.next_u32()]);
            for reg in [A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            }
        });
    }

    /// Specifier-table fixtures: a format of literals and conversions. The dispatcher picks the
    /// float formatter for 'E' 'G' 'e' 'f' 'g' (with flags, width, precision before them) and
    /// the integer one otherwise: also a trailing '%', '%' followed by flag characters up to
    /// the end, bytes >= 0x80 among the flags (signed: they count as flag characters), and the
    /// empty format.
    #[test]
    fn vfprintf_dispatch_boundary() {
        run(t_vfprintf, 0x0041_b658, 300, &|c, r, seed| {
            put_char_table(
                c,
                FLOAT_SPEC_TABLE,
                FLOAT_SPEC_FIRST as u8,
                FLOAT_SPEC_COUNT as u32,
                &[(b"EGefg", ARM_FLOAT)],
                ARM_CONTINUE,
            );
            let mut s: Vec<u8> = Vec::new();
            if seed % 17 != 0 {
                for _ in 0..r.next_u32() % 6 {
                    match r.next_u32() % 8 {
                        0 => s.extend(b"abc "),
                        1 => s.push(b'%'),
                        2 => s.extend(b"%5.2"),
                        3 => s.extend(b"%-#0 +"),
                        4 => s.extend([0x85, b'%', 0xe1]),
                        _ => {
                            s.push(b'%');
                            let flags: [&[u8]; 5] = [b"", b"-", b"08", b".3", b"l"];
                            s.extend(flags[r.next_u32() as usize % 5]);
                            let convs = b"dEfgGeiuxsc%kz";
                            s.push(convs[r.next_u32() as usize % convs.len()]);
                        }
                    }
                }
            }
            s.push(0);
            for (i, b) in s.iter().enumerate() {
                c.bus.write8(TEXT + i as u32, *b);
            }
            c.bus.write32(STREAM + FP_DATA, REENT);
            set_args(c, [STREAM, TEXT, ARGS, 0, 0]);
        });
    }

    /// `_mbtowc_r` over the locale kinds (null name, one-byte name, C-SJIS, C-EUCJP, C-JIS,
    /// another name, an empty one), null and non-null `s`, `n` 0..4, `pwc` null or not,
    /// interesting byte values (lead/trail ranges of both encodings, ESC, '$', '(', 'B', '@',
    /// 'J', NUL) and both states of the JIS machine.
    #[test]
    fn mbtowc_r_boundary() {
        const NAMES: [Option<&[u8]>; 7] = [
            None,
            Some(b"C\0"),
            Some(b"C-SJIS\0"),
            Some(b"C-EUCJP\0"),
            Some(b"C-JIS\0"),
            Some(b"C-OTHER\0"),
            Some(b"\0"),
        ];
        const BYTES: [u8; 24] = [
            0x00, 0x1b, 0x24, 0x28, 0x42, 0x40, 0x4a, 0x41, 0x81, 0x9f, 0xa0, 0xe0, 0xef, 0xf0,
            0x40, 0x7e, 0x7f, 0x80, 0xfc, 0xfd, 0xa1, 0xfe, 0xff, 0x61,
        ];
        run(t_mbtowc, 0x0041_8958, 600, &|c, r, seed| {
            match NAMES[(seed / 3) as usize % NAMES.len()] {
                None => c.bus.write32(REENT + REENT_LOCALE, 0),
                Some(n) => {
                    for (i, b) in n.iter().enumerate() {
                        c.bus.write8(DATA + 0x200 + i as u32, *b);
                    }
                    c.bus.write32(REENT + REENT_LOCALE, DATA + 0x200);
                }
            }
            for i in 0..8 {
                let b = BYTES[r.next_u32() as usize % BYTES.len()];
                c.bus.write8(DATA + 0x300 + i, b);
            }
            let s = if seed % 11 == 0 { 0 } else { DATA + 0x300 };
            let pwc = if seed % 7 == 0 { 0 } else { DATA + 0x410 };
            let n = r.next_u32() % 5;
            let states = [0, 1, 0, 3];
            c.bus
                .write32(DATA + 0x400, states[r.next_u32() as usize % 4]);
            c.bus.write32(DATA + 0x410, 0x5555_5555);
            // The JIS decoder's jump table.
            let arms = [
                JIS_ONE_BYTE,
                JIS_TWO_BYTES,
                JIS_TWO_BYTES_STATE1,
                JIS_ADVANCE,
                JIS_ADVANCE,
                JIS_LOOP,
                JIS_RESET_ZERO,
                JIS_INVALID,
            ];
            for (i, arm) in arms.into_iter().enumerate() {
                c.bus.write32(JIS_JUMP + 4 * i as u32, arm);
            }
            set_args(c, [REENT, pwc, s, n, DATA + 0x400]);
        });
    }

    /// One conversion for the printf core: pushes the argument words it needs.
    fn conversion(r: &mut Rng, s: &mut Vec<u8>, args: &mut Vec<u64>) {
        s.push(b'%');
        let flags = b"-+ #0'";
        for _ in 0..r.next_u32() % 3 {
            s.push(flags[r.next_u32() as usize % flags.len()]);
        }
        match r.next_u32() % 5 {
            0 => {
                s.push(b'*');
                args.push(edge_small(r));
            }
            1 => s.extend(format!("{}", 1 + r.next_u32() % 40).bytes()),
            _ => {}
        }
        match r.next_u32() % 5 {
            0 => {
                s.extend(b".*");
                args.push(edge_small(r));
            }
            1 => s.extend(format!(".{}", r.next_u32() % 30).bytes()),
            2 => s.push(b'.'),
            _ => {}
        }
        match r.next_u32() % 6 {
            0 => s.push(b'l'),
            1 => s.extend(b"ll"),
            2 => s.push(b'h'),
            3 => s.push(b'q'),
            _ => {}
        }
        let convs = b"diouxXcspnDOUkzE%";
        let conv = convs[r.next_u32() as usize % convs.len()];
        s.push(conv);
        match conv {
            b'd' | b'i' | b'o' | b'u' | b'x' | b'X' | b'D' | b'O' | b'U' | b'p' => {
                let v = r.next_u32() as u64 | (r.next_u32() as u64) << 32;
                args.push(match r.next_u32() % 7 {
                    0 => 0,
                    1 => r.next_u32() as u64 % 10,
                    2 => (r.next_u32() % 100_000) as u64,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => (-(r.next_u32() as i64 % 5000)) as u64,
                    5 => 0x8000_0000_0000_0000,
                    _ => v,
                });
            }
            b'c' => args.push(0x20 + (r.next_u32() % 90) as u64),
            b's' => args.push(match r.next_u32() % 4 {
                0 => 0,
                n => (STRS + 0x40 * (n - 1)) as u64,
            }),
            b'n' => args.push(SINK as u64),
            _ => {}
        }
    }

    fn edge_small(r: &mut Rng) -> u64 {
        [0u32, 3, 9, 20, 0xffff_ffff, 0xffff_fffe, 0xffff_fff0][r.next_u32() as usize % 7] as u64
    }

    /// `_vfiprintf_r` against the old dispatcher, with `memcpy`/`memchr`/`strlen`/`_mbtowc_r`
    /// real, `vfiprintf_BufferedWrite` and the thousands-separator helper faked (the bytes handed
    /// to `BufferedWrite` are recorded, so the output is compared). Streams: a string stream
    /// with room 0, 1, 5, 30 or 300 (full and nearly full: the truncating memcpy, the inline
    /// sign/prefix/pad-chunk copies, the room-exhausted exits) and plain streams with flags 0 and
    /// fd 0 (fd forced to 1) or fd 3. Formats: literals, every flag, width/precision from digits
    /// or `*` (negative widths and precisions too), `h` `l` `ll` `q`, d i o u x X c s p n D O U,
    /// `%s` with a null pointer and with a precision, unknown conversions, `%` at the end.
    #[test]
    fn vfiprintf_r_boundary() {
        run(t_vfiprintf, 0x0041_ca70, 400, &|c, r, seed| {
            put_char_table(c, SPEC_TABLE, b' ', SPEC_COUNT as u32, SPEC_ARMS, A_DEFAULT);
            let mut s: Vec<u8> = Vec::new();
            let mut args: Vec<u64> = Vec::new();
            for _ in 0..1 + r.next_u32() % 4 {
                if r.next_u32() % 3 == 0 {
                    s.extend(b"lit ");
                }
                conversion(r, &mut s, &mut args);
            }
            if seed % 13 == 0 {
                s.push(b'%');
            }
            s.push(0);
            for (i, b) in s.iter().enumerate() {
                c.bus.write8(TEXT + i as u32, *b);
            }
            for (i, a) in args.iter().enumerate() {
                c.bus.write64(ARGS + 8 * i as u32, *a);
            }
            for n in 0..3u32 {
                for i in 0..0x30u32 {
                    let b = if i < 11 {
                        b'a' + (i as u8) + n as u8
                    } else {
                        0
                    };
                    c.bus.write8(STRS + 0x40 * n + i, b);
                }
            }
            // The stream.
            let room = [0, 1, 5, 30, 300][seed as usize % 5];
            let (flags, fd) = match seed / 5 % 4 {
                0 | 1 => (SSTR as u16, 0u16),
                2 => (0, 0),
                _ => (0x8, 3),
            };
            c.bus.write32(STREAM + FP_P, BUF);
            c.bus.write32(STREAM + FP_W, room);
            c.bus.write16(STREAM + FP_FLAGS, flags);
            c.bus.write16(STREAM + FP_FILE, fd);
            c.bus.write32(STREAM + FP_BF_SIZE, 0x300);
            c.bus.write32(STREAM + FP_DATA, REENT);
            // `_mbtowc_r` sees a single-byte locale.
            c.bus.write32(REENT_PTR, REENT);
            c.bus.write32(REENT + REENT_LOCALE, 0);
            c.bus.write32(CAP + 0x400, 0);
            set_args(c, [REENT, STREAM, TEXT, ARGS, 0]);
        });
    }

    // --- List n4-stdio-2 ----------------------------------------------------------------------
    //
    // Fakes added for this list (gated like the ones above): the printf dispatcher
    // (`vfprintf`, records the stack `FILE` it was handed, the format and va_list pointers, the
    // spill block, and advances the stream's write pointer by 0..7 as a formatter would),
    // `__svfscanf` (records the same), `vfprintf_BufferedWrite`, `__sinit`, `fflush`,
    // `__smakebuf`, `__srefill`, `_fstat_r` and `_fwalk`; `strlen`, `strcmp`, `strcpy`, `memcpy`,
    // `__sseek`, `StrReverse`, `__udivdi3`/`__umoddi3`/`__muldi3` run as real code on both sides
    // (the old body's 64-bit helper calls are dropped from its log, the typed side divides
    // natively).

    /// Records of the dispatcher/scanf fakes and the `BufferedWrite` fake.
    const CAP2: u32 = DATA + 0x8000;
    /// Strings and formats of the fixtures.
    const TXT: u32 = DATA + 0x9000;
    /// The `%[` class table (bytes index it as signed: room below).
    const TAB: u32 = DATA + 0xa200;
    /// Destination buffers.
    const DST: u32 = DATA + 0xb000;

    macro_rules! store_v0_64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    fn x_put(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
    }

    /// The `FILE` (0x58 bytes) at `a0`, `a1`, `a2` and the 0x40 bytes before `a2` (the spill
    /// block of the varargs), then answer `ans(10)`.
    fn x_capture(c: &mut Cpu) {
        let (a0, a1, a2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        for i in 0..22u32 {
            let w = c.bus.read32(a0.wrapping_add(4 * i));
            c.bus.write32(CAP2 + 4 * i, w);
        }
        c.bus.write32(CAP2 + 0x60, a1);
        c.bus.write32(CAP2 + 0x64, a2);
        for i in 0..16u32 {
            let w = c.bus.read32(a2.wrapping_sub(0x10).wrapping_add(4 * i));
            c.bus.write32(CAP2 + 0x80 + 4 * i, w);
        }
        let v = ans(c, 10);
        set_v0(c, v);
    }

    fn x_disp(c: &mut Cpu) {
        x_capture(c);
        let a0 = c.g[A0][0] as u32;
        let p = c.bus.read32(a0);
        let n = ans(c, 10) & 7;
        c.bus.write32(a0, p.wrapping_add(n));
    }

    fn x_bw(c: &mut Cpu) {
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = c.g[reg][0] as u32;
            c.bus.write32(CAP2 + 0x100 + 4 * i as u32, v);
        }
        let v = ans(c, 11);
        set_v0(c, v);
    }

    fn x_sinit(c: &mut Cpu) {
        let a0 = c.g[A0][0] as u32;
        c.bus.write32(a0 + 0x38, 1);
        set_v0(c, 0);
    }

    fn x_fflush(c: &mut Cpu) {
        let v = ans(c, 12);
        set_v0(c, v);
    }

    /// Gives the stream a buffer, and sometimes the unbuffered flag.
    fn x_smakebuf(c: &mut Cpu) {
        let a0 = c.g[A0][0] as u32;
        c.bus.write32(a0 + 0x10, BUF + 0x100);
        let f = c.bus.read16(a0 + 0xc);
        let x = (ans(c, 13) & 2) as u16;
        c.bus.write16(a0 + 0xc, f | x);
    }

    /// Fills the buffer count and pointer; fails one time in four.
    fn x_srefill(c: &mut Cpu) {
        let a0 = c.g[A0][0] as u32;
        let n = ans(c, 14) & 0x3f;
        c.bus.write32(a0 + 4, n);
        let b = c.bus.read32(a0 + 0x10);
        c.bus.write32(a0, b);
        let v = if ans(c, 15) % 4 == 0 { 1 } else { 0 };
        set_v0(c, v);
    }

    /// `st_mode` (regular file or not) at +4, `st_size` at +0x10; the result 0, 0, -1 or 5.
    fn x_fstat_r(c: &mut Cpu) {
        let a2 = c.g[A2][0] as u32;
        let mode = if ans(c, 11) & 1 != 0 { 0x81a4 } else { 0x2190 };
        c.bus.write32(a2 + 4, mode);
        let size = (ans(c, 14) & 0xfff) as u64;
        c.bus.write64(a2 + 0x10, size);
        let v = [0u32, 0, 0xffff_ffff, 5][(ans(c, 13) & 3) as usize];
        set_v0(c, v);
    }

    fn x_fwalk(c: &mut Cpu) {
        set_v0(c, 0);
    }

    fake!(fake_x_disp, f_0041b658__generated, x_disp);
    fake!(fake_x_svfscanf, f_00417ab8__generated, x_capture);
    fake!(fake_x_bw, f_0041b550__generated, x_bw);
    fake!(fake_x_sinit, f_004200f0__generated, x_sinit);
    fake!(fake_x_fflush, f_0041fe30__generated, x_fflush);
    fake!(fake_x_smakebuf, f_004174b0__generated, x_smakebuf);
    fake!(fake_x_srefill, f_00417648__generated, x_srefill);
    fake!(fake_x_fstat_r, f_0041fbf0__generated, x_fstat_r);
    fake!(fake_x_fwalk, f_00417418__generated, x_fwalk);

    fn x_install() {
        install_fakes();
        let slots: [(u32, fn(&mut Cpu)); 9] = [
            (0x0041_b658, fake_x_disp),
            (0x0041_7ab8, fake_x_svfscanf),
            (0x0041_b550, fake_x_bw),
            (0x0042_00f0, fake_x_sinit),
            (0x0041_fe30, fake_x_fflush),
            (0x0041_74b0, fake_x_smakebuf),
            (0x0041_7648, fake_x_srefill),
            (0x0041_fbf0, fake_x_fstat_r),
            (0x0041_7418, fake_x_fwalk),
        ];
        assert_distinct(&slots);
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// [`map_div`] plus `__muldi3`.
    fn x_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0042_dad8 | 0x0041_1538 | 0x0041_14d0 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// [`run`] with the fakes of this list.
    fn x_run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        x_install();
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x57d2_0000 ^ entry as u64, 0);
                elf_image(c);
                c.pc = entry;
                c.bus.write32(GATE, MAGIC);
                for i in 0..16 {
                    let v = r.next_u32();
                    c.bus.write32(ANS + 4 * i, v);
                }
                fix(c, &mut r, seed);
            },
            x_map,
            &[],
        );
    }

    store_v0_64!(x_t_strtoul_r, a_strtoul_r);
    store_v0!(x_t_str_reverse, a_str_reverse);
    store_v0!(x_t_int_to_str, a_int_to_str);
    store_v0!(x_t_flush_file, a_flush_file);
    store_v0!(x_t_vbw, a_vfprintf_buffered_write);
    store_v0!(x_t_thousands, a_insert_thousands_sep);
    store_v0_64!(x_t_strtol_r, a_strtol_r);
    store_v0!(x_t_setlocale_r, a_setlocale_r);
    store_v0!(x_t_fseek, a_fseek);
    store_v0!(x_t_printf, a_printf);
    store_v0!(x_t_lflush, a_lflush);
    store_v0!(x_t_srefill, a_srefill);
    store_v0!(x_t_sscanf, a_sscanf);
    store_v0!(x_t_sccl, a_sccl);
    store_v0!(x_t_vibw, a_vfiprintf_buffered_write);
    store_v0!(x_t_vfiprintf, a_vfiprintf);

    /// An answer for the dispatcher fake: the count the formatter returns (0, small, larger
    /// than a small room, -1, and a count with the sign bit set).
    fn x_count(r: &mut Rng) -> u32 {
        [0u32, 3, 7, 100, 0xffff_ffff, 0x8000_0000][r.next_u32() as usize % 6]
    }

    /// `printf`: the reent's stdout gets the reent, the spill block starts at `a1`.
    #[test]
    fn printf_boundary() {
        x_run(x_t_printf, 0x0041_75c8, SEEDS, &|c, r, _| {
            x_put(c, TXT, b"n=%d\0");
            let n = x_count(r);
            c.bus.write32(ANS + 4 * 10, n);
            c.bus.write32(REENT_PTR, REENT);
            c.bus.write32(REENT + REENT_STDOUT, STREAM);
            c.bus.write32(STREAM + FP_DATA, 0);
            set_args(
                c,
                [TXT, r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
            );
        });
    }

    /// `sscanf`: the stack `FILE` over strings of length 0..11, the spill of `a2`..`t3`.
    #[test]
    fn sscanf_boundary() {
        x_run(x_t_sscanf, 0x0041_78b0, SEEDS, &|c, r, _| {
            x_put(c, TXT, b"%d %d\0");
            let len = r.next_u32() % 12;
            for i in 0..len {
                c.bus.write8(STRS + i, b'0' + (i % 10) as u8);
            }
            c.bus.write8(STRS + len, 0);
            c.bus.write32(REENT_PTR, REENT);
            set_args(c, [STRS, TXT, r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// `vfiprintf`: the reent comes out of the `FILE`.
    #[test]
    fn vfiprintf_boundary() {
        x_run(x_t_vfiprintf, 0x0041_ca40, SEEDS, &|c, r, _| {
            x_put(c, TXT, b"%d\0");
            c.bus.write32(STREAM + FP_DATA, REENT);
            let n = x_count(r);
            c.bus.write32(ANS + 4 * 10, n);
            set_args(c, [STREAM, TXT, ARGS, 0, 0]);
        });
    }

    /// `lflush`: `fflush` of the argument, any answer.
    #[test]
    fn lflush_boundary() {
        x_run(x_t_lflush, 0x0041_7628, 40, &|c, r, _| {
            let v = edge(r);
            c.bus.write32(ANS + 4 * 12, v);
            set_args(c, [STREAM, 0, 0, 0, 0]);
        });
    }

    /// `vfprintf_FlushFile`: `BufferedWrite(fd, 0, 0, 2)` with the stream's fd (also negative).
    #[test]
    fn flush_file_boundary() {
        x_run(x_t_flush_file, 0x0041_b528, 40, &|c, r, _| {
            let fds = [0u16, 3, 0xffff, 0x7fff];
            c.bus
                .write16(STREAM + FP_FILE, fds[r.next_u32() as usize % 4]);
            let v = edge(r);
            c.bus.write32(ANS + 4 * 11, v);
            set_args(c, [STREAM, 0, 0, 0, 0]);
        });
    }

    /// The static write buffer: a fill count 0, 1, 5, 120, 126 or 127, appends of 0, 1, 2, 3, 5,
    /// 130 and 300 bytes (the buffer fills once or twice), modes 0, 1 (direct write) and 2,
    /// `_write` answering 0 (the flush that wrote nothing: return 0), 3, 128 or -1.
    fn x_bw_setup(c: &mut Cpu, r: &mut Rng, st: &BwStatic) {
        let count = [0u32, 1, 5, 120, 126, 127][r.next_u32() as usize % 6];
        c.bus.write32(st.count, count);
        c.bus.write32(st.ptr, st.base + count);
        for i in 0..320u32 {
            c.bus.write8(TXT + i, 0x41 + (i % 26) as u8);
        }
        let len = [0u32, 1, 2, 3, 5, 130, 300][r.next_u32() as usize % 7];
        let mode = [0u32, 0, 1, 2][r.next_u32() as usize % 4];
        let wrote = [0u32, 3, 128, 0xffff_ffff][r.next_u32() as usize % 4];
        c.bus.write32(ANS + 4 * 8, wrote);
        c.bus.write32(ANS + 4 * 9, 0);
        let fd = [1u32, 3][r.next_u32() as usize % 2];
        set_args(c, [fd, TXT, len, mode, 0]);
    }

    #[test]
    fn vfprintf_buffered_write_boundary() {
        x_run(x_t_vbw, 0x0041_b550, 300, &|c, r, _| {
            x_bw_setup(c, r, &BW_VFPRINTF);
        });
    }

    #[test]
    fn vfiprintf_buffered_write_boundary() {
        x_run(x_t_vibw, 0x0041_c938, 300, &|c, r, _| {
            x_bw_setup(c, r, &BW_VFIPRINTF);
        });
    }

    /// `StrReverse`: lengths 0..11, all byte values but NUL (high bytes too).
    #[test]
    fn str_reverse_boundary() {
        x_run(x_t_str_reverse, 0x0041_ae70, 120, &|c, r, _| {
            let len = r.next_u32() % 12;
            for i in 0..len {
                c.bus.write8(TXT + i, 1 + (r.next_u32() % 255) as u8);
            }
            c.bus.write8(TXT + len, 0);
            set_args(c, [TXT, 0, 0, 0, 0]);
        });
    }

    /// `IntToStr`: values 0, small, the sign bit and all ones, bases 2, 3, 7, 8, 10, 16, 36:
    /// the sign-bit arm (negated in base 10 only, a `-` appended in every base).
    #[test]
    fn int_to_str_boundary() {
        x_run(x_t_int_to_str, 0x0041_aee8, 300, &|c, r, _| {
            let vals = [
                0u32,
                1,
                9,
                10,
                255,
                0x7fff_ffff,
                0x8000_0000,
                0xffff_ffff,
                0xffff_fff6,
                r.next_u32(),
                r.next_u32(),
            ];
            let value = vals[r.next_u32() as usize % vals.len()];
            let base = [2u32, 3, 7, 8, 10, 16, 36, 10, 10][r.next_u32() as usize % 9];
            set_args(c, [value, DST, base, 0, 0]);
        });
    }

    /// `InsertThousandsSep`: integers of 1..12 digits (the commas), fractions, a second point,
    /// exponents ('e', 'E': return `start`), an empty string; `end` at the terminator or at the
    /// last byte; a null `dst`, `start` or `end` (return 0).
    #[test]
    fn insert_thousands_sep_boundary() {
        const NUMS: [&[u8]; 16] = [
            b"1234567.891",
            b"1234",
            b"123",
            b"12",
            b"1",
            b"1234567",
            b"0.5",
            b"123456789012",
            b"12345.6789e5",
            b"1e5",
            b"123E4",
            b"1234.56E",
            b".5",
            b"1.2.3",
            b"",
            b"9999999999.99999",
        ];
        x_run(x_t_thousands, 0x0041_c788, 400, &|c, r, seed| {
            let s = NUMS[seed as usize % NUMS.len()];
            x_put(c, TXT, s);
            c.bus.write8(TXT + s.len() as u32, 0);
            let len = s.len() as u32;
            let end = if len > 0 && r.next_u32() % 4 == 0 {
                TXT + len - 1
            } else {
                TXT + len
            };
            let (mut dst, mut start, mut end) = (DST, TXT, end);
            match r.next_u32() % 14 {
                0 => dst = 0,
                1 => start = 0,
                2 => end = 0,
                _ => {}
            }
            c.bus.write32(SINK, 0x5555_5555);
            set_args(c, [dst, start, end, SINK, 0]);
        });
    }

    /// The number strings of `strtoul`/`strtol`: white space, a sign, `0x`/`0X`/`0`, up to 25
    /// digits (overflowing 64 bits in bases 10 and 16), junk after; and the edge numbers around
    /// both limits.
    fn x_number(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const SPECIAL: [&[u8]; 12] = [
            b"18446744073709551615",
            b"18446744073709551616",
            b"9223372036854775807",
            b"9223372036854775808",
            b"-9223372036854775808",
            b"-9223372036854775809",
            b"0x7fffffffffffffff",
            b"-0x8000000000000000",
            b"ffffffffffffffff",
            b"zzzzzzzzzzzzzzzzzz",
            b"  -0",
            b"4294967296",
        ];
        let mut s: Vec<u8> = Vec::new();
        if seed % 4 == 0 {
            s.extend(SPECIAL[(seed / 4) as usize % SPECIAL.len()]);
        } else {
            for _ in 0..r.next_u32() % 3 {
                s.push([b' ', b'\t', b'\n'][r.next_u32() as usize % 3]);
            }
            match r.next_u32() % 4 {
                0 => s.push(b'-'),
                1 => s.push(b'+'),
                _ => {}
            }
            match r.next_u32() % 5 {
                0 => s.extend(b"0x"),
                1 => s.extend(b"0X"),
                2 => s.push(b'0'),
                _ => {}
            }
            let digits = b"0123456789abcdefABCDEFxzZg9";
            for _ in 0..r.next_u32() % 26 {
                s.push(digits[r.next_u32() as usize % digits.len()]);
            }
            match r.next_u32() % 4 {
                0 => s.extend(b" tail"),
                1 => s.push(0xe9),
                _ => {}
            }
        }
        s.push(0);
        x_put(c, TXT, &s);
        let base = [0u32, 2, 8, 10, 16, 36, 1, 37, 0, 10, 16][r.next_u32() as usize % 11];
        let endp = if r.next_u32() % 5 == 0 { 0 } else { SINK };
        c.bus.write32(SINK, 0x5555_5555);
        c.bus.write32(REENT, 0);
        set_args(c, [REENT, TXT, endp, base, 0]);
    }

    #[test]
    fn strtoul_r_boundary() {
        x_run(x_t_strtoul_r, 0x0041_a840, 500, &|c, r, seed| {
            x_number(c, r, seed)
        });
    }

    #[test]
    fn strtol_r_boundary() {
        x_run(x_t_strtol_r, 0x0041_e7a8, 500, &|c, r, seed| {
            x_number(c, r, seed)
        });
    }

    /// `_setlocale_r`: queries (null locale) for categories 0..3; sets of every name the pool
    /// knows, of names it does not know (rejected: 0), an empty custom name, a one-byte and a
    /// longer one; categories 0 (LC_ALL), 1, 2 (LC_CTYPE: the six-name chain and the
    /// multibyte length) and 3.
    #[test]
    fn setlocale_r_boundary() {
        x_run(x_t_setlocale_r, 0x0041_ea38, 400, &|c, r, _| {
            x_put(c, TXT, b"abcdef\0");
            x_put(c, TXT + 0x20, b"q\0");
            x_put(c, TXT + 0x40, b"\0");
            for (name, text) in [
                (LOCALE_C, "C"),
                (LOCALE_EMPTY, ""),
                (LOCALE_A, "C-JIS"),
                (LOCALE_B, "C-EUCJP"),
                (LOCALE_D, "C-SJIS"),
                (LOCALE_CUR, "C"),
                (LOCALE_PREV, ""),
            ] {
                crate::difftest::put_c_str(c, name, text);
            }
            let names = [
                0u32,
                LOCALE_C,
                LOCALE_EMPTY,
                LOCALE_A,
                LOCALE_B,
                LOCALE_D,
                TXT,
                TXT + 0x20,
                TXT + 0x40,
            ];
            let locale = names[r.next_u32() as usize % names.len()];
            let category = [0u32, 1, 2, 3, 2, 2, 0][r.next_u32() as usize % 7];
            c.bus.write32(REENT + REENT_LOCALE, 0);
            c.bus.write32(REENT + REENT_LOCALE_CAT, 0);
            set_args(c, [REENT, category, locale, 0, 0]);
        });
    }

    /// `__sccl`: classes of 0..6 tokens (members, ranges, a lone `-`, a descending range, a
    /// range into `]`, a high byte and a high range), with and without `^`, closed by `]` or
    /// the end of the string; `]` or `-` first.
    #[test]
    fn sccl_boundary() {
        const TOKENS: [&[u8]; 14] = [
            b"a",
            b"z",
            b"-",
            b"a-f",
            b"0-9",
            b"z-a",
            b"]",
            b"\xe9",
            b"\x80-\x90",
            b"-]",
            b"^",
            b"%",
            b"a-",
            b" ",
        ];
        x_run(x_t_sccl, 0x0041_85d0, 500, &|c, r, _| {
            let mut s: Vec<u8> = Vec::new();
            if r.next_u32() % 3 == 0 {
                s.push(b'^');
            }
            for _ in 0..r.next_u32() % 7 {
                s.extend(TOKENS[r.next_u32() as usize % TOKENS.len()]);
            }
            if r.next_u32() % 3 != 0 {
                s.extend(b"]tail");
            }
            s.push(0);
            x_put(c, TXT, &s);
            for i in 0..0x300u32 {
                c.bus.write8(TAB - 0x80 + i, 0x77);
            }
            set_args(c, [TAB, TXT, 0, 0, 0]);
        });
    }

    /// `__smakebuf`: unbuffered streams (flag 2), a negative fd, `_fstat_r` failing (-1) or
    /// succeeding (0, 5), regular file or not, the `__sseek` method or another or none.
    #[test]
    fn smakebuf_boundary() {
        x_run(a_smakebuf, 0x0041_74b0, 300, &|c, r, _| {
            let flags = [0u16, 0, 0x2, 0x4, 0x8, 0x10][r.next_u32() as usize % 6];
            c.bus.write16(STREAM + FP_FLAGS, flags);
            let fds = [0xffffu16, 3, 3, 0];
            c.bus
                .write16(STREAM + FP_FILE, fds[r.next_u32() as usize % 4]);
            let seeks = [SSEEK, SSEEK, 0x0041_fc50, 0];
            c.bus
                .write32(STREAM + FP_SEEK, seeks[r.next_u32() as usize % 4]);
            c.bus.write32(STREAM + FP_DATA, REENT);
            c.bus.write32(STREAM + FP_BLKSIZE, 0x1234);
            set_args(c, [STREAM, 0, 0, 0, 0]);
        });
    }

    /// `__srefill`: flags of every combination of `__SLBF`/`__SNBF`/`__SRD`/`__SWR`/`__SRW`/
    /// `__SEOF`; no reent in the stream, reent not yet initialised; with and without a buffer;
    /// a pushed-back buffer with and without bytes; `fflush` failing; the read answering a
    /// count, 0, or an error.
    #[test]
    fn srefill_boundary() {
        x_run(x_t_srefill, 0x0041_7648, 600, &|c, r, _| {
            let flags = (r.next_u32() & 0x3f) as u16;
            c.bus.write16(STREAM + FP_FLAGS, flags);
            let data = [REENT, REENT, 0][r.next_u32() as usize % 3];
            c.bus.write32(STREAM + FP_DATA, data);
            c.bus.write32(REENT_PTR, REENT);
            c.bus.write32(REENT + REENT_DIDINIT, r.next_u32() % 2);
            c.bus.write32(
                STREAM + FP_BF_BASE,
                [0, BUF, BUF][r.next_u32() as usize % 3],
            );
            c.bus.write32(
                STREAM + FP_UB_BASE,
                [0, BUF + 0x40][r.next_u32() as usize % 2],
            );
            c.bus
                .write32(STREAM + FP_UR, [0, 3][r.next_u32() as usize % 2]);
            c.bus.write32(STREAM + FP_UP, BUF + 0x44);
            c.bus.write32(STREAM + FP_READ, READ_R);
            c.bus.write32(STREAM + FP_COOKIE, REENT);
            c.bus.write32(STREAM + FP_BF_SIZE, 0x400);
            c.bus.write32(STREAM + FP_P, BUF);
            c.bus.write32(STREAM + FP_R, r.next_u32() % 64);
            let v = edge(r);
            c.bus.write32(ANS, v);
            let f = [0u32, 0, 0, 1][r.next_u32() as usize % 4];
            c.bus.write32(ANS + 4 * 12, f);
            set_args(c, [STREAM, 0, 0, 0, 0]);
        });
    }

    /// `fseek`: whence 0, 1, 2, 3 and -1; the stream without a reent or seek method; reent
    /// initialised or not; append-write streams (flushed first); `__SOFF` set or the cookie
    /// asked for the position (also failing); read and write streams, with pushed-back bytes;
    /// buffer absent; unoptimisable (flags), regular file or not through `__sseek` or another
    /// method, `fstat` failing; the target inside the buffer or not; the cookie failing; the
    /// refill failing or short. (The fixtures are random; the branch coverage is by volume.)
    #[test]
    fn fseek_boundary() {
        x_run(x_t_fseek, 0x0041_7008, 1500, &|c, r, _| {
            let bits = [
                0x4u32, 0x8, 0x10, 0x2, 0x100, 0x400, 0x800, 0x1000, 0x2000, 0x20,
            ];
            let mut flags = 0u32;
            for b in bits {
                if r.next_u32() % 3 == 0 {
                    flags |= b;
                }
            }
            c.bus.write16(STREAM + FP_FLAGS, flags as u16);
            let fds = [0xffffu16, 3, 3];
            c.bus
                .write16(STREAM + FP_FILE, fds[r.next_u32() as usize % 3]);
            let seeks = [SSEEK, SSEEK, SSEEK, 0x0041_fc50, 0];
            c.bus
                .write32(STREAM + FP_SEEK, seeks[r.next_u32() as usize % 5]);
            c.bus.write32(STREAM + FP_COOKIE, REENT);
            let data = [REENT, REENT, 0][r.next_u32() as usize % 3];
            c.bus.write32(STREAM + FP_DATA, data);
            c.bus.write32(REENT_PTR, REENT);
            c.bus
                .write32(REENT + REENT_DIDINIT, [0, 1, 1][r.next_u32() as usize % 3]);
            c.bus.write32(
                STREAM + FP_BF_BASE,
                [0, BUF, BUF][r.next_u32() as usize % 3],
            );
            c.bus.write32(
                STREAM + FP_P,
                [0, BUF + r.next_u32() % 64][r.next_u32() as usize % 2],
            );
            c.bus.write32(STREAM + FP_R, r.next_u32() % 64);
            c.bus.write32(
                STREAM + FP_UB_BASE,
                [0, BUF + 0x80][r.next_u32() as usize % 2],
            );
            c.bus.write32(STREAM + FP_UP, BUF + 0x88);
            c.bus.write32(STREAM + FP_UR, r.next_u32() % 8);
            c.bus.write32(
                STREAM + FP_BLKSIZE,
                [0x400, 0x200, 0, 0x400][r.next_u32() as usize % 4],
            );
            c.bus.write32(STREAM + FP_OFFSET, r.next_u32() % 2000);
            c.bus.write32(STREAM + FP_BF_SIZE, 0x400);
            let lseek = edge(r);
            c.bus.write32(ANS + 4, lseek);
            let flushed = [0u32, 0, 0, 1][r.next_u32() as usize % 4];
            c.bus.write32(ANS + 4 * 12, flushed);
            let whence = [0u32, 1, 2, 3, 0xffff_ffff, 1, 0, 2][r.next_u32() as usize % 8];
            let offset = [0u32, 5, 100, 0xffff_fff0, 0x7fff, 40][r.next_u32() as usize % 6];
            set_args(c, [STREAM, offset, whence, 0, 0]);
            // Compiled callers pass sign-extended ints; the old body compares all 64 bits.
            c.g[A1][0] = offset as i32 as i64 as u64;
            c.g[A2][0] = whence as i32 as i64 as u64;
        });
    }

    // --- List n4-stdio-3 ----------------------------------------------------------------------
    //
    // Fakes added for this list (gated like the ones above): the tty (`libkernl_TtyInit`,
    // `_TtyWrite`, `_TtyRead`), `__getreent`, `__sfmoreglue` (answers a prepared glue block or 0),
    // `_malloc_r` (a prepared buffer or 0) and `vfprintf_FloatToStr` (writes the sign byte of its
    // last argument sometimes, answers a prepared digit string). `__sinit`, `fflush`, `__srefill`,
    // `_fwalk`, the stub `_write`, the `_write_r` method, `vfprintf_BufferedWrite` and the
    // thousands-separator helper are the fakes of the lists above; `memset`, `memcpy`, `memchr`,
    // `strlen`, `localeconv`, `_mbtowc_r`, `__std`, `fread_bcopy` and the soft-double routines
    // run as real code on both sides.

    /// The answers of this list's fakes.
    const ANS3: u32 = DATA + 0x5100;
    /// A prepared glue block (next, count 4, files) and its four free `FILE`s.
    const NEWGLUE: u32 = DATA + 0xc000;
    /// What the `_malloc_r` fake hands out.
    const MALLOC_BUF: u32 = DATA + 0xc400;
    /// Glue blocks and their `FILE` arrays for the `__sfp` fixtures.
    const GLUES: u32 = DATA + 0xd000;
    const FILES: u32 = DATA + 0xd400;
    /// The digit string the `vfprintf_FloatToStr` fake answers.
    const FLT: u32 = DATA + 0xe000;

    fn ans3(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(ANS3 + 4 * i)
    }

    fn n3_tty_init(c: &mut Cpu) {
        let v = ans3(c, 0);
        set_v0(c, v);
    }
    fn n3_tty_write(c: &mut Cpu) {
        let v = ans3(c, 1);
        set_v0(c, v);
    }
    fn n3_tty_read(c: &mut Cpu) {
        let v = ans3(c, 2);
        set_v0(c, v);
    }
    fn n3_getreent(c: &mut Cpu) {
        let v = ans3(c, 3);
        set_v0(c, v);
    }
    fn n3_sfmoreglue(c: &mut Cpu) {
        let v = if ans3(c, 4) & 1 != 0 { NEWGLUE } else { 0 };
        set_v0(c, v);
    }
    fn n3_malloc_r(c: &mut Cpu) {
        let v = if ans3(c, 5) & 1 != 0 { MALLOC_BUF } else { 0 };
        set_v0(c, v);
    }
    fn n3_float_to_str(c: &mut Cpu) {
        let sign = c.g[T0][0] as u32;
        match ans3(c, 6) % 4 {
            1 => c.bus.write8(sign, b'-'),
            2 => c.bus.write8(sign, b'+'),
            _ => {}
        }
        set_v0(c, FLT);
    }

    fake!(fake_n3_tty_init, f_00425260__generated, n3_tty_init);
    fake!(fake_n3_tty_write, f_00425040__generated, n3_tty_write);
    fake!(fake_n3_tty_read, f_00425190__generated, n3_tty_read);
    fake!(fake_n3_getreent, f_00415fb8__generated, n3_getreent);
    fake!(fake_n3_sfmoreglue, f_0041ff98__generated, n3_sfmoreglue);
    fake!(fake_n3_malloc_r, f_0041dbf8__generated, n3_malloc_r);
    fake!(fake_n3_float_to_str, f_0041af88__generated, n3_float_to_str);

    fn n3_install() {
        x_install();
        let slots: [(u32, fn(&mut Cpu)); 7] = [
            (0x0042_5260, fake_n3_tty_init),
            (0x0042_5040, fake_n3_tty_write),
            (0x0042_5190, fake_n3_tty_read),
            (0x0041_5fb8, fake_n3_getreent),
            (0x0041_ff98, fake_n3_sfmoreglue),
            (0x0041_dbf8, fake_n3_malloc_r),
            (0x0041_af88, fake_n3_float_to_str),
        ];
        assert_distinct(&slots);
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// [`x_run`] with the fakes of this list and its answers (`ANS3`).
    fn n3_run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        n3_install();
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x57d3_0000 ^ entry as u64, 0);
                elf_image(c);
                c.pc = entry;
                c.bus.write32(GATE, MAGIC);
                for i in 0..16 {
                    let v = r.next_u32();
                    c.bus.write32(ANS + 4 * i, v);
                }
                for i in 0..8 {
                    let v = r.next_u32();
                    c.bus.write32(ANS3 + 4 * i, v);
                }
                fix(c, &mut r, seed);
            },
            x_map,
            &[],
        );
    }

    store_v0!(n3_t_fflush, a_fflush);
    store_v0!(n3_t_sfmoreglue, a_sfmoreglue);
    store_v0!(n3_t_sfp, a_sfp);
    store_v0!(n3_t_fread, a_fread);
    store_v0!(n3_t_ungetc, a_ungetc);
    store_v0!(n3_o_write, ssx3_game_base::difftest::fakes::deleted_body);
    store_v0!(n3_t_write, a_sys_write);
    store_v0!(n3_o_read, ssx3_game_base::difftest::fakes::deleted_body);
    store_v0!(n3_t_read, a_sys_read);
    store_v0!(n3_t_open, a_sys_open);
    store_v0!(n3_t_close, a_sys_fail);
    store_v0!(n3_t_lseek, a_sys_fail);
    store_v0!(n3_t_vfprintf_r, a_vfprintf_r);

    /// Random bytes over `len` bytes at `at` (stale contents a function must overwrite).
    fn n3_noise(c: &mut Cpu, r: &mut Rng, at: u32, len: u32) {
        for i in 0..len {
            let b = r.next_u32() as u8;
            c.bus.write8(at + i, b);
        }
    }

    /// `fflush`: `fp` 0 (the `_fwalk` of the reent); a stream without a reent (taken from
    /// `_impure_ptr`) or with one not yet initialised (`__sinit`); read-only, line-buffered and
    /// unbuffered streams (no write buffer or room 0); no buffer; a write pointer at, below and
    /// above the buffer; the write method answering counts, 0 and errors (`__SERR`).
    #[test]
    fn fflush_boundary() {
        n3_run(n3_t_fflush, 0x0041_fe30, 700, &|c, r, _| {
            c.bus.write32(REENT_PTR, REENT);
            c.bus.write32(REENT + REENT_DIDINIT, r.next_u32() % 2);
            let wr = if r.next_u32() % 4 != 0 { 0x8 } else { 0 };
            let kind = [0u32, 0, 1, 2, 0x10, 4][r.next_u32() as usize % 6];
            c.bus.write16(STREAM + FP_FLAGS, (wr | kind) as u16);
            let data = [0, REENT][r.next_u32() as usize % 2];
            c.bus.write32(STREAM + FP_DATA, data);
            let base = [0, BUF, BUF, BUF][r.next_u32() as usize % 4];
            c.bus.write32(STREAM + FP_BF_BASE, base);
            let p = match r.next_u32() % 4 {
                0 => BUF,
                1 => BUF - 1 - r.next_u32() % 8,
                _ => BUF + r.next_u32() % 150,
            };
            c.bus.write32(STREAM + FP_P, p);
            c.bus.write32(STREAM + FP_BF_SIZE, 0x400);
            c.bus.write32(STREAM + FP_WRITE, WRITE_R);
            c.bus.write32(STREAM + FP_COOKIE, REENT);
            let a = edge(r);
            c.bus.write32(ANS + 8, a);
            let fp = if r.next_u32() % 8 == 0 { 0 } else { STREAM };
            set_args(c, [fp, 0, 0, 0, 0]);
        });
    }

    /// `std`: a stream full of stale bytes; every word it sets or clears is compared.
    #[test]
    fn std_boundary() {
        n3_run(a_std, 0x0041_ff40, 60, &|c, r, seed| {
            n3_noise(c, r, STREAM, FILE_SIZE);
            let (flags, mut fd) = (r.next_u32() & 0xffff, r.next_u32() & 0xffff);
            if seed % 4 == 0 {
                fd = 0;
            }
            set_args(c, [STREAM, flags, fd, r.next_u32() & 0x00ff_fffc, 0]);
        });
    }

    /// `__sfmoreglue`: sizes 0..6; `_malloc_r` answering a buffer (stale bytes: `memset` clears
    /// them) or 0.
    #[test]
    fn sfmoreglue_boundary() {
        n3_run(n3_t_sfmoreglue, 0x0041_ff98, 200, &|c, r, _| {
            n3_noise(c, r, MALLOC_BUF, 0x300);
            set_args(c, [REENT, r.next_u32() % 7, 0, 0, 0]);
        });
    }

    /// `__sfp`: reent initialised or not (`__sinit`); one to three glue blocks of 0..4 `FILE`s,
    /// each slot free or in use (so the first free slot is anywhere, or none); the list extended
    /// by `__sfmoreglue` (a block of four free `FILE`s) or failing (`ENOMEM`).
    #[test]
    fn sfp_boundary() {
        n3_run(n3_t_sfp, 0x0042_0010, 700, &|c, r, _| {
            c.bus.write32(REENT + REENT_DIDINIT, r.next_u32() % 2);
            // The prepared extension: next 0, four free files.
            c.bus.write32(NEWGLUE, 0);
            c.bus.write32(NEWGLUE + 4, 4);
            c.bus.write32(NEWGLUE + 8, NEWGLUE + 0xc);
            n3_noise(c, r, NEWGLUE + 0xc, 4 * FILE_SIZE);
            for i in 0..4 {
                c.bus.write16(NEWGLUE + 0xc + i * FILE_SIZE + FP_FLAGS, 0);
            }
            let blocks = 1 + r.next_u32() % 3;
            let mut glue = REENT + REENT_GLUE;
            for b in 0..blocks {
                let n = r.next_u32() % 5;
                let files = FILES + 0x200 * b;
                n3_noise(c, r, files, 4 * FILE_SIZE);
                c.bus.write32(glue + 4, n);
                c.bus.write32(glue + 8, files);
                for i in 0..n {
                    let flags = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 0x300
                    };
                    c.bus
                        .write16(files + i * FILE_SIZE + FP_FLAGS, flags as u16);
                }
                if b + 1 < blocks {
                    let next = GLUES + 0x20 * b;
                    c.bus.write32(glue, next);
                    glue = next;
                } else {
                    c.bus.write32(glue, 0);
                }
            }
            set_args(c, [REENT, 0, 0, 0, 0]);
        });
    }

    /// `__sinit`: a reent full of stale bytes; the three stock streams are wired through `std`.
    #[test]
    fn sinit_boundary() {
        n3_run(a_sinit, 0x0042_00f0, 60, &|c, r, _| {
            n3_noise(c, r, REENT, 0x300);
            set_args(c, [REENT, 0, 0, 0, 0]);
        });
    }

    /// `fread_bcopy`: 0..40 bytes, source and destination apart and overlapping both ways (the
    /// forward byte copy repeats pattern bytes).
    #[test]
    fn fread_bcopy_boundary() {
        n3_run(a_fread_bcopy, 0x0042_0228, 300, &|c, r, _| {
            n3_noise(c, r, DST, 0x100);
            let dst = DST + 0x40;
            let src = match r.next_u32() % 4 {
                0 => DST + 0x80,
                1 => dst - 1 - r.next_u32() % 6,
                2 => dst + 1 + r.next_u32() % 6,
                _ => dst,
            };
            set_args(c, [dst, src, r.next_u32() % 41, 0, 0]);
        });
    }

    /// `fread`: size or count 0; a buffered count negative (clamped), smaller or larger than
    /// the request; the request met by one copy or by several refills (the refill fake gives
    /// 1..63 bytes) and cut short by a failing refill (the whole items so far).
    #[test]
    fn fread_boundary() {
        n3_run(n3_t_fread, 0x0042_0260, 900, &|c, r, _| {
            n3_noise(c, r, BUF, 0x600);
            n3_noise(c, r, DST, 0x200);
            let have = match r.next_u32() % 5 {
                0 => 0xffff_ff00,
                1 => 0,
                _ => r.next_u32() % 80,
            };
            c.bus.write32(STREAM + FP_R, have);
            c.bus.write32(STREAM + FP_P, BUF + 0x20);
            c.bus.write32(STREAM + FP_BF_BASE, BUF + 0x100);
            // The refill fake: a count in 1..63, failing one time in four.
            let n = (r.next_u32() & 0x3f) | 1;
            c.bus.write32(ANS + 4 * 14, n);
            let size = [0u32, 1, 1, 2, 4, 8, 3][r.next_u32() as usize % 7];
            let count = [0u32, 1, 5, 20, 33][r.next_u32() as usize % 5];
            set_args(c, [DST, size, count, STREAM, 0]);
        });
    }

    /// `ungetc`: EOF (-1); a stream without a reent, reent not initialised; unreadable streams
    /// (neither read nor read/write); a write stream (flushed first, `fflush` failing or not,
    /// then made a read stream); no buffer, the byte already before the read pointer or not,
    /// the pointer at the buffer start; the pushback buffer in use with room or full (the
    /// message through `_write`).
    #[test]
    fn ungetc_boundary() {
        n3_run(n3_t_ungetc, 0x0042_0378, 1200, &|c, r, _| {
            c.bus.write32(REENT_PTR, REENT);
            c.bus.write32(REENT + REENT_DIDINIT, r.next_u32() % 2);
            let bits = [SRD, SWR, SRW, 0x20, 0x2, 0x400];
            let mut flags = 0u32;
            for b in bits {
                if r.next_u32() % 2 == 0 {
                    flags |= b;
                }
            }
            c.bus.write16(STREAM + FP_FLAGS, flags as u16);
            c.bus
                .write32(STREAM + FP_DATA, [0, REENT][r.next_u32() as usize % 2]);
            c.bus.write32(
                STREAM + FP_BF_BASE,
                [0, BUF, BUF][r.next_u32() as usize % 3],
            );
            let p = [BUF, BUF + 1, BUF + 5][r.next_u32() as usize % 3];
            c.bus.write32(STREAM + FP_P, p);
            c.bus.write8(BUF + 4, 0x41);
            c.bus.write8(BUF, 0x41);
            c.bus.write32(STREAM + FP_R, r.next_u32() % 6);
            c.bus.write32(
                STREAM + FP_UB_BASE,
                [0, 0, BUF + 0x80][r.next_u32() as usize % 3],
            );
            c.bus.write32(STREAM + FP_UB_SIZE, r.next_u32() % 6);
            let f = [0u32, 0, 0, 1][r.next_u32() as usize % 4];
            c.bus.write32(ANS + 4 * 12, f);
            let ch =
                [0x41u32, 0x141, 0, 0x7f, 0xff, 0xffff_ffff, 0x41, 0x42][r.next_u32() as usize % 8];
            set_args(c, [ch, STREAM, 0, 0, 0]);
            // `int` -1 as the compiled caller leaves it.
            c.g[A0][0] = sx(ch);
        });
    }

    /// `_write`: fds 0, 1, 2, 3 and -1; the channel open already (the flag word) or opened on the
    /// way (the init answering 0 or not), the tty write answering anything.
    #[test]
    fn write_boundary() {
        n3_run(n3_t_write, 0x0042_4368, 400, &|c, r, _| {
            c.bus.write32(TTY_OPEN_FLAG, r.next_u32() % 2);
            let fd = [0u32, 1, 2, 3, 0xffff_ffff, 1, 2][r.next_u32() as usize % 7];
            let init = [0u32, 1, 5][r.next_u32() as usize % 3];
            c.bus.write32(ANS3, init);
            set_args(c, [fd, BUF, r.next_u32() % 100, 0, 0]);
            c.g[A0][0] = sx(fd);
        });
    }

    /// `_write` and `_read` stopped inside the tty's init and inside its write or read.
    #[test]
    fn write_read_unwinds() {
        n3_install();
        for (_, typed, entry) in [
            (
                n3_o_write as fn(&mut Cpu),
                n3_t_write as fn(&mut Cpu),
                0x0042_4368,
            ),
            (n3_o_read, n3_t_read, 0x0042_43e8),
        ] {
            fakes::boundary_mapped_unwinding(
                typed,
                120,
                2,
                &|c, seed| {
                    let mut r = fakes::machine(c, seed, 0x57d4_0000 ^ entry as u64, 0);
                    c.pc = entry;
                    c.bus.write32(GATE, MAGIC);
                    c.bus.write32(TTY_OPEN_FLAG, seed / 2 % 2);
                    // The init answers 0 (a failure) or 1 (go on); the tty anything.
                    c.bus.write32(ANS3, (seed / 4 % 3 == 2) as u32);
                    for i in 1..3 {
                        c.bus.write32(ANS3 + 4 * i, r.next_u32());
                    }
                    // Seed 2, an open tty stopped in its write or read: a count of 0 goes there too.
                    let n = if seed == 2 { 0 } else { r.next_u32() % 100 };
                    set_args(c, [seed / 12 % 3, BUF, n, 0, 0]);
                },
                x_map,
                &[],
            );
        }
    }

    /// `_read`: fd 0 (the tty) or others; as `_write`. Seed 0 reads nothing from an open tty.
    #[test]
    fn read_boundary() {
        n3_run(n3_t_read, 0x0042_43e8, 400, &|c, r, seed| {
            c.bus.write32(TTY_OPEN_FLAG, r.next_u32() % 2);
            let fd = [0u32, 0, 0, 1, 2, 3, 0xffff_ffff][r.next_u32() as usize % 7];
            let init = [0u32, 1, 5][r.next_u32() as usize % 3];
            c.bus.write32(ANS3, init);
            set_args(c, [fd, BUF, r.next_u32() % 100, 0, 0]);
            c.g[A0][0] = sx(fd);
            if seed == 0 {
                c.bus.write32(TTY_OPEN_FLAG, 1);
                set_args(c, [0, BUF, 0, 0, 0]);
            }
        });
    }

    /// `_open`: the errno lands in whatever reent `__getreent` answers.
    #[test]
    fn open_boundary() {
        n3_run(n3_t_open, 0x0042_4460, 100, &|c, r, _| {
            let at = [REENT, REENT + 0x100, DATA + 0x3100][r.next_u32() as usize % 3];
            c.bus.write32(ANS3 + 12, at);
            set_args(c, [TEXT, r.next_u32() % 4, 0x1b6, 0, 0]);
        });
    }

    /// `_close` and `_lseek`: always -1.
    #[test]
    fn close_lseek_boundary() {
        n3_run(n3_t_close, 0x0042_4488, 20, &|c, r, _| {
            set_args(c, [r.next_u32(), 0, 0, 0, 0]);
        });
        n3_run(n3_t_lseek, 0x0042_4498, 20, &|c, r, _| {
            set_args(c, [r.next_u32(), r.next_u32(), r.next_u32() % 3, 0, 0]);
        });
    }

    /// One conversion for `_vfprintf_r`: [`conversion`] plus the float conversions (a double
    /// argument), the `L` modifier and `E`.
    fn fconversion(r: &mut Rng, s: &mut Vec<u8>, args: &mut Vec<u64>) {
        s.push(b'%');
        let flags = b"-+ #0'";
        for _ in 0..r.next_u32() % 3 {
            s.push(flags[r.next_u32() as usize % flags.len()]);
        }
        match r.next_u32() % 5 {
            0 => {
                s.push(b'*');
                args.push(edge_small(r));
            }
            1 => s.extend(format!("{}", 1 + r.next_u32() % 40).bytes()),
            _ => {}
        }
        match r.next_u32() % 5 {
            0 => {
                s.extend(b".*");
                args.push(edge_small(r));
            }
            1 => s.extend(format!(".{}", r.next_u32() % 30).bytes()),
            2 => s.push(b'.'),
            _ => {}
        }
        match r.next_u32() % 7 {
            0 => s.push(b'l'),
            1 => s.extend(b"ll"),
            2 => s.push(b'h'),
            3 => s.push(b'q'),
            4 => s.push(b'L'),
            _ => {}
        }
        let convs = b"diouxXcspnDOUkz%eEfgGeEfgG";
        let conv = convs[r.next_u32() as usize % convs.len()];
        s.push(conv);
        match conv {
            b'd' | b'i' | b'o' | b'u' | b'x' | b'X' | b'D' | b'O' | b'U' | b'p' => {
                let v = r.next_u32() as u64 | (r.next_u32() as u64) << 32;
                args.push(match r.next_u32() % 7 {
                    0 => 0,
                    1 => r.next_u32() as u64 % 10,
                    2 => (r.next_u32() % 100_000) as u64,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => (-(r.next_u32() as i64 % 5000)) as u64,
                    5 => 0x8000_0000_0000_0000,
                    _ => v,
                });
            }
            b'e' | b'E' | b'f' | b'g' | b'G' => {
                let pool = [
                    0.0f64,
                    -0.0,
                    1.0,
                    -1.5,
                    123456.789,
                    0.0001,
                    0.00001,
                    1e20,
                    1e-300,
                    f64::INFINITY,
                    f64::NAN,
                    99999.0,
                    100000.0,
                    1e6,
                    -2.5e-7,
                    0.5,
                ];
                args.push(match r.next_u32() % 4 {
                    0 => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                    _ => pool[r.next_u32() as usize % pool.len()].to_bits(),
                });
            }
            b'c' => args.push(0x20 + (r.next_u32() % 90) as u64),
            b's' => args.push(match r.next_u32() % 4 {
                0 => 0,
                n => (STRS + 0x40 * (n - 1)) as u64,
            }),
            b'n' => args.push(SINK as u64),
            _ => {}
        }
    }

    /// The arms of `_vfprintf_r`'s specifier table by character (the others: `FA_OTHER`).
    const FSPEC_ARMS: &[(&[u8], u32)] = &[
        (b" ", FA_SPACE),
        (b"#", FA_HASH),
        (b"'", FA_QUOTE),
        (b"*", FA_STAR),
        (b"-", FA_MINUS),
        (b"+", FA_PLUS),
        (b".", FA_DOT),
        (b"0", FA_ZERO),
        (b"123456789", FA_DIGIT),
        (b"L", FA_LONG_DOUBLE),
        (b"h", FA_SHORT),
        (b"l", FA_LONG),
        (b"q", FA_QUAD),
        (b"c", FA_CHAR),
        (b"D", FA_BIG_D),
        (b"di", FA_D),
        (b"eEfgG", FA_FLOAT),
        (b"n", FA_N),
        (b"O", FA_BIG_O),
        (b"o", FA_O),
        (b"p", FA_P),
        (b"s", FA_S),
        (b"U", FA_BIG_U),
        (b"u", FA_U),
        (b"X", FA_BIG_X),
        (b"x", FA_X),
    ];

    /// `_vfprintf_r` against the old body, as the `_vfiprintf_r` test (string streams of every
    /// room, plain streams with fd 0 and 3, every flag, `*` and digit widths and precisions,
    /// `h l ll q L`, the integer, character, string, pointer and `%n` conversions, unknown
    /// ones, `%` at the end) with floats added: `e E f g G` over a pool of doubles (zeros,
    /// infinity, NaN, powers of ten around the `%g` switch, random bit patterns) and random
    /// precisions; `vfprintf_FloatToStr` answers a digit string and sometimes a sign; the
    /// soft-double compares, `log10` and the int-to-double conversion of `%g` run for real.
    #[test]
    fn vfprintf_r_boundary() {
        n3_run(n3_t_vfprintf_r, 0x0041_b728, 700, &|c, r, seed| {
            put_char_table(
                c,
                FSPEC_TABLE,
                b' ',
                SPEC_COUNT as u32,
                FSPEC_ARMS,
                FA_OTHER,
            );
            let mut s: Vec<u8> = Vec::new();
            let mut args: Vec<u64> = Vec::new();
            for _ in 0..1 + r.next_u32() % 4 {
                if r.next_u32() % 3 == 0 {
                    s.extend(b"lit ");
                }
                fconversion(r, &mut s, &mut args);
            }
            if seed % 13 == 0 {
                s.push(b'%');
            }
            s.push(0);
            for (i, b) in s.iter().enumerate() {
                c.bus.write8(TEXT + i as u32, *b);
            }
            for (i, a) in args.iter().enumerate() {
                c.bus.write64(ARGS + 8 * i as u32, *a);
            }
            for n in 0..3u32 {
                for i in 0..0x30u32 {
                    let b = if i < 11 {
                        b'a' + (i as u8) + n as u8
                    } else {
                        0
                    };
                    c.bus.write8(STRS + 0x40 * n + i, b);
                }
            }
            // The digits the `FloatToStr` fake answers.
            let digits: [&[u8]; 5] = [
                b"3.141593\0",
                b"0.000100\0",
                b"1.5e+10\0",
                b"100\0",
                b"1234567.25\0",
            ];
            let d = digits[r.next_u32() as usize % digits.len()];
            for (i, b) in d.iter().enumerate() {
                c.bus.write8(FLT + i as u32, *b);
            }
            // The stream.
            let room = [0, 1, 5, 30, 300][seed as usize % 5];
            let (flags, fd) = match seed / 5 % 4 {
                0 | 1 => (SSTR as u16, 0u16),
                2 => (0, 0),
                _ => (0x8, 3),
            };
            c.bus.write32(STREAM + FP_P, BUF);
            c.bus.write32(STREAM + FP_W, room);
            c.bus.write16(STREAM + FP_FLAGS, flags);
            c.bus.write16(STREAM + FP_FILE, fd);
            c.bus.write32(STREAM + FP_BF_SIZE, 0x300);
            c.bus.write32(STREAM + FP_DATA, REENT);
            // `_mbtowc_r` sees a single-byte locale.
            c.bus.write32(REENT_PTR, REENT);
            c.bus.write32(REENT + REENT_LOCALE, 0);
            set_args(c, [REENT, STREAM, TEXT, ARGS, 0]);
        });
    }
}
