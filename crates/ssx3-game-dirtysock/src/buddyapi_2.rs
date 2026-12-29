//! `buddyapi_2` (dirtysock, `src/dirtysock/buddyapi.cpp`), native (cluster n21, list
//! `list-n21-dirtysock-buddyapi-2`): connecting, disconnecting and the roster.
//!
//! The `BuddyApiT` object stays in guest RAM at its address and layout because other areas are
//! still register-level; its fields are reached through the named offsets below. Calls to every
//! other function stay `gcall`/`call_ptr` by address so the call logs match the generated body's.
//!
//! `BuddyApi_FlushRoster` builds its 16-byte roster message (`{ 'rost', 0, 0, list }`) itself and
//! lends it (`scratch::lend`) to the single roster-callback call. The loop keeps
//! `back_edge_unwinds` at the old resume head `0x3f0c08`; a non-entry resume is handed to the
//! generated body through `jump_out`.
//!
//! Requests and the parts of the login are Rust values. Each is written to lent guest memory only
//! for the one call that reads it, at the address the old frame gave it (the old frame's size is
//! lent).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the lent records above), event delivery timing (native code charges
//! no cycles), the stale argument registers left for callees that do not read them, and the
//! leftover `v0` of the void functions other than the old final loaded/call values. Kernel
//! services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::buddyapi::{
    ENTRY_FLAGS, ENTRY_GROUP, KEY_PRODUCT, KEY_USER, ROSTER_ENTRY_SIZE, guest_text, send_record,
};
use crate::call::{Unwound, gcall};
use crate::events::back_edge_unwinds;
use crate::tags::{TagRecord, tag_field_strnzcpy, write_text};
use crate::tags_2::poll;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const BUDDY_API_SET_STATE: u32 = 0x003f_0610;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const LOBBY_LIST_CREATE: u32 = 0x003e_e1e8;
const LOBBY_LIST_ADD: u32 = 0x003e_e320;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const LOBBY_LIST_MARK_DIRTY: u32 = 0x003e_e600;
const LOBBY_HASH_CREATE: u32 = 0x003e_e778;
const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const BUDDY_API_DISCONNECT: u32 = 0x003f_0b50;
const BUDDY_API_SET_PENDING_OP: u32 = 0x003f_0658;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const SOCKET_LOOKUP: u32 = 0x003f_3a98;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `BuddyApiT`: the pending host lookup (`+0`, a lookup object whose release method is at
/// `+0xc`), the Aries connection (`+4`), the client state (`+8`), the state callback
/// (`+0x4c4`), and the roster hash (`+0x4a4`), list (`+0x4a8`), callback data (`+0x4b4`) and
/// callback (`+0x4b8`).
const BUDDY_LOOKUP: u32 = 0x0;
const LOOKUP_RELEASE: u32 = 0xc;
const BUDDY_ARIES: u32 = 0x4;
const BUDDY_STATE: u32 = 0x8;
const BUDDY_STATE_FN: u32 = 0x4c4;
const BUDDY_ROSTER_HASH: u32 = 0x4a4;
const BUDDY_ROSTER_LIST: u32 = 0x4a8;
const BUDDY_ROSTER_ARG: u32 = 0x4b4;
const BUDDY_ROSTER_FN: u32 = 0x4b8;

/// Also: the time at which connecting is given up (`+0xc`), the port, the tick, whether names may
/// hold a dot, the time and value of the last presence, the client's product, version and
/// presence texts, the login record, the state callback's data, this client's resource name, and
/// the ids of the last add and remove requests.
const BUDDY_CONNECT_DEADLINE: u32 = 0xc;
const BUDDY_PORT: u32 = 0x10;
const BUDDY_TICK: u32 = 0x14;
const BUDDY_ACCEPT_DOTTED: u32 = 0x18;
const BUDDY_PRESENCE_SHOW: u32 = 0x2c4;
const BUDDY_PRES: u32 = 0x2c8;
const BUDDY_PRODUCT_NAME: u32 = 0x314;
const BUDDY_VERSION: u32 = 0x354;
const BUDDY_LOGIN: u32 = 0x394;
const BUDDY_RESOURCE: u32 = 0x494;
const BUDDY_STATE_ARG: u32 = 0x4c0;
const BUDDY_ADD_ID: u32 = 0x4cc;
const BUDDY_REMOVE_ID: u32 = 0x4e0;

/// Field names and values of the buddy server's records.
const KEY_PASSWORD: u64 = 0x004a_4aa0; // "PASS"
const KEY_VERSION: u64 = 0x004a_4b20; // "VERS"
const KEY_PRESENCE: u64 = 0x004a_4b28; // "PRES"
const KEY_LOGIN_KEY: u64 = 0x004a_4b30; // "LKEY"
const KEY_RESOURCE: u64 = 0x004a_4b38; // "LRSC"
const KEY_LIST: u64 = 0x004a_4b40;
const LIST_BUDDIES: u64 = 0x004a_4b48; // "B"
const YES: u64 = 0x004a_4b50; // "Y"
const KEY_ID: u64 = 0x004a_4b58;
const LIST_IGNORED: u64 = 0x004a_4b60; // "I"
const KEY_GROUP: u64 = 0x004a_4b68;

/// Flags of a roster entry: the lists it is on, and whether the server has been told.
const ENTRY_BUDDY: u64 = 0x4;
const ENTRY_IGNORED: u64 = 0x200;
const ENTRY_PENDING: u64 = 0x1_0000;
const ENTRY_WATCHED: u64 = 0x80_0000;
const ENTRY_TEMPORARY: u64 = 0x10_0000;
const ENTRY_REQUEST_ID: u32 = 0xac;

/// The answers for a request that cannot be made.
const NO_ENTRY: u64 = -2i64 as u64;
const BAD_NAME: u64 = -3i64 as u64;

/// The loop of `TagFieldStrnzcpy`.
const COPY_TEXT_HEAD: u32 = 0x003e_bb70;
const COPY_UNALIGNED_HEAD: u32 = 0x003f_0f28;
const COPY_ALIGNED_HEAD: u32 = 0x003f_0f80;

/// The size of a request about one player, and of the login record.
const REQUEST_SIZE: u32 = 0x100;

/// Client states and packet/message kinds.
const BUDDY_STATE_LOOKUP: u32 = 1;
const BUDDY_STATE_LINK_UP: u32 = 5;
const BUDDY_STATE_LINK_DOWN: u32 = 6;
const BUDDY_KIND_DISC: u32 = 0x4449_5343;
const BUDDY_STR_EMPTY: u32 = 0x004a_4ae8;
const BUDDY_TYPE_ROST: u32 = 0x726f_7374;

/// The old pop-loop resume head of `BuddyApi_FlushRoster` and its address extent.
const FLUSH_ROSTER_ENTRY: u32 = 0x003f_0be0;
const FLUSH_ROSTER_REMOVE: u32 = 0x003f_0c08;
const FLUSH_ROSTER_END: u32 = 0x003f_0c8c;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- BuddyApi_Connect. -------------------------------------------------------------------------

/// `int BuddyApi_Connect(BuddyApiT* api, const char* server, int port, int timeout,
/// const char* login, const char* resource, StateProc proc, void* data)` (0x3f08e8): disconnect,
/// fill in the login record and look the server up. `login` is `name:password`, or
/// `name:$key`, or a key alone. Returns 0.
pub fn buddy_api_connect(
    c: &mut Cpu,
    this: u64,
    server: u64,
    port: u64,
    timeout: u64,
    [login, resource, callback, callback_arg]: [u64; 4],
) -> R<u64> {
    /// The old frame and the secret's place in it: the lent texts keep their addresses.
    const FRAME: u32 = 0x2a0;
    const LENT_LOGIN: u32 = 0x100;
    const MAX_TEXT: usize = 0xff;
    const RESOURCE_SIZE: u32 = 0x10;
    const MS_PER_SECOND: u32 = 1000;
    let api = this as u32;
    let own = |at: u32| sx(api.wrapping_add(at));
    let set = |c: &mut Cpu, key, value| {
        let record = own(BUDDY_LOGIN);
        call_wide(
            c,
            TAG_FIELD_SET_STRING,
            [record, REQUEST_SIZE.into(), key, value],
        )
    };
    call_wide(c, BUDDY_API_DISCONNECT, [this])?;
    c.sw(api.wrapping_add(BUDDY_STATE_ARG), callback_arg);
    c.sw(api.wrapping_add(BUDDY_STATE_FN), callback);
    c.sw(api.wrapping_add(BUDDY_PORT), port);
    c.sb(api.wrapping_add(BUDDY_LOGIN), 0);
    set(c, KEY_PRODUCT, own(BUDDY_PRODUCT_NAME))?;
    set(c, KEY_VERSION, own(BUDDY_VERSION))?;
    set(c, KEY_PRESENCE, own(BUDDY_PRES))?;

    let mut text = guest_text(c, login as u32);
    if !text.contains(&b':') {
        c.g[V0][0] = 0;
        set(c, KEY_USER, resource)?;
        set(c, KEY_LOGIN_KEY, login)?;
    } else {
        text.truncate(MAX_TEXT);
        // A colon that was cut off leaves the record without a login.
        if let Some(colon) = text.iter().position(|&byte| byte == b':') {
            let mut user = text[..colon].to_vec();
            for _ in &user {
                poll(c, COPY_TEXT_HEAD);
            }
            let place = guest_text(c, resource as u32);
            // `TagFieldSetString` reads the user and the secret through pointers: lent texts.
            lend(c, FRAME, |c, sp| -> R<()> {
                c.g[V0][0] = if user.len() + place.len() <= MAX_TEXT {
                    user.extend_from_slice(&place);
                    sx(sp)
                } else {
                    place.len() as u64
                };
                write_text(c, sp, &user);
                set(c, KEY_USER, sx(sp))?;
                let secret = &text[colon + 1..];
                let (key, secret) = match secret.strip_prefix(b"$") {
                    Some(login_key) => (KEY_LOGIN_KEY, login_key),
                    None => (KEY_PASSWORD, secret),
                };
                let lent = sp + LENT_LOGIN + (text.len() - secret.len()) as u32;
                write_text(c, lent, secret);
                c.g[V0][0] = b'$'.into();
                set(c, key, sx(lent))?;
                Ok(())
            })?;
        }
    }

    // The resource without its leading slash, up to the next one.
    let name = api.wrapping_add(BUDDY_RESOURCE);
    tag_field_strnzcpy(c, name, RESOURCE_SIZE, resource as u32);
    let mut kept = guest_text(c, name);
    if kept.first() == Some(&b'/') {
        kept.remove(0);
        write_text(c, name, &kept);
    }
    c.g[V0][0] = match kept.iter().position(|&byte| byte == b'/') {
        Some(slash) => {
            let end = name.wrapping_add(slash as u32);
            c.sb(end, 0);
            sx(end)
        }
        None => 0,
    };
    let timeout = (timeout as u32).wrapping_mul(MS_PER_SECOND);
    let lookup = call_wide(c, SOCKET_LOOKUP, [server, sx(timeout)])?;
    c.sw(api.wrapping_add(BUDDY_LOOKUP), lookup);
    call_wide(c, BUDDY_API_SET_STATE, [this, BUDDY_STATE_LOOKUP.into()])?;
    let aries = c.lw(api.wrapping_add(BUDDY_ARIES));
    let now = call_wide(c, PROTO_ARIES_TICK, [aries])?;
    let deadline = (now as u32).wrapping_add(timeout);
    c.sw(api.wrapping_add(BUDDY_CONNECT_DEADLINE), deadline.into());
    c.sw(api.wrapping_add(BUDDY_PRESENCE_SHOW), u64::MAX);
    Ok(0)
}

// --- BuddyApi_GetRoster. -----------------------------------------------------------------------

/// `LobbyList* BuddyApi_GetRoster(BuddyApiT* api, RosterProc proc, void* data)` (0x3f0c90): the
/// roster list. The first call creates it and asks the server for both lists.
pub fn buddy_api_get_roster(c: &mut Cpu, this: u64, proc_: u64, data: u64) -> R<u64> {
    /// The old frame: the lent requests keep their address.
    const FRAME: u32 = 0x180;
    const HASH_ENTRIES: u64 = 1000;
    const HASH_BUCKETS: u64 = 2000;
    const LIST_ENTRIES: u64 = 100;
    let api = this as u32;
    let roster = api.wrapping_add(BUDDY_ROSTER_LIST);
    let list = c.lw(roster);
    if list != 0 {
        return Ok(list);
    }
    c.sw(api.wrapping_add(BUDDY_ROSTER_FN), proc_);
    c.sw(api.wrapping_add(BUDDY_ROSTER_ARG), data);
    c.g[V0][0] = 0;
    let hash = call_wide(c, LOBBY_HASH_CREATE, [HASH_ENTRIES, HASH_BUCKETS])?;
    c.sw(api.wrapping_add(BUDDY_ROSTER_HASH), hash);
    let list = call_wide(c, LOBBY_LIST_CREATE, [LIST_ENTRIES, LIST_ENTRIES, 0])?;
    c.sw(roster, list);
    for (id, list) in [(1, LIST_BUDDIES), (2, LIST_IGNORED)] {
        let mut record = TagRecord::new(REQUEST_SIZE);
        record.set_string(c, KEY_RESOURCE, sx(api.wrapping_add(BUDDY_RESOURCE)))?;
        record.set_string(c, KEY_LIST, list)?;
        record.set_string(c, KEY_PRESENCE, YES)?;
        c.g[V0][0] = record.set_number(c, KEY_ID, id)?;
        lend(c, FRAME, |c, sp| send_record(c, this, sp, b"RGET", &record))?;
    }
    let list = c.lw(roster);
    call_wide(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
    Ok(c.lw(roster))
}

// --- BuddyApi_Add and BuddyApi_Del. ------------------------------------------------------------

/// Whether the server takes `name`: one without a resource, a domain or, unless allowed, a dot.
/// Leaves `v0` as the original has it when the request is noted.
fn valid_name(c: &mut Cpu, api: u32, name: &[u8]) -> bool {
    if name.contains(&b'/') || name.contains(&b'@') {
        return false;
    }
    let accept_dotted = c.lw(api.wrapping_add(BUDDY_ACCEPT_DOTTED));
    c.g[V0][0] = if accept_dotted != 0 {
        accept_dotted
    } else {
        BAD_NAME
    };
    accept_dotted != 0 || !name.contains(&b'.')
}

/// What a request does to one of this client's lists.
enum ListChange {
    Add,
    Remove,
}

/// Tell the server that the player `entry` is added to or removed from `list`. The request is
/// lent at the bottom of `frame` bytes below `sp` (the caller's old frame, whose address it had).
fn send_list_change(
    c: &mut Cpu,
    this: u64,
    frame: u32,
    change: ListChange,
    entry: u64,
    list: u64,
) -> R<u64> {
    let api = this as u32;
    let mut record = TagRecord::new(REQUEST_SIZE);
    let resource = sx(api.wrapping_add(BUDDY_RESOURCE));
    let kind = match change {
        ListChange::Add => {
            record.set_string(c, KEY_RESOURCE, resource)?;
            let id = c.lw(api.wrapping_add(BUDDY_ADD_ID));
            record.set_number(c, KEY_ID, id)?;
            b"RADD"
        }
        ListChange::Remove => {
            let id = c.lw(api.wrapping_add(BUDDY_REMOVE_ID));
            record.set_number(c, KEY_ID, id)?;
            record.set_string(c, KEY_RESOURCE, resource)?;
            b"RDEL"
        }
    };
    record.set_string(c, KEY_LIST, list)?;
    c.g[V0][0] = if list == LIST_BUDDIES {
        record.set_string(c, KEY_PRESENCE, YES)?;
        record.set_string(c, KEY_USER, entry)?;
        let group = sx((entry as u32).wrapping_add(ENTRY_GROUP));
        record.set_string(c, KEY_GROUP, group)?
    } else {
        record.set_string(c, KEY_USER, entry)?
    };
    lend(c, frame, |c, sp| send_record(c, this, sp, kind, &record))
}

/// Copy a roster entry, delivering events where the original's copy loops do. Leaves the last
/// words in `v0` as the original does.
fn copy_entry(c: &mut Cpu, to: u32, from: u32) {
    const BLOCK: usize = 0x20;
    let head = if (to | from) & 7 == 0 {
        COPY_ALIGNED_HEAD
    } else {
        COPY_UNALIGNED_HEAD
    };
    let blocks = ROSTER_ENTRY_SIZE / BLOCK;
    for block in 0..=blocks {
        let start = block * BLOCK;
        for at in (start..ROSTER_ENTRY_SIZE.min(start + BLOCK)).map(|at| at as u32) {
            let byte = c.lbu(from.wrapping_add(at));
            c.sb(to.wrapping_add(at), byte);
        }
        if block + 1 < blocks {
            poll(c, head);
        }
    }
    let tail = from.wrapping_add((blocks * BLOCK) as u32);
    let tail = std::array::from_fn(|i| c.lbu(tail.wrapping_add(i as u32)) as u8);
    c.g[V0][0] = u64::from_le_bytes(tail);
}

/// `int BuddyApi_Add(BuddyApiT* api, RosterEntry* entry, OpProc proc, void* data, int timeout)`
/// (0x3f0e38): add a player to the roster, or to more of its lists, and tell the server. Returns
/// 0, or -3 for an entry without a list or with a name the server does not take.
pub fn buddy_api_add(
    c: &mut Cpu,
    this: u64,
    entry: u64,
    proc_: u64,
    data: u64,
    timeout: u64,
) -> R<u64> {
    /// The old frame: the lent requests keep their address.
    const FRAME: u32 = 0x160;
    const OP_ADD: u64 = 0;
    let api = this as u32;
    let flags_at = (entry as u32).wrapping_add(ENTRY_FLAGS);
    if entry == 0 || c.lw(flags_at) == 0 {
        return Ok(BAD_NAME);
    }
    let name = guest_text(c, entry as u32);
    if name.is_empty() || !valid_name(c, api, &name) {
        return Ok(BAD_NAME);
    }
    let args = [this, OP_ADD, proc_, data, timeout];
    call_wide(c, BUDDY_API_SET_PENDING_OP, args)?;
    if c.lw(api.wrapping_add(BUDDY_ROSTER_LIST)) == 0 {
        return Ok(0);
    }
    let hash = c.lw(api.wrapping_add(BUDDY_ROSTER_HASH));
    c.g[V0][0] = 0;
    let found = call_wide(c, LOBBY_HASH_FIND_STR, [hash, entry])?;
    let known = if found != 0 {
        let list = c.lw(api.wrapping_add(BUDDY_ROSTER_LIST));
        let known = call_wide(c, LOBBY_LIST_GET_DATA, [list, found])? as u32;
        let flags = c.lw(flags_at) | c.lw(known.wrapping_add(ENTRY_FLAGS));
        c.sw(known.wrapping_add(ENTRY_FLAGS), flags);
        known
    } else {
        let new = call_wide(c, LOBBY_MEM_ALLOC, [ROSTER_ENTRY_SIZE as u64])?;
        copy_entry(c, new as u32, entry as u32);
        let list = c.lw(api.wrapping_add(BUDDY_ROSTER_LIST));
        let node = call_wide(c, LOBBY_LIST_ADD, [list, new])?;
        let hash = c.lw(api.wrapping_add(BUDDY_ROSTER_HASH));
        call_wide(c, LOBBY_HASH_ADD_STR, [hash, new, node])?;
        new as u32
    };
    c.sw(known.wrapping_add(ENTRY_REQUEST_ID), 0);

    for (flag, list) in [(ENTRY_BUDDY, LIST_BUDDIES), (ENTRY_IGNORED, LIST_IGNORED)] {
        if c.lw(flags_at) & flag != 0 {
            send_list_change(c, this, FRAME, ListChange::Add, entry, list)?;
            let flags = c.lw(known.wrapping_add(ENTRY_FLAGS));
            c.sw(known.wrapping_add(ENTRY_FLAGS), flags | ENTRY_PENDING);
            let id = c.lw(api.wrapping_add(BUDDY_TICK));
            c.sw(known.wrapping_add(ENTRY_REQUEST_ID), id);
        }
    }
    if c.lw(flags_at) & ENTRY_WATCHED != 0 {
        let mut record = TagRecord::new(REQUEST_SIZE);
        c.g[V0][0] = record.set_string(c, KEY_USER, entry)?;
        lend(c, FRAME, |c, sp| send_record(c, this, sp, b"PADD", &record))?;
    }
    Ok(0)
}

/// `int BuddyApi_Del(BuddyApiT* api, RosterEntry* entry, OpProc proc, void* data, int timeout)`
/// (0x3f11f8): take a player off the lists that `entry` names and tell the server. One that is on
/// no list any more leaves the roster. Returns 0, -2 without a roster or a match, or -3 for a name
/// the server does not take.
pub fn buddy_api_del(
    c: &mut Cpu,
    this: u64,
    entry: u64,
    proc_: u64,
    data: u64,
    timeout: u64,
) -> R<u64> {
    /// The old frame: the lent requests keep their address.
    const FRAME: u32 = 0x170;
    const OP_REMOVE: u64 = 1;
    const ANY_LIST: u64 = ENTRY_BUDDY | ENTRY_IGNORED | ENTRY_TEMPORARY;
    let api = this as u32;
    if entry == 0 || c.lw(api.wrapping_add(BUDDY_ROSTER_LIST)) == 0 {
        return Ok(NO_ENTRY);
    }
    let name = guest_text(c, entry as u32);
    if !valid_name(c, api, &name) {
        return Ok(BAD_NAME);
    }
    let args = [this, OP_REMOVE, proc_, data, timeout];
    call_wide(c, BUDDY_API_SET_PENDING_OP, args)?;
    let hash = c.lw(api.wrapping_add(BUDDY_ROSTER_HASH));
    let node = call_wide(c, LOBBY_HASH_FIND_STR, [hash, entry])?;
    if node == 0 {
        return Ok(NO_ENTRY);
    }
    let list = c.lw(api.wrapping_add(BUDDY_ROSTER_LIST));
    c.g[V0][0] = NO_ENTRY;
    let known = call_wide(c, LOBBY_LIST_GET_DATA, [list, node])? as u32;
    let flags = c.lw(known.wrapping_add(ENTRY_FLAGS));
    let removed = flags & c.lw((entry as u32).wrapping_add(ENTRY_FLAGS));
    c.sw(known.wrapping_add(ENTRY_FLAGS), flags ^ removed);

    for (flag, list) in [(ENTRY_BUDDY, LIST_BUDDIES), (ENTRY_IGNORED, LIST_IGNORED)] {
        if removed & flag != 0 {
            send_list_change(c, this, FRAME, ListChange::Remove, entry, list)?;
        }
    }
    if removed & ENTRY_WATCHED != 0 {
        let mut record = TagRecord::new(REQUEST_SIZE);
        record.set_string(c, KEY_RESOURCE, sx(api.wrapping_add(BUDDY_RESOURCE)))?;
        c.g[V0][0] = record.set_string(c, KEY_USER, entry)?;
        lend(c, FRAME, |c, sp| send_record(c, this, sp, b"PDEL", &record))?;
    }
    if c.lw(known.wrapping_add(ENTRY_FLAGS)) & ANY_LIST == 0 {
        let hash = c.lw(api.wrapping_add(BUDDY_ROSTER_HASH));
        c.g[V0][0] = ANY_LIST;
        call_wide(c, LOBBY_HASH_DEL_STR, [hash, entry])?;
        let list = c.lw(api.wrapping_add(BUDDY_ROSTER_LIST));
        let freed = call_wide(c, LOBBY_LIST_REMOVE, [list, node])?;
        call_wide(c, LOBBY_MEM_FREE, [freed])?;
    }
    Ok(0)
}

// --- BuddyApi_Disconnect. ----------------------------------------------------------------------

/// `int BuddyApi_Disconnect(BuddyApiT* api)` (0x3f0b50): release a pending host lookup (through
/// the method at `lookup+0xc`), send the empty 'DISC' packet, close the Aries connection, pass
/// the state through 6 when it was 5, clear the state callback and flush the roster. Returns 0.
pub fn buddy_api_disconnect(c: &mut Cpu, api: u32) -> R<()> {
    let lookup = rd32(c, api.wrapping_add(BUDDY_LOOKUP));
    if lookup != 0 {
        let release = rd32(c, lookup.wrapping_add(LOOKUP_RELEASE));
        let _ = gcall(c, release, [lookup])?;
        wr32(c, api.wrapping_add(BUDDY_LOOKUP), 0);
    }
    gcall(
        c,
        BUDDY_API_SEND_PACKET,
        [api, BUDDY_KIND_DISC, BUDDY_STR_EMPTY],
    )?;
    let aries = rd32(c, api.wrapping_add(BUDDY_ARIES));
    crate::buddyapi_5::call_proto_aries_unconnect(c, aries)?;
    if rd32(c, api.wrapping_add(BUDDY_STATE)) == BUDDY_STATE_LINK_UP {
        crate::buddyapi::call_buddy_api_set_state(c, api, BUDDY_STATE_LINK_DOWN)?;
    }
    crate::buddyapi::call_buddy_api_set_state(c, api, 0)?;
    wr32(c, api.wrapping_add(BUDDY_STATE_FN), 0);
    call_buddy_api_flush_roster(c, api)?;
    Ok(())
}

// --- BuddyApi_FlushRoster. ---------------------------------------------------------------------

/// `void BuddyApi_FlushRoster(BuddyApiT* api)` (0x3f0be0): with a roster list, pop every entry
/// from the roster hash, remove its list node and free the record, call the roster callback
/// (if any) with `{'rost', 0, 0, list}` and its data, then destroy the hash and list and clear
/// the hash, list, callback and data words.
pub fn buddy_api_flush_roster(c: &mut Cpu, api: u32) -> R<()> {
    let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
    if list == 0 {
        // The old body loads the list word into v0 and returns immediately.
        c.g[V0][0] = sx(list);
        return Ok(());
    }
    loop {
        let hash = rd32(c, api.wrapping_add(BUDDY_ROSTER_HASH));
        crate::lobbyutil::call_lobby_hash_pop_any(c, hash)?;
        let node = c.g[V0][0] as u32;
        if node == 0 {
            break;
        }
        let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
        c.g[A0][0] = sx(list);
        if back_edge_unwinds(c, FLUSH_ROSTER_REMOVE) {
            return Err(Unwound);
        }
        crate::lobbyutil::call_lobby_list_remove(c, list, node)?;
        let rec = c.g[V0][0] as u32;
        crate::lobbyutil_6::call_lobby_mem_free(c, rec)?;
    }
    let proc_ = rd32(c, api.wrapping_add(BUDDY_ROSTER_FN));
    if proc_ != 0 {
        let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
        let arg = rd32(c, api.wrapping_add(BUDDY_ROSTER_ARG));
        // The callback reads the roster message through a pointer: lent for the call.
        lend(c, 0x10, |c, message| {
            wr32(c, message, BUDDY_TYPE_ROST);
            wr32(c, message.wrapping_add(0xc), list);
            wr32(c, message.wrapping_add(0x4), 0);
            wr32(c, message.wrapping_add(0x8), 0);
            gcall(c, proc_, [api, message, arg, proc_])
        })?;
    }
    let hash = rd32(c, api.wrapping_add(BUDDY_ROSTER_HASH));
    crate::lobbyutil::call_lobby_hash_destroy(c, hash)?;
    wr32(c, api.wrapping_add(BUDDY_ROSTER_HASH), 0);
    let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
    crate::lobbyutil::call_lobby_list_destroy(c, list)?;
    wr32(c, api.wrapping_add(BUDDY_ROSTER_FN), 0);
    wr32(c, api.wrapping_add(BUDDY_ROSTER_LIST), 0);
    wr32(c, api.wrapping_add(BUDDY_ROSTER_ARG), 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_buddy_api_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, server, port, timeout] = std::array::from_fn(|i| arg64(c, i));
    let rest = std::array::from_fn(|i| arg64(c, 4 + i));
    let r = buddy_api_connect(c, this, server, port, timeout, rest);
    done_u64(c, ra, r);
}

fn a_buddy_api_get_roster(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_get_roster(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_buddy_api_add(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, entry, proc_, data, timeout] = std::array::from_fn(|i| arg64(c, i));
    let r = buddy_api_add(c, this, entry, proc_, data, timeout);
    done_u64(c, ra, r);
}

fn a_buddy_api_del(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [this, entry, proc_, data, timeout] = std::array::from_fn(|i| arg64(c, i));
    let r = buddy_api_del(c, this, entry, proc_, data, timeout);
    done_u64(c, ra, r);
}

fn a_buddy_api_disconnect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_disconnect(c, arg(c, 0));
    if r.is_ok() {
        set_ret(c, 0);
    }
    done_void(c, ra, r);
}

fn a_buddy_api_flush_roster(c: &mut Cpu) {
    if c.pc != FLUSH_ROSTER_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, FLUSH_ROSTER_ENTRY, FLUSH_ROSTER_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = buddy_api_flush_roster(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// BuddyApi_Disconnect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_disconnect(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f0b50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_disconnect)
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
        let r = buddy_api_disconnect(c, x0);
        if r.is_ok() {
            set_ret(c, 0);
        }
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyApi_FlushRoster called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_api_flush_roster(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f0be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_api_flush_roster)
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
        if c.pc != FLUSH_ROSTER_ENTRY {
            let pc = c.pc;
            c.jump_out(pc, FLUSH_ROSTER_ENTRY, FLUSH_ROSTER_END);
            return;
        }
        let ra = c.g[RA][0];
        let r = buddy_api_flush_roster(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_08e8, a_buddy_api_connect, "BuddyApi_Connect"),
    (0x003f_0c90, a_buddy_api_get_roster, "BuddyApi_GetRoster"),
    (0x003f_0e38, a_buddy_api_add, "BuddyApi_Add"),
    (0x003f_11f8, a_buddy_api_del, "BuddyApi_Del"),
    (0x003f_0b50, a_buddy_api_disconnect, "BuddyApi_Disconnect"),
    (
        0x003f_0be0,
        a_buddy_api_flush_roster,
        "BuddyApi_FlushRoster",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `buddyapi_2`).
    const GATE: u32 = DATA + 0x2710;
    const MAGIC: u32 = 0x5e21_0002;

    // Script/counter words: DATA + 0x10000 .. 0x10200.
    const COUNTER: u32 = DATA + 0x10004;
    const SCRIPT: u32 = DATA + 0x10100;

    // Fixture objects: DATA + 0x20000 .. 0x30000.
    const API: u32 = DATA + 0x20000;
    const LOOKUP: u32 = DATA + 0x21000;
    const ARIES: u32 = DATA + 0x21500;
    const HASH: u32 = DATA + 0x22000;
    const LIST: u32 = DATA + 0x24000;
    const NODES: u32 = DATA + 0x2a000;

    // --- Gated fake callees. -------------------------------------------------------------------

    fn next_script(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        if n < 64 {
            c.bus.read32(SCRIPT + 4 * n)
        } else {
            0
        }
    }

    fn ans_zero(_c: &mut Cpu) -> u32 {
        0
    }

    fn ans_script(c: &mut Cpu) -> u32 {
        next_script(c)
    }

    fn ans_node(c: &mut Cpu) -> u32 {
        c.g[A1][0] as u32
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, $ans:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                let v = $ans(c);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // Disconnect's callees.
    gated_fake!(fake_003f00d8, s14, f_003f00d8__generated, ans_zero);
    gated_fake!(fake_003f5738, s14, f_003f5738__generated, ans_zero);
    gated_fake!(fake_003f0610, s14, f_003f0610__generated, ans_zero);
    // FlushRoster's callees (the flush fake also stands in for the direct FlushRoster call).
    gated_fake!(fake_003f0be0, s14, f_003f0be0__generated, ans_zero);
    gated_fake!(fake_003ee9a0, s14, f_003ee9a0__generated, ans_script);
    gated_fake!(fake_003ee480, s14, f_003ee480__generated, ans_node);
    gated_fake!(fake_00259210, s06, f_00259210__generated, ans_zero);
    gated_fake!(fake_003ee820, s14, f_003ee820__generated, ans_zero);
    gated_fake!(fake_003ee260, s14, f_003ee260__generated, ans_zero);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x003f_00d8, fake_003f00d8, prev_cell(fake_003f00d8));
            hook(0x003f_5738, fake_003f5738, prev_cell(fake_003f5738));
            hook(0x003f_0610, fake_003f0610, prev_cell(fake_003f0610));
            hook(0x003f_0be0, fake_003f0be0, prev_cell(fake_003f0be0));
            hook(0x003e_e9a0, fake_003ee9a0, prev_cell(fake_003ee9a0));
            hook(0x003e_e480, fake_003ee480, prev_cell(fake_003ee480));
            hook(0x0025_9210, fake_00259210, prev_cell(fake_00259210));
            hook(0x003e_e820, fake_003ee820, prev_cell(fake_003ee820));
            hook(0x003e_e260, fake_003ee260, prev_cell(fake_003ee260));
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    /// Disconnect: pending lookup present or absent, state 5 or 3, with/without a state callback.
    /// The virtual release method points at the miss `FAKE`; the other callees are gated fakes.
    fn setup_disconnect(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f0b50, 0);
        c.pc = 0x003f_0b50;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, API, 0x510 / 4);
        fill(c, &mut r, LOOKUP, 8);
        c.bus.write32(API + BUDDY_ARIES, ARIES);
        c.bus.write32(
            API + BUDDY_STATE_FN,
            if seed / 4 % 2 == 1 { FAKE } else { 0 },
        );
        c.bus
            .write32(API + BUDDY_LOOKUP, if seed % 2 == 1 { LOOKUP } else { 0 });
        c.bus.write32(LOOKUP + LOOKUP_RELEASE, FAKE);
        c.bus.write32(
            API + BUDDY_STATE,
            if seed / 2 % 2 == 1 {
                BUDDY_STATE_LINK_UP
            } else {
                3
            },
        );
        c.g[A0][0] = sx(API);
    }

    /// FlushRoster: no list (early return); or 0-3 popped nodes from a scripted hash with and
    /// without a roster callback (`FAKE` miss) and a roster data word.
    fn setup_flush_roster(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f0be0, 0);
        c.pc = FLUSH_ROSTER_ENTRY;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        fill(c, &mut r, API, 0x510 / 4);
        c.bus.write32(COUNTER, 0);
        let no_list = seed % 5 == 0;
        let pops = if no_list { 0 } else { (seed / 5) % 4 };
        for i in 0..64u32 {
            let v = if i < pops { NODES + 0x10 * i } else { 0 };
            c.bus.write32(SCRIPT + 4 * i, v);
        }
        c.bus.write32(API + BUDDY_ROSTER_HASH, HASH);
        c.bus
            .write32(API + BUDDY_ROSTER_LIST, if no_list { 0 } else { LIST });
        c.bus.write32(API + BUDDY_ROSTER_ARG, r.next_u32());
        c.bus.write32(
            API + BUDDY_ROSTER_FN,
            if (seed / 20) % 2 == 1 { FAKE } else { 0 },
        );
        c.g[A0][0] = sx(API);
    }

    // --- Boundary tests. -----------------------------------------------------------------------

    // Branches: pending lookup 0/nonzero (release method call and lookup clear), state 5/non-5
    // (conditional SetState(6)), state callback nonzero (cleared), send/unconnect/set-state/
    // flush calls in order, return value 0. The release method and callbacks are miss fakes;
    // SendPacket, Unconnect, SetState and FlushRoster are gated fakes.
    #[test]
    fn buddy_api_disconnect_boundary() {
        fakes::boundary(a_buddy_api_disconnect, 64, &setup_disconnect);
    }

    // Branches: roster list 0 (early return, no writes), non-empty list with 0/1/2/3 pops
    // (hash pop, list remove, mem free loop), roster callback 0/nonzero (message record built
    // and callback called), hash and list destroy plus the four cleared fields. Pop/remove/free/
    // destroy callees are gated fakes (pop from a script); the callback is a miss fake.
    #[test]
    fn buddy_api_flush_roster_boundary() {
        fakes::boundary(a_buddy_api_flush_roster, 200, &setup_flush_roster);
    }
}

// The functions that keep records of their own.
#[cfg(test)]
mod record_tests {
    use super::*;
    use crate::buddy_fakes::*;
    use crate::difftest::Rng;

    const API: u32 = OBJECT;
    const NEW: u32 = OBJECT + 0x800;
    const KNOWN: u32 = OBJECT + 0x900;
    const ENTRY: u32 = OTHER;
    const SEND: u32 = 0x003f_00d8;

    fn row(entry: u32, seeds: u32, fixture: Fixture, exits: Exits) -> Row {
        Row {
            entry,
            table: TYPED,
            seeds,
            fixture,
            exits,
        }
    }

    // --- Connect. ---

    const LOGINS: &[&[u8]] = &[
        b"rider:secret",
        b"rider:$1234",
        b"key-only",
        b":",
        b"rider:",
        b"rider:$",
        b"a:b:c",
        b"",
    ];
    const RESOURCES: &[&[u8]] = &[
        b"/PS2/ssx3",
        b"/",
        b"",
        b"plain",
        b"plain/more",
        b"//x",
        b"/abcdefghijklmnop/q",
        b"abcdefghijklmno/q",
    ];

    fn connect(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let shapes = LOGINS.len() * RESOURCES.len();
        let (login, resource) = match (seed as usize).checked_sub(shapes) {
            None => {
                let seed = seed as usize;
                let resource = RESOURCES[seed / LOGINS.len()];
                (LOGINS[seed % LOGINS.len()].to_vec(), resource.to_vec())
            }
            // The name and the resource fit in the original's buffer together, or they do not.
            Some(n @ 0..=3) => (b"rider:x".to_vec(), letters(0xf9 + n)),
            // The colon is the last character that is kept, or it is cut off.
            Some(n @ 4..=7) => {
                let name = letters(0xfd + n - 4);
                let login = [&name[..], b":secret"].concat();
                (login, b"/r".to_vec())
            }
            Some(_) => {
                let login = [b"rider:", &letters(0x100)[..]].concat();
                (login, b"/r".to_vec())
            }
        };
        let server = text(c, 0, b"buddy.example.test");
        let login = text(c, 1, &login);
        let resource = text(c, 2, &resource);
        for at in [BUDDY_PRODUCT_NAME, BUDDY_VERSION, BUDDY_PRES] {
            put_text(c, API + at, &letters(at as usize % 13));
        }
        let timeout = pick(r, &[30, 0, 0xffff_ffff, 0x1_0000_0005]);
        let words = [
            pointer(r, API),
            pointer(r, server),
            rand64(r),
            timeout,
            sx(login),
            sx(resource),
            rand64(r),
            rand64(r),
        ];
        args(c, &words);
    }

    const SET: u32 = TAG_FIELD_SET_STRING;

    #[test]
    fn buddy_api_connect_boundary() {
        check(row(
            0x003f_08e8,
            (LOGINS.len() * RESOURCES.len()) as u32 + 9,
            connect,
            &[
                (
                    &[
                        BUDDY_API_DISCONNECT,
                        SET,
                        SET,
                        SET,
                        SET,
                        SET,
                        SOCKET_LOOKUP,
                        BUDDY_API_SET_STATE,
                        PROTO_ARIES_TICK,
                    ],
                    Some(0),
                ),
                // The colon was cut off.
                (
                    &[
                        BUDDY_API_DISCONNECT,
                        SET,
                        SET,
                        SET,
                        SOCKET_LOOKUP,
                        BUDDY_API_SET_STATE,
                        PROTO_ARIES_TICK,
                    ],
                    Some(0),
                ),
            ],
        ));
    }

    // --- GetRoster. ---

    fn get_roster(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let list = if seed % 4 == 0 { r.next_u32() | 1 } else { 0 };
        c.bus.write32(API + BUDDY_ROSTER_LIST, list);
        put_text(c, API + BUDDY_RESOURCE, &letters(seed as usize % 16));
        let words = [pointer(r, API), rand64(r), rand64(r)];
        args(c, &words);
    }

    #[test]
    fn buddy_api_get_roster_boundary() {
        check(row(
            0x003f_0c90,
            16,
            get_roster,
            &[
                (&[], None),
                (
                    &[
                        LOBBY_HASH_CREATE,
                        LOBBY_LIST_CREATE,
                        SEND,
                        SEND,
                        LOBBY_LIST_MARK_DIRTY,
                    ],
                    None,
                ),
            ],
        ));
    }

    // --- Add and Del. ---

    const NAMES: &[&[u8]] = &[
        b"rider",
        b"MiXed & \"odd\" %",
        b"a.b",
        b"a/b",
        b"a@b",
        b"",
        b"a.b/c",
    ];
    const LISTS: &[u64] = &[
        ENTRY_BUDDY,
        ENTRY_IGNORED,
        ENTRY_BUDDY | ENTRY_IGNORED,
        ENTRY_WATCHED | ENTRY_TEMPORARY,
        ENTRY_BUDDY | ENTRY_IGNORED | ENTRY_WATCHED,
        1,
        0,
    ];

    /// Every list with each name shape: `LISTS` in the low digit. Then what only the roster's
    /// state decides.
    fn roster(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let names = LISTS.len();
        let name = NAMES[(seed as usize / names) % NAMES.len()];
        let turn = seed as usize / names / NAMES.len();
        // The original copies whole or unaligned doublewords.
        let entry = ENTRY + 4 * (turn as u32 & 1);
        put_text(c, entry, name);
        put_text(c, entry + ENTRY_GROUP, &letters(seed as usize % 0x1f));
        let flags = LISTS[seed as usize % names] as u32;
        c.bus.write32(entry + ENTRY_FLAGS, flags);
        c.bus
            .write32(API + BUDDY_ACCEPT_DOTTED, [1, 0, 0x8000_0000][turn % 3]);
        put_text(c, API + BUDDY_RESOURCE, b"cso/ssx3");
        for at in [BUDDY_ADD_ID, BUDDY_REMOVE_ID] {
            let id = pick(r, &[0, 7, 123_456, u32::MAX]);
            c.bus.write32(API + at, id);
        }
        match turn {
            1 => c.bus.write32(API + BUDDY_ROSTER_LIST, 0x0123_0000),
            2 => c.bus.write32(API + BUDDY_ROSTER_LIST, 0),
            _ => {}
        }
        // What the roster had: nothing, the same lists, others, or more.
        let known = [flags, 0, !0, flags | 0x0100_4000, flags | 1][(seed / 3 % 5) as usize];
        c.bus.write32(KNOWN + ENTRY_FLAGS, known);
        s.always(
            LOBBY_HASH_FIND_STR,
            if seed % 5 < 2 { 0 } else { sx(0x1234_5670) },
        );
        s.always(LOBBY_LIST_GET_DATA, sx(KNOWN));
        s.always(LOBBY_MEM_ALLOC, sx(NEW + 4 * (seed & 1)));
        if turn == 3 {
            // The server's answer to the first packet changes the lists.
            s.effect(SEND, move |c, n| {
                let word = c.bus.read32(entry + ENTRY_FLAGS);
                c.bus.write32(entry + ENTRY_FLAGS, word ^ 0x80_0200 << n);
                c.bus.write32(KNOWN + ENTRY_FLAGS, word);
            });
        }
        let null = seed as usize == 4 * names * NAMES.len();
        // A null entry is not read, though a good one is there.
        put_text(c, 0, b"rider");
        c.bus.write32(ENTRY_FLAGS, ENTRY_BUDDY as u32);
        let words = [
            pointer(r, API),
            if null { 0 } else { sx(entry) },
            rand64(r),
            rand64(r),
            rand64(r),
        ];
        args(c, &words);
    }

    const ROSTER_SEEDS: u32 = (4 * LISTS.len() * NAMES.len()) as u32 + 1;
    const NOTE: u32 = BUDDY_API_SET_PENDING_OP;
    const FIND: u32 = LOBBY_HASH_FIND_STR;
    const DATA: u32 = LOBBY_LIST_GET_DATA;

    #[test]
    fn buddy_api_add_boundary() {
        const ALLOC: u32 = LOBBY_MEM_ALLOC;
        const LIST: u32 = LOBBY_LIST_ADD;
        const HASH: u32 = LOBBY_HASH_ADD_STR;
        check(row(
            0x003f_0e38,
            ROSTER_SEEDS,
            roster,
            &[
                (&[], Some(BAD_NAME)),
                (&[NOTE], Some(0)),
                (&[NOTE, FIND, ALLOC, LIST, HASH], Some(0)),
                (&[NOTE, FIND, ALLOC, LIST, HASH, SEND, SEND, SEND], Some(0)),
                (&[NOTE, FIND, DATA], Some(0)),
                (&[NOTE, FIND, DATA, SEND], Some(0)),
                (&[NOTE, FIND, DATA, SEND, SEND], Some(0)),
                (&[NOTE, FIND, DATA, SEND, SEND, SEND], Some(0)),
            ],
        ));
    }

    #[test]
    fn buddy_api_del_boundary() {
        check(row(
            0x003f_11f8,
            ROSTER_SEEDS,
            roster,
            &[
                (&[], Some(NO_ENTRY)),
                (&[], Some(BAD_NAME)),
                (&[NOTE, FIND], Some(NO_ENTRY)),
                (&[NOTE, FIND, DATA], Some(0)),
                (&[NOTE, FIND, DATA, SEND], Some(0)),
                (&[NOTE, FIND, DATA, SEND, SEND, SEND], Some(0)),
                (
                    &[
                        NOTE,
                        FIND,
                        DATA,
                        SEND,
                        LOBBY_HASH_DEL_STR,
                        LOBBY_LIST_REMOVE,
                        LOBBY_MEM_FREE,
                    ],
                    Some(0),
                ),
            ],
        ));
    }
}
