//! `object_matrix_product`: `IntersectInfo_MulMatrix(self, m)` (0x351948) as typed native math
//! (`docs/plans/single-loop.md`, cluster n10): the matrix `dst` at `self + 0x90` becomes `m * dst`
//! (the game's `vu0MulMatIM(&t, m, dst)` followed by two copies through temporaries).
//!
//! Matrices are four rows of four floats (a quadword each). Row `j` of the result is the rows of
//! `m` weighted by the lanes of row `j` of `dst`, per lane `l`:
//! `((m0[l] * d_j.x + m1[l] * d_j.y) + m2[l] * d_j.z) + m3[l] * d_j.w` with the VU0 multiply and
//! multiply-add roundings (`mat_mul_acc`, the same order as the machine's `mula`, `madda`,
//! `madda`, `madd`). The old body reads the four rows of `m`, then the four rows of `dst`, then
//! (after the products) stores the four result rows into `dst`: the product is a function of a
//! snapshot of both, so `m == dst` and any partial overlap of the two matrices (in either
//! direction, or through a cache mirror of the same RAM) give the same result as separate
//! matrices; the typed body keeps the same read and store order. Quadword accesses ignore the
//! low four address bits (`lqc2` / `sqc2`), and `self + 0x90` wraps on the low 32 bits.
//!
//! VU0 state: the old body leaves its working set in the VU0 registers (a register-level reader
//! such as the animation loop might still read them; no such reader is proven absent). The
//! typed math keeps its values in Rust and publishes the final values where the old body left
//! them: VF1..VF3 the result rows 0..2, VF4 the result row 3 (it overwrote the row 0 of `m`),
//! VF5..VF7 the rows 1..3 of `m`, VF8..VF11 the old rows of `dst`, VF12..VF15 the result rows,
//! and the accumulator (all four lanes) the partial sum of the last result row before its last
//! term (`madd` does not write it). Q, I, R, P, the clip flags and the VI registers are never
//! written. The result goes into the guest matrix at `dst`: the same quadword stores in the same
//! order.
//!
//! Not reproduced on purpose: the 49 cycle charge; the stack frame (two 0x40-byte temporaries
//! below `sp` that the old body wrote, read and never used again); the scratch registers it leaves
//! (`a0` = `self + 0x90`, `v0` = the first temporary: a void function, no caller reads them); the
//! VU0 MAC and status flags (the old macro ops set both; the VU interface cannot set the MAC
//! flags, and no consumer exists: the game code has no flag-testing COP2 instruction, the only
//! readers of status/MAC are the VU0 context savers that store and restore them; the other
//! matrix bodies of this crate leave them out the same way).

use crate::abi;
use crate::object_matrices::mat_mul_acc;
use crate::ps2f::{Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{read_frame_matrix, with_frame_matrix};

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

/// The matrix `dst` of the intersect info, from `self` (the typed `FrameMatrix`).
#[cfg(test)]
const DST_OFFSET: u32 = 0x90;

/// A quadword (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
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

/// The product of two matrices and the accumulator the machine ends with.
pub struct Product {
    /// The result rows (`m * dst`).
    pub rows: [V4; 4],
    /// The accumulator after the last row's third term.
    pub acc: V4,
}

/// `m * dst`: row `j` of the result is `mat_mul_acc(m, dst[j])`.
pub fn mul_matrix(m: [V4; 4], dst: [V4; 4]) -> Product {
    let mut rows = [[VuF32::ZERO; 4]; 4];
    let mut acc = [VuF32::ZERO; 4];
    for (row, d) in rows.iter_mut().zip(dst) {
        (acc, *row) = mat_mul_acc(m, d);
    }
    Product { rows, acc }
}

fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// `VF[reg]` = `v`, all four lanes.
fn leave_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, vec4(v));
}

/// The VU0 registers as the old body left them (see the module docs).
fn leave_vu0(c: &mut Cpu, m: &[V4; 4], dst: &[V4; 4], p: &Product) {
    for (j, row) in p.rows.iter().enumerate() {
        leave_vf(c, 12 + j, *row);
        leave_vf(c, 8 + j, dst[j]);
    }
    leave_vf(c, 7, m[3]);
    leave_vf(c, 6, m[2]);
    leave_vf(c, 5, m[1]);
    for (j, row) in p.rows.iter().enumerate() {
        leave_vf(c, 1 + j, *row);
    }
    vu0_scratch::set_acc(c, 0b1111, vec4(p.acc));
}

/// `IntersectInfo_MulMatrix(this, m)`: the matrix at `this + 0x90` becomes `m * it`.
pub fn intersect_info_mul_matrix(c: &mut Cpu, this: u32, m: u32) {
    let m_rows = rows_at(c, m);
    let dst_rows = read_frame_matrix(c, this, |f| rows_of(&f.matrix));
    let product = mul_matrix(m_rows, dst_rows);
    let out = product.rows.map(|row| row.map(|l| f32::from_bits(l.0)));
    with_frame_matrix(c, this, |f| {
        for (j, row) in out.iter().enumerate() {
            f.matrix[4 * j..4 * j + 4].copy_from_slice(row);
        }
    });
    leave_vu0(c, &m_rows, &dst_rows, &product);
}

/// The four rows of a typed matrix.
fn rows_of(matrix: &[f32; 16]) -> [V4; 4] {
    std::array::from_fn(|j| std::array::from_fn(|l| VuF32(matrix[4 * j + l].to_bits())))
}

fn a_intersect_info_mul_matrix(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let m = abi::arg(c, 1);
    intersect_info_mul_matrix(c, this, m);
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0035_1948,
    a_intersect_info_mul_matrix,
    "IntersectInfo_MulMatrix",
)];

#[cfg(test)]
mod product_tests {
    use super::*;

    fn row(x: f32, y: f32, z: f32, w: f32) -> V4 {
        [x, y, z, w].map(|v| VuF32(v.to_bits()))
    }

    // The row convention: row `j` of the result weights the rows of `m` by the lanes of row `j`
    // of `dst` (the identity as either factor gives the other one back).
    #[test]
    fn identity_gives_the_other_factor() {
        let id = [
            row(1.0, 0.0, 0.0, 0.0),
            row(0.0, 1.0, 0.0, 0.0),
            row(0.0, 0.0, 1.0, 0.0),
            row(0.0, 0.0, 0.0, 1.0),
        ];
        let a = [
            row(1.0, 2.0, 3.0, 4.0),
            row(5.0, 6.0, 7.0, 8.0),
            row(9.0, 10.0, 11.0, 12.0),
            row(13.0, 14.0, 15.0, 16.0),
        ];
        assert_eq!(mul_matrix(id, a).rows, a);
        assert_eq!(mul_matrix(a, id).rows, a);
        // `a * a`, row 0: 1 * (1, 2, 3, 4) + 2 * (5, 6, 7, 8) + 3 * (9, 10, 11, 12) + 4 * (13, ..).
        assert_eq!(mul_matrix(a, a).rows[0], row(90.0, 100.0, 110.0, 120.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, SP};
    use std::sync::atomic::{AtomicU32, Ordering};

    const SEEDS: u32 = 480;
    /// This list's gate word and magic.
    const GATE: u32 = DATA + 0x8420;
    const MAGIC: u32 = 0x5e0a_0042;

    // Scratch `DATA + 0x10000..0x20000`: the outcome the wrappers store (the oracle compares RAM,
    // not registers or the VU0), then the VU0 state (VF1..VF31 as quadwords at
    // `VUOUT + 0x10 * n`, ACC, then the control registers).
    const RESULT: u32 = DATA + 0x1_0100;
    const VUOUT: u32 = DATA + 0x1_0400;
    // The matrices live in a 0x400 byte workspace of random words (`DST_AT` is the aligned
    // `dst`; rows of `m` and `dst` stay inside it, at most 0x100 apart) and, for the wrapping
    // fixtures, in low memory.
    const WORK: u32 = DATA + 0x2_0000;
    const DST_AT: u32 = WORK + 0x180;
    const LOW_DST: u32 = 0x50;

    // The control registers a body could change: VI1..VI15, the clip flags, R, I, Q and P (the
    // status and MAC flags are the intentional omission).
    fn ctrl_regs() -> impl Iterator<Item = u32> {
        (1..=15).chain([18, 20, 21, 22, 23])
    }

    // What the fixtures reached (the old side; the typed side in a replay or record run, where
    // the old body does not run): bit 0 `m == dst`, 1 partial overlap with `m` above
    // `dst`, 2 with `m` below, 3 separate, 4 an unaligned pointer, 5 `self + 0x90` wrapping the
    // low word, 6 `m` through the uncached mirror.
    static SEEN: AtomicU32 = AtomicU32::new(0);

    fn note(c: &mut Cpu) {
        let this = c.g[A0][0] as u32;
        let (dst, m) = (this.wrapping_add(DST_OFFSET), c.g[A1][0] as u32);
        let phys = |a: u32| a & 0x1fff_ffff & !15;
        let (dst_p, m_p) = (phys(dst), phys(m));
        let mut seen = 0;
        seen |= match dst_p.abs_diff(m_p) {
            0 => 1,
            1..=0x3f if m_p > dst_p => 2,
            1..=0x3f => 4,
            _ => 8,
        };
        if (dst | m) & 15 != 0 {
            seen |= 0x10;
        }
        if this.checked_add(DST_OFFSET).is_none() {
            seen |= 0x20;
        }
        if m >> 28 == 0xa {
            seen |= 0x40;
        }
        SEEN.fetch_or(seen, Ordering::Relaxed);
    }

    // The outcome the oracle compares: the whole VU0 state a register-level reader could see
    // (VF1..VF31, ACC, VI1..VI15, clip, R, I, Q, P), and where the function went with the stack
    // and return registers once it returned.
    fn journaled(c: &mut Cpu, f: fn(&mut Cpu), old: bool) {
        let ra = c.g[RA][0];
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
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        c.bus.write64(RESULT + 8, pc as u64);
        if pc == ra as u32 {
            c.bus.write64(RESULT + 0x10, sp);
            c.bus.write64(RESULT + 0x18, ra_now);
        }
    }

    fn old(c: &mut Cpu) {
        journaled(c, ssx3_ee::s11::f_00351948__generated, true);
    }

    fn typed(c: &mut Cpu) {
        journaled(c, a_intersect_info_mul_matrix, false);
    }

    // The matrix words: edge floats (signed zeros, denormals, exponent 255, +-1, integers),
    // random bits (large exponents: products overflow into the clamp) or modest floats.
    fn word(r: &mut Rng, mode: u32) -> u32 {
        match mode {
            0 => r.edge_f32(),
            1 => r.next_u32(),
            _ => r.f32(4.0),
        }
    }

    // Branches: 16 placements by `seed % 16` (`dst` is `this + 0x90`):
    //   (`dst` is always aligned: the frame's typed matrix is read word by word)
    //   0 `m` 0x100 above `dst`, 1 `m` 0x100 below, 2 `m == dst`, 3..5 `m` 0x10, 0x20, 0x30
    //   above `dst` and 6..8 below (partial overlaps: rows are all read before any is stored),
    //   9 `m` unaligned far above, 10 `m` unaligned, 11 `m` unaligned a row above `dst`, 12 `m`
    //   unaligned inside `dst`'s first row (same quadword), 13 `self + 0x90` wraps the low word
    //   (`dst` at 0x50), 14 `m` the uncached mirror of `dst`, 15 wrapping `dst` with `m` a row
    //   above it. The words by `(seed / 16) % 3` (the first 32 seeds reach every placement and
    //   the first two modes). The incoming VU0 state is random: VF1..VF31 and ACC (the machine),
    //   VI1..VI15, the clip flags, R, I and Q (here); the upper halves of `a0` and `a1` are
    //   random, as is every other register. The oracle sees the matrix RAM, the VU0 state (see
    //   `journaled`), `pc`, `sp` and `ra`.
    #[test]
    fn intersect_info_mul_matrix_boundary() {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0035_1948, 0);
                c.pc = 0x0035_1948;
                c.bus.write32(GATE, MAGIC);
                for reg in ctrl_regs().filter(|reg| *reg != 23) {
                    let v = r.next_u32();
                    c.bus.plat.write_ctrl(reg, v);
                }
                let mode = (seed / 16) % 3;
                for base in [WORK, 0x40] {
                    let words = if base == WORK { 0x100 } else { 0x18 };
                    for i in 0..words {
                        let v = word(&mut r, mode);
                        c.bus.write32(base + 4 * i, v);
                    }
                }
                let (k, k2) = (1 + r.next_u32() % 15, r.next_u32() % 16);
                let d = DST_AT;
                let (dst, m) = match seed % 16 {
                    0 => (d, d + 0x100),
                    1 => (d, d - 0x100),
                    2 => (d, d),
                    s @ 3..=5 => (d, d + 0x10 * (s - 2)),
                    s @ 6..=8 => (d, d - 0x10 * (s - 5)),
                    9 => (d, d + 0x110 + k),
                    10 => (d, d + 0x100 + k),
                    11 => (d, d + 0x10 + k2),
                    12 => (d, d + k),
                    13 => (LOW_DST, d + 0x100),
                    14 => (d, d | 0xa000_0000),
                    _ => (LOW_DST, LOW_DST + 0x10),
                };
                let (hi_this, hi_m) = (r.next_u32() as u64, r.next_u32() as u64);
                c.g[A0][0] = hi_this << 32 | dst.wrapping_sub(DST_OFFSET) as u64;
                c.g[A1][0] = hi_m << 32 | m as u64;
            },
            fakes::kernel_map,
            &[],
        );
        if crate::difftest::seed_count(SEEDS) >= 16 {
            assert_eq!(
                SEEN.load(Ordering::Relaxed),
                0x7f,
                "fixture classes reached"
            );
        }
    }
}
