//! `tagsunk_21` (dirtysock), native (cluster n21, list `list-n21-dirtysock-tagsunk-21`):
//! the lobby manager's rank-list count, room-user challenge launcher, challenge cancel, and
//! five reply/stats handlers.
//!
//! `LobbyMan` state stays in guest RAM at its real address and layout (`0x300` bytes), read and
//! written through the named field offsets below. Calls to every other function stay `call_full`
//! calls by address (same-unit functions included) so the call logs match the generated twins'.
//!
//! Installed in `TYPED`:
//! - `LobbyMan_GetRankListCount` (0x25f338)
//! - `LobbyMan_ChallengeRoomUser` (0x25f478)
//! - `LobbyMan_CancelChallenge` (0x25f628)
//! - `LobbyMan_CancelQuickPlay` (0x25eed8)
//! - `LobbyMan_SendChallenge` (0x25f4c0)
//! - `LobbyMan_ClearChallengeLock` (0x25f740)
//!
//! **Held (Rule 4; not in `TYPED`, old register-level bodies stay installed; the typed bodies,
//! adapters and boundary tests below stay test-only/exported for the frontier):**
//! - `LobbyMan_OnUserStatsReply` (0x25eb00): its `0x430`-byte frame has four `TagFieldGetString`
//!   buffers at `frame+0`, `+0x100`, `+0x200`, `+0x300` and a `TagFieldGetBinary` record at
//!   `frame+0x320`; the typed body reads words back from the decoder record and passes the three
//!   name buffers across `strcpy` calls. Frontier: those stack out-records.
//! - `LobbyMan_GetRoomUserStats` (0x25f288): its `0x70`-byte frame's `0x40`-byte record at
//!   `frame+0` is written by legacy `TagFieldGetBinary` (0x3ed678) and read back word-wise.
//!   Frontier: the record at `frame+0`.
//! - `LobbyMan_OnChalReply` (0x25f8a0): its `0x70`-byte frame's 16-byte buffer at `frame+0` is
//!   written by legacy `TagFieldGetString` (0x3ed378) and passed to legacy `strcmp` (0x4165a8).
//!   Frontier: the mode buffer at `frame+0`.
//!
//! Floats: none (the 20.0f timer stores are raw `0x41a0_0000` words; no FPU arithmetic).
//! Not reproduced on purpose: cycle charges, stack frames and register saves (apart from the
//! held prototypes' buffers), and stale argument lanes for callees that ignore them.
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::tags::{write_text, TagRecord};
use crate::tagsunk_17::post_plain_event;
use crate::tagsunk_2::{call_wide, request_frame, send_direct};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};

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
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_GET_BINARY: u32 = 0x003e_d678;
const ATOI: u32 = 0x0041_87c0;
const STRCMP: u32 = 0x0041_65a8;
const STRCPY: u32 = 0x0041_66f4;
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
const ERROR_EVENT_VTABLE: u32 = 0x0048_1290;
const CHAT_EVENT_VTABLE: u32 = 0x0048_1110;
const FMT_EMPTY: u32 = 0x004a_2f40;
const FMT_BINARY: u32 = 0x004a_2f30;
const TAG_MODE: u32 = 0x004a_3220;
const MODE_CHAL: u32 = 0x004a_3228;
const MODE_IDLE: u32 = 0x004a_3230;
const MODE_PLAY: u32 = 0x004a_3238;
const TAG_NAME1: u32 = 0x004a_31d8;
const TAG_NAME2: u32 = 0x004a_2f38;
const TAG_NAME3: u32 = 0x004a_31e0;
const TAG_COUNT1: u32 = 0x004a_31e8;
const TAG_COUNT2: u32 = 0x004a_31f0;
const TAG_RAW: u32 = 0x004a_31f8;
const TAG_COUNT3: u32 = 0x004a_3130;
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` returns
/// normally (an unwinding callee leaves the frame open, as the old epilogue did).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

#[inline]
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

// --- Held (Rule 4): LobbyMan_GetRoomUserStats (0x25f288). --------------------------------------

/// `void LobbyMan_GetRoomUserStats(LobbyMan* self, int index, void* out)` (0x25f288). Held: the
/// `TagFieldGetBinary` record at `frame+0` is legacy stack scratch read back here.
pub fn lobby_man_get_room_user_stats(c: &mut Cpu, this: u64, index: u64, out: u64) -> R<u64> {
    let self_ = this as u32;
    let out_lo = out as u32;
    if c.lw(self_.wrapping_add(L_STATE)) == 0 {
        return Ok(0);
    }
    with_stack(c, 0x70, |c, frame| -> R<u64> {
        let room_list = c.lw(self_.wrapping_add(L_ROOM_LIST));
        let entry = call_full(c, LOBBY_LIST_GET_AT, [room_list, index, 0, 0, 0, 0, 0, 0])?;
        let entry_lo = entry as u32;
        let record = if entry != 0 {
            let r = sx(entry_lo.wrapping_add(0x38));
            if r != 0 {
                let word = c.lw(entry_lo.wrapping_add(0x34));
                c.sw(out_lo, word);
                let parsed = call_full(
                    c,
                    ATOI,
                    [sx(entry_lo.wrapping_add(0x28)), 0, 0, 0, 0, 0, 0, 0],
                )?;
                c.sw(out_lo.wrapping_add(0x10), parsed);
                r
            } else {
                c.sw(out_lo, 0);
                c.sw(out_lo.wrapping_add(0x10), 0);
                0
            }
        } else {
            c.sw(out_lo, 0);
            c.sw(out_lo.wrapping_add(0x10), 0);
            0
        };
        call_full(
            c,
            TAG_FIELD_GET_BINARY,
            [record, sx(frame), 0x40, FMT_BINARY as u64, 0, 0, 0, 0],
        )?;
        let first = c.lw(frame.wrapping_add(8));
        let second = c.lw(frame.wrapping_add(0xc));
        let third = c.lw(frame.wrapping_add(0x10));
        let sixth = c.lw(frame.wrapping_add(0x18));
        let sum = sx((first as u32)
            .wrapping_add(second as u32)
            .wrapping_add(third as u32));
        c.sw(out_lo.wrapping_add(4), first);
        c.sw(out_lo.wrapping_add(0xc), sixth);
        c.sw(out_lo.wrapping_add(8), sum);
        Ok(sum)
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

// --- Held (Rule 4): LobbyMan_OnChalReply (0x25f8a0). -------------------------------------------

/// `void LobbyMan_OnChalReply(LobbyMan* self, int* msg)` (0x25f8a0). Held: the `MODE` tag read by
/// `TagFieldGetString` into the 16-byte buffer at `frame+0` is legacy stack scratch passed to
/// `strcmp`.
pub fn lobby_man_on_chal_reply(c: &mut Cpu, this: u64, msg: u64) -> R<u64> {
    let self_ = this as u32;
    let msg_lo = msg as u32;
    with_stack(c, 0x70, |c, frame| -> R<u64> {
        let field = c.lw(msg_lo.wrapping_add(0xc));
        let found = call_full(
            c,
            TAG_FIELD_FIND,
            [field, TAG_MODE as u64, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            TAG_FIELD_GET_STRING,
            [found, sx(frame), 0x10, FMT_EMPTY as u64, 0, 0, 0, 0],
        )?;
        let code = c.lw(msg_lo.wrapping_add(8));
        if code != 0 {
            if c.lw(self_.wrapping_add(L_STATE)) != 0x15 {
                return Ok(0x15);
            }
            c.sw(self_.wrapping_add(L_STATE), 1);
            call_full(c, LOBBY_MAN_SEND_ABORT_CHAL, [this, 0, 0, 0, 0, 0, 0, 0])?;
            let event = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                [0xc, NET_EVENT_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            let event_lo = event as u32;
            let code2 = c.lw(msg_lo.wrapping_add(8));
            let head = c.lw(self_.wrapping_add(L_EVENT_HEAD));
            c.sw(event_lo.wrapping_add(8), code2);
            c.sw(event_lo, 0x102);
            c.sw(event_lo.wrapping_add(4), ERROR_EVENT_VTABLE as u64);
            let node = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                [0xc, NODE_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            let node_lo = node as u32;
            if sx(node_lo.wrapping_add(8)) != 0 {
                c.sw(node_lo.wrapping_add(8), event);
            }
            c.sw(node_lo, head);
            let prev = c.lw((head as u32).wrapping_add(4));
            c.sw(node_lo.wrapping_add(4), prev);
            let prev2 = c.lw((head as u32).wrapping_add(4));
            c.sw(prev2 as u32, node);
            c.sw((head as u32).wrapping_add(4), node);
            return Ok(head);
        }
        let cmp_chal = call_full(c, STRCMP, [sx(frame), MODE_CHAL as u64, 0, 0, 0, 0, 0, 0])?;
        if cmp_chal == 0 {
            if c.lw(self_.wrapping_add(L_STATE)) != 0x15 {
                return Ok(0x15);
            }
            let peer = c.lw(self_.wrapping_add(L_PEER_NAME));
            return call_full(
                c,
                LOBBY_MAN_SEND_LOCK_CHAL,
                [this, peer, CHAL_LOCK_ID as u64, 0, 0, 0, 0, 0],
            );
        }
        let cmp_idle = call_full(c, STRCMP, [sx(frame), MODE_IDLE as u64, 0, 0, 0, 0, 0, 0])?;
        if cmp_idle == 0 {
            return Ok(0);
        }
        let cmp_play = call_full(c, STRCMP, [sx(frame), MODE_PLAY as u64, 0, 0, 0, 0, 0, 0])?;
        if cmp_play != 0 {
            return Ok(cmp_play);
        }
        if c.lw(self_.wrapping_add(L_STATE)) != 0x15 {
            return Ok(0x15);
        }
        c.sw(self_.wrapping_add(L_STATE), 0x18);
        c.sw(self_.wrapping_add(L_TIMER), TIME_20_F32 as u64);
        let timer_addr = (c.g[GP][0] as u32).wrapping_add(GP_CHALLENGE_TIMER);
        c.sw(timer_addr, TIME_20_F32 as u64);
        Ok(0x18)
    })
}

// --- Held (Rule 4): LobbyMan_OnUserStatsReply (0x25eb00). -------------------------------------

/// `void LobbyMan_OnUserStatsReply(LobbyMan* self, void* msg)` (0x25eb00). Held: the
/// `TagFieldGetString`/`TagFieldGetBinary` out-records in the `0x430`-byte frame are legacy stack
/// scratch read back and passed on to `strcpy`. Returns the posted event-list head, or
/// `0x75757372` for an ignored `uusr` reply.
pub fn lobby_man_on_user_stats_reply(c: &mut Cpu, this: u64, msg: u64) -> R<u64> {
    let self_ = this as u32;
    let msg_lo = msg as u32;
    let reply_type = c.lw(msg_lo.wrapping_add(8));
    if reply_type == 0 {
        with_stack(c, 0x430, |c, frame| -> R<u64> {
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(
                c,
                TAG_FIELD_FIND,
                [field, TAG_NAME1 as u64, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                [found, sx(frame), 0x100, FMT_EMPTY as u64, 0, 0, 0, 0],
            )?;
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(
                c,
                TAG_FIELD_FIND,
                [field, TAG_NAME2 as u64, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                [
                    found,
                    sx(frame.wrapping_add(0x100)),
                    0x100,
                    FMT_EMPTY as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(
                c,
                TAG_FIELD_FIND,
                [field, TAG_NAME3 as u64, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                [
                    found,
                    sx(frame.wrapping_add(0x200)),
                    0x100,
                    FMT_EMPTY as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(
                c,
                TAG_FIELD_FIND,
                [field, TAG_COUNT1 as u64, 0, 0, 0, 0, 0, 0],
            )?;
            let count1 = call_full(c, TAG_FIELD_GET_NUMBER, [found, u64::MAX, 0, 0, 0, 0, 0, 0])?;
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(
                c,
                TAG_FIELD_FIND,
                [field, TAG_COUNT2 as u64, 0, 0, 0, 0, 0, 0],
            )?;
            let count2 = call_full(c, TAG_FIELD_GET_NUMBER, [found, u64::MAX, 0, 0, 0, 0, 0, 0])?;
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(c, TAG_FIELD_FIND, [field, TAG_RAW as u64, 0, 0, 0, 0, 0, 0])?;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                [
                    found,
                    sx(frame.wrapping_add(0x300)),
                    0x14,
                    FMT_EMPTY as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let field = c.lw(msg_lo.wrapping_add(0xc));
            let found = call_full(
                c,
                TAG_FIELD_FIND,
                [field, TAG_COUNT3 as u64, 0, 0, 0, 0, 0, 0],
            )?;
            let count3 = call_full(c, TAG_FIELD_GET_NUMBER, [found, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(
                c,
                TAG_FIELD_GET_BINARY,
                [
                    sx(frame.wrapping_add(0x300)),
                    sx(frame.wrapping_add(0x320)),
                    0x40,
                    FMT_BINARY as u64,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let st2 = c.lw(frame.wrapping_add(0x328));
            let st3 = c.lw(frame.wrapping_add(0x32c));
            let st4 = c.lw(frame.wrapping_add(0x330));
            let st6 = c.lw(frame.wrapping_add(0x338));
            let sum = sx((st2 as u32)
                .wrapping_add(st3 as u32)
                .wrapping_add(st4 as u32));
            let out_msg = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                [0x164, NET_EVENT_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            let out_lo = out_msg as u32;
            c.sw(out_lo.wrapping_add(4), CHAT_EVENT_VTABLE as u64);
            c.sw(out_lo, 0x10d);
            c.sw(out_lo.wrapping_add(0x148), count2);
            c.sw(out_lo.wrapping_add(0x14c), count1);
            call_full(
                c,
                STRCPY,
                [sx(out_lo.wrapping_add(8)), sx(frame), 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                STRCPY,
                [
                    sx(out_lo.wrapping_add(0x28)),
                    sx(frame.wrapping_add(0x100)),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            call_full(
                c,
                STRCPY,
                [
                    sx(out_lo.wrapping_add(0x48)),
                    sx(frame.wrapping_add(0x200)),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let head = c.lw(self_.wrapping_add(L_EVENT_HEAD));
            c.sw(out_lo.wrapping_add(0x150), count3);
            c.sw(out_lo.wrapping_add(0x154), st2);
            c.sw(out_lo.wrapping_add(0x158), sum);
            c.sw(out_lo.wrapping_add(0x15c), st6);
            c.sw(out_lo.wrapping_add(0x160), count1);
            let node = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                [0xc, NODE_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
            )?;
            let node_lo = node as u32;
            if sx(node_lo.wrapping_add(8)) != 0 {
                c.sw(node_lo.wrapping_add(8), out_msg);
            }
            c.sw(node_lo, head);
            let prev = c.lw((head as u32).wrapping_add(4));
            c.sw(node_lo.wrapping_add(4), prev);
            let prev2 = c.lw((head as u32).wrapping_add(4));
            c.sw(prev2 as u32, node);
            c.sw((head as u32).wrapping_add(4), node);
            Ok(head)
        })
    } else if reply_type == 0x7575_7372 {
        Ok(0x7575_7372)
    } else {
        let err_msg = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [0xc, NET_EVENT_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
        )?;
        let err_lo = err_msg as u32;
        let head = c.lw(self_.wrapping_add(L_EVENT_HEAD));
        c.sw(err_lo, 0x102);
        c.sw(err_lo.wrapping_add(4), ERROR_EVENT_VTABLE as u64);
        c.sw(err_lo.wrapping_add(8), reply_type);
        let node = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [0xc, NODE_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
        )?;
        let node_lo = node as u32;
        if sx(node_lo.wrapping_add(8)) != 0 {
            c.sw(node_lo.wrapping_add(8), err_msg);
        }
        c.sw(node_lo, head);
        let prev = c.lw((head as u32).wrapping_add(4));
        c.sw(node_lo.wrapping_add(4), prev);
        let prev2 = c.lw((head as u32).wrapping_add(4));
        c.sw(prev2 as u32, node);
        c.sw((head as u32).wrapping_add(4), node);
        Ok(head)
    }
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

// Test-only adapters for the entries held out of `TYPED` under Rule 4.
#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_get_room_user_stats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_room_user_stats(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_on_chal_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_chal_reply(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_on_user_stats_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_user_stats_reply(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name). The three Rule 4 entries are held out
/// (legacy stack out-records), so the old register-level bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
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
    const CFG_CNT_GSTR: u32 = 0x48;
    const CFG_STR_TABLE: u32 = 0x50;
    const CFG_CNT_GETNUM: u32 = 0x70;
    const CFG_NUM_TABLE: u32 = 0x78;
    const CFG_CNT_BIN: u32 = 0x98;
    const CFG_BIN_SEED: u32 = 0x9c;
    const CFG_COUNT_RET: u32 = 0xa0;
    const CFG_GETAT_RET: u32 = 0xa8;
    const CFG_ATOI_RET: u32 = 0xb0;
    const CFG_FIND_RET: u32 = 0xb8;
    const CFG_ADD_REQ_RET: u32 = 0xc0;
    const CFG_CANCEL_RET: u32 = 0xc8;
    const CFG_RESET_RET: u32 = 0xd0;
    const CFG_CLEAR_RET: u32 = 0xd8;
    const CFG_ABORT_RET: u32 = 0xe0;
    const CFG_LOCK_RET: u32 = 0xe8;
    const CFG_NAME_RET: u32 = 0xf0;
    const CFG_SEND_CHAL_RET: u32 = 0xf8;
    const CFG_SETUP_RET: u32 = 0x100;
    const CFG_NET_ABORT_RET: u32 = 0x108;
    const CFG_IFACE_RET: u32 = 0x110;
    const CFG_BE_RET: u32 = 0x118;
    const CFG_TRACK_RET: u32 = 0x120;
    const CFG_VERSION_RET: u32 = 0x128;
    const CFG_SPRINTF_RET: u32 = 0x130;
    const CFG_SENDMSG_RET: u32 = 0x138;
    const CFG_TAG_STR_PTR: u32 = 0x140;
    const CFG_GSTR_RET: u32 = 0x148;

    const SELF: u32 = DATA + 0x20000;
    const API: u32 = DATA + 0x20400;
    const HEAD: u32 = DATA + 0x21000;
    const PREV: u32 = DATA + 0x21200;
    const MSG: u32 = DATA + 0x22000;
    const OUT: u32 = DATA + 0x23000;
    const NODE: u32 = DATA + 0x24000;
    const NODE2: u32 = DATA + 0x24200;
    const USER: u32 = DATA + 0x25000;
    const PEER: u32 = DATA + 0x25200;
    const OUT_MSG: u32 = DATA + 0x27000;
    const ERR_MSG: u32 = DATA + 0x27400;
    const EVENT_BUF: u32 = DATA + 0x28000;
    const STR_POOL: u32 = DATA + 0x30000;
    const TAGS: u32 = DATA + 0x31000;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put_str(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn set_str_slot(c: &mut Cpu, slot: u32, at: u32) {
        c.bus.write32(CFG + CFG_STR_TABLE + 4 * slot, at);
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

    fn zret_sx(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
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
        fake_lobby_list_get_at s14 OVERRIDE_003EE560 f_003ee560__generated |c| {
            let v = c.bus.read64(CFG + CFG_GETAT_RET);
            zret(c, v)
        };
        fake_atoi s15 OVERRIDE_004187C0 f_004187c0__generated |c| {
            let v = c.bus.read64(CFG + CFG_ATOI_RET);
            zret(c, v)
        };
        fake_tag_field_binary s14 OVERRIDE_003ED678 f_003ed678__generated |c| {
            let n = next_cnt(c, CFG_CNT_BIN);
            let dst = c.g[A1][0] as u32;
            let seed = c.bus.read32(CFG + CFG_BIN_SEED);
            for i in 0..16u32 {
                let w = seed
                    .wrapping_mul(0x9e37_79b9)
                    .wrapping_add(n.wrapping_mul(0x0101_0101))
                    .wrapping_add(i.wrapping_mul(0x85eb_ca6b))
                    .wrapping_add(0x1234_5678);
                c.bus.write32(dst.wrapping_add(4 * i), w);
            }
            zret(c, 0x40)
        };
        fake_tag_field_find s14 OVERRIDE_003EB6D8 f_003eb6d8__generated |c| {
            let v = c.bus.read64(CFG + CFG_FIND_RET);
            zret(c, v)
        };
        fake_tag_field_get_string s14 OVERRIDE_003ED378 f_003ed378__generated |c| {
            let n = next_cnt(c, CFG_CNT_GSTR);
            let dst = c.g[A1][0] as u32;
            let limit = c.g[A2][0] as u32;
            let src = c.bus.read32(CFG + CFG_STR_TABLE + 4 * (n % 8));
            let mut i = 0u32;
            if limit > 0 {
                while i + 1 < limit {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(dst.wrapping_add(i), b);
                    if b == 0 {
                        break;
                    }
                    i += 1;
                }
                c.bus.write8(dst.wrapping_add(i), 0);
            }
            let v = c.bus.read64(CFG + CFG_GSTR_RET);
            zret(c, v)
        };
        fake_tag_field_get_number s14 OVERRIDE_003ECF30 f_003ecf30__generated |c| {
            let n = next_cnt(c, CFG_CNT_GETNUM) % 4;
            let v = c.bus.read64(CFG + CFG_NUM_TABLE + 8 * n);
            zret(c, v)
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = next_cnt(c, CFG_CNT_ALLOC) % 8;
            let v = c.bus.read64(CFG + CFG_ALLOC_TABLE + 8 * n);
            zret(c, v)
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            while i < 0x100 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
            zret(c, sx(dst))
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let a = c.g[A0][0] as u32;
            let b = c.g[A1][0] as u32;
            let mut i = 0u32;
            let mut out = 0u32;
            while i < 0x40 {
                let x = c.bus.read8(a.wrapping_add(i));
                let y = c.bus.read8(b.wrapping_add(i));
                if x != y {
                    out = (x as i32 - y as i32) as u32;
                    break;
                }
                if x == 0 {
                    break;
                }
                i += 1;
            }
            zret_sx(c, out)
        };
        fake_tag_field_set_string s14 OVERRIDE_003EC180 f_003ec180__generated |c| {
            let dst = c.g[A0][0] as u32;
            let limit = c.g[A1][0] as u32;
            let src = c.bus.read32(CFG + CFG_TAG_STR_PTR);
            let mut i = 0u32;
            if limit > 0 {
                while i + 1 < limit {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(dst.wrapping_add(i), b);
                    if b == 0 {
                        break;
                    }
                    i += 1;
                }
                c.bus.write8(dst.wrapping_add(i), 0);
            }
            zret(c, 0)
        };
        fake_lobby_api_add_request s14 OVERRIDE_003E8B10 f_003e8b10__generated |c| {
            let v = c.bus.read64(CFG + CFG_ADD_REQ_RET);
            zret(c, v)
        };
        fake_send_private_message s06 OVERRIDE_0025FB80 f_0025fb80__generated |c| {
            let v = c.bus.read64(CFG + CFG_SENDMSG_RET);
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
        fake_send_lock_chal s06 OVERRIDE_0025FC70 f_0025fc70__generated |c| {
            let v = c.bus.read64(CFG + CFG_LOCK_RET);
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
        fake_net_get_setup s06 OVERRIDE_002591D0 f_002591d0__generated |c| {
            let v = c.bus.read64(CFG + CFG_SETUP_RET);
            zret(c, v)
        };
        fake_net_abort_setup s07 OVERRIDE_00263BA8 f_00263ba8__generated |c| {
            let v = c.bus.read64(CFG + CFG_NET_ABORT_RET);
            zret(c, v)
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read64(CFG + CFG_IFACE_RET);
            zret(c, v)
        };
        fake_be_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read64(CFG + CFG_BE_RET);
            zret(c, v)
        };
        fake_be_get_track s01 OVERRIDE_00144BE0 f_00144be0__generated |c| {
            let v = c.bus.read64(CFG + CFG_TRACK_RET);
            zret(c, v)
        };
        fake_comm_version s06 OVERRIDE_00255A10 f_00255a10__generated |c| {
            let v = c.bus.read64(CFG + CFG_VERSION_RET);
            zret(c, v)
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.bus.read32(CFG + CFG_TAG_STR_PTR);
            let mut i = 0u32;
            while i < 0x80 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
            let v = c.bus.read64(CFG + CFG_SPRINTF_RET);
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

    // --- LobbyMan_GetRoomUserStats (held under Rule 4). -----------------------------------
    // Branches: lobby down, live with no entry, entry wrapping its record pointer to zero, valid
    // entry (whole entry compare with high bits), atoi result, and the binary record words.

    pair!(
        old_room_stats,
        new_room_stats,
        ssx3_ee::s06::f_0025f288__generated,
        a_lobby_man_get_room_user_stats
    );

    #[test]
    fn lobby_man_get_room_user_stats_boundary() {
        fakes::boundary(old_room_stats, new_room_stats, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_f288);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, OUT, 0x40 / 4);
            fill(c, &mut r, USER, 0x80 / 4);
            put32(c, SELF + L_STATE, if seed % 4 == 0 { 0 } else { 1 });
            put32(c, SELF + L_ROOM_LIST, DATA + 0x27000);
            put32(c, USER + 0x34, 0x5150_0000 ^ seed);
            put_str(c, USER + 0x28, b"1234");
            let entry = match seed % 5 {
                0 => 0u64,
                1 => 0xffff_ffc8u64,
                _ => {
                    if seed % 2 == 0 {
                        0x1234_5678_0000_0000u64 | USER as u64
                    } else {
                        USER as u64
                    }
                }
            };
            c.bus.write64(CFG + CFG_GETAT_RET, entry);
            c.bus.write64(CFG + CFG_ATOI_RET, pick_full(&mut r, seed));
            put32(c, CFG + CFG_BIN_SEED, seed);
            c.g[A0][0] = if seed % 3 == 0 {
                0x1111_2222_0000_0000u64 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = if seed % 7 == 0 {
                0x3333_4444_0000_0000u64 | (seed % 4) as u64
            } else {
                (seed % 4) as u64
            };
            c.g[A2][0] = if seed % 6 == 0 {
                0x5555_6666_0000_0000u64 | OUT as u64
            } else {
                OUT as u64
            };
            c.g[A3][0] = 0;
            arm(c);
        });
    }

    // --- LobbyMan_OnChalReply (held under Rule 4). ----------------------------------------
    // Branches: error code with state 0x15 (abort + event post) and other state; code 0 crossed
    // with mode chal/idle/play/none and state 0x15/3 (lock sent, idle no-op, play locks with
    // 20.0f timers, unknown mode returns the strcmp difference).

    pair!(
        old_chal_reply,
        new_chal_reply,
        ssx3_ee::s06::f_0025f8a0__generated,
        a_lobby_man_on_chal_reply
    );

    #[test]
    fn lobby_man_on_chal_reply_boundary() {
        fakes::boundary(old_chal_reply, new_chal_reply, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_f8a0);
            elf_image(c);
            for i in 0..(0x200 / 4) {
                c.bus.write32(CFG + 4 * i, 0);
            }
            c.bus.write64(RESULT, 0);
            fill(c, &mut r, SELF, 0x200 / 4);
            fill(c, &mut r, MSG, 0x40 / 4);
            fill(c, &mut r, HEAD, 0x40 / 4);
            fill(c, &mut r, PREV, 0x40 / 4);
            fill(c, &mut r, EVENT_BUF, 0x100 / 4);
            fill(c, &mut r, NODE2, 0x100 / 4);
            let mode = ((seed / 2) % 4) as usize;
            let code = if (seed / 8) % 2 == 0 { 0 } else { 5 };
            let state = if (seed / 16) % 2 == 0 { 0x15 } else { 3 };
            put32(c, SELF + L_STATE, state);
            put32(c, SELF + L_PEER_NAME, PEER);
            put32(c, SELF + L_TIMER, 0x3f80_0000);
            put32(c, GAME_GP.wrapping_add(GP_CHALLENGE_TIMER), 0x1122_3344);
            msg_list(c, SELF);
            put32(c, MSG + 0xc, TAGS);
            put32(c, MSG + 8, code);
            put_str(c, TAGS, b"MODE=chal");
            let modes: [&[u8]; 4] = [&b"chal"[..], &b"idle"[..], &b"play"[..], &b"none"[..]];
            let mode_at = STR_POOL + 0x40 * mode as u32;
            put_str(c, mode_at, modes[mode]);
            set_str_slot(c, 0, mode_at);
            c.bus.write64(CFG + CFG_FIND_RET, (DATA + 0x3a000) as u64);
            c.bus.write64(CFG + CFG_LOCK_RET, pick_full(&mut r, seed));
            c.bus
                .write64(CFG + CFG_ABORT_RET, pick_full(&mut r, seed / 2));
            c.bus.write64(CFG + CFG_ALLOC_TABLE, EVENT_BUF as u64);
            c.bus.write64(CFG + CFG_ALLOC_TABLE + 8, NODE2 as u64);
            c.g[A0][0] = if seed % 5 == 0 {
                0x1111_0000_0000_0000u64 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = if seed % 7 == 0 {
                0x2222_0000_0000_0000u64 | MSG as u64
            } else {
                MSG as u64
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            arm(c);
        });
    }

    // --- LobbyMan_OnUserStatsReply (held under Rule 4). -----------------------------------
    // Branches: `uusr` ignored, other type posts a kind-0x102 error event, type 0 parses three
    // names, three counts and the binary stats record into a kind-0x10D event; both posted paths
    // splice a list node and return the list head.

    pair!(
        old_on_user_stats,
        new_on_user_stats,
        ssx3_ee::s06::f_0025eb00__generated,
        a_lobby_man_on_user_stats_reply
    );

    #[test]
    fn lobby_man_on_user_stats_reply_boundary() {
        fakes::boundary(old_on_user_stats, new_on_user_stats, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_eb00);
            fill(c, &mut r, SELF, 0x200 / 4);
            fill(c, &mut r, MSG, 0x40 / 4);
            fill(c, &mut r, HEAD, 0x40 / 4);
            fill(c, &mut r, PREV, 0x40 / 4);
            fill(c, &mut r, OUT_MSG, 0x200 / 4);
            fill(c, &mut r, ERR_MSG, 0x40 / 4);
            fill(c, &mut r, NODE, 0x100 / 4);
            msg_list(c, SELF);
            let ty = [0u32, 0x7575_7372, 7 + seed][(seed % 3) as usize];
            put32(c, MSG + 8, ty);
            put32(c, MSG + 0xc, DATA + 0x3a000);
            let strings: [&[u8]; 4] = [
                &b"mike"[..],
                &b"nina"[..],
                &b"anna"[..],
                &b"0102030405060708"[..],
            ];
            for (k, s) in strings.iter().enumerate() {
                let at = STR_POOL + 0x40 * k as u32;
                put_str(c, at, s);
                set_str_slot(c, k as u32, at);
            }
            for k in 0..4u32 {
                c.bus
                    .write64(CFG + CFG_NUM_TABLE + 8 * k, pick_full(&mut r, seed + k));
            }
            put32(c, CFG + CFG_BIN_SEED, seed);
            c.bus.write64(CFG + CFG_FIND_RET, (DATA + 0x3a000) as u64);
            c.bus
                .write64(CFG + CFG_GSTR_RET, pick_full(&mut r, seed / 2));
            let first = if ty == 0 { OUT_MSG } else { ERR_MSG };
            c.bus.write64(CFG + CFG_ALLOC_TABLE, first as u64);
            c.bus.write64(CFG + CFG_ALLOC_TABLE + 8, NODE as u64);
            c.g[A0][0] = if seed % 2 == 0 {
                0xaaaa_0000_0000_0000u64 | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = if seed % 3 == 0 {
                0xbbbb_0000_0000_0000u64 | MSG as u64
            } else {
                MSG as u64
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            arm(c);
        });
    }
}

// The requests, with the shared fixture.
#[cfg(all(test, feature = "ee-reference"))]
mod request_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        alone, answer, boundary, interrupt, name, poke, put32, setup, text, INFO, LOBBY, NAMES,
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
