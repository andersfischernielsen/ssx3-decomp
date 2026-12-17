//! `src/main/ssxappdtor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw;

pub(crate) use crate::game::fe::festateloadhint::gp;
pub(crate) use crate::game::fe::festateloadhint::load_state_transition_in;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0024_54f8,
        c_game_load_state_transition_in,
        "cGameLoadState_TransitionIn",
    ),
    (
        0x0024_5698,
        c_game_load_state_out_lodge_transition_in,
        "cGameLoadStateOutLodge_TransitionIn",
    ),
    (
        0x0024_58b8,
        c_game_load_state_conquer_transition_in,
        "cGameLoadStateConquer_TransitionIn",
    ),
];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {

    pub(crate) use crate::game::fe::feasyncfile::callee::GAME_LOAD_UPDATE_PLAYER_RANKING;

    /// `operator delete`.
    pub const DELETE: u32 = 0x0031_7e50;
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {

    pub(crate) use crate::game::fe::feasyncfile::table::SPRINTF;

    pub(crate) use crate::game::fe::feasyncfile::table::STR_HASH;

    pub(crate) use crate::game::fe::feasyncfile::table::UI_SCREEN_FIND_OBJECT;

    pub(crate) use crate::game::fe::feasyncfile::table::UI_TEXT_SET_WIDE_STRING;
}

// ---------------------------------------------------------------------------
// Pause stack.

// ---------------------------------------------------------------------------
// AI visual-effects processes and menus.

// ---------------------------------------------------------------------------
// Vfx process hooks.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Deleting destructors.

/// The shared body of the tiny deleting destructors: republish the class's
/// vtable pointer at `off` in `this`, then `operator delete(this)` when bit 0
/// of the destructor flags (`a1`) is set. `ret` is the address the delete
/// returns to (the instruction after its call).
pub(crate) fn vtable_dtor(c: &mut Cpu, vtable: u32, off: u32, ret: u32) {
    guest(c, |c| {
        c.cycles += 7;
        c.g[V0][0] = vtable as u64;
        let frame = Frame::open(c, 0x10);
        let this = r32(c, A0);
        frame.save_ra(c, 0);
        c.g[A1][0] &= 1;
        let deleting = c.g[A1][0] != 0;
        let v = c.g[V0][0];
        c.sw(p(this, off), v);
        if deleting {
            c.cycles += 2;
            call_ptr(c, callee::DELETE, ret)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `int cGameLoadStateOutLodge_TransitionIn(LoadState* s)` (0x245698).
pub fn c_game_load_state_out_lodge_transition_in(c: &mut Cpu) {
    guest(c, |c| load_state_transition_in(c, 0x0024_5698))
}

/// `int cGameLoadStateConquer_TransitionIn(LoadState* s)` (0x2458b8).
pub fn c_game_load_state_conquer_transition_in(c: &mut Cpu) {
    guest(c, |c| load_state_transition_in(c, 0x0024_58b8))
}

/// `void cGameLoadState_TransitionIn(self, refresh)` (0x2454f8): refresh the
/// loading screen's progress text and, when requested, both player rankings.
pub fn c_game_load_state_transition_in(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x110);
        frame.save(c, S0, 0x100);
        let this = abi::arg(c, 0);
        c.g[S0][0] = sx(this);
        frame.save(c, S2, 0xe0);
        frame.save(c, S1, 0xf0);
        frame.save_ra(c, 0xd0);
        c.g[S2][0] = c.g[A1][0];
        c.g[A0][0] = 0x004a_2bc8;
        call_ptr(c, table::STR_HASH, 0x0024_5520)?;
        c.g[A0][0] = lw(c, S0, 0x40);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, table::UI_SCREEN_FIND_OBJECT, 0x0024_552c)?;
        c.g[S1][0] = c.g[V0][0];
        let none = c.g[S1][0] == 0;
        c.g[V0][0] = Addr(gp(c, 0x2a74)).lw(c);
        if !none {
            c.cycles += 10;
            c.g[A1][0] = 0x004a_2bd0;
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
            c.cvt_w_s(1, 0);
            c.mfc1(6, 1);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, table::SPRINTF, 0x0024_5554)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, table::UI_TEXT_SET_WIDE_STRING, 0x0024_5560)?;
        }
        c.cycles += 2;
        let no_refresh = c.g[S2][0] == 0;
        c.g[A0][0] = c.g[S0][0];
        if !no_refresh {
            c.cycles += 5;
            c.g[A1][0] = 0;
            callee::GAME_LOAD_UPDATE_PLAYER_RANKING.call(c, 0x0024_5570)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = 1;
            callee::GAME_LOAD_UPDATE_PLAYER_RANKING.call(c, 0x0024_557c)?;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x100);
        c.g[V0][0] = 0;
        frame.restore(c, S1, 0xf0);
        frame.restore(c, S2, 0xe0);
        frame.restore_ra(c, 0xd0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cGameLoadState_Init (0x0000245418).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::ptr;

    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::put_text;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_11 as base;

    pub(crate) use crate::game::fe::feasyncfile::tests::hash_object_2 as hash_object;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_3 as w;

    pub(crate) use crate::game::fe::festateloadhint::tests::load_state_fixture;

    pub(crate) use crate::game::fe::festateloadhint::tests::SEEDS_2 as SEEDS_3;

    // ------------------------------------ AI visual-effect processes / menus

    /// The allocator mutex (`EA_Mutex` at 0x538b00); "held by this thread"
    /// (id 0x42, which the first fake syscall also returns) so the real
    /// `__builtin_delete` takes its fast path.
    pub(crate) const MEM_MUTEX: u32 = 0x0053_8b00;

    pub(crate) fn alloc_setup(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(MEM_MUTEX + 4, 0x42);
        c.bus.write32(LOG_RESULTS, 0x42);
        c.bus.write32(MEM_MUTEX + 8, r.next_u32() % 4);
    }

    // ------------------------------------------------------------ destructors

    /// A deleting-destructor test: `this` is a scratch object, `a1` picks the
    /// deleting / non-deleting branch, and the real `operator delete` runs
    /// (fast path of the allocator mutex).
    pub(crate) fn dtor_case(generated: GuestFn, hand: GuestFn, salt: u64) {
        check(generated, hand, 40, &|c, seed| {
            let mut r = machine(c, seed, salt, 1);
            alloc_setup(c, &mut r);
            c.g[A0][0] = ptr(&mut r) as u64;
            c.g[A1][0] = (seed % 2) as u64;
        });
    }

    #[test]
    fn c_game_load_state_out_lodge_transition_in_matches() {
        check(
            ssx3_ee::s06::f_00245698__generated,
            c_game_load_state_out_lodge_transition_in,
            SEEDS_3,
            &|c, seed| load_state_fixture(c, seed, 0x245698),
        );
    }

    #[test]
    fn c_game_load_state_conquer_transition_in_matches() {
        check(
            ssx3_ee::s06::f_002458b8__generated,
            c_game_load_state_conquer_transition_in,
            SEEDS_3,
            &|c, seed| load_state_fixture(c, seed, 0x2458b8),
        );
    }

    #[test]
    fn c_game_load_state_transition_in_matches() {
        check(
            ssx3_ee::s06::f_002454f8__generated,
            c_game_load_state_transition_in,
            20,
            &|c, seed| {
                let _r = base(c, seed, 0x2454f8, 2);
                let this = DATA + 0x1000;
                let screen = DATA + 0x2000;
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (seed & 1) as u64;
                w(c, this + 0x40, screen);
                hash_object(c, screen, DATA + 0x3000);
                w(c, DATA + 0x3000 + 8, DATA + 0x3100);
                c.bus.write16(DATA + 0x3148, 0x48);
                w(c, DATA + 0x314c, 0);
                w(c, GAME_GP.wrapping_add(0x2a74), DATA + 0x4000);
                w(c, DATA + 0x4000 + 0x38, 3.5f32.to_bits());
                put_text(c, 0x004a_2bd0, b"");
            },
        );
    }
}
