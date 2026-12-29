//! The guest side of the native printf engine (`ssx3-printf`): the locale read from guest state,
//! a [`ssx3_printf::Source`] over a guest `va_list`, and the owned API typed callers use instead
//! of a guest stack buffer (`docs/porting/native-brief.md`, Rule 4 and "Look up an output's
//! installed native owner").
//!
//! - [`locale`] reads exactly what the old bodies read: the reent's locale name (the charset
//!   `_mbtowc_r` picks, 0x418958), `MB_CUR_MAX` and the C locale's `lconv` strings.
//! - [`GuestVa`] is a [`Source`] over a guest `va_list` (8-byte slots), as `_vfiprintf_r` and
//!   `_vfprintf_r` read it: strings come from guest memory, `%n` stores through guest pointers.
//! - [`sprintf_bytes`] and [`sprintf_guest_format`] format a Rust argument list into an owned
//!   `Vec<u8>` (no guest stack buffer, no FILE).
//!
//! Not reproduced on purpose: the guest FILE, the `Balloc` freelist traffic, register leftovers
//! and cycle charges (none of them exist in the pure engine).

use ssx3_ee_rt::Cpu;
use ssx3_printf::{Charset, CountSize, Locale, Source};

/// `_impure_ptr` (0x454944): the pointer to the reent the multibyte decoder uses.
const REENT_PTR: u32 = 0x0045_4944;
/// `r->_locale`: the pointer to the locale name `_mbtowc_r` compares (reent offset).
const REENT_LOCALE: u32 = 0x34;
/// `MB_CUR_MAX` (the word at 0x455140), the `n` the engine passes to `_mbtowc_r`.
const MB_LEN: u32 = 0x0045_5140;
/// The locale names `_mbtowc_r` compares the reent's name with.
const LOCALE_SJIS: u32 = 0x0049_a200;
const LOCALE_EUCJP: u32 = 0x0049_a208;
const LOCALE_JIS: u32 = 0x0049_a210;
/// `struct lconv`: the pointers to `decimal_point`, `thousands_sep` and `grouping`.
const LCONV_DECIMAL_POINT: u32 = 0x0;
const LCONV_THOUSANDS_SEP: u32 = 0x4;
const LCONV_GROUPING: u32 = 0x8;
/// Longest guest string read without a bound (a name, an `lconv` field, a format, a `%s`).
const MAX_STRING: usize = 1 << 20;

/// Halt the machine with a message (`Hooks::fatal`).
fn halt(c: &mut Cpu, msg: &str) {
    let pc = c.pc;
    c.fatal(pc, msg);
}

/// The bytes of the guest string at `at`, up to its NUL, or at most `max` bytes (never more are
/// read). `None` for a null pointer.
fn read_c_string(c: &mut Cpu, at: u32, max: Option<usize>) -> Option<Vec<u8>> {
    if at == 0 {
        return None;
    }
    let limit = max.unwrap_or(MAX_STRING);
    let mut out = Vec::new();
    while out.len() < limit {
        let b = c.lbu(at.wrapping_add(out.len() as u32)) as u8;
        if b == 0 {
            return Some(out);
        }
        out.push(b);
    }
    if max.is_none() {
        halt(c, "printf: unterminated guest string");
    }
    Some(out)
}

/// A guest string, empty for a null pointer.
fn cstring(c: &mut Cpu, at: u32) -> Vec<u8> {
    read_c_string(c, at, None).unwrap_or_default()
}

/// The charset `_mbtowc_r` (0x418958) picks from the reent's locale name: a null name or one
/// shorter than two bytes is single byte, then `"C-SJIS"`, `"C-EUCJP"` and `"C-JIS"` in that
/// order (string compares), anything else single byte.
fn charset_of(c: &mut Cpu, name: u32) -> Charset {
    if name == 0 {
        return Charset::SingleByte;
    }
    let name = cstring(c, name);
    if name.len() < 2 {
        return Charset::SingleByte;
    }
    if name == cstring(c, LOCALE_SJIS) {
        Charset::ShiftJis
    } else if name == cstring(c, LOCALE_EUCJP) {
        Charset::EucJp
    } else if name == cstring(c, LOCALE_JIS) {
        Charset::Jis
    } else {
        Charset::SingleByte
    }
}

/// What the old printf bodies read from the C library's locale state: the charset from the
/// reent (`_impure_ptr`, `r->_locale`), `MB_CUR_MAX`, and the strings of the `lconv` that
/// `_localeconv_r` returns.
pub fn locale(c: &mut Cpu) -> Locale {
    let reent = c.lw(REENT_PTR) as u32;
    let name = c.lw(reent.wrapping_add(REENT_LOCALE)) as u32;
    let charset = charset_of(c, name);
    let mb_cur_max = c.lw(MB_LEN) as u32;
    let lconv = crate::stdio::localeconv_r();
    let field = |c: &mut Cpu, offset: u32| {
        let at = c.lw(lconv.wrapping_add(offset)) as u32;
        cstring(c, at)
    };
    Locale {
        charset,
        mb_cur_max,
        decimal_point: field(c, LCONV_DECIMAL_POINT),
        thousands_sep: field(c, LCONV_THOUSANDS_SEP),
        grouping: field(c, LCONV_GROUPING),
    }
}

/// `%n`'s store through the guest pointer `at`, as the old arms make it: 16, 32 or 64 bits (the
/// count sign-extended).
fn store_count_at(c: &mut Cpu, at: u32, count: u32, size: CountSize) {
    match size {
        CountSize::Short => c.sh(at, count as u64),
        CountSize::Int => c.sw(at, count as u64),
        CountSize::Long => c.sd(at, count as i32 as i64 as u64),
    }
}

/// A [`Source`] over a guest `va_list`: consecutive 8-byte slots from `ap`. A string slot is a
/// guest pointer (null stays `None`), a `%n` slot a guest pointer the count is stored through.
/// Holds the machine only for its lifetime.
pub struct GuestVa<'c> {
    c: &'c mut Cpu,
    ap: u32,
}

impl<'c> GuestVa<'c> {
    pub fn new(c: &'c mut Cpu, ap: u32) -> Self {
        Self { c, ap }
    }

    /// The address of the next slot.
    pub fn ap(&self) -> u32 {
        self.ap
    }

    fn slot(&mut self) -> u32 {
        let at = self.ap;
        self.ap = at.wrapping_add(8);
        at
    }
}

impl Source for GuestVa<'_> {
    fn int(&mut self) -> u64 {
        let at = self.slot();
        self.c.ld(at)
    }

    fn double(&mut self) -> u64 {
        let at = self.slot();
        self.c.ld(at)
    }

    fn string(&mut self, max: Option<usize>) -> Option<Vec<u8>> {
        let at = self.slot();
        let p = self.c.lw(at) as u32;
        read_c_string(self.c, p, max)
    }

    fn store_count(&mut self, count: u32, size: CountSize) {
        let at = self.slot();
        let p = self.c.lw(at) as u32;
        store_count_at(self.c, p, count, size);
    }
}

/// One argument of an owned printf call; each consumes one slot, as the guest `va_list` would.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg<'a> {
    /// An integer slot (`%d %u %x %o %c %p`, a `*` width or precision): the whole 64 bits.
    Int(u64),
    /// A double (`%e %f %g`): its IEEE bits fill the slot.
    Double(f64),
    /// A Rust-owned `%s` string (read up to its first NUL, if any).
    Str(&'a [u8]),
    /// A guest pointer to a `%s` string, read at format time (0 prints `(null)`).
    GuestStr(u32),
    /// A guest pointer `%n` stores its count through.
    Count(u32),
}

/// A [`Source`] over `args`: running out of arguments, or an argument of the wrong kind (a Rust
/// string in a number slot), halts the machine with a message and reads zeros afterwards.
struct ArgSource<'a, 'c> {
    c: &'c mut Cpu,
    args: &'a [Arg<'a>],
    next: usize,
    halted: bool,
}

impl<'a> ArgSource<'a, '_> {
    fn fail(&mut self, msg: &str) {
        if !self.halted {
            self.halted = true;
            halt(self.c, msg);
        }
    }

    fn take(&mut self) -> Option<Arg<'a>> {
        let arg = self.args.get(self.next).copied();
        if arg.is_none() {
            self.fail("printf: more conversions than arguments");
        }
        self.next += 1;
        arg
    }
}

impl Source for ArgSource<'_, '_> {
    fn int(&mut self) -> u64 {
        match self.take() {
            Some(Arg::Int(v)) => v,
            Some(Arg::Double(f)) => f.to_bits(),
            Some(Arg::GuestStr(p)) | Some(Arg::Count(p)) => p as u64,
            Some(Arg::Str(_)) => {
                self.fail("printf: a Rust string has no guest address for a number slot");
                0
            }
            None => 0,
        }
    }

    fn double(&mut self) -> u64 {
        match self.take() {
            Some(Arg::Double(f)) => f.to_bits(),
            Some(Arg::Int(v)) => v,
            Some(_) => {
                self.fail("printf: a pointer or string argument in a floating-point slot");
                0
            }
            None => 0,
        }
    }

    fn string(&mut self, max: Option<usize>) -> Option<Vec<u8>> {
        match self.take() {
            Some(Arg::Str(bytes)) => {
                let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                let end = max.map_or(end, |m| end.min(m));
                Some(bytes[..end].to_vec())
            }
            Some(Arg::GuestStr(p)) => read_c_string(self.c, p, max),
            Some(Arg::Int(p)) => read_c_string(self.c, p as u32, max),
            Some(_) => {
                self.fail("printf: a number or %n argument in a %s slot");
                Some(Vec::new())
            }
            None => Some(Vec::new()),
        }
    }

    fn store_count(&mut self, count: u32, size: CountSize) {
        match self.take() {
            Some(Arg::Count(p)) => store_count_at(self.c, p, count, size),
            Some(Arg::Int(p)) => store_count_at(self.c, p as u32, count, size),
            Some(_) => self.fail("printf: %n needs a guest pointer argument"),
            None => {}
        }
    }
}

/// `sprintf` into an owned buffer: the formatted bytes (no NUL), under the guest's locale. The
/// format is read up to its first NUL.
pub fn sprintf_bytes(c: &mut Cpu, format: &[u8], args: &[Arg]) -> Vec<u8> {
    let end = format.iter().position(|&b| b == 0).unwrap_or(format.len());
    let loc = locale(c);
    let mut source = ArgSource {
        c,
        args,
        next: 0,
        halted: false,
    };
    let out = ssx3_printf::format(&loc, &format[..end], &mut source);
    halt_on_flags(source.c, &out);
    out.bytes
}

/// [`sprintf_bytes`] with the format read from guest memory at `format` up to its NUL (a null
/// pointer is an empty format).
pub fn sprintf_guest_format(c: &mut Cpu, format: u32, args: &[Arg]) -> Vec<u8> {
    let bytes = cstring(c, format);
    sprintf_bytes(c, &bytes, args)
}

// --- The guest entry points: `sprintf`, `_sprintf_r`, `vsprintf`, `vsnprintf`. ----------------

const OVERRUN_MSG: &str = "printf: a multibyte character ran past the end of the format";
const DIGIT_OVERFLOW_MSG: &str =
    "printf: the old float digit buffer (0x52ae98..) would overflow into libkernl data";

/// A [`Source`] over the argument slots of a guest varargs call: first the register slots
/// `regs` (the spilled `a2`/`a3`/`t0`..`t3` words), then 8-byte slots in guest memory from `ap`
/// (the caller's stack argument area). `%n` stores are made at once.
pub struct SlotVa<'c, 'r> {
    c: &'c mut Cpu,
    regs: &'r [u64],
    ap: u32,
    next: usize,
}

impl<'c, 'r> SlotVa<'c, 'r> {
    pub fn new(c: &'c mut Cpu, regs: &'r [u64], ap: u32) -> Self {
        Self {
            c,
            regs,
            ap,
            next: 0,
        }
    }

    /// The next whole 64-bit slot.
    fn slot(&mut self) -> u64 {
        let k = self.next;
        self.next += 1;
        match self.regs.get(k) {
            Some(&v) => v,
            None => {
                let at = self.ap.wrapping_add(8 * (k - self.regs.len()) as u32);
                self.c.ld(at)
            }
        }
    }
}

impl Source for SlotVa<'_, '_> {
    fn int(&mut self) -> u64 {
        self.slot()
    }

    fn double(&mut self) -> u64 {
        self.slot()
    }

    fn string(&mut self, max: Option<usize>) -> Option<Vec<u8>> {
        let p = self.slot() as u32;
        read_c_string(self.c, p, max)
    }

    fn store_count(&mut self, count: u32, size: CountSize) {
        let at = self.slot() as u32;
        store_count_at(self.c, at, count, size);
    }
}

/// The first `landed` bytes of `bytes` at `dest`, then the terminating NUL.
fn write_terminated(c: &mut Cpu, dest: u32, bytes: &[u8], landed: usize) {
    for (k, &b) in bytes[..landed].iter().enumerate() {
        c.sb(dest.wrapping_add(k as u32), b as u64);
    }
    c.sb(dest.wrapping_add(landed as u32), 0);
}

/// Halt for the two engine flags that have no guest equivalent.
fn halt_on_flags(c: &mut Cpu, out: &ssx3_printf::Formatted) {
    if out.overrun {
        halt(c, OVERRUN_MSG);
    }
    if out.digit_overflow {
        halt(c, DIGIT_OVERFLOW_MSG);
    }
}

/// `sprintf`, `_sprintf_r` and `vsprintf` (0x417828, 0x4177b0, 0x4186c8): format the guest
/// string at `fmt` into `dest` (a string stream with room `INT_MAX`: the whole output, then the
/// NUL) and return the engine's result for `v0`. The old bodies call `vfprintf` (0x41b658),
/// which formats under the global reent, so `_sprintf_r`'s reent argument is not read. The
/// arguments are the register slots `regs`, then the 8-byte slots at `ap` (the caller's stack
/// arguments, or the `va_list`). Not reproduced: the guest FILE and va_list spill, `f12`..`f18`,
/// a format or `%s` argument that aliases `dest`.
pub fn sprintf_entry(c: &mut Cpu, dest: u32, fmt: u32, regs: &[u64], ap: u32) -> u32 {
    let out = format_slots(c, fmt, regs, ap);
    write_terminated(c, dest, &out.bytes, out.bytes.len());
    out.result
}

/// [`sprintf_entry`] into an owned buffer: the formatted bytes, without the NUL.
pub fn sprintf_slots(c: &mut Cpu, fmt: u32, regs: &[u64], ap: u32) -> Vec<u8> {
    format_slots(c, fmt, regs, ap).bytes
}

fn format_slots(c: &mut Cpu, fmt: u32, regs: &[u64], ap: u32) -> ssx3_printf::Formatted {
    let loc = locale(c);
    let format = cstring(c, fmt);
    let out = {
        let mut source = SlotVa::new(c, regs, ap);
        ssx3_printf::format(&loc, &format, &mut source)
    };
    halt_on_flags(c, &out);
    out
}

/// `vsnprintf` (0x418720): the engine with room `n` ([`ssx3_printf::format_bounded`]): the
/// bytes that land, then the NUL right after them (at `dest + n` when cut); `u32::MAX` when the
/// old engine's count exceeds `n` (compared as sign-extended words). A room above `INT_MAX`
/// (the old stream took it as negative and copied billions of bytes) halts with a message.
pub fn vsnprintf_entry(c: &mut Cpu, dest: u32, n: u32, fmt: u32, ap: u32) -> u32 {
    if n > i32::MAX as u32 {
        halt(c, "vsnprintf: a room above INT_MAX is not modelled");
        return 0;
    }
    let loc = locale(c);
    let format = cstring(c, fmt);
    let out = {
        let mut source = SlotVa::new(c, &[], ap);
        ssx3_printf::format_bounded(&loc, &format, &mut source, n)
    };
    halt_on_flags(c, &out);
    write_terminated(c, dest, &out.bytes, out.bytes.len());
    let written = out.result;
    if (n as i32 as i64 as u64) < (written as i32 as i64 as u64) {
        u32::MAX
    } else {
        written
    }
}

/// The oracle: the engine and [`GuestVa`] against the generated `sprintf` (0x417828), which runs
/// the whole old chain as real code (`vfprintf`, `_vfiprintf_r` or `_vfprintf_r`, `_mbtowc_r`,
/// `vfprintf_FloatToStr` and its soft-float helpers, `memcpy`, `strlen`, `memchr`, ...). Both
/// machines are built from the same fixture (`world`); no callee is faked here (the fakes other
/// test modules hook into the override slots are gated on words in their own fixture ranges, which
/// are zero in this module's machines, so they fall through to the generated bodies). This
/// module's fixture lives at `FIX`, far from every other test's `DATA` offsets.
///
/// Compared per case: the destination bytes through the NUL, `v0` (low 32 bits and its sign
/// extension), and all guest RAM except the stack window below `sp` (the string FILE, the
/// frames and the va_list spill) and the old chain's own statics (`FloatToStr`'s digit buffer at
/// 0x52adf0 and the two `BufferedWrite` iov blocks, see `skips`). `%n` stores and the guard bytes after the
/// destination are compared by the RAM diff. The `_dtoa_r`/`Balloc` words the spec expected to
/// skip are never touched: the printf float path converts with `vfprintf_FloatToStr` (soft-float
/// `fmod`/`floor`/`*10`), not with `_dtoa_r`; if a case ever reaches them the RAM diff names the
/// word.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, Rng, elf_image, fakes, ram_diff_skipping};
    use ssx3_ee_rt::cpu::reg::*;

    const SPRINTF: u32 = 0x0041_7828;
    /// Statics only the old chain writes, and only it reads: `vfprintf_FloatToStr`'s digit
    /// buffer (up to the next static), and the iov blocks of `vfprintf_BufferedWrite` and
    /// `vfiprintf_BufferedWrite` (up to `libkernl`'s word at 0x52afa0). Their count words
    /// (0x454cd8, 0x454ce0) end at zero again and stay compared.
    const FTS_BUF: u32 = 0x0052_adf0;
    const BW_VFPRINTF_IOV: u32 = 0x0052_ae98;
    const BW_VFIPRINTF_IOV: u32 = 0x0052_af18;
    const STATICS_END: u32 = 0x0052_afa0;
    /// Salt of this module's machines (`fakes::machine`).
    const SALT: u64 = 0x6e34_0000;

    /// This module's fixture range: the reent, locale names, format, `%n` targets, strings and
    /// the destination.
    const FIX: u32 = DATA + 0x30_0000;
    const REENT: u32 = FIX + 0x1000;
    const NAMES: u32 = FIX + 0x1400;
    const NAME_OTHER: u32 = NAMES;
    const NAME_C: u32 = NAMES + 0x10;
    const NAME_NEAR: u32 = NAMES + 0x20;
    const FORMAT: u32 = FIX + 0x2000;
    const COUNTS: u32 = FIX + 0x3000;
    const COUNTS_LEN: u32 = 0x100;
    const STRS: u32 = FIX + 0x4000;
    const STR_STRIDE: u32 = 0x100;
    const DEST: u32 = FIX + 0x8000;
    /// Room for the largest bounded output: four conversions of 163 digits plus width and
    /// precision of at most 300 each, with guard bytes after.
    const DEST_LEN: u32 = 0x4000;
    /// The words after the string arguments of the old call (zero, so both sides read the same
    /// if a case ever consumes more slots than it provides).
    const SPARE_SLOTS: usize = 16;

    /// One argument slot of a case.
    #[derive(Clone, Debug)]
    enum Slot {
        Int(u64),
        Dbl(u64),
        /// A string at the next `STRS` stride (`None`: a null pointer).
        Str(Option<Vec<u8>>),
        /// A `%n` target at the next `COUNTS` stride.
        Cnt,
    }

    #[derive(Clone, Debug)]
    struct Case {
        /// Index into [`name_ptr`].
        name: usize,
        mb: u32,
        format: Vec<u8>,
        slots: Vec<Slot>,
        /// Memory both machines get (guest strings the owned API reads).
        extra: Vec<(u32, Vec<u8>)>,
    }

    impl Case {
        fn new(format: &[u8], slots: Vec<Slot>) -> Case {
            Case {
                name: 0,
                mb: 1,
                format: format.to_vec(),
                slots,
                extra: Vec::new(),
            }
        }

        fn locale(mut self, name: usize, mb: u32) -> Case {
            self.name = name;
            self.mb = mb;
            self
        }

        /// The slot words, with the guest pointers of the strings and `%n` targets.
        fn words(&self) -> Vec<u64> {
            let (mut strs, mut cnts) = (0u32, 0u32);
            self.slots
                .iter()
                .map(|s| match s {
                    Slot::Int(v) | Slot::Dbl(v) => *v,
                    Slot::Str(None) => 0,
                    Slot::Str(Some(_)) => {
                        strs += 1;
                        (STRS + STR_STRIDE * (strs - 1)) as u64
                    }
                    Slot::Cnt => {
                        cnts += 1;
                        (COUNTS + 0x10 * (cnts - 1)) as u64
                    }
                })
                .collect()
        }
    }

    fn i(v: u64) -> Slot {
        Slot::Int(v)
    }
    fn d(v: f64) -> Slot {
        Slot::Dbl(v.to_bits())
    }
    fn s(v: &[u8]) -> Slot {
        Slot::Str(Some(v.to_vec()))
    }

    /// The locale name pointer of a case: null, `"C"`, the three charsets' own names (the
    /// strings in the game image), another two-letter-plus name and a near miss of `"C-SJIS"`.
    fn name_ptr(i: usize) -> u32 {
        [
            0,
            NAME_C,
            LOCALE_SJIS,
            LOCALE_EUCJP,
            LOCALE_JIS,
            NAME_OTHER,
            NAME_NEAR,
        ][i % 7]
    }

    fn put(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (k, &b) in bytes.iter().enumerate() {
            c.bus.write8(at + k as u32, b);
        }
    }

    fn put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        put(c, at, bytes);
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    /// Where the new side's `va_list` lives: inside the stack window, which the diff skips.
    fn ap_block() -> u32 {
        difftest::SP - 0x3800
    }

    // The old multibyte reader indexes one word per state and class.
    // Use the JIS transitions from ssx3_printf::mbtowc for non-C locales.
    fn jis_tables(c: &mut Cpu) {
        const JIS_ACTIONS: [[u32; 9]; 10] = [
            [5, 0, 0, 0, 0, 0, 6, 0, 0],
            [0, 5, 0, 0, 0, 0, 0, 0, 0],
            [0, 0, 0, 4, 4, 0, 0, 0, 0],
            [5, 5, 5, 5, 5, 5, 7, 5, 7],
            [7, 5, 5, 5, 5, 5, 7, 5, 7],
            [5, 2, 2, 2, 2, 2, 7, 2, 2],
            [7, 7, 5, 7, 7, 7, 7, 7, 7],
            [7, 7, 7, 7, 5, 5, 7, 7, 7],
            [7, 7, 5, 7, 7, 7, 7, 7, 7],
            [7, 7, 7, 7, 1, 1, 7, 7, 7],
        ];
        const JIS_STATES: [[u32; 9]; 10] = [
            [1, 10, 10, 10, 10, 10, 10, 10, 10],
            [10, 2, 10, 10, 10, 10, 10, 10, 10],
            [10, 10, 10, 3, 3, 10, 10, 10, 10],
            [6, 4, 4, 4, 4, 4, 11, 4, 11],
            [11, 5, 5, 5, 5, 5, 11, 5, 11],
            [8, 10, 10, 10, 10, 10, 11, 10, 10],
            [11, 11, 7, 11, 11, 11, 11, 11, 11],
            [11, 11, 11, 11, 0, 0, 11, 11, 11],
            [11, 11, 9, 11, 11, 11, 11, 11, 11],
            [11, 11, 11, 11, 10, 10, 11, 11, 11],
        ];

        difftest::put_words(c, 0x0045_4af8, JIS_ACTIONS.as_flattened());
        difftest::put_words(c, 0x0045_4948, JIS_STATES.as_flattened());
    }

    fn record_result(c: &Cpu, seed: u32, result: u64) -> bool {
        use difftest::vectors;
        if !vectors::replay() {
            return false;
        }
        let mut digest = vectors::Digest::default();
        digest.ram(c, &skips());
        digest.u64(result);
        vectors::check_outcome(seed, &digest);
        true
    }

    /// A machine for `case`: the game image, a zeroed reent with the case's locale name, the
    /// format, strings, `%n` targets and the destination, the `va_list` block for the new side
    /// and the stack arguments of the old call (slots past the sixth, from `sp`).
    fn world(case: &Case, seed: u32) -> Box<Cpu> {
        let mut c = difftest::fresh();
        fakes::machine(&mut c, seed, SALT, 0);
        elf_image(&mut c);
        jis_tables(&mut c);
        // Grouped conversion scans the scratch buffer through its end.
        // Give vfprintf a zero terminator after its digits.
        c.bus.write8(difftest::SP - 0xe0 - 0x50 + 0x28, 0);
        for k in 0..0x100 {
            c.bus.write32(REENT + 4 * k, 0);
        }
        c.bus.write32(REENT_PTR, REENT);
        c.bus.write32(REENT + REENT_LOCALE, name_ptr(case.name));
        c.bus.write32(MB_LEN, case.mb);
        put_cstr(&mut c, NAME_OTHER, b"C-XX");
        put_cstr(&mut c, NAME_C, b"C");
        put_cstr(&mut c, NAME_NEAR, b"C-SJI");
        put_cstr(&mut c, FORMAT, &case.format);
        for k in 0..DEST_LEN {
            c.bus.write8(DEST + k, 0xcc);
        }
        for k in 0..COUNTS_LEN {
            c.bus.write8(COUNTS + k, 0x5a);
        }
        let mut strs = 0;
        for slot in &case.slots {
            if let Slot::Str(Some(bytes)) = slot {
                let at = STRS + STR_STRIDE * strs;
                strs += 1;
                put_cstr(&mut c, at, &bytes[..bytes.len().min(0xf0)]);
            }
        }
        for (at, bytes) in &case.extra {
            put_cstr(&mut c, *at, bytes);
        }
        let mut words = case.words();
        words.extend(std::iter::repeat(0).take(SPARE_SLOTS));
        for (k, w) in words.iter().enumerate() {
            c.bus.write64(ap_block() + 8 * k as u32, *w);
            if k >= 6 {
                c.bus.write64(difftest::SP + 8 * (k as u32 - 6), *w);
            }
        }
        c
    }

    /// The generated `sprintf`, as the trampoline runs it: the six register slots in
    /// `a2 a3 t0..t3`, the rest already on the stack. Returns `v0`.
    fn run_old(c: &mut Cpu, case: &Case) -> u64 {
        let words = case.words();
        for (k, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = words.get(k).copied().unwrap_or(0);
        }
        c.g[A0][0] = DEST as u64;
        c.g[A1][0] = FORMAT as u64;
        c.g[RA][0] = difftest::RA as u64;
        c.pc = SPRINTF;
        difftest::events::drive(c, ssx3_ee::s15::f_00417828__generated);
        c.g[V0][0]
    }

    /// The new side: `format` over a `GuestVa`, the bytes and a NUL written to the destination.
    fn run_new(c: &mut Cpu, case: &Case) -> ssx3_printf::Formatted {
        let loc = locale(c);
        let out = {
            let mut va = GuestVa::new(c, ap_block());
            ssx3_printf::format(&loc, &case.format, &mut va)
        };
        if out.bytes.len() <= LARGE_OUTPUT {
            put_cstr(c, DEST, &out.bytes);
        }
        out
    }

    fn until_nul(c: &mut Cpu, at: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for k in 0..DEST_LEN {
            let b = c.bus.read8(at + k);
            if b == 0 {
                break;
            }
            out.push(b);
        }
        out
    }

    fn esc(b: &[u8]) -> String {
        b.escape_ascii().to_string()
    }

    fn describe(case: &Case, seed: u32) -> String {
        format!(
            "seed {seed}: format \"{}\" locale name {} mb_cur_max {}\nslots {:x?}",
            esc(&case.format),
            case.name % 7,
            case.mb,
            case.slots
        )
    }

    fn skips() -> [std::ops::Range<u32>; 4] {
        [
            difftest::SP - 0x4000..difftest::SP,
            FTS_BUF..BW_VFPRINTF_IOV,
            BW_VFPRINTF_IOV..BW_VFIPRINTF_IOV,
            BW_VFIPRINTF_IOV..STATICS_END,
        ]
    }

    /// Cases the engine flagged as `overrun` (compared against nothing).
    /// Outputs longer than this (a `*` width that read a stray slot, say a double's low half) are
    /// too large to compare, not mismatches: the old run is skipped and counted.
    const LARGE_OUTPUT: usize = 0x3000;
    static SKIPPED_LARGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static OVERRUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    static DIGIT_OVERFLOWS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// A case the engine flagged `digit_overflow` (the old `FloatToStr` would write past its
    /// 168-byte static buffer into libkernl data, so the twin is not comparable): counted, not
    /// compared. It must have a float conversion with a precision or magnitude the buffer cannot
    /// hold: a `*`, a number of at least 100 in the format, or a double of 2^49 or more.
    fn expect_float_overflow(case: &Case, seed: u32) {
        let has_float = case.format.iter().any(|b| b"eEfgG".contains(b));
        let big = case.format.contains(&b'*')
            || case
                .format
                .windows(3)
                .any(|w| w.iter().all(|b| b.is_ascii_digit()))
            || case
                .slots
                .iter()
                .any(|sl| matches!(sl, Slot::Dbl(v) if (v >> 52) & 0x7ff >= 0x430));
        assert!(
            has_float && big,
            "{}\ndigit_overflow without a float conversion of large precision or magnitude",
            describe(case, seed)
        );
        DIGIT_OVERFLOWS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// One case against the twin; the failure message has the format, the slots and both
    /// outputs, `"old vs new"`.
    fn check(case: &Case, seed: u32) {
        let mut b = world(case, seed);
        let new = run_new(&mut b, case);
        if new.overrun {
            // A multibyte decode ran past the format's end: the old body keeps reading there,
            // the engine flags it instead (the game never leaves the "C" locale). Expected.
            assert!(
                locale(&mut b).charset != Charset::SingleByte,
                "{}\noverrun with a single-byte locale",
                describe(case, seed)
            );
            OVERRUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        if new.digit_overflow {
            expect_float_overflow(case, seed);
            return;
        }
        if new.bytes.len() > LARGE_OUTPUT {
            SKIPPED_LARGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        if record_result(&b, seed, new.result as i32 as i64 as u64) {
            return;
        }
        // Debug aid: print each case before the old run (to find a runaway).
        if std::env::var_os("SSX3_PRINTF_TRACE").is_some() {
            eprintln!("CASE {}", describe(case, seed));
        }
        let mut a = world(case, seed);
        let v0 = run_old(&mut a, case);
        let (old_bytes, new_bytes) = (until_nul(&mut a, DEST), until_nul(&mut b, DEST));
        assert!(
            old_bytes == new_bytes,
            "{}\nbytes: \"{}\" vs \"{}\"",
            describe(case, seed),
            esc(&old_bytes),
            esc(&new_bytes)
        );
        assert!(
            v0 as u32 == new.result && v0 == new.result as i32 as i64 as u64,
            "{}\nv0: {:#x} vs {:#x}",
            describe(case, seed),
            v0,
            new.result
        );
        let diff = ram_diff_skipping(&a, &b, &skips());
        assert!(diff.is_empty(), "{}\nram: {diff:#?}", describe(case, seed));
    }

    // --- The generator. ---

    fn pick<T: Copy>(r: &mut Rng, xs: &[T]) -> T {
        xs[r.next_u32() as usize % xs.len()]
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// 0, ±1, the 64-bit and 32-bit edges, small values and random bits.
    fn int_value(r: &mut Rng) -> u64 {
        match r.next_u32() % 12 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => i64::MIN as u64,
            4 => i64::MAX as u64,
            5 => pick(
                r,
                &[
                    0xffff_ffff,
                    0x8000_0000,
                    0x7fff_ffff,
                    0x1_0000_0000,
                    0xffff,
                    0x8000,
                ],
            ),
            6 => (r.next_u32() % 100) as u64,
            7 => (-((r.next_u32() % 100) as i64)) as u64,
            8 => r.next_u32() as u64,
            9 => (r.next_u32() as i32) as i64 as u64,
            _ => rand64(r),
        }
    }

    /// A `*` width or precision: |v| <= 300 (the old engine pads byte by byte, so a random 32-bit
    /// value would run the cycle budget out), both signs, with random upper halves a quarter of
    /// the time (the engine reads the low 32 bits). `i32::MIN` is dropped: its output is not
    /// shown to be bounded from the old body.
    fn star_value(r: &mut Rng, _width: bool) -> u64 {
        let v = match r.next_u32() % 10 {
            0 => 0i32,
            1 => -1,
            2 => 1,
            _ => (r.next_u32() % 601) as i32 - 300,
        };
        let low = v as u32 as u64;
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32 | low
        } else {
            v as i64 as u64
        }
    }

    /// A double bit pattern of every class the formats must handle.
    fn double_value(r: &mut Rng) -> u64 {
        let sign = (r.next_u32() as u64 & 1) << 63;
        let f = |v: f64| v.to_bits();
        match r.next_u32() % 14 {
            0 => sign,
            1 => sign | (rand64(r) & 0x000f_ffff_ffff_ffff),
            2 => f(f64::MIN_POSITIVE) | sign,
            3 => {
                let k = (r.next_u32() % 29) as i32 - 6;
                let v = f(10f64.powi(k));
                (v as i64 + (r.next_u32() % 3) as i64 - 1) as u64 | sign
            }
            4 => f((r.next_u32() % 2000) as f64 + 0.5) | sign,
            5 => {
                f((r.next_u32() % 2000) as f64
                    / [2.0, 4.0, 8.0, 16.0, 1000.0][(r.next_u32() % 5) as usize])
                    | sign
            }
            6 => {
                pick(
                    r,
                    &[
                        f(0.1),
                        f(1.0 / 3.0),
                        f(2.0 / 3.0),
                        f(0.3),
                        f(2.675),
                        f(1e22),
                        f(1e23),
                    ],
                ) | sign
            }
            7 => sign | 0x7ff0_0000_0000_0000,
            8 => sign | 0x7ff0_0000_0000_0000 | (rand64(r) & 0x000f_ffff_ffff_ffff) | 1,
            9 => f(1e300 * (1.0 + (r.next_u32() % 1000) as f64 / 1000.0)) | sign,
            10 => f(f64::MAX) | sign,
            11 => f((r.next_u32() % 100) as f64) | sign,
            12 => {
                f((r.next_u32() as f64 / 7.0) * 10f64.powi((r.next_u32() % 20) as i32 - 10)) | sign
            }
            _ => rand64(r),
        }
    }

    fn str_value(r: &mut Rng) -> Slot {
        let len = match r.next_u32() % 8 {
            0 => return Slot::Str(None),
            1 => 0,
            2 | 3 => (r.next_u32() % 6) as usize,
            4 => 0x80,
            _ => (r.next_u32() % 24) as usize,
        };
        Slot::Str(Some(
            (0..len)
                .map(|_| match r.next_u32() % 10 {
                    0 => 1 + (r.next_u32() % 255) as u8,
                    1 => b'%',
                    _ => 0x20 + (r.next_u32() % 0x5f) as u8,
                })
                .collect(),
        ))
    }

    /// A literal run: ASCII, Shift-JIS, EUC-JP and JIS sequences (valid and not), lone high
    /// and control bytes. Never a `%` or a NUL.
    fn literal(r: &mut Rng, out: &mut Vec<u8>) {
        let pieces = r.next_u32() % 5;
        for _ in 0..pieces {
            match r.next_u32() % 14 {
                0..=5 => {
                    let b = 0x20 + (r.next_u32() % 0x5f) as u8;
                    out.push(if b == b'%' { b'#' } else { b });
                }
                6 => {
                    let lead = if r.next_u32() & 1 == 0 {
                        0x81 + (r.next_u32() % 0x1f) as u8
                    } else {
                        0xe0 + (r.next_u32() % 0x10) as u8
                    };
                    let trail = if r.next_u32() & 1 == 0 {
                        0x40 + (r.next_u32() % 0x3f) as u8
                    } else {
                        0x80 + (r.next_u32() % 0x7d) as u8
                    };
                    out.extend([lead, trail]);
                }
                7 => out.extend([
                    0x81 + (r.next_u32() % 0x1f) as u8,
                    0x20 + (r.next_u32() % 0x20) as u8,
                ]),
                8 => out.extend([
                    0xa1 + (r.next_u32() % 0x5e) as u8,
                    0xa1 + (r.next_u32() % 0x5e) as u8,
                ]),
                9 => out.extend([
                    0xa1 + (r.next_u32() % 0x5e) as u8,
                    0x20 + (r.next_u32() % 0x80) as u8,
                ]),
                10 => {
                    let seqs: [&[u8]; 4] = [b"\x1b$B", b"\x1b(B", b"\x1b(J", b"\x1b$@"];
                    out.extend_from_slice(pick(r, &seqs));
                    for _ in 0..r.next_u32() % 4 {
                        let b = 0x21 + (r.next_u32() % 0x5e) as u8;
                        out.push(if b == b'%' { b'&' } else { b });
                        let b = 0x21 + (r.next_u32() % 0x5e) as u8;
                        out.push(if b == b'%' { b'&' } else { b });
                    }
                }
                11 => out.push(0x80 + (r.next_u32() % 0x80) as u8),
                12 => out.push(1 + (r.next_u32() % 0x1f) as u8),
                _ => out.push(0xff),
            }
        }
    }

    /// Append one conversion (flags, width, precision, length, conversion character) and its
    /// slots.
    fn conversion(r: &mut Rng, fmt: &mut Vec<u8>, slots: &mut Vec<Slot>) {
        fmt.push(b'%');
        for _ in 0..r.next_u32() % 4 {
            fmt.push(pick(r, b"-+ #0'"));
        }
        match r.next_u32() % 5 {
            2 => {
                let w = if r.next_u32() % 8 == 0 {
                    100 + r.next_u32() % 21
                } else {
                    1 + r.next_u32() % 30
                };
                fmt.extend(w.to_string().bytes());
            }
            3 => {
                fmt.push(b'*');
                slots.push(Slot::Int(star_value(r, true)));
            }
            _ => {}
        }
        let kind = r.next_u32() % 22;
        let float = matches!(kind, 14..=18);
        match r.next_u32() % 5 {
            1 => fmt.push(b'.'),
            2 => {
                fmt.push(b'.');
                let p = if float {
                    pick(r, &[0u32, 1, 2, 3, 6, 10, 15, 16, 17, 18, 20, 30, 40])
                } else {
                    r.next_u32() % 21
                };
                fmt.extend(p.to_string().bytes());
            }
            3 => {
                fmt.extend(b".*");
                slots.push(Slot::Int(star_value(r, false)));
            }
            _ => {}
        }
        let lengths: [&[u8]; 6] = [b"", b"", b"h", b"l", b"ll", b"q"];
        fmt.extend_from_slice(pick(r, &lengths));
        match kind {
            0..=4 => {
                fmt.push(pick(r, b"diDuU"));
                slots.push(Slot::Int(int_value(r)));
            }
            5..=7 => {
                fmt.push(pick(r, b"xXoO"));
                slots.push(Slot::Int(int_value(r)));
            }
            8 => {
                fmt.push(b'c');
                slots.push(Slot::Int(int_value(r)));
            }
            9..=11 => {
                fmt.push(b's');
                slots.push(str_value(r));
            }
            12 => {
                fmt.push(b'p');
                slots.push(Slot::Int(pick(
                    r,
                    &[0, 1, 0x1234, 0xdead_beef, u64::MAX, 0x8000_0000],
                )));
            }
            13 => {
                fmt.push(b'n');
                slots.push(Slot::Cnt);
            }
            14..=18 => {
                fmt.push(b"eEfgG"[(kind - 14) as usize]);
                slots.push(Slot::Dbl(double_value(r)));
            }
            19 => fmt.push(b'%'),
            _ => fmt.push(pick(r, b"kywvZB")),
        }
    }

    fn random_case(r: &mut Rng) -> Case {
        let mut fmt = Vec::new();
        let mut slots = Vec::new();
        for _ in 0..1 + r.next_u32() % 4 {
            literal(r, &mut fmt);
            conversion(r, &mut fmt, &mut slots);
        }
        literal(r, &mut fmt);
        if r.next_u32() % 20 == 0 {
            // A format that ends inside a conversion.
            fmt.push(b'%');
            for _ in 0..r.next_u32() % 3 {
                fmt.push(pick(r, b"-+ #0'.*5hlq"));
            }
        }
        let name = match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 | 3 => 2,
            4 => 3,
            5 => 4,
            6 => 5,
            _ => 6,
        };
        let mb = match r.next_u32() % 40 {
            0 => 0,
            1 => 4,
            n => 1 + n % 3,
        };
        Case {
            name,
            mb,
            format: fmt,
            slots,
            extra: Vec::new(),
        }
    }

    /// At least 20,000 random formats, arguments and locales (fewer under `SSX3_DIFF_SEEDS`).
    #[test]
    fn random_formats_match_the_twin() {
        let n = difftest::seed_count(20_000);
        let mut r = Rng(0x6e34_7072_696e_7466);
        let (mut floats, mut counts, mut strings) = (0, 0, 0);
        let skipped_before = SKIPPED_LARGE.load(std::sync::atomic::Ordering::Relaxed);
        for seed in 0..n {
            let case = random_case(&mut r);
            for slot in &case.slots {
                match slot {
                    Slot::Dbl(_) => floats += 1,
                    Slot::Cnt => counts += 1,
                    Slot::Str(_) => strings += 1,
                    Slot::Int(_) => {}
                }
            }
            check(&case, seed);
        }
        let skipped = SKIPPED_LARGE.load(std::sync::atomic::Ordering::Relaxed) - skipped_before;
        // About 2.3% of the seeded cases exceed LARGE_OUTPUT: the integer engine reads a double's
        // or a random upper half's low word as a `*` width (the `l` before a float conversion
        // stops the dispatch scan). They are not compared; at most 5% may be skipped.
        assert!(
            skipped * 20 <= n as usize,
            "{skipped} of {n} cases had outputs too large to compare"
        );
        if n >= 2_000 {
            assert!(
                floats > n / 8 && counts > n / 40 && strings > n / 8,
                "fixtures too narrow: {floats} floats, {counts} %n, {strings} strings in {n} cases"
            );
        }
    }

    // --- The deterministic edge tables. ---

    fn run_everywhere(case: Case, k: usize) {
        check(&case, k as u32);
        check(&case.locale(1 + k % 6, 1 + (k as u32 / 6) % 3), k as u32);
    }

    /// Conversions, flags, lengths, `*`, `%n` widths, null and bounded strings, `%p`, `%c` with 0,
    /// the legacy `D`, `O`, `U`, `'` grouping, formats that end early.
    #[test]
    fn edge_table_matches_the_twin() {
        let ints = [
            0u64,
            1,
            u64::MAX,
            i64::MIN as u64,
            i64::MAX as u64,
            0x8000_0000,
            0xffff_ffff,
            0x1_0000_0000,
            0x1234_5678_9abc_def0,
            0xffff_1234,
            1_234_567,
            12,
        ];
        let int_formats: &[&[u8]] = &[
            b"%d", b"%i", b"%u", b"%x", b"%X", b"%o", b"%#x", b"%#X", b"%#o", b"%+d", b"% d",
            b"%+ d", b"% +d", b"%05d", b"%-5d|", b"%-05d|", b"%+05d", b"%.0d", b"%.5d", b"%8.5d",
            b"%-8.5d|", b"%08.5d", b"%#.0o", b"%.0x", b"%'d", b"%'u", b"%'x", b"%hd", b"%hu",
            b"%hx", b"%ld", b"%lld", b"%qd", b"%lu", b"%llx", b"%lo", b"%qu", b"%D", b"%O", b"%U",
            b"%hD", b"%lD", b"%10d", b"%-10x|", b"%#10o", b"%020llu", b"%c", b"%5c", b"%-5c|",
            b"%p", b"%10p", b"%-12p|", b"%.4p", b"%+p", b"%#p",
        ];
        let mut k = 0;
        for fmt in int_formats {
            for &v in &ints {
                run_everywhere(Case::new(fmt, vec![i(v)]), k);
                k += 1;
            }
        }
        // `*` widths and precisions, negative ones included.
        let neg = |v: i32| i(v as i64 as u64);
        for fmt in [
            &b"%*d|"[..],
            b"%-*d|",
            b"%.*d",
            b"%*.*d|",
            b"%0*d",
            b"%*.*s|",
            b"%.*s",
            b"%*c|",
            b"%*.*f|",
        ] {
            for (w, p) in [(5, 3), (-5, 3), (0, 0), (-1, -1), (12, -3), (3, 20)] {
                let value = if fmt.ends_with(b"f|") {
                    d(2.5)
                } else if fmt.contains(&b's') {
                    s(b"abcdef")
                } else {
                    i(42)
                };
                let mut slots = vec![neg(w)];
                if fmt.contains(&b'.') {
                    slots.push(neg(p));
                }
                slots.push(value);
                run_everywhere(Case::new(fmt, slots), k);
                k += 1;
            }
        }
        // `%c` with 0, then text after it.
        run_everywhere(Case::new(b"a%cb%5cc", vec![i(0), i(0)]), k);
        // Strings.
        let long = vec![b'z'; 0x80];
        let str_formats: &[&[u8]] = &[
            b"%s", b"%10s|", b"%-10s|", b"%.2s", b"%.0s", b"%.10s", b"%10.2s|", b"%05s", b"%.5s",
            b"%.200s", b"%'s",
        ];
        for fmt in str_formats {
            for v in [
                Slot::Str(None),
                s(b""),
                s(b"abc"),
                s(b"abcdefghijkl"),
                s(&long),
            ] {
                k += 1;
                run_everywhere(Case::new(fmt, vec![v]), k);
            }
        }
        // `%n` at each width, after text and after conversions.
        for fmt in [
            &b"ab%n"[..],
            b"ab%hn",
            b"ab%ln",
            b"ab%lln",
            b"ab%qn",
            b"x%5d%n",
            b"%s%hn!",
            b"%n",
            b"%-6d|%ln",
        ] {
            k += 1;
            run_everywhere(Case::new(fmt, vec![i(7), Slot::Cnt, Slot::Cnt]), k);
            k += 1;
            run_everywhere(Case::new(fmt, vec![s(b"hello"), Slot::Cnt]), k);
        }
        // Formats that end early or hold nothing.
        for fmt in [
            &b""[..],
            b"abc",
            b"%",
            b"abc%",
            b"%-",
            b"%5",
            b"%.",
            b"%h",
            b"%ll",
            b"%l",
            b"%%",
            b"100%%",
            b"%5%",
            b"%k",
            b"%#0'+ -5.3lld",
        ] {
            k += 1;
            run_everywhere(Case::new(fmt, vec![i(9), i(10), i(11)]), k);
        }
        // Several conversions, slot order.
        run_everywhere(
            Case::new(
                b"%d %s %c %x %5.2f %n",
                vec![
                    i(-3i64 as u64),
                    s(b"str"),
                    i(b'Q' as u64),
                    i(0xbeef),
                    d(3.14159),
                    Slot::Cnt,
                ],
            ),
            k + 1,
        );
    }

    /// Every float class through every float format and the flags that change them.
    #[test]
    fn float_edge_table_matches_the_twin() {
        let mut values: Vec<f64> = vec![
            0.0,
            -0.0,
            f64::MIN_POSITIVE,
            5e-324,
            -5e-324,
            f64::from_bits(0x000f_ffff_ffff_ffff),
            1e-5,
            1e-4,
            1e-3,
            0.1,
            0.5,
            1.0,
            1.5,
            2.5,
            0.125,
            0.375,
            1.0 / 3.0,
            2.0 / 3.0,
            9.5,
            9.999_999_5,
            99.5,
            0.999_999_5,
            1e5,
            1e10,
            1e15,
            1e16,
            1e17,
            1e21,
            1e22,
            123_456_789.125,
            1e100,
            1e300,
            f64::MAX,
            -1.0,
            -123.456,
            2.675,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        for k in -5..=22 {
            let v = 10f64.powi(k);
            values.extend([
                v,
                f64::from_bits(v.to_bits() + 1),
                f64::from_bits(v.to_bits() - 1),
            ]);
        }
        let mut bits: Vec<u64> = values.iter().map(|v| v.to_bits()).collect();
        bits.extend([
            0x7ff8_0000_0000_0000,
            0xfff8_0000_0000_0000,
            0x7ff0_0000_0000_0001,
            0xfff0_0000_0000_0001,
            0x7fff_ffff_ffff_ffff,
        ]);
        let formats: &[&[u8]] = &[
            b"%f",
            b"%e",
            b"%E",
            b"%g",
            b"%G",
            b"%.0f",
            b"%.0e",
            b"%.0g",
            b"%.1f",
            b"%.2f",
            b"%.3e",
            b"%.10f",
            b"%.17g",
            b"%.17e",
            b"%.20f",
            b"%.30g",
            b"%.40f",
            b"%#g",
            b"%#.0f",
            b"%#.0e",
            b"%'f",
            b"%'.2f",
            b"%+f",
            b"% f",
            b"%010.3f",
            b"%-12.4e|",
            b"%+012.2E",
            b"%12g",
            b"%lf",
            b"%.1g",
            b"%.5G",
            b"%#.3g",
            b"%020f",
        ];
        for (k, &v) in bits.iter().enumerate() {
            for (j, fmt) in formats.iter().enumerate() {
                let case = Case::new(fmt, vec![Slot::Dbl(v)]);
                let n = k * formats.len() + j;
                check(&case, n as u32);
                if n % 9 == 0 {
                    check(&case.locale(2 + n % 3, 2), n as u32);
                }
            }
        }
    }

    /// Literal runs under each charset and `mb_cur_max`: valid and invalid Shift-JIS, EUC-JP and
    /// JIS sequences, escapes cut short, a conversion after each.
    #[test]
    fn multibyte_literals_match_the_twin() {
        let formats: &[&[u8]] = &[
            b"ab",
            b"\x81\x40",
            b"\x81",
            b"\x81\x20",
            b"\xe0\x7e%d",
            b"\xef\xfcx%s",
            b"\xa1\xa1%d",
            b"\xa1",
            b"\xa1\x20",
            b"\xfe\xfe|%d",
            b"\xff",
            b"\x80\x41",
            b"\x1b$B!!\x1b(B%d",
            b"\x1b$Bab",
            b"\x1b(B",
            b"\x1b$@",
            b"\x1b",
            b"\x1b$",
            b"\x1b$B",
            b"x\x1b$B\x30\x21%d\x1b(Bz",
            b"\x1b(Jabc%d",
            b"\x1b$B\x30\x21\x30",
            b"\xb1\xb2\xb3%s\x1b$B\x30\x21",
        ];
        let mut k = 0;
        for fmt in formats {
            for name in 0..7 {
                for mb in 0..5u32 {
                    k += 1;
                    let case = Case::new(fmt, vec![i(7), s(b"abc")]).locale(name, mb);
                    check(&case, k);
                }
            }
        }
    }

    // --- The owned API. ---

    static LONG_STR: [u8; 40] = [b'k'; 40];

    fn slots_of(args: &[Arg]) -> Vec<Slot> {
        args.iter()
            .map(|a| match *a {
                Arg::Int(v) => Slot::Int(v),
                Arg::Double(f) => Slot::Dbl(f.to_bits()),
                Arg::Str(b) => {
                    let end = b.iter().position(|&x| x == 0).unwrap_or(b.len());
                    Slot::Str(Some(b[..end].to_vec()))
                }
                Arg::GuestStr(p) | Arg::Count(p) => Slot::Int(p as u64),
            })
            .collect()
    }

    /// `sprintf_bytes` and `sprintf_guest_format` with each `Arg` variant against the twin given
    /// the equivalent guest strings: the bytes, and the `%n` target words.
    #[test]
    fn owned_api_matches_the_twin() {
        let guest_str = STRS + 0xa00;
        let (count_a, count_b) = (COUNTS + 0x80, COUNTS + 0x90);
        let case = |fmt: &'static [u8], args: Vec<Arg<'static>>| (fmt, args);
        let cases = vec![
            case(
                b"%d|%x|%s|%.3f|%n",
                vec![
                    Arg::Int(-5i64 as u64),
                    Arg::Int(0xbeef),
                    Arg::Str(b"hello"),
                    Arg::Double(3.14159),
                    Arg::Count(count_a),
                ],
            ),
            case(
                b"%s|%s|%5s|%.2s|%s",
                vec![
                    Arg::GuestStr(guest_str),
                    Arg::GuestStr(0),
                    Arg::Str(b"ab"),
                    Arg::Str(b"xyz\0hidden"),
                    Arg::Str(&LONG_STR),
                ],
            ),
            case(
                b"%lld %c %p %hn %'d",
                vec![
                    Arg::Int(i64::MIN as u64),
                    Arg::Int(0x41),
                    Arg::Int(0xdead_beef),
                    Arg::Count(count_b),
                    Arg::Int(1_234_567),
                ],
            ),
            case(
                b"%e %G %f",
                vec![
                    Arg::Double(1e-300),
                    Arg::Double(f64::NAN),
                    Arg::Double(-0.0),
                ],
            ),
            case(b"%s", vec![Arg::Int(guest_str as u64)]),
            case(b"", vec![]),
            case(b"no conversions", vec![]),
        ];
        for (k, (fmt, args)) in cases.iter().enumerate() {
            for (name, mb) in [(0usize, 1u32), (2, 2), (4, 3)] {
                let mut case = Case::new(fmt, slots_of(args)).locale(name, mb);
                case.extra.push((guest_str, b"guest string".to_vec()));
                let seed = k as u32;
                if difftest::vectors::replay() {
                    // The typed side alone (no oracle): its bytes and the RAM it leaves (the
                    // `%n` targets) per call, against the recorded outcomes. The old chain's
                    // ports read the switch tables only the oracle's image overlay has.
                    for guest_format in [false, true] {
                        let mut b = world(&case, seed);
                        let out = if guest_format {
                            sprintf_guest_format(&mut b, FORMAT, args)
                        } else {
                            sprintf_bytes(&mut b, fmt, args)
                        };
                        let mut digest = difftest::vectors::Digest::default();
                        digest.ram(&b, &skips());
                        digest.u64(out.len() as u64);
                        for &byte in &out {
                            digest.u64(byte as u64);
                        }
                        difftest::vectors::check_outcome(seed, &digest);
                    }
                    continue;
                }
                let mut a = world(&case, seed);
                run_old(&mut a, &case);
                let old = until_nul(&mut a, DEST);
                let mut counts_old = Vec::new();
                for off in 0..COUNTS_LEN {
                    counts_old.push(a.bus.read8(COUNTS + off));
                }

                for guest_format in [false, true] {
                    let mut b = world(&case, seed);
                    let out = if guest_format {
                        sprintf_guest_format(&mut b, FORMAT, args)
                    } else {
                        sprintf_bytes(&mut b, fmt, args)
                    };
                    assert!(
                        old == out,
                        "case {k} (guest format {guest_format}): \"{}\" vs \"{}\"",
                        esc(&old),
                        esc(&out)
                    );
                    let counts_new: Vec<u8> = (0..COUNTS_LEN)
                        .map(|off| b.bus.read8(COUNTS + off))
                        .collect();
                    assert!(
                        counts_old == counts_new,
                        "case {k}: %n targets {counts_old:x?} vs {counts_new:x?}"
                    );
                }
            }
        }
    }

    /// `locale` reads each charset name, `mb_cur_max` and the C `lconv` strings.
    #[test]
    fn locale_reads_the_guest_state() {
        for (name, charset) in [
            (0, Charset::SingleByte),
            (1, Charset::SingleByte),
            (2, Charset::ShiftJis),
            (3, Charset::EucJp),
            (4, Charset::Jis),
            (5, Charset::SingleByte),
            (6, Charset::SingleByte),
        ] {
            for mb in [0, 1, 2, 3] {
                let mut c = world(&Case::new(b"", vec![]).locale(name, mb), 0);
                // newlib's C `lconv` ("." and empty strings): the synthetic image has hash
                // words there. `c_library` also points `_impure_ptr` and `MB_CUR_MAX` at its
                // own reent: the case's go back.
                difftest::c_library(&mut c);
                c.bus.write32(REENT_PTR, REENT);
                c.bus.write32(MB_LEN, mb);
                let l = locale(&mut c);
                assert_eq!((l.charset, l.mb_cur_max), (charset, mb), "name {name}");
                assert_eq!(l.decimal_point, b".".to_vec());
                assert!(l.thousands_sep.is_empty() && l.grouping.is_empty());
            }
        }
    }

    // --- The guest entry points (`_sprintf_r`, `vsprintf`, `vsnprintf`) against their twins. ---

    use ssx3_ee_rt::funcs::GuestFn;

    /// The argument reent of `_sprintf_r`, which the old formatter does not read.
    const REENT2: u32 = FIX + 0x1800;

    #[derive(Clone, Copy, Debug)]
    enum Entry {
        SprintfR,
        Vsprintf,
        /// The room `n`.
        Vsnprintf(u32),
    }

    impl Entry {
        fn pc(self) -> u32 {
            match self {
                Entry::SprintfR => 0x0041_77b0,
                Entry::Vsprintf => 0x0041_86c8,
                Entry::Vsnprintf(_) => 0x0041_8720,
            }
        }

        fn twin(self) -> GuestFn {
            match self {
                Entry::SprintfR => ssx3_ee::s15::f_004177b0__generated,
                Entry::Vsprintf => ssx3_ee::s15::f_004186c8__generated,
                Entry::Vsnprintf(_) => ssx3_ee::s15::f_00418720__generated,
            }
        }

        fn adapter(self) -> GuestFn {
            match self {
                Entry::SprintfR => crate::stdio::a_sprintf_r,
                Entry::Vsprintf => crate::stdio::a_vsprintf,
                Entry::Vsnprintf(_) => crate::stdio::a_vsnprintf,
            }
        }
    }

    /// [`world`] plus what the entry needs: `_sprintf_r` gets its own reent and its stack
    /// arguments from slot 5 (the fifth register slot is the last).
    fn entry_world(case: &Case, seed: u32, entry: Entry) -> Box<Cpu> {
        let mut c = world(case, seed);
        let frame = match entry {
            Entry::SprintfR => 0xe0,
            Entry::Vsprintf => 0x70,
            Entry::Vsnprintf(_) => 0x80,
        };
        c.bus.write8(difftest::SP - frame - 0x50 + 0x28, 0);
        if let Entry::SprintfR = entry {
            for k in 0..0x100 {
                c.bus.write32(REENT2 + 4 * k, 0);
            }
            // The old body formats under the global reent: the case's locale is there, the
            // argument reent carries a different one that must not be read.
            c.bus.write32(
                REENT2 + REENT_LOCALE,
                name_ptr(case.name + 2 + seed as usize % 3),
            );
            let mut words = case.words();
            words.extend(std::iter::repeat(0).take(SPARE_SLOTS));
            for (k, w) in words.iter().enumerate().skip(5) {
                c.bus.write64(difftest::SP + 8 * (k as u32 - 5), *w);
            }
        }
        c
    }

    fn entry_regs(c: &mut Cpu, case: &Case, entry: Entry) {
        let words = case.words();
        c.g[RA][0] = difftest::RA as u64;
        c.pc = entry.pc();
        match entry {
            Entry::SprintfR => {
                c.g[A0][0] = REENT2 as u64;
                c.g[A1][0] = DEST as u64;
                c.g[A2][0] = FORMAT as u64;
                for (k, reg) in [A3, T0, T1, T2, T3].into_iter().enumerate() {
                    c.g[reg][0] = words.get(k).copied().unwrap_or(0);
                }
            }
            Entry::Vsprintf => {
                c.g[A0][0] = DEST as u64;
                c.g[A1][0] = FORMAT as u64;
                c.g[A2][0] = ap_block() as u64;
            }
            Entry::Vsnprintf(n) => {
                c.g[A0][0] = DEST as u64;
                c.g[A1][0] = n as u64;
                c.g[A2][0] = FORMAT as u64;
                c.g[A3][0] = ap_block() as u64;
            }
        }
    }

    /// The engine's output length for the case, or `None` when the case is not comparable (a
    /// multibyte decode past the format's end, or an output too large for the old body).
    fn comparable_len(case: &Case, seed: u32) -> Option<usize> {
        let mut b = world(case, seed);
        let new = run_new(&mut b, case);
        if new.overrun {
            OVERRUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return None;
        }
        if new.digit_overflow {
            expect_float_overflow(case, seed);
            return None;
        }
        if new.bytes.len() > LARGE_OUTPUT {
            SKIPPED_LARGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return None;
        }
        Some(new.bytes.len())
    }

    /// One case through one entry: the twin (the whole old chain as real code) and the typed
    /// adapter, compared on the destination bytes through the NUL, all of `v0`, the return
    /// address and all RAM outside the stack window and the old chain's statics (`skips`).
    fn check_entry(case: &Case, seed: u32, entry: Entry) {
        let mut b = entry_world(case, seed, entry);
        entry_regs(&mut b, case, entry);
        entry.adapter()(&mut b);
        let what = format!("{entry:?}\n{}", describe(case, seed));
        assert_eq!(b.pc, difftest::RA, "{what}\nreturn address");
        if record_result(&b, seed, b.g[V0][0]) {
            return;
        }
        let mut a = entry_world(case, seed, entry);
        entry_regs(&mut a, case, entry);
        difftest::events::drive(&mut a, entry.twin());
        let (old_bytes, new_bytes) = (until_nul(&mut a, DEST), until_nul(&mut b, DEST));
        assert!(
            old_bytes == new_bytes,
            "{what}\nbytes: \"{}\" vs \"{}\"",
            esc(&old_bytes),
            esc(&new_bytes)
        );
        assert!(
            a.g[V0][0] == b.g[V0][0],
            "{what}\nv0: {:#x} vs {:#x}",
            a.g[V0][0],
            b.g[V0][0]
        );
        let diff = ram_diff_skipping(&a, &b, &skips());
        assert!(diff.is_empty(), "{what}\nram: {diff:#?}");
    }

    /// The rooms a `vsnprintf` case runs with: 0, 1, 2, len-1, len, len+1, len+2, half, a
    /// random one, a large one and `INT_MAX`.
    fn rooms(len: usize, r: &mut Rng) -> Vec<u32> {
        let len = len as u32;
        vec![
            0,
            1,
            2,
            len.saturating_sub(1),
            len,
            len + 1,
            len + 2,
            len / 2,
            r.next_u32() % (len + 4),
            1000,
            0x7fff_ffff,
        ]
    }

    fn run_entry_cases(cases: impl Iterator<Item = (Case, u32)>, kind: u32) {
        let mut r = Rng(0x6e34_656e_7472_7900 ^ kind as u64);
        for (case, seed) in cases {
            let Some(len) = comparable_len(&case, seed) else {
                continue;
            };
            match kind {
                0 => check_entry(&case, seed, Entry::SprintfR),
                1 => check_entry(&case, seed, Entry::Vsprintf),
                _ => {
                    for n in rooms(len, &mut r) {
                        check_entry(&case, seed, Entry::Vsnprintf(n));
                    }
                }
            }
        }
    }

    fn random_cases(salt: u64, n: u32) -> impl Iterator<Item = (Case, u32)> {
        let mut r = Rng(0x6e34_7261_6e64_0000 ^ salt);
        (0..n).map(move |seed| (random_case(&mut r), seed))
    }

    /// `_sprintf_r`: random formats, arguments (register slots, then the stack from slot 5) and
    /// locales; the locale comes from the argument reent.
    #[test]
    fn sprintf_r_matches_the_twin() {
        run_entry_cases(random_cases(1, difftest::seed_count(2_500)), 0);
    }

    /// `vsprintf`: the same over a `va_list`, the global reent.
    #[test]
    fn vsprintf_matches_the_twin() {
        run_entry_cases(random_cases(2, difftest::seed_count(2_500)), 1);
    }

    /// `vsnprintf`: the same with eleven rooms per case (see [`rooms`]).
    #[test]
    fn vsnprintf_matches_the_twin() {
        run_entry_cases(random_cases(3, difftest::seed_count(2_000)), 2);
    }

    fn t(format: &'static [u8], slots: Vec<Slot>) -> (&'static [u8], Vec<Slot>) {
        (format, slots)
    }

    /// Formats built for truncation: a string, a number, text around them, padding, floats,
    /// `%n` before and after the room runs out, several conversions, runs after a conversion
    /// that cut, a format that only has text, and empty ones; under the C locale and each
    /// multibyte one; every room of [`rooms`].
    #[test]
    fn vsnprintf_truncation_table_matches_the_twin() {
        let long = vec![b'q'; 40];
        let table: Vec<(&[u8], Vec<Slot>)> = vec![
            t(b"", vec![]),
            t(b"abc", vec![]),
            t(b"abcdefghij", vec![]),
            t(b"%s", vec![s(b"hello world")]),
            t(b"%s", vec![s(&long)]),
            t(b"%s|", vec![s(b"hello world")]),
            t(b"%s|tail", vec![s(b"hello world")]),
            t(b"%d", vec![i(123456)]),
            t(b"%d", vec![i(-5i64 as u64)]),
            t(b"ab%dcd", vec![i(12345)]),
            t(b"ab%dcd%d", vec![i(12345), i(6789)]),
            t(b"%5d|", vec![i(42)]),
            t(b"%-8d|%s", vec![i(42), s(b"xyz")]),
            t(b"%08.3f end", vec![d(3.14159)]),
            t(b"%e", vec![d(1.5e300)]),
            t(b"%s%s%s", vec![s(b"aa"), s(b"bb"), s(b"cc")]),
            t(b"%%%%%%", vec![]),
            t(b"x%ny%d", vec![Slot::Cnt, i(77)]),
            t(b"%d%n%s", vec![i(1000), Slot::Cnt, s(b"zzzz")]),
            t(b"%n%n", vec![Slot::Cnt, Slot::Cnt]),
            t(b"%sabc%d", vec![s(b"ab"), i(5)]),
            t(b"%c%c%c%c", vec![i(65), i(66), i(67), i(68)]),
            t(b"%", vec![]),
            t(b"abc%", vec![]),
            t(b"%.0s%d", vec![s(b"gone"), i(1)]),
            t(b"%10s|", vec![s(b"pad")]),
        ];
        let mut r = Rng(0x6e34_7472_756e_6300);
        let mut k = 0u32;
        for (fmt, slots) in &table {
            for (name, mb) in [(0, 1), (1, 1), (2, 2), (3, 2), (4, 3), (5, 1)] {
                let case = Case::new(fmt, slots.clone()).locale(name, mb);
                k += 1;
                let Some(len) = comparable_len(&case, k) else {
                    continue;
                };
                for n in rooms(len, &mut r) {
                    check_entry(&case, k, Entry::Vsnprintf(n));
                }
            }
        }
    }

    /// More than six varargs, so `sprintf`'s stack slots (slot 6 up) and `_sprintf_r`'s (slot 5
    /// up) are read; `%s` and `%n` among them.
    #[test]
    fn entries_read_the_stack_slots() {
        let slots = vec![
            i(1),
            i(2),
            i(3),
            i(4),
            i(5),
            i(6),
            i(7),
            s(b"seven"),
            d(8.5),
            Slot::Cnt,
            i(10),
        ];
        let case = Case::new(b"%d %d %d %d %d %d %d %s %.1f %n %d", slots);
        for seed in 0..4 {
            let len = comparable_len(&case, seed).expect("comparable");
            check_entry(&case, seed, Entry::SprintfR);
            check_entry(&case, seed, Entry::Vsprintf);
            for n in [0, 5, len as u32, len as u32 + 3] {
                check_entry(&case, seed, Entry::Vsnprintf(n));
            }
        }
    }
}
