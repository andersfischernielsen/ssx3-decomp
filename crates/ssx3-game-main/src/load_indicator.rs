//! `LoadIndicator_Advance` (0x231f80), native: one frame of the loading animation.
//!
//! PS2 float arithmetic in the compiled order. The step is read from its literal in guest memory,
//! which the tick rate rewrites, so the animation keeps its speed at every rate. Left out on
//! purpose: cycle charges, the scratch registers (no caller reads them) and the store of the sum
//! before it is wrapped, which the second store replaces with nothing in between.

use crate::abi::{arg, ret};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// The share of the animation one frame advances: 1/60 at the game's own rate.
const STEP: Addr = Addr(0x0049_df48);

/// `x` less the largest whole number not above it.
fn fraction(x: FpuF32) -> FpuF32 {
    let whole = FpuF32::from_i32(x.to_i32());
    let floor = if x.lt(whole) {
        whole - FpuF32::ONE
    } else {
        whole
    };
    x - floor
}

/// `void LoadIndicator_Advance(float* phase)` (0x231f80): the phase runs over `[0, 1)`.
fn a_advance(c: &mut Cpu) {
    let phase = Addr(arg(c, 0));
    let next = fraction(phase.read_fpu(c) + STEP.read_fpu(c));
    phase.write_fpu(c, next);
    ret(c);
}

/// The replacement of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0023_1f80, a_advance, "LoadIndicator_Advance")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, kernel_map};

    const MAGIC: u64 = 0x5e0a_4c06;
    const PHASE: u32 = DATA + 0x1_1004;
    const RETURNED_TO: u32 = DATA + 0x1_1010;

    fn keep_return(c: &mut Cpu, f: GuestFn) {
        f(c);
        let pc = c.pc;
        c.bus.write32(RETURNED_TO, pc);
    }

    /// Phases inside the range, at its end, negative, and edge bit patterns, with the step of
    /// 60, 120 and 240 frames a second and negative steps.
    #[test]
    fn advance_boundary() {
        fakes::boundary_mapped(
            |c| keep_return(c, ssx3_ee::s06::f_00231f80__generated),
            |c| keep_return(c, a_advance),
            600,
            &|c, seed| {
                c.pc = 0x0023_1f80;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                let step = match seed % 5 {
                    0 => 0x3c88_8889,
                    1 => 0x3c08_8889,
                    2 => 0x3b88_8889,
                    3 => r.f32(3.0),
                    _ => r.edge_f32(),
                };
                STEP.write_u32(c, step);
                let phase = match r.next_u32() % 4 {
                    0 => r.edge_f32(),
                    1 => 0x3f7f_ffff - r.next_u32() % 0x4_0000,
                    _ => r.f32(2.0),
                };
                c.bus.write32(PHASE - 4, r.next_u32());
                c.bus.write32(PHASE, phase);
                c.bus.write32(PHASE + 4, r.next_u32());
                c.g[4][0] = (r.next_u32() as u64) << 32 | PHASE as u64;
            },
            kernel_map,
            &[],
        );
    }
}
