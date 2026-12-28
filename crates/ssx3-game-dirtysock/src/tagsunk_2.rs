//! `tagsunk_2` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-2`): the lobby accessors, quick-match/private-message
//! helpers and the buddy manager lifecycle.
//!
//! The `LobbyMan` and `BuddyMan` objects and the event-list nodes stay in guest RAM at
//! their addresses and layouts because other areas and register-level code read them;
//! fields are reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address (`call_ptr` with `JOB_RA`), passing
//! every register lane the old body leaves for the callee (whole 64-bit lanes for the
//! forwarded pointers/indexes/values).
//!
//! `LobbyMan_OnQuickPlayReply` and `LobbyMan_SendLockChal` build a type-258 error event
//! (`0x481290`, status at `+8`) or a type-272 event (`0x4812b0`) and link a new list node
//! (`{next, prev, event}`) into `mEventList.mpHead`; the allocator call and node layout
//! stay explicit. `LobbyMan_SendLockChal` also stores the two timeout words (`20.0f` at
//! `self+0xe0`, `21.0f` at `gp+0x2064`) with the old `swc1` semantics.
//!
//! `BuddyMan_ClearMessages` keeps the dispatcher-shaped loop and its event resume head
//! (`0x261088`, and the head `0x2610ac` for a thread switch inside the message destructor
//! call): the caller's `ra` and `s0` wait in Rust (`PendingClears`, by stack pointer) instead of
//! the old `0x20` frame, and the loop registers are left as the original left them before
//! `back_edge_unwinds` so a re-entering trampoline finds the old context.
//!
//! Request records are owned until one send borrows their bytes, lent (`scratch::lend`) at the
//! base of the old frame. Room formatting and rank decoding also stay in Rust.
//!
//! Floats: `SendLockChal`'s two timeout words are exact stored bit patterns (`20.0f` and
//! `21.0f`); no FPU arithmetic. Not reproduced on purpose: cycle charges, private stack
//! locals and saved registers,
//! event delivery timing in the clear loop (native code charges no cycles), and stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::back_edge_unwinds;
use crate::tags::TagRecord;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_MAN_GET_ROOM_NAME: u32 = 0x0025_f150;
const LOBBY_MAN_MOVE_TO_ROOM: u32 = 0x0025_d860;
const LOBBY_MAN_LOOKUP_PEER_ADDR: u32 = 0x0025_a730;
const LOBBY_API_PING: u32 = 0x003e_8dc0;
const LOBBY_MAN_SEND_PRIVATE_MESSAGE: u32 = 0x0025_fb80;
const LOBBY_MAN_SEND_LOCK_CHAL: u32 = 0x0025_fc70;
const LOBBY_API_GET_TEXT: u32 = 0x003e_8a70;
const LOBBY_API_SEND: u32 = 0x003e_8b10;
const LOBBY_LIST_VISIBLE_COUNT: u32 = 0x003e_e558;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const CBXSTRING_RESET: u32 = 0x0031_80b8;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const BUDDY_MAN_CLEAR_LOGIN: u32 = 0x0026_1058;
const BUDDY_MAN_CLEAR_MESSAGES: u32 = 0x0026_1070;
const BUDDY_MAN_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_MAN_DTOR: u32 = 0x0026_89b8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `LobbyMan` fields (`include/online/lobbyman.h`).
const LOBBY_LOBBY_API: u32 = 0x054; // mpLobbyApi
const LOBBY_ROOM_LIST: u32 = 0x05c; // mpRoomList
const LOBBY_USER_LIST: u32 = 0x060; // mpUserList
const LOBBY_ROOM_NAME: u32 = 0x084; // mRoomName.Str
const LOBBY_MATCH_TYPE: u32 = 0x0a4; // mMatchType
const LOBBY_EVENT_HEAD: u32 = 0x0f0; // mEventList.mpHead
const LOBBY_TIMEOUT: u32 = 0x0e0; // mTimeout
// mNewAccount (`tLobbyAccount` at 0x260).
const ACCOUNT_NAME: u32 = 0x260;
const ACCOUNT_PASSWORD: u32 = 0x264;
const ACCOUNT_CONFIRM: u32 = 0x268;
const ACCOUNT_MAIL: u32 = 0x26c;
const ACCOUNT_PARENT_MAIL: u32 = 0x270;
const ACCOUNT_BORN_MONTH: u32 = 0x288;
const ACCOUNT_BORN_DAY: u32 = 0x28c;
const ACCOUNT_BORN_YEAR: u32 = 0x290;
const ACCOUNT_GENDER: u32 = 0x294;
const ACCOUNT_SPAM0: u32 = 0x298;
const ACCOUNT_SPAM1: u32 = 0x29c;
const ACCOUNT_LEGAL: u32 = 0x2a0;

/// `BuddyMan` fields (`include/online/buddyman.h`).
const BUDDY_PORT: u32 = 0x040;
const BUDDY_MSG_TIMEOUT: u32 = 0x0a4;
const BUDDY_MESSAGES_START: u32 = 0x0ac;
const BUDDY_MESSAGES_FINISH: u32 = 0x0b0;
const BUDDY_MESSAGES_END: u32 = 0x0b4;
const BUDDY_CHALLENGERS_START: u32 = 0x0bc;
const BUDDY_CHALLENGERS_FINISH: u32 = 0x0c0;
const BUDDY_CHALLENGERS_END: u32 = 0x0c4;
const BUDDY_API: u32 = 0x0c8;
const BUDDY_ROSTER: u32 = 0x0cc;
const BUDDY_ERROR: u32 = 0x0d0;
const BUDDY_STATE: u32 = 0x0d8;
const BUDDY_DISCONNECTED: u32 = 0x0dc;
const BUDDY_LOGGED_IN: u32 = 0x0e0;
const BUDDY_UNK_E4: u32 = 0x0e4;
const BUDDY_ROSTER_DONE: u32 = 0x0e8;
const BUDDY_RESOURCE: u32 = 0x0ec;

/// `gp`-relative globals.
const GP_BUDDY_MAN: u32 = 0x238; // BuddyMan_mBuddyMan
const GP_EMPTY_STRING: u32 = 0xda0; // cBXString_EmptyString pointer
const GP_CHALLENGE_COUNTDOWN: u32 = 0x2064; // LobbyMan_challengeCountdown

/// String and table literals used by the rewritten bodies.
const STR_NET_EVENT: u32 = 0x0048_0488; // "NetEvent"
const STR_STL_BLOCK: u32 = 0x0048_04a8; // "StlBlock"
const STR_LOCK_CHAL: u32 = 0x0048_0910; // str_lockChal_b
const STR_EMPTY_I: u32 = 0x004a_2f40; // str_empty_i
const VT_ONLINE_EVENT: u32 = 0x0048_12b0; // online_Event_vtbl
const VT_ERROR_EVENT: u32 = 0x0048_1290; // online_ErrorEvent_vtbl

/// `LobbyMan_LobbyFunctor_onPingReceived_invoke` callback.
const PING_CALLBACK: u32 = 0x0026_8d88;
const QUERY_OWN_STATS_CALLBACK: u32 = 0x0026_8cc0;
const CREATE_ROOM_CALLBACK: u32 = 0x0026_8d60;
const REQUEST_NEWS_CALLBACK: u32 = 0x0026_8dd8;
const QUICK_PLAY_CALLBACK: u32 = 0x0026_8e78;
const CHALLENGE_CALLBACK: u32 = 0x0026_8ea0;
const PRIVATE_MESSAGE_CALLBACK: u32 = 0x0026_8ec8;

/// Event types, states and status words.
const EVENT_TYPE_QUICK_MATCH_ERROR: u32 = 0x102; // 258
const EVENT_TYPE_LOCK_CHAL: u32 = 0x110; // 272
const STATE_REQUESTING_QUICKMATCH: u32 = 0x12;
const STATE_QUERY_OWN_STATS: u32 = 0x1b;
const STATE_CREATE_ROOM: u32 = 0x11;
const STATE_REQUEST_NEWS: u32 = 0xe;
const STATE_CHALLENGE_HOST: u32 = 0x15;
const STATE_CHALLENGE_JOIN: u32 = 0x18;
const STATE_QUICKMATCH_OK: u32 = 0x14;
const STATE_CHALLENGE_LOCKED: u32 = 0x17;
const LOBBY_STATE_READY: u32 = 0x01;
const QUICK_MATCH_TIMEOUT: u32 = 0x1388; // 5000
const NO_SUCH_USER_NAME: u32 = 0x004a_2ed0;

/// `Lobby_ListGetAt` entry fields (`Lobby_User`/`Lobby_Room`).
const ROOM_FLAGS: u32 = 0x0a;
const USER_FLAG_WORD: u32 = 0x04;
const ENTRY_NAME: u32 = 0x08;
const ROOM_NAME: u32 = 0x1c;

/// The `"room"` tag passed to `LobbyApi_getText`.
const TAG_ROOM: u32 = 0x726f_6f6d;
/// The `"chal"` tag passed to `LobbyApi_sendCommand`.
const TAG_CHAL: u32 = 0x6368_616c;

/// Allocator flags `0x20000000` (one of the game's pools).
const ALLOC_FLAGS: u32 = 0x2000_0000;

/// `BuddyMan_ClearMessages` resume heads and extent.
const CLEAR_ENTRY: u32 = 0x0026_1070;
const CLEAR_RESUME: u32 = 0x0026_1088;
const CLEAR_RESUME_ALT: u32 = 0x0026_1084;
const CLEAR_HEAD: u32 = 0x0026_10ac;
const CLEAR_END: u32 = 0x0026_10cc;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `gcall` with whole registers: the unused ones of `a0`..`a3` are cleared, `t0` and up are left
/// alone unless given.
pub(crate) fn call_wide<const N: usize>(c: &mut Cpu, target: u32, args: [u64; N]) -> R<u64> {
    for r in [A0, A1, A2, A3] {
        c.g[r][0] = 0;
    }
    for (r, value) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(args) {
        c.g[r][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// [`call_wide`] through a function pointer. The original loads it into `v0`, where a callee
/// without a result leaves it.
pub(crate) fn call_through<const N: usize>(c: &mut Cpu, target: u64, args: [u64; N]) -> R<u64> {
    c.g[V0][0] = target;
    call_wide(c, target as u32, args)
}

// --- LobbyMan accessors and requests. ---------------------------------------------------------

const LOBBY_MAN_SEND_REQUEST: u32 = 0x0025_b608;
const LOBBY_PERSONA: u32 = 0x80;
const LOBBY_RANK_MODE: u32 = 0xf8;
const LOBBY_RANK_LISTS: u32 = 0x1ec;
const RANK_DATA: u32 = 0x28;

const KEY_PERS: u64 = 0x004a_3108;
const KEY_NAME: u64 = 0x004a_2f58;
const KEY_PASS: u64 = 0x004a_3040;
const KEY_KIND: u64 = 0x004a_3200;
const KEY_QMFP: u64 = 0x004a_3208;
const KEY_HOST: u64 = 0x004a_2f68;
const KEY_PRIV: u64 = 0x004a_3258;
const KEY_TEXT: u64 = 0x004a_3010;
const KEY_ATTR: u64 = 0x004a_3260;

const ROOM_FORMAT: u32 = 0x004a_3150;
const DEATH_RACE: u64 = 0x0048_08d0;
const LONG_WORDS: u64 = 0x004a_2f30; // "l*"
const HOST_YES: u64 = 0x004a_3240;
const HOST_NO: u64 = 0x004a_3250;

/// Keep the original depth at guest calls, including on unwind. Only the final send
/// gets a pointer into this frame. Being replaced by `scratch::lend` around the send (#408);
/// delete it with its last user.
pub(crate) fn request_frame<T>(
    c: &mut Cpu,
    size: u32,
    body: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let stack = c.g[SP][0] as u32;
    let sp = stack.wrapping_sub(size);
    c.g[SP][0] = sx(sp);
    let answer = body(c, sp)?;
    c.g[SP][0] = sx(stack);
    Ok(answer)
}

/// Send `record` through the lobby manager, which keeps `state` until the reply. The caller's last
/// setter supplies v0 when the send leaves it alone.
pub(crate) fn send_request(
    c: &mut Cpu,
    this: u64,
    sp: u32,
    record: &TagRecord,
    state: u32,
    tag: u32,
    callback: u32,
) -> R<u64> {
    record.lend(c, sp);
    c.f[12] = 20.0f32.to_bits();
    c.g[A0][0] = this;
    c.g[A1][0] = sx(state);
    c.g[A2][0] = sx(tag);
    c.g[A3][0] = sx(sp);
    c.g[T0][0] = sx(callback);
    call_ptr(c, LOBBY_MAN_SEND_REQUEST, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Send `record` straight to the lobby API, with `user` for its callback.
pub(crate) fn send_direct(
    c: &mut Cpu,
    this: u64,
    sp: u32,
    record: &TagRecord,
    tag: u32,
    callback: u32,
    user: u64,
) -> R<u64> {
    record.lend(c, sp);
    c.g[A0][0] = c.lw((this as u32).wrapping_add(LOBBY_LOBBY_API));
    c.g[A1][0] = sx(tag);
    c.g[A2][0] = sx(sp);
    c.g[A3][0] = sx(callback);
    c.g[T0][0] = user;
    call_ptr(c, LOBBY_API_SEND, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `int LobbyMan_QueryOwnStats(LobbyMan* self)` (0x25cfe0).
/// Query online statistics for the lobby's current persona.
pub fn lobby_man_query_own_stats(c: &mut Cpu, this: u64) -> R<u64> {
    let mut record = TagRecord::new(0x200);
    let name = c.lw((this as u32).wrapping_add(LOBBY_PERSONA));
    c.g[V0][0] = record.set_string(c, KEY_PERS, name)?;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x220, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_QUERY_OWN_STATS,
            u32::from_be_bytes(*b"onln"),
            QUERY_OWN_STATS_CALLBACK,
        )
    })
}

/// `int LobbyMan_PeekRoom(LobbyMan* self, int index)` (0x25d770).
/// Peek at the indexed room, using an empty name for the all-ones index.
pub fn lobby_man_peek_room(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    if c.lw(this as u32) == 0 {
        c.g[V1][0] = 0x004a_0000;
        return Ok(0);
    }
    let mut record = TagRecord::new(0x100);
    let name = if index == u64::MAX {
        sx(STR_EMPTY_I)
    } else {
        c.g[V0][0] = u64::MAX;
        call_wide(c, LOBBY_MAN_GET_ROOM_NAME, [this, index])?
    };
    c.g[V0][0] = record.set_string(c, KEY_NAME, name)?;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x130, |c, sp| {
        send_direct(c, this, sp, &record, u32::from_be_bytes(*b"peek"), 0, 0)
    })
}

/// `int LobbyMan_CreateRoom(LobbyMan* self, const char* name, const char* suffix, const char* password)` (0x25dac0).
/// Create a room with a two-part name and an optional password.
pub fn lobby_man_create_room(
    c: &mut Cpu,
    this: u64,
    name: u32,
    suffix: u64,
    password: u64,
) -> R<u64> {
    if c.lw(this as u32) == 0 {
        c.g[V1][0] = suffix;
        return Ok(0);
    }
    let line = sprintf_guest_format(
        c,
        ROOM_FORMAT,
        &[Arg::GuestStr(name), Arg::GuestStr(suffix as u32)],
    );
    let mut record = TagRecord::new(0x100);
    let mut result = record.set_bytes(c, KEY_NAME, &line)?;
    if password != 0 {
        result = record.set_string(c, KEY_PASS, password)?;
    }
    c.g[V0][0] = result;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x240, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_CREATE_ROOM,
            TAG_ROOM,
            CREATE_ROOM_CALLBACK,
        )
    })
}

/// `int LobbyMan_RequestNews(LobbyMan* self, int number)` (0x25e0c8).
/// Request the numbered news item while connected.
pub fn lobby_man_request_news(c: &mut Cpu, this: u64, number: u64) -> R<u64> {
    if c.lw(this as u32) == 0 {
        return Ok(0);
    }
    let mut record = TagRecord::new(0x100);
    c.g[V0][0] = record.set_number(c, KEY_NAME, number)?;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x120, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_REQUEST_NEWS,
            u32::from_be_bytes(*b"news"),
            REQUEST_NEWS_CALLBACK,
        )
    })
}

/// `int LobbyMan_StartQuickPlay(LobbyMan* self, const void* criteria, int matchType)` (0x25ee20).
/// Start quick play when ready. The game publishes the match type before reading the five
/// words of search criteria.
pub fn lobby_man_start_quick_play(
    c: &mut Cpu,
    this: u64,
    criteria: u64,
    match_type: u64,
) -> R<u64> {
    let state = c.lw(this as u32);
    if state != LOBBY_STATE_READY as u64 {
        c.g[V1][0] = match_type;
        return Ok(if state == 0 { 0 } else { state ^ 1 });
    }
    c.sw((this as u32).wrapping_add(LOBBY_MATCH_TYPE), match_type);
    let mut record = TagRecord::new(0x100);
    record.set_string(c, KEY_KIND, DEATH_RACE)?;
    c.g[V0][0] = record.set_structure(c, KEY_QMFP, criteria, 0x14, LONG_WORDS)?;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x130, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_REQUESTING_QUICKMATCH,
            u32::from_be_bytes(*b"quik"),
            QUICK_PLAY_CALLBACK,
        )
    })
}

/// The owned result of `LobbyMan_GetRankListEntry`: the entry (0 when the lobby is not up or the
/// list has none) and, when there is one, what the old body stores through its two out-pointers.
/// Typed callers keep the two words in Rust instead of lending stack words.
pub struct RankListEntry {
    pub entry: u64,
    pub found: Option<RankWords>,
}

/// The two words of a found rank entry (`right` is the second out-word as it is; the first is
/// [`RankListEntry::first_word`]).
pub struct RankWords {
    mode: u32,
    left: u32,
    pub right: u32,
}

impl RankListEntry {
    /// The first out-word: the entry's first word in mode 0, the parsed left word otherwise.
    /// (Read after the second out-word is stored, as the old body does: the out-pointers may
    /// alias the mode or the entry.)
    pub fn first_word(&self, c: &mut Cpu) -> u64 {
        let words = self.found.as_ref().expect("a found entry");
        if c.lw(words.mode) == 0 {
            c.lw(self.entry as u32)
        } else {
            sx(words.left)
        }
    }
}

/// `void* LobbyMan_GetRankListEntry(LobbyMan* self, int index)` (0x25f388) as an owned value: the
/// entry and its two parsed words, nothing stored.
pub fn lobby_man_get_rank_list_entry_value(c: &mut Cpu, this: u32, index: u64) -> R<RankListEntry> {
    if c.lw(this) == 0 {
        return Ok(RankListEntry {
            entry: 0,
            found: None,
        });
    }
    let mode = this.wrapping_add(LOBBY_RANK_MODE);
    let table = this.wrapping_add((c.lw(mode) as u32).wrapping_mul(4));
    let list = c.lw(table.wrapping_add(LOBBY_RANK_LISTS));
    c.g[V0][0] = sx(table);
    let entry = call_wide(c, LOBBY_LIST_GET_AT, [list, index])?;
    let mut found = None;
    if entry != 0 {
        let data = (entry as u32).wrapping_add(RANK_DATA);
        let [left, right] = crate::tags_4::binary_words::<2>(c, sx(data), LONG_WORDS)
            .expect("the repeated rank template fills both words");
        c.g[V1][0] = sx(right);
        found = Some(RankWords { mode, left, right });
    }
    Ok(RankListEntry { entry, found })
}

/// `void* LobbyMan_GetRankListEntry(LobbyMan* self, int index, int* first, int* second)` (0x25f388).
/// Read a ranked entry. The second output can alias the mode or the entry's first word.
pub fn lobby_man_get_rank_list_entry(
    c: &mut Cpu,
    this: u32,
    index: u64,
    first: u32,
    second: u32,
) -> R<u64> {
    let result = lobby_man_get_rank_list_entry_value(c, this, index)?;
    if let Some(words) = &result.found {
        c.sw(second, sx(words.right));
        let value = result.first_word(c);
        c.sw(first, value);
    }
    Ok(result.entry)
}

fn challenge(c: &mut Cpu, this: u64, name: u64, host: u64, state: u32) -> R<u64> {
    let mut record = TagRecord::new(0x100);
    record.set_string(c, KEY_PERS, name)?;
    c.g[V0][0] = record.set_string(c, KEY_HOST, host)?;
    c.g[V1][0] = LOBBY_STATE_READY as u64;
    c.sw(this as u32, LOBBY_STATE_READY as u64);
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x120, |c, sp| {
        send_request(c, this, sp, &record, state, TAG_CHAL, CHALLENGE_CALLBACK)
    })
}

/// `int LobbyMan_ChalRequestHost(LobbyMan* self, const char* name)` (0x25fa48).
/// Ask to host a challenge against this persona.
pub fn lobby_man_chal_request_host(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    challenge(c, this, name, HOST_YES, STATE_CHALLENGE_HOST)
}

/// `int LobbyMan_ChalRequestJoin(LobbyMan* self, const char* name)` (0x25fad0).
/// Ask to join this persona's challenge.
pub fn lobby_man_chal_request_join(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    challenge(c, this, name, HOST_NO, STATE_CHALLENGE_JOIN)
}

/// `int LobbyMan_SendPrivateMessage(LobbyMan* self, const char* recipient, const char* text)` (0x25fb80).
/// Send a private message with the game's private-message attribute mask.
pub fn lobby_man_send_private_message(c: &mut Cpu, this: u64, recipient: u64, text: u64) -> R<u64> {
    let mut record = TagRecord::new(0x100);
    record.set_string(c, KEY_PRIV, recipient)?;
    record.set_string(c, KEY_TEXT, text)?;
    c.g[V0][0] = record.set_flags(c, KEY_ATTR, 0x4000_4000)?;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, 0x130, |c, sp| {
        send_direct(
            c,
            this,
            sp,
            &record,
            u32::from_be_bytes(*b"mesg"),
            PRIVATE_MESSAGE_CALLBACK,
            this,
        )
    })
}

/// `void LobbyMan_joinRoomAt(LobbyMan* self, int index, const char* password)` (0x25d800):
/// pass the room name (looked up by index, or the empty string for -1) to
/// `LobbyMan_joinRoom`.
pub fn lobby_man_move_to_room_index(c: &mut Cpu, self_: u64, index: u64, password: u64) -> R<u64> {
    let name = if index == u64::MAX {
        sx(STR_EMPTY_I)
    } else {
        call_full(
            c,
            LOBBY_MAN_GET_ROOM_NAME,
            [self_, index, password, 0, 0, 0, 0, 0],
        )?
    };
    call_full(
        c,
        LOBBY_MAN_MOVE_TO_ROOM,
        [self_, name, password, 0, 0, 0, 0, 0],
    )
}

/// `char* LobbyMan_getRoomName(LobbyMan* self)` (0x25da90): the room name string when the
/// lobby API is up and the name is non-empty, else 0.
pub fn lobby_man_get_kick_reason(c: &mut Cpu, self_: u32) -> u64 {
    if c.lw(self_.wrapping_add(LOBBY_LOBBY_API)) == 0 {
        return 0;
    }
    let name = c.lw(self_.wrapping_add(LOBBY_ROOM_NAME));
    if name == 0 {
        return 0;
    }
    if c.lb(name as u32) == 0 {
        return 0;
    }
    name
}

/// `void LobbyMan_pingPlayer(LobbyMan* self, const char* key, int def)` (0x25dd08): look up
/// the peer address for the key and send a 'ping' request with a 5 s timeout.
pub fn lobby_man_ping_user(c: &mut Cpu, self_: u64, key: u64, def: u64) -> R<u64> {
    if c.lw(self_ as u32) == 0 {
        return Ok(0);
    }
    let addr = call_full(
        c,
        LOBBY_MAN_LOOKUP_PEER_ADDR,
        [self_, key, def, 0, 0, 0, 0, 0],
    )?;
    let api = c.lw((self_ as u32).wrapping_add(LOBBY_LOBBY_API));
    let ret = call_full(
        c,
        LOBBY_API_PING,
        [
            api,
            key,
            addr,
            QUICK_MATCH_TIMEOUT as u64,
            PING_CALLBACK as u64,
            self_,
            0,
            0,
        ],
    )?;
    Ok(ret)
}

/// `void LobbyMan_onQuickMatchResponse(LobbyMan* self, LobbyApiMsgT* msg)` (0x25f030):
/// on success move state 18 to 20; otherwise set state 1 and post a type-258 error event
/// carrying the status.
pub fn lobby_man_on_quick_play_reply(c: &mut Cpu, self_: u32, msg: u32) -> R<u64> {
    let status = c.lw(msg.wrapping_add(8));
    if status == 0 {
        let state = c.lw(self_);
        if state != STATE_REQUESTING_QUICKMATCH as u64 {
            return Ok(STATE_REQUESTING_QUICKMATCH as u64);
        }
        c.sw(self_, STATE_QUICKMATCH_OK as u64);
        return Ok(STATE_QUICKMATCH_OK as u64);
    }
    c.sw(self_, LOBBY_STATE_READY as u64);
    // The old body reloads the status after the state store and before the event allocation.
    let status = c.lw(msg.wrapping_add(8));
    let event_alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [0xc, STR_NET_EVENT as u64, ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    let event = event_alloc as u32;
    let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD));
    c.sw(event, EVENT_TYPE_QUICK_MATCH_ERROR as u64);
    c.sw(event.wrapping_add(4), VT_ERROR_EVENT as u64);
    c.sw(event.wrapping_add(8), status);
    let node_alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [0xc, STR_STL_BLOCK as u64, ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    let node = node_alloc as u32;
    if node.wrapping_add(8) != 0 {
        c.sw(node.wrapping_add(8), event as u64);
    }
    c.sw(node, head);
    let prev = c.lw((head as u32).wrapping_add(4));
    c.sw(node.wrapping_add(4), prev);
    let prev_reload = c.lw((head as u32).wrapping_add(4));
    c.sw(prev_reload as u32, node as u64);
    c.sw((head as u32).wrapping_add(4), node as u64);
    Ok(head)
}

/// `int LobbyMan_getnumrooms(LobbyMan* self)` (0x25f120): the visible room count of the
/// room list, or 0 when the lobby is not up.
pub fn lobby_man_get_room_count(c: &mut Cpu, self_: u32) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let list = c.lw(self_.wrapping_add(LOBBY_ROOM_LIST));
    call_full(c, LOBBY_LIST_VISIBLE_COUNT, [list, 0, 0, 0, 0, 0, 0, 0])
}

/// `char* LobbyMan_getRoomNameAt(LobbyMan* self, int roomIndex)` (0x25f150): the name string
/// at entry `+0x1c`, or 0 when the lobby is not up.
pub fn lobby_man_get_room_name(c: &mut Cpu, self_: u32, index: u64) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let list = c.lw(self_.wrapping_add(LOBBY_ROOM_LIST));
    let entry = call_full(c, LOBBY_LIST_GET_AT, [list, index, 0, 0, 0, 0, 0, 0])?;
    Ok(sx((entry as u32).wrapping_add(ROOM_NAME)))
}

/// `int LobbyMan_isRoomLocked(LobbyMan* self, int roomIndex)` (0x25f180): bit 0 of the
/// room entry's halfword `+0xa`, or 0 when the lobby is not up.
pub fn lobby_man_is_room_flagged(c: &mut Cpu, self_: u32, index: u64) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let list = c.lw(self_.wrapping_add(LOBBY_ROOM_LIST));
    let entry = call_full(c, LOBBY_LIST_GET_AT, [list, index, 0, 0, 0, 0, 0, 0])?;
    let flags = c.lh((entry as u32).wrapping_add(ROOM_FLAGS));
    Ok(flags & 1)
}

/// `int LobbyMan_getNumUsers(LobbyMan* self)` (0x25f1b0): the visible user count of the
/// user list, or 0 when the lobby is not up.
pub fn lobby_man_get_room_user_count(c: &mut Cpu, self_: u32) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let list = c.lw(self_.wrapping_add(LOBBY_USER_LIST));
    call_full(c, LOBBY_LIST_VISIBLE_COUNT, [list, 0, 0, 0, 0, 0, 0, 0])
}

/// `char* LobbyMan_getUserName(LobbyMan* self, int idx, int* outFlag)` (0x25f1e0): the
/// entry name at `+8` (or the empty string when missing); `outFlag` receives the bit-21
/// "in use" flag of the entry word `+4`.
pub fn lobby_man_get_room_user_name(c: &mut Cpu, self_: u32, index: u64, out_flag: u64) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let list = c.lw(self_.wrapping_add(LOBBY_USER_LIST));
    let entry = call_full(c, LOBBY_LIST_GET_AT, [list, index, out_flag, 0, 0, 0, 0, 0])?;
    if entry == 0 {
        return Ok(sx(NO_SUCH_USER_NAME));
    }
    if out_flag == 0 {
        return Ok(sx((entry as u32).wrapping_add(ENTRY_NAME)));
    }
    let word = c.lw((entry as u32).wrapping_add(USER_FLAG_WORD));
    let flag = (((word as u32 as i32) >> 21) as u32) & 1;
    c.sw(out_flag as u32, flag as u64);
    Ok(sx((entry as u32).wrapping_add(ENTRY_NAME)))
}

/// `int LobbyMan_getUserFlag(LobbyMan* self, int userIndex)` (0x25f248): bit 21 of the
/// user entry's word `+4`, or 0 when the lobby is not up or the entry is missing.
pub fn lobby_man_is_room_user_flagged(c: &mut Cpu, self_: u32, index: u64) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let list = c.lw(self_.wrapping_add(LOBBY_USER_LIST));
    let entry = call_full(c, LOBBY_LIST_GET_AT, [list, index, 0, 0, 0, 0, 0, 0])?;
    if entry == 0 {
        return Ok(0);
    }
    let word = c.lw((entry as u32).wrapping_add(USER_FLAG_WORD));
    let flag = (((word as u32 as i32) >> 21) as u32) & 1;
    Ok(sx(flag))
}

/// `bool LobbyMan_isInRoom(LobbyMan* self)` (0x25f430): the lobby's `'room'` text is a
/// non-empty string and the lobby is up.
pub fn lobby_man_is_in_room(c: &mut Cpu, self_: u32) -> R<u64> {
    if c.lw(self_) == 0 {
        return Ok(0);
    }
    let api = c.lw(self_.wrapping_add(LOBBY_LOBBY_API));
    let text = call_full(
        c,
        LOBBY_API_GET_TEXT,
        [api, TAG_ROOM as u64, 0, 0, 0, 0, 0, 0],
    )?;
    if text == 0 {
        return Ok(0);
    }
    let first = c.lb(text as u32);
    Ok((first != 0) as u64)
}

/// `void LobbyMan_clearChallenge(LobbyMan* self)` (0x25f858): send an empty `'chal'` record
/// with no callback, then set the state to ready (1).
pub fn lobby_man_reset_chal_state(c: &mut Cpu, self_: u32) -> R<u64> {
    let api = c.lw(self_.wrapping_add(LOBBY_LOBBY_API));
    let ret = call_full(
        c,
        LOBBY_API_SEND,
        [api, TAG_CHAL as u64, sx(STR_EMPTY_I), 0, 0, 0, 0, 0],
    )?;
    c.sw(self_, LOBBY_STATE_READY as u64);
    Ok(ret)
}

/// `void LobbyMan_lockChallenge(LobbyMan* self, const char* recipient, int matchType)`
/// (0x25fb58): store the match type and send the lock-challenge message (state 0x17)
/// when the lobby is up.
pub fn lobby_man_accept_challenge(
    c: &mut Cpu,
    self_: u64,
    recipient: u64,
    match_type: u32,
) -> R<u64> {
    if c.lw(self_ as u32) == 0 {
        return Ok(0);
    }
    c.sw(
        (self_ as u32).wrapping_add(LOBBY_MATCH_TYPE),
        match_type as u64,
    );
    call_full(
        c,
        LOBBY_MAN_SEND_LOCK_CHAL,
        [
            self_,
            recipient,
            STATE_CHALLENGE_LOCKED as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void LobbyMan_sendLockChallenge(LobbyMan* self, const char* playerName, int newState)`
/// (0x25fc70): send the `str_lockChal_b` private message, store the new state, post a
/// type-272 event on the event list, set the timeout (20.0f) and the challenge countdown
/// (21.0f).
pub fn lobby_man_send_lock_chal(
    c: &mut Cpu,
    self_: u64,
    player_name: u64,
    new_state: u32,
) -> R<u64> {
    call_full(
        c,
        LOBBY_MAN_SEND_PRIVATE_MESSAGE,
        [self_, player_name, STR_LOCK_CHAL as u64, 0, 0, 0, 0, 0],
    )?;
    c.sw(self_ as u32, new_state as u64);
    let event_alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [8, STR_NET_EVENT as u64, ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    let event = event_alloc as u32;
    let head = c.lw((self_ as u32).wrapping_add(LOBBY_EVENT_HEAD));
    c.sw(event, EVENT_TYPE_LOCK_CHAL as u64);
    c.sw(event.wrapping_add(4), VT_ONLINE_EVENT as u64);
    let node_alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [0xc, STR_STL_BLOCK as u64, ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    let node = node_alloc as u32;
    if node.wrapping_add(8) != 0 {
        c.sw(node.wrapping_add(8), event as u64);
    }
    c.f[0] = 0x41a0_0000; // 20.0f
    c.sw(node, head);
    c.f[1] = 0x41a8_0000; // 21.0f
    let prev = c.lw((head as u32).wrapping_add(4));
    c.sw(node.wrapping_add(4), prev);
    let prev_reload = c.lw((head as u32).wrapping_add(4));
    c.sw(prev_reload as u32, node as u64);
    c.sw((head as u32).wrapping_add(4), node as u64);
    c.swc1(0, (self_ as u32).wrapping_add(LOBBY_TIMEOUT));
    let countdown = gp(c, GP_CHALLENGE_COUNTDOWN);
    c.swc1(1, countdown);
    Ok(head)
}

/// `void LobbyMan_resetNewAccount(LobbyMan* self)` (0x260f10): reset the five account
/// strings and the born/gender/spam/legal fields of `mNewAccount`.
pub fn lobby_man_reset_account_info(c: &mut Cpu, self_: u32) -> R<u64> {
    for off in [
        ACCOUNT_NAME,
        ACCOUNT_PASSWORD,
        ACCOUNT_CONFIRM,
        ACCOUNT_MAIL,
        ACCOUNT_PARENT_MAIL,
    ] {
        let addr = sx(self_.wrapping_add(off));
        call_full(c, CBXSTRING_RESET, [addr, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(self_.wrapping_add(ACCOUNT_BORN_DAY), 1);
    c.sw(self_.wrapping_add(ACCOUNT_BORN_YEAR), 0x7c1);
    c.sw(self_.wrapping_add(ACCOUNT_LEGAL), 0);
    c.sw(self_.wrapping_add(ACCOUNT_SPAM0), 1);
    c.sw(self_.wrapping_add(ACCOUNT_SPAM1), 1);
    c.sw(self_.wrapping_add(ACCOUNT_BORN_MONTH), 1);
    c.sw(self_.wrapping_add(ACCOUNT_GENDER), 0);
    Ok(1)
}

// --- BuddyMan lifecycle. -----------------------------------------------------------------------

/// `void BuddyMan_createInstance(void)` (0x260f80): allocate the 0xf0-byte singleton, set
/// its constructor defaults and store it in `BuddyMan_mBuddyMan`. Leaves the allocation
/// pointer (whole 64-bit `v0`) as the result.
pub fn buddy_man_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [0xf0, 0x0048_0e48, ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    let obj = alloc as u32;
    let empty_at = gp(c, GP_EMPTY_STRING);
    let empty = c.lw(empty_at);
    c.sw(obj.wrapping_add(BUDDY_PORT), 0xffff_ffff);
    c.sw(obj.wrapping_add(BUDDY_MSG_TIMEOUT), 0x15180);
    c.sw(obj.wrapping_add(BUDDY_RESOURCE), empty);
    let buddy_at = gp(c, GP_BUDDY_MAN);
    c.sw(buddy_at, alloc);
    for off in [
        BUDDY_MESSAGES_START,
        BUDDY_MESSAGES_FINISH,
        BUDDY_MESSAGES_END,
        BUDDY_CHALLENGERS_START,
        BUDDY_CHALLENGERS_FINISH,
        BUDDY_CHALLENGERS_END,
        BUDDY_API,
        BUDDY_ROSTER,
        BUDDY_ERROR,
        BUDDY_STATE,
        BUDDY_DISCONNECTED,
        BUDDY_LOGGED_IN,
        BUDDY_UNK_E4,
        BUDDY_ROSTER_DONE,
    ] {
        c.sw(obj.wrapping_add(off), 0);
    }
    Ok(alloc)
}

/// `void BuddyMan_destroyInstance(void)` (0x261008): clear the connect settings, delete
/// the messages, disconnect, destroy the singleton through `BuddyMan__BuddyMan(.., 3)`
/// and clear `BuddyMan_mBuddyMan`.
pub fn buddy_man_destroy(c: &mut Cpu) -> R<()> {
    let at = gp(c, GP_BUDDY_MAN);
    if c.lw(at) == 0 {
        return Ok(());
    }
    let mgr = c.lw(at);
    call_full(c, BUDDY_MAN_CLEAR_LOGIN, [mgr, 0, 0, 0, 0, 0, 0, 0])?;
    let at = gp(c, GP_BUDDY_MAN);
    let mgr = c.lw(at);
    call_full(c, BUDDY_MAN_CLEAR_MESSAGES, [mgr, 0, 0, 0, 0, 0, 0, 0])?;
    let at = gp(c, GP_BUDDY_MAN);
    let mgr = c.lw(at);
    call_full(c, BUDDY_MAN_DISCONNECT, [mgr, 0, 0, 0, 0, 0, 0, 0])?;
    let at = gp(c, GP_BUDDY_MAN);
    let mgr = c.lw(at);
    if mgr != 0 {
        call_full(c, BUDDY_MAN_DTOR, [mgr, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let at = gp(c, GP_BUDDY_MAN);
    c.sw(at, 0);
    Ok(())
}

/// `void BuddyMan_deleteMessages(BuddyMan* self)` (0x261070): pop every message pointer
/// from the tail of `mMessages`, shrink the finish pointer and call the message's
/// destructor slot (`item+0xc` vtable, slot at `+8`/`+0xc`) with `(this + delta, 3)`.
pub fn buddy_man_clear_messages(c: &mut Cpu) -> R<u64> {
    let sp = c.g[SP][0];
    let (caller, self64, mut at_body, mut end, mut item) = match c.pc {
        CLEAR_ENTRY => {
            let caller = ClearCaller {
                sp,
                ra: c.g[RA][0],
                s0: c.g[S0],
            };
            let self64 = c.g[A0][0];
            c.g[S0][0] = self64;
            (caller, self64, false, 0u32, 0u64)
        }
        pc @ (CLEAR_RESUME | CLEAR_RESUME_ALT) => {
            let caller = resumed_clear(c, pc, sp);
            let self64 = c.g[S0][0];
            let end = c.g[V0][0] as u32;
            let item = c.g[A2][0];
            (caller, self64, true, end, item)
        }
        CLEAR_HEAD => {
            let caller = resumed_clear(c, CLEAR_HEAD, sp);
            let self64 = c.g[S0][0];
            (caller, self64, false, 0u32, 0u64)
        }
        pc => {
            c.jump_out(pc, CLEAR_ENTRY, CLEAR_END);
            return Ok(0);
        }
    };
    let self_lo = self64 as u32;
    let result: u64;
    loop {
        if !at_body {
            let begin = c.lw(self_lo.wrapping_add(BUDDY_MESSAGES_START));
            let finish = c.lw(self_lo.wrapping_add(BUDDY_MESSAGES_FINISH));
            if begin == finish {
                result = finish;
                break;
            }
            let popped = c.lw((finish as u32).wrapping_sub(4));
            c.g[V1][0] = begin;
            c.g[V0][0] = finish;
            c.g[A2][0] = popped;
            c.g[S0][0] = self64;
            if back_edge_unwinds(c, CLEAR_RESUME) {
                c.state::<PendingClears>().0.push(caller);
                return Err(Unwound);
            }
            end = finish as u32;
            item = popped;
        }
        at_body = false;
        let new_end = end.wrapping_sub(4);
        let none = item == 0;
        c.sw(self_lo.wrapping_add(BUDDY_MESSAGES_FINISH), sx(new_end));
        if !none {
            let item_lo = item as u32;
            let vt = c.lw(item_lo.wrapping_add(0xc));
            let delta = c.lh((vt as u32).wrapping_add(8));
            let target = c.lw((vt as u32).wrapping_add(0xc));
            let this_addr = sx(item_lo.wrapping_add(delta as u32));
            let destroyed = call_full(c, target as u32, [this_addr, 3, item, 0, 0, 0, 0, 0]);
            if destroyed.is_err() {
                // A thread switch inside the destructor may come back at the loop head.
                c.state::<PendingClears>().0.push(caller);
                return Err(Unwound);
            }
        }
    }
    c.g[S0] = caller.s0;
    c.g[RA][0] = caller.ra;
    Ok(result)
}

/// What `BuddyMan_ClearMessages` gives back to its caller: the return address and the whole
/// `s0` it uses for the list owner, kept in Rust while an event runs at the loop head (the
/// original kept them in a `0x20` frame).
#[derive(Clone, Copy)]
struct ClearCaller {
    sp: u64,
    ra: u64,
    s0: [u64; 2],
}

/// The clears waiting at their loop head, by stack pointer.
#[derive(Default)]
struct PendingClears(Vec<ClearCaller>);

/// The caller of the clear that resumes at `pc` with this `sp`.
fn resumed_clear(c: &mut Cpu, pc: u32, sp: u64) -> ClearCaller {
    let pending = &mut c.state::<PendingClears>().0;
    match pending.iter().rposition(|p| p.sp == sp) {
        Some(i) => pending.remove(i),
        None => panic!("BuddyMan_ClearMessages resumed at {pc:#x} with no clear waiting"),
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

fn a_lobby_man_query_own_stats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_query_own_stats(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_peek_room(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_peek_room(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_create_room(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_create_room(c, arg64(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_man_request_news(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_request_news(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_start_quick_play(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_start_quick_play(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_rank_list_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_rank_list_entry(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_man_chal_request_host(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_chal_request_host(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_chal_request_join(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_chal_request_join(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_send_private_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_send_private_message(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_move_to_room_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_move_to_room_index(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_kick_reason(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_man_get_kick_reason(c, arg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_lobby_man_ping_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_ping_user(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_quick_play_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_quick_play_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_room_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_room_count(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_room_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_room_name(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_is_room_flagged(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_is_room_flagged(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_room_user_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_room_user_count(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_get_room_user_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_get_room_user_name(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_is_room_user_flagged(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_is_room_user_flagged(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_is_in_room(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_is_in_room(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_reset_chal_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_reset_chal_state(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_accept_challenge(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_accept_challenge(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_send_lock_chal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_send_lock_chal(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_reset_account_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_reset_account_info(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_buddy_man_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_create(c);
    done_u64(c, ra, r);
}

fn a_buddy_man_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if buddy_man_destroy(c).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_man_clear_messages(c: &mut Cpu) {
    match c.pc {
        CLEAR_ENTRY | CLEAR_RESUME | CLEAR_RESUME_ALT | CLEAR_HEAD => {
            // The clear puts the caller's `ra` back.
            if let Ok(v) = buddy_man_clear_messages(c) {
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        }
        pc => c.jump_out(pc, CLEAR_ENTRY, CLEAR_END),
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_cfe0,
        a_lobby_man_query_own_stats,
        "LobbyMan_QueryOwnStats",
    ),
    (0x0025_d770, a_lobby_man_peek_room, "LobbyMan_PeekRoom"),
    (
        0x0025_d800,
        a_lobby_man_move_to_room_index,
        "LobbyMan_MoveToRoomIndex",
    ),
    (
        0x0025_da90,
        a_lobby_man_get_kick_reason,
        "LobbyMan_GetKickReason",
    ),
    (0x0025_dac0, a_lobby_man_create_room, "LobbyMan_CreateRoom"),
    (0x0025_dd08, a_lobby_man_ping_user, "LobbyMan_PingUser"),
    (
        0x0025_e0c8,
        a_lobby_man_request_news,
        "LobbyMan_RequestNews",
    ),
    (
        0x0025_ee20,
        a_lobby_man_start_quick_play,
        "LobbyMan_StartQuickPlay",
    ),
    (
        0x0025_f030,
        a_lobby_man_on_quick_play_reply,
        "LobbyMan_OnQuickPlayReply",
    ),
    (
        0x0025_f120,
        a_lobby_man_get_room_count,
        "LobbyMan_GetRoomCount",
    ),
    (
        0x0025_f150,
        a_lobby_man_get_room_name,
        "LobbyMan_GetRoomName",
    ),
    (
        0x0025_f180,
        a_lobby_man_is_room_flagged,
        "LobbyMan_IsRoomFlagged",
    ),
    (
        0x0025_f1b0,
        a_lobby_man_get_room_user_count,
        "LobbyMan_GetRoomUserCount",
    ),
    (
        0x0025_f1e0,
        a_lobby_man_get_room_user_name,
        "LobbyMan_GetRoomUserName",
    ),
    (
        0x0025_f248,
        a_lobby_man_is_room_user_flagged,
        "LobbyMan_IsRoomUserFlagged",
    ),
    (
        0x0025_f388,
        a_lobby_man_get_rank_list_entry,
        "LobbyMan_GetRankListEntry",
    ),
    (0x0025_f430, a_lobby_man_is_in_room, "LobbyMan_IsInRoom"),
    (
        0x0025_f858,
        a_lobby_man_reset_chal_state,
        "LobbyMan_ResetChalState",
    ),
    (
        0x0025_fa48,
        a_lobby_man_chal_request_host,
        "LobbyMan_ChalRequestHost",
    ),
    (
        0x0025_fad0,
        a_lobby_man_chal_request_join,
        "LobbyMan_ChalRequestJoin",
    ),
    (
        0x0025_fb58,
        a_lobby_man_accept_challenge,
        "LobbyMan_AcceptChallenge",
    ),
    (
        LOBBY_MAN_SEND_PRIVATE_MESSAGE,
        a_lobby_man_send_private_message,
        "LobbyMan_SendPrivateMessage",
    ),
    (
        0x0025_fc70,
        a_lobby_man_send_lock_chal,
        "LobbyMan_SendLockChal",
    ),
    (
        0x0026_0f10,
        a_lobby_man_reset_account_info,
        "LobbyMan_ResetAccountInfo",
    ),
    (0x0026_0f80, a_buddy_man_create, "BuddyMan_Create"),
    (0x0026_1008, a_buddy_man_destroy, "BuddyMan_Destroy"),
    (
        0x0026_1070,
        a_buddy_man_clear_messages,
        "BuddyMan_ClearMessages",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_2`).
    const GATE: u32 = DATA + 0x2a10;
    const MAGIC: u32 = 0x5e21_0032;

    // Fixture script/answer words: DATA + 0x10000 .. 0x10200.
    const CFG: u32 = DATA + 0x10000;
    const CFG_GETAT: u32 = 0x00;
    const CFG_VISIBLE: u32 = 0x08;
    const CFG_LOOKUP: u32 = 0x10;
    const CFG_PING: u32 = 0x18;
    const CFG_GETTEXT: u32 = 0x20;
    const CFG_SEND: u32 = 0x28;
    const CFG_JOIN_RET: u32 = 0x30;
    const CFG_GETNAME_RET: u32 = 0x38;
    const CFG_LOCK_RET: u32 = 0x40;
    const CFG_PRIV_RET: u32 = 0x48;
    const CFG_RESET_RET: u32 = 0x50;
    const CFG_ALLOC_CNT: u32 = 0x58;
    const CFG_ALLOC_ANS: u32 = 0x60; // 4 * u64
    const CFG_ALLOC_MUTATE_ADDR: u32 = 0x80;
    const CFG_ALLOC_MUTATE_VAL: u32 = 0x84;
    const CFG_LOOKUP_MUTATE: u32 = 0x88;
    const CFG_LOOKUP_MUTATE_ADDR: u32 = 0x8c;
    const CFG_LOOKUP_MUTATE_VAL: u32 = 0x90;
    const CFG_PRIV_MUTATE: u32 = 0x94;
    const CFG_PRIV_MUTATE_ADDR: u32 = 0x98;
    const CFG_PRIV_MUTATE_VAL: u32 = 0x9c;
    const CFG_DESTROY_CNT: u32 = 0xa0;
    const CFG_DESTROY_RET: u32 = 0xa8; // 8 * u64
    const CFG_DESTROY_NEWMGR: u32 = 0xe8; // 8 * u32

    // Call journals (t lanes the oracle does not compare): DATA + 0x11000 .. 0x11100.
    const JOURNAL: u32 = DATA + 0x11000;
    const J_PING_T0: u32 = JOURNAL + 0x00;
    const J_PING_T1: u32 = JOURNAL + 0x08;
    const J_SEND_T0: u32 = JOURNAL + 0x10;

    const RESULT: u32 = DATA + 0x12000;

    // Fixture objects: DATA + 0x20000 .. 0x25000.
    const SELF: u32 = DATA + 0x20000;
    const MSG: u32 = DATA + 0x20400;
    const STRBUF: u32 = DATA + 0x20500;
    const ENTRY: u32 = DATA + 0x21000;
    const OUTFLAG: u32 = DATA + 0x21080;
    const HEAP: u32 = DATA + 0x22000;
    const LIST: u32 = DATA + 0x24000;

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn clear_args(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(seed.wrapping_mul(8)));
        clear_args(c);
        for i in 0..(0x200u32 / 4) {
            c.bus.write32(CFG.wrapping_add(4 * i), 0);
        }
        for i in 0..(0x100u32 / 8) {
            c.bus.write64(JOURNAL.wrapping_add(8 * i), 0);
        }
        c.bus.write64(RESULT, 0);
        r
    }

    fn clobber(c: &mut Cpu, v: u64) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! answer_fake {
        ($name:ident, $shard:ident, $gen:ident, $off:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let v = c.bus.read64(CFG.wrapping_add($off));
                clobber(c, v);
            }
        };
    }

    answer_fake!(fake_get_at, s14, f_003ee560__generated, CFG_GETAT);
    answer_fake!(fake_visible, s14, f_003ee558__generated, CFG_VISIBLE);
    answer_fake!(fake_get_text, s14, f_003e8a70__generated, CFG_GETTEXT);
    answer_fake!(fake_move_to_room, s06, f_0025d860__generated, CFG_JOIN_RET);
    answer_fake!(
        fake_get_room_name,
        s06,
        f_0025f150__generated,
        CFG_GETNAME_RET
    );
    answer_fake!(fake_lock_chal, s06, f_0025fc70__generated, CFG_LOCK_RET);
    answer_fake!(fake_reset_string, s10, f_003180b8__generated, CFG_RESET_RET);

    fn fake_lookup(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lookup),
                ssx3_ee::s06::f_0025a730__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_LOOKUP);
        if c.bus.read32(CFG + CFG_LOOKUP_MUTATE) != 0 {
            let addr = c.bus.read32(CFG + CFG_LOOKUP_MUTATE_ADDR);
            let val = c.bus.read32(CFG + CFG_LOOKUP_MUTATE_VAL);
            c.sw(addr, val as u64);
        }
        clobber(c, v);
    }

    fn fake_ping(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_ping), ssx3_ee::s14::f_003e8dc0__generated);
        }
        let t0 = c.g[T0][0];
        let t1 = c.g[T1][0];
        c.sd(JOURNAL + J_PING_T0, t0);
        c.sd(JOURNAL + J_PING_T1, t1);
        let v = c.bus.read64(CFG + CFG_PING);
        clobber(c, v);
    }

    fn fake_send(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_send), ssx3_ee::s14::f_003e8b10__generated);
        }
        let t0 = c.g[T0][0];
        c.sd(JOURNAL + J_SEND_T0, t0);
        let v = c.bus.read64(CFG + CFG_SEND);
        clobber(c, v);
    }

    fn fake_priv(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_priv), ssx3_ee::s06::f_0025fb80__generated);
        }
        let v = c.bus.read64(CFG + CFG_PRIV_RET);
        if c.bus.read32(CFG + CFG_PRIV_MUTATE) != 0 {
            let addr = c.bus.read32(CFG + CFG_PRIV_MUTATE_ADDR);
            let val = c.bus.read32(CFG + CFG_PRIV_MUTATE_VAL);
            c.sw(addr, val as u64);
        }
        clobber(c, v);
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
        c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
        let v = c.bus.read64(CFG + CFG_ALLOC_ANS + 8 * (n % 4));
        let addr = c.bus.read32(CFG + CFG_ALLOC_MUTATE_ADDR);
        if addr != 0 {
            let val = c.bus.read32(CFG + CFG_ALLOC_MUTATE_VAL);
            c.sw(addr, val as u64);
        }
        clobber(c, v);
    }

    fn destroy_step(c: &mut Cpu) -> u64 {
        let n = c.bus.read32(CFG + CFG_DESTROY_CNT);
        c.bus.write32(CFG + CFG_DESTROY_CNT, n.wrapping_add(1));
        let idx = n % 8;
        let v = c.bus.read64(CFG + CFG_DESTROY_RET + 8 * idx);
        let newmgr = c.bus.read32(CFG + CFG_DESTROY_NEWMGR + 4 * idx);
        if newmgr != 0xffff_ffff {
            let at = gp(c, GP_BUDDY_MAN);
            c.sw(at, newmgr as u64);
        }
        v
    }

    fn fake_clear_login(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clear_login),
                ssx3_ee::s06::f_00261058__generated,
            );
        }
        let v = destroy_step(c);
        clobber(c, v);
    }

    fn fake_clear_messages(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clear_messages),
                ssx3_ee::s06::f_00261070__generated,
            );
        }
        let v = destroy_step(c);
        clobber(c, v);
    }

    fn fake_disconnect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_disconnect),
                ssx3_ee::s06::f_00261408__generated,
            );
        }
        let v = destroy_step(c);
        clobber(c, v);
    }

    fn fake_buddy_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_buddy_dtor),
                ssx3_ee::s07::f_002689b8__generated,
            );
        }
        let v = destroy_step(c);
        clobber(c, v);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE560),
                fake_get_at,
                prev_cell(fake_get_at),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE558),
                fake_visible,
                prev_cell(fake_visible),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8A70),
                fake_get_text,
                prev_cell(fake_get_text),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8B10),
                fake_send,
                prev_cell(fake_send),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8DC0),
                fake_ping,
                prev_cell(fake_ping),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003180B8),
                fake_reset_string,
                prev_cell(fake_reset_string),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025A730),
                fake_lookup,
                prev_cell(fake_lookup),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025D860),
                fake_move_to_room,
                prev_cell(fake_move_to_room),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025F150),
                fake_get_room_name,
                prev_cell(fake_get_room_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025FB80),
                fake_priv,
                prev_cell(fake_priv),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025FC70),
                fake_lock_chal,
                prev_cell(fake_lock_chal),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00261058),
                fake_clear_login,
                prev_cell(fake_clear_login),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00261070),
                fake_clear_messages,
                prev_cell(fake_clear_messages),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00261408),
                fake_disconnect,
                prev_cell(fake_disconnect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002689B8),
                fake_buddy_dtor,
                prev_cell(fake_buddy_dtor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:expr, $newf:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    v0_pair!(
        old_move_to_room_index,
        new_move_to_room_index,
        ssx3_ee::s06::f_0025d800__generated,
        a_lobby_man_move_to_room_index
    );
    v0_pair!(
        old_get_kick_reason,
        new_get_kick_reason,
        ssx3_ee::s06::f_0025da90__generated,
        a_lobby_man_get_kick_reason
    );
    v0_pair!(
        old_ping_user,
        new_ping_user,
        ssx3_ee::s06::f_0025dd08__generated,
        a_lobby_man_ping_user
    );
    v0_pair!(
        old_on_quick_play_reply,
        new_on_quick_play_reply,
        ssx3_ee::s06::f_0025f030__generated,
        a_lobby_man_on_quick_play_reply
    );
    v0_pair!(
        old_get_room_count,
        new_get_room_count,
        ssx3_ee::s06::f_0025f120__generated,
        a_lobby_man_get_room_count
    );
    v0_pair!(
        old_get_room_name,
        new_get_room_name,
        ssx3_ee::s06::f_0025f150__generated,
        a_lobby_man_get_room_name
    );
    v0_pair!(
        old_is_room_flagged,
        new_is_room_flagged,
        ssx3_ee::s06::f_0025f180__generated,
        a_lobby_man_is_room_flagged
    );
    v0_pair!(
        old_get_room_user_count,
        new_get_room_user_count,
        ssx3_ee::s06::f_0025f1b0__generated,
        a_lobby_man_get_room_user_count
    );
    v0_pair!(
        old_get_room_user_name,
        new_get_room_user_name,
        ssx3_ee::s06::f_0025f1e0__generated,
        a_lobby_man_get_room_user_name
    );
    v0_pair!(
        old_is_room_user_flagged,
        new_is_room_user_flagged,
        ssx3_ee::s06::f_0025f248__generated,
        a_lobby_man_is_room_user_flagged
    );
    v0_pair!(
        old_is_in_room,
        new_is_in_room,
        ssx3_ee::s06::f_0025f430__generated,
        a_lobby_man_is_in_room
    );
    v0_pair!(
        old_reset_chal_state,
        new_reset_chal_state,
        ssx3_ee::s06::f_0025f858__generated,
        a_lobby_man_reset_chal_state
    );
    v0_pair!(
        old_accept_challenge,
        new_accept_challenge,
        ssx3_ee::s06::f_0025fb58__generated,
        a_lobby_man_accept_challenge
    );
    v0_pair!(
        old_send_lock_chal,
        new_send_lock_chal,
        ssx3_ee::s06::f_0025fc70__generated,
        a_lobby_man_send_lock_chal
    );
    v0_pair!(
        old_reset_account_info,
        new_reset_account_info,
        ssx3_ee::s06::f_00260f10__generated,
        a_lobby_man_reset_account_info
    );
    v0_pair!(
        old_buddy_man_create,
        new_buddy_man_create,
        ssx3_ee::s06::f_00260f80__generated,
        a_buddy_man_create
    );
    v0_pair!(
        old_buddy_man_destroy,
        new_buddy_man_destroy,
        ssx3_ee::s06::f_00261008__generated,
        a_buddy_man_destroy
    );
    v0_pair!(
        old_buddy_man_clear_messages,
        new_buddy_man_clear_messages,
        ssx3_ee::s06::f_00261070__generated,
        a_buddy_man_clear_messages
    );

    // --- LobbyMan_MoveToRoomIndex (0x25d800). --------------------------------------------------
    // Branches: index == -1 (full 64-bit compare: -1, 0, 1, -2, noncanonical high -1, all-high)
    // and != -1 (lookup + forward); password forwarded whole to both callees; self pointer high
    // word forwarded; GetRoomName answer whole 64-bit; MoveToRoom answer whole 64-bit.

    #[test]
    fn lobby_man_move_to_room_index_boundary() {
        fakes::boundary(
            old_move_to_room_index,
            new_move_to_room_index,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_d800);
                let self64 = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                c.g[A0][0] = self64;
                let idx = match seed % 8 {
                    0 => u64::MAX,
                    1 => 0,
                    2 => 1,
                    3 => 0xffff_ffff_ffff_fffe,
                    4 => 0x0000_0001_ffff_ffff,
                    5 => 0xffff_ffff_0000_0000,
                    6 => 0x1234_5678_9abc_def0,
                    _ => rand64(&mut r),
                };
                c.g[A1][0] = idx;
                let pwd = match (seed / 2) % 5 {
                    0 => 0,
                    1 => sx(STRBUF),
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xdead_beef_0000_0000 | (STRBUF as u64 + 0x10),
                    _ => rand64(&mut r),
                };
                c.g[A2][0] = pwd;
                let getname = match seed % 6 {
                    0 => 0,
                    1 => sx(STRBUF),
                    2 => 0xffff_ffff_0000_0400,
                    3 => u64::MAX,
                    4 => 0x1000_0000_0000_0000,
                    _ => rand64(&mut r),
                };
                c.bus.write64(CFG + CFG_GETNAME_RET, getname);
                let join = match (seed / 3) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0xdead_beef_1234_5678,
                    _ => rand64(&mut r),
                };
                c.bus.write64(CFG + CFG_JOIN_RET, join);
                arm(c);
            },
        );
    }

    // --- LobbyMan_GetKickReason (0x25da90). ----------------------------------------------------
    // Leaf, no guest calls (`boundary_mapped`). Branches: mpLobbyApi zero/nonzero; room-name
    // pointer zero/nonzero; first byte zero/nonzero (including negative bytes).

    #[test]
    fn lobby_man_get_kick_reason_boundary() {
        fakes::boundary_mapped(
            old_get_kick_reason,
            new_get_kick_reason,
            32,
            &|c, seed| {
                base(c, seed, 0x0025_da90);
                c.g[A0][0] = sx(SELF);
                let api = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => seed.wrapping_mul(0x1021).wrapping_add(7),
                };
                c.bus.write32(SELF + LOBBY_LOBBY_API, api);
                let reason = match seed % 4 {
                    0 => 0,
                    1 => STRBUF,
                    2 => STRBUF + 1,
                    _ => STRBUF + 8,
                };
                c.bus.write32(SELF + LOBBY_ROOM_NAME, reason);
                if reason != 0 {
                    let ch = match seed % 7 {
                        0 => 0u8,
                        1 => b'R',
                        2 => 1,
                        3 => 0x20,
                        4 => 0x7f,
                        5 => 0x80,
                        _ => 0xff,
                    };
                    c.bus.write8(reason, ch);
                }
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LobbyMan_PingUser (0x25dd08). ---------------------------------------------------------
    // Branches: state zero (no calls, 0); state nonzero -> lookup(self, key, def) whole 64-bit
    // lanes + optional mutation of mpLobbyApi re-read -> ping(mpLobbyApi, key, addr, 5000,
    // callback, self) with t0/t1 journaled in RAM. Whole 64-bit answers and noncanonical lanes.

    #[test]
    fn lobby_man_ping_user_boundary() {
        fakes::boundary(old_ping_user, new_ping_user, 48, &|c, seed| {
            let mut r = base(c, seed, 0x0025_dd08);
            let self64 = if seed % 4 == 0 {
                0x1234_5678_0000_0000u64 | SELF as u64
            } else {
                sx(SELF)
            };
            c.g[A0][0] = self64;
            let key = match seed % 6 {
                0 => 0,
                1 => sx(STRBUF),
                2 => 0xdead_beef_0000_0000 | STRBUF as u64,
                3 => u64::MAX,
                4 => rand64(&mut r),
                _ => sx(STRBUF + 3),
            };
            c.g[A1][0] = key;
            let def = match (seed / 2) % 5 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x0000_0001_dead_beef,
                _ => rand64(&mut r),
            };
            c.g[A2][0] = def;
            let state = if seed % 4 == 0 {
                0u32
            } else {
                match seed % 5 {
                    0 | 1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                }
            };
            c.bus.write32(SELF, state);
            let api = match seed % 4 {
                0 => DATA + 0x21000,
                1 => 0x8000_0000,
                2 => 0x004a_1234,
                _ => r.next_u32(),
            };
            c.bus.write32(SELF + LOBBY_LOBBY_API, api);
            let lookup = match seed % 7 {
                0 => 0,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0000,
                3 => 0xdead_beef_0000_0000 | 0x1000_0000u64,
                4 => sx(STRBUF),
                _ => rand64(&mut r),
            };
            c.bus.write64(CFG + CFG_LOOKUP, lookup);
            let ping = match (seed / 3) % 6 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x1234_5678_9abc_def0,
                4 => 0x1000_0000_0000_0000,
                _ => rand64(&mut r),
            };
            c.bus.write64(CFG + CFG_PING, ping);
            if seed % 5 == 0 {
                c.bus.write32(CFG + CFG_LOOKUP_MUTATE, 1);
                c.bus
                    .write32(CFG + CFG_LOOKUP_MUTATE_ADDR, SELF + LOBBY_LOBBY_API);
                c.bus.write32(CFG + CFG_LOOKUP_MUTATE_VAL, 0x004a_2222);
            }
            arm(c);
        });
    }

    // --- LobbyMan_OnQuickPlayReply (0x25f030). ------------------------------------------------
    // Branches: status == 0 (full 64-bit zero) with state 0x12 (sets 0x14) and state != 0x12
    // (returns 0x12 unchanged); status != 0 (allocation path) with status reloaded after the
    // state store, empty/nonempty event list, allocator mutation of the list head re-read after
    // the first allocation, allocator answers with noncanonical high words, and the full 64-bit
    // status/head answer. The impossible `node + 8 == 0` (node 0xfffffff8) is not exercised
    // (it would write through an invalid node).

    #[test]
    fn lobby_man_on_quick_play_reply_boundary() {
        fakes::boundary(
            old_on_quick_play_reply,
            new_on_quick_play_reply,
            60,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_f030);
                fill(c, &mut r, SELF, 0x100);
                fill(c, &mut r, MSG, 4);
                fill(c, &mut r, HEAP, 0x300);
                fill(c, &mut r, LIST, 0x100);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
                let state = match seed % 5 {
                    0 => 0,
                    1 => 0x12,
                    2 => 0x14,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(SELF, state);
                let head = LIST + 0x100;
                let prev_node = LIST + 0x120;
                c.bus.write32(SELF + LOBBY_EVENT_HEAD, head);
                c.bus
                    .write32(head, if seed % 2 == 0 { head } else { LIST + 0x140 });
                c.bus
                    .write32(head + 4, if seed % 4 == 0 { head } else { prev_node });
                c.bus
                    .write32(prev_node, if seed % 2 == 0 { head } else { LIST + 0x140 });
                c.bus.write32(prev_node + 4, head);
                c.bus.write32(LIST + 0x140, head);
                c.bus.write32(LIST + 0x144, prev_node);
                let status = match seed % 3 {
                    0 => 0u32,
                    1 => [1u32, 0xffff_ffff, 0x8000_0000][((seed / 3) % 3) as usize],
                    _ => r.next_u32() | 1,
                };
                c.bus.write32(MSG + 8, status);
                let e_slot = HEAP + if seed % 2 == 0 { 0x100 } else { 0x140 };
                let n_slot = HEAP + if seed % 3 == 0 { 0x180 } else { 0x1c0 };
                let e64 = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64 | e_slot as u64
                } else {
                    sx(e_slot)
                };
                let n64 = if seed % 5 == 0 {
                    0x1234_5678_0000_0000u64 | n_slot as u64
                } else {
                    sx(n_slot)
                };
                c.bus.write64(CFG + CFG_ALLOC_ANS, e64);
                c.bus.write64(CFG + CFG_ALLOC_ANS + 8, n64);
                if seed % 7 == 0 {
                    let head2 = LIST + 0x180;
                    let prev2 = LIST + 0x1c0;
                    c.bus.write32(head2, LIST + 0x1e0);
                    c.bus.write32(head2 + 4, prev2);
                    c.bus.write32(prev2, head2);
                    c.bus.write32(prev2 + 4, head2);
                    c.bus.write32(LIST + 0x1e0, head2);
                    c.bus.write32(LIST + 0x1e4, prev2);
                    c.bus
                        .write32(CFG + CFG_ALLOC_MUTATE_ADDR, SELF + LOBBY_EVENT_HEAD);
                    c.bus.write32(CFG + CFG_ALLOC_MUTATE_VAL, head2);
                }
                arm(c);
            },
        );
    }

    // --- LobbyMan_GetRoomCount (0x25f120). -----------------------------------------------------
    // Branches: state zero (0, no call) and nonzero (list pointer forwarded sign-extended,
    // whole 64-bit answer).

    #[test]
    fn lobby_man_get_room_count_boundary() {
        fakes::boundary(old_get_room_count, new_get_room_count, 32, &|c, seed| {
            let mut r = base(c, seed, 0x0025_f120);
            c.g[A0][0] = sx(SELF);
            c.bus
                .write32(SELF, if seed % 4 == 0 { 0 } else { 1 + seed % 3 });
            let list = match seed % 4 {
                0 => DATA + 0x21000,
                1 => 0,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(SELF + LOBBY_ROOM_LIST, list);
            let ans = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x1234_5678_9abc_def0,
                4 => 0x0000_0001_0000_0000,
                _ => rand64(&mut r),
            };
            c.bus.write64(CFG + CFG_VISIBLE, ans);
            arm(c);
        });
    }

    // --- LobbyMan_GetRoomName (0x25f150). ------------------------------------------------------
    // Branches: state zero (0, no call) and nonzero (list pointer forwarded sign-extended, index
    // whole 64-bit; entry word whole 64-bit with the low-word +0x1c sign-extended).

    #[test]
    fn lobby_man_get_room_name_boundary() {
        fakes::boundary(old_get_room_name, new_get_room_name, 40, &|c, seed| {
            let mut r = base(c, seed, 0x0025_f150);
            c.g[A0][0] = sx(SELF);
            c.bus
                .write32(SELF, if seed % 5 == 0 { 0 } else { 1 + seed % 4 });
            let list = match seed % 4 {
                0 => DATA + 0x21000,
                1 => 0,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(SELF + LOBBY_ROOM_LIST, list);
            let idx = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x0000_0001_ffff_ffff,
                4 => 0x8000_0000,
                _ => rand64(&mut r),
            };
            c.g[A1][0] = idx;
            let ans = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                3 => 0x7fff_fff0,
                4 => 0x0000_0001_1234_5678,
                5 => u64::MAX,
                6 => 0xdead_beef_8000_0000,
                _ => rand64(&mut r),
            };
            c.bus.write64(CFG + CFG_GETAT, ans);
            arm(c);
        });
    }

    // --- LobbyMan_IsRoomFlagged (0x25f180). ----------------------------------------------------
    // Branches: state zero (0, no call) and nonzero (entry halfword +0xa bit 0 clear/set, sign
    // and other bits masked, entry answer with high garbage ignored).

    #[test]
    fn lobby_man_is_room_flagged_boundary() {
        fakes::boundary(old_is_room_flagged, new_is_room_flagged, 40, &|c, seed| {
            let mut r = base(c, seed, 0x0025_f180);
            c.g[A0][0] = sx(SELF);
            c.bus
                .write32(SELF, if seed % 5 == 0 { 0 } else { 1 + seed % 4 });
            let list = match seed % 3 {
                0 => DATA + 0x21000,
                1 => 0,
                _ => 0x8000_0000,
            };
            c.bus.write32(SELF + LOBBY_ROOM_LIST, list);
            let idx = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x0000_0001_0000_0002,
                _ => rand64(&mut r),
            };
            c.g[A1][0] = idx;
            let flags: u16 = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff,
                5 => 0x8000,
                _ => 0x8001,
            };
            let entry = ENTRY;
            c.bus.write8(entry + 0xa, flags as u8);
            c.bus.write8(entry + 0xb, (flags >> 8) as u8);
            let ans = match seed % 3 {
                0 => sx(entry),
                1 => 0xdead_beef_0000_0000u64 | entry as u64,
                _ => 0x1234_5678_0000_0000u64 | (entry + 0x20) as u64,
            };
            c.bus.write64(CFG + CFG_GETAT, ans);
            arm(c);
        });
    }

    // --- LobbyMan_GetRoomUserCount (0x25f1b0). ------------------------------------------------
    // Same branches as GetRoomCount with the user list at +0x60.

    #[test]
    fn lobby_man_get_room_user_count_boundary() {
        fakes::boundary(
            old_get_room_user_count,
            new_get_room_user_count,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_f1b0);
                c.g[A0][0] = sx(SELF);
                c.bus
                    .write32(SELF, if seed % 4 == 0 { 0 } else { 1 + seed % 3 });
                let list = match seed % 4 {
                    0 => DATA + 0x21000,
                    1 => 0,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(SELF + LOBBY_USER_LIST, list);
                let ans = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x1234_5678_9abc_def0,
                    4 => 0x0000_0001_0000_0000,
                    _ => rand64(&mut r),
                };
                c.bus.write64(CFG + CFG_VISIBLE, ans);
                arm(c);
            },
        );
    }

    // --- LobbyMan_GetRoomUserName (0x25f1e0). --------------------------------------------------
    // Branches: state zero (0, no call); entry answer zero full-64 (returns the empty string);
    // entry nonzero with outFlag zero (no store); entry nonzero with outFlag nonzero (stores
    // the bit-21 flag at the low 32 bits and returns entry+8); high-only zero entry answer;
    // high/noncanonical outFlag and index lanes; high bits of the entry answer ignored.

    #[test]
    fn lobby_man_get_room_user_name_boundary() {
        fakes::boundary(
            old_get_room_user_name,
            new_get_room_user_name,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_f1e0);
                c.g[A0][0] = sx(SELF);
                c.bus
                    .write32(SELF, if seed % 6 == 0 { 0 } else { 1 + seed % 4 });
                let list = match seed % 3 {
                    0 => DATA + 0x21000,
                    1 => 0,
                    _ => 0x8000_0000,
                };
                c.bus.write32(SELF + LOBBY_USER_LIST, list);
                let idx = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x0000_0001_ffff_ffff,
                    4 => 0x8000_0000,
                    _ => rand64(&mut r),
                };
                c.g[A1][0] = idx;
                let out_flag = match seed % 5 {
                    0 => 0u64,
                    1 => sx(OUTFLAG) as u64,
                    2 => 0xdead_beef_0000_0000u64 | OUTFLAG as u64,
                    3 => 0x0000_0001_0000_0000u64,
                    _ => 0xffff_ffff_0000_0000u64,
                };
                c.g[A2][0] = out_flag;
                let word: u32 = match (seed / 2) % 7 {
                    0 => 0,
                    1 => 1 << 21,
                    2 => 0xffff_ffff,
                    3 => 0x001f_ffff,
                    4 => 0x8000_0000,
                    5 => 0xffe0_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(ENTRY + USER_FLAG_WORD, word);
                c.bus.write32(ENTRY + ENTRY_NAME, 0x4142_4344);
                let ans = match seed % 7 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000u64,
                    2 => sx(ENTRY) as u64,
                    3 => 0xdead_beef_0000_0000u64 | ENTRY as u64,
                    4 => sx(ENTRY + 0x20) as u64,
                    5 => 0x1234_5678_0000_0000u64 | ENTRY as u64,
                    _ => {
                        let off = (r.next_u32() & 0x7) * 4;
                        (rand64(&mut r) & 0xffff_ffff_0000_0000) | (ENTRY.wrapping_add(off) as u64)
                    }
                };
                c.bus.write64(CFG + CFG_GETAT, ans);
                arm(c);
            },
        );
    }

    // --- LobbyMan_IsRoomUserFlagged (0x25f248). -----------------------------------------------
    // Branches: state zero (0, no call); missing entry (0); entry word +4 bit 21 clear/set with
    // sign/other bits masked; noncanonical index and entry answer high bits.

    #[test]
    fn lobby_man_is_room_user_flagged_boundary() {
        fakes::boundary(
            old_is_room_user_flagged,
            new_is_room_user_flagged,
            44,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_f248);
                c.g[A0][0] = sx(SELF);
                c.bus
                    .write32(SELF, if seed % 5 == 0 { 0 } else { 1 + seed % 4 });
                let list = match seed % 3 {
                    0 => DATA + 0x21000,
                    1 => 0,
                    _ => 0x8000_0000,
                };
                c.bus.write32(SELF + LOBBY_USER_LIST, list);
                let idx = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x0000_0001_0000_0002,
                    _ => rand64(&mut r),
                };
                c.g[A1][0] = idx;
                let word: u32 = match (seed / 2) % 7 {
                    0 => 0,
                    1 => 1 << 21,
                    2 => 0xffff_ffff,
                    3 => 0x001f_ffff,
                    4 => 0x8000_0000,
                    5 => 0xffe0_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(ENTRY + USER_FLAG_WORD, word);
                let ans = match seed % 4 {
                    0 => 0u64,
                    1 => sx(ENTRY) as u64,
                    2 => 0xdead_beef_0000_0000u64 | ENTRY as u64,
                    _ => 0x1234_5678_0000_0000u64 | (ENTRY + 0x20) as u64,
                };
                c.bus.write64(CFG + CFG_GETAT, ans);
                arm(c);
            },
        );
    }

    // --- LobbyMan_IsInRoom (0x25f430). --------------------------------------------------------
    // Branches: state zero (0, no call); text pointer zero (0); non-empty test on the first byte
    // 0 / 0x01 / 0x7f / 0x80 / 0xff / 'r' (unsigned non-zero: negative bytes are true).

    #[test]
    fn lobby_man_is_in_room_boundary() {
        fakes::boundary(old_is_in_room, new_is_in_room, 44, &|c, seed| {
            let mut r = base(c, seed, 0x0025_f430);
            c.g[A0][0] = sx(SELF);
            c.bus
                .write32(SELF, if seed % 5 == 0 { 0 } else { 1 + seed % 3 });
            let api = match seed % 4 {
                0 => DATA + 0x21000,
                1 => 0,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(SELF + LOBBY_LOBBY_API, api);
            let text_ans = if seed % 3 == 0 {
                0u64
            } else if seed % 3 == 1 {
                sx(STRBUF) as u64
            } else {
                0xdead_beef_0000_0000u64 | STRBUF as u64
            };
            c.bus.write64(CFG + CFG_GETTEXT, text_ans);
            let ch = match seed % 6 {
                0 => 0u8,
                1 => 1,
                2 => 0x7f,
                3 => 0x80,
                4 => 0xff,
                _ => b'r',
            };
            c.bus.write8(STRBUF, ch);
            arm(c);
        });
    }

    // --- LobbyMan_ResetChalState (0x25f858). --------------------------------------------------
    // One call (send 'chal' with str_empty_i, a3=0, t0=0 journaled); stores state ready 1;
    // returns the callee's whole 64-bit v0. mpLobbyApi sign-extended into a0.

    #[test]
    fn lobby_man_reset_chal_state_boundary() {
        fakes::boundary(
            old_reset_chal_state,
            new_reset_chal_state,
            24,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_f858);
                c.g[A0][0] = sx(SELF);
                let api = match seed % 4 {
                    0 => DATA + 0x21000,
                    1 => 0,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(SELF + LOBBY_LOBBY_API, api);
                c.bus.write32(SELF, 0xdead_beef);
                let ans = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x1234_5678_9abc_def0,
                    4 => 0x0000_0001_0000_0000,
                    _ => rand64(&mut r),
                };
                c.bus.write64(CFG + CFG_SEND, ans);
                arm(c);
            },
        );
    }

    // --- LobbyMan_AcceptChallenge (0x25fb58). ------------------------------------------------
    // Branches: state zero (no write, no call, 0) and nonzero (stores low 32 bits of matchType at
    // +0xa4 and sends lock challenge with the forwarded recipient and state 0x17; whole 64-bit
    // self/recipient lanes and answer).

    #[test]
    fn lobby_man_accept_challenge_boundary() {
        fakes::boundary(
            old_accept_challenge,
            new_accept_challenge,
            40,
            &|c, seed| {
                let mut r = base(c, seed, 0x0025_fb58);
                let self64 = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                c.g[A0][0] = self64;
                let recipient = match seed % 5 {
                    0 => 0u64,
                    1 => sx(STRBUF) as u64,
                    2 => 0x0000_0001_0000_0000u64,
                    3 => u64::MAX,
                    _ => rand64(&mut r),
                };
                c.g[A1][0] = recipient;
                let match_type = match seed % 4 {
                    0 => 0u32,
                    1 => 0x17,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let high = if seed % 2 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                c.g[A2][0] = high | match_type as u64;
                c.bus
                    .write32(SELF, if seed % 5 == 0 { 0 } else { 1 + seed % 3 });
                c.bus.write32(SELF + LOBBY_MATCH_TYPE, 0xdead_beef);
                let ans = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0xffff_ffff_8000_0000,
                    _ => rand64(&mut r),
                };
                c.bus.write64(CFG + CFG_LOCK_RET, ans);
                arm(c);
            },
        );
    }

    // --- LobbyMan_SendLockChal (0x25fc70). ----------------------------------------------------
    // Sends the private message with the forwarded name, stores the low 32 bits of newState,
    // posts a type-272 event and links a list node at the head loaded after the first
    // allocation (allocator mutation exercises that order), stores 20.0f/21.0f, and returns the
    // sign-extended head pointer. Empty/nonempty list heads, noncanonical pointer/name lanes.

    #[test]
    fn lobby_man_send_lock_chal_boundary() {
        fakes::boundary(old_send_lock_chal, new_send_lock_chal, 60, &|c, seed| {
            let mut r = base(c, seed, 0x0025_fc70);
            fill(c, &mut r, HEAP, 0x120);
            let self64 = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64 | SELF as u64
            } else {
                sx(SELF)
            };
            c.g[A0][0] = self64;
            let name = match seed % 5 {
                0 => 0u64,
                1 => sx(STRBUF) as u64,
                2 => 0x0000_0001_0000_0000u64,
                3 => u64::MAX,
                _ => rand64(&mut r),
            };
            c.g[A1][0] = name;
            let new_state = match seed % 4 {
                0 => 0u32,
                1 => 0x110,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            let high = if seed % 2 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            };
            c.g[A2][0] = high | new_state as u64;
            let h1 = LIST + 0x100;
            let p1 = LIST + 0x120;
            let h2 = LIST + 0x140;
            let p2 = LIST + 0x160;
            c.bus
                .write32(h1, if seed % 2 == 0 { h1 } else { LIST + 0x180 });
            c.bus.write32(h1 + 4, if seed % 3 == 0 { h1 } else { p1 });
            c.bus.write32(p1, h1);
            c.bus.write32(p1 + 4, h1);
            c.bus.write32(h2, LIST + 0x1a0);
            c.bus.write32(h2 + 4, p2);
            c.bus.write32(p2, h2);
            c.bus.write32(p2 + 4, h2);
            c.bus.write32(LIST + 0x180, h1);
            c.bus.write32(LIST + 0x184, p1);
            c.bus.write32(LIST + 0x1a0, h2);
            c.bus.write32(LIST + 0x1a4, p2);
            c.bus.write32(SELF + LOBBY_EVENT_HEAD, h1);
            c.bus.write32(SELF + LOBBY_TIMEOUT, 0xdead_beef);
            c.bus.write32(GAME_GP + GP_CHALLENGE_COUNTDOWN, 0x1234_5678);
            let e_slot = HEAP + 0x100;
            let n_slot = HEAP + 0x180;
            let e64 = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | e_slot as u64
            } else {
                sx(e_slot)
            };
            let n64 = if seed % 4 == 0 {
                0x1234_5678_0000_0000u64 | n_slot as u64
            } else {
                sx(n_slot)
            };
            c.bus.write64(CFG + CFG_ALLOC_ANS, e64);
            c.bus.write64(CFG + CFG_ALLOC_ANS + 8, n64);
            let ret = match seed % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => 0x1234_5678_9abc_def0,
                _ => rand64(&mut r),
            };
            c.bus.write64(CFG + CFG_PRIV_RET, ret);
            if seed % 5 == 0 {
                c.bus.write32(CFG + CFG_PRIV_MUTATE, 1);
                c.bus
                    .write32(CFG + CFG_PRIV_MUTATE_ADDR, SELF + LOBBY_EVENT_HEAD);
                c.bus.write32(CFG + CFG_PRIV_MUTATE_VAL, h2);
            }
            if seed % 7 == 0 {
                c.bus
                    .write32(CFG + CFG_ALLOC_MUTATE_ADDR, SELF + LOBBY_EVENT_HEAD);
                c.bus.write32(CFG + CFG_ALLOC_MUTATE_VAL, h2);
            }
            arm(c);
        });
    }

    // --- LobbyMan_ResetAccountInfo (0x260f10). ------------------------------------------------
    // Five cBXString_Reset calls at the account string offsets (journalled through the call
    // log), then born/gender/spam/legal field writes; pattern-seeded object; returns 1.

    #[test]
    fn lobby_man_reset_account_info_boundary() {
        fakes::boundary(
            old_reset_account_info,
            new_reset_account_info,
            16,
            &|c, seed| {
                let mut r = base(c, seed, 0x0026_0f10);
                fill(c, &mut r, SELF, 0xc0);
                c.g[A0][0] = sx(SELF);
                let ans = match seed % 4 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x1234_5678_9abc_def0,
                    _ => rand64(&mut r),
                };
                c.bus.write64(CFG + CFG_RESET_RET, ans);
                arm(c);
            },
        );
    }

    // --- BuddyMan_Create (0x260f80). ----------------------------------------------------------
    // Allocates 0xf0 bytes with the "BuddyMan" tag, reads cBXString_EmptyString after the
    // allocation (allocator mutation exercises that order), stores the constructor defaults
    // (leaving +0xb8/+0xd4 untouched), stores the singleton and returns the whole 64-bit
    // allocation pointer.

    #[test]
    fn buddy_man_create_boundary() {
        fakes::boundary(
            old_buddy_man_create,
            new_buddy_man_create,
            28,
            &|c, seed| {
                let mut r = base(c, seed, 0x0026_0f80);
                fill(c, &mut r, HEAP, 0x120);
                let slot = HEAP + if seed % 2 == 0 { 0x100 } else { 0x180 };
                let alloc = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64 | slot as u64
                } else {
                    sx(slot)
                };
                c.bus.write64(CFG + CFG_ALLOC_ANS, alloc);
                let empty = match seed % 4 {
                    0 => 0u32,
                    1 => 0x1234_5678,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                c.bus.write32(GAME_GP + GP_EMPTY_STRING, empty);
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, 0xdecafbad);
                if seed % 5 == 0 {
                    c.bus
                        .write32(CFG + CFG_ALLOC_MUTATE_ADDR, GAME_GP + GP_EMPTY_STRING);
                    c.bus.write32(CFG + CFG_ALLOC_MUTATE_VAL, 0x5566_7788);
                }
                arm(c);
            },
        );
    }

    // --- BuddyMan_Destroy (0x261008). --------------------------------------------------------
    // Branches: singleton zero (no calls, no store, incoming v0 preserved); nonzero -> clear
    // login, clear messages, disconnect (each reloading the singleton, with script mutations
    // to zero/other pointers between steps), then either the singleton became zero after
    // disconnect (skip destructor) or not (destructor with a1=3); clears the singleton; returns
    // the last callee's whole 64-bit v0.

    #[test]
    fn buddy_man_destroy_boundary() {
        fakes::boundary(
            old_buddy_man_destroy,
            new_buddy_man_destroy,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0026_1008);
                let mgr1 = match seed % 5 {
                    0 => SELF as u64,
                    1 => 0x8000_0000u64,
                    2 => 0x004a_1234u64,
                    3 => DATA as u64 + 0x21000,
                    _ => rand64(&mut r) & 0xffff_ffff_ffff_ffff,
                };
                let initial = if seed % 6 == 0 { 0u32 } else { mgr1 as u32 };
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, initial);
                c.g[V0][0] = 0x1122_3344_5566_7788;
                for i in 0..8u32 {
                    let ret = match ((seed as usize) + i as usize) % 6 {
                        0 => 0u64,
                        1 => 1,
                        2 => u64::MAX,
                        3 => 0x1234_5678_9abc_def0,
                        4 => 0x0000_0001_0000_0000,
                        _ => rand64(&mut r),
                    };
                    c.bus.write64(CFG + CFG_DESTROY_RET + 8 * i, ret);
                    c.bus.write32(CFG + CFG_DESTROY_NEWMGR + 4 * i, 0xffff_ffff);
                }
                let m2 = match seed % 4 {
                    0 => SELF + 0x40,
                    1 => 0x8000_0000,
                    2 => 0x004a_2222,
                    _ => r.next_u32() | 1,
                };
                let m3 = match (seed / 3) % 4 {
                    0 => SELF + 0x80,
                    1 => 0x8000_0001,
                    2 => 0x004a_3333,
                    _ => r.next_u32() | 1,
                };
                c.bus.write32(
                    CFG + CFG_DESTROY_NEWMGR,
                    match seed % 7 {
                        0 => 0,
                        1 => m2,
                        _ => 0xffff_ffff,
                    },
                );
                c.bus.write32(
                    CFG + CFG_DESTROY_NEWMGR + 4,
                    match (seed / 2) % 6 {
                        0 => 0,
                        1 => m3,
                        2 => m2,
                        _ => 0xffff_ffff,
                    },
                );
                c.bus.write32(
                    CFG + CFG_DESTROY_NEWMGR + 8,
                    match (seed / 3) % 5 {
                        0 => 0,
                        1 => m2,
                        _ => 0xffff_ffff,
                    },
                );
                arm(c);
            },
        );
    }

    // --- BuddyMan_ClearMessages (0x261070). --------------------------------------------------
    // Branches: empty list (no calls); popped entry zero (skip destructor call); one/many
    // non-null messages with vtable deltas 0, +4, -4 and +0x7ffc; every message destructor call
    // goes to the miss FAKE with (item+delta, 3) and the item lane. Event delivery at the loop
    // head is not triggered by the 60 Hz boundary fixture (next_event is the cycle budget).

    #[test]
    fn buddy_man_clear_messages_boundary() {
        fakes::boundary(
            old_buddy_man_clear_messages,
            new_buddy_man_clear_messages,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0026_1070);
                fill(c, &mut r, LIST, 0x100);
                c.g[A0][0] = sx(SELF);
                let n = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => 2,
                };
                let items = LIST + 0x100;
                for i in 0..n {
                    let null = (seed % 6 == 1 && i == 0) || (seed % 11 == 0 && i == 1 && n > 1);
                    let ptr = if null {
                        0u32
                    } else {
                        let msg = LIST + 0x200 + i * 0x20;
                        let vt = LIST + 0x300 + i * 0x10;
                        let delta: u16 = [0u16, 4, 0xfffc, 0x7ffc][((seed / 3 + i) % 4) as usize];
                        c.bus.write32(vt + 8, delta as u32);
                        c.bus.write32(vt + 0xc, FAKE);
                        c.bus.write32(msg + 0xc, vt);
                        msg
                    };
                    c.bus.write32(items + 4 * i, ptr);
                }
                c.bus.write32(SELF + BUDDY_MESSAGES_START, items);
                c.bus.write32(SELF + BUDDY_MESSAGES_FINISH, items + 4 * n);
                arm(c);
            },
        );
    }

    // Requests use their own gate. Lookups and sends are external boundaries. The private
    // text producers run real code on the generated side and their output reaches the send.
    mod requests {
        use super::*;
        use crate::difftest::elf_image;

        const REQUEST_GATE: u32 = CFG + 0x110;
        const REQUEST_MAGIC: u32 = 0x7a30_12b5;
        const LOOKUP_REPLY: u32 = CFG + 0x118;
        const KEEP: u32 = CFG + 0x120;
        const INTERRUPT: u32 = CFG + 0x124;
        const OWNER: u32 = SELF + 0x14;
        const NAME: u32 = STRBUF + 0x23;
        const SUFFIX: u32 = STRBUF + 0x29;
        const PASSWORD: u32 = STRBUF + 0x31;
        const LONG: u32 = STRBUF + 0x51;
        const RANK: u32 = ENTRY + 0x24;
        const SECOND: u32 = OUTFLAG + 4;
        const SENT: u32 = JOURNAL + 0x100;
        const CALL: u32 = JOURNAL + 0x400;
        const LOOKUP: u32 = JOURNAL + 0x480;

        fn text(c: &mut Cpu, addr: u32, value: &[u8]) {
            for (i, byte) in value.iter().enumerate() {
                c.bus.write8(addr + i as u32, *byte);
            }
            c.bus.write8(addr + value.len() as u32, 0);
        }

        // The installed sprintf adapter in text_layout passes its six integer slots and
        // caller stack to this entry. The format here consumes exactly two string slots.
        fn format_room(c: &mut Cpu) {
            let regs = [A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
            let n = ssx3_game_sys::printf::sprintf_entry(
                c,
                arg(c, 0),
                arg(c, 1),
                &regs,
                c.g[SP][0] as u32,
            );
            crate::abi::set_ret(c, n);
            crate::abi::ret(c);
        }

        fn reply(c: &mut Cpu, target: u32) {
            assert_eq!(c.pc, target);
            if target == 0x0041_7828 {
                fakes::fold(c, format_room);
                return;
            }
            let send = matches!(target, LOBBY_MAN_SEND_REQUEST | LOBBY_API_SEND);
            let at = if send { CALL } else { LOOKUP };
            c.bus.write32(at, target);
            c.bus.write64(at + 8, crate::tags::sp_token(c.g[SP][0]));
            c.bus.write64(at + 16, c.g[V0][0]);
            c.bus.write64(at + 24, c.g[A0][0]);
            c.bus.write64(at + 32, c.g[A1][0]);
            for i in 0..4 {
                c.bus.write32(at + 40 + i * 4, c.f[12 + i as usize]);
            }
            if send {
                c.bus.write64(at + 56, c.g[T0][0]);
                c.bus.write64(at + 64, c.g[A2][0]);
                c.bus.write64(at + 72, c.g[A3][0]);
                let state = c.bus.read32(OWNER);
                c.bus.write32(at + 80, state);
                if c.g[A2][0] == TAG_CHAL as u64 {
                    c.bus.write64(at + 88, c.g[V1][0]);
                }
                let record = if target == LOBBY_MAN_SEND_REQUEST {
                    arg(c, 3)
                } else {
                    arg(c, 2)
                };
                let limit = if c.g[A1][0] == 0x1b { 0x200 } else { 0x100 };
                for i in 0..limit {
                    let b = c.bus.read8(record.wrapping_add(i));
                    c.bus.write8(SENT + i, b);
                    if b == 0 {
                        break;
                    }
                    assert!(i + 1 < limit, "unterminated lobby record");
                }
            }
            if c.bus.read32(KEEP) != target {
                c.g[V0][0] = if send {
                    0x9876_5432_a987_6543
                } else {
                    c.bus.read64(LOOKUP_REPLY)
                };
            }
            if target == LOBBY_MAN_GET_ROOM_NAME {
                c.bus.write32(OWNER + LOBBY_LOBBY_API, 0x8000_1224);
            }
            if c.bus.read32(INTERRUPT) == target {
                c.pc = 0xdead_0000;
            } else {
                crate::abi::ret(c);
            }
        }

        fn hooks(c: &mut Cpu) {
            use ssx3_ee::{s06, s14, s15};
            use std::ptr::addr_of_mut;
            macro_rules! intercept {
                ($name:ident, $shard:ident, $slot:ident, $original:ident, $target:expr) => {
                    fn $name(c: &mut Cpu) {
                        if c.bus.read32(REQUEST_GATE) != REQUEST_MAGIC {
                            return fall_back(c, prev_cell($name), $shard::$original);
                        }
                        reply(c, $target);
                    }
                    hook(addr_of_mut!($shard::$slot), $name, prev_cell($name));
                };
            }
            intercept!(
                request,
                s06,
                OVERRIDE_0025B608,
                f_0025b608__generated,
                LOBBY_MAN_SEND_REQUEST
            );
            intercept!(
                send,
                s14,
                OVERRIDE_003E8B10,
                f_003e8b10__generated,
                LOBBY_API_SEND
            );
            intercept!(
                room,
                s06,
                OVERRIDE_0025F150,
                f_0025f150__generated,
                LOBBY_MAN_GET_ROOM_NAME
            );
            intercept!(
                rank,
                s14,
                OVERRIDE_003EE560,
                f_003ee560__generated,
                LOBBY_LIST_GET_AT
            );
            intercept!(
                format,
                s15,
                OVERRIDE_00417828,
                f_00417828__generated,
                0x0041_7828
            );
            c.bus.write32(REQUEST_GATE, REQUEST_MAGIC);
        }

        fn capture(c: &mut Cpu, entry: u32, run: GuestFn) {
            run(c);
            c.bus.write64(RESULT, c.g[V0][0]);
            c.bus.write64(RESULT + 8, crate::tags::sp_token(c.g[SP][0]));
            c.bus.write32(RESULT + 16, c.pc);
            c.bus.write32(RESULT + 20, c.f[0]);
            if entry == 0x0025_f388
                || (matches!(entry, 0x0025_d770 | 0x0025_dac0 | 0x0025_ee20)
                    && c.bus.read32(CALL) == 0
                    && c.bus.read32(LOOKUP) == 0)
            {
                c.bus.write64(RESULT + 24, c.g[V1][0]);
            }
            crate::tags::journal_vectors(c, RESULT + 0x100);
        }

        // Cross each input with a preserved or replaced send result, returning or unwinding.
        fn setup(c: &mut Cpu, seed: u32, entry: u32) -> u32 {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            elf_image(c);
            crate::tags::writer_fixture(c);
            hooks(c);
            c.vu0().macro_op(0x4be2_0828); // VADD vf0, vf1, vf2 seeds MAC flags.
            for reg in (1..=16).chain([18, 22]) {
                c.vu0().write_ctrl(reg, r.next_u32());
            }
            fill(c, &mut r, OWNER, 0xc0);
            fill(c, &mut r, SENT, 0x80);
            fill(c, &mut r, crate::difftest::SP - 0x240, 0x90);
            // Distinguish the connected word from its low half.
            let wide = seed / 4 == 3
                && matches!(entry, 0x0025_d770 | 0x0025_dac0 | 0x0025_e0c8 | 0x0025_f388);
            c.bus.write32(OWNER, if wide { 0x10000 } else { 1 });
            c.bus.write32(OWNER + LOBBY_LOBBY_API, 0x8abe_002c);
            c.g[A0][0] = 0x1122_3344_0000_0000 | sx(OWNER);
            c.g[V0][0] = 0x8888_7777_1111_2222;
            text(c, NAME, b"A B%");
            text(c, SUFFIX, b"sox");
            text(c, PASSWORD, b"h i!");
            text(c, LONG, &[b'x'; 520]);
            let target = match entry {
                0x0025_d770 | 0x0025_fb80 => LOBBY_API_SEND,
                0x0025_f388 => LOBBY_LIST_GET_AT,
                _ => LOBBY_MAN_SEND_REQUEST,
            };
            if seed % 2 == 0 {
                c.bus.write32(KEEP, target);
            }
            if seed / 2 % 2 == 1 {
                c.bus.write32(INTERRUPT, target);
            }
            seed / 4
        }

        // A four-letter key, '=' and a divider leave limit - 7 bytes before the final NUL.
        fn edge(c: &mut Cpu, limit: usize, over: bool) -> u64 {
            text(c, LONG, &[b'e'; 506][..limit - 7 + usize::from(over)]);
            sx(LONG)
        }

        fn string(case: u32) -> u64 {
            match case {
                0 => 0,
                1 => sx(LONG),
                2 => sx(STR_EMPTY_I),
                _ => 0x1234_0000_0000_0000 | sx(NAME),
            }
        }

        fn challenge_input(c: &mut Cpu, case: u32) {
            c.bus.write32(OWNER, 0);
            c.g[A1][0] = if case >= 5 {
                edge(c, 256, case == 6)
            } else {
                string(case)
            };
            if case == 4 {
                // Read the name before publishing the ready state.
                c.bus.write32(OWNER, 0x0042_4141);
                c.g[A1][0] = sx(OWNER);
            }
        }

        #[test]
        fn call_helpers_use_supplied_arguments() {
            let mut c = crate::difftest::fresh();
            setup(&mut c, 1, 0x0025_cfe0);
            c.g[A1][0] = 91;
            c.g[A2][0] = 73;
            call_wide(&mut c, LOBBY_LIST_GET_AT, [sx(OWNER), 42]).unwrap();
            assert_eq!(c.bus.read64(LOOKUP + 32), 42);
            assert_eq!(c.g[A2][0], 0);
            c.g[A0][0] = 77;
            lend(&mut c, 0x120, |c, sp| {
                send_request(
                    c,
                    sx(OWNER),
                    sp,
                    &TagRecord::new(256),
                    0x11,
                    TAG_ROOM,
                    0x0026_8d60,
                )
            })
            .unwrap();
            assert_eq!(c.bus.read64(CALL + 24), sx(OWNER));
        }

        // Generated twins call the real pointer writers, including their nested copies.
        // Journal the bytes at the send because the oracle excludes the stack from RAM.

        #[test]
        fn lobby_man_query_own_stats_boundary() {
            const PC: u32 = 0x0025_cfe0;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025cfe0__generated),
                |c| capture(c, PC, a_lobby_man_query_own_stats),
                24,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    let value = if case >= 4 {
                        edge(c, 512, case == 5)
                    } else {
                        string(case)
                    };
                    c.bus.write32(OWNER + LOBBY_PERSONA, value as u32);
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_peek_room_boundary() {
            const PC: u32 = 0x0025_d770;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025d770__generated),
                |c| capture(c, PC, a_lobby_man_peek_room),
                40,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    c.g[A1][0] = match case {
                        4 => u64::MAX,
                        5 => 0x1111_ffff_ffff,
                        _ => 0x3456_789a_1234_5678,
                    };
                    let value = if case >= 8 {
                        edge(c, 256, case == 9)
                    } else {
                        string(case)
                    };
                    c.bus.write64(LOOKUP_REPLY, value);
                    if case == 6 {
                        c.bus.write32(OWNER, 0);
                    }
                    if case == 7 {
                        c.bus.write32(INTERRUPT, LOBBY_MAN_GET_ROOM_NAME);
                        c.bus.write32(KEEP, LOBBY_MAN_GET_ROOM_NAME);
                    }
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_create_room_boundary() {
            const PC: u32 = 0x0025_dac0;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025dac0__generated),
                |c| capture(c, PC, a_lobby_man_create_room),
                40,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    c.g[A1][0] = if case == 4 { 0 } else { sx(NAME) };
                    crate::difftest::put_c_str(c, ROOM_FORMAT, "%s.%s");
                    text(c, KEY_NAME as u32, b"ROOM");
                    text(c, KEY_PASS as u32, b"CODE");
                    c.g[A2][0] = if case == 5 {
                        0
                    } else {
                        0x1234_5678_0000_0000 | sx(SUFFIX)
                    };
                    c.g[A3][0] = match case {
                        0 | 8 | 9 => 0,
                        1 => sx(LONG),
                        2 => 1 << 32, // non-null as a whole register
                        _ => sx(PASSWORD),
                    };
                    if case == 6 {
                        c.bus.write32(OWNER, 0);
                    }
                    if case >= 7 {
                        // The separator and suffix consume four more bytes.
                        c.g[A1][0] = edge(c, 252, case != 8);
                    }
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_request_news_boundary() {
            const PC: u32 = 0x0025_e0c8;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025e0c8__generated),
                |c| capture(c, PC, a_lobby_man_request_news),
                32,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    c.g[A1][0] = [
                        0,
                        1,
                        u64::MAX,
                        0x8000_0000,
                        0xffff_ffff_8000_0000,
                        37,
                        42,
                        42,
                    ][case as usize];
                    if case == 5 {
                        c.bus.write32(OWNER, 0);
                    }
                    // Numeric requests have no string input. Lengthen the key to exercise overflow.
                    if case >= 6 {
                        // Keep the reverse-digit scratch inside SetNumber's 0x120 bytes.
                        text(
                            c,
                            KEY_NAME as u32,
                            &[b'n'; 253][..252 + usize::from(case == 7)],
                        );
                    }
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_start_quick_play_boundary() {
            const PC: u32 = 0x0025_ee20;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025ee20__generated),
                |c| capture(c, PC, a_lobby_man_start_quick_play),
                36,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    let criteria = OWNER + LOBBY_MATCH_TYPE;
                    c.g[A1][0] = sx(criteria);
                    c.g[A2][0] = 0x1234_0000_8642_4321;
                    crate::difftest::put_words(
                        c,
                        criteria,
                        &[1, 0x2a, 0, 0xffff_fffe, 0xabcd, 0x1234],
                    );
                    match case {
                        0 => c.bus.write32(OWNER, 0),
                        1 => c.bus.write32(OWNER, 2),
                        2 => c.bus.write32(OWNER, 0x8000_0001),
                        3 => text(c, DEATH_RACE as u32, &[b'x'; 250]),
                        8 => text(c, DEATH_RACE as u32, &[b'x'; 249]),
                        4 => text(c, DEATH_RACE as u32, b""),
                        5 => c.g[A1][0] = 0,
                        6 => {
                            c.g[A2][0] = 0;
                            crate::difftest::put_words(c, criteria, &[0; 5]);
                        }
                        _ => (),
                    }
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_get_rank_list_entry_boundary() {
            const PC: u32 = 0x0025_f388;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025f388__generated),
                |c| capture(c, PC, a_lobby_man_get_rank_list_entry),
                40,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    let mode = match case {
                        2 | 5 | 6 => 0,
                        3 => 0x10000,
                        _ => 2,
                    };
                    c.bus.write32(OWNER + LOBBY_RANK_MODE, mode);
                    c.bus
                        .write32(OWNER + LOBBY_RANK_LISTS + 4 * mode, 0x8008_4214);
                    c.g[A1][0] = 0xabc0_0000_0000_0002;
                    c.g[A2][0] = sx(OUTFLAG);
                    c.g[A3][0] = sx(match case {
                        4 => OUTFLAG,
                        5 | 8 => OWNER + LOBBY_RANK_MODE,
                        6 => RANK,
                        _ => SECOND,
                    });
                    c.bus.write32(OUTFLAG, 0x1234_abcd);
                    c.bus.write32(SECOND, 0xfedc_5678);
                    c.bus.write32(RANK, 0xa987_00dc);
                    let data: &[u8] = match case {
                        7 => b"",
                        8 => b"B,0",
                        9 => b"12,3,456",
                        _ => b"1B,-2a",
                    };
                    text(c, RANK + RANK_DATA, data);
                    if case == 0 {
                        c.bus.write32(OWNER, 0);
                    }
                    let answer = if case == 1 {
                        0
                    } else {
                        0xfeed_1234_0000_0000 | sx(RANK)
                    };
                    c.bus.write64(LOOKUP_REPLY, answer);
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_chal_request_host_boundary() {
            const PC: u32 = 0x0025_fa48;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025fa48__generated),
                |c| capture(c, PC, a_lobby_man_chal_request_host),
                28,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    challenge_input(c, case);
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_chal_request_join_boundary() {
            const PC: u32 = 0x0025_fad0;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025fad0__generated),
                |c| capture(c, PC, a_lobby_man_chal_request_join),
                28,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    challenge_input(c, case);
                },
                fakes::kernel_map,
                &[],
            );
        }

        #[test]
        fn lobby_man_send_private_message_boundary() {
            const PC: u32 = 0x0025_fb80;
            fakes::boundary_mapped(
                |c| capture(c, PC, ssx3_ee::s06::f_0025fb80__generated),
                |c| capture(c, PC, a_lobby_man_send_private_message),
                36,
                &|c, seed| {
                    let case = setup(c, seed, PC);
                    c.g[A1][0] = if case >= 7 {
                        edge(c, 256, case == 8)
                    } else {
                        string(case)
                    };
                    c.g[A2][0] = match case {
                        4 => 0,
                        5 => sx(LONG),
                        _ => sx(PASSWORD),
                    };
                    if case == 6 {
                        // Leave insufficient space for ATTR even though TEXT fits.
                        text(c, LONG, &[b'x'; 229]);
                        c.g[A2][0] = sx(LONG);
                    }
                },
                fakes::kernel_map,
                &[],
            );
        }
    }
}

/// The registers that `call_wide` gives, clears and leaves alone.
#[cfg(test)]
#[test]
fn call_wide_registers() {
    const LOG: u32 = 0x8000;
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    const LEFT: u64 = 0x1111_2222_3333_4400;
    fn check<const N: usize>() {
        let mut c = Cpu::detached();
        c.hooks.miss = |c, _| {
            for (i, r) in REGS.into_iter().enumerate() {
                c.bus.write64(LOG + 8 * i as u32, c.g[r][0]);
            }
            c.g[V0][0] = 0x8765_4321_0000_0007;
            c.pc = c.g[RA][0] as u32;
        };
        for (i, r) in REGS.into_iter().enumerate() {
            c.g[r][0] = LEFT + i as u64;
        }
        let given = |i: usize| 0x5a5a_0000_8000_0000 + i as u64;
        let args: [u64; N] = std::array::from_fn(given);
        let answer = call_wide(&mut c, 0x4000, args).unwrap();
        assert_eq!(answer, 0x8765_4321_0000_0007);
        for i in 0..8 {
            let expected = match i {
                _ if i < N => given(i),
                0..=3 => 0,
                _ => LEFT + i as u64,
            };
            assert_eq!(c.bus.read64(LOG + 8 * i as u32), expected, "{i} of {N}");
        }
    }
    check::<0>();
    check::<1>();
    check::<4>();
    check::<6>();
    check::<8>();
}
