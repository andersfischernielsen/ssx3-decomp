//! The link from a model instance back to the world object that owns it.

use crate::abi::{arg64, ret, set_ret};
use ssx3_ee_rt::{funcs::GuestFn, Cpu};

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0034_fc80, a_unlink_instance, "WorldObj_UnlinkInstance")];

const INSTANCE_OWNER: u32 = 0xc;

/// Clear the instance's owner if it is `object`. Returns the owner found, or
/// `None` without an instance. Both tests cover the whole register.
fn unlink_instance(c: &mut Cpu, object: u64, instance: u64) -> Option<u32> {
    if instance == 0 {
        return None;
    }
    let link = (instance as u32).wrapping_add(INSTANCE_OWNER);
    let owner = c.lw(link);
    if owner == object {
        c.sw(link, 0);
    }
    Some(owner as u32)
}

/// Without an instance the caller's `v0` survives.
fn a_unlink_instance(c: &mut Cpu) {
    if let Some(owner) = unlink_instance(c, arg64(c, 0), arg64(c, 1)) {
        set_ret(c, owner);
    }
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, require_paths, DATA, RA};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::cell::Cell;

    const OBJECT: u32 = DATA + 0x400;
    const HIGH_OBJECT: u32 = 0x8000_0000 | OBJECT;
    const INSTANCE: u32 = DATA;
    const RESULT: u32 = DATA + 0x30000;
    const SEEDS: u32 = 48;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    // Object registers extended correctly and not, against owners equal in
    // the low word, one off and null. One instance is null in its low word
    // only, so its owner is at address 0xc.
    #[test]
    fn unlink_instance_boundary() {
        let (cleared, kept) = (Cell::new(0), Cell::new(0));
        let old = |c: &mut Cpu| {
            ssx3_ee::s11::f_0034fc80__generated(c);
            journal(c)
        };
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, 0x34fc80, 0);
            c.pc = 0x0034_fc80;
            fill(c, &mut r, 0, 8);
            fill(c, &mut r, INSTANCE, 8);
            let object = [
                sx(OBJECT),
                (r.next_u32() as u64) << 32 | OBJECT as u64,
                sx(HIGH_OBJECT),
                HIGH_OBJECT as u64,
            ][seed as usize % 4];
            let instance = [
                0,
                INSTANCE as u64,
                (r.next_u32() as u64) << 32 | INSTANCE as u64,
                1 << 40,
            ][seed as usize / 4 % 4];
            let owner = [object as u32, object as u32 + 1, 0][seed as usize / 16];
            c.g[A0][0] = object;
            c.g[A1][0] = instance;
            c.bus.write32(instance as u32 + 0xc, owner);
            if instance != 0 {
                let arm = if sx(owner) == object { &cleared } else { &kept };
                arm.set(arm.get() + 1);
            }
        };
        fakes::boundary_mapped(
            old,
            |c| {
                a_unlink_instance(c);
                journal(c)
            },
            SEEDS,
            &setup,
            fakes::kernel_map,
            &[],
        );
        // Without and with an instance, by cycle cost.
        require_paths(old, SEEDS, &[4, 7], &setup);
        assert!(cleared.get() > 0 && kept.get() > 0);
    }
}
