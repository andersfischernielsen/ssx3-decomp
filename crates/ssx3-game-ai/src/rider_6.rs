//! `src/ai/control/handplantcontrol.cpp`, native (cluster n7, list `list-n7-ai-rider-6`):
//! `Rider_UpdateBounds` (`cRider_updateBoundBox`).
//!
//! The rider's position, axes and the box it fills (`bounds_min`, `bounds_max`, `bound_sphere`
//! with `w = 250`) go through the typed `Rider`; the optional centre argument is a caller's
//! vector in guest RAM. The corners the old body built through its stack round trips are Rust
//! values.
//!
//! Floats: the corner arithmetic is VU0 macro code (`vmulx`, `vadd`, `vsub`, all four lanes) and
//! goes through [`VuF32`] in the old instruction order; the compares with the box are FPU
//! compares ([`FpuF32`]) on the stored words, as in the old body.
//!
//! Not reproduced on purpose: cycle charges, the old frame (0xa0 bytes of stack temporaries),
//! VU0 register leftovers, FCC leftovers and scratch registers. The centre quadword is read from
//! RAM again for every corner, as the old body does (the box stores come first). Kernel
//! services: none; no callee.

use crate::abi::arg;
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_rider, with_rider};

/// Half extents along forward (150) and up (100); the side extent is 250 on the positive side
/// and 50 on the other; the `w` of the centre record is 250.
const FORWARD_EXTENT: VuF32 = VuF32(0x4316_0000);
const UP_EXTENT: VuF32 = VuF32(0x42c8_0000);
const SIDE_LONG: VuF32 = VuF32(0x437a_0000);
const SIDE_SHORT: VuF32 = VuF32(0x4248_0000);
const BOX_RADIUS_W: u32 = 0x437a_0000;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `vadd.xyzw` (`plus`) or `vsub.xyzw`.
fn vadd_sub(plus: bool, a: V4, b: V4) -> V4 {
    if plus {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
    } else {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
    }
}

/// The signs (forward, up, side: `true` adds) and the side extent of the seven corners after
/// the first (which adds all three, side 250).
const CORNERS: [([bool; 3], VuF32); 7] = [
    ([true, true, false], SIDE_SHORT),
    ([true, false, true], SIDE_LONG),
    ([true, false, false], SIDE_SHORT),
    ([false, true, true], SIDE_LONG),
    ([false, true, false], SIDE_SHORT),
    ([false, false, true], SIDE_LONG),
    ([false, false, false], SIDE_SHORT),
];

/// Grow the box to a corner: a lane below the minimum replaces it, one above the maximum
/// replaces that (`c.lt.s` on the words, minimum first for x, y, z, then the maximum).
fn grow(c: &mut Cpu, r: u32, corner: &V4) {
    with_rider(c, r, |x| {
        for (min, v) in x.bounds_min.iter_mut().zip(corner).take(3) {
            let v = FpuF32(v.0);
            if v.lt(FpuF32(min.to_bits())) {
                *min = f32::from_bits(v.0);
            }
        }
        for (max, v) in x.bounds_max.iter_mut().zip(corner).take(3) {
            let v = FpuF32(v.0);
            if FpuF32(max.to_bits()).lt(v) {
                *max = f32::from_bits(v.0);
            }
        }
    });
}

/// The centre vector: the caller's, or the rider's own position when none is given.
fn centre_quad(c: &mut Cpu, r: u32, centre: u32) -> V4 {
    if centre != 0 {
        rdq(c, centre)
    } else {
        lanes(read_rider(c, r, |x| x.position))
    }
}

/// `centre ± forward*150 ± up*100 ± side*side_extent`, added left to right.
fn corner(centre: V4, fwd: V4, up: V4, side: V4, signs: [bool; 3], extent: VuF32) -> V4 {
    let p = vadd_sub(signs[0], centre, vscale(fwd, FORWARD_EXTENT));
    let p = vadd_sub(signs[1], p, vscale(up, UP_EXTENT));
    vadd_sub(signs[2], p, vscale(side, extent))
}

/// `void Rider_UpdateBounds(Rider* r, const Vec4* centre)` (0x11e150): the world box
/// (`+0x400` min, `+0x410` max) of the volume centred on `centre` (the rider position `+0x110`
/// when null) spanned by forward (`+0x1b0`, 150 each way), up (`+0x1a0`, 100) and side
/// (`+0x1c0`, +250 / -50): both bounds start at the centre and grow to the eight corners; the
/// centre record (`+0x420`) is the centre with `w = 250`.
pub fn rider_update_bounds(c: &mut Cpu, r: u32, centre: u32) {
    let (fwd, side, up) = read_rider(c, r, |x| {
        (lanes(x.matrix[1]), lanes(x.matrix[2]), lanes(x.matrix[0]))
    });
    let q = centre_quad(c, r, centre);
    with_rider(c, r, |x| {
        x.bounds_min = floats(q);
        x.bounds_max = floats(q);
    });
    // The old body reads the centre again for every corner (after the box stores).
    let first = corner(
        centre_quad(c, r, centre),
        fwd,
        up,
        side,
        [true; 3],
        SIDE_LONG,
    );
    grow(c, r, &first);
    for (signs, extent) in CORNERS {
        let k = corner(centre_quad(c, r, centre), fwd, up, side, signs, extent);
        grow(c, r, &k);
    }
    let mut q = centre_quad(c, r, centre);
    q[3] = VuF32(BOX_RADIUS_W);
    with_rider(c, r, |x| x.bound_sphere = floats(q));
}

fn a_rider_update_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (r, centre) = (arg(c, 0), arg(c, 1));
    rider_update_bounds(c, r, centre);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_e150, a_rider_update_bounds, "Rider_UpdateBounds")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_ee_rt::cpu::sx;

    // Gate word `DATA+0x6570`, magic `0x5e07_0057`: this unit has no callee to fake, so the
    // gate is not needed; fixtures live in `DATA+0x10000..0x40000`.
    /// The rider's position, up, forward and side vectors.
    const R_POS: u32 = 0x110;
    const R_UP: u32 = 0x1a0;
    const R_FORWARD: u32 = 0x1b0;
    const R_SIDE: u32 = 0x1c0;
    const RIDER: u32 = DATA + 0x31000;
    const CENTRE: u32 = DATA + 0x32000;

    fn put_quad(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s00::f_0011e150__generated(c);
    }

    fn new(c: &mut Cpu) {
        a_rider_update_bounds(c);
    }

    /// A random vector: mostly in `[-range, range)`, now and then an edge float (zero, minus
    /// zero, denormal, huge, NaN, infinity) in a lane, so the compares see the odd values.
    fn vec4(r: &mut Rng, range: f32, edge: bool) -> [u32; 4] {
        let mut q = [r.f32(range), r.f32(range), r.f32(range), r.f32(range)];
        if edge {
            let i = (r.next_u32() % 4) as usize;
            q[i] = r.edge_f32();
        }
        q
    }

    /// `Rider_UpdateBounds`. By seed: the centre argument null (the rider position is used;
    /// 1 in 3) or a pointer (unaligned low bits now and then: `lq` ignores them); unit-sized
    /// or large (500) axis vectors, so the corners fall inside the box built so far (no store)
    /// or outside it (every minimum and maximum store, in each corner); a stale box in the
    /// rider (overwritten); an edge float in the centre, an axis or the stale box for 1 in 5
    /// (NaN compares: no store). Branches: every `lt` both ways, every sign pattern. Not
    /// reachable: none.
    #[test]
    fn rider_update_bounds_boundary() {
        fakes::boundary_mapped(
            old,
            new,
            600,
            &|c, seed| {
                c.pc = 0x0011_e150;
                let mut r = fakes::machine(c, seed, 0x5e07_0057_0000 ^ 0x11e150, 0);
                elf_image(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                let edge = seed % 5 == 0;
                let range = if seed % 2 == 0 { 1.0 } else { 500.0 };
                for off in (0..0x440).step_by(16) {
                    let q = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                    put_quad(c, RIDER + off, q);
                }
                for off in [R_UP, R_FORWARD, R_SIDE] {
                    let q = vec4(&mut r, range, edge);
                    put_quad(c, RIDER + off, q);
                }
                let own = vec4(&mut r, 100.0, edge);
                put_quad(c, RIDER + R_POS, own);
                let other = vec4(&mut r, 100.0, edge);
                put_quad(c, CENTRE, other);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = if seed % 3 == 0 {
                    0
                } else {
                    sx(CENTRE + (seed % 7 == 0) as u32 * 4)
                };
            },
            fakes::kernel_map,
            &[],
        );
    }
}
