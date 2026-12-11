//! `worldsphtree`: native `CollSphereTree` volume methods and the world overlap list queries
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-intersect-worldsphtree-1`): the
//! destructor, box overlap, diameter, transform, the two triangle tests, the tree and box tests,
//! the cell walk that gathers the objects whose box meets the query box (`Cell_GatherObjects`)
//! and the overlap list's volume query (`OverlapList_CollideVolume`).
//!
//! The volumes, cells, nodes, objects, vtables and hit records keep their guest layout (the
//! register-level callers and the virtual methods read them) through the named offsets below.
//! The calls the old bodies make stay `gcall`s by address (the sphere tree walks, the node cache
//! lookup, the object hit test, the instance walk and the delete) or calls through the object's
//! vtable, with every register those callees read as whole 64-bit words: `a0`..`a3`, `t0`..`t3`
//! and `f12` where a callee takes them. A virtual method gets `this + delta` in `a0` and the
//! object in `a1`, as the old bodies leave them.
//!
//! The float work is the old bodies' own: the FPU (`FpuF32` compares through the PS2 total order)
//! for the box tests and the VU0 lane functions (`VuF32`) for the sums and differences of the
//! box overlap and the dot product, square root and reciprocal of the normalisations. Loads and
//! stores keep the old order wherever a store can change a later load (the hit records, the
//! append to the gathered list, the normalised direction).
//!
//! Not reproduced on purpose: cycle charges, the saved registers and stack temporaries of the old
//! bodies (the frames the callees see have the old size where a callee gets a buffer in it), the
//! leftover values in `v0`/`v1`/`at`/`t*` and the float registers (`f0`..`f8`, `f20`, `f21`) and
//! the VU0 registers (ACC, Q, `vf3`..`vf6`), the stale `a1`..`a3`/`t1`..`t3` the callees do not
//! read, the `v0` of the void methods and the event check at the loops' back-edges.

use crate::abi::{arg, arg64, set_fret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ---------------------------------------------------

/// `__builtin_delete(p)`: reads only `a0`.
const DELETE: u32 = 0x0031_7e50;
/// `SphereTree_GetRadius(tree)`: reads only `a0`; the radius comes back in `f0`.
const GET_RADIUS: u32 = 0x0032_c590;
/// `SphereTree_CopyFrom(dst, src)` and `SphereTree_Transform(tree, a1, f12)`.
const TREE_COPY: u32 = 0x0032_7cc8;
const TREE_TRANSFORM: u32 = 0x0032_c770;
/// `SphereTree_CollideTriangle(tree, a1, a2, a3, t0, out, t2)` and its two-sided form: both
/// leave the hit normal in the buffer `t1` points at.
const TREE_COLLIDE_TRIANGLE: u32 = 0x0032_ca78;
const TREE_COLLIDE_TRIANGLE_2SIDED: u32 = 0x0032_8030;
/// `SphereTree_CollideSphereTree(tree, other, dir_out, hit)` and
/// `SphereTree_CollideAABB(tree, a1, a2, dir_out, hit)`.
const TREE_COLLIDE_TREE: u32 = 0x0032_cb58;
const TREE_COLLIDE_AABB: u32 = 0x0032_c928;
/// `(cache, obj, out*)`: the cache's node for `obj`, stored to `*out`.
const NODE_FOR_OBJECT: u32 = 0x0032_79d0;
/// `(q, obj, node, point*, normal*, time*, uv*, arg)`: the object against the volume.
const OBJECT_HIT: u32 = 0x0032_b6e0;
/// `intersect_instanceIntersect(q, node, hits, cap, mode)`: the hit count.
const INSTANCE_INTERSECT: u32 = 0x0033_4888;

// --- Guest data. --------------------------------------------------------------------------------

/// The quadword every hit record copies into its second box (runtime-initialised `.bss`).
const RECORD_BOX: u32 = 0x004f_f120;

/// `CollSphereTree`: the state word (`+0x00`), the transformed flag (`+0x04`), the vtable
/// (`+0x50`), the tree the queries use (`+0x60`) and the transformed copy (`+0x68`).
const ST_STATE: u32 = 0x00;
const ST_TRANSFORMED: u32 = 0x04;
const ST_VTABLE: u32 = 0x50;
const ST_TREE: u32 = 0x60;
const ST_COPY: u32 = 0x68;
/// The vtable the destructor puts back (`0x490000 - 0x1a10`).
const ST_VTABLE_VALUE: u32 = 0x0048_e5f0;
/// The sphere tree: its centre box (`+0x80`).
const TREE_BOX: u32 = 0x80;
/// `sWsDirHit`: the direction (`+0x10`) and its length (`+0x40`).
const HIT_DIR: u32 = 0x10;
const HIT_LEN: u32 = 0x40;

/// A box: its minimum (`+0x00`, three floats) and maximum (`+0x10`).
const BOX_MIN: u32 = 0x00;
const BOX_MAX: u32 = 0x10;

/// `sWsListCtx` (the gather context): the list array (`+0x00`), the pointer to the count word
/// (`+0x04`) and the query box (`+0x0c`).
const CTX_LIST: u32 = 0x00;
const CTX_COUNT: u32 = 0x04;
const CTX_BOX: u32 = 0x0c;
/// A cell: the head of its node list (`+0x20`).
const CELL_HEAD: u32 = 0x20;
/// A node: the next node (`+0x00`), the flags (`+0x08`: `0x20` the node's own box is the bound,
/// `0x40` the object's), the object (`+0x0c`), the box minimum (`+0x60`) and maximum (`+0x6c`)
/// and a word (`+0x88`) that is zero for a node that takes no part.
const NODE_NEXT: u32 = 0x00;
const NODE_FLAGS: u32 = 0x08;
const NODE_OBJ: u32 = 0x0c;
const NODE_MIN: u32 = 0x60;
const NODE_MAX: u32 = 0x6c;
const NODE_ACTIVE: u32 = 0x88;
const NODE_OWN_BOX: u32 = 0x20;
const NODE_OBJ_BOX: u32 = 0x40;
/// An object: the id (`+0x08`, halfword), the flags (`+0x0a`, halfword), the vtable (`+0x0c`) and
/// the bounds minimum (`+0x158`) and maximum (`+0x164`).
const OBJ_ID: u32 = 0x08;
const OBJ_FLAGS: u32 = 0x0a;
const OBJ_VTABLE: u32 = 0x0c;
const OBJ_MIN: u32 = 0x158;
const OBJ_MAX: u32 = 0x164;
/// The object vtable's slots `{i16 delta; fn}`: the test (`+0x160`, answers a flag) and the box
/// getter (`+0x168`, answers a box pointer).
const VSLOT_TEST: u32 = 0x160;
const VSLOT_BOX: u32 = 0x168;

/// The overlap list: the owner (`+0x00`, its `+0xa4` is the node cache), the node count
/// (`+0x08`) and array (`+0x0c`), the object count (`+0x10c`) and array (`+0x110`).
const LIST_OWNER: u32 = 0x00;
const LIST_NODE_COUNT: u32 = 0x08;
const LIST_NODES: u32 = 0x0c;
const LIST_OBJ_COUNT: u32 = 0x10c;
const LIST_OBJS: u32 = 0x110;
const OWNER_CACHE: u32 = 0xa4;
/// The query volume's bounds: the first box corner (`+0x20`) and the second (`+0x30`).
const Q_MAX: u32 = 0x20;
const Q_MIN: u32 = 0x30;

/// The frame of `OverlapList_CollideVolume` (0xe0 bytes): the uv pair (`+0x00`), point (`+0x10`),
/// normal (`+0x20`), node (`+0x30`) and time (`+0x34`) the object hit test fills.
const FRAME_SIZE: u32 = 0xe0;
const BUF_UV: u32 = 0x00;
const BUF_POINT: u32 = 0x10;
const BUF_NORMAL: u32 = 0x20;
const BUF_NODE: u32 = 0x30;
const BUF_TIME: u32 = 0x34;

/// A hit record (128 bytes): the point (`+0x00`), normal (`+0x10`), two boxes (`+0x20`, `+0x30`),
/// the time (`+0x40`), the kind (`+0x44`, 2), the id (`+0x4c`), the object (`+0x54`), a spare
/// word (`+0x68`) and the uv (`+0x6c`, `+0x70`); the other words are constants.
const REC_POINT: u32 = 0x00;
const REC_NORMAL: u32 = 0x10;
const REC_BOX_A: u32 = 0x20;
const REC_BOX_B: u32 = 0x30;
const REC_TIME: u32 = 0x40;
const REC_KIND: u32 = 0x44;
const REC_ID: u32 = 0x4c;
const REC_OBJ: u32 = 0x54;
const REC_SPARE: u32 = 0x68;
const REC_U: u32 = 0x6c;
const REC_V: u32 = 0x70;
const REC_SIZE_SHIFT: u32 = 7;
/// The constant words stored first, in the old body's order: (offset, value).
const REC_PRESET: [(u32, u32); 8] = [
    (REC_OBJ, 0),
    (REC_ID, !0),
    (REC_KIND, 2),
    (0x50, 0),
    (0x58, 0),
    (0x5c, !0),
    (0x60, !0),
    (0x64, !0),
];

// --- Helpers. -----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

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

/// A quadword store (`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn vadd(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] + b[i])
}

fn vsub(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] - b[i])
}

/// Every lane times one scalar (`vmul` with a broadcast lane).
fn vscale(a: V4, s: VuF32) -> V4 {
    std::array::from_fn(|i| a[i] * s)
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// A guest call whose argument registers are whole 64-bit words; its `v0`, all 64 bits.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// As `gcall64`, with `t0`..`t3` set too (the callee takes the fifth to eighth arguments).
fn gcall_t(c: &mut Cpu, f: u32, a: [u64; 4], t: [u64; 4]) -> R<u64> {
    for (reg, v) in [T0, T1, T2, T3].into_iter().zip(t) {
        c.g[reg][0] = v;
    }
    gcall64(c, f, a)
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the callees see
/// the same stack pointer and the scratch words have the old addresses); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// A virtual call through the slot `{i16 delta; fn}` at `slot` in `obj`'s vtable: `fn(obj +
/// delta)` with the object in `a1`; its `v0`, all 64 bits. The vtable, delta and function are
/// read at the call.
fn call_virtual(c: &mut Cpu, obj: u32, slot: u32) -> R<u64> {
    let vt = rd32(c, obj.wrapping_add(OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = rd32(c, vt.wrapping_add(slot + 4));
    gcall64(c, f, [sx(obj.wrapping_add(delta)), sx(obj), 0, 0])
}

/// Whether two boxes (`(min, max)` base addresses) meet on every axis: `a.min <= b.max` then
/// `b.min <= a.max`, x, then y, then z, the two loads and the compare of each pair at a time.
fn boxes_meet(
    c: &mut Cpu,
    a: (u32, u32),
    b: (u32, u32),
    cmp: impl Fn(FpuF32, FpuF32) -> bool,
) -> bool {
    for axis in 0..3u32 {
        let k = 4 * axis;
        let a_min = rdf(c, a.0.wrapping_add(k));
        let b_max = rdf(c, b.1.wrapping_add(k));
        if !cmp(a_min, b_max) {
            return false;
        }
        let b_min = rdf(c, b.0.wrapping_add(k));
        let a_max = rdf(c, a.1.wrapping_add(k));
        if !cmp(b_min, a_max) {
            return false;
        }
    }
    true
}

/// The query volume's box (`Q_MIN`, `Q_MAX`) as `boxes_meet` takes it: its second corner first.
fn query_box(q: u32) -> (u32, u32) {
    (q.wrapping_add(Q_MIN), q.wrapping_add(Q_MAX))
}

/// Normalise the vector at `src`: its length (the VU square root of the dot with itself) stored
/// to `len_at`, the vector (read again after that store) times the VU reciprocal to `dst`.
fn normalise(c: &mut Cpu, src: u32, len_at: u32, dst: u32) {
    let n = rdq(c, src);
    let len = VuF32::sqrt(vdot(n, n));
    wr32(c, len_at, len.0);
    let inv = VuF32::div(VuF32::ONE, len);
    let n = rdq(c, src);
    wrq(c, dst, vscale(n, inv));
}

// --- CollSphereTree_dtor. -----------------------------------------------------------------------

/// `CollSphereTree_dtor(this, flags)`: the vtable back to the volume's, the transformed copy
/// deleted, and the object deleted when bit 0 of the flags is set.
fn coll_sphere_tree_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let at = this as u32;
    wr32(c, at.wrapping_add(ST_VTABLE), ST_VTABLE_VALUE);
    let copy = sx(rd32(c, at.wrapping_add(ST_COPY)));
    gcall64(c, DELETE, [copy, 0, 0, 0])?;
    if flags & 1 != 0 {
        gcall64(c, DELETE, [this, 0, 0, 0])?;
    }
    Ok(())
}

// --- CollSphereTree_OverlapsAABB. ---------------------------------------------------------------

/// `bool CollSphereTree_OverlapsAABB(this, lo, hi)`: the tree's radius three times (the old body
/// reads the tree word before each call), the extent `(r1, r2, r3, 0)`, the tree's box (read
/// after the calls) plus and minus it, and per axis (x, y, z): the sum below `lo` and the
/// difference below `lo` rejects, the sum above `hi` and the difference above `hi` rejects.
fn coll_sphere_tree_overlaps_aabb(c: &mut Cpu, this: u32, lo: u32, hi: u32) -> R<u32> {
    let mut extent = [VuF32::ZERO; 4];
    for lane in extent.iter_mut().take(3) {
        let tree = sx(rd32(c, this.wrapping_add(ST_TREE)));
        gcall64(c, GET_RADIUS, [tree, 0, 0, 0])?;
        *lane = VuF32(c.f[0]);
    }
    let tree = rd32(c, this.wrapping_add(ST_TREE));
    let centre = rdq(c, tree.wrapping_add(TREE_BOX));
    let sum = vadd(centre, extent);
    let diff = vsub(centre, extent);
    for axis in 0..3u32 {
        let (up, down) = (FpuF32(sum[axis as usize].0), FpuF32(diff[axis as usize].0));
        let low = rdf(c, lo.wrapping_add(4 * axis));
        if up.lt(low) && down.lt(low) {
            return Ok(0);
        }
        let high = rdf(c, hi.wrapping_add(4 * axis));
        if high.lt(up) && high.lt(down) {
            return Ok(0);
        }
    }
    Ok(1)
}

// --- CollSphereTree_GetDiameter. ----------------------------------------------------------------

/// `float CollSphereTree_GetDiameter(this)`: `-1` while the state is zero, else twice the tree's
/// radius (the FPU sum of the radius with itself).
fn coll_sphere_tree_get_diameter(c: &mut Cpu, this: u32) -> R<FpuF32> {
    if rd32(c, this.wrapping_add(ST_STATE)) == 0 {
        return Ok(FpuF32(0xbf80_0000));
    }
    let tree = sx(rd32(c, this.wrapping_add(ST_TREE)));
    gcall64(c, GET_RADIUS, [tree, 0, 0, 0])?;
    let radius = FpuF32(c.f[0]);
    Ok(radius + radius)
}

// --- CollSphereTree_Transform. ------------------------------------------------------------------

/// `CollSphereTree_Transform(this, a1, f12)`: the tree copied into the transformed copy, the copy
/// (read again after the call) made the current tree, then transformed with `a1` and the
/// caller's `f12` (the copy call may change it); the transformed flag set.
fn coll_sphere_tree_transform(c: &mut Cpu, this: u32, a1: u64) -> R<()> {
    let f12 = c.f[12];
    let dst = sx(rd32(c, this.wrapping_add(ST_COPY)));
    let src = sx(rd32(c, this.wrapping_add(ST_TREE)));
    gcall64(c, TREE_COPY, [dst, src, 0, 0])?;
    let copy = rd32(c, this.wrapping_add(ST_COPY));
    wr32(c, this.wrapping_add(ST_TREE), copy);
    c.f[12] = f12;
    gcall64(c, TREE_TRANSFORM, [sx(copy), a1, 0, 0])?;
    wr32(c, this.wrapping_add(ST_TRANSFORMED), 1);
    Ok(())
}

// --- CollSphereTree_CollideTriangle and CollideTriangle2Sided. ----------------------------------

/// `CollSphereTree_CollideTriangle[2Sided](this, a1, a2, a3, t0, t1, out_dir, out_len)`: the
/// tree's triangle test (`callee`) on the volume's tree with a frame buffer for the normal (and
/// `t1` as its last argument); no hit answers its `v0` (0). A hit's normal is normalised: the
/// length stored to `out_len`, the normal (read again after that store) times the reciprocal to
/// `out_dir`; answers the test's `v0`, whole.
fn coll_sphere_tree_collide_triangle(
    c: &mut Cpu,
    callee: u32,
    this: u32,
    a: [u64; 3],
    t: [u64; 4],
) -> R<u64> {
    let tree = sx(rd32(c, this.wrapping_add(ST_TREE)));
    framed(c, 0x60, |c, buf| {
        let v = gcall_t(
            c,
            callee,
            [tree, a[0], a[1], a[2]],
            [t[0], sx(buf), t[1], t[3]],
        )?;
        if v == 0 {
            return Ok(v);
        }
        normalise(c, buf, t[3] as u32, t[2] as u32);
        Ok(v)
    })
}

// --- CollSphereTree_CollideSphereTree and CollideAABB. ------------------------------------------

/// `bool CollSphereTree_CollideSphereTree(this, a1, hit)`: the tree against another, the
/// direction output at `hit + 0x10` and `hit` passed on whole; a hit's direction is normalised
/// in place with its length stored at `hit + 0x40`.
fn coll_sphere_tree_collide_sphere_tree(c: &mut Cpu, this: u32, a1: u64, hit: u64) -> R<u32> {
    let at = hit as u32;
    let tree = sx(rd32(c, this.wrapping_add(ST_TREE)));
    let dir = at.wrapping_add(HIT_DIR);
    let v = gcall64(c, TREE_COLLIDE_TREE, [tree, a1, sx(dir), hit])?;
    if v == 0 {
        return Ok(0);
    }
    normalise(c, dir, at.wrapping_add(HIT_LEN), dir);
    Ok(1)
}

/// `bool CollSphereTree_CollideAABB(this, a1, a2, hit)`: the tree against a box, the direction
/// output at `hit + 0x10` and `hit` passed on whole in `t0`; a hit's direction is normalised in
/// place with its length stored at `hit + 0x40`.
fn coll_sphere_tree_collide_aabb(c: &mut Cpu, this: u32, a1: u64, a2: u64, hit: u64) -> R<u32> {
    let at = hit as u32;
    let tree = sx(rd32(c, this.wrapping_add(ST_TREE)));
    let dir = at.wrapping_add(HIT_DIR);
    let v = gcall_t(
        c,
        TREE_COLLIDE_AABB,
        [tree, a1, a2, sx(dir)],
        [hit, 0, 0, 0],
    )?;
    if v == 0 {
        return Ok(0);
    }
    normalise(c, dir, at.wrapping_add(HIT_LEN), dir);
    Ok(1)
}

// --- Cell_GatherObjects. ------------------------------------------------------------------------

/// Whether the object a node holds meets the box at `ctx`: the object's test (`true` unless it
/// answers zero, all 64 bits), then its box getter (the object read again for each call), met
/// with the context's box (read after the second call).
fn node_object_meets_ctx(c: &mut Cpu, ctx: u32, node: u32) -> R<bool> {
    let obj = rd32(c, node.wrapping_add(NODE_OBJ));
    if call_virtual(c, obj, VSLOT_TEST)? == 0 {
        return Ok(false);
    }
    let obj = rd32(c, node.wrapping_add(NODE_OBJ));
    let held = call_virtual(c, obj, VSLOT_BOX)? as u32;
    let ctx_box = rd32(c, ctx.wrapping_add(CTX_BOX));
    Ok(boxes_meet(
        c,
        (ctx_box.wrapping_add(BOX_MIN), ctx_box.wrapping_add(BOX_MAX)),
        (held.wrapping_add(BOX_MIN), held.wrapping_add(BOX_MAX)),
        FpuF32::le,
    ))
}

/// `Cell_GatherObjects(ctx, cell)`: walk the cell's node list; a node whose bound meets the
/// context's box (its own box when flag `0x20` is set, else its object's box when flag `0x40` is
/// set) is appended to the context's list (`list[*count] = node; *count += 1`, the element
/// stored before the count and the next node read after both).
fn cell_gather_objects(c: &mut Cpu, ctx: u32, cell: u32) -> R<()> {
    let mut node = rd32(c, cell.wrapping_add(CELL_HEAD));
    while node != 0 {
        let flags = rd32(c, node.wrapping_add(NODE_FLAGS));
        let meets = if flags & NODE_OWN_BOX != 0 {
            let ctx_box = rd32(c, ctx.wrapping_add(CTX_BOX));
            boxes_meet(
                c,
                (ctx_box.wrapping_add(BOX_MIN), ctx_box.wrapping_add(BOX_MAX)),
                (node.wrapping_add(NODE_MIN), node.wrapping_add(NODE_MAX)),
                FpuF32::le,
            )
        } else if flags & NODE_OBJ_BOX != 0 {
            node_object_meets_ctx(c, ctx, node)?
        } else {
            false
        };
        if meets {
            let count = rd32(c, ctx.wrapping_add(CTX_COUNT));
            let list = rd32(c, ctx.wrapping_add(CTX_LIST));
            let n = rd32(c, count);
            wr32(c, list.wrapping_add(n << 2), node);
            wr32(c, count, n.wrapping_add(1));
        }
        node = rd32(c, node.wrapping_add(NODE_NEXT));
    }
    Ok(())
}

// --- OverlapList_CollideVolume. -----------------------------------------------------------------

/// The hit record of an object hit at `rec`, from the hit test's frame buffer `buf`: the
/// constant words, the point, normal, the two boxes (both copies of the global record quadword,
/// the second read after the first store), the time, the object's id and the uv. The loads and
/// stores go in the old body's order: the time and uv are read after the stores before them.
fn write_hit_record(c: &mut Cpu, rec: u32, buf: u32, obj: u32) {
    for (off, v) in REC_PRESET {
        wr32(c, rec.wrapping_add(off), v);
    }
    let first = c.bus.read128(RECORD_BOX);
    let point = c.bus.read128(buf.wrapping_add(BUF_POINT));
    let normal = c.bus.read128(buf.wrapping_add(BUF_NORMAL));
    c.bus.write128(rec.wrapping_add(REC_BOX_A), first);
    let second = c.bus.read128(RECORD_BOX);
    let time = rd32(c, buf.wrapping_add(BUF_TIME));
    wr32(c, rec.wrapping_add(REC_U), 0);
    wr32(c, rec.wrapping_add(REC_V), 0);
    c.bus.write128(rec.wrapping_add(REC_POINT), point);
    c.bus.write128(rec.wrapping_add(REC_BOX_B), second);
    c.bus.write128(rec.wrapping_add(REC_NORMAL), normal);
    wr32(c, rec.wrapping_add(REC_SPARE), 0);
    let u = rd32(c, buf.wrapping_add(BUF_UV));
    let id = c.lh(obj.wrapping_add(OBJ_ID)) as u32;
    let v = rd32(c, buf.wrapping_add(BUF_UV + 4));
    wr32(c, rec.wrapping_add(REC_ID), id);
    wr32(c, rec.wrapping_add(REC_OBJ), obj);
    wr32(c, rec.wrapping_add(REC_TIME), time);
    wr32(c, rec.wrapping_add(REC_U), u);
    wr32(c, rec.wrapping_add(REC_V), v);
}

/// Whether the object a node holds meets the query box: the object's test (`true` unless it
/// answers zero, all 64 bits; a null object is skipped), then its box getter (the object read
/// again), strictly met with the query box.
fn node_object_meets_query(c: &mut Cpu, node: u32, q: u32) -> R<bool> {
    let obj = rd32(c, node.wrapping_add(NODE_OBJ));
    if obj == 0 {
        return Ok(false);
    }
    if call_virtual(c, obj, VSLOT_TEST)? == 0 {
        return Ok(false);
    }
    let obj = rd32(c, node.wrapping_add(NODE_OBJ));
    let held = call_virtual(c, obj, VSLOT_BOX)? as u32;
    Ok(boxes_meet(
        c,
        (held.wrapping_add(BOX_MIN), held.wrapping_add(BOX_MAX)),
        query_box(q),
        FpuF32::lt,
    ))
}

/// `int OverlapList_CollideVolume(this, q, hits, max, mode)`: first the list's objects (flags
/// `0x41` set, bounds meeting the query strictly): the node cache lookup and the object hit test
/// (the frame buffer for its outputs), a hit written as a record at `hits[n]`; then the list's
/// nodes that take part (word `+0x88` nonzero; the node's own box or its object's, as above):
/// the instance walk fills `hits[n..]` up to `max - n` records and adds its count to `n`. Both
/// loops re-read their count after each round and compare it unsigned with the index.
/// Answers `n`.
fn overlap_list_collide_volume(
    c: &mut Cpu,
    this: u32,
    q: u64,
    hits: u32,
    max: u32,
    mode: u32,
) -> R<u32> {
    let qa = q as u32;
    framed(c, FRAME_SIZE, |c, buf| {
        let mut n = 0u32;
        if rd32(c, this.wrapping_add(LIST_OBJ_COUNT)) != 0 {
            let mut rec = hits;
            let mut i = 0u32;
            loop {
                let obj = rd32(c, this.wrapping_add(i << 2).wrapping_add(LIST_OBJS));
                let flags = c.lhu(obj.wrapping_add(OBJ_FLAGS)) as u32;
                if flags & 0x41 == 0x41
                    && boxes_meet(
                        c,
                        (obj.wrapping_add(OBJ_MIN), obj.wrapping_add(OBJ_MAX)),
                        query_box(qa),
                        FpuF32::lt,
                    )
                {
                    let owner = rd32(c, this.wrapping_add(LIST_OWNER));
                    let cache = sx(rd32(c, owner.wrapping_add(OWNER_CACHE)));
                    gcall64(
                        c,
                        NODE_FOR_OBJECT,
                        [cache, sx(obj), sx(buf.wrapping_add(BUF_NODE)), 0],
                    )?;
                    let node = sx(rd32(c, buf.wrapping_add(BUF_NODE)));
                    let v = gcall_t(
                        c,
                        OBJECT_HIT,
                        [q, sx(obj), node, sx(buf.wrapping_add(BUF_POINT))],
                        [
                            sx(buf.wrapping_add(BUF_NORMAL)),
                            sx(buf.wrapping_add(BUF_TIME)),
                            sx(buf.wrapping_add(BUF_UV)),
                            sx(mode),
                        ],
                    )?;
                    if v != 0 {
                        n = n.wrapping_add(1);
                        write_hit_record(c, rec, buf, obj);
                        rec = rec.wrapping_add(0x80);
                    }
                }
                i = i.wrapping_add(1);
                let count = rd32(c, this.wrapping_add(LIST_OBJ_COUNT));
                if sx(i) >= sx(count) {
                    break;
                }
            }
        }
        if rd32(c, this.wrapping_add(LIST_NODE_COUNT)) != 0 {
            let mut j = 0u32;
            loop {
                let node = rd32(c, this.wrapping_add(j << 2).wrapping_add(LIST_NODES));
                if rd32(c, node.wrapping_add(NODE_ACTIVE)) != 0 {
                    let flags = rd32(c, node.wrapping_add(NODE_FLAGS));
                    let meets = if flags & NODE_OWN_BOX != 0 {
                        boxes_meet(
                            c,
                            (node.wrapping_add(NODE_MIN), node.wrapping_add(NODE_MAX)),
                            query_box(qa),
                            FpuF32::lt,
                        )
                    } else if flags & NODE_OBJ_BOX != 0 {
                        node_object_meets_query(c, node, qa)?
                    } else {
                        false
                    };
                    if meets {
                        let v = gcall_t(
                            c,
                            INSTANCE_INTERSECT,
                            [
                                q,
                                sx(node),
                                sx(hits.wrapping_add(n << REC_SIZE_SHIFT)),
                                sx(max.wrapping_sub(n)),
                            ],
                            [2, 0, 0, 0],
                        )?;
                        n = n.wrapping_add(v as u32);
                    }
                }
                j = j.wrapping_add(1);
                let count = rd32(c, this.wrapping_add(LIST_NODE_COUNT));
                if sx(j) >= sx(count) {
                    break;
                }
            }
        }
        Ok(n)
    })
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As `done`, for a result that keeps all 64 bits of `v0`.
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As `done`, for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As `done`, for a float result (`f0`).
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_coll_sphere_tree_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_coll_sphere_tree_overlaps_aabb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_overlaps_aabb(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_coll_sphere_tree_get_diameter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_get_diameter(c, arg(c, 0));
    done_f(c, ra, r);
}

fn a_coll_sphere_tree_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_transform(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_coll_sphere_tree_collide_triangle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_collide_triangle(
        c,
        TREE_COLLIDE_TRIANGLE,
        arg(c, 0),
        [arg64(c, 1), arg64(c, 2), arg64(c, 3)],
        [arg64(c, 4), arg64(c, 5), arg64(c, 6), arg64(c, 7)],
    );
    done64(c, ra, r);
}

fn a_coll_sphere_tree_collide_triangle2_sided(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_collide_triangle(
        c,
        TREE_COLLIDE_TRIANGLE_2SIDED,
        arg(c, 0),
        [arg64(c, 1), arg64(c, 2), arg64(c, 3)],
        [arg64(c, 4), arg64(c, 5), arg64(c, 6), arg64(c, 7)],
    );
    done64(c, ra, r);
}

fn a_coll_sphere_tree_collide_sphere_tree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_collide_sphere_tree(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done(c, ra, r);
}

fn a_coll_sphere_tree_collide_aabb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_tree_collide_aabb(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done(c, ra, r);
}

fn a_cell_gather_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_gather_objects(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_overlap_list_collide_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = overlap_list_collide_volume(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0033_04e8, a_coll_sphere_tree_dtor, "CollSphereTree_dtor"),
    (
        0x0033_0540,
        a_coll_sphere_tree_overlaps_aabb,
        "CollSphereTree_OverlapsAABB",
    ),
    (
        0x0033_06d8,
        a_coll_sphere_tree_get_diameter,
        "CollSphereTree_GetDiameter",
    ),
    (
        0x0033_0710,
        a_coll_sphere_tree_transform,
        "CollSphereTree_Transform",
    ),
    (
        0x0033_0788,
        a_coll_sphere_tree_collide_triangle,
        "CollSphereTree_CollideTriangle",
    ),
    (
        0x0033_0828,
        a_coll_sphere_tree_collide_triangle2_sided,
        "CollSphereTree_CollideTriangle2Sided",
    ),
    (
        0x0033_08c8,
        a_coll_sphere_tree_collide_sphere_tree,
        "CollSphereTree_CollideSphereTree",
    ),
    (
        0x0033_0950,
        a_coll_sphere_tree_collide_aabb,
        "CollSphereTree_CollideAABB",
    ),
    (0x0033_09d8, a_cell_gather_objects, "Cell_GatherObjects"),
    (
        0x0033_3ef8,
        a_overlap_list_collide_volume,
        "OverlapList_CollideVolume",
    ),
];

// --- Tests. -------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};

    const SEEDS: u32 = 250;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x8100;
    const MAGIC: u32 = 0x5e0a_0010;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the call count shared by the fakes
    // and the virtual methods, the scripts (32 entries each, by call count: answers, floats,
    // words, quadwords and effects) and the journal of the calls the fakes got.
    const CNT: u32 = DATA + 0x1_0000;
    const RESULT: u32 = DATA + 0x1_0040;
    const ANS: u32 = DATA + 0x1_0100;
    const COUNT_ANS: u32 = DATA + 0x1_0200;
    const VT_ANS: u32 = DATA + 0x1_0300;
    const BOX_S: u32 = DATA + 0x1_0400;
    const FLT: u32 = DATA + 0x1_0500;
    const WORD: u32 = DATA + 0x1_0600;
    const QUAD: u32 = DATA + 0x1_0800;
    const EFF: u32 = DATA + 0x1_0a00;
    const JOURNAL: u32 = DATA + 0x3_0000;
    // Objects: the volume, two trees, the hit record, the outputs, a box's corners and an opaque
    // area for words that are only passed on.
    const WS: u32 = DATA + 0x1_1000;
    const TREE_A: u32 = DATA + 0x1_1200;
    const TREE_B: u32 = DATA + 0x1_1400;
    const HIT: u32 = DATA + 0x1_1600;
    const OUT: u32 = DATA + 0x1_1700;
    const LO: u32 = DATA + 0x1_1780;
    const HI: u32 = DATA + 0x1_1790;
    const OPAQUE: u32 = DATA + 0x1_1800;
    // The gather context, its list and count word, two boxes, the cell and its nodes.
    const CTX: u32 = DATA + 0x1_2000;
    const LIST: u32 = DATA + 0x1_2100;
    const CNTW: u32 = DATA + 0x1_2300;
    const BOX_A: u32 = DATA + 0x1_2400;
    const BOX_B: u32 = DATA + 0x1_2440;
    const CELL: u32 = DATA + 0x1_2500;
    const NODES: u32 = DATA + 0x1_2600;
    // Two objects with their vtables and the boxes the box getters answer.
    const OBJ_A: u32 = DATA + 0x1_3000;
    const OBJ_B: u32 = DATA + 0x1_3200;
    const VT_A: u32 = DATA + 0x1_3400;
    const VT_B: u32 = DATA + 0x1_3800;
    const RBOX_A: u32 = DATA + 0x1_3c00;
    const RBOX_B: u32 = DATA + 0x1_3c40;
    // The overlap list, its owner, the query volume and the hit records.
    const OL: u32 = DATA + 0x1_4000;
    const OWNER: u32 = DATA + 0x1_4400;
    const Q: u32 = DATA + 0x1_4600;
    const HITS: u32 = DATA + 0x1_5000;
    // The vtable methods: the real implementations of the object interface's test (`+0x160`,
    // `hasBoundBox`) and box getter (`+0x168`, `getBoundBox`) of two object classes
    // (`FlexBridge_v44`/`v45` and `WorldObj_v44`/`v45`); gated fakes answer them in their
    // override slots.
    const V_TEST_A: u32 = 0x0036_1568;
    const V_BOX_A: u32 = 0x0036_1570;
    const V_TEST_B: u32 = 0x0036_0a10;
    const V_BOX_B: u32 = 0x0036_0a18;

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // A float from a small pool (so that comparisons against each other come out equal and
    // either way), an edge float one time in six.
    fn small_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 6 == 0 {
            edge
        } else {
            pick(r, &[-3.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 4.0]).to_bits()
        }
    }

    // The upper half of a register word: random on one seed in four (a word the old body only
    // uses as an address has no upper half to carry), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // A register the callees only get passed (nothing reads through it): an address of the
    // opaque area with noise above, or any 64-bit word.
    fn ptr64(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            word64(r)
        } else {
            (OPAQUE + 0x10 * (r.next_u32() % 64)) as u64 | high(r)
        }
    }

    // A scripted 64-bit answer of a test: nonzero most of the time (a high word only, minus one
    // and a random word included: all of `v0` is the result).
    fn hit_ans(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1 << 32,
            2 => u64::MAX,
            3 => word64(r) | 1,
            _ => 1,
        }
    }

    // A scripted hit count: small, with the upper half set, minus one or wild.
    fn count_ans(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => (1 << 32) | 2,
            5 => 0xffff_ffff,
            6 => 1 << 32,
            _ => word64(r),
        }
    }

    fn put_quad(c: &mut Cpu, r: &mut Rng, at: u32) {
        for k in 0..4 {
            let v = small_f(r);
            c.bus.write32(at + 4 * k, v);
        }
    }

    // A box: the minimum at `lo_at`, the maximum at `hi_at` (three floats each), well-formed
    // most of the time.
    fn put_box(c: &mut Cpu, r: &mut Rng, lo_at: u32, hi_at: u32) {
        for k in 0..3u32 {
            let lo = pick(r, &[-2.0f32, -1.0, 0.0, 1.0]);
            let hi = lo + pick(r, &[0.0f32, 0.5, 1.0, 3.0]);
            let (lo, hi) = if r.next_u32() % 6 == 0 {
                (small_f(r), small_f(r))
            } else {
                (lo.to_bits(), hi.to_bits())
            };
            c.bus.write32(lo_at + 4 * k, lo);
            c.bus.write32(hi_at + 4 * k, hi);
        }
    }

    // The scripts the fakes answer from.
    fn build_scripts(c: &mut Cpu, r: &mut Rng) {
        for i in 0..32u32 {
            let v = hit_ans(r);
            c.bus.write64(ANS + 8 * i, v);
            let v = count_ans(r);
            c.bus.write64(COUNT_ANS + 8 * i, v);
            let v = hit_ans(r);
            c.bus.write64(VT_ANS + 8 * i, v);
            let v = pick(r, &[RBOX_A, RBOX_B]) as u64 | high(r);
            c.bus.write64(BOX_S + 8 * i, v);
            let v = small_f(r);
            c.bus.write32(FLT + 4 * i, v);
            let v = r.next_u32();
            c.bus.write32(WORD + 4 * i, v);
            put_quad(c, r, QUAD + 16 * i);
        }
    }

    // The effects: on one call in three a store `(address, value)` from `cands` happens inside
    // the call (a fake or a virtual method changing what the caller reads again afterwards).
    fn build_effects(c: &mut Cpu, r: &mut Rng, cands: &[(u32, u32)]) {
        for i in 0..32u32 {
            let (a, v) = if r.next_u32() % 3 == 0 {
                pick(r, cands)
            } else {
                (0, 0)
            };
            c.bus.write32(EFF + 8 * i, a);
            c.bus.write32(EFF + 8 * i + 4, v);
        }
    }

    // The registers a call gets: `a0`..`a3`, `t0`..`t3`.
    fn call_args(c: &mut Cpu, a: [u64; 8]) {
        for (reg, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(a) {
            c.g[reg][0] = v;
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ------------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // The next call index (shared by the fakes and the virtual methods).
    fn tick(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        n
    }

    // The effect scripted for call `n`.
    fn effect(c: &mut Cpu, n: u32) {
        let i = n % 32;
        let at = c.bus.read32(EFF + 8 * i);
        if at != 0 {
            let v = c.bus.read32(EFF + 8 * i + 4);
            c.bus.write32(at, v);
        }
    }

    // One journal record (128 bytes): the fake's id and the argument registers its real callee
    // reads (the first `a` of `a0`..`a3`, the first `t` of `t0`..`t3`, whole 64 bits; the others
    // are not recorded: a stale register the callee never reads may differ), `f12` when it is
    // read. The two sides must write the same record. Answers the call index.
    fn journal(c: &mut Cpu, id: u64, a: usize, t: usize, f12: bool) -> u32 {
        let n = tick(c);
        let at = JOURNAL + 0x80 * (n % 256);
        c.bus.write64(at, id);
        for i in 0..8 {
            let (reg, read) = if i < 4 {
                (A0 + i, i < a)
            } else {
                (T0 + i - 4, i - 4 < t)
            };
            let v = if read { c.g[reg][0] } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        effect(c, n);
        n
    }

    // `__builtin_delete` (reads `a0`).
    fn body_delete(c: &mut Cpu) {
        journal(c, 1, 1, 0, false);
        answer(c, 0)
    }

    // The tree's radius (reads `a0`): a scripted float in `f0`; `f12` and `f13` are not touched.
    fn body_radius(c: &mut Cpu) {
        let n = journal(c, 2, 1, 0, false);
        c.f[0] = c.bus.read32(FLT + 4 * (n % 32));
        answer(c, 0)
    }

    // The tree copy (reads `a0`, `a1`): clobbers `f12` on a scripted word with bit 0 set.
    fn body_copy(c: &mut Cpu) {
        let n = journal(c, 3, 2, 0, false);
        let w = c.bus.read32(WORD + 4 * (n % 32));
        if w & 1 != 0 {
            c.f[12] = w;
        }
        answer(c, 0)
    }

    // The tree transform (reads `a0`, `a1`, `f12`).
    fn body_apply(c: &mut Cpu) {
        journal(c, 4, 2, 0, true);
        answer(c, 0)
    }

    // The triangle tests (read `a0`..`a3`, `t0`..`t2`): a scripted normal quadword into the
    // buffer (`t1`), a scripted 64-bit answer.
    fn tri_body(c: &mut Cpu, id: u64) {
        let n = journal(c, id, 4, 3, false);
        let i = n % 32;
        let buf = c.g[T1][0] as u32;
        let q = c.bus.read128(QUAD + 16 * i);
        c.bus.write128(buf, q);
        let v = c.bus.read64(ANS + 8 * i);
        answer(c, v)
    }

    fn body_tri(c: &mut Cpu) {
        tri_body(c, 5)
    }

    fn body_tri2(c: &mut Cpu) {
        tri_body(c, 6)
    }

    // The tree against another (reads `a0`..`a3`): a scripted direction quadword at `a2`, a
    // scripted 64-bit answer.
    fn body_collide_tree(c: &mut Cpu) {
        let n = journal(c, 7, 4, 0, false);
        let i = n % 32;
        let dir = c.g[A2][0] as u32;
        let q = c.bus.read128(QUAD + 16 * i);
        c.bus.write128(dir, q);
        let v = c.bus.read64(ANS + 8 * i);
        answer(c, v)
    }

    // The tree against a box (reads `a0`..`a3`, `t0`): a scripted direction quadword at `a3`, a
    // scripted 64-bit answer.
    fn body_collide_aabb(c: &mut Cpu) {
        let n = journal(c, 8, 4, 1, false);
        let i = n % 32;
        let dir = c.g[A3][0] as u32;
        let q = c.bus.read128(QUAD + 16 * i);
        c.bus.write128(dir, q);
        let v = c.bus.read64(ANS + 8 * i);
        answer(c, v)
    }

    // The node cache lookup (reads `a0`..`a2`): a scripted word (any 32 bits) stored at `*a2`.
    fn body_node_for(c: &mut Cpu) {
        let n = journal(c, 9, 3, 0, false);
        let out = c.g[A2][0] as u32;
        let w = c.bus.read32(WORD + 4 * (n % 32));
        c.bus.write32(out, w);
        answer(c, 0)
    }

    // The object hit test (reads `a0`..`a3`, `t0`..`t3`): scripted point (`a3`), normal (`t0`),
    // time (`t1`) and uv (`t2`) outputs, a scripted 64-bit answer.
    fn body_object_hit(c: &mut Cpu) {
        let n = journal(c, 10, 4, 4, false);
        let i = n % 32;
        let (point, normal) = (c.g[A3][0] as u32, c.g[T0][0] as u32);
        let (time, uv) = (c.g[T1][0] as u32, c.g[T2][0] as u32);
        let q = c.bus.read128(QUAD + 16 * i);
        c.bus.write128(point, q);
        let q = c.bus.read128(QUAD + 16 * ((i + 1) % 32));
        c.bus.write128(normal, q);
        let w = c.bus.read32(FLT + 4 * i);
        c.bus.write32(time, w);
        let w = c.bus.read32(FLT + 4 * ((i + 1) % 32));
        c.bus.write32(uv, w);
        let w = c.bus.read32(FLT + 4 * ((i + 2) % 32));
        c.bus.write32(uv + 4, w);
        let v = c.bus.read64(ANS + 8 * i);
        answer(c, v)
    }

    // The instance walk (reads `a0`..`a3`, `t0`): a scripted hit count (all of `v0`).
    fn body_instance(c: &mut Cpu) {
        let n = journal(c, 11, 4, 1, false);
        let v = c.bus.read64(COUNT_ANS + 8 * (n % 32));
        answer(c, v)
    }

    // The objects' virtual methods (read `a0`, the object's `this + delta`; the call also supplies
    // the object in `a1`, journalled too, and `f12`, `f13`): the scripted effect happens, then
    // `v0` is the scripted answer: all 64 bits for the test, a box pointer (upper half noise
    // included) for the box getter.
    fn vt_body(c: &mut Cpu, id: u64, script: u32) {
        let n = journal(c, id, 2, 0, true);
        let f13 = c.f[13] as u64;
        c.bus.write64(JOURNAL + 0x80 * (n % 256) + 0x50, f13);
        let v = c.bus.read64(script + 8 * (n % 32));
        answer(c, v)
    }

    fn body_test_a(c: &mut Cpu) {
        vt_body(c, 12, VT_ANS)
    }

    fn body_box_a(c: &mut Cpu) {
        vt_body(c, 13, BOX_S)
    }

    fn body_test_b(c: &mut Cpu) {
        vt_body(c, 14, VT_ANS)
    }

    fn body_box_b(c: &mut Cpu) {
        vt_body(c, 15, BOX_S)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_delete body_delete s10 OVERRIDE_00317E50 f_00317e50__generated;
        fake_radius body_radius s10 OVERRIDE_0032C590 f_0032c590__generated;
        fake_copy body_copy s10 OVERRIDE_00327CC8 f_00327cc8__generated;
        fake_apply body_apply s10 OVERRIDE_0032C770 f_0032c770__generated;
        fake_tri body_tri s10 OVERRIDE_0032CA78 f_0032ca78__generated;
        fake_tri2 body_tri2 s10 OVERRIDE_00328030 f_00328030__generated;
        fake_collide_tree body_collide_tree s10 OVERRIDE_0032CB58 f_0032cb58__generated;
        fake_collide_aabb body_collide_aabb s10 OVERRIDE_0032C928 f_0032c928__generated;
        fake_node_for body_node_for s10 OVERRIDE_003279D0 f_003279d0__generated;
        fake_object_hit body_object_hit s10 OVERRIDE_0032B6E0 f_0032b6e0__generated;
        fake_instance body_instance s11 OVERRIDE_00334888 f_00334888__generated;
        fake_test_a body_test_a s12 OVERRIDE_00361568 f_00361568__generated;
        fake_box_a body_box_a s12 OVERRIDE_00361570 f_00361570__generated;
        fake_test_b body_test_b s12 OVERRIDE_00360A10 f_00360a10__generated;
        fake_box_b body_box_b s12 OVERRIDE_00360A18 f_00360a18__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.bss` quadword and the callees'
    // tables), the fakes armed, the counter cleared, then `fix`.
    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                c.bus.write32(CNT, 0);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`, or `f0`.
    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! wrapped_f0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    wrapped_v0!(old_overlaps, ssx3_ee::s11::f_00330540__generated);
    wrapped_v0!(new_overlaps, a_coll_sphere_tree_overlaps_aabb);
    wrapped_f0!(old_diameter, ssx3_ee::s11::f_003306d8__generated);
    wrapped_f0!(new_diameter, a_coll_sphere_tree_get_diameter);
    wrapped_v0!(old_tri, ssx3_ee::s11::f_00330788__generated);
    wrapped_v0!(new_tri, a_coll_sphere_tree_collide_triangle);
    wrapped_v0!(old_tri2, ssx3_ee::s11::f_00330828__generated);
    wrapped_v0!(new_tri2, a_coll_sphere_tree_collide_triangle2_sided);
    wrapped_v0!(old_sphere, ssx3_ee::s11::f_003308c8__generated);
    wrapped_v0!(new_sphere, a_coll_sphere_tree_collide_sphere_tree);
    wrapped_v0!(old_aabb, ssx3_ee::s11::f_00330950__generated);
    wrapped_v0!(new_aabb, a_coll_sphere_tree_collide_aabb);
    wrapped_v0!(old_volume, ssx3_ee::s11::f_00333ef8__generated);
    wrapped_v0!(new_volume, a_overlap_list_collide_volume);

    // The volume object at `WS` (random words around it) with the tree words `tree` and `copy`.
    fn put_volume(c: &mut Cpu, r: &mut Rng, tree: u32, copy: u32) {
        fill(c, r, WS - 0x40, 0x80);
        c.bus.write32(WS + ST_TREE, tree);
        c.bus.write32(WS + ST_COPY, copy);
    }

    // A tree word the callees only get passed: an address, an opaque pointer, a word with the top
    // bit set, minus one or any word (passed on sign-extended).
    fn passed_tree(r: &mut Rng) -> u32 {
        let any = r.next_u32();
        pick(r, &[TREE_A, OPAQUE, 0x8000_1230, 0xffff_ffff, any])
    }

    // --- CollSphereTree_dtor. --------------------------------------------------------------------

    // Branches: bit 0 of the flags clear (only the copy deleted) or set (the object deleted too,
    // with `a0` the whole register it came as); the flags 0, 1, 2, 3, `1 << 32` (bit 0 clear in a
    // whole-register test), a word with only bit 0 set above the first, or a random 64-bit word;
    // the copy word an address, null, with the top bit, minus one or any word (passed on
    // sign-extended); the vtable store before the first delete; `this` unaligned one seed in
    // three; upper half of `a0` random.
    #[test]
    fn coll_sphere_tree_dtor_boundary() {
        run(
            ssx3_ee::s11::f_003304e8__generated,
            a_coll_sphere_tree_dtor,
            0x0033_04e8,
            &|c, r| {
                build_scripts(c, r);
                let any = r.next_u32();
                let copy = pick(r, &[TREE_B, 0, 0x8000_1230, 0xffff_ffff, any]);
                put_volume(c, r, TREE_A, copy);
                let k = if r.next_u32() % 3 == 0 {
                    4 * (r.next_u32() % 4)
                } else {
                    0
                };
                let any = word64(r);
                let flags = pick(r, &[0, 1, 2, 3, 1 << 32, 0x8000_0001, any]);
                c.g[A0][0] = (WS + k) as u64 | high(r);
                c.g[A1][0] = flags;
            },
        );
    }

    // --- CollSphereTree_OverlapsAABB. ------------------------------------------------------------

    // Branches: each of the six early answers (the sum and difference below the low corner or
    // above the high one, on x, y and z; the first axes tested first) and the answer 1; the radius
    // an edge float (zero, denormal, exponent 255, ones, integers); the tree's centre quadword
    // read at the unaligned tree address (low four bits ignored) and the tree word read again
    // before each radius call and after the third (the fake may switch it to the other tree or
    // change the centre: the third call's effect shows); the corners' words as one-axis pool
    // floats (equal values on both sides of a compare); upper halves of the pointers random.
    #[test]
    fn coll_sphere_tree_overlaps_aabb_boundary() {
        run(old_overlaps, new_overlaps, 0x0033_0540, &|c, r| {
            build_scripts(c, r);
            let k = if r.next_u32() % 3 == 0 {
                4 * (r.next_u32() % 4)
            } else {
                0
            };
            put_volume(c, r, TREE_A + k, 0);
            for tree in [TREE_A, TREE_B] {
                fill(c, r, tree + TREE_BOX - 0x40, 0x20);
                put_quad(c, r, tree + TREE_BOX);
            }
            let other = TREE_B + 4 * (r.next_u32() % 4);
            let (a, b) = (small_f(r), small_f(r));
            build_effects(
                c,
                r,
                &[
                    (WS + ST_TREE, other),
                    (WS + ST_TREE, TREE_A),
                    (TREE_A + TREE_BOX, a),
                    (TREE_B + TREE_BOX + 4, b),
                    (TREE_A + TREE_BOX + 8, b),
                ],
            );
            for corner in [LO, HI] {
                fill(c, r, corner - 0x10, 0x8);
                for axis in 0..3 {
                    let v = small_f(r);
                    c.bus.write32(corner + 4 * axis, v);
                }
            }
            call_args(
                c,
                [
                    WS as u64 | high(r),
                    LO as u64 | high(r),
                    HI as u64 | high(r),
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        });
    }

    // --- CollSphereTree_GetDiameter. -------------------------------------------------------------

    // Branches: the state zero (minus one), nonzero or the top bit only (twice the tree's radius,
    // an edge float, summed on the FPU); the tree word any word (the radius call gets it
    // sign-extended and does not read through it); upper half of `a0` random.
    #[test]
    fn coll_sphere_tree_get_diameter_boundary() {
        run(old_diameter, new_diameter, 0x0033_06d8, &|c, r| {
            build_scripts(c, r);
            let tree = passed_tree(r);
            put_volume(c, r, tree, 0);
            let any = r.next_u32();
            let state = pick(r, &[0, 1, 0x8000_0000, any]);
            c.bus.write32(WS + ST_STATE, state);
            c.g[A0][0] = WS as u64 | high(r);
        });
    }

    // --- CollSphereTree_Transform. ---------------------------------------------------------------

    // Branches: none apart from the order: the copy call gets the copy word and the tree word as
    // they are; the fake may change the copy word (the tree word is set from the one read after
    // the call, and the transform call gets it) or the tree word (overwritten by the store) and
    // clobber `f12` (the transform call gets the caller's); `a1` a whole 64-bit word; the
    // transformed flag set whatever it was; upper half of `a0` random.
    #[test]
    fn coll_sphere_tree_transform_boundary() {
        run(
            ssx3_ee::s11::f_00330710__generated,
            a_coll_sphere_tree_transform,
            0x0033_0710,
            &|c, r| {
                build_scripts(c, r);
                let tree = passed_tree(r);
                let any = r.next_u32();
                let copy = pick(r, &[TREE_B, OPAQUE, 0x8000_1230, 0xffff_ffff, any]);
                put_volume(c, r, tree, copy);
                let flag = r.next_u32();
                c.bus.write32(WS + ST_TRANSFORMED, flag);
                let (x, y) = (r.next_u32(), r.next_u32());
                build_effects(
                    c,
                    r,
                    &[(WS + ST_COPY, x), (WS + ST_COPY, y), (WS + ST_TREE, x)],
                );
                c.f[12] = r.next_u32();
                c.g[A0][0] = WS as u64 | high(r);
                c.g[A1][0] = word64(r);
            },
        );
    }

    // --- CollSphereTree_CollideTriangle and CollideTriangle2Sided. -------------------------------

    // The fixture: the tree word, the extra registers whole (`t0`, `t1` to the callee's `t2`),
    // the outputs (the direction at `t2`, the length at `t3`: the length overlapping the direction
    // or the callee's buffer in the frame).
    fn tri_fixture(c: &mut Cpu, r: &mut Rng) {
        build_scripts(c, r);
        let tree = passed_tree(r);
        put_volume(c, r, tree, 0);
        fill(c, r, OUT - 0x40, 0x40);
        let sp = c.g[SP][0] as u32;
        let k = 4 * (r.next_u32() % 4);
        let out_len = match r.next_u32() % 6 {
            0 => sp - 0x60 + k,
            1 => OUT + k,
            _ => OUT + 0x40,
        };
        let out_dir = if r.next_u32() % 6 == 0 {
            OUT + 4 * (r.next_u32() % 4)
        } else {
            OUT
        };
        let regs = [
            WS as u64 | high(r),
            ptr64(r),
            ptr64(r),
            ptr64(r),
            word64(r),
            word64(r),
            out_dir as u64 | high(r),
            out_len as u64 | high(r),
        ];
        call_args(c, regs);
    }

    // Branches: the triangle test answering 0 (nothing more: 0), or any other 64-bit value (a
    // high word only included: the zero test is on all of `v0`) and then the normal from the
    // frame buffer normalised (a zero normal included: the VU divide of one by zero); the tree
    // word an address, an opaque pointer, a word with the top bit or minus one (passed on
    // sign-extended); the extra registers passed on whole (`t0`, `t1` to the callee's `t2`);
    // the length output overlapping the output direction (`+4`..`+12`: the quadword store
    // comes after the length store) or the frame buffer (the normal is read again after the
    // length is stored); the direction output unaligned (low four bits ignored); upper halves of
    // `a0` and the outputs random.
    #[test]
    fn coll_sphere_tree_collide_triangle_boundary() {
        run(old_tri, new_tri, 0x0033_0788, &tri_fixture);
    }

    // The same branches with the two-sided triangle test.
    #[test]
    fn coll_sphere_tree_collide_triangle2_sided_boundary() {
        run(old_tri2, new_tri2, 0x0033_0828, &tri_fixture);
    }

    // The hit record the sphere tree and box tests fill: random words around it, the register
    // as the address (`+ 4k` one time in three, so that the direction quadword's address is
    // unaligned and the length word's is not).
    fn put_hit(c: &mut Cpu, r: &mut Rng) -> u32 {
        build_scripts(c, r);
        let tree = passed_tree(r);
        put_volume(c, r, tree, 0);
        fill(c, r, HIT - 0x40, 0x60);
        if r.next_u32() % 3 == 0 {
            HIT + 4 * (r.next_u32() % 4)
        } else {
            HIT
        }
    }

    // --- CollSphereTree_CollideSphereTree. -------------------------------------------------------

    // Branches: the tree test answering 0 (0 and nothing more), or any other 64-bit value (a high
    // word only included) and then the direction at `hit + 0x10` normalised in place (a zero
    // direction included: the VU divide of one by zero) with the length stored at `hit + 0x40`;
    // the tree word as in the triangle tests (passed on sign-extended); `a1` a whole 64-bit word;
    // `hit` unaligned by whole words one time in three (the quadword accesses ignore the low
    // four bits) and with upper noise (passed on whole as `a3`).
    #[test]
    fn coll_sphere_tree_collide_sphere_tree_boundary() {
        run(old_sphere, new_sphere, 0x0033_08c8, &|c, r| {
            let hit = put_hit(c, r);
            call_args(
                c,
                [
                    WS as u64 | high(r),
                    ptr64(r),
                    hit as u64 | high(r),
                    word64(r),
                    0,
                    0,
                    0,
                    0,
                ],
            );
        });
    }

    // --- CollSphereTree_CollideAABB. -------------------------------------------------------------

    // Branches: as the sphere tree test (answer 0, or nonzero and the normalised direction with its
    // length), with `hit` the fourth argument, passed on whole as the fifth (`t0`) and as the
    // direction output plus `0x10` (`a3`).
    #[test]
    fn coll_sphere_tree_collide_aabb_boundary() {
        run(old_aabb, new_aabb, 0x0033_0950, &|c, r| {
            let hit = put_hit(c, r);
            call_args(
                c,
                [
                    WS as u64 | high(r),
                    ptr64(r),
                    ptr64(r),
                    hit as u64 | high(r),
                    word64(r),
                    word64(r),
                    word64(r),
                    word64(r),
                ],
            );
        });
    }

    // --- Cell_GatherObjects. ---------------------------------------------------------------------

    // The two objects, their vtables (a random delta word and the method for each slot: the
    // test at `+0x160`/`+0x164`, the box getter at `+0x168`/`+0x16c`) and the boxes the getters
    // answer.
    fn put_objects(c: &mut Cpu, r: &mut Rng) {
        for (obj, vt, test, getter) in [
            (OBJ_A, VT_A, V_TEST_A, V_BOX_A),
            (OBJ_B, VT_B, V_TEST_B, V_BOX_B),
        ] {
            fill(c, r, obj, 0x80);
            c.bus.write32(obj + OBJ_VTABLE, vt);
            fill(c, r, vt + 0x150, 0x20);
            let delta = r.next_u32();
            c.bus.write32(vt + VSLOT_TEST, delta);
            c.bus.write32(vt + VSLOT_TEST + 4, test);
            let delta = r.next_u32();
            c.bus.write32(vt + VSLOT_BOX, delta);
            c.bus.write32(vt + VSLOT_BOX + 4, getter);
        }
        for rbox in [RBOX_A, RBOX_B] {
            put_box(c, r, rbox + BOX_MIN, rbox + BOX_MAX);
        }
    }

    // The stores of the virtual methods the walks read again afterwards: the object a node holds
    // (`nodes` of them), the object's vtable, the context's box, the vtable's slots.
    fn virtual_effects(r: &mut Rng, nodes: u32, extra: &[(u32, u32)]) -> Vec<(u32, u32)> {
        let mut e = vec![
            (OBJ_A + OBJ_VTABLE, VT_B),
            (OBJ_B + OBJ_VTABLE, VT_A),
            (OBJ_A + OBJ_VTABLE, VT_A),
            (VT_A + VSLOT_BOX + 4, V_BOX_B),
            (VT_B + VSLOT_BOX + 4, V_BOX_A),
            (VT_A + VSLOT_BOX, r.next_u32()),
            (VT_B + VSLOT_TEST, r.next_u32()),
        ];
        for k in 0..nodes {
            e.push((NODES + 0x100 * k + NODE_OBJ, OBJ_A));
            e.push((NODES + 0x100 * k + NODE_OBJ, OBJ_B));
        }
        e.extend_from_slice(extra);
        e
    }

    // Branches: the node list empty or up to five nodes; per node the own-box flag (`0x20`: the
    // six compares of the node's box against the context's box, in the old order: a failing
    // one stops the rest), only the object flag (`0x40`: the object's test, answering 0 skips
    // the node (all of `v0`: a high word only counts as true), then the box getter, the
    // object, vtable and the context's box read again around the calls and compared as `<=`), both
    // flags (the own box wins), neither or random flags; the append (`list[*count] = node`,
    // element first, then `*count += 1`, the next node read after both) with the count word
    // the list's first element or the list lying so that the element store hits the count word;
    // the methods' effects (the node's object, an object's vtable, the context's box, a vtable's
    // deltas and methods change inside the calls); the box pointer with noise above; a
    // random delta (the `a0` the method gets) for each slot; upper halves of `a0`, `a1` random.
    #[test]
    fn cell_gather_objects_boundary() {
        run(
            ssx3_ee::s11::f_003309d8__generated,
            a_cell_gather_objects,
            0x0033_09d8,
            &|c, r| {
                build_scripts(c, r);
                put_objects(c, r);
                fill(c, r, CTX - 0x40, 0x40);
                fill(c, r, CELL - 0x40, 0x40);
                fill(c, r, LIST - 0x40, 0x90);
                for b in [BOX_A, BOX_B] {
                    put_box(c, r, b + BOX_MIN, b + BOX_MAX);
                }
                let m = 1 + r.next_u32() % 5;
                let head = if r.next_u32() % 8 == 0 { 0 } else { NODES };
                c.bus.write32(CELL + CELL_HEAD, head);
                for i in 0..m {
                    let node = NODES + 0x100 * i;
                    fill(c, r, node, 0x40);
                    let next = if i + 1 < m { node + 0x100 } else { 0 };
                    c.bus.write32(node + NODE_NEXT, next);
                    let any = r.next_u32();
                    let flags = pick(r, &[0x20, 0x20, 0x40, 0x40, 0x60, 0, 0x2, any]);
                    c.bus.write32(node + NODE_FLAGS, flags);
                    let obj = pick(r, &[OBJ_A, OBJ_B]);
                    c.bus.write32(node + NODE_OBJ, obj);
                    put_box(c, r, node + NODE_MIN, node + NODE_MAX);
                }
                let n0 = r.next_u32() % 4;
                c.bus.write32(CNTW, n0);
                let (list, count) = match r.next_u32() % 6 {
                    0 => (LIST, LIST),
                    1 => (CNTW - 4 * n0, CNTW),
                    _ => (LIST, CNTW),
                };
                if count == LIST {
                    c.bus.write32(LIST, n0);
                }
                c.bus.write32(CTX + CTX_LIST, list);
                c.bus.write32(CTX + CTX_COUNT, count);
                c.bus.write32(CTX + CTX_BOX, BOX_A);
                let effects =
                    virtual_effects(r, m, &[(CTX + CTX_BOX, BOX_B), (CTX + CTX_BOX, BOX_A)]);
                build_effects(c, r, &effects);
                c.g[A0][0] = CTX as u64 | high(r);
                c.g[A1][0] = CELL as u64 | high(r);
            },
        );
    }

    // --- OverlapList_CollideVolume. --------------------------------------------------------------

    // Branches: no objects, no nodes or up to five of each (the effects may change a count
    // between rounds: the counts are read again after each round and compared unsigned with the
    // index); an object skipped (flags `0x41` not both set), tested against the query box (all
    // six strict compares, in the old order) and missing it, or hit: the node cache lookup (a
    // scripted word, read again for the hit test's third argument, with the top bit set
    // sometimes), the hit test (all of `v0`: zero or not, a high word only included; its
    // outputs scripted) and the record written in the old order (constants, the two boxes from the
    // `.bss` quadword read again after the first store, the time and uv after the earlier stores,
    // the id sign-extended); the records aliasing the query box (the box changes between
    // objects) or the global quadword (a second read sees the first store); a node skipped
    // (word `+0x88` zero), taken by its own box (flag `0x20`, six strict compares) or by its
    // object (flag `0x40`: a null object skipped, the test answering 0 skips, then the box
    // getter, the object read again) and then the instance walk with `hits + n * 0x80`, `max - n` and
    // the mode 2, its count added to `n` (a high word only, minus one included: the low word
    // counts); `max` and the mode with upper noise (the mode passed on sign-extended from its
    // low word); the effects as in the gather test, plus stores to the query box, the object
    // bounds, the node words and the global quadword.
    #[test]
    fn overlap_list_collide_volume_boundary() {
        run(old_volume, new_volume, 0x0033_3ef8, &|c, r| {
            build_scripts(c, r);
            put_objects(c, r);
            fill(c, r, OL - 0x40, 0x120);
            fill(c, r, OWNER - 0x40, 0x80);
            fill(c, r, Q - 0x40, 0x40);
            fill(c, r, RECORD_BOX - 0x40, 0x20);
            fill(c, r, HITS - 0x40, 0x80);
            let ol = if r.next_u32() % 8 == 0 {
                OL + 4 * (1 + r.next_u32() % 3)
            } else {
                OL
            };
            c.bus.write32(ol + LIST_OWNER, OWNER);
            let cache = r.next_u32();
            c.bus.write32(OWNER + OWNER_CACHE, cache);
            put_box(c, r, Q + Q_MIN, Q + Q_MAX);
            for o in [OBJ_A, OBJ_B] {
                let any = r.next_u32() & 0xffff;
                let flags = pick(r, &[0x41, 0x41, 0x41, 0x40, 0x01, 0xffff, 0, any]);
                let id = pick(r, &[0, 1, 0x7fff, 0x8000, 0xffff, any]);
                c.bus.write32(o + OBJ_ID, (flags << 16) | id);
                put_box(c, r, o + OBJ_MIN, o + OBJ_MAX);
            }
            for k in 0..5 {
                let node = NODES + 0x100 * k;
                fill(c, r, node, 0x40);
                let active = r.next_u32();
                let active = pick(r, &[0, 1, 1, 1, active]);
                c.bus.write32(node + NODE_ACTIVE, active);
                let any = r.next_u32();
                let flags = pick(r, &[0x20, 0x20, 0x40, 0x40, 0x60, 0, any]);
                c.bus.write32(node + NODE_FLAGS, flags);
                let obj = pick(r, &[0, OBJ_A, OBJ_B]);
                c.bus.write32(node + NODE_OBJ, obj);
                put_box(c, r, node + NODE_MIN, node + NODE_MAX);
                let o = pick(r, &[OBJ_A, OBJ_B]);
                c.bus.write32(ol + LIST_OBJS + 4 * k, o);
                let n = NODES + 0x100 * (r.next_u32() % 5);
                c.bus.write32(ol + LIST_NODES + 4 * k, n);
            }
            let objects = pick(r, &[0, 1, 2, 3, 5]);
            c.bus.write32(ol + LIST_OBJ_COUNT, objects);
            let nodes = pick(r, &[0, 1, 2, 3, 5]);
            c.bus.write32(ol + LIST_NODE_COUNT, nodes);
            let count = r.next_u32() % 4;
            let (flag, other) = (r.next_u32() % 2, r.next_u32());
            let (x, y) = (small_f(r), small_f(r));
            let extra = [
                (ol + LIST_OBJ_COUNT, count),
                (ol + LIST_NODE_COUNT, count),
                (ol + LIST_OBJS + 4 * count, OBJ_A),
                (ol + LIST_OBJS + 4 * count, OBJ_B),
                (ol + LIST_NODES + 4 * count, NODES + 0x100 * count),
                (Q + Q_MAX + 4 * (count % 3), x),
                (Q + Q_MIN + 4 * (count % 3), y),
                (OBJ_A + OBJ_MIN + 4 * (count % 3), x),
                (OBJ_B + OBJ_MAX + 4 * (count % 3), y),
                (NODES + 0x100 * count + NODE_ACTIVE, flag),
                (NODES + 0x100 * count + NODE_FLAGS, other),
                (NODES + 0x100 * count + NODE_MIN + 4 * (count % 3), x),
                (RECORD_BOX + 4 * count, other),
            ];
            let effects = virtual_effects(r, 5, &extra);
            build_effects(c, r, &effects);
            let hits = match r.next_u32() % 8 {
                0 => Q,
                1 => RECORD_BOX - 0x10 * (r.next_u32() % 8),
                _ => HITS,
            };
            let any = r.next_u32();
            let max = pick(r, &[0, 1, 2, 8, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff, any]);
            call_args(
                c,
                [
                    ol as u64 | high(r),
                    Q as u64 | high(r),
                    hits as u64 | high(r),
                    max as u64 | high(r),
                    word64(r),
                    0,
                    0,
                    0,
                ],
            );
        });
    }
}
