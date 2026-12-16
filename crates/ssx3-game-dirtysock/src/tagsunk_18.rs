//! `tagsunk_18` (dirtysock, `src/dirtysock/tagsunk.cpp`), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-tagsunk-18`): the lobby login/persona reply handlers and
//! the two persona request senders.
//!
//! The `LobbyMan` object, the `sMessage` replies, the posted events and the `std::list` sentinel
//! stay in guest RAM at their addresses and layouts because other areas and register-level code
//! read them; fields are reached through the named offsets below. Calls to every other function
//! stay `gcall` by address (same-unit functions in other tagsunk lists included) so the call logs
//! match the generated twins'.
//!
//! Installed in `TYPED`:
//! - `LobbyMan_OnSelectPersonaReply` (0x25ceb0): success calls `LobbyMan_QueryOwnStats`, posts
//!   event 0xda; failure posts the 0x102 error event with the reply status.
//! - `LobbyMan_OnCreatePersonaReply` (0x25d2d8): success bumps `mNumPersonas` and posts event
//!   0xd6; a `"dupl"` failure calls `LobbyMan_ParseNameSuggestions` first; any failure posts the
//!   0x102 error event with the reply status.
//!
//! Held out of `TYPED` under Rule 4 (the old register-level bodies stay installed in
//! `ssx3-game`; typed bodies are implemented and boundary-tested here for the record):
//! - `LobbyMan_OnLoginReply` (0x25c8a8): its `0x3c0`-byte frame holds four legacy out-buffers:
//!   `name` at `sp+0` and `mail` at `sp+0x100` (written by legacy `TagFieldGetString` 0x3ed378,
//!   `name` then scanned and modified by typed code and both passed to legacy
//!   `cBXString::operator=` 0x3184e8), `spam` at `sp+0x200` (written by `TagFieldGetString` and
//!   read back by typed code for the two `'Y'` flags), and `cpatText` at `sp+0x210` (written by
//!   `TagFieldGetString`, passed to legacy `strlen` 0x416810 and `LobbyUtil_hashMemoryRanges`
//!   0x3efd30). The lock path buffers `lockDate`/`intro` are handed to legacy
//!   `cBXString::cBXString` 0x3182d8. Frontier: a native tag-field string reader/writer.
//! - `LobbyMan_SelectPersona` (0x25cd50): its `0x260`-byte frame holds the `0x200`-byte tag
//!   record at `sp+0`, initialised by typed `sb` and then filled by legacy `TagFieldSetString`
//!   (0x3ec180) three or four times and passed on to legacy `LobbyMan_SendRequest` (0x25b608).
//! - `LobbyMan_OnOwnStatsReply` (0x25d048): its `0x180`-byte frame holds the `0x100`-byte STAT
//!   text at `sp+0`, written by legacy `TagFieldGetString` and passed to legacy
//!   `TagFieldGetStructure` (0x3ed678), whose `0x40`-byte out-record at `sp+0x100` is then read
//!   back by typed code (`st[2]`, `st[3]`, `st[4]`, `st[6]`). Frontier: a native `"l*"`
//!   tag-field structure decoder.
//! - `LobbyMan_CreatePersona` (0x25d1b8): the same `0x200`-byte tag record at `sp+0`, filled by
//!   legacy `TagFieldSetString` and passed to legacy `LobbyMan_SendRequest`.
//!
//! Floats: only the two requests store the exact `20.0f` bit pattern (`0x41a00000`) into `f12`
//! before calling `LobbyMan_SendRequest`; no FPU arithmetic. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers (apart from the held bodies' compatibility
//! frames and the clean handlers' typed-owned head pointer), event back-edge delivery in the
//! login list scan (native code charges no cycles, so the 60 Hz fixtures never make an event
//! due), stale argument registers for callees that ignore them, and the dead `v0` leftovers of
//! the void functions. Kernel services: none (all callees are guest functions).

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const TAG_FIELD_GET_BINARY: u32 = 0x003e_d678;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const NET_CONN_MAC: u32 = 0x003f_3f78;
const LOBBY_HASH_MEMORY_RANGES: u32 = 0x003e_fd30;
const C_BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const C_BX_STRING_ASSIGN: u32 = 0x0031_8448;
const C_BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const LIBC_STRLEN: u32 = 0x0041_6810;
const EA_MEM_ALLOC: u32 = 0x0031_7d70;
const LOBBY_MAN_SEND_REQUEST: u32 = 0x0025_b608;
const LOBBY_MAN_QUERY_OWN_STATS: u32 = 0x0025_cfe0;
const LOBBY_MAN_REQUEST_NEWS: u32 = 0x0025_e0c8;
const LOBBY_MAN_PARSE_NAME_SUGGESTIONS: u32 = 0x0025_bc48;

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
const EMPTY_STRING: u32 = LOBBY_STRINGS_PAGE + 0x2f40;
const STAT_FORMAT: u32 = LOBBY_STRINGS_PAGE + 0x2f30;

const TAG_PERS_TEXT: u32 = 0x7065_7273; // "pers"
const TAG_CPER_TEXT: u32 = 0x6370_6572; // "cper"
const CALLBACK_ON_PERSONA_SELECTED: u32 = 0x0026_8c98; // 0x270000 - 0x7368
const CALLBACK_ON_PERSONA_CREATED: u32 = 0x0026_8ce8; // 0x270000 - 0x7318
const TIMEOUT_20_BITS: u32 = 0x41a0_0000;

const STATUS_LOCK: u32 = 0x6c6f_636b; // "lock"
const STATUS_DUPL: u32 = 0x6475_706c; // "dupl"
const EVENT_AUTHENTICATED: u32 = 0xd4;
const EVENT_PERSONA_CREATED: u32 = 0xd6;
const EVENT_PERSONA_SELECTED: u32 = 0xda;
const EVENT_PERSONA_CREATE_REQUESTED: u32 = 0xd5;
const EVENT_PERSONA_SELECT_REQUESTED: u32 = 0xd9;
const EVENT_ERROR: u32 = 0x102;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes.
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

/// Allocate `size` bytes tagged `tag` through the game's named allocator (`gcall` arguments
/// `(size, tag, 0x20000000, 0)`).
fn alloc_named(c: &mut Cpu, size: u32, tag: u32) -> R<u32> {
    gcall(c, EA_MEM_ALLOC, [size, tag, ALLOC_FLAGS, 0])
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
            gcall(c, LOBBY_MAN_PARSE_NAME_SUGGESTIONS, [self_, msg])?;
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

// --- LobbyMan_OnLoginReply (0x25c8a8), held under Rule 4. --------------------------------------

/// `void LobbyMan_OnLoginReply(LobbyMan* self, sMessage* msg)` (0x25c8a8), held under Rule 4
/// (legacy tag-field out-buffers in the private frame; see the module header).
#[allow(dead_code)]
pub fn lobby_man_on_login_reply(c: &mut Cpu, self_: u32, msg: u32) -> R<()> {
    with_stack(c, 0x3c0, |c, base| {
        c.sw(self_.wrapping_add(LOBBY_STATE), 1);
        let status = c.lw(msg.wrapping_add(8)) as u32;
        let name_buf = base;
        let mail_buf = base.wrapping_add(0x100);
        let spam_buf = base.wrapping_add(0x200);
        let cpat_buf = base.wrapping_add(0x210);
        if status == 0 {
            let tag_text = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [tag_text, FIELD_PERSONAS])?;
            gcall(
                c,
                TAG_FIELD_GET_STRING,
                [found, name_buf, 0x100, EMPTY_STRING],
            )?;
            c.sw(self_.wrapping_add(LOBBY_NUM_PERSONAS), 0);
            if c.lb(name_buf) != 0 {
                let mut cursor = name_buf;
                loop {
                    let name_start = cursor;
                    let first = c.lb(cursor);
                    if first == 0 {
                        // The twin's empty-segment branch (unreachable for a non-aliased list
                        // because the back-edge is only taken when the next byte is non-NUL).
                    } else if first == 0x2c {
                        c.sb(cursor, 0);
                        cursor = cursor.wrapping_add(1);
                    } else {
                        cursor = cursor.wrapping_add(1);
                        loop {
                            let ch = c.lb(cursor);
                            if ch == 0 {
                                break;
                            }
                            if ch == 0x2c {
                                c.sb(cursor, 0);
                                cursor = cursor.wrapping_add(1);
                                break;
                            }
                            cursor = cursor.wrapping_add(1);
                        }
                    }
                    let count = c.lw(self_.wrapping_add(LOBBY_NUM_PERSONAS)) as u32;
                    let dest =
                        self_.wrapping_add(count.wrapping_shl(2).wrapping_add(LOBBY_PERSONAS));
                    c.sw(
                        self_.wrapping_add(LOBBY_NUM_PERSONAS),
                        count.wrapping_add(1) as u64,
                    );
                    gcall(c, C_BX_STRING_ASSIGN_CSTR, [dest, name_start])?;
                    if c.lb(cursor) == 0 {
                        break;
                    }
                    if (c.lw(self_.wrapping_add(LOBBY_NUM_PERSONAS)) as i64) < 4 {
                        continue;
                    }
                    break;
                }
            }
            let tag_text = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [tag_text, FIELD_MAIL])?;
            gcall(
                c,
                TAG_FIELD_GET_STRING,
                [found, mail_buf, 0x100, EMPTY_STRING],
            )?;
            gcall(
                c,
                C_BX_STRING_ASSIGN_CSTR,
                [self_.wrapping_add(ACCOUNT_MAIL), mail_buf],
            )?;
            let tag_text = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [tag_text, FIELD_SPAM])?;
            gcall(c, TAG_FIELD_GET_STRING, [found, spam_buf, 3, EMPTY_STRING])?;
            let spam0 = c.lb(spam_buf) ^ 0x59;
            let spam1 = c.lb(spam_buf.wrapping_add(1)) ^ 0x59;
            c.sw(self_.wrapping_add(ACCOUNT_SPAM0), (spam0 < 1) as u64);
            c.sw(self_.wrapping_add(ACCOUNT_SPAM1), (spam1 < 1) as u64);
            gcall(
                c,
                C_BX_STRING_ASSIGN,
                [
                    self_.wrapping_add(ACCOUNT_USER_NAME),
                    self_.wrapping_add(LOBBY_USER_NAME),
                ],
            )?;
            gcall(
                c,
                C_BX_STRING_ASSIGN,
                [
                    self_.wrapping_add(ACCOUNT_PASSWORD),
                    self_.wrapping_add(LOBBY_PASSWORD),
                ],
            )?;
            gcall(
                c,
                C_BX_STRING_ASSIGN,
                [
                    self_.wrapping_add(ACCOUNT_CONFIRM),
                    self_.wrapping_add(LOBBY_PASSWORD),
                ],
            )?;
            let tag_text = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [tag_text, FIELD_CPAT])?;
            if found == 0 {
                c.sw(self_.wrapping_add(LOBBY_HAVE_CPAT), 0);
            } else {
                gcall(
                    c,
                    TAG_FIELD_GET_STRING,
                    [found, cpat_buf, 0x100, EMPTY_STRING],
                )?;
                let len = gcall(c, LIBC_STRLEN, [cpat_buf])?;
                gcall(
                    c,
                    LOBBY_HASH_MEMORY_RANGES,
                    [cpat_buf, len, self_.wrapping_add(LOBBY_CPAT), 0x21],
                )?;
                c.sw(self_.wrapping_add(LOBBY_HAVE_CPAT), 1);
            }
            c.sw(self_.wrapping_add(LOBBY_AUTHENTICATED), 1);
            let event = alloc_named(c, 8, NET_EVENT_TAG)?;
            let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
            c.sw(event.wrapping_add(4), NET_EVENT_VTABLE as u64);
            c.sw(event, EVENT_AUTHENTICATED as u64);
            let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
            link_event_node(c, head, event, node);
        } else if status == STATUS_LOCK {
            let tag_text = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [tag_text, FIELD_DATE])?;
            gcall(c, TAG_FIELD_GET_STRING, [found, base, 0x100, EMPTY_STRING])?;
            let tag_text = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [tag_text, FIELD_INTRO])?;
            gcall(
                c,
                TAG_FIELD_GET_STRING,
                [found, mail_buf, 0x100, EMPTY_STRING],
            )?;
            let event = alloc_named(c, 0x14, NET_EVENT_TAG)?;
            c.sw(event.wrapping_add(4), NET_ACCT_LOCKED_VTABLE as u64);
            c.sw(event, EVENT_ERROR as u64);
            c.sw(event.wrapping_add(8), status as u64);
            gcall(c, C_BX_STRING_CTOR_CSTR, [event.wrapping_add(0xc), base])?;
            gcall(
                c,
                C_BX_STRING_CTOR_CSTR,
                [event.wrapping_add(0x10), mail_buf],
            )?;
            let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
            let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
            link_event_node(c, head, event, node);
        } else {
            let event = alloc_named(c, 0xc, NET_EVENT_TAG)?;
            let st = c.lw(msg.wrapping_add(8)) as u32;
            let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
            c.sw(event.wrapping_add(8), st as u64);
            c.sw(event, EVENT_ERROR as u64);
            c.sw(event.wrapping_add(4), NET_ERROR_VTABLE as u64);
            let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
            link_event_node(c, head, event, node);
        }
        Ok(())
    })
}

// --- LobbyMan_SelectPersona (0x25cd50), held under Rule 4. -------------------------------------

/// `void LobbyMan_SelectPersona(LobbyMan* self, const char* name)` (0x25cd50), held under Rule 4
/// (legacy `TagFieldSetString` fills the private stack tag record passed to
/// `LobbyMan_SendRequest`; see the module header).
#[allow(dead_code)]
pub fn lobby_man_select_persona(c: &mut Cpu, self_: u32, name: u32) -> R<()> {
    with_stack(c, 0x260, |c, base| {
        gcall(
            c,
            C_BX_STRING_ASSIGN_CSTR,
            [self_.wrapping_add(LOBBY_PERSONA), name],
        )?;
        c.sb(base, 0);
        gcall(c, TAG_FIELD_SET_STRING, [base, 0x200, TAG_PERS, name])?;
        let mac = gcall(c, NET_CONN_MAC, [0u32; 0])?;
        gcall(c, TAG_FIELD_SET_STRING, [base, 0x200, TAG_MID, mac])?;
        gcall(c, TAG_FIELD_SET_STRING, [base, 0x200, TAG_PID, PID_VALUE])?;
        if c.lw(self_.wrapping_add(LOBBY_HAVE_CPAT)) != 0 {
            gcall(
                c,
                TAG_FIELD_SET_STRING,
                [base, 0x200, TAG_CDEV, self_.wrapping_add(LOBBY_CPAT)],
            )?;
        }
        c.f[12] = TIMEOUT_20_BITS;
        gcall(
            c,
            LOBBY_MAN_SEND_REQUEST,
            [self_, 9, TAG_PERS_TEXT, base, CALLBACK_ON_PERSONA_SELECTED],
        )?;
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
        c.sw(event, EVENT_PERSONA_SELECT_REQUESTED as u64);
        c.sw(event.wrapping_add(4), NET_EVENT_VTABLE as u64);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        link_event_node(c, head, event, node);
        Ok(())
    })
}

// --- LobbyMan_OnOwnStatsReply (0x25d048), held under Rule 4. -----------------------------------

/// `void LobbyMan_OnOwnStatsReply(LobbyMan* self, sMessage* msg)` (0x25d048), held under Rule 4
/// (legacy `TagFieldGetString` text and `TagFieldGetStructure` `"l*"` out-record in the private
/// frame; see the module header).
#[allow(dead_code)]
pub fn lobby_man_on_own_stats_reply(c: &mut Cpu, self_: u32, msg: u32) -> R<()> {
    with_stack(c, 0x180, |c, base| {
        c.sw(self_.wrapping_add(LOBBY_STATE), 1);
        let status = c.lw(msg.wrapping_add(8)) as u32;
        if status == 0 {
            let fields = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [fields, FIELD_STAT])?;
            gcall(c, TAG_FIELD_GET_STRING, [found, base, 0x100, EMPTY_STRING])?;
            gcall(
                c,
                TAG_FIELD_GET_BINARY,
                [base, base.wrapping_add(0x100), 0x40, STAT_FORMAT],
            )?;
            let st = base.wrapping_add(0x100);
            let st2 = c.lw(st.wrapping_add(0x8)) as u32;
            let st3 = c.lw(st.wrapping_add(0xc)) as u32;
            let st4 = c.lw(st.wrapping_add(0x10)) as u32;
            let st6 = c.lw(st.wrapping_add(0x18)) as u32;
            let games = st2.wrapping_add(st3).wrapping_add(st4);
            c.sw(self_.wrapping_add(STATS_WINS), st2 as u64);
            c.sw(self_.wrapping_add(STATS_GAMES), games as u64);
            c.sw(self_.wrapping_add(STATS_DISCONNECTS), st6 as u64);
            let fields = c.lw(msg.wrapping_add(0xc)) as u32;
            let found = gcall(c, TAG_FIELD_FIND, [fields, FIELD_R])?;
            let rank = gcall(c, TAG_FIELD_GET_NUMBER, [found, 0])?;
            c.sw(self_.wrapping_add(STATS_RANK), rank as u64);
            c.sw(self_.wrapping_add(STATS_PING), 0xffff_ffffu64);
            gcall(c, LOBBY_MAN_REQUEST_NEWS, [self_, 0])?;
        } else {
            let event = alloc_named(c, 0xc, NET_EVENT_TAG)?;
            let st = c.lw(msg.wrapping_add(8)) as u32;
            let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
            c.sw(event.wrapping_add(8), st as u64);
            c.sw(event, EVENT_ERROR as u64);
            c.sw(event.wrapping_add(4), NET_ERROR_VTABLE as u64);
            let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
            link_event_node(c, head, event, node);
        }
        Ok(())
    })
}

// --- LobbyMan_CreatePersona (0x25d1b8), held under Rule 4. -------------------------------------

/// `void LobbyMan_CreatePersona(LobbyMan* self, const char* name)` (0x25d1b8), held under Rule 4
/// (legacy `TagFieldSetString` fills the private stack tag record passed to
/// `LobbyMan_SendRequest`; see the module header).
#[allow(dead_code)]
pub fn lobby_man_create_persona(c: &mut Cpu, self_: u32, name: u32) -> R<()> {
    with_stack(c, 0x260, |c, base| {
        if c.lw(self_.wrapping_add(LOBBY_STATE)) == 0 {
            return Ok(());
        }
        c.sb(base, 0);
        gcall(c, TAG_FIELD_SET_STRING, [base, 0x200, TAG_PERS, name])?;
        c.f[12] = TIMEOUT_20_BITS;
        gcall(
            c,
            LOBBY_MAN_SEND_REQUEST,
            [self_, 0xa, TAG_CPER_TEXT, base, CALLBACK_ON_PERSONA_CREATED],
        )?;
        let count = c.lw(self_.wrapping_add(LOBBY_NUM_PERSONAS)) as u32;
        let dest = self_.wrapping_add(count.wrapping_shl(2).wrapping_add(LOBBY_PERSONAS));
        gcall(c, C_BX_STRING_ASSIGN_CSTR, [dest, name])?;
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = c.lw(self_.wrapping_add(LOBBY_EVENT_HEAD)) as u32;
        c.sw(event, EVENT_PERSONA_CREATE_REQUESTED as u64);
        c.sw(event.wrapping_add(4), NET_EVENT_VTABLE as u64);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        link_event_node(c, head, event, node);
        Ok(())
    })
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

/// Adapter of the held `LobbyMan_OnLoginReply` (Rule 4); boundary test only.
#[cfg(test)]
fn a_lobby_man_on_login_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_login_reply(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// Adapter of the held `LobbyMan_SelectPersona` (Rule 4); boundary test only.
#[cfg(test)]
fn a_lobby_man_select_persona(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_select_persona(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// Adapter of the held `LobbyMan_OnOwnStatsReply` (Rule 4); boundary test only.
#[cfg(test)]
fn a_lobby_man_on_own_stats_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_own_stats_reply(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// Adapter of the held `LobbyMan_CreatePersona` (Rule 4); boundary test only.
#[cfg(test)]
fn a_lobby_man_create_persona(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_create_persona(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// Held out under Rule 4 (the old register-level bodies stay installed; see the module header):
/// `LobbyMan_OnLoginReply` (0x25c8a8), `LobbyMan_SelectPersona` (0x25cd50),
/// `LobbyMan_OnOwnStatsReply` (0x25d048) and `LobbyMan_CreatePersona` (0x25d1b8).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_18`).
    const GATE: u32 = DATA + 0x29f0;
    const MAGIC: u32 = 0x5e21_0030;
    const LOBBY_CPAT_SIZE: u32 = 0x24;

    // Fixture control words: DATA + 0x10000 .. 0x10200.
    const CFG: u32 = DATA + 0x10000;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_ANS: u32 = 0x08; // 4 * u64
    const CFG_MUT_AT: u32 = 0x28;
    const CFG_MUT_A: u32 = 0x2c;
    const CFG_MUT_B: u32 = 0x30;
    const CFG_HAS_CPAT: u32 = 0x34;
    const CFG_NUMBER: u32 = 0x38;
    const CFG_ACNT: u32 = 0x40;
    const CFG_CCNT: u32 = 0x44;
    const CFG_FIND_MUT_AT: u32 = 0x48;
    const CFG_FIND_MUT_VAL: u32 = 0x4c;

    const RESULT: u32 = DATA + 0x10200;
    const JOURNAL: u32 = DATA + 0x10400;
    const J_SEND_T0: u32 = 0x00;
    const J_SEND_HASH: u32 = 0x08;
    const J_ASSIGN: u32 = 0x10;
    const J_CTOR: u32 = 0xa0;

    // Fixture objects: DATA + 0x20000 .. 0x40000.
    const SELF: u32 = DATA + 0x20000;
    const MSG: u32 = DATA + 0x20500;
    const HEAD: u32 = DATA + 0x21000;
    const HEAD_ALT: u32 = DATA + 0x21100;

    const SOURCE_BASE: u32 = DATA + 0x22000;
    const PERSONA_SRC: u32 = DATA + 0x22000;
    const MAIL_SRC: u32 = DATA + 0x22100;
    const SPAM_SRC: u32 = DATA + 0x22200;
    const CPAT_SRC: u32 = DATA + 0x22300;
    const DATE_SRC: u32 = DATA + 0x22400;
    const INTRO_SRC: u32 = DATA + 0x22500;
    const STAT_SRC: u32 = DATA + 0x22600;
    const NAME_SRC: u32 = DATA + 0x22700;
    const MAC_SRC: u32 = DATA + 0x22800;
    const ST_SRC: u32 = DATA + 0x22900;

    const HEAP: u32 = DATA + 0x30000;

    fn put_str(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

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

    fn str_hash(c: &mut Cpu, p: u32, max: u32) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for i in 0..max {
            let b = c.bus.read8(p.wrapping_add(i));
            h ^= b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
            if b == 0 {
                break;
            }
        }
        h
    }

    fn copy_cstr(c: &mut Cpu, dst: u32, size: u32, src: u32) {
        if size == 0 {
            return;
        }
        let mut i = 0u32;
        while i < size - 1 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                return;
            }
            i += 1;
        }
        c.bus.write8(dst.wrapping_add(i), 0);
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
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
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

    fn fake_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_find), ssx3_ee::s14::f_003eb6d8__generated);
        }
        let name = c.g[A1][0] as u32;
        let ans = if name == FIELD_CPAT && c.bus.read32(CFG + CFG_HAS_CPAT) == 0 {
            0
        } else {
            name
        };
        let at = c.bus.read32(CFG + CFG_FIND_MUT_AT);
        if at != 0 {
            let val = c.bus.read32(CFG + CFG_FIND_MUT_VAL);
            c.sw(at, val as u64);
        }
        finish(c, ans as u64);
    }

    fn fake_get_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_string),
                ssx3_ee::s14::f_003ed378__generated,
            );
        }
        let field = c.g[A0][0] as u32;
        let dst = c.g[A1][0] as u32;
        let size = c.g[A2][0] as u32;
        let src = match field {
            FIELD_PERSONAS => PERSONA_SRC,
            FIELD_MAIL => MAIL_SRC,
            FIELD_SPAM => SPAM_SRC,
            FIELD_CPAT => CPAT_SRC,
            FIELD_DATE => DATE_SRC,
            FIELD_INTRO => INTRO_SRC,
            FIELD_STAT => STAT_SRC,
            _ => STAT_SRC,
        };
        copy_cstr(c, dst, size, src);
        finish(c, 0);
    }

    fn fake_get_binary(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_binary),
                ssx3_ee::s14::f_003ed678__generated,
            );
        }
        let src_text = c.g[A0][0] as u32;
        let out = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        let seedw = c.lw(src_text) as u32;
        let words = (len / 4).min(16);
        for i in 0..words {
            let w = c.bus.read32(ST_SRC.wrapping_add(4 * i)) ^ seedw ^ i;
            c.sw(out.wrapping_add(4 * i), w as u64);
        }
        finish(c, 0);
    }

    fn fake_get_number(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_number),
                ssx3_ee::s14::f_003ecf30__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_NUMBER);
        finish(c, v);
    }

    fn fake_set_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_string),
                ssx3_ee::s14::f_003ec180__generated,
            );
        }
        let buf = c.g[A0][0] as u32;
        let key = c.g[A2][0] as u32;
        let value = c.g[A3][0] as u32;
        let word = key.wrapping_mul(31) ^ value;
        c.sw(buf, word as u64);
        finish(c, 0);
    }

    fn fake_net_conn_mac(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_conn_mac),
                ssx3_ee::s14::f_003f3f78__generated,
            );
        }
        finish(c, MAC_SRC as u64);
    }

    fn fake_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_hash), ssx3_ee::s14::f_003efd30__generated);
        }
        let data = c.g[A0][0] as u32;
        let len = c.g[A1][0] as u32;
        let out = c.g[A2][0] as u32;
        let n = (c.g[A3][0] as u32).min(0x21);
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for i in 0..len.min(0x100) {
            h ^= c.bus.read8(data.wrapping_add(i)) as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        for i in 0..n {
            let b = ((h >> ((i % 8) * 8)) as u8) ^ (i as u8);
            c.bus.write8(out.wrapping_add(i), b);
        }
        finish(c, 0);
    }

    fn fake_assign_cstr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_assign_cstr),
                ssx3_ee::s10::f_003184e8__generated,
            );
        }
        let idx = c.bus.read32(CFG + CFG_ACNT);
        c.bus.write32(CFG + CFG_ACNT, idx.wrapping_add(1));
        let src = c.g[A1][0] as u32;
        let h = str_hash(c, src, 64);
        c.bus.write64(JOURNAL + J_ASSIGN + 8 * (idx & 15), h);
        let dest = c.g[A0][0] as u32;
        c.sw(dest, h);
        finish(c, 0);
    }

    fn fake_assign_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_assign_copy),
                ssx3_ee::s10::f_00318448__generated,
            );
        }
        let dest = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let v = c.lw(src) as u32;
        c.sw(dest, v as u64);
        finish(c, 0);
    }

    fn fake_ctor_cstr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ctor_cstr),
                ssx3_ee::s10::f_003182d8__generated,
            );
        }
        let idx = c.bus.read32(CFG + CFG_CCNT);
        c.bus.write32(CFG + CFG_CCNT, idx.wrapping_add(1));
        let src = c.g[A1][0] as u32;
        let h = str_hash(c, src, 0x100);
        c.bus.write64(JOURNAL + J_CTOR + 8 * (idx & 7), h);
        let dest = c.g[A0][0] as u32;
        c.sw(dest, h);
        finish(c, 0);
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let p = c.g[A0][0] as u32;
        let mut len = 0u32;
        while len < 0x100 && c.bus.read8(p.wrapping_add(len)) != 0 {
            len += 1;
        }
        finish(c, len as u64);
    }

    fn fake_send_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_send_request),
                ssx3_ee::s06::f_0025b608__generated,
            );
        }
        c.bus.write64(JOURNAL + J_SEND_T0, c.g[T0][0]);
        let buf = c.g[A3][0] as u32;
        let word = c.lw(buf) as u32;
        c.bus.write64(JOURNAL + J_SEND_HASH, word as u64);
        finish(c, 0);
    }

    fn fake_query_own_stats(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query_own_stats),
                ssx3_ee::s06::f_0025cfe0__generated,
            );
        }
        finish(c, 0);
    }

    fn fake_request_news(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_request_news),
                ssx3_ee::s06::f_0025e0c8__generated,
            );
        }
        finish(c, 0);
    }

    fn fake_parse_name_suggestions(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_parse_name_suggestions),
                ssx3_ee::s06::f_0025bc48__generated,
            );
        }
        finish(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB6D8),
                fake_find,
                prev_cell(fake_find),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ED378),
                fake_get_string,
                prev_cell(fake_get_string),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ED678),
                fake_get_binary,
                prev_cell(fake_get_binary),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ECF30),
                fake_get_number,
                prev_cell(fake_get_number),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC180),
                fake_set_string,
                prev_cell(fake_set_string),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F3F78),
                fake_net_conn_mac,
                prev_cell(fake_net_conn_mac),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EFD30),
                fake_hash,
                prev_cell(fake_hash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003184E8),
                fake_assign_cstr,
                prev_cell(fake_assign_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318448),
                fake_assign_copy,
                prev_cell(fake_assign_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003182D8),
                fake_ctor_cstr,
                prev_cell(fake_ctor_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025B608),
                fake_send_request,
                prev_cell(fake_send_request),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025CFE0),
                fake_query_own_stats,
                prev_cell(fake_query_own_stats),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025E0C8),
                fake_request_news,
                prev_cell(fake_request_news),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025BC48),
                fake_parse_name_suggestions,
                prev_cell(fake_parse_name_suggestions),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run_boundary(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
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
            ssx3_ee::s06::f_0025ceb0__generated,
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
            ssx3_ee::s06::f_0025d2d8__generated,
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
                        if v == STATUS_DUPL {
                            v ^ 0x100
                        } else {
                            v
                        }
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

    // --- LobbyMan_OnLoginReply (0x25c8a8), held under Rule 4. ---------------------------------
    // Branches: status == 0 success with every persona-list shape (empty, one name, comma list,
    // trailing/double commas hitting the outer comma path, five/six names hitting the count >= 4
    // exit, long names) and CPAT present/absent, both spam flags, and all three account string
    // copies; status == "lock" with DATE/INTRO strings and the two BxString constructors; any
    // other status error event with the reloaded status; allocator mutation checks the saved
    // list head. Twin dead branches (empty segment at the outer head, comma handler seeing NUL)
    // are not reachable.

    #[test]
    fn lobby_man_on_login_reply_boundary() {
        const LISTS: &[&[u8]] = &[
            b"",
            b"A",
            b"A,B",
            b"A,B,C",
            b"A,B,C,D",
            b"A,B,C,D,E",
            b"A,B,C,D,E,F",
            b",",
            b",A",
            b"A,,B",
            b"A,B,",
            b",,,",
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZ",
            b"A,B,C,D,",
        ];
        const SPAMS: &[&[u8]] = &[b"YY", b"YN", b"NY", b"NN", b"YQ", b"Y"];
        run_boundary(
            ssx3_ee::s06::f_0025c8a8__generated,
            a_lobby_man_on_login_reply,
            0x0025_c8a8,
            48,
            &|c, r, seed| {
                init_self(c, r, seed);
                let status = match seed % 5 {
                    0 | 1 | 2 => 0,
                    3 => STATUS_LOCK,
                    _ => {
                        let v = r.next_u32() | 1;
                        if v == STATUS_LOCK || v == 0 {
                            v ^ 0x100
                        } else {
                            v
                        }
                    }
                };
                init_msg(c, r, status);
                let list = LISTS[seed as usize % LISTS.len()];
                put_str(c, PERSONA_SRC, list);
                put_str(
                    c,
                    MAIL_SRC,
                    &[b'm', b'a', b'i', b'l', b'0' + (seed % 10) as u8],
                );
                put_str(c, SPAM_SRC, SPAMS[(seed as usize / 3) % SPAMS.len()]);
                let cpat = [b'c', b'p', b'a', b't', b'-', b'A' + (seed % 26) as u8];
                put_str(c, CPAT_SRC, &cpat);
                put_str(
                    c,
                    DATE_SRC,
                    &[b'2', b'0', b'2', b'6', b'-', b'0' + (seed % 10) as u8],
                );
                put_str(c, INTRO_SRC, &[b'h', b'i', b'!', b'A' + (seed % 26) as u8]);
                c.bus.write32(CFG + CFG_HAS_CPAT, (seed / 3) % 2);
                let event = HEAP + 0x40 + 0x40 * (seed % 4);
                let node = HEAP + 0x200 + 0x40 * (seed % 4);
                put_alloc_answers(c, event, node);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
    }

    // --- LobbyMan_SelectPersona (0x25cd50), held under Rule 4. ------------------------------
    // Branches: mHaveCPAT == 0 (PERS/MID/PID tag writes) and != 0 (also CDEV = mCPAT); the
    // SendRequest timeout f12 and callback t0 are journaled; allocator mutation checks the
    // saved list head; the node+8 null guard is not exercised.

    #[test]
    fn lobby_man_select_persona_boundary() {
        run_boundary(
            ssx3_ee::s06::f_0025cd50__generated,
            a_lobby_man_select_persona,
            0x0025_cd50,
            24,
            &|c, r, seed| {
                init_self(c, r, seed);
                c.bus.write32(
                    SELF + LOBBY_HAVE_CPAT,
                    if seed % 2 == 0 { 0 } else { 1 + (seed % 3) },
                );
                for i in 0..LOBBY_CPAT_SIZE {
                    c.bus
                        .write8(SELF + LOBBY_CPAT + i, 0x30 + ((seed + i as u32) % 16) as u8);
                }
                let name = [b'P', b'A' + (seed % 26) as u8, b'0' + (seed % 10) as u8];
                put_str(c, NAME_SRC, &name);
                let mac = [b'M', b'A', b'C', b'0' + (seed % 10) as u8];
                put_str(c, MAC_SRC, &mac);
                let event = HEAP + 0x40 + 0x40 * (seed % 4);
                let node = HEAP + 0x200 + 0x40 * (seed % 4);
                put_alloc_answers(c, event, node);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(NAME_SRC);
            },
        );
    }

    // --- LobbyMan_OnOwnStatsReply (0x25d048), held under Rule 4. ----------------------------
    // Branches: status == 0 success (STAT find/get_string/get_binary, st[2]/st[3]/st[4]/st[6]
    // stores including wrapping sums, R find + get_number, RequestNews) and status != 0 failure
    // (reloaded status in the 0x102 error event with node link); allocator mutation checks the
    // saved list head. The node+8 null guard is not exercised.

    #[test]
    fn lobby_man_on_own_stats_reply_boundary() {
        run_boundary(
            ssx3_ee::s06::f_0025d048__generated,
            a_lobby_man_on_own_stats_reply,
            0x0025_d048,
            24,
            &|c, r, seed| {
                init_self(c, r, seed);
                let status = if seed % 3 == 0 { 0 } else { r.next_u32() | 1 };
                init_msg(c, r, status);
                put_str(
                    c,
                    STAT_SRC,
                    &[b'S', b'T', b'A', b'T', b'0' + (seed % 10) as u8],
                );
                for i in 0..16u32 {
                    let w = match (seed / 3 + i) % 5 {
                        0 => 0x7fff_ffff,
                        1 => 0x8000_0000,
                        2 => r.next_u32(),
                        3 => 0xffff_fffe,
                        _ => (seed.wrapping_mul(37).wrapping_add(i * 11)) as u32,
                    };
                    c.bus.write32(ST_SRC + 4 * i, w);
                }
                c.bus
                    .write64(CFG + CFG_NUMBER, r.next_u32() as u64 | (1u64 << 40));
                let event = HEAP + 0x40 + 0x40 * (seed % 4);
                let node = HEAP + 0x200 + 0x40 * (seed % 4);
                put_alloc_answers(c, event, node);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
    }

    // --- LobbyMan_CreatePersona (0x25d1b8), held under Rule 4. ------------------------------
    // Branches: mState == 0 (returns without calls) and != 0 (PERS tag write, SendRequest with
    // "cper"/state 0xa/callback 0x268ce8/timeout 20.0, persona assign with varied counts
    // including 0xffffffff wrapping, event 0xd5 and node link); allocator mutation checks the
    // saved list head. The node+8 null guard is not exercised.

    #[test]
    fn lobby_man_create_persona_boundary() {
        run_boundary(
            ssx3_ee::s06::f_0025d1b8__generated,
            a_lobby_man_create_persona,
            0x0025_d1b8,
            24,
            &|c, r, seed| {
                init_self(c, r, seed);
                c.bus.write32(
                    SELF + LOBBY_STATE,
                    if seed % 3 == 0 { 0 } else { 1 + (seed % 2) },
                );
                if seed % 8 == 0 {
                    c.bus.write32(SELF + LOBBY_NUM_PERSONAS, 0xffff_ffff);
                }
                let name = [b'P', b'B' + (seed % 26) as u8, b'0' + (seed % 10) as u8];
                put_str(c, NAME_SRC, &name);
                let event = HEAP + 0x40 + 0x40 * (seed % 4);
                let node = HEAP + 0x200 + 0x40 * (seed % 4);
                put_alloc_answers(c, event, node);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(NAME_SRC);
            },
        );
    }
}
