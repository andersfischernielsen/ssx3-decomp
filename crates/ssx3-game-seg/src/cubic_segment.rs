//! `cCSICubicSpline_EvalSegment` (0x31d5a8), native: one cubic of a camera spline.
//!
//! PS2 float arithmetic in the compiled order. Left out on purpose: cycle charges and the scratch
//! registers (the one caller reads `f0`).

use crate::abi::{arg, farg, ret, set_fret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// A spline segment: the coefficients of `a t^3 + b t^2 + c t + d` and the knot `t` counts from.
#[derive(Clone, Copy)]
struct CubicSegment {
    a: FpuF32,
    b: FpuF32,
    c: FpuF32,
    d: FpuF32,
    start: FpuF32,
}

impl CubicSegment {
    fn read(c: &mut Cpu, at: Addr) -> CubicSegment {
        let mut word = |i: u32| at.off(4 * i).read_fpu(c);
        CubicSegment {
            a: word(0),
            b: word(1),
            c: word(2),
            d: word(3),
            start: word(4),
        }
    }

    /// The segment's value at `x`.
    fn eval(&self, x: FpuF32) -> FpuF32 {
        let t = x - self.start;
        let square = t * t;
        t * self.a * square + (self.c * t + self.d + self.b * square)
    }
}

/// `float cCSICubicSpline_EvalSegment(float x, const Segment* segment)` (0x31d5a8).
fn a_eval_segment(c: &mut Cpu) {
    let at = Addr(arg(c, 0));
    let v = CubicSegment::read(c, at).eval(farg(c, 0));
    set_fret(c, v);
    ret(c);
}

/// The replacement of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0031_d5a8, a_eval_segment, "cCSICubicSpline_EvalSegment")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, kernel_map};

    const MAGIC: u64 = 0x5e0a_4c04;
    const SEGMENT: u32 = DATA + 0x1_1004;
    const RESULT: u32 = DATA + 0x1_1100;

    fn keep_result(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (result, pc) = (c.f[0], c.pc);
        c.bus.write32(RESULT, result);
        c.bus.write32(RESULT + 4, pc);
    }

    #[test]
    fn eval_segment_boundary() {
        fakes::boundary_mapped(
            |c| keep_result(c, ssx3_ee::s10::f_0031d5a8__generated),
            |c| keep_result(c, a_eval_segment),
            500,
            &|c, seed| {
                c.pc = 0x0031_d5a8;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                for i in 0..5 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(50.0)
                    };
                    c.bus.write32(SEGMENT + 4 * i, v);
                }
                c.f[12] = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(50.0)
                };
                c.g[4][0] = (r.next_u32() as u64) << 32 | SEGMENT as u64;
            },
            kernel_map,
            &[],
        );
    }
}
