//! `lobbyapi_4` (dirtysock, `src/dirtysock/lobby.cpp`): the lobby list-entry helpers, the record
//! and status getters, the request-cancel walk, the event pop and the packet debug printer,
//! native (cluster n21, list `list-n21-dirtysock-lobbyapi-4`).
//!
//! The `LobbyApi` object, its list slots (`+0x310`, 8 slots of `0x14` bytes) and request queue
//! (`+0x53c`) stay in guest RAM at their addresses and layouts, reached through the named
//! offsets below. Calls to every other function stay `gcall`/`call_full` by address (same-unit
//! calls included) so the call logs match the old bodies'; whole 64-bit register lanes are
//! forwarded where the old bodies forward them and the callee's whole `v0` is kept where it is
//! passed on.
//!
//! `LobbyApi_DebugPacket` stages the two stack varargs (`sp+0` and `sp+8`) of the header call to
//! `LobbyApi_DebugPrintf` in a typed-filled scratch frame of the old size (`0x40`), lent to that
//! one call.
//!
//! `LobbyApi_Ping` builds its `{name, addr}` tag record as an owned `TagRecord` and lends it to
//! the one `ProtoPingRequest` call (the ping channel keeps the pointer until the send). In
//! `LobbyApi_Send` the packet record is a lent `0x290`-byte frame of the old size: the typed tag
//! cores (`tag_field_merge`, `TagRecord::guest` writers, the field readers and the cipher) fill it
//! in place and the one `ProtoAriesSend` reads it (the transport keeps the pointer). The record
//! is not an owned value because `TagFieldMerge` has no owned-record core yet.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register
//! saves (apart from the `LobbyApi_DebugPacket` stack arguments), event delivery timing (native
//! code charges no cycles; structured loop checks remain at the old heads), stale argument
//! registers left for callees that ignore them, and dead `v0` leftovers of void functions apart
//! from `LobbyApi_DebugPacket`'s last `DebugPrintf` result. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::lobbyutil_5::lobby_encrypt_string;
use crate::tags::{tag_field_find, TagRecord};
use crate::tags_2::tag_field_merge;
use crate::tags_3::{tag_field_get_number, tag_field_get_string};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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
const STRNCPY: u32 = 0x0041_6ce0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `LobbyApi` fields used here.
#[cfg(all(test, feature = "ee-reference"))]
const LOBBY_API_ARIES: u32 = 0x00;
const LOBBY_API_PING_CHAN: u32 = 0x04;
const LOBBY_API_EVENTS: u32 = 0x08;
const LOBBY_API_KEY: u32 = 0x24;
const LOBBY_API_PASS_NUMBER: u32 = 0x4b8;
const LOBBY_API_PASS_CODE: u32 = 0x4bc;
const LOBBY_API_CONNECT_WORD: u32 = 0x50c;
const LOBBY_API_PING_COUNT: u32 = 0x540;
const LOBBY_API_TAG_BUF: u32 = 0x34;
const LOBBY_PINGREQ_ADDR: u32 = 0x08;
const LOBBY_PINGREQ_DEADLINE: u32 = 0x0c;
const LOBBY_PINGREQ_NAME: u32 = 0x18;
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
const LOBBY_REQ_ARG2: u32 = 0x38;
const LOBBY_REQ_NEXT: u32 = 0x40;

/// Allocation sizes and the ranked record's copy size.
const LOBBY_NAME_RECORD_SIZE: u32 = 0x138;
const LOBBY_RANKED_RECORD_SIZE: u32 = 0xa8;

/// Four-character tags and debug formats.
const TAG_STAT: u32 = 0x7374_6174;
const STATE_IDLE: u32 = 0x6964_6c65;
const STATE_AUTH: u32 = 0x6175_7468;
const STATE_ACCT: u32 = 0x6163_6374;
const STATE_CONN: u32 = 0x636f_6e6e;
const STATE_SKEY: u32 = 0x736b_6579;
const TAG_PING: u64 = 0x7069_6e67;
const TAG_SNAP: u64 = 0x736e_6170;
const TAG_PASS: u32 = 0x7061_7373;
/// Lobby string table (page `0x4a0000`): the packet's name key, password key (`0x4a48d8`), default
/// name, pass-number key, and the snapshot slot key.
const KEY_NAME: u32 = 0x004a_4880;
const KEY_ADDRESS: u32 = 0x004a_4890;
const KEY_PASS: u32 = 0x004a_48d8;
const DEFAULT_NAME: u32 = 0x004a_4888;
const KEY_PASS_NUMBER: u32 = 0x004a_48e0;
const KEY_SLOT: u32 = 0x004a_48e8;
const TAG_RFLG: u32 = 0x7266_6c67;
const TAG_EXTN: u32 = 0x6578_746e;
const TAG_LOCL: u32 = 0x6c6f_636c;
const TAG_INAT: u32 = 0x696e_6174;
const TAG_MORE: u32 = 0x6d6f_7265;
const TAG_SLOT: u32 = 0x736c_6f74;
const TAG_USER: u32 = 0x7573_6572;
const TAG_ACCT: u32 = 0x6163_6374;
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success only (the
/// old prologue/epilogue pair leaves the frame down when a callee unwinds).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `target` with all eight whole 64-bit register arguments and return the whole `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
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
    with_stack(c, 0x40, |c, local| {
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
        c.sw(local, shifted_byte(kind_w, 8));
        c.sw(local.wrapping_add(8), kind);
        call_full(
            c,
            LOBBY_API_DEBUG_PRINTF,
            [sx(api), FMT_HEADER as u64, a2, a3, t0, t1, t2, t3],
        )?;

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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_api_add_list_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_add_list_entry(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_lobby_api_remove_list_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_remove_list_entry(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_lobby_api_has_list_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_has_list_entry(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_lobby_api_get_record(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_api_get_record(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_api_cancel_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_api_cancel_request(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_api_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_api_status(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_api_get_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_api_get_event(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_api_debug_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_debug_packet(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

// --- LobbyApi_Send. ----------------------------------------------------------------------------

/// `int LobbyApi_Send(api, tag, packet, a3, t0)` (0x3e8b10): in state `'idle'`, `'auth'`,
/// `'acct'` or `'skey'` (else -1) queue a request for `tag` (`a3`, `t0`; -2 when it cannot be
/// queued) and send `packet` as `tag` over the connection. For `'auth'`, `'acct'` and `'pass'`
/// the packet is first rebuilt in a lent `0x290`-byte frame: the caller's text, merged with the
/// login tag buffer, plus the password (the stored key empty: the pass code encoded under the
/// default key and the pass number; else the password field decoded, tagged `~` and encrypted
/// with the stored key); a `'snap'` packet (sent as it is) empties the slot its `'slot'` number
/// selects (4-7) and counts a reconnect (`+0x50c`, clearing `+0x508`). Returns the request's id.
pub fn lobby_api_send(c: &mut Cpu, api: u64, tag: u64, packet: u64, a3: u64, t0: u64) -> R<u64> {
    let api32 = api as u32;
    let state = rd32(c, api32.wrapping_add(LOBBY_API_STATE_TAG));
    if !matches!(state, STATE_IDLE | STATE_AUTH | STATE_ACCT | STATE_SKEY) {
        return Ok(u64::MAX);
    }
    let request = call_full(c, LOBBY_API_ADD_REQUEST, [api, tag, a3, t0, 0, 0, 0, 0])?;
    if request == 0 {
        return Ok(sx(0xffff_fffe));
    }
    let tag_word = tag as u32;
    // The old body compares the whole lane against `'auth'`, `'acct'` and `'pass'` (the
    // sign-extended 32-bit constants; a noncanonical lane never matches).
    let rebuilt =
        tag == u64::from(tag_word) && matches!(tag_word, STATE_AUTH | STATE_ACCT | TAG_PASS);
    if !rebuilt {
        // `'snap'` empties the slot its `'slot'` number selects, looked up in the caller's packet.
        reconnect_slot(c, api32, tag, packet as u32)?;
        let aries = rd32(c, api32);
        call_full(
            c,
            PROTO_ARIES_SEND,
            [sx(aries), tag, 0, packet, u64::MAX, 0, 0, 0],
        )?;
        return Ok(sx(rd32(c, request as u32)));
    }
    with_stack(c, 0x290, |c, frame| {
        build_packet(c, api32, packet, frame)?;
        let aries = rd32(c, api32);
        call_full(
            c,
            PROTO_ARIES_SEND,
            [sx(aries), tag, 0, sx(frame), u64::MAX, 0, 0, 0],
        )
    })?;
    Ok(sx(rd32(c, request as u32)))
}

/// Rebuild the `'auth'`/`'acct'`/`'snap'` packet at `frame` (`0x200` bytes of record, the password
/// at `+0x201`).
fn build_packet(c: &mut Cpu, api: u32, packet: u64, frame: u32) -> R<()> {
    let mut record = TagRecord::guest(sx(frame), 0x200);
    let copy = crate::tags::strnzcpy_value(c, 0x200, packet as u32);
    for (i, &byte) in copy.iter().enumerate() {
        c.sb(frame.wrapping_add(i as u32), byte.into());
    }
    tag_field_merge(c, sx(frame), 0x200, sx(api.wrapping_add(LOBBY_API_TAG_BUF)))?;
    let field = tag_field_find(c, frame, KEY_PASS);
    let password = frame.wrapping_add(0x201);
    tag_field_get_string(c, field, password, 0x1f, DEFAULT_NAME)?;
    if c.lb(api.wrapping_add(LOBBY_API_KEY)) == 0 {
        record.set_encoded(
            c,
            sx(KEY_PASS),
            sx(api.wrapping_add(LOBBY_API_PASS_CODE)),
            sx(password),
        )?;
        let number = rd32(c, api.wrapping_add(LOBBY_API_PASS_NUMBER));
        record.set_number(c, sx(KEY_PASS_NUMBER), sx(number))?;
    } else {
        c.sb(frame.wrapping_add(0x200), 0x7e);
        lobby_encrypt_string(
            c,
            password,
            0x1f,
            password,
            api.wrapping_add(LOBBY_API_KEY),
            0x10,
            0x10,
        )?;
        record.set_string(c, sx(KEY_PASS), sx(frame.wrapping_add(0x200)))?;
    }
    Ok(())
}

/// A `'snap'` packet empties the slot (4-7) its `'slot'` number names and counts a reconnect.
fn reconnect_slot(c: &mut Cpu, api: u32, tag: u64, packet: u32) -> R<()> {
    if tag != TAG_SNAP {
        return Ok(());
    }
    let field = tag_field_find(c, packet, KEY_SLOT);
    let number = tag_field_get_number(c, field, 0);
    if number.wrapping_sub(4) < 4 {
        let n = number as u32;
        let hash_at = slot_base(api, 0).wrapping_add(n.wrapping_mul(LOBBY_SLOT_SIZE));
        if rd32(c, hash_at) != 0 {
            let list_at = api
                .wrapping_add(LOBBY_API_TABLES2)
                .wrapping_add(n.wrapping_mul(LOBBY_SLOT_SIZE));
            loop {
                let hash = rd32(c, hash_at);
                let popped = call_u32(c, LOBBY_HASH_POP_ANY, &[hash])?;
                if popped == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003e_8d00);
                }
                let list = rd32(c, list_at);
                let removed =
                    call_full(c, LOBBY_LIST_REMOVE, [sx(list), popped, 0, 0, 0, 0, 0, 0])?;
                call_full(c, LOBBY_MEM_FREE, [removed, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }
    let word = rd32(c, api.wrapping_add(LOBBY_API_CONNECT_WORD));
    wr32(c, api.wrapping_add(0x508), 0);
    wr32(
        c,
        api.wrapping_add(LOBBY_API_CONNECT_WORD),
        word.wrapping_add(1),
    );
    Ok(())
}

// --- LobbyApi_Ping. ----------------------------------------------------------------------------

/// `int LobbyApi_Ping(api, name, addr, timeout, t0, t1)` (0x3e8dc0): in state `'conn'`,
/// `'idle'`, `'auth'` or `'acct'` (else -1), with a ping channel (else -2) and fewer than 64
/// pings queued (else -3): queue a `'ping'` request (`t0`, `t1`; -4 when that fails) holding
/// `addr`, the deadline `ProtoAriesTick + timeout` and `name`, send a ping to `addr` carrying
/// `name` and `addr` as tag fields, and count it. Returns the request's id.
///
/// Boundary: the tag record is an owned value lent in the frame to the one `ProtoPingRequest`.
pub fn lobby_api_ping(
    c: &mut Cpu,
    api: u64,
    name: u64,
    addr: u64,
    timeout: u64,
    t0: u64,
    t1: u64,
) -> R<u64> {
    let api32 = api as u32;
    let state = rd32(c, api32.wrapping_add(LOBBY_API_STATE_TAG));
    if !matches!(state, STATE_CONN | STATE_IDLE | STATE_AUTH | STATE_ACCT) {
        return Ok(u64::MAX);
    }
    let channel = rd32(c, api32.wrapping_add(LOBBY_API_PING_CHAN));
    if channel == 0 {
        return Ok(sx(0xffff_fffe));
    }
    if (rd32(c, api32.wrapping_add(LOBBY_API_PING_COUNT)) as i32) >= 64 {
        return Ok(sx(0xffff_fffd));
    }
    let request = call_full(
        c,
        LOBBY_API_ADD_REQUEST,
        [api, TAG_PING, t0, t1, 0, 0, 0, 0],
    )?;
    if request == 0 {
        return Ok(sx(0xffff_fffc));
    }
    let request = request as u32;
    wr32(c, request.wrapping_add(LOBBY_PINGREQ_ADDR), addr as u32);
    let aries = rd32(c, api32);
    let tick = call_u32(c, PROTO_ARIES_TICK, &[aries])?;
    wr32(
        c,
        request.wrapping_add(LOBBY_PINGREQ_DEADLINE),
        (tick as u32).wrapping_add(timeout as u32),
    );
    call_full(
        c,
        STRNCPY,
        [
            sx(request.wrapping_add(LOBBY_PINGREQ_NAME)),
            name,
            0x1f,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let mut record = TagRecord::new(0x100);
    record.set_string(c, sx(KEY_NAME), name)?;
    record.set_address(c, sx(KEY_ADDRESS), addr)?;
    with_stack(c, 0x100, |c, buf| {
        record.lend(c, buf);
        call_full(
            c,
            PROTO_PING_REQUEST,
            [sx(channel), addr, sx(buf), 0x100, 0, 0, 0, 0],
        )
    })?;
    let count = rd32(c, api32.wrapping_add(LOBBY_API_PING_COUNT));
    wr32(
        c,
        api32.wrapping_add(LOBBY_API_PING_COUNT),
        count.wrapping_add(1),
    );
    Ok(sx(rd32(c, request)))
}

fn a_lobby_api_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_send(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_lobby_api_ping(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_ping(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64(c, ra, r);
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_8b10, a_lobby_api_send, "LobbyApi_Send"),
    (0x003e_8dc0, a_lobby_api_ping, "LobbyApi_Ping"),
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
    (
        0x003e_8d70,
        a_lobby_api_cancel_request,
        "LobbyApi_CancelRequest",
    ),
    (0x003e_8f08, a_lobby_api_status, "LobbyApi_Status"),
    (0x003e_8fb8, a_lobby_api_get_event, "LobbyApi_GetEvent"),
    (
        0x003e_8fd0,
        a_lobby_api_debug_packet,
        "LobbyApi_DebugPacket",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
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
        if n == 0 {
            0
        } else {
            node_at(0)
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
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

    // The producers the typed Send/Ping call as cores: the old side runs them folded (their
    // subtree is hidden), the typed side's inner `TagFieldSetRaw`/`TagFieldFind` calls are
    // dropped by `send_map`.
    macro_rules! fold_fake {
        ($name:ident, $shard:ident, $gen:ident) => {
            gated!($name, $shard, $gen, |c| {
                fakes::fold(c, ssx3_ee::$shard::$gen);
            });
        };
    }
    fold_fake!(fake_003ebb60, s14, f_003ebb60__generated);
    fold_fake!(fake_003ecb00, s14, f_003ecb00__generated);
    fold_fake!(fake_003ec6d0, s14, f_003ec6d0__generated);
    fold_fake!(fake_003ebe40, s14, f_003ebe40__generated);
    fold_fake!(fake_003ec180, s14, f_003ec180__generated);
    fold_fake!(fake_003ebfc8, s14, f_003ebfc8__generated);
    fold_fake!(fake_003eb6d8, s14, f_003eb6d8__generated);
    fold_fake!(fake_003ecff8, s14, f_003ecff8__generated);
    fold_fake!(fake_003ed378, s14, f_003ed378__generated);
    fold_fake!(fake_003f35d0, s14, f_003f35d0__generated);
    gated!(fake_00416ce0, s15, f_00416ce0__generated, |c| {
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        for i in 0..0x1fu32 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
        }
        answer(c, dst);
    });
    gated!(fake_003e7718, s14, f_003e7718__generated, |c| {
        let v = cfgv(c, CFG_ALLOC);
        answer(c, v);
    });
    gated!(fake_003f5910, s14, f_003f5910__generated, |c| {
        answer(c, 0);
    });
    gated!(fake_003f5d88, s14, f_003f5d88__generated, |c| {
        let v = cfgv(c, CFG_LIST_ADD);
        answer(c, v);
    });
    gated!(fake_003e7450, s14, f_003e7450__generated, |c| {
        answer(c, 0);
    });

    fn arm(c: &mut Cpu) {
        macro_rules! arm_more {
            ($shard:ident, $slot:ident, $fake:ident) => {
                hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $fake,
                    prev_cell($fake),
                );
            };
        }
        arm_more!(s14, OVERRIDE_003EBB60, fake_003ebb60);
        arm_more!(s14, OVERRIDE_003ECB00, fake_003ecb00);
        arm_more!(s14, OVERRIDE_003EC6D0, fake_003ec6d0);
        arm_more!(s14, OVERRIDE_003EBE40, fake_003ebe40);
        arm_more!(s14, OVERRIDE_003EC180, fake_003ec180);
        arm_more!(s14, OVERRIDE_003EBFC8, fake_003ebfc8);
        arm_more!(s14, OVERRIDE_003EB6D8, fake_003eb6d8);
        arm_more!(s14, OVERRIDE_003ECFF8, fake_003ecff8);
        arm_more!(s14, OVERRIDE_003ED378, fake_003ed378);
        arm_more!(s14, OVERRIDE_003F35D0, fake_003f35d0);
        arm_more!(s15, OVERRIDE_00416CE0, fake_00416ce0);
        arm_more!(s14, OVERRIDE_003E7718, fake_003e7718);
        arm_more!(s14, OVERRIDE_003F5910, fake_003f5910);
        arm_more!(s14, OVERRIDE_003F5D88, fake_003f5d88);
        arm_more!(s14, OVERRIDE_003E7450, fake_003e7450);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EEC88),
            fake_003eec88,
            prev_cell(fake_003eec88),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EEB30),
            fake_003eeb30,
            prev_cell(fake_003eeb30),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EED08),
            fake_003eed08,
            prev_cell(fake_003eed08),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE320),
            fake_003ee320,
            prev_cell(fake_003ee320),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE480),
            fake_003ee480,
            prev_cell(fake_003ee480),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_002591E8),
            fake_002591e8,
            prev_cell(fake_002591e8),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259210),
            fake_00259210,
            prev_cell(fake_00259210),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_00416210,
            prev_cell(fake_00416210),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
            fake_004166f4,
            prev_cell(fake_004166f4),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E76A8),
            fake_003e76a8,
            prev_cell(fake_003e76a8),
        );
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

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = setup(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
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

    result_pair!(
        old_add_list_entry,
        new_add_list_entry,
        ssx3_ee::s14::f_003e8778__generated,
        a_lobby_api_add_list_entry
    );

    #[test]
    fn lobby_api_add_list_entry_boundary() {
        run(
            old_add_list_entry,
            new_add_list_entry,
            0x003e_8778,
            180,
            &|c, r, seed| {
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
            },
        );
    }

    // --- LobbyApi_RemoveListEntry. -------------------------------------------------------------
    // Branches reached: index >= 8 (8, -1, noncanonical high word); slot without hash; index
    // 0..2 with a non-empty slot (range fail); kinds 3..7 with no hash, not-found (0) and found
    // (hash del, list remove, free, 1). Event back edges are not made due.

    result_pair!(
        old_remove_list_entry,
        new_remove_list_entry,
        ssx3_ee::s14::f_003e8968__generated,
        a_lobby_api_remove_list_entry
    );

    #[test]
    fn lobby_api_remove_list_entry_boundary() {
        run(
            old_remove_list_entry,
            new_remove_list_entry,
            0x003e_8968,
            144,
            &|c, r, seed| {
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
            },
        );
    }

    // --- LobbyApi_HasListEntry. ---------------------------------------------------------------
    // Branches reached: index >= 8 (8 and noncanonical high word); slot without hash; hash hit
    // (0 result), miss (nonzero including 0x80000000 -> 1), and empty slot for a valid index.

    result_pair!(
        old_has_list_entry,
        new_has_list_entry,
        ssx3_ee::s14::f_003e8a28__generated,
        a_lobby_api_has_list_entry
    );

    #[test]
    fn lobby_api_has_list_entry_boundary() {
        run(
            old_has_list_entry,
            new_has_list_entry,
            0x003e_8a28,
            144,
            &|c, _r, seed| {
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
            },
        );
    }

    // --- LobbyApi_GetRecord. ------------------------------------------------------------------
    // Branches reached: every tag (user, acct, pers, room, play valid/invalid, down set with
    // positive and negative byte/unset, unknown), plus a noncanonical high word on user and acct.

    result_pair!(
        old_get_record,
        new_get_record,
        ssx3_ee::s14::f_003e8a70__generated,
        a_lobby_api_get_record
    );

    #[test]
    fn lobby_api_get_record_boundary() {
        run_leaf(
            old_get_record,
            new_get_record,
            0x003e_8a70,
            96,
            &|c, r, seed| {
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
            },
        );
    }

    // --- LobbyApi_CancelRequest. --------------------------------------------------------------
    // Branches reached: empty queue; single node match/miss; head/middle/tail match; match-all
    // (id -1); no match on a noncanonical high word; repeated matching ids; node id -1 with a
    // noncanonical 32-bit query (no match), and multi-node walks.

    result_pair!(
        old_cancel_request,
        new_cancel_request,
        ssx3_ee::s14::f_003e8d70__generated,
        a_lobby_api_cancel_request
    );

    #[test]
    fn lobby_api_cancel_request_boundary() {
        run_leaf(
            old_cancel_request,
            new_cancel_request,
            0x003e_8d70,
            100,
            &|c, r, seed| {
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
            },
        );
    }

    // --- LobbyApi_Status. ---------------------------------------------------------------------
    // Branches reached: every tag; 'inat' with extn zero, locl zero, equal nonzero values, two
    // differing values (including sign-bit-heavy words), plus unknown and noncanonical high word.

    result_pair!(
        old_status,
        new_status,
        ssx3_ee::s14::f_003e8f08__generated,
        a_lobby_api_status
    );

    #[test]
    fn lobby_api_status_boundary() {
        run_leaf(old_status, new_status, 0x003e_8f08, 120, &|c, r, seed| {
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

    result_pair!(
        old_get_event,
        new_get_event,
        ssx3_ee::s14::f_003e8fb8__generated,
        a_lobby_api_get_event
    );

    #[test]
    fn lobby_api_get_event_boundary() {
        run_leaf(
            old_get_event,
            new_get_event,
            0x003e_8fb8,
            96,
            &|c, _r, seed| {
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
            },
        );
    }

    // --- LobbyApi_DebugPacket. ----------------------------------------------------------------
    // Branches reached: tagged and untagged (tag -1); kind -1 -> conn, 0xfefefefe -> disc, kind 0
    // -> ----, other untagged -> ----; empty payload, DEL first (empty), control after text,
    // tab/LF/CR text, 240 vs 241 vs 250 chars (text/long), DEL mid-text, high-bit mid-text
    // (control), control first (empty). The fake journals the header call's t0..t3 and stack
    // words, and the text line's payload pointer, so those arguments are compared too.

    result_pair!(
        old_debug_packet,
        new_debug_packet,
        ssx3_ee::s14::f_003e8fd0__generated,
        a_lobby_api_debug_packet
    );

    #[test]
    fn lobby_api_debug_packet_boundary() {
        run(
            old_debug_packet,
            new_debug_packet,
            0x003e_8fd0,
            256,
            &|c, r, seed| {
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
            },
        );
    }

    // --- LobbyApi_Send / LobbyApi_Ping. --------------------------------------------------------

    result_pair!(
        old_send,
        new_send,
        ssx3_ee::s14::f_003e8b10__generated,
        a_lobby_api_send
    );
    result_pair!(
        old_ping,
        new_ping,
        ssx3_ee::s14::f_003e8dc0__generated,
        a_lobby_api_ping
    );

    /// The typed cores call these by address inside (`TagFieldSetRaw`, `TagFieldFind`, string
    /// helpers); the old side hides them with its folds.
    fn send_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x003e_b1e0 | 0x003e_b6d8 | 0x0041_610c | 0x0041_605c => fakes::Map::Drop(0),
            // `Lobby_CipherInit` / its helper: reached inside the real `Lobby_EncryptString` on
            // the old side, called by the typed cipher core on the typed side.
            0x003f_33b0 | 0x003f_3530 => fakes::Map::Drop(0),
            // `TagFieldGetNumber` (the `'snap'` slot number): the typed side calls the native
            // `tags_3::tag_field_get_number` directly; its result steers the slot handling,
            // whose RAM effects are compared.
            0x003e_cf30 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    fn run_mapped(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = setup(c, seed, entry);
                fix(c, &mut r, seed);
            },
            send_map,
            // The real `TagField*` callees of the old side use deeper frames than the typed
            // cores' lent frame: dead stack below the compared window.
            &[(crate::difftest::SP - 0x4000)..(crate::difftest::SP - 0x1000)],
        );
    }

    fn lobby_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, states: &[u32]) {
        fill(c, r, API, 0x580 / 4);
        put32(
            c,
            API + LOBBY_API_STATE_TAG,
            states[seed as usize % states.len()],
        );
        put32(c, API + LOBBY_API_ARIES, 0x5000_0000);
        put_cstr(c, API + LOBBY_API_TAG_BUF, b"user=bob");
        // AddRequest answers a node (or 0); Tick answers a word.
        cfg(c, CFG_ALLOC, if seed % 5 == 4 { 0 } else { node_at(0) });
        cfg(c, CFG_LIST_ADD, 1000 + seed);
        put32(c, node_at(0), 0x77 + seed);
        put_cstr(c, 0x004a_4880, b"name");
        put_cstr(c, 0x004a_4888, b"?");
        put_cstr(c, 0x004a_4890, b"addr");
        put_cstr(c, 0x004a_48d8, b"pass");
        put_cstr(c, 0x004a_48e0, b"pn");
        put_cstr(c, 0x004a_48e8, b"slot");
    }

    // Branches: bad state (-1); AddRequest refuses (-2); a plain tag sends the caller's packet; an
    // `'auth'`/`'acct'`/`'pass'` packet with the stored key empty (encoded pass code + number) and set
    // (tilde + encrypted password); a `'snap'` packet with its slot outside 4-7, inside with
    // no hash and inside with a hash (pop loop); the reconnect word.
    #[test]
    fn lobby_api_send_boundary() {
        run_mapped(old_send, new_send, 0x003e_8b10, 240, &|c, r, seed| {
            lobby_fixture(
                c,
                r,
                seed,
                &[STATE_IDLE, STATE_AUTH, STATE_ACCT, STATE_SKEY, 0x1234],
            );
            put_cstr(
                c,
                PACKET,
                if seed % 3 == 0 {
                    b"slot=5 x=1"
                } else {
                    b"slot=2 y"
                },
            );
            put_cstr(
                c,
                API + LOBBY_API_KEY,
                if seed % 2 == 0 { b"" } else { b"secret" },
            );
            put_cstr(c, API + LOBBY_API_PASS_CODE, b"code");
            put32(c, API + LOBBY_API_PASS_NUMBER, 99);
            let slot = API + LOBBY_API_TABLES + 5 * LOBBY_SLOT_SIZE;
            put32(c, slot, if seed % 7 < 3 { 0 } else { 0x9000 });
            c.g[A0][0] = sx(API);
            c.g[A1][0] = [
                0x6175_7468u64,
                0x6163_6374,
                0x736e_6170,
                0x7465_7374,
                0x7061_7373,
            ][seed as usize / 5 % 5];
            c.g[A2][0] = sx(PACKET);
            c.g[A3][0] = r.next_u32() as u64;
            c.g[T0][0] = r.next_u32() as u64;
        });
    }

    // Branches: each state (4 good, 1 bad); no channel; 63/64 pings; AddRequest refuses; the
    // name and address fields (a request-sized name and a zero name).
    #[test]
    fn lobby_api_ping_boundary() {
        run_mapped(old_ping, new_ping, 0x003e_8dc0, 160, &|c, r, seed| {
            lobby_fixture(
                c,
                r,
                seed,
                &[STATE_CONN, STATE_IDLE, STATE_AUTH, STATE_ACCT, 0x1234],
            );
            put32(
                c,
                API + LOBBY_API_PING_CHAN,
                if seed % 6 == 5 { 0 } else { 0x6000_0000 },
            );
            put32(
                c,
                API + LOBBY_API_PING_COUNT,
                if seed % 4 == 3 { 64 } else { 63 },
            );
            put_cstr(c, STRINGS, if seed % 9 == 8 { b"" } else { b"player one" });
            c.g[A0][0] = sx(API);
            c.g[A1][0] = sx(STRINGS);
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            c.g[T0][0] = r.next_u32() as u64;
            c.g[T1][0] = r.next_u32() as u64;
        });
    }
}
