//! `tagsunk_23` (dirtysock), native (cluster n21, list
//! `list-n21-dirtysock-tagsunk-23`): the buddy manager's roster entries, received messages and
//! presence.
//!
//! `BuddyMan_ChangeRosterEntry` moves a roster entry between the buddy/blocked/temporary classes
//! through guest calls by address (`BuddyApi_Find`, `BuddyApi_Del`, `BuddyMan_HasChallenger`,
//! `BuddyMan_AddRosterEntry`, `BuddyMan_RemoveChallenger`). Its `err` output word is the caller's
//! pointer, written through the callees and read back at the same points. The one `AddRosterEntry`
//! retry call passes the old frame base as a throwaway `err` out-word that is never read again;
//! the typed body lends that word (`scratch::lend`, at the old frame's address) for that call.
//! The caller's kind is compared as the old body compares it (whole 64-bit register), and
//! outgoing whole-register lanes are forwarded intact.
//!
//! `BuddyMan_FindRosterEntryNoCase` walks the roster through `BuddyMan_GetRosterCount` and
//! `BuddyMan_GetRosterEntry`, comparing `*name` with each entry name through `strcasecmp`
//! (0x41aa88), with the old event check at loop head 0x262540. Its result is the matched index or
//! -1. It uses no stack scratch beyond the old body's `0x50` frame (replaced by a Rust value).
//!
//! Records and texts are Rust values, lent (`scratch::lend`) only to the calls that read them, at
//! their old frame offsets, so the callees get the old addresses. `BuddyMan_AddRosterEntry` also
//! exists as a value form, [`add_roster_entry`], for callers that keep the error themselves.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! stale argument registers for callees that ignore them, and the old `v0` leftovers of the void
//! `BuddyMan_ChangeRosterEntry`. Kernel services: none in either old body.

use crate::abi::arg64;
use crate::buddyapi::{
    ENTRY_FLAGS, ENTRY_GROUP, ENTRY_PRODUCT_NAME, ROSTER_ENTRY_SIZE, guest_text,
};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::tags::{TagRecord, tag_field_find, write_text};
use crate::tags_2::poll;
use crate::tags_3::{FieldString, string_value};
use crate::tags_4::date_value;
use crate::tagsunk::unescaped_string;
use crate::tagsunk_2::call_wide;
use crate::tagsunk_17::{event_list, post_event};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_API_FIND: u32 = 0x003f_14d8;
const BUDDY_API_DEL: u32 = 0x003f_11f8;
const BUDDY_MAN_ADD_ROSTER_ENTRY: u32 = 0x0026_20d8;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_MAN_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const BUDDY_MAN_GET_ROSTER_COUNT: u32 = 0x0026_2598;
const BUDDY_MAN_GET_ROSTER_ENTRY: u32 = 0x0026_25c8;
const STR_CASE_CMP: u32 = 0x0041_aa88;
const BUDDY_MAN_ADD_MESSAGE: u32 = 0x0026_1cd0;
const BUDDY_MAN_COUNT_PERMANENT_ENTRIES: u32 = 0x0026_2280;
const BUDDY_MAN_COUNT_TEMP_ENTRIES: u32 = 0x0026_22f0;
const BUDDY_MAN_IS_BUDDY: u32 = 0x0026_2360;
const BUDDY_MAN_IS_BLOCKED: u32 = 0x0026_23b0;
const BUDDY_MAN_IS_TEMP_AT: u32 = 0x0026_2400;
const BUDDY_MAN_IS_TEMP: u32 = 0x0026_2438;
const BUDDY_MAN_MAP_PRESENCE_STATE: u32 = 0x0026_28c0;
const BUDDY_MAN_COUNT_MESSAGES_FROM: u32 = 0x0026_2a08;
const BUDDY_MAN_REMOVE_TEMP_ENTRY_AT: u32 = 0x0026_2ec0;
const BUDDY_MAN_DELETE_MESSAGE_AT: u32 = 0x0026_35a8;
const BUDDY_MAN_GET_MESSAGE: u32 = 0x0026_3630;
const MESSAGE_VECTOR_INSERT: u32 = 0x0026_7128;
const EA_MEM_ALLOC: u32 = 0x0031_7d70;
const CBX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const BUDDY_API_ADD: u32 = 0x003f_0e38;
const BUDDY_API_CLEAR_PRESENCE: u32 = 0x003f_1538;
const BUDDY_API_SET_PRESENCE_TEXT: u32 = 0x003f_1548;
const BUDDY_API_SET_PRESENCE_FIELD: u32 = 0x003f_1578;
const BUDDY_API_SET_PRESENCE: u32 = 0x003f_15c8;
const BUDDY_API_SEND: u32 = 0x003f_16d8;

// --- Guest state, frame sizes and constants. --------------------------------------------------

/// `BuddyMan` fields read by `BuddyMan_ChangeRosterEntry`.
const BUDDY_SESSION: u32 = 0xc8;
const BUDDY_ENTRY_FLAGS: u32 = 0xa8;

/// `BuddyMan` roster-change constants.
const ROSTER_REMOVE_REPLY_THUNK: u32 = 0x0026_8f90;
const ADD_ROSTER_T0: u64 = 0x258;

/// The old frame of `BuddyMan_ChangeRosterEntry`, whose base is the throwaway `err` word.
const CHANGE_ROSTER_FRAME: u32 = 0x90;
const FIND_LOOP_HEAD: u32 = 0x0026_2540;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- Shared by the rows below. -----------------------------------------------------------------

/// More `BuddyMan` fields: the vector of received messages, the time allowed for a send and this
/// game's product text.
const BUDDY_MESSAGES: u32 = 0xa8;
const BUDDY_SEND_SECONDS: u32 = 0xa4;
const BUDDY_RESOURCE: u32 = 0xec;

const LOBBY_PERSONA: u32 = 0x80;

/// Field names, values and formats of the buddy server's records.
const KEY_TYPE: u64 = 0x004a_3358;
const KEY_USER: u64 = 0x004a_3360;
const KEY_SUBJECT: u64 = 0x004a_3368; // "SUBJ"
const KEY_BODY: u64 = 0x004a_3370;
const KEY_TIME: u64 = 0x004a_3378;
const KEY_SECONDS: u64 = 0x004a_3398; // "SECS"
const KEY_PRODUCT: u64 = 0x004a_31f8; // "S"
const KEY_SKU: u64 = 0x004a_33a8; // "SSXID"
const KEY_LOCATION: u64 = 0x004a_33b0; // "LOCID"
const KEY_LOCATION_NAMES: [u64; 3] = [0x004a_33b8, 0x004a_33c0, 0x004a_33c8]; // "SZ1".."SZ3"
const TYPE_CHAT: u64 = 0x004a_3390; // "C"
const LANGUAGE_FIELD: u64 = 0x0048_0ea8;
const LANGUAGE_NAME: u64 = 0x004a_2f18; // "en"
const NO_TEXT: u64 = 0x004a_2f40;
const NOT_PRESENT: u32 = 0x0048_0e68;
const NO_SUBJECT: u32 = 0x004a_2ed0; // " "
const DATE_FORMAT: u32 = 0x0048_0e78; // "%02d/%02d/%02d, %02d:%02d GMT"

const ALLOC_FLAGS: u64 = 0x2000_0000;

/// The word at `gp - 0xc8`: the lobby manager.
pub(crate) fn lobby_manager(c: &mut Cpu) -> u64 {
    const GP_LOBBY_MAN: u32 = 0xc8;
    c.lw((c.g[GP][0] as u32).wrapping_sub(GP_LOBBY_MAN))
}

/// Post an event without data to the lobby manager. Returns the event list.
pub(crate) fn post_buddy_event(c: &mut Cpu, lobby: u32, event_type: u32) -> R<u64> {
    const EVENT_VTABLE: u32 = 0x0048_12b0;
    const EVENT_SIZE: u32 = 8;
    post_event(c, lobby, EVENT_SIZE, |c, event| {
        c.sw(event, event_type.into());
        c.sw(event.wrapping_add(4), EVENT_VTABLE.into());
        // Unlike in the lobby's own events, the original has the list in `v0` here.
        event_list(c, lobby)
    })
}

/// Append `item` to a vector of pointers, calling `insert` when it is full. `slot` is where that
/// call reads the item. Returns the new end, or what `insert` answers.
pub(crate) fn push_pointer(
    c: &mut Cpu,
    vector: u32,
    item: u64,
    slot: u32,
    insert: u32,
    before_insert: impl FnOnce(&mut Cpu) -> u64,
) -> R<u64> {
    const END: u32 = 0x8;
    const CAPACITY: u32 = 0xc;
    let end = c.lw(vector.wrapping_add(END));
    if end == c.lw(vector.wrapping_add(CAPACITY)) {
        c.g[V0][0] = before_insert(c);
        c.sw(slot, item);
        return call_wide(c, insert, [sx(vector), end, sx(slot)]);
    }
    if end != 0 {
        c.sw(end as u32, item);
    }
    let end = sx((end as u32).wrapping_add(4));
    c.sw(vector.wrapping_add(END), end);
    Ok(end)
}

// --- BuddyMan_AddRosterEntry (0x2620d8). -------------------------------------------------------

/// The lists that `BuddyMan_AddRosterEntry` takes.
const KIND_BUDDY: u64 = 0;
const KIND_BLOCKED: u64 = 1;
const KIND_TEMPORARY: u64 = 2;

/// Why an entry was not added.
const ERROR_PERMANENT_FULL: u32 = 1;
const ERROR_TEMPORARY_FULL: u32 = 2;
const ERROR_OWN_NAME: u32 = 3;

const FLAG_BUDDY: u32 = 0x4;
const FLAG_BLOCKED: u32 = 0x200;
const FLAG_TEMPORARY: u32 = 0x10_0000;
const FLAG_WATCHED: u32 = 0x80_0000;

/// `int BuddyMan_AddRosterEntry(BuddyMan* self, const char* name, int kind, int* err,
/// RosterEntry* old)` (0x2620d8): put a player on a list of the roster unless it is full. `old` is
/// the entry the player had until now, or null. `report` stores the error, before the API gets
/// the entry. Returns 0, or what `BuddyApi_Add` answers.
///
/// The original gave the API an entry that was only partly written, with the name and the product
/// copied without a limit. This starts from zeros and cuts the name where the product starts, and
/// the product where the presence bytes start.
pub(crate) fn add_roster_entry(
    c: &mut Cpu,
    this: u64,
    name: u64,
    kind: u64,
    old: u64,
    mut report: impl FnMut(&mut Cpu, u32),
) -> R<u64> {
    const FRAME: u32 = 0x140;
    const MAX_PERMANENT: i64 = 40;
    const MAX_TEMPORARY: i64 = 10;
    const MAX_NAME: usize = 0x3f;
    const MAX_PRODUCT: usize = 0x63;
    const ADD_REPLY: u32 = 0x0026_8fb8;
    let man = this as u32;
    let lobby = lobby_manager(c);
    let own_name = c.lw((lobby as u32).wrapping_add(LOBBY_PERSONA));
    c.g[V0][0] = lobby;
    if call_wide(c, STR_CASE_CMP, [own_name, name])? == 0 {
        report(c, ERROR_OWN_NAME);
        return Ok(0);
    }
    // The entry is lent at the bottom of the old frame, whose product text the original leaves
    // in `v0` before a count.
    lend(c, FRAME, |c, sp| -> R<u64> {
        // An entry that only changes lists of one sort is already counted there.
        let temporary = u64::from(FLAG_TEMPORARY);
        let old_flags = |c: &mut Cpu| c.lw((old as u32).wrapping_add(ENTRY_FLAGS));
        let new_permanent = old == 0 || old_flags(c) & temporary != 0;
        let new_temporary = old == 0 || old_flags(c) & temporary == 0;

        let mut entry = [0u8; ROSTER_ENTRY_SIZE];
        let name = guest_text(c, name as u32);
        let product = c.lw(man.wrapping_add(BUDDY_RESOURCE)) as u32;
        let product = guest_text(c, product);
        for (at, text, max) in [
            (0, name, MAX_NAME),
            (ENTRY_PRODUCT_NAME as usize, product, MAX_PRODUCT),
        ] {
            let length = text.len().min(max);
            entry[at..at + length].copy_from_slice(&text[..length]);
        }
        entry[ENTRY_GROUP as usize] = 0;

        // `v0` before each count is what the original's comparisons left there.
        let copied = sx(sp.wrapping_add(ENTRY_PRODUCT_NAME));
        let permanent = (
            BUDDY_MAN_COUNT_PERMANENT_ENTRIES,
            new_permanent,
            MAX_PERMANENT,
            ERROR_PERMANENT_FULL,
        );
        let temporary = (
            BUDDY_MAN_COUNT_TEMP_ENTRIES,
            new_temporary,
            MAX_TEMPORARY,
            ERROR_TEMPORARY_FULL,
        );
        let list = match kind {
            KIND_BUDDY => Some((permanent, 2, FLAG_BUDDY)),
            KIND_BLOCKED => Some((permanent, copied, FLAG_BLOCKED)),
            KIND_TEMPORARY => Some((temporary, 2, FLAG_TEMPORARY | FLAG_WATCHED)),
            _ => None,
        };
        let mut before_add = 2;
        if let Some(((count, is_new, max, error), v0, flags)) = list {
            c.g[V0][0] = v0;
            let count = call_wide(c, count, [this])? as u32;
            if sx(count.wrapping_add(is_new.into())) as i64 > max {
                report(c, error);
                return Ok(0);
            }
            let at = ENTRY_FLAGS as usize;
            entry[at..at + 4].copy_from_slice(&flags.to_le_bytes());
            before_add = flags.into();
        }
        report(c, 0);
        for (at, &byte) in (sp..).zip(&entry) {
            c.sb(at, byte.into());
        }
        let api = c.lw(man.wrapping_add(BUDDY_SESSION));
        c.g[V0][0] = before_add;
        call_wide(
            c,
            BUDDY_API_ADD,
            [api, sx(sp), sx(ADD_REPLY), this, ADD_ROSTER_T0],
        )
    })
}

/// Put a player nobody here knows on the temporary list. When that is full, its first entry that
/// may go makes room. `head` is the loop's event head and `before_count` what `v0` holds there
/// first.
pub(crate) fn add_temporary_entry(
    c: &mut Cpu,
    this: u64,
    name: u64,
    head: u32,
    before_count: u64,
) -> R<bool> {
    const EVENT_ROSTER_CHANGED: u32 = 0x108;
    let mut error = 0;
    add_roster_entry(c, this, name, KIND_TEMPORARY, 0, |_, e| error = e)?;
    if error != ERROR_TEMPORARY_FULL {
        return Ok(false);
    }
    c.g[V0][0] = before_count;
    let mut n = 0;
    while (n as i64) < call_wide(c, BUDDY_MAN_GET_ROSTER_COUNT, [this])? as i64 {
        c.g[V0][0] = 1;
        if call_wide(c, BUDDY_MAN_IS_TEMP_AT, [this, n])? != 0 {
            call_wide(c, BUDDY_MAN_REMOVE_TEMP_ENTRY_AT, [this, n])?;
            break;
        }
        poll(c, head);
        n += 1;
    }
    // The original ignores the second error.
    let added = add_roster_entry(c, this, name, KIND_TEMPORARY, 0, |_, _| ())?;
    let lobby = lobby_manager(c) as u32;
    c.g[V0][0] = added;
    c.g[V0][0] = post_buddy_event(c, lobby, EVENT_ROSTER_CHANGED)?;
    Ok(true)
}

// --- Messages. ---------------------------------------------------------------------------------

/// `void BuddyMan_AddMessage(BuddyMan* self, const char* from, const char* text,
/// const char* date)` (0x261cd0): keep a received message. A sender who is neither a buddy, nor
/// blocked, nor known already goes on the temporary list. Returns the vector's new end.
pub fn buddy_man_add_message(c: &mut Cpu, this: u64, from: u64, text: u64, date: u64) -> R<u64> {
    const FRAME: u32 = 0xd0;
    const LENT_SLOT: u32 = 0x24;
    const MESSAGE_SIZE: u64 = 0x10;
    const MESSAGE_TAG: u64 = 0x0048_0e98;
    const MESSAGE_VTABLE: u64 = 0x0046_d8c0;
    const TEMPORARY_HEAD: u32 = 0x0026_1d80;
    const ADDRESS_LEFTOVER: u64 = 0x0048_0000;
    let man = this as u32;
    let mut known = false;
    for check in [BUDDY_MAN_IS_BUDDY, BUDDY_MAN_IS_BLOCKED, BUDDY_MAN_IS_TEMP] {
        if check == BUDDY_MAN_IS_TEMP {
            c.g[V0][0] = ADDRESS_LEFTOVER;
        }
        if call_wide(c, check, [this, from])? != 0 {
            known = true;
            break;
        }
    }
    if !known {
        add_temporary_entry(c, this, from, TEMPORARY_HEAD, ADDRESS_LEFTOVER)?;
    }
    c.g[V0][0] = ADDRESS_LEFTOVER;
    let args = [MESSAGE_SIZE, MESSAGE_TAG, ALLOC_FLAGS, 0];
    let message = call_wide(c, EA_MEM_ALLOC, args)?;
    let at = message as u32;
    c.sw(at.wrapping_add(0xc), MESSAGE_VTABLE);
    c.g[V0][0] = MESSAGE_VTABLE;
    call_wide(c, CBX_STRING_CTOR_CSTR, [message, from])?;
    call_wide(c, CBX_STRING_CTOR_CSTR, [sx(at.wrapping_add(4)), text])?;
    // The date's pointer was kept as a word.
    let date = sx(date as u32);
    call_wide(c, CBX_STRING_CTOR_CSTR, [sx(at.wrapping_add(8)), date])?;
    let vector = man.wrapping_add(BUDDY_MESSAGES);
    // The insert gets the message in a word of the old frame.
    lend(c, FRAME, |c, sp| {
        let slot = sp.wrapping_add(LENT_SLOT);
        push_pointer(c, vector, message, slot, MESSAGE_VECTOR_INSERT, |c| {
            c.lw(vector.wrapping_add(0xc))
        })
    })
}

/// `void BuddyMan_OnMessageReceived(BuddyMan* self, Packet* msg)` (0x261a28): keep a message from
/// the buddy server unless its sender is blocked. A sender's oldest message goes when there are
/// more than 30.
///
/// The original joined subject and body without a limit, let a body of 2048 characters run into
/// the subject, and printed a missing date from words that nobody had written. This cuts both
/// texts at the end of their buffers and leaves such a date empty.
pub fn buddy_man_on_message_received(c: &mut Cpu, this: u64, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x1230;
    const LENT_TEXT: u32 = 0x800;
    const LENT_SENDER: u32 = 0x10d0;
    const LENT_DATE: u32 = 0x1110;
    const TYPE_SIZE: i64 = 2;
    const SENDER_SIZE: i64 = 0x40;
    const BODY_SIZE: u32 = 0x800;
    const SUBJECT_SIZE: i64 = 0x8cf;
    const MAX_TEXT: usize = 0x8cf;
    const MAX_MESSAGES: i64 = 30;
    const FIND_MESSAGE_HEAD: u32 = 0x0026_1bd0;
    const EVENT_MESSAGE: u32 = 0x109;
    let field = |c: &mut Cpu, key: u64| {
        let record = c.lw(msg.wrapping_add(0xc)) as u32;
        tag_field_find(c, record, key as u32)
    };
    let text = |c: &mut Cpu, key, size, default| -> FieldString {
        let data = field(c, key);
        string_value(c, data, size, default)
    };
    // The game reads the type and does nothing with it.
    text(c, KEY_TYPE, TYPE_SIZE, NOT_PRESENT);
    let sender = text(c, KEY_USER, SENDER_SIZE, NOT_PRESENT);
    // Each call that reads the sender gets it at its place in the old frame.
    let lend_sender = |c: &mut Cpu, sp: u32| {
        let lent_sender = sp.wrapping_add(LENT_SENDER);
        write_text(c, lent_sender, sender.text());
        sx(lent_sender)
    };
    let blocked = lend(c, FRAME, |c, sp| {
        let from = lend_sender(c, sp);
        c.g[V0][0] = sender.result;
        call_wide(c, BUDDY_MAN_IS_BLOCKED, [this, from])
    })?;
    if blocked != 0 {
        return Ok(blocked);
    }

    let mut message = text(c, KEY_SUBJECT, SUBJECT_SIZE, NO_SUBJECT)
        .text()
        .to_vec();
    let body = field(c, KEY_BODY);
    message.extend(unescaped_string(c, body, BODY_SIZE, NOT_PRESENT));
    message.truncate(MAX_TEXT);
    let time = field(c, KEY_TIME);
    c.g[V0][0] = sx(time);
    let date = match date_value(c, sx(time), 0)? {
        Some(date) => {
            let args = [date.month, date.day, date.year, date.hour, date.minute];
            sprintf_guest_format(c, DATE_FORMAT, &args.map(|n| Arg::Int(sx(n))))
        }
        None => Vec::new(),
    };
    lend(c, FRAME, |c, sp| {
        let from = lend_sender(c, sp);
        let [lent_text, lent_date] = [LENT_TEXT, LENT_DATE].map(|at| sp.wrapping_add(at));
        write_text(c, lent_text, &message);
        write_text(c, lent_date, &date);
        c.g[V0][0] = date.len() as u64;
        let args = [this, from, sx(lent_text), sx(lent_date)];
        call_wide(c, BUDDY_MAN_ADD_MESSAGE, args)
    })?;
    let count = lend(c, FRAME, |c, sp| {
        let from = lend_sender(c, sp);
        call_wide(c, BUDDY_MAN_COUNT_MESSAGES_FROM, [this, from])
    })? as i64;
    if count > MAX_MESSAGES {
        delete_first_message(c, this, sender.text(), FIND_MESSAGE_HEAD)?;
    } else {
        c.g[V0][0] = 1;
    }
    let lobby = lobby_manager(c) as u32;
    post_buddy_event(c, lobby, EVENT_MESSAGE)
}

/// Delete the first message from `sender`.
fn delete_first_message(c: &mut Cpu, this: u64, sender: &[u8], head: u32) -> R<()> {
    let count = |c: &mut Cpu| {
        let messages = (this as u32).wrapping_add(BUDDY_MESSAGES);
        let end = c.lw(messages.wrapping_add(8)) as u32;
        let begin = c.lw(messages.wrapping_add(4)) as u32;
        sx((end.wrapping_sub(begin) as i32 >> 2) as u32)
    };
    let mut before = count(c);
    c.g[V0][0] = before;
    let mut n = 0;
    while before != 0 {
        let message = call_wide(c, BUDDY_MAN_GET_MESSAGE, [this, sx(n)])? as u32;
        if message != 0 {
            let from = c.lw(message) as u32;
            if guest_text(c, from) == sender {
                c.g[V0][0] = 0;
                call_wide(c, BUDDY_MAN_DELETE_MESSAGE_AT, [this, sx(n)])?;
                return Ok(());
            }
        }
        n += 1;
        before = u64::from(sx(n) < count(c));
        c.g[V0][0] = before;
        if before != 0 {
            poll(c, head);
        }
    }
    Ok(())
}

/// `int BuddyMan_SendMessage(BuddyMan* self, const char* to, const char* text)` (0x262690): send a
/// chat message to a player.
pub fn buddy_man_send_message(c: &mut Cpu, this: u64, to: u64, text: u64) -> R<u64> {
    const FRAME: u32 = 0x1040;
    const RECORD_SIZE: u32 = 0x1000;
    const SEND_REPLY: u32 = 0x0026_8fe0;
    let man = this as u32;
    let seconds = |c: &mut Cpu| c.lw(man.wrapping_add(BUDDY_SEND_SECONDS));
    let mut record = TagRecord::new(RECORD_SIZE);
    record.set_string(c, KEY_TYPE, TYPE_CHAT)?;
    record.set_string(c, KEY_SUBJECT, NO_TEXT)?;
    record.set_string(c, KEY_USER, to)?;
    record.set_string_escaped(c, KEY_BODY, text)?;
    let allowed = seconds(c);
    c.g[V0][0] = record.set_number(c, KEY_SECONDS, allowed)?;
    // The record is lent at the bottom of the old frame.
    lend(c, FRAME, |c, sp| {
        record.lend(c, sp);
        let api = c.lw(man.wrapping_add(BUDDY_SESSION));
        let args = [api, sx(sp), sx(SEND_REPLY), this, seconds(c)];
        call_wide(c, BUDDY_API_SEND, args)
    })
}

/// The up to three location names of a presence (guest string pointers, whole registers).
pub type PresenceNames = [u64; 3];

/// `void BuddyMan_SetPresence(BuddyMan* self, int state, int location, const char* name1,
/// const char* name2, const char* name3)` (0x262768): tell the buddy server where this player is.
/// The names end at the first null one.
pub fn buddy_man_set_presence(
    c: &mut Cpu,
    this: u64,
    state: u64,
    location: u64,
    names: PresenceNames,
) -> R<u64> {
    const FRAME: u32 = 0xc0;
    const RECORD_SIZE: u32 = 0x50;
    const SSX3: u64 = 3;
    const DELAY_MS: u64 = 2000;
    let man = this as u32;
    let api = |c: &mut Cpu| c.lw(man.wrapping_add(BUDDY_SESSION));
    if api(c) == 0 {
        return Ok(0);
    }
    let mut record = TagRecord::new(RECORD_SIZE);
    let product = c.lw(man.wrapping_add(BUDDY_RESOURCE));
    record.set_string(c, KEY_PRODUCT, product)?;
    record.set_number(c, KEY_SKU, SSX3)?;
    c.g[V0][0] = record.set_number(c, KEY_LOCATION, location)?;
    for (key, name) in KEY_LOCATION_NAMES.into_iter().zip(names) {
        if name == 0 {
            break;
        }
        c.g[V0][0] = record.set_string(c, key, name)?;
    }
    let args = [api(c)];
    call_wide(c, BUDDY_API_CLEAR_PRESENCE, args)?;
    // The record is lent at the bottom of the old frame.
    lend(c, FRAME, |c, sp| {
        record.lend(c, sp);
        let args = [api(c), sx(sp)];
        call_wide(c, BUDDY_API_SET_PRESENCE_TEXT, args)
    })?;
    let args = [api(c), LANGUAGE_FIELD, LANGUAGE_NAME];
    call_wide(c, BUDDY_API_SET_PRESENCE_FIELD, args)?;
    let product = c.lw(man.wrapping_add(BUDDY_RESOURCE));
    let show = call_wide(c, BUDDY_MAN_MAP_PRESENCE_STATE, [this, state])?;
    let args = [api(c), product, show, DELAY_MS];
    call_wide(c, BUDDY_API_SET_PRESENCE, args)
}

// --- BuddyMan_ChangeRosterEntry (0x261ef8). ----------------------------------------------------

/// Remove a pending challenger if `has_challenger` is nonzero, then clear `*err`.
fn finish_found(c: &mut Cpu, self_: u64, name: u64, err_lo: u32, has_challenger: u64) -> R<()> {
    if has_challenger != 0 {
        call_full(
            c,
            BUDDY_MAN_REMOVE_CHALLENGER,
            [self_, name, 0, 0, 0, 0, 0, 0],
        )?;
    }
    c.sw(err_lo, 0);
    Ok(())
}

/// `void BuddyMan_ChangeRosterEntry(BuddyMan* self, const char* name, int kind, int* err)`
/// (0x261ef8): look the name up through `BuddyApi_Find`. Absent: add it as `kind` through
/// `BuddyMan_AddRosterEntry`; clear `*err` when the callee left it zero. Present: delete it
/// (`BuddyApi_Del`), note whether a challenger exists, then re-add according to `kind` and the
/// old record's flags:
/// - kind 1 (blocked): unless already blocked (`flags & 0x200`), re-add as blocked; on a failed
///   re-add either return or (when a challenger exists) drop the challenger and return without
///   clearing `*err`; otherwise fall through to the cleanup.
/// - kind 2 (temporary): unless already temporary (`flags & 0x100000`), re-add as temporary;
///   failed re-add returns without cleanup; success cleans up.
/// - kind 0 (buddy): unless already a buddy (`flags & 4`), re-add as buddy; on a failed re-add
///   return without cleanup unless the old entry was temporary, in which case retry as temporary
///   with the old frame base as the throwaway `*err` out-word. On success, a temporary old entry
///   drops the challenger flag before cleanup.
/// - any other kind only deletes and cleans up.
///
/// Cleanup drops a pending challenger and clears `*err`. Whole-register argument lanes are kept
/// as the generated body passes them; `kind` is compared whole 64-bit.
pub fn buddy_man_change_roster_entry(
    c: &mut Cpu,
    self_: u64,
    name: u64,
    kind: u64,
    err: u64,
) -> R<()> {
    let self_lo = self_ as u32;
    let err_lo = err as u32;
    let api = c.lw(self_lo.wrapping_add(BUDDY_SESSION));
    let entry = call_full(c, BUDDY_API_FIND, [api, name, kind, err, 0, 0, 0, 0])?;
    if entry == 0 {
        call_full(
            c,
            BUDDY_MAN_ADD_ROSTER_ENTRY,
            [self_, name, kind, err, 0, 0, 0, 0],
        )?;
        if c.lw(err_lo) != 0 {
            return Ok(());
        }
        c.sw(err_lo, 0);
        return Ok(());
    }
    let api = c.lw(self_lo.wrapping_add(BUDDY_SESSION));
    let flags = c.lw((entry as u32).wrapping_add(BUDDY_ENTRY_FLAGS));
    call_full(
        c,
        BUDDY_API_DEL,
        [
            api,
            entry,
            ROSTER_REMOVE_REPLY_THUNK as u64,
            self_,
            ADD_ROSTER_T0,
            0,
            0,
            0,
        ],
    )?;
    let has_challenger = call_full(c, BUDDY_MAN_HAS_CHALLENGER, [self_, name, 0, 0, 0, 0, 0, 0])?;
    if kind == 1 {
        if (flags & 0x200) != 0 {
            call_full(
                c,
                BUDDY_MAN_ADD_ROSTER_ENTRY,
                [self_, name, 2, err, entry, 0, 0, 0],
            )?;
            if c.lw(err_lo) != 0 {
                return Ok(());
            }
            finish_found(c, self_, name, err_lo, has_challenger)
        } else {
            call_full(
                c,
                BUDDY_MAN_ADD_ROSTER_ENTRY,
                [self_, name, 1, err, entry, 0, 0, 0],
            )?;
            if c.lw(err_lo) == 0 {
                return finish_found(c, self_, name, err_lo, has_challenger);
            }
            if has_challenger == 0 {
                return Ok(());
            }
            call_full(
                c,
                BUDDY_MAN_REMOVE_CHALLENGER,
                [self_, name, 0, 0, 0, 0, 0, 0],
            )?;
            Ok(())
        }
    } else if (kind as i64) < 2 {
        if kind == 0 {
            if (flags & 0x4) != 0 {
                return finish_found(c, self_, name, err_lo, has_challenger);
            }
            call_full(
                c,
                BUDDY_MAN_ADD_ROSTER_ENTRY,
                [self_, name, 0, err, entry, 0, 0, 0],
            )?;
            if c.lw(err_lo) == 0 {
                let has = if (flags & 0x100000) != 0 {
                    0
                } else {
                    has_challenger
                };
                return finish_found(c, self_, name, err_lo, has);
            }
            if (flags & 0x100000) == 0 {
                return Ok(());
            }
            // The throwaway `err` word is the old frame's base.
            lend(c, CHANGE_ROSTER_FRAME, |c, frame| {
                call_full(
                    c,
                    BUDDY_MAN_ADD_ROSTER_ENTRY,
                    [self_, name, 2, sx(frame), entry, 0, 0, 0],
                )
            })?;
            Ok(())
        } else {
            finish_found(c, self_, name, err_lo, has_challenger)
        }
    } else if kind == 2 {
        if (flags & 0x100000) != 0 {
            return finish_found(c, self_, name, err_lo, has_challenger);
        }
        call_full(
            c,
            BUDDY_MAN_ADD_ROSTER_ENTRY,
            [self_, name, 2, err, entry, 0, 0, 0],
        )?;
        if c.lw(err_lo) != 0 {
            return Ok(());
        }
        finish_found(c, self_, name, err_lo, has_challenger)
    } else {
        finish_found(c, self_, name, err_lo, has_challenger)
    }
}

/// `BuddyMan_ChangeRosterEntry` with the status out-word as a value: `err_init` is the word's
/// incoming value (the body reads it back after a callee that leaves it alone) and the result is
/// its final value. The word is lent (a stack cell) only to the register-level `Find` and
/// `AddRosterEntry` callees that write it. The pointer form below is the same body on a caller's
/// own word.
pub fn buddy_man_change_roster_entry_value(
    c: &mut Cpu,
    self_: u64,
    name: u64,
    kind: u64,
    err_init: u32,
) -> R<u32> {
    lend(c, 0x10, |c, cell| -> R<u32> {
        c.sw(cell, u64::from(err_init));
        buddy_man_change_roster_entry(c, self_, name, kind, sx(cell))?;
        Ok(c.lw(cell) as u32)
    })
}

// --- BuddyMan_FindRosterEntryNoCase (0x2624f8). ------------------------------------------------

/// `int BuddyMan_FindRosterEntryNoCase(BuddyMan* self, char** name)` (0x2624f8): index of the
/// first roster entry whose name matches `*name` case-insensitively, or -1 (null name pointer,
/// empty roster, or no match). Loop head (event check) is 0x262540.
pub fn buddy_man_find_roster_entry_no_case(c: &mut Cpu, self_: u64, name: u64) -> R<u32> {
    if name == 0 {
        return Ok(0xffff_ffff);
    }
    // The old body leaves the incoming name register in a1 when calling GetRosterCount.
    let count = call_full(
        c,
        BUDDY_MAN_GET_ROSTER_COUNT,
        [self_, name, 0, 0, 0, 0, 0, 0],
    )?;
    if (count as i64) <= 0 {
        return Ok(0xffff_ffff);
    }
    let mut i: i32 = 0;
    loop {
        let entry = call_full(
            c,
            BUDDY_MAN_GET_ROSTER_ENTRY,
            [self_, sx(i as u32), 0, 0, 0, 0, 0, 0],
        )?;
        if entry != 0 {
            let key = c.lw(name as u32);
            let cmp = call_full(c, STR_CASE_CMP, [key, entry, 0, 0, 0, 0, 0, 0])?;
            if cmp == 0 {
                return Ok(i as u32);
            }
        }
        i = (i as u32).wrapping_add(1) as i32;
        if !((i as i64) < (count as i64)) {
            return Ok(0xffff_ffff);
        }
        if event_due(c) {
            deliver_event_here(c, FIND_LOOP_HEAD);
        }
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

fn a_buddy_man_on_message_received(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_message_received)
}

fn e_buddy_man_on_message_received(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_message_received(
        c,
        a.d(0),
        a.d(1) as u32,
    )?))
}

fn a_buddy_man_add_message(c: &mut Cpu) {
    adapt(c, e_buddy_man_add_message)
}

fn e_buddy_man_add_message(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_add_message(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_add_roster_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, name, kind, error, old] = std::array::from_fn(|i| arg64(c, i));
    let r = add_roster_entry(c, this, name, kind, old, |c, e| {
        c.sw(error as u32, e.into())
    });
    done_u64(c, ra, r);
}

fn a_buddy_man_send_message(c: &mut Cpu) {
    adapt(c, e_buddy_man_send_message)
}

fn e_buddy_man_send_message(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_send_message(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_buddy_man_set_presence(c: &mut Cpu) {
    adapt(c, e_buddy_man_set_presence)
}

fn e_buddy_man_set_presence(c: &mut Cpu, a: &Args) -> Done {
    let names = [a.d(3), a.d(4), a.d(5)];
    Ok(Out::raw(buddy_man_set_presence(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        names,
    )?))
}

fn a_buddy_man_change_roster_entry(c: &mut Cpu) {
    adapt(c, e_buddy_man_change_roster_entry)
}

fn e_buddy_man_change_roster_entry(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_change_roster_entry(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_buddy_man_find_roster_entry_no_case(c: &mut Cpu) {
    adapt(c, e_buddy_man_find_roster_entry_no_case)
}

fn e_buddy_man_find_roster_entry_no_case(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_find_roster_entry_no_case(
        c,
        a.d(0),
        a.d(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// BuddyMan_SetPresence called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_set_presence(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262768;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_set_presence)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            ssx3_ee_rt::cpu::sx(x5),
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let names = [
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            ssx3_ee_rt::cpu::sx(x5),
        ];
        let r = buddy_man_set_presence(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            names,
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_1a28,
        a_buddy_man_on_message_received,
        "BuddyMan_OnMessageReceived",
    ),
    (0x0026_1cd0, a_buddy_man_add_message, "BuddyMan_AddMessage"),
    (
        0x0026_20d8,
        a_buddy_man_add_roster_entry,
        "BuddyMan_AddRosterEntry",
    ),
    (
        0x0026_2690,
        a_buddy_man_send_message,
        "BuddyMan_SendMessage",
    ),
    (
        0x0026_2768,
        a_buddy_man_set_presence,
        "BuddyMan_SetPresence",
    ),
    (
        0x0026_1ef8,
        a_buddy_man_change_roster_entry,
        "BuddyMan_ChangeRosterEntry",
    ),
    (
        0x0026_24f8,
        a_buddy_man_find_roster_entry_no_case,
        "BuddyMan_FindRosterEntryNoCase",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_23`).
    const GATE: u32 = DATA + 0x2a50;
    const MAGIC: u32 = 0x5e21_0036;

    const CFG_CALLS: u32 = DATA + 0x10000;
    const CFG_UNWIND: u32 = DATA + 0x10004;

    // FindRosterEntryNoCase fixture words.
    const F_CNT_COUNT: u32 = DATA + 0x10100;
    const F_CNT_ENTRY: u32 = DATA + 0x10104;
    const F_CNT_CMP: u32 = DATA + 0x10108;
    const F_COUNT_ANS: u32 = DATA + 0x10110;
    const F_ENTRIES: u32 = DATA + 0x10120;
    const F_CMPS: u32 = DATA + 0x10140;
    const F_RESULT: u32 = DATA + 0x10240;
    const F_NAME_WORD: u32 = DATA + 0x11000;
    const F_NAME_STR: u32 = DATA + 0x11100;
    const F_ENTRY_BASE: u32 = DATA + 0x13000;

    // ChangeRosterEntry fixture words.
    const C_CNT_FIND: u32 = DATA + 0x10300;
    const C_CNT_DEL: u32 = DATA + 0x10304;
    const C_CNT_ADD: u32 = DATA + 0x10308;
    const C_CNT_HAS: u32 = DATA + 0x1030c;
    const C_CNT_REM: u32 = DATA + 0x10310;
    const C_FIND_SCRIPT: u32 = DATA + 0x10340; // 8 whole-register answers
    const C_ADD_SCRIPT: u32 = DATA + 0x10380; // 8 err words
    const C_HAS_SCRIPT: u32 = DATA + 0x103a0; // 8 bool words
    const C_J_ADD_T0: u32 = DATA + 0x103c0; // 8 journaled t0 lanes
    const C_J_DEL_T0: u32 = DATA + 0x10400;
    const C_SELF: u32 = DATA + 0x12000;
    const C_ENTRY: u32 = DATA + 0x12100;
    const C_ERR: u32 = DATA + 0x12200;
    const C_NAME: u32 = DATA + 0x12300;
    const C_API: u32 = DATA + 0x12400;

    fn begin_call(c: &mut Cpu, counter: u32) -> (u32, u32) {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        let g = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, g.wrapping_add(1));
        (n, g + 1)
    }

    fn finish(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn unwind(c: &mut Cpu, g: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == g {
            c.g[V0][0] = sx(0x1111_1111);
            for r in [A0, A1, A2, A3] {
                c.g[r][0] = 0;
            }
            c.pc = 0xdead_0000 | (g << 4);
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_roster_count s07 OVERRIDE_00262598 f_00262598__generated |c| {
            let (_, g) = begin_call(c, F_CNT_COUNT);
            if unwind(c, g) { return; }
            let v = c.bus.read32(F_COUNT_ANS);
            finish(c, sx(v));
        };
        fake_get_roster_entry s07 OVERRIDE_002625C8 f_002625c8__generated |c| {
            let (n, g) = begin_call(c, F_CNT_ENTRY);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read32(F_ENTRIES + 4 * n) } else { 0 };
            finish(c, sx(v));
        };
        fake_str_case_cmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| {
            let (n, g) = begin_call(c, F_CNT_CMP);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read32(F_CMPS + 4 * n) } else { 1 };
            finish(c, sx(v));
        };
        fake_buddy_api_find s14 OVERRIDE_003F14D8 f_003f14d8__generated |c| {
            let (n, g) = begin_call(c, C_CNT_FIND);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read64(C_FIND_SCRIPT + 8 * n) } else { 0 };
            finish(c, v);
        };
        fake_buddy_api_del s14 OVERRIDE_003F11F8 f_003f11f8__generated |c| {
            let (n, g) = begin_call(c, C_CNT_DEL);
            if unwind(c, g) { return; }
            if n < 8 {
                c.bus.write64(C_J_DEL_T0 + 8 * n, c.g[T0][0]);
            }
            finish(c, 0);
        };
        fake_add_roster_entry s07 OVERRIDE_002620D8 f_002620d8__generated |c| {
            let (n, g) = begin_call(c, C_CNT_ADD);
            if unwind(c, g) { return; }
            if n < 8 {
                c.bus.write64(C_J_ADD_T0 + 8 * n, c.g[T0][0]);
            }
            let err_val = if n < 8 { c.bus.read32(C_ADD_SCRIPT + 4 * n) } else { 0 };
            let err_ptr = c.g[A3][0] as u32;
            c.bus.write32(err_ptr, err_val);
            finish(c, 0);
        };
        fake_has_challenger s07 OVERRIDE_00263128 f_00263128__generated |c| {
            let (n, g) = begin_call(c, C_CNT_HAS);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read32(C_HAS_SCRIPT + 4 * n) } else { 0 };
            finish(c, sx(v));
        };
        fake_remove_challenger s07 OVERRIDE_00263018 f_00263018__generated |c| {
            let (_, g) = begin_call(c, C_CNT_REM);
            if unwind(c, g) { return; }
            finish(c, 0);
        };
    }

    // --- BuddyMan_ChangeRosterEntry boundary. -------------------------------------------------
    // Branches: not found with AddRosterEntry err=0/nonzero; found kind 1 (already blocked ->
    // re-add as temporary; blocked re-add success cleanup with/without challenger; failed with
    // and without challenger, direct RemoveChallenger path); kind 2 (already temporary cleanup;
    // re-add success cleanup; failed return); kind 0 (already buddy cleanup; re-add success with
    // and without old temporary flag; failed non-temporary return; failed temporary retry as
    // temporary with frame-base out-word); other kinds (3, -1, noncanonical high word); cleanup
    // with and without challenger; unwind at call indices 1..5; noncanonical whole entry pointer
    // from BuddyApi_Find forwarded to AddRosterEntry's t0 and journaled in RAM.

    fn change_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_1ef8, 0);
        c.pc = 0x0026_1ef8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write32(CFG_CALLS, 0);
        c.bus.write32(CFG_UNWIND, 0);
        for i in 0..(0x140u32 / 4) {
            c.bus.write32(DATA + 0x10300 + 4 * i, 0);
        }
        fill(c, &mut r, C_SELF, 0x100 / 4);
        fill(c, &mut r, C_ENTRY, 0x100 / 4);
        fill(c, &mut r, C_API, 0x20 / 4);
        for i in 0..8u32 {
            c.bus
                .write8(C_NAME + i, b'a' + ((seed as u8 + i as u8) % 26));
        }
        c.bus.write8(C_NAME + 8, 0);
        c.bus.write32(C_SELF + BUDDY_SESSION, C_API);
        let mut find_ret: u64 = C_ENTRY as u64;
        let kind: u64;
        let mut flags: u32 = 0;
        let mut has: u32 = 0;
        let add_err: u32;
        let err_init: u32;
        match seed % 19 {
            0 => {
                find_ret = 0;
                kind = 0;
                err_init = 7;
                add_err = 0;
            }
            1 => {
                find_ret = 0;
                kind = 1;
                err_init = 0;
                add_err = 5;
            }
            2 => {
                kind = 1;
                flags = 0x200;
                has = 0;
                err_init = 3;
                add_err = 0;
            }
            3 => {
                kind = 1;
                flags = 0x200;
                has = 1;
                err_init = 3;
                add_err = 9;
            }
            4 => {
                kind = 1;
                flags = 0;
                has = 0;
                err_init = 7;
                add_err = 0;
            }
            5 => {
                kind = 1;
                flags = 0;
                has = 1;
                err_init = 7;
                add_err = 0;
            }
            6 => {
                kind = 1;
                flags = 0;
                has = 0;
                err_init = 7;
                add_err = 4;
            }
            7 => {
                kind = 1;
                flags = 0;
                has = 1;
                err_init = 7;
                add_err = 4;
            }
            8 => {
                kind = 2;
                flags = 0x100000;
                has = 0;
                err_init = 6;
                add_err = 0;
            }
            9 => {
                kind = 2;
                flags = 0;
                has = 1;
                err_init = 6;
                add_err = 0;
            }
            10 => {
                kind = 2;
                flags = 0;
                has = 1;
                err_init = 6;
                add_err = 8;
            }
            11 => {
                kind = 0;
                flags = 4;
                has = 1;
                err_init = 5;
                add_err = 0;
            }
            12 => {
                kind = 0;
                flags = 0x100000;
                has = 1;
                err_init = 5;
                add_err = 0;
            }
            13 => {
                kind = 0;
                flags = 0;
                has = 1;
                err_init = 5;
                add_err = 0;
            }
            14 => {
                kind = 0;
                flags = 0;
                has = 1;
                err_init = 5;
                add_err = 8;
            }
            15 => {
                kind = 0;
                flags = 0x100000;
                has = 0;
                err_init = 5;
                add_err = 8;
            }
            16 => {
                kind = 3;
                flags = 0;
                has = 1;
                err_init = 4;
                add_err = 0;
            }
            17 => {
                kind = u64::MAX;
                flags = 0;
                has = 1;
                err_init = 4;
                add_err = 0;
            }
            _ => {
                kind = 0x1_0000_0001;
                flags = 0;
                has = 1;
                err_init = 4;
                add_err = 0;
            }
        }
        let unwind_at = match seed / 19 {
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            _ => 0,
        };
        let find_val: u64 = if seed % 23 == 0 && find_ret != 0 {
            0x1234_5678_0000_0000u64 | find_ret
        } else {
            find_ret
        };
        c.bus.write64(C_FIND_SCRIPT, find_val);
        c.bus.write64(C_FIND_SCRIPT + 8, find_val);
        c.bus.write32(C_ADD_SCRIPT, add_err);
        c.bus.write32(C_ADD_SCRIPT + 4, add_err);
        c.bus.write32(C_HAS_SCRIPT, has);
        c.bus.write32(C_ENTRY + BUDDY_ENTRY_FLAGS, flags);
        c.bus.write32(C_ERR, err_init);
        c.bus.write32(CFG_UNWIND, unwind_at);
        c.g[A0][0] = sx(C_SELF);
        c.g[A1][0] = sx(C_NAME);
        c.g[A2][0] = kind;
        c.g[A3][0] = sx(C_ERR);
        arm(c);
    }

    fn new_change(c: &mut Cpu) {
        a_buddy_man_change_roster_entry(c);
    }

    fn new_change_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let init = c.lw(C_ERR) as u32;
        let r = buddy_man_change_roster_entry_value(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), init);
        if let Ok(status) = r {
            c.sw(C_ERR, u64::from(status));
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    #[test]
    fn buddy_man_change_roster_entry_value_boundary() {
        // Same fixtures as the pointer form: every branch of the body, with the status word
        // owned by the core instead of the caller.
        fakes::boundary(new_change_value, 128, &|c, seed| change_fixture(c, seed));
    }

    #[test]
    fn buddy_man_change_roster_entry_boundary() {
        fakes::boundary(new_change, 128, &|c, seed| change_fixture(c, seed));
    }

    // --- BuddyMan_FindRosterEntryNoCase boundary. ----------------------------------------------
    // Branches: null name pointer; GetRosterCount zero and negative; entries returning null
    // (skipped); non-null entries with strcasecmp mismatch; match at index 0/1/4/3; mixed null and
    // non-null entries; noncanonical high words in the name pointer; unwind at call indices 1
    // (GetRosterCount), 2 (first GetRosterEntry) and 3 (first strcasecmp).

    fn find_fixture(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_24f8, 0);
        c.pc = 0x0026_24f8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(F_RESULT, 0);
        c.bus.write32(CFG_CALLS, 0);
        c.bus.write32(CFG_UNWIND, 0);
        for i in 0..(0x80u32 / 4) {
            c.bus.write32(DATA + 0x10100 + 4 * i, 0);
        }
        c.bus.write32(F_NAME_WORD, F_NAME_STR);
        c.bus.write8(F_NAME_STR, b'a');
        c.bus.write8(F_NAME_STR + 1, b'b');
        c.bus.write8(F_NAME_STR + 2, 0);
        let mut count: i32 = 0;
        let mut entries = [0u32; 8];
        let mut cmps = [0u32; 8];
        let mut unwind_at: u32 = 0;
        let mut null_name = false;
        let e = F_ENTRY_BASE;
        match seed % 12 {
            0 => {
                null_name = true;
            }
            1 => {
                count = 0;
            }
            2 => {
                count = -1;
            }
            3 => {
                count = 4;
            }
            4 => {
                count = 3;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                cmps[0] = 1;
                cmps[1] = 1;
                cmps[2] = 1;
            }
            5 => {
                count = 2;
                entries[0] = e;
                entries[1] = e + 0x10;
                cmps[0] = 1;
                cmps[1] = 0;
            }
            6 => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                cmps[1] = 1;
                cmps[2] = 1;
                cmps[3] = 0;
            }
            7 => {
                count = 5;
                entries[0] = e;
                entries[2] = e + 0x10;
                entries[4] = e + 0x20;
                cmps[0] = 1;
                cmps[1] = 1;
                cmps[2] = 0;
            }
            8 => {
                count = 1;
                entries[0] = e;
                cmps[0] = 1;
            }
            9 => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                unwind_at = 1;
            }
            10 => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                cmps[1] = 0;
                unwind_at = 2;
            }
            _ => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                cmps[1] = 0;
                unwind_at = 3;
            }
        }
        c.bus.write32(F_COUNT_ANS, count as u32);
        for i in 0..8usize {
            c.bus.write32(F_ENTRIES + 4 * i as u32, entries[i]);
            c.bus.write32(F_CMPS + 4 * i as u32, cmps[i]);
        }
        c.bus.write32(CFG_UNWIND, unwind_at);
        let name_arg: u64 = if null_name {
            0
        } else if seed % 5 == 0 {
            0xdead_beef_0000_0000u64 | F_NAME_WORD as u64
        } else {
            F_NAME_WORD as u64
        };
        c.g[A0][0] = sx(C_SELF);
        c.g[A1][0] = name_arg;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        arm(c);
    }

    fn new_find(c: &mut Cpu) {
        a_buddy_man_find_roster_entry_no_case(c);
        let v = c.g[V0][0];
        c.bus.write64(F_RESULT, v);
    }

    #[test]
    fn buddy_man_find_roster_entry_no_case_boundary() {
        fakes::boundary(new_find, 64, &|c, seed| find_fixture(c, seed));
    }
}

// The functions that keep records and texts of their own.
#[cfg(test)]
mod record_tests {
    use super::*;
    use crate::buddy_fakes::*;
    use crate::difftest::Rng;

    const MAN: u32 = OBJECT;
    const PACKET: u32 = OTHER;
    const OLD_ENTRY: u32 = OTHER + 0x100;
    const ERROR: u32 = OTHER + 0x200;
    const MESSAGE: u32 = OTHER + 0x300;
    const VECTOR: u32 = OTHER + 0x400;
    const PRODUCT_SLOT: u32 = 5;

    // --- AddRosterEntry. ---

    const LONGEST_NAME: usize = 0x3f;
    const LONGEST_PRODUCT: usize = 0x63;

    /// Kinds in the low digit, then the entry the player had, then how full the list is.
    fn add_entry(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const KINDS: [u64; 5] = [0, 1, 2, 3, 0x1_0000_0000];
        // The original's entry holds what the stack held: here zeros.
        clear_stack(c);
        s.always(STR_CASE_CMP, u64::from(seed % 45 != 44));
        let old = match seed / 5 % 3 {
            0 => {
                // The flags of a null entry are not read.
                c.bus.write32(ENTRY_FLAGS, [0, !0][seed as usize % 2]);
                0
            }
            1 => {
                c.bus.write32(OLD_ENTRY + ENTRY_FLAGS, 0x10_0000);
                sx(OLD_ENTRY)
            }
            _ => {
                c.bus.write32(OLD_ENTRY + ENTRY_FLAGS, 0xffef_ffff);
                sx(OLD_ENTRY)
            }
        };
        let around = seed / 15 % 4;
        s.always(BUDDY_MAN_COUNT_PERMANENT_ENTRIES, (38 + around).into());
        s.always(BUDDY_MAN_COUNT_TEMP_ENTRIES, (8 + around).into());
        let turn = seed as usize / 60;
        let name = letters([5, 0x1f, 0x20, LONGEST_NAME, 0][turn % 5]);
        let name = text(c, 0, &name);
        let product = letters([8, LONGEST_PRODUCT, 0x20][turn % 3]);
        let product = text(c, PRODUCT_SLOT, &product);
        c.bus.write32(MAN + BUDDY_RESOURCE, product);
        let words = [
            pointer(r, MAN),
            pointer(r, name),
            KINDS[seed as usize % 5],
            sx(ERROR),
            old,
        ];
        args(c, &words);
    }

    const ADD_ENTRY: Row = Row {
        entry: 0x0026_20d8,
        table: TYPED,
        seeds: 5 * 60,
        fixture: add_entry,
        exits: &[
            (&[STR_CASE_CMP], Some(0)),
            (&[STR_CASE_CMP, BUDDY_API_ADD], None),
            (&[STR_CASE_CMP, BUDDY_MAN_COUNT_PERMANENT_ENTRIES], Some(0)),
            (&[STR_CASE_CMP, BUDDY_MAN_COUNT_TEMP_ENTRIES], Some(0)),
            (
                &[
                    STR_CASE_CMP,
                    BUDDY_MAN_COUNT_PERMANENT_ENTRIES,
                    BUDDY_API_ADD,
                ],
                None,
            ),
            (
                &[STR_CASE_CMP, BUDDY_MAN_COUNT_TEMP_ENTRIES, BUDDY_API_ADD],
                None,
            ),
        ],
    };

    #[test]
    fn buddy_man_add_roster_entry_boundary() {
        check(ADD_ENTRY);
    }

    /// A longer name or product does not reach the next field, and nothing of the stack does.
    #[test]
    fn buddy_man_add_roster_entry_cuts_long_texts() {
        fn longer(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            add_entry(c, r, s, 0);
            dirty_stack(c);
            let more = [1, 0x40, 0x100][seed as usize];
            text(c, 0, &letters(LONGEST_NAME + more));
            text(c, PRODUCT_SLOT, &letters(LONGEST_PRODUCT + more));
        }
        let mut entry = [0; ROSTER_ENTRY_SIZE];
        entry[..LONGEST_NAME].copy_from_slice(&letters(LONGEST_NAME));
        entry[0x20] = 0;
        entry[0x40..0x40 + LONGEST_PRODUCT].copy_from_slice(&letters(LONGEST_PRODUCT));
        entry[0xa8] = FLAG_BUDDY as u8;
        for seed in 0..3 {
            let row = Row {
                fixture: longer,
                ..ADD_ENTRY
            };
            let (outcome, _) = alone(row, seed);
            assert_eq!(outcome.calls.last().unwrap().lent, [entry.to_vec()]);
        }
    }

    // --- AddMessage. ---

    fn add_message(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        clear_stack(c);
        c.bus.write32(ENTRY_FLAGS, !0);
        let product = text(c, PRODUCT_SLOT, b"ssx3");
        c.bus.write32(MAN + BUDDY_RESOURCE, product);
        s.answers(EA_MEM_ALLOC, &[sx(MESSAGE)]);
        s.always(STR_CASE_CMP, 1);
        // Known as a buddy, as blocked or as a temporary entry; the rest are not.
        let known = seed % 10;
        for (n, check) in (0..).zip([BUDDY_MAN_IS_BUDDY, BUDDY_MAN_IS_BLOCKED, BUDDY_MAN_IS_TEMP]) {
            s.always(check, if known == n { 0x1_0000_0000 } else { 0 });
        }
        let full = known >= 5;
        s.answers(BUDDY_MAN_COUNT_TEMP_ENTRIES, &[if full { 10 } else { 9 }]);
        s.always(
            BUDDY_MAN_COUNT_TEMP_ENTRIES,
            if known == 9 { 10 } else { 9 },
        );
        if known == 4 {
            s.always(STR_CASE_CMP, 0);
        }
        // Which entry may go: the first, the third or none.
        s.always(BUDDY_MAN_GET_ROSTER_COUNT, 4);
        match known {
            6 => s.answers(BUDDY_MAN_IS_TEMP_AT, &[0, 0, 1]),
            7 => {}
            8 => s.always(BUDDY_MAN_GET_ROSTER_COUNT, 0),
            _ => s.answers(BUDDY_MAN_IS_TEMP_AT, &[1]),
        }
        s.always(BUDDY_MAN_IS_TEMP_AT, 0);
        vector(c, MAN + BUDDY_MESSAGES, seed / 10);
        let texts = [0, 1, 2].map(|slot| {
            let at = text(c, slot, &letters(5 + 9 * slot as usize));
            pointer(r, at)
        });
        let words = [pointer(r, MAN), texts[0], texts[1], texts[2]];
        args(c, &words);
    }

    /// A vector of pointers at `at` with room, full, or empty without memory.
    fn vector(c: &mut Cpu, at: u32, shape: u32) {
        let (end, capacity) = match shape % 3 {
            0 => (VECTOR + 8, VECTOR + 0x10),
            1 => (VECTOR + 8, VECTOR + 8),
            _ => (0, VECTOR),
        };
        for (offset, word) in [(4, VECTOR), (8, end), (0xc, capacity)] {
            c.bus.write32(at + offset, word);
        }
    }

    const CTOR: u32 = CBX_STRING_CTOR_CSTR;

    #[test]
    fn buddy_man_add_message_boundary() {
        check(Row {
            entry: 0x0026_1cd0,
            table: TYPED,
            seeds: 30,
            fixture: add_message,
            exits: &[
                (
                    &[BUDDY_MAN_IS_BUDDY, EA_MEM_ALLOC, CTOR, CTOR, CTOR],
                    Some((VECTOR + 12) as u64),
                ),
                (
                    &[
                        BUDDY_MAN_IS_BUDDY,
                        BUDDY_MAN_IS_BLOCKED,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        CTOR,
                        MESSAGE_VECTOR_INSERT,
                    ],
                    None,
                ),
                (
                    &[
                        BUDDY_MAN_IS_BUDDY,
                        BUDDY_MAN_IS_BLOCKED,
                        BUDDY_MAN_IS_TEMP,
                        STR_CASE_CMP,
                        BUDDY_MAN_COUNT_TEMP_ENTRIES,
                        BUDDY_API_ADD,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        CTOR,
                    ],
                    Some(4),
                ),
                // The third entry makes room.
                (
                    &[
                        BUDDY_MAN_IS_BUDDY,
                        BUDDY_MAN_IS_BLOCKED,
                        BUDDY_MAN_IS_TEMP,
                        STR_CASE_CMP,
                        BUDDY_MAN_COUNT_TEMP_ENTRIES,
                        BUDDY_MAN_GET_ROSTER_COUNT,
                        BUDDY_MAN_IS_TEMP_AT,
                        BUDDY_MAN_GET_ROSTER_COUNT,
                        BUDDY_MAN_IS_TEMP_AT,
                        BUDDY_MAN_GET_ROSTER_COUNT,
                        BUDDY_MAN_IS_TEMP_AT,
                        BUDDY_MAN_REMOVE_TEMP_ENTRY_AT,
                        STR_CASE_CMP,
                        BUDDY_MAN_COUNT_TEMP_ENTRIES,
                        BUDDY_API_ADD,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        CTOR,
                    ],
                    None,
                ),
                // Nothing makes room, and the roster is still full.
                (
                    &[
                        BUDDY_MAN_IS_BUDDY,
                        BUDDY_MAN_IS_BLOCKED,
                        BUDDY_MAN_IS_TEMP,
                        STR_CASE_CMP,
                        BUDDY_MAN_COUNT_TEMP_ENTRIES,
                        BUDDY_MAN_GET_ROSTER_COUNT,
                        BUDDY_MAN_IS_TEMP_AT,
                        BUDDY_MAN_REMOVE_TEMP_ENTRY_AT,
                        STR_CASE_CMP,
                        BUDDY_MAN_COUNT_TEMP_ENTRIES,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                        EA_MEM_ALLOC,
                        CTOR,
                        CTOR,
                        CTOR,
                    ],
                    None,
                ),
            ],
        });
    }

    // --- OnMessageReceived. ---

    const GET_DATE: u32 = 0x003e_db08;
    /// The longest text that the original has room for.
    const LONGEST_TEXT: usize = 0x8cf;

    fn received(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let long = letters(0x3f);
        let sender = [&b"rider"[..], b"", b"a%20b", &long][seed as usize % 4];
        let (subject, body) = match seed / 4 % 5 {
            0 => (b"hello".to_vec(), b"there %26 you".to_vec()),
            1 => (Vec::new(), b"`'quoted".to_vec()),
            2 => (letters(3), Vec::new()),
            // As long as it may be.
            3 => (letters(LONGEST_TEXT - 0x7ff), letters(0x7ff)),
            _ => (letters(LONGEST_TEXT - 1), b"x".to_vec()),
        };
        let mut record = Vec::new();
        for (name, value) in [
            (&b"FROM=x\nTYPE"[..], &b"C"[..]),
            (b"USER", sender),
            (b"SUBJ", &subject),
            (b"BODY", &body),
            (b"TIME", b"2003.10.21 1:02:03"),
        ] {
            // The defaults are for missing fields.
            if !value.is_empty() {
                record.extend_from_slice(&[name, b"=", value, b"\n"].concat());
            }
        }
        let record = text(c, 0, &record);
        c.bus.write32(PACKET + 0xc, record);
        crate::tags::data::lobby_data(c);
        s.always(
            BUDDY_MAN_IS_BLOCKED,
            if seed % 13 == 12 { 0x8000_0000 } else { 0 },
        );
        s.always(GET_DATE, pick(r, &[2, 1_066_698_123, 0x7fff_ffff, 86_399]));
        let counts = [30, 31, u64::from(u32::MAX), -5i64 as u64];
        s.always(BUDDY_MAN_COUNT_MESSAGES_FROM, counts[seed as usize / 3 % 4]);
        let messages = [0, 1, 3][seed as usize / 2 % 3];
        c.bus.write32(MAN + BUDDY_MESSAGES + 4, VECTOR);
        c.bus
            .write32(MAN + BUDDY_MESSAGES + 8, VECTOR + 4 * messages);
        // The sender's first message is the last one, or there is none.
        let from = if seed % 4 == 2 { b"a b" } else { sender };
        let from = text(c, 3, &from[..from.len().min(0x3f)]);
        // A null message has no sender.
        c.bus.write32(0, from);
        let other = text(c, 4, b"rider2");
        let last = MESSAGE + 0x20 * messages.saturating_sub(1);
        for at in (MESSAGE..last).step_by(0x20) {
            c.bus.write32(at, other);
        }
        c.bus
            .write32(last, if seed % 7 == 6 { other } else { from });
        let first = if seed % 5 == 4 { 0 } else { sx(MESSAGE) };
        let answers = [first, sx(MESSAGE + 0x20), sx(MESSAGE + 0x40)];
        s.answers(BUDDY_MAN_GET_MESSAGE, &answers);
        s.always(BUDDY_MAN_GET_MESSAGE, 0);
        let words = [pointer(r, MAN), pointer(r, PACKET)];
        args(c, &words);
    }

    const RECEIVED: Row = Row {
        entry: 0x0026_1a28,
        table: TYPED,
        seeds: 120,
        fixture: received,
        exits: &[
            (&[BUDDY_MAN_IS_BLOCKED], Some(0x8000_0000)),
            (
                &[
                    BUDDY_MAN_IS_BLOCKED,
                    GET_DATE,
                    BUDDY_MAN_ADD_MESSAGE,
                    BUDDY_MAN_COUNT_MESSAGES_FROM,
                    EA_MEM_ALLOC,
                    EA_MEM_ALLOC,
                ],
                None,
            ),
            // The third message goes.
            (
                &[
                    BUDDY_MAN_IS_BLOCKED,
                    GET_DATE,
                    BUDDY_MAN_ADD_MESSAGE,
                    BUDDY_MAN_COUNT_MESSAGES_FROM,
                    BUDDY_MAN_GET_MESSAGE,
                    BUDDY_MAN_GET_MESSAGE,
                    BUDDY_MAN_GET_MESSAGE,
                    BUDDY_MAN_DELETE_MESSAGE_AT,
                    EA_MEM_ALLOC,
                    EA_MEM_ALLOC,
                ],
                None,
            ),
            // None of them is the sender's.
            (
                &[
                    BUDDY_MAN_IS_BLOCKED,
                    GET_DATE,
                    BUDDY_MAN_ADD_MESSAGE,
                    BUDDY_MAN_COUNT_MESSAGES_FROM,
                    BUDDY_MAN_GET_MESSAGE,
                    BUDDY_MAN_GET_MESSAGE,
                    BUDDY_MAN_GET_MESSAGE,
                    EA_MEM_ALLOC,
                    EA_MEM_ALLOC,
                ],
                None,
            ),
        ],
    };

    #[test]
    fn buddy_man_on_message_received_boundary() {
        check(RECEIVED);
    }

    /// The text ends where the original's buffer does, and a missing or bad date is empty.
    #[test]
    fn buddy_man_on_message_received_differences() {
        fn longer(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            received(c, r, s, 0);
            let subject = letters(LONGEST_TEXT - 1);
            let body = letters(2 + 0x7f0 * (seed as usize & 1));
            let date: &[u8] = if seed & 2 == 0 { b"" } else { b"TIME=never\n" };
            let sender = letters(0x3f + seed as usize);
            let record = [b"USER=", &sender[..], b"\nBODY=", &body, b"\n", date];
            let record = [&record.concat()[..], b"\nSUBJ=", &subject].concat();
            text(c, 0, &record);
            s.always(GET_DATE, 1);
        }
        let row = Row {
            fixture: longer,
            ..RECEIVED
        };
        for seed in 0..4 {
            let (outcome, _) = alone(row, seed);
            let added = |call: &&Call| call.target == BUDDY_MAN_ADD_MESSAGE;
            let added = outcome.calls.iter().find(added).unwrap();
            let kept = [&letters(LONGEST_TEXT - 1)[..], b"a"].concat();
            assert_eq!(added.lent, [letters(0x3f), kept, Vec::new()]);
        }
    }

    /// A body on its own ends one character before its buffer does.
    #[test]
    fn buddy_man_on_message_received_cuts_a_long_body() {
        fn longer(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            received(c, r, s, 0);
            let body = letters(0x7ff + seed as usize);
            text(c, 0, &[b"BODY=", &body[..]].concat());
        }
        let row = Row {
            fixture: longer,
            ..RECEIVED
        };
        for seed in 0..3 {
            let (outcome, _) = alone(row, seed);
            // A missing subject is a blank.
            let kept = [b" ", &letters(0x7ff)[..]].concat();
            assert_eq!(outcome.calls[2].lent[1], kept);
        }
    }

    // --- SendMessage and SetPresence. ---

    fn send_message(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let to = text(c, 0, &letters(3 * seed as usize));
        let body = match seed {
            0 => Vec::new(),
            1 => b"'quoted' & 50%\n".to_vec(),
            2 => letters(300),
            _ => b"hello".to_vec(),
        };
        let body = text(c, 1, &body);
        let seconds = [0, 7, 123_456, 0xffff_fffe][seed as usize % 4];
        c.bus.write32(MAN + BUDDY_SEND_SECONDS, seconds);
        let words = [pointer(r, MAN), pointer(r, to), pointer(r, body)];
        args(c, &words);
    }

    #[test]
    fn buddy_man_send_message_boundary() {
        check(Row {
            entry: 0x0026_2690,
            table: TYPED,
            seeds: 8,
            fixture: send_message,
            exits: &[(&[BUDDY_API_SEND], None)],
        });
    }

    fn set_presence(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let product = text(c, PRODUCT_SLOT, b"PS2/ssx3");
        c.bus.write32(MAN + BUDDY_RESOURCE, product);
        c.bus
            .write32(MAN + BUDDY_SESSION, if seed == 0 { 0 } else { 0x8123_4567 });
        // Names that fill the record end it early.
        let length = match seed {
            0..16 => 4,
            16..32 => 30,
            _ => (seed as usize - 32) / 8 + 0xc,
        };
        let names = [0, 1, 2].map(|slot| {
            let at = text(c, slot, &letters(length + slot as usize));
            if seed >> slot & 1 == 0 {
                0
            } else {
                pointer(r, at)
            }
        });
        let location = pick(r, &[0, 12, -3i64 as u64, 0x1_0000_0002]);
        let words = [
            pointer(r, MAN),
            rand64(r),
            location,
            names[0],
            names[1],
            names[2],
        ];
        args(c, &words);
    }

    #[test]
    fn buddy_man_set_presence_boundary() {
        check(Row {
            entry: 0x0026_2768,
            table: TYPED,
            seeds: 32 + 8 * 0x20,
            fixture: set_presence,
            exits: &[
                (&[], Some(0)),
                (
                    &[
                        BUDDY_API_CLEAR_PRESENCE,
                        BUDDY_API_SET_PRESENCE_TEXT,
                        BUDDY_API_SET_PRESENCE_FIELD,
                        BUDDY_MAN_MAP_PRESENCE_STATE,
                        BUDDY_API_SET_PRESENCE,
                    ],
                    None,
                ),
            ],
        });
    }
}
