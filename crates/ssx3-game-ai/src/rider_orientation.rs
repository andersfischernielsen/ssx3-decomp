//! Rider orientation and the world transform in `src/ai/rider.cpp`.
//!
//! The quaternion and matrix helpers take and return vectors. Their arithmetic runs on
//! VU0 because context saves expose the accumulator, untouched lanes and flags, including
//! the read-only MAC register. The half-angle and axis products use COP1 arithmetic.

use crate::abi;
use crate::call::{Flow, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, SP, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, Vu0, W, X, Y, Z};
use ssx3_game_base::race::{read_rider, with_rider};

const WORLD_MATRIX: u32 = 0x1a0;
/// The rider's `ground_normal`: the axis most callers pass.
const GROUND_NORMAL: u32 = 0x370;

const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
const MATH_SIN_COS: u32 = 0x0031_be50;
const SIN_COS_RETURN: u64 = 0x0011_e010;
const SIN_COS_POOL: u32 = 0x2ec0;
const TWO_OVER_PI: u32 = 0;
const HALF_PI: u32 = 4;
const SIN_POLY: [u32; 4] = [8, 12, 16, 20];
const ROTATE_FRAME: u32 = 0x70;
const HALF: FpuF32 = FpuF32(0x3f00_0000);

const XYZ: u8 = 0b1110;
const XYZW: u8 = 0b1111;

fn lanes(v: Vec4) -> [u32; 4] {
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

fn vector([x, y, z, w]: [u32; 4]) -> Vec4 {
    Vec4 {
        x: VuF32(x),
        y: VuF32(y),
        z: VuF32(z),
        w: VuF32(w),
    }
}

/// q / |q|. The length includes w and the reciprocal square root also runs for zero.
fn normalize(vu: &mut dyn Vu0, q: Vec4) -> Vec4 {
    vu.set_vf(3, lanes(q));
    vu.add(0b1000, 6, 0, Src::Bc(0, W));
    vu.mul(XYZW, 4, 3, Src::Vec(3));
    vu.adda(0b1000, 4, Src::Bc(4, Y));
    vu.madda(0b1000, 6, Src::Bc(4, Z));
    vu.madd(0b1000, 4, 6, Src::Bc(4, W));
    vu.rsqrt(0, W, 4, X);
    vu.waitq();
    vu.mul(XYZW, 5, 3, Src::Q);
    vector(vu.vf(5))
}

/// Rotation rows from the unit quaternion. vf6 holds the doubled squares, vf7 the
/// doubled products with w, and vf8 twice (yz, zx, xy). Keep the adds of +0 for −0.
fn basis(vu: &mut dyn Vu0, q: Vec4, position: Vec4) -> [Vec4; 3] {
    vu.set_vf(4, lanes(q));
    vu.set_vf(3, lanes(position));
    vu.add(XYZ, 1, 0, Src::Bc(0, W));
    vu.add(XYZ, 5, 4, Src::Vec(4));
    for row in 10..=12 {
        vu.sub(0b0001, row, row, Src::Vec(row));
    }
    vu.mul(XYZ, 6, 5, Src::Vec(4));
    vu.mul(XYZ, 7, 5, Src::Bc(4, W));
    vu.opmula(5, 4);
    vu.madd(XYZ, 8, 0, Src::Vec(0));

    // Diagonal entries, subtracting one square at a time.
    vu.suba(0b1000, 1, Src::Bc(6, Y));
    vu.msub(0b1000, 10, 1, Src::Bc(6, Z));
    vu.suba(0b0100, 1, Src::Bc(6, Z));
    vu.msub(0b0100, 11, 1, Src::Bc(6, X));
    vu.suba(0b0010, 1, Src::Bc(6, X));
    vu.msub(0b0010, 12, 1, Src::Bc(6, Y));

    // Off-diagonal entries in issue order. The last addition sets MAC and status.
    vu.adda(0b0100, 0, Src::Bc(8, Z));
    vu.madd(0b0100, 10, 1, Src::Bc(7, Z));
    vu.adda(0b0010, 0, Src::Bc(8, X));
    vu.madd(0b0010, 11, 1, Src::Bc(7, X));
    vu.adda(0b0100, 0, Src::Bc(8, X));
    vu.msub(0b0100, 12, 1, Src::Bc(7, X));
    vu.adda(0b0010, 0, Src::Bc(8, Y));
    vu.msub(0b0010, 10, 1, Src::Bc(7, Y));
    vu.adda(0b1000, 0, Src::Bc(8, Z));
    vu.msub(0b1000, 11, 1, Src::Bc(7, Z));
    vu.adda(0b1000, 0, Src::Bc(8, Y));
    vu.madd(0b1000, 12, 1, Src::Bc(7, Y));
    [vector(vu.vf(10)), vector(vu.vf(11)), vector(vu.vf(12))]
}

/// Normalize the rider's orientation in place and rebuild the world matrix, including
/// all four components of its translation row.
fn rider_build_world_matrix(c: &mut Cpu, rider: Addr) -> Addr {
    let (q, position) = read_rider(c, rider.0, |r| {
        (Vec4::from_f32s(r.rotation), Vec4::from_f32s(r.position))
    });
    let unit = normalize(c.vu0(), q);
    let [x, y, z] = basis(c.vu0(), unit, position);
    with_rider(c, rider.0, |r| {
        r.rotation = unit.to_f32s();
        r.matrix = [x, y, z, position].map(Vec4::to_f32s);
    });
    rider.off(WORLD_MATRIX)
}

/// Guest adapter for Rider_BuildWorldMatrix. Only the low 64 bits of v0 change.
/// The guest entry returns the sign-extended address of the world matrix.
fn a_rider_build_world_matrix(c: &mut Cpu) {
    let rider = Addr(abi::arg(c, 0));
    let matrix = rider_build_world_matrix(c, rider);
    abi::set_ret(c, matrix.0);
    abi::ret(c);
}

/// Evaluate Math_SinCos with the rider's literal pool. Record the original
/// caller and angle for the profiler. The two results stay in Rust.
fn sin_cos(c: &mut Cpu, rad: FpuF32) -> (FpuF32, FpuF32) {
    abi::set_reg(c, RA, SIN_COS_RETURN);
    abi::set_fpr(c, 12, rad);
    ssx3_ee_rt::prof::enter(c, MATH_SIN_COS);
    let pool = Addr(abi::r32(c, GP).wrapping_sub(SIN_COS_POOL));
    let two_over_pi = pool.off(TWO_OVER_PI).read_fpu(c);
    let half_pi = pool.off(HALF_PI).read_fpu(c);
    let [k9, k7, k5, k3] = SIN_POLY.map(|offset| pool.off(offset).read_fpu(c));
    let negative = rad.lt(FpuF32::ZERO);
    let scaled = rad * two_over_pi;
    let turns = if negative {
        scaled - HALF
    } else {
        scaled + HALF
    }
    .to_i32();
    let p = rad - FpuF32::from_i32(turns) * half_pi;
    let s = p * p;
    let factor = (((s * k9 + k7) * s + k5) * s + k3) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_sq = FpuF32::ONE - sin_p * sin_p;
    let cos_p = cos_sq.sqrt();
    match turns & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

/// Hamilton product, with the axis rotation on the left.
fn quat_mul(vu: &mut dyn Vu0, delta: Vec4, current: Vec4) -> Vec4 {
    vu.set_vf(4, lanes(delta));
    vu.set_vf(5, lanes(current));
    vu.mul(XYZW, 7, 4, Src::Vec(5));
    vu.opmula(4, 5);
    vu.opmsub(6, 5, 4);
    vu.mula(XYZ, 4, Src::Bc(5, W));
    vu.madda(XYZ, 5, Src::Bc(4, W));
    vu.suba(0b0001, 7, Src::Bc(7, X));
    vu.msuba(0b0001, 0, Src::Bc(7, Y));
    vu.msub(0b0001, 8, 0, Src::Bc(7, Z));
    vu.madd(XYZ, 8, 6, Src::Bc(0, W));
    vector(vu.vf(8))
}

/// Rotate about the given axis, which can point into the rider, then rebuild the
/// world transform. BuildWorldMatrix inherits the product in both halves of v0.
fn rider_rotate_around_axis(c: &mut Cpu, rider: Addr, axis: Addr, angle: FpuF32) -> Flow {
    let half_angle = angle * HALF;
    // Preserve the depth seen by the guest call, including when it unwinds.
    let sp = abi::r32(c, SP);
    abi::set_word(c, SP, sp.wrapping_sub(ROTATE_FRAME));
    let (sin, cos) = sin_cos(c, half_angle);

    // The axis is often the rider's own `ground_normal` (typed); any other is read through
    // its pointer, from whatever object holds it.
    let [x, y, z] = if axis.0 == rider.0.wrapping_add(GROUND_NORMAL) {
        let n = read_rider(c, rider.0, |r| r.ground_normal);
        [n[0], n[1], n[2]].map(FpuF32::from_f32)
    } else {
        c.peek_at(&[axis.0], |c| {
            [
                axis.read_fpu(c),
                axis.off(4).read_fpu(c),
                axis.off(8).read_fpu(c),
            ]
        })
    };
    let (dz, dx, dy) = (sin * z, sin * x, sin * y);
    let delta = vector([dx.0, dy.0, dz.0, cos.0]);
    let current = Vec4::from_f32s(read_rider(c, rider.0, |r| r.rotation));
    let product = quat_mul(c.vu0(), delta, current);
    with_rider(c, rider.0, |r| r.rotation = product.to_f32s());

    abi::set_gpr128(c, V0, product.to_bits());
    gcall(c, BUILD_WORLD_MATRIX, [rider.0])?;
    abi::set_word(c, SP, sp);
    Ok(())
}

fn a_rider_rotate_around_axis(c: &mut Cpu) {
    let rider = Addr(abi::arg(c, 0));
    let axis = Addr(abi::arg(c, 1));
    let angle = abi::farg(c, 0);
    let ra = abi::reg(c, RA);
    if rider_rotate_around_axis(c, rider, axis, angle).is_ok() {
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_dfe0,
        a_rider_rotate_around_axis,
        "Rider_RotateAroundAxis",
    ),
    (
        BUILD_WORLD_MATRIX,
        a_rider_build_world_matrix,
        "Rider_BuildWorldMatrix",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, GAME_GP, fakes};
    use crate::ssx3_ee::s00;
    use ssx3_ee_rt::cpu::reg::{A0, A1};

    const GATE: u32 = DATA + 0x16_dfe0;
    const MAGIC: u32 = 0xdfe0_e098;
    const FORCE: u32 = GATE + 4;
    const UNWIND: u32 = 0xdead_7098;
    const RIDER: u32 = DATA + 0x16_e040;
    const AXIS: u32 = RIDER + 0x400;
    const BEFORE_BUILD: u32 = RIDER + 0x800;
    const RESULT: u32 = RIDER + 0xc00;

    // BuildWorldMatrix can preserve the whole product or just its high half.
    fn journal(c: &mut Cpu, base: u32) {
        for (i, reg) in [V0, SP].into_iter().enumerate() {
            c.sd(base + 16 * i as u32, c.g[reg][0]);
            c.sd(base + 16 * i as u32 + 8, c.g[reg][1]);
        }
        c.bus.write32(base + 0x40, c.pc);
        for reg in 13..16 {
            c.bus.write32(base + 0x50 + 4 * reg, c.f[reg as usize]);
        }
        for reg in 1..32 {
            let vf = c.vu0().vf(reg);
            for (lane, bits) in vf.into_iter().enumerate() {
                c.bus
                    .write32(base + 0x100 + 16 * reg as u32 + 4 * lane as u32, bits);
            }
        }
        for (lane, bits) in c.vu0().acc().into_iter().enumerate() {
            c.bus.write32(base + 0x300 + 4 * lane as u32, bits);
        }
        for reg in (1..=23).chain([27]) {
            let bits = c.vu0().read_ctrl(reg);
            c.bus.write32(base + 0x310 + 4 * reg, bits);
        }
    }

    fn matrix_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(matrix_call), s00::f_0011e098__generated);
        }
        assert_eq!(c.pc, BUILD_WORLD_MATRIX);
        journal(c, BEFORE_BUILD);
        match c.bus.read32(FORCE) {
            1 => c.pc = UNWIND,
            2 => {
                s00::f_0011e098__generated(c);
                c.pc = UNWIND;
            }
            3 => abi::ret(c), // Normal return preserving the whole product.
            _ => s00::f_0011e098__generated(c),
        }
    }

    // SinCos now returns values, so there are no guest output pointers.
    // The following matrix call takes only the rider, never the reduced f12.
    fn orientation_calls(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let mut args = *call;
        match args[0] as u32 {
            MATH_SIN_COS => args[1..5].fill(0),
            BUILD_WORLD_MATRIX => args[5] = 0,
            _ => return fakes::Map::Keep,
        }
        fakes::Map::As(args)
    }

    fn run(c: &mut Cpu, f: GuestFn) {
        let force = matches!(c.bus.read32(FORCE), 1 | 2);
        let ra = c.g[RA][0];
        f(c);
        journal(c, RESULT);
        if force {
            assert_eq!(c.pc, UNWIND);
            assert_eq!(c.g[SP][0], (difftest::SP - 0x70) as u64);
        } else {
            assert_eq!(c.pc, ra as u32);
            assert_eq!(c.g[RA][0], ra);
            assert_eq!(c.g[SP][0], difftest::SP as u64);
        }
    }

    // machine scrambles all VF, ACC, volatile integer and float registers. Start with
    // a nonzero MAC through arithmetic, then seed writable control registers separately.
    fn setup(c: &mut Cpu, seed: u32, entry: u32, mode: u32) {
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.bus.write32(FORCE, 0);
        let saved = c.vu0().vf(31);
        c.vu0().sub(0b1111, 31, 31, Src::Vec(31));
        c.vu0().set_vf(31, saved);
        for reg in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(reg, r.next_u32());
        }
        // Every row starts dirty, including translation.w. Use the uncached alias to
        // exercise sign extension of the returned matrix pointer.
        difftest::fill(c, &mut r, RIDER, 0x80);
        let rider = if (seed ^ (seed >> 1)) & 1 != 0 {
            RIDER | 0xa000_0000
        } else {
            RIDER
        };
        c.g[A0][0] = 0xcafe_1234_0000_0000 | u64::from(rider);
        let q = match mode % 6 {
            0 => [0x8000_0000, 0, 0x8000_0000, 0],
            1 => [0, 0x8000_0000, 0, 0x3f80_0000],
            2 => [0x3f00_0000, 0xbf40_0000, 0x3f60_0000, 0xbf80_0000],
            3 => [0xff80_0001, 0x0000_0001, 0x7fff_ffff, 0x8000_0001],
            4 => std::array::from_fn(|_| r.edge_f32()),
            _ => std::array::from_fn(|_| r.f32(5.0)),
        };
        for (i, bits) in q.into_iter().enumerate() {
            c.bus.write32(RIDER + 0x120 + 4 * i as u32, bits);
            c.bus.write32(RIDER + 0x110 + 4 * i as u32, r.next_u32());
            c.bus.write32(AXIS + 4 * i as u32, r.f32(2.0));
        }
    }

    // Straight-line normalization and basis construction, including rsqrt(0),
    // signed zero, exponent 255, denormals, non-unit and random orientations.
    #[test]
    fn rider_build_world_matrix_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s00::f_0011e098__generated),
            |c| run(c, a_rider_build_world_matrix),
            48,
            &|c, seed| setup(c, seed, 0x0011_e098, seed / 2),
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // Both signs and all four quadrants, then ±0, the reduction threshold and saturation.
    // Cross these with a separate axis or a pointer into the rotation, position or
    // destination matrix, or the rider's ground normal (every third seed), and both outcomes
    // of the sole guest call. (The rider stays untyped: the journals lie inside its block.)
    #[test]
    fn rider_rotate_around_axis_boundary() {
        fakes::hook(
            std::ptr::addr_of_mut!(s00::OVERRIDE_0011E098),
            matrix_call,
            fakes::prev_cell(matrix_call),
        );
        fakes::boundary_mapped(
            |c| run(c, s00::f_0011dfe0__generated),
            |c| run(c, a_rider_rotate_around_axis),
            104,
            &|c, seed| {
                setup(c, seed, 0x0011_dfe0, 2 + seed / 8 % 4);
                c.bus.write32(GATE, MAGIC);
                let mode = match seed {
                    8 | 24 => 3,
                    _ => (seed % 2) * (1 + seed / 8 % 2),
                };
                c.bus.write32(FORCE, mode);
                let rider = c.g[A0][0] as u32;
                let axis = if seed % 3 == 2 {
                    let mut r = difftest::Rng(0x3700_0000_0001 ^ (u64::from(seed) << 8));
                    for i in 0..4 {
                        c.bus.write32(RIDER + GROUND_NORMAL + 4 * i, r.f32(2.0));
                    }
                    rider.wrapping_add(GROUND_NORMAL)
                } else {
                    [AXIS, RIDER + 0x120, RIDER + 0x110, RIDER + 0x1b0][(seed / 2 % 4) as usize]
                };
                c.g[A1][0] = 0xabcd_5678_0000_0000 | u64::from(axis);
                c.f[12] = [
                    0.875_f32,
                    3.75,
                    6.75,
                    9.875,
                    -0.875,
                    -3.75,
                    -6.75,
                    -9.875,
                    0.0,
                    -0.0,
                    std::f32::consts::FRAC_PI_2,
                    f32::MAX,
                    1.75, // Half angle 0.875 rounds to one quarter turn.
                ][(seed / 8) as usize]
                    .to_bits();
                c.f[13] = 0xbed0_1234 ^ seed;
                // Math_SinCos reads these six .lit4 words from gp-0x2ec0 onward.
                for (i, word) in [
                    0x3f22_f983,
                    0x3fc9_0fdb,
                    0x3638_ef1f,
                    0xb950_0d03,
                    0x3c08_8889,
                    0xbe2a_aaab,
                ]
                .into_iter()
                .enumerate()
                {
                    c.bus.write32(GAME_GP - 0x2ec0 + 4 * i as u32, word);
                }
            },
            orientation_calls,
            &[],
        );
    }
}
