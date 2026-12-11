//! `object_spline_segment`: `SplineModifier_EvalSegment(key, t, pos, vel, acc)` (0x345048, the
//! cubic segment of a spline modifier key; `cSplineSegment_getPos` in Ghidra, `func_00345048` in
//! the peak3project C++) as typed native math (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-spline-segment`), the follow-up of the ABI proof `SplineModifier_EvalPathAtDistance`
//! (`object_call_helpers`).
//!
//! The key (`sDebCurve`) holds its 4x4 basis at `+0x10` (four rows of a quadword), the cubic's
//! coefficients `c0..c3` at `+0x50` and the segment's start `t0` at `+0x84`. With
//! `t' = t - t0` the parameter and its derivative are (PS2 FPU floats, every operation rounded
//! separately, in this order)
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
//! the velocity input `(3 * u^2, 2 * u, 1, 0)`, with `u^3 = (u * u) * u`.
//!
//! Guest reads and stores keep the old order, because the three output quadwords are caller
//! memory and may alias the key: the segment words are read first (`t0`, `c0`, `c1`, `c2`,
//! `c3`), then the acceleration is stored (`acc`), the basis is read again and the position
//! stored (`pos`), the basis is read once more and the velocity stored (`vel`). Every product
//! therefore sees the basis words the earlier stores left, and when two outputs are the same
//! quadword the later one wins. Quadword accesses ignore the low four address bits (`lqc2`,
//! `sq`), so outputs and basis rows meet on their aligned quads whatever the pointers' low bits;
//! the segment words are plain word reads at `key + off`. The pointer arguments are their low
//! words (the old body reads `a0`..`a3` as `u32`).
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
//! reader might still look (no such reader is proven absent). The adapter hands over the upper
//! doubleword of `a0` for VF3's upper lanes.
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
use crate::object_matrices::mat_mul_acc;
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

/// A quadword (`sq`: the low four address bits are ignored).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    c.bus.write128(a, vec4(v).to_bits());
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

// --- SplineModifier_EvalSegment. ---------------------------------------------------------------

/// `void SplineModifier_EvalSegment(sDebCurve* key, float t, sDebVec4* pos, sDebVec4* vel,
/// sDebVec4* acc)` (0x345048): the cubic segment `key` at `t` (`f12`): `*acc` the basis times
/// `(6u, 2, 0, 0)` scaled by `du`, `*pos` the basis times `(u^3, u^2, u, 1)`, `*vel` the basis
/// times `(3u^2, 2u, 1, 0)`, stored in that order with the basis read again before each product.
/// `a0_hi` is the upper doubleword of the caller's `a0`, which the old body's `qmtc2` copies into
/// VF3's upper lanes (a register-level caller passes `c.g[A0][1]`).
pub fn spline_modifier_eval_segment(
    c: &mut Cpu,
    key: u32,
    t: FpuF32,
    pos: u32,
    vel: u32,
    acc: u32,
    a0_hi: u64,
) {
    let t0 = rdf(c, key.wrapping_add(KEY_T0));
    let coef = [
        rdf(c, key.wrapping_add(KEY_COEF)),
        rdf(c, key.wrapping_add(KEY_COEF + 4)),
        rdf(c, key.wrapping_add(KEY_COEF + 8)),
        rdf(c, key.wrapping_add(KEY_COEF + 12)),
    ];
    let s = segment(t, t0, coef);
    let basis = key.wrapping_add(KEY_BASIS);
    let du = lane(s.du);

    let rows = rows_at(c, basis);
    let (_, product) = mat_mul_acc(rows, s.acc_in);
    wrq(c, acc, product.map(|x| x * du));

    let rows = rows_at(c, basis);
    let (_, product) = mat_mul_acc(rows, s.pos_in);
    wrq(c, pos, product);

    let rows = rows_at(c, basis);
    let (acc_sum, product) = mat_mul_acc(rows, s.vel_in);
    wrq(c, vel, product);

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
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{fakes, Rng, DATA};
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

    // The control registers a body could change: VI1..VI15, the clip flags, R, I, Q and P (the
    // status and MAC flags are the intentional omission).
    fn ctrl_regs() -> impl Iterator<Item = u32> {
        (1..=15).chain([18, 20, 21, 22, 23])
    }

    // What the fixtures reached (old side), see `note`.
    static SEEN: AtomicU32 = AtomicU32::new(0);
    const ALL_SEEN: u32 = 0x3ff;

    fn quad_of(a: u32) -> u32 {
        a & !15
    }

    fn overlaps(a: u32, lo: u32, hi: u32) -> bool {
        quad_of(a) < hi && lo < quad_of(a).wrapping_add(16)
    }

    // Classify the fixture from the old side's argument registers: bit 0 `acc` and `pos` the
    // same quadword, 1 `pos` and `vel`, 2 `acc` and `vel`, 3 `acc` over a basis row, 4 `pos` over
    // a basis row, 5 `vel` over a basis row, 6 an unaligned output pointer, 7 an unaligned key,
    // 8 an output over a coefficient word, 9 an output over the start word.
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
        if old {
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
    //   a mix. The first 64 seeds reach every pair. The incoming VU0 state is random: VF1..VF31
    //   and ACC (the machine), VI1..VI15, the clip flags, R, I and Q (here); the upper halves of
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
        let (r1, r2, r3) = (r.next_u32() % 4, r.next_u32() % 4, r.next_u32() % 4);
        let lo = r.next_u32() & 15;
        let (pos, vel, acc) = match scene {
            0 => (o_pos, o_vel, o_acc),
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
