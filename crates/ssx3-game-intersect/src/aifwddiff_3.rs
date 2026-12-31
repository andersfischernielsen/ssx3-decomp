//! `aifwddiff` (the forward-difference cache, the spatial hash, the sphere-tree level walks),
//! native (`docs/plans/single-loop.md`, cluster n10, list `list-n10-intersect-aifwddiff-3`): the
//! cache construction, the spatial hash insertion with its root growth, the chunk header parse of
//! a sphere tree, the tree-against-shape test and the two level walks.
//!
//! The cache and its entries are typed (`ssx3_game_base::race::FwdDiffCache`, `FwdDiff`: every
//! entry is adopted before `AIFwdDiffCache_Init` links it). The spatial hash and its nodes are
//! typed too (`ssx3_game_base::nash`: the roots of `NashHash`, through `read_hash`/`with_hash`, and
//! the `NashCell`s, adopted where `new_node` allocates them): `SpatialHash_Insert` gets the address
//! of a root, and the hash is that address less the root's offset for the key's sign octant (the
//! octant every caller picks the root by). The sphere trees and their level blocks stay in guest
//! RAM where the register-level code still reads them, through the named offsets below. Calls into
//! code that is still register level (the allocators, `EA_MemSet`/`EA_MemCopy`, the cache entry
//! constructor, the mask lookup, the node collision and the draw method of the world object) are
//! `gcall`s (`call_raw` for whole registers) by address, with the registers beyond `a0..a3` the
//! callee reads (`t0..t2`, `f12`) set first, so the call logs match the old bodies'.
//! `SpatialHash_InsertAtKey` (typed, this crate) is called as a Rust function with the root's key
//! as a value.
//!
//! The argument registers are 64-bit where the old body tests or hands them on whole (the walk's
//! `level` and `end` signed compare, the zero tests of the header buffer and of the cache count,
//! the pointers and words passed on unchanged to a callee) and 32-bit where it addresses memory
//! or adds with `addiu`/`addu`/`mult` (the low word, sign-extended into the result); the callee's
//! whole `v0` is tested where the old body tests it. `call_raw` passes such doublewords.
//!
//! The float work is the old bodies': the leaf radius is `scale * unit` on the FPU (`FpuF32`), the
//! child origin `pos + dir * step` of the level walk is a VU0 `vmul` by a broadcast and a `vadd`
//! (`VuF32`). The vector the leaf hands to the draw method, the child origin handed to the
//! recursion and the two table lengths `ParseHeader` reads back are lent guest memory
//! (`scratch::lend`, one quadword each) for the calls that take their addresses.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (except the buffers above), the stale argument registers the old bodies leave
//! behind for callees that do not read them, the VU0 registers (`vf3`..`vf5`, ACC), `HI`/`LO`
//! and the scratch quadwords the walk keeps in its frame. Two
//! deliberate halts instead of runaways: `AIFwdDiffCache_Init` with more than `MAX_ENTRIES`
//! constructor calls (the old loop counts the low word of the count down to -1: a negative
//! 32-bit count, or a low word of 0 under a non-zero high word, calls the constructor about four
//! billion times; a negative doubleword with a small low word is bounded and runs as the old
//! body does) and a spatial-hash root that grows more than `MAX_GROWTH` times (the old body loops
//! forever on a cell its levels can never contain). No kernel service is used.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashCell, NashHash, read_hash, with_cell, with_hash};
use ssx3_game_base::race::{
    FwdDiff, RiderSphereTree, read_fwd_diff_cache, with_fwd_diff, with_fwd_diff_cache,
};
use ssx3_game_base::scratch::lend;

use crate::aifwddiff::{Key, root_holds};
use crate::aifwddiff_2::{push_item, spatial_hash_insert_at_key_key};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `operator_new_named(size, name, flags, 0)`.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `EA_MemCopy(dst, src, len)`.
const EA_MEM_COPY: u32 = 0x003e_6574;
/// `AIFwdDiffCacheEntry` constructor `(entry)`.
const CACHE_ENTRY_CTOR: u32 = 0x0034_0970;
/// `SphereTree_CollideSphereNode(tree, node, origin, 0)` with `t0 = 0`, `t1`, `t2` the caller's
/// two words and `f12` the radius; non-zero when the node hits.
const SPHERE_TREE_COLLIDE_NODE: u32 = 0x0032_cdb0;
/// `SpatialHash_InsertAtKey(node, idx, item, cell)` with `t0` the start key: called as a Rust
/// function.
#[cfg(test)]
const SPATIAL_HASH_INSERT_AT_KEY: u32 = 0x0032_8660;
/// `SphereTree_WalkLevelsRecursive(tree, end, pos, level)` with `t0 = off`.
const WALK_LEVELS_RECURSIVE: u32 = 0x0032_81d0;

// --- Globals and allocation names. -----------------------------------------------------------

/// The word at `gp + 0x2a90`: the world object whose draw method renders a walk leaf.
const LEAF_OBJECT_PTR: u32 = 0x004a_5b80;
/// The vtable pointer inside that object.
const LEAF_VTABLE: u32 = 0x10d8;
/// The draw method's vtable slot (`{ short delta; short; fn }`, 8 bytes each).
const LEAF_SLOT: u32 = 87;
/// Allocation names of the spatial-hash nodes and of the cache's entries and buckets.
const NAME_NODE: u32 = 0x004a_3fc0;
const NAME_CACHE_ENTRIES: u32 = 0x0048_e4f8;
const NAME_CACHE_BUCKETS: u32 = 0x0048_e508;

// --- Sphere tree (the `self` of the walks, the header parse and the shape test). ---------------

/// The eight child direction quadwords (16 bytes each).
const TREE_DIRS: u32 = 0x00;
/// The tree origin quadword (the block origin, then `1.0`).
const TREE_ORIGIN: u32 = 0x80;
/// The unit scale (a float).
const TREE_UNIT: u32 = 0x90;
/// The current level block (a pointer).
const TREE_BLOCK: u32 = 0x98;
/// The embedded level block the header parse makes current.
const TREE_EMBEDDED: u32 = 0xc0;

// --- Level block. ---------------------------------------------------------------------------

const BLK_CTX: u32 = 0x00;
const BLK_CTX_AUX: u32 = 0x04;
/// Non-zero: the masks come from the cache (`SphereTreeCache_GetMasks`).
const BLK_FLAG: u32 = 0x08;
/// The number of levels.
const BLK_COUNT: u32 = 0x0c;
const BLK_LOADED: u32 = 0x10;
/// The origin (three floats).
const BLK_ORIGIN: u32 = 0x14;
/// The level records (12 bytes each).
const BLK_LEVELS: u32 = 0x20;
/// The data after the level records.
const BLK_NEXT: u32 = 0x24;
/// The child masks (one byte per node, bit `i` set: child `i` exists).
const BLK_MASKS: u32 = 0x28;

// --- Level record. --------------------------------------------------------------------------

const LEVEL_SIZE: u32 = 12;
/// The leaf scale (a float).
const LEVEL_SCALE: u32 = 0;
/// The node stride (an integer): the child index scales it into the mask offset.
const LEVEL_STRIDE: u32 = 8;
/// The child step (a float): the `+4` field of the next record.
const LEVEL_CHILD_STEP: u32 = 0x10;

// --- Shape of the tree test. ----------------------------------------------------------------

/// The first node (`+0x10`) and its radius (`+0x20`, a float).
const SHAPE_NODE: u32 = 0x10;
const SHAPE_RADIUS: u32 = 0x20;
/// The number of sub-nodes.
const SHAPE_COUNT: u32 = 0x2c;
/// The sub-nodes: 0x20 bytes each, the node at `+0`, its radius at `+0x10`.
const SHAPE_SUBS: u32 = 0x30;
const SUB_SIZE: u32 = 0x20;
const SUB_RADIUS: u32 = 0x10;

// --- Spatial hash. --------------------------------------------------------------------------

/// Test fixtures: a root (`NashRoot`): the level, x (y and z follow), then the top node.
#[cfg(test)]
const ROOT_LEVEL: u32 = 0x00;
#[cfg(test)]
const ROOT_X: u32 = 0x04;
#[cfg(test)]
const ROOT_NODE: u32 = 0x10;
/// The bytes of a node's child pointers (the `EA_MemSet` of a new node).
const NODE_CHILDREN_BYTES: u32 = 0x20;
/// More root growths than any real level difference needs: halt.
const MAX_GROWTH: u32 = 256;

// --- Forward-difference cache. --------------------------------------------------------------

/// More constructor calls than the 32 MB of RAM can hold entries: halt.
const MAX_ENTRIES: u64 = 0x2000;

/// The header fields `ParseHeader` copies into the block: (block offset, buffer offset, length).
const HEADER_COPIES: [(u32, u32, u32); 6] = [
    (BLK_FLAG, 0x08, 4),
    (BLK_COUNT, 0x0c, 4),
    (BLK_ORIGIN, 0x10, 0xc),
    (0x2c, 0x1c, 0xc),
    (0x38, 0x28, 0x24),
    (0x5c, 0x4c, 0x24),
];

// --- Helpers. -------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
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

/// A doubleword at any alignment (the `ldl`/`ldr` pair).
fn ld_unaligned(c: &mut Cpu, a: u32) -> u64 {
    if a & 7 == 0 {
        return c.bus.read64(a);
    }
    (0..8).fold(0, |v, i| {
        v | (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i)
    })
}

/// The 16-byte key at `at` (any alignment: the two doublewords the old body copies it with).
fn read_key(c: &mut Cpu, at: u32) -> Key {
    let lo = ld_unaligned(c, at);
    let hi = ld_unaligned(c, at.wrapping_add(8));
    Key {
        level: lo as i32,
        x: (lo >> 32) as i32,
        y: hi as i32,
        z: (hi >> 32) as i32,
    }
}

/// Call the guest function at `f` with the argument registers as given (doublewords the old body
/// hands on unchanged); its whole `v0`.
fn call_raw(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- SpatialHash_Insert. ----------------------------------------------------------------------

/// A new node's block, adopted as a typed cell (the list heads and the children are cleared by
/// the callers, in the order the old body does).
fn new_node(c: &mut Cpu) -> R<u32> {
    let n = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        NashCell::SIZE,
        NAME_NODE,
        0x2000_0000,
        0,
    )?;
    c.object::<NashCell>(n);
    Ok(n)
}

fn clear_lists(c: &mut Cpu, node: u32) {
    with_cell(c, node, |n| n.lists = [0; 3]);
}

/// The child words, by `EA_MemSet` in a lent window of the cell.
fn clear_children(c: &mut Cpu, node: u32) -> R<()> {
    c.lend_span(node, NODE_CHILDREN_BYTES, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, node, 0, NODE_CHILDREN_BYTES)
    })?;
    Ok(())
}

/// Make the root `o` of the hash one level coarser: the old top node becomes the child of a new
/// top node at the slot the old cell has inside the parent cell.
fn grow_root(c: &mut Cpu, hash: u32, o: usize) -> R<()> {
    let root = read_hash(c, hash, |h| h.roots[o]);
    let parent = root.xyz.map(|v| v >> 1);
    let node = new_node(c)?;
    clear_lists(c, node);
    // The old cell's half of the parent cell on each axis: 0 or 1.
    let [xb, yb, zb]: [u32; 3] =
        std::array::from_fn(|k| (root.xyz[k] as u32).wrapping_sub((parent[k] as u32) << 1));
    clear_children(c, node)?;
    with_hash(c, hash, |h| {
        let r = &mut h.roots[o];
        r.level = root.level.wrapping_add(1);
        r.xyz = parent;
        r.cell = node;
    });
    let slot = (xb * 4 + yb * 2 + zb) as usize;
    with_cell(c, node, |n| n.children[slot] = root.cell);
    Ok(())
}

/// `SpatialHash_Insert(root, idx, item, cell)`: an empty hash takes the cell as its root and the
/// item in list `idx` of a new top node; otherwise the root grows until it contains `cell`, then
/// `SpatialHash_InsertAtKey` descends to the cell's node. The old body addresses with the low
/// words of `root`, `item` and `cell` and hands the whole registers on to `InsertAtKey`, whose
/// port uses their low words too. The root is the one of the key's sign octant, so the hash is
/// `root` less that root's offset.
fn spatial_hash_insert(c: &mut Cpu, root: u32, idx: u32, item: u32, cell: u32) -> R<()> {
    let key = read_key(c, cell);
    let o = key.octant();
    let hash = root.wrapping_sub(NashHash::root_offset(o));
    let o = o as usize;
    if read_hash(c, hash, |h| h.roots[o].cell) == 0 {
        with_hash(c, hash, |h| {
            h.roots[o].level = key.level;
            h.roots[o].xyz = [key.x, key.y, key.z];
        });
        let node = new_node(c)?;
        clear_lists(c, node);
        clear_children(c, node)?;
        with_hash(c, hash, |h| h.roots[o].cell = node);
        let node = read_hash(c, hash, |h| h.roots[o].cell);
        push_item(c, node, idx, item);
        return Ok(());
    }
    let mut grown = 0;
    while !root_holds(&read_hash(c, hash, |h| h.roots[o]), key) {
        grown += 1;
        if grown > MAX_GROWTH {
            return Err(halt(
                c,
                "SpatialHash_Insert: the root never contains the cell",
            ));
        }
        grow_root(c, hash, o)?;
    }
    // `SpatialHash_InsertAtKey` (typed, this crate) from the root's key, by value; it uses the
    // low words of the item and the cell.
    let root = read_hash(c, hash, |h| h.roots[o]);
    spatial_hash_insert_at_key_key(c, root.cell, idx, item, cell, Key::of_root(&root))
}

// --- cPS2ChunkResolve_ParseHeader. ----------------------------------------------------------

/// `cPS2ChunkResolve_ParseHeader(self, buf, ctx)`: make the embedded block current, copy the
/// header fields of `buf` into it, point it at the level records and the data after them, set the
/// origin quadword (block origin, then `1.0`); returns the byte size the header and its two
/// tables take (0 for no buffer). `buf_reg` is tested whole (a high word alone makes a buffer at
/// address 0) and handed whole to the first copy; the rest is the low words.
fn chunk_resolve_parse_header(c: &mut Cpu, this_reg: u64, buf_reg: u64, ctx: u32) -> R<u32> {
    if buf_reg == 0 {
        return Ok(0);
    }
    let (this, buf) = (this_reg as u32, buf_reg as u32);
    let embedded = this.wrapping_add(TREE_EMBEDDED);
    wr32(c, embedded.wrapping_add(BLK_CTX), ctx);
    wr32(c, embedded.wrapping_add(BLK_CTX_AUX), 0);
    wr32(c, this.wrapping_add(TREE_BLOCK), embedded);
    wr32(c, embedded.wrapping_add(BLK_LOADED), 1);
    // The two size words are lent to the copies (they fill them) and read once after them.
    let (len0, len1) = lend(c, 0x10, |c, at| -> R<_> {
        call_raw(c, EA_MEM_COPY, [sx(at), buf_reg, 4, 0])?;
        ssx3_game_libc::mem::call_ea_mem_copy(c, at.wrapping_add(4), buf.wrapping_add(4), 4)?;
        Ok((rd32(c, at), rd32(c, at.wrapping_add(4))))
    })?;
    for (dst, src, len) in HEADER_COPIES {
        let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
        ssx3_game_libc::mem::call_ea_mem_copy(
            c,
            blk.wrapping_add(dst),
            buf.wrapping_add(src),
            len,
        )?;
    }
    let levels = buf.wrapping_add(0x70);
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    wr32(c, blk.wrapping_add(BLK_LEVELS), levels);
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    let count = rd32(c, blk.wrapping_add(BLK_COUNT));
    let next = levels.wrapping_add(count.wrapping_add(1).wrapping_mul(LEVEL_SIZE));
    wr32(c, blk.wrapping_add(BLK_NEXT), next);
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    let end = next.wrapping_add(len1).wrapping_add(len0);
    if rd32(c, blk.wrapping_add(BLK_FLAG)) == 0 {
        let v = rd32(c, blk.wrapping_add(BLK_NEXT));
        wr32(c, blk.wrapping_add(BLK_MASKS), v);
    } else {
        wr32(c, blk.wrapping_add(BLK_MASKS), 0);
    }
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    let origin = [
        rd32(c, blk.wrapping_add(BLK_ORIGIN)),
        rd32(c, blk.wrapping_add(BLK_ORIGIN + 4)),
        rd32(c, blk.wrapping_add(BLK_ORIGIN + 8)),
        VuF32::ONE.0,
    ];
    wrq(c, this.wrapping_add(TREE_ORIGIN), origin.map(VuF32));
    Ok(end.wrapping_sub(buf))
}

// --- AIFwdDiffCache_Init. -------------------------------------------------------------------

/// `AIFwdDiffCache_Init(self, n)`: allocate and construct `n` entries, link them into a ring
/// (each entry's `id` is `-1`), and allocate `2 * n + 13` buckets. `n_reg` is the register whole:
/// the old body multiplies, shifts and counts with its low word, skips the constructor loop for a
/// zero doubleword and the link loop for a doubleword that is not positive. The constructor loop
/// counts the low word down to -1, so it runs `low word` times (2^32 times for a zero low word
/// under a non-zero high word, which halts like the negative words above `MAX_ENTRIES`); the
/// link loop then runs `low word` times.
fn cache_init(c: &mut Cpu, this: u32, n_reg: u64) -> R<()> {
    let n = n_reg as u32;
    let ctors = match (n_reg, n) {
        (0, _) => 0,
        (_, 0) => 1u64 << 32,
        _ => n as u64,
    };
    if ctors > MAX_ENTRIES {
        return Err(halt(
            c,
            "AIFwdDiffCache_Init: the constructor loop would run more than MAX_ENTRIES times",
        ));
    }
    let size = n.wrapping_mul(FwdDiff::STRIDE);
    let mem_reg = call_raw(
        c,
        OPERATOR_NEW_NAMED,
        [sx(size), sx(NAME_CACHE_ENTRIES), 0, 0],
    )?;
    let mem = mem_reg as u32;
    let mut entry = mem_reg;
    for _ in 0..ctors {
        call_raw(c, CACHE_ENTRY_CTOR, [entry, 0, 0, 0])?;
        entry = sx((entry as u32).wrapping_add(FwdDiff::STRIDE));
    }
    with_fwd_diff_cache(c, this, |x| x.cache = mem);
    if (n_reg as i64) > 0 {
        for i in 0..n {
            let off = i.wrapping_mul(FwdDiff::STRIDE);
            let base = read_fwd_diff_cache(c, this, |x| x.cache).wrapping_add(off);
            // The entry's bytes are the typed object's from here on.
            let e = c.object::<FwdDiff>(base);
            e.next = base.wrapping_add(FwdDiff::STRIDE);
            e.prev = base.wrapping_sub(FwdDiff::STRIDE);
            e.key = FwdDiff::UNUSED;
        }
    }
    let buckets = n.wrapping_shl(1).wrapping_add(13);
    // The ends close the ring: the first's previous is the last, the last's next is the first.
    let first = read_fwd_diff_cache(c, this, |x| x.cache);
    let last = first.wrapping_add(size).wrapping_sub(FwdDiff::STRIDE);
    with_fwd_diff(c, first, |x| x.prev = last);
    let first = read_fwd_diff_cache(c, this, |x| x.cache);
    let last = first.wrapping_add(size).wrapping_sub(FwdDiff::STRIDE);
    with_fwd_diff(c, last, |x| x.next = first);
    let first = read_fwd_diff_cache(c, this, |x| x.cache);
    with_fwd_diff_cache(c, this, |x| {
        x.hash_size = buckets;
        x.age_queue = first;
    });
    let table = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        buckets << 2,
        NAME_CACHE_BUCKETS,
        0x8000_0000,
        0,
    )?;
    with_fwd_diff_cache(c, this, |x| x.patch_hash = table);
    Ok(())
}

// --- Sphere-tree shape test and level walks. ------------------------------------------------

/// Refresh the current block's masks from the cache when the block asks for it.
fn refresh_masks(c: &mut Cpu, this: u32) -> R<()> {
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    if rd32(c, blk.wrapping_add(BLK_FLAG)) != 0 {
        let masks = crate::riderspheretree_9::call_sphere_tree_cache_get_masks(c, blk)?;
        let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
        wr32(c, blk.wrapping_add(BLK_MASKS), masks);
    }
    Ok(())
}

/// One node of the shape against the tree: whether `SphereTree_CollideSphereNode` answers
/// non-zero (the whole `v0`, as the old body tests it). The callee reads `a0..a3`, `t0..t2` and
/// `f12` only (not `t3`, `f13`..`f15`); `a2` and `a3` of the caller go to it whole in `t1` and
/// `t2`.
fn collide_node(
    c: &mut Cpu,
    this_reg: u64,
    node: u32,
    radius: u32,
    a2_reg: u64,
    a3_reg: u64,
) -> R<bool> {
    c.g[T0][0] = 0;
    c.g[T1][0] = a2_reg;
    c.g[T2][0] = a3_reg;
    c.f[12] = radius;
    let origin = (this_reg as u32).wrapping_add(TREE_ORIGIN);
    let hit = call_raw(
        c,
        SPHERE_TREE_COLLIDE_NODE,
        [this_reg, sx(node), sx(origin), 0],
    )?;
    Ok(hit != 0)
}

/// `RiderSphereTree_CollideSphereTree(self, shape, a2, a3)`: 1 when the shape's first node hits
/// the tree and either the shape has no sub-nodes or one of them hits too, else 0 (a negative
/// count of sub-nodes: 0). `self`, `a2` and `a3` are the registers whole (handed to the node
/// test unchanged); the shape and the block are addressed by their low words.
fn rider_sphere_tree_collide(
    c: &mut Cpu,
    this_reg: u64,
    shape_reg: u64,
    a2_reg: u64,
    a3_reg: u64,
) -> R<u32> {
    let shape = shape_reg as u32;
    refresh_masks(c, this_reg as u32)?;
    // The shape can be a live `RiderSphereTree`: the node test reads the centres through pointers.
    c.peek_span(shape, RiderSphereTree::SIZE, |c| {
        collide_shape(c, this_reg, shape, a2_reg, a3_reg)
    })
}

/// The shape's nodes against the tree, on the shape's guest bytes.
fn collide_shape(c: &mut Cpu, this_reg: u64, shape: u32, a2_reg: u64, a3_reg: u64) -> R<u32> {
    let radius = rd32(c, shape.wrapping_add(SHAPE_RADIUS));
    if !collide_node(
        c,
        this_reg,
        shape.wrapping_add(SHAPE_NODE),
        radius,
        a2_reg,
        a3_reg,
    )? {
        return Ok(0);
    }
    let count = rd32(c, shape.wrapping_add(SHAPE_COUNT)) as i32;
    if count == 0 {
        return Ok(1);
    }
    if count <= 0 {
        return Ok(0);
    }
    let mut i = 0i32;
    loop {
        let sub = shape
            .wrapping_add(SHAPE_SUBS)
            .wrapping_add(SUB_SIZE.wrapping_mul(i as u32));
        let radius = rd32(c, sub.wrapping_add(SUB_RADIUS));
        if collide_node(c, this_reg, sub, radius, a2_reg, a3_reg)? {
            return Ok(1);
        }
        i = i.wrapping_add(1);
        if i >= rd32(c, shape.wrapping_add(SHAPE_COUNT)) as i32 {
            return Ok(0);
        }
    }
}

/// `SphereTree_WalkLevels(self)`: refresh the masks, then walk all the block's levels from the
/// tree origin (`self` goes on whole).
fn sphere_tree_walk_levels(c: &mut Cpu, this_reg: u64) -> R<()> {
    let this = this_reg as u32;
    refresh_masks(c, this)?;
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    let end = rd32(c, blk.wrapping_add(BLK_COUNT));
    c.g[T0][0] = 0;
    call_raw(
        c,
        WALK_LEVELS_RECURSIVE,
        [this_reg, sx(end), sx(this.wrapping_add(TREE_ORIGIN)), 0],
    )?;
    Ok(())
}

/// `SphereTree_WalkLevelsRecursive(self, end, pos, level, off)`: above the last level, for each
/// child `i` of the node (mask byte `off` of the block's masks, bit `i`) recurse at the child
/// origin `pos + dir[i] * step` one level down, with mask offset `(i + 1) * stride + off`; at the
/// last level draw the node through the world object's slot-87 method with the radius
/// `levelScale * unit`, the origin `pos` and the vector `(1, 0, 1, 0)`. `level` is compared with
/// `end` as signed doublewords, as the old body does (`level_reg < end_reg`); the level record
/// offset, the child level and the mask offset use the low words, and `self`, `end` and `pos` go
/// on whole (`self` and `end` into the recursion, `pos` into the draw call).
fn sphere_tree_walk_levels_recursive(
    c: &mut Cpu,
    this_reg: u64,
    end_reg: u64,
    pos_reg: u64,
    level_reg: u64,
    off: u32,
) -> R<()> {
    let (this, pos, level) = (this_reg as u32, pos_reg as u32, level_reg as u32);
    let lv = level.wrapping_mul(LEVEL_SIZE);
    if (level_reg as i64) < (end_reg as i64) {
        let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
        let levels = rd32(c, blk.wrapping_add(BLK_LEVELS));
        let step = VuF32(rd32(
            c,
            levels.wrapping_add(lv).wrapping_add(LEVEL_CHILD_STEP),
        ));
        for i in 0..8u32 {
            let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
            let masks = rd32(c, blk.wrapping_add(BLK_MASKS));
            let byte = c.lbu(masks.wrapping_add(off)) as u32;
            if (byte >> i) & 1 == 0 {
                continue;
            }
            let dir = rdq(c, this.wrapping_add(TREE_DIRS + 16 * i));
            let at = rdq(c, pos);
            let child: V4 = std::array::from_fn(|k| at[k] + dir[k] * step);
            // The child origin is lent to the recursion (it reads it through `pos`).
            lend(c, 0x10, |c, buf| {
                wrq(c, buf, child);
                let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
                let levels = rd32(c, blk.wrapping_add(BLK_LEVELS));
                let stride = rd32(c, levels.wrapping_add(lv).wrapping_add(LEVEL_STRIDE));
                c.g[T0][0] = sx((i + 1).wrapping_mul(stride).wrapping_add(off));
                call_raw(
                    c,
                    WALK_LEVELS_RECURSIVE,
                    [this_reg, end_reg, sx(buf), sx(level.wrapping_add(1))],
                )
            })?;
        }
        return Ok(());
    }
    let blk = rd32(c, this.wrapping_add(TREE_BLOCK));
    let world = rd32(c, LEAF_OBJECT_PTR);
    let levels = rd32(c, blk.wrapping_add(BLK_LEVELS));
    let unit = FpuF32(rd32(c, this.wrapping_add(TREE_UNIT)));
    let scale = FpuF32(rd32(c, levels.wrapping_add(lv).wrapping_add(LEVEL_SCALE)));
    let radius = scale * unit;
    // The vector `(1, 0, 1, 0)` is lent to the draw method.
    lend(c, 0x10, |c, buf| {
        wr32(c, buf, VuF32::ONE.0);
        wr32(c, buf.wrapping_add(4), 0);
        wr32(c, buf.wrapping_add(8), VuF32::ONE.0);
        wr32(c, buf.wrapping_add(0xc), 0);
        let vtable = rd32(c, world.wrapping_add(LEAF_VTABLE));
        let slot = vtable.wrapping_add(LEAF_SLOT * 8);
        let delta = c.lh(slot) as u32;
        let method = rd32(c, slot.wrapping_add(4));
        c.f[12] = radius.0;
        c.g[T0][0] = sx(world);
        call_raw(
            c,
            method,
            [sx(world.wrapping_add(delta)), pos_reg, sx(buf), 4],
        )
    })?;
    Ok(())
}

// --- Adapters. -------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `done_void` for a function with a 32-bit result.
fn done_value(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        done_void(c, ra, Ok(()));
    }
}

fn a_spatial_hash_insert(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spatial_hash_insert(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_chunk_resolve_parse_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = chunk_resolve_parse_header(c, arg64(c, 0), arg64(c, 1), arg(c, 2));
    done_value(c, ra, r);
}

fn a_cache_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cache_init(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rider_sphere_tree_collide(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_sphere_tree_collide(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_value(c, ra, r);
}

fn a_sphere_tree_walk_levels(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_walk_levels(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_sphere_tree_walk_levels_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sphere_tree_walk_levels_recursive(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0032_8c20, a_spatial_hash_insert, "SpatialHash_Insert"),
    (
        0x0032_7da8,
        a_chunk_resolve_parse_header,
        "cPS2ChunkResolve_ParseHeader",
    ),
    (0x0032_7890, a_cache_init, "AIFwdDiffCache_Init"),
    (
        0x0032_7f18,
        a_rider_sphere_tree_collide,
        "RiderSphereTree_CollideSphereTree",
    ),
    (
        0x0032_8170,
        a_sphere_tree_walk_levels,
        "SphereTree_WalkLevels",
    ),
    (
        0x0032_81d0,
        a_sphere_tree_walk_levels_recursive,
        "SphereTree_WalkLevelsRecursive",
    ),
];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, maybe_stale};

    const SEEDS: u32 = 120;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt).
    const GATE: u32 = DATA + 0x8030;
    const MAGIC: u32 = 0x5e0a_0003;

    // The call counters, the scripted answers and the records the fakes keep (a stray, missing or
    // narrowed register shows in the RAM diff: the records hold the registers whole).
    const CNT_ALLOC: u32 = DATA + 0x10000;
    const CNT_NEW: u32 = DATA + 0x10004;
    const CNT_CTOR: u32 = DATA + 0x10008;
    const CNT_MASKS: u32 = DATA + 0x1000c;
    const CNT_COLLIDE: u32 = DATA + 0x10010;
    const CNT_WALK: u32 = DATA + 0x10014;
    const CNT_VM: u32 = DATA + 0x10018;
    const CNT_COPY: u32 = DATA + 0x1001c;
    /// Nonzero: the node collision also keeps the centre at `a1` ([`REC_CENTRE`]).
    const KEEP_CENTRES: u32 = DATA + 0x10020;
    /// The high words of the `v0` the allocator `operator_new_named` answers (the first block,
    /// the second block).
    const HI_NEW: u32 = DATA + 0x10080;
    /// The doublewords the node collision answers, one per call.
    const SCRIPT: u32 = DATA + 0x10100;
    /// Per collide call (`0x30`): `t0`, `t1`, `t2` (words), then `t1`, `t2`, `a0` whole at `+0x10`.
    const REC_COLLIDE: u32 = DATA + 0x10200;
    /// Per memory copy call: `a1` whole.
    const REC_COPY: u32 = DATA + 0x10480;
    /// Per entry constructor call: `a0` whole.
    const REC_CTOR: u32 = DATA + 0x104c0;
    /// Per draw-method call (`0x40`): the quadwords at `a1` and `a2`, then `a0`, `a1`, `a3`, `t0`
    /// whole at `+0x20`.
    const REC_VM: u32 = DATA + 0x10500;
    /// Per walk call (`0x40`): `t0` whole, the quadword at `a2` at `+0x10`, then `a0`, `a1`, `a3`
    /// whole at `+0x20`.
    const REC_WALK: u32 = DATA + 0x10600;
    /// Per collide call: the quadword at `a1`.
    const REC_CENTRE: u32 = DATA + 0x10800;
    /// The word the result wrappers store `v0` to.
    const RESULT: u32 = DATA + 0x10ff0;

    // Fixture data.
    const TREE: u32 = DATA + 0x11000;
    const BLOCK: u32 = DATA + 0x11200;
    const CELL: u32 = DATA + 0x11300;
    const BUF: u32 = DATA + 0x12000;
    const ITEMS: u32 = DATA + 0x12400;
    const LEVELS: u32 = DATA + 0x13000;
    const OLD_NODE: u32 = DATA + 0x13400;
    const POOL: u32 = DATA + 0x14000;
    const POOL_STRIDE: u32 = 0x40;
    const POS: u32 = DATA + 0x14400;
    const MASKS: u32 = DATA + 0x14800;
    const WORLD: u32 = DATA + 0x15000;
    const VTABLE: u32 = DATA + 0x17000;
    const ENTRIES: u32 = DATA + 0x22000;
    const BUCKETS: u32 = DATA + 0x30000;
    /// A guest function with an override slot, used as the draw method.
    const VMETH: u32 = 0x0011_d660;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    /// Argument registers as given (doublewords that need not be sign-extended words).
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = *v;
        }
    }

    /// The register for the word `v`: its sign extension, or (`wide`) a doubleword with the same
    /// low word and a non-zero high word (not a sign extension for the addresses used here).
    fn reg(r: &mut Rng, v: u32, wide: bool) -> u64 {
        let hi = ((r.next_u32() & 0x7fff_fffe) | 1) as u64;
        if wide { hi << 32 | v as u64 } else { sx(v) }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// Floats with the edges: zeros, units, signs, a denormal, the largest finite, large and small.
    fn float(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                0x0000_0000,
                0x3f80_0000,
                0xbf80_0000,
                0x4000_0000,
                0x3f00_0000,
                0x42c8_0000,
                0xc2c8_0000,
                0x0000_0001,
                0x8000_0000,
                0x7f7f_ffff,
                0x3e99_999a,
                0x4479_0000,
            ],
        )
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). -------------------

    fn answer(c: &mut Cpu, v: u32) {
        answer64(c, sx(v))
    }

    /// Answer with a whole `v0` (not necessarily a sign-extended word).
    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn next(c: &mut Cpu, cell: u32) -> u32 {
        let n = c.bus.read32(cell);
        c.bus.write32(cell, n + 1);
        n
    }

    fn copy16(c: &mut Cpu, dst: u32, src: u32) {
        for k in 0..4 {
            let v = c.bus.read32(src + 4 * k);
            c.bus.write32(dst + 4 * k, v);
        }
    }

    /// The node allocator answers the blocks of the pool.
    fn do_alloc(c: &mut Cpu) {
        let n = next(c, CNT_ALLOC);
        answer(c, POOL + POOL_STRIDE * (n % 8))
    }

    /// `operator_new_named`: the first block is the entries, the second the buckets, each with
    /// the high word the fixture sets (non-zero: a `v0` that is not a sign-extended word).
    fn do_new_named(c: &mut Cpu) {
        let n = next(c, CNT_NEW);
        let hi = c.bus.read32(HI_NEW + 4 * (n % 2)) as u64;
        let block = if n % 2 == 0 { ENTRIES } else { BUCKETS };
        answer64(c, hi << 32 | block as u64)
    }

    fn do_memset(c: &mut Cpu) {
        let (dst, byte, len) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
        for i in 0..len.min(0x100) {
            c.bus.write8(dst.wrapping_add(i), byte);
        }
        answer(c, dst)
    }

    /// Copies the bytes (the source from its low word); records `a1` whole.
    fn do_memcopy(c: &mut Cpu) {
        let n = next(c, CNT_COPY);
        let src_reg = c.g[A1][0];
        put64(c, REC_COPY + 8 * (n % 8), src_reg);
        let (dst, src, len) = (c.g[A0][0] as u32, src_reg as u32, c.g[A2][0] as u32);
        let bytes: Vec<u8> = (0..len.min(0x40))
            .map(|i| c.bus.read8(src.wrapping_add(i)))
            .collect();
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(dst.wrapping_add(i as u32), *b);
        }
        answer(c, dst)
    }

    /// The entry constructor marks the entry (its order shows in the RAM diff) and records `a0`
    /// whole.
    fn do_ctor(c: &mut Cpu) {
        let n = next(c, CNT_CTOR);
        let entry_reg = c.g[A0][0];
        put64(c, REC_CTOR + 8 * (n % 8), entry_reg);
        let entry = entry_reg as u32;
        put32(c, entry.wrapping_add(0x10), n + 1);
        answer(c, entry)
    }

    /// The mask lookup answers a block of the mask area.
    fn do_masks(c: &mut Cpu) {
        let n = next(c, CNT_MASKS);
        answer(c, MASKS + 0x10 * (n % 4))
    }

    /// The node collision records the registers it reads (`a0..a3` and `f12` are in the call log;
    /// the body reads no `t3` and no `f13`..`f15`), then answers the next doubleword of the
    /// script.
    fn do_collide(c: &mut Cpu) {
        let n = next(c, CNT_COLLIDE);
        let rec = REC_COLLIDE + 0x30 * (n % 8);
        let (t0, t1, t2, a0) = (c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[A0][0]);
        put32(c, rec, t0 as u32);
        put32(c, rec + 4, t1 as u32);
        put32(c, rec + 8, t2 as u32);
        put64(c, rec + 0x10, t1);
        put64(c, rec + 0x18, t2);
        put64(c, rec + 0x20, a0);
        if c.bus.read32(KEEP_CENTRES) != 0 {
            let centre = c.g[A1][0] as u32;
            copy16(c, REC_CENTRE + 0x10 * (n % 8), centre);
        }
        let v = c.bus.read64(SCRIPT + 8 * (n % 16));
        answer64(c, v)
    }

    /// The recursion records `t0`, the origin quadword at `a2` and `a0`, `a1`, `a3`.
    fn do_walk(c: &mut Cpu) {
        let n = next(c, CNT_WALK);
        let rec = REC_WALK + 0x40 * (n % 8);
        let (t0, a0, a1, a3) = (c.g[T0][0], c.g[A0][0], c.g[A1][0], c.g[A3][0]);
        let pos = c.g[A2][0] as u32;
        put64(c, rec, t0);
        copy16(c, rec + 0x10, pos);
        put64(c, rec + 0x20, a0);
        put64(c, rec + 0x28, a1);
        put64(c, rec + 0x30, a3);
        answer(c, 0)
    }

    /// The draw method records the origin (`a1`), the vector (`a2`) and `a0`, `a1`, `a3`, `t0`.
    fn do_vmethod(c: &mut Cpu) {
        let n = next(c, CNT_VM);
        let rec = REC_VM + 0x40 * (n % 4);
        let (t0, a0, a1, a3) = (c.g[T0][0], c.g[A0][0], c.g[A1][0], c.g[A3][0]);
        let vec = c.g[A2][0] as u32;
        copy16(c, rec, a1 as u32);
        copy16(c, rec + 0x10, vec);
        put64(c, rec + 0x20, a0);
        put64(c, rec + 0x28, a1);
        put64(c, rec + 0x30, a3);
        put64(c, rec + 0x38, t0);
        answer(c, 0)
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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc do_alloc s10 OVERRIDE_00317D70 f_00317d70__generated;
        fake_new_named do_new_named s10 OVERRIDE_00317E30 f_00317e30__generated;
        fake_memset do_memset s14 OVERRIDE_003E6448 f_003e6448__generated;
        fake_memcopy do_memcopy s14 OVERRIDE_003E6574 f_003e6574__generated;
        fake_ctor do_ctor s11 OVERRIDE_00340970 f_00340970__generated;
        fake_masks do_masks s11 OVERRIDE_0032DF28 f_0032df28__generated;
        fake_collide do_collide s10 OVERRIDE_0032CDB0 f_0032cdb0__generated;
        fake_walk do_walk s10 OVERRIDE_003281D0 f_003281d0__generated;
        fake_vmethod do_vmethod s00 OVERRIDE_0011D660 f_0011d660__generated;
    }

    /// A scrambled machine at `entry` (the dispatcher-shaped twins need `pc`), the fakes armed,
    /// then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_mapped(typed, entry, fakes::kernel_map, fix)
    }

    /// [`run`] with a map of the old body's calls.
    fn run_mapped(
        typed: fn(&mut Cpu),
        entry: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// Wrap a register body so its `v0` reaches RAM (the oracle compares RAM).
    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    wrapped_v0!(new_parse_header, a_chunk_resolve_parse_header);
    wrapped_v0!(new_collide, a_rider_sphere_tree_collide);

    // --- SpatialHash_Insert. ---------------------------------------------------------------

    // Branches: an empty hash (the node is zero; six seeds in twelve): the cell is copied into
    // the root (the root and the cell at word-aligned but not doubleword-aligned addresses on
    // some seeds), a node comes from the allocator, the item goes to list 0 to 2 of it; and to
    // list 3 (the word after the three heads, preset to an existing item) the head is non-zero,
    // so the old head's previous link is set. A non-empty hash: the root already contains the
    // cell at once (the level difference 0 and above 0, the coordinates equal after the shift),
    // or it grows one to five times (the cell's level above the root's, so the difference is
    // negative; or a mismatch of x, y or z after the shift) with the old top node placed at one
    // of the eight child slots (the coordinates include negative ones), and then the real
    // `InsertAtKey` descends from the root's key to the cell (zero to five levels: through the
    // old top node, which has no children, or fresh nodes from the allocator fake) and puts the
    // item on list 0 to 2 of the node it reaches (the old top node's list empty or holding an
    // item). The old body calls `InsertAtKey` by address, the typed one as a Rust function: that
    // call is not compared, the calls it makes are. Each of the root, `idx`, the item and the
    // cell is on a random half of the seeds a doubleword with a non-zero high word (the low word
    // the address): the memory is addressed by the low words.
    #[test]
    fn spatial_hash_insert_boundary() {
        run_mapped(
            a_spatial_hash_insert,
            0x0032_8c20,
            insert_map,
            &|c, r, seed| {
                fill(c, r, ITEMS, 0x40);
                for k in 0..8 {
                    fill(c, r, POOL + POOL_STRIDE * k, 0x10);
                }
                fill(c, r, OLD_NODE, 0x10);
                fill(c, r, TREE, 8);
                fill(c, r, CELL, 8);
                let item = ITEMS + 0x10 * ((seed / 6) % 3);
                let kind = seed % 12;
                let root = TREE + 4 * ((seed / 12) % 2);
                let w = r.next_u32();
                if kind < 6 {
                    put32(c, root + ROOT_NODE, 0);
                    let idx = kind % 4;
                    if idx == 3 {
                        put32(c, POOL + 0x2c, ITEMS + 0x30);
                    }
                    let cell = CELL + 4 * (seed / 24 % 2) + (seed / 48 % 2);
                    let regs = [
                        reg(r, root, w & 1 != 0),
                        reg(r, idx, w & 2 != 0),
                        reg(r, item, w & 4 != 0),
                        reg(r, cell, w & 8 != 0),
                    ];
                    args64(c, &regs);
                    return;
                }
                let level = r.next_u32() % 4;
                let mut rk = [0i32; 3];
                for k in &mut rk {
                    *k = (r.next_u32() % 8) as i32 - 4;
                }
                let cell_level = (level + r.next_u32() % 5).wrapping_sub(2);
                let need = cell_level.wrapping_sub(level) as i32;
                let target = need.max(0) as u32 + (kind - 6) % 4;
                let e = level.wrapping_add(target).wrapping_sub(cell_level);
                put32(c, root + ROOT_LEVEL, level);
                for k in 0..3 {
                    put32(c, root + ROOT_X + 4 * k as u32, rk[k] as u32);
                }
                put32(c, root + ROOT_NODE, OLD_NODE);
                // The old top node: no children (the descent allocates below it), its lists
                // empty or one holding an item.
                for k in 0..11 {
                    put32(c, OLD_NODE + 4 * k, 0);
                }
                if seed / 12 % 2 == 1 {
                    put32(c, OLD_NODE + 0x20 + 4 * (seed / 24 % 3), ITEMS + 0x30);
                }
                put32(c, CELL, cell_level);
                for k in 0..3 {
                    let low = r.next_u32() & ((1u32 << e) - 1);
                    let v = (((rk[k] >> target) as u32) << e) | low;
                    put32(c, CELL + 4 + 4 * k as u32, v);
                }
                let regs = [
                    reg(r, root, w & 1 != 0),
                    reg(r, kind % 3, w & 2 != 0),
                    reg(r, item, w & 4 != 0),
                    reg(r, CELL, w & 8 != 0),
                ];
                args64(c, &regs);
            },
        );
    }

    /// The old body's call of `SpatialHash_InsertAtKey` (the typed side calls it as a Rust
    /// function): not compared.
    fn insert_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SPATIAL_HASH_INSERT_AT_KEY {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    // --- cPS2ChunkResolve_ParseHeader. -----------------------------------------------------

    // Branches: no buffer (one seed in seven: 0, nothing written); with a buffer, the block flag
    // zero (the masks pointer is the data pointer) or non-zero (the masks pointer is 0); the
    // level count 0, 1, 3, 16 and -1 (the data pointer wraps), the two table lengths small, a
    // page and huge (the result wraps); the memory copies run as a fake that copies bytes.
    #[test]
    fn chunk_resolve_parse_header_boundary() {
        run(new_parse_header, 0x0032_7da8, &|c, r, seed| {
            fill(c, r, TREE, 0x80);
            fill(c, r, BUF, 0x40);
            put32(c, BUF, pick(r, &[0, 4, 0x10, 0x24, 0x1000, 0xffff_fff0]));
            put32(
                c,
                BUF + 4,
                pick(r, &[0, 4, 0x10, 0x24, 0x1000, 0xffff_fff0]),
            );
            put32(c, BUF + 8, if seed % 2 == 0 { 0 } else { r.next_u32() | 1 });
            put32(c, BUF + 0xc, pick(r, &[0, 1, 3, 0x10, 0xffff_ffff]));
            let w = r.next_u32();
            // The buffer: none (0), a doubleword whose low word is 0 but not the whole (the
            // old body goes on, and reads from guest address 0), else the block in RAM.
            let buf = match seed % 7 {
                0 => 0,
                1 => ((w | 1) as u64) << 32,
                _ => reg(r, BUF, w & 1 != 0),
            };
            let this = reg(r, TREE, w & 2 != 0);
            let ctx = sx(r.next_u32());
            args64(c, &[this, buf, ctx]);
        });
    }

    // --- AIFwdDiffCache_Init. --------------------------------------------------------------

    // Branches: no entries (0: no constructor call, no entry link, the ring ends written at the
    // block's edges), and 1 to 4 entries (one constructor call each, in order; the first entry's
    // previous and the last entry's next close the ring). The count is a register whole: with a
    // non-zero high word and a low word of 3 or 4 (the old body counts and links with the low
    // word: a narrowed `n == 0`, `n > 0` or a 64-bit count fails), with a negative doubleword and
    // a small low word (the constructors run, the link loop does not). The block `operator_new`
    // answers has a non-zero high word on some seeds (the first constructor's `a0` is that `v0`
    // whole, the later ones are sign-extended words), and `self` too. Counts that would run the
    // constructor loop more than `MAX_ENTRIES` times halt, so they are not seeds.
    #[test]
    fn ai_fwd_diff_cache_init_boundary() {
        run(a_cache_init, 0x0032_7890, &|c, r, seed| {
            fill(c, r, ENTRIES - 0x1d00, 0x2600);
            fill(c, r, BUCKETS, 0x20);
            fill(c, r, TREE, 8);
            let n = [
                0,
                1,
                2,
                3,
                4,
                0x1_0000_0003,
                0xffff_ffff_0000_0002,
                0x8000_0000_0000_0001,
                0x2_0000_0004,
                0xffff_fffe_0000_0001,
            ][(seed % 10) as usize];
            let (h0, h1) = (r.next_u32(), r.next_u32());
            let (h0, h1) = ((h0 & 0x7fff_fffe) | 1, (h1 & 0x7fff_fffe) | 1);
            let (hi0, hi1) = match seed / 10 % 3 {
                0 => (0, 0),
                1 => (h0, 0),
                _ => (h0, h1),
            };
            put32(c, HI_NEW, hi0);
            put32(c, HI_NEW + 4, hi1);
            let this = reg(r, TREE, seed / 30 % 2 == 1);
            args64(c, &[this, n]);
        });
    }

    // --- RiderSphereTree_CollideSphereTree. ------------------------------------------------

    // Branches: the block's flag zero or non-zero (the masks refreshed); the first node misses
    // (the result 0) or hits; with no sub-nodes (1), a negative count (0), or 1 to 5 sub-nodes
    // where none hits (0 after the loop) or sub-node `h` hits (1, the later ones not tested).
    // The node test answers a doubleword and the old body tests it whole: the first answer is 0,
    // 1 or `0xffff_ffff_0000_0000` (a hit, though its low word is 0) and a sub-node's answer is 9
    // or `1 << 32` (a hit, likewise); a narrowed test fails those seeds. `self`, `shape`, `a2` and
    // `a3` are random on a half of the seeds a doubleword with a non-zero high word: the records
    // of each node call (`a0`, `t1`, `t2` whole) show them handed on unchanged.
    #[test]
    fn rider_sphere_tree_collide_boundary() {
        run(new_collide, 0x0032_7f18, &|c, r, seed| {
            fill(c, r, TREE, 0x60);
            fill(c, r, BLOCK, 0x20);
            fill(c, r, BUF, 0x40);
            put32(c, TREE + TREE_BLOCK, BLOCK);
            put32(
                c,
                BLOCK + BLK_FLAG,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            let count = [0, 1, 3, 5, 0xffff_ffff, 2][(seed / 2 % 6) as usize];
            put32(c, BUF + SHAPE_COUNT, count);
            let first = [0, 1, 0xffff_ffff_0000_0000][(seed % 3) as usize];
            let hit = (seed / 3) % 6;
            let sub: u64 = [9, 1 << 32][(seed / 36 % 2) as usize];
            put64(c, SCRIPT, first);
            for k in 0..8 {
                put64(c, SCRIPT + 8 + 8 * k, if k == hit { sub } else { 0 });
            }
            let (w, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            let regs = [
                reg(r, TREE, w & 1 != 0),
                reg(r, BUF, w & 2 != 0),
                reg(r, a2, w & 4 != 0),
                reg(r, a3, w & 8 != 0),
            ];
            args64(c, &regs);
            maybe_stale::<RiderSphereTree>(c, r, BUF);
        });
    }

    /// The node test reads the centres of a live shape through the pointers it is given: the
    /// bound's first, then each sphere's.
    #[test]
    fn rider_sphere_tree_collide_shows_the_live_centres() {
        const CENTRES: [[f32; 4]; 3] = [
            [1.0, 2.0, 3.0, 1.0],
            [-4.0, 5.0, 6.0, 1.0],
            [7.0, -8.0, 9.0, 1.0],
        ];
        let mut c = crate::difftest::fresh();
        let c = &mut *c;
        fakes::machine(c, 0, MAGIC as u64, 0);
        arm(c);
        put32(c, TREE + TREE_BLOCK, BLOCK);
        put32(c, KEEP_CENTRES, 1);
        // The bound is hit, the spheres are not: every node is tested.
        put64(c, SCRIPT, 1);
        for (at, centre) in [SHAPE_NODE, SHAPE_SUBS, SHAPE_SUBS + SUB_SIZE]
            .into_iter()
            .zip(CENTRES)
        {
            for (lane, v) in centre.into_iter().enumerate() {
                put32(c, BUF + at + 4 * lane as u32, v.to_bits());
            }
        }
        put32(c, BUF + SHAPE_COUNT, 2);
        adopt_stale::<RiderSphereTree>(c, BUF);
        let hit = rider_sphere_tree_collide(c, sx(TREE), sx(BUF), 0, 0);
        assert_eq!(hit.ok(), Some(0));
        assert_eq!(c.bus.read32(CNT_COLLIDE), 3);
        for (node, centre) in CENTRES.into_iter().enumerate() {
            let rec = REC_CENTRE + 0x10 * node as u32;
            let seen = [0, 4, 8, 12].map(|lane| f32::from_bits(c.bus.read32(rec + lane)));
            assert_eq!(seen, centre, "node {node}");
        }
    }

    // --- SphereTree_WalkLevels. ------------------------------------------------------------

    // Branches: the block's flag zero (no mask lookup) or non-zero (the mask lookup, its answer
    // stored in the block); the level count 0 to 7 handed to the recursion. `self` is a
    // doubleword with a non-zero high word on a half of the seeds (the recursion's `a0` whole
    // shows it handed on unchanged, with `t0` 0).
    #[test]
    fn sphere_tree_walk_levels_boundary() {
        run(a_sphere_tree_walk_levels, 0x0032_8170, &|c, r, seed| {
            fill(c, r, TREE, 0x60);
            fill(c, r, BLOCK, 0x20);
            put32(c, TREE + TREE_BLOCK, BLOCK);
            put32(
                c,
                BLOCK + BLK_FLAG,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            put32(c, BLOCK + BLK_COUNT, r.next_u32() % 8);
            let w = r.next_u32();
            let this = reg(r, TREE, w & 1 != 0);
            args64(c, &[this]);
        });
    }

    // --- SphereTree_WalkLevelsRecursive. ---------------------------------------------------

    // Branches: levels above the end (recursion: the mask bits of the byte at `off` random, so
    // none to all eight children; child origins from floats with the edges; the mask offset
    // `(i + 1) * stride + off`) at the levels 0, 1; the leaf (the level equal to or above the
    // end, or the end negative) at the levels 0 to 2: the draw method called through the world
    // object's slot 87 (delta 0, 0x10, -16, 0x20) with `scale * unit` in `f12`, the origin and
    // the lent vector `(1, 0, 1, 0)`, `t0` the world object.
    //
    // The old body compares `level < end` as signed doublewords. The (level, end) pairs
    // include noncanonical ones whose low words give the other answer than the whole:
    // `(0, 0xffff_ffff_0000_0003)` (leaf; its low word 3 would recurse), `(0, 1 << 32)` (recurses;
    // low word 0 would be the leaf), `(1 << 32, 3)` (leaf; low word 0 would recurse),
    // `(0xffff_ffff_0000_0005, 3)` (recurses; low word 5 would be the leaf) and
    // `(0x2_0000_0001, 0x1_0000_0003)` (leaf; the low words 1 < 3 would recurse). The recursion
    // passes `end` whole (the records of the calls show `a0`, `a1`, `a3`, `t0`), and `level + 1`
    // as the sign-extended low word.
    #[test]
    fn sphere_tree_walk_levels_recursive_boundary() {
        run(
            a_sphere_tree_walk_levels_recursive,
            0x0032_81d0,
            &|c, r, seed| {
                fill(c, r, TREE, 0x40);
                for k in 0..0x25 {
                    let v = float(r);
                    put32(c, TREE + 4 * k, v);
                }
                put32(c, TREE + TREE_BLOCK, BLOCK);
                fill(c, r, BLOCK, 0x10);
                put32(c, BLOCK + BLK_LEVELS, LEVELS);
                put32(c, BLOCK + BLK_MASKS, MASKS);
                for rec in 0..7 {
                    let at = LEVELS + 12 * rec;
                    let (scale, step) = (float(r), float(r));
                    let stride = pick(r, &[1, 2, 4, 8, 0xffff_fff8, 3]);
                    put32(c, at, scale);
                    put32(c, at + 4, step);
                    put32(c, at + 8, stride);
                }
                fill(c, r, MASKS, 0x10);
                for k in 0..4 {
                    let v = float(r);
                    put32(c, POS + 4 * k, v);
                }
                put32(c, GAME_GP + 0x2a90, WORLD);
                put32(c, WORLD + LEAF_VTABLE, VTABLE);
                let delta = pick(r, &[0, 0x10, 0xfff0, 0x20]);
                put32(c, VTABLE + LEAF_SLOT * 8, delta | r.next_u32() << 16);
                put32(c, VTABLE + LEAF_SLOT * 8 + 4, VMETH);
                let (level, end): (u64, u64) = [
                    (0, 1),
                    (0, 3),
                    (1, 2),
                    (2, 1),
                    (0, 0),
                    (0, 0xffff_ffff_ffff_fff0),
                    (2, 2),
                    (1, 4),
                    (0, 0xffff_ffff_0000_0003),
                    (0, 1 << 32),
                    (1 << 32, 3),
                    (0xffff_ffff_0000_0005, 3),
                    (0x2_0000_0001, 0x1_0000_0003),
                ][(seed % 13) as usize];
                let off = [0, 1, 2, 7][(seed / 13 % 4) as usize];
                let w = r.next_u32();
                let regs = [
                    reg(r, TREE, w & 1 != 0),
                    end,
                    reg(r, POS, w & 2 != 0),
                    level,
                    reg(r, off, w & 4 != 0),
                ];
                args64(c, &regs);
            },
        );
    }
}
