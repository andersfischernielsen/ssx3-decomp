//! `quadtree_6` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-6`): the UTF-16 string helpers (`UStr_Find` through
//! `UStr_ToEscapedAscii`) and the GameLink allocator/thread/mutex wrappers.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies' (same-unit calls
//! included). `UStr_sprintf` keeps the old `0x80`-byte varargs frame as an accepted `with_stack`
//! bridge: the typed body fills the spilled register/FPU save area and lends it to one
//! `UStr_vsprintf` call (no read-back). `UStr_NCmp` is dispatcher-shaped in the original; its
//! adapter accepts the entry and the loop-head resume address `0x003dbde8` and hands any other
//! resume `pc` to the generated body through `jump_out`.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back / passed on across calls; implemented and boundary-tested here for the record, the
//! old register-level bodies stay in `ssx3-game`):
//!
//! - `UStr_FormatFloat` (0x003d_c068): its `0x70`-byte frame holds the 32-bit `exp` word at
//!   `frame+0` and the `sign` word at `frame+4`, written by legacy `fcvt` (0x0041_8d48) through
//!   `a2 = frame+0` and `a3 = frame|4`; the body reads `exp` back (`lw(sp)`) after the `strlen`
//!   (0x0041_6810) call. Exact frontier: the two-word out-pair `frame+0..frame+7` /
//!   `fcvt` (0x0041_8d48), read at `frame+0` after 0x0041_6810.
//! - `UStr_FormatNumberField` (0x003d_c148): its `0x1a0`-byte frame holds the `0x100`-byte UTF-16
//!   digit buffer at `frame+0..frame+0xff` (text pointer starts at `frame+0xfe`). Legacy
//!   `UStr_FormatUInt` (0x003d_bfd8), `UStr_FormatInt` (0x003d_c038) or `UStr_FormatFloat`
//!   (0x003d_c068) write the digits backwards through `a0 = text`; the body then reads the buffer
//!   back through legacy `UStr_Len` (0x003d_bca0) and copies it with legacy `UStr_Cpy`
//!   (0x003d_be20) before updating `*cursor`. Exact frontier: the callee-written digit buffer
//!   `frame+0..frame+0xff` between the format call and the `UStr_Len`/`UStr_Cpy` calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! accepted `UStr_sprintf` varargs bridge and the held scratch above), stale argument registers
//! for callees that ignore them, event back-edge delivery timing (native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due), and incidental leftover registers of
//! the void entry (the deterministic trailing `v0 = 0` of the escaping/conversion helpers is
//! kept). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const USTR_LEN: u32 = 0x003d_bca0;
const USTR_NCMP: u32 = 0x003d_bdd0;
const USTR_CPY: u32 = 0x003d_be20;
const USTR_NCPY: u32 = 0x003d_be40;
const USTR_SUBSTITUTE_ARGS: u32 = 0x003d_bef0;
const USTR_FORMAT_UINT: u32 = 0x003d_bfd8;
const USTR_VSPRINTF: u32 = 0x003d_c450;
const SPRINTF: u32 = 0x0041_7828;

const GAME_LINK_ALLOC: u32 = 0x002c_28c0;
const GAME_LINK_FREE: u32 = 0x002c_28f8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_FREE_2523A8: u32 = 0x0025_23a8;
const MEM_MAN_RESIZE_BLOCK: u32 = 0x0031_9bd8;
const MUTEX_CREATE: u32 = 0x003e_5698;
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const THREAD_CREATEPARAM: u32 = 0x003e_50c8;
const THREAD_YIELD: u32 = 0x003e_5398;
const TIMER_GETTICK: u32 = 0x003e_4e98;
const EA_MEM_COPY: u32 = 0x003e_6574;

/// String constants the GameLink wrappers pass to the allocator/thread helpers.
const GAMELINK_NAME: u64 = 0x0048_6030;
const THREAD_STACK_NAME: u64 = 0x0048_6088;
const MUTEX_NAME: u64 = 0x004a_3898;
const THREAD_PRIORITY: u64 = 0x63;
const MEM_MAN_MUTEX: u64 = 0x0053_8b00;

/// Loop back-edge heads of the event checks.
const USTR_FIND_HEAD: u32 = 0x003d_bd58;
const USTR_NCMP_HEAD: u32 = 0x003d_bde8;
const USTR_NCMP_ENTRY: u32 = 0x003d_bdd0;
const USTR_NCMP_END: u32 = 0x003d_be1c;
const USTR_NCPY_HEAD: u32 = 0x003d_be58;
const USTR_FROM_ASCII_HEAD: u32 = 0x003d_bea0;
const USTR_SUBSTITUTE_HEAD: u32 = 0x003d_bf38;
const USTR_FORMAT_UINT_HEAD: u32 = 0x003d_bff8;
const USTR_FROM_ESCAPED_HEAD: u32 = 0x003d_ca58;
const USTR_FROM_ESCAPED_INNER: u32 = 0x003d_ca98;
const USTR_TO_ESCAPED_HEAD: u32 = 0x003d_cb60;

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

/// Run `f` with `sp` lowered by `size` bytes (the old frame base); restore `sp` only when the
/// body returns normally, as the generated prologue/epilogue does.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(size));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

fn divu(n: u32, d: u32) -> (u32, u32) {
    if d == 0 {
        (u32::MAX, n)
    } else {
        (n / d, n % d)
    }
}

// --- UStr_Find (0x003dbd18). -------------------------------------------------------------------

/// `u16* UStr_Find(const u16* haystack, const u16* needle)` (0x003dbd18): the first UTF-16
/// offset in `haystack` where `needle` occurs (an empty needle matches a non-empty haystack at
/// offset 0), or 0xffff when absent/empty haystack. Calls `UStr_Len` and `UStr_NCmp` by address.
pub fn u_str_find(c: &mut Cpu, hay_full: u64, needle_full: u64) -> R<u64> {
    let len = call_full(c, USTR_LEN, [needle_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mut s0 = hay_full;
    let mut s1 = hay_full;
    let mut index: u64 = 0;
    if c.lhu(s0 as u32) != 0 {
        loop {
            let diff = call_full(c, USTR_NCMP, [s1, needle_full, len, 0, 0, 0, 0, 0])?;
            let mismatch = diff != 0;
            s0 = sx((s0 as u32).wrapping_add(2)) as u64;
            if !mismatch {
                return Ok(index);
            }
            s1 = sx((s1 as u32).wrapping_add(2)) as u64;
            let more = c.lhu(s0 as u32) != 0;
            index = sx((index as u32).wrapping_add(1)) as u64;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_FIND_HEAD);
            }
        }
    }
    Ok(0xffff)
}

// --- UStr_Cmp (0x003dbdb0). --------------------------------------------------------------------

/// `int UStr_Cmp(const u16* a, const u16* b)` (0x003dbdb0): `UStr_NCmp(a, b, 0x7fffffff)`.
pub fn u_str_cmp(c: &mut Cpu, a_full: u64, b_full: u64) -> R<u64> {
    call_full(c, USTR_NCMP, [a_full, b_full, 0x7fff_ffff, 0, 0, 0, 0, 0])
}

// --- UStr_NCmp (0x003dbdd0). -------------------------------------------------------------------

/// Continue the bounded UTF-16 compare at its `at_be08` stage or its increment `head` stage.
/// Spills the old loop registers before an event and reloads them if the event does not unwind.
fn u_str_n_cmp_loop(
    c: &mut Cpu,
    mut lhs: u64,
    mut rhs: u64,
    mut n_full: u64,
    mut t0: u64,
    mut a3: u64,
    mut v1: u64,
    mut at_char: bool,
) -> R<u64> {
    loop {
        if at_char {
            let v0 = c.lhu(rhs as u32);
            let more = v1 != 0;
            a3 = sx((v1 as u32).wrapping_sub(v0 as u32)) as u64;
            if !more {
                return Ok(a3);
            }
            if event_due(c) {
                c.g[T0][0] = t0;
                c.g[A0][0] = lhs;
                c.g[A1][0] = rhs;
                c.g[A2][0] = n_full;
                c.g[A3][0] = a3;
                c.g[V1][0] = v1;
                c.g[V0][0] = v0;
                if back_edge_unwinds(c, USTR_NCMP_HEAD) {
                    return Err(Unwound);
                }
                t0 = c.g[T0][0];
                lhs = c.g[A0][0];
                rhs = c.g[A1][0];
                n_full = c.g[A2][0];
                a3 = c.g[A3][0];
            }
        }
        // Head stage (0x003dbde8): increment the index and pointers, check the bound.
        t0 = sx((t0 as u32).wrapping_add(1)) as u64;
        rhs = sx((rhs as u32).wrapping_add(2)) as u64;
        let in_bound = ((t0 as i64) < (n_full as i64)) as u64;
        lhs = sx((lhs as u32).wrapping_add(2)) as u64;
        if in_bound == 0 {
            return Ok(a3);
        }
        if a3 != 0 {
            return Ok(a3);
        }
        v1 = c.lhu(lhs as u32);
        at_char = true;
    }
}

/// `int UStr_NCmp(const u16* lhs, const u16* rhs, int max)` (0x003dbdd0): bounded UTF-16
/// compare; returns 0 when equal / max runs out, else the first difference `lhs - rhs`.
pub fn u_str_n_cmp(c: &mut Cpu, lhs: u64, rhs: u64, max_full: u64) -> R<u64> {
    if (max_full as i64) <= 0 {
        return Ok(0);
    }
    let v1 = c.lhu(lhs as u32);
    u_str_n_cmp_loop(c, lhs, rhs, max_full, 0, 0, v1, true)
}

/// Resume `UStr_NCmp` at its loop head `0x003dbde8` after an event unwind.
pub fn u_str_n_cmp_resume(c: &mut Cpu) -> R<u64> {
    let lhs = c.g[A0][0];
    let rhs = c.g[A1][0];
    let max_full = c.g[A2][0];
    let t0 = c.g[T0][0];
    let a3 = c.g[A3][0];
    u_str_n_cmp_loop(c, lhs, rhs, max_full, t0, a3, 0, false)
}

// --- UStr_Cpy (0x003dbe20). --------------------------------------------------------------------

/// `u16* UStr_Cpy(u16* dst, const u16* src)` (0x003dbe20): `UStr_NCpy(dst, src, 0x7fffffff)`.
pub fn u_str_cpy(c: &mut Cpu, dst_full: u64, src_full: u64) -> R<u64> {
    call_full(
        c,
        USTR_NCPY,
        [dst_full, src_full, 0x7fff_ffff, 0, 0, 0, 0, 0],
    )
}

// --- UStr_NCpy (0x003dbe40). -------------------------------------------------------------------

/// `u16* UStr_NCpy(u16* dst, const u16* src, int max)` (0x003dbe40): copy at most `max` units
/// (stopping at the source terminator), append a terminator, and return its address.
pub fn u_str_n_cpy(c: &mut Cpu, dst_full: u64, src_full: u64, max_full: u64) -> u64 {
    let max = max_full as i64;
    let mut a3: u64 = 0;
    let mut dst = dst_full;
    let mut src = src_full;
    if max > 0 && c.lhu(src as u32) != 0 {
        let mut v1 = c.lhu(src as u32);
        loop {
            a3 = sx((a3 as u32).wrapping_add(1)) as u64;
            src = sx((src as u32).wrapping_add(2)) as u64;
            let still = (a3 as i64) < max;
            c.sh(dst as u32, v1);
            dst = sx((dst as u32).wrapping_add(2)) as u64;
            if !still {
                break;
            }
            let next = c.lhu(src as u32);
            if next == 0 {
                break;
            }
            v1 = next;
            if event_due(c) {
                deliver_event_here(c, USTR_NCPY_HEAD);
            }
        }
    }
    let ret = sx((a3 as u32).wrapping_shl(1).wrapping_add(dst_full as u32)) as u64;
    c.sh(ret as u32, 0);
    ret
}

// --- UStr_FromAscii (0x003dbe90). --------------------------------------------------------------

/// `u16* UStr_FromAscii(u16* dst, const char* src)` (0x003dbe90): widen a NUL-terminated byte
/// string to UTF-16 (terminator included) and return the end of the copy.
pub fn u_str_from_ascii(c: &mut Cpu, dst_full: u64, src_full: u64) -> u64 {
    let mut count: u64 = 0;
    let mut dst = dst_full;
    let mut src = src_full;
    if c.lb(src as u32) != 0 {
        loop {
            let byte = c.lbu(src as u32);
            count = sx((count as u32).wrapping_add(1)) as u64;
            src = sx((src as u32).wrapping_add(1)) as u64;
            c.sh(dst as u32, byte);
            let more = c.lb(src as u32) != 0;
            dst = sx((dst as u32).wrapping_add(2)) as u64;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_FROM_ASCII_HEAD);
            }
        }
    }
    let ret = sx((count as u32).wrapping_shl(1).wrapping_add(dst_full as u32)) as u64;
    c.sh(ret as u32, 0);
    ret
}

// --- UStr_SubstituteArgs_Wrapper (0x003dbed0). -------------------------------------------------

/// `u16* UStr_SubstituteArgs_Wrapper(dst, fmt, arg1)` (0x003dbed0): call
/// `UStr_SubstituteArgs(dst, fmt, arg1, 0)` (the fourth slot is cleared).
pub fn u_str_substitute_args_wrapper(
    c: &mut Cpu,
    dst_full: u64,
    fmt_full: u64,
    arg1_full: u64,
) -> R<u64> {
    call_full(
        c,
        USTR_SUBSTITUTE_ARGS,
        [dst_full, fmt_full, arg1_full, 0, 0, 0, 0, 0],
    )
}

// --- UStr_SubstituteArgs (0x003dbef0). ---------------------------------------------------------

/// `u16* UStr_SubstituteArgs(dst, fmt, arg1, arg2)` (0x003dbef0): copy UTF-16 `fmt` to `dst`,
/// replacing `%1`/`%2` with `arg1`/`arg2` (other `%x` copies the `%` and keeps the `x` as the
/// next unit). Returns 0.
pub fn u_str_substitute_args(
    c: &mut Cpu,
    dst_full: u64,
    fmt_full: u64,
    arg1_full: u64,
    arg2_full: u64,
) -> R<u64> {
    let mut dst = dst_full;
    let mut fmt = fmt_full;
    let mut ch = c.lhu(fmt as u32);
    if ch != 0 {
        loop {
            let mut literal: Option<u64> = None;
            if ch != 0x25 {
                literal = Some(c.lhu(fmt as u32));
            } else {
                let next = c.lhu((fmt as u32).wrapping_add(2));
                if next == 0x31 {
                    let _ = call_full(c, USTR_CPY, [dst, arg1_full, 0, 0, 0, 0, 0, 0])?;
                    fmt = sx((fmt as u32).wrapping_add(4)) as u64;
                    let len = call_full(c, USTR_LEN, [arg1_full, 0, 0, 0, 0, 0, 0, 0])?;
                    dst = sx((dst as u32).wrapping_add((len as u32).wrapping_shl(1))) as u64;
                } else if next == 0x32 {
                    let _ = call_full(c, USTR_CPY, [dst, arg2_full, 0, 0, 0, 0, 0, 0])?;
                    fmt = sx((fmt as u32).wrapping_add(4)) as u64;
                    let len = call_full(c, USTR_LEN, [arg2_full, 0, 0, 0, 0, 0, 0, 0])?;
                    dst = sx((dst as u32).wrapping_add((len as u32).wrapping_shl(1))) as u64;
                } else {
                    literal = Some(c.lhu(fmt as u32));
                }
            }
            if let Some(unit) = literal {
                fmt = sx((fmt as u32).wrapping_add(2)) as u64;
                c.sh(dst as u32, unit);
                dst = sx((dst as u32).wrapping_add(2)) as u64;
            }
            ch = c.lhu(fmt as u32);
            if ch == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_SUBSTITUTE_HEAD);
            }
        }
    }
    c.sh(dst as u32, 0);
    Ok(0)
}

// --- UStr_FormatUInt (0x003dbfd8). -------------------------------------------------------------

/// `u16* UStr_FormatUInt(u16* dst, unsigned value, int base, const u16* digits)` (0x003dbfd8):
/// write the digits backwards from `dst` and return the start of the written units.
pub fn u_str_format_u_int(
    c: &mut Cpu,
    dst_full: u64,
    value_full: u64,
    base_full: u64,
    digits_full: u64,
) -> u64 {
    let mut out = dst_full;
    let base = base_full as u32;
    let digits = digits_full as u32;
    if value_full == 0 {
        let unit = c.lhu(digits);
        out = sx((out as u32).wrapping_sub(2)) as u64;
        c.sh(out as u32, unit);
    } else {
        let (mut q, mut r) = divu(value_full as u32, base);
        loop {
            out = sx((out as u32).wrapping_sub(2)) as u64;
            let at = r.wrapping_shl(1).wrapping_add(digits);
            let unit = c.lhu(at);
            c.sh(out as u32, unit);
            if q == 0 {
                break;
            }
            let (nq, nr) = divu(q, base);
            q = nq;
            r = nr;
            if event_due(c) {
                deliver_event_here(c, USTR_FORMAT_UINT_HEAD);
            }
        }
    }
    out
}

// --- UStr_FormatInt (0x003dc038). --------------------------------------------------------------

/// `u16* UStr_FormatInt(u16* dst, int value, int base, const u16* digits)` (0x003dc038): format
/// the absolute value (the signed test is whole 64-bit; a negative value negates its low word
/// and sign-extends) by calling `UStr_FormatUInt`.
pub fn u_str_format_int(
    c: &mut Cpu,
    dst_full: u64,
    value_full: u64,
    base_full: u64,
    digits_full: u64,
) -> R<u64> {
    let arg = if (value_full as i64) < 0 {
        sx(0u32.wrapping_sub(value_full as u32)) as u64
    } else {
        value_full
    };
    call_full(
        c,
        USTR_FORMAT_UINT,
        [dst_full, arg, base_full, digits_full, 0, 0, 0, 0],
    )
}

// --- UStr_sprintf (0x003dc9f8). ----------------------------------------------------------------

/// `u16* UStr_sprintf(u16* dst, const u16* fmt, ...)` (0x003dc9f8): spill the six register
/// varargs and the four saved floating-point words into the old `0x50`-relative varargs save area
/// of a `0x80`-byte stack frame and call `UStr_vsprintf(dst, fmt, va_list)`; returns its whole
/// `v0`.
pub fn u_str_sprintf(
    c: &mut Cpu,
    dst_full: u64,
    fmt_full: u64,
    args: [u64; 6],
    floats: [u32; 4],
) -> R<u64> {
    with_stack(c, 0x80, |c, frame| {
        for (i, &w) in args.iter().enumerate() {
            c.bus.write64(
                (frame as u32).wrapping_add(0x50u32.wrapping_add(8 * i as u32)),
                w,
            );
        }
        for (i, &f) in floats.iter().enumerate() {
            c.bus.write32(
                (frame as u32).wrapping_add(0x40u32.wrapping_add(4 * i as u32)),
                f,
            );
        }
        let va = sx((frame as u32).wrapping_add(0x50)) as u64;
        call_full(c, USTR_VSPRINTF, [dst_full, fmt_full, va, 0, 0, 0, 0, 0])
    })
}

// --- UStr_FromEscapedAscii (0x003dca40). -------------------------------------------------------

/// `u16* UStr_FromEscapedAscii(u16* dst, const char* src)` (0x003dca40): widen ASCII to UTF-16,
/// decoding `\x` + up to four lowercase hex digits; a lone `\`, `\x` NUL or invalid digit copies
/// the `\` and advances one byte. Returns 0.
pub fn u_str_from_escaped_ascii(c: &mut Cpu, dst_full: u64, src_full: u64) -> u64 {
    let mut dst = dst_full;
    let mut src = src_full;
    if c.lb(src as u32) != 0 {
        let mut cur = c.lbu(src as u32) as u32;
        loop {
            let t2 = sx((dst as u32).wrapping_add(2)) as u64;
            let mut ok = false;
            let mut acc: u32 = 0;
            if cur == 0x5c && c.bus.read8((src as u32).wrapping_add(1)) == 0x78 {
                ok = true;
                if c.bus.read8((src as u32).wrapping_add(2)) != 0 {
                    let mut a3 = src;
                    let t0 = sx((src as u32).wrapping_add(4)) as u64;
                    let mut a2 = c.bus.read8((a3 as u32).wrapping_add(2)) as u32;
                    loop {
                        let digit;
                        if a2.wrapping_sub(0x30) < 10 {
                            digit = a2.wrapping_sub(0x30);
                        } else if a2.wrapping_sub(0x61) < 6 {
                            digit = a2.wrapping_sub(0x57);
                        } else {
                            ok = false;
                            break;
                        }
                        acc = acc.wrapping_shl(4).wrapping_add(digit);
                        a3 = sx((a3 as u32).wrapping_add(1)) as u64;
                        if !((a3 as i64) < (t0 as i64)) {
                            break;
                        }
                        let at = c.bus.read8((a3 as u32).wrapping_add(2));
                        if at != 0 {
                            a2 = c.bus.read8((a3 as u32).wrapping_add(2)) as u32;
                            if event_due(c) {
                                deliver_event_here(c, USTR_FROM_ESCAPED_INNER);
                            }
                            continue;
                        }
                        break;
                    }
                }
            }
            if ok {
                c.sh(dst as u32, acc as u64);
                src = sx((src as u32).wrapping_add(6)) as u64;
            } else {
                let b = c.lbu(src as u32);
                src = sx((src as u32).wrapping_add(1)) as u64;
                c.sh(dst as u32, b);
            }
            dst = t2;
            let next = c.lb(src as u32);
            if next == 0 {
                break;
            }
            cur = c.lbu(src as u32) as u32;
            if event_due(c) {
                deliver_event_here(c, USTR_FROM_ESCAPED_HEAD);
            }
        }
    }
    c.sh(dst as u32, 0);
    0
}

// --- UStr_ToEscapedAscii (0x003dcb20). ---------------------------------------------------------

/// `char* UStr_ToEscapedAscii(char* dst, const u16* src)` (0x003dcb20): copy UTF-16 units as
/// bytes, formatting units >= 0x100 and `\x` pairs with `sprintf(dst, 0x495d18, unit)` (advancing
/// the destination by 6). Returns 0.
pub fn u_str_to_escaped_ascii(c: &mut Cpu, dst_full: u64, src_full: u64) -> R<u64> {
    let mut dst = dst_full;
    let mut src = src_full;
    let first = c.lhu(src as u32);
    if first != 0 {
        let mut v1 = first;
        loop {
            let use_sprintf = if v1 >= 0x100 {
                true
            } else if v1 == 0x5c {
                c.lhu((src as u32).wrapping_add(2)) == 0x78
            } else {
                false
            };
            if use_sprintf {
                let out = dst;
                let unit = c.lhu(src as u32);
                dst = sx((dst as u32).wrapping_add(6)) as u64;
                let _ = call_full(c, SPRINTF, [out, 0x0049_5d18, unit, 0, 0, 0, 0, 0])?;
                src = sx((src as u32).wrapping_add(2)) as u64;
            } else {
                let byte = c.lbu(src as u32);
                c.sb(dst as u32, byte);
                dst = sx((dst as u32).wrapping_add(1)) as u64;
                src = sx((src as u32).wrapping_add(2)) as u64;
            }
            let next = c.lhu(src as u32);
            if next == 0 {
                break;
            }
            v1 = next;
            if event_due(c) {
                deliver_event_here(c, USTR_TO_ESCAPED_HEAD);
            }
        }
    }
    c.sb(dst as u32, 0);
    Ok(0)
}

// --- GameLink_GetTicks (0x002c28a0). -----------------------------------------------------------

/// `int GameLink_GetTicks()` (0x002c28a0): `TIMER_gettick()`, whole `v0`.
pub fn game_link_get_ticks(c: &mut Cpu) -> R<u64> {
    call_full(c, TIMER_GETTICK, [0; 8])
}

// --- GameLink_Alloc (0x002c28c0). --------------------------------------------------------------

/// `void* GameLink_Alloc(size, zeroed)` (0x002c28c0): `operator new(size, "GAMELINK", zeroed ?
/// 0x100 : 0, 0)`; the size is the whole incoming `a1` lane and the zero test is the whole
/// incoming `a2` lane.
pub fn game_link_alloc(c: &mut Cpu, size_full: u64, zeroed_full: u64) -> R<u64> {
    let flag = if zeroed_full == 0 { 0 } else { 0x100 };
    call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size_full, GAMELINK_NAME, flag, 0, 0, 0, 0, 0],
    )
}

// --- GameLink_Free (0x002c28f8). ---------------------------------------------------------------

/// `int GameLink_Free(void* block)` (0x002c28f8): `0u64 < MEM_Free(block)` as a whole word.
pub fn game_link_free(c: &mut Cpu, block_full: u64) -> R<u64> {
    let v = call_full(c, MEM_FREE_2523A8, [block_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok((0u64 < v) as u64)
}

// --- GameLink_MemCopy (0x002c2918). ------------------------------------------------------------

/// `void* GameLink_MemCopy(void* dst, const void* src, int n)` (0x002c2918): `EA_MemCopy(dst,
/// src, n)`, returning the whole incoming `dst`.
pub fn game_link_mem_copy(c: &mut Cpu, dst_full: u64, src_full: u64, n_full: u64) -> R<u64> {
    let _ = call_full(c, EA_MEM_COPY, [dst_full, src_full, n_full, 0, 0, 0, 0, 0])?;
    Ok(dst_full)
}

// --- GameLink_Realloc (0x002c2940). ------------------------------------------------------------

/// `void* GameLink_Realloc(void* block, const char* name, int size, int zeroFlag)`
/// (0x002c2940): null block allocates; zero size frees and returns 0; otherwise resize under the
/// memory-manager mutex (`0x00538b00`).
pub fn game_link_realloc(
    c: &mut Cpu,
    block_full: u64,
    name_full: u64,
    size_full: u64,
    zero_full: u64,
) -> R<u64> {
    if block_full == 0 {
        return call_full(
            c,
            GAME_LINK_ALLOC,
            [name_full, size_full, zero_full, 0, 0, 0, 0, 0],
        );
    }
    if size_full == 0 {
        let _ = call_full(c, GAME_LINK_FREE, [block_full, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(0);
    }
    let _ = call_full(c, MUTEX_LOCK, [MEM_MAN_MUTEX, 0, 0, 0, 0, 0, 0, 0])?;
    let result = call_full(
        c,
        MEM_MAN_RESIZE_BLOCK,
        [block_full, size_full, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, MUTEX_UNLOCK, [MEM_MAN_MUTEX, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(result)
}

// --- GameLink_CreateThread (0x002c29d0). -------------------------------------------------------

/// `void* GameLink_CreateThread(entry, arg, stackSize)` (0x002c29d0): allocate the thread block
/// (`0xc` bytes) and stack, start with `THREAD_createparam(&thread->param, entry, arg, stack,
/// size, 99)`; a failed stack/param frees and returns 0, else the thread block's whole pointer.
pub fn game_link_create_thread(
    c: &mut Cpu,
    entry_full: u64,
    arg_full: u64,
    size_full: u64,
) -> R<u64> {
    let thread = call_full(c, GAME_LINK_ALLOC, [0, 0xc, 0, 0, 0, 0, 0, 0])?;
    c.sw(thread as u32, 0);
    let stack = call_full(
        c,
        GAME_LINK_ALLOC,
        [THREAD_STACK_NAME, size_full, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(thread as u32, stack);
    let a0_tail;
    if stack == 0 {
        a0_tail = c.lw(thread as u32);
    } else {
        let param = sx((thread as u32).wrapping_add(4)) as u64;
        let status = call_full(
            c,
            THREAD_CREATEPARAM,
            [
                param,
                entry_full,
                arg_full,
                stack,
                size_full,
                THREAD_PRIORITY,
                0,
                0,
            ],
        )?;
        if status != 0 {
            a0_tail = c.lw(thread as u32);
        } else {
            let to_free = c.lw(thread as u32);
            let _ = call_full(c, GAME_LINK_FREE, [to_free, 0, 0, 0, 0, 0, 0, 0])?;
            c.sw(thread as u32, 0);
            a0_tail = c.lw(thread as u32);
        }
    }
    if a0_tail != 0 {
        return Ok(thread);
    }
    if thread == 0 {
        return Ok(0);
    }
    let _ = call_full(c, GAME_LINK_FREE, [thread, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(0)
}

// --- GameLink_DestroyThread (0x002c2aa8). ------------------------------------------------------

/// `void GameLink_DestroyThread(void** self)` (0x002c2aa8): free `*self` when non-null and clear
/// it, then free `*self` again if still set (re-read after the store) and finally free `self`.
pub fn game_link_destroy_thread(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let stack = c.lw(this);
    if stack != 0 {
        let _ = call_full(c, GAME_LINK_FREE, [stack, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this, 0);
    }
    if self_full == 0 {
        return Ok(());
    }
    let stack2 = c.lw(this);
    if stack2 != 0 {
        let _ = call_full(c, GAME_LINK_FREE, [stack2, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let _ = call_full(c, GAME_LINK_FREE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- GameLink_Yield (0x002c2b08). --------------------------------------------------------------

/// `void GameLink_Yield()` (0x002c2b08): forwarding tail call to `THREAD_yield` with all eight
/// live incoming argument lanes; returns its whole `v0`.
pub fn game_link_yield(c: &mut Cpu, lanes: [u64; 8]) -> R<u64> {
    call_full(c, THREAD_YIELD, lanes)
}

// --- GameLink_CreateMutex (0x002c2b28). --------------------------------------------------------

/// `void* GameLink_CreateMutex()` (0x002c2b28): allocate a `0x10`-byte block (name
/// `0x004a3898`), initialise it with `MUTEX_create`, and return the whole allocation pointer.
pub fn game_link_create_mutex(c: &mut Cpu) -> R<u64> {
    let block = call_full(c, GAME_LINK_ALLOC, [MUTEX_NAME, 0x10, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, MUTEX_CREATE, [block, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(block)
}

// --- Held functions (Rule 4; implemented and tested for the frontier record). ------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::*;

    const FCVT: u32 = 0x0041_8d48;
    const STRLEN: u32 = 0x0041_6810;
    const CMPDF2: u32 = 0x0041_2500;
    const FIXUNSDFSI: u32 = 0x0041_26a0;
    const FIXDFSI: u32 = 0x0041_2608;
    const USTR_FORMAT_FLOAT: u32 = 0x003d_c068;
    const USTR_FORMAT_INT: u32 = 0x003d_c038;

    const FLOAT_LOOP_HEAD: u32 = 0x003d_c0d8;
    const NUMBER_ZERO_HEAD: u32 = 0x003d_c268;
    const NUMBER_SPACE_HEAD: u32 = 0x003d_c3a8;
    const NUMBER_RIGHT_HEAD: u32 = 0x003d_c3f8;

    /// `u16* UStr_FormatFloat(u16* dst, float bits, int precision)` (0x003d_c068). Held under
    /// Rule 4: the legacy `fcvt` writes `exp`/`sign` into the private `0x70` frame; the body
    /// reads `exp` back after the `strlen` call. Frontier: the out-pair `frame+0..frame+7`.
    pub fn u_str_format_float(
        c: &mut Cpu,
        dst_full: u64,
        bits_full: u64,
        prec_full: u64,
    ) -> R<u64> {
        with_stack(c, 0x70, |c, frame| {
            let frame_full = sx(frame) as u64;
            let digits = call_full(
                c,
                FCVT,
                [bits_full, prec_full, frame_full, frame_full | 4, 0, 0, 0, 0],
            )?;
            let len = call_full(c, STRLEN, [digits, 0, 0, 0, 0, 0, 0, 0])?;
            let exp = c.lw(frame);
            let total = sx((exp as u32).wrapping_add(prec_full as u32)) as u64;
            let count = sx((total as u32).wrapping_add(1)) as u64;
            if count == 0 {
                return Ok(dst_full);
            }
            let mut dst = dst_full;
            let mut i: u64 = 0;
            let mut k: u32 = 0;
            loop {
                if i == prec_full {
                    dst = sx((dst as u32).wrapping_sub(2)) as u64;
                    c.sh(dst as u32, 0x2e);
                } else {
                    let v1 = sx((total as u32).wrapping_sub(k)) as u64;
                    let no_more = !((len as i64) < (v1 as i64));
                    let at = sx((v1 as u32).wrapping_add(digits as u32)) as u64;
                    if no_more {
                        dst = sx((dst as u32).wrapping_sub(2)) as u64;
                        let byte = c.bus.read8((at as u32).wrapping_sub(1)) as u8;
                        let val = (byte as i8 as i64) as u64;
                        c.sh(dst as u32, val);
                    } else {
                        dst = sx((dst as u32).wrapping_sub(2)) as u64;
                        c.sh(dst as u32, 0x30);
                    }
                    k = k.wrapping_add(1);
                }
                i = sx((i as u32).wrapping_add(1)) as u64;
                if i == count {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, FLOAT_LOOP_HEAD);
                }
            }
            Ok(dst)
        })
    }

    /// `int UStr_FormatNumberField(u16** cursor, double value, int base, int flags, int width,
    /// int prec, const u16* digits)` (0x003d_c148). Held under Rule 4: the legacy format call
    /// writes the private `0x100`-byte digit buffer at `frame+0..frame+0xff`; the body then reads
    /// it through `UStr_Len`/`UStr_Cpy` and updates `*cursor`. Frontier: that digit buffer.
    pub fn u_str_format_number_field(
        c: &mut Cpu,
        cursor_full: u64,
        value_full: u64,
        base_full: u64,
        flags_full: u64,
        width_full: u64,
        prec_full: u64,
        digits_full: u64,
    ) -> R<u64> {
        with_stack(c, 0x1a0, |c, frame| {
            let mut s1 = sx((frame as u32).wrapping_add(0xfe)) as u64;
            let s2 = value_full;
            let s4_digits = digits_full;
            let s5_width = width_full;
            let s6_base = base_full;
            let fp = cursor_full;
            let prec = prec_full;
            let mut s3 = c.lw(fp as u32);
            c.sh((frame as u32).wrapping_add(0xfe), 0);
            if (flags_full & 0x40) == 0 {
                if (flags_full & 0x20) != 0 {
                    let conv = call_full(c, FIXUNSDFSI, [s2, 0, 0, 0, 0, 0, 0, 0])?;
                    s1 = call_full(
                        c,
                        USTR_FORMAT_UINT,
                        [s1, conv, s6_base, s4_digits, 0, 0, 0, 0],
                    )?;
                } else {
                    let conv = call_full(c, FIXDFSI, [s2, 0, 0, 0, 0, 0, 0, 0])?;
                    s1 = call_full(
                        c,
                        USTR_FORMAT_INT,
                        [s1, conv, s6_base, s4_digits, 0, 0, 0, 0],
                    )?;
                }
            } else if (flags_full & 0x80) != 0 {
                s1 = call_full(c, USTR_FORMAT_FLOAT, [s1, s2, prec, 0, 0, 0, 0, 0])?;
            } else if (flags_full & 0x100) != 0 {
                s1 = call_full(c, USTR_FORMAT_FLOAT, [s1, s2, prec, 0, 0, 0, 0, 0])?;
            } else {
                s1 = call_full(c, USTR_FORMAT_FLOAT, [s1, s2, prec, 0, 0, 0, 0, 0])?;
            }
            let s7 = flags_full & 0x10;
            if (flags_full & 0x18) == 0x08 {
                let v1 = call_full(c, USTR_LEN, [s1, 0, 0, 0, 0, 0, 0, 0])?;
                if (v1 as i64) < (s5_width as i64) {
                    let mut cnt = sx((s5_width as u32).wrapping_sub(v1 as u32)) as u64;
                    loop {
                        s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                        cnt = sx((cnt as u32).wrapping_sub(1)) as u64;
                        let more = cnt != 0;
                        c.sh(s1 as u32, 0x30);
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, NUMBER_ZERO_HEAD);
                        }
                    }
                }
            }
            if s6_base == 0xa && (flags_full & 0x20) == 0 {
                let r1 = call_full(c, CMPDF2, [s2, 0, 0, 0, 0, 0, 0, 0])?;
                if (r1 as i64) < 0 {
                    s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                    c.sh(s1 as u32, 0x2d);
                }
                let r2 = call_full(c, CMPDF2, [s2, 0, 0, 0, 0, 0, 0, 0])?;
                if (r2 as i64) > 0 && (flags_full & 1) != 0 {
                    s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                    c.sh(s1 as u32, 0x2b);
                }
                let r3 = call_full(c, CMPDF2, [s2, 0, 0, 0, 0, 0, 0, 0])?;
                if r3 == 0 && (flags_full & 1) != 0 {
                    s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                    c.sh(s1 as u32, 0x20);
                }
                let r4 = call_full(c, CMPDF2, [s2, 0, 0, 0, 0, 0, 0, 0])?;
                if (r4 as i64) >= 0 && (flags_full & 0x5) == 0x4 {
                    s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                    c.sh(s1 as u32, 0x20);
                }
            }
            if s6_base == 0x8 && (flags_full & 0x2) != 0 {
                s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                c.sh(s1 as u32, 0x30);
            }
            if s6_base == 0x10 && (flags_full & 0x2) != 0 {
                s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                c.sh(s1 as u32, 0x78);
                s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                c.sh(s1 as u32, 0x30);
            }
            if s7 == 0 {
                let pad: u64 = if (flags_full & 0x8) != 0 { 0x30 } else { 0x20 };
                let v1 = call_full(c, USTR_LEN, [s1, 0, 0, 0, 0, 0, 0, 0])?;
                if (v1 as i64) < (s5_width as i64) {
                    let mut cnt = sx((s5_width as u32).wrapping_sub(v1 as u32)) as u64;
                    loop {
                        s1 = sx((s1 as u32).wrapping_sub(2)) as u64;
                        cnt = sx((cnt as u32).wrapping_sub(1)) as u64;
                        let more = cnt != 0;
                        c.sh(s1 as u32, pad);
                        if !more {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, NUMBER_SPACE_HEAD);
                        }
                    }
                }
            }
            let len = call_full(c, USTR_LEN, [s1, 0, 0, 0, 0, 0, 0, 0])?;
            let mut s0_ret = len;
            let _ = call_full(c, USTR_CPY, [s3, s1, 0, 0, 0, 0, 0, 0])?;
            let shift = sx((s0_ret as u32).wrapping_shl(1)) as u64;
            s3 = sx((s3 as u32).wrapping_add(shift as u32)) as u64;
            if s7 != 0 && (s0_ret as i64) < (s5_width as i64) {
                let mut cnt = sx((s5_width as u32).wrapping_sub(s0_ret as u32)) as u64;
                loop {
                    c.sh(s3 as u32, 0x20);
                    cnt = sx((cnt as u32).wrapping_sub(1)) as u64;
                    let more = cnt != 0;
                    s3 = sx((s3 as u32).wrapping_add(2)) as u64;
                    if !more {
                        s0_ret = s5_width;
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, NUMBER_RIGHT_HEAD);
                    }
                }
            }
            c.sw(fp as u32, s3);
            Ok(s0_ret)
        })
    }

    pub fn a_u_str_format_float(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let a0 = arg64(c, 0);
        let a1 = arg64(c, 1);
        let a2 = arg64(c, 2);
        let r = u_str_format_float(c, a0, a1, a2);
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    pub fn a_u_str_format_number_field(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let a0 = arg64(c, 0);
        let a1 = arg64(c, 1);
        let a2 = arg64(c, 2);
        let a3 = arg64(c, 3);
        let a4 = arg64(c, 4);
        let a5 = arg64(c, 5);
        let a6 = arg64(c, 6);
        let r = u_str_format_number_field(c, a0, a1, a2, a3, a4, a5, a6);
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_u_str_find(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = u_str_find(c, a0, a1);
    done_u64(c, ra, r);
}

fn a_u_str_cmp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = u_str_cmp(c, a0, a1);
    done_u64(c, ra, r);
}

fn a_u_str_n_cmp(c: &mut Cpu) {
    let ra = c.g[RA][0];
    match c.pc {
        USTR_NCMP_ENTRY => {
            let a0 = arg64(c, 0);
            let a1 = arg64(c, 1);
            let a2 = arg64(c, 2);
            let r = u_str_n_cmp(c, a0, a1, a2);
            done_u64(c, ra, r);
        }
        USTR_NCMP_HEAD => {
            let r = u_str_n_cmp_resume(c);
            done_u64(c, ra, r);
        }
        other => c.jump_out(other, USTR_NCMP_ENTRY, USTR_NCMP_END),
    }
}

fn a_u_str_cpy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = u_str_cpy(c, a0, a1);
    done_u64(c, ra, r);
}

fn a_u_str_n_cpy(c: &mut Cpu) {
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let v = u_str_n_cpy(c, a0, a1, a2);
    c.g[V0][0] = v;
    ret_ra(c);
}

fn a_u_str_from_ascii(c: &mut Cpu) {
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let v = u_str_from_ascii(c, a0, a1);
    c.g[V0][0] = v;
    ret_ra(c);
}

fn a_u_str_substitute_args_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = u_str_substitute_args_wrapper(c, a0, a1, a2);
    done_u64(c, ra, r);
}

fn a_u_str_substitute_args(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let r = u_str_substitute_args(c, a0, a1, a2, a3);
    done_u64(c, ra, r);
}

fn a_u_str_format_u_int(c: &mut Cpu) {
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let v = u_str_format_u_int(c, a0, a1, a2, a3);
    c.g[V0][0] = v;
    ret_ra(c);
}

fn a_u_str_format_int(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let r = u_str_format_int(c, a0, a1, a2, a3);
    done_u64(c, ra, r);
}

fn a_u_str_sprintf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let args = [
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let floats = [c.f[12], c.f[14], c.f[16], c.f[18]];
    let r = u_str_sprintf(c, a0, a1, args, floats);
    done_u64(c, ra, r);
}

fn a_u_str_from_escaped_ascii(c: &mut Cpu) {
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let v = u_str_from_escaped_ascii(c, a0, a1);
    c.g[V0][0] = v;
    ret_ra(c);
}

fn a_u_str_to_escaped_ascii(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = u_str_to_escaped_ascii(c, a0, a1);
    done_u64(c, ra, r);
}

fn a_game_link_get_ticks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_link_get_ticks(c);
    done_u64(c, ra, r);
}

fn a_game_link_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = game_link_alloc(c, a1, a2);
    done_u64(c, ra, r);
}

fn a_game_link_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = game_link_free(c, a0);
    done_u64(c, ra, r);
}

fn a_game_link_mem_copy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = game_link_mem_copy(c, a0, a1, a2);
    done_u64(c, ra, r);
}

fn a_game_link_realloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let r = game_link_realloc(c, a0, a1, a2, a3);
    done_u64(c, ra, r);
}

fn a_game_link_create_thread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = game_link_create_thread(c, a0, a1, a2);
    done_u64(c, ra, r);
}

fn a_game_link_destroy_thread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = game_link_destroy_thread(c, a0);
    done_void(c, ra, r);
}

fn a_game_link_yield(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let lanes = [
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let r = game_link_yield(c, lanes);
    done_u64(c, ra, r);
}

fn a_game_link_create_mutex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_link_create_mutex(c);
    done_u64(c, ra, r);
}

/// Return to the incoming `ra` (leaf adapters whose functions never change `ra`).
fn ret_ra(c: &mut Cpu) {
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
///
/// `UStr_FormatFloat` (0x003d_c068) and `UStr_FormatNumberField` (0x003d_c148) are held out
/// under Rule 4 (legacy-written private stack scratch; see the module header); their old bodies
/// stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_bd18, a_u_str_find, "UStr_Find"),
    (0x003d_bdb0, a_u_str_cmp, "UStr_Cmp"),
    (0x003d_bdd0, a_u_str_n_cmp, "UStr_NCmp"),
    (0x003d_be20, a_u_str_cpy, "UStr_Cpy"),
    (0x003d_be40, a_u_str_n_cpy, "UStr_NCpy"),
    (0x003d_be90, a_u_str_from_ascii, "UStr_FromAscii"),
    (
        0x003d_bed0,
        a_u_str_substitute_args_wrapper,
        "UStr_SubstituteArgs_Wrapper",
    ),
    (0x003d_bef0, a_u_str_substitute_args, "UStr_SubstituteArgs"),
    (0x003d_bfd8, a_u_str_format_u_int, "UStr_FormatUInt"),
    (0x003d_c038, a_u_str_format_int, "UStr_FormatInt"),
    (0x003d_c9f8, a_u_str_sprintf, "UStr_sprintf"),
    (
        0x003d_ca40,
        a_u_str_from_escaped_ascii,
        "UStr_FromEscapedAscii",
    ),
    (0x003d_cb20, a_u_str_to_escaped_ascii, "UStr_ToEscapedAscii"),
    (0x002c_28a0, a_game_link_get_ticks, "GameLink_GetTicks"),
    (0x002c_28c0, a_game_link_alloc, "GameLink_Alloc"),
    (0x002c_28f8, a_game_link_free, "GameLink_Free"),
    (0x002c_2918, a_game_link_mem_copy, "GameLink_MemCopy"),
    (0x002c_2940, a_game_link_realloc, "GameLink_Realloc"),
    (
        0x002c_29d0,
        a_game_link_create_thread,
        "GameLink_CreateThread",
    ),
    (
        0x002c_2aa8,
        a_game_link_destroy_thread,
        "GameLink_DestroyThread",
    ),
    (0x002c_2b08, a_game_link_yield, "GameLink_Yield"),
    (
        0x002c_2b28,
        a_game_link_create_mutex,
        "GameLink_CreateMutex",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_6`).
    const GATE: u32 = DATA + 0x3b80;
    const MAGIC: u32 = 0x5e26_0006;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x3_fff8;
    const HAY: u32 = F + 0x0000;
    const NEEDLE: u32 = F + 0x0400;
    const SRC: u32 = F + 0x0800;
    const DST: u32 = F + 0x1000;
    const DIGITS: u32 = F + 0x1800;
    const FLOAT_DIGITS: u32 = F + 0x1c00;
    const ARG1: u32 = F + 0x2800;
    const ARG2: u32 = F + 0x2c00;
    const FMT: u32 = F + 0x3000;
    const CURSOR: u32 = F + 0x3400;
    const CFG: u32 = F + 0x3500;
    const SELF: u32 = F + 0x3c00;
    const JOURNAL: u32 = F + 0x1_0000;

    const J_NCMP: u32 = JOURNAL + 0x0000;
    const J_VSPRINTF: u32 = JOURNAL + 0x0800;
    const J_SPRINTF: u32 = JOURNAL + 0x1000;
    const J_FCVT: u32 = JOURNAL + 0x1800;
    const J_CMP: u32 = JOURNAL + 0x2000;
    const J_FIX: u32 = JOURNAL + 0x2800;
    const J_ALLOC: u32 = JOURNAL + 0x3000;
    const J_FREE: u32 = JOURNAL + 0x3800;
    const J_NEW: u32 = JOURNAL + 0x3c00;
    const J_MEMFREE: u32 = JOURNAL + 0x4000;
    const J_MEMCOPY: u32 = JOURNAL + 0x4400;
    const J_TCP: u32 = JOURNAL + 0x4800;
    const J_YIELD: u32 = JOURNAL + 0x4c00;
    const J_LOCK: u32 = JOURNAL + 0x5000;
    const J_RESIZE: u32 = JOURNAL + 0x5200;
    const J_MUTEX: u32 = JOURNAL + 0x5400;

    const CFG_ALLOC_RET: u32 = CFG + 0x00;
    const CFG_ALLOC_N: u32 = CFG + 0x80;
    const CFG_RET: u32 = CFG + 0x100;
    const CFG_CMP_ANS: u32 = CFG + 0x200;
    const CFG_CMP_N: u32 = CFG + 0x280;
    const CFG_EXP: u32 = CFG + 0x300;
    const CFG_SIGN: u32 = CFG + 0x304;
    const CFG_FIX: u32 = CFG + 0x310;

    const ENTRY_FIND: u32 = 0x003d_bd18;
    const ENTRY_CMP: u32 = 0x003d_bdb0;
    const ENTRY_NCMP: u32 = 0x003d_bdd0;
    const ENTRY_CPY: u32 = 0x003d_be20;
    const ENTRY_NCPY: u32 = 0x003d_be40;
    const ENTRY_FROM_ASCII: u32 = 0x003d_be90;
    const ENTRY_SUB_WRAP: u32 = 0x003d_bed0;
    const ENTRY_SUB: u32 = 0x003d_bef0;
    const ENTRY_FMT_UINT: u32 = 0x003d_bfd8;
    const ENTRY_FMT_INT: u32 = 0x003d_c038;
    const ENTRY_FMT_FLOAT: u32 = 0x003d_c068;
    const ENTRY_FMT_FIELD: u32 = 0x003d_c148;
    const ENTRY_SPRINTF: u32 = 0x003d_c9f8;
    const ENTRY_FROM_ESC: u32 = 0x003d_ca40;
    const ENTRY_TO_ESC: u32 = 0x003d_cb20;
    const ENTRY_GET_TICKS: u32 = 0x002c_28a0;
    const ENTRY_ALLOC: u32 = 0x002c_28c0;
    const ENTRY_FREE: u32 = 0x002c_28f8;
    const ENTRY_MEM_COPY: u32 = 0x002c_2918;
    const ENTRY_REALLOC: u32 = 0x002c_2940;
    const ENTRY_CREATE_THREAD: u32 = 0x002c_29d0;
    const ENTRY_DESTROY_THREAD: u32 = 0x002c_2aa8;
    const ENTRY_YIELD: u32 = 0x002c_2b08;
    const ENTRY_CREATE_MUTEX: u32 = 0x002c_2b28;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_units(c: &mut Cpu, at: u32, s: &[u16]) {
        for (i, &u) in s.iter().enumerate() {
            c.bus.write16(at + 2 * i as u32, u);
        }
        c.bus.write16(at + 2 * s.len() as u32, 0);
    }

    fn put_ascii(c: &mut Cpu, at: u32, s: &str) {
        for (i, &b) in s.as_bytes().iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn put_digits(c: &mut Cpu) {
        let units: Vec<u16> = "0123456789abcdef".encode_utf16().collect();
        put_units(c, DIGITS, &units);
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

    fn note(c: &mut Cpu, area: u32, vals: &[u64]) {
        let n = c.bus.read32(area);
        let at = area + 0x10 + n.wrapping_mul(0x80);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(area, n.wrapping_add(1));
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ustr_n_cmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ustr_n_cmp),
                ssx3_ee::s14::f_003dbdd0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        note(c, J_NCMP, &[a0, a1, a2]);
        let lhs = a0 as u32;
        let rhs = a1 as u32;
        let max = a2 as i64;
        let mut diff = 0i32;
        let mut i: i64 = 0;
        while i < max && i < 4096 {
            let l = c.bus.read16(lhs.wrapping_add((i as u32).wrapping_mul(2))) as i32;
            let r = c.bus.read16(rhs.wrapping_add((i as u32).wrapping_mul(2))) as i32;
            diff = l.wrapping_sub(r);
            if l == 0 || diff != 0 {
                break;
            }
            i += 1;
        }
        c.g[V0][0] = sx(diff as u32) as u64;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fcvt(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_fcvt), ssx3_ee::s15::f_00418d48__generated);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        note(c, J_FCVT, &[a0, a1]);
        let dst_exp = c.g[A2][0] as u32;
        let dst_sign = c.g[A3][0] as u32;
        let exp = c.bus.read32(CFG_EXP);
        let sign = c.bus.read32(CFG_SIGN);
        c.bus.write32(dst_exp, exp);
        c.bus.write32(dst_sign, sign);
        c.g[V0][0] = sx(FLOAT_DIGITS) as u64;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let mut len = 0u32;
        while len < 64 && c.bus.read8(a0.wrapping_add(len)) != 0 {
            len += 1;
        }
        c.g[V0][0] = sx(len) as u64;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return;
        }
        let a0 = c.g[A0][0];
        note(c, J_FIX, &[a0]);
        let ret = c.bus.read32(CFG_FIX);
        c.g[V0][0] = sx(ret) as u64;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_fixunsdfsi(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fixunsdfsi),
                ssx3_ee::s15::f_004126a0__generated,
            );
        }
        fake_fix(c);
    }

    fn fake_fixdfsi(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fixdfsi),
                ssx3_ee::s15::f_00412608__generated,
            );
        }
        fake_fix(c);
    }

    fn fake_cmpdf2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_cmpdf2),
                ssx3_ee::s15::f_00412500__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        note(c, J_CMP, &[a0, a1]);
        let n = c.bus.read32(CFG_CMP_N);
        let ans = c
            .bus
            .read32(CFG_CMP_ANS.wrapping_add((n % 8).wrapping_mul(4)));
        c.bus.write32(CFG_CMP_N, n.wrapping_add(1));
        c.g[V0][0] = sx(ans) as u64;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ustr_vsprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ustr_vsprintf),
                ssx3_ee::s14::f_003dc450__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let va = c.g[A2][0] as u32;
        let f0 = c.bus.read32(va.wrapping_sub(16)) as u64;
        let f1 = c.bus.read32(va.wrapping_sub(12)) as u64;
        let f2 = c.bus.read32(va.wrapping_sub(8)) as u64;
        let f3 = c.bus.read32(va.wrapping_sub(4)) as u64;
        let q0 = c.bus.read64(va);
        let q1 = c.bus.read64(va.wrapping_add(8));
        let q2 = c.bus.read64(va.wrapping_add(16));
        let q3 = c.bus.read64(va.wrapping_add(24));
        let q4 = c.bus.read64(va.wrapping_add(32));
        let q5 = c.bus.read64(va.wrapping_add(40));
        note(
            c,
            J_VSPRINTF,
            &[a0, a1, f0, f1, f2, f3, q0, q1, q2, q3, q4, q5],
        );
        c.g[V0][0] = 0xfeed_face_0000_0000u64 | (a0 as u32) as u64;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        note(c, J_SPRINTF, &[a0, a1, a2]);
        c.g[V0][0] = 0;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s06::f_002523a8__generated,
            );
        }
        let a0 = c.g[A0][0];
        note(c, J_MEMFREE, &[a0]);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        note(c, J_NEW, &args);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
        note(c, J_MEMCOPY, &args);
        c.g[V0][0] = 0;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_timer_gettick(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_timer_gettick),
                ssx3_ee::s14::f_003e4e98__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_game_link_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_link_alloc),
                ssx3_ee::s08::f_002c28c0__generated,
            );
        }
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
        note(c, J_ALLOC, &args);
        let n = c.bus.read32(CFG_ALLOC_N);
        c.bus.write32(CFG_ALLOC_N, n.wrapping_add(1));
        let ans = c
            .bus
            .read64(CFG_ALLOC_RET.wrapping_add((n % 8).wrapping_mul(8)));
        c.g[V0][0] = ans;
        c.g[V1][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_game_link_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_link_free),
                ssx3_ee::s08::f_002c28f8__generated,
            );
        }
        let a0 = c.g[A0][0];
        note(c, J_FREE, &[a0]);
        c.g[V0][0] = 0;
        c.g[V1][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mutex_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_lock),
                ssx3_ee::s14::f_003e5700__generated,
            );
        }
        let a0 = c.g[A0][0];
        note(c, J_LOCK, &[a0]);
        c.g[V0][0] = 0;
        c.g[V1][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mutex_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_unlock),
                ssx3_ee::s14::f_003e5760__generated,
            );
        }
        let a0 = c.g[A0][0];
        note(c, J_LOCK, &[a0]);
        c.g[V0][0] = 0;
        c.g[V1][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_resize_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_resize_block),
                ssx3_ee::s10::f_00319bd8__generated,
            );
        }
        let args = [c.g[A0][0], c.g[A1][0]];
        note(c, J_RESIZE, &args);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.g[V1][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_thread_createparam(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_thread_createparam),
                ssx3_ee::s14::f_003e50c8__generated,
            );
        }
        let args = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
        ];
        note(c, J_TCP, &args);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.g[V1][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_thread_yield(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_thread_yield),
                ssx3_ee::s14::f_003e5398__generated,
            );
        }
        let args = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        note(c, J_YIELD, &args);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mutex_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_create),
                ssx3_ee::s14::f_003e5698__generated,
            );
        }
        let a0 = c.g[A0][0];
        note(c, J_MUTEX, &[a0]);
        c.g[V0][0] = 0;
        c.g[V1][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install() {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DBDD0),
                fake_ustr_n_cmp,
                prev_cell(fake_ustr_n_cmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418D48),
                fake_fcvt,
                prev_cell(fake_fcvt),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004126A0),
                fake_fixunsdfsi,
                prev_cell(fake_fixunsdfsi),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00412608),
                fake_fixdfsi,
                prev_cell(fake_fixdfsi),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00412500),
                fake_cmpdf2,
                prev_cell(fake_cmpdf2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DC450),
                fake_ustr_vsprintf,
                prev_cell(fake_ustr_vsprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E4E98),
                fake_timer_gettick,
                prev_cell(fake_timer_gettick),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C28C0),
                fake_game_link_alloc,
                prev_cell(fake_game_link_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C28F8),
                fake_game_link_free,
                prev_cell(fake_game_link_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319BD8),
                fake_resize_block,
                prev_cell(fake_resize_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E50C8),
                fake_thread_createparam,
                prev_cell(fake_thread_createparam),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5398),
                fake_thread_yield,
                prev_cell(fake_thread_yield),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5698),
                fake_mutex_create,
                prev_cell(fake_mutex_create),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        install();
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:path) => {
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

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- UStr_Find. ----------------------------------------------------------------------------
    // Branches: empty/non-empty haystack, empty needle, found at 0, found late, absent
    // (mismatch and needle longer than haystack), whole incoming pointer lanes on the first
    // call, then sign-extended pointer/index increments.

    pair_u64!(
        old_find,
        new_find,
        ssx3_ee::s14::f_003dbd18__generated,
        a_u_str_find
    );

    #[test]
    fn u_str_find_boundary() {
        fakes::boundary(old_find, new_find, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FIND);
            let shape = seed % 8;
            let (hay, needle) = match shape {
                0 => ("", ""),
                1 => ("abc", ""),
                2 => ("", "a"),
                3 => ("abc", "abc"),
                4 => ("xxabcyy", "abc"),
                5 => ("abc", "abcd"),
                6 => ("abc", "abd"),
                _ => ("ababa", "bab"),
            };
            let hay_u: Vec<u16> = hay.encode_utf16().collect();
            let needle_u: Vec<u16> = needle.encode_utf16().collect();
            put_units(c, HAY, &hay_u);
            put_units(c, NEEDLE, &needle_u);
            put16(c, HAY + 2 * hay_u.len() as u32 + 2, 0xbeef);
            put16(c, NEEDLE + 2 * needle_u.len() as u32 + 2, 0xbeef);
            c.g[A0][0] = high_bits(&mut r, seed) | HAY as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | NEEDLE as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UStr_Cmp. -----------------------------------------------------------------------------
    // Branches: equal, first difference, late difference, prefix, empty strings, whole 64-bit
    // pointer lanes forwarded to UStr_NCmp with max 0x7fffffff.

    pair_u64!(
        old_cmp,
        new_cmp,
        ssx3_ee::s14::f_003dbdb0__generated,
        a_u_str_cmp
    );

    #[test]
    fn u_str_cmp_boundary() {
        fakes::boundary(old_cmp, new_cmp, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CMP);
            let mode = seed % 6;
            let (a, b) = match mode {
                0 => ("abc", "abc"),
                1 => ("abd", "abc"),
                2 => ("abz", "abc"),
                3 => ("abc", "abcd"),
                4 => ("", "a"),
                _ => ("xyz", ""),
            };
            let au: Vec<u16> = a.encode_utf16().collect();
            let bu: Vec<u16> = b.encode_utf16().collect();
            put_units(c, HAY, &au);
            put_units(c, NEEDLE, &bu);
            c.g[A0][0] = high_bits(&mut r, seed) | HAY as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | NEEDLE as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    // --- UStr_NCmp. ----------------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // max <= 0 whole negative/zero; equal up to max; difference at first/middle char; NUL in
    // lhs/rhs; empty strings; max boundary one past/at the difference; noncanonical pointers and
    // max lanes. The event-due unwind path is not reached by this 60 Hz fixture.

    pair_u64!(
        old_ncmp,
        new_ncmp,
        ssx3_ee::s14::f_003dbdd0__generated,
        a_u_str_n_cmp
    );

    #[test]
    fn u_str_n_cmp_boundary() {
        fakes::boundary_mapped(
            old_ncmp,
            new_ncmp,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_NCMP);
                let mode = seed % 6;
                let max: u64 = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 8,
                    _ => 0x7fff_ffff,
                };
                let (a, b) = match mode {
                    0 => ("abc", "abc"),
                    1 => ("abd", "abc"),
                    2 => ("ab", "ab"),
                    3 => ("", ""),
                    4 => ("abc", "ab"),
                    _ => ("abcd", "abce"),
                };
                let au: Vec<u16> = a.encode_utf16().collect();
                let bu: Vec<u16> = b.encode_utf16().collect();
                put_units(c, HAY, &au);
                put_units(c, NEEDLE, &bu);
                let max_full = match (seed / 5) % 4 {
                    0 => max,
                    1 => 0xffff_ffff_0000_0000u64,
                    2 => 0x0000_0001_0000_0000u64 | max,
                    _ => (-(max as i64)) as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | HAY as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | NEEDLE as u64;
                c.g[A2][0] = max_full;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_Cpy. -----------------------------------------------------------------------------
    // Branches: empty source, short/medium copies, destination prefill, whole incoming pointer
    // lanes forwarded to UStr_NCpy with max 0x7fffffff.

    pair_u64!(
        old_cpy,
        new_cpy,
        ssx3_ee::s14::f_003dbe20__generated,
        a_u_str_cpy
    );

    #[test]
    fn u_str_cpy_boundary() {
        fakes::boundary(old_cpy, new_cpy, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CPY);
            let len = seed % 20;
            let s: Vec<u16> = (0..len)
                .map(|i| 1 + (seed as u16).wrapping_mul(7).wrapping_add(i as u16))
                .collect();
            put_units(c, SRC, &s);
            for i in 0..32u32 {
                put16(c, DST + 2 * i, 0xbeef);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | SRC as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    // --- UStr_NCpy. ----------------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: max zero/negative (nothing copied), empty source, max
    // shorter than / equal to / longer than source, NUL terminator written, whole max compare.

    pair_u64!(
        old_ncpy,
        new_ncpy,
        ssx3_ee::s14::f_003dbe40__generated,
        a_u_str_n_cpy
    );

    #[test]
    fn u_str_n_cpy_boundary() {
        fakes::boundary_mapped(
            old_ncpy,
            new_ncpy,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_NCPY);
                let len = 1 + seed % 10;
                let s: Vec<u16> = (0..len).map(|i| 1 + (i as u16).wrapping_mul(3)).collect();
                put_units(c, SRC, &s);
                for i in 0..24u32 {
                    put16(c, DST + 2 * i, 0xbeef);
                }
                let max: u64 = match (seed / 10) % 6 {
                    0 => 0,
                    1 => (-1i64) as u64,
                    2 => 1,
                    3 => len as u64 / 2,
                    4 => len as u64,
                    _ => 100,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | SRC as u64;
                c.g[A2][0] = max;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_FromAscii. -----------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: empty source, short/long strings, high bytes, terminator,
    // whole 64-bit destination/source lanes.

    pair_u64!(
        old_from_ascii,
        new_from_ascii,
        ssx3_ee::s14::f_003dbe90__generated,
        a_u_str_from_ascii
    );

    #[test]
    fn u_str_from_ascii_boundary() {
        fakes::boundary_mapped(
            old_from_ascii,
            new_from_ascii,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FROM_ASCII);
                let len = seed % 20;
                for i in 0..len {
                    let b = match (seed / 7 + i) % 4 {
                        0 => 0x80 + (i as u8),
                        1 => b'A' + (i as u8),
                        _ => 1 + (i as u8) % 0x7e,
                    };
                    c.bus.write8(SRC + i, b);
                }
                c.bus.write8(SRC + len, 0);
                for i in 0..32u32 {
                    put16(c, DST + 2 * i, 0xbeef);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | SRC as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_SubstituteArgs_Wrapper. ----------------------------------------------------------
    // Branches: empty format, literal text, %1/%2 substitution, both mixed, %x copied, trailing
    // `%`, incoming a3 ignored and cleared; real UStr_SubstituteArgs/UStr_Cpy/UStr_Len run.

    pair_u64!(
        old_sub_wrap,
        new_sub_wrap,
        ssx3_ee::s14::f_003dbed0__generated,
        a_u_str_substitute_args_wrapper
    );

    #[test]
    fn u_str_substitute_args_wrapper_boundary() {
        fakes::boundary(old_sub_wrap, new_sub_wrap, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SUB_WRAP);
            let fmts = [
                "score ",
                "p1=%1 ok",
                "%2/%1",
                "%1%2%1",
                "100%x done",
                "trailing %",
                "",
                "%%1",
            ];
            let fmt: Vec<u16> = fmts[seed as usize % fmts.len()].encode_utf16().collect();
            put_units(c, FMT, &fmt);
            put_units(c, ARG1, &[0x41, 0x42, 0]);
            put_units(c, ARG2, &[0x58, 0x59, 0]);
            for i in 0..64u32 {
                put16(c, DST + 2 * i, 0xbeef);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | FMT as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | ARG1 as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UStr_SubstituteArgs. ------------------------------------------------------------------
    // Branches: empty format, literal text, %1/%2 substitution, mixed, other %x copied, trailing
    // `%`; whole incoming destination/argument lanes and real UStr_Cpy/UStr_Len calls.

    pair_u64!(
        old_sub,
        new_sub,
        ssx3_ee::s14::f_003dbef0__generated,
        a_u_str_substitute_args
    );

    #[test]
    fn u_str_substitute_args_boundary() {
        fakes::boundary(old_sub, new_sub, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SUB);
            let fmts = [
                "score ",
                "p1=%1 ok",
                "%2/%1",
                "%1%2%1",
                "100%x done",
                "trailing %",
                "",
                "%%2",
            ];
            let fmt: Vec<u16> = fmts[seed as usize % fmts.len()].encode_utf16().collect();
            put_units(c, FMT, &fmt);
            put_units(c, ARG1, &[0x41, 0x42, 0]);
            put_units(c, ARG2, &[0x58, 0x59, 0x5a, 0]);
            for i in 0..64u32 {
                put16(c, DST + 2 * i, 0xbeef);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | FMT as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | ARG1 as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 7) | ARG2 as u64;
        });
    }

    // --- UStr_FormatUInt. ----------------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: zero value, nonzero with high-only word, bases 8/10/16,
    // single/multi-digit values, 32-bit max/sign-bit/random values, backwards writing into the
    // pre-filled destination, digits table read.

    pair_u64!(
        old_fmt_uint,
        new_fmt_uint,
        ssx3_ee::s14::f_003dbfd8__generated,
        a_u_str_format_u_int
    );

    #[test]
    fn u_str_format_u_int_boundary() {
        fakes::boundary_mapped(
            old_fmt_uint,
            new_fmt_uint,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FMT_UINT);
                put_digits(c);
                let bases = [8u32, 10, 16];
                let base = bases[(seed / 3 % 3) as usize];
                let value: u64 = match (seed / 9) % 8 {
                    0 => 0,
                    1 => seed as u64,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => 123_456_789,
                    5 => 0x0000_0001_0000_0000,
                    6 => 1,
                    _ => r.next_u32() as u64,
                };
                let digits_full = high_bits(&mut r, seed / 5) | DIGITS as u64;
                for i in 0..80u32 {
                    put16(c, DST + 0x80 + 2 * i, 0xbeef);
                }
                put16(c, DST, 0xbeef);
                c.g[A0][0] = high_bits(&mut r, seed) | (DST + 0x100) as u64;
                c.g[A1][0] = value | (high_bits(&mut r, seed / 3) & 0xffff_ffff_0000_0000);
                c.g[A2][0] = base as u64;
                c.g[A3][0] = digits_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_FormatInt. -----------------------------------------------------------------------
    // Branches: zero, positive, negative, i32 min/max, -1, and whole 64-bit noncanonical values
    // (positive high word keeps the whole lane; negative sign-extends the negated low word);
    // forwards all four lanes to UStr_FormatUInt.

    pair_u64!(
        old_fmt_int,
        new_fmt_int,
        ssx3_ee::s14::f_003dc038__generated,
        a_u_str_format_int
    );

    #[test]
    fn u_str_format_int_boundary() {
        fakes::boundary(old_fmt_int, new_fmt_int, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FMT_INT);
            put_digits(c);
            let value: u64 = match seed % 8 {
                0 => 0,
                1 => (seed as i32) as i64 as u64,
                2 => (-(seed as i32)) as i64 as u64,
                3 => i32::MIN as i64 as u64,
                4 => (-1i64) as u64,
                5 => i32::MAX as i64 as u64,
                6 => 0x0000_0001_0000_0005,
                _ => 0xffff_ffff_0000_0005u64,
            };
            for i in 0..80u32 {
                put16(c, DST + 0x80 + 2 * i, 0xbeef);
            }
            put16(c, DST, 0xbeef);
            c.g[A0][0] = high_bits(&mut r, seed) | (DST + 0x100) as u64;
            c.g[A1][0] = value;
            c.g[A2][0] = 10;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | DIGITS as u64;
        });
    }

    // --- UStr_FormatFloat (held). --------------------------------------------------------------
    // Branches: early total+1 == 0 return; dot insertion at i == prec; zero-padding when
    // len < digitPos; digit copy when len >= digitPos; signed digit bytes; prec > total (no
    // dot), negative precision high lanes, event back edge. FCVT/STRLEN gated fakes write the
    // private exp/sign words and scan the digit string.

    pair_u64!(
        old_fmt_float,
        new_fmt_float,
        ssx3_ee::s14::f_003dc068__generated,
        held::a_u_str_format_float
    );

    #[test]
    fn u_str_format_float_boundary() {
        fakes::boundary(old_fmt_float, new_fmt_float, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FMT_FLOAT);
            let texts = ["11945", "1", "42", "0", "987654321", "17", "555"];
            let text = texts[seed as usize % texts.len()].as_bytes();
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(FLOAT_DIGITS + i as u32, b);
            }
            c.bus.write8(FLOAT_DIGITS + text.len() as u32, 0);
            let prec_low = (seed % 6) as i32;
            let prec: u64 = (prec_low as u64)
                | if (seed / 12) % 4 == 3 {
                    0x0000_0001_0000_0000
                } else {
                    0
                };
            let exp: u32 = match (seed / 6) % 6 {
                0 => (-prec_low - 1) as u32,
                1 => 0,
                2 => 1,
                3 => (prec_low - 1) as u32,
                4 => (prec_low + 2) as u32,
                _ => 5,
            };
            put32(c, CFG_EXP, exp);
            put32(c, CFG_SIGN, seed & 1);
            for i in 0..64u32 {
                put16(c, DST + 0x80 + 2 * i, 0xbeef);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (DST + 0x100) as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = prec;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UStr_FormatNumberField (held). --------------------------------------------------------
    // Branches: int signed/unsigned, float 0x80/0x100/default arms; zero padding (flags & 0x18
    // == 8) short/long; base 10 signed four CMPDF2 branches (minus/plus/zero space/alt space),
    // base 8 zero prefix, base 16 0x prefix; space padding and right padding (flags & 0x10),
    // width smaller/larger, whole width returned by right pad; cursor update; FCVT/FIX/CMP
    // gated fakes.

    pair_u64!(
        old_fmt_field,
        new_fmt_field,
        ssx3_ee::s14::f_003dc148__generated,
        held::a_u_str_format_number_field
    );

    #[test]
    fn u_str_format_number_field_boundary() {
        fakes::boundary(old_fmt_field, new_fmt_field, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FMT_FIELD);
            put_digits(c);
            let text = b"11945";
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(FLOAT_DIGITS + i as u32, b);
            }
            c.bus.write8(FLOAT_DIGITS + text.len() as u32, 0);
            let mut flags = [
                0x00u32,
                0x20,
                0x08,
                0x20 | 0x08,
                0x01,
                0x04,
                0x05,
                0x02,
                0x20 | 0x02,
                0x10,
                0x10 | 0x20,
                0x00,
                0x00,
                0x00,
            ][seed as usize % 14];
            flags = match (seed / 14) % 16 {
                0 => flags | 0x40,
                1 => flags | 0x40 | 0x80,
                2 => flags | 0x40 | 0x100,
                _ => flags,
            };
            let base: u64 = match (seed / 5) % 4 {
                0 => 8,
                1 => 10,
                2 => 16,
                _ => 10,
            };
            let mut width: u64 = match (seed / 3) % 8 {
                0 => 0,
                1 => 3,
                2 => 12,
                3 => 6,
                4 => 2,
                5 => 20,
                6 => 7,
                _ => 9,
            };
            // Noncanonical high width: only on right-pad seeds, so both sides finish the
            // single padding loop and return the whole width word.
            if (seed / 3) % 8 == 7 {
                flags |= 0x10;
                width = 0x0000_0001_0000_0014;
            }
            let prec: u64 = (seed % 5) as u64;
            let exp: u32 = match seed % 4 {
                0 => (-(prec as i32) - 1) as u32,
                1 => 0,
                2 => 2,
                _ => 4,
            };
            put32(c, CFG_EXP, exp);
            put32(c, CFG_SIGN, seed & 1);
            put32(
                c,
                CFG_FIX,
                match seed % 5 {
                    0 => 0,
                    1 => 7,
                    2 => (-9i32) as u32,
                    3 => 1234,
                    _ => 0xffff_fffb,
                },
            );
            let cmp_patterns: [[u32; 4]; 8] = [
                [0xffff_ffff, 1, 0, 0],
                [0, 0, 0, 0],
                [1, 1, 1, 1],
                [0xffff_ffff, 0, 1, 0xffff_ffff],
                [0, 1, 0, 1],
                [1, 0, 0, 0],
                [0xffff_ffff, 0xffff_ffff, 0, 0],
                [0, 1, 1, 0],
            ];
            let pat = cmp_patterns[((seed / 7) % 8) as usize];
            for i in 0..4u32 {
                put32(c, CFG_CMP_ANS + 4 * i, pat[i as usize]);
            }
            put32(c, CFG_CMP_N, 0);
            for i in 0..64u32 {
                put16(c, DST + 0x80 + 2 * i, 0xbeef);
                c.bus.write8(DST + i, 0xa5);
            }
            put32(c, CURSOR, DST + 0x100);
            c.g[A0][0] = high_bits(&mut r, seed) | CURSOR as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = base
                | (if (seed / 11) % 5 == 4 {
                    0x0000_0001_0000_0000
                } else {
                    0
                });
            c.g[A3][0] = flags as u64;
            c.g[T0][0] = width;
            c.g[T1][0] = prec;
            c.g[T2][0] = high_bits(&mut r, seed / 3) | DIGITS as u64;
        });
    }

    // --- UStr_sprintf. -------------------------------------------------------------------------
    // Branches: none (single UStr_vsprintf call); six 64-bit register varargs spilled at
    // frame+0x50.. and four saved floating-point words at frame+0x40..; whole incoming dst/fmt
    // lanes and whole v0 pass-through. The gated fake reads the save area back.

    pair_u64!(
        old_sprintf,
        new_sprintf,
        ssx3_ee::s14::f_003dc9f8__generated,
        a_u_str_sprintf
    );

    #[test]
    fn u_str_sprintf_boundary() {
        fakes::boundary(old_sprintf, new_sprintf, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_SPRINTF);
            put_ascii(c, FMT, "fmt");
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | FMT as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            c.f[14] = r.next_u32();
            c.f[15] = r.next_u32();
            c.f[16] = r.next_u32();
            c.f[17] = r.next_u32();
            c.f[18] = r.next_u32();
            c.f[19] = r.next_u32();
        });
    }

    // --- UStr_FromEscapedAscii. ----------------------------------------------------------------
    // Leaf (boundary_mapped). Branches: empty, plain text, valid 1-4 lowercase hex digit escapes,
    // invalid digit (upper-case/letter), lone backslash, `\x` NUL, backslash not followed by x,
    // trailing backslash/x, high bytes; terminator written.

    pair_u64!(
        old_from_esc,
        new_from_esc,
        ssx3_ee::s14::f_003dca40__generated,
        a_u_str_from_escaped_ascii
    );

    #[test]
    fn u_str_from_escaped_ascii_boundary() {
        fakes::boundary_mapped(
            old_from_esc,
            new_from_esc,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FROM_ESC);
                let srcs: &[&[u8]] = &[
                    b"plain",
                    b"\\x41\\x42",
                    b"a\\x43b",
                    b"lone\\backslash",
                    b"bad\\xzz",
                    b"\\x41",
                    b"trail\\",
                    b"\\",
                    b"",
                    b"\\x41424344",
                    b"mix\\x41z\\x42",
                    b"\\x",
                    b"ab\\x",
                    b"\\x3:",
                    b"\\x1g",
                    b"\\xAb",
                    b"\x80Z",
                ];
                let src = srcs[seed as usize % srcs.len()];
                for (i, &b) in src.iter().enumerate() {
                    c.bus.write8(SRC + i as u32, b);
                }
                c.bus.write8(SRC + src.len() as u32, 0);
                for i in 0..64u32 {
                    put16(c, DST + 2 * i, 0xbeef);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | SRC as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UStr_ToEscapedAscii. ------------------------------------------------------------------
    // Branches: empty, ASCII bytes, wide unit >= 0x100 (sprintf), backslash-x pair (sprintf),
    // lone backslash and backslash not followed by x (byte copy); destination byte prefill; the
    // gated sprintf fake journals each call's destination/format/unit.

    pair_u64!(
        old_to_esc,
        new_to_esc,
        ssx3_ee::s14::f_003dcb20__generated,
        a_u_str_to_escaped_ascii
    );

    #[test]
    fn u_str_to_escaped_ascii_boundary() {
        fakes::boundary(old_to_esc, new_to_esc, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TO_ESC);
            let srcs: &[&[u16]] = &[
                &[0x41, 0x42, 0x43],
                &[0x141, 0x42],
                &[0x5c, 0x78, 0x41],
                &[0x5c, 0x41],
                &[0x5c],
                &[],
                &[0x20, 0x100, 0x5c, 0x78],
                &[0x41, 0x5c, 0x78, 0x42],
            ];
            let src = srcs[seed as usize % srcs.len()];
            put_units(c, SRC, src);
            for i in 0..64u32 {
                c.bus.write8(DST + i, 0xa5);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | SRC as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    // --- GameLink_GetTicks. --------------------------------------------------------------------
    // Branches: none; whole v0 from TIMER_gettick passes back (zero/high-bit/negative values).
    // Argument registers are zeroed so the ignored incoming lanes are not part of the fixture.

    pair_u64!(
        old_get_ticks,
        new_get_ticks,
        ssx3_ee::s08::f_002c28a0__generated,
        a_game_link_get_ticks
    );

    #[test]
    fn game_link_get_ticks_boundary() {
        fakes::boundary(old_get_ticks, new_get_ticks, 32, &|c, seed| {
            let _r = prepare(c, seed, ENTRY_GET_TICKS);
            put64(
                c,
                CFG_RET,
                [0, 1, 0xdead_beef_1234_5678, 0xffff_ffff_ffff_ffff][seed as usize % 4],
            );
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.g[T0][0] = 0;
            c.g[T1][0] = 0;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0;
        });
    }

    // --- GameLink_Alloc. -----------------------------------------------------------------------
    // Branches: zeroed word 0 vs nonzero (low/high-only) selects flag 0/0x100; whole size lane
    // forwarded to operator new; whole high-bit answer returned; operator new fake journals all
    // four lanes.

    pair_u64!(
        old_alloc,
        new_alloc,
        ssx3_ee::s08::f_002c28c0__generated,
        a_game_link_alloc
    );

    #[test]
    fn game_link_alloc_boundary() {
        fakes::boundary(old_alloc, new_alloc, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ALLOC);
            put64(
                c,
                CFG_RET,
                [
                    0x0000_0000_0001_0000,
                    0xdead_beef_0000_1000,
                    0,
                    0xffff_ffff_ffff_ffff,
                ][seed as usize % 4],
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            };
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- GameLink_Free. ------------------------------------------------------------------------
    // Branches: MEM_Free answer 0 / positive / high-bit / negative all map to 0 or 1; whole
    // incoming pointer lane forwarded to MEM_Free.

    pair_u64!(
        old_free,
        new_free,
        ssx3_ee::s08::f_002c28f8__generated,
        a_game_link_free
    );

    #[test]
    fn game_link_free_boundary() {
        fakes::boundary(old_free, new_free, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE);
            put64(
                c,
                CFG_RET,
                [0, 1, 0x8000_0000_0000_0000, 0xffff_ffff_ffff_ffff][seed as usize % 4],
            );
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- GameLink_MemCopy. ---------------------------------------------------------------------
    // Branches: none; all three whole incoming lanes forwarded to EA_MemCopy and the whole dst
    // lane returned.

    pair_u64!(
        old_mem_copy,
        new_mem_copy,
        ssx3_ee::s08::f_002c2918__generated,
        a_game_link_mem_copy
    );

    #[test]
    fn game_link_mem_copy_boundary() {
        fakes::boundary(old_mem_copy, new_mem_copy, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_MEM_COPY);
            c.g[A0][0] = high_bits(&mut r, seed) | DST as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | SRC as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
        });
    }

    // --- GameLink_Realloc. ---------------------------------------------------------------------
    // Branches: null block allocates (whole block test); non-null block with zero size frees and
    // returns 0; nonzero size locks/resizes/unlocks; whole 64-bit block/size compares; high-bit
    // returns from alloc and resize.

    pair_u64!(
        old_realloc,
        new_realloc,
        ssx3_ee::s08::f_002c2940__generated,
        a_game_link_realloc
    );

    #[test]
    fn game_link_realloc_boundary() {
        fakes::boundary(old_realloc, new_realloc, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_REALLOC);
            put64(c, CFG_ALLOC_RET, 0xdead_beef_0000_2000);
            put64(c, CFG_ALLOC_N, 0);
            put64(c, CFG_RET, 0x0000_0002_0000_3000);
            let block = match seed % 5 {
                0 => 0u64,
                1 => DST as u64,
                2 => 0x0000_0001_0000_0000,
                3 => high_bits(&mut r, seed) | DST as u64,
                _ => high_bits(&mut r, seed) | SRC as u64,
            };
            let size = match (seed / 5) % 4 {
                0 => 0u64,
                1 => 0x100,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            };
            c.g[A0][0] = block;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | ARG1 as u64;
            c.g[A2][0] = size;
            c.g[A3][0] = match (seed / 7) % 3 {
                0 => 0,
                1 => 1,
                _ => 0x0000_0001_0000_0000,
            };
        });
    }

    // --- GameLink_CreateThread. ----------------------------------------------------------------
    // Branches: thread block/null, stack null/non-null, THREAD_createparam fail/success; whole
    // first allocation returned with high bits, low-word stores/loads, sign-extended free args,
    // T0/T1 arguments (journaled by the gated fake).

    pair_u64!(
        old_create_thread,
        new_create_thread,
        ssx3_ee::s08::f_002c29d0__generated,
        a_game_link_create_thread
    );

    #[test]
    fn game_link_create_thread_boundary() {
        fakes::boundary(old_create_thread, new_create_thread, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CREATE_THREAD);
            let thread_low = (F + 0x400) as u64;
            let thread: u64 = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000 | thread_low,
                2 => 0xffff_ffff_0000_0000 | thread_low,
                _ => thread_low,
            };
            let stack_low = (F + 0x800) as u64;
            let stack: u64 = match (seed / 4) % 6 {
                0 => 0,
                1 => 0xdead_beef_0000_0000 | stack_low,
                2 => 0x0000_0000_8000_0000,
                3 => 0x0000_0001_0000_0000 | stack_low,
                4 => 0x0000_0001_0000_0000,
                _ => high_bits(&mut r, seed / 3) | stack_low,
            };
            put64(c, CFG_ALLOC_RET, thread);
            put64(c, CFG_ALLOC_RET + 8, stack);
            put64(c, CFG_ALLOC_N, 0);
            put64(c, CFG_RET, if (seed / 20) % 2 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | ARG1 as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | ARG2 as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | 0x400 as u64;
            c.g[A3][0] = 0;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0;
            put32(c, SELF, 0);
        });
    }

    // --- GameLink_DestroyThread. ---------------------------------------------------------------
    // Branches: self null, *self zero, *self nonzero (low/high/negative) with stack freed and
    // low word cleared, then self freed; whole self lane forwarded.

    pair_void!(
        old_destroy_thread,
        new_destroy_thread,
        ssx3_ee::s08::f_002c2aa8__generated,
        a_game_link_destroy_thread
    );

    #[test]
    fn game_link_destroy_thread_boundary() {
        fakes::boundary(old_destroy_thread, new_destroy_thread, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DESTROY_THREAD);
            let this = if seed % 8 == 0 {
                0
            } else {
                high_bits(&mut r, seed) | SELF as u64
            };
            let stack: u64 = match seed % 4 {
                0 => 0,
                1 => 0xdead_beef_1234_5678,
                2 => 0x0000_0000_8000_0000,
                _ => 0x0000_0001_0000_9000,
            };
            if this != 0 {
                put64(c, SELF, stack);
            }
            c.g[A0][0] = this;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- GameLink_Yield. -----------------------------------------------------------------------
    // Branches: none (tail wrapper); all eight incoming argument lanes and the whole callee v0
    // reach THREAD_yield / the caller; the gated fake journals all eight lanes to RAM.

    pair_u64!(
        old_yield,
        new_yield,
        ssx3_ee::s08::f_002c2b08__generated,
        a_game_link_yield
    );

    #[test]
    fn game_link_yield_boundary() {
        fakes::boundary(old_yield, new_yield, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_YIELD);
            put64(c, CFG_RET, full64(&mut r));
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                let hi = high_bits(&mut r, seed + i as u32);
                c.g[reg][0] = hi | (full64(&mut r) as u32) as u64;
            }
        });
    }

    // --- GameLink_CreateMutex. -----------------------------------------------------------------
    // Branches: none; GameLink_Alloc returns null/normal/high-bit pointer, whole pointer passed
    // to MUTEX_create and returned whole.

    pair_u64!(
        old_create_mutex,
        new_create_mutex,
        ssx3_ee::s08::f_002c2b28__generated,
        a_game_link_create_mutex
    );

    #[test]
    fn game_link_create_mutex_boundary() {
        fakes::boundary(old_create_mutex, new_create_mutex, 32, &|c, seed| {
            let _r = prepare(c, seed, ENTRY_CREATE_MUTEX);
            put64(
                c,
                CFG_ALLOC_RET,
                [0, 0xdead_beef_0000_5000, 0xffff_ffff_0000_5000, 0x1000][seed as usize % 4],
            );
            put64(c, CFG_ALLOC_N, 0);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}
