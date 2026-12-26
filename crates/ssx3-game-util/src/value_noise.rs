//! `Noise_Sample1D` (0x2d18b0), native: periodic value noise in one dimension.
//!
//! The table holds 160 samples and a copy of the first one behind them. All arithmetic is PS2
//! float arithmetic in the compiled order. Left out on purpose: cycle charges and the scratch
//! registers (the one caller reads `f0`).

use crate::abi::{farg, ret, set_fret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

const TABLE: Addr = Addr(0x0044_5ab0);
const PERIOD: i32 = 160;

/// `float Noise_Sample1D(float x)` (0x2d18b0): the samples around `x`, blended linearly, with
/// [`PERIOD`] samples to the unit. The index is a signed remainder, so a negative `x` reads the
/// words before the table, as the game does.
fn sample_1d(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let position = x * FpuF32::from_i32(PERIOD);
    let step = position.to_i32();
    let toward_next = position - FpuF32::from_i32(step);
    let index = step.wrapping_rem(PERIOD);
    let mut sample = |i: i32| TABLE.off((i as u32) << 2).read_fpu(c);
    sample(index) * (FpuF32::ONE - toward_next) + sample(index + 1) * toward_next
}

fn a_sample_1d(c: &mut Cpu) {
    let x = farg(c, 0);
    let v = sample_1d(c, x);
    set_fret(c, v);
    ret(c);
}

/// The replacement of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x002d_18b0, a_sample_1d, "Noise_Sample1D")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, kernel_map};

    const MAGIC: u64 = 0x5e0a_4c02;
    const RESULT: u32 = DATA + 0x1_1000;

    fn keep_result(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (result, pc) = (c.f[0], c.pc);
        c.bus.write32(RESULT, result);
        c.bus.write32(RESULT + 4, pc);
    }

    /// Whole and fractional positions, both signs, the last sample and its neighbour, edge bit
    /// patterns and positions too large for an integer, over a table of random samples that
    /// reaches as far before its start as a negative index does.
    #[test]
    fn sample_1d_boundary() {
        fakes::boundary_mapped(
            |c| keep_result(c, ssx3_ee::s09::f_002d18b0__generated),
            |c| keep_result(c, a_sample_1d),
            600,
            &|c, seed| {
                c.pc = 0x002d_18b0;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                for i in -PERIOD..=PERIOD + 1 {
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    TABLE.off((i as u32) << 2).write_u32(c, v);
                }
                c.f[12] = match seed % 6 {
                    0 => r.edge_f32(),
                    1 => ((r.next_u32() % 960) as f32 / 160.0 - 3.0).to_bits(),
                    2 => (159.5f32 / 160.0).to_bits() ^ (r.next_u32() & 0x8000_0000),
                    3 => r.next_u32(),
                    _ => r.f32(3.0),
                };
            },
            kernel_map,
            &[],
        );
    }
}
