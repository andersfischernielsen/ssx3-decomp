//! PS2 floating point for replacements, bit-exact with the hardware: no
//! infinities or NaNs, denormals flushed, results truncated toward zero.
//! Uses the same functions as the VU/FPU models (`ssx3_ee_rt::float`).

use ssx3_ee_rt::float::{self, value};
use ssx3_ee_rt::guest_struct::GuestField;

/// A VU0/VU1 FMAC float (macro-mode COP2 arithmetic). Operators and the
/// `madd`/`msub` helpers round exactly like the corresponding VU instruction,
/// so expressions must keep the game's operation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct VuF32(pub u32);

impl VuF32 {
    pub const ZERO: VuF32 = VuF32(0);
    pub const ONE: VuF32 = VuF32(0x3f80_0000);

    pub fn from_f32(x: f32) -> VuF32 {
        VuF32(x.to_bits())
    }
    pub fn to_f32(self) -> f32 {
        f32::from_bits(self.0)
    }
    /// `acc + a * b` as one MADD (product rounded, then the sum).
    #[inline]
    pub fn madd(acc: VuF32, a: VuF32, b: VuF32) -> VuF32 {
        VuF32(value::madd(acc.0, a.0, b.0))
    }
    /// `acc - a * b` as one MSUB.
    #[inline]
    pub fn msub(acc: VuF32, a: VuF32, b: VuF32) -> VuF32 {
        VuF32(value::msub(acc.0, a.0, b.0))
    }
    /// `a / b` as DIV (the value that lands in Q).
    #[inline]
    // PS2 division has its own rounding; it is not `std::ops::Div`.
    #[allow(clippy::should_implement_trait)]
    pub fn div(a: VuF32, b: VuF32) -> VuF32 {
        VuF32(float::div(a.0, b.0).value)
    }
    /// `sqrt(b)` as SQRT (the value that lands in Q).
    #[inline]
    pub fn sqrt(b: VuF32) -> VuF32 {
        VuF32(float::sqrt(b.0).value)
    }
    /// `a / sqrt(b)` as RSQRT (the value that lands in Q).
    #[inline]
    pub fn rsqrt(a: VuF32, b: VuF32) -> VuF32 {
        VuF32(float::rsqrt(a.0, b.0).value)
    }
}

/// `a + b` on four lanes. Needs the default FPU mode (see [`value`]).
#[inline(always)]
pub fn add4(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    value::add4(a.map(|x| x.0), b.map(|x| x.0)).map(VuF32)
}

/// `a - b` on four lanes. Needs the default FPU mode (see [`value`]).
#[inline(always)]
pub fn sub4(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    value::sub4(a.map(|x| x.0), b.map(|x| x.0)).map(VuF32)
}

/// `a * b` on four lanes. Needs the default FPU mode (see [`value`]).
#[inline(always)]
pub fn mul4(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    value::mul4(a.map(|x| x.0), b.map(|x| x.0)).map(VuF32)
}

/// [`VuF32::madd`] on four lanes. Needs the default FPU mode (see [`value`]).
#[inline(always)]
pub fn madd4(acc: [VuF32; 4], a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    value::madd4(acc.map(|x| x.0), a.map(|x| x.0), b.map(|x| x.0)).map(VuF32)
}

/// [`VuF32::msub`] on four lanes. Needs the default FPU mode (see [`value`]).
#[inline(always)]
pub fn msub4(acc: [VuF32; 4], a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    value::msub4(acc.map(|x| x.0), a.map(|x| x.0), b.map(|x| x.0)).map(VuF32)
}

/// The rows of a matrix weighted by the lanes of `v`: `rows[0] * v.x + rows[1] * v.y + rows[2] *
/// v.z + rows[3] * v.w`, summed in that order. `rows` applied to a vector, and one row of a matrix
/// product.
#[inline(always)]
pub fn combine_rows(rows: &[[VuF32; 4]; 4], v: [VuF32; 4]) -> [VuF32; 4] {
    let acc = mul4(rows[0], [v[0]; 4]);
    let acc = madd4(acc, rows[1], [v[1]; 4]);
    let acc = madd4(acc, rows[2], [v[2]; 4]);
    madd4(acc, rows[3], [v[3]; 4])
}

impl std::ops::Add for VuF32 {
    type Output = VuF32;
    #[inline]
    fn add(self, b: VuF32) -> VuF32 {
        VuF32(value::add(self.0, b.0))
    }
}
impl std::ops::Sub for VuF32 {
    type Output = VuF32;
    #[inline]
    fn sub(self, b: VuF32) -> VuF32 {
        VuF32(value::sub(self.0, b.0))
    }
}
impl std::ops::Mul for VuF32 {
    type Output = VuF32;
    #[inline]
    fn mul(self, b: VuF32) -> VuF32 {
        VuF32(value::mul(self.0, b.0))
    }
}

/// An FPU (COP1) single: same number format and truncating arithmetic as
/// the VU, but `madd`/`msub` round twice (product, then sum) and compares use
/// the PS2 total order ([`FpuF32::key`]). Matches `ssx3_ee_rt::fpu`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FpuF32(pub u32);

/// A guest struct's float field, bit for bit.
impl GuestField for FpuF32 {
    const SIZE: usize = 4;
    fn from_le(b: &[u8]) -> Self {
        FpuF32(<u32 as GuestField>::from_le(b))
    }
    fn to_le(&self, out: &mut [u8]) {
        GuestField::to_le(&self.0, out);
    }
}

impl FpuF32 {
    pub const ZERO: FpuF32 = FpuF32(0);
    pub const ONE: FpuF32 = FpuF32(0x3f80_0000);

    pub fn from_f32(x: f32) -> FpuF32 {
        FpuF32(x.to_bits())
    }
    pub fn to_f32(self) -> f32 {
        f32::from_bits(self.0)
    }
    /// `div.s`.
    #[inline]
    // PS2 division has its own rounding; it is not `std::ops::Div`.
    #[allow(clippy::should_implement_trait)]
    pub fn div(self, b: FpuF32) -> FpuF32 {
        FpuF32(float::div(self.0, b.0).value)
    }
    /// `sqrt.s`.
    #[inline]
    pub fn sqrt(self) -> FpuF32 {
        FpuF32(float::sqrt(self.0).value)
    }
    /// `rsqrt.s`: `self / sqrt(b)`.
    #[inline]
    pub fn rsqrt(self, b: FpuF32) -> FpuF32 {
        FpuF32(float::rsqrt(self.0, b.0).value)
    }
    /// `abs.s` (bit operation).
    #[inline]
    pub fn abs(self) -> FpuF32 {
        FpuF32(self.0 & 0x7fff_ffff)
    }
    /// `max.s` / `min.s`.
    #[inline]
    pub fn max(self, b: FpuF32) -> FpuF32 {
        FpuF32(float::max(self.0, b.0))
    }
    #[inline]
    pub fn min(self, b: FpuF32) -> FpuF32 {
        FpuF32(float::min(self.0, b.0))
    }
    /// `madd.s`: `acc + a * b`, the product rounded first.
    #[inline]
    pub fn madd(acc: FpuF32, a: FpuF32, b: FpuF32) -> FpuF32 {
        acc + a * b
    }
    /// `msub.s`: `acc - a * b`, the product rounded first.
    #[inline]
    pub fn msub(acc: FpuF32, a: FpuF32, b: FpuF32) -> FpuF32 {
        acc - a * b
    }
    /// `cvt.w.s`: truncate toward zero, saturating.
    #[inline]
    pub fn to_i32(self) -> i32 {
        float::to_fixed(self.0, 0) as i32
    }
    /// `cvt.s.w`.
    #[inline]
    pub fn from_i32(v: i32) -> FpuF32 {
        FpuF32(float::from_fixed(v, 0))
    }
    /// The total order `c.eq/lt/le.s` compare by: sign-magnitude as an
    /// integer, denormals as zero.
    #[inline]
    pub fn key(self) -> i32 {
        let x = if self.0 & 0x7f80_0000 == 0 {
            self.0 & 0x8000_0000
        } else {
            self.0
        };
        let m = (x & 0x7fff_ffff) as i32;
        if x & 0x8000_0000 != 0 { -m } else { m }
    }
    /// `c.lt.s`.
    #[inline]
    pub fn lt(self, b: FpuF32) -> bool {
        self.key() < b.key()
    }
    /// `c.le.s`.
    #[inline]
    pub fn le(self, b: FpuF32) -> bool {
        self.key() <= b.key()
    }
    /// `c.eq.s`.
    #[inline]
    pub fn eq_s(self, b: FpuF32) -> bool {
        self.key() == b.key()
    }
}

impl std::ops::Add for FpuF32 {
    type Output = FpuF32;
    #[inline]
    fn add(self, b: FpuF32) -> FpuF32 {
        FpuF32(value::add(self.0, b.0))
    }
}
impl std::ops::Sub for FpuF32 {
    type Output = FpuF32;
    #[inline]
    fn sub(self, b: FpuF32) -> FpuF32 {
        FpuF32(value::sub(self.0, b.0))
    }
}
impl std::ops::Mul for FpuF32 {
    type Output = FpuF32;
    #[inline]
    fn mul(self, b: FpuF32) -> FpuF32 {
        FpuF32(value::mul(self.0, b.0))
    }
}
impl std::ops::Neg for FpuF32 {
    type Output = FpuF32;
    /// `neg.s` (bit operation).
    #[inline]
    fn neg(self) -> FpuF32 {
        FpuF32(self.0 ^ 0x8000_0000)
    }
}

/// Four VU lanes (x, y, z, w), as stored in a quadword.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Vec4 {
    pub x: VuF32,
    pub y: VuF32,
    pub z: VuF32,
    pub w: VuF32,
}

impl Vec4 {
    pub fn from_bits(q: u128) -> Vec4 {
        Vec4 {
            x: VuF32(q as u32),
            y: VuF32((q >> 32) as u32),
            z: VuF32((q >> 64) as u32),
            w: VuF32((q >> 96) as u32),
        }
    }
    pub fn to_bits(self) -> u128 {
        (self.x.0 as u128)
            | (self.y.0 as u128) << 32
            | (self.z.0 as u128) << 64
            | (self.w.0 as u128) << 96
    }

    /// The lanes of a typed-state vector field.
    pub fn from_f32s(v: [f32; 4]) -> Vec4 {
        let [x, y, z, w] = lanes(v);
        Vec4 { x, y, z, w }
    }
    /// The lanes as a typed-state vector field.
    pub fn to_f32s(self) -> [f32; 4] {
        floats([self.x, self.y, self.z, self.w])
    }
}

/// A typed-state vector field (`[f32; 4]`) as VU lanes, bit for bit.
pub fn lanes(v: [f32; 4]) -> [VuF32; 4] {
    v.map(VuF32::from_f32)
}

/// VU lanes as a typed-state vector field, bit for bit.
pub fn floats(v: [VuF32; 4]) -> [f32; 4] {
    v.map(VuF32::to_f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `x - x` is +0 for every input (the matrix code relies on it to clear w).
    #[test]
    fn self_sub_is_plus_zero() {
        let mut s = 0x1234_5678u32;
        for _ in 0..200_000 {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            assert_eq!((VuF32(s) - VuF32(s)).0, 0, "{s:#x}");
        }
    }

    /// Any bits, and matrices of ordinary size with a word at an edge of the format.
    #[test]
    fn combine_rows_is_the_sum_lane_by_lane() {
        let mut s = 0x9e37_79b9u32;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        };
        let edges = [
            0,
            0x8000_0000,
            1,
            0x007f_ffff,
            0x0080_0000,
            0x7f7f_ffff,
            0xffff_ffff,
        ];
        for i in 0..200_000 {
            let mut m = [[VuF32::ZERO; 4]; 5];
            for lane in m.iter_mut().flatten() {
                let bits = next();
                let ordinary = (bits & 0x83ff_ffff) + 0x3c00_0000;
                *lane = VuF32(if i % 2 == 0 { bits } else { ordinary });
            }
            m[next() as usize % 5][next() as usize % 4] = VuF32(edges[next() as usize % 7]);
            let [a, b, c, d, v] = m;
            let sum = |l: usize| {
                let acc = VuF32::madd(a[l] * v[0], b[l], v[1]);
                VuF32::madd(VuF32::madd(acc, c[l], v[2]), d[l], v[3])
            };
            assert_eq!(
                combine_rows(&[a, b, c, d], v),
                [0, 1, 2, 3].map(sum),
                "{m:x?}"
            );
        }
    }
}

/// VU0 registers a replacement leaves behind. Callers don't use them, but a
/// later function may spill a VF register to its stack frame, so to keep RAM
/// byte-identical a replacement of VU0 code writes the final values of the
/// registers the original used as scratch (only the lanes it wrote).
pub mod vu0_scratch {
    use super::Vec4;
    use ssx3_ee_rt::Cpu;

    /// Lane mask in the VU `dest` order: x = 8, y = 4, z = 2, w = 1.
    pub fn set_vf(c: &mut Cpu, reg: usize, dest: u8, v: Vec4) {
        let mut cur = c.bus.plat.vf(reg);
        let new = [v.x.0, v.y.0, v.z.0, v.w.0];
        for (l, lane) in cur.iter_mut().enumerate() {
            if dest & (8 >> l) != 0 {
                *lane = new[l];
            }
        }
        c.bus.plat.set_vf(reg, cur);
    }

    /// The accumulator ACC (only the lanes in `dest` are written).
    pub fn set_acc(c: &mut Cpu, dest: u8, v: Vec4) {
        let mut cur = c.bus.plat.acc();
        let new = [v.x.0, v.y.0, v.z.0, v.w.0];
        for (l, lane) in cur.iter_mut().enumerate() {
            if dest & (8 >> l) != 0 {
                *lane = new[l];
            }
        }
        c.bus.plat.set_acc(cur);
    }

    /// The Q register (VI22).
    pub fn set_q(c: &mut Cpu, q: super::VuF32) {
        c.bus.plat.write_ctrl(22, q.0);
    }

    /// VF register `reg` as a caller left it (an input the function did not compute itself).
    pub fn vf(c: &Cpu, reg: usize) -> Vec4 {
        let [x, y, z, w] = c.bus.plat.vf(reg).map(super::VuF32);
        Vec4 { x, y, z, w }
    }

    /// The accumulator ACC as a caller left it.
    pub fn acc(c: &Cpu) -> Vec4 {
        let [x, y, z, w] = c.bus.plat.acc().map(super::VuF32);
        Vec4 { x, y, z, w }
    }

    /// An integer or control register as plain storage: VI0..VI15, status (16), MAC (17), clip
    /// (18), R (20), I (21), Q (22). Not for the registers whose writes act on the hardware
    /// (FBRST, CMSAR0/1, VPU-STAT and TPC are `libdev`'s).
    pub fn vi(c: &mut Cpu, reg: u32) -> u32 {
        c.bus.plat.read_ctrl(reg)
    }

    /// See [`vi`].
    pub fn set_vi(c: &mut Cpu, reg: u32, v: u32) {
        c.bus.plat.write_ctrl(reg, v);
    }
}
