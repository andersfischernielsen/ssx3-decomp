//! ChaseCameraAlgorithm::PostUpdate still reads a tuning record on the stack.
//! Some slot 7 getters set only the flag at +0x10, yet the delay slot at
//! 0x166264 loads the first word even when the flag is clear.
//! The other chase steps and the view loops are in the camera and main crates.

use crate::call::{call_ptr, guest, Callee, Frame, VSlot};
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x0016_6228, post_update, "ChaseCameraAlgorithm_PostUpdate")];

/// `lw` through the CPU path (sign-extended).
#[inline]
fn lw(c: &mut Cpu, a: Addr) -> u64 {
    a.lw(c)
}

mod callee {
    use super::{ee, Callee};

    pub const COMPUTE_ANGLES: Callee = Callee {
        addr: 0x0016_6640,
        f: ee::s02::ChaseCameraAlgorithm_ComputeAngles,
    };
    /// `FUN_001662a0(algo, f12..f15)`: applies the four tuning floats.
    pub const APPLY_TUNING: Callee = Callee {
        addr: 0x0016_62a0,
        f: ee::s02::f_001662a0,
    };
    pub const FUN_00166530: Callee = Callee {
        addr: 0x0016_6530,
        f: ee::s02::f_00166530,
    };
    pub const BUILD_OUTPUT_VIEW: Callee = Callee {
        addr: 0x0016_6f90,
        f: ee::s02::ChaseCameraAlgorithm_BuildOutputView,
    };
}

/// `ChaseCameraAlgorithm_PostUpdate(algo)` (0x166228, vtable slot 8): get
/// the leaf class's tuning record (slot 7: four floats and a flag, in the
/// frame), compute the view angles, apply the tuning when its flag is set
/// (`FUN_001662a0(algo, f12..f15)`), then `FUN_00166530(algo)` and
/// `ChaseCameraAlgorithm_BuildOutputView(algo)`.
pub fn post_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        let sp = Addr(frame.at(c, 0));
        c.g[A1][0] = sx(sp.0);
        frame.save_ra(c, 0x20);
        let algo = c.g[A0][0];
        c.g[S0][0] = algo;
        let vt = lw(c, Addr(algo as u32).off(0x10));
        c.g[V0][0] = vt;
        let get_tuning = VSlot::read(c, vt, 0x38);
        c.g[V1][0] = get_tuning.func;
        c.g[A0][0] = get_tuning.this(algo);
        call_ptr(c, get_tuning.func as u32, 0x0016_6250)?;

        c.g[A0][0] = algo;
        c.g[A1][0] = 0;
        callee::COMPUTE_ANGLES.call(c, 0x0016_625c)?;
        let apply = lw(c, sp.off(0x10));
        c.g[V0][0] = apply;
        c.f[12] = sp.read_u32(c);
        if apply != 0 {
            c.cycles += 5;
            c.g[A0][0] = algo;
            c.f[13] = sp.off(4).read_u32(c);
            c.f[14] = sp.off(8).read_u32(c);
            c.f[15] = sp.off(0xc).read_u32(c);
            callee::APPLY_TUNING.call(c, 0x0016_627c)?;
        }
        c.cycles += 8;
        c.g[A0][0] = algo;
        callee::FUN_00166530.call(c, 0x0016_6284)?;
        c.g[A0][0] = algo;
        callee::BUILD_OUTPUT_VIEW.call(c, 0x0016_628c)?;
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use crate::difftest::fakes::{covered, machine, vtable, LOG_UNWIND_AT};
    use crate::difftest::{fill, put_vec, Rng, GAME_GP};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::Cpu;

    const SEEDS: u32 = 400;

    /// A random object pointer in the lower half of the test data area
    /// (`fakes::ptr` objects can reach into the fakes' log at 0x900000).
    fn ptr(r: &mut Rng) -> u32 {
        crate::difftest::DATA + (r.next_u32() & 0x7_fff0)
    }

    /// A float in [-range, range) or an edge case.
    fn f(r: &mut Rng, range: f32) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            r.f32(range)
        }
    }

    fn vec(r: &mut Rng, range: f32) -> [u32; 4] {
        [f(r, range), f(r, range), f(r, range), f(r, range)]
    }

    fn compute_angles_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0xd31b, 0);
        let algo = ptr(&mut r);
        c.g[A0][0] = algo as u64;
        fill(c, &mut r, algo, 0x18);
        put_vec(c, algo + 0x20, vec(&mut r, 500.0));
        let eye = match seed % 6 {
            // Vertical: the flattened direction is zero.
            0 => {
                let l = c.bus.read32(algo + 0x20);
                let l1 = c.bus.read32(algo + 0x24);
                let l3 = c.bus.read32(algo + 0x2c);
                [l, l1, r.f32(100.0), l3]
            }
            _ => vec(&mut r, 500.0),
        };
        put_vec(c, algo + 0x40, eye);
        let axes = if seed % 4 == 0 {
            [vec(&mut r, 1.0), vec(&mut r, 1.0)]
        } else {
            [[0x3f80_0000, 0, 0, 0], [0, 0x3f80_0000, 0, 0]]
        };
        put_vec(c, 0x4ff140, axes[0]);
        put_vec(c, 0x4ff150, if seed % 7 == 0 { [0; 4] } else { axes[1] });
        let eps = if seed % 5 == 0 { 1e9f32 } else { 1e-6 };
        c.bus.write32(GAME_GP - 0x68b4, eps.to_bits());
        c.bus.write32(GAME_GP - 0x68ac, eps.to_bits());
        for off in [0x68b0, 0x68a8, 0x68a4] {
            c.bus.write32(GAME_GP - off, r.f32(7.0));
        }
    }

    fn post_update_setup(c: &mut Cpu, seed: u32) {
        compute_angles_setup(c, seed);
        let mut r = machine_keep(c, seed, 0xd31c, 1);
        let algo = c.g[A0][0] as u32;
        fill(c, &mut r, algo + 0x50, 0xe0);
        let vt = vtable(c, &mut r, &[0x38]);
        c.bus.write32(algo + 0x10, vt);
        // The tuning record the fake leaves in the frame (flag at +0x10).
        let sp = crate::difftest::SP - 0x40;
        fill(c, &mut r, sp, 4);
        c.bus.write32(sp + 0x10, (seed % 2) as u32);
    }

    /// `machine`'s unwind index and RNG without re-scrambling.
    fn machine_keep(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ salt);
        let unwind = if calls > 0 && r.next_u32() % 3 == 0 {
            r.next_u32() % calls
        } else {
            u32::MAX
        };
        c.bus.write32(LOG_UNWIND_AT, unwind);
        r
    }

    #[test]
    fn post_update() {
        let g = ssx3_ee::s02::f_00166228__generated;
        covered(g, super::post_update, SEEDS, &post_update_setup);
    }
}
