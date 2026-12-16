//! `lobbyapi_5` (dirtysock, `src/dirtysock/lobby.cpp`): the rank-list trim, room picker,
//! server-ping callback and ping-server trigger, native (cluster n21, list
//! `list-n21-dirtysock-lobbyapi-5`).
//!
//! The `LobbyApi` object and the list entries it walks stay in guest RAM at their addresses and
//! layouts while other areas are still register-level; fields are reached through the named
//! offsets below. Every function outside this file stays a `call_full` call by address (including
//! same-unit functions); whole 64-bit lanes the old body forwards are forwarded, and whole 64-bit
//! answers are kept where the old epilogue leaves them in `v0`.
//!
//! Scratch: the old bodies' private stack frames hold only saved registers and copies of their own
//! arguments (none are passed to a callee or read back by another function), so the typed bodies
//! use Rust locals and no guest stack frame. `LobbyApi_TrimRankList`'s 0x4000-byte histogram is
//! allocated through `Lobby_MemAlloc` and lives in guest memory, as in the old body.
//!
//! Dispatcher-shaped loops (`LobbyApi_TrimRankList`, `LobbyApi_PickRoom`): the old twins deliver
//! due events at their loop heads (`back_edge_unwinds`). Native code charges no cycles, so the
//! boundary fixtures never make an event due; an unwinding event leaves the old twin resumable at
//! the head, while these typed bodies return `Unwound` like the other native units of this batch
//! (the adapters reject re-entry at a loop head with `jump_out`).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! event back-edge timing (checks stay at the old loop heads), stale argument lanes for callees
//! that ignore them, and dead register leftovers where a call's whole answer is not part of the
//! returned `v0` as documented below. Kernel services: none (the callees are guest functions by
//! address).

use crate::abi::{arg, arg64, div};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;
const STRLEN: u32 = 0x0041_6810;
const STRNCMP: u32 = 0x0041_6b18;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_LIST_COUNT: u32 = 0x003e_e550;
const LOBBY_LIST_VISIBLE_COUNT: u32 = 0x003e_e558;
const LOBBY_LIST_SORT: u32 = 0x003e_e620;
const LOBBY_LIST_MARK_DIRTY: u32 = 0x003e_e600;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
const NET_TICK_WRAPPER2: u32 = 0x003f_4330;
const LOBBY_API_PING: u32 = 0x003e_8dc0;

// --- Guest state, offsets and constants. -------------------------------------------------------

/// `LobbyApi`: two tables of eight `0x14`-byte slots. Slot 0 is the room list, slot 2 the rank
/// list; `LOBBY_API_TABLES` is the base of the hash words and `LOBBY_API_TABLES2` of the list
/// words.
const LOBBY_API_TABLES: u32 = 0x310;
const LOBBY_API_TABLES2: u32 = 0x314;
const LOBBY_SLOT_SIZE: u32 = 0x14;

/// Server-ping fields: next ping tick (`+0x18`), last answer (`+0x1c`), misses in a row (`+0x20`).
const LOBBY_API_SERVER_PING_A: u32 = 0x18;
const LOBBY_API_SERVER_PING_B: u32 = 0x1c;
const LOBBY_API_SERVER_PING_C: u32 = 0x20;

/// Peer address word `LobbyApi_PingServer` pings.
const LOBBY_API_PEER_HOST: u32 = 0x3b4;

/// Read-only strings in the image (`.rodata`): the default room-name prefix, the `'ping'` field
/// key, the server name and the ICMP-timeout format; and the "bogus" rank name (6 bytes).
const STR_DEFAULT_ROOM_NAME: u32 = 0x004a_4888;
const STR_PING_KEY: u32 = 0x004a_4898;
const STR_SERVER_NAME: u32 = 0x004a_4900;
const STR_SERVER_ICMP_TIMEOUT: u32 = 0x0049_5f98;
const STR_BOGUS_RANK_NAME: u32 = 0x004a_48f8;

/// `LobbyApi_ServerPingCallback` address stored as the reply callback.
const LOBBY_API_SERVER_PING_CALLBACK: u32 = 0x003e_94f0;

/// `LobbyApi_TrimRankList` loop heads.
const TRIM_ENTRY: u32 = 0x003e_9160;
const TRIM_END: u32 = 0x003e_9374;
const TRIM_LOOP_ENTRY_HEAD: u32 = 0x003e_91d0;
const TRIM_SUM_HEAD: u32 = 0x003e_9238;
const TRIM_ZERO_HEAD: u32 = 0x003e_9270;
const TRIM_RANK_HEAD: u32 = 0x003e_92b8;
const TRIM_REMOVE_HEAD: u32 = 0x003e_92f8;

/// `LobbyApi_PickRoom` entry, extent and walk head.
const PICK_ROOM_ENTRY: u32 = 0x003e_9378;
const PICK_ROOM_END: u32 = 0x003e_94f0;
const PICK_ROOM_HEAD: u32 = 0x003e_9400;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and
/// return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- LobbyApi_TrimRankList. --------------------------------------------------------------------

/// `int LobbyApi_TrimRankList(LobbyApi* api, int limit)` (0x3e9160): rank the entries of slot 2's
/// list (hash at `api+0x338`, list at `api+0x33c`) and drop those below the cut-off. Returns -1
/// when the slot is not open; else the number of ranked, kept entries (sign-extended 32-bit).
pub fn lobby_api_trim_rank_list(c: &mut Cpu, api: u32, limit: u64) -> R<u64> {
    let hash = c.lw(api.wrapping_add(LOBBY_API_TABLES + 2 * LOBBY_SLOT_SIZE));
    let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2 + 2 * LOBBY_SLOT_SIZE));
    if hash == 0 || list == 0 {
        return Ok(u64::MAX);
    }
    let hist = call_full(c, LOBBY_MEM_ALLOC, [0x4000, 0, 0, 0, 0, 0, 0, 0])?;
    let hist32 = hist as u32;
    let _ = call_full(c, MEMSET, [hist, 0, 0x4000, 0, 0, 0, 0, 0])?;

    // Clamp scores outside 1..=0x1fff to 500 with the "bogus" name and count them in the
    // 8192-short histogram.
    let mut k: u32 = 0;
    loop {
        let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(k), 0, 0, 0, 0, 0, 0])?;
        if entry == 0 {
            break;
        }
        let score0 = c.lw(entry as u32) as u32;
        if back_edge_unwinds(c, TRIM_LOOP_ENTRY_HEAD) {
            return Err(Unwound);
        }
        // `sx(score - 1) < 0x1fff` unsigned (64-bit compare on the sign-extended word) is the
        // old body's skip-the-fix test.
        if sx(score0.wrapping_sub(1)) >= 0x1fff {
            c.sw(entry as u32, 500);
            let v0 = c.lw(STR_BOGUS_RANK_NAME);
            let v1 = c.lh(STR_BOGUS_RANK_NAME.wrapping_add(4));
            c.sw((entry as u32).wrapping_add(8), v0);
            c.sh((entry as u32).wrapping_add(0xc), v1);
        }
        let score = c.lw(entry as u32) as u32;
        k = k.wrapping_add(1);
        let addr = hist32.wrapping_add(score.wrapping_shl(1));
        let count = c.lhu(addr).wrapping_add(1);
        c.sh(addr, count);
    }

    // Turn the histogram into running ranks from the top; when more than `limit` entries are
    // counted, zero the entries at or below the current score (when the list holds that many).
    let mut sum: i64 = 1;
    let mut kk: i32 = 0x1fff;
    let mut slot: u32 = hist32.wrapping_add(0x3ffe);
    loop {
        let res = c.lh(slot) as i64;
        c.sh(slot, sum as u32 as u64);
        sum = sx((sum as u32).wrapping_add(res as u32)) as i64;
        if !((limit as i64) < sum) {
            kk = kk.wrapping_sub(1);
            slot = slot.wrapping_sub(2);
            if kk >= 0 {
                if back_edge_unwinds(c, TRIM_SUM_HEAD) {
                    return Err(Unwound);
                }
                continue;
            }
            break;
        }
        let count = call_full(c, LOBBY_LIST_COUNT, [list, 0, 0, 0, 0, 0, 0, 0])?;
        if (count as i64) < sum {
            break;
        }
        let mut i: u32 = 0;
        loop {
            let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(i), 0, 0, 0, 0, 0, 0])?;
            if entry == 0 {
                break;
            }
            let score = c.lw(entry as u32);
            if back_edge_unwinds(c, TRIM_ZERO_HEAD) {
                return Err(Unwound);
            }
            if !((kk as i64) < (score as i64)) {
                c.sw(entry as u32, 0);
            }
            i = i.wrapping_add(1);
        }
        break;
    }

    // Assign ranks to the surviving entries and count them.
    let mut kept: u32 = 0;
    let mut k: u32 = 0;
    loop {
        let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(k), 0, 0, 0, 0, 0, 0])?;
        if entry == 0 {
            break;
        }
        let score = c.lw(entry as u32);
        if back_edge_unwinds(c, TRIM_RANK_HEAD) {
            return Err(Unwound);
        }
        if (score as i64) > 0 {
            kept = kept.wrapping_add(1);
            let off = sx((score as u32).wrapping_shl(1));
            let addr = sx((off as u32).wrapping_add(hist32));
            let rank = c.lh(addr as u32);
            c.sw((entry as u32).wrapping_add(4), rank);
        }
        k = k.wrapping_add(1);
    }

    // Remove the zeroed entries from the hash and the list and free them.
    let mut k: u32 = 0;
    loop {
        let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(k), 0, 0, 0, 0, 0, 0])?;
        if entry == 0 {
            break;
        }
        let score = c.lw(entry as u32);
        if back_edge_unwinds(c, TRIM_REMOVE_HEAD) {
            return Err(Unwound);
        }
        if score != 0 {
            k = k.wrapping_add(1);
            continue;
        }
        let name = sx((entry as u32).wrapping_add(8));
        let key = call_full(c, LOBBY_HASH_DEL_STR, [hash, name, 0, 0, 0, 0, 0, 0])?;
        let removed = call_full(c, LOBBY_LIST_REMOVE, [list, key, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, LOBBY_MEM_FREE, [removed, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let _ = call_full(c, LOBBY_MEM_FREE, [hist, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(sx(kept))
}

// --- LobbyApi_PickRoom. ------------------------------------------------------------------------

/// `int LobbyApi_PickRoom(LobbyApi* api, int limit, unsigned mask, unsigned val, const char* name, int def)`
/// (0x3e9378): among slot 0's room-list entries whose flags (`+8`) masked by `mask` equal `val`
/// and whose name (`+0x1c`) starts with `name` (a default when null), score each
/// `userCount * 100 / userLimit` signed (PS2 division rules). Choose the fullest scoring below
/// `limit`, else the emptiest, else `def`. Returns the chosen index or `def` as whole 64 bits.
pub fn lobby_api_pick_room(
    c: &mut Cpu,
    api: u32,
    limit: u32,
    mask: u32,
    val: u32,
    name: u64,
    def: u64,
) -> R<u64> {
    let mut name = name;
    if name == 0 {
        name = sx(STR_DEFAULT_ROOM_NAME);
    }
    let hash = c.lw(api.wrapping_add(LOBBY_API_TABLES));
    if hash == 0 {
        return Ok(def);
    }
    let list0 = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
    let changed = call_full(c, LOBBY_LIST_SORT, [list0, 0, 0, 0, 0, 0, 0, 0])?;
    let list1 = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
    let _ = call_full(c, LOBBY_LIST_MARK_DIRTY, [list1, changed, 0, 0, 0, 0, 0, 0])?;

    let limit_i = sx(limit) as i64;
    let mask_i = sx(mask);
    let val_i = sx(val);
    let mut best: i64 = -1;
    let mut max_under: i64 = 999;
    let mut chosen = def;
    let mut emptiest = def;
    let mut i: i32 = 0;
    loop {
        let list_c = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
        let visible = call_full(c, LOBBY_LIST_VISIBLE_COUNT, [list_c, 0, 0, 0, 0, 0, 0, 0])?;
        if !((i as i64) < (visible as i64)) {
            break;
        }
        if back_edge_unwinds(c, PICK_ROOM_HEAD) {
            return Err(Unwound);
        }
        let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
        let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(i as u32), 0, 0, 0, 0, 0, 0])?;
        let e32 = entry as u32;
        let flags = c.lw(e32.wrapping_add(8));
        if (flags & mask_i) != val_i {
            i = sx((i as u32).wrapping_add(1)) as i32;
            continue;
        }
        let room_name = sx(e32.wrapping_add(0x1c));
        let len = call_full(c, STRLEN, [name, 0, 0, 0, 0, 0, 0, 0])?;
        let cmp = call_full(c, STRNCMP, [room_name, name, len, 0, 0, 0, 0, 0])?;
        if cmp != 0 {
            i = sx((i as u32).wrapping_add(1)) as i32;
            continue;
        }
        let count = c.lw(e32.wrapping_add(0x10));
        let capacity = c.lw(e32.wrapping_add(0xc));
        let product = (count as u32).wrapping_mul(0x64);
        let (q, _) = div(c, product, capacity as u32);
        let fullness = sx(q) as i64;
        if fullness < limit_i && best < fullness {
            chosen = sx(i as u32);
            best = fullness;
        }
        if fullness < max_under {
            max_under = fullness;
            emptiest = sx(i as u32);
        }
        i = sx((i as u32).wrapping_add(1)) as i32;
    }
    if best < 0 {
        chosen = emptiest;
    }
    Ok(chosen)
}

// --- LobbyApi_ServerPingCallback. --------------------------------------------------------------

/// `void LobbyApi_ServerPingCallback(LobbyApi* api, Event* event)` (0x3e94f0): for a `'ping'`
/// reply, read the `PING` number field. Answered: store it at `api+0x1c`, schedule the next ping
/// 30000 ticks out and clear the miss count. Zero: log, count a miss at `api+0x20` and re-ping
/// at once on the first two misses, resetting the count on the third. Returns the value the old
/// epilogue leaves in `v0` (the `'ping'` constant when ignored, the whole tick on a re-ping, the
/// sign-extended next tick when answered, or the sign-extended 3 on the third miss).
pub fn lobby_api_server_ping_callback(c: &mut Cpu, api: u64, event: u32) -> R<u64> {
    let api32 = api as u32;
    let kind = c.lw(event.wrapping_add(4));
    if kind != 0x7069_6e67 {
        return Ok(0x7069_6e67);
    }
    let text = c.lw(event.wrapping_add(0xc));
    let field = call_full(
        c,
        TAG_FIELD_FIND,
        [text, sx(STR_PING_KEY), 0, 0, 0, 0, 0, 0],
    )?;
    let number = call_full(c, TAG_FIELD_GET_NUMBER, [field, 0, 0, 0, 0, 0, 0, 0])?;
    if number != 0 {
        c.sw(
            api32.wrapping_add(LOBBY_API_SERVER_PING_B),
            number as u32 as u64,
        );
        let tick = call_full(c, NET_TICK_WRAPPER2, [0; 8])?;
        let next = sx((tick as u32).wrapping_add(0x7530));
        c.sw(api32.wrapping_add(LOBBY_API_SERVER_PING_C), 0);
        c.sw(api32.wrapping_add(LOBBY_API_SERVER_PING_A), next);
        return Ok(next);
    }
    let _ = call_full(
        c,
        LOBBY_API_DEBUG_PRINTF,
        [api, sx(STR_SERVER_ICMP_TIMEOUT), 0, 0, 0, 0, 0, 0],
    )?;
    let misses = sx((c.lw(api32.wrapping_add(LOBBY_API_SERVER_PING_C)) as u32).wrapping_add(1));
    c.sw(
        api32.wrapping_add(LOBBY_API_SERVER_PING_C),
        misses as u32 as u64,
    );
    if misses != 3 {
        let tick = call_full(c, NET_TICK_WRAPPER2, [0; 8])?;
        c.sw(
            api32.wrapping_add(LOBBY_API_SERVER_PING_A),
            tick as u32 as u64,
        );
        return Ok(tick);
    }
    c.sw(api32.wrapping_add(LOBBY_API_SERVER_PING_C), 0);
    Ok(misses)
}

// --- LobbyApi_PingServer. ----------------------------------------------------------------------

/// `void LobbyApi_PingServer(LobbyApi* api)` (0x3e9590): `LobbyApi_Ping` the address at
/// `api+0x3b4` with the `"@server"` name, a 3000-tick timeout and `LobbyApi_ServerPingCallback`
/// (`t0`) with argument 0 (`t1`). Returns the ping call's whole `v0`.
pub fn lobby_api_ping_server(c: &mut Cpu, api: u64) -> R<u64> {
    let host = c.lw((api as u32).wrapping_add(LOBBY_API_PEER_HOST));
    call_full(
        c,
        LOBBY_API_PING,
        [
            api,
            sx(STR_SERVER_NAME),
            host,
            0xbb8,
            sx(LOBBY_API_SERVER_PING_CALLBACK),
            0,
            0,
            0,
        ],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_api_trim_rank_list(c: &mut Cpu) {
    if c.pc != TRIM_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, TRIM_ENTRY, TRIM_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = lobby_api_trim_rank_list(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_api_pick_room(c: &mut Cpu) {
    if c.pc != PICK_ROOM_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, PICK_ROOM_ENTRY, PICK_ROOM_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = lobby_api_pick_room(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_u64(c, ra, r);
}

fn a_lobby_api_server_ping_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_server_ping_callback(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_api_ping_server(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_ping_server(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_9160,
        a_lobby_api_trim_rank_list,
        "LobbyApi_TrimRankList",
    ),
    (0x003e_9378, a_lobby_api_pick_room, "LobbyApi_PickRoom"),
    (
        0x003e_94f0,
        a_lobby_api_server_ping_callback,
        "LobbyApi_ServerPingCallback",
    ),
    (0x003e_9590, a_lobby_api_ping_server, "LobbyApi_PingServer"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyapi_5`).
    const GATE: u32 = DATA + 0x2800;
    const MAGIC: u32 = 0x5e21_0011;

    // Config, journals and fixture objects: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const JOURNAL: u32 = DATA + 0x10200;
    const RESULT: u32 = DATA + 0x10f00;
    const API: u32 = DATA + 0x20000;
    const PTRS: u32 = DATA + 0x22000;
    const ENTRIES: u32 = DATA + 0x23000;
    const LIST: u32 = DATA + 0x25000;
    const NAME: u32 = DATA + 0x26000;
    const EVENT: u32 = DATA + 0x27000;
    const HIST: u32 = DATA + 0x30000;

    // Config offsets.
    const CFG_ENTRY_COUNT: u32 = CFG + 0x04;
    const CFG_CNT_STRNCMP: u32 = CFG + 0x08;
    const CFG_CNT_TAGNUM: u32 = CFG + 0x0c;
    const CFG_CNT_TICK: u32 = CFG + 0x10;
    const CFG_ANS_ALLOC: u32 = CFG + 0x20;
    const CFG_ANS_COUNT: u32 = CFG + 0x28;
    const CFG_ANS_SORT: u32 = CFG + 0x30;
    const CFG_ANS_VISIBLE: u32 = CFG + 0x38;
    const CFG_ANS_STRLEN: u32 = CFG + 0x40;
    const CFG_ANS_TAGFIND: u32 = CFG + 0x48;
    const CFG_ANS_PING: u32 = CFG + 0x50;
    const CFG_SCRIPT_STRNCMP: u32 = CFG + 0x60;
    const CFG_SCRIPT_TAGNUM: u32 = CFG + 0x80;
    const CFG_SCRIPT_TICK: u32 = CFG + 0xc0;

    // Journal slots.
    const J_ALLOC: u32 = JOURNAL + 0x000;
    const J_MEMSET: u32 = JOURNAL + 0x040;
    const J_GETAT: u32 = JOURNAL + 0x080;
    const J_COUNT: u32 = JOURNAL + 0x0c0;
    const J_HASHDEL: u32 = JOURNAL + 0x100;
    const J_REMOVE: u32 = JOURNAL + 0x140;
    const J_FREE: u32 = JOURNAL + 0x180;
    const J_SORT: u32 = JOURNAL + 0x1c0;
    const J_DIRTY: u32 = JOURNAL + 0x200;
    const J_VISIBLE: u32 = JOURNAL + 0x240;
    const J_STRLEN: u32 = JOURNAL + 0x280;
    const J_STRNCMP: u32 = JOURNAL + 0x2c0;
    const J_TAGFIND: u32 = JOURNAL + 0x300;
    const J_TAGNUM: u32 = JOURNAL + 0x340;
    const J_DEBUG: u32 = JOURNAL + 0x380;
    const J_PING: u32 = JOURNAL + 0x3c0;

    fn journal(c: &mut Cpu, at: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at.wrapping_add(8 * i as u32), *v);
        }
    }

    fn r64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn next_script32(c: &mut Cpu, counter: u32, script: u32, default: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        if n < 8 {
            c.bus.read32(script.wrapping_add(4 * n))
        } else {
            default
        }
    }

    fn next_script64(c: &mut Cpu, counter: u32, script: u32, default: u64) -> u64 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        if n < 8 {
            c.bus.read64(script.wrapping_add(8 * n))
        } else {
            default
        }
    }

    fn write_script32(c: &mut Cpu, at: u32, vals: &[u32]) {
        for i in 0..8u32 {
            c.bus
                .write32(at + 4 * i, vals.get(i as usize).copied().unwrap_or(0));
        }
    }

    fn write_script64(c: &mut Cpu, at: u32, vals: &[u64]) {
        for i in 0..8u32 {
            c.bus
                .write64(at + 8 * i, vals.get(i as usize).copied().unwrap_or(0));
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_002591e8_alloc, s06, f_002591e8__generated, |c| {
        journal(c, J_ALLOC, &[c.g[A0][0]]);
        c.g[V0][0] = c.bus.read64(CFG_ANS_ALLOC);
    });

    gated_fake!(fake_00416210_memset, s15, f_00416210__generated, |c| {
        journal(c, J_MEMSET, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let a0 = c.g[A0][0] as u32;
        let n = c.g[A2][0] as u32;
        let val = c.g[A1][0] as u8;
        if a0 >= DATA && a0 < DATA + 0x40000 && n <= 0x4000 {
            for i in 0..n {
                c.sb(a0.wrapping_add(i), val as u64);
            }
        }
        c.g[V0][0] = c.g[A0][0];
    });

    gated_fake!(fake_003ee560_get_at, s14, f_003ee560__generated, |c| {
        journal(c, J_GETAT, &[c.g[A0][0], c.g[A1][0]]);
        let idx = c.g[A1][0] as i32;
        let count = c.bus.read32(CFG_ENTRY_COUNT);
        let v = if idx >= 0 && (idx as u32) < count {
            c.bus.read32(PTRS + 4 * idx as u32) as u32
        } else {
            0
        };
        c.g[V0][0] = sx(v);
    });

    gated_fake!(fake_003ee550_list_count, s14, f_003ee550__generated, |c| {
        journal(c, J_COUNT, &[c.g[A0][0]]);
        c.g[V0][0] = c.bus.read64(CFG_ANS_COUNT);
    });

    gated_fake!(fake_003eed08_hash_del, s14, f_003eed08__generated, |c| {
        journal(c, J_HASHDEL, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = c.g[A1][0];
    });

    gated_fake!(fake_003ee480_list_remove, s14, f_003ee480__generated, |c| {
        journal(c, J_REMOVE, &[c.g[A0][0], c.g[A1][0]]);
        let key = c.g[A1][0] as u32;
        let count = c.bus.read32(CFG_ENTRY_COUNT);
        let mut removed = 0u32;
        let mut found = None;
        for i in 0..count {
            let p = c.bus.read32(PTRS + 4 * i);
            if p.wrapping_add(8) == key {
                found = Some(i);
                removed = p;
                break;
            }
        }
        if let Some(i) = found {
            for j in i..count.saturating_sub(1) {
                let next = c.bus.read32(PTRS + 4 * (j + 1));
                c.bus.write32(PTRS + 4 * j, next);
            }
            c.bus.write32(CFG_ENTRY_COUNT, count - 1);
        }
        c.g[V0][0] = sx(removed);
    });

    gated_fake!(fake_003ee620_list_sort, s14, f_003ee620__generated, |c| {
        journal(c, J_SORT, &[c.g[A0][0]]);
        c.g[V0][0] = c.bus.read64(CFG_ANS_SORT);
    });

    gated_fake!(fake_003ee600_list_dirty, s14, f_003ee600__generated, |c| {
        journal(c, J_DIRTY, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(
        fake_003ee558_visible_count,
        s14,
        f_003ee558__generated,
        |c| {
            journal(c, J_VISIBLE, &[c.g[A0][0]]);
            c.g[V0][0] = c.bus.read64(CFG_ANS_VISIBLE);
        }
    );

    gated_fake!(fake_00416810_strlen, s15, f_00416810__generated, |c| {
        journal(c, J_STRLEN, &[c.g[A0][0]]);
        c.g[V0][0] = c.bus.read64(CFG_ANS_STRLEN);
    });

    gated_fake!(fake_00416b18_strncmp, s15, f_00416b18__generated, |c| {
        journal(c, J_STRNCMP, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let v = next_script32(c, CFG_CNT_STRNCMP, CFG_SCRIPT_STRNCMP, 0);
        c.g[V0][0] = sx(v);
    });

    gated_fake!(fake_003eb6d8_tag_find, s14, f_003eb6d8__generated, |c| {
        journal(c, J_TAGFIND, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = c.bus.read64(CFG_ANS_TAGFIND);
    });

    gated_fake!(fake_003ecf30_tag_num, s14, f_003ecf30__generated, |c| {
        journal(c, J_TAGNUM, &[c.g[A0][0], c.g[A1][0]]);
        let v = next_script64(c, CFG_CNT_TAGNUM, CFG_SCRIPT_TAGNUM, 0);
        c.g[V0][0] = v;
    });

    gated_fake!(fake_003e76a8_debug, s14, f_003e76a8__generated, |c| {
        journal(c, J_DEBUG, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_003f4330_tick, s14, f_003f4330__generated, |c| {
        let v = next_script64(c, CFG_CNT_TICK, CFG_SCRIPT_TICK, 0x1000);
        c.g[V0][0] = v;
    });

    gated_fake!(fake_003e8dc0_ping, s14, f_003e8dc0__generated, |c| {
        journal(
            c,
            J_PING,
            &[
                c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
            ],
        );
        c.g[V0][0] = c.bus.read64(CFG_ANS_PING);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_one {
                ($module:ident, $addr:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$addr),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            hook_one!(s06, OVERRIDE_002591E8, fake_002591e8_alloc);
            hook_one!(s06, OVERRIDE_00259210, fake_00259210_free);
            hook_one!(s15, OVERRIDE_00416210, fake_00416210_memset);
            hook_one!(s15, OVERRIDE_00416810, fake_00416810_strlen);
            hook_one!(s15, OVERRIDE_00416B18, fake_00416b18_strncmp);
            hook_one!(s14, OVERRIDE_003EE560, fake_003ee560_get_at);
            hook_one!(s14, OVERRIDE_003EE550, fake_003ee550_list_count);
            hook_one!(s14, OVERRIDE_003EED08, fake_003eed08_hash_del);
            hook_one!(s14, OVERRIDE_003EE480, fake_003ee480_list_remove);
            hook_one!(s14, OVERRIDE_003EE620, fake_003ee620_list_sort);
            hook_one!(s14, OVERRIDE_003EE600, fake_003ee600_list_dirty);
            hook_one!(s14, OVERRIDE_003EE558, fake_003ee558_visible_count);
            hook_one!(s14, OVERRIDE_003EB6D8, fake_003eb6d8_tag_find);
            hook_one!(s14, OVERRIDE_003ECF30, fake_003ecf30_tag_num);
            hook_one!(s14, OVERRIDE_003E76A8, fake_003e76a8_debug);
            hook_one!(s14, OVERRIDE_003F4330, fake_003f4330_tick);
            hook_one!(s14, OVERRIDE_003E8DC0, fake_003e8dc0_ping);
        });
        c.bus.write32(GATE, MAGIC);
    }

    gated_fake!(fake_00259210_free, s06, f_00259210__generated, |c| {
        journal(c, J_FREE, &[c.g[A0][0]]);
        c.g[V0][0] = 0;
    });

    fn begin(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        r
    }

    fn arm_and_clear(c: &mut Cpu) {
        arm(c);
        for i in 0..(0x100 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x400 / 8) {
            c.bus.write64(JOURNAL + 8 * i, 0);
        }
        c.bus.write64(RESULT, 0);
    }

    fn write32(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    fn write64(c: &mut Cpu, addr: u32, v: u64) {
        c.bus.write64(addr, v);
    }

    // --- LobbyApi_TrimRankList. ---------------------------------------------------------------
    // Branches: hash zero, list zero (hash nonzero), both open; loop1 score in range and out
    // of range (0, 0x2000, 0xffff_ffff, 0x8000_0000) with the bogus-name copy; histogram counts;
    // sum loop exits at `limit < sum` for negative/small limits, or descends to k < 0 for large
    // limits; count < sum (skip zeroing) and count >= sum (zero entries with score <= k, both
    // kept and zeroed); rank loop on positive and non-positive entries; removal loop removing
    // zeroed entries and skipping kept ones; alloc result with nonzero upper word; whole 64-bit
    // limit compare; final kept count sign-extended.

    fn old_trim(c: &mut Cpu) {
        ssx3_ee::s14::f_003e9160__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_trim(c: &mut Cpu) {
        a_lobby_api_trim_rank_list(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn lobby_api_trim_rank_list_boundary() {
        fakes::boundary(old_trim, new_trim, 40, &|c, seed| {
            let mut r = begin(c, seed, 0x003e_9160);
            elf_image(c);
            arm_and_clear(c);
            fill(c, &mut r, API, 0x600 / 4);
            fill(c, &mut r, PTRS, 0x40 / 4);
            fill(c, &mut r, ENTRIES, 0x200 / 4);
            fill(c, &mut r, HIST, 0x4000 / 4);
            let hash: u32 = if seed % 5 == 0 {
                0
            } else {
                (seed as u32).wrapping_mul(0x9e37_79b9) | 1
            };
            let list: u32 = if seed % 7 == 0 { 0 } else { LIST };
            write32(c, API + 0x338, hash);
            write32(c, API + 0x33c, list);
            let alloc = match seed % 4 {
                0 => HIST as u64,
                1 => (0xffff_ffffu64 << 32) | HIST as u64,
                2 => (0x0000_0001u64 << 32) | HIST as u64,
                _ => (r.next_u32() as u64) << 32 | HIST as u64,
            };
            write64(c, CFG_ANS_ALLOC, alloc);
            let count_ans = match seed % 4 {
                0 => 0u64,
                1 => 0x1000u64,
                2 => (0x0000_0001u64 << 32) | n_of(seed) as u64,
                _ => {
                    if seed % 8 == 3 {
                        sx(0xffff_ffff)
                    } else {
                        (r.next_u32() as u64) << 32 | 0x1000
                    }
                }
            };
            write64(c, CFG_ANS_COUNT, count_ans);
            let n = n_of(seed);
            write32(c, CFG_ENTRY_COUNT, n);
            let scores = [
                0u32,
                1,
                5,
                500,
                0x2000,
                0x1fff,
                0xffff_ffff,
                0x8000_0000,
                100,
                0x1ffe,
                0x7fff_ffff,
                3,
            ];
            for i in 0..n {
                let ptr = ENTRIES + 0x40 * i;
                write32(c, PTRS + 4 * i, ptr);
                let kind = ((seed as usize) + i as usize * 3) % scores.len();
                let mut score = scores[kind];
                if (seed + i) % 11 == 0 {
                    score = r.next_u32();
                }
                write32(c, ptr, score);
            }
            let limit: u64 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => u64::MAX,
                5 => 500,
                6 => 0x7fff_ffff_ffff_ffff,
                _ => 0x0000_0000_7fff_ffff,
            };
            let api_arg = if seed % 2 == 0 {
                API as u64
            } else {
                (r.next_u32() as u64) << 32 | API as u64
            };
            c.g[A0][0] = api_arg;
            c.g[A1][0] = limit;
        });
    }

    fn n_of(seed: u32) -> u32 {
        [0u32, 1, 3, 5, 8, 4][(seed % 6) as usize]
    }

    // --- LobbyApi_PickRoom. -------------------------------------------------------------------
    // Branches: no name (default string), name with zero / noncanonical upper lanes; hash zero
    // (early `def`); hash nonzero with list zero and nonzero; sort result forwarded whole to
    // mark-dirty; visible count zero/negative/matching (walk ends or runs); flags mismatch and
    // match (including sign-bit mask/val); strlen result forwarded whole; strncmp mismatch and
    // match; scores below and at/above `limit`, best/fullest update, emptiest update, signed
    // division by zero and negative operands (PS2 div rules); `best < 0` fallback to emptiest;
    // whole 64-bit `def` returned on the no-hash and no-match paths.

    fn old_pick(c: &mut Cpu) {
        ssx3_ee::s14::f_003e9378__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_pick(c: &mut Cpu) {
        a_lobby_api_pick_room(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn lobby_api_pick_room_boundary() {
        fakes::boundary(old_pick, new_pick, 48, &|c, seed| {
            let mut r = begin(c, seed, 0x003e_9378);
            arm_and_clear(c);
            fill(c, &mut r, API, 0x600 / 4);
            fill(c, &mut r, PTRS, 0x40 / 4);
            fill(c, &mut r, ENTRIES, 0x200 / 4);
            fill(c, &mut r, LIST, 0x10 / 4);
            let n = [0u32, 1, 2, 4, 3, 4, 2][(seed % 7) as usize];
            write32(c, CFG_ENTRY_COUNT, n);
            let mask: u32 = match seed % 4 {
                0 => 0x8000_0000,
                1 => 0x0000_00ff,
                2 => 0xffff_ffff,
                _ => 0x0000_0003,
            };
            let val: u32 = match seed % 4 {
                0 => 0x8000_0000,
                1 => 0x0000_0002,
                2 => 0xffff_ffff,
                _ => 0x0000_0001,
            };
            let bit = mask & mask.wrapping_neg();
            for i in 0..n {
                let ptr = ENTRIES + 0x40 * i;
                write32(c, PTRS + 4 * i, ptr);
                let flags = if ((seed as usize) + i as usize) % 3 == 0 {
                    val ^ bit
                } else {
                    val | (!mask & 0x5555_0000)
                };
                write32(c, ptr + 8, flags);
                let lim = [10u32, 10, 0, 0xffff_ffff, 10, 0x8000_0000, 10, 7]
                    [((seed as usize) + i as usize * 3) % 8];
                let cnt = [1u32, 5, 3, 0xffff_ffff, 8, 2, 0, 0x7fff_ffff]
                    [((seed as usize) + i as usize * 3) % 8];
                write32(c, ptr + 0xc, lim);
                write32(c, ptr + 0x10, cnt);
            }
            let visible: u64 = match seed % 8 {
                0 => 0,
                2 => 0xffff_ffff_0000_0000,
                3 => 0,
                _ => n as u64,
            };
            write64(c, CFG_ANS_VISIBLE, visible);
            let sort_ans = match seed % 4 {
                0 => 0,
                1 => 0xffff_ffffu64,
                2 => 0x0000_0001_0000_0007u64,
                _ => r64(&mut r),
            };
            write64(c, CFG_ANS_SORT, sort_ans);
            let strlen_ans = match seed % 4 {
                0 => 0,
                1 => 5,
                2 => 0x0000_0001_0000_0003u64,
                _ => r64(&mut r),
            };
            write64(c, CFG_ANS_STRLEN, strlen_ans);
            write_script32(
                c,
                CFG_SCRIPT_STRNCMP,
                &[
                    if seed % 2 == 0 { 0 } else { 1 },
                    if seed % 3 == 0 { 0 } else { 0xffff_ffff },
                    0,
                    0,
                    1,
                    0,
                    0,
                    0,
                ],
            );
            let hash: u32 = if seed % 6 == 0 { 0 } else { 0x1000 + seed };
            let list_field: u32 = if seed % 9 == 0 { 0 } else { LIST };
            write32(c, API + 0x310, hash);
            write32(c, API + 0x314, list_field);
            let limit: u32 = match seed % 6 {
                0 => 0,
                1 => 5,
                2 => 40,
                3 => 60,
                4 => 0x8000_0000,
                _ => 0x7fff_ffff,
            };
            let hi = |r: &mut Rng| (r.next_u32() as u64) << 32;
            c.g[A0][0] = match seed % 4 {
                0 => sx(API),
                1 => (0x1234_0000u64 << 32) | API as u64,
                2 => sx(API) | 0xffff_ffff_0000_0000,
                _ => hi(&mut r) | API as u64,
            };
            c.g[A1][0] = hi(&mut r) | limit as u64;
            c.g[A2][0] = hi(&mut r) | mask as u64;
            c.g[A3][0] = hi(&mut r) | val as u64;
            let name: u64 = match seed % 5 {
                0 => 0,
                1 => sx(NAME),
                2 => hi(&mut r) | NAME as u64,
                3 => 0x0000_0001_0000_0000u64,
                _ => sx(NAME) | 0xffff_ffff_0000_0000,
            };
            let def: u64 = match seed % 4 {
                0 => 0,
                1 => sx(3),
                2 => u64::MAX,
                _ => r64(&mut r),
            };
            c.g[T0][0] = name;
            c.g[T1][0] = def;
        });
    }

    // --- LobbyApi_ServerPingCallback. ---------------------------------------------------------
    // Branches: non-'ping' event kind (early return leaving the 'ping' constant in v0); ping
    // answered (nonzero PING, including a whole 64-bit value whose low word is zero), miss count
    // 0/1/others (re-ping with the whole tick in v0) and 2 (third miss resets to 0 without a
    // tick), sign-extended event text pointer, whole 64-bit field handle forwarded, debug format
    // pointer, sign-extended low-word add on the answered tail.

    fn old_ping_cb(c: &mut Cpu) {
        ssx3_ee::s14::f_003e94f0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ping_cb(c: &mut Cpu) {
        a_lobby_api_server_ping_callback(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn lobby_api_server_ping_callback_boundary() {
        fakes::boundary(old_ping_cb, new_ping_cb, 64, &|c, seed| {
            let mut r = begin(c, seed, 0x003e_94f0);
            arm_and_clear(c);
            fill(c, &mut r, API, 0x40 / 4);
            fill(c, &mut r, EVENT, 0x10 / 4);
            let ping = seed % 3 != 0;
            let kind: u32 = if ping {
                0x7069_6e67
            } else {
                match seed % 9 {
                    0 => 0,
                    3 => 0x7069_6e66,
                    6 => 0xffff_ffff,
                    _ => 0,
                }
            };
            write32(c, EVENT + 4, kind);
            let text: u32 = match seed % 5 {
                0 => 0xdead_0001,
                1 => NAME,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            write32(c, EVENT + 0xc, text);
            let misses: u32 = match (seed / 3) % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            write32(c, API + 0x20, misses);
            write32(c, API + 0x18, r.next_u32());
            write32(c, API + 0x1c, r.next_u32());
            let tagfind: u64 = match seed % 4 {
                0 => 0x1234,
                1 => (0x0000_0001u64 << 32) | 0x5678,
                2 => u64::MAX,
                _ => r64(&mut r),
            };
            write64(c, CFG_ANS_TAGFIND, tagfind);
            let number: u64 = match (seed / 7) % 6 {
                0 => 0,
                1 => 0x1000,
                2 => u64::MAX,
                3 => 0x0000_0001_0000_0000,
                4 => 0x0000_0000_8000_0000,
                _ => r64(&mut r),
            };
            write_script64(c, CFG_SCRIPT_TAGNUM, &[number]);
            let tick: u64 = match seed % 5 {
                0 => 0,
                1 => 0x100,
                2 => 0xdead_beef_0000_0100,
                3 => u64::MAX,
                _ => r64(&mut r),
            };
            write_script64(c, CFG_SCRIPT_TICK, &[tick]);
            c.g[A0][0] = match seed % 4 {
                0 => sx(API),
                1 => (0x0000_0002u64 << 32) | API as u64,
                2 => sx(API) | 0xffff_ffff_0000_0000,
                _ => r64(&mut r),
            };
            c.g[A1][0] = if seed % 2 == 0 {
                sx(EVENT)
            } else {
                (0x1234u64 << 32) | EVENT as u64
            };
        });
    }

    // --- LobbyApi_PingServer. -----------------------------------------------------------------
    // One call per seed: LobbyApi_Ping with api whole 64 bits, the "@server" string, the
    // sign-extended peer address word from api+0x3b4, timeout 3000, the ServerPingCallback
    // address in t0 and 0 in t1; the ping's whole 64-bit answer is returned in v0.

    fn old_ping_server(c: &mut Cpu) {
        ssx3_ee::s14::f_003e9590__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ping_server(c: &mut Cpu) {
        a_lobby_api_ping_server(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn lobby_api_ping_server_boundary() {
        fakes::boundary(old_ping_server, new_ping_server, 32, &|c, seed| {
            let mut r = begin(c, seed, 0x003e_9590);
            arm_and_clear(c);
            fill(c, &mut r, API, 0x600 / 4);
            let host: u32 = match seed % 4 {
                0 => 0,
                1 => 0x8000_0001,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            write32(c, API + 0x3b4, host);
            let answer: u64 = match seed % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => (0x0000_0001u64 << 32) | 0x1234,
                _ => r64(&mut r),
            };
            write64(c, CFG_ANS_PING, answer);
            c.g[A0][0] = match seed % 3 {
                0 => sx(API),
                1 => (0x0000_0008u64 << 32) | API as u64,
                _ => sx(API) | 0xffff_ffff_0000_0000,
            };
        });
    }
}
