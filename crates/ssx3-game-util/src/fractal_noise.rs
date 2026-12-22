//! One-dimensional fractal noise.

use crate::abi::arg64;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::object_calls::{back_edge, call, enter};

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x002d_1928, a_fractal_1d, "Noise_Fractal1D")];

const SAMPLE_1D: u32 = 0x002d_18b0;
const HALF: FpuF32 = FpuF32(0x3f00_0000);

/// Sum octaves of noise at `x`, each at twice the frequency and half the height of the one
/// before. The last octave counts twice, as in the original.
fn fractal_1d(c: &mut Cpu, octaves: i64, x: FpuF32) -> Result<FpuF32, Unwound> {
    let (mut frequency, mut height) = (FpuF32::ONE, FpuF32::ONE);
    let (mut sum, mut last) = (FpuF32::ZERO, FpuF32::ZERO);
    let mut left = octaves as u32;
    let mut more = octaves > 0;
    while more {
        c.f[12] = (x * frequency).0;
        frequency = frequency + frequency;
        call(c, SAMPLE_1D, &[])?;
        last = FpuF32(c.f[0]) * height;
        height = height * HALF;
        sum = sum + last;
        left = left.wrapping_sub(1);
        more = left != 0;
        if more {
            back_edge(c, 0x002d_1970);
        }
    }
    Ok(sum + last)
}

fn a_fractal_1d(c: &mut Cpu) {
    let (octaves, x) = (arg64(c, 0) as i64, FpuF32(c.f[12]));
    enter(c, 0x50, |c| {
        c.f[0] = fractal_1d(c, octaves, x)?.0;
        Ok(())
    });
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        fake sample = s09::OVERRIDE_002D18B0, f_002d18b0__generated;
    }

    journaled!(
        old_noise,
        new_noise,
        s09::f_002d1928__generated,
        a_fractal_1d,
        F0
    );

    /// No octaves (zero, negative and a negative 64-bit value with a positive low word), then
    /// one to six, some with bits above the low word.
    #[test]
    fn noise_fractal_1d_boundary() {
        compare(
            old_noise,
            new_noise,
            240,
            (6, 0),
            &[0x002d_1970],
            &|c, seed| {
                arm();
                let mut r = machine(c, GATE, seed, 0x002d_1928, 6);
                let few = [0, u64::MAX, 0xffff_ffff_0000_0003, 1, 2, 3, 4, 1 << 32 | 5];
                c.g[A0][0] = if seed % 4 == 3 {
                    6
                } else {
                    few[r.next_u32() as usize % 8]
                };
                c.f[12] = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(50.0)
                };
            },
        );
    }
}
