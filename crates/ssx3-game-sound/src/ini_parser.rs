//! The reader of the game's configuration files (`DATA/CONFIG/*.INF`): sections with a name in
//! brackets, keys with a quoted text or a number behind `=`, and comments from `#` or `;` to the
//! end of the line.
//!
//! In the game the parser is a record of 2 KB on the caller's stack, with the position in the
//! text and the last word that was read. Here it is a Rust value, [`IniParser`]; only the file's
//! text is in guest memory, in the buffer that the game's allocator and file functions give and
//! take back. The game's functions for a number read it with `sscanf`; here the word is cut in
//! Rust, and the game's `strtol` and `atof` still make the number from it.
//!
//! Three things differ from the game, none of them with the files on the disc:
//! - The game reads past the end of the file when a quote or a bracket is not closed. Here the
//!   text ends there.
//! - The game writes past the end of a buffer when a text is too long for it. Here the text is cut.
//! - Without a number behind a key, the game uses what its stack happens to hold. Here there is no
//!   value, or 0 from the two functions that other code can still call by address.
//!
//! The parser's own functions are still installed for callers by address: these two here, the
//! others in `ssxaudio_2`, `bankmonitor`, `soundsys_7`, `soundsys_20`, `soundsys_22` and
//! `soundsys_27`.

use crate::abi::arg;
use crate::call::Unwound;
use crate::guest_call::{call_words, loop_head, put_bytes, return_to, text_at};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::softfp::truncdfsf2;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const EA_FILE_GET_PATH_SIZE: u32 = 0x0031_7f98;
const EA_FILE_LOAD_FILE_INTO_EX: u32 = 0x003e_1b68;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const ATOF: u32 = 0x0041_87a0;
const STRTOL: u32 = 0x0041_e9e0;

// --- The text of a number. ---------------------------------------------------------------------

/// How much of a word `__svfscanf` keeps for a number. The text, with its NUL, is lent on the
/// stack to the game's `strtol` or `atof`.
const SCAN_LONGEST: usize = 0x15d;
const SCAN_LENT: u32 = SCAN_LONGEST as u32 + 1;

// --- Loop heads. -------------------------------------------------------------------------------

const SKIP_WHITESPACE_HEAD: u32 = 0x002a_7940;
const NEXT_SECTION_HEAD: u32 = 0x002a_7b48;
const SECTION_NAME_HEAD: u32 = 0x002a_7b80;

// --- The game's record. ------------------------------------------------------------------------

const RECORD_SIZE: u32 = 0x0;
const RECORD_BASE: u32 = 0x4;
const RECORD_CURSOR: u32 = 0x8;
const RECORD_TOKEN: u32 = 0xc;
/// The size of the buffer for a word.
const TOKEN_SIZE: usize = 0x804;

/// The flag that the parser passes to the allocator for the file's text.
const TEXT_ALLOC_FLAGS: u64 = 0x100;

/// A configuration file while it is read.
pub(crate) struct IniParser {
    /// The size of the file, its text in guest memory, and the position in the text; all 0 for a
    /// file that is not there.
    size: u32,
    base: u32,
    cursor: u32,
    /// The last word, section name or quoted text.
    token: Vec<u8>,
    /// A caller's record, which gets the position and the last word as they change.
    record: Option<u32>,
}

impl IniParser {
    /// `IniParser_ctor` (0x2a77f8): load the file whose path is at `path`.
    pub(crate) fn open(c: &mut Cpu, path: u64) -> R<Self> {
        let size = call_words(c, EA_FILE_GET_PATH_SIZE, &[path])?;
        let mut base = 0;
        if size != 0 {
            let with_nul = sx((size as u32).wrapping_add(1));
            let text = [with_nul, path, TEXT_ALLOC_FLAGS, 0];
            let buffer = call_words(c, OPERATOR_NEW_NAMED, &text)?;
            call_words(c, EA_FILE_LOAD_FILE_INTO_EX, &[path, buffer, with_nul])?;
            base = buffer as u32;
            c.sb(base.wrapping_add(size as u32), 0);
        }
        Ok(Self {
            size: size as u32,
            base,
            cursor: base,
            token: Vec::new(),
            record: None,
        })
    }

    /// `IniParser_dtor` (0x2a7890): give the text back. The game has `v0` in that register before,
    /// which the allocator may leave alone, and 0 after.
    pub(crate) fn close(self, c: &mut Cpu, v0: u64) -> R<()> {
        c.g[V0][0] = v0;
        if self.base != 0 {
            call_words(c, EA_MEM_FREE, &[sx(self.base)])?;
        }
        c.g[V0][0] = 0;
        Ok(())
    }

    /// The parser whose record is at `record`.
    pub(crate) fn from_record(c: &mut Cpu, record: u32) -> Self {
        let [size, base, cursor] =
            [RECORD_SIZE, RECORD_BASE, RECORD_CURSOR].map(|at| c.lw(record.wrapping_add(at)));
        Self {
            size: size as u32,
            base: base as u32,
            cursor: cursor as u32,
            token: text_at(c, record.wrapping_add(RECORD_TOKEN), TOKEN_SIZE - 1),
            record: Some(record),
        }
    }

    /// Back to the start of the text.
    pub(crate) fn rewind(&mut self, c: &mut Cpu) {
        self.go_to(c, self.base);
    }

    fn go_to(&mut self, c: &mut Cpu, cursor: u32) {
        self.cursor = cursor;
        if let Some(record) = self.record {
            c.sw(record.wrapping_add(RECORD_CURSOR), cursor.into());
        }
    }

    /// The last word, section name or quoted text.
    pub(crate) fn token(&self) -> &[u8] {
        &self.token
    }

    /// Whether the last word is `name`, in upper or lower case.
    pub(crate) fn token_is(&self, name: &str) -> bool {
        self.token.eq_ignore_ascii_case(name.as_bytes())
    }

    /// `IniParser_FindSection` (0x2a7bf8): go to the next section called `name`.
    pub(crate) fn find_section(&mut self, c: &mut Cpu, name: &[u8]) -> bool {
        while self.next_section(c) {
            if self.token.eq_ignore_ascii_case(name) {
                return true;
            }
        }
        false
    }

    /// `IniParser_FindSectionPrefix` (0x2a7c68): go to the next section whose name starts with
    /// `name`, or that `name` starts with.
    pub(crate) fn find_section_prefix(&mut self, c: &mut Cpu, name: &[u8]) -> bool {
        while self.next_section(c) {
            if name.starts_with(&self.token) || self.token.starts_with(name) {
                return true;
            }
        }
        false
    }

    /// `IniParser_NextSection` (0x2a7b08): go behind the next name in brackets, and make it the
    /// last word.
    pub(crate) fn next_section(&mut self, c: &mut Cpu) -> bool {
        loop {
            if self.skip_comment(c) {
                return false;
            }
            if self.take(c) == b'[' {
                return self.section_name(c);
            }
            if self.peek(c) == 0 {
                return false;
            }
            loop_head(c, NEXT_SECTION_HEAD);
        }
    }

    fn section_name(&mut self, c: &mut Cpu) -> bool {
        self.token.clear();
        loop {
            match self.peek(c) {
                0 => return false,
                b']' => break,
                _ => {}
            }
            if !self.token.is_empty() {
                loop_head(c, SECTION_NAME_HEAD);
            }
            let letter = self.take(c);
            self.push(c, letter);
        }
        self.end_token(c);
        self.expect(c, b']')
    }

    /// `IniParser_SkipSectionHeaders` (0x2a7a20): go behind the names in brackets that come next.
    pub(crate) fn skip_section_headers(&mut self, c: &mut Cpu) {
        self.skip_whitespace(c);
        while self.peek(c) == b'[' {
            self.next_section(c);
            self.skip_whitespace(c);
        }
    }

    /// `IniParser_AtSectionEnd` (0x2a7f90): whether the next thing is another section or the end
    /// of the file.
    pub(crate) fn at_section_end(&mut self, c: &mut Cpu) -> bool {
        if self.cursor.wrapping_sub(self.base) as i32 >= self.size as i32 {
            return true;
        }
        self.skip_whitespace(c);
        matches!(self.peek(c), 0 | b'[')
    }

    /// `IniParser_ReadToken` (0x2a7da0): read a word, up to the next blank or line end.
    pub(crate) fn read_token(&mut self, c: &mut Cpu) {
        self.skip_whitespace(c);
        self.token.clear();
        loop {
            let next = self.peek(c);
            if next == 0 || is_blank(next) {
                break;
            }
            let letter = self.take(c);
            self.push(c, letter);
        }
        self.end_token(c);
    }

    /// `IniParser_GetString` (0x2a7ff8): if the last word is `key`, the quoted text behind it, cut
    /// to a field of `size` bytes with its NUL. None if the file ends before the opening quote.
    pub(crate) fn text(&mut self, c: &mut Cpu, key: &str, size: usize) -> Option<Vec<u8>> {
        if !self.token_is(key) || !self.expect(c, b'=') {
            return None;
        }
        self.read_quoted_text(c)
            .then(|| cut(&self.token, size).to_vec())
    }

    /// `IniParser_GetInt` (0x2a80d8): if the last word is `key`, the number behind it.
    pub(crate) fn int(&mut self, c: &mut Cpu, key: &str) -> R<Option<u32>> {
        if !self.token_is(key) || !self.expect(c, b'=') {
            return Ok(None);
        }
        self.read_token(c);
        self.token_as_int(c)
    }

    /// `IniParser_GetFloat` (0x2a8070): if the last word is `key`, the bits of the number behind
    /// it.
    pub(crate) fn float(&mut self, c: &mut Cpu, key: &str) -> R<Option<u32>> {
        if !self.token_is(key) || !self.expect(c, b'=') {
            return Ok(None);
        }
        self.read_token(c);
        self.token_as_float(c)
    }

    /// The number that `sscanf` finds at the start of the last word with `%d`.
    fn token_as_int(&self, c: &mut Cpu) -> R<Option<u32>> {
        const DECIMAL: u64 = 10;
        let Some(digits) = int_at_start(&self.token) else {
            return Ok(None);
        };
        convert(c, STRTOL, digits, &[0, DECIMAL]).map(|v| Some(v as u32))
    }

    /// The bits of the number that `sscanf` finds at the start of the last word with `%f`.
    fn token_as_float(&self, c: &mut Cpu) -> R<Option<u32>> {
        let Some(digits) = float_at_start(&self.token) else {
            return Ok(None);
        };
        convert(c, ATOF, digits, &[]).map(|v| Some(truncdfsf2(v)))
    }

    /// `IniParser_ReadQuotedString` (0x2a7cf0): make the text between two quotes the last word.
    /// False if there is nothing before the end of the file.
    fn read_quoted_text(&mut self, c: &mut Cpu) -> bool {
        self.skip_whitespace(c);
        if self.peek(c) == 0 {
            return false;
        }
        // The game takes any character for the opening quote.
        self.take(c);
        self.token.clear();
        while !matches!(self.peek(c), 0 | b'"') {
            let letter = self.take(c);
            self.push(c, letter);
        }
        self.expect(c, b'"');
        self.end_token(c);
        true
    }

    /// `IniParser_Expect` (0x2a7ef0), for one character: read the next one that is not blank, and
    /// tell whether it is `wanted`.
    fn expect(&mut self, c: &mut Cpu, wanted: u8) -> bool {
        self.skip_whitespace(c);
        self.peek(c) != 0 && self.take(c) == wanted
    }

    /// `IniParser_SkipWhitespace` (0x2a78f8): skip blanks, line ends and comments.
    fn skip_whitespace(&mut self, c: &mut Cpu) {
        loop {
            if self.skip_comment(c) || !is_blank(self.peek(c)) {
                return;
            }
            self.take(c);
            if self.peek(c) == 0 {
                return;
            }
            loop_head(c, SKIP_WHITESPACE_HEAD);
        }
    }

    /// `IniParser_SkipComment` (0x2a79c8): skip a comment up to its line end. True at the end of
    /// the text.
    fn skip_comment(&mut self, c: &mut Cpu) -> bool {
        if matches!(self.peek(c), b'#' | b';') {
            while !matches!(self.peek(c), 0 | b'\r' | b'\n') {
                self.take(c);
            }
        }
        self.peek(c) == 0
    }

    /// The next character; 0 at the end of the text.
    fn peek(&self, c: &mut Cpu) -> u8 {
        if self.cursor.wrapping_sub(self.base) < self.size {
            c.lbu(self.cursor) as u8
        } else {
            0
        }
    }

    /// `IniParser_GetChar` (0x2a78e0): the next character, which must not be the end of the text.
    fn take(&mut self, c: &mut Cpu) -> u8 {
        let next = self.peek(c);
        self.go_to(c, self.cursor.wrapping_add(1));
        next
    }

    /// Add a letter to the last word, as long as the game's buffer has room for it.
    fn push(&mut self, c: &mut Cpu, letter: u8) {
        if self.token.len() < TOKEN_SIZE - 1 {
            self.store_token_byte(c, letter);
            self.token.push(letter);
        }
    }

    fn end_token(&self, c: &mut Cpu) {
        self.store_token_byte(c, 0);
    }

    /// Store `byte` behind the last word in the caller's record.
    fn store_token_byte(&self, c: &mut Cpu, byte: u8) {
        if let Some(record) = self.record {
            let at = RECORD_TOKEN.wrapping_add(self.token.len() as u32);
            c.sb(record.wrapping_add(at), byte.into());
        }
    }
}

/// As much of `text` as a field of `size` bytes holds with a NUL.
pub(crate) fn cut(text: &[u8], size: usize) -> &[u8] {
    &text[..text.len().min(size - 1)]
}

fn is_blank(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// What `sscanf` reads of a word for a number: not the blanks that it skips and [`is_blank`] does
/// not know, and no more than its buffer holds.
fn scanned(word: &[u8]) -> &[u8] {
    let blanks = word.iter().take_while(|b| matches!(b, 0xb | 0xc)).count();
    let word = &word[blanks..];
    &word[..word.len().min(SCAN_LONGEST)]
}

/// The part of `word` that `sscanf` takes for `%d`: a sign and digits.
fn int_at_start(word: &[u8]) -> Option<&[u8]> {
    let word = scanned(word);
    let sign = usize::from(matches!(word.first(), Some(b'+' | b'-')));
    let digits = word[sign..].iter().take_while(|b| b.is_ascii_digit());
    let digits = digits.count();
    (digits != 0).then(|| &word[..sign + digits])
}

/// The part of `word` that `sscanf` takes for `%f`: a sign, digits with a point somewhere, and an
/// exponent if it is complete.
fn float_at_start(word: &[u8]) -> Option<&[u8]> {
    let word = scanned(word);
    let digits = |from: usize| {
        word[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let sign_at = |at: usize| usize::from(matches!(word.get(at), Some(b'+' | b'-')));

    let whole = sign_at(0);
    let mut end = whole + digits(whole);
    let mut count = end - whole;
    if word.get(end) == Some(&b'.') {
        let fraction = digits(end + 1);
        count += fraction;
        end += 1 + fraction;
    }
    if count == 0 {
        return None;
    }
    if matches!(word.get(end), Some(b'e' | b'E')) {
        let exponent = end + 1 + sign_at(end + 1);
        let digits = digits(exponent);
        if digits != 0 {
            end = exponent + digits;
        }
    }
    Some(&word[..end])
}

/// Let the game's `function` make a number of `text`, which it gets as `sscanf` passes it, before
/// `args`.
fn convert(c: &mut Cpu, function: u32, text: &[u8], args: &[u64]) -> R<u64> {
    lend(c, SCAN_LENT, |c, at| {
        put_bytes(c, at, text);
        // What the game has in `v0`: the call may leave it.
        c.g[V0][0] = text.len() as u64;
        let args: Vec<u64> = [sx(at)].iter().chain(args).copied().collect();
        call_words(c, function, &args)
    })
}

// --- The functions for a number, for callers by address. ---------------------------------------

/// `float IniParser_ReadFloat(IniParser*)` (0x2a7e60): read a word and return it as a number.
/// `v0` is how many numbers `sscanf` found, as the game leaves it.
fn a_ini_parser_read_float(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(value) = read_number(c, IniParser::token_as_float) {
        c.f[0] = value.unwrap_or(0);
        c.g[V0][0] = value.is_some().into();
        return_to(c, ra);
    }
}

/// `int IniParser_ReadInt(IniParser*)` (0x2a7ea8): read a word and return it as a number.
fn a_ini_parser_read_int(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(value) = read_number(c, IniParser::token_as_int) {
        c.g[V0][0] = sx(value.unwrap_or(0));
        return_to(c, ra);
    }
}

/// Read a word with the parser whose record is the argument, and make it a number if it is one.
fn read_number(
    c: &mut Cpu,
    number: impl FnOnce(&IniParser, &mut Cpu) -> R<Option<u32>>,
) -> R<Option<u32>> {
    let record = arg(c, 0);
    let mut parser = IniParser::from_record(c, record);
    parser.read_token(c);
    number(&parser, c)
}

/// The functions of this file that the game can call by address.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_7e60, a_ini_parser_read_float, "IniParser_ReadFloat"),
    (0x002a_7ea8, a_ini_parser_read_int, "IniParser_ReadInt"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_fakes::{self, PARSER, PARSER_HEADS};
    use crate::difftest::fakes::{fall_back, hook, prev_cell};
    use crate::difftest::{self, DATA, Rng, seed_count, vectors};
    use crate::driver_fakes::{self, OBJECT, OTHER, Returns, Row, Script, pick, pointer, rand64};
    use crate::ssx3_ee::s08::*;
    use std::cell::RefCell;

    const RECORD: u32 = DATA + 0x1000;
    const TEXT: u32 = DATA + 0x2000;
    const NAME: u32 = DATA + 0x8000;
    const OUT: u32 = DATA + 0x9000;

    thread_local! {
        static HEADS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    /// On the game's machine (this word holds `GAME_MAGIC`) the parser functions that make a
    /// number, and `IniParser_Expect` before them, run as the game's code, whatever port the slot
    /// holds: the ports of `IniParser_ReadInt` and `IniParser_ReadFloat` answer 0 where the game
    /// answers the word its uninitialised local holds, which `Pair::call_number` reads as no
    /// number. Everywhere else they run what the slot held.
    const GAME_GATE: u32 = DATA + 0xf000;
    const GAME_MAGIC: u32 = 0x1a1_9a7e;

    macro_rules! game_bodies {
        ($(($fake:ident, $generated:ident, $slot:ident)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GAME_GATE) == GAME_MAGIC {
                        return $generated(c);
                    }
                    fall_back(c, prev_cell($fake), $generated);
                }
            )*
            fn arm_game_bodies(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $(hook(addr_of_mut!($slot), $fake, prev_cell($fake));)*
                });
                c.bus.write32(GAME_GATE, GAME_MAGIC);
            }
        };
    }

    game_bodies!(
        (game_read_int, f_002a7ea8__generated, OVERRIDE_002A7EA8),
        (game_read_float, f_002a7e60__generated, OVERRIDE_002A7E60),
        (game_expect, f_002a7ef0__generated, OVERRIDE_002A7EF0),
    );

    /// The game's parser and this one, side by side on the same text.
    struct Pair {
        /// Whether the game's functions make the numbers.
        numbers: bool,
        game: Box<Cpu>,
        here: Box<Cpu>,
        parser: IniParser,
        end: u32,
    }

    impl Pair {
        fn new(numbers: bool) -> Self {
            let machine = || {
                let mut c = difftest::fresh();
                config_fakes::game_data(&mut c);
                c.g[GP][0] = difftest::GAME_GP.into();
                c.next_event = 0;
                c.hooks.event = |c| {
                    if PARSER_HEADS.contains(&c.pc) {
                        HEADS.with(|h| h.borrow_mut().push(c.pc));
                    }
                    false
                };
                c
            };
            let (mut game, here) = (machine(), machine());
            arm_game_bodies(&mut game);
            Self {
                numbers,
                game,
                here,
                parser: IniParser {
                    size: 0,
                    base: 0,
                    cursor: 0,
                    token: vec![],
                    record: None,
                },
                end: 0,
            }
        }

        /// Behind the text is another that ends the game's search for a quote or a bracket.
        fn load(&mut self, text: &[u8]) {
            for c in [&mut self.game, &mut self.here] {
                for (at, &byte) in (TEXT..).zip(text.iter().chain(b"\0\"]\0")) {
                    c.bus.write8(at, byte);
                }
            }
            let size = text.len() as u32;
            for (at, word) in [
                (RECORD_SIZE, size),
                (RECORD_BASE, TEXT),
                (RECORD_CURSOR, TEXT),
            ] {
                self.game.bus.write32(RECORD + at, word);
            }
            self.end = TEXT + size;
            self.game.bus.write8(RECORD + RECORD_TOKEN, 0);
            self.parser.token.clear();
            self.parser.size = size;
            self.parser.base = TEXT;
            self.parser.rewind(&mut self.here);
        }

        /// Calls the game's function with the record and `args`.
        fn call(&mut self, entry: u32, body: GuestFn, args: &[u32]) -> u64 {
            let c = &mut self.game;
            c.g[SP][0] = sx(difftest::SP);
            c.g[RA][0] = sx(difftest::RA);
            for (reg, &arg) in (A0..).zip([RECORD].iter().chain(args)) {
                c.g[reg][0] = sx(arg);
            }
            c.pc = entry;
            body(c);
            assert_eq!(c.pc, difftest::RA);
            c.g[V0][0]
        }

        /// The number that the game's function stores, if there is one. Without one it stores a
        /// register of its caller, which another function has saved in the same place before.
        fn call_number(&mut self, entry: u32, body: GuestFn) -> Option<u32> {
            const UNSET: u32 = 0x7b5e_1e57;
            for reg in S0..=S7 {
                self.game.g[reg][0] = UNSET.into();
            }
            // The frames the call opens: whatever local is left uninitialised holds the mark.
            for at in (difftest::SP - 0x400..difftest::SP).step_by(4) {
                self.game.bus.write32(at, UNSET);
            }
            self.game.bus.write32(OUT, UNSET);
            let found = self.call(entry, body, &[NAME, OUT]) != 0;
            let value = self.game.bus.read32(OUT);
            assert!(found || value == UNSET);
            (value != UNSET).then_some(value)
        }

        fn name(&mut self, name: &[u8]) {
            put_bytes(&mut self.game, NAME, name);
        }

        /// Both are at the same place with the same last word, after the same event checks. False
        /// when the game has run past the end of the text, where this one stops.
        fn same(&mut self, at: &str) -> bool {
            let cursor = self.game.bus.read32(RECORD + RECORD_CURSOR);
            if cursor > self.end {
                assert!(self.parser.cursor <= self.end, "{at}: past the end");
                return false;
            }
            assert_eq!(cursor, self.parser.cursor, "{at}: cursor");
            true
        }

        fn same_token(&mut self, at: &str) {
            let token = text_at(&mut self.game, RECORD + RECORD_TOKEN, TOKEN_SIZE);
            assert_eq!(token, self.parser.token, "{at}: last word");
        }
    }

    /// Runs `body` and returns its answer, the loop heads where it checked for events, and what it
    /// asked the game's functions for a number. These answer something random here, unless
    /// `numbers`.
    fn watched<T>(numbers: bool, body: impl FnOnce() -> T) -> (T, Vec<u32>, String) {
        HEADS.with(|h| h.borrow_mut().clear());
        let (answer, calls) = if numbers {
            (body(), String::new())
        } else {
            let mut script = Script::default();
            config_fakes::record_numbers(&mut script);
            driver_fakes::with_fakes(PARSER, script, body)
        };
        (answer, HEADS.with(|h| h.take()), calls)
    }

    const OPERATIONS: u32 = 10;

    /// Folds a byte string into `d`.
    fn fold_bytes(d: &mut vectors::Digest, bytes: &[u8]) {
        d.u64(bytes.len() as u64);
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            d.u64(u64::from_le_bytes(word));
        }
    }

    /// Does the same with both, and folds what this one did into `d`. While `game` is true the
    /// game runs beside it and both must agree; once the game has run past the end of the text,
    /// `game` turns false and this one goes on alone. Without the oracle (replay, record) this
    /// one always runs alone. False when the game has run past the end of the text now or
    /// before.
    fn step(
        p: &mut Pair,
        operation: u32,
        name: &[u8],
        at: &str,
        game: &mut bool,
        d: &mut vectors::Digest,
    ) -> bool {
        let compare = *game && !vectors::replay();
        p.name(name);
        let key = std::str::from_utf8(name).expect("a key");
        let mut token = false;
        let numbers = p.numbers;
        let old_side = || match operation {
            0 => u64::from(p.call(0x002a_7b08, f_002a7b08__generated, &[]) != 0),
            1 => p.call(0x002a_7bf8, f_002a7bf8__generated, &[NAME]),
            2 => p.call(0x002a_7c68, f_002a7c68__generated, &[NAME]),
            3 => p.call(0x002a_7a20, f_002a7a20__generated, &[]) & 0,
            4 => p.call(0x002a_7f90, f_002a7f90__generated, &[]),
            5 => p.call(0x002a_7da0, f_002a7da0__generated, &[]) & 0,
            6 => p.call(0x002a_7ff8, f_002a7ff8__generated, &[NAME, OUT]),
            7 => p
                .call_number(0x002a_80d8, f_002a80d8__generated)
                .map_or(1 << 32, u64::from),
            8 => p
                .call_number(0x002a_8070, f_002a8070__generated)
                .map_or(1 << 32, u64::from),
            _ => {
                p.game.bus.write32(RECORD + RECORD_CURSOR, TEXT);
                0
            }
        };
        let (old, old_heads, old_calls) = if compare {
            watched(numbers, old_side)
        } else {
            (0, vec![], String::new())
        };
        let Pair { here, parser, .. } = &mut *p;
        let mut text = None;
        let (new, new_heads, new_calls) = watched(numbers, || match operation {
            0 => {
                token = parser.next_section(here);
                token.into()
            }
            1 => {
                token = parser.find_section(here, name);
                token.into()
            }
            2 => {
                token = parser.find_section_prefix(here, name);
                token.into()
            }
            3 => {
                parser.skip_section_headers(here);
                parser.at_section_end(here);
                0
            }
            4 => parser.at_section_end(here).into(),
            5 => {
                parser.read_token(here);
                token = true;
                0
            }
            6 => {
                text = parser.text(here, key, TOKEN_SIZE);
                token = text.is_some();
                token.into()
            }
            7 => match parser.int(here, key) {
                Ok(value) => value.map_or(1 << 32, u64::from),
                Err(_) => panic!("{at}: unwound"),
            },
            8 => match parser.float(here, key) {
                Ok(value) => value.map_or(1 << 32, u64::from),
                Err(_) => panic!("{at}: unwound"),
            },
            _ => {
                parser.rewind(here);
                0
            }
        });
        d.u64(operation.into());
        d.u64(new);
        d.u64(new_heads.len() as u64);
        for &head in &new_heads {
            d.u64(head.into());
        }
        fold_bytes(d, new_calls.as_bytes());
        d.u64(p.parser.cursor.wrapping_sub(TEXT).into());
        if token {
            fold_bytes(d, &p.parser.token);
        }
        if let Some(text) = &text {
            fold_bytes(d, text);
        }
        if !compare {
            return *game;
        }
        if !p.same(at) {
            *game = false;
            return false;
        }
        assert_eq!(old, new, "{at}: answer");
        assert_eq!(old_heads, new_heads, "{at}: events");
        assert_eq!(old_calls, new_calls, "{at}: numbers");
        if token {
            p.same_token(at);
        }
        if let Some(text) = text {
            assert_eq!(text_at(&mut p.game, OUT, TOKEN_SIZE), text, "{at}: text");
        }
        true
    }

    /// [`step`] for a test that compares one operation at a time and keeps no outcomes.
    fn step_once(p: &mut Pair, operation: u32, name: &[u8], at: &str) -> bool {
        let mut d = vectors::Digest::default();
        step(p, operation, name, at, &mut true, &mut d)
    }

    /// The seeds whose outcomes make one recorded outcome.
    const SEEDS_PER_OUTCOME: u32 = 100;

    fn random_number(r: &mut Rng) -> Vec<u8> {
        let length = pick(r, &[1, 2, 4, 9, 30]);
        (0..length)
            .map(|_| pick(r, b"0123456789012345+-..eE"))
            .collect()
    }

    /// Pieces of a configuration file in any order.
    fn random_text(r: &mut Rng) -> Vec<u8> {
        const PIECES: [&[u8]; 30] = [
            b"[",
            b"]",
            b"\"",
            b"=",
            b"#",
            b";",
            b" ",
            b"\t",
            b"\n",
            b"\r\n",
            b"\x0b",
            b"\x0c",
            b"\xe9",
            b"KEY",
            b"key ",
            b"NAME",
            b"[NAME]",
            b"[Name]\n",
            b"[NA]",
            b"[NAMES]",
            b"[]",
            b"KEY = \"a b\"\n",
            b"KEY=\"",
            b"KEY = ",
            b"KEY =",
            b"# x\r\n",
            b"; [y]\n",
            b"KEY\n= ",
            b"KEY = \"\"",
            b"[OTHER]\n KEY = ",
        ];
        let mut text = Vec::new();
        for _ in 0..r.next_u32() % 24 {
            if r.next_u32() % 4 == 0 {
                text.extend(random_number(r));
                text.extend(pick(r, &[&b""[..], b" ", b"\n"]));
            } else {
                text.extend(pick(r, &PIECES));
            }
        }
        text
    }

    #[test]
    fn reads_random_texts_as_the_game_does() {
        const SEEDS: u32 = 60_000;
        let mut p = Pair::new(false);
        let (mut seen, mut past_the_end) = ([0u32; OPERATIONS as usize], 0);
        let mut d = vectors::Digest::default();
        let seeds = seed_count(SEEDS);
        for seed in 0..seeds {
            let mut r = Rng(0x1a1_7e57 ^ u64::from(seed) << 20);
            let text = random_text(&mut r);
            p.load(&text);
            // This parser goes on alone once the game has run past the end of the text.
            let mut game = true;
            for n in 0..12 {
                // Mostly what a caller does: the section, then a word and what is behind it.
                let usual = [0, 5, 6, 5, 7, 5, 8, 4, 5, 7, 5, 8][n];
                let operation = pick(&mut r, &[usual, usual, usual, 1, 2, 3, 4, 5, 9]);
                let token = p.parser.token.clone();
                let own = std::str::from_utf8(&token).is_ok() && r.next_u32() % 4 != 0;
                let name: &[u8] = if own && operation >= 5 {
                    &token
                } else {
                    pick(&mut r, &[&b"KEY"[..], b"NAME", b"name", b"N", b""])
                };
                let at = format!("seed {seed}, step {n}, {operation} in {text:x?}");
                let was = game;
                if step(&mut p, operation, name, &at, &mut game, &mut d) {
                    seen[operation as usize] += 1;
                } else if was {
                    past_the_end += 1;
                }
            }
            if (seed + 1).is_multiple_of(SEEDS_PER_OUTCOME) || seed + 1 == seeds {
                vectors::check_outcome(seed, &d);
                d = vectors::Digest::default();
            }
        }
        if seeds == SEEDS {
            assert!(seen.iter().all(|&n| n > 1000), "{seen:?}");
            // Without the game no step tells the end of the text.
            assert!(past_the_end > 1000 || vectors::replay(), "{past_the_end}");
        }
    }

    /// Every number text, alone and with letters, blanks and line ends around it.
    #[test]
    fn reads_numbers_as_the_game_does() {
        const SEEDS: u32 = 60_000;
        let mut p = Pair::new(false);
        let mut found = [[0; 2]; 2];
        let mut d = vectors::Digest::default();
        let seeds = seed_count(SEEDS);
        for seed in 0..seeds {
            let mut r = Rng(0x0dd_ba11 ^ u64::from(seed) << 20);
            let mut number = random_number(&mut r);
            if let Some(listed) = config_fakes::NUMBERS.get(seed as usize) {
                number = listed.as_bytes().to_vec();
            } else if seed % 64 == 0 {
                // About as long as the scanner's buffer.
                let zeros = 340 + r.next_u32() as usize % 20;
                number.splice(0..0, vec![b'0'; zeros]);
            }
            let before = pick(&mut r, &[&b""[..], b" ", b"\x0b", b"\n\x0c\x0b"]);
            let text = [b"KEY =", before, &number, b"\nKEY"].concat();
            for (i, operation) in [7, 8].into_iter().enumerate() {
                p.load(&text);
                let at = format!("seed {seed}, {operation} in {text:x?}");
                let mut game = true;
                let within = step(&mut p, 5, b"", &at, &mut game, &mut d)
                    && step(&mut p, operation, b"KEY", &at, &mut game, &mut d);
                assert!(within, "{at}: past the end");
                let is_number = if operation == 7 {
                    int_at_start(&p.parser.token).is_some()
                } else {
                    float_at_start(&p.parser.token).is_some()
                };
                found[i][usize::from(is_number)] += 1;
            }
            if (seed + 1).is_multiple_of(SEEDS_PER_OUTCOME) || seed + 1 == seeds {
                vectors::check_outcome(seed, &d);
                d = vectors::Digest::default();
            }
        }
        if seeds == SEEDS {
            assert!(found.iter().flatten().all(|&n| n > 1000), "{found:?}");
        }
    }

    /// Goes through the disc's configuration files with both parsers, every key by its kind.
    #[test]
    fn reads_the_files_of_the_disc_as_the_game_does() {
        let Some(files) = config_fakes::disc_files() else {
            return;
        };
        let mut p = Pair::new(true);
        for (file, text) in &files {
            p.load(text);
            let (mut sections, mut texts, mut numbers) = (0, 0, 0);
            loop {
                assert!(step_once(&mut p, 0, b"", file) || p.parser.peek(&mut p.here) == 0);
                if p.parser.peek(&mut p.here) == 0 {
                    break;
                }
                sections += 1;
                loop {
                    let at = format!("{file}, byte {:#x}", p.parser.cursor - TEXT);
                    assert!(step_once(&mut p, 4, b"", &at), "{at}: past the end");
                    if p.parser.at_section_end(&mut p.here) {
                        break;
                    }
                    assert!(step_once(&mut p, 5, b"", &at), "{at}: past the end");
                    let key = p.parser.token.clone();
                    let rest = &text[(p.parser.cursor - TEXT) as usize..];
                    let mut rest = rest.iter().skip_while(|b| b" \t".contains(b));
                    if rest.next() != Some(&b'=') {
                        continue;
                    }
                    let quoted = rest.find(|b| !b" \t".contains(b)) == Some(&b'"');
                    let cursor = p.parser.cursor;
                    for operation in if quoted { &[6][..] } else { &[7, 8] } {
                        p.parser.cursor = cursor;
                        p.parser.token = key.clone();
                        p.game.bus.write32(RECORD + RECORD_CURSOR, cursor);
                        put_bytes(&mut p.game, RECORD + RECORD_TOKEN, &key);
                        assert!(
                            step_once(&mut p, *operation, &key, &at),
                            "{at}: past the end"
                        );
                    }
                    texts += u32::from(quoted);
                    numbers += u32::from(!quoted);
                }
            }
            eprintln!("{file}: {sections} sections, {texts} texts, {numbers} numbers");
        }
        assert!(files.len() >= 6, "{} files", files.len());
    }

    /// A parser at the start of `text`, which has no NUL behind it.
    fn parser(text: &[u8]) -> (Box<Cpu>, IniParser) {
        let mut c = difftest::fresh();
        for (at, &byte) in (TEXT..).zip(text.iter().chain(b"more\"]")) {
            c.bus.write8(at, byte);
        }
        let parser = IniParser {
            size: text.len() as u32,
            base: TEXT,
            cursor: TEXT,
            token: vec![],
            record: None,
        };
        (c, parser)
    }

    #[test]
    fn tells_an_empty_text_from_none() {
        for (file, text) in [
            (&b"KEY ="[..], None),
            (b"KEY = # \"a\"", None),
            (b"KEY = \"", Some(&b""[..])),
            (b"KEY = \"\"", Some(b"")),
            (b"KEY = \"open", Some(b"open")),
        ] {
            let (mut c, mut p) = parser(file);
            p.read_token(&mut c);
            assert_eq!(p.text(&mut c, "KEY", 0x20).as_deref(), text, "{file:x?}");
            assert!(p.at_section_end(&mut c), "{file:x?}");
        }
    }

    #[test]
    fn stops_at_the_end_of_the_text() {
        for text in [&b"[open"[..], b"[", b"# [x]", b"x"] {
            let (mut c, mut p) = parser(text);
            assert!(!p.next_section(&mut c), "{text:x?}");
            assert_eq!(p.peek(&mut c), 0);
        }
    }

    #[test]
    fn cuts_what_is_too_long() {
        let long = vec![b'a'; TOKEN_SIZE + 9];
        let file = [&long[..], b" = \"", &long, b"\" [", &long, b"]"].concat();
        let (mut c, mut p) = parser(&file);
        p.read_token(&mut c);
        assert_eq!(p.token(), &long[..TOKEN_SIZE - 1]);
        let key = String::from_utf8(p.token.clone()).expect("letters");
        let text = p.text(&mut c, &key, 0x20).expect("a text");
        assert_eq!(text, &long[..0x1f]);
        assert_eq!(p.token(), &long[..TOKEN_SIZE - 1]);
        assert!(p.next_section(&mut c));
        assert_eq!(p.token(), &long[..TOKEN_SIZE - 1]);
        assert_eq!(cut(b"abc", 4), b"abc");
        assert_eq!(cut(b"abc", 3), b"ab");
    }

    // --- Callers by address. -------------------------------------------------------------------

    /// A record at `OBJECT` whose text goes on with a number, if `number`.
    fn record_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, number: &str) {
        config_fakes::game_data(c);
        config_fakes::files(s, vec![]);
        difftest::fill(c, r, OBJECT, 0x900 / 4);
        let text = [" \r\n", number, pick(r, &["", " 5", "\n"])].concat();
        put_bytes(c, OTHER, text.as_bytes());
        for (at, word) in [(0, text.len() as u32), (4, OTHER), (8, OTHER)] {
            c.bus.write32(OBJECT + at, word);
        }
        c.g[A0][0] = pointer(r, OBJECT);
    }

    fn number_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let number = config_fakes::NUMBERS[seed as usize % config_fakes::NUMBERS.len()];
        record_fixture(c, r, s, number);
        let value = rand64(r);
        s.always(ATOF, value);
        s.always(STRTOL, value);
    }

    const READ_FLOAT: Row = Row {
        entry: 0x002a_7e60,
        old: f_002a7e60__generated,
        table: TYPED,
        returns: Returns::FloatAndWord,
        seeds: 400,
        unwind_seeds: 60,
        fixture: number_fixture,
        exits: &[(&[ATOF], None)],
        kept: &[],
        watch: &[],
    };
    const READ_INT: Row = Row {
        entry: 0x002a_7ea8,
        old: f_002a7ea8__generated,
        returns: Returns::Word,
        exits: &[(&[STRTOL], None)],
        ..READ_FLOAT
    };

    #[test]
    fn ini_parser_read_float_boundary() {
        driver_fakes::check_folded(READ_FLOAT, PARSER, &[]);
    }

    #[test]
    fn ini_parser_read_int_boundary() {
        driver_fakes::check_folded(READ_INT, PARSER, &[]);
    }

    #[test]
    fn callers_by_address_get_no_digits_from_behind_the_text() {
        fn cut_short(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            record_fixture(c, r, s, "12");
            let up_to_the_1 = " \r\n1".len() as u32;
            c.bus.write32(OBJECT, up_to_the_1);
        }
        for row in [READ_FLOAT, READ_INT] {
            let fixture = cut_short;
            let run = driver_fakes::run_alone(Row { fixture, ..row }, 0);
            assert_eq!(run.records, [[u32::from(b'1')], [1]]);
        }
    }

    #[test]
    fn callers_by_address_get_0_without_a_number() {
        fn no_number(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            record_fixture(c, r, s, "none");
        }
        for row in [READ_FLOAT, READ_INT] {
            let fixture = no_number;
            let run = driver_fakes::run_alone(Row { fixture, ..row }, 0);
            assert_eq!(run.calls, []);
            let mut c = run.c;
            assert_eq!(c.g[V0][0], 0);
            if row.entry == READ_FLOAT.entry {
                assert_eq!(c.f[0], 0);
            }
            assert_eq!(text_at(&mut c, OBJECT + RECORD_TOKEN, 9), b"none");
        }
    }
}
