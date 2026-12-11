//! `src/lib/libc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::lib::gcc::frame_ld;
pub(crate) use crate::game::lib::gcc::frame_sd;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (address, readable alias in the generated shard).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `size_t strlen(const char*)` (`a0` in, `v0` out).
    pub const STRLEN: Callee = Callee {
        addr: 0x0041_6810,
        f: ee::s15::strlen,
    };

    /// `int strcmp(const char*, const char*)` (`a0`, `a1` in, `v0` out).
    pub const STRCMP: Callee = Callee {
        addr: 0x0041_65a8,
        f: ee::s15::strcmp,
    };

    /// Copies a literal run / a padding chunk into the output buffer.
    pub const MEMCPY: Callee = Callee {
        addr: 0x0041_605c,
        f: ee::s15::memcpy,
    };

    pub const UDIVDI3: Callee = Callee {
        addr: 0x0041_1538,
        f: ee::s15::__udivdi3,
    };

    #[cfg(test)]
    pub(crate) use crate::game::lib::gcc::FLOATDIDF;

    #[cfg(test)]
    pub(crate) use crate::game::lib::gcc::IEEE_LOG_DIVDF3 as DIVDF3;

    pub(crate) use crate::game::misc::callee::CMPDF2;
    pub(crate) use crate::game::misc::callee::DTOA_R;

    pub(crate) use crate::game::misc::callee::FFLUSH;

    pub(crate) use crate::game::misc::callee::FWALK;

    pub(crate) use crate::game::misc::callee::MALLOC_R;

    pub(crate) use crate::game::misc::callee::MEMSET;
    pub(crate) use crate::game::misc::callee::MPREC_LOG10;
    pub(crate) use crate::game::misc::callee::PRINT_E;
    pub(crate) use crate::game::misc::callee::REALLOC_R;

    pub(crate) use crate::game::misc::callee::SINIT;

    pub(crate) use crate::game::misc::callee::STRCPY;

    pub(crate) use crate::game::misc::callee::SUBDF3;

    pub(crate) use crate::game::misc::libm_wrap::GETREENT;

    /// `void libkernl_TtyInit(void)` (0x425260): opens the tty channel.
    pub const TTY_INIT: Callee = Callee {
        addr: 0x0042_5260,
        f: ee::s15::libkernl_TtyInit,
    };

    /// `int libkernl_TtyWrite(int fd, const void *buf)` (0x425040).
    pub const TTY_WRITE: Callee = Callee {
        addr: 0x0042_5040,
        f: ee::s15::libkernl_TtyWrite,
    };

    /// `int libkernl_TtyRead(int fd, void *buf)` (0x425190).
    pub const TTY_READ: Callee = Callee {
        addr: 0x0042_5190,
        f: ee::s15::libkernl_TtyRead,
    };

    /// `void _Bfree(reent*, Bigint*)`: back onto the reent's free list.
    #[cfg(test)]
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_BFREE as BFREE;

    /// `Bigint* __multadd(reent*, Bigint* b, int m, int a)`: `b * m + a`.
    #[cfg(test)]
    pub const MULTADD: Callee = Callee {
        addr: 0x0042_05f0,
        f: ee::s15::__multadd,
    };

    /// `Bigint* __lshift(reent*, Bigint* b, int k)`: `b << k`.
    #[cfg(test)]
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_LSHIFT as LSHIFT;

    /// `Bigint* __mdiff(reent*, Bigint* a, Bigint* b)`: `|a - b|`, sign set.
    #[cfg(test)]
    pub(crate) use crate::game::seg::seg_316fb8::STRTOD_MDIFF as MDIFF;

    /// `int quorem(Bigint* b, Bigint* S)`: the next decimal digit of `b / S`.
    #[cfg(test)]
    pub const QUOREM: Callee = Callee {
        addr: 0x0042_2560,
        f: ee::s15::quorem,
    };
}

// ---------------------------------------------------------------------------
// Block labels. The generated body dispatches on `pc`, so these are the
// names the arms answer to (the original jumps between them with a computed
// jump, and the event checks resume at `MINUS1` and `JIS_NEXT_BYTE`).

pub(crate) mod l {}

// ---------------------------------------------------------------------------
// Date / time.

// ---------------------------------------------------------------------------
// Leaves.

// ---------------------------------------------------------------------------
// Reentrant (newlib `_r`) I/O wrappers. Each shifts the arguments (dropping
// the leading `struct _reent *`), clears the reent errno at 0x4a5bb8, calls
// the underlying syscall stub and, when that returns -1, copies the errno
// into `*reent`.

// ---------------------------------------------------------------------------
// The game image's locale names and C-JIS tables.

/// `"C-SJIS"`.
pub const LOCALE_SJIS: u32 = 0x0049_a200;

/// `"C-EUCJP"`.
pub const LOCALE_EUCJP: u32 = 0x0049_a208;

/// `"C-JIS"`.
pub const LOCALE_JIS: u32 = 0x0049_a210;

/// `[state][class]` action index table (`0x450000 + 0x4af8`, indexed at
/// `+0x24` by the class and by `state * 9 * 4`).
pub const JIS_ACTIONS: u32 = 0x0045_4af8;

/// `[state][class]` next-state table (`0x450000 + 0x4948`, same indexing).
pub const JIS_STATES: u32 = 0x0045_4948;

// ---------------------------------------------------------------------------
// Format flags (the original keeps them in `s2`; the bit numbers are this
// build's, not upstream newlib's).

// '#'  alternate form (0x/0X/leading 0)

// internal: the base prefix is to be emitted

// '-'  left justify

// 'l'  long

// 'll', 'q'  long long

// 'h'  short

// '0'  pad with zeroes (dropped when a
//      precision is given)

// '\'' insert thousands separators

/// The specifier jump table (`0x450000 - 0x59e0`, 89 entries, `' '`..`'x'`),
/// listing the arm each conversion character reaches:
///
/// ```text
/// ' '       0x41cc14   '+'       0x41cc5c   'p'       0x41ce68
/// '#'       0x41cc2c   '.'       0x41cc68   's'       0x41ce8c
/// '\''      0x41cc34   '0'       0x41ccdc   'U'       0x41ceec
/// '*'       0x41cc3c   '1'..'9'  0x41cce4   'u'       0x41cef0
/// '-'       0x41cc54   'h'       0x41cd18   'X'       0x41cf30
/// 'l'       0x41cd20   'q'       0x41cd34   'x'       0x41cf3c
/// 'c'       0x41cd3c   'D'       0x41cd68   anything  0x41d134
/// 'd', 'i'  0x41cd6c   'n'       0x41cdbc
/// 'O'       0x41ce24   'o'       0x41ce28
/// ```

// ---------------------------------------------------------------------------
// Frame slots of the original (offsets from `sp`, see the module docs).

// digits are built backwards from here

// "0x"/"0X"/"0" prefix (2 bytes)

// wchar_t converted from the format

// sign character: '-', '+', ' ' or 0

// mbstate_t for _mbtowc_r

// length of the digits / string to write

// characters written so far

// field width (0 when absent)

// precision (-1 when absent)

// width of the whole field (digits + sign/prefix)

// digit table of a hex conversion

// &WC

// &MBSTATE

// flags & LEFT, saved for the padding writer

// ---------------------------------------------------------------------------
// _fpadd_parts_f (0x004130f8)

/// `char *_gcvt(reent *r, double v, int ndigits, char *buf)` (0x421b98):
/// format `v` with `ndigits` significant digits into `buf` (like `%g`),
/// returning `buf`. Handles sign, zero, huge (via `print_e`), and the
/// `_dtoa_r` digit path with trailing-zero and alternate-form fixups.
pub fn _gcvt(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.g[T0][0] = sx((c.g[T0][0] as u32) << 24);
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S0][0] = c.g[A3][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S2][0] = c.g[A1][0];
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = 0u64;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S4][0] = c.g[A0][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = c.g[A2][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = c.g[S0][0];
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S6][0] = c.g[T1][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        c.g[S7][0] = sx(((c.g[T0][0] as u32) as i32 >> 24) as u32);
        // Sign: negate negatives, remember via the `S7` flag path below.
        c.g[A0][0] = c.g[S2][0];
        c.g[RA][0] = sx(0x0042_1bf0);
        c.g[A1][0] = c.g[S3][0];
        callee::CMPDF2.call(c, 0x0042_1bf0)?;
        c.g[A1][0] = c.g[S3][0];
        if (c.g[V0][0] as i64) < 0 {
            c.cycles += 5;
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x0042_1c04);
            c.g[A0][0] = c.g[S3][0];
            callee::SUBDF3.call(c, 0x0042_1c04)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S3][0];
        }
        // Zero check.
        c.cycles += 4;
        c.g[RA][0] = sx(0x0042_1c14);
        c.g[A0][0] = c.g[S2][0];
        callee::CMPDF2.call(c, 0x0042_1c14)?;
        let nonzero = c.g[V0][0] != 0u64;
        c.g[V0][0] = 0x30;
        if !nonzero {
            // Zero: `"0"` + NUL.
            c.cycles += 3;
            c.sb((c.g[S5][0] as u32).wrapping_add(0x1), 0u64);
            c.sb(c.g[S5][0] as u32, c.g[V0][0]);
            c.cycles += 1;
            c.g[V0][0] = c.g[S5][0];
        } else {
            // Nonzero: huge magnitudes go through `print_e`.
            let mut via_e = false;
            c.cycles += 11;
            c.g[A1][0] = 0xfc68;
            c.g[A1][0] <<= 16;
            c.g[A1][0] |= 0xdb8b;
            c.g[A1][0] <<= 16;
            c.g[A1][0] |= 0xac71;
            c.g[A1][0] <<= 14;
            c.g[A1][0] |= 0x32d;
            c.g[RA][0] = sx(0x0042_1c4c);
            c.g[A0][0] = c.g[S2][0];
            callee::CMPDF2.call(c, 0x0042_1c4c)?;
            c.g[A0][0] = c.g[S4][0];
            if (c.g[V0][0] as i64) <= 0 {
                via_e = true;
            } else {
                c.cycles += 7;
                c.g[RA][0] = sx(0x0042_1c5c);
                c.g[A0][0] = c.g[S1][0];
                callee::MPREC_LOG10.call(c, 0x0042_1c5c)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x0042_1c68);
                c.g[A0][0] = c.g[S2][0];
                callee::CMPDF2.call(c, 0x0042_1c68)?;
                c.g[A0][0] = c.g[S4][0];
                if (c.g[V0][0] as i64) >= 0 {
                    via_e = true;
                }
            }
            if via_e {
                // `print_e` path: exponent form into the buffer.
                c.cycles += 8;
                c.g[A2][0] = c.g[S2][0];
                c.g[A3][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                c.g[T0][0] = c.g[S7][0];
                c.g[T1][0] = c.g[S6][0];
                c.g[RA][0] = sx(0x0042_1c88);
                c.g[A1][0] = c.g[S5][0];
                callee::PRINT_E.call(c, 0x0042_1c88)?;
                c.g[V0][0] = c.g[S5][0];
            } else {
                // `dtoa` digits path.
                c.cycles += 6;
                c.g[A1][0] = 0xffc0;
                c.g[A1][0] <<= 46;
                c.g[RA][0] = sx(0x0042_1ca0);
                c.g[A0][0] = c.g[S2][0];
                callee::CMPDF2.call(c, 0x0042_1ca0)?;
                c.g[A1][0] = c.g[S2][0];
                if (c.g[V0][0] as i64) >= 0 {
                    // At least 1: `ndigits` significant digits, mode 2.
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = 0x2;
                } else {
                    // Below 1: `ndigits` digits after the point, mode 3.
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = 0x3;
                }
                c.cycles += 10;
                c.g[A3][0] = c.g[S1][0];
                c.g[T0][0] = c.g[SP][0];
                c.g[T1][0] = c.g[SP][0] | 0x4;
                c.g[RA][0] = sx(0x0042_1cd0);
                c.g[T2][0] = c.g[SP][0] | 0x8;
                callee::DTOA_R.call(c, 0x0042_1cd0)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                c.g[V0][0] = 0x270f;
                if c.g[V1][0] == c.g[V0][0] {
                    // `Infinity`: copy the whole word.
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0042_1cec);
                    c.g[A0][0] = c.g[S0][0];
                    callee::STRCPY.call(c, 0x0042_1cec)?;
                    c.g[V0][0] = c.g[S0][0];
                } else {
                    // Classify the first digit.
                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                    c.cycles += 2;
                    c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                    // Empty digits go straight to the length check; a
                    // nonpositive decpt skips the copy loop entirely.
                    let mut check_len = c.g[V0][0] == 0;
                    if c.g[V0][0] != 0 {
                        c.cycles += 2;
                        if (c.g[V1][0] as i64) > 0 {
                            // Leading digit before the point.
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, c.g[A0][0]);
                            // Copy digits, one per byte.
                            loop {
                                c.cycles += 9;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                c.g[A0][0] = c.lbu(c.g[A1][0] as u32);
                                if c.g[V0][0] == 0 {
                                    break;
                                }
                                c.cycles += 2;
                                if (c.g[V1][0] as i64) <= 0 {
                                    break;
                                }
                                c.sb(c.g[S0][0] as u32, c.g[A0][0]);
                                if back_edge_unwinds(c, 0x0042_1d08) {
                                    return Ok(());
                                }
                            }
                            check_len = true;
                        }
                    }
                    // Zero-fill while the point is still ahead. Gen `0x421d40`
                    // skips the loop when `S1 <= 0` and `0x421d68` leaves
                    // it as soon as `S1 <= 0` again.
                    if check_len {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        if (c.g[V0][0] as i64) > 0 {
                            c.cycles += 2;
                            if (c.g[S1][0] as i64) > 0 {
                                c.cycles += 2;
                                c.g[V1][0] = 0x30;
                                c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                loop {
                                    c.cycles += 6;
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                                    if (c.g[V0][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                    if back_edge_unwinds(c, 0x0042_1d50) {
                                        return Ok(());
                                    }
                                }
                            }
                        }
                    }
                    // Close the `check_len` length check: point and
                    // fraction, unless suppressed entirely.
                    c.cycles += 2;
                    let mut tail_done = false;
                    if c.g[S6][0] == 0 {
                        // No alternate form: end here if no digits follow.
                        c.cycles += 3;
                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                        if c.g[V0][0] == 0 {
                            c.sb(c.g[S0][0] as u32, 0u64);
                            c.cycles += 1;
                            c.g[V0][0] = c.g[S5][0];
                            tail_done = true;
                        }
                    }
                    if !tail_done {
                        // Emit `.`, then the fraction digits.
                        c.cycles += 2;
                        c.g[V0][0] = 0x2e;
                        if c.g[S0][0] == c.g[S5][0] {
                            c.cycles += 4;
                            c.g[V0][0] = 0x30;
                            c.g[S0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                            c.sb(c.g[S5][0] as u32, c.g[V0][0]);
                            c.g[V0][0] = 0x2e;
                        }
                        c.cycles += 4;
                        c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                        if (c.g[V0][0] as i64) >= 0 {
                            // Nonnegative decpt: copy significant digits.
                            loop {
                                c.cycles += 1;
                                c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                c.cycles += 2;
                                c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                if c.g[V0][0] == 0 {
                                    break;
                                }
                                c.cycles += 2;
                                if (c.g[S1][0] as i64) <= 0 {
                                    break;
                                }
                                c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                if back_edge_unwinds(c, 0x0042_1de0) {
                                    return Ok(());
                                }
                                c.cycles += 3;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                            }
                        } else {
                            // Negative decpt: zero-fill, then significant digits.
                            c.cycles += 2;
                            c.g[V1][0] = 0x30;
                            if (c.g[S1][0] as i64) > 0 {
                                c.cycles += 1;
                                c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                let mut to_dec = false;
                                loop {
                                    c.cycles += 6;
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                                    if (c.g[V0][0] as i64) >= 0 {
                                        to_dec = true;
                                        break;
                                    }
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                    if back_edge_unwinds(c, 0x0042_1db8) {
                                        return Ok(());
                                    }
                                }
                                if to_dec {
                                    loop {
                                        c.cycles += 1;
                                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                        c.cycles += 2;
                                        c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                        if c.g[V0][0] == 0 {
                                            break;
                                        }
                                        c.cycles += 2;
                                        if (c.g[S1][0] as i64) <= 0 {
                                            break;
                                        }
                                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                        if back_edge_unwinds(c, 0x0042_1de0) {
                                            return Ok(());
                                        }
                                        c.cycles += 3;
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    }
                                } else {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                    loop {
                                        c.cycles += 2;
                                        c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                        if c.g[V0][0] == 0 {
                                            break;
                                        }
                                        c.cycles += 2;
                                        if (c.g[S1][0] as i64) <= 0 {
                                            break;
                                        }
                                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                        if back_edge_unwinds(c, 0x0042_1de0) {
                                            return Ok(());
                                        }
                                        c.cycles += 3;
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                        c.cycles += 1;
                                        c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                    }
                                }
                            } else {
                                // No fraction digits wanted: straight on.
                                loop {
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lb(c.g[A1][0] as u32);
                                    c.cycles += 2;
                                    c.g[V1][0] = c.lbu(c.g[A1][0] as u32);
                                    if c.g[V0][0] == 0 {
                                        break;
                                    }
                                    c.cycles += 2;
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                                    if back_edge_unwinds(c, 0x0042_1de0) {
                                        return Ok(());
                                    }
                                    c.cycles += 3;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                }
                            }
                        }
                        // Trailing `'0'` fill unless suppressed.
                        c.cycles += 2;
                        if c.g[S6][0] == 0 {
                            c.sb(c.g[S0][0] as u32, 0u64);
                        } else {
                            c.cycles += 2;
                            c.g[V0][0] = 0x30;
                            if (c.g[S1][0] as i64) > 0 {
                                loop {
                                    c.cycles += 7;
                                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    if (c.g[S1][0] as i64) <= 0 {
                                        break;
                                    }
                                    if back_edge_unwinds(c, 0x0042_1e10) {
                                        return Ok(());
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.sb(c.g[S0][0] as u32, 0u64);
                        }
                        c.cycles += 1;
                        c.g[V0][0] = c.g[S5][0];
                    }
                }
            }
        }
        c.cycles += 11;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = ra;
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// memmove / strcat / strncat
// ---------------------------------------------------------------------------

/// `int fseek(FILE *fp, long offset, int whence)` (0x417008): reposition
/// a stream. `whence` 0/1/2 with a working seek cookie get past
/// validation; anything else fails with `EINVAL`. The position math
/// discounts the buffered but unread bytes, then the cookie seeks.
pub fn fseek(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x100));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[S0][0] = c.g[A0][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S4][0] = c.g[A2][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        c.g[S6][0] = c.g[A1][0];
        if c.g[V0][0] == 0 {
            c.cycles += 3;
            c.g[V0][0] = 0x450000;
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x54), c.g[V1][0]);
        }
        c.cycles += 4;
        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
        if c.g[V0][0] == 0 {
            c.cycles += 3;
            c.g[RA][0] = sx(0x0041_7068);
            callee::SINIT.call(c, 0x0041_7068)?;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
        } else {
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
        }
        c.cycles += 4;
        c.g[V1][0] = 0x108;
        c.g[V0][0] &= 0x108;
        c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x54));
        if c.g[V0][0] == c.g[V1][0] {
            c.cycles += 2;
            c.g[RA][0] = sx(0x0041_7084);
            c.g[A0][0] = c.g[S0][0];
            callee::FFLUSH.call(c, 0x0041_7084)?;
        }
        c.cycles += 3;
        c.g[S5][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x28));
        c.g[V0][0] = 0x1;
        if c.g[S5][0] == 0 {
            // No seek cookie: `EINVAL` (0x1d). Generated 0x417090 falls
            // into 0x41716c, which sets `v0 = -1` before the shared tail.
            c.cycles += 2;
            c.g[V1][0] = 0x1d;
            c.cycles += 1;
            c.g[V0][0] = 0xffffffffffffffff;
            crate::game::misc::fseek_fail(c);
            return Ok(());
        }
        c.cycles += 2;
        let seek_cur = c.g[S4][0] == c.g[V0][0];
        c.g[V0][0] = ((c.g[S4][0] as i64) < 2i64) as u64;
        if !seek_cur {
            // 0x4170a0 validates the range first.
            c.cycles += 2;
            let above_one = c.g[V0][0] == 0u64;
            // Delay slot of the range check: `V0 = 2` on both paths.
            c.g[V0][0] = 0x2;
            if above_one {
                // `whence` above 1: 2 continues below, anything else fails.
                c.cycles += 2;
                c.g[V1][0] = 0x16;
                if c.g[S4][0] == c.g[V0][0] {
                    // `whence` 2: reset the known-position flag, then join
                    // the positioned tail.
                    c.cycles += 3;
                    c.g[S7][0] = 0u64;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    crate::game::misc::fseek_positioned(c)?;
                    return Ok(());
                }
                // Above `SEEK_END`: `EINVAL`.
                c.cycles += 2;
                c.g[V0][0] = 0xffffffffffffffff;
                crate::game::misc::fseek_fail(c);
                return Ok(());
            }
            // `whence` below 2 but not `SEEK_CUR`: 0 continues below,
            // anything else fails.
            c.cycles += 2;
            c.g[V1][0] = 0x16;
            if c.g[S4][0] == 0 {
                // `whence` 0: reset the known-position flag, then join the
                // positioned tail.
                c.cycles += 3;
                c.g[S7][0] = 0u64;
                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                crate::game::misc::fseek_positioned(c)?;
                return Ok(());
            }
            // Negative `whence`: `EINVAL`.
            c.cycles += 2;
            c.g[V0][0] = 0xffffffffffffffff;
            crate::game::misc::fseek_fail(c);
            return Ok(());
        }
        // `whence == SEEK_CUR` from here.
        c.cycles += 6;
        c.g[RA][0] = sx(0x0041_70d0);
        c.g[A0][0] = c.g[S0][0];
        callee::FFLUSH.call(c, 0x0041_70d0)?;
        c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[V1][0] &= 0x1000;
        if c.g[V1][0] != 0 {
            c.cycles += 1;
            c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
            c.g[S2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
        } else {
            c.cycles += 8;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
            c.g[A1][0] = 0u64;
            let seek = c.g[S5][0] as u32;
            c.g[RA][0] = sx(0x0041_70f0);
            c.g[A2][0] = 0x1;
            call::call_ptr(c, seek, 0x0041_70f0)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V0][0] = 0xffffffffffffffff;
            if c.g[S2][0] == c.g[V0][0] {
                // Cookie reports failure.
                c.cycles += 2;
                c.g[V0][0] = 0xffffffffffffffff;
                c.cycles += 11;
                crate::game::misc::finish_fseek(c);
                return Ok(());
            }
            c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xc));
        }
        c.cycles += 3;
        c.g[V0][0] = c.g[V1][0] & 0x4;
        c.g[V0][0] = c.g[V1][0] & 0x8;
        if c.g[V1][0] & 0x4 == 0 {
            c.cycles += 2;
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            if c.g[V0][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                let present = c.g[V0][0] != 0u64;
                // Delay slot of the check below: computed on both paths.
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A2][0] as u32));
                if present {
                    c.cycles += 1;
                    c.g[S2][0] = c.g[S2][0].wrapping_add(c.g[V0][0]);
                }
            }
        } else {
            c.cycles += 5;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
            c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            if c.g[V1][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                c.g[S2][0] = c.g[S2][0].wrapping_sub(c.g[V0][0]);
            }
        }
        c.cycles += 4;
        c.g[S6][0] = c.g[S6][0].wrapping_add(c.g[S2][0]);
        c.g[S4][0] = 0u64;
        c.g[S7][0] = 0x1;
        crate::game::misc::fseek_positioned(c)?;
        Ok(())
    });
}

/// `int fflush(FILE *fp)` (0x41fe30): flush `fp`, or every file via
/// `_fwalk` when `fp` is NULL. Returns 0, or EOF when the write fails.
pub fn fflush(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S1][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        if c.g[S1][0] == 0 {
            // Flush every file.
            c.cycles += 7;
            c.g[V0][0] = 0x450000;
            c.g[A1][0] = sx(0x420000u32.wrapping_sub(0x1d0));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
            c.g[RA][0] = sx(0x0041_fe60);
            callee::FWALK.call(c, 0x0041_fe60)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        } else {
            // Flush one file: wire its reent, then its write buffer.
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            if c.g[V0][0] == 0 {
                c.cycles += 5;
                c.g[V0][0] = 0x450000;
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4944));
                c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V1][0]);
            }
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0041_fe9c);
                callee::SINIT.call(c, 0x0041_fe9c)?;
            } else {
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
            }
            c.g[V1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0xc));
            c.cycles += 3;
            c.g[V0][0] = 0u64;
            if c.g[V1][0] & 0x8 == 0 {
                // Nothing buffered for writing.
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
            } else {
                c.cycles += 3;
                c.g[S2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                if c.g[S2][0] == 0 {
                    // Nothing to write: short epilogue (no `ff24`).
                    c.cycles += 2;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] &= 0x3;
                    c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                    c.g[A0][0] = 0u64;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S2][0] as u32));
                    if c.g[V1][0] == 0 {
                        c.cycles += 1;
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    }
                    c.cycles += 2;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    let mut failed = false;
                    if (c.g[S0][0] as i64) > 0 {
                        c.cycles += 1;
                        loop {
                            c.cycles += 8;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                            c.g[A1][0] = c.g[S2][0];
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                            c.g[A2][0] = c.g[S0][0];
                            let target = c.g[V0][0] as u32;
                            call::call_ptr(c, target, 0x0041_ff0c)?;
                            c.g[V1][0] = c.g[V0][0];
                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                            if (c.g[V1][0] as i64) > 0 {
                                c.cycles += 2;
                                c.g[S2][0] =
                                    sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                if (c.g[S0][0] as i64) > 0 {
                                    if back_edge_unwinds(c, 0x0041_fef8) {
                                        return Ok(());
                                    }
                                    continue;
                                }
                                break;
                            }
                            if back_edge_unwinds(c, 0x0041_fec0) {
                                return Ok(());
                            }
                            // Write error: mark `__SERR`, return EOF.
                            c.cycles += 5;
                            c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V0][0] = 0xffffffffffffffff;
                            c.g[V1][0] |= 0x40;
                            c.sh((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                            failed = true;
                            break;
                        }
                    }
                    if !failed {
                        c.cycles += 1;
                        c.g[V0][0] = 0u64;
                    }
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                }
            }
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    });
}

/// `FILE *std(FILE *fp, int flags, int fd, reent *r)` (0x41ff40): wire a
/// stock `FILE` (`stdin`/`stdout`/`stderr` shape) at `fp`.
pub fn std(c: &mut Cpu) {
    c.cycles += 22;
    c.g[V0][0] = sx(0x410000u32.wrapping_add(0x7948));
    c.g[V1][0] = sx(0x410000u32.wrapping_add(0x79b0));
    c.g[T0][0] = sx(0x410000u32.wrapping_add(0x7a30));
    c.g[T1][0] = sx(0x410000u32.wrapping_add(0x7a98));
    c.sw((c.g[A0][0] as u32).wrapping_add(0x54), c.g[A3][0]);
    c.sh((c.g[A0][0] as u32).wrapping_add(0xc), c.g[A1][0]);
    c.sh((c.g[A0][0] as u32).wrapping_add(0xe), c.g[A2][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x20), c.g[V0][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x24), c.g[V1][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x28), c.g[T0][0]);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x2c), c.g[T1][0]);
    c.sw(c.g[A0][0] as u32, 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x10), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x18), 0u64);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
    abi::ret(c);
}

/// `struct __sFileExt *__sfmoreglue(reent *r, int n)` (0x41ff98):
/// allocate a glue block with `n` more `FILE`s. Returns the block, or
/// NULL when the allocation fails.
pub fn sfmoreglue(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.g[V0][0] = 0x58;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S1][0] = c.g[A1][0];
        c.mult(0, 18, 17, 2);
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x0041_ffc0);
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xc));
        callee::MALLOC_R.call(c, 0x0041_ffc0)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        if c.g[S0][0] == 0 {
            c.cycles += 1;
            c.g[V0][0] = 0u64;
        } else {
            c.cycles += 9;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[S1][0]);
            c.sw(c.g[S0][0] as u32, 0u64);
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = c.g[S2][0];
            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[RA][0] = sx(0x0041_ffe8);
            c.g[A1][0] = 0u64;
            callee::MEMSET.call(c, 0x0041_ffe8)?;
            c.g[V0][0] = c.g[S0][0];
        }
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = ra;
        Ok(())
    });
}

/// `char *fcvtbuf(double v, int ndigits, ...)` (0x4218d8): `fcvt`-style
/// conversion backend. Keeps a per-reent buffer (growing it through
/// `_realloc_r`), formats `v` with `_dtoa_r`, copies the digits and
/// pads with `'0'` to `ndigits`. Returns NULL when out of memory.
pub fn fcvtbuf(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S0][0] = c.g[T0][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S2][0] = 0u64;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = c.g[A0][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S4][0] = c.g[A1][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = 0x450000;
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S6][0] = c.g[A2][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S7][0] = c.g[A3][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        // Returns NULL through the shared epilogue.
        let mut failed = false;
        if c.g[S0][0] == 0 {
            // No caller buffer: use (or grow) the reent buffer.
            c.cycles += 5;
            c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x50));
            if (c.g[S4][0] as i64) < (c.g[V0][0] as i64) {
                // Fits: reuse the reent buffer.
                c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
            } else {
                // Grow the reent buffer through `_realloc_r`.
                c.cycles += 7;
                c.g[S1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x0042_1944);
                c.g[A2][0] = c.g[S1][0];
                callee::REALLOC_R.call(c, 0x0042_1944)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V0][0] = 0u64;
                if c.g[S0][0] == 0 {
                    failed = true;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x54), c.g[S0][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x50), c.g[S1][0]);
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
                }
            }
            if !failed {
                c.cycles += 1;
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x54));
            }
        }
        if failed {
            c.g[V0][0] = 0u64;
        } else {
            // Format through `_dtoa_r`: sign check picks fixed (3) vs
            // float (2) mode.
            c.cycles += 7;
            c.g[A1][0] = 0xffc0;
            c.g[A1][0] <<= 46;
            c.g[S1][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x0042_1978);
            c.g[A0][0] = c.g[S3][0];
            callee::CMPDF2.call(c, 0x0042_1978)?;
            c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
            let huge = (c.g[V0][0] as i64) >= 0;
            let mut mode = 3u64;
            if huge {
                c.cycles += 4;
            } else {
                c.cycles += 6;
                c.g[A1][0] = 0xbff0;
                c.g[A1][0] <<= 48;
                c.g[RA][0] = sx(0x0042_1990);
                c.g[A0][0] = c.g[S3][0];
                callee::CMPDF2.call(c, 0x0042_1990)?;
                c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4944));
                if (c.g[V0][0] as i64) <= 0 {
                    c.cycles += 4;
                } else {
                    c.cycles += 5;
                    mode = 2;
                }
            }
            c.g[A1][0] = c.g[S3][0];
            c.g[T0][0] = c.g[S6][0];
            c.g[T1][0] = c.g[S7][0];
            c.cycles += 5;
            c.g[A3][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x0042_19c8);
            c.g[T2][0] = c.g[SP][0];
            c.g[A2][0] = mode;
            callee::DTOA_R.call(c, 0x0042_19c8)?;
            c.g[V1][0] = c.g[V0][0];
            // Copy digits until the end pointer, then pad with `'0'`.
            loop {
                c.cycles += 4;
                c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                if !(c.g[V1][0] < c.g[V0][0]) {
                    break;
                }
                c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                if back_edge_unwinds(c, 0x0042_19d0) {
                    return Ok(());
                }
                c.cycles += 4;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
            }
            // Pad with `'0'` up to `ndigits`.
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S4][0] as i64)) as u64;
            c.g[S2][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S2][0] as u32));
            if c.g[V0][0] == 0 {
                c.cycles += 2;
                c.sb(c.g[S0][0] as u32, 0u64);
                c.g[V0][0] = c.g[S1][0];
            } else {
                c.cycles += 1;
                c.g[V0][0] = 0x30;
                loop {
                    c.cycles += 7;
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if c.g[S2][0] == 0 {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0042_1a00) {
                        return Ok(());
                    }
                }
                c.cycles += 2;
                c.sb(c.g[S0][0] as u32, 0u64);
                c.g[V0][0] = c.g[S1][0];
            }
        }
        c.cycles += 11;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = ra;
        Ok(())
    });
}

/// `char *ecvtbuf(double v, ...)` (0x421a50): `ecvt`-style
/// conversion backend: `_dtoa_r` digits into the caller buffer (or the
/// reent buffer when NULL) with the decimal point and sign out.
pub fn ecvtbuf(c: &mut Cpu) {
    guest(c, |c| {
        // 0x421b6c / 0x421adc / 0x421ad8: size the conversion buffer;
        // a failed reallocation reports below and skips the convert,
        // copy and pad below.
        let mut ok = true;
        c.cycles += 18;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[S0][0] = c.g[T0][0];
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S1][0] = 0u64;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S3][0] = c.g[A1][0];
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S4][0] = 0x450000;
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S5][0] = c.g[A2][0];
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S6][0] = c.g[A3][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[S7][0] = c.g[A0][0];
        let t = c.g[S0][0] != 0u64;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        if !t {
            c.cycles += 5;
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x50));
            c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] == 0u64 {
                c.cycles += 7;
                c.g[S2][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x00421abc);
                c.g[A2][0] = c.g[S2][0];
                callee::REALLOC_R.call(c, 0x0042_1abc)?;
                c.g[S0][0] = c.g[V0][0];
                let t = c.g[S0][0] == 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    ok = false;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x54), c.g[S0][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x50), c.g[S2][0]);
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
                }
            } else {
                c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
            }
            if ok {
                c.cycles += 1;
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x54));
            }
        }
        // 0x421b3c: convert the value, then copy the digits while
        // the destination has room.
        if ok {
            c.cycles += 14;
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4944));
            c.g[A1][0] = c.g[S7][0];
            c.g[T0][0] = c.g[S5][0];
            c.g[T1][0] = c.g[S6][0];
            c.g[A2][0] = 0x2;
            c.g[A3][0] = c.g[S3][0];
            c.g[T2][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x00421b00);
            c.g[S2][0] = c.g[S0][0];
            callee::DTOA_R.call(c, 0x0042_1b00)?;
            c.g[V1][0] = c.lw(c.g[SP][0] as u32);
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = (c.g[A0][0] < c.g[V1][0]) as u64;
            let t = c.g[V1][0] == 0u64;
            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
            if !t {
                c.cycles += 1;
                loop {
                    c.cycles += 8;
                    c.g[V0][0] = c.lbu(c.g[A0][0] as u32);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[V0][0] = (c.g[A0][0] < c.g[V0][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0042_1b18);
                        }
                        continue;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
                    break;
                }
            }
        }
        // 0x421b64: pad the field with spaces.
        if ok {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_sub(c.g[S1][0] as u32));
            if !t {
                c.cycles += 1;
                c.g[V0][0] = 0x30;
                loop {
                    c.cycles += 7;
                    c.sb(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    let t = c.g[S1][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0042_1b48);
                        }
                        continue;
                    }
                    break;
                }
            }
        }
        if ok {
            c.cycles += 2;
            c.sb(c.g[S0][0] as u32, 0u64);
            c.g[V0][0] = c.g[S2][0];
        }
        c.cycles += 11;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// _sbrk

/// Game heap base (`u32` at `0x450000 + 0x516c`): the break `sbrk` grows.
/// Bit `0x10000` of cop0 Status is the break lock `sbrk` spins on.
pub(crate) const SBRK_HEAP: u32 = 0x0045_0000;

// ---------------------------------------------------------------------------
// _write

/// Tty-init flag (`u32` at `0x450000 + 0x5168`): set once the tty channel
/// is open, so later `_write`/`_read` calls go straight to it.
pub(crate) const TTY_FLAG: u32 = SBRK_HEAP;

pub(crate) const TTY_FLAG_OFF: u32 = 0x5168;

/// `int _write(int fd, const void *buf, int n)` (0x424368): only fds 1-2
/// reach the tty (anything else is `-1`); the first of them opens the
/// channel and retries, a failed open is `-1`.
pub fn write(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
        frame_sd(c, frame, 0x20, c.g[S2][0]);
        c.g[A0][0] = (c.g[A0][0] < 2) as u64;
        frame_sd(c, frame, 0x10, c.g[S1][0]);
        c.g[S2][0] = c.g[A2][0];
        frame.save_ra(c, 0x30);
        c.g[S1][0] = c.g[A1][0];
        frame_sd(c, frame, 0, c.g[S0][0]);
        if c.g[A0][0] != 0 {
            c.cycles += 4;
            c.g[S0][0] = TTY_FLAG as u64;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF));
            c.g[A0][0] = c.g[S1][0];
            let mut write_it = c.g[V0][0] != 0;
            if !write_it {
                c.cycles += 4;
                callee::TTY_INIT.call(c, 0x0042_43a8)?;
                write_it = c.g[V0][0] != 0;
                c.g[V0][0] = 1;
                if write_it {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF), c.g[V0][0]);
                    c.g[A0][0] = c.g[S1][0];
                }
            }
            if write_it {
                c.cycles += 4;
                c.g[A1][0] = c.g[S2][0];
                callee::TTY_WRITE.call(c, 0x0042_43c0)?;
                frame.restore_ra(c, 0x30);
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0xffff_ffff_ffff_ffff;
                frame.restore_ra(c, 0x30);
            }
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0xffff_ffff_ffff_ffff;
            frame.restore_ra(c, 0x30);
        }
        c.cycles += 5;
        c.g[S2][0] = frame_ld(c, frame, 0x20);
        c.g[S1][0] = frame_ld(c, frame, 0x10);
        c.g[S0][0] = frame_ld(c, frame, 0);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// _read

/// `int _read(int fd, void *buf, int n)` (0x4243e8): only fd 0 reads the
/// tty (anything else is `-1`); the first read opens the channel and
/// retries, a failed open is `-1`.
pub fn read(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x40);
        frame_sd(c, frame, 0x20, c.g[S2][0]);
        frame_sd(c, frame, 0x10, c.g[S1][0]);
        c.g[S2][0] = c.g[A2][0];
        frame.save_ra(c, 0x30);
        c.g[S1][0] = c.g[A1][0];
        let is_zero = c.g[A0][0] == 0;
        frame_sd(c, frame, 0, c.g[S0][0]);
        if !is_zero {
            c.cycles += 2;
            c.g[V0][0] = 0xffff_ffff_ffff_ffff;
            frame.restore_ra(c, 0x30);
        } else {
            c.cycles += 4;
            c.g[S0][0] = TTY_FLAG as u64;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF));
            c.g[A0][0] = c.g[S1][0];
            let mut read_it = c.g[V0][0] != 0;
            if !read_it {
                c.cycles += 4;
                callee::TTY_INIT.call(c, 0x0042_4420)?;
                read_it = c.g[V0][0] != 0;
                c.g[V0][0] = 1;
                if read_it {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(TTY_FLAG_OFF), c.g[V0][0]);
                    c.g[A0][0] = c.g[S1][0];
                }
            }
            if read_it {
                c.cycles += 4;
                c.g[A1][0] = c.g[S2][0];
                callee::TTY_READ.call(c, 0x0042_4438)?;
                frame.restore_ra(c, 0x30);
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0xffff_ffff_ffff_ffff;
                frame.restore_ra(c, 0x30);
            }
        }
        c.cycles += 5;
        c.g[S2][0] = frame_ld(c, frame, 0x20);
        c.g[S1][0] = frame_ld(c, frame, 0x10);
        c.g[S0][0] = frame_ld(c, frame, 0);
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// _open

/// `int _open(const char *path, int flags, int mode)` (0x424460): the
/// newlib glue has no filesystem of its own, so it reports the errno the
/// re-entrant struct carries and returns `-1`.
pub fn open(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        callee::GETREENT.call(c, 0x0042_4470)?;
        c.g[V1][0] = 0x5;
        frame.restore_ra(c, 0);
        c.sw(c.g[V0][0] as u32, c.g[V1][0]);
        c.g[V0][0] = 0xffff_ffff_ffff_ffff;
        let t = c.g[RA][0] as u32;
        frame.close(c);
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// _close

/// `int _close(int fd)` (0x424488): always `-1` (no fds to close).
pub fn close(c: &mut Cpu) {
    c.cycles += 2;
    let t = c.g[RA][0] as u32;
    c.g[V0][0] = 0xffff_ffff_ffff_ffff;
    c.pc = t;
}

// ---------------------------------------------------------------------------
// _lseek

pub(crate) mod vfprintf_r_arm {

    /// `' '`
    #[cfg(test)]
    pub(crate) const SPACE: u32 = 0x0041_b8d4;

    /// `'#'`
    #[cfg(test)]
    pub(crate) const ALT: u32 = 0x0041_b8ec;

    /// `'\''`
    #[cfg(test)]
    pub(crate) const GROUP: u32 = 0x0041_b8f4;

    /// `'*'`
    #[cfg(test)]
    pub(crate) const STAR: u32 = 0x0041_b8fc;

    /// `'-'`
    #[cfg(test)]
    pub(crate) const MINUS: u32 = 0x0041_b914;

    /// `'+'`
    #[cfg(test)]
    pub(crate) const PLUS: u32 = 0x0041_b91c;

    /// `'.'`
    #[cfg(test)]
    pub(crate) const DOT: u32 = 0x0041_b928;

    /// `'0'`
    #[cfg(test)]
    pub(crate) const ZERO: u32 = 0x0041_b99c;

    /// `'1'..='9'`
    #[cfg(test)]
    pub(crate) const DIGIT: u32 = 0x0041_b9a4;

    /// `'L'`
    #[cfg(test)]
    pub(crate) const LONG_DOUBLE: u32 = 0x0041_b9d8;

    /// `'h'`
    #[cfg(test)]
    pub(crate) const SHORT: u32 = 0x0041_b9e0;

    /// `'l'`
    #[cfg(test)]
    pub(crate) const LONG: u32 = 0x0041_b9e8;

    /// `'q'`
    #[cfg(test)]
    pub(crate) const QUAD: u32 = 0x0041_b9fc;

    /// `'c'`
    #[cfg(test)]
    pub(crate) const CHAR: u32 = 0x0041_ba04;

    /// `'D'`
    #[cfg(test)]
    pub(crate) const LONG_DECIMAL: u32 = 0x0041_ba30;

    /// `'d'`, `'i'`
    #[cfg(test)]
    pub(crate) const DECIMAL: u32 = 0x0041_ba34;

    /// `'e'`, `'E'`, `'f'`, `'g'`, `'G'`
    #[cfg(test)]
    pub(crate) const FLOAT: u32 = 0x0041_ba84;

    /// `'n'`
    #[cfg(test)]
    pub(crate) const COUNT: u32 = 0x0041_bbb0;

    /// `'O'`
    #[cfg(test)]
    pub(crate) const LONG_OCTAL: u32 = 0x0041_bc18;

    /// `'o'`
    #[cfg(test)]
    pub(crate) const OCTAL: u32 = 0x0041_bc1c;

    /// `'p'`
    #[cfg(test)]
    pub(crate) const POINTER: u32 = 0x0041_bc5c;

    /// `'s'`
    #[cfg(test)]
    pub(crate) const STRING: u32 = 0x0041_bc80;

    /// `'U'`
    #[cfg(test)]
    pub(crate) const LONG_UNSIGNED: u32 = 0x0041_bce4;

    /// `'u'`
    #[cfg(test)]
    pub(crate) const UNSIGNED: u32 = 0x0041_bce8;

    /// `'X'`
    #[cfg(test)]
    pub(crate) const HEX_UPPER: u32 = 0x0041_bd28;

    /// `'x'`
    #[cfg(test)]
    pub(crate) const HEX_LOWER: u32 = 0x0041_bd34;

    /// Every other character, `'%'` and NUL included.
    #[cfg(test)]
    pub(crate) const OTHER: u32 = 0x0041_bf28;
}

// ---------------------------------------------------------------------------
// `_dtoa_r`: layout. Variable names are newlib `dtoa.c`'s, matched to the
// generated body by what each slot holds.

/// Entry and end of the original (for the out-of-range `pc` hook).
#[cfg(test)]
pub(crate) const DTOA_R_ENTRY: u32 = 0x0042_2780;

// Loop heads with an event check on their back edge: the trampoline re-enters
// the function there after an unwind.

/// `for (j = 4; 20 + j <= i; j <<= 1) result_k++`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_RESULT_K: u32 = 0x0042_2c40;

/// Quick path, `k > 0`: `ds *= bigtens[i]` per set bit of `k >> 4`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_QUICK_DIVISOR: u32 = 0x0042_2ce8;

/// Quick path, `k < 0`: `d *= bigtens[i]` per set bit of `-k >> 4`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_QUICK_SCALE: u32 = 0x0042_2d60;

/// Quick path, shortest digits (Steele & White): `eps *= 10; d *= 10`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_QUICK_SHORTEST: u32 = 0x0042_2ed0;

/// Quick path, `ilim` digits.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_QUICK_FIXED: u32 = 0x0042_2fa0;

/// Quick path, `while (*--s == '0')`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_QUICK_TRIM: u32 = 0x0042_3028;

/// Small integer: one digit per `d / ds`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_SMALL_INT: u32 = 0x0042_30f4;

/// `bump_up: while (*--s == '9')`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_BUMP_UP: u32 = 0x0042_3188;

/// Bignum shortest digits (`leftright`): `b`, `mlo`, `mhi` times 10.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_SHORTEST: u32 = 0x0042_3608;

/// Bignum `ilim` digits: `b` times 10.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_FIXED: u32 = 0x0042_37c8;

/// `roundoff: while (*--s == '9')`.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_ROUND_OFF: u32 = 0x0042_3860;

/// `while (*--s == '0')` after the last bignum digit.
#[cfg(test)]
pub(crate) const DTOA_R_HEAD_TRIM_ZEROS: u32 = 0x0042_38ac;

/// Stack frame and the callee-saved slots.
#[cfg(test)]
pub(crate) const DTOA_R_FRAME: u32 = 0x100;

// Locals in the frame (dtoa.c names).

/// `struct _reent` fields: `_result`, `_result_k`.
#[cfg(test)]
pub(crate) const DTOA_R_REENT_RESULT: u32 = 0x40;

#[cfg(test)]
pub(crate) const DTOA_R_REENT_RESULT_K: u32 = 0x44;

/// `Bigint` fields: `k`, `maxwds`, `sign`, `wds`, `x[]` (`next` at 0).
#[cfg(test)]
pub(crate) const DTOA_R_BIGINT_K: u32 = 0x4;

#[cfg(test)]
pub(crate) const DTOA_R_BIGINT_MAXWDS: u32 = 0x8;

#[cfg(test)]
pub(crate) const DTOA_R_BIGINT_SIGN: u32 = 0xc;

#[cfg(test)]
pub(crate) const DTOA_R_BIGINT_WDS: u32 = 0x10;

#[cfg(test)]
pub(crate) const DTOA_R_BIGINT_X: u32 = 0x14;

// IEEE double fields (high word unless noted).

/// The 52 fraction bits of the whole double.
#[cfg(test)]
pub(crate) const DTOA_R_MANTISSA: u64 = 0x000f_ffff_ffff_ffff;

// Doubles the original builds in registers.

// ---------------------------------------------------------------- helpers

// ------------------------------------------- prologue and special values

// ------------------------------------- d2b and the estimate of k

// --------------------------------------------------- mode and result_k

// ------------------------------------------------- the quick path

// ------------------------------------------------- small integers

// ------------------------------------------------- the Bignum set-up

// ------------------------------------------------- Bignum digits

// ------------------------------------------------- return

// ---------------------------------------------------------------------------
// 0x0041b728 _vfprintf_r

/// Entry of `_vfprintf_r`; every other address inside it resumes the
/// generated body.
#[cfg(test)]
pub(crate) const VFPRINTF_R_ENTRY: u32 = 0x0041_b728;

// Frame slots (offsets from `sp`).

// `FILE` fields (the file is in `s1`).
#[cfg(test)]
pub(crate) const VFPRINTF_R_FILE_P: u32 = 0x0;

#[cfg(test)]
pub(crate) const VFPRINTF_R_FILE_W: u32 = 0x8;

#[cfg(test)]
pub(crate) const VFPRINTF_R_FILE_FLAGS: u32 = 0xc;

#[cfg(test)]
pub(crate) const VFPRINTF_R_FILE_FD: u32 = 0xe;

#[cfg(test)]
pub(crate) const VFPRINTF_R_FILE_BF_SIZE: u32 = 0x14;

// Integer bases (`s2`).

/// `lui 0x4a`: the high half the read-only tables below are addressed from.
#[cfg(test)]
pub(crate) const VFPRINTF_R_RODATA_HI: u32 = 0x004a_0000;

/// The conversion jump table (one word per character `' '..='x'`).
#[cfg(test)]
pub(crate) const VFPRINTF_R_SPEC_TABLE: u32 = VFPRINTF_R_RODATA_HI - 0x5bd0;

#[cfg(test)]
pub(crate) const VFPRINTF_R_SPEC_FIRST: u32 = b' ' as u32;

#[cfg(test)]
pub(crate) const VFPRINTF_R_SPEC_COUNT: u64 = 0x59;

// Back-edge heads (event checks).

// ---------------------------------------------------------------------------
// newlib `mprec.c` Bignum helpers. Layouts checked against the generated loads.

// ---------------------------------------------------------------------------
// _Balloc (0x420510)

// ---------------------------------------------------------------------------
// __multadd (0x4205f0)

// ---------------------------------------------------------------------------
// __multiply (0x4209b0)

// ---------------------------------------------------------------------------
// __pow5mult (0x420bc8)

/// Native body of `__pow5mult` (0x420bc8): the original dispatcher for every other entry, converted from the generated code (registers,
/// cycles and calls as the original).
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// ---------------------------------------------------------------------------
// __b2d (0x4210e8)

// ---------------------------------------------------------------------------
// __ratio (0x421400)
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::check_paths;
    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    // ------------------------------------------------- reentrant wrappers

    // --------------------------------------------------- bignum / bit helpers

    // -------------------------------------------------------------- vfprintf

    // -- 0x00411cd8 _fpadd_parts_d --------------------------------------------

    use crate::difftest::fill;
    use ssx3_ee as ee;

    pub(crate) use crate::game::misc::tests::FILE as FILE_2;
    pub(crate) use crate::game::misc::tests::OUT as OUT_2;

    /// Gate block for the override-slot fakes below: a magic word plus
    /// the values the fakes report. The real `_open_r` and `_fstat_r`
    /// always fail in the harness (no host files), so the success arms
    /// need gated replacements. Each fake is hooked once per process
    /// into its generated override slot; with the gate word clear (fresh
    /// RAM) the fake runs whatever the slot held, i.e. the generated
    /// body, so the other tests are unaffected.
    pub(crate) const FAKE_GATE: u32 = DATA + 0x5000;
    pub(crate) const FAKE_MAGIC: u32 = 0x4641_4b45;
    /// Gate offsets: the fd the `_open_r` fake reports; the mode halfword
    /// and size doubleword the `_fstat_r` fake stores at `A2 + 4` /
    /// `A2 + 0x10`.
    pub(crate) const FAKE_FD_OFF: u32 = 4;
    pub(crate) const FAKE_MODE_OFF: u32 = 8;
    pub(crate) const FAKE_SIZE_OFF: u32 = 16;
    /// Gate offset: the word the `_fstat_r` fake returns (0 unless a
    /// fixture asks for a failure; the game's own `_fstat` never fails).
    pub(crate) const FAKE_RESULT_OFF: u32 = 0x18;

    /// Gated `_open_r` (slot `0x41fcb0`): report the fixture's fd.
    fn libc_fake_open_r(c: &mut Cpu) {
        if c.bus.read32(FAKE_GATE) != FAKE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(libc_fake_open_r),
                ee::s15::f_0041fcb0__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(FAKE_GATE + FAKE_FD_OFF) as u64;
        c.cycles += 3;
        crate::abi::ret(c);
    }

    /// Gated `_fstat_r` (slot `0x41fbf0`): store the fixture's mode and
    /// size at the stat buffer, return the fixture's result word.
    fn libc_fake_fstat_r(c: &mut Cpu) {
        if c.bus.read32(FAKE_GATE) != FAKE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(libc_fake_fstat_r),
                ee::s15::f_0041fbf0__generated,
            );
        }
        let at = c.g[A2][0] as u32;
        let mode = c.bus.read32(FAKE_GATE + FAKE_MODE_OFF);
        let size = c.bus.read64(FAKE_GATE + FAKE_SIZE_OFF);
        c.bus.write32(at.wrapping_add(4), mode);
        c.bus.write64(at.wrapping_add(0x10), size);
        c.g[V0][0] = sx(c.bus.read32(FAKE_GATE + FAKE_RESULT_OFF));
        c.cycles += 3;
        crate::abi::ret(c);
    }

    /// Hook the two fakes into their override slots (once per process;
    /// the gate word stays per-Cpu, so unarmed tests still run the
    /// generated bodies).
    #[allow(unused_unsafe)]
    pub(crate) fn libc_install_fakes() {
        unsafe {
            crate::difftest::fakes::hook(
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_0041FCB0),
                libc_fake_open_r,
                crate::difftest::fakes::prev_cell(libc_fake_open_r),
            );
            crate::difftest::fakes::hook(
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_0041FBF0),
                libc_fake_fstat_r,
                crate::difftest::fakes::prev_cell(libc_fake_fstat_r),
            );
        }
    }

    /// Arm the gate with the fd, mode and size the fakes report.
    pub(crate) fn libc_arm_fakes(c: &mut Cpu, fd: u32, mode: u32, size: u64) {
        libc_install_fakes();
        c.bus.write32(FAKE_GATE, FAKE_MAGIC);
        c.bus.write32(FAKE_GATE + FAKE_FD_OFF, fd);
        c.bus.write32(FAKE_GATE + FAKE_MODE_OFF, mode);
        c.bus.write64(FAKE_GATE + FAKE_SIZE_OFF, size);
        c.bus.write32(FAKE_GATE + FAKE_RESULT_OFF, 0);
    }

    #[test]
    fn _gcvt_matches() {
        check(ee::s15::f_00421b98__generated, _gcvt, 256, &|c, seed| {
            let mut r = Rng(0x1b98 ^ seed as u64);
            heap_init(c, &mut r);
            c.pc = 0x0042_1b98;
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            // Stale words in the frame's `dtoa` out-slots (decpt, sign,
            // end) at `sp - 0xa0`: a store to the wrong slot leaves one.
            let sp = c.g[SP][0] as u32;
            for i in 0..0x10 {
                c.bus.write8(sp.wrapping_sub(0xa0) + i, 0x5a);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = dbl_2(seed, &mut r);
            c.g[A2][0] = [1, 2, 3, 6, 10, 15, 17][seed as usize % 7] as u64;
            if seed % 8 == 6 {
                // Long digit string, tiny precision: the fraction
                // loop re-checks with `S1 == 0` and digits remaining.
                c.g[A1][0] = 123.456f64.to_bits();
                c.g[A2][0] = 3;
            } else if seed % 8 == 7 {
                c.g[A1][0] = 0.001f64.to_bits();
                c.g[A2][0] = 2;
            } else if seed % 16 == 8 {
                // The pre-batch pair this seed class displaced:
                // `FIXED[6]` (100.0) with ndigits 3 reaches the
                // zero-fill guard with `S1 > 0` (covers the guard
                // at seed 8).
                c.g[A1][0] = 100.0f64.to_bits();
                c.g[A2][0] = 3;
            } else if seed % 16 == 9 {
                // One digit with the point still ahead: the zero-fill
                // loop is skipped when `S1 <= 0`.
                c.g[A1][0] = 9.5f64.to_bits();
                c.g[A2][0] = 1;
            } else if seed % 16 == 10 {
                c.g[A1][0] = 99.5f64.to_bits();
                c.g[A2][0] = 2;
            } else if seed % 16 == 11 || seed % 16 == 12 {
                // Below 1 with a negative decpt and digits (mode 3): the
                // zero fill reaches the point with `S1 > 0` left, then
                // the digit loop copies (both alternate-form settings).
                let v = [0.00123f64, 0.0123, 0.000987, 0.0096][seed as usize / 16 % 4];
                c.g[A1][0] = v.to_bits();
                c.g[A2][0] = [5, 4, 6, 2][seed as usize / 64 % 4];
            } else if seed % 16 == 13 {
                // `ndigits` whose high word is not the sign extension:
                // dtoa and `_mprec_log10` use the low word, the raw
                // `S1 > 0` test at 0x421dac fails, so a negative decpt
                // skips the zero fill into the digit loop at 0x421dec.
                let v = [0.00123f64, 0.0123, 0.000987, 0.0096][seed as usize / 16 % 4];
                c.g[A1][0] = v.to_bits();
                c.g[A2][0] = 0xffff_ffff_0000_0000 | [5u64, 4, 6, 2][seed as usize / 64 % 4];
            }
            c.g[A3][0] = DST as u64;
            c.g[T0][0] = [0, 1][seed as usize % 2] as u64;
            c.g[T1][0] = [0, 1][seed as usize % 2] as u64;
        });
    }

    #[test]
    fn _gcvt_events() {
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x1b98 ^ seed as u64);
            heap_init(c, &mut r);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = REENT_3 as u64;
            c.g[A1][0] = 0.3333333333333333f64.to_bits();
            c.g[A2][0] = 17;
            c.g[A3][0] = DST as u64;
            c.g[T0][0] = 1;
            c.g[T1][0] = 1;
            heap_schedule(c, &mut r, seed, 0x0042_1b98)
        };
        check_events(ee::s15::f_00421b98__generated, _gcvt, 60, &setup);
    }

    #[test]
    fn ecvtbuf_events() {
        // Long digit string: the digit loops pass the `0x421b18` /
        // `0x421b48` edges with a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x1a50 ^ seed as u64);
            heap_init(c, &mut r);
            c.g[A0][0] = 0.3333333333333333f64.to_bits();
            c.g[A1][0] = 17;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
            c.g[T0][0] = DST as u64;
            c.bus.write32(SCR, 0);
            c.bus.write32(SCR + 4, 0);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            heap_schedule(c, &mut r, seed, 0x0042_1a50)
        };
        check_events(ee::s15::f_00421a50__generated, ecvtbuf, 60, &setup);
    }

    #[test]
    fn ecvtbuf_matches() {
        check_paths(
            ee::s15::f_00421a50__generated,
            ecvtbuf,
            200,
            &[
                191, 240, 604, 4870, 6589, 6624, 6632, 6644, 6649, 6654, 6662, 6664, 6669, 6672,
                6710, 6726, 6913, 7207, 7270, 7283, 7293, 7304, 7312, 7317, 7318, 7521, 7526, 7565,
                7589, 7601, 7626, 7649, 7741, 7766, 8094, 8177, 8247, 8273, 8289, 8292, 8312, 8324,
                8329, 8760, 8933, 9918, 9921, 10938, 11072, 11769, 11773, 11778, 11789, 11791,
                11803, 11836, 12123, 12133, 12252, 12265, 12371, 12562, 12603, 12653, 12657, 12678,
            ],
            &|c, seed| {
                let mut r = Rng(0x1a50 ^ seed as u64);
                heap_init(c, &mut r);
                c.g[A0][0] = dbl_2(seed, &mut r);
                c.g[A1][0] = [0, 1, 3, 6, 10, 17][seed as usize % 6] as u64;
                c.g[A2][0] = SCR as u64;
                c.g[A3][0] = (SCR + 4) as u64;
                c.g[T0][0] = if seed % 3 == 0 { 0 } else { DST as u64 };
                c.bus.write32(SCR, 0);
                c.bus.write32(SCR + 4, 0);
                for i in 0..0x200 {
                    c.bus.write8(DST + i as u32, 0xcc);
                }
            },
        );
    }

    #[test]
    fn fcvtbuf_events() {
        // Long digit string: the digit loops pass the `0x4219d0` /
        // `0x421a00` edges with a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = Rng(0x18d8 ^ seed as u64);
            heap_init(c, &mut r);
            c.pc = 0x0042_18d8;
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = 0.3333333333333333f64.to_bits();
            c.g[A1][0] = 17;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
            c.g[T0][0] = DST as u64;
            c.bus.write32(SCR, 0);
            c.bus.write32(SCR + 4, 0);
            heap_schedule(c, &mut r, seed, 0x0042_18d8)
        };
        check_events(ee::s15::f_004218d8__generated, fcvtbuf, 60, &setup);
    }

    #[test]
    fn fcvtbuf_matches() {
        check(ee::s15::f_004218d8__generated, fcvtbuf, 200, &|c, seed| {
            let mut r = Rng(0x18d8 ^ seed as u64);
            heap_init(c, &mut r);
            c.pc = 0x0042_18d8;
            c.g[A0][0] = dbl_2(seed, &mut r);
            c.g[A1][0] = [0, 1, 3, 6, 10, 17][seed as usize % 6] as u64;
            c.g[A2][0] = SCR as u64;
            c.g[A3][0] = (SCR + 4) as u64;
            c.g[T0][0] = if seed % 3 == 0 { 0 } else { DST as u64 };
            c.bus.write32(SCR, 0);
            c.bus.write32(SCR + 4, 0);
            for i in 0..0x200 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
        });
    }

    #[test]
    fn fflush_matches() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        check(ee::s15::f_0041fe30__generated, fflush, 200, &|c, seed| {
            let mut r = file_fixture_2(c, seed, 0xfe30, 3);
            c.pc = 0x0041_fe30;
            match seed % 7 {
                0 => {
                    // Flush every file.
                    c.g[A0][0] = 0;
                }
                1 => {
                    // Reading: nothing buffered for writing.
                    c.bus.write16(FILE_4 + 0xc, 0x10);
                    c.g[A0][0] = FILE_4 as u64;
                }
                2 => {
                    // Buffered but `_bf` base zero: short epilogue.
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4 + 0x10, 0);
                    c.g[A0][0] = FILE_4 as u64;
                }
                3 => {
                    // Nothing pending (`_p == base`): no write call.
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.g[A0][0] = FILE_4 as u64;
                }
                4 => {
                    // Eight bytes pending: one write call.
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4, OUT_3 + 8);
                    for i in 0..8 {
                        c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
                    }
                    c.g[A0][0] = FILE_4 as u64;
                }
                5 => {
                    // FAKE write returning a partial count: the loop
                    // writes again (`S0 > 0` after the first write).
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4, OUT_3 + 8);
                    for i in 0..8 {
                        c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
                    }
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x24, FAKE);
                    c.bus.write32(LOG_RESULTS, 3);
                    c.g[A0][0] = FILE_4 as u64;
                }
                _ => {
                    // FAKE write returning the full count.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write16(FILE_4 + 0xc, 0x208);
                    c.bus.write32(FILE_4, OUT_3 + 8);
                    for i in 0..8 {
                        c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
                    }
                    c.bus.write32(FILE_4 + 0x1c, 3);
                    c.bus.write32(FILE_4 + 0x24, FAKE);
                    c.bus.write32(LOG_RESULTS, 8);
                    c.g[A0][0] = FILE_4 as u64;
                }
            }
            let _ = &mut r;
        });
    }

    #[test]
    fn fflush_events() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        // A FAKE cookie returning a partial count keeps `S0 > 0`, so the
        // partial-write back edge (`0x41fef8`) sees a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = file_fixture_2(c, seed, 0xfe30, 3);
            c.pc = 0x0041_fe30;
            c.hooks.miss = fake_call;
            c.hooks.jump_out = fake_jump_out;
            c.hooks.syscall = fake_syscall;
            c.bus.write32(LOG_UNWIND_AT, u32::MAX);
            c.bus.write16(FILE_4 + 0xc, 0x208);
            c.bus.write32(FILE_4, OUT_3 + 8);
            for i in 0..8 {
                c.bus.write8(OUT_3 + i as u32, b'f' + i as u8);
            }
            c.bus.write32(FILE_4 + 0x1c, 3);
            c.bus.write32(FILE_4 + 0x24, FAKE);
            c.bus.write32(LOG_RESULTS, 3);
            c.g[A0][0] = FILE_4 as u64;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0041_fe30)
        };
        check_events(ee::s15::f_0041fe30__generated, fflush, 60, &setup);
    }

    // NOTE (checklist 9): no `check_events` for `fseek` — its single
    // 0x417100 check uses `back_edge_unwinds` like the generated body, but
    // the check point never coincides with a deliverable event in this
    // harness (0 of 80 seeds reschedule), so the test would assert nothing
    // beyond `fseek_matches`. The unwind-early-return shape matches the
    // generated `if c.event() { return; }` by construction.
    #[test]
    fn fseek_events() {
        // `SEEK_SET` with the real (failing) cookie: the positioned tail
        // runs the failing cookie seek, whose retry-fail edge (`0x417100`)
        // sees a due VBlank.
        let setup = |c: &mut Cpu, seed: u32| -> Events {
            let mut r = file_fixture(c, seed, 0x7008, 3);
            c.pc = 0x0041_7008;
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x28, 0x0041_7a30);
            c.g[A0][0] = FILE_2 as u64;
            c.g[A1][0] = 20;
            c.g[A2][0] = 0;
            let _ = &mut r;
            schedule(c, &mut r, seed, 0x0041_7008)
        };
        check_events(ee::s15::f_00417008__generated, fseek, 60, &setup);
    }
    #[test]
    fn fseek_matches() {
        use crate::difftest::fakes::{
            fake_call, fake_jump_out, fake_syscall, FAKE, LOG_RESULTS, LOG_UNWIND_AT,
        };
        check(ee::s15::f_00417008__generated, fseek, 200, &|c, seed| {
            let mut r = file_fixture(c, seed, 0x7008, 3);
            c.pc = 0x0041_7008;
            // Seek cookie: the real `__sseek` except the null-cookie fail
            // case. The invalid fd fails every real seek deterministically,
            // and the scratch cookie word is pinned (never a valid host fd).
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x28, 0x0041_7a30);
            match seed % 14 {
                0 => {
                    // No seek cookie: `EINVAL`.
                    c.bus.write32(FILE_2 + 0x28, 0);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 0;
                    c.g[A2][0] = 0;
                }
                1 => {
                    // `whence` above `SEEK_END`: `EINVAL`.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 10;
                    c.g[A2][0] = 3;
                }
                2 => {
                    // Negative `whence`: `EINVAL`.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 10;
                    c.g[A2][0] = 0xffff_ffff;
                }
                3 => {
                    // `SEEK_SET` with buffered data: entry flush is skipped
                    // (write-only), the positioned tail runs the failing
                    // cookie seek.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 20;
                    c.g[A2][0] = 0;
                }
                4 => {
                    // `SEEK_END`: the positioned tail from the other entry.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 0;
                    c.g[A2][0] = 2;
                }
                5 => {
                    // `SEEK_CUR`: flush, then the failing cookie seek.
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                6 => {
                    // `SEEK_SET` with no buffer base: the positioned tail
                    // runs `__smakebuf` first.
                    c.bus.write32(FILE_2 + 0x10, 0);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 8;
                    c.g[A2][0] = 0;
                }
                7 => {
                    // Entry flush: flags carry the flush bits.
                    c.bus.write16(FILE_2 + 0xc, 0x108);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 20;
                    c.g[A2][0] = 0;
                }
                8 => {
                    // `SEEK_SET` with a FAKE cookie reporting success: the
                    // positioned tail completes.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 100);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 50;
                    c.g[A2][0] = 0;
                }
                9 => {
                    // `SEEK_CUR` with a FAKE cookie reporting success.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 60);
                    c.bus.write16(
                        FILE_2 + 0xc,
                        [0x200, 0x204, 0x208, 0x210][(seed / 10) as usize % 4],
                    );
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                10 => {
                    // `SEEK_CUR` with `__SOFF` set: the short-seek arm
                    // reloads the full flags.
                    c.bus.write16(FILE_2 + 0xc, 0x1004);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                11 => {
                    // `SEEK_SET` with `0x400` flags and a FAKE cookie:
                    // straight to the positioned join, no unget word.
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 100);
                    c.bus.write32(LOG_RESULTS + 4, 100);
                    c.bus.write16(FILE_2 + 0xc, 0x400);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 20;
                    c.g[A2][0] = 0;
                }
                12 => {
                    // `SEEK_CUR` with `0x400` flags and a FAKE cookie: the
                    // positioned join with a known target (`S7 != 0`).
                    c.hooks.miss = fake_call;
                    c.hooks.jump_out = fake_jump_out;
                    c.hooks.syscall = fake_syscall;
                    c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                    c.bus.write32(FILE_2 + 0x28, FAKE);
                    c.bus.write32(LOG_RESULTS, 60);
                    c.bus.write32(LOG_RESULTS + 4, 100);
                    c.bus.write16(FILE_2 + 0xc, 0x400);
                    c.bus.write32(FILE_2 + 0x30, 0);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 5;
                    c.g[A2][0] = 1;
                }
                _ => {
                    // `SEEK_END` with `0x400` flags: the positioned join
                    // takes the `_fstat_r` branch, where the real
                    // `_fstat_r` reports a character device, so the
                    // size comes from the stack slot.
                    c.bus.write16(FILE_2 + 0xc, 0x400);
                    c.g[A0][0] = FILE_2 as u64;
                    c.g[A1][0] = 0;
                    c.g[A2][0] = 2;
                }
            }
            let _ = &mut r;
        });
    }

    #[test]
    fn fseek_regular_file_matches() {
        // `SEEK_END` on a stream whose cookie is the real `__sseek` and
        // whose flags lack `0x400`: the gated `_fstat_r` reports a
        // regular file, so the positioned tail takes the regular-file
        // arm (sets `0x400`) and the second `_fstat_r` adds the file
        // size to the target.
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = file_fixture(c, seed, 0x7008, 3);
            c.pc = 0x0041_7008;
            libc_arm_fakes(c, 3, 0x8000, 0x1000 + (seed % 2) as u64 * 0x100);
            c.bus.write32(FILE_2 + 0x1c, 3);
            c.bus.write32(FILE_2 + 0x28, 0x0041_7a30);
            c.bus.write16(FILE_2 + 0xc, 0);
            c.g[A0][0] = FILE_2 as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 2;
            let _ = &mut r;
        };
        check_paths(ee::s15::f_00417008__generated, fseek, 60, &[230], &setup);
    }

    #[test]
    fn std_matches() {
        check(ee::s15::f_0041ff40__generated, std, 60, &|c, seed| {
            let mut r = Rng(0xff40 ^ seed as u64);
            scramble(c, &mut r);
            for i in 0..0x60 {
                c.bus.write8(DST + i as u32, 0xcc);
            }
            c.g[A0][0] = DST as u64;
            c.g[A1][0] = [0x200, 0x208, 0x200 | 0x40][seed as usize % 3] as u64;
            c.g[A2][0] = seed as u64 & 0xffff;
            c.g[A3][0] = c.g[A0][0];
        });
    }

    #[test]
    fn sfmoreglue_matches() {
        check(
            ee::s15::f_0041ff98__generated,
            sfmoreglue,
            120,
            &|c, seed| {
                let mut r = Rng(0xff98 ^ seed as u64);
                heap_init(c, &mut r);
                c.g[A0][0] = REENT_3 as u64;
                c.g[A1][0] = [1, 2, 4, 8][seed as usize % 4] as u64;
            },
        );
    }

    /// A closed `FILE_2` (flags 0) with a 0x400-byte output buffer and the
    /// given `_file` descriptor; reent wired, glue with one slot.
    pub(crate) fn file_fixture(c: &mut Cpu, seed: u32, salt: u64, fd: u16) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        scramble(c, &mut r);
        for j in 0..0x400 {
            c.bus.write8(OUT_2 + j as u32, 0xcc);
        }
        c.bus.write32(REENT_3 + 0x38, 1); // skip `__sinit`
        c.bus.write32(GLUE + 0x4, 1);
        c.bus.write32(GLUE + 0x8, FILE_2);
        c.bus.write32(GLUE, 0);
        c.bus.write32(REENT_3 + 0x1d8, GLUE);
        c.bus.write32(FILE_2, OUT_2); // _p
        c.bus.write32(FILE_2 + 0x4, 0); // _r
        c.bus.write32(FILE_2 + 0x8, 0x400); // _w
        c.bus.write16(FILE_2 + 0xc, 0x200); // __SWR
        c.bus.write16(FILE_2 + 0xe, fd); // _file
        c.bus.write32(FILE_2 + 0x10, OUT_2); // _bf
        c.bus.write32(FILE_2 + 0x14, 0x100);
        c.bus.write32(FILE_2 + 0x54, REENT_3); // _data
        r
    }

    /// A closed `FILE_2` (write mode) with a 0x400-byte output buffer and
    /// the given `_file` descriptor; reent wired, glue with one slot.
    pub(crate) fn file_fixture_2(c: &mut Cpu, seed: u32, salt: u64, fd: u16) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        wire_reent(c, &mut r);
        for j in 0..0x400 {
            c.bus.write8(OUT_3 + j as u32, 0xcc);
        }
        c.bus.write32(REENT_3 + 0x38, 1); // skip `__sinit`
        c.bus.write32(GLUE_2 + 0x4, 1);
        c.bus.write32(GLUE_2 + 0x8, FILE_4);
        c.bus.write32(GLUE_2, 0);
        c.bus.write32(REENT_3 + 0x1d8, GLUE_2);
        c.bus.write32(FILE_4, OUT_3); // _p
        c.bus.write32(FILE_4 + 0x4, 0); // _r
        c.bus.write32(FILE_4 + 0x8, 0x400); // _w
        c.bus.write16(FILE_4 + 0xc, 0x200); // __SWR
        c.bus.write16(FILE_4 + 0xe, fd); // _file
        c.bus.write32(FILE_4 + 0x10, OUT_3); // _bf base
        c.bus.write32(FILE_4 + 0x14, 0x100);
        c.bus.write32(FILE_4 + 0x1c, 0); // cookie
        c.bus.write32(FILE_4 + 0x24, 0x0014_06c0); // write fn
        c.bus.write32(FILE_4 + 0x28, 0x0014_06c0); // read fn
        c.bus.write32(FILE_4 + 0x54, REENT_3); // _data
        r
    }

    /// Boot-equivalent heap for the malloc family: the `_sbrk` start
    /// pointer plus the kernel `EndOfHeap` ceiling on a main thread.
    /// Without it every allocation returns NULL (and the test would pass
    /// vacuously). Call before setting up `A0`/regs.
    pub(crate) fn heap_init(c: &mut Cpu, r: &mut Rng) {
        wire_reent(c, r);
        c.bus.write32(0x0045_516c, 0x0090_0000);
        ssx3_ps2::kernel::start_main_thread(c, 0x0041_88c0, 0, 0);
        ssx3_ps2::platform::machine_of(&mut c.bus.plat).kernel.heap = 0x00a0_0000;
    }

    /// `schedule` replaces thread 1 (resetting its `EndOfHeap` ceiling to
    /// zero), so dtoa/malloc events setups must restore the ceiling after
    /// scheduling or every allocation fails and `_dtoa_r` spins.
    pub(crate) fn heap_schedule(c: &mut Cpu, r: &mut Rng, seed: u32, entry: u32) -> Events {
        let mode = schedule(c, r, seed, entry);
        ssx3_ps2::platform::machine_of(&mut c.bus.plat).kernel.heap = 0x00a0_0000;
        mode
    }

    /// Loads the game image and wires the global reent to scratch.
    pub(crate) fn wire_reent(c: &mut Cpu, r: &mut Rng) {
        elf_image(c);
        scramble(c, r);
        for i in 0..16 {
            c.bus.write32(REENT_3 + i * 4, 0);
        }
        c.bus.write32(0x0045_4944, REENT_3);
    }

    /// A double's bits, biased toward short decimals and edge magnitudes.
    /// Random cases are masked to finite values: NaN/Inf drive the shared
    /// `_dtoa_r` Bignum path, which needs boot-initialized reent state and
    /// spins on a scratch reent (both sides loop identically, so those are
    /// out of differential scope).
    pub(crate) fn dbl(seed: u32, r: &mut Rng) -> u64 {
        let fixed: [f64; 10] = [
            0.0,
            1.5,
            -1.5,
            123.456,
            -123.456,
            std::f64::consts::PI,
            10.0,
            0.1,
            1e10,
            -2.5e-3,
        ];
        if seed % 4 == 3 {
            // Random sign + mantissa, exponent forced normal ±(1.x).
            ((((r.next_u32() as u64) << 32) | r.next_u32() as u64) & 0x800f_ffff_ffff_ffff)
                | 0x3ff0_0000_0000_0000
        } else {
            fixed[seed as usize % fixed.len()].to_bits()
        }
    }

    /// A finite test double as bits (no NaN/Inf: those spin `_dtoa_r`).
    pub(crate) fn dbl_2(seed: u32, r: &mut Rng) -> u64 {
        const FIXED: [f64; 8] = [0.0, 1.5, -2.25, 123.456, -0.5, 3.14, 100.0, 0.001];
        if seed % 4 == 3 {
            // Random finite magnitude, `ndigits`-friendly.
            let neg = r.next_u32() & 1 == 0;
            let v = (r.next_u32() % 100000) as f64 / 1000.0 + 0.001;
            (if neg { -v } else { v }).to_bits()
        } else {
            FIXED[seed as usize % FIXED.len()].to_bits()
        }
    }

    /// `struct _reent` handed to the stdio functions.
    pub(crate) const REENT_3: u32 = DATA + 0x800;

    /// One glue link: count + one `FILE`.
    pub(crate) const GLUE: u32 = DATA + 0x900;

    /// Glue chain head for `FILE` tests.
    pub(crate) const GLUE_2: u32 = DATA + 0x1400;

    /// Scratch `dst` / `src` buffers for the string tests.
    pub(crate) const DST: u32 = DATA;

    /// Scratch for `decpt`/`sign`/`endptr` outputs.
    pub(crate) const SCR: u32 = DATA + 0x1000;

    /// The scratch `FILE`.
    pub(crate) const FILE_4: u32 = DATA + 0x1500;

    /// Output buffer for the `printf` family.
    pub(crate) const OUT_3: u32 = DATA + 0x1800;

    use crate::difftest::events::driven;

    use crate::difftest::fresh;

    use crate::difftest::run_generated;
    use crate::difftest::CYCLE_BUDGET;
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use VfprintfRArg::Int;
    use VfprintfRArg::Null;
    use VfprintfRArg::Str;

    /// The generated body.
    pub(crate) const DTOA_R_GENERATED: GuestFn = ee::s15::f_00422780__generated;

    /// Every loop head (resume point) of the original.
    pub(crate) const DTOA_R_HEADS: [u32; 12] = [
        DTOA_R_HEAD_RESULT_K,
        DTOA_R_HEAD_QUICK_DIVISOR,
        DTOA_R_HEAD_QUICK_SCALE,
        DTOA_R_HEAD_QUICK_SHORTEST,
        DTOA_R_HEAD_QUICK_FIXED,
        DTOA_R_HEAD_QUICK_TRIM,
        DTOA_R_HEAD_SMALL_INT,
        DTOA_R_HEAD_BUMP_UP,
        DTOA_R_HEAD_SHORTEST,
        DTOA_R_HEAD_FIXED,
        DTOA_R_HEAD_ROUND_OFF,
        DTOA_R_HEAD_TRIM_ZEROS,
    ];

    /// `struct _reent` fields the mprec helpers use: `_p5s`, `_freelist`.
    pub(crate) const DTOA_R_TEST_REENT_P5S: u32 = 0x48;

    pub(crate) const DTOA_R_TEST_REENT_FREELIST: u32 = 0x4c;

    /// Outputs (`*decpt`, `*sign`, `*rve`), pre-filled.
    pub(crate) const DTOA_R_TEST_DECPT: u32 = DATA + 0x1004;

    pub(crate) const DTOA_R_TEST_SIGN: u32 = DATA + 0x1008;

    pub(crate) const DTOA_R_TEST_RVE: u32 = DATA + 0x100c;

    pub(crate) const DTOA_R_TEST_FILL: u32 = 0x5a5a_5a5a;

    /// `_freelist[16]` and the Bigints on it: `DEPTH` per size class
    /// `k < KS` (`Balloc` pops them; larger ones come from the real heap).
    pub(crate) const DTOA_R_TEST_FREELIST: u32 = DATA + 0x3004;

    pub(crate) const DTOA_R_TEST_POOL: u32 = DATA + 0x4004;

    pub(crate) const DTOA_R_TEST_POOL_KS: u32 = 8;

    pub(crate) const DTOA_R_TEST_POOL_DEPTH: u32 = 12;

    pub(crate) const DTOA_R_TEST_WORD_FILL: u32 = 0xa5a5_a5a5;

    /// Gate word for `dtoa_r_fake_cmpdf2` in the machine's RAM.
    pub(crate) const DTOA_R_TEST_CMP_GATE: u32 = DATA + 0x2004;

    pub(crate) const DTOA_R_TEST_CMP_MAGIC: u32 = 0xd70a_c3f2;

    pub(crate) static DTOA_R_PREV_CMPDF2: std::sync::atomic::AtomicUsize =
        std::sync::atomic::AtomicUsize::new(0);

    /// `__cmpdf2` comparing denormals as IEEE doubles do, for fixtures that
    /// set the gate word. This build's soft-float reads a zero exponent field
    /// as zero, so `_dtoa_r` takes every denormal for `!d` and its denormal
    /// arm (`floatdidf`, `denorm = 1`, `i = be + 1075`) is dead in the game;
    /// with the fake the arm runs on the real `d2b` and Bignum helpers.
    pub(crate) fn dtoa_r_fake_cmpdf2(c: &mut Cpu) {
        if c.bus.read32(DTOA_R_TEST_CMP_GATE) != DTOA_R_TEST_CMP_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                &DTOA_R_PREV_CMPDF2,
                ee::s15::f_00412500__generated,
            );
        }
        let (a, b) = (f64::from_bits(c.g[A0][0]), f64::from_bits(c.g[A1][0]));
        let order: i32 = if a < b {
            -1
        } else if a == b {
            0
        } else {
            1
        };
        c.cycles += 10;
        c.g[V0][0] = sx(order as u32);
        c.pc = c.g[RA][0] as u32;
    }

    /// A denormal double (zero exponent field, non-zero fraction).
    pub(crate) fn dtoa_r_test_is_denormal(bits: u64) -> bool {
        bits & 0x7ff0_0000_0000_0000 == 0 && bits & DTOA_R_MANTISSA != 0
    }

    /// A previous result for `_result` (freed first), and its size class.
    pub(crate) const DTOA_R_TEST_OLD: u32 = DATA + 0x3804;

    pub(crate) const DTOA_R_TEST_OLD_K: u32 = 3;

    /// (value, mode, ndigits) for `dtoa_r_matches`, by the arms they reach.
    pub(crate) const DTOA_R_CASES: [(f64, u64, u64); 93] = [
        // Infinity, NaN, zero.
        (f64::INFINITY, 0, 0),
        (f64::NAN, 3, 2),
        (0.0, 0, 0),
        (0.0, 3, 5),
        // Shortest digits (modes 0, 1): the Bignum loop with mlo/mhi.
        (0.1, 0, 0),
        (0.12, 0, 0),
        (123.456, 0, 0),
        (0.3333333333333333, 0, 0),
        (0.6666666666666666, 1, 0),
        (3.141592653589793, 0, 0),
        (2.718281828459045, 1, 0),
        (1e22, 0, 0),
        (1e23, 0, 0),
        (0.3, 0, 0),
        (0.5, 2, 100),
        (1.7976931348623157e308, 2, 30),
        (7.0e-10, 0, 0),
        (6.02214076e23, 0, 0),
        (1.602176634e-19, 1, 0),
        (33.3, 0, 0),
        (0.007, 0, 0),
        (1e-5, 0, 0),
        (5e-5, 1, 0),
        (98765.4321, 1, 0),
        (1.5e300, 0, 0),
        (1.2345678901234567e-300, 0, 0),
        (123456789012345680.0, 0, 0),
        // Denormals (x in one word, x over a word; the denormal-aware
        // `__cmpdf2` fake lets them past the zero test) and the extremes.
        (5e-324, 0, 0),
        (1e-323, 0, 0),
        (2.2250738585072009e-308, 0, 0),
        (4.35e-310, 1, 0),
        (1.7976931348623157e308, 0, 0),
        // Powers of two (spec_case); integers above Int_max.
        (0.5, 0, 0),
        (2.2250738585072014e-308, 1, 0),
        (1.152921504606847e18, 0, 0),
        (9007199254740992.0, 0, 0),
        (9.5, 0, 0),
        // Modes outside 0..9, and a mode with junk in the high word.
        (123.456, u64::MAX, 0),
        (123.456, 10, 3),
        (0.1, 0x7fff_ffff, 0),
        (123.456, 0xffff_ffff_0000_0003, 2),
        // The quick path: ilim digits, Steele & White, scaling, failures.
        (123.456, 2, 5),
        (123.456, 3, 2),
        (123.456, 4, 5),
        (123.456, 5, 3),
        (1.996, 2, 3),
        (9.9996, 2, 4),
        (1.5, 2, 4),
        (1.2345, 4, 5),
        (0.999999, 4, 3),
        (2.5, 2, 1),
        (3.5, 2, 1),
        (0.25, 4, 1),
        (1e300, 2, 5),
        (1e35, 2, 3),
        (1e-35, 2, 3),
        (1.234e-5, 2, 4),
        (0.09999999999999999, 3, 1),
        (0.09999999999999999, 2, 3),
        (0.6, 3, 0),
        (0.4, 3, 0),
        (0.5, 3, 0),
        (0.5000000000000001, 3, 0),
        (0.001, 3, 0),
        // Small integers.
        (1.0, 0, 0),
        (123.0, 7, (-3i64) as u64),
        (623.0, 7, (-3i64) as u64),
        (123.0, 7, (-4i64) as u64),
        (123.0, 7, (-1i64) as u64),
        (135.0, 6, 2),
        (999.0, 6, 2),
        // Bignum digits for modes 2..5.
        (0.1996, 6, 3),
        (0.5, 6, 4),
        (1.234e-10, 8, 5),
        (123.456, 9, (-5i64) as u64),
        // Boundaries no earlier row hits: the result_k loop at i == 24
        // and i == 20 + j, the quick path at ilim == 15.
        (0.1, 2, 24),
        (0.1, 2, 15),
        (0.1, 2, 28),
        // The quick path with k estimated as -1, d < 1 and ilim == 0.
        (0.09999999999999999, 3, 0),
        // The shortest/fast-fail ties: r == eps, 1 - r == eps, r == 0.5 + eps.
        (1.4999999999999978, 4, 1),
        (1.5000000000000022, 4, 1),
        (1.5000000000000022, 2, 1),
        // The small-int tie with an even last digit.
        (125.0, 6, 2),
        // The fives step with m5 == 0 (b5 == ilim - 1, no runaway).
        (0.0123, 8, 3),
        (123.456, 9, (-3i64) as u64),
        // The normalise shift with i == 4, b2 == 0, s2 == 0, m2 == 0.
        (0.003, 0, 0),
        (1e53, 6, 3),
        (16.000000059604645, 6, 3),
        // The shortest loop with j == 0, and the low arm with j1 == 0.
        (18014398509481992.0, 0, 0),
        (18014398509481992.0, 1, 0),
        (9007199254740994.0, 0, 0),
        // The `lshift` tie-break (even, then odd).
        (1125899906842624.25, 0, 0),
        (1125899906842624.75, 0, 0),
    ];

    /// The pool of free Bigints: size classes `k < KS`, `DEPTH` each, their
    /// words filled so a missing store or terminator shows.
    pub(crate) fn dtoa_r_test_pool(c: &mut Cpu) {
        let mut at = DTOA_R_TEST_POOL;
        for k in 0..DTOA_R_TEST_POOL_KS {
            let maxwds = 1u32 << k;
            let mut head = 0;
            for _ in 0..DTOA_R_TEST_POOL_DEPTH {
                c.bus.write32(at, head);
                c.bus.write32(at + DTOA_R_BIGINT_K, k);
                c.bus.write32(at + DTOA_R_BIGINT_MAXWDS, maxwds);
                c.bus.write32(at + DTOA_R_BIGINT_SIGN, DTOA_R_TEST_FILL);
                c.bus.write32(at + DTOA_R_BIGINT_WDS, DTOA_R_TEST_FILL);
                for w in 0..maxwds {
                    c.bus
                        .write32(at + DTOA_R_BIGINT_X + 4 * w, DTOA_R_TEST_WORD_FILL);
                }
                head = at;
                at += DTOA_R_BIGINT_X + 4 * maxwds;
            }
            c.bus.write32(DTOA_R_TEST_FREELIST + 4 * k, head);
        }
    }

    /// One `_dtoa_r(REENT_3, value, mode, ndigits, decpt, sign, rve)` call on
    /// a real heap with a primed Bigint free list; `old` puts a previous
    /// result in `_result`, `rve` passes the end pointer. The frame's
    /// unwritten slots (`spec_case` for modes 2..5) hold non-zero junk.
    pub(crate) fn dtoa_r_setup(
        c: &mut Cpu,
        salt: u32,
        value: u64,
        mode: u64,
        ndigits: u64,
        negative: bool,
        old: bool,
        rve: bool,
    ) -> Rng {
        let mut r = Rng(0x0042_2780 ^ (salt as u64) << 20);
        heap_init(c, &mut r);
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00412500),
            dtoa_r_fake_cmpdf2,
            &DTOA_R_PREV_CMPDF2,
        );
        if dtoa_r_test_is_denormal(value) {
            c.bus.write32(DTOA_R_TEST_CMP_GATE, DTOA_R_TEST_CMP_MAGIC);
        }
        c.pc = DTOA_R_ENTRY;
        c.g[RA][0] = crate::difftest::RA as u64;
        dtoa_r_test_pool(c);
        c.bus.write32(
            REENT_3 + DTOA_R_REENT_RESULT,
            if old { DTOA_R_TEST_OLD } else { 0 },
        );
        c.bus
            .write32(REENT_3 + DTOA_R_REENT_RESULT_K, DTOA_R_TEST_OLD_K);
        c.bus.write32(REENT_3 + DTOA_R_TEST_REENT_P5S, 0);
        c.bus
            .write32(REENT_3 + DTOA_R_TEST_REENT_FREELIST, DTOA_R_TEST_FREELIST);
        for w in 0..8 {
            c.bus.write32(DTOA_R_TEST_OLD + 4 * w, DTOA_R_TEST_FILL);
        }
        for out in [DTOA_R_TEST_DECPT, DTOA_R_TEST_SIGN, DTOA_R_TEST_RVE] {
            c.bus.write32(out, DTOA_R_TEST_FILL);
        }
        let sp = c.g[SP][0] as u32;
        for w in 0..DTOA_R_FRAME / 4 {
            c.bus
                .write32(sp - DTOA_R_FRAME + 4 * w, DTOA_R_TEST_FILL ^ w);
        }
        c.g[A0][0] = REENT_3 as u64;
        c.g[A1][0] = value | (negative as u64) << 63;
        c.g[A2][0] = mode;
        c.g[A3][0] = ndigits;
        c.g[T0][0] = DTOA_R_TEST_DECPT as u64;
        c.g[T1][0] = DTOA_R_TEST_SIGN as u64;
        c.g[T2][0] = if rve { DTOA_R_TEST_RVE as u64 } else { 0 };
        r
    }

    /// The main fixture: case `seed / 4`, sign `seed % 2`, and on `seed / 2
    /// % 2` an old result with no end pointer.
    pub(crate) fn dtoa_r_case(c: &mut Cpu, seed: u32) {
        let (value, mode, ndigits) = DTOA_R_CASES[(seed / 4) as usize % DTOA_R_CASES.len()];
        let old = seed / 2 % 2 == 1;
        dtoa_r_setup(
            c,
            seed,
            value.to_bits(),
            mode,
            ndigits,
            seed % 2 == 1,
            old,
            !old,
        );
    }

    thread_local! {
        /// (pc, cycles) of each event check of a dry run.
        static DTOA_R_CHECKS: RefCell<Vec<(u32, u64)>> = const { RefCell::new(Vec::new()) };
    }

    /// Event hook of a dry run: record the check, never deliver.
    pub(crate) fn dtoa_r_record_check(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < CYCLE_BUDGET,
            "dry run past the cycle budget at {:#x}",
            c.pc
        );
        DTOA_R_CHECKS.with(|v| v.borrow_mut().push((c.pc, c.cycles)));
        false
    }

    /// Run the generated body with every event check (its own and its
    /// callees') recorded as (pc, cycles), in order.
    pub(crate) fn dtoa_r_check_sites(c: &mut Cpu) -> Vec<(u32, u64)> {
        DTOA_R_CHECKS.with(|v| v.borrow_mut().clear());
        c.next_event = 0;
        c.hooks.event = dtoa_r_record_check;
        DTOA_R_GENERATED(c);
        DTOA_R_CHECKS.with(|v| std::mem::take(&mut *v.borrow_mut()))
    }

    /// The main fixture reaches every loop head's back edge and the arms
    /// visible in the calls: the old result freed, a denormal (`floatdidf`),
    /// the 1e256 pre-division, `S *= 5` (`ilim == 0`, mode 3), the
    /// `spec_case` copy (`memcpy` then `lshift(mhi, 1)`), `mdiff` (shortest
    /// Bignum digits) and `quorem`.
    #[test]
    fn dtoa_r_reaches_arms() {
        let mut heads = BTreeSet::new();
        let mut arms = BTreeSet::new();
        for seed in 0..4 * DTOA_R_CASES.len() as u32 {
            let mut c = fresh();
            dtoa_r_case(&mut c, seed);
            ssx3_ee_rt::prof::trace::start();
            let sites = dtoa_r_check_sites(&mut c);
            let calls = ssx3_ee_rt::prof::trace::take();
            heads.extend(
                sites
                    .iter()
                    .map(|s| s.0)
                    .filter(|pc| DTOA_R_HEADS.contains(pc)),
            );
            for (i, k) in calls.iter().enumerate() {
                let (target, a1, a2) = (k[0] as u32, k[2], k[3]);
                let next = calls.get(i + 1).map(|n| (n[0] as u32, n[3]));
                if target == callee::BFREE.addr && a1 == DTOA_R_TEST_OLD as u64 {
                    arms.insert("old result");
                }
                if target == callee::FLOATDIDF.addr {
                    arms.insert("denormal");
                }
                if target == callee::DIVDF3.addr && a1 == 1e256f64.to_bits() {
                    arms.insert("bletch");
                }
                if target == callee::MULTADD.addr && a2 == 5 {
                    arms.insert("S times 5");
                }
                if target == callee::MEMCPY.addr && next == Some((callee::LSHIFT.addr, 1)) {
                    arms.insert("spec_case copy");
                }
                if target == callee::MDIFF.addr {
                    arms.insert("mdiff");
                }
                if target == callee::QUOREM.addr {
                    arms.insert("quorem");
                }
            }
        }
        for head in DTOA_R_HEADS {
            assert!(heads.contains(&head), "loop head {head:#x} never looped");
        }
        for arm in [
            "old result",
            "denormal",
            "bletch",
            "S times 5",
            "spec_case copy",
            "mdiff",
            "quorem",
        ] {
            assert!(arms.contains(arm), "arm `{arm}` never reached");
        }
    }

    crate::difftest::events::driven!(dtoa_r_gen_driven, ee::s15::f_00422780__generated);

    thread_local! {
        /// Heads the hand side was re-entered at (this test thread).
        static DTOA_R_RESUMED: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
    }

    /// The `FILE` written through.
    pub(crate) const VFPRINTF_R_TEST_FILE: u32 = DATA + 0x40;

    /// The format string (odd address: it is read bytewise).
    pub(crate) const VFPRINTF_R_TEST_FMT: u32 = DATA + 0x103;

    /// The `va_list`: one 8-byte slot per argument.
    pub(crate) const VFPRINTF_R_TEST_ARGS: u32 = DATA + 0x408;

    /// `%s` strings, 0x40 apart (odd addresses).
    pub(crate) const VFPRINTF_R_TEST_STRS: u32 = DATA + 0x801;

    /// The `%n` target.
    pub(crate) const VFPRINTF_R_TEST_COUNT: u32 = DATA + 0xa08;

    /// `_p`: the string buffer (odd address).
    pub(crate) const VFPRINTF_R_TEST_OUT: u32 = DATA + 0x1003;

    /// The reent in `a0` (unused by the body).
    pub(crate) const VFPRINTF_R_TEST_REENT: u32 = DATA + 0x2010;

    /// `vfprintf_BufferedWrite`'s static state: the count, the cursor and
    /// the buffer it resets the cursor to.
    pub(crate) const VFPRINTF_R_TEST_BW_COUNT: u32 = 0x0045_4cd8;

    pub(crate) const VFPRINTF_R_TEST_BW_CURSOR: u32 = 0x0045_4cdc;

    pub(crate) const VFPRINTF_R_TEST_BW_BUFFER: u32 = 0x0052_ae98;

    /// One argument slot.
    #[derive(Clone, Copy)]
    pub(crate) enum VfprintfRArg {
        /// An integer (the whole 8-byte slot).
        Int(i64),
        /// A NUL-terminated string.
        Str(&'static [u8]),
        /// A null `%s` pointer.
        Null,
    }

    pub(crate) struct VfprintfRCase {
        pub(crate) fmt: &'static [u8],
        pub(crate) args: &'static [VfprintfRArg],
    }

    /// Write the format, the arguments and a `FILE` for `mode`:
    /// 0. a real file whose flags/file word is 0 (`_file` becomes 1);
    /// 1. a real file on descriptor 3 with `_w` 0, its buffered-write
    ///    buffer nearly full (a flush runs mid-format);
    /// 2. a string buffer with room;
    /// 3. a string buffer that fills partway (`room` bytes);
    /// 4. a full string buffer.
    pub(crate) fn vfprintf_r_setup(
        c: &mut Cpu,
        seed: u32,
        case: &VfprintfRCase,
        mode: u32,
        room: u32,
    ) {
        let mut r = Rng(0x0041_b728 ^ (seed as u64) << 16);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        // Junk over the frame, the output and the %n target: every store shows.
        fill(c, &mut r, crate::difftest::SP - 0x300, 0xc0);
        for i in 0..0x200 {
            c.bus.write8(VFPRINTF_R_TEST_OUT + i, 0xee);
        }
        c.bus.write64(VFPRINTF_R_TEST_COUNT, 0xdddd_dddd_dddd_dddd);

        let (flags, fd, w) = match mode {
            0 => (0u16, 0u16, 0x400u32),
            1 => (0x0008, 3, 0),
            2 => (0x0208, 0, 0x400),
            3 => (0x0208, 0, room),
            _ => (0x0208, 0, 0),
        };
        let file = VFPRINTF_R_TEST_FILE;
        c.bus.write32(file + VFPRINTF_R_FILE_P, VFPRINTF_R_TEST_OUT);
        c.bus.write32(file + 0x4, 0); // _r
        c.bus.write32(file + VFPRINTF_R_FILE_W, w);
        c.bus.write16(file + VFPRINTF_R_FILE_FLAGS, flags);
        c.bus.write16(file + VFPRINTF_R_FILE_FD, fd);
        c.bus.write32(file + 0x10, VFPRINTF_R_TEST_OUT); // _bf._base
        c.bus.write32(file + VFPRINTF_R_FILE_BF_SIZE, 0x123 + room);
        c.bus.write32(file + 0x54, VFPRINTF_R_TEST_REENT); // _data
        c.bus
            .write32(VFPRINTF_R_TEST_BW_COUNT, if mode == 1 { 120 } else { 0 });
        c.bus
            .write32(VFPRINTF_R_TEST_BW_CURSOR, VFPRINTF_R_TEST_BW_BUFFER);

        for (i, b) in case.fmt.iter().enumerate() {
            c.bus.write8(VFPRINTF_R_TEST_FMT + i as u32, *b);
        }
        c.bus.write8(VFPRINTF_R_TEST_FMT + case.fmt.len() as u32, 0);
        for (i, arg) in case.args.iter().enumerate() {
            let value = match *arg {
                Int(v) => v as u64,
                Null => 0,
                Str(s) => {
                    let at = VFPRINTF_R_TEST_STRS + 0x40 * i as u32;
                    for (j, b) in s.iter().enumerate() {
                        c.bus.write8(at + j as u32, *b);
                    }
                    c.bus.write8(at + s.len() as u32, 0);
                    at as u64
                }
            };
            c.bus.write64(VFPRINTF_R_TEST_ARGS + 8 * i as u32, value);
        }

        c.g[A0][0] = sx(VFPRINTF_R_TEST_REENT);
        c.g[A1][0] = sx(VFPRINTF_R_TEST_FILE);
        c.g[A2][0] = sx(VFPRINTF_R_TEST_FMT);
        c.g[A3][0] = sx(VFPRINTF_R_TEST_ARGS);
        c.pc = VFPRINTF_R_ENTRY;
    }

    /// The names of `vfprintf_r_arm` are the game's table words.
    #[test]
    fn vfprintf_r_arms_match_the_table() {
        use vfprintf_r_arm as arm;
        let mut c = fresh();
        elf_image(&mut c);
        let named: &[(&[u8], u32)] = &[
            (b" ", arm::SPACE),
            (b"#", arm::ALT),
            (b"'", arm::GROUP),
            (b"*", arm::STAR),
            (b"-", arm::MINUS),
            (b"+", arm::PLUS),
            (b".", arm::DOT),
            (b"0", arm::ZERO),
            (b"123456789", arm::DIGIT),
            (b"L", arm::LONG_DOUBLE),
            (b"h", arm::SHORT),
            (b"l", arm::LONG),
            (b"q", arm::QUAD),
            (b"c", arm::CHAR),
            (b"D", arm::LONG_DECIMAL),
            (b"di", arm::DECIMAL),
            (b"eEfgG", arm::FLOAT),
            (b"n", arm::COUNT),
            (b"O", arm::LONG_OCTAL),
            (b"o", arm::OCTAL),
            (b"p", arm::POINTER),
            (b"s", arm::STRING),
            (b"U", arm::LONG_UNSIGNED),
            (b"u", arm::UNSIGNED),
            (b"X", arm::HEX_UPPER),
            (b"x", arm::HEX_LOWER),
        ];
        for i in 0..VFPRINTF_R_SPEC_COUNT as u32 {
            let ch = (VFPRINTF_R_SPEC_FIRST + i) as u8;
            let want = named
                .iter()
                .find(|(chars, _)| chars.contains(&ch))
                .map_or(arm::OTHER, |&(_, target)| target);
            let word = c.bus.read32(VFPRINTF_R_SPEC_TABLE + 4 * i);
            assert_eq!(word, want, "table word for {:?}", ch as char);
        }
    }

    /// Run the generated body on `case` into a string buffer with room;
    /// returns (cycles, return value, output).
    pub(crate) fn vfprintf_r_generated_run(case: &VfprintfRCase) -> (u64, u32, Vec<u8>) {
        let mut c = fresh();
        vfprintf_r_setup(&mut c, 0, case, 2, 0);
        let before = c.cycles;
        run_generated(&mut c, ee::s15::f_0041b728__generated);
        let n = c.g[V0][0] as u32;
        let out = (0..n.min(0x200))
            .map(|i| c.bus.read8(VFPRINTF_R_TEST_OUT + i))
            .collect();
        (c.cycles - before, n, out)
    }

    /// The fixtures reach the arms they claim: the generated body prints
    /// what C's printf prints for formats that go through the sign, both
    /// blank pads, the zero pads (more than 16 wide), the precision, octal,
    /// hex with and without prefix, `%c`, `%s` (null, clipped), `%p`, long
    /// long and an unknown conversion.
    #[test]
    fn vfprintf_r_fixtures_print() {
        #[rustfmt::skip]
        let cases: &[(VfprintfRCase, &[u8])] = &[
            (VfprintfRCase { fmt: b"plain text", args: &[] }, b"plain text"),
            (VfprintfRCase { fmt: b"a%%b", args: &[] }, b"a%b"),
            (VfprintfRCase { fmt: b"ab%yc", args: &[] }, b"abyc"),
            (VfprintfRCase { fmt: b"%d", args: &[Int(i32::MIN as i64)] }, b"-2147483648"),
            (VfprintfRCase { fmt: b"%5d", args: &[Int(42)] }, b"   42"),
            (VfprintfRCase { fmt: b"%-5d|", args: &[Int(42)] }, b"42   |"),
            (VfprintfRCase { fmt: b"%05d", args: &[Int(-42)] }, b"-0042"),
            (VfprintfRCase { fmt: b"%+d", args: &[Int(42)] }, b"+42"),
            (VfprintfRCase { fmt: b"% d", args: &[Int(42)] }, b" 42"),
            (VfprintfRCase { fmt: b"%.3d", args: &[Int(42)] }, b"042"),
            (VfprintfRCase { fmt: b"[%.0d]", args: &[Int(0)] }, b"[]"),
            (VfprintfRCase { fmt: b"%o", args: &[Int(8)] }, b"10"),
            (VfprintfRCase { fmt: b"%#o", args: &[Int(8)] }, b"010"),
            (VfprintfRCase { fmt: b"%x", args: &[Int(255)] }, b"ff"),
            (VfprintfRCase { fmt: b"%#X", args: &[Int(0xdead_beef)] }, b"0XDEADBEEF"),
            (VfprintfRCase { fmt: b"%#x", args: &[Int(0)] }, b"0"),
            (VfprintfRCase { fmt: b"%p", args: &[Int(0x0080_1234)] }, b"0x801234"),
            (VfprintfRCase { fmt: b"%llx", args: &[Int(-1)] }, b"ffffffffffffffff"),
            (VfprintfRCase { fmt: b"%lld", args: &[Int(i64::MIN)] }, b"-9223372036854775808"),
            (VfprintfRCase { fmt: b"%c", args: &[Int(b'A' as i64)] }, b"A"),
            (VfprintfRCase { fmt: b"%s", args: &[Null] }, b"(null)"),
            (VfprintfRCase { fmt: b"%.2s", args: &[Str(b"hello")] }, b"he"),
            (VfprintfRCase { fmt: b"%10s", args: &[Str(b"hi")] }, b"        hi"),
            (VfprintfRCase { fmt: b"%20s", args: &[Str(b"x")] }, b"                   x"),
            (VfprintfRCase { fmt: b"%-20s|", args: &[Str(b"x")] }, b"x                   |"),
            (VfprintfRCase { fmt: b"%020d", args: &[Int(-1)] }, b"-0000000000000000001"),
            (VfprintfRCase { fmt: b"%.20d", args: &[Int(7)] }, b"00000000000000000007"),
        ];
        for (case, want) in cases {
            let (_, n, out) = vfprintf_r_generated_run(case);
            assert_eq!(
                out,
                want.to_vec(),
                "{:?} printed {:?}",
                String::from_utf8_lossy(case.fmt),
                String::from_utf8_lossy(&out)
            );
            assert_eq!(n as usize, want.len());
        }
    }

    /// Flag and modifier arms, by their cost in the generated body: each
    /// pair differs only in that arm, so the difference is the arm's own
    /// block charges plus the parse steps around it (read 1, advance 1,
    /// range check 4, table jump 6). The base of each pair is the same
    /// conversion without the flag.
    #[test]
    fn vfprintf_r_flag_arm_costs() {
        // (format, args, base format, base args, extra cycles)
        #[rustfmt::skip]
        let pairs: &[(&[u8], &[VfprintfRArg], &[u8], &[VfprintfRArg], u64)] = &[
            // '#' 2 (ALT is unused by %d).
            (b"%#d", &[Int(5)], b"%d", &[Int(5)], 12 + 2),
            // '\'' 2, 'h' 2, 'L' 2, 'q' 2 (unused by %s).
            (b"%'s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            (b"%hs", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            (b"%Ls", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            (b"%qs", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            // ' ' with no sign yet 3+3 (%s clears the sign).
            (b"% s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 6),
            // A second ' ' 3, reading the next character itself.
            (b"%  s", &[Str(b"ab")], b"% s", &[Str(b"ab")], 11 + 3),
            // '+' 3.
            (b"%+s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 3),
            // 'l' 4 not followed by 'l'.
            (b"%ls", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 4),
            // "ll": 'l' 4, 1, then 'q' 2.
            (b"%lld", &[Int(5)], b"%qd", &[Int(5)], 4 + 1),
            // '-' 2: no blank-pad test before (5+1), one after (4).
            (b"%-s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2 - 6 + 4),
            // '0' 2: the zero-pad test (5+1) replaces the blank-pad one.
            (b"%0s", &[Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 2),
            // '*' 4 with a width of 0.
            (b"%*s", &[Int(0), Str(b"ab")], b"%s", &[Str(b"ab")], 12 + 4),
            // A width digit: 3, one digit 8, store 2, then a second
            // dispatch of the conversion character (range check 4, jump 6;
            // no read or advance: the digit loop already did both).
            (b"%1s", &[Str(b"abc")], b"%s", &[Str(b"abc")], 3 + 8 + 2 + 10),
            // Two width digits (a back edge through the digit loop).
            (b"%12s", &[Str(b"abcdefghijkl")], b"%s", &[Str(b"abcdefghijkl")], 3 + 16 + 2 + 10),
            // ".0": 4, digit test 4, 1, one digit 8, 5, the second dispatch
            // (10); then the number clears ZEROPAD (2).
            (b"%.0d", &[Int(5)], b"%d", &[Int(5)], 22 + 10 + 2),
            // ".*" with 0: 4+7, then ZEROPAD cleared (2).
            (b"%.*d", &[Int(0), Int(5)], b"%d", &[Int(5)], 12 + 11 + 2),
            // ".*" with a negative precision (none): 4+7.
            (b"%.*d", &[Int(-5), Int(5)], b"%d", &[Int(5)], 12 + 11),
            // 'D' 1 then 'd', against "ld" ('l' 4 plus a parse step).
            (b"%ld", &[Int(5)], b"%D", &[Int(5)], 12 + 4 - 1),
            (b"%lo", &[Int(5)], b"%O", &[Int(5)], 12 + 4 - 1),
            (b"%lu", &[Int(5)], b"%U", &[Int(5)], 12 + 4 - 1),
            // 'h' 2 plus the halfword fetch (2 against 1).
            (b"%hd", &[Int(5)], b"%d", &[Int(5)], 12 + 2 + 1),
            // '#' on a zero hex value: 2, and the 2-cycle prefix test.
            (b"%#x", &[Int(0)], b"%x", &[Int(0)], 12 + 2 + 2),
        ];
        for &(fmt, args, base_fmt, base_args, extra) in pairs {
            let (cost, ..) = vfprintf_r_generated_run(&VfprintfRCase { fmt, args });
            let (base, ..) = vfprintf_r_generated_run(&VfprintfRCase {
                fmt: base_fmt,
                args: base_args,
            });
            assert_eq!(
                cost.wrapping_sub(base),
                extra,
                "{:?} against {:?}",
                String::from_utf8_lossy(fmt),
                String::from_utf8_lossy(base_fmt)
            );
        }
    }

    driven!(vfprintf_r_gen_driven, ee::s15::f_0041b728__generated);

    thread_local! {
        /// Where `vfprintf_r_record_event` was called (this test thread).
        static VFPRINTF_R_EVENT_PCS: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    // Cycle totals, from the generated block charges: prologue 15; lock 30
    // and the last unlock 20 (`__malloc_lock`/`__malloc_unlock` with their
    // syscall stubs); nested in the fallback malloc the lock is 24 and its
    // unlock 10, so `_malloc_r` costs its own case's total less 16 (top
    // split 139 -> 123, exact small bin 101 -> 85, extend then split
    // 164 -> 148, extend still short 153 -> 137); the `_free_r` fake 3;
    // `memcpy`'s byte loop 13 + 7 n. Common parts: entry to the grow test
    // 64 (61 with the short `request2size` arm), split join 1, split
    // without remainder 33 and with one 44 (incl. the free and the unlock),
    // return 12. Inline copies: 9 / 17 / 25 / 25 + last pair + 9 cycles for
    // 3 / 5 / 7 / 9 words.

    // ------------------------------------------------------------ fixtures

    thread_local! {
        /// The `pc` of each event delivered on this test thread, in order.
        static MPREC_T_DELIVERED: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    // ------------------------------------------------------------ _Balloc

    // ----------------------------------------------------------- __multadd

    driven!(multadd_gen_driven, ee::s15::f_004205f0__generated);

    // ---------------------------------------------------------- __multiply

    driven!(multiply_gen_driven, ee::s15::f_004209b0__generated);

    // --------------------------------------------------------------- __b2d

    // ------------------------------------------------------------- __ratio

    /// Seeds for the syscall-glue fixtures (independent digits).
    pub(crate) const SEEDS_4: u32 = 96;

    pub(crate) const TTY_WORD: u32 = TTY_FLAG + TTY_FLAG_OFF;

    /// Fixture base: scrambled machine, cop0 Status from the seed (bit
    /// `0x10000` steers the `sbrk` wait; the low bit steers its `ei`).
    pub(crate) fn glue_machine(c: &mut Cpu, seed: u32, status: u32) -> Rng {
        let mut r = machine(c, seed, 0x4342, 0);
        c.g[T0][0] = status as u64;
        c.mtc0(T0, 12);
        c.g[A0][0] = (r.next_u32() % 0x2000) as u64;
        c.g[A1][0] = (DATA + 0x1000) as u64;
        c.g[A2][0] = (1 + r.next_u32() % 16) as u64;
        for i in 0..16 {
            c.bus.write8((DATA + 0x1000) + i, 0xa0 + (i as u8));
        }
        r
    }

    #[test]
    fn write_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            glue_machine(c, seed, 0);
            let mut r = Rng(0x4368 ^ seed as u64);
            // fd: 0 and 3+ take the `-1` path; 1-2 reach the tty.
            c.g[A0][0] = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3 + r.next_u32() as u64 % 8,
                _ => 1 + r.next_u32() as u64 % 2,
            };
            // Tty already open on odd seeds; even seeds run `TtyInit`.
            let init_path = seed % 2 == 0;
            c.bus.write32(TTY_WORD, (!init_path) as u32);
            // A busy tty makes `TtyWrite` report `-1` at once (its send
            // and poll loops need live Deci2 state).
            c.bus.write32(0x0052_b8dc, (seed % 3 == 0) as u32);
            // Fail the open on every fourth init seed: force the
            // `Deci2Call` inside `sceDeci2Open` (fake call 1; call 0 is
            // `FlushCache`) negative, so `TtyInit` reports failure.
            if init_path && seed % 8 < 4 {
                c.bus.write32(LOG_RESULTS + 4, 0xffff_ffff);
            }
        };
        check_paths(
            ee::s15::f_00424368__generated,
            write,
            SEEDS_4,
            &[17, 49, 84, 1101522],
            &setup,
        );
    }

    #[test]
    fn read_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            glue_machine(c, seed, 0);
            let mut r = Rng(0x43e8 ^ seed as u64);
            // Only fd 0 reaches the tty.
            c.g[A0][0] = match seed % 4 {
                0 => 0,
                1 => 0,
                _ => 1 + r.next_u32() as u64 % 8,
            };
            c.bus.write32(TTY_WORD, (seed % 2) as u32);
            // A zero count makes `TtyRead` return 0 at once (its ring
            // loops need live Deci2 state, which no fixture builds).
            c.g[A2][0] = 0;
            c.bus.write32(0x0052_b8dc, 0);
            // Fail the open on every fourth init seed (same forcing as
            // `write_matches`: the `Deci2Call` result goes negative).
            if seed % 2 == 0 && seed % 8 < 4 {
                c.bus.write32(LOG_RESULTS + 4, 0xffff_ffff);
            }
        };
        check_paths(
            ee::s15::f_004243e8__generated,
            read,
            SEEDS_4,
            &[15, 41, 84, 138],
            &setup,
        );
    }

    #[test]
    fn open_matches() {
        check_paths(
            ee::s15::f_00424460__generated,
            open,
            SEEDS_4,
            &[13],
            &|c, seed| {
                glue_machine(c, seed, 0);
            },
        );
    }

    #[test]
    fn close_matches() {
        check_paths(
            ee::s15::f_00424488__generated,
            close,
            SEEDS_4,
            &[2],
            &|c, seed| {
                glue_machine(c, seed, 0);
            },
        );
    }
}
