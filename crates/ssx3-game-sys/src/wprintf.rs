//! The guest side of the native UTF-16 formatter (`ssx3_printf::wide`, cluster n36): the game's
//! `UStr_vsprintf` family on the owned engine, and the owned API typed callers use instead of a
//! guest stack buffer (`docs/porting/native-brief.md`, Rule 4).
//!
//! Entries (`TYPED`):
//!
//! - `UStr_vsprintf` (0x3dc450): [`ustr_vsprintf_entry`], the arguments from a guest `va_list`.
//! - `UStr_sprintf` (0x3dc9f8) and `UStr_Sprintf` (0x2c26d0): [`ustr_sprintf_entry`], the register
//!   slots `a2 a3 t0..t3`, then the caller's stack. The old wrappers spill those six words and
//!   `f12 f14 f16 f18` into one save area (the words at `+0x40..+0x50` below the slots, which
//!   `va_arg` only ever reads upward from the first slot) and call `UStr_vsprintf`; the float
//!   words are never read, doubles arrive in the integer slots (the game's EABI passes varargs in
//!   `a2..t3`).
//! - `UStr_SprintfAsciiFmt` (0x2c2718) and `UStr_SprintfAsciiFmt_2` (0x2c27c0):
//!   [`ustr_sprintf_ascii_entry`], the `char*` format widened (signed byte to unit) into a
//!   0x400-unit stack buffer, then the same engine.
//!
//! Every entry writes the units and the NUL to `dst` and returns what `UStr_vsprintf` leaves in
//! `v0`: the guest address one past the NUL (`dst + 2 * (units + 1)`; it does not depend on the
//! digits). `%n` stores through the guest at once (32 bits, the count of units so far).
//!
//! Not reproduced on purpose: the old `%f` path's heap traffic (`fcvt`'s `_cvtbuf` reallocation
//! and `_dtoa_r`'s bigints on the newlib heap), the stack scratch of the number field, a
//! destination that aliases the format or a `%s` argument (the old loop reads what it already
//! wrote; the engine formats first, then writes), and the two old-code faults
//! ([`ssx3_printf::wide::WideFault`]): they halt with a message.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_printf::wide::{WideFault, WideSource, format_wide};

/// Longest guest string read without a bound (a format, a `%s` argument).
const MAX_UNITS: usize = 1 << 20;
/// The old `UStr_SprintfAsciiFmt` buffer: 0x400 units at the bottom of its frame; a format of
/// 0x400 bytes or more writes its NUL over the saved `ra`.
const ASCII_BUFFER_UNITS: usize = 0x400;

const FORMAT_OVERRUN_MSG: &str = "UStr_vsprintf: the format ends inside a conversion";
const FIELD_OVERFLOW_MSG: &str =
    "UStr_vsprintf: a number field would overflow the old 128-unit field buffer";
const ASCII_FORMAT_MSG: &str =
    "UStr_SprintfAsciiFmt: the format does not fit the old 0x400-unit buffer";
const TOO_FEW_ARGS_MSG: &str = "UStr_sprintf: more conversions than arguments";
const STORE_COUNT_MSG: &str = "UStr_sprintf: %n has no owned meaning";

/// Halt the machine with a message (`Hooks::fatal`).
fn halt(c: &mut Cpu, msg: &str) {
    let pc = c.pc;
    c.fatal(pc, msg);
}

fn fault_message(f: WideFault) -> &'static str {
    match f {
        WideFault::FormatOverrun => FORMAT_OVERRUN_MSG,
        WideFault::FieldOverflow => FIELD_OVERFLOW_MSG,
    }
}

/// The UTF-16 units of the guest string at `at`, up to its NUL (a null pointer reads the unit at
/// address 0, as the old loop does).
fn read_units(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut out = Vec::new();
    loop {
        let u = c.lhu(at.wrapping_add(2 * out.len() as u32)) as u16;
        if u == 0 {
            return out;
        }
        out.push(u);
        if out.len() >= MAX_UNITS {
            halt(c, "UStr_vsprintf: unterminated guest string");
            return out;
        }
    }
}

/// The bytes of the guest string at `at`, up to its NUL.
fn read_bytes(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = c.lbu(at.wrapping_add(out.len() as u32)) as u8;
        if b == 0 {
            return out;
        }
        out.push(b);
        if out.len() >= MAX_UNITS {
            halt(c, "UStr_vsprintf: unterminated guest string");
            return out;
        }
    }
}

/// A [`WideSource`] over the argument slots of a guest varargs call: first the register slots
/// `regs` (the spilled `a2`/`a3`/`t0`..`t3` words), then 8-byte slots in guest memory from `ap`
/// (the caller's stack arguments, or a `va_list`). A slot is read as the old body reads it:
/// `lw` for an integer or a pointer, `ld` for a double.
///
/// An owned call ([`WideVa::owned`]) has no stack arguments behind its slots: one conversion too
/// many, or a `%n`, sets `error`, reads zeros and stores nothing.
pub struct WideVa<'c, 'r> {
    c: &'c mut Cpu,
    regs: &'r [u64],
    ap: Option<u32>,
    next: usize,
    error: Option<&'static str>,
}

impl<'c, 'r> WideVa<'c, 'r> {
    pub fn new(c: &'c mut Cpu, regs: &'r [u64], ap: u32) -> Self {
        Self {
            c,
            regs,
            ap: Some(ap),
            next: 0,
            error: None,
        }
    }

    /// Only the slots `args`.
    fn owned(c: &'c mut Cpu, args: &'r [u64]) -> Self {
        Self {
            c,
            regs: args,
            ap: None,
            next: 0,
            error: None,
        }
    }

    /// The next whole 64-bit slot.
    fn slot(&mut self) -> u64 {
        let k = self.next;
        self.next += 1;
        match (self.regs.get(k), self.ap) {
            (Some(&v), _) => v,
            (None, Some(ap)) => {
                let at = ap.wrapping_add(8 * (k - self.regs.len()) as u32);
                self.c.ld(at)
            }
            (None, None) => {
                self.error.get_or_insert(TOO_FEW_ARGS_MSG);
                0
            }
        }
    }
}

impl WideSource for WideVa<'_, '_> {
    fn int(&mut self) -> u32 {
        self.slot() as u32
    }

    fn double(&mut self) -> u64 {
        self.slot()
    }

    fn wide_string(&mut self) -> Option<Vec<u16>> {
        let p = self.slot() as u32;
        (p != 0).then(|| read_units(self.c, p))
    }

    fn ascii_string(&mut self) -> Option<Vec<u8>> {
        let p = self.slot() as u32;
        (p != 0).then(|| read_bytes(self.c, p))
    }

    fn store_count(&mut self, count: u32) {
        let at = self.slot() as u32;
        if self.ap.is_some() {
            self.c.sw(at, count as u64);
        } else {
            self.error.get_or_insert(STORE_COUNT_MSG);
        }
    }
}

/// Format `format` over the slots (`regs`, then `ap`) and write the units and the NUL to `dst`.
/// Returns `v0` (the address past the NUL); a [`WideFault`] halts and writes nothing.
fn format_into(c: &mut Cpu, dst: u32, format: &[u16], regs: &[u64], ap: u32) -> u32 {
    let out = {
        let mut source = WideVa::new(c, regs, ap);
        format_wide(format, &mut source)
    };
    if let Some(f) = out.fault {
        halt(c, fault_message(f));
        return 0;
    }
    for (k, &u) in out.units.iter().enumerate() {
        c.sh(dst.wrapping_add(2 * k as u32), u as u64);
    }
    let end = dst.wrapping_add(2 * out.units.len() as u32);
    c.sh(end, 0);
    end.wrapping_add(2)
}

/// `UStr_vsprintf(dst, fmt, ap)` (0x3dc450): the UTF-16 format at `fmt` over the guest
/// `va_list` at `ap` (8-byte slots).
pub fn ustr_vsprintf_entry(c: &mut Cpu, dst: u32, fmt: u32, ap: u32) -> u32 {
    let format = read_units(c, fmt);
    format_into(c, dst, &format, &[], ap)
}

/// `UStr_sprintf` (0x3dc9f8) and `UStr_Sprintf` (0x2c26d0): as [`ustr_vsprintf_entry`] over the
/// register slots `regs` (`a2 a3 t0 t1 t2 t3`) and then the caller's stack arguments from `ap`
/// (its `sp` at entry). The wrappers' `f12`..`f18` spill is never read by `va_arg`.
pub fn ustr_sprintf_entry(c: &mut Cpu, dst: u32, fmt: u32, regs: &[u64], ap: u32) -> u32 {
    let format = read_units(c, fmt);
    format_into(c, dst, &format, regs, ap)
}

/// The old byte-to-unit copy of `UStr_SprintfAsciiFmt`: each (signed) byte of the `char*`
/// format becomes one unit.
fn widen(format: &[u8]) -> Vec<u16> {
    format.iter().map(|&b| b as i8 as i16 as u16).collect()
}

/// `UStr_SprintfAsciiFmt` (0x2c2718) and `UStr_SprintfAsciiFmt_2` (0x2c27c0): the `char*`
/// format at `fmt` widened, then as [`ustr_sprintf_entry`]. A format of 0x400 bytes or more
/// overflows the old stack buffer: halt. A null `fmt` (the old `strlen` faults) halts too.
pub fn ustr_sprintf_ascii_entry(c: &mut Cpu, dst: u32, fmt: u32, regs: &[u64], ap: u32) -> u32 {
    if fmt == 0 {
        halt(c, "UStr_SprintfAsciiFmt: null format");
        return 0;
    }
    let bytes = read_bytes(c, fmt);
    if bytes.len() >= ASCII_BUFFER_UNITS {
        halt(c, ASCII_FORMAT_MSG);
        return 0;
    }
    format_into(c, dst, &widen(&bytes), regs, ap)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// The six register slots of a varargs call after `dst` and `fmt`.
fn reg_slots(c: &Cpu) -> [u64; 6] {
    [
        c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0],
    ]
}

fn a_ustr_vsprintf(c: &mut Cpu) {
    let r = ustr_vsprintf_entry(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_ustr_sprintf(c: &mut Cpu) {
    let regs = reg_slots(c);
    let sp = c.g[SP][0] as u32;
    let r = ustr_sprintf_entry(c, arg(c, 0), arg(c, 1), &regs, sp);
    set_ret(c, r);
    ret(c);
}

fn a_ustr_sprintf_ascii(c: &mut Cpu) {
    let regs = reg_slots(c);
    let sp = c.g[SP][0] as u32;
    let r = ustr_sprintf_ascii_entry(c, arg(c, 0), arg(c, 1), &regs, sp);
    set_ret(c, r);
    ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
/// `UStr_FormatFloat` (0x3dc068) and `UStr_FormatNumberField` (0x3dc148): only the old
/// `UStr_vsprintf` called them, and it runs on the engine now; a call halts with a message.
fn number_field_removed_a(c: &mut Cpu) {
    halt(
        c,
        "a UStr number-field call: UStr_vsprintf formats with ssx3_printf::wide",
    );
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_c068, number_field_removed_a, "UStr_FormatFloat"),
    (
        0x003d_c148,
        number_field_removed_a,
        "UStr_FormatNumberField",
    ),
    (0x003d_c450, a_ustr_vsprintf, "UStr_vsprintf"),
    (0x003d_c9f8, a_ustr_sprintf, "UStr_sprintf"),
    (0x002c_26d0, a_ustr_sprintf, "UStr_Sprintf"),
    (0x002c_2718, a_ustr_sprintf_ascii, "UStr_SprintfAsciiFmt"),
    (0x002c_27c0, a_ustr_sprintf_ascii, "UStr_SprintfAsciiFmt_2"),
];

// --- The owned API. ----------------------------------------------------------------------------

/// One argument of an owned call; each consumes one slot, as the guest `va_list` would.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WArg<'a> {
    /// An integer slot (`%c %C %d %i %o %u %x %X %p %P`, a `*` width or precision).
    Int(u32),
    /// A double (`%e %E %f %g %G`).
    Double(f64),
    /// A `%s` string (read up to its first NUL, if any); `None` prints `(null)`.
    Wide(Option<&'a [u16]>),
    /// A `%S` string of bytes (up to its first NUL); `None` prints `(null)`.
    Ascii(Option<&'a [u8]>),
}

/// Why an owned call has no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnedFault {
    /// The engine met an old-code fault.
    Engine(WideFault),
    /// The arguments do not match the format (too few, wrong kind, a `%n`, which has no owned
    /// meaning).
    Args(&'static str),
}

/// A [`WideSource`] over `args`: a mismatch sets `error` and reads zeros afterwards.
struct ArgSource<'a> {
    args: &'a [WArg<'a>],
    next: usize,
    error: Option<&'static str>,
}

impl<'a> ArgSource<'a> {
    fn fail(&mut self, msg: &'static str) {
        self.error.get_or_insert(msg);
    }

    fn take(&mut self) -> Option<WArg<'a>> {
        let arg = self.args.get(self.next).copied();
        if arg.is_none() {
            self.fail(TOO_FEW_ARGS_MSG);
        }
        self.next += 1;
        arg
    }
}

impl WideSource for ArgSource<'_> {
    fn int(&mut self) -> u32 {
        match self.take() {
            Some(WArg::Int(v)) => v,
            Some(WArg::Double(f)) => f.to_bits() as u32,
            Some(_) => {
                self.fail("UStr_sprintf: a string argument in an integer slot");
                0
            }
            None => 0,
        }
    }

    fn double(&mut self) -> u64 {
        match self.take() {
            Some(WArg::Double(f)) => f.to_bits(),
            Some(WArg::Int(v)) => v as u64,
            Some(_) => {
                self.fail("UStr_sprintf: a string argument in a floating-point slot");
                0
            }
            None => 0,
        }
    }

    fn wide_string(&mut self) -> Option<Vec<u16>> {
        match self.take() {
            Some(WArg::Wide(s)) => s.map(|s| {
                let end = s.iter().position(|&u| u == 0).unwrap_or(s.len());
                s[..end].to_vec()
            }),
            Some(WArg::Int(0)) => None,
            Some(_) => {
                self.fail("UStr_sprintf: a non-%s argument in a %s slot");
                None
            }
            None => None,
        }
    }

    fn ascii_string(&mut self) -> Option<Vec<u8>> {
        match self.take() {
            Some(WArg::Ascii(s)) => s.map(|s| {
                let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
                s[..end].to_vec()
            }),
            Some(WArg::Int(0)) => None,
            Some(_) => {
                self.fail("UStr_sprintf: a non-%S argument in a %S slot");
                None
            }
            None => None,
        }
    }

    fn store_count(&mut self, _count: u32) {
        let _ = self.take();
        self.fail(STORE_COUNT_MSG);
    }
}

/// [`ustr_sprintf_units`] reporting a fault instead of panicking.
pub fn ustr_sprintf_checked(format: &[u16], args: &[WArg]) -> Result<Vec<u16>, OwnedFault> {
    let end = format.iter().position(|&u| u == 0).unwrap_or(format.len());
    let mut source = ArgSource {
        args,
        next: 0,
        error: None,
    };
    let out = format_wide(&format[..end], &mut source);
    if let Some(e) = source.error {
        return Err(OwnedFault::Args(e));
    }
    match out.fault {
        Some(f) => Err(OwnedFault::Engine(f)),
        None => Ok(out.units),
    }
}

/// `UStr_Sprintf`/`UStr_sprintf` into an owned value (no NUL); the format is read up to its first
/// NUL. Without a machine there is nothing to halt: a fault (an engine fault, an argument that
/// does not fit the format, `%n`) panics with its message; use [`ustr_sprintf_checked`] to
/// handle it.
pub fn ustr_sprintf_units(format: &[u16], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_checked(format, args) {
        Ok(units) => units,
        Err(OwnedFault::Engine(f)) => panic!("{}", fault_message(f)),
        Err(OwnedFault::Args(e)) => panic!("{e}"),
    }
}

/// [`ustr_sprintf_units`] with the format read from guest memory at `format` (a localisation
/// string, say). A fault halts the machine with its message and gives an empty result.
pub fn ustr_sprintf_guest_format(c: &mut Cpu, format: u32, args: &[WArg]) -> Vec<u16> {
    let units = read_units(c, format);
    match ustr_sprintf_checked(&units, args) {
        Ok(out) => out,
        Err(OwnedFault::Engine(f)) => {
            halt(c, fault_message(f));
            Vec::new()
        }
        Err(OwnedFault::Args(e)) => {
            halt(c, e);
            Vec::new()
        }
    }
}

/// [`ustr_sprintf_units`] over guest pointers, for a text of the game's string table: the format
/// decides whether a string argument is read as bytes (`%S`) or as UTF-16 units (`%s`), as in the
/// guest's own call. Only the slots `args` are read. A fault (an engine fault, more conversions
/// than `args`, a `%n`) halts the machine with its message and gives an empty result. A string
/// without a NUL halts too, but gives the text up to where reading it stopped.
pub fn ustr_sprintf_guest_args(c: &mut Cpu, format: &[u16], args: &[u64]) -> Vec<u16> {
    let mut source = WideVa::owned(c, args);
    let out = format_wide(format, &mut source);
    match source.error.or(out.fault.map(fault_message)) {
        None => out.units,
        Some(msg) => {
            halt(c, msg);
            Vec::new()
        }
    }
}

/// [`ustr_sprintf_checked`] for `UStr_SprintfAsciiFmt`'s `char*` format (read up to its first
/// NUL; 0x400 bytes or more is the old buffer overflow, an [`OwnedFault::Args`]).
pub fn ustr_sprintf_ascii_checked(format: &[u8], args: &[WArg]) -> Result<Vec<u16>, OwnedFault> {
    let end = format.iter().position(|&b| b == 0).unwrap_or(format.len());
    if end >= ASCII_BUFFER_UNITS {
        return Err(OwnedFault::Args(ASCII_FORMAT_MSG));
    }
    ustr_sprintf_checked(&widen(&format[..end]), args)
}

/// `UStr_SprintfAsciiFmt(_2)` into an owned value: the old byte-to-unit copy of `format`, then
/// the engine. Panics on a fault, as [`ustr_sprintf_units`].
pub fn ustr_sprintf_ascii_units(format: &[u8], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_ascii_checked(format, args) {
        Ok(units) => units,
        Err(OwnedFault::Engine(f)) => panic!("{}", fault_message(f)),
        Err(OwnedFault::Args(e)) => panic!("{e}"),
    }
}

// --- The oracle. -------------------------------------------------------------------------------

/// The engine and the entries against the generated twins (`f_003dc450`, `f_003dc9f8`,
/// `f_002c26d0`, `f_002c2718`, `f_002c27c0`), which run the whole old chain as real code
/// (`UStr_FromAscii`, `UStr_FormatNumberField`, `UStr_FormatFloat`, `fcvt`, `fcvtbuf`, `_dtoa_r`,
/// the soft-float helpers). Both machines are built from the same fixture.
///
/// Compared per case: the units through the NUL, `v0` (the pointer past the NUL, 32 bits and its
/// sign extension), and all guest RAM except these skip ranges (`skips`), each the old `%f`
/// path's leftovers that nothing reads:
///
/// - the stack window below `sp` (frames, the old save area, the `va_list` block, the stack
///   scratch of the number field);
/// - `ARENA`: the blocks the fake `_calloc_r` hands `_dtoa_r`'s `Balloc` (bigints, the freelist
///   bucket heads, the `_p5s` chain) and its control words (`CALLOC`); the real `_calloc_r` needs
///   the newlib heap, the fake is the same one `dtoa.rs`'s tests use in spirit (gated on its own
///   magic word, chained with the others in the override slot);
/// - `CVTBUF`: `fcvtbuf`'s digits in the reent's `_cvtbuf` (its size `_cvtlen` is preset so no
///   `_realloc_r` runs, and its words stay compared);
/// - reent `+0x40..+0x50`: `_result`, `_result_k`, `_p5s` and `_freelist`, which `_dtoa_r`
///   fills and recycles through `Balloc`/`Bfree`.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, Rng, elf_image, fakes, ram_diff_skipping};
    use ssx3_ee_rt::cpu::sx;

    const SALT: u64 = 0x6e36_0000;
    /// `_impure_ptr` and the reent words the `%f` path reads.
    const IMPURE_PTR: u32 = 0x0045_4944;
    const REENT_RESULT: u32 = 0x40;
    const REENT_FREELIST_END: u32 = 0x50;
    const REENT_CVTLEN: u32 = 0x50;
    const REENT_CVTBUF: u32 = 0x54;
    const CVTBUF_LEN: u32 = 0x1000;

    /// This module's fixture range.
    const FIX: u32 = DATA + 0x30_0000;
    const CALLOC: u32 = FIX + 0x800;
    const CALLOC_MAGIC: u32 = 0x6d70_7236;
    const FATAL_FLAG: u32 = FIX + 0x810;
    const REENT: u32 = FIX + 0x1000;
    const CVTBUF: u32 = FIX + 0x2000;
    const FORMAT: u32 = FIX + 0x4000;
    const COUNTS: u32 = FIX + 0x5000;
    const COUNTS_LEN: u32 = 0x100;
    const STRS: u32 = FIX + 0x6000;
    const STR_STRIDE: u32 = 0x400;
    const DEST: u32 = FIX + 0x10000;
    /// Bytes of destination plus guard (0xcccc units).
    const DEST_LEN: u32 = 0x4000;
    /// Outputs longer than this many units are not compared (counted).
    const MAX_UNITS_COMPARED: usize = 0x800;
    const ARENA: u32 = FIX + 0x20008;
    const ARENA_LEN: u32 = 0x1_f000;
    /// Slots after the case's own (zero, so both sides read the same past the end).
    const SPARE_SLOTS: usize = 16;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Kind {
        Vsprintf,
        Sprintf,
        Sprintf2,
        Ascii,
        Ascii2,
    }

    const KINDS: [Kind; 5] = [
        Kind::Vsprintf,
        Kind::Sprintf,
        Kind::Sprintf2,
        Kind::Ascii,
        Kind::Ascii2,
    ];

    impl Kind {
        fn ascii(self) -> bool {
            matches!(self, Kind::Ascii | Kind::Ascii2)
        }

        fn twin(self) -> (u32, GuestFn) {
            match self {
                Kind::Vsprintf => (0x003d_c450, ssx3_ee::s14::f_003dc450__generated as GuestFn),
                Kind::Sprintf => (0x003d_c9f8, ssx3_ee::s14::f_003dc9f8__generated as GuestFn),
                Kind::Sprintf2 => (0x002c_26d0, ssx3_ee::s08::f_002c26d0__generated as GuestFn),
                Kind::Ascii => (0x002c_2718, ssx3_ee::s08::f_002c2718__generated as GuestFn),
                Kind::Ascii2 => (0x002c_27c0, ssx3_ee::s08::f_002c27c0__generated as GuestFn),
            }
        }
    }

    /// One argument slot of a case.
    #[derive(Clone, Debug)]
    enum Slot {
        Int(u64),
        Dbl(u64),
        /// A `%s` string at the next `STRS` stride (`None`: a null pointer).
        Wide(Option<Vec<u16>>),
        /// A `%S` string (bytes).
        Byte(Option<Vec<u8>>),
        /// A `%n` target at the next `COUNTS` stride.
        Cnt,
    }

    #[derive(Clone, Debug)]
    struct Case {
        kind: Kind,
        /// The format units; for the ASCII kinds every unit is below 0x100 and is stored as a
        /// byte.
        format: Vec<u16>,
        slots: Vec<Slot>,
    }

    impl Case {
        fn new(kind: Kind, format: &str, slots: Vec<Slot>) -> Case {
            Case {
                kind,
                format: format.encode_utf16().collect(),
                slots,
            }
        }

        fn units(kind: Kind, format: Vec<u16>, slots: Vec<Slot>) -> Case {
            Case {
                kind,
                format,
                slots,
            }
        }

        fn on(&self, kind: Kind) -> Case {
            Case {
                kind,
                ..self.clone()
            }
        }

        /// The engine's format: the units, or the widened bytes of the ASCII kinds.
        fn engine_format(&self) -> Vec<u16> {
            if self.kind.ascii() {
                widen(&self.format.iter().map(|&u| u as u8).collect::<Vec<_>>())
            } else {
                self.format.clone()
            }
        }

        /// The slot words, with the guest pointers of the strings and `%n` targets.
        fn words(&self) -> Vec<u64> {
            let (mut strs, mut cnts) = (0u32, 0u32);
            self.slots
                .iter()
                .map(|s| match s {
                    Slot::Int(v) | Slot::Dbl(v) => *v,
                    Slot::Wide(None) | Slot::Byte(None) => 0,
                    Slot::Wide(Some(_)) | Slot::Byte(Some(_)) => {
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

        /// The owned arguments (no `%n`), borrowing the case.
        fn wargs(&self) -> Vec<WArg<'_>> {
            self.slots
                .iter()
                .map(|s| match s {
                    Slot::Int(v) => WArg::Int(*v as u32),
                    Slot::Dbl(v) => WArg::Double(f64::from_bits(*v)),
                    Slot::Wide(s) => WArg::Wide(s.as_deref()),
                    Slot::Byte(s) => WArg::Ascii(s.as_deref()),
                    Slot::Cnt => unreachable!("an owned call has no %n"),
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
    fn w(v: &str) -> Slot {
        Slot::Wide(Some(v.encode_utf16().collect()))
    }
    fn b(v: &[u8]) -> Slot {
        Slot::Byte(Some(v.to_vec()))
    }

    /// Where the `va_list` of `Kind::Vsprintf` lives: inside the stack window (skipped).
    fn ap_block() -> u32 {
        difftest::SP - 0x3800
    }

    fn record_fatal(c: &mut Cpu, _pc: u32, _msg: &str) {
        c.bus.write32(FATAL_FLAG, 1);
    }

    /// A `_calloc_r` that serves zeroed blocks from `ARENA` (addresses 8 mod 16, so a `memcpy`
    /// from a bigint's `sign` on is aligned), gated on `CALLOC_MAGIC`.
    fn fake_calloc_r(c: &mut Cpu) {
        if c.bus.read32(CALLOC) != CALLOC_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_calloc_r),
                ssx3_ee::s15::f_004224a0__generated,
            );
        }
        let size = (c.g[A1][0] as u32).wrapping_mul(c.g[A2][0] as u32);
        let block = c.bus.read32(CALLOC + 4);
        assert!(block + size < ARENA + ARENA_LEN, "fixture arena exhausted");
        for k in 0..size {
            c.bus.write8(block + k, 0);
        }
        c.bus
            .write32(CALLOC + 4, ((block + size + 0x1f) & !0xf) | 8);
        c.g[V0][0] = block as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn put16(c: &mut Cpu, at: u32, units: &[u16]) {
        for (k, &u) in units.iter().enumerate() {
            c.bus.write16(at + 2 * k as u32, u);
        }
        c.bus.write16(at + 2 * units.len() as u32, 0);
    }

    fn put8(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (k, &v) in bytes.iter().enumerate() {
            c.bus.write8(at + k as u32, v);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    /// A machine for `case`: the game image, a reent with a preset conversion buffer, the
    /// format, strings, `%n` targets, the destination, the fake `_calloc_r`, the `va_list`
    /// block and the stack arguments of the old call (slots past the sixth, from `sp`).
    fn world(case: &Case, seed: u32) -> Box<Cpu> {
        let mut c = difftest::fresh();
        fakes::machine(&mut c, seed, SALT, 0);
        elf_image(&mut c);
        c.hooks.fatal = record_fatal;
        for k in 0..0x100 {
            c.bus.write32(REENT + 4 * k, 0);
        }
        c.bus.write32(IMPURE_PTR, REENT);
        c.bus.write32(REENT + REENT_CVTLEN, CVTBUF_LEN);
        c.bus.write32(REENT + REENT_CVTBUF, CVTBUF);
        for k in 0..CVTBUF_LEN {
            c.bus.write8(CVTBUF + k, 0xbb);
        }
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004224A0),
            fake_calloc_r,
            fakes::prev_cell(fake_calloc_r),
        );
        c.bus.write32(CALLOC, CALLOC_MAGIC);
        c.bus.write32(CALLOC + 4, ARENA);
        c.bus.write32(FATAL_FLAG, 0);
        if case.kind.ascii() {
            let bytes: Vec<u8> = case.format.iter().map(|&u| u as u8).collect();
            put8(&mut c, FORMAT, &bytes);
        } else {
            put16(&mut c, FORMAT, &case.format);
        }
        for k in 0..DEST_LEN / 2 {
            c.bus.write16(DEST + 2 * k, 0xcccc);
        }
        for k in 0..COUNTS_LEN {
            c.bus.write8(COUNTS + k, 0x5a);
        }
        let mut strs = 0;
        for slot in &case.slots {
            let at = STRS + STR_STRIDE * strs;
            match slot {
                Slot::Wide(Some(s)) => {
                    put16(&mut c, at, &s[..s.len().min(0xf0)]);
                    strs += 1;
                }
                Slot::Byte(Some(s)) => {
                    put8(&mut c, at, &s[..s.len().min(0xf0)]);
                    strs += 1;
                }
                _ => {}
            }
        }
        let mut words = case.words();
        words.extend(std::iter::repeat(0).take(SPARE_SLOTS));
        for (k, wd) in words.iter().enumerate() {
            c.bus.write64(ap_block() + 8 * k as u32, *wd);
            if k >= 6 {
                c.bus.write64(difftest::SP + 8 * (k as u32 - 6), *wd);
            }
        }
        c
    }

    /// The six register slots and `ap` the new entries take for `case`.
    fn new_slots(case: &Case) -> (Vec<u64>, u32) {
        match case.kind {
            Kind::Vsprintf => (Vec::new(), ap_block()),
            _ => {
                let words = case.words();
                let regs = (0..6).map(|k| words.get(k).copied().unwrap_or(0)).collect();
                (regs, difftest::SP)
            }
        }
    }

    thread_local! {
        /// Set while the generated twin runs: its own number-field helpers run as it called them.
        static OLD_CHAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// `UStr_FormatNumberField` (0x3dc148) and `UStr_FormatFloat` (0x3dc068) for the old
    /// `UStr_vsprintf`: only it called them, and their installed ports halt (the typed entries
    /// format with the engine). While the twin runs they are its own helpers again; otherwise the
    /// slot's port.
    macro_rules! old_helpers {
        ($(($fake:ident, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if !OLD_CHAIN.with(|g| g.get()) {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    $generated(c)
                }
            )*
            fn hook_old_helpers() {
                $(
                    fakes::hook(std::ptr::addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
                )*
            }
        };
    }

    old_helpers! {
        (old_number_field, ssx3_ee::s14::OVERRIDE_003DC148, ssx3_ee::s14::f_003dc148__generated),
        (old_format_float, ssx3_ee::s14::OVERRIDE_003DC068, ssx3_ee::s14::f_003dc068__generated),
    }

    /// The generated twin, as the trampoline runs it. Returns `v0`.
    fn run_old(c: &mut Cpu, case: &Case) -> u64 {
        hook_old_helpers();
        OLD_CHAIN.with(|g| g.set(true));
        let v0 = run_old_chain(c, case);
        OLD_CHAIN.with(|g| g.set(false));
        v0
    }

    /// The digit strings the old `UStr_vsprintf` widens into its frame (`UStr_FromAscii`) before
    /// it reads the format (`ssx3_printf::wide`'s `LOWER` / `UPPER`). On the synthetic image's hash
    /// words the copy runs on past its 0x30-byte slot and over the saved destination pointer.
    /// Only the old side reads them: the typed machine gets them after its run, so the RAM
    /// comparison sees the same image words and the typed outcome is unchanged.
    fn digit_strings(c: &mut Cpu) {
        difftest::put_c_str(c, 0x0049_5bc0, "0123456789abcdef");
        difftest::put_c_str(c, 0x0049_5bd8, "0123456789ABCDEF");
    }

    fn run_old_chain(c: &mut Cpu, case: &Case) -> u64 {
        digit_strings(c);
        let (entry, twin) = case.kind.twin();
        let words = case.words();
        c.g[A0][0] = DEST as u64;
        c.g[A1][0] = FORMAT as u64;
        if case.kind == Kind::Vsprintf {
            c.g[A2][0] = ap_block() as u64;
        } else {
            for (k, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[reg][0] = words.get(k).copied().unwrap_or(0);
            }
        }
        c.g[RA][0] = difftest::RA as u64;
        c.pc = entry;
        difftest::events::drive(c, twin);
        c.g[V0][0]
    }

    /// The new entry. Returns `v0`.
    fn run_new(c: &mut Cpu, case: &Case) -> u32 {
        let (regs, ap) = new_slots(case);
        match case.kind {
            Kind::Vsprintf => ustr_vsprintf_entry(c, DEST, FORMAT, ap),
            Kind::Sprintf | Kind::Sprintf2 => ustr_sprintf_entry(c, DEST, FORMAT, &regs, ap),
            Kind::Ascii | Kind::Ascii2 => ustr_sprintf_ascii_entry(c, DEST, FORMAT, &regs, ap),
        }
    }

    /// The engine's fault for `case` on machine `c`, the way the entry reads it.
    fn engine_fault(c: &mut Cpu, case: &Case) -> Option<WideFault> {
        let (regs, ap) = new_slots(case);
        let mut va = WideVa::new(c, &regs, ap);
        format_wide(&case.engine_format(), &mut va).fault
    }

    /// The units an entry wrote before its terminating NUL, by the end address it returned
    /// (`%c`/`%C` of 0 writes a NUL unit inside the text).
    fn written(c: &mut Cpu, at: u32, v0: u64) -> Vec<u16> {
        let n = (v0 as u32).wrapping_sub(at) / 2;
        assert!(n >= 1 && n <= DEST_LEN / 2, "end address {v0:#x}");
        (0..n - 1).map(|k| c.bus.read16(at + 2 * k)).collect()
    }

    fn describe(case: &Case, seed: u32) -> String {
        format!(
            "seed {seed}: {:?} format {:x?}\nslots {:x?}",
            case.kind, case.format, case.slots
        )
    }

    fn skips() -> [std::ops::Range<u32>; 5] {
        [
            difftest::SP - 0x4000..difftest::SP,
            ARENA - 8..ARENA + ARENA_LEN,
            CALLOC..CALLOC + 0x10,
            CVTBUF..CVTBUF + CVTBUF_LEN,
            REENT + REENT_RESULT..REENT + REENT_FREELIST_END,
        ]
    }

    static FAULTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static LARGE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// One case against the twin. A case the engine flags (or an ASCII format of 0x400 bytes or
    /// more) must halt the entry and is not compared with the twin; the others must match it,
    /// `"old vs new"` in the failure message.
    fn check(case: &Case, seed: u32) {
        let mut b = world(case, seed);
        let overlong = case.kind.ascii() && case.format.len() >= ASCII_BUFFER_UNITS;
        let fault = if overlong {
            None
        } else {
            engine_fault(&mut b, case)
        };
        let new_v0 = run_new(&mut b, case);
        let halted = b.bus.read32(FATAL_FLAG) != 0;
        assert_eq!(
            halted,
            overlong || fault.is_some(),
            "{}\nhalt vs engine fault {fault:?}",
            describe(case, seed)
        );
        let new_units = if halted {
            FAULTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            None
        } else {
            let units = written(&mut b, DEST, sx(new_v0));
            if units.len() > MAX_UNITS_COMPARED {
                LARGE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                None
            } else {
                Some(units)
            }
        };
        if difftest::vectors::replay() {
            // The typed side alone (no oracle): the RAM it leaves, its `v0` and whether it
            // halted, against the recorded outcome.
            let mut digest = difftest::vectors::Digest::default();
            digest.ram(&b, &skips());
            digest.u64(new_v0 as u64);
            digest.u64(halted as u64);
            difftest::vectors::check_outcome(seed, &digest);
            return;
        }
        let Some(new_units) = new_units else {
            return;
        };
        let mut a = world(case, seed);
        let v0 = run_old(&mut a, case);
        let old_units = written(&mut a, DEST, v0);
        assert!(
            old_units == new_units,
            "{}\nunits: {old_units:x?} vs {new_units:x?}",
            describe(case, seed)
        );
        assert!(
            v0 == sx(new_v0) && a.bus.read16(DEST + 2 * old_units.len() as u32) == 0,
            "{}\nv0: {v0:#x} vs {:#x}",
            describe(case, seed),
            new_v0
        );
        digit_strings(&mut b);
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

    /// 0, ±1, the 32-bit edges, small values and random bits (upper halves random a third of
    /// the time: the engine reads the low 32 bits).
    fn int_value(r: &mut Rng) -> u64 {
        let v = match r.next_u32() % 10 {
            0 => 0,
            1 => 1,
            2 => u32::MAX,
            3 => 0x8000_0000,
            4 => 0x7fff_ffff,
            5 => pick(r, &[0xffff, 0x8000, 0x10000, 0x1_0000]),
            6 => r.next_u32() % 100,
            7 => (-((r.next_u32() % 100) as i32)) as u32,
            _ => r.next_u32(),
        };
        if r.next_u32() % 3 == 0 {
            (r.next_u32() as u64) << 32 | v as u64
        } else {
            v as i32 as i64 as u64
        }
    }

    /// A `*` width or precision, both signs, mostly within the field buffer.
    fn star_value(r: &mut Rng) -> u64 {
        let v = match r.next_u32() % 10 {
            0 => 0i32,
            1 => -1,
            2 => 1,
            3 => (r.next_u32() % 301) as i32 - 150,
            _ => (r.next_u32() % 41) as i32 - 10,
        };
        v as i64 as u64
    }

    /// A double of every class the formats handle. Values whose `%f` text cannot fit the field
    /// buffer (huge, infinity, NaN) are rare: the engine flags them.
    fn double_value(r: &mut Rng) -> f64 {
        let sign = if r.next_u32() & 1 == 0 { 1.0 } else { -1.0 };
        let v = match r.next_u32() % 14 {
            0 => 0.0,
            1 => f64::from_bits(rand64(r) & 0x000f_ffff_ffff_ffff),
            2 => f64::MIN_POSITIVE,
            3 => 10f64.powi((r.next_u32() % 29) as i32 - 8),
            4 => (r.next_u32() % 2000) as f64 + 0.5,
            5 => (r.next_u32() % 2000) as f64 / pick(r, &[2.0, 4.0, 8.0, 16.0, 1000.0]),
            6 => pick(
                r,
                &[
                    0.1,
                    1.0 / 3.0,
                    2.0 / 3.0,
                    0.3,
                    2.675,
                    1e22,
                    1e23,
                    0.05,
                    0.95,
                    9.5,
                ],
            ),
            7 => (r.next_u32() % 100) as f64,
            8 => (r.next_u32() as f64 / 7.0) * 10f64.powi((r.next_u32() % 20) as i32 - 10),
            9 => pick(r, &[f64::INFINITY, f64::NAN, 1e300, f64::MAX]),
            10 => (r.next_u32() % 100_000) as f64 / 8.0,
            11 => (r.next_u32() % 1000) as f64 / 1000.0,
            12 => r.next_u32() as f64,
            _ => f64::from_bits(rand64(r)),
        };
        sign * v
    }

    fn wide_value(r: &mut Rng) -> Slot {
        let len = match r.next_u32() % 8 {
            0 => return Slot::Wide(None),
            1 => 0,
            2 | 3 => (r.next_u32() % 6) as usize,
            4 => 0x90,
            _ => (r.next_u32() % 24) as usize,
        };
        Slot::Wide(Some(
            (0..len)
                .map(|_| match r.next_u32() % 10 {
                    0 => 0x100 + (r.next_u32() % 0xff00) as u16,
                    1 => b'%' as u16,
                    _ => 0x20 + (r.next_u32() % 0x5f) as u16,
                })
                .collect(),
        ))
    }

    fn byte_value(r: &mut Rng) -> Slot {
        let len = match r.next_u32() % 8 {
            0 => return Slot::Byte(None),
            1 => 0,
            2 | 3 => (r.next_u32() % 6) as usize,
            4 => 0x90,
            _ => (r.next_u32() % 24) as usize,
        };
        Slot::Byte(Some(
            (0..len)
                .map(|_| match r.next_u32() % 10 {
                    0 => 0x80 + (r.next_u32() % 0x80) as u8,
                    1 => b'%',
                    _ => 0x20 + (r.next_u32() % 0x5f) as u8,
                })
                .collect(),
        ))
    }

    /// A literal run: ASCII, and (for the wide kinds) units above 0xff; never `%` or NUL. The
    /// ASCII kinds also get bytes of 0x80 and up (the signed widening).
    fn literal(r: &mut Rng, ascii: bool, out: &mut Vec<u16>) {
        for _ in 0..r.next_u32() % 5 {
            let u = match r.next_u32() % 8 {
                0 if ascii => 0x80 + (r.next_u32() % 0x80) as u16,
                0 => pick(r, &[0x263a, 0xff21, 0x2028, 0xfffe, 0x100]),
                _ => 0x20 + (r.next_u32() % 0x5f) as u16,
            };
            out.push(if u == 0x25 { 0x23 } else { u });
        }
    }

    /// Append one conversion (flags, width, precision, conversion unit) and its slots.
    fn conversion(r: &mut Rng, fmt: &mut Vec<u16>, slots: &mut Vec<Slot>) {
        fmt.push(b'%' as u16);
        for _ in 0..r.next_u32() % 4 {
            fmt.push(pick(r, b" #+-0") as u16);
        }
        match r.next_u32() % 4 {
            1 => {
                let width = if r.next_u32() % 12 == 0 {
                    100 + r.next_u32() % 40
                } else {
                    1 + r.next_u32() % 30
                };
                fmt.extend(width.to_string().encode_utf16());
            }
            2 => {
                fmt.push(b'*' as u16);
                slots.push(Slot::Int(star_value(r)));
            }
            _ => {}
        }
        let kind = r.next_u32() % 22;
        let float = matches!(kind, 14..=18);
        match r.next_u32() % 5 {
            1 => fmt.push(b'.' as u16),
            2 => {
                fmt.push(b'.' as u16);
                let p = if float {
                    pick(r, &[0u32, 1, 2, 3, 6, 10, 15, 16, 17, 18, 20, 30, 40, 100])
                } else {
                    r.next_u32() % 21
                };
                // A leading zero is the `.0` quirk the old loop does not take as a precision:
                // the `0` is the conversion (the default arm) and consumes no slot.
                fmt.extend(p.to_string().encode_utf16());
                if p == 0 {
                    return;
                }
            }
            3 => {
                fmt.extend([b'.' as u16, b'*' as u16]);
                slots.push(Slot::Int(star_value(r)));
            }
            _ => {}
        }
        match kind {
            0..=3 => {
                fmt.push(pick(r, b"di") as u16);
                slots.push(Slot::Int(int_value(r)));
            }
            4..=5 => {
                fmt.push(pick(r, b"ou") as u16);
                slots.push(Slot::Int(int_value(r)));
            }
            6..=7 => {
                fmt.push(pick(r, b"xX") as u16);
                slots.push(Slot::Int(int_value(r)));
            }
            8 => {
                fmt.push(pick(r, b"cC") as u16);
                slots.push(Slot::Int(int_value(r)));
            }
            9..=10 => {
                fmt.push(b's' as u16);
                slots.push(wide_value(r));
            }
            11 => {
                fmt.push(b'S' as u16);
                slots.push(byte_value(r));
            }
            12 => {
                fmt.push(pick(r, b"pP") as u16);
                slots.push(Slot::Int(int_value(r)));
            }
            13 => {
                fmt.push(b'n' as u16);
                slots.push(Slot::Cnt);
            }
            14..=18 => {
                fmt.push(b"eEfgG"[(kind - 14) as usize] as u16);
                slots.push(Slot::Dbl(double_value(r).to_bits()));
            }
            19 => fmt.push(b'%' as u16),
            _ => fmt.push(pick(r, b"qzhDAtkyw") as u16),
        }
    }

    fn random_case(r: &mut Rng, kind: Kind) -> Case {
        let ascii = kind.ascii();
        let mut fmt = Vec::new();
        let mut slots = Vec::new();
        for _ in 0..1 + r.next_u32() % 4 {
            literal(r, ascii, &mut fmt);
            conversion(r, &mut fmt, &mut slots);
        }
        literal(r, ascii, &mut fmt);
        if r.next_u32() % 25 == 0 {
            // A format that ends inside a conversion.
            fmt.push(b'%' as u16);
            for _ in 0..r.next_u32() % 3 {
                fmt.push(pick(r, b"-+ #0.*5") as u16);
            }
        }
        Case::units(kind, fmt, slots)
    }

    /// Random formats and arguments (thousands, fewer under `SSX3_DIFF_SEEDS`) through every
    /// entry.
    #[test]
    fn random_formats_match_the_twins() {
        let n = difftest::seed_count(5_000);
        let mut r = Rng(0x6e36_7770_7269_6e74);
        let (mut floats, mut counts, mut strings) = (0, 0, 0);
        let large_before = LARGE.load(std::sync::atomic::Ordering::Relaxed);
        for seed in 0..n {
            let case = random_case(&mut r, KINDS[seed as usize % KINDS.len()]);
            for slot in &case.slots {
                match slot {
                    Slot::Dbl(_) => floats += 1,
                    Slot::Cnt => counts += 1,
                    Slot::Wide(_) | Slot::Byte(_) => strings += 1,
                    Slot::Int(_) => {}
                }
            }
            check(&case, seed);
        }
        let large = LARGE.load(std::sync::atomic::Ordering::Relaxed) - large_before;
        assert!(
            large * 20 <= n as usize,
            "{large} of {n} cases had outputs too large to compare"
        );
        if n >= 1_000 {
            assert!(
                floats > n / 8 && counts > n / 40 && strings > n / 8,
                "fixtures too narrow: {floats} floats, {counts} %n, {strings} strings in {n} cases"
            );
        }
    }

    /// Every conversion, the flags, null and long strings, `%f` ties and values below one,
    /// negative zero, large values that still fit, `%e`/`%g` truncation (they format
    /// `FormatInt(fixdfsi(v))`), `%n` and the unknown conversions, on all five entries.
    #[test]
    fn edge_table_matches_the_twins() {
        let ints = [
            0u64,
            1,
            u64::MAX,
            0x8000_0000,
            0x7fff_ffff,
            0xffff_ffff,
            0x1_0000_0000,
            0x1234_5678,
            0xdead_beef_0000_0007,
        ];
        let doubles = [
            0.0,
            -0.0,
            0.5,
            -0.5,
            1.5,
            2.5,
            0.05,
            0.15,
            0.25,
            0.125,
            0.375,
            0.95,
            0.995,
            9.5,
            9.995,
            99.5,
            0.1,
            0.3,
            2.675,
            1.005,
            123.456,
            -123.456,
            1e-5,
            1.0 / 3.0,
            2.0 / 3.0,
            0.000123456,
            1.0,
            -1.0,
            0.999999,
            0.9999995,
            0.9999999,
            12345678.9,
            1e15,
            1e22,
            4294967295.5,
            2147483647.9,
            2147483648.0,
            -2147483649.5,
            1e30,
            1e-30,
            f64::MIN_POSITIVE,
            5e-324,
        ];
        let mut cases: Vec<Case> = Vec::new();
        for conv in ["d", "i", "u", "o", "x", "X", "p", "P", "c", "C"] {
            for flags in ["", "+", " ", "-", "0", "#", "-0"] {
                for spec in ["", "7", ".3", "9.4", ".0", ".", "*", ".*"] {
                    for &v in &ints[..6] {
                        let mut slots = Vec::new();
                        if spec == "*" {
                            slots.push(i(9));
                        }
                        if spec == ".*" {
                            slots.push(i(4));
                        }
                        slots.push(i(v));
                        let fmt = format!("<%{flags}{spec}{conv}>");
                        cases.push(Case::new(Kind::Vsprintf, &fmt, slots));
                    }
                }
            }
        }
        for flags in ["", "+", " ", "-", "0", "#"] {
            for spec in [
                "", "10", ".0", ".1", ".2", "8.3", ".6", ".15", ".20", ".40", ".100",
            ] {
                for &v in &doubles {
                    let fmt = format!("[%{flags}{spec}f]");
                    cases.push(Case::new(Kind::Vsprintf, &fmt, vec![d(v)]));
                }
            }
        }
        // `%e %E %g %G` format the truncated integer (the old number field has no float path
        // for them).
        for conv in ["e", "E", "g", "G"] {
            for flags in ["", "+"] {
                for spec in ["", ".0", "8.3"] {
                    for &v in &doubles[..12] {
                        let fmt = format!("[%{flags}{spec}{conv}]");
                        cases.push(Case::new(Kind::Vsprintf, &fmt, vec![d(v)]));
                    }
                }
            }
        }
        let long_w: Vec<u16> = (0..0x90).map(|k| 0x30 + (k % 10) as u16).collect();
        let long_b: Vec<u8> = (0..0x90).map(|k| 0x30 + (k % 10) as u8).collect();
        cases.extend([
            Case::new(
                Kind::Vsprintf,
                "%s|%S|%s|%S",
                vec![Slot::Wide(None), Slot::Byte(None), w(""), b(b"")],
            ),
            Case::new(
                Kind::Vsprintf,
                "%s %S",
                vec![w("wide \u{263a}\u{ff21}"), b(b"ascii \x80\xff\x7f")],
            ),
            Case::new(
                Kind::Vsprintf,
                "%s%S",
                vec![Slot::Wide(Some(long_w)), Slot::Byte(Some(long_b))],
            ),
            Case::new(Kind::Vsprintf, "ab%ncd%ne", vec![Slot::Cnt, Slot::Cnt]),
            Case::new(Kind::Vsprintf, "%5sx%-5Sx", vec![w("ab"), b(b"cd")]),
            Case::new(Kind::Vsprintf, "%%|%q|%z|%k|%-5%|%5q", vec![]),
            Case::new(
                Kind::Vsprintf,
                "%c%C%c",
                vec![i(0x1234_5678), i(0x1e1), i(0)],
            ),
            Case::new(Kind::Vsprintf, "", vec![]),
            Case::new(Kind::Vsprintf, "plain text", vec![]),
            Case::new(Kind::Vsprintf, "%d%d%d%d%d%d%d%d", (1..9).map(i).collect()),
            Case::new(
                Kind::Vsprintf,
                "%d %f %d %f %s %d",
                vec![i(1), d(2.5), i(3), d(4.25), w("seven"), i(8)],
            ),
            Case::units(
                Kind::Vsprintf,
                vec![0x25, 0x64, 0x263a, 0xff21],
                vec![i(42)],
            ),
        ]);
        let mut n = 0u32;
        for case in &cases {
            // The table is large: each case runs on one entry in turn, every seventh on all five.
            let kinds: &[Kind] = if n % 7 != 0 {
                &KINDS[n as usize % 5..n as usize % 5 + 1]
            } else {
                &KINDS
            };
            for &k in kinds {
                check(&case.on(k), n);
            }
            n += 1;
        }
    }

    /// Faults: the flag is set (and the entry halts), not compared with the twin.
    #[test]
    fn faults_are_flagged() {
        let none: Vec<Slot> = Vec::new();
        let table: Vec<(Case, WideFault)> = vec![
            (
                Case::new(Kind::Vsprintf, "abc%", none.clone()),
                WideFault::FormatOverrun,
            ),
            (
                Case::new(Kind::Vsprintf, "%-+", none.clone()),
                WideFault::FormatOverrun,
            ),
            (
                Case::new(Kind::Vsprintf, "%12.", none.clone()),
                WideFault::FormatOverrun,
            ),
            (
                Case::new(Kind::Vsprintf, "%200d", vec![i(1)]),
                WideFault::FieldOverflow,
            ),
            (
                Case::new(Kind::Vsprintf, "%.300f", vec![d(1.5)]),
                WideFault::FieldOverflow,
            ),
            (
                Case::new(Kind::Vsprintf, "%f", vec![d(1e300)]),
                WideFault::FieldOverflow,
            ),
            (
                Case::new(Kind::Vsprintf, "%f", vec![d(f64::INFINITY)]),
                WideFault::FieldOverflow,
            ),
            (
                Case::new(Kind::Vsprintf, "%f", vec![d(f64::NAN)]),
                WideFault::FieldOverflow,
            ),
            (
                Case::new(Kind::Sprintf, "%130x", vec![i(1)]),
                WideFault::FieldOverflow,
            ),
            (
                Case::new(Kind::Sprintf2, "x%", none.clone()),
                WideFault::FormatOverrun,
            ),
            (
                Case::new(Kind::Ascii, "%", none.clone()),
                WideFault::FormatOverrun,
            ),
            (
                Case::new(Kind::Ascii2, "%200d", vec![i(1)]),
                WideFault::FieldOverflow,
            ),
        ];
        for (k, (case, want)) in table.iter().enumerate() {
            let mut c = world(case, k as u32);
            assert_eq!(
                engine_fault(&mut c, case),
                Some(*want),
                "{}",
                describe(case, 0)
            );
            run_new(&mut c, case);
            assert_ne!(c.bus.read32(FATAL_FLAG), 0, "{}", describe(case, 0));
            // Nothing is written on a fault.
            assert_eq!(c.bus.read16(DEST), 0xcccc, "{}", describe(case, 0));
        }
    }

    /// An ASCII format of 0x400 bytes overflows the old buffer (halt); 0x3ff bytes still
    /// matches the twin; a null format halts.
    #[test]
    fn ascii_format_limit() {
        let ok = Case::units(Kind::Ascii, vec![b'a' as u16; 0x3ff], vec![]);
        check(&ok, 1);
        check(&ok.on(Kind::Ascii2), 2);
        let mixed = {
            let mut f = vec![b'x' as u16; 0x3f0];
            f.extend("%d".encode_utf16());
            Case::units(Kind::Ascii2, f, vec![i(7)])
        };
        check(&mixed, 3);
        let over = Case::units(Kind::Ascii, vec![b'a' as u16; 0x400], vec![]);
        check(&over, 4);
        check(&over.on(Kind::Ascii2), 5);
        let mut c = world(&ok, 6);
        ustr_sprintf_ascii_entry(&mut c, DEST, 0, &[], difftest::SP);
        assert_ne!(c.bus.read32(FATAL_FLAG), 0);
    }

    /// [`ustr_sprintf_guest_args`] picks the string kind by the format, and reads only the slots it
    /// was given: with pointers at address 0, where a slot too many would be looked up, one
    /// conversion too many, a `*` without a slot and a `%n` (with and without a slot) halt with the
    /// argument fault, store nothing and give an empty text.
    #[test]
    fn guest_args_read_only_their_slots() {
        const BYTES: u32 = STRS;
        const UNITS: u32 = STRS + STR_STRIDE;
        const COUNT: u32 = DEST;
        const UNTOUCHED: u32 = 0x5a5a_5a5a;
        let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let run = |format: &str, args: &[u64]| {
            let mut c = world(&Case::new(Kind::Vsprintf, "", vec![]), 1);
            c.hooks.fatal = |c, _, msg| {
                c.bus
                    .write32(FATAL_FLAG, if msg == TOO_FEW_ARGS_MSG { 1 } else { 2 });
            };
            put8(&mut c, BYTES, b"$12,345");
            put16(&mut c, UNITS, &units("Name"));
            c.bus.write32(COUNT, UNTOUCHED);
            for slot in 0..4 {
                c.bus.write64(8 * slot, u64::from(COUNT));
            }
            c.bus.write32(FATAL_FLAG, 0);
            let text = ustr_sprintf_guest_args(&mut c, &units(format), args);
            assert_eq!(c.bus.read32(COUNT), UNTOUCHED, "{format}: stored");
            (text, c.bus.read32(FATAL_FLAG))
        };
        let (bytes, wide) = (u64::from(BYTES), u64::from(UNITS));
        assert_eq!(run("a %S", &[bytes]), (units("a $12,345"), 0));
        assert_eq!(run("[%s]", &[wide]), (units("[Name]"), 0));
        assert_eq!(run("%s %S", &[wide, bytes]), (units("Name $12,345"), 0));
        assert_eq!(run("%S", &[0]), (units("(null)"), 0));
        assert_eq!(run("none", &[bytes]), (units("none"), 0));
        for (format, args) in [
            ("%S%S", &[bytes][..]),
            ("%s%s", &[wide]),
            ("%S %d", &[bytes]),
            ("%*S", &[bytes]),
            ("%.*S", &[bytes]),
            ("%S%n", &[bytes]),
            ("%S", &[]),
        ] {
            assert_eq!(run(format, args), (vec![], 1), "{format}");
        }
        assert_eq!(run("%S%n", &[bytes, u64::from(COUNT)]), (vec![], 2));
    }

    /// The owned API against the entries, on random cases without `%n`.
    #[test]
    fn owned_api_matches_the_entries() {
        let n = difftest::seed_count(600);
        let mut r = Rng(0x6e36_6f77_6e65_6421);
        let mut compared = 0;
        for seed in 0..n {
            let kind = KINDS[seed as usize % KINDS.len()];
            let mut case = random_case(&mut r, kind);
            if case.slots.iter().any(|s| matches!(s, Slot::Cnt)) {
                continue;
            }
            // Wide strings in the guest are cut at 0xf0 units; so are the owned ones.
            for s in &mut case.slots {
                match s {
                    Slot::Wide(Some(v)) => v.truncate(0xf0),
                    Slot::Byte(Some(v)) => v.truncate(0xf0),
                    _ => {}
                }
            }
            // Narrowing a wide literal unit to a byte can make a `%` the generator did not plan.
            if kind.ascii()
                && case
                    .format
                    .iter()
                    .any(|&u| u != b'%' as u16 && u as u8 == b'%')
            {
                continue;
            }
            let mut c = world(&case, seed);
            let fault = engine_fault(&mut c, &case);
            let args = case.wargs();
            let owned = match kind {
                Kind::Ascii | Kind::Ascii2 => {
                    let bytes: Vec<u8> = case.format.iter().map(|&u| u as u8).collect();
                    ustr_sprintf_ascii_checked(&bytes, &args)
                }
                _ => ustr_sprintf_checked(&case.format, &args),
            };
            // A format the generator ends inside a conversion (`%* `, `%.*`) can take a `*`
            // slot it did not supply: the entries read a stray stack slot, the owned API reports
            // the missing argument.
            let tail = case.format.iter().rposition(|&u| u == b'%' as u16);
            let starred_tail = tail.is_some_and(|t| {
                case.format.len() - t <= 3 && case.format[t..].contains(&(b'*' as u16))
            });
            if starred_tail && matches!(owned, Err(OwnedFault::Args(_))) {
                continue;
            }
            let overlong = kind.ascii() && case.format.len() >= ASCII_BUFFER_UNITS;
            if overlong || fault.is_some() {
                assert!(owned.is_err(), "{}", describe(&case, seed));
                continue;
            }
            let owned = owned.unwrap_or_else(|e| panic!("{}\n{e:?}", describe(&case, seed)));
            let end = run_new(&mut c, &case);
            let entry = written(&mut c, DEST, sx(end));
            assert_eq!(owned, entry, "{}", describe(&case, seed));
            if !kind.ascii() {
                // The guest-format variant reads the same units from memory.
                let mut c2 = world(&case, seed);
                let via_guest = ustr_sprintf_guest_format(&mut c2, FORMAT, &args);
                assert_eq!(via_guest, entry, "{}", describe(&case, seed));
                assert_eq!(c2.bus.read32(FATAL_FLAG), 0);
                assert_eq!(ustr_sprintf_units(&case.format, &args), entry);
            } else {
                let bytes: Vec<u8> = case.format.iter().map(|&u| u as u8).collect();
                assert_eq!(ustr_sprintf_ascii_units(&bytes, &args), entry);
            }
            compared += 1;
        }
        if n >= 200 {
            assert!(
                compared * 4 >= n as usize,
                "only {compared} of {n} cases compared"
            );
        }
    }

    /// The owned API's own errors: `%n`, too few arguments, a wrong kind.
    #[test]
    fn owned_api_rejects_what_it_cannot_do() {
        let f = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert!(matches!(
            ustr_sprintf_checked(&f("%n"), &[WArg::Int(0)]),
            Err(OwnedFault::Args(_))
        ));
        assert!(matches!(
            ustr_sprintf_checked(&f("%d %d"), &[WArg::Int(1)]),
            Err(OwnedFault::Args(_))
        ));
        assert!(matches!(
            ustr_sprintf_checked(&f("%d"), &[WArg::Wide(None)]),
            Err(OwnedFault::Args(_))
        ));
        assert_eq!(
            ustr_sprintf_checked(&f("%"), &[]),
            Err(OwnedFault::Engine(WideFault::FormatOverrun))
        );
        assert_eq!(ustr_sprintf_units(&f("a%db"), &[WArg::Int(5)]), f("a5b"));
        // The format ends at its first NUL.
        let mut with_nul = f("x%d");
        with_nul.push(0);
        with_nul.extend(f("junk%"));
        assert_eq!(ustr_sprintf_units(&with_nul, &[WArg::Int(5)]), f("x5"));
    }
}
