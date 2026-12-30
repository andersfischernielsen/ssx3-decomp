//! newlib's string and memory routines plus the small C-library, date and C++-runtime helpers
//! next to them, native (`docs/plans/single-loop.md`, cluster n4, list `list-n4-string-1`).
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The old bodies scanned with MMI 16-byte and 64-bit
//! zero-byte tricks: those only find the same byte a byte loop finds (the tests give them
//! every alignment), so the typed versions are plain loops. `char` comparisons were signed
//! byte compares: equality of bytes is the same either way.
//!
//! Calls into code that is still register-level stay `gcall`s by address (`strcpy`, the
//! `_strtol_r` family, `_localeconv_r`, `__throw_type_match_rtti_2`, the comparator of
//! `bsearch`, the per-thread handler getter), so their call logs match.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage; `Date_IsLeapYear` and `Time_AddSeconds` read their arguments from `a1`..
//! as the old bodies do (`a0` is unused).

const THROW_TYPE_MATCH_RTTI_2: u32 = 0x0041_5260;
use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// Word holding the per-thread exception-info getter that `__get_dynamic_handler_chain` calls.
const EH_INFO_GETTER: u32 = 0x0045_3444;
/// Word holding the global `struct _reent *` (`_impure_ptr`).
const IMPURE_PTR: u32 = 0x0045_4944;

/// `__cplus_type_matcher`: class tag at `descriptor + 4` (a `short`) and the value it must have.
const DESC_TAG: u32 = 0x4;
const DESC_TAG_CLASS: i16 = 4;
/// The catch record `__cplus_type_matcher` reads and updates.
const CATCH_MATCHED: u32 = 0x8;
const CATCH_THROWN: u32 = 0xc;
const CATCH_RTTI: u32 = 0x28;

// --- Helpers. ----------------------------------------------------------------------------------

fn rb(c: &mut Cpu, p: u32) -> u8 {
    c.lbu(p) as u8
}

fn wb(c: &mut Cpu, p: u32, v: u8) {
    c.sb(p, v as u64);
}

/// Address of the NUL that ends the string at `p`.
fn nul_at(c: &mut Cpu, mut p: u32) -> u32 {
    while rb(c, p) != 0 {
        p = p.wrapping_add(1);
    }
    p
}

/// Whether `ch` occurs in the NUL-terminated byte set at `set` (the NUL itself never matches).
fn in_set(c: &mut Cpu, set: u32, ch: u8) -> bool {
    let mut q = set;
    loop {
        let x = rb(c, q);
        if x == 0 {
            return false;
        }
        if x == ch {
            return true;
        }
        q = q.wrapping_add(1);
    }
}

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Result and return for a body that makes no calls.
fn leaf(c: &mut Cpu, v: u32) {
    set_ret(c, v);
    ret(c);
}

// --- C++ runtime. ------------------------------------------------------------------------------

/// `void *__get_dynamic_handler_chain(void)` (0x410548): the per-thread getter's result `+ 4`.
pub fn get_dynamic_handler_chain(c: &mut Cpu) -> R<u32> {
    let getter = c.lw(EH_INFO_GETTER) as u32;
    Ok(gcall(c, getter, NO_ARGS)?.wrapping_add(4))
}

/// `int __cplus_type_matcher(obj, matcher, desc, extra)` (0x412928): a descriptor whose class
/// tag is not 4 never matches; otherwise `matcher` (when not -1) is called with the four
/// arguments as they came (the old body passed its own registers on unchanged) and its answer
/// is re-matched against the catch record by `__throw_type_match_rtti_2`; a match is stored in
/// the record. With no matcher the record's stored match is the answer.
pub fn cplus_type_matcher(c: &mut Cpu, obj: u32, matcher: u32, desc: u32, extra: u32) -> R<u32> {
    if desc != 0 && c.lh(desc.wrapping_add(DESC_TAG)) as i16 != DESC_TAG_CLASS {
        return Ok(0);
    }
    if matcher == u32::MAX {
        return Ok(c.lw(obj.wrapping_add(CATCH_MATCHED)) as u32);
    }
    let found = gcall(c, matcher, [obj, matcher, desc, extra])?;
    let thrown = c.lw(obj.wrapping_add(CATCH_THROWN)) as u32;
    let rtti = c.lw(obj.wrapping_add(CATCH_RTTI)) as u32;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let r = gcall(c, THROW_TYPE_MATCH_RTTI_2, [found, thrown, rtti, extra])?;
    if r != 0 {
        c.sw(obj.wrapping_add(CATCH_MATCHED), r as u64);
    }
    Ok(r)
}

// --- Date and time. ----------------------------------------------------------------------------

/// `bool Date_IsLeapYear(year)` (0x2c71c0): the 4/100/400 rule.
pub fn date_is_leap_year(year: i32) -> bool {
    year & 3 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// `int Time_AddSeconds(&seconds, &minutes, &hours, extra)` (0x2c7328): add `extra` seconds to
/// the wall-clock fields, fold them back into one day and return the days carried (a negative
/// total keeps its sign, as the signed C division does).
pub fn time_add_seconds(c: &mut Cpu, seconds: u32, minutes: u32, hours: u32, extra: i32) -> i32 {
    let h = c.lw(hours) as i32;
    let m = c.lw(minutes) as i32;
    let s = c.lw(seconds) as i32;
    let total = h
        .wrapping_mul(3600)
        .wrapping_add(m.wrapping_mul(60))
        .wrapping_add(s)
        .wrapping_add(extra);
    let of_day = total % 86400;
    let all_minutes = of_day / 60;
    c.sw(hours, ((of_day / 3600) % 24) as u32 as u64);
    c.sw(minutes, (all_minutes % 60) as u32 as u64);
    c.sw(seconds, (of_day % 60) as u32 as u64);
    total / 86400
}

// --- Memory and strings. -----------------------------------------------------------------------

/// `void *memmove(dst, src, n)` (0x41610c): copies backwards when `dst` lies inside the source.
pub fn memmove(c: &mut Cpu, dst: u32, src: u32, n: u32) -> u32 {
    let end = src.wrapping_add(n);
    if src < dst && dst < end {
        for i in (0..n).rev() {
            let b = rb(c, src.wrapping_add(i));
            wb(c, dst.wrapping_add(i), b);
        }
    } else {
        for i in 0..n {
            let b = rb(c, src.wrapping_add(i));
            wb(c, dst.wrapping_add(i), b);
        }
    }
    dst
}

/// `char *strcat(dst, src)` (0x4162d0): `strcpy` of `src` onto the NUL of `dst`.
pub fn strcat(c: &mut Cpu, dst: u32, src: u32) -> R<u32> {
    let end = nul_at(c, dst);
    ssx3_game_libc::mem::call_strcpy(c, end, src)?;
    Ok(dst)
}

/// `char *strncat(dst, src, n)` (0x416958): at most `n` bytes of `src` after the NUL of `dst`,
/// then a NUL (nothing at all for `n == 0`).
pub fn strncat(c: &mut Cpu, dst: u32, src: u32, n: u32) -> u32 {
    let mut out = nul_at(c, dst);
    for i in 0..n {
        let b = rb(c, src.wrapping_add(i));
        wb(c, out, b);
        out = out.wrapping_add(1);
        if b == 0 {
            return dst;
        }
    }
    if n != 0 {
        wb(c, out, 0);
    }
    dst
}

/// `int atoi(s)` (0x4187c0): `strtol(s, NULL, 10)` as an `int`.
pub fn atoi(c: &mut Cpu, s: u32) -> R<i32> {
    Ok(call_strtol(c, s, 0, 10)? as i32)
}

/// `void *bsearch(key, base, nmemb, size, compar)` (0x4187e8): the comparator runs as guest
/// code with `(key, element)`.
pub fn bsearch(c: &mut Cpu, key: u32, base: u32, nmemb: u32, size: u32, compar: u32) -> R<u32> {
    if nmemb == 0 || size == 0 {
        return Ok(0);
    }
    let (mut lo, mut hi) = (0u32, nmemb);
    loop {
        let mid = lo.wrapping_add(hi) >> 1;
        let elem = base.wrapping_add(mid.wrapping_mul(size));
        let r = gcall(c, compar, [key, elem])? as i32;
        if r < 0 {
            hi = mid;
        } else {
            lo = mid.wrapping_add(1);
            if r == 0 {
                return Ok(elem);
            }
        }
        if lo >= hi {
            return Ok(0);
        }
    }
}

/// `unsigned long strtoul(s, end, base)` (0x41aa50): `_strtoul_r` on the global reent.
pub fn strtoul(c: &mut Cpu, s: u32, end: u32, base: u32) -> R<u32> {
    let reent = c.lw(IMPURE_PTR) as u32;
    crate::stdio::call_strtoul_r(c, reent, s, end, base)
}

/// `long strtol(s, end, base)` (0x41e9e0): `_strtol_r` on the global reent.
pub fn strtol(c: &mut Cpu, s: u32, end: u32, base: u32) -> R<u32> {
    let reent = c.lw(IMPURE_PTR) as u32;
    crate::stdio::call_strtol_r(c, reent, s, end, base)
}

/// `struct lconv *localeconv(void)` (0x41ec48): `_localeconv_r` on the global reent.
pub fn localeconv(c: &mut Cpu) -> R<u32> {
    let _reent = c.lw(IMPURE_PTR) as u32;
    crate::stdio::call_localeconv_r(c)
}

/// `size_t strcspn(s, reject)` (0x41ab08): length of the prefix of `s` with no byte of `reject`.
pub fn strcspn(c: &mut Cpu, s: u32, reject: u32) -> u32 {
    let mut p = s;
    loop {
        let ch = rb(c, p);
        if ch == 0 || in_set(c, reject, ch) {
            return p.wrapping_sub(s);
        }
        p = p.wrapping_add(1);
    }
}

/// `char *strpbrk(s, accept)` (0x41ac40): the first byte of `s` that is in `accept`, or NULL.
pub fn strpbrk(c: &mut Cpu, s: u32, accept: u32) -> u32 {
    let mut p = s;
    loop {
        let ch = rb(c, p);
        if ch == 0 {
            return 0;
        }
        if in_set(c, accept, ch) {
            return p;
        }
        p = p.wrapping_add(1);
    }
}

/// `char *strrchr(s, ch)` (0x41acc0): the last `ch` (its low byte) in `s`, the NUL included.
pub fn strrchr(c: &mut Cpu, s: u32, ch: u32) -> u32 {
    let want = ch as u8;
    let mut last = 0;
    let mut p = s;
    loop {
        let b = rb(c, p);
        if b == want {
            last = p;
        }
        if b == 0 {
            return last;
        }
        p = p.wrapping_add(1);
    }
}

/// `size_t strspn(s, accept)` (0x41ad10): length of the prefix of `s` made of bytes of `accept`.
pub fn strspn(c: &mut Cpu, s: u32, accept: u32) -> u32 {
    let mut p = s;
    loop {
        let ch = rb(c, p);
        if ch == 0 || !in_set(c, accept, ch) {
            return p.wrapping_sub(s);
        }
        p = p.wrapping_add(1);
    }
}

/// `char *strstr(haystack, needle)` (0x41ad80): the first occurrence, or NULL; an empty needle
/// matches at the start (even of an empty haystack).
pub fn strstr(c: &mut Cpu, haystack: u32, needle: u32) -> u32 {
    if rb(c, needle) == 0 {
        return haystack;
    }
    let mut h = haystack;
    while rb(c, h) != 0 {
        let mut i = 0u32;
        loop {
            let n = rb(c, needle.wrapping_add(i));
            if n == 0 {
                return h;
            }
            if rb(c, h.wrapping_add(i)) != n {
                break;
            }
            i += 1;
        }
        h = h.wrapping_add(1);
    }
    0
}

/// `void *memchr(s, ch, n)` (0x41ec70): the first byte equal to the low byte of `ch` among the
/// first `n`, or NULL.
pub fn memchr(c: &mut Cpu, s: u32, ch: u32, n: u32) -> u32 {
    let want = ch as u8;
    for i in 0..n {
        let p = s.wrapping_add(i);
        if rb(c, p) == want {
            return p;
        }
    }
    0
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_get_dynamic_handler_chain(c: &mut Cpu) {
    adapt(c, e_get_dynamic_handler_chain)
}

fn e_get_dynamic_handler_chain(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_dynamic_handler_chain(c)?))
}

fn a_cplus_type_matcher(c: &mut Cpu) {
    adapt(c, e_cplus_type_matcher)
}

fn e_cplus_type_matcher(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cplus_type_matcher(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_date_is_leap_year(c: &mut Cpu) {
    let v = date_is_leap_year(arg(c, 1) as i32);
    leaf(c, v as u32);
}

fn a_time_add_seconds(c: &mut Cpu) {
    let days = time_add_seconds(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4) as i32);
    leaf(c, days as u32);
}

fn a_memmove(c: &mut Cpu) {
    adapt(c, e_memmove)
}

fn e_memmove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(memmove(c, a.w(0), a.w(1), a.w(2))))
}

fn a_strcat(c: &mut Cpu) {
    adapt(c, e_strcat)
}

fn e_strcat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strcat(c, a.w(0), a.w(1))?))
}

fn a_strncat(c: &mut Cpu) {
    adapt(c, e_strncat)
}

fn e_strncat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strncat(c, a.w(0), a.w(1), a.w(2))))
}

fn a_atoi(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = atoi(c, arg(c, 0)).map(|v| v as u32);
    done(c, ra, r);
}

fn a_bsearch(c: &mut Cpu) {
    adapt(c, e_bsearch)
}

fn e_bsearch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bsearch(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_strtoul(c: &mut Cpu) {
    adapt(c, e_strtoul)
}

fn e_strtoul(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strtoul(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_strcspn(c: &mut Cpu) {
    adapt(c, e_strcspn)
}

fn e_strcspn(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strcspn(c, a.w(0), a.w(1))))
}

fn a_strpbrk(c: &mut Cpu) {
    adapt(c, e_strpbrk)
}

fn e_strpbrk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strpbrk(c, a.w(0), a.w(1))))
}

fn a_strrchr(c: &mut Cpu) {
    adapt(c, e_strrchr)
}

fn e_strrchr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strrchr(c, a.w(0), a.w(1))))
}

fn a_strspn(c: &mut Cpu) {
    adapt(c, e_strspn)
}

fn e_strspn(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strspn(c, a.w(0), a.w(1))))
}

fn a_strstr(c: &mut Cpu) {
    adapt(c, e_strstr)
}

fn e_strstr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strstr(c, a.w(0), a.w(1))))
}

fn a_strtol(c: &mut Cpu) {
    adapt(c, e_strtol)
}

fn e_strtol(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strtol(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_localeconv(c: &mut Cpu) {
    adapt(c, e_localeconv)
}

fn e_localeconv(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(localeconv(c)?))
}

fn a_memchr(c: &mut Cpu) {
    adapt(c, e_memchr)
}

fn e_memchr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(memchr(c, a.w(0), a.w(1), a.w(2))))
}

/// The replacements of this unit: (address, register adapter, name).
/// memmove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memmove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041610c;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_memmove)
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
        let v = memmove(c, x0, x1, x2);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strcat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strcat(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004162d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strcat)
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
        let r = strcat(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strtol called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strtol(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041e9e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strtol)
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
        let r = strtol(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// memchr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memchr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ec70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_memchr)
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
        let v = memchr(c, x0, x1, x2);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strstr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strstr(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ad80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strstr)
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
        let v = strstr(c, x0, x1);
        leaf(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// localeconv called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_localeconv(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ec48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_localeconv)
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
        let ra = c.g[RA][0];
        let r = localeconv(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0041_0548,
        a_get_dynamic_handler_chain,
        "__get_dynamic_handler_chain",
    ),
    (0x0041_2928, a_cplus_type_matcher, "__cplus_type_matcher"),
    (0x002c_71c0, a_date_is_leap_year, "Date_IsLeapYear"),
    (0x002c_7328, a_time_add_seconds, "Time_AddSeconds"),
    (0x0041_610c, a_memmove, "memmove"),
    (0x0041_62d0, a_strcat, "strcat"),
    (0x0041_6958, a_strncat, "strncat"),
    (0x0041_87c0, a_atoi, "atoi"),
    (0x0041_87e8, a_bsearch, "bsearch"),
    (0x0041_aa50, a_strtoul, "strtoul"),
    (0x0041_ab08, a_strcspn, "strcspn"),
    (0x0041_ac40, a_strpbrk, "strpbrk"),
    (0x0041_acc0, a_strrchr, "strrchr"),
    (0x0041_ad10, a_strspn, "strspn"),
    (0x0041_ad80, a_strstr, "strstr"),
    (0x0041_e9e0, a_strtol, "strtol"),
    (0x0041_ec48, a_localeconv, "localeconv"),
    (0x0041_ec70, a_memchr, "memchr"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// Where the wrappers store the low word of `v0`.
    const RES: u32 = DATA + 0x3000;
    /// Gate word, forced answer and argument log of the `__throw_type_match_rtti_2` fake.
    const GATE: u32 = DATA + 0x5000;
    const FORCE: u32 = DATA + 0x5004;
    const LOG_N: u32 = DATA + 0x5008;
    const LOG: u32 = DATA + 0x5010;
    const MAGIC: u32 = 0x57a1_0001;
    /// An address with no function behind it: calls to it are faked by the harness.
    const NOWHERE: u32 = 0x0068_0000;
    const STRCMP: u32 = 0x0041_65a8;
    /// Bytes the fixtures draw strings from: ASCII, and two high bytes (signed `char`s).
    const ALPHA: &[u8] = b"abcabd\x80\xff";

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x57a1_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, seeds, fakes::kernel_map, fix);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = *v as u64;
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A random word over [`ALPHA`], lengths around the 8 and 16 byte scan widths.
    fn word(r: &mut Rng) -> Vec<u8> {
        let n = pick(r, &[0, 1, 2, 7, 8, 9, 15, 16, 17, 23, 31, 32, 33, 47]);
        (0..n)
            .map(|_| ALPHA[r.next_u32() as usize % ALPHA.len()])
            .collect()
    }

    /// An address offset: 16-aligned, 8-aligned and every other alignment.
    fn off(r: &mut Rng) -> u32 {
        let v = r.next_u32() % 16;
        pick(r, &[0, 0, 8, 8, 1, 3, 7, 15, v])
    }

    /// Non-zero noise around the strings, so a scan that runs past a NUL shows.
    fn noise(c: &mut Cpu) {
        for i in 0..0x1000 {
            c.bus.write8(DATA + 0x100 + i, 0x5a);
        }
    }

    fn put(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    /// A string at `base` plus a random offset; its address.
    fn string(c: &mut Cpu, r: &mut Rng, base: u32, bytes: &[u8]) -> u32 {
        let at = base + off(r);
        put(c, at, bytes);
        at
    }

    // --- C++ runtime. --------------------------------------------------------------------------

    /// The getter at one of four addresses (the fake answers by call index and target).
    #[test]
    fn get_dynamic_handler_chain_boundary() {
        store_v0!(t, a_get_dynamic_handler_chain);
        run(t, 0x0041_0548, SEEDS, &|c, _r, seed| {
            args(c, &[0, 0, 0, 0]);
            c.bus.write32(EH_INFO_GETTER, NOWHERE + 0x10 * (seed % 4));
        });
    }

    fn fake_rtti2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(LOG_N);
        for i in 0..4 {
            let v = c.g[A0 + i][0] as u32;
            c.bus.write32(LOG + 16 * n + 4 * i as u32, v);
        }
        c.bus.write32(LOG_N, n + 1);
        c.g[V0][0] = sx(c.bus.read32(FORCE));
        c.pc = c.g[RA][0] as u32;
    }

    /// Descriptor absent or class tag 4 or another tag (answer 0 at once); matcher -1 (the
    /// record's stored match) or a real address; the re-match answering 0 (record untouched)
    /// or an address (stored into the record). All branches are reached by construction.
    #[test]
    fn cplus_type_matcher_boundary() {
        store_v0!(t, a_cplus_type_matcher);
        hook(0x0041_5260, fake_rtti2);
        run(t, 0x0041_2928, SEEDS, &|c, r, seed| {
            let obj = DATA + 0x100;
            let desc = DATA + 0x200;
            for w in [CATCH_MATCHED, CATCH_THROWN, CATCH_RTTI] {
                c.bus.write32(obj + w, r.next_u32() | 1);
            }
            c.bus
                .write16(desc + DESC_TAG, [4, 4, 3, 0x104, 0][seed as usize % 5]);
            let desc = if seed % 7 == 0 { 0 } else { desc };
            let matcher = if seed % 3 == 0 {
                u64::MAX
            } else {
                (NOWHERE + 0x10 * (seed % 5)) as u64
            };
            args(c, &[obj, 0, desc, r.next_u32()]);
            c.g[A1][0] = matcher;
            c.bus.write32(GATE, MAGIC);
            c.bus
                .write32(FORCE, if seed % 2 == 0 { 0 } else { 0x0012_3450 + seed });
        });
    }

    // --- Date and time. ------------------------------------------------------------------------

    #[test]
    fn date_is_leap_year_boundary() {
        store_v0!(t, a_date_is_leap_year);
        const YEARS: [i32; 16] = [
            0, 1, 4, 100, 200, 400, 1900, 2000, 2004, 2100, 2024, -4, -100, -400, -1, 1999,
        ];
        run(t, 0x002c_71c0, 256, &|c, r, seed| {
            let year = match seed % 4 {
                3 => r.next_u32(),
                _ => YEARS[seed as usize / 4 % 16] as u32,
            };
            c.g[A1][0] = sx(year);
        });
    }

    /// Plain additions, carries over every field, negative totals (the signed remainders),
    /// a whole day and more.
    #[test]
    fn time_add_seconds_boundary() {
        run(a_time_add_seconds, 0x002c_7328, SEEDS, &|c, r, seed| {
            let (s, m, h) = (DATA + 0x100, DATA + 0x104, DATA + 0x108);
            let field = |r: &mut Rng, max: u32| match r.next_u32() % 4 {
                0 => 0,
                1 => max - 1,
                _ => r.next_u32() % max,
            };
            c.bus.write32(s, field(r, 60));
            c.bus.write32(m, field(r, 60));
            c.bus.write32(h, field(r, 24));
            let extra: i32 = match seed % 6 {
                0 => 0,
                1 => (r.next_u32() % 100) as i32,
                2 => 86_400,
                3 => (r.next_u32() % 400_000) as i32 - 200_000,
                4 => -((r.next_u32() % 5000) as i32),
                _ => r.next_u32() as i32 % 1_000_000,
            };
            args(c, &[0, s, m, h, extra as u32]);
        });
    }

    // --- Memory and strings. -------------------------------------------------------------------

    /// Overlap both ways (src below dst: backwards), no overlap, src above dst, equal pointers,
    /// 16-aligned bodies of 32+ bytes (the chunk loops) and everything else, `n` 0..100.
    #[test]
    fn memmove_boundary() {
        store_v0!(t, a_memmove);
        run(t, 0x0041_610c, 600, &|c, r, seed| {
            let base = DATA + 0x1000;
            for i in 0..0x400u32 {
                c.bus.write8(base + i, (i * 7 + 1 + seed) as u8);
            }
            let aligned = seed % 3 == 0;
            let pos = |r: &mut Rng| {
                if aligned {
                    16 * (r.next_u32() % 8)
                } else {
                    r.next_u32() % 0x80
                }
            };
            let dst = base + 0x40 + pos(r);
            let src = if seed % 11 == 0 {
                dst
            } else {
                base + 0x40 + pos(r)
            };
            let n = pick(r, &[0, 1, 5, 8, 16, 31, 32, 33, 47, 64, 100, 0x40]);
            args(c, &[dst, src, n]);
        });
    }

    /// `dst` of every alignment and length (the 16- and 8-byte scans and the byte scan), `src`
    /// empty or not.
    #[test]
    fn strcat_boundary() {
        store_v0!(t, a_strcat);
        run(t, 0x0041_62d0, 600, &|c, r, _seed| {
            noise(c);
            let (d, s) = (word(r), word(r));
            let dst = string(c, r, DATA + 0x200, &d);
            let src = string(c, r, DATA + 0x600, &s);
            args(c, &[dst, src]);
        });
    }

    /// `n` zero, short (cut off, NUL stored), exactly the source length and beyond (the source's
    /// NUL ends the copy).
    #[test]
    fn strncat_boundary() {
        store_v0!(t, a_strncat);
        run(t, 0x0041_6958, 600, &|c, r, _seed| {
            noise(c);
            let (d, s) = (word(r), word(r));
            let dst = string(c, r, DATA + 0x200, &d);
            let src = string(c, r, DATA + 0x600, &s);
            let l = s.len() as u32;
            let n = pick(r, &[0, 1, 2, 3, l, l + 1, l + 5, 40, l.saturating_sub(1)]);
            args(c, &[dst, src, n]);
        });
    }

    /// The real `strtol` runs on both sides (the game image is loaded).
    #[test]
    fn atoi_boundary() {
        store_v0!(t, a_atoi);
        run(t, 0x0041_87c0, 120, &|c, r, seed| {
            elf_image(c);
            const TEXTS: [&[u8]; 8] = [
                b"0",
                b"42",
                b"  -17x",
                b"+9",
                b"",
                b"abc",
                b"2147483647",
                b"4294967295z",
            ];
            let at = string(c, r, DATA + 0x200, TEXTS[seed as usize % 8]);
            args(c, &[at]);
        });
    }

    /// Sorted 8-byte slots compared by the real `strcmp`: key present, absent below, between
    /// and above; empty array; zero element size.
    #[test]
    fn bsearch_boundary() {
        store_v0!(t, a_bsearch);
        run(t, 0x0041_87e8, 400, &|c, r, seed| {
            let n = pick(r, &[0, 1, 2, 3, 5, 8, 13, 16, 31]);
            let mut set = std::collections::BTreeSet::new();
            while set.len() < n as usize {
                let len = 1 + r.next_u32() as usize % 6;
                let w: Vec<u8> = (0..len)
                    .map(|_| ALPHA[r.next_u32() as usize % ALPHA.len()])
                    .collect();
                set.insert(w);
            }
            let base = DATA + 0x4000;
            let items: Vec<_> = set.into_iter().collect();
            for (i, w) in items.iter().enumerate() {
                for k in 0..8u32 {
                    let b = w.get(k as usize).copied().unwrap_or(0);
                    c.bus.write8(base + 8 * i as u32 + k, b);
                }
            }
            let key = match (items.is_empty(), r.next_u32() % 2) {
                (false, 0) => items[r.next_u32() as usize % items.len()].clone(),
                _ => word(r),
            };
            let key = string(c, r, DATA + 0x2000, &key);
            let size = if seed % 17 == 0 { 0 } else { 8 };
            args(c, &[key, base, n, size, STRCMP]);
        });
    }

    #[test]
    fn strtoul_boundary() {
        store_v0!(t, a_strtoul);
        run(t, 0x0041_aa50, 120, &|c, r, seed| {
            elf_image(c);
            const TEXTS: [&[u8]; 6] = [b"0", b"42", b"  17x", b"0xff", b"", b"zz9"];
            let at = string(c, r, DATA + 0x200, TEXTS[seed as usize % 6]);
            let end = if seed % 2 == 0 { 0 } else { DATA + 0x100 };
            args(c, &[at, end, [0, 10, 16, 8, 36][seed as usize % 5]]);
        });
    }

    #[test]
    fn strtol_boundary() {
        store_v0!(t, a_strtol);
        run(t, 0x0041_e9e0, 120, &|c, r, seed| {
            elf_image(c);
            const TEXTS: [&[u8]; 6] = [b"0", b"-42", b"  17x", b"0xff", b"", b"zz9"];
            let at = string(c, r, DATA + 0x200, TEXTS[seed as usize % 6]);
            let end = if seed % 2 == 0 { 0 } else { DATA + 0x100 };
            args(c, &[at, end, [0, 10, 16, 8, 36][seed as usize % 5]]);
        });
    }

    #[test]
    fn localeconv_boundary() {
        store_v0!(t, a_localeconv);
        run(t, 0x0041_ec48, 8, &|c, _r, _seed| {
            elf_image(c);
        });
    }

    /// Two random strings and a set of 0..4 bytes: the shared fixture of the span family.
    fn span_fix(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        noise(c);
        let s = word(r);
        let k = pick(r, &[0, 1, 1, 2, 3, 4]) as usize;
        let set: Vec<u8> = (0..k)
            .map(|_| ALPHA[r.next_u32() as usize % ALPHA.len()])
            .collect();
        let s = string(c, r, DATA + 0x200, &s);
        let set = string(c, r, DATA + 0x600, &set);
        args(c, &[s, set]);
    }

    #[test]
    fn strcspn_boundary() {
        store_v0!(t, a_strcspn);
        run(t, 0x0041_ab08, 600, &span_fix);
    }

    #[test]
    fn strpbrk_boundary() {
        store_v0!(t, a_strpbrk);
        run(t, 0x0041_ac40, 600, &span_fix);
    }

    #[test]
    fn strspn_boundary() {
        store_v0!(t, a_strspn);
        run(t, 0x0041_ad10, 600, &span_fix);
    }

    /// The wanted byte from the alphabet (high bytes included), NUL, or absent; upper bits of
    /// the argument random (only the low byte counts).
    #[test]
    fn strrchr_boundary() {
        store_v0!(t, a_strrchr);
        run(t, 0x0041_acc0, 600, &|c, r, seed| {
            noise(c);
            let w = word(r);
            let s = string(c, r, DATA + 0x200, &w);
            let b = match seed % 4 {
                0 => 0,
                1 => b'z',
                _ => ALPHA[r.next_u32() as usize % ALPHA.len()],
            };
            args(c, &[s, r.next_u32() & !0xff | b as u32]);
        });
    }

    /// The needle a piece of the haystack (found at the start, middle, end; partial matches)
    /// or random; either may be empty.
    #[test]
    fn strstr_boundary() {
        store_v0!(t, a_strstr);
        run(t, 0x0041_ad80, 800, &|c, r, seed| {
            noise(c);
            let h = word(r);
            let nd = if seed % 2 == 0 && !h.is_empty() {
                let a = r.next_u32() as usize % h.len();
                let l = r.next_u32() as usize % (h.len() - a + 1);
                h[a..a + l].to_vec()
            } else {
                let mut w = word(r);
                w.truncate(4);
                w
            };
            let hay = string(c, r, DATA + 0x200, &h);
            let needle = string(c, r, DATA + 0x600, &nd);
            args(c, &[hay, needle]);
        });
    }

    /// Buffers of every alignment (the 16-byte scan needs `s` aligned and `n >= 16`), the byte
    /// at the start, inside, at `n - 1`, just past `n`, or absent; `n` zero and past the string.
    #[test]
    fn memchr_boundary() {
        store_v0!(t, a_memchr);
        run(t, 0x0041_ec70, 800, &|c, r, seed| {
            noise(c);
            let mut w = word(r);
            w.extend_from_slice(b"abcabcabcabcabcabc");
            let s = string(c, r, DATA + 0x200, &w);
            let n = pick(r, &[0, 1, 15, 16, 17, 31, 32, 40, w.len() as u32]);
            let want = match seed % 5 {
                0 => 0x5a,
                1 => 0,
                _ => ALPHA[r.next_u32() as usize % ALPHA.len()] as u32,
            };
            args(c, &[s, r.next_u32() & !0xff | want, n]);
        });
    }
}
