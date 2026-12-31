//! Request-line labels over the live front-end and music-player layouts.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::read_audio;

const WIDGET_VTABLE: u32 = 8;
const WIDGET_SHOW: u32 = 0x48;
const REQUEST_SONG_ORDER: u32 = 0x4c;
const REQUEST_COUNT: u32 = 0x14c;
const REQUEST_FIRST: u32 = 0x150;
const REQUEST_TITLES: u32 = 0x174;
const GET_SONG_TITLE: u32 = 0x0019_8a88;
const SET_STRING: u32 = 0x003a_0c50;
const REQUEST_CURRENT_TITLE: u32 = 0x1b4;
const REQUEST_CURRENT_ARTIST: u32 = 0x1b8;
const AUDIO_MUSIC_PLAYER: u32 = 0x118;
const APP_LOCALE: u32 = 0x8c;
const LOCALE_VTABLE: u32 = 4;
const LOCALE_GET_STRING: u32 = 0x20;
const AUDIO_GET: u32 = 0x0028_b180;
const MUSIC_SONG_TITLE: u32 = 0x002b_40f0;
const MUSIC_SONG_ARTIST: u32 = 0x002b_4120;
const STRLEN: u32 = 0x0041_6810;
const HASH: u32 = 0x0031_7670;
const WIDE_LENGTH: u32 = 0x003d_bca0;
const ALLOCATE: u32 = 0x0031_7e30;
const FORMAT: u32 = 0x002c_26d0;
const SET_WIDE_STRING: u32 = 0x003a_0e90;
const FREE: u32 = 0x0031_7e98;
const TITLE_FORMAT_KEY: u64 = 0x0046_0668;
const ARTIST_FORMAT_KEY: u64 = 0x0046_0678;
const ALLOCATION_NAME: u64 = 0x0046_0470;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn show(c: &mut Cpu, widget: u64, visible: bool) -> Flow {
    let table = c.lw(field(widget, WIDGET_VTABLE));
    let delta = c.lh(field(table, WIDGET_SHOW)) as u32;
    let target = c.lw(field(table, WIDGET_SHOW + 4)) as u32;
    let adjusted = sx((widget as u32).wrapping_add(delta));
    call(c, target, &[adjusted, u64::from(visible), widget])?;
    Ok(())
}

pub fn update_song_names(c: &mut Cpu, this: u64) -> Flow {
    for row in 0..8u32 {
        let first = c.lw(field(this, REQUEST_FIRST)) as u32;
        let count = c.lw(field(this, REQUEST_COUNT)) as i64;
        let index = first.wrapping_add(row);
        let label_field = field(this, REQUEST_TITLES + row * 4);
        let widget = c.lw(label_field);
        if (index as i32 as i64) < count {
            let song = c.lw(field(
                this,
                REQUEST_SONG_ORDER.wrapping_add(index.wrapping_mul(4)),
            ));
            show(c, widget, true)?;
            let title = call(c, GET_SONG_TITLE, &[this, song])?;
            let widget = c.lw(label_field);
            call(c, SET_STRING, &[widget, title])?;
        } else {
            show(c, widget, false)?;
        }
    }
    Ok(())
}

// UStr_Sprintf is still a variadic guest boundary. Preserve the remaining
// argument registers prepared/clobbered by the allocator, as the caller did.
fn format_label(c: &mut Cpu, buffer: u64, format: u64, text: u64) -> Flow {
    c.g[A0][0] = buffer;
    c.g[A0 + 1][0] = format;
    c.g[A0 + 2][0] = text;
    call_ptr(c, FORMAT, JOB_RA)
}

fn update_current_label(
    c: &mut Cpu,
    this: u64,
    app_slot: u32,
    label_offset: u32,
    key: u64,
    text: u64,
) -> Flow {
    let length = call(c, STRLEN, &[text])?;
    let widget = c.lw(field(this, label_offset));
    show(c, widget, length != 0)?;
    if length == 0 {
        return Ok(());
    }

    let app = c.lw(app_slot);
    let locale = c.lw(field(app, APP_LOCALE));
    let table = c.lw(field(locale, LOCALE_VTABLE));
    let delta = c.lh(field(table, LOCALE_GET_STRING)) as u32;
    let adjusted = sx((locale as u32).wrapping_add(delta));
    let hash = call(c, HASH, &[key])?;
    // Hashing can call back into the locale: only the method is a live reload.
    let target = c.lw(field(table, LOCALE_GET_STRING + 4)) as u32;
    let format = call(c, target, &[adjusted, hash])?;
    let format_length = call(c, WIDE_LENGTH, &[format])? as u32;
    let text_length = call(c, STRLEN, &[text])? as u32;
    let bytes = format_length
        .wrapping_add(text_length)
        .wrapping_add(1)
        .wrapping_mul(2);
    let buffer = call(c, ALLOCATE, &[sx(bytes), ALLOCATION_NAME, 0x100, 0])?;
    format_label(c, buffer, format, text)?;
    let widget = c.lw(field(this, label_offset));
    call(c, SET_WIDE_STRING, &[widget, buffer])?;
    if buffer != 0 {
        call(c, FREE, &[buffer])?;
    }
    Ok(())
}

pub fn update_now_playing(c: &mut Cpu, this: u64, app_slot: u32) -> Flow {
    if c.lw(field(this, REQUEST_CURRENT_TITLE)) == 0
        || c.lw(field(this, REQUEST_CURRENT_ARTIST)) == 0
    {
        return Ok(());
    }

    let audio = call(c, AUDIO_GET, &[])?;
    let current = read_audio(c, audio as u32, |a| a.music_current_song_num);
    let current = sx(current as u32);
    let audio = call(c, AUDIO_GET, &[])?;
    let count = read_audio(c, audio as u32, |a| a.music_num_fe_songs);
    let count = sx(count as u32);
    if (current as i64) >= (count as i64) {
        let title = c.lw(field(this, REQUEST_CURRENT_TITLE));
        show(c, title, false)?;
        let artist = c.lw(field(this, REQUEST_CURRENT_ARTIST));
        show(c, artist, false)?;
        return Ok(());
    }

    let audio = call(c, AUDIO_GET, &[])?;
    let player = sx(field(audio, AUDIO_MUSIC_PLAYER));
    let title = call(c, MUSIC_SONG_TITLE, &[player, current])?;
    let audio = call(c, AUDIO_GET, &[])?;
    let player = sx(field(audio, AUDIO_MUSIC_PLAYER));
    let artist = call(c, MUSIC_SONG_ARTIST, &[player, current])?;
    update_current_label(
        c,
        this,
        app_slot,
        REQUEST_CURRENT_TITLE,
        TITLE_FORMAT_KEY,
        title,
    )?;
    update_current_label(
        c,
        this,
        app_slot,
        REQUEST_CURRENT_ARTIST,
        ARTIST_FORMAT_KEY,
        artist,
    )
}

fn song_names_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if update_song_names(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn now_playing_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    if update_now_playing(c, this, app_slot).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_7bc8,
        song_names_adapter,
        "cFEStateRequestLine_UpdateSongNames",
    ),
    (
        0x0019_7e70,
        now_playing_adapter,
        "cFEStateRequestLine_UpdateNowPlaying",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use ssx3_game_base::audio::SsxAudio;

    const GATE: u32 = DATA + 0x3f064;
    const MAGIC: u32 = 0x6e12_000e;
    const BASE: u32 = DATA + 0xa4000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const FLAGS: u32 = BASE + 8;
    const ROW: u32 = BASE + 12;
    const OUTCOME: u32 = BASE + 16;
    const AUDIO_CALLS: u32 = BASE + 20;
    const ALLOCATION_CALLS: u32 = BASE + 24;
    const LENGTH_CALLS: u32 = BASE + 28;
    const TITLE_ANSWER: u32 = BASE + 32;
    const ARTIST_ANSWER: u32 = BASE + 40;
    const ALLOCATION_ANSWERS: u32 = BASE + 48;
    const SELF: u32 = BASE + 0x200;
    const WIDGETS: u32 = BASE + 0x400;
    const REPLACEMENTS: u32 = BASE + 0x800;
    const WIDGET_TABLE: u32 = BASE + 0xc00;
    const OTHER_WIDGET_TABLE: u32 = BASE + 0xc80;
    const TITLE: u32 = BASE + 0xd00;
    const ARTIST: u32 = BASE + 0xe00;
    const JOURNAL: u32 = BASE + 0x1000;
    const AUDIO: u32 = BASE + 0x2000;
    const OTHER_AUDIO: u32 = BASE + 0x2600;
    const AUDIO_SONG_COUNT: u32 = 0x504;
    const AUDIO_CURRENT_SONG: u32 = 0x508;
    const APP: u32 = BASE + 0x2c00;
    const LOCALE: u32 = BASE + 0x2d00;
    const OTHER_LOCALE: u32 = BASE + 0x2d80;
    const LOCALE_TABLE: u32 = BASE + 0x2e00;
    const OTHER_LOCALE_TABLE: u32 = BASE + 0x2e80;
    const WIDE_FORMAT: u32 = BASE + 0x2f00;
    const OTHER_WIDE_FORMAT: u32 = BASE + 0x2f80;
    const BUFFER: u32 = BASE + 0x3000;
    const OTHER_BUFFER: u32 = BASE + 0x3100;
    const SHOW: u32 = 0x003a_4a88;
    const LOOKUP: u32 = 0x0019_5eb8;
    const MUTATE_ROWS: u32 = 1;
    const MUTATE_PLAYING: u32 = 2;
    const MUTATE_LOOKUP: u32 = 4;
    const WIDE_LENGTHS: u32 = 8;
    const LONG_FORMAT: u32 = 16;
    /// The audio getter answers the [`LIVE_AUDIO`] blocks.
    const TYPED_AUDIO: u32 = 32;
    /// Audio systems with blocks of their own: the rest of the fixture is inside `AUDIO`'s and
    /// `OTHER_AUDIO`'s.
    const LIVE_AUDIO: [u32; 2] = [BASE + 0x1_0000, BASE + 0x1_8000];

    fn wide(seed: u32, value: u32) -> u64 {
        value as u64
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    // UStr_Sprintf's variadic ABI also captures a3 and t0-t3; journal all eight
    // words rather than relying on the four-word shared journal. None of these
    // interfaces consumes f14/f15 (the format supplies one integer string pointer).
    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 8] {
        let args = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let n = c.bus.read32(COUNT);
        assert!(n < 32);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x60;
        c.bus.write32(at, target);
        for (i, &arg) in args.iter().take(argc).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, arg);
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        c.f[14] = fakes::mix(n as u64 ^ target as u64) as u32;
        c.f[15] = !c.f[14];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        fake_show,
        PREV_SHOW,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SHOW, 2);
            let row = c.bus.read32(ROW);
            c.bus.write32(ROW, row + 1);
            if c.bus.read32(FLAGS) & MUTATE_ROWS != 0 {
                c.bus
                    .write32(SELF + REQUEST_TITLES + row * 4, REPLACEMENTS + row * 0x80);
                c.bus.write32(SELF + REQUEST_FIRST, 1);
                c.bus.write32(SELF + REQUEST_COUNT, 5);
                for i in 0..8 {
                    c.bus
                        .write32(SELF + REQUEST_SONG_ORDER + i * 4, 0x8000_0080 + i);
                }
            }
            if c.bus.read32(FLAGS) & MUTATE_PLAYING != 0 {
                c.bus.write32(SELF + REQUEST_CURRENT_TITLE, REPLACEMENTS);
                c.bus
                    .write32(SELF + REQUEST_CURRENT_ARTIST, REPLACEMENTS + 0x80);
                c.bus.write32(APP + APP_LOCALE, OTHER_LOCALE);
                c.bus.write32(OTHER_LOCALE + LOCALE_VTABLE, LOCALE_TABLE);
                c.bus
                    .write16(LOCALE_TABLE + LOCALE_GET_STRING, (-12i16) as u16);
                if c.bus.read32(FLAGS) & MUTATE_LOOKUP != 0 {
                    // This word becomes a real interface target during hashing,
                    // before the original caller reads it.
                    c.bus.write32(LOCALE_TABLE + LOCALE_GET_STRING + 4, 0);
                }
            }
        }
    );

    fake!(
        fake_song_title,
        PREV_SONG_TITLE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, GET_SONG_TITLE, 2);
            c.g[V0][0] = 0x1234_5678_0000_0000 | TITLE as u64 | (args[1] & 0x3f);
            if c.bus.read32(FLAGS) & MUTATE_ROWS != 0 {
                let row = c.bus.read32(ROW) - 1;
                c.bus.write32(
                    SELF + REQUEST_TITLES + row * 4,
                    REPLACEMENTS + ((row + 1) % 8) * 0x80,
                );
            }
        }
    );

    fake!(
        fake_set_string,
        PREV_SET_STRING,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, SET_STRING, 2);
            c.bus.write32(args[0] as u32 + 0x78, u32::MAX);
            c.bus.write32(args[0] as u32 + 0x7c, args[1] as u32);
        }
    );

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().chain(std::iter::once(&0)).enumerate() {
            c.bus.write8(at + i as u32, byte);
        }
    }

    fake!(
        fake_audio,
        PREV_AUDIO,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, AUDIO_GET, 0);
            let n = c.bus.read32(AUDIO_CALLS);
            assert!(n < 4);
            c.bus.write32(AUDIO_CALLS, n + 1);
            let answers = if c.bus.read32(FLAGS) & TYPED_AUDIO != 0 {
                LIVE_AUDIO
            } else {
                [AUDIO, OTHER_AUDIO]
            };
            c.g[V0][0] = wide(n + 1, answers[n as usize % 2]);
            if n == 1 && c.bus.read32(FLAGS) & MUTATE_PLAYING != 0 {
                c.bus.write32(AUDIO + AUDIO_CURRENT_SONG, 0x7fff_fffc);
            }
        }
    );

    fake!(
        fake_music_title,
        PREV_MUSIC_TITLE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, MUSIC_SONG_TITLE, 2);
            c.g[V0][0] = c.bus.read64(TITLE_ANSWER);
        }
    );

    fake!(
        fake_music_artist,
        PREV_MUSIC_ARTIST,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, MUSIC_SONG_ARTIST, 2);
            c.g[V0][0] = c.bus.read64(ARTIST_ANSWER);
            if c.bus.read32(FLAGS) & MUTATE_PLAYING != 0 && c.bus.read8(TITLE) != 0 {
                put_bytes(c, TITLE, b"Changed");
            }
        }
    );

    fake!(
        fake_strlen,
        PREV_STRLEN,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, STRLEN, 1);
            let text = args[0] as u32;
            assert!((TITLE..ARTIST + 0x80).contains(&text));
            let length = (0..64u32)
                .find(|&i| c.bus.read8(text + i) == 0)
                .expect("bounded request-line string");
            c.g[V0][0] = length as u64;
            if c.bus.read32(FLAGS) & WIDE_LENGTHS != 0 {
                c.g[V0][0] |= 0x1234_5678_0000_0000;
            }
            let n = c.bus.read32(LENGTH_CALLS);
            c.bus.write32(LENGTH_CALLS, n + 1);
            if n == 0 && c.bus.read32(FLAGS) & MUTATE_PLAYING != 0 {
                put_bytes(c, TITLE, b"Reloaded title");
            }
        }
    );

    fake!(
        fake_hash,
        PREV_HASH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, HASH, 1);
            c.g[V0][0] = 0x1234_5678_8123_4000 ^ args[0];
            if c.bus.read32(FLAGS) & MUTATE_LOOKUP != 0 {
                for locale in [LOCALE, OTHER_LOCALE] {
                    c.bus.write32(locale + LOCALE_VTABLE, OTHER_LOCALE_TABLE);
                }
                c.bus.write16(LOCALE_TABLE + LOCALE_GET_STRING, 0x34);
                c.bus.write16(OTHER_LOCALE_TABLE + LOCALE_GET_STRING, 0x18);
                for table in [LOCALE_TABLE, OTHER_LOCALE_TABLE] {
                    c.bus.write32(table + LOCALE_GET_STRING + 4, LOOKUP);
                }
            }
        }
    );

    fake!(
        fake_lookup,
        PREV_LOOKUP,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, LOOKUP, 2);
            c.g[V0][0] = wide(
                1,
                if args[1] & 0x10 == 0 {
                    WIDE_FORMAT
                } else {
                    OTHER_WIDE_FORMAT
                },
            );
        }
    );

    fake!(
        fake_wide_length,
        PREV_WIDE_LENGTH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, WIDE_LENGTH, 1);
            assert!([WIDE_FORMAT, OTHER_WIDE_FORMAT].contains(&(args[0] as u32)));
            c.g[V0][0] = if c.bus.read32(FLAGS) & LONG_FORMAT != 0 {
                0x1234_5678_7fff_fff0
            } else {
                0x1234_5678_0000_0005
            };
        }
    );

    fake!(
        fake_allocate,
        PREV_ALLOCATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, ALLOCATE, 4);
            let n = c.bus.read32(ALLOCATION_CALLS);
            assert!(n < 2);
            c.bus.write32(ALLOCATION_CALLS, n + 1);
            c.g[V0][0] = c.bus.read64(ALLOCATION_ANSWERS + n * 8);
        }
    );

    fake!(
        fake_format,
        PREV_FORMAT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, FORMAT, 8);
            let output = args[0] as u32;
            if output != 0 {
                assert!((BASE..BASE + 0x3ff8).contains(&output));
                if [SELF + REQUEST_CURRENT_TITLE, SELF + REQUEST_CURRENT_ARTIST].contains(&output) {
                    c.bus.write32(output, REPLACEMENTS);
                    c.bus.write32(output + 4, REPLACEMENTS + 0x80);
                } else {
                    c.bus.write32(output, (args[1] as u32) ^ (args[2] as u32));
                    c.bus.write32(output + 4, 0);
                }
            }
        }
    );

    fake!(
        fake_set_wide,
        PREV_SET_WIDE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, SET_WIDE_STRING, 2);
            let widget = args[0] as u32;
            assert!((WIDGETS..WIDGET_TABLE).contains(&widget));
            c.bus.write32(widget + 0x78, u32::MAX);
            c.bus.write32(widget + 0x7c, args[1] as u32);
        }
    );

    fake!(
        fake_free,
        PREV_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, FREE, 1);
            if c.bus.read32(FLAGS) & MUTATE_PLAYING != 0 {
                put_bytes(c, ARTIST, b"After free");
                c.bus
                    .write32(SELF + REQUEST_CURRENT_ARTIST, REPLACEMENTS + 0x80);
            }
        }
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        for offset in (0..0x4000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        fakes::hook(0x003a_4a88, fake_show);
        fakes::hook(0x0019_8a88, fake_song_title);
        fakes::hook(0x003a_0c50, fake_set_string);
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            };
        }
        hook!(ee::s07::OVERRIDE_0028B180, fake_audio, PREV_AUDIO);
        hook!(
            ee::s08::OVERRIDE_002B40F0,
            fake_music_title,
            PREV_MUSIC_TITLE
        );
        hook!(
            ee::s08::OVERRIDE_002B4120,
            fake_music_artist,
            PREV_MUSIC_ARTIST
        );
        hook!(ee::s15::OVERRIDE_00416810, fake_strlen, PREV_STRLEN);
        hook!(ee::s10::OVERRIDE_00317670, fake_hash, PREV_HASH);
        hook!(ee::s02::OVERRIDE_00195EB8, fake_lookup, PREV_LOOKUP);
        hook!(
            ee::s14::OVERRIDE_003DBCA0,
            fake_wide_length,
            PREV_WIDE_LENGTH
        );
        hook!(ee::s10::OVERRIDE_00317E30, fake_allocate, PREV_ALLOCATE);
        hook!(ee::s08::OVERRIDE_002C26D0, fake_format, PREV_FORMAT);
        hook!(ee::s13::OVERRIDE_003A0E90, fake_set_wide, PREV_SET_WIDE);
        hook!(ee::s10::OVERRIDE_00317E98, fake_free, PREV_FREE);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        // The real widget vtable's show slot, written here: the synthetic image has a hash word
        // there.
        c.bus.write32(0x0049_41b8 + WIDGET_SHOW + 4, SHOW);
        for (table, delta) in [(WIDGET_TABLE, -4i16), (OTHER_WIDGET_TABLE, 4i16)] {
            c.bus.write16(table + WIDGET_SHOW, delta as u16);
            c.bus.write32(table + WIDGET_SHOW + 4, SHOW);
        }
        for row in 0..8u32 {
            c.bus
                .write32(SELF + REQUEST_TITLES + row * 4, WIDGETS + row * 0x80);
            c.bus
                .write32(WIDGETS + row * 0x80 + WIDGET_VTABLE, WIDGET_TABLE);
            c.bus.write32(
                REPLACEMENTS + row * 0x80 + WIDGET_VTABLE,
                OTHER_WIDGET_TABLE,
            );
        }
        for index in -2i32..10 {
            c.bus.write32(
                SELF.wrapping_add(REQUEST_SONG_ORDER)
                    .wrapping_add((index as u32).wrapping_mul(4)),
                0x8000_0020u32.wrapping_add(index as u32),
            );
        }
        c.g[A0][0] = wide(seed, SELF);
    }

    fn outcome(c: &mut Cpu, body: GuestFn) {
        let ra = c.g[RA][0] as u32;
        body(c);
        c.bus.write32(OUTCOME, if c.pc == ra { 1 } else { c.pc });
    }

    fn new_song_names(c: &mut Cpu) {
        outcome(c, song_names_adapter);
    }

    // Empty/full/partial lists, negative bounds, wrapping signed indices,
    // callback replacement of the current text and future rows, wide song/name
    // values, both this deltas, and an unwind at every call of a full list.
    #[test]
    fn update_song_names_boundary() {
        fakes::boundary(new_song_names, 64, &|c, seed| {
            setup(c, seed, 0x0019_7bc8);
            let (first, count) = if seed >= 16 {
                (0, 8)
            } else {
                [
                    (0, 0),
                    (0, 3),
                    (0, 8),
                    (0, u32::MAX),
                    (0xffff_fffe, 5),
                    (3, 10),
                    (0x7fff_fffc, 7),
                    (0x7fff_ffff, 0x7fff_ffff),
                ][seed as usize % 8]
            };
            c.bus.write32(SELF + REQUEST_FIRST, first);
            c.bus.write32(SELF + REQUEST_COUNT, count);
            if (8..16).contains(&seed) || seed >= 40 {
                c.bus.write32(FLAGS, MUTATE_ROWS);
            }
            if (16..40).contains(&seed) {
                c.bus.write32(UNWIND_AT, seed - 16);
            }
        });
    }

    fn new_now_playing(c: &mut Cpu) {
        outcome(c, now_playing_adapter);
    }

    fn setup_now_playing(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0019_7e70);
        let variant = if (32..84).contains(&seed) {
            8
        } else {
            seed % 24
        };
        let mut flags = 0;
        if (58..84).contains(&seed)
            || [14, 15, 16, 20, 23].contains(&variant)
            || ((24..32).contains(&seed) && [2, 5, 6, 7].contains(&variant))
        {
            flags |= MUTATE_PLAYING | MUTATE_LOOKUP;
        }
        if variant == 17 {
            flags |= WIDE_LENGTHS;
        }
        if [18, 23].contains(&variant) {
            flags |= LONG_FORMAT;
        }
        c.bus.write32(FLAGS, flags);
        c.bus.write32(SELF + REQUEST_CURRENT_TITLE, WIDGETS);
        c.bus.write32(SELF + REQUEST_CURRENT_ARTIST, WIDGETS + 0x80);
        c.bus.write32((c.g[GP][0] as u32).wrapping_sub(0x848), APP);
        c.bus.write32(APP + APP_LOCALE, LOCALE);
        c.bus.write32(LOCALE + LOCALE_VTABLE, LOCALE_TABLE);
        c.bus
            .write32(OTHER_LOCALE + LOCALE_VTABLE, OTHER_LOCALE_TABLE);
        // The real locale vtable's get-string slot, written here: the synthetic image has a hash
        // word there.
        c.bus.write32(0x0046_bf98 + LOCALE_GET_STRING + 4, LOOKUP);
        for (table, delta) in [(LOCALE_TABLE, -8i16), (OTHER_LOCALE_TABLE, 16i16)] {
            c.bus.write16(table + LOCALE_GET_STRING, delta as u16);
            c.bus.write32(table + LOCALE_GET_STRING + 4, LOOKUP);
        }
        c.bus.write32(AUDIO + AUDIO_CURRENT_SONG, 2);
        c.bus.write32(OTHER_AUDIO + AUDIO_SONG_COUNT, 7);
        c.bus.write64(TITLE_ANSWER, wide(seed + 1, TITLE));
        c.bus.write64(ARTIST_ANSWER, wide(seed + 2, ARTIST));
        c.bus.write64(ALLOCATION_ANSWERS, wide(seed + 1, BUFFER));
        c.bus
            .write64(ALLOCATION_ANSWERS + 8, wide(seed + 2, OTHER_BUFFER));
        put_bytes(c, TITLE, b"Song");
        put_bytes(c, ARTIST, b"Artist");
        match variant {
            0 => c.bus.write32(SELF + REQUEST_CURRENT_TITLE, 0),
            1 => c.bus.write32(SELF + REQUEST_CURRENT_ARTIST, 0),
            2 => c.bus.write32(OTHER_AUDIO + AUDIO_SONG_COUNT, 2),
            3 => {
                c.bus.write32(AUDIO + AUDIO_CURRENT_SONG, u32::MAX);
                c.bus.write32(OTHER_AUDIO + AUDIO_SONG_COUNT, 0);
            }
            4 => {
                c.bus.write32(AUDIO + AUDIO_CURRENT_SONG, 0x7fff_ffff);
                c.bus.write32(OTHER_AUDIO + AUDIO_SONG_COUNT, 0x8000_0000);
            }
            5 | 17 => {
                put_bytes(c, TITLE, b"");
                put_bytes(c, ARTIST, b"");
            }
            6 => put_bytes(c, ARTIST, b""),
            7 => put_bytes(c, TITLE, b""),
            9 => c.bus.write64(ALLOCATION_ANSWERS, 0),
            10 => c.bus.write64(ALLOCATION_ANSWERS + 8, 0),
            11 => {
                c.bus.write64(ALLOCATION_ANSWERS, 0);
                c.bus.write64(ALLOCATION_ANSWERS + 8, 0);
            }
            12 => c.bus.write64(ALLOCATION_ANSWERS, 0x1234_5678_0000_0000),
            13 => c.bus.write64(ALLOCATION_ANSWERS + 8, 0x1234_5678_0000_0000),
            15 => c
                .bus
                .write64(ALLOCATION_ANSWERS, wide(seed, SELF + REQUEST_CURRENT_TITLE)),
            16 => c.bus.write64(
                ALLOCATION_ANSWERS + 8,
                wide(seed, SELF + REQUEST_CURRENT_ARTIST),
            ),
            19 => c.bus.write32(SELF + REQUEST_CURRENT_ARTIST, WIDGETS),
            20 => c.bus.write64(ARTIST_ANSWER, wide(seed, TITLE)),
            21 => {
                c.bus.write32(AUDIO + AUDIO_CURRENT_SONG, 0x8000_0000);
                c.bus.write32(OTHER_AUDIO + AUDIO_SONG_COUNT, u32::MAX);
            }
            22 => {
                c.bus.write32(AUDIO + AUDIO_CURRENT_SONG, 0x7fff_ffff);
                c.bus.write32(OTHER_AUDIO + AUDIO_SONG_COUNT, 0x7fff_ffff);
            }
            _ => {}
        }
        if (32..58).contains(&seed) {
            c.bus.write32(UNWIND_AT, seed - 32);
        } else if (58..84).contains(&seed) {
            c.bus.write32(UNWIND_AT, seed - 58);
            c.bus
                .write64(ALLOCATION_ANSWERS, wide(seed, SELF + REQUEST_CURRENT_TITLE));
        }
    }

    // Each missing widget, signed song bounds, all empty/nonempty combinations,
    // both null-allocation paths, wide zero-low-word lengths/pointers, size
    // overflow, shared labels/strings, callback-replaced locale tables/labels,
    // formatting into aliased live label fields, and all 26 unwind sites both
    // with and without callback mutations. The only virtual targets are the real
    // UIText Show and FELocale lookup implementations, checked against the ELF.
    #[test]
    fn update_now_playing_boundary() {
        fakes::boundary(new_now_playing, 96, &|c, seed| {
            setup_now_playing(c, seed);
        });
    }

    /// The song and the song count come from the live audio system: song 2 of 7 is looked up,
    /// where either block alone would hide the labels.
    #[test]
    fn update_now_playing_reads_the_typed_songs() {
        let mut c = difftest::fresh();
        setup_now_playing(&mut c, 8);
        c.bus.write32(FLAGS, TYPED_AUDIO);
        let [current, count] = LIVE_AUDIO;
        c.bus.write32(current + AUDIO_CURRENT_SONG, 0x7fff_ffff);
        c.object::<SsxAudio>(current).music_current_song_num = 2;
        c.object::<SsxAudio>(count).music_num_fe_songs = 7;
        new_now_playing(&mut c);
        let calls = c.bus.read32(COUNT);
        let lookups: Vec<(u32, u64)> = (0..calls)
            .map(|call| JOURNAL + call * 0x60)
            .map(|at| (c.bus.read32(at), c.bus.read64(at + 0x10)))
            .filter(|(target, _)| [MUSIC_SONG_TITLE, MUSIC_SONG_ARTIST].contains(target))
            .collect();
        assert_eq!(lookups, [(MUSIC_SONG_TITLE, 2), (MUSIC_SONG_ARTIST, 2)]);
    }
}
