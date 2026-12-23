//! VU0 macro-mode arithmetic as the game's draw functions use it, typed:
//! each helper is the instruction sequence the compiled code runs, with the
//! PS2 float model of `ssx3_ee_rt::float`, so the results are bit-identical
//! to the generated code's.

use ssx3_ee_rt::float::{self, value};

pub type V = [u32; 4];
pub type M = [V; 4];

pub const ONE: u32 = 0x3f80_0000;

pub fn mul(a: &V, b: &V) -> V {
    value::mul4(*a, *b)
}

pub fn madd(acc: &V, a: &V, b: &V) -> V {
    value::madd4(*acc, *a, *b)
}

pub fn add(a: &V, b: &V) -> V {
    value::add4(*a, *b)
}

pub fn sub(a: &V, b: &V) -> V {
    value::sub4(*a, *b)
}

/// A lane broadcast (`.x` .. `.w`).
pub fn bc(v: &V, l: usize) -> V {
    [v[l]; 4]
}

/// `v` through `m` (`vmulax / vmadday / vmaddaz / vmaddw`):
/// `m0·v.x + m1·v.y + m2·v.z + m3·v.w`.
pub fn xform(m: &M, v: &V) -> V {
    let acc = mul(&m[0], &bc(v, 0));
    let acc = madd(&acc, &m[1], &bc(v, 1));
    let acc = madd(&acc, &m[2], &bc(v, 2));
    madd(&acc, &m[3], &bc(v, 3))
}

/// Each row of `b` through `a` (the row-vector product `b · a`).
pub fn mul_m(a: &M, b: &M) -> M {
    std::array::from_fn(|i| xform(a, &b[i]))
}

/// Row `r` of `m` times lane `r` of `s` (`vmulx / y / z / w`).
pub fn scale_rows(m: &M, s: &V) -> M {
    std::array::from_fn(|r| mul(&m[r], &bc(s, r)))
}

/// `v · rsqrt(v·v)` as the compiled code normalises (vf0 = (0, 0, 0, 1)):
/// `vaddw.x vf6, vf0, vf0w` (1.0), `vmul t = v·v`, `vaddaxy`, `vmaddaz`,
/// `vmaddw` (x lane), `vrsqrt Q = vf0w / sqrt(t.x)`, `vmulq`.
pub fn normalize4(v: &V) -> V {
    let vf0: V = [0, 0, 0, ONE];
    let vf6 = add(&vf0, &bc(&vf0, 3));
    let t = mul(v, v);
    let acc = add(&t, &bc(&t, 1));
    let acc = madd(&acc, &vf6, &bc(&t, 2));
    let d = madd(&acc, &vf6, &bc(&t, 3));
    let q = float::rsqrt(ONE, d[0]).value;
    mul(v, &[q; 4])
}

pub fn max(a: u32, b: u32) -> u32 {
    float::max(a, b)
}

pub fn min(a: u32, b: u32) -> u32 {
    float::min(a, b)
}

/// `vftoi0` of one lane.
pub fn ftoi0(a: u32) -> u32 {
    float::to_fixed(a, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each lane has its own value, and each row of the matrix its own part in it.
    #[test]
    fn lanes_and_signs() {
        let v = |x: [f32; 4]| x.map(f32::to_bits);
        let m = [
            v([1.0, 2.0, 3.0, 4.0]),
            v([10.0, 20.0, 30.0, 40.0]),
            v([100.0, 200.0, 300.0, 400.0]),
            v([4000.0, 3000.0, 2000.0, 1000.0]),
        ];
        let p = xform(&m, &v([2.0, 3.0, 5.0, -1.0]));
        assert_eq!(p, v([-3468.0, -1936.0, -404.0, 1128.0]));
        let d = v([1.0, 2.0, 3.0, 4.0]);
        assert_eq!(sub(&p, &d), v([-3469.0, -1938.0, -407.0, 1124.0]));
        assert_eq!(add(&p, &d), v([-3467.0, -1934.0, -401.0, 1132.0]));
    }
}
