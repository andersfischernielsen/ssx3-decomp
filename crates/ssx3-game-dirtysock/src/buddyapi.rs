//! `buddyapi` (dirtysock, buddy API core), native (`docs/plans/single-loop.md`, cluster n21,
//! list `list-n21-dirtysock-buddyapi-1`): product lookup, debug packet printing and packet
//! sending, user-name stripping, state/pending-op setup, and the buddy object's
//! create/destroy/config.
//!
//! The `BuddyApi` object and the game's read-only tables stay in guest RAM at their real
//! addresses and layouts, accessed through the named offsets below. Calls to every other
//! function stay `gcall`/`gcall_full` by address (same-unit calls included) so the call logs
//! match the old bodies'. `DebugPacket` lends `DebugPrintf` the three stack words of its
//! ninth..eleventh varargs at the callee's `sp`, and `SendPacket` / `SetState` lend their packet /
//! event records (`scratch::lend`), each for one call.
//!
//! Presence and message records and their texts are Rust values. A record is written to lent
//! guest memory only for the calls that read it.
//!
//! The loops check for events. Only the tests of `BuddyApi_ParsePresence` make one due.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the lent records/stack arguments the callees read), stale argument registers
//! for callees that ignore them, and the dead `v0` leftovers of void functions apart from the two
//! values the old epilogues leave live (`SetState`'s no-callback `0x636f0000` and
//! `SetPendingOp`'s new op id). Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::tags::{
    TagRecord, append_text, find_in_text, strnzcpy_value, tag_field_delete, tag_field_find,
    write_text,
};
use crate::tags_2::poll;
use crate::tags_3::{string_in_text, string_value, tag_field_get_string, token_in_text};
use crate::tagsunk_2::{call_through, call_wide};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::sprintf_slots;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TAG_FIELD_STRNZCPY: u32 = 0x003e_bb60;
const TAG_FIELD_SET_TOKEN: u32 = 0x003e_c0f8;
const BUDDY_API_LOOKUP_PRODUCT: u32 = 0x003e_fe20;
const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const BUDDY_API_DEBUG_PRINTF: u32 = 0x003e_fed0;
#[cfg(test)]
const BUDDY_API_DEBUG_PACKET: u32 = 0x003e_ff40;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
#[cfg(test)]
const LOBBY_MEM_FREE: u32 = 0x0025_9210;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// The product table (0xc-byte entries: id, s16 code, name pointer; id 0 terminates).
const BUDDY_PRODUCT_TABLE: u32 = 0x0045_12d8;
const PRODUCT_ENTRY_SIZE: u32 = 0x0c;
const PRODUCT_ENTRY_CODE: u32 = 0x4;
const PRODUCT_ENTRY_NAME: u32 = 0x8;

/// The three pending-op code words (`addu`, `delu`, `send`).
const BUDDY_OP_CODES: u32 = 0x0045_12b0;

/// Debug format strings.
const BUDDY_FMT_PACKET_HEADER: u32 = 0x0049_6b58;
const BUDDY_FMT_NULL_DATA: u32 = 0x0049_6b70;
const BUDDY_FMT_BINARY_DATA: u32 = 0x0049_6b80;
const BUDDY_FMT_LONG_DATA: u32 = 0x0049_6b90;
const BUDDY_FMT_LINE: u32 = 0x004a_4ad0;
const BUDDY_FMT_SEND: u32 = 0x004a_4ad8;

/// Four-char codes.
const BUDDY_CODE_NONE: u32 = 0x2d2d_2d2d;
const BUDDY_KIND_EVENT: u32 = 0x2a2a_2a2a;
const BUDDY_EVENT_CONN: u32 = 0x636f_6e6e;
const BUDDY_CODE_DISC: u32 = 0x6469_7363;
const BUDDY_CODE_DISCONNECTED: u32 = 0xfefe_fefe;

/// `BuddyApi` fields (`0x50c` bytes).
const BUDDY_LOOKUP: u32 = 0x0;
const BUDDY_ARIES: u32 = 0x4;
const BUDDY_STATE: u32 = 0x8;
const BUDDY_OP_COUNTER: u32 = 0x14;
const BUDDY_ACCEPT_DOTTED: u32 = 0x18;
const BUDDY_PRODUCT: u32 = 0x1c;
const BUDDY_PRESENCE_TEXT: u32 = 0x40;
const BUDDY_STATUS: u32 = 0x140;
const BUDDY_PRESENCE: u32 = 0x240;
const BUDDY_PRESENCE_DUE: u32 = 0x2c0;
const BUDDY_PRES: u32 = 0x2c8;
const BUDDY_CODE_COUNT: u32 = 0x308;
const BUDDY_CODES: u32 = 0x30c;
const BUDDY_PRODUCT_NAME: u32 = 0x314;
const BUDDY_VERSION: u32 = 0x354;
const BUDDY_MESSAGE_ARG: u32 = 0x4ac;
const BUDDY_MESSAGE_FN: u32 = 0x4b0;
const BUDDY_STATE_ARG: u32 = 0x4c0;
const BUDDY_STATE_FN: u32 = 0x4c4;
const BUDDY_OPS: u32 = 0x4c8;
const BUDDY_OP_SIZE: u32 = 0x14;
const BUDDY_OP_ID: u32 = 0x4;
const BUDDY_OP_DEADLINE: u32 = 0x8;
const BUDDY_OP_ARG: u32 = 0xc;
const BUDDY_OP_FN: u32 = 0x10;
const BUDDY_DEBUG_ARG: u32 = 0x504;
const BUDDY_DEBUG_FN: u32 = 0x508;
const BUDDY_SIZE: u32 = 0x50c;
const BUDDY_STRING_SIZE: u32 = 0x40;
const BUDDY_ARIES_BUFFER: u32 = 0x8000;
const BUDDY_FIRST_OP: u32 = 100;
const BUDDY_MS_PER_SECOND: u32 = 1000;

/// The lookup object's release function pointer.
const BUDDY_LOOKUP_RELEASE: u32 = 0xc;

/// Packet/message/event record fields.
const BUDDY_PACKET_TYPE: u32 = 0x0;
const BUDDY_PACKET_KIND: u32 = 0x4;
const BUDDY_PACKET_CODE: u32 = 0x8;
const BUDDY_PACKET_DATA: u32 = 0xc;

/// Field names of the buddy server's records.
pub(crate) const KEY_USER: u64 = 0x004a_4ae0;
const KEY_DOMAIN: u64 = 0x004a_4af0; // "DOMN"
const KEY_RESOURCE: u64 = 0x004a_4af8; // "RSRC"
const KEY_SHOW: u32 = 0x004a_4b00;
pub(crate) const KEY_PRODUCT: u64 = 0x004a_4b08; // "PROD"
const KEY_STATUS: u64 = 0x004a_4b10; // "STAT"
const KEY_PRODUCT_ID: u64 = 0x004a_4b18; // "P"
const EMPTY_TEXT: u32 = 0x004a_4ae8;

/// The size of the buffer for a name or status text.
const TEXT_SIZE: i64 = 0x100;

/// Loop back-edge heads.
const BUDDY_LOOKUP_ENTRY_HEAD: u32 = 0x003e_fe58;
const BUDDY_LOOKUP_CODE_HEAD: u32 = 0x003e_fe78;
const BUDDY_DEBUG_PACKET_SCAN_HEAD: u32 = 0x003f_0010;
const BUDDY_CONFIG_CODE_HEAD: u32 = 0x003f_0860;
const PRESENCE_SHOW_HEAD: u32 = 0x003f_0350;
const PRESENCE_FOUND_HEAD: u32 = 0x003f_03f8;
const PRESENCE_CODE_HEAD: u32 = 0x003f_04b0;

/// A roster entry (`0xb8` bytes): the player's name, the group, the product's name and text, the
/// product's language code (two letters), its index in the server's list and the show number.
pub(crate) const ROSTER_ENTRY_SIZE: usize = 0xb8;
pub(crate) const ENTRY_GROUP: u32 = 0x20;
pub(crate) const ENTRY_PRODUCT_NAME: u32 = 0x40;
const ENTRY_PRODUCT_NAME_SIZE: u64 = 0x14;
pub(crate) const ENTRY_PRODUCT_TEXT: u32 = 0x54;
const ENTRY_PRODUCT_TEXT_SIZE: i64 = 0x50;
pub(crate) const ENTRY_LANGUAGE: u32 = 0xa4;
const ENTRY_LANGUAGE_LOW: u32 = 0xa5;
const ENTRY_PRODUCT_INDEX: u32 = 0xa6;
const ENTRY_SHOW: u32 = 0xa7;
pub(crate) const ENTRY_FLAGS: u32 = 0xa8;
const ENTRY_HAS_PRODUCT: u64 = 0x2000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `f` with eight whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return the
/// low word of `v0`, for callees that read whole-register lanes.
fn gcall_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&regs))?.word())
}

/// The text at `at`, up to its NUL.
pub(crate) fn guest_text(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut text = Vec::new();
    append_text(c, &mut text, at);
    text
}

/// Send `record`, written at `sp`, as a packet of type `kind`.
pub(crate) fn send_record(
    c: &mut Cpu,
    this: u64,
    sp: u32,
    kind: &[u8; 4],
    record: &TagRecord,
) -> R<u64> {
    record.lend(c, sp);
    let kind = sx(u32::from_be_bytes(*kind));
    call_wide(c, BUDDY_API_SEND_PACKET, [this, kind, sx(sp)])
}

// --- BuddyApi_DebugPrintf. ---------------------------------------------------------------------

/// `void BuddyApi_DebugPrintf(BuddyApi* self, const char* format, ...)` (0x3efed0): give the
/// formatted text to the debug hook, if there is one. `regs` are the arguments in `a2`..`t3`; the
/// rest are at `stack`. The original wrote over its return address from `0x1000` characters on.
pub fn buddy_api_debug_printf(
    c: &mut Cpu,
    this: u32,
    format: u32,
    regs: [u64; 6],
    stack: u32,
) -> R<u64> {
    let hook = [BUDDY_DEBUG_FN, BUDDY_DEBUG_ARG].map(|field| this.wrapping_add(field));
    debug_print(c, hook, format, &regs, stack)
}

/// Give a formatted text to the debug hook whose function and argument are at `hook`, if it has
/// a function.
pub(crate) fn debug_print(
    c: &mut Cpu,
    hook: [u32; 2],
    format: u32,
    regs: &[u64; 6],
    stack: u32,
) -> R<u64> {
    /// The old frame: the lent text keeps its address.
    const FRAME: u32 = 0x1090;
    const MAX_TEXT: usize = 0xfff;
    let mut text = sprintf_slots(c, format, regs, stack);
    text.truncate(MAX_TEXT);
    let function = c.lw(hook[0]);
    if function == 0 {
        return Ok(0);
    }
    // The hook reads the text through a pointer: lent guest memory.
    lend(c, FRAME, |c, at| {
        let arg = c.lw(hook[1]);
        write_text(c, at, &text);
        call_through(c, function, [arg, sx(at)])
    })
}

// --- BuddyApi_DispatchMessage. -----------------------------------------------------------------

/// `void BuddyApi_DispatchMessage(BuddyApi* self, Packet* msg)` (0x3f0198): split the sender
/// `user@domain/resource` of a chat message into three fields and give the message to the
/// callback. The message keeps a pointer to the record, which is guest memory lent for the time
/// of the call (the tag readers, `TagFieldDelete` and the callback take its address).
pub fn buddy_api_dispatch_message(c: &mut Cpu, this: u64, msg: u64) -> R<u64> {
    /// The old frame: the lent record keeps its address.
    const FRAME: u32 = 0x960;
    const RECORD_SIZE: u32 = 0x800;
    let api = this as u32;
    let packet = msg as u32;
    lend(c, FRAME, |c, sp| -> R<u64> {
        let data = c.lw(packet.wrapping_add(BUDDY_PACKET_DATA)) as u32;
        let copy = strnzcpy_value(c, RECORD_SIZE, data);
        write_text(c, sp, &copy[..copy.len() - 1]);
        let field = tag_field_find(c, sp, KEY_USER as u32);
        let sender = string_value(c, field, TEXT_SIZE, EMPTY_TEXT);
        // A server's record can hold what `TagRecord::delete` does not take.
        tag_field_delete(c, sp, KEY_USER as u32)?;
        let mut record = TagRecord::Owned {
            bytes: guest_text(c, sp),
            limit: RECORD_SIZE as usize,
        };
        let sender = sender.text();
        let mut at = sender.splitn(2, |&byte| byte == b'@');
        record.set_bytes(c, KEY_USER, at.next().unwrap_or_default())?;
        if let Some(address) = at.next() {
            let mut slash = address.splitn(2, |&byte| byte == b'/');
            record.set_bytes(c, KEY_DOMAIN, slash.next().unwrap_or_default())?;
            if let Some(resource) = slash.next() {
                record.set_bytes(c, KEY_RESOURCE, resource)?;
            }
        }
        record.lend(c, sp);
        c.sw(packet.wrapping_add(BUDDY_PACKET_DATA), sp.into());
        c.sw(packet, u32::from_be_bytes(*b"chat").into());
        let callback = c.lw(api.wrapping_add(BUDDY_MESSAGE_FN));
        let arg = c.lw(api.wrapping_add(BUDDY_MESSAGE_ARG));
        c.g[V0][0] = callback;
        call_wide(c, callback as u32, [this, msg, arg])
    })
}

// --- BuddyApi_ParsePresence. -------------------------------------------------------------------

/// `void BuddyApi_ParsePresence(BuddyApi* self, Packet* msg, RosterEntry* entry)` (0x3f02d0): what
/// a player shows and which game they are in. The game comes as text (`PROD`), or as a product id
/// and a list of languages, of which the first one this console also has is kept.
pub fn buddy_api_parse_presence(c: &mut Cpu, this: u64, msg: u32, entry: u32) -> R<u64> {
    /// The old frame and the lent code's place in it (the address the lookup gets).
    const FRAME: u32 = 0x1b0;
    const LENT_CODE: u32 = 0x110;
    const SHOW_NAMES: u32 = 0x0045_12c0;
    const SHOW_COUNT: u32 = 6;
    let api = this as u32;
    let field = |c: &mut Cpu, key: u32| {
        let record = c.lw(msg.wrapping_add(BUDDY_PACKET_DATA)) as u32;
        tag_field_find(c, record, key)
    };
    let product_name = sx(entry.wrapping_add(ENTRY_PRODUCT_NAME));
    let product_text = entry.wrapping_add(ENTRY_PRODUCT_TEXT);
    let own_codes = sx(api.wrapping_add(BUDDY_CODES));
    let lookup = |c: &mut Cpu, product, codes, count| {
        let args = [
            this,
            product,
            codes,
            count,
            product_name,
            ENTRY_PRODUCT_NAME_SIZE,
        ];
        call_wide(c, BUDDY_API_LOOKUP_PRODUCT, args)
    };
    for at in [
        ENTRY_SHOW,
        ENTRY_LANGUAGE,
        ENTRY_PRODUCT_TEXT,
        ENTRY_PRODUCT_NAME,
    ] {
        c.sb(entry.wrapping_add(at), 0);
    }
    let show = field(c, KEY_SHOW);
    let show = string_value(c, show, TEXT_SIZE, EMPTY_TEXT);
    for n in 0..SHOW_COUNT {
        let name = c.lw(SHOW_NAMES + 4 * n) as u32;
        if guest_text(c, name) == show.text() {
            c.sb(entry.wrapping_add(ENTRY_SHOW), n.into());
            break;
        }
        poll(c, PRESENCE_SHOW_HEAD);
    }

    let product = field(c, KEY_PRODUCT as u32);
    if product != 0 {
        let flags = c.lw(entry.wrapping_add(ENTRY_FLAGS));
        c.sw(entry.wrapping_add(ENTRY_FLAGS), flags | ENTRY_HAS_PRODUCT);
    }
    let size = ENTRY_PRODUCT_TEXT_SIZE;
    let length = tag_field_get_string(c, product, product_text, size, EMPTY_TEXT)?;
    if c.lb(product_text) != 0 {
        let product = c.lw(api.wrapping_add(BUDDY_PRODUCT));
        c.g[V0][0] = length;
        lookup(c, product, own_codes, 1)?;
        let code = c.lhu(own_codes as u32);
        c.sb(entry.wrapping_add(ENTRY_LANGUAGE), code >> 8);
        c.sb(entry.wrapping_add(ENTRY_PRODUCT_INDEX), 0);
        c.sb(entry.wrapping_add(ENTRY_LANGUAGE_LOW), code);
        return Ok(c.lh(own_codes as u32));
    }

    let status = field(c, KEY_STATUS as u32);
    let status = string_value(c, status, TEXT_SIZE, EMPTY_TEXT);
    let status = status.text();
    let product = match find_in_text(c, status, b"P") {
        Some(at) => token_in_text(c, status, at),
        None => 0,
    };
    let count = |c: &mut Cpu| c.lw(api.wrapping_add(BUDDY_CODE_COUNT));
    let mut n = 0;
    while n < count(c) as i64 {
        if n > 0 {
            poll(c, PRESENCE_CODE_HEAD);
        }
        let code = c.lhu((own_codes as u32).wrapping_add(2 * n as u32)) as u16;
        let [high, low] = code.to_be_bytes();
        let language = [high, low];
        let end = language.iter().position(|&byte| byte == 0);
        let language = &language[..end.unwrap_or(language.len())];
        if let Some(at) = find_in_text(c, status, language) {
            poll(c, PRESENCE_FOUND_HEAD);
            let text = string_in_text(c, status, at, size);
            write_text(c, product_text, &text.bytes[..text.bytes.len() - 1]);
            c.sb(entry.wrapping_add(ENTRY_LANGUAGE_LOW), low.into());
            c.sb(entry.wrapping_add(ENTRY_LANGUAGE), high.into());
            c.sb(entry.wrapping_add(ENTRY_PRODUCT_INDEX), 0);
            // The low letter is put in with its sign.
            let code = i16::from(low as i8) | i16::from(high) << 8;
            // The lookup reads the code through a pointer: one lent halfword.
            lend(c, FRAME, |c, frame| {
                let lent = frame.wrapping_add(LENT_CODE);
                c.sh(lent, code as u64);
                c.g[V0][0] = code as u64;
                lookup(c, product, sx(lent), 1)
            })?;
            break;
        }
        n += 1;
    }
    let language = c.lb(entry.wrapping_add(ENTRY_LANGUAGE));
    if language != 0 {
        return Ok(language);
    }

    let count = count(c);
    c.g[V0][0] = 0;
    let code = lookup(c, product, own_codes, count)? as u16;
    let [high, low] = code.to_be_bytes();
    c.sb(entry.wrapping_add(ENTRY_PRODUCT_INDEX), 0);
    c.sb(entry.wrapping_add(ENTRY_LANGUAGE), high.into());
    c.sb(entry.wrapping_add(ENTRY_LANGUAGE_LOW), low.into());
    Ok(high as i8 as u64)
}

// --- BuddyApi_SendPresence. --------------------------------------------------------------------

/// `void BuddyApi_SendPresence(BuddyApi* self)` (0x3f0568): send what this player shows, with the
/// status and the product text if they are set, and clear the time at which it is due.
pub fn buddy_api_send_presence(c: &mut Cpu, this: u64) -> R<u64> {
    /// The old frame: the lent record keeps its address.
    const FRAME: u32 = 0x220;
    const RECORD_SIZE: u32 = 0x200;
    const STATUS_SIZE: u64 = 0x100;
    let api = this as u32;
    let status = sx(api.wrapping_add(BUDDY_STATUS));
    let product_text = sx(api.wrapping_add(BUDDY_PRESENCE_TEXT));
    let product = c.lw(api.wrapping_add(BUDDY_PRODUCT));
    if product != 0 {
        let args = [status, STATUS_SIZE, KEY_PRODUCT_ID, product];
        call_wide(c, TAG_FIELD_SET_TOKEN, args)?;
    }
    let mut bytes = strnzcpy_value(c, RECORD_SIZE, api.wrapping_add(BUDDY_PRESENCE));
    bytes.pop();
    let limit = RECORD_SIZE as usize;
    let mut record = TagRecord::Owned { bytes, limit };
    if c.lb(status as u32) != 0 {
        record.set_string(c, KEY_STATUS, status)?;
    }
    c.g[V0][0] = if c.lb(product_text as u32) != 0 {
        record.set_string(c, KEY_PRODUCT, product_text)?
    } else {
        0
    };
    // The packet record is read through a pointer: lent guest memory.
    let sent = lend(c, FRAME, |c, sp| send_record(c, this, sp, b"PSET", &record))?;
    c.sw(api.wrapping_add(BUDDY_PRESENCE_DUE), 0);
    Ok(sent)
}

// --- BuddyApi_LookupProduct. -------------------------------------------------------------------

/// `int BuddyApi_LookupProduct(BuddyApi* self, u32 product, const s16* codes, int count,
/// char* name, int size)` (0x3efe20): scan the product table for `product`, then its codes for
/// the first one of `codes`; copy the entry's name into `name` through `TagFieldStrnzcpy` and
/// return the matched code (0 when none). `product`, `count`, and the forwarded `name`/`size`
/// lanes are whole 64-bit registers in the old body.
pub fn buddy_api_lookup_product(
    c: &mut Cpu,
    product: u64,
    codes: u32,
    count: u64,
    name: u64,
    size: u64,
) -> R<u64> {
    let mut entry = BUDDY_PRODUCT_TABLE;
    let mut name_slot = BUDDY_PRODUCT_TABLE.wrapping_add(PRODUCT_ENTRY_NAME);
    let mut id = c.lw(entry);
    if id == 0 {
        return Ok(0);
    }
    loop {
        if id == product && (count as i64) > 0 {
            let mut tested: i64 = 0;
            let mut code_ptr = codes;
            loop {
                let wanted = c.lh(code_ptr) as i64;
                let entry_code = c.lh(entry.wrapping_add(PRODUCT_ENTRY_CODE)) as i64;
                tested = sx((tested as u32).wrapping_add(1)) as i64;
                if wanted != entry_code {
                    let more = tested < (count as i64);
                    code_ptr = sx(code_ptr.wrapping_add(2)) as u32;
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, BUDDY_LOOKUP_CODE_HEAD);
                    }
                    continue;
                }
                let name_ptr = c.lw(name_slot);
                gcall_full(c, TAG_FIELD_STRNZCPY, [name, size, name_ptr, 0, 0, 0, 0, 0])?;
                return Ok(c.lh(entry.wrapping_add(PRODUCT_ENTRY_CODE)));
            }
        }
        entry = sx(entry.wrapping_add(PRODUCT_ENTRY_SIZE)) as u32;
        name_slot = sx(name_slot.wrapping_add(PRODUCT_ENTRY_SIZE)) as u32;
        id = c.lw(entry);
        if id == 0 {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, BUDDY_LOOKUP_ENTRY_HEAD);
        }
    }
}

// --- BuddyApi_DebugPacket. ---------------------------------------------------------------------

/// `void BuddyApi_DebugPacket(BuddyApi* self, const char* prefix, const Packet* packet)`
/// (0x3eff40): print the packet's four-character kind/code header through `DebugPrintf` (nine
/// varargs, the last three on the stack) and then its data as text, or `[null data]`,
/// `[binary data]` or `[long data]` by the old byte classification.
pub fn buddy_api_debug_packet(c: &mut Cpu, self_: u32, prefix: u32, packet: u32) -> R<()> {
    let code_loaded = c.lw(packet.wrapping_add(BUDDY_PACKET_CODE));
    let data = c.lw(packet.wrapping_add(BUDDY_PACKET_DATA)) as u32;
    let kind_loaded = c.lw(packet.wrapping_add(BUDDY_PACKET_KIND));
    let mut code = if code_loaded == 0 {
        sx(BUDDY_CODE_NONE)
    } else {
        code_loaded
    };
    let mut kind = kind_loaded;
    if kind_loaded == u64::MAX {
        kind = sx(BUDDY_KIND_EVENT);
        if code == u64::MAX {
            code = sx(BUDDY_EVENT_CONN);
        } else if code == sx(BUDDY_CODE_DISCONNECTED) {
            code = sx(BUDDY_CODE_DISC);
        } else {
            code = sx(BUDDY_CODE_NONE);
        }
    }
    let kind_w = kind as u32;
    let code_w = code as u32;
    let a3 = ((kind_w as i32) >> 24) as u32;
    let t0 = ((kind_w as i32) >> 16) as u32;
    let t1 = ((kind_w as i32) >> 8) as u32;
    let t3 = ((code_w as i32) >> 24) as u32;
    // The ninth..eleventh varargs are stack words at the callee's `sp`: lent for the call.
    lend(c, 0x20, |c, local| {
        c.sw(local, (((code_w as i32) >> 16) as u32) as u64);
        c.sw(
            local.wrapping_add(8),
            (((code_w as i32) >> 8) as u32) as u64,
        );
        c.sw(local.wrapping_add(0x10), code_w as u64);
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(
            c,
            BUDDY_API_DEBUG_PRINTF,
            [
                self_,
                BUDDY_FMT_PACKET_HEADER,
                prefix,
                a3,
                t0,
                t1,
                kind_w,
                t3,
            ],
        )
    })?;

    let first = c.lb(data) as i64;
    let mut count: u32 = 0;
    let mut binary: u32 = 0;
    if first != 0 && first < 127 {
        let mut at = data;
        let mut byte = first;
        loop {
            let mut next_at = false;
            if byte < 32 {
                let b = c.lbu(at) as u32;
                if b.wrapping_sub(9) < 2 {
                    at = at.wrapping_add(1);
                    next_at = true;
                } else if byte != 13 {
                    binary = 1;
                    break;
                }
            }
            if !next_at {
                at = at.wrapping_add(1);
            }
            let next = c.lb(at) as i64;
            count = count.wrapping_add(1);
            if next == 0 {
                break;
            }
            if next < 127 {
                byte = next;
                if event_due(c) {
                    deliver_event_here(c, BUDDY_DEBUG_PACKET_SCAN_HEAD);
                }
                continue;
            }
            break;
        }
    }
    if count == 0 {
        call_buddy_api_debug_printf(c, self_, BUDDY_FMT_NULL_DATA)?;
    } else if binary != 0 {
        call_buddy_api_debug_printf(c, self_, BUDDY_FMT_BINARY_DATA)?;
    } else if ((count as i32) as i64) < 513 {
        call_buddy_api_debug_printf(c, self_, BUDDY_FMT_LINE)?;
    } else {
        call_buddy_api_debug_printf(c, self_, BUDDY_FMT_LONG_DATA)?;
    }
    Ok(())
}

// --- BuddyApi_SendPacket. ----------------------------------------------------------------------

/// `void BuddyApi_SendPacket(BuddyApi* self, u32 kind, const char* data)` (0x3f00d8): send the
/// data packet on the Aries connection (`ProtoAriesSend(aries, kind, 0, data, -1)`) and, when
/// the debug hook is set, print a packet record through `DebugPacket`.
pub fn buddy_api_send_packet(c: &mut Cpu, self_: u32, kind: u32, data: u32) -> R<()> {
    let aries = rd32(c, self_.wrapping_add(BUDDY_ARIES));
    gcall_full(
        c,
        PROTO_ARIES_SEND,
        [sx(aries), sx(kind), 0, sx(data), u64::MAX, 0, 0, 0],
    )?;
    let debug_fn = rd32(c, self_.wrapping_add(BUDDY_DEBUG_FN));
    if debug_fn != 0 {
        // `DebugPacket` reads the packet record through a pointer: lent for the call.
        lend(c, 0x10, |c, local| {
            c.sw(local.wrapping_add(BUDDY_PACKET_KIND), kind as u64);
            c.sw(local.wrapping_add(BUDDY_PACKET_DATA), data as u64);
            c.sw(local.wrapping_add(BUDDY_PACKET_CODE), 0);
            c.sw(local.wrapping_add(BUDDY_PACKET_TYPE), 0);
            call_buddy_api_debug_packet(c, self_, BUDDY_FMT_SEND, local)
        })?;
    }
    Ok(())
}

// --- BuddyApi_StripUserName. -------------------------------------------------------------------

/// `void BuddyApi_StripUserName(char* name)` (0x3f0150): cut `name` at its first `@` and then
/// at its first `/` in place; the second `strchr` result stays in `v0`.
pub fn buddy_api_strip_user_name(c: &mut Cpu, name: u32) -> R<()> {
    let at = ssx3_game_sys::ealib::call_adapt_strchr(c, name, b'@' as u32)?;
    if at != 0 {
        c.sb(at, 0);
    }
    let slash = ssx3_game_sys::ealib::call_adapt_strchr(c, name, b'/' as u32)?;
    if slash != 0 {
        c.sb(slash, 0);
    }
    Ok(())
}

// --- BuddyApi_SetState. ------------------------------------------------------------------------

/// `void BuddyApi_SetState(BuddyApi* self, int state)` (0x3f0610): store the state and, when a
/// state callback is set, call it with a `{"conn", state, 0, 0}` event record on the stack
/// (`cb(self, &event, self->stateArg)`). On the no-callback path the old body leaves
/// `0x636f0000` in `v0`.
pub fn buddy_api_set_state(c: &mut Cpu, self_: u32, state: u32) -> R<()> {
    wr32(c, self_.wrapping_add(BUDDY_STATE), state);
    let callback = rd32(c, self_.wrapping_add(BUDDY_STATE_FN));
    if callback == 0 {
        c.g[V0][0] = 0x636f_0000;
        return Ok(());
    }
    // The callback reads the event record through a pointer: lent for the call.
    lend(c, 0x10, |c, local| {
        c.sw(local.wrapping_add(BUDDY_PACKET_KIND), state as u64);
        c.sw(local.wrapping_add(BUDDY_PACKET_CODE), 0);
        c.sw(
            local.wrapping_add(BUDDY_PACKET_TYPE),
            BUDDY_EVENT_CONN as u64,
        );
        c.sw(local.wrapping_add(BUDDY_PACKET_DATA), 0);
        let state_arg = rd32(c, self_.wrapping_add(BUDDY_STATE_ARG));
        gcall(c, callback, [self_, local, state_arg])
    })?;
    Ok(())
}

// --- BuddyApi_SetPendingOp. --------------------------------------------------------------------

/// `void BuddyApi_SetPendingOp(BuddyApi* self, int op, void* callback, void* context,
/// int timeout)` (0x3f0658): fill op `op`'s slot with its code word, the incremented op counter
/// as id, the deadline (tick + 1000 x timeout when `timeout` is positive as a 64-bit value, else
/// 0), the callback and its context. Leaves the new id in `v0`.
pub fn buddy_api_set_pending_op(
    c: &mut Cpu,
    self_: u32,
    op: u32,
    callback: u32,
    context: u32,
    timeout: u64,
) -> R<()> {
    let deadline: u32 = if (timeout as i64) <= 0 {
        0
    } else {
        let _aries = rd32(c, self_.wrapping_add(BUDDY_ARIES));
        let tick = crate::buddyapi_5::call_proto_aries_tick(c)?;
        tick.wrapping_add((timeout as u32).wrapping_mul(BUDDY_MS_PER_SECOND))
    };
    let slot_base = self_.wrapping_add(op.wrapping_mul(BUDDY_OP_SIZE));
    let tag = rd32(c, BUDDY_OP_CODES.wrapping_add(op.wrapping_shl(2)));
    let slot = slot_base.wrapping_add(BUDDY_OPS);
    wr32(c, slot, tag);
    let id = sx(rd32(c, self_.wrapping_add(BUDDY_OP_COUNTER)).wrapping_add(1));
    wr32(c, self_.wrapping_add(BUDDY_OP_COUNTER), id as u32);
    wr32(c, slot.wrapping_add(BUDDY_OP_ID), id as u32);
    wr32(c, slot.wrapping_add(BUDDY_OP_ARG), context);
    wr32(c, slot.wrapping_add(BUDDY_OP_FN), callback);
    wr32(c, slot.wrapping_add(BUDDY_OP_DEADLINE), deadline);
    c.g[V0][0] = id;
    Ok(())
}

// --- BuddyApi_Create. --------------------------------------------------------------------------

/// `BuddyApi* BuddyApi_Create(const char* product, const char* version)` (0x3f0710): allocate
/// and clear the `0x50c`-byte object, copy the two strings, create the Aries connection
/// (`0x8000`-byte buffer), store it and start the op counter at 100; 0 when allocation fails.
pub fn buddy_api_create(c: &mut Cpu, product: u32, version: u32) -> R<u32> {
    let obj = crate::lobbyutil_6::call_lobby_mem_alloc(c, BUDDY_SIZE)?;
    if obj == 0 {
        return Ok(0);
    }
    ssx3_game_libc::mem::call_memset(c, obj, 0, BUDDY_SIZE)?;
    crate::tags::call_tag_field_strnzcpy(
        c,
        obj.wrapping_add(BUDDY_PRODUCT_NAME),
        BUDDY_STRING_SIZE,
        product,
    )?;
    crate::tags::call_tag_field_strnzcpy(
        c,
        obj.wrapping_add(BUDDY_VERSION),
        BUDDY_STRING_SIZE,
        version,
    )?;
    let aries = crate::buddyapi_5::call_proto_aries_create(c, BUDDY_ARIES_BUFFER)?;
    wr32(c, obj.wrapping_add(BUDDY_ARIES), aries);
    wr32(c, obj.wrapping_add(BUDDY_OP_COUNTER), BUDDY_FIRST_OP);
    Ok(obj)
}

// --- BuddyApi_Destroy. -------------------------------------------------------------------------

/// `void BuddyApi_Destroy(BuddyApi* self)` (0x3f07a0): release a pending lookup through its
/// release callback, clear the lookup field, disconnect, flush the roster, destroy the Aries
/// connection and free the object.
pub fn buddy_api_destroy(c: &mut Cpu, self_: u32) -> R<()> {
    let lookup = rd32(c, self_.wrapping_add(BUDDY_LOOKUP));
    if lookup != 0 {
        let release = rd32(c, lookup.wrapping_add(BUDDY_LOOKUP_RELEASE));
        gcall(c, release, [lookup])?;
        wr32(c, self_, 0);
    }
    crate::buddyapi_2::call_buddy_api_disconnect(c, self_)?;
    crate::buddyapi_2::call_buddy_api_flush_roster(c, self_)?;
    let aries = rd32(c, self_.wrapping_add(BUDDY_ARIES));
    crate::buddyapi_5::call_proto_aries_destroy(c, aries)?;
    crate::lobbyutil_6::call_lobby_mem_free(c, self_)?;
    Ok(())
}

// --- BuddyApi_Config. --------------------------------------------------------------------------

/// `int BuddyApi_Config(BuddyApi* self, const char* pres, u32 product, const char* codes,
/// int arg)` (0x3f0818): copy `pres`, store the product and `arg`, keep up to four two-letter
/// lowercase codes from `codes` (as halfwords, first letter in the high byte), store their
/// count and return 0.
pub fn buddy_api_config(
    c: &mut Cpu,
    self_: u32,
    pres: u32,
    product: u32,
    codes: u32,
    accept_dotted: u32,
) -> R<u32> {
    crate::tags::call_tag_field_strnzcpy(
        c,
        self_.wrapping_add(BUDDY_PRES),
        BUDDY_STRING_SIZE,
        pres,
    )?;
    wr32(c, self_.wrapping_add(BUDDY_PRODUCT), product);
    let mut src = codes;
    let mut dst = self_.wrapping_add(BUDDY_CODES);
    let mut count: u32 = 0;
    loop {
        if (c.lb(src) as i64) < 97 {
            break;
        }
        if (c.lb(src.wrapping_add(1)) as i64) < 97 {
            break;
        }
        c.sh(dst, 0);
        count = count.wrapping_add(1);
        let more = (sx(count) as i64) < 4;
        let b0 = c.lbu(src) as u32;
        let v1 = sx(((b0 << 24) as i32 >> 16) as u32);
        c.sh(dst, v1);
        let b1 = c.lbu(src.wrapping_add(1)) as u32;
        src = src.wrapping_add(2);
        let v0 = sx(((b1 << 24) as i32 >> 24) as u32);
        c.sh(dst, v1 | v0);
        dst = dst.wrapping_add(2);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BUDDY_CONFIG_CODE_HEAD);
        }
    }
    wr32(c, self_.wrapping_add(BUDDY_ACCEPT_DOTTED), accept_dotted);
    wr32(c, self_.wrapping_add(BUDDY_CODE_COUNT), count);
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_api_lookup_product(c: &mut Cpu) {
    adapt(c, e_buddy_api_lookup_product)
}

fn e_buddy_api_lookup_product(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_api_lookup_product(
        c,
        a.d(1),
        a.w(2),
        a.d(3),
        a.d(4),
        a.d(5),
    )?))
}

fn a_buddy_api_debug_packet(c: &mut Cpu) {
    adapt(c, e_buddy_api_debug_packet)
}

fn e_buddy_api_debug_packet(c: &mut Cpu, a: &Args) -> Done {
    buddy_api_debug_packet(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_buddy_api_send_packet(c: &mut Cpu) {
    adapt(c, e_buddy_api_send_packet)
}

fn e_buddy_api_send_packet(c: &mut Cpu, a: &Args) -> Done {
    buddy_api_send_packet(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_buddy_api_strip_user_name(c: &mut Cpu) {
    adapt(c, e_buddy_api_strip_user_name)
}

fn e_buddy_api_strip_user_name(c: &mut Cpu, a: &Args) -> Done {
    buddy_api_strip_user_name(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_buddy_api_set_state(c: &mut Cpu) {
    adapt(c, e_buddy_api_set_state)
}

fn e_buddy_api_set_state(c: &mut Cpu, a: &Args) -> Done {
    buddy_api_set_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_buddy_api_set_pending_op(c: &mut Cpu) {
    adapt(c, e_buddy_api_set_pending_op)
}

fn e_buddy_api_set_pending_op(c: &mut Cpu, a: &Args) -> Done {
    buddy_api_set_pending_op(c, a.w(0), a.w(1), a.w(2), a.w(3), a.d(4))?;
    Ok(Out::VOID)
}

fn a_buddy_api_create(c: &mut Cpu) {
    adapt(c, e_buddy_api_create)
}

fn e_buddy_api_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_api_create(c, a.w(0), a.w(1))?))
}

fn a_buddy_api_destroy(c: &mut Cpu) {
    adapt(c, e_buddy_api_destroy)
}

fn e_buddy_api_destroy(c: &mut Cpu, a: &Args) -> Done {
    buddy_api_destroy(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_buddy_api_config(c: &mut Cpu) {
    adapt(c, e_buddy_api_config)
}

fn e_buddy_api_config(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_api_config(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_buddy_api_debug_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = std::array::from_fn(|i| arg64(c, 2 + i));
    let stack = c.g[SP][0] as u32;
    let r = buddy_api_debug_printf(c, arg(c, 0), arg(c, 1), regs, stack);
    done_u64(c, ra, r);
}

fn a_buddy_api_dispatch_message(c: &mut Cpu) {
    adapt(c, e_buddy_api_dispatch_message)
}

fn e_buddy_api_dispatch_message(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_api_dispatch_message(c, a.d(0), a.d(1))?))
}

fn a_buddy_api_parse_presence(c: &mut Cpu) {
    adapt(c, e_buddy_api_parse_presence)
}

fn e_buddy_api_parse_presence(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_api_parse_presence(
        c,
        a.d(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_buddy_api_send_presence(c: &mut Cpu) {
    adapt(c, e_buddy_api_send_presence)
}

fn e_buddy_api_send_presence(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_api_send_presence(c, a.d(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// BuddyApi_DebugPacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_debug_packet(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003eff40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_debug_packet)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = buddy_api_debug_packet(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyApi_SetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_set_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f0610;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_set_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_api_set_state(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyApi_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_create(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f0710;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_create)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_api_create(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyApi_Destroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_destroy(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f07a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_destroy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = buddy_api_destroy(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyApi_SendPacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_send_packet(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f00d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_send_packet)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = buddy_api_send_packet(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyApi_DebugPrintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_debug_printf(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003efed0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_debug_printf)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let regs = std::array::from_fn(|i| arg64(c, 2 + i));
        let stack = c.g[SP][0] as u32;
        let r = buddy_api_debug_printf(c, x0, x1, regs, stack);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_fed0,
        a_buddy_api_debug_printf,
        "BuddyApi_DebugPrintf",
    ),
    (
        0x003f_0198,
        a_buddy_api_dispatch_message,
        "BuddyApi_DispatchMessage",
    ),
    (
        0x003f_02d0,
        a_buddy_api_parse_presence,
        "BuddyApi_ParsePresence",
    ),
    (
        0x003f_0568,
        a_buddy_api_send_presence,
        "BuddyApi_SendPresence",
    ),
    (
        0x003e_fe20,
        a_buddy_api_lookup_product,
        "BuddyApi_LookupProduct",
    ),
    (
        0x003e_ff40,
        a_buddy_api_debug_packet,
        "BuddyApi_DebugPacket",
    ),
    (0x003f_00d8, a_buddy_api_send_packet, "BuddyApi_SendPacket"),
    (
        0x003f_0150,
        a_buddy_api_strip_user_name,
        "BuddyApi_StripUserName",
    ),
    (0x003f_0610, a_buddy_api_set_state, "BuddyApi_SetState"),
    (
        0x003f_0658,
        a_buddy_api_set_pending_op,
        "BuddyApi_SetPendingOp",
    ),
    (0x003f_0710, a_buddy_api_create, "BuddyApi_Create"),
    (0x003f_07a0, a_buddy_api_destroy, "BuddyApi_Destroy"),
    (0x003f_0818, a_buddy_api_config, "BuddyApi_Config"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2700;
    const MAGIC: u32 = 0x5e21_0001;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;

    const CFG_ALLOC: u32 = 0x0;
    const CFG_ARIES: u32 = 0x4;
    const CFG_TICK: u32 = 0x8;

    const J_PRINTF: u32 = JOURNAL;
    const J_SEND_PACKET: u32 = JOURNAL + 0x80;
    const J_SETSTATE: u32 = JOURNAL + 0xa0;
    const J_SEND_T0: u32 = JOURNAL + 0xc0;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_tag_strnzcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_debug_printf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.g[A1][0] as u32 == BUDDY_FMT_PACKET_HEADER {
            for i in 0..4usize {
                c.bus.write64(J_PRINTF + 8 * i as u32, c.g[T0 + i][0]);
            }
            let sp = c.g[SP][0] as u32;
            for (i, off) in [0u32, 8, 0x10].into_iter().enumerate() {
                let w = c.bus.read32(sp.wrapping_add(off));
                c.bus.write32(J_PRINTF + 0x40 + 4 * i as u32, w);
            }
        }
        answer(c, 0);
    }

    fn fake_debug_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a1 = c.g[A1][0] as u32;
        if a1 == c.g[SP][0] as u32 {
            for i in 0..4u32 {
                let w = c.bus.read32(a1.wrapping_add(4 * i));
                c.bus.write32(J_SETSTATE + 4 * i, w);
            }
        } else if a1 == BUDDY_FMT_SEND {
            let a2 = c.g[A2][0] as u32;
            for i in 0..4u32 {
                let w = c.bus.read32(a2.wrapping_add(4 * i));
                c.bus.write32(J_SEND_PACKET + 4 * i, w);
            }
        }
        answer(c, 0);
    }

    fn fake_proto_aries_send(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(J_SEND_T0, c.g[T0][0]);
        answer(c, 0);
    }

    fn fake_proto_aries_tick(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG + CFG_TICK);
        answer(c, v);
    }

    fn fake_proto_aries_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG + CFG_ARIES);
        answer(c, v);
    }

    fn fake_proto_aries_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_disconnect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_flush_roster(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_lobby_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG + CFG_ALLOC);
        answer(c, v);
    }

    fn fake_lobby_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let dst = c.g[A0][0] as u32;
        let val = (c.g[A1][0] as u32) as u8;
        let n = (c.g[A2][0] as u32).min(0x2000);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        answer(c, dst);
    }

    fn fake_strchr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let s = c.g[A0][0] as u32;
        let ch = c.g[A1][0] as u8;
        let mut out = 0u32;
        let mut i = 0u32;
        loop {
            if i > 0x200 {
                break;
            }
            let b = c.bus.read8(s.wrapping_add(i));
            if b == ch {
                out = s.wrapping_add(i);
                break;
            }
            if b == 0 {
                break;
            }
            i += 1;
        }
        answer(c, out);
    }

    fn arm(c: &mut Cpu) {
        hook(0x003e_bb60, fake_tag_strnzcpy);
        hook(0x003e_fed0, fake_debug_printf);
        hook(0x003e_ff40, fake_debug_packet);
        hook(0x003f_5910, fake_proto_aries_send);
        hook(0x003f_5d88, fake_proto_aries_tick);
        hook(0x003f_5478, fake_proto_aries_create);
        hook(0x003f_55b8, fake_proto_aries_destroy);
        hook(0x003f_0b50, fake_disconnect);
        hook(0x003f_0be0, fake_flush_roster);
        hook(0x0025_91e8, fake_lobby_alloc);
        hook(0x0025_9210, fake_lobby_free);
        hook(0x0041_6210, fake_memset);
        hook(0x0041_6404, fake_strchr);
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            for i in 0..0x80u32 {
                c.bus.write32(CFG + 4 * i, 0);
            }
            for i in 0..0x100u32 {
                c.bus.write32(JOURNAL + 4 * i, 0);
            }
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    macro_rules! result_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- BuddyApi_LookupProduct. ---------------------------------------------------------------
    // Branches reached: empty table (id 0 first); non-matching product entries; matching product
    // with count 0, -1 and negative high word (skip); matching code in the first/second/third
    // entry and at the first/second/third code slot; inner code scan exhausting its count and
    // advancing to the next entry; noncanonical high words in product/name/size. Event back
    // edges are not made due by the fixtures.

    result_pair!(new_lookup_product, a_buddy_api_lookup_product);

    #[test]
    fn buddy_api_lookup_product_boundary() {
        const TEST_PRODUCT: u32 = 0x5353_5833;
        const OTHER_PRODUCT: u32 = 0x4e42_4133;
        const CODES: [u16; 3] = [0x656e, 0x6672, 0xfffe];
        const NAME_BUF: u32 = DATA + 0x11000;
        const CODE_BUF: u32 = DATA + 0x11200;
        run(new_lookup_product, 0x003e_fe20, 160, &|c, r, seed| {
            for i in 0..32u32 {
                put32(c, BUDDY_PRODUCT_TABLE + 4 * i, 0);
            }
            fill(c, r, NAME_BUF, 0x10);
            let mut wanted = [CODES[0], CODES[1], CODES[2]];
            let variant = seed % 16;
            let product: u64 = if variant == 13 {
                0x0000_0001_0000_0000u64 | TEST_PRODUCT as u64
            } else {
                TEST_PRODUCT as u64
            };
            let mut count: u64 = match variant {
                2 => 0,
                3 | 12 => u64::MAX,
                4 | 5 => 1,
                6 | 7 | 8 | 9 | 13 | 14 => 2,
                10 => 3,
                _ => 1,
            };
            if variant == 12 {
                count = 0xffff_ffff_0000_0001;
            }
            let size: u64 = if variant == 14 {
                0x0000_0001_0000_0014u64
            } else {
                [0x14u64, 1, 8, 2][(seed / 9 % 4) as usize]
            };
            let name: u64 = if variant == 14 {
                0x0000_0002_0000_0000u64 | NAME_BUF as u64
            } else {
                NAME_BUF as u64
            };
            // (entries: (is_ours, code)) pairs for this variant.
            let rows: &[(bool, u16)] = match variant {
                0 | 11 | 15 => &[],
                1 => &[(false, CODES[0])],
                2 | 3 | 12 | 13 => &[(true, CODES[0])],
                4 | 14 => &[(true, CODES[0])],
                5 => &[(true, CODES[1])],
                6 => &[(true, CODES[0])],
                7 => &[(true, CODES[2])],
                8 => &[(false, CODES[0]), (true, CODES[0])],
                9 => &[(true, CODES[2]), (true, CODES[0])],
                10 => &[(true, CODES[2]), (true, CODES[2]), (true, CODES[0])],
                _ => &[],
            };
            for (i, &(ours, code)) in rows.iter().enumerate() {
                let e = BUDDY_PRODUCT_TABLE + PRODUCT_ENTRY_SIZE * i as u32;
                let id = if ours { TEST_PRODUCT } else { OTHER_PRODUCT };
                put32(c, e, id);
                c.bus.write16(e + PRODUCT_ENTRY_CODE, code);
                c.bus
                    .write16(e + PRODUCT_ENTRY_CODE + 2, r.next_u32() as u16);
                let name_at = DATA + 0x11400 + 0x40 * i as u32;
                put_cstr(c, name_at, b"name");
                put32(c, e + PRODUCT_ENTRY_NAME, name_at);
            }
            if variant == 6 {
                wanted = [CODES[1], CODES[0], CODES[2]];
            } else if variant == 9 {
                wanted = [CODES[1], CODES[0], CODES[0]];
            } else if variant == 10 {
                wanted = [CODES[1], CODES[1], CODES[0]];
            }
            for j in 0..3u32 {
                c.bus.write16(CODE_BUF + 2 * j, wanted[j as usize]);
            }
            c.g[A0][0] = sx(DATA + 0x11800);
            c.g[A1][0] = product;
            c.g[A2][0] = sx(CODE_BUF);
            c.g[A3][0] = count;
            c.g[T0][0] = name;
            c.g[T1][0] = size;
        });
    }

    // --- BuddyApi_DebugPacket. -----------------------------------------------------------------
    // Branches reached: event kind (-1) with code -1 (conn), disconnected (disc) and other;
    // ordinary kind with zero code (default ----) and other code; empty/DEL-first data; printable
    // text with tab/LF/CR; control after text (binary); control first and high-bit first (null);
    // high-bit mid-text (binary); 512/513-character text (line/long); DEL mid-text (stops scan);
    // vertical tab (binary). Event back edges are not made due.

    result_pair!(new_debug_packet, a_buddy_api_debug_packet);

    #[test]
    fn buddy_api_debug_packet_boundary() {
        const PREFIX: u32 = DATA + 0x11000;
        const PACKET: u32 = DATA + 0x11100;
        const TEXT: u32 = DATA + 0x11200;
        const SELF: u32 = DATA + 0x11800;
        run(new_debug_packet, 0x003e_ff40, 240, &|c, r, seed| {
            fill(c, r, TEXT, 0x120);
            let variant = seed % 13;
            let data: Vec<u8> = match variant {
                0 => b"".to_vec(),
                1 => b"\x7fabc".to_vec(),
                2 => b"hello world".to_vec(),
                3 => b"a\tb\nc".to_vec(),
                4 => b"a\rb".to_vec(),
                5 => b"ab\x01cd".to_vec(),
                6 => b"\x01ab".to_vec(),
                7 => b"\x80zz".to_vec(),
                8 => vec![b'x'; 512],
                9 => vec![b'y'; 513],
                10 => b"abc\x7fdef".to_vec(),
                11 => b"a\x0bb".to_vec(),
                _ => b"x\x80y".to_vec(),
            };
            for (i, b) in data.iter().enumerate() {
                c.bus.write8(TEXT + i as u32, *b);
            }
            c.bus.write8(TEXT + data.len() as u32, 0);
            put_cstr(c, PREFIX, b"recv: ");
            let kind = [u32::MAX, 0x5053_4554, 0x8a8b_8c8d][(seed / 13 % 3) as usize];
            let code =
                [0u32, u32::MAX, BUDDY_CODE_DISCONNECTED, 0x6162_6364][(seed / 39 % 4) as usize];
            put32(c, PACKET + BUDDY_PACKET_TYPE, r.next_u32());
            put32(c, PACKET + BUDDY_PACKET_KIND, kind);
            put32(c, PACKET + BUDDY_PACKET_CODE, code);
            put32(c, PACKET + BUDDY_PACKET_DATA, TEXT);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(PREFIX);
            c.g[A2][0] = sx(PACKET);
        });
    }

    // --- BuddyApi_SendPacket. ------------------------------------------------------------------
    // Branches reached: debug hook absent and present; kind PSET/other/-1; empty, text and long
    // data (the data pointer is forwarded); ProtoAriesSend's T0 = -1 lane and DebugPacket's
    // stack record are journaled.

    result_pair!(new_send_packet, a_buddy_api_send_packet);

    #[test]
    fn buddy_api_send_packet_boundary() {
        const SELF: u32 = DATA + 0x13000;
        const ARIES: u32 = DATA + 0x13600;
        const SEND_DATA: u32 = DATA + 0x13800;
        run(new_send_packet, 0x003f_00d8, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            put32(c, SELF + BUDDY_ARIES, ARIES);
            let debug_fn = if seed % 2 == 0 {
                0
            } else {
                BUDDY_API_DEBUG_PACKET
            };
            put32(c, SELF + BUDDY_DEBUG_FN, debug_fn);
            fill(c, r, SEND_DATA, 0x180);
            let text: Vec<u8> = match seed / 2 % 3 {
                0 => Vec::new(),
                1 => b"SHOW=CHAT\nSTAT=1\n".to_vec(),
                _ => vec![b'z'; 600],
            };
            put_cstr(c, SEND_DATA, &text);
            let kind = [0x5053_4554u32, 0x4449_5343, u32::MAX][(seed / 6 % 3) as usize];
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(kind);
            c.g[A2][0] = sx(SEND_DATA);
        });
    }

    // --- BuddyApi_StripUserName. ---------------------------------------------------------------
    // Branches reached: no separator; '@' only; '/' only; '@' before '/'; '/' before '@'; empty;
    // only '@'; only '/'; both separators with nothing after. The second strchr result is
    // compared in RESULT.

    result_pair!(new_strip_user_name, a_buddy_api_strip_user_name);

    #[test]
    fn buddy_api_strip_user_name_boundary() {
        const NAME: u32 = DATA + 0x14000;
        run(new_strip_user_name, 0x003f_0150, 72, &|c, r, seed| {
            fill(c, r, NAME, 0x40);
            let text: &[u8] = match seed % 9 {
                0 => b"rider",
                1 => b"rider@ea.com",
                2 => b"rider/ps2",
                3 => b"rider@ea.com/ps2",
                4 => b"rider/ps2@ea",
                5 => b"",
                6 => b"@",
                7 => b"/",
                _ => b"@x/",
            };
            put_cstr(c, NAME, text);
            c.g[A0][0] = sx(NAME);
        });
    }

    // --- BuddyApi_SetState. --------------------------------------------------------------------
    // Branches reached: no callback (v0 left as 0x636f0000) and callback present (the event record
    // {"conn", state, 0, 0} is journaled through the callback, state 0/1/5/6/-1, context 0 and
    // nonzero).

    result_pair!(new_set_state, a_buddy_api_set_state);

    #[test]
    fn buddy_api_set_state_boundary() {
        const SELF: u32 = DATA + 0x15000;
        run(new_set_state, 0x003f_0610, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            let callback = if seed % 3 == 0 {
                0
            } else {
                BUDDY_API_DEBUG_PACKET
            };
            let state_arg = [0u32, 1, 0xdead_beef, 0xffff_ffff][(seed / 7 % 4) as usize];
            put32(c, SELF + BUDDY_STATE_FN, callback);
            put32(c, SELF + BUDDY_STATE_ARG, state_arg);
            let state = [0u32, 1, 5, 6, 0xffff_ffff][(seed / 3 % 5) as usize];
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(state);
        });
    }

    // --- BuddyApi_SetPendingOp. ----------------------------------------------------------------
    // Branches reached: timeout 0/-1 (no tick call, zero deadline); positive timeout 1/7 (tick
    // plus 1000 x timeout); positive high-word-only and negative high-word patterns of the full
    // 64-bit timeout; ops 0..2; counter wrap; tick addition wrap; all five store positions.

    result_pair!(new_set_pending_op, a_buddy_api_set_pending_op);

    #[test]
    fn buddy_api_set_pending_op_boundary() {
        const SELF: u32 = DATA + 0x16000;
        const ARIES: u32 = DATA + 0x16800;
        run(new_set_pending_op, 0x003f_0658, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            put32(c, BUDDY_OP_CODES, 0x6164_6475);
            put32(c, BUDDY_OP_CODES + 4, 0x6465_6c75);
            put32(c, BUDDY_OP_CODES + 8, 0x7365_6e64);
            put32(c, SELF + BUDDY_ARIES, ARIES);
            let counter = if seed % 11 == 0 {
                0xffff_ffff
            } else {
                r.next_u32()
            };
            put32(c, SELF + BUDDY_OP_COUNTER, counter);
            let tick = if seed % 7 == 0 {
                0xffff_fff0
            } else {
                r.next_u32()
            };
            put32(c, CFG + CFG_TICK, tick);
            let timeout: u64 = match (seed / 3) % 6 {
                0 => 0,
                1 => u64::MAX,
                2 => 1,
                3 => 7,
                4 => 0x0000_0002_0000_0000,
                _ => 0xffff_ffff_0000_0001,
            };
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(seed % 3);
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            c.g[T0][0] = timeout;
        });
    }

    // --- BuddyApi_Create. ----------------------------------------------------------------------
    // Branches reached: allocation fails (returns 0, no further calls); allocation succeeds and
    // ProtoAriesCreate answers 0; allocation succeeds and it answers a connection; object cleared
    // by memset and the two stores.

    result_pair!(new_create, a_buddy_api_create);

    #[test]
    fn buddy_api_create_boundary() {
        const OBJECT: u32 = DATA + 0x17000;
        const ARIES: u32 = DATA + 0x17800;
        const PRODUCT: u32 = DATA + 0x17a00;
        const VERSION: u32 = DATA + 0x17b00;
        run(new_create, 0x003f_0710, 60, &|c, r, seed| {
            fill(c, r, OBJECT, 0x520 / 4);
            let outcome = seed % 3;
            put32(c, CFG + CFG_ALLOC, if outcome == 0 { 0 } else { OBJECT });
            put32(c, CFG + CFG_ARIES, if outcome == 2 { ARIES } else { 0 });
            fill(c, r, PRODUCT, 0x40 / 4);
            put_cstr(c, PRODUCT, b"SSX3");
            fill(c, r, VERSION, 0x40 / 4);
            put_cstr(c, VERSION, b"1.0");
            c.g[A0][0] = sx(PRODUCT);
            c.g[A1][0] = sx(VERSION);
        });
    }

    // --- BuddyApi_Destroy. ---------------------------------------------------------------------
    // Branches reached: no pending lookup; pending lookup released through its release callback
    // (field cleared) with both zero and nonzero Aries connection; all five/ four subsequent
    // calls.

    result_pair!(new_destroy, a_buddy_api_destroy);

    #[test]
    fn buddy_api_destroy_boundary() {
        const SELF: u32 = DATA + 0x18000;
        const LOOKUP: u32 = DATA + 0x18800;
        const ARIES: u32 = DATA + 0x18900;
        run(new_destroy, 0x003f_07a0, 60, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            fill(c, r, LOOKUP, 0x40 / 4);
            let has_lookup = seed % 2 == 1;
            put32(c, SELF + BUDDY_LOOKUP, if has_lookup { LOOKUP } else { 0 });
            put32(
                c,
                SELF + BUDDY_ARIES,
                if seed / 2 % 2 == 1 { ARIES } else { 0 },
            );
            put32(c, LOOKUP + BUDDY_LOOKUP_RELEASE, LOBBY_MEM_FREE);
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- BuddyApi_Config. ----------------------------------------------------------------------
    // Branches reached: empty codes; uppercase first/second letter; one-letter code (second byte
    // NUL); more than four codes (loop's own exit); one/two/three/four codes; bytes >= 0x80 as
    // first and second letter; empty and long presence strings.

    result_pair!(new_config, a_buddy_api_config);

    #[test]
    fn buddy_api_config_boundary() {
        const SELF: u32 = DATA + 0x19000;
        const PRES: u32 = DATA + 0x19800;
        const CODES: u32 = DATA + 0x19900;
        run(new_config, 0x003f_0818, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x520 / 4);
            let pres: &[u8] = if seed / 9 % 2 == 0 {
                b""
            } else {
                b"a presence string that is longer than the sixty-four bytes kept"
            };
            fill(c, r, PRES, 0x80 / 4);
            put_cstr(c, PRES, pres);
            let codes: &[u8] = match seed % 9 {
                0 => b"enfrdejp",
                1 => b"enja",
                2 => b"e",
                3 => b"",
                4 => b"EN",
                5 => b"en{|",
                6 => b"en\x80a",
                7 => b"e\x80",
                _ => b"abcdefghij",
            };
            fill(c, r, CODES, 0x20 / 4);
            put_cstr(c, CODES, codes);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(PRES);
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(CODES);
            c.g[T0][0] = sx(r.next_u32());
        });
    }
}

// The functions that keep a record or a text of their own.
#[cfg(test)]
mod record_tests {
    use super::*;
    use crate::buddy_fakes::*;
    use crate::difftest::Rng;

    const API: u32 = OBJECT;
    const ENTRY: u32 = OTHER;
    const PACKET: u32 = OTHER + 0x100;

    fn row(entry: u32, seeds: u32, fixture: Fixture, exits: Exits) -> Row {
        Row {
            entry,
            table: TYPED,
            seeds,
            fixture,
            exits,
        }
    }

    // --- DebugPrintf. ---

    const FORMAT: u32 = 0;
    const PRINTED: [usize; 4] = [0xffe, 0xfff, 0x1000, 0x1100];

    fn debug_printf(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        c.bus
            .write32(API + BUDDY_DEBUG_FN, if seed % 4 == 3 { 0 } else { HOOK });
        let word = text(c, 1, b"rider");
        let format = match seed {
            0..=3 => text(c, FORMAT, b"%s %d %x %c %u %i|%d %s %x\n"),
            4..=7 => text(c, FORMAT, b""),
            // The longest texts, from a format or from an argument.
            _ => {
                let long = letters(PRINTED[(seed / 4 % 4) as usize ^ 2]);
                text(c, 1, &long);
                text(c, FORMAT, b"%s")
            }
        };
        let mut words = [sx(API), pointer(r, format), sx(word), 0, 0, 0, 0, 0];
        for word in &mut words[3..] {
            *word = sx(r.next_u32());
        }
        args(c, &words);
        let sp = c.g[SP][0] as u32;
        for (at, value) in [(0, r.next_u32()), (8, word), (0x10, r.next_u32())] {
            c.bus.write64(sp + at, sx(value));
        }
    }

    const DEBUG_PRINTF: Row = Row {
        entry: 0x003e_fed0,
        table: TYPED,
        // Up to the last length that the original has room for.
        seeds: 16,
        fixture: debug_printf,
        exits: &[(&[HOOK], None), (&[], Some(0))],
    };

    #[test]
    fn buddy_api_debug_printf_boundary() {
        check(DEBUG_PRINTF);
    }

    /// Longer texts are cut where the original's buffer ends.
    #[test]
    fn buddy_api_debug_printf_cuts_long_text() {
        for seed in [16, 17, 20, 21] {
            let (outcome, _) = alone(DEBUG_PRINTF, seed);
            assert_eq!(outcome.calls[0].lent, [letters(0xfff)]);
        }
    }

    // --- DispatchMessage. ---

    const CHATS: &[&[u8]] = &[
        b"USER=rider@ea.com/ssx3\nTEXT=hi\n",
        b"TEXT=hi\nUSER=rider\nLAST=1\n",
        b"USER=rider@ea.com\n",
        b"TEXT=hi\n",
        b"USER=@/\n",
        b"USER=a/b@c/d/e\n",
        b"USER=a@b@c/d@e\n",
        b"USER=/x\n",
        b"USER=x@/y\n",
        b"",
        b"USER",
        b"USER=",
        b"user: Mixed@Case/R\r\nB=2\r\n",
        b"A=1\n\n\nUSER=x@y\n\n\nB=2",
        b"USER=\"q%40w@b%2fq\"/z\nB=2\n",
        b"XUSER=no@one\nUSER=y@z/w\nUSER=again@z\n",
        b"DOMN=old\nRSRC=old\nUSER=a@b/c\n",
        b"USER=a b@c d/e f\n",
    ];

    fn dispatch_message(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let count = CHATS.len() as u32;
        let record = if seed < count {
            CHATS[seed as usize].to_vec()
        } else if seed < count + 24 {
            // Up to and past the size of the original's record.
            let filler = 0x7c8 + 3 * (seed - count) as usize;
            [
                b"USER=rider@ea.com/ssx3\nTEXT=",
                &letters(filler)[..],
                b"\n",
            ]
            .concat()
        } else {
            // Names up to and past the size of the original's name.
            let name = letters(0xf0 + (seed - count - 24) as usize);
            [b"USER=", &name[..], b"@domain/place\nB=1\n"].concat()
        };
        let record = text(c, 0, &record);
        c.bus.write32(PACKET + BUDDY_PACKET_DATA, record);
        c.bus.write32(API + BUDDY_MESSAGE_FN, CALLBACK);
        let words = [pointer(r, API), pointer(r, PACKET)];
        args(c, &words);
    }

    #[test]
    fn buddy_api_dispatch_message_boundary() {
        check(row(
            0x003f_0198,
            CHATS.len() as u32 + 24 + 20,
            dispatch_message,
            &[(&[CALLBACK], None)],
        ));
    }

    // --- ParsePresence. ---

    const EN: u16 = u16::from_be_bytes(*b"en");
    const FR: u16 = u16::from_be_bytes(*b"fr");
    /// The console's languages. A low letter with its top bit set changes the lent code, and one
    /// that is 0 ends the name early.
    const CODES: &[&[u16]] = &[
        &[EN],
        &[FR, EN],
        &[],
        &[0x6400, EN],
        &[0x65e9, EN],
        &[0x0065, FR],
        &[0xe965, 0x7a7a],
        &[0x7a7a, 0x7979, EN],
    ];
    const STATUSES: &[&[u8]] = &[
        b"P=ssx3\nen=Riding\nfr=En piste\n",
        b"en=Riding hard\n",
        b"P=ab\nd=Dee\n",
        b"P=ssx3\ne\xe9=Low\n\xe9e=High\n",
        b"P=ssx3\n",
        b"",
        b"en",
        b"men=no\nEN: Yes %41%00%42\n",
        b"P=\"ssx3\"\nfr=\"quoted\ntext\"\n",
        b"\nen=after a blank\n",
        b"P=\nen=no product\n",
    ];

    /// `text` as a field's value.
    fn escaped(text: &[u8]) -> Vec<u8> {
        let escape = |&byte: &u8| format!("%{byte:02x}").into_bytes();
        text.iter().flat_map(escape).collect()
    }

    /// `BuddyApi_showNameTable` (0x4512c0): where the names of what a player shows are, from
    /// `DISC` to `PASS` (`lobby_data` writes the names).
    fn show_names(c: &mut Cpu) {
        const NAMES: [u32; 6] = [
            0x004a_4ac8,
            0x004a_4ac0,
            0x004a_4ab8,
            0x004a_4ab0,
            0x004a_4aa8,
            0x004a_4aa0,
        ];
        crate::difftest::put_words(c, 0x0045_12c0, &NAMES);
    }

    fn parse_presence(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        crate::tags::data::lobby_data(c);
        show_names(c);
        let shape = seed as usize;
        let mut record = Vec::new();
        // Each name of the table, an unknown one, or none.
        if let n @ 0..=6 = seed % 8 {
            let name = c.bus.read32(0x0045_12c0 + 4 * n.min(5));
            let name = guest_text(c, name);
            record.extend_from_slice(b"SHOW=");
            record.extend_from_slice(&name[..name.len() - usize::from(n == 6)]);
            record.push(b'\n');
        }
        // The first round has every pair of codes and status, without the variants below.
        let round = shape / CODES.len() / STATUSES.len();
        match round {
            0 => {}
            1 => record.extend_from_slice(b"PROD=\n"),
            n => {
                let product = letters([4, 0x4e, 0x4f, 0x50, 0x60][(n - 2) % 5]);
                record.extend_from_slice(&[b"PROD=", &product[..], b"\n"].concat());
            }
        }
        let status = match shape % 23 {
            _ if round == 0 => STATUSES[shape % STATUSES.len()].to_vec(),
            20 => [b"en=", &letters(0x60)[..]].concat(),
            21 => [b"P=ssx3\nzz=", &letters(0xf0)[..], b"\nen=cut"].concat(),
            _ => STATUSES[shape % STATUSES.len()].to_vec(),
        };
        if round == 0 || shape % 11 != 10 {
            record.extend_from_slice(&[b"STAT=", &escaped(&status)[..], b"\n"].concat());
        }
        let record = text(c, 0, &record);
        c.bus.write32(PACKET + BUDDY_PACKET_DATA, record);
        let codes = CODES[shape / STATUSES.len() % CODES.len()];
        c.bus.write32(API + BUDDY_CODE_COUNT, codes.len() as u32);
        for (at, &code) in (API + BUDDY_CODES..).step_by(2).zip(codes) {
            c.bus.write16(at, code);
        }
        if seed % 2 == 0 {
            // The language found last, with letters that sign-extend.
            let code = pick(r, &[0xffff_ffff_8180u64, 0x7a00, 0xff80_0065]);
            s.always(BUDDY_API_LOOKUP_PRODUCT, code);
        }
        if seed % 6 == 0 {
            // A lookup that drops the language makes the function look for the product alone.
            s.effect(BUDDY_API_LOOKUP_PRODUCT, |c, _| {
                c.bus.write8(ENTRY + ENTRY_LANGUAGE, 0)
            });
        }
        let words = [pointer(r, API), pointer(r, PACKET), pointer(r, ENTRY)];
        args(c, &words);
    }

    #[test]
    fn buddy_api_parse_presence_boundary() {
        check(row(
            0x003f_02d0,
            (CODES.len() * STATUSES.len() * 7) as u32,
            parse_presence,
            &[
                (&[BUDDY_API_LOOKUP_PRODUCT], Some(EN as u64)),
                (&[BUDDY_API_LOOKUP_PRODUCT], Some(b'e' as u64)),
                (&[BUDDY_API_LOOKUP_PRODUCT], Some(0x81u8 as i8 as u64)),
                (&[BUDDY_API_LOOKUP_PRODUCT, BUDDY_API_LOOKUP_PRODUCT], None),
            ],
        ));
    }

    // --- SendPresence. ---

    fn send_presence(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        put_text(c, API + BUDDY_PRESENCE, b"SHOW=CHAT\nATTR=x\n");
        match seed {
            8 => put_text(c, API + BUDDY_PRESENCE, b""),
            9 => put_text(c, API + BUDDY_PRESENCE, &letters(0x7f)),
            _ => {}
        }
        let status = if seed & 1 == 0 { 0 } else { 0xff };
        put_text(c, API + BUDDY_STATUS, &letters(status));
        let product = [0, 0xff][seed as usize / 2 % 2];
        put_text(c, API + BUDDY_PRESENCE_TEXT, &letters(product));
        if seed & 4 != 0 {
            c.bus.write32(API + BUDDY_PRODUCT, 0);
        }
        if seed >= 10 {
            // Around the length at which the last field no longer fits.
            c.bus.write32(API + BUDDY_PRODUCT, 0);
            put_text(c, API + BUDDY_STATUS, &letters(0xff));
            let product = letters(0xce + seed as usize - 10);
            put_text(c, API + BUDDY_PRESENCE_TEXT, &product);
        }
        // The product id makes an empty status one to send.
        s.effect(TAG_FIELD_SET_TOKEN, |c, _| {
            put_text(c, API + BUDDY_STATUS, b"P=ssx3 & more\n");
        });
        let words = [pointer(r, API)];
        args(c, &words);
    }

    #[test]
    fn buddy_api_send_presence_boundary() {
        check(row(
            0x003f_0568,
            10 + 0x1c,
            send_presence,
            &[
                (&[TAG_FIELD_SET_TOKEN, BUDDY_API_SEND_PACKET], None),
                (&[BUDDY_API_SEND_PACKET], None),
            ],
        ));
    }
}
