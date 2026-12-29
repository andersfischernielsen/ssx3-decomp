//! `src/intersect/riderspheretree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-7`): the sphere tree's copy
//! constructor, assignment and translation (`RiderSphereTree_ctor_copy`, `_Assign`,
//! `_Translate`), the leaf mesh test (`Collide_MeshLeafTriangles`), the run-length coder
//! (`RLE_Encode`, `RLE_Decode`), the hull's AABB overlap, transform and triangle/box collisions
//! (`CollHull_OverlapsAABB`, `_Transform`, `_CollideTriangle`, `_CollideAABB`) and the sphere
//! tree cache set-up (`World_InitSphereTreeCache`).
//!
//! The trees, hulls, meshes, collider objects and hit records stay in guest RAM where the
//! register-level code still reads them, through the named offsets below. The callees that are
//! still register-level (`RiderSphereTree_Assign` and `_Scale`, the tree's triangle and box
//! collisions, the collider's `IsTriInt`, `Is2SidedTriInt` and `IsInBoxTransformed` through its
//! vtable, `EA_MemCopy`,
//! `EA_MemSet`, the allocator) are called by address with the registers the old bodies set for
//! them: the whole 64-bit registers they got (`call64`), `t0`..`t3` and `f12` where the callee
//! takes them.
//!
//! The VU0 macro code (the four-lane dot product with its `sqrt` and `div` through `Q`, the
//! quad add and subtract, the scale by `Q`) goes through `VuF32` lane by lane in the old
//! instruction order; the FPU compares and the `.lit4` limits go through `FpuF32`. Loads and
//! stores happen in the old order, with every field re-read where the old body re-reads it, so
//! an output buffer that overlaps an input gives the same result.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies, including the callee-saved `f20` of `CollHull_Transform`), the dead scratch
//! copies the old bodies bounce through their stack (the vector bounces of
//! `CollHull_CollideTriangle`, the bounds of `CollHull_OverlapsAABB`, the locals of
//! `Collide_MeshLeafTriangles`), the VU0 registers, accumulator and `Q`, the FPU leftovers and
//! condition bit, `v0` of the void functions (including the `1` of `CollHull_Transform`), the
//! stale argument registers the old bodies leave for callees that do not read them, and the
//! loop back edges' event checks. The tree triangle test is assumed to write its penetration
//! depth (`t3`) as one float.
//!
//! Whole registers: `ctor_copy`, `Assign`, `Transform`'s matrix, `CollideTriangle`,
//! `CollideAABB`, `RLE_Encode`, `RLE_Decode` and `InitSphereTreeCache` take the arguments the
//! old bodies keep or compare as 64-bit registers (the object pointers handed on, the result
//! tested for zero, the counts compared signed, the source tested for null) as such, with the
//! low-word arithmetic where the old `addiu`/`addu`/`sll` have it. The other arguments are the
//! low words the callers always pass sign-extended.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::ps2f::{floats, lanes};
use ssx3_game_base::race::{read_sphere_tree, with_sphere_tree};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `RiderSphereTree_Assign(this, src)`.
const ASSIGN: u32 = 0x0032_9a28;
/// `RiderSphereTree_Scale(tree, matrix; f12 = scale)`.
const SCALE: u32 = 0x0032_9b90;
/// `RiderSphereTree_CollideTriangle(tree, a1, a2, a3, t0, t1 = out vector, t2, t3)`.
const TREE_COLLIDE_TRIANGLE: u32 = 0x0032_a1c0;
/// `RiderSphereTree_CollideBox(tree, min, max, hit + 0x10, t0 = hit)`.
const TREE_COLLIDE_BOX: u32 = 0x0032_b2b8;
/// `operator new(size, name, 0, 0)`.
const OPERATOR_NEW: u32 = 0x0031_7e30;
/// `EA_MemCopy(dst, src, bytes)`.
const MEM_COPY: u32 = 0x003e_6574;
/// `EA_MemSet(dst, value, count)`.
const MEM_SET: u32 = 0x003e_6448;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

/// The game's `gp`: the `.lit4` constants are read at `gp - off`, the cache globals at `gp + off`.
const GP_BASE: u32 = 0x004a_30f0;
/// The leaf test's culling limits (small mesh, boxed mesh).
const LIT_LIMIT_SMALL: u32 = 0x2d88;
const LIT_LIMIT_BOXED: u32 = 0x2d84;
/// `-1` in a word, the "none" of the hit record's index fields.
const NONE: u32 = 0xffff_ffff;
/// The name tag the allocations of the cache carry (`0x490000 - 0x1ac0`).
const NAME_TAG: u32 = 0x0049_0000 - 0x1ac0;
/// A quad of zeros in the data section, copied into the hit record.
const ZERO_VEC: u32 = 0x004f_f120;

// --- Guest layouts (`devvydont-ssx3/include/intersect/`). --------------------------------------

/// `RiderSphereTree` (typed: `ssx3_game_base::race::RiderSphereTree`; its `bone_poses` is the
/// type word, `bound_bone` the user data, `sph_mask` the parent word): the children are 0x20
/// bytes each, a centre quad first. Children past the declared 20 stay raw.
const TR_CHILDREN: u32 = 0x30;
const SPHERE_SLOTS: u32 = 20;
/// The child size is `1 << CHILD_SHIFT`.
const CHILD_SHIFT: u32 = 5;
/// `cCollHull`: the "transformed" flag, the tree pointer and the inline tree the transform
/// copies it to.
const HULL_TRANSFORMED: u32 = 0x4;
const HULL_TREE: u32 = 0x60;
const HULL_INLINE_TREE: u32 = 0x70;
/// `tHit` (0x80 bytes): the contact point, the normal, two zero quads, the depth, the kind and
/// the index and flag words.
const HIT_POS: u32 = 0x0;
const HIT_NORMAL: u32 = 0x10;
const HIT_ZERO_A: u32 = 0x20;
const HIT_ZERO_B: u32 = 0x30;
const HIT_T: u32 = 0x40;
const HIT_KIND: u32 = 0x44;
const HIT_F4C: u32 = 0x4c;
const HIT_F50: u32 = 0x50;
const HIT_F54: u32 = 0x54;
const HIT_F58: u32 = 0x58;
const HIT_F5C: u32 = 0x5c;
const HIT_TRI: u32 = 0x60;
const HIT_F64: u32 = 0x64;
const HIT_F68: u32 = 0x68;
const HIT_F6C: u32 = 0x6c;
const HIT_F70: u32 = 0x70;
/// The size of a hit record.
const HIT_SHIFT: u32 = 7;
/// The collider object: the "use the normal" flag, the direction quad and the vtable pointer;
/// the vtable's `{ short delta; fn }` entries of `IsTriInt`, `Is2SidedTriInt` and
/// `IsInBoxTransformed` (slots 4, 5 and 9 of `cWorldIntersectType`).
const CO_USE_NORMAL: u32 = 0x8;
const CO_DIR: u32 = 0x10;
const CO_VTABLE: u32 = 0x50;
const VT_TRI: u32 = 0x20;
const VT_TRI_2SIDED: u32 = 0x28;
const VT_BOX: u32 = 0x48;
/// The leaf mesh: the triangle count (a halfword), the index bytes, the boxes (0x18 bytes, the
/// maximum corner at +0xc), the vertices and the normals (16 bytes each).
const LM_NUM_TRIS: u32 = 0x0;
const LM_INDICES: u32 = 0x4;
const LM_BOXES: u32 = 0x8;
const LM_VERTS: u32 = 0xc;
const LM_NORMALS: u32 = 0x10;
const LM_BOX_SIZE: u32 = 0x18;
const LM_BOX_MAX: u32 = 0xc;
/// The sphere tree cache's globals (`gp + off`): the small and big buffers (each a table of
/// buffers and a table of ids), their counts and next-free indices, and the big depth.
const SC_BUFFERS: u32 = 0xed8;
const SC_IDS: u32 = 0xedc;
const SC_NUM: u32 = 0xee0;
const SC_PTR: u32 = 0xee4;
const BIG_BUFFERS: u32 = 0xee8;
const BIG_IDS: u32 = 0xeec;
const BIG_NUM: u32 = 0xef0;
const BIG_PTR: u32 = 0xef4;
const BIG_DEPTH: u32 = 0xef8;
/// Meshes with fewer triangles than this are tested one by one, the others box by box.
const SMALL_MESH: u32 = 11;
/// The triangles a box covers.
const TRIS_PER_BOX: u32 = 10;

// --- Helpers. ----------------------------------------------------------------------------------

/// Child `i`'s centre quad of the tree at `tree`.
fn child_center(c: &mut Cpu, tree: u32, i: u32) -> V4 {
    if i < SPHERE_SLOTS {
        lanes(read_sphere_tree(c, tree, |t| t.sph_list[i as usize].cen))
    } else {
        rdq(c, tree.wrapping_add(TR_CHILDREN + (i << CHILD_SHIFT)))
    }
}

fn set_child_center(c: &mut Cpu, tree: u32, i: u32, v: V4) {
    if i < SPHERE_SLOTS {
        with_sphere_tree(c, tree, |t| t.sph_list[i as usize].cen = floats(v));
    } else {
        wrq(c, tree.wrapping_add(TR_CHILDREN + (i << CHILD_SHIFT)), v);
    }
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

/// `vmulq`: every lane times a scalar.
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

/// The unit vector and the length of a quad (the contact normal the tree tests leave unscaled):
/// `sqrt` of the dot product, then the reciprocal by `div`.
fn normalise(v: V4) -> (VuF32, VuF32) {
    let len = VuF32::sqrt(vdot(v, v));
    (len, VuF32::div(VuF32::ONE, len))
}

/// Call the guest function at `f` with whole 64-bit registers `a0`..`a3`, `t0`..`t3` (the
/// ones past the given list keep their values, except `a0`..`a3`, which are zeroed so nothing
/// stale reaches the callee); its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: &[u64]) -> R<u64> {
    for (i, reg) in ARG_REGS.into_iter().enumerate() {
        if let Some(v) = args.get(i) {
            c.g[reg][0] = *v;
        } else if i < 4 {
            c.g[reg][0] = 0;
        }
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The size of a bit tree of depth `last`: `1 + 8 + 64 + ...`, one term per level. The old loop
/// runs `last + 1` times (2^32 of them for -1) and its shifted term is zero from the twelfth on.
fn level_sum(last: u32) -> u32 {
    let runs = last.wrapping_add(1);
    let terms = if runs == 0 { 11 } else { runs.min(11) };
    let (mut sum, mut k) = (0u32, 1u32);
    for _ in 0..terms {
        sum = sum.wrapping_add(k);
        k <<= 3;
    }
    sum
}

// --- The functions. ----------------------------------------------------------------------------

/// `RiderSphereTree_ctor_copy(this, src)` (0x329938): `Assign`, then `this`.
pub fn rider_sphere_tree_ctor_copy(c: &mut Cpu, this: u64, src: u64) -> R<u64> {
    call64(c, ASSIGN, &[this, src])?;
    Ok(this)
}

/// `RiderSphereTree_Assign(this, src)` (0x329a28): the type, radius, centre, user data, child
/// count and parent are copied one by one (load, then store, in this order), then the children
/// by `EA_MemCopy`. Returns `this`.
pub fn rider_sphere_tree_assign(c: &mut Cpu, this: u64, src: u64) -> R<u64> {
    let (to, from) = (this as u32, src as u32);
    let ty = read_sphere_tree(c, from, |t| t.bone_poses);
    with_sphere_tree(c, to, |t| t.bone_poses = ty);
    let radius = read_sphere_tree(c, from, |t| t.bound_rad);
    with_sphere_tree(c, to, |t| t.bound_rad = radius);
    let center = read_sphere_tree(c, from, |t| t.bound_cen);
    with_sphere_tree(c, to, |t| t.bound_cen = center);
    let user = read_sphere_tree(c, from, |t| t.bound_bone);
    with_sphere_tree(c, to, |t| t.bound_bone = user);
    let count = read_sphere_tree(c, from, |t| t.list_len);
    with_sphere_tree(c, to, |t| t.list_len = count);
    let parent = read_sphere_tree(c, from, |t| t.sph_mask);
    with_sphere_tree(c, to, |t| t.sph_mask = parent);
    // The children are a bulk copy by a raw callee.
    let bytes = (count as u32) << CHILD_SHIFT;
    let (dst_kids, src_kids) = (to.wrapping_add(TR_CHILDREN), from.wrapping_add(TR_CHILDREN));
    c.peek_span(src_kids, bytes, |c| {
        c.lend_span(dst_kids, bytes, |c| {
            call64(c, MEM_COPY, &[sx(dst_kids), sx(src_kids), sx(bytes)])
        })
    })?;
    Ok(this)
}

/// `RiderSphereTree_Translate(tree, vec)` (0x329b40): the centre and every child's centre plus
/// the quad at `vec` (re-read each time; the child count is re-read for the loop test).
pub fn rider_sphere_tree_translate(c: &mut Cpu, tree: u32, vec: u32) {
    let center = lanes(read_sphere_tree(c, tree, |t| t.bound_cen));
    let delta = c.peek_at(&[vec], |c| rdq(c, vec));
    with_sphere_tree(c, tree, |t| t.bound_cen = floats(vadd(center, delta)));
    if read_sphere_tree(c, tree, |t| t.list_len) <= 0 {
        return;
    }
    let mut i = 0i32;
    loop {
        let at = child_center(c, tree, i as u32);
        let delta = c.peek_at(&[vec], |c| rdq(c, vec));
        set_child_center(c, tree, i as u32, vadd(at, delta));
        i = i.wrapping_add(1);
        if i >= read_sphere_tree(c, tree, |t| t.list_len) {
            break;
        }
    }
}

/// `CollHull_OverlapsAABB(this, min*, max*)` (0x32f760): the hull's sphere tree's centre
/// plus and minus its radius (the tree pointer is read twice), against the box, axis by axis
/// (low bound against the box's maximum first, then the box's minimum against the high bound),
/// stopping at the first axis that fails.
pub fn coll_hull_overlaps_aabb(c: &mut Cpu, this: u32, min: u32, max: u32) -> bool {
    let tree = rd32(c, this.wrapping_add(HULL_TREE));
    let radius = vu(FpuF32(read_sphere_tree(c, tree, |t| t.bound_rad.to_bits())));
    let reach = [radius, radius, radius, VuF32::ZERO];
    let lo = vsub(lanes(read_sphere_tree(c, tree, |t| t.bound_cen)), reach);
    let tree = rd32(c, this.wrapping_add(HULL_TREE));
    let hi = vadd(lanes(read_sphere_tree(c, tree, |t| t.bound_cen)), reach);
    for axis in 0..3u32 {
        let at = 4 * axis;
        let max_at = rdf(c, max.wrapping_add(at));
        if !fp(lo[axis as usize]).le(max_at) {
            return false;
        }
        let min_at = rdf(c, min.wrapping_add(at));
        if !min_at.le(fp(hi[axis as usize])) {
            return false;
        }
    }
    true
}

/// `CollHull_Transform(this, matrix; f12 = scale)` (0x32f840): the hull's tree is copied into
/// the inline one, which becomes the hull's tree and is scaled by the matrix; the hull is
/// marked transformed.
pub fn coll_hull_transform(c: &mut Cpu, this: u32, matrix: u64, scale: FpuF32) -> R<()> {
    let inline_tree = this.wrapping_add(HULL_INLINE_TREE);
    let tree = rd32(c, this.wrapping_add(HULL_TREE));
    call64(c, ASSIGN, &[sx(inline_tree), sx(tree)])?;
    wr32(c, this.wrapping_add(HULL_TREE), inline_tree);
    c.f[12] = scale.0;
    call64(c, SCALE, &[sx(inline_tree), matrix])?;
    wr32(c, this.wrapping_add(HULL_TRANSFORMED), 1);
    Ok(())
}

/// `CollHull_CollideTriangle(this, a1, a2, a3, t0, t1, out dir*, out len*)` (0x32f8f0): the
/// tree's triangle test with a vector buffer of its own; on a hit the vector is normalised
/// (the length is stored first, the vector re-read for the scale) into `out_dir`, and the
/// callee's answer is returned as it came.
#[allow(clippy::too_many_arguments)]
pub fn coll_hull_collide_triangle(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    out_dir: u32,
    out_len: u64,
) -> R<u64> {
    lend(c, 0x10, |c, buf| {
        let tree = rd32(c, this.wrapping_add(HULL_TREE));
        let hit = call64(
            c,
            TREE_COLLIDE_TRIANGLE,
            &[sx(tree), a1, a2, a3, t0, sx(buf), t1, out_len],
        )?;
        if hit == 0 {
            return Ok(0);
        }
        let v = rdq(c, buf);
        let (len, recip) = normalise(v);
        wr32(c, out_len as u32, len.0);
        let v = rdq(c, buf);
        wrq(c, out_dir, vscale(v, recip));
        Ok(hit)
    })
}

/// `CollHull_CollideAABB(this, min, max, hit)` (0x32fac0): the tree's box test, writing the
/// contact normal to `hit + 0x10`; on a hit its length goes to `hit + 0x40` and it is
/// normalised in place.
pub fn coll_hull_collide_aabb(c: &mut Cpu, this: u32, min: u64, max: u64, hit: u64) -> R<bool> {
    let tree = rd32(c, this.wrapping_add(HULL_TREE));
    let at = hit as u32;
    let normal = at.wrapping_add(HIT_NORMAL);
    if call64(c, TREE_COLLIDE_BOX, &[sx(tree), min, max, sx(normal), hit])? == 0 {
        return Ok(false);
    }
    let v = rdq(c, normal);
    let (len, recip) = normalise(v);
    wr32(c, at.wrapping_add(HIT_T), len.0);
    let v = rdq(c, normal);
    wrq(c, normal, vscale(v, recip));
    Ok(true)
}

/// `World_InitSphereTreeCache(n_small, small_depth, n_big, big_depth)` (0x32dc10): the sizes of
/// the two kinds of bit trees from their depths (the small depth as the whole register, the
/// big one as it is stored), the tables of buffers and ids allocated, then each buffer
/// allocated and its id set to -1; the counts and the next-free indices are stored last.
pub fn world_init_sphere_tree_cache(
    c: &mut Cpu,
    n_small: u64,
    small_depth: u64,
    n_big: u64,
    big_depth: u64,
) -> R<()> {
    let gp = |off: u32| GP_BASE.wrapping_add(off);
    wr32(c, gp(BIG_DEPTH), big_depth as u32);
    let small_size = if (small_depth as i64) < 0 {
        0
    } else {
        level_sum(small_depth as u32)
    };
    let big_size = if (big_depth as u32 as i32) < 0 {
        0
    } else {
        level_sum(big_depth as u32)
    };
    for slot in [SC_BUFFERS, SC_IDS, BIG_BUFFERS, BIG_IDS] {
        wr32(c, gp(slot), 0);
    }
    if n_small != 0 {
        alloc_tables(c, n_small, gp(SC_BUFFERS), gp(SC_IDS))?;
    }
    if n_big != 0 {
        alloc_tables(c, n_big, gp(BIG_BUFFERS), gp(BIG_IDS))?;
    }
    alloc_buffers(c, n_small, small_size, gp(SC_BUFFERS), gp(SC_IDS))?;
    alloc_buffers(c, n_big, big_size, gp(BIG_BUFFERS), gp(BIG_IDS))?;
    wr32(c, gp(SC_NUM), n_small as u32);
    wr32(c, gp(BIG_NUM), n_big as u32);
    wr32(c, gp(SC_PTR), 0);
    wr32(c, gp(BIG_PTR), 0);
    Ok(())
}

/// The table of buffer pointers and the table of ids of one kind: one word per buffer each.
fn alloc_tables(c: &mut Cpu, n: u64, buffers: u32, ids: u32) -> R<()> {
    let bytes = sx((n as u32) << 2);
    for slot in [buffers, ids] {
        let table = call64(c, OPERATOR_NEW, &[bytes, sx(NAME_TAG), 0, 0])?;
        wr32(c, slot, table as u32);
    }
    Ok(())
}

/// The `n` buffers of `size` bytes (the signed count of the whole register): each stored into
/// the buffer table, its id (the table re-read after the store) set to -1.
fn alloc_buffers(c: &mut Cpu, n: u64, size: u32, buffers: u32, ids: u32) -> R<()> {
    if (n as i64) <= 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let table = rd32(c, buffers);
        let off = i << 2;
        i = i.wrapping_add(1);
        let buffer = call64(c, OPERATOR_NEW, &[sx(size), sx(NAME_TAG), 0, 0])?;
        wr32(c, off.wrapping_add(table), buffer as u32);
        let id_table = rd32(c, ids);
        wr32(c, off.wrapping_add(id_table), NONE);
        if (sx(i) as i64) >= (n as i64) {
            return Ok(());
        }
    }
}

/// `RLE_Encode(dst, src, len, max_run)` (0x32b468): packs `src` into `dst`; a control byte
/// `-n` is followed by `n` literal bytes, a control byte `n >= 1` by one byte repeated `n + 1`
/// times; 0 ends the stream. Runs shorter than `max_run` (2 at least) are literals. The scan
/// of a literal stretch stops at 127 literals or at a run; the output size is returned.
/// `EA_MemSet` writes the control bytes.
pub fn rle_encode(c: &mut Cpu, dst: u64, src: u64, len: u32, max_run: u64) -> R<u32> {
    let end = sx((src as u32).wrapping_add(len));
    let min_run = if 1 < (max_run as i64) {
        max_run as i64
    } else {
        2
    };
    let (mut input, mut out) = (src, dst);
    while input < end {
        let mut cursor = input;
        let mut literals = 0i64;
        let mut run_byte = c.lbu(cursor as u32);
        let run = loop {
            let mut run = 1i64;
            let next = c.lbu((cursor as u32).wrapping_add(1));
            let mut at = sx((cursor as u32).wrapping_add(1));
            if run_byte == next && at < end {
                at = sx((at as u32).wrapping_add(1));
                loop {
                    let b = c.lbu(at as u32);
                    run += 1;
                    if run_byte != b || at >= end || run >= 127 {
                        break;
                    }
                    at = sx((at as u32).wrapping_add(1));
                }
            }
            // A run that reaches the end gives its last byte back to the next stretch.
            if at == end && run >= 2 {
                run -= 1;
                at = sx((end as u32).wrapping_sub(1));
            }
            if run < min_run {
                literals += run;
                cursor = at;
                run = 0;
            }
            if run != 0 || literals >= 127 || cursor >= end {
                break run;
            }
            run_byte = c.lbu(cursor as u32);
        };
        let count = literals.min(127);
        if count != 0 {
            let control = out;
            out = sx((out as u32).wrapping_add(1));
            call64(
                c,
                MEM_SET,
                &[control, sx(0u32.wrapping_sub(count as u32)), 1],
            )?;
            for _ in 0..count {
                let b = c.lbu(input as u32);
                input = sx((input as u32).wrapping_add(1));
                c.sb(out as u32, b);
                out = sx((out as u32).wrapping_add(1));
            }
        }
        if run != 0 {
            let repeat = run - 1;
            call64(c, MEM_SET, &[out, repeat as u64, 1])?;
            out = sx((out as u32).wrapping_add(1));
            let b = c.lbu(input as u32);
            input = sx((input as u32).wrapping_add(1));
            c.sb(out as u32, b);
            input = sx((input as u32).wrapping_add(repeat as u32));
            out = sx((out as u32).wrapping_add(1));
        }
    }
    let control = out;
    out = sx((out as u32).wrapping_add(1));
    call64(c, MEM_SET, &[control, 0, 1])?;
    Ok((out as u32).wrapping_sub(dst as u32))
}

/// `RLE_Decode(dst, src)` (0x32b620): the inverse; a null source gives 0, else the number of
/// bytes written. A repeated byte is re-read for every copy.
pub fn rle_decode(c: &mut Cpu, dst: u32, src: u64) -> u32 {
    if src == 0 {
        return 0;
    }
    let mut at = src as u32;
    let mut out = dst;
    let mut control = c.lb(at) as i64;
    loop {
        at = at.wrapping_add(1);
        if control < 0 {
            for _ in 0..(control as u32).wrapping_neg() {
                let v = c.lbu(at);
                at = at.wrapping_add(1);
                c.sb(out, v);
                out = out.wrapping_add(1);
            }
        } else {
            if control == 0 {
                break;
            }
            for _ in 0..(control as u32).wrapping_add(1) {
                let v = c.lbu(at);
                c.sb(out, v);
                out = out.wrapping_add(1);
            }
            at = at.wrapping_add(1);
        }
        control = c.lb(at) as i64;
    }
    out.wrapping_sub(dst)
}

/// Whether the triangle's normal faces away from the collider's direction: with the collider's
/// "use the normal" flag set, the dot product of the two against the literal at `limit`. The
/// triangle's normal address is returned too (the leaf test takes it).
fn faces_away(c: &mut Cpu, this: u32, mesh: u32, tri: u32, limit: u32) -> (bool, u32) {
    let normals = rd32(c, mesh.wrapping_add(LM_NORMALS));
    let normal_at = normals.wrapping_add(tri << 4);
    if rd32(c, this.wrapping_add(CO_USE_NORMAL)) == 0 {
        return (false, normal_at);
    }
    let limit = lit(c, limit);
    let normal = rdq(c, normal_at);
    let dir = rdq(c, this.wrapping_add(CO_DIR));
    (limit.lt(fp(vdot(normal, dir))), normal_at)
}

/// The collider's triangle test (`IsTriInt`, or `Is2SidedTriInt`), through its vtable, on
/// triangle `tri` of the mesh:
/// the three vertices from the index bytes, the normal, and the scratch buffer for the contact
/// point, the hit normal and the depth.
fn leaf_hit(
    c: &mut Cpu,
    buf: u32,
    this: u32,
    mesh: u32,
    tri: u32,
    normal_at: u32,
    two_sided: bool,
) -> R<bool> {
    let indices = tri
        .wrapping_mul(3)
        .wrapping_add(rd32(c, mesh.wrapping_add(LM_INDICES)));
    let verts = rd32(c, mesh.wrapping_add(LM_VERTS));
    let mut corner = [0u32; 3];
    for (i, v) in corner.iter_mut().enumerate() {
        let index = c.lbu(indices.wrapping_add(i as u32)) as u32;
        *v = verts.wrapping_add(index << 4);
    }
    let vtable = rd32(c, this.wrapping_add(CO_VTABLE));
    let entry = vtable.wrapping_add(if two_sided { VT_TRI_2SIDED } else { VT_TRI });
    let delta = c.lh(entry) as u32;
    let f = rd32(c, entry.wrapping_add(4));
    let hit = call64(
        c,
        f,
        &[
            sx(this.wrapping_add(delta)),
            sx(corner[0]),
            sx(corner[1]),
            sx(corner[2]),
            sx(normal_at),
            sx(buf),
            sx(buf.wrapping_add(0x10)),
            sx(buf.wrapping_add(0x20)),
        ],
    )?;
    Ok(hit != 0)
}

/// The fields of a hit record the two paths set the same way, in the old order.
fn record_header(c: &mut Cpu, out: u32) {
    wr32(c, out.wrapping_add(HIT_F54), 0);
    wr32(c, out.wrapping_add(HIT_KIND), 2);
    wr32(c, out.wrapping_add(HIT_TRI), NONE);
    wr32(c, out.wrapping_add(HIT_F50), 0);
    wr32(c, out.wrapping_add(HIT_F58), 0);
    wr32(c, out.wrapping_add(HIT_F5C), NONE);
    wr32(c, out.wrapping_add(HIT_F64), NONE);
    wr32(c, out.wrapping_add(HIT_F4C), NONE);
}

/// A hit record of the one-by-one path: the zero quads read around the stores of the others.
fn record_small(c: &mut Cpu, out: u32, buf: u32, tri: u32) {
    record_header(c, out);
    let zero_a = rdq(c, ZERO_VEC);
    let pos = rdq(c, buf);
    let normal = rdq(c, buf.wrapping_add(0x10));
    wrq(c, out.wrapping_add(HIT_ZERO_A), zero_a);
    let t = rd32(c, buf.wrapping_add(0x20));
    let zero_b = rdq(c, ZERO_VEC);
    wrq(c, out.wrapping_add(HIT_POS), pos);
    wrq(c, out.wrapping_add(HIT_ZERO_B), zero_b);
    wrq(c, out.wrapping_add(HIT_NORMAL), normal);
    wr32(c, out.wrapping_add(HIT_T), t);
    wr32(c, out.wrapping_add(HIT_F68), 0);
    wr32(c, out.wrapping_add(HIT_F6C), 0);
    wr32(c, out.wrapping_add(HIT_F70), 0);
    wr32(c, out.wrapping_add(HIT_TRI), tri);
    wr32(c, out.wrapping_add(HIT_F54), 0);
}

/// A hit record of the box path (the same fields, stored in another order).
fn record_boxed(c: &mut Cpu, out: u32, buf: u32, tri: u32) {
    record_header(c, out);
    let zero = rdq(c, ZERO_VEC);
    wrq(c, out.wrapping_add(HIT_ZERO_A), zero);
    let zero = rdq(c, ZERO_VEC);
    wr32(c, out.wrapping_add(HIT_F68), 0);
    wrq(c, out.wrapping_add(HIT_ZERO_B), zero);
    wr32(c, out.wrapping_add(HIT_F6C), 0);
    wr32(c, out.wrapping_add(HIT_F70), 0);
    let normal = rdq(c, buf.wrapping_add(0x10));
    let pos = rdq(c, buf);
    wrq(c, out.wrapping_add(HIT_NORMAL), normal);
    wrq(c, out.wrapping_add(HIT_POS), pos);
    let t = rd32(c, buf.wrapping_add(0x20));
    wr32(c, out.wrapping_add(HIT_TRI), tri);
    wr32(c, out.wrapping_add(HIT_T), t);
    wr32(c, out.wrapping_add(HIT_F54), 0);
}

/// `Collide_MeshLeafTriangles(this, mesh, two_sided, out)` (0x32c0f8): the collider against every
/// triangle of a leaf mesh, a hit record per hit (the number of hits is returned). Triangles
/// whose normal faces away are skipped; a mesh of ten triangles or fewer is walked triangle
/// by triangle (the triangle count re-read after every record), a larger one box by box,
/// each box covering ten triangles.
pub fn collide_mesh_leaf_triangles(
    c: &mut Cpu,
    this: u32,
    mesh: u32,
    two_sided: u32,
    out: u32,
) -> R<u32> {
    lend(c, 0x30, |c, buf| {
        let two_sided = two_sided != 0;
        let count = c.lhu(mesh.wrapping_add(LM_NUM_TRIS)) as u32;
        let mut hits = 0u32;
        if count < SMALL_MESH {
            if count == 0 {
                return Ok(0);
            }
            let mut out = out;
            let mut tri = 0u32;
            loop {
                let (skip, normal_at) = faces_away(c, this, mesh, tri, LIT_LIMIT_SMALL);
                if !skip && leaf_hit(c, buf, this, mesh, tri, normal_at, two_sided)? {
                    record_small(c, out, buf, tri);
                    hits += 1;
                    out = out.wrapping_add(1 << HIT_SHIFT);
                }
                tri += 1;
                if tri >= c.lhu(mesh.wrapping_add(LM_NUM_TRIS)) as u32 {
                    return Ok(hits);
                }
            }
        }
        let boxes = count.div_ceil(TRIS_PER_BOX);
        let mut b = 0u32;
        loop {
            let vtable = rd32(c, this.wrapping_add(CO_VTABLE));
            let aabb =
                rd32(c, mesh.wrapping_add(LM_BOXES)).wrapping_add(b.wrapping_mul(LM_BOX_SIZE));
            let delta = c.lh(vtable.wrapping_add(VT_BOX)) as u32;
            let f = rd32(c, vtable.wrapping_add(VT_BOX + 4));
            let args = [
                sx(this.wrapping_add(delta)),
                sx(aabb),
                sx(aabb.wrapping_add(LM_BOX_MAX)),
            ];
            if call64(c, f, &args)? != 0 {
                let first = b * TRIS_PER_BOX;
                let end = (c.lhu(mesh.wrapping_add(LM_NUM_TRIS)) as u32).min(first + TRIS_PER_BOX);
                for tri in first..end {
                    let (skip, normal_at) = faces_away(c, this, mesh, tri, LIT_LIMIT_BOXED);
                    if !skip && leaf_hit(c, buf, this, mesh, tri, normal_at, two_sided)? {
                        let record = out.wrapping_add(hits << HIT_SHIFT);
                        record_boxed(c, record, buf, tri);
                        hits += 1;
                    }
                }
            }
            b += 1;
            if b >= boxes {
                return Ok(hits);
            }
        }
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same with a whole 64-bit result.
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_sphere_tree_ctor_copy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_sphere_tree_ctor_copy(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_rider_sphere_tree_assign(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_sphere_tree_assign(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_rider_sphere_tree_translate(c: &mut Cpu) {
    rider_sphere_tree_translate(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_coll_hull_overlaps_aabb(c: &mut Cpu) {
    let hit = coll_hull_overlaps_aabb(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, u32::from(hit));
    ret(c);
}

fn a_coll_hull_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_hull_transform(c, arg(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_coll_hull_collide_triangle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_hull_collide_triangle(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg(c, 6),
        arg64(c, 7),
    );
    done64(c, ra, r);
}

fn a_coll_hull_collide_aabb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = coll_hull_collide_aabb(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done(c, ra, r.map(u32::from));
}

fn a_world_init_sphere_tree_cache(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_init_sphere_tree_cache(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_rle_encode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rle_encode(c, arg64(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    done(c, ra, r);
}

fn a_rle_decode(c: &mut Cpu) {
    let n = rle_decode(c, arg(c, 0), arg64(c, 1));
    set_ret(c, n);
    ret(c);
}

fn a_collide_mesh_leaf_triangles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = collide_mesh_leaf_triangles(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

/// RLE_Decode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rle_decode(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032b620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rle_decode)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let n = rle_decode(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, n);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSphereTree_Translate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_sphere_tree_translate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00329b40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_sphere_tree_translate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        rider_sphere_tree_translate(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_c0f8,
        a_collide_mesh_leaf_triangles,
        "Collide_MeshLeafTriangles",
    ),
    (
        0x0032_f8f0,
        a_coll_hull_collide_triangle,
        "CollHull_CollideTriangle",
    ),
    (
        0x0032_9a28,
        a_rider_sphere_tree_assign,
        "RiderSphereTree_Assign",
    ),
    (
        0x0032_f760,
        a_coll_hull_overlaps_aabb,
        "CollHull_OverlapsAABB",
    ),
    (0x0032_f840, a_coll_hull_transform, "CollHull_Transform"),
    (
        0x0032_fac0,
        a_coll_hull_collide_aabb,
        "CollHull_CollideAABB",
    ),
    (
        0x0032_9b40,
        a_rider_sphere_tree_translate,
        "RiderSphereTree_Translate",
    ),
    (
        0x0032_dc10,
        a_world_init_sphere_tree_cache,
        "World_InitSphereTreeCache",
    ),
    (
        0x0032_9938,
        a_rider_sphere_tree_ctor_copy,
        "RiderSphereTree_ctor_copy",
    ),
    (0x0032_b468, a_rle_encode, "RLE_Encode"),
    (0x0032_b620, a_rle_decode, "RLE_Decode"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill, put_vec};

    const SEEDS: u32 = 300;
    /// The tree's raw offsets (the fixtures write the bytes the old body reads).
    const TR_CENTER: u32 = 0x10;
    const TR_RADIUS: u32 = 0x20;
    const TR_COUNT: u32 = 0x2c;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x80d0;
    const MAGIC: u32 = 0x5e0a_000d;
    /// The call counter, the script of answers (16 whole registers), the word the wrappers
    /// store the result in, and the fakes' log: one 0x80-byte slot per call (the registers the
    /// callee takes whole at +0x00, `f12` at +0x40, a tag naming the callee at +0x48).
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const RESULT: u32 = DATA + 0x10ff0;
    const FAKE_LOG: u32 = DATA + 0x11000;
    const SLOT: u32 = 0x80;
    const STACK: u32 = crate::difftest::SP;
    /// Fixture data (all 16-aligned).
    const THIS: u32 = DATA + 0x20000;
    const VTABLE: u32 = DATA + 0x20100;
    const MESH: u32 = DATA + 0x20200;
    const INDICES: u32 = DATA + 0x20300;
    const BOXES: u32 = DATA + 0x20400;
    const VERTS: u32 = DATA + 0x20500;
    const NORMALS: u32 = DATA + 0x20600;
    const OUT: u32 = DATA + 0x20800;
    /// The quads the callee fakes write: 16 entries of a position, a normal and a depth.
    const QUADS: u32 = DATA + 0x21800;
    const TREE_A: u32 = DATA + 0x22000;
    const TREE_B: u32 = DATA + 0x22400;
    const VEC: u32 = DATA + 0x22800;
    const HIT: u32 = DATA + 0x22900;
    const MIN: u32 = DATA + 0x22a00;
    const MAX: u32 = DATA + 0x22a10;
    const OUT_DIR: u32 = DATA + 0x22b00;
    const OUT_LEN: u32 = DATA + 0x22b10;
    const HULL: u32 = DATA + 0x22c00;
    const MATRIX: u32 = DATA + 0x22d00;
    const SRC: u32 = DATA + 0x23000;
    const DST: u32 = DATA + 0x24000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    fn vec_of(r: &mut Rng, of: &[f32]) -> [u32; 4] {
        std::array::from_fn(|_| fpick(r, of))
    }

    /// `v`'s bits, one time in eight an edge case instead.
    fn maybe_edge(r: &mut Rng, v: f32) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => v.to_bits(),
        }
    }

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the old bodies hand such registers on whole or use their low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    /// The integer argument registers `a0`..`a3`, `t0`..`t3`, canonical (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = sx(*v);
        }
    }

    /// The same with whole 64-bit registers.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = *v;
        }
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
        (n, FAKE_LOG + SLOT * (n % 64))
    }

    /// A whole register for the log. The bodies pass buffers lent below `sp`, which sit at
    /// other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// Open the log slot of this call: the registers the callee takes, whole, and the tag.
    fn log_regs(c: &mut Cpu, regs: &[usize], tag: u64) -> (u32, u32) {
        let (n, at) = next_slot(c);
        for (i, reg) in regs.iter().enumerate() {
            let v = reg64(c, *reg);
            put64(c, at + 8 * i as u32, v);
        }
        put64(c, at + 0x48, tag);
        (n, at)
    }

    fn quad_at(n: u32) -> u32 {
        QUADS + 0x30 * (n % 16)
    }

    /// The scripted answer of call `n` (a whole `v0`).
    fn scripted(c: &mut Cpu, n: u32) -> u64 {
        c.bus.read64(SCRIPT + 8 * (n % 16))
    }

    /// The collider's `IsTriInt` / `Is2SidedTriInt` (`this, a, b, c, normal, ipos, inorm,
    /// param`): the whole registers it is called with, then the scripted contact point, normal
    /// and depth through `t1`, `t2` and `t3`.
    fn leaf_call(c: &mut Cpu, tag: u64) -> u64 {
        let (n, _) = log_regs(c, &ARG_REGS, tag);
        let q = quad_at(n);
        let pos = c.bus.read128(q);
        let normal = c.bus.read128(q + 0x10);
        let depth = c.bus.read32(q + 0x20);
        let (at_pos, at_normal, at_depth) =
            (c.g[T1][0] as u32, c.g[T2][0] as u32, c.g[T3][0] as u32);
        c.bus.write128(at_pos, pos);
        c.bus.write128(at_normal, normal);
        c.bus.write32(at_depth, depth);
        scripted(c, n)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    let f: fn(&mut Cpu) -> u64 = $ans;
                    let v = f(c);
                    answer(c, v)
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
        fake_assign s10 OVERRIDE_00329A28 f_00329a28__generated |c| {
            log_regs(c, &[A0, A1], 1);
            0xa551_0000_0000_0001
        };
        fake_scale s10 OVERRIDE_00329B90 f_00329b90__generated |c| {
            let (_, at) = log_regs(c, &[A0, A1], 2);
            let f12 = c.f[12];
            put32(c, at + 0x40, f12);
            0xa552_0000_0000_0002
        };
        fake_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            log_regs(c, &[A0, A1, A2], 3);
            let (dst, src, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
            if n < 0x400 {
                for i in 0..n {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(dst.wrapping_add(i), b);
                }
            }
            c.g[A0][0]
        };
        fake_mem_set s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            log_regs(c, &[A0, A1, A2], 4);
            let (dst, v, n) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
            for i in 0..n.min(0x40) {
                c.bus.write8(dst.wrapping_add(i), v);
            }
            c.g[A0][0]
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let (n, _) = log_regs(c, &[A0, A1, A2, A3], 5);
            sx(DATA + 0x30000 + 0x40 * (n % 256))
        };
        fake_tree_triangle s10 OVERRIDE_0032A1C0 f_0032a1c0__generated |c| {
            // All eight registers; the scripted vector through `t1` (the caller's buffer), a
            // depth word through `t3`.
            let (n, _) = log_regs(c, &ARG_REGS, 6);
            let q = quad_at(n);
            let vector = c.bus.read128(q);
            let depth = c.bus.read32(q + 0x20);
            let (buf, depth_at) = (c.g[T1][0] as u32, c.g[T3][0] as u32);
            c.bus.write128(buf, vector);
            c.bus.write32(depth_at, depth);
            scripted(c, n)
        };
        fake_tree_box s10 OVERRIDE_0032B2B8 f_0032b2b8__generated |c| {
            // The scripted normal through `a3` (the hit record's normal).
            let (n, _) = log_regs(c, &[A0, A1, A2, A3, T0], 7);
            let q = c.bus.read128(quad_at(n));
            let at = c.g[A3][0] as u32;
            c.bus.write128(at, q);
            scripted(c, n)
        };
        // The collider's virtuals: the entries of `cWorldSphTree_vtbl` (0x48E5F0) at slots 4, 5
        // and 9, `CollSphereTree_CollideTriangle`, `_CollideTriangle2Sided` and `_OverlapsAABB`.
        fake_leaf_triangle s11 OVERRIDE_00330788 f_00330788__generated |c| leaf_call(c, 8);
        fake_leaf_two_sided s11 OVERRIDE_00330828 f_00330828__generated |c| leaf_call(c, 9);
        fake_leaf_box s11 OVERRIDE_00330540 f_00330540__generated |c| {
            let (n, _) = log_regs(c, &[A0, A1, A2], 10);
            scripted(c, n)
        };
    }

    /// A scrambled machine at `entry`, the image loaded (the `.lit4` pool and the zero quad),
    /// the fakes armed, the stack window zeroed, the call counter reset, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store the whole `v0` the oracle compares.
    macro_rules! wrapped64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    /// The scripted answers of the callee fakes: zero, one, two, and nonzero registers whose
    /// low words are zero or whose upper halves are all ones.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for k in 0..16 {
            let v = pick64(r, &[0, 1, 1, 2, 1 << 32, !0, 0xffff_ffff << 32]);
            put64(c, SCRIPT + 8 * k, v);
        }
    }

    /// The quads the callee fakes write (zeros included: the normalisation divides by a zero
    /// length).
    fn quads(c: &mut Cpu, r: &mut Rng) {
        let vals = [0.0f32, 1.0, -1.0, 0.5, 2.0, -0.25, 3.0];
        for k in 0..16 {
            let at = QUADS + 0x30 * k;
            let pos = match r.next_u32() % 6 {
                0 => [0; 4],
                _ => vec_of(r, &vals),
            };
            put_vec(c, at, pos);
            let normal = vec_of(r, &vals);
            put_vec(c, at + 0x10, normal);
            let depth = fpick(r, &vals);
            put32(c, at + 0x20, depth);
        }
    }

    // --- RiderSphereTree_ctor_copy, _Assign, _Translate. -------------------------------------

    wrapped64!(typed_ctor_copy, a_rider_sphere_tree_ctor_copy);

    // Branches: `Assign` called with the two whole registers (a random upper half stays in
    // both and in `this`, the result); its answer is not used. The calls are compared through
    // the fake's log (a0, a1 whole).
    #[test]
    fn rider_sphere_tree_ctor_copy_boundary() {
        run(typed_ctor_copy, 0x0032_9938, &|c, r| {
            fill(c, r, TREE_A, 0x40);
            fill(c, r, TREE_B, 0x40);
            let (this, src) = (junk(r, TREE_A), junk(r, TREE_B));
            args64(c, &[this, src]);
        });
    }

    wrapped64!(typed_assign, a_rider_sphere_tree_assign);

    // Branches: the six field copies; the child bytes (count << 5, wrapped to 32 bits and
    // sign-extended) handed to `EA_MemCopy` for counts that are zero, small, large (the
    // shift wraps to zero or to a small size, or leaves a huge size), and negative; `this`
    // and `src` with a random upper half (`this` is the result, whole).
    #[test]
    fn rider_sphere_tree_assign_boundary() {
        run(typed_assign, 0x0032_9a28, &|c, r| {
            fill(c, r, TREE_A, 0x40);
            fill(c, r, TREE_B, 0x40);
            let counts = [
                0,
                1,
                2,
                3,
                5,
                0x0800_0000,
                0x0800_0002,
                0x8000_0000,
                0xffff_ffff,
            ];
            let count = pick(r, &counts);
            put32(c, TREE_B + TR_COUNT, count);
            let (this, src) = (junk(r, TREE_A), junk(r, TREE_B));
            args64(c, &[this, src]);
        });
    }

    // Branches: the destination overlapping the source (the same tree, or shifted by a word, a
    // quad, a field or a child): every field is loaded right before it is stored, in the old
    // order, so each store changes what the later loads see (the count loaded for the child
    // bytes can be a stored field).
    #[test]
    fn rider_sphere_tree_assign_alias_boundary() {
        run(typed_assign, 0x0032_9a28, &|c, r| {
            fill(c, r, TREE_A, 0x100);
            let src = TREE_A + 0x100;
            let count = pick(r, &[0, 1, 2, 3, 5]);
            put32(c, src + TR_COUNT, count);
            // Quadword offsets only: the typed tree is read and written at its own address.
            let deltas = [
                0,
                0x10,
                0x20,
                0x30,
                0x40,
                0x50,
                0xffff_fff0,
                0xffff_ffe0,
                0xffff_ffd0,
                0xffff_ffc0,
            ];
            let delta = pick(r, &deltas);
            args64(c, &[sx(src.wrapping_add(delta)), sx(src)]);
        });
    }

    #[test]
    fn rider_sphere_tree_translate_boundary() {
        // Branches: the child count negative (the signed test: 0xffff_ffff, 0x8000_0000), zero
        // (centre only), one to six; the quad added is a separate one, the tree's centre, the
        // quad after the tree's count (its count lane), or a child's centre (re-read for every
        // child, so the sum depends on the order of the stores); random and edge floats.
        run(a_rider_sphere_tree_translate, 0x0032_9b40, &|c, r| {
            let vals = [1.0f32, -1.0, 0.5, 0.0, 2.0, -0.25, 3.0];
            fill(c, r, TREE_A, 0x80);
            let counts = [0xffff_ffff, 0, 1, 1, 2, 3, 4, 6, 0x8000_0000];
            let count = pick(r, &counts);
            put32(c, TREE_A + TR_COUNT, count);
            let centre = vec_of(r, &vals);
            put_vec(c, TREE_A + TR_CENTER, centre);
            for i in 0..6 {
                let child = vec_of(r, &vals);
                put_vec(c, TREE_A + TR_CHILDREN + (i << CHILD_SHIFT), child);
            }
            let delta = vec_of(r, &vals);
            put_vec(c, VEC, delta);
            let at = pick(
                r,
                &[
                    VEC,
                    VEC,
                    VEC,
                    TREE_A + TR_CENTER,
                    TREE_A + TR_RADIUS,
                    TREE_A + TR_CHILDREN,
                    TREE_A + TR_CHILDREN + (1 << CHILD_SHIFT),
                    TREE_A + TR_CHILDREN + (2 << CHILD_SHIFT),
                ],
            );
            args(c, &[TREE_A, at]);
        });
    }

    // --- CollHull. -----------------------------------------------------------------------------

    wrapped64!(typed_overlaps, a_coll_hull_overlaps_aabb);

    // Branches: each axis passing, failing on the low bound (the box's maximum below the
    // tree's centre minus its radius) or on the high bound (the box's minimum above centre plus
    // radius), and equal (`<=` holds); the first failing axis stops the test; edge floats now
    // and then; the box's w lane and the centre's w lane are unused.
    #[test]
    fn coll_hull_overlaps_aabb_boundary() {
        run(typed_overlaps, 0x0032_f760, &|c, r| {
            fill(c, r, HULL, 0x40);
            put32(c, HULL + HULL_TREE, TREE_A);
            let centres = [0.0f32, 1.0, -1.0, 2.0, 0.5, -3.5];
            let radii = [0.5f32, 1.0, 0.0, 2.0];
            let radius = radii[r.next_u32() as usize % radii.len()];
            let mut centre = [0u32; 4];
            let (mut lo, mut hi) = ([0f32; 3], [0f32; 3]);
            for k in 0..3 {
                let at = centres[r.next_u32() as usize % centres.len()];
                centre[k] = at.to_bits();
                lo[k] = at - radius;
                hi[k] = at + radius;
            }
            centre[3] = fpick(r, &centres);
            put_vec(c, TREE_A + TR_CENTER, centre);
            put32(c, TREE_A + TR_RADIUS, radius.to_bits());
            let steps = [0.5f32, 0.0, -0.5];
            let (mut min, mut max) = ([0u32; 4], [0u32; 4]);
            for k in 0..3 {
                let (d1, d2) = (
                    steps[r.next_u32() as usize % 3],
                    steps[r.next_u32() as usize % 3],
                );
                max[k] = maybe_edge(r, lo[k] + d1);
                min[k] = maybe_edge(r, hi[k] - d2);
            }
            min[3] = r.next_u32();
            max[3] = r.next_u32();
            put_vec(c, MIN, min);
            put_vec(c, MAX, max);
            args(c, &[HULL, MIN, MAX]);
        });
    }

    // Branches: the tree pointer random, zero, the top bit set, or the inline tree itself (the
    // `Assign` is a fake: a0 and a1 are logged whole); the matrix with a random upper half
    // (handed to `Scale` whole); `f12` random (it reaches `Scale`); the transformed flag.
    #[test]
    fn coll_hull_transform_boundary() {
        run(a_coll_hull_transform, 0x0032_f840, &|c, r| {
            fill(c, r, HULL, 0x80);
            let random = r.next_u32();
            let tree = pick(
                r,
                &[random, 0x8000_0000, 0, HULL + HULL_INLINE_TREE, TREE_A],
            );
            put32(c, HULL + HULL_TREE, tree);
            c.f[12] = fpick(r, &[1.0, 0.5, 2.0, -1.0, 0.0]);
            let (this, matrix) = (junk(r, HULL), junk(r, MATRIX));
            args64(c, &[this, matrix]);
        });
    }

    wrapped64!(typed_collide_triangle, a_coll_hull_collide_triangle);

    /// The fixture of the triangle test: the hull's tree, the scripted answers and vectors, the
    /// output buffers, the whole argument registers; the length goes to `out_len`.
    fn triangle_fixture(c: &mut Cpu, r: &mut Rng, out_dir: u32, out_len: u32) {
        fill(c, r, HULL, 0x40);
        put32(c, HULL + HULL_TREE, TREE_A);
        script(c, r);
        quads(c, r);
        fill(c, r, OUT_DIR, 8);
        let extra: [u64; 5] = std::array::from_fn(|_| word64(r));
        let (this, len_at) = (junk(r, HULL), junk(r, out_len));
        args64(
            c,
            &[
                this,
                extra[0],
                extra[1],
                extra[2],
                extra[3],
                extra[4],
                sx(out_dir),
                len_at,
            ],
        );
    }

    // Branches: the tree test answering zero, nonzero in the low word, nonzero only in the
    // upper half (whole `v0`), or all ones (the answer is returned as it came); on a hit the
    // length stored (with a random upper half in the pointer), the vector scaled by the
    // reciprocal (a zero vector: the division by zero; edge floats); the whole `a1`..`a3`,
    // `t0` and `t1` reach the callee, with `t2` = the buffer, `t3` = the length pointer.
    #[test]
    fn coll_hull_collide_triangle_boundary() {
        run(typed_collide_triangle, 0x0032_f8f0, &|c, r| {
            triangle_fixture(c, r, OUT_DIR, OUT_LEN);
        });
    }

    wrapped64!(typed_collide_aabb, a_coll_hull_collide_aabb);

    // Branches: the box test answering zero (nothing written), or nonzero (including
    // upper-half-only and all ones: the whole register is tested); the hit record at three
    // offsets, with a random upper half; the normal normalised in place after its length goes to
    // `hit + 0x40` (a zero normal: the division by zero); whole `min`, `max` and `hit` handed on.
    #[test]
    fn coll_hull_collide_aabb_boundary() {
        run(typed_collide_aabb, 0x0032_fac0, &|c, r| {
            fill(c, r, HULL, 0x40);
            put32(c, HULL + HULL_TREE, TREE_A);
            fill(c, r, HIT, 0x40);
            script(c, r);
            quads(c, r);
            let hit = HIT + pick(r, &[0, 0x10, 0x20]);
            let (this, min, max, at) = (junk(r, HULL), word64(r), word64(r), junk(r, hit));
            args64(c, &[this, min, max, at]);
        });
    }

    // --- World_InitSphereTreeCache. ----------------------------------------------------------

    // Branches: the counts zero (no tables), small, or negative as the whole register (tables
    // allocated, no buffers; also with only the upper half set); the small depth negative as
    // the whole register, zero, small or past the eleventh level (the sum stops growing), with
    // an upper half set that the sum ignores; the big depth stored as a word and tested by its
    // low word (negative by bit 31 with and without an upper half); the nine globals start
    // random, so the zeroed slots, the stored counts and the reset indices are all observed.
    // Counts and depths whose old loops run for billions of iterations are not used.
    #[test]
    fn world_init_sphere_tree_cache_boundary() {
        run(a_world_init_sphere_tree_cache, 0x0032_dc10, &|c, r| {
            for off in (SC_BUFFERS..=BIG_DEPTH).step_by(4) {
                let v = r.next_u32();
                put32(c, GP_BASE + off, v);
            }
            let counts = [0, 1, 2, 3, !0, 0xffff_ffff_0000_0002, i64::MIN as u64];
            let n_small = pick64(r, &counts);
            let n_big = pick64(r, &counts);
            let small = pick64(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    4,
                    10,
                    11,
                    12,
                    !0,
                    0xffff_ffff_0000_0002,
                    0x1_0000_0003,
                ],
            );
            let big = pick64(
                r,
                &[
                    0,
                    3,
                    12,
                    0xffff_ffff,
                    0x1_0000_0003,
                    0xffff_ffff_0000_0003,
                    0x8000_0000,
                    0x1_8000_0000,
                    !0,
                ],
            );
            args64(c, &[n_small, small, n_big, big]);
        });
    }

    // --- RLE_Encode, RLE_Decode. -------------------------------------------------------------

    /// `len` bytes made of runs (of mostly short and a few long lengths, two neighbouring
    /// runs always differing).
    fn rle_bytes(r: &mut Rng, len: usize) -> Vec<u8> {
        let runs = [1usize, 1, 1, 2, 2, 3, 4, 5, 10, 126, 127, 128, 129, 130];
        let mut v: Vec<u8> = Vec::with_capacity(len + 130);
        while v.len() < len {
            let mut b = (r.next_u32() >> 8) as u8;
            if v.last() == Some(&b) {
                b = b.wrapping_add(1);
            }
            let run = runs[r.next_u32() as usize % runs.len()];
            v.extend(std::iter::repeat(b).take(run));
        }
        v.truncate(len);
        v
    }

    wrapped64!(typed_encode, a_rle_encode);

    /// The minimum run lengths: the default, small, large, and as upper-half registers (the
    /// signed whole-register comparison decides).
    const MAX_RUNS: [u64; 13] = [
        0,
        1,
        2,
        3,
        4,
        100,
        127,
        200,
        0x1_0000_0003,
        0xffff_ffff_0000_0003,
        0x7fff_ffff,
        0x8000_0000,
        !1,
    ];

    // Branches: empty, one, two and longer sources of runs of 1 to 130 bytes (runs ending at the
    // end of the source give a byte back; literal stretches stop at 127); every minimum run
    // above; the source with an upper half (the unsigned whole-register loop test sees no
    // input: only the terminator) and the destination with a random upper half (the first
    // control byte is written to it whole); the length with an upper half.
    #[test]
    fn rle_encode_boundary() {
        run(typed_encode, 0x0032_b468, &|c, r| {
            fill(c, r, SRC, 0x100);
            fill(c, r, DST, 0x100);
            let len = match r.next_u32() % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => r.next_u32() % 300,
            };
            let bytes = rle_bytes(r, len as usize);
            put_bytes(c, SRC, &bytes);
            let src = match r.next_u32() % 8 {
                0 => SRC as u64 | 1 << 32,
                1 => 0xffff_ffff_0000_0000 | SRC as u64,
                _ => sx(SRC),
            };
            let max_run = pick64(r, &MAX_RUNS);
            let (dst, len) = (junk(r, DST), junk(r, len));
            args64(c, &[dst, src, len, max_run]);
        });
    }

    // Branches: the output overlapping the input (behind it by one or two bytes, on it, or
    // ahead of it by one, two or five), so the stores change the input the old body re-reads.
    #[test]
    fn rle_encode_alias_boundary() {
        run(typed_encode, 0x0032_b468, &|c, r| {
            fill(c, r, SRC - 0x10, 0x100);
            let len = 1 + r.next_u32() % 100;
            let bytes = rle_bytes(r, len as usize);
            put_bytes(c, SRC, &bytes);
            let dst = SRC.wrapping_add(pick(r, &[0xffff_fffe, 0xffff_ffff, 0, 1, 2, 5]));
            let max_run = pick64(r, &[0, 2, 3, 100, 127]);
            args64(c, &[sx(dst), sx(SRC), sx(len), max_run]);
        });
    }

    /// A zero-terminated stream: a literal stretch (control -1 to -128, then the bytes) or a
    /// run (control 1 to 127, then one byte repeated one more time); only stretches with
    /// `negative_only`.
    fn rle_stream(r: &mut Rng, negative_only: bool) -> Vec<u8> {
        let sizes = [1usize, 1, 2, 3, 5, 8, 127];
        let mut v = Vec::new();
        for _ in 0..r.next_u32() % 12 {
            let n = sizes[r.next_u32() as usize % sizes.len()];
            if !negative_only && r.next_u32() % 2 == 0 {
                v.push(n as u8);
                v.push(r.next_u32() as u8);
            } else {
                let n = if r.next_u32() % 8 == 0 { 128 } else { n };
                v.push((256 - n) as u8);
                for _ in 0..n {
                    v.push(r.next_u32() as u8);
                }
            }
        }
        v.push(0);
        v
    }

    wrapped64!(typed_decode, a_rle_decode);

    // Branches: a null source (zero, nothing written); an empty stream; stretches and runs of
    // every size up to 127 repeats and 128 literals; the source with a random upper half (only
    // its low word is read) and the whole register nonzero with a zero low word (the stream at
    // address 0: the null test is on the whole register).
    #[test]
    fn rle_decode_boundary() {
        run(typed_decode, 0x0032_b620, &|c, r| {
            fill(c, r, DST, 0x200);
            let stream = rle_stream(r, false);
            put_bytes(c, SRC, &stream);
            put32(c, 0, 0x0079_78fe);
            let src = match r.next_u32() % 10 {
                0 => 0,
                1 => 1 << 32,
                _ => junk(r, SRC),
            };
            let dst = junk(r, DST);
            args64(c, &[dst, src]);
        });
    }

    // Branches: literal-only streams decoded onto themselves, the output starting at the control
    // byte, or 1, 2, 3 or 7 bytes behind it (the stores change what is read next).
    #[test]
    fn rle_decode_alias_boundary() {
        run(typed_decode, 0x0032_b620, &|c, r| {
            fill(c, r, SRC - 0x10, 0x200);
            let stream = rle_stream(r, true);
            put_bytes(c, SRC, &stream);
            let behind = pick(r, &[0, 1, 2, 3, 7]);
            args(c, &[SRC - behind, SRC]);
        });
    }

    // --- Collide_MeshLeafTriangles. ----------------------------------------------------------

    wrapped64!(typed_leaf, a_collide_mesh_leaf_triangles);

    /// The collider, its vtable (a distinct callee and delta per slot, the delta's upper
    /// halfword random), the mesh with `counts` triangles (the halfword count with a random
    /// upper halfword), the culling limits, the scripted answers and quads; the output at one of
    /// `outs`.
    fn leaf_fixture(c: &mut Cpu, r: &mut Rng, counts: &[u32], outs: &[u32]) {
        let vals = [0.0f32, 0.5, -0.5, 1.0, -1.0, 0.25];
        let small_limit = fpick(r, &vals);
        put32(c, GP_BASE - LIT_LIMIT_SMALL, small_limit);
        let boxed_limit = fpick(r, &vals);
        put32(c, GP_BASE - LIT_LIMIT_BOXED, boxed_limit);
        fill(c, r, THIS, 0x40);
        let use_normal = pick(r, &[0, 1, 1, 5]);
        put32(c, THIS + CO_USE_NORMAL, use_normal);
        let dir = vec_of(r, &vals);
        put_vec(c, THIS + CO_DIR, dir);
        put32(c, THIS + CO_VTABLE, VTABLE);
        for (slot, f) in [
            (VT_TRI, 0x0033_0788),
            (VT_TRI_2SIDED, 0x0033_0828),
            (VT_BOX, 0x0033_0540),
        ] {
            let delta = pick(r, &[0x10, 0x20, 0x30, 0xfff0, 0xffd0, 0x8010]);
            let upper = r.next_u32() & 0xffff_0000;
            put32(c, VTABLE + slot, upper | delta);
            put32(c, VTABLE + slot + 4, f);
        }
        let count = pick(r, counts);
        let upper = r.next_u32() & 0xffff_0000;
        put32(c, MESH + LM_NUM_TRIS, upper | count);
        put32(c, MESH + LM_INDICES, INDICES);
        put32(c, MESH + LM_BOXES, BOXES);
        put32(c, MESH + LM_VERTS, VERTS);
        put32(c, MESH + LM_NORMALS, NORMALS);
        for i in 0..96 {
            let index = (r.next_u32() % 16) as u8;
            c.bus.write8(INDICES + i, index);
        }
        fill(c, r, BOXES, 0x30);
        fill(c, r, VERTS, 0x40);
        for i in 0..30 {
            let normal = vec_of(r, &vals);
            put_vec(c, NORMALS + 0x10 * i, normal);
        }
        script(c, r);
        quads(c, r);
        let two_sided = pick64(
            r,
            &[
                0,
                1,
                0x100,
                0x1_0000_0000,
                0xffff_ffff_0000_0000,
                0x1_0000_0001,
            ],
        );
        let out = pick(r, outs);
        let (this, mesh, out) = (junk(r, THIS), junk(r, MESH), junk(r, out));
        args64(c, &[this, mesh, two_sided, out]);
    }

    // Branches: no triangles; one to ten (triangle by triangle) and eleven to thirty (box by
    // box, ten triangles per box, the last box short); the collider not using the normal, or
    // using it (the dot product against both limits: culled, equal, kept; the normals include
    // zeros); `Is2SidedTriInt` or `IsTriInt` (whole `a2`: nonzero only in the upper half
    // selects `IsTriInt`); the vtable's deltas (negative too) and callees; each callee answering
    // zero, nonzero in the low word, in the upper half only, or all ones (the answer is tested
    // whole); the box test missing or hitting; the hit records (every field, the positions and
    // normals from the callee's buffer) written for the hits in order.
    #[test]
    fn collide_mesh_leaf_triangles_boundary() {
        run(typed_leaf, 0x0032_c0f8, &|c, r| {
            leaf_fixture(c, r, &[0, 1, 3, 10, 11, 12, 25, 30], &[OUT]);
        });
    }

    // Branches: the output overlapping the mesh header (the record's kind store changes the
    // count the small path re-reads, and its other fields the mesh's pointers) or the zero quad
    // the records are copied from (each field of the record lands on it in turn), for both
    // paths.
    #[test]
    fn collide_mesh_leaf_triangles_alias_boundary() {
        run(typed_leaf, 0x0032_c0f8, &|c, r| {
            let outs = [
                MESH - 0x44,
                ZERO_VEC,
                ZERO_VEC - 0x10,
                ZERO_VEC - 0x20,
                ZERO_VEC - 0x30,
                ZERO_VEC - 0x40,
                ZERO_VEC - 0x50,
                ZERO_VEC - 0x60,
                ZERO_VEC - 0x70,
            ];
            leaf_fixture(c, r, &[1, 3, 10, 11, 25], &outs);
        });
    }
}
