//! `src/misc.cpp`: the one hand-written replacement left of that unit, the EATimer addresses, and
//! fixtures of the camera and rider code.

#[cfg(test)]
use crate::abi;
#[cfg(test)]
use crate::abi::r32;

#[cfg(test)]
use crate::guest::Addr;
#[cfg(test)]
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::vu0::Src;
#[cfg(test)]
use ssx3_ee_rt::vu0::W;
#[cfg(test)]
use ssx3_ee_rt::vu0::Y;
#[cfg(test)]
use ssx3_ee_rt::vu0::Z;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x003a_39dc, store_f1_tail_003a39e0, "f_003A39DC")];

/// EE timer 1 registers.
pub(crate) const T1_COUNT: u32 = 0x1000_0800;

pub(crate) const T1_MODE: u32 = 0x1000_0810;

pub(crate) const T1_COMP: u32 = 0x1000_0820;

/// T1_MODE: clear the compare interrupt flag (write 1).
pub(crate) const T1_MODE_EQUF: u64 = 0x400;

/// EATimer state: the 8 tick callbacks, tick counters, period (halfword)
/// and the "in callback" flag.
pub(crate) const EATIMER_CALLBACKS: u32 = 0x0045_0da8;

pub(crate) const EATIMER_TICKS: u32 = 0x0045_0dcc;

pub(crate) const EATIMER_TICKS2: u32 = 0x0045_0dd0;

pub(crate) const EATIMER_PERIOD: u32 = 0x0045_0de0;

pub(crate) const EATIMER_IN_CALLBACK: u32 = 0x0045_0de4;

#[cfg(test)]
pub(crate) mod impact {
    /// Last impact normal and the accumulated impact strength.
    pub const IMPULSE: u32 = 0x3e0;

    pub const IMPACT_ACCUM: u32 = 0x3f0;

    pub const INFO_NORMAL: u32 = 0x20;
}

#[cfg(test)]
pub(crate) mod bow_rider {
    /// `+0x1e0 mVelocity`.
    pub const VEL: u32 = 0x1e0;

    /// `+0x3f4 mImpactAccum2`: slow wall hits accumulate here.
    pub const IMPACT_ACCUM: u32 = 0x3f4;

    /// `+0x784 mRiderAnim`, `+0x788 mAirPredictor`, `+0x790 mMetrix`.
    pub const ANIM: u32 = 0x784;
}

#[cfg(test)]
pub(crate) mod bow_hit {
    pub const NORMAL_Z: u32 = 0x18;
}

#[cfg(test)]
pub(crate) mod bow_lit {
    /// 833.3: below this speed a hit adds to the impact accumulator.
    pub const SLOW_SPEED: u32 = 0x7f24;

    /// 0.2: the floor of the normal's z in the accumulator.
    pub const MIN_NORMAL_Z: u32 = 0x7f20;
}

/// `reg + off` (32-bit address).
#[inline(always)]
#[cfg(test)]
pub(crate) fn impact_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// The compiler's inline VU0 dot product: vf4.x = vf3 . vf(other) (x, y, z
/// and w; vf6.x = 1).
#[cfg(test)]
pub(crate) fn impact_dot(c: &mut Cpu, other: u8) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(other));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `impactAccum (+0x3f0) += 1 - max(info.normal . impulse, 0)` (21 cycles;
/// s1 = rider, s3 = info; leaves v1 = -1).
///
/// Tick rate: the wall-contact path calls `Rider_HandleImpact` on every tick
/// the rider pushes into a wall, and `Rider_UpdateImpacts` decays this
/// accumulator per tick (`tick::PER_TICK`, 0.956 converted as a decay) and
/// resets the rider to the path above 4.5: the reset is the "stuck against a
/// wall" detector. The gain is therefore a per-tick amount and is scaled by
/// `60 / rate` off 60 Hz (same time to the reset at every rate); at 60 the
/// original's `add.s` is kept bit for bit.
#[cfg(test)]
pub(crate) fn impact_accumulate(c: &mut Cpu) {
    use impact::*;
    c.cycles += 21;
    c.mtc1(0, 3);
    c.lqc2(3, impact_at(c, S3, INFO_NORMAL));
    c.lqc2(5, impact_at(c, S1, IMPULSE));
    impact_dot(c, 5);
    c.qmfc2(V0, 4);
    c.mtc1(V0, 1);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 2);
    c.g[V1][0] = u64::MAX;
    c.max_s(1, 1, 3);
    c.lwc1(0, impact_at(c, S1, IMPACT_ACCUM));
    c.sub_s(2, 2, 1);
    if crate::tick::rate(c) != 60 {
        crate::game::ai::rider::per_tick_60(c, 2);
    }
    c.add_s(0, 0, 2);
    c.swc1(0, impact_at(c, S1, IMPACT_ACCUM));
}

#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_f(c: &Cpu, n: usize) -> FpuF32 {
    FpuF32(c.f[n])
}

#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_set_f(c: &mut Cpu, n: usize, v: FpuF32) {
    abi::set_fpr(c, n, v)
}

/// A gp-relative `.lit4` constant.
#[inline(always)]
#[cfg(test)]
pub(crate) fn bow_lit(c: &mut Cpu, neg_off: u32) -> FpuF32 {
    let gp = r32(c, GP);
    Addr(gp.wrapping_sub(neg_off)).read_fpu(c)
}

/// The original's dot macro: `vf4.x = vf[a] . vf[b]` over all four lanes
/// (`vf6.x = 1`, `ACC = x + y`, `+ z`, `+ w`).
#[cfg(test)]
pub(crate) fn bow_dot4(c: &mut Cpu, a: u8, b: u8) {
    let v = c.vu0();
    v.add(0b1000, 6, 0, Src::Bc(0, W));
    v.mul(0b1111, 4, a, Src::Vec(b));
    v.adda(0b1000, 4, Src::Bc(4, Y));
    v.madda(0b1000, 6, Src::Bc(4, Z));
    v.madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// The length of `vf3` into `v{reg}` (`sqrt` of the dot, read back as Q).
#[cfg(test)]
pub(crate) fn bow_length3(c: &mut Cpu, reg: usize) {
    bow_dot4(c, 3, 3);
    let v = c.vu0();
    v.sqrt(4, 0);
    v.waitq();
    c.cfc2(reg, 22);
}

/// Slow hits (main state 1, or 2 with the handler in mode 1) add
/// `(2.5 - facing) * max(n.z, 0.2)` to the impact accumulator when the
/// rider is slower than 833. Leaves a0 = the animation.
///
/// Tick rate: like [`impact_accumulate`], the gain is per wall-contact tick
/// (`Rider_UpdateImpacts` decays +0x3f4 per tick, 0.978 in
/// `tick::PER_TICK`, and resets the rider above 5), so off 60 Hz it is scaled
/// by `60 / rate`; at 60 it is the original sum.
#[cfg(test)]
pub(crate) fn bow_accumulate_impact(c: &mut Cpu) {
    c.cycles += 15;
    let limit = bow_lit(c, bow_lit::SLOW_SPEED);
    bow_set_f(c, 0, limit);
    let rider = r32(c, S2);
    c.lqc2(3, rider.wrapping_add(bow_rider::VEL));
    bow_length3(c, V0);
    c.mtc1(V0, 1);
    let speed = bow_f(c, 1);
    let slow = abi::c_lt_s(c, speed, limit);
    let accum = rider.wrapping_add(bow_rider::IMPACT_ACCUM);
    c.g[V0][0] = sx(accum);
    if slow {
        c.cycles += 8;
        let hit = r32(c, S1);
        let nz = Addr(hit.wrapping_add(bow_hit::NORMAL_Z)).read_fpu(c);
        bow_set_f(c, 2, nz);
        let floor = bow_lit(c, bow_lit::MIN_NORMAL_Z);
        bow_set_f(c, 3, floor);
        c.g[AT][0] = 0x4020_0000;
        let steep = floor.le(nz);
        abi::set_fcc(c, steep);
        let old = Addr(accum).read_fpu(c);
        bow_set_f(c, 1, old);
        let weight = FpuF32(0x4020_0000) - bow_f(c, 22);
        let add = if steep {
            c.cycles += 2;
            weight * nz
        } else {
            c.cycles += 1;
            weight * floor
        };
        c.cycles += 2;
        let add = if crate::tick::rate(c) != 60 {
            crate::game::ai::rider::rate_step_60(c, add)
        } else {
            add
        };
        let sum = old + add;
        bow_set_f(c, 0, sum);
        Addr(accum).write_fpu(c, sum);
    }
    c.cycles += 1;
    c.g[A0][0] = Addr(rider.wrapping_add(bow_rider::ANIM)).lw(c);
}

/// The 4-byte stub at 0x3a39dc: stores `f1` at `t0 + 0x64`, then falls into
/// the code at 0x3a39e0 (a tail jump).
pub fn store_f1_tail_003a39e0(c: &mut Cpu) {
    c.cycles += 1;
    c.swc1(1, (c.g[T0][0] as u32).wrapping_add(0x64));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::difftest::check;

    use crate::difftest::DATA;
    use crate::difftest::Rng;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;

    use super::*;

    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::difftest::{elf_image, put_vec};

    /// The chase-camera state, its swing info, the camera target ("rig",
    /// first word its vtable), the vtable and the rider the target points at.
    /// All above the fake results (`DATA..DATA+0x40000`), the heap arena
    /// (`DATA+0x40000..+0x80000`) and the fake log / world (`DATA+0x10_0000`).
    pub(crate) const AS_ME: u32 = DATA + 0x20_0000;

    pub(crate) const AS_INFO: u32 = DATA + 0x20_1000;

    pub(crate) const AS_RIG: u32 = DATA + 0x20_2000;

    pub(crate) const AS_VT: u32 = DATA + 0x20_2800;

    pub(crate) const AS_RIDER: u32 = DATA + 0x20_3000;

    /// Fields of the state (`ChaseCameraAlgorithm`).
    pub(crate) const AS_EYE_TARGET: u32 = 0x20;

    pub(crate) const AS_EYE: u32 = 0x40;

    pub(crate) const AS_TARGET: u32 = 0x30;

    pub(crate) const AS_SWING_CLOCK: u32 = 0x22c;

    pub(crate) const AS_DURATION: u32 = 0x230;

    pub(crate) const AS_TIME: u32 = 0x234;

    pub(crate) const AS_BLEND_OUT: u32 = 0x23c;

    pub(crate) const AS_BLEND_A: u32 = 0x240;

    pub(crate) const AS_BLEND_B: u32 = 0x244;

    pub(crate) const AS_AIRBORNE: u32 = 0x2d0;

    pub(crate) const AS_SWINGING: u32 = 0x2d8;

    pub(crate) const AS_SPLINE: u32 = 0x334;

    /// A real leaf that returns 0 (`v0 = 0; jr ra`), for the "no swing" answer
    /// of vtable slot 0x98 (the fakes never return 0).
    pub(crate) const RETURN_ZERO: u32 = 0x0014_06c0;

    /// `cCSICubicSpline_InitWithStartSlope` / `cCSICubicSpline_AddPoint`.
    pub(crate) const SPLINE_INIT: u32 = 0x0031_d738;

    pub(crate) const SPLINE_ADD: u32 = 0x0031_d7e0;

    /// Call a real guest function from the setup with `f12`/`f13` set.
    pub(crate) fn setup_call(
        c: &mut Cpu,
        addr: u32,
        f: GuestFn,
        a0: u32,
        a1: u64,
        f12: f32,
        f13: f32,
    ) {
        c.f[12] = f12.to_bits();
        c.f[13] = f13.to_bits();
        crate::game::camera::camera::tests::run(c, addr, f, &[sx(a0), a1]);
    }

    /// One air-swing frame: airborne or not, swing running or about to start
    /// (rig says yes / no), the spline initialised in the call itself or
    /// built beforehand (a live 9-point spline on the test heap), blend-out
    /// and the final minimum-distance clamp; every rig query is a logging fake
    /// (some unwind), `CheckDistanceReset` and the spline/maths are real.
    #[test]
    fn chase_camera_algorithm_apply_air_swing_matches() {
        covered(
            ee::s01::f_00164878__generated,
            crate::game::camera::camera::chase_camera_apply_air_swing,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = crate::game::camera::camera::tests::alloc_base(c, seed, 0x0016_4878);
                // Fake calls: 0x98 (n=0), 0x60 (1, 2), 0x80 (3), reset slot 8.
                let unwind = if seed % 3 == 0 {
                    r.next_u32() % 5
                } else {
                    u32::MAX
                };
                c.bus.write32(LOG_UNWIND_AT, unwind);
                for i in 0..0x360 / 4 {
                    c.bus.write32(AS_ME + 4 * i, 0);
                }
                // The rig: vtable, rider pointer (CheckDistanceReset's reset).
                c.bus.write32(AS_RIG, AS_VT);
                c.bus.write32(AS_RIG + 4, AS_RIDER);
                for (i, slot) in [0x08u32, 0x60, 0x80, 0x98].into_iter().enumerate() {
                    let delta = (r.next_u32() % 0x40) & !3;
                    c.bus.write16(AS_VT + slot, delta as u16);
                    c.bus.write32(AS_VT + slot + 4, FAKE + 0x10 * i as u32);
                }
                if seed % 5 == 0 {
                    c.bus.write32(AS_VT + 0x98 + 4, RETURN_ZERO);
                }
                put_vec(c, AS_RIDER + 0x1b0, [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]);
                c.bus.write32(AS_ME + AS_TARGET, AS_RIG);
                // World up (D_004FF160) and random vectors where the fake
                // results point (below the pool allocator's tables at
                // DATA+0x20000; above them the fakes read allocator words).
                put_vec(c, 0x004f_f160, [0, 0, 1.0f32.to_bits(), 0]);
                for i in 0..0x2_0000 / 4 {
                    let v = if i % 4 == 3 { 0 } else { r.f32(1.0) };
                    c.bus.write32(DATA + 4 * i, v);
                }
                let big = if seed % 7 == 0 { 30.0 } else { 600.0 };
                put_vec(
                    c,
                    AS_ME + AS_EYE_TARGET,
                    [r.f32(big), r.f32(big), r.f32(big), 0],
                );
                put_vec(c, AS_ME + AS_EYE, [r.f32(big), r.f32(big), r.f32(big), 0]);
                for off in [0x110u32, 0x120, 0x130, 0x140, 0x150, 0x160, 0x170, 0x180] {
                    put_vec(
                        c,
                        AS_ME + off,
                        [r.f32(300.0), r.f32(300.0), r.f32(300.0), 0],
                    );
                }
                put_vec(
                    c,
                    AS_INFO + 0x10,
                    [r.f32(600.0), r.f32(600.0), r.f32(600.0), 0],
                );
                put_vec(c, AS_INFO + 0x20, [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]);
                let airborne = seed % 4 != 0;
                let swinging = seed % 3 == 1;
                c.bus.write32(AS_ME + AS_AIRBORNE, airborne as u32);
                c.bus.write32(AS_ME + AS_SWINGING, swinging as u32);
                c.bus.write32(AS_ME + AS_SWING_CLOCK, r.f32(1.0));
                c.bus.write32(
                    AS_ME + AS_DURATION,
                    (2.3 + (r.next_u32() % 100) as f32 / 50.0).to_bits(),
                );
                let time = (r.next_u32() % 400) as f32 / 100.0;
                c.bus.write32(AS_ME + AS_TIME, time.to_bits());
                c.bus.write32(AS_ME + 0x238, r.f32(1.5));
                let blend = |r: &mut Rng, zero: bool| {
                    if zero {
                        0
                    } else {
                        ((r.next_u32() % 100) as f32 / 100.0).to_bits()
                    }
                };
                let z = seed % 6 == 2;
                let v = blend(&mut r, z);
                c.bus.write32(AS_ME + AS_BLEND_OUT, v);
                let v = blend(&mut r, seed % 5 == 3);
                c.bus.write32(AS_ME + AS_BLEND_A, v);
                let v = blend(&mut r, seed % 7 == 4);
                c.bus.write32(AS_ME + AS_BLEND_B, v);
                if swinging {
                    // A live spline, as the start of the swing leaves it.
                    let spl = AS_ME + AS_SPLINE;
                    setup_call(c, SPLINE_INIT, ee::s10::f_0031d738, spl, 9, 0.0, 0.0);
                    let mut y = 0.0f32;
                    for i in 0..9 {
                        y += (r.next_u32() % 100) as f32 / 800.0;
                        setup_call(
                            c,
                            SPLINE_ADD,
                            ee::s10::f_0031d7e0,
                            spl,
                            0,
                            i as f32 / 8.0,
                            y,
                        );
                    }
                }
                // Arguments: (this, info, blend-out time).
                c.g[A0][0] = sx(AS_ME);
                c.g[A1][0] = sx(AS_INFO);
                c.f[12] = ((r.next_u32() % 100) as f32 / 100.0 + 0.1).to_bits();
                c.g[RA][0] = crate::difftest::RA as u64;
                c.pc = 0x0016_4878;
            },
        );
    }

    /// Tick rate: the impact accumulator's gain is per contact tick. From the
    /// same rider and hit, two ticks at 120 Hz add what one tick adds at 60
    /// (and at 60 the gain is the original `1 - max(n . impulse, 0)`).
    #[test]
    fn rider_handle_impact_accumulator_follows_the_rate() {
        use crate::difftest::{DATA, put_vec};
        use impact::*;
        let run = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let rider = DATA + 0x20_0000;
            let info = rider + 0x1000;
            let f = |x: f32| x.to_bits();
            put_vec(&mut c, info + INFO_NORMAL, [f(0.6), f(0.0), f(0.8), 0]);
            put_vec(&mut c, rider + IMPULSE, [f(0.0), f(0.6), f(0.8), 0]);
            c.bus.write32(rider + IMPACT_ACCUM, f(1.25));
            c.g[S1][0] = sx(rider);
            c.g[S3][0] = sx(info);
            for _ in 0..ticks {
                impact_accumulate(&mut c);
            }
            f32::from_bits(c.bus.read32(rider + IMPACT_ACCUM))
        };
        let at_60 = run(60, 1);
        assert!((at_60 - (1.25 + 1.0 - 0.64)).abs() < 1e-5, "{at_60}");
        let at_120 = run(120, 2);
        assert!(
            (at_120 - at_60).abs() < 1e-5,
            "120 Hz {at_120} vs 60 Hz {at_60}"
        );
        let at_240 = run(240, 4);
        assert!(
            (at_240 - at_60).abs() < 1e-5,
            "240 Hz {at_240} vs 60 Hz {at_60}"
        );
    }

    /// Tick rate: Rider_BounceOffWall's slow-hit gain to the bounce
    /// accumulator (+0x3f4) is per contact tick: 2 calls at 120 Hz and 4 at
    /// 240 add what one adds at 60 (`(2.5 - facing) * max(n.z, 0.2)`).
    #[test]
    fn rider_bounce_off_wall_accumulator_follows_the_rate() {
        use crate::difftest::{DATA, GAME_GP, put_vec};
        let run = |hz: u32, ticks: u32| -> f32 {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let f = |x: f32| x.to_bits();
            c.g[GP][0] = sx(GAME_GP);
            c.bus
                .write32(GAME_GP.wrapping_sub(bow_lit::SLOW_SPEED), f(833.337_6));
            c.bus
                .write32(GAME_GP.wrapping_sub(bow_lit::MIN_NORMAL_Z), f(0.2));
            let rider = DATA + 0x20_0000;
            let hit = rider + 0x1000;
            put_vec(
                &mut c,
                rider + bow_rider::VEL,
                [f(100.0), f(0.0), f(0.0), 0],
            );
            c.bus.write32(rider + bow_rider::IMPACT_ACCUM, f(1.5));
            c.bus.write32(hit + bow_hit::NORMAL_Z, f(0.75));
            c.g[S2][0] = sx(rider);
            c.g[S1][0] = sx(hit);
            bow_set_f(&mut c, 22, FpuF32::from_f32(0.5));
            for _ in 0..ticks {
                bow_accumulate_impact(&mut c);
            }
            f32::from_bits(c.bus.read32(rider + bow_rider::IMPACT_ACCUM))
        };
        let at_60 = run(60, 1);
        assert!((at_60 - (1.5 + 2.0 * 0.75)).abs() < 1e-5, "{at_60}");
        let at_120 = run(120, 2);
        assert!(
            (at_120 - at_60).abs() < 1e-5,
            "120 Hz {at_120} vs 60 Hz {at_60}"
        );
        let at_240 = run(240, 4);
        assert!(
            (at_240 - at_60).abs() < 1e-5,
            "240 Hz {at_240} vs 60 Hz {at_60}"
        );
    }

    /// The 4-byte stub: the store of `f1` and the dispatcher's tail (the
    /// index test fails at once, so it returns to `ra`).
    #[test]
    fn store_f1_tail_003a39e0_matches() {
        check(
            ee::s13::f_003a39dc__generated,
            store_f1_tail_003a39e0,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003a_39dc, 0);
                c.g[T0][0] = (DATA + 0x100) as u64;
                c.f[1] = if seed % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.g[T2][0] = 5;
                c.g[A1][0] = 3;
            },
        );
    }
}
