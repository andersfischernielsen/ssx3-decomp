//! `tagsunk_24` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-24`): the BuddyMan message/challenge helpers, the LobbyMan
//! setup/UI/dtor/init thunks, the lobby functor thunk and the RPC/connection-manager accessors.
//!
//! `BuddyMan`, `LobbyMan`, the front end / BE interface objects and the RPC helpers stay in guest
//! RAM at their addresses and layouts, reached through the named offsets below. Calls to every
//! other function stay `gcall`/`call_lanes` calls by address so the call logs match the generated
//! twins' (same-unit functions included). Whole 64-bit lanes the old bodies forward (pointers,
//! indices, loaded sign-extended words and incoming arguments) are preserved by [`call_lanes`].
//!
//! `BuddyMan_RemoveTempEntryAt` (0x00262ec0) keeps the roster name as a Rust text value
//! (`ssx3_game_bx::bxstring::bx_string_ctor_cstr_value` / `bx_string_dtor_value`), no stack
//! object.
//!
//! The loops check for events. Only the tests of `BuddyMan_OnChallengeReceived` make one due.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! and stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::tags_2::poll;
use crate::tagsunk_2::{call_wide, request_frame};
use crate::tagsunk_23::{add_temporary_entry, lobby_manager, post_buddy_event, push_pointer};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_bx::bxstring as bx;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_MAN_GET_ROSTER_ENTRY: u32 = 0x0026_25c8;
const BUDDY_MAN_IS_BLOCKED_AT: u32 = 0x0026_23e0;
const BUDDY_MAN_FIND_ROSTER_ENTRY: u32 = 0x0026_2468;
const BUDDY_MAN_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const CHALLENGER_VECTOR_INSERT: u32 = 0x0026_72c8;
const EA_MEM_ALLOC: u32 = 0x0031_7d70;
const CBXSTRING_CTOR_CSTR: u32 = 0x0031_82d8;
const STRCASECMP: u32 = 0x0041_aa88;
const BUDDY_MAN_GET_MESSAGE: u32 = 0x0026_3630;
const STRCMP: u32 = 0x0041_65a8;
const BE_LIBRARY_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NEW_PLAYER_GET_CHAR: u32 = 0x0014_7488;
const BE_SET_OPPONENT_NAME: u32 = 0x0014_ebb8;
const BE_SET_MY_NAME: u32 = 0x0014_ebd8;
const GAME_CONN_MAN_CONNECT: u32 = 0x0026_39e0;
const UI_STATE_STACK_GET_TOP_STATE: u32 = 0x0039_fae8;
const CBXSTRING_DTOR: u32 = 0x0031_8260;
const BUILTIN_DELETE_3: u32 = 0x0031_7e50;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const LOBBY_MAN_HANDLE_PLAYER_INFO_REPLY: u32 = 0x0025_eb00;
const LOBBY_MAN_STATIC_INIT: u32 = 0x0026_7468;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const BUDDY_MAN_IS_TEMP_AT: u32 = 0x0026_2400;
const BUDDY_MAN_HAS_MESSAGE_FROM: u32 = 0x0026_2a38;
const BUDDY_MAN_GET_MESSAGE_COUNT: u32 = 0x0026_2938;
const BUDDY_MAN_DELETE_MESSAGE_AT: u32 = 0x0026_35a8;
const BUDDY_MAN_FIND_CHALLENGER_INDEX: u32 = 0x0026_2e20;
const LOBBY_MAN_SEND_DECLINE: u32 = 0x0025_fc28;
const BUDDY_API_DEL: u32 = 0x003f_11f8;
const ROSTER_REMOVE_REPLY_THUNK: u64 = 0x0026_8f90;
const MEM_MOVE: u32 = 0x0041_610c;

// --- Guest state, rodata and field offsets. ----------------------------------------------------

/// `gp`-relative pointers: LobbyMan (`gp-0xc8`), application (`gp-0x848`) and the string-field
/// table pointer (`gp+0xda0`).
const GP_LOBBY_MAN_NEG: u32 = 0xc8;
const GP_APP_NEG: u32 = 0x848;

/// `BuddyMan`: message vector (`+0xac`/`+0xb0`), challenger vector (`+0xbc`/`+0xc4`) and the
/// resource string (`+0xec`).
const BUDDY_MESSAGES_BEGIN: u32 = 0xac;
const BUDDY_MESSAGES_END: u32 = 0xb0;
const BUDDY_CHALLENGERS: u32 = 0xb8;
const BUDDY_CHALLENGERS_BEGIN: u32 = 0xbc;
const BUDDY_CHALLENGERS_FINISH: u32 = 0xc0;
const BUDDY_CHALLENGERS_CAP: u32 = 0xc4;
const BUDDY_MESSAGES_CAP: u32 = 0xb4;
const BUDDY_RESOURCE: u32 = 0xec;

/// `LobbyMan`: host/current addr (`+0xa8`), pending/other addr (`+0xac`), host flag (`+0xb4`),
/// persona name (`+0x80`) and opponent name (`+0x98`).
const LOBBY_RACE_CURRENT: u32 = 0xa8;
const LOBBY_RACE_PENDING: u32 = 0xac;
const LOBBY_ACTIVE: u32 = 0xb4;
const LOBBY_PERSONA: u32 = 0x80;
const LOBBY_OPPONENT: u32 = 0x98;

/// `SSXApp` fields: BE library (`+0x78`) and `RealFE` (`+0x7c`).
const APP_BE: u32 = 0x78;
const APP_REAL_FE: u32 = 0x7c;

/// Front-end UI engine: the state stack is at `mpUI (+0xc) + 0x18`; a `cUIState` has its vtable
/// pointer at `+8`; `handleEvent` is vtable slot 24 (delta at `+0xc0`, function at `+0xc4`).
/// A BE interface object's vtable pointer is at `+0xc` (slot 1 is `+8`/`+0xc`).
const FE_MP_UI: u32 = 0xc;
const BE_INTERFACE_VTABLE: u32 = 0x0c;
const UI_STATE_STACK: u32 = 0x18;
const UI_STATE_VTABLE: u32 = 0x08;
const UI_STATE_HANDLE_EVENT_DELTA: u32 = 0xc0;
const UI_STATE_HANDLE_EVENT_FN: u32 = 0xc4;

/// `cBENetworkInterface_networkOpt.MyCharacterID[0]` (fixed global write in
/// `LobbyMan_SetupNetRace`).
const BE_NETWORK_OPT_CHAR_ID: u32 = 0x0053_4e58;

/// Member-pointer this-adjustment for `LobbyMan::handlePlayerInfoReply` (the `lh` at
/// `0x004a31d0` in the ELF image: 0).
const HANDLE_PLAYER_INFO_ADJ: u32 = 0;

/// `LobbyMan_InitStringFields` layout: five fields from `+0` and four more from `+0x14`.
const STRING_FIELDS_FIRST_LOOP: u32 = 0x14;
const STRING_FIELDS_TABLE_GP: u32 = 0xda0;

// --- Helpers. ----------------------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp_add(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

fn gp_sub(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Call `target` with whole 64-bit register lanes (unlisted lanes zeroed), returning its whole
/// 64-bit `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in REGS.into_iter().enumerate() {
        c.g[r][0] = lanes.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `((end - begin) >> 2)` sign-extended, as the old `sx((sx(v0-v1) as i32) >> 2)` computes.
fn vec_len_shift2(begin_lw: u64, end_lw: u64) -> u64 {
    let diff = (end_lw as u32).wrapping_sub(begin_lw as u32);
    sx(((diff as i32) >> 2) as u32)
}

// --- BuddyMan_RemoveTempEntryAt. ---------------------------------------------------------------

/// `void BuddyMan_RemoveTempEntryAt(BuddyMan* self, int idx)` (0x262ec0): for a temporary roster
/// entry, delete it from the buddy API (reply thunk `0x268f90`, timeout 600), drop every received
/// message from it (walking the message vector from the end), and when a challenge from it is
/// pending decline it and take it out of the challenger vector. The entry's name is copied into a
/// temporary text (a Rust value) that the callees receive and that is released at the end.
pub fn buddy_man_remove_temp_entry_at(c: &mut Cpu, this_full: u64, idx_full: u64) -> R<()> {
    const MESSAGE_LOOP_HEAD: u32 = 0x0026_2f50;
    const DELETE_TIMEOUT: u64 = 0x258;
    if call_wide(c, BUDDY_MAN_IS_TEMP_AT, [this_full, idx_full])? == 0 {
        return Ok(());
    }
    let name = call_wide(c, BUDDY_MAN_GET_ROSTER_ENTRY, [this_full, idx_full])?;
    if name == 0 {
        return Ok(());
    }
    let this = this_full as u32;
    let text = bx::bx_string_ctor_cstr_value(c, name)?;
    let wide = sx(text);
    let api = c.lw(this.wrapping_add(0xc8));
    call_wide(
        c,
        BUDDY_API_DEL,
        [
            api,
            name,
            ROSTER_REMOVE_REPLY_THUNK,
            this_full,
            DELETE_TIMEOUT,
        ],
    )?;
    if call_wide(c, BUDDY_MAN_HAS_MESSAGE_FROM, [this_full, wide])? != 0 {
        let count = call_wide(c, BUDDY_MAN_GET_MESSAGE_COUNT, [this_full])?;
        let mut i = sx((count as u32).wrapping_sub(1));
        while (i as i64) >= 0 {
            let message = call_wide(c, BUDDY_MAN_GET_MESSAGE, [this_full, i])?;
            if message != 0 {
                let sender = c.lw(message as u32);
                if call_wide(c, STRCASECMP, [sender, wide])? == 0 {
                    call_wide(c, BUDDY_MAN_DELETE_MESSAGE_AT, [this_full, i])?;
                }
            }
            i = sx((i as u32).wrapping_sub(1));
            if (i as i64) >= 0 {
                poll(c, MESSAGE_LOOP_HEAD);
            }
        }
    }
    if call_wide(c, BUDDY_MAN_HAS_CHALLENGER, [this_full, wide])? != 0 {
        let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN_NEG));
        call_wide(c, LOBBY_MAN_SEND_DECLINE, [lobby, wide])?;
        let index = call_wide(c, BUDDY_MAN_FIND_CHALLENGER_INDEX, [this_full, wide])?;
        let start = c.lw(this.wrapping_add(BUDDY_CHALLENGERS_BEGIN)) as u32;
        let finish = c.lw(this.wrapping_add(BUDDY_CHALLENGERS_FINISH)) as u32;
        let slot = (index as u32).wrapping_shl(2).wrapping_add(start);
        let next = slot.wrapping_add(4);
        if next != finish {
            let bytes = (((finish.wrapping_sub(next)) as i32) >> 2) as u32;
            call_wide(c, MEM_MOVE, [sx(slot), sx(next), sx(bytes.wrapping_shl(2))])?;
        }
        let finish = c.lw(this.wrapping_add(BUDDY_CHALLENGERS_FINISH)) as u32;
        wr32(
            c,
            this.wrapping_add(BUDDY_CHALLENGERS_FINISH),
            finish.wrapping_sub(4),
        );
    }
    bx::bx_string_dtor_value(c, text)
}

// --- BuddyMan_CountMessagesFromAt. -------------------------------------------------------------

/// `int BuddyMan_CountMessagesFromAt(BuddyMan* self, int idx)` (0x262950): count the received
/// messages whose sender string equals the roster entry's name (strcmp), or -1 when the entry
/// does not exist. The old body's whole 64-bit `v0` is returned (`0xffffffffffffffff` for -1).
pub fn buddy_man_count_messages_from_at(c: &mut Cpu, this_full: u64, idx_full: u64) -> R<u64> {
    let this = this_full as u32;
    let entry = call_lanes(c, BUDDY_MAN_GET_ROSTER_ENTRY, &[this_full, idx_full])?;
    if entry == 0 {
        return Ok(u64::MAX);
    }
    let begin = c.lw(this.wrapping_add(BUDDY_MESSAGES_BEGIN));
    let end = c.lw(this.wrapping_add(BUDDY_MESSAGES_END));
    let count = vec_len_shift2(begin, end);
    let mut found: u64 = 0;
    let mut index: u64 = 0;
    if count != 0 {
        loop {
            let msg = call_lanes(c, BUDDY_MAN_GET_MESSAGE, &[this_full, index])?;
            let end_val;
            if msg == 0 {
                end_val = c.lw(this.wrapping_add(BUDDY_MESSAGES_END));
            } else {
                let sender = c.lw(msg as u32);
                let cmp = call_lanes(c, STRCMP, &[sender, entry])?;
                let next_found = sx((found as u32).wrapping_add(1));
                if cmp == 0 {
                    found = next_found;
                }
                end_val = c.lw(this.wrapping_add(BUDDY_MESSAGES_END));
            }
            index = sx((index as u32).wrapping_add(1));
            let begin_now = c.lw(this.wrapping_add(BUDDY_MESSAGES_BEGIN));
            let total = vec_len_shift2(begin_now, end_val);
            let more = (index < total) as u64;
            if more != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x0026_29a0);
                }
            } else {
                break;
            }
        }
    }
    Ok(found)
}

// --- BuddyMan_HasPendingChallengeFrom. --------------------------------------------------------

/// `bool BuddyMan_HasPendingChallengeFrom(BuddyMan* self, char** nameStr)` (0x262ab0): when the
/// message vector is non-empty, strcmp the first message's sender with `*nameStr` and return 1
/// (the result is ignored, as in the old body); 0 for an empty vector.
pub fn buddy_man_has_pending_challenge_from(
    c: &mut Cpu,
    this_full: u64,
    name_ptr_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let begin = c.lw(this.wrapping_add(BUDDY_MESSAGES_BEGIN));
    let end = c.lw(this.wrapping_add(BUDDY_MESSAGES_END));
    if begin != end {
        let msg = c.lw(begin as u32);
        let name = c.lw(name_ptr_full as u32);
        let sender = c.lw(msg as u32);
        let _ = call_lanes(c, STRCMP, &[sender, name])?;
        Ok(1)
    } else {
        Ok(0)
    }
}

// --- LobbyMan_SetupNetRace. --------------------------------------------------------------------

/// A challenge from another player: the words the game keeps, in the order of the call.
pub struct Challenge {
    pub name: u64,
    /// `a2`, `a3` and `t0`..`t3`.
    pub words: [u64; 6],
    /// The caller's stack, with the text and the other words.
    pub stack: u32,
}

/// `void BuddyMan_OnChallengeReceived(BuddyMan* self, const char* name, ...)` (0x262af0): keep a
/// challenge in place of older ones by the same player, unless that player is blocked or this one.
/// A challenger who is not on the roster goes on the temporary list.
pub fn buddy_man_on_challenge_received(c: &mut Cpu, this: u64, challenge: &Challenge) -> R<u64> {
    const FRAME: u32 = 0xd0;
    const LENT_SLOT: u32 = 0x24;
    const CHALLENGER_SIZE: u64 = 0x40;
    const CHALLENGER_TAG: u64 = 0x0048_0ec0;
    const CHALLENGER_VTABLE: u64 = 0x0048_10e0;
    const ALLOC_FLAGS: u64 = 0x2000_0000;
    const EVENT_CHALLENGE: u32 = 0xec;
    const REMOVE_HEAD: u32 = 0x0026_2b58;
    const TEMPORARY_HEAD: u32 = 0x0026_2bb8;
    const STACK_TEXT: u32 = 0x10;
    /// Where the words on the caller's stack go.
    const STACK_WORDS: [(u32, u32); 6] = [
        (0x00, 0x20),
        (0x08, 0x24),
        (0x18, 0x2c),
        (0x20, 0x30),
        (0x28, 0x34),
        (0x30, 0x28),
    ];
    let name = challenge.name;
    let stacked = |c: &mut Cpu, at: u32| c.lw(challenge.stack.wrapping_add(at));
    request_frame(c, FRAME, |c, sp| {
        let lobby = lobby_manager(c);
        let own_name = c.lw((lobby as u32).wrapping_add(LOBBY_PERSONA));
        c.g[V0][0] = lobby;
        if call_wide(c, STRCASECMP, [own_name, name])? == 0 {
            return Ok(0);
        }
        while call_wide(c, BUDDY_MAN_HAS_CHALLENGER, [this, name])? != 0 {
            poll(c, REMOVE_HEAD);
            call_wide(c, BUDDY_MAN_REMOVE_CHALLENGER, [this, name])?;
        }
        let known = call_wide(c, BUDDY_MAN_FIND_ROSTER_ENTRY, [this, name])?;
        if known as i64 >= 0 {
            let blocked = call_wide(c, BUDDY_MAN_IS_BLOCKED_AT, [this, known])?;
            if blocked != 0 {
                return Ok(blocked);
            }
        } else if !add_temporary_entry(c, this, name, TEMPORARY_HEAD, 2)? {
            c.g[V0][0] = 2;
        }

        let args = [CHALLENGER_SIZE, CHALLENGER_TAG, ALLOC_FLAGS, 0];
        let challenger = call_wide(c, EA_MEM_ALLOC, args)?;
        let at = challenger as u32;
        c.sw(at.wrapping_add(0x3c), CHALLENGER_VTABLE);
        c.g[V0][0] = CHALLENGER_VTABLE;
        call_wide(c, CBXSTRING_CTOR_CSTR, [challenger, name])?;
        let text = stacked(c, STACK_TEXT);
        call_wide(c, CBXSTRING_CTOR_CSTR, [sx(at.wrapping_add(4)), text])?;
        for (to, word) in (at.wrapping_add(8)..).step_by(4).zip(challenge.words) {
            c.sw(to, word);
        }
        for (from, to) in STACK_WORDS {
            let word = stacked(c, from);
            c.sw(at.wrapping_add(to), word);
        }
        let vector = (this as u32).wrapping_add(BUDDY_CHALLENGERS);
        let slot = sp.wrapping_add(LENT_SLOT);
        let end = push_pointer(c, vector, challenger, slot, CHALLENGER_VECTOR_INSERT, |c| {
            stacked(c, 0x28)
        })?;
        let lobby = lobby_manager(c) as u32;
        c.g[V0][0] = end;
        post_buddy_event(c, lobby, EVENT_CHALLENGE)
    })
}

/// `void LobbyMan_SetupNetRace(void* peerSession, int ctrlId, int cancelFlag)` (0x259098): pick
/// the peer address (pending when active, current otherwise), resolve the BE interfaces,
/// record player 0's character id, publish the opponent and persona strings through the
/// network interface's virtual `submit`, and hand the lobby's arguments to
/// `cGameConnMan_connect`. Returns the whole `v0` of that last call.
pub fn lobby_man_setup_net_race(
    c: &mut Cpu,
    peer_full: u64,
    ctrl_full: u64,
    cancel_full: u64,
) -> R<u64> {
    let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN_NEG));
    let lobby_lo = lobby as u32;
    let active = c.lw(lobby_lo.wrapping_add(LOBBY_ACTIVE));
    let race = if active == 0 {
        c.lw(lobby_lo.wrapping_add(LOBBY_RACE_CURRENT))
    } else {
        c.lw(lobby_lo.wrapping_add(LOBBY_RACE_PENDING))
    };
    let be = call_lanes(c, BE_LIBRARY_GET_BE, &[])?;
    let player_iface = call_lanes(c, BE_GET_INTERFACE, &[be, 1])?;
    let app = c.lw(gp_sub(c, GP_APP_NEG));
    let app_be = c.lw((app as u32).wrapping_add(APP_BE));
    let net_iface = call_lanes(c, BE_GET_INTERFACE, &[app_be, 7])?;
    let char_id = call_lanes(c, BE_NEW_PLAYER_GET_CHAR, &[player_iface, 0])?;
    let lobby2 = c.lw(gp_sub(c, GP_LOBBY_MAN_NEG));
    wr32(c, BE_NETWORK_OPT_CHAR_ID, char_id as u32);
    let opponent = c.lw((lobby2 as u32).wrapping_add(LOBBY_OPPONENT));
    call_lanes(c, BE_SET_OPPONENT_NAME, &[net_iface, opponent])?;
    let lobby3 = c.lw(gp_sub(c, GP_LOBBY_MAN_NEG));
    let persona = c.lw((lobby3 as u32).wrapping_add(LOBBY_PERSONA));
    call_lanes(c, BE_SET_MY_NAME, &[net_iface, persona])?;
    let vtable = c.lw((net_iface as u32).wrapping_add(BE_INTERFACE_VTABLE));
    let delta = c.lh((vtable as u32).wrapping_add(8));
    let target = c.lw((vtable as u32).wrapping_add(0x0c)) as u32;
    let this_adj = sx((net_iface as u32).wrapping_add(delta as u32));
    call_lanes(c, target, &[this_adj])?;
    let active2 = c.lw(lobby_lo.wrapping_add(LOBBY_ACTIVE));
    call_lanes(
        c,
        GAME_CONN_MAN_CONNECT,
        &[peer_full, race, active2, ctrl_full, cancel_full],
    )
}

// --- LobbyMan_ForwardEventToUI. ----------------------------------------------------------------

/// `void LobbyMan_ForwardEventToUI(void* event)` (0x259230): when the front end exists, take
/// the top UI state from `mpUI`'s state stack and call its virtual `handleEvent(event->mType,
/// event)` (slot 24). Returns the old `v0` (0 when the front end is null, else the handler's
/// whole `v0`).
pub fn lobby_man_forward_event_to_ui(c: &mut Cpu, event_full: u64) -> R<u64> {
    let app = c.lw(gp_sub(c, GP_APP_NEG));
    let fe = c.lw((app as u32).wrapping_add(APP_REAL_FE));
    if fe == 0 {
        return Ok(0);
    }
    let mp_ui = c.lw((fe as u32).wrapping_add(FE_MP_UI));
    let stack = sx((mp_ui as u32).wrapping_add(UI_STATE_STACK));
    let top = call_lanes(c, UI_STATE_STACK_GET_TOP_STATE, &[stack])?;
    let vtable = c.lw((top as u32).wrapping_add(UI_STATE_VTABLE));
    let event_lo = event_full as u32;
    let type_word = c.lw(event_lo);
    let delta = c.lh((vtable as u32).wrapping_add(UI_STATE_HANDLE_EVENT_DELTA));
    let target_full = c.lw((vtable as u32).wrapping_add(UI_STATE_HANDLE_EVENT_FN));
    let target = target_full as u32;
    let this_adj = sx((top as u32).wrapping_add(delta as u32));
    call_lanes(
        c,
        target,
        &[this_adj as u64, type_word, event_full, target_full],
    )
}

// --- LobbyMan_NullLobbyCallback. ---------------------------------------------------------------

/// `void LobbyMan_NullLobbyCallback(void)` (0x259390): empty callback that returns at once and
/// leaves every register (including `v0`) untouched.
pub fn lobby_man_null_lobby_callback() {}

// --- LobbyMan_InitStringFields. ----------------------------------------------------------------

/// `void LobbyMan_InitStringFields(void* self)` (0x268890): point nine string fields (`+0..+0x10`,
/// then `+0x14..+0x20`) at the shared table pointer in `gp+0xda0`. Returns the whole incoming
/// `a0` in `v0`.
pub fn lobby_man_init_string_fields(c: &mut Cpu, this_full: u64) -> u64 {
    let table = c.lw(gp_add(c, STRING_FIELDS_TABLE_GP));
    let obj = this_full as u32;
    for i in 0..5u32 {
        wr32(c, obj.wrapping_add(4 * i), table as u32);
    }
    let mut at = obj.wrapping_add(STRING_FIELDS_FIRST_LOOP);
    let mut count: u32 = 3;
    loop {
        wr32(c, at, table as u32);
        count = count.wrapping_sub(1);
        let more = count != 0xffff_ffff;
        at = at.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0026_88b8);
            }
        } else {
            break;
        }
    }
    this_full
}

// --- BuddyMan_dtor. ----------------------------------------------------------------------------

/// `void BuddyMan_dtor(BuddyMan* self, int flags)` (0x2689b8): destroy the resource string,
/// release the challenger and message pointer buffers (delete a one-element buffer, free any
/// other non-null buffer), then delete `self` when `flags & 1`. Returns the whole `v0` (0 when
/// `flags & 1 == 0`, else the delete call's answer).
pub fn buddy_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_lanes(
        c,
        CBXSTRING_DTOR,
        &[sx(this.wrapping_add(BUDDY_RESOURCE)), 2],
    )?;
    // Challenger pointer buffer: begin at +0xbc, capacity at +0xc4.
    let range_a_begin = c.lw(this.wrapping_add(BUDDY_CHALLENGERS_BEGIN));
    if range_a_begin != 0 {
        let range_a_cap = c.lw(this.wrapping_add(BUDDY_CHALLENGERS_CAP));
        let len = vec_len_shift2(range_a_begin, range_a_cap);
        if len == 1 {
            call_lanes(c, BUILTIN_DELETE_3, &[range_a_begin])?;
        } else {
            call_lanes(c, EA_MEM_FREE, &[range_a_begin])?;
        }
    }
    // Message pointer buffer: begin at +0xac, capacity at +0xb4.
    let range_b_begin = c.lw(this.wrapping_add(BUDDY_MESSAGES_BEGIN));
    let range_b_cap = c.lw(this.wrapping_add(BUDDY_MESSAGES_CAP));
    let len_b = vec_len_shift2(range_b_begin, range_b_cap);
    if range_b_begin != 0 {
        if len_b == 1 {
            call_lanes(c, BUILTIN_DELETE_3, &[range_b_begin])?;
        } else {
            call_lanes(c, EA_MEM_FREE, &[range_b_begin])?;
        }
    }
    let tail = flags_full & 1;
    if tail == 0 {
        Ok(0)
    } else {
        call_lanes(c, BUILTIN_DELETE_3, &[this_full])
    }
}

// --- LobbyMan_OnUserStatsReply_Thunk. ---------------------------------------------------------

/// `void LobbyMan_OnUserStatsReply_Thunk(void* self, LobbyApiMsgT* msg, LobbyMan* lobbyMan)`
/// (0x268e50): functor thunk that calls `LobbyMan_handlePlayerInfoReply(lobbyMan + delta, msg)`,
/// forwarding the message in `a1`; delta is the member-pointer this-adjustment (`lh(0x4a31d0)`,
/// 0 in the ELF). Returns the handler's whole `v0`.
pub fn lobby_man_on_user_stats_reply_thunk(c: &mut Cpu, message: u64, lobby_man: u64) -> R<u64> {
    let adjusted = sx((lobby_man as u32).wrapping_add(HANDLE_PLAYER_INFO_ADJ));
    call_lanes(c, LOBBY_MAN_HANDLE_PLAYER_INFO_REPLY, &[adjusted, message])
}

// --- LobbyMan_GlobalCtors. ---------------------------------------------------------------------

/// `void LobbyMan_GlobalCtors(void)` (0x269ea0): run the unit's static initializer
/// (`func_00267468(1, 0xffff)`); returns its whole `v0`.
pub fn lobby_man_global_ctors(c: &mut Cpu) -> R<u64> {
    call_lanes(c, LOBBY_MAN_STATIC_INIT, &[1, 0xffff])
}

// --- Net_RpcAlloc / Net_RpcFree. ---------------------------------------------------------------

/// `void* Net_RpcAlloc(unsigned int size)` (0x256bb0): allocate an RPC block through
/// `operator new(size, "NetEvent"?, 0x20000000, 0)` at 0x480478; returns the allocator's whole
/// `v0`.
pub fn net_rpc_alloc(c: &mut Cpu, size_full: u64) -> R<u64> {
    call_lanes(
        c,
        OPERATOR_NEW_NAMED,
        &[size_full, 0x0048_0478, 0x2000_0000, 0],
    )
}

/// `void Net_RpcFree(void* block)` (0x256bd8): free the block through `cMemMan_free` unless it
/// is null. Returns `None` when no call was made (the old body leaves `v0` untouched) or the
/// callee's whole `v0`.
pub fn net_rpc_free(c: &mut Cpu, block_full: u64) -> R<Option<u64>> {
    if block_full != 0 {
        Ok(Some(call_lanes(c, EA_MEM_FREE, &[block_full])?))
    } else {
        Ok(None)
    }
}

// --- Net_GetConnManager / Net_GetGameSetup. ----------------------------------------------------

/// `cConnMan* Net_GetConnManager(void)` (0x2591b8): `&SSXApp->RealFE->mConnMan` at `+0xb5ab0`.
pub fn net_get_conn_manager(c: &mut Cpu) -> u32 {
    let app = c.lw(gp_sub(c, GP_APP_NEG));
    let real_fe = c.lw((app as u32).wrapping_add(APP_REAL_FE));
    (real_fe as u32).wrapping_add(0x000b_5ab0)
}

/// `cGameConnMan* Net_GetGameSetup(void)` (0x2591d0): `&SSXApp->RealFE->mGameConnMan` at
/// `+0xb5abc`.
pub fn net_get_game_setup(c: &mut Cpu) -> u32 {
    let app = c.lw(gp_sub(c, GP_APP_NEG));
    let real_fe = c.lw((app as u32).wrapping_add(APP_REAL_FE));
    (real_fe as u32).wrapping_add(0x000b_5abc)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_man_remove_temp_entry_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if buddy_man_remove_temp_entry_at(c, arg64(c, 0), arg64(c, 1)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_man_count_messages_from_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_count_messages_from_at(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_has_pending_challenge_from(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_has_pending_challenge_from(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_on_challenge_received(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let challenge = Challenge {
        name: arg64(c, 1),
        words: std::array::from_fn(|i| arg64(c, 2 + i)),
        stack: c.g[SP][0] as u32,
    };
    let r = buddy_man_on_challenge_received(c, arg64(c, 0), &challenge);
    done_u64(c, ra, r);
}

fn a_lobby_man_setup_net_race(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_setup_net_race(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_forward_event_to_ui(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_forward_event_to_ui(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_null_lobby_callback(c: &mut Cpu) {
    lobby_man_null_lobby_callback();
    ret(c);
}

fn a_lobby_man_init_string_fields(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_man_init_string_fields(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_buddy_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_user_stats_reply_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_user_stats_reply_thunk(c, arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_global_ctors(c);
    done_u64(c, ra, r);
}

fn a_net_rpc_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_rpc_alloc(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_net_rpc_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    match net_rpc_free(c, arg64(c, 0)) {
        Ok(Some(v)) => {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Ok(None) => {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Err(_) => {}
    }
}

fn a_net_get_conn_manager(c: &mut Cpu) {
    let v = net_get_conn_manager(c);
    set_ret(c, v);
    ret(c);
}

fn a_net_get_game_setup(c: &mut Cpu) {
    let v = net_get_game_setup(c);
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_2af0,
        a_buddy_man_on_challenge_received,
        "BuddyMan_OnChallengeReceived",
    ),
    (
        0x0026_2ec0,
        a_buddy_man_remove_temp_entry_at,
        "BuddyMan_RemoveTempEntryAt",
    ),
    (
        0x0026_2950,
        a_buddy_man_count_messages_from_at,
        "BuddyMan_CountMessagesFromAt",
    ),
    (
        0x0026_2ab0,
        a_buddy_man_has_pending_challenge_from,
        "BuddyMan_HasPendingChallengeFrom",
    ),
    (
        0x0025_9098,
        a_lobby_man_setup_net_race,
        "LobbyMan_SetupNetRace",
    ),
    (
        0x0025_9230,
        a_lobby_man_forward_event_to_ui,
        "LobbyMan_ForwardEventToUI",
    ),
    (
        0x0025_9390,
        a_lobby_man_null_lobby_callback,
        "LobbyMan_NullLobbyCallback",
    ),
    (
        0x0026_8890,
        a_lobby_man_init_string_fields,
        "LobbyMan_InitStringFields",
    ),
    (0x0026_89b8, a_buddy_man_dtor, "BuddyMan_dtor"),
    (
        0x0026_8e50,
        a_lobby_man_on_user_stats_reply_thunk,
        "LobbyMan_OnUserStatsReply_Thunk",
    ),
    (
        0x0026_9ea0,
        a_lobby_man_global_ctors,
        "LobbyMan_GlobalCtors",
    ),
    (0x0025_6bb0, a_net_rpc_alloc, "Net_RpcAlloc"),
    (0x0025_6bd8, a_net_rpc_free, "Net_RpcFree"),
    (0x0025_91b8, a_net_get_conn_manager, "Net_GetConnManager"),
    (0x0025_91d0, a_net_get_game_setup, "Net_GetGameSetup"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_24`).
    const GATE: u32 = DATA + 0x2a60;
    const MAGIC: u32 = 0x5e21_0037;

    // Journal and fixture words: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x11000;

    // CFG fields (u64 fields 8-byte aligned).
    const CFG_ROSTER_RET: u32 = 0x00;
    const CFG_GETMSG: u32 = 0x08; // 4 x u64
    const CFG_STRCMP_CNT: u32 = 0x30;
    const CFG_STRCMP_RES: u32 = 0x38; // 4 x u64
    const CFG_BE_RET: u32 = 0x88;
    const CFG_IFACE_CNT: u32 = 0x90;
    const CFG_IFACE_RET: u32 = 0x98; // 2 x u64
    const CFG_CHAR_RET: u32 = 0xa8;
    const CFG_SUBMIT_RET: u32 = 0xb0;
    const CFG_CONNECT_RET: u32 = 0xb8;
    const CFG_TOP_RET: u32 = 0xc0;
    const CFG_HANDLE_EVENT_RET: u32 = 0xc8;
    const CFG_DTOR_RET: u32 = 0xd0;
    const CFG_FREE_RET: u32 = 0xd8;
    const CFG_DELETE_RET: u32 = 0xe0;
    const CFG_REPLY_RET: u32 = 0xe8;
    const CFG_CTOR_RET: u32 = 0xf0;
    const CFG_ALLOC_RET: u32 = 0xf8;
    const CFG_IS_TEMP: u32 = 0x100;
    const CFG_HAS_MESSAGE: u32 = 0x108;
    const CFG_MESSAGE_COUNT: u32 = 0x110;
    const CFG_HAS_CHALLENGER: u32 = 0x118;
    const CFG_FIND_INDEX: u32 = 0x120;
    const CFG_CASECMP_COUNT: u32 = 0x130;
    const CFG_CASECMP_MASK: u32 = 0x134;
    /// Nonzero: the string destructor runs its real body.
    const CFG_REAL_STR: u32 = 0x138;

    const J_CONNECT_T0: u32 = JOURNAL;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn cfg32(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn full_word(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.g[V1][0] = 0;
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..(0x180 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x40 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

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
        fake_get_roster_entry s07 OVERRIDE_002625C8 f_002625c8__generated |c| {
            let v = cfg64(c, CFG_ROSTER_RET);
            answer(c, v)
        };
        fake_get_message s07 OVERRIDE_00263630 f_00263630__generated |c| {
            let idx = c.g[A1][0] as u32;
            let v = cfg64(c, CFG_GETMSG + 8 * (idx % 4));
            answer(c, v)
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let n = cfg32(c, CFG_STRCMP_CNT);
            c.bus.write32(CFG + CFG_STRCMP_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_STRCMP_RES + 8 * (n % 4));
            answer(c, v)
        };
        fake_be_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = cfg64(c, CFG_BE_RET);
            answer(c, v)
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let n = cfg32(c, CFG_IFACE_CNT);
            c.bus.write32(CFG + CFG_IFACE_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_IFACE_RET + 8 * (n % 2));
            answer(c, v)
        };
        fake_be_get_char s01 OVERRIDE_00147488 f_00147488__generated |c| {
            let v = cfg64(c, CFG_CHAR_RET);
            answer(c, v)
        };
        fake_be_set_opponent s01 OVERRIDE_0014EBB8 f_0014ebb8__generated |c| {
            answer(c, 0)
        };
        fake_be_set_my_name s01 OVERRIDE_0014EBD8 f_0014ebd8__generated |c| {
            answer(c, 0)
        };
        fake_be_submit s01 OVERRIDE_0014E130 f_0014e130__generated |c| {
            let v = cfg64(c, CFG_SUBMIT_RET);
            answer(c, v)
        };
        fake_game_conn_connect s07 OVERRIDE_002639E0 f_002639e0__generated |c| {
            c.bus.write64(J_CONNECT_T0, c.g[T0][0]);
            let v = cfg64(c, CFG_CONNECT_RET);
            answer(c, v)
        };
        fake_ui_get_top_state s13 OVERRIDE_0039FAE8 f_0039fae8__generated |c| {
            let v = cfg64(c, CFG_TOP_RET);
            answer(c, v)
        };
        fake_ui_handle_event s13 OVERRIDE_003A5B40 f_003a5b40__generated |c| {
            let v = cfg64(c, CFG_HANDLE_EVENT_RET);
            answer(c, v)
        };
        fake_cbxstring_dtor s10 OVERRIDE_00318260 f_00318260__generated |c| {
            if cfg32(c, CFG_REAL_STR) != 0 {
                return fall_back(c, prev_cell(fake_cbxstring_dtor), ssx3_ee::s10::f_00318260__generated);
            }
            let v = cfg64(c, CFG_DTOR_RET);
            answer(c, v)
        };
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let v = cfg64(c, CFG_DELETE_RET);
            answer(c, v)
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            let v = cfg64(c, CFG_FREE_RET);
            answer(c, v)
        };
        fake_reply_handler s06 OVERRIDE_0025EB00 f_0025eb00__generated |c| {
            let v = cfg64(c, CFG_REPLY_RET);
            answer(c, v)
        };
        fake_static_init s07 OVERRIDE_00267468 f_00267468__generated |c| {
            let v = cfg64(c, CFG_CTOR_RET);
            answer(c, v)
        };
        fake_operator_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let v = cfg64(c, CFG_ALLOC_RET);
            answer(c, v)
        };
        fake_is_temp_at s07 OVERRIDE_00262400 f_00262400__generated |c| {
            let v = cfg64(c, CFG_IS_TEMP);
            answer(c, v)
        };
        fake_has_message_from s07 OVERRIDE_00262A38 f_00262a38__generated |c| {
            let v = cfg64(c, CFG_HAS_MESSAGE);
            answer(c, v)
        };
        fake_get_message_count s07 OVERRIDE_00262938 f_00262938__generated |c| {
            let v = cfg64(c, CFG_MESSAGE_COUNT);
            answer(c, v)
        };
        fake_delete_message_at s07 OVERRIDE_002635A8 f_002635a8__generated |c| answer(c, 0);
        fake_has_challenger s07 OVERRIDE_00263128 f_00263128__generated |c| {
            let v = cfg64(c, CFG_HAS_CHALLENGER);
            answer(c, v)
        };
        fake_send_decline s06 OVERRIDE_0025FC28 f_0025fc28__generated |c| answer(c, 0);
        fake_find_challenger_index s07 OVERRIDE_00262E20 f_00262e20__generated |c| {
            let v = cfg64(c, CFG_FIND_INDEX);
            answer(c, v)
        };
        fake_buddy_api_del s14 OVERRIDE_003F11F8 f_003f11f8__generated |c| answer(c, 0);
        fake_mem_move s15 OVERRIDE_0041610C f_0041610c__generated |c| answer(c, 0);
        fake_strcasecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| {
            let n = cfg32(c, CFG_CASECMP_COUNT);
            c.bus.write32(CFG + CFG_CASECMP_COUNT, n.wrapping_add(1));
            let hit = (cfg32(c, CFG_CASECMP_MASK) >> (n % 32)) & 1;
            answer(c, if hit != 0 { 0 } else { 7 })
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

    fn run_case(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    // --- BuddyMan_RemoveTempEntryAt. ----------------------------------------------------------
    // Branches: IsTempAt zero (also a nonzero answer whose low word is zero: whole-64 test) ->
    // return; GetRosterEntry null -> return; a name (empty text: shared empty string; two texts:
    // new buffer, copy, free): Del call, no message from it / messages from it with 0..4 messages
    // (null GetMessage answers, strcasecmp hits and misses, DeleteMessageAt), no challenger /
    // challenger declined with the found index at the first, middle and last slot (memmove of the
    // tail, or none for the last) and the vector end moved down. The temporary's constructor and
    // destructor entries are dropped from the old call list (the typed side runs the bx cores;
    // their callees run on both). The event delivery in the message loop is not due at 60 Hz.

    fn remove_temp_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0031_82d8 | 0x0031_8260 | 0x0031_8040 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    #[test]
    fn buddy_man_remove_temp_entry_at_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s07::f_00262ec0__generated,
            a_buddy_man_remove_temp_entry_at,
            192,
            &|c, seed| {
                const OBJ: u32 = DATA + 0x20000;
                const MSG_BASE: u32 = DATA + 0x20200;
                const NAME: u32 = DATA + 0x20400;
                const CH_ARR: u32 = DATA + 0x20600;
                const ALLOC: u32 = DATA + 0x21000;
                let mut r = prepare(c, seed, 0x0026_2ec0);
                fill(c, &mut r, OBJ, 0x120 / 4);
                fill(c, &mut r, MSG_BASE, 0x100 / 4);
                fill(c, &mut r, CH_ARR, 0x40 / 4);
                put32(c, GAME_GP.wrapping_add(0xda0), 0x0048_dcd4);
                put64(c, CFG + CFG_ALLOC_RET, sx(ALLOC));
                put32(c, CFG + CFG_REAL_STR, 1);
                let is_temp = match seed % 8 {
                    0 => 0u64,
                    1 => 0x1_0000_0000,
                    2 => 1,
                    _ => 1,
                };
                put64(c, CFG + CFG_IS_TEMP, is_temp);
                let roster = match (seed / 8) % 6 {
                    0 => 0u64,
                    1 => NAME as u64,
                    2 => sx(NAME),
                    3 => 0x0000_0002_0000_0000u64 | NAME as u64,
                    _ => NAME as u64,
                };
                put64(c, CFG + CFG_ROSTER_RET, roster);
                let text: &[u8] = if (seed / 48) % 2 == 0 {
                    b"\0"
                } else {
                    b"rider\0"
                };
                for (i, b) in text.iter().enumerate() {
                    c.bus.write8(NAME + i as u32, *b);
                }
                put64(
                    c,
                    CFG + CFG_HAS_MESSAGE,
                    [0u64, 1, 0x1_0000_0000][(seed / 3 % 3) as usize],
                );
                let count = (seed / 5) % 5;
                put64(c, CFG + CFG_MESSAGE_COUNT, count as u64);
                for i in 0..4u32 {
                    let addr = MSG_BASE as u64 + 0x40 * i as u64;
                    let ans = if (seed / 7 + i) % 3 == 0 { 0 } else { addr };
                    put64(c, CFG + CFG_GETMSG + 8 * i, ans);
                }
                put32(c, CFG + CFG_CASECMP_MASK, r.next_u32());
                let has_challenger = [0u64, 1, 0x1_0000_0000][(seed / 11 % 3) as usize];
                put64(c, CFG + CFG_HAS_CHALLENGER, has_challenger);
                let n = 1 + (seed / 2) % 4;
                put32(c, OBJ + BUDDY_CHALLENGERS_BEGIN, CH_ARR);
                put32(c, OBJ + BUDDY_CHALLENGERS_FINISH, CH_ARR + 4 * n);
                put64(c, CFG + CFG_FIND_INDEX, ((seed / 13) % n) as u64);
                put32(c, OBJ + 0xc8, 0x0030_0000 + 16 * seed);
                let this_full = match seed % 4 {
                    0 => OBJ as u64,
                    1 => 0x1234_5678_0000_0000u64 | OBJ as u64,
                    2 => sx(OBJ),
                    _ => OBJ as u64,
                };
                c.g[A0][0] = this_full;
                c.g[A1][0] = seed as u64 | if seed % 5 == 0 { 0x7_0000_0000 } else { 0 };
                put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN_NEG), OBJ + 0x300);
                arm(c);
            },
            remove_temp_map,
            &[],
        );
    }

    // --- BuddyMan_CountMessagesFromAt. --------------------------------------------------------
    // Branches: GetRosterEntry null -> -1 and non-null (canonical/high-garbage); message count 0
    // (loop skipped), 1..3 with GetMessage returning null and non-null pointers (including a
    // high-word-only pointer), strcmp returning 0, 1, high-word-only nonzero and 0xffff_ffff__
    // (whole-64 zero test), sender words with the sign bit set, noncanonical this/index lanes
    // passed to GetRosterEntry and whole-64 pointer lanes to strcmp. The event back-edge
    // delivery in the loop is not exercised by the 60 Hz fixtures.

    pair!(
        old_count_messages,
        new_count_messages,
        ssx3_ee::s07::f_00262950__generated,
        a_buddy_man_count_messages_from_at
    );

    #[test]
    fn buddy_man_count_messages_from_at_boundary() {
        run_case(
            old_count_messages,
            new_count_messages,
            0x0026_2950,
            64,
            &|c, r, seed| {
                const OBJ: u32 = DATA + 0x20000;
                const MSGS: u32 = DATA + 0x20100;
                const MSG_BASE: u32 = DATA + 0x20200;
                const ROSTER: u32 = DATA + 0x20800;
                fill(c, r, OBJ, 0x120 / 4);
                fill(c, r, MSGS, 0x40 / 4);
                fill(c, r, MSG_BASE, 0x100 / 4);
                let count = seed % 4;
                put32(c, OBJ + BUDDY_MESSAGES_BEGIN, MSGS);
                put32(c, OBJ + BUDDY_MESSAGES_END, MSGS + 4 * count);
                for i in 0..4u32 {
                    let addr = MSG_BASE as u64 + 0x40 * i as u64;
                    let ans = match ((seed / 4) + i) % 4 {
                        0 => 0u64,
                        1 => addr,
                        2 => 0x0000_0001_0000_0000u64 | addr,
                        _ => addr,
                    };
                    put64(c, CFG + CFG_GETMSG + 8 * i, ans);
                    let sender = match ((seed / 3) + i) % 4 {
                        0 => 0x8000_1234u32,
                        1 => ROSTER.wrapping_add(4 * i),
                        2 => 0u32,
                        _ => 0x7fff_fffc,
                    };
                    put32(c, MSG_BASE + 0x40 * i, sender);
                }
                for i in 0..4u32 {
                    let res = match (seed + i) % 4 {
                        0 => 0u64,
                        1 => 1u64,
                        2 => 0x0000_0001_0000_0000u64,
                        _ => 0xffff_ffff_ffff_ffffu64,
                    };
                    put64(c, CFG + CFG_STRCMP_RES + 8 * i, res);
                }
                put32(c, CFG + CFG_STRCMP_CNT, 0);
                let roster = match seed % 6 {
                    0 => 0u64,
                    1 => ROSTER as u64,
                    2 => 0x0000_0002_0000_0000u64 | ROSTER as u64,
                    3 => sx(ROSTER),
                    _ => ((r.next_u32() as u64) << 32) | ROSTER as u64,
                };
                put64(c, CFG + CFG_ROSTER_RET, roster);
                let this_full = match seed % 4 {
                    0 => OBJ as u64,
                    1 => 0x1234_5678_0000_0000u64 | OBJ as u64,
                    2 => sx(OBJ),
                    _ => full_word(r) & !0xffff_ffff | OBJ as u64,
                };
                let idx_full = match seed % 3 {
                    0 => seed as u64,
                    1 => ((r.next_u32() as u64) << 32) | seed as u64,
                    _ => sx(seed.wrapping_mul(0x0101_0101) | 0x8000_0000),
                };
                c.g[A0][0] = this_full;
                c.g[A1][0] = idx_full;
                c.g[A2][0] = full_word(r);
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- BuddyMan_HasPendingChallengeFrom. ----------------------------------------------------
    // Branches: empty vector (begin == end, zero and equal nonzero words) -> 0 without a call;
    // non-empty vector -> *nameStr, first message pointer and its sender word (sign-extended
    // halves), strcmp call and return 1; strcmp answer zero/nonzero ignored; noncanonical
    // this/namePtr lanes.

    pair!(
        old_pending_challenge,
        new_pending_challenge,
        ssx3_ee::s07::f_00262ab0__generated,
        a_buddy_man_has_pending_challenge_from
    );

    #[test]
    fn buddy_man_has_pending_challenge_from_boundary() {
        run_case(
            old_pending_challenge,
            new_pending_challenge,
            0x0026_2ab0,
            32,
            &|c, r, seed| {
                const OBJ: u32 = DATA + 0x20000;
                const MSGS: u32 = DATA + 0x20100;
                const MSG_OBJ: u32 = DATA + 0x20200;
                const NAMEPTR: u32 = DATA + 0x20300;
                fill(c, r, OBJ, 0x120 / 4);
                fill(c, r, MSGS, 0x40 / 4);
                fill(c, r, MSG_OBJ, 0x40 / 4);
                let empty = seed % 2 == 0;
                let (begin, end) = if empty {
                    if seed % 4 == 0 {
                        (0u32, 0u32)
                    } else {
                        (MSGS, MSGS)
                    }
                } else {
                    (MSGS, MSGS + 4)
                };
                put32(c, OBJ + BUDDY_MESSAGES_BEGIN, begin);
                put32(c, OBJ + BUDDY_MESSAGES_END, end);
                put32(c, MSGS, MSG_OBJ);
                let sender = match seed % 4 {
                    0 => 0x8000_1234u32,
                    1 => MSG_OBJ,
                    2 => 0u32,
                    _ => 0x7fff_fffc,
                };
                put32(c, MSG_OBJ, sender);
                let name = match (seed / 2) % 4 {
                    0 => 0x8000_5678u32,
                    1 => NAMEPTR + 0x10,
                    2 => 0u32,
                    _ => 0x7fff_fff8,
                };
                put32(c, NAMEPTR, name);
                let cmp_ret = match seed % 4 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 0x0000_0001_0000_0000u64,
                    _ => 0xffff_ffff_ffff_ffffu64,
                };
                for i in 0..4u32 {
                    put64(c, CFG + CFG_STRCMP_RES + 8 * i, cmp_ret);
                }
                put32(c, CFG + CFG_STRCMP_CNT, 0);
                let this_full = match seed % 3 {
                    0 => OBJ as u64,
                    1 => 0x1234_5678_0000_0000u64 | OBJ as u64,
                    _ => sx(OBJ),
                };
                let name_ptr_full = match seed % 3 {
                    0 => NAMEPTR as u64,
                    1 => 0x5678_1234_0000_0000u64 | NAMEPTR as u64,
                    _ => sx(NAMEPTR),
                };
                c.g[A0][0] = this_full;
                c.g[A1][0] = name_ptr_full;
                c.g[A2][0] = full_word(r);
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- LobbyMan_SetupNetRace. ---------------------------------------------------------------
    // Branches: lobby active flag zero -> current addr, nonzero -> pending addr; both BE
    // interface lookups (with whole-64-bit instance answers and the app->BE pointer);
    // getPlayerCharID stored low-word into 0x534e58 (with high garbage in the answer);
    // opponent/persona name pointers; the virtual submit call with positive/zero/negative vtable
    // deltas (noncanonical interface pointer); final cGameConnMan_connect with noncanonical
    // incoming peer/ctrl/cancel lanes, the selected race id, and cancelFlag journaled from t0.

    pair!(
        old_setup_net_race,
        new_setup_net_race,
        ssx3_ee::s06::f_00259098__generated,
        a_lobby_man_setup_net_race
    );

    #[test]
    fn lobby_man_setup_net_race_boundary() {
        run_case(
            old_setup_net_race,
            new_setup_net_race,
            0x0025_9098,
            24,
            &|c, r, seed| {
                const LOBBY: u32 = DATA + 0x20000;
                const APP: u32 = DATA + 0x20400;
                const IFACE1: u32 = DATA + 0x20800;
                const IFACE7: u32 = DATA + 0x20c00;
                const VT: u32 = DATA + 0x21000;
                fill(c, r, LOBBY, 0x100 / 4);
                fill(c, r, APP, 0x100 / 4);
                fill(c, r, IFACE1, 0x40 / 4);
                fill(c, r, IFACE7, 0x40 / 4);
                fill(c, r, VT, 0x20 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN_NEG), LOBBY);
                put32(c, GAME_GP.wrapping_sub(GP_APP_NEG), APP);
                put32(c, APP + APP_BE, DATA + 0x21400);
                let active = match (seed / 2) % 4 {
                    0 => 1u32,
                    1 => 0x8000_0000u32,
                    2 => 0xdead_beefu32,
                    _ => 0xffff_ffffu32,
                };
                put32(
                    c,
                    LOBBY + LOBBY_ACTIVE,
                    if seed % 2 == 0 { 0 } else { active },
                );
                let current = match seed % 5 {
                    0 => 0u32,
                    1 => 1u32,
                    2 => 0x8000_0000u32,
                    3 => 0xffff_ffffu32,
                    _ => r.next_u32(),
                };
                let pending = match (seed / 3) % 5 {
                    0 => 0u32,
                    1 => 7u32,
                    2 => 0x8000_0001u32,
                    3 => 0x7fff_ffffu32,
                    _ => r.next_u32(),
                };
                put32(c, LOBBY + LOBBY_RACE_CURRENT, current);
                put32(c, LOBBY + LOBBY_RACE_PENDING, pending);
                put32(c, LOBBY + LOBBY_OPPONENT, DATA + 0x22000);
                put32(c, LOBBY + LOBBY_PERSONA, DATA + 0x22100);
                put32(c, IFACE7 + 0x0c, VT);
                let delta: i16 = match seed % 3 {
                    0 => -0x10,
                    1 => 0,
                    _ => 8,
                };
                put16(c, VT + 8, delta as u16);
                put32(c, VT + 0x0c, 0x0014_e130);
                put64(
                    c,
                    CFG + CFG_BE_RET,
                    0x1234_5678_0000_00beu64 ^ ((seed as u64) << 40),
                );
                put64(
                    c,
                    CFG + CFG_IFACE_RET,
                    0x2345_6789_0000_0000u64 | IFACE1 as u64,
                );
                put64(
                    c,
                    CFG + CFG_IFACE_RET + 8,
                    0x3456_789a_0000_0000u64 | IFACE7 as u64,
                );
                put64(
                    c,
                    CFG + CFG_CHAR_RET,
                    0x0000_0003_0000_005eu64 | ((seed as u64 & 0xff) << 8),
                );
                put64(
                    c,
                    CFG + CFG_SUBMIT_RET,
                    0x0000_0004_0000_0000u64 | seed as u64,
                );
                put64(
                    c,
                    CFG + CFG_CONNECT_RET,
                    0xfeed_beef_1234_5678u64 ^ ((seed as u64) << 16),
                );
                put32(c, CFG + CFG_IFACE_CNT, 0);
                put32(c, BE_NETWORK_OPT_CHAR_ID, 0xdead_beef);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | 0x0000_1100u64 | (seed as u64 & 0x3f);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | 0x0000_2200u64 | (seed as u64 & 0x3f);
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | 0x0000_3300u64 | (seed as u64 & 0x3f);
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- LobbyMan_ForwardEventToUI. -----------------------------------------------------------
    // Branches: front end null -> 0 without a call; non-null -> getTopState with the computed
    // state-stack pointer, cUIState handleEvent (slot 24) with noncanonical top-state pointer,
    // event type word with the sign bit set, whole event pointer and the function pointer left
    // in a3; positive/zero/negative vtable deltas.

    pair!(
        old_forward_event,
        new_forward_event,
        ssx3_ee::s06::f_00259230__generated,
        a_lobby_man_forward_event_to_ui
    );

    #[test]
    fn lobby_man_forward_event_to_ui_boundary() {
        run_case(
            old_forward_event,
            new_forward_event,
            0x0025_9230,
            32,
            &|c, r, seed| {
                const APP: u32 = DATA + 0x20000;
                const UI: u32 = DATA + 0x20200;
                const HOLDER: u32 = DATA + 0x20400;
                const TOP: u32 = DATA + 0x20800;
                const VT: u32 = DATA + 0x20c00;
                const EVENT: u32 = DATA + 0x21000;
                fill(c, r, APP, 0x100 / 4);
                fill(c, r, UI, 0x40 / 4);
                fill(c, r, HOLDER, 0x40 / 4);
                fill(c, r, TOP, 0x40 / 4);
                fill(c, r, VT, 0x100 / 4);
                fill(c, r, EVENT, 0x40 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_APP_NEG), APP);
                put32(c, APP + APP_REAL_FE, if seed % 4 == 0 { 0 } else { UI });
                put32(c, UI + 0x0c, HOLDER);
                put32(c, TOP + UI_STATE_VTABLE, VT);
                let delta: i16 = match seed % 3 {
                    0 => -0x10,
                    1 => 0,
                    _ => 8,
                };
                put16(c, VT + UI_STATE_HANDLE_EVENT_DELTA, delta as u16);
                put32(c, VT + UI_STATE_HANDLE_EVENT_FN, 0x003a_5b40);
                let event_type = match seed % 4 {
                    0 => 0u32,
                    1 => 0x8000_0001u32,
                    2 => 0xffff_ffffu32,
                    _ => r.next_u32(),
                };
                put32(c, EVENT, event_type);
                let top_full = match seed % 4 {
                    0 => TOP as u64,
                    1 => 0x1234_5678_0000_0000u64 | TOP as u64,
                    2 => 0xffff_ffff_0000_0000u64 | TOP as u64,
                    _ => full_word(r) & !0xffff_ffff | TOP as u64,
                };
                put64(c, CFG + CFG_TOP_RET, top_full);
                put64(
                    c,
                    CFG + CFG_HANDLE_EVENT_RET,
                    0xabcd_ef01_2345_6789u64 ^ ((seed as u64) << 12),
                );
                let event_full = match seed % 3 {
                    0 => EVENT as u64,
                    1 => 0x5678_1234_0000_0000u64 | EVENT as u64,
                    _ => sx(EVENT),
                };
                c.g[A0][0] = event_full;
                c.g[A1][0] = full_word(r);
                c.g[A2][0] = full_word(r);
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- LobbyMan_NullLobbyCallback. ----------------------------------------------------------
    // Branches: straight-line return; leaves v0 (noncanonical incoming) untouched and makes no
    // calls.

    pair!(
        old_null_callback,
        new_null_callback,
        ssx3_ee::s06::f_00259390__generated,
        a_lobby_man_null_lobby_callback
    );

    #[test]
    fn lobby_man_null_lobby_callback_boundary() {
        fakes::boundary_mapped(
            old_null_callback,
            new_null_callback,
            8,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x259390, 0);
                c.pc = 0x0025_9390;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                c.g[V0][0] = match seed % 3 {
                    0 => 0,
                    1 => 0xfeed_beef_1234_5678u64,
                    _ => full_word(&mut r),
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LobbyMan_InitStringFields. -----------------------------------------------------------
    // Branches: the nine stores (five from +0, four from +0x14..+0x20 via the loop back-edge);
    // table word zero, sign-bit set, all ones and random; noncanonical incoming object pointer
    // returned whole in v0; remaining object words untouched. No calls.

    pair!(
        old_init_string_fields,
        new_init_string_fields,
        ssx3_ee::s07::f_00268890__generated,
        a_lobby_man_init_string_fields
    );

    #[test]
    fn lobby_man_init_string_fields_boundary() {
        fakes::boundary_mapped(
            old_init_string_fields,
            new_init_string_fields,
            12,
            &|c, seed| {
                const OBJ: u32 = DATA + 0x20000;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x268890, 0);
                c.pc = 0x0026_8890;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                let table = match seed % 4 {
                    0 => 0u32,
                    1 => 0x8000_1234u32,
                    2 => 0xffff_ffffu32,
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP.wrapping_add(STRING_FIELDS_TABLE_GP), table);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = match seed % 3 {
                    0 => OBJ as u64,
                    1 => 0x1234_5678_0000_0000u64 | OBJ as u64,
                    _ => sx(OBJ),
                };
                c.g[A1][0] = full_word(&mut r);
                c.g[A2][0] = full_word(&mut r);
                c.g[A3][0] = full_word(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BuddyMan_dtor. -----------------------------------------------------------------------
    // Branches: each of the two pointer ranges is skipped (begin word 0), deleted (begin != 0
    // and length >> 2 == 1), freed (begin != 0 and length != 1, including length 0 and negative
    // low-word differences), with positive and sign-bit-set begin words; flags bit 0 clear
    // (returns 0) and set (deletes self and returns the delete answer whole); noncanonical self
    // lane passed to the final delete.

    pair!(
        old_dtor,
        new_dtor,
        ssx3_ee::s07::f_002689b8__generated,
        a_buddy_man_dtor
    );

    #[test]
    fn buddy_man_dtor_boundary() {
        run_case(old_dtor, new_dtor, 0x0026_89b8, 80, &|c, r, seed| {
            const SELF: u32 = DATA + 0x20000;
            fill(c, r, SELF, 0x100 / 4);
            let range = |case: u32| -> (u32, u32) {
                match case {
                    0 => (0, 0x1234_5678),
                    1 => (0x8010_0000, 0x8010_0004),
                    2 => (0x0040_1000, 0x0040_1010),
                    3 => (0x0040_2000, 0x0040_2000),
                    _ => (0x0040_3000, 0x0040_2ffc),
                }
            };
            let (a_begin, a_cap) = range(seed % 5);
            let (b_begin, b_cap) = range((seed / 5) % 5);
            put32(c, SELF + BUDDY_CHALLENGERS_BEGIN, a_begin);
            put32(c, SELF + BUDDY_CHALLENGERS_CAP, a_cap);
            put32(c, SELF + BUDDY_MESSAGES_BEGIN, b_begin);
            put32(c, SELF + BUDDY_MESSAGES_CAP, b_cap);
            put64(c, CFG + CFG_DTOR_RET, 0x1111_2222_3333_4444u64);
            put64(
                c,
                CFG + CFG_FREE_RET,
                0x5555_6666_7777_8888u64 ^ ((seed as u64) << 8),
            );
            put64(
                c,
                CFG + CFG_DELETE_RET,
                0xabcd_ef01_2345_6789u64 ^ ((seed as u64) << 16),
            );
            let flags_full = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => 0x1234_5678_0000_0000u64,
                _ => 0xffff_ffff_ffff_ffffu64,
            };
            let this_full = match seed % 3 {
                0 => SELF as u64,
                1 => 0x1234_5678_0000_0000u64 | SELF as u64,
                _ => sx(SELF),
            };
            c.g[A0][0] = this_full;
            c.g[A1][0] = flags_full;
            c.g[A2][0] = full_word(r);
            c.g[A3][0] = full_word(r);
        });
    }

    // --- LobbyMan_OnUserStatsReply_Thunk. -----------------------------------------------------
    // Branches: straight-line functor thunk; message forwarded whole in a1 (zero, canonical,
    // noncanonical), lobbyMan adjusted in low word and sign-extended in a0 (zero, sign-bit-set
    // wraparound, noncanonical high word discarded); returns the handler answer whole.

    pair!(
        old_reply_thunk,
        new_reply_thunk,
        ssx3_ee::s07::f_00268e50__generated,
        a_lobby_man_on_user_stats_reply_thunk
    );

    #[test]
    fn lobby_man_on_user_stats_reply_thunk_boundary() {
        run_case(
            old_reply_thunk,
            new_reply_thunk,
            0x0026_8e50,
            16,
            &|c, r, seed| {
                put16(c, 0x004a_31d0, 0);
                put64(
                    c,
                    CFG + CFG_REPLY_RET,
                    0x7777_8888_9999_aaaau64 ^ ((seed as u64) << 8),
                );
                let message = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0003_0000_1000u64,
                    2 => sx(0x8000_2000),
                    _ => full_word(r),
                };
                let lobby = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0002_0000_3000u64,
                    2 => 0xffff_ffff_ffff_fff0u64,
                    _ => full_word(r),
                };
                c.g[A0][0] = full_word(r);
                c.g[A1][0] = message;
                c.g[A2][0] = lobby;
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- LobbyMan_GlobalCtors. ----------------------------------------------------------------
    // Branches: straight-line static initializer call with a0=1, a1=0xffff; returns the callee's
    // whole v0.

    pair!(
        old_global_ctors,
        new_global_ctors,
        ssx3_ee::s07::f_00269ea0__generated,
        a_lobby_man_global_ctors
    );

    #[test]
    fn lobby_man_global_ctors_boundary() {
        run_case(
            old_global_ctors,
            new_global_ctors,
            0x0026_9ea0,
            12,
            &|c, r, seed| {
                put64(
                    c,
                    CFG + CFG_CTOR_RET,
                    0x1234_abcd_5678_ef01u64 ^ ((seed as u64) << 4),
                );
                c.g[A0][0] = full_word(r);
                c.g[A1][0] = full_word(r);
                c.g[A2][0] = full_word(r);
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- Net_RpcAlloc. ------------------------------------------------------------------------
    // Branches: straight-line operator-new-with-name call; size forwarded whole in a0 (zero,
    // sign-extended, noncanonical), tag 0x480478 in a1, flags 0x20000000 in a2, a3 zero; returns
    // the allocator's whole v0.

    pair!(
        old_rpc_alloc,
        new_rpc_alloc,
        ssx3_ee::s06::f_00256bb0__generated,
        a_net_rpc_alloc
    );

    #[test]
    fn net_rpc_alloc_boundary() {
        run_case(
            old_rpc_alloc,
            new_rpc_alloc,
            0x0025_6bb0,
            12,
            &|c, r, seed| {
                put64(
                    c,
                    CFG + CFG_ALLOC_RET,
                    0xbeef_1234_dead_5678u64 ^ ((seed as u64) << 8),
                );
                let size = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0100u64,
                    2 => sx(0xffff_ff00),
                    _ => full_word(r),
                };
                c.g[A0][0] = size;
                c.g[A1][0] = full_word(r);
                c.g[A2][0] = full_word(r);
                c.g[A3][0] = full_word(r);
            },
        );
    }

    // --- Net_RpcFree. -------------------------------------------------------------------------
    // Branches: null pointer (whole-64 compare) -> no call and incoming v0 (noncanonical)
    // preserved; nonzero pointer (including high-word-only nonzero) -> cMemMan_free with the
    // whole pointer lane and the callee's whole v0 returned.

    pair!(
        old_rpc_free,
        new_rpc_free,
        ssx3_ee::s06::f_00256bd8__generated,
        a_net_rpc_free
    );

    #[test]
    fn net_rpc_free_boundary() {
        run_case(
            old_rpc_free,
            new_rpc_free,
            0x0025_6bd8,
            32,
            &|c, r, seed| {
                put64(
                    c,
                    CFG + CFG_FREE_RET,
                    0x9999_aaaa_bbbb_ccccu64 ^ ((seed as u64) << 8),
                );
                let block = if seed % 2 == 0 {
                    0u64
                } else {
                    match (seed / 2) % 5 {
                        0 => 1u64,
                        1 => 0x0000_0001_0000_0000u64,
                        2 => sx(0x8000_1000),
                        3 => 0x0040_0000u64,
                        _ => full_word(r),
                    }
                };
                c.g[A0][0] = block;
                c.g[A1][0] = full_word(r);
                c.g[A2][0] = full_word(r);
                c.g[A3][0] = full_word(r);
                c.g[V0][0] = 0xfeed_beef_1234_5678u64 ^ ((seed as u64) << 4);
            },
        );
    }

    // --- Net_GetConnManager / Net_GetGameSetup. -----------------------------------------------
    // Branches: straight-line leaf; app pointer from gp-0x848, RealFE from app+0x7c (zero,
    // sign-bit-set, wraparound values) plus +0xb5ab0 / +0xb5abc sign-extended into v0. No calls.

    pair!(
        old_conn_manager,
        new_conn_manager,
        ssx3_ee::s06::f_002591b8__generated,
        a_net_get_conn_manager
    );

    pair!(
        old_game_setup,
        new_game_setup,
        ssx3_ee::s06::f_002591d0__generated,
        a_net_get_game_setup
    );

    fn accessor_fixture(c: &mut Cpu, seed: u32, salt: u32) {
        const APP: u32 = DATA + 0x20000;
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        c.pc = salt;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, APP, 0x100 / 4);
        put32(c, GAME_GP.wrapping_sub(GP_APP_NEG), APP);
        let real_fe = match seed % 6 {
            0 => 0u32,
            1 => 0x8000_0000u32,
            2 => 0xffff_f000u32,
            3 => 0x7fff_ffffu32,
            4 => 0x0040_1234u32,
            _ => r.next_u32(),
        };
        put32(c, APP + APP_REAL_FE, real_fe);
        c.g[A0][0] = full_word(&mut r);
        c.g[A1][0] = full_word(&mut r);
    }

    #[test]
    fn net_get_conn_manager_boundary() {
        fakes::boundary_mapped(
            old_conn_manager,
            new_conn_manager,
            12,
            &|c, seed| accessor_fixture(c, seed, 0x0025_91b8),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn net_get_game_setup_boundary() {
        fakes::boundary_mapped(
            old_game_setup,
            new_game_setup,
            12,
            &|c, seed| accessor_fixture(c, seed, 0x0025_91d0),
            fakes::kernel_map,
            &[],
        );
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod challenge_tests {
    use super::*;
    use crate::buddy_fakes::*;
    use crate::difftest::Rng;
    use crate::ssx3_ee::s07;

    const MAN: u32 = OBJECT;
    const CHALLENGER: u32 = OTHER;
    const VECTOR: u32 = OTHER + 0x100;
    const COUNT_TEMPORARY: u32 = 0x0026_22f0;
    const ROSTER_COUNT: u32 = 0x0026_2598;
    const IS_TEMP_AT: u32 = 0x0026_2400;
    const REMOVE_TEMP_ENTRY_AT: u32 = 0x0026_2ec0;
    const ADD: u32 = 0x003f_0e38;

    fn challenge(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        clear_stack(c);
        let product = text(c, 2, b"ssx3");
        c.bus.write32(MAN + BUDDY_RESOURCE, product);
        s.answers(EA_MEM_ALLOC, &[sx(CHALLENGER)]);
        s.always(STRCASECMP, u64::from(seed != 0));
        // Older challenges by the same player.
        s.answers(
            BUDDY_MAN_HAS_CHALLENGER,
            &[1, 0x1_0000_0000][..seed as usize % 3],
        );
        s.always(BUDDY_MAN_HAS_CHALLENGER, 0);
        let shape = seed / 3 % 8;
        let found = [0, 7, -1i64 as u64, 1 << 31, 1 << 63][shape as usize % 5];
        s.always(
            BUDDY_MAN_FIND_ROSTER_ENTRY,
            if shape >= 5 { u64::MAX } else { found },
        );
        s.always(
            BUDDY_MAN_IS_BLOCKED_AT,
            if shape == 1 { 0x1_0000_0000 } else { 0 },
        );
        s.answers(COUNT_TEMPORARY, &[if shape >= 5 { 10 } else { 0 }]);
        s.always(COUNT_TEMPORARY, 9);
        s.always(ROSTER_COUNT, 3);
        match shape {
            5 => s.answers(IS_TEMP_AT, &[1]),
            6 => s.answers(IS_TEMP_AT, &[0, 1]),
            _ => {}
        }
        s.always(IS_TEMP_AT, 0);
        let (end, capacity) = match seed / 24 % 3 {
            0 => (VECTOR + 8, VECTOR + 0x10),
            1 => (VECTOR + 8, VECTOR + 8),
            _ => (0, VECTOR),
        };
        c.bus.write32(MAN + BUDDY_CHALLENGERS + 8, end);
        c.bus.write32(MAN + BUDDY_CHALLENGERS + 0xc, capacity);
        let name = text(c, 0, b"rider");
        let message = text(c, 1, b"race me");
        let sp = c.g[SP][0] as u32;
        for at in (0..0x40).step_by(8) {
            c.bus.write64(sp + at, rand64(r));
        }
        c.bus.write64(sp + 0x10, sx(message));
        let mut words = [0; 8];
        words.fill_with(|| rand64(r));
        words[0] = pointer(r, MAN);
        words[1] = pointer(r, name);
        args(c, &words);
    }

    const CTOR: u32 = CBXSTRING_CTOR_CSTR;
    const HAS: u32 = BUDDY_MAN_HAS_CHALLENGER;

    #[test]
    fn buddy_man_on_challenge_received_boundary() {
        check(Row {
            entry: 0x0026_2af0,
            old: s07::f_00262af0__generated,
            table: TYPED,
            seeds: 72,
            fixture: challenge,
            exits: &[
                (&[STRCASECMP], Some(0)),
                (
                    &[
                        STRCASECMP,
                        HAS,
                        BUDDY_MAN_FIND_ROSTER_ENTRY,
                        BUDDY_MAN_IS_BLOCKED_AT,
                    ],
                    Some(0x1_0000_0000),
                ),
                (
                    &[
                        STRCASECMP,
                        HAS,
                        BUDDY_MAN_REMOVE_CHALLENGER,
                        HAS,
                        BUDDY_MAN_REMOVE_CHALLENGER,
                        HAS,
                        BUDDY_MAN_FIND_ROSTER_ENTRY,
                        BUDDY_MAN_IS_BLOCKED_AT,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        CHALLENGER_VECTOR_INSERT,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                    ],
                    None,
                ),
                // A new player with room for one.
                (
                    &[
                        STRCASECMP,
                        HAS,
                        BUDDY_MAN_FIND_ROSTER_ENTRY,
                        STRCASECMP,
                        COUNT_TEMPORARY,
                        ADD,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                    ],
                    None,
                ),
                // The second entry makes room.
                (
                    &[
                        STRCASECMP,
                        HAS,
                        BUDDY_MAN_FIND_ROSTER_ENTRY,
                        STRCASECMP,
                        COUNT_TEMPORARY,
                        ROSTER_COUNT,
                        IS_TEMP_AT,
                        ROSTER_COUNT,
                        IS_TEMP_AT,
                        REMOVE_TEMP_ENTRY_AT,
                        STRCASECMP,
                        COUNT_TEMPORARY,
                        ADD,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                    ],
                    None,
                ),
            ],
        });
    }
}
