//! `src/dirtysock/tagsunk.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Frame;

pub(crate) use crate::game::fe::fepopupmisc::lw_2;
pub(crate) use crate::game::fe::fepopupmisc::p_2 as p_4;
pub(crate) use crate::game::fe::fepopupmisc::sw as sw_2;

pub(crate) use crate::game::sound::bankmonitor::p as p_m2;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    use super::Callee;
    use super::ee;

    pub const SCRIPT_LIST_ADD: Callee = Callee {
        addr: 0x0027_5dd8,
        f: ee::s07::ScriptList_Add,
    };

    pub const NET_FE_STATE_ON_CHILD_EVENT_2: Callee = Callee {
        addr: 0x001a_97b8,
        f: ee::s03::NetFEState_OnChildEvent,
    };

    pub const REPLAY_RESTORE_SNAPSHOT: Callee = Callee {
        addr: 0x0026_db88,
        f: ee::s07::Replay_RestoreSnapshot,
    };

    pub const REPLAY_FREE_SNAPSHOT: Callee = Callee {
        addr: 0x0027_0238,
        f: ee::s07::Replay_FreeSnapshot,
    };

    // Called through the function table (`call_indirect` in the original).

    pub const EA_MEM_ALLOC_NAMED_2: u32 = 0x0031_7d70;

    // s03

    // s04

    // s05

    // s06

    // s07

    // s08

    // s09

    // s10

    // Fixed cross-shard `call_indirect` targets.

    // Front-end back-end interface accessors.

    // The GM handler.

    // Lobby messages and the network manager.

    // Audio speech helpers.

    // Network teardown.

    // Text layout helpers for the popup description.

    // Rider reset transition effect.
}

// ---------------------------------------------------------------------------
// Buddy list.

pub(crate) mod usbkb {}

pub(crate) mod usbk {}

pub(crate) mod usb_kb {}

pub(crate) mod table {}

pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Lobby.

/// `int BuddyMan_MapPresenceState(BuddyMan *man, int slot)` (0x2628c0): maps a
/// slot number to a presence state (0..3) when the list at_3 `man + 0xc8` is
/// present, `-1` for an absent list or a slot outside 0..3.
pub fn buddy_man_map_presence_state(c: &mut Cpu) {
    const PRESENCE: u32 = 0xc8;
    const NONE: u64 = u64::MAX; // -1

    c.cycles += 3;
    let man = Addr(abi::arg(c, 0));
    let slot = c.g[A1][0];
    let present = man.off(PRESENCE).lw(c) != 0;
    c.g[V0][0] = 1;
    if !present {
        c.cycles += 2;
        c.g[V0][0] = NONE;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    if slot == 1 {
        c.cycles += 2;
        c.g[V0][0] = 1;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    let below_two = (slot as i64) < 2;
    c.g[V0][0] = 2;
    if below_two {
        c.cycles += 2;
        if slot == 0 {
            c.cycles += 2;
            c.g[V0][0] = 0;
            abi::ret(c);
            return;
        }
        c.cycles += 2;
        c.g[V0][0] = NONE;
        c.cycles += 2;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    c.g[V0][0] = 3;
    if slot == 2 {
        c.cycles += 2;
        c.g[V0][0] = 2;
        abi::ret(c);
        return;
    }
    c.cycles += 2;
    c.g[V0][0] = NONE;
    if slot == 3 {
        c.cycles += 2;
        c.g[V0][0] = 3;
        abi::ret(c);
        return;
    }
    // (The original branches once more, to the shared -1 return.)
    c.cycles += 4;
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Buddies / world state / sound banks.

// ---------------------------------------------------------------------------
// cSharedLoginMan_Shutdown and the memory-card callbacks.

// ---------------------------------------------------------------------------
// TibExtMemFree.

// ---------------------------------------------------------------------------
// Small register helpers.

// ---------------------------------------------------------------------------
// Lobby.

// ---------------------------------------------------------------------------
// Singletons: destroy.

// ---------------------------------------------------------------------------
// Shared login manager: memory-card requests (one wrapper per request code).

// ---------------------------------------------------------------------------
// Shared login manager: card slots (virtual getters on the login object at_3
// `*(gp + 0x2e8)`).

// ---------------------------------------------------------------------------
// Deleting destructors.

// ---------------------------------------------------------------------------
// Lobby accessors.

// ---------------------------------------------------------------------------
// Buddy accessors.

// ---------------------------------------------------------------------------
// Login manager.

// ---------------------------------------------------------------------------
// Buddy list.

// ---------------------------------------------------------------------------
// Login manager.

// ---------------------------------------------------------------------------
// Network singletons.

// ---------------------------------------------------------------------------
// Login / USB keyboard.

// ---------------------------------------------------------------------------
// Lobby / buddies / login.

// ---------------------------------------------------------------------------
// Small helpers.

/// The address `reg + off`.
#[inline(always)]
pub(crate) fn at_3(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// The address `base + off`.
#[inline(always)]
pub(crate) fn p_2(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

/// `sw reg, base + off`.
#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, base: u32, off: u32, v: u64) {
    c.sw(p_2(base, off), v)
}

// ---------------------------------------------------------------------------
// Lobby manager.

// ---------------------------------------------------------------------------
// Login and voice managers.

// ---------------------------------------------------------------------------
// Lobby.

/// `D_004A3028`: the lobby instance; `D_004A2EEC`: the game comm object.
#[cfg(test)]
pub(crate) const LOBBY_INSTANCE_GP: i32 = -0xc8;

// ---------------------------------------------------------------------------
// Lobby / setup managers.

// ---------------------------------------------------------------------------
// Network events.

/// `NetEvent* NetEvent_Clone(NetEvent* e)` (0x267e48): allocate 8 bytes from
/// the network heap (tagged with `D_00480488`) and copy the event's first
/// word and the class vtable at_3 `D_004812B0`. 20 cycles plus the allocation.
pub fn net_event_clone(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = sx(0x0048_0488);
        frame.save(c, 16, 0x10);
        let self_ = r32(c, A0);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[A0][0] = 8;
        c.g[A2][0] = 0x2000_0000;
        c.g[A3][0] = 0;
        call_ptr(c, callee::EA_MEM_ALLOC_NAMED_2, 0x0026_7e70)?;
        c.g[A1][0] = c.lw(self_);
        c.g[V1][0] = sx(0x0048_12b0);
        c.g[A0][0] = c.g[V0][0];
        frame.restore(c, 16, 0x10);
        frame.restore_ra(c, 0);
        c.sw(p_m2(r32(c, A0), 4), c.g[V1][0]);
        c.sw(r32(c, A0), c.g[A1][0]);
        frame.close(c);
        Ok(())
    })
}

/// `lw` (sign-extended).
#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

// ---------------------------------------------------------------------------
// Net-event destructors, replay and script engine.

// ---------------------------------------------------------------------------
// Shared login / voip.

// ---------------------------------------------------------------------------
// Net event clone constructors.

/// The three clone constructors: allocate 0xc bytes from pool `+0x488`,
/// store the event code, the class vtable and the copied sequence number.
macro_rules! event_clone {
    ($fname:ident, $doc:expr, $ret:expr, $word:expr, $vt:expr) => {
        #[doc = $doc]
        pub fn $fname(c: &mut Cpu) {
            guest(c, |c| {
                c.cycles += 23;
                let frame = Frame::open(c, 0x20);
                c.g[A1][0] = 0x0048_0000;
                frame.save(c, S0, 0x10);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x488));
                c.g[S0][0] = c.g[A0][0];
                frame.save_ra(c, 0);
                c.g[A0][0] = 0xc;
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, $ret)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = lw_2(c, p_4(c.g[S0][0], 8));
                c.g[V0][0] = $word;
                c.g[V1][0] = $vt;
                sw_2(c, (c.g[A0][0] as u32), c.g[V0][0]);
                frame.restore(c, S0, 0x10);
                c.g[V0][0] = c.g[A0][0];
                frame.restore_ra(c, 0);
                sw_2(c, p_4(c.g[A0][0], 4), c.g[V1][0]);
                sw_2(c, p_4(c.g[A0][0], 8), c.g[A1][0]);
                frame.close(c);
                Ok(())
            })
        }
    };
}

event_clone!(
    net_event102_clone,
    "`NetEvent102_Clone(NetEvent102* self)` (0x267ec8): copy the event code 0x102.",
    0x0026_7ef0,
    0x102,
    0x0048_1290
);

event_clone!(
    net_event102_base_clone,
    "`NetEvent102Base_Clone(NetEvent* self)` (0x267f58): copy the base event 0x102.",
    0x0026_7f80,
    0x102,
    0x0048_1290
);

event_clone!(
    net_error_event_clone,
    "`NetErrorEvent_Clone(NetErrorEvent* self)` (0x267fe8): copy the error event 0x116.",
    0x0026_8010,
    0x116,
    0x0048_1250
);

// ---------------------------------------------------------------------------
// Network and script objects.

// ---------------------------------------------------------------------------
// Lobby.

// ---------------------------------------------------------------------------
// Network events.

// ---------------------------------------------------------------------------
// Net / lobby / UI.

// ---------------------------------------------------------------------------
// Net and buddy manager.

// ---------------------------------------------------------------------------
// Buddy manager.

// ---------------------------------------------------------------------------
// Network lock message.

// ---------------------------------------------------------------------------
// Buddy and script engine lookups.

// ---------------------------------------------------------------------------
// Lobby manager: create the peer table.

// ---------------------------------------------------------------------------
// Lobby manager: list-changed handlers.

// ---------------------------------------------------------------------------
// Buddy manager: roster replies.

// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Buddy manager.

// ---------------------------------------------------------------------------
// `cSetupMan_HostRecvCancel` (0x00265398).
//
// `void cSetupMan_HostRecvCancel(cSetupMan* self, Packet* out)`: acknowledge a
// cancelled join and pass the queue on.

// ---------------------------------------------------------------------------
// Setup manager / audio / song setup.

// ---------------------------------------------------------------------------
// LobbyMan_SendLockChal (0x000025fc70).

// ---------------------------------------------------------------------------
// LobbyMan_OnDisconnect (0x00002598c8).

// ---------------------------------------------------------------------------
// LobbyMan_ParseNameSuggestions (0x000025bc48).

// ---------------------------------------------------------------------------
// Lobby quick play.

// ---------------------------------------------------------------------------
// LobbyMan reply handlers
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Net_UpdateConnect (0x263828)

/// `gp-0x238`: the comm system (`+0x20` its state: 5 connected, 6 failed;
/// `+0x28` the connection error); `gp-0xc8`: the lobby manager (`+0xf0` its
/// message list head); `gp-0x848`: the app (`+0x14` the frame time).
#[cfg(test)]
pub(crate) const NET_COMM_SYSTEM_GP: u32 = 0x238;

/// `gp+0x238`: the buddy manager (`BuddyMan`).
#[cfg(test)]
pub(crate) const BUDDY_MAN_GP: i32 = 0x238;

// ---------------------------------------------------------------------------
// NetEvent10D_Clone.

// ---------------------------------------------------------------------------
// LobbyMan_ListClear.

// ---------------------------------------------------------------------------
// cVoipMan_DebugPrintfStub.

// ---------------------------------------------------------------------------
// cUsbKeyboard_dtor.

// ---------------------------------------------------------------------------
// cSetupMan_SendQuit.

// ---------------------------------------------------------------------------
// BuddyMan vector inserts.

// ---------------------------------------------------------------------------
// cSharedLoginMan_McMapError: match-pc dispatcher (value jump tables at
// 0x480fe0/0x481020/0x481040/0x481060, event heads listed in the doc).

// ---------------------------------------------------------------------------
// cSharedLoginMan_McPoll.

// ---------------------------------------------------------------------------
// cSharedLoginMan_Update.

// Field offsets of the cSetupMan object (one name per offset).

// ---------------------------------------------------------------------------
// Lobby manager (`LobbyMan`) field offsets: one name per offset, shared by
// every port and fixture in this module (the same offsets the merged unit
// `game/dirtysock/tagsunk.rs` uses).

// ---------------------------------------------------------------------------
// Challenge send / cancel.

// ---------------------------------------------------------------------------
// Rank list and room-user accessors.

// ---------------------------------------------------------------------------
// Quick play.

// ---------------------------------------------------------------------------
// User stats and lookup-user request/reply pairs.

// The LobbyMan fields `LobbyMan_Update` reads and writes.

// ---------------------------------------------------------------------------
// LobbyMan_ctor (0x2594d0): two structured loops (heads 0x259538 / 0x2595e8).

// ---------------------------------------------------------------------------
// LobbyMan_dtor (0x259628): three structured loops (heads 0x259688 /
// 0x259758 / 0x259838). Loops 1/2 keep s0 on exit, loop 3 decrements it
// after the last call too, so each loop is written out.

#[cfg(test)]
/// Non-zero when the race gets AI riders (`LobbyMan_OnGameStart` then sets
/// bits 0x1C0 in the option state and calls `BENewRaceInt_SetNumAIRiders`).
pub(crate) const GAME_START_AI_FLAG: u32 = 0x0053_4b34;

#[cfg(test)]
/// The race option state (`0x5308b8`, see `beintoption`); OnGameStart ORs
/// 0x1C0 into its word at +0x18.
pub(crate) const BE_OPTION_STATE: u32 = 0x0053_08b8;

// ---------------------------------------------------------------------------
// `LobbyMan_SetupNetRace` (0x259098) constants.

// ---------------------------------------------------------------------------
// `LobbyMan_InitStringFields` (0x268890) constants.

// ---------------------------------------------------------------------------
// `BuddyMan_dtor` (0x2689b8) constants.

// ---------------------------------------------------------------------------
// `Lobby_HashStrCmpNoCase` (0x3eeab8) constants.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::DATA;
    use crate::difftest::Rng;
    use crate::difftest::scramble;

    pub(crate) use crate::game::dirtysock::tags::tests::put_str;

    use crate::difftest::GAME_GP;
    use crate::difftest::elf_image;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use crate::difftest::fill;

    pub(crate) use crate::game::be::beintstat::tests::allocator;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::gp_at;

    use ssx3_ee as ee;

    #[test]
    fn buddy_man_map_presence_state_matches() {
        check(
            ssx3_ee::s07::f_002628c0,
            buddy_man_map_presence_state,
            300,
            &|c, seed| {
                let mut r = Rng(0x0c13_0001 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => u64::MAX, // negative
                    _ => 5,        // out of range, high
                };
                // Cover present (non-zero) and absent.
                c.bus.write32(
                    DATA + 0xc8,
                    if seed % 7 == 0 { 0 } else { r.next_u32() | 1 },
                );
            },
        );
    }

    // ---------------------------------------------------------------- lobby

    // ------------------------------------------------------------ singletons

    // ------------------------------------------------------------- fixtures

    /// The main heap's dlmalloc arena over 256 KiB of test RAM.
    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

    /// The back end's track index in the race setup (the game start stores P1 there).
    const TRACK_INDEX: u32 = 0x0053_5c08;

    // ------------------------------------------------------------ destructors

    // ---------------------------------------------------------------- lobby

    // ---------------------------------------------------------------- buddy

    // ---------------------------------------------------------- login manager

    // ------------------------------------------------------------------
    // Buddy list.

    // ----------------------------------------------------------- networking

    // ---------------------------------------------------------- login / usb

    // ------------------------------------------------------------------
    // Lobby / buddies / login.

    /// Scrambled registers, the game's `gp_8`, the fake-call hooks and a zeroed
    /// BELibrary dummy.
    pub(crate) fn base_8(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(gp_at(-0x1f04), DATA + 0x3_e000);
        r
    }

    /// The main heap (0x4ff250) over 256 KiB of test RAM, so `EA_MemAllocNamed`
    /// has a real arena.
    pub(crate) fn put_arena(c: &mut Cpu) {
        c.g[GP][0] = GAME_GP as u64;
        c.g[A0][0] = 0x004f_f250;
        c.g[A1][0] = (DATA + 0x6_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = 0x0031_ff60;
        ssx3_ee::s10::DLHeap_InitArena(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA as u32,
            "arena init did not return"
        );
    }

    // ------------------------------------------------------------- lobby

    // -------------------------------------------------------------- network

    #[test]
    fn net_event_clone_matches() {
        check(
            ee::s07::f_00267e48__generated,
            net_event_clone,
            40,
            &|c, seed| {
                let mut r = base_8(c, seed, 0x267e);
                put_arena(c);
                c.bus.write32(DATA, r.next_u32());
                fill(c, &mut r, DATA + 4, 16);
                c.g[A0][0] = sx(DATA);
            },
        );
    }

    // -------------------------------------------------------- login / voip

    pub(crate) const ARENA: u32 = 0x0010_0000;

    pub(crate) const ARENA_SIZE: u32 = 0x0010_0000;

    /// Runs a generated function to completion as a setup step.
    pub(crate) fn run_4(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA,
            "setup call {addr:#x} did not return"
        );
        c.g[V0][0]
    }

    /// A fresh dlmalloc arena for the main heap.
    pub(crate) fn heap_init_5(c: &mut Cpu) {
        run_4(
            c,
            0x0031_ff60,
            ssx3_ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, ARENA as u64, ARENA_SIZE as u64],
        );
    }

    // ------------------------------------------------------ net event clones

    // ------------------------------------------------------- net and buddies

    // -----------------------------------------------------------------------
    // Audio.

    // ------------------------------------------------------------------
    // Lobby / buddy.

    pub(crate) fn w8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    /// A NUL-terminated string in the test data area.
    pub(crate) fn cstr(c: &mut Cpu, at_3: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            w8(c, at_3 + i as u32, b as u32);
        }
        w8(c, at_3 + s.len() as u32, 0);
    }

    // ----------------------------------------------------------------- lobby

    // ------------------------------------------------------- lobbies and audio

    // ---------------------------------------------------------- buddy list

    // -------------------------------------------------------- lobby reply

    // -- LobbyMan reply handlers ----------------------------------------

    use crate::difftest::events::driven;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Write `s` and a terminating NUL at `at`.
    pub(crate) fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    // Branch steering is all seed arithmetic: `seed % 7` the *report==0 exit,
    // `b = seed/7` residues for auth, the race+0x18/+0x9c flags, the table
    // player order, the +0xa0 player and the zero timers; the +0xa4 player
    // and the +0x3c timer from `seed / 17` and `seed / 19`; finishes seed % 3.

    driven!(
        gen_buddy_man_find_roster_entry_no_case,
        ee::s07::f_002624f8__generated
    );

    driven!(
        gen_buddy_man_count_messages_from_at,
        ee::s07::f_00262950__generated
    );

    driven!(
        gen_buddy_man_remove_temp_entry_at,
        ee::s07::f_00262ec0__generated
    );

    driven!(
        gen_buddy_man_on_challenge_received,
        ee::s07::f_00262af0__generated
    );

    driven!(gen_buddy_man_add_message, ee::s06::f_00261cd0__generated);

    thread_local! {
        static BUDDY_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    driven!(
        gen_buddy_man_on_message_received,
        ee::s06::f_00261a28__generated
    );

    driven!(
        gen_buddy_man_add_message_senders_to_roster,
        ee::s06::f_002610d0__generated
    );

    // ---- gated buddy-manager fakes (gate: BUDDY_FAKES_CTRL) ----

    // ---- BuddyMan_OnMessageReceived ----

    // ---- roster replies and events ----

    // ---- connection ----

    // ---- BuddyMan_AddMessageSendersToRoster ----

    // ---- lobby replies ----

    // The lobby is down for every seed, so the name lookup and the send
    // both take their early-outs; `index`/`flag` still vary by seed.

    // Cycle totals of the arms each fixture above claims (generated body,
    // callees and fakes included).

    driven!(
        gen_lobby_man_on_delete_persona_reply,
        ee::s06::f_0025d538__generated
    );

    driven!(gen_lobby_man_on_login_reply, ee::s06::f_0025c8a8__generated);

    thread_local! {
        /// `(pc, cycles)` of every event check a dry run passed.
        static LOGIN_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    driven!(gen_lobby_man_update, ee::s06::f_0025ac50__generated);

    driven!(gen_lobby_man_create_lists, ee::s06::f_0025a778__generated);

    /// Gate word for this fixture's callee fakes (its own cell).
    pub(crate) const ONMSG_CTRL: u32 = DATA + 0xc_0000;

    /// The gate value (the bytes "OnMs").
    pub(crate) const ONMSG_MAGIC: u32 = 0x734d_6e4f;

    /// A forced result that makes the fake run the real callee.
    pub(crate) const ONMSG_REAL: u32 = 0xffff_fffe;

    /// Per-fake cells, 0x50 apart: count at +0x00, unwind index at +0x04,
    /// forced `v0` results at +0x08 + 4*idx (idx modulo 16).
    pub(crate) const fn onmsg_cell(i: u32) -> u32 {
        DATA + 0xc_0100 + 0x50 * i
    }

    pub(crate) const R_STRCMP: u32 = onmsg_cell(0);

    pub(crate) const R_IS_BLOCKED: u32 = onmsg_cell(1);

    pub(crate) const R_HAS_CHALLENGER: u32 = onmsg_cell(2);

    pub(crate) const R_VERSION_TAG: u32 = onmsg_cell(3);

    pub(crate) const R_SENDPRIV: u32 = onmsg_cell(4);

    pub(crate) const R_HOST: u32 = onmsg_cell(5);

    pub(crate) const R_JOIN: u32 = onmsg_cell(6);

    pub(crate) const R_RESET: u32 = onmsg_cell(7);

    pub(crate) const R_DISCONNECT: u32 = onmsg_cell(8);

    pub(crate) const R_CREATE: u32 = onmsg_cell(9);

    pub(crate) const R_ISCONN: u32 = onmsg_cell(10);

    pub(crate) const R_RECONN: u32 = onmsg_cell(11);

    pub(crate) const R_ALLOC: u32 = onmsg_cell(12);

    pub(crate) const R_BXCTOR: u32 = onmsg_cell(13);

    pub(crate) const R_BXOP: u32 = onmsg_cell(14);

    pub(crate) const R_BXDTOR: u32 = onmsg_cell(15);

    pub(crate) const R_ON_CHALLENGE: u32 = onmsg_cell(16);

    pub(crate) const R_REMOVE_CHALLENGER: u32 = onmsg_cell(17);

    pub(crate) const R_BXCOPY: u32 = onmsg_cell(18);

    /// The fakes' cells, for the per-scenario reset.
    pub(crate) const ONMSG_CELLS: [u32; 19] = [
        R_STRCMP,
        R_IS_BLOCKED,
        R_HAS_CHALLENGER,
        R_VERSION_TAG,
        R_SENDPRIV,
        R_HOST,
        R_JOIN,
        R_RESET,
        R_DISCONNECT,
        R_CREATE,
        R_ISCONN,
        R_RECONN,
        R_ALLOC,
        R_BXCTOR,
        R_BXOP,
        R_BXDTOR,
        R_ON_CHALLENGE,
        R_REMOVE_CHALLENGER,
        R_BXCOPY,
    ];

    /// A gated fake: under the gate it unwinds at the cell's unwind index,
    /// runs the real callee for an `ONMSG_REAL` result, or else applies
    /// `$effect(c, result)` and returns the result in `v0` (3 cycles).
    macro_rules! onmsg_gated {
        ($name:ident, $prev:ident, $cell:expr, $gen:path) => {
            onmsg_gated!($name, $prev, $cell, $gen, |_: &mut Cpu, _: u32| {});
        };
        ($name:ident, $prev:ident, $cell:expr, $gen:path, $effect:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(ONMSG_CTRL) == ONMSG_MAGIC {
                    let idx = c.bus.read32($cell);
                    c.bus.write32($cell, idx + 1);
                    if idx == c.bus.read32($cell + 4) {
                        c.pc = 0xdead_0000 | idx << 4;
                        return;
                    }
                    let v = c.bus.read32($cell + 8 + 4 * (idx & 15));
                    if v != ONMSG_REAL {
                        ($effect)(c, v);
                        c.cycles += 3;
                        c.g[V0][0] = sx(v);
                        c.pc = r32(c, RA);
                        return;
                    }
                }
                fall_back(c, &$prev, $gen)
            }
        };
    }

    onmsg_gated!(
        onmsg_fake_strcmp,
        ONMSG_PREV_STRCMP,
        R_STRCMP,
        ee::s15::f_004165a8__generated
    );

    onmsg_gated!(
        onmsg_fake_is_blocked,
        ONMSG_PREV_IS_BLOCKED,
        R_IS_BLOCKED,
        ee::s07::f_002623b0__generated
    );

    onmsg_gated!(
        onmsg_fake_has_challenger,
        ONMSG_PREV_HAS_CHALLENGER,
        R_HAS_CHALLENGER,
        ee::s07::f_00263128__generated
    );

    onmsg_gated!(
        onmsg_fake_version_tag,
        ONMSG_PREV_VERSION_TAG,
        R_VERSION_TAG,
        ee::s06::f_00255a10__generated
    );

    onmsg_gated!(
        onmsg_fake_sendpriv,
        ONMSG_PREV_SENDPRIV,
        R_SENDPRIV,
        ee::s06::f_0025fb80__generated
    );

    onmsg_gated!(
        onmsg_fake_host,
        ONMSG_PREV_HOST,
        R_HOST,
        ee::s06::f_0025fa48__generated
    );

    onmsg_gated!(
        onmsg_fake_join,
        ONMSG_PREV_JOIN,
        R_JOIN,
        ee::s06::f_0025fad0__generated
    );

    onmsg_gated!(
        onmsg_fake_reset,
        ONMSG_PREV_RESET,
        R_RESET,
        ee::s06::f_0025f858__generated
    );

    onmsg_gated!(
        onmsg_fake_disconnect,
        ONMSG_PREV_DISCONNECT,
        R_DISCONNECT,
        ee::s06::f_0025b800__generated
    );

    onmsg_gated!(
        onmsg_fake_create,
        ONMSG_PREV_CREATE,
        R_CREATE,
        ee::s06::f_00260f80__generated
    );

    onmsg_gated!(
        onmsg_fake_isconn,
        ONMSG_PREV_ISCONN,
        R_ISCONN,
        ee::s06::f_00261460__generated
    );

    onmsg_gated!(
        onmsg_fake_reconn,
        ONMSG_PREV_RECONN,
        R_RECONN,
        ee::s06::f_002613c8__generated
    );

    onmsg_gated!(
        onmsg_fake_alloc,
        ONMSG_PREV_ALLOC,
        R_ALLOC,
        ee::s10::f_00317d70__generated
    );

    // The string fakes keep the C string pointer as the string's only word
    // (`cBXString_ctor_cstr`: `*a0 = a1`; `cBXString_ctor_copy`: `*a0 =
    // *a1`), so the strings `LobbyMan_PostChatEvent` stores show in RAM.
    onmsg_gated!(
        onmsg_fake_bxctor,
        ONMSG_PREV_BXCTOR,
        R_BXCTOR,
        ee::s10::f_003182d8__generated,
        |c: &mut Cpu, _: u32| {
            let (at, text) = (r32(c, A0), r32(c, A1));
            c.bus.write32(at, text);
        }
    );

    onmsg_gated!(
        onmsg_fake_bxcopy,
        ONMSG_PREV_BXCOPY,
        R_BXCOPY,
        ee::s10::f_00317fe8__generated,
        |c: &mut Cpu, _: u32| {
            let (at, from) = (r32(c, A0), r32(c, A1));
            let text = c.bus.read32(from);
            c.bus.write32(at, text);
        }
    );

    // `cBXString_OpPlusStrCStr` leaves its result string in `*a0`.
    onmsg_gated!(
        onmsg_fake_bxop,
        ONMSG_PREV_BXOP,
        R_BXOP,
        ee::s10::f_00318630__generated,
        |c: &mut Cpu, v: u32| {
            let at = r32(c, A0);
            c.bus.write32(at, v);
        }
    );

    onmsg_gated!(
        onmsg_fake_bxdtor,
        ONMSG_PREV_BXDTOR,
        R_BXDTOR,
        ee::s10::f_00318260__generated
    );

    onmsg_gated!(
        onmsg_fake_on_challenge,
        ONMSG_PREV_ON_CHALLENGE,
        R_ON_CHALLENGE,
        ee::s07::f_00262af0__generated,
        |c: &mut Cpu, _: u32| {
            c.bus.write32(ONMSG_ARGS, c.g[A0][0] as u32);
            c.bus.write32(ONMSG_ARGS + 4, c.g[A1][0] as u32);
            c.bus.write32(ONMSG_ARGS + 8, c.g[A2][0] as u32);
            c.bus.write32(ONMSG_ARGS + 12, c.g[A3][0] as u32);
            c.bus.write32(ONMSG_ARGS + 16, c.g[T0][0] as u32);
            c.bus.write32(ONMSG_ARGS + 20, c.g[T1][0] as u32);
            c.bus.write32(ONMSG_ARGS + 24, c.g[T2][0] as u32);
            c.bus.write32(ONMSG_ARGS + 28, c.g[T3][0] as u32);
        }
    );

    onmsg_gated!(
        onmsg_fake_remove_challenger,
        ONMSG_PREV_REMOVE_CHALLENGER,
        R_REMOVE_CHALLENGER,
        ee::s07::f_00263018__generated
    );

    pub(crate) fn onmsg_install() {
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            onmsg_fake_strcmp,
            &ONMSG_PREV_STRCMP,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_002623B0),
            onmsg_fake_is_blocked,
            &ONMSG_PREV_IS_BLOCKED,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00263128),
            onmsg_fake_has_challenger,
            &ONMSG_PREV_HAS_CHALLENGER,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00255A10),
            onmsg_fake_version_tag,
            &ONMSG_PREV_VERSION_TAG,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FB80),
            onmsg_fake_sendpriv,
            &ONMSG_PREV_SENDPRIV,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FA48),
            onmsg_fake_host,
            &ONMSG_PREV_HOST,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025FAD0),
            onmsg_fake_join,
            &ONMSG_PREV_JOIN,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025F858),
            onmsg_fake_reset,
            &ONMSG_PREV_RESET,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_0025B800),
            onmsg_fake_disconnect,
            &ONMSG_PREV_DISCONNECT,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00260F80),
            onmsg_fake_create,
            &ONMSG_PREV_CREATE,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00261460),
            onmsg_fake_isconn,
            &ONMSG_PREV_ISCONN,
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_002613C8),
            onmsg_fake_reconn,
            &ONMSG_PREV_RECONN,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            onmsg_fake_alloc,
            &ONMSG_PREV_ALLOC,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_003182D8),
            onmsg_fake_bxctor,
            &ONMSG_PREV_BXCTOR,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317FE8),
            onmsg_fake_bxcopy,
            &ONMSG_PREV_BXCOPY,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318630),
            onmsg_fake_bxop,
            &ONMSG_PREV_BXOP,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318260),
            onmsg_fake_bxdtor,
            &ONMSG_PREV_BXDTOR,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00262AF0),
            onmsg_fake_on_challenge,
            &ONMSG_PREV_ON_CHALLENGE,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00263018),
            onmsg_fake_remove_challenger,
            &ONMSG_PREV_REMOVE_CHALLENGER,
        );
    }

    pub(crate) const ONMSG_SELF: u32 = DATA + 0x1000;

    pub(crate) const ONMSG_MSG: u32 = DATA + 0x1800;

    pub(crate) const ONMSG_MGR: u32 = DATA + 0x2000;

    pub(crate) const ONMSG_HEAD: u32 = DATA + 0x3000;

    /// The message's tag record (`N=` sender, `T=` text).
    pub(crate) const ONMSG_TAGS: u32 = DATA + 0x4000;

    pub(crate) const ONMSG_PEER: u32 = DATA + 0x5000;

    /// Our version tag (what the faked `cCommSystem_GetVersionTag` returns).
    pub(crate) const ONMSG_VERSION: u32 = DATA + 0x6000;

    /// The string the faked `cBXString_OpPlusStrCStr` leaves in `*a0`.
    pub(crate) const ONMSG_CAST_TEXT: u32 = DATA + 0x6800;

    /// Log words for the args `BuddyMan_OnChallengeReceived` gets
    /// (a0-a3, t0-t3): the fake drops them, so without this the t1/t2/t3
    /// setup (`<` vs `==`/`>`/`<=`) is unobservable downstream.
    pub(crate) const ONMSG_ARGS: u32 = DATA + 0x7400;

    pub(crate) fn onmsg_results(c: &mut Cpu, cell: u32, results: &[u32]) {
        c.bus.write32(cell + 4, u32::MAX);
        for (i, v) in results.iter().enumerate() {
            c.bus.write32(cell + 8 + 4 * i as u32, *v);
        }
    }

    /// Machine for one scenario: the game image (the command, reply and
    /// format strings, the tag parser's tables), game gp, BELibrary dummy at
    /// gp-0x1f04, world at gp-0x848, lobby instance at gp-0xc8, comm system at
    /// gp-0x238, a self-linked list head at self+0xF0, the peer string behind
    /// self+0x98, the tag record behind msg+0xC and the whole 0x430-byte frame
    /// below `sp` filled with noise (so a dropped or misplaced store shows).
    pub(crate) fn onmsg_base(c: &mut Cpu, seed: u32) {
        onmsg_install();
        let mut r = Rng(0x259b_1000 ^ seed as u64);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = 0x0025_9b10;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.bus.write32(ONMSG_CTRL, ONMSG_MAGIC);
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x9000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x9800);
        c.bus
            .write32(GAME_GP.wrapping_add(LOBBY_INSTANCE_GP as u32), ONMSG_SELF);
        c.bus.write32(GAME_GP - NET_COMM_SYSTEM_GP, DATA + 0x2800);
        c.bus.write32(ONMSG_SELF + 0xf0, ONMSG_HEAD);
        c.bus.write32(ONMSG_HEAD, ONMSG_HEAD);
        c.bus.write32(ONMSG_HEAD + 4, ONMSG_HEAD);
        c.bus.write32(ONMSG_SELF + 0x98, ONMSG_PEER);
        c.bus.write32(ONMSG_MSG + 0xc, ONMSG_TAGS);
        put_cstr(c, ONMSG_VERSION, b"v3.1");
        put_cstr(c, ONMSG_CAST_TEXT, b"*broadcast* hello all");
        let frame = crate::difftest::SP - 0x430;
        for off in (0..0x430).step_by(4) {
            c.bus.write32(frame + off, r.next_u32());
        }
        for cell in ONMSG_CELLS {
            onmsg_results(c, cell, &[]);
        }
        onmsg_results(c, R_STRCMP, &[ONMSG_REAL; 16]);
        onmsg_results(c, R_VERSION_TAG, &[ONMSG_VERSION]);
        onmsg_results(c, R_BXOP, &[ONMSG_CAST_TEXT]);
        onmsg_results(
            c,
            R_ALLOC,
            &[DATA + 0x7000, DATA + 0x7100, DATA + 0x7200, DATA + 0x7300],
        );
        c.g[A0][0] = ONMSG_SELF as u64;
        c.g[A1][0] = ONMSG_MSG as u64;
    }

    /// Unwind targets of class 20 (`(cell, call index)`, chosen by
    /// `seed / 21 % 12`) along `challenge` -> `BuddyMan_OnChallengeReceived`
    /// with both getters reconnecting (targets 10 and 11: manager absent).
    pub(crate) const ONMSG_UNWINDS: [(u32, u32); 12] = [
        (R_STRCMP, 0),       // the command compare
        (R_VERSION_TAG, 0),  // cCommSystem_GetVersionTag
        (R_STRCMP, 1),       // the version compare
        (R_ISCONN, 0),       // getter 1 IsConnected
        (R_RECONN, 0),       // getter 1 Reconnect
        (R_IS_BLOCKED, 0),   // BuddyMan_IsBlocked
        (R_STRCMP, 2),       // the peer compare
        (R_ISCONN, 1),       // getter 2 IsConnected
        (R_RECONN, 1),       // getter 2 Reconnect
        (R_ON_CHALLENGE, 0), // BuddyMan_OnChallengeReceived
        (R_CREATE, 0),       // getter 1 Create
        (R_DISCONNECT, 1),   // getter 2 Disconnect
    ];

    /// One `LobbyMan_OnMessage` scenario. Steering is independent seed
    /// digits: `sc = seed % 21` the path class (table below), `a = seed / 21
    /// % 2` its sub-arm, `m = seed / 42 % 3` the first getter (0 manager
    /// present and connected, 1 present and not connected, 2 absent),
    /// `n = seed / 126 % 2` the second getter's `IsConnected` answer,
    /// `e = seed / 252 % 2` `HasChallenger` and whether the 8th parsed int
    /// (the flag `OnChallengeReceived` gets) is non-zero, `p = seed / 504 % 2`
    /// whether `abortChal`'s sender is our peer (as "ALICE": strcasecmp);
    /// `e` and `p` also pick which of the other flag ints are zero.
    /// All compares are real (strcmp, strcasecmp, the tag parser, sscanf over
    /// the record's text); only the callees' answers above are forced.
    ///
    /// | sc | path |
    /// |---|---|
    /// | 0 / 1 / 2 | kind 0x1000 (below chat), 0x90000000 (negative: signed), above chat but not priv |
    /// | 3 | chat, blocked = a, getter m |
    /// | 4 | cast |
    /// | 5 / 6 | priv, flag 0x200000 exit / no 0x40000000 exit (a: other bits) |
    /// | 7 | challenge, version differs: badversion |
    /// | 8 | challenge, blocked: ignore (getter m) |
    /// | 9 | challenge, state 0x16, sender = peer: CancelChallenge |
    /// | 10 | challenge, a=0 state 0x16 other peer / a=1 state 3: getter m, getter 2 (n), OnChallengeReceived (flag e) |
    /// | 11 | lockChal, state 0x16: a=0 host / a=1 other peer: abortChal reply |
    /// | 12 | lockChal, state 0x17: join |
    /// | 13 | lockChal, state 3 / 0x18: abortChal reply |
    /// | 14 | decline, state 0x16 (to 1) / 3 |
    /// | 15 | abortChal, state 0x18 / 3; HasChallenger e (getter 2 n), peer p |
    /// | 16 | abortChal, state 0x16 / 0x17; HasChallenger e (getter 2 n), peer p |
    /// | 17 / 18 | ignore / badversion, state 0x16 (to 1) / 3 |
    /// | 19 | an unknown command |
    /// | 20 | class 10's path with a faked callee unwinding (`ONMSG_UNWINDS`) |
    pub(crate) fn onmsg_scenario(c: &mut Cpu, seed: u32) {
        onmsg_base(c, seed);
        let sc = seed % 21;
        let a = seed / 21 % 2;
        let m = seed / 42 % 3;
        let n = seed / 126 % 2;
        let e = seed / 252 % 2;
        let p = seed / 504 % 2;
        let kind: u32 = match sc {
            0 => 0x1000,
            1 => 0x9000_0000,
            2 => 0x7072_6977,
            3 => 0x6368_6174, // "chat"
            4 => 0x6361_7374, // "cast"
            _ => 0x7072_6976, // "priv"
        };
        c.bus.write32(ONMSG_MSG + 4, kind);
        let flags = match (sc, a) {
            (5, 0) => 0x4020_0000,
            (5, _) => 0x0020_0000,
            (6, 0) => 0,
            (6, _) => 0x8000_0001,
            _ => 0x4000_0000,
        };
        c.bus.write32(ONMSG_MSG + 8, flags);
        let (cmd, state) = match (sc, a) {
            (7 | 8, _) => ("challenge", 3),
            (9 | 20, _) | (10, 0) => ("challenge", 0x16),
            (10, _) => ("challenge", 3),
            (11, _) => ("lockChal", 0x16),
            (12, _) => ("lockChal", 0x17),
            (13, 0) => ("lockChal", 3),
            (13, _) => ("lockChal", 0x18),
            (14, 0) => ("decline", 0x16),
            (14, _) => ("decline", 3),
            (15, 0) => ("abortChal", 0x18),
            (15, _) => ("abortChal", 3),
            (16, 0) => ("abortChal", 0x16),
            (16, _) => ("abortChal", 0x17),
            (17, 0) => ("ignore", 0x16),
            (17, _) => ("ignore", 3),
            (18, 0) => ("badversion", 0x16),
            (18, _) => ("badversion", 3),
            (19, _) => ("challenged", 0x16),
            _ => ("hello", 0x16),
        };
        c.bus.write32(ONMSG_SELF, state);
        let peer: &[u8] = match (sc, a) {
            (9, _) | (11, 0) => b"alice",
            (15 | 16, _) if p == 1 => b"ALICE",
            _ => b"bob",
        };
        put_cstr(c, ONMSG_PEER, peer);
        // The text: command, eight ints, version tag, four ints. Fixed digits
        // (sscanf's cost varies with them), with zero/non-zero from `e` and
        // `p` in the four ints `OnChallengeReceived` gets as flags.
        let mut ints = [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 1, 2, 3];
        if p == 0 {
            ints[3] = 0;
        }
        if e == 1 {
            ints[4] = 0;
        }
        if e == 0 {
            ints[5] = 0;
            ints[7] = 0;
        }
        if sc == 20 {
            // Two digits: keeps class 20's totals apart from the others'.
            ints[0] = 10;
        }
        let version = if sc == 7 { "v2.0" } else { "v3.1" };
        let i = ints.map(|v| v.to_string());
        let text = format!(
            "{cmd} {} {} {} {} {} {} {} {} {version} {} {} {} {}",
            i[0], i[1], i[2], i[3], i[4], i[5], i[6], i[7], i[8], i[9], i[10], i[11]
        );
        put_cstr(c, ONMSG_TAGS, format!("N=alice\nT=\"{text}\"\n").as_bytes());
        // Callee answers.
        let blocked = match sc {
            3 => a,
            8 => 1,
            _ => 0,
        };
        onmsg_results(c, R_IS_BLOCKED, &[blocked]);
        onmsg_results(c, R_HAS_CHALLENGER, &[e]);
        let (present, connected) = match sc {
            20 => (seed / 21 % 12 < 10, [0, 0]),
            _ => (m != 2, [(m != 1) as u32, n]),
        };
        c.bus.write32(
            GAME_GP.wrapping_add(BUDDY_MAN_GP as u32),
            if present { ONMSG_MGR } else { 0 },
        );
        onmsg_results(c, R_ISCONN, &connected);
        if sc == 20 {
            let (cell, idx) = ONMSG_UNWINDS[(seed / 21 % 12) as usize];
            c.bus.write32(cell + 4, idx);
        }
    }

    /// Cycle totals of named arms of `onmsg_scenario` (the digits are
    /// `(a, m, n, e, p)`; each total is unique to its class unless noted).
    /// The `priv` totals include the real sscanf over the fixed text.
    pub(crate) const ONMSG_PATHS: &[u64] = &[
        1028,  // 0 and 1: below "chat" (0x1000, and the negative kind: signed)
        1026,  // 2: above "chat", not "priv"
        1040,  // 3: chat, blocked
        1051,  // 3: chat, blocked, manager absent: Create, Disconnect
        1138,  // 3: chat posted
        1144,  // 3: chat posted after a Reconnect
        1152,  // 4: cast
        1030,  // 5: priv, 0x200000 exit
        1034,  // 6: priv, no-0x40000000 exit
        11321, // 7: challenge, version differs: badversion
        11365, // 8: challenge, blocked: ignore
        11376, // 8: the same, manager absent
        11552, // 9: challenge, state 0x16, peer: CancelChallenge (getter reconnects)
        11557, // 9: the same, manager absent
        11450, // 10: OnChallengeReceived, state 0x16 other peer, getter 2 connected, flag set
        11456, // 10: the same, getter 2 reconnects
        11473, // 10: manager absent (getter 2 creates and disconnects), flag 0
        11481, // 10: manager absent, flag set
        11400, // 10: state 3, flag 0
        11341, // 11: lockChal, state 0x16, peer: host
        11300, // 11: lockChal, state 0x16, other peer: abortChal reply
        11253, // 12: lockChal, state 0x17: join
        11254, // 13: lockChal, state 3: abortChal reply
        11202, // 14: decline, state 0x16 -> 1
        11200, // 14: decline, state 3 kept
        11474, // 15: abortChal, 0x18, other peer: no post
        11636, // 15: abortChal, 0x18, peer: ResetChalState, post
        11501, // 15: HasChallenger: getter 2 reconnects, RemoveChallenger
        11495, // 15: HasChallenger, getter 2 connected
        11517, // 15: HasChallenger, manager absent at both getters
        11631, // 15: abortChal, state 3: post
        11484, // 16: abortChal, 0x16, other peer: no post
        11635, // 16: abortChal, 0x16, peer: state 1, post
        11301, // 17: ignore, state 0x16 -> 1
        11299, // 17: ignore, state 3 kept
        11573, // 18: badversion, state 0x16 -> 1
        11571, // 18: badversion, state 3 kept
        11525, // 19: unknown command
        11223, // 20: unwind at the command strcmp
        11355, // 20: unwind at cCommSystem_GetVersionTag
        11358, // 20: unwind at the version strcmp
        11440, // 20: unwind at getter 1 IsConnected
        11446, // 20: unwind at getter 1 Reconnect
        11455, // 20: unwind at BuddyMan_IsBlocked
        11513, // 20: unwind at getter 2 IsConnected
        11519, // 20: unwind at getter 2 Reconnect
        11556, // 20: unwind at BuddyMan_OnChallengeReceived
        11438, // 20: unwind at getter 1 Create
        11548, // 20: unwind at getter 2 Disconnect
    ];

    /// Every arm total of [`ONMSG_PATHS`] is taken over the 1008 seeds.
    #[test]
    fn lobby_man_on_message_paths() {
        crate::difftest::require_paths(
            ee::s06::f_00259b10__generated,
            1008,
            ONMSG_PATHS,
            &onmsg_scenario,
        );
    }

    pub(crate) const LOBBY_SELF: u32 = DATA + 0x1000;

    pub(crate) const LOBBY_HEAD: u32 = DATA + 0x1800;

    pub(crate) const GAME_START_MSG: u32 = DATA + 0x2000;

    pub(crate) const GAME_START_RECORD: u32 = DATA + 0x3000;

    driven!(gen_lobby_man_ctor, ee::s06::f_002594d0__generated);

    driven!(gen_lobby_man_dtor, ee::s06::f_00259628__generated);

    /// Tag-parser tables (stand-ins copied from the tags unit's fixture):
    /// the class table at 0x4964c0 and the hex tables at 0x4961c0/0x4962c0.
    pub(crate) fn tables(c: &mut Cpu) {
        c.bus.write8(0x004a_4a70, b'\n');
        for i in 0..256u32 {
            let cls = if (b'a'..=b'z').contains(&(i as u8))
                || (b'A'..=b'Z').contains(&(i as u8))
                || (b'0'..=b'9').contains(&(i as u8))
                || i == b'_' as u32
                || i == b'-' as u32
                || i == b'.' as u32
            {
                2
            } else if i == b'=' as u32 || i == b':' as u32 {
                1
            } else {
                0
            };
            c.bus.write8(0x0049_64c0 + i, cls);
            let v = (i as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(0x0049_61c0 + i, v << 4);
            c.bus.write8(0x0049_62c0 + i, v);
            c.bus
                .write8(0x0049_5fc0 + i, b"0123456789abcdef"[(i >> 4) as usize]);
            c.bus
                .write8(0x0049_60c0 + i, b"0123456789abcdef"[(i & 15) as usize]);
        }
    }

    /// Common machine: game gp, BELibrary dummy at gp-0x1f04, world at
    /// gp-0x848 (interface at +0x78, setup base at +0x7C), lobby instance
    /// at gp-0xC8, self-linked list head, pool/DLHeap allocator. With
    /// `image` the game image is loaded first (the tag tables, the
    /// case-fold table at 0x4963c0, tag names and formats, vtables), else
    /// the stand-in `tables` are written.
    pub(crate) fn lobby_fixture_base(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        image: bool,
    ) -> Rng {
        let mut r = Rng(salt ^ seed as u64);
        scramble(c, &mut r);
        if image {
            elf_image(c);
        }
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x9000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x9800);
        c.bus.write32(DATA + 0x9800 + 0x78, DATA + 0xa000);
        c.bus.write32(DATA + 0x9800 + 0x7c, DATA + 0xd000);
        c.bus.write32(GAME_GP - 0xc8, LOBBY_SELF);
        c.bus.write32(LOBBY_SELF + 0xf0, LOBBY_HEAD);
        c.bus.write32(LOBBY_HEAD, LOBBY_HEAD);
        c.bus.write32(LOBBY_HEAD + 4, LOBBY_HEAD);
        allocator(c);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = entry;
        if !image {
            tables(c);
        }
        r
    }

    // ---- gated BE fakes for OnGameStart (gate: GAME_START_CTRL) ----
    pub(crate) const GAME_START_CTRL: u32 = DATA + 0xf_f000;

    /// Gate word for the OnGameStart fakes (the function's address).
    pub(crate) const GAME_START_MAGIC: u32 = 0x0025_a1d0;

    pub(crate) const R_BE: u32 = DATA + 0xf_f010;

    pub(crate) const R_IFACE: u32 = DATA + 0xf_f014;

    macro_rules! gated {
        ($name:ident, $prev:ident, $cell:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GAME_START_CTRL) == GAME_START_MAGIC {
                    c.cycles += 3;
                    c.g[V0][0] = sx(c.bus.read32($cell));
                    c.pc = r32(c, RA);
                    return;
                }
                crate::difftest::fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    /// Like `gated!`, and the fake charges `$per` cycles per unit of its
    /// argument (`a1 & 0x3f`), so each (event type, event) pair the
    /// OnGameStart kind arms pass has its own cycle total.
    macro_rules! gated_charge {
        ($name:ident, $prev:ident, $per:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GAME_START_CTRL) == GAME_START_MAGIC {
                    c.cycles += 3 + $per * (c.g[A1][0] & 0x3f);
                    c.g[V0][0] = sx(c.bus.read32(R_BE));
                    c.pc = r32(c, RA);
                    return;
                }
                crate::difftest::fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    gated!(
        fake_get_be_cell,
        PREV_GET_BE,
        R_BE,
        ee::s01::f_0014dc80__generated
    );

    gated!(
        fake_get_iface,
        PREV_GET_IFACE,
        R_IFACE,
        ee::s01::f_0014dd58__generated
    );

    gated_charge!(
        fake_set_event_type,
        PREV_SET_EVENT_TYPE,
        40,
        ee::s01::f_00144df0__generated
    );

    gated_charge!(
        fake_set_event,
        PREV_SET_EVENT,
        4,
        ee::s01::f_001451e8__generated
    );

    gated!(
        fake_set_ai,
        PREV_SET_AI,
        R_BE,
        ee::s01::f_00144d98__generated
    );

    pub(crate) fn install_game_start_fakes() {
        use crate::difftest::fakes::hook;
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            fake_get_be_cell,
            &PREV_GET_BE,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            fake_get_iface,
            &PREV_GET_IFACE,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00144DF0),
            fake_set_event_type,
            &PREV_SET_EVENT_TYPE,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_001451E8),
            fake_set_event,
            &PREV_SET_EVENT,
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00144D98),
            fake_set_ai,
            &PREV_SET_AI,
        );
    }

    /// The comm system at gp-0x238: its first channel slot is taken, so
    /// `cCommSystem_CreateChannel` (from `Net_StartGameSetup` in the post
    /// block) returns -1 without opening a DirtySock channel.
    pub(crate) const LOBBY_COMM: u32 = DATA + 0xe_1000;

    /// The game setup `Net_GetGameSetup` returns (world+0x7C + 0xB5ABC).
    pub(crate) const GAME_START_SETUP: u32 = DATA + 0xd000 + 0xb_5abc;

    /// P2 (kind) texts for `seed % 6` and P1 (event) texts for
    /// `seed / 6 % 5` (14 and 16 in range, 13 and 17 out, none: empty).
    pub(crate) const GAME_START_KINDS: [&str; 6] = ["0", "1", "2", "3", "7", "-1"];

    pub(crate) const GAME_START_EVENTS: [Option<&str>; 5] =
        [Some("14"), Some("16"), Some("13"), Some("17"), None];

    /// OnGameStart: kind by `seed % 6`, event by `seed / 6 % 5`, state
    /// 0x18/0x14/9 by `seed / 30 % 3`, the AI flag by `seed / 90 % 2`,
    /// SELF == HOST (we host) by `seed / 180 % 2`, and the option word
    /// (0 vs `0xffff`) by `seed / 360 % 2`. The game image supplies
    /// the tag names, the case-fold table and the empty string; self starts
    /// non-zero except the fields the code reads.
    pub(crate) fn game_start_fixture(c: &mut Cpu, seed: u32) {
        install_game_start_fakes();
        let mut r = lobby_fixture_base(c, seed, 0x25a1_d000, 0x0025_a1d0, true);
        let kind = GAME_START_KINDS[(seed % 6) as usize];
        let event = GAME_START_EVENTS[(seed / 6 % 5) as usize];
        let state = [0x18, 0x14, 9][(seed / 30 % 3) as usize];
        let ai = seed / 90 % 2;
        let host = seed / 180 % 2 == 1;
        let (host_name, oppo) = if host {
            ("hero", "rival")
        } else {
            ("rival", "hero")
        };
        let mut record = format!(
            "NAME=race1\nSELF=hero\nHOST={host_name}\nOPPO={oppo}\nAUTH=key1\n\
             WHEN=1066000000\nP2={kind}\nFROM=10.0.0.2\nADDR=10.0.0.3\nSEED={}\n",
            1000 + seed
        );
        if let Some(e) = event {
            record.push_str(&format!("P1={e}\n"));
        }
        put_str(c, GAME_START_RECORD, record.as_bytes());
        for i in 0..0xc0u32 {
            c.bus.write32(LOBBY_SELF + i * 4, r.next_u32() | 1);
        }
        let empty = c.bus.read32(GAME_GP + 0xda0);
        for off in [0x88u32, 0x90, 0x94, 0x98, 0x9c] {
            c.bus.write32(LOBBY_SELF + off, empty);
        }
        c.bus.write32(LOBBY_SELF, state);
        c.bus.write32(LOBBY_SELF + 0xa4, 5);
        c.bus.write32(LOBBY_SELF + 0xf0, LOBBY_HEAD);
        c.bus.write32(LOBBY_SELF + 0xf4, 0);
        c.bus.write32(GAME_START_MSG + 0xc, GAME_START_RECORD);
        // Globals the configure and post blocks store to start non-zero.
        fill(c, &mut r, TRACK_INDEX, 1);
        fill(c, &mut r, GAME_GP - 0x1f38, 1);
        fill(c, &mut r, GAME_START_SETUP + 4, 4);
        c.bus.write32(GAME_START_SETUP, 0);
        c.bus.write32(GAME_GP - 0x238, LOBBY_COMM);
        c.bus.write32(LOBBY_COMM, 1);
        // Gated BE fakes: getBE -> DATA+0x9000, getInterface -> RI.
        let ri = DATA + 0xa800;
        let vt = DATA + 0xb000;
        c.bus.write32(ri + 0xc, vt);
        c.bus.write16(vt + 8, 0);
        c.bus.write32(vt + 0xc, 0x0014_06c0);
        c.bus.write32(GAME_START_CTRL, GAME_START_MAGIC);
        c.bus.write32(R_BE, DATA + 0x9000);
        c.bus.write32(R_IFACE, ri);
        c.bus.write32(GAME_START_AI_FLAG, ai);
        // A set option word on half the seeds (the `+0x18` address and the
        // `| 0x1c0` bits matter); the all-clear case runs on the rest.
        c.bus.write32(
            BE_OPTION_STATE + 0x18,
            if seed / 360 % 2 == 0 { 0 } else { 0xffff },
        );
        c.g[A0][0] = LOBBY_SELF as u64;
        c.g[A1][0] = GAME_START_MSG as u64;
    }

    /// Did the run post the kind-0xEF event (a node linked at the list tail)?
    pub(crate) fn game_start_posted(c: &mut Cpu) -> bool {
        let node = c.bus.read32(LOBBY_HEAD + 4);
        if node == LOBBY_HEAD {
            return false;
        }
        let event = c.bus.read32(node + 8);
        c.bus.read32(event) == 0xef
    }

    /// The post block runs to the end (the kind-0xEF node is linked) on
    /// every state-0x18/0x14 seed.
    #[test]
    fn lobby_man_on_game_start_posts_to_end_matches() {
        for seed in (0..720).filter(|s| s / 30 % 3 != 2) {
            let mut c = crate::difftest::fresh();
            game_start_fixture(&mut c, seed);
            crate::difftest::run_generated(&mut c, ee::s06::f_0025a1d0__generated);
            assert!(game_start_posted(&mut c), "seed {seed}: no 0xEF event");
        }
    }

    /// Gate word all of this module's fakes check in the machine's RAM.
    pub(crate) const LOBBY_RIG_CTRL: u32 = DATA + 0x30_0000;

    /// Magic value arming the fakes for this module's machines.
    pub(crate) const LOBBY_RIG_MAGIC: u32 = 0x4741_5447;

    /// Mailbox area: forced `v0` per faked callee address.
    pub(crate) const LOBBY_RIG_MAIL: u32 = DATA + 0x31_0000;

    /// Mailbox cell forcing the result of the callee at `addr`.
    pub(crate) fn lobbyrig_mail(addr: u32) -> u32 {
        LOBBY_RIG_MAIL + (addr & 0xfff)
    }

    macro_rules! lobbyrig_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(LOBBY_RIG_CTRL) != LOBBY_RIG_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake_call(c, $addr);
                    if c.pc == ra {
                        c.g[V0][0] = c.bus.read32(lobbyrig_mail($addr)) as u64;
                    }
                }
            )*
            pub(crate) fn lobbyrig_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }
    lobbyrig_fakes!(
        (
            lobbyrig_fake_uistate_find_state,
            LOBBY_RIG_PREV_UISTATE_FIND_STATE,
            ee::s13::OVERRIDE_0039F9D8,
            ee::s13::f_0039f9d8__generated,
            0x0039_f9d8
        ),
        (
            lobbyrig_fake_be_get_instance,
            LOBBY_RIG_PREV_BE_GET_INSTANCE,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            lobbyrig_fake_get_character_by_slot,
            LOBBY_RIG_PREV_GET_CHARACTER_BY_SLOT,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488
        ),
        (
            lobbyrig_fake_set_net_string_a,
            LOBBY_RIG_PREV_SET_NET_STRING_A,
            ee::s01::OVERRIDE_0014EBB8,
            ee::s01::f_0014ebb8__generated,
            0x0014_ebb8
        ),
        (
            lobbyrig_fake_set_net_string_b,
            LOBBY_RIG_PREV_SET_NET_STRING_B,
            ee::s01::OVERRIDE_0014EBD8,
            ee::s01::f_0014ebd8__generated,
            0x0014_ebd8
        ),
        (
            lobbyrig_fake_start_game_setup,
            LOBBY_RIG_PREV_START_GAME_SETUP,
            ee::s07::OVERRIDE_002639E0,
            ee::s07::f_002639e0__generated,
            0x0026_39e0
        ),
        (
            lobbyrig_fake_on_user_stats_reply,
            LOBBY_RIG_PREV_ON_USER_STATS_REPLY,
            ee::s06::OVERRIDE_0025EB00,
            ee::s06::f_0025eb00__generated,
            0x0025_eb00
        ),
        (
            lobbyrig_fake_ea_mem_alloc_named,
            LOBBY_RIG_PREV_EA_MEM_ALLOC_NAMED,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            lobbyrig_fake_ea_mem_free,
            LOBBY_RIG_PREV_EA_MEM_FREE,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            lobbyrig_fake_builtin_delete,
            LOBBY_RIG_PREV_BUILTIN_DELETE,
            ee::s10::OVERRIDE_00317E50,
            ee::s10::f_00317e50__generated,
            0x0031_7e50
        ),
        (
            lobbyrig_fake_bxstring_dtor,
            LOBBY_RIG_PREV_BXSTRING_DTOR,
            ee::s10::OVERRIDE_00318260,
            ee::s10::f_00318260__generated,
            0x0031_8260
        ),
        (
            lobbyrig_fake_uilist_first,
            LOBBY_RIG_PREV_UILIST_FIRST,
            ee::s13::OVERRIDE_0039FAE8,
            ee::s13::f_0039fae8__generated,
            0x0039_fae8
        ),
        (
            lobbyrig_fake_net_event_dtor,
            LOBBY_RIG_PREV_NET_EVENT_DTOR,
            ee::s07::OVERRIDE_00267E18,
            ee::s07::f_00267e18__generated,
            0x0026_7e18
        ),
        (
            lobbyrig_fake_static_init,
            LOBBY_RIG_PREV_STATIC_INIT,
            ee::s07::OVERRIDE_00267468,
            ee::s07::f_00267468__generated,
            0x0026_7468
        ),
    );

    /// `UStr_Copy` bounded like the real thing: the source is a miss-hook
    /// result pointing into the test data area, so copy at most 255 bytes
    /// up to the NUL. The call arguments come from the harness log: the
    /// hook scrambles `a0`-`a3` (see `difftest/fakes.rs`), so reading them
    /// after `fake_call` would copy between two garbage addresses.
    pub(crate) static LOBBY_RIG_PREV_USTR_COPY: AtomicUsize = AtomicUsize::new(0);

    /// Log slot holding the low word of GPR `r` for the most recent fake
    /// call (each entry is `0x220` bytes; GPR `r`'s low word sits at
    /// `+0x10 + 16 * r`).
    pub(crate) fn lobbyrig_logged_arg(c: &mut Cpu, r: usize) -> u32 {
        let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
        c.bus
            .read32(fakes::LOG_START + 0x220 * n + 0x10 + 16 * r as u32)
    }

    pub(crate) fn lobbyrig_fake_ustr_copy(c: &mut Cpu) {
        if c.bus.read32(LOBBY_RIG_CTRL) != LOBBY_RIG_MAGIC {
            return fakes::fall_back(c, &LOBBY_RIG_PREV_USTR_COPY, ee::s08::f_002c2508__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x002c_2508);
        if c.pc != ra {
            return;
        }
        let (mut dst, mut src) = (lobbyrig_logged_arg(c, A0), lobbyrig_logged_arg(c, A1));
        for _ in 0..256 {
            let b = c.lbu(src);
            c.sb(dst, b);
            if b == 0 {
                break;
            }
            dst = dst.wrapping_add(1);
            src = src.wrapping_add(1);
        }
        c.g[V0][0] = c.g[A0][0];
    }

    /// `BE_GetInterface`: interface 1 is the player interface, anything
    /// else the race interface. The index comes from the harness log (see
    /// `lobbyrig_logged_arg`): after `fake_call` `a1` is scrambled, so the
    /// old test could never see index 1 and a port that swapped the two
    /// interfaces would still pass.
    pub(crate) static LOBBY_RIG_PREV_BE_GET_INTERFACE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn lobbyrig_fake_be_get_interface(c: &mut Cpu) {
        if c.bus.read32(LOBBY_RIG_CTRL) != LOBBY_RIG_MAGIC {
            return fakes::fall_back(
                c,
                &LOBBY_RIG_PREV_BE_GET_INTERFACE,
                ee::s01::f_0014dd58__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x0014_dd58);
        if c.pc == ra {
            c.g[V0][0] = if lobbyrig_logged_arg(c, A1) == 1 {
                LOBBY_RIG_PI as u64
            } else {
                LOBBY_RIG_RI as u64
            };
        }
    }

    /// Player interface block handed out by the `BE_GetInterface` fake.
    pub(crate) const LOBBY_RIG_PI: u32 = DATA + 0x1_4000;

    /// Race interface block handed out by the `BE_GetInterface` fake.
    pub(crate) const LOBBY_RIG_RI: u32 = DATA + 0x1_5000;

    /// Arm this module's fakes for the machine `c` (both diff sides get
    /// their own machine, so the gate is per-machine).
    pub(crate) fn lobbyrig_arm(c: &mut Cpu) {
        lobbyrig_install_fakes();
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2508),
            lobbyrig_fake_ustr_copy,
            &LOBBY_RIG_PREV_USTR_COPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            lobbyrig_fake_be_get_interface,
            &LOBBY_RIG_PREV_BE_GET_INTERFACE,
        );
        c.bus.write32(LOBBY_RIG_CTRL, LOBBY_RIG_MAGIC);
    }

    // ------------------------------------------------------------------
    // `LobbyMan_SetupNetRace` (0x259098).

    // ------------------------------------------------------------------
    // `LobbyMan_ForwardEventToUI` (0x259230).

    // ------------------------------------------------------------------
    // `LobbyMan_InitStringFields` (0x268890).

    driven!(gen_init_string_fields, ee::s07::f_00268890__generated);

    // ------------------------------------------------------------------
    // `BuddyMan_dtor` (0x2689b8).

    // ------------------------------------------------------------------
    // `LobbyMan_OnUserStatsReply_Thunk` (0x268e50).

    use ssx3_ee_rt::cpu::sx;
}
