//! `src/intersect/riderspheretree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-9`): the triangle recursion of the sphere tree
//! (`SphereTree_CollideTriangleNode`), the release and the lookup of the unpacked bit tree
//! cache (`World_FreeSphereTreeCache`, `SphereTreeCache_GetMasks`), the world line's two-sided
//! triangle test (`CollSegment_CollideTriangle2Sided`, C++ `cWorldLine_Is2SidedTriInt`) and the
//! sphere's triangle test (`CollSphere_CollideTriangle`).
//!
//! The sphere tree, its info record, the cache tables and their globals, the world line and
//! the sphere stay in guest RAM where the register-level code still reads them, through the
//! named offsets below. The primitives these functions call (the point in triangle test, the
//! plane distance, the triangle intersection and its edge test, the free and the bit tree
//! decoder) are still register-level: `call_regs` / `gcall` by address, with the argument
//! registers the old bodies set for them (whole 64-bit `a0`..`a3`, `t0`..`t3` and `f12` where
//! the callee reads them), so the call logs match the old bodies'.
//!
//! The VU0 macro code (the four-lane dot products, `sqrt` through `Q`, the plane scaling and
//! subtraction) goes through `VuF32` lane by lane in the old instruction order; the FPU
//! arithmetic that reaches RAM or a branch (the radius, the distances, the edge test's
//! quotient and square root) goes through `FpuF32`. The vector scratch is Rust values; the
//! buffers a register-level callee reads (the plane point, the child centre, the stack
//! arguments of the recursion, the flipped direction, the distance slot) live in a scratch
//! frame below `sp` at the old offsets.
//!
//! Whole registers: `SphereTree_CollideTriangleNode` takes `this`, `p1`, `p2`, the normal and
//! the depth as 64-bit registers: the old body hands them on unchanged, compares the depth as
//! a whole (zero test, signed against the info's sign-extended limit and 3) and only uses the
//! low word of the depth for the level offset and the child's depth. `p3`, the child offset and
//! the stack arguments pass through `sw`/`lw`, so they are canonical words. The two-sided line
//! test hands every argument register on as it got it and answers the callee's whole `v0`.
//! `CollSphere_CollideTriangle` hands `this`, the three corners, the plane and the output
//! position on whole.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (restored by the
//! old bodies), the dead stack copies of the VU0 results, the VU0 registers, accumulator and
//! `Q`, the FPU leftovers and condition bit (`f0`..`f5`, `f20`, `f21`, and `f12` after the leaf
//! store), `hi`/`lo`, the stale `t`/`a` registers the old bodies leave for callees that do not
//! read them.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `SphereTree_PointInTriangle(this, p1, p2, p3, t0 = point*; f12 = radius)`.
const POINT_IN_TRIANGLE: u32 = 0x0032_d440;
/// `SphereTree_CollideTriangleNode`: the recursion.
const COLLIDE_TRIANGLE_NODE: u32 = 0x0032_d470;
/// `CollSphere_PlaneDistance(sphere, plane, point, out float*)`.
const PLANE_DISTANCE: u32 = 0x0033_0360;
/// `VU0_TriangleIntersect(a, b, c, point)`, with a `f12` tolerance.
const TRIANGLE_INTERSECT: u32 = 0x0032_b6a8;
/// `CollSphere_HitsTriangleEdges(sphere, a, b, c)`.
const HITS_TRIANGLE_EDGES: u32 = 0x0033_0250;
/// `EA_MemFree(ptr)`.
const MEM_FREE: u32 = 0x0031_7e98;
/// `RLE_Decode(dest, compressed tree)`: unpacks a tree's bit tree.
const RLE_DECODE: u32 = 0x0032_b620;

/// The game's `gp`: the `.lit4` constants and the cache globals are read at `gp + off`.
const GP_BASE: u32 = 0x004a_30f0;
/// The literal at `gp - 0x2d70`, the tolerance passed to the triangle intersection in `f12`.
const LIT_TOLERANCE: u32 = 0x2d70;
/// Below this radius (20.0) the recursion does not test the triangle's edges.
const EDGE_TEST_RADIUS: FpuF32 = FpuF32(0x41a0_0000);

// --- Guest layouts (`devvydont-ssx3/include/intersect/spheretree.h`, `worldsphere.h`). --------

/// `SphereTree`: the scale, the worst case distance (the best contact so far), the info record
/// and the child sort order (eight words).
const ST_SCALE: u32 = 0x90;
const ST_WORST_CASE: u32 = 0x94;
const ST_TREE_INFO: u32 = 0x98;
const ST_SORT_ORDER: u32 = 0x9c;
/// `tSphTreeInfo`: the key (tree id), the cache slot of the last lookup, the depth limit, the
/// level table, the compressed tree and the unpacked bit tree.
const TI_KEY: u32 = 0x0;
const TI_SLOT: u32 = 0x4;
const TI_DEPTH: u32 = 0xc;
const TI_LEVELS: u32 = 0x20;
const TI_CMP_TREE: u32 = 0x24;
const TI_BIT_TREE: u32 = 0x28;
/// One level of the table is 12 bytes: the radius, the child centre step and the index stride.
const LEVEL_SIZE: u32 = 12;
const LV_RADIUS: u32 = 0x0;
const LV_STRIDE: u32 = 0x8;
/// The centre step of the children of level `d` sits in the entry of level `d + 1` (+4 + 12).
const LV_CHILD_STEP: u32 = 0x10;
/// The deepest level (exclusive) whose children the recursion visits; compared against the
/// whole depth register.
const MAX_DEPTH: i64 = 3;

/// The recursion's scratch frame below `sp`, at the offsets the old 0x140-byte frame used for
/// the same words. Everything a callee is handed from it: the two stack argument words (the
/// out pointers, `lw`: 4 bytes each, at `ARG_OUT_A` and `ARG_OUT_B` of an `sp`: the entry `sp`
/// holds ours, the frame base the ones the recursion reads), the plane point (read by the
/// point test, a quad) and the child centre (read by the recursion, a quad). No callee writes
/// through any of them (see `sphere_tree_collide_triangle_node`), so 0x30 bytes cover every
/// byte a callee can reach.
const NODE_FRAME: u32 = 0x30;
const ARG_OUT_A: u32 = 0x0;
const ARG_OUT_B: u32 = 0x8;
const NODE_PLANE_POINT: u32 = 0x10;
const NODE_CHILD_POS: u32 = 0x20;

/// `cWorldSphere`: the centre and the radius.
const WS_CENTER: u32 = 0x60;
const WS_RADIUS: u32 = 0x70;
/// `cWorldLine`: the vtable pointer and the direction; the vtable slot is `{ short delta; short;
/// fn }` at +0x20 (`+ 4` for the function).
const WL_VTABLE: u32 = 0x50;
const WL_DIR: u32 = 0x70;
const VT_DELTA: u32 = 0x20;
const VT_FN: u32 = 0x24;

/// The unpacked bit tree cache (globals at `gp + off`): small trees (depth below the limit in
/// `BIG_DEPTH`) and big ones each have a table of buffers, a table of the tree ids they hold,
/// their count and the next buffer to replace.
const SMALL_BUFFERS: u32 = GP_BASE + 0xed8;
const SMALL_IDS: u32 = GP_BASE + 0xedc;
const SMALL_NUM: u32 = GP_BASE + 0xee0;
const SMALL_NEXT: u32 = GP_BASE + 0xee4;
const BIG_BUFFERS: u32 = GP_BASE + 0xee8;
const BIG_IDS: u32 = GP_BASE + 0xeec;
const BIG_NUM: u32 = GP_BASE + 0xef0;
const BIG_NEXT: u32 = GP_BASE + 0xef4;
const BIG_DEPTH: u32 = GP_BASE + 0xef8;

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

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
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

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function `f` with whole 64-bit `a0`..`a3` and the `t0`.. registers `t` (the
/// ones it reads; `gcall` only sets the word `a0`..`a3`); its whole `v0`.
fn call_regs(c: &mut Cpu, f: u32, a: [u64; 4], t: &[u64]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = *v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `div` of two words: the remainder (the hardware's for a zero divisor: the dividend; and for
/// `MIN / -1`: 0).
fn rem_s32(n: u32, d: u32) -> u32 {
    let (n, d) = (n as i32, d as i32);
    if d == 0 {
        n as u32
    } else {
        n.wrapping_rem(d) as u32
    }
}

// --- The functions. ----------------------------------------------------------------------------

/// Whether the segment of the triangle's edge `edge` (from the corner `diff` is measured
/// from, `ee` = `diff . diff`) stays clear of the sphere of squared radius `rr` around the
/// point: behind the corner, farther from the line than the radius, or too short to reach the
/// sphere.
fn edge_misses(edge: V4, diff: V4, ee: FpuF32, rr: FpuF32) -> bool {
    let len = fp(VuF32::sqrt(vdot(edge, edge)));
    let along = fp(vdot(diff, edge)).div(len);
    if along.lt(FpuF32::ZERO) {
        return true;
    }
    let perp = ee - along * along;
    if rr.lt(perp) {
        return true;
    }
    let reach = along - (rr - perp).sqrt();
    len.lt(reach)
}

/// The edge tests of `SphereTree_CollideTriangleNode` for a point the triangle test missed:
/// whether the point's sphere (radius `radius`) is within reach of the corner `p1` or of one of
/// the edges `p1`..`p2`, `p1`..`p3`, `p2`..`p3`. Every quad is read from RAM again here.
fn near_triangle_edges(c: &mut Cpu, pos: u32, p1: u32, p2: u32, p3: u32, radius: FpuF32) -> bool {
    let rr = radius * radius;
    let q1 = rdq(c, p1);
    let diff = vsub(rdq(c, pos), q1);
    let ee = fp(vdot(diff, diff));
    if !rr.lt(ee) {
        return true;
    }
    let q2 = rdq(c, p2);
    if !edge_misses(vsub(q2, q1), diff, ee, rr) {
        return true;
    }
    let q3 = rdq(c, p3);
    if !edge_misses(vsub(q3, q1), diff, ee, rr) {
        return true;
    }
    let diff2 = vsub(rdq(c, pos), q2);
    let ee2 = fp(vdot(diff2, diff2));
    !edge_misses(vsub(q3, q2), diff2, ee2, rr)
}

/// `SphereTree_CollideTriangleNode(this, p1, p2, p3, normal*, pos*, depth, node offset; stack:
/// out a*, out b*)` (0x32d470): one node of the sphere tree against the triangle `p1 p2 p3`:
/// the node centre `*pos` against the triangle's plane (`normal`), its distance to the plane
/// against the level's radius (times the tree's scale) plus the worst case so far. A node
/// whose sphere reaches the triangle (the point test, or, for radii of 20 and more, the corner
/// and edge tests) either (at a leaf) stores the contact normal and the plane point in the two
/// outputs and the new worst case in the tree, or (above the leaves) recurses into the children
/// whose bit is set in the node's mask, in the tree's sort order.
///
/// `this`, `p1`, `p2`, `normal` and `depth` are whole registers (see the module notes); `stack`
/// is `sp` at entry: the two output pointers are read from `stack` and `stack + 8` when the
/// old body reads them (the first after the plane point, the second after the first output is
/// stored), and the recursion passes them on at its own stack arguments.
///
/// The scratch frame is 0x30 bytes, not the old 0x140. The old frame held: the outgoing
/// stack arguments (+0x00, +0x08), the plane point (+0x10) and the child centre (+0x20), the
/// only addresses ever taken (`sp + 0x10` into `t0` of the point test, `sp + 0x20` into `t1` of
/// the recursion; the stack arguments are `sp + 0` / `sp + 8` by convention), all kept here at
/// the same offsets; the VU0 round trip temporaries (+0x20 before it is the child centre, and
/// +0x30 .. +0x70: each written and read back in straight-line code between calls, never
/// address-taken); the spilled `p3`, `base` and mask (+0x80, +0x84, +0x88: Rust locals here);
/// and the saves (`ra` +0x90, `s0`..`s8` +0x120 .. +0xa0, `f20` / `f21` +0x130 / +0x138),
/// restored on exit. What callees can do with the
/// handed addresses: the point test (`SphereTree_PointInTriangle`, which drops `this`) passes
/// `p1`, `p2`, `p3` and the plane point on to `VU0_TriangleIntersect`, a leaf that only `lqc2`s
/// those four quads and stores nothing; the recursion only reads `normal`, the child centre and
/// its two stack words (`lw` at `sp` and `sp + 8`, the old body's `sp + 0x140` / `sp + 0x148`);
/// the only stores through pointers in the old body are the leaf's two output quads and the
/// worst case word, none through a handed buffer. So the maximal extent a callee writes in the
/// scratch is 0 bytes and the one it reads is 12 bytes of stack arguments plus two quads.
#[allow(clippy::too_many_arguments)]
pub fn sphere_tree_collide_triangle_node(
    c: &mut Cpu,
    this: u64,
    p1: u64,
    p2: u64,
    p3: u32,
    normal: u64,
    pos: u32,
    depth: u64,
    base: u32,
    stack: u32,
) -> R<()> {
    let (this_at, p1_at, p2_at, norm_at) = (this as u32, p1 as u32, p2 as u32, normal as u32);
    let pos_q = rdq(c, pos);
    let diff = vsub(pos_q, rdq(c, p1_at));
    let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
    let scale = rdf(c, this_at.wrapping_add(ST_SCALE));
    let norm = rdq(c, norm_at);
    let plane_dist = fp(vdot(norm, diff));
    let level = (depth as u32).wrapping_mul(LEVEL_SIZE);
    let levels = rd32(c, info.wrapping_add(TI_LEVELS));
    let radius = rdf(c, levels.wrapping_add(level).wrapping_add(LV_RADIUS)) * scale;
    if depth == 0 && plane_dist.lt(FpuF32::ZERO) {
        return Ok(());
    }
    let worst = rdf(c, this_at.wrapping_add(ST_WORST_CASE));
    if !plane_dist.lt(radius + worst) {
        return Ok(());
    }
    let bits = rd32(c, info.wrapping_add(TI_BIT_TREE));
    let limit = rd32(c, info.wrapping_add(TI_DEPTH)) as i32 as i64;
    // The node's mask byte, read once whatever the depth.
    let mask = c.lbu(bits.wrapping_add(base)) as u32;
    let d = depth as i64;
    let leaf = !(d < limit && d < MAX_DEPTH && mask != 0);
    framed(c, NODE_FRAME, |c, buf| {
        let plane_pt = buf.wrapping_add(NODE_PLANE_POINT);
        let child_pos = buf.wrapping_add(NODE_CHILD_POS);
        wrq(c, plane_pt, vsub(pos_q, vscale(norm, vu(plane_dist))));
        c.f[12] = radius.0;
        let args = [this, p1, p2, sx(p3)];
        let hit = call_regs(c, POINT_IN_TRIANGLE, args, &[sx(plane_pt)])? != 0;
        if !hit
            && (leaf
                || radius.lt(EDGE_TEST_RADIUS)
                || !near_triangle_edges(c, pos, p1_at, p2_at, p3, radius))
        {
            return Ok(());
        }
        if leaf {
            let offset = plane_dist - radius;
            let worst = rdf(c, this_at.wrapping_add(ST_WORST_CASE));
            if !offset.lt(worst) {
                return Ok(());
            }
            let n = vscale(rdq(c, norm_at), vu(-offset));
            let out_a = rd32(c, stack.wrapping_add(ARG_OUT_A));
            let pp = rdq(c, plane_pt);
            wrq(c, out_a, n);
            let out_b = rd32(c, stack.wrapping_add(ARG_OUT_B));
            wrq(c, out_b, pp);
            wrf(c, this_at.wrapping_add(ST_WORST_CASE), offset);
            return Ok(());
        }
        let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
        let levels = rd32(c, info.wrapping_add(TI_LEVELS));
        let centre_step = rdf(c, levels.wrapping_add(level).wrapping_add(LV_CHILD_STEP));
        for i in 0..8u32 {
            let k = rd32(c, this_at.wrapping_add(ST_SORT_ORDER + 4 * i));
            if (mask >> (k & 31)) & 1 == 0 {
                continue;
            }
            let axis = rdq(c, this_at.wrapping_add(k << 4));
            let child = vadd(rdq(c, pos), vscale(axis, vu(centre_step)));
            wrq(c, child_pos, child);
            let info = rd32(c, this_at.wrapping_add(ST_TREE_INFO));
            let levels = rd32(c, info.wrapping_add(TI_LEVELS));
            let stride = rd32(c, levels.wrapping_add(level).wrapping_add(LV_STRIDE));
            let out_b = rd32(c, stack.wrapping_add(ARG_OUT_B));
            let out_a = rd32(c, stack.wrapping_add(ARG_OUT_A));
            wr32(c, buf.wrapping_add(ARG_OUT_B), out_b);
            wr32(c, buf.wrapping_add(ARG_OUT_A), out_a);
            let node = base.wrapping_add(k.wrapping_add(1).wrapping_mul(stride));
            let child_depth = sx((depth as u32).wrapping_add(1));
            let t = [normal, sx(child_pos), child_depth, sx(node)];
            call_regs(c, COLLIDE_TRIANGLE_NODE, args, &t)?;
        }
        Ok(())
    })
}

/// Free the buffers of one cache table and the table itself (`World_FreeSphereTreeCache`): each
/// non-null entry, then the table, then the table pointer is cleared. The count and the table
/// pointer are read again after each free (the callee can change them), as the old body does.
fn free_buffer_table(c: &mut Cpu, table_g: u32, count_g: u32) -> R<()> {
    let mut table = rd32(c, table_g);
    if table == 0 {
        return Ok(());
    }
    let mut n = rd32(c, count_g) as i32;
    let mut i = 0i32;
    while i < n {
        let current = rd32(c, table_g);
        let buffer = rd32(c, current.wrapping_add((i as u32) << 2));
        if buffer != 0 {
            gcall(c, MEM_FREE, [buffer])?;
        }
        n = rd32(c, count_g) as i32;
        i += 1;
        table = rd32(c, table_g);
    }
    if table != 0 {
        gcall(c, MEM_FREE, [table])?;
    }
    wr32(c, table_g, 0);
    Ok(())
}

/// Free the tree id table of a cache and clear its pointer (nothing is written when it is null).
fn free_id_table(c: &mut Cpu, ids_g: u32) -> R<()> {
    let ids = rd32(c, ids_g);
    if ids != 0 {
        gcall(c, MEM_FREE, [ids])?;
        wr32(c, ids_g, 0);
    }
    Ok(())
}

/// `World_FreeSphereTreeCache()` (0x32de20): frees both caches (the small and the big trees').
pub fn world_free_sphere_tree_cache(c: &mut Cpu) -> R<()> {
    free_buffer_table(c, SMALL_BUFFERS, SMALL_NUM)?;
    free_id_table(c, SMALL_IDS)?;
    free_buffer_table(c, BIG_BUFFERS, BIG_NUM)?;
    free_id_table(c, BIG_IDS)
}

/// `SphereTreeCache_GetMasks(info)` (0x32df28): the unpacked bit tree of a compressed sphere
/// tree. The cache of the tree's size class (depth below `BIG_DEPTH`: small) is asked for the
/// tree's key, first at the slot the info remembers (`info + 4`), then through the whole table
/// (the slot is updated); a miss decodes the compressed tree into the next buffer, records the
/// key there, points the info's slot at it and advances the round robin. The table, id and
/// count pointers are read once, as the old body does; the slot and next-buffer words are
/// read and written in the old order (`info + 4` may alias a global).
pub fn sphere_tree_cache_get_masks(c: &mut Cpu, info: u32) -> R<u32> {
    let key = rd32(c, info.wrapping_add(TI_KEY));
    let depth = rd32(c, info.wrapping_add(TI_DEPTH)) as i32;
    let slot = info.wrapping_add(TI_SLOT);
    let big_depth = rd32(c, BIG_DEPTH) as i32;
    let (ids_g, num_g, next_g, buffers_g) = if depth < big_depth {
        (SMALL_IDS, SMALL_NUM, SMALL_NEXT, SMALL_BUFFERS)
    } else {
        (BIG_IDS, BIG_NUM, BIG_NEXT, BIG_BUFFERS)
    };
    let idx = rd32(c, slot);
    let ids = rd32(c, ids_g);
    if rd32(c, ids.wrapping_add(idx << 2)) == key {
        let buffers = rd32(c, buffers_g);
        return Ok(rd32(c, buffers.wrapping_add(idx << 2)));
    }
    let n = rd32(c, num_g) as i32;
    let mut i = 0i32;
    while i < n {
        if rd32(c, ids.wrapping_add((i as u32) << 2)) == key {
            wr32(c, slot, i as u32);
            let buffers = rd32(c, buffers_g);
            return Ok(rd32(c, buffers.wrapping_add((i as u32) << 2)));
        }
        i += 1;
    }
    let next = rd32(c, next_g);
    let buffers = rd32(c, buffers_g);
    let cmp_tree = rd32(c, info.wrapping_add(TI_CMP_TREE));
    let dest = rd32(c, buffers.wrapping_add(next << 2));
    gcall(c, RLE_DECODE, [dest, cmp_tree])?;
    let next = rd32(c, next_g);
    let ids = rd32(c, ids_g);
    wr32(c, ids.wrapping_add(next << 2), key);
    let next = rd32(c, next_g);
    wr32(c, slot, next);
    let next = rd32(c, next_g);
    let num = rd32(c, num_g);
    wr32(c, next_g, next.wrapping_add(1));
    let buffers = rd32(c, buffers_g);
    wr32(c, next_g, rem_s32(next.wrapping_add(1), num));
    let idx = rd32(c, slot);
    Ok(rd32(c, buffers.wrapping_add(idx << 2)))
}

/// `CollSegment_CollideTriangle2Sided(this, a1, a2, a3, v*, t1, t2, t3)` (0x32e5e8; C++
/// `cWorldLine_Is2SidedTriInt`): calls the triangle test of the world line's vtable
/// (`this + delta`, same arguments) with the vector `v` as it is when it faces the line's
/// direction (the four-lane dot product with `this + 0x70` is not negative), else with a
/// copy of it negated (in a scratch quad below `sp`). Answers the callee's whole `v0`.
///
/// Every argument is a whole register, handed on as it came; `this`'s low word is the address
/// and the vtable slot's delta is added to it.
///
/// No stack argument is passed to or consumed by the virtual: the only vtable that holds this
/// function is `cWorldLine_vtbl` (0x48e6a8; nothing else in the image references 0x32e5e8 and
/// nothing calls it directly), whose slot 4 is `{ delta 0, 0x32e4d0 }`, `CollSegment_CollideTriangle`
/// (`cWorldLine::IsTriInt`, native in `riderspheretree_3`). Its declared signature
/// `IsTriInt(this, a, b, c, n, ipos, inorm, param)` is eight register arguments (`a0`..`a3`,
/// `t0`..`t3`); its body has a 0x40-byte frame whose highest access is `sp + 0x38` and only calls
/// the leaf `VU0_TriangleIntersect` (0x32b6a8), which reads `a0`..`a3` and no stack. The old
/// body's 0x30-byte frame held only the negated copy (+0x00, handed on in `t0`), a dead copy of
/// it (+0x10) and `ra` (+0x20), so there is no outgoing stack word to forward.
#[allow(clippy::too_many_arguments)]
pub fn coll_segment_collide_triangle_2sided(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    v: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    let (this_at, v_at) = (this as u32, v as u32);
    let dir = rdq(c, this_at.wrapping_add(WL_DIR));
    let facing = fp(vdot(dir, rdq(c, v_at)));
    let vtable = rd32(c, this_at.wrapping_add(WL_VTABLE));
    let delta = c.lh(vtable.wrapping_add(VT_DELTA)) as u32;
    let f = rd32(c, vtable.wrapping_add(VT_FN));
    let new_this = sx(this_at.wrapping_add(delta));
    if !facing.lt(FpuF32::ZERO) {
        return call_regs(c, f, [new_this, a1, a2, a3], &[v, t1, t2, t3]);
    }
    framed(c, 0x10, |c, buf| {
        let flipped = vscale(rdq(c, v_at), VuF32(0xbf80_0000));
        wrq(c, buf, flipped);
        call_regs(c, f, [new_this, a1, a2, a3], &[sx(buf), t1, t2, t3])
    })
}

/// `CollSphere_CollideTriangle(this, p0, p1, p2, plane*, out pos*, out dir*, out dist*)`
/// (0x32fe78): the signed distance of the sphere centre to the plane (the plane distance
/// callee fills it; it answers 0 when there is none); the contact point on the plane (the
/// centre minus the plane normal times the distance) is stored first, then it is tested
/// against the triangle and, if outside, against its edges. On a hit the plane normal and the
/// penetration depth (radius minus the distance) are stored and 1 is returned.
///
/// `this`, the corners, the plane and the output position are whole registers, handed on to
/// the callees as they came (the callees read them as pointers).
#[allow(clippy::too_many_arguments)]
pub fn coll_sphere_collide_triangle(
    c: &mut Cpu,
    this: u64,
    p0: u64,
    p1: u64,
    p2: u64,
    plane: u64,
    out_pos: u64,
    out_dir: u32,
    out_dist: u32,
) -> R<bool> {
    let (this_at, plane_at) = (this as u32, plane as u32);
    framed(c, 0x10, |c, slot| {
        if call_regs(c, PLANE_DISTANCE, [this, plane, p0, sx(slot)], &[])? == 0 {
            return Ok(false);
        }
        let dist = rdf(c, slot);
        let plane_q = rdq(c, plane_at);
        let offset = vscale(plane_q, vu(dist));
        let center = rdq(c, this_at.wrapping_add(WS_CENTER));
        wrq(c, out_pos as u32, vsub(center, offset));
        c.f[12] = lit(c, LIT_TOLERANCE).0;
        let hit = call_regs(c, TRIANGLE_INTERSECT, [p0, p1, p2, out_pos], &[])? != 0
            || call_regs(c, HITS_TRIANGLE_EDGES, [this, p0, p1, p2], &[])? != 0;
        if !hit {
            return Ok(false);
        }
        let plane_q = rdq(c, plane_at);
        let dist = rdf(c, slot);
        wrq(c, out_dir, plane_q);
        let radius = rdf(c, this_at.wrapping_add(WS_RADIUS));
        wrf(c, out_dist, radius - dist);
        Ok(true)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    done64(c, ra, r.map(sx));
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_sphere_tree_collide_triangle_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let stack = c.g[SP][0] as u32;
    let r = sphere_tree_collide_triangle_node(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg64(c, 4),
        arg(c, 5),
        arg64(c, 6),
        arg(c, 7),
        stack,
    );
    done_void(c, ra, r);
}

fn a_world_free_sphere_tree_cache(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_free_sphere_tree_cache(c);
    done_void(c, ra, r);
}

fn a_sphere_tree_cache_get_masks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_cache_get_masks(c, arg(c, 0));
    done(c, ra, r);
}

fn a_coll_segment_collide_triangle_2sided(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_segment_collide_triangle_2sided(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done64(c, ra, r);
}

fn a_coll_sphere_collide_triangle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_sphere_collide_triangle(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg(c, 6),
        arg(c, 7),
    );
    done(c, ra, r.map(u32::from));
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_d470,
        a_sphere_tree_collide_triangle_node,
        "SphereTree_CollideTriangleNode",
    ),
    (
        0x0032_de20,
        a_world_free_sphere_tree_cache,
        "World_FreeSphereTreeCache",
    ),
    (
        0x0032_df28,
        a_sphere_tree_cache_get_masks,
        "SphereTreeCache_GetMasks",
    ),
    (
        0x0032_e5e8,
        a_coll_segment_collide_triangle_2sided,
        "CollSegment_CollideTriangle2Sided",
    ),
    (
        0x0032_fe78,
        a_coll_sphere_collide_triangle,
        "CollSphere_CollideTriangle",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, put_vec, Rng, DATA};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x80f0;
    const MAGIC: u32 = 0x5e0a_000f;
    /// The call counter, the script of answers the fakes read (+0: the answer of the point test
    /// or the plane distance, +8: the plane distance, +16: the triangle intersection or the
    /// vtable call, +24: the edge test), the scheduled mutation (call number, address, value),
    /// which of the triangle fake's extra logs are on, the word the wrappers store the result in
    /// and the fakes' log: one 0x80-byte slot per call.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const MUT: u32 = DATA + 0x10f80;
    const MODE: u32 = DATA + 0x10f90;
    const RESULT: u32 = DATA + 0x10ff0;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x80;
    /// The integer argument registers `a0`..`a3`, `t0`..`t3`.
    const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    /// Fixture data (all 16-aligned).
    const SELF: u32 = DATA + 0x20000;
    const INFO: u32 = DATA + 0x20200;
    const INFO2: u32 = DATA + 0x20240;
    /// The level tables: each sits in the middle of a filled span, so the depths -2 .. 6 (and
    /// the child step of depth 6) all read defined entries.
    const LEVELS: u32 = DATA + 0x20400;
    const LEVELS2: u32 = DATA + 0x20600;
    const BITS: u32 = DATA + 0x20800;
    const POS: u32 = DATA + 0x20900;
    const NORM: u32 = DATA + 0x20910;
    const P1: u32 = DATA + 0x20a00;
    const P2: u32 = DATA + 0x20a10;
    const P3: u32 = DATA + 0x20a20;
    const OUT_A: u32 = DATA + 0x20b00;
    const OUT_B: u32 = DATA + 0x20b10;
    const PLANE: u32 = DATA + 0x20c00;
    const OUT_POS: u32 = DATA + 0x20c10;
    const OUT_DIR: u32 = DATA + 0x20c20;
    const OUT_DIST: u32 = DATA + 0x20c30;
    const V: u32 = DATA + 0x20d00;
    const VTABLE: u32 = DATA + 0x20d40;
    /// The line's real vtable callee (`CollSegment_CollideTriangle`) writes the hit point, the
    /// normal and the parameter through its `t1`..`t3`: bounded destinations for them.
    const LINE_HIT: u32 = DATA + 0x20e00;
    const LINE_NORMAL: u32 = DATA + 0x20e10;
    const LINE_PARAM: u32 = DATA + 0x20e20;
    /// Fresh valid destinations for the recursion's two stack argument words (out pointers).
    const ALT_A: u32 = DATA + 0x20e40;
    const ALT_B: u32 = DATA + 0x20e50;
    /// `CollSegment_CollideTriangle` (the `IsTriInt` slot of `cWorldLine_vtbl`).
    const SEGMENT_TRIANGLE: u32 = 0x0032_e4d0;
    /// The cache tables: two buffer tables and two id tables (16 words each) per size class, to
    /// mutate the globals between.
    const TAB_S: u32 = DATA + 0x21000;
    const TAB_S2: u32 = DATA + 0x21040;
    const IDS_S: u32 = DATA + 0x21080;
    const IDS_S2: u32 = DATA + 0x210c0;
    const TAB_B: u32 = DATA + 0x21100;
    const TAB_B2: u32 = DATA + 0x21140;
    const IDS_B: u32 = DATA + 0x21180;
    const IDS_B2: u32 = DATA + 0x211c0;
    const INFO3: u32 = DATA + 0x21200;
    /// Entry counts of a cache (small, zero, negative, the minimum).
    const COUNTS: [u32; 9] = [0, 1, 2, 3, 5, 6, 8, u32::MAX, 0x8000_0000];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write32(at, v as u32);
        c.bus.write32(at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> f32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => pickf(r, of).to_bits(),
        }
    }

    fn vec_of(r: &mut Rng, of: &[f32]) -> [u32; 4] {
        std::array::from_fn(|_| fpick(r, of))
    }

    /// A register with a random upper half over the low word `v`.
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        ((r.next_u32() as u64) << 32) | v as u64
    }

    /// The low words as canonical (sign-extended) registers.
    fn sext(lows: &[u32]) -> Vec<u64> {
        lows.iter().map(|&v| sx(v)).collect()
    }

    fn widen(r: &mut Rng, lows: &[u32]) -> Vec<u64> {
        lows.iter().map(|&v| noncanonical(r, v)).collect()
    }

    /// Registers over the given low words: canonical or with random upper halves.
    fn regs_of(r: &mut Rng, lows: &[u32]) -> Vec<u64> {
        if r.next_u32() & 1 == 0 {
            sext(lows)
        } else {
            widen(r, lows)
        }
    }

    /// The integer argument registers `a0`..`a3`, `t0`..`t3`, whole.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = *v;
        }
    }

    /// The two stack arguments, at `sp` and `sp + 8`.
    fn stack_args(c: &mut Cpu, a: u64, b: u64) {
        let sp = c.g[SP][0] as u32;
        put64(c, sp, a);
        put64(c, sp + 8, b);
    }

    fn lanes(v: [f32; 4]) -> [u32; 4] {
        v.map(f32::to_bits)
    }

    /// `a + b * s` per lane.
    fn host_add(a: [f32; 4], b: [f32; 4], s: f32) -> [f32; 4] {
        std::array::from_fn(|i| a[i] + b[i] * s)
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// The call number and the log slot of this call.
    fn next_slot(c: &mut Cpu) -> (u32, u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        (n, FAKE_LOG + SLOT * (n % 32))
    }

    /// The scheduled mutation: at call number `MUT` the word at `MUT + 4` becomes `MUT + 8`.
    fn mutate(c: &mut Cpu, n: u32) {
        if c.bus.read32(MUT) == n {
            let (at, v) = (c.bus.read32(MUT + 4), c.bus.read32(MUT + 8));
            c.bus.write32(at, v);
        }
    }

    /// A whole register for the log. The bodies pass buffers of their own frames, which sit at
    /// different stack addresses in the old and the typed body: a low word in the stack window
    /// is logged as 1 (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        let sp = crate::difftest::SP;
        if (sp - 0x1000..sp).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// The whole registers, one 8-byte word each from `at`.
    fn log_regs(c: &mut Cpu, at: u32, regs: &[usize]) {
        for (i, reg) in regs.iter().enumerate() {
            let v = reg64(c, *reg);
            put64(c, at + 8 * i as u32, v);
        }
    }

    /// The quad at `from`, at `at`.
    fn log_quad(c: &mut Cpu, at: u32, from: u32) {
        let q = c.bus.read128(from);
        c.bus.write128(at, q);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u64 = $ans;
                    let v = f(c);
                    answer(c, v)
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
        // `EA_MemFree(ptr)`: logs the pointer, answers 0.
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            let (n, at) = next_slot(c);
            mutate(c, n);
            log_regs(c, at, &[A0]);
            0
        };
        // `RLE_Decode(dest, compressed)`: logs both, answers 0.
        fake_rle s10 OVERRIDE_0032B620 f_0032b620__generated |c| {
            let (n, at) = next_slot(c);
            mutate(c, n);
            log_regs(c, at, &[A0, A1]);
            0
        };
        // `VU0_TriangleIntersect` (the sphere's triangle test) and, through the line's vtable,
        // the callee of the two-sided test: `a0`..`a3`, `f12`, `f13`; with `MODE & 1` the extra
        // registers `t0`..`t3` and the quad at `t0`, with `MODE & 2` the quad at `a3`.
        fake_tri s10 OVERRIDE_0032B6A8 f_0032b6a8__generated |c| {
            let (_, at) = next_slot(c);
            log_regs(c, at, &[A0, A1, A2, A3]);
            let (f12, f13) = (c.f[12], c.f[13]);
            c.bus.write32(at + 0x20, f12);
            c.bus.write32(at + 0x24, f13);
            let mode = c.bus.read32(MODE);
            if mode & 1 != 0 {
                log_regs(c, at + 0x30, &[T0, T1, T2, T3]);
                let t0 = c.g[T0][0] as u32;
                log_quad(c, at + 0x50, t0);
            }
            if mode & 2 != 0 {
                let a3 = c.g[A3][0] as u32;
                log_quad(c, at + 0x60, a3);
            }
            c.bus.read64(SCRIPT + 16)
        };
        // `SphereTree_PointInTriangle`: reads `t0` (and `a0`..`a3`) and loads `f12` itself.
        fake_pit s11 OVERRIDE_0032D440 f_0032d440__generated |c| {
            let (n, at) = next_slot(c);
            mutate(c, n);
            log_regs(c, at, &[T0]);
            log_regs(c, at + 0x20, &[A0, A1, A2, A3]);
            let f12 = c.f[12];
            c.bus.write32(at + 0x40, f12);
            let t0 = c.g[T0][0] as u32;
            log_quad(c, at + 0x50, t0);
            c.bus.read64(SCRIPT)
        };
        // `CollSphere_PlaneDistance(sphere, plane, point, out float*)`: the scripted distance
        // through the out pointer, the scripted answer.
        fake_plane_distance s11 OVERRIDE_00330360 f_00330360__generated |c| {
            let (_, at) = next_slot(c);
            log_regs(c, at, &[A0, A1, A2, A3]);
            let f12 = c.f[12];
            c.bus.write32(at + 0x20, f12);
            let out = c.g[A3][0] as u32;
            let dist = c.bus.read32(SCRIPT + 8);
            c.bus.write32(out, dist);
            c.bus.read64(SCRIPT)
        };
        // `CollSphere_HitsTriangleEdges`.
        fake_edges s11 OVERRIDE_00330250 f_00330250__generated |c| {
            let (_, at) = next_slot(c);
            log_regs(c, at, &[A0, A1, A2, A3]);
            let f12 = c.f[12];
            c.bus.write32(at + 0x20, f12);
            c.bus.read64(SCRIPT + 24)
        };
        // The recursion: the extra registers and the arguments whole, `f12`, the two stack
        // arguments and the child centre quad (at `t1`), answers 0.
        fake_triangle_node s11 OVERRIDE_0032D470 f_0032d470__generated |c| {
            let (n, at) = next_slot(c);
            mutate(c, n);
            log_regs(c, at, &[T0, T1, T2, T3]);
            log_regs(c, at + 0x20, &[A0, A1, A2, A3]);
            let f12 = c.f[12];
            let sp = c.g[SP][0] as u32;
            let (out_a, out_b) = (c.bus.read32(sp), c.bus.read32(sp + 8));
            c.bus.write32(at + 0x40, f12);
            c.bus.write32(at + 0x48, out_a);
            c.bus.write32(at + 0x4c, out_b);
            let t1 = c.g[T1][0] as u32;
            log_quad(c, at + 0x60, t1);
            0
        };
    }

    /// A scrambled machine at `entry`, the fakes armed, the image loaded (the `.lit4` pool and
    /// the cache globals), the stack window zeroed, the call counter and the mutation reset,
    /// then `fix`.
    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_000f ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, MUT, u32::MAX);
                put32(c, MODE, 0);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store the whole `v0` the oracle compares.
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    // --- SphereTree_CollideTriangleNode. ---------------------------------------------------------

    /// The level table at `at` (depths -2 .. 6): per level the radius (from `radii`), the child
    /// step (read at the entry of depth + 1, +4) and the index stride.
    fn level_table(c: &mut Cpu, r: &mut Rng, at: u32, radii: &[f32]) {
        fill(c, r, at - 0x80, 0x60);
        for d in -2i32..=6 {
            let entry = at.wrapping_add((d * LEVEL_SIZE as i32) as u32);
            let radius = fpick(r, radii);
            let step = fpick(r, &[0.5, 1.0, 2.0, 0.25, -1.0, 0.0]);
            let stride = pick(r, &[1, 2, 3, 8, 0x10, 0x40, 0x100, 0xffff_ff00]);
            put32(c, entry + LV_RADIUS, radius);
            put32(c, entry + 4, step);
            put32(c, entry + LV_STRIDE, stride);
        }
    }

    /// The tree (axes, scale, worst case, sort order, the info with the depth limit picked from
    /// `limits`, the level tables with radii from `radii`, the bit tree with the node's mask
    /// byte at the node offset picked from `bases`), the position, normal and corners, the
    /// answer of the point test and the output buffers; the node offset.
    fn node_fixture(c: &mut Cpu, r: &mut Rng, limits: &[u32], bases: &[u32], radii: &[f32]) -> u32 {
        let units = [1.0f32, -1.0, 0.5, -0.5, 0.0, 0.25];
        fill(c, r, SELF, 0x80);
        for i in 0..8 {
            let axis = vec_of(r, &units);
            put_vec(c, SELF + 16 * i, axis);
        }
        let scale = fpick(r, &[1.0, 0.5, 2.0, 0.25, -1.0, 0.0]);
        put32(c, SELF + ST_SCALE, scale);
        let worst = fpick(r, &[1e9, 1e9, 1e9, 0.5, 0.0, -1.0, 2.0]);
        put32(c, SELF + ST_WORST_CASE, worst);
        put32(c, SELF + ST_TREE_INFO, INFO);
        for i in 0..8 {
            let k = if r.next_u32() % 4 != 0 {
                i
            } else {
                pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 32, 33])
            };
            put32(c, SELF + ST_SORT_ORDER + 4 * i, k);
        }
        fill(c, r, INFO, 0x20);
        let limit = pick(r, limits);
        for (info, levels) in [(INFO, LEVELS), (INFO2, LEVELS2)] {
            put32(c, info + TI_DEPTH, limit);
            put32(c, info + TI_LEVELS, levels);
            put32(c, info + TI_BIT_TREE, BITS);
        }
        level_table(c, r, LEVELS, radii);
        level_table(c, r, LEVELS2, radii);
        fill(c, r, BITS, 0x20);
        let base = pick(r, bases);
        let any = r.next_u32() & 0xff;
        let mask = pick(r, &[0, 1, 0x80, 0xff, 0x55, 0xaa, 0x0f, 0x24, any]);
        c.bus.write8(BITS + base, mask as u8);
        let vals = [1.0f32, -1.0, 0.5, -0.5, 0.0, 2.0, 3.0];
        for at in [POS, NORM, P1, P2, P3] {
            let q = vec_of(r, &vals);
            put_vec(c, at, q);
        }
        fill(c, r, OUT_A, 8);
        let hit = pick64(r, &[0, 0, 1, 1, 2, 0x1_0000_0000, 0xffff_ffff_0000_0000]);
        put64(c, SCRIPT, hit);
        base
    }

    /// The answer of the point test, nonzero (a hit) or zero.
    fn script_hit(c: &mut Cpu, v: u64) {
        put64(c, SCRIPT, v);
    }

    /// The nine arguments: the registers (`this`, `p1`, `p2`, `p3`, `normal`, `pos`, `depth`,
    /// `base`) and the two stack arguments.
    fn node_args(c: &mut Cpu, regs: &[u64], out_a: u64, out_b: u64) {
        args64(c, regs);
        stack_args(c, out_a, out_b);
    }

    // Branches (canonical registers): the depth 0 with the plane distance negative (nothing),
    // the distance at or past the radius plus the worst case (nothing), the node's mask byte
    // empty, the depth at the limit or at 3 (a leaf) or below (above the leaves); the point
    // test hitting (`!= 0`, also with the low word zero) or missing (a leaf: nothing; above the
    // leaves with a radius under 20: nothing); a leaf: the offset not under the worst case
    // (nothing) or under it (the contact normal, the plane point and the new worst case
    // stored); above the leaves: the children of every set bit of the mask in the sort order
    // (the node offsets `base + (k + 1) * stride`, the depth plus one, the centre of the child,
    // the stack arguments, `f12`) with the child's call answering 0. The calls, the registers
    // `t0`..`t3` whole, the stack arguments and the centre quads are logged by the fakes, the
    // outputs, the worst case and the scratch are compared in RAM.
    #[test]
    fn sphere_tree_collide_triangle_node_boundary() {
        run(
            ssx3_ee::s11::f_0032d470__generated,
            a_sphere_tree_collide_triangle_node,
            0x0032_d470,
            &|c, r| {
                let limits = [0, 1, 2, 3, 4, 5, u32::MAX];
                let radii = [0.5, 1.0, 2.0, 0.25, -1.0, 0.0, 30.0];
                let base = node_fixture(c, r, &limits, &[0, 1, 3, 0x10, 0x40], &radii);
                let depth = pick(r, &[0, 0, 1, 1, 2, 3, 4, u32::MAX, u32::MAX - 1]);
                let regs = sext(&[SELF, P1, P2, P3, NORM, POS, depth, base]);
                node_args(c, &regs, OUT_A as u64, OUT_B as u64);
            },
        );
    }

    /// Whole-register depths: the low word and the upper half of each disagree in sign or
    /// magnitude with the sign-extended low word the callers normally pass.
    const WIDE_DEPTHS: [u64; 16] = [
        // The low word 0 with a positive upper half: far above every limit (a leaf).
        0x0000_0001_0000_0000,
        // The low word 0 with a negative upper half: far below every limit.
        0xffff_ffff_0000_0000,
        // The low word negative (-1, -2, `i32::MIN`) with a zero upper half: positive, so a
        // leaf where a sign-extended word would run the children.
        0x0000_0000_ffff_ffff,
        0x0000_0000_ffff_fffe,
        0x0000_0000_8000_0000,
        // The canonical `i32::MIN`: the children run.
        0xffff_ffff_8000_0000,
        // Small positive low words (2, 3) with a negative upper half: the children run at the
        // levels of depths 2 and 3, and the children's depth is 3 and 4.
        0xffff_ffff_0000_0002,
        0xffff_ffff_0000_0003,
        // The low word `i32::MAX` with a negative upper half: the children run, the level
        // offset (`12 * low word`) wraps to that of depth -1, the children's depth is
        // `i32::MIN` sign-extended.
        0xffff_ffff_7fff_ffff,
        // Low words 2 and 3 with a positive upper half (a leaf) and with the top bit of the
        // upper half set: 0x7fff_ffff gives a leaf, 0x8000_0000 lets the children run.
        0x0000_0001_0000_0002,
        0x7fff_ffff_0000_0003,
        0x8000_0000_0000_0003,
        // The canonical values around the early exits.
        0x0000_0000_0000_0002,
        0xffff_ffff_ffff_ffff,
        0x0000_0000_0000_0004,
        0x0000_0000_0000_0000,
    ];

    // Branches (whole registers): every depth of `WIDE_DEPTHS` against the limits 0, 3, 5,
    // `i32::MAX`, `i32::MIN` and -1 (the depth-0 exit, the leaf test and the children's depth
    // decided by the whole register, where the low word alone would decide the other way: a
    // zero low word with a nonzero upper half, a negative low word with a zero upper half);
    // `this`, `p1`, `p2`, `normal`, `pos`, `p3` and the node offset with random upper halves
    // (the first four and the normal handed on whole, `p3` and the child's node offset as
    // canonical words, the others only through their low words); the stack arguments with random
    // upper halves.
    #[test]
    fn sphere_tree_collide_triangle_node_wide_registers_boundary() {
        run(
            ssx3_ee::s11::f_0032d470__generated,
            a_sphere_tree_collide_triangle_node,
            0x0032_d470,
            &|c, r| {
                let limits = [0, 3, 5, 0x7fff_ffff, 0x8000_0000, u32::MAX];
                let radii = [0.5, 1.0, 2.0, 30.0];
                let base = node_fixture(c, r, &limits, &[0, 1, 0x10], &radii);
                let depth = WIDE_DEPTHS[r.next_u32() as usize % WIDE_DEPTHS.len()];
                let mut regs = widen(r, &[SELF, P1, P2, P3, NORM, POS]);
                regs.push(depth);
                regs.push(noncanonical(r, base));
                let (out_a, out_b) = (noncanonical(r, OUT_A), noncanonical(r, OUT_B));
                node_args(c, &regs, out_a, out_b);
            },
        );
    }

    // Branches: the point test missing with a radius of 20 and more above the leaves (the
    // radii 25, 30, 100 times the scale 0.5 .. 2, and 19 under the limit): the corner test
    // (the point's distance to `p1` under the radius: go on), then the three edge tests
    // (`p1 p2`, `p1 p3`, `p2 p3`), each missing (the point behind the corner, the point's
    // distance to the edge's line over the radius, the edge too short to reach the sphere) or
    // not (go on to the children); the point on an edge, off it by a bit less or more than the
    // radius, before, on and past the corners, and an edge of length zero or lanes at random.
    #[test]
    fn sphere_tree_collide_triangle_node_edges_boundary() {
        run(
            ssx3_ee::s11::f_0032d470__generated,
            a_sphere_tree_collide_triangle_node,
            0x0032_d470,
            &|c, r| {
                let radii = [30.0, 100.0, 25.0, 20.0, 19.0];
                let base = node_fixture(c, r, &[3, 4, 5, 0x7fff_ffff], &[0, 0x10], &radii);
                let scale = pickf(r, &[1.0, 1.0, 0.5, 2.0]);
                put32(c, SELF + ST_SCALE, scale.to_bits());
                put32(c, SELF + ST_WORST_CASE, 0x4e6e_6b28);
                c.bus.write8(BITS + base, 0xff);
                script_hit(c, 0);
                let corner = |r: &mut Rng| -> [f32; 4] {
                    let mut v: [f32; 4] = std::array::from_fn(|_| pickf(r, &[0.0, 1.0, -2.0, 8.0]));
                    v[3] = 0.0;
                    v
                };
                let edge = |r: &mut Rng| -> [f32; 4] {
                    let mut v: [f32; 4] =
                        std::array::from_fn(|_| pickf(r, &[0.0, 10.0, -20.0, 30.0, 5.0]));
                    v[3] = 0.0;
                    v
                };
                let (p1, e1, e2) = (corner(r), edge(r), edge(r));
                let p2 = host_add(p1, e1, 1.0);
                let p3 = host_add(p1, e2, 1.0);
                let t = pickf(r, &[-0.5, 0.0, 0.3, 0.5, 1.0, 1.5, 2.5]);
                let h = pickf(
                    r,
                    &[0.0, 1.0, 10.0, 24.0, 26.0, 29.0, 31.0, 50.0, 99.0, 101.0],
                );
                let mut perp: [f32; 4] = std::array::from_fn(|_| pickf(r, &[0.0, 1.0, -1.0]));
                perp[3] = 0.0;
                let (from, along) = match r.next_u32() % 3 {
                    0 => (p1, e1),
                    1 => (p1, e2),
                    _ => (p2, host_add(p3, p2, -1.0)),
                };
                let pos: [f32; 4] = if r.next_u32() % 4 == 0 {
                    std::array::from_fn(|_| pickf(r, &[-60.0, 0.0, 12.0, 70.0]))
                } else {
                    host_add(host_add(from, along, t), perp, h)
                };
                for (at, q) in [(POS, pos), (P1, p1), (P2, p2), (P3, p3)] {
                    put_vec(c, at, lanes(q));
                }
                let normal = vec_of(r, &[1.0, -1.0, 0.5, 0.0]);
                put_vec(c, NORM, normal);
                let depth = pick(r, &[0, 1, 1, 2]);
                let regs = sext(&[SELF, P1, P2, P3, NORM, POS, depth, base]);
                node_args(c, &regs, OUT_A as u64, OUT_B as u64);
            },
        );
    }

    // Branches: a leaf (depth limit 0) with the point test hitting, the worst case 100, the
    // two outputs distinct, equal, or overlapping the tree's scale / worst case / info words,
    // the normal or the position (the contact normal is built before either output is stored,
    // the plane point is read before the first is stored; the outputs are stored first, the
    // worst case last; the second stack argument is read after the first output is stored).
    #[test]
    fn sphere_tree_collide_triangle_node_alias_boundary() {
        run(
            ssx3_ee::s11::f_0032d470__generated,
            a_sphere_tree_collide_triangle_node,
            0x0032_d470,
            &|c, r| {
                let radii = [0.5, 1.0, 2.0, 0.25, 0.0];
                let base = node_fixture(c, r, &[0], &[0, 4], &radii);
                put32(c, SELF + ST_WORST_CASE, 0x42c8_0000);
                script_hit(c, 1);
                let tuples = [
                    (OUT_A, OUT_B),
                    (OUT_A, OUT_B),
                    (OUT_A, OUT_A),
                    (SELF + ST_SCALE, OUT_B),
                    (OUT_A, SELF + ST_SCALE),
                    (NORM, POS),
                    (POS, NORM),
                    (POS, POS),
                ];
                let (out_a, out_b) = tuples[r.next_u32() as usize % tuples.len()];
                let depth = pick(r, &[1, 2, 3]);
                let regs = sext(&[SELF, P1, P2, P3, NORM, POS, depth, base]);
                node_args(c, &regs, out_a as u64, out_b as u64);
            },
        );
    }

    // Branches: above the leaves (limits 3, 4 and -1, depths 0 .. 2, a nonzero mask) with a
    // scheduled change of guest memory at the point test (call 0) or before the first or the
    // second child (calls 1, 2): the position, the corners, the normal, the worst case, the
    // tree's info pointer (to a second info with another level table), the info's level table
    // pointer, the sort order word of a later child, the mask word, an axis lane and the
    // tree's scale; or one of the two stack argument words at the entry `sp` (the out pointers)
    // rewritten to another valid destination (fresh buffers or the other output; never a pointer
    // into the stack words, whose float contents would become pointers). What the old body reads
    // again (the position and the axes per child, the info, the level table and the stride per
    // child, the child step once, the stack argument words: at the leaf after the point test, per
    // child when the recursion is set up) follows the change; what it keeps in a register (the
    // mask, the scale, the corners) does not. The fake recursion logs the two stack words it is
    // handed.
    #[test]
    fn sphere_tree_collide_triangle_node_callback_boundary() {
        run(
            ssx3_ee::s11::f_0032d470__generated,
            a_sphere_tree_collide_triangle_node,
            0x0032_d470,
            &|c, r| {
                let radii = [0.5, 1.0, 2.0, 30.0];
                let limits = [0, 3, 4, u32::MAX];
                let base = node_fixture(c, r, &limits, &[0, 4, 0x10, 0x40], &radii);
                fill(c, r, ALT_A, 8);
                let mask = pick(r, &[0xff, 0x55, 0xaa, 0x0f, 0x24, 0x81, 0x03, 0x80]);
                c.bus.write8(BITS + base, mask as u8);
                put32(c, SELF + ST_WORST_CASE, 0x4e6e_6b28);
                let hit = pick64(r, &[1, 1, 2, 0x1_0000_0000, 0]);
                script_hit(c, hit);
                let idx = pick(r, &[0, 0, 1, 2]);
                let lane = 4 * (r.next_u32() % 4);
                let word = fpick(r, &[1.0, -1.0, 0.5, 2.0, 0.0]);
                let entry_sp = crate::difftest::SP;
                let (at, v) = match r.next_u32() % 15 {
                    0 => (POS + lane, word),
                    1 => (P1 + lane, word),
                    2 => (P2 + lane, word),
                    3 => (P3 + lane, word),
                    4 => (NORM + lane, word),
                    5 => (SELF + ST_WORST_CASE, word),
                    6 => (SELF + ST_TREE_INFO, INFO2),
                    7 => (INFO + TI_LEVELS, LEVELS2),
                    8 => {
                        let j = r.next_u32() % 8;
                        let k = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 32, 33]);
                        (SELF + ST_SORT_ORDER + 4 * j, k)
                    }
                    9 => (BITS + base, r.next_u32()),
                    10 => (SELF + 16 * (r.next_u32() % 8) + lane, word),
                    11 => (SELF + ST_SCALE, word),
                    12 | 13 => (entry_sp + ARG_OUT_A, pick(r, &[ALT_A, ALT_B, OUT_B, ALT_A])),
                    _ => (entry_sp + ARG_OUT_B, pick(r, &[ALT_B, ALT_A, OUT_A, ALT_B])),
                };
                put32(c, MUT, idx);
                put32(c, MUT + 4, at);
                put32(c, MUT + 8, v);
                let depth = pick(r, &[1, 1, 2, 0]);
                let regs = sext(&[SELF, P1, P2, P3, NORM, POS, depth, base]);
                node_args(c, &regs, OUT_A as u64, OUT_B as u64);
            },
        );
    }

    // --- World_FreeSphereTreeCache. --------------------------------------------------------------

    /// The buffer tables and the id tables of both size classes (16 words each): buffer
    /// pointers null or not, ids from `keys`.
    fn cache_tables(c: &mut Cpu, r: &mut Rng, keys: &[u32]) {
        for at in [TAB_S, TAB_S2, TAB_B, TAB_B2] {
            for i in 0..16 {
                let p = pick(r, &[0, 0x0100_0010, 0x0100_0020, 0x0100_0030]);
                put32(c, at + 4 * i, p);
            }
        }
        for at in [IDS_S, IDS_S2, IDS_B, IDS_B2] {
            for i in 0..16 {
                let k = pick(r, keys);
                put32(c, at + 4 * i, k);
            }
        }
    }

    /// The cache globals: the table pointers (null too if `nullable`), the entry counts and the
    /// next buffer of both size classes.
    fn cache_globals(c: &mut Cpu, r: &mut Rng, nullable: bool) {
        let sets = [
            (
                SMALL_BUFFERS,
                SMALL_IDS,
                SMALL_NUM,
                SMALL_NEXT,
                [TAB_S, TAB_S2],
                [IDS_S, IDS_S2],
            ),
            (
                BIG_BUFFERS,
                BIG_IDS,
                BIG_NUM,
                BIG_NEXT,
                [TAB_B, TAB_B2],
                [IDS_B, IDS_B2],
            ),
        ];
        for (buffers, ids, num, next, tabs, idss) in sets {
            let none = if nullable { 0 } else { tabs[0] };
            let tab = pick(r, &[none, tabs[0], tabs[0], tabs[1]]);
            put32(c, buffers, tab);
            let none = if nullable { 0 } else { idss[0] };
            let id_table = pick(r, &[none, idss[0], idss[1]]);
            put32(c, ids, id_table);
            let count = pick(r, &COUNTS);
            put32(c, num, count);
            let n = pick(r, &[0, 1, 2, 3, 4, 7, 8, 15]);
            put32(c, next, n);
        }
    }

    // Branches: each size class's buffer table null (nothing freed, not cleared) or not; the
    // count (zero, negative: no entry; up to 8 entries) with null and non-null entries (only the
    // non-null ones freed), the table freed last and its pointer cleared; the id table null
    // (nothing) or freed and cleared; the small class before the big one. Half the seeds change a
    // count, a table pointer or an entry at one of the first six frees: the loop reads the
    // count, the table pointer and each entry again after every free (the old order), the final
    // table free and the clear use the table read after the last free.
    #[test]
    fn world_free_sphere_tree_cache_boundary() {
        run(
            ssx3_ee::s11::f_0032de20__generated,
            a_world_free_sphere_tree_cache,
            0x0032_de20,
            &|c, r| {
                cache_tables(c, r, &[1, 2, 3]);
                cache_globals(c, r, true);
                if r.next_u32() & 1 == 0 {
                    let idx = pick(r, &[0, 1, 2, 3, 4, 5]);
                    let small = r.next_u32() & 1 == 0;
                    let (at, v) = match r.next_u32() % 3 {
                        0 => (if small { SMALL_NUM } else { BIG_NUM }, pick(r, &COUNTS)),
                        1 => {
                            let at = if small { SMALL_BUFFERS } else { BIG_BUFFERS };
                            (at, pick(r, &[0, TAB_S2, TAB_B2]))
                        }
                        _ => {
                            let table = if small { TAB_S } else { TAB_B };
                            let entry = table + 4 * (r.next_u32() % 8);
                            (entry, pick(r, &[0, 0x0100_0040, 0x0100_0050]))
                        }
                    };
                    put32(c, MUT, idx);
                    put32(c, MUT + 4, at);
                    put32(c, MUT + 8, v);
                }
            },
        );
    }

    // --- SphereTreeCache_GetMasks. ---------------------------------------------------------------

    wrapped!(old_masks, ssx3_ee::s11::f_0032df28__generated);
    wrapped!(typed_masks, a_sphere_tree_cache_get_masks);

    /// The caches, the big class's depth limit and an info (`INFO3`) with a key from the ids
    /// the tables hold, a slot, and a depth.
    fn masks_fixture(c: &mut Cpu, r: &mut Rng) -> u32 {
        let keys = [1, 2, 3, 4, 0];
        cache_tables(c, r, &keys);
        cache_globals(c, r, false);
        let big_depth = pick(r, &[0, 1, 2, 3, 5, 0x7fff_ffff, 0x8000_0000]);
        put32(c, BIG_DEPTH, big_depth);
        fill(c, r, INFO3, 0x10);
        let key = pick(r, &keys);
        put32(c, INFO3 + TI_KEY, key);
        let slot = pick(r, &[0, 1, 2, 3, 5, 7, 8, 15]);
        put32(c, INFO3 + TI_SLOT, slot);
        let depth = pick(r, &[0, 1, 2, 5, 0x7fff_ffff, u32::MAX, 0x8000_0000]);
        put32(c, INFO3 + TI_DEPTH, depth);
        INFO3
    }

    // Branches: the info's depth below the big class's limit (the small cache) or not (the big
    // one; signed compare, including negative depths and the minimum limit); the hit at the
    // remembered slot (the buffer of that slot); the miss at the slot and a hit in the table
    // (the slot updated, the buffer of the entry; the first of equal keys); no entry with that
    // key (the compressed tree decoded into the next buffer, the key stored there, the slot and
    // the next index updated, `next + 1` modulo the count: count 0 or a minimum count too, the
    // buffer at the slot returned); counts of zero or negative (no search).
    #[test]
    fn sphere_tree_cache_get_masks_boundary() {
        run(old_masks, typed_masks, 0x0032_df28, &|c, r| {
            let info = masks_fixture(c, r);
            args64(c, &[sx(info)]);
        });
    }

    // Branches: the info is the small cache's count word, so its key is the count, its slot is
    // the next index and its depth word is the big table's id pointer (the depth compare runs
    // on a pointer against limits of 0, `i32::MAX` and `i32::MIN`); a miss stores the key
    // through the table, then the slot (the next index itself) and advances it through the same
    // word, and the buffer is read at the new next index.
    #[test]
    fn sphere_tree_cache_get_masks_small_alias_boundary() {
        run(old_masks, typed_masks, 0x0032_df28, &|c, r| {
            masks_fixture(c, r);
            let big_depth = pick(r, &[0, 0x7fff_ffff, 0x7fff_ffff, 0x8000_0000]);
            put32(c, BIG_DEPTH, big_depth);
            args64(c, &[sx(SMALL_NUM)]);
        });
    }

    // Branches: the info is the big cache's count word (key = count, slot = the next index, the
    // depth word and the compressed tree word are plain globals); the depth word below or above
    // the limit, so the big or the small cache is read for a key that is the big count.
    #[test]
    fn sphere_tree_cache_get_masks_big_alias_boundary() {
        run(old_masks, typed_masks, 0x0032_df28, &|c, r| {
            masks_fixture(c, r);
            let depth = pick(r, &[0, 2, 5, 0x7fff_ffff]);
            put32(c, BIG_NUM + TI_DEPTH, depth);
            let big_depth = pick(r, &[0, 2, 3]);
            put32(c, BIG_DEPTH, big_depth);
            args64(c, &[sx(BIG_NUM)]);
        });
    }

    // Branches: a key that no table holds (the decode runs) with a change of the next index,
    // the count, the id table pointer or the buffer table pointer at the decode (of the cache the
    // info's depth selects): the next index, the id table and the count are read again after the
    // decode, the buffer table is read before the next index is advanced and the slot is read
    // after it.
    #[test]
    fn sphere_tree_cache_get_masks_callback_boundary() {
        run(old_masks, typed_masks, 0x0032_df28, &|c, r| {
            let info = masks_fixture(c, r);
            put32(c, info + TI_KEY, 7);
            let depth = pick(r, &[0, 1, 2, 5, 0x7fff_ffff]);
            put32(c, info + TI_DEPTH, depth);
            let big_depth = pick(r, &[0, 1, 2, 3, 5, 0x7fff_ffff, 0x8000_0000]);
            put32(c, BIG_DEPTH, big_depth);
            let (next, num, ids, buffers, ids2, tab2) = if (depth as i32) < (big_depth as i32) {
                (
                    SMALL_NEXT,
                    SMALL_NUM,
                    SMALL_IDS,
                    SMALL_BUFFERS,
                    IDS_S2,
                    TAB_S2,
                )
            } else {
                (BIG_NEXT, BIG_NUM, BIG_IDS, BIG_BUFFERS, IDS_B2, TAB_B2)
            };
            let (at, v) = match r.next_u32() % 4 {
                0 => (next, pick(r, &[0, 1, 2, 3, 5, 15, u32::MAX])),
                1 => (num, pick(r, &COUNTS)),
                2 => (ids, ids2),
                _ => (buffers, tab2),
            };
            put32(c, MUT, 0);
            put32(c, MUT + 4, at);
            put32(c, MUT + 8, v);
            args64(c, &[sx(info)]);
        });
    }

    // --- CollSegment_CollideTriangle2Sided. ------------------------------------------------------

    wrapped!(old_segment, ssx3_ee::s11::f_0032e5e8__generated);
    wrapped!(typed_segment, a_coll_segment_collide_triangle_2sided);

    // Branches: the direction against the vector (four-lane dot product): not negative (the
    // vector handed on as it is, in `t0`), negative (a negated copy in the scratch quad, `t0`
    // pointing at it), a product of exact zeros (`+0` and `-0`: not negative), the vector
    // aliasing the line's own direction; the vtable's delta (halfword, sign-extended: 0, small
    // and negative, `0x7ffc`, `0x8000`) added to `this`; every argument register handed on whole
    // (canonical or with random upper halves; `t1`..`t3` too), the callee's whole `v0` returned
    // (nonzero in the upper half only too). The fake callee logs `a0`..`a3`, `t0`..`t3` whole,
    // `f12`, `f13` and the vector `t0` points at. A third of the cases put the line's real
    // `IsTriInt` (`CollSegment_CollideTriangle`, the only function in the vtable slot) there
    // instead, with valid destinations for its hit point, normal and parameter (`t1`..`t3`): it
    // runs its own frame, reads the line's direction at `this + delta + 0x70` and the vector, and
    // reaches the fake leaf with the vector in `t0` and the hit point in `a3`, so the leaf log
    // also compares what the real callee is handed and writes, and the RAM compare covers its
    // outputs (it reads no stack argument).
    #[test]
    fn coll_segment_collide_triangle_2sided_boundary() {
        run(old_segment, typed_segment, 0x0032_e5e8, &|c, r| {
            let real = r.next_u32() % 3 == 0;
            put32(c, MODE, if real { 3 } else { 1 });
            fill(c, r, SELF, 0x80);
            let vals = [1.0f32, -1.0, 0.5, 2.0, 0.0, -0.0, 3.0];
            let mut dir = vec_of(r, &vals);
            let mut v = vec_of(r, &vals);
            if r.next_u32() % 6 == 0 {
                let (x, y) = (pickf(r, &vals).to_bits(), pickf(r, &vals).to_bits());
                dir = [x, 0, 0, 0];
                v = [0, y, 0, 0];
            }
            put_vec(c, SELF + WL_DIR, dir);
            let v_at = if r.next_u32() % 8 == 0 {
                SELF + WL_DIR
            } else {
                put_vec(c, V, v);
                V
            };
            put32(c, SELF + WL_VTABLE, VTABLE);
            fill(c, r, VTABLE, 0x20);
            let delta = if real {
                pick(r, &[0, 0x10, 0xffff_fff0])
            } else {
                pick(
                    r,
                    &[0, 4, 0xffff_fffc, 0x10, 0xffff_fff0, 0x20, 0x7ffc, 0x8000],
                )
            };
            let word = (r.next_u32() << 16) | (delta & 0xffff);
            put32(c, VTABLE + VT_DELTA, word);
            let callee = if real {
                SEGMENT_TRIANGLE
            } else {
                TRIANGLE_INTERSECT
            };
            put32(c, VTABLE + VT_FN, callee);
            let result = pick64(
                r,
                &[
                    0,
                    1,
                    0x1_0000_0000,
                    0xffff_ffff_0000_0000,
                    u64::MAX,
                    0x8000_0000,
                ],
            );
            put64(c, SCRIPT + 16, result);
            let lows = if real {
                fill(c, r, P1, 12);
                fill(c, r, LINE_HIT, 12);
                [SELF, P1, P2, P3, v_at, LINE_HIT, LINE_NORMAL, LINE_PARAM]
            } else {
                [
                    SELF,
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    v_at,
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                ]
            };
            let regs = regs_of(r, &lows);
            args64(c, &regs);
        });
    }

    // --- CollSphere_CollideTriangle. -------------------------------------------------------------

    wrapped!(old_sphere_triangle, ssx3_ee::s11::f_0032fe78__generated);
    wrapped!(typed_sphere_triangle, a_coll_sphere_collide_triangle);

    // Branches: the plane distance callee answering 0 (in the low word, upper half too: 64-bit
    // compare; nothing else runs, the outputs stay) or nonzero; the distance positive, negative,
    // zero or minus zero or an edge float; the triangle test hitting (the edge test is skipped)
    // or missing (also with a nonzero upper half), then the edge test hitting or missing
    // (nothing stored); on a hit the plane normal and the radius minus the distance stored, 1
    // returned. The registers are canonical or have random upper halves (handed on to the
    // callees whole); the plane, the output position and direction and the output distance
    // overlap each other, the sphere's centre or its radius: the contact point is stored before
    // the triangle test, the plane is read again for the stored normal, the radius after it
    // is stored. The calls (with the tolerance literal in `f12`) and the contact point are
    // compared through the call log and the RAM.
    #[test]
    fn coll_sphere_collide_triangle_boundary() {
        run(
            old_sphere_triangle,
            typed_sphere_triangle,
            0x0032_fe78,
            &|c, r| {
                put32(c, MODE, 2);
                let vals = [1.0f32, -1.0, 0.5, 0.0, 2.0, -0.25, 3.0];
                fill(c, r, SELF, 0x80);
                let center = vec_of(r, &vals);
                put_vec(c, SELF + WS_CENTER, center);
                let radius = fpick(r, &[0.5, 1.0, 2.0, 0.1, 0.0, 4.0]);
                put32(c, SELF + WS_RADIUS, radius);
                let plane = vec_of(r, &vals);
                put_vec(c, PLANE, plane);
                fill(c, r, OUT_POS, 0x10);
                for at in [P1, P2, P3] {
                    fill(c, r, at, 4);
                }
                let pd = pick64(
                    r,
                    &[
                        0,
                        1,
                        1,
                        1,
                        2,
                        0x1_0000_0000,
                        0xffff_ffff_0000_0000,
                        u64::MAX,
                    ],
                );
                let dist = fpick(
                    r,
                    &[1.0, -1.0, 0.5, -0.25, 0.0, -0.0, 2.0, -2.0, 1e-30, -1e-30],
                );
                let tri = pick64(r, &[0, 1, 1, 2, 0x1_0000_0000, 0xffff_ffff_0000_0000]);
                let edges = pick64(r, &[0, 1, 1, 2, 0x1_0000_0000, 0xffff_ffff_0000_0000]);
                put64(c, SCRIPT, pd);
                put32(c, SCRIPT + 8, dist);
                put64(c, SCRIPT + 16, tri);
                put64(c, SCRIPT + 24, edges);
                let default = (PLANE, OUT_POS, OUT_DIR, OUT_DIST);
                let tuples = [
                    default,
                    default,
                    default,
                    (PLANE, PLANE, OUT_DIR, OUT_DIST),
                    (PLANE, SELF + WS_RADIUS, OUT_DIR, OUT_DIST),
                    (PLANE, SELF + WS_CENTER, OUT_DIR, OUT_DIST),
                    (PLANE, OUT_POS, SELF + WS_RADIUS, OUT_DIST),
                    (PLANE, OUT_POS, OUT_POS, OUT_DIST),
                    (PLANE, OUT_POS, OUT_DIR, OUT_POS + 4),
                    (PLANE, SELF + WS_CENTER, PLANE, OUT_DIST),
                    (SELF + WS_CENTER, OUT_POS, OUT_DIR, OUT_DIST),
                    (SELF + WS_RADIUS, OUT_POS, OUT_DIR, OUT_DIST),
                ];
                let (plane, out_pos, out_dir, out_dist) =
                    tuples[r.next_u32() as usize % tuples.len()];
                let lows = [SELF, P1, P2, P3, plane, out_pos, out_dir, out_dist];
                let regs = regs_of(r, &lows);
                args64(c, &regs);
            },
        );
    }
}
