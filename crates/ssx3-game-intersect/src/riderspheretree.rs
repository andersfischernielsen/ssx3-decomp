//! `riderspheretree`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-1`): the rider sphere tree (`RiderSphereTree`) and the
//! triangle segment test that goes with it.
//!
//! The tree is a typed `RiderSphereTree` (`ssx3_game_base::race`): `bone_poses` the type word,
//! `bound_cen` / `bound_rad` the centre and radius, `bound_bone` the user word, `sph_mask` the
//! mask of live spheres (all ones after `Init`, zero for a leaf), `list_len` the sphere count and
//! `sph_list` the 20 spheres (position, radius, id). A count over 20 reaches words past the
//! declared struct: those spheres stay raw (`child` and the `CHILD_*` offsets). The caller's
//! arrays and output buffers are raw guest words, read through `peek_at` and written through
//! `lend_at`.
//!
//! `RiderSphereTree_dtor` still calls the register-level `__builtin_delete` by address.
//! `VU0_TriangleIntersect` no longer runs the VU0 microprogram at `0x6e0`: it is the same
//! arithmetic on typed lanes (`triangle_hit`, from the hand-written routine of `ssx3-vu` that
//! is verified against the translated microcode), tested against that routine.
//!
//! Floats: the FPU compares and sums go through [`FpuF32`], the VU0 macro code (vector add,
//! subtract, scale, the four-lane dot product, its reciprocal square root, the cross products
//! and the divide) through [`VuF32`] in the old instruction order, as the camera and AI crates
//! do.
//!
//! Guest-visible order is the old bodies' order, because the output buffers, the position and
//! radius arrays and the trees may overlap (and `lq` / `sq` ignore the low four address bits,
//! so an unaligned tree overlaps its own fields): the counts are tested as the whole 64-bit
//! register (`Init`, `SetSpheres`: the loop runs at least once when the register is positive,
//! then ends when the index reaches the stored word, as the old do-while), the box of
//! `GetBounds` lives in its output buffers (stored first, the mask and count read after, every
//! compare reads the corner back, the sphere is read again for the upper corner, the mask and
//! count are read again each pass), `SetSpheres` reads the count back after every sphere, and
//! `Intersect` reads the hit sphere again after the store to `push`. `dtor` hands the callee
//! the whole `a0` and the caller's `a2`, `a3`.
//!
//! Not reproduced on purpose: the cycle charges; the stack frames (the old bodies staged
//! vectors on the stack, below the caller's `sp`: no object a caller passes lives there);
//! event delivery at the loop back-edges; the VU0 registers, accumulator, Q/I and flag
//! leftovers (every VU0 use after the four calls of `VU0_TriangleIntersect`, all in
//! `RiderSphereTree_CollideTriangle`, loads or writes its registers first); the caller-saved
//! scratch registers (`v0` of the `void` functions, the temporaries, `a0` and the FPU
//! registers `Intersect` leaves); the count re-reads of `Init` and `Intersect` (no store of
//! theirs can reach the count: `Init` stores at `+0x40 + 0x20 i`, `+0x44 + 0x20 i`, never
//! within a word of `+0x2c`; `Intersect` stores nothing before the hit), and the re-reads of
//! `Intersect`'s inputs before its hit (no guest store in between).

use crate::abi::{arg64, ret, set_ret};
use crate::call::Unwound;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
#[cfg(test)]
use ssx3_game_base::abi::farg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::ps2f::{floats, lanes};
use ssx3_game_base::race::{read_sphere_tree, with_sphere_tree};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w) and the three the triangle test uses.
pub(crate) type V4 = [VuF32; 4];
type V3 = [VuF32; 3];

// --- Guest functions still called by address. ------------------------------------------------

/// `__builtin_delete(ptr, flags)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Spheres past the declared 20. -------------------------------------------------------------

/// The spheres the typed struct declares.
const SPHERE_SLOTS: u32 = 20;
/// The first sphere, and the size of one (the spheres past `SPHERE_SLOTS`, raw).
const CHILDREN: u32 = 0x30;
const CHILD_STRIDE: u32 = 0x20;
const CHILD_POS: u32 = 0x00;
const CHILD_RADIUS: u32 = 0x10;
const CHILD_ID: u32 = 0x14;

/// `GetBounds` starts the box at the executable's `.lit4` words at `gp - 0x2de8` (+1e10, the
/// minimum) and `gp - 0x2de4` (-1e10, the maximum).
const LARGE_LIT: u32 = 0x2de8;
const NEG_LARGE_LIT: u32 = 0x2de4;
/// `|determinant| > 1e-10` (the `I` register of the microprogram at `0x6e0`).
const DET_EPSILON: u32 = 0x2edb_e6ff;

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

/// An FPU value as a VU lane and back (the bits move through `mfc1` / `qmtc2`, `qmfc2` /
/// `mtc1`).
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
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

fn rd3(c: &mut Cpu, a: u32) -> V3 {
    let q = rdq(c, a);
    [q[0], q[1], q[2]]
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` / `vmulq.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The address of sphere `i`.
fn child(tree: u32, i: u32) -> u32 {
    tree.wrapping_add(CHILDREN)
        .wrapping_add(i.wrapping_mul(CHILD_STRIDE))
}

/// A raw word the caller owns (an array or a pointer it passed), read through `peek_at`.
fn peek32(c: &mut Cpu, a: u32) -> u32 {
    c.peek_at(&[a], |c| rd32(c, a))
}

fn peekq(c: &mut Cpu, a: u32) -> V4 {
    c.peek_at(&[a], |c| rdq(c, a))
}

/// The sphere's typed slot, if it is one of the declared 20.
fn slot(i: u32) -> Option<usize> {
    (i < SPHERE_SLOTS).then_some(i as usize)
}

fn tree_mask(c: &mut Cpu, tree: u32) -> u32 {
    read_sphere_tree(c, tree, |t| t.sph_mask)
}

fn tree_count(c: &mut Cpu, tree: u32) -> i32 {
    read_sphere_tree(c, tree, |t| t.list_len)
}

fn sphere_pos(c: &mut Cpu, tree: u32, i: u32) -> V4 {
    match slot(i) {
        Some(s) => lanes(read_sphere_tree(c, tree, |t| t.sph_list[s].cen)),
        None => rdq(c, child(tree, i).wrapping_add(CHILD_POS)),
    }
}

fn sphere_radius(c: &mut Cpu, tree: u32, i: u32) -> FpuF32 {
    match slot(i) {
        Some(s) => FpuF32(read_sphere_tree(c, tree, |t| t.sph_list[s].rad.to_bits())),
        None => rdf(c, child(tree, i).wrapping_add(CHILD_RADIUS)),
    }
}

/// Sphere `i`'s position and radius.
fn sphere(c: &mut Cpu, tree: u32, i: u32) -> (V4, FpuF32) {
    match slot(i) {
        Some(s) => {
            let (p, r) = read_sphere_tree(c, tree, |t| (t.sph_list[s].cen, t.sph_list[s].rad));
            (lanes(p), FpuF32(r.to_bits()))
        }
        None => (sphere_pos(c, tree, i), sphere_radius(c, tree, i)),
    }
}

fn set_sphere_id(c: &mut Cpu, tree: u32, i: u32, id: u32) {
    match slot(i) {
        Some(s) => with_sphere_tree(c, tree, |t| t.sph_list[s].bone = id as i32),
        None => wr32(c, child(tree, i).wrapping_add(CHILD_ID), id),
    }
}

fn set_sphere_radius(c: &mut Cpu, tree: u32, i: u32, bits: u32) {
    match slot(i) {
        Some(s) => with_sphere_tree(c, tree, |t| t.sph_list[s].rad = f32::from_bits(bits)),
        None => wr32(c, child(tree, i).wrapping_add(CHILD_RADIUS), bits),
    }
}

fn set_sphere_pos(c: &mut Cpu, tree: u32, i: u32, p: V4) {
    match slot(i) {
        Some(s) => with_sphere_tree(c, tree, |t| t.sph_list[s].cen = floats(p)),
        None => wrq(c, child(tree, i).wrapping_add(CHILD_POS), p),
    }
}

// --- RiderSphereTree_dtor. ---------------------------------------------------------------------

/// `RiderSphereTree::~RiderSphereTree(flags)`: the tree owns nothing; bit 0 of `flags` asks for
/// the memory to be freed. `this`, `flags`, `a2` and `a3` are `a0..a3` as the caller left them:
/// the old body hands `__builtin_delete` the whole of `a0`, `a2` and `a3` unchanged, and `a1`
/// masked to bit 0.
fn rider_sphere_tree_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    let free = flags & 1;
    if free != 0 {
        icall(c, BUILTIN_DELETE, &Args::whole(&[this, free, a2, a3]))?;
    } else {
        c.g[A1][0] = free;
    }
    Ok(())
}

// --- RiderSphereTree_Init. ---------------------------------------------------------------------

/// `Init(type, count, ids, radii, user, radius)`: the count, the mask of live spheres (all), the
/// id and radius of each sphere, then the user word, the type and the radius of the tree.
///
/// `count` is the whole `a2` register: the old body stores its low word, but tests all 64 bits
/// for `<= 0` before the loop (a do-while, so one sphere at least), which then runs while the
/// index is below the stored word. The old body read that word back after every sphere; the
/// stores of the loop (`+0x40 + 0x20 i`, `+0x44 + 0x20 i`) are never within a word of `+0x2c`,
/// so the read is not repeated.
#[allow(clippy::too_many_arguments)]
fn rider_sphere_tree_init(
    c: &mut Cpu,
    this: u32,
    kind: u32,
    count: i64,
    ids: u32,
    radii: u32,
    user: u32,
    radius: FpuF32,
) {
    with_sphere_tree(c, this, |t| {
        t.list_len = count as i32;
        t.sph_mask = u32::MAX;
    });
    if count > 0 {
        let stored = count as i32;
        let mut i = 0u32;
        loop {
            let id = peek32(c, ids.wrapping_add(4u32.wrapping_mul(i)));
            set_sphere_id(c, this, i, id);
            let r = peek32(c, radii.wrapping_add(4u32.wrapping_mul(i)));
            set_sphere_radius(c, this, i, r);
            i = i.wrapping_add(1);
            if (i as i32) >= stored {
                break;
            }
        }
    }
    with_sphere_tree(c, this, |t| {
        t.bound_bone = user as i32;
        t.bone_poses = kind;
        t.bound_rad = f32::from_bits(radius.0);
    });
}

// --- RiderSphereTree_SetSpheres. ---------------------------------------------------------------

/// `SetSpheres(count, positions, radii, center, radius)`: the count, each sphere's position
/// quadword and radius, then the tree's centre and radius.
///
/// As `Init`, `count` is the whole register, and the loop is a do-while. The count word is read
/// back after every sphere: the position store is a quadword (the low four address bits are
/// ignored), so a tree that is not 16-byte aligned has the first sphere's position over its own
/// count. The centre is read through its pointer after the loop (the pointer is a bone's word
/// for a register-level caller); [`rider_sphere_tree_set_spheres_value`] takes it by value.
fn rider_sphere_tree_set_spheres(
    c: &mut Cpu,
    this: u32,
    count: i64,
    pos: u32,
    radii: u32,
    center: u32,
    radius: FpuF32,
) {
    set_spheres(c, this, count, pos, radii, radius, |c| peekq(c, center));
}

/// [`rider_sphere_tree_set_spheres`] with the tree's centre by value (a typed caller holds the
/// centre as a value and no longer lends the guest word it came from). The centre is the
/// quadword the old body read at the end, `[x, y, z, w]`; `count` is the C `int` (the register a
/// compiled caller passes is its sign extension).
pub fn rider_sphere_tree_set_spheres_value(
    c: &mut Cpu,
    this: u32,
    count: i32,
    pos: u32,
    radii: u32,
    center: [f32; 4],
    radius: FpuF32,
) {
    set_spheres(c, this, count.into(), pos, radii, radius, |_| lanes(center));
}

fn set_spheres(
    c: &mut Cpu,
    this: u32,
    count: i64,
    pos: u32,
    radii: u32,
    radius: FpuF32,
    center: impl FnOnce(&mut Cpu) -> V4,
) {
    with_sphere_tree(c, this, |t| t.list_len = count as i32);
    if count > 0 {
        let mut i = 0u32;
        loop {
            let q = peekq(c, pos.wrapping_add(16u32.wrapping_mul(i)));
            set_sphere_pos(c, this, i, q);
            let r = peek32(c, radii.wrapping_add(4u32.wrapping_mul(i)));
            set_sphere_radius(c, this, i, r);
            let stored = tree_count(c, this);
            i = i.wrapping_add(1);
            if (i as i32) >= stored {
                break;
            }
        }
    }
    let q = center(c);
    with_sphere_tree(c, this, |t| {
        t.bound_rad = f32::from_bits(radius.0);
        t.bound_cen = floats(q);
    });
}

// --- RiderSphereTree_GetBounds. ----------------------------------------------------------------

/// `GetBounds(min, max)`: the box (quadwords, `w` = 1) around the live spheres, each grown by its
/// radius; a leaf (mask 0) is the tree's own sphere, `w` of the radius vector 0.
///
/// The box is built in the output buffers, in the old order (the buffers may overlap the tree
/// or its spheres): both start at +-1e10 before the mask is read, every compare reads the
/// corner lane back, the sphere's position is read again for the upper corner (after the lower
/// corner's stores), and the mask and count are read again for every sphere.
fn rider_sphere_tree_get_bounds(c: &mut Cpu, tree: u32, mn: u32, mx: u32) {
    let gp = c.g[GP][0] as u32;
    let large = rd32(c, gp.wrapping_sub(LARGE_LIT));
    let neg_large = rd32(c, gp.wrapping_sub(NEG_LARGE_LIT));
    let one = VuF32::ONE;
    // The two output boxes are the caller's raw words.
    c.lend_at(&[mn, mx], |c| {
        wrq(c, mn, [VuF32(large), VuF32(large), VuF32(large), one]);
        wrq(
            c,
            mx,
            [VuF32(neg_large), VuF32(neg_large), VuF32(neg_large), one],
        );
        if tree_mask(c, tree) == 0 {
            let radius =
                |c: &mut Cpu| vu(FpuF32(read_sphere_tree(c, tree, |t| t.bound_rad.to_bits())));
            let center = |c: &mut Cpu| lanes(read_sphere_tree(c, tree, |t| t.bound_cen));
            let rad = radius(c);
            let r = [rad, rad, rad, VuF32::ZERO];
            let cen = center(c);
            wrq(c, mn, vsub(cen, r));
            let rad = radius(c);
            let r = [rad, rad, rad, VuF32::ZERO];
            let cen = center(c);
            wrq(c, mx, vadd(cen, r));
            return;
        }
        let mut count = tree_count(c, tree);
        if count <= 0 {
            return;
        }
        let mut i = 0u32;
        loop {
            if tree_mask(c, tree) & (1u32 << (i & 31)) != 0 {
                let rad = vu(sphere_radius(c, tree, i));
                let r = [rad, rad, rad, one];
                let below = vsub(sphere_pos(c, tree, i), r);
                for (l, lane) in below.iter().take(3).enumerate() {
                    let at = mn.wrapping_add(4 * l as u32);
                    if fp(*lane).lt(rdf(c, at)) {
                        wrf(c, at, fp(*lane));
                    }
                }
                let above = vadd(sphere_pos(c, tree, i), r);
                for (l, lane) in above.iter().take(3).enumerate() {
                    let at = mx.wrapping_add(4 * l as u32);
                    if rdf(c, at).lt(fp(*lane)) {
                        wrf(c, at, fp(*lane));
                    }
                }
            }
            count = tree_count(c, tree);
            i = i.wrapping_add(1);
            if (i as i32) >= count {
                break;
            }
        }
    });
}

// --- RiderSphereTree_Intersect. ----------------------------------------------------------------

/// Two spheres: the difference of the centres (four lanes, `w` counts), the sum of the radii,
/// and whether the squared sum is less than the squared distance (apart).
struct Probe {
    apart: bool,
    diff: V4,
    sum: FpuF32,
    dist2: FpuF32,
}

fn probe(c1: V4, r1: FpuF32, c2: V4, r2: FpuF32) -> Probe {
    let diff = vsub(c1, c2);
    let sum = r1 + r2;
    let dist2 = fp(vdot(diff, diff));
    Probe {
        apart: (sum * sum).lt(dist2),
        diff,
        sum,
        dist2,
    }
}

/// `Intersect(other, push, point)` (here `a` is the tree, `b` the other): the first pair of
/// spheres (one of `a`, one of `b`) that overlap, if `b`'s tree sphere reaches that sphere of
/// `a`. `push` gets the separation vector (the overlap along the line of centres, from `b`'s
/// sphere), `point` the surface point of `a`'s sphere that it ends at; answers whether a pair
/// overlapped.
fn rider_sphere_tree_intersect(c: &mut Cpu, a: u32, b: u32, push: u32, point: u32) -> bool {
    let (a_center, a_radius, a_count) = read_sphere_tree(c, a, |t| {
        (
            lanes(t.bound_cen),
            FpuF32(t.bound_rad.to_bits()),
            t.list_len,
        )
    });
    let (b_center, b_radius) = read_sphere_tree(c, b, |t| {
        (lanes(t.bound_cen), FpuF32(t.bound_rad.to_bits()))
    });
    if probe(b_center, b_radius, a_center, a_radius).apart {
        return false;
    }
    for i in 0..a_count.max(0) as u32 {
        let (a_pos, a_rad) = sphere(c, a, i);
        if probe(b_center, b_radius, a_pos, a_rad).apart {
            continue;
        }
        let b_count = tree_count(c, b);
        for j in 0..b_count.max(0) as u32 {
            let (b_pos, b_rad) = sphere(c, b, j);
            let p = probe(b_pos, b_rad, a_pos, a_rad);
            if p.apart {
                continue;
            }
            let inv = VuF32::rsqrt(VuF32::ONE, vu(p.dist2));
            let normal = vscale(p.diff, inv);
            let depth = p.sum - p.dist2.sqrt();
            let pushed = vscale(normal, vu(depth));
            c.lend_at(&[push], |c| wrq(c, push, pushed));
            // The surface point: the sphere of `a` read after the store to `push`.
            let rad = sphere_radius(c, a, i);
            let along = vscale(normal, vu(rad - depth));
            let pos = sphere_pos(c, a, i);
            c.lend_at(&[point], |c| wrq(c, point, vsub(pos, along)));
            return true;
        }
    }
    false
}

// --- VU0_TriangleIntersect. --------------------------------------------------------------------

/// The cross product the microprogram builds (`OPMULA` then `OPMSUB`): each lane is the
/// accumulated product minus the second one, the first product rounded on its own.
fn cross(s: V3, t: V3) -> V3 {
    [
        VuF32::msub(s[1] * t[2], t[1], s[2]),
        VuF32::msub(s[2] * t[0], t[2], s[0]),
        VuF32::msub(s[0] * t[1], t[0], s[1]),
    ]
}

/// The horizontal sum `x + y + 1 * z` (`adda.x`, `madd.x` with a one).
fn hsum(v: V3) -> VuF32 {
    VuF32::madd(v[0] + v[1], VuF32::ONE, v[2])
}

/// Does the segment from the triangle's first vertex `a` to `p` hit the triangle `a`, `b`, `tc`:
/// non-degenerate (`|det| > 1e-10`) and barycentric `u >= 0`, `v >= 0`, `u + v < 1`? The tests
/// are on the sign bit of the FMAC results (the MAC sign flag, so `-0` is negative), as the
/// microprogram does.
fn triangle_hit(a: V3, b: V3, tc: V3, p: V3) -> bool {
    let sub = |x: V3, y: V3| [x[0] - y[0], x[1] - y[1], x[2] - y[2]];
    let mul = |x: V3, y: V3| [x[0] * y[0], x[1] * y[1], x[2] * y[2]];
    let e1 = sub(b, a);
    let e2 = sub(tc, a);
    let d = sub(p, a);
    let n = cross(e1, e2);
    let de1 = cross(d, e1);
    let ne2 = cross(n, e2);
    let det = hsum(mul(e1, ne2));
    let un = hsum(mul(d, ne2));
    let vn = hsum(mul(n, de1));
    if float::norm_in(det.0) & float::ABS <= DET_EPSILON {
        return false;
    }
    let q = VuF32::div(VuF32::ONE, det);
    let u = un * q;
    let v = vn * q;
    let u1 = u - VuF32::ONE;
    let uv = VuF32::madd(u1, v, VuF32::ONE);
    let negative = |x: VuF32| x.0 & float::SIGN != 0;
    !negative(u) && !negative(v) && negative(u1) && negative(uv)
}

/// `VU0_TriangleIntersect` on values: the triangle's vertices and the segment's end as the four
/// vectors the pointers name (only x, y and z are used).
pub(crate) fn vu0_triangle_intersect_value(a: V4, b: V4, tc: V4, p: V4) -> bool {
    let v3 = |q: V4| [q[0], q[1], q[2]];
    triangle_hit(v3(a), v3(b), v3(tc), v3(p))
}

/// `VU0_TriangleIntersect(a, b, c, p)`: four pointers to vectors (the triangle's vertices and
/// the segment's end).
fn vu0_triangle_intersect(c: &mut Cpu, a: u32, b: u32, tc: u32, p: u32) -> bool {
    let (a, b, tc, p) = (rd3(c, a), rd3(c, b), rd3(c, tc), rd3(c, p));
    triangle_hit(a, b, tc, p)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a
/// callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_sphere_tree_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, flags) = (arg64(c, 0), arg64(c, 1));
    let (a2, a3) = (arg64(c, 2), arg64(c, 3));
    let r = rider_sphere_tree_dtor(c, this, flags, a2, a3);
    done(c, ra, r);
}

fn a_rider_sphere_tree_init(c: &mut Cpu) {
    adapt(c, e_rider_sphere_tree_init)
}

fn e_rider_sphere_tree_init(c: &mut Cpu, a: &Args) -> Done {
    rider_sphere_tree_init(
        c,
        a.w(0),
        a.w(1),
        a.d(2) as i64,
        a.w(3),
        a.w(4),
        a.w(5),
        a.f(0),
    );
    Ok(Out::VOID)
}

fn a_rider_sphere_tree_set_spheres(c: &mut Cpu) {
    adapt(c, e_rider_sphere_tree_set_spheres)
}

fn e_rider_sphere_tree_set_spheres(c: &mut Cpu, a: &Args) -> Done {
    rider_sphere_tree_set_spheres(c, a.w(0), a.d(1) as i64, a.w(2), a.w(3), a.w(4), a.f(0));
    Ok(Out::VOID)
}

fn a_rider_sphere_tree_get_bounds(c: &mut Cpu) {
    adapt(c, e_rider_sphere_tree_get_bounds)
}

fn e_rider_sphere_tree_get_bounds(c: &mut Cpu, a: &Args) -> Done {
    rider_sphere_tree_get_bounds(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_rider_sphere_tree_intersect(c: &mut Cpu) {
    adapt(c, e_rider_sphere_tree_intersect)
}

fn e_rider_sphere_tree_intersect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        rider_sphere_tree_intersect(c, a.w(0), a.w(1), a.w(2), a.w(3)) as u32,
    ))
}

fn a_vu0_triangle_intersect(c: &mut Cpu) {
    adapt(c, e_vu0_triangle_intersect)
}

fn e_vu0_triangle_intersect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        vu0_triangle_intersect(c, a.w(0), a.w(1), a.w(2), a.w(3)) as u32,
    ))
}

/// The replacements of this unit: (address, adapter, name).
/// VU0_TriangleIntersect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vu0_triangle_intersect(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0032b6a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vu0_triangle_intersect)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let hit = vu0_triangle_intersect(c, x0, x1, x2, x3);
        set_ret(c, hit as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSphereTree_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_sphere_tree_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003299c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_sphere_tree_init)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            x0 as u64,
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            x3 as u64,
            x4 as u64,
            x5 as u64,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        rider_sphere_tree_init(
            c,
            x0,
            x1,
            ssx3_ee_rt::cpu::sx(x2) as i64,
            x3,
            x4,
            x5,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSphereTree_Intersect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_sphere_tree_intersect(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00329f98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_sphere_tree_intersect)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let hit = rider_sphere_tree_intersect(c, x0, x1, x2, x3);
        set_ret(c, hit as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSphereTree_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_sphere_tree_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00329970;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_sphere_tree_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (this, flags) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let (a2, a3) = (ssx3_ee_rt::cpu::sx(x2), ssx3_ee_rt::cpu::sx(x3));
        let r = rider_sphere_tree_dtor(c, this, flags, a2, a3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_9970,
        a_rider_sphere_tree_dtor,
        "RiderSphereTree_dtor",
    ),
    (
        0x0032_99c8,
        a_rider_sphere_tree_init,
        "RiderSphereTree_Init",
    ),
    (
        0x0032_9a90,
        a_rider_sphere_tree_set_spheres,
        "RiderSphereTree_SetSpheres",
    ),
    (
        0x0032_9dc8,
        a_rider_sphere_tree_get_bounds,
        "RiderSphereTree_GetBounds",
    ),
    (
        0x0032_9f98,
        a_rider_sphere_tree_intersect,
        "RiderSphereTree_Intersect",
    ),
    (
        0x0032_b6a8,
        a_vu0_triangle_intersect,
        "VU0_TriangleIntersect",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

/// The triangle fixtures, and the value test against the microprogram's routine (needs no
/// generated code).
#[cfg(test)]
mod triangle_fixtures {
    use super::{V3, triangle_hit};
    use crate::difftest::Rng;
    use crate::ps2f::VuF32;

    fn frac(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + r.next_u32() as f32 / u32::MAX as f32 * (hi - lo)
    }

    fn rnd3(r: &mut Rng, range: f32) -> [f32; 3] {
        [
            f32::from_bits(r.f32(range)),
            f32::from_bits(r.f32(range)),
            f32::from_bits(r.f32(range)),
        ]
    }

    fn quad(v: [f32; 3], w: u32) -> [u32; 4] {
        [v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), w]
    }

    fn lanes3(q: [u32; 4]) -> V3 {
        [VuF32(q[0]), VuF32(q[1]), VuF32(q[2])]
    }

    /// The four vectors (vertices a, b, c, then the segment's end p) for one case, by `kind`
    /// (mod 8): 0-4 a moderate triangle and a point `a + u e1 + v e2 + t n` with `u`, `v` in
    /// [-0.25, 1.25] (both answers occur), 5 a small triangle around the `1e-10` determinant
    /// threshold, 6 collinear or coincident vertices (determinant 0), 7 edge floats.
    pub fn triangle(r: &mut Rng, kind: u32) -> [[u32; 4]; 4] {
        let kind = kind % 8;
        if kind == 7 {
            return std::array::from_fn(|_| {
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
            });
        }
        let scale = if kind == 5 {
            [1e-5f32, 1e-3, 3e-3, 1e-2][(r.next_u32() % 4) as usize]
        } else {
            10.0
        };
        let a = rnd3(r, scale);
        let e1 = rnd3(r, scale);
        let mut e2 = rnd3(r, scale);
        if kind == 6 {
            let k = [0.0f32, 1.0, -2.0, 0.5][(r.next_u32() % 4) as usize];
            e2 = e1.map(|x| x * k);
        }
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let u = frac(r, -0.25, 1.25);
        let v = frac(r, -0.25, 1.25);
        let t = [0.0f32, 0.0, 1e-3, 1.0][(r.next_u32() % 4) as usize];
        let b = [0usize, 1, 2].map(|i| a[i] + e1[i]);
        let c = [0usize, 1, 2].map(|i| a[i] + e2[i]);
        let p = [0usize, 1, 2].map(|i| a[i] + e1[i] * u + e2[i] * v + n[i] * t);
        [
            quad(a, r.next_u32()),
            quad(b, r.next_u32()),
            quad(c, r.next_u32()),
            quad(p, r.next_u32()),
        ]
    }

    /// The right triangle (0,0,0), (1,0,0), (0,1,0) (and its mirror image) with the segment's
    /// end on a grid that includes the edges and the corners (u or v exactly 0, u + v exactly
    /// 1).
    fn grid() -> Vec<[[u32; 4]; 4]> {
        let g = [0.0f32, 0.25, 0.5, 0.75, 1.0, -0.25, 1.25, -0.0];
        let mut out = Vec::new();
        for &x in &g {
            for &y in &g {
                for &z in &[0.0f32, 0.5, -1.0] {
                    let p = quad([x, y, z], 0);
                    let a = quad([0.0; 3], 0);
                    let b = quad([1.0, 0.0, 0.0], 0);
                    let c = quad([0.0, 1.0, 0.0], 0);
                    out.push([a, b, c, p]);
                    out.push([a, c, b, p]);
                }
            }
        }
        out
    }

    /// `triangle_hit` against the routine at 0x6e0 (the microprogram's hand-written twin,
    /// verified against the translated microcode in `ssx3-vu`): the same answer (`vi2 > 0`) on
    /// random triangles (moderate, small, degenerate, edge floats) and on the grid, so every
    /// early exit (determinant, `u < 0`, `v < 0`, `u >= 1`, `u + v >= 1`) and the hit occur.
    /// Not reachable: none.
    #[test]
    fn triangle_hit_matches_microprogram() {
        use ssx3_ps2::vu::{Vu, VuExit, vu0lib};
        let mut r = Rng(0x5e0a_0004_32b6_a8);
        let mut cases = grid();
        for i in 0..20000 {
            cases.push(triangle(&mut r, i));
        }
        let mut seen = [0u32; 2];
        let mut vu = Vu::new(0);
        for t in cases {
            for (k, q) in t.iter().enumerate() {
                vu.vf[10 + k] = *q;
            }
            vu.start(0x6e0);
            let VuExit::End = vu0lib::run(&mut vu, 0x6e0, &mut |_| {}) else {
                panic!("the routine did not end");
            };
            let want = vu.vi[2] > 0;
            let got = triangle_hit(lanes3(t[0]), lanes3(t[1]), lanes3(t[2]), lanes3(t[3]));
            assert_eq!(got, want, "triangle {t:x?}");
            seen[want as usize] += 1;
        }
        assert!(seen.iter().all(|&n| n > 500), "answers {seen:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::triangle_fixtures::triangle;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK_TOP, fill, put_vec};
    use ssx3_ee_rt::cpu::sx;
    use std::sync::atomic::{AtomicU32, Ordering};

    const SEEDS: u32 = 300;
    /// The tree's raw offsets (the fixtures write the bytes the old body reads).
    const CENTER: u32 = 0x10;
    const RADIUS: u32 = 0x20;
    const MASK: u32 = 0x28;
    const COUNT: u32 = 0x2c;
    /// The gate word of this unit's fake, its magic, where the wrappers store `v0`, and where the
    /// fake `__builtin_delete` records its arguments (four registers, low then high word) and how
    /// often it ran (outside the random-filled scratch, in the fixture area).
    const GATE: u32 = DATA + 0x8040;
    const MAGIC: u32 = 0x5e0a_0004;
    const RES: u32 = DATA + 0x8044;
    const DELETED: u32 = DATA + 0x1_6000;
    const DELETED_WORDS: u32 = 9;
    /// The fixture scratch (random words), the trees, the arrays, the output buffers.
    const SCRATCH: u32 = DATA + 0x1_0000;
    const TREE_A: u32 = DATA + 0x1_0000;
    const TREE_B: u32 = DATA + 0x1_1000;
    const IDS: u32 = DATA + 0x1_2000;
    const RADII: u32 = DATA + 0x1_2100;
    const POS: u32 = DATA + 0x1_2200;
    const CENTER_IN: u32 = DATA + 0x1_2400;
    const MIN: u32 = DATA + 0x1_3000;
    const MAX: u32 = DATA + 0x1_3010;
    const PUSH: u32 = DATA + 0x1_3020;
    const POINT: u32 = DATA + 0x1_3030;
    const TRI: u32 = DATA + 0x1_4000;
    const SCRATCH_WORDS: u32 = 0x1400;

    // --- The fake callee (gated by `GATE`: the real body runs when it is off). -----------------

    /// `__builtin_delete(ptr, flags)`: records the whole of `a0..a3` and how many times it ran.
    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(DELETED + 0x20);
        for (k, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write32(DELETED + 8 * k as u32, v as u32);
            c.bus.write32(DELETED + 8 * k as u32 + 4, (v >> 32) as u32);
        }
        c.bus.write32(DELETED + 0x20, n + 1);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7e50, fake_delete);
        c.bus.write32(GATE, MAGIC);
    }

    /// Run `f`, then store `v0` (the answer of `Intersect` and `VU0_TriangleIntersect`; the old
    /// bodies' `v0` is scratch elsewhere).
    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    static INTERSECT_SEEN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
    static ALIAS_SEEN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
    static TRIANGLE_SEEN: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

    fn new_intersect(c: &mut Cpu) {
        store_v0(c, a_rider_sphere_tree_intersect);
        INTERSECT_SEEN[(c.g[V0][0] & 1) as usize].fetch_add(1, Ordering::Relaxed);
    }
    fn new_intersect_alias(c: &mut Cpu) {
        store_v0(c, a_rider_sphere_tree_intersect);
        ALIAS_SEEN[(c.g[V0][0] & 1) as usize].fetch_add(1, Ordering::Relaxed);
    }
    fn new_triangle(c: &mut Cpu) {
        store_v0(c, a_vu0_triangle_intersect);
        TRIANGLE_SEEN[(c.g[V0][0] & 1) as usize].fetch_add(1, Ordering::Relaxed);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the stack
    /// window zeroed, the scratch full of random words (a stray store shows in the RAM
    /// comparison), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_0004 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                for a in (STACK_TOP - 0x1000..STACK_TOP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fill(c, &mut r, SCRATCH, SCRATCH_WORDS);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Sphere counts: none, negative, the extreme negative, then 1 to 8.
    const COUNTS: [i32; 12] = [0, -1, i32::MIN, 1, 2, 3, 4, 5, 6, 7, 8, 3];

    /// Counts as whole registers, where the low word and the 64-bit value disagree about the
    /// sign (the old bodies test the register, then loop on the stored word, at least once):
    /// negative with a positive word (no spheres), positive with a negative or zero word (one
    /// sphere), positive with the extreme negative word (one), positive with a word of 2 or 3
    /// (that many), negative with a positive word, all ones.
    const WIDE_COUNTS: [u64; 8] = [
        0xffff_ffff_0000_0003,
        0x0000_0000_ffff_fffd,
        0x0000_0001_0000_0000,
        0x0000_0001_0000_0003,
        0x8000_0000_0000_0005,
        0x0000_0000_8000_0000,
        0x7fff_ffff_0000_0002,
        0xffff_ffff_ffff_ffff,
    ];

    fn wide(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// `dtor`: bit 0 of the flags clear (nothing happens) or set (`__builtin_delete` gets the
    /// whole `a0` and the caller's `a2`, `a3` unchanged, `a1` as 0 or 1), with random upper
    /// halves in all four registers; the fake records the whole registers. Not reachable: none.
    #[test]
    fn dtor_matches_old() {
        run(
            a_rider_sphere_tree_dtor,
            0x0032_9970,
            SEEDS,
            &|c, r, seed| {
                arm(c);
                for k in 0..DELETED_WORDS {
                    c.bus.write32(DELETED + 4 * k, 0);
                }
                let flags = (r.next_u32() & !1) | (seed & 1);
                c.g[A0][0] = if seed % 3 == 0 { wide(r) } else { sx(TREE_A) };
                c.g[A1][0] = if seed % 3 == 1 {
                    (r.next_u32() as u64) << 32 | flags as u64
                } else {
                    sx(flags)
                };
                c.g[A2][0] = if seed % 2 == 0 {
                    wide(r)
                } else {
                    sx(r.next_u32())
                };
                c.g[A3][0] = if seed % 5 < 2 {
                    wide(r)
                } else {
                    sx(r.next_u32())
                };
            },
        );
    }

    /// `Init`: no spheres (0, -1, the extreme negative: only the header is written), 1 to 8
    /// spheres (the id and radius of each), the whole-register counts of `WIDE_COUNTS`, a random
    /// type and user word, the radius an edge float. Now and then the id or radius array
    /// overlaps the tree: the second id is the first sphere's id, or the first radius is the id
    /// just stored, or the fourth id and radius are the first sphere's. Not reachable: none.
    #[test]
    fn init_matches_old() {
        run(
            a_rider_sphere_tree_init,
            0x0032_99c8,
            SEEDS,
            &|c, r, seed| {
                c.g[A0][0] = sx(TREE_A);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = if seed % 5 == 4 {
                    WIDE_COUNTS[(seed / 5 % 8) as usize]
                } else {
                    sx(COUNTS[(seed % 12) as usize] as u32)
                };
                let (ids, radii) = match r.next_u32() % 6 {
                    1 => (TREE_A + 0x40, RADII),
                    2 => (IDS, TREE_A + 0x44),
                    3 => (TREE_A + 0x38, TREE_A + 0x34),
                    _ => (IDS, RADII),
                };
                c.g[A3][0] = sx(ids);
                c.g[T0][0] = sx(radii);
                c.g[T1][0] = sx(r.next_u32());
                c.f[12] = r.edge_f32();
            },
        );
    }

    /// `SetSpheres`: no spheres and 1 to 8 (each position quadword and radius), the whole-register
    /// counts of `WIDE_COUNTS`, the position and centre pointers now and then with low bits set
    /// (`lq` ignores them), the radius an edge float. By a random pick: a tree 16, 32 or 48
    /// bytes past `TREE_A` (the typed tree is on a quadword), the position array starting at the tree's first sphere (later positions
    /// are spheres already written), or the radius array at the first sphere's position quadword
    /// or one word before the first sphere's radius. Not reachable: none.
    #[test]
    fn set_spheres_matches_old() {
        run(
            a_rider_sphere_tree_set_spheres,
            0x0032_9a90,
            SEEDS,
            &set_spheres_fixture,
        );
    }

    /// The twin of the adapter on a value centre: the quadword read through `t0` first, then the
    /// value core (the fixture's centre never overlaps what the loop writes).
    fn a_set_spheres_value(c: &mut Cpu) {
        let center = peekq(c, arg(c, 4));
        rider_sphere_tree_set_spheres_value(
            c,
            arg(c, 0),
            arg(c, 1) as i32,
            arg(c, 2),
            arg(c, 3),
            floats(center),
            farg(c, 0),
        );
        ret(c);
    }

    /// `SetSpheres` with the centre by value against the old body: the adapter's fixtures, the
    /// count register the sign extension of its low word (what a typed caller's `int` is).
    #[test]
    fn set_spheres_value_matches_old() {
        run(a_set_spheres_value, 0x0032_9a90, SEEDS, &|c, r, seed| {
            set_spheres_fixture(c, r, seed);
            c.g[A1][0] = sx(c.g[A1][0] as u32);
        });
    }

    /// `VU0_TriangleIntersect` on values against the pointer form (the same quads in memory).
    #[test]
    fn triangle_value_matches_pointers() {
        let mut c = crate::difftest::fresh();
        let mut r = Rng(0x5e0a_0004_7771);
        let mut seen = [0u32; 2];
        for seed in 0..SEEDS {
            let t = triangle(&mut r, seed);
            let at: [u32; 4] = std::array::from_fn(|k| TRI + 0x10 * k as u32);
            for (k, q) in t.iter().enumerate() {
                put_vec(&mut c, at[k], *q);
            }
            let by_pointer = vu0_triangle_intersect(&mut c, at[0], at[1], at[2], at[3]);
            let quad = |q: [u32; 4]| q.map(VuF32);
            let by_value =
                vu0_triangle_intersect_value(quad(t[0]), quad(t[1]), quad(t[2]), quad(t[3]));
            assert_eq!(by_pointer, by_value, "triangle {t:x?}");
            seen[by_value as usize] += 1;
        }
        assert!(seen.iter().all(|&n| n > 0), "answers {seen:?}");
    }

    fn set_spheres_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let skew = |r: &mut Rng| if seed % 4 == 3 { r.next_u32() & 0xc } else { 0 };
        let (mut this, mut pos, mut radii) = (TREE_A, POS + skew(r), RADII);
        let count = if seed % 5 == 4 {
            WIDE_COUNTS[(seed / 5 % 8) as usize]
        } else {
            sx(COUNTS[(seed % 12) as usize] as u32)
        };
        match r.next_u32() % 6 {
            1 | 2 => {
                // The typed tree sits on a quadword (was 4, 8 or 12 bytes past one).
                this = TREE_A + 0x10 * (1 + r.next_u32() % 3);
                pos = POS;
            }
            3 => pos = TREE_A + CHILDREN,
            4 => radii = TREE_A + CHILDREN,
            5 => radii = TREE_A + CHILDREN + CHILD_RADIUS - 12,
            _ => {}
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = count;
        c.g[A2][0] = sx(pos);
        c.g[A3][0] = sx(radii);
        c.g[T0][0] = sx(CENTER_IN + skew(r));
        c.f[12] = r.edge_f32();
    }

    /// Four words at `a` (not the quadword store: a tree at 4, 8 or 12 bytes past a quadword
    /// keeps its fields at the word addresses).
    fn put_words(c: &mut Cpu, a: u32, v: [u32; 4]) {
        for (k, w) in v.iter().enumerate() {
            c.bus.write32(a + 4 * k as u32, *w);
        }
    }

    /// A tree: centre, radius, mask, count and `kids` (position, radius) from the first sphere.
    fn put_tree(
        c: &mut Cpu,
        base: u32,
        center: [u32; 4],
        radius: u32,
        count: i32,
        kids: &[([u32; 4], u32)],
    ) {
        put_words(c, base + CENTER, center);
        c.bus.write32(base + RADIUS, radius);
        c.bus.write32(base + COUNT, count as u32);
        for (i, (pos, rad)) in kids.iter().enumerate() {
            let k = child(base, i as u32);
            put_words(c, k + CHILD_POS, *pos);
            c.bus.write32(k + CHILD_RADIUS, *rad);
        }
    }

    /// The `.lit4` words `GetBounds` starts the box from (zero in the test machine).
    const LARGE: u32 = 0x5015_02f9;
    const NEG_LARGE: u32 = 0xd015_02f9;

    fn lits(c: &mut Cpu) {
        c.bus.write32(GAME_GP - 0x2de8, LARGE);
        c.bus.write32(GAME_GP - 0x2de4, NEG_LARGE);
    }

    /// By seed: a leaf (mask 0, the count ignored), mask all ones with no spheres or a negative
    /// count (the initial box), 1 to 8 spheres with a random mask, all ones, a single live
    /// sphere, 33 to 40 spheres (the mask bit wraps at 32), and edge floats. Moderate floats
    /// make both compare outcomes occur per axis (the box grows, or the sphere is inside it).
    /// Not reachable: none.
    #[test]
    fn get_bounds_matches_old() {
        run(
            a_rider_sphere_tree_get_bounds,
            0x0032_9dc8,
            SEEDS,
            &|c, r, seed| {
                lits(c);
                let live = r.next_u32() | 1 << (seed / 8 % 32);
                let (mask, count) = match seed % 8 {
                    0 => (0, (r.next_u32() % 6) as i32),
                    1 => (u32::MAX, 0),
                    2 => (u32::MAX, -1),
                    3 => (live, 1 + (r.next_u32() % 8) as i32),
                    4 => (u32::MAX, 1 + (r.next_u32() % 8) as i32),
                    5 => (1 << (seed / 8 % 8), 8),
                    6 => (live, 33 + (r.next_u32() % 8) as i32),
                    _ => (live, 1 + (r.next_u32() % 6) as i32),
                };
                let edge = seed % 8 == 7 || seed % 16 == 0;
                let float = |r: &mut Rng, range: f32| {
                    if edge && r.next_u32() % 2 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(range)
                    }
                };
                let center = [
                    float(r, 50.0),
                    float(r, 50.0),
                    float(r, 50.0),
                    float(r, 50.0),
                ];
                let radius = float(r, 20.0);
                let kids: Vec<_> = (0..count.clamp(0, 40))
                    .map(|_| {
                        let pos = [
                            float(r, 100.0),
                            float(r, 100.0),
                            float(r, 100.0),
                            r.f32(5.0),
                        ];
                        (pos, float(r, 10.0))
                    })
                    .collect();
                put_tree(c, TREE_A, center, radius, count, &kids);
                c.bus.write32(TREE_A + MASK, mask);
                c.g[A0][0] = sx(TREE_A);
                c.g[A1][0] = sx(MIN);
                c.g[A2][0] = sx(MAX);
            },
        );
    }

    /// `GetBounds` with an output buffer on the tree or its spheres, by seed % 10 (the box starts
    /// in the buffers, before the mask is read, so the tree can change under it):
    /// 0, 1 a leaf whose centre quadword is `min` or `max`; 2 a leaf 16 bytes past `TREE_A`
    /// with `min` over its radius and user words; 3 the same with `min` or
    /// `max` over its radius, user and mask (the mask becomes 1.0: sphere 23 to 29 live); 4, 5
    /// `min` or `max` over sphere j's position (a large radius, so every lane of the box moves
    /// the position, which is read again for the upper corner), 6 over its radius word, 7 `min`
    /// and `max` the same buffer (leaf or not); 8 the tree 32 or 64 bytes past `TREE_A`,
    /// `min` over the first sphere's position quadword, which holds the count (and the mask):
    /// the count starts at +1e10 and the first sphere's lower corner makes it negative, the
    /// loop ends only because the count is read again; 9 the same with `max` (the count is
    /// negative at once). Not reachable: none.
    #[test]
    fn get_bounds_alias_matches_old() {
        const COUNTS_3: [i32; 6] = [0, 1, 3, 24, 26, 30];
        run(
            a_rider_sphere_tree_get_bounds,
            0x0032_9dc8,
            SEEDS,
            &|c, r, seed| {
                lits(c);
                let scene = seed % 10;
                let skew = match scene {
                    2 | 3 => 0x10,
                    // 0x20 or 0x40: the quad at `TREE_A + 0x30` lies on the centre or below the
                    // tree, never on its mask and count (those would run away).
                    8 | 9 => 0x20 * (1 + r.next_u32() % 2),
                    _ => 0,
                };
                let t = TREE_A + skew;
                let count = match scene {
                    3 => COUNTS_3[(r.next_u32() % 6) as usize],
                    4..=7 => 1 + (r.next_u32() % 4) as i32,
                    8 => 1,
                    _ => 0,
                };
                let center = [
                    f32::from_bits(r.f32(20.0)),
                    f32::from_bits(r.f32(20.0)),
                    f32::from_bits(r.f32(20.0)),
                ];
                let (root, radius, kids) = scene_tree(r, center, count, false);
                put_tree(c, t, root, radius, count, &kids);
                let j = r.next_u32() % count.max(1) as u32;
                let sphere = child(t, j);
                let (mut mn, mut mx) = (MIN, MAX);
                let mut mask = if scene <= 3 { 0 } else { u32::MAX };
                let either = r.next_u32() % 2 == 0;
                match scene {
                    0 => mn = t + CENTER,
                    1 => mx = t + CENTER,
                    2 => mn = t + 0x18,
                    3 if either => mn = t + 0x1c,
                    3 => mx = t + 0x1c,
                    4 | 5 => {
                        c.bus.write32(sphere + CHILD_RADIUS, 3e9f32.to_bits());
                        if scene == 4 {
                            mn = sphere + CHILD_POS;
                        } else {
                            mx = sphere + CHILD_POS;
                        }
                    }
                    6 if either => mn = sphere + CHILD_RADIUS,
                    6 => mx = sphere + CHILD_RADIUS,
                    7 => {
                        mn = MAX;
                        if either {
                            mask = 0;
                        }
                    }
                    8 => {
                        c.bus.write32(child(t, 0) + CHILD_RADIUS, 2e10f32.to_bits());
                        mn = TREE_A + 0x30;
                    }
                    _ => mx = TREE_A + 0x30,
                }
                c.bus.write32(t + MASK, mask);
                c.g[A0][0] = sx(t);
                c.g[A1][0] = sx(mn);
                c.g[A2][0] = sx(mx);
            },
        );
    }

    fn w_lane(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 => 0,
            1 | 2 => 0x3f80_0000,
            7 => r.edge_f32(),
            _ => r.f32(10.0),
        }
    }

    /// A tree around `center`: the root (centre quadword, radius) and `n` spheres jittered
    /// around it (edge floats for some in `edge` scenes).
    fn scene_tree(
        r: &mut Rng,
        center: [f32; 3],
        n: i32,
        edge: bool,
    ) -> ([u32; 4], u32, Vec<([u32; 4], u32)>) {
        let jitter = |r: &mut Rng, c: f32| (c + f32::from_bits(r.f32(6.0))).to_bits();
        let root_w = w_lane(r);
        let root = [
            center[0].to_bits(),
            center[1].to_bits(),
            center[2].to_bits(),
            root_w,
        ];
        let radius = if edge {
            r.edge_f32()
        } else {
            (1.0 + f32::from_bits(r.f32(7.0)).abs()).to_bits()
        };
        let kids = (0..n.max(0))
            .map(|_| {
                let pos = if edge && r.next_u32() % 2 == 0 {
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
                } else {
                    [
                        jitter(r, center[0]),
                        jitter(r, center[1]),
                        jitter(r, center[2]),
                        w_lane(r),
                    ]
                };
                let rad = if edge && r.next_u32() % 4 == 0 {
                    r.edge_f32()
                } else {
                    (0.5 + f32::from_bits(r.f32(3.5)).abs()).to_bits()
                };
                (pos, rad)
            })
            .collect();
        (root, radius, kids)
    }

    /// By seed: the two trees `gap` apart (0 to 40: the roots overlap or are apart), counts of
    /// -1, 0 and 1 to 4 for each (no spheres at all; a sphere of `a` that `b`'s root misses; the
    /// inner loop that finds no pair or a pair), now and then the first spheres of the two
    /// trees at the same position (distance 0: the reciprocal square root of 0), edge floats in
    /// some scenes, the `w` lanes 0, 1, moderate or edge. The answer goes to `RES`, the push and
    /// point quadwords to the (random-filled) buffers; both answers occur. Not reachable: none.
    #[test]
    fn intersect_matches_old() {
        run(new_intersect, 0x0032_9f98, SEEDS, &|c, r, seed| {
            const GAPS: [f32; 6] = [0.0, 1.0, 3.0, 6.0, 12.0, 40.0];
            const N: [i32; 8] = [-1, 0, 1, 2, 3, 4, 4, 4];
            let same_kid = seed % 7 == 3;
            let edge = seed % 11 == 5;
            let mut na = N[(r.next_u32() % 8) as usize];
            let mut nb = N[(r.next_u32() % 8) as usize];
            if same_kid {
                na = na.max(1);
                nb = nb.max(1);
            }
            let gap = if same_kid {
                0.0
            } else {
                GAPS[(seed % 6) as usize]
            };
            let a_center = [
                f32::from_bits(r.f32(5.0)),
                f32::from_bits(r.f32(5.0)),
                f32::from_bits(r.f32(5.0)),
            ];
            let sway = if gap != 0.0 { 2.0 } else { 0.0 };
            let b_center = [
                a_center[0] + gap,
                a_center[1] + f32::from_bits(r.f32(sway)),
                a_center[2] + f32::from_bits(r.f32(sway)),
            ];
            let (a_root, a_radius, a_kids) = scene_tree(r, a_center, na, edge);
            let (b_root, b_radius, mut b_kids) = scene_tree(r, b_center, nb, edge);
            if same_kid {
                b_kids[0].0 = a_kids[0].0;
            }
            put_tree(c, TREE_A, a_root, a_radius, na, &a_kids);
            put_tree(c, TREE_B, b_root, b_radius, nb, &b_kids);
            c.g[A0][0] = sx(TREE_A);
            c.g[A1][0] = sx(TREE_B);
            c.g[A2][0] = sx(PUSH);
            c.g[A3][0] = sx(POINT);
        });
        let seen = [
            INTERSECT_SEEN[0].load(Ordering::Relaxed),
            INTERSECT_SEEN[1].load(Ordering::Relaxed),
        ];
        assert!(seen.iter().all(|&n| n > 0), "answers {seen:?}");
    }

    /// `Intersect` with `push` and `point` on the spheres it reads, by a random pick: `push` over
    /// the first sphere of `a`'s position quadword or its radius word (the hit path reads that
    /// sphere again after the store to `push`), `point` the same buffer as `push` or over that
    /// sphere's position or radius, `push` over `b`'s first sphere or `a`'s centre, or both over
    /// the first sphere of `a` (the pointers with low bits set now and then: the quadword store
    /// ignores them). The first spheres of `a` and `b` always overlap (the answer is a hit), the
    /// roots and the spheres being a few units apart. Not reachable: none.
    #[test]
    fn intersect_output_alias_matches_old() {
        run(new_intersect_alias, 0x0032_9f98, SEEDS, &|c, r, _| {
            let f = |r: &mut Rng, range: f32| f32::from_bits(r.f32(range));
            let ca = [f(r, 5.0), f(r, 5.0), f(r, 5.0)];
            let near = |r: &mut Rng, p: [f32; 3], d: f32| {
                [p[0] + d + f(r, 0.4), p[1] + f(r, 0.4), p[2] + f(r, 0.4)]
            };
            let bits = |p: [f32; 3]| [p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), 0];
            let pa0 = near(r, ca, 0.0);
            let pb0 = near(r, pa0, 1.5);
            let ten = 10.0f32.to_bits();
            let two = 2.0f32.to_bits();
            let a_kids = [(bits(pa0), two), (bits(near(r, ca, 3.0)), two)];
            let b_kids = [(bits(pb0), two), (bits(near(r, pb0, 3.0)), two)];
            put_tree(c, TREE_A, bits(ca), ten, 2, &a_kids);
            put_tree(c, TREE_B, bits(pb0), ten, 2, &b_kids);
            c.bus.write32(TREE_A + MASK, u32::MAX);
            c.bus.write32(TREE_B + MASK, u32::MAX);
            let a0_pos = child(TREE_A, 0) + CHILD_POS;
            let a0_radius = child(TREE_A, 0) + CHILD_RADIUS;
            let (mut push, mut point) = (PUSH, POINT);
            match r.next_u32() % 8 {
                0 => push = a0_pos,
                1 => push = a0_radius,
                2 => point = push,
                3 => point = a0_pos,
                4 => point = a0_radius,
                5 => push = child(TREE_B, 0) + CHILD_POS,
                6 => push = TREE_A + CENTER,
                _ => {
                    push = a0_pos;
                    point = a0_radius;
                }
            }
            let word = |r: &mut Rng| {
                if r.next_u32() % 3 == 0 {
                    r.next_u32() & 0xc
                } else {
                    0
                }
            };
            c.g[A0][0] = sx(TREE_A);
            c.g[A1][0] = sx(TREE_B);
            c.g[A2][0] = sx(push + word(r));
            c.g[A3][0] = sx(point + word(r));
        });
        let hits = ALIAS_SEEN[1].load(Ordering::Relaxed);
        assert!(hits > 0, "answers {:?}", ALIAS_SEEN);
    }

    /// `VU0_TriangleIntersect` (the old body runs the microprogram: the machine's executor for it
    /// is the hand-written routine of `ssx3-vu`, no program is loaded in the test): random
    /// triangles with the segment's end inside or outside, small triangles around the
    /// determinant threshold, degenerate ones, edge floats; both answers occur. The values are
    /// checked on many more cases against the routine by `triangle_hit_matches_microprogram`.
    /// Not reachable: none.
    #[test]
    fn triangle_intersect_matches_old() {
        run(new_triangle, 0x0032_b6a8, SEEDS, &|c, r, seed| {
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .hw
                .vu0
                .fallback = Some(ssx3_ps2::vu::vu0lib::run);
            let t = triangle(r, seed);
            for (k, q) in t.iter().enumerate() {
                let a = TRI + 0x10 * k as u32;
                put_vec(c, a, *q);
                c.g[A0 + k][0] = sx(a);
            }
        });
        let seen = [
            TRIANGLE_SEEN[0].load(Ordering::Relaxed),
            TRIANGLE_SEEN[1].load(Ordering::Relaxed),
        ];
        assert!(seen.iter().all(|&n| n > 0), "answers {seen:?}");
    }
}
