//! `object_collision`: native instance collision and matrix interfaces of the world objects
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-collision`), the methods the
//! world-volume queries (`Collide_VolumeObject`) call through the instance node's v-table:
//! `cMoveNode::hasIntersect` / `getInstAnimMats` / `getRootTransform1`,
//! `cFloatingNode::hasAnimMats` and `cFlexBridgeNode::intersect`.
//!
//! The nodes, their instances, the query volumes and the collision records stay in guest RAM
//! where the register-level code still reads them, through the named offsets below; the modifier
//! blocks are typed (`mod_state`). The modifier object a node holds (`block->RootTransform`), the node's own v-table and
//! the query volume's v-table are called through their slots as the old bodies did: the slot's
//! signed halfword `this` adjustment, the whole `v0` handed back. `getRootTransform1` and
//! `getInstAnimMats` forward their `a1` unchanged to the first callee (slot 19 and slot 23 take
//! the instance), and `hasIntersect` leaves the object in `a1` too. The first modifier answer
//! that is not null (the whole register) wins; a null one falls through to the next method, and
//! the v-table is read again before every call (a callee may have changed the block or the
//! object).
//!
//! The fall-back methods take no argument: the modifier's slot 18 `getRootTransform()` and the
//! node's slot 27 `getAnimMats()` get `this` only. The old bodies leave whatever the first
//! callee left in `a1` (a scratch register: slot 19 and slot 23 may overwrite it; without a
//! first callee it is the caller's) and no actual target reads it:
//!   - slot 18 of the transform-modifier family (the eight v-tables 0x48f080..0x4913f8 that
//!     hold the default slot methods): 0x360bb8, 0x361d30 and 0x361b10 are leaves; 0x361940,
//!     0x361a60, 0x361b90 and 0x361c20 pass `a1` on untouched to the one slot-3
//!     `updateTransform()` method, whose seven bodies (0x356ff0, 0x357108, 0x357528, 0x359830,
//!     0x35a5d8, 0x35ed88, 0x360b38) never read it (0x357108 first calls `hasAnimMats()`, the
//!     leaves 0x360990, 0x361090 and 0x3617b0, and then loads `a1`; 0x35a5d8 tail-calls
//!     0x35ac20, which only writes `a1`);
//!   - slot 27 of the ten node v-tables that hold this method (0x48ea70..0x491028, the only
//!     users of `getInstAnimMats` 0x3560c0; no code calls it directly): 0x360998 is a leaf,
//!     0x361098 loads `a1` (`this + 0x14`) before anything, and 0x3617b8 passes `a1` on to its
//!     slot 51 (0x361858), which passes it to slot 24 (0x356078), which loads `a1` before
//!     reading anything.
//!
//! `FlexBridge_Intersect` builds the bridge's triangle mesh (a `Collide_MeshLeafTriangles`
//! leaf, `LM_*`) in lent guest memory (`scratch::lend`), moves the query volume into the
//! bridge's space (the rigid inverse of the instance matrix, `1 / scale` in `f12`), collides the
//! mesh, moves the volume back, and then rewrites every hit record from the bridge's space into
//! world space. The matrix products go through `VuF32` lane by lane in the old instruction
//! order, the scaled position through `FpuF32`. The buffers a register-level callee reads (the
//! mesh leaf and the inverse matrix) are lent for the three calls that take them. Guest
//! reads and stores keep the old order, because the outputs may alias inputs: the matrix is read
//! again for every product (a record may land on it), the instance, its part table and the part
//! records are read again after every store, and the zero vector is read from the game image
//! after the earlier record stores.
//!
//! Whole registers: the pointers handed on to the callees (the query volume, the hit records)
//! and the count `num` are passed on whole; the mesh leaf's whole `v0` is the hit count and the
//! answer, a count that is not positive (the whole register) returns at once. Addresses use only
//! their low words.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the dead stack copies of the matrix products and of the vectors the old
//! body bounces through its stack, the `event_due` check of the record loop, the VU0 registers,
//! accumulator and `Q`, the FPU leftovers and condition bit, the stale argument registers the
//! old bodies leave for callees that do not read them (`a2` of the modifier calls, the stale
//! `a1` of the fall-back calls above, the stale `a2`/`a3` of the fall-back and transform calls:
//! none is an argument of the interface; the typed side passes zeros), and a hit count whose low
//! word is zero or beyond the 16-bit triangle count of a mesh (the old loop counts a 32-bit
//! register down from there and runs away over RAM): the machine stops with a message.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::mod_state::{block_of, transform_of};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::node_instance;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Collide_MeshLeafTriangles(query, mesh, flag, hits*; t0 = cap)`: the hit count.
const MESH_LEAF_TRIANGLES: u32 = 0x0032_c0f8;

// --- Guest layouts (`devvydont-ssx3/include/object/`, `include/intersect/`). -------------------

/// Every object starts with its v-table pointer.
const OBJECT_VTABLE: u32 = 0x00;
/// `cMoveNode`: the node's own v-table (at +0xc of the node); the object instance (+0x18) is
/// `NodePart::instance`.
const NODE_VTABLE: u32 = 0x0c;
#[cfg(test)]
const NODE_INSTANCE: u32 = 0x18;

/// The modifier v-table's entries (8 bytes each: a signed halfword `this` adjustment, a padding
/// halfword, the method): slot 18 and 19 (the matrices), slot 20 (`hasIntersect`), slot 23
/// (`getInstAnimMats`).
const MOD_VT_MATRIX_FALLBACK: u32 = 18 * 8;
const MOD_VT_MATRIX: u32 = 19 * 8;
const MOD_VT_HAS_INTERSECT: u32 = 20 * 8;
const MOD_VT_INST_ANIM_MATS: u32 = 23 * 8;
/// The node's own v-table: slot 24 (the matrix of the node), slot 27 (the bone matrices when no
/// modifier knows them).
const NODE_VT_MATRIX: u32 = 24 * 8;
const NODE_VT_ANIM_MATS: u32 = 27 * 8;

/// `cFlexBridgeNode`: the triangle count, the vertices, the normals and the indices.
const FLEX_COUNT: u32 = 0x50;
const FLEX_VERTS: u32 = 0x7c;
const FLEX_NORMALS: u32 = 0x80;
const FLEX_INDICES: u32 = 0x84;

/// The mesh leaf `Collide_MeshLeafTriangles` reads, built in lent memory: the triangle count
/// minus one (twice) and the count (twice) as halfwords, the indices, the vertices and the
/// normals; the boxes (+8) are not set.
const LM_LAST: u32 = 0x00;
const LM_COUNT: u32 = 0x02;
const LM_INDICES: u32 = 0x04;
const LM_VERTS: u32 = 0x0c;
const LM_NORMALS: u32 = 0x10;
/// The lent memory: the mesh leaf at the bottom, the inverse matrix (four quadwords) at +0x20.
const LENT: u32 = 0x60;
const LENT_INVERSE: u32 = 0x20;
/// Most triangles a mesh has (a halfword count): more hits than that cannot come back.
const MAX_HITS: u32 = 0xffff;

/// The instance (`cInstance`): the matrix at +0x10 (what a node without modifiers answers), the
/// part table (the part count at +4), the scale and the collision record (12-byte parts, the
/// part id a halfword at +0x1a).
const INST_MATRIX: u32 = 0x10;
const INST_PARTS: u32 = 0x80;
const INST_SCALE: u32 = 0x84;
const INST_RECORD: u32 = 0x88;
const PARTS_COUNT: u32 = 0x04;
const RECORD_PART_SIZE: u32 = 12;
const RECORD_PART_ID: u32 = 0x1a;

/// The query volume's v-table (at +0x50): the transform (`1 / scale` in `f12`, the inverse
/// matrix in `a1`) and the untransform.
const VOLUME_VTABLE: u32 = 0x50;
const VOLUME_VT_TRANSFORM: u32 = 0x08;
const VOLUME_VT_UNTRANSFORM: u32 = 0x10;

/// `sContact` (the hit records, 0x80 bytes): the position and normal (in the mesh's space, then
/// the node's), the two zero vectors, the kind, the triangle, the surface id, the instance, the
/// clear and the "undefined" words (-1: no part).
const HIT_SIZE: u32 = 0x80;
const HIT_POSITION: u32 = 0x00;
const HIT_NORMAL: u32 = 0x10;
const HIT_ZERO_A: u32 = 0x20;
const HIT_ZERO_B: u32 = 0x30;
const HIT_KIND: u32 = 0x44;
const HIT_TRIANGLE: u32 = 0x48;
const HIT_ID: u32 = 0x4c;
const HIT_INSTANCE: u32 = 0x50;
const HIT_CLEAR_A: u32 = 0x54;
const HIT_CLEAR_B: u32 = 0x58;
const HIT_PART: u32 = 0x5c;
const HIT_UNDEFINED_A: u32 = 0x60;
const HIT_UNDEFINED_B: u32 = 0x64;
const HIT_CLEAR_C: u32 = 0x68;
const HIT_CLEAR_D: u32 = 0x6c;
const HIT_CLEAR_E: u32 = 0x70;
/// The kind of a hit in the mesh's space, and in the node's.
const KIND_MESH: u32 = 2;
const KIND_NODE: u32 = 1;

/// The game's zero vector (`t4vect_Zero`).
const ZERO_VECTOR: u32 = 0x004f_f120;

/// `-1.0` as the VU lanes see it.
const NEG_ONE: VuF32 = VuF32(0xbf80_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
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

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The matrix `rows` times the vector `v`: `mula` of row 0 by `v.x`, `madda` of rows 1 and 2 by
/// `v.y` and `v.z`, `madd` of row 3 by `v.w`, per lane.
fn mat_mul(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

/// Call the guest function at `f` with the whole registers `a` (`a0`..`a3`, then `t0`; the
/// registers `a` does not reach are zeroed, so nothing stale gets through); its whole `v0`.
fn call_regs(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
        c.g[reg][0] = a.get(i).copied().unwrap_or(0);
    }
    if let Some(&t0) = a.get(4) {
        c.g[T0][0] = t0;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call the virtual method at `off` of the v-table `vtable` for `object` (`this` adjusted by
/// the slot's signed delta) with the whole arguments `a` after `this`; its whole `v0`.
fn call_virtual(c: &mut Cpu, vtable: u64, off: u32, object: u64, a: &[u64]) -> R<u64> {
    let slot = VSlot::read(c, vtable, off);
    let mut regs = [0u64; 5];
    regs[0] = slot.this(object);
    regs[1..=a.len()].copy_from_slice(a);
    call_regs(c, slot.func as u32, &regs[..=a.len()])
}

/// The modifier object of a move node (the root transform of its modifier block, a whole
/// register), null without a block or without a root transform.
fn modifier_object(c: &mut Cpu, node: u32) -> u64 {
    match block_of(c, node) as u32 {
        0 => 0,
        block => transform_of(c, block),
    }
}

/// The v-table pointer of an object (a whole register).
fn object_vtable(c: &mut Cpu, object: u64) -> u64 {
    c.lw((object as u32).wrapping_add(OBJECT_VTABLE))
}

// --- The functions. ----------------------------------------------------------------------------

/// `bool cFloatingNode::hasAnimMats()` (0x3617b0): a floating node always has them.
pub fn floating_has_anim_mats() -> bool {
    true
}

/// `int cMoveNode::hasIntersect()` (0x356a28): the modifier object's own `hasIntersect` (slot
/// 20, the object as the one argument), nothing (0) without a block or a modifier object. The
/// callee's whole `v0` comes back as it is.
pub fn mod_obj_has_intersect(c: &mut Cpu, this: u64) -> R<u64> {
    let node = this as u32;
    let object = modifier_object(c, node);
    if object == 0 {
        return Ok(0);
    }
    let vtable = object_vtable(c, object);
    call_virtual(c, vtable, MOD_VT_HAS_INTERSECT, object, &[object])
}

/// `void* cMoveNode::getRootTransform1(a1)` (0x356128): the modifier object's matrix (slot 19),
/// else its slot 18; without a modifier object the instance's own matrix (the position plus
/// 0x10: a pointer into the instance). `a1` goes to slot 19 (`getRootTransform1(inst)`); the v-table
/// is read again for slot 18, the argument-less `getRootTransform()`: `this` only (see the
/// module doc for why the leftover `a1` of the old body is dead there).
pub fn mod_obj_get_root_transform1(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    let node = this as u32;
    let object = modifier_object(c, node);
    if object == 0 {
        let instance = node_instance(c, node);
        return Ok(sx(instance.wrapping_add(INST_MATRIX)));
    }
    let vtable = object_vtable(c, object);
    let matrix = call_virtual(c, vtable, MOD_VT_MATRIX, object, &[a1])?;
    if matrix != 0 {
        return Ok(matrix);
    }
    let vtable = object_vtable(c, object);
    call_virtual(c, vtable, MOD_VT_MATRIX_FALLBACK, object, &[])
}

/// `void* cMoveNode::getInstAnimMats(a1)` (0x3560c0): the modifier object's bone matrices (slot
/// 23, `a1` on untouched), else, when it has none (or there is no modifier object), the node's
/// own (slot 27 of the node's v-table, read again): the argument-less `getAnimMats()`, `this`
/// only (see the module doc for why the leftover `a1` of the old body is dead there).
pub fn mod_obj_get_inst_anim_mats(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    let node = this as u32;
    let object = modifier_object(c, node);
    if object != 0 {
        let vtable = object_vtable(c, object);
        let mats = call_virtual(c, vtable, MOD_VT_INST_ANIM_MATS, object, &[a1])?;
        if mats != 0 {
            return Ok(mats);
        }
    }
    let vtable = c.lw(node.wrapping_add(NODE_VTABLE));
    call_virtual(c, vtable, NODE_VT_ANIM_MATS, this, &[])
}

/// `int cFlexBridgeNode::intersect(query, hits*, num, flags)` (0x347268): collide the query
/// volume with the bridge's triangle mesh (only when `flags & 2`: else 0) and answer the hit
/// count, the records written to `hits` moved from the bridge's space to the node's: the
/// position and the normal by the instance matrix (the position scaled first), the instance,
/// the last part of its part table, that part's id, and the kind, the clear and "undefined"
/// words and the zero vectors set.
pub fn flex_bridge_intersect(
    c: &mut Cpu,
    this: u64,
    query: u64,
    hits: u64,
    num: u64,
    flags: u64,
) -> R<u64> {
    if flags & 2 == 0 {
        return Ok(0);
    }
    let node = this as u32;
    // The mesh leaf and the inverse matrix are lent to the transform, the collision and the
    // untransform (the query volume may keep the matrix's address until then).
    let (found, matrix_at) = lend(c, LENT, |c, mesh| -> R<_> {
        let count = rd32(c, node.wrapping_add(FLEX_COUNT));
        let verts = rd32(c, node.wrapping_add(FLEX_VERTS));
        let indices = rd32(c, node.wrapping_add(FLEX_INDICES));
        let normals = rd32(c, node.wrapping_add(FLEX_NORMALS));
        c.sh(
            mesh.wrapping_add(LM_LAST),
            (count.wrapping_sub(1) << 1) as u64,
        );
        c.sw(mesh.wrapping_add(LM_INDICES), indices as u64);
        c.sw(mesh.wrapping_add(LM_VERTS), verts as u64);
        c.sw(mesh.wrapping_add(LM_NORMALS), normals as u64);
        c.sh(mesh.wrapping_add(LM_COUNT), (count << 1) as u64);

        let vtable = c.lw(node.wrapping_add(NODE_VTABLE));
        let matrix = call_virtual(c, vtable, NODE_VT_MATRIX, this, &[])?;
        let matrix_at = matrix as u32;

        // The instance matrix inverted as a rigid motion: the rotation transposed, the
        // translation `-t * R^T`.
        let mut inverse = rows_at(c, matrix_at);
        for (a, b) in [((0, 1), (1, 0)), ((0, 2), (2, 0)), ((1, 2), (2, 1))] {
            let t = inverse[a.0][a.1];
            inverse[a.0][a.1] = inverse[b.0][b.1];
            inverse[b.0][b.1] = t;
        }
        let mut negated = vscale(inverse[3], NEG_ONE);
        negated[3] = VuF32::ZERO;
        let t = mat_mul(inverse, negated);
        inverse[3] = [t[0], t[1], t[2], VuF32::ONE];
        let inverse_at = mesh.wrapping_add(LENT_INVERSE);
        for (r, row) in inverse.into_iter().enumerate() {
            wrq(c, inverse_at.wrapping_add(0x10 * r as u32), row);
        }

        let instance = node_instance(c, node);
        let scale = rdf(c, instance.wrapping_add(INST_SCALE));
        c.f[12] = FpuF32::ONE.div(scale).0;
        let query_vtable = c.lw((query as u32).wrapping_add(VOLUME_VTABLE));
        call_virtual(
            c,
            query_vtable,
            VOLUME_VT_TRANSFORM,
            query,
            &[sx(inverse_at)],
        )?;
        let found = call_regs(c, MESH_LEAF_TRIANGLES, &[query, sx(mesh), 1, hits, num])?;
        let query_vtable = c.lw((query as u32).wrapping_add(VOLUME_VTABLE));
        call_virtual(c, query_vtable, VOLUME_VT_UNTRANSFORM, query, &[])?;
        Ok((found, matrix_at))
    })?;

    if (found as i64) <= 0 {
        return Ok(found);
    }
    let records = found as u32;
    if records == 0 || records > MAX_HITS {
        return Err(halt(
            c,
            "FlexBridge_Intersect: hit count beyond the triangles of a mesh",
        ));
    }
    for k in 0..records {
        let hit = (hits as u32).wrapping_add(HIT_SIZE.wrapping_mul(k));
        hit_to_node_space(c, node, matrix_at, hit);
    }
    Ok(found)
}

/// One hit record of `FlexBridge_Intersect`: reset its words, move the position (scaled by the
/// instance's scale) and the normal by the matrix `matrix_at` (read again for each product: the
/// record may land on it) and stamp the instance, the last part and its id. The stores keep the
/// old order.
fn hit_to_node_space(c: &mut Cpu, node: u32, matrix_at: u32, hit: u32) {
    for (off, v) in [
        (HIT_CLEAR_A, 0),
        (HIT_INSTANCE, 0),
        (HIT_CLEAR_B, 0),
        (HIT_PART, u32::MAX),
        (HIT_UNDEFINED_A, u32::MAX),
        (HIT_UNDEFINED_B, u32::MAX),
        (HIT_KIND, KIND_MESH),
        (HIT_ID, u32::MAX),
    ] {
        wr32(c, hit.wrapping_add(off), v);
    }
    let x = rdf(c, hit.wrapping_add(HIT_POSITION));
    let zero = rdq(c, ZERO_VECTOR);
    let y = rdf(c, hit.wrapping_add(HIT_POSITION + 4));
    wrq(c, hit.wrapping_add(HIT_ZERO_A), zero);
    let z = rdf(c, hit.wrapping_add(HIT_POSITION + 8));
    let zero = rdq(c, ZERO_VECTOR);
    wr32(c, hit.wrapping_add(HIT_CLEAR_C), 0);
    wrq(c, hit.wrapping_add(HIT_ZERO_B), zero);
    wr32(c, hit.wrapping_add(HIT_CLEAR_D), 0);
    wr32(c, hit.wrapping_add(HIT_CLEAR_E), 0);
    let w = rdf(c, hit.wrapping_add(HIT_POSITION + 12));

    let instance = node_instance(c, node);
    let scale = rdf(c, instance.wrapping_add(INST_SCALE));
    let position = [
        VuF32((x * scale).0),
        VuF32((y * scale).0),
        VuF32((z * scale).0),
        VuF32(w.0),
    ];
    let rows = rows_at(c, matrix_at);
    wrq(c, hit.wrapping_add(HIT_POSITION), mat_mul(rows, position));

    let normal = rdq(c, hit.wrapping_add(HIT_NORMAL));
    let rows = rows_at(c, matrix_at);
    let normal = mat_mul(rows, normal);
    wr32(c, hit.wrapping_add(HIT_KIND), KIND_NODE);
    wrq(c, hit.wrapping_add(HIT_NORMAL), normal);

    let instance = node_instance(c, node);
    wr32(c, hit.wrapping_add(HIT_INSTANCE), instance);
    let instance = node_instance(c, node);
    let parts = rd32(c, instance.wrapping_add(INST_PARTS));
    let part_count = rd32(c, parts.wrapping_add(PARTS_COUNT));
    wr32(c, hit.wrapping_add(HIT_TRIANGLE), 0);
    let part = part_count.wrapping_sub(1);
    wr32(c, hit.wrapping_add(HIT_PART), part);
    let zero = rdq(c, ZERO_VECTOR);
    wrq(c, hit.wrapping_add(HIT_ZERO_A), zero);
    let zero = rdq(c, ZERO_VECTOR);
    wrq(c, hit.wrapping_add(HIT_ZERO_B), zero);
    let instance = node_instance(c, node);
    let record = rd32(c, instance.wrapping_add(INST_RECORD));
    let part_at = (part as i32)
        .wrapping_mul(RECORD_PART_SIZE as i32)
        .wrapping_add(record as i32) as u32;
    let id = c.lh(part_at.wrapping_add(RECORD_PART_ID)) as u32;
    wr32(c, hit.wrapping_add(HIT_ID), id);
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_floating_has_anim_mats(c: &mut Cpu) {
    set_ret(c, floating_has_anim_mats() as u32);
    ret(c);
}

fn a_mod_obj_has_intersect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_has_intersect(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_mod_obj_get_root_transform1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_get_root_transform1(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_mod_obj_get_inst_anim_mats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_get_inst_anim_mats(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_flex_bridge_intersect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_intersect(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_7268, a_flex_bridge_intersect, "FlexBridge_Intersect"),
    (0x0035_60c0, a_mod_obj_get_inst_anim_mats, "ModObj_v28"),
    (0x0035_6128, a_mod_obj_get_root_transform1, "ModObj_v25"),
    (0x0035_6a28, a_mod_obj_has_intersect, "ModObj_v38"),
    (0x0036_17b0, a_floating_has_anim_mats, "Floating_v26"),
];

// --- Tests. -------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill, fresh};
    use crate::difftest::{maybe_stale, store32};
    use crate::mod_state::{ModPart, ModifierBlock};

    /// The typed words as the guest lays them out.
    const NODE_MODIFIER_BLOCK: u32 = 0x1c;
    const BLOCK_ROOT_TRANSFORM: u32 = 0x00;

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x82d0;
    const MAGIC: u32 = 0x5e0a_002d;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count, the call index at
    // which a fake unwinds, the mask of the fakes that answer (the others run the real leaf), the
    // call counter of each fake id, the outcome the wrappers store, the writes a fake makes after
    // journaling (`{address, value}` per id), the scripts (16 whole answers per id, `0x80` each)
    // and the journal (256 records of 0x100 bytes).
    const CNT: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const ENABLED: u32 = DATA + 0x1_0008;
    const COUNTERS: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const MUTATION: u32 = DATA + 0x1_0200;
    const SCRIPT: u32 = DATA + 0x1_1000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    const ID_SLOT23: u32 = 1;
    const ID_SLOT19: u32 = 2;
    const ID_SLOT18: u32 = 3;
    const ID_SLOT20: u32 = 4;
    const ID_NODE_ANIM_MATS: u32 = 5;
    const ID_NODE_MATRIX: u32 = 6;
    const ID_TRANSFORM: u32 = 7;
    const ID_UNTRANSFORM: u32 = 8;
    const ID_MESH: u32 = 9;

    // The virtual method targets (their override slots are hooked to the fakes): real
    // implementations of each interface, each from a real class vtable, the registers each
    // body consumes noted.
    // The modifier object's slots (`cTransformModifier`):
    //   18 `GetMatrix` 0x360bb8, 19 0x360bc0, 20 0x360bc8, 23 0x360be0: leaves, answer 0.
    // The instance node's slots (`cWorldObj`):
    //   24 0x360970: `a0` (answers `lw(a0 + 0x18) + 0x10`), 27 0x360998: leaf, answers 0.
    // The query volume's slots (the `cWorldSphTree` vtable at 0x48e5f0):
    //   +0x08 Transform 0x330710: `a0`, `a1`, `f12`.
    //   +0x10 UnTransform 0x330778: `a0`.
    // The mesh leaf 0x32c0f8 reads `a0`..`a3`, `t0` and writes the hit records into `a3`.
    const FN_SLOT18: u32 = 0x0036_0bb8;
    const FN_SLOT19: u32 = 0x0036_0bc0;
    const FN_SLOT20: u32 = 0x0036_0bc8;
    const FN_SLOT23: u32 = 0x0036_0be0;
    const FN_NODE_MATRIX: u32 = 0x0036_0970;
    const FN_NODE_ANIM_MATS: u32 = 0x0036_0998;
    const FN_TRANSFORM: u32 = 0x0033_0710;
    const FN_UNTRANSFORM: u32 = 0x0033_0778;

    // The scene: the nodes, their modifier blocks and modifier objects, the two modifier and
    // node v-tables (the second is what a callee switches to), the query and its two v-tables,
    // the instances (the second is what the mesh leaf switches the node to) with their part
    // tables and the shared collision record, the matrices, the hit pool and the hit buffer.
    const NODES: u32 = DATA + 0x1_4000;
    const BLOCKS: u32 = DATA + 0x1_4800;
    const MODS: u32 = DATA + 0x1_4900;
    const MVT: [u32; 2] = [DATA + 0x1_5000, DATA + 0x1_5100];
    const NVT: [u32; 2] = [DATA + 0x1_5200, DATA + 0x1_5300];
    const QVT: [u32; 2] = [DATA + 0x1_5400, DATA + 0x1_5480];
    const QUERY: u32 = DATA + 0x1_5500;
    const INST: u32 = DATA + 0x1_5600;
    const PARTS: u32 = DATA + 0x1_5700;
    const RECORD: u32 = DATA + 0x1_5880;
    const MATS: u32 = DATA + 0x1_5c00;
    const INST2: u32 = DATA + 0x1_5e00;
    const PARTS2: u32 = DATA + 0x1_5f00;
    const HITSRC: u32 = DATA + 0x1_6000;
    const HITS: u32 = DATA + 0x1_7000;

    /// The `this` adjustments: zero, positive, negative, and the halfword's extremes; the ones
    /// the real node matrix getter can take (it reads `lw(this + 0x18)`).
    const DELTAS: [i16; 8] = [0, 4, 0x10, 0x7ffc, -0x10, -0x8000, -4, 0x20];
    const MATRIX_DELTAS: [i16; 5] = [0, 8, -8, 0x10, -0x10];
    /// Whole-register answers of the fakes: mostly zero, low word zero with the upper word set,
    /// all ones, negative words, a pointer.
    const ANSWERS: [u64; 10] = [
        0,
        0,
        0,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
        0x0080_5c40,
    ];
    /// What the mesh leaf answers (the hit count, a whole register): none, negative whole words
    /// (also with a positive low word), a few, and positive whole words with an upper half.
    const FOUND: [u64; 10] = [
        0,
        !0,
        0xffff_ffff_0000_0005,
        0x8000_0000_0000_0000,
        1,
        2,
        3,
        4,
        0x1_0000_0003,
        0x7fff_ffff_0000_0002,
    ];
    /// The `flags` argument: bit 1 set and clear, with and without a high word.
    const FLAGS: [u64; 12] = [
        2,
        3,
        6,
        !0,
        0x1_0000_0002,
        0x8000_0002,
        0,
        1,
        4,
        5,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
    ];
    /// The bridge's triangle counts (halfword stores of `count - 1` and `count`, shifted).
    const FLEX_COUNTS: [u32; 11] = [
        0, 1, 2, 3, 5, 0x7fff, 0x8000, 0x8001, 0xffff, 0x1_0000, 0x1_0001,
    ];
    /// The part counts of the instance (the last part is `count - 1`; every one keeps the part
    /// record at `RECORD + (count - 1) * 12` inside the filled region).
    const PART_COUNTS: [u32; 9] = [0, 1, 2, 3, 7, 0x20, 0x8000_0000, 0xffff_ffff, 0x1555_5556];

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the bodies use the low word of a pointer argument only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // A float from a small pool, an edge float one time in six.
    fn small_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 6 == 0 {
            edge
        } else {
            pick(r, &[-3.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 4.0]).to_bits()
        }
    }

    // The instance scale: the usual values, or a small-pool float.
    fn scale_f(r: &mut Rng) -> u32 {
        if r.next_u32() % 3 == 0 {
            small_f(r)
        } else {
            pick(r, &[0.0f32, 1.0, 2.0, -1.0, 0.5, 4.0]).to_bits()
        }
    }

    // --- The fakes (gated by `GATE`: the real bodies run when it is off, and for the ids the
    // fixture leaves out of `ENABLED`). -------------------------------------------------------------

    // One journal record (0x100 bytes): the fake's id and the argument registers its real callee
    // reads (the first `a` of `a0`..`a3`, the first `t` of `t0`..`t3`, whole 64 bits; the others
    // are not recorded: a stale register the callee never reads may differ), `f12` when it is
    // read. The two sides must write the same record. Further words (`+0x50..`) are the fake's own.
    // A pointer into the stack window (the lent mesh leaf and inverse matrix) is recorded as one
    // token: the two sides lend at different offsets.
    fn journal(c: &mut Cpu, id: u32, a: usize, t: usize, f12: bool) -> (u32, u32) {
        const STACK_TOP: u32 = crate::difftest::SP;
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x100 * (n % 256);
        c.bus.write64(at, id as u64);
        for i in 0..8 {
            let (reg, read) = if i < 4 {
                (A0 + i, i < a)
            } else {
                (T0 + i - 4, i - 4 < t)
            };
            let v = if read { c.g[reg][0] } else { 0 };
            let v = crate::difftest::vectors::value_or_stack(v, &(STACK_TOP - 0x4000..STACK_TOP));
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        (at, n)
    }

    // Copy `n` hit records from the pool (starting at entry `shift`) to `buf`.
    fn put_hits(c: &mut Cpu, buf: u32, n: u32, shift: u32) {
        for j in 0..n {
            let src = HITSRC + HIT_SIZE * ((shift + j) % 8);
            for w in 0..0x20 {
                let v = c.bus.read32(src + 4 * w);
                c.bus.write32(buf.wrapping_add(HIT_SIZE * j + 4 * w), v);
            }
        }
    }

    // A fake call: journal the registers the real callee consumes, take the next scripted whole
    // answer, do the fake's own work (the rows the transform gets, the mesh leaf's mesh and hit
    // records), make the write the fixture asked for (a callee that changes a v-table pointer),
    // scramble `a1`..`a3` when the fixture asked for it (a real callee uses them as scratch),
    // return (or unwind at the chosen call index).
    fn behave(c: &mut Cpu, id: u32) {
        let (a, t, f12) = match id {
            ID_SLOT19 | ID_SLOT20 | ID_SLOT23 => (2, 0, false),
            // `getRootTransform()` and `getAnimMats()`: `this` only (see the module doc).
            ID_SLOT18 | ID_NODE_ANIM_MATS => (1, 0, false),
            ID_NODE_MATRIX | ID_UNTRANSFORM => (1, 0, false),
            ID_TRANSFORM => (2, 0, true),
            _ => (4, 1, false),
        };
        let (at, cnt) = journal(c, id, a, t, f12);
        let n = c.bus.read32(COUNTERS + 4 * id);
        c.bus.write32(COUNTERS + 4 * id, n.wrapping_add(1));
        let v = c.bus.read64(SCRIPT + 0x80 * id + 8 * (n % 16));
        match id {
            ID_TRANSFORM => {
                let inverse = c.g[A1][0] as u32;
                for row in 0..4 {
                    let q = c.bus.read128(inverse.wrapping_add(0x10 * row));
                    c.bus.write128(at + 0x50 + 0x10 * row, q);
                }
            }
            ID_MESH => {
                let mesh = c.g[A1][0] as u32;
                for (k, off) in [LM_LAST, LM_INDICES, LM_VERTS, LM_NORMALS]
                    .into_iter()
                    .enumerate()
                {
                    let w = c.bus.read32(mesh.wrapping_add(off));
                    c.bus.write32(at + 0x50 + 4 * k as u32, w);
                }
                let hits = c.g[A3][0] as u32;
                let k = if (v as i64) > 0 { (v as u32).min(8) } else { 0 };
                put_hits(c, hits, k, n);
            }
            _ => {}
        }
        let write = MUTATION + 0x10 * id;
        let (to, with) = (c.bus.read32(write), c.bus.read32(write + 4));
        if to != 0 {
            store32(c, to, with);
        }
        let scratch = c.bus.read64(write + 8);
        if scratch != 0 {
            c.g[A1][0] = scratch;
            c.g[A2][0] = scratch.rotate_left(21);
            c.g[A3][0] = !scratch;
        }
        c.g[V0][0] = v;
        c.pc = if cnt == c.bus.read32(UNWIND_AT) {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $id:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC || (c.bus.read32(ENABLED) >> $id) & 1 == 0 {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    behave(c, $id)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_slot23 s12 OVERRIDE_00360BE0 f_00360be0__generated ID_SLOT23;
        fake_slot19 s12 OVERRIDE_00360BC0 f_00360bc0__generated ID_SLOT19;
        fake_slot18 s12 OVERRIDE_00360BB8 f_00360bb8__generated ID_SLOT18;
        fake_slot20 s12 OVERRIDE_00360BC8 f_00360bc8__generated ID_SLOT20;
        fake_node_anim_mats s12 OVERRIDE_00360998 f_00360998__generated ID_NODE_ANIM_MATS;
        fake_node_matrix s12 OVERRIDE_00360970 f_00360970__generated ID_NODE_MATRIX;
        fake_transform s11 OVERRIDE_00330710 f_00330710__generated ID_TRANSFORM;
        fake_untransform s11 OVERRIDE_00330778 f_00330778__generated ID_UNTRANSFORM;
        fake_mesh s10 OVERRIDE_0032C0F8 f_0032c0f8__generated ID_MESH;
    }

    // --- The fixtures. ---------------------------------------------------------------------------

    // Open the gate, let the fakes in `ids` answer on half of the seeds each (the real leaves run
    // for the others), those in `always` on all, and on one seed in four make the fake call with
    // the index 0..3 unwind.
    fn arm_random(c: &mut Cpu, r: &mut Rng, ids: &[u32], always: &[u32]) {
        arm(c);
        c.bus.write32(CNT, 0);
        let mut mask = 0;
        for &id in always {
            mask |= 1 << id;
        }
        for &id in ids {
            if r.next_u32() % 2 == 0 {
                mask |= 1 << id;
            }
        }
        put32(c, ENABLED, mask);
        let at = if r.next_u32() % 4 == 0 {
            r.next_u32() % 4
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, at);
    }

    // Make fake `id` write `value` to `addr` after it is journaled (and let it answer).
    fn mutate(c: &mut Cpu, id: u32, addr: u32, value: u32) {
        put32(c, MUTATION + 0x10 * id, addr);
        put32(c, MUTATION + 0x10 * id + 4, value);
        let mask = c.bus.read32(ENABLED);
        put32(c, ENABLED, mask | 1 << id);
    }

    // Make fake `id` answer null on its first call and leave `a1`..`a3` scrambled (never zero)
    // when it returns, as a real first callee (`MultiSplineModifier_v19` / `_v23` use them as
    // scratch) does before the body goes on to the argument-less fall-back, whose real leaf (or
    // fake, which journals `a0` only) must not care.
    fn scramble(c: &mut Cpu, r: &mut Rng, id: u32) {
        put64(c, MUTATION + 0x10 * id + 8, word64(r) | 1);
        put64(c, SCRIPT + 0x80 * id, 0);
        let mask = c.bus.read32(ENABLED);
        put32(c, ENABLED, mask | 1 << id);
    }

    // The scripted answers of fake `id`: whole registers.
    fn script(c: &mut Cpu, r: &mut Rng, id: u32) {
        for n in 0..16 {
            let v = pick(r, &ANSWERS);
            put64(c, SCRIPT + 0x80 * id + 8 * n, v);
        }
    }

    // One v-table entry `{ short delta; short noise; fn }` at `vt + off`.
    fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, noise: u32, func: u32) {
        put32(c, vt + off, delta as u16 as u32 | noise << 16);
        put32(c, vt + off + 4, func);
    }

    // The modifier v-tables (slots 16..=26: 18, 19, 20 and 23 the real methods, the others
    // another method of the interface each) and the node v-tables (slots 23..=28: 24 the real
    // matrix getter, 27 the real bone matrices getter). The two tables of a kind differ in every
    // adjustment, so a table read again after a callee switched the pointer shows.
    fn vtables(c: &mut Cpu, r: &mut Rng) {
        for vt in MVT.into_iter().chain(NVT) {
            fill(c, r, vt, 0x40);
        }
        let others = [FN_SLOT20, FN_SLOT23, FN_SLOT19, FN_SLOT18];
        for s in 16..=26u32 {
            let func = match s {
                18 => FN_SLOT18,
                19 => FN_SLOT19,
                20 => FN_SLOT20,
                23 => FN_SLOT23,
                _ => others[s as usize % 4],
            };
            let (base, noise) = (r.next_u32() as usize, r.next_u32() >> 16);
            for (k, vt) in MVT.into_iter().enumerate() {
                slot(c, vt, 8 * s, DELTAS[(base + 3 * k) % 8], noise, func);
            }
        }
        let others = [FN_SLOT19, FN_SLOT23, FN_SLOT18, FN_SLOT20];
        for s in 23..=28u32 {
            let func = match s {
                24 => FN_NODE_MATRIX,
                27 => FN_NODE_ANIM_MATS,
                _ => others[s as usize % 4],
            };
            let (base, noise) = (r.next_u32() as usize, r.next_u32() >> 16);
            for (k, vt) in NVT.into_iter().enumerate() {
                let delta = if s == 24 {
                    MATRIX_DELTAS[(base + k) % 5]
                } else {
                    DELTAS[(base + 3 * k) % 8]
                };
                slot(c, vt, 8 * s, delta, noise, func);
            }
        }
    }

    // The move nodes (eight): the node's v-table, an instance pointer (the instance, edge
    // addresses, null or random: only the path without a modifier object reads it), a modifier
    // block (none on one node in six) whose root transform is the node's modifier object (none
    // on one in six). Returns the node of `seed` and its modifier object (0: none).
    fn move_nodes(c: &mut Cpu, r: &mut Rng, seed: u32) -> (u32, u32) {
        vtables(c, r);
        for k in 0..8u32 {
            let object = MODS + 0x20 * k;
            fill(c, r, object, 8);
            put32(c, object + OBJECT_VTABLE, MVT[0]);
            let block = BLOCKS + 0x10 * k;
            fill(c, r, block, 4);
            let root = if r.next_u32() % 6 == 0 { 0 } else { object };
            put32(c, block + BLOCK_ROOT_TRANSFORM, root);
            let node = NODES + 0x100 * k;
            fill(c, r, node, 0x40);
            put32(c, node + NODE_VTABLE, NVT[0]);
            let held = if r.next_u32() % 6 == 0 { 0 } else { block };
            put32(c, node + NODE_MODIFIER_BLOCK, held);
            let random = r.next_u32();
            let inst = pick(r, &[INST, 0x7fff_fff0, 0xffff_fff8, 0, random]);
            put32(c, node + NODE_INSTANCE, inst);
        }
        let node = NODES + 0x100 * (seed % 8);
        let block = c.bus.read32(node + NODE_MODIFIER_BLOCK);
        let object = if block == 0 {
            0
        } else {
            c.bus.read32(block + BLOCK_ROOT_TRANSFORM)
        };
        maybe_stale::<ModPart>(c, r, node);
        if block != 0 {
            maybe_stale::<ModifierBlock>(c, r, block);
        }
        (node, object)
    }

    // The wrappers store the outcome the oracle compares (it compares RAM, not registers): the
    // whole `v0`, where the function went, and the stack and return registers once it returned
    // (an unwound body leaves them in its own state).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($f)(c);
                let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT, v0);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                }
            }
        };
    }

    // A scrambled machine at `entry`, no fake unwinding unless the fixture arms one, then `fix`.
    fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                put32(c, UNWIND_AT, u32::MAX);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Floating_v26 (`hasAnimMats`). -----------------------------------------------------------

    wrapped!(old_has_anim_mats, ssx3_ee::s12::f_003617b0__generated);
    wrapped!(typed_has_anim_mats, a_floating_has_anim_mats);

    // The only path: a leaf that answers the whole `v0 = 1` and reads nothing (`a0` a whole
    // random word, as a call site's `this`).
    #[test]
    fn floating_has_anim_mats_boundary() {
        run(
            0x0036_17b0,
            old_has_anim_mats,
            typed_has_anim_mats,
            &|c, r, _| {
                c.g[A0][0] = word64(r);
            },
        );
    }

    // --- ModObj_v38 (`hasIntersect`). ------------------------------------------------------------

    wrapped!(old_has_intersect, ssx3_ee::s11::f_00356a28__generated);
    wrapped!(typed_has_intersect, a_mod_obj_has_intersect);

    // Branches: no modifier block (0, nothing called); a block without a root transform (0);
    // a modifier object: its v-table slot 20 (the neighbouring slots hold other methods, the
    // adjustments are zero, positive, negative and the halfword's extremes) called with
    // `this + delta` and the object, answered by the real leaf (0) or, on half of the seeds, by
    // the fake with a whole scripted `v0` (low word zero with the upper word set, all ones,
    // negative words, a pointer: handed back as it is); on one armed seed in four the callee
    // unwinds and the body must stop. `a0` has a random upper half on one seed in four.
    #[test]
    fn mod_obj_has_intersect_boundary() {
        run(
            0x0035_6a28,
            old_has_intersect,
            typed_has_intersect,
            &|c, r, seed| {
                let (node, _) = move_nodes(c, r, seed);
                script(c, r, ID_SLOT20);
                arm_random(c, r, &[ID_SLOT20], &[]);
                c.g[A0][0] = junk(r, node);
                c.g[A1][0] = word64(r);
            },
        );
    }

    // --- ModObj_v25 (`getRootTransform1`). -------------------------------------------------------

    wrapped!(old_root_transform, ssx3_ee::s11::f_00356128__generated);
    wrapped!(typed_root_transform, a_mod_obj_get_root_transform1);

    // Branches: no modifier object (no block, or no root transform): the instance pointer plus
    // 0x10 sign-extended (the instance, edge addresses around 2^31 and 2^32, null, random), no
    // call; a modifier object: slot 19 first (`a1` forwarded whole), its nonzero whole answer
    // (low word zero with the upper word set, all ones, negative words) returned, a zero one (the
    // real leaf's, or the fake's) sends the body to slot 18 through the v-table read again (one
    // seed in two the slot-19 fake switches the object's v-table pointer to the second table, whose
    // adjustments and slots differ), the callee's whole `v0` returned; slot 18 gets `this` only:
    // on one seed in two the slot-19 fake answers null and leaves `a1`..`a3` scrambled, which the
    // old body passes on to slot 18 (the real leaf ignores them, the fake journals `a0` only); on
    // one armed seed in four a callee unwinds. `a0` has a random upper half on one seed in four,
    // `a1` is a whole random word.
    #[test]
    fn mod_obj_get_root_transform1_boundary() {
        run(
            0x0035_6128,
            old_root_transform,
            typed_root_transform,
            &|c, r, seed| {
                let (node, object) = move_nodes(c, r, seed);
                for id in [ID_SLOT19, ID_SLOT18] {
                    script(c, r, id);
                }
                arm_random(c, r, &[ID_SLOT19, ID_SLOT18], &[]);
                if object != 0 && r.next_u32() % 2 == 0 {
                    mutate(c, ID_SLOT19, object + OBJECT_VTABLE, MVT[1]);
                }
                if object != 0 && r.next_u32() % 2 == 0 {
                    scramble(c, r, ID_SLOT19);
                }
                c.g[A0][0] = junk(r, node);
                c.g[A1][0] = word64(r);
            },
        );
    }

    // --- ModObj_v28 (`getInstAnimMats`). ---------------------------------------------------------

    wrapped!(old_anim_mats, ssx3_ee::s11::f_003560c0__generated);
    wrapped!(typed_anim_mats, a_mod_obj_get_inst_anim_mats);

    // Branches: no modifier object (no block or no root transform): straight to the node's own
    // slot 27; a modifier object: slot 23 first (`a1` forwarded whole), its nonzero whole answer
    // returned as it is, a zero one (the real leaf's, or the fake's) sends the body to the node's
    // slot 27 of the node's v-table read again (one seed in two the slot-23 fake switches the
    // node's v-table pointer to the second table, whose slot 27 adjustment differs), the
    // callee's whole `v0` (the real leaf's 0 or the scripted one) returned; slot 27 gets `this`
    // only: on one seed in two the slot-23 fake answers null and leaves `a1`..`a3` scrambled,
    // which the old body passes on to slot 27 (the real leaf ignores them, the fake journals `a0`
    // only; without a modifier object the old body passes the caller's `a1`, a whole random
    // word); the adjustments of both slots zero, positive, negative and the halfword's extremes;
    // on one armed seed in four a callee unwinds. `a0` has a random upper half on one seed in
    // four.
    #[test]
    fn mod_obj_get_inst_anim_mats_boundary() {
        run(
            0x0035_60c0,
            old_anim_mats,
            typed_anim_mats,
            &|c, r, seed| {
                let (node, object) = move_nodes(c, r, seed);
                for id in [ID_SLOT23, ID_NODE_ANIM_MATS] {
                    script(c, r, id);
                }
                arm_random(c, r, &[ID_SLOT23, ID_NODE_ANIM_MATS], &[]);
                if object != 0 && r.next_u32() % 2 == 0 {
                    mutate(c, ID_SLOT23, node + NODE_VTABLE, NVT[1]);
                }
                if object != 0 && r.next_u32() % 2 == 0 {
                    scramble(c, r, ID_SLOT23);
                }
                c.g[A0][0] = junk(r, node);
                c.g[A1][0] = word64(r);
            },
        );
    }

    // --- FlexBridge_Intersect. -------------------------------------------------------------------

    wrapped!(old_flex_intersect, ssx3_ee::s11::f_00347268__generated);
    wrapped!(typed_flex_intersect, a_flex_bridge_intersect);

    // A bridge node: the node v-table, the instance pointer at +0x18 and (for the real matrix
    // getter, which reads `lw(this + delta + 0x18)` for the five adjustments of the slot) at the
    // four other words it may read, the triangle count, the vertices, normals and indices (random
    // words), and the instances with their scales, matrices, part tables and the shared record.
    fn flex_node(c: &mut Cpu, r: &mut Rng) -> u32 {
        vtables(c, r);
        for (inst, parts) in [(INST, PARTS), (INST2, PARTS2)] {
            fill(c, r, inst, 0x40);
            for i in 0..16 {
                let w = small_f(r);
                put32(c, inst + INST_MATRIX + 4 * i, w);
            }
            let scale = scale_f(r);
            put32(c, inst + INST_SCALE, scale);
            put32(c, inst + INST_PARTS, parts);
            put32(c, inst + INST_RECORD, RECORD);
            fill(c, r, parts, 4);
            let count = pick(r, &PART_COUNTS);
            put32(c, parts + PARTS_COUNT, count);
        }
        fill(c, r, RECORD - 0x40, 0x80);
        let node = NODES;
        fill(c, r, node, 0x40);
        put32(c, node + NODE_VTABLE, NVT[0]);
        for at in [0x08, 0x10, 0x18, 0x20, 0x28] {
            put32(c, node + at, INST);
        }
        let count = if r.next_u32() % 3 == 0 {
            r.next_u32()
        } else {
            pick(r, &FLEX_COUNTS)
        };
        put32(c, node + FLEX_COUNT, count);
        node
    }

    // The query volume: its v-table pointer at +0x50; in the table the transform (slot 1) and
    // the untransform (slot 2) with their own adjustments, the other slots the other of the two.
    // The second table differs in its adjustments (a callee may switch the pointer).
    fn query(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, QUERY, 0x40);
        put32(c, QUERY + VOLUME_VTABLE, QVT[0]);
        for vt in QVT {
            fill(c, r, vt, 0x20);
        }
        let funcs = [
            FN_UNTRANSFORM,
            FN_TRANSFORM,
            FN_UNTRANSFORM,
            FN_TRANSFORM,
            FN_UNTRANSFORM,
        ];
        for (s, func) in funcs.into_iter().enumerate() {
            let (base, noise) = (r.next_u32() as usize, r.next_u32() >> 16);
            for (k, vt) in QVT.into_iter().enumerate() {
                let delta = DELTAS[(base + 3 * k) % 8];
                slot(c, vt, 8 * s as u32, delta, noise, func);
            }
        }
    }

    // Branches: `flags & 2 == 0` (whole register: 0, 1, 4, 5, a high word only, all but bit 1):
    // 0, nothing called; else the node's slot 24 (real getter: the instance's matrix; or a fake
    // answering a whole pointer to a matrix, a matrix a quadword off, the instance matrix, or the
    // hit buffer itself, so the records land on the matrix), the mesh leaf built from the node's
    // count (zero, one, the halfword edges, wider than a halfword, random), vertices, normals and
    // indices (journaled, with the count's shifted halfwords), the transform with the inverse
    // matrix rows in `a1` and `1 / scale` (0, 1, 2, -1, 0.5, 4, a small float) in `f12` (journaled),
    // the mesh leaf (`a0` = the query whole, `a2 = 1`, `a3` = the hit buffer whole, `t0` = `num`),
    // the untransform through the query's v-table read again (one seed in three the transform
    // switches the query's table pointer to the second one), and then: a count that is not
    // positive (zero, -1, wide negatives also with a positive low word) returned whole at once;
    // a positive one (1..4, with an upper half) rewriting the records the mesh leaf put at the
    // buffer (at +0, +4, +8, +0x10 words past the aligned quadword, or on the game's zero
    // vector, so the zero reads see the earlier stores): kind, clear and "undefined" words, the
    // zero vectors, position (scaled) and normal by the matrix (read again for each product),
    // the instance (one seed in three the mesh leaf switches the node's instance to the second,
    // whose scale, part table and count differ), the last part (the part count edges, zero
    // included), the part id of the record. On one armed seed in four the call with the index
    // 0..3 unwinds. `this`, `query`, `hits`, `num` and `flags` are whole registers (the first
    // three with a random upper half on one seed in four).
    #[test]
    fn flex_bridge_intersect_boundary() {
        run(
            0x0034_7268,
            old_flex_intersect,
            typed_flex_intersect,
            &|c, r, _| {
                let node = flex_node(c, r);
                query(c, r);
                for i in 0..0x44 {
                    let w = small_f(r);
                    put32(c, MATS + 4 * i, w);
                }
                for i in 0..0x120 {
                    let w = small_f(r);
                    put32(c, HITS + 4 * i, w);
                }
                fill(c, r, HITSRC, 0x100);
                for rec in 0..8 {
                    for lane in 0..8 {
                        let w = small_f(r);
                        put32(c, HITSRC + HIT_SIZE * rec + 4 * lane, w);
                    }
                }
                let hits = pick(
                    r,
                    &[
                        HITS,
                        HITS,
                        HITS + 4,
                        HITS + 8,
                        HITS,
                        HITS + 0x10,
                        HITS + 4,
                        ZERO_VECTOR - 0x20,
                    ],
                );
                let matrices = [
                    MATS,
                    MATS + 0x40,
                    MATS + 4,
                    INST + INST_MATRIX,
                    hits,
                    hits + 0x30,
                    MATS,
                    INST + INST_MATRIX,
                ];
                for n in 0..16 {
                    let at = pick(r, &matrices);
                    let v = junk(r, at);
                    put64(c, SCRIPT + 0x80 * ID_NODE_MATRIX + 8 * n, v);
                    let found = pick(r, &FOUND);
                    put64(c, SCRIPT + 0x80 * ID_MESH + 8 * n, found);
                }
                arm_random(
                    c,
                    r,
                    &[ID_NODE_MATRIX],
                    &[ID_TRANSFORM, ID_UNTRANSFORM, ID_MESH],
                );
                if r.next_u32() % 3 == 0 {
                    mutate(c, ID_TRANSFORM, QUERY + VOLUME_VTABLE, QVT[1]);
                }
                if r.next_u32() % 3 == 0 {
                    mutate(c, ID_MESH, node + NODE_INSTANCE, INST2);
                }
                c.g[A0][0] = junk(r, node);
                c.g[A1][0] = junk(r, QUERY);
                c.g[A2][0] = junk(r, hits);
                c.g[A3][0] = match r.next_u32() % 3 {
                    0 => word64(r),
                    _ => pick(r, &[0, 1, 8, 0xffff_ffff, 0x1_0000_0001]),
                };
                c.g[T0][0] = pick(r, &FLAGS);
            },
        );
    }

    // A positive whole hit count of the mesh leaf whose low word is zero, or above the 16-bit
    // triangle count of a mesh (`MAX_HITS`), would run the old body's 32-bit record loop away
    // over RAM, so there is nothing to compare it with: the typed body halts. Typed only: the
    // fatal hook marks the machine (the standard idiom), the call fails after the volume was
    // moved back (transform, mesh leaf and untransform ran once each), and no record is
    // rewritten (the buffer holds what the mesh leaf put there).
    #[test]
    fn flex_bridge_intersect_malformed_hit_count_halts() {
        const MARK: u32 = 0xdead_0b1d;
        let counts = [
            0x1_0000_0000u64,
            0x7fff_ffff_0000_0000,
            0x1_0000,
            0x1_0001,
            0x7fff_ffff,
            0x1_8000_0000,
            0x7fff_ffff_ffff_ffff,
        ];
        for (seed, found) in counts.into_iter().enumerate() {
            let mut c = fresh();
            let mut r = fakes::machine(&mut c, seed as u32, MAGIC as u64 ^ 0x0034_7268, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = MARK;
            c.cop0[0] = 0;
            let node = flex_node(&mut c, &mut r);
            query(&mut c, &mut r);
            for i in 0..0x44 {
                let w = small_f(&mut r);
                put32(&mut c, MATS + 4 * i, w);
            }
            for i in 0..0x120 {
                let w = small_f(&mut r);
                put32(&mut c, HITS + 4 * i, w);
            }
            fill(&mut c, &mut r, HITSRC, 0x100);
            let before: Vec<u32> = (0..0x120).map(|i| c.bus.read32(HITS + 4 * i)).collect();
            put64(&mut c, SCRIPT + 0x80 * ID_MESH, found);
            arm(&mut c);
            c.bus.write32(CNT, 0);
            let fakes_on = [ID_TRANSFORM, ID_UNTRANSFORM, ID_MESH];
            put32(
                &mut c,
                ENABLED,
                fakes_on.iter().fold(0u32, |m, &id| m | (1u32 << id)),
            );
            put32(&mut c, UNWIND_AT, u32::MAX);

            let result =
                flex_bridge_intersect(&mut c, node as u64, QUERY as u64, HITS as u64, 8, 2);
            assert!(result.is_err(), "count {found:#x}: the call must halt");
            assert_eq!(c.cop0[0], MARK, "count {found:#x}: the fatal hook ran");
            for id in fakes_on {
                let calls = c.bus.read32(COUNTERS + 4 * id);
                assert_eq!(calls, 1, "count {found:#x}: fake {id} called once");
            }
            let put = 0x20 * (found as u32).min(8);
            for i in 0..0x120 {
                let want = if i < put {
                    c.bus.read32(HITSRC + 4 * i)
                } else {
                    before[i as usize]
                };
                let got = c.bus.read32(HITS + 4 * i);
                assert_eq!(got, want, "count {found:#x}: hit buffer word {i} rewritten");
            }
        }
    }
}
