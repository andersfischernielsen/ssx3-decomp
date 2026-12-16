//! `buddyapi_2` (dirtysock, `src/dirtysock/buddyapi.cpp`), native (cluster n21, list
//! `list-n21-dirtysock-buddyapi-2`): `BuddyApi_Disconnect` and `BuddyApi_FlushRoster`.
//!
//! The `BuddyApiT` object stays in guest RAM at its address and layout because other areas are
//! still register-level; its fields are reached through the named offsets below. Calls to every
//! other function stay `gcall`/`call_ptr` by address so the call logs match the generated body's.
//!
//! `BuddyApi_FlushRoster` builds its 16-byte roster message (`{ 'rost', 0, 0, list }`) itself and
//! lends it to the single roster-callback call; the record lives in a scratch frame of the old
//! size (`0x30`) below `sp` and is restored when the body completes (left lowered on an unwind,
//! as the old generated epilogue did). The loop keeps `back_edge_unwinds` at the old resume head
//! `0x3f0c08`; a non-entry resume is handed to the generated body through `jump_out`.
//!
//! Held under Rule 4 (the old register-level bodies stay in `ssx3-game`):
//! - `BuddyApi_Connect` (0x003f08e8): its old `0x2a0` frame holds a 0x100-byte copy of the login
//!   at `sp+0x100`, written by legacy `strncpy` (0x416ce0) and read by legacy `strchr`
//!   (0x416404), with typed code writing the NUL at the found colon and reading back the byte at
//!   `colon+1` to test `$`; a second 0x100-byte buffer at `sp+0` is written by legacy
//!   `TagFieldStrnzcpy` (0x3ebb60) and consumed across calls by legacy `strlen` (0x416810),
//!   `strcat` (0x4162d0) and `TagFieldSetString` (0x3ec180).
//! - `BuddyApi_GetRoster` (0x003f0c90): its old `0x180` frame holds the 0x100-byte `RGET` tag
//!   record at `sp+0`, written by legacy `TagFieldSetString` (0x3ec180) and `TagFieldSetNumber`
//!   (0x3ebe40) across four calls and then passed to legacy `BuddyApi_SendPacket` (0x3f00d8)
//!   for each of the two requests.
//! - `BuddyApi_Add` (0x003f0e38): its old `0x160` frame holds the 0x100-byte `RADD`/`PADD` tag
//!   record at `sp+0`, written by legacy `TagFieldSetString` and `TagFieldSetNumber` across
//!   calls and passed to legacy `BuddyApi_SendPacket` for the B, I and P lists.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the callback message scratch above), event delivery timing (native code charges
//! no cycles), the stale argument registers left for callees that do not read them, and the
//! leftover `v0` of the void functions other than the old final loaded/call values. Kernel
//! services: none.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const BUDDY_API_SET_STATE: u32 = 0x003f_0610;
const BUDDY_API_FLUSH_ROSTER: u32 = 0x003f_0be0;
const LOBBY_HASH_POP_ANY: u32 = 0x003e_e9a0;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const LOBBY_HASH_DESTROY: u32 = 0x003e_e820;
const LOBBY_LIST_DESTROY: u32 = 0x003e_e260;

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

/// Client states and packet/message kinds.
const BUDDY_STATE_LINK_UP: u32 = 5;
const BUDDY_STATE_LINK_DOWN: u32 = 6;
const BUDDY_KIND_DISC: u32 = 0x4449_5343;
const BUDDY_STR_EMPTY: u32 = 0x004a_4ae8;
const BUDDY_TYPE_ROST: u32 = 0x726f_7374;

/// The old pop-loop resume head of `BuddyApi_FlushRoster` and its address extent.
const FLUSH_ROSTER_ENTRY: u32 = 0x003f_0be0;
const FLUSH_ROSTER_REMOVE: u32 = 0x003f_0c08;
const FLUSH_ROSTER_END: u32 = 0x003f_0c8c;
const FLUSH_ROSTER_FRAME: u32 = 0x30;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// and left lowered when it unwinds, as the old prologue/epilogue pair did.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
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
    gcall(c, PROTO_ARIES_UNCONNECT, [aries])?;
    if rd32(c, api.wrapping_add(BUDDY_STATE)) == BUDDY_STATE_LINK_UP {
        gcall(c, BUDDY_API_SET_STATE, [api, BUDDY_STATE_LINK_DOWN])?;
    }
    gcall(c, BUDDY_API_SET_STATE, [api, 0])?;
    wr32(c, api.wrapping_add(BUDDY_STATE_FN), 0);
    gcall(c, BUDDY_API_FLUSH_ROSTER, [api])?;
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
    with_frame(c, FLUSH_ROSTER_FRAME, |c, frame| -> R<()> {
        loop {
            let hash = rd32(c, api.wrapping_add(BUDDY_ROSTER_HASH));
            gcall(c, LOBBY_HASH_POP_ANY, [hash])?;
            let node = c.g[V0][0] as u32;
            if node == 0 {
                break;
            }
            let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
            c.g[A0][0] = sx(list);
            if back_edge_unwinds(c, FLUSH_ROSTER_REMOVE) {
                return Err(Unwound);
            }
            gcall(c, LOBBY_LIST_REMOVE, [list, node])?;
            let rec = c.g[V0][0] as u32;
            gcall(c, LOBBY_MEM_FREE, [rec])?;
        }
        let proc_ = rd32(c, api.wrapping_add(BUDDY_ROSTER_FN));
        if proc_ != 0 {
            let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
            let arg = rd32(c, api.wrapping_add(BUDDY_ROSTER_ARG));
            wr32(c, frame, BUDDY_TYPE_ROST);
            wr32(c, frame.wrapping_add(0xc), list);
            wr32(c, frame.wrapping_add(0x4), 0);
            wr32(c, frame.wrapping_add(0x8), 0);
            gcall(c, proc_, [api, frame, arg, proc_])?;
        }
        let hash = rd32(c, api.wrapping_add(BUDDY_ROSTER_HASH));
        gcall(c, LOBBY_HASH_DESTROY, [hash])?;
        wr32(c, api.wrapping_add(BUDDY_ROSTER_HASH), 0);
        let list = rd32(c, api.wrapping_add(BUDDY_ROSTER_LIST));
        gcall(c, LOBBY_LIST_DESTROY, [list])?;
        wr32(c, api.wrapping_add(BUDDY_ROSTER_FN), 0);
        wr32(c, api.wrapping_add(BUDDY_ROSTER_LIST), 0);
        wr32(c, api.wrapping_add(BUDDY_ROSTER_ARG), 0);
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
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
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_0b50, a_buddy_api_disconnect, "BuddyApi_Disconnect"),
    (
        0x003f_0be0,
        a_buddy_api_flush_roster,
        "BuddyApi_FlushRoster",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, DATA};
    use crate::ssx3_ee;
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
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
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
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F00D8),
                fake_003f00d8,
                prev_cell(fake_003f00d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5738),
                fake_003f5738,
                prev_cell(fake_003f5738),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F0610),
                fake_003f0610,
                prev_cell(fake_003f0610),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F0BE0),
                fake_003f0be0,
                prev_cell(fake_003f0be0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE9A0),
                fake_003ee9a0,
                prev_cell(fake_003ee9a0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE480),
                fake_003ee480,
                prev_cell(fake_003ee480),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259210),
                fake_00259210,
                prev_cell(fake_00259210),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE820),
                fake_003ee820,
                prev_cell(fake_003ee820),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE260),
                fake_003ee260,
                prev_cell(fake_003ee260),
            );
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
        fakes::boundary(
            ssx3_ee::s14::f_003f0b50__generated,
            a_buddy_api_disconnect,
            64,
            &setup_disconnect,
        );
    }

    // Branches: roster list 0 (early return, no writes), non-empty list with 0/1/2/3 pops
    // (hash pop, list remove, mem free loop), roster callback 0/nonzero (message record built
    // and callback called), hash and list destroy plus the four cleared fields. Pop/remove/free/
    // destroy callees are gated fakes (pop from a script); the callback is a miss fake.
    #[test]
    fn buddy_api_flush_roster_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003f0be0__generated,
            a_buddy_api_flush_roster,
            200,
            &setup_flush_roster,
        );
    }
}
