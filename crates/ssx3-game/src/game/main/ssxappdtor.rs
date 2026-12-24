//! `src/main/ssxappdtor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {

    /// `operator delete`.
    pub const DELETE: u32 = 0x0031_7e50;
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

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
}
