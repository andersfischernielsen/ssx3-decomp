//! `lobbyapi_4` (dirtysock, `src/dirtysock/lobby.cpp`): the lobby list-entry helpers, the record
//! and status getters, the request-cancel walk, the event pop, the packet debug printer, and the
//! sending of packets and pings, native (cluster n21, list `list-n21-dirtysock-lobbyapi-4`).
//!
//! The `LobbyApi` object, its list slots (`+0x310`, 8 slots of `0x14` bytes) and request queue
//! (`+0x53c`) stay in guest RAM at their addresses and layouts, reached through the named
//! offsets below. Calls to every other function stay `gcall`/`call_full` by address (same-unit
//! calls included) so the call logs match the old bodies'; whole 64-bit register lanes are
//! forwarded where the old bodies forward them and the callee's whole `v0` is kept where it is
//! passed on.
//!
//! Guest memory is lent (`scratch::lend`) only to callees that take its address:
//! `LobbyApi_DebugPacket` lends the two stack varargs (`sp+0` and `sp+8`) of its header call to
//! `LobbyApi_DebugPrintf`, `LobbyApi_Send` the login record and its password (at their old
//! offsets) to the encryption and the send, and `LobbyApi_Ping` its record to the ping request.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register
//! saves (apart from the lent buffers above), event delivery timing (native
//! code charges no cycles; structured loop checks remain at the old heads), stale argument
//! registers left for callees that ignore them, and dead `v0` leftovers of void functions apart
//! from `LobbyApi_DebugPacket`'s last `DebugPrintf` result. Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::buddyapi::guest_text;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::lobbyutil_5::lobby_encrypt_string;
use crate::tags::{TagRecord, strnzcpy_value, tag_field_find, write_text};
use crate::tags_2::poll;
use crate::tags_3::tag_field_get_number;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const LOBBY_LIST_ADD: u32 = 0x003e_e320;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;
const STRCPY: u32 = 0x0041_66f4;
const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
const LOBBY_API_ADD_REQUEST: u32 = 0x003e_7718;
const LOBBY_HASH_POP_ANY: u32 = 0x003e_e9a0;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const PROTO_PING_REQUEST: u32 = 0x003e_7450;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `LobbyApi` fields used here.
const LOBBY_API_ARIES: u32 = 0x00;
const LOBBY_API_PING_CHAN: u32 = 0x04;
/// The server's key for passwords (16 bytes), empty if it sent none.
const LOBBY_API_SERVER_KEY: u32 = 0x24;
const LOBBY_API_TAG_BUF: u32 = 0x34;
const LOBBY_API_SESSION: u32 = 0x4b8;
const LOBBY_API_MASK: u32 = 0x4bc;
/// The list that answers to `snap` go to, and how many of these are due.
const LOBBY_API_SNAPSHOT_LIST: u32 = 0x508;
const LOBBY_API_SNAPSHOTS: u32 = 0x50c;
const LOBBY_API_PING_COUNT: u32 = 0x540;
const LOBBY_API_EVENTS: u32 = 0x08;
const LOBBY_API_STATE_TAG: u32 = 0x0c;
const LOBBY_API_USER_RECORD: u32 = 0x134;
const LOBBY_API_PERS_RECORD: u32 = 0x174;
const LOBBY_API_RFLG: u32 = 0x1bc;
const LOBBY_API_ROOM_RECORD: u32 = 0x1c0;
const LOBBY_API_PLAY_RECORD: u32 = 0x200;
const LOBBY_API_PLAY_VALID: u32 = 0x2cc;
const LOBBY_API_TABLES: u32 = 0x310;
const LOBBY_API_TABLES2: u32 = 0x314;
const LOBBY_SLOT_SIZE: u32 = 0x14;
const LOBBY_SLOT_HASH: u32 = 0x0;
const LOBBY_SLOT_LIST: u32 = 0x4;
const LOBBY_API_DOWN_RECORD: u32 = 0x3b8;
const LOBBY_API_EXTN: u32 = 0x4fc;
const LOBBY_API_LOCL: u32 = 0x500;
const LOBBY_API_MORE: u32 = 0x504;
const LOBBY_API_SLOT: u32 = 0x510;
const LOBBY_API_REQUESTS: u32 = 0x53c;

/// Request-queue node (`0x44` bytes): id (`+0x00`), reply callback (`+0x38`), next link (`+0x40`).
const LOBBY_REQ_ID: u32 = 0x0;
/// A ping request's address, deadline and name.
const LOBBY_REQ_ADDRESS: u32 = 0x8;
const LOBBY_REQ_DEADLINE: u32 = 0xc;
const LOBBY_REQ_NAME: u32 = 0x18;
const LOBBY_REQ_NAME_SIZE: u32 = 0x20;
const LOBBY_REQ_ARG2: u32 = 0x38;
const LOBBY_REQ_NEXT: u32 = 0x40;

/// Allocation sizes and the ranked record's copy size.
const LOBBY_NAME_RECORD_SIZE: u32 = 0x138;
const LOBBY_RANKED_RECORD_SIZE: u32 = 0xa8;

/// Four-character tags and debug formats.
const TAG_STAT: u32 = 0x7374_6174;
const TAG_RFLG: u32 = 0x7266_6c67;
const TAG_EXTN: u32 = 0x6578_746e;
const TAG_LOCL: u32 = 0x6c6f_636c;
const TAG_INAT: u32 = 0x696e_6174;
const TAG_MORE: u32 = 0x6d6f_7265;
const TAG_SLOT: u32 = 0x736c_6f74;
const TAG_USER: u32 = 0x7573_6572;
const TAG_ACCT: u32 = 0x6163_6374;
const TAG_AUTH: u32 = 0x6175_7468;
const TAG_CONN: u32 = 0x636f_6e6e;
const TAG_IDLE: u32 = 0x6964_6c65;
const TAG_PASS: u32 = 0x7061_7373;
const TAG_PING: u32 = 0x7069_6e67;
const TAG_SKEY: u32 = 0x736b_6579;
const TAG_SNAP: u32 = 0x736e_6170;

const KEY_ADDR: u64 = 0x004a_4890;
const KEY_CHAN: u32 = 0x004a_48e8;
const KEY_MASK: u64 = 0x004a_48e0;
const KEY_NAME: u64 = 0x004a_4880;
const KEY_PASS: u64 = 0x004a_48d8;
const TAG_PERS: u32 = 0x7065_7273;
const TAG_ROOM: u32 = 0x726f_6f6d;
const TAG_PLAY: u32 = 0x706c_6179;
const TAG_DOWN: u32 = 0x646f_776e;
const CODE_NONE: u64 = 0x2d2d_2d2d;
const CODE_EVENT: u64 = 0x2a2a_2a2a;
const CODE_CONN: u64 = 0x636f_6e6e;
const CODE_DISC: u64 = 0x6469_7363;
const CODE_DISCONNECTED: u64 = 0xffff_ffff_fefe_fefe;
const FMT_HEADER: u32 = 0x0049_5f48;
const FMT_EMPTY: u32 = 0x0049_5f68;
const FMT_CONTROL: u32 = 0x0049_5f78;
const FMT_LONG: u32 = 0x0049_5f88;
const FMT_TEXT: u32 = 0x004a_48f0;

/// Loop back-edge heads.
const LOBBY_HASH_COPY_ALIGNED_HEAD: u32 = 0x003e_88d4;
const LOBBY_HASH_COPY_UNALIGNED_HEAD: u32 = 0x003e_8874;
const LOBBY_CANCEL_HEAD: u32 = 0x003e_8d88;
const LOBBY_DEBUG_SCAN_HEAD: u32 = 0x003e_9098;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with all eight whole 64-bit register arguments and return the whole `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Call `target` with up to eight sign-extended 32-bit arguments and return the whole `v0`.
fn call_u32(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    let mut regs = [0u64; 8];
    for (i, &v) in args.iter().enumerate() {
        regs[i] = sx(v);
    }
    call_full(c, target, regs)
}

fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in 0..len {
        let b = c.lbu(src.wrapping_add(i));
        c.sb(dst.wrapping_add(i), b);
    }
}

/// Slot base (`api + 0x310 + index * 0x14`).
fn slot_base(api: u32, index: u32) -> u32 {
    api.wrapping_add(LOBBY_API_TABLES)
        .wrapping_add(index.wrapping_mul(LOBBY_SLOT_SIZE))
}

// --- LobbyApi_AddListEntry. --------------------------------------------------------------------

/// `int LobbyApi_AddListEntry(LobbyApi* api, int kind, const void* name)` (0x3e8778): add an
/// entry to slot `kind`. Kind 3 is a bare name (`0x138`-byte record with `strcpy` at `+8`); kinds
/// 4..7 are ranked records (a `0xa8`-byte copy of the caller's record, hash keyed on `+8`); any
/// other kind or an empty slot returns -1, a duplicate returns 0, and success adds the entry to
/// the slot list and hash and returns 1.
pub fn lobby_api_add_list_entry(c: &mut Cpu, api: u32, kind: u64, name: u32) -> R<u32> {
    if !(kind < 8) {
        return Ok(u32::MAX);
    }
    let index = kind as u32;
    let slot = slot_base(api, index);
    let hash = rd32(c, slot.wrapping_add(LOBBY_SLOT_HASH));
    if hash == 0 {
        return Ok(u32::MAX);
    }
    if kind != 3 {
        if index.wrapping_sub(4) >= 4 {
            return Ok(u32::MAX);
        }
        // Ranked record: hash on the record's name field at +8.
        let duplicate = call_u32(c, LOBBY_HASH_FIND_STR, &[hash, name.wrapping_add(8)])?;
        if duplicate != 0 {
            return Ok(0);
        }
        let alloc = call_u32(c, LOBBY_MEM_ALLOC, &[LOBBY_RANKED_RECORD_SIZE])?;
        let alloc_lo = alloc as u32;
        let aligned = (name | alloc_lo) & 7 == 0;
        let mut src = name;
        let mut dst = alloc_lo;
        let end = name.wrapping_add(0xa0);
        loop {
            copy_bytes(c, src, dst, 0x20);
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(
                    c,
                    if aligned {
                        LOBBY_HASH_COPY_ALIGNED_HEAD
                    } else {
                        LOBBY_HASH_COPY_UNALIGNED_HEAD
                    },
                );
            }
        }
        copy_bytes(c, src, dst, 8);
        let list = rd32(c, slot.wrapping_add(LOBBY_SLOT_LIST));
        let added = call_full(c, LOBBY_LIST_ADD, [sx(list), alloc, 0, 0, 0, 0, 0, 0])?;
        let hash = rd32(c, slot.wrapping_add(LOBBY_SLOT_HASH));
        call_full(
            c,
            LOBBY_HASH_ADD_STR,
            [sx(hash), sx(alloc_lo.wrapping_add(8)), added, 0, 0, 0, 0, 0],
        )?;
        return Ok(1);
    }
    // Kind 3: a bare name in a zeroed 0x138-byte record.
    let duplicate = call_u32(c, LOBBY_HASH_FIND_STR, &[hash, name])?;
    if duplicate != 0 {
        return Ok(0);
    }
    let alloc = call_u32(c, LOBBY_MEM_ALLOC, &[LOBBY_NAME_RECORD_SIZE])?;
    let alloc_lo = alloc as u32;
    call_u32(c, MEMSET, &[alloc_lo, 0, LOBBY_NAME_RECORD_SIZE])?;
    call_u32(c, STRCPY, &[alloc_lo.wrapping_add(8), name])?;
    let list = rd32(c, slot_base(api, 3).wrapping_add(LOBBY_SLOT_LIST));
    let added = call_full(c, LOBBY_LIST_ADD, [sx(list), alloc, 0, 0, 0, 0, 0, 0])?;
    let hash = rd32(c, slot_base(api, 3).wrapping_add(LOBBY_SLOT_HASH));
    call_full(
        c,
        LOBBY_HASH_ADD_STR,
        [sx(hash), sx(alloc_lo.wrapping_add(8)), added, 0, 0, 0, 0, 0],
    )?;
    Ok(1)
}

// --- LobbyApi_RemoveListEntry. -----------------------------------------------------------------

/// `int LobbyApi_RemoveListEntry(LobbyApi* api, int index, const char* name)` (0x3e8968): remove
/// `name` from slot `index`: find its hash entry, delete it from the slot hash and its list,
/// free the removed entry, and return 1; 0 when not found, -1 for an out-of-range index (0..2
/// and 8+) or an empty slot.
pub fn lobby_api_remove_list_entry(c: &mut Cpu, api: u32, index: u64, name: u32) -> R<u32> {
    if !(index < 8) {
        return Ok(u32::MAX);
    }
    let idx = index as u32;
    let slot = slot_base(api, idx);
    let hash = rd32(c, slot.wrapping_add(LOBBY_SLOT_HASH));
    if hash == 0 {
        return Ok(u32::MAX);
    }
    if idx.wrapping_sub(3) >= 5 {
        return Ok(u32::MAX);
    }
    let entry = call_u32(c, LOBBY_HASH_FIND_STR, &[hash, name])?;
    if entry == 0 {
        return Ok(0);
    }
    let hash = rd32(c, slot.wrapping_add(LOBBY_SLOT_HASH));
    call_u32(c, LOBBY_HASH_DEL_STR, &[hash, name])?;
    let list = rd32(
        c,
        api.wrapping_add(idx.wrapping_mul(LOBBY_SLOT_SIZE))
            .wrapping_add(LOBBY_API_TABLES2),
    );
    let removed = call_full(c, LOBBY_LIST_REMOVE, [sx(list), entry, 0, 0, 0, 0, 0, 0])?;
    call_full(c, LOBBY_MEM_FREE, [removed, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

// --- LobbyApi_HasListEntry. --------------------------------------------------------------------

/// `int LobbyApi_HasListEntry(LobbyApi* api, int index, const char* name)` (0x3e8a28): whether
/// slot `index`'s hash holds `name`: 1 or 0, -1 when `index >= 8` or the slot has no hash.
pub fn lobby_api_has_list_entry(c: &mut Cpu, api: u32, index: u64, name: u32) -> R<u32> {
    if !(index < 8) {
        return Ok(u32::MAX);
    }
    let idx = index as u32;
    let slot = slot_base(api, idx);
    let hash = rd32(c, slot.wrapping_add(LOBBY_SLOT_HASH));
    if hash == 0 {
        return Ok(u32::MAX);
    }
    let entry = call_u32(c, LOBBY_HASH_FIND_STR, &[hash, name])?;
    Ok((entry != 0) as u32)
}

// --- LobbyApi_GetRecord. -----------------------------------------------------------------------

/// `void* LobbyApi_GetRecord(LobbyApi* api, int tag)` (0x3e8a70): `'user'`/`'acct'` ->
/// `api+0x134`, `'pers'` -> `+0x174`, `'room'` -> `+0x1c0`, `'play'` -> `+0x200` (null unless the
/// word at `+0x2cc` is set), `'down'` -> `+0x3b8` (null while its byte is zero), else null.
pub fn lobby_api_get_record(c: &mut Cpu, api: u32, tag: u64) -> u32 {
    if tag == TAG_USER as u64 || tag == TAG_ACCT as u64 {
        return api.wrapping_add(LOBBY_API_USER_RECORD);
    }
    if tag == TAG_PERS as u64 {
        return api.wrapping_add(LOBBY_API_PERS_RECORD);
    }
    if tag == TAG_ROOM as u64 {
        return api.wrapping_add(LOBBY_API_ROOM_RECORD);
    }
    if tag == TAG_PLAY as u64 {
        let valid = rd32(c, api.wrapping_add(LOBBY_API_PLAY_VALID));
        return if valid == 0 {
            0
        } else {
            api.wrapping_add(LOBBY_API_PLAY_RECORD)
        };
    }
    if tag == TAG_DOWN as u64 {
        let set = c.lb(api.wrapping_add(LOBBY_API_DOWN_RECORD)) != 0;
        return if set {
            api.wrapping_add(LOBBY_API_DOWN_RECORD)
        } else {
            0
        };
    }
    0
}

// --- LobbyApi_CancelRequest. -------------------------------------------------------------------

/// `int LobbyApi_CancelRequest(LobbyApi* api, long id)` (0x3e8d70): walk the request queue at
/// `api+0x53c`, clearing the reply callback word (`+0x38`) of every request whose id (`+0x00`)
/// equals `id`, or of every request when `id` is -1; return 1 when any was cleared, else 0.
pub fn lobby_api_cancel_request(c: &mut Cpu, api: u32, id: u64) -> u32 {
    let mut link = api.wrapping_add(LOBBY_API_REQUESTS);
    if c.lw(link) == 0 {
        return 0;
    }
    let mut found = 0u32;
    loop {
        let node = c.lw(link) as u32;
        let node_id = c.lw(node.wrapping_add(LOBBY_REQ_ID));
        if node_id == id || id == u64::MAX {
            c.sw(node.wrapping_add(LOBBY_REQ_ARG2), 0);
            found = 1;
        }
        let current = c.lw(link) as u32;
        let next = c.lw(current.wrapping_add(LOBBY_REQ_NEXT));
        link = current.wrapping_add(LOBBY_REQ_NEXT);
        if next == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, LOBBY_CANCEL_HEAD);
        }
    }
    found
}

// --- LobbyApi_Status. --------------------------------------------------------------------------

/// `int LobbyApi_Status(LobbyApi* api, int tag)` (0x3e8f08): one status word by tag: `'stat'`
/// the state tag (`+0xc`), `'rflg'` `+0x1bc`, `'extn'` `+0x4fc`, `'locl'` `+0x500`, `'inat'` 1
/// when both of those are set and differ (else 0), `'more'` `+0x504`, `'slot'` `+0x510`; any
/// other tag 0.
pub fn lobby_api_status(c: &mut Cpu, api: u32, tag: u64) -> u32 {
    if tag == TAG_STAT as u64 {
        rd32(c, api.wrapping_add(LOBBY_API_STATE_TAG))
    } else if tag == TAG_RFLG as u64 {
        rd32(c, api.wrapping_add(LOBBY_API_RFLG))
    } else if tag == TAG_EXTN as u64 {
        rd32(c, api.wrapping_add(LOBBY_API_EXTN))
    } else if tag == TAG_LOCL as u64 {
        rd32(c, api.wrapping_add(LOBBY_API_LOCL))
    } else if tag == TAG_INAT as u64 {
        let extn = rd32(c, api.wrapping_add(LOBBY_API_EXTN));
        if extn == 0 {
            return 0;
        }
        let locl = rd32(c, api.wrapping_add(LOBBY_API_LOCL));
        if locl == 0 {
            return 0;
        }
        ((extn ^ locl) != 0) as u32
    } else if tag == TAG_MORE as u64 {
        rd32(c, api.wrapping_add(LOBBY_API_MORE))
    } else if tag == TAG_SLOT as u64 {
        rd32(c, api.wrapping_add(LOBBY_API_SLOT))
    } else {
        0
    }
}

// --- LobbyApi_GetEvent. ------------------------------------------------------------------------

/// `int LobbyApi_GetEvent(LobbyApi* api)` (0x3e8fb8): take the lowest set bit out of the event
/// word at `api+0x8`, store the remaining bits back and return the bit.
pub fn lobby_api_get_event(c: &mut Cpu, api: u32) -> u32 {
    let word = rd32(c, api.wrapping_add(LOBBY_API_EVENTS));
    let rest = word & word.wrapping_sub(1);
    wr32(c, api.wrapping_add(LOBBY_API_EVENTS), rest);
    word ^ rest
}

// --- LobbyApi_DebugPacket. ---------------------------------------------------------------------

fn shifted_byte(word: u32, shift: u32) -> u64 {
    sx(((word as i32) >> shift) as u32)
}

/// `void LobbyApi_DebugPacket(LobbyApi* api, const Packet* packet)` (0x3e8fd0): print the
/// packet's tag (`+4`) and kind (`+8`) bytes through `LobbyApi_DebugPrintf` (the last two bytes
/// on the stack), applying the '----'/'****'/'conn'/'disc' fix-ups for an untagged packet, then
/// classify the payload text at `+0xc` (empty, control byte, more than 240 characters, or the
/// text itself) and print the matching line.
pub fn lobby_api_debug_packet(c: &mut Cpu, api: u32, packet: u32) -> R<()> {
    let mut tag: u64 = c.lw(packet.wrapping_add(4));
    let mut kind: u64 = c.lw(packet.wrapping_add(8));
    let data_full: u64 = c.lw(packet.wrapping_add(0xc));
    let data = data_full as u32;
    let tagged = tag != u64::MAX;
    if kind == 0 {
        kind = CODE_NONE;
    }
    if !tagged {
        tag = CODE_EVENT;
        if kind != u64::MAX {
            if kind != CODE_DISCONNECTED {
                kind = CODE_NONE;
            } else {
                kind = CODE_DISC;
            }
        } else {
            kind = CODE_CONN;
        }
    }
    let tag_w = tag as u32;
    let kind_w = kind as u32;
    let a2 = shifted_byte(tag_w, 24);
    let a3 = shifted_byte(tag_w, 16);
    let t0 = shifted_byte(tag_w, 8);
    let t1 = tag;
    let t2 = shifted_byte(kind_w, 24);
    let t3 = shifted_byte(kind_w, 16);
    // The last two bytes are the ninth and tenth arguments, at the callee's `sp + 0`/`sp + 8`.
    lend(c, 0x10, |c, stack| {
        c.sw(stack, shifted_byte(kind_w, 8));
        c.sw(stack.wrapping_add(8), kind);
        call_full(
            c,
            LOBBY_API_DEBUG_PRINTF,
            [sx(api), FMT_HEADER as u64, a2, a3, t0, t1, t2, t3],
        )
    })?;

    let first = c.lb(data) as i64;
    let mut count = 0u32;
    let mut control = 0u32;
    if first != 0 && first < 127 {
        let mut at = data;
        let mut current = first;
        loop {
            let byte = c.lbu(at) as u32;
            if current < 32 {
                if byte.wrapping_sub(9) < 2 {
                    // Tab/newline: advance as usual.
                } else if current != 13 {
                    control = 1;
                    break;
                }
            }
            at = at.wrapping_add(1);
            let next = c.lb(at) as i64;
            count = count.wrapping_add(1);
            if next == 0 {
                break;
            }
            if next < 127 {
                current = next;
                if event_due(c) {
                    deliver_event_here(c, LOBBY_DEBUG_SCAN_HEAD);
                }
                continue;
            }
            break;
        }
    }
    if count == 0 {
        call_u32(c, LOBBY_API_DEBUG_PRINTF, &[api, FMT_EMPTY])?;
    } else if control != 0 {
        call_u32(c, LOBBY_API_DEBUG_PRINTF, &[api, FMT_CONTROL])?;
    } else if (sx(count) as i64) < 241 {
        call_full(
            c,
            LOBBY_API_DEBUG_PRINTF,
            [sx(api), FMT_TEXT as u64, data_full, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_u32(c, LOBBY_API_DEBUG_PRINTF, &[api, FMT_LONG])?;
    }
    Ok(())
}

// --- LobbyApi_Send. ----------------------------------------------------------------------------

/// Two whole-register arguments passed together (a packet's kind and text, a callback and its
/// argument).
pub type WordPair = [u64; 2];

/// `int LobbyApi_Send(LobbyApi* api, int kind, const char* text, Callback* callback, void* arg)`
/// (0x3e8b10): send a packet, whose answer goes to `callback`. The packets that log in also carry
/// the client's own fields, and their password is encrypted. Returns the request's id, -1 when the
/// lobby is not ready, or -2 when there is no memory for the request.
pub fn lobby_api_send(
    c: &mut Cpu,
    api: u64,
    [kind, text]: WordPair,
    [callback, arg]: WordPair,
) -> R<u64> {
    const FRAME: u32 = 0x290;
    let at = |offset: u32| (api as u32).wrapping_add(offset);
    let state = c.lw(at(LOBBY_API_STATE_TAG)) as u32;
    if ![TAG_IDLE, TAG_AUTH, TAG_ACCT, TAG_SKEY].contains(&state) {
        return Ok(u64::MAX);
    }
    let request = call_wide(c, LOBBY_API_ADD_REQUEST, [api, kind, callback, arg])?;
    if request == 0 {
        return Ok(-2i64 as u64);
    }
    let send = |c: &mut Cpu, lent: u64| -> R<()> {
        if kind == sx(TAG_SNAP) {
            expect_snapshot(c, api as u32, lent as u32)?;
        }
        let connection = c.lw(at(LOBBY_API_ARIES));
        call_wide(c, PROTO_ARIES_SEND, [connection, kind, 0, lent, u64::MAX])?;
        Ok(())
    };
    if [TAG_AUTH, TAG_ACCT, TAG_PASS].map(sx).contains(&kind) {
        // The login record and the password are lent at their old offsets: the password to the
        // encryption, the record to the send.
        lend(c, FRAME, |c, sp| -> R<()> {
            login_record(c, api as u32, text as u32, sp)?.lend(c, sp);
            send(c, sx(sp))
        })?;
    } else {
        send(c, text)?;
    }
    Ok(c.lw((request as u32).wrapping_add(LOBBY_REQ_ID)))
}

/// `text` with the client's own fields and the password encrypted: with the server's key if it
/// sent one, else with the mask that came with the session. `sp` is the frame of the sender.
fn login_record(c: &mut Cpu, api: u32, text: u32, sp: u32) -> R<TagRecord> {
    const RECORD_SIZE: u32 = 0x200;
    const LENT_PASSWORD: u32 = RECORD_SIZE + 1;
    const PASSWORD_SIZE: u32 = 0x1f;
    /// Marks a password that was encrypted with the server's key.
    const KEY_MARK: u8 = b'~';
    let mut bytes = strnzcpy_value(c, RECORD_SIZE, text);
    bytes.pop();
    let mut record = TagRecord::Owned {
        bytes,
        limit: RECORD_SIZE as usize,
    };
    record.merge(c, api.wrapping_add(LOBBY_API_TAG_BUF));
    let password = record.string(c, b"PASS", PASSWORD_SIZE.into());
    let lent = sp.wrapping_add(LENT_PASSWORD);
    write_text(c, lent, &password);
    let key = sx(api.wrapping_add(LOBBY_API_SERVER_KEY));
    if c.lb(key as u32) == 0 {
        let mask = sx(api.wrapping_add(LOBBY_API_MASK));
        record.set_encoded(c, KEY_PASS, mask, sx(lent))?;
        let session = c.lw(api.wrapping_add(LOBBY_API_SESSION));
        record.set_number(c, KEY_MASK, session)?;
    } else {
        const KEY_SIZE: u64 = 0x10;
        const ROUNDS: u64 = 0x10;
        let key = [key, KEY_SIZE, ROUNDS];
        lobby_encrypt_string(c, lent, PASSWORD_SIZE as i32, lent, key)?;
        let marked = lent.wrapping_sub(1);
        c.sb(marked, KEY_MARK.into());
        record.set_string(c, KEY_PASS, sx(marked))?;
    }
    Ok(record)
}

/// A `snap` packet asks for a part of a ranking: empty the list that the entries will go to.
fn expect_snapshot(c: &mut Cpu, api: u32, text: u32) -> R<()> {
    const POP_HEAD: u32 = 0x003e_8d00;
    let channel = tag_field_find(c, text, KEY_CHAN);
    let list = tag_field_get_number(c, channel, 0) as u32;
    let hash_at = slot_base(api, list).wrapping_add(LOBBY_SLOT_HASH);
    if SNAPSHOT_LISTS.contains(&list) && c.lw(hash_at) != 0 {
        clear_list(c, hash_at, POP_HEAD)?;
    }
    c.sw(api.wrapping_add(LOBBY_API_SNAPSHOT_LIST), 0);
    let due = c.lw(api.wrapping_add(LOBBY_API_SNAPSHOTS)) as u32;
    c.sw(
        api.wrapping_add(LOBBY_API_SNAPSHOTS),
        sx(due.wrapping_add(1)),
    );
    Ok(())
}

/// The lists that hold parts of a ranking.
pub(crate) const SNAPSHOT_LISTS: std::ops::Range<u32> = 4..8;

/// Remove and free every entry of the list whose slot is at `slot`. `head` is the loop's poll.
pub(crate) fn clear_list(c: &mut Cpu, slot: u32, head: u32) -> R<()> {
    loop {
        let hash = c.lw(slot.wrapping_add(LOBBY_SLOT_HASH));
        let entry = call_wide(c, LOBBY_HASH_POP_ANY, [hash])?;
        if entry == 0 {
            return Ok(());
        }
        let list = c.lw(slot.wrapping_add(LOBBY_SLOT_LIST));
        poll(c, head);
        let data = call_wide(c, LOBBY_LIST_REMOVE, [list, entry])?;
        call_wide(c, LOBBY_MEM_FREE, [data])?;
    }
}

// --- LobbyApi_Ping. ----------------------------------------------------------------------------

/// `int LobbyApi_Ping(LobbyApi* api, const char* name, unsigned address, int time, Callback* callback, void* arg)`
/// (0x3e8dc0): ping `address`. The callback hears the result, after `time` ms at the latest.
/// Returns the request's id, or why there is none: -1 not connected, -2 no pinger, -3 too many
/// pings, -4 no memory.
pub fn lobby_api_ping(
    c: &mut Cpu,
    api: u64,
    name: u64,
    [address, time]: [u64; 2],
    [callback, arg]: [u64; 2],
) -> R<u64> {
    const RECORD_SIZE: u32 = 0x100;
    const MAX_PINGS: i64 = 64;
    let at = |offset: u32| (api as u32).wrapping_add(offset);
    let state = c.lw(at(LOBBY_API_STATE_TAG)) as u32;
    if ![TAG_CONN, TAG_IDLE, TAG_AUTH, TAG_ACCT].contains(&state) {
        return Ok(u64::MAX);
    }
    if c.lw(at(LOBBY_API_PING_CHAN)) == 0 {
        return Ok(-2i64 as u64);
    }
    if c.lw(at(LOBBY_API_PING_COUNT)) as i64 >= MAX_PINGS {
        return Ok(-3i64 as u64);
    }
    let args = [api, sx(TAG_PING), callback, arg];
    let request = call_wide(c, LOBBY_API_ADD_REQUEST, args)? as u32;
    if request == 0 {
        return Ok(-4i64 as u64);
    }
    let field = |offset: u32| request.wrapping_add(offset);
    c.sw(field(LOBBY_REQ_ADDRESS), address);
    let connection = c.lw(at(LOBBY_API_ARIES));
    let now = call_wide(c, PROTO_ARIES_TICK, [connection])?;
    let deadline = sx((now as u32).wrapping_add(time as u32));
    c.sw(field(LOBBY_REQ_DEADLINE), deadline);
    let mut kept = guest_text(c, name as u32);
    // The original left the last byte as it was: a longer name had no end.
    kept.truncate(LOBBY_REQ_NAME_SIZE as usize - 1);
    kept.resize(LOBBY_REQ_NAME_SIZE as usize, 0);
    for (byte, at) in kept.into_iter().zip(field(LOBBY_REQ_NAME)..) {
        c.sb(at, byte.into());
    }

    let mut record = TagRecord::new(RECORD_SIZE);
    record.set_string(c, KEY_NAME, name)?;
    record.set_address(c, KEY_ADDR, address)?;
    let pinger = c.lw(at(LOBBY_API_PING_CHAN));
    // The record, lent to the request whole (the rest of what is sent was old stack: zeros).
    lend(c, RECORD_SIZE, |c, sp| {
        (sp..sp + RECORD_SIZE).for_each(|at| c.sb(at, 0));
        record.lend(c, sp);
        let args = [pinger, address, sx(sp), RECORD_SIZE.into()];
        call_wide(c, PROTO_PING_REQUEST, args)
    })?;
    let count = c.lw(at(LOBBY_API_PING_COUNT)) as u32;
    c.sw(at(LOBBY_API_PING_COUNT), sx(count.wrapping_add(1)));
    Ok(c.lw(field(LOBBY_REQ_ID)))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_api_add_list_entry(c: &mut Cpu) {
    adapt(c, e_lobby_api_add_list_entry)
}

fn e_lobby_api_add_list_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_add_list_entry(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
    )?))
}

fn a_lobby_api_remove_list_entry(c: &mut Cpu) {
    adapt(c, e_lobby_api_remove_list_entry)
}

fn e_lobby_api_remove_list_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_remove_list_entry(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
    )?))
}

fn a_lobby_api_has_list_entry(c: &mut Cpu) {
    adapt(c, e_lobby_api_has_list_entry)
}

fn e_lobby_api_has_list_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_has_list_entry(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
    )?))
}

fn a_lobby_api_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [api, kind, text, callback, arg] = [
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    ];
    let r = lobby_api_send(c, api, [kind, text], [callback, arg]);
    done_u64(c, ra, r);
}

fn a_lobby_api_ping(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [api, name, address, time, callback, arg] = [0, 1, 2, 3, 4, 5].map(|n| arg64(c, n));
    let r = lobby_api_ping(c, api, name, [address, time], [callback, arg]);
    done_u64(c, ra, r);
}

fn a_lobby_api_get_record(c: &mut Cpu) {
    adapt(c, e_lobby_api_get_record)
}

fn e_lobby_api_get_record(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_get_record(c, a.w(0), a.d(1))))
}

fn a_lobby_api_cancel_request(c: &mut Cpu) {
    adapt(c, e_lobby_api_cancel_request)
}

fn e_lobby_api_cancel_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_cancel_request(c, a.w(0), a.d(1))))
}

fn a_lobby_api_status(c: &mut Cpu) {
    adapt(c, e_lobby_api_status)
}

fn e_lobby_api_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_status(c, a.w(0), a.d(1))))
}

fn a_lobby_api_get_event(c: &mut Cpu) {
    adapt(c, e_lobby_api_get_event)
}

fn e_lobby_api_get_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_api_get_event(c, a.w(0))))
}

fn a_lobby_api_debug_packet(c: &mut Cpu) {
    adapt(c, e_lobby_api_debug_packet)
}

fn e_lobby_api_debug_packet(c: &mut Cpu, a: &Args) -> Done {
    lobby_api_debug_packet(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// LobbyApi_CancelRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_api_cancel_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e8d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_api_cancel_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let v = lobby_api_cancel_request(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LobbyApi_DebugPacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_api_debug_packet(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e8fd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_api_debug_packet)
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
        let r = lobby_api_debug_packet(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LobbyApi_Send called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_api_send(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e8b10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_api_send)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let [api, kind, text, callback, arg] = [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
        ];
        let r = lobby_api_send(c, api, [kind, text], [callback, arg]);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_8778,
        a_lobby_api_add_list_entry,
        "LobbyApi_AddListEntry",
    ),
    (
        0x003e_8968,
        a_lobby_api_remove_list_entry,
        "LobbyApi_RemoveListEntry",
    ),
    (
        0x003e_8a28,
        a_lobby_api_has_list_entry,
        "LobbyApi_HasListEntry",
    ),
    (0x003e_8a70, a_lobby_api_get_record, "LobbyApi_GetRecord"),
    (0x003e_8b10, a_lobby_api_send, "LobbyApi_Send"),
    (
        0x003e_8d70,
        a_lobby_api_cancel_request,
        "LobbyApi_CancelRequest",
    ),
    (0x003e_8dc0, a_lobby_api_ping, "LobbyApi_Ping"),
    (0x003e_8f08, a_lobby_api_status, "LobbyApi_Status"),
    (0x003e_8fb8, a_lobby_api_get_event, "LobbyApi_GetEvent"),
    (
        0x003e_8fd0,
        a_lobby_api_debug_packet,
        "LobbyApi_DebugPacket",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyapi_4`).
    const GATE: u32 = DATA + 0x27f0;
    const MAGIC: u32 = 0x5e21_0010;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_HASH_FIND: u32 = 0x0;
    const CFG_HASH_ADD: u32 = 0x4;
    const CFG_ALLOC: u32 = 0x8;
    const CFG_LIST_ADD: u32 = 0xc;
    const CFG_LIST_REMOVE: u32 = 0x10;
    const CFG_PRINT_COUNT: u32 = 0x14;
    const JOURNAL: u32 = DATA + 0x10200;
    const JOURNAL_STRIDE: u32 = 0x40;

    const API: u32 = DATA + 0x20000;
    const PACKET: u32 = DATA + 0x21000;
    const RECORD: u32 = DATA + 0x22000;
    const STRINGS: u32 = DATA + 0x23000;
    const ALLOC: u32 = DATA + 0x24000;
    const LIST_BASE: u32 = DATA + 0x27000;
    const NODES: u32 = DATA + 0x28000;
    const PAYLOAD: u32 = DATA + 0x2a000;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn cfg(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(CFG + off, v);
    }

    fn cfgv(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn zero(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, 0);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn node_at(i: u32) -> u32 {
        NODES + 0x50 * i
    }

    fn build_queue(c: &mut Cpu, r: &mut Rng, ids: &[u32]) -> u32 {
        let n = ids.len() as u32;
        for i in 0..n {
            let base = node_at(i);
            fill(c, r, base, 0x44 / 4);
            put32(c, base + LOBBY_REQ_ID, ids[i as usize]);
            put32(c, base + LOBBY_REQ_ARG2, 0x1000 + i);
            let next = if i + 1 < n { node_at(i + 1) } else { 0 };
            put32(c, base + LOBBY_REQ_NEXT, next);
        }
        if n == 0 { 0 } else { node_at(0) }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated!(fake_003eec88, s14, f_003eec88__generated, |c| {
        let v = cfgv(c, CFG_HASH_FIND);
        answer(c, v);
    });
    gated!(fake_003eeb30, s14, f_003eeb30__generated, |c| {
        let v = cfgv(c, CFG_HASH_ADD);
        answer(c, v);
    });
    gated!(fake_003eed08, s14, f_003eed08__generated, |c| {
        answer(c, 0);
    });
    gated!(fake_003ee320, s14, f_003ee320__generated, |c| {
        let v = cfgv(c, CFG_LIST_ADD);
        answer(c, v);
    });
    gated!(fake_003ee480, s14, f_003ee480__generated, |c| {
        let v = cfgv(c, CFG_LIST_REMOVE);
        answer(c, v);
    });
    gated!(fake_002591e8, s06, f_002591e8__generated, |c| {
        let v = cfgv(c, CFG_ALLOC);
        answer(c, v);
    });
    gated!(fake_00259210, s06, f_00259210__generated, |c| {
        answer(c, 0);
    });
    gated!(fake_00416210, s15, f_00416210__generated, |c| {
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u32 as u8;
        let n = (c.g[A2][0] as u32).min(0x400);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        answer(c, dst);
    });
    gated!(fake_004166f4, s15, f_004166f4__generated, |c| {
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let mut i = 0u32;
        while i < 0x200 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
            i += 1;
        }
        answer(c, dst);
    });
    gated!(fake_003e76a8, s14, f_003e76a8__generated, |c| {
        let idx = c.bus.read32(CFG + CFG_PRINT_COUNT);
        c.bus.write32(CFG + CFG_PRINT_COUNT, idx.wrapping_add(1));
        let base = JOURNAL + (idx & 15) * JOURNAL_STRIDE;
        for i in 0..10u32 {
            c.bus.write32(base + 4 * i, 0);
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        c.bus.write32(base, a0);
        c.bus.write32(base + 4, a1);
        if a1 == FMT_HEADER {
            for (i, r) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.bus.write32(base + 8 + 4 * i as u32, c.g[r][0] as u32);
            }
            let sp = c.g[SP][0] as u32;
            let s0 = c.bus.read32(sp);
            let s8 = c.bus.read32(sp.wrapping_add(8));
            c.bus.write32(base + 0x20, s0);
            c.bus.write32(base + 0x24, s8);
        } else if a1 == FMT_TEXT {
            c.bus.write32(base + 8, c.g[A2][0] as u32);
        }
        answer(c, 0);
    });

    fn arm(c: &mut Cpu) {
        hook(0x003e_ec88, fake_003eec88);
        hook(0x003e_eb30, fake_003eeb30);
        hook(0x003e_ed08, fake_003eed08);
        hook(0x003e_e320, fake_003ee320);
        hook(0x003e_e480, fake_003ee480);
        hook(0x0025_91e8, fake_002591e8);
        hook(0x0025_9210, fake_00259210);
        hook(0x0041_6210, fake_00416210);
        hook(0x0041_66f4, fake_004166f4);
        hook(0x003e_76a8, fake_003e76a8);
        c.bus.write32(GATE, MAGIC);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x100u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x200u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = setup(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = setup(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! result_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- LobbyApi_AddListEntry. ----------------------------------------------------------------
    // Branches reached: kind >= 8 (8, -1, noncanonical high word); kinds 0..2 with empty and
    // non-empty slots (slot-null and range-fail paths); kind 3 empty slot, duplicate and success
    // (zeroed 0x138 record, strcpy, list+hash add); kinds 4..7 empty slot, duplicate and success
    // with aligned and unaligned record copies (all four combinations of source/destination
    // alignment). Event back edges are not made due.

    result_pair!(new_add_list_entry, a_lobby_api_add_list_entry);

    #[test]
    fn lobby_api_add_list_entry_boundary() {
        run(new_add_list_entry, 0x003e_8778, 180, &|c, r, seed| {
            let variant = seed % 18;
            zero(c, API, 0x580 / 4);
            fill(c, r, RECORD, 0x40);
            fill(c, r, ALLOC, 0xc0);
            put_cstr(c, STRINGS, b"entry_name_with_some_length");
            cfg(c, CFG_HASH_FIND, 0);
            cfg(c, CFG_HASH_ADD, 0);
            cfg(c, CFG_ALLOC, ALLOC);
            cfg(c, CFG_LIST_ADD, DATA + 0x25004);

            let (kind64, kind_low, hash_on, find, name, alloc) = match variant {
                0 => (0u64, 0u32, false, false, STRINGS, ALLOC),
                1 => (1, 1, true, false, STRINGS, ALLOC),
                2 => (2, 2, true, false, STRINGS, ALLOC),
                3 => (3, 3, false, false, STRINGS, ALLOC),
                4 => (3, 3, true, true, STRINGS, ALLOC),
                5 => (3, 3, true, false, STRINGS, ALLOC),
                6 => (3, 3, true, false, STRINGS, ALLOC + 4),
                7 => (4, 4, false, false, RECORD, ALLOC),
                8 => (4, 4, true, true, RECORD, ALLOC),
                9 => (4, 4, true, false, RECORD, ALLOC),
                10 => (5, 5, true, false, RECORD + 4, ALLOC),
                11 => (6, 6, true, false, RECORD, ALLOC + 4),
                12 => (7, 7, true, false, RECORD + 4, ALLOC + 4),
                13 => (8, 8, false, false, RECORD, ALLOC),
                14 => (u64::MAX, 7, true, false, RECORD, ALLOC),
                15 => ((1u64 << 32) | 3, 3, true, false, RECORD, ALLOC),
                16 => (7, 7, true, false, RECORD, ALLOC),
                _ => (3, 3, true, false, STRINGS, ALLOC + 4),
            };
            if kind_low < 8 && hash_on {
                let slot = slot_base(API, kind_low);
                put32(c, slot + LOBBY_SLOT_HASH, 0x0003_4000 + kind_low);
                put32(c, slot + LOBBY_SLOT_LIST, LIST_BASE + kind_low * 0x10);
            }
            if find {
                cfg(c, CFG_HASH_FIND, DATA + 0x2c000);
            }
            cfg(c, CFG_ALLOC, alloc);
            c.g[A0][0] = sx(API);
            c.g[A1][0] = kind64;
            c.g[A2][0] = sx(name);
        });
    }

    // --- LobbyApi_RemoveListEntry. -------------------------------------------------------------
    // Branches reached: index >= 8 (8, -1, noncanonical high word); slot without hash; index
    // 0..2 with a non-empty slot (range fail); kinds 3..7 with no hash, not-found (0) and found
    // (hash del, list remove, free, 1). Event back edges are not made due.

    result_pair!(new_remove_list_entry, a_lobby_api_remove_list_entry);

    #[test]
    fn lobby_api_remove_list_entry_boundary() {
        run(new_remove_list_entry, 0x003e_8968, 144, &|c, r, seed| {
            let variant = seed % 12;
            zero(c, API, 0x580 / 4);
            put_cstr(c, STRINGS, b"remove_me");
            let (index64, idx, hash_on, find) = match variant {
                0 => (8u64, 8u32, false, false),
                1 => (u64::MAX, 7, false, false),
                2 => (0, 0, false, false),
                3 => (2, 2, true, false),
                4 => (3, 3, false, false),
                5 => (3, 3, true, false),
                6 => (3, 3, true, true),
                7 => (4, 4, true, false),
                8 => (5, 5, true, true),
                9 => (6, 6, true, true),
                10 => (7, 7, true, true),
                _ => (7, 7, true, false),
            };
            let _ = r;
            if idx < 8 && hash_on {
                let slot = slot_base(API, idx);
                put32(c, slot + LOBBY_SLOT_HASH, 0x0003_5000 + idx);
                put32(c, slot + LOBBY_SLOT_LIST, LIST_BASE + idx * 0x10);
            }
            cfg(c, CFG_HASH_FIND, if find { DATA + 0x2c100 } else { 0 });
            cfg(c, CFG_LIST_REMOVE, DATA + 0x31000 + 4 * variant);
            c.g[A0][0] = sx(API);
            c.g[A1][0] = index64;
            c.g[A2][0] = sx(STRINGS);
        });
    }

    // --- LobbyApi_HasListEntry. ---------------------------------------------------------------
    // Branches reached: index >= 8 (8 and noncanonical high word); slot without hash; hash hit
    // (0 result), miss (nonzero including 0x80000000 -> 1), and empty slot for a valid index.

    result_pair!(new_has_list_entry, a_lobby_api_has_list_entry);

    #[test]
    fn lobby_api_has_list_entry_boundary() {
        run(new_has_list_entry, 0x003e_8a28, 144, &|c, _r, seed| {
            let variant = seed % 8;
            zero(c, API, 0x580 / 4);
            put_cstr(c, STRINGS, b"has_me");
            let (index64, idx, hash_on, find_v) = match variant {
                0 => (8u64, 8u32, false, 0u32),
                1 => ((1u64 << 32) | 2, 2, false, 0),
                2 => (0, 0, false, 0),
                3 => (3, 3, false, 0),
                4 => (3, 3, true, 0),
                5 => (4, 4, true, DATA + 0x2c200),
                6 => (5, 5, true, 0x8000_0000),
                _ => (7, 7, true, 0),
            };
            if idx < 8 && hash_on {
                let slot = slot_base(API, idx);
                put32(c, slot + LOBBY_SLOT_HASH, 0x0003_6000 + idx);
            }
            cfg(c, CFG_HASH_FIND, find_v);
            c.g[A0][0] = sx(API);
            c.g[A1][0] = index64;
            c.g[A2][0] = sx(STRINGS);
        });
    }

    // --- LobbyApi_GetRecord. ------------------------------------------------------------------
    // Branches reached: every tag (user, acct, pers, room, play valid/invalid, down set with
    // positive and negative byte/unset, unknown), plus a noncanonical high word on user and acct.

    result_pair!(new_get_record, a_lobby_api_get_record);

    #[test]
    fn lobby_api_get_record_boundary() {
        run_leaf(new_get_record, 0x003e_8a70, 96, &|c, r, seed| {
            let variant = seed % 12;
            zero(c, API, 0x400 / 4);
            fill(c, r, API + 0x100, 0xb0);
            let tag: u64 = match variant {
                0 => TAG_USER as u64,
                1 => TAG_ACCT as u64,
                2 => TAG_PERS as u64,
                3 => TAG_ROOM as u64,
                4 => {
                    put32(c, API + LOBBY_API_PLAY_VALID, 0);
                    TAG_PLAY as u64
                }
                5 => {
                    put32(c, API + LOBBY_API_PLAY_VALID, 0x1234);
                    TAG_PLAY as u64
                }
                6 => {
                    c.bus.write8(API + LOBBY_API_DOWN_RECORD, 0);
                    TAG_DOWN as u64
                }
                7 => {
                    c.bus.write8(API + LOBBY_API_DOWN_RECORD, 1);
                    TAG_DOWN as u64
                }
                8 => {
                    c.bus.write8(API + LOBBY_API_DOWN_RECORD, 0x80);
                    TAG_DOWN as u64
                }
                9 => 0x7878_7878,
                10 => (1u64 << 32) | TAG_USER as u64,
                _ => 0xffff_ffff_0000_0000u64 | TAG_ACCT as u64,
            };
            c.g[A0][0] = sx(API);
            c.g[A1][0] = tag;
        });
    }

    // --- LobbyApi_CancelRequest. --------------------------------------------------------------
    // Branches reached: empty queue; single node match/miss; head/middle/tail match; match-all
    // (id -1); no match on a noncanonical high word; repeated matching ids; node id -1 with a
    // noncanonical 32-bit query (no match), and multi-node walks.

    result_pair!(new_cancel_request, a_lobby_api_cancel_request);

    #[test]
    fn lobby_api_cancel_request_boundary() {
        run_leaf(new_cancel_request, 0x003e_8d70, 100, &|c, r, seed| {
            let variant = seed % 10;
            zero(c, API, 0x580 / 4);
            let (head, query) = match variant {
                0 => (build_queue(c, r, &[]), 1u64),
                1 => (build_queue(c, r, &[1]), 1),
                2 => (build_queue(c, r, &[1]), 2),
                3 => (build_queue(c, r, &[5, 6, 7]), 6),
                4 => (build_queue(c, r, &[5, 6, 7]), 5),
                5 => (build_queue(c, r, &[5, 6, 7]), 7),
                6 => (build_queue(c, r, &[5, 6, 7]), u64::MAX),
                7 => (build_queue(c, r, &[5, 6, 7]), (1u64 << 32) | 6),
                8 => (build_queue(c, r, &[4, 4]), 4),
                _ => (build_queue(c, r, &[0xffff_ffff]), 0x0000_0000_ffff_ffff),
            };
            put32(c, API + LOBBY_API_REQUESTS, head);
            c.g[A0][0] = sx(API);
            c.g[A1][0] = query;
        });
    }

    // --- LobbyApi_Status. ---------------------------------------------------------------------
    // Branches reached: every tag; 'inat' with extn zero, locl zero, equal nonzero values, two
    // differing values (including sign-bit-heavy words), plus unknown and noncanonical high word.

    result_pair!(new_status, a_lobby_api_status);

    #[test]
    fn lobby_api_status_boundary() {
        run_leaf(new_status, 0x003e_8f08, 120, &|c, r, seed| {
            let variant = seed % 14;
            fill(c, r, API, 0x580 / 4);
            let tag: u64 = match variant {
                0 => TAG_STAT as u64,
                1 => TAG_RFLG as u64,
                2 => TAG_EXTN as u64,
                3 => TAG_LOCL as u64,
                4 => {
                    put32(c, API + LOBBY_API_EXTN, 0);
                    put32(c, API + LOBBY_API_LOCL, 0x1234);
                    TAG_INAT as u64
                }
                5 => {
                    put32(c, API + LOBBY_API_EXTN, 0x1234);
                    put32(c, API + LOBBY_API_LOCL, 0);
                    TAG_INAT as u64
                }
                6 => {
                    put32(c, API + LOBBY_API_EXTN, 0x55aa);
                    put32(c, API + LOBBY_API_LOCL, 0x55aa);
                    TAG_INAT as u64
                }
                7 => {
                    put32(c, API + LOBBY_API_EXTN, 0x55aa);
                    put32(c, API + LOBBY_API_LOCL, 0x55ab);
                    TAG_INAT as u64
                }
                8 => {
                    put32(c, API + LOBBY_API_EXTN, 0x8000_0000);
                    put32(c, API + LOBBY_API_LOCL, 0x8000_0000);
                    TAG_INAT as u64
                }
                9 => TAG_MORE as u64,
                10 => TAG_SLOT as u64,
                11 => 0x6e6f_7065,
                12 => (1u64 << 32) | TAG_STAT as u64,
                _ => {
                    put32(c, API + LOBBY_API_EXTN, 0x8000_0000);
                    put32(c, API + LOBBY_API_LOCL, 1);
                    TAG_INAT as u64
                }
            };
            c.g[A0][0] = sx(API);
            c.g[A1][0] = tag;
        });
    }

    // --- LobbyApi_GetEvent. -------------------------------------------------------------------
    // Branches reached: zero word, one-bit words (low and high bit), multi-bit words, all ones
    // and 0xdeadbeef; the stored remainder word and the returned bit are both compared.

    result_pair!(new_get_event, a_lobby_api_get_event);

    #[test]
    fn lobby_api_get_event_boundary() {
        run_leaf(new_get_event, 0x003e_8fb8, 96, &|c, _r, seed| {
            let words: [u32; 12] = [
                0,
                1,
                2,
                3,
                4,
                0x10,
                0x8000_0000,
                0x8000_0001,
                0xffff_ffff,
                0xdead_beef,
                0x7fff_ffff,
                0x0001_0000,
            ];
            zero(c, API, 0x20 / 4);
            put32(c, API + LOBBY_API_EVENTS, words[(seed % 12) as usize]);
            c.g[A0][0] = sx(API);
        });
    }

    // --- LobbyApi_DebugPacket. ----------------------------------------------------------------
    // Branches reached: tagged and untagged (tag -1); kind -1 -> conn, 0xfefefefe -> disc, kind 0
    // -> ----, other untagged -> ----; empty payload, DEL first (empty), control after text,
    // tab/LF/CR text, 240 vs 241 vs 250 chars (text/long), DEL mid-text, high-bit mid-text
    // (control), control first (empty). The fake journals the header call's t0..t3 and stack
    // words, and the text line's payload pointer, so those arguments are compared too.

    result_pair!(new_debug_packet, a_lobby_api_debug_packet);

    #[test]
    fn lobby_api_debug_packet_boundary() {
        run(new_debug_packet, 0x003e_8fd0, 256, &|c, r, seed| {
            let variant = seed % 16;
            let _ = r;
            zero(c, API, 0x40 / 4);
            zero(c, PACKET, 0x20 / 4);
            zero(c, PAYLOAD, 0x80);
            let (tag, kind, payload): (u32, u32, Vec<u8>) = match variant {
                0 => (0x4142_4344, 0x4546_4748, b"hello".to_vec()),
                1 => (0x0102_0304, 0x0506_0708, b"".to_vec()),
                2 => (0x4142_4344, 0, b"abc".to_vec()),
                3 => (0xffff_ffff, 0xffff_ffff, b"conn".to_vec()),
                4 => (0xffff_ffff, 0xfefe_fefe, b"disc".to_vec()),
                5 => (0xffff_ffff, 0x1234_5678, b"----".to_vec()),
                6 => (0xffff_ffff, 0, b"zero".to_vec()),
                7 => (0x4142_4344, 0x4b4b_4b4b, {
                    let mut v = vec![0x7f];
                    v.extend_from_slice(b"abc");
                    v
                }),
                8 => (0x4142_4344, 0x4b4b_4b4b, b"a\x01rest".to_vec()),
                9 => (0x4142_4344, 0x4b4b_4b4b, b"a\tb\nc\rd".to_vec()),
                10 => (0x4142_4344, 0x4b4b_4b4b, vec![b'a'; 241]),
                11 => (0x4142_4344, 0x4b4b_4b4b, vec![b'a'; 240]),
                12 => (0x4142_4344, 0x4b4b_4b4b, {
                    let mut v = b"ab".to_vec();
                    v.push(0x7f);
                    v.extend_from_slice(b"cd");
                    v
                }),
                13 => (0x4142_4344, 0x4b4b_4b4b, {
                    let mut v = b"ab".to_vec();
                    v.push(0x80);
                    v.extend_from_slice(b"cd");
                    v
                }),
                14 => (0x4142_4344, 0x4b4b_4b4b, b"\x01abc".to_vec()),
                _ => (0x4142_4344, 0x4b4b_4b4b, vec![b'a'; 250]),
            };
            put32(c, PACKET + 4, tag);
            put32(c, PACKET + 8, kind);
            put32(c, PACKET + 0xc, PAYLOAD);
            for (i, b) in payload.iter().enumerate() {
                c.bus.write8(PAYLOAD + i as u32, *b);
            }
            c.g[A0][0] = sx(API);
            c.g[A1][0] = sx(PACKET);
        });
    }
}

#[cfg(test)]
mod send_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::lobby_fakes::*;

    const API: u32 = LOBBY;
    const REQUEST: u32 = OBJECT;

    const LOGIN: &[u8] = b"NAME=mac PASS=\"open sesame\" MAC=$0011";
    const PLAIN: &[u8] = b"CHAN=5 START=1";

    fn send(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        crate::tags::tests::write_tag_tables(c);
        for (at, name) in [
            (KEY_PASS as u32, "PASS"),
            (KEY_MASK as u32, "MASK"),
            (KEY_CHAN, "CHAN"),
            (0x004a_4888, ""),
            (0x004a_4a88, "ID"),
        ] {
            crate::difftest::put_c_str(c, at, name);
        }
        let hex = b"0123456789ABCDEF";
        for i in 0..256 {
            c.bus.write8(0x0049_5fc0 + i, hex[(i >> 4) as usize]);
            c.bus.write8(0x0049_60c0 + i, hex[(i & 15) as usize]);
        }
        const KINDS: [u32; 8] = [
            TAG_AUTH, TAG_ACCT, TAG_PASS, TAG_SNAP, TAG_USER, TAG_AUTH, TAG_SNAP, TAG_PASS,
        ];
        const STATES: [u32; 4] = [TAG_IDLE, TAG_AUTH, TAG_ACCT, TAG_SKEY];
        // The request's text, with bytes behind the password that the original finds zeroed.
        clear_stack(c);
        let kind = KINDS[seed as usize % 8];
        let state = match seed / 8 {
            4 => [TAG_CONN, 0, tag(b"offl"), tag(b"rdir")][seed as usize % 4],
            n => STATES[n as usize % 4],
        };
        put(c, API, &[(LOBBY_API_STATE_TAG, state)]);
        if seed / 8 == 5 {
            s.always(ADD_REQUEST, 0);
        } else {
            s.always(ADD_REQUEST, pointer(r, REQUEST));
        }
        // Encrypted with the server's key, or with the mask.
        let key = if seed / 8 % 2 == 0 { 0 } else { 0x5a };
        c.bus.write8(API + LOBBY_API_SERVER_KEY, key);
        put_text(
            c,
            API + LOBBY_API_MASK,
            [&b"0123456789"[..], b""][seed as usize / 16 % 2],
        );
        // Our own fields end at one that starts with `=` or `:`.
        let own: [&[u8]; 5] = [
            b"VERS=ssx3\nMAC=$aabb\n",
            b"",
            b"SKU=PS2",
            b" 0DAY=1\n=VERS=x",
            b"SKU=PS2\n:VERS=y",
        ];
        put_text(c, API + LOBBY_API_TAG_BUF, own[seed as usize % 5]);
        let login: Vec<u8> = match seed / 8 % 3 {
            0 => LOGIN.to_vec(),
            1 => [b"PASS=", &letters(0x28)[..], b" NAME=zoe"].concat(),
            // Just short of the record's size, and past it.
            _ => [
                b"NAME=",
                &letters([0x1f0, 0x220][seed as usize / 24 % 2])[..],
            ]
            .concat(),
        };
        let snapshot: &[u8] =
            [PLAIN, b"CHAN=3", b"CHAN=7", b"START=1", b"CHAN=8"][seed as usize / 4 % 5];
        let body = match kind {
            TAG_SNAP => snapshot,
            TAG_USER => PLAIN,
            _ => &login,
        };
        let body = text(c, 0, &fields(body));
        for list in SNAPSHOT_LISTS {
            let hash = if seed == 51 {
                0
            } else {
                0x4440_0000 + (list << 16)
            };
            let slot = LOBBY_API_TABLES + list * LOBBY_SLOT_SIZE;
            put(
                c,
                API,
                &[(slot, hash), (slot + LOBBY_SLOT_LIST, 0x5555_0000 + list)],
            );
        }
        s.answers(HASH_POP, &[rand64(r) | 1, rand64(r) | 1, 0]);
        let kind = if seed % 16 == 13 {
            rand64(r) << 32 | u64::from(kind)
        } else {
            sx(kind)
        };
        args(c, &[pointer(r, API), kind, sx(body), rand64(r), rand64(r)]);
    }

    #[test]
    fn lobby_api_send_boundary() {
        const EMPTIED: &[u32] = &[
            ADD_REQUEST,
            HASH_POP,
            LIST_REMOVE,
            MEM_FREE,
            HASH_POP,
            LIST_REMOVE,
            MEM_FREE,
            HASH_POP,
            SEND,
        ];
        check(Row {
            entry: 0x003e_8b10,
            table: TYPED,
            seeds: 96,
            fixture: send,
            exits: &[
                (&[], Some(u64::MAX)),
                (&[ADD_REQUEST], Some(-2i64 as u64)),
                (&[ADD_REQUEST, SEND], None),
                (EMPTIED, None),
            ],
        });
    }

    fn ping(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const STATES: [u32; 4] = [TAG_CONN, TAG_IDLE, TAG_AUTH, TAG_ACCT];
        // The record is sent whole, and the original leaves the stack behind its text.
        clear_stack(c);
        let case = seed / 4;
        let state = if case == 1 {
            TAG_SKEY
        } else {
            STATES[seed as usize % 4]
        };
        let count = match case {
            2 => pick(r, &[64, 65, 0x7fff_ffff]),
            _ => pick(r, &[0, 63, u32::MAX, 0x8001_2345]),
        };
        let words = [
            (LOBBY_API_STATE_TAG, state),
            (
                LOBBY_API_PING_CHAN,
                if case == 3 {
                    0
                } else {
                    r.next_u32() << 16 | 0x1_0000
                },
            ),
            (LOBBY_API_PING_COUNT, count),
        ];
        put(c, API, &words);
        let request = if case == 4 { 0 } else { pointer(r, REQUEST) };
        s.always(ADD_REQUEST, request);
        // The end of the name, which only the port writes.
        c.bus.write8(REQUEST + LOBBY_REQ_NAME + 0x1f, 0);
        // Just within the packet, just past it, and far past it.
        let long = [0xe0, 0xfc, 0x120].map(letters);
        let names: [&[u8]; 7] = [
            b"mac",
            b"",
            b"thirty letters and not one mor",
            b"a b=c",
            &long[0],
            &long[1],
            &long[2],
        ];
        let name = text(c, 0, names[seed as usize % 7]);
        let words = [
            pointer(r, API),
            sx(name),
            sx(r.next_u32()),
            rand64(r),
            rand64(r),
            rand64(r),
        ];
        args(c, &words);
    }

    const PING_ROW: Row = Row {
        entry: 0x003e_8dc0,
        table: TYPED,
        seeds: 40,
        fixture: ping,
        exits: &[
            (&[], Some(u64::MAX)),
            (&[], Some(-2i64 as u64)),
            (&[], Some(-3i64 as u64)),
            (&[ADD_REQUEST], Some(-4i64 as u64)),
            (&[ADD_REQUEST, TICK, PING_REQUEST], None),
        ],
    };

    #[test]
    fn lobby_api_ping_boundary() {
        check(PING_ROW);
    }

    /// The request keeps the start of a long name, with its end.
    #[test]
    fn lobby_api_ping_ends_a_long_name() {
        fn long(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            ping(c, r, s, 0);
            text(c, 0, &letters(0x1e + seed as usize));
            c.bus.write32(REQUEST + LOBBY_REQ_NAME + 0x1c, 0xffff_ffff);
            c.bus.write32(REQUEST + LOBBY_REQ_NAME + 0x20, 0xffff_ffff);
        }
        let row = Row {
            fixture: long,
            ..PING_ROW
        };
        for seed in 0..4 {
            let (_, mut c) = alone(row, seed);
            let kept = guest_text(&mut c, REQUEST + LOBBY_REQ_NAME);
            assert_eq!(kept, letters(0x1f.min(0x1e + seed as usize)));
            assert_eq!(c.bus.read32(REQUEST + LOBBY_REQ_NAME + 0x20), 0xffff_ffff);
        }
    }

    /// What follows the text in the packet is zeros, whatever the stack held.
    #[test]
    fn lobby_api_ping_sends_no_old_stack() {
        fn dirty(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            ping(c, r, s, seed);
            dirty_stack(c);
            crate::tags::data::lobby_data(c);
        }
        let row = Row {
            fixture: dirty,
            ..PING_ROW
        };
        let (outcome, _) = alone(row, 0);
        let sent = &outcome.calls[2].lent[0];
        let end = sent.iter().position(|&byte| byte == 0).expect("an end");
        assert!(sent.starts_with(b"NAME=mac"));
        assert!(sent[end..].iter().all(|&byte| byte == 0));
    }
}
