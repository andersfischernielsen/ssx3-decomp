//! The music player's constructor (`MusicPlayer_ctor`), which reads the songs from the music's
//! configuration file (`MUSIC.INF`).
//!
//! The parser and the values it gives are Rust values. When a key has no value, the game uses the
//! one that it read before into the same place on its stack, and so does this; before the first one
//! it uses what its stack happens to hold, and here the song keeps what its constructor has set.
//! A text that is too long for its field is cut to it.
//!
//! The music player and the settings of the songs stay in guest memory, and calls to other game
//! functions go by address. The function keeps the game's event checks at loop heads, and lends
//! the game's frame for the copies of method tables whose addresses objects keep. Floats: only
//! the beats per minute, as the parser gives them.

use crate::abi::arg64;
use crate::call::Unwound;
use crate::guest_call::{call_words, gp_word, loop_head, put_bytes, return_to};
use crate::ini_parser::{IniParser, cut};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{MUSIC_SYS, SsxAudio, read_audio_base, with_audio_base};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SND_BANK_MAN_CTOR: u32 = 0x0028_b9b8;
const STREAM_ARRAY_CTOR: u32 = 0x002a_a490;
const SOUND_MANAGER_REF_CTOR: u32 = 0x002a_de88;
const SONG_CONFIGURATION_CTOR: u32 = 0x002b_1a98;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` words: the path of the music's configuration file, and the music player.
const GP_MUSIC_PATH: u32 = 0x6f8;
const GP_MUSIC_PLAYER: u32 = 0x6fc;

/// `MusicPlayer` (`cMusicSys`): `_vb$10cStreamSys`, the virtual-base word of its stream system.
const STREAMS: u32 = 0x0;
/// `mSongConfig`: a song's settings, one word each.
const SONG_SETTINGS: u32 = 0x4;
const BASE_PATH: u32 = 0x104;
const BASE_PATH_SIZE: usize = 0x20;
const SONG_NAMES: u32 = 0x124;
const SONG_NAME_SIZE: usize = 11;
#[cfg(test)]
const SONG_COUNT: u32 = 0x3e4;
#[cfg(test)]
const FRONT_END_SONG_COUNT: u32 = 0x3ec;
#[cfg(test)]
const ENABLED_SONGS: u32 = 0x3f8;
/// Whether each song is in each category (`mCategory`, at `0x420` of the player), and how many.
const CATEGORIES: u32 = 0x420;
const CATEGORY_COUNT: u32 = 5;
/// The texts that the player sees, each with room for [`SHOWN_TEXT_SIZE`].
const TITLES: u32 = 0x934;
const ARTISTS: u32 = 0x2234;
const ALBUMS: u32 = 0x3b34;
const SHOWN_TEXT_SIZE: usize = 100;
const METHODS: u32 = 0x5440;
const MAX_SONGS: u32 = 64;

/// `MusicPlayer`: the objects it shares with others when it is part of a larger one, in a
/// complete player: the sound system, the bank manager, the play options' `_vb$9cSoundSys` word
/// (`BANKS + BANKS_SOUND`) and the stream system (whose first word is its `_vb$12cBankManager`).
const SOUND: u32 = 0x5448;
const BANKS: u32 = 0x5450;
const SOUND_POINTER: u32 = 0x5628;
const STREAM_ARRAY: u32 = 0x5f20;
/// The vptrs of the shared objects, and the play options' `_vb$9cSoundSys` word after the bank
/// manager.
const SOUND_METHODS: u32 = 0x4;
const BANKS_METHODS: u32 = 0x1d4;
const BANKS_SOUND: u32 = 0x1d8;
const BANKS_LOADER_METHODS: u32 = 0xab0;

const MUSIC_PLAYER_METHODS: u32 = 0x0048_38f8;
const SOUND_METHOD_TABLE: u32 = 0x0048_3928;
const BANKS_METHOD_TABLE: u32 = 0x0048_3948;
const LOADER_METHOD_TABLE: u32 = 0x0048_3b48;
/// Where a table of methods has the distance from the shared object to the whole one.
const METHOD_TABLE_DISTANCE: u32 = 0x8;

const PATH_BUFFER_NAME: u32 = 0x0048_3448;
const SETTINGS_NAME: u32 = 0x0048_3458;

/// `SongConfiguration`.
const SETTINGS_SIZE: u32 = 0xac;
const PATH_FILE: u32 = 0x0;
const MUSIC_FILE: u32 = 0x20;
const LOOP_FILE_COUNT: u32 = 0x40;
const LOOP_FILES: u32 = 0x44;
const FILE_NAME_SIZE: usize = 0x20;
const BEATS_PER_MINUTE: u32 = 0x90;
/// The keys with a whole number, and the fields they set.
const NUMBERS: [(&str, u32); 16] = [
    ("BeatsPerMeasure", 0x64),
    ("MeasuresPerBar", 0x68),
    ("PhrasesPerBank", 0x6c),
    ("BeatsPerPhrase", 0x70),
    ("PhraseAlign", 0x74),
    ("DelayCount", 0x78),
    ("DelayFeedback", 0x7c),
    ("DelayTime", 0x80),
    ("DelayLevel", 0x84),
    ("Pathlevel", 0x88),
    ("Asynclevel", 0x8c),
    ("SEDVALUE", 0x98),
    ("LOWPASS", 0x9c),
    ("DUCKTOLOOPS", 0x94),
    ("PREVIEW", 0xa0),
    ("SONGBIG", 0xa4),
];

/// A music player in guest memory.
#[derive(Clone, Copy)]
struct Player(u32);

impl Player {
    fn field(self, offset: u32) -> u32 {
        self.0.wrapping_add(offset)
    }

    /// The sound bank object that this one shares, through two virtual-base words (the stream
    /// system's, then its bank manager's).
    fn banks(self, c: &mut Cpu) -> u32 {
        let streams = vbase(c, self.field(STREAMS));
        vbase(c, streams)
    }

    /// The sound object that this one shares (the play options' virtual-base word).
    fn sound(self, c: &mut Cpu) -> u32 {
        let banks = self.banks(c);
        vbase(c, banks.wrapping_add(BANKS_SOUND))
    }

    /// Read the music system around the player.
    fn read<R>(self, c: &mut Cpu, f: impl FnOnce(&SsxAudio) -> R) -> R {
        read_audio_base(c, self.0, MUSIC_SYS, f)
    }

    /// Change the music system around the player.
    fn with<R>(self, c: &mut Cpu, f: impl FnOnce(&mut SsxAudio) -> R) -> R {
        with_audio_base(c, self.0, MUSIC_SYS, f)
    }

    /// `mNumSongs`: the song that is being read.
    fn song(self, c: &mut Cpu) -> u32 {
        self.read(c, |a| a.music_num_songs as u32)
    }

    /// The entry of the song that is being read in a table of text with entries of `size` bytes.
    fn song_entry(self, c: &mut Cpu, table: u32, size: u32) -> u32 {
        let song = self.song(c);
        self.field(table).wrapping_add(song.wrapping_mul(size))
    }

    /// The settings of the song that is being read.
    fn settings(self, c: &mut Cpu) -> u32 {
        let song = self.song(c);
        if song < MAX_SONGS {
            self.read(c, |a| a.music_song_config[song as usize])
        } else {
            // A song past the table is read as the old body did, from the bytes after it.
            c.lw(self.field(SONG_SETTINGS).wrapping_add(song.wrapping_mul(4))) as u32
        }
    }

    /// `mSongConfig[song] = settings`.
    fn set_settings(self, c: &mut Cpu, settings: u32) {
        let song = self.song(c);
        if song < MAX_SONGS {
            self.with(c, |a| a.music_song_config[song as usize] = settings);
        } else {
            c.sw(
                self.field(SONG_SETTINGS).wrapping_add(song.wrapping_mul(4)),
                settings.into(),
            );
        }
    }

    /// `mCategory[song][category] = 1`, `category` a signed index into the song's row; a place
    /// outside the array is written as the old body did, into the bytes around it.
    fn set_category(self, c: &mut Cpu, category: u32) {
        let song = self.song(c);
        let flat = i64::from(song as i32) * i64::from(CATEGORY_COUNT) + i64::from(category as i32);
        let cells = i64::from(MAX_SONGS * CATEGORY_COUNT);
        if (0..cells).contains(&flat) {
            let (row, cell) = (flat / 5, flat % 5);
            self.with(c, |a| a.music_category[row as usize][cell as usize] = 1);
        } else {
            let at = self
                .field(CATEGORIES)
                .wrapping_add((flat as u32).wrapping_shl(2));
            c.sw(at, 1);
        }
    }

    fn add_song(self, c: &mut Cpu) {
        self.with(c, |a| a.music_num_songs = a.music_num_songs.wrapping_add(1));
    }

    fn add_front_end_song(self, c: &mut Cpu) {
        self.with(c, |a| {
            a.music_num_fe_songs = a.music_num_fe_songs.wrapping_add(1)
        });
    }
}

/// `MusicPlayer* MusicPlayer_ctor(MusicPlayer*, bool complete, int banks, int streams, void* heap)`
/// (0x2b28c0): make the objects that the player shares if it is the `complete` object, clear it,
/// and read the songs with their settings.
fn music_player_ctor(
    c: &mut Cpu,
    player: u64,
    complete: bool,
    banks: u64,
    streams: u64,
    heap: u64,
) -> R<()> {
    // The game's frame, for the copies of method tables whose addresses the shared objects keep
    // (at its offsets).
    const FRAME: u32 = 0x940;
    const PATH_BUFFER_SIZE: u64 = 0x6400;
    let this = Player(player as u32);
    lend(c, FRAME, |c, frame| {
        if complete {
            // The virtual-base words of a complete player (before any adoption).
            let shared = this.field(BANKS);
            let array = this.field(STREAM_ARRAY);
            set_vbase(c, array, shared);
            set_vbase(c, this.field(STREAMS), array);
            let sound = this.field(SOUND);
            set_vbase(c, this.field(SOUND_POINTER), sound);
            call_words(c, SOUND_MANAGER_REF_CTOR, &[sx(sound), heap])?;
            let shared = sx(vbase(c, array));
            call_words(c, SND_BANK_MAN_CTOR, &[shared, 0, banks, heap])?;
            let array = sx(vbase(c, this.field(STREAMS)));
            call_words(c, STREAM_ARRAY_CTOR, &[array, 0, banks, streams, heap])?;
        }
        let sound = this.sound(c);
        c.sw(sound.wrapping_add(SOUND_METHODS), SOUND_METHOD_TABLE.into());
        let shared = this.banks(c);
        c.sw(
            shared.wrapping_add(BANKS_LOADER_METHODS),
            LOADER_METHOD_TABLE.into(),
        );
        let shared = this.banks(c);
        c.sw(
            shared.wrapping_add(BANKS_METHODS),
            BANKS_METHOD_TABLE.into(),
        );
        if !complete {
            use_own_method_tables(c, this, frame);
        }

        this.with(c, |a| {
            a.music_num_songs = 0;
            a.music_num_active_songs = 0;
            a.music_num_fe_songs = 0;
            a.music_current_song_num = 0;
            a.music_song_instance = 0;
            a.music_song_playing = 0;
            a.music_mpf_file_handle = 0;
            a.music_shortcut = 0;
        });
        c.sw(this.field(METHODS), MUSIC_PLAYER_METHODS.into());
        this.with(c, |a| a.music_active_map = 0);
        let global = (c.g[GP][0] as u32).wrapping_add(GP_MUSIC_PLAYER);
        c.sw(global, player);
        let buffer = [PATH_BUFFER_SIZE, PATH_BUFFER_NAME.into(), 0, 0];
        let buffer = call_words(c, OPERATOR_NEW_NAMED, &buffer)?;
        this.with(c, |a| a.music_mpf_file = buffer as u32);
        clear_songs(c, this);
        read_songs(c, this)
    })
}

/// When the player is a part of a larger object, that one's constructor has made the shared
/// objects, and they are somewhere else in it. Until it sets their methods, they get copies of the
/// tables in this function's lent `frame`, with the right distance to the player.
fn use_own_method_tables(c: &mut Cpu, this: Player, frame: u32) {
    const SOUND_TABLE: (u32, u32) = (0x0, 0x20);
    const BANKS_TABLE: (u32, u32) = (0x20, 0x38);
    let stack = frame;
    let copy = |c: &mut Cpu, table: u32, (offset, size): (u32, u32)| {
        let to = stack.wrapping_add(offset);
        for at in (0..size).step_by(8) {
            let word = c.ld(table.wrapping_add(at));
            c.sd(to.wrapping_add(at), word);
        }
        to
    };
    let correct = |c: &mut Cpu, table: u32, shared: u32, usual: u32| {
        let moved = this.0.wrapping_sub(shared.wrapping_sub(usual));
        let at = table.wrapping_add(METHOD_TABLE_DISTANCE);
        let distance = (c.lhu(at) as u32).wrapping_add(moved);
        c.sh(at, distance.into());
    };
    let table = copy(c, SOUND_METHOD_TABLE, SOUND_TABLE);
    let sound = this.sound(c);
    c.sw(sound.wrapping_add(SOUND_METHODS), table.into());
    let sound = this.sound(c);
    correct(c, table, sound, SOUND);

    let table = copy(c, BANKS_METHOD_TABLE, BANKS_TABLE);
    let shared = this.banks(c);
    c.sw(shared.wrapping_add(BANKS_METHODS), table.into());
    let shared = this.banks(c);
    correct(c, table, shared, BANKS);
}

/// No song is in a category or has a text yet.
fn clear_songs(c: &mut Cpu, this: Player) {
    const CATEGORY_HEAD: u32 = 0x002b_2ac8;
    const SONG_HEAD: u32 = 0x002b_2ab8;
    const CATEGORY_SIZE_HEAD: u32 = 0x002b_2b00;
    const TEXTS_HEAD: u32 = 0x002b_2b30;
    let clear = |c: &mut Cpu, set: &dyn Fn(&mut SsxAudio, usize), head: u32| {
        for i in (0..CATEGORY_COUNT).rev() {
            this.with(c, |a| set(a, i as usize));
            if i != 0 {
                loop_head(c, head);
            }
        }
    };
    for song in 0..MAX_SONGS {
        if song != 0 {
            loop_head(c, SONG_HEAD);
        }
        let row = song as usize;
        clear(
            c,
            &|a: &mut SsxAudio, i: usize| a.music_category[row][i] = 0,
            CATEGORY_HEAD,
        );
    }
    clear(
        c,
        &|a: &mut SsxAudio, i: usize| a.music_category_count[i] = 0,
        CATEGORY_SIZE_HEAD,
    );
    for song in 0..MAX_SONGS {
        if song != 0 {
            loop_head(c, TEXTS_HEAD);
        }
        for texts in [TITLES, ARTISTS, ALBUMS] {
            c.sb(this.field(texts + SHOWN_TEXT_SIZE as u32 * song), 0);
        }
    }
}

/// Read the directory of the songs, and then each section as a song.
fn read_songs(c: &mut Cpu, this: Player) -> R<()> {
    const GLOBAL_HEAD: u32 = 0x002b_2b88;
    const SONG_HEAD: u32 = 0x002b_2bd0;
    let path = gp_word(c, GP_MUSIC_PATH);
    let mut file = IniParser::open(c, path)?;
    if file.find_section(c, b"GLOBAL") {
        while !file.at_section_end(c) {
            loop_head(c, GLOBAL_HEAD);
            file.read_token(c);
            if let Some(base) = file.text(c, "BASEPATH", BASE_PATH_SIZE) {
                put_bytes(c, this.field(BASE_PATH), &base);
            }
        }
    }
    file.rewind(c);
    this.with(c, |a| {
        a.music_num_songs = 0;
        a.music_num_fe_songs = 0;
    });

    let mut last = LastValues::default();
    while this.read(c, |a| i64::from(a.music_num_songs)) < MAX_SONGS.into() && file.next_section(c)
    {
        loop_head(c, SONG_HEAD);
        if file.token_is("GLOBAL") {
            continue;
        }
        this.with(c, |a| {
            let song = i64::from(a.music_num_songs) as u64;
            a.music_active_map |= 1 << (song & 63);
        });
        let name = this.song_entry(c, SONG_NAMES, SONG_NAME_SIZE as u32);
        put_bytes(c, name, cut(file.token(), SONG_NAME_SIZE));
        let settings = [SETTINGS_SIZE.into(), SETTINGS_NAME.into(), 0, 0];
        let settings = call_words(c, EA_MEM_ALLOC_NAMED, &settings)?;
        let settings = call_words(c, SONG_CONFIGURATION_CTOR, &[settings])?;
        this.set_settings(c, settings as u32);
        read_song(c, this, &mut file, &mut last)?;
        this.add_song(c);
    }
    file.close(c, 0)
}

/// The values read last, which a key without one gets, also in the next song. Each is one place on
/// the game's stack.
#[derive(Default)]
struct LastValues {
    in_front_end: Option<u32>,
    category: Option<u32>,
    file: Option<Vec<u8>>,
    number: Option<u32>,
    beats_per_minute: Option<u32>,
}

/// Read the keys of a song.
fn read_song(c: &mut Cpu, this: Player, file: &mut IniParser, last: &mut LastValues) -> R<()> {
    const KEY_HEAD: u32 = 0x002b_2c48;
    while !file.at_section_end(c) {
        loop_head(c, KEY_HEAD);
        file.read_token(c);
        let is = |name: &&(&str, u32)| file.token_is(name.0);
        if let Some(&(key, texts)) = [("TITLE", TITLES), ("ARTIST", ARTISTS), ("ALBUM", ALBUMS)]
            .iter()
            .find(is)
        {
            if let Some(text) = file.text(c, key, SHOWN_TEXT_SIZE) {
                let at = this.song_entry(c, texts, SHOWN_TEXT_SIZE as u32);
                put_bytes(c, at, &text);
            }
        } else if let Some(&(key, field)) = NUMBERS.iter().find(is) {
            last.number = file.int(c, key)?.or(last.number);
            if let Some(number) = last.number {
                let settings = this.settings(c);
                c.sw(settings.wrapping_add(field), number.into());
            }
        } else if let Some(&(key, field)) = [("PATHDATA", PATH_FILE), ("MUSDATA", MUSIC_FILE)]
            .iter()
            .find(is)
        {
            last.file = file.text(c, key, FILE_NAME_SIZE).or(last.file.take());
            if let Some(name) = &last.file {
                let settings = this.settings(c);
                put_bytes(c, settings.wrapping_add(field), name);
            }
        } else if file.token_is("LOOPDATA") {
            last.file = file
                .text(c, "LOOPDATA", FILE_NAME_SIZE)
                .or(last.file.take());
            if let Some(name) = &last.file {
                add_loop_file(c, this, name);
            }
        } else if file.token_is("ADDTOFE") {
            last.in_front_end = file.int(c, "ADDTOFE")?.or(last.in_front_end);
            if last.in_front_end == Some(1) {
                this.add_front_end_song(c);
            }
        } else if file.token_is("CATEGORY") {
            last.category = file.int(c, "CATEGORY")?.or(last.category);
            if let Some(category) = last
                .category
                .filter(|&n| (n as i32) < CATEGORY_COUNT as i32)
            {
                this.set_category(c, category);
            }
        } else if file.token_is("BPM") {
            last.beats_per_minute = file.float(c, "BPM")?.or(last.beats_per_minute);
            if let Some(beats) = last.beats_per_minute {
                let settings = this.settings(c);
                c.sw(settings.wrapping_add(BEATS_PER_MINUTE), beats.into());
            }
        }
    }
    Ok(())
}

/// Add a file to the song's list, as long as its text stays in the settings. Only the first place
/// is the list's own: the second and the third have the numbers from `BeatsPerMeasure` on, and of
/// the fourth just the first eight bytes are in the settings, from `SONGBIG` on.
fn add_loop_file(c: &mut Cpu, this: Player, name: &[u8]) {
    let settings = this.settings(c);
    let count = c.lw(settings.wrapping_add(LOOP_FILE_COUNT)) as u32;
    let offset = LOOP_FILES.wrapping_add(count << 5);
    if offset > SETTINGS_SIZE - (name.len() as u32 + 1) {
        return;
    }
    put_bytes(c, settings.wrapping_add(offset), name);
    let count = c.lw(settings.wrapping_add(LOOP_FILE_COUNT)).wrapping_add(1);
    c.sw(settings.wrapping_add(LOOP_FILE_COUNT), count);
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_music_player_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [player, complete, banks, streams, heap] = [0, 1, 2, 3, 4].map(|i| arg64(c, i));
    if music_player_ctor(c, player, complete != 0, banks, streams, heap).is_ok() {
        c.g[V0][0] = player;
        return_to(c, ra);
    }
}

/// The replacements of this file: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002b_28c0, a_music_player_ctor, "MusicPlayer_ctor")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_fakes::{
        self, ATOF, FREE, LOAD, NEW, NUMBERS as TEXTS_OF_NUMBERS, PARSER, PATH_SIZE, STRTOL, Text,
        buffer, disc_file,
    };
    use crate::difftest::{GAME_GP, Rng, fill};
    use crate::driver_fakes::{
        BASE, Returns, Row, Script, check_folded, pick, rand64, record, run_alone, saw,
    };
    use crate::guest_call::text_at;
    use crate::ssx3_ee::s08::*;

    const PLAYER: u32 = BASE + 0x1000;
    /// The shared objects of a player that is a part of a larger one, two of each.
    const OTHER_STREAMS: [u32; 2] = [BASE + 0x7000, BASE + 0x7010];
    const OTHER_BANKS: [u32; 2] = [BASE + 0x7100, BASE + 0x7c00];
    const OTHER_SOUNDS: [u32; 2] = [BASE + 0x7020, BASE + 0x7030];
    const TEXT: u32 = BASE + 0x8700;
    /// The settings of the songs. There is no room for as many as the player takes, so the last
    /// ones get the places of the first.
    const SETTINGS: u32 = BASE + 0xdb00;
    const SETTINGS_PLACES: u32 = 50;
    const ALLOCATED: u32 = BASE + 0xff00;

    fn settings_place(song: u32) -> u32 {
        SETTINGS + SETTINGS_SIZE * (song % SETTINGS_PLACES)
    }

    fn player(c: &mut Cpu, r: &mut Rng, s: &mut Script, complete: bool, text: Vec<u8>) {
        config_fakes::game_data(c);
        fill(c, r, BASE + 0x1000, 0xf000 / 4);
        for i in 0..2 {
            c.bus.write32(OTHER_STREAMS[i], OTHER_BANKS[i]);
            c.bus.write32(OTHER_BANKS[i] + BANKS_SOUND, OTHER_SOUNDS[i]);
        }
        c.bus.write32(PLAYER + STREAMS, OTHER_STREAMS[0]);
        c.bus.write32(GAME_GP + GP_MUSIC_PATH, r.next_u32());
        config_fakes::files(s, vec![text]);
        let (buffers, text) = (rand64(r), buffer(r, TEXT));
        s.answers(NEW, &[buffers, text]);
        s.always(EA_MEM_ALLOC_NAMED, sx(ALLOCATED));
        let places = (0..=MAX_SONGS).map(|i| sx(settings_place(i)));
        s.answers(SONG_CONFIGURATION_CTOR, &places.collect::<Vec<_>>());
        let loop_files = r.next_u32() % 2;
        s.effect(SONG_CONFIGURATION_CTOR, move |c, n| {
            c.bus
                .write32(settings_place(n) + LOOP_FILE_COUNT, loop_files);
        });
        // The tables that the shared objects have when the constructor makes its first own call.
        s.effect(NEW, |c, n| {
            if n != 0 {
                return;
            }
            let this = Player(PLAYER);
            let (sound, shared) = (this.sound(c), this.banks(c));
            let tables = [(sound + SOUND_METHODS, 8), (shared + BANKS_METHODS, 14)];
            for (at, words) in tables {
                let table = c.bus.read32(at);
                record(
                    (0..words)
                        .map(|i| c.bus.read32(table + 4 * i))
                        .collect::<Vec<_>>(),
                );
            }
        });
        c.g[A0][0] = pick(r, &[sx(PLAYER), sx(PLAYER), 5 << 32 | u64::from(PLAYER)]);
        c.g[A1][0] = if complete {
            pick(r, &[1, 1 << 32, u64::MAX])
        } else {
            0
        };
        for reg in [A2, A3, T0] {
            c.g[reg][0] = rand64(r);
        }
    }

    /// Keys of a song. At most one more loop file than its settings have room for beside those
    /// that the constructor's fake sets.
    fn song(t: &mut Text, keys: u32) {
        let mut loop_files = 0;
        for _ in 0..keys {
            let number = pick(t.r, &TEXTS_OF_NUMBERS);
            match t.r.next_u32() % 8 {
                0 => {
                    let key = pick(t.r, &["TITLE", "ARTIST", "ALBUM"]);
                    let length = pick(t.r, &[0, 1, 30, SHOWN_TEXT_SIZE - 1]);
                    t.quoted(key, length);
                    if t.r.next_u32() % 4 == 0 {
                        t.broken(key);
                    }
                }
                1 => {
                    let key = pick(t.r, &["PATHDATA", "MUSDATA", "LOOPDATA"]);
                    if key == "LOOPDATA" && loop_files == 2 {
                        continue;
                    }
                    loop_files += u32::from(key == "LOOPDATA");
                    let length = pick(t.r, &[0, 5, FILE_NAME_SIZE - 1]);
                    t.quoted(key, length);
                    if t.r.next_u32() % 3 == 0 {
                        let key = pick(t.r, &["PATHDATA", "MUSDATA"]);
                        t.broken(key);
                    }
                }
                2 => {
                    t.number("ADDTOFE", number);
                    if t.r.next_u32() % 3 == 0 {
                        t.broken("ADDTOFE");
                    }
                }
                3 => {
                    t.number("CATEGORY", number);
                    if t.r.next_u32() % 3 == 0 {
                        t.broken("CATEGORY");
                    }
                }
                4 => {
                    t.number("BPM", number);
                    if t.r.next_u32() % 3 == 0 {
                        t.broken("BPM");
                    }
                }
                5 => t.number("OTHER", number),
                _ => {
                    let (key, _) = pick(t.r, &NUMBERS);
                    t.number(key, number);
                    if t.r.next_u32() % 3 == 0 {
                        let (key, _) = pick(t.r, &NUMBERS);
                        t.broken(key);
                    }
                }
            }
        }
    }

    /// At a loop head of `clear_songs`: how much is not cleared yet.
    fn record_cleared(c: &mut Cpu) {
        const HEADS: [u32; 4] = [0x002b_2ac8, 0x002b_2ab8, 0x002b_2b00, 0x002b_2b30];
        if HEADS.contains(&c.pc) {
            let words = (CATEGORIES..TITLES).step_by(4);
            let words = words.filter(|&at| c.bus.read32(PLAYER + at) != 0).count();
            let texts = (TITLES..ALBUMS + 100 * MAX_SONGS).step_by(100);
            let texts = texts.filter(|&at| c.bus.read8(PLAYER + at) != 0).count();
            record([words as u32, texts as u32]);
        }
    }

    /// Some events between two songs change where the next one goes.
    fn change_songs(c: &mut Cpu, event: u32, count: u32, enabled: u32) {
        const BEFORE_A_SONG: u32 = 0x002b_2bd0;
        if c.pc == BEFORE_A_SONG && event % 2 == 0 {
            c.bus.write32(PLAYER + SONG_COUNT, count);
            c.bus.write32(PLAYER + ENABLED_SONGS, enabled);
        }
    }

    fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let mut t = Text::new(r);
        t.quoted("BASEPATH", 3);
        let songs = match seed % 32 {
            1 => 63,
            2 => 64,
            3 => 65,
            _ => pick(t.r, &[0, 1, 2, 4]),
        };
        let global = t.r.next_u32() % (songs + 2);
        for number in 0..=songs {
            if number == global {
                let name = pick(t.r, &["GLOBAL", "global"]);
                t.section(name);
                for _ in 0..t.r.next_u32() % 3 {
                    let length = pick(t.r, &[0, 9, BASE_PATH_SIZE - 1]);
                    t.quoted("BASEPATH", length);
                    if t.r.next_u32() % 3 == 0 {
                        t.broken("BASEPATH");
                    }
                }
            }
            if number < songs {
                let name = pick(t.r, &["A", "Song", "TEN_LETTER"]);
                t.section(name);
                let keys = if songs > 4 { 0 } else { t.r.next_u32() % 12 };
                song(&mut t, keys);
            }
        }
        let text = if seed % 16 == 0 { vec![] } else { t.text };
        let complete = seed / 32 % 2 == 0;
        saw(complete.into());
        player(c, r, s, complete, text);
        // Small ones: a category is an index.
        let numbers = [0, 1, 1, 2, 4, 5, 9, u64::MAX, 1 << 32 | 3];
        s.answers(
            STRTOL,
            &(0..160).map(|_| pick(r, &numbers)).collect::<Vec<_>>(),
        );
        let changes: &[(u32, u32)] = if complete {
            &[
                (PLAYER + STREAM_ARRAY, OTHER_BANKS[0]),
                (PLAYER + STREAMS, OTHER_STREAMS[1]),
                (GAME_GP + GP_MUSIC_PATH, 5),
                (PLAYER + FRONT_END_SONG_COUNT, 5),
                (PLAYER + ENABLED_SONGS, 1),
            ]
        } else {
            &[
                (GAME_GP + GP_MUSIC_PATH, 5),
                (PLAYER + SONG_COUNT, 5),
                (PLAYER + FRONT_END_SONG_COUNT, 5),
                (PLAYER + ENABLED_SONGS, 1),
            ]
        };
        let (at, value) = pick(r, changes);
        s.store_at(r.next_u32() % 6, at, value);
        if seed % 16 == 5 {
            s.on_event(|c, _| record_cleared(c));
        } else if seed % 4 == 2 {
            let (count, enabled) = (r.next_u32() % 3, r.next_u32());
            s.on_event(move |c, n| change_songs(c, n, count, enabled));
        }
        // About half of the seeds of a player that is part of a larger one (whose constructor
        // only reads them, and no call stores to them): the three virtual-base words are live
        // typed words with wrong bytes behind them, after every raw write.
        if !complete && seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in VBASES {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    /// The virtual-base words a part player reads: its stream system's, that one's bank
    /// manager's, and the play options' after it.
    const VBASES: [u32; 3] = [
        PLAYER + STREAMS,
        OTHER_STREAMS[0],
        OTHER_BANKS[0] + BANKS_SOUND,
    ];

    /// The generated body, with the adopted words written back first (the harness's unwinding
    /// runs do not release them).
    fn old_ctor(c: &mut Cpu) {
        for at in VBASES {
            c.release_object(at);
        }
        f_002b28c0__generated(c);
    }

    const CONSTRUCTOR: Row = Row {
        entry: 0x002b_28c0,
        old: old_ctor,
        table: TYPED,
        returns: Returns::Word,
        seeds: 640,
        unwind_seeds: 30,
        fixture,
        exits: &[
            (&[NEW, PATH_SIZE], None),
            (&[NEW, PATH_SIZE, NEW, LOAD, FREE], None),
            (
                &[
                    SOUND_MANAGER_REF_CTOR,
                    SND_BANK_MAN_CTOR,
                    STREAM_ARRAY_CTOR,
                    NEW,
                    PATH_SIZE,
                ],
                None,
            ),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn music_player_ctor_boundary() {
        check_folded(CONSTRUCTOR, PARSER, &[0, 1]);
    }

    /// A machine after the constructor has read `text` with the numbers `answers`. The settings
    /// were all 9.
    fn read(text: &str, answers: &[u64]) -> Box<Cpu> {
        thread_local! {
            static GIVEN: std::cell::RefCell<(Vec<u8>, Vec<u64>)> = const {
                std::cell::RefCell::new((Vec::new(), Vec::new()))
            };
        }
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let (text, answers) = GIVEN.with(|given| given.borrow().clone());
            player(c, r, s, true, text);
            s.answers(STRTOL, &answers);
            s.effect(SONG_CONFIGURATION_CTOR, |c, n| {
                let settings = settings_place(n);
                for at in (0..SETTINGS_SIZE).step_by(4) {
                    c.bus.write32(settings + at, 9);
                }
                c.bus.write32(settings + LOOP_FILE_COUNT, 0);
            });
        }
        GIVEN.with(|given| *given.borrow_mut() = (text.as_bytes().to_vec(), answers.to_vec()));
        run_alone(
            Row {
                fixture,
                ..CONSTRUCTOR
            },
            0,
        )
        .c
    }

    /// The game stores and counts what its stack holds here.
    #[test]
    fn a_key_without_a_value_changes_nothing() {
        let text = "[A] ADDTOFE 1 CATEGORY 1 BPM 1 PATHDATA 1 LOOPDATA 1 SEDVALUE 1 \
                    PREVIEW = 3 [B] SONGBIG 1 MUSDATA 1";
        let mut c = read(text, &[3]);
        let mut word = |at| c.bus.read32(at);
        assert_eq!(word(PLAYER + SONG_COUNT), 2);
        assert_eq!(word(PLAYER + FRONT_END_SONG_COUNT), 0);
        assert!((0..2 * CATEGORY_COUNT).all(|i| word(PLAYER + CATEGORIES + 4 * i) == 0));
        for at in (0..SETTINGS_SIZE).step_by(4) {
            let [first, second] = match at {
                LOOP_FILE_COUNT => [0, 0],
                0xa0 => [3, 9],
                0xa4 => [9, 3],
                _ => [9, 9],
            };
            assert_eq!(word(SETTINGS + at), first, "{at:x}");
            assert_eq!(word(SETTINGS + SETTINGS_SIZE + at), second, "{at:x}");
        }
    }

    #[test]
    fn cuts_the_texts_of_a_song() {
        let long = "l".repeat(200);
        let text = format!(
            "[GLOBAL] BASEPATH = \"{long}\" [{long}] TITLE = \"{long}\" ARTIST = \"{long}\" \
             ALBUM = \"{long}\" PATHDATA = \"{long}\" MUSDATA = \"{long}\" LOOPDATA = \"{long}\""
        );
        let mut c = read(&text, &[]);
        for (at, size) in [
            (PLAYER + BASE_PATH, BASE_PATH_SIZE),
            (PLAYER + SONG_NAMES, SONG_NAME_SIZE),
            (PLAYER + TITLES, SHOWN_TEXT_SIZE),
            (PLAYER + ARTISTS, SHOWN_TEXT_SIZE),
            (PLAYER + ALBUMS, SHOWN_TEXT_SIZE),
            (SETTINGS + PATH_FILE, FILE_NAME_SIZE),
            (SETTINGS + MUSIC_FILE, FILE_NAME_SIZE),
            (SETTINGS + LOOP_FILES, FILE_NAME_SIZE),
        ] {
            assert_eq!(text_at(&mut c, at, 300).len(), size - 1, "{at:x}");
        }
    }

    /// The song's list goes over the numbers behind it, as long as it stays in the settings.
    #[test]
    fn loop_files_overwrite_the_numbers_as_in_the_game() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let mut t = Text::new(r);
            t.section("A");
            for length in [FILE_NAME_SIZE - 1, 31, 31, seed as usize % 8] {
                t.quoted("LOOPDATA", length);
            }
            let text = t.text;
            player(c, r, s, true, text);
            s.effect(SONG_CONFIGURATION_CTOR, |c, n| {
                c.bus.write32(settings_place(n) + LOOP_FILE_COUNT, 0);
            });
        }
        let row = Row {
            fixture,
            seeds: 16,
            unwind_seeds: 2,
            exits: &[],
            ..CONSTRUCTOR
        };
        check_folded(row, PARSER, &[]);
    }

    /// The game goes on behind the settings.
    #[test]
    fn takes_no_loop_file_that_the_settings_do_not_hold() {
        let files = " LOOPDATA = \"f\"".repeat(3);
        for (more, count, fourth) in [
            (" LOOPDATA = \"7letter\" LOOPDATA = \"\"", 4, *b"7letter\0"),
            (" LOOPDATA = \"8letters\"", 3, [9, 0, 0, 0, 9, 0, 0, 0]),
        ] {
            let mut c = read(&format!("[A]{files}{more}"), &[]);
            assert_eq!(c.bus.read32(SETTINGS + LOOP_FILE_COUNT), count);
            let end = SETTINGS + SETTINGS_SIZE;
            let bytes: Vec<u8> = (end - 8..end).map(|at| c.bus.read8(at)).collect();
            assert_eq!(bytes, fourth);
        }
    }

    /// The real file, with the game's own functions for the numbers.
    #[test]
    fn reads_the_file_of_the_disc_as_the_game_does() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let text = disc_file("MUSIC.INF").expect("a disc");
            player(c, r, s, seed % 2 == 0, text);
        }
        const FOLDED: [u32; PARSER.len() + 2] = {
            let mut all = [ATOF; PARSER.len() + 2];
            let mut i = 0;
            while i < PARSER.len() {
                all[i] = PARSER[i];
                i += 1;
            }
            all[i] = STRTOL;
            all
        };
        if config_fakes::disc_files().is_none() {
            return;
        }
        let row = Row {
            fixture,
            seeds: 8,
            unwind_seeds: 0,
            exits: &[],
            ..CONSTRUCTOR
        };
        check_folded(row, &FOLDED, &[]);
    }
}
