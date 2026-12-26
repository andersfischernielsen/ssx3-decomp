//! Work package E4: rider logic & metrics (`eaaa404^:docs/investigation/phase2-candidates-3.md`,
//! E4; field names from `docs/investigation/structs/rider.md`).
//!
//! The steer slew target (`Rider_SetSlew0Target`), kept for its test, and tests of the installed
//! slews at other tick rates.
//!
//! Every replacement follows the call protocol of [`crate::call`] (the same
//! stack frame, the registers at each call, the unwind check, cycles block
//! by block) and reproduces the incidental values the original leaves in
//! registers (marked "leftover"), so that a later spill or a caller sees the
//! same state. Loops make the same event checks at their back edges with
//! every register as the original has it there ([`crate::events`]).

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Field offsets.

/// `Rider` fields.
mod rider {
    /// `+0x1e0 vel` (units/s).
    pub const VEL: u32 = 0x1e0;
    /// `+0x438 surfaceType` (SurfPropCache index).
    pub const SURFACE_TYPE: u32 = 0x438;
}

/// `lw base+off` (sign-extended, through the CPU load path).
#[inline(always)]
fn lw(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr((base as u32).wrapping_add(off)).lw(c)
}

// ---------------------------------------------------------------------------
// FPU and VU0 helpers.

/// The float constant at `gp - off` (`lwc1 f, -off(gp)`: `.sdata` literals).
#[inline(always)]
fn gp_float(c: &mut Cpu, off: u32) -> FpuF32 {
    Addr((c.g[GP][0] as u32).wrapping_sub(off)).read_fpu(c)
}

/// `lwc1` of a field.
#[inline(always)]
fn lwc1(c: &mut Cpu, base: u64, off: u32) -> FpuF32 {
    Addr((base as u32).wrapping_add(off)).read_fpu(c)
}

/// `swc1` to a field.
#[inline(always)]
fn swc1(c: &mut Cpu, base: u64, off: u32, v: FpuF32) {
    Addr((base as u32).wrapping_add(off)).write_fpu(c, v)
}

/// `c.le.s a, b` with the FCC bit latched.
#[inline(always)]
fn c_le_s(c: &mut Cpu, a: FpuF32, b: FpuF32) -> bool {
    let r = a.le(b);
    abi::set_fcc(c, r);
    r
}

/// VU0 macro-mode helpers (the vector library idioms the rider code
/// inlines). They write the VF lanes, ACC lanes and Q the original leaves.
mod vu {
    use crate::ps2f::{Vec4, VuF32, vu0_scratch};
    use ssx3_ee_rt::Cpu;

    pub const X: u8 = 8;
    pub const XYZW: u8 = 0xf;

    /// `lqc2 vf, addr`: load and leave the register set.
    pub fn lqc2(c: &mut Cpu, reg: usize, addr: u32) -> Vec4 {
        let v = crate::guest::Addr(addr).read_vec4(c);
        vu0_scratch::set_vf(c, reg, XYZW, v);
        v
    }

    /// Lane-wise `vmul`.
    pub fn mul(a: Vec4, b: Vec4) -> Vec4 {
        Vec4 {
            x: a.x * b.x,
            y: a.y * b.y,
            z: a.z * b.z,
            w: a.w * b.w,
        }
    }

    /// The four-lane dot product idiom with the operands in vf3/vf5:
    /// `vadd.x vf6, vf0, vf0w` (1.0), `vmul vf4, a, b`,
    /// `vadda.x ACC, vf4, vf4y`, `vmadda.x ACC, vf6, vf4z`,
    /// `vmadd.x vf4, vf6, vf4w`: a·b over x, y, z **and** w in vf4.x.
    /// Writes vf4, vf6.x and ACC.x; returns the vf4 image.
    pub fn dot4(c: &mut Cpu, a: Vec4, b: Vec4) -> Vec4 {
        let one = VuF32::ZERO + VuF32::ONE;
        vu0_scratch::set_vf(
            c,
            6,
            X,
            Vec4 {
                x: one,
                ..Vec4::default()
            },
        );
        let p = mul(a, b);
        let acc = p.x + p.y;
        let acc = VuF32::madd(acc, one, p.z);
        let sum = VuF32::madd(acc, one, p.w);
        vu0_scratch::set_acc(
            c,
            X,
            Vec4 {
                x: acc,
                ..Vec4::default()
            },
        );
        let vf4 = Vec4 { x: sum, ..p };
        vu0_scratch::set_vf(c, 4, XYZW, vf4);
        vf4
    }

    /// `vsqrt Q, ft; vwaitq`: Q = sqrt(x), available at once in macro mode.
    pub fn q_sqrt(c: &mut Cpu, x: VuF32) -> VuF32 {
        let q = VuF32::sqrt(x);
        vu0_scratch::set_q(c, q);
        q
    }
}

// ---------------------------------------------------------------------------
// Slew targets.

/// `Rider` slews (`+0x1f0`, 12-byte `{cur, maxStep, target}` records).
mod slew {
    /// #0 steer.
    pub const STEER: u32 = 0x1f0;
    pub const CUR: u32 = 0;
    pub const MAX_STEP: u32 = 4;
    pub const TARGET: u32 = 8;
}

/// `Rider_SetSteerTarget(rider, steer /*f12*/)` (0x113e80): slew #0's
/// target is the steer axis, scaled down below the reference speed
/// (`gp-0x7c40`); its step grows with the distance to go (`|Δ| × k`,
/// clamped to `[lo, hi]`) and is smaller on surface types 2, 3 and 0xd.
pub fn rider_set_slew0_target(c: &mut Cpu) {
    let rider = c.g[A0][0];
    let mut steer = FpuF32(c.f[12]);
    c.cycles += 18;
    let ref_speed = gp_float(c, 0x7c40);
    let vel = vu::lqc2(c, 3, (rider as u32).wrapping_add(rider::VEL));
    let speed_sq = vu::dot4(c, vel, vel).x;
    let speed = vu::q_sqrt(c, speed_sq);
    c.g[V0][0] = sx(speed.0);
    c.g[AT][0] = 0x3f80_0000;
    let one = FpuF32::ONE;
    let scale = FpuF32(speed.0).div(ref_speed);
    if abi::c_lt_s(c, scale, one) {
        steer = steer * scale;
    }
    c.cycles += 11;
    let cur = lwc1(c, rider, slew::STEER + slew::CUR);
    let gain = gp_float(c, 0x7c3c);
    let lo = gp_float(c, 0x7c38);
    let hi = gp_float(c, 0x7c34);
    let dist = (steer - cur).abs() * gain;
    let mut step = lo;
    if c_le_s(c, lo, dist) {
        c.cycles += 1;
        step = dist.min(hi);
    }
    c.cycles += 5;
    let surface = lw(c, rider, rider::SURFACE_TYPE);
    c.g[V1][0] = surface;
    let soft_surface = (sx((surface as u32).wrapping_sub(2)) < 2) as u64;
    c.g[V0][0] = soft_surface;
    let mut scaled = step;
    let slow = if soft_surface != 0 {
        true
    } else {
        c.cycles += 3;
        c.g[V0][0] = 0xd;
        surface == 0xd
    };
    if slow {
        c.cycles += 2;
        scaled = scaled * gp_float(c, 0x7c30);
    }
    c.cycles += 5;
    let k = gp_float(c, 0x7c2c);
    swc1(c, rider, slew::STEER + slew::TARGET, steer);
    let max_step = scaled * k;
    swc1(c, rider, slew::STEER + slew::MAX_STEP, max_step);
    // Leftovers.
    c.f[0] = max_step.0;
    c.f[1] = scaled.0;
    c.f[2] = step.0;
    c.f[3] = hi.0;
    c.f[12] = steer.0;
    abi::ret(c);
}

#[cfg(test)]
mod tests {
    //! Differential tests against the generated functions. Callees run for
    //! real (the game's image is loaded) on objects built so that their
    //! virtual calls land in the fakes of `difftest::fakes`, which log the
    //! registers at the call and unwind at a chosen call index. Branches
    //! are chosen by the seed so every path is taken.
    use crate::difftest::fakes::*;
    use crate::difftest::{GAME_GP, Rng, check, elf_image, fresh};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_game_base::difftest::Portable as _;

    /// A rider with random slews, velocity, ground frame and surface type,
    /// and the game's `.sdata` constants.
    fn slew_rider(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        elf_image(c);
        let p = ptr(r);
        c.g[A0][0] = p as u64;
        for off in (0x1f0..0x230).step_by(4) {
            let v = match r.next_u32() % 4 {
                0 => 0,
                1 => r.edge_f32(),
                _ => r.f32(1.5),
            };
            c.bus.write32(p + off, v);
        }
        for i in 0..4 {
            c.bus.write32(
                p + 0x1e0 + 4 * i,
                if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(3000.0)
                },
            );
            c.bus.write32(p + 0x3a0 + 4 * i, r.f32(1.0));
        }
        c.bus.write32(
            p + 0x438,
            [0, 1, 2, 3, 0xd, 0xe, r.next_u32()][(r.next_u32() % 7) as usize],
        );
        p
    }

    fn axis(r: &mut Rng) -> u32 {
        match r.next_u32() % 5 {
            0 => 0,
            1 => r.edge_f32(),
            2 => 0x3f80_0000,
            _ => r.f32(1.2),
        }
    }

    #[test]
    fn set_slew0_target() {
        check(
            ssx3_ee::s00::f_00113e80,
            super::rider_set_slew0_target,
            2000,
            &|c, seed| {
                let mut r = machine(c, seed, 0x17, 0);
                slew_rider(c, &mut r, seed);
                c.f[12] = axis(&mut r);
            },
        );
    }

    /// `Rider_SetCrouchBrakeTargets`'s (0x113f88) slew steps are per tick: the
    /// approach fractions (`dist · a` for the crouch, `clamp(|Δ|, 0.1, 1) · k`
    /// for the brake between its clamps) become `1 - (1-a)^(60/rate)`, and the
    /// fixed steps (the crouch's floor, the brake at either clamp and the two
    /// "clear the other slew" steps) `x · 60/rate`, so both slews move the
    /// same amount per second at any rate. At 60 the loaded entries are used
    /// unchanged.
    #[test]
    fn set_slew3_and4_targets_follows_the_rate() {
        use crate::tick;
        // The game's entries: crouch fraction, its floor (a·0.1), brake
        // fraction, 0.1.
        const A: u32 = 0x3dcc_cdc2; // 0.100001827
        const FLOOR: u32 = 0x3c23_d7cf; // 0.010000183
        const K: u32 = 0x3d2a_a635; // 0.0416624136
        const TENTH: u32 = 0x3dcc_cccd;
        const MINUS_TENTH: u32 = 0xbdcc_cccd;
        // The crouch (`+0x220`) and brake (`+0x214`) `maxStep` the function
        // writes for a crouch request, a brake request, and the two "clear the
        // other slew" cases.
        let steps =
            |hz: u32, crouch: f32, brake: f32, crouch_cur: f32, brake_cur: f32| -> (u32, u32) {
                let mut c = fresh();
                c.g[GP][0] = GAME_GP as u64;
                let p = 0x0080_0000u32;
                c.g[A0][0] = p as u64;
                c.bus.write32(p + 0x1f0, 0); // slew #0 (steer) cur
                c.bus.write32(p + 0x214, brake_cur.to_bits());
                c.bus.write32(p + 0x220, crouch_cur.to_bits());
                for (off, bits) in [
                    (0x7c20u32, K),
                    (0x7c1c, A),
                    (0x7c18, TENTH),
                    (0x7c14, A),
                    (0x7c10, FLOOR),
                    (0x7c0c, TENTH),
                    (0x7c08, MINUS_TENTH),
                    (0x7c04, TENTH),
                    (0x7c00, K),
                ] {
                    c.bus.write32(GAME_GP.wrapping_sub(off), bits);
                }
                c.f[12] = crouch.to_bits();
                c.f[13] = brake.to_bits();
                tick::set_for_test(&mut c, hz);
                // Resolve dispatch so an unregistered body cannot pass.
                let owner = crate::overrides()
                    .into_iter()
                    .find(|&(a, _, _)| a == 0x0011_3f88)
                    .map(|(_, f, _)| f)
                    .unwrap_or(ssx3_ee::s00::f_00113f88);
                owner(&mut c);
                (c.bus.read32(p + 0x224), c.bus.read32(p + 0x218))
            };
        // 60 Hz: the entries as stored.
        assert_eq!(steps(60, 1.0, 0.0, 0.0, 0.0).0, A, "crouch step");
        assert_eq!(steps(60, 0.0, 1.0, 0.0, 0.0).1, K, "brake step");
        assert_eq!(steps(60, 1.0, 0.0, 0.0, 0.5).1, K, "clear brake");
        assert_eq!(steps(60, 0.0, 1.0, 0.5, 0.0).0, A, "clear crouch");
        assert_eq!(steps(60, 0.05, 0.0, 0.0, 0.0).0, FLOOR, "crouch floor");
        for hz in [120u32, 240] {
            let frac = 60.0f32 / hz as f32;
            let a = 1.0f32 - (1.0f32 - f32::from_bits(A)).ppowf(frac);
            let k = 1.0f32 - (1.0f32 - f32::from_bits(K)).ppowf(frac);
            let crouch = f32::from_bits(steps(hz, 1.0, 0.0, 0.0, 0.0).0);
            assert!(
                (crouch - a).abs() < 1e-7,
                "{hz} Hz crouch {crouch}, want {a}"
            );
            let brake = f32::from_bits(steps(hz, 0.0, 1.0, 0.0, 0.0).1);
            assert!((brake - k).abs() < 1e-7, "{hz} Hz brake {brake}, want {k}");
            assert_eq!(
                steps(hz, 1.0, 0.0, 0.0, 0.5).1,
                (f32::from_bits(K) * frac).to_bits(),
                "{hz} Hz clear brake"
            );
            assert_eq!(
                steps(hz, 0.0, 1.0, 0.5, 0.0).0,
                (f32::from_bits(A) * frac).to_bits(),
                "{hz} Hz clear crouch"
            );
            assert_eq!(
                steps(hz, 0.05, 0.0, 0.0, 0.0).0,
                (f32::from_bits(FLOOR) * frac).to_bits(),
                "{hz} Hz crouch floor"
            );
        }
    }

    /// Repeated brake motion through the registered `0x113f88` owner and the
    /// real slew update, compared with the 60 Hz run at every stock
    /// (1/60 s) endpoint. Inside one clamp region the converted steps
    /// compose to the stock step per interval (tolerance 2e-5, float
    /// rounding only). A trajectory that crosses a clamp boundary inside a
    /// stock interval cannot compose exactly — stock chooses its region
    /// once per interval, the finer ticks re-choose per tick — so those
    /// cases use 3e-4, above the largest modelled crossing residual
    /// (2.3e-4 near the upper clamp at 120/240 Hz).
    #[test]
    fn brake_slew_clamp_regions_follow_the_rate() {
        use crate::tick;
        const A: u32 = 0x3dcc_cdc2; // 0.100001827
        const FLOOR: u32 = 0x3c23_d7cf; // 0.010000183
        const K: u32 = 0x3d2a_a635; // 0.0416624136
        const TENTH: u32 = 0x3dcc_cccd;
        const MINUS_TENTH: u32 = 0xbdcc_cccd;
        // Resolve dispatch so an unregistered body cannot pass.
        let owner = crate::overrides()
            .into_iter()
            .find(|&(a, _, _)| a == 0x0011_3f88)
            .map(|(_, f, _)| f)
            .unwrap_or(ssx3_ee::s00::f_00113f88);
        // Brake value (+0x214) after each stock interval, starting from
        // `cur0` with a constant brake request (crouch request 0).
        let run = |hz: u32, cur0: f32, req: f32, intervals: usize| -> Vec<f32> {
            let mut c = fresh();
            let p = 0x0080_0000u32;
            c.bus.write32(p + 0x214, cur0.to_bits());
            c.bus.write32(p + 0x220, 0);
            for (off, bits) in [
                (0x7c20u32, K),
                (0x7c1c, A),
                (0x7c18, TENTH),
                (0x7c14, A),
                (0x7c10, FLOOR),
                (0x7c0c, TENTH),
                (0x7c08, MINUS_TENTH),
                (0x7c04, TENTH),
                (0x7c00, K),
            ] {
                c.bus.write32(GAME_GP.wrapping_sub(off), bits);
            }
            tick::set_for_test(&mut c, hz);
            let mut out = Vec::new();
            for _ in 0..intervals {
                for _ in 0..hz / 60 {
                    c.g[GP][0] = GAME_GP as u64;
                    c.g[A0][0] = p as u64;
                    c.f[12] = 0;
                    c.f[13] = req.to_bits();
                    owner(&mut c);
                    crate::game::ai::rider::slew(&mut c, p + 0x214);
                    c.bus.write32(p + 0x214, c.f[1]);
                }
                out.push(f32::from_bits(c.bus.read32(p + 0x214)));
            }
            out
        };
        // (case, start, request, stock intervals, tolerance)
        let cases: [(&str, f32, f32, usize, f32); 8] = [
            ("below the lower clamp", 0.05, 0.0, 6, 2e-5),
            ("below the lower clamp, snapping", 0.003, 0.0, 2, 2e-5),
            ("between the clamps", 0.0, 0.9, 10, 2e-5),
            ("above the upper clamp", 1.5, 0.0, 6, 2e-5),
            ("crossing the lower clamp", 0.11, 0.0, 10, 3e-4),
            ("just above the lower clamp", 0.1005, 0.0, 10, 3e-4),
            ("crossing the upper clamp", 1.05, 0.0, 10, 3e-4),
            ("just above the upper clamp", 1.005, 0.0, 10, 3e-4),
        ];
        for (name, cur0, req, intervals, tol) in cases {
            let stock = run(60, cur0, req, intervals);
            for hz in [120u32, 240] {
                let got = run(hz, cur0, req, intervals);
                for (i, (g, w)) in got.iter().zip(&stock).enumerate() {
                    assert!(
                        (g - w).abs() < tol,
                        "{hz} Hz {name} interval {i}: {g} vs stock {w} (tol {tol})"
                    );
                }
            }
        }
    }
}
