//! Fixtures for the tests of what reads the configuration files: texts, the calls that load a
//! file, and the real files where there is a disc image.

use crate::difftest::{self, Rng, elf_image};
use crate::driver_fakes::{Script, pick, record};
use ssx3_core::iso::{Disc, SECTOR};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use std::ops::Range;
use std::sync::OnceLock;

pub(crate) const PATH_SIZE: u32 = 0x0031_7f98;
pub(crate) const NEW: u32 = 0x0031_7e30;
pub(crate) const LOAD: u32 = 0x003e_1b68;
pub(crate) const FREE: u32 = 0x0031_7e98;
pub(crate) const ATOF: u32 = 0x0041_87a0;
pub(crate) const STRTOL: u32 = 0x0041_e9e0;

/// The parser's functions, what they call to compare, copy and scan, the loops of the parser that
/// check for events in Rust too, and the crowd's functions that the load for a race calls.
pub(crate) const PARSER: &[u32] = &[
    0x002a_77f8,
    0x002a_7890,
    0x002a_78e0,
    0x002a_78f8,
    0x002a_79c8,
    0x002a_7a20,
    0x002a_7a90,
    0x002a_7b08,
    0x002a_7bf8,
    0x002a_7c68,
    0x002a_7cf0,
    0x002a_7da0,
    0x002a_7e60,
    0x002a_7ea8,
    0x002a_7ef0,
    0x002a_7f90,
    0x002a_7ff8,
    0x002a_8070,
    0x002a_80d8,
    0x0041_1c38,
    0x0041_2f58,
    0x0041_3ac8,
    0x0041_27a8,
    0x0041_65a8,
    0x0041_66f4,
    0x0041_6810,
    0x0041_7648,
    0x0041_78a8,
    0x0041_78b0,
    0x0041_7ab8,
    0x0041_aa88,
    0x0041_ad80,
    0x0041_8958,
    0x0041_ff40,
    0x0042_00f0,
    0x0041_ea18,
    0x0042_0378,
    SKIP_WHITESPACE_HEAD,
    NEXT_SECTION_HEAD,
    SECTION_NAME_HEAD,
    0x002a_6d78,
    0x002a_7040,
];
const SKIP_WHITESPACE_HEAD: u32 = 0x002a_7940;
const NEXT_SECTION_HEAD: u32 = 0x002a_7b48;
const SECTION_NAME_HEAD: u32 = 0x002a_7b80;
pub(crate) const PARSER_HEADS: [u32; 3] =
    [SKIP_WHITESPACE_HEAD, NEXT_SECTION_HEAD, SECTION_NAME_HEAD];

/// The game's texts and tables: `sscanf` finds its way with them.
pub(crate) fn game_data(c: &mut Cpu) {
    library_data(c);
    parser_words(c);
}

pub(crate) fn library_data(c: &mut Cpu) {
    const RANGE: Range<usize> = 0x0045_0000..0x004a_4bf4;
    static DATA: OnceLock<Vec<u8>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let mut image = difftest::fresh();
        elf_image(&mut image);
        image.bus.ram[RANGE].to_vec()
    });
    c.bus.ram[RANGE].copy_from_slice(data);
    // The library's state, and its files set up (the first use of the C library's files does
    // that, which the game has done by then).
    difftest::c_library(c);
    const REENT: u32 = 0x0045_4658;
    const FILES_SET_UP: u32 = 0x38;
    c.bus.write32(REENT + FILES_SET_UP, 1);
}

/// Grammar tokens, format strings and section names used by the test files.
/// Use the same vocabulary as the configuration readers.
pub(crate) fn parser_words(c: &mut Cpu) {
    for (at, key) in [
        (0x0048_28c0, "BASEPATH"),
        (0x0048_28d0, "SPUBOARD"),
        (0x0048_28e0, "MOUNTAIN"),
        (0x0048_28f0, "TRANSPORT"),
        (0x0048_2930, "CHARACTER"),
        (0x0048_2940, "COLLISION"),
        (0x0048_2950, "ARCADESFX"),
        (0x0048_2960, "ARCADESPEECH"),
        (0x0048_3118, "ANTICIPATE%d"),
        (0x0048_3128, "ATTACK%d"),
        (0x0048_3138, "MAXBEND%d"),
        (0x0048_32d8, "%sheaders.big"),
        (0x0048_32e8, "%slanghead.big"),
        (0x0048_3470, "CATEGORY"),
        (0x0048_3480, "PATHDATA"),
        (0x0048_3490, "LOOPDATA"),
        (0x0048_34a0, "BeatsPerMeasure"),
        (0x0048_34b0, "MeasuresPerBar"),
        (0x0048_34c0, "PhrasesPerBank"),
        (0x0048_34d0, "BeatsPerPhrase"),
        (0x0048_34e0, "PhraseAlign"),
        (0x0048_34f0, "DelayCount"),
        (0x0048_3500, "DelayFeedback"),
        (0x0048_3510, "DelayTime"),
        (0x0048_3520, "DelayLevel"),
        (0x0048_3530, "Pathlevel"),
        (0x0048_3540, "Asynclevel"),
        (0x0048_3550, "SEDVALUE"),
        (0x0048_3560, "DUCKTOLOOPS"),
        (0x004a_3570, "GLOBAL"),
        (0x004a_3578, "FE"),
        (0x004a_3580, "MAIN"),
        (0x004a_3588, "%s%s%s"),
        (0x004a_3590, "data/"),
        (0x004a_35a0, "WORLD"),
        (0x004a_35a8, ""),
        (0x004a_35b0, "BOARD"),
        (0x004a_35b8, "CROWD"),
        (0x004a_35c0, "AUX"),
        (0x004a_35c8, "TRICKY"),
        (0x004a_35d0, "LAND"),
        (0x004a_35d8, "MUSIC"),
        (0x004a_35e0, "DJ"),
        (0x004a_35e8, "PA"),
        (0x004a_35f0, "AMBIENT"),
        (0x004a_35f8, "TIME"),
        (0x004a_3608, "SONG"),
        (0x004a_36e0, "%s%s"),
        (0x004a_3708, "TRICK%d"),
        (0x004a_3710, "FALL%d"),
        (0x004a_3718, "DECAY%d"),
        (0x004a_3720, "]"),
        (0x004a_3728, "\""),
        (0x004a_3730, "%f"),
        (0x004a_3738, "%d"),
        (0x004a_3740, "="),
        (0x004a_37c8, "BIGFILE"),
        (0x004a_37d0, "BANK"),
        (0x004a_37f0, "TITLE"),
        (0x004a_37f8, "ARTIST"),
        (0x004a_3800, "ALBUM"),
        (0x004a_3808, "ADDTOFE"),
        (0x004a_3810, "MUSDATA"),
        (0x004a_3818, "BPM"),
        (0x004a_3820, "LOWPASS"),
        (0x004a_3828, "PREVIEW"),
        (0x004a_3830, "SONGBIG"),
    ] {
        difftest::put_c_str(c, at, key);
    }
}

/// The next loads get `files`, each into its buffer. Behind a file is no NUL yet. What closes one
/// of them last may leave `v0` alone.
pub(crate) fn files(s: &mut Script, files: Vec<Vec<u8>>) {
    let sizes: Vec<u64> = files.iter().map(|file| file.len() as u64).collect();
    s.answers(PATH_SIZE, &sizes);
    let mut loaded = files;
    loaded.retain(|file| !file.is_empty());
    s.effect(LOAD, move |c, n| {
        let at = c.g[A1][0] as u32;
        for (at, &byte) in (at..).zip(loaded[n as usize].iter().chain(b"\"")) {
            c.bus.write8(at, byte);
        }
    });
    record_numbers(s);
    s.compare_kept_v0();
}

/// The game's functions that make a number of a text must get the right one, and find its length in
/// `v0`.
pub(crate) fn record_numbers(s: &mut Script) {
    for number in [ATOF, STRTOL] {
        s.effect(number, |c, _| {
            crate::audio_fakes::record_text(c, c.g[A0][0] as u32);
            record([c.g[V0][0] as u32]);
        });
    }
}

/// A random answer of the allocator with `buffer` in its low half.
pub(crate) fn buffer(r: &mut Rng, buffer: u32) -> u64 {
    pick(r, &[sx(buffer), sx(buffer), 7 << 32 | u64::from(buffer)])
}

/// A configuration file with random blanks and comments.
pub(crate) struct Text<'a> {
    pub r: &'a mut Rng,
    pub text: Vec<u8>,
}

impl<'a> Text<'a> {
    pub(crate) fn new(r: &'a mut Rng) -> Self {
        let mut text = Self { r, text: vec![] };
        text.gap();
        text
    }

    fn blanks(&mut self) {
        let blanks: &[u8] = pick(self.r, &[b"", b"", b" ", b"\t  ", b"\r\n "]);
        self.text.extend(blanks);
    }

    fn gap(&mut self) {
        const GAPS: [&[u8]; 6] = [
            b"",
            b"",
            b"\r\n",
            b"# [NO] = \"\r\n",
            b";x\n\t",
            b"\n#\r\n;;\n",
        ];
        let gap = pick(self.r, &GAPS);
        self.text.extend(gap);
    }

    pub(crate) fn section(&mut self, name: &str) {
        self.text.extend(format!("[{name}]").as_bytes());
        self.line_end();
    }

    fn line_end(&mut self) {
        let end: &[u8] = pick(self.r, &[b"\r\n", b"\n", b" # end\n", b" "]);
        self.text.extend(end);
        self.gap();
    }

    fn key(&mut self, name: &str) {
        let name = if self.r.next_u32() % 4 == 0 {
            name.to_ascii_lowercase()
        } else {
            name.to_string()
        };
        self.text.extend(name.as_bytes());
        // The word ends at a blank only.
        self.text.push(b' ');
        self.blanks();
    }

    /// `name = value`.
    pub(crate) fn number(&mut self, name: &str, value: &str) {
        self.key(name);
        self.text.push(b'=');
        self.blanks();
        self.text.extend(value.as_bytes());
        // Who skips the section takes the rest of the line for a comment.
        if value.contains('#') {
            self.text.push(b'\n');
        }
        self.line_end();
    }

    /// `name = "value"`, with a value of `length` letters. A bracket among them would hide the
    /// sections behind it from the game.
    pub(crate) fn quoted(&mut self, name: &str, length: usize) {
        let letters = (0..length).map(|_| pick(self.r, b"ab#=\\. ") as char);
        let value: String = letters.collect();
        self.number(name, &format!("\"{value}\""));
    }

    /// `name value`, without the `=`.
    pub(crate) fn broken(&mut self, name: &str) {
        self.key(name);
        self.text.extend(b"12 x ");
        self.line_end();
    }
}

/// Texts that `sscanf` finds a number in.
pub(crate) const NUMBERS: [&str; 14] = [
    "0",
    "7",
    "-12",
    "+5",
    "100",
    "3.25",
    "12abc",
    "0x10",
    "4.",
    "1e3",
    "2e+",
    "6e",
    "1.5.2",
    "123456789012345678901234567890",
];

/// The files in the disc's folder `DATA/CONFIG`, with their names. None without a disc image,
/// which the test then says.
pub(crate) fn disc_files() -> Option<Vec<(String, Vec<u8>)>> {
    const FOLDER: &str = "/DATA/CONFIG/";
    let Some(image) = ssx3_core::config::var_os("SSX3_ISO") else {
        eprintln!("SKIPPED: no disc image; set SSX3_ISO to read the game's configuration files");
        return None;
    };
    let mut disc = Disc::open(image.as_ref()).expect("the disc image that SSX3_ISO names");
    let mut files = disc.files().expect("the disc's directories");
    files.retain(|file| file.path.starts_with(FOLDER) && file.path.ends_with(".INF"));
    let read = files.into_iter().map(|file| {
        let mut data = disc.read_vec(file.sector, file.size.div_ceil(SECTOR as u32));
        data.truncate(file.size as usize);
        (file.path[FOLDER.len()..].to_string(), data)
    });
    Some(read.collect())
}

/// The disc's file `name`.
pub(crate) fn disc_file(name: &str) -> Option<Vec<u8>> {
    static FILES: OnceLock<Option<Vec<(String, Vec<u8>)>>> = OnceLock::new();
    let files = FILES.get_or_init(disc_files).as_ref()?;
    let file = files.iter().find(|(file, _)| file == name);
    Some(file.expect("a file of the disc").1.clone())
}
