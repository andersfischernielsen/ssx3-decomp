//! `tagsunk_13` (dirtysock, `src/dirtysock/tagsunk.cpp`), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-tagsunk-13`): the `LobbyMan` constructor/destructor and
//! the room-list/rank-list-changed event posters.
//!
//! The `LobbyMan` object, the event nodes and the `std::list` head node stay in guest RAM at
//! their addresses and layouts because other areas and register-level code read them; fields
//! are reached through the named offsets below (`include/online/lobbyman.h`). Calls to every
//! other function stay `gcall`/`call_full` by address (including same-unit functions in other
//! tagsunk lists) so the call logs match the old bodies'; whole 64-bit lanes the old bodies
//! forward (`LobbyMan_Disconnect`, `LobbyMan_ResetAccountInfo`, the deleting `operator delete`)
//! are preserved with [`call_full`].
//!
//! The destructor destroys each account's five string members (`mName`..`mParentMail`) and its
//! four `mNameOptions` array elements (the array elements with flags 0, the members with flags
//! 2), the event list (clear + delete the head node), the server/opponent/match/room/persona
//! strings, the personas array, and the user name/password, then deletes `self` when
//! `flags & 1`. Its compiler-emitted guards comparing computed member addresses (`self+0x2c4`,
//! `self+0x274`, `self+0x70`) against zero and against the past-the-end address are kept; they
//! are false for every valid object.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery in the constructor loops (native code charges no cycles, so the 60 Hz
//! fixtures never make an event due), and stale argument lanes of callees that ignore them.
//! Kernel services: none (all callees are guest functions).

use crate::abi::arg64;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const LOBBY_MAN_INIT_STRING_FIELDS: u32 = 0x0026_8890;
const LOBBY_MAN_RESET_ACCOUNT_INFO: u32 = 0x0026_0f10;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const C_BX_STRING_DTOR: u32 = 0x0031_8260;
const STD_LIST_CLEAR: u32 = 0x001d_b718;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest constants and object layout (`include/online/lobbyman.h`). -------------------------

/// Shared empty-string table pointer in `gp`-relative space.
const GP_EMPTY_STRING: u32 = 0x0da0;
/// `"ps2ssx04.ea.com"` passed to `mServerName`'s constructor.
const LOBBY_SERVER_HOST: u32 = 0x0048_07d8;
/// Allocator tags stored in the event record and the list head node.
const NET_EVENT_TAG: u32 = 0x0048_0488;
const STL_BLOCK_TAG: u32 = 0x0048_04a8;
/// Vtable pointer written into a posted `online::Event`.
const NET_EVENT_VTABLE: u32 = 0x0048_12b0;

const STATE: u32 = 0x000;
const SERVER_ADDR: u32 = 0x004;
const AUTHENTICATED: u32 = 0x008;
const LOGGED_IN: u32 = 0x00c;
const DISCONNECTED: u32 = 0x010;
const USE_CACHED_ADDR: u32 = 0x014;
const HAVE_CPAT: u32 = 0x018;
const FINDING_PLAYER: u32 = 0x044;
const USER_NAME: u32 = 0x048;
const PASSWORD: u32 = 0x04c;
const LOBBY_API: u32 = 0x054;
const HOST_LOOKUP: u32 = 0x058;
const ROOM_LIST: u32 = 0x05c;
const USER_LIST: u32 = 0x060;
const RANK_LIST: u32 = 0x064;
const NUM_PERSONAS: u32 = 0x06c;
const PERSONAS: u32 = 0x070;
const PERSONA: u32 = 0x080;
const ROOM_NAME: u32 = 0x084;
const MATCH_GAME_NAME: u32 = 0x088;
const MATCH_CHALLENGE: u32 = 0x08c;
const MATCH_HOST: u32 = 0x090;
const MATCH_OPPO: u32 = 0x094;
const OPPONENT: u32 = 0x098;
const AUTH: u32 = 0x09c;
const SERVER_NAME: u32 = 0x0e8;
/// `mEventList` (`tLobbyEventList`): allocator word at `+0`, head node pointer at `+4`.
const EVENT_LIST: u32 = 0x0ec;
const EVENT_LIST_HEAD: u32 = 0x0f0;
const CONFIG: u32 = 0x0f4;
const RANK_SLOT: u32 = 0x0f8;
const UNK_0FC: u32 = 0x0fc;
const SLOT_TAG: u32 = 0x100;
/// `mRankSnapshot[29]` starts at `0x1ec` and ends at `0x25c`.
const RANK_SNAPSHOT_LAST: u32 = 0x25c;
const RANK_SNAPSHOT_COUNT: u32 = 29;
const NEW_ACCOUNT: u32 = 0x260;
const ACCOUNT: u32 = 0x2b0;

/// `tLobbyAccount` string member offsets.
/// `mNameOptions[4]` starts at `0x14` and ends at `0x20`.
const ACCOUNT_NAME_OPTIONS: u32 = 0x14;

/// Event record/list node fields: `online::Event` (kind, vtable), list node
/// `{next, prev, event}`.
const EVENT_VTABLE: u32 = 0x4;
const NODE_NEXT: u32 = 0x0;
const NODE_PREV: u32 = 0x4;
const NODE_EVENT: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

/// `gp + off` as a guest address.
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Destroy an account's four `mNameOptions` array elements (flags 0) and then its five string
/// members (flags 2), in the exact order the old destructor does. The compiler's guards on the
/// computed option-array address (`options == 0 || options == past-the-end`) are kept.
fn destroy_account(c: &mut Cpu, base: u32) -> R<()> {
    let options = base.wrapping_add(ACCOUNT_NAME_OPTIONS);
    if options != 0 && options != base.wrapping_add(ACCOUNT_NAME_OPTIONS + 0x10) {
        for i in (0..4u32).rev() {
            let a = options.wrapping_add(4 * i);
            gcall(c, C_BX_STRING_DTOR, [a, 0])?;
        }
    }
    for off in [0x10u32, 0x0c, 0x08, 0x04, 0x00] {
        gcall(c, C_BX_STRING_DTOR, [base.wrapping_add(off), 2])?;
    }
    Ok(())
}

// --- LobbyMan_ctor (0x2594d0). -----------------------------------------------------------------

/// `LobbyMan* LobbyMan_ctor(LobbyMan* self)` (0x2594d0): zero the state/handle words, point the
/// embedded strings at the shared empty string, build `mServerName` from `"ps2ssx04.ea.com"`,
/// allocate and self-link the event-list head node, construct both account forms' string
/// fields, zero the 29 rank-snapshot slots, reset the new-account form, and return `self`.
pub fn lobby_man_ctor(c: &mut Cpu, self_: u64) -> R<u64> {
    let s = self_ as u32;
    let empty_at = gp(c, GP_EMPTY_STRING);
    let empty = c.lw(empty_at);
    for off in [
        STATE,
        SERVER_ADDR,
        AUTHENTICATED,
        LOGGED_IN,
        DISCONNECTED,
        USE_CACHED_ADDR,
        HAVE_CPAT,
        FINDING_PLAYER,
    ] {
        c.sw(s.wrapping_add(off), 0);
    }
    c.sw(s.wrapping_add(USER_NAME), empty);
    c.sw(s.wrapping_add(PASSWORD), empty);
    for off in [
        LOBBY_API,
        HOST_LOOKUP,
        ROOM_LIST,
        USER_LIST,
        RANK_LIST,
        NUM_PERSONAS,
    ] {
        c.sw(s.wrapping_add(off), 0);
    }
    // Inlined std::array default-construct: the four mPersonas strings.
    for i in 0..4u32 {
        c.sw(s.wrapping_add(PERSONAS + 4 * i), empty);
    }
    let empty_at = gp(c, GP_EMPTY_STRING);
    let empty = c.lw(empty_at);
    c.sw(s.wrapping_add(AUTH), empty);
    for off in [
        PERSONA,
        ROOM_NAME,
        MATCH_GAME_NAME,
        MATCH_CHALLENGE,
        MATCH_HOST,
        MATCH_OPPO,
        OPPONENT,
    ] {
        c.sw(s.wrapping_add(off), empty);
    }
    gcall(
        c,
        C_BX_STRING_CTOR_CSTR,
        [s.wrapping_add(SERVER_NAME), LOBBY_SERVER_HOST],
    )?;
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x0c, sx(STL_BLOCK_TAG), 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    c.sw(s.wrapping_add(EVENT_LIST_HEAD), alloc);
    let node = c.lw(s.wrapping_add(EVENT_LIST_HEAD)) as u32;
    c.sw(node, alloc);
    let node_prev = c.lw(s.wrapping_add(EVENT_LIST_HEAD)) as u32;
    let node_next = c.lw(s.wrapping_add(EVENT_LIST_HEAD));
    c.sw(node_prev.wrapping_add(NODE_PREV), node_next);
    for off in [CONFIG, RANK_SLOT, UNK_0FC, SLOT_TAG] {
        c.sw(s.wrapping_add(off), 0);
    }
    gcall(
        c,
        LOBBY_MAN_INIT_STRING_FIELDS,
        [s.wrapping_add(NEW_ACCOUNT)],
    )?;
    gcall(c, LOBBY_MAN_INIT_STRING_FIELDS, [s.wrapping_add(ACCOUNT)])?;
    for i in 0..RANK_SNAPSHOT_COUNT {
        c.sw(s.wrapping_add(RANK_SNAPSHOT_LAST).wrapping_sub(4 * i), 0);
    }
    call_full(
        c,
        LOBBY_MAN_RESET_ACCOUNT_INFO,
        [self_, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(self_)
}

// --- LobbyMan_dtor (0x259628). -----------------------------------------------------------------

/// `void LobbyMan_dtor(LobbyMan* self, int flags)` (0x259628): disconnect, destroy the account
/// forms, the event list, every embedded string and the persona array, and delete `self` when
/// `flags & 1`. The returned value is the old body's leftover `v0`: zero when `self` is kept,
/// otherwise the answer of the deleting `operator delete` call.
pub fn lobby_man_dtor(c: &mut Cpu, self_: u64, flags: u64) -> R<u64> {
    let s = self_ as u32;
    let _ = call_full(c, LOBBY_MAN_DISCONNECT, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    destroy_account(c, s.wrapping_add(ACCOUNT))?;
    destroy_account(c, s.wrapping_add(NEW_ACCOUNT))?;
    gcall(c, STD_LIST_CLEAR, [s.wrapping_add(EVENT_LIST)])?;
    let head = c.lw(s.wrapping_add(EVENT_LIST_HEAD));
    gcall(c, OPERATOR_DELETE, [head as u32])?;
    for off in [
        SERVER_NAME,
        AUTH,
        OPPONENT,
        MATCH_OPPO,
        MATCH_HOST,
        MATCH_CHALLENGE,
        MATCH_GAME_NAME,
        ROOM_NAME,
        PERSONA,
    ] {
        gcall(c, C_BX_STRING_DTOR, [s.wrapping_add(off), 2])?;
    }
    let personas = s.wrapping_add(PERSONAS);
    if personas != 0 && personas != s.wrapping_add(PERSONA) {
        for i in (0..4u32).rev() {
            gcall(c, C_BX_STRING_DTOR, [personas.wrapping_add(4 * i), 0])?;
        }
    }
    for off in [PASSWORD, USER_NAME] {
        gcall(c, C_BX_STRING_DTOR, [s.wrapping_add(off), 2])?;
    }
    if flags & 1 != 0 {
        let v = call_full(c, OPERATOR_DELETE, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(v)
    } else {
        Ok(0)
    }
}

// --- LobbyMan_OnRoomListChanged / OnRankListChanged (0x2599b0 / 0x259a60). ---------------------

const ROOM_LIST_CHANGED_KIND: u32 = 0x0e0;
const RANK_LIST_CHANGED_KIND: u32 = 0x0e1;

/// Shared body of the two "list changed" event posters: allocate an 8-byte `online::Event`
/// (`{kind, vtable}`), read the current list head, allocate a 12-byte list node
/// (`{next, prev, event}`), set its event word, and splice it in before the head node's prev
/// (at the tail). Returns the list head as the old body leaves it in `v0`.
fn lobby_list_changed(c: &mut Cpu, self_: u64, kind: u32) -> R<u64> {
    let s = self_ as u32;
    let event = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x08, sx(NET_EVENT_TAG), 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let head = c.lw(s.wrapping_add(EVENT_LIST_HEAD));
    c.sw(event as u32, kind as u64);
    c.sw(
        (event as u32).wrapping_add(EVENT_VTABLE),
        sx(NET_EVENT_VTABLE),
    );
    let node = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x0c, sx(STL_BLOCK_TAG), 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let node_lo = node as u32;
    let event_at = sx(node_lo.wrapping_add(NODE_EVENT));
    if event_at != 0 {
        c.sw(node_lo.wrapping_add(NODE_EVENT), event);
    }
    let head_lo = head as u32;
    c.sw(node_lo.wrapping_add(NODE_NEXT), head);
    let tail = c.lw(head_lo.wrapping_add(NODE_PREV));
    c.sw(node_lo.wrapping_add(NODE_PREV), tail);
    let tail_again = c.lw(head_lo.wrapping_add(NODE_PREV));
    c.sw(tail_again as u32, node);
    c.sw(head_lo.wrapping_add(NODE_PREV), node);
    Ok(head)
}

/// `void LobbyMan_OnRoomListChanged(LobbyMan* self)` (0x2599b0): post a kind-0xE0
/// room-list-changed event to the lobby message list at `self+0xF0`.
pub fn lobby_man_on_room_list_changed(c: &mut Cpu, self_: u64) -> R<u64> {
    lobby_list_changed(c, self_, ROOM_LIST_CHANGED_KIND)
}

/// `void LobbyMan_OnRankListChanged(LobbyMan* self)` (0x259a60): post a kind-0xE1
/// rank-list-changed event to the lobby message list at `self+0xF0`.
pub fn lobby_man_on_rank_list_changed(c: &mut Cpu, self_: u64) -> R<u64> {
    lobby_list_changed(c, self_, RANK_LIST_CHANGED_KIND)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_room_list_changed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_room_list_changed(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_rank_list_changed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_rank_list_changed(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_94d0, a_lobby_man_ctor, "LobbyMan_ctor"),
    (0x0025_9628, a_lobby_man_dtor, "LobbyMan_dtor"),
    (
        0x0025_99b0,
        a_lobby_man_on_room_list_changed,
        "LobbyMan_OnRoomListChanged",
    ),
    (
        0x0025_9a60,
        a_lobby_man_on_rank_list_changed,
        "LobbyMan_OnRankListChanged",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_13`).
    const GATE: u32 = DATA + 0x29a0;
    const MAGIC: u32 = 0x5e21_002b;

    // Fixture script/answer words: DATA + 0x10000 .. 0x10100.
    const CFG: u32 = DATA + 0x10000;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_ANS: u32 = 0x08; // 4 * u64
    const CFG_VOID_ANS: u32 = 0x28;
    const CFG_ALLOC_MUTATE_AT: u32 = 0x30;
    const CFG_ALLOC_MUTATE_ADDR: u32 = 0x34;
    const CFG_ALLOC_MUTATE_VAL: u32 = 0x38;
    const CFG_CLEAR_MUTATE: u32 = 0x3c;
    const CFG_CLEAR_MUTATE_ADDR: u32 = 0x40;
    const CFG_CLEAR_MUTATE_VAL: u32 = 0x44;

    const RESULT: u32 = DATA + 0x12000;

    // Fixture objects: DATA + 0x20000 .. 0x25000.
    const SELF: u32 = DATA + 0x20000;
    const EMPTY_PTR: u32 = DATA + 0x21000;
    const HEAP: u32 = DATA + 0x22000;

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn clear_args(c: &mut Cpu) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(seed.wrapping_mul(8)));
        clear_args(c);
        for i in 0..(0x100u32 / 4) {
            c.bus.write32(CFG.wrapping_add(4 * i), 0);
        }
        c.bus.write64(RESULT, 0);
        r
    }

    fn clobber(c: &mut Cpu, v: u64) {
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
        if n == c.bus.read32(CFG + CFG_ALLOC_MUTATE_AT) {
            let addr = c.bus.read32(CFG + CFG_ALLOC_MUTATE_ADDR);
            let val = c.bus.read32(CFG + CFG_ALLOC_MUTATE_VAL);
            c.bus.write32(addr, val);
        }
        clobber(c, v);
    }

    fn fake_list_clear(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_clear),
                ssx3_ee::s04::f_001db718__generated,
            );
        }
        if c.bus.read32(CFG + CFG_CLEAR_MUTATE) != 0 {
            let addr = c.bus.read32(CFG + CFG_CLEAR_MUTATE_ADDR);
            let val = c.bus.read32(CFG + CFG_CLEAR_MUTATE_VAL);
            c.bus.write32(addr, val);
        }
        let v = c.bus.read64(CFG + CFG_VOID_ANS);
        clobber(c, v);
    }

    macro_rules! void_fake {
        ($name:ident, $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let v = c.bus.read64(CFG + CFG_VOID_ANS);
                clobber(c, v);
            }
        };
    }

    void_fake!(fake_ctor_cstr, s10, f_003182d8__generated);
    void_fake!(fake_string_dtor, s10, f_00318260__generated);
    void_fake!(fake_operator_delete, s10, f_00317e50__generated);
    void_fake!(fake_init_string_fields, s07, f_00268890__generated);
    void_fake!(fake_reset_account_info, s06, f_00260f10__generated);
    void_fake!(fake_disconnect, s06, f_0025b800__generated);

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
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003182D8),
                fake_ctor_cstr,
                prev_cell(fake_ctor_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
                fake_string_dtor,
                prev_cell(fake_string_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00268890),
                fake_init_string_fields,
                prev_cell(fake_init_string_fields),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00260F10),
                fake_reset_account_info,
                prev_cell(fake_reset_account_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025B800),
                fake_disconnect,
                prev_cell(fake_disconnect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001DB718),
                fake_list_clear,
                prev_cell(fake_list_clear),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s06::f_002594d0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor(c: &mut Cpu) {
        a_lobby_man_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s06::f_00259628__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dtor(c: &mut Cpu) {
        a_lobby_man_dtor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_room_changed(c: &mut Cpu) {
        ssx3_ee::s06::f_002599b0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_room_changed(c: &mut Cpu) {
        a_lobby_man_on_room_list_changed(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_rank_changed(c: &mut Cpu) {
        ssx3_ee::s06::f_00259a60__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_rank_changed(c: &mut Cpu) {
        a_lobby_man_on_rank_list_changed(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn seed_alloc_answers(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(CFG + CFG_ALLOC_CNT, 0);
        for i in 0..4u32 {
            let low = match seed.wrapping_add(i) % 4 {
                0 => HEAP + 0x40 + 0x10 * i,
                1 => HEAP + 0x100 + 0x20 * i,
                2 => EMPTY_PTR + 0x10 * i,
                _ => HEAP + 0x300 + 0x10 * i,
            };
            let ans = match seed % 3 {
                0 => low as u64,
                1 => (rand64(r) & 0xffff_ffff_0000_0000) | low as u64,
                _ => (0xffff_ffff_0000_0000u64) | low as u64,
            };
            c.bus.write64(CFG + CFG_ALLOC_ANS + 8 * i as u32, ans);
        }
        c.bus.write64(CFG + CFG_VOID_ANS, rand64(r));
        c.bus.write32(CFG + CFG_ALLOC_MUTATE_AT, 0xffff_ffff);
        c.bus.write32(CFG + CFG_ALLOC_MUTATE_ADDR, 0);
        c.bus.write32(CFG + CFG_ALLOC_MUTATE_VAL, 0);
        c.bus.write32(CFG + CFG_CLEAR_MUTATE, 0);
        c.bus.write32(CFG + CFG_CLEAR_MUTATE_ADDR, 0);
        c.bus.write32(CFG + CFG_CLEAR_MUTATE_VAL, 0);
    }

    // --- LobbyMan_ctor (0x2594d0). -------------------------------------------------------------
    // Branches: both constructor loops (4 persona words, 29 rank-snapshot words); all fields
    // written (state/handle words, string fields, empty-string table reload, server host ctor,
    // allocator head node self-links, two InitStringFields calls, ResetAccountInfo). The shared
    // empty-string pointer is exercised with a high-bit value; self is passed with canonical and
    // noncanonical high words (returned whole in v0); allocator answers carry noncanonical high
    // words to prove low-word-only storage.

    #[test]
    fn lobby_man_ctor_boundary() {
        const ENTRY: u32 = 0x0025_94d0;
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = base(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x340);
            fill(c, &mut r, HEAP, 0x500);
            let empty = match seed % 4 {
                0 => EMPTY_PTR,
                1 => 0x8000_0000u32 | EMPTY_PTR,
                2 => 0xffff_0000u32 | EMPTY_PTR,
                _ => 0xdead_beef,
            };
            c.bus.write32(GAME_GP + GP_EMPTY_STRING, empty);
            let self_ = match seed % 4 {
                0 => SELF as u64,
                1 => 0x1234_5678_0000_0000u64 | SELF as u64,
                2 => 0xffff_ffff_0000_0000u64 | SELF as u64,
                _ => sx(SELF) | (rand64(&mut r) & 0xffff_ffff_0000_0000),
            };
            c.g[A0][0] = self_;
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            seed_alloc_answers(c, &mut r, seed);
            arm(c);
        });
    }

    // --- LobbyMan_dtor (0x259628). -------------------------------------------------------------
    // Branches: disconnect, both account loops (4 option elements with flags 0, 5 members with
    // flags 2), event list clear (with a call that mutates the saved head word to prove the
    // reload order) and delete of the head node, all embedded string dtors, the personas array
    // loop, user name/password dtors, and the flags&1 delete-self branch both ways; self is
    // passed whole with canonical and noncanonical high words (forwarded whole to Disconnect and
    // operator_delete), flags include high bits and both low-bit values. The compiler's
    // impossible null/equal guards on computed member addresses (self+0x2c4, self+0x274,
    // self+0x70) are not taken by a valid object.

    #[test]
    fn lobby_man_dtor_boundary() {
        const ENTRY: u32 = 0x0025_9628;
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = base(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x340);
            fill(c, &mut r, HEAP, 0x500);
            let self_ = match seed % 4 {
                0 => SELF as u64,
                1 => 0x1234_5678_0000_0000u64 | SELF as u64,
                2 => 0xffff_ffff_0000_0000u64 | SELF as u64,
                _ => sx(SELF) | (rand64(&mut r) & 0xffff_ffff_0000_0000),
            };
            let flags = match (seed / 2) % 6 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_ffff,
                _ => rand64(&mut r),
            };
            c.g[A0][0] = self_;
            c.g[A1][0] = flags;
            c.bus
                .write32(SELF.wrapping_add(EVENT_LIST_HEAD), HEAP + 0x200);
            seed_alloc_answers(c, &mut r, seed);
            if seed % 2 == 0 {
                // The clear call replaces the head node pointer; both sides must read it after.
                c.bus.write32(CFG + CFG_CLEAR_MUTATE, 1);
                c.bus
                    .write32(CFG + CFG_CLEAR_MUTATE_ADDR, SELF + EVENT_LIST_HEAD);
                c.bus.write32(CFG + CFG_CLEAR_MUTATE_VAL, HEAP + 0x380);
            }
            arm(c);
        });
    }

    fn setup_list_changed(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = base(c, seed, entry);
        fill(c, &mut r, SELF, 0x340);
        fill(c, &mut r, HEAP, 0x500);
        let self_ = match seed % 4 {
            0 => SELF as u64,
            1 => 0x1234_5678_0000_0000u64 | SELF as u64,
            2 => 0xffff_ffff_0000_0000u64 | SELF as u64,
            _ => sx(SELF) | (rand64(&mut r) & 0xffff_ffff_0000_0000),
        };
        c.g[A0][0] = self_;
        let head = match seed % 4 {
            0 => HEAP + 0x80,
            1 => HEAP + 0x120,
            2 => HEAP + 0x1c0,
            _ => DATA + 0x23000,
        };
        let tail = match (seed / 3) % 3 {
            0 => head,
            1 => HEAP + 0x240,
            _ => HEAP + 0x340,
        };
        c.bus.write32(SELF + EVENT_LIST_HEAD, head);
        c.bus.write32(head + NODE_PREV, tail);
        c.bus.write32(tail + NODE_NEXT, head);
        seed_alloc_answers(c, &mut r, seed);
        // Event pointer at answer 0, list node pointer at answer 1.
        let event = HEAP + 0x40 + 0x10 * (seed % 4);
        let node = HEAP + 0x100 + 0x10 * ((seed / 2) % 4);
        for (i, low) in [event, node].into_iter().enumerate() {
            let ans = match seed % 3 {
                0 => low as u64,
                1 => (rand64(&mut r) & 0xffff_ffff_0000_0000) | low as u64,
                _ => 0xffff_ffff_0000_0000u64 | low as u64,
            };
            c.bus.write64(CFG + CFG_ALLOC_ANS + 8 * i as u32, ans);
        }
        if seed % 2 == 0 {
            // The second allocation changes the list head word after the old body saved it;
            // both sides must splice and return the saved head.
            c.bus.write32(CFG + CFG_ALLOC_MUTATE_AT, 1);
            c.bus
                .write32(CFG + CFG_ALLOC_MUTATE_ADDR, SELF + EVENT_LIST_HEAD);
            c.bus.write32(CFG + CFG_ALLOC_MUTATE_VAL, HEAP + 0x3c0);
        }
        arm(c);
        r
    }

    // --- LobbyMan_OnRoomListChanged (0x2599b0). ------------------------------------------------
    // Branches: allocator event/node answers (with noncanonical high words), the node+8 nonzero
    // store, head/tail relation empty and non-empty, allocator mutation of the list head word
    // during the second allocation (saved head used for the splice and returned in v0), both
    // event kinds. The impossible node+8 == 0 guard (an allocation answer of 0xfffffff8, which is
    // then dereferenced) is not exercised.

    #[test]
    fn lobby_man_on_room_list_changed_boundary() {
        const ENTRY: u32 = 0x0025_99b0;
        fakes::boundary(old_room_changed, new_room_changed, 48, &|c, seed| {
            let _ = setup_list_changed(c, seed, ENTRY);
        });
    }

    // --- LobbyMan_OnRankListChanged (0x259a60). -----------------------------------------------
    // Same branches as OnRoomListChanged with event kind 0xE1.

    #[test]
    fn lobby_man_on_rank_list_changed_boundary() {
        const ENTRY: u32 = 0x0025_9a60;
        fakes::boundary(old_rank_changed, new_rank_changed, 48, &|c, seed| {
            let _ = setup_list_changed(c, seed, ENTRY);
        });
    }
}
