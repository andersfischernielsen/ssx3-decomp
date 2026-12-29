//! `riderspheretree`: native sphere tree entry points (`docs/plans/single-loop.md`, cluster n10,
//! list `list-n10-intersect-riderspheretree-2`): the forward-difference cache's cell scan
//! (`AIFwdDiffCache_CollideEntry`), the sphere tree constructor and its reset, the half leaf
//! radius and the sphere query.
//!
//! The cached hint is an `IntHint`, changed through `with_hint` (the owner's typed object, or the
//! guest bytes of a hint no one adopted). The cache entry (`FwdDiff`: the cells and the vertices)
//! is read and changed through `read_fwd_diff` / `with_fwd_diff`, one lookup per cell step. The
//! volume's virtual triangle test is a direct call of the target's value core with the vertices
//! and the normal as values when the slot holds one of the two known tests
//! (`CollSegment_CollideTriangle`, `RiderSphereTree_CollideTriangle`); any other target gets
//! pointers into the entry (`peek_at`). The trees, the leaves and the query volume keep their
//! guest layout where the register-level code still reads them, through the named offsets below;
//! the volume's other triangle tests and UV refine, the leaf offset computation, the tree node
//! walk and the reset are `gcall`s by address with the registers the old bodies set (`t0`..`t3`
//! for the vtable calls, `f12` for the sphere query), so the call logs match the old bodies'.
//!
//! Register widths follow the old bodies: pointers used as addresses are their low words (`lw`
//! and `addu` do that), but the values the old bodies pass on or compare as whole registers keep
//! all 64 bits (the tree, sphere and extra arguments of the sphere query, the tree of the
//! constructor and its result, the three extended arguments and the hint pointer of the cell
//! scan, the volume's answers); the calls that pass such a register on use `gcall64`.
//!
//! The float work is the old bodies' own: the FPU (`FpuF32`: the products in the same order, the
//! compares through the PS2 total order) for the UVs, the facing limit and the radius, and the VU0
//! lane functions (`VuF32`) for the triangle normals (`opmula`/`opmsub` cross product, the
//! squared length through `adda`/`madda`/`madd`, `rsqrt` into Q, the scale by Q), the dot against
//! the volume direction and the box of a quad (`max`/`min` of the raw bits).
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `ra`, the callee-saved registers
//! and `f20`..`f25` and of `t4`..`t7`, the leftover values in `v0`/`v1`/`at`/`a0`..`a3`/`t*`
//! and the float registers, the VU0 registers (`vf2`..`vf10`, ACC, Q), the stale words of the
//! frames, the unreachable "no cells" exit of the cell scan (the grid always has 3 or 9 cells per
//! side), and the `t3` of the UV refine call (no register is set for it; the callee does not read
//! it).

use crate::abi::{arg, arg64, farg, ret, set_fret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use crate::riderspheretree_3::coll_segment_collide_triangle_value;
use crate::riderspheretree_5::rider_sphere_tree_collide_triangle_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{
    FwdDiff, FwdInfo, IntHint, read_fwd_diff, read_hint, with_fwd_diff, with_hint,
};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

/// The volume test targets whose value cores `Collide::test` calls directly.
const COLL_SEGMENT_COLLIDE_TRIANGLE: u32 = 0x0032_e4d0;
const RIDER_TREE_COLLIDE_TRIANGLE: u32 = 0x0032_a1c0;

// --- Guest functions still called by address. ----------------------------------------------------

/// `SphereTree_ResetTransform(tree)`.
const RESET_TRANSFORM: u32 = 0x0032_c540;
/// `SphereTree_CollideSphereNode(tree, sphere, node, 0, t0 = 0, t1 = a2, t2 = a3, f12 = f)`.
const COLLIDE_SPHERE_NODE: u32 = 0x0032_cdb0;
/// `SphereTree_ComputeOffset(leaf)`: reads only `a0`.
const COMPUTE_OFFSET: u32 = 0x0032_df28;

// --- Guest data. -----------------------------------------------------------------------------------

/// The unit sphere nodes (eight quadwords) and the root node quadword that `ResetTransform`
/// copies; both are runtime-initialised `.bss`, so they are read from RAM.
const UNIT_NODES: u32 = 0x004f_f640;
const ROOT_NODE_INIT: u32 = 0x004f_f130;

/// `SphereTree`: the eight copied nodes (`+0x00`), the root node quadword (`+0x80`), its radius
/// scale (`+0x90`) and the leaf the queries use (`+0x98`).
const TREE_NODES: u32 = 0x00;
const TREE_ROOT: u32 = 0x80;
const TREE_SCALE: u32 = 0x90;
const TREE_LEAF: u32 = 0x98;
/// The leaf: a flag word (`+0x08`, nonzero: the node offset is stale), the radius index (`+0x0c`),
/// the radius table (`+0x20`, 12-byte entries) and the node offset (`+0x28`).
const LEAF_STALE: u32 = 0x08;
const LEAF_INDEX: u32 = 0x0c;
const LEAF_RADII: u32 = 0x20;
const LEAF_OFFSET: u32 = 0x28;
const RADIUS_ENTRY: u32 = 12;

/// The query volume: its kind (`+0x00`, 2 refines the UVs), the facing flag (`+0x08`), the facing
/// direction (`+0x10`), the box maximum (`+0x20`) and minimum (`+0x30`) and the vtable (`+0x50`).
const VOL_KIND: u32 = 0x00;
const VOL_FACING: u32 = 0x08;
const VOL_DIR: u32 = 0x10;
const VOL_BOX_MAX: u32 = 0x20;
const VOL_BOX_MIN: u32 = 0x30;
const VOL_VTABLE: u32 = 0x50;
/// The vtable slots `{ i16 delta, i16, u32 fn }`: the triangle test and the UV refine.
const VT_TEST: u32 = 0x20;
const VT_UV: u32 = 0x40;

/// The cached hint (`IntHint`) in the fixtures: the object key (`+0x00`), the cell row (`+0x04`)
/// and column (`+0x06`) as halfwords, the "first triangle" flag (`+0x08`) and the volume kind
/// (`+0x0c`).
#[cfg(test)]
const CACHE_KEY: u32 = 0x00;
#[cfg(test)]
const CACHE_ROW: u32 = 0x04;
#[cfg(test)]
const CACHE_COL: u32 = 0x06;
#[cfg(test)]
const CACHE_FIRST: u32 = 0x08;
#[cfg(test)]
const CACHE_KIND: u32 = 0x0c;

/// The grid patch: the vertices (`+0x10`, ten vec4 per row, `0xa0` bytes a row), the fine cells
/// (`+0x650`, 9 x 9) and the coarse cells (`+0x1a90`, 3 x 3).
#[cfg(test)]
const PATCH_VERTS: u32 = 0x10;
#[cfg(test)]
const PATCH_FINE: u32 = 0x650;
#[cfg(test)]
const PATCH_COARSE: u32 = 0x1a90;
#[cfg(test)]
const VERT_ROW: u32 = 0xa0;
/// A cell: the two triangle normals (`+0x00`, `+0x10`) and the box minimum (`+0x20`) and maximum
/// (`+0x30`) of its quad.
const CELL_N0: u32 = 0x00;
const CELL_N1: u32 = 0x10;
#[cfg(test)]
const CELL_LO: u32 = 0x20;
#[cfg(test)]
const CELL_HI: u32 = 0x30;
const CELL_SIZE: u32 = 0x40;

/// The `.sdata` floats the old bodies read (`gp + offset`): the "not computed" marker (1e10), the
/// degenerate normal marker (1e11), the facing limit (0.8), 10.0 (a normal is degenerate when
/// `1 / |n|` is above it) and 0.5.
const UNSET: FpuF32 = FpuF32(0x5015_02f9);
const DEGENERATE: FpuF32 = FpuF32(0x51ba_43b7);
const FACING_LIMIT: FpuF32 = FpuF32(0x3f4c_cccd);
const TEN: FpuF32 = FpuF32(0x4120_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------------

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

/// The four-lane dot product the old bodies build in `vf4.x`/`vf9.x`: `vmul`, then `adda.x`
/// (lane x plus lane y), `madda.x` and `madd.x` with `vf.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// A guest call whose argument registers are whole 64-bit words (the old bodies pass some of
/// their own registers on as they got them); its `v0`, all 64 bits.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- SphereTree_ResetTransform. ----------------------------------------------------------------------

/// `SphereTree_ResetTransform(tree)`: the eight unit nodes into the tree, the root node quadword
/// into `+0x80` and the radius scale `1.0` into `+0x90`.
fn sphere_tree_reset_transform(c: &mut Cpu, tree: u32) {
    for i in 0..8 {
        let q = c.bus.read128(UNIT_NODES + 0x10 * i);
        c.bus.write128(tree.wrapping_add(TREE_NODES + 0x10 * i), q);
    }
    let root = c.bus.read128(ROOT_NODE_INIT);
    wrf(c, tree.wrapping_add(TREE_SCALE), FpuF32::ONE);
    c.bus.write128(tree.wrapping_add(TREE_ROOT), root);
}

// --- SphereTree_ctor. ----------------------------------------------------------------------------------

/// `SphereTree_ctor(tree)`: no leaf, the transform reset; answers the tree (the register as it
/// came, all 64 bits, and the reset gets it the same way).
fn sphere_tree_ctor(c: &mut Cpu, tree: u64) -> R<u64> {
    wr32(c, (tree as u32).wrapping_add(TREE_LEAF), 0);
    gcall64(c, RESET_TRANSFORM, [tree, 0, 0, 0])?;
    Ok(tree)
}

// --- SphereTree_GetHalfLeafRadius. -----------------------------------------------------------------------

/// `SphereTree_GetHalfLeafRadius(tree)`: the leaf's radius table entry at its index, times the
/// tree's scale, times one half (two FPU products, in that order).
fn sphere_tree_get_half_leaf_radius(c: &mut Cpu, tree: u32) -> FpuF32 {
    let scale = rdf(c, tree.wrapping_add(TREE_SCALE));
    let leaf = rd32(c, tree.wrapping_add(TREE_LEAF));
    let index = rd32(c, leaf.wrapping_add(LEAF_INDEX));
    let radii = rd32(c, leaf.wrapping_add(LEAF_RADII));
    let entry = radii.wrapping_add(index.wrapping_mul(RADIUS_ENTRY));
    rdf(c, entry) * scale * HALF
}

// --- SphereTree_CollideSphere. ----------------------------------------------------------------------------

/// `SphereTree_CollideSphere(tree, sphere, f, a2, a3)`: refresh the leaf's node offset when it is
/// stale, then the node walk against the root node. The registers go on to the callees as they
/// came (all 64 bits: the tree, the sphere and the two extra arguments), the walk's `v0` is
/// passed on with all 64 bits; the leaf is read again for the offset store, after the call.
fn sphere_tree_collide_sphere(
    c: &mut Cpu,
    tree: u64,
    sphere: u64,
    f: FpuF32,
    a2: u64,
    a3: u64,
) -> R<u64> {
    let at = tree as u32;
    let leaf = rd32(c, at.wrapping_add(TREE_LEAF));
    if rd32(c, leaf.wrapping_add(LEAF_STALE)) != 0 {
        let offset = gcall64(c, COMPUTE_OFFSET, [sx(leaf), sphere, a2, a3])? as u32;
        let leaf = rd32(c, at.wrapping_add(TREE_LEAF));
        wr32(c, leaf.wrapping_add(LEAF_OFFSET), offset);
    }
    c.f[12] = f.0;
    c.g[T0][0] = 0;
    c.g[T1][0] = a2;
    c.g[T2][0] = a3;
    gcall64(
        c,
        COLLIDE_SPHERE_NODE,
        [tree, sphere, sx(at.wrapping_add(TREE_ROOT)), 0],
    )
}

// --- AIFwdDiffCache_CollideEntry. ------------------------------------------------------------------------

/// The cells of one kind of grid: `n` cells a side over a vertex `step` apart (the entry's vertex
/// grid is ten wide), the UV scale and offset of a cell index, and which cell array it is.
struct Grid {
    n: usize,
    step: usize,
    scale: FpuF32,
    half: FpuF32,
    coarse: bool,
}

/// The vertices of an entry's grid in a row.
const GRID_W: usize = 10;

/// A cell inside the grid: its row and column, its index in the cell array and the vertex
/// indices of its corners `(p00, p10, p01, p11)`. Only [`Grid`] makes one.
#[derive(Clone, Copy)]
struct Cell {
    u: usize,
    v: usize,
    index: usize,
    quad: [usize; 4],
}

impl Grid {
    /// Volume kind 0 is the coarse grid (3 x 3 cells over three vertices each); the other kinds
    /// the fine one (9 x 9 over one).
    fn of(kind: u32) -> Grid {
        if kind == 0 {
            Grid {
                n: 3,
                step: 3,
                scale: FpuF32(0x3eaa_aaab),
                half: FpuF32(0x3e2a_aaab),
                coarse: true,
            }
        } else {
            Grid {
                n: 9,
                step: 1,
                scale: FpuF32(0x3de3_8e39),
                half: FpuF32(0x3d63_8e39),
                coarse: false,
            }
        }
    }

    /// Cell `(u, v)`, which the caller knows is inside the grid.
    fn at(&self, u: usize, v: usize) -> Cell {
        let p00 = u * self.step * GRID_W + v * self.step;
        let p10 = p00 + self.step * GRID_W;
        let p01 = p00 + self.step;
        Cell {
            u,
            v,
            index: u * self.n + v,
            quad: [p00, p10, p01, p10 + self.step],
        }
    }

    /// Cell `(u, v)`, or `None` when it lies outside the grid (a hint no scan of this grid
    /// stored).
    fn cell(&self, u: usize, v: usize) -> Option<Cell> {
        (u < self.n && v < self.n).then(|| self.at(u, v))
    }

    /// Every cell, row by row.
    fn cells(&self) -> impl Iterator<Item = Cell> + '_ {
        (0..self.n).flat_map(move |u| (0..self.n).map(move |v| self.at(u, v)))
    }

    /// The cell array of `e`.
    fn infos<'a>(&self, e: &'a FwdDiff) -> &'a [FwdInfo] {
        if self.coarse { &e.low_info } else { &e.info }
    }

    fn infos_mut<'a>(&self, e: &'a mut FwdDiff) -> &'a mut [FwdInfo] {
        if self.coarse {
            &mut e.low_info
        } else {
            &mut e.info
        }
    }
}

/// The arguments of `AIFwdDiffCache_CollideEntry`: the volume, the object key, the patch, the
/// three extended arguments (`a3`, `t0`, `t1`: handed to the volume's calls as they are), the UV
/// answer and the cached hint (the whole register, as the old body tests it).
struct EntryArgs {
    vol: u32,
    obj: u32,
    patch: u32,
    ext: [u64; 3],
    uv_out: u32,
    cache: u64,
}

struct Collide {
    a: EntryArgs,
    grid: Grid,
}

/// The box of the quad's four vertices: `(minimum, maximum)`.
fn quad_box(p: [V4; 4]) -> (V4, V4) {
    let [a, b, d, e] = p;
    let hi: V4 = std::array::from_fn(|i| {
        VuF32(float::max(
            float::max(a[i].0, b[i].0),
            float::max(d[i].0, e[i].0),
        ))
    });
    let lo: V4 = std::array::from_fn(|i| {
        VuF32(float::min(
            float::min(a[i].0, b[i].0),
            float::min(d[i].0, e[i].0),
        ))
    });
    (lo, hi)
}

/// The unit normal of the triangle `(a, b, d)` and `1 / |n|`, as the old bodies' VU0 sequence
/// computes them: `n = (a - b) x (b - d)` (OPMULA/OPMSUB, `w = 0`), `Q = 1 / sqrt(n . n)`, the
/// normal `n * Q` and `1 * Q`.
fn triangle_normal(a: V4, b: V4, d: V4) -> (V4, VuF32) {
    let u: V4 = std::array::from_fn(|i| a[i] - b[i]);
    let w: V4 = std::array::from_fn(|i| b[i] - d[i]);
    let n = [
        VuF32::msub(u[1] * w[2], w[1], u[2]),
        VuF32::msub(u[2] * w[0], w[2], u[0]),
        VuF32::msub(u[0] * w[1], w[0], u[1]),
        VuF32::ZERO,
    ];
    let q = VuF32::rsqrt(VuF32::ONE, vdot(n, n));
    let unit = [n[0] * q, n[1] * q, n[2] * q, n[3] * q];
    (unit, VuF32::ONE * q)
}

/// A cell triangle's normal, computed from the vertices `tri` and stored on first use (a tiny
/// one, `1 / |n|` above 10, is marked degenerate in its `x`): the stored normal.
fn cell_normal(
    c: &mut Cpu,
    patch: u32,
    grid: &Grid,
    cell: usize,
    second: bool,
    tri: [usize; 3],
) -> V4 {
    let (stored, v) = read_fwd_diff(c, patch, |e| {
        let i = &grid.infos(e)[cell];
        let n = if second { i.norm1 } else { i.norm0 };
        (n, tri.map(|t| e.vertex[t]))
    });
    if !FpuF32::from_f32(stored[0]).eq_s(UNSET) {
        return lanes(stored);
    }
    let (mut n, inv) = triangle_normal(lanes(v[0]), lanes(v[1]), lanes(v[2]));
    if TEN.lt(FpuF32(inv.0)) {
        n[0] = VuF32(DEGENERATE.0);
    }
    with_fwd_diff(c, patch, |e| {
        let i = &mut grid.infos_mut(e)[cell];
        *(if second { &mut i.norm1 } else { &mut i.norm0 }) = floats(n);
    });
    n
}

impl Collide {
    fn vol(&self, off: u32) -> u32 {
        self.a.vol.wrapping_add(off)
    }

    /// The guest address of vertex `i` of the entry's grid.
    fn vertex_at(&self, i: usize) -> u32 {
        self.a
            .patch
            .wrapping_add(FwdDiff::VERTEX)
            .wrapping_add(i as u32 * 0x10)
    }

    /// The guest address of a cell's normal.
    fn normal_at(&self, cell: usize, second: bool) -> u32 {
        let base = if self.grid.coarse {
            FwdDiff::LOW_INFO
        } else {
            FwdDiff::INFO
        };
        self.a
            .patch
            .wrapping_add(base)
            .wrapping_add(cell as u32 * CELL_SIZE)
            .wrapping_add(if second { CELL_N1 } else { CELL_N0 })
    }

    /// A vtable slot of the volume, read now: `(this, fn)`.
    fn slot(&self, c: &mut Cpu, off: u32) -> (u32, u32) {
        let vt = rd32(c, self.vol(VOL_VTABLE));
        let delta = c.lh(vt.wrapping_add(off)) as u32;
        let f = rd32(c, vt.wrapping_add(off).wrapping_add(4));
        (self.a.vol.wrapping_add(delta), f)
    }

    /// The triangle is to be tested when the volume does not ask for facing, or when the normal's
    /// dot with its direction is at most the limit.
    fn facing(&self, c: &mut Cpu, normal: V4) -> bool {
        if rd32(c, self.vol(VOL_FACING)) == 0 {
            return true;
        }
        let dir = rdq(c, self.vol(VOL_DIR));
        FpuF32(vdot(normal, dir).0).le(FACING_LIMIT)
    }

    /// The volume's triangle test: `(this, a1..a3 = the vertices, t0 = the cell normal, t1..t3 =
    /// the extended arguments)`; the whole `v0` nonzero is a hit. When the slot holds one of the
    /// two known volume tests (`CollSegment_CollideTriangle`, `RiderSphereTree_CollideTriangle`)
    /// the vertices and the normal go by value to its value core (read once, typed; the cores use
    /// the low words of the extended arguments, the output pointers); any other target is called
    /// by address and reads them inside the entry, whose words are visible for the call.
    fn test(&self, c: &mut Cpu, tri: [usize; 3], cell: usize, second: bool) -> R<bool> {
        let (this, f) = self.slot(c, VT_TEST);
        if f == COLL_SEGMENT_COLLIDE_TRIANGLE || f == RIDER_TREE_COLLIDE_TRIANGLE {
            let g = &self.grid;
            let (v, n) = read_fwd_diff(c, self.a.patch, |e| {
                let i = &g.infos(e)[cell];
                let n = if second { i.norm1 } else { i.norm0 };
                (tri.map(|t| lanes(e.vertex[t])), lanes(n))
            });
            let ext = self.a.ext.map(|w| w as u32);
            return if f == COLL_SEGMENT_COLLIDE_TRIANGLE {
                Ok(coll_segment_collide_triangle_value(
                    c, this, v, n, ext[0], ext[1], ext[2],
                ))
            } else {
                rider_sphere_tree_collide_triangle_value(c, this, v, n, ext[0], ext[1])
            };
        }
        let at = tri.map(|t| self.vertex_at(t));
        let normal = self.normal_at(cell, second);
        c.peek_at(&[at[0], at[1], at[2], normal], |c| -> R<bool> {
            c.g[T0][0] = sx(normal);
            c.g[T1][0] = self.a.ext[0];
            c.g[T2][0] = self.a.ext[1];
            c.g[T3][0] = self.a.ext[2];
            gcall(c, f, [this, at[0], at[1], at[2]])?;
            Ok(c.g[V0][0] != 0)
        })
    }

    /// One cell triangle: its normal (degenerate: skipped), the facing check, the volume's test.
    fn triangle(&self, c: &mut Cpu, cell: usize, second: bool, tri: [usize; 3]) -> R<bool> {
        let n = cell_normal(c, self.a.patch, &self.grid, cell, second, tri);
        if FpuF32(n[0].0).eq_s(DEGENERATE) || !self.facing(c, n) {
            return Ok(false);
        }
        self.test(c, tri, cell, second)
    }

    /// The volume's UV refine: `(this, obj, &s, &t, t0..t2 = the extended arguments)`.
    fn refine(&self, c: &mut Cpu, uv: u32) -> R<()> {
        let (this, f) = self.slot(c, VT_UV);
        c.g[T0][0] = self.a.ext[0];
        c.g[T1][0] = self.a.ext[1];
        c.g[T2][0] = self.a.ext[2];
        gcall(c, f, [this, self.a.obj, uv, uv.wrapping_add(4)])?;
        Ok(())
    }

    /// A hit at cell `(u, v)`: its UV pair (kind-2 volumes refine it, in guest memory lent for
    /// the refine to read and write), then copied to the caller's answer.
    fn deliver(&self, c: &mut Cpu, u: u32, v: u32) -> R<()> {
        let g = &self.grid;
        let s = FpuF32::from_i32(u as i32) * g.scale + g.half;
        let t = FpuF32::from_i32(v as i32) * g.scale + g.half;
        let (s, t) = if rd32(c, self.vol(VOL_KIND)) == 2 {
            lend(c, 0x10, |c, uv| -> R<(FpuF32, FpuF32)> {
                wrf(c, uv, s);
                wrf(c, uv.wrapping_add(4), t);
                self.refine(c, uv)?;
                Ok((rdf(c, uv), rdf(c, uv.wrapping_add(4))))
            })?
        } else {
            (s, t)
        };
        wrf(c, self.a.uv_out, s);
        wrf(c, self.a.uv_out.wrapping_add(4), t);
        Ok(())
    }

    /// The cached hint is dropped.
    fn forget(&self, c: &mut Cpu) {
        with_hint(c, self.a.cache as u32, IntHint::clear);
    }

    /// The hint remembers a hit (when there is one): the cell, the object, the triangle and the
    /// volume kind as it is now.
    fn remember(&self, c: &mut Cpu, u: u32, v: u32, first: bool) {
        if self.a.cache == 0 {
            return;
        }
        let h = self.a.cache as u32;
        with_hint(c, h, |hint| {
            hint.u = u as u16;
            hint.patch = self.a.obj;
            hint.v = v as u16;
            hint.first_tri = first as u32;
        });
        // The kind is read after the stores (a fixture's volume may hold the hint).
        let kind = rd32(c, self.vol(VOL_KIND));
        with_hint(c, h, |hint| hint.precision = kind);
    }

    /// The box of a cell, computed from its quad on first use: `(minimum, maximum)`.
    fn bounds(&self, c: &mut Cpu, cell: usize, quad: [usize; 4]) -> ([f32; 4], [f32; 4]) {
        let g = &self.grid;
        let (lo, hi) = read_fwd_diff(c, self.a.patch, |e| {
            let i = &g.infos(e)[cell];
            (i.min, i.max)
        });
        if !FpuF32::from_f32(lo[0]).eq_s(UNSET) {
            return (lo, hi);
        }
        let p = read_fwd_diff(c, self.a.patch, |e| quad.map(|q| lanes(e.vertex[q])));
        let (lo, hi) = quad_box(p);
        let (lo, hi) = (floats(lo), floats(hi));
        with_fwd_diff(c, self.a.patch, |e| {
            let i = &mut g.infos_mut(e)[cell];
            i.max = hi;
            i.min = lo;
        });
        (lo, hi)
    }

    /// The hint's cell first, when the hint is for this object and kind: only the triangle the
    /// hint names is tried; a miss drops the hint. True on a hit (the hint is left as it is).
    fn try_cached(&self, c: &mut Cpu) -> R<bool> {
        if self.a.cache == 0 {
            return Ok(false);
        }
        let h = self.a.cache as u32;
        if read_hint(c, h, |hint| hint.patch) != self.a.obj {
            return Ok(false);
        }
        if read_hint(c, h, |hint| hint.precision) != rd32(c, self.vol(VOL_KIND)) {
            return Ok(false);
        }
        let (u, v) = read_hint(c, h, |hint| (hint.u as usize, hint.v as usize));
        // A cell outside the grid is a hint no scan of this grid stored (the old body read
        // past the cells): it is dropped like a miss, and the scan runs.
        let Some(Cell {
            index: cell, quad, ..
        }) = self.grid.cell(u, v)
        else {
            self.forget(c);
            return Ok(false);
        };
        let [p00, p10, p01, p11] = quad;
        self.bounds(c, cell, quad);
        let (second, tri) = if read_hint(c, h, |hint| hint.first_tri) != 0 {
            (false, [p11, p10, p01])
        } else {
            (true, [p01, p10, p00])
        };
        if !self.triangle(c, cell, second, tri)? {
            self.forget(c);
            return Ok(false);
        }
        // The cell index is read from the hint again after the test (the old body does).
        let (u, v) = read_hint(c, h, |hint| (hint.u as u32, hint.v as u32));
        self.deliver(c, u, v)?;
        Ok(true)
    }

    /// The cell whose box overlaps the volume's on every axis.
    fn overlaps(&self, c: &mut Cpu, lo: [f32; 4], hi: [f32; 4]) -> bool {
        (0..3).all(|axis| {
            let o = 4 * axis as u32;
            let vmax = rdf(c, self.vol(VOL_BOX_MAX + o));
            if !FpuF32::from_f32(lo[axis]).lt(vmax) {
                return false;
            }
            let vmin = rdf(c, self.vol(VOL_BOX_MIN + o));
            vmin.lt(FpuF32::from_f32(hi[axis]))
        })
    }

    /// One cell of the scan: its box (computed on first use), the overlap with the volume, then its
    /// two triangles. True on a hit (the UV delivered, the hint remembered).
    fn scan_cell(&self, c: &mut Cpu, at: Cell) -> R<bool> {
        let Cell {
            u,
            v,
            index: cell,
            quad,
        } = at;
        let [p00, p10, p01, p11] = quad;
        let (lo, hi) = self.bounds(c, cell, quad);
        if !self.overlaps(c, lo, hi) {
            return Ok(false);
        }
        let (u, v) = (u as u32, v as u32);
        if self.triangle(c, cell, false, [p11, p10, p01])? {
            self.deliver(c, u, v)?;
            self.remember(c, u, v, true);
            return Ok(true);
        }
        if self.triangle(c, cell, true, [p01, p10, p00])? {
            self.deliver(c, u, v)?;
            self.remember(c, u, v, false);
            return Ok(true);
        }
        Ok(false)
    }

    /// Every cell in turn, row by row.
    fn scan(&self, c: &mut Cpu) -> R<bool> {
        for cell in self.grid.cells() {
            if self.scan_cell(c, cell)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// `bool AIFwdDiffCache_CollideEntry(vol, obj, patch, a3, t0, t1, uv_out, cache)`: the forward
/// difference grid of a cache entry (fine 9 x 9 cells, or coarse 3 x 3 for kind 0) against a
/// volume. The hint's cell (same key and kind) is tried first; otherwise every cell whose box
/// overlaps the volume's has its two triangle normals computed on first use (degenerate ones
/// marked) and its triangles, when facing, handed to the volume's triangle test. A hit writes the
/// cell's UV (refined by kind-2 volumes) and the hint, and answers 1.
fn ai_fwd_diff_cache_collide_entry(c: &mut Cpu, a: EntryArgs) -> R<u32> {
    let kind = rd32(c, a.vol.wrapping_add(VOL_KIND));
    let q = Collide {
        grid: Grid::of(kind),
        a,
    };
    if q.try_cached(c)? {
        return Ok(1);
    }
    Ok(q.scan(c)? as u32)
}

// --- Adapters. ---------------------------------------------------------------------------------------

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

fn a_ai_fwd_diff_cache_collide_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a = EntryArgs {
        vol: arg(c, 0),
        obj: arg(c, 1),
        patch: arg(c, 2),
        ext: [arg64(c, 3), arg64(c, 4), arg64(c, 5)],
        uv_out: arg(c, 6),
        cache: arg64(c, 7),
    };
    let r = ai_fwd_diff_cache_collide_entry(c, a);
    done(c, ra, r);
}

fn a_sphere_tree_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_ctor(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_sphere_tree_reset_transform(c: &mut Cpu) {
    sphere_tree_reset_transform(c, arg(c, 0));
    ret(c);
}

fn a_sphere_tree_get_half_leaf_radius(c: &mut Cpu) {
    let v = sphere_tree_get_half_leaf_radius(c, arg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_sphere_tree_collide_sphere(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_collide_sphere(
        c,
        arg64(c, 0),
        arg64(c, 1),
        farg(c, 0),
        arg64(c, 2),
        arg64(c, 3),
    );
    done64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// SphereTree_ResetTransform called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sphere_tree_reset_transform(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032c540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sphere_tree_reset_transform)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        sphere_tree_reset_transform(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_b6e0,
        a_ai_fwd_diff_cache_collide_entry,
        "AIFwdDiffCache_CollideEntry",
    ),
    (0x0032_c508, a_sphere_tree_ctor, "SphereTree_ctor"),
    (
        0x0032_c540,
        a_sphere_tree_reset_transform,
        "SphereTree_ResetTransform",
    ),
    (
        0x0032_c5a8,
        a_sphere_tree_get_half_leaf_radius,
        "SphereTree_GetHalfLeafRadius",
    ),
    (
        0x0032_c898,
        a_sphere_tree_collide_sphere,
        "SphereTree_CollideSphere",
    ),
];

// --- Tests. --------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP as STACK_TOP, elf_image, fill};

    const SEEDS: u32 = 300;

    // A hint's cell is a cell only inside its grid (a fine hint past 2 is no coarse cell), and
    // the scan's cells are every cell once, row by row, with the corners the old addresses had.
    #[test]
    fn hint_cells_are_parsed_against_the_grid() {
        let (fine, coarse) = (Grid::of(1), Grid::of(0));
        for (g, n) in [(&fine, 9), (&coarse, 3)] {
            assert!(g.cell(n - 1, n - 1).is_some());
            for (u, v) in [(n, 0), (0, n), (n, n), (65535, 0), (0, 65535)] {
                assert!(g.cell(u, v).is_none(), "({u}, {v}) on a {n} x {n} grid");
            }
            let all: Vec<(usize, usize, usize)> = g.cells().map(|c| (c.u, c.v, c.index)).collect();
            assert_eq!(all.len(), n * n);
            assert!(
                all.iter()
                    .enumerate()
                    .all(|(i, &(u, v, index))| { index == i && (u, v) == (i / n, i % n) })
            );
        }
        assert_eq!(fine.cell(4, 7).map(|c| c.quad), Some([47, 57, 48, 58]));
        assert_eq!(coarse.cell(2, 1).map(|c| c.quad), Some([63, 93, 66, 96]));
    }

    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x8080;
    const MAGIC: u32 = 0x5e0a_0008;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count and the per-kind
    // call counters, the scripts (answers and effects, 16 entries each), the objects, the grid
    // patch and the journal of the calls the fakes got.
    const CNT: u32 = DATA + 0x1_0000;
    const CNT_TEST: u32 = DATA + 0x1_0004;
    const CNT_UV: u32 = DATA + 0x1_0008;
    const CNT_NODE: u32 = DATA + 0x1_000c;
    const CNT_OFFSET: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0020;
    const TEST_ANS: u32 = DATA + 0x1_0100;
    const TEST_MUT: u32 = DATA + 0x1_0200;
    const UV_MUT: u32 = DATA + 0x1_0300;
    const NODE_ANS: u32 = DATA + 0x1_0400;
    const OFF_ANS: u32 = DATA + 0x1_0500;
    const VOL: u32 = DATA + 0x1_1000;
    const VT_A: u32 = DATA + 0x1_1100;
    const VT_B: u32 = DATA + 0x1_1200;
    const CACHE: u32 = DATA + 0x1_1300;
    const UV_OUT: u32 = DATA + 0x1_1400;
    const TREE: u32 = DATA + 0x1_1500;
    const LEAF_A: u32 = DATA + 0x1_1600;
    const LEAF_B: u32 = DATA + 0x1_1700;
    const RADII: u32 = DATA + 0x1_1800;
    const OPAQUE: u32 = DATA + 0x1_2000;
    const PATCH: u32 = DATA + 0x2_0000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    /// The vtable targets of the volume's triangle test and UV refine.
    const TEST_FN: u32 = 0x0032_b620;
    const UV_FN: u32 = 0x0032_b6a8;

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        c.bus.write32(a, x.to_bits());
    }

    fn put_v(c: &mut Cpu, a: u32, v: [f32; 4]) {
        for (i, x) in v.into_iter().enumerate() {
            put_f(c, a + 4 * i as u32, x);
        }
    }

    fn rnd(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() % 10_000) as f32 / 10_000.0 * (hi - lo)
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // The registers a call gets: `a0`..`a3`, `t0`..`t3`.
    fn call_args(c: &mut Cpu, a: [u64; 8]) {
        for (reg, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(a) {
            c.g[reg][0] = v;
        }
    }

    // The upper half of a register word: random on one seed in four (a word the old body only
    // uses as an address, a `lw` result or an `addu` operand has no upper half to carry), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ------------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // The next index of a script (16 entries) from its counter cell.
    fn next(c: &mut Cpu, cell: u32) -> u32 {
        let n = c.bus.read32(cell);
        c.bus.write32(cell, n.wrapping_add(1));
        n % 16
    }

    // One journal record (128 bytes): the fake's id and the argument registers its real callee
    // reads (the first `a` of `a0`..`a3`, the first `t` of `t0`..`t3`, whole 64 bits; the others
    // are not recorded: a stale register the callee never reads may differ), `f12` when it is
    // read. The two sides must write the same record. Further words (`+0x50..`) are the fake's own.
    /// A register value, or one token for a pointer into the frames below the fixture's `sp`
    /// (the two sides lay them out differently), as [`fakes::boundary`] counts them.
    fn token(v: u64) -> u64 {
        crate::difftest::vectors::value_or_stack(v, &(STACK_TOP - 0x4000..STACK_TOP))
    }

    fn journal(c: &mut Cpu, id: u64, a: usize, t: usize, f12: bool) -> u32 {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x80 * (n % 256);
        c.bus.write64(at, id);
        for i in 0..8 {
            let (reg, read) = if i < 4 {
                (A0 + i, i < a)
            } else {
                (T0 + i - 4, i - 4 < t)
            };
            let v = if read { token(c.g[reg][0]) } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        at
    }

    // The volume's triangle test (reads `a0`..`a3` and `t0`..`t3`): scripted answer (the whole
    // `v0`), and effects for the re-read checks: the volume's kind, its vtable, the hint's cell
    // index (a callee that writes memory the caller reads again).
    fn body_test(c: &mut Cpu) {
        journal(c, 1, 4, 4, false);
        let n = next(c, CNT_TEST);
        let mode = c.bus.read32(TEST_MUT + 8 * n);
        let value = c.bus.read32(TEST_MUT + 8 * n + 4);
        if mode & 1 != 0 {
            c.bus.write32(VOL + VOL_KIND, value);
        }
        if mode & 2 != 0 {
            c.bus.write32(VOL + VOL_VTABLE, VT_B);
        }
        if mode & 4 != 0 {
            c.bus.write16(CACHE + CACHE_ROW, value as u16);
            c.bus.write16(CACHE + CACHE_COL, (value >> 16) as u16);
        }
        let v = c.bus.read64(TEST_ANS + 8 * n);
        answer(c, v)
    }

    // The volume's UV refine (reads `a0`..`a3` and `t0`..`t2`): the pair it got (whether the
    // second pointer is the first plus 4, the floats the body stored) go to the journal; it may
    // rewrite the pair (the body must reload it).
    fn body_uv(c: &mut Cpu) {
        let at = journal(c, 2, 4, 3, false);
        let (a2, a3) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
        let (s, t) = (c.bus.read32(a2), c.bus.read32(a3));
        c.bus.write64(at + 0x50, token(a2 as u64));
        c.bus.write64(at + 0x58, a3.wrapping_sub(a2) as u64);
        c.bus.write64(at + 0x60, (s as u64) | ((t as u64) << 32));
        let n = next(c, CNT_UV);
        let mode = c.bus.read32(UV_MUT + 16 * n);
        if mode & 1 != 0 {
            let v = c.bus.read32(UV_MUT + 16 * n + 4);
            c.bus.write32(a2, v);
        }
        if mode & 2 != 0 {
            let v = c.bus.read32(UV_MUT + 16 * n + 8);
            c.bus.write32(a3, v);
        }
        answer(c, 0)
    }

    // `SphereTree_ResetTransform` as a callee (reads `a0`).
    fn body_reset(c: &mut Cpu) {
        journal(c, 3, 1, 0, false);
        c.pc = c.g[RA][0] as u32;
    }

    // The tree node walk (reads `a0`..`a3`, `t0`..`t2`, `f12`): a scripted 64-bit `v0`.
    fn body_node(c: &mut Cpu) {
        journal(c, 4, 4, 3, true);
        let n = next(c, CNT_NODE);
        let v = c.bus.read64(NODE_ANS + 8 * n);
        answer(c, v)
    }

    // The leaf offset computation (reads `a0`): a scripted word; it clobbers `f12` (the caller
    // restores it) and may point the tree at another leaf (the caller reads the leaf again for
    // its store).
    fn body_offset(c: &mut Cpu) {
        journal(c, 5, 1, 0, false);
        let n = next(c, CNT_OFFSET);
        let v = c.bus.read32(OFF_ANS + 8 * n);
        let mode = c.bus.read32(OFF_ANS + 8 * n + 4);
        c.f[12] ^= 0x5555_5555;
        if mode & 1 != 0 {
            c.bus.write32(TREE + TREE_LEAF, LEAF_B);
        }
        answer(c, sx(v))
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    $body(c)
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
        fake_test body_test s10 OVERRIDE_0032B620 f_0032b620__generated;
        fake_uv body_uv s10 OVERRIDE_0032B6A8 f_0032b6a8__generated;
        fake_reset body_reset s10 OVERRIDE_0032C540 f_0032c540__generated;
        fake_node body_node s10 OVERRIDE_0032CDB0 f_0032cdb0__generated;
        fake_offset body_offset s11 OVERRIDE_0032DF28 f_0032df28__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.sdata` floats), the fakes armed,
    // the counters cleared, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        run_mapped(typed, entry, fakes::kernel_map, fix)
    }

    /// [`run`] with a map of the old body's calls.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                if entry == 0x0032_b6e0 {
                    // The two branches use separate pools for the same tests.
                    crate::difftest::put_words(
                        c,
                        0x004a_0330,
                        &[
                            (1.0f32 / 3.).to_bits(),
                            (1.0f32 / 6.).to_bits(),
                            (1.0f32 / 9.).to_bits(),
                            (1.0f32 / 18.).to_bits(),
                            UNSET.0,
                            DEGENERATE.0,
                            DEGENERATE.0,
                            FACING_LIMIT.0,
                        ],
                    );
                    crate::difftest::put_words(
                        c,
                        0x004a_0354,
                        &[
                            DEGENERATE.0,
                            FACING_LIMIT.0,
                            UNSET.0,
                            DEGENERATE.0,
                            FACING_LIMIT.0,
                        ],
                    );
                }
                arm(c);
                for cell in [CNT, CNT_TEST, CNT_UV, CNT_NODE, CNT_OFFSET] {
                    c.bus.write32(cell, 0);
                }
                fix(c, &mut r);
            },
            map,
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

    wrapped_v0!(new_entry, a_ai_fwd_diff_cache_collide_entry);
    wrapped_v0!(new_ctor, a_sphere_tree_ctor);
    wrapped_v0!(new_sphere, a_sphere_tree_collide_sphere);
    wrapped_f0!(new_radius, a_sphere_tree_get_half_leaf_radius);

    // --- AIFwdDiffCache_CollideEntry. ----------------------------------------------------------------

    // The ten vertex rows of the patch (columns 4.0 apart in x, rows in z, y a small noise); one
    // seed in six has two rows identical (the cells between them have a zero normal) and one in six
    // two rows within 0.01 (a normal tiny enough for `1 / |n|` above 10).
    fn build_vertices(c: &mut Cpu, r: &mut Rng) {
        let mut verts = [[[0f32; 4]; 10]; 10];
        for (row, line) in verts.iter_mut().enumerate() {
            for (col, p) in line.iter_mut().enumerate() {
                *p = [
                    col as f32 * 4.0 + rnd(r, -1.0, 1.0),
                    rnd(r, -2.0, 2.0),
                    row as f32 * 4.0 + rnd(r, -1.0, 1.0),
                    pick(r, &[1.0, 0.0, 3.5]),
                ];
            }
        }
        let k = (r.next_u32() % 9) as usize;
        match r.next_u32() % 6 {
            0 => verts[k + 1] = verts[k],
            1 => {
                let from = verts[k];
                for (p, q) in verts[k + 1].iter_mut().zip(from) {
                    *p = [
                        q[0] + rnd(r, -0.01, 0.01),
                        q[1] + rnd(r, -0.01, 0.01),
                        q[2] + rnd(r, -0.01, 0.01),
                        q[3],
                    ];
                }
            }
            _ => {}
        }
        for (row, line) in verts.iter().enumerate() {
            for (col, p) in line.iter().enumerate() {
                let at = PATCH + PATCH_VERTS + row as u32 * VERT_ROW + col as u32 * 16;
                put_v(c, at, *p);
            }
        }
    }

    // A cell (row `i`, column `j`, `span` units wide): each normal not computed yet (about three in
    // four), a stored one, or the degenerate mark; the box not computed yet (one in two), a stored
    // one around the cell or a random one (the overlap tests then run on it).
    fn build_cell(c: &mut Cpu, r: &mut Rng, cell: u32, i: u32, j: u32, span: f32) {
        for at in [CELL_N0, CELL_N1] {
            match r.next_u32() % 8 {
                0 => c.bus.write32(cell + at, DEGENERATE.0),
                1 | 2 => put_v(
                    c,
                    cell + at,
                    [rnd(r, -1.0, 1.0), rnd(r, -1.0, 1.0), rnd(r, -1.0, 1.0), 0.0],
                ),
                _ => c.bus.write32(cell + at, UNSET.0),
            }
        }
        match r.next_u32() % 4 {
            0 => {
                let lo = [
                    span * j as f32 - 1.0 + rnd(r, -1.0, 1.0),
                    -3.0,
                    span * i as f32 - 1.0 + rnd(r, -1.0, 1.0),
                    1.0,
                ];
                put_v(c, cell + CELL_LO, lo);
                let hi = [lo[0] + span + 2.0, 3.0, lo[2] + span + 2.0, 1.0];
                put_v(c, cell + CELL_HI, hi);
            }
            1 => {
                let lo = [
                    rnd(r, -10.0, 40.0),
                    rnd(r, -5.0, 5.0),
                    rnd(r, -10.0, 40.0),
                    1.0,
                ];
                put_v(c, cell + CELL_LO, lo);
                let hi = [
                    lo[0] + rnd(r, 0.0, 14.0),
                    lo[1] + rnd(r, 0.0, 6.0),
                    lo[2] + rnd(r, 0.0, 14.0),
                    1.0,
                ];
                put_v(c, cell + CELL_HI, hi);
            }
            _ => c.bus.write32(cell + CELL_LO, UNSET.0),
        }
    }

    fn build_patch(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, PATCH, 0x800);
        build_vertices(c, r);
        for (base, n, span) in [(PATCH_COARSE, 3u32, 12.0f32), (PATCH_FINE, 9, 4.0)] {
            for i in 0..n {
                for j in 0..n {
                    build_cell(c, r, PATCH + base + (i * n + j) * CELL_SIZE, i, j, span);
                }
            }
        }
    }

    // The volume: a kind (0 the coarse grid, 2 refines the UVs), the facing flag (off, on) with a
    // direction that passes the limit against the grid's `-y` normals, fails it or is random, and a
    // box over the grid (one in eight far away: no overlap anywhere; `wide`: a box that covers it).
    fn build_volume(c: &mut Cpu, r: &mut Rng, wide: bool) -> u32 {
        fill(c, r, VOL, 0x40);
        let kind = pick(r, &[0, 0, 1, 2, 2, 3]);
        c.bus.write32(VOL + VOL_KIND, kind);
        c.bus.write32(VOL + VOL_FACING, pick(r, &[0, 1, 1, 7, 0]));
        let dir = match r.next_u32() % 4 {
            0 => [0.0, -1.0, 0.0, 0.0],
            1 => [0.0, 1.0, 0.0, 0.0],
            _ => [rnd(r, -1.0, 1.0), rnd(r, -1.0, 1.0), rnd(r, -1.0, 1.0), 0.0],
        };
        put_v(c, VOL + VOL_DIR, dir);
        let far = r.next_u32() % 8 == 0 && !wide;
        let (ctr, half) = if wide {
            ([18.0, 0.0, 18.0], [30.0, 10.0, 30.0])
        } else {
            (
                [
                    if far { 100.0 } else { rnd(r, 0.0, 36.0) },
                    rnd(r, -2.0, 2.0),
                    rnd(r, 0.0, 36.0),
                ],
                [rnd(r, 0.5, 8.0), rnd(r, 1.0, 6.0), rnd(r, 0.5, 8.0)],
            )
        };
        put_v(
            c,
            VOL + VOL_BOX_MAX,
            [ctr[0] + half[0], ctr[1] + half[1], ctr[2] + half[2], 1.0],
        );
        put_v(
            c,
            VOL + VOL_BOX_MIN,
            [ctr[0] - half[0], ctr[1] - half[1], ctr[2] - half[2], 1.0],
        );
        c.bus.write32(VOL + VOL_VTABLE, VT_A);
        kind
    }

    // Two vtables with the test and UV slots at random small deltas (the second is the one the
    // test fake switches the volume to): the calls must use the slot of the moment.
    fn build_vtables(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, VT_A, 0x80);
        for vt in [VT_A, VT_B] {
            for (slot, f) in [(VT_TEST, TEST_FN), (VT_UV, UV_FN)] {
                let delta = (r.next_u32() % 32) as i32 * 4 - 64;
                c.bus.write16(vt + slot, delta as u16);
                c.bus.write32(vt + slot + 4, f);
            }
        }
    }

    // The hint: none, one for this object and kind (every cell, either triangle), one for another
    // object, one for another kind, or noise.
    fn build_cache(c: &mut Cpu, r: &mut Rng, obj: u32, kind: u32) -> u64 {
        fill(c, r, CACHE, 8);
        let mode = r.next_u32() % 8;
        if mode == 0 {
            return 0;
        }
        let n = if kind == 0 { 3 } else { 9 };
        let (key, k) = match mode {
            5 => (obj ^ 0x100, kind),
            6 => (obj, kind + 1),
            7 => (r.next_u32(), r.next_u32()),
            _ => (obj, kind),
        };
        c.bus.write32(CACHE + CACHE_KEY, key);
        c.bus.write16(CACHE + CACHE_ROW, (r.next_u32() % n) as u16);
        c.bus.write16(CACHE + CACHE_COL, (r.next_u32() % n) as u16);
        c.bus
            .write32(CACHE + CACHE_FIRST, pick(r, &[0, 1, 1, 0x8000_0000]));
        c.bus.write32(CACHE + CACHE_KIND, k);
        CACHE as u64
    }

    // The scripts: test answers (`hit` in eight a hit, as 1, as a high word only or as random 64
    // bits, the others 0 so the scan goes on) with effects (none, a new kind, the other vtable,
    // both, the hint's cell index), and UV rewrites (none, `s`, `t`, both).
    fn build_scripts(c: &mut Cpu, r: &mut Rng, hit: u32) {
        for i in 0..16u32 {
            let ans = if r.next_u32() % 8 >= hit {
                0
            } else {
                match r.next_u32() % 3 {
                    0 => 1,
                    1 => 1 << 32,
                    _ => word64(r) | 1,
                }
            };
            c.bus.write64(TEST_ANS + 8 * i, ans);
            let mode = pick(r, &[0, 0, 0, 0, 1, 2, 3, 4, 4]);
            c.bus.write32(TEST_MUT + 8 * i, mode);
            let value = pick(r, &[0, 1, 2, 3, 0x0001_0002, 0x0002_0001]);
            c.bus.write32(TEST_MUT + 8 * i + 4, value);
            let mode = pick(r, &[0, 0, 1, 2, 3]);
            c.bus.write32(UV_MUT + 16 * i, mode);
            let s = r.f32(100.0);
            let t = r.f32(100.0);
            c.bus.write32(UV_MUT + 16 * i + 4, s);
            c.bus.write32(UV_MUT + 16 * i + 8, t);
        }
    }

    // One fixture of the cell scan. `alias` 0: separate objects. 1..=4: outputs that overlap
    // inputs the old body reads after storing them (the box covers the grid and most tests hit,
    // so the hint is written): 1 the UV answer's words over the hint's key and cell, 2 over its
    // triangle flag and kind, 3 its `t` over the volume's kind (the hint then copies the kind it
    // reads after the UV store), 4 the hint inside the volume (key = kind word, cell index,
    // facing flag = triangle flag, kind), so the hint's own stores change the volume's kind and
    // facing flag that are read again. The word registers have noise in their upper halves on one
    // seed in four where the old body keeps only the low word (`a0`..`a2`, `t2`: addresses and
    // stored words), the hint pointer too (an address; only the zero test is on all 64 bits, and
    // its "high word only" case reads and writes the hint at address 0).
    fn entry_fixture(c: &mut Cpu, r: &mut Rng, alias: u32) {
        fill(c, r, UV_OUT, 8);
        let kind = build_volume(c, r, alias != 0);
        build_vtables(c, r);
        build_patch(c, r);
        build_scripts(c, r, if alias != 0 { 5 } else { 3 });
        let mut obj = r.next_u32();
        let mut cache = build_cache(c, r, obj, kind);
        let mut uv_out = UV_OUT;
        match alias {
            1 => uv_out = CACHE,
            2 => uv_out = CACHE + 8,
            3 => uv_out = VOL - 4,
            4 => {
                obj = kind;
                let row = r.next_u32() % 3;
                let col = r.next_u32() % 3;
                c.bus.write32(VOL + 4, row | (col << 16));
                c.bus.write32(VOL + 0xc, kind);
                cache = VOL as u64;
            }
            _ => {}
        }
        let ext = if r.next_u32() % 2 == 0 {
            [word64(r), word64(r), word64(r)]
        } else {
            [sx(r.next_u32()), sx(OPAQUE), r.next_u32() as u64]
        };
        let cache = if cache == 0 {
            [0, 0, 0, 1 << 32][r.next_u32() as usize % 4]
        } else {
            cache | high(r)
        };
        let regs = [
            VOL as u64 | high(r),
            obj as u64 | high(r),
            PATCH as u64 | high(r),
            ext[0],
            ext[1],
            ext[2],
            uv_out as u64 | high(r),
            cache,
        ];
        call_args(c, regs);
    }

    // Branches: the hint absent (zero, or nonzero in the upper half only: it is a hint at address
    // 0), for another object, for another kind (the scan then goes on without clearing it) or for
    // this one (its cell: the box not computed yet or stored; the first triangle or the second; the
    // normal not computed yet, stored, or degenerate; the facing check off, passed or failed; the
    // test missing, which clears the hint and goes on to the scan, or hitting, which leaves it; the
    // test rewriting the hint's cell index before the UV is made from it); the scan on both grids
    // (every overlap axis and side failing in turn, normals computed, stored and degenerate, the
    // facing check off, passed and failed, the test answering 0 on one or both triangles of a cell
    // or a hit on either, kind 2 refining the UVs and the refine rewriting them; no hit answers
    // 0); the hint remembered after a hit (and not when there is none), with the kind as the test
    // fake left it; the test fake switching the volume's vtable between the two triangles of a
    // cell and before the refine; the extended arguments as full noncanonical 64-bit words; a hit
    // answered by the high word alone; the upper halves of the address registers random.
    #[test]
    fn ai_fwd_diff_cache_collide_entry_boundary() {
        run(new_entry, 0x0032_b6e0, &|c, r| entry_fixture(c, r, 0));
    }

    // The overlapping outputs and inputs of the same function (`entry_fixture` 1..=4): the stores
    // go in the old body's order and the reads that follow them see the stored words.
    #[test]
    fn ai_fwd_diff_cache_collide_entry_alias_boundary() {
        run(new_entry, 0x0032_b6e0, &|c, r| {
            let alias = 1 + r.next_u32() % 4;
            entry_fixture(c, r, alias)
        });
    }

    /// The segment test's outputs in the direct-call fixture: the hit point (`a3` of the triangle
    /// intersection the port calls), then the normal and the time.
    const SEG_HIT: u32 = OPAQUE + 0x100;
    /// `VU0_TriangleIntersect` (the same address as the stand-in UV refine target, `UV_FN`).
    const VU0_TRIANGLE_INTERSECT: u32 = 0x0032_b6a8;

    /// The old body's virtual call of `CollSegment_CollideTriangle` (the typed side calls its
    /// value core as a Rust function) and the triangle intersection that port makes by address
    /// (told from the UV refine by its `a3`, the hit output): not compared.
    fn direct_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let target = r[0] as u32;
        if target == COLL_SEGMENT_COLLIDE_TRIANGLE
            || (target == VU0_TRIANGLE_INTERSECT && r[4] as u32 == SEG_HIT)
        {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    // The direct call of `CollSegment_CollideTriangle`'s value core (the vtable's test slot holds
    // 0x32e4d0, `this` = the volume, the outputs in the opaque area) against the old body, which
    // calls the real port through the slot table (the real triangle test; every fake answers
    // with the real body): the same stores and answers. The tree test (0x32a1c0) has no entry
    // fixture here: its value core is tested against the old body in `riderspheretree_5`.
    #[test]
    fn collide_entry_direct_segment_test_boundary() {
        run_mapped(new_entry, 0x0032_b6e0, direct_map, &|c, r| {
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .hw
                .vu0
                .fallback = Some(ssx3_ps2::vu::vu0lib::run);
            c.bus.write32(GATE, 0);
            entry_fixture(c, r, 0);
            for vt in [VT_A, VT_B] {
                c.bus.write16(vt + VT_TEST, 0);
                c.bus
                    .write32(vt + VT_TEST + 4, COLL_SEGMENT_COLLIDE_TRIANGLE);
            }
            c.g[A3][0] = sx(SEG_HIT);
            c.g[T0][0] = sx(SEG_HIT + 0x10);
            c.g[T1][0] = sx(SEG_HIT + 0x20);
        });
    }

    // --- SphereTree_ctor. ----------------------------------------------------------------------------

    // The tree with a leaf set and noise around it; the reset is a fake (it records its `a0`).
    // Branches: none (straight line); the leaf word cleared whatever it was, the tree answered with
    // all 64 bits of `a0` (upper half random on one seed in four, also given to the reset).
    #[test]
    fn sphere_tree_ctor_boundary() {
        run(new_ctor, 0x0032_c508, &|c, r| {
            fill(c, r, TREE - 0x100, 0x80);
            let tree = TREE + 0x10 * (r.next_u32() % 4);
            let leaf = pick(r, &[LEAF_A, 0, u32::MAX, 0x8000_0000]);
            c.bus.write32(tree + TREE_LEAF, leaf);
            c.g[A0][0] = tree as u64 | high(r);
        });
    }

    // --- SphereTree_ResetTransform. ------------------------------------------------------------------

    // Branches: none (a straight-line leaf). The source quadwords are random. The tree is at one
    // of the addresses where its stores overlap what the old body reads later, in the old body's
    // order: the copy feeding itself (`+0x10`: the first node runs through all), the copy
    // writing behind its source (`-0x10`), the copy overwriting the root source before it is read
    // (the tree on it, or four nodes below it), the `+0x90` scale store landing on the root source
    // after it is read; else at four addresses with noise around it. The upper half of `a0` is set
    // on half of the seeds, whatever the address (the address is the low word).
    #[test]
    fn sphere_tree_reset_transform_boundary() {
        fakes::boundary_mapped(
            a_sphere_tree_reset_transform,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0032_c540;
                let mut r = fakes::machine(c, seed, SALT ^ 0x32c540, 0);
                fill(c, &mut r, UNIT_NODES - 0x100, 0x80);
                fill(c, &mut r, ROOT_NODE_INIT - 0x100, 0x80);
                fill(c, &mut r, TREE - 0x100, 0x80);
                let tree = match (seed / 2) % 8 {
                    0 => UNIT_NODES + 0x10,
                    1 => UNIT_NODES - 0x10,
                    2 => ROOT_NODE_INIT,
                    3 => ROOT_NODE_INIT - 0x40,
                    4 => ROOT_NODE_INIT - 0x90,
                    _ => TREE + 0x10 * (r.next_u32() % 4),
                };
                let upper = if seed % 2 == 1 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = upper | tree as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SphereTree_GetHalfLeafRadius. -----------------------------------------------------------------

    // Branches: none (a straight-line leaf). The scale and the table entries are edge floats (zero,
    // denormals, exponent 255, ones, small integers: the two products truncate and flush as the
    // FPU does), the index 0..7 or minus one or two (the 32-bit product wraps), the upper half of
    // `a0` set on half of the seeds.
    #[test]
    fn sphere_tree_get_half_leaf_radius_boundary() {
        fakes::boundary_mapped(
            new_radius,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0032_c5a8;
                let mut r = fakes::machine(c, seed, SALT ^ 0x32c5a8, 0);
                fill(c, &mut r, TREE - 0x100, 0x180);
                for i in 0..24 {
                    let v = r.edge_f32();
                    c.bus.write32(RADII + 4 * i, v);
                }
                let v = r.edge_f32();
                c.bus.write32(TREE + TREE_SCALE, v);
                c.bus.write32(TREE + TREE_LEAF, LEAF_A);
                let small = r.next_u32() % 8;
                let index = pick(&mut r, &[small, small, small, 0xffff_ffff, 0xffff_fffe]);
                c.bus.write32(LEAF_A + LEAF_INDEX, index);
                c.bus.write32(LEAF_A + LEAF_RADII, RADII);
                let upper = if seed % 2 == 1 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[A0][0] = upper | TREE as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SphereTree_CollideSphere. -----------------------------------------------------------------------

    // Branches: the leaf's offset flag clear (the walk only) or set (the offset computation first,
    // its answer stored into the leaf the tree points at afterwards: the fake may switch the tree to
    // another leaf; `f12` clobbered by the fake and set again for the walk); the walk answering 0, a
    // word, a high word only, minus one or random 64 bits (all of `v0` is the result); an edge
    // float; `a0`..`a3` with random upper halves on one seed in four (the tree, the sphere and the
    // two extra words go on to the callees as whole registers: the journal holds all 64 bits of
    // `a0`..`a3` and `t0`..`t2`); one seed in eight with the leaf lying on the tree so that its
    // offset word is the tree's own leaf pointer (the store lands there before the walk).
    #[test]
    fn sphere_tree_collide_sphere_boundary() {
        run(new_sphere, 0x0032_c898, &|c, r| {
            fill(c, r, TREE - 0x100, 0x180);
            fill(c, r, LEAF_A, 0x80);
            let leaf = if r.next_u32() % 8 == 0 {
                TREE + TREE_LEAF - LEAF_OFFSET
            } else {
                LEAF_A
            };
            c.bus.write32(TREE + TREE_LEAF, leaf);
            let odd = r.next_u32() | 1;
            let stale = pick(r, &[0, 1, 0x8000_0000, odd]);
            c.bus.write32(leaf + LEAF_STALE, stale);
            let other = r.next_u32();
            c.bus.write32(LEAF_B + LEAF_STALE, other);
            for i in 0..16u32 {
                let word = r.next_u32();
                let v = pick(r, &[0, 1, 0x8000_0000, 0xffff_ffff, word]);
                c.bus.write32(OFF_ANS + 8 * i, v);
                let mode = pick(r, &[0, 1, 0]);
                c.bus.write32(OFF_ANS + 8 * i + 4, mode);
                let ans = match r.next_u32() % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 1 << 32,
                    3 => u64::MAX,
                    4 => sx(r.next_u32()),
                    _ => word64(r),
                };
                c.bus.write64(NODE_ANS + 8 * i, ans);
            }
            c.f[12] = r.edge_f32();
            let pointer = |r: &mut Rng| (OPAQUE + 0x10 * (r.next_u32() % 64)) as u64 | high(r);
            c.g[A0][0] = TREE as u64 | high(r);
            c.g[A1][0] = pointer(r);
            c.g[A2][0] = pointer(r);
            c.g[A3][0] = pointer(r);
        });
    }
}
