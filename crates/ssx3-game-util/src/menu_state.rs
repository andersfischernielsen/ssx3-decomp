//! Queries on two global objects: whether the debug menu is up, and the world.

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::{Cpu, funcs::GuestFn};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::world::current_world;

/// MenuSys_IsActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_menu_is_active(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002cc098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_menu_is_active)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let active = menu_is_active(c, x0);
        set_ret(c, active as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_c098, a_menu_is_active, "MenuSys_IsActive"),
    (0x002d_1bd8, a_world_instance, "World_GetInstance"),
];

// The menu system.
const PAGE_DEPTH: u32 = 0;
const ACTIVE: u32 = 0x54;

/// Whether a menu page is open and the menu system is active.
fn menu_is_active(c: &mut Cpu, menu: u32) -> bool {
    c.lw(menu.wrapping_add(PAGE_DEPTH)) != 0 && c.lw(menu.wrapping_add(ACTIVE)) != 0
}

fn a_menu_is_active(c: &mut Cpu) {
    adapt(c, e_menu_is_active)
}

fn e_menu_is_active(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(menu_is_active(c, a.w(0)) as u32))
}

fn a_world_instance(c: &mut Cpu) {
    adapt(c, e_world_instance)
}

fn e_world_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(current_world(c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, RA, Rng, fakes, require_paths};
    use ssx3_ee_rt::cpu::reg::GP;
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
        typed: fn(&mut Cpu),
        seeds: u32,
        fixture: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(seeds, &setup);
    }

    #[test]
    fn menu_is_active_boundary() {
        compare(
            0x002c_c098,
            |c| {
                a_menu_is_active(c);
                journal(c)
            },
            16,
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
                a_world_instance(c);
                journal(c)
            },
            8,
            &|c, r, seed| {
                let gp = [GAME_GP, DATA][seed as usize / 4];
                c.g[GP][0] = (r.next_u32() as u64) << 32 | gp as u64;
                c.bus.write32(gp + 0x16c8, WORDS[seed as usize % 4]);
            },
        );
    }
}
