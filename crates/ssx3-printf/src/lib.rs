//! # ssx3-printf
//!
//! The printf engine of SSX 3's C library as pure Rust: `vfprintf` (0x41b658), which runs
//! `_vfiprintf_r` (0x41ca70) for integer-only formats and `_vfprintf_r` (0x41b728) when a
//! `%e %E %f %g %G` conversion is present, with their helpers (`_mbtowc_r`, `_localeconv_r`,
//! `vfprintf_IntToStr`, `vfprintf_InsertThousandsSep`, `vfprintf_FloatToStr`, `_dtoa_r`,
//! `__ieee754_log10`). No guest memory, no `Cpu`: the format is a byte slice, the arguments come
//! from a [`Source`], the result is a byte vector. The guest entry points (`sprintf`, `vsprintf`,
//! ...) and typed callers share this one implementation (`ssx3-game-sys`, module `printf`).
//!
//! The authority for every output byte is the game's code: the typed ports in
//! `ssx3-game-sys/src/stdio.rs`, `dtoa.rs` and `softfp.rs`, checked against the generated twins.

mod engine;
mod float;
mod mbtowc;
mod soft;
#[cfg(test)]
mod tests;
pub mod wide;

/// How `_mbtowc_r` decodes the literal runs of a format (from the reent's locale name).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Charset {
    /// Any other locale name: one byte per character.
    #[default]
    SingleByte,
    /// `"C-SJIS"`.
    ShiftJis,
    /// `"C-EUCJP"`.
    EucJp,
    /// `"C-JIS"` (stateful: the shift state lives for one format call).
    Jis,
}

/// What the format engine reads from the C library's locale state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Locale {
    pub charset: Charset,
    /// `MB_CUR_MAX` as the engine passes it to `_mbtowc_r` (the word at 0x455140).
    pub mb_cur_max: u32,
    /// `localeconv()->decimal_point`, `thousands_sep` and `grouping` (without their NUL).
    pub decimal_point: Vec<u8>,
    pub thousands_sep: Vec<u8>,
    pub grouping: Vec<u8>,
}

/// The width of the store `%n` makes through its pointer argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountSize {
    /// `%hn`: 16 bits.
    Short,
    /// `%n`: 32 bits.
    Int,
    /// `%ln`, `%lln`, `%qn`: 64 bits (the count sign-extended).
    Long,
}

/// The arguments, in order. Each call consumes one 8-byte argument slot, as the engine's
/// `va_arg` does (a double travels as its 64-bit IEEE bits in an integer slot on this ABI).
pub trait Source {
    /// The next slot as an integer conversion, `%c`, `%p` or a `*` width/precision reads it
    /// (the whole 64-bit slot; the engine narrows it as the conversion's flags say).
    fn int(&mut self) -> u64;
    /// The next slot as a double's bits (`%e %E %f %g %G`).
    fn double(&mut self) -> u64;
    /// The next slot as a `%s` argument: the bytes of the string up to its NUL, or at most
    /// `max` bytes when a precision is given (never more are read). `None` for a null pointer.
    fn string(&mut self, max: Option<usize>) -> Option<Vec<u8>>;
    /// The next slot as `%n`'s pointer: store `count` through it with the given width.
    fn store_count(&mut self, count: u32, size: CountSize);
}

/// What one format call produced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Formatted {
    /// Every byte the engine emitted, in order (no terminating NUL).
    pub bytes: Vec<u8>,
    /// The engine's return value as the old body returns it in `v0` (32 bits, sign-extended by
    /// the caller as the old body does).
    pub result: u32,
    /// A multibyte decode of a literal run would consume or step past the end of the format (its
    /// terminating NUL), e.g. `"\x1b"` under `C-JIS`, where the old `_mbtowc_r` takes the ESC and
    /// the NUL as one character and the old engine keeps reading beyond the format. A byte slice
    /// cannot reproduce that, so the engine stops there (`bytes` and `result` hold what it had
    /// produced, the run clamped to the format) and sets this flag.
    pub overrun: bool,
    /// `vfprintf_FloatToStr` would have touched a byte outside its 168-byte static buffer
    /// (0x52adf0..0x52ae98: digits past it, or `s[-1]` in `RoundDigits`). The old body then
    /// corrupts the statics that follow; the engine keeps formatting as if the buffer were
    /// unbounded and production halts on this flag.
    pub digit_overflow: bool,
}

/// Run the printf engine over `format` (the bytes up to, not including, its NUL).
///
/// `vfprintf` (0x41b658) picks the float engine (`_vfprintf_r`) when the format has an
/// `e E f g G L` conversion by its own scan, else the integer engine (`_vfiprintf_r`); both are
/// one body here. The decimal point (`.`) and the thousands separator (`,`) are constants of the
/// game's helpers, not the locale's: `Locale::decimal_point`, `thousands_sep` and `grouping` are
/// not read.
///
/// If a multibyte decode would consume or step past the format's end, the engine stops and
/// [`Formatted::overrun`] is set.
pub fn format(locale: &Locale, format: &[u8], source: &mut dyn Source) -> Formatted {
    let float = engine::needs_float(format);
    engine::run(locale, format, source, float, None)
}

/// [`format`] into a string stream of `room` bytes (what `vsnprintf` gives the old engines:
/// `FILE._w = _bf._size = room`, `__SSTR`). The rules, from `vfiprintf_body`/`vfprintf_r_body`:
/// - Output lands in order until `room` bytes have; later bytes are dropped. `bytes` holds exactly
///   what landed (at most `room`; a `room` of 2^31 or more counts as 0).
/// - `result` counts a literal run in full, even when it does not fit.
/// - Before each conversion (after its literal run) the engine checks the room left; with none
///   left the format ends there: no slot is consumed, `%n` does not store, and `result` is what
///   was counted so far.
/// - A conversion that starts with room runs completely (it consumes its slots, `%n` stores);
///   if, after its output, no room is left (including exactly filled), `result` becomes `room`
///   instead of adding the conversion's own count. Otherwise the conversion adds
///   `max(field, width)` as usual.
/// - vsnprintf's own `-1` rule is not applied here.
pub fn format_bounded(
    locale: &Locale,
    format: &[u8],
    source: &mut dyn Source,
    room: u32,
) -> Formatted {
    let float = engine::needs_float(format);
    engine::run(locale, format, source, float, Some(room))
}
