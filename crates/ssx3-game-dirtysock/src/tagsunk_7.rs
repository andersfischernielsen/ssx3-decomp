//! `LobbyMan_SendRaceReport` (0x0025fd50): what this console tells the lobby about a finished race.
//!
//! The report owns its tag record until the send. The `LobbyMan` and `cGameComm` objects, the
//! result tables and the riders' statistics stay in guest RAM for the other routines.

use crate::call::Unwound;
use crate::tags::TagRecord;
use crate::tagsunk_2::{call_wide, send_request};
use crate::tagsunk_17::post_plain_event;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::softfp::fixunssfsi;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NEW_RACE_INT_GET_TRACK: u32 = 0x0014_4be0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x204`: `cGameComm_mGameComm`; `gp - 0x848`: the application.
const GP_GAME_COMM: u32 = 0x204;
const GP_APPLICATION: u32 = 0x848;
const BE_INTERFACE_OBJECT: u32 = 0x78;
const APP_MODE_MAN: u32 = 0xc0;

/// `0x534b30`: player table (`+0x8`: 0 on the console in the second seat, `+0x328`: one character
/// per seat).
const PLAYER_TABLE: u32 = 0x0053_4b30;
const PLAYER_FIRST_SEAT: u32 = PLAYER_TABLE + 0x08;
const PLAYER_CHARACTERS: u32 = PLAYER_TABLE + 0x328;
/// `0x535c12`: the race-event kind byte (`lb`).
const EVENT_KIND_BYTE: u32 = 0x0053_5c12;
/// Per player: did not finish, and the score or time.
const DNF_TABLE: u32 = 0x0053_66a8;
const SCORE_TABLE: u32 = 0x0053_6640;

// `LobbyMan` fields.
const L_STATE: u32 = 0x00;
const L_NAMES: u32 = 0x90; // one per seat
const L_AUTH: u32 = 0x9c;
const L_DATE: u32 = 0xa0;

// `cGameComm` fields. Those marked "per seat" have two words.
const G_DESYNC: u32 = 0x0c;
const G_DID_QUIT: u32 = 0x10; // per seat
const G_SCOMERR: u32 = 0x18;
const G_CERRSTAT: u32 = 0x1c;
const G_CERRFLGS: u32 = 0x20;
const G_CHEAT: u32 = 0x24; // per seat
const G_COMMERR: u32 = 0x30;
const G_START_TIME: u32 = 0x34;
const G_LEFT_TIME: u32 = 0x38; // per seat
const G_PINGRSLT: u32 = 0x9c;
const G_FINISHED: u32 = 0xa0; // per seat
const G_STALLCNT: u32 = 0xb4;

// Report tag names (strings in the game image). Those with two entries are per rider.
const TAG_WHEN: u64 = 0x004a_2f80;
const TAG_REPT: u64 = 0x004a_3278;
const TAG_AUTH: u64 = 0x004a_2f78;
const TAG_COMMERR: u64 = 0x004a_3280;
const TAG_SCOMERR: u64 = 0x004a_3288;
const TAG_PINGRSLT: u64 = 0x0048_0920;
const TAG_STALLCNT: u64 = 0x0048_0930;
const TAG_CERRSTAT: u64 = 0x0048_0940;
const TAG_CERRFLGS: u64 = 0x0048_0950;
const TAG_DIDQUIT: [u64; 2] = [0x0048_0960, 0x0048_0970];
const TAG_RSLTSLCK: u64 = 0x0048_0980;
const TAG_RACETRA0: u64 = 0x0048_0990;
const TAG_RACEEVE0: u64 = 0x0048_09a0;
const TAG_DESYNC: u64 = 0x004a_32b0;
const TAG_FINISH: [u64; 2] = [0x004a_3290, 0x004a_3298];
const TAG_DNF: [u64; 2] = [0x004a_32a0, 0x004a_32a8];
const TAG_NAME: [u64; 2] = [0x004a_32b8, 0x004a_32f0];
const TAG_QUIT: [u64; 2] = [0x004a_32c0, 0x004a_32f8];
const TAG_CHEAT: [u64; 2] = [0x004a_32c8, 0x004a_3300];
const TAG_DISC: [u64; 2] = [0x004a_32d0, 0x004a_3308];
const TAG_CHARACTER: [u64; 2] = [0x0048_09b0, 0x0048_0be0];
const TAG_RACETIM: [u64; 2] = [0x0048_09c0, 0x0048_0bf0];
const TAG_SCORE: [u64; 2] = [0x004a_32d8, 0x004a_32e8];
const TAG_POINTS: [u64; 2] = [0x004a_32e0, 0x004a_3310];
/// The names of the statistics follow each other, 16 bytes apart.
const TAG_STATS: [u64; 2] = [0x0048_09d0, 0x0048_0c00];
const TAG_STATS_STEP: u64 = 0x10;

// A rider's statistics in the order of the report.
const STAT_WORDS: [u32; 14] = [
    0x00, 0x04, 0x08, 0x10, 0x14, 0x18, 0x24, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40,
];
const STAT_FLOATS: [u32; 10] = [0x44, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x60, 0x64, 0x68, 0x6c];
const STAT_MORE_WORDS: [u32; 7] = [0x70, 0x74, 0x78, 0x7c, 0x80, 0x84, 0x90];
const STAT_POINTS: u32 = 0x9c;
const STAT_LAST_WORDS: [u32; 2] = [0xa4, 0xa8];

const FRAME: u32 = 0x900;
const RECORD_SIZE: u32 = 0x800;
const RANK_CALLBACK: u32 = 0x0026_8ef0;
const EVENT_REPORT_SENT: u32 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

fn game_comm(c: &mut Cpu) -> u32 {
    rd32(c, gp_minus(c, GP_GAME_COMM))
}

/// How the race ended for one of the two seats.
struct Ending {
    /// Not 0 if the seat quit.
    quit_word: u64,
    finished: bool,
    character: u64,
    cheat: u64,
    /// Time in the race until the seat left it, or 0.
    quit: u64,
    disconnected: u64,
}

fn ending(c: &mut Cpu, comm: u32, seat: u32, lost: bool) -> Ending {
    let word = |c: &mut Cpu, base: u32| c.lw(base.wrapping_add(4 * seat));
    let left = word(c, comm.wrapping_add(G_LEFT_TIME)) as u32;
    let time = if left == 0 {
        0
    } else {
        sx(left.wrapping_sub(rd32(c, comm.wrapping_add(G_START_TIME))))
    };
    let finished = word(c, comm.wrapping_add(G_FINISHED)) != 0;
    Ending {
        quit_word: word(c, comm.wrapping_add(G_DID_QUIT)),
        finished,
        character: word(c, PLAYER_CHARACTERS),
        cheat: word(c, comm.wrapping_add(G_CHEAT)),
        quit: if finished { 0 } else { time },
        disconnected: if lost { time } else { 0 },
    }
}

fn set_numbers(c: &mut Cpu, record: &mut TagRecord, fields: &[(u64, u64)]) -> R<()> {
    for &(tag, value) in fields {
        record.set_number(c, tag, value)?;
    }
    Ok(())
}

/// Add the statistics of one rider. Floats go out as whole numbers. Returns the last answer.
fn set_stats(c: &mut Cpu, record: &mut TagRecord, stats: u32, rider: usize) -> R<u64> {
    let mut tag = TAG_STATS[rider];
    let mut next_tag = || {
        let this = tag;
        tag += TAG_STATS_STEP;
        this
    };
    for offset in STAT_WORDS {
        let value = c.lw(stats.wrapping_add(offset));
        record.set_number(c, next_tag(), value)?;
    }
    for offset in STAT_FLOATS {
        let value = fixunssfsi(rd32(c, stats.wrapping_add(offset)));
        record.set_number(c, next_tag(), sx(value))?;
    }
    for offset in STAT_MORE_WORDS {
        let value = c.lw(stats.wrapping_add(offset));
        record.set_number(c, next_tag(), value)?;
    }
    let points = c.lw(stats.wrapping_add(STAT_POINTS));
    let mut answer = record.set_number(c, TAG_POINTS[rider], points)?;
    for offset in STAT_LAST_WORDS {
        let value = c.lw(stats.wrapping_add(offset));
        answer = record.set_number(c, next_tag(), value)?;
    }
    Ok(answer)
}

// --- LobbyMan_SendRaceReport. ------------------------------------------------------------------

/// `void* LobbyMan_SendRaceReport(LobbyMan* self, int authenticated, int player0, int player1,
/// const void* stats0, const void* stats1)` (0x25fd50).
/// Report both riders of a race, while the lobby is up. Rider 0 of the report is the one on this
/// console, so the second seat swaps the two, but not their names nor the character of rider 0.
pub fn lobby_man_send_race_report(
    c: &mut Cpu,
    this: u32,
    authenticated: bool,
    players: [u32; 2],
    stats: [u32; 2],
) -> R<u64> {
    const RACE_INTERFACE: u64 = 7;
    // Event kinds count only on these tracks, where one of them is a timed race.
    const EVENT_TRACKS: std::ops::Range<u32> = 0xe..0x11;
    const KIND_TIMED: u64 = 4;
    let state = c.lw(this.wrapping_add(L_STATE));
    if state == 0 {
        return Ok(0);
    }
    c.g[V0][0] = state;
    let instance = call_wide(c, BE_LIBRARY_GET_INSTANCE, [])?;
    let race = call_wide(c, BE_LIBRARY_GET_INTERFACE, [instance, 0])? as u32;
    let app_at = gp_minus(c, GP_APPLICATION);
    let app = c.lw(app_at);
    c.g[V0][0] = app;
    let interfaces = c.lw((app as u32).wrapping_add(BE_INTERFACE_OBJECT));
    call_wide(c, BE_LIBRARY_GET_INTERFACE, [interfaces, RACE_INTERFACE])?;
    let app = rd32(c, app_at);
    let manager = rd32(c, app.wrapping_add(APP_MODE_MAN));

    let comm = game_comm(c);
    let lost = rd32(c, comm.wrapping_add(G_SCOMERR)) != 0;
    // The ping result tells which side the connection was lost on.
    let lost_seat = u32::from(rd32(c, comm.wrapping_add(G_PINGRSLT)) != 0);
    let own_seat = u32::from(rd32(c, PLAYER_FIRST_SEAT) == 0);
    let seats = [own_seat, 1 - own_seat];
    let endings = seats.map(|seat| ending(c, comm, seat, lost && seat == lost_seat));
    let players = seats.map(|seat| players[seat as usize].wrapping_shl(2));

    let mut record = TagRecord::new(RECORD_SIZE);
    let date = c.lw(this.wrapping_add(L_DATE));
    // What v0 holds if this asks for the time.
    c.g[V0][0] = endings[1].quit_word;
    record.set_date(c, TAG_WHEN, date)?;
    let name_at = |seat: u32| this.wrapping_add(L_NAMES + 4 * seat);
    let reporter = c.lw(name_at(own_seat));
    record.set_string(c, TAG_REPT, reporter)?;
    if authenticated {
        let auth = c.lw(this.wrapping_add(L_AUTH));
        record.set_string(c, TAG_AUTH, auth)?;
    }
    for (tag, offset) in [
        (TAG_COMMERR, G_COMMERR),
        (TAG_SCOMERR, G_SCOMERR),
        (TAG_PINGRSLT, G_PINGRSLT),
        (TAG_STALLCNT, G_STALLCNT),
        (TAG_CERRSTAT, G_CERRSTAT),
        (TAG_CERRFLGS, G_CERRFLGS),
    ] {
        let value = c.lw(comm.wrapping_add(offset));
        record.set_number(c, tag, value)?;
    }
    let flag = |c: &mut Cpu, at: u32| u64::from(c.lw(at) != 0);
    let did_not_finish = players.map(|player| flag(c, DNF_TABLE.wrapping_add(player)));
    let results_locked = read_game_mode_man(c, manager, |m| m.are_results_locked) != 0;
    let did_quit = |ending: &Ending| u64::from(ending.quit_word != 0);
    let flags = [
        (TAG_DIDQUIT[0], did_quit(&endings[0])),
        (TAG_DIDQUIT[1], did_quit(&endings[1])),
        (TAG_FINISH[0], endings[0].finished.into()),
        (TAG_FINISH[1], endings[1].finished.into()),
        (TAG_DNF[0], did_not_finish[0]),
        (TAG_DNF[1], did_not_finish[1]),
    ];
    set_numbers(c, &mut record, &flags)?;
    c.g[V0][0] = record.set_number(c, TAG_RSLTSLCK, results_locked.into())?;

    let track = call_wide(c, BE_NEW_RACE_INT_GET_TRACK, [sx(race)])?;
    record.set_number(c, TAG_RACETRA0, track)?;
    let kind = c.lb(EVENT_KIND_BYTE);
    let event = if EVENT_TRACKS.contains(&(track as u32)) {
        u64::from(kind != KIND_TIMED)
    } else {
        kind
    };
    record.set_number(c, TAG_RACEEVE0, event)?;
    let comm = game_comm(c);
    let desync = c.lw(comm.wrapping_add(G_DESYNC));
    record.set_number(c, TAG_DESYNC, desync)?;

    let characters = [c.lw(PLAYER_CHARACTERS), endings[1].character];
    let tag_result = if event != 0 { TAG_SCORE } else { TAG_RACETIM };
    for (rider, ending) in endings.iter().enumerate() {
        let name = c.lw(name_at(rider as u32));
        let result = c.lw(SCORE_TABLE.wrapping_add(players[rider]));
        let character = (TAG_CHARACTER[rider], characters[rider]);
        let result = (tag_result[rider], result);
        // The second rider's character and result come before the name.
        if rider == 1 {
            set_numbers(c, &mut record, &[character, result])?;
        }
        record.set_string(c, TAG_NAME[rider], name)?;
        let how = [
            (TAG_QUIT[rider], ending.quit),
            (TAG_CHEAT[rider], ending.cheat),
            (TAG_DISC[rider], ending.disconnected),
        ];
        set_numbers(c, &mut record, &how)?;
        if rider == 0 {
            set_numbers(c, &mut record, &[character, result])?;
        }
        let block = stats[seats[rider] as usize];
        c.g[V0][0] = set_stats(c, &mut record, block, rider)?;
    }

    let state = rd32(c, this.wrapping_add(L_STATE));
    // The record is lent to the send at the bottom of the old frame.
    lend(c, FRAME, |c, sp| {
        send_request(
            c,
            sx(this),
            sp,
            &record,
            state,
            u32::from_be_bytes(*b"rank"),
            RANK_CALLBACK,
        )
    })?;
    post_plain_event(c, this, EVENT_REPORT_SENT)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_lobby_man_send_race_report(c: &mut Cpu) {
    adapt(c, e_lobby_man_send_race_report)
}

fn e_lobby_man_send_race_report(c: &mut Cpu, a: &Args) -> Done {
    let players = [a.w(2), a.w(3)];
    let stats = [a.w(4), a.w(5)];
    Ok(Out::raw(lobby_man_send_race_report(
        c,
        a.w(0),
        a.w(1) != 0,
        players,
        stats,
    )?))
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0025_fd50,
    a_lobby_man_send_race_report,
    "LobbyMan_SendRaceReport",
)];

// The requests, with the shared fixture.
#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::tagsunk_17::lobby_fixture::{
        Clock, LOBBY, ROOM, answer, boundary, clock, interrupt, poke, put32, setup, text,
    };

    const COMM: u32 = ROOM;
    const LIBRARY: u32 = ROOM + 0x204;
    const NEXT_LIBRARY: u32 = ROOM + 0x304;
    const RESULTS: u32 = ROOM + 0x408;
    const NEXT_RESULTS: u32 = ROOM + 0x508;
    /// `GameModeMan::are_results_locked`.
    const RESULTS_LOCKED: u32 = 0x9c;
    const BLOCKS: [u32; 2] = [ROOM + 0x60c, ROOM + 0x810];
    const NEXT_COMM: u32 = ROOM + 0xa14;

    /// The game data a report reads, in place of the synthetic image's words: the field names
    /// (short ones of our own: the old field writers build each field in a frame of their own,
    /// which a name of hash words overruns), the date format (0x496a40) and the month lengths
    /// (0x4969e0, the row of a 366-day year first) of `TagFieldSetDate`.
    fn report_data(c: &mut Cpu) {
        use crate::difftest::{put_c_str, put_words};
        let names: &[(u64, &str)] = &[
            (TAG_WHEN, "WHEN"),
            (TAG_REPT, "REPT"),
            (TAG_AUTH, "AUTH"),
            (TAG_COMMERR, "COMMERR"),
            (TAG_SCOMERR, "SCOMERR"),
            (TAG_PINGRSLT, "PINGRSLT"),
            (TAG_STALLCNT, "STALLCNT"),
            (TAG_CERRSTAT, "CERRSTAT"),
            (TAG_CERRFLGS, "CERRFLGS"),
            (TAG_DIDQUIT[0], "DIDQUIT0"),
            (TAG_DIDQUIT[1], "DIDQUIT1"),
            (TAG_RSLTSLCK, "RSLTSLCK"),
            (TAG_RACETRA0, "RACETRA0"),
            (TAG_RACEEVE0, "RACEEVE0"),
            (TAG_DESYNC, "DESYNC"),
            (TAG_FINISH[0], "FIN0"),
            (TAG_FINISH[1], "FIN1"),
            (TAG_DNF[0], "DNF0"),
            (TAG_DNF[1], "DNF1"),
            (TAG_NAME[0], "NAME0"),
            (TAG_NAME[1], "NAME1"),
            (TAG_QUIT[0], "QUIT0"),
            (TAG_QUIT[1], "QUIT1"),
            (TAG_CHEAT[0], "CHEAT0"),
            (TAG_CHEAT[1], "CHEAT1"),
            (TAG_DISC[0], "DISC0"),
            (TAG_DISC[1], "DISC1"),
            (TAG_CHARACTER[0], "CHAR0"),
            (TAG_CHARACTER[1], "CHAR1"),
            (TAG_RACETIM[0], "RACETIM0"),
            (TAG_RACETIM[1], "RACETIM1"),
            (TAG_SCORE[0], "SCORE0"),
            (TAG_SCORE[1], "SCORE1"),
            (TAG_POINTS[0], "PTS0"),
            (TAG_POINTS[1], "PTS1"),
        ];
        for &(at, name) in names {
            put_c_str(c, at as u32, name);
        }
        let count = STAT_WORDS.len() + STAT_FLOATS.len() + STAT_MORE_WORDS.len() + 2;
        for (rider, first) in TAG_STATS.into_iter().enumerate() {
            for k in 0..count as u64 {
                let at = (first + k * TAG_STATS_STEP) as u32;
                put_c_str(c, at, &format!("S{rider}{k:02}"));
            }
        }
        put_c_str(c, 0x0049_6a40, "%d.%d.%d %d:%02d:%02d");
        let common: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
        let mut leap = common;
        leap[1] = 29;
        put_words(c, 0x0049_69e0, &leap);
        put_words(c, 0x0049_69e0 + 0x30, &common);
    }

    /// The 0x200 flag cases of a report. `wide` puts the flags in the upper half of their words.
    fn race(c: &mut Cpu, seed: u32) {
        use crate::difftest::{GAME_GP, adopt_stale, fill};
        use ssx3_game_base::gamemode::GameModeMan;
        let mut rng = setup(c, seed, 0x0025_fd50, RECORD_SIZE);
        report_data(c);
        let bit = |n: u32| (seed >> n & 1) << (seed % 31);
        fill(c, &mut rng, ROOM, 0xc00 / 4);
        put32(c, GAME_GP - GP_GAME_COMM, COMM);
        put32(c, GAME_GP - GP_APPLICATION, LIBRARY);
        // Another library after the query, with other results.
        put32(c, LIBRARY + BE_INTERFACE_OBJECT, 0x8000_1230);
        put32(c, LIBRARY + APP_MODE_MAN, RESULTS);
        put32(c, NEXT_LIBRARY + APP_MODE_MAN, NEXT_RESULTS);
        poke(c, 2, GAME_GP - GP_APPLICATION, NEXT_LIBRARY);
        put32(c, PLAYER_FIRST_SEAT, bit(0));
        put32(c, COMM + G_SCOMERR, bit(1));
        put32(c, COMM + G_PINGRSLT, bit(2));
        for seat in 0..2 {
            put32(c, COMM + G_FINISHED + 4 * seat, bit(3 + seat));
            put32(c, COMM + G_DID_QUIT + 4 * seat, bit(5 + seat));
            if seed >> (7 + seat) & 1 == 0 {
                put32(c, COMM + G_LEFT_TIME + 4 * seat, 0);
            }
            put32(c, PLAYER_CHARACTERS + 4 * seat, 0x8000_0007 + seat);
        }
        // Neither seat's finish tells whether the results are locked.
        let locked = bit(4) ^ bit(6);
        put32(c, NEXT_RESULTS + RESULTS_LOCKED, locked);
        put32(c, RESULTS + RESULTS_LOCKED, u32::from(locked == 0));
        adopt_stale::<GameModeMan>(c, NEXT_RESULTS);
        for player in 0..4 {
            put32(c, DNF_TABLE + 4 * player, (seed >> player & 1) << 31);
            put32(c, SCORE_TABLE + 4 * player, 0x7fff_fff0 + 9 * player);
        }
        for (slot, at, name) in [
            (0, L_NAMES, &b"mac f"[..]),
            (1, L_NAMES + 4, b"kaori"),
            (2, L_AUTH, b"$a b"),
        ] {
            let name = text(c, slot, name);
            put32(c, LOBBY + at, name);
        }
        // No date asks for the time.
        put32(
            c,
            LOBBY + L_DATE,
            if seed % 8 == 7 { 0 } else { 0x3fff_0000 + seed },
        );
        // Tracks at and around the three where the kind only tells a timed race.
        let track = [0xd, 0xe, 0xf, 0x10, 0x11, u32::MAX, 0][(seed % 7) as usize];
        answer(c, 3, 0x7654_3210_0000_0000 | u64::from(track));
        c.bus
            .write8(EVENT_KIND_BYTE, [4, 0, 1, 5, 0x84][(seed % 5) as usize]);
        // Read after the track, from another object, unlike the endings.
        poke(c, 3, GAME_GP - GP_GAME_COMM, NEXT_COMM);
        put32(c, NEXT_COMM + G_DESYNC, 0x8000_0001);
        poke(c, 3, PLAYER_CHARACTERS, 0x8000_0003);
        poke(c, 3, PLAYER_CHARACTERS + 4, 0x8000_0004);
        poke(c, 3, COMM + G_CHEAT, 5);
        poke(c, 3, COMM + G_CHEAT + 4, 6);
        poke(c, 3, DNF_TABLE, 7);
        for i in 0..6 {
            poke(c, i, LOBBY + L_STATE, 0x8000_0020 + i);
        }
        for (i, block) in BLOCKS.iter().enumerate() {
            for (j, offset) in STAT_FLOATS.iter().enumerate() {
                const FLOATS: [f32; 9] =
                    [0.0, 0.99, 1.5, -3.0, 65535.9, 2147483648.0, 4e9, 5e9, 1e-39];
                let value = FLOATS[(seed as usize + i + j) % 9];
                put32(c, block + offset, value.to_bits());
            }
        }
        c.g[A1][0] = 0x1234_5678_0000_0000 | u64::from(seed / 3 % 2) << 31;
        c.g[A2][0] = 0x1234_5678_0000_0000 | u64::from(seed / 2 % 4);
        c.g[A3][0] = 0x1234_5678_0000_0000 | u64::from(seed / 5 % 4);
        c.g[T0][0] = 0x1234_5678_0000_0000 | u64::from(BLOCKS[0]);
        c.g[T1][0] = 0x1234_5678_0000_0000 | u64::from(BLOCKS[1]);
    }

    // Both seats, each way to end for each rider, lost connections on both sides, the timed and
    // the scored event, and each call interrupted from both seats. Long names then fill the record,
    // so the fields at its end drop out one after the other. Last, a report without a date asks the
    // clock, which finds the other seat's quit word in v0.
    #[test]
    fn lobby_man_send_race_report_boundary() {
        const FLAGS: u32 = 0x200;
        const NORMAL: u32 = FLAGS + 2;
        const CALLS: u32 = 7;
        const INTERRUPTED: u32 = NORMAL + 4 * CALLS;
        const LONG: u32 = 16;
        const UNDATED: u32 = INTERRUPTED + LONG;
        const CLOCKS: [Clock; 4] = [
            Clock::Answers,
            Clock::AnswersZero,
            Clock::KeepsV0,
            Clock::Unwinds,
        ];
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_send_race_report,
            UNDATED + 2 * CLOCKS.len() as u32,
            &|c, seed| {
                race(c, seed);
                match seed.checked_sub(FLAGS) {
                    None => {}
                    Some(case @ 0..=1) => put32(c, LOBBY + L_STATE, case * 0x1_0000),
                    Some(_) if seed >= UNDATED => {
                        let n = seed - UNDATED;
                        put32(c, LOBBY + L_DATE, 0);
                        put32(c, PLAYER_FIRST_SEAT, n % 2);
                        put32(c, COMM + G_DID_QUIT, 0x8765_4321);
                        put32(c, COMM + G_DID_QUIT + 4, 0x9abc_def0);
                        clock(c, CLOCKS[n as usize / 2]);
                    }
                    Some(_) if seed >= INTERRUPTED => {
                        let len = 0x60 + 0x10 * (seed - INTERRUPTED) as usize;
                        for slot in 0..3 {
                            text(c, slot, &vec![b'e'; len]);
                        }
                    }
                    Some(_) => {
                        let n = seed - NORMAL;
                        put32(c, PLAYER_FIRST_SEAT, n / (2 * CALLS));
                        interrupt(c, n, CALLS);
                    }
                }
            },
        );
    }
}
