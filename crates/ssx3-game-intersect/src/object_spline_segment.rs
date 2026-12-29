//! `object_spline_segment`: the cubic segment of a level path (`cSplineSegment::getPos`,
//! `func_00345048` in the peak3project C++) and the path's evaluator, typed
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-spline-segment`; typed state: area
//! `ob`, list O3-4).
//!
//! Two forms:
//!
//! - [`spline_eval_segment`] is `cSpline::getPos` as a value (decision 5-4): the cursor's walk to
//!   the key that holds the distance (`object_call_helpers::walk_path`, the cursor written typed)
//!   and the key's segment at the wrapped distance, answered as a [`SplinePoint`]. The typed
//!   callers (the spline modifier's and the multi-spline modifier's updates) store the point into
//!   their typed parts themselves.
//! - `SplineModifier_EvalSegment(key, t, pos, vel, acc)` (0x345048) is the by-address entry: it
//!   writes the three out pointers, in the old order. An out pointer that is a field of a live
//!   typed part (a spline modifier's `pos`/`dir`/`ddir` at `+0xa0`/`+0xb0`/`+0xc0`, a multi node's
//!   at `+0x00`/`+0x10`/`+0x20`) is written through the part; any other pointer is written raw.
//!
//! The key (`sDebCurve`, a `tSplineSegmentRecord` of the world data: stays guest) holds its 4x4
//! basis at `+0x10` (four rows of a quadword), the cubic's coefficients `c0..c3` at `+0x50` and
//! the segment's start `t0` at `+0x84`. With `t' = t - t0` the parameter and its derivative are
//! (PS2 FPU floats, every operation rounded separately, in this order)
//!
//! ```text
//! u  = ((c0 * t' + c1) * t' + c2) * t' + c3
//! du = (c0 * (t' * 3) + (c1 + c1)) * t' + c2
//! ```
//!
//! and three input vectors are mapped through the basis (`basis * v`: the rows weighted by the
//! lanes of `v`, per lane `((r0 * v.x + r1 * v.y) + r2 * v.z) + r3 * v.w` with the VU0 `mula`,
//! `madda`, `madda`, `madd` roundings): the acceleration input `(u * 6, 2, 0, 0)`, scaled by
//! `du` lane by lane (`mul` by the broadcast of `du`), the position input `(u^3, u^2, u, 1)` and
//! the velocity input `(3 * u^2, 2 * u, 1, 0)`, with `u^3 = (u * u) * u`. The point is `pos` the
//! position, `dir` the velocity and `ddir` the acceleration.
//!
//! The entry keeps the old order of guest reads and stores, because its three output quadwords
//! are caller memory and may alias the key: the segment words are read first (`t0`, `c0`, `c1`,
//! `c2`, `c3`), then the acceleration is stored (`acc`), the basis is read again and the position
//! stored (`pos`), the basis is read once more and the velocity stored (`vel`). Every product
//! therefore sees the basis words the earlier stores left, and when two outputs are the same
//! quadword the later one wins. Quadword accesses ignore the low four address bits (`lqc2`,
//! `sq`), so outputs and basis rows meet on their aligned quads whatever the pointers' low bits;
//! the segment words are plain word reads at `key + off`. The pointer arguments are their low
//! words (the old body reads `a0`..`a3` as `u32`). The value form stores nothing, so it reads the
//! basis once: its outputs are typed parts, never level data.
//!
//! VU0 state: the old body does its matrix math in VU0 registers and leaves what it wrote: VF3
//! (`qmtc2` of the whole 128-bit `a0`: `du` sign-extended into the low doubleword and the upper
//! doubleword of the caller's `a0` unchanged, i.e. `(du, sign, a0.hi_lo, a0.hi_hi)`), VF4..VF7
//! the basis rows as the last product read them, VF8 the velocity input, VF12 the velocity and
//! the accumulator (all four lanes) the partial sum of the last product before its last term
//! (`madd` does not write it). Q, I, R, P, the clip flags and the VI registers are never
//! written, and the other VF registers it used (VF4 and VF5 held the acceleration for a moment)
//! end overwritten by the last product's row loads. The math runs on typed values and never
//! reads these registers; [`leave_vu0`] publishes the final values where a register-level
//! reader might still look (no such reader is proven absent; the callers' boundary tests compare
//! them). Both forms publish them; the upper doubleword of `a0` for VF3's upper lanes is the
//! machine's when the value form runs (the register the old chain left untouched up to the
//! `qmtc2`).
//!
//! Not reproduced on purpose: the 93 cycle charge; the 0x50-byte stack frame (the three input
//! vectors and the products copied through it, never read again; an output pointer into the
//! callee's own frame below `sp` is not supported, no caller can pass one); the scratch the old
//! body leaves behind a void function (`v0` the whole velocity quadword, `v1` the basis, `at`,
//! `a0` the sign-extended `du`, `f0`..`f10` and `f12`, the stack words); the VU0 MAC and status
//! flags (the old macro ops set both; the VU interface cannot set the MAC flags, and the only
//! readers in the game are the three VU0 context savers, `0x31a308`, `0x3c0858` and `0x3fe838`,
//! which store them for a restore; the other matrix bodies of this crate leave them out the same
//! way) and the VU0 pipeline bookkeeping behind them.

use crate::abi::{arg, farg, ret};
use crate::object_call_helpers::walk_path;
use crate::object_matrices::mat_mul_acc;
use crate::ps2f::{FpuF32, Vec4, VuF32, floats, vu0_scratch};
use crate::transform_modifiers::{
    MultiNodePath, SplineModifier, SplinePoint, with_node_path, with_spline_modifier,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest layout. -----------------------------------------------------------------------------

/// The key: the basis rows, the four coefficient words and the segment's start.
const KEY_BASIS: u32 = 0x10;
const KEY_COEF: u32 = 0x50;
const KEY_T0: u32 = 0x84;

/// The literals the old body builds with `lui` / `mtc1`: 2.0, 3.0 and 6.0.
const TWO: FpuF32 = FpuF32(0x4000_0000);
const THREE: FpuF32 = FpuF32(0x4040_0000);
const SIX: FpuF32 = FpuF32(0x40c0_0000);

/// A vector field of a typed part.
type SplineField = fn(&mut SplineModifier) -> &mut [f32; 4];
type NodeField = fn(&mut MultiNodePath) -> &mut [f32; 4];

/// The out pointers the typed parts own: a spline modifier's `pos`, `dir`, `ddir` and a multi
/// node's, by their offset in the part.
const SPLINE_FIELDS: [(u32, SplineField); 3] = [
    (0xa0, |m| &mut m.pos),
    (0xb0, |m| &mut m.dir),
    (0xc0, |m| &mut m.ddir),
];
const NODE_FIELDS: [(u32, NodeField); 3] = [
    (0x00, |p| &mut p.pos),
    (0x10, |p| &mut p.dir),
    (0x20, |p| &mut p.ddir),
];

// --- Helpers. ----------------------------------------------------------------------------------

/// A float word as `lwc1` loads it.
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A quadword (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = Vec4::from_bits(c.bus.read128(a));
    [q.x, q.y, q.z, q.w]
}

/// Store the quadword `v` at `p` (`sq`: the low four address bits are ignored): into the field of
/// the live spline modifier or multi node path it is, else the guest bytes.
fn store_out(c: &mut Cpu, p: u32, v: V4) {
    let q = p & !15;
    for (off, field) in SPLINE_FIELDS {
        let part = q.wrapping_sub(off);
        if c.live_object::<SplineModifier>(part).is_some() {
            with_spline_modifier(c, part, |m| *field(m) = floats(v));
            return;
        }
    }
    for (off, field) in NODE_FIELDS {
        let part = q.wrapping_sub(off);
        if c.live_object::<MultiNodePath>(part).is_some() {
            with_node_path(c, part, |n| *field(n) = floats(v));
            return;
        }
    }
    c.bus.write128(q, vec4(v).to_bits());
}

/// The four rows of the matrix at `mat`.
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ]
}

fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// An FPU float as the VU lane the old body stored it into (the same bits).
fn lane(x: FpuF32) -> VuF32 {
    VuF32(x.0)
}

// --- The cubic. --------------------------------------------------------------------------------

/// The cubic at `t - t0`: the derivative and the three vectors the basis maps.
struct Segment {
    du: FpuF32,
    acc_in: V4,
    pos_in: V4,
    vel_in: V4,
}

/// Evaluate the cubic `coef = [c0, c1, c2, c3]` at `t - t0` (the floats of the module docs).
fn segment(t: FpuF32, t0: FpuF32, coef: [FpuF32; 4]) -> Segment {
    let [c0, c1, c2, c3] = coef;
    let t = t - t0;
    let u = ((c0 * t + c1) * t + c2) * t + c3;
    let du = (c0 * (t * THREE) + (c1 + c1)) * t + c2;
    let u2 = u * u;
    let u3 = u2 * u;
    Segment {
        du,
        acc_in: [lane(u * SIX), lane(TWO), VuF32::ZERO, VuF32::ZERO],
        pos_in: [lane(u3), lane(u2), lane(u), VuF32::ONE],
        vel_in: [lane(u2 * THREE), lane(u + u), VuF32::ONE, VuF32::ZERO],
    }
}

/// The key's segment words in the old order (`t0`, then `c0`..`c3`) and its cubic at `t`.
fn read_segment(c: &mut Cpu, key: u32, t: FpuF32) -> Segment {
    let t0 = rdf(c, key.wrapping_add(KEY_T0));
    let coef = [
        rdf(c, key.wrapping_add(KEY_COEF)),
        rdf(c, key.wrapping_add(KEY_COEF + 4)),
        rdf(c, key.wrapping_add(KEY_COEF + 8)),
        rdf(c, key.wrapping_add(KEY_COEF + 12)),
    ];
    segment(t, t0, coef)
}

// --- The VU0 registers the old body left. ------------------------------------------------------

/// What the last product left in the VU0 registers.
struct Leftovers {
    du: FpuF32,
    /// The upper doubleword of the caller's `a0` (VF3's upper lanes).
    a0_hi: u64,
    /// The basis rows as the velocity product read them.
    rows: [V4; 4],
    vel_in: V4,
    vel: V4,
    /// The accumulator after the velocity product's third term.
    acc: V4,
}

/// VF3 `(du, sign extension, a0.hi_lo, a0.hi_hi)`, VF4..VF7 the rows, VF8 the velocity input,
/// VF12 the velocity, ACC the partial sum.
fn leave_vu0(c: &mut Cpu, l: &Leftovers) {
    let wide = sx(l.du.0);
    let vf3 = Vec4 {
        x: VuF32(wide as u32),
        y: VuF32((wide >> 32) as u32),
        z: VuF32(l.a0_hi as u32),
        w: VuF32((l.a0_hi >> 32) as u32),
    };
    vu0_scratch::set_vf(c, 3, 0b1111, vf3);
    for (i, row) in l.rows.iter().enumerate() {
        vu0_scratch::set_vf(c, 4 + i, 0b1111, vec4(*row));
    }
    vu0_scratch::set_vf(c, 8, 0b1111, vec4(l.vel_in));
    vu0_scratch::set_vf(c, 12, 0b1111, vec4(l.vel));
    vu0_scratch::set_acc(c, 0b1111, vec4(l.acc));
}

// --- The value forms. --------------------------------------------------------------------------

/// The segment `key` at `t` as a value: the basis read once, the three products (`ddir` the
/// acceleration scaled by `du`, `pos`, `dir` the velocity) bit for bit as the entry stores them
/// when its outputs do not alias the key, and the VU0 leftovers published (`a0_hi`: VF3's upper
/// lanes).
pub(crate) fn segment_point(c: &mut Cpu, key: u32, t: FpuF32, a0_hi: u64) -> SplinePoint {
    let s = read_segment(c, key, t);
    let du = lane(s.du);
    let rows = rows_at(c, key.wrapping_add(KEY_BASIS));
    let (_, acc) = mat_mul_acc(rows, s.acc_in);
    let (_, pos) = mat_mul_acc(rows, s.pos_in);
    let (acc_sum, vel) = mat_mul_acc(rows, s.vel_in);
    leave_vu0(
        c,
        &Leftovers {
            du: s.du,
            a0_hi,
            rows,
            vel_in: s.vel_in,
            vel,
            acc: acc_sum,
        },
    );
    SplinePoint {
        pos: floats(pos),
        dir: floats(vel),
        ddir: floats(acc.map(|x| x * du)),
    }
}

/// `cSpline::getPos(distance)` as a value (decision 5-4): the cursor at `cursor` (a spline
/// modifier's `+0xd8`, a multi-spline modifier's `+0x48`) walks to the key that holds
/// `distance` wrapped into the path length (the cursor's key and index written through
/// `with_cursor`: typed when the cursor is live), and that key's segment is evaluated there.
/// A cyclic key chain halts the machine (as the entry does) and answers a zero point.
pub fn spline_eval_segment(c: &mut Cpu, cursor: u32, distance: f32) -> SplinePoint {
    // VF3's upper lanes: the old chain hands `a0`'s upper doubleword through untouched.
    let a0_hi = c.g[A0][1];
    match walk_path(c, cursor, FpuF32(distance.to_bits())) {
        Ok((t, key)) => segment_point(c, key, t, a0_hi),
        Err(_) => SplinePoint::default(),
    }
}

// --- SplineModifier_EvalSegment. ---------------------------------------------------------------

/// `void SplineModifier_EvalSegment(sDebCurve* key, float t, sDebVec4* pos, sDebVec4* vel,
/// sDebVec4* acc)` (0x345048): the cubic segment `key` at `t` (`f12`): `*acc` the basis times
/// `(6u, 2, 0, 0)` scaled by `du`, `*pos` the basis times `(u^3, u^2, u, 1)`, `*vel` the basis
/// times `(3u^2, 2u, 1, 0)`, stored in that order with the basis read again before each product
/// (an output that is a live part's field is stored through the part). `a0_hi` is the upper
/// doubleword of the caller's `a0`, which the old body's `qmtc2` copies into VF3's upper lanes
/// (a register-level caller passes `c.g[A0][1]`).
pub fn spline_modifier_eval_segment(
    c: &mut Cpu,
    key: u32,
    t: FpuF32,
    pos: u32,
    vel: u32,
    acc: u32,
    a0_hi: u64,
) {
    let s = read_segment(c, key, t);
    let basis = key.wrapping_add(KEY_BASIS);
    let du = lane(s.du);

    let rows = rows_at(c, basis);
    let (_, product) = mat_mul_acc(rows, s.acc_in);
    store_out(c, acc, product.map(|x| x * du));

    let rows = rows_at(c, basis);
    let (_, product) = mat_mul_acc(rows, s.pos_in);
    store_out(c, pos, product);

    let rows = rows_at(c, basis);
    let (acc_sum, product) = mat_mul_acc(rows, s.vel_in);
    store_out(c, vel, product);

    leave_vu0(
        c,
        &Leftovers {
            du: s.du,
            a0_hi,
            rows,
            vel_in: s.vel_in,
            vel: product,
            acc: acc_sum,
        },
    );
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_spline_modifier_eval_segment(c: &mut Cpu) {
    let key = arg(c, 0);
    let t = farg(c, 0);
    let (pos, vel, acc) = (arg(c, 1), arg(c, 2), arg(c, 3));
    let a0_hi = c.g[A0][1];
    spline_modifier_eval_segment(c, key, t, pos, vel, acc, a0_hi);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0034_5048,
    a_spline_modifier_eval_segment,
    "SplineModifier_EvalSegment",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod segment_tests {
    use super::*;

    fn f(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    fn quad(v: V4) -> [f32; 4] {
        v.map(|x| x.to_f32())
    }

    // `c = (0, 0, 1, 0)` makes `u = t - t0` and `du = 1`; `c = (1, 0, 0, 0)` makes `u = t'^3` and
    // `du = 3 * t'^2` (the products and sums of the module docs on whole numbers).
    #[test]
    fn cubic_inputs() {
        let s = segment(f(3.0), f(1.0), [f(0.0), f(0.0), f(1.0), f(0.0)]);
        assert_eq!(s.du, f(1.0));
        assert_eq!(quad(s.acc_in), [12.0, 2.0, 0.0, 0.0]);
        assert_eq!(quad(s.pos_in), [8.0, 4.0, 2.0, 1.0]);
        assert_eq!(quad(s.vel_in), [12.0, 4.0, 1.0, 0.0]);
        let s = segment(f(3.0), f(1.0), [f(1.0), f(0.0), f(0.0), f(0.0)]);
        assert_eq!(s.du, f(12.0));
        assert_eq!(quad(s.pos_in), [512.0, 64.0, 8.0, 1.0]);
        assert_eq!(quad(s.acc_in), [48.0, 2.0, 0.0, 0.0]);
        assert_eq!(quad(s.vel_in), [192.0, 16.0, 1.0, 0.0]);
    }

    // The row convention: the rows of the basis weighted by the lanes of the vector.
    #[test]
    fn basis_rows_are_weighted_by_the_vector_lanes() {
        let rows = [
            [1.0, 2.0, 3.0, 4.0],
            [5.0, 6.0, 7.0, 8.0],
            [9.0, 10.0, 11.0, 12.0],
            [13.0, 14.0, 15.0, 16.0],
        ]
        .map(|r| r.map(VuF32::from_f32));
        let v = |x: [f32; 4]| x.map(VuF32::from_f32);
        assert_eq!(
            quad(mat_mul_acc(rows, v([1.0, 0.0, 0.0, 0.0])).1),
            [1.0, 2.0, 3.0, 4.0]
        );
        assert_eq!(
            quad(mat_mul_acc(rows, v([0.0, 0.0, 0.0, 1.0])).1),
            [13.0, 14.0, 15.0, 16.0]
        );
        // 1 * r0 + 2 * r1 + 3 * r2 + 4 * r3, and the accumulator before the last term.
        let (acc, product) = mat_mul_acc(rows, v([1.0, 2.0, 3.0, 4.0]));
        assert_eq!(quad(product), [90.0, 100.0, 110.0, 120.0]);
        assert_eq!(quad(acc), [38.0, 44.0, 50.0, 56.0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, adopt_stale, fakes, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP};
    use std::sync::atomic::{AtomicU32, Ordering};

    const SEEDS: u32 = 512;
    /// This list's gate word and magic (the leaf has no callee to fake: the magic salts the
    /// fixtures).
    const GATE: u32 = DATA + 0x8460;
    const MAGIC: u32 = 0x5e0a_0046;

    // Scratch `DATA + 0x10000..0x20000`: the outcome the wrappers store (the oracle compares RAM,
    // not registers or the VU0), then the VU0 state (VF1..VF31 as quadwords at
    // `VUOUT + 0x10 * n`, ACC, then the control registers).
    const RESULT: u32 = DATA + 0x1_0100;
    const VUOUT: u32 = DATA + 0x1_0400;
    // The workspace of random words (0x400 bytes): the key record at `+0x100` (its basis, the
    // coefficients and the start inside it), the output buffers at `+0x300`.
    const WORK: u32 = DATA + 0x2_0000;
    // A spline modifier (its 0xf0 block) and a multi node (0x60 bytes) whose path vectors are
    // the outputs of some seeds.
    const SMOD: u32 = DATA + 0x2_1000;
    const NODE: u32 = DATA + 0x2_1200;

    // The control registers a body could change: VI1..VI15, the clip flags, R, I, Q and P (the
    // status and MAC flags are the intentional omission).
    fn ctrl_regs() -> impl Iterator<Item = u32> {
        (1..=15).chain([18, 20, 21, 22, 23])
    }

    // What the fixtures reached (the old side; the typed side in a replay or record run, where
    // the old body does not run), see `note`.
    static SEEN: AtomicU32 = AtomicU32::new(0);
    const ALL_SEEN: u32 = 0xfff;

    fn quad_of(a: u32) -> u32 {
        a & !15
    }

    fn overlaps(a: u32, lo: u32, hi: u32) -> bool {
        quad_of(a) < hi && lo < quad_of(a).wrapping_add(16)
    }

    // Classify the fixture from the old side's argument registers: bit 0 `acc` and `pos` the
    // same quadword, 1 `pos` and `vel`, 2 `acc` and `vel`, 3 `acc` over a basis row, 4 `pos` over
    // a basis row, 5 `vel` over a basis row, 6 an unaligned output pointer, 7 an unaligned key,
    // 8 an output over a coefficient word, 9 an output over the start word, 10 the outputs a spline
    // modifier's path vectors, 11 a multi node's.
    fn note(c: &mut Cpu) {
        let key = c.g[A0][0] as u32;
        let (pos, vel, acc) = (c.g[A1][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        let row = |a: u32| (0..4).any(|r| quad_of(a) == quad_of(key.wrapping_add(0x10 + 0x10 * r)));
        let over = |lo: u32, hi: u32| {
            [pos, vel, acc]
                .into_iter()
                .any(|a| overlaps(a, key.wrapping_add(lo), key.wrapping_add(hi)))
        };
        let mut seen = 0;
        let flags = [
            quad_of(acc) == quad_of(pos),
            quad_of(pos) == quad_of(vel),
            quad_of(acc) == quad_of(vel),
            row(acc),
            row(pos),
            row(vel),
            (pos | vel | acc) & 15 != 0,
            key & 15 != 0,
            over(KEY_COEF, KEY_COEF + 16),
            over(KEY_T0, KEY_T0 + 4),
            pos == SMOD + 0xa0,
            pos == NODE,
        ];
        for (bit, flag) in flags.into_iter().enumerate() {
            seen |= (flag as u32) << bit;
        }
        SEEN.fetch_or(seen, Ordering::Relaxed);
    }

    // The outcome the oracle compares: the whole VU0 state a register-level reader could see
    // (VF1..VF31, ACC, VI1..VI15, clip, R, I, Q, P), and where the function went with the stack
    // and return registers once it returned.
    fn journaled(c: &mut Cpu, f: fn(&mut Cpu), old: bool) {
        if old || crate::difftest::vectors::replay() {
            note(c);
        }
        f(c);
        for r in 1..32u32 {
            let v = c.bus.plat.vf(r as usize);
            for (l, w) in v.iter().enumerate() {
                c.bus.write32(VUOUT + 0x10 * r + 4 * l as u32, *w);
            }
        }
        for (l, w) in c.bus.plat.acc().iter().enumerate() {
            c.bus.write32(VUOUT + 0x200 + 4 * l as u32, *w);
        }
        for (i, reg) in ctrl_regs().enumerate() {
            let v = c.bus.plat.read_ctrl(reg);
            c.bus.write32(VUOUT + 0x220 + 4 * i as u32, v);
        }
        let (pc, sp, ra) = (c.pc, c.g[SP][0], c.g[RA][0]);
        c.bus.write64(RESULT, pc as u64);
        c.bus.write64(RESULT + 8, sp);
        c.bus.write64(RESULT + 0x10, ra);
    }

    fn old(c: &mut Cpu) {
        journaled(c, ssx3_ee::s11::f_00345048__generated, true);
    }

    fn typed(c: &mut Cpu) {
        journaled(c, a_spline_modifier_eval_segment, false);
    }

    // The words: edge floats (signed zeros, denormals, exponent 255, +-1, integers), random bits
    // (large exponents: products overflow into the clamp), modest floats, or one of the three per
    // word.
    fn word(r: &mut Rng, mode: u32) -> u32 {
        match mode {
            0 => r.edge_f32(),
            1 => r.next_u32(),
            2 => r.f32(4.0),
            _ => match r.next_u32() % 3 {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            },
        }
    }

    // A pointer register for the low word `v`: sign-extended, one time in three with a random
    // upper half (the body uses the low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => ((r.next_u32() as u64) << 32) | v as u64,
            _ => sx(v),
        }
    }

    // Branches: the body has none; the fixtures vary what the stores and reads can meet. 16
    // output placements by `seed % 16` (`row(n)` is the address of basis row `n` of the key):
    //   0 three separate buffers, 1 `acc == pos`, 2 `pos == vel`, 3 `acc == vel`, 4 all three one
    //   quadword (the last store wins), 5 `acc` over a basis row (the position and velocity
    //   products read the basis the store changed), 6 `pos` over a row (the velocity product
    //   does), 7 `vel` over a row, 8 `acc` and `pos` over two rows (possibly the same), 9 `acc ==
    //   pos` over a row, 10 `pos == vel` over a row, 11 all three over rows, 12 unaligned
    //   buffers (the low four bits are ignored), 13 unaligned pointers into one quadword, 14 an
    //   unaligned key (`+4`, `+8` or `+12`: the plain segment words move with it, the basis rows
    //   come from the aligned-down quads) with the outputs over the coefficient words and the
    //   start word, 15 the unaligned key with unaligned pointers over its basis rows. The words
    //   by `(seed / 16) % 4`: edge floats, random bits, modest floats (`t` within two of `t0`),
    //   a mix. The first 64 seeds reach every pair. Scene 0 puts the three outputs, by
    //   `(seed / 16 + seed / 64) % 4`, into separate buffers, into the path vectors (`pos`, `dir`,
    //   `ddir`) of a live spline modifier, of a live multi node, or of a spline modifier that is
    //   not typed (its guest words); the live parts are adopted after every raw write, their block
    //   bytes inverted, so a raw store into them would be lost. The incoming VU0 state is random:
    //   VF1..VF31 and ACC (the machine), VI1..VI15, the clip flags, R, I and Q (here); the upper halves of
    //   `a0`..`a3` are random (the upper half of `a0` is what VF3's upper lanes keep), as is
    //   every other register. The oracle sees the RAM of the workspace, the VU0 state (see
    //   `journaled`), `pc`, `sp` and `ra`.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_5048, 0);
        c.pc = 0x0034_5048;
        c.bus.write32(GATE, MAGIC);
        for reg in ctrl_regs().filter(|reg| *reg != 23) {
            let v = r.next_u32();
            c.bus.plat.write_ctrl(reg, v);
        }
        let (scene, mode) = (seed % 16, (seed / 16) % 4);
        for i in 0..0x100 {
            let v = word(&mut r, mode);
            c.bus.write32(WORK + 4 * i, v);
        }
        let skew = if matches!(scene, 14 | 15) {
            4 * (1 + r.next_u32() % 3)
        } else {
            0
        };
        let key = WORK + 0x100 + skew;
        let row = |n: u32| key + 0x10 + 0x10 * n;
        let (o_acc, o_pos, o_vel) = (WORK + 0x300, WORK + 0x310, WORK + 0x320);
        fill(c, &mut r, SMOD, 0xf0 / 4);
        fill(c, &mut r, NODE, 0x60 / 4);
        let place = if scene == 0 {
            (seed / 16 + seed / 64) % 4
        } else {
            0
        };
        let (r1, r2, r3) = (r.next_u32() % 4, r.next_u32() % 4, r.next_u32() % 4);
        let lo = r.next_u32() & 15;
        let (pos, vel, acc) = match scene {
            0 => match place {
                1 | 3 => (SMOD + 0xa0, SMOD + 0xb0, SMOD + 0xc0),
                2 => (NODE, NODE + 0x10, NODE + 0x20),
                _ => (o_pos, o_vel, o_acc),
            },
            1 => (o_pos, o_vel, o_pos),
            2 => (o_pos, o_pos, o_acc),
            3 => (o_pos, o_acc, o_acc),
            4 => (o_acc, o_acc, o_acc),
            5 => (o_pos, o_vel, row(r1)),
            6 => (row(r1), o_vel, o_acc),
            7 => (o_pos, row(r1), o_acc),
            8 => (row(r2), o_vel, row(r1)),
            9 => (row(r1), o_vel, row(r1)),
            10 => (row(r1), row(r1), o_acc),
            11 => (row(r2), row(r3), row(r1)),
            12 => (o_pos + lo, o_vel + (lo ^ 5), o_acc + (lo ^ 10)),
            13 => (o_acc + lo, o_acc + (lo ^ 3), o_acc + (lo ^ 12)),
            14 => (key + KEY_COEF, key + KEY_T0, key + KEY_COEF + 12),
            _ => (row(r1) + lo, row(r2) + (lo ^ 6), row(r3) + (lo ^ 9)),
        };
        let t = if mode == 2 {
            let t0 = f32::from_bits(c.bus.read32(key + KEY_T0));
            (t0 + f32::from_bits(r.f32(2.0))).to_bits()
        } else {
            word(&mut r, mode)
        };
        c.g[A0][0] = junk(&mut r, key);
        c.g[A1][0] = junk(&mut r, pos);
        c.g[A2][0] = junk(&mut r, vel);
        c.g[A3][0] = junk(&mut r, acc);
        c.f[12] = t;
        match place {
            1 => adopt_stale::<SplineModifier>(c, SMOD),
            2 => adopt_stale::<MultiNodePath>(c, NODE),
            _ => {}
        }
    }

    #[test]
    fn spline_modifier_eval_segment_boundary() {
        fakes::boundary_mapped(old, typed, SEEDS, &setup, fakes::kernel_map, &[]);
        if crate::difftest::seed_count(SEEDS) >= 64 {
            assert_eq!(
                SEEN.load(Ordering::Relaxed),
                ALL_SEEN,
                "fixture classes reached"
            );
        }
    }
}

/// The value core [`spline_eval_segment`] against the by-address chain it was cut from:
/// `SplineModifier_EvalPathAtDistance` (0x345248, the cursor's walk) and the segment entry it
/// calls (0x345048, dropped from the old side's log: the old side runs the real entry), with the
/// typed side storing the point into the part as the typed callers do.
#[cfg(test)]
mod core_tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, adopt_stale, fill};
    use crate::transform_modifiers::{MULTI_CURSOR_AT, SPLINE_CURSOR_AT, SplineCursor};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA, SP};
    use std::sync::atomic::{AtomicU32, Ordering};

    const SEEDS: u32 = 400;
    const MAGIC: u32 = 0x5e0a_0047;
    const EVAL_PATH: u32 = 0x0034_5248;
    const EVAL_SEGMENT: u32 = 0x0034_5048;

    // The fixture (`DATA + 0x24000..0x27000`): the key chain (six keys, 0x100 apart), a spline
    // modifier (0xf0 block, its cursor at +0xd8), a multi-spline modifier (its cursor at +0x48),
    // a multi node, the outcome the wrappers store, the VU0 state, and which part the outputs
    // belong to (0 the spline modifier, 1 the multi node).
    const KEYS: u32 = DATA + 0x2_4000;
    const KEY_COUNT: u32 = 6;
    const SMOD: u32 = DATA + 0x2_5000;
    const MSM: u32 = DATA + 0x2_5200;
    const NODE: u32 = DATA + 0x2_5300;
    const RESULT: u32 = DATA + 0x2_6000;
    const VUOUT: u32 = DATA + 0x2_6100;
    const VARIANT: u32 = DATA + 0x2_6400;

    const KEY_PREV: u32 = 0x60;
    const KEY_NEXT: u32 = 0x64;

    /// The path lengths (two negative ones).
    const LENGTHS: [f32; 7] = [1.0, 2.0, 3.5, 0.25, 10.0, -1.0, -3.5];

    // What the fixtures reached: bit 0 the spline modifier, 1 the multi node, 2 live parts,
    // 3 guest words.
    static SEEN: AtomicU32 = AtomicU32::new(0);

    fn key_at(i: u32) -> u32 {
        KEYS + 0x100 * i
    }

    fn ctrl_regs() -> impl Iterator<Item = u32> {
        (1..=15).chain([18, 20, 21, 22, 23])
    }

    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => ((r.next_u32() as u64) << 32) | v as u64,
            _ => sx(v),
        }
    }

    // The VU0 state a register-level reader could see, and where the function went.
    fn journaled(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        for r in 1..32u32 {
            let v = c.bus.plat.vf(r as usize);
            for (l, w) in v.iter().enumerate() {
                c.bus.write32(VUOUT + 0x10 * r + 4 * l as u32, *w);
            }
        }
        for (l, w) in c.bus.plat.acc().iter().enumerate() {
            c.bus.write32(VUOUT + 0x200 + 4 * l as u32, *w);
        }
        for (i, reg) in ctrl_regs().enumerate() {
            let v = c.bus.plat.read_ctrl(reg);
            c.bus.write32(VUOUT + 0x220 + 4 * i as u32, v);
        }
        let (pc, sp, ra) = (c.pc, c.g[SP][0], c.g[RA][0]);
        c.bus.write64(RESULT, pc as u64);
        c.bus.write64(RESULT + 8, sp);
        c.bus.write64(RESULT + 0x10, ra);
    }

    fn old(c: &mut Cpu) {
        journaled(c, ssx3_ee::s11::f_00345248__generated);
    }

    // The typed caller: the point from the core, stored into the part's path vectors.
    fn core_and_store(c: &mut Cpu) {
        let cursor = c.g[A0][0] as u32;
        let distance = f32::from_bits(c.f[12]);
        let p = spline_eval_segment(c, cursor, distance);
        if c.bus.read32(VARIANT) == 0 {
            with_spline_modifier(c, SMOD, |m| (m.pos, m.dir, m.ddir) = (p.pos, p.dir, p.ddir));
        } else {
            with_node_path(c, NODE, |n| (n.pos, n.dir, n.ddir) = (p.pos, p.dir, p.ddir));
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn typed(c: &mut Cpu) {
        journaled(c, core_and_store);
    }

    // The segment entry runs for real on the old side (its stores are compared in RAM); the
    // typed side makes no call.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == EVAL_SEGMENT {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    // Branches (the walk's are those of `object_call_helpers`' boundary): `seed % 2` the spline
    // modifier (cursor at +0xd8, outputs its `pos`/`dir`/`ddir`) or the multi-spline modifier
    // (cursor at +0x48, outputs a multi node's path vectors); `(seed / 2) % 2` the parts live
    // (adopted after every raw write, the block bytes inverted: the walk's cursor stores and
    // the point's stores go to the objects) or guest words. The chain: six keys with edge-float
    // bases and coefficients, regular starts `L * (i + 1) / 7`, the cursor at a random key with a
    // random index; the distance anywhere in `L * [-1.5, 3.5)` (the walk back, forward, or
    // neither; the wrap both ways) or a key's start. The incoming VU0 state and the upper half
    // of `a0` are random (VF3's upper lanes).
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ EVAL_PATH as u64, 0);
        c.pc = EVAL_PATH;
        for reg in ctrl_regs().filter(|reg| *reg != 23) {
            let v = r.next_u32();
            c.bus.plat.write_ctrl(reg, v);
        }
        let multi = seed % 2 == 1;
        let live = (seed / 2) % 2 == 0;
        let l = LENGTHS[r.next_u32() as usize % LENGTHS.len()];
        for i in 0..KEY_COUNT {
            let key = key_at(i);
            for w in 0..0x40 {
                let v = r.edge_f32();
                c.bus.write32(key + 4 * w, v);
            }
            let prev = if i == 0 { 0 } else { key_at(i - 1) };
            let next = if i + 1 == KEY_COUNT { 0 } else { key_at(i + 1) };
            c.bus.write32(key + KEY_PREV, prev);
            c.bus.write32(key + KEY_NEXT, next);
            let t0 = l * ((i + 1) as f32) / ((KEY_COUNT + 1) as f32);
            c.bus.write32(key + KEY_T0, t0.to_bits());
        }
        fill(c, &mut r, SMOD, 0xf0 / 4);
        fill(c, &mut r, MSM, 0x58 / 4);
        fill(c, &mut r, NODE, 0x60 / 4);
        let cursor = if multi {
            MSM + MULTI_CURSOR_AT
        } else {
            SMOD + SPLINE_CURSOR_AT
        };
        let index = r.next_u32();
        let start = r.next_u32() % KEY_COUNT;
        c.bus.write32(cursor + 4, index);
        c.bus.write32(cursor + 8, key_at(start));
        c.bus.write32(cursor + 0xc, l.to_bits());
        let (pos, vel, acc) = if multi {
            (NODE, NODE + 0x10, NODE + 0x20)
        } else {
            (SMOD + 0xa0, SMOD + 0xb0, SMOD + 0xc0)
        };
        let t = if r.next_u32() % 5 == 0 {
            c.bus.read32(key_at(r.next_u32() % KEY_COUNT) + KEY_T0)
        } else {
            let u = r.next_u32() as f32 / u32::MAX as f32 * 5.0 - 1.5;
            (l * u).to_bits()
        };
        c.bus.write32(VARIANT, multi as u32);
        c.g[A0][0] = junk(&mut r, cursor);
        c.g[A1][0] = junk(&mut r, pos);
        c.g[A2][0] = junk(&mut r, vel);
        c.g[A3][0] = junk(&mut r, acc);
        c.f[12] = t;
        if live {
            adopt_stale::<SplineCursor>(c, cursor);
            if multi {
                adopt_stale::<MultiNodePath>(c, NODE);
            } else {
                adopt_stale::<SplineModifier>(c, SMOD);
            }
        }
        let seen = (1 << (multi as u32)) | if live { 4 } else { 8 };
        SEEN.fetch_or(seen, Ordering::Relaxed);
    }

    #[test]
    fn spline_eval_segment_boundary() {
        fakes::boundary_mapped(old, typed, SEEDS, &setup, map, &[]);
        if crate::difftest::seed_count(SEEDS) >= 4 {
            assert_eq!(SEEN.load(Ordering::Relaxed), 0xf, "fixture classes reached");
        }
    }
}
