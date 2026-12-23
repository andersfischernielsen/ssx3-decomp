//! `tagsunk_14` (dirtysock): the LobbyMan message and game-start handlers, native
//! (cluster n21, list `list-n21-dirtysock-tagsunk-14`).
//!
//! `LobbyMan_OnGameStart` (0x25a1d0) reads its reply into Rust values and lends each text to the
//! calls that read it, at its old place in the frame.
//!
//! Held out of `TYPED` under Rule 4, the old body stays installed:
//! - `LobbyMan_OnMessage` (0x00259b10): its `0x430`-byte frame holds five legacy-written
//!   regions:
//!   - `sp+0x40..0x13f` (0x100 bytes): sender name, written by legacy `TagFieldGetString`
//!     (0x003ed378), then passed across `LobbyMan_CancelChallenge`, `LobbyMan_ChalRequestHost`,
//!     `LobbyMan_ChalRequestJoin`, `LobbyMan_PostChatEvent`, `BuddyMan_OnChallengeReceived` and
//!     `strcmp` (0x004165a8).
//!   - `sp+0x140..0x23f` (0x100 bytes): text, written by `TagFieldGetStringUnescaped`
//!     (0x00259310), then passed to `LobbyMan_PostChatEvent` and lent as the `C_BxString`
//!     source to `C_BxString_ctor_cstr` (0x003182d8) / `C_BxString_op_plus_str_cstr`
//!     (0x00318630) / `C_BxString_dtor` (0x00318260).
//!   - `sp+0x240..0x33f` (0x100 bytes): parsed command line, written by legacy `sscanf`
//!     (0x004178b0), then passed to `strcmp` for the `lockChal`/`decline`/`ignore`/`badversion`/
//!     `abortChal` dispatch and to the `C_BxString` temporary in the `cast` path.
//!   - `sp+0x340..0x38f`: parsed version tag, written by legacy `sscanf` (0x004178b0), then
//!     passed to `strcmp` against `cCommSystem_GetVersionTag`.
//!   - `sp+0x3a0..0x3cf`: twelve parsed ints, written by legacy `sscanf` through its out-pointers
//!     (`a2` = `sp+0x240`, `a3`/`t0`..`t3` and `sp+0x0`..`sp+0x38` = `sp+0x3a0`..`sp+0x3cc`), then
//!     read back by typed `lw` at `sp+0x3ac`..`sp+0x3cc` (and `sp+0x3bc` in the inlined buddy
//!     manager getter) and passed to `BuddyMan_OnChallengeReceived`.
//!   Frontier: the `sscanf` out-record set `sp+0x240`, `sp+0x340`, `sp+0x3a0..0x3cf` and the
//!   legacy tag-string buffers `sp+0x40`, `sp+0x140` across calls.
//!
//! Kernel services: none in either old body.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::tags::write_text;
use crate::tags_3::tag_field_get_address;
use crate::tags_4::tag_field_get_date;
use crate::tagsunk_17::{
    post_plain_event, reply_field, reply_number, reply_text, set_string, C_BX_STRING_ASSIGN_CSTR,
};
use crate::tagsunk_2::{call_wide, request_frame};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_MAN_LOOKUP_PEER_ADDR: u32 = 0x0025_a730;
const LOBBY_MAN_SETUP_NET_RACE: u32 = 0x0025_9098;
const NET_GET_GAME_SETUP: u32 = 0x0025_91d0;
const NET_ABORT_GAME_SETUP: u32 = 0x0026_3ba8;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NEW_RACE_SET_EVENT_TYPE: u32 = 0x0014_4df0;
const BE_NEW_RACE_SET_EVENT: u32 = 0x0014_51e8;
const BE_NEW_RACE_SET_NUM_AI_RIDERS: u32 = 0x0014_4d98;

// --- Guest data and offsets. -------------------------------------------------------------------

const KEY_NAME: u32 = 0x004a_2f58;
const KEY_SELF: u32 = 0x004a_2f60;
const KEY_HOST: u32 = 0x004a_2f68;
const KEY_OPPO: u32 = 0x004a_2f70;
const KEY_AUTH: u32 = 0x004a_2f78;
const KEY_WHEN: u32 = 0x004a_2f80;
const KEY_P1: u32 = 0x004a_2f88;
const KEY_P2: u32 = 0x004a_2f90;
const KEY_FROM: u32 = 0x004a_2f98;
const KEY_ADDR: u32 = 0x004a_2fa0;
const KEY_SEED: u32 = 0x004a_2fa8;

// `LobbyMan` fields used here.
const L_STATE: u32 = 0x00;
const L_GAME_NAME: u32 = 0x88;
const L_HOST_NAME: u32 = 0x90;
const L_OPPONENT_NAME: u32 = 0x94;
const L_PEER_NAME: u32 = 0x98;
const L_AUTH: u32 = 0x9c;
const L_START_TIME: u32 = 0xa0;
const L_MATCH_TYPE: u32 = 0xa4;
const L_HOST_ADDRESS: u32 = 0xa8;
const L_OPPONENT_ADDRESS: u32 = 0xac;
const L_SEED: u32 = 0xb0;
const L_IS_HOST: u32 = 0xb4;

// Values of the lobby state.
const STATE_QUICKMATCH_OK: u32 = 0x14;
const STATE_CHALLENGE_JOIN: u32 = 0x18;
const STATE_GAME_SETUP: u32 = 0x19;

/// The library's interface to the next race, and the world that owns the library.
const INTERFACE_NEW_RACE: u64 = 0;
const INTERFACE_7: u64 = 7;
const GP_WORLD: u32 = 0x848;
const WORLD_LIBRARY: u32 = 0x78;
/// `gp - 0x1f38`: an event was picked, so the loader does not pick one.
const GP_EVENT_STARTED: u32 = 0x1f38;
const TRACK_INDEX: u32 = 0x0053_5c08;
/// The rows of the game's track table (0x43d950) and of its event table (0x43e978).
const TRACKS: u64 = 23;
const EVENTS: u64 = 14;
const EVENT_OPTIONS: u32 = 0x0053_08d0;
const AI_RIDERS_FLAG: u32 = 0x0053_4b34;

// --- LobbyMan_OnGameStart. ---------------------------------------------------------------------

/// `void LobbyMan_OnGameStart(LobbyMan* self, sMessage* msg)` (0x25a1d0): keep who plays whom and
/// where, then set up the race, or abort it if the lobby did not wait for one. The original also
/// went on with a track or an event outside the game's tables. That is aborted as well.
pub fn lobby_man_on_game_start(c: &mut Cpu, this: u64, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x6d0;
    const HOST_AT: u32 = 0x200;
    const OPPONENT_AT: u32 = 0x300;
    const AUTH_AT: u32 = 0x400;
    const EVENT_GAME_START: u32 = 0xef;
    let lobby = this as u32;
    let state_at = lobby.wrapping_add(L_STATE);
    request_frame(c, FRAME, |c, sp| {
        let [name, own, host, opponent, auth] =
            [KEY_NAME, KEY_SELF, KEY_HOST, KEY_OPPO, KEY_AUTH].map(|key| reply_text(c, msg, key));
        let when = reply_field(c, msg, KEY_WHEN);
        let when = tag_field_get_date(c, sx(when), 0)?;
        c.sw(lobby.wrapping_add(L_START_TIME), when);
        let track = reply_number(c, msg, KEY_P1, u64::MAX);
        let event = reply_number(c, msg, KEY_P2, u64::MAX);
        let track_text = reply_text(c, msg, KEY_P1);

        let host_at = sp.wrapping_add(HOST_AT);
        let opponent_at = sp.wrapping_add(OPPONENT_AT);
        for (key, at, player, address) in [
            (KEY_FROM, host_at, &host, L_HOST_ADDRESS),
            (KEY_ADDR, opponent_at, &opponent, L_OPPONENT_ADDRESS),
        ] {
            let field = reply_field(c, msg, key);
            let default = tag_field_get_address(c, field, 0);
            write_text(c, at, player.text());
            c.g[V0][0] = default;
            let found = call_wide(c, LOBBY_MAN_LOOKUP_PEER_ADDR, [this, sx(at), default])?;
            c.sw(lobby.wrapping_add(address), found);
        }
        let assign = |c: &mut Cpu, string: u32, at: u32, text: &[u8]| {
            let string = lobby.wrapping_add(string);
            set_string(c, C_BX_STRING_ASSIGN_CSTR, string, at, text)
        };
        assign(c, L_GAME_NAME, sp, name.text())?;
        assign(c, L_HOST_NAME, host_at, host.text())?;
        assign(c, L_OPPONENT_NAME, opponent_at, opponent.text())?;
        assign(c, L_AUTH, sp.wrapping_add(AUTH_AT), auth.text())?;
        let is_host = own.text() == host.text();
        c.sw(lobby.wrapping_add(L_IS_HOST), is_host.into());
        c.g[V0][0] = is_host.into();
        let (peer_at, peer) = if is_host {
            (opponent_at, &opponent)
        } else {
            (host_at, &host)
        };
        assign(c, L_PEER_NAME, peer_at, peer.text())?;
        let seed = reply_number(c, msg, KEY_SEED, 0);
        c.sw(lobby.wrapping_add(L_SEED), seed);

        let state = c.lw(state_at);
        c.sw(state_at, STATE_GAME_SETUP.into());
        let waits = state == STATE_CHALLENGE_JOIN.into() || state == STATE_QUICKMATCH_OK.into();
        let picks_race = !track_text.text().is_empty();
        if !waits || picks_race && (track >= TRACKS || event >= EVENTS) {
            c.g[V0][0] = STATE_GAME_SETUP.into();
            let setup = call_wide(c, NET_GET_GAME_SETUP, [])?;
            return call_wide(c, NET_ABORT_GAME_SETUP, [setup, 0]);
        }
        c.g[V0][0] = track_text.text().len() as u64;
        if picks_race {
            choose_race(c, track, event)?;
        }
        let setup = call_wide(c, NET_GET_GAME_SETUP, [])?;
        let match_type = c.lw(lobby.wrapping_add(L_MATCH_TYPE));
        call_wide(c, LOBBY_MAN_SETUP_NET_RACE, [setup, match_type, 0])?;
        post_plain_event(c, lobby, EVENT_GAME_START)
    })
}

/// Give the next race the track and the event the server picked, without computer riders.
fn choose_race(c: &mut Cpu, track: u64, requested: u64) -> R<()> {
    const FIRST_SPECIAL_TRACK: u32 = 0xe;
    const SPECIAL_TRACKS: u32 = 3;
    const ONLINE_OPTIONS: u64 = 0x1c0;
    let library = call_wide(c, BE_LIBRARY_GET_INSTANCE, [])?;
    let race = call_wide(c, BE_LIBRARY_GET_INTERFACE, [library, INTERFACE_NEW_RACE])?;
    let race_at = race as u32;
    let special_track = (track as u32).wrapping_sub(FIRST_SPECIAL_TRACK) < SPECIAL_TRACKS;
    let (event_type, event) = match (requested, special_track) {
        (0, true) => (5, 4),
        (1, true) => (6, 5),
        (1, false) => (1, requested),
        (2, _) => (3, requested),
        (3, _) => (2, requested),
        _ => (0, requested),
    };
    // What choosing leaves behind. The original gives it to the setter unseen.
    c.g[V0][0] = match requested {
        0 | 1 => special_track.into(),
        _ => 3,
    };
    call_wide(c, BE_NEW_RACE_SET_EVENT_TYPE, [race, event_type])?;
    call_wide(c, BE_NEW_RACE_SET_EVENT, [race, event])?;
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(GP_WORLD)) as u32;
    c.sw(TRACK_INDEX, track);
    c.sw(gp.wrapping_sub(GP_EVENT_STARTED), 1);
    c.g[V0][0] = 1;
    let library = c.lw(world.wrapping_add(WORLD_LIBRARY));
    call_wide(c, BE_LIBRARY_GET_INTERFACE, [library, INTERFACE_7])?;
    let ai_riders = c.lw(AI_RIDERS_FLAG);
    c.g[V0][0] = ai_riders;
    if ai_riders != 0 {
        let options = c.lw(EVENT_OPTIONS) | ONLINE_OPTIONS;
        c.sw(EVENT_OPTIONS, options);
        c.g[V0][0] = options;
        call_wide(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, [race, 0])?;
        let virtuals = c.lw(race_at.wrapping_add(0xc)) as u32;
        // The first virtual function: how far to move the object, then its address.
        let object = race_at.wrapping_add(c.lh(virtuals.wrapping_add(8)) as u32);
        let target = c.lw(virtuals.wrapping_add(0xc));
        c.g[V0][0] = target;
        call_wide(c, target as u32, [sx(object)])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_lobby_man_on_game_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = lobby_man_on_game_start(c, arg64(c, 0), arg(c, 1)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0025_a1d0,
    a_lobby_man_on_game_start,
    "LobbyMan_OnGameStart",
)];

#[cfg(all(test, feature = "ee-reference"))]
mod reply_tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        answer, boundary, calls, clock, interrupt, poke, put32, reply, run_abort, value, Clock,
        Field, EVENT, LIST, LOBBY, NODE, ROOM, ROUNDS, VALUES,
    };

    const RACE: u32 = ROOM + 0x100;
    const VIRTUALS: u32 = ROOM + 0x200;
    const WORLD: u32 = ROOM + 0x300;
    /// Any recorded routine with one argument.
    const VIRTUAL: u32 = 0x0014_4be0;

    // The call numbers of a full run.
    const GET_INSTANCE: u32 = 7;
    const GET_RACE: u32 = 8;
    const GET_SETUP: u32 = 14;

    fn start(c: &mut Cpu, seed: u32, state: u32, flag: u32, fields: &[Field]) {
        reply(c, seed, 0x0025_a1d0, 0, fields);
        put32(c, LOBBY + L_STATE, state);
        put32(c, AI_RIDERS_FLAG, flag);
        put32(c, EVENT_OPTIONS, 0x8000_0042);
        put32(c, TRACK_INDEX, 0x5555_aaaa);
        put32(c, GAME_GP - GP_EVENT_STARTED, 0);
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, WORLD + WORLD_LIBRARY, 0x8123_4567);
        answer(c, GET_INSTANCE, 0x1234_5678_8765_4321);
        answer(c, GET_RACE, 0x1234_5678_0000_0000 | sx(RACE));
        put32(c, RACE + 0xc, VIRTUALS);
        put32(c, VIRTUALS + 8, 0x0001_0000 | (0x1_0000 - 0x24));
        put32(c, VIRTUALS + 0xc, VIRTUAL);
    }

    // Every kind of text in every field, host and guest, and every way to give an address, a time
    // and a seed.
    #[test]
    fn lobby_man_on_game_start_texts_boundary() {
        const TIMES: [Option<&[u8]>; 5] = [
            None,
            Some(b"$41c0ffee"),
            Some(b"1072915200"),
            Some(b"2004-1-2 3:4:5"),
            Some(b"never"),
        ];
        const ADDRESSES: [Option<&[u8]>; 3] = [None, Some(b"10.0.0.255"), Some(b"200.1.2.3")];
        const SEEDS: [Option<&[u8]>; 4] = [None, Some(b"-1"), Some(b"$ffffffff"), Some(b"99")];
        boundary(
            s06::f_0025a1d0__generated,
            a_lobby_man_on_game_start,
            5 * VALUES,
            &|c, seed| {
                let n = seed as usize;
                let texts: Vec<_> = (0..5)
                    .map(|i| value(seed + i * (seed / VALUES), 0x100))
                    .collect();
                let [name, own, host, oppo, auth] = &texts[..] else {
                    unreachable!()
                };
                let fields = [
                    ("NAME", name.as_deref()),
                    ("SELF", own.as_deref()),
                    ("HOST", host.as_deref()),
                    ("OPPO", oppo.as_deref()),
                    ("AUTH", auth.as_deref()),
                    ("WHEN", TIMES[n % TIMES.len()]),
                    ("FROM", ADDRESSES[n % 3]),
                    ("ADDR", ADDRESSES[(n + 1) % 3]),
                    ("SEED", SEEDS[n % 4]),
                ];
                start(c, seed, STATE_CHALLENGE_JOIN, 1, &fields);
            },
        );
    }

    // A date is converted, and the clock is asked when the reply has no usable time.
    #[test]
    fn lobby_man_on_game_start_clock_boundary() {
        const TIMES: [Option<&[u8]>; 7] = [
            None,
            Some(b""),
            Some(b"0"),
            Some(b"$"),
            Some(b"never"),
            Some(b"1969-1-2 3:4:5"),
            Some(b"2004-1-2 3:4:5"),
        ];
        const CLOCKS: [Clock; 4] = [
            Clock::Answers,
            Clock::AnswersZero,
            Clock::KeepsV0,
            Clock::Unwinds,
        ];
        boundary(
            s06::f_0025a1d0__generated,
            a_lobby_man_on_game_start,
            (TIMES.len() * CLOCKS.len()) as u32,
            &|c, seed| {
                let n = seed as usize;
                let fields = [
                    ("NAME", Some(&b"game"[..])),
                    ("WHEN", TIMES[n % TIMES.len()]),
                ];
                start(c, seed, STATE_CHALLENGE_JOIN, 0, &fields);
                put32(c, LOBBY + L_START_TIME, 0x7777_7777);
                clock(c, CLOCKS[n / TIMES.len()]);
            },
        );
    }

    /// Events outside the table, among them one whose row would wrap into it.
    const NO_EVENTS: [Option<&[u8]>; 7] = [
        Some(b"14"),
        Some(b"-1"),
        Some(b"-2147483648"),
        Some(b"2147483647"),
        Some(b"1073741825"),
        Some(b"4294967295"),
        None,
    ];

    // Each event with a plain and a special track, on both sides of the range, in each state.
    // Without a track nobody looks at the event.
    #[test]
    fn lobby_man_on_game_start_race_boundary() {
        const EVENTS: [Option<&[u8]>; 7] = [
            Some(b"0"),
            Some(b"1"),
            Some(b"2"),
            Some(b"3"),
            Some(b"4"),
            Some(b"13"),
            Some(b"4294967297"),
        ];
        let long = [b"14", &[b'x'; 0x110][..]].concat();
        const NO_TRACK: usize = 8;
        let tracks: [Option<&[u8]>; NO_TRACK + 2] = [
            Some(b"13"),
            Some(b"14"),
            Some(b"16"),
            Some(b"17"),
            Some(b"0"),
            Some(b"22"),
            Some(b"4294967311"),
            Some(&long),
            Some(b""),
            None,
        ];
        const STATES: [u32; 5] = [STATE_CHALLENGE_JOIN, STATE_QUICKMATCH_OK, 0x15, 0, 0x1_0018];
        // Without the riders' flag two calls are left out.
        const CALLS: [u32; 2] = [16, 18];
        const PAIRS: u32 = 2 * 2 * (NO_TRACK as u32 + 2) * EVENTS.len() as u32;
        const SETUPS: u32 = PAIRS + STATES.len() as u32;
        const ABORT_CALLS: u32 = 9;
        const STOPS: u32 = 2 * ROUNDS * (CALLS[0] + CALLS[1]);
        boundary(
            s06::f_0025a1d0__generated,
            a_lobby_man_on_game_start,
            SETUPS + STOPS + 2 * ROUNDS * ABORT_CALLS,
            &|c, seed| {
                let mut state = STATES[(seed % 2) as usize];
                let (mut event, mut track) = (EVENTS[1], tracks[1]);
                let (mut has_flag, mut hosts) = (true, seed % 3 == 0);
                // Every call interrupted, for host and guest, with and without the flag.
                let mut stop = None;
                if seed < PAIRS {
                    has_flag = seed / 2 % 2 == 0;
                    let pair = seed as usize / 4;
                    event = EVENTS[pair % EVENTS.len()];
                    let n = pair / EVENTS.len();
                    track = tracks[n];
                    if n >= NO_TRACK {
                        event = NO_EVENTS[pair % NO_EVENTS.len()];
                    }
                } else if seed < SETUPS {
                    state = STATES[(seed - PAIRS) as usize];
                } else if seed < SETUPS + STOPS {
                    let n = seed - SETUPS;
                    hosts = n / (STOPS / 2) == 1;
                    let n = n % (STOPS / 2);
                    has_flag = n >= ROUNDS * CALLS[0];
                    stop = Some(match n.checked_sub(ROUNDS * CALLS[0]) {
                        None => (n, CALLS[0]),
                        Some(n) => (n, CALLS[1]),
                    });
                } else {
                    let n = seed - SETUPS - STOPS;
                    state = 1;
                    hosts = n / (ROUNDS * ABORT_CALLS) == 1;
                    stop = Some((n % (ROUNDS * ABORT_CALLS), ABORT_CALLS));
                }
                let flag = u32::from(has_flag) << (seed % 32);
                let fields = [
                    ("NAME", Some(&b"game"[..])),
                    ("SELF", Some(if hosts { b"me" } else { b"you" })),
                    ("HOST", Some(b"me")),
                    ("OPPO", Some(b"you")),
                    ("P1", track),
                    ("P2", event),
                ];
                // The state counts once the peer is known.
                let early = if seed < PAIRS { 1 } else { state };
                start(c, seed, early, flag, &fields);
                poke(c, 2, LOBBY + L_IS_HOST, 0x77);
                if seed < PAIRS {
                    poke(c, 6, LOBBY + L_STATE, state);
                    poke(c, GET_SETUP, LOBBY + L_MATCH_TYPE, 0x8000_0000 | seed);
                    poke(c, GET_RACE + 2, GAME_GP - GP_WORLD, WORLD + 0x40);
                    put32(c, WORLD + 0x40 + WORLD_LIBRARY, seed);
                    poke(c, GET_RACE + 4, EVENT_OPTIONS, seed);
                } else if let Some((n, calls)) = stop {
                    interrupt(c, n, calls);
                }
            },
        );
    }

    // A race outside the tables goes the way of a race that nobody waits for.
    #[test]
    fn lobby_man_on_game_start_unknown_race_boundary() {
        const NO_TRACKS: [Option<&[u8]>; 6] = [
            Some(b"23"),
            Some(b"-1"),
            Some(b"-2147483648"),
            Some(b"2147483647"),
            // Its row would wrap into the table.
            Some(b"1073741824"),
            Some(b"4294967295"),
        ];
        const KNOWN: Option<&[u8]> = Some(b"1");
        const CASES: u32 = (NO_TRACKS.len() + NO_EVENTS.len() + 1) as u32;
        boundary(
            |c| {
                put32(c, LOBBY + L_STATE, 1);
                s06::f_0025a1d0__generated(c)
            },
            a_lobby_man_on_game_start,
            2 * 2 * CASES,
            &|c, seed| {
                let n = (seed / 4) as usize;
                let own: &[u8] = if seed / 2 % 2 == 0 { b"me" } else { b"you" };
                let (track, event) = match n.checked_sub(NO_TRACKS.len()) {
                    None => (NO_TRACKS[n], KNOWN),
                    Some(n) if n < NO_EVENTS.len() => (KNOWN, NO_EVENTS[n]),
                    Some(_) => (NO_TRACKS[0], NO_EVENTS[0]),
                };
                let state = [STATE_CHALLENGE_JOIN, STATE_QUICKMATCH_OK][(seed % 2) as usize];
                let fields = [
                    ("SELF", Some(own)),
                    ("HOST", Some(b"me")),
                    ("P1", track),
                    ("P2", event),
                ];
                start(c, seed, state, 1, &fields);
            },
        );
    }

    // The abort as it is installed, with only its message to the server recorded: the lobby is ready
    // again and the player hears that the game did not start.
    #[test]
    fn lobby_man_on_game_start_unknown_race_is_aborted() {
        const SETUP: u32 = ROOM + 0x400;
        const CHANNELS: u32 = ROOM + 0x500;
        const REAL_FE: u32 = 0x7c;
        const GAME_SETUP: u32 = 0x000b_5abc;
        const GP_LOBBY_MAN: u32 = 0xc8;
        const GP_COMM_SYSTEM: u32 = 0x238;
        const GP_SETUP_MAN: u32 = 0x2dc;
        const LOBBY_API_SEND: u32 = 0x003e_8b10;
        const EA_MEM_ALLOC: u32 = 0x0031_7d70;
        const EVENT_NOT_STARTED: u32 = 0x112;
        const STATE_READY: u32 = 1;
        // Two addresses and five names come first.
        const SEND: u32 = 7;
        for state in [STATE_CHALLENGE_JOIN, STATE_QUICKMATCH_OK] {
            for own in [&b"me"[..], b"you"] {
                for (track, event) in [
                    (&b"23"[..], Some(&b"1"[..])),
                    (b"1", Some(b"14")),
                    (b"1", None),
                ] {
                    let mut c = crate::difftest::fresh();
                    let fields = [
                        ("SELF", Some(own)),
                        ("HOST", Some(b"me")),
                        ("P1", Some(track)),
                        ("P2", event),
                    ];
                    start(&mut c, 0, state, 1, &fields);
                    run_abort(&mut c);
                    put32(&mut c, WORLD + REAL_FE, SETUP - GAME_SETUP);
                    put32(&mut c, SETUP, 1);
                    put32(&mut c, SETUP + 4, 0);
                    put32(&mut c, CHANNELS, 0);
                    put32(&mut c, GAME_GP - GP_COMM_SYSTEM, CHANNELS);
                    put32(&mut c, GAME_GP - GP_LOBBY_MAN, LOBBY);
                    put32(&mut c, GAME_GP + GP_SETUP_MAN, 0);
                    // The lobby is ready only after the message.
                    poke(&mut c, SEND, LOBBY + L_STATE, 0x77);
                    let [ra, sp] = [RA, SP].map(|r| c.g[r][0]);
                    a_lobby_man_on_game_start(&mut c);

                    let sent = calls(&mut c);
                    let targets: Vec<_> = sent[SEND as usize..].iter().map(|call| call.0).collect();
                    assert_eq!(targets, [LOBBY_API_SEND, EA_MEM_ALLOC, EA_MEM_ALLOC]);
                    assert_eq!(
                        sent[SEND as usize].1[1],
                        u32::from_be_bytes(*b"chal").into()
                    );
                    assert_eq!(c.bus.read32(LOBBY + L_STATE), STATE_READY);
                    assert_eq!(c.bus.read32(SETUP), 0);
                    // The one event in the list.
                    assert_eq!(c.bus.read32(EVENT), EVENT_NOT_STARTED);
                    assert_eq!(c.bus.read32(NODE + 8), EVENT);
                    assert_eq!(c.bus.read32(NODE), LIST);
                    assert_eq!(c.bus.read32(LIST + 4), NODE);
                    // No race was chosen.
                    assert_eq!(c.bus.read32(TRACK_INDEX), 0x5555_aaaa);
                    assert_eq!(c.bus.read32(GAME_GP - GP_EVENT_STARTED), 0);
                    assert_eq!([c.pc.into(), c.g[SP][0]], [ra, sp]);
                }
            }
        }
    }
}
