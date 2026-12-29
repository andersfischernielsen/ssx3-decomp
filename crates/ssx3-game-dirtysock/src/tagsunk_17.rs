//! LobbyMan account requests and connection and account reply callbacks.
//!
//! Each request owns its tag record until the send. The event list and connection fields stay
//! in guest RAM for the other lobby routines.

use crate::abi::{arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::tags::{TagRecord, tag_field_find, write_text};
use crate::tags_3::{FieldString, string_value, tag_field_get_number};
use crate::tags_4::{binary_words, text_words};
use ssx3_ee_rt::cpu::{Cpu, reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_API_SEND_COMMAND: u32 = 0x003e_8b10;
const EA_MEM_ALLOC: u32 = 0x0031_7d70;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const LOBBY_MAN_PARSE_NAME_SUGGESTIONS: u32 = 0x0025_bc48;

// --- Guest state, rodata and field offsets. ----------------------------------------------------

/// `LobbyMan`: state (`+0`), disconnected flag (`+0x10`), lobby API (`+0x54`), event list head
/// (`+0xf0`).
const L_STATE: u32 = 0x00;
const L_DISCONNECTED: u32 = 0x10;
const L_LOBBY_API: u32 = 0x54;
const L_EVENT_HEAD: u32 = 0xf0;

const ALLOC_FLAGS: u32 = 0x2000_0000;
const ALLOC_EVENT_TAG: u32 = 0x0048_0488;
const ALLOC_LIST_TAG: u32 = 0x0048_04a8;
const EVENT_VTABLE: u32 = 0x0048_12b0;
const ERROR_EVENT_VTABLE: u32 = 0x0048_1290;
const TOOY_EVENT_VTABLE: u32 = 0x0048_11f0;
const COMMAND_SUBSCRIBE: u32 = 0x0048_0848;
const KEY_SELECT: u32 = 0x7365_6c65;
const KEY_AGE: u32 = 0x004a_3098;

const STATUS_TOOY: u32 = 0x746f_6f79;
const STATUS_DUPL: u32 = 0x6475_706c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- LobbyMan_OnConnectReply. ------------------------------------------------------------------

/// `void LobbyMan_OnConnectReply(LobbyMan* self, sMessage* msg)` (0x25b848): set `mState = 1`;
/// on success (`msg+8 == 0`) send the "sele" subscription command, post a 0xc9 event to
/// `self+0xf0`; on failure post a 0x102 error event carrying the status and set `mDisconnected`.
/// Returns the old body's `v0` (the event-list head).
pub fn lobby_man_on_connect_reply(c: &mut Cpu, this: u64, msg: u64) -> R<u32> {
    let this_lo = this as u32;
    let msg_lo = msg as u32;
    c.sw(this_lo.wrapping_add(L_STATE), 1);
    let status = rd32(c, msg_lo.wrapping_add(8));

    let (head, list_node) = if status == 0 {
        let api = rd32(c, this_lo.wrapping_add(L_LOBBY_API));
        gcall(
            c,
            LOBBY_API_SEND_COMMAND,
            [api, KEY_SELECT, COMMAND_SUBSCRIBE, 0, 0],
        )?;
        let event = gcall(c, EA_MEM_ALLOC, [8, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let h = rd32(c, this_lo.wrapping_add(L_EVENT_HEAD));
        wr32(c, event, 0xc9);
        wr32(c, event.wrapping_add(4), EVENT_VTABLE);
        let node = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        (h, node)
    } else {
        let event = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let status2 = rd32(c, msg_lo.wrapping_add(8));
        let h = rd32(c, this_lo.wrapping_add(L_EVENT_HEAD));
        wr32(c, event.wrapping_add(8), status2);
        wr32(c, event, 0x102);
        wr32(c, event.wrapping_add(4), ERROR_EVENT_VTABLE);
        let node = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        (h, node)
    };
    let h = head;
    wr32(c, list_node, h);
    let next = rd32(c, h.wrapping_add(4));
    wr32(c, list_node.wrapping_add(4), next);
    let prev = rd32(c, h.wrapping_add(4));
    wr32(c, prev, list_node);
    wr32(c, h.wrapping_add(4), list_node);
    if status != 0 {
        wr32(c, this_lo.wrapping_add(L_DISCONNECTED), 1);
    }
    Ok(head)
}

// --- LobbyMan_OnCreateAccountReply. ------------------------------------------------------------

/// `void LobbyMan_OnCreateAccountReply(LobbyMan* self, sMessage* msg)` (0x25bd30): set
/// `mState = 1`; post a 0xcb event on success, a 0x102/0x4811f0 event carrying the status and the
/// reply's AGE when the status is `"tooy"`, and after parsing name suggestions on `"dupl"` (or
/// any other status) post a generic 0x102/0x481290 error event. Returns the old body's `v0` (the
/// event-list head).
pub fn lobby_man_on_create_account_reply(c: &mut Cpu, this: u64, msg: u64) -> R<u32> {
    let this_lo = this as u32;
    let msg_lo = msg as u32;
    c.sw(this_lo.wrapping_add(L_STATE), 1);
    let status = rd32(c, msg_lo.wrapping_add(8));

    let (head, list_node) = if status == 0 {
        let node = gcall(c, EA_MEM_ALLOC, [8, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let h = rd32(c, this_lo.wrapping_add(L_EVENT_HEAD));
        wr32(c, node, 0xcb);
        wr32(c, node.wrapping_add(4), EVENT_VTABLE);
        let list = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
        let probe = list.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, node);
        }
        (h, list)
    } else if status == STATUS_TOOY {
        let field_ptr = rd32(c, msg_lo.wrapping_add(0xc));
        let field = gcall(c, TAG_FIELD_FIND, [field_ptr, KEY_AGE])?;
        let age = gcall(c, TAG_FIELD_GET_NUMBER, [field, 0])?;
        let node = gcall(c, EA_MEM_ALLOC, [0x10, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let h = rd32(c, this_lo.wrapping_add(L_EVENT_HEAD));
        wr32(c, node, 0x102);
        wr32(c, node.wrapping_add(8), status);
        wr32(c, node.wrapping_add(4), TOOY_EVENT_VTABLE);
        wr32(c, node.wrapping_add(0xc), age);
        let list = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
        let probe = list.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, node);
        }
        (h, list)
    } else {
        if status == STATUS_DUPL {
            call_full(
                c,
                LOBBY_MAN_PARSE_NAME_SUGGESTIONS,
                [this, msg, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let node = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let st = rd32(c, msg_lo.wrapping_add(8));
        let h = rd32(c, this_lo.wrapping_add(L_EVENT_HEAD));
        wr32(c, node.wrapping_add(8), st);
        wr32(c, node, 0x102);
        wr32(c, node.wrapping_add(4), ERROR_EVENT_VTABLE);
        let list = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
        let probe = list.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, node);
        }
        (h, list)
    };
    let h = head;
    wr32(c, list_node, h);
    let next = rd32(c, h.wrapping_add(4));
    wr32(c, list_node.wrapping_add(4), next);
    let prev = rd32(c, h.wrapping_add(4));
    wr32(c, prev, list_node);
    wr32(c, h.wrapping_add(4), list_node);
    Ok(head)
}

// --- Lobby account requests. -----------------------------------------------------------------

const LOBBY_MAN_SEND_REQUEST: u32 = 0x0025_b608;
const LOBBY_MAN_GET_LANGUAGE: u32 = 0x0025_9198;
const NET_CONN_MAC: u32 = 0x003f_3f78;
const VOIP_MAN_GET_SHARED_STATUS: u32 = 0x0026_6f38;
const RECORD_SIZE: u32 = 0x200;
const STATE_CREATE_ACCOUNT: u64 = 4;
const STATE_LOST_BY_EMAIL: u64 = 6;
const STATE_LOST_BY_NAME: u64 = 7;
const STATE_LOGIN: u64 = 8;
const CREATE_ACCOUNT_CALLBACK: u64 = 0x0026_8bd0;
const LOST_BY_EMAIL_CALLBACK: u64 = 0x0026_8c20;
const LOST_BY_NAME_CALLBACK: u64 = 0x0026_8c48;
const LOGIN_CALLBACK: u64 = 0x0026_8c70;
const KEY_NAME: u64 = 0x004a_2f58;
const KEY_PASS: u64 = 0x004a_3040;
const KEY_MAIL: u64 = 0x004a_3050;

struct AccountRequest {
    state: u64,
    command: [u8; 4],
    callback: u64,
    event: u32,
    vtable_first: bool,
}

/// Queue an event of `size` bytes at the tail of the lobby's event list. `fill` writes the event
/// and answers what `v0` holds while the list node is allocated. Returns the list head and leaves
/// the former tail in `v1`, as the original does.
pub(crate) fn post_event(
    c: &mut Cpu,
    this: u32,
    size: u32,
    fill: impl FnOnce(&mut Cpu, u32) -> u64,
) -> R<u64> {
    let event = alloc_event(c, size)?;
    let head = event_list(c, this);
    c.g[V0][0] = fill(c, event);
    queue_event(c, head, event)
}

pub(crate) fn alloc_event(c: &mut Cpu, size: u32) -> R<u32> {
    gcall(c, EA_MEM_ALLOC, [size, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])
}

/// The head of the lobby's event list.
pub(crate) fn event_list(c: &mut Cpu, this: u32) -> u64 {
    c.lw(this.wrapping_add(L_EVENT_HEAD))
}

/// Link `event` at the end of the list at `head` and return `head`.
pub(crate) fn queue_event(c: &mut Cpu, head: u64, event: u32) -> R<u64> {
    c.g[V1][0] = head;
    let node = gcall(c, EA_MEM_ALLOC, [12, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
    if node.wrapping_add(8) != 0 {
        wr32(c, node.wrapping_add(8), event);
    }
    c.sw(node, head);
    let back = (head as u32).wrapping_add(4);
    let tail = c.lw(back);
    c.sw(node.wrapping_add(4), tail);
    let prev = rd32(c, back);
    wr32(c, prev, node);
    wr32(c, back, node);
    c.g[V1][0] = tail;
    Ok(head)
}

/// Queue an event that carries only its type.
pub(crate) fn post_plain_event(c: &mut Cpu, this: u32, event_type: u32) -> R<u64> {
    post_event(c, this, 8, |c, event| {
        wr32(c, event, event_type);
        wr32(c, event.wrapping_add(4), EVENT_VTABLE);
        sx(EVENT_VTABLE)
    })
}

const EVENT_ERROR: u32 = 0x102;

/// Queue an error event with a status that is already known.
pub(crate) fn post_error(c: &mut Cpu, this: u32, status: u64) -> R<u64> {
    post_event(c, this, 12, |c, event| {
        wr32(c, event, EVENT_ERROR);
        wr32(c, event.wrapping_add(4), ERROR_EVENT_VTABLE);
        c.sw(event.wrapping_add(8), status);
        sx(ERROR_EVENT_VTABLE)
    })
}

/// Queue an error event with the status that `msg` holds once the event is allocated.
pub(crate) fn post_reply_error(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    let event = alloc_event(c, 12)?;
    let status = reply_status(c, msg);
    let head = event_list(c, this);
    c.sw(event.wrapping_add(8), status);
    wr32(c, event, EVENT_ERROR);
    wr32(c, event.wrapping_add(4), ERROR_EVENT_VTABLE);
    c.g[V0][0] = sx(ERROR_EVENT_VTABLE);
    queue_event(c, head, event)
}

// --- Reading a server reply (`sMessage`: status at `+8`, tag record at `+0xc`). ----------------

pub(crate) const EMPTY_STRING: u32 = 0x004a_2f40;

pub(crate) fn reply_status(c: &mut Cpu, msg: u32) -> u64 {
    c.lw(msg.wrapping_add(8))
}

/// The value of `key`, or null.
pub(crate) fn reply_field(c: &mut Cpu, msg: u32, key: u32) -> u32 {
    let record = c.lw(msg.wrapping_add(0xc)) as u32;
    tag_field_find(c, record, key)
}

/// The size of the buffer for a text that has no smaller limit.
pub(crate) const TEXT_SIZE: i64 = 0x100;

pub(crate) fn reply_text(c: &mut Cpu, msg: u32, key: u32) -> FieldString {
    reply_string(c, msg, key, TEXT_SIZE)
}

/// At most `limit - 1` characters of `key`. A missing key reads as an empty text.
pub(crate) fn reply_string(c: &mut Cpu, msg: u32, key: u32, limit: i64) -> FieldString {
    let field = reply_field(c, msg, key);
    string_value(c, field, limit, EMPTY_STRING)
}

pub(crate) fn reply_number(c: &mut Cpu, msg: u32, key: u32, default: u64) -> u64 {
    let field = reply_field(c, msg, key);
    tag_field_get_number(c, field, default)
}

/// How many words the game reads from a player's record. It uses four of the first seven.
const RECORD_WORDS: usize = 16;
const LONG_WORDS: u64 = 0x004a_2f30; // "l*"

/// A player's record, sent as a list of hexadecimal words.
pub(crate) struct GameStats {
    pub wins: u32,
    pub games: u32,
    pub disconnects: u32,
}

impl GameStats {
    pub(crate) fn from_text(c: &mut Cpu, text: &[u8]) -> Self {
        Self::from_words(text_words(c, text, LONG_WORDS))
    }

    /// The record at `data`, or zeros if that is null.
    pub(crate) fn from_field(c: &mut Cpu, data: u64) -> Self {
        Self::from_words(binary_words(c, data, LONG_WORDS))
    }

    fn from_words(words: Option<[u32; RECORD_WORDS]>) -> Self {
        let [_, _, wins, losses, draws, _, disconnects, ..] =
            words.expect("the template fills every word");
        Self {
            wins,
            games: wins.wrapping_add(losses).wrapping_add(draws),
            disconnects,
        }
    }
}

/// Have the string routine `target` (a constructor or an assignment) copy `text` into the
/// `cBXString` at `string`. It reads the text at `at`, in the caller's frame.
pub(crate) fn set_string(c: &mut Cpu, target: u32, string: u32, at: u32, text: &[u8]) -> R<()> {
    write_text(c, at, text);
    gcall(c, target, [string, at])?;
    Ok(())
}

pub(crate) const C_BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
pub(crate) const C_BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;

/// The loop heads of a name list, where a due event is delivered.
pub(crate) struct NameLoops {
    pub next_name: u32,
    pub next_byte: u32,
}

/// Assign the names in the comma-separated `list` to the strings at `slots` and count them at
/// `count`. The count is reloaded after each name. Four names are the most.
pub(crate) fn assign_names(
    c: &mut Cpu,
    loops: NameLoops,
    count: u32,
    slots: u32,
    mut at: u32,
    mut list: &[u8],
) -> R<()> {
    const MAX_NAMES: i64 = 4;
    wr32(c, count, 0);
    while !list.is_empty() {
        let comma = list.iter().position(|&byte| byte == b',');
        let name = &list[..comma.unwrap_or(list.len())];
        for _ in name.iter().skip(1) {
            if event_due(c) {
                deliver_event_here(c, loops.next_byte);
            }
        }
        let n = rd32(c, count);
        wr32(c, count, n.wrapping_add(1));
        c.g[V0][0] = sx(n.wrapping_add(1));
        let slot = slots.wrapping_add(n.wrapping_shl(2));
        set_string(c, C_BX_STRING_ASSIGN_CSTR, slot, at, name)?;
        let used = name.len() + usize::from(comma.is_some());
        list = &list[used..];
        at = at.wrapping_add(used as u32);
        if list.is_empty() {
            break;
        }
        if c.lw(count) as i64 >= MAX_NAMES {
            c.g[V0][0] = 0;
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loops.next_name);
        }
    }
    Ok(())
}

/// Send one account request, then queue its event. Only the send sees a pointer to the record,
/// lent at the base of the old `frame`-byte frame.
fn account_request(
    c: &mut Cpu,
    this: u64,
    frame: u32,
    request: AccountRequest,
    build: impl FnOnce(&mut Cpu, &mut TagRecord) -> R<u64>,
) -> R<u64> {
    let mut record = TagRecord::new(RECORD_SIZE);
    let last_set = build(c, &mut record)?;
    lend(c, frame, |c, base| {
        record.lend(c, base);
        c.g[V0][0] = last_set;
        c.f[12] = 20.0f32.to_bits();
        c.g[A0][0] = this;
        c.g[A1][0] = request.state;
        c.g[A2][0] = sx(u32::from_be_bytes(request.command));
        c.g[A3][0] = sx(base);
        c.g[T0][0] = request.callback;
        call_ptr(c, LOBBY_MAN_SEND_REQUEST, JOB_RA)
    })?;

    let head = if request.vtable_first {
        // Login writes the vtable first and loads the page of the allocation label into v0.
        post_event(c, this as u32, 8, |c, event| {
            wr32(c, event.wrapping_add(4), EVENT_VTABLE);
            wr32(c, event, request.event);
            0x0048_0000
        })?
    } else {
        post_plain_event(c, this as u32, request.event)?
    };
    Ok(head)
}

/// `void* LobbyMan_CreateAccount(LobbyMan* self, const void* info)` (0x25b9c8).
/// Format the contact preferences, gender and birth date
/// before building the account record. PMAIL is optional according to its cBXString length.
fn lobby_man_create_account(c: &mut Cpu, this: u64, info: u32) -> R<u64> {
    const ACCOUNT_NAME: u32 = 0;
    const PASSWORD: u32 = 4;
    const MAIL: u32 = 0xc;
    const PARENT_MAIL: u32 = 0x10;
    const MONTH: u32 = 0x28;
    const DAY: u32 = 0x2c;
    const YEAR: u32 = 0x30;
    const GENDER: u32 = 0x34;
    const SPAM0: u32 = 0x38;
    const SPAM1: u32 = 0x3c;
    const SPAM_FORMAT: u32 = 0x004a_3030;
    const GENDER_FORMAT: u32 = 0x004a_3038;
    const BIRTH_FORMAT: u32 = 0x0048_0870;
    const KEY_SPAM: u64 = 0x004a_3048;
    const KEY_PMAIL: u64 = 0x004a_3058;
    const KEY_GEND: u64 = 0x004a_3060;
    const KEY_BORN: u64 = 0x004a_3068;
    const KEY_DEFPER: u64 = 0x004a_3070;
    const KEY_ALTS: u64 = 0x004a_3078;
    const KEY_MINAGE: u64 = 0x004a_3080;
    const KEY_LANG: u64 = 0x004a_2fe0;

    let request = AccountRequest {
        state: STATE_CREATE_ACCOUNT,
        vtable_first: false,
        command: *b"acct",
        callback: CREATE_ACCOUNT_CALLBACK,
        event: 0xca,
    };
    account_request(c, this, 0x2b0, request, |c, record| {
        let field = |c: &mut Cpu, offset| c.lw(info.wrapping_add(offset));
        let yn = |flag: u64| Arg::Int(u64::from(if flag != 0 { b'Y' } else { b'N' }));
        let prefs = [yn(field(c, SPAM0)), yn(field(c, SPAM1))];
        let spam = sprintf_guest_format(c, SPAM_FORMAT, &prefs);
        let sex = if field(c, GENDER) == 0 { b'M' } else { b'F' };
        let gender = sprintf_guest_format(c, GENDER_FORMAT, &[Arg::Int(sex as u64)]);
        let day = field(c, DAY);
        let year = field(c, YEAR);
        let month = field(c, MONTH);
        let date = [Arg::Int(year), Arg::Int(month), Arg::Int(day)];
        let born = sprintf_guest_format(c, BIRTH_FORMAT, &date);

        let name = field(c, ACCOUNT_NAME);
        record.set_string(c, KEY_NAME, name)?;
        let password = field(c, PASSWORD);
        record.set_string(c, KEY_PASS, password)?;
        record.set_bytes(c, KEY_SPAM, &spam)?;
        let mail = field(c, MAIL);
        record.set_string(c, KEY_MAIL, mail)?;
        let parent = field(c, PARENT_MAIL);
        if c.lw((parent as u32).wrapping_sub(8)) != 0 {
            record.set_string(c, KEY_PMAIL, parent)?;
        }
        record.set_bytes(c, KEY_GEND, &gender)?;
        record.set_bytes(c, KEY_BORN, &born)?;
        record.set_number(c, KEY_DEFPER, 0)?;
        record.set_number(c, KEY_ALTS, 4)?;
        let age = record.set_number(c, KEY_MINAGE, 13)?;
        c.g[V0][0] = age;
        gcall(c, LOBBY_MAN_GET_LANGUAGE, [])?;
        let language = c.g[V0][0];
        record.set_string(c, KEY_LANG, language)
    })
}

/// `void* LobbyMan_SendLostByEmail(LobbyMan* self, const char* email)` (0x25c1e0) and
/// `void* LobbyMan_SendLostByName(LobbyMan* self, const char* name)` (0x25c3f8).
/// Identify the account by one field.
fn lobby_man_send_lost(c: &mut Cpu, this: u64, value: u64, by_email: bool) -> R<u64> {
    let (key, state, callback, event) = if by_email {
        (KEY_MAIL, STATE_LOST_BY_EMAIL, LOST_BY_EMAIL_CALLBACK, 0xd1)
    } else {
        (KEY_NAME, STATE_LOST_BY_NAME, LOST_BY_NAME_CALLBACK, 0xd0)
    };
    let request = AccountRequest {
        state,
        vtable_first: false,
        command: *b"lost",
        callback,
        event,
    };
    account_request(c, this, 0x260, request, |c, record| {
        record.set_string(c, key, value)
    })
}

/// The HWFLAG bits advertised by this client, and the HWMASK bits it can report.
fn login_hardware(c: &mut Cpu) -> R<(u64, u64)> {
    const GP_COMM: u32 = 0x238;
    const COMM_FLAGS: u32 = 0x30;
    const GP_SLOTS: u32 = 0x300;
    const GP_VOIP: u32 = 0x304;
    const SLOT_COUNT: u32 = 8;
    const SLOT_SIZE: u32 = 0x8c;
    const SLOT_FLAGS: u32 = 0x88;
    const SCAN_HEAD: u32 = 0x0025_c740;
    const HW_KEYBOARD: u64 = 0x800;
    const HW_VOICE: u64 = 0x100;
    const HW_CONNECTION_4: u64 = 4;
    const HW_CONNECTION_8: u64 = 0x20;
    const HW_CONNECTION_16: u64 = 0x1_0000;
    const CONNECTION_MASK: u64 = HW_CONNECTION_4 | HW_CONNECTION_8 | HW_CONNECTION_16;
    let gp = c.g[GP][0] as u32;
    let comm = rd32(c, gp.wrapping_sub(GP_COMM));
    let connection = rd32(c, comm.wrapping_add(COMM_FLAGS));
    let mut flags = 0;
    let mut mask = HW_KEYBOARD | HW_VOICE;
    if connection != 1 {
        mask |= CONNECTION_MASK;
        flags |= u64::from(connection) & HW_CONNECTION_4;
        if connection & 0x10 != 0 {
            flags |= HW_CONNECTION_16;
        }
        if connection & 8 != 0 {
            flags |= HW_CONNECTION_8;
        }
    }
    let slots = rd32(c, gp.wrapping_add(GP_SLOTS));
    let voip = rd32(c, gp.wrapping_add(GP_VOIP));
    let mut at = slots.wrapping_add(SLOT_FLAGS);
    // At the status call v0 is 1 on the first hit, the slot address on later hits,
    // or the stride on exhaustion. A callee that unwinds can leave it untouched.
    let mut scan_result = sx(SLOT_SIZE);
    for i in 0..SLOT_COUNT {
        if rd32(c, at) & 1 != 0 {
            flags |= HW_KEYBOARD;
            scan_result = if i == 0 {
                1
            } else {
                sx(at.wrapping_sub(SLOT_FLAGS))
            };
            break;
        }
        at = at.wrapping_add(SLOT_SIZE);
        if i != 0 && event_due(c) {
            deliver_event_here(c, SCAN_HEAD);
        }
    }
    c.g[V0][0] = scan_result;
    let status = gcall(c, VOIP_MAN_GET_SHARED_STATUS, [voip])?;
    if status & 0x10 != 0 {
        flags |= HW_VOICE;
    }
    Ok((flags, mask))
}

/// `void* LobbyMan_Login(LobbyMan* self)` (0x25c610).
/// Send credentials, the MAC, product ID and hardware bits for "auth".
fn lobby_man_login(c: &mut Cpu, this: u64) -> R<u64> {
    const USER_NAME: u32 = 0x48;
    const PASSWORD: u32 = 0x4c;
    const KEY_TOS: u64 = 0x004a_30c0;
    const KEY_MID: u64 = 0x004a_30c8;
    const KEY_PID: u64 = 0x004a_30d0;
    const PRODUCT: u64 = 0x0048_13a0;
    const KEY_HWFLAG: u64 = 0x004a_30d8;
    const KEY_HWMASK: u64 = 0x004a_30e0;
    let request = AccountRequest {
        state: STATE_LOGIN,
        vtable_first: true,
        command: *b"auth",
        callback: LOGIN_CALLBACK,
        event: 0xd3,
    };
    account_request(c, this, 0x2c0, request, |c, record| {
        let name = c.lw((this as u32).wrapping_add(USER_NAME));
        record.set_string(c, KEY_NAME, name)?;
        let password = c.lw((this as u32).wrapping_add(PASSWORD));
        record.set_string(c, KEY_PASS, password)?;
        let tos = record.set_number(c, KEY_TOS, 1)?;
        c.g[V0][0] = tos;
        gcall(c, NET_CONN_MAC, [])?;
        let mac = c.g[V0][0];
        record.set_string(c, KEY_MID, mac)?;
        record.set_string(c, KEY_PID, PRODUCT)?;
        let (flags, mask) = login_hardware(c)?;
        record.set_number(c, KEY_HWFLAG, flags)?;
        record.set_number(c, KEY_HWMASK, mask)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_on_connect_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_connect_reply(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_lobby_man_on_create_account_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_create_account_reply(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn done_u64(c: &mut Cpu, ra: u64, result: R<u64>) {
    if let Ok(v) = result {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_create_account(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = lobby_man_create_account(c, arg64(c, 0), arg64(c, 1) as u32);
    done_u64(c, ra, result);
}

fn a_lobby_man_send_lost_by_email(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = lobby_man_send_lost(c, arg64(c, 0), arg64(c, 1), true);
    done_u64(c, ra, result);
}

fn a_lobby_man_send_lost_by_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = lobby_man_send_lost(c, arg64(c, 0), arg64(c, 1), false);
    done_u64(c, ra, result);
}

fn a_lobby_man_login(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = lobby_man_login(c, arg64(c, 0));
    done_u64(c, ra, result);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_b848,
        a_lobby_man_on_connect_reply,
        "LobbyMan_OnConnectReply",
    ),
    (
        0x0025_bd30,
        a_lobby_man_on_create_account_reply,
        "LobbyMan_OnCreateAccountReply",
    ),
    (
        0x0025_b9c8,
        a_lobby_man_create_account,
        "LobbyMan_CreateAccount",
    ),
    (
        0x0025_c1e0,
        a_lobby_man_send_lost_by_email,
        "LobbyMan_SendLostByEmail",
    ),
    (
        0x0025_c3f8,
        a_lobby_man_send_lost_by_name,
        "LobbyMan_SendLostByName",
    ),
    (0x0025_c610, a_lobby_man_login, "LobbyMan_Login"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_17`).
    const GATE: u32 = DATA + 0x29e0;
    const MAGIC: u32 = 0x5e21_002f;

    // Journal and fixture words: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;
    const J_T0: u32 = JOURNAL;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_RES: u32 = 0x08; // 8 x u64
    const CFG_SEND_RET: u32 = 0x50;
    const CFG_FIND_RET: u32 = 0x58;
    const CFG_GETNUM_RET: u32 = 0x60;
    const CFG_PARSE_RET: u32 = 0x68;

    const OBJ: u32 = DATA + 0x20000;
    const MSG: u32 = DATA + 0x20200;
    const HEAD: u32 = DATA + 0x20400;
    const TAIL: u32 = DATA + 0x20500;
    const NODE_A: u32 = DATA + 0x21000;
    const NODE_B: u32 = DATA + 0x22000;
    const FIELD: u32 = DATA + 0x23000;
    const API: u32 = DATA + 0x24000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn set_v0(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(0x100 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x40 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($install:ident, $gate:expr, $magic:expr; $($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32($gate) != $magic {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn $install(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32($gate, $magic);
            }
        };
    }

    gated_fakes! {
        arm, GATE, MAGIC;
        fake_cmem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
            c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG + CFG_ALLOC_RES + 8 * (n % 8));
            set_v0(c, v)
        };
        fake_lobby_api_send_command s14 OVERRIDE_003E8B10 f_003e8b10__generated |c| {
            c.bus.write64(J_T0, c.g[T0][0]);
            let v = c.bus.read64(CFG + CFG_SEND_RET);
            set_v0(c, v)
        };
        fake_tag_field_find s14 OVERRIDE_003EB6D8 f_003eb6d8__generated |c| {
            let v = c.bus.read64(CFG + CFG_FIND_RET);
            set_v0(c, v)
        };
        fake_tag_field_get_number s14 OVERRIDE_003ECF30 f_003ecf30__generated |c| {
            let v = c.bus.read64(CFG + CFG_GETNUM_RET);
            set_v0(c, v)
        };
        fake_lobby_man_parse_name_suggestions s06 OVERRIDE_0025BC48 f_0025bc48__generated |c| {
            let v = c.bus.read64(CFG + CFG_PARSE_RET);
            set_v0(c, v)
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

    // --- LobbyMan_OnConnectReply. -------------------------------------------------------------
    // Branches: success (status 0: subscription command, 0xc9 event), failure (nonzero status,
    // including sign-extended negative words: 0x102 event with the status, disconnected flag
    // set), head with a self or separate next node, whole-pointer/whole-word stores. The
    // placement-new guard `node + 8 == 0` needs an allocation answer of 0xfffffff8 (invalid
    // address) and is not exercised.

    pair!(
        old_on_connect_reply,
        new_on_connect_reply,
        ssx3_ee::s06::f_0025b848__generated,
        a_lobby_man_on_connect_reply
    );

    #[test]
    fn lobby_man_on_connect_reply_boundary() {
        run_case(
            old_on_connect_reply,
            new_on_connect_reply,
            0x0025_b848,
            64,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x120 / 4);
                fill(c, r, MSG, 0x40 / 4);
                fill(c, r, HEAD, 0x40 / 4);
                fill(c, r, TAIL, 0x40 / 4);
                fill(c, r, NODE_A, 0x40 / 4);
                fill(c, r, NODE_B, 0x40 / 4);
                put32(c, OBJ + L_LOBBY_API, API);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                put32(c, OBJ + L_DISCONNECTED, 0x5a5a_5a5a);
                put32(c, HEAD, HEAD);
                put32(c, HEAD + 4, if seed % 3 == 0 { HEAD } else { TAIL });
                put32(c, TAIL, TAIL);
                let status = match seed % 6 {
                    0 | 1 => 0,
                    2 => 0x2a,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => seed.wrapping_mul(0x0101_0101) | 1,
                };
                put32(c, MSG + 8, status);
                put64(c, CFG + CFG_ALLOC_RES, NODE_A as u64);
                put64(c, CFG + CFG_ALLOC_RES + 8, NODE_B as u64);
                put64(c, CFG + CFG_SEND_RET, pick_full(r, seed));
                c.g[A0][0] = 0x1111_2222_0000_0000u64 | OBJ as u64;
                c.g[A1][0] = 0x3333_4444_0000_0000u64 | MSG as u64;
            },
        );
    }

    // --- LobbyMan_OnCreateAccountReply. ------------------------------------------------------
    // Branches: success (0xcb event), "tooy" (Status, AGE and 0x102/0x4811f0 event with the
    // TagFieldFind/TagFieldGetNumber calls), "dupl" (LobbyMan_ParseNameSuggestions call with the
    // whole 64-bit self/msg lanes, then the generic 0x102/0x481290 event), other status, and the
    // shared list insertion. The placement-new guard `node + 8 == 0` needs an allocation answer
    // of 0xfffffff8 (invalid address) and is not exercised.

    pair!(
        old_on_create_account_reply,
        new_on_create_account_reply,
        ssx3_ee::s06::f_0025bd30__generated,
        a_lobby_man_on_create_account_reply
    );

    #[test]
    fn lobby_man_on_create_account_reply_boundary() {
        run_case(
            old_on_create_account_reply,
            new_on_create_account_reply,
            0x0025_bd30,
            96,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x140 / 4);
                fill(c, r, MSG, 0x40 / 4);
                fill(c, r, HEAD, 0x40 / 4);
                fill(c, r, TAIL, 0x40 / 4);
                fill(c, r, NODE_A, 0x40 / 4);
                fill(c, r, NODE_B, 0x40 / 4);
                fill(c, r, FIELD, 0x20 / 4);
                put32(c, OBJ, 0x5a5a_5a5a);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                put32(c, HEAD, HEAD);
                put32(c, HEAD + 4, if seed % 3 == 0 { HEAD } else { TAIL });
                put32(c, TAIL, TAIL);
                put32(c, MSG + 0xc, FIELD);
                let status = match seed % 8 {
                    0 | 1 => 0,
                    2 | 3 => STATUS_TOOY,
                    4 | 5 => STATUS_DUPL,
                    6 => 0x2a,
                    _ => 0x8000_0001,
                };
                put32(c, MSG + 8, status);
                put64(c, CFG + CFG_ALLOC_RES, NODE_A as u64);
                put64(c, CFG + CFG_ALLOC_RES + 8, NODE_B as u64);
                put64(c, CFG + CFG_FIND_RET, FIELD as u64);
                put64(c, CFG + CFG_GETNUM_RET, pick_full(r, seed));
                put64(c, CFG + CFG_PARSE_RET, pick_full(r, seed / 3));
                c.g[A0][0] = 0x1111_2222_0000_0000u64 | OBJ as u64;
                c.g[A1][0] = 0x3333_4444_0000_0000u64 | MSG as u64;
            },
        );
    }

    const REQUEST_GATE: u32 = DATA + 0x10a40;
    const REQUEST_MAGIC: u32 = 0x25c6_fa17;
    const STOP: u32 = CFG + 0x80;
    const KEEP: u32 = CFG + 0x84;
    const CALLS: u32 = CFG + 0x88;
    const VOICE: u32 = CFG + 0x8c;
    const SCANS: u32 = CFG + 0x90;
    const SCAN_CHECKS: u32 = CFG + 0x94;
    const EVENT: u32 = NODE_A + 0x24;
    const NODE: u32 = NODE_B + 0x28;
    const MANAGER: u32 = OBJ + 0x14;
    const LIST: u32 = 0x8000_0000 | (HEAD + 0x38);
    const MAILBOX: u32 = DATA + 0x2_500c;
    const MAC: u32 = DATA + 0x2_5108;
    const SENT: u32 = DATA + 0x1_2000;
    const VU: u32 = DATA + 0x1_3000;
    const UNWOUND: u32 = 0xdead_0100;

    fn request_call(c: &mut Cpu, answer: u64) {
        let i = c.bus.read32(CALLS);
        c.bus.write32(CALLS, i + 1);
        c.bus
            .write64(JOURNAL + 16 * i, crate::tags::sp_token(c.g[SP][0]));
        c.bus
            .write64(JOURNAL + 16 * i + 8, crate::tags::sp_token(c.g[V0][0]));
        if c.bus.read32(KEEP) != i {
            c.g[V0][0] = answer;
        }
        c.pc = if c.bus.read32(STOP) == i {
            UNWOUND + 4 * i
        } else {
            c.g[RA][0] as u32
        };
    }

    // Only the outer sprintf is folded. Use the installed formatter and actual vararg slots.
    fn request_sprintf(c: &mut Cpu) {
        let args = [A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let result = ssx3_game_sys::printf::sprintf_entry(
            c,
            c.g[A0][0] as u32,
            c.g[A1][0] as u32,
            &args,
            c.g[SP][0] as u32,
        );
        set_ret(c, result);
        c.pc = c.g[RA][0] as u32;
    }

    gated_fakes! {
        arm_requests, REQUEST_GATE, REQUEST_MAGIC;
        format_account s15 OVERRIDE_00417828 f_00417828__generated |c| {
            fakes::fold(c, request_sprintf)
        };
        get_language s06 OVERRIDE_00259198 f_00259198__generated |c| {
            request_call(c, 0x004a_2f18)
        };
        get_mac s14 OVERRIDE_003F3F78 f_003f3f78__generated |c| {
            request_call(c, 0x7654_3210_0000_0000 | sx(MAC))
        };
        voip_status s07 OVERRIDE_00266F38 f_00266f38__generated |c| {
            c.bus.write64(JOURNAL + 0x180, c.g[A0][0]);
            let voice = c.bus.read32(VOICE);
            request_call(c, sx(voice))
        };
        send_request s06 OVERRIDE_0025B608 f_0025b608__generated |c| {
            for (i, r) in [A0, A1, A2, A3, T0].into_iter().enumerate() {
                c.bus.write64(SENT + 8 * i as u32, crate::tags::sp_token(c.g[r][0]));
            }
            for i in 0..4 {
                c.bus.write32(SENT + 0x240 + 4 * i, c.f[12 + i as usize]);
            }
            let ptr = c.g[A3][0] as u32;
            let mut n = 0;
            loop {
                assert!(n < 0x200);
                let byte = c.bus.read8(ptr.wrapping_add(n));
                c.bus.write8(SENT + 0x30 + n, byte);
                if byte == 0 {
                    break;
                }
                n += 1;
            }
            c.bus.write32(SENT + 0x2c, n);
            request_call(c, 0x1357_beef_0000_0000 | sx(EVENT + 0x40))
        };
        allocate_request s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
            c.bus.write32(CFG + CFG_ALLOC_CNT, n + 1);
            // Only a load between these two allocations sees LIST.
            c.bus.write32(MANAGER + 0xf0, if n == 0 { LIST } else { HEAD });
            let value = c.bus.read64(CFG + CFG_ALLOC_RES + 8 * n);
            request_call(c, value)
        };
    }

    fn capture_request(c: &mut Cpu, run: GuestFn) {
        run(c);
        assert_eq!(c.bus.read32(SCANS), c.bus.read32(SCAN_CHECKS));
        let stop = c.bus.read32(STOP);
        if stop != u32::MAX {
            if c.bus.read32(CFG + CFG_ALLOC_CNT) == 2 {
                c.bus.write64(RESULT + 8, c.g[V1][0]);
            }
            assert_eq!(c.pc, UNWOUND + 4 * stop);
            assert_eq!(c.bus.read32(CALLS), stop + 1);
        } else {
            c.bus.write64(RESULT + 8, c.g[V1][0]);
            c.bus.write64(RESULT + 16, c.g[RA][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus
            .write64(RESULT + 24, crate::tags::sp_token(c.g[SP][0]));
        c.bus.write32(RESULT + 32, c.pc);
        c.bus.write32(RESULT + 36, c.f[0]);
        crate::tags::journal_vectors(c, VU);
    }

    fn request_string(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &byte) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, byte);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    // Normal cases include a name too long for the record, null (delete), empty, and escaped.
    // At the end, leave v0 intact at each call in turn, on both return and unwind.
    fn setup_request(c: &mut Cpu, seed: u32, entry: u32, normal: u32, calls: u32) {
        use crate::difftest::{GAME_GP, elf_image};
        const INFO: u32 = MSG + 0x28;
        const NAME: u32 = DATA + 0x2_6044;
        const PASS: u32 = DATA + 0x2_6408;
        const PARENT: u32 = DATA + 0x2_651c;
        let mut rng = prepare(c, seed, entry);
        elf_image(c);
        crate::tags::writer_fixture(c);
        arm_requests(c);
        c.g[V0][0] = 0x1234_5678_fedc_ba98;
        c.g[A0][0] = 0x5a5a_aa55_0000_0000 | sx(MANAGER);
        for i in (1..=16).chain([18, 22]) {
            c.vu0().write_ctrl(i, rng.next_u32());
        }
        let extra = seed.wrapping_sub(normal);
        let keep = if seed < normal {
            u32::MAX
        } else {
            extra % calls
        };
        let stop = if seed >= normal + calls {
            keep
        } else {
            u32::MAX
        };
        put32(c, KEEP, keep);
        put32(c, STOP, stop);
        fill(c, &mut rng, crate::difftest::SP - 0x2c0, 0x2c0 / 4);
        fill(c, &mut rng, SENT, 0x240 / 4);
        fill(c, &mut rng, EVENT, 4);
        fill(c, &mut rng, NODE, 4);
        put32(c, MANAGER + 0xf0, TAIL);
        put32(c, LIST, LIST);
        put32(c, LIST + 4, if seed % 2 == 0 { LIST } else { TAIL + 0x28 });
        put64(c, CFG + CFG_ALLOC_RES, 0x1234_5678_0000_0000 | sx(EVENT));
        // Invalid allocation answer for the node+8 == 0 placement guard.
        let node = if seed == 3 { sx(0xffff_fff8) } else { sx(NODE) };
        put64(c, CFG + CFG_ALLOC_RES + 8, node);
        request_string(c, PASS, b"secret=%:");
        request_string(c, MAILBOX, b"rider@example.test");
        request_string(c, PARENT, b"parent@example.test");
        request_string(c, MAC, b"$0123456789ab");
        let name = match seed {
            0 => 0,
            1 => {
                request_string(c, NAME, &[b'x'; 520]);
                NAME
            }
            2 => {
                request_string(c, NAME, b"");
                NAME
            }
            3 => {
                request_string(c, NAME, &[b'x'; 505]);
                NAME
            }
            _ => {
                request_string(c, NAME, b"big air:80%");
                NAME
            }
        };
        match entry {
            0x0025_b9c8 => {
                // The `sprintf` formats of the opt-ins, the gender and the birth date (game
                // data): the old body prints them into 16-byte buffers on its stack, which a
                // format of hash words overruns.
                crate::difftest::put_c_str(c, 0x004a_3030, "%c%c");
                crate::difftest::put_c_str(c, 0x004a_3038, "%c");
                crate::difftest::put_c_str(c, 0x0048_0870, "%04d%02d%02d");
                c.g[A1][0] = 0x1122_3344_0000_0000 | sx(INFO);
                put32(c, INFO, name);
                put32(c, INFO + 4, PASS);
                put32(c, INFO + 0xc, MAILBOX);
                put32(c, INFO + 0x10, PARENT);
                put32(
                    c,
                    PARENT - 8,
                    if seed == 6 { 0x10000 } else { 19 * (seed % 2) },
                );
                put32(c, INFO + 0x28, 1 + seed % 12);
                put32(c, INFO + 0x2c, 28 - seed % 27);
                put32(c, INFO + 0x30, 1970 + seed);
                put32(c, INFO + 0x34, seed / 2 % 2);
                put32(c, INFO + 0x38, seed / 4 % 2);
                put32(c, INFO + 0x3c, seed / 8 % 2);
            }
            0x0025_c610 => {
                const COMM: u32 = DATA + 0x2_700c;
                const SLOTS: u32 = DATA + 0x2_8038;
                put32(c, MANAGER + 0x48, name);
                put32(c, MANAGER + 0x4c, PASS);
                put32(c, GAME_GP - 0x238, COMM);
                // Bit zero is ignored in a combination even though 1 alone is special.
                put32(c, COMM + 0x30, [1, 0, 4, 8, 16, 28, 5][(seed % 7) as usize]);
                put32(c, GAME_GP + 0x300, SLOTS);
                put32(c, GAME_GP + 0x304, API + 0x20);
                let flagged = seed / 7 % 9;
                for i in 0..8 {
                    put32(c, SLOTS + i * 0x8c + 0x88, if i == flagged { 3 } else { 2 });
                }
                put32(c, VOICE, if seed / 63 % 2 == 0 { 2 } else { 0x12 });
                if seed < normal {
                    put32(c, SCAN_CHECKS, flagged.saturating_sub(1));
                    c.next_event = 0;
                    c.hooks.event = |c| {
                        assert!(c.cycles < crate::difftest::cycle_budget());
                        if c.pc == 0x0025_c740 {
                            let n = c.bus.read32(SCANS);
                            c.bus.write32(SCANS, n + 1);
                        }
                        false
                    };
                }
            }
            _ => {
                c.g[A1][0] = if name == 0 {
                    0
                } else {
                    0x1122_3344_0000_0000 | sx(name)
                }
            }
        }
    }

    // PMAIL, gender and both opt-ins vary independently.
    #[test]
    fn lobby_man_create_account_boundary() {
        fakes::boundary(
            |c| capture_request(c, ssx3_ee::s06::f_0025b9c8__generated),
            |c| capture_request(c, a_lobby_man_create_account),
            40,
            &|c, seed| setup_request(c, seed, 0x0025_b9c8, 32, 4),
        );
    }

    #[test]
    fn lobby_man_send_lost_by_email_boundary() {
        fakes::boundary(
            |c| capture_request(c, ssx3_ee::s06::f_0025c1e0__generated),
            |c| capture_request(c, a_lobby_man_send_lost_by_email),
            14,
            &|c, seed| setup_request(c, seed, 0x0025_c1e0, 8, 3),
        );
    }

    #[test]
    fn lobby_man_send_lost_by_name_boundary() {
        fakes::boundary(
            |c| capture_request(c, ssx3_ee::s06::f_0025c3f8__generated),
            |c| capture_request(c, a_lobby_man_send_lost_by_name),
            14,
            &|c, seed| setup_request(c, seed, 0x0025_c3f8, 8, 3),
        );
    }

    // Seven connection settings, each of eight slots flagged or none, with and without voice.
    #[test]
    fn lobby_man_login_boundary() {
        fakes::boundary(
            |c| capture_request(c, ssx3_ee::s06::f_0025c610__generated),
            |c| capture_request(c, a_lobby_man_login),
            136,
            &|c, seed| setup_request(c, seed, 0x0025_c610, 126, 5),
        );
    }
}

/// The fixture of the lobby requests. The calls that stay are recorded with their registers and the
/// text they are given. The producers that the typed side owns run for real on the old side.
#[cfg(test)]
pub(crate) mod lobby_fixture {
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee::{s01, s06, s07, s10, s14, s15};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::funcs::GuestFn;

    const GATE: u32 = DATA + 0x2c40;
    const MAGIC: u32 = 0x25aa_e0f7;
    const BASE: u32 = DATA + 0x5_0000;
    pub(crate) const LOBBY: u32 = BASE + 0x14;
    /// Room for another structure that a request reads.
    pub(crate) const INFO: u32 = BASE + 0x428;
    pub(crate) const OLD_LIST: u32 = BASE + 0x638;
    pub(crate) const LIST_HEAD: u32 = LOBBY + super::L_EVENT_HEAD;
    // Loaded with its sign, so a list head that loses its upper half shows.
    pub(crate) const LIST: u32 = 0x8000_0000 | (BASE + 0x538);
    pub(crate) const EVENT: u32 = BASE + 0x724;
    pub(crate) const NODE: u32 = BASE + 0x828;
    const TEXTS: u32 = BASE + 0x1003;
    /// Room for what one request needs alone.
    pub(crate) const ROOM: u32 = BASE + 0x6000;
    const CONTROL: u32 = BASE + 0x8000;
    const KEEP: u32 = CONTROL;
    const STOP: u32 = CONTROL + 4;
    const CALLS: u32 = CONTROL + 8;
    const EVENT_CALLS: u32 = CONTROL + 0xc;
    const POKES: u32 = CONTROL + 0x10;
    const IN_FOLD: u32 = CONTROL + 0x14;
    const LOGGED: u32 = CONTROL + 0x18;
    const LIMIT: u32 = CONTROL + 0x1c;
    const NODE_ANSWER: u32 = CONTROL + 0x20;
    const REPLY: u32 = CONTROL + 0x28;
    const EVENT_AT: u32 = CONTROL + 0x2c;
    const CLOCK_CALLS: u32 = CONTROL + 0x30;
    const CLOCK_ANSWER: u32 = CONTROL + 0x34;
    const HEADS: u32 = CONTROL + 0x38;
    const REAL_ABORT: u32 = CONTROL + 0x3c;
    const ANSWERS: u32 = CONTROL + 0x100;
    const POKE_LIST: u32 = CONTROL + 0x200;
    const CLOCK_LOG: u32 = CONTROL + 0x300;
    const CLOCK_SIZE: u32 = 0x50;
    const CALL_LOG: u32 = BASE + 0x9000;
    const CALL_SIZE: u32 = 0x80;
    const TEXT_LOG: u32 = BASE + 0xa000;
    const RESULT: u32 = BASE + 0xf000;
    const VECTORS: u32 = RESULT + 0x100;
    const HEAD_LOG: u32 = BASE + 0x1_0000;
    const UNWOUND: u32 = 0xdead_0100;
    const CLOCK_UNWOUND: u32 = 0xdead_0200;
    const TIME: u64 = 0x3f84_1c37;
    const DS_TIMEINSECS: u64 = 0x003e_f088;
    const DS_TIMETOSECS: u64 = 0x003e_b090;
    const DS_SECSTOTIME: u64 = 0x003e_aeb8;

    pub(crate) fn put32(c: &mut Cpu, at: u32, value: u32) {
        c.bus.write32(at, value);
    }

    /// Write `bytes` in text slot `slot` and return its address.
    pub(crate) fn text(c: &mut Cpu, slot: u32, bytes: &[u8]) -> u32 {
        assert!(bytes.len() < 0x400);
        put_text(c, TEXTS + 0x400 * slot, bytes)
    }

    fn put_text(c: &mut Cpu, at: u32, bytes: &[u8]) -> u32 {
        for (i, &byte) in bytes.iter().chain(&[0]).enumerate() {
            c.bus.write8(at + i as u32, byte);
        }
        at
    }

    /// The register of call `i` that replaces its result, unless the call keeps `v0`.
    pub(crate) fn answer(c: &mut Cpu, i: u32, value: u64) {
        c.bus.write64(ANSWERS + 8 * i, value);
    }

    /// Have call `i` store `value` at `at`, so a load on the wrong side of the call shows.
    pub(crate) fn poke(c: &mut Cpu, i: u32, at: u32, value: u32) {
        let n = c.bus.read32(POKES);
        assert!(n < 16);
        put32(c, POKES, n + 1);
        for (j, word) in [i, at, value].into_iter().enumerate() {
            put32(c, POKE_LIST + 12 * n + 4 * j as u32, word);
        }
    }

    /// The rounds of [`interrupt`].
    pub(crate) const ROUNDS: u32 = 3;

    /// Take the `n`th interruption of a request that makes `calls` calls. In the first round each
    /// call in turn leaves `v0` alone and returns, in the second it leaves `v0` alone and unwinds,
    /// and in the third it answers and unwinds.
    pub(crate) fn interrupt(c: &mut Cpu, n: u32, calls: u32) {
        let round = n / calls % ROUNDS;
        if round < 2 {
            put32(c, KEEP, n % calls);
        }
        if round > 0 {
            put32(c, STOP, n % calls);
        }
    }

    /// What the clock does when a date asks for the time.
    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum Clock {
        Answers,
        AnswersZero,
        KeepsV0,
        Unwinds,
    }

    pub(crate) fn clock(c: &mut Cpu, answer: Clock) {
        put32(c, CLOCK_ANSWER, answer as u32);
    }

    /// The date runs folded on the old side, so its last call has a log of its own.
    fn clock_call(c: &mut Cpu, target: u64) {
        const TIME_WORDS: u32 = 9;
        let n = c.bus.read32(CLOCK_CALLS);
        put32(c, CLOCK_CALLS, n + 1);
        let at = CLOCK_LOG + CLOCK_SIZE * n;
        assert!(at < CALL_LOG);
        put32(c, at, target as u32);
        put32(c, at + 4, c.f[0]);
        c.bus.write64(at + 8, crate::tags::sp_token(c.g[SP][0]));
        c.bus.write64(at + 0x10, crate::tags::sp_token(c.g[V0][0]));
        if target == DS_TIMETOSECS {
            c.bus.write64(at + 0x18, crate::tags::sp_token(c.g[A0][0]));
            for i in 0..TIME_WORDS {
                let word = c.bus.read32(c.g[A0][0] as u32 + 4 * i);
                put32(c, at + 0x20 + 4 * i, word);
            }
        }
        let answer = c.bus.read32(CLOCK_ANSWER);
        if answer == Clock::Answers as u32 {
            c.g[V0][0] = TIME;
        } else if answer == Clock::AnswersZero as u32 {
            c.g[V0][0] = 0;
        }
        c.pc = if answer == Clock::Unwinds as u32 {
            CLOCK_UNWOUND
        } else {
            c.g[RA][0] as u32
        };
    }

    pub(crate) const NAMES: u32 = 11;

    /// Names for a field with a four-letter key in a record of `limit` bytes: null, empty, plain,
    /// the longest that fits, one more, far too long, quoted, a null low word, every byte, and an
    /// apostrophe alone.
    pub(crate) fn name(c: &mut Cpu, case: u32, slot: u32, limit: usize) -> u64 {
        let every = |bytes: std::ops::RangeInclusive<u8>| bytes.collect::<Vec<u8>>();
        // The key, '=', a divider and the NUL take the other seven bytes.
        let bytes = match case % NAMES {
            0 => return 0,
            7 => return 1 << 32,
            1 => Vec::new(),
            2 => b"big air:80%".to_vec(),
            3 => vec![b'e'; limit - 7],
            4 => vec![b'e'; limit - 6],
            5 => vec![b'x'; 0x3ff],
            6 => b"'tis me".to_vec(),
            8 => every(1..=127),
            9 => every(128..=255),
            _ => b"'".to_vec(),
        };
        0x5a5a_1234_0000_0000 | sx(text(c, slot, &bytes))
    }

    thread_local! {
        /// `a0..t1` of the last logged call, as they were. The logs hold an address in the stack
        /// window as one token (`sp_token`), since the original's frames and the typed side's
        /// lends lie at different depths (#408).
        static LAST_ARGS: std::cell::Cell<[u64; 6]> = const { std::cell::Cell::new([0; 6]) };
    }

    fn log_text(c: &mut Cpu, at: u32) {
        let limit = c.bus.read32(LIMIT);
        let mut out = c.bus.read32(LOGGED);
        for i in 0.. {
            assert!(i < limit, "text of {limit} bytes or more at {at:#x}");
            let byte = c.bus.read8(at.wrapping_add(i));
            c.bus.write8(TEXT_LOG + out, byte);
            out += 1;
            if byte == 0 {
                break;
            }
        }
        put32(c, LOGGED, out);
    }

    fn call(c: &mut Cpu, target: u32, args: usize, texts: &[usize]) {
        let i = c.bus.read32(CALLS);
        put32(c, CALLS, i + 1);
        let at = CALL_LOG + CALL_SIZE * i;
        assert!(at < TEXT_LOG);
        put32(c, at, target);
        put32(c, at + 4, c.f[0]);
        // A float register that was written before the call instead of after it, or the other way
        // round, now differs.
        c.f[0] = 0x4100_0000 + i;
        c.bus.write64(at + 8, crate::tags::sp_token(c.g[SP][0]));
        c.bus.write64(at + 0x10, crate::tags::sp_token(c.g[V0][0]));
        let lanes = [A0, A1, A2, A3, T0, T1].map(|r| c.g[r][0]);
        LAST_ARGS.with(|last| last.set(lanes));
        for (n, &lane) in lanes.iter().take(args).enumerate() {
            c.bus
                .write64(at + 0x18 + 8 * n as u32, crate::tags::sp_token(lane));
        }
        for &r in texts {
            log_text(c, c.g[r][0] as u32);
        }
        for n in 0..c.bus.read32(POKES) {
            let [when, at, value] = [0, 4, 8].map(|j| c.bus.read32(POKE_LIST + 12 * n + j));
            if when == i {
                put32(c, at, value);
            }
        }
        let mut result = c.bus.read64(ANSWERS + 8 * i);
        if target == super::EA_MEM_ALLOC {
            let n = c.bus.read32(EVENT_CALLS);
            put32(c, EVENT_CALLS, n + 1);
            // Only a load between the two allocations sees LIST.
            put32(
                c,
                LOBBY + super::L_EVENT_HEAD,
                if n == 0 { LIST } else { OLD_LIST },
            );
            if n == 0 {
                result = 0x1234_5678_0000_0000 | sx(c.bus.read32(EVENT_AT));
            } else {
                if c.bus.read32(REPLY) == 0 {
                    c.bus.write64(at + 0x48, c.g[V1][0]);
                }
                result = c.bus.read64(NODE_ANSWER);
            }
        }
        if c.bus.read32(KEEP) != i {
            c.g[V0][0] = result;
        }
        c.pc = if c.bus.read32(STOP) == i {
            UNWOUND + 4 * i
        } else {
            c.g[RA][0] as u32
        };
    }

    fn format(c: &mut Cpu) {
        let slots = [A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let [out, format, sp] = [A0, A1, SP].map(|r| c.g[r][0] as u32);
        let n = ssx3_game_sys::printf::sprintf_entry(c, out, format, &slots, sp);
        crate::abi::set_ret(c, n);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! intercept {
        ($c:ident, $shard:ident $slot:ident $original:ident, $body:expr) => {{
            fn fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell(fake), $shard::$original);
                }
                let body: fn(&mut Cpu) = $body;
                body(c)
            }
            hook(
                ssx3_game_base::ports::named(stringify!($shard::$slot)),
                fake,
                prev_cell(fake),
            );
        }};
    }

    /// Record the calls that stay, with the arguments each one reads.
    macro_rules! record {
        ($c:ident, $($shard:ident $slot:ident $original:ident $target:literal $args:literal
           $text:expr;)*) => {
            $(intercept!($c, $shard $slot $original, |c| call(c, $target, $args, $text));)*
        };
    }

    /// Leave out a producer that the typed side runs natively, with everything it calls.
    fn produce(c: &mut Cpu, body: GuestFn) {
        if c.bus.read32(IN_FOLD) != 0 {
            return body(c);
        }
        put32(c, IN_FOLD, 1);
        fakes::fold(c, body);
        put32(c, IN_FOLD, 0);
    }

    macro_rules! produce {
        ($c:ident, $($shard:ident $slot:ident $original:ident;)*) => {
            $(intercept!($c, $shard $slot $original, |c| {
                if c.bus.read32(REPLY) == 0 {
                    $shard::$original(c)
                } else {
                    produce(c, $shard::$original)
                }
            });)*
        };
    }

    /// Turn the fixture's fakes off: each hooked slot falls back to what it held before (the
    /// ports, or `writer_fixture`'s intercepts), for a test of typed code alone. The producers
    /// would otherwise run their generated bodies, which a replay does not have.
    pub(crate) fn disarm(c: &mut Cpu) {
        put32(c, GATE, 0);
    }

    /// Have the abort of a game setup run as it is installed. Its send is still recorded.
    pub(crate) fn run_abort(c: &mut Cpu) {
        put32(c, REAL_ABORT, 1);
    }

    fn installed(table: &[(u32, GuestFn, &str)], at: u32) -> GuestFn {
        table.iter().find(|row| row.0 == at).unwrap().1
    }

    fn abort_step(c: &mut Cpu, table: &[(u32, GuestFn, &str)], at: u32, args: usize) {
        if c.bus.read32(REAL_ABORT) == 0 {
            call(c, at, args, &[])
        } else {
            installed(table, at)(c)
        }
    }

    /// The target and the first two arguments of each recorded call.
    pub(crate) fn calls(c: &mut Cpu) -> Vec<(u32, [u64; 2])> {
        (0..c.bus.read32(CALLS))
            .map(|i| CALL_LOG + CALL_SIZE * i)
            .map(|at| {
                let args = [0x18, 0x20].map(|arg| c.bus.read64(at + arg));
                (c.bus.read32(at), args)
            })
            .collect()
    }

    fn reply_hooks() {
        record! { c,
            s10 OVERRIDE_003182D8 f_003182d8__generated 0x0031_82d8 2 &[A1];
            s10 OVERRIDE_00318448 f_00318448__generated 0x0031_8448 2 &[];
            s10 OVERRIDE_003180B8 f_003180b8__generated 0x0031_80b8 1 &[];
            s14 OVERRIDE_003EFD30 f_003efd30__generated 0x003e_fd30 4 &[A0];
            s14 OVERRIDE_003EE560 f_003ee560__generated 0x003e_e560 2 &[];
            s15 OVERRIDE_004187C0 f_004187c0__generated 0x0041_87c0 1 &[];
            s06 OVERRIDE_0025E0C8 f_0025e0c8__generated 0x0025_e0c8 2 &[];
            s06 OVERRIDE_00261460 f_00261460__generated 0x0026_1460 1 &[];
            s06 OVERRIDE_00261248 f_00261248__generated 0x0026_1248 6 &[A1, T1];
            s06 OVERRIDE_0025FC48 f_0025fc48__generated 0x0025_fc48 1 &[];
            s06 OVERRIDE_0025FC70 f_0025fc70__generated 0x0025_fc70 3 &[];
            s06 OVERRIDE_0025A730 f_0025a730__generated 0x0025_a730 3 &[A1];
            s06 OVERRIDE_00259098 f_00259098__generated 0x0025_9098 3 &[];
            s01 OVERRIDE_00144DF0 f_00144df0__generated 0x0014_4df0 2 &[];
            s01 OVERRIDE_001451E8 f_001451e8__generated 0x0014_51e8 2 &[];
            s01 OVERRIDE_00144D98 f_00144d98__generated 0x0014_4d98 2 &[];
        }
        produce! { c,
            s14 OVERRIDE_003EB6D8 f_003eb6d8__generated;
            s14 OVERRIDE_003ED378 f_003ed378__generated;
            s14 OVERRIDE_003ECF30 f_003ecf30__generated;
            s14 OVERRIDE_003ECFF8 f_003ecff8__generated;
            s14 OVERRIDE_003EDB08 f_003edb08__generated;
            s15 OVERRIDE_00416810 f_00416810__generated;
            s15 OVERRIDE_004165A8 f_004165a8__generated;
            s15 OVERRIDE_004166F4 f_004166f4__generated;
        }
    }

    fn hooks(c: &mut Cpu) {
        record! { c,
            s06 OVERRIDE_0025B608 f_0025b608__generated 0x0025_b608 5 &[A3];
            s14 OVERRIDE_003E8B10 f_003e8b10__generated 0x003e_8b10 5 &[A2];
            s14 OVERRIDE_003E7FF0 f_003e7ff0__generated 0x003e_7ff0 3 &[A0];
            s06 OVERRIDE_0025FB80 f_0025fb80__generated 0x0025_fb80 3 &[A2];
            s10 OVERRIDE_00317D70 f_00317d70__generated 0x0031_7d70 4 &[];
            s06 OVERRIDE_00259198 f_00259198__generated 0x0025_9198 0 &[];
            s14 OVERRIDE_003F3F78 f_003f3f78__generated 0x003f_3f78 0 &[];
            s14 OVERRIDE_003E8248 f_003e8248__generated 0x003e_8248 4 &[];
            s06 OVERRIDE_0025A778 f_0025a778__generated 0x0025_a778 1 &[];
            s14 OVERRIDE_003E85B0 f_003e85b0__generated 0x003e_85b0 4 &[];
            s14 OVERRIDE_003E8D70 f_003e8d70__generated 0x003e_8d70 2 &[];
            s15 OVERRIDE_0041AA88 f_0041aa88__generated 0x0041_aa88 2 &[];
            s01 OVERRIDE_0014DC80 f_0014dc80__generated 0x0014_dc80 0 &[];
            s01 OVERRIDE_0014DD58 f_0014dd58__generated 0x0014_dd58 2 &[];
            s01 OVERRIDE_00144BE0 f_00144be0__generated 0x0014_4be0 1 &[];
            s06 OVERRIDE_00255A10 f_00255a10__generated 0x0025_5a10 1 &[];
        }
        intercept!(c, s10 OVERRIDE_003184E8 f_003184e8__generated, |c| {
            // A request passes the caller's own text, null among them.
            let lent = c.bus.read32(REPLY) != 0;
            call(c, super::C_BX_STRING_ASSIGN_CSTR, 2, if lent { &[A1] } else { &[] })
        });
        intercept!(c, s06 OVERRIDE_002591D0 f_002591d0__generated, |c| {
            abort_step(c, crate::tagsunk_24::TYPED, 0x0025_91d0, 0)
        });
        intercept!(c, s07 OVERRIDE_00263BA8 f_00263ba8__generated, |c| {
            abort_step(c, crate::tagsunk_8::TYPED, 0x0026_3ba8, 2)
        });
        intercept!(c, s06 OVERRIDE_0025F740 f_0025f740__generated, |c| {
            if c.bus.read32(REAL_ABORT) == 0 {
                s06::f_0025f740__generated(c)
            } else {
                installed(crate::tagsunk_21::TYPED, 0x0025_f740)(c)
            }
        });
        reply_hooks();
        intercept!(c, s06 OVERRIDE_00259288 f_00259288__generated, |c| {
            fakes::fold(c, s06::f_00259288__generated)
        });
        intercept!(c, s15 OVERRIDE_004139F8 f_004139f8__generated, |c| {
            fakes::fold(c, s15::f_004139f8__generated)
        });
        intercept!(c, s14 OVERRIDE_003EC7E0 f_003ec7e0__generated, |c| {
            put32(c, IN_FOLD, 1);
            fakes::fold(c, s14::f_003ec7e0__generated);
            put32(c, IN_FOLD, 0);
        });
        intercept!(c, s15 OVERRIDE_00417828 f_00417828__generated, |c| {
            // The date is already folded with everything it calls.
            if c.bus.read32(IN_FOLD) != 0 {
                format(c)
            } else {
                fakes::fold(c, format)
            }
        });
        intercept!(c, s14 OVERRIDE_003EF088 f_003ef088__generated, |c| clock_call(c, DS_TIMEINSECS));
        intercept!(c, s14 OVERRIDE_003EB090 f_003eb090__generated, |c| clock_call(c, DS_TIMETOSECS));
        put32(c, GATE, MAGIC);
    }

    /// A lobby that is up, a list with one other event, and random answers. `limit` is the size
    /// of the record.
    pub(crate) fn setup(c: &mut Cpu, seed: u32, entry: u32, limit: u32) -> Rng {
        let mut rng = fakes::machine(c, seed, entry.into(), 0);
        c.pc = entry;
        elf_image(c);
        crate::tags::writer_fixture(c);
        hooks(c);
        for i in (1..=16).chain([18, 22]) {
            let v = rng.next_u32();
            crate::ps2f::vu0_scratch::set_vi(c, i, v);
        }
        fill(c, &mut rng, LOBBY, 0x300 / 4);
        fill(c, &mut rng, INFO, 0x100 / 4);
        fill(c, &mut rng, EVENT - 0x10, (NODE - EVENT) / 4);
        fill(c, &mut rng, NODE - 0x10, 0x30 / 4);
        fill(c, &mut rng, crate::difftest::SP - 0x900, 0x900 / 4);
        for i in 0..24 {
            answer(c, i, fakes::mix(u64::from(seed) << 8 | u64::from(i) + 1));
        }
        put32(c, KEEP, u32::MAX);
        put32(c, STOP, u32::MAX);
        put32(c, LIMIT, limit);
        put32(c, EVENT_AT, EVENT);
        // The node may also be the one address whose event field is null.
        let node = if seed == 3 { sx(0xffff_fff8) } else { sx(NODE) };
        c.bus.write64(NODE_ANSWER, node);
        put32(c, LOBBY, 1);
        put32(c, LOBBY + 0x54, 0x8abe_002c);
        put32(c, LOBBY + super::L_EVENT_HEAD, OLD_LIST);
        for list in [LIST, OLD_LIST] {
            put32(c, list, list);
            put32(
                c,
                list + 4,
                if seed % 2 == 0 { list } else { OLD_LIST + 0x28 },
            );
        }
        c.g[V0][0] = 0x1234_5678_fedc_ba98;
        c.g[A0][0] = 0x5a5a_aa55_0000_0000 | sx(LOBBY);
        c.g[GP][0] = GAME_GP.into();
        rng
    }

    pub(crate) const VALUES: u32 = 10;

    /// Values for a text field that is read with a buffer of `limit` bytes: missing, empty, plain,
    /// the longest that fits, one more, quoted, a decoded NUL, every byte, the upper half as it is,
    /// and broken escapes.
    pub(crate) fn value(case: u32, limit: usize) -> Option<Vec<u8>> {
        Some(match case % VALUES {
            0 => return None,
            1 => Vec::new(),
            2 => b"big air".to_vec(),
            3 => (0..limit - 1).map(|i| b'a' + (i % 26) as u8).collect(),
            4 => (0..limit).map(|i| b'a' + (i % 26) as u8).collect(),
            5 => b"\"in, quotes\" out".to_vec(),
            6 => b"cut%00short".to_vec(),
            7 => (1..=255)
                .flat_map(|b: u8| format!("%{b:02X}").into_bytes())
                .collect(),
            8 => (128..=255).collect(),
            _ => b"%41%4z%4".to_vec(),
        })
    }

    /// Leave out the readers that the typed side runs natively. An event is due at every loop head,
    /// and those of the reply and of the field readers are logged with the calls made so far. The
    /// typed side has no loops for the library's string routines, and the field finder does not
    /// deliver at the head of a match.
    pub(crate) fn as_reply(c: &mut Cpu) {
        put32(c, REPLY, 1);
        c.next_event = 0;
        c.hooks.event = |c| {
            const FIND_MATCH: u32 = 0x003e_b758;
            let logged = matches!(c.pc, 0x0025_0000..0x0027_0000 | 0x003e_a000..0x003f_0000);
            if logged && c.pc != FIND_MATCH {
                let n = c.bus.read32(HEADS);
                put32(c, HEADS, n + 1);
                assert!(n < 0x2_0000);
                put32(c, HEAD_LOG + 8 * n, c.pc);
                let calls = c.bus.read32(CALLS);
                put32(c, HEAD_LOG + 8 * n + 4, calls);
            }
            false
        };
    }

    /// One field of a reply. `None` leaves it out.
    pub(crate) type Field<'a> = (&'a str, Option<&'a [u8]>);

    /// The lobby of [`setup`] with a server reply in `a1`.
    pub(crate) fn reply(c: &mut Cpu, seed: u32, entry: u32, status: u32, fields: &[Field]) -> Rng {
        let rng = setup(c, seed, entry, 0x400);
        as_reply(c);
        let mut record = Vec::new();
        for (key, value) in fields {
            if let Some(value) = value {
                record.extend_from_slice(key.as_bytes());
                record.push(b'=');
                record.extend_from_slice(value);
                record.push(b'\n');
            }
        }
        assert!(TEXTS + (record.len() as u32) < ROOM);
        let record = put_text(c, TEXTS, &record);
        put32(c, INFO + 8, status);
        put32(c, INFO + 0xc, record);
        c.g[A1][0] = 0x5a5a_aa55_0000_0000 | sx(INFO);
        rng
    }

    /// Have the first allocation answer `at`, for an event of `size` bytes that needs more room.
    pub(crate) fn event_at(c: &mut Cpu, at: u32, size: u32) {
        fill(c, &mut Rng(at.into()), at - 0x10, size / 4 + 8);
        put32(c, EVENT_AT, at);
    }

    fn capture(c: &mut Cpu, run: GuestFn) {
        run(c);
        let stop = c.bus.read32(STOP);
        if c.bus.read32(CLOCK_ANSWER) == Clock::Unwinds as u32 {
            assert_eq!(c.pc, CLOCK_UNWOUND);
            assert_eq!(c.bus.read32(CLOCK_CALLS), 1);
        } else if stop != u32::MAX {
            assert_eq!(c.pc, UNWOUND + 4 * stop);
            assert_eq!(c.bus.read32(CALLS), stop + 1);
        } else {
            c.bus.write64(RESULT + 0x10, c.g[RA][0]);
        }
        // A reply leaves its own leftovers in v1 while the node is allocated.
        let v1_is_set = c.bus.read32(REPLY) == 0 || stop == u32::MAX;
        if c.bus.read32(EVENT_CALLS) == 2 && v1_is_set {
            c.bus.write64(RESULT + 8, c.g[V1][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus
            .write64(RESULT + 0x18, crate::tags::sp_token(c.g[SP][0]));
        put32(c, RESULT + 0x20, c.pc);
        put32(c, RESULT + 0x24, c.f[0]);
        crate::tags::journal_vectors(c, VECTORS);
    }

    /// The text that a request on its own gave to its last call, and `v0` there.
    pub(crate) struct Sent {
        pub text: Vec<u8>,
        pub v0: u64,
        /// Whether it returned, or left with the unwound call.
        pub returned: bool,
    }

    /// Run `typed` alone, for a text that makes the original overwrite its own frame of `frame`
    /// bytes. The last call takes its text in `a2`. Nothing else on the stack may change.
    pub(crate) fn alone(c: &mut Cpu, typed: GuestFn, frame: u32) -> Sent {
        let stack = c.g[SP][0] as u32;
        let ra = c.g[RA][0] as u32;
        let around = stack - 0x900..stack + 0x100;
        let before: Vec<u8> = around.clone().map(|at| c.bus.read8(at)).collect();
        typed(c);
        let last = c.bus.read32(CALLS) - 1;
        let call = CALL_LOG + CALL_SIZE * last;
        let lent = LAST_ARGS.with(|last| last.get())[2] as u32;
        let text: Vec<u8> = (lent..)
            .map(|at| c.bus.read8(at))
            .take_while(|&byte| byte != 0)
            .collect();
        let written = lent..lent + text.len() as u32 + 1;
        for (at, byte) in around.zip(before) {
            if !written.contains(&at) {
                assert_eq!(c.bus.read8(at), byte, "{at:#x} is outside the text");
            }
        }
        // The call's `sp` is logged as the stack token.
        let token = crate::tags::sp_token(sx(stack - frame));
        assert_eq!(c.bus.read64(call + 8), token);
        let returned = c.bus.read32(STOP) == u32::MAX;
        let pc = if returned { ra } else { UNWOUND + 4 * last };
        assert_eq!(c.pc, pc);
        // An unwound original leaves its frame open; a typed body puts `sp` back.
        let sp = c.g[SP][0] as u32;
        assert!(
            sp == stack || !returned && sp == stack - frame,
            "sp {sp:#x}"
        );
        Sent {
            text,
            v0: c.bus.read64(call + 0x10),
            returned,
        }
    }

    fn calls_that_stay(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] {
            // Only the typed dates call these outside a fold. For the time, see `clock_call`.
            DS_TIMEINSECS | DS_TIMETOSECS | DS_SECSTOTIME => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    thread_local! {
        static BODIES: std::cell::Cell<[GuestFn; 2]> = const { std::cell::Cell::new([|_| (); 2]) };
    }

    /// Compare `typed` with `old` over `seeds` fixtures.
    pub(crate) fn boundary(
        old: GuestFn,
        typed: GuestFn,
        seeds: u32,
        fixture: &dyn Fn(&mut Cpu, u32),
    ) {
        BODIES.with(|b| b.set([old, typed]));
        fakes::boundary_mapped(
            |c| capture(c, BODIES.with(|b| b.get())[0]),
            |c| capture(c, BODIES.with(|b| b.get())[1]),
            seeds,
            fixture,
            calls_that_stay,
            // The setters under the race report's frame leave their own dead frames down here.
            &[crate::difftest::SP - 0x2000..crate::difftest::SP - 0x1000],
        );
    }
}
