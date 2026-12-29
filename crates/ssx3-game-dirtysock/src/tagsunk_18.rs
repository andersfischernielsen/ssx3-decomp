//! `tagsunk_18` (dirtysock, `src/dirtysock/tagsunk.cpp`), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-tagsunk-18`): the lobby login/persona reply handlers and
//! the two persona request senders.
//!
//! The `LobbyMan` object, the `sMessage` replies, the posted events and the `std::list` sentinel
//! stay in guest RAM at their addresses and layouts because other areas and register-level code
//! read them; fields are reached through the named offsets below. The calls that stay are made by
//! address. The tag-field readers run natively.
//!
//! Installed in `TYPED`:
//! - `LobbyMan_OnSelectPersonaReply` (0x25ceb0): success calls `LobbyMan_QueryOwnStats`, posts
//!   event 0xda; failure posts the 0x102 error event with the reply status.
//! - `LobbyMan_OnCreatePersonaReply` (0x25d2d8): success bumps `mNumPersonas` and posts event
//!   0xd6; a `"dupl"` failure calls `LobbyMan_ParseNameSuggestions` first; any failure posts the
//!   0x102 error event with the reply status.
//! - `LobbyMan_SelectPersona` (0x25cd50) and `LobbyMan_CreatePersona` (0x25d1b8) own their
//!   request record until the send, then post events 0xd9 and 0xd5.
//!
//! - `LobbyMan_OnLoginReply` (0x25c8a8) and `LobbyMan_OnOwnStatsReply` (0x25d048) read their
//!   reply into Rust values and lend each text to the one call that copies it.
//!
//! Floats: only the two requests store the exact `20.0f` bit pattern (`0x41a00000`) into `f12`
//! before calling `LobbyMan_SendRequest`; no FPU arithmetic. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers (the texts and records are lent with
//! `scratch::lend` to the one call that reads them, at their old places in the frames; the clean
//! handlers keep a typed-owned head pointer), event back-edge delivery in the
//! login list scan (native code charges no cycles, so the 60 Hz fixtures never make an event
//! due), stale argument registers for callees that ignore them, and the dead `v0` leftovers of
//! the void functions. Kernel services: none (all callees are guest functions).

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::tags::{TagRecord, write_text};
use crate::tags_3::string_value;
use crate::tagsunk_2::{call_wide, send_request};
use crate::tagsunk_17::{
    C_BX_STRING_ASSIGN_CSTR, C_BX_STRING_CTOR_CSTR, EMPTY_STRING, GameStats, NameLoops, TEXT_SIZE,
    alloc_event, assign_names, event_list, post_event, post_plain_event, post_reply_error,
    queue_event, reply_field, reply_number, reply_status, reply_string, reply_text, set_string,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_HASH_MEMORY_RANGES: u32 = 0x003e_fd30;
const C_BX_STRING_ASSIGN: u32 = 0x0031_8448;
const LOBBY_MAN_QUERY_OWN_STATS: u32 = 0x0025_cfe0;
const LOBBY_MAN_REQUEST_NEWS: u32 = 0x0025_e0c8;

// --- Guest constants, field names and tags. ----------------------------------------------------

const RODATA_PAGE: u32 = 0x0048_0000;
const LOBBY_STRINGS_PAGE: u32 = 0x004a_0000;
const NET_EVENT_TAG: u32 = 0x0048_0488;
const NET_EVENT_VTABLE: u32 = 0x0048_12b0;
const NET_ERROR_VTABLE: u32 = 0x0048_1290;
const NET_ACCT_LOCKED_VTABLE: u32 = 0x0048_11d0;
const STL_BLOCK_TAG: u32 = 0x0048_04a8;
const ALLOC_FLAGS: u32 = 0x2000_0000;

const FIELD_PERSONAS: u32 = RODATA_PAGE + 0x880;
const FIELD_MAIL: u32 = LOBBY_STRINGS_PAGE + 0x3050;
const FIELD_SPAM: u32 = LOBBY_STRINGS_PAGE + 0x3048;
const FIELD_CPAT: u32 = LOBBY_STRINGS_PAGE + 0x30f0;
const FIELD_DATE: u32 = LOBBY_STRINGS_PAGE + 0x30f8;
const FIELD_INTRO: u32 = LOBBY_STRINGS_PAGE + 0x3100;
const FIELD_STAT: u32 = LOBBY_STRINGS_PAGE + 0x3128;
const FIELD_R: u32 = LOBBY_STRINGS_PAGE + 0x3130;
const TAG_PERS: u32 = LOBBY_STRINGS_PAGE + 0x3108;
const TAG_MID: u32 = LOBBY_STRINGS_PAGE + 0x30c8;
const TAG_PID: u32 = LOBBY_STRINGS_PAGE + 0x30d0;
const TAG_CDEV: u32 = LOBBY_STRINGS_PAGE + 0x3110;
const PID_VALUE: u32 = RODATA_PAGE + 0x13a0;

const CALLBACK_ON_PERSONA_SELECTED: u32 = 0x0026_8c98; // 0x270000 - 0x7368
const CALLBACK_ON_PERSONA_CREATED: u32 = 0x0026_8ce8; // 0x270000 - 0x7318

const STATUS_LOCK: u32 = 0x6c6f_636b; // "lock"
const STATUS_DUPL: u32 = 0x6475_706c; // "dupl"
const EVENT_AUTHENTICATED: u32 = 0xd4;
const EVENT_PERSONA_CREATED: u32 = 0xd6;
const EVENT_PERSONA_SELECTED: u32 = 0xda;
const EVENT_PERSONA_CREATE_REQUESTED: u32 = 0xd5;
const EVENT_PERSONA_SELECT_REQUESTED: u32 = 0xd9;
const EVENT_ERROR: u32 = 0x102;

fn wr32(c: &mut Cpu, at: u32, value: u32) {
    c.sw(at, value.into());
}

// --- `LobbyMan` layout (`include/online/lobbyman.h`). ------------------------------------------

const LOBBY_STATE: u32 = 0x0;
const LOBBY_AUTHENTICATED: u32 = 0x8;
const LOBBY_HAVE_CPAT: u32 = 0x18;
const LOBBY_CPAT: u32 = 0x1c;
const LOBBY_USER_NAME: u32 = 0x48;
const LOBBY_PASSWORD: u32 = 0x4c;
const LOBBY_NUM_PERSONAS: u32 = 0x6c;
const LOBBY_PERSONAS: u32 = 0x70;
const LOBBY_PERSONA: u32 = 0x80;
const LOBBY_EVENT_HEAD: u32 = 0xf0;
const LOBBY_ACCOUNT: u32 = 0x2b0;
const ACCOUNT_USER_NAME: u32 = LOBBY_ACCOUNT;
const ACCOUNT_PASSWORD: u32 = LOBBY_ACCOUNT + 0x4;
const ACCOUNT_CONFIRM: u32 = LOBBY_ACCOUNT + 0x8;
const ACCOUNT_MAIL: u32 = LOBBY_ACCOUNT + 0xc;
const ACCOUNT_SPAM0: u32 = 0x2e8;
const ACCOUNT_SPAM1: u32 = 0x2ec;
const STATS_RANK: u32 = 0xb8;
const STATS_WINS: u32 = 0xbc;
const STATS_GAMES: u32 = 0xc0;
const STATS_DISCONNECTS: u32 = 0xc4;
const STATS_PING: u32 = 0xc8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Allocate `size` bytes tagged `tag` through the game's named allocator (`gcall` arguments
/// `(size, tag, 0x20000000, 0)`).
fn alloc_named(c: &mut Cpu, size: u32, tag: u32) -> R<u32> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, size, tag, ALLOC_FLAGS, 0)
}

/// Store the event pointer into the 12-byte list node (`{next, prev, event}`) when the computed
/// `node + 8` address is non-null (the compiler guard at the old bodies), then append the node at
/// the tail of the sentinel list at `head`.
fn link_event_node(c: &mut Cpu, head: u32, event: u32, node: u32) {
    if node.wrapping_add(8) != 0 {
        c.sw(node.wrapping_add(8), event as u64);
    }
    c.sw(node, head as u64);
    let prev = c.lw(head.wrapping_add(4));
    c.sw(node.wrapping_add(4), prev);
    let prev_reload = c.lw(head.wrapping_add(4));
    c.sw(prev_reload as u32, node as u64);
    c.sw(head.wrapping_add(4), node as u64);
}

// --- LobbyMan_OnSelectPersonaReply (0x25ceb0). -------------------------------------------------

/// `void LobbyMan_OnSelectPersonaReply(LobbyMan* self, sMessage* msg)` (0x25ceb0): set
/// `mState = 1`; on success re-query the player's own stats and post event 0xda; otherwise post
/// the 0x102 error event carrying the reply status.
pub fn lobby_man_on_select_persona_reply(c: &mut Cpu, self_: u32, msg: u32) -> R<()> {
    c.sw(self_.wrapping_add(LOBBY_STATE), 1);
    let status = c.lw(msg.wrapping_add(8)) as u32;
    let (event, head) = if status == 0 {
        // The twin leaves `a1 = RODATA_PAGE` from the shared branch setup at the call.
        gcall(c, LOBBY_MAN_QUERY_OWN_STATS, [self_, RODATA_PAGE])?;
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
        c.sw(event, EVENT_PERSONA_SELECTED as u64);
        c.sw(event.wrapping_add(4), NET_EVENT_VTABLE as u64);
        (event, head)
    } else {
        let event = alloc_named(c, 0xc, NET_EVENT_TAG)?;
        let st = c.lw(msg.wrapping_add(8)) as u32;
        let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
        c.sw(event.wrapping_add(8), st as u64);
        c.sw(event, EVENT_ERROR as u64);
        c.sw(event.wrapping_add(4), NET_ERROR_VTABLE as u64);
        (event, head)
    };
    let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
    link_event_node(c, head, event, node);
    Ok(())
}

// --- LobbyMan_OnCreatePersonaReply (0x25d2d8). -------------------------------------------------

/// `void LobbyMan_OnCreatePersonaReply(LobbyMan* self, sMessage* msg)` (0x25d2d8): set
/// `mState = 1`; on success bump `mNumPersonas` and post event 0xd6; on a `"dupl"` failure first
/// parse the name suggestions, then post the 0x102 error event carrying the status.
pub fn lobby_man_on_create_persona_reply(c: &mut Cpu, self_: u32, msg: u32) -> R<()> {
    c.sw(self_.wrapping_add(LOBBY_STATE), 1);
    let status = c.lw(msg.wrapping_add(8)) as u32;
    let (event, head) = if status == 0 {
        let count = c.lw(self_.wrapping_add(LOBBY_NUM_PERSONAS)) as u32;
        c.sw(
            self_.wrapping_add(LOBBY_NUM_PERSONAS),
            count.wrapping_add(1) as u64,
        );
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
        c.sw(event, EVENT_PERSONA_CREATED as u64);
        c.sw(event.wrapping_add(4), NET_EVENT_VTABLE as u64);
        (event, head)
    } else {
        if status == STATUS_DUPL {
            crate::tagsunk::call_lobby_man_parse_name_suggestions(c, self_, msg)?;
        }
        let event = alloc_named(c, 0xc, NET_EVENT_TAG)?;
        let st = c.lw(msg.wrapping_add(8)) as u32;
        let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
        c.sw(event.wrapping_add(8), st as u64);
        c.sw(event, EVENT_ERROR as u64);
        c.sw(event.wrapping_add(4), NET_ERROR_VTABLE as u64);
        (event, head)
    };
    let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
    link_event_node(c, head, event, node);
    Ok(())
}

// --- LobbyMan_OnLoginReply (0x25c8a8). --------------------------------------------------------

/// `void LobbyMan_OnLoginReply(LobbyMan* self, sMessage* msg)` (0x25c8a8): keep the account's
/// personas, mail, preferences and device token, or report why the login failed.
pub fn lobby_man_on_login_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    wr32(c, this.wrapping_add(LOBBY_STATE), 1);
    let status = reply_status(c, msg);
    if status == 0 {
        login_accepted(c, this, msg)
    } else if status == STATUS_LOCK.into() {
        login_locked(c, this, msg)
    } else {
        c.g[V0][0] = STATUS_LOCK.into();
        post_reply_error(c, this, msg)
    }
}

/// The old frame of `LobbyMan_OnLoginReply`: each text is lent to the call that copies it at its
/// old place in this frame.
const LOGIN_FRAME: u32 = 0x3c0;

fn login_accepted(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const MAIL_AT: u32 = 0x100;
    const CPAT_AT: u32 = 0x210;
    const CPAT_SIZE: u32 = 0x21;
    let personas = reply_text(c, msg, FIELD_PERSONAS);
    let count = this.wrapping_add(LOBBY_NUM_PERSONAS);
    let slots = this.wrapping_add(LOBBY_PERSONAS);
    let loops = NameLoops {
        next_name: 0x0025_c968,
        next_byte: 0x0025_c980,
    };
    lend(c, LOGIN_FRAME, |c, sp| {
        assign_names(c, loops, count, slots, sp, personas.text())
    })?;

    let mail = reply_text(c, msg, FIELD_MAIL);
    c.g[V0][0] = mail.result;
    let string = this.wrapping_add(ACCOUNT_MAIL);
    lend(c, LOGIN_FRAME, |c, sp| {
        let at = sp.wrapping_add(MAIL_AT);
        set_string(c, C_BX_STRING_ASSIGN_CSTR, string, at, mail.text())
    })?;

    // Two consents, `Y` or `N`. The original read the second from old stack when the server sends
    // none. Without an answer there is no consent.
    let spam = reply_string(c, msg, FIELD_SPAM, 3).bytes;
    let consent = |i| u64::from(spam.get(i) == Some(&b'Y'));
    c.sw(this.wrapping_add(ACCOUNT_SPAM0), consent(0));
    c.sw(this.wrapping_add(ACCOUNT_SPAM1), consent(1));
    c.g[V0][0] = consent(1);
    for (to, from) in [
        (ACCOUNT_USER_NAME, LOBBY_USER_NAME),
        (ACCOUNT_PASSWORD, LOBBY_PASSWORD),
        (ACCOUNT_CONFIRM, LOBBY_PASSWORD),
    ] {
        let strings = [this.wrapping_add(to), this.wrapping_add(from)];
        gcall(c, C_BX_STRING_ASSIGN, strings)?;
    }

    let cpat = reply_field(c, msg, FIELD_CPAT);
    if cpat != 0 {
        let cpat = string_value(c, cpat, TEXT_SIZE, EMPTY_STRING);
        let len = cpat.text().len() as u32;
        let token = this.wrapping_add(LOBBY_CPAT);
        lend(c, LOGIN_FRAME, |c, sp| {
            let at = sp.wrapping_add(CPAT_AT);
            write_text(c, at, cpat.text());
            c.g[V0][0] = len.into();
            gcall(c, LOBBY_HASH_MEMORY_RANGES, [at, len, token, CPAT_SIZE])
        })?;
    }
    wr32(c, this.wrapping_add(LOBBY_HAVE_CPAT), (cpat != 0).into());
    wr32(c, this.wrapping_add(LOBBY_AUTHENTICATED), 1);
    c.g[V0][0] = 1;
    post_event(c, this, 8, |c, event| {
        wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
        wr32(c, event, EVENT_AUTHENTICATED);
        sx(NET_EVENT_VTABLE)
    })
}

/// Report a locked account with the date and the text the server gives.
fn login_locked(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const INTRO_AT: u32 = 0x100;
    const EVENT_SIZE: u32 = 0x14;
    let date = reply_text(c, msg, FIELD_DATE);
    let intro = reply_text(c, msg, FIELD_INTRO);
    c.g[V0][0] = intro.result;
    let event = alloc_event(c, EVENT_SIZE)?;
    wr32(c, event.wrapping_add(4), NET_ACCT_LOCKED_VTABLE);
    wr32(c, event, EVENT_ERROR);
    wr32(c, event.wrapping_add(8), STATUS_LOCK);
    c.g[V0][0] = EVENT_ERROR.into();
    let string = event.wrapping_add(0xc);
    lend(c, LOGIN_FRAME, |c, sp| {
        set_string(c, C_BX_STRING_CTOR_CSTR, string, sp, date.text())
    })?;
    let string = event.wrapping_add(0x10);
    lend(c, LOGIN_FRAME, |c, sp| {
        let at = sp.wrapping_add(INTRO_AT);
        set_string(c, C_BX_STRING_CTOR_CSTR, string, at, intro.text())
    })?;
    let head = event_list(c, this);
    queue_event(c, head, event)
}

// --- LobbyMan_OnOwnStatsReply (0x25d048). -----------------------------------------------------

/// `void LobbyMan_OnOwnStatsReply(LobbyMan* self, sMessage* msg)` (0x25d048): keep the player's
/// own record and rank, then ask for the news.
pub fn lobby_man_on_own_stats_reply(c: &mut Cpu, this: u64, msg: u32) -> R<u64> {
    const PING_UNKNOWN: u32 = u32::MAX;
    let lobby = this as u32;
    wr32(c, lobby.wrapping_add(LOBBY_STATE), 1);
    let status = reply_status(c, msg);
    if status != 0 {
        c.g[V0][0] = status;
        return post_reply_error(c, lobby, msg);
    }
    let text = reply_text(c, msg, FIELD_STAT);
    let stats = GameStats::from_text(c, text.text());
    wr32(c, lobby.wrapping_add(STATS_WINS), stats.wins);
    wr32(c, lobby.wrapping_add(STATS_GAMES), stats.games);
    wr32(c, lobby.wrapping_add(STATS_DISCONNECTS), stats.disconnects);
    let rank = reply_number(c, msg, FIELD_R, 0);
    c.sw(lobby.wrapping_add(STATS_RANK), rank);
    wr32(c, lobby.wrapping_add(STATS_PING), PING_UNKNOWN);
    c.g[V0][0] = rank;
    call_wide(c, LOBBY_MAN_REQUEST_NEWS, [this, 0])
}

// --- Persona requests. -------------------------------------------------------------------------

const PERSONA_FRAME: u32 = 0x260;
const PERSONA_RECORD: u32 = 0x200;

/// `void* LobbyMan_SelectPersona(LobbyMan* self, const char* name)` (0x25cd50).
/// Take `name` as the current persona and log it in with the MAC, the product and, once the
/// login reply has given one, the device token.
pub fn lobby_man_select_persona(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    const STATE_SELECT_PERSONA: u32 = 9;
    let lobby = this as u32;
    let string = sx(lobby.wrapping_add(LOBBY_PERSONA));
    call_wide(c, C_BX_STRING_ASSIGN_CSTR, [string, name])?;
    let mut record = TagRecord::new(PERSONA_RECORD);
    c.g[V0][0] = record.set_string(c, TAG_PERS.into(), name)?;
    crate::lobbyutil_6::call_net_conn_mac(c)?;
    let mac = c.g[V0][0];
    record.set_string(c, TAG_MID.into(), mac)?;
    c.g[V0][0] = record.set_string(c, TAG_PID.into(), PID_VALUE.into())?;
    if c.lw(lobby.wrapping_add(LOBBY_HAVE_CPAT)) != 0 {
        let device = sx(lobby.wrapping_add(LOBBY_CPAT));
        c.g[V0][0] = record.set_string(c, TAG_CDEV.into(), device)?;
    }
    // Only the send sees the record, lent at the old frame's base.
    lend(c, PERSONA_FRAME, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_SELECT_PERSONA,
            u32::from_be_bytes(*b"pers"),
            CALLBACK_ON_PERSONA_SELECTED,
        )
    })?;
    post_plain_event(c, lobby, EVENT_PERSONA_SELECT_REQUESTED)
}

/// `void* LobbyMan_CreatePersona(LobbyMan* self, const char* name)` (0x25d1b8).
/// Ask for a new persona, while the lobby is up, and keep its name in the next slot.
pub fn lobby_man_create_persona(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    const STATE_CREATE_PERSONA: u32 = 0xa;
    let lobby = this as u32;
    if c.lw(lobby.wrapping_add(LOBBY_STATE)) == 0 {
        return Ok(0);
    }
    let mut record = TagRecord::new(PERSONA_RECORD);
    c.g[V0][0] = record.set_string(c, TAG_PERS.into(), name)?;
    // Only the send sees the record, lent at the old frame's base.
    lend(c, PERSONA_FRAME, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_CREATE_PERSONA,
            u32::from_be_bytes(*b"cper"),
            CALLBACK_ON_PERSONA_CREATED,
        )
    })?;
    // Like the original, this does not check the count against the four slots.
    let count = c.lw(lobby.wrapping_add(LOBBY_NUM_PERSONAS)) as u32;
    let slot = count.wrapping_shl(2).wrapping_add(LOBBY_PERSONAS);
    let string = sx(lobby.wrapping_add(slot));
    call_wide(c, C_BX_STRING_ASSIGN_CSTR, [string, name])?;
    post_plain_event(c, lobby, EVENT_PERSONA_CREATE_REQUESTED)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_on_select_persona_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_select_persona_reply(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_lobby_man_on_create_persona_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_create_persona_reply(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_lobby_man_on_login_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_login_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_own_stats_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_own_stats_reply(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_select_persona(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_select_persona(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_create_persona(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_create_persona(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// LobbyMan_SelectPersona called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_man_select_persona(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0025cd50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_man_select_persona)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = lobby_man_select_persona(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_c8a8,
        a_lobby_man_on_login_reply,
        "LobbyMan_OnLoginReply",
    ),
    (
        0x0025_d048,
        a_lobby_man_on_own_stats_reply,
        "LobbyMan_OnOwnStatsReply",
    ),
    (
        0x0025_ceb0,
        a_lobby_man_on_select_persona_reply,
        "LobbyMan_OnSelectPersonaReply",
    ),
    (
        0x0025_d2d8,
        a_lobby_man_on_create_persona_reply,
        "LobbyMan_OnCreatePersonaReply",
    ),
    (
        0x0025_cd50,
        a_lobby_man_select_persona,
        "LobbyMan_SelectPersona",
    ),
    (
        0x0025_d1b8,
        a_lobby_man_create_persona,
        "LobbyMan_CreatePersona",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_18`).
    const GATE: u32 = DATA + 0x29f0;
    const MAGIC: u32 = 0x5e21_0030;

    // Fixture control words: DATA + 0x10000 .. 0x10200.
    const CFG: u32 = DATA + 0x10000;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_ANS: u32 = 0x08; // 4 * u64
    const CFG_MUT_AT: u32 = 0x28;
    const CFG_MUT_A: u32 = 0x2c;
    const CFG_MUT_B: u32 = 0x30;
    const CFG_FIND_MUT_AT: u32 = 0x48;
    const CFG_FIND_MUT_VAL: u32 = 0x4c;

    const RESULT: u32 = DATA + 0x10200;
    const JOURNAL: u32 = DATA + 0x10400;

    // Fixture objects: DATA + 0x20000 .. 0x40000.
    const SELF: u32 = DATA + 0x20000;
    const MSG: u32 = DATA + 0x20500;
    const HEAD: u32 = DATA + 0x21000;
    const HEAD_ALT: u32 = DATA + 0x21100;

    const SOURCE_BASE: u32 = DATA + 0x22000;

    const HEAP: u32 = DATA + 0x30000;

    fn clear_fixture(c: &mut Cpu) {
        for i in 0..0x400u32 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x200u32 / 4 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        for i in 0..0x400u32 / 4 {
            c.bus.write32(HEAP + 4 * i, 0);
        }
        for i in 0..0xa00u32 {
            c.bus.write8(SOURCE_BASE + i, 0);
        }
        c.bus.write32(HEAD, HEAD);
        c.bus.write32(HEAD + 4, HEAD);
        c.bus.write32(HEAD_ALT, HEAD_ALT);
        c.bus.write32(HEAD_ALT + 4, HEAD_ALT);
        // Allocator mutation makes the saved head pointer differ from the live `self+0xf0`.
        c.bus.write32(CFG + CFG_MUT_AT, SELF + LOBBY_EVENT_HEAD);
        c.bus.write32(CFG + CFG_MUT_A, HEAD);
        c.bus.write32(CFG + CFG_MUT_B, HEAD_ALT);
    }

    fn put_alloc_answers(c: &mut Cpu, event: u32, node: u32) {
        c.bus.write64(CFG + CFG_ALLOC_ANS, event as u64);
        c.bus.write64(CFG + CFG_ALLOC_ANS + 8, node as u64);
    }

    fn init_self(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x400 / 4);
        c.bus.write32(SELF + LOBBY_EVENT_HEAD, HEAD);
        c.bus
            .write32(SELF + LOBBY_NUM_PERSONAS, seed.wrapping_mul(2) % 7);
    }

    fn init_msg(c: &mut Cpu, r: &mut Rng, status: u32) {
        fill(c, r, MSG, 0x40 / 4);
        c.bus.write32(MSG + 8, status);
        c.bus.write32(MSG + 0xc, DATA + 0x23000);
        // TagFieldFind changes the record pointer so a cached load would use the old value.
        c.bus.write32(CFG + CFG_FIND_MUT_AT, MSG + 0xc);
        c.bus.write32(CFG + CFG_FIND_MUT_VAL, DATA + 0x23010);
    }

    fn finish(c: &mut Cpu, v: u64) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_alloc));
        }
        let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
        c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
        let v = c.bus.read64(CFG + CFG_ALLOC_ANS + 8 * (n % 4));
        let at = c.bus.read32(CFG + CFG_MUT_AT);
        if at != 0 {
            let val = if n % 2 == 0 {
                c.bus.read32(CFG + CFG_MUT_A)
            } else {
                c.bus.read32(CFG + CFG_MUT_B)
            };
            c.sw(at, val as u64);
        }
        finish(c, v);
    }

    fn fake_query_own_stats(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_query_own_stats));
        }
        finish(c, 0);
    }

    fn fake_parse_name_suggestions(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_parse_name_suggestions));
        }
        finish(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_alloc, prev_cell(fake_alloc));
            hook(
                0x0025_cfe0,
                fake_query_own_stats,
                prev_cell(fake_query_own_stats),
            );
            hook(
                0x0025_bc48,
                fake_parse_name_suggestions,
                prev_cell(fake_parse_name_suggestions),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run_boundary(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(seed.wrapping_mul(8)));
            for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
                c.g[r][0] = 0;
            }
            c.bus.write64(RESULT, 0);
            clear_fixture(c);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    // --- LobbyMan_OnSelectPersonaReply (0x25ceb0). ---------------------------------------------
    // Branches: status == 0 success (QueryOwnStats, event 0xda, node link) and status != 0
    // failure (error event 0x102 with the reloaded status, node link); the allocator mutation
    // checks the saved list head is reused after the node allocation; the node+8 null guard is
    // only false for an impossible pointer (not exercised).

    #[test]
    fn lobby_man_on_select_persona_reply_boundary() {
        run_boundary(
            a_lobby_man_on_select_persona_reply,
            0x0025_ceb0,
            16,
            &|c, r, seed| {
                init_self(c, r, seed);
                let status = match seed % 3 {
                    0 => 0,
                    1 => 0x102,
                    _ => r.next_u32() | 1,
                };
                init_msg(c, r, status);
                let event = HEAP + 0x40 + 0x40 * (seed % 4);
                let node = HEAP + 0x200 + 0x40 * (seed % 4);
                put_alloc_answers(c, event, node);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
    }

    // --- LobbyMan_OnCreatePersonaReply (0x25d2d8). --------------------------------------------
    // Branches: status == 0 success (increment mNumPersonas, event 0xd6, node link); status != 0
    // failure with status == "dupl" (ParseNameSuggestions then 0x102 error event + node link) and
    // other status (error only); varied persona counts including 0xffffffff wrapping; allocator
    // mutation checks the saved list head. The node+8 null guard is not exercised.

    #[test]
    fn lobby_man_on_create_persona_reply_boundary() {
        run_boundary(
            a_lobby_man_on_create_persona_reply,
            0x0025_d2d8,
            24,
            &|c, r, seed| {
                init_self(c, r, seed);
                if seed % 7 == 0 {
                    c.bus.write32(SELF + LOBBY_NUM_PERSONAS, 0xffff_ffff);
                }
                let status = match seed % 4 {
                    0 => 0,
                    1 => STATUS_DUPL,
                    2 => 0x102,
                    _ => {
                        let v = r.next_u32() | 1;
                        if v == STATUS_DUPL { v ^ 0x100 } else { v }
                    }
                };
                init_msg(c, r, status);
                let event = HEAP + 0x40 + 0x40 * (seed % 4);
                let node = HEAP + 0x200 + 0x40 * (seed % 4);
                put_alloc_answers(c, event, node);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
    }
}

// The requests, with the shared fixture.
#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::tagsunk_17::lobby_fixture::{
        LOBBY, NAMES, answer, boundary, interrupt, name, poke, put32, setup, text,
    };

    // Every kind of name, with and without the device token, which the MAC query switches.
    #[test]
    fn lobby_man_select_persona_boundary() {
        const NORMAL: u32 = 2 * NAMES;
        const CALLS: u32 = 5;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_select_persona,
            NORMAL + 4 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_cd50, PERSONA_RECORD);
                c.g[A1][0] = name(c, seed, 0, 0x200);
                let mut token = seed / NAMES % 2;
                if let Some(n) = seed.checked_sub(NORMAL) {
                    c.g[A1][0] = name(c, 2, 0, 0x200);
                    interrupt(c, n, CALLS);
                    token = n / (2 * CALLS);
                }
                let mac = text(c, 1, b"$0123 456789ab");
                answer(c, 1, 0x7654_3210_0000_0000 | sx(mac));
                put32(c, LOBBY + LOBBY_HAVE_CPAT, 1 - token);
                poke(c, 1, LOBBY + LOBBY_HAVE_CPAT, token << 16);
                put32(c, LOBBY + LOBBY_CPAT, u32::from_le_bytes(*b"a1b\0"));
            },
        );
    }

    // Down and up, every kind of name, and the count the send leaves, in and far past the four
    // slots.
    #[test]
    fn lobby_man_create_persona_boundary() {
        const NORMAL: u32 = NAMES + 2;
        const CALLS: u32 = 4;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_create_persona,
            NORMAL + 2 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_d1b8, PERSONA_RECORD);
                c.g[A1][0] = name(c, seed, 0, 0x200);
                poke(
                    c,
                    0,
                    LOBBY + LOBBY_NUM_PERSONAS,
                    (seed % 2) << 28 | seed % 6,
                );
                match seed.checked_sub(NAMES) {
                    None => {}
                    Some(0) => put32(c, LOBBY + LOBBY_STATE, 0),
                    Some(1) => put32(c, LOBBY + LOBBY_STATE, 0x1_0000),
                    Some(_) => interrupt(c, seed - NORMAL, CALLS),
                }
            },
        );
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::difftest::{SP as STACK, fresh};
    use crate::tagsunk_17::lobby_fixture::{
        INFO, LIST_HEAD, LOBBY, OLD_LIST, ROUNDS, VALUES, boundary, interrupt, poke, put32, reply,
        value,
    };

    /// Where the original keeps the second consent.
    const OLD_CONSENT: u32 = STACK - 0x3c0 + 0x201;

    // Every kind of text in every field, with each set of consents.
    #[test]
    fn lobby_man_on_login_reply_boundary() {
        const CONSENTS: [Option<&[u8]>; 11] = [
            None,
            Some(b""),
            Some(b"YY"),
            Some(b"YN"),
            Some(b"NY"),
            Some(b"yy"),
            Some(b"Y"),
            Some(b"YYY"),
            Some(b"%00Y"),
            Some(b"%59%59"),
            Some(b"\"Y\"Y"),
        ];
        const NAMES: [&[u8]; 6] = [b"one", b"one,two", b"a,b,c,d,e", b",,", b"a,b,c,", b"%2c,b"];
        const NORMAL: u32 = 110;
        // Four names.
        const CALLS: u32 = 11;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_on_login_reply,
            NORMAL + ROUNDS * CALLS,
            &|c, seed| {
                let normal = seed < NORMAL;
                let case = if normal { seed } else { 2 };
                let list = value(case, 0x100);
                let mail = value(case + 1, 0x100);
                let token = value(case + 2 * (seed / VALUES), 0x100);
                let names = match case as usize % 16 {
                    n if n < NAMES.len() => Some(NAMES[n]),
                    _ => list.as_deref(),
                };
                let fields = [
                    ("PERSONAS", if normal { names } else { Some(NAMES[2]) }),
                    ("MAIL", mail.as_deref()),
                    ("SPAM", CONSENTS[seed as usize % CONSENTS.len()]),
                    (
                        "CPAT",
                        if normal {
                            token.as_deref()
                        } else {
                            Some(b"token")
                        },
                    ),
                ];
                reply(c, seed, 0x0025_c8a8, 0, &fields);
                crate::tags::data::lobby_data(c);
                c.bus.write8(OLD_CONSENT, 0);
                if normal {
                    poke(c, 0, LOBBY + LOBBY_NUM_PERSONAS, seed % 6);
                } else {
                    interrupt(c, seed - NORMAL, CALLS);
                }
            },
        );
    }

    // A locked account with every pair of texts, another failure, and a status that changes.
    #[test]
    fn lobby_man_on_login_reply_failure_boundary() {
        const TEXTS: u32 = VALUES * VALUES;
        const CALLS: u32 = 4;
        // Two calls, and a status that changes.
        const OTHER: u32 = ROUNDS * 2 + 1;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_on_login_reply,
            TEXTS + ROUNDS * CALLS + 2 * OTHER,
            &|c, seed| {
                let date = value(seed, 0x100);
                let intro = value(seed / VALUES, 0x100);
                let fields = [("DATE", date.as_deref()), ("INTRO", intro.as_deref())];
                let other = seed.checked_sub(TEXTS + ROUNDS * CALLS);
                let status = match other {
                    None => STATUS_LOCK,
                    Some(n) => 0x8000_0000 >> (n / OTHER * 31),
                };
                reply(c, seed, 0x0025_c8a8, status, &fields);
                match (seed.checked_sub(TEXTS), other) {
                    (_, Some(n)) if n % OTHER < OTHER - 1 => interrupt(c, n % OTHER, 2),
                    (_, Some(_)) => poke(c, 0, INFO + 8, 0x9876_5432),
                    (Some(n), None) => interrupt(c, n, CALLS),
                    (None, None) => {
                        poke(c, 0, INFO + 8, 0x9876_5432);
                        // The list is read once both texts are kept.
                        poke(c, 2, LIST_HEAD, OLD_LIST);
                    }
                }
            },
        );
    }

    // The original takes an old stack byte for the second consent.
    #[test]
    fn lobby_man_on_login_reply_needs_a_consent() {
        for (spam, consents) in [
            (None, [0, 0]),
            (Some(&b""[..]), [0, 0]),
            (Some(b"Y"), [1, 0]),
            (Some(b"YY"), [1, 1]),
        ] {
            let mut c = fresh();
            reply(&mut c, 4, 0x0025_c8a8, 0, &[("SPAM", spam)]);
            crate::tags::data::lobby_data(&mut c);
            c.bus.write8(OLD_CONSENT, b'Y');
            put32(&mut c, LOBBY + ACCOUNT_SPAM1, 7);
            a_lobby_man_on_login_reply(&mut c);
            let kept = [ACCOUNT_SPAM0, ACCOUNT_SPAM1].map(|at| c.bus.read32(LOBBY + at));
            assert_eq!(kept, consents);
        }
    }

    // Records with missing, empty, short, long and negative words, each kind of rank, and errors.
    #[test]
    fn lobby_man_on_own_stats_reply_boundary() {
        let long = b"12345678,".repeat(0x20);
        let records: [Option<&[u8]>; 10] = [
            None,
            Some(b""),
            Some(b"1,2,3,4,5,6,7,8,9"),
            Some(b"0,0,ffffffff,2,-3,0,80000000"),
            Some(b"0,0,1"),
            Some(b"0,0,-1,-1,-1,0,-1"),
            Some(b"000000010000000200000003000000040000000500000006000000070000"),
            Some(b",,a%2cb,c%00d,e"),
            Some(b"\"0,0,5,6\",7,8,9"),
            Some(&long),
        ];
        const RANKS: [Option<&[u8]>; 5] = [
            None,
            Some(b"12"),
            Some(b"-7"),
            Some(b"$ffffffff"),
            Some(b""),
        ];
        const NORMAL: u32 = 50;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_on_own_stats_reply,
            NORMAL + ROUNDS + 2 + ROUNDS * 2,
            &|c, seed| {
                let n = seed as usize;
                let fields = [("STAT", records[n % 10]), ("R", RANKS[n / 10 % 5])];
                let status = if seed < NORMAL + ROUNDS {
                    0
                } else {
                    0x8000_0001
                };
                reply(c, seed, 0x0025_d048, status, &fields);
                crate::tags::data::lobby_data(c);
                match seed.checked_sub(NORMAL) {
                    None => {}
                    Some(n) if n < ROUNDS => interrupt(c, n, 1),
                    Some(n) if n < ROUNDS + 2 => poke(c, 0, INFO + 8, n),
                    Some(n) => interrupt(c, n - ROUNDS - 2, 2),
                }
            },
        );
    }
}
