//! App module fade progression. The tick-rate patch already scales the
//! two step words in the literal pool.

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::GP;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const LEVEL: u32 = 4;
const DIRECTION: u32 = 8;
const UP_STEP_FROM_GP: u32 = 0x51b0;
const DOWN_STEP_FROM_GP: u32 = 0x51ac;

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0023_1d18, a_update_fade, "AppModule_UpdateFade")];

/// Rising fades can overshoot. On the way down a negative result is
/// stored, then replaced with zero. The caller still sees the difference.
fn update_fade(c: &mut Cpu, fade: Addr, gp: u32) -> (u32, FpuF32, Option<bool>) {
    let direction = fade.off(DIRECTION).read_u32(c);
    let level = fade.off(LEVEL);
    let current = level.read_fpu(c);
    if direction == 0 {
        let step = Addr(gp.wrapping_sub(DOWN_STEP_FROM_GP)).read_fpu(c);
        let next = current - step;
        let below = next.lt(FpuF32::ZERO);
        level.write_fpu(c, next);
        if below {
            level.write_fpu(c, FpuF32::ZERO);
        }
        (direction, next, Some(below))
    } else {
        let step = Addr(gp.wrapping_sub(UP_STEP_FROM_GP)).read_fpu(c);
        let next = current + step;
        level.write_fpu(c, next);
        (direction, next, None)
    }
}

fn a_update_fade(c: &mut Cpu) {
    let fade = Addr(abi::arg(c, 0));
    let (direction, next, comparison) = update_fade(c, fade, abi::r32(c, GP));
    abi::set_ret(c, direction);
    abi::set_fret(c, next);
    if let Some(below) = comparison {
        abi::set_fcc(c, below);
    }
    abi::ret(c);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fresh, DATA, GAME_GP};
    use crate::ssx3_ee::s06;
    use ssx3_ee_rt::cpu::reg::{A0, RA, SP, V0, V1};
    use ssx3_game_base::tick;

    const FADE: u32 = DATA + 0x71_1000;
    const LOG: u32 = FADE + 0x80;

    fn observe(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            c.bus.write128(LOG + 16 * i as u32, abi::gpr128(c, reg));
        }
        c.bus.write32(LOG + 0x40, c.pc);
        c.bus.write32(LOG + 0x44, c.fcr31);
        c.bus.write32(LOG + 0x48, c.f[0]);
    }

    // Down below, at and above zero, up through one, either incoming FCC,
    // a relocated pool, a level aliasing the step and unusual float bits.
    #[test]
    fn app_module_update_fade_boundary() {
        fakes::boundary_mapped(
            |c| observe(c, s06::f_00231d18__generated),
            |c| observe(c, a_update_fade),
            128,
            &|c, seed| {
                let mut rng = fakes::machine(c, seed, 0x231d18, 0);
                c.pc = 0x0023_1d18;
                let bias = if seed & 2 == 0 { 0 } else { 0x400 };
                c.g[GP][0] = 0x63de_458a_0000_0000 | u64::from(GAME_GP + bias);
                abi::set_fcc(c, seed & 1 != 0);
                let mut up = 0.375f32.to_bits();
                let mut down = 0.25f32.to_bits();
                let (direction, level) = match seed / 4 {
                    0 => (0, 0.125f32.to_bits()),
                    1 => (0, down),
                    2 => (0, 1.5f32.to_bits()),
                    3 => (1, 0.875f32.to_bits()),
                    4 => (u32::MAX, 0.5f32.to_bits()),
                    5 => (0, down),
                    6 => (0x8000_0000, up),
                    _ => {
                        up = rng.edge_f32();
                        down = rng.edge_f32();
                        let dir = if seed & 4 == 0 { 0 } else { rng.next_u32() };
                        (dir, rng.edge_f32())
                    }
                };
                let pool = 0x0049_df40 + bias;
                let fade = match seed / 4 {
                    5 => pool,
                    6 => pool - 4,
                    _ => FADE,
                };
                c.bus.write32(pool, up);
                c.bus.write32(pool + 4, down);
                c.bus.write32(fade + 4, level);
                c.bus.write32(fade + 8, direction);
                c.g[A0][0] = 0x2a1e_2fe7_0000_0000 | u64::from(fade);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn fade_uses_the_patched_step_once() {
        for hz in [120, 240] {
            let mut c = fresh();
            tick::set_for_test(&mut c, hz);
            assert_eq!(tick::rate(&mut c), hz);
            let step = tick::step_bits(hz);
            c.g[GP][0] = u64::from(GAME_GP);
            c.g[A0][0] = u64::from(FADE);
            c.bus.write32(0x0049_df40, step);
            c.bus.write32(0x0049_df44, step);
            c.bus.write32(FADE + 4, 0);
            c.bus.write32(FADE + 8, 1);
            a_update_fade(&mut c);
            assert_eq!(c.bus.read32(FADE + 4), step);
            c.bus.write32(FADE + 8, 0);
            a_update_fade(&mut c);
            assert_eq!(c.bus.read32(FADE + 4), 0);
            assert!(!c.fcc());
            a_update_fade(&mut c);
            assert_eq!(c.bus.read32(FADE + 4), 0);
            assert_eq!(c.f[0], step | 0x8000_0000);
            assert!(c.fcc());
        }
    }
}
