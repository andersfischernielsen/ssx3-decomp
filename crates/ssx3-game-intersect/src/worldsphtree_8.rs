//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-8`): the closest contact of an overlap list
//! (`OverlapList_FindClosestContact`), the nearest rail (`OverlapList_FindNearestRail`) and the
//! collision of a query volume with one world object (`Collide_VolumeObject`).
//! `overlap_list_find_nearest_rail_at` is the nearest rail search's value core (the position by
//! value, for typed callers that hold it typed: the rider's bones).
//!
//! The world node, its part table and collision record, the query volume and the contacts stay in
//! guest RAM where the register-level code still reads them, through the named offsets below. The
//! callees (the list collision, the rail point searches, the mesh leaf triangles, the world table
//! lookups) and the virtual methods of the instance and of the query volume are called by address
//! (`call_ptr`) with the registers the old bodies set for them: the whole `a0`..`a3`, the
//! `t0`..`t3` they read and the `f12` they read, so the call logs match the old bodies'. A callee
//! that unwinds makes the function return at once.
//!
//! The VU0 macro code (the matrix products through `mula`/`madda`/`madd`, the box corners, the
//! negated translation) goes through `VuF32` lane by lane in the old instruction order; the FPU
//! arithmetic (the distances, the scaled translation and contact positions, `1 / scale`) goes
//! through `FpuF32`. The matrices the old body builds on its stack (the scaled local matrix, the
//! parts' matrices, the product temporaries) are Rust values; the buffers a register-level
//! callee reads or fills (the contacts, the inverse matrix, the query box and its counters)
//! are guest memory lent below `sp` (`scratch::lend`), only as much as the callees use.
//!
//! Guest reads and stores keep the old order, because the outputs may alias inputs: the
//! part's bone matrix is read again for every product (the contact copy may land on it), the
//! contact is written in the old store order and the part id is read after those stores, the
//! zero vectors are read from the game image after the earlier contact stores.
//!
//! Whole registers: the pointers handed on to the callees (the list, the volume, the node, the
//! query, the output pointers, `pos`, `mask`, the flags, `cap`, the results of the table
//! lookups) are passed on whole; a callee's whole `v0` is the contact count, the `inum` of a
//! part, the delegate's answer. Addresses use only their low words; `buf` and `mode` are stored
//! by the old body with `sw` and come back sign-extended from 32 bits.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (all restored by
//! the old bodies), the dead stack copies of the matrix products and of the vectors the old
//! body bounces through its stack, the empty contact constructor loops, the `event_due` checks,
//! the VU0 registers, accumulator and `Q`, the FPU leftovers and condition bit, the stale
//! argument registers the old bodies leave for the callees that do not read them (the typed
//! side passes zeros; the transform call's `a2`, the vtable pointer, is not read either), and
//! the runaway cases: more than 64 contacts from a callee, a part matrix computed on the stack
//! beyond the 24 the frame holds, or a part whose parent is not an earlier part (the old bodies
//! read or write past their frames) stop the machine with a message.

use crate::abi::set_fret;
use crate::call::{Unwound, VSlot};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg64;
#[cfg(test)]
use ssx3_game_base::abi::farg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{OverlapKind, overlaps};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `OverlapList_CollideVolume(list, volume, contacts*, cap; t0 = flags)`: the contact count.
const COLLIDE_VOLUME: u32 = 0x0033_3ef8;
/// `RailModifier_FindClosestPoint(data, box*, box*, pos*, mask, count*, dist*, out)`.
const RAIL_MODIFIER_FIND_CLOSEST_POINT: u32 = 0x0035_c698;
/// `FlexRail_FindClosestPoint(data, box*, box*, pos*, mask, count*, dist*, out)`.
const FLEX_RAIL_FIND_CLOSEST_POINT: u32 = 0x0034_8290;
/// `Rail_FindNearestPoint(rail, box*, pos*, count*, dist*, out)`.
const RAIL_FIND_NEAREST_POINT: u32 = 0x0033_5128;
/// `Collide_MeshLeafTriangles(query, polymodel, flag, contacts*, cap)`.
const MESH_LEAF_TRIANGLES: u32 = 0x0032_c0f8;
/// `World_GetSphereTreeInfo(world, node)`, `World_GetPolyModelInfo(world, node)`,
/// `World_GetSphereTreeAt(info, k)`, `World_GetTableEntry(info, k)`.
const WORLD_GET_SPHERE_TREE_INFO: u32 = 0x003a_6cc8;
const WORLD_GET_POLY_MODEL_INFO: u32 = 0x003a_6cd8;
const WORLD_GET_SPHERE_TREE_AT: u32 = 0x003a_6ce8;
const WORLD_GET_TABLE_ENTRY: u32 = 0x003a_6d00;

/// The game's `gp` holds the world at `gp + 0x16c8`.
const GP_WORLD: u32 = 0x16c8;

// --- Guest layouts (`devvydont-ssx3/include/intersect/`). --------------------------------------

/// `sContact`: 0x80 bytes; the distance along the volume, the object hit (0 for world
/// geometry) and the surface hit, and their tie-break keys (`object + 0x78`, `surface + 0x150`).
const CT_SIZE: u32 = 0x80;
const CT_DIST: u32 = 0x40;
const CT_OBJECT: u32 = 0x50;
const CT_SURFACE: u32 = 0x54;
const OBJECT_KEY: u32 = 0x78;
const SURFACE_KEY: u32 = 0x150;
/// The contacts the callees fill (64, in the lent buffers).
const MAX_CONTACTS: u64 = 64;

/// `WorldObject`: the type (2 rail modifier, 3 flex rail, 1 plain rail), the data, the instance
/// (its flags at +0x1c).
const OBJ_TYPE: u32 = 0x08;
const OBJ_DATA: u32 = 0x0c;
const OBJ_INSTANCE: u32 = 0x68;
const INSTANCE_FLAGS: u32 = 0x1c;

/// The rail query's lent buffer: the box (min, max), the extent, the contact count and the
/// nearest distance (and the position of the value core, `Q_POINT`).
const Q_LENT: u32 = 0x50;
const Q_BOX_MIN: u32 = 0x00;
const Q_BOX_MAX: u32 = 0x10;
const Q_EXT: u32 = 0x20;
const Q_COUNT: u32 = 0x30;
const Q_DIST: u32 = 0x34;

/// `WorldNode`: the object instance, the matrix, the part table (count at +4, parts of 0x10
/// bytes behind the pointer at +8: parent, mesh, local matrix), the scale and the collision
/// record (the type, then 12-byte parts whose id sits at +0xa behind +0x10).
const NODE_OBJECT: u32 = 0x0c;
const NODE_MATRIX: u32 = 0x10;
const NODE_PARTS: u32 = 0x80;
const NODE_SCALE: u32 = 0x84;
const NODE_RECORD: u32 = 0x88;
const PT_COUNT: u32 = 0x04;
const PT_BONES: u32 = 0x08;
const BONE_SIZE: u32 = 0x10;
const BN_PARENT: u32 = 0x00;
const BN_MESH: u32 = 0x04;
const BN_LOCAL: u32 = 0x0c;
/// A mesh: the box's maximum at +0xc, the flags at +0x18.
const MESH_MAX: u32 = 0x0c;
const MESH_FLAGS: u32 = 0x18;
const REC_PARTS: u32 = 0x10;
const REC_PART_SIZE: u32 = 12;
const PART_ID: u32 = 0x0a;

/// The instance node's vtable (at +0xc of the object): `hasIntersect` (own collision),
/// `intersect` (collide itself), `hasAnimMats` (has bone matrices), `getInstAnimMats` (the bone
/// matrices), `getRootTransform1` (the matrix).
const OBJ_VTABLE: u32 = 0x0c;
const VT_OWN_COLLISION: u32 = 0x130;
const VT_COLLIDE_OWN: u32 = 0x138;
const VT_HAS_BONES: u32 = 0xd0;
const VT_BONE_MATRICES: u32 = 0xe0;
const VT_MATRIX: u32 = 0xc8;

/// The query volume's vtable (at +0x50): its reference distance (`GetIdealParam`), the
/// transform (`1 / scale` in `f12`, the inverse matrix), the untransform, the sphere tree, the
/// box and the in box tests.
const VOLUME_VTABLE: u32 = 0x50;
const VT_REFERENCE_DISTANCE: u32 = 0x18;
const VT_TRANSFORM: u32 = 0x08;
const VT_UNTRANSFORM: u32 = 0x10;
const VT_SPHERE_TREE_INT: u32 = 0x30;
const VT_BOX_INT: u32 = 0x38;
const VT_IN_BOX: u32 = 0x48;

/// The guest memory `Collide_VolumeObject` lends its callees: the inverse matrix and the 64
/// contacts they fill.
const CVO_INV: u32 = 0x00;
const CVO_HITS: u32 = 0x40;
const CVO_LENT: u32 = CVO_HITS + CT_SIZE * MAX_CONTACTS as u32;
/// The parts' matrices the old frame held (at its bottom; Rust values here).
const MAX_PARTS: u32 = 24;

/// The game's zero vector (`t4vect_Zero`).
const ZERO_VECTOR: u32 = 0x004f_f120;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
#[cfg(test)]
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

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

/// A VU result as an FPU value (the bits move through `qmfc2` / `mtc1`) and back.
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

/// The four rows of the matrix at `mat`.
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ]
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

/// Call the guest function at `f` with the whole argument registers `a` (`a0`..`a3`, then
/// `t0`.. for the ones the callee reads; the others keep what they hold); its whole `v0`.
fn gcall_regs(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(a))?.v0)
}

/// Call the virtual method at `off` of the vtable `vt` of `obj` (`this` adjusted by the slot's
/// delta) with the arguments after `this`; its whole `v0`.
fn gvcall_regs(c: &mut Cpu, vt: u64, off: u32, obj: u64, a: &[u64]) -> R<u64> {
    let slot = VSlot::read(c, vt, off);
    let mut args = [0u64; 5];
    args[0] = slot.this(obj);
    args[1..1 + a.len()].copy_from_slice(a);
    gcall_regs(c, slot.func as u32, &args[..a.len().max(3) + 1])
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

// --- The functions. ----------------------------------------------------------------------------

/// `float OverlapList_FindClosestContact(list, volume, out*, flags)` (0x3342d0): collide the
/// volume against the list into (at most) 64 contacts, pick the one whose distance is closest
/// to the volume's reference distance (virtual slot 3 of the volume), copy it to `out` and
/// answer its distance; nothing hit: -1.
///
/// The reference is read once, the contact distances against it every time; a contact that is
/// exactly as close as the best so far wins the tie when it has an object and the best has
/// none, or both have one and its key is smaller, or (both world contacts) its surface key is
/// smaller. A negative count is a count with one contact to look at. The contacts are guest
/// memory lent to the volume collision.
pub fn overlap_list_find_closest_contact(
    c: &mut Cpu,
    list: u64,
    volume: u64,
    out: u64,
    flags: u64,
) -> R<FpuF32> {
    lend(c, CT_SIZE * MAX_CONTACTS as u32, |c, hits| {
        let count = gcall_regs(c, COLLIDE_VOLUME, &[list, volume, sx(hits), 0x40, flags])?;
        if count == 0 {
            return Ok(FpuF32(0xbf80_0000));
        }
        let count = count as i64;
        if count > MAX_CONTACTS as i64 {
            return Err(halt(c, "FindClosestContact: more than 64 contacts"));
        }
        let vt = c.lw((volume as u32).wrapping_add(VOLUME_VTABLE));
        gvcall_regs(c, vt, VT_REFERENCE_DISTANCE, volume, &[])?;
        let reference = FpuF32(c.f[0]);
        let mut best = (rdf(c, hits.wrapping_add(CT_DIST)) - reference).abs();
        let mut best_at = hits;
        let mut at = hits;
        let mut i = 1u32;
        while (i as i64) < count {
            at = at.wrapping_add(CT_SIZE);
            let d = (rdf(c, at.wrapping_add(CT_DIST)) - reference).abs();
            if d.lt(best) {
                best = d;
                best_at = at;
            } else if d.eq_s(best) && contact_wins_tie(c, at, best_at) {
                best_at = at;
            }
            i += 1;
        }
        let out_at = out as u32;
        for chunk in 0..4u32 {
            let (src, dst) = (
                best_at.wrapping_add(0x20 * chunk),
                out_at.wrapping_add(0x20 * chunk),
            );
            let lo = rdq(c, src);
            let hi = rdq(c, src.wrapping_add(0x10));
            wrq(c, dst, lo);
            wrq(c, dst.wrapping_add(0x10), hi);
        }
        Ok(rdf(c, out_at.wrapping_add(CT_DIST)))
    })
}

/// The tie-break of `FindClosestContact` between the contact at `hit` and the best so far at
/// `best` (keys compare unsigned): `hit` wins when it has an object and the best has none, or
/// both have one and its key is smaller; between two world contacts, when its surface key is
/// smaller.
fn contact_wins_tie(c: &mut Cpu, hit: u32, best: u32) -> bool {
    let object = rd32(c, hit.wrapping_add(CT_OBJECT));
    if object != 0 {
        let best_object = rd32(c, best.wrapping_add(CT_OBJECT));
        if best_object == 0 {
            return true;
        }
        let key = rd32(c, object.wrapping_add(OBJECT_KEY));
        let best_key = rd32(c, best_object.wrapping_add(OBJECT_KEY));
        return key < best_key;
    }
    if rd32(c, best.wrapping_add(CT_OBJECT)) != 0 {
        return false;
    }
    let best_surface = rd32(c, best.wrapping_add(CT_SURFACE));
    let surface = rd32(c, hit.wrapping_add(CT_SURFACE));
    let best_key = rd32(c, best_surface.wrapping_add(SURFACE_KEY));
    let key = rd32(c, surface.wrapping_add(SURFACE_KEY));
    key < best_key
}

/// `int OverlapList_FindNearestRail(list, pos*, out*, mask, f12 = r)` (0x334680): the query
/// box `pos -/+ (r, r, r, 0)` in lent memory, then every rail-like object of the list (rail
/// modifiers and flex rails always, plain rails when their instance flags pass `mask`) is asked
/// for its closest point to `pos`; the callees count the contacts and keep the nearest
/// distance in it. Answers the contact count.
pub fn overlap_list_find_nearest_rail(
    c: &mut Cpu,
    list: u64,
    pos: u64,
    out: u64,
    mask: u64,
    r: FpuF32,
) -> R<u64> {
    nearest_rail(c, list, Point::At(pos), out, mask, r)
}

/// The value core of `OverlapList_FindNearestRail` for typed callers (the rider's bones): the
/// position `pos` by value. The rail searches are still register-level and read the position
/// through a pointer: it is lent to them with this function's query buffers (at `+0x40`, past the
/// box, the extents and the cells they are handed), the accepted bridge of a buffer the typed
/// code fills and only register-level callees read. Answers the contact count.
pub fn overlap_list_find_nearest_rail_at(
    c: &mut Cpu,
    list: u64,
    pos: V4,
    out: u64,
    mask: u64,
    r: FpuF32,
) -> R<u64> {
    nearest_rail(c, list, Point::Value(pos), out, mask, r)
}

/// Where the rail searches find the position: the caller's pointer (handed on whole), or a value
/// lent to them with the query buffers.
#[derive(Clone, Copy)]
enum Point {
    At(u64),
    Value(V4),
}

/// The lent position in the query buffers (value core only).
const Q_POINT: u32 = 0x40;

/// The size of the rail hit record the rail point searches fill (`out`).
const RAIL_HIT_SIZE: u32 = 0x80;

/// `OverlapList_FindNearestRail` for typed callers (`Rider_ProbeRail`): the contact count and the
/// nearest rail point, the first four lanes of the hit record, as owned values. The record the
/// register-level rail searches fill is this function's own scratch (cleared first; the lanes are
/// only meaningful when the count is not zero, which is when a search stored a point). `pos` is a
/// vector the searches read, lent by the caller.
pub fn overlap_list_find_nearest_rail_hit(
    c: &mut Cpu,
    list: u64,
    pos: u64,
    mask: u64,
    r: FpuF32,
) -> R<(u64, V4)> {
    lend(c, RAIL_HIT_SIZE, |c, hit| {
        for off in (0..RAIL_HIT_SIZE).step_by(4) {
            wr32(c, hit.wrapping_add(off), 0);
        }
        let count = nearest_rail(c, list, Point::At(pos), sx(hit), mask, r)?;
        let point = rdq(c, hit);
        Ok((count, point))
    })
}

fn nearest_rail(c: &mut Cpu, list: u64, pos: Point, out: u64, mask: u64, r: FpuF32) -> R<u64> {
    let records = overlaps(
        c,
        list as u32,
        OverlapKind::Typed,
        "OverlapList_FindNearestRail",
    )?;
    // The radius stays in f12 across the per-object calls, as the old body left it (the callees
    // read it).
    c.f[12] = r.0;
    lend(c, Q_LENT, |c, frame| {
        let (min, max, ext) = (
            frame.wrapping_add(Q_BOX_MIN),
            frame.wrapping_add(Q_BOX_MAX),
            frame.wrapping_add(Q_EXT),
        );
        let (count_at, dist_at) = (frame.wrapping_add(Q_COUNT), frame.wrapping_add(Q_DIST));
        let (p, pos) = match pos {
            Point::At(at) => (rdq(c, at as u32), at),
            Point::Value(v) => {
                let at = frame.wrapping_add(Q_POINT);
                wrq(c, at, v);
                (v, sx(at))
            }
        };
        wrq(c, min, p);
        wrq(c, max, p);
        for off in [0, 4, 8] {
            wr32(c, ext.wrapping_add(off), r.0);
        }
        wr32(c, ext.wrapping_add(0xc), 0);
        wr32(c, count_at, 0);
        wr32(c, dist_at, 0);
        let low = vsub(rdq(c, min), rdq(c, ext));
        wrq(c, min, low);
        let high = vadd(rdq(c, max), rdq(c, ext));
        wrq(c, max, high);

        for at in records {
            let ty = rd32(c, at.wrapping_add(OBJ_TYPE));
            if ty == 2 || ty == 3 {
                let f = if ty == 2 {
                    RAIL_MODIFIER_FIND_CLOSEST_POINT
                } else {
                    FLEX_RAIL_FIND_CLOSEST_POINT
                };
                let data = c.lw(at.wrapping_add(OBJ_DATA));
                let args = [
                    data,
                    sx(frame),
                    sx(frame),
                    pos,
                    mask,
                    sx(count_at),
                    sx(dist_at),
                    out,
                ];
                gcall_regs(c, f, &args)?;
            } else if ty == 1 {
                let instance = rd32(c, at.wrapping_add(OBJ_INSTANCE));
                if c.lw(instance.wrapping_add(INSTANCE_FLAGS)) & mask != 0 {
                    let args = [sx(at), sx(frame), pos, sx(count_at), sx(dist_at), out];
                    gcall_regs(c, RAIL_FIND_NEAREST_POINT, &args)?;
                }
            }
        }
        Ok(c.lw(count_at))
    })
}

/// What `Collide_VolumeObject` keeps for its parts: the query volume and the node (whole
/// registers), the contact buffer, the collision type (1 plain, 2 box, 3 sphere tree), the part
/// filter, the bone matrices the instance supplies (none: the parts' matrices are computed
/// here) and the scale vector `(s, s, s, 1)`.
struct Collision {
    q: u64,
    node: u64,
    buf: u32,
    ty: u32,
    mode: u32,
    bone_mats: Option<u32>,
    scl: [FpuF32; 4],
}

/// How far the parts got: `k` counts the parts with a collision mesh of their own (the index
/// the world tables take), `n` the contacts written to the buffer.
struct Progress {
    k: u32,
    n: u32,
}

/// The matrix of part `i`: the instance's (read from guest RAM every time, the contact copies
/// may land on it) or the one computed for this call.
fn part_rows(c: &mut Cpu, col: &Collision, mats: &[[V4; 4]], i: u32) -> [V4; 4] {
    match col.bone_mats {
        Some(base) => rows_at(c, base.wrapping_add(i.wrapping_mul(0x40))),
        None => mats[i as usize],
    }
}

/// The matrix of part `i` times `v`; the matrix is read after `v` was computed.
fn part_mul(c: &mut Cpu, col: &Collision, mats: &[[V4; 4]], i: u32, v: V4) -> V4 {
    let rows = part_rows(c, col, mats, i);
    mat_mul(rows, v)
}

/// The part's surface id (`lh`: -1 undefined) from the collision record.
fn part_id(c: &mut Cpu, node: u32, i: u32) -> u64 {
    let rec = rd32(c, node.wrapping_add(NODE_RECORD));
    c.lh(rec
        .wrapping_add(REC_PARTS + PART_ID)
        .wrapping_add(i.wrapping_mul(REC_PART_SIZE)))
}

/// `int Collide_VolumeObject(Query* q, WorldNode* node, Contact* buf, int cap, int mode)`
/// (0x334888): collide the query volume with the parts of one world object and append the
/// contacts (0x80 bytes each, in the node's space) to `buf`; answers how many.
///
/// An instance with its own collision (virtual slot 0x130) handles the query itself (slot
/// 0x138, the whole result is the answer). Otherwise only the collision types 1 to 3 collide.
/// The parts' matrices come from the instance (its bone matrices, or one matrix instead of the
/// node's own) or are built here: the part's local matrix, translation scaled by the node's
/// scale, times its parent's (or the node's) matrix. Every part with a mesh passing the filter
/// (mode 2: parts with a surface id, mode 1: parts without) gets the volume moved into its space
/// (`inv`, the inverse of the part's matrix, and `1 / scale`), is tested against the mesh, the
/// volume's contacts are moved back to the node's space and copied to `buf` with the node, the
/// part, the surface id and the sphere tree filled in.
pub fn collide_volume_object(
    c: &mut Cpu,
    q: u64,
    node: u64,
    buf: u64,
    cap: u64,
    mode: u64,
) -> R<u64> {
    let node_at = node as u32;
    let (buf, mode) = (buf as u32, mode as u32);
    let mut obj = c.lw(node_at.wrapping_add(NODE_OBJECT));
    if obj != 0 {
        let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
        if gvcall_regs(c, vt, VT_OWN_COLLISION, obj, &[])? != 0 {
            obj = c.lw(node_at.wrapping_add(NODE_OBJECT));
            let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
            return gvcall_regs(c, vt, VT_COLLIDE_OWN, obj, &[q, sx(buf), cap, sx(mode)]);
        }
    }
    let record = rd32(c, node_at.wrapping_add(NODE_RECORD));
    let ty = rd32(c, record);
    if !matches!(ty, 1..=3) {
        return Ok(0);
    }
    let obj = c.lw(node_at.wrapping_add(NODE_OBJECT));
    let mut matrix = node_at.wrapping_add(NODE_MATRIX);
    let mut bone_mats = None;
    if obj != 0 {
        let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
        if gvcall_regs(c, vt, VT_HAS_BONES, obj, &[])? != 0 {
            let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
            let m = gvcall_regs(c, vt, VT_BONE_MATRICES, obj, &[node])?;
            bone_mats = Some(m as u32);
        } else {
            let vt = c.lw((obj as u32).wrapping_add(OBJ_VTABLE));
            matrix = gvcall_regs(c, vt, VT_MATRIX, obj, &[node])? as u32;
        }
    }
    let parts = rd32(c, node_at.wrapping_add(NODE_PARTS));
    let scale = rdf(c, node_at.wrapping_add(NODE_SCALE));
    let bones = rd32(c, parts.wrapping_add(PT_BONES));
    if (c.lw(parts.wrapping_add(PT_COUNT)) as i64) <= 0 {
        return Ok(0);
    }
    let col = Collision {
        q,
        node,
        buf,
        ty,
        mode,
        bone_mats,
        scl: [scale, scale, scale, FpuF32::ONE],
    };
    lend(c, CVO_LENT, |c, frame| {
        let mut mats = [[[VuF32(0); 4]; 4]; MAX_PARTS as usize];
        let mut progress = Progress { k: 0, n: 0 };
        let mut i = 0u32;
        let mut bone = bones;
        loop {
            if col.bone_mats.is_none() {
                build_part_matrix(c, &col, &mut mats, matrix, i, bone)?;
            }
            collide_part(c, &col, &mats, frame, i, bone, &mut progress)?;
            i = i.wrapping_add(1);
            bone = bone.wrapping_add(BONE_SIZE);
            if (i as i32 as i64) >= c.lw(parts.wrapping_add(PT_COUNT)) as i64 {
                break;
            }
        }
        Ok(sx(progress.n))
    })
}

/// The matrix of part `i` when the instance gives none: its local matrix with the translation
/// scaled, times the matrix of its parent part (or the node's matrix at `root`).
fn build_part_matrix(
    c: &mut Cpu,
    col: &Collision,
    mats: &mut [[V4; 4]],
    root: u32,
    i: u32,
    bone: u32,
) -> R<()> {
    if i >= MAX_PARTS {
        return Err(halt(c, "Collide_VolumeObject: more than 24 parts"));
    }
    let parent = rd32(c, bone.wrapping_add(BN_PARENT));
    let outer = if parent == u32::MAX {
        rows_at(c, root)
    } else if parent < i {
        mats[parent as usize]
    } else {
        return Err(halt(
            c,
            "Collide_VolumeObject: part parent is not an earlier part",
        ));
    };
    let local = rd32(c, bone.wrapping_add(BN_LOCAL));
    let rows = [
        rdq(c, local),
        rdq(c, local.wrapping_add(0x10)),
        rdq(c, local.wrapping_add(0x20)),
    ];
    let t = rdq(c, local.wrapping_add(0x30));
    let moved: V4 = std::array::from_fn(|l| vu(fp(t[l]) * col.scl[l]));
    mats[i as usize] = [
        mat_mul(outer, rows[0]),
        mat_mul(outer, rows[1]),
        mat_mul(outer, rows[2]),
        mat_mul(outer, moved),
    ];
    Ok(())
}

/// One part of `Collide_VolumeObject`: filter it, move the volume into its space, test its mesh
/// and append the contacts.
fn collide_part(
    c: &mut Cpu,
    col: &Collision,
    mats: &[[V4; 4]],
    frame: u32,
    i: u32,
    bone: u32,
    progress: &mut Progress,
) -> R<()> {
    let node = col.node as u32;
    if rd32(c, bone.wrapping_add(BN_MESH)) == 0 {
        return Ok(());
    }
    let undefined = part_id(c, node, i) == u64::MAX;
    if (col.mode == 2 && undefined) || (col.mode == 1 && !undefined) {
        if col.ty != 2 {
            progress.k = progress.k.wrapping_add(1);
        }
        return Ok(());
    }
    let (inv_at, hits) = (frame.wrapping_add(CVO_INV), frame.wrapping_add(CVO_HITS));

    // The part's matrix, inverted as a rigid motion: the rotation transposed, the translation
    // `-t * R^T`.
    let mut inv = part_rows(c, col, mats, i);
    for (a, b) in [((0, 1), (1, 0)), ((0, 2), (2, 0)), ((1, 2), (2, 1))] {
        let t = inv[a.0][a.1];
        inv[a.0][a.1] = inv[b.0][b.1];
        inv[b.0][b.1] = t;
    }
    let mut negated = vscale(inv[3], NEG_ONE);
    negated[3] = VuF32::ZERO;
    let t = mat_mul(inv, negated);
    inv[3] = [t[0], t[1], t[2], VuF32::ONE];
    for (r, row) in inv.into_iter().enumerate() {
        wrq(c, inv_at.wrapping_add(0x10 * r as u32), row);
    }
    let mut tri = 0u32;
    let mut inum = 0u64;
    c.f[12] = FpuF32::ONE.div(rdf(c, node.wrapping_add(NODE_SCALE))).0;

    let q = col.q;
    let qt = c.lw((q as u32).wrapping_add(VOLUME_VTABLE));
    gvcall_regs(c, qt, VT_TRANSFORM, q, &[sx(inv_at)])?;
    let qt = c.lw((q as u32).wrapping_add(VOLUME_VTABLE));
    let mesh = c.lw(bone.wrapping_add(BN_MESH));
    if col.ty == 2 {
        let max = sx((mesh as u32).wrapping_add(MESH_MAX));
        inum = gvcall_regs(c, qt, VT_BOX_INT, q, &[mesh, max, sx(hits), 0x40])?;
    } else {
        let max = sx((mesh as u32).wrapping_add(MESH_MAX));
        if gvcall_regs(c, qt, VT_IN_BOX, q, &[mesh, max])? != 0 {
            let world = c.lw((c.g[GP][0] as u32).wrapping_add(GP_WORLD));
            if col.ty == 3 {
                let info = gcall_regs(c, WORLD_GET_POLY_MODEL_INFO, &[world, col.node, 0, 0])?;
                let tree = gcall_regs(c, WORLD_GET_SPHERE_TREE_AT, &[info, sx(progress.k), 0, 0])?;
                tri = tree as u32;
                let qt = c.lw((q as u32).wrapping_add(VOLUME_VTABLE));
                inum = gvcall_regs(c, qt, VT_SPHERE_TREE_INT, q, &[tree, sx(hits), 0x40])?;
            } else {
                let info = gcall_regs(c, WORLD_GET_SPHERE_TREE_INFO, &[world, col.node, 0, 0])?;
                let model = gcall_regs(c, WORLD_GET_TABLE_ENTRY, &[info, sx(progress.k), 0, 0])?;
                let mesh = c.lw(bone.wrapping_add(BN_MESH));
                let flag = c.lw((mesh as u32).wrapping_add(MESH_FLAGS)) & 1;
                inum = gcall_regs(c, MESH_LEAF_TRIANGLES, &[q, model, flag, sx(hits), 0x40])?;
            }
        }
        progress.k = progress.k.wrapping_add(1);
    }
    let qt = c.lw((q as u32).wrapping_add(VOLUME_VTABLE));
    gvcall_regs(c, qt, VT_UNTRANSFORM, q, &[])?;

    let inum = inum as i64;
    if inum > MAX_CONTACTS as i64 {
        return Err(halt(c, "Collide_VolumeObject: more than 64 contacts"));
    }
    for j in 0..inum.max(0) as u32 {
        let dst = (progress.n << 7).wrapping_add(col.buf);
        append_contact(c, col, mats, hits.wrapping_add(CT_SIZE * j), dst, i, tri);
        progress.n = progress.n.wrapping_add(1);
    }
    Ok(())
}

/// Move the contact at `src` (in the part's space) to the node's space and append it at `dst`:
/// the normal by the part's matrix, the position scaled and by the part's matrix, then the
/// node, part, surface id and the sphere tree. The stores keep the old order (`dst` may alias
/// the part's matrix or the zero vector).
fn append_contact(
    c: &mut Cpu,
    col: &Collision,
    mats: &[[V4; 4]],
    src: u32,
    dst: u32,
    i: u32,
    tri: u32,
) {
    let node = col.node as u32;
    let normal = rdq(c, src.wrapping_add(0x10));
    let normal = part_mul(c, col, mats, i, normal);
    wrq(c, src.wrapping_add(0x10), normal);
    for chunk in 0..4u32 {
        let (s, d) = (
            src.wrapping_add(0x20 * chunk),
            dst.wrapping_add(0x20 * chunk),
        );
        let lo = rdq(c, s);
        let hi = rdq(c, s.wrapping_add(0x10));
        wrq(c, d, lo);
        wrq(c, d.wrapping_add(0x10), hi);
    }
    let pos: V4 = std::array::from_fn(|l| {
        let p = rdf(c, dst.wrapping_add(4 * l as u32));
        vu(p * col.scl[l])
    });
    let pos = part_mul(c, col, mats, i, pos);
    wr32(c, dst.wrapping_add(0x44), 1);
    wrq(c, dst, pos);
    wr32(c, dst.wrapping_add(0x50), node);
    wr32(c, dst.wrapping_add(0x5c), i);
    wr32(c, dst.wrapping_add(0x4c), u32::MAX);
    wr32(c, dst.wrapping_add(0x48), tri);
    let zero = rdq(c, ZERO_VECTOR);
    wrq(c, dst.wrapping_add(0x20), zero);
    let zero = rdq(c, ZERO_VECTOR);
    wr32(c, dst.wrapping_add(0x54), 0);
    wrq(c, dst.wrapping_add(0x30), zero);
    let id = part_id(c, node, i);
    if id != u64::MAX {
        wr32(c, dst.wrapping_add(0x4c), id as u32);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_overlap_list_find_closest_contact(c: &mut Cpu) {
    adapt(c, e_overlap_list_find_closest_contact)
}

fn e_overlap_list_find_closest_contact(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(overlap_list_find_closest_contact(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_overlap_list_find_nearest_rail(c: &mut Cpu) {
    adapt(c, e_overlap_list_find_nearest_rail)
}

fn e_overlap_list_find_nearest_rail(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(overlap_list_find_nearest_rail(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.f(0),
    )?))
}

fn a_collide_volume_object(c: &mut Cpu) {
    adapt(c, e_collide_volume_object)
}

fn e_collide_volume_object(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(collide_volume_object(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// OverlapList_FindClosestContact called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_overlap_list_find_closest_contact(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003342d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_overlap_list_find_closest_contact)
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
        let r = overlap_list_find_closest_contact(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        if let Ok(v) = r {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// OverlapList_FindNearestRail called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_overlap_list_find_nearest_rail(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00334680;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_overlap_list_find_nearest_rail)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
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
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = overlap_list_find_nearest_rail(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0033_42d0,
        a_overlap_list_find_closest_contact,
        "OverlapList_FindClosestContact",
    ),
    (
        0x0033_4680,
        a_overlap_list_find_nearest_rail,
        "OverlapList_FindNearestRail",
    ),
    (0x0033_4888, a_collide_volume_object, "Collide_VolumeObject"),
];

// --- Tests. -------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fill};
    use ssx3_game_base::race::OverlapList;

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x8270;
    const MAGIC: u32 = 0x5e0a_0027;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count, the call counter
    // of each fake id, the scripts (16 u64 answers per id; the rail fakes' distance floats at
    // `id + 16`), the scene and the journal (256 records of 0x100 bytes).
    const CNT: u32 = DATA + 0x1_0000;
    /// [`BY_VALUE`] here: the rail fakes journal the 16 bytes behind the position pointer instead
    /// of the pointer (the value core lends the position with its query buffers).
    const POS_MODE: u32 = DATA + 0x1_0008;
    const BY_VALUE: u32 = 0x5e0a_b1e5;
    const COUNTERS: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const ANS: u32 = DATA + 0x1_1000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    const ID_COLLIDE_VOLUME: u32 = 1;
    const ID_OWN_COLLISION: u32 = 2;
    const ID_COLLIDE_OWN: u32 = 3;
    const ID_HAS_BONES: u32 = 4;
    const ID_BONE_MATS: u32 = 5;
    const ID_MATRIX: u32 = 6;
    const ID_TRANSFORM: u32 = 7;
    const ID_UNTRANSFORM: u32 = 8;
    const ID_SPHERE_INT: u32 = 9;
    const ID_BOX_INT: u32 = 10;
    const ID_IN_BOX: u32 = 11;
    const ID_REF_DIST: u32 = 12;
    const ID_MODIFIER: u32 = 13;
    const ID_FLEX: u32 = 14;
    const ID_RAIL: u32 = 15;
    const ID_MESH_LEAF: u32 = 16;
    const ID_SPHERE_INFO: u32 = 17;
    const ID_POLY_INFO: u32 = 18;
    const ID_TREE_AT: u32 = 19;
    const ID_TABLE_ENTRY: u32 = 20;
    const IDS: u32 = 32;

    // The virtual method targets (their override slots are hooked to the fakes): real
    // implementations of each interface, each from a real class vtable, the registers each
    // entry body consumes noted (`fwd`: passed on untouched to a nested virtual call).
    // The instance node's slots (`cInstanceNode` layout):
    //   0x130 `cMoveNode_hasIntersect`: `a0`.
    //   0x138 `cFlexBridgeNode_intersect`: `a0`, `a1`, `a2`, `a3`, `t0` (`t0 & 2`).
    //   0xd0 `cFloatingNode_hasAnimMats`: nothing (always true).
    //   0xe0 `cMoveNode_getInstAnimMats`: `a0`, `a1` fwd.
    //   0xc8 `cMoveNode_getRootTransform1`: `a0`, `a1` fwd.
    const FN_OWN_COLLISION: u32 = 0x0035_6a28;
    const FN_COLLIDE_OWN: u32 = 0x0034_7268;
    const FN_HAS_BONES: u32 = 0x0036_17b0;
    const FN_BONE_MATS: u32 = 0x0035_60c0;
    const FN_MATRIX: u32 = 0x0035_6128;
    // The query volume's slots (the `cWorldSphTree` vtable at 0x48e5f0):
    //   +0x08 Transform `0x330710`: `a0`, `a1`, `f12`.
    //   +0x10 UnTransform `0x330778`: `a0`.
    //   +0x18 GetIdealParam `0x3306d8`: `a0` (the answer in `f0`).
    //   +0x30 IsSphTreeInt `0x3308c8`: `a0`, `a2`, `a1` fwd (`a3` is overwritten, but journalled: the typed side
    //     passes it).
    //   +0x38 IsBoxInt `0x330950`: `a0`, `a3`, `a1` and `a2` fwd (`t0` is overwritten, but journalled: the
    //     typed side passes it).
    //   +0x48 IsInBoxTransformed `0x330540`: `a0`, `a1`, `a2`.
    const FN_TRANSFORM: u32 = 0x0033_0710;
    const FN_UNTRANSFORM: u32 = 0x0033_0778;
    const FN_REF_DIST: u32 = 0x0033_06d8;
    const FN_SPHERE_INT: u32 = 0x0033_08c8;
    const FN_BOX_INT: u32 = 0x0033_0950;
    const FN_IN_BOX: u32 = 0x0033_0540;

    // The scene: the overlap list and its objects, the volume, the query, the node with its
    // instance, part table, bones, collision record, meshes and matrices, the contact pools.
    const LIST: u32 = DATA + 0x1_c000;
    const OBJS: u32 = DATA + 0x1_4400;
    const INSTS: u32 = DATA + 0x1_4c00;
    const POSQ: u32 = DATA + 0x1_4e00;
    const OUT: u32 = DATA + 0x1_4f00;
    const VOLUME: u32 = DATA + 0x1_5000;
    const VOLVT: u32 = DATA + 0x1_5100;
    const QUERY: u32 = DATA + 0x1_5200;
    const QVT: u32 = DATA + 0x1_5300;
    const NODE: u32 = DATA + 0x1_5400;
    const INST_OBJ: u32 = DATA + 0x1_5500;
    const OVT: u32 = DATA + 0x1_5600;
    const TBL: u32 = DATA + 0x1_5800;
    const BONES: u32 = DATA + 0x1_5900;
    const REC: u32 = DATA + 0x1_5b00;
    const MESHES: u32 = DATA + 0x1_5d00;
    const LOCALS: u32 = DATA + 0x1_5f00;
    const BONEMATS: u32 = DATA + 0x1_6200;
    const MATP: u32 = DATA + 0x1_6900;
    const CTOBJ: u32 = DATA + 0x1_9000;
    const CTSURF: u32 = DATA + 0x1_9800;
    const HITSRC: u32 = DATA + 0x2_0000;
    const CBUF: u32 = DATA + 0x2_4000;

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
    // uses as an address or a `lw` / `sw` operand has no upper half to carry), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // The registers a call gets: `a0`..`a3`, `t0`..`t3`.
    fn call_args(c: &mut Cpu, a: [u64; 8]) {
        for (reg, v) in ARG_REGS.into_iter().zip(a) {
            c.g[reg][0] = v;
        }
    }

    fn put_floats(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for i in 0..n {
            let w = small_f(r);
            c.bus.write32(at + 4 * i, w);
        }
    }

    fn put_ans(c: &mut Cpu, id: u32, n: u32, v: u64) {
        c.bus.write64(ANS + 0x80 * id + 8 * n, v);
    }

    // One virtual slot `{ short delta; short junk; fn }` at `vt + off`: the delta from a few
    // values (the `this` the callee gets shows it), noise in the other halfword.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, func: u32) {
        let delta = pick(r, &[0u16, 8, 0xfff8, 0x10, 0xffe0]);
        let noise = r.next_u32() << 16;
        c.bus.write32(vt + off, delta as u32 | noise);
        c.bus.write32(vt + off + 4, func);
    }

    // A scripted contact count: zero, a negative one, or a few; capped at `cap`.
    fn count_script(r: &mut Rng, cap: i64) -> u64 {
        let v = match r.next_u32() % 10 {
            0..=2 => 0,
            3 => -1 - (r.next_u32() % 2) as i64,
            _ => (r.next_u32() % 7) as i64,
        };
        v.min(cap) as u64
    }

    // The pool of contacts the fakes copy into the callers' buffers: random words, the
    // distances from the small pool, the object (or none) and surface pointers into their pools
    // (the tie-break reads the keys behind them: equal, small and above 2^31).
    fn hit_pool(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, HITSRC, 16 * 0x20);
        for j in 0..16u32 {
            let at = HITSRC + CT_SIZE * j;
            let dist = small_f(r);
            c.bus.write32(at + CT_DIST, dist);
            let object = if r.next_u32() % 3 == 0 {
                0
            } else {
                CTOBJ + 0x100 * (r.next_u32() % 8)
            };
            c.bus.write32(at + CT_OBJECT, object);
            c.bus
                .write32(at + CT_SURFACE, CTSURF + 0x200 * (r.next_u32() % 8));
        }
        let keys = [0u32, 1, 2, 3, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
        for k in 0..8u32 {
            let key = pick(r, &keys);
            c.bus.write32(CTOBJ + 0x100 * k + OBJECT_KEY, key);
            let key = pick(r, &keys);
            c.bus.write32(CTSURF + 0x200 * k + SURFACE_KEY, key);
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

    // One journal record (0x100 bytes): the fake's id and the argument registers its real callee
    // reads (the first `a` of `a0`..`a3`, the first `t` of `t0`..`t3`, whole 64 bits; the others
    // are not recorded: a stale register the callee never reads may differ), `f12` when it is
    // read. The two sides must write the same record. Further words (`+0x50..`) are the fake's own.
    fn journal(c: &mut Cpu, id: u32, a: usize, t: usize, f12: bool) -> u32 {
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
            let v = if read { token(c.g[reg][0]) } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        at
    }

    /// A register value, or one token for a pointer into the frames below the fixture's `sp`
    /// (the two sides lay them out differently), as [`fakes::boundary`] counts them.
    fn token(v: u64) -> u64 {
        crate::difftest::vectors::value_or_stack(v, &(STACK - 0x4000..STACK))
    }

    // Journal the call, and the scripted answer (and its index) of fake `id`.
    fn serve(c: &mut Cpu, id: u32, a: usize, t: usize, f12: bool) -> (u32, u64, u32) {
        let at = journal(c, id, a, t, f12);
        let n = next(c, COUNTERS + 4 * id);
        let v = c.bus.read64(ANS + 0x80 * id + 8 * n);
        (at, v, n)
    }

    // Copy `n` contacts from the pool (starting at entry `shift`) to `buf`.
    fn put_hits(c: &mut Cpu, buf: u32, n: u32, shift: u32) {
        for j in 0..n {
            let src = HITSRC + CT_SIZE * ((shift + j) % 16);
            for w in 0..0x20 {
                let v = c.bus.read32(src + 4 * w);
                c.bus.write32(buf + CT_SIZE * j + 4 * w, v);
            }
        }
    }

    // `OverlapList_CollideVolume` (reads `a0`..`a3`, `t0`): at least one contact when the count
    // is not zero (the closest search reads the first even for a negative count).
    fn body_collide_volume(c: &mut Cpu) {
        let (_, v, n) = serve(c, ID_COLLIDE_VOLUME, 4, 1, false);
        let buf = c.g[A2][0] as u32;
        let k = if v == 0 {
            0
        } else {
            (v as i64).clamp(1, 64) as u32
        };
        put_hits(c, buf, k, n);
        answer(c, v)
    }

    // `hasIntersect` (`cMoveNode_hasIntersect` reads `a0`): a scripted 64-bit answer.
    fn body_own_collision(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_OWN_COLLISION, 1, 0, false);
        answer(c, v)
    }

    // `intersect` (`cFlexBridgeNode_intersect` reads `a0`..`a3`, `t0`).
    fn body_collide_own(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_COLLIDE_OWN, 4, 1, false);
        answer(c, v)
    }

    // `hasAnimMats` (`cFloatingNode_hasAnimMats` reads no register: `a0` is journalled as the
    // `this` the call site always sets).
    fn body_has_bones(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_HAS_BONES, 1, 0, false);
        answer(c, v)
    }

    // `getInstAnimMats` and `getRootTransform1` (the `cMoveNode` ones read `a0` and pass `a1` on
    // untouched): a scripted pointer.
    fn body_bone_mats(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_BONE_MATS, 2, 0, false);
        answer(c, v)
    }

    fn body_matrix(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_MATRIX, 2, 0, false);
        answer(c, v)
    }

    // `Transform` of `cWorldSphTree` (reads `a0`, `a1`, `f12`): logs the four rows at `a1`.
    fn body_transform(c: &mut Cpu) {
        let (at, v, _) = serve(c, ID_TRANSFORM, 2, 0, true);
        let inv = c.g[A1][0] as u32;
        for row in 0..4 {
            let q = c.bus.read128(inv + 0x10 * row);
            c.bus.write128(at + 0x50 + 0x10 * row, q);
        }
        answer(c, v)
    }

    // `UnTransform` (reads `a0`).
    fn body_untransform(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_UNTRANSFORM, 1, 0, false);
        answer(c, v)
    }

    // `IsSphTreeInt` (reads `a0`, `a2`, passes `a1` on; `a3` is overwritten but journalled with
    // the others): contacts into `a2`, their count.
    fn body_sphere_int(c: &mut Cpu) {
        let (_, v, n) = serve(c, ID_SPHERE_INT, 4, 0, false);
        let buf = c.g[A2][0] as u32;
        put_hits(c, buf, (v as i64).clamp(0, 64) as u32, n);
        answer(c, v)
    }

    // `IsBoxInt` (reads `a0`, `a3`, passes `a1`, `a2` on; `t0` is overwritten but journalled
    // with the others): contacts into `a3`, their count.
    fn body_box_int(c: &mut Cpu) {
        let (_, v, n) = serve(c, ID_BOX_INT, 4, 1, false);
        let buf = c.g[A3][0] as u32;
        put_hits(c, buf, (v as i64).clamp(0, 64) as u32, n);
        answer(c, v)
    }

    // The mesh leaf triangles (reads `a0`..`a3`, `t0`): contacts into `a3`, their count.
    fn body_mesh_leaf(c: &mut Cpu) {
        let (_, v, n) = serve(c, ID_MESH_LEAF, 4, 1, false);
        let buf = c.g[A3][0] as u32;
        put_hits(c, buf, (v as i64).clamp(0, 64) as u32, n);
        answer(c, v)
    }

    // `IsInBoxTransformed` (reads `a0`..`a2`): a scripted 64-bit answer.
    fn body_in_box(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_IN_BOX, 3, 0, false);
        answer(c, v)
    }

    // `GetIdealParam` (reads `a0`): a scripted float in `f0`.
    fn body_ref_dist(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_REF_DIST, 1, 0, false);
        c.f[0] = v as u32;
        answer(c, 0)
    }

    // A rail closest-point search: logs the box, the extent and the count and distance cells
    // as the callee finds them, then writes a scripted count, distance and word (`out`). In the
    // value core's test the position (`pos_reg`) is journalled as the 16 bytes it points at.
    fn rail_body(c: &mut Cpu, id: u32, t: usize, pos_reg: usize, regs: [usize; 3]) {
        let (at, v, n) = serve(c, id, 4, t, false);
        if c.bus.read32(POS_MODE) == BY_VALUE {
            let pos = c.g[pos_reg][0] as u32;
            let (lo, hi) = (c.bus.read64(pos), c.bus.read64(pos.wrapping_add(8)));
            c.bus.write64(at + 8 + 8 * (pos_reg - A0) as u32, lo);
            c.bus.write64(at + 0x90, hi);
        }
        let frame = c.g[A1][0] as u32;
        for (k, off) in [0u32, 0x10, 0x20].into_iter().enumerate() {
            let q = c.bus.read128(frame + off);
            c.bus.write128(at + 0x50 + 0x10 * k as u32, q);
        }
        let [count_at, dist_at, out_at] = regs.map(|reg| c.g[reg][0] as u32);
        let seen = c.bus.read32(count_at) as u64 | (c.bus.read32(dist_at) as u64) << 32;
        c.bus.write64(at + 0x80, seen);
        let dist = c.bus.read32(ANS + 0x80 * (id + 16) + 8 * n);
        c.bus.write32(count_at, (v & 0xff) as u32);
        c.bus.write32(dist_at, dist);
        c.bus.write32(out_at, (v >> 16) as u32);
        answer(c, 0)
    }

    // The rail modifier and flex rail searches read `a0`..`a3`, `t0`..`t3` (count `t1`,
    // distance `t2`, out `t3`); the plain rail's reads `a0`..`a3`, `t0`, `t1` (count `a3`,
    // distance `t0`, out `t1`).
    // The position is `a3` for the first two, `a2` for the plain rail.
    fn body_modifier(c: &mut Cpu) {
        rail_body(c, ID_MODIFIER, 4, A3, [T1, T2, T3])
    }

    fn body_flex(c: &mut Cpu) {
        rail_body(c, ID_FLEX, 4, A3, [T1, T2, T3])
    }

    fn body_rail(c: &mut Cpu) {
        rail_body(c, ID_RAIL, 2, A2, [A3, T0, T1])
    }

    // The world table lookups (read `a0`, `a1`): scripted 64-bit answers.
    fn body_sphere_info(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_SPHERE_INFO, 2, 0, false);
        answer(c, v)
    }

    fn body_poly_info(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_POLY_INFO, 2, 0, false);
        answer(c, v)
    }

    fn body_tree_at(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_TREE_AT, 2, 0, false);
        answer(c, v)
    }

    fn body_table_entry(c: &mut Cpu) {
        let (_, v, _) = serve(c, ID_TABLE_ENTRY, 2, 0, false);
        answer(c, v)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_collide_volume body_collide_volume s11 OVERRIDE_00333EF8 f_00333ef8__generated;
        fake_own_collision body_own_collision s11 OVERRIDE_00356A28 f_00356a28__generated;
        fake_collide_own body_collide_own s11 OVERRIDE_00347268 f_00347268__generated;
        fake_has_bones body_has_bones s12 OVERRIDE_003617B0 f_003617b0__generated;
        fake_bone_mats body_bone_mats s11 OVERRIDE_003560C0 f_003560c0__generated;
        fake_matrix body_matrix s11 OVERRIDE_00356128 f_00356128__generated;
        fake_transform body_transform s11 OVERRIDE_00330710 f_00330710__generated;
        fake_untransform body_untransform s11 OVERRIDE_00330778 f_00330778__generated;
        fake_sphere_int body_sphere_int s11 OVERRIDE_003308C8 f_003308c8__generated;
        fake_box_int body_box_int s11 OVERRIDE_00330950 f_00330950__generated;
        fake_in_box body_in_box s11 OVERRIDE_00330540 f_00330540__generated;
        fake_ref_dist body_ref_dist s11 OVERRIDE_003306D8 f_003306d8__generated;
        fake_modifier body_modifier s11 OVERRIDE_0035C698 f_0035c698__generated;
        fake_flex body_flex s11 OVERRIDE_00348290 f_00348290__generated;
        fake_rail body_rail s11 OVERRIDE_00335128 f_00335128__generated;
        fake_mesh_leaf body_mesh_leaf s10 OVERRIDE_0032C0F8 f_0032c0f8__generated;
        fake_sphere_info body_sphere_info s13 OVERRIDE_003A6CC8 f_003a6cc8__generated;
        fake_poly_info body_poly_info s13 OVERRIDE_003A6CD8 f_003a6cd8__generated;
        fake_tree_at body_tree_at s13 OVERRIDE_003A6CE8 f_003a6ce8__generated;
        fake_table_entry body_table_entry s13 OVERRIDE_003A6D00 f_003a6d00__generated;
    }

    // A scrambled machine at `entry`, the fakes armed, the counters cleared, then `fix`.
    fn run(
        typed: fn(&mut Cpu),
        entry: u32,
        skip: &[std::ops::Range<u32>],
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                c.bus.write32(CNT, 0);
                for id in 0..IDS {
                    c.bus.write32(COUNTERS + 4 * id, 0);
                }
                fix(c, &mut r);
            },
            fakes::kernel_map,
            skip,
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

    wrapped_f0!(new_closest, a_overlap_list_find_closest_contact);
    wrapped_v0!(new_rail, a_overlap_list_find_nearest_rail);
    wrapped_v0!(core_rail, a_rail_at);
    wrapped_v0!(new_object, a_collide_volume_object);

    // --- OverlapList_FindClosestContact. -------------------------------------------------------------

    // Branches: no contact (-1.0, `out` untouched); one contact, a negative count (one contact
    // all the same: the first is always read), several, and 64 (a full frame) on one seed in
    // twelve; the volume's reference distance (slot delta 0, 8 and -8, junk in the other
    // halfword) read before the contact distances; distances and the reference from the small
    // pool so that equal gaps tie: both with an object (the smaller key wins, keys compared
    // unsigned: equal, small and above 2^31), the new one only, the old one only, neither (the
    // surface keys decide); `out` 16-byte copies from an address 0, 4, 8 or 12 words past the
    // quadword (the copy ignores the low bits, the distance read does not); `list`, `volume` and
    // `flags` as whole 64-bit words (journalled).
    #[test]
    fn overlap_list_find_closest_contact_boundary() {
        run(
            new_closest,
            0x0033_42d0,
            &[STACK - 0x2100..STACK],
            &|c, r| {
                hit_pool(c, r);
                c.bus.write32(VOLUME + VOLUME_VTABLE, VOLVT);
                put_slot(c, r, VOLVT, VT_REFERENCE_DISTANCE, FN_REF_DIST);
                let big = r.next_u32() % 12 == 0;
                for n in 0..16 {
                    let count = if big && n == 0 {
                        64
                    } else {
                        count_script(r, 6)
                    };
                    put_ans(c, ID_COLLIDE_VOLUME, n, count);
                    let reference = small_f(r);
                    put_ans(c, ID_REF_DIST, n, reference as u64);
                }
                let out = OUT + 4 * (r.next_u32() % 4);
                let regs = [
                    LIST as u64 | high(r),
                    VOLUME as u64 | high(r),
                    out as u64 | high(r),
                    word64(r),
                    0,
                    0,
                    0,
                    0,
                ];
                call_args(c, regs);
            },
        );
    }

    // --- OverlapList_FindNearestRail. ----------------------------------------------------------------

    // Branches: an empty list (nothing called, count 0) and one to eight objects of every type
    // (rail modifier, flex rail, plain rail, and others: nothing); the plain rail only when its
    // instance flags pass the mask, as a whole 64-bit AND (flags with the top bit set against
    // `1 << 40`, `-1`, small masks, zero); the box `pos -/+ r` (small and edge floats) as the
    // callees see it in the frame, with the count and distance cells cleared; a callee that writes
    // a scripted count, distance and word; `f12 = r` untouched;
    // `list`, `pos`, `out` and `mask` as whole 64-bit words.
    #[test]
    fn overlap_list_find_nearest_rail_boundary() {
        run(new_rail, 0x0033_4680, &[], &|c, r| {
            rail_fixture(c, r, POSQ, 0)
        });
    }

    /// The typed side of the value core's boundary: the position read here (a quadword, as the
    /// entry reads it) and handed to `overlap_list_find_nearest_rail_at` by value.
    fn a_rail_at(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let pos = rdq(c, c.g[A1][0] as u32);
        let r = overlap_list_find_nearest_rail_at(
            c,
            arg64(c, 0),
            pos,
            arg64(c, 2),
            arg64(c, 3),
            farg(c, 0),
        );
        done(c, ra, r);
    }

    /// The position for the value core's boundary: in the stack window (below both sides'
    /// frames), so the pointer the old body hands on and the one the core lends count as equal;
    /// the fakes journal what they point at.
    const POS_STACK: u32 = STACK - 0x3000;

    // The same scenes as the entry's, the old body against the value core.
    #[test]
    fn overlap_list_find_nearest_rail_at_boundary() {
        run(core_rail, 0x0033_4680, &[], &|c, r| {
            rail_fixture(c, r, POS_STACK, BY_VALUE)
        });
    }

    fn rail_fixture(c: &mut Cpu, r: &mut Rng, pos: u32, mode: u32) {
        fill(c, r, LIST, 0x2c0);
        let n = r.next_u32() % 9;
        c.object::<OverlapList>(LIST).typed_count = n;
        for k in 0..8 {
            let item = OBJS + 0x100 * (r.next_u32() % 8);
            c.object::<OverlapList>(LIST).typed[k] = item;
        }
        for k in 0..8u32 {
            let o = OBJS + 0x100 * k;
            let ty = pick(r, &[1u32, 1, 2, 2, 3, 3, 0, 4, 0x8000_0002]);
            c.bus.write32(o + OBJ_TYPE, ty);
            let data = r.next_u32();
            c.bus.write32(o + OBJ_DATA, data);
            let inst = INSTS + 0x40 * (r.next_u32() % 8);
            c.bus.write32(o + OBJ_INSTANCE, inst);
            let word = r.next_u32();
            let flags = pick(r, &[0u32, 1, 0x8000_0000, 0xffff_ffff, 0x1_0000, word]);
            c.bus.write32(INSTS + 0x40 * k + INSTANCE_FLAGS, flags);
        }
        for id in [ID_MODIFIER, ID_FLEX, ID_RAIL] {
            for n in 0..16 {
                let count = (r.next_u32() % 6) as u64;
                let word = r.next_u32() as u64;
                put_ans(c, id, n, count | word << 16);
                let dist = small_f(r);
                put_ans(c, id + 16, n, dist as u64);
            }
        }
        put_floats(c, r, pos, 4);
        if mode == BY_VALUE {
            c.bus.write32(POS_MODE, mode);
        }
        c.f[12] = small_f(r);
        let word = word64(r);
        let mask = pick(
            r,
            &[0u64, 1, 0xffff_ffff, u64::MAX, 1 << 40, 0x8000_0000, word],
        );
        let regs = [
            LIST as u64 | high(r),
            pos as u64 | high(r),
            OUT as u64 | high(r),
            mask,
            0,
            0,
            0,
            0,
        ];
        call_args(c, regs);
    }

    // --- Collide_VolumeObject. -----------------------------------------------------------------------

    // The scene of one call. Branches: no instance, an instance with its own collision (slot
    // 0x130 answering zero, one, or a high word only: the whole answer of slot 0x138 comes back),
    // with bone matrices (slot 0xd0 answering nonzero; the matrices from slot 0xe0, read fresh
    // for every use) or with one matrix (slot 0xc8) in place of the node's; the collision type 1,
    // 2 and 3 and others (nothing); a part count of zero or negative (zero), one to eight and
    // (local matrices only) 24; parts without a mesh; the mode filter (0 none, 1 plain parts, 2
    // surface parts, others; junk above bit 31) against part ids of -1 and others (a skipped part
    // counts in `k` unless the type is the box); the local matrices (root or earlier parent, the
    // translation scaled by the node's scale); the transform with `1 / scale` (scales including
    // 0 and negative ones) and the inverse rows; the box test; the in-box test answering nothing,
    // one, or a high word only; the type 3 sphere tree walk and the type 1 mesh leaf triangles
    // (flag bit 0 of the mesh) through the world tables (whole answers); the contacts: none, a
    // negative count, a few, 64 (a single part); the untransform; each contact's normal and position
    // moved by the matrix, the buffer's words in the old store order (the part id is read after
    // them, and the zero vectors after the stores); and the aliases: the buffer on the part id of
    // the collision record, on the zero vector, on the bone matrices (the contact copy lands on
    // the matrix the position uses), on the node's matrix.
    fn object_scene(c: &mut Cpu, r: &mut Rng) -> [u64; 8] {
        hit_pool(c, r);
        c.bus.write32(GAME_GP + GP_WORLD, r.next_u32());
        put_floats(c, r, ZERO_VECTOR, 4);
        put_floats(c, r, NODE + NODE_MATRIX, 16);
        c.bus.write32(QUERY + VOLUME_VTABLE, QVT);
        for (off, f) in [
            (VT_TRANSFORM, FN_TRANSFORM),
            (VT_UNTRANSFORM, FN_UNTRANSFORM),
            (VT_SPHERE_TREE_INT, FN_SPHERE_INT),
            (VT_BOX_INT, FN_BOX_INT),
            (VT_IN_BOX, FN_IN_BOX),
        ] {
            put_slot(c, r, QVT, off, f);
        }

        // 0: no instance, 1: own collision, 2 and 3: bone matrices, 4 and 5: one matrix.
        let kind = r.next_u32() % 6;
        let bones_kind = kind == 2 || kind == 3;
        c.bus
            .write32(NODE + NODE_OBJECT, if kind == 0 { 0 } else { INST_OBJ });
        c.bus.write32(INST_OBJ + OBJ_VTABLE, OVT);
        for (off, f) in [
            (VT_OWN_COLLISION, FN_OWN_COLLISION),
            (VT_COLLIDE_OWN, FN_COLLIDE_OWN),
            (VT_HAS_BONES, FN_HAS_BONES),
            (VT_BONE_MATRICES, FN_BONE_MATS),
            (VT_MATRIX, FN_MATRIX),
        ] {
            put_slot(c, r, OVT, off, f);
        }
        let nonzero = pick(r, &[1u64, 1 << 32, u64::MAX, sx(0x8000_0000), 7]);
        put_ans(c, ID_OWN_COLLISION, 0, if kind == 1 { nonzero } else { 0 });
        let own = word64(r);
        put_ans(c, ID_COLLIDE_OWN, 0, own);
        put_ans(c, ID_HAS_BONES, 0, if bones_kind { nonzero } else { 0 });
        put_ans(c, ID_BONE_MATS, 0, BONEMATS as u64 | high(r));
        put_ans(c, ID_MATRIX, 0, MATP as u64 | high(r));

        // The part table, the bones, the collision record.
        let local = !bones_kind;
        let big = r.next_u32() % 10 == 0;
        let count: u32 = if big {
            1
        } else if r.next_u32() % 10 == 0 {
            pick(r, &[0u32, 0xffff_ffff, 0x8000_0000])
        } else if local && r.next_u32() % 16 == 0 {
            24
        } else {
            1 + r.next_u32() % 8
        };
        c.bus.write32(NODE + NODE_PARTS, TBL);
        c.bus.write32(TBL + PT_COUNT, count);
        c.bus.write32(TBL + PT_BONES, BONES);
        let scale = if r.next_u32() % 12 == 0 {
            r.edge_f32()
        } else {
            pick(r, &[0.5f32, 1.0, 2.0, -1.5, 0.25, 3.0, 0.0]).to_bits()
        };
        c.bus.write32(NODE + NODE_SCALE, scale);
        c.bus.write32(NODE + NODE_RECORD, REC);
        for i in 0..24u32 {
            let b = BONES + BONE_SIZE * i;
            let parent = if !local {
                r.next_u32()
            } else if i == 0 || r.next_u32() % 4 == 0 {
                u32::MAX
            } else {
                r.next_u32() % i
            };
            c.bus.write32(b + BN_PARENT, parent);
            let mesh = if r.next_u32() % 4 == 0 {
                0
            } else {
                MESHES + 0x40 * (r.next_u32() % 8)
            };
            c.bus.write32(b + BN_MESH, mesh);
            c.bus
                .write32(b + BN_LOCAL, LOCALS + 0x40 * (r.next_u32() % 8));
            let junk = r.next_u32();
            c.bus.write32(b + 8, junk);
        }
        for k in 0..8u32 {
            put_floats(c, r, MESHES + 0x40 * k, 16);
            let flags = r.next_u32();
            c.bus.write32(MESHES + 0x40 * k + MESH_FLAGS, flags);
            put_floats(c, r, LOCALS + 0x40 * k, 16);
        }
        put_floats(c, r, BONEMATS, 24 * 16);
        put_floats(c, r, MATP, 16);
        fill(c, r, REC, 0x50);
        let ty = match r.next_u32() % 10 {
            0..=2 => 1,
            3..=5 => 2,
            6..=8 => 3,
            _ => pick(r, &[0u32, 4, 0xffff_ffff, 0x8000_0001]),
        };
        c.bus.write32(REC, ty);
        for i in 0..24u32 {
            let id = pick(r, &[0xffffu16, 0xffff, 0, 5, 0x8000, 0x7fff]);
            c.bus
                .write16(REC + REC_PARTS + REC_PART_SIZE * i + PART_ID, id);
        }

        // Where the contacts go (aliases keep to a single contact: a second one would land on
        // the pointers around the part id, the matrix or the node).
        let (buf, first_only) = match r.next_u32() % 10 {
            0 => {
                let part = r.next_u32() % 3;
                let k = pick(r, &[0x44u32, 0x48, 0x4c, 0x50, 0x54, 0x5c]);
                (REC + 0x18 + REC_PART_SIZE * part - k, true)
            }
            1 => {
                let k = pick(
                    r,
                    &[
                        0u32, 0x10, 0x20, 0x30, 0x40, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x5c,
                    ],
                );
                (ZERO_VECTOR - k, false)
            }
            2 if bones_kind => {
                let part = r.next_u32() % 4;
                let k = pick(r, &[0u32, 0x10, 0x20, 0x40]);
                (BONEMATS + 0x40 * part - k, true)
            }
            3 => (NODE + 0x10 - pick(r, &[0x10u32, 0x20, 0x30]), true),
            _ => (CBUF, false),
        };
        for n in 0..16 {
            for id in [ID_SPHERE_INT, ID_BOX_INT, ID_MESH_LEAF] {
                let k = if first_only {
                    (n == 0 && r.next_u32() % 4 != 0) as u64
                } else if big && n == 0 {
                    64
                } else {
                    count_script(r, 5)
                };
                put_ans(c, id, n, k);
            }
            let hit = if r.next_u32() % 10 < 7 {
                pick(r, &[1u64, 1 << 32, u64::MAX, 7])
            } else {
                0
            };
            put_ans(c, ID_IN_BOX, n, hit);
            for id in [ID_SPHERE_INFO, ID_POLY_INFO, ID_TREE_AT, ID_TABLE_ENTRY] {
                let w = word64(r);
                put_ans(c, id, n, w);
            }
        }
        let mode = pick(r, &[0u32, 1, 2, 2, 1, 3, 0x8000_0002]);
        [
            QUERY as u64 | high(r),
            NODE as u64 | high(r),
            buf as u64 | high(r),
            word64(r),
            mode as u64 | high(r),
            0,
            0,
            0,
        ]
    }

    #[test]
    fn collide_volume_object_boundary() {
        run(
            new_object,
            0x0033_4888,
            &[STACK - 0x2800..STACK],
            &|c, r| {
                let regs = object_scene(c, r);
                call_args(c, regs);
            },
        );
    }
}
