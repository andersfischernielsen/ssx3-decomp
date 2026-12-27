//! `tagsunk_21` (dirtysock), native (cluster n21, list `list-n21-dirtysock-tagsunk-21`):
//! the lobby manager's rank-list count, room-user challenge launcher, challenge cancel, and
//! five reply/stats handlers.
//!
//! `LobbyMan` state stays in guest RAM at its real address and layout (`0x300` bytes), read and
//! written through the named field offsets below. The calls that stay are made by address. The
//! tag-field readers run natively.
//!
//! Floats: none (the 20.0f timer stores are raw `0x41a0_0000` words; no FPU arithmetic).
//! Not reproduced on purpose: cycle charges, stack frames and register saves (apart from the
//! frames the lent texts lie in), and stale argument lanes for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::tags::{TagRecord, write_text};
use crate::tagsunk_2::{call_wide, request_frame, send_direct};
use crate::tagsunk_17::{
    GameStats, alloc_event, event_list, post_error, post_plain_event, post_reply_error,
    queue_event, reply_number, reply_status, reply_string, reply_text,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_MAN_GET_ROOM_USER_NAME: u32 = 0x0025_f1e0;
const LOBBY_MAN_SEND_CHALLENGE: u32 = 0x0025_f4c0;
const LOBBY_MAN_SEND_ABORT_CHAL: u32 = 0x0025_fc48;
const LOBBY_MAN_RESET_CHAL_STATE: u32 = 0x0025_f858;
const LOBBY_MAN_CLEAR_CHALLENGE_LOCK: u32 = 0x0025_f740;
const LOBBY_MAN_SEND_LOCK_CHAL: u32 = 0x0025_fc70;
const LOBBY_MAN_SEND_PRIVATE_MESSAGE: u32 = 0x0025_fb80;
const LOBBY_LIST_COUNT: u32 = 0x003e_e550;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_API_CANCEL_REQUEST: u32 = 0x003e_8d70;
const ATOI: u32 = 0x0041_87c0;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_NEW_RACE_INT_GET_TRACK: u32 = 0x0014_4be0;
const C_COMM_SYSTEM_GET_VERSION_TAG: u32 = 0x0025_5a10;
const C_BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const NET_GET_GAME_SETUP: u32 = 0x0025_91d0;
const NET_ABORT_GAME_SETUP: u32 = 0x0026_3ba8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x848`: `NetGameWorld`; `gp - 0x238`: the comm/system singleton.
const GP_WORLD: u32 = 0x848;
const GP_COMM: u32 = 0x238;
const WORLD_NET_IFACE: u32 = 0x78;

// `LobbyMan` fields used here.
const L_STATE: u32 = 0x00;
const L_REQUEST_ID: u32 = 0x40;
const L_LOBBY_API: u32 = 0x54;
const L_ROOM_LIST: u32 = 0x60;
const L_PEER_NAME: u32 = 0x98;
const L_CHAL_ID: u32 = 0xa4;
const L_CHAL_FLAG: u32 = 0xb4;
const L_CHAL_B8: u32 = 0xb8;
const L_CHAL_BC: u32 = 0xbc;
const L_CHAL_C0: u32 = 0xc0;
const L_CHAL_C4: u32 = 0xc4;
const L_TIMER: u32 = 0xe0;
const L_EVENT_HEAD: u32 = 0xf0;
const L_RANK_INDEX: u32 = 0xf8;
const RANK_TABLE: u32 = 0x1ec;

/// The room for the record of a request here.
const RECORD_SIZE: u32 = 0x100;

// Values of the lobby state.
const STATE_DOWN: u32 = 0;
const STATE_READY: u32 = 1;
const STATE_CHALLENGE_HOST: u32 = 0x15;
const STATE_CHALLENGE_JOIN: u32 = 0x18;
const STATE_GAME_SETUP: u32 = 0x19;

/// Global match options word (`0x5308d0`), comm version word (`0x534b34`) and local profile.
const MATCH_OPTIONS_WORD: u32 = 0x0053_08d0;
const COMM_VERSION_WORD: u32 = 0x0053_4b34;
const LOCAL_PROFILE: u32 = 0x0053_5bc8;
const PROFILE_WORD_RANK: u32 = 0x3c;
const PROFILE_BYTE_A: u32 = 0x48;
const PROFILE_BYTE_B: u32 = 0x4a;
const GP_CHALLENGE_TIMER: u32 = 0x2064;

/// Event/list constants and `.rodata` tag names/formats.
const NET_EVENT_TAG: u32 = 0x0048_0488;
const NODE_TAG: u32 = 0x0048_04a8;
const EVENT_VTABLE: u32 = 0x0048_12b0;
const CHAT_EVENT_VTABLE: u32 = 0x0048_1110;
const TAG_MODE: u32 = 0x004a_3220;
const KEY_M: u32 = 0x004a_31d8;
const KEY_N: u32 = 0x004a_2f38;
const KEY_A: u32 = 0x004a_31e0;
const KEY_F: u32 = 0x004a_31e8;
const KEY_P: u32 = 0x004a_31f0;
const KEY_S: u32 = 0x004a_31f8;
const KEY_R: u32 = 0x004a_3130;
const KEY_PERS: u32 = 0x004a_3108;
const KEY_KIND: u32 = 0x004a_3200;
/// "*" stands for no player in particular.
const ANYONE: u32 = 0x004a_3218;
const QUICK_PLAY_CALLBACK: u32 = 0x0026_8e78;
const FMT_CHALLENGE: u32 = 0x0048_08e0;
const FMT_CHALLENGE_ARG: u32 = 0x0048_0610;
const CHAL_LOCK_ID: u32 = 0x18;

const TIME_20_F32: u32 = 0x41a0_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn wr32(c: &mut Cpu, at: u32, value: u32) {
    c.sw(at, value.into());
}

fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Give the server 20 seconds to answer.
fn start_reply_timer(c: &mut Cpu, lobby: u32) {
    c.f[0] = TIME_20_F32;
    c.sw(lobby.wrapping_add(L_TIMER), TIME_20_F32.into());
}

// --- Installed: LobbyMan_GetRankListCount (0x25f338). ------------------------------------------

/// `unsigned int LobbyMan_GetRankListCount(LobbyMan* self)` (0x25f338): state 0 returns 0; else
/// the rank list selected by `self+0xf8` in `self+0x1ec + 4*index`; a missing list returns 0,
/// otherwise `LobbyList_Count(list)` (whole 64-bit return).
pub fn lobby_man_get_rank_list_count(c: &mut Cpu, this: u64) -> R<u64> {
    let self_ = this as u32;
    if c.lw(self_.wrapping_add(L_STATE)) == 0 {
        return Ok(0);
    }
    let index = c.lw(self_.wrapping_add(L_RANK_INDEX)) as u32;
    let slot = sx(self_.wrapping_add(index.wrapping_shl(2)));
    let list = c.lw((slot as u32).wrapping_add(RANK_TABLE));
    if list == 0 {
        return Ok(0);
    }
    call_full(c, LOBBY_LIST_COUNT, [list, 0, 0, 0, 0, 0, 0, 0])
}

// --- Installed: LobbyMan_ChallengeRoomUser (0x25f478). -----------------------------------------

/// `void LobbyMan_ChallengeRoomUser(LobbyMan* self, int index, int flag)` (0x25f478): resolve the
/// room user's name at `index` (out-flag lane `a2 = 0`) and challenge it with `flag` as `id`.
/// Returns the whole `v0` of `LobbyMan_SendChallenge`.
pub fn lobby_man_challenge_room_user(c: &mut Cpu, this: u64, index: u64, flag: u64) -> R<u64> {
    let name = call_full(
        c,
        LOBBY_MAN_GET_ROOM_USER_NAME,
        [this, index, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        LOBBY_MAN_SEND_CHALLENGE,
        [this, name, flag, 0, 0, 0, 0, 0],
    )
}

// --- Installed: LobbyMan_CancelChallenge (0x25f628). ------------------------------------------

/// `void LobbyMan_CancelChallenge(LobbyMan* self, int notify, int abort)` (0x25f628): state 0
/// leaves `v0` untouched. Challenge states (0x15/0x16/0x18) abort when `abort` is set, cancel the
/// outstanding request and reset the challenge state; state 0x19 clears the challenge lock; any
/// other live state only leaves `0x19` in `v0`. When `notify` is set, a kind-0xEE event is spliced
/// into the list at `self+0xf0` and the list head is returned; otherwise the path's `v0` is
/// returned. Returns `None` for the state-0 path (incoming `v0` preserved).
pub fn lobby_man_cancel_challenge(
    c: &mut Cpu,
    this: u64,
    notify: u64,
    abort: u64,
) -> R<Option<u64>> {
    let self_ = this as u32;
    let state = c.lw(self_.wrapping_add(L_STATE));
    if state == 0 {
        return Ok(None);
    }
    let in_challenge = (state as u32).wrapping_sub(0x15) < 2 || state == 0x18;
    let v0 = if in_challenge {
        if abort != 0 {
            call_full(c, LOBBY_MAN_SEND_ABORT_CHAL, [this, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let api = c.lw(self_.wrapping_add(L_LOBBY_API));
        let request = c.lw(self_.wrapping_add(L_REQUEST_ID));
        call_full(
            c,
            LOBBY_API_CANCEL_REQUEST,
            [api, request, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, LOBBY_MAN_RESET_CHAL_STATE, [this, 0, 0, 0, 0, 0, 0, 0])?
    } else if state == 0x19 {
        call_full(
            c,
            LOBBY_MAN_CLEAR_CHALLENGE_LOCK,
            [this, 0, 0, 0, 0, 0, 0, 0],
        )?
    } else {
        0x19
    };
    if notify == 0 {
        return Ok(Some(v0));
    }
    let msg = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [8, NET_EVENT_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let msg_lo = msg as u32;
    let head = c.lw(self_.wrapping_add(L_EVENT_HEAD));
    c.sw(msg_lo, 0xee);
    c.sw(msg_lo.wrapping_add(4), EVENT_VTABLE as u64);
    let node = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0xc, NODE_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), msg);
    }
    c.sw(node_lo, head);
    let prev = c.lw((head as u32).wrapping_add(4));
    c.sw(node_lo.wrapping_add(4), prev);
    let prev2 = c.lw((head as u32).wrapping_add(4));
    c.sw(prev2 as u32, node);
    c.sw((head as u32).wrapping_add(4), node);
    Ok(Some(head))
}

// --- LobbyMan_GetRoomUserName (0x25f1e0) as an owned value. -------------------------------------

/// The name pointer for a missing entry (`D_004A2ED0`).
const NO_SUCH_USER_NAME: u32 = 0x004a_2ed0;
const USER_FLAG_WORD: u32 = 0x04;
const USER_ENTRY_NAME: u32 = 0x08;

/// What `LobbyMan_GetRoomUserName` answers, as values: the name pointer (0 when the lobby is
/// down) and the "in use" bit the old body stores through its out-pointer. `flag` is `None` when
/// nothing would be stored (the lobby is down or the entry is missing): a caller's own word then
/// keeps its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomUserName {
    pub name: u64,
    pub flag: Option<u32>,
}

/// `char* LobbyMan_GetRoomUserName(LobbyMan* self, int index, int* outFlag)` (0x25f1e0) with the
/// flag as a value instead of a store through a lent cell. The pointer form (an out-pointer,
/// which the old body also hands on to `LobbyList_GetAt` in `a2`, a register that callee never
/// reads) stores `flag` when it is `Some` and the out-pointer is not null.
pub fn lobby_man_get_room_user_name_value(c: &mut Cpu, this: u32, index: u64) -> R<RoomUserName> {
    if c.lw(this) == 0 {
        return Ok(RoomUserName {
            name: 0,
            flag: None,
        });
    }
    let list = c.lw(this.wrapping_add(L_ROOM_LIST));
    let entry = call_wide(c, LOBBY_LIST_GET_AT, [list, index])?;
    if entry == 0 {
        return Ok(RoomUserName {
            name: sx(NO_SUCH_USER_NAME),
            flag: None,
        });
    }
    let word = c.lw((entry as u32).wrapping_add(USER_FLAG_WORD));
    let flag = (((word as u32 as i32) >> 21) as u32) & 1;
    Ok(RoomUserName {
        name: sx((entry as u32).wrapping_add(USER_ENTRY_NAME)),
        flag: Some(flag),
    })
}

// --- LobbyMan_GetRoomUserStats (0x25f288). ----------------------------------------------------

/// The five words `LobbyMan_GetRoomUserStats` stores through its out-pointer, as an owned value:
/// the entry word (`+0`), wins (`+4`), games (`+8`), disconnects (`+0xc`) and rank (`+0x10`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomUserStats {
    pub word: u32,
    pub wins: u32,
    pub games: u32,
    pub disconnects: u32,
    pub rank: u32,
}

/// `void LobbyMan_GetRoomUserStats(LobbyMan* self, int index, void* out)` (0x25f288): the rank and
/// the record of a player in the room, zeros for none.
pub fn lobby_man_get_room_user_stats(c: &mut Cpu, this: u32, index: u64, out: u32) -> R<u64> {
    Ok(room_user_stats(c, this, index, Some(out))?.map_or(0, |(_, v0)| v0))
}

/// `LobbyMan_GetRoomUserStats` as an owned value: nothing is stored. `None` when the lobby is
/// down (the old body then leaves its out-record untouched; typed callers read zeros).
pub fn lobby_man_get_room_user_stats_value(
    c: &mut Cpu,
    this: u32,
    index: u64,
) -> R<Option<RoomUserStats>> {
    Ok(room_user_stats(c, this, index, None)?.map(|(stats, _)| stats))
}

/// The body of both forms; with `out` the stores happen at the old body's points.
fn room_user_stats(
    c: &mut Cpu,
    this: u32,
    index: u64,
    out: Option<u32>,
) -> R<Option<(RoomUserStats, u64)>> {
    const FRAME: u32 = 0x70;
    const ENTRY_RANK_TEXT: u32 = 0x28;
    const ENTRY_WORD: u32 = 0x34;
    const ENTRY_STATS: u32 = 0x38;
    let state = c.lw(this.wrapping_add(L_STATE));
    if state == 0 {
        return Ok(None);
    }
    let put = |c: &mut Cpu, offset: u32, value: u64| {
        if let Some(out) = out {
            c.sw(out.wrapping_add(offset), value);
        }
    };
    request_frame(c, FRAME, |c, _| {
        let players = c.lw(this.wrapping_add(L_ROOM_LIST));
        c.g[V0][0] = state;
        let entry = call_wide(c, LOBBY_LIST_GET_AT, [players, index])?;
        let mut text = 0;
        if entry != 0 {
            text = sx((entry as u32).wrapping_add(ENTRY_STATS));
        }
        let (word, rank);
        if text != 0 {
            word = c.lw((entry as u32).wrapping_add(ENTRY_WORD));
            put(c, 0, word);
            c.g[V0][0] = word;
            let rank_text = sx((entry as u32).wrapping_add(ENTRY_RANK_TEXT));
            rank = call_wide(c, ATOI, [rank_text])?;
            put(c, 0x10, rank);
        } else {
            word = 0;
            rank = 0;
            put(c, 0, 0);
            put(c, 0x10, 0);
        }
        let stats = GameStats::from_field(c, text);
        put(c, 4, stats.wins.into());
        put(c, 0xc, stats.disconnects.into());
        put(c, 8, stats.games.into());
        Ok(Some((
            RoomUserStats {
                word: word as u32,
                wins: stats.wins,
                games: stats.games,
                disconnects: stats.disconnects,
                rank: rank as u32,
            },
            sx(stats.games),
        )))
    })
}

// --- LobbyMan_ClearChallengeLock (0x25f740). ---------------------------------------------------

/// `void* LobbyMan_ClearChallengeLock(LobbyMan* self, int event)` (0x25f740).
/// Give up a game that is being set up by challenging nobody, then post `event` unless it is 0.
/// A lobby that is down leaves `v0` as it was.
pub fn lobby_man_clear_challenge_lock(c: &mut Cpu, this: u64, event: u64) -> R<u64> {
    const FRAME: u32 = 0x140;
    let lobby = this as u32;
    request_frame(c, FRAME, |c, sp| {
        let state = rd32(c, lobby.wrapping_add(L_STATE));
        if state == STATE_DOWN {
            return Ok(c.g[V0][0]);
        }
        c.g[V0][0] = STATE_GAME_SETUP.into();
        if state == STATE_GAME_SETUP {
            start_reply_timer(c, lobby);
            let mut record = TagRecord::new(RECORD_SIZE);
            c.g[V0][0] = record.set_string(c, KEY_PERS.into(), ANYONE.into())?;
            let command = u32::from_be_bytes(*b"chal");
            send_direct(c, this, sp, &record, command, 0, 0)?;
            c.sw(lobby.wrapping_add(L_STATE), STATE_READY.into());
        }
        if event == 0 {
            return Ok(c.g[V0][0]);
        }
        post_plain_event(c, lobby, event as u32)
    })
}

// --- LobbyMan_CancelQuickPlay (0x25eed8). ------------------------------------------------------

/// `void* LobbyMan_CancelQuickPlay(LobbyMan* self)` (0x25eed8).
/// Abort the game being set up, or withdraw a pending quick play, then post the event.
pub fn lobby_man_cancel_quick_play(c: &mut Cpu, this: u64) -> R<u64> {
    const FRAME: u32 = 0x140;
    const EVENT_QUICK_PLAY_CANCELLED: u32 = 0xe7;
    const ABORT_REASON: u64 = 2;
    let lobby = this as u32;
    request_frame(c, FRAME, |c, sp| {
        let state = rd32(c, lobby.wrapping_add(L_STATE));
        if state == STATE_DOWN {
            return Ok(STATE_GAME_SETUP.into());
        }
        c.g[V0][0] = STATE_READY.into();
        if state == STATE_GAME_SETUP {
            let setup = call_wide(c, NET_GET_GAME_SETUP, [])?;
            if c.lw(setup as u32) != 0 {
                c.g[V0][0] = STATE_READY.into();
                let setup = call_wide(c, NET_GET_GAME_SETUP, [])?;
                call_wide(c, NET_ABORT_GAME_SETUP, [setup, ABORT_REASON])?;
            }
        } else if state != STATE_READY {
            let mut record = TagRecord::new(RECORD_SIZE);
            c.g[V0][0] = record.set_string(c, KEY_KIND.into(), ANYONE.into())?;
            start_reply_timer(c, lobby);
            let command = u32::from_be_bytes(*b"quik");
            let request = send_direct(c, this, sp, &record, command, QUICK_PLAY_CALLBACK, this)?;
            c.sw(lobby.wrapping_add(L_REQUEST_ID), request);
        }
        c.g[V0][0] = STATE_READY.into();
        c.sw(lobby.wrapping_add(L_STATE), STATE_READY.into());
        post_plain_event(c, lobby, EVENT_QUICK_PLAY_CANCELLED)
    })
}

// --- LobbyMan_SendChallenge (0x25f4c0). --------------------------------------------------------

/// `int LobbyMan_SendChallenge(LobbyMan* self, const char* name, int match_type)` (0x25f4c0).
/// Challenge a player, while the lobby is up, with a private message that describes the race: the
/// track, the options, the version tag and one's own record.
pub fn lobby_man_send_challenge(c: &mut Cpu, this: u64, name: u64, match_type: u64) -> R<u64> {
    const FRAME: u32 = 0x120;
    const LINE: u32 = 0x40;
    const STATE_CHALLENGING: u32 = 0x16;
    const RACE_INTERFACE: u64 = 7;
    // Bits of the match options.
    const OPTION_A: u32 = 6;
    const OPTION_B: u32 = 7;
    const OPTION_C: u32 = 8;
    let lobby = this as u32;
    request_frame(c, FRAME, |c, sp| {
        if rd32(c, lobby.wrapping_add(L_STATE)) == STATE_DOWN {
            return Ok(0);
        }
        c.sw(lobby.wrapping_add(L_CHAL_FLAG), 1);
        c.g[V0][0] = 1;
        let peer = lobby.wrapping_add(L_PEER_NAME);
        call_wide(c, C_BX_STRING_ASSIGN_CSTR, [sx(peer), name])?;
        c.sw(lobby.wrapping_add(L_CHAL_ID), match_type);

        let world = c.lw(gp_minus(c, GP_WORLD));
        c.g[V0][0] = world;
        let interfaces = c.lw((world as u32).wrapping_add(WORLD_NET_IFACE));
        call_wide(c, BE_GET_INTERFACE, [interfaces, RACE_INTERFACE])?;
        let library = call_wide(c, BE_GET_BE, [])?;
        let race = call_wide(c, BE_GET_INTERFACE, [library, 0])?;
        let track = call_wide(c, BE_NEW_RACE_INT_GET_TRACK, [race])?;

        let options = rd32(c, MATCH_OPTIONS_WORD);
        let option = |bit: u32| Arg::Int(u64::from(options >> bit & 1));
        let comm_version = c.lw(COMM_VERSION_WORD);
        let profile_rank = c.lw(LOCAL_PROFILE + PROFILE_WORD_RANK);
        let profile_a = c.lb(LOCAL_PROFILE + PROFILE_BYTE_A);
        let profile_b = c.lb(LOCAL_PROFILE + PROFILE_BYTE_B);
        let comm = c.lw(gp_minus(c, GP_COMM));
        let version = call_wide(c, C_COMM_SYSTEM_GET_VERSION_TAG, [comm])?;
        let [stat_bc, stat_c0, stat_c4, stat_b8] = [L_CHAL_BC, L_CHAL_C0, L_CHAL_C4, L_CHAL_B8]
            .map(|offset| Arg::Int(c.lw(lobby.wrapping_add(offset))));
        let line = sprintf_guest_format(
            c,
            FMT_CHALLENGE,
            &[
                Arg::GuestStr(FMT_CHALLENGE_ARG),
                Arg::Int(track),
                Arg::Int(profile_a),
                Arg::Int(profile_b),
                Arg::Int(comm_version),
                option(OPTION_A),
                option(OPTION_C),
                Arg::Int(profile_rank),
                option(OPTION_B),
                Arg::GuestStr(version as u32),
                stat_bc,
                stat_c0,
                stat_c4,
                stat_b8,
            ],
        );
        // The original gave the line 64 bytes with its NUL and a longer one overwrote its saved
        // registers. The two strings are constants of 18 bytes together, so the longest line has
        // 119: 13 separators, 7 words of 11, 2 signed bytes of 4 and 3 digits for the options.
        debug_assert!(line.len() < (FRAME - LINE) as usize);
        let at = sp.wrapping_add(LINE);
        write_text(c, at, &line);
        c.g[V0][0] = sx(line.len() as u32);
        let peer_name = c.lw(peer);
        call_wide(c, LOBBY_MAN_SEND_PRIVATE_MESSAGE, [this, peer_name, sx(at)])?;
        c.sw(lobby.wrapping_add(L_STATE), STATE_CHALLENGING.into());
        Ok(STATE_CHALLENGING.into())
    })
}

// --- LobbyMan_OnChalReply (0x25f8a0). ---------------------------------------------------------

/// `void LobbyMan_OnChalReply(LobbyMan* self, sMessage* msg)` (0x25f8a0): lock the challenge the
/// server took, or wait for the game it starts.
pub fn lobby_man_on_chal_reply(c: &mut Cpu, this: u64, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x70;
    let lobby = this as u32;
    let state_at = lobby.wrapping_add(L_STATE);
    request_frame(c, FRAME, |c, _| {
        let mode = reply_string(c, msg, TAG_MODE, 0x10);
        let failed = reply_status(c, msg) != 0;
        let mode = mode.text();
        if !failed && mode != b"chal" {
            if mode == b"idle" {
                return Ok(0);
            }
            if mode != b"play" {
                return Ok(text_difference(mode, b"play"));
            }
        }
        if c.lw(state_at) != STATE_CHALLENGE_HOST.into() {
            return Ok(STATE_CHALLENGE_HOST.into());
        }
        if failed {
            c.sw(state_at, STATE_READY.into());
            c.g[V0][0] = STATE_READY.into();
            call_wide(c, LOBBY_MAN_SEND_ABORT_CHAL, [this])?;
            return post_reply_error(c, lobby, msg);
        }
        if mode == b"chal" {
            let peer = c.lw(lobby.wrapping_add(L_PEER_NAME));
            c.g[V0][0] = STATE_CHALLENGE_HOST.into();
            return call_wide(
                c,
                LOBBY_MAN_SEND_LOCK_CHAL,
                [this, peer, CHAL_LOCK_ID.into()],
            );
        }
        c.sw(state_at, STATE_CHALLENGE_JOIN.into());
        start_reply_timer(c, lobby);
        let countdown = (c.g[GP][0] as u32).wrapping_add(GP_CHALLENGE_TIMER);
        c.sw(countdown, TIME_20_F32.into());
        Ok(STATE_CHALLENGE_JOIN.into())
    })
}

/// What `strcmp` answers for two texts without a NUL.
fn text_difference(a: &[u8], b: &[u8]) -> u64 {
    let at = |text: &[u8], i| u32::from(text.get(i).copied().unwrap_or(0));
    let i = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    sx(at(a, i).wrapping_sub(at(b, i)))
}

// --- LobbyMan_OnUserStatsReply (0x25eb00). ----------------------------------------------------

/// `void LobbyMan_OnUserStatsReply(LobbyMan* self, sMessage* msg)` (0x25eb00): report a player's
/// texts and record. A `uusr` answer means there is no such player and is dropped.
pub fn lobby_man_on_user_stats_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x430;
    const EVENT_USER_STATS: u32 = 0x10d;
    const EVENT_SIZE: u32 = 0x164;
    const TEXT_M_AT: u32 = 8;
    const TEXT_N_AT: u32 = 0x28;
    const TEXT_A_AT: u32 = 0x48;
    const STATUS_UNKNOWN_USER: u32 = 0x7575_7372;
    request_frame(c, FRAME, |c, _| {
        let status = reply_status(c, msg);
        if status == STATUS_UNKNOWN_USER.into() {
            return Ok(status);
        }
        if status != 0 {
            c.g[V0][0] = STATUS_UNKNOWN_USER.into();
            return post_error(c, this, status);
        }
        let texts = [KEY_M, KEY_N, KEY_A].map(|key| reply_text(c, msg, key));
        let count_f = reply_number(c, msg, KEY_F, u64::MAX);
        let count_p = reply_number(c, msg, KEY_P, u64::MAX);
        let text = reply_string(c, msg, KEY_S, 0x14);
        let rank = reply_number(c, msg, KEY_R, 0) as u32;
        let stats = GameStats::from_text(c, text.text());
        c.g[V0][0] = sx(stats.games);
        let event = alloc_event(c, EVENT_SIZE)?;
        wr32(c, event.wrapping_add(4), CHAT_EVENT_VTABLE);
        wr32(c, event, EVENT_USER_STATS);
        c.sw(event.wrapping_add(0x148), count_p);
        c.sw(event.wrapping_add(0x14c), count_f);
        // A text longer than its field runs on into the next one, which is written after it. The
        // last field has room for TEXT_SIZE bytes, up to the numbers at 0x148.
        for (field, text) in [TEXT_M_AT, TEXT_N_AT, TEXT_A_AT].into_iter().zip(&texts) {
            write_text(c, event.wrapping_add(field), text.text());
        }
        let head = event_list(c, this);
        wr32(c, event.wrapping_add(0x150), rank);
        wr32(c, event.wrapping_add(0x154), stats.wins);
        wr32(c, event.wrapping_add(0x158), stats.games);
        wr32(c, event.wrapping_add(0x15c), stats.disconnects);
        c.sw(event.wrapping_add(0x160), count_f);
        c.g[V0][0] = u64::from(stats.wins) << 32 | u64::from(rank);
        queue_event(c, head, event)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            c.g[V0][0] = v;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_get_rank_list_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_rank_list_count(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_challenge_room_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_challenge_room_user(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_cancel_challenge(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_cancel_challenge(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_opt_u64(c, ra, r);
}

fn a_lobby_man_clear_challenge_lock(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_clear_challenge_lock(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_cancel_quick_play(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_cancel_quick_play(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_send_challenge(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_send_challenge(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_room_user_stats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_room_user_stats(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_chal_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_chal_reply(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_user_stats_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_user_stats_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_eb00,
        a_lobby_man_on_user_stats_reply,
        "LobbyMan_OnUserStatsReply",
    ),
    (
        0x0025_f288,
        a_lobby_man_get_room_user_stats,
        "LobbyMan_GetRoomUserStats",
    ),
    (
        0x0025_f8a0,
        a_lobby_man_on_chal_reply,
        "LobbyMan_OnChalReply",
    ),
    (
        0x0025_f338,
        a_lobby_man_get_rank_list_count,
        "LobbyMan_GetRankListCount",
    ),
    (
        0x0025_f478,
        a_lobby_man_challenge_room_user,
        "LobbyMan_ChallengeRoomUser",
    ),
    (
        0x0025_f628,
        a_lobby_man_cancel_challenge,
        "LobbyMan_CancelChallenge",
    ),
    (
        0x0025_eed8,
        a_lobby_man_cancel_quick_play,
        "LobbyMan_CancelQuickPlay",
    ),
    (
        0x0025_f4c0,
        a_lobby_man_send_challenge,
        "LobbyMan_SendChallenge",
    ),
    (
        0x0025_f740,
        a_lobby_man_clear_challenge_lock,
        "LobbyMan_ClearChallengeLock",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_21`).
    const GATE: u32 = DATA + 0x2a30;
    const MAGIC: u32 = 0x5e21_0034;

    // Fixture words: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_CNT_ALLOC: u32 = 0x00;
    const CFG_ALLOC_TABLE: u32 = 0x08;
    const CFG_COUNT_RET: u32 = 0xa0;
    const CFG_CANCEL_RET: u32 = 0xc8;
    const CFG_RESET_RET: u32 = 0xd0;
    const CFG_CLEAR_RET: u32 = 0xd8;
    const CFG_ABORT_RET: u32 = 0xe0;
    const CFG_NAME_RET: u32 = 0xf0;
    const CFG_SEND_CHAL_RET: u32 = 0xf8;

    const SELF: u32 = DATA + 0x20000;
    const API: u32 = DATA + 0x20400;
    const HEAD: u32 = DATA + 0x21000;
    const PREV: u32 = DATA + 0x21200;
    const MSG: u32 = DATA + 0x22000;
    const NODE: u32 = DATA + 0x24000;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick_full(r: &mut Rng, seed: u32) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0x8000_0000_0000_0001,
            4 => 0xdead_beef_1234_5678,
            _ => full64(r),
        }
    }

    fn msg_list(c: &mut Cpu, self_: u32) {
        c.bus.write32(self_.wrapping_add(L_EVENT_HEAD), HEAD);
        c.bus.write32(HEAD.wrapping_add(4), PREV);
        c.bus.write32(PREV, 0);
        c.bus.write32(PREV.wrapping_add(4), HEAD);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(0x200 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn zret(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn next_cnt(c: &mut Cpu, off: u32) -> u32 {
        let n = c.bus.read32(CFG + off);
        c.bus.write32(CFG + off, n.wrapping_add(1));
        n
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
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_lobby_list_count s14 OVERRIDE_003EE550 f_003ee550__generated |c| {
            let v = c.bus.read64(CFG + CFG_COUNT_RET);
            zret(c, v)
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = next_cnt(c, CFG_CNT_ALLOC) % 8;
            let v = c.bus.read64(CFG + CFG_ALLOC_TABLE + 8 * n);
            zret(c, v)
        };
        fake_send_abort_chal s06 OVERRIDE_0025FC48 f_0025fc48__generated |c| {
            let v = c.bus.read64(CFG + CFG_ABORT_RET);
            zret(c, v)
        };
        fake_reset_chal_state s06 OVERRIDE_0025F858 f_0025f858__generated |c| {
            let v = c.bus.read64(CFG + CFG_RESET_RET);
            zret(c, v)
        };
        fake_clear_challenge_lock s06 OVERRIDE_0025F740 f_0025f740__generated |c| {
            let v = c.bus.read64(CFG + CFG_CLEAR_RET);
            zret(c, v)
        };
        fake_get_room_user_name s06 OVERRIDE_0025F1E0 f_0025f1e0__generated |c| {
            let v = c.bus.read64(CFG + CFG_NAME_RET);
            zret(c, v)
        };
        fake_send_challenge s06 OVERRIDE_0025F4C0 f_0025f4c0__generated |c| {
            let v = c.bus.read64(CFG + CFG_SEND_CHAL_RET);
            zret(c, v)
        };
        fake_cancel_request s14 OVERRIDE_003E8D70 f_003e8d70__generated |c| {
            let v = c.bus.read64(CFG + CFG_CANCEL_RET);
            zret(c, v)
        };
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- LobbyMan_GetRankListCount. -------------------------------------------------------
    // Branches: lobby down (returns 0), live with selected index 0..3, null rank slot and a
    // present list (whole 64-bit LobbyList_Count return). High bits of `self` are ignored in the
    // address computation.

    pair!(
        old_rank_count,
        new_rank_count,
        ssx3_ee::s06::f_0025f338__generated,
        a_lobby_man_get_rank_list_count
    );

    #[test]
    fn lobby_man_get_rank_list_count_boundary() {
        fakes::boundary(old_rank_count, new_rank_count, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_f338);
            fill(c, &mut r, SELF, 0x300 / 4);
            put32(c, SELF + L_STATE, if seed % 3 == 0 { 0 } else { 1 });
            let index = seed % 4;
            put32(c, SELF + L_RANK_INDEX, index);
            for i in 0..4u32 {
                let list = DATA + 0x27000 + 0x100 * i;
                let entry = if (seed / 4) % 2 == 0 { 0 } else { list };
                put32(c, SELF + RANK_TABLE + 4 * i, entry);
            }
            c.bus
                .write64(CFG + CFG_COUNT_RET, pick_full(&mut r, seed / 3));
            c.g[A0][0] = if seed % 2 == 0 {
                0x1234_5678_0000_0000u64 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            arm(c);
        });
    }

    // --- LobbyMan_ChallengeRoomUser. ------------------------------------------------------
    // Branches: both calls always; whole 64-bit `self`, `index`, the returned name pointer and
    // `flag` are forwarded; the first call's out-flag lane is zero.

    pair!(
        old_challenge_user,
        new_challenge_user,
        ssx3_ee::s06::f_0025f478__generated,
        a_lobby_man_challenge_room_user
    );

    #[test]
    fn lobby_man_challenge_room_user_boundary() {
        fakes::boundary(old_challenge_user, new_challenge_user, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_f478);
            fill(c, &mut r, SELF, 0x100 / 4);
            c.bus.write64(CFG + CFG_NAME_RET, pick_full(&mut r, seed));
            c.bus
                .write64(CFG + CFG_SEND_CHAL_RET, pick_full(&mut r, seed / 2));
            c.g[A0][0] = if seed % 2 == 0 {
                0xabcd_0000_0000_0000u64 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = if seed % 3 == 0 {
                0xfeed_0000_0000_0000u64 | (seed % 7) as u64
            } else {
                (seed % 7) as u64
            };
            c.g[A2][0] = if seed % 4 == 0 {
                0x8000_0000_0000_0000u64
            } else {
                (seed % 2) as u64
            };
            c.g[A3][0] = 0;
            arm(c);
        });
    }

    // --- LobbyMan_CancelChallenge. --------------------------------------------------------
    // Branches: state 0 (v0 preserved), challenge states 0x15/0x16/0x18 with abort 0/1, state 0x19
    // (clear lock), other live states (0x17/1/2); notify 0/1 selects the notice path; message
    // list head spliced with and without high bits in the allocation result.

    pair!(
        old_cancel_chal,
        new_cancel_chal,
        ssx3_ee::s06::f_0025f628__generated,
        a_lobby_man_cancel_challenge
    );

    #[test]
    fn lobby_man_cancel_challenge_boundary() {
        fakes::boundary(old_cancel_chal, new_cancel_chal, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_f628);
            fill(c, &mut r, SELF, 0x300 / 4);
            fill(c, &mut r, HEAD, 0x40 / 4);
            fill(c, &mut r, PREV, 0x40 / 4);
            fill(c, &mut r, MSG, 0x100 / 4);
            fill(c, &mut r, NODE, 0x100 / 4);
            let state = [0u32, 0x15, 0x16, 0x17, 0x18, 0x19, 1, 2][(seed % 8) as usize];
            put32(c, SELF + L_STATE, state);
            put32(c, SELF + L_LOBBY_API, API);
            put32(c, SELF + L_REQUEST_ID, 0x2a + seed);
            msg_list(c, SELF);
            c.bus.write64(CFG + CFG_ABORT_RET, pick_full(&mut r, seed));
            c.bus
                .write64(CFG + CFG_CANCEL_RET, pick_full(&mut r, seed / 2));
            c.bus
                .write64(CFG + CFG_RESET_RET, pick_full(&mut r, seed / 3));
            c.bus
                .write64(CFG + CFG_CLEAR_RET, pick_full(&mut r, seed / 4));
            let msg_ptr = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64 | MSG as u64
            } else {
                MSG as u64
            };
            c.bus.write64(CFG + CFG_ALLOC_TABLE, msg_ptr);
            c.bus.write64(CFG + CFG_ALLOC_TABLE + 8, NODE as u64);
            c.g[A0][0] = if seed % 2 == 0 {
                0x1234_5678_0000_0000u64 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = ((seed / 8) % 2) as u64;
            c.g[A2][0] = ((seed / 16) % 2) as u64;
            c.g[A3][0] = 0;
            arm(c);
        });
    }
}

// The requests, with the shared fixture.
#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        INFO, LOBBY, NAMES, alone, answer, boundary, interrupt, name, poke, put32, setup, text,
    };

    // Every state from 0 to past the ones used, one with an empty low half, and events that are
    // null, null in the low half, and real.
    #[test]
    fn lobby_man_clear_challenge_lock_boundary() {
        const STATES: u32 = 0x1c;
        const NORMAL: u32 = 3 * STATES;
        const CALLS: u32 = 3;
        boundary(
            s06::f_0025f740__generated,
            a_lobby_man_clear_challenge_lock,
            NORMAL + 2 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_f740, 0x100);
                let mut state = match seed % STATES {
                    0x1b => 0x19_0000,
                    state => state,
                };
                c.g[A1][0] =
                    [0, 0x1_0000_0000, 0x1234_5678_0000_00ec][(seed / STATES % 3) as usize];
                if let Some(n) = seed.checked_sub(NORMAL) {
                    state = STATE_GAME_SETUP;
                    c.g[A1][0] = 0xec;
                    interrupt(c, n, CALLS);
                }
                put32(c, LOBBY + L_STATE, state);
                poke(c, 0, LOBBY + L_STATE, 0x55);
            },
        );
    }

    // The same states, with and without a game to abort. The setup changes between its two queries.
    #[test]
    fn lobby_man_cancel_quick_play_boundary() {
        const STATES: u32 = 0x1c;
        const NORMAL: u32 = 2 * STATES;
        const ABORT_CALLS: u32 = 5;
        const SEND_CALLS: u32 = 3;
        boundary(
            s06::f_0025eed8__generated,
            a_lobby_man_cancel_quick_play,
            NORMAL + 2 * ABORT_CALLS + 2 * SEND_CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_eed8, 0x100);
                let mut state = match seed % STATES {
                    0x1b => 0x19_0000,
                    state => state,
                };
                let mut playing = seed / STATES % 2;
                if let Some(n) = seed.checked_sub(NORMAL) {
                    playing = 1;
                    if let Some(n) = n.checked_sub(2 * ABORT_CALLS) {
                        state = 0x12;
                        interrupt(c, n, SEND_CALLS);
                    } else {
                        state = STATE_GAME_SETUP;
                        interrupt(c, n, ABORT_CALLS);
                    }
                }
                put32(c, INFO, playing << 16);
                // An interrupted query answers with the ready state in v0.
                put32(c, STATE_READY, 1);
                if state == STATE_GAME_SETUP {
                    answer(c, 0, 0x7654_3210_0000_0000 | u64::from(INFO));
                }
                put32(c, LOBBY + L_STATE, state);
                poke(c, 0, LOBBY + L_STATE, 0x55);
            },
        );
    }

    const VERSION_TAG: u32 = 0x0048_1370;

    /// The numbers of a challenge: track, version, rank and one's record, then two bytes. All three
    /// options are on, and the version tag is the game's own.
    fn challenge(c: &mut Cpu, numbers: [i32; 7], bytes: [i8; 2]) {
        use crate::difftest::GAME_GP;
        put32(c, GAME_GP - GP_WORLD, INFO);
        answer(c, 4, sx(numbers[0] as u32));
        answer(c, 5, sx(VERSION_TAG));
        put32(c, MATCH_OPTIONS_WORD, 0x1c0);
        for (at, number) in [
            COMM_VERSION_WORD,
            LOCAL_PROFILE + PROFILE_WORD_RANK,
            LOBBY + L_CHAL_BC,
            LOBBY + L_CHAL_C0,
            LOBBY + L_CHAL_C4,
            LOBBY + L_CHAL_B8,
        ]
        .into_iter()
        .zip(&numbers[1..])
        {
            put32(c, at, *number as u32);
        }
        for (at, byte) in [PROFILE_BYTE_A, PROFILE_BYTE_B].into_iter().zip(bytes) {
            c.bus.write8(LOCAL_PROFILE + at, byte as u8);
        }
    }

    /// The longest line that the original has room for. One more win makes it too long.
    const FITTING: [i32; 7] = [14, 5, 6, 99_999, 200_000, 100_000, 100_000];

    // Lines up to the original's limit, one past it, and the longest there is.
    #[test]
    fn lobby_man_send_challenge_long_line() {
        const MIN: i32 = i32::MIN;
        let past = [14, 5, 6, 100_000, 200_000, 100_000, 100_000];
        for (numbers, bytes, line) in [
            (
                FITTING,
                [7, 8],
                &b"challenge 14 7 8 5 1 1 6 1 NA_R_F004 99999 200000 100000 100000"[..],
            ),
            (
                past,
                [7, 8],
                b"challenge 14 7 8 5 1 1 6 1 NA_R_F004 100000 200000 100000 100000",
            ),
            (
                [MIN; 7],
                [-128, -128],
                b"challenge -2147483648 -128 -128 -2147483648 1 1 -2147483648 1 NA_R_F004 \
                  -2147483648 -2147483648 -2147483648 -2147483648",
            ),
        ] {
            for stop in [false, true] {
                let mut c = crate::difftest::fresh();
                setup(&mut c, 0, 0x0025_f4c0, 0x100);
                challenge(&mut c, numbers, bytes);
                if stop {
                    interrupt(&mut c, 7 + 6, 7);
                }
                let sent = alone(&mut c, a_lobby_man_send_challenge, 0x120);
                assert_eq!(sent.text, line);
                assert_eq!(sent.v0, line.len() as u64);
                assert_eq!(sent.returned, !stop);
                let state = c.bus.read32(LOBBY + L_STATE);
                if stop {
                    assert_eq!(state, STATE_READY);
                } else {
                    assert_eq!((state, c.g[V0][0]), (0x16, 0x16));
                }
            }
        }
    }

    // Every kind of name. The options take each bit on its own, and all fields have both signs.
    // Then each call interrupted, and the longest line that the original has room for.
    #[test]
    fn lobby_man_send_challenge_boundary() {
        const NORMAL: u32 = 2 * NAMES + 2;
        const CALLS: u32 = 7;
        const FITS: u32 = NORMAL + 2 * CALLS;
        const VERSION: u32 = 1;
        boundary(
            s06::f_0025f4c0__generated,
            a_lobby_man_send_challenge,
            FITS + 1,
            &|c, seed| {
                use crate::difftest::GAME_GP;
                setup(c, seed, 0x0025_f4c0, 0x100);
                c.g[A1][0] = name(c, seed, 0, 0x100);
                c.g[A2][0] = 0x1234_5678_0000_0000 | u64::from(seed);
                put32(c, LOBBY + L_PEER_NAME, 0x8765_4320);
                poke(c, 0, LOBBY + L_PEER_NAME, 0x8765_1230 + seed);
                if seed == FITS {
                    return challenge(c, FITTING, [7, 8]);
                }
                put32(c, GAME_GP - GP_WORLD, INFO);
                put32(c, INFO + WORLD_NET_IFACE, 0x8000_1230);
                put32(c, GAME_GP - GP_COMM, 0x8000_4560);
                let small = |i: u32| if seed % 2 == 0 { i } else { i.wrapping_neg() };
                // One of the numbers in turn takes more than 16 bits.
                let number = |i: u32, turn: u32| small(i) ^ u32::from(seed % 7 == turn) << 16;
                answer(c, 4, sx(small(14)));
                let version = text(c, VERSION, if seed % 3 == 0 { b"v" } else { b"NA_R_F004" });
                answer(c, 5, 0x7654_3210_0000_0000 | sx(version));
                let options = [0, 1 << 6, 1 << 7, 1 << 8, 0x1c0, !0x1c0][(seed % 6) as usize];
                put32(c, MATCH_OPTIONS_WORD, options);
                put32(c, COMM_VERSION_WORD, number(5, 4));
                put32(c, LOCAL_PROFILE + PROFILE_WORD_RANK, number(6, 5));
                c.bus.write8(LOCAL_PROFILE + PROFILE_BYTE_A, small(7) as u8);
                c.bus.write8(LOCAL_PROFILE + PROFILE_BYTE_B, small(8) as u8);
                // The options are read before the version tag, one's record after it.
                poke(c, 5, MATCH_OPTIONS_WORD, !options);
                poke(c, 5, COMM_VERSION_WORD, 99);
                poke(c, 5, LOCAL_PROFILE + PROFILE_WORD_RANK, 99);
                poke(c, 5, LOCAL_PROFILE + PROFILE_BYTE_A, 0x0063_0063);
                for (i, offset) in [L_CHAL_B8, L_CHAL_BC, L_CHAL_C0, L_CHAL_C4]
                    .iter()
                    .enumerate()
                {
                    poke(c, 5, LOBBY + offset, number(20 + i as u32, i as u32));
                }
                match seed.checked_sub(2 * NAMES) {
                    None => {}
                    Some(case @ 0..=1) => put32(c, LOBBY + L_STATE, case * 0x1_0000),
                    Some(_) => interrupt(c, seed - NORMAL, CALLS),
                }
            },
        );
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        INFO, LOBBY, ROOM, ROUNDS, VALUES, answer, as_reply, boundary, event_at, interrupt, poke,
        put32, reply, setup, text, value,
    };

    const RECORDS: [Option<&[u8]>; 8] = [
        None,
        Some(b""),
        Some(b"1,2,3,4,5,6,7,8"),
        Some(b"0,0,-1,2,ffffffff,1,80000000"),
        Some(b"0,0,1"),
        // Cut within the fifth word.
        Some(b"1,2,3,4,56789abcdef,6,7"),
        Some(b"0,0,1,1,1,1,-7fffffff"),
        // Words that nobody uses are read as well, up to the sixteenth.
        Some(b"10,11,12,13,14,15,16,17,18,19,1a,1b,1c,1d,1e,1f,20"),
    ];

    // Every kind of text in each field, long ones that run into the next field among them.
    #[test]
    fn lobby_man_on_user_stats_reply_boundary() {
        const NUMBERS: [Option<&[u8]>; 4] = [None, Some(b"12"), Some(b"-2"), Some(b"$80000000")];
        const NORMAL: u32 = 8 * VALUES;
        /// The end of the first text stays behind the second one.
        const LONG_THEN_SHORT: u32 = 0;
        const FAILED: u32 = NORMAL + ROUNDS * 2;
        const STATUSES: [u32; 2] = [0x7575_7372, 0x8000_0003];
        boundary(
            s06::f_0025eb00__generated,
            a_lobby_man_on_user_stats_reply,
            FAILED + 2 + ROUNDS * 2,
            &|c, seed| {
                let n = seed as usize;
                let step = seed / VALUES;
                let mut texts = [0, 1, 2].map(|i| value(seed + i * step, 0x100));
                if seed == LONG_THEN_SHORT {
                    texts = [value(3, 0x100), Some(b"short".to_vec()), value(3, 0x100)];
                }
                let fields = [
                    ("M", texts[0].as_deref()),
                    ("N", texts[1].as_deref()),
                    ("A", texts[2].as_deref()),
                    ("F", NUMBERS[n % 4]),
                    ("P", NUMBERS[n / 4 % 4]),
                    ("S", RECORDS[n % 8]),
                    ("R", NUMBERS[n / 16 % 4]),
                ];
                let status = match seed.checked_sub(FAILED) {
                    None => 0,
                    Some(0) => STATUSES[0],
                    Some(_) => STATUSES[1],
                };
                reply(c, seed, 0x0025_eb00, status, &fields);
                event_at(c, ROOM, 0x164);
                poke(c, 0, INFO + 8, 0x7788_99aa);
                match (seed.checked_sub(NORMAL), seed.checked_sub(FAILED + 2)) {
                    (_, Some(n)) => interrupt(c, n, 2),
                    (Some(n), None) if seed < FAILED => interrupt(c, n, 2),
                    _ => {}
                }
            },
        );
    }

    // Down, no entry, an entry whose record would be at null, and each kind of record.
    #[test]
    fn lobby_man_get_room_user_stats_boundary() {
        const ENTRIES: [u64; 3] = [0, 0xffff_ffff_ffff_ffc8, 1 << 32];
        const NORMAL: u32 = 2 + (ENTRIES.len() + RECORDS.len()) as u32;
        boundary(
            s06::f_0025f288__generated,
            a_lobby_man_get_room_user_stats,
            NORMAL + ROUNDS * 2,
            &|c, seed| {
                setup(c, seed, 0x0025_f288, 0x400);
                as_reply(c);
                put32(c, LOBBY + L_ROOM_LIST, 0x8abc_0001);
                put32(c, LOBBY + L_STATE, [0x8000_0000, 0][usize::from(seed == 0)]);
                c.g[A1][0] = 0x1234_5678_8000_0007;
                c.g[A2][0] = 0x5a5a_0000_0000_0000 | sx(ROOM);
                for i in 0..6 {
                    put32(c, ROOM + 4 * i, 0x7777_0000 + i);
                }
                let n = seed.saturating_sub(2) as usize;
                let entry = match ENTRIES.get(n) {
                    Some(&entry) if seed < NORMAL => entry,
                    _ => {
                        let record = RECORDS[(n + 2) % RECORDS.len()].unwrap_or(b"-5,,1,1");
                        let entry: Vec<u8> = (0..0x38).map(|i| b'0' + i % 10).collect();
                        let padded = [&entry[..], record].concat();
                        // The word before the record is an aligned load.
                        let at = text(c, 0, &[&b"x"[..], &padded].concat()) + 1;
                        0x7777_0000_0000_0000 | sx(at)
                    }
                };
                // Without a record nobody may read one at null.
                for (i, byte) in (0..).zip(*b"7,7,7,7,7,7,7\0") {
                    c.bus.write8(i, byte);
                }
                answer(c, 0, entry);
                if let Some(n) = seed.checked_sub(NORMAL) {
                    // An untouched v0 makes the state the entry.
                    put32(c, LOBBY + L_STATE, ROOM + 0x100);
                    interrupt(c, n, 2);
                }
            },
        );
    }

    // Each mode, near misses and other texts, in and out of the state that waits for them.
    #[test]
    fn lobby_man_on_chal_reply_boundary() {
        const MODES: [Option<&[u8]>; 16] = [
            Some(b"chal"),
            Some(b"idle"),
            Some(b"play"),
            None,
            Some(b""),
            Some(b"cha"),
            Some(b"chalk"),
            Some(b"idles"),
            Some(b"pla"),
            Some(b"playing"),
            Some(b"pl\xe1y"),
            Some(b"PLAY"),
            Some(b"zzz"),
            Some(b"play%00er"),
            Some(b"\"chal\"x"),
            Some(b"a mode longer than its buffer"),
        ];
        const STATES: [u32; 3] = [STATE_CHALLENGE_HOST, STATE_READY, 0x1_0015];
        const NORMAL: u32 = 2 * (MODES.len() * STATES.len()) as u32;
        const LOCKS: u32 = NORMAL + ROUNDS;
        boundary(
            s06::f_0025f8a0__generated,
            a_lobby_man_on_chal_reply,
            LOCKS + ROUNDS * 3,
            &|c, seed| {
                let normal = seed < NORMAL;
                let case = if normal { seed as usize } else { 0 };
                let failed = if normal {
                    case >= NORMAL as usize / 2
                } else {
                    seed >= LOCKS
                };
                let mode = MODES[case % MODES.len()];
                let status = u32::from(failed) << 31;
                reply(c, seed, 0x0025_f8a0, status, &[("MODE", mode)]);
                crate::difftest::put_c_str(c, 0x004a_2f40, "");
                for (k, name) in ["MODE", "chal", "idle", "play"].into_iter().enumerate() {
                    crate::difftest::put_c_str(c, TAG_MODE + 8 * k as u32, name);
                }
                put32(c, LOBBY + L_STATE, STATES[case / MODES.len() % 3]);
                put32(c, LOBBY + L_PEER_NAME, 0x8765_4321);
                poke(c, seed % 2, INFO + 8, 0x7788_99aa);
                if !normal {
                    match seed.checked_sub(LOCKS) {
                        None => interrupt(c, seed - NORMAL, 1),
                        Some(n) => interrupt(c, n, 3),
                    }
                }
            },
        );
    }
}

/// `lobby_man_get_room_user_name_value` against the generated `LobbyMan_GetRoomUserName`: the
/// typed side stores the answered flag through the out-pointer as the pointer form does. The only
/// callee is `LobbyList_GetAt`, faked (the entry comes from the fixture).
#[cfg(test)]
mod name_tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's own gate word and magic.
    const GATE: u32 = DATA + 0x2a60;
    const MAGIC: u32 = 0x5e21_0f1e;
    const LOBBY: u32 = DATA + 0x30_0000;
    const CELL: u32 = DATA + 0x30_0100;
    const ENTRY: u32 = DATA + 0x30_0200;
    const RESULT: u32 = DATA + 0x30_0300;
    const GET_AT: u32 = 0x003e_e560;

    fn fake_get_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_at),
                ssx3_ee::s14::f_003ee560__generated,
            );
        }
        let n = c.bus.read32(ENTRY + 0x40);
        let answer = c.bus.read32(ENTRY + 0x44);
        c.bus.write32(ENTRY + 0x40, n + 1);
        fakes::fake_call(c, GET_AT);
        c.g[V0][0] = answer as u64;
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s06::f_0025f1e0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn typed(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (this, index, out) = (arg(c, 0), arg64(c, 1), arg64(c, 2));
        if let Ok(found) = lobby_man_get_room_user_name_value(c, this, index) {
            if let (Some(flag), true) = (found.flag, out != 0) {
                c.sw(out as u32, flag.into());
            }
            c.bus.write64(RESULT, found.name);
            c.g[V0][0] = found.name;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    // Branches: lobby down; no entry (the "no such user" name); an entry with the flag bit set
    // and clear (bit 21 of the word at `+4`, other bits around it); each with and without an
    // out-pointer (the cell keeps its marker when nothing is stored); index lanes with garbage
    // in the high word.
    #[test]
    fn lobby_man_get_room_user_name_value_boundary() {
        fakes::boundary_mapped(
            old,
            typed,
            40,
            &|c, seed| {
                c.pc = 0x0025_f1e0;
                fakes::machine(c, seed, 0x5e21_0f1e_0000, 0);
                c.hooks.miss = fakes::fake_call;
                hook(
                    std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE560),
                    fake_get_at,
                    prev_cell(fake_get_at),
                );
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(LOBBY, if seed % 10 == 0 { 0 } else { 1 });
                c.bus.write32(LOBBY + L_ROOM_LIST, 0x1234_5678);
                c.bus.write32(CELL, 0xfeed_f00d);
                let flag_words = [
                    0u32,
                    1 << 21,
                    0xffff_ffff,
                    !(1 << 21),
                    0x8000_0000,
                    0x0020_0000,
                ];
                c.bus.write32(
                    ENTRY + 4,
                    flag_words[(seed / 3) as usize % flag_words.len()],
                );
                c.bus.write32(ENTRY + 0x40, 0);
                c.bus
                    .write32(ENTRY + 0x44, if seed % 10 == 1 { 0 } else { ENTRY });
                c.g[A0][0] = if seed % 3 == 0 {
                    0x1234_5678_0000_0000 | u64::from(LOBBY)
                } else {
                    u64::from(LOBBY)
                };
                c.g[A1][0] = if seed % 4 == 0 {
                    0xffff_ffff_0000_0000 | u64::from(seed)
                } else {
                    u64::from(seed)
                };
                c.g[A2][0] = if seed % 7 == 2 { 0 } else { u64::from(CELL) };
            },
            fakes::kernel_map,
            &[],
        );
    }
}
