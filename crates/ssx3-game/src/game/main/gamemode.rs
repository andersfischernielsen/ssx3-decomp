//! `src/main/gamemode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0023_a4f0,
    gm_handler1_pick_opponents,
    "GMHandler1_PickOpponents",
)];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    // s00

    // s01

    pub const BE_GET_RIDER_PROFILE: Callee = Callee {
        addr: 0x0014_a0e0,
        f: ee::s01::f_0014a0e0,
    };

    // s03

    // s07

    // s08
    pub const USTR_TO_ASCII: Callee = Callee {
        addr: 0x002c_2580,
        f: ee::s08::f_002c2580,
    };

    pub const CPS2_MEM_CARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::f_002c48c0,
    };

    // s09

    // s10

    pub const OPERATOR_NEW_NAMED: Callee = Callee {
        addr: 0x0031_7e30,
        f: ee::s10::f_00317e30,
    };

    pub const CBX_STRING_ALLOC_BUFFER: Callee = Callee {
        addr: 0x0031_8040,
        f: ee::s10::f_00318040,
    };

    pub const EA_MEM_FREE: Callee = Callee {
        addr: 0x0031_7e98,
        f: ee::s10::f_00317e98,
    };

    pub const BUILTIN_DELETE: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::f_00317e50,
    };

    // s12
    pub const TEX_MAN_UNLOCK_VRAM: Callee = Callee {
        addr: 0x0036_7b60,
        f: ee::s12::f_00367b60,
    };

    // s13
    pub const UI_LIST_NODE_IS_SENTINEL: Callee = Callee {
        addr: 0x0039_7718,
        f: ee::s13::f_00397718,
    };

    pub const UI_LIST_DELETE_ALL: Callee = Callee {
        addr: 0x0039_7948,
        f: ee::s13::f_00397948,
    };

    pub const UI_LIST_ACCEPT_VISITOR: Callee = Callee {
        addr: 0x0039_79f8,
        f: ee::s13::f_003979f8,
    };

    pub const UI_LIST_NODE_DTOR_BODY: Callee = Callee {
        addr: 0x003a_4868,
        f: ee::s13::f_003a4868,
    };

    pub const CSTREAM_MAN_RESET: Callee = Callee {
        addr: 0x003a_6ed8,
        f: ee::s13::f_003a6ed8,
    };

    pub const CSTREAM_MAN_FREE_BUFFERS: Callee = Callee {
        addr: 0x003a_6f38,
        f: ee::s13::f_003a6f38,
    };

    // Cross-shard calls the generator wrote as `call_indirect`.

    pub const MEMCPY: u32 = 0x0041_605c;

    pub const STRCPY: u32 = 0x0041_66f4;
}

// ---------------------------------------------------------------------------
// GM save/load handlers: `save`/`load` are virtual methods on the handler
// object at `this`; each handler forwards its own state block.

// ---------------------------------------------------------------------------
// Helpers.

/// The low 32 bits of a register (an object pointer or a 32-bit value).
#[inline]
pub(crate) fn low(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

/// The current stack pointer.
#[inline]
pub(crate) fn sp_2(c: &Cpu) -> u32 {
    c.g[SP][0] as u32
}

/// `gp + off` for a `gp`-relative global (the game's `gp` is in `c.g[GP]`).
#[inline]
pub(crate) fn gpo(c: &Cpu, off: i32) -> u32 {
    if off >= 0 {
        low(c, GP).wrapping_add(off as u32)
    } else {
        low(c, GP).wrapping_sub((-off) as u32)
    }
}

/// `lw off(reg)`.
#[inline]
pub(crate) fn lw_r(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(low(c, reg).wrapping_add(off)).lw(c)
}

/// `lh off(reg)` (sign-extended).
#[inline]
pub(crate) fn lh_r(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(low(c, reg).wrapping_add(off)).lh(c)
}

/// `sw off(reg)`.
#[inline]
pub(crate) fn sw_r(c: &mut Cpu, reg: usize, off: u32, v: u64) {
    let a = low(c, reg).wrapping_add(off);
    c.sw(a, v);
}

// ---------------------------------------------------------------------------
// `GMHandler_Start` (0x238c80): reset the game-mode singleton's fields, clear
// its two 0x28-byte arrays and dispatch its entry vtable function.

// ---------------------------------------------------------------------------
// Game-mode resets and deadlines (tick rate).
//
// The game-mode manager (`gp-0x480`) keeps a deadline at +0x78 that the
// handlers' `v06` callbacks compare with the AI update counter (world ->
// +0x84 -> +0xc -> +0x8, one step per game update): the resets set it to
// `seconds * 60` and `GMHandler0_v06` / `GMHandler9_v06` extend it by
// `seconds * 60`. The 60 is updates per second: at another game rate it is
// [`crate::tick::rate`] (60 at 60), so the deadline is the same wall time.

/// `void GMHandler1_PickOpponents(self)` (0x23a4f0): picks the opponents of
/// a single-player event. Asks the BE for the player (interface 1) and race
/// (interface 0) objects, the human rider's character (`charA`) and the peak
/// rival's character (`charB`), then builds `arr[10]` on the stack:
/// `arr[0] = GMrand() % 7 + 10`, `arr[1] = GMrand() % 6 + 10` (+1 when not
/// below `arr[0]`), `arr[2..]` = the characters 0..9 except `charA`/`charB`
/// (while there is room), shuffles the array (`GameRand_Shuffle(arr, 10)`)
/// and writes charA and the array's entries into the handler's slots
/// (+0x10, +0x14..+0x24, +0x34..+0x3c, +0x50, +0x54). Frame 0x70 (s0-s2).
pub fn gm_handler1_pick_opponents(c: &mut Cpu) {
    const GET_BE: u32 = 0x0014_dc80;
    const GET_INTERFACE: u32 = 0x0014_dd58;
    const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
    const GET_CHARACTER: u32 = 0x0014_7398;
    const GET_PEAK_RIVAL: u32 = 0x0014_5750;
    const RAND: Callee = Callee {
        addr: 0x0023_7cd8,
        f: ee::s06::f_00237cd8,
    };
    const SHUFFLE: Callee = Callee {
        addr: 0x0023_c770,
        f: ee::s06::f_0023c770,
    };
    guest(c, |c| {
        c.cycles += 31;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S2, 0x40);
        frame.save(c, S0, 0x60);
        frame.save(c, S1, 0x50);
        frame.save_ra(c, 0x30);
        c.g[S2][0] = c.g[A0][0];
        call_ptr(c, GET_BE, 0x0023_a50c)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, GET_INTERFACE, 0x0023_a518)?;
        c.g[S0][0] = c.g[V0][0]; // player interface
        call_ptr(c, GET_BE, 0x0023_a520)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, GET_INTERFACE, 0x0023_a52c)?;
        c.g[S1][0] = c.g[V0][0]; // race interface
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = 0;
        call_ptr(c, GET_HUMAN_RIDER, 0x0023_a53c)?;
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, GET_CHARACTER, 0x0023_a548)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[S0][0] = c.g[V0][0]; // charA
        call_ptr(c, GET_PEAK_RIVAL, 0x0023_a554)?;
        c.g[S1][0] = c.g[V0][0]; // charB

        RAND.call(c, 0x0023_a55c)?;
        c.g[V1][0] = 7;
        c.divu(0, V0, V1);
        c.cycles += 8;
        c.g[A0][0] = c.hi[0];
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0xa));
        let arr = r32(c, SP);
        c.sw(arr, c.g[A0][0]);
        RAND.call(c, 0x0023_a57c)?;
        c.g[V1][0] = 6;
        c.divu(0, V0, V1);

        c.cycles += 6;
        c.g[V0][0] = c.lw(arr);
        c.g[A0][0] = c.hi[0];
        c.g[V1][0] = sx(r32(c, A0).wrapping_add(0xa));
        c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let below = c.g[V0][0] != 0;
        c.sw(arr.wrapping_add(4), c.g[V1][0]);
        if !below {
            c.cycles += 2;
            c.g[V0][0] = sx(r32(c, A0).wrapping_add(0xb));
            c.sw(arr.wrapping_add(4), c.g[V0][0]);
        }

        // arr[n + 2] = i for every character i in 0..10 other than charA and
        // charB, while n + 2 < 10.
        c.cycles += 3;
        c.g[A1][0] = 0;
        c.g[V1][0] = 0;
        c.g[A0][0] = sx(arr.wrapping_add(8));
        loop {
            c.cycles += 3;
            c.g[V0][0] = ((c.g[V1][0] as i64) < 10) as u64;
            if c.g[V0][0] == 0 {
                c.g[A0][0] = c.g[SP][0];
                break;
            }
            c.cycles += 2;
            let is_a = c.g[V1][0] == c.g[S0][0];
            c.g[V0][0] = sx(r32(c, A1).wrapping_add(2));
            let mut still_room_known = false;
            if is_a {
                // skipped: fall to the common "v0 = (a1 + 2) < 10" below
            } else {
                c.cycles += 2;
                let is_b = c.g[V1][0] == c.g[S1][0];
                c.g[V0][0] = ((c.g[V0][0] as i64) < 10) as u64;
                if is_b {
                    still_room_known = true;
                } else {
                    c.cycles += 4;
                    c.sw(r32(c, A0), c.g[V1][0]);
                    c.g[A1][0] = sx(r32(c, A1).wrapping_add(1));
                    c.g[A0][0] = sx(r32(c, A0).wrapping_add(4));
                    c.g[V0][0] = sx(r32(c, A1).wrapping_add(2));
                }
            }
            if !still_room_known {
                c.cycles += 1;
                c.g[V0][0] = ((c.g[V0][0] as i64) < 10) as u64;
            }
            c.cycles += 2;
            let room = c.g[V0][0] != 0;
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(1));
            if room {
                if event_due(c) {
                    deliver_event_here(c, 0x0023_a5b8);
                }
                continue;
            }
            c.cycles += 1;
            c.g[A0][0] = c.g[SP][0];
            break;
        }

        c.cycles += 29;
        c.g[A1][0] = 10;
        SHUFFLE.call(c, 0x0023_a5fc)?;
        let arr = r32(c, SP);
        c.g[V1][0] = c.lw(arr);
        c.g[A0][0] = c.lw(arr.wrapping_add(0x4));
        c.g[A1][0] = c.lw(arr.wrapping_add(0x8));
        c.g[A2][0] = c.lw(arr.wrapping_add(0xc));
        c.g[A3][0] = c.lw(arr.wrapping_add(0x10));
        c.g[T0][0] = c.lw(arr.wrapping_add(0x14));
        c.g[T1][0] = c.lw(arr.wrapping_add(0x18));
        c.g[T2][0] = c.lw(arr.wrapping_add(0x1c));
        c.g[T3][0] = c.lw(arr.wrapping_add(0x20));
        c.g[V0][0] = c.lw(arr.wrapping_add(0x24));
        let this = r32(c, S2);
        c.sw(this.wrapping_add(0x10), c.g[S0][0]);
        c.sw(this.wrapping_add(0x54), c.g[V0][0]);
        c.sw(this.wrapping_add(0x14), c.g[V1][0]);
        c.sw(this.wrapping_add(0x18), c.g[A0][0]);
        c.sw(this.wrapping_add(0x1c), c.g[A1][0]);
        c.sw(this.wrapping_add(0x20), c.g[A2][0]);
        c.sw(this.wrapping_add(0x24), c.g[A3][0]);
        c.sw(this.wrapping_add(0x34), c.g[T0][0]);
        c.sw(this.wrapping_add(0x38), c.g[T1][0]);
        c.sw(this.wrapping_add(0x3c), c.g[T2][0]);
        c.sw(this.wrapping_add(0x50), c.g[T3][0]);
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

// Callees of the game-mode handlers (generated addresses).

#[cfg(test)]
pub(crate) mod tests {
    use crate::game::main::game::tests::fake_get_be;
    use crate::game::main::game::tests::PREV_GET_BE;
    use crate::game::main::game::tests::{fake_be_get_interface, PREV_BE_GET_INTERFACE};

    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    pub(crate) const SEEDS: u32 = 200;

    // ------------------------------------------------------------------
    // GM save/load handlers.

    pub(crate) const SEEDS_2: u32 = 24;

    pub(crate) fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    pub(crate) fn h(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    /// The zeroed BE-library singleton at `gp-0x1f04` (else the FE helpers walk
    /// into the lazy disc load).
    pub(crate) fn be_library(c: &mut Cpu) {
        w(c, GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
    }

    /// `{delta, fn}` at `vt + off`.
    pub(crate) fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, f: u32) {
        h(c, vt + off, delta as u16);
        w(c, vt + off + 4, f);
    }

    // ------------------------------------------------------------------
    // Game-mode resets and deadlines (tick rate).

    use crate::difftest::fakes;

    pub(crate) use crate::game::ai::ai::tests::oc432_fake;

    pub(crate) use crate::game::ai::ai::tests::OC432_CTRL;
    pub(crate) use crate::game::ai::ai::tests::OC432_MAGIC;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    oc432_fake!(
        fake_get_human_rider,
        PREV_GET_HUMAN_RIDER,
        ee::s01::f_00146e98__generated,
        0x0014_6e98
    );

    oc432_fake!(
        fake_get_character,
        PREV_GET_CHARACTER,
        ee::s01::f_00147398__generated,
        0x0014_7398
    );

    oc432_fake!(
        fake_get_peak_rival,
        PREV_GET_PEAK_RIVAL,
        ee::s01::f_00145750__generated,
        0x0014_5750
    );

    oc432_fake!(
        fake_game_rand_next,
        PREV_GAME_RAND_NEXT,
        ee::s06::f_00237cd8__generated,
        0x0023_7cd8
    );

    oc432_fake!(
        fake_game_rand_shuffle,
        PREV_GAME_RAND_SHUFFLE,
        ee::s06::f_0023c770__generated,
        0x0023_c770
    );

    /// `GMHandler1_PickOpponents`: the BE getters, the rand and the shuffle
    /// are logging fakes; the two characters come from forced results (some
    /// equal to loop indices, so the skip branches run, some out of range).
    #[test]
    fn gm_handler1_pick_opponents_matches() {
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            fake_get_be,
            &PREV_GET_BE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            fake_be_get_interface,
            &PREV_BE_GET_INTERFACE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00146E98),
            fake_get_human_rider,
            &PREV_GET_HUMAN_RIDER,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00147398),
            fake_get_character,
            &PREV_GET_CHARACTER,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00145750),
            fake_get_peak_rival,
            &PREV_GET_PEAK_RIVAL,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00237CD8),
            fake_game_rand_next,
            &PREV_GAME_RAND_NEXT,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_0023C770),
            fake_game_rand_shuffle,
            &PREV_GAME_RAND_SHUFFLE,
        );
        fakes::covered(
            ee::s06::f_0023a4f0__generated,
            gm_handler1_pick_opponents,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x23a4f0, 10);
                c.bus.write32(OC432_CTRL, OC432_MAGIC);
                c.g[A0][0] = DATA as u64;
                let pick =
                    |r: &mut Rng| [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 20][(r.next_u32() % 10) as usize];
                c.bus.write32(fakes::LOG_RESULTS + 4 * 5, pick(&mut r));
                c.bus.write32(fakes::LOG_RESULTS + 4 * 6, pick(&mut r));
                c.bus.write32(fakes::LOG_RESULTS + 4 * 7, r.next_u32() | 1);
                let _ = seed;
            },
        );
    }
}
