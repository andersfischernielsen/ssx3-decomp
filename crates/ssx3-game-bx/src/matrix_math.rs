//! BX matrix minors, inversion and quaternion construction (ps2main).
//! Scalar arithmetic uses PS2 single precision. The vector kernels are VU
//! float math in the old macro instructions' order; afterwards they write the
//! VF registers, ACC and Q the old body left behind (`vu0_scratch`), so the
//! context saves see the same values. The MAC and status flags are not kept.

use crate::abi::{self, arg, arg64, farg};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32 as Float;
use crate::ps2f::{Vec4, VuF32, mul4, vu0_scratch};
use crate::ps2main::sin_cos;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

#[cfg(test)]
const DET2: u32 = 0x0031_b088;
#[cfg(test)]
const DETERMINANT: u32 = 0x0031_b178;
#[cfg(test)]
const ADJOINT: u32 = 0x0031_b310;
const ASIN: u32 = 0x0031_c128;
const SIN_COS: u32 = 0x0031_be50;
const SIN_COS_RETURN: u64 = 0x0031_bc30;
const CROSS_LIMIT_GP: u32 = 0x2ed0;
const PI_GP: u32 = 0x2ecc;
const HALF: Float = Float(0x3f00_0000);
const ROW: u32 = 16;
const POSITION: u32 = 3 * ROW;
const ROTATION: u32 = 16;
/// The matrix `mat4_inverse_value` lends to the in-place determinant and adjoint callees.
const MATRIX_BYTES: u32 = 0x40;
/// One matrix row (x, y, z, w as raw 32-bit words).
pub type Quad = [u32; 4];
type ResultOf<T> = Result<T, Unwound>;

fn pack([x, y, z, w]: Quad) -> u128 {
    x as u128 | (y as u128) << 32 | (z as u128) << 64 | (w as u128) << 96
}

fn halves(v: Quad) -> [u64; 2] {
    let q = pack(v);
    [q as u64, (q >> 64) as u64]
}

fn read_quad(c: &mut Cpu, address: u32) -> Quad {
    let value = c.bus.read128(address);
    std::array::from_fn(|i| (value >> (32 * i)) as u32)
}

/// The determinant of a two-by-two matrix is the difference of the products.
fn det2([a, b, c, d]: [Float; 4]) -> Float {
    a * d - b * c
}

fn a_det2(c: &mut Cpu) {
    adapt(c, e_det2)
}

fn e_det2(c: &mut Cpu, a: &Args) -> Done {
    let value = det2([a.f(0), a.f(1), a.f(2), a.f(3)]);
    abi::set_fret(c, value);
    Ok(Out::VOID)
}

fn minor(c: &mut Cpu, values: [Float; 4]) -> ResultOf<Float> {
    c.f[12..16].copy_from_slice(&values.map(|v| v.0));
    call_det2(c, c.f[12], c.f[13], c.f[14], c.f[15])?;
    Ok(Float(c.f[0]))
}

/// Expand a three-by-three determinant along the first column in guest call order.
fn det3(cpu: &mut Cpu, [a, b, c, d, e, f, g, h, i]: [Float; 9]) -> ResultOf<Float> {
    let first = minor(cpu, [e, f, h, i])?;
    let second = minor(cpu, [b, c, h, i])?;
    let third = minor(cpu, [b, c, e, f])?;
    Ok((a * first - d * second) + g * third)
}

fn a_det3(c: &mut Cpu) {
    // EABI argument nine lives at the caller's incoming sp.
    let last = Float(c.bus.read32(c.g[SP][0] as u32));
    let values = std::array::from_fn(|i| if i == 8 { last } else { farg(c, i) });
    let ra = c.g[RA][0];
    if let Ok(value) = det3(c, values) {
        c.g[RA][0] = ra;
        c.f[0] = value.0;
        abi::ret(c);
    }
}

/// All four lanes written (the VU `dest` mask).
const XYZW: u8 = 0b1111;
/// Lanes x, y and z.
const XYZ: u8 = 0b1110;
/// `VF0.w`, the constant the macro code multiplies and adds by (`VF0 = (0, 0, 0, 1)`).
const VF0_W: VuF32 = VuF32::ONE;

fn lanes(q: Quad) -> [VuF32; 4] {
    q.map(VuF32)
}

fn quad(v: [VuF32; 4]) -> Quad {
    v.map(|x| x.0)
}

fn vec4([x, y, z, w]: [VuF32; 4]) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// Every lane times one scalar (`vmul fd, fs, ft.x`).
fn scaled(v: [VuF32; 4], s: VuF32) -> [VuF32; 4] {
    mul4(v, [s; 4])
}

/// Scale all four rows before committing any, including when the determinant is zero.
/// The rows passed through VF4..VF7 and came out in VF8..VF11; VF3 held the reciprocal
/// as the 64-bit transfer left it (sign-extended into y, the last callee's `v0` high half in
/// z,w). Those twelve registers are the residue.
fn scale_adjoint(c: &mut Cpu, rows: [Quad; 4], reciprocal: Float, high: u64) -> [Quad; 4] {
    let factor = [
        reciprocal.0,
        (sx(reciprocal.0) >> 32) as u32,
        high as u32,
        (high >> 32) as u32,
    ];
    let scaled_rows = rows.map(|row| scaled(lanes(row), VuF32(reciprocal.0)));
    vu0_scratch::set_vf(c, 3, XYZW, vec4(lanes(factor)));
    for (i, (row, out)) in rows.into_iter().zip(scaled_rows).enumerate() {
        vu0_scratch::set_vf(c, 4 + i, XYZW, vec4(lanes(row)));
        vu0_scratch::set_vf(c, 8 + i, XYZW, vec4(out));
    }
    scaled_rows.map(quad)
}

/// Invert the matrix in place. Division by zero uses the EE saturated reciprocal.
fn inverse(c: &mut Cpu, matrix: u32) -> ResultOf<Float> {
    crate::ps2main::call_mat4_determinant(c, matrix)?;
    let determinant = Float(c.f[0]);
    crate::ps2main::call_mat4_adjoint(c, matrix)?;
    let reciprocal = Float::ONE.div(determinant);
    let at = |i: usize| matrix.wrapping_add(ROW * i as u32);
    let rows = std::array::from_fn(|i| read_quad(c, at(i)));
    let high = c.g[V0][1];
    for (i, row) in scale_adjoint(c, rows, reciprocal, high)
        .into_iter()
        .enumerate()
    {
        c.bus.write128(at(i), pack(row));
    }
    Ok(reciprocal)
}

fn a_inverse(c: &mut Cpu) {
    let matrix = arg(c, 0);
    let ra = c.g[RA][0];
    if let Ok(reciprocal) = inverse(c, matrix) {
        c.g[RA][0] = ra;
        abi::set_ret(c, reciprocal.0);
        abi::set_fret(c, reciprocal);
        abi::ret(c);
    }
}

/// `Mat4_Inverse` (0x0031b6c8) on a Rust matrix: the four rows in, the four inverted rows out.
/// The determinant and adjoint callees are still register-level and work in place, so the rows
/// go through a scratch matrix that this function fills, lends to those calls and reads back
/// before it returns (nothing of it outlives the call). Division by zero uses the EE saturated
/// reciprocal, and the VU0 state the old body left behind is left the same way.
pub fn mat4_inverse_value(c: &mut Cpu, rows: [Quad; 4]) -> ResultOf<[Quad; 4]> {
    lend(c, MATRIX_BYTES, |c, matrix| {
        for (i, row) in rows.into_iter().enumerate() {
            c.bus
                .write128(matrix.wrapping_add(ROW * i as u32), pack(row));
        }
        inverse(c, matrix)?;
        Ok(std::array::from_fn(|i| {
            read_quad(c, matrix.wrapping_add(ROW * i as u32))
        }))
    })
}

/// The positive trace path interleaves stores with loads. If the output
/// aliases the matrix, each subsequent component sees the earlier stores.
/// The diagonal path constructs all four components before writing any.
fn from_matrix(c: &mut Cpu, matrix: u32, out: Option<u32>) -> (Quad, Option<(usize, bool)>) {
    let element = |c: &mut Cpu, r: usize, col: usize| {
        Float(
            c.bus
                .read32(matrix.wrapping_add(ROW * r as u32 + 4 * col as u32)),
        )
    };
    let store = |c: &mut Cpu, i: usize, value: Float| {
        if let Some(dst) = out {
            c.bus.write32(dst.wrapping_add(4 * i as u32), value.0);
        }
    };
    let diag: [Float; 3] = std::array::from_fn(|i| element(c, i, i));
    let trace = (diag[0] + diag[1]) + diag[2];
    if Float::ZERO.lt(trace) {
        let s = (trace + Float::ONE).sqrt();
        let w = s * HALF;
        let scale = HALF.div(s);
        store(c, 3, w);
        let x = (element(c, 1, 2) - element(c, 2, 1)) * scale;
        store(c, 0, x);
        let y = (element(c, 2, 0) - element(c, 0, 2)) * scale;
        store(c, 1, y);
        let z = (element(c, 0, 1) - element(c, 1, 0)) * scale;
        store(c, 2, z);
        return ([x.0, y.0, z.0, w.0], None);
    }
    // Strict comparisons keep the first of equal diagonals.
    let mut i = usize::from(diag[0].lt(diag[1]));
    if diag[i].lt(diag[2]) {
        i = 2;
    }
    let j = (i + 1) % 3;
    let k = (j + 1) % 3;
    let s = (((diag[i] - diag[j]) - diag[k]) + Float::ONE).sqrt();
    let zero = s.eq_s(Float::ZERO);
    let scale = if zero { s } else { HALF.div(s) };
    let mut q = [Float::ZERO; 4];
    q[i] = s * HALF;
    q[3] = (element(c, j, k) - element(c, k, j)) * scale;
    q[j] = (element(c, i, j) + element(c, j, i)) * scale;
    q[k] = (element(c, i, k) + element(c, k, i)) * scale;
    for (n, value) in q.into_iter().enumerate() {
        store(c, n, value);
    }
    (q.map(|v| v.0), Some((j, zero)))
}

/// Both conversions leave the same comparison and final scalar. The
/// diagonal branch also multiplies the column index by the diagonal stride.
fn leave_from_matrix(c: &mut Cpu, q: Quad, diagonal: Option<(usize, bool)>) {
    if let Some((j, zero)) = diagonal {
        abi::mult(c, ((j + 1) % 3) as u32, ROW + 4);
        abi::set_fcc(c, zero);
        c.f[0] = q[1];
    } else {
        abi::set_fcc(c, true);
        c.f[0] = q[2];
    }
}

fn a_from_matrix(c: &mut Cpu) {
    let out = arg64(c, 0);
    let matrix = arg(c, 1);
    let (q, diagonal) = from_matrix(c, matrix, Some(out as u32));
    leave_from_matrix(c, q, diagonal);
    c.g[V0][0] = out;
    abi::ret(c);
}

/// Publish the position before reading the rotation, since out can overlap
/// any matrix row. Only the standalone conversion interleaves scalar stores.
fn to_pos_quat(c: &mut Cpu, out: u32, matrix: u32) -> (Quad, Quad, Option<(usize, bool)>) {
    let position =
        std::array::from_fn(|i| c.bus.read32(matrix.wrapping_add(POSITION + 4 * i as u32)));
    c.bus.write128(out, pack(position));
    let (q, diagonal) = from_matrix(c, matrix, None);
    c.bus.write128(out.wrapping_add(ROTATION), pack(q));
    (position, q, diagonal)
}

fn a_to_pos_quat(c: &mut Cpu) {
    let out = arg64(c, 0);
    let matrix = arg(c, 1);
    let (position, q, diagonal) = to_pos_quat(c, out as u32, matrix);
    leave_from_matrix(c, q, diagonal);
    c.g[V0] = [out, halves(position)[1]];
    c.g[V1] = halves(q);
    abi::ret(c);
}

/// The four-lane dot product of the game's VU0 macro blocks: the lane products of `a` and `b`
/// (left in VF4), with x replaced by `((xx + yy) + 1 * zz) + 1 * ww` in the old macro order
/// (`vaddw.x vf6, vf0, vf0w` makes the 1 in VF6.x, then `vadday.x`, `vmaddaz.x` and `vmaddw.x`
/// by VF6.x), and ACC.x on the way.
pub struct Dot {
    pub vf4: [VuF32; 4],
    pub acc_x: VuF32,
}

pub fn dot4(a: [VuF32; 4], b: [VuF32; 4]) -> Dot {
    let mut vf4 = mul4(a, b);
    let acc = vf4[0] + vf4[1];
    let acc_x = VuF32::madd(acc, VF0_W, vf4[2]);
    vf4[0] = VuF32::madd(acc_x, VF0_W, vf4[3]);
    Dot { vf4, acc_x }
}

/// The cross product as `vopmula`/`vopmsub` compute it: `ACC.xyz = s.yzx * t.zxy`, then
/// `s.yzx * t.zxy - t.yzx * s.zxy` (one MSUB per lane). Returns ACC.xyz and the product.
fn cross(s: [VuF32; 4], t: [VuF32; 4]) -> ([VuF32; 3], [VuF32; 3]) {
    let acc = [s[1] * t[2], s[2] * t[0], s[0] * t[1]];
    let out = [
        VuF32::msub(acc[0], t[1], s[2]),
        VuF32::msub(acc[1], t[2], s[0]),
        VuF32::msub(acc[2], t[0], s[1]),
    ];
    (acc, out)
}

/// The rotation axis and its length, as the old macro block left them:
/// `axis = from x to` with w = +0 (`vsub.w vf6, vf6, vf6`: `x - x` is +0 for every word, see
/// `ps2f::tests::self_sub_is_plus_zero`), then `dot4(axis, axis)` and `vsqrt Q, vf4x`.
struct Axis {
    from: [VuF32; 4],
    to: [VuF32; 4],
    cross_acc: [VuF32; 3],
    axis: [VuF32; 4],
    dot: Dot,
    length: VuF32,
}

fn rotation_axis(from: Quad, to: Quad) -> Axis {
    let (from, to) = (lanes(from), lanes(to));
    let (cross_acc, [x, y, z]) = cross(from, to);
    let axis = [x, y, z, VuF32::ZERO];
    let dot = dot4(axis, axis);
    let length = VuF32::sqrt(dot.vf4[0]);
    Axis {
        from,
        to,
        cross_acc,
        axis,
        dot,
        length,
    }
}

/// The unit axis: `Q = VF0.w / len` (`vdiv Q, vf0w, vf3x`, VF3 = len in all lanes), then
/// `axis * Q`. Returns Q and the product.
fn normalize(axis: [VuF32; 4], length: VuF32) -> (VuF32, [VuF32; 4]) {
    let q = VuF32::div(VF0_W, length);
    (q, scaled(axis, q))
}

/// The quaternion product `r * o` (x, y, z, w) of the game's VU0 macro blocks, in their order:
/// with `r` in VF4 and `o` in VF5, the lane products (VF7), the cross product (VF6.xyz), ACC and
/// the product (VF8).
pub struct QuatProduct {
    pub lane_products: [VuF32; 4],
    pub cross: [VuF32; 3],
    pub acc: [VuF32; 4],
    pub product: [VuF32; 4],
}

pub fn quat_product(r: [VuF32; 4], o: [VuF32; 4]) -> QuatProduct {
    let p = mul4(r, o);
    let (_, cross) = cross(r, o);
    // ACC.xyz = r.xyz * o.w + o.xyz * r.w (`vmulaw.xyz`, `vmaddaw.xyz`).
    let acc_xyz: [VuF32; 3] = std::array::from_fn(|l| VuF32::madd(r[l] * o[3], o[l], r[3]));
    // ACC.w = (p.w - p.x) - 1 * p.y (`vsubax.w`, `vmsubay.w` on VF0.w).
    let acc_w = VuF32::msub(p[3] - p[0], VF0_W, p[1]);
    let acc = [acc_xyz[0], acc_xyz[1], acc_xyz[2], acc_w];
    let product = [
        VuF32::madd(acc[0], cross[0], VF0_W),
        VuF32::madd(acc[1], cross[1], VF0_W),
        VuF32::madd(acc[2], cross[2], VF0_W),
        VuF32::msub(acc_w, VF0_W, p[2]),
    ];
    QuatProduct {
        lane_products: p,
        cross,
        acc,
        product,
    }
}

/// The VU0 registers the axis block leaves (VF3..VF6, ACC.xyz and Q), with `dot` the last
/// `dot4` (of the axis, or of `from` and `to`) and `q` the last Q.
fn leave_axis(c: &mut Cpu, a: &Axis, vf3: [VuF32; 4], dot: &Dot, vf5: [VuF32; 4], q: VuF32) {
    vu0_scratch::set_vf(c, 3, XYZW, vec4(vf3));
    vu0_scratch::set_vf(c, 4, XYZW, vec4(dot.vf4));
    vu0_scratch::set_vf(c, 5, XYZW, vec4(vf5));
    // `dot4` wrote VF6.x = 1 over the axis.
    let [_, y, z, w] = a.axis;
    vu0_scratch::set_vf(c, 6, XYZW, vec4([VF0_W, y, z, w]));
    let [_, acc_y, acc_z] = a.cross_acc;
    vu0_scratch::set_acc(c, XYZ, vec4([dot.acc_x, acc_y, acc_z, VuF32::ZERO]));
    vu0_scratch::set_q(c, q);
}

/// Apply the rotation from one direction to another to the existing quaternion.
fn from_two_vectors(c: &mut Cpu, out: u32, from: Quad, to: Quad, gp: u32) -> ResultOf<Quad> {
    let a = rotation_axis(from, to);
    let length = Float(a.length.0);
    if length.eq_s(Float::ZERO) {
        leave_axis(c, &a, a.axis, &a.dot, a.to, a.length);
        return Ok(quad(a.axis));
    }
    let limit = Float(c.bus.read32(gp.wrapping_sub(CROSS_LIMIT_GP)));
    let (q, unit) = normalize(a.axis, a.length);
    let sine = if limit.lt(length) { limit } else { length };
    // The angle's dot product overwrites VF3..VF5 (the unit axis in VF5 included).
    let angle_dot = dot4(a.from, a.to);
    leave_axis(c, &a, a.from, &angle_dot, a.to, q);
    let dot = quad(angle_dot.vf4);
    let obtuse = Float(dot[0]).lt(Float::ZERO);
    c.g[V0] = halves(dot);
    c.f[12] = sine.0;
    gcall(c, ASIN, [])?;
    let asin = Float(c.f[0]);
    let angle = if obtuse {
        Float(c.bus.read32(gp.wrapping_sub(PI_GP))) - asin
    } else {
        asin
    };
    let half = angle * HALF;
    c.g[RA][0] = SIN_COS_RETURN;
    c.f[12] = half.0;
    ssx3_ee_rt::prof::enter(c, SIN_COS);
    let (sin, cos) = sin_cos(half);
    let rotation = [
        (sin * Float(unit[0].0)).0,
        (sin * Float(unit[1].0)).0,
        (sin * Float(unit[2].0)).0,
        cos.0,
    ];
    let original = read_quad(c, out);
    let (r, o) = (lanes(rotation), lanes(original));
    let p = quat_product(r, o);
    vu0_scratch::set_vf(c, 4, XYZW, vec4(r));
    vu0_scratch::set_vf(c, 5, XYZW, vec4(o));
    let [x, y, z] = p.cross;
    vu0_scratch::set_vf(c, 6, XYZ, vec4([x, y, z, VuF32::ZERO]));
    vu0_scratch::set_vf(c, 7, XYZW, vec4(p.lane_products));
    vu0_scratch::set_vf(c, 8, XYZW, vec4(p.product));
    vu0_scratch::set_acc(c, XYZW, vec4(p.acc));
    let product = quad(p.product);
    c.bus.write128(out, pack(product));
    Ok(product)
}

/// `Quat_FromTwoVectors(q, from, to)` with the two directions given by value (a typed caller
/// passes its rider's `ground_normal` instead of a pointer into the rider): rotates the
/// quaternion at `out` from `from` to `to` in place and returns what the old body left in `v0`
/// (the product, or the zero-length axis when nothing changed). `ra` is restored as the old
/// epilogue did.
pub fn quat_from_two_vectors_at(
    c: &mut Cpu,
    out: u32,
    from: Quad,
    to: Quad,
) -> Result<Quad, Unwound> {
    let gp = c.g[GP][0] as u32;
    let ra = c.g[RA][0];
    let value = from_two_vectors(c, out, from, to, gp)?;
    c.g[RA][0] = ra;
    Ok(value)
}

fn a_from_two_vectors(c: &mut Cpu) {
    let out = arg(c, 0);
    let (u, v) = (arg(c, 1), arg(c, 2));
    let from = read_quad(c, u);
    let to = read_quad(c, v);
    if let Ok(value) = quat_from_two_vectors_at(c, out, from, to) {
        c.g[V0] = halves(value);
        abi::ret(c);
    }
}

/// Mat4_ToPosQuat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_to_pos_quat(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031b748;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_to_pos_quat)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let out = ssx3_ee_rt::cpu::sx(x0);
        let matrix = x1;
        let (position, q, diagonal) = to_pos_quat(c, out as u32, matrix);
        leave_from_matrix(c, q, diagonal);
        c.g[V0] = [out, halves(position)[1]];
        c.g[V1] = halves(q);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Math_Det2x2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_det2(
    c: &mut Cpu,
    f0: u32,
    f1: u32,
    f2: u32,
    f3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031b088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_det2)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        c.f[15] = f3;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, f1, f2, f3]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.f[15] = f3;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let value = det2([
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
            ssx3_game_base::ps2f::FpuF32(f3),
        ]);
        abi::set_fret(c, value);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_b088, a_det2, "Math_Det2x2"),
    (0x0031_b098, a_det3, "Math_Det3x3"),
    (0x0031_b6c8, a_inverse, "Mat4_Inverse"),
    (0x0031_b748, a_to_pos_quat, "Mat4_ToPosQuat"),
    (0x0031_b7a8, a_from_matrix, "Quat_FromMatrix"),
    (0x0031_bb30, a_from_two_vectors, "Quat_FromTwoVectors"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{
        self, DATA, GAME_GP,
        fakes::{self, fall_back, hook},
    };
    use ssx3_ee_rt::vu0::{Src, Vu0, W, X, Y, Z};

    const GATE: u32 = DATA + 0x4d00;
    const MAGIC: u32 = 0x31b0_8831;
    const SEED: u32 = GATE + 4;
    const COUNT: u32 = GATE + 8;
    const STOP: u32 = GATE + 12;
    const ENTRY: u32 = GATE + 16;
    const CALLS: u32 = DATA + 0x8000;
    const RESULTS: u32 = DATA + 0xa000;
    const MATRIX: u32 = DATA + 0xb040;
    const OUT: u32 = MATRIX + 0x100;
    const RETURN: u32 = 0xdead_0320;

    /// `sp` as the journals record it: anywhere in the stack window below the fixture's `sp`, or
    /// at it, is one token (the old bodies open frames there; the typed ones keep nothing there).
    fn stack_token(sp: u64) -> u64 {
        if (difftest::SP - 0x4000..=difftest::SP).contains(&(sp as u32)) {
            difftest::SP as u64
        } else {
            sp
        }
    }

    fn journal(c: &mut Cpu) {
        let stop = c.bus.read32(STOP);
        if stop != 0 {
            assert_eq!(c.bus.read32(COUNT), stop);
            assert_eq!(c.pc, RETURN);
            // The old bodies leave their frame open; the typed ones have none.
            assert_eq!(stack_token(c.g[SP][0]), difftest::SP as u64);
        } else {
            assert_eq!(c.pc, difftest::RA);
            assert_eq!(c.g[SP][0], difftest::SP as u64);
        }
        let entry = c.bus.read32(ENTRY);
        c.bus.write128(RESULTS, abi::gpr128(c, V0));
        if !matches!(entry, 0x31bb30 | 0x31b7a8) {
            c.bus.write128(RESULTS + 16, abi::gpr128(c, V1));
        }
        if entry != 0x31bb30 {
            c.bus.write32(RESULTS + 32, c.f[0]);
            c.bus.write32(RESULTS + 36, c.fcr31);
        }
        c.bus.write64(RESULTS + 40, c.lo[0]);
        c.bus.write64(RESULTS + 48, c.hi[0]);
        for f in 13..20 {
            c.bus.write32(RESULTS + 0x80 + 4 * (f as u32 - 12), c.f[f]);
        }
        for r in 1..32 {
            let vf = c.vu0().vf(r);
            difftest::put_vec(c, RESULTS + 0x100 + 16 * r as u32, vf);
        }
        let acc = c.vu0().acc();
        difftest::put_vec(c, RESULTS + 0x100, acc);
        // The typed VU kernels (the inverse's scaling, the rotation) do not keep the MAC,
        // status and clip flags (16..=18).
        let typed_vu = matches!(entry, 0x31b6c8 | 0x31bb30);
        for i in (1..=23).chain([27]) {
            if typed_vu && (16..=18).contains(&i) {
                continue;
            }
            let value = c.vu0().read_ctrl(i);
            c.bus.write32(RESULTS + 0x300 + 4 * i, value);
        }
    }

    // Log the full incoming v0 before any fake has a chance to replace it.
    fn before_call(c: &mut Cpu, target: u32) -> u32 {
        assert_eq!(c.pc, target);
        let n = c.bus.read32(COUNT) + 1;
        c.bus.write32(COUNT, n);
        let at = CALLS + n * 0x40;
        c.bus.write32(at, target);
        c.bus.write64(at + 8, stack_token(c.g[SP][0]));
        for f in 12..20 {
            c.bus.write32(at + 16 + 4 * (f as u32 - 12), c.f[f]);
        }
        c.bus.write128(at + 48, abi::gpr128(c, V0));
        n
    }

    // Let the final callee keep the full incoming register on both normal
    // return and unwind. Other seeds run the real body or replace v0.
    macro_rules! observers {
        ($(($name:ident, $slot:ident, $gen:ident, $target:ident $(,)?)),+ $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    // Inverse reaches Det2 indirectly via the 4x4 helpers.
                    if $target == DET2 && c.bus.read32(ENTRY) != 0x31b098 {
                        return fall_back(c);
                    }
                    let n = before_call(c, $target);
                    let seed = c.bus.read32(SEED);
                    let last = matches!(($target, n), (DET2, 3) | (ADJOINT, 2) | (ASIN, 1));
                    let keep = last && seed & 8 != 0;
                    let saved = c.g[V0];
                    if c.bus.read32(STOP) == n {
                        if last && !keep {
                            c.g[V0] = [0xfeed_beef_2345_6789, 0x7654_3210_dead_cafe];
                        }
                        c.pc = RETURN;
                        return;
                    }
                    // The callee's port (the slot `arm` found), so that a replay runs it too.
                    fall_back(c);
                    if keep {
                        c.g[V0] = saved;
                    } else if $target == DETERMINANT || ($target == DET2 && n == 2) {
                        // Distinguish the penultimate result from entry and final v0.
                        c.g[V0] = [0xffff_ffff_8100_0040, 0x2345_6789_abcd_ef01];
                    } else if last && seed & 4 != 0 {
                        c.g[V0] = [0, 0xfedc_ba98_7654_3210];
                    }
                    if $target == DETERMINANT && seed % 8 == 4 {
                        c.f[0] = (-0.0f32).to_bits();
                    }
                    if $target == ADJOINT && !keep && seed % 2 == 1 {
                        c.g[V0][1] = 0x3546_cde0_0012_3456;
                    }
                }
            )+
            fn arm() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(s10::$slot)), $name);)+
                });
            }
        }
    }
    observers!(
        (det2_call, OVERRIDE_0031B088, f_0031b088__generated, DET2),
        (
            determinant_call,
            OVERRIDE_0031B178,
            f_0031b178__generated,
            DETERMINANT
        ),
        (
            adjoint_call,
            OVERRIDE_0031B310,
            f_0031b310__generated,
            ADJOINT
        ),
        (asin_call, OVERRIDE_0031C128, f_0031c128__generated, ASIN),
    );

    fn prepare(c: &mut Cpu, entry: u32, seed: u32, stop: u32) -> difftest::Rng {
        arm();
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(STOP, stop);
        c.bus.write32(COUNT, 0);
        // MAC is read-only. Seed it through an actual VU operation.
        c.vu0().mul(0b1111, 31, 30, Src::Vec(29));
        for i in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(i, r.next_u32());
        }
        r
    }

    fn number(r: &mut difftest::Rng) -> u32 {
        ((r.next_u32() as i32 as f32) / 536870912.0).to_bits()
    }

    fn arguments(c: &mut Cpu, r: &mut difftest::Rng, seed: u32) {
        for i in 12..20 {
            c.f[i] = if seed % 4 == 3 {
                r.next_u32()
            } else {
                number(r)
            };
        }
        c.bus.write32(difftest::SP, number(r));
    }

    // Both leaf tests keep all calls in the log. They have no callees
    // and hence no minimum call count.
    #[test]
    fn math_det2x2_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_det2(c);
                journal(c);
            },
            32,
            &|c, seed| {
                let mut r = prepare(c, 0x31b088, seed, 0);
                arguments(c, &mut r, seed);
                if seed == 0 {
                    c.f[12..16].copy_from_slice(&[0, 0x8000_0000, 1, 0xffff_ffff]);
                }
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    #[test]
    fn math_det3x3_boundary() {
        fakes::boundary(
            |c| {
                a_det3(c);
                journal(c);
            },
            48,
            &|c, seed| {
                let stop = match seed % 8 {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0,
                };
                let mut r = prepare(c, 0x31b098, seed, stop);
                arguments(c, &mut r, seed);
            },
        );
    }

    fn matrix(c: &mut Cpu, r: &mut difftest::Rng, seed: u32) {
        for i in 0..16 {
            c.bus.write32(MATRIX + 4 * i, number(r));
        }
        // Trace > 0, == 0, each dominant axis, and two- and three-way ties.
        let diag: [f32; 3] = match seed % 8 {
            0 => [1., 2., 1.],
            1 => [0., 0., 0.],
            2 => [1., -2., -3.],
            3 => [-2., 1., -3.],
            4 => [-2., -3., 1.],
            5 => [1., 1., -2.],
            6 => [-3., 1., 1.],
            _ => [-1., -1., -1.],
        };
        for (i, d) in diag.into_iter().enumerate() {
            c.bus.write32(MATRIX + 0x14 * i as u32, d.to_bits());
        }
    }

    #[test]
    fn mat4_inverse_boundary() {
        fakes::boundary(
            |c| {
                a_inverse(c);
                journal(c);
            },
            32,
            &|c, seed| {
                let stop = match seed % 8 {
                    1 => 1,
                    2 => 2,
                    _ => 0,
                };
                let mut r = prepare(c, 0x31b6c8, seed, stop);
                matrix(c, &mut r, seed);
                if seed % 8 == 0 {
                    c.bus.write128(MATRIX, 0);
                }
                c.g[A0][0] = 0x3344_5566_0000_0000 | MATRIX as u64;
            },
        );
    }

    /// The old body on a stack copy of the matrix (the typed core's scratch is on the stack
    /// too, so the callees' pointer arguments compare equal) and the value core, both reading
    /// and writing the matrix at `MATRIX`.
    #[test]
    fn mat4_inverse_value_boundary() {
        fakes::boundary_mapped(
            |c| {
                let rows: [Quad; 4] = std::array::from_fn(|r| read_quad(c, MATRIX + 16 * r as u32));
                if let Ok(out) = mat4_inverse_value(c, rows) {
                    for (r, row) in out.into_iter().enumerate() {
                        c.bus.write128(MATRIX + 16 * r as u32, pack(row));
                    }
                    c.pc = difftest::RA;
                }
            },
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4d34_5631, 0);
                for i in 0..16 {
                    c.bus.write32(MATRIX + 4 * i, number(&mut r));
                }
                // A zero first row: the saturated reciprocal of a zero determinant.
                if seed % 8 == 0 {
                    c.bus.write128(MATRIX, 0);
                }
                c.pc = 0x0031_b6c8;
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    #[test]
    fn mat4_to_pos_quat_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_to_pos_quat(c);
                journal(c);
            },
            48,
            &|c, seed| {
                let mut r = prepare(c, 0x31b748, seed, 0);
                matrix(c, &mut r, seed / 2);
                let out = match seed / 8 {
                    1 => MATRIX,
                    2 => MATRIX + 16,
                    3 => MATRIX + 32,
                    4 => MATRIX + 48,
                    _ => OUT,
                };
                c.g[A0][0] = 0xfedc_ba98_0000_0000 | out as u64;
                c.g[A1][0] = MATRIX as u64;
            },
            |_, call| {
                if call[0] == 0x0031_b7a8 {
                    fakes::Map::Drop(0)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    // An output overlapping m+0xc puts w on m[1][2] before x is read.
    // With nonpositive trace the largest diagonal minus the other two
    // is nonnegative. Adding one makes the zero-root guard unreachable.
    #[test]
    fn quat_from_matrix_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_from_matrix(c);
                journal(c);
            },
            64,
            &|c, seed| {
                let mut r = prepare(c, 0x31b7a8, seed, 0);
                matrix(c, &mut r, seed);
                let out = [
                    OUT,
                    MATRIX,
                    MATRIX + 4,
                    MATRIX + 8,
                    MATRIX + 12,
                    MATRIX + 16,
                    MATRIX + 32,
                    OUT,
                ][(seed / 8) as usize];
                c.g[A0][0] = 0xeefe_a1b2_0000_0000 | out as u64;
                c.g[A1][0] = MATRIX as u64;
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // Parallel and antiparallel, zero dot, both angle paths (including
    // w reversing the sign), below/equal/above the clamp, aliased q.
    #[test]
    fn quat_from_two_vectors_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_from_two_vectors(c);
                journal(c);
            },
            72,
            &|c, seed| {
                let case = seed % 12;
                let stop = match (seed / 12, case) {
                    (1 | 3, 2 | 3) => 1,
                    _ => 0,
                };
                let mut r = prepare(c, 0x31bb30, seed, stop);
                difftest::elf_image(c);
                let u: [f32; 4] = [1., 0., 0., if case == 5 || case == 6 { 1. } else { 0. }];
                let v: [f32; 4] = match case {
                    0 => u,
                    // Opposite directions with mixed signs of zero leave
                    // ACC.y = -0 while the cross product's y is +0.
                    1 if seed / 12 % 2 == 0 => [-1., 0., -0., 0.],
                    1 => [-1., 0., 0., 0.],
                    2 => [0.75, 0.5, 0., 0.],
                    3 => [-0.75, 0.5, 0., 0.],
                    4 => [0., 1., 0., 0.],
                    5 => [0.25, 0.125, 0., -1.],
                    6 => [-0.25, 0.125, 0., 1.],
                    7 => [0., 0.5, 0., 0.],
                    8 => [0., 2., 3., 4.],
                    _ => std::array::from_fn(|_| f32::from_bits(number(&mut r))),
                };
                if case == 7 {
                    c.bus.write32(GAME_GP - 0x2ed0, 0.5f32.to_bits());
                }
                if case == 8 {
                    c.bus.write32(GAME_GP - 0x2ed0, 0.25f32.to_bits());
                }
                if case == 3 && (seed == 3 || seed >= 60) {
                    // Exercise the remaining quadrants of the owned leaf.
                    let pi: f32 = if seed == 3 { 6.75 } else { -3.0 };
                    c.bus.write32(GAME_GP - 0x2ecc, pi.to_bits());
                }
                let from = if case == 11 {
                    std::array::from_fn(|_| number(&mut r))
                } else {
                    u.map(f32::to_bits)
                };
                difftest::put_vec(c, MATRIX, from);
                difftest::put_vec(c, MATRIX + 16, v.map(f32::to_bits));
                difftest::put_vec(c, OUT, std::array::from_fn(|_| number(&mut r)));
                let out = match (seed / 12) % 3 {
                    1 => MATRIX,
                    2 => MATRIX + 16,
                    _ => OUT,
                };
                c.g[A0][0] = out as u64;
                c.g[A1][0] = MATRIX as u64;
                c.g[A2][0] = (MATRIX + 16) as u64;
            },
            |_, call| {
                if call[0] == 0x0031_be50 {
                    // Keep the profiled angle and f13, omit the old scratch pointers.
                    let mut args = *call;
                    args[1..5].fill(0);
                    fakes::Map::As(args)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    /// The old macro block of the dot product (`dot4(a, b)`; `b = None` is `a` with itself).
    fn dot4_on_vu0(vu: &mut dyn Vu0, a: Quad, b: Option<Quad>) -> Quad {
        vu.set_vf(3, a);
        let rhs = if let Some(b) = b {
            vu.set_vf(5, b);
            5
        } else {
            3
        };
        vu.add(0b1000, 6, 0, Src::Bc(0, W));
        vu.mul(0b1111, 4, 3, Src::Vec(rhs));
        vu.adda(0b1000, 4, Src::Bc(4, Y));
        vu.madda(0b1000, 6, Src::Bc(4, Z));
        vu.madd(0b1000, 4, 6, Src::Bc(4, W));
        vu.vf(4)
    }

    /// The old macro blocks of `Quat_FromTwoVectors` up to the arcsine (the axis, its length,
    /// the unit axis and the angle's dot product), with the zero-length exit after the length.
    fn axis_on_vu0(vu: &mut dyn Vu0, from: Quad, to: Quad, exit: bool) -> (Quad, u32, Quad) {
        vu.set_vf(4, from);
        vu.set_vf(5, to);
        vu.opmula(4, 5);
        vu.opmsub(6, 5, 4);
        vu.sub(0b0001, 6, 6, Src::Vec(6));
        let axis = vu.vf(6);
        dot4_on_vu0(vu, axis, None);
        vu.sqrt(4, X);
        vu.waitq();
        let len = vu.read_ctrl(22);
        if exit {
            return (axis, len, [0; 4]);
        }
        vu.set_vf(3, [len; 4]);
        vu.div(0, W, 3, X);
        vu.set_vf(4, axis);
        vu.waitq();
        vu.mul(0b1111, 5, 4, Src::Q);
        let unit = vu.vf(5);
        dot4_on_vu0(vu, from, Some(to));
        (axis, len, unit)
    }

    /// The old macro block of the quaternion product.
    fn product_on_vu0(vu: &mut dyn Vu0, r: Quad, o: Quad) -> Quad {
        vu.set_vf(4, r);
        vu.set_vf(5, o);
        vu.mul(0b1111, 7, 4, Src::Vec(5));
        vu.opmula(4, 5);
        vu.opmsub(6, 5, 4);
        vu.mula(0b1110, 4, Src::Bc(5, W));
        vu.madda(0b1110, 5, Src::Bc(4, W));
        vu.suba(0b0001, 7, Src::Bc(7, X));
        vu.msuba(0b0001, 0, Src::Bc(7, Y));
        vu.msub(0b0001, 8, 0, Src::Bc(7, Z));
        vu.madd(0b1110, 8, 6, Src::Bc(0, W));
        vu.vf(8)
    }

    /// The old macro block of the inverse's scaling.
    fn scale_on_vu0(vu: &mut dyn Vu0, rows: [Quad; 4], factor: Quad) -> [Quad; 4] {
        vu.set_vf(3, factor);
        for (i, row) in rows.into_iter().enumerate() {
            vu.set_vf(4 + i, row);
        }
        for i in 0..4 {
            vu.mul(0b1111, 8 + i, 4 + i, Src::Bc(3, X));
        }
        std::array::from_fn(|i| vu.vf(8 + i))
    }

    /// VF0..VF31, ACC and Q.
    fn vu0_registers(c: &mut Cpu) -> (Vec<Quad>, Quad, u32) {
        let vf = (0..32).map(|r| c.vu0().vf(r)).collect();
        let acc = c.vu0().acc();
        let q = c.vu0().read_ctrl(22);
        (vf, acc, q)
    }

    /// Every register and ACC set to `filler`, Q to its first word.
    fn dirty(c: &mut Cpu, filler: Quad) {
        for r in 1..32 {
            c.vu0().set_vf(r, filler);
        }
        c.vu0().set_acc(filler);
        c.vu0().write_ctrl(22, filler[0]);
    }

    /// The VU float kernels against the old macro blocks on the VU0 model: the results and
    /// every VF register, ACC and Q they leave, over any bits, edge values and ordinary
    /// numbers (the MAC and status flags are not kept).
    #[test]
    fn vu_kernels_match_vu0() {
        let mut c = difftest::fresh();
        let mut r = difftest::Rng(0x31bb_3031);
        for n in 0..40_000u32 {
            let draw = |r: &mut difftest::Rng| -> Quad {
                std::array::from_fn(|_| match n % 4 {
                    0 => r.edge_f32(),
                    1 => r.next_u32(),
                    _ => r.f32(3.0),
                })
            };
            let (from, to, original) = (draw(&mut r), draw(&mut r), draw(&mut r));
            let rows: [Quad; 4] = std::array::from_fn(|_| draw(&mut r));
            let filler = draw(&mut r);
            let reciprocal = Float(draw(&mut r)[0]);
            let high = (u64::from(r.next_u32()) << 32) | u64::from(r.next_u32());
            let exit = n % 8 == 7;

            dirty(&mut c, filler);
            let (axis, len, unit) = axis_on_vu0(&mut *c.vu0(), from, to, exit);
            let want_axis = (axis, len, unit, vu0_registers(&mut c));
            dirty(&mut c, filler);
            let a = rotation_axis(from, to);
            let unit = if exit {
                leave_axis(&mut c, &a, a.axis, &a.dot, a.to, a.length);
                [0; 4]
            } else {
                let (q, unit) = normalize(a.axis, a.length);
                let d = dot4(a.from, a.to);
                leave_axis(&mut c, &a, a.from, &d, a.to, q);
                quad(unit)
            };
            let got_axis = (quad(a.axis), a.length.0, unit, vu0_registers(&mut c));
            assert_eq!(got_axis, want_axis, "axis {n}: {from:x?} {to:x?}");

            dirty(&mut c, filler);
            let product = product_on_vu0(&mut *c.vu0(), from, original);
            let want_product = (product, vu0_registers(&mut c));
            dirty(&mut c, filler);
            let (rv, ov) = (lanes(from), lanes(original));
            let p = quat_product(rv, ov);
            vu0_scratch::set_vf(&mut c, 4, XYZW, vec4(rv));
            vu0_scratch::set_vf(&mut c, 5, XYZW, vec4(ov));
            let [x, y, z] = p.cross;
            vu0_scratch::set_vf(&mut c, 6, XYZ, vec4([x, y, z, VuF32::ZERO]));
            vu0_scratch::set_vf(&mut c, 7, XYZW, vec4(p.lane_products));
            vu0_scratch::set_vf(&mut c, 8, XYZW, vec4(p.product));
            vu0_scratch::set_acc(&mut c, XYZW, vec4(p.acc));
            let got_product = (quad(p.product), vu0_registers(&mut c));
            assert_eq!(
                got_product, want_product,
                "product {n}: {from:x?} {original:x?}"
            );

            dirty(&mut c, filler);
            let factor = [
                reciprocal.0,
                (sx(reciprocal.0) >> 32) as u32,
                high as u32,
                (high >> 32) as u32,
            ];
            let scaled_rows = scale_on_vu0(&mut *c.vu0(), rows, factor);
            let want_scale = (scaled_rows, vu0_registers(&mut c));
            dirty(&mut c, filler);
            let got_scale = (
                scale_adjoint(&mut c, rows, reciprocal, high),
                vu0_registers(&mut c),
            );
            assert_eq!(
                got_scale, want_scale,
                "scale {n}: {rows:x?} {reciprocal:x?}"
            );
        }
    }
}
