//! `splinemodifier_4` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-splinemodifier-4`): the multi-spline modifier constructors/removal and the
//! intersect-info contribution.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back / passed on by the caller; the old register-level bodies stay in `ssx3-game`):
//!
//! - `MultiSplineModifier_ctor_2` (0x0035a118): its `0x70`-byte frame's word at `frame+0` is the
//!   per-model instance id (`a1 = frame+0`, `a2 = 4`) written by the stream virtual read slot
//!   (`vt+0x10`/`vt+0x14`) in the instance loop; the body reads `lw(frame+0)` back and passes it
//!   as `a1` to `InstancesMan_AllocByHandle` (0x003511d0). Frontier: the 4-byte callee-written
//!   instance id at `frame+0`.
//! - `MultiSplineModifier_RemoveNodeInstances` (0x0035a780): `SpatialKey_FromAABB` (0x00328f28)
//!   writes its 16-byte key record at `frame+0..frame+0x10` (`a0 = frame+0`, `a1 = nodes +
//!   i*0x60 + 0x30`); the body reads `frame+4`, `frame+8` and `frame+0xc` back to pick one of
//!   the eight root cells and passes `frame+0` as `a3` to `SpatialHash_Remove` (0x003284b8).
//!   Frontier: the callee-written key record at `frame+0..frame+0x10`.
//! - `RailModifier_ctor_2` (0x0035ba88): its `0xb0`-byte frame's key record at
//!   `frame+0..frame+0x10` is written by `SpatialKey_FromAABB` (0x00328f28) twice. The first call
//!   hashes the 0x20-byte box at `self+0x10`, reads `frame+4/8/c` to select the root cell and
//!   passes `frame+0` as `a3` to `SpatialHash_Insert` (0x00328c20). The second call, in the track
//!   segment loop, hashes the typed-filled 0x20-byte box at `frame+0x10..frame+0x30`, reads the
//!   key words back and passes `frame+0` as `a3` to `SpatialHash_Remove` (0x003284b8). Frontier:
//!   the callee-written key record at `frame+0..frame+0x10` (the box at `frame+0x10..frame+0x30`
//!   is a typed-filled input).
//!
//! Installed body: `MultiSplineModifier_v22` (`updateIntersectInfo`, 0x0035b200) is a leaf with
//! no guest calls. The object, its node array (`this+0x3c`, stride 0x60), its object/matrix
//! pointer array (`this+0x44`), the `tIntersectInfo` record (key at `+0x50`, outputs at
//! `+0x20`/`+0x30`) and the matched object matrix (`obj+0x10`) stay in guest RAM at their real
//! layouts and are read/written through the named offsets below. The scalar curvature branch is
//! [`FpuF32`] in the old `div.s`/`add.s`/`sub.s`/`neg.s`/`abs.s`/`sqrt.s`/`mul.s` order and its
//! comparison uses the PS2 total order; the vector path (normalise, velocity, matrix times
//! angular vector, cross product, and both output additions) is [`VuF32`] in the old VU0
//! `adda`/`madda`/`madd`/`rsqrt`/`mul`/`mula`/`madda`/`madda`/`madd`/`sub`/`opmula`/`opmsub`/`add`
//! order. The small-direction threshold is read from guest memory at `gp-0x2a10` as the old body
//! does. The 16-byte VU loads/stores (`lqc2`/`sqc2`) align down to 16 bytes, matching
//! [`rdq`]/[`wrq`].
//!
//! Not reproduced on purpose: cycle charges, the old `0x60`-byte guest stack frame and saved
//! registers, the VU0 VF/ACC/Q leftovers and the FPU scratch registers, event back-edge delivery
//! timing at the search loop (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), and incidental `v0` leftovers on this void path. Kernel services: none.

use crate::abi::arg;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type V4 = [VuF32; 4];

// --- Guest data and field offsets. -------------------------------------------------------------

/// `MultiSplineModifier`: element/node count, rate, node array, object/matrix pointer array and
/// the per-node stride.
const MS_COUNT: u32 = 0x04;
const MS_RATE: u32 = 0x14;
const MS_NODES: u32 = 0x3c;
const MS_OBJS: u32 = 0x44;
const NODE_STRIDE: u32 = 0x60;

/// One multi-spline node (`sSmNode_AC20`): origin, direction, curvature vector and the two
/// curvature terms.
const NODE_ORIGIN: u32 = 0x00;
const NODE_DIR: u32 = 0x10;
const NODE_Q: u32 = 0x20;
const NODE_FD0: u32 = 0x50;
const NODE_FD4: u32 = 0x54;

/// An object placed on the spline: the transform matrix starts at `+0x10`.
const OBJ_MATRIX: u32 = 0x10;

/// `tIntersectInfo`: contact point, velocity contribution, angular-velocity contribution and the
/// spline-key word matched against the object array.
const INFO_POINT: u32 = 0x00;
const INFO_VEL: u32 = 0x20;
const INFO_ANG: u32 = 0x30;
const INFO_KEY: u32 = 0x50;

/// `gp - 0x2a10`: the small-direction threshold loaded by the scalar branch.
const GP_DIR_THRESHOLD: u32 = 0x2a10;

/// The search loop's event back-edge head.
const SEARCH_LOOP_HEAD: u32 = 0x0035_b238;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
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
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

// --- MultiSplineModifier_v22 (0x0035b200). -----------------------------------------------------

/// `void cMultiSplineModifier::updateIntersectInfo(tIntersectInfo&)` (0x35b200): find the object
/// whose matrix pointer (`this+0x44` array entry) equals the key at `info+0x50`; with that
/// spline node (`this+0x3c`, stride 0x60) build the angular vector from the node's direction and
/// curvature terms (scalar FPU path when `|dir.x| <= threshold`, otherwise the full curvature
/// chain), scale the normalised direction by `this+0x14`, cross the node-to-info delta with the
/// matrix-transformed angular vector, and add the contributions into `info+0x20` and
/// `info+0x30`.
pub fn multi_spline_modifier_v22(c: &mut Cpu, this: u32, info: u32) {
    let count = rd32(c, this.wrapping_add(MS_COUNT)) as i32;
    if count <= 0 {
        return;
    }
    let objs = rd32(c, this.wrapping_add(MS_OBJS));
    let key = rd32(c, info.wrapping_add(INFO_KEY));

    // Linear search for the object whose pointer equals the key (the old loop increments the
    // index after a miss and delivers a due event at the loop head).
    let mut index: i32 = 0;
    if rd32(c, objs) != key {
        index = 1;
        let mut slot = objs;
        loop {
            if !(index < count) {
                return;
            }
            slot = slot.wrapping_add(4);
            if rd32(c, slot) == key {
                break;
            }
            index = index.wrapping_add(1);
            if event_due(c) {
                deliver_event_here(c, SEARCH_LOOP_HEAD);
            }
        }
    }
    // The found path always has `index < count` (the old body checks this again).
    if !(index < count) {
        return;
    }

    let nodes = rd32(c, this.wrapping_add(MS_NODES));
    let node = nodes.wrapping_add((index as u32).wrapping_mul(NODE_STRIDE));

    // Scalar curvature terms. The old body loads the threshold from `gp-0x2a10` and compares
    // `threshold < |dir.x|`; otherwise both results start at 0.0f.
    let threshold = rdf(c, gp_minus(c, GP_DIR_THRESHOLD));
    let dir_x = rdf(c, node.wrapping_add(NODE_DIR));
    let (a, b) = if threshold.lt(dir_x.abs()) {
        let q_y = rdf(c, node.wrapping_add(NODE_Q + 4));
        let q_x = rdf(c, node.wrapping_add(NODE_Q));
        let f7 = q_y.div(dir_x);
        let fd0 = rdf(c, node.wrapping_add(NODE_FD0));
        let sum = q_x + q_y;
        let fd4 = rdf(c, node.wrapping_add(NODE_FD4));
        let dir_y = rdf(c, node.wrapping_add(NODE_DIR + 4));
        let neg_fd0 = -fd0;
        let dir_z = rdf(c, node.wrapping_add(NODE_DIR + 8));
        let total = fd0 + fd4;
        let f4 = dir_y * q_x;
        let f2 = dir_z * sum;
        let sqrt_total = total.sqrt();
        let f5 = FpuF32::ONE.div(sqrt_total);
        let q_z = rdf(c, node.wrapping_add(NODE_Q + 8));
        let f4 = f4.div(fd0);
        let f2 = f2.div(total);
        let f8 = neg_fd0.div(total);
        let f1 = q_z - f2;
        let f7 = f7 - f4;
        let f8 = f8 * f7;
        let f5 = f5 * f1;
        (f5, f8)
    } else {
        (FpuF32::ZERO, FpuF32::ZERO)
    };

    // VU0: normalise the node direction vector (`vf6.x` is `vf0.x + vf0.w == 1.0` in the old
    // add; the dot uses `adda.x` / `madda.x` / `madd.x` with that 1.0).
    let dir = rdq(c, node.wrapping_add(NODE_DIR));
    let squares: V4 = std::array::from_fn(|l| dir[l] * dir[l]);
    let acc = squares[0] + squares[1];
    let acc = VuF32::madd(acc, VuF32::ONE, squares[2]);
    let dot = VuF32::madd(acc, VuF32::ONE, squares[3]);
    let inv = VuF32::rsqrt(VuF32::ONE, dot);
    let norm: V4 = std::array::from_fn(|l| dir[l] * inv);

    let rate_f = rdf(c, this.wrapping_add(MS_RATE));
    let rate = VuF32(rate_f.0);
    // VF5 = normalised direction * rate (VU0 `mul` broadcast of `vf3.x = rate bits`).
    let velocity: V4 = std::array::from_fn(|l| norm[l] * rate);

    // Angular vector `[0, a * rate, b * rate, 0]` with FPU multiplies.
    let wy = a * rate_f;
    let wz = b * rate_f;
    let w: V4 = [VuF32::ZERO, VuF32(wy.0), VuF32(wz.0), VuF32::ZERO];

    // The matched object's matrix (`obj + 0x10`): rows combined with the angular vector in the
    // old `mula` / `madda` / `madda` / `madd` order.
    let entry = rd32(c, objs.wrapping_add((index as u32).wrapping_mul(4)));
    let matrix = entry.wrapping_add(OBJ_MATRIX);
    let mat = [
        rdq(c, matrix),
        rdq(c, matrix.wrapping_add(0x10)),
        rdq(c, matrix.wrapping_add(0x20)),
        rdq(c, matrix.wrapping_add(0x30)),
    ];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        acc[l] = mat[0][l] * w[0];
    }
    for l in 0..4 {
        acc[l] = VuF32::madd(acc[l], mat[1][l], w[1]);
    }
    for l in 0..4 {
        acc[l] = VuF32::madd(acc[l], mat[2][l], w[2]);
    }
    let w_mat: V4 = std::array::from_fn(|l| VuF32::madd(acc[l], mat[3][l], w[3]));

    // Delta = info point - node origin; cross = delta x w_mat (w lane zero).
    let point = rdq(c, info.wrapping_add(INFO_POINT));
    let origin = rdq(c, node.wrapping_add(NODE_ORIGIN));
    let delta: V4 = std::array::from_fn(|l| point[l] - origin[l]);
    let cross = [
        VuF32::msub(delta[1] * w_mat[2], w_mat[1], delta[2]),
        VuF32::msub(delta[2] * w_mat[0], w_mat[2], delta[0]),
        VuF32::msub(delta[0] * w_mat[1], w_mat[0], delta[1]),
        VuF32::ZERO,
    ];
    let add: V4 = std::array::from_fn(|l| velocity[l] + cross[l]);

    // info+0x20 += velocity + cross; info+0x30 += w_mat. Preserve the old store/read order.
    let old_vel = rdq(c, info.wrapping_add(INFO_VEL));
    let new_vel: V4 = std::array::from_fn(|l| old_vel[l] + add[l]);
    wrq(c, info.wrapping_add(INFO_VEL), new_vel);
    let old_ang = rdq(c, info.wrapping_add(INFO_ANG));
    let new_ang: V4 = std::array::from_fn(|l| old_ang[l] + w_mat[l]);
    wrq(c, info.wrapping_add(INFO_ANG), new_ang);
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_multi_spline_modifier_v22(c: &mut Cpu) {
    multi_spline_modifier_v22(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0035_b200,
    a_multi_spline_modifier_v22,
    "MultiSplineModifier_v22",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `splinemodifier_4`). No gated fakes are needed for this leaf; the word is still marked
    /// by the fixtures.
    const GATE: u32 = DATA + 0x2e70;
    const MAGIC: u32 = 0x5e22_0038;

    // Fixture range: DATA + 0x70000 .. DATA + 0x72900.
    const F: u32 = DATA + 0x70000;
    const SELF: u32 = F + 0x0000;
    const INFO: u32 = F + 0x0100;
    const OBJS: u32 = F + 0x0200;
    const NODES: u32 = F + 0x1000;
    const MATS: u32 = F + 0x2000;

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

    /// Small signed floats with some exact zeros, in the old fixture's style.
    fn small_floats(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for k in 0..words {
            let v = if r.next_u32() % 8 == 0 { 0 } else { r.f32(2.0) };
            c.bus.write32(addr + 4 * k, v);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0035_b200, 0);
        c.pc = 0x0035_b200;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// `MultiSplineModifier_v22`: leaf (no calls; `boundary_mapped` with the kernel map and no
    /// skipped ranges). Branches: count signed <= 0 (0, -1, i32::MIN; early return without
    /// touching info) and positive 1..4; object array search with first-entry match (index 0),
    /// later-entry match (index 1..n-1) and no match (scan to the end; event back edge not due at
    /// 60 Hz); the redundant found-index check (false arm unreachable: the search only stops
    /// with index < count); scalar small-direction branch (`threshold >= |dir.x|`, a=b=0) and
    /// large-direction branch (`threshold < |dir.x|`, both signs, full FPU chain); the threshold
    /// is varied (0.5, 0.0, -0.5, 1.0, edge) and read from `gp-0x2a10`; VU0 normalise / velocity /
    /// matrix multiply / cross / both output vector adds with random and zero floats.
    #[test]
    fn multi_spline_modifier_v22_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0035b200__generated,
            a_multi_spline_modifier_v22,
            300,
            &|c, seed| {
                let mut r = prepare(c, seed);
                small_floats(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, OBJS, 0x20 / 4);
                small_floats(c, &mut r, INFO, 0x80 / 4);
                small_floats(c, &mut r, MATS, 0x200);

                let n: i32 = match seed % 13 {
                    0 => 0,
                    1 => -1,
                    2 => i32::MIN,
                    _ => 1 + ((seed / 13) % 4) as i32,
                };
                c.bus.write32(SELF.wrapping_add(MS_COUNT), n as u32);
                c.bus.write32(SELF.wrapping_add(MS_NODES), NODES);
                c.bus.write32(SELF.wrapping_add(MS_OBJS), OBJS);

                let threshold = match (seed / 3) % 5 {
                    0 => 0.5f32,
                    1 => 0.0,
                    2 => -0.5,
                    3 => 1.0,
                    _ => f32::from_bits(r.edge_f32()),
                };
                c.bus
                    .write32(gp_minus(c, GP_DIR_THRESHOLD), threshold.to_bits());

                let key = MATS + 0x100 * ((seed / 2) % 4);
                c.bus.write32(INFO.wrapping_add(INFO_KEY), key);
                let hit = (seed / 4) % (n.max(1) as u32 + 1);
                for i in 0..4u32 {
                    let entry = if i == hit {
                        key
                    } else {
                        MATS + 0x100 * ((i + 1) % 4)
                    };
                    c.bus.write32(OBJS + 4 * i, entry);
                }

                for i in 0..4u32 {
                    let node = NODES + NODE_STRIDE * i;
                    small_floats(c, &mut r, node, NODE_STRIDE / 4);
                    let big = (seed / 3 + i) % 2 == 0;
                    let first = if big { 1.5f32 } else { 0.25f32 };
                    let sign = if (seed / 5 + i) % 2 == 0 { 1.0 } else { -1.0 };
                    c.bus
                        .write32(node.wrapping_add(NODE_DIR), (first * sign).to_bits());
                    c.bus.write32(node.wrapping_add(NODE_FD0), 1.0f32.to_bits());
                    c.bus
                        .write32(node.wrapping_add(NODE_FD4), (0.5f32 + i as f32).to_bits());
                }

                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | INFO as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
