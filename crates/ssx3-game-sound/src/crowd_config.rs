//! The sounds of the crowd, from `CROWD.INF`: for each of three reactions the files for a trick, a
//! fall and the wait before a trick, and how its pitch changes.
//!
//! The crowd's record stays in guest memory, and calls to other game functions go by address. The
//! parser is a Rust value. The name of a sound file is lent on the stack, where the game has it,
//! and cut to the game's buffer. When a key has no name, the game uses the one before it, and so
//! does this; before the first one it uses what its stack happens to hold, and here no file is
//! added. The functions keep the game's stack depth around their calls and its event checks at
//! loop heads. Floats: copied, not worked with.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::guest_call::{call_words, loop_head, put_bytes, return_to, text_at, with_stack};
use crate::ini_parser::IniParser;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const ADD_SAMPLE_FILE: u32 = 0x002a_4c28;
const FREE_SAMPLE_LIST: u32 = 0x002a_4cf8;
const INIT_INSTANCE: u32 = 0x002a_4d68;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

/// "CrowdInstances", for the allocator.
const INSTANCES_NAME: u32 = 0x0048_3108;

// --- `CrowdAudio` fields. ----------------------------------------------------------------------

#[cfg(test)]
const INSTANCES: u32 = 0x18;
/// The three reactions, `REACTION_SIZE` bytes each: lists of files, then floats.
const REACTIONS: u32 = 3;
const REACTION_SIZE: u32 = 0x54;
const TRICK_FILES: u32 = 0x1c;
const FALL_FILES: u32 = 0x34;
const ANTICIPATE_FILES: u32 = 0x4c;
/// The floats of a reaction (`crowd_data[i].attack`, `.decay`, `.max_bend`): the offsets name them
/// in the key table and the tests; the values live in the typed audio system.
const ATTACK: u32 = 0x64;
const DECAY: u32 = 0x68;
const MAX_BEND: u32 = 0x6c;

/// One crowd in the array at `INSTANCES`, which starts with the number of them.
const INSTANCE_SIZE: u32 = 0x190;
const ARRAY_HEADER: u32 = 0x10;

/// Where in the crowd's record field `field` of a reaction is.
fn reaction_field(crowd: u32, reaction: u32, field: u32) -> u32 {
    let offset = reaction.wrapping_mul(REACTION_SIZE).wrapping_add(field);
    crowd.wrapping_add(offset)
}

/// Set a float of a reaction (`ATTACK`, `DECAY` or `MAX_BEND`) of the crowd record at `crowd`, from
/// its bits (copied, not worked with).
fn set_reaction_float(c: &mut Cpu, crowd: u32, reaction: u32, field: u32, bits: u32) {
    let value = f32::from_bits(bits);
    with_audio(c, crowd, |a| {
        let data = &mut a.crowd_data[reaction as usize];
        match field {
            ATTACK => data.attack = value,
            DECAY => data.decay = value,
            _ => data.max_bend = value,
        }
    });
}

/// `void CrowdAudio_Load(CrowdAudio*, const char* path, const char* section, int count, int
/// voices)` (0x2a6d78): make `count` crowds, and read their sounds from the section `GLOBAL` and
/// then from `section`.
pub(crate) fn crowd_audio_load(
    c: &mut Cpu,
    crowd: u64,
    path: u64,
    section: &[u8],
    count: u64,
    voices: u32,
) -> R<()> {
    const FRAME: u32 = 0x8c0;
    const INIT_HEAD: u32 = 0x002a_6df8;
    const CLEAR_HEAD: u32 = 0x002a_6e30;
    const VOICES_HEAD: u32 = 0x002a_6e80;
    let at = crowd as u32;
    with_stack(c, FRAME, |c| {
        let size = (count as u32).wrapping_mul(INSTANCE_SIZE);
        with_audio(c, at, |a| a.crowd_num_instances = count as i32);
        let size = sx(size.wrapping_add(ARRAY_HEADER));
        let array = [size, INSTANCES_NAME.into(), 0, 0];
        let array = call_words(c, OPERATOR_NEW_NAMED, &array)? as u32;
        c.sw(array, count);
        let first = array.wrapping_add(ARRAY_HEADER);
        for i in 0..count as u32 {
            if i != 0 {
                loop_head(c, INIT_HEAD);
            }
            let instance = first.wrapping_add(i.wrapping_mul(INSTANCE_SIZE));
            call_words(c, INIT_INSTANCE, &[sx(instance)])?;
        }
        with_audio(c, at, |a| a.crowd_instances = first);

        for reaction in 0..REACTIONS {
            if reaction != 0 {
                loop_head(c, CLEAR_HEAD);
            }
            for field in [ATTACK, DECAY, MAX_BEND] {
                set_reaction_float(c, at, reaction, field, 0);
            }
            for field in [ANTICIPATE_FILES, FALL_FILES, TRICK_FILES] {
                let files = sx(reaction_field(at, reaction, field));
                c.lend_at(&[files as u32], |c| {
                    call_words(c, FREE_SAMPLE_LIST, &[files])
                })?;
            }
        }
        for i in 0..count as u32 {
            if i != 0 {
                loop_head(c, VOICES_HEAD);
            }
            let instances = read_audio(c, at, |a| a.crowd_instances);
            let instance = instances.wrapping_add(i.wrapping_mul(INSTANCE_SIZE));
            c.object::<crate::sound_state::CrowdInstance>(instance)
                .handle = voices;
        }

        let mut file = IniParser::open(c, path)?;
        let mut found = false;
        for section in [b"GLOBAL", section] {
            file.rewind(c);
            found = file.find_section(c, section);
            if found {
                crowd_audio_parse_config(c, at, &mut file)?;
            }
        }
        file.close(c, found.into())
    })
}

/// What a key of a reaction sets.
#[derive(Clone, Copy)]
enum Setting {
    /// Adds a sound file to the list in this field.
    File(u32),
    /// Sets this field to a number.
    Number(u32),
}

/// `void CrowdAudio_ParseConfig(CrowdAudio*, IniParser*)` (0x2a7040): read the reactions' sounds
/// from the rest of a section. The keys end in the number of the reaction, from 1.
pub(crate) fn crowd_audio_parse_config(c: &mut Cpu, crowd: u32, file: &mut IniParser) -> R<()> {
    use Setting::{File, Number};
    const FRAME: u32 = 0x4a0;
    const NAME_SIZE: usize = 0x200;
    const KEY_HEAD: u32 = 0x002a_713c;
    /// Where the game goes on once a key is not the first of a reaction's.
    const NOT_TRICK_HEAD: u32 = 0x002a_7158;
    /// The keys, in the order in which the game tries them, each with the loop head that it goes
    /// back to, if it does.
    const KEYS: [(&str, Setting, Option<u32>); 6] = [
        ("TRICK", File(TRICK_FILES), None),
        ("FALL", File(FALL_FILES), Some(0x002a_7080)),
        ("ANTICIPATE", File(ANTICIPATE_FILES), Some(0x002a_70b0)),
        ("ATTACK", Number(ATTACK), Some(0x002a_70e0)),
        ("DECAY", Number(DECAY), Some(0x002a_7100)),
        ("MAXBEND", Number(MAX_BEND), Some(0x002a_7120)),
    ];
    with_stack(c, FRAME, |c| {
        let mut name = None;
        while !file.at_section_end(c) {
            loop_head(c, KEY_HEAD);
            file.read_token(c);
            let mut found = None;
            'reactions: for reaction in 0..REACTIONS {
                for (key, setting, head) in KEYS {
                    let key = format!("{key}{}", reaction + 1);
                    if file.token_is(&key) {
                        if let Some(head) = head {
                            loop_head(c, head);
                        }
                        found = Some((key, reaction, setting));
                        break 'reactions;
                    }
                    if head.is_none() {
                        loop_head(c, NOT_TRICK_HEAD);
                    }
                }
            }
            match found {
                Some((key, reaction, File(field))) => {
                    let read = file.text(c, &key, NAME_SIZE);
                    let is_new = read.is_some();
                    name = read.or(name);
                    if let Some(name) = &name {
                        let at = c.g[SP][0];
                        put_bytes(c, at as u32, name);
                        let files = sx(reaction_field(crowd, reaction, field));
                        // What the game has there, should the call leave it.
                        c.g[V0][0] = match field {
                            TRICK_FILES => is_new.into(),
                            _ => (reaction * REACTION_SIZE).into(),
                        };
                        c.lend_at(&[files as u32], |c| {
                            call_words(c, ADD_SAMPLE_FILE, &[files, at, 0])
                        })?;
                    }
                }
                Some((key, reaction, Number(field))) => {
                    if let Some(number) = file.float(c, &key)? {
                        set_reaction_float(c, crowd, reaction, field, number);
                    }
                }
                None => {}
            }
        }
        Ok(())
    })
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_crowd_audio_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let section = text_at(c, arg(c, 2), usize::MAX);
    let [crowd, path, count] = [0, 1, 3].map(|i| arg64(c, i));
    let voices = arg(c, 4);
    if crowd_audio_load(c, crowd, sx(path as u32), &section, count, voices).is_ok() {
        return_to(c, ra);
    }
}

fn a_crowd_audio_parse_config(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let record = arg(c, 1);
    let mut file = IniParser::from_record(c, record);
    if crowd_audio_parse_config(c, arg(c, 0), &mut file).is_ok() {
        // The game's last question, whether the section ends here.
        c.g[V0][0] = 1;
        return_to(c, ra);
    }
}

/// The functions of this file that the game can call by address.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_6d78, a_crowd_audio_load, "CrowdAudio_Load"),
    (
        0x002a_7040,
        a_crowd_audio_parse_config,
        "CrowdAudio_ParseConfig",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_fakes::record_text;
    use crate::config_fakes::{
        self, ATOF, FREE, LOAD, NEW, NUMBERS, PARSER, PATH_SIZE, Text, buffer, disc_file,
    };
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{
        BASE, OBJECT, Returns, Row, Script, check_folded, pick, pointer, rand64, record, run_alone,
        saw,
    };
    use crate::ssx3_ee::s08::*;
    use std::ops::Range;

    const FILE_TEXT: u32 = BASE + 0x8000;
    const ARRAY: u32 = BASE + 0x2000;
    const SECTION: u32 = BASE + 0x1800;
    const PATH: u32 = BASE + 0x1900;
    /// A parser's record.
    const RECORD: Range<u32> = DATA + 0x10_0000..DATA + 0x10_0810;

    const KEYS: [&str; 6] = ["TRICK", "FALL", "ANTICIPATE", "ATTACK", "DECAY", "MAXBEND"];

    fn crowd(c: &mut Cpu, r: &mut Rng, s: &mut Script, text: Vec<u8>) {
        config_fakes::library_data(c);
        fill(c, r, BASE + 0x1000, 0xf000 / 4);
        config_fakes::files(s, vec![text]);
        s.effect(ADD_SAMPLE_FILE, |c, _| record_text(c, c.g[A1][0] as u32));
        c.g[A0][0] = pointer(r, OBJECT);
    }

    /// Keys of a section. The first with a file has a name, so that the game has one for those
    /// without.
    fn keys(t: &mut Text) {
        const NAME_LONGEST: usize = 0x1ff;
        let mut named = false;
        for _ in 0..t.r.next_u32() % 9 {
            let key = pick(t.r, &KEYS);
            let reaction = pick(t.r, &["1", "2", "3", "3", "4", "", "0"]);
            let name = format!("{key}{reaction}");
            let is_file = KEYS[..3].contains(&key);
            if t.r.next_u32() % 6 == 0 && (named || !is_file) {
                t.broken(&name);
            } else if is_file {
                let length = pick(t.r, &[0, 1, 9, 31, NAME_LONGEST]);
                t.quoted(&name, length);
                named |= ["1", "2", "3"].contains(&reaction);
            } else {
                let number = pick(t.r, &NUMBERS);
                t.number(&name, number);
            }
        }
    }

    fn load_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let mut t = Text::new(r);
        for _ in 0..t.r.next_u32() % 5 {
            let name = pick(t.r, &["GLOBAL", "WORLD", "world", "OTHER"]);
            t.section(name);
            keys(&mut t);
        }
        let text = if seed % 16 == 0 { vec![] } else { t.text };
        crowd(c, r, s, text);
        config_fakes::parser_words(c);
        let text = buffer(r, FILE_TEXT);
        s.answers(NEW, &[sx(ARRAY), text]);
        put_bytes(c, SECTION, b"WORLD");
        let count = u64::from(seed % 4);
        saw(count);
        c.g[A1][0] = pointer(r, PATH);
        c.g[A2][0] = pointer(r, SECTION);
        c.g[A3][0] = count;
        c.g[T0][0] = rand64(r);
        // An event may put the crowds elsewhere.
        let at = r.next_u32() % 8;
        s.on_event(move |c, n| {
            if n == at {
                c.bus.write32(OBJECT + INSTANCES, ARRAY + 0x40);
            }
        });
    }

    const LOAD_CROWD: Row = Row {
        entry: 0x002a_6d78,
        old: f_002a6d78__generated,
        table: TYPED,
        returns: Returns::Word,
        seeds: 400,
        unwind_seeds: 60,
        fixture: load_fixture,
        exits: &[
            (
                &[
                    NEW,
                    INIT_INSTANCE,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    PATH_SIZE,
                    NEW,
                    LOAD,
                    ADD_SAMPLE_FILE,
                    FREE,
                ],
                Some(0),
            ),
            (
                &[
                    NEW,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    FREE_SAMPLE_LIST,
                    PATH_SIZE,
                ],
                Some(0),
            ),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn crowd_audio_load_boundary() {
        check_folded(LOAD_CROWD, PARSER, &[0, 1, 2, 3]);
    }

    /// A record at the start of `text`. Calls and events must find it as the game has it then.
    fn parse(c: &mut Cpu, r: &mut Rng, s: &mut Script, text: Vec<u8>) {
        fill(c, r, RECORD.start, RECORD.len() as u32 / 4);
        crowd(c, r, s, vec![]);
        for (target, text) in [(ADD_SAMPLE_FILE, A1), (ATOF, A0)] {
            s.effect(target, move |c, _| {
                record_text(c, c.g[text][0] as u32);
                let words: Vec<u32> = RECORD.step_by(4).map(|at| c.bus.read32(at)).collect();
                record(words);
            });
        }
        s.on_event(|c, _| record([c.bus.read32(RECORD.start + 8)]));
        put_bytes(c, FILE_TEXT, &text);
        let words = [text.len() as u32, FILE_TEXT, FILE_TEXT, 0];
        for (at, word) in RECORD.step_by(4).zip(words) {
            c.bus.write32(at, word);
        }
        c.g[A1][0] = pointer(r, RECORD.start);
    }

    fn parse_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
        let mut t = Text::new(r);
        keys(&mut t);
        if t.r.next_u32() % 2 == 0 {
            t.section("NEXT");
        }
        let text = t.text;
        parse(c, r, s, text);
        config_fakes::parser_words(c);
    }

    const PARSE: Row = Row {
        entry: 0x002a_7040,
        old: f_002a7040__generated,
        fixture: parse_fixture,
        exits: &[(&[], Some(1)), (&[ADD_SAMPLE_FILE], Some(1))],
        watch: &[RECORD],
        ..LOAD_CROWD
    };

    #[test]
    fn crowd_audio_parse_config_boundary() {
        check_folded(PARSE, PARSER, &[]);
    }

    #[test]
    fn a_section_without_keys_leaves_the_last_word() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let text = pick(
                r,
                &["", " \r\n", "[NEXT]", "# TRICK1\n[NEXT] TRICK1 = \"a\""],
            );
            parse(c, r, s, text.into());
            let word = pick(r, &["", "W", "a longer word"]);
            put_bytes(c, RECORD.start + 0xc, word.as_bytes());
        }
        let row = Row {
            fixture,
            seeds: 40,
            unwind_seeds: 0,
            exits: &[(&[], Some(1))],
            ..PARSE
        };
        check_folded(row, PARSER, &[]);
    }

    #[test]
    fn adds_no_file_without_a_name() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let text = "TRICK1 5 DECAY1 = none FALL2 = \"NAME\" TRICK3 5";
            let text = text.replace("NAME", &"n".repeat(0x210));
            parse(c, r, s, text.into_bytes());
            c.bus.write32(OBJECT + DECAY, 77);
        }
        let mut run = run_alone(Row { fixture, ..PARSE }, 0);
        let name = vec![u32::from(b'n'); 0x1ff];
        // Each name with the parser's record behind it.
        assert_eq!(run.records.len(), 4);
        assert_eq!([&run.records[0], &run.records[2]], [&name, &name]);
        assert_eq!(run.c.bus.read32(OBJECT + DECAY), 77);
        assert_eq!(text_at(&mut run.c, RECORD.start + 0xc, 20), b"TRICK3");
    }

    #[test]
    fn reads_the_file_of_the_disc_as_the_game_does() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            load_fixture(c, r, s, seed);
            config_fakes::files(s, vec![disc_file("CROWD.INF").expect("a disc")]);
        }
        if config_fakes::disc_files().is_none() {
            return;
        }
        let row = Row {
            fixture,
            seeds: 32,
            unwind_seeds: 2,
            exits: &[],
            ..LOAD_CROWD
        };
        check_folded(row, PARSER, &[0, 1, 2, 3]);
    }
}
