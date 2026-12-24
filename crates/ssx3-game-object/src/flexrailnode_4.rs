//! `flexrailnode_4` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexrailnode-4`): the spring rail's instance placement, segment-matrix
//! rebuild and contact-velocity accumulator, and the empty flag render leaf.
//!
//! The rail, element array, world table and the static spline basis at `0x004f_fac0` stay in
//! guest RAM at their real layouts and are reached through the named offsets below. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included), so the call logs match the generated bodies'.
//!
//! Accepted Rule 4 bridge: `SpringRail_InitPosFromInstance` builds the old `0x70`-byte frame and
//! lends its `0x40`-byte matrix area to `Instance_GetNodeMatrix` (0x0034_fed8), whose installed
//! typed owner (`instancenode`) always writes all `0x40` bytes on every path; the body reads the
//! translation row at `frame+0x30..frame+0x3f` and stores it to `node+0`.
//!
//! Floats: `SpringRail_v48` performs the old three VU0 MAC passes (`mula`, `madda`, `madda`,
//! `madd`) through [`VuF32`] in the original lane order and transposes the completed 4x4 matrix;
//! the basis rows are read from guest RAM at `0x004f_fac0` each pass.
//! `cSpringRailNode_updateIntersectInfo` reproduces the old VU0
//! `sub`/`opmula`/`opmsub`/`vsub.w`/`add` chain lane by lane through [`VuF32`].
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted placement matrix frame), the old VU0/VF/ACC leftovers and scratch stack spills of
//! `SpringRail_v48`/`cSpringRailNode_updateIntersectInfo`, event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due), stale
//! argument registers for callees that ignore them, and incidental `v0` leftovers on void paths.
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::VuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const INSTANCE_GET_NODE_MATRIX: u32 = 0x0034_fed8;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `SpringRail` / `cSpringRailNode` fields: count, matrix array and element array.
const RAIL_COUNT: u32 = 0x20;
const RAIL_MATS: u32 = 0x50;
const RAIL_ELEMS: u32 = 0x70;

/// Spring element stride (`0x60` bytes) and the component offsets read by `SpringRail_v48`.
const ELEM_STRIDE: u32 = 0x60;
const SPLINE_BASIS: u32 = 0x004f_fac0;
const MATRIX_ROW_BYTES: u32 = 0x10;
const ONE_BITS: u32 = 0x3f80_0000;

/// `Instance` handle fields for the placement lookup and its world table.
const NODE_MODEL_ID: u32 = 0x50;
const NODE_BONE: u32 = 0x54;
const WORLD_SETS: u32 = 0x08;
const MODEL_SET_REFS: u32 = 0x1c;

/// Contact pass: node position/accumulator/index, element axis and loop back edge.
const INTERSECT_NODE_POS: u32 = 0x00;
const INTERSECT_NODE_ACC: u32 = 0x20;
const INTERSECT_ELEM_AXIS: u32 = 0x30;
const INTERSECT_NODE_IDX: u32 = 0x64;
const INTERSECT_LOOP_HEAD: u32 = 0x0034_a850;
const MATS_LOOP_HEAD: u32 = 0x0034_a248;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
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

/// The old VU0 `mula` / `madda` / `madda` / `madd` sequence: `rows[l]` combined with the four
/// lanes of `v` in order.
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// The VU0 cross product `a x b` with the `w` lane zero (`opmula` / `opmsub` + `vsub.w`).
#[inline]
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

// --- SpringRail_InitPosFromInstance. ----------------------------------------------------------

/// `void SpringRail_InitPosFromInstance(SpringRail* self, Node* node)` (0x34a028): look the
/// node's instance id (`node + 0x50`: low byte, then the rest) up through the world's two-level
/// table, fetch its bone matrix (`node + 0x54`) through `Instance_GetNodeMatrix` into the old
/// frame's matrix area, and copy the translation row to `node + 0`.
pub fn spring_rail_init_pos_from_instance(c: &mut Cpu, _this_full: u64, node_full: u64) -> R<()> {
    let node = node_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let world_ptr = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
        let world = c.lw(world_ptr as u32);
        let inst_id = c.lw(node.wrapping_add(NODE_MODEL_ID));
        let sets = c.lw((world as u32).wrapping_add(WORLD_SETS));
        let idx0 = ((inst_id as u32) & 0xff).wrapping_shl(2);
        let set_ptr = c.lw((sets as u32).wrapping_add(idx0));
        let mut model: u64 = 0;
        if set_ptr != 0 {
            let refs = c.lw((set_ptr as u32).wrapping_add(MODEL_SET_REFS));
            let idx1 = ((inst_id as u32) >> 8).wrapping_shl(2);
            let ref_val = c.lw((refs as u32).wrapping_add(idx1));
            let p = (ref_val as u32) >> 8;
            if p != 0 {
                model = sx(p.wrapping_shl(2));
            }
        }
        let bone = c.lw(node.wrapping_add(NODE_BONE));
        call_full(
            c,
            INSTANCE_GET_NODE_MATRIX,
            [model, bone, sx(frame), 0, 0, 0, 0, 0],
        )?;
        let row = rdq(c, frame.wrapping_add(0x30));
        wrq(c, node, row);
        Ok(())
    })
}

// --- SpringRail_v48. --------------------------------------------------------------------------

/// One component pass of the spline matrix build: combine the four basis rows loaded from guest
/// RAM at `SPLINE_BASIS` with the component words at `sources` in the old VU0 order.
fn spline_component(c: &mut Cpu, sources: [u32; 4]) -> V4 {
    let basis = [
        rdq(c, SPLINE_BASIS),
        rdq(c, SPLINE_BASIS.wrapping_add(MATRIX_ROW_BYTES)),
        rdq(c, SPLINE_BASIS.wrapping_add(2 * MATRIX_ROW_BYTES)),
        rdq(c, SPLINE_BASIS.wrapping_add(3 * MATRIX_ROW_BYTES)),
    ];
    let mut v = [VuF32::ZERO; 4];
    for i in 0..4 {
        v[i] = VuF32(rd32(c, sources[i]));
    }
    row_combine(basis, v)
}

/// Build the x/y/z spline rows from the four position vectors at `pos` and store the transposed
/// 4x4 matrix at `mat`; row 3 is `(0, 0, 0, 1.0)`.
fn build_matrix(c: &mut Cpu, mat: u32, pos: [u32; 4]) {
    let x = spline_component(c, pos);
    let y = spline_component(
        c,
        [
            pos[0].wrapping_add(4),
            pos[1].wrapping_add(4),
            pos[2].wrapping_add(4),
            pos[3].wrapping_add(4),
        ],
    );
    let z = spline_component(
        c,
        [
            pos[0].wrapping_add(8),
            pos[1].wrapping_add(8),
            pos[2].wrapping_add(8),
            pos[3].wrapping_add(8),
        ],
    );
    let rows: [V4; 4] = [
        x,
        y,
        z,
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32(ONE_BITS)],
    ];
    // The old body writes the rows to `mat`, then transposes them in place with the MMI
    // pextlw/pextuw/pcpyld/pcpyud sequence.
    for (r, row) in rows.into_iter().enumerate() {
        wrq(c, mat.wrapping_add(MATRIX_ROW_BYTES * r as u32), row);
    }
    let out: [V4; 4] = std::array::from_fn(|r| std::array::from_fn(|col| rows[col][r]));
    for (r, row) in out.into_iter().enumerate() {
        wrq(c, mat.wrapping_add(MATRIX_ROW_BYTES * r as u32), row);
    }
}

/// `void SpringRail_v48(SpringRail* self)` (0x34a0b0): rebuild the per-segment matrices
/// (`Mats`, 0x40 bytes each, at `self + 0x50`) from the spring elements (0x60 bytes each at
/// `self + 0x70`): the first segment from elements 0..2, the middle ones from `i-1..i+2` while
/// `i < count - 2`, then the last from `i-1, i, i+1, i+1`. Each segment is the three VU0 basis
/// transforms and an in-place transpose.
pub fn spring_rail_v48(c: &mut Cpu, this: u32) {
    let elems = rd32(c, this.wrapping_add(RAIL_ELEMS));
    let mats = rd32(c, this.wrapping_add(RAIL_MATS));
    build_matrix(
        c,
        mats,
        [
            elems,
            elems,
            elems.wrapping_add(ELEM_STRIDE),
            elems.wrapping_add(2 * ELEM_STRIDE),
        ],
    );

    let mut index: u32 = 1;
    let mut node_off: u32 = ELEM_STRIDE;
    let eff = sx(rd32(c, this.wrapping_add(RAIL_COUNT)).wrapping_sub(2));
    if (sx(index) as i64) < (eff as i64) {
        loop {
            let nodes = rd32(c, this.wrapping_add(RAIL_ELEMS));
            let mats = rd32(c, this.wrapping_add(RAIL_MATS));
            let mat = mats.wrapping_add(index.wrapping_shl(6));
            let base = nodes.wrapping_add(node_off);
            build_matrix(
                c,
                mat,
                [
                    base.wrapping_sub(ELEM_STRIDE),
                    base,
                    base.wrapping_add(ELEM_STRIDE),
                    base.wrapping_add(2 * ELEM_STRIDE),
                ],
            );

            let eff = sx(rd32(c, this.wrapping_add(RAIL_COUNT)).wrapping_sub(2));
            index = sx(index.wrapping_add(1)) as u32;
            let more = (sx(index) as i64) < (eff as i64);
            node_off = node_off.wrapping_add(ELEM_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MATS_LOOP_HEAD);
            }
        }
    }

    // Last segment (index = max(1, count - 2)): the end position is repeated.
    let nodes = rd32(c, this.wrapping_add(RAIL_ELEMS));
    let mats = rd32(c, this.wrapping_add(RAIL_MATS));
    let mat = mats.wrapping_add(index.wrapping_shl(6));
    let base = nodes.wrapping_add(index.wrapping_mul(ELEM_STRIDE));
    build_matrix(
        c,
        mat,
        [
            base.wrapping_sub(ELEM_STRIDE),
            base,
            base.wrapping_add(ELEM_STRIDE),
            base.wrapping_add(ELEM_STRIDE),
        ],
    );
}

// --- cSpringRailNode_updateIntersectInfo. -----------------------------------------------------

/// `void cSpringRailNode_updateIntersectInfo(self, node)` (0x34a838): unless `node->Seg`
/// (`+0x64`) is negative, add for each element `i <= Seg` the cross product of
/// `node->pos - elems[i].pos` with `elems[i].axis` (`+0x30`) onto `node->acc` (`+0x20`).
pub fn c_spring_rail_node_update_intersect_info(c: &mut Cpu, this: u32, node: u32) {
    let idx = c.lw(node.wrapping_add(INTERSECT_NODE_IDX));
    if (idx as i64) < 0 {
        return;
    }
    let mut count: u32 = 0;
    let mut off: u32 = 0;
    let mut elems = rd32(c, this.wrapping_add(RAIL_ELEMS));
    loop {
        count = sx(count.wrapping_add(1)) as u32;
        let elem = elems.wrapping_add(off);
        let pos = rdq(c, node.wrapping_add(INTERSECT_NODE_POS));
        let epos = rdq(c, elem);
        let d = vsub(pos, epos);
        let elems2 = rd32(c, this.wrapping_add(RAIL_ELEMS));
        let elem2 = elems2.wrapping_add(off);
        off = off.wrapping_add(ELEM_STRIDE);
        let axis = rdq(c, elem2.wrapping_add(INTERSECT_ELEM_AXIS));
        let cross = vcross(d, axis);
        let acc = rdq(c, node.wrapping_add(INTERSECT_NODE_ACC));
        wrq(c, node.wrapping_add(INTERSECT_NODE_ACC), vadd(acc, cross));

        let idx_now = c.lw(node.wrapping_add(INTERSECT_NODE_IDX));
        let finished = (idx_now as i64) < (sx(count) as i64);
        if !finished {
            elems = rd32(c, this.wrapping_add(RAIL_ELEMS));
            if event_due(c) {
                deliver_event_here(c, INTERSECT_LOOP_HEAD);
            }
            continue;
        }
        break;
    }
}

// --- Flag_Render. ------------------------------------------------------------------------------

/// `void Flag_Render(Flag* self)` (0x34af18): empty leaf.
pub fn flag_render() {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spring_rail_init_pos_from_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_init_pos_from_instance(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spring_rail_v48(c: &mut Cpu) {
    spring_rail_v48(c, arg(c, 0));
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_c_spring_rail_node_update_intersect_info(c: &mut Cpu) {
    c_spring_rail_node_update_intersect_info(c, arg(c, 0), arg(c, 1));
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_flag_render(c: &mut Cpu) {
    flag_render();
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_a028,
        a_spring_rail_init_pos_from_instance,
        "SpringRail_InitPosFromInstance",
    ),
    (0x0034_a0b0, a_spring_rail_v48, "SpringRail_v48"),
    (
        0x0034_a838,
        a_c_spring_rail_node_update_intersect_info,
        "cSpringRailNode_updateIntersectInfo",
    ),
    (0x0034_af18, a_flag_render, "Flag_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word, magic and fixture range (DATA + 0xb_0000 .. DATA + 0xb_9000).
    const GATE: u32 = DATA + 0x2c40;
    const MAGIC: u32 = 0x5e22_0015;
    const F: u32 = DATA + 0xb_0000;
    const WCELL: u32 = F + 0x8000;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_world_body(c: &mut Cpu) {
        c.g[V0][0] = sx(WCELL);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_node_matrix_body(c: &mut Cpu) {
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let out = c.g[A2][0] as u32;
        for i in 0..16u32 {
            let w = fakes::mix(a0 ^ (a1.rotate_left(17)) ^ i as u64) as u32;
            c.bus.write32(out.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world),
                ssx3_ee::s09::f_002d1bd8__generated,
            );
        }
        fake_world_body(c);
    }

    fn fake_node_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_node_matrix),
                ssx3_ee::s11::f_0034fed8__generated,
            );
        }
        fake_node_matrix_body(c);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BD8),
                fake_world,
                prev_cell(fake_world),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FED8),
                fake_node_matrix,
                prev_cell(fake_node_matrix),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- SpringRail_InitPosFromInstance. -------------------------------------------------------
    // Branches: first-level set pointer zero (no model call path, model 0); set present with the
    // second-level word shifted out to zero (both all-zero and a nonzero low byte); set and refs
    // present (model pointer passed in a0 to `Instance_GetNodeMatrix`); low-byte/high-byte id
    // combinations 0..7; fake bone matrix writes all four rows and the translation row is copied
    // to node+0.

    pair_void!(
        old_spring_rail_init_pos,
        new_spring_rail_init_pos,
        ssx3_ee::s11::f_0034a028__generated,
        a_spring_rail_init_pos_from_instance
    );

    #[test]
    fn spring_rail_init_pos_from_instance_boundary() {
        const ENTRY: u32 = 0x0034_a028;
        fakes::boundary(
            old_spring_rail_init_pos,
            new_spring_rail_init_pos,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let node = F;
                let world = F + 0x1000;
                let sets = F + 0x1100;
                let set_obj = F + 0x1300;
                let refs = F + 0x1400;
                let model_marker = F + 0x1707;
                fill(c, &mut r, node, 0x80 / 4);
                fill(c, &mut r, world, 0x20 / 4);
                fill(c, &mut r, sets, 0x400 / 4);
                fill(c, &mut r, set_obj, 0x40 / 4);
                fill(c, &mut r, refs, 0x80 / 4);
                fill(c, &mut r, WCELL, 4);
                let lo = (seed % 8) as u32;
                let hi = ((seed / 8) % 8) as u32;
                c.bus.write32(node + NODE_MODEL_ID, (hi << 8) | lo);
                c.bus.write32(node + NODE_BONE, r.next_u32());
                c.bus.write32(WCELL, world);
                c.bus.write32(world + WORLD_SETS, sets);
                for i in 0..8u32 {
                    c.bus.write32(sets + 4 * i, 0);
                }
                let mode = seed % 5;
                if mode != 0 {
                    c.bus.write32(sets + 4 * lo, set_obj);
                }
                c.bus.write32(set_obj + MODEL_SET_REFS, refs);
                for h in 0..8u32 {
                    let word = match mode {
                        0 => 0,
                        1 => (r.next_u32() & 0xfe) | 1,
                        2 => 0,
                        _ => ((model_marker >> 2) << 8) | (r.next_u32() & 0xff),
                    };
                    c.bus.write32(refs + 4 * h, word);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x800) as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SpringRail_v48. ----------------------------------------------------------------------
    // Leaf. Branches: count 0..3 (middle loop skipped; last matrix still at index 1), 4..6 and 8
    // (middle loop runs 1..5 times), first/middle/last segment paths; random/edge floats for the
    // elements and the guest basis matrix at 0x004f_fac0. Event back-edge not reached at 60 Hz.

    pair_void!(
        old_spring_rail_v48,
        new_spring_rail_v48,
        ssx3_ee::s11::f_0034a0b0__generated,
        a_spring_rail_v48
    );

    #[test]
    fn spring_rail_v48_boundary() {
        const ENTRY: u32 = 0x0034_a0b0;
        fakes::boundary_mapped(
            old_spring_rail_v48,
            new_spring_rail_v48,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let mats = F + 0x2000;
                let elems = F + 0x3000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, mats, 0x400 / 4);
                for i in 0..0x400 / 4 {
                    let v = match seed % 4 {
                        0 => r.edge_f32(),
                        1 => r.next_u32(),
                        _ => r.f32(2.0),
                    };
                    c.bus.write32(elems.wrapping_add(4 * i), v);
                }
                for i in 0..16u32 {
                    let v = match seed % 3 {
                        0 => r.edge_f32(),
                        1 => r.next_u32(),
                        _ => r.f32(2.0),
                    };
                    c.bus.write32(SPLINE_BASIS + 4 * i, v);
                }
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    6 => 6,
                    _ => 8,
                };
                c.bus.write32(this + RAIL_COUNT, count);
                c.bus.write32(this + RAIL_MATS, mats);
                c.bus.write32(this + RAIL_ELEMS, elems);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cSpringRailNode_updateIntersectInfo. -------------------------------------------------
    // Leaf. Branches: negative index (0xffffffff and 0x80000000, early return without touching
    // node+0x20) vs 0..5 (1..6 loop rounds, each reading the element pointer again and writing
    // the accumulated cross product); one seed class aliases node+0x20 with self+0x70 (element
    // pointer field) on a single round; random/edge vector floats. Event back-edge not reached
    // at 60 Hz.

    pair_void!(
        old_intersect,
        new_intersect,
        ssx3_ee::s11::f_0034a838__generated,
        a_c_spring_rail_node_update_intersect_info
    );

    #[test]
    fn c_spring_rail_node_update_intersect_info_boundary() {
        const ENTRY: u32 = 0x0034_a838;
        fakes::boundary_mapped(
            old_intersect,
            new_intersect,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let aliased = seed % 11 == 0;
                let node = if aliased { this + 0x50 } else { F + 0x2000 };
                let elems = F + 0x3000;
                fill(c, &mut r, this, 0x200 / 4);
                if !aliased {
                    fill(c, &mut r, node, 0x80 / 4);
                }
                for i in 0..0x800 / 4 {
                    let v = match seed % 4 {
                        0 => r.edge_f32(),
                        1 => r.next_u32(),
                        _ => r.f32(1.0),
                    };
                    c.bus.write32(elems.wrapping_add(4 * i), v);
                }
                c.bus.write32(this + RAIL_ELEMS, elems);
                let idx = if aliased {
                    0
                } else {
                    match seed % 7 {
                        0 => 0xffff_ffff,
                        1 => 0x8000_0000,
                        2 => 0,
                        3 => 1,
                        4 => 2,
                        5 => 3,
                        _ => r.next_u32() % 6,
                    }
                };
                c.bus.write32(node + INTERSECT_NODE_IDX, idx);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Flag_Render. -------------------------------------------------------------------------
    // Leaf with no branches and no observable effect besides returning to `ra`.

    pair_void!(
        old_flag_render,
        new_flag_render,
        ssx3_ee::s11::f_0034af18__generated,
        a_flag_render
    );

    #[test]
    fn flag_render_boundary() {
        const ENTRY: u32 = 0x0034_af18;
        fakes::boundary_mapped(
            old_flag_render,
            new_flag_render,
            32,
            &|c, seed| {
                prepare(c, seed, ENTRY);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
