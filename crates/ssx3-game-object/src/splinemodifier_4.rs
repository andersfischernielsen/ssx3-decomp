//! `splinemodifier_4` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-splinemodifier-4`): the multi-spline modifier constructors/removal and the
//! intersect-info contribution.
//!
//! `MultiSplineModifier_ctor_2` (0x0035a118), `MultiSplineModifier_RemoveNodeInstances`
//! (0x0035a780) and `RailModifier_ctor_2` (0x0035ba88) are native since n47:
//!
//! - `MultiSplineModifier_ctor_2`'s per-model instance id (written by the stream's virtual read
//!   slot `vt+0x10/+0x14` with `a2 = 4`, read back as `a1` of `InstancesMan_AllocByHandle`) is a
//!   Rust value written into a four-byte cell lent to each such call (`scratch::lend`) and read
//!   back right after it (a virtual stream slot is register-level and has no owned core). It is
//!   `-1` before the first read, as the old frame word was, and a read that writes nothing keeps
//!   the previous id.
//!
//! Installed body: `MultiSplineModifier_v22` (`updateIntersectInfo`, 0x0035b200) is a leaf with
//! no guest calls. The instance matrices and intersect-info record are passed by address.
//! The scalar curvature branch is
//! [`FpuF32`] in the old `div.s`/`add.s`/`sub.s`/`neg.s`/`abs.s`/`sqrt.s`/`mul.s` order and its
//! comparison uses the PS2 total order; the vector path (normalise, velocity, matrix times
//! angular vector, cross product, and both output additions) is [`VuF32`] in the old VU0
//! `adda`/`madda`/`madd`/`rsqrt`/`mul`/`mula`/`madda`/`madda`/`madd`/`sub`/`opmula`/`opmsub`/`add`
//! order. The small-direction threshold is read from guest memory at `gp-0x2a10` as the old body
//! does. The 16-byte VU loads/stores (`lqc2`/`sqc2`) align down to 16 bytes, matching
//! [`rdq`]/[`wrq`].
//!
//! Typed state (area `ob`, list O3-2): `MultiSplineModifier_ctor_2` adopts the cursor
//! ([`SplineCursor`] at `+0x48`) once the path loader has streamed it; `MultiSplineModifier_v22`
//! reads the node's path vectors (`MultiNodePath`) typed. The node boxes, the instances and the
//! intersect-info record stay guest.
//!
//! Not reproduced on purpose: cycle charges, the old `0x60`-byte guest stack frame (apart from
//! the lent id cell) and saved registers, the VU0 VF/ACC/Q leftovers and the FPU scratch registers, the search loop's event
//! back-edge (native code charges no cycles, so no event becomes due inside it), and incidental
//! `v0` leftovers on this void path. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use crate::splinemodifier_3::{
    RAIL_MODIFIER_VTABLE, STREAM_SLOT_INSTANCE, STREAM_SLOT_READ, call_full, guest_box,
    rail_insert_entry, rail_remove_segments, stream_call,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{adopt_mod_link, with_mod_link};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::world_tables::{adopt_words, set_table_word, table_word};
use ssx3_game_intersect::nash::{self, List};
use ssx3_game_intersect::transform_modifiers::{
    MULTI_CURSOR_AT, MULTI_NODE_SIZE, MultiNodePath, MultiSplineModifier, NodeSquares,
    SplineCursor, adopt_cursor, read_node_path, with_cursor,
};

type V4 = [VuF32; 4];
type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_NASH: u32 = 0x002d_1be0;
const WORLD_GET_INSTANCE_MAN: u32 = 0x002d_1ce0;
const INSTANCES_MAN_ALLOC_BY_HANDLE: u32 = 0x0035_11d0;
const SPLINE_MODIFIER_LOAD_PATH: u32 = 0x0034_5570;
const MULTI_SPLINE_ALLOC_ARRAYS: u32 = 0x0035_a328;
const MULTI_SPLINE_CLONE_INSTANCES: u32 = 0x0035_a458;
const MULTI_SPLINE_INSERT_NODE_INSTANCES: u32 = 0x0035_a5f8;
const RAIL_MODIFIER_BUILD_NODES: u32 = 0x0035_c0e8;

/// `D_0048F168`: the `MultiSplineModifier` vtable.
const MULTI_SPLINE_VTABLE: u32 = 0x0048_f168;
/// The `0x34`-byte replay state the stream constructor reads (`+4`: count first). The model
/// (`+0x40`), instances (`+0x44`) and the cursor (`+0x48`) follow it.
const MS_HEADER: u32 = 0x04;
const MS_HEADER_BYTES: u64 = 0x34;
/// Node array (`+0x3c`, stride 0x60): the box minimum at `+0x30`, maximum at `+0x40`.
const NODE_BOX_MIN: u32 = 0x30;
/// `RailModifier` fields: vtable (`+8`), box (`+0x10`, `0x30` bytes written by the stream), rail
/// reference id (`+0x30`), model (`+0x40`).
const RAIL_VTABLE_FIELD: u32 = 0x08;
const RAIL_BOX: u32 = 0x10;
const RAIL_BOX_BYTES: u64 = 0x30;
const RAIL_REF: u32 = 0x30;
const RAIL_MODEL: u32 = 0x40;

// --- Guest data and field offsets. -------------------------------------------------------------

/// Stride of the multi-spline modifier's node array.
const NODE_STRIDE: u32 = MULTI_NODE_SIZE;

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
    let (count, objs) = c.read_object(this, |m: &MultiSplineModifier| (m.count, m.node_instances));
    if count <= 0 {
        return;
    }
    let key = rd32(c, info.wrapping_add(INFO_KEY));

    // Linear search for the object whose pointer equals the key (the old loop increments the
    // index after a miss).
    let mut index: i32 = 0;
    if table_word(c, objs) != key {
        index = 1;
        let mut slot = objs;
        loop {
            if !(index < count) {
                return;
            }
            slot = slot.wrapping_add(4);
            if table_word(c, slot) == key {
                break;
            }
            index = index.wrapping_add(1);
        }
    }
    // The found path always has `index < count` (the old body checks this again).
    if !(index < count) {
        return;
    }

    let nodes = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
    let node = nodes.wrapping_add((index as u32).wrapping_mul(NODE_STRIDE));

    // The node's path vectors (`Pos`, `Dir`, `DDir`), read once: nothing stores before the
    // info's sums at the end.
    let (pos, dir, ddir) = read_node_path(c, node, |p: &MultiNodePath| (p.pos, p.dir, p.ddir));
    let fpu = |x: f32| FpuF32(x.to_bits());
    let vu = |v: [f32; 4]| -> V4 { v.map(|x| VuF32(x.to_bits())) };

    // Scalar curvature terms. The old body loads the threshold from `gp-0x2a10` and compares
    // `threshold < |dir.x|`; otherwise both results start at 0.0f.
    let threshold = rdf(c, gp_minus(c, GP_DIR_THRESHOLD));
    let dir_x = fpu(dir[0]);
    let (a, b) = if threshold.lt(dir_x.abs()) {
        let q_y = fpu(ddir[1]);
        let q_x = fpu(ddir[0]);
        let f7 = q_y.div(dir_x);
        let (fd0, fd4) = c.read_object(NodeSquares::of(node), |q: &NodeSquares| {
            (FpuF32(q.x.to_bits()), FpuF32(q.y.to_bits()))
        });
        let sum = q_x + q_y;
        let dir_y = fpu(dir[1]);
        let neg_fd0 = -fd0;
        let dir_z = fpu(dir[2]);
        let total = fd0 + fd4;
        let f4 = dir_y * q_x;
        let f2 = dir_z * sum;
        let sqrt_total = total.sqrt();
        let f5 = FpuF32::ONE.div(sqrt_total);
        let q_z = fpu(ddir[2]);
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
    let dir = vu(dir);
    let squares: V4 = std::array::from_fn(|l| dir[l] * dir[l]);
    let acc = squares[0] + squares[1];
    let acc = VuF32::madd(acc, VuF32::ONE, squares[2]);
    let dot = VuF32::madd(acc, VuF32::ONE, squares[3]);
    let inv = VuF32::rsqrt(VuF32::ONE, dot);
    let norm: V4 = std::array::from_fn(|l| dir[l] * inv);

    let rate_f = FpuF32(
        c.read_object(this, |m: &MultiSplineModifier| m.speed)
            .to_bits(),
    );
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
    let origin = vu(pos);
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

// --- MultiSplineModifier_ctor_2 (0x0035a118). --------------------------------------------------

/// `MultiSplineModifier* MultiSplineModifier_ctor_2(MultiSplineModifier* self, Stream* stream)`
/// (0x35a118): install the vtable and reset the cursor (spline id -1, no segment, zero index and
/// length), read the `0x34`-byte header (count at `+4`) through the stream's slot `0x10`, load
/// the cursor from the stream (then adopt it), read the model through slot `0x18`, allocate the
/// arrays, then
/// for every model read one instance id from the stream and allocate its instance
/// (`InstancesMan_AllocByHandle(World_GetInstancesMan(), id)`), clone the instances, insert them
/// in the hash and mark the object dirty. Returns the whole incoming `self`.
pub fn multi_spline_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.release_object(this);
    let stream = stream_full as u32;
    let cursor = this.wrapping_add(MULTI_CURSOR_AT);
    c.sw(this, MULTI_SPLINE_VTABLE as u64);
    with_cursor(c, cursor, SplineCursor::reset);
    stream_call(
        c,
        stream,
        STREAM_SLOT_READ,
        sx(this.wrapping_add(MS_HEADER)),
        MS_HEADER_BYTES,
    )?;
    call_full(
        c,
        SPLINE_MODIFIER_LOAD_PATH,
        [sx(cursor), stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    // The path loader has streamed the cursor's words: typed from here on.
    adopt_cursor(c, cursor);
    let model = stream_call(c, stream, STREAM_SLOT_INSTANCE, 0, 0)?;
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.instance = model as u32
    });
    call_full(
        c,
        MULTI_SPLINE_ALLOC_ARRAYS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if (c.read_object(this, |m: &MultiSplineModifier| m.count) as i64) > 0 {
        // The instance id the stream's read slot writes (`-1` until it does).
        let mut id: u64 = 0xffff_ffff;
        let mut done: i32 = 0;
        loop {
            id = lend(c, 4, |c, id_cell| {
                c.sw(id_cell, id);
                stream_call(c, stream, STREAM_SLOT_READ, sx(id_cell), 4)?;
                Ok(c.lw(id_cell))
            })?;
            let man = call_full(c, WORLD_GET_INSTANCE_MAN, [0; 8])?;
            let inst = call_full(
                c,
                INSTANCES_MAN_ALLOC_BY_HANDLE,
                [man, id, 0, 0, 0, 0, 0, 0],
            )?;
            let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
            set_table_word(c, insts.wrapping_add((done as u32) << 2), inst as u32);
            done = done.wrapping_add(1);
            if done >= c.read_object(this, |m: &MultiSplineModifier| m.count) {
                break;
            }
        }
        // The array is complete: from here on it is a typed array.
        let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
        if insts != 0 {
            adopt_words(c, insts);
        }
    }
    call_full(
        c,
        MULTI_SPLINE_CLONE_INSTANCES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MULTI_SPLINE_INSERT_NODE_INSTANCES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.with_view(this, |m: &mut MultiSplineModifier| m.dirty = 1);
    Ok(this_full)
}

// --- MultiSplineModifier_RemoveNodeInstances (0x0035a780). -------------------------------------

/// `void MultiSplineModifier_RemoveNodeInstances(MultiSplineModifier* self)` (0x35a780): for
/// every element `1..count` take its instance (`insts[i]`) out of the world's spatial hash, with
/// the element's box (`nodes[i]+0x30` minimum, `+0x40` maximum). The count is re-read every round.
pub fn multi_spline_modifier_remove_node_instances(c: &mut Cpu, this: u32) -> R<()> {
    if c.read_object(this, |m: &MultiSplineModifier| m.count) <= 1 {
        return Ok(());
    }
    let mut i: i32 = 1;
    loop {
        let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
        let item = table_word(c, insts.wrapping_add((i as u32) << 2));
        let hash = gcall(c, WORLD_GET_NASH, [0u32; 0])?;
        let nodes = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
        let at = nodes
            .wrapping_add((i as u32).wrapping_mul(0x60))
            .wrapping_add(NODE_BOX_MIN);
        let (min, max) = guest_box(c, at);
        nash::remove(c, hash, List::Instances, sx(item), min, max)?;
        i = i.wrapping_add(1);
        if i >= c.read_object(this, |m: &MultiSplineModifier| m.count) {
            return Ok(());
        }
    }
}

// --- RailModifier_ctor_2 (0x0035ba88). ---------------------------------------------------------

/// `RailModifier* RailModifier_ctor_2(RailModifier* self, Stream* stream)` (0x35ba88): set the
/// defaults (reference id -1, rail vtable, empty links), read the `0x30`-byte box through the
/// stream's slot `0x10` and the model through slot `0x18`, build the rail nodes, hash the box
/// under the entry node and take every segment of the rail track out of the hash. Returns the
/// whole incoming `self`.
pub fn rail_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    c.sw(this.wrapping_add(RAIL_REF), 0xffff_ffff);
    c.sw(
        this.wrapping_add(RAIL_VTABLE_FIELD),
        RAIL_MODIFIER_VTABLE as u64,
    );
    // The `cRailLink` base: a typed `ModLink` from here on (the vtable word stays guest).
    adopt_mod_link(c, this);
    with_mod_link(c, this, |l| {
        l.next = 0;
        l.prev = 0;
    });
    stream_call(
        c,
        stream,
        STREAM_SLOT_READ,
        sx(this.wrapping_add(RAIL_BOX)),
        RAIL_BOX_BYTES,
    )?;
    let model = stream_call(c, stream, STREAM_SLOT_INSTANCE, 0, 0)?;
    c.sw(this.wrapping_add(RAIL_MODEL), model);
    call_full(
        c,
        RAIL_MODIFIER_BUILD_NODES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    rail_insert_entry(c, this)?;
    let id = c.bus.read32(this.wrapping_add(RAIL_REF));
    rail_remove_segments(c, id)?;
    Ok(this_full)
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_multi_spline_modifier_v22(c: &mut Cpu) {
    multi_spline_modifier_v22(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_multi_spline_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = multi_spline_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_multi_spline_modifier_remove_node_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if multi_spline_modifier_remove_node_instances(c, arg(c, 0)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rail_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = rail_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1)) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_a118,
        a_multi_spline_modifier_ctor_2,
        "MultiSplineModifier_ctor_2",
    ),
    (
        0x0035_a780,
        a_multi_spline_modifier_remove_node_instances,
        "MultiSplineModifier_RemoveNodeInstances",
    ),
    (
        0x0035_b200,
        a_multi_spline_modifier_v22,
        "MultiSplineModifier_v22",
    ),
    (0x0035_ba88, a_rail_modifier_ctor_2, "RailModifier_ctor_2"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::splinemodifier_3::nash_fx;
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::object_call_helpers::make_cursor_live;

    const MS_COUNT: u32 = 0x04;
    const MS_NODES: u32 = 0x3c;
    const MS_OBJS: u32 = 0x44;
    /// `tMultiNode::Dir`.
    const NODE_DIR: u32 = 0x10;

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
                    c.bus.write32(node.wrapping_add(0x50), 1.0f32.to_bits());
                    c.bus
                        .write32(node.wrapping_add(0x54), (0.5f32 + i as f32).to_bits());
                    crate::difftest::adopt_stale::<NodeSquares>(c, node + 0x50);
                    // The typed path: every other run of seven seeds adopts the path vectors.
                    if (seed / 7) % 2 == 1 {
                        crate::difftest::adopt_stale::<MultiNodePath>(c, node);
                    }
                }

                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | INFO as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
    // --- n47: the constructors and the removal. -------------------------------------------------

    /// Private fixture range of the n47 bodies: `DATA + 0x74000 .. DATA + 0x76000`.
    const G: u32 = DATA + 0x7_4000;
    const G_RESULT: u32 = G;
    const G_CFG: u32 = G + 0x100;
    const G_CFG_SIZE: u32 = 0x100;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_RES: u32 = 0x08;
    const CFG_ID_CNT: u32 = 0x50;
    const CFG_ID_RES: u32 = 0x58;
    const CFG_MAN_RES: u32 = 0x80;
    const CFG_REF_ID: u32 = 0x88;
    const G_SELF: u32 = G + 0x400;
    const G_STREAM: u32 = G + 0x800;
    const G_SVT: u32 = G + 0x900;
    const G_INSTS: u32 = G + 0xa00;
    const G_NODES: u32 = G + 0x1000;
    const G_ITEMS: u32 = G + 0x1400;
    /// The stream's virtual read slot and the model slot: synthetic targets the map answers.
    const READ_FN: u32 = fakes::FAKE + 0x10;
    const MODEL_FN: u32 = fakes::FAKE + 0x20;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Gated fakes of the register-level callees of the n47 bodies (the same gate and magic).
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_world_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| nash_fx::fake_nash(c);
        fake_world_get_instance s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            nash_fx::fake_world_instance(c)
        };
        fake_spatial_key s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            fakes::fold(c, ssx3_ee::s10::f_00328f28__generated)
        };
        fake_hash_insert s10 OVERRIDE_00328C20 f_00328c20__generated |c| {
            nash_fx::fake_hash(c, false)
        };
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            nash_fx::fake_hash(c, true)
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_rail_build_nodes s11 OVERRIDE_0035C0E8 f_0035c0e8__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_load_path s11 OVERRIDE_00345570 f_00345570__generated |c| nash_fx::answer(c, 0);
        fake_alloc_arrays s11 OVERRIDE_0035A328 f_0035a328__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_clone_instances s11 OVERRIDE_0035A458 f_0035a458__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_insert_node_instances s11 OVERRIDE_0035A5F8 f_0035a5f8__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_get_instance_man s09 OVERRIDE_002D1CE0 f_002d1ce0__generated |c| {
            let v = c.bus.read64(G_CFG + CFG_MAN_RES);
            nash_fx::answer(c, v)
        };
        fake_alloc_by_handle s11 OVERRIDE_003511D0 f_003511d0__generated |c| {
            let n = c.bus.read32(G_CFG + CFG_ALLOC_CNT);
            c.bus.write32(G_CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
            let v = c.bus.read64(G_CFG + CFG_ALLOC_RES + 8 * (n % 8));
            nash_fx::answer(c, v)
        };
    }

    /// The stream's read slot (`READ_FN`) writes what the real one would: a four-byte instance id
    /// at its `a1` (from a ring) when asked for four bytes, the rail reference id at `a1 + 0x20`
    /// when asked for `0x30` bytes (the box at `a1` is prefilled by the fixture).
    fn stream_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == READ_FN {
            let at = r[2] as u32;
            match r[3] as u32 {
                0x34 => assert!(c.live_object::<MultiSplineModifier>(G_SELF).is_none()),
                4 => {
                    let n = c.bus.read32(G_CFG + CFG_ID_CNT);
                    c.bus.write32(G_CFG + CFG_ID_CNT, n.wrapping_add(1));
                    let id = c.bus.read32(G_CFG + CFG_ID_RES + 4 * (n % 8));
                    c.bus.write32(at, id);
                }
                0x30 => {
                    let id = c.bus.read32(G_CFG + CFG_REF_ID);
                    c.bus.write32(at.wrapping_add(0x20), id);
                }
                _ => {}
            }
        }
        fakes::kernel_map(c, r)
    }

    fn prepare_g(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(G_RESULT, 0);
        for i in 0..(G_CFG_SIZE / 4) {
            c.bus.write32(G_CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    /// A stream whose vtable has the read slot (`+0x10`) at `READ_FN` and the model slot (`+0x18`)
    /// at `MODEL_FN`, each with a `this` delta of either sign.
    fn put_stream(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, G_STREAM, 0x10 / 4);
        put32(c, G_STREAM, G_SVT);
        fill(c, r, G_SVT, 0x40 / 4);
        let d1: i16 = [0, 4, -4, 0x7ffc, i16::MIN][(seed % 5) as usize];
        let d2: i16 = [0, -8, 8, 0x100][((seed / 5) % 4) as usize];
        c.bus.write16(G_SVT + 0x10, d1 as u16);
        put32(c, G_SVT + 0x14, READ_FN);
        c.bus.write16(G_SVT + 0x18, d2 as u16);
        put32(c, G_SVT + 0x1c, MODEL_FN);
    }

    fn old_ctor_2(c: &mut Cpu) {
        c.release_object(G_SELF + MULTI_CURSOR_AT);
        ssx3_ee::s11::f_0035a118__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(G_RESULT, v);
    }

    fn new_ctor_2(c: &mut Cpu) {
        a_multi_spline_modifier_ctor_2(c);
        let v = c.g[V0][0];
        c.bus.write64(G_RESULT, v);
    }

    /// `MultiSplineModifier_ctor_2` against the generated body. Fakes: the stream's virtual slots
    /// (the read slot writes the instance id through the map), the spline path loader, the array
    /// allocator, the instance allocator (a ring of answers), the instance manager getter, the
    /// clone and insert steps. Branches: model count -1, 0 (loop skipped), 1..4 (ids from the
    /// ring: -1, small, large), the stream `this` deltas of both signs, whole 64-bit lanes of
    /// `self` and `stream`; the instance array written through `self+0x44`.
    #[test]
    fn multi_spline_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_a118;
        fakes::boundary_mapped(
            old_ctor_2,
            new_ctor_2,
            128,
            &|c, seed| {
                let mut r = prepare_g(c, seed, ENTRY);
                fill(c, &mut r, G_SELF, 0x80 / 4);
                if r.next_u32() % 2 == 0 {
                    make_cursor_live(c, G_SELF + MULTI_CURSOR_AT);
                }
                fill(c, &mut r, G_INSTS, 0x20 / 4);
                put_stream(c, &mut r, seed);
                let count = [-1i32, 0, 1, 2, 3, 4, 4, 2][(seed % 8) as usize];
                put32(c, G_SELF + 4, count as u32);
                put32(c, G_SELF + 0x44, G_INSTS);
                for n in 0..8u32 {
                    let id = [0xffff_ffffu32, 1, 0x1234, 0x8000_0000, 7, 0, 0xdead, 3]
                        [((n + seed) % 8) as usize];
                    put32(c, G_CFG + CFG_ID_RES + 4 * n, id);
                    c.bus
                        .write64(G_CFG + CFG_ALLOC_RES + 8 * n, sx(0x0080_1000 + 0x40 * n));
                }
                c.bus.write64(G_CFG + CFG_MAN_RES, sx(0x0080_3000));
                c.g[A0][0] = high_bits(&mut r, seed) | G_SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, G_SELF);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | G_STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            stream_map,
            &[],
        );
    }

    fn old_remove(c: &mut Cpu) {
        ssx3_ee::s11::f_0035a780__generated(c);
    }

    fn new_remove(c: &mut Cpu) {
        a_multi_spline_modifier_remove_node_instances(c);
    }

    /// `MultiSplineModifier_RemoveNodeInstances` against the generated body (the real
    /// `SpatialKey_FromAABB` folded on the old side; hash calls and deletes logged).
    /// Branches: count -1, 0, 1 (nothing), 2..4; element boxes in all eight octants; tables
    /// emptied by the removal (freed, root cleared) or holding a live word; whole lanes of `self`.
    #[test]
    fn multi_spline_modifier_remove_node_instances_boundary() {
        const ENTRY: u32 = 0x0035_a780;
        fakes::boundary(old_remove, new_remove, 128, &|c, seed| {
            let mut r = prepare_g(c, seed, ENTRY);
            nash_fx::world(c, &mut r, seed);
            fill(c, &mut r, G_SELF, 0x80 / 4);
            fill(c, &mut r, G_NODES, (4 * 0x60) / 4);
            fill(c, &mut r, G_INSTS, 0x20 / 4);
            for i in 0..4u32 {
                let node = G_NODES + 0x60 * i;
                nash_fx::put_box(c, &mut r, seed + 5 * i, node + 0x30, node + 0x40, true);
                put32(c, G_INSTS + 4 * i, G_ITEMS + 0x40 * i);
            }
            let count = [-1i32, 0, 1, 2, 3, 4, 4, 3][(seed % 8) as usize];
            put32(c, G_SELF + 4, count as u32);
            put32(c, G_SELF + 0x3c, G_NODES);
            put32(c, G_SELF + 0x44, G_INSTS);
            c.g[A0][0] = high_bits(&mut r, seed) | G_SELF as u64;
            nash_fx::move_nodes(c, &mut r, seed, G_SELF);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, G_SELF);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    fn old_rail_ctor_2(c: &mut Cpu) {
        ssx3_ee::s11::f_0035ba88__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(G_RESULT, v);
    }

    fn new_rail_ctor_2(c: &mut Cpu) {
        a_rail_modifier_ctor_2(c);
        let v = c.g[V0][0];
        c.bus.write64(G_RESULT, v);
    }

    /// `RailModifier_ctor_2` against the generated body. The stream's read slot answers through
    /// the map (it writes the rail reference id at `self+0x30`; the box at `self+0x10` is
    /// prefilled); the model slot is a plain fake. Branches: all eight octants for the entry
    /// and the segments; tables freed or kept; tracks of 0..4 segments, a missing set, a missing
    /// entry; stream `this` deltas of both signs; whole lanes of `self` and `stream`.
    #[test]
    fn rail_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_ba88;
        fakes::boundary_mapped(
            old_rail_ctor_2,
            new_rail_ctor_2,
            192,
            &|c, seed| {
                let mut r = prepare_g(c, seed, ENTRY);
                nash_fx::world(c, &mut r, seed);
                let id = nash_fx::rail_track(c, &mut r, seed);
                put32(c, G_CFG + CFG_REF_ID, id);
                fill(c, &mut r, G_SELF, 0x80 / 4);
                nash_fx::put_box(c, &mut r, seed / 5, G_SELF + 0x10, G_SELF + 0x20, true);
                put32(c, G_SELF + 0x44, nash_fx::ENTRY);
                put_stream(c, &mut r, seed);
                c.g[A0][0] = high_bits(&mut r, seed) | G_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | G_STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            stream_map,
            &[],
        );
    }
}
