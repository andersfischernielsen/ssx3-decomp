//! What a speech instance reads from the speech's configuration file: its stream file, and the
//! archives with its events and banks (`SpeechInstance_LoadSpeechInf`, `SpeechInstance_LoadEvents`).
//!
//! The parser and the texts it gives are Rust values. A path or a name is lent to the function that
//! takes it (`scratch::lend`), cut to the game's buffer. When a key has no value, the game uses the
//! one before it, and so does this; before the first one it uses what its stack happens to hold,
//! and here nothing is called.
//!
//! The speech instance stays in guest memory, and calls to other game functions go by address. The
//! functions keep the game's event checks at loop heads.

use crate::abi::{arg, arg64};
use crate::bankmonitor_7::SPEECH_BANK_NAME_SIZE;
use crate::call::Unwound;
use crate::guest_call::{call_words, gp_word, loop_head, put_bytes, return_to, text_at};
use crate::ini_parser::{IniParser, cut};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::ealib::big_find_entry_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const MEM_FREE: u32 = 0x0025_23a8;
const STREAM_ARRAY_SET_STREAM_FILE: u32 = 0x002a_ab98;
const SPEECH_INSTANCE_ADD_BANK: u32 = 0x002b_0348;
const SPCH_ADD_EVENT_TABLE: u32 = 0x003d_66c0;
const EA_FILE_LOAD_FILE: u32 = 0x003e_1908;
const BIG_FILE_GET_ENTRY_DATA: u32 = 0x003e_2df0;
const BIG_FILE_GET_ENTRY_COUNT: u32 = 0x003e_2ee0;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` words: the path of the speech's configuration file, and the speech system, whose first word
/// is its streams.
const GP_SPEECH_PATH: u32 = 0x6c0;
const GP_SPEECH_SYSTEM: u32 = 0x6c4;

/// `SpeechInstance`: its stream, the directory of its files, and how many sections it has loaded.
/// Each has a table of events, whether that is a file of its own, and two archives.
const STREAM: u32 = 0x4;
const BASE_PATH: u32 = 0x6c;
const BASE_PATH_SIZE: usize = 0x60;
const EVENTS: u32 = 0xcc;
const EVENTS_ARE_A_FILE: u32 = 0xd0;
const LOADED: u32 = 0xec;
const ARCHIVES: u32 = 0x8d4;

const EVENT_FILE: &[u8] = b"eventdat\\events.evt";

/// The files of a section.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Archive {
    /// The events and the speech that is the same in every language.
    Headers,
    /// The rest of the speech.
    Language,
}

/// `bool SpeechInstance_LoadEvents(SpeechInstance*, int headers, char* path, int instance)`
/// (0x2afd40): load the archive at `path`, add the event table in it, and all its other files as
/// banks. Without the archive the event table is a file of its own. False when there is none.
/// The path of the event table replaces the one at `path`, but for a loaded language archive.
/// `instance` is the index that the event table is for.
fn load_events(c: &mut Cpu, speech: u64, archive: Archive, path: u64, instance: u64) -> R<bool> {
    const DIRECTORY_HEAD: u32 = 0x002a_fe08;
    const BANK_HEAD: u32 = 0x002a_ff10;
    const BANK_NAME_HEAD: u32 = 0x002a_ffa0;
    const EXTENSION: usize = ".big".len();
    let at = speech as u32;
    let path_at = path as u32;
    let archives = at.wrapping_add(match archive {
        Archive::Headers => ARCHIVES,
        Archive::Language => ARCHIVES + 4,
    });
    let [events, events_are_a_file] =
        [EVENTS, EVENTS_ARE_A_FILE].map(|table| at.wrapping_add(table));
    // The section's entry of a table.
    let entry = |c: &mut Cpu, table: u32| {
        let loaded = c.lw(at.wrapping_add(LOADED)) as u32;
        table.wrapping_add(loaded << 3)
    };
    // Writes the path of the event table, and returns its length.
    let put_event_path = |c: &mut Cpu| {
        let mut event_path = text_at(c, at.wrapping_add(BASE_PATH), usize::MAX);
        event_path.extend(EVENT_FILE);
        put_bytes(c, path_at, &event_path);
        event_path.len()
    };
    let file = call_words(c, EA_FILE_LOAD_FILE, &[path, 0])?;
    let archive_at = entry(c, archives);
    c.sw(archive_at, file);
    if file as u32 == 0 {
        put_event_path(c);
        let file = call_words(c, EA_FILE_LOAD_FILE, &[path, 0])?;
        let events_at = entry(c, events);
        c.sw(events_at, file);
        if file as u32 == 0 {
            return Ok(false);
        }
        let flag_at = entry(c, events_are_a_file);
        c.sw(flag_at, 1);
        let table = c.lw(events_at);
        call_words(c, SPCH_ADD_EVENT_TABLE, &[table, instance])?;
        return Ok(true);
    }

    // The paths in the archive start with the part of the directory up to a bar.
    let mut directory = b"|".to_vec();
    if archive == Archive::Headers {
        let length = put_event_path(c) as u32;
        let mut name = path;
        directory.clear();
        for i in 0..length {
            if c.lbu(path_at.wrapping_add(i)) as u8 == b'|' {
                name = sx(path_at.wrapping_add(i + 1));
                directory = text_at(c, path_at, i as usize + 1);
                break;
            }
            loop_head(c, DIRECTORY_HEAD);
        }

        let archive_at = entry(c, archives);
        let find = [c.lw(archive_at), name];
        let table = call_words(c, BIG_FILE_GET_ENTRY_DATA, &find)?;
        let events_at = entry(c, events);
        c.sw(events_at, table);
        let flag_at = entry(c, events_are_a_file);
        c.sw(flag_at, 0);
        if table as u32 == 0 {
            let archive_at = entry(c, archives);
            let file = c.lw(archive_at);
            call_words(c, MEM_FREE, &[file])?;
            let archive_at = entry(c, archives);
            c.sw(archive_at, 0);
            return Ok(false);
        }
        call_words(c, SPCH_ADD_EVENT_TABLE, &[sx(table as u32), instance])?;
    }

    let archive_at = entry(c, archives);
    let file = c.lw(archive_at);
    let entries = call_words(c, BIG_FILE_GET_ENTRY_COUNT, &[file])? as i64;
    for i in 0..entries {
        // The game picks the archive's place before its event check.
        let archive_at = entry(c, archives);
        if i != 0 {
            loop_head(c, BANK_HEAD);
        }
        let file = c.lw(archive_at) as u32;
        let found = big_find_entry_value(c, file, 0, i as u32)?;
        let archive_at = entry(c, archives);
        let data = (c.lw(archive_at) as u32).wrapping_add(found.offset);
        let events_at = entry(c, events);
        if data == c.lw(events_at) as u32 {
            continue;
        }
        let bank = [&directory[..], &text_at(c, found.name, usize::MAX)].concat();
        let mut name = 0;
        let mut bank = &bank[..];
        if let Some(length) = bank.len().checked_sub(EXTENSION) {
            bank = &bank[..length];
            let slash = bank.iter().rposition(|&letter| letter == b'\\');
            name = slash.map_or(0, |slash| slash + 1);
            for _ in name..length {
                loop_head(c, BANK_NAME_HEAD);
            }
        }
        let bank = cut(bank, SPEECH_BANK_NAME_SIZE);
        let name = name.min(bank.len()) as u32;
        lend(c, SPEECH_BANK_NAME_SIZE as u32, |c, bank_path| {
            put_bytes(c, bank_path, bank);
            let name = bank_path.wrapping_add(name);
            let bank = [speech, sx(bank_path), sx(name), sx(data)];
            call_words(c, SPEECH_INSTANCE_ADD_BANK, &bank)
        })?;
    }
    Ok(true)
}

/// `void SpeechInstance_LoadSpeechInf(SpeechInstance*, int instance, const char* section, bool
/// language)` (0x2b0088): read `section` of the speech's configuration file: set the stream file,
/// and load the archives of each directory, those of the language too if asked to, and each bank.
fn load_speech_inf(c: &mut Cpu, speech: u64, instance: u64, section: u32, language: u32) -> R<()> {
    const KEY_HEAD: u32 = 0x002b_0100;
    /// The sizes of the game's buffers for the path of an archive and the stream file.
    const ARCHIVE_PATH_SIZE: u32 = 0x100;
    const STREAM_FILE_SIZE: usize = 0x40;
    /// A bank's path and its name are lent together, the name this far after the path.
    const BANK_NAME: u32 = 0x40;
    let at = speech as u32;
    let base_path = at.wrapping_add(BASE_PATH);
    let loaded = at.wrapping_add(LOADED);
    let path = gp_word(c, GP_SPEECH_PATH);
    let mut file = IniParser::open(c, path)?;
    let section = text_at(c, section, usize::MAX);
    // What the game has in `v0` when it closes the file.
    let mut left = 0;
    if file.find_section_prefix(c, &section) {
        file.skip_section_headers(c);
        left = 1;
        let mut stream_file = None;
        let mut bank = None;
        while !file.at_section_end(c) {
            loop_head(c, KEY_HEAD);
            file.read_token(c);
            // The value that is read becomes the last word, which the next key is compared to.
            if file.token_is("BIGFILE") {
                stream_file = file.text(c, "BIGFILE", STREAM_FILE_SIZE).or(stream_file);
                if let Some(stream_file) = &stream_file {
                    lend(c, STREAM_FILE_SIZE as u32, |c, lent| {
                        put_bytes(c, lent, stream_file);
                        let system = gp_word(c, GP_SPEECH_SYSTEM) as u32;
                        let stream = [c.lw(system), c.lw(at.wrapping_add(STREAM)), sx(lent)];
                        call_words(c, STREAM_ARRAY_SET_STREAM_FILE, &stream)
                    })?;
                }
            }
            if file.token_is("BASEPATH") {
                if let Some(base) = file.text(c, "BASEPATH", BASE_PATH_SIZE) {
                    put_bytes(c, base_path, &base);
                }
                // Whether the archive of the headers is missing.
                let missing = lend(c, ARCHIVE_PATH_SIZE, |c, archive_path| -> R<bool> {
                    let in_base_path = |c: &mut Cpu, name: &[u8]| {
                        let path = [&text_at(c, base_path, usize::MAX), name].concat();
                        put_bytes(c, archive_path, &path);
                    };
                    let archive = sx(archive_path);
                    in_base_path(c, b"headers.big");
                    if !load_events(c, speech, Archive::Headers, archive, instance)? {
                        return Ok(true);
                    }
                    if language != 0 {
                        in_base_path(c, b"langhead.big");
                        load_events(c, speech, Archive::Language, archive, instance)?;
                    }
                    Ok(false)
                })?;
                if missing {
                    left = sx(language);
                    break;
                }
                let sections = c.lw(loaded).wrapping_add(1);
                c.sw(loaded, sections);
            }
            if file.token_is("BANK") {
                bank = file.text(c, "BANK", SPEECH_BANK_NAME_SIZE).or(bank);
                if let Some(bank) = &bank {
                    let path = [&text_at(c, base_path, usize::MAX), &bank[..]].concat();
                    lend(c, 2 * BANK_NAME, |c, path_at| {
                        let name_at = path_at.wrapping_add(BANK_NAME);
                        put_bytes(c, path_at, cut(&path, SPEECH_BANK_NAME_SIZE));
                        put_bytes(c, name_at, bank);
                        let bank = [speech, sx(path_at), sx(name_at), 0];
                        call_words(c, SPEECH_INSTANCE_ADD_BANK, &bank)
                    })?;
                }
            }
        }
    }
    file.close(c, left)
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_load_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let archive = match arg64(c, 1) {
        0 => Archive::Language,
        _ => Archive::Headers,
    };
    let (speech, path, instance) = (arg64(c, 0), arg64(c, 2), arg64(c, 3));
    if let Ok(loaded) = load_events(c, speech, archive, path, instance) {
        c.g[V0][0] = loaded.into();
        return_to(c, ra);
    }
}

fn a_load_speech_inf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (speech, instance) = (arg64(c, 0), arg64(c, 1));
    let (section, language) = (arg(c, 2), arg(c, 3));
    if load_speech_inf(c, speech, instance, section, language).is_ok() {
        return_to(c, ra);
    }
}

/// The replacements of this file: (address, adapter, name).
/// SpeechInstance_LoadSpeechInf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_speech_inf(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b0088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_speech_inf)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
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
        let (speech, instance) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let (section, language) = (x2, x3);
        if load_speech_inf(c, speech, instance, section, language).is_ok() {
            return_to(c, ra);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_fd40, a_load_events, "SpeechInstance_LoadEvents"),
    (
        0x002b_0088,
        a_load_speech_inf,
        "SpeechInstance_LoadSpeechInf",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_fakes::record_text;
    use crate::config_fakes::{self, FREE, LOAD, NEW, PARSER, PATH_SIZE, Text, buffer, disc_file};
    use crate::difftest::{GAME_GP, Rng, fill};
    use crate::driver_fakes::{
        BASE, Row, Script, check_folded, pick, pointer, rand64, record, run_alone, saw,
    };

    const SPEECH: u32 = BASE + 0x1000;
    /// The path that is lent to `load_events`, and a section's name.
    const PATH: u32 = BASE + 0x2000;
    const SECTION: u32 = BASE + 0x2200;
    /// Two speech systems, as far as their streams.
    const SYSTEMS: [u32; 2] = [BASE + 0x2300, BASE + 0x2310];
    /// Two archives, and a file with events.
    const FILES: [u32; 2] = [BASE + 0x4000, BASE + 0x4800];
    const EVENT_TABLE: u32 = BASE + 0x5000;
    const TEXT: u32 = BASE + 0x8000;

    /// The bases that the speech may have: with and without a bar.
    const BASES: [&str; 6] = [
        "",
        "speech.big|",
        "data\\speech.big|us\\",
        "a|b|c",
        "data\\",
        "|",
    ];

    /// An archive at `at` with a file for each of `names`. The offsets are small.
    fn archive(c: &mut Cpu, r: &mut Rng, at: u32, names: &[&str]) {
        for (at, letter) in (at..).zip(*b"BIGF") {
            c.bus.write8(at, letter);
        }
        let mut entry = at + 0x10;
        for name in names {
            let offset = 0x400 + 0x10 * (r.next_u32() % 4);
            let size = r.next_u32() >> 4;
            let fields = [offset.to_be_bytes(), size.to_be_bytes()].concat();
            for (at, byte) in (entry..).zip(fields) {
                c.bus.write8(at, byte);
            }
            put_bytes(c, entry + 8, name.as_bytes());
            entry += 8 + name.len() as u32 + 1;
        }
        c.bus.write32(at + 0xc, (entry - at).swap_bytes());
    }

    const NAMES: [&str; 8] = [
        "abc",
        ".big",
        "x.big",
        "\\.big",
        "us\\rider.big",
        "a\\b\\announcer.big",
        "nothing",
        // With the longest directory, as long as the bank has room for.
        "a_name_as_long_as_the_bank_has_room_for_it_.big",
    ];

    /// A speech instance, archives for it, and answers about files. One load in four fails.
    fn speech(c: &mut Cpu, r: &mut Rng, s: &mut Script, base: &str) {
        config_fakes::game_data(c);
        fill(c, r, SPEECH, 0x1000 / 4);
        for file in FILES {
            let names: Vec<&str> = (0..3).map(|_| pick(r, &NAMES)).collect();
            archive(c, r, file, &names);
        }
        put_bytes(c, SPEECH + BASE_PATH, base.as_bytes());
        // What a call that changes the count may lead to.
        for entry in 0..8 {
            for table in [ARCHIVES, ARCHIVES + 4] {
                c.bus.write32(SPEECH + table + 8 * entry, pick(r, &FILES));
            }
        }
        for entry in 0..4 {
            let table = pick(r, &[FILES[0] + 0x400, FILES[1] + 0x410]);
            c.bus.write32(SPEECH + EVENTS + 8 * entry, table);
        }
        let loads: Vec<u64> = (0..12)
            .map(|_| {
                let file = pick(r, &FILES);
                pick(r, &[0, sx(file), sx(file), 1 << 32 | u64::from(file)])
            })
            .collect();
        s.answers(EA_FILE_LOAD_FILE, &loads);
        let tables: Vec<u64> = (0..12)
            .map(|_| {
                let file = pick(r, &FILES) + 0x400 + 0x10 * (r.next_u32() % 4);
                pick(r, &[0, sx(file), sx(file), sx(file)])
            })
            .collect();
        s.answers(BIG_FILE_GET_ENTRY_DATA, &tables);
        let counts: Vec<u64> = (0..12).map(|_| pick(r, &[0, 1, 2, 3, u64::MAX])).collect();
        s.answers(BIG_FILE_GET_ENTRY_COUNT, &counts);
        for (target, path) in [
            (EA_FILE_LOAD_FILE, A0),
            (BIG_FILE_GET_ENTRY_DATA, A1),
            (STREAM_ARRAY_SET_STREAM_FILE, A2),
        ] {
            s.effect(target, move |c, _| record_text(c, c.g[path][0] as u32));
        }
        s.effect(SPEECH_INSTANCE_ADD_BANK, |c, _| {
            record_text(c, c.g[A1][0] as u32);
            record_text(c, c.g[A2][0] as u32);
        });
    }

    /// Events between two banks change how many sections are loaded, and one in the search for the
    /// directory changes a letter of the path.
    fn change_in_events(r: &mut Rng, s: &mut Script) {
        const BEFORE_A_LETTER: u32 = 0x002a_fe08;
        const BEFORE_A_BANK: u32 = 0x002a_ff10;
        let first = r.next_u32() % 3;
        let (event, at, letter) = (r.next_u32() % 4, PATH + r.next_u32() % 6, pick(r, b"|||\0"));
        s.on_event(move |c, n| {
            if c.pc == BEFORE_A_BANK {
                c.bus.write32(SPEECH + LOADED, (first + n) % 3);
            } else if c.pc == BEFORE_A_LETTER && n == event {
                c.bus.write8(at, letter);
            }
        });
    }

    /// The format of the event table's path, which the game's `sprintf` reads.
    const EVENT_PATH_FORMAT: u32 = 0x0048_32c0;

    fn events_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let base = pick(r, &BASES);
        speech(c, r, s, base);
        // The synthetic image has hash bytes there: the directory, then the typed code's file.
        let format = format!("%s{}", std::str::from_utf8(EVENT_FILE).expect("a name"));
        crate::difftest::put_c_str(c, EVENT_PATH_FORMAT, &format);
        c.bus.write32(SPEECH + LOADED, r.next_u32() % 3);
        let headers = seed % 3 != 0;
        // A file of its own with the events.
        if seed % 8 < 3 {
            let events = pick(r, &[0, sx(EVENT_TABLE)]);
            s.answers(EA_FILE_LOAD_FILE, &[0, events]);
        }
        let (at, value) = pick(
            r,
            &[
                (SPEECH + LOADED, 0),
                (SPEECH + LOADED, 1),
                (SPEECH + LOADED, 2),
                (SPEECH + EVENTS, FILES[0] + 0x400),
            ],
        );
        s.store_at(r.next_u32() % 6, at, value);
        change_in_events(r, s);
        saw(headers.into());
        c.g[A0][0] = pointer(r, SPEECH);
        c.g[A1][0] = if headers {
            pick(r, &[1, 1 << 32, u64::MAX])
        } else {
            0
        };
        c.g[A2][0] = pointer(r, PATH);
        c.g[A3][0] = rand64(r);
    }

    const LOAD_EVENTS: Row = Row {
        entry: 0x002a_fd40,
        table: TYPED,
        seeds: 800,
        unwind_seeds: 80,
        fixture: events_fixture,
        exits: &[
            (&[EA_FILE_LOAD_FILE, EA_FILE_LOAD_FILE], Some(0)),
            (
                &[EA_FILE_LOAD_FILE, EA_FILE_LOAD_FILE, SPCH_ADD_EVENT_TABLE],
                Some(1),
            ),
            (
                &[EA_FILE_LOAD_FILE, BIG_FILE_GET_ENTRY_DATA, MEM_FREE],
                Some(0),
            ),
            (&[EA_FILE_LOAD_FILE, BIG_FILE_GET_ENTRY_COUNT], Some(1)),
            (
                &[
                    EA_FILE_LOAD_FILE,
                    BIG_FILE_GET_ENTRY_DATA,
                    SPCH_ADD_EVENT_TABLE,
                    BIG_FILE_GET_ENTRY_COUNT,
                    SPEECH_INSTANCE_ADD_BANK,
                    SPEECH_INSTANCE_ADD_BANK,
                    SPEECH_INSTANCE_ADD_BANK,
                ],
                Some(1),
            ),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn load_events_boundary() {
        check_folded(LOAD_EVENTS, TEXTS, &[0, 1]);
    }

    /// `strlen` and `strncpy`.
    const TEXTS: &[u32] = &[0x0041_6810, 0x0041_6ce0];

    /// The game writes a path that is too long past its place in the bank, and looks for the
    /// extension of one that is too short before it.
    #[test]
    fn cuts_the_path_of_a_bank_in_an_archive() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            speech(c, r, s, "x|");
            c.bus.write32(SPEECH + LOADED, 0);
            let long = "n".repeat(0x70) + ".big";
            let far = "n".repeat(0x40) + "\\bank.big";
            archive(c, r, FILES[0], &[&long, "ab", "a", &far]);
            s.answers(EA_FILE_LOAD_FILE, &[sx(FILES[0])]);
            s.answers(BIG_FILE_GET_ENTRY_DATA, &[sx(EVENT_TABLE)]);
            s.answers(BIG_FILE_GET_ENTRY_COUNT, &[4]);
            c.g[A0][0] = sx(SPEECH);
            c.g[A1][0] = seed.into();
            c.g[A2][0] = sx(PATH);
        }
        let run = run_alone(
            Row {
                fixture,
                ..LOAD_EVENTS
            },
            1,
        );
        let long = "x|".to_string() + &"n".repeat(57);
        let banks = [&long, &long, "", "", "x|a", "x|a", &long, ""];
        let words = |text: &&str| text.bytes().map(u32::from).collect::<Vec<_>>();
        assert_eq!(
            run.records[2..],
            banks.iter().map(words).collect::<Vec<_>>()
        );
    }

    /// The speech's configuration, with at most three directories in a section.
    fn configuration(r: &mut Rng) -> Vec<u8> {
        let mut t = Text::new(r);
        t.section("OTHER");
        t.quoted("BIGFILE", 4);
        for name in ["RACE_1", "FE", "RACE"] {
            if t.r.next_u32() % 3 == 0 {
                continue;
            }
            t.section(name);
            if t.r.next_u32() % 4 == 0 {
                t.section("SHARED");
            }
            t.quoted("BIGFILE", 5);
            for _ in 0..t.r.next_u32() % 4 {
                match t.r.next_u32() % 8 {
                    0 => t.quoted("BIGFILE", STREAM_FILE_LONGEST),
                    1 => t.broken("BIGFILE"),
                    2 => t.broken("BASEPATH"),
                    3 => t.quoted("OTHER", 5),
                    // The value is the next key.
                    4 => t.number("BIGFILE", "\"BASEPATH\""),
                    5 => {
                        let base = pick(t.r, &BASES);
                        t.number("BASEPATH", &format!("\"{base}\""));
                    }
                    _ => {
                        let length = pick(t.r, &[0, 1, 20, 40]);
                        t.quoted("BASEPATH", length);
                    }
                }
            }
        }
        t.text
    }

    const STREAM_FILE_LONGEST: usize = 0x3f;

    fn system(c: &mut Cpu, r: &mut Rng, s: &mut Script, text: Vec<u8>) {
        for system in SYSTEMS {
            c.bus.write32(system, r.next_u32());
        }
        c.bus.write32(GAME_GP + GP_SPEECH_SYSTEM, SYSTEMS[0]);
        c.bus.write32(GAME_GP + GP_SPEECH_PATH, r.next_u32());
        config_fakes::files(s, vec![text]);
        let text = buffer(r, TEXT);
        s.always(NEW, text);
    }

    fn configuration_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let base = pick(r, &BASES);
        speech(c, r, s, base);
        c.bus.write32(SPEECH + LOADED, 0);
        let text = if seed % 16 == 0 {
            vec![]
        } else {
            configuration(r)
        };
        system(c, r, s, text);
        put_bytes(
            c,
            SECTION,
            pick(r, &["RACE", "RACE_1_X", "FE", "race"]).as_bytes(),
        );
        s.store_at(r.next_u32() % 12, GAME_GP + GP_SPEECH_SYSTEM, SYSTEMS[1]);
        change_in_events(r, s);
        let language = pick(r, &[0, 1, 1, 1 << 32]);
        saw(u64::from(language as u32 != 0));
        c.g[A0][0] = pointer(r, SPEECH);
        c.g[A1][0] = rand64(r);
        c.g[A2][0] = pointer(r, SECTION);
        c.g[A3][0] = language;
    }

    const LOAD_CONFIGURATION: Row = Row {
        entry: 0x002b_0088,
        table: TYPED,
        seeds: 800,
        unwind_seeds: 60,
        fixture: configuration_fixture,
        exits: &[
            (&[PATH_SIZE], Some(0)),
            (&[PATH_SIZE, NEW, LOAD, FREE], Some(0)),
            (
                &[PATH_SIZE, NEW, LOAD, STREAM_ARRAY_SET_STREAM_FILE, FREE],
                Some(0),
            ),
        ],
        kept: &[],
        watch: &[],
    };

    const FOLDED: [u32; PARSER.len() + 6] = {
        let more = [
            0x002a_fd40,
            0x0041_6810,
            0x0041_6ce0,
            0x002a_fe08,
            0x002a_ff10,
            0x002a_ffa0,
        ];
        let mut all = [0; PARSER.len() + 6];
        let mut i = 0;
        while i < all.len() {
            all[i] = if i < PARSER.len() {
                PARSER[i]
            } else {
                more[i - PARSER.len()]
            };
            i += 1;
        }
        all
    };

    #[test]
    fn load_speech_inf_boundary() {
        check_folded(LOAD_CONFIGURATION, &FOLDED, &[0, 1]);
    }

    /// Where the name of a bank is lent after its path.
    const BANK_NAME_OFFSET: u32 = 0x40;

    /// The game passes what its stack holds for the name of a bank, and for a file before the
    /// first one.
    #[test]
    fn adds_the_bank_that_the_file_names() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            speech(c, r, s, &"d".repeat(0x10));
            s.effect(SPEECH_INSTANCE_ADD_BANK, |c, _| {
                let [path, name, data] = [A1, A2, A3].map(|r| c.g[r][0] as u32);
                record_text(c, path);
                record_text(c, name);
                let stack = c.g[SP][0] as u32;
                record([path - stack, name - stack, data]);
            });
            let long = "b".repeat(0x70);
            let text = format!(
                "[RACE] BIGFILE 1 BANK 2 BANK = \"a\" BANK 3 BIGFILE = \"s\" BIGFILE 4 BANK = \"{long}\""
            );
            system(c, r, s, text.into_bytes());
            put_bytes(c, SECTION, b"RACE");
            c.g[A0][0] = sx(SPEECH);
            c.g[A2][0] = sx(SECTION);
        }
        let run = run_alone(
            Row {
                fixture,
                ..LOAD_CONFIGURATION
            },
            0,
        );
        let words = |text: String| text.bytes().map(u32::from).collect::<Vec<_>>();
        let letters = |letter: &str, count| words(letter.repeat(count));
        let lent = vec![0, BANK_NAME_OFFSET, 0];
        let path = words("d".repeat(0x10) + "a");
        let bank = [path, letters("a", 1), lent.clone()];
        let long_path = words("d".repeat(0x10) + &"b".repeat(43));
        let long = [long_path, letters("b", 59), lent];
        let file = [letters("s", 1), letters("s", 1)];
        assert_eq!(
            run.records,
            [&bank[..], &bank[..], &file[..], &long[..]].concat()
        );
    }

    /// The name of a bank that the real loader makes from the path `lent`, and where its base name
    /// begins.
    fn loaded_bank(lent: &str) -> (Vec<u8>, u32) {
        const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
        const SPEECH_BANK_CTOR: u32 = 0x002a_f8e0;
        const STRCPY: u32 = 0x0041_66f4;
        const STRRCHR: u32 = 0x0041_acc0;
        const BANK: u32 = BASE + 0x6000;
        const NAME: u32 = BANK + 4;
        const BASE_NAME: u32 = BANK + 0x40;
        thread_local! {
            static LENT: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
        }
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let lent = LENT.with(|lent| lent.borrow().clone());
            config_fakes::game_data(c);
            // SpeechBank_Load formats the header path even when the data is already present.
            crate::difftest::put_c_str(c, 0x004a_37c0, "%s.hdr");
            fill(c, r, BANK, 0x40);
            put_bytes(c, TEXT, lent.as_bytes());
            s.always(MEM_MAN_ALLOC, sx(BANK));
            s.always(SPEECH_BANK_CTOR, sx(BANK));
            s.effect(STRCPY, |c, _| {
                let text = text_at(c, c.g[A1][0] as u32, usize::MAX);
                put_bytes(c, c.g[A0][0] as u32, &text);
            });
            let slash = lent.rfind('\\').map_or(0, |at| sx(NAME + at as u32));
            s.always(STRRCHR, slash);
            c.g[A0][0] = sx(TEXT);
            c.g[A2][0] = sx(EVENT_TABLE);
        }
        LENT.with(|place| *place.borrow_mut() = lent.to_string());
        let mut run = run_alone(
            Row {
                entry: 0x002a_f960,
                table: crate::bankmonitor_7::TYPED,
                fixture,
                ..LOAD_EVENTS
            },
            0,
        );
        assert_eq!(run.calls.last(), Some(&STRRCHR), "the loader halts");
        let name = text_at(&mut run.c, NAME, usize::MAX);
        (name, run.c.bus.read32(BASE_NAME) - NAME)
    }

    /// In both ways to a bank its path, here of `length` letters, fits the bank.
    #[test]
    fn the_real_loader_takes_the_path_of_a_bank() {
        const DIRECTORY: &str = "x|us\\";
        fn record_bank(s: &mut Script) {
            s.effect(SPEECH_INSTANCE_ADD_BANK, |c, _| {
                record_text(c, c.g[A1][0] as u32);
            });
        }
        fn in_archive(c: &mut Cpu, r: &mut Rng, s: &mut Script, length: u32) {
            speech(c, r, s, "x|");
            c.bus.write32(SPEECH + LOADED, 0);
            let file = "n".repeat(length as usize - DIRECTORY.len());
            archive(c, r, FILES[0], &[&format!("us\\{file}.big")]);
            s.answers(EA_FILE_LOAD_FILE, &[sx(FILES[0])]);
            s.answers(BIG_FILE_GET_ENTRY_DATA, &[sx(EVENT_TABLE)]);
            s.answers(BIG_FILE_GET_ENTRY_COUNT, &[1]);
            record_bank(s);
            c.g[A0][0] = sx(SPEECH);
            c.g[A1][0] = 1;
            c.g[A2][0] = sx(PATH);
        }
        fn in_configuration(c: &mut Cpu, r: &mut Rng, s: &mut Script, length: u32) {
            speech(c, r, s, DIRECTORY);
            let file = "n".repeat(length as usize - DIRECTORY.len());
            let text = format!("[RACE] BANK = \"{file}\"");
            system(c, r, s, text.into_bytes());
            record_bank(s);
            put_bytes(c, SECTION, b"RACE");
            c.g[A0][0] = sx(SPEECH);
            c.g[A2][0] = sx(SECTION);
        }
        let archive = Row {
            fixture: in_archive,
            ..LOAD_EVENTS
        };
        let configuration = Row {
            fixture: in_configuration,
            ..LOAD_CONFIGURATION
        };
        for (length, held) in [(58, 58), (59, 59), (60, 59), (76, 59)] {
            let path = &(DIRECTORY.to_string() + &"n".repeat(80))[..held];
            for row in [archive, configuration] {
                let records = run_alone(row, length).records;
                let lent: Vec<u8> = records
                    .last()
                    .expect("a bank")
                    .iter()
                    .map(|&b| b as u8)
                    .collect();
                assert_eq!(lent, path.as_bytes(), "{length}");
                let name = (lent, DIRECTORY.len() as u32);
                assert_eq!(loaded_bank(path), name, "{length}");
            }
        }
    }

    /// The game writes them past their places.
    #[test]
    fn cuts_the_stream_file_and_the_directory() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            speech(c, r, s, "");
            let long = "l".repeat(0x70);
            let text = format!("[RACE] BIGFILE = \"{long}\" BASEPATH = \"{long}\"");
            system(c, r, s, text.into_bytes());
            s.answers(EA_FILE_LOAD_FILE, &[0, 0]);
            put_bytes(c, SECTION, b"RACE");
            c.g[A0][0] = sx(SPEECH);
            c.g[A2][0] = sx(SECTION);
        }
        let row = Row {
            fixture,
            ..LOAD_CONFIGURATION
        };
        let [file, directory] = [0x3f, 0x5f].map(|length| "l".repeat(length));
        let texts = [
            file,
            directory.clone() + "headers.big",
            directory + "eventdat\\events.evt",
        ];
        let words = |text: &String| text.bytes().map(u32::from).collect::<Vec<_>>();
        assert_eq!(
            run_alone(row, 0).records,
            texts.iter().map(words).collect::<Vec<_>>()
        );
    }

    /// The real file.
    #[test]
    fn reads_the_file_of_the_disc_as_the_game_does() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let text = disc_file("SPEECH.INF").expect("a disc");
            speech(c, r, s, "");
            c.bus.write32(SPEECH + LOADED, 0);
            let sections = String::from_utf8_lossy(&text).into_owned();
            let names: Vec<&str> = sections
                .split('[')
                .skip(1)
                .filter_map(|rest| rest.split(']').next())
                .collect();
            put_bytes(c, SECTION, names[seed as usize % names.len()].as_bytes());
            system(c, r, s, text);
            c.g[A0][0] = sx(SPEECH);
            c.g[A2][0] = sx(SECTION);
            c.g[A3][0] = (seed / 2 % 2).into();
        }
        if config_fakes::disc_files().is_none() {
            return;
        }
        let row = Row {
            fixture,
            seeds: 32,
            unwind_seeds: 2,
            exits: &[],
            ..LOAD_CONFIGURATION
        };
        check_folded(row, &FOLDED, &[]);
    }
}
