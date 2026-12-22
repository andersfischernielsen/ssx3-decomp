//! Queries on two global objects: whether the debug menu is up, and the world.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::{cpu::reg::GP, funcs::GuestFn, Cpu};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_c098, a_menu_is_active, "MenuSys_IsActive"),
    (0x002d_1bd8, a_world_instance, "World_GetInstance"),
];

// The menu system.
const PAGE_DEPTH: u32 = 0;
const ACTIVE: u32 = 0x54;

/// The world pointer, relative to `gp`.
const WORLD_GP: u32 = 0x16c8;

/// Whether a menu page is open and the menu system is active.
fn menu_is_active(c: &mut Cpu, menu: u32) -> bool {
    c.lw(menu.wrapping_add(PAGE_DEPTH)) != 0 && c.lw(menu.wrapping_add(ACTIVE)) != 0
}

fn world_instance(c: &mut Cpu, gp: u32) -> u32 {
    c.lw(gp.wrapping_add(WORLD_GP)) as u32
}

fn a_menu_is_active(c: &mut Cpu) {
    let active = menu_is_active(c, arg(c, 0));
    set_ret(c, active as u32);
    ret(c);
}

fn a_world_instance(c: &mut Cpu) {
    let world = world_instance(c, c.g[GP][0] as u32);
    set_ret(c, world);
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, require_paths, Rng, DATA, GAME_GP, RA};
    use ssx3_ee_rt::cpu::reg::{A0, SP, V0};

    const RESULT: u32 = DATA + 0x30000;
    const WORDS: [u32; 4] = [0, 1, 0x8000_0000, u32::MAX];

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    /// Compare both bodies over `seeds` fixtures. The old one must take every
    /// path in `paths`, named by its cycle cost.
    fn compare(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        paths: &[u64],
        fixture: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(old, typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(old, seeds, paths, &setup);
    }

    #[test]
    fn menu_is_active_boundary() {
        compare(
            0x002c_c098,
            |c| {
                ssx3_ee::s09::f_002cc098__generated(c);
                journal(c)
            },
            |c| {
                a_menu_is_active(c);
                journal(c)
            },
            16,
            &[5, 7],
            &|c, r, seed| {
                c.g[A0][0] = (r.next_u32() as u64) << 32 | DATA as u64;
                c.bus.write32(DATA, WORDS[seed as usize % 4]);
                c.bus.write32(DATA + 0x54, WORDS[seed as usize / 4]);
            },
        );
    }

    #[test]
    fn world_instance_boundary() {
        compare(
            0x002d_1bd8,
            |c| {
                ssx3_ee::s09::f_002d1bd8__generated(c);
                journal(c)
            },
            |c| {
                a_world_instance(c);
                journal(c)
            },
            8,
            &[2],
            &|c, r, seed| {
                let gp = [GAME_GP, DATA][seed as usize / 4];
                c.g[GP][0] = (r.next_u32() as u64) << 32 | gp as u64;
                c.bus.write32(gp + 0x16c8, WORDS[seed as usize % 4]);
            },
        );
    }
}
