//! `GameModule_GetSplashManager` (`GameModule`, 0x2306a8), native: one of the game module's two
//! splash managers, from the typed `GameModule`.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::GameModule;

/// `void* GameModule_GetSplashManager(GameModule*, int index)` (0x2306a8).
pub fn game_module_get_splash_manager(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let slot =
        c.read_object::<GameModule, _>(this, |g| g.splash_manager.get(index as usize).copied());
    match slot {
        Some(v) => v,
        None => {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "GameModule_GetSplashManager: index past the two splash managers",
            );
            0
        }
    }
}

fn a_game_module_get_splash_manager(c: &mut Cpu) {
    adapt(c, e_game_module_get_splash_manager)
}

fn e_game_module_get_splash_manager(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(game_module_get_splash_manager(c, a.w(0), a.w(1))))
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0023_06a8,
    a_game_module_get_splash_manager,
    "GameModule_GetSplashManager",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    const SALT: u64 = 0x4e38_4301;

    // The fixtures live in `DATA + 0x10000..0x20000`.
    const W: u32 = DATA + 0x1_0000;
    const RES: u32 = W + 0x600;
    const THIS: u32 = W + 0x8000;

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// Both indices of the table (the typed port halts past it: a state the game never reaches).
    #[test]
    fn game_module_get_splash_manager_boundary() {
        store_v0!(t, a_game_module_get_splash_manager);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ 0x2306a8, 0);
                c.pc = 0x0023_06a8;
                fill(c, &mut r, THIS, 0x40);
                let index = pick(&mut r, &[0, 1]);
                args(c, &[THIS, index]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
