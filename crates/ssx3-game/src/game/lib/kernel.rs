//! `src/lib/kernel.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::Callee;
use crate::events::deliver_event_here;
use crate::events::event_due;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `libkernl_vprintf` (`0x00425638`).
    pub(crate) const VPRINTF: Callee = Callee {
        addr: 0x0042_5638,
        f: ee::s15::f_00425638,
    };

    /// Direct-call target: f_00423e50 (0x0042_3e50).
    pub(crate) const GET_PARAM: Callee = Callee {
        addr: 0x0042_3e50,
        f: ee::s15::f_00423e50,
    };

    /// Direct-call target: f_00424020 (0x0042_4020).
    pub(crate) const FLUSH_CACHE: Callee = Callee {
        addr: 0x0042_4020,
        f: ee::s15::f_00424020,
    };
}

// ---------------------------------------------------------------------------
// Kernel syscall wrappers. Each sets the syscall code in `v1`, traps (the
// return address is `ret`, the trap itself at `ret - 4`), delivers any due
// event and returns whatever the trap left in `v0`.

/// The `syscall` trap: `pc = ret`, invoke the syscall hook at `at`; `false`
/// when the hook unwound (a thread switch mid-syscall).
#[inline]
pub(crate) fn do_syscall(c: &mut Cpu, at: u32, ret: u32) -> bool {
    c.pc = ret;
    c.syscall(at);
    c.pc == ret
}

/// The event check the syscall wrappers make just before returning (the
/// result of `event` is ignored, as compiled code ignores it).
#[inline]
pub(crate) fn event_if_due(c: &mut Cpu) {
    if event_due(c) {
        deliver_event_here(c, c.pc);
    }
}

/// One `syscall` wrapper: 4 cycles, `v1 = code`, trap at `at`, return to
/// `ret`, then a due-event check and `jr ra`.
#[inline]
pub(crate) fn syscall_wrapper(c: &mut Cpu, code: u32, at: u32, ret: u32) {
    c.cycles += 4;
    c.g[V1][0] = sx(code);
    if !do_syscall(c, at, ret) {
        return;
    }
    event_if_due(c);
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// InvalidDCache (0x4247d8)

// ---------------------------------------------------------------------------
// SyncDCache (0x424698)

// --------------------------------------------------------------------- _exit

// ---------------------------------------------------------------------------
// exit

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    pub(crate) const SEEDS: u32 = 200;

    // ------------------------------------------------------------ syscalls

    /// Every syscall wrapper: fake syscalls (which may unwind), all argument
    /// registers scrambled.
    pub(crate) fn syscall_test(gen: GuestFn, hand: GuestFn, salt: u64) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, salt, 1);
            // A few varied pointers in the argument registers.
            for i in 0..4 {
                c.g[[A0, A1, A2, A3][i]][0] = (DATA + (r.next_u32() & 0xfff0)) as u64;
            }
        };
        covered(gen, hand, SEEDS, &setup);
    }

    // ------------------------------------------------------- syscall wrappers

    use crate::difftest::fakes;

    pub(crate) const GATE_MAGIC: u32 = 0x4d42_4e44;

    /// Gate for the `Deci2Kputs` fake below.
    pub(crate) const KPUTS_GATE: u32 = DATA + 0x6638;

    /// `Deci2Kputs` with the gate set: swallow the string without touching
    /// hardware. Anywhere else (or with the gate clear): the slot body.
    pub(crate) fn fake_kputs(c: &mut Cpu) {
        if c.bus.read32(KPUTS_GATE) != GATE_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_kputs),
                ee::s15::f_0042ca58__generated,
            );
        }
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn hook_kputs() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_0042CA58),
            fake_kputs,
            fakes::prev_cell(fake_kputs),
        );
    }
}
