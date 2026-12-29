//! `tagsunk_14` (dirtysock): the LobbyMan message and game-start handlers, native
//! (cluster n21, list `list-n21-dirtysock-tagsunk-14`).
//!
//! `LobbyMan_OnGameStart` (0x25a1d0) reads its reply into Rust values and lends each text to the
//! calls that read it, at its old place in the frame.
//!
//! `LobbyMan_OnMessage` (0x00259b10) reads the sender name and the text of the message into Rust
//! values, runs the `sscanf` of a private message natively ([`scan_command`]: the command word,
//! twelve numbers and the version tag are Rust values) and compares the command words in Rust. The
//! sender name and the text are lent to the register-level callees that read them at their old
//! places in a `0x430` frame (`sp+0x40` and `sp+0x140`); the `cBXString`s of the `cast` path are
//! Rust text values. A line that has fewer fields than the format reads leaves the missing ones
//! zero where the old body passed on its unwritten stack words.
//!
//! Kernel services: none in either old body.

use crate::abi::{arg, arg64};
use crate::buddyapi::guest_text;
use crate::call::Unwound;
use crate::tags::write_text;
use crate::tags_3::tag_field_get_address;
use crate::tags_4::tag_field_get_date;
use crate::tagsunk::unescaped_string;
use crate::tagsunk_2::call_wide;
use crate::tagsunk_17::{
    C_BX_STRING_ASSIGN_CSTR, EMPTY_STRING, post_plain_event, reply_field, reply_number, reply_text,
    set_string,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::bxstring as bx;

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
const GET_VERSION_TAG: u32 = 0x0025_5a10;
const LOBBY_MAN_SEND_PRIVATE_MESSAGE: u32 = 0x0025_fb80;
const LOBBY_MAN_CANCEL_CHALLENGE: u32 = 0x0025_f628;
const LOBBY_MAN_CHAL_REQUEST_HOST: u32 = 0x0025_fa48;
const LOBBY_MAN_CHAL_REQUEST_JOIN: u32 = 0x0025_fad0;
const LOBBY_MAN_RESET_CHAL_STATE: u32 = 0x0025_f858;
const LOBBY_MAN_POST_CHAT_EVENT: u32 = 0x0025_ab40;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_MAN_IS_BLOCKED: u32 = 0x0026_23b0;
const BUDDY_MAN_ON_CHALLENGE_RECEIVED: u32 = 0x0026_2af0;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_MAN_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const STRCASECMP: u32 = 0x0041_aa88;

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
/// The sender (`"N"`) and the text (`"T"`) of a lobby message.
const KEY_SENDER: u32 = 0x004a_2f38;
const KEY_MESSAGE_TEXT: u32 = 0x004a_2f48;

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
    let [name, own, host, opponent, auth] =
        [KEY_NAME, KEY_SELF, KEY_HOST, KEY_OPPO, KEY_AUTH].map(|key| reply_text(c, msg, key));
    let when = reply_field(c, msg, KEY_WHEN);
    let when = tag_field_get_date(c, sx(when), 0)?;
    c.sw(lobby.wrapping_add(L_START_TIME), when);
    let track = reply_number(c, msg, KEY_P1, u64::MAX);
    let event = reply_number(c, msg, KEY_P2, u64::MAX);
    let track_text = reply_text(c, msg, KEY_P1);

    // The texts are lent to the lookups and the assignments, at their old places in the frame.
    lend(c, FRAME, |c, sp| -> R<()> {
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
        Ok(())
    })?;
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

// --- LobbyMan_OnMessage. -----------------------------------------------------------------------

/// The fields of a private message's text: `"%s %d %d %d %d %d %d %d %d %s %d %d %d %d"` (command
/// word, eight numbers, the version tag, four more numbers).
#[derive(Debug, Default, PartialEq)]
struct Command {
    word: Vec<u8>,
    numbers: [u32; 12],
    version: Vec<u8>,
}

/// What `sscanf(text, "%s %d %d %d %d %d %d %d %d %s %d %d %d %d", ...)` stores: the fields up to
/// the first one the text does not have; the rest stay as they are here (zero, an empty text).
fn scan_command(text: &[u8]) -> Command {
    fn blank(byte: u8) -> bool {
        matches!(byte, b' ' | 9..=13)
    }
    fn word(text: &[u8], at: &mut usize) -> Option<Vec<u8>> {
        while text.get(*at).is_some_and(|&b| blank(b)) {
            *at += 1;
        }
        let start = *at;
        while text.get(*at).is_some_and(|&b| !blank(b)) {
            *at += 1;
        }
        (*at > start).then(|| text[start..*at].to_vec())
    }
    // `%d`: the digits go through the 64-bit `strtol`, which saturates, and the `int` gets its
    // low word.
    fn number(text: &[u8], at: &mut usize) -> Option<u32> {
        while text.get(*at).is_some_and(|&b| blank(b)) {
            *at += 1;
        }
        let negative = text.get(*at) == Some(&b'-');
        if matches!(text.get(*at), Some(b'-' | b'+')) {
            *at += 1;
        }
        let start = *at;
        let mut value: u64 = 0;
        while let Some(digit) = text.get(*at).filter(|b| b.is_ascii_digit()) {
            value = value
                .saturating_mul(10)
                .saturating_add(u64::from(digit - b'0'));
            *at += 1;
        }
        if *at == start {
            return None;
        }
        let value = value.min(i64::MAX as u64 + u64::from(negative));
        let signed = if negative {
            (value as i64).wrapping_neg()
        } else {
            value as i64
        };
        Some(signed as u32)
    }
    let mut out = Command::default();
    let mut at = 0;
    let Some(first) = word(text, &mut at) else {
        return out;
    };
    out.word = first;
    for i in 0..12 {
        if i == 8 {
            let Some(version) = word(text, &mut at) else {
                return out;
            };
            out.version = version;
        }
        let Some(n) = number(text, &mut at) else {
            return out;
        };
        out.numbers[i] = n;
    }
    out
}

/// The buddy manager, as the original inlines it each time it needs one: made when missing,
/// reconnected when it is not connected, and the lobby disconnected when there is still none.
fn buddy_manager(c: &mut Cpu) -> R<u64> {
    const GP_BUDDY_MAN: u32 = 0x238;
    const GP_LOBBY_MAN: u32 = 0xc8;
    let gp = c.g[GP][0] as u32;
    let slot = gp.wrapping_add(GP_BUDDY_MAN);
    if c.lw(slot) == 0 {
        call_wide(c, BUDDY_MAN_CREATE, [])?;
    }
    let manager = c.lw(slot);
    let connected = call_wide(c, BUDDY_MAN_IS_CONNECTED, [manager])?;
    let mut now = c.lw(slot);
    if connected == 0 {
        let manager = c.lw(slot);
        call_wide(c, BUDDY_MAN_RECONNECT, [manager])?;
        now = c.lw(slot);
    }
    if now == 0 {
        let lobby = c.lw(gp.wrapping_sub(GP_LOBBY_MAN));
        call_wide(c, LOBBY_MAN_DISCONNECT, [lobby])?;
    }
    Ok(c.lw(slot))
}

/// `void LobbyMan_OnMessage(LobbyMan* self, sMessage* msg)` (0x259b10): a private message that is
/// not from a banned or system sender carries a command (`challenge`, `lockChal`, `decline`,
/// `abortChal`, `ignore`, `badversion`) that moves the challenge state or posts an event; a chat
/// message is posted unless the sender is blocked; a broadcast is posted with `*broadcast* ` in
/// front of its text.
pub fn lobby_man_on_message(c: &mut Cpu, this: u64, msg: u32) -> R<()> {
    const FRAME: u32 = 0x430;
    const NAME_AT: u32 = 0x40;
    const TEXT_AT: u32 = 0x140;
    const KIND_CHAT: u32 = 0x6368_6174;
    const KIND_PRIV: u32 = 0x7072_6976;
    const KIND_CAST: u32 = 0x6361_7374;
    const FLAG_NOT_PRIVATE: u32 = 0x0020_0000;
    const FLAG_PRIVATE: u32 = 0x4000_0000;
    const STATE_PENDING_HOST: u32 = 0x16;
    const STATE_PENDING_JOIN: u32 = 0x17;
    const STATE_LOCKED: u32 = 0x18;
    const L_STATE_PEER: u32 = L_PEER_NAME;
    const GP_COMM_SYSTEM: u32 = 0x238;
    const BROADCAST: u64 = 0x0048_0808;
    const WORD_BAD_VERSION: u64 = 0x0048_07e8;
    const WORD_IGNORE: u64 = 0x004a_2f50;
    const WORD_ABORT: u64 = 0x0048_07f8;
    const EVENT_DECLINED: u32 = 0xed;
    const EVENT_ABORTED: u32 = 0xee;
    const EVENT_IGNORED: u32 = 0xf0;
    const EVENT_BAD_VERSION: u32 = 0xf2;
    let lobby = this as u32;
    let name = reply_text(c, msg, KEY_SENDER);
    let field = reply_field(c, msg, KEY_MESSAGE_TEXT);
    let text = unescaped_string(c, field, 0x100, EMPTY_STRING);
    // The name, the text and the stack arguments of a challenge are lent to the callees that read
    // them, at their old places in the frame.
    lend(c, FRAME, |c, sp| -> R<()> {
        let name_at = sp.wrapping_add(NAME_AT);
        let text_at = sp.wrapping_add(TEXT_AT);
        write_text(c, name_at, name.text());
        write_text(c, text_at, &text);
        let [name_lane, text_lane] = [name_at, text_at].map(sx);
        let kind = c.lw(msg.wrapping_add(4)) as u32;
        match kind {
            KIND_PRIV => {
                let flags = c.lw(msg.wrapping_add(8)) as u32;
                if flags & FLAG_NOT_PRIVATE != 0 || flags & FLAG_PRIVATE == 0 {
                    return Ok(());
                }
                let command = scan_command(&text);
                let state = |c: &mut Cpu| c.lw(lobby.wrapping_add(L_STATE)) as u32;
                // Whether the name that the lobby holds for the peer is the sender's.
                let is_peer = |c: &mut Cpu| {
                    let peer = c.lw(lobby.wrapping_add(L_STATE_PEER)) as u32;
                    guest_text(c, peer) == name.text()
                };
                let say = |c: &mut Cpu, word: u64| {
                    call_wide(c, LOBBY_MAN_SEND_PRIVATE_MESSAGE, [this, name_lane, word])
                };
                match &command.word[..] {
                    b"challenge" => {
                        let gp = c.g[GP][0] as u32;
                        let comm = c.lw(gp.wrapping_sub(GP_COMM_SYSTEM)) as u32;
                        let tag = call_wide(c, GET_VERSION_TAG, [sx(comm)])?;
                        let tag = guest_text(c, tag as u32);
                        if command.version != tag {
                            say(c, WORD_BAD_VERSION)?;
                            return Ok(());
                        }
                        let manager = buddy_manager(c)?;
                        if call_wide(c, BUDDY_MAN_IS_BLOCKED, [manager, name_lane])? != 0 {
                            say(c, WORD_IGNORE)?;
                            return Ok(());
                        }
                        if state(c) == STATE_PENDING_HOST && is_peer(c) {
                            call_wide(c, LOBBY_MAN_CANCEL_CHALLENGE, [this, 1, 1])?;
                            return Ok(());
                        }
                        let manager = buddy_manager(c)?;
                        let n = command.numbers;
                        // The arguments past the eighth are on the stack, at the frame's base.
                        for (at, word) in [
                            (0x00, n[6]),
                            (0x08, u32::from(n[7] != 0)),
                            (0x10, text_at),
                            (0x18, n[8]),
                            (0x20, n[9]),
                            (0x28, n[10]),
                            (0x30, n[11]),
                        ] {
                            c.sw(sp.wrapping_add(at), sx(word));
                        }
                        call_wide(
                            c,
                            BUDDY_MAN_ON_CHALLENGE_RECEIVED,
                            [
                                manager,
                                name_lane,
                                sx(n[0]),
                                sx(n[1]),
                                sx(n[2]),
                                u64::from(n[3] != 0),
                                u64::from(n[4] != 0),
                                u64::from(n[5] != 0),
                            ],
                        )?;
                    }
                    b"lockChal" => {
                        let at = state(c);
                        if at == STATE_PENDING_HOST && is_peer(c) {
                            call_wide(c, LOBBY_MAN_CHAL_REQUEST_HOST, [this, name_lane])?;
                        } else if state(c) == STATE_PENDING_JOIN {
                            call_wide(c, LOBBY_MAN_CHAL_REQUEST_JOIN, [this, name_lane])?;
                        } else {
                            say(c, WORD_ABORT)?;
                        }
                    }
                    b"decline" | b"ignore" | b"badversion" => {
                        let event = match &command.word[..] {
                            b"decline" => EVENT_DECLINED,
                            b"ignore" => EVENT_IGNORED,
                            _ => EVENT_BAD_VERSION,
                        };
                        if state(c) == STATE_PENDING_HOST {
                            c.sw(lobby.wrapping_add(L_STATE), 1);
                        }
                        post_plain_event(c, lobby, event)?;
                    }
                    b"abortChal" => {
                        let manager = buddy_manager(c)?;
                        if call_wide(c, BUDDY_MAN_HAS_CHALLENGER, [manager, name_lane])? != 0 {
                            let manager = buddy_manager(c)?;
                            call_wide(c, BUDDY_MAN_REMOVE_CHALLENGER, [manager, name_lane])?;
                        }
                        let peer = c.lw(lobby.wrapping_add(L_STATE_PEER));
                        let same = call_wide(c, STRCASECMP, [peer, name_lane])? == 0;
                        let at = state(c);
                        let proceed = if at == STATE_LOCKED {
                            if same {
                                call_wide(c, LOBBY_MAN_RESET_CHAL_STATE, [this])?;
                            }
                            same
                        } else if at == STATE_PENDING_HOST || at == STATE_PENDING_JOIN {
                            if same {
                                c.sw(lobby.wrapping_add(L_STATE), 1);
                            }
                            same
                        } else {
                            true
                        };
                        if proceed {
                            post_plain_event(c, lobby, EVENT_ABORTED)?;
                        }
                    }
                    _ => {}
                }
            }
            KIND_CHAT => {
                let manager = buddy_manager(c)?;
                if call_wide(c, BUDDY_MAN_IS_BLOCKED, [manager, name_lane])? == 0 {
                    call_wide(c, LOBBY_MAN_POST_CHAT_EVENT, [this, name_lane, text_lane])?;
                }
            }
            KIND_CAST => {
                let prefix = bx::bx_string_ctor_cstr_value(c, BROADCAST)?;
                let line = bx::bx_string_op_plus_str_cstr_value(c, prefix, text_lane)?;
                bx::bx_string_dtor_value(c, prefix)?;
                call_wide(c, LOBBY_MAN_POST_CHAT_EVENT, [this, name_lane, sx(line)])?;
                bx::bx_string_dtor_value(c, line)?;
            }
            _ => {}
        }
        Ok(())
    })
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

fn a_lobby_man_on_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if lobby_man_on_message(c, arg64(c, 0), arg(c, 1)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_9b10, a_lobby_man_on_message, "LobbyMan_OnMessage"),
    (
        0x0025_a1d0,
        a_lobby_man_on_game_start,
        "LobbyMan_OnGameStart",
    ),
];

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        Clock, EVENT, Field, LIST, LOBBY, NODE, ROOM, ROUNDS, VALUES, answer, boundary, calls,
        clock, interrupt, poke, put32, reply, run_abort, value,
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

    fn start_keys(c: &mut Cpu) {
        crate::difftest::put_c_str(c, 0x004a_2f40, "");
        for (k, name) in [
            "NAME", "SELF", "HOST", "OPPO", "AUTH", "WHEN", "P1", "P2", "FROM", "ADDR", "SEED",
        ]
        .into_iter()
        .enumerate()
        {
            crate::difftest::put_c_str(c, KEY_NAME + 8 * k as u32, name);
        }
    }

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
                start_keys(c);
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
                start_keys(c);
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
                start_keys(c);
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

#[cfg(test)]
mod scan_tests {
    use super::*;

    #[test]
    fn scan_command_reads_the_fields_of_the_format() {
        let line = b"challenge 1 -2 +3 4294967296 99999999999999999999 -99999999999999999999 7 8 SSX3-1.0 9 10 11 12";
        let command = scan_command(line);
        assert_eq!(command.word, b"challenge");
        assert_eq!(command.version, b"SSX3-1.0");
        // `strtol` saturates at 64 bits and the `int` keeps the low word.
        assert_eq!(
            command.numbers,
            [1, -2i32 as u32, 3, 0, u32::MAX, 0, 7, 8, 9, 10, 11, 12]
        );
    }

    #[test]
    fn scan_command_stops_at_the_first_missing_field() {
        let command = scan_command(b"  decline\t1 2 x 4");
        assert_eq!(command.word, b"decline");
        assert_eq!(command.numbers, [1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(command.version.is_empty());
        assert_eq!(scan_command(b"   "), Command::default());
    }
}

#[cfg(test)]
mod message_tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use std::cell::Cell;

    const GATE: u32 = DATA + 0x2cc0;
    const MAGIC: u32 = 0x5e47_0014;

    const CFG: u32 = DATA + 0x10100;
    const CFG_TAG: u32 = 0x00;
    const CFG_CONNECTED: u32 = 0x08;
    const CFG_BLOCKED: u32 = 0x10;
    const CFG_HAS_CHALLENGER: u32 = 0x18;
    const CFG_CASECMP: u32 = 0x20;
    const CFG_ALLOCS: u32 = 0x28;
    const CFG_CREATE_SETS: u32 = 0x2c;
    const JOURNAL: u32 = DATA + 0x10400;

    const LOBBY: u32 = DATA + 0x20000;
    const MESSAGE: u32 = DATA + 0x21000;
    const RECORD: u32 = DATA + 0x21100;
    const MANAGER: u32 = DATA + 0x22000;
    const COMM: u32 = DATA + 0x22100;
    const TAG: u32 = DATA + 0x22200;
    const PEER: u32 = DATA + 0x22300;
    const LIST: u32 = DATA + 0x22400;
    const HEAP: u32 = DATA + 0x30000;

    const GP_BUDDY_MAN: u32 = 0x238;
    const GP_LOBBY_MAN: u32 = 0xc8;
    const GP_COMM: u32 = 0x238;

    thread_local! {
        static IN_FOLD: Cell<bool> = const { Cell::new(false) };
    }

    /// A producer that the typed side runs natively: for real, with everything it calls, out of
    /// the comparison.
    fn produce(c: &mut Cpu, body: fn(&mut Cpu)) {
        if IN_FOLD.get() {
            return body(c);
        }
        IN_FOLD.set(true);
        fakes::fold(c, body);
        IN_FOLD.set(false);
    }

    fn cfg(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_find s14 OVERRIDE_003EB6D8 f_003eb6d8__generated |c| produce(c, ssx3_ee::s14::f_003eb6d8__generated);
        fake_get_string s14 OVERRIDE_003ED378 f_003ed378__generated |c| produce(c, ssx3_ee::s14::f_003ed378__generated);
        fake_unescaped s06 OVERRIDE_00259310 f_00259310__generated |c| produce(c, ssx3_ee::s06::f_00259310__generated);
        fake_sscanf s15 OVERRIDE_004178B0 f_004178b0__generated |c| produce(c, ssx3_ee::s15::f_004178b0__generated);
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| produce(c, ssx3_ee::s15::f_004165a8__generated);
        fake_version_tag s06 OVERRIDE_00255A10 f_00255a10__generated |c| {
            let v = cfg(c, CFG_TAG);
            answer(c, v)
        };
        fake_create s06 OVERRIDE_00260F80 f_00260f80__generated |c| {
            if c.bus.read32(CFG + CFG_CREATE_SETS) != 0 {
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, MANAGER);
            }
            answer(c, 0)
        };
        fake_is_connected s06 OVERRIDE_00261460 f_00261460__generated |c| {
            let v = cfg(c, CFG_CONNECTED);
            answer(c, v)
        };
        fake_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated |c| answer(c, 0);
        fake_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated |c| answer(c, 0);
        fake_is_blocked s07 OVERRIDE_002623B0 f_002623b0__generated |c| {
            let v = cfg(c, CFG_BLOCKED);
            answer(c, v)
        };
        fake_cancel_challenge s06 OVERRIDE_0025F628 f_0025f628__generated |c| answer(c, 0);
        fake_chal_request_host s06 OVERRIDE_0025FA48 f_0025fa48__generated |c| answer(c, 0);
        fake_chal_request_join s06 OVERRIDE_0025FAD0 f_0025fad0__generated |c| answer(c, 0);
        fake_reset_chal_state s06 OVERRIDE_0025F858 f_0025f858__generated |c| answer(c, 0);
        fake_send_private s06 OVERRIDE_0025FB80 f_0025fb80__generated |c| answer(c, 0);
        fake_post_chat s06 OVERRIDE_0025AB40 f_0025ab40__generated |c| answer(c, 0);
        fake_has_challenger s07 OVERRIDE_00263128 f_00263128__generated |c| {
            let v = cfg(c, CFG_HAS_CHALLENGER);
            answer(c, v)
        };
        fake_remove_challenger s07 OVERRIDE_00263018 f_00263018__generated |c| answer(c, 0);
        fake_casecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| {
            let v = cfg(c, CFG_CASECMP);
            answer(c, v)
        };
        fake_on_challenge s07 OVERRIDE_00262AF0 f_00262af0__generated |c| {
            // The arguments past the eighth, which the recorded calls do not hold.
            let sp = c.g[SP][0] as u32;
            for i in 0..7u32 {
                // The text's address lies in the lent frame: one stack token.
                let word = c.bus.read32(sp + 8 * i);
                let word = crate::tags::sp_token(sx(word)) as u32;
                c.bus.write32(JOURNAL + 4 * i, word);
            }
            answer(c, 0)
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOCS);
            c.bus.write32(CFG + CFG_ALLOCS, n.wrapping_add(1));
            answer(c, sx(HEAP + 0x100 * n))
        };
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
    }

    fn map(_: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            // The `cBXString` functions that the typed side runs as `bx` cores.
            0x0031_82d8 | 0x0031_8630 | 0x0031_8540 | 0x0031_8040 | 0x0031_7fe8 | 0x0031_8260 => {
                Map::Drop(0)
            }
            _ => Map::Keep,
        }
    }

    fn put_text(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, &b) in text.iter().chain(&[0]).enumerate() {
            c.bus.write8(at + i as u32, b);
        }
    }

    const COMMANDS: [&[u8]; 7] = [
        b"challenge",
        b"lockChal",
        b"decline",
        b"abortChal",
        b"ignore",
        b"badversion",
        b"bogus",
    ];
    const NUMBERS: [&[u8]; 6] = [
        b"0",
        b"1",
        b"-1",
        b"2147483647",
        b"4294967296",
        b"-99999999999999999999",
    ];

    fn fixture(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64, 0);
        elf_image(c);
        // The commands, the line's fields as `record` writes them below, and the two keys.
        for (at, text) in [
            (0x0048_0610, "challenge"),
            (0x0048_0620, "%s %d %d %d %d %d %d %d %d %s %d %d %d %d"),
            (0x0048_0660, "abortChal"),
            (0x0048_0670, "lockChal"),
            (0x0048_0680, "badversion"),
            (0x004a_2ef8, "decline"),
            (0x004a_2f00, "ignore"),
            (KEY_SENDER, "N"),
            (KEY_MESSAGE_TEXT, "T"),
        ] {
            put_text(c, at, text.as_bytes());
        }
        c.pc = 0x0025_9b10;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for i in 0..0x40 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        fill(c, &mut r, LOBBY, 0x100 / 4);
        fill(c, &mut r, MANAGER, 0x40 / 4);
        let h = fakes::mix(u64::from(seed) | 0x7700_0000);
        let bit = |n: u32| (h >> n) & 1 != 0;
        let mode = seed % 9;
        // A quarter of the challenges come from the peer of a pending one, which is then cancelled.
        let again = mode == 0 && seed / 9 % 4 == 0;
        // The kind: seven commands of a private message, chat, broadcast.
        let (kind, flags) = match mode {
            0..=6 => (
                0x7072_6976u32,
                [
                    0x4000_0000,
                    0x4000_0000,
                    0x4000_0000,
                    0x4020_0000,
                    0,
                    0xc000_0000,
                ][(h % 6) as usize],
            ),
            7 => (
                // Chat, or a kind that no branch knows (one of them close to a private message).
                match (h >> 5) as u32 % 4 {
                    3 => [0x1234_5678, 0x7072_6977][usize::from(bit(7))],
                    _ => 0x6368_6174u32,
                },
                0,
            ),
            _ => (0x6361_7374, 0),
        };
        // Mostly a private message that goes through.
        let flags = if mode <= 6 && h % 6 >= 4 && !bit(20) {
            0x4000_0000
        } else {
            flags
        };
        let name: &[u8] = [&b"bob"[..], b"", b"alice"][(h >> 8) as usize % 3];
        let version: &[u8] = b"SSX3-1.0";
        let sig: &[u8] = if bit(10) || again {
            version
        } else {
            b"SSX3-0.9"
        };
        let word = COMMANDS[if mode <= 6 { mode as usize } else { 0 }];
        let n = |i: u32| NUMBERS[((h >> (12 + 3 * i)) % 6) as usize];
        let mut line = word.to_vec();
        if mode <= 6 && bit(40) && mode != 0 {
            // A line that holds only the command.
        } else if mode <= 6 {
            for i in 0..8 {
                line.push(b' ');
                line.extend_from_slice(n(i));
            }
            line.push(b' ');
            line.extend_from_slice(sig);
            for i in 8..12 {
                line.push(b' ');
                line.extend_from_slice(n(i));
            }
        } else if mode == 7 {
            line = b"`hello there".to_vec();
        } else {
            line = if bit(41) {
                b"hi all".to_vec()
            } else {
                Vec::new()
            };
        }
        let mut record = Vec::new();
        for (key, value) in [(&b"N"[..], name), (b"T", &line[..])] {
            record.extend_from_slice(key);
            record.push(b'=');
            record.extend_from_slice(value);
            record.push(b'\n');
        }
        put_text(c, RECORD, &record);
        c.bus.write32(MESSAGE + 4, kind);
        c.bus.write32(MESSAGE + 8, flags);
        c.bus.write32(MESSAGE + 0xc, RECORD);
        // The lobby: a state, the peer's name (the sender's or another one) and an empty list.
        let at = if again { 0 } else { (h >> 44) % 4 };
        let state = [STATE_PENDING_HOST_TEST, 0x17, 0x18, 1][at as usize];
        c.bus.write32(LOBBY, state);
        put_text(c, PEER, if bit(46) || again { name } else { b"other" });
        c.bus.write32(LOBBY + 0x98, PEER);
        c.bus.write32(LOBBY + 0xf0, LIST);
        c.bus.write32(LIST, LIST);
        c.bus.write32(LIST + 4, LIST);
        // The globals: the manager exists or is made, the comm system, the lobby.
        let have = bit(47);
        c.bus
            .write32(GAME_GP + GP_BUDDY_MAN, if have { MANAGER } else { 0 });
        c.bus
            .write32(CFG + CFG_CREATE_SETS, u32::from(bit(48) || have));
        c.bus.write32(GAME_GP - GP_LOBBY_MAN, LOBBY);
        c.bus.write32(GAME_GP - GP_COMM, COMM);
        put_text(c, TAG, version);
        c.bus.write64(CFG + CFG_TAG, sx(TAG));
        c.bus.write64(
            CFG + CFG_CONNECTED,
            u64::from(bit(49)) << u32::from(bit(50)) * 32,
        );
        c.bus.write64(
            CFG + CFG_BLOCKED,
            if again {
                0
            } else {
                [0, 1, 1 << 32][(h >> 51) as usize % 3]
            },
        );
        c.bus.write64(
            CFG + CFG_HAS_CHALLENGER,
            [0, 1, 1 << 32][(h >> 53) as usize % 3],
        );
        c.bus
            .write64(CFG + CFG_CASECMP, [0, 5, 1 << 32][(h >> 55) as usize % 3]);
        c.g[A0][0] = if bit(57) {
            0x1234_5678_0000_0000 | u64::from(LOBBY)
        } else {
            sx(LOBBY)
        };
        c.g[A1][0] = sx(MESSAGE);
        arm(c);
    }

    const STATE_PENDING_HOST_TEST: u32 = 0x16;
    const LIBC_REENT: std::ops::Range<u32> = 0x0045_4400..0x0045_5000;

    // Branches (over the seeds, from the fixture's bits): every command of a private message with
    // a version that fits and one that does not, the sender blocked or not (zero, one, a nonzero
    // word whose low half is zero), the state 0x16/0x17/0x18/1 with the peer's name equal or
    // not, a manager that exists, is made, or stays missing (the lobby disconnected), connected
    // or not, a pending challenger or not, `strcasecmp` equal or not; a private message with the
    // not-private flag or without the private flag; a line that has only the command; chat (with
    // a blocked or an allowed sender) and an unknown kind; a broadcast with a text and with none.
    // Not reproduced: the stack words the old body never wrote (a challenge line with fewer
    // fields than the format is not tried), and the event delivery (no loops).
    #[test]
    fn lobby_man_on_message_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s06::f_00259b10__generated,
            a_lobby_man_on_message,
            1500,
            &fixture,
            map,
            // The old side's real `sscanf` lazily builds libc's reentrancy record (the standard
            // streams and the string stream it scans through); the typed side scans natively.
            // That record is libc-private state, not an observable effect.
            &[LIBC_REENT],
        );
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            ssx3_ee::s06::f_00259b10__generated,
            a_lobby_man_on_message,
            3700,
            37,
            &fixture,
            map,
            &[LIBC_REENT],
        );
    }
}
