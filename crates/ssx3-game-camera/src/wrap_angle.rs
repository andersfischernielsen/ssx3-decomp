//! `Math_WrapAnglePi` (0x16bce0), native: wraps an angle in place into `[-pi, pi)`.
//!
//! PS2 float arithmetic in the compiled order. Left out on purpose: cycle charges and the scratch
//! registers (the one caller reads the angle from memory).

use crate::abi::{arg, ret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

const TWO_PI: FpuF32 = FpuF32(0x40c9_0fdb);
/// `1 / (2 pi)`.
const TURNS_PER_RADIAN: FpuF32 = FpuF32(0x3e22_f983);
const HALF: FpuF32 = FpuF32(0x3f00_0000);

/// The largest whole number not above `x`, by truncating and correcting. Positions too large for
/// an integer saturate, as the conversion does.
fn floor(x: FpuF32) -> FpuF32 {
    let whole = FpuF32::from_i32(x.to_i32());
    if x.lt(whole) {
        whole - FpuF32::ONE
    } else {
        whole
    }
}

/// `angle` less the nearest whole number of turns.
fn wrap_pi(angle: FpuF32) -> FpuF32 {
    angle - floor(angle * TURNS_PER_RADIAN + HALF) * TWO_PI
}

/// `void Math_WrapAnglePi(float* angle)` (0x16bce0).
fn a_wrap_angle_pi(c: &mut Cpu) {
    let at = Addr(arg(c, 0));
    let wrapped = wrap_pi(at.read_fpu(c));
    at.write_fpu(c, wrapped);
    ret(c);
}

/// The replacement of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0016_bce0, a_wrap_angle_pi, "Math_WrapAnglePi")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, elf_image};

    const MAGIC: u64 = 0x5e0a_4c03;
    const ANGLE: u32 = DATA + 0x1_1004;
    const RETURNED_TO: u32 = DATA + 0x1_1010;

    fn keep_return(c: &mut Cpu, f: GuestFn) {
        f(c);
        let pc = c.pc;
        c.bus.write32(RETURNED_TO, pc);
    }

    /// Angles at and next to odd multiples of pi, whole turns, both signs, edge bit patterns and
    /// angles whose turn count saturates.
    #[test]
    fn wrap_angle_pi_boundary() {
        fakes::boundary_mapped(
            |c| keep_return(c, ssx3_ee::s02::f_0016bce0__generated),
            |c| keep_return(c, a_wrap_angle_pi),
            800,
            &|c, seed| {
                c.pc = 0x0016_bce0;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                elf_image(c);
                crate::difftest::put_words(c, 0x0049_cc78, &[TURNS_PER_RADIAN.0, TWO_PI.0]);
                let sign = r.next_u32() & 0x8000_0000;
                let angle = match seed % 6 {
                    0 => r.edge_f32(),
                    1 => {
                        let k = (r.next_u32() % 12) as f32 * std::f32::consts::PI;
                        sign | k.to_bits().wrapping_add(r.next_u32() % 5).saturating_sub(2)
                    }
                    2 => r.next_u32(),
                    3 => r.f32(1e6),
                    _ => r.f32(10.0),
                };
                c.bus.write32(ANGLE - 4, r.next_u32());
                c.bus.write32(ANGLE, angle);
                c.bus.write32(ANGLE + 4, r.next_u32());
                c.g[4][0] = (r.next_u32() as u64) << 32 | ANGLE as u64;
            },
            kernel_map,
            &[],
        );
    }
}
