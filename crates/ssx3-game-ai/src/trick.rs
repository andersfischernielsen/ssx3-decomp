//! `src/ai/trick.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-trick-1`): the grab-name table lookup.
//!
//! The table of name pointers (4 bytes each, based at 0x43d160) is `.data` the register-level
//! code reads too, so it stays where it is. Not reproduced on purpose: the cycle charge and
//! the scratch value the old body left in `a0` (the slot address).

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// The grab-name pointer table (`0x440000 - 0x2ea0`).
const GRAB_NAMES: u32 = 0x0043_d160;

/// `char *Trick_GetGrabName(int grab)` (0x116938): the name pointer of grab `grab`.
pub fn trick_get_grab_name(c: &mut Cpu, grab: u32) -> u32 {
    c.lw(GRAB_NAMES.wrapping_add(grab.wrapping_shl(2))) as u32
}

fn a_trick_get_grab_name(c: &mut Cpu) {
    let v = trick_get_grab_name(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_6938, a_trick_get_grab_name, "Trick_GetGrabName")];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::DATA;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    /// This unit's fixture word: where the wrapper stores `v0` (a leaf: no fakes, so no gate
    /// word is needed at `DATA+0x6090`; the magic `0x5e07_0009` marks the data).
    const RES: u32 = DATA + 0x6090;

    fn old(c: &mut Cpu) {
        ssx3_ee::s00::f_00116938__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn typed(c: &mut Cpu) {
        a_trick_get_grab_name(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// A leaf: the table slot read with every index (small, near the table's end, wrapping, with
    /// junk in the upper half of the register that both sides must ignore).
    #[test]
    fn trick_get_grab_name_boundary() {
        fakes::boundary_mapped(
            old,
            typed,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0009, 0);
                c.pc = 0x0011_6938;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RES, 0);
                for i in 0..64 {
                    c.bus.write32(GRAB_NAMES + i * 4, r.next_u32());
                }
                let idx = match seed % 4 {
                    0 => seed % 64,
                    1 => 63 - seed % 8,
                    2 => 0,
                    _ => seed % 16,
                };
                c.g[A0][0] = idx as u64 | ((r.next_u32() as u64) << 32);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
