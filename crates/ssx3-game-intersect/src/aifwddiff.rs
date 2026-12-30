//! `aifwddiff` (intersection tests and sphere trees), native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-intersect-aifwddiff-1`): the forward-difference cache list and
//! hash, the roller matrix block copy, the two-sided sphere/triangle test, and the spatial hash
//! (the keys of boxes and the update of an object's place in the hash).
//!
//! The cache and its entries are typed (`ssx3_game_base::race::FwdDiffCache`, `FwdDiff`); the rest
//! stays in guest RAM where the register-level code still reads it, through named offsets: a cache
//! `+4` the list head, a list node `+4` next and `+8` previous (circular, the head's previous is
//! the tail); a hash `+8` the bucket array and `+0xc` the bucket count, a hash entry `+0` the key
//! and `+0xc` the next entry of the bucket (ascending keys); a spatial key is four words `{level,
//! x, y, z}`; a box is a `tBoundBox` (two quadwords, the minimum at `+0` and the maximum at
//! `+0x10`) keyed at its address and read with `read_box` (typed when one lives there, else the
//! guest bytes: stack and instance boxes). The spatial hash and its cells are typed
//! (`ssx3_game_base::nash`: `NashHash`, eight roots by the sign octant of a key, each a key and the
//! root cell; `NashCell`): the roots and the cells are read and written through
//! `read_hash`/`with_hash` and `read_cell`. A root's key handed by address to a callee that reads
//! it through the pointer (`SpatialHash_Remove`'s key of the node: its port is in
//! `ssx3-game-object`, which this crate cannot call) is peeked for the call, and
//! `SpatialKey_ClassifyAABB` (the register entry) reads its key through a peek. `Update` calls
//! `SpatialHash_Move`'s value entry (`spatial_hash_move_key`) directly, with the root's key as a
//! value.
//!
//! Calls the old bodies make through the call table stay calls by address (`gcall`, or the whole
//! registers with `gcall_wide`): `SphereTree_GetRadius`, `SphereTree_CollideTriangle`,
//! `SpatialKey_FromAABB` (from `Update`, twice, the old key then the new one), `SpatialHash_Remove`,
//! `SpatialHash_Insert`, `__builtin_delete`; the arguments past a3 are put in t0..t2 first. The
//! buffers the old bodies built in their frames (the negated direction, the two keys of `Update`)
//! are lent guest memory (`scratch::lend`), as the callees get pointers into them.
//!
//! The 64-bit audit (the old bodies compare and forward whole registers): `Touch` compares
//! the node register whole against the (sign-extended) list words, so a node with a stray upper
//! half is not the head and not the tail; the arguments `Collide2Sided` and `Update` only hand
//! on (the tree, the point, the extras, the direction, the type and node, both boxes) are
//! forwarded as the whole registers, and `CopyMatrixBlock` and `Collide2Sided` answer the whole
//! `a0` or the callee's whole `v0`. Every other compare (`HashRemove`, `HashInsert`, `Classify`,
//! the keys of `FromAABB` and `Update`) is between values a `lw`, `sra` or `subu` left
//! sign-extended, so it is the same as the 32-bit one; those functions only use their
//! pointers' low words.
//!
//! Floats keep the old operation order and the unit that did it: the boxes and the extent are
//! VU0 arithmetic (`VuF32`), the cell compares, the key division and the level are FPU
//! arithmetic (`FpuF32`, compares by the PS2 total order).
//!
//! `SpatialKey_FromAABB` keeps the order of its memory accesses (the box is read, then the key
//! is stored, then the box is read again by every check of the loop, and the key is stored again
//! on every growth), so a key that overlaps its box behaves as the old body did. Its loop is
//! the only intended change in behaviour: the old body spins forever on a box no key can hold
//! (a margin of 0 with a box across the origin); the key halves its cell every step and
//! only the level (modulo 512, the exponent field of the size) matters after 31 steps, so a
//! key that does not hold within `FROM_AABB_STEPS` never does, and that halts with a message.
//!
//! `spatial_key_from_aabb_value` is the same computation on a box held as Rust values with the
//! key as an owned result (`Key`, public with `Key::signs`): typed callers that build the box
//! themselves (`cPS2ChunkResolve_Resolve`) use it instead of lending a box and a key frame.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, the old stack
//! frames and the registers they saved, the VU0 register file and accumulator, the FPU
//! condition bit and scratch float registers, `lo`/`hi` of the hash division, the copies of the
//! key through the frame in `SpatialKey_FromAABB` and its double store of a level below the
//! lowest one.

use crate::abi::{arg, arg64, ret};
use crate::aifwddiff_2::spatial_hash_move_key;
use crate::call::Unwound;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use crate::worldsphtree::box_corners;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::nash::{NashCell, NashHash, NashRoot, read_cell, read_hash, with_hash};
use ssx3_game_base::obj_node::read_box;
use ssx3_game_base::race::{
    read_fwd_diff, read_fwd_diff_cache, with_fwd_diff, with_fwd_diff_cache,
};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `float SphereTree_GetRadius(tree)`: the radius in f0.
const SPHERE_TREE_GET_RADIUS: u32 = 0x0032_c590;
/// `int SphereTree_CollideTriangle(tree, point, a2, a3, dir, t1, t2)`.
const SPHERE_TREE_COLLIDE_TRIANGLE: u32 = 0x0032_ca78;
/// `SpatialKey_FromAABB(key*, box)`.
const SPATIAL_KEY_FROM_AABB: u32 = 0x0032_8f28;
/// `SpatialHash_Remove(table, type, node, key, root)`.
const SPATIAL_HASH_REMOVE: u32 = 0x0032_84b8;
/// `SpatialHash_Move(table, type, node, old key, new key, root key)`: called as a Rust function.
#[cfg(test)]
const SPATIAL_HASH_MOVE: u32 = 0x0032_8808;
/// `SpatialHash_Insert(root, type, node, key)`.
pub(crate) const SPATIAL_HASH_INSERT: u32 = 0x0032_8c20;

// --- Guest data. -------------------------------------------------------------------------------

/// Test fixtures: a hash's bucket array and bucket count, an entry's key and next link.
#[cfg(test)]
const HASH_BUCKETS: u32 = 0x8;
#[cfg(test)]
const HASH_COUNT: u32 = 0xc;
#[cfg(test)]
const ENTRY_KEY: u32 = 0x0;
#[cfg(test)]
const ENTRY_NEXT: u32 = 0xc;

/// The matrix block: nine quadwords, then the pointer to the tail block at `+0x98`, and four
/// chunks of 0x20 bytes at `+0xc0`.
const MATRIX_QUADS: u32 = 9;
const MATRIX_TAIL_PTR: u32 = 0x98;
const MATRIX_TAIL: u32 = 0xc0;
const MATRIX_TAIL_CHUNKS: u32 = 4;

/// A sphere tree: the centre (a quadword), and the radius is read by `SphereTree_GetRadius`.
const TREE_CENTRE: u32 = 0x80;

/// A cell key `{level, x, y, z}` (`KEY_BYTES` bytes), and a box in the tests' fixtures: the
/// minimum and the maximum quadwords (the game's boxes are `tBoundBox`es, read with `read_box`).
const KEY_BYTES: u32 = 0x10;
const KEY_X: u32 = 0x4;
const KEY_Y: u32 = 0x8;
const KEY_Z: u32 = 0xc;
#[cfg(test)]
const BOX_MAX: u32 = 0x10;
#[cfg(test)]
const BOX_MAX_Y: u32 = 0x14;
#[cfg(test)]
const BOX_MAX_Z: u32 = 0x18;

/// Test fixtures: a root's table of objects (its cell, `+0x10`), 11 words that are all zero when
/// it is empty.
#[cfg(test)]
const ROOT_TABLE: u32 = 0x10;
#[cfg(test)]
const TABLE_WORDS: u32 = 11;
/// Test fixtures: the first eight of them are the child slots.
#[cfg(test)]
const TABLE_CHILDREN: u32 = 8;

/// Floats at negative offsets from `gp`: the margin of the classification, the size factor of
/// a key and its margin.
pub(crate) const GP_CLASSIFY_MARGIN: u32 = 0x2dfc;
const GP_KEY_SCALE: u32 = 0x2df8;
const GP_KEY_MARGIN: u32 = 0x2df4;
/// The lowest level of a key.
const KEY_MIN_LEVEL: i32 = 11;
/// The most growth steps of a key that holds its box: its cell reaches 0 or -1 within 31 halvings
/// and the size repeats every 512 levels, so a key that does not hold within 31 + 512 steps never
/// does; this is twice that.
const FROM_AABB_STEPS: u32 = 1024;

const HALF: VuF32 = VuF32(0x3f00_0000);
const MINUS_ONE: VuF32 = VuF32(0xbf80_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A float word.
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

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `vmul` by one lane (`vmulx`) of a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `gcall` with whole 64-bit argument registers (the old bodies hand their arguments on as they
/// got them, upper halves included); the callee's `v0` stays in the register, whole.
pub(crate) fn gcall_wide(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    icall(c, f, &Args::whole(&a))?;
    Ok(())
}

/// Stop the machine with a diagnostic at `pc`; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, pc: u32, msg: &str) -> Unwound {
    c.fatal(pc, msg);
    Unwound
}

/// Finish a function that made calls: put the whole result (if any) and the caller's return
/// address back (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            c.g[V0][0] = v;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The bucket of a key: the remainder `divu` leaves (a bucket count of 0 leaves the key).
fn bucket(key: u32, count: u32) -> u32 {
    key.checked_rem(count).unwrap_or(key)
}

// --- AIFwdDiffCache. ---------------------------------------------------------------------------

/// `AIFwdDiffCache_Touch(cache, node)`: make `node` the most recent entry of the cache's circular
/// list, the tail (the head's previous): the head only moves on to its next node, the tail stays,
/// any other node is unlinked and linked in between the tail and the head.
///
/// `node` is the whole register: the old body compares it with the (sign-extended) list words,
/// so one with a stray upper half is neither the head nor the tail; the addresses use its low
/// word.
fn ai_fwd_diff_cache_touch(c: &mut Cpu, cache: u32, node_reg: u64) {
    let node = node_reg as u32;
    let head = read_fwd_diff_cache(c, cache, |x| x.age_queue);
    if sx(head) == node_reg {
        let next = age_next(c, node);
        with_fwd_diff_cache(c, cache, |x| x.age_queue = next);
        return;
    }
    if sx(age_prev(c, head)) == node_reg {
        return;
    }
    // The old body re-reads every link after each store; the order is kept.
    let prev = age_prev(c, node);
    let next = age_next(c, node);
    set_age_next(c, prev, next);
    let prev = age_prev(c, node);
    let next = age_next(c, node);
    set_age_prev(c, next, prev);
    let head = read_fwd_diff_cache(c, cache, |x| x.age_queue);
    let tail = age_prev(c, head);
    set_age_prev(c, node, tail);
    let head = read_fwd_diff_cache(c, cache, |x| x.age_queue);
    set_age_next(c, node, head);
    let head = read_fwd_diff_cache(c, cache, |x| x.age_queue);
    let tail = age_prev(c, head);
    set_age_next(c, tail, node);
    let head = read_fwd_diff_cache(c, cache, |x| x.age_queue);
    set_age_prev(c, head, node);
}

fn age_next(c: &mut Cpu, e: u32) -> u32 {
    read_fwd_diff(c, e, |x| x.next)
}

fn age_prev(c: &mut Cpu, e: u32) -> u32 {
    read_fwd_diff(c, e, |x| x.prev)
}

fn set_age_next(c: &mut Cpu, e: u32, v: u32) {
    with_fwd_diff(c, e, |x| x.next = v);
}

fn set_age_prev(c: &mut Cpu, e: u32, v: u32) {
    with_fwd_diff(c, e, |x| x.prev = v);
}

/// `AIFwdDiffCache_HashRemove(hash, key*)`: unlink the entry with that key from its bucket (the
/// key `0xffffffff` is not looked up). `hash` is the cache, `key_ptr` an entry.
fn ai_fwd_diff_cache_hash_remove(c: &mut Cpu, hash: u32, key_ptr: u32) {
    let key = read_fwd_diff(c, key_ptr, |x| x.key);
    if key == u32::MAX {
        return;
    }
    let (count, buckets) = read_fwd_diff_cache(c, hash, |x| (x.hash_size, x.patch_hash));
    let slot = buckets.wrapping_add(bucket(key, count).wrapping_mul(4));
    let mut entry = rd32(c, slot);
    if entry == 0 {
        return;
    }
    // The link to patch: the bucket word (raw) first, then the previous entry's `hash_link`.
    let mut prev: Option<u32> = None;
    loop {
        let (entry_key, next) = read_fwd_diff(c, entry, |x| (x.key, x.hash_link));
        if key < entry_key {
            return;
        }
        if entry_key == key {
            match prev {
                None => wr32(c, slot, next),
                Some(p) => with_fwd_diff(c, p, |x| x.hash_link = next),
            }
            return;
        }
        prev = Some(entry);
        entry = next;
        if entry == 0 {
            return;
        }
    }
}

/// `AIFwdDiffCache_HashInsert(hash, entry)`: link `entry` into its bucket before the first
/// entry with a greater key (after entries with equal keys).
fn ai_fwd_diff_cache_hash_insert(c: &mut Cpu, hash: u32, entry: u32) {
    let (count, buckets) = read_fwd_diff_cache(c, hash, |x| (x.hash_size, x.patch_hash));
    let key = read_fwd_diff(c, entry, |x| x.key);
    let slot = buckets.wrapping_add(bucket(key, count).wrapping_mul(4));
    let mut prev: Option<u32> = None;
    let next = loop {
        let at = match prev {
            None => rd32(c, slot),
            Some(p) => read_fwd_diff(c, p, |x| x.hash_link),
        };
        if at == 0 || key < read_fwd_diff(c, at, |x| x.key) {
            match prev {
                None => wr32(c, slot, entry),
                Some(p) => with_fwd_diff(c, p, |x| x.hash_link = entry),
            }
            break at;
        }
        prev = Some(at);
    };
    with_fwd_diff(c, entry, |x| x.hash_link = next);
}

// --- RollerModifier. ---------------------------------------------------------------------------

/// `RollerModifier_CopyMatrixBlock(this, src)`: copy the nine quadwords and the four tail chunks
/// of 0x20 bytes (each chunk loaded whole, then stored), and point `this + 0x98` at the copied
/// tail. The old body answers its whole `a0` register (the adapter does).
fn roller_modifier_copy_matrix_block(c: &mut Cpu, this: u32, src: u32) {
    for i in 0..MATRIX_QUADS {
        let q = c.bus.read128(src.wrapping_add(16 * i));
        c.bus.write128(this.wrapping_add(16 * i), q);
    }
    let mut from = src.wrapping_add(MATRIX_TAIL);
    let mut to = this.wrapping_add(MATRIX_TAIL);
    for _ in 0..MATRIX_TAIL_CHUNKS {
        let mut w = [0u64; 4];
        for (i, v) in w.iter_mut().enumerate() {
            *v = Addr(from.wrapping_add(8 * i as u32)).read_u64_unaligned(c);
        }
        for (i, v) in w.iter().enumerate() {
            Addr(to.wrapping_add(8 * i as u32)).write_u64_unaligned(c, *v);
        }
        from = from.wrapping_add(0x20);
        to = to.wrapping_add(0x20);
    }
    wr32(
        c,
        this.wrapping_add(MATRIX_TAIL_PTR),
        this.wrapping_add(MATRIX_TAIL),
    );
}

// --- SphereTree. -------------------------------------------------------------------------------

/// Call `SphereTree_CollideTriangle(tree, point, a2, a3, t0, t1, t2)` with whole registers; its
/// `v0`, whole.
fn collide_triangle(c: &mut Cpu, a: [u64; 4], t: [u64; 3]) -> R<u64> {
    c.g[T0][0] = t[0];
    c.g[T1][0] = t[1];
    c.g[T2][0] = t[2];
    gcall_wide(c, SPHERE_TREE_COLLIDE_TRIANGLE, a)?;
    Ok(c.g[V0][0])
}

/// `SphereTree_CollideTriangle2Sided(tree, point, a2, a3, dir, t1, t2)`: 0 when the plane of the
/// direction is farther from the tree's centre than the radius, else the one-sided test with the
/// direction turned to face the centre (negated into a lent buffer when the centre is behind).
///
/// The arguments are whole registers: they are handed on to the callees as they came (the
/// negated direction is the lent buffer instead), and the answer is the callee's whole `v0`
/// (0 when nothing is called); the addresses use the low words.
fn sphere_tree_collide_triangle2_sided(c: &mut Cpu, args: [u64; 7]) -> R<u64> {
    let [tree, point, a2, a3, dir, t1, t2] = args;
    let centre = rdq(c, (tree as u32).wrapping_add(TREE_CENTRE));
    let at = rdq(c, point as u32);
    let d = vsub(centre, at);
    let dir_q = rdq(c, dir as u32);
    let dot = FpuF32(vdot(dir_q, d).0);
    gcall_wide(c, SPHERE_TREE_GET_RADIUS, [tree, 0, 0, 0])?;
    let radius = FpuF32(c.f[0]);
    if radius.lt(dot.abs()) {
        return Ok(0);
    }
    if dot.lt(FpuF32::ZERO) {
        // The negated direction is lent to the one-sided test.
        lend(c, 0x10, |c, buf| {
            let dir_q = rdq(c, dir as u32);
            wrq(c, buf, vscale(dir_q, MINUS_ONE));
            collide_triangle(c, [tree, point, a2, a3], [sx(buf), t1, t2])
        })
    } else {
        collide_triangle(c, [tree, point, a2, a3], [dir, t1, t2])
    }
}

// --- SpatialKey / SpatialHash. -----------------------------------------------------------------

/// A cell key: the level (the cell size is `2^level` units) and the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub level: i32,
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl Key {
    /// The sign bits of the cell: which of the eight roots holds it.
    pub fn signs(self) -> [u32; 3] {
        [
            (self.x as u32) >> 31,
            (self.y as u32) >> 31,
            (self.z as u32) >> 31,
        ]
    }

    /// The sign octant of the cell: the index of the root that holds it.
    pub fn octant(self) -> u32 {
        octant(self.signs())
    }

    /// The key of a root of the typed hash.
    pub fn of_root(root: &NashRoot) -> Self {
        let [x, y, z] = root.xyz;
        Self {
            level: root.level,
            x,
            y,
            z,
        }
    }

    /// The key's four words `[level, x, y, z]`, as guest memory holds them.
    pub fn words(self) -> [u32; 4] {
        [self.level, self.x, self.y, self.z].map(|v| v as u32)
    }

    /// The key of the four words `[level, x, y, z]`.
    pub fn from_words(w: [u32; 4]) -> Self {
        Self {
            level: w[0] as i32,
            x: w[1] as i32,
            y: w[2] as i32,
            z: w[3] as i32,
        }
    }
}

/// The sign octant of sign bits `[x, y, z]`: `4 * x + 2 * y + z`.
pub(crate) fn octant(signs: [u32; 3]) -> u32 {
    signs[0] * 4 + signs[1] * 2 + signs[2]
}

pub(crate) fn put_key(c: &mut Cpu, at: u32, k: Key) {
    wr32(c, at, k.level as u32);
    wr32(c, at.wrapping_add(KEY_X), k.x as u32);
    wr32(c, at.wrapping_add(KEY_Y), k.y as u32);
    wr32(c, at.wrapping_add(KEY_Z), k.z as u32);
}

/// The size of a cell of the level: the float `2^level` (the exponent field of `level + 0x7f`).
pub(crate) fn cell_size(level: i32) -> FpuF32 {
    FpuF32((level.wrapping_add(0x7f) as u32) << 23)
}

/// `SpatialKey_ClassifyAABB(cell, box)`. The box is a `tBoundBox` keyed at its address
/// ([`box_corners`]: typed when one lives there).
fn spatial_key_classify_aabb(c: &mut Cpu, cell: u32, aabb: u32) -> u32 {
    let (min, max) = box_corners(c, aabb);
    classify_box(c, cell, min, max)
}

/// The box `min`..`max` against the cell whose key is at `cell` (see [`classify_key`]). The key
/// is usually a root of the typed hash, so its words are read through a peek.
pub(crate) fn classify_box(c: &mut Cpu, cell: u32, min: [FpuF32; 3], max: [FpuF32; 3]) -> u32 {
    let key = c.peek_span(cell, KEY_BYTES, |c| get_key(c, cell));
    classify_key(c, key, min, max)
}

/// The box `min`..`max` against the cell of `key`: 1 when the box is outside the cell (grown by
/// the margin), 2 when it is not inside the cell's upper half-open range, else 0 (it touches the
/// cell's upper corner exactly: the last test of the old body, on z, is not made).
pub(crate) fn classify_key(c: &mut Cpu, key: Key, min: [FpuF32; 3], max: [FpuF32; 3]) -> u32 {
    let size = cell_size(key.level);
    let g = gp(c);
    let margin = rdf(c, g.wrapping_sub(GP_CLASSIFY_MARGIN));
    let at = [key.x, key.y, key.z];
    let lo = at.map(|v| (FpuF32::from_i32(v) - margin) * size);
    let hi = at.map(|v| (FpuF32::from_i32(v.wrapping_add(1)) + margin) * size);
    if (0..3).any(|i| max[i].lt(lo[i]) || hi[i].lt(min[i])) {
        return 1;
    }
    if (0..3).any(|i| hi[i].lt(max[i])) || min[0].lt(hi[0]) || min[1].lt(hi[1]) {
        return 2;
    }
    0
}

/// Whether the key's cell, grown by the margin, holds the box.
fn key_holds(key: Key, margin: FpuF32, lo: [FpuF32; 3], hi: [FpuF32; 3]) -> bool {
    let scale = cell_size(key.level);
    let at = [key.x, key.y, key.z];
    (0..3).all(|i| ((FpuF32::from_i32(at[i]) - margin) * scale).le(lo[i]))
        && (0..3).all(|i| hi[i].le((FpuF32::from_i32(at[i].wrapping_add(1)) + margin) * scale))
}

pub(crate) fn get_key(c: &mut Cpu, at: u32) -> Key {
    Key {
        level: rd32(c, at) as i32,
        x: rd32(c, at.wrapping_add(KEY_X)) as i32,
        y: rd32(c, at.wrapping_add(KEY_Y)) as i32,
        z: rd32(c, at.wrapping_add(KEY_Z)) as i32,
    }
}

/// `SpatialKey_FromAABB(key*, box)`: the key of a box: the level from its longest extent (times
/// the size factor, at least `KEY_MIN_LEVEL`), the cell of its centre, grown one level at a time
/// (the cell halved) until the cell grown by the margin holds the box.
///
/// The box is a `tBoundBox` keyed at its address (`read_box`: typed when one lives there, else
/// the guest bytes). It is read as the old body does: whole first (two `lqc2`, so at the address
/// rounded down to 16 bytes), then the key words are stored one by one (level, x, y, z) and the
/// box is read again for every test, so a key that overlaps a box in guest memory sees its own
/// stores in the box. A key that never holds (the old body then loops for ever, e.g. a margin of
/// 0 around the origin) stops the machine.
fn spatial_key_from_aabb(c: &mut Cpu, key: u32, aabb: u32) -> R<()> {
    let quad = |v: &[f32; 4]| v.map(|x| VuF32(x.to_bits()));
    let (min, max) = read_box(c, aabb & !0xf, |b| (quad(&b.min), quad(&b.max)));
    let ext = vsub(max, min);
    let centre = vadd(min, vscale(ext, HALF));
    let (ex, ey, ez) = (FpuF32(ext[0].0), FpuF32(ext[1].0), FpuF32(ext[2].0));
    let mut longest = ex;
    if longest.lt(ey) {
        longest = ey;
    }
    if longest.lt(ez) {
        longest = ez;
    }
    let g = gp(c);
    let size = longest * rdf(c, g.wrapping_sub(GP_KEY_SCALE));
    let level = ((((size.0 as i32) >> 23) & 0xff) - 0x7f).max(KEY_MIN_LEVEL);
    let scale = cell_size(level);
    let cell = |v: VuF32| -> i32 {
        let q = FpuF32(v.0).div(scale);
        let t = q.to_i32();
        if q.lt(FpuF32::from_i32(t)) {
            t.wrapping_sub(1)
        } else {
            t
        }
    };
    wr32(c, key, level as u32);
    let x = cell(centre[0]);
    wr32(c, key.wrapping_add(KEY_X), x as u32);
    let y = cell(centre[1]);
    wr32(c, key.wrapping_add(KEY_Y), y as u32);
    let margin = rdf(c, g.wrapping_sub(GP_KEY_MARGIN));
    let z = cell(centre[2]);
    wr32(c, key.wrapping_add(KEY_Z), z as u32);
    let mut k = Key { level, x, y, z };
    let mut grown = 0;
    loop {
        let (lo, hi) = box_corners(c, aabb);
        if key_holds(k, margin, lo, hi) {
            return Ok(());
        }
        grown += 1;
        if grown > FROM_AABB_STEPS {
            return Err(halt(
                c,
                SPATIAL_KEY_FROM_AABB,
                "SpatialKey_FromAABB: no key holds the box",
            ));
        }
        k = Key {
            level: k.level.wrapping_add(1),
            x: k.x >> 1,
            y: k.y >> 1,
            z: k.z >> 1,
        };
        put_key(c, key, k);
    }
}

/// `SpatialKey_FromAABB` for a box held as Rust values (the minimum and maximum corners, the
/// `w` lanes are not used): the key as an owned result, no guest memory but the two `gp` floats
/// (the size factor and the margin). The arithmetic is [`spatial_key_from_aabb`]'s, in the same
/// order and units; there is no key or box in guest memory that a store could alias, so the
/// box is read once. A box no key holds stops the machine, as there.
pub fn spatial_key_from_aabb_value(c: &mut Cpu, min: [u32; 3], max: [u32; 3]) -> R<Key> {
    let quad = |v: [u32; 3]| [VuF32(v[0]), VuF32(v[1]), VuF32(v[2]), VuF32::ONE];
    let (min_q, max_q) = (quad(min), quad(max));
    let ext = vsub(max_q, min_q);
    let centre = vadd(min_q, vscale(ext, HALF));
    let (ex, ey, ez) = (FpuF32(ext[0].0), FpuF32(ext[1].0), FpuF32(ext[2].0));
    let mut longest = ex;
    if longest.lt(ey) {
        longest = ey;
    }
    if longest.lt(ez) {
        longest = ez;
    }
    let g = gp(c);
    let size = longest * rdf(c, g.wrapping_sub(GP_KEY_SCALE));
    let level = ((((size.0 as i32) >> 23) & 0xff) - 0x7f).max(KEY_MIN_LEVEL);
    let scale = cell_size(level);
    let cell = |v: VuF32| -> i32 {
        let q = FpuF32(v.0).div(scale);
        let t = q.to_i32();
        if q.lt(FpuF32::from_i32(t)) {
            t.wrapping_sub(1)
        } else {
            t
        }
    };
    let (x, y) = (cell(centre[0]), cell(centre[1]));
    let margin = rdf(c, g.wrapping_sub(GP_KEY_MARGIN));
    let z = cell(centre[2]);
    let mut k = Key { level, x, y, z };
    let lo = [FpuF32(min[0]), FpuF32(min[1]), FpuF32(min[2])];
    let hi = [FpuF32(max[0]), FpuF32(max[1]), FpuF32(max[2])];
    let mut grown = 0;
    while !key_holds(k, margin, lo, hi) {
        grown += 1;
        if grown > FROM_AABB_STEPS {
            return Err(halt(
                c,
                SPATIAL_KEY_FROM_AABB,
                "SpatialKey_FromAABB: no key holds the box",
            ));
        }
        k = Key {
            level: k.level.wrapping_add(1),
            x: k.x >> 1,
            y: k.y >> 1,
            z: k.z >> 1,
        };
    }
    Ok(k)
}

/// The address of the root of the spatial hash `this` for the sign bits of a key (the root's key
/// is its first 16 bytes): what the old bodies hand the hash's callees.
pub(crate) fn root_address(this: u32, signs: [u32; 3]) -> u32 {
    this.wrapping_add(NashHash::root_offset(octant(signs)))
}

/// Remove the object from the table of the hash's root `octant` (with the key it was put in
/// with), and free the table when it is left empty. `ty` and `node` are the whole registers the
/// caller got.
fn remove_from_root(c: &mut Cpu, hash: u32, octant: u32, ty: u64, node: u64, key: u32) -> R<()> {
    remove_from_table(c, hash, octant, ty, node, key)?;
    free_empty_table(c, hash, octant)
}

/// Remove the object from the table of the hash's root `octant`, which can stay empty.
/// `SpatialHash_Remove` gets the root's address in `t0` and reads its key through it: peeked.
pub(crate) fn remove_from_table(
    c: &mut Cpu,
    hash: u32,
    octant: u32,
    ty: u64,
    node: u64,
    key: u32,
) -> R<()> {
    let table = read_hash(c, hash, |h| h.roots[octant as usize].cell);
    let root = hash.wrapping_add(NashHash::root_offset(octant));
    c.g[T0][0] = sx(root);
    c.peek_span(root, KEY_BYTES, |c| {
        gcall_wide(c, SPATIAL_HASH_REMOVE, [sx(table), ty, node, sx(key)])
    })
}

/// Free the table of the hash's root `octant` if nothing is left in it.
pub(crate) fn free_empty_table(c: &mut Cpu, hash: u32, octant: u32) -> R<()> {
    let o = octant as usize;
    let table = read_hash(c, hash, |h| h.roots[o].cell);
    if read_cell(c, table, NashCell::is_empty) {
        ssx3_game_mem::delete::call_builtin_delete_a(c, table)?;
        with_hash(c, hash, |h| h.roots[o].cell = 0);
    }
    Ok(())
}

/// Whether the root's cell (at its level) holds the key's cell: the root is at least as coarse
/// and the key's cell shifted up to the root's level is the root's.
pub(crate) fn root_holds(root: &NashRoot, key: Key) -> bool {
    let d = root.level.wrapping_sub(key.level);
    if d < 0 {
        return false;
    }
    let shift = (d as u32) & 31;
    [key.x >> shift, key.y >> shift, key.z >> shift] == root.xyz
}

/// `SpatialHash_Update(this, type, node, new box, old box)`: put the object in the cell of its
/// new box. Nothing changes when both boxes have the same key; a key in another root is removed
/// from the old root's table (freed when empty) and inserted in the new one; in the same root
/// the object moves within the root's table when the root holds the new cell, else it is removed
/// and inserted again.
///
/// The keys come from `SpatialKey_FromAABB` called by address (old box first, into lent memory:
/// the removal, the insertion and the move take their addresses);
/// `ty`, `node` and the boxes are the whole registers, handed on as they came.
fn spatial_hash_update(
    c: &mut Cpu,
    this: u32,
    ty: u64,
    node: u64,
    new_box: u64,
    old_box: u64,
) -> R<()> {
    lend(c, 2 * KEY_BYTES, |c, buf| {
        let (old_at, new_at) = (buf, buf.wrapping_add(0x10));
        gcall_wide(c, SPATIAL_KEY_FROM_AABB, [sx(old_at), old_box, 0, 0])?;
        gcall_wide(c, SPATIAL_KEY_FROM_AABB, [sx(new_at), new_box, 0, 0])?;
        let old = get_key(c, old_at);
        let new = get_key(c, new_at);
        if old == new {
            return Ok(());
        }
        let new_octant = new.octant();
        let new_root = root_address(this, new.signs());
        if old.signs() != new.signs() {
            remove_from_root(c, this, old.octant(), ty, node, old_at)?;
            gcall_wide(c, SPATIAL_HASH_INSERT, [sx(new_root), ty, node, sx(new_at)])?;
            return Ok(());
        }
        let root = read_hash(c, this, |h| h.roots[new_octant as usize]);
        if root_holds(&root, new) {
            // `SpatialHash_Move` (typed, this crate) with the root's key by value; it uses the
            // low words of the type and the node.
            spatial_hash_move_key(
                c,
                root.cell,
                ty as u32,
                node as u32,
                old_at,
                new_at,
                Key::of_root(&root),
            )?;
        } else {
            remove_from_root(c, this, new_octant, ty, node, old_at)?;
            gcall_wide(c, SPATIAL_HASH_INSERT, [sx(new_root), ty, node, sx(new_at)])?;
        }
        Ok(())
    })
}

// --- Adapters (the register-level entry points). ----------------------------------------------

fn a_ai_fwd_diff_cache_touch(c: &mut Cpu) {
    let (cache, node) = (arg(c, 0), arg64(c, 1));
    ai_fwd_diff_cache_touch(c, cache, node);
    ret(c);
}

fn a_ai_fwd_diff_cache_hash_remove(c: &mut Cpu) {
    adapt(c, e_ai_fwd_diff_cache_hash_remove)
}

fn e_ai_fwd_diff_cache_hash_remove(c: &mut Cpu, a: &Args) -> Done {
    ai_fwd_diff_cache_hash_remove(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_ai_fwd_diff_cache_hash_insert(c: &mut Cpu) {
    adapt(c, e_ai_fwd_diff_cache_hash_insert)
}

fn e_ai_fwd_diff_cache_hash_insert(c: &mut Cpu, a: &Args) -> Done {
    ai_fwd_diff_cache_hash_insert(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_roller_modifier_copy_matrix_block(c: &mut Cpu) {
    let this = c.g[A0][0];
    roller_modifier_copy_matrix_block(c, this as u32, arg(c, 1));
    c.g[V0][0] = this;
    ret(c);
}

fn a_sphere_tree_collide_triangle2_sided(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let args = [A0, A1, A2, A3, T0, T1, T2].map(|r| c.g[r][0]);
    let r = sphere_tree_collide_triangle2_sided(c, args);
    done(c, ra, r.map(Some));
}

fn a_spatial_key_classify_aabb(c: &mut Cpu) {
    adapt(c, e_spatial_key_classify_aabb)
}

fn e_spatial_key_classify_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(spatial_key_classify_aabb(c, a.w(0), a.w(1))))
}

fn a_spatial_key_from_aabb(c: &mut Cpu) {
    adapt(c, e_spatial_key_from_aabb)
}

fn e_spatial_key_from_aabb(c: &mut Cpu, a: &Args) -> Done {
    Ok(spatial_key_from_aabb(c, a.w(0), a.w(1))
        .map(|()| None)?
        .map_or(Out::VOID, Out::raw))
}

fn a_spatial_hash_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let [ty, node, new_box, old_box] = [A1, A2, A3, T0].map(|r| c.g[r][0]);
    let r = spatial_hash_update(c, this, ty, node, new_box, old_box);
    done(c, ra, r.map(|()| None));
}

/// The replacements of this unit: (address, adapter, name).
/// AIFwdDiffCache_HashRemove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_fwd_diff_cache_hash_remove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00327b30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_fwd_diff_cache_hash_remove)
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
        ai_fwd_diff_cache_hash_remove(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AIFwdDiffCache_HashInsert called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_fwd_diff_cache_hash_insert(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00327bb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_fwd_diff_cache_hash_insert)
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
        ai_fwd_diff_cache_hash_insert(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AIFwdDiffCache_Touch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_fwd_diff_cache_touch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00327ac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_fwd_diff_cache_touch)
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
        let (cache, node) = (x0, ssx3_ee_rt::cpu::sx(x1));
        ai_fwd_diff_cache_touch(c, cache, node);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0032_7ac0,
        a_ai_fwd_diff_cache_touch,
        "AIFwdDiffCache_Touch",
    ),
    (
        0x0032_7b30,
        a_ai_fwd_diff_cache_hash_remove,
        "AIFwdDiffCache_HashRemove",
    ),
    (
        0x0032_7bb0,
        a_ai_fwd_diff_cache_hash_insert,
        "AIFwdDiffCache_HashInsert",
    ),
    (
        0x0032_7cc8,
        a_roller_modifier_copy_matrix_block,
        "RollerModifier_CopyMatrixBlock",
    ),
    (
        0x0032_8030,
        a_sphere_tree_collide_triangle2_sided,
        "SphereTree_CollideTriangle2Sided",
    ),
    (
        0x0032_8360,
        a_spatial_key_classify_aabb,
        "SpatialKey_ClassifyAABB",
    ),
    (0x0032_8f28, a_spatial_key_from_aabb, "SpatialKey_FromAABB"),
    (0x0032_91e0, a_spatial_hash_update, "SpatialHash_Update"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK_TOP, fill, fresh, hold_live, put_vec};
    use ssx3_game_base::obj_node::BoundBox;
    use std::collections::HashMap;

    const SEEDS: u32 = 300;
    /// The gate word of this unit's fakes, its magic, where the wrappers store `v0`, and where
    /// the fakes log their calls (a counter at `GATE + 4`, records of 0x80 bytes).
    const GATE: u32 = DATA + 0x8010;
    const MAGIC: u32 = 0x5e0a_0001;
    const RES: u32 = DATA + 0x8018;
    const LOG: u32 = DATA + 0x3_0000;
    /// The node pool the allocator fake hands out (0x40-byte blocks) and its cursor.
    const POOL: u32 = DATA + 0x4_0000;
    const POOL_NEXT: u32 = DATA + 0x8028;
    const POOL_BLOCK: u32 = 0x40;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A whole 64-bit answer.
    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    /// The two halves of a whole register, so that an argument that lost its upper half shows.
    fn words(c: &Cpu, r: usize) -> [u32; 2] {
        let v = c.g[r][0];
        [v as u32, (v >> 32) as u32]
    }

    /// A pointer into the frames below the fixture's stack counts as one value (the two sides
    /// lay their buffers out alike, but the check should not depend on it); other values are
    /// both halves.
    fn stack_words(c: &Cpu, r: usize) -> [u32; 2] {
        let v = c.g[r][0];
        if v == sx(v as u32) && (STACK_TOP - 0x4000..STACK_TOP).contains(&(v as u32)) {
            [0xffff_ffff; 2]
        } else {
            words(c, r)
        }
    }

    /// Four words from where the register points.
    fn quad(c: &mut Cpu, r: usize) -> [u32; 4] {
        let a = reg32(c, r);
        [0, 4, 8, 12].map(|o| c.bus.read32(a + o))
    }

    fn log(c: &mut Cpu, rec: &[u32]) {
        let n = c.bus.read32(GATE + 4);
        let at = LOG + 0x80 * n;
        for (i, w) in rec.iter().enumerate() {
            c.bus.write32(at + 4 * i as u32, *w);
        }
        c.bus.write32(GATE + 4, n + 1);
    }

    /// `SphereTree_CollideTriangle`: records the whole registers of the extended arguments and the
    /// direction, answers a whole number made of the arguments.
    fn fake_collide(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        let dir = quad(c, T0);
        let mut rec = vec![0x32ca78];
        for r in [A0, A1, A2, A3] {
            rec.extend(words(c, r));
        }
        rec.extend(stack_words(c, T0));
        rec.extend(words(c, T1));
        rec.extend(words(c, T2));
        rec.extend(dir);
        log(c, &rec);
        let v = c.g[A2][0] ^ c.g[T1][0].rotate_left(7) ^ c.g[A3][0].rotate_left(13);
        answer64(c, v);
    }

    /// `SpatialHash_Remove`: records the whole arguments and both keys (the start key `t0` by
    /// content too: `SpatialHash_Move` hands a copy in its frame); the table stays as it is.
    fn fake_remove(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        let key = quad(c, A3);
        let at = quad(c, T0);
        let mut rec = vec![0x3284b8];
        for r in [A0, A1, A2] {
            rec.extend(words(c, r));
        }
        rec.extend(stack_words(c, A3));
        rec.extend(stack_words(c, T0));
        rec.extend(key);
        rec.extend(at);
        log(c, &rec);
        answer(c, 0);
    }

    /// `SpatialHash_Insert`: records the whole arguments and the key.
    fn fake_insert(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        let key = quad(c, A3);
        let mut rec = vec![0x328c20];
        for r in [A0, A1, A2] {
            rec.extend(words(c, r));
        }
        rec.extend(stack_words(c, A3));
        rec.extend(key);
        log(c, &rec);
        answer(c, 0);
    }

    /// `EA_MemAllocNamed` (the new nodes of `SpatialHash_Move`'s inserts): the next block of
    /// the pool, zeroed.
    fn fake_alloc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        let p = c.bus.read32(POOL_NEXT);
        c.bus.write32(POOL_NEXT, p + POOL_BLOCK);
        for i in 0..POOL_BLOCK / 4 {
            c.bus.write32(p + 4 * i, 0);
        }
        answer(c, p);
    }

    /// `__builtin_delete`: records the pointer.
    fn fake_delete(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c);
        }
        let a0 = reg32(c, A0);
        log(c, &[0x317e50, a0]);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0032_ca78, fake_collide);
        hook(0x0032_84b8, fake_remove);
        hook(0x0032_8c20, fake_insert);
        hook(0x0031_7d70, fake_alloc);
        hook(0x0031_7e50, fake_delete);
        c.bus.write32(GATE, MAGIC);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// A register value whose upper half is not the sign extension (a stray one that the old
    /// bodies still compare, hand on or answer whole).
    fn wide(v: u32, r: &mut Rng) -> u64 {
        let mut hi = r.next_u32() | 1;
        if hi == (sx(v) >> 32) as u32 {
            hi ^= 2;
        }
        v as u64 | (hi as u64) << 32
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed, then `fix`.
    fn run(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_0001 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- AIFwdDiffCache_Touch. -----------------------------------------------------------------

    /// A circular list of 1 to 5 nodes, the cache's head at a random node, and a random node of
    /// the list: the head (the head moves on), the tail (nothing), and nodes in between (unlinked
    /// and linked in at the head). On every fourth seed the node register has a stray upper half:
    /// the head and the tail no longer match it (the old body compares whole registers), so the
    /// node is unlinked and linked in whatever it was.
    #[test]
    fn ai_fwd_diff_cache_touch_boundary() {
        run(
            a_ai_fwd_diff_cache_touch,
            0x0032_7ac0,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let cache = DATA + 0x1_0000;
                let nodes = DATA + 0x1_1000;
                fill(c, r, cache, 0x10);
                fill(c, r, nodes, 0x100);
                let k = 1 + seed % 5;
                let node_at = |i: u32| nodes + 0x20 * (i % k);
                for i in 0..k {
                    c.bus.write32(node_at(i) + 4, node_at(i + 1));
                    c.bus.write32(node_at(i) + 8, node_at(i + k - 1));
                }
                let head = r.next_u32() % k;
                c.bus.write32(cache + 4, node_at(head));
                let node = node_at(r.next_u32() % k);
                c.g[A0][0] = sx(cache);
                c.g[A1][0] = if seed % 4 == 3 {
                    wide(node, r)
                } else {
                    sx(node)
                };
            },
        );
    }

    // --- AIFwdDiffCache_HashInsert / HashRemove. ----------------------------------------------

    const HASH: u32 = DATA + 0x1_0000;
    const BUCKETS: u32 = DATA + 0x1_0100;
    const KEYP: u32 = DATA + 0x1_0200;
    const ENTRIES: u32 = DATA + 0x1_1000;

    /// A key: small ones often (ties and shared buckets), the edges of the unsigned range, or any.
    fn pick_key(r: &mut Rng, small: bool) -> u32 {
        if small {
            return r.next_u32() % 0x1f;
        }
        match r.next_u32() % 9 {
            0 => 0,
            1 => 1,
            2 => 0x7fff_ffff,
            3 => 0x8000_0000,
            4 => 0xffff_fffe,
            5 => 0xffff_ffff,
            6 => r.next_u32(),
            _ => r.next_u32() % 40,
        }
    }

    /// A hash of 1 to 8 buckets (every 11th seed 0, with small keys so `key * 4` stays in the
    /// array) with up to 8 entries chained by bucket, in ascending key order on even seeds and
    /// in any order on odd ones. Returns the entries' keys.
    fn hash_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) -> Vec<u32> {
        fill(c, r, HASH, 0x10);
        let count = if seed % 11 == 0 {
            0
        } else {
            1 + r.next_u32() % 8
        };
        let small = count == 0;
        c.bus.write32(HASH + HASH_BUCKETS, BUCKETS);
        c.bus.write32(HASH + HASH_COUNT, count);
        for i in 0..0x40 {
            c.bus.write32(BUCKETS + 4 * i, 0);
        }
        let entries = r.next_u32() % 9;
        fill(c, r, ENTRIES, 0x60);
        let keys: Vec<u32> = (0..entries).map(|_| pick_key(r, small)).collect();
        let mut order: Vec<u32> = (0..entries).collect();
        if seed % 2 == 0 {
            order.sort_by_key(|&i| keys[i as usize]);
        }
        for (i, k) in keys.iter().enumerate() {
            c.bus.write32(ENTRIES + 0x20 * i as u32 + ENTRY_KEY, *k);
        }
        let mut tail: HashMap<u32, u32> = HashMap::new();
        for i in order {
            let entry = ENTRIES + 0x20 * i;
            let b = bucket(keys[i as usize], count);
            let at = *tail.entry(b).or_insert(BUCKETS + 4 * b);
            c.bus.write32(at, entry);
            c.bus.write32(entry + ENTRY_NEXT, 0);
            tail.insert(b, entry + ENTRY_NEXT);
        }
        keys
    }

    /// A new entry with a key that is smaller than, equal to or greater than the chain's keys,
    /// into empty and non-empty buckets, and into a hash of 0 buckets.
    #[test]
    fn ai_fwd_diff_cache_hash_insert_boundary() {
        run(
            a_ai_fwd_diff_cache_hash_insert,
            0x0032_7bb0,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let _ = hash_fixture(c, r, seed);
                let entry = ENTRIES + 0x300;
                fill(c, r, entry, 8);
                let key = pick_key(r, seed % 11 == 0);
                c.bus.write32(entry + ENTRY_KEY, key);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(entry);
                if seed % 5 == 2 {
                    c.g[A0][0] = wide(HASH, r);
                    c.g[A1][0] = wide(entry, r);
                }
            },
        );
    }

    /// The key `0xffffffff` (not looked up), keys of the chain (first, later, last), keys that
    /// are not in the chain (empty bucket, smaller than the first, between, greater than the
    /// last), and a hash of 0 buckets.
    #[test]
    fn ai_fwd_diff_cache_hash_remove_boundary() {
        run(
            a_ai_fwd_diff_cache_hash_remove,
            0x0032_7b30,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let keys = hash_fixture(c, r, seed);
                let key = match seed % 8 {
                    0 => u32::MAX,
                    1..=4 if !keys.is_empty() => keys[r.next_u32() as usize % keys.len()],
                    _ => pick_key(r, seed % 11 == 0),
                };
                c.bus.write32(KEYP, key);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(KEYP);
                if seed % 5 == 2 {
                    c.g[A0][0] = wide(HASH, r);
                    c.g[A1][0] = wide(KEYP, r);
                }
            },
        );
    }

    // --- RollerModifier_CopyMatrixBlock. -------------------------------------------------------

    /// Source and destination at every mix of alignments (the tail chunks at 8-byte aligned
    /// addresses on both sides, or an unaligned one), over random data; on every third seed the
    /// registers have stray upper halves (the answer is the whole `a0`).
    #[test]
    fn roller_modifier_copy_matrix_block_boundary() {
        fn typed(c: &mut Cpu) {
            store_v0(c, a_roller_modifier_copy_matrix_block);
        }
        run(
            typed,
            0x0032_7cc8,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let offs = [0u32, 4, 8, 16, 3, 7, 12, 1];
                fill(c, r, DATA + 0x1_0000, 0x100);
                fill(c, r, DATA + 0x1_2000, 0x100);
                let this = DATA + 0x1_0000 + offs[seed as usize % 8];
                let src = DATA + 0x1_2000 + offs[(seed as usize / 8) % 8];
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(src);
                if seed % 3 == 1 {
                    c.g[A0][0] = wide(this, r);
                    c.g[A1][0] = wide(src, r);
                }
            },
        );
    }

    // --- SphereTree_CollideTriangle2Sided. -----------------------------------------------------

    fn lanes(r: &mut Rng, edge: bool) -> [u32; 4] {
        [0; 4].map(|_| if edge { r.edge_f32() } else { r.f32(100.0) })
    }

    /// A tree whose radius (the float behind `+0x98 -> +0x20`, times `+0x90`) is far below, about
    /// at and far above the distance along the direction: 0 without the call, the direction
    /// passed on (the centre in front, or a zero direction), and the negated direction in the
    /// frame (the centre behind). Some quadwords are edge floats. Most seeds give the argument
    /// registers stray upper halves, which the callee must get whole (and its whole `v0` comes
    /// back).
    #[test]
    fn sphere_tree_collide_triangle2_sided_boundary() {
        fn typed(c: &mut Cpu) {
            store_v0(c, a_sphere_tree_collide_triangle2_sided);
        }
        run(
            typed,
            0x0032_8030,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let tree = DATA + 0x1_0000;
                let p1 = DATA + 0x1_0200;
                let p2 = DATA + 0x1_0300;
                let point = DATA + 0x1_0400;
                let dir = DATA + 0x1_0500;
                fill(c, r, tree, 0x60);
                fill(c, r, p1, 0x20);
                let edge = seed % 4 == 3;
                let centre = lanes(r, edge);
                put_vec(c, tree + TREE_CENTRE, centre);
                let p = lanes(r, edge);
                put_vec(c, point, p);
                let d = if seed % 13 == 0 {
                    [0; 4]
                } else {
                    lanes(r, edge)
                };
                put_vec(c, dir, d);
                let scale = [0.5f32, 1.0, 2.0][(r.next_u32() % 3) as usize];
                let radius = [0.01f32, 2000.0, 20000.0, 1.0e7][(r.next_u32() % 4) as usize];
                c.bus.write32(tree + 0x90, scale.to_bits());
                c.bus.write32(tree + 0x98, p1);
                c.bus.write32(p1 + 0x20, p2);
                c.bus.write32(p2, radius.to_bits());
                c.g[A0][0] = sx(tree);
                c.g[A1][0] = sx(point);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
                c.g[T0][0] = sx(dir);
                c.g[T1][0] = sx(r.next_u32());
                c.g[T2][0] = sx(r.next_u32());
                // Whole registers: stray upper halves are handed on, and the answer is a whole
                // `v0`.
                if seed % 3 == 1 {
                    c.g[A0][0] = wide(tree, r);
                }
                if seed % 4 == 1 {
                    c.g[A1][0] = wide(point, r);
                }
                if seed % 5 != 0 {
                    c.g[A2][0] = wide(r.next_u32(), r);
                    c.g[A3][0] = wide(r.next_u32(), r);
                }
                if seed % 7 == 1 {
                    c.g[T0][0] = wide(dir, r);
                }
                if seed % 2 == 1 {
                    c.g[T1][0] = wide(r.next_u32(), r);
                    c.g[T2][0] = wide(r.next_u32(), r);
                }
            },
        );
    }

    // --- SpatialKey_ClassifyAABB. --------------------------------------------------------------

    /// Cells of several levels and margins; boxes built from the exact bounds of the cell (just
    /// below, on and just above them): touching the upper corner (0), disjoint on one axis (1),
    /// and every mix of the candidates (1 or 2, rarely 0).
    #[test]
    fn spatial_key_classify_aabb_boundary() {
        fn typed(c: &mut Cpu) {
            store_v0(c, a_spatial_key_classify_aabb);
        }
        run(
            typed,
            0x0032_8360,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let cell = DATA + 0x1_0000;
                let aabb = DATA + 0x1_0100;
                let level = [-2i32, 0, 1, 3, 11][(r.next_u32() % 5) as usize];
                let at = [0, 1, 2].map(|_| (r.next_u32() % 7) as i32 - 3);
                let margin = [0.2f32, 0.0, 0.5, 0.05][(r.next_u32() % 4) as usize];
                c.bus
                    .write32(GAME_GP - GP_CLASSIFY_MARGIN, margin.to_bits());
                c.bus.write32(cell, level as u32);
                c.bus.write32(cell + KEY_X, at[0] as u32);
                c.bus.write32(cell + KEY_Y, at[1] as u32);
                c.bus.write32(cell + KEY_Z, at[2] as u32);
                let size = cell_size(level);
                let margin = FpuF32(margin.to_bits());
                let lo = at.map(|v| (FpuF32::from_i32(v) - margin) * size);
                let hi = at.map(|v| (FpuF32::from_i32(v + 1) + margin) * size);
                let step = size * FpuF32::from_f32(0.05);
                let cand = |i: usize, k: u32| match k {
                    0 => lo[i] - step,
                    1 => lo[i],
                    2 => lo[i] + step,
                    3 => (lo[i] + hi[i]) * FpuF32::from_f32(0.5),
                    4 => hi[i] - step,
                    5 => hi[i],
                    _ => hi[i] + step,
                };
                let mut min = [FpuF32::ZERO; 3];
                let mut max = [FpuF32::ZERO; 3];
                for i in 0..3 {
                    min[i] = cand(i, r.next_u32() % 7);
                    max[i] = cand(i, r.next_u32() % 7);
                }
                match seed % 6 {
                    0 => {
                        for i in 0..2 {
                            min[i] = hi[i];
                            max[i] = hi[i];
                        }
                        min[2] = lo[2];
                        max[2] = hi[2];
                    }
                    1 => {
                        let a = (r.next_u32() % 3) as usize;
                        if r.next_u32() % 2 == 0 {
                            max[a] = lo[a] - step;
                        } else {
                            min[a] = hi[a] + step;
                        }
                    }
                    _ => {}
                }
                for i in 0..3u32 {
                    c.bus.write32(aabb + 4 * i, min[i as usize].0);
                    c.bus.write32(aabb + BOX_MAX + 4 * i, max[i as usize].0);
                }
                c.bus.write32(aabb + 0xc, r.next_u32());
                c.bus.write32(aabb + 0x1c, r.next_u32());
                c.g[A0][0] = sx(cell);
                c.g[A1][0] = sx(aabb);
                // Half the seeds: the box is typed (`tBoundBox`).
                if (seed / 6) % 2 == 1 {
                    hold_live::<BoundBox>(c, aabb);
                }
            },
        );
    }

    // --- SpatialKey_FromAABB. ------------------------------------------------------------------

    /// Boxes of tiny to large extents (zero ones and ones with a minimum above the maximum too)
    /// at random places, under several size factors and margins: the lowest level (11), higher
    /// levels, and boxes that need the key grown level by level (they straddle a cell border).
    #[test]
    fn spatial_key_from_aabb_boundary() {
        run(
            a_spatial_key_from_aabb,
            0x0032_8f28,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let key = DATA + 0x1_0000;
                let aabb = DATA + 0x1_0100;
                fill(c, r, key, 8);
                let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
                let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
                c.bus.write32(GAME_GP - GP_KEY_SCALE, factor.to_bits());
                c.bus.write32(GAME_GP - GP_KEY_MARGIN, margin.to_bits());
                let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
                for i in 0..3u32 {
                    let lo = f32::from_bits(r.f32(span));
                    let ext = match r.next_u32() % 6 {
                        0 => 0.0,
                        1 => f32::from_bits(r.f32(5.0)).abs(),
                        2 => -f32::from_bits(r.f32(span)).abs(),
                        _ => f32::from_bits(r.f32(span)).abs(),
                    };
                    c.bus.write32(aabb + 4 * i, lo.to_bits());
                    c.bus.write32(aabb + BOX_MAX + 4 * i, (lo + ext).to_bits());
                }
                c.bus.write32(aabb + 0xc, r.next_u32());
                c.bus.write32(aabb + 0x1c, r.next_u32());
                c.g[A0][0] = sx(key);
                c.g[A1][0] = sx(aabb);
                if seed % 6 == 1 {
                    c.g[A0][0] = wide(key, r);
                    c.g[A1][0] = wide(aabb, r);
                }
                // Half the seeds: the box is typed (`tBoundBox`; the key is elsewhere).
                if r.next_u32() % 2 == 0 {
                    hold_live::<BoundBox>(c, aabb);
                }
            },
        );
    }

    /// The adapter's twin on Rust values: the box read from memory into the value core, the key
    /// stored as the old body does when nothing aliases (level, x, y, z).
    fn a_spatial_key_from_aabb_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (key, aabb) = (arg(c, 0), arg(c, 1));
        let min = [0, 4, 8].map(|o| rd32(c, aabb.wrapping_add(o)));
        let max = [BOX_MAX, BOX_MAX_Y, BOX_MAX_Z].map(|o| rd32(c, aabb.wrapping_add(o)));
        let r = spatial_key_from_aabb_value(c, min, max);
        if let Ok(k) = &r {
            put_key(c, key, *k);
        }
        done(c, ra, r.map(|_| None));
    }

    /// The value core against the generated body (the same boxes and factors as the adapter's
    /// test, no aliasing): the same key words in guest memory and no guest calls.
    #[test]
    fn spatial_key_from_aabb_value_boundary() {
        run(
            a_spatial_key_from_aabb_value,
            0x0032_8f28,
            SEEDS,
            fakes::kernel_map,
            &|c, r, seed| {
                let key = DATA + 0x1_0000;
                let aabb = DATA + 0x1_0100;
                fill(c, r, key, 8);
                let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
                let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
                c.bus.write32(GAME_GP - GP_KEY_SCALE, factor.to_bits());
                c.bus.write32(GAME_GP - GP_KEY_MARGIN, margin.to_bits());
                let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
                for i in 0..3u32 {
                    let lo = f32::from_bits(r.f32(span));
                    let ext = match r.next_u32() % 6 {
                        0 => 0.0,
                        1 => f32::from_bits(r.f32(5.0)).abs(),
                        2 => -f32::from_bits(r.f32(span)).abs(),
                        _ => f32::from_bits(r.f32(span)).abs(),
                    };
                    c.bus.write32(aabb + 4 * i, lo.to_bits());
                    c.bus.write32(aabb + BOX_MAX + 4 * i, (lo + ext).to_bits());
                }
                c.bus.write32(aabb + 0xc, r.next_u32());
                c.bus.write32(aabb + 0x1c, r.next_u32());
                c.g[A0][0] = sx(key);
                c.g[A1][0] = sx(aabb);
            },
        );
    }

    /// The key overlapping its own box (over the minimum, over the middle words, over the
    /// maximum): the old body stores the key words one by one and reads the box words from memory
    /// for every test, so its own stores show in the box. The boxes are in the non-negative
    /// octant under a margin above 0, so the key still ends up holding the overwritten box (the
    /// words the key covers read as tiny floats, the cells shrink to 0 and the level grows).
    /// The box stays in guest memory here: a typed box is never overlapped by a key.
    #[test]
    fn spatial_key_from_aabb_alias_boundary() {
        run(
            a_spatial_key_from_aabb,
            0x0032_8f28,
            120,
            fakes::kernel_map,
            &|c, r, seed| {
                let aabb = DATA + 0x1_0100;
                let key = aabb + [0, 8, 0x10][(seed % 3) as usize];
                fill(c, r, aabb, 0x30);
                let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][((seed / 3) % 4) as usize];
                let margin = [0.2f32, 0.05, 0.5][((seed / 12) % 3) as usize];
                c.bus.write32(GAME_GP - GP_KEY_SCALE, factor.to_bits());
                c.bus.write32(GAME_GP - GP_KEY_MARGIN, margin.to_bits());
                let span = [10.0f32, 3000.0, 40000.0][((seed / 36) % 3) as usize];
                for i in 0..3u32 {
                    let lo = f32::from_bits(r.f32(span)).abs();
                    let ext = match r.next_u32() % 4 {
                        0 => 0.0,
                        _ => f32::from_bits(r.f32(span)).abs(),
                    };
                    c.bus.write32(aabb + 4 * i, lo.to_bits());
                    c.bus.write32(aabb + BOX_MAX + 4 * i, (lo + ext).to_bits());
                }
                c.g[A0][0] = sx(key);
                c.g[A1][0] = sx(aabb);
            },
        );
    }

    /// A box that no key holds (a margin of 0 around the origin: the cell's edge is on the
    /// origin at every level): the old body loops for ever, this one stops the machine.
    #[test]
    fn spatial_key_from_aabb_that_never_holds_halts() {
        let mut c = fresh();
        c.g[GP][0] = sx(GAME_GP);
        let (key, aabb) = (DATA + 0x1_0000, DATA + 0x1_0100);
        c.bus.write32(GAME_GP - GP_KEY_SCALE, 1.0f32.to_bits());
        c.bus.write32(GAME_GP - GP_KEY_MARGIN, 0);
        for i in 0..3u32 {
            c.bus.write32(aabb + 4 * i, (-1.0f32).to_bits());
            c.bus.write32(aabb + BOX_MAX + 4 * i, 1.0f32.to_bits());
        }
        c.hooks.fatal = |c, _, _| c.cop0[0] = 0xdead;
        assert!(spatial_key_from_aabb(&mut c, key, aabb).is_err());
        assert_eq!(c.cop0[0], 0xdead);
    }

    // --- SpatialHash_Update. -------------------------------------------------------------------

    /// A box of a random size around `centre`.
    fn put_box(c: &mut Cpu, r: &mut Rng, at: u32, centre: [f32; 3]) {
        let half = [10.0f32, 60.0, 400.0, 1500.0][(r.next_u32() % 4) as usize];
        for i in 0..3u32 {
            let h = half * (1.0 + (r.next_u32() % 3) as f32);
            c.bus
                .write32(at + 4 * i, (centre[i as usize] - h).to_bits());
            c.bus
                .write32(at + BOX_MAX + 4 * i, (centre[i as usize] + h).to_bits());
        }
        c.bus.write32(at + 0xc, r.next_u32());
        c.bus.write32(at + 0x1c, r.next_u32());
    }

    /// A centre whose axes are negative for the set bits of `pattern`.
    fn centre_for(r: &mut Rng, pattern: u32) -> [f32; 3] {
        [0, 1, 2].map(|i| {
            let mag = 300.0 + (r.next_u32() % 6000) as f32;
            if (pattern >> i) & 1 != 0 { -mag } else { mag }
        })
    }

    /// The old body's call of `SpatialHash_Move` (the typed side calls it as a Rust function):
    /// not compared.
    fn update_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SPATIAL_HASH_MOVE {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// Modes (by seed): equal keys (nothing happens), keys in different roots (every mix of sign
    /// bits), and keys in the same root with the root's cell at a finer level (not held), at the
    /// same level or at coarser ones, matching on every axis (the object moves) or off by one on
    /// one axis (removed and inserted again). The tables of the roots are empty (freed) or not,
    /// with the nonzero word anywhere in the 11 (a child slot holds an empty node, a list head an
    /// unlinked item). The real `SpatialKey_FromAABB` and `SpatialHash_Move` run on both sides
    /// (the old body reaches the move through the call table, the typed one calls it as a Rust
    /// function: that call is not compared, the calls the move makes are; allocation, removal
    /// and delete are the fakes); the type, node and box registers get stray upper halves on
    /// some seeds (the move uses their low words).
    #[test]
    fn spatial_hash_update_boundary() {
        run(
            a_spatial_hash_update,
            0x0032_91e0,
            400,
            update_map,
            &|c, r, seed| {
                let this = DATA + 0x1_0000;
                let old_box = DATA + 0x1_0200;
                let new_box = DATA + 0x1_0240;
                let tables = DATA + 0x1_0400;
                // What a nonzero table word points at: an empty node (a child slot) or an
                // unlinked item (a list head).
                let (empty_node, lone_item) = (DATA + 0x1_0c00, DATA + 0x1_0c40);
                for i in 0..(POOL_BLOCK + 0x10) / 4 {
                    c.bus.write32(empty_node + 4 * i, 0);
                }
                c.bus.write32(POOL_NEXT, POOL);
                c.bus.write32(GAME_GP - GP_KEY_SCALE, 0x3f36_db6e);
                c.bus.write32(GAME_GP - GP_KEY_MARGIN, 0x3e4c_cccd);
                fill(c, r, this, 0x28);
                let mode = seed % 16;
                let (old_pattern, new_pattern) = if (2..6).contains(&mode) {
                    let p = (seed / 3) % 8;
                    (p, (p + 1 + (seed / 7) % 7) % 8)
                } else {
                    let p = (seed / 5) % 8;
                    (p, p)
                };
                let centre = centre_for(r, new_pattern);
                put_box(c, r, new_box, centre);
                if mode < 2 {
                    for i in 0..8 {
                        let w = c.bus.read32(new_box + 4 * i);
                        c.bus.write32(old_box + 4 * i, w);
                    }
                } else {
                    let centre = centre_for(r, old_pattern);
                    put_box(c, r, old_box, centre);
                }
                let scratch = DATA + 0x1_0300;
                assert!(spatial_key_from_aabb(c, scratch, new_box).is_ok());
                let new = get_key(c, scratch);
                for s in 0..8u32 {
                    let root = root_address(this, [s >> 2, (s >> 1) & 1, s & 1]);
                    let table = tables + 0x80 * s;
                    // The words past the 11 too: the move's lists 3..7 are read there.
                    for i in 0..0x20 {
                        c.bus.write32(table + 4 * i, 0);
                    }
                    if (seed / 16 + s) % 3 == 0 {
                        let word = (seed / 16 + s * 5) % TABLE_WORDS;
                        let v = if word < TABLE_CHILDREN {
                            empty_node
                        } else {
                            lone_item
                        };
                        c.bus.write32(table + 4 * word, v);
                    }
                    c.bus.write32(root, r.next_u32() % 20);
                    c.bus.write32(root + KEY_X, r.next_u32() % 5);
                    c.bus.write32(root + KEY_Y, r.next_u32() % 5);
                    c.bus.write32(root + KEY_Z, r.next_u32() % 5);
                    c.bus.write32(root + ROOT_TABLE, table);
                }
                if mode >= 6 {
                    // (level difference, axis that is off by one).
                    let (d, bad): (i32, Option<usize>) = [
                        (-1, None),
                        (0, None),
                        (0, Some(0)),
                        (0, Some(1)),
                        (0, Some(2)),
                        (1, None),
                        (2, Some(0)),
                        (3, Some(1)),
                        (1, Some(2)),
                        (5, None),
                    ][(mode - 6) as usize];
                    let root = root_address(this, new.signs());
                    let shift = d.max(0) as u32;
                    let want = [new.x >> shift, new.y >> shift, new.z >> shift];
                    c.bus.write32(root, new.level.wrapping_add(d) as u32);
                    for (i, v) in want.iter().enumerate() {
                        let v = if bad == Some(i) {
                            v.wrapping_add(1)
                        } else {
                            *v
                        };
                        c.bus.write32(root + KEY_X + 4 * i as u32, v as u32);
                    }
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(1 + r.next_u32() % 7);
                c.g[A2][0] = sx(DATA + 0x2_0000 + 0x40 * (seed % 8));
                c.g[A3][0] = sx(new_box);
                c.g[T0][0] = sx(old_box);
                // Whole registers: stray upper halves reach the callees as they are.
                if seed % 3 == 1 {
                    c.g[A1][0] = wide(1 + r.next_u32() % 7, r);
                }
                if seed % 4 == 1 {
                    c.g[A2][0] = wide(DATA + 0x2_0000 + 0x40 * (seed % 8), r);
                }
                if seed % 5 == 1 {
                    c.g[A3][0] = wide(new_box, r);
                }
                if seed % 7 == 1 {
                    c.g[T0][0] = wide(old_box, r);
                }
                // Half the seeds: both boxes are typed (`tBoundBox`, as the modifiers'
                // constructors adopt them).
                if r.next_u32() % 2 == 0 {
                    hold_live::<BoundBox>(c, old_box);
                    hold_live::<BoundBox>(c, new_box);
                }
            },
        );
    }
}
