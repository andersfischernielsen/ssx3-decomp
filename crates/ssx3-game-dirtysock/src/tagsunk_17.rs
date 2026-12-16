//! `tagsunk_17` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-17`): the lobby connection-reply and create-account-reply
//! callbacks.
//!
//! `LobbyMan` state stays in guest RAM at its real address and layout, reached through the named
//! field offsets below. Calls to every other function stay guest calls by address so the call
//! logs match the generated twins' (same-unit functions included). The success and failure
//! replies share one typed list-insert tail; the old body's private stack word holding the event
//! head is a Rust value.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! passed across calls; the old register-level bodies stay in `ssx3-game`):
//! - `LobbyMan_CreateAccount` (0x0025b9c8): its `0x2b0`-byte frame holds the tag record `buf` at
//!   `sp+0` (`0x200` bytes), initialised with a NUL byte by typed code and written across legacy
//!   `TagFieldSetString` (0x003ec180) calls, then passed as `a3` to legacy `LobbyMan_SendRequest`
//!   (0x0025b608); the formatted `sprintf` (0x00417828) lines at `sp+0x200`, `sp+0x210` and
//!   `sp+0x220` are written by legacy `sprintf` and passed to `TagFieldSetString`. Frontier:
//!   `buf` at `frame+0` and the three formatted lines at `frame+0x200`, `frame+0x210`,
//!   `frame+0x220`.
//! - `LobbyMan_SendLostByEmail` (0x0025c1e0): its `0x260`-byte frame's `0x200`-byte tag `buf` at
//!   `sp+0` is written by legacy `TagFieldSetString` (0x003ec180) and passed as `a3` to legacy
//!   `LobbyMan_SendRequest` (0x0025b608). Frontier: `buf` at `frame+0`.
//! - `LobbyMan_SendLostByName` (0x0025c3f8): same `0x260`-byte frame and `buf` at `sp+0`,
//!   written by legacy `TagFieldSetString` (0x003ec180) and passed as `a3` to legacy
//!   `LobbyMan_SendRequest` (0x0025b608). Frontier: `buf` at `frame+0`.
//! - `LobbyMan_Login` (0x0025c610): its `0x2c0`-byte frame's `0x200`-byte `"auth"` tag `buf` at
//!   `sp+0` is written across legacy `TagFieldSetString` (0x003ec180) and `TagFieldSetNumber`
//!   (0x003ebe40) calls and passed as `a3` to legacy `LobbyMan_SendRequest` (0x0025b608).
//!   Frontier: `buf` at `frame+0`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! and stale argument registers for callees that ignore them. The impossible placement-new guard
//! `node + 8 == 0` (an allocation answer of `0xfffffff8`) is kept as a typed branch but is
//! unreachable for a valid allocation. Kernel services: none.

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, Cpu};
use ssx3_ee_rt::funcs::GuestFn;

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
    let head;
    let list_node;
    if status == 0 {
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
        head = h;
        list_node = node;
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
        head = h;
        list_node = node;
    }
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
    let head;
    let list_node;
    if status == 0 {
        let node = gcall(c, EA_MEM_ALLOC, [8, ALLOC_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let h = rd32(c, this_lo.wrapping_add(L_EVENT_HEAD));
        wr32(c, node, 0xcb);
        wr32(c, node.wrapping_add(4), EVENT_VTABLE);
        let list = gcall(c, EA_MEM_ALLOC, [0xc, ALLOC_LIST_TAG, ALLOC_FLAGS, 0])?;
        let probe = list.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, node);
        }
        head = h;
        list_node = list;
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
        head = h;
        list_node = list;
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
        head = h;
        list_node = list;
    }
    let h = head;
    wr32(c, list_node, h);
    let next = rd32(c, h.wrapping_add(4));
    wr32(c, list_node.wrapping_add(4), next);
    let prev = rd32(c, h.wrapping_add(4));
    wr32(c, prev, list_node);
    wr32(c, h.wrapping_add(4), list_node);
    Ok(head)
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
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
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
}
