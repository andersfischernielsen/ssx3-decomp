//! Rider orientation and the world transform in `src/ai/rider.cpp`.
//!
//! The quaternion and matrix helpers take and return vectors. Their arithmetic is VU float
//! math in the old macro order; afterwards the functions write the VF registers, ACC and Q the
//! old bodies left in VU0 (`vu0_scratch`), which context saves expose. The MAC and status flags
//! are not kept. The half-angle and axis products use COP1 arithmetic.

use crate::abi;
use crate::call::Flow;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, mul4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, SP, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_bx::matrix_math::{dot4, quat_product};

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
/// `VF0.w`, the 1 the macro code adds and multiplies by (`VF0 = (0, 0, 0, 1)`).
const ONE: VuF32 = VuF32::ONE;

type Lanes = [VuF32; 4];

fn lanes(v: Vec4) -> Lanes {
    [v.x, v.y, v.z, v.w]
}

fn vector([x, y, z, w]: Lanes) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// q / |q| as the old block computed it: `dot4(q, q)` (the length includes w), then
/// `vrsqrt Q, vf0w, vf4x` (also for zero) and `q * Q`. Of the registers on the way only Q
/// outlives the basis that follows.
struct Normalized {
    q: VuF32,
    unit: Lanes,
}

fn normalize(q: Lanes) -> Normalized {
    let rsqrt = VuF32::rsqrt(ONE, dot4(q, q).vf4[0]);
    Normalized {
        q: rsqrt,
        unit: mul4(q, [rsqrt; 4]),
    }
}

/// Rotation rows from the unit quaternion, and what the old block left on the way: `twice`
/// is `q + q` (VF5.xyz), `squares` the doubled squares (VF6), `with_w` the doubled products
/// with w (VF7), `mixed` twice (yz, zx, xy) (VF8, `vopmula` plus `0 * 0`, which keeps the adds
/// of +0 for −0) and `acc` ACC.xyz after the last row entry.
struct Basis {
    twice: [VuF32; 3],
    squares: [VuF32; 3],
    with_w: [VuF32; 3],
    mixed: [VuF32; 3],
    acc: [VuF32; 3],
    rows: [Lanes; 3],
}

fn basis(q: Lanes) -> Basis {
    let zero = VuF32::ZERO;
    // VF1.xyz = VF0.xyz + VF0.w.
    let one = zero + ONE;
    let twice: [VuF32; 3] = std::array::from_fn(|l| q[l] + q[l]);
    let squares: [VuF32; 3] = std::array::from_fn(|l| twice[l] * q[l]);
    let with_w: [VuF32; 3] = std::array::from_fn(|l| twice[l] * q[3]);
    // `vopmula ACC, vf5, vf4`, then `vmadd.xyz vf8, vf0, vf0`.
    let outer = [twice[1] * q[2], twice[2] * q[0], twice[0] * q[1]];
    let mixed: [VuF32; 3] = std::array::from_fn(|l| VuF32::madd(outer[l], zero, zero));
    let [s, p, m] = [squares, with_w, mixed];

    // Diagonal entries, subtracting one square at a time (`vsuba`, `vmsub` by VF1).
    let r0x = VuF32::msub(one - s[1], one, s[2]);
    let r1y = VuF32::msub(one - s[2], one, s[0]);
    let r2z = VuF32::msub(one - s[0], one, s[1]);

    // Off-diagonal entries in issue order: ACC = 0 + mixed, then add or subtract 1 * with_w.
    let r0y = VuF32::madd(zero + m[2], one, p[2]);
    let r1z = VuF32::madd(zero + m[0], one, p[0]);
    let r2y = VuF32::msub(zero + m[0], one, p[0]);
    let r0z = VuF32::msub(zero + m[1], one, p[1]);
    let r1x = VuF32::msub(zero + m[2], one, p[2]);
    let r2x = VuF32::madd(zero + m[1], one, p[1]);
    // The last ACC lanes: x = 0 + m.y, y = 0 + m.x, z = 0 + m.y.
    let acc = [zero + m[1], zero + m[0], zero + m[1]];
    // Each row's w is `w - w` (+0 for every word, `ps2f::tests::self_sub_is_plus_zero`).
    Basis {
        twice,
        squares,
        with_w,
        mixed,
        acc,
        rows: [
            [r0x, r0y, r0z, zero],
            [r1x, r1y, r1z, zero],
            [r2x, r2y, r2z, zero],
        ],
    }
}

/// The VU0 registers `Rider_BuildWorldMatrix` leaves: VF1.xyz = 1, the position in VF3, the
/// unit quaternion in VF4, `q + q` in VF5.xyz (VF5.w the normalized w), the basis
/// intermediates in VF6..VF8 (xyz), the rows in VF10..VF12, ACC.xyz and Q. ACC.w and the w lanes
/// of VF1 and VF6..VF8 stay as the caller left them.
fn leave_world_matrix(c: &mut Cpu, n: &Normalized, b: &Basis, position: Vec4) {
    let xyz = |[x, y, z]: [VuF32; 3]| vector([x, y, z, VuF32::ZERO]);
    let one = VuF32::ZERO + ONE;
    vu0_scratch::set_vf(c, 1, XYZ, vector([one; 4]));
    vu0_scratch::set_vf(c, 3, XYZW, position);
    vu0_scratch::set_vf(c, 4, XYZW, vector(n.unit));
    let [tx, ty, tz] = b.twice;
    vu0_scratch::set_vf(c, 5, XYZW, vector([tx, ty, tz, n.unit[3]]));
    vu0_scratch::set_vf(c, 6, XYZ, xyz(b.squares));
    vu0_scratch::set_vf(c, 7, XYZ, xyz(b.with_w));
    vu0_scratch::set_vf(c, 8, XYZ, xyz(b.mixed));
    for (i, row) in b.rows.into_iter().enumerate() {
        vu0_scratch::set_vf(c, 10 + i, XYZW, vector(row));
    }
    vu0_scratch::set_acc(c, XYZ, xyz(b.acc));
    vu0_scratch::set_q(c, n.q);
}

/// Normalize the rider's orientation in place and rebuild the world matrix, including
/// all four components of its translation row.
fn rider_build_world_matrix(c: &mut Cpu, rider: Addr) -> Addr {
    let (q, position) = read_rider(c, rider.0, |r| {
        (Vec4::from_f32s(r.rotation), Vec4::from_f32s(r.position))
    });
    let n = normalize(lanes(q));
    let b = basis(n.unit);
    leave_world_matrix(c, &n, &b, position);
    let unit = vector(n.unit);
    let [x, y, z] = b.rows.map(vector);
    with_rider(c, rider.0, |r| {
        r.rotation = unit.to_f32s();
        r.matrix = [x, y, z, position].map(Vec4::to_f32s);
    });
    rider.off(WORLD_MATRIX)
}

/// Guest adapter for Rider_BuildWorldMatrix. Only the low 64 bits of v0 change.
/// The guest entry returns the sign-extended address of the world matrix.
fn a_rider_build_world_matrix(c: &mut Cpu) {
    adapt(c, e_rider_build_world_matrix)
}

fn e_rider_build_world_matrix(c: &mut Cpu, a: &Args) -> Done {
    let rider = Addr(a.w(0));
    let matrix = rider_build_world_matrix(c, rider);
    abi::set_ret(c, matrix.0);
    Ok(Out::VOID)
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

/// Hamilton product, with the axis rotation on the left. Leaves the old block's registers:
/// the operands in VF4/VF5, the cross product in VF6.xyz, the lane products in VF7, ACC and the
/// product in VF8.
fn quat_mul(c: &mut Cpu, delta: Vec4, current: Vec4) -> Vec4 {
    let (d, q) = (lanes(delta), lanes(current));
    let p = quat_product(d, q);
    let [x, y, z] = p.cross;
    vu0_scratch::set_vf(c, 4, XYZW, delta);
    vu0_scratch::set_vf(c, 5, XYZW, current);
    vu0_scratch::set_vf(c, 6, XYZ, vector([x, y, z, VuF32::ZERO]));
    vu0_scratch::set_vf(c, 7, XYZW, vector(p.lane_products));
    vu0_scratch::set_vf(c, 8, XYZW, vector(p.product));
    vu0_scratch::set_acc(c, XYZW, vector(p.acc));
    vector(p.product)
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
    let delta = vector([dx, dy, dz, cos].map(|v| VuF32(v.0)));
    let current = Vec4::from_f32s(read_rider(c, rider.0, |r| r.rotation));
    let product = quat_mul(c, delta, current);
    with_rider(c, rider.0, |r| r.rotation = product.to_f32s());

    abi::set_gpr128(c, V0, product.to_bits());
    call_rider_build_world_matrix(c, rider.0)?;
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

/// Rider_RotateAroundAxis called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_rotate_around_axis(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011dfe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_rotate_around_axis)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let rider = Addr(x0);
        let axis = Addr(x1);
        let angle = ssx3_game_base::ps2f::FpuF32(f0);
        let ra = abi::reg(c, RA);
        if rider_rotate_around_axis(c, rider, axis, angle).is_ok() {
            abi::set_reg(c, RA, ra);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_BuildWorldMatrix called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_build_world_matrix(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011e098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_build_world_matrix)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let rider = Addr(x0);
        let matrix = rider_build_world_matrix(c, rider);
        abi::set_ret(c, matrix.0);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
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
    use ssx3_ee_rt::cpu::reg::{A0, A1};
    use ssx3_ee_rt::vu0::{Src, Vu0, W, X, Y, Z};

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
        let acc = c.vu0().acc();
        for (lane, bits) in acc.into_iter().enumerate() {
            c.bus.write32(base + 0x300 + 4 * lane as u32, bits);
        }
        // Not the MAC, status and clip flags (16..=18): the typed VU arithmetic does not keep
        // them.
        for reg in (1..=15).chain(19..=23).chain([27]) {
            let bits = c.vu0().read_ctrl(reg);
            c.bus.write32(base + 0x310 + 4 * reg, bits);
        }
    }

    /// The real `Rider_BuildWorldMatrix`: its port, the slot's previous occupant (both sides
    /// call the same one, so a replay without the oracle runs it too).
    fn build_world_matrix(c: &mut Cpu) {
        fakes::fall_back_from(c, matrix_call);
    }

    fn matrix_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return build_world_matrix(c);
        }
        assert_eq!(c.pc, BUILD_WORLD_MATRIX);
        journal(c, BEFORE_BUILD);
        match c.bus.read32(FORCE) {
            1 => c.pc = UNWIND,
            2 => {
                build_world_matrix(c);
                c.pc = UNWIND;
            }
            3 => abi::ret(c), // Normal return preserving the whole product.
            _ => build_world_matrix(c),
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
        fakes::hook(0x0011_e098, matrix_call);
        fakes::boundary_mapped(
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

    /// The old macro blocks of `Rider_BuildWorldMatrix`: the normalization, then the basis.
    /// Returns the unit quaternion and the three rows.
    fn world_matrix_on_vu0(vu: &mut dyn Vu0, q: [u32; 4], position: [u32; 4]) -> [[u32; 4]; 4] {
        vu.set_vf(3, q);
        vu.add(0b1000, 6, 0, Src::Bc(0, W));
        vu.mul(XYZW, 4, 3, Src::Vec(3));
        vu.adda(0b1000, 4, Src::Bc(4, Y));
        vu.madda(0b1000, 6, Src::Bc(4, Z));
        vu.madd(0b1000, 4, 6, Src::Bc(4, W));
        vu.rsqrt(0, W, 4, X);
        vu.waitq();
        vu.mul(XYZW, 5, 3, Src::Q);
        let unit = vu.vf(5);

        vu.set_vf(4, unit);
        vu.set_vf(3, position);
        vu.add(XYZ, 1, 0, Src::Bc(0, W));
        vu.add(XYZ, 5, 4, Src::Vec(4));
        for row in 10..=12 {
            vu.sub(0b0001, row, row, Src::Vec(row));
        }
        vu.mul(XYZ, 6, 5, Src::Vec(4));
        vu.mul(XYZ, 7, 5, Src::Bc(4, W));
        vu.opmula(5, 4);
        vu.madd(XYZ, 8, 0, Src::Vec(0));
        vu.suba(0b1000, 1, Src::Bc(6, Y));
        vu.msub(0b1000, 10, 1, Src::Bc(6, Z));
        vu.suba(0b0100, 1, Src::Bc(6, Z));
        vu.msub(0b0100, 11, 1, Src::Bc(6, X));
        vu.suba(0b0010, 1, Src::Bc(6, X));
        vu.msub(0b0010, 12, 1, Src::Bc(6, Y));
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
        [unit, vu.vf(10), vu.vf(11), vu.vf(12)]
    }

    /// The world matrix's VU float math against the old macro blocks on the VU0 model: the
    /// unit quaternion, the rows and every VF register, ACC and Q left behind, over any bits,
    /// edge values and ordinary numbers (the MAC and status flags are not kept).
    #[test]
    fn world_matrix_matches_vu0() {
        let mut c = difftest::fresh();
        let mut r = difftest::Rng(0x11e0_9811);
        let registers = |c: &mut Cpu| {
            let vf: Vec<_> = (0..32).map(|reg| c.vu0().vf(reg)).collect();
            let acc = c.vu0().acc();
            let q = c.vu0().read_ctrl(22);
            (vf, acc, q)
        };
        for n in 0..40_000u32 {
            let mut draw = || -> [u32; 4] {
                std::array::from_fn(|_| match n % 4 {
                    0 => r.edge_f32(),
                    1 => r.next_u32(),
                    _ => r.f32(3.0),
                })
            };
            let (q, position, filler) = (draw(), draw(), draw());
            let dirty = |c: &mut Cpu| {
                for reg in 1..32 {
                    c.vu0().set_vf(reg, filler);
                }
                c.vu0().set_acc(filler);
                c.vu0().write_ctrl(22, filler[0]);
            };
            dirty(&mut c);
            let matrix = world_matrix_on_vu0(&mut *c.vu0(), q, position);
            let want = (matrix, registers(&mut c));
            dirty(&mut c);
            let normalized = normalize(q.map(VuF32));
            let b = basis(normalized.unit);
            leave_world_matrix(&mut c, &normalized, &b, vector(position.map(VuF32)));
            let [r0, r1, r2] = b.rows;
            let got = (
                [normalized.unit, r0, r1, r2].map(|v| v.map(|x| x.0)),
                registers(&mut c),
            );
            assert_eq!(got, want, "case {n}: {q:x?} {position:x?}");
        }
    }
}
