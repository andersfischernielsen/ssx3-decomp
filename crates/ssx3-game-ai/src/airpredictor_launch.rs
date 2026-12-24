//! The start of an air prediction.

use crate::abi::{arg, ret};
use crate::ps2f::Vec4;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::with_air_predictor;

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_3618, set_launch_state, "AirPredictor_SetLaunchState")];

/// Start predicting from `position` and `velocity`, with the time already spent in the air as the
/// first estimate. Both vectors are read again for the simulation: they may lie inside the
/// predictor. Returns that time and the position quad, which stay in `f0` and `v0`.
fn air_predictor_set_launch_state(
    c: &mut Cpu,
    predictor: u32,
    position: u32,
    velocity: u32,
) -> (u32, u128) {
    let src = [position, velocity];
    let air_time = with_air_predictor(c, predictor, |x| {
        x.sim_state = 0;
        x.cur_air_time.to_bits()
    });
    let quad = c.peek_at(&src, |c| c.bus.read128(position));
    with_air_predictor(c, predictor, |x| {
        x.prev_tick_pos = Vec4::from_bits(quad).to_f32s()
    });
    let quad = c.peek_at(&src, |c| c.bus.read128(velocity));
    with_air_predictor(c, predictor, |x| {
        x.prev_tick_vel = Vec4::from_bits(quad).to_f32s()
    });
    let position = c.peek_at(&src, |c| c.bus.read128(position));
    with_air_predictor(c, predictor, |x| {
        x.cur_sim_pos = Vec4::from_bits(position).to_f32s()
    });
    let quad = c.peek_at(&src, |c| c.bus.read128(velocity));
    with_air_predictor(c, predictor, |x| {
        x.total_air_time = f32::from_bits(air_time);
        x.cur_sim_vel = Vec4::from_bits(quad).to_f32s();
    });
    (air_time, position)
}

fn set_launch_state(c: &mut Cpu) {
    let (predictor, position, velocity) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let (air_time, position) = air_predictor_set_launch_state(c, predictor, position, velocity);
    c.f[0] = air_time;
    c.g[V0][0] = position as u64;
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA, fakes, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2};

    const PREDICTOR: u32 = DATA + 0x1000;
    const RESULT: u32 = DATA + 0x300;
    /// Apart from the predictor, on each quad it writes, and with address bits a quad load ignores.
    const SOURCES: [u32; 9] = [
        DATA + 0x2000,
        DATA + 0x200f,
        PREDICTOR + 0x50,
        PREDICTOR + 0x60,
        PREDICTOR + 0x70,
        PREDICTOR + 0x80,
        PREDICTOR + 0x90,
        PREDICTOR + 0xa0,
        DATA + 0x2010,
    ];

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT + 8, c.f[0]);
    }

    /// Every pair of sources.
    #[test]
    fn air_predictor_set_launch_state_boundary() {
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s00::f_00113618__generated(c);
                journal(c)
            },
            |c| {
                set_launch_state(c);
                journal(c)
            },
            81,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3618, 0);
                c.pc = 0x0011_3618;
                fill(c, &mut r, PREDICTOR, 0x40);
                fill(c, &mut r, DATA + 0x2000, 8);
                c.g[A0][0] = PREDICTOR as u64;
                c.g[A1][0] = SOURCES[seed as usize % 9] as u64;
                c.g[A2][0] = SOURCES[seed as usize / 9] as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
