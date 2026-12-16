//! `buddyapi_3` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-buddyapi-3`): the buddy roster lookup, the presence setters and the
//! message/callback entry points of `BuddyApiT`.
//!
//! `BuddyApiT` stays in guest RAM at its game address and layout because other areas and the
//! register-level callees still read it, through the named offsets below. Calls to every other
//! function stay `call_full` calls by address (whole 64-bit registers are forwarded where the
//! old body does, and the callee's whole 64-bit `v0` is kept where the old body keeps it).
//!
//! Held under Rule 4 (the old body stays, not in `TYPED`): `BuddyApi_Del` (0x003f11f8). Its old
//! frame (`0x170` bytes) owns a 0x100-byte tag record at `sp+0` (`record = sp`), cleared with
//! `sb(sp, 0)`, composed by the legacy `TagFieldSetNumber` (0x003ebe40) and two-to-five
//! `TagFieldSetString` (0x003ec180) calls per list branch, and then handed as `a2` to the legacy
//! `BuddyApi_SendPacket` (0x003f00d8) for each B/I/P list bit. The private guest-stack record is
//! written by legacy callees and passed across calls (`TagFieldSet*` -> `BuddyApi_SendPacket`),
//! so the exact frontier is `BuddyApi_Del`'s stack record at `sp+0` (bytes 0..0x100; the old
//! body's `sb(sp, 0)` and its later `TagFieldSet*`/`SendPacket` calls).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, the stale argument registers for callees that ignore them, and the `v0` leftovers
//! of void functions. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const TAG_FIELD_STRNZCPY: u32 = 0x003e_bb60;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const BUDDY_API_SET_PENDING_OP: u32 = 0x003f_0658;
const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const BUDDY_API_SEND_PRESENCE: u32 = 0x003f_0568;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `BuddyApiT`: the embedded Aries connection (`+4`), the presence text (`+0x40`), the status
/// record (`+0x140`), the presence record (`+0x240`, size `0x80`), its due/show words
/// (`+0x2c0`/`+0x2c4`), the presence-enable byte (`+0x2c8`), the roster hash/list words
/// (`+0x4a4`/`+0x4a8`) and the message callback (`+0x4ac` data, `+0x4b0` proc).
const BUDDY_ARIES: u32 = 0x4;
const BUDDY_PRESENCE_TEXT: u32 = 0x40;
const BUDDY_STATUS: u32 = 0x140;
const BUDDY_PRESENCE: u32 = 0x240;
const BUDDY_PRESENCE_SIZE: u64 = 0x80;
const BUDDY_PRESENCE_DUE: u32 = 0x2c0;
const BUDDY_PRESENCE_SHOW: u32 = 0x2c4;
const BUDDY_PRES: u32 = 0x2c8;
const BUDDY_ROSTER_HASH: u32 = 0x4a4;
const BUDDY_ROSTER_LIST: u32 = 0x4a8;
const BUDDY_MESSAGE_ARG: u32 = 0x4ac;
const BUDDY_MESSAGE_FN: u32 = 0x4b0;

/// The "show" name table (`.rodata`) indexed by the show number.
const BUDDY_SHOW_NAMES: u32 = 0x0045_12c0;

/// The record length passed to the tag-field helpers.
const BUDDY_RECORD_LEN: u64 = 0x100;

/// The tag names and values used here.
const BUDDY_TAG_RSRC: u32 = 0x004a_4af8;
const BUDDY_TAG_SHOW: u32 = 0x004a_4b00;
const BUDDY_TAG_BODY: u32 = 0x004a_4b70;
const BUDDY_TAG_SUBJ: u32 = 0x004a_4b78;
const BUDDY_STR_EMPTY: u32 = 0x004a_4ae8;

/// The "SEND" packet kind and the pending-op kind for a message send.
const BUDDY_KIND_SEND: u32 = 0x5345_4e44;
const BUDDY_OP_KIND_SEND: u64 = 2;

/// `BUDDY_ERR_NAME`: the name/body validation error returned by `BuddyApi_Send`.
const BUDDY_ERR_NAME: u32 = 0xffff_fffd;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Roster lookup. ----------------------------------------------------------------------------

/// `BuddyT* BuddyApi_Find(BuddyApiT* api, const char* name)` (0x3f14d8): the roster record of
/// `name` (case-insensitive), or 0 without a roster hash, a name or a match. The handle from
/// `Lobby_HashFindStr` and the answer from `Lobby_ListGetData` are kept and returned whole.
pub fn buddy_api_find(c: &mut Cpu, api: u32, name: u32) -> R<u64> {
    let hash = c.lw(api.wrapping_add(BUDDY_ROSTER_HASH));
    let mut result: u64 = 0;
    if hash != 0 && name != 0 {
        let handle = call_full(c, LOBBY_HASH_FIND_STR, [hash, sx(name), 0, 0, 0, 0, 0, 0])?;
        if handle != 0 {
            let list = c.lw(api.wrapping_add(BUDDY_ROSTER_LIST));
            result = call_full(c, LOBBY_LIST_GET_DATA, [list, handle, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(result)
}

// --- Presence. ---------------------------------------------------------------------------------

/// `void BuddyApi_ClearPresence(BuddyApiT* api)` (0x3f1538): empty the status record (+0x140)
/// and the presence text (+0x40).
pub fn buddy_api_clear_presence(c: &mut Cpu, api: u32) {
    c.sb(api.wrapping_add(BUDDY_STATUS), 0);
    c.sb(api.wrapping_add(BUDDY_PRESENCE_TEXT), 0);
}

/// `void BuddyApi_SetPresenceText(BuddyApiT* api, const char* text)` (0x3f1548): copy `text`
/// into the presence text (0x100 bytes, +0x40) when the byte at +0x2c8 is set.
pub fn buddy_api_set_presence_text(c: &mut Cpu, api: u32, text: u32) -> R<()> {
    if c.lb(api.wrapping_add(BUDDY_PRES)) != 0 {
        call_full(
            c,
            TAG_FIELD_STRNZCPY,
            [
                sx(api.wrapping_add(BUDDY_PRESENCE_TEXT)),
                BUDDY_RECORD_LEN,
                sx(text),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    }
    Ok(())
}

/// `void BuddyApi_SetPresenceField(BuddyApiT* api, const char* value, const char* name)`
/// (0x3f1578): store the tag `name=value` in the status record (+0x140); only two-character
/// names and non-empty values.
pub fn buddy_api_set_presence_field(c: &mut Cpu, api: u32, value: u32, name: u32) -> R<()> {
    if c.lb(name) == 0 {
        return Ok(());
    }
    if c.lb(name.wrapping_add(1)) == 0 {
        return Ok(());
    }
    if c.lb(name.wrapping_add(2)) != 0 {
        return Ok(());
    }
    if c.lb(value) == 0 {
        return Ok(());
    }
    call_full(
        c,
        TAG_FIELD_SET_STRING,
        [
            sx(api.wrapping_add(BUDDY_STATUS)),
            BUDDY_RECORD_LEN,
            sx(name),
            sx(value),
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

/// `int BuddyApi_SetPresence(BuddyApiT* api, const char* resource, int show, int delay)`
/// (0x3f15c8): rebuild the presence record (+0x240: `RSRC` = `resource`, `SHOW` = the show name
/// for `show` 1..5, else entry 0 of the table at 0x4512c0). Without a scheduled send (+0x2c0
/// zero) one is scheduled `delay` ticks from now; a changed show (+0x2c4) is kept and due now.
/// When the send is due (now at or past it, unsigned 64-bit), the presence goes out
/// (`BuddyApi_SendPresence`). Returns 0.
pub fn buddy_api_set_presence(
    c: &mut Cpu,
    api: u32,
    resource: u32,
    show: u32,
    delay: u32,
) -> R<u32> {
    let aries = c.lw(api.wrapping_add(BUDDY_ARIES));
    let now = call_full(c, PROTO_ARIES_TICK, [aries, 0, 0, 0, 0, 0, 0, 0])?;
    let listed = sx(show.wrapping_sub(1)) < 5;
    let show_name = if listed {
        c.lw(BUDDY_SHOW_NAMES.wrapping_add(show.wrapping_shl(2)))
    } else {
        c.lw(BUDDY_SHOW_NAMES)
    };
    let record = api.wrapping_add(BUDDY_PRESENCE);
    c.sb(record, 0);
    call_full(
        c,
        TAG_FIELD_SET_STRING,
        [
            sx(record),
            BUDDY_PRESENCE_SIZE,
            sx(BUDDY_TAG_RSRC),
            sx(resource),
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        TAG_FIELD_SET_STRING,
        [
            sx(record),
            BUDDY_PRESENCE_SIZE,
            sx(BUDDY_TAG_SHOW),
            show_name,
            0,
            0,
            0,
            0,
        ],
    )?;
    let due = c.lw(api.wrapping_add(BUDDY_PRESENCE_DUE));
    let last_show = if due != 0 {
        c.lw(api.wrapping_add(BUDDY_PRESENCE_SHOW))
    } else {
        let new_due = sx((now as u32).wrapping_add(delay));
        c.sw(api.wrapping_add(BUDDY_PRESENCE_DUE), new_due);
        c.lw(api.wrapping_add(BUDDY_PRESENCE_SHOW))
    };
    let due_reloaded = if last_show == sx(show) {
        c.lw(api.wrapping_add(BUDDY_PRESENCE_DUE))
    } else {
        c.sw(api.wrapping_add(BUDDY_PRESENCE_SHOW), sx(show));
        c.sw(api.wrapping_add(BUDDY_PRESENCE_DUE), now);
        c.lw(api.wrapping_add(BUDDY_PRESENCE_DUE))
    };
    let early = now < due_reloaded;
    if !early {
        call_full(c, BUDDY_API_SEND_PRESENCE, [sx(api), 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(0)
}

// --- Messages and callbacks. -------------------------------------------------------------------

/// `int BuddyApi_Send(BuddyApiT* api, char* message, a2, a3, t0)` (0x3f16d8): send a message tag
/// record as a 'SEND' packet, recorded as the pending send (`a2`, `a3`, timeout `t0`). Refuses
/// (-3) a `BODY` of 64 or more characters and any non-empty `SUBJ`. Returns 0 when sent.
pub fn buddy_api_send(c: &mut Cpu, api: u32, message: u32, a2: u32, a3: u32, t0: u64) -> R<u32> {
    let body = call_full(
        c,
        TAG_FIELD_FIND,
        [sx(message), sx(BUDDY_TAG_BODY), 0, 0, 0, 0, 0, 0],
    )?;
    let body_len = call_full(
        c,
        TAG_FIELD_GET_STRING,
        [body, 0, 0, sx(BUDDY_STR_EMPTY), 0, 0, 0, 0],
    )?;
    if !((body_len as i64) < 64) {
        return Ok(BUDDY_ERR_NAME);
    }
    let subj = call_full(
        c,
        TAG_FIELD_FIND,
        [sx(message), sx(BUDDY_TAG_SUBJ), 0, 0, 0, 0, 0, 0],
    )?;
    let subj_len = call_full(
        c,
        TAG_FIELD_GET_STRING,
        [subj, 0, 0, sx(BUDDY_STR_EMPTY), 0, 0, 0, 0],
    )?;
    if (subj_len as i64) > 0 {
        return Ok(BUDDY_ERR_NAME);
    }
    call_full(
        c,
        BUDDY_API_SET_PENDING_OP,
        [sx(api), BUDDY_OP_KIND_SEND, sx(a2), sx(a3), t0, 0, 0, 0],
    )?;
    call_full(
        c,
        BUDDY_API_SEND_PACKET,
        [sx(api), sx(BUDDY_KIND_SEND), sx(message), 0, 0, 0, 0, 0],
    )?;
    Ok(0)
}

/// `void BuddyApi_SetCallback(BuddyApiT* api, EventProc proc, void* data)` (0x3f17c8): set the
/// event callback (+0x4b0) and its data (+0x4ac).
pub fn buddy_api_set_callback(c: &mut Cpu, api: u32, proc_: u32, data: u32) {
    c.sw(api.wrapping_add(BUDDY_MESSAGE_ARG), data as u64);
    c.sw(api.wrapping_add(BUDDY_MESSAGE_FN), proc_ as u64);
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

fn a_buddy_api_find(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_find(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_api_clear_presence(c: &mut Cpu) {
    buddy_api_clear_presence(c, arg(c, 0));
    ret(c);
}

fn a_buddy_api_set_presence_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_set_presence_text(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_buddy_api_set_presence_field(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_set_presence_field(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_buddy_api_set_presence(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_set_presence(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u32(c, ra, r);
}

fn a_buddy_api_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_send(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg64(c, 4));
    done_u32(c, ra, r);
}

fn a_buddy_api_set_callback(c: &mut Cpu) {
    buddy_api_set_callback(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_14d8, a_buddy_api_find, "BuddyApi_Find"),
    (
        0x003f_1538,
        a_buddy_api_clear_presence,
        "BuddyApi_ClearPresence",
    ),
    (
        0x003f_1548,
        a_buddy_api_set_presence_text,
        "BuddyApi_SetPresenceText",
    ),
    (
        0x003f_1578,
        a_buddy_api_set_presence_field,
        "BuddyApi_SetPresenceField",
    ),
    (
        0x003f_15c8,
        a_buddy_api_set_presence,
        "BuddyApi_SetPresence",
    ),
    (0x003f_16d8, a_buddy_api_send, "BuddyApi_Send"),
    (
        0x003f_17c8,
        a_buddy_api_set_callback,
        "BuddyApi_SetCallback",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `buddyapi_3`).
    const GATE: u32 = DATA + 0x2720;
    const MAGIC: u32 = 0x5e21_0003;

    // Controls and counters: DATA + 0x10000 .. 0x10100.
    const CTRL: u32 = DATA + 0x10000;
    const C_FIND: u32 = 0x00;
    const C_GET: u32 = 0x04;
    const C_STRNZCPY: u32 = 0x08;
    const C_SETSTRING: u32 = 0x0c;
    const C_PENDING: u32 = 0x10;
    const C_PACKET: u32 = 0x14;
    const C_SENDPRES: u32 = 0x18;
    const CFG_HASHFIND: u32 = 0x20;
    const CFG_LISTDATA: u32 = 0x28;
    const CFG_GET0: u32 = 0x30;
    const CFG_GET1: u32 = 0x38;
    const CFG_FIND0: u32 = 0x40;
    const CFG_FIND1: u32 = 0x48;
    const CFG_NOW: u32 = 0x50;

    // Call journals: DATA + 0x11000 .. 0x11140.
    const JOURNAL: u32 = DATA + 0x11000;
    const J_HASHFIND: u32 = 0x00;
    const J_LISTDATA: u32 = 0x10;
    const J_STRNZCPY: u32 = 0x20;
    const J_SETSTRING: u32 = 0x40;
    const J_FIND: u32 = 0x80;
    const J_GET: u32 = 0xa0;
    const J_PENDING: u32 = 0xe0;
    const J_PACKET: u32 = 0x110;
    const J_SENDPRES: u32 = 0x128;
    const J_ARIES: u32 = 0x130;

    /// The old vs typed return value comparison word.
    const RESULT: u32 = DATA + 0x12000;

    // Fixture objects: DATA + 0x12000 .. 0x40000.
    const STRINGS: u32 = DATA + 0x13000;
    const NAME_STR: u32 = STRINGS;
    const VALUE_STR: u32 = STRINGS + 0x40;
    const MSG_STR: u32 = STRINGS + 0x80;
    const PRES_TEXT: u32 = STRINGS + 0x200;
    const API: u32 = DATA + 0x20000;
    const ARIES_FIX: u32 = DATA + 0x21000;
    const LIST_DUMMY: u32 = DATA + 0x22000;
    const SHOW_PTRS: u32 = DATA + 0x30000;

    fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn journal(c: &mut Cpu, at: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at.wrapping_add(8 * i as u32), *v);
        }
    }

    fn next_count(c: &mut Cpu, off: u32) -> u32 {
        let n = c.bus.read32(CTRL + off);
        c.bus.write32(CTRL + off, n.wrapping_add(1));
        n
    }

    fn reset(c: &mut Cpu) {
        for off in [
            C_FIND,
            C_GET,
            C_STRNZCPY,
            C_SETSTRING,
            C_PENDING,
            C_PACKET,
            C_SENDPRES,
        ] {
            c.bus.write32(CTRL + off, 0);
        }
        for off in [
            CFG_HASHFIND,
            CFG_LISTDATA,
            CFG_GET0,
            CFG_GET1,
            CFG_FIND0,
            CFG_FIND1,
            CFG_NOW,
        ] {
            c.bus.write64(CTRL + off, 0);
        }
        for i in 0..(0x160u32 / 8) {
            c.bus.write64(JOURNAL + 8 * i, 0);
        }
        c.bus.write64(RESULT, 0);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_lobby_hash_find_str(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_hash_find_str),
                ssx3_ee::s14::f_003eec88__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        journal(c, JOURNAL + J_HASHFIND, &[a0, a1]);
        c.g[V0][0] = c.bus.read64(CTRL + CFG_HASHFIND);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_lobby_list_get_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_list_get_data),
                ssx3_ee::s14::f_003ee468__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        journal(c, JOURNAL + J_LISTDATA, &[a0, a1]);
        c.g[V0][0] = c.bus.read64(CTRL + CFG_LISTDATA);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tag_field_strnzcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_strnzcpy),
                ssx3_ee::s14::f_003ebb60__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        journal(c, JOURNAL + J_STRNZCPY, &[a0, a1, a2]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tag_field_set_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_set_string),
                ssx3_ee::s14::f_003ec180__generated,
            );
        }
        let n = next_count(c, C_SETSTRING);
        let slot = if n < 2 { n } else { 1 };
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        journal(c, JOURNAL + J_SETSTRING + 32 * slot, &[a0, a1, a2, a3]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_proto_aries_tick(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_proto_aries_tick),
                ssx3_ee::s14::f_003f5d88__generated,
            );
        }
        let a0 = c.g[A0][0];
        journal(c, JOURNAL + J_ARIES, &[a0]);
        c.g[V0][0] = c.bus.read64(CTRL + CFG_NOW);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_buddy_api_send_presence(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_buddy_api_send_presence),
                ssx3_ee::s14::f_003f0568__generated,
            );
        }
        next_count(c, C_SENDPRES);
        let a0 = c.g[A0][0];
        journal(c, JOURNAL + J_SENDPRES, &[a0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tag_field_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_find),
                ssx3_ee::s14::f_003eb6d8__generated,
            );
        }
        let n = next_count(c, C_FIND);
        let slot = if n < 2 { n } else { 1 };
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        journal(c, JOURNAL + J_FIND + 16 * slot, &[a0, a1]);
        c.g[V0][0] = c.bus.read64(CTRL + CFG_FIND0 + 8 * slot);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tag_field_get_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_field_get_string),
                ssx3_ee::s14::f_003ed378__generated,
            );
        }
        let n = next_count(c, C_GET);
        let slot = if n < 2 { n } else { 1 };
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        journal(c, JOURNAL + J_GET + 32 * slot, &[a0, a1, a2, a3]);
        c.g[V0][0] = c.bus.read64(CTRL + CFG_GET0 + 8 * slot);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_buddy_api_set_pending_op(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_buddy_api_set_pending_op),
                ssx3_ee::s14::f_003f0658__generated,
            );
        }
        next_count(c, C_PENDING);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        let t0 = c.g[T0][0];
        journal(c, JOURNAL + J_PENDING, &[a0, a1, a2, a3, t0]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_buddy_api_send_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_buddy_api_send_packet),
                ssx3_ee::s14::f_003f00d8__generated,
            );
        }
        next_count(c, C_PACKET);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        journal(c, JOURNAL + J_PACKET, &[a0, a1, a2]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EEC88),
                fake_lobby_hash_find_str,
                prev_cell(fake_lobby_hash_find_str),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE468),
                fake_lobby_list_get_data,
                prev_cell(fake_lobby_list_get_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EBB60),
                fake_tag_field_strnzcpy,
                prev_cell(fake_tag_field_strnzcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC180),
                fake_tag_field_set_string,
                prev_cell(fake_tag_field_set_string),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5D88),
                fake_proto_aries_tick,
                prev_cell(fake_proto_aries_tick),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F0568),
                fake_buddy_api_send_presence,
                prev_cell(fake_buddy_api_send_presence),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB6D8),
                fake_tag_field_find,
                prev_cell(fake_tag_field_find),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ED378),
                fake_tag_field_get_string,
                prev_cell(fake_tag_field_get_string),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F0658),
                fake_buddy_api_set_pending_op,
                prev_cell(fake_buddy_api_set_pending_op),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F00D8),
                fake_buddy_api_send_packet,
                prev_cell(fake_buddy_api_send_packet),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures and runners. -----------------------------------------------------------------

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        reset(c);
        arm(c);
        r
    }

    fn run_calls(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = base(c, seed, entry);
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
                let mut r = base(c, seed, entry);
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
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    result_pair!(
        old_find,
        new_find,
        ssx3_ee::s14::f_003f14d8__generated,
        a_buddy_api_find
    );
    result_pair!(
        old_set_presence,
        new_set_presence,
        ssx3_ee::s14::f_003f15c8__generated,
        a_buddy_api_set_presence
    );
    result_pair!(
        old_send,
        new_send,
        ssx3_ee::s14::f_003f16d8__generated,
        a_buddy_api_send
    );

    // --- BuddyApi_Find. ------------------------------------------------------------------------

    // Branches: no roster hash (no call, returns 0), null name (no call, 0), an unknown name
    // (HashFind 0, one call, 0), and a found handle in one-bucket/four-bucket paths (two calls,
    // returns the whole 64-bit ListGetData answer). The HashFind handle and ListGetData answer
    // vary over noncanonical high words, and both are journaled in full.
    #[test]
    fn buddy_api_find_boundary() {
        run_calls(old_find, new_find, 0x003f_14d8, 48, &|c, r, seed| {
            fill(c, r, API, 0x600 / 4);
            put_cstr(c, NAME_STR, b"ZOE");
            let hash = if seed % 6 == 0 {
                0u32
            } else {
                0x1234_5678u32 ^ seed.wrapping_mul(0x0101_0101)
            };
            c.bus.write32(API + BUDDY_ROSTER_HASH, hash);
            c.bus.write32(API + BUDDY_ROSTER_LIST, LIST_DUMMY);
            let hash_ans = if seed % 6 < 3 {
                0u64
            } else if (seed / 6) % 2 == 0 {
                0xffff_ffff_1234_5678
            } else {
                0x0000_0000_2222_3330
            };
            let list_ans = match (seed / 12) % 4 {
                0 => 0xffff_ffff_8000_1234u64,
                1 => 0x0000_0001_0000_0000,
                2 => 0x0000_0000_0080_0000,
                _ => 0x8000_0000_0000_0000,
            };
            c.bus.write64(CTRL + CFG_HASHFIND, hash_ans);
            c.bus.write64(CTRL + CFG_LISTDATA, list_ans);
            c.g[A0][0] = sx(API);
            c.g[A1][0] = sx(if seed % 6 == 1 { 0 } else { NAME_STR });
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- Presence leaves. ----------------------------------------------------------------------

    // Branches: none; two byte stores (status and presence text) for eight object offsets.
    #[test]
    fn buddy_api_clear_presence_boundary() {
        run_leaf(
            ssx3_ee::s14::f_003f1538__generated,
            a_buddy_api_clear_presence,
            0x003f_1538,
            16,
            &|c, r, seed| {
                fill(c, r, API, 0x600 / 4);
                let api = API + 0x20 * (seed % 8);
                c.g[A0][0] = sx(api);
            },
        );
    }

    // Branches: the enable byte at +0x2c8 zero (no call) and nonzero (TagFieldStrnzcpy with
    // dst +0x40, length 0x100, text). The journal holds the three consumed argument lanes.
    #[test]
    fn buddy_api_set_presence_text_boundary() {
        run_calls(
            ssx3_ee::s14::f_003f1548__generated,
            a_buddy_api_set_presence_text,
            0x003f_1548,
            32,
            &|c, r, seed| {
                fill(c, r, API, 0x600 / 4);
                put_cstr(c, PRES_TEXT, b"riding high");
                let on = if seed % 2 == 0 {
                    0u32
                } else {
                    1 + (seed % 0xff)
                };
                c.bus.write8(API + BUDDY_PRES, on as u8);
                c.g[A0][0] = sx(API);
                c.g[A1][0] = sx(PRES_TEXT);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // Branches: empty name, one-character name, longer-than-two name, two-character name with
    // empty value, and two-character name with a non-empty value (TagFieldSetString with record
    // +0x140, length 0x100, name and value). Both strings vary; all four call arguments are
    // journaled.
    #[test]
    fn buddy_api_set_presence_field_boundary() {
        run_calls(
            ssx3_ee::s14::f_003f1578__generated,
            a_buddy_api_set_presence_field,
            0x003f_1578,
            64,
            &|c, r, seed| {
                fill(c, r, API, 0x600 / 4);
                let name: &[u8] =
                    [&b""[..], b"a", b"abc", b"ab", b"ab", b"xy"][(seed % 6) as usize];
                let value: &[u8] = if seed % 4 == 0 {
                    &b""[..]
                } else {
                    [&b"green"[..], b"a b=c", b"0"][((seed / 4) % 3) as usize]
                };
                put_cstr(c, NAME_STR, name);
                put_cstr(c, VALUE_STR, value);
                c.g[A0][0] = sx(API);
                c.g[A1][0] = sx(VALUE_STR);
                c.g[A2][0] = sx(NAME_STR);
                c.g[A3][0] = 0;
            },
        );
    }

    // --- BuddyApi_SetPresence. -----------------------------------------------------------------

    // Branches: every show 0..6 and -1 (table entry 0 vs entry 1..5, including a high-bit table
    // word), every due word (0 schedules; 1, 0x7fff_ffff, 0x8000_0000 and 0xffff_fff0 do not),
    // the last show equal or different, every delay 0/1/0x10/0xffff_ffff and the now word over
    // canonical and noncanonical 64-bit values, so both the unsigned early-wait and send paths
    // run (0x8000_0000 due with a small now waits; a changed show due now sends). The journal
    // keeps both TagFieldSetString calls' four lanes, ProtoAriesTick's `a0` and the four lane
    // widths of the send-presence call.
    #[test]
    fn buddy_api_set_presence_boundary() {
        const SHOWS: [u32; 8] = [0, 1, 2, 3, 4, 5, 6, 0xffff_ffff];
        const DUES: [u32; 5] = [0, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_fff0];
        const DELAYS: [u32; 4] = [0, 1, 0x10, 0xffff_ffff];
        const NOWS: [u64; 8] = [
            0,
            5,
            0x10,
            0x7fff_ffff,
            0x0000_0000_8000_0000,
            0xffff_ffff_8000_0000,
            0x0000_0001_0000_0000,
            0xffff_ffff_ffff_ffff,
        ];
        run_calls(
            old_set_presence,
            new_set_presence,
            0x003f_15c8,
            160,
            &|c, r, seed| {
                fill(c, r, API, 0x600 / 4);
                fill(c, r, ARIES_FIX, 0x100 / 4);
                c.bus.write32(API + BUDDY_ARIES, ARIES_FIX);
                for i in 0..6u32 {
                    let ptr = if i == 5 {
                        0x8000_1234
                    } else {
                        SHOW_PTRS + 0x10 * i
                    };
                    c.bus.write32(BUDDY_SHOW_NAMES + 4 * i, ptr);
                }
                put_cstr(c, PRES_TEXT, b"lodge");
                let show = SHOWS[(seed % 8) as usize];
                let due = DUES[((seed / 8) % 5) as usize];
                let delay = DELAYS[((seed / 8) % 4) as usize];
                let now = NOWS[(seed % 8) as usize];
                let last = if (seed / 40) % 2 == 0 { show } else { show ^ 1 };
                c.bus.write64(CTRL + CFG_NOW, now);
                c.bus.write32(API + BUDDY_PRESENCE_DUE, due);
                c.bus.write32(API + BUDDY_PRESENCE_SHOW, last);
                c.g[A0][0] = sx(API);
                c.g[A1][0] = sx(PRES_TEXT);
                c.g[A2][0] = sx(show);
                c.g[A3][0] = sx(delay);
            },
        );
    }

    // --- BuddyApi_Send. ------------------------------------------------------------------------

    // Branches: BODY length -1, 0, 5, 62, 63, 64, 100 and 0x1_0000_0000 (64, 100 and the
    // noncanonical low-word 0 refuse), then SUBJ length -1, 0, 1, 5, 0x8000_0000 and
    // 0xffff_ffff_8000_0000 (positive refuses; negative/zero sends), with timeout 0/500 and
    // noncanonical high/low words. The tagged message pointer and both found handles vary over
    // noncanonical 64-bit values and are journaled in full, as are the pending-op `t0` lane and
    // the packet's three argument lanes.
    #[test]
    fn buddy_api_send_boundary() {
        const BODY: [u64; 8] = [(-1i64) as u64, 0, 5, 62, 63, 64, 100, 0x0000_0001_0000_0000];
        const SUBJ: [u64; 6] = [
            (-1i64) as u64,
            0,
            1,
            5,
            0x0000_0000_8000_0000,
            0xffff_ffff_8000_0000,
        ];
        const TIMEOUTS: [u64; 4] = [0, 500, 0x0000_0001_0000_0005, 0xffff_ffff_ffff_fffe];
        run_calls(old_send, new_send, 0x003f_16d8, 96, &|c, r, seed| {
            fill(c, r, API, 0x600 / 4);
            put_cstr(c, MSG_STR, b"USER=mac BODY=hello SUBJ= hey ");
            let body = BODY[(seed % 8) as usize];
            let subj = SUBJ[((seed / 8) % 6) as usize];
            let find0 = if seed % 5 == 0 {
                0u64
            } else {
                0xffff_ffff_0000_1230u64 + seed as u64
            };
            let find1 = if seed % 7 == 0 {
                0u64
            } else {
                0x0000_0002_0000_4560u64 + seed as u64
            };
            c.bus.write64(CTRL + CFG_FIND0, find0);
            c.bus.write64(CTRL + CFG_FIND1, find1);
            c.bus.write64(CTRL + CFG_GET0, body);
            c.bus.write64(CTRL + CFG_GET1, subj);
            let arg = 0x1234_0000u32 + seed.wrapping_mul(3);
            let cb = 0x2345_0000u32 + seed.wrapping_mul(5);
            let timeout = TIMEOUTS[((seed / 8) % 4) as usize];
            c.g[A0][0] = sx(API);
            c.g[A1][0] = sx(MSG_STR);
            c.g[A2][0] = sx(arg);
            c.g[A3][0] = sx(cb);
            c.g[T0][0] = timeout;
        });
    }

    // --- BuddyApi_SetCallback. -----------------------------------------------------------------

    // Branches: none; two stores (data at +0x4ac, proc at +0x4b0) for eight object offsets.
    #[test]
    fn buddy_api_set_callback_boundary() {
        run_leaf(
            ssx3_ee::s14::f_003f17c8__generated,
            a_buddy_api_set_callback,
            0x003f_17c8,
            16,
            &|c, r, seed| {
                fill(c, r, API, 0x600 / 4);
                let api = API + 0x20 * (seed % 8);
                c.g[A0][0] = sx(api);
                c.g[A1][0] = sx(0x1234_0000 + seed);
                c.g[A2][0] = sx(0x5678_0000 + seed);
                c.g[A3][0] = 0;
            },
        );
    }
}
