//! `railmodifier_6` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-6`): `RailModifier_FindClosestPoint` and
//! `RailModifier_GetWorldMatrix`.
//!
//! The rail modifier, world-instance model-set tables, spline/segment chain, golden-section
//! bracket tables and zero quad stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level (`World_GetInstance`,
//! `RailModifier_GetWorldMatrix`, `Instance_GetNodeMatrix`, same-unit included) stay `call_full`
//! calls by address with whole 64-bit argument lanes so the call logs match the generated bodies'.
//!
//! `RailModifier_FindClosestPoint` lends a `0x40`-byte `with_frame` matrix buffer to
//! `RailModifier_GetWorldMatrix` and reads the node/world matrix back (accepted Rule 4 bridge: the
//! typed unit owns both the scratch buffer and its producer). All VU0 matrix-vector/vector
//! operations use [`VuF32`] in the old `mula`/`madda`/`madda`/`madd`, `mul`, `add`, `sub`, `dot`,
//! `sqrt` and `rsqrt` order; the scalar golden-section arithmetic uses [`FpuF32`] in the same
//! operation order. Read-only constants (the three `.lit4` factors) are embedded at their real
//! bits, while the five-float brackets and the zero quad are read from guest memory.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the `with_frame` matrix buffer), the old VU0/FPU/FCC register leftovers, the dead point-at-`a`
//! probe computation of the golden section, stale argument registers for callees that ignore them,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), and the stack-pointer `v0` leftover of `RailModifier_GetWorldMatrix`
//! (`RailModifier_FindClosestPoint` does restore its zero/segment-count `v0`). Kernel services:
//! none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const INSTANCE_GET_NODE_MATRIX: u32 = 0x0034_fed8;
const RAIL_MODIFIER_GET_WORLD_MATRIX: u32 = 0x0035_c5a0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `RailModifier` fields.
const RAIL_REF: u32 = 0x30;
const RAIL_BONE: u32 = 0x34;
const RAIL_INSTANCE: u32 = 0x40;
const RAIL_LOCAL_MATRIX: u32 = 0x50;

/// World-instance lookup fields.
const WORLD_SETS: u32 = 0x08;
const MODEL_SET_REFS: u32 = 0x44;

/// Spline record (`sRmSpline`) fields.
const SPLINE_MASK: u32 = 0x1c;
const SPLINE_NUM_SEGS: u32 = 0x20;
const SPLINE_SEGS: u32 = 0x24;
const SPLINE_ID: u32 = 0x28;

/// Segment (`sRmSegment`) fields.
const SEG_COEF: u32 = 0x10;
const SEG_NEXT: u32 = 0x64;

/// Golden-section bracket tables (five floats per sample index) and `t4vect_Zero`.
const BRACKET_LO: u32 = 0x0048_e7d8;
const BRACKET_HI: u32 = 0x0048_e7f0;
const VEC_ZERO: u32 = 0x004f_f120;

/// `.lit4` factors read by the old body through `gp - 0x2a0c`, `gp - 0x2a08`, `gp - 0x2a04`.
const GOLDEN_381966: FpuF32 = FpuF32(0x3ec3_910c);
const GOLDEN_618034: FpuF32 = FpuF32(0x3f1e_377a);
const GOLDEN_EPS: FpuF32 = FpuF32(0x3a03_126f);
const F_025: FpuF32 = FpuF32(0x3e80_0000);
const F_3: FpuF32 = FpuF32(0x4040_0000);

/// Loop heads where the generated body checks for a due event.
const SEGMENT_LOOP_HEAD: u32 = 0x0035_c7a0;
const SAMPLE_LOOP_HEAD: u32 = 0x0035_c8d0;
const GOLDEN_LOOP_HEAD: u32 = 0x0035_ccf0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination: `v` times the four rows.
#[inline]
fn row_combine(rows: &Mat4, v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

#[inline]
fn vu_sub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vu_add(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// The old four-lane VU0 dot product (`rmfcp_dot_x`) in its exact MAC order.
#[inline]
fn vu_dot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The old VU0 length (`rmfcp_length`): `sqrt(dot(v, v))` through Q.
#[inline]
fn vu_length(v: V4) -> VuF32 {
    VuF32::sqrt(vu_dot(v, v))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when the body unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- RailModifier_FindClosestPoint (0x35c698). ------------------------------------------------

/// `void RailModifier_FindClosestPoint(RailModifier* self, Box*, Box*,
/// const Vec4* point, u32 mask, int* found, float* bestDist, Hit* out)` (0x35c698): look up the
/// rail's spline in the world tables; if its mask matches, transform each cubic segment by the
/// modifier's world matrix, sample it at five points (t = 0, 0.25, .., 1) to pick the nearest
/// chord, refine t with a golden-section search (at most 24 steps, to 0.0005) inside that
/// bracket, and record the hit when it is the first or the closest so far.
pub fn railmodifier_find_closest_point(
    c: &mut Cpu,
    self_full: u64,
    point: u32,
    mask_full: u64,
    found: u32,
    best_dist: u32,
    hit: u32,
) -> R<u32> {
    let this = self_full as u32;
    with_frame(c, 0x40, |c, frame| {
        // World_GetInstance() -> cell -> world -> sets.
        let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])? as u32;
        let world = rd32(c, cell);
        let id = rd32(c, this.wrapping_add(RAIL_REF));
        let sets = rd32(c, world.wrapping_add(WORLD_SETS));
        let set = rd32(c, sets.wrapping_add((id & 0xff) << 2));
        let spline = if set != 0 {
            let refs = rd32(c, set.wrapping_add(MODEL_SET_REFS));
            let word = rd32(c, refs.wrapping_add((id >> 8) << 2));
            (word >> 8) << 2
        } else {
            0
        };

        // The spline's mask must overlap the query mask.
        if (c.lw(spline.wrapping_add(SPLINE_MASK)) & mask_full) == 0 {
            return Ok(0);
        }

        // The modifier's world matrix into the scratch frame.
        call_full(
            c,
            RAIL_MODIFIER_GET_WORLD_MATRIX,
            [self_full, sx(frame), 0, 0, 0, 0, 0, 0],
        )?;

        let num_segs = c.lw(spline.wrapping_add(SPLINE_NUM_SEGS)) as i64;
        let first_seg = rd32(c, spline.wrapping_add(SPLINE_SEGS));
        if num_segs <= 0 {
            return Ok(num_segs as u32);
        }

        let mut seg = first_seg;
        let mut prev_v1: u64 = 0;
        loop {
            let t5 = sx((prev_v1 as u32).wrapping_add(1));

            // One segment: coefs = world * seg->coef (the old VU0 row combination).
            let world_m: Mat4 = [
                rdq(c, frame),
                rdq(c, frame.wrapping_add(0x10)),
                rdq(c, frame.wrapping_add(0x20)),
                rdq(c, frame.wrapping_add(0x30)),
            ];
            let coef_src: Mat4 = [
                rdq(c, seg.wrapping_add(SEG_COEF)),
                rdq(c, seg.wrapping_add(SEG_COEF + 0x10)),
                rdq(c, seg.wrapping_add(SEG_COEF + 0x20)),
                rdq(c, seg.wrapping_add(SEG_COEF + 0x30)),
            ];
            let coefs: Mat4 = [
                row_combine(&world_m, coef_src[0]),
                row_combine(&world_m, coef_src[1]),
                row_combine(&world_m, coef_src[2]),
                row_combine(&world_m, coef_src[3]),
            ];

            let query = rdq(c, point);

            // pos = eval(0); best = |point - pos|.
            let mut pos = row_combine(&coefs, [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE]);
            let first_diff = vu_sub(query, pos);
            let mut best = FpuF32(vu_length(first_diff).0);
            let mut best_index = 0u32;

            // Samples k = 1..4: the nearest point on each chord.
            for k in 1..=4u32 {
                let t = FpuF32::from_i32(k as i32) * F_025;
                let t2 = t * t;
                let t3 = t * t2;
                let probe = [VuF32(t3.0), VuF32(t2.0), VuF32(t.0), VuF32::ONE];
                let next = row_combine(&coefs, probe);
                let dir = vu_sub(next, pos);
                let diff = vu_sub(query, pos);
                let dot1 = vu_dot(diff, dir);
                let dot2 = vu_dot(dir, dir);
                let u = FpuF32(dot1.0).div(FpuF32(dot2.0));
                let u_clamped = if FpuF32::ZERO.le(u) {
                    u.min(FpuF32::ONE)
                } else {
                    FpuF32::ZERO
                };
                let scaled = [
                    dir[0] * VuF32(u_clamped.0),
                    dir[1] * VuF32(u_clamped.0),
                    dir[2] * VuF32(u_clamped.0),
                    dir[3] * VuF32(u_clamped.0),
                ];
                let cand = vu_add(pos, scaled);
                let dist = FpuF32(vu_length(vu_sub(query, cand)).0);
                if dist.lt(best) {
                    best = dist;
                    best_index = k;
                }
                pos = next;
                if k < 4 && event_due(c) {
                    deliver_event_here(c, SAMPLE_LOOP_HEAD);
                }
            }

            // Golden-section search inside the best sample's bracket.
            let bracket_off = best_index.wrapping_shl(2);
            let mut a = FpuF32(c.bus.read32(BRACKET_LO.wrapping_add(bracket_off)));
            let mut b = FpuF32(c.bus.read32(BRACKET_HI.wrapping_add(bracket_off)));
            let b_minus_a = b - a;
            let tc_delta = b_minus_a * GOLDEN_381966;
            let td_delta = b_minus_a * GOLDEN_618034;
            let mut tc = a + tc_delta;
            let mut td = a + td_delta;

            let b2 = b * b;
            let b3 = b * b2;
            let tc2 = tc * tc;
            let tc3 = tc * tc2;
            let td2 = td * td;
            let td3 = td * td2;

            let point_tc = row_combine(
                &coefs,
                [VuF32(tc3.0), VuF32(tc2.0), VuF32(tc.0), VuF32::ONE],
            );
            let mut fc = FpuF32(vu_length(vu_sub(point_tc, query)).0);
            let point_td = row_combine(
                &coefs,
                [VuF32(td3.0), VuF32(td2.0), VuF32(td.0), VuF32::ONE],
            );
            let mut fd = FpuF32(vu_length(vu_sub(point_td, query)).0);
            let point_b = row_combine(&coefs, [VuF32(b3.0), VuF32(b2.0), VuF32(b.0), VuF32::ONE]);
            let mut last_point = point_b;
            let mut last_t = td;
            let mut last_dist = fd;

            let mut iter: u32 = 0;
            loop {
                if !((iter as i64) < 24) {
                    break;
                }
                let width = (b - a).abs();
                if width.le(GOLDEN_EPS) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, GOLDEN_LOOP_HEAD);
                }
                if fd.lt(fc) {
                    // fd < fc: a = tc, tc = td, td = tc * 0.618 + b * 0.382.
                    a = tc;
                    let f2 = b * GOLDEN_381966;
                    tc = td;
                    let f1 = tc * GOLDEN_618034;
                    fc = fd;
                    td = f1 + f2;
                    let td2 = td * td;
                    let td3 = td * td2;
                    let point = row_combine(
                        &coefs,
                        [VuF32(td3.0), VuF32(td2.0), VuF32(td.0), VuF32::ONE],
                    );
                    let dist = FpuF32(vu_length(vu_sub(point, query)).0);
                    fd = dist;
                    last_point = point;
                    last_t = td;
                    last_dist = fd;
                } else {
                    // b = td, td = tc, tc = tc * 0.618 + a * 0.382.
                    b = td;
                    let f2 = a * GOLDEN_381966;
                    td = tc;
                    let f1 = td * GOLDEN_618034;
                    fd = fc;
                    tc = f1 + f2;
                    let tc2 = tc * tc;
                    let tc3 = tc * tc2;
                    let point = row_combine(
                        &coefs,
                        [VuF32(tc3.0), VuF32(tc2.0), VuF32(tc.0), VuF32::ONE],
                    );
                    let dist = FpuF32(vu_length(vu_sub(point, query)).0);
                    fc = dist;
                    last_point = point;
                    last_t = tc;
                    last_dist = fc;
                }
                iter = iter.wrapping_add(1);
            }

            // Record the hit when it is the first or the closest so far.
            let record = if c.lw(found) == 0 {
                true
            } else {
                let best_bits = rd32(c, best_dist);
                last_dist.lt(FpuF32(best_bits))
            };
            if record {
                let two_t = last_t + last_t;
                c.sw(found, 1);
                c.sw(best_dist, last_dist.0 as u64);
                let h = hit;
                c.sw(h.wrapping_add(0x44), 2);
                c.sw(h.wrapping_add(0x54), 0);
                c.sw(h.wrapping_add(0x50), 0);
                c.sw(h.wrapping_add(0x58), 0);
                c.sw(h.wrapping_add(0x5c), 0xffff_ffff);
                c.sw(h.wrapping_add(0x60), 0xffff_ffff);
                c.sw(h.wrapping_add(0x64), 0xffff_ffff);
                c.sw(h.wrapping_add(0x4c), 0xffff_ffff);
                let zero_a = rdq(c, VEC_ZERO);
                // The tangent is the derivative at t: (3 t^2, 2 t, 1, 0).
                let three_t2 = last_t * (last_t * F_3);
                wrq(c, h.wrapping_add(0x20), zero_a);
                let zero_b = rdq(c, VEC_ZERO);
                wrq(c, h, last_point);
                wrq(c, h.wrapping_add(0x30), zero_b);
                c.sw(h.wrapping_add(0x68), 0);
                c.sw(h.wrapping_add(0x6c), 0);
                c.sw(h.wrapping_add(0x70), 0);
                let tangent = row_combine(
                    &coefs,
                    [VuF32(three_t2.0), VuF32(two_t.0), VuF32::ONE, VuF32::ZERO],
                );
                let norm = vu_dot(tangent, tangent);
                let inv = VuF32::rsqrt(VuF32::ONE, norm);
                let unit = [
                    tangent[0] * inv,
                    tangent[1] * inv,
                    tangent[2] * inv,
                    tangent[3] * inv,
                ];
                wrq(c, h.wrapping_add(0x10), unit);
                let id = rd32(c, spline.wrapping_add(SPLINE_ID));
                c.sw(h.wrapping_add(0x4c), id as u64);
                let inst = rd32(c, this.wrapping_add(RAIL_INSTANCE));
                c.sw(h.wrapping_add(0x50), inst as u64);
                let bone = rd32(c, this.wrapping_add(RAIL_BONE));
                c.sw(h.wrapping_add(0x68), last_t.0 as u64);
                c.sw(h.wrapping_add(0x5c), bone as u64);
                c.sw(h.wrapping_add(0x58), spline as u64);
                c.sw(h.wrapping_add(0x54), 0);
            }

            let next_seg = rd32(c, seg.wrapping_add(SEG_NEXT));
            prev_v1 = t5;
            let loop_segs = c.lw(spline.wrapping_add(SPLINE_NUM_SEGS)) as i64;
            let more = (prev_v1 as i64) < loop_segs;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SEGMENT_LOOP_HEAD);
            }
            seg = next_seg;
        }
        Ok(0)
    })
}

// --- RailModifier_GetWorldMatrix (0x35c5a0). --------------------------------------------------

/// `void RailModifier_GetWorldMatrix(RailModifier* self, Matrix* m)` (0x35c5a0): fetch the
/// instance's node matrix into `m` and replace it with `localMatrix(+0x50) * nodeMatrix` using the
/// old VU0 row combination. `m_full` is the whole incoming `a1` lane (forwarded unchanged as `a2`
/// to `Instance_GetNodeMatrix`, while the matrix writes use its low 32 bits).
pub fn rail_modifier_get_world_matrix(c: &mut Cpu, this: u32, m_full: u64) -> R<()> {
    let m = m_full as u32;
    let inst = c.lw(this.wrapping_add(RAIL_INSTANCE));
    let bone = c.lw(this.wrapping_add(RAIL_BONE));
    call_full(
        c,
        INSTANCE_GET_NODE_MATRIX,
        [inst, bone, m_full, 0, 0, 0, 0, 0],
    )?;
    let node: Mat4 = [
        rdq(c, m),
        rdq(c, m.wrapping_add(0x10)),
        rdq(c, m.wrapping_add(0x20)),
        rdq(c, m.wrapping_add(0x30)),
    ];
    let local: Mat4 = [
        rdq(c, this.wrapping_add(RAIL_LOCAL_MATRIX)),
        rdq(c, this.wrapping_add(RAIL_LOCAL_MATRIX + 0x10)),
        rdq(c, this.wrapping_add(RAIL_LOCAL_MATRIX + 0x20)),
        rdq(c, this.wrapping_add(RAIL_LOCAL_MATRIX + 0x30)),
    ];
    let result: Mat4 = [
        row_combine(&node, local[0]),
        row_combine(&node, local[1]),
        row_combine(&node, local[2]),
        row_combine(&node, local[3]),
    ];
    for (row, value) in result.into_iter().enumerate() {
        wrq(c, m.wrapping_add(0x10 * row as u32), value);
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_railmodifier_find_closest_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = railmodifier_find_closest_point(
        c,
        arg64(c, 0),
        arg(c, 3),
        arg64(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
    );
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rail_modifier_get_world_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_get_world_matrix(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_c698,
        a_railmodifier_find_closest_point,
        "RailModifier_FindClosestPoint",
    ),
    (
        0x0035_c5a0,
        a_rail_modifier_get_world_matrix,
        "RailModifier_GetWorldMatrix",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_6`).
    const GATE: u32 = DATA + 0x2d80;
    const MAGIC: u32 = 0x5e22_0029;

    /// This module's fixture range: DATA + 0xe_0000 .. DATA + 0x12_0000.
    const F: u32 = DATA + 0xe_0000;
    const CFG_MATRIX: u32 = F + 0x10;
    const SELF: u32 = F + 0x100;
    const POINT: u32 = F + 0x200;
    const FOUND: u32 = F + 0x300;
    const DIST: u32 = F + 0x304;
    const HIT: u32 = F + 0x400;
    const OUT: u32 = F + 0x600;
    const SELF_WM: u32 = F + 0x700;
    const WORLD: u32 = F + 0x800;
    const SETS: u32 = F + 0x1000;
    const SET: u32 = F + 0x1800;
    const REFS: u32 = F + 0x2000;
    const SPLINE: u32 = F + 0x3000;
    const SEGS: u32 = F + 0x4000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn f32bits(v: f32) -> u32 {
        v.to_bits()
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn fake_get_world_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_world_matrix),
                ssx3_ee::s11::f_0035c5a0__generated,
            );
        }
        let dst = c.g[A1][0] as u32;
        for i in 0..16u32 {
            let v = c.bus.read32(CFG_MATRIX + 4 * i);
            c.bus.write32(dst.wrapping_add(4 * i), v);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_instance_get_node_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_instance_get_node_matrix),
                ssx3_ee::s11::f_0034fed8__generated,
            );
        }
        let dst = c.g[A2][0] as u32;
        for i in 0..16u32 {
            let v = c.bus.read32(CFG_MATRIX + 4 * i);
            c.bus.write32(dst.wrapping_add(4 * i), v);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035C5A0),
            fake_get_world_matrix,
            prev_cell(fake_get_world_matrix),
        );
        hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FED8),
            fake_instance_get_node_matrix,
            prev_cell(fake_instance_get_node_matrix),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    fn old_find_closest_point(c: &mut Cpu) {
        ssx3_ee::s11::f_0035c698__generated(c);
    }

    fn new_find_closest_point(c: &mut Cpu) {
        a_railmodifier_find_closest_point(c);
    }

    fn old_get_world_matrix(c: &mut Cpu) {
        ssx3_ee::s11::f_0035c5a0__generated(c);
    }

    fn new_get_world_matrix(c: &mut Cpu) {
        a_rail_modifier_get_world_matrix(c);
    }

    // --- RailModifier_FindClosestPoint. --------------------------------------------------------
    // Branches: world lookup missing set / missing ref / mask mismatch / zero segments / one to
    // three segments; sample chord closer and not closer; golden-section immediate tolerance
    // break, normal tolerance break, 24-step limit, and both fd < fc and fd >= fc updates; all
    // five best-sample bracket indices; first-hit, closer-hit and no-record branches; record hit
    // across one to three segments with a later segment both closer and not closer; all record
    // fields including non-unit tangent normalisation. Brackets cover zero width, [0,1], wide
    // [-1000,1000] and per-index values. The 60 Hz fixtures never make an event due.

    #[test]
    fn rail_modifier_find_closest_point_boundary() {
        fakes::boundary(
            old_find_closest_point,
            new_find_closest_point,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_c698);

                // The old body's `.lit4` factors.
                put32(c, GAME_GP.wrapping_sub(0x2a0c), 0x3ec3_910c);
                put32(c, GAME_GP.wrapping_sub(0x2a08), 0x3f1e_377a);
                put32(c, GAME_GP.wrapping_sub(0x2a04), 0x3a03_126f);

                // World tables: gp+0x16c8 -> cell -> world -> sets.
                put32(c, GAME_GP.wrapping_add(0x16c8), WORLD);
                put32(c, WORLD, WORLD + 0x10);
                put32(c, WORLD.wrapping_add(0x10 + WORLD_SETS), SETS);

                // Identity world matrix for the fake RailModifier_GetWorldMatrix.
                for row in 0..4u32 {
                    for col in 0..4u32 {
                        let v = if row == col { f32bits(1.0) } else { 0 };
                        put32(c, CFG_MATRIX + 0x10 * row + 4 * col, v);
                    }
                }
                for i in 0..0x40 / 4 {
                    put32(c, SETS + 4 * i, 0);
                }
                for i in 0..0x40 / 4 {
                    put32(c, REFS + 4 * i, 0);
                }

                let set_idx = seed % 7;
                let ref_idx = (seed / 7) % 5;
                let lookup_mode = seed % 8;
                let normal = lookup_mode >= 4;
                let n = seed / 8;
                let slot = n * 4 + (seed & 3);
                let qmod = slot % 6;
                let bracket_mode = (slot / 2) % 4;
                let num_segs = if normal { 1 + ((slot + 1) % 3) } else { 0 };
                let found_mode = (slot / 4) % 4;

                put32(c, SELF + RAIL_REF, (ref_idx << 8) | set_idx);
                put32(c, SELF + RAIL_BONE, r.next_u32());
                put32(c, SELF + RAIL_INSTANCE, F + 0x900);

                // Query masks.
                let (query_mask, spline_mask) = match lookup_mode {
                    2 => (0x2222_2222u32, 0x1111_1111u32),
                    3 => (0xffff_ffffu32, 0x8000_0001u32),
                    _ if normal => (0xffff_ffffu32, 0x8000_0001 | (seed as u32 & 0xfe)),
                    _ => (0xffff_ffffu32, 0x1111_1111u32),
                };

                match lookup_mode {
                    0 => {
                        // sets[set_idx] = 0
                    }
                    1 => {
                        put32(c, SETS + 4 * set_idx, SET);
                        put32(c, SET + MODEL_SET_REFS, REFS);
                        put32(c, REFS + 4 * ref_idx, 0x0000_0055);
                    }
                    _ => {
                        put32(c, SETS + 4 * set_idx, SET);
                        put32(c, SET + MODEL_SET_REFS, REFS);
                        put32(c, REFS + 4 * ref_idx, ((SPLINE >> 2) << 8) | 0x33);
                        put32(c, SPLINE + SPLINE_MASK, spline_mask);
                        put32(c, SPLINE + SPLINE_NUM_SEGS, num_segs);
                        put32(c, SPLINE + SPLINE_SEGS, SEGS);
                        put32(c, SPLINE + SPLINE_ID, 0x1234_0000 ^ seed);
                    }
                }

                // Bracket tables.
                for i in 0..5u32 {
                    let (lo, hi) = match bracket_mode {
                        0 => (0.5f32, 0.5f32),
                        1 => (0.0f32, 1.0f32),
                        2 => (-1000.0f32, 1000.0f32),
                        _ => (-0.5 + 0.1 * i as f32, 0.5 + 0.25 * i as f32),
                    };
                    put32(c, BRACKET_LO + 4 * i, f32bits(lo));
                    put32(c, BRACKET_HI + 4 * i, f32bits(hi));
                }
                // Non-unit zero-quad sentinel (the old body copies this 16-byte quad into the hit).
                for i in 0..4u32 {
                    put32(c, VEC_ZERO + 4 * i, f32bits(2.0 + i as f32));
                }

                // Query point, lying on segment 0's line through the origin.
                let qx = match qmod {
                    0 => -1.0f32,
                    1 => 0.3,
                    2 => 0.7,
                    3 => 2.0,
                    4 => 12.0,
                    _ => 0.1,
                };
                put32(c, POINT, f32bits(qx));
                put32(c, POINT + 4, f32bits(0.5 * qx));
                put32(c, POINT + 8, f32bits(-0.25 * qx));
                put32(c, POINT + 12, f32bits(1.0));

                // Segments: p(t) = [t + 10*s, 0.5t, -0.25t, 1], every other time with random
                // square and cubic terms (a curved rail).
                let curved = r.next_u32() & 1 == 1;
                for s in 0..3u32 {
                    let seg = SEGS + 0x100 * s;
                    for col in 0..4u32 {
                        let bend = curved && col < 3;
                        let cubic = if bend { r.f32(4.0) } else { 0 };
                        let square = if bend { r.f32(4.0) } else { 0 };
                        put32(c, seg + SEG_COEF + 4 * col, cubic);
                        put32(c, seg + SEG_COEF + 0x10 + 4 * col, square);
                    }
                    put32(c, seg + SEG_COEF + 0x20, f32bits(1.0));
                    put32(c, seg + SEG_COEF + 0x24, f32bits(0.5));
                    put32(c, seg + SEG_COEF + 0x28, f32bits(-0.25));
                    put32(c, seg + SEG_COEF + 0x2c, 0);
                    put32(c, seg + SEG_COEF + 0x30, f32bits(10.0 * s as f32));
                    put32(c, seg + SEG_COEF + 0x34, 0);
                    put32(c, seg + SEG_COEF + 0x38, 0);
                    put32(c, seg + SEG_COEF + 0x3c, f32bits(1.0));
                    put32(c, seg + SEG_NEXT, seg + 0x100);
                }

                fill(c, &mut r, HIT, 0x80 / 4);
                match found_mode {
                    0 => {
                        put32(c, FOUND, 0);
                        put32(c, DIST, r.next_u32());
                    }
                    1 => {
                        put32(c, FOUND, 1);
                        put32(c, DIST, f32bits(0.01));
                    }
                    2 => {
                        put32(c, FOUND, 1);
                        put32(c, DIST, f32bits(1.0e6));
                    }
                    _ => {
                        put32(c, FOUND, 1);
                        put32(c, DIST, 0);
                    }
                }

                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = high_bits(&mut r, seed / 2) | POINT as u64;
                c.g[T0][0] = sx(query_mask);
                c.g[T1][0] = sx(FOUND);
                c.g[T2][0] = sx(DIST);
                c.g[T3][0] = sx(HIT);
            },
        );
    }

    // --- RailModifier_GetWorldMatrix. ----------------------------------------------------------
    // Straight-line: one Instance_GetNodeMatrix call with the sign-extended instance/bone words
    // and the whole incoming matrix-pointer lane (a2), then the VU0 row combination written back
    // over the matrix. Fixture covers normal, sign-bit, and high-word pointer lanes; edge floats
    // for both matrices.

    #[test]
    fn rail_modifier_get_world_matrix_boundary() {
        fakes::boundary(
            old_get_world_matrix,
            new_get_world_matrix,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_c5a0);

                for i in 0..16u32 {
                    put32(c, CFG_MATRIX + 4 * i, r.edge_f32());
                }
                fill(c, &mut r, SELF_WM, 0x100 / 4);
                for i in 0..16u32 {
                    put32(c, SELF_WM + RAIL_LOCAL_MATRIX + 4 * i, r.edge_f32());
                }
                let bone = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => u32::MAX,
                    3 => 0x8000_0000,
                    4 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                let inst = match seed % 3 {
                    0 => F + 0x900,
                    1 => 0x8000_0000 | (F + 0x900),
                    _ => r.next_u32(),
                };
                put32(c, SELF_WM + RAIL_BONE, bone);
                put32(c, SELF_WM + RAIL_INSTANCE, inst);
                fill(c, &mut r, OUT, 0x40 / 4);

                c.g[A0][0] = high_bits(&mut r, seed) | SELF_WM as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | OUT as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
