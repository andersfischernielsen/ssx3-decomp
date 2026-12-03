//! newlib stdio (FILE streams, the `_r` reentrant syscall wrappers, the printf family), native
//! (`docs/plans/single-loop.md`, cluster n4, list `list-n4-stdio-1.txt`).
//!
//! Replaces `__sread`/`__swrite`/`__sseek`/`__sclose`/`__sflags`, `_mbtowc_r`, `vfprintf` (the
//! float/integer dispatcher), `_vfiprintf_r`, `_localeconv_r`, the `_*_r` syscall wrappers,
//! `_fstat`, `_kill`, `_fopen_r`, `_fwalk` and `_printf_r`. Every function is
//! `fn(&mut Cpu, ..) -> R<..>` over typed values; the `a_*` functions are the thin register
//! adapters of [`TYPED`].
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
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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
const LIB_EXIT: u32 = 0x0042_c6e8;
const SFLAGS: u32 = 0x0042_0180;
const SFP: u32 = 0x0042_0010;
const FSEEK: u32 = 0x0041_7008;
const MBTOWC_R: u32 = 0x0041_8958;
const STRLEN: u32 = 0x0041_6810;
const STRCMP: u32 = 0x0041_65a8;
const MEMCPY: u32 = 0x0041_605c;
const MEMCHR: u32 = 0x0041_ec70;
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

/// Run `f` with `size` bytes of guest stack (`sp` is restored): the memory a callee is given
/// pointers into. `f` gets the base of the block.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    c.g[SP][0] = sx((saved as u32).wrapping_sub(size));
    let base = c.g[SP][0] as u32;
    let r = f(c, base);
    c.g[SP][0] = saved;
    r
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
    let got = gcall(c, READ_R, [data, fd, buf, n])?;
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
        gcall(c, LSEEK_R, [data, fd, 0, 2])?;
    }
    let flags = lhu(c, cookie + FP_FLAGS);
    let fd = lh(c, cookie + FP_FILE);
    let data = lw(c, cookie + FP_DATA);
    sh(c, cookie + FP_FLAGS, flags & !SOPT);
    gcall(c, WRITE_R, [data, fd, buf, n])
}

/// `int __sseek(void *cookie, int off, int whence)` (0x417a30): `_lseek_r`; on success store
/// the position and set `SOPT`, on failure clear it; returns what `_lseek_r` returned.
pub fn sseek(c: &mut Cpu, cookie: u32, off: u32, whence: u32) -> R<u32> {
    let data = lw(c, cookie + FP_DATA);
    let fd = lh(c, cookie + FP_FILE);
    let pos = gcall(c, LSEEK_R, [data, fd, off, whence])?;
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
    gcall(c, CLOSE_R, [data, fd])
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

/// Store the decoded character (the old body's sink for a null `pwc` was a stack slot).
fn put_wc(c: &mut Cpu, pwc: u32, v: u32) {
    if pwc != 0 {
        sh(c, pwc, v);
    }
}

/// The C locale (and any locale name shorter than two bytes): one byte per character.
fn single_byte(c: &mut Cpu, pwc: u32, s: u32) -> u32 {
    if s == 0 {
        return 0;
    }
    let b = lbu(c, s);
    put_wc(c, pwc, b);
    (b != 0) as u32
}

/// A two-byte character at `s`: `pwc = s[0] << 8 | s[1]`, 2 bytes.
fn two_bytes(c: &mut Cpu, pwc: u32, s: u32) -> u32 {
    let lead = lbu(c, s);
    let trail = lbu(c, s.wrapping_add(1));
    put_wc(c, pwc, (lead << 8).wrapping_add(trail));
    2
}

/// The JIS shift-sequence class of a byte (the column of the state tables).
fn jis_class(ch: u32) -> u32 {
    // The class of everything else: printable ASCII is 7, the rest 8.
    let other = |ch: u32| {
        let d = ch.wrapping_sub(0x21) as i32 as i64 as u64;
        if 0x5d < d {
            8
        } else {
            7
        }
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
    let minus1 = -1i32 as u32;
    if s != 0 && n == 0 {
        return Ok(minus1);
    }
    let name = lw(c, reent + REENT_LOCALE);
    if name == 0 {
        return Ok(single_byte(c, pwc, s));
    }
    if gcall(c, STRLEN, [name])? < 2 {
        return Ok(single_byte(c, pwc, s));
    }
    let name = lw(c, reent + REENT_LOCALE);
    if gcall(c, STRCMP, [name, LOCALE_SJIS])? == 0 {
        // Shift-JIS: lead 0x81..0x9f or 0xe0..0xef, trail 0x40..0x7e or 0x80..0xfc.
        if s == 0 {
            return Ok(0);
        }
        let lead = lbu(c, s);
        if !((0x81..=0x9f).contains(&lead) || (0xe0..=0xef).contains(&lead)) {
            return Ok(single_byte(c, pwc, s));
        }
        let trail = lbu(c, s.wrapping_add(1));
        if n < 2 {
            return Ok(minus1);
        }
        if (0x40..=0x7e).contains(&trail) || (0x80..=0xfc).contains(&trail) {
            return Ok(two_bytes(c, pwc, s));
        }
        return Ok(minus1);
    }
    let name = lw(c, reent + REENT_LOCALE);
    if gcall(c, STRCMP, [name, LOCALE_EUCJP])? == 0 {
        // EUC-JP: lead and trail both 0xa1..0xfe.
        if s == 0 {
            return Ok(0);
        }
        let lead = lbu(c, s);
        if !(0xa1..=0xfe).contains(&lead) {
            return Ok(single_byte(c, pwc, s));
        }
        let trail = lbu(c, s.wrapping_add(1));
        if n < 2 || !(0xa1..=0xfe).contains(&trail) {
            return Ok(minus1);
        }
        return Ok(two_bytes(c, pwc, s));
    }
    let name = lw(c, reent + REENT_LOCALE);
    if gcall(c, STRCMP, [name, LOCALE_JIS])? != 0 {
        return Ok(single_byte(c, pwc, s));
    }
    // ISO-2022-JP: a table-driven state machine over escape sequences.
    if s == 0 {
        sw(c, state, 0);
        return Ok(1);
    }
    let mut row: u32 = if lw(c, state) == 0 { 0 } else { 3 };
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
                sw(c, state, 0);
                let b = lbu(c, start);
                put_wc(c, pwc, b);
                return Ok(i + 1);
            }
            JIS_TWO_BYTES => {
                sw(c, state, 0);
                two_bytes(c, pwc, start);
                return Ok(i + 1);
            }
            JIS_TWO_BYTES_STATE1 => {
                sw(c, state, 1);
                two_bytes(c, pwc, start);
                return Ok(start.wrapping_sub(s).wrapping_add(2));
            }
            JIS_ADVANCE => start = at.wrapping_add(1),
            JIS_LOOP => {}
            JIS_RESET_ZERO => {
                sw(c, state, 0);
                put_wc(c, pwc, 0);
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
        gcall(c, LIB_EXIT, [sig])?;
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
    with_frame(c, 0x10, |c, oflags| {
        let sflags = gcall(c, SFLAGS, [reent, mode, oflags])?;
        if sflags == 0 {
            return Ok(0);
        }
        let fp = gcall(c, SFP, [reent])?;
        if fp == 0 {
            return Ok(0);
        }
        let open_flags = lw(c, oflags);
        let data = lw(c, fp + FP_DATA);
        let fd = gcall(c, OPEN_R, [data, file, open_flags, 0x1b6])?;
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
            gcall(c, FSEEK, [fp, 0, 2])?;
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
    with_frame(c, 0x40, |c, spill| {
        for (i, v) in va.iter().enumerate() {
            c.sd(spill + 0x10 + 8 * i as u32, *v);
        }
        for (i, f) in fregs.iter().enumerate() {
            sw(c, spill + 4 * i as u32, *f);
        }
        let out = lw(c, reent + REENT_STDOUT);
        gcall(c, VFPRINTF_R, [reent, out, fmt, spill + 0x10])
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
                gcall(c, MEMCPY, [ptr, src, n])?;
            }
            let p = lw(c, fp + FP_P);
            let w = lw(c, fp + FP_W);
            sw(c, fp + FP_P, p.wrapping_add(n));
            sw(c, fp + FP_W, w.wrapping_sub(n));
        } else {
            gcall(c, MEMCPY, [ptr, src, room])?;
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
        gcall(c, BUFFERED_WRITE, [fd, src, n, 0])?;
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
        gcall(c, BUFFERED_WRITE, [fd, 0, 0, 1])?;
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
        if signed {
            c.lh(at)
        } else {
            c.lhu(at)
        }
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
    with_frame(c, FRAME, |c, base| vfiprintf_body(c, base, fp, fmt, ap))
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
                        gcall(c, STRLEN, [s4])?
                    } else {
                        let found = gcall(c, MEMCHR, [s4, 0, prec as u32])?;
                        if found == 0 {
                            prec as u32
                        } else {
                            let l = found.wrapping_sub(s4);
                            if prec < l as i32 {
                                prec as u32
                            } else {
                                l
                            }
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
                    gcall(
                        c,
                        INSERT_THOUSANDS_SEP,
                        [base, s4, base + NUMBUF, base + LEN],
                    )?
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

// --- Register adapters. ------------------------------------------------------------------------

fn a_sread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sread(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_swrite(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = swrite(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_sseek(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sseek(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_sclose(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sclose(c, arg(c, 0));
    done(c, ra, r);
}

fn a_sflags(c: &mut Cpu) {
    let r = sflags(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_mbtowc_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mbtowc_r(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

fn a_vfprintf_dispatch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfprintf_dispatch(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_vfiprintf_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfiprintf_r(c, arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_localeconv_r(c: &mut Cpu) {
    set_ret(c, localeconv_r());
    ret(c);
}

fn a_close_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = close_r(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_fstat_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fstat_r(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_lseek_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lseek_r(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_open_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = open_r(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_read_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = read_r(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_write_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = write_r(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_fstat(c: &mut Cpu) {
    let r = fstat(c, arg(c, 1));
    set_ret(c, r);
    ret(c);
}

fn a_kill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = kill(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_fopen_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fopen_r(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_fwalk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fwalk(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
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

/// The replacements of this unit: (address, register adapter, name).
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
#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{elf_image, Rng, DATA};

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
    macro_rules! fake {
        ($name:ident, $gen:ident, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                ($body)(c);
                c.pc = c.g[RA][0] as u32;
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

    fn install_fakes() {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 18] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041FD10),
                fake_read_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041FC50),
                fake_lseek_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041FDD0),
                fake_write_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041FB98),
                fake_close_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041FCB0),
                fake_open_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00420010),
                fake_sfp,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417008),
                fake_fseek,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C6E8),
                fake_exit,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424488),
                fake_stub_close,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424460),
                fake_stub_open,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004243E8),
                fake_stub_read,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424368),
                fake_stub_write,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424498),
                fake_stub_lseek,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424558),
                fake_stub_fstat,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041B728),
                fake_vfprintf_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041CA70),
                fake_vfiprintf_r,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041C938),
                fake_buffered_write,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041C788),
                fake_thousands,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
        }
    }

    // The old bodies (generated twins) and the typed adapters, each storing `v0` at `RES`.
    store_v0!(o_sread, ssx3_ee::s15::f_00417948__generated);
    store_v0!(t_sread, a_sread);
    store_v0!(o_swrite, ssx3_ee::s15::f_004179b0__generated);
    store_v0!(t_swrite, a_swrite);
    store_v0!(o_sseek, ssx3_ee::s15::f_00417a30__generated);
    store_v0!(t_sseek, a_sseek);
    store_v0!(o_sclose, ssx3_ee::s15::f_00417a98__generated);
    store_v0!(t_sclose, a_sclose);
    store_v0!(o_sflags, ssx3_ee::s15::f_00420180__generated);
    store_v0!(t_sflags, a_sflags);
    store_v0!(o_mbtowc, ssx3_ee::s15::f_00418958__generated);
    store_v0!(t_mbtowc, a_mbtowc_r);
    store_v0!(o_vfprintf, ssx3_ee::s15::f_0041b658__generated);
    store_v0!(t_vfprintf, a_vfprintf_dispatch);
    store_v0!(o_vfiprintf, ssx3_ee::s15::f_0041ca70__generated);
    store_v0!(t_vfiprintf, a_vfiprintf_r);
    store_v0!(o_localeconv, ssx3_ee::s15::f_0041ec08__generated);
    store_v0!(t_localeconv, a_localeconv_r);
    store_v0!(o_close_r, ssx3_ee::s15::f_0041fb98__generated);
    store_v0!(t_close_r, a_close_r);
    store_v0!(o_fstat_r, ssx3_ee::s15::f_0041fbf0__generated);
    store_v0!(t_fstat_r, a_fstat_r);
    store_v0!(o_lseek_r, ssx3_ee::s15::f_0041fc50__generated);
    store_v0!(t_lseek_r, a_lseek_r);
    store_v0!(o_open_r, ssx3_ee::s15::f_0041fcb0__generated);
    store_v0!(t_open_r, a_open_r);
    store_v0!(o_read_r, ssx3_ee::s15::f_0041fd10__generated);
    store_v0!(t_read_r, a_read_r);
    store_v0!(o_write_r, ssx3_ee::s15::f_0041fdd0__generated);
    store_v0!(t_write_r, a_write_r);
    store_v0!(o_fstat, ssx3_ee::s15::f_00424558__generated);
    store_v0!(t_fstat, a_fstat);
    store_v0!(o_kill, ssx3_ee::s15::f_00424578__generated);
    store_v0!(t_kill, a_kill);
    store_v0!(o_fopen_r, ssx3_ee::s15::f_00416eb0__generated);
    store_v0!(t_fopen_r, a_fopen_r);
    store_v0!(o_fwalk, ssx3_ee::s15::f_00417418__generated);
    store_v0!(t_fwalk, a_fwalk);
    store_v0!(o_printf_r, ssx3_ee::s15::f_00417578__generated);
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
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        install_fakes();
        fakes::boundary_mapped(
            old,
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
        run(o_sread, t_sread, 0x0041_7948, SEEDS, &|c, r, _| {
            file(c, r);
            let a = edge(r);
            c.bus.write32(ANS, a);
            set_args(c, [STREAM, BUF, r.next_u32() % 64, 0, 0]);
        });
    }

    /// `__swrite`: append mode (a seek first) or not, `SOPT` set or clear, any write result.
    #[test]
    fn swrite_boundary() {
        run(o_swrite, t_swrite, 0x0041_79b0, SEEDS, &|c, r, _| {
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
        run(o_sseek, t_sseek, 0x0041_7a30, SEEDS, &|c, r, _| {
            file(c, r);
            let a = edge(r);
            c.bus.write32(ANS + 4, a);
            set_args(c, [STREAM, r.next_u32() % 1000, r.next_u32() % 3, 0, 0]);
        });
    }

    #[test]
    fn sclose_boundary() {
        run(o_sclose, t_sclose, 0x0041_7a98, SEEDS, &|c, r, _| {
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
        run(o_sflags, t_sflags, 0x0042_0180, 40, &|c, _r, seed| {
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
        run(o_localeconv, t_localeconv, 0x0041_ec08, 4, &|c, _r, _| {
            set_args(c, [REENT, 0, 0, 0, 0]);
        });
    }

    #[test]
    fn fstat_boundary() {
        run(o_fstat, t_fstat, 0x0042_4558, 16, &|c, r, _| {
            for i in 0..0x60 {
                c.bus.write8(STREAM + i, r.next_u32() as u8);
            }
            set_args(c, [r.next_u32() % 5, STREAM, 0, 0, 0]);
        });
    }

    /// Pid 1 calls `_exit` (faked, it returns); any other pid just returns 0.
    #[test]
    fn kill_boundary() {
        run(o_kill, t_kill, 0x0042_4578, 40, &|c, r, seed| {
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
                run($old, $typed, $entry, SEEDS, &|c, r, _| {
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
        run(o_fopen_r, t_fopen_r, 0x0041_6eb0, SEEDS, &|c, r, seed| {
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
        run(o_fwalk, t_fwalk, 0x0041_7418, SEEDS, &|c, r, _| {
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
        run(o_printf_r, t_printf_r, 0x0041_7578, SEEDS, &|c, r, _| {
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
        run(o_vfprintf, t_vfprintf, 0x0041_b658, 300, &|c, r, seed| {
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
        run(o_mbtowc, t_mbtowc, 0x0041_8958, 600, &|c, r, seed| {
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
        run(o_vfiprintf, t_vfiprintf, 0x0041_ca70, 400, &|c, r, seed| {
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
}
