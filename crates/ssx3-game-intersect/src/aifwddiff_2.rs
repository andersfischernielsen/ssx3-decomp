//! `aifwddiff` (forward-difference cache and spatial hash), native (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-intersect-aifwddiff-2`): `AIFwdDiffCache_Get`,
//! `Collide_SphereVsBoxEdges`, `SpatialHash_Move`, `SpatialHash_InsertAtKey`,
//! `AIFwdDiffCache_BuildEntry` and `AIFwdDiffCache_ResetEntries`.
//!
//! The spatial-hash nodes are typed cells (`ssx3_game_base::nash::NashCell`: eight child words,
//! three item-list heads), adopted where `new_node` allocates them and read and written through
//! `read_cell`/`with_cell` (the guest words when no cell is typed there: a fixture's node). The
//! cache object, its LRU ring and hash buckets, the items (`next`, `prev`, the items' own words)
//! and the keys (level and cell coordinates) stay in guest RAM where the register-level code still
//! reads them, through the named offsets below. Calls into code that is still register-level
//! (`Touch`, `HashRemove`,
//! `HashInsert`, `BuildEntry`, `ResetEntries`, `SpatialHash_Remove`, `SpatialHash_InsertAtKey`,
//! `SpatialHash_Move` itself, `EA_MemAllocNamed`, `__builtin_delete`, `memset` and the three VU0
//! helpers) are `gcall`s by address, so the call logs match the old bodies'.
//!
//! A node's word at an offset past the cell (an octant other than 0 or 1 per axis, a list past
//! the third: only states a fixture builds) is the guest word there, in a window (`cell_word`).
//! The fresh node's `memset` of its child words runs in a lent window of the cell. The keys are
//! raw guest words read through their pointers by the register entries; the value entries
//! (`spatial_hash_move_key`, `spatial_hash_insert_at_key_key`) take the start key as a [`Key`],
//! which the typed callers (`SpatialHash_Update`, `SpatialHash_Insert`) read from the typed hash.
//! `SpatialHash_Remove` gets its key in a lent copy: its port is in `ssx3-game-object`, which
//! this crate cannot call. `AIFwdDiffCache_BuildEntry` takes the VU0 output by value
//! (`vu0_copy_output_value`) and writes it into the typed entry.
//!
//! The key words the old spatial-hash bodies re-read after calls (`my`, `new` and `target`
//! keys) are read once: nothing a callee does writes them. Keys and cells are plain `u32`
//! locals; the octant arithmetic keeps the old 32-bit wrapping and the `& 31` shift amounts.
//! The child keys a register-level callee reads (`Remove`, `InsertAtKey`, the recursive `Move`)
//! are the only memory below `sp`: one lent key (`scratch::lend`, 0x10 bytes).
//!
//! `Collide_SphereVsBoxEdges` is a leaf over floats: `FpuF32` in the old operation order
//! (compares use the PS2 total order), the normal is the axis quadword times `-1.0` per lane
//! (`VuF32`, the same multiply as the VU0 `mul`), the face copies are quadword copies of the
//! centre. The face tests re-read the best distance from guest RAM as the old body did.
//!
//! Not reproduced on purpose: cycle charges, the stack frames and saved registers, the stray
//! quadword stores `Collide_SphereVsBoxEdges` makes to its own frame, the VU0 register and MAC
//! leftovers of its normal computation, the register garbage (`v0`, `v1`, `a*`, `t*`, `f0`..)
//! after each function, the stale `a2`/`a3` the old `BuildEntry` leaves for the VU0 helpers
//! (they read `a0`/`a1` only).
//!
//! Uncertain: a cache with no buckets (`count == 0`) takes the bucket `key` as the hardware
//! `divu` does (HI = dividend); a spatial-hash start cell below its target level never ends,
//! as in the old body.

/// `AIFwdDiffCache_Touch(this, node)`, `HashRemove(this, node)`, `HashInsert(this, node)`,
/// `BuildEntry(this, src, entry)`, `ResetEntries(this, entry)`.
const FDC_TOUCH: u32 = 0x0032_7ac0;
const FDC_RESET_ENTRIES: u32 = 0x0032_7c68;
use crate::abi::{arg, farg, ret, set_ret};
use crate::aifwddiff::Key;
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashCell, read_cell, with_cell};
use ssx3_game_base::race::{
    FwdInfo, read_fwd_diff, read_fwd_diff_cache, with_fwd_diff, with_fwd_diff_cache,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_util::vu_cache::vu0_copy_output_value;

type R<T> = Result<T, Unwound>;

// --- Layouts (named offsets). ------------------------------------------------------------------

/// `AIFwdDiffCache`: the LRU victim cursor, the bucket array and the bucket count.
#[cfg(test)]
pub const FDC_LRU: u32 = 0x4;
#[cfg(test)]
pub const FDC_BUCKETS: u32 = 0x8;
#[cfg(test)]
pub const FDC_COUNT: u32 = 0xc;
/// A cache node: key (`-1` = unused), the LRU ring links and the next node of its bucket chain.
#[cfg(test)]
pub const FDN_KEY: u32 = 0x0;
#[cfg(test)]
pub const FDN_LRU_NEXT: u32 = 0x4;
#[cfg(test)]
pub const FDN_LRU_PREV: u32 = 0x8;
#[cfg(test)]
pub const FDN_HASH_NEXT: u32 = 0xc;
/// The source object of `Get`: the matrix coefficients the VU0 program reads and the cache key.
pub const FD_SRC_COEFFS: u32 = 0x40;
pub const FD_SRC_KEY: u32 = 0x150;
/// A cache entry: the VU0 output block, then 0x51 rows and 9 rows of 0x40 bytes whose first
/// three quadwords' x lanes are reset to the fill values `.lit4` holds at `gp - 0x2e04` and
/// `gp - 0x2e00`.
#[cfg(test)]
pub const FD_ROWS_A: u32 = 0x650;
#[cfg(test)]
pub const FD_ROWS_A_COUNT: u32 = 0x51;
#[cfg(test)]
pub const FD_ROW_STRIDE: u32 = 0x40;
pub const FD_FILL_A: u32 = 0x2e04;
pub const FD_FILL_B: u32 = 0x2e00;
/// The VU0 register block `BuildEntry` loads and reads back (`gp + 0x2930`).
pub const FD_VU_REGS: u32 = 0x2930;

/// A spatial-hash node (`NashCell`): eight child pointers (octants, `x * 16 + y * 8 + z * 4`),
/// three item lists (heads from `+0x20`), 0x2c bytes allocated by name.
pub const NODE_CHILDREN_BYTES: u32 = 0x20;
#[cfg(test)]
pub const NODE_LISTS: u32 = 0x20;
pub const NODE_SIZE: u32 = NashCell::SIZE;
pub const NODE_ALLOC_NAME: u32 = 0x004a_3fc0;
pub const NODE_ALLOC_FLAGS: u32 = 0x2000_0000;
/// An item in a node list: the next and previous item.
pub const ITEM_NEXT: u32 = 0x0;
pub const ITEM_PREV: u32 = 0x4;
/// A key: tree level and the cell coordinates at that level.
pub const KEY_LEVEL: u32 = 0x0;
pub const KEY_X: u32 = 0x4;

/// `Collide_SphereVsBoxEdges`: the "no hit yet" distance (`gp - 0x2df0`) and the value it is
/// compared with at the end (`gp - 0x2dec`), both 1e30 in the image; the axis unit vectors.
const COLLIDE_LIMIT: u32 = 0x2df0;
const COLLIDE_EPS: u32 = 0x2dec;
const AXES: [u32; 3] = [0x004f_f140, 0x004f_f150, 0x004f_f160];
/// The two other axes whose box range must contain the centre, per face axis (in the old order).
const GUARD_AXES: [[u32; 2]; 3] = [[1, 2], [0, 2], [1, 0]];
const NEG_ONE: u32 = 0xbf80_0000;

// --- Guest functions still called by address. --------------------------------------------------

/// `SpatialHash_Remove(node, list, item, old; t0 = key)`,
/// `SpatialHash_InsertAtKey(node, list, item, target; t0 = at)`,
/// `SpatialHash_Move(node, list, item, old, new; t0..t1 = new, my)`.
const SHM_REMOVE: u32 = 0x0032_84b8;
#[cfg(test)]
const SHM_INSERT_AT_KEY: u32 = 0x0032_8660;
#[cfg(test)]
const SHM_MOVE: u32 = 0x0032_8808;
/// `EA_MemAllocNamed(size, name, flags, 0)`, `__builtin_delete(ptr)`, `memset(p, 0, n)`.
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `Vu0_LoadRegsAndCall(regs, coeffs)`, `Vu0_ReadVI1(regs)` (`Vu0_CopyOutputMem(regs, out)` is
/// read by value: `vu0_copy_output_value`).
const VU0_LOAD_REGS_AND_CALL: u32 = 0x0039_1418;
const VU0_READ_VI1: u32 = 0x0039_14f8;
#[cfg(test)]
const VU0_COPY_OUTPUT_MEM: u32 = 0x0039_1480;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `lwc1`.
fn ldf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// `swc1`.
fn stf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A word at any byte address (the `ldl`/`ldr` pair the old body copies a key with).
fn rd_unaligned(c: &mut Cpu, a: u32) -> u32 {
    (0..4).fold(0, |v, i| {
        v | ((c.bus.read8(a.wrapping_add(i)) as u32) << (8 * i))
    })
}

/// `lq` then `sq`: copy a quadword.
fn copy_q(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
}

/// The axis quadword times `-1.0` on every lane (the VU0 `mul` by `vf3.x`).
fn negated(q: u128) -> u128 {
    let lane = |i: u32| (VuF32((q >> (32 * i)) as u32) * VuF32(NEG_ONE)).0 as u128;
    lane(0) | (lane(1) << 32) | (lane(2) << 64) | (lane(3) << 96)
}

/// Finish a function that made calls and has no result: put the caller's return address back
/// (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// A call with the registers `t0..t3` (the fifth to eighth argument) set too.
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 4]) -> R<u32> {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
    gcall(c, f, a)
}

/// The cell word at byte `off` (a child slot below 0x20, a list head from 0x20), when `off` is
/// a word of the cell.
fn word_index(off: u32) -> Option<usize> {
    (off < NashCell::SIZE && off.is_multiple_of(4)).then_some((off / 4) as usize)
}

/// Word `i` of a cell: the children, then the list heads.
fn word_mut(n: &mut NashCell, i: usize) -> &mut u32 {
    match i {
        0..8 => &mut n.children[i],
        _ => &mut n.lists[i - 8],
    }
}

/// The word at byte `off` of the node `node`: the typed cell's child slot or list head, or (an
/// offset past the cell, which only a fixture's octant or list reaches) the guest word there, in a
/// window in case another typed object holds it.
fn cell_word(c: &mut Cpu, node: u32, off: u32) -> u32 {
    match word_index(off) {
        Some(i) if i < 8 => read_cell(c, node, |n| n.children[i]),
        Some(i) => read_cell(c, node, |n| n.lists[i - 8]),
        None => {
            let at = node.wrapping_add(off);
            c.peek_span(at, 4, |c| rd32(c, at))
        }
    }
}

/// Store `v` in the word at byte `off` of the node `node` (see [`cell_word`]).
fn set_cell_word(c: &mut Cpu, node: u32, off: u32, v: u32) {
    match word_index(off) {
        Some(i) => with_cell(c, node, |n| *word_mut(n, i) = v),
        None => {
            let at = node.wrapping_add(off);
            c.lend_span(at, 4, |c| wr32(c, at, v));
        }
    }
}

/// The offset of the head of list `list` in a node.
fn list_offset(list: u32) -> u32 {
    NashCell::list_offset(0).wrapping_add(list << 2)
}

/// Put `item` at the head of list `list` of `node`. The old body reads the head word again after
/// the store into the old head, so a head that points at the head word itself (or an item) sees
/// that store: the order is kept (a typed cell's head is never an item's word).
pub(crate) fn push_item(c: &mut Cpu, node: u32, list: u32, item: u32) {
    let off = list_offset(list);
    let head = cell_word(c, node, off);
    if head != 0 {
        wr32(c, head.wrapping_add(ITEM_PREV), item);
    }
    let head = cell_word(c, node, off);
    wr32(c, item.wrapping_add(ITEM_PREV), 0);
    wr32(c, item.wrapping_add(ITEM_NEXT), head);
    set_cell_word(c, node, off, item);
}

/// Take `item` out of list `list` of `node`. The old body reads the item's links again after the
/// store into the next item (which may be the item's own link word).
fn unlink_item(c: &mut Cpu, node: u32, list: u32, item: u32) {
    let next = rd32(c, item.wrapping_add(ITEM_NEXT));
    if next != 0 {
        let prev = rd32(c, item.wrapping_add(ITEM_PREV));
        wr32(c, next.wrapping_add(ITEM_PREV), prev);
    }
    let prev = rd32(c, item.wrapping_add(ITEM_PREV));
    let next = rd32(c, item.wrapping_add(ITEM_NEXT));
    if prev != 0 {
        wr32(c, prev.wrapping_add(ITEM_NEXT), next);
    } else {
        set_cell_word(c, node, list_offset(list), next);
    }
}

/// A fresh spatial-hash node: allocated by name and adopted as a typed cell, the list heads and
/// the child words cleared (the child words by `memset`, in a lent window of the cell).
fn new_node(c: &mut Cpu) -> R<u32> {
    let n = gcall(
        c,
        EA_MEM_ALLOC_NAMED,
        [NODE_SIZE, NODE_ALLOC_NAME, NODE_ALLOC_FLAGS, 0],
    )?;
    c.object::<NashCell>(n);
    with_cell(c, n, |cell| cell.lists = [0; 3]);
    c.lend_span(n, NODE_CHILDREN_BYTES, |c| {
        ssx3_game_libc::mem::call_ea_mem_set(c, n, 0, NODE_CHILDREN_BYTES)
    })?;
    Ok(n)
}

/// Whether a node holds nothing: no child and no item in any list.
fn node_is_empty(c: &mut Cpu, node: u32) -> bool {
    read_cell(c, node, NashCell::is_empty)
}

/// The offset of the child slot of the octant `o` (`x * 16 + y * 8 + z * 4`) in a node.
fn child_offset(o: [u32; 3]) -> u32 {
    (o[0] << 4).wrapping_add(o[1] << 3).wrapping_add(o[2] << 2)
}

/// The cell of `key` seen `sh` levels up (the arithmetic shift of each coordinate), relative to
/// twice the parent cell `m2`: the octant, 0 or 1 per axis for a key under that parent.
fn octant(c: &mut Cpu, key: u32, sh: u32, m2: [u32; 3]) -> [u32; 3] {
    std::array::from_fn(|a| {
        let v = rd32(c, key.wrapping_add(KEY_X + 4 * a as u32));
        ((v as i32) >> sh).wrapping_sub(m2[a] as i32) as u32
    })
}

/// The key of the child cell `o` of the parent whose twice-cell is `m2`, one level down.
fn child_key(level: u32, m2: [u32; 3], o: [u32; 3]) -> [u32; 4] {
    [
        level.wrapping_sub(1),
        m2[0].wrapping_add(o[0]),
        m2[1].wrapping_add(o[1]),
        m2[2].wrapping_add(o[2]),
    ]
}

fn put_key(c: &mut Cpu, at: u32, key: [u32; 4]) {
    for (i, v) in key.iter().enumerate() {
        wr32(c, at.wrapping_add(4 * i as u32), *v);
    }
}

// --- AIFwdDiffCache_Get. -----------------------------------------------------------------------

/// `void AIFwdDiffCache_Get(AIFwdDiffCache *this, Source *src, Node **out)` (0x3279d0): look
/// the source's key up in the sorted bucket chain; a hit is touched (LRU), a miss recycles the
/// LRU victim (out of its old chain, rekeyed, into the new chain, the cursor advanced) and
/// rebuilds its entry. `*out` is the node.
pub fn ai_fwd_diff_cache_get(c: &mut Cpu, this: u32, src: u32, out: u32) -> R<()> {
    let (count, buckets) = read_fwd_diff_cache(c, this, |x| (x.hash_size, x.patch_hash));
    let key = rd32(c, src.wrapping_add(FD_SRC_KEY));
    let bucket = if count == 0 { key } else { key % count };
    let mut node = rd32(c, buckets.wrapping_add(bucket << 2));
    while node != 0 {
        let (node_key, link) = read_fwd_diff(c, node, |x| (x.key, x.hash_link));
        if key < node_key {
            break;
        }
        if node_key == key {
            gcall(c, FDC_TOUCH, [this, node])?;
            wr32(c, out, node);
            return Ok(());
        }
        node = link;
    }
    let victim = read_fwd_diff_cache(c, this, |x| x.age_queue);
    crate::aifwddiff::call_ai_fwd_diff_cache_hash_remove(c, this, victim)?;
    with_fwd_diff(c, victim, |x| x.key = key);
    crate::aifwddiff::call_ai_fwd_diff_cache_hash_insert(c, this, victim)?;
    let next = read_fwd_diff(c, victim, |x| x.next);
    with_fwd_diff_cache(c, this, |x| x.age_queue = next);
    call_ai_fwd_diff_cache_build_entry(c, this, src, victim)?;
    wr32(c, out, victim);
    Ok(())
}

// --- Collide_SphereVsBoxEdges. -----------------------------------------------------------------

/// `bool Collide_SphereVsBoxEdges(min, max, centre, hit, normal, dist, margin)` (0x329590;
/// `f12` = the sphere radius): for each axis whose two other coordinates lie inside the box
/// range, the sphere's reach `margin` past the face on this axis (`c - min + margin`,
/// `max - c + margin`, both non-negative) and the nearest such face so far win: the hit point
/// (the centre with this axis put on the face), `*dist` and the face normal (the axis vector,
/// negated for the minimum face). `true` when some face was hit.
#[allow(clippy::too_many_arguments)]
pub fn collide_sphere_vs_box_edges(
    c: &mut Cpu,
    min: u32,
    max: u32,
    centre: u32,
    hit: u32,
    normal: u32,
    dist: u32,
    margin: FpuF32,
) -> bool {
    let gp = gp(c);
    // The centre is read through a pointer the caller gave (a `RiderSphereTree`'s `bound_cen`
    // when `CollideBox` asks): peeked, never written.
    let cen = |c: &mut Cpu, off: u32| c.peek_at(&[centre], |c| ldf(c, centre.wrapping_add(off)));
    let copy_centre = |c: &mut Cpu| {
        let q = c.peek_at(&[centre], |c| c.bus.read128(centre));
        c.bus.write128(hit, q);
    };
    let limit = ldf(c, gp.wrapping_sub(COLLIDE_LIMIT));
    stf(c, dist, limit);
    for (k, (guard, axis)) in GUARD_AXES.iter().zip(AXES).enumerate() {
        let at = 4 * k as u32;
        let guarded = guard.iter().all(|&a| {
            let v = cen(c, 4 * a);
            ldf(c, min.wrapping_add(4 * a)).le(v) && v.le(ldf(c, max.wrapping_add(4 * a)))
        });
        if !guarded {
            continue;
        }
        let v = cen(c, at);
        let d_min = (v - ldf(c, min.wrapping_add(at))) + margin;
        let d_max = (ldf(c, max.wrapping_add(at)) - v) + margin;
        if !FpuF32(0).le(d_min) || !FpuF32(0).le(d_max) {
            continue;
        }
        let bound = if k == 0 { limit } else { ldf(c, dist) };
        if d_min.lt(bound) {
            copy_centre(c);
            let face = ldf(c, min.wrapping_add(at));
            stf(c, hit.wrapping_add(at), face);
            stf(c, dist, d_min);
            let q = c.bus.read128(axis);
            c.bus.write128(normal, negated(q));
        }
        let best = ldf(c, dist);
        if d_max.lt(best) {
            copy_centre(c);
            let face = ldf(c, max.wrapping_add(at));
            stf(c, hit.wrapping_add(at), face);
            stf(c, dist, d_max);
            copy_q(c, axis, normal);
        }
    }
    let best = ldf(c, dist);
    let eps = ldf(c, gp.wrapping_sub(COLLIDE_EPS));
    !best.eq_s(eps)
}

// --- SpatialHash_Move. -------------------------------------------------------------------------

/// `void SpatialHash_Move(node, list, item, old, new, my)` (0x328808; `old`, `new` and `my` are
/// keys, `my` the key of `node`'s cell): the register entry. It reads `my` through the pointer
/// (a root of the typed hash is peeked by a register-level caller) and runs
/// [`spatial_hash_move_key`].
pub fn spatial_hash_move(
    c: &mut Cpu,
    node: u32,
    list: u32,
    item: u32,
    old: u32,
    new: u32,
    my: u32,
) -> R<()> {
    let my = std::array::from_fn(|i| rd32(c, my.wrapping_add(4 * i as u32)));
    spatial_hash_move_key(c, node, list, item, old, new, Key::from_words(my))
}

/// [`spatial_hash_move`] with the key of `node`'s cell by value (the typed hash's root key is
/// passed straight from the hash): move `item` from the cell `old` to the cell
/// `new` below `node`. A new cell at this node's level only changes lists here; an old cell at
/// this node's level is unlinked and re-inserted; otherwise the item leaves the old child (freed
/// when it ends up empty) and enters the new one (allocated when absent), or, when both lie in
/// the same child, the move continues in it (a loop here: the old body recursed by address).
///
/// `my` is read once: the old body read its words again after the removal and the delete of the
/// old child, which only differs when `my` lives inside that freed child (no caller's key does:
/// the root keys sit in the hash and the child keys in the caller's frame). `Remove` reads its
/// key by address (its port is in `ssx3-game-object`, out of this crate's reach): it gets a lent
/// copy.
pub(crate) fn spatial_hash_move_key(
    c: &mut Cpu,
    mut node: u32,
    list: u32,
    item: u32,
    old: u32,
    new: u32,
    my: Key,
) -> R<()> {
    let mut my = my.words();
    loop {
        let my_level = my[0];
        let new_level = rd32(c, new.wrapping_add(KEY_LEVEL));
        if new_level == my_level {
            lend(c, 0x10, |c, buf| {
                put_key(c, buf, my);
                gcall_t(c, SHM_REMOVE, [node, list, item, old], [buf, 0, 0, 0])
            })?;
            push_item(c, node, list, item);
            return Ok(());
        }
        let old_level = rd32(c, old.wrapping_add(KEY_LEVEL));
        if old_level == my_level {
            unlink_item(c, node, list, item);
            return spatial_hash_insert_at_key_key(c, node, list, item, new, Key::from_words(my));
        }
        let old_sh = my_level.wrapping_sub(old_level).wrapping_sub(1) & 31;
        let new_sh = my_level.wrapping_sub(new_level).wrapping_sub(1) & 31;
        let m2: [u32; 3] = [my[1] << 1, my[2] << 1, my[3] << 1];
        let old_o = octant(c, old, old_sh, m2);
        let new_o = octant(c, new, new_sh, m2);
        if old_o == new_o {
            node = cell_word(c, node, child_offset(new_o));
            my = child_key(my_level, m2, new_o);
            continue;
        }
        let old_slot = child_offset(old_o);
        let child = cell_word(c, node, old_slot);
        lend(c, 0x10, |c, buf| {
            put_key(c, buf, child_key(my_level, m2, old_o));
            gcall_t(c, SHM_REMOVE, [child, list, item, old], [buf, 0, 0, 0])
        })?;
        let child = cell_word(c, node, old_slot);
        if node_is_empty(c, child) {
            ssx3_game_mem::delete::call_builtin_delete_a(c, child)?;
            set_cell_word(c, node, old_slot, 0);
        }
        let new_slot = child_offset(new_o);
        if cell_word(c, node, new_slot) == 0 {
            let fresh = new_node(c)?;
            set_cell_word(c, node, new_slot, fresh);
        }
        let target = cell_word(c, node, new_slot);
        return spatial_hash_insert_at_key_key(
            c,
            target,
            list,
            item,
            new,
            Key::from_words(child_key(my_level, m2, new_o)),
        );
    }
}

// --- SpatialHash_InsertAtKey. ------------------------------------------------------------------

/// `void SpatialHash_InsertAtKey(node, list, item, target, at)` (0x328660): the register entry.
/// The key at `at` (any byte alignment) is read through the pointer and handed to
/// [`spatial_hash_insert_at_key_key`].
pub fn spatial_hash_insert_at_key(
    c: &mut Cpu,
    node: u32,
    list: u32,
    item: u32,
    target: u32,
    at: u32,
) -> R<()> {
    let k: [u32; 4] = std::array::from_fn(|i| rd_unaligned(c, at.wrapping_add(4 * i as u32)));
    spatial_hash_insert_at_key_key(c, node, list, item, target, Key::from_words(k))
}

/// `SpatialHash_InsertAtKey` with the start key by value (the typed hash's root key goes in
/// straight from the hash): walk from the cell `at` down to the cell `target` (a pointer to its
/// key), allocating the nodes on the way that are absent, and put `item` on list `list` of the
/// node reached.
pub(crate) fn spatial_hash_insert_at_key_key(
    c: &mut Cpu,
    node: u32,
    list: u32,
    item: u32,
    target: u32,
    at: Key,
) -> R<()> {
    let mut cell = at.words();
    let mut node = node;
    // The target key is read again on every pass (and for the test): a fresh node the pool
    // hands out over the target's own words clears them, and the old body sees that.
    while cell[0] != rd32(c, target) {
        let goal: [u32; 4] = std::array::from_fn(|i| rd32(c, target.wrapping_add(4 * i as u32)));
        let sh = cell[0].wrapping_sub(goal[0]).wrapping_sub(1) & 31;
        let o: [u32; 3] = std::array::from_fn(|a| {
            ((goal[1 + a] as i32) >> sh).wrapping_sub((cell[1 + a] << 1) as i32) as u32
        });
        for (v, d) in cell[1..].iter_mut().zip(o) {
            *v = (*v << 1).wrapping_add(d);
        }
        cell[0] = cell[0].wrapping_sub(1);
        let slot = child_offset(o);
        if cell_word(c, node, slot) == 0 {
            let fresh = new_node(c)?;
            set_cell_word(c, node, slot, fresh);
        }
        node = cell_word(c, node, slot);
    }
    push_item(c, node, list, item);
    Ok(())
}

// --- AIFwdDiffCache_BuildEntry, ResetEntries. --------------------------------------------------

/// `void AIFwdDiffCache_BuildEntry(this, src, entry)` (0x327c00): load the source's matrix
/// coefficients into the VU0 register block, reset the entry's rows, run the microprogram and
/// copy its output into the entry.
pub fn ai_fwd_diff_cache_build_entry(c: &mut Cpu, this: u32, src: u32, entry: u32) -> R<()> {
    let regs = gp(c).wrapping_add(FD_VU_REGS);
    gcall(
        c,
        VU0_LOAD_REGS_AND_CALL,
        [regs, src.wrapping_add(FD_SRC_COEFFS)],
    )?;
    gcall(c, FDC_RESET_ENTRIES, [this, entry])?;
    gcall(c, VU0_READ_VI1, [regs])?;
    // The microprogram's output (`Vu0_CopyOutputMem`) goes into the entry's vertex grid by value.
    let grid = vu0_copy_output_value(c);
    with_fwd_diff(c, entry, |e| {
        for (v, q) in e.vertex.iter_mut().zip(grid) {
            *v = [q.x.0, q.y.0, q.z.0, q.w.0].map(f32::from_bits);
        }
    });
    Ok(())
}

/// `void AIFwdDiffCache_ResetEntries(this, entry)` (0x327c68; `this` unused): store the first
/// fill value in the x lane of the first three quadwords of each of the 0x51 rows at
/// `entry + 0x650`, then the second (loaded after the first loop) in the 9 rows at
/// `entry + 0x1a90`.
pub fn ai_fwd_diff_cache_reset_entries(c: &mut Cpu, entry: u32) {
    let gp = gp(c);
    let a = ldf(c, gp.wrapping_sub(FD_FILL_A)).to_f32();
    with_fwd_diff(c, entry, |e| fill_rows(&mut e.info, a));
    let b = ldf(c, gp.wrapping_sub(FD_FILL_B)).to_f32();
    with_fwd_diff(c, entry, |e| fill_rows(&mut e.low_info, b));
}

/// The x lane of each cell's first normal, second normal and minimum.
fn fill_rows(rows: &mut [FwdInfo], v: f32) {
    for row in rows {
        row.norm0[0] = v;
        row.norm1[0] = v;
        row.min[0] = v;
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ai_fwd_diff_cache_get(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ai_fwd_diff_cache_get(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_collide_sphere_vs_box_edges(c: &mut Cpu) {
    let hit = collide_sphere_vs_box_edges(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        farg(c, 0),
    );
    set_ret(c, hit as u32);
    ret(c);
}

fn a_spatial_hash_move(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spatial_hash_move(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_void(c, ra, r);
}

fn a_spatial_hash_insert_at_key(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spatial_hash_insert_at_key(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_void(c, ra, r);
}

fn a_ai_fwd_diff_cache_build_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ai_fwd_diff_cache_build_entry(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_ai_fwd_diff_cache_reset_entries(c: &mut Cpu) {
    ai_fwd_diff_cache_reset_entries(c, arg(c, 1));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// AIFwdDiffCache_BuildEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_fwd_diff_cache_build_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00327c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_fwd_diff_cache_build_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ai_fwd_diff_cache_build_entry(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AIFwdDiffCache_ResetEntries called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_fwd_diff_cache_reset_entries(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00327c68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_fwd_diff_cache_reset_entries)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        ai_fwd_diff_cache_reset_entries(c, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0032_79d0, a_ai_fwd_diff_cache_get, "AIFwdDiffCache_Get"),
    (
        0x0032_9590,
        a_collide_sphere_vs_box_edges,
        "Collide_SphereVsBoxEdges",
    ),
    (0x0032_8808, a_spatial_hash_move, "SpatialHash_Move"),
    (
        0x0032_8660,
        a_spatial_hash_insert_at_key,
        "SpatialHash_InsertAtKey",
    ),
    (
        0x0032_7c00,
        a_ai_fwd_diff_cache_build_entry,
        "AIFwdDiffCache_BuildEntry",
    ),
    (
        0x0032_7c68,
        a_ai_fwd_diff_cache_reset_entries,
        "AIFwdDiffCache_ResetEntries",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec, put_words};

    const SEEDS: u32 = 300;
    /// This list's magic (the machine salt) and the gate word of the fakes (the real bodies run
    /// when it is off).
    const MAGIC: u32 = 0x5e0a_0002;
    const GATE: u32 = DATA + 0x8020;
    /// The fixtures' scratch lives in `DATA + 0x10000..0x40000`: the control words of the
    /// fakes, one area per function and the node pool.
    const POOL_NEXT: u32 = DATA + 0x10000;
    const VU_PATTERN: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10008;
    const POOL: u32 = DATA + 0x30000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- Fake callees (all armed in every fixture, gated by `GATE`). ------------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `EA_MemAllocNamed`: the next 0x40-byte block of the pool.
    fn alloc_body(c: &mut Cpu) -> u32 {
        let p = c.bus.read32(POOL_NEXT);
        c.bus.write32(POOL_NEXT, p + 0x40);
        p
    }

    /// `__builtin_delete` and the VU0 calls that only have effects inside the VU.
    fn nothing(_: &mut Cpu) -> u32 {
        0
    }

    /// `AIFwdDiffCache_BuildEntry(this, src, entry)`: record the victim cursor and the node's
    /// key as `Get` left them, so the order of its stores shows in the RAM diff.
    fn build_body(c: &mut Cpu) -> u32 {
        let (this, entry) = (c.g[A0][0] as u32, c.g[A2][0] as u32);
        let cursor = c.bus.read32(this + FDC_LRU);
        let key = c.bus.read32(entry + FDN_KEY);
        c.bus.write32(entry + 0x10, cursor);
        c.bus.write32(entry + 0x14, key);
        0
    }

    /// `Vu0_CopyOutputMem(regs, out)`: a pattern over the 0x640 output bytes.
    fn vu_copy_body(c: &mut Cpu) -> u32 {
        let out = c.g[A1][0] as u32;
        let pattern = c.bus.read32(VU_PATTERN);
        for i in 0..0x190 {
            c.bus.write32(out + 4 * i, pattern ^ i);
        }
        0
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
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
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated alloc_body;
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated nothing;
        fake_build s10 OVERRIDE_00327C00 f_00327c00__generated build_body;
        fake_vu_load s12 OVERRIDE_00391418 f_00391418__generated nothing;
        fake_vu_read s12 OVERRIDE_003914F8 f_003914f8__generated nothing;
        fake_vu_copy s12 OVERRIDE_00391480 f_00391480__generated vu_copy_body;
    }

    /// A machine at `entry` with the fakes armed, the node pool full of garbage (a missing
    /// clear of a fresh node shows in the diff) and a pattern for the VU0 output.
    fn boot(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        put32(c, POOL_NEXT, POOL);
        let pattern = r.next_u32();
        put32(c, VU_PATTERN, pattern);
        // The VU0 output the typed side reads by value is what the old side's fake copy writes.
        for i in 0..0x190u32 {
            put32(
                c,
                ssx3_game_util::vu_cache::VU0_OUTPUT_MEM + 4 * i,
                pattern ^ i,
            );
        }
        fill(c, &mut r, POOL, 0x400);
        r
    }

    // --- AIFwdDiffCache_Get. ----------------------------------------------------------------

    const GET_ENTRY: u32 = 0x0032_79d0;
    const GET_THIS: u32 = DATA + 0x10200;
    const GET_SRC: u32 = DATA + 0x10400;
    const GET_OUT: u32 = DATA + 0x10700;
    const GET_BUCKETS: u32 = DATA + 0x10800;
    const GET_NODES: u32 = DATA + 0x10900;

    /// A cache of 3 to 5 nodes on an LRU ring, hashed into 1 to 4 sorted bucket chains (some
    /// nodes unused, key -1: off every chain), the victim cursor on a different node per
    /// seed. Even seeds look up a cached key (a hit: `Touch`, the chain walked past smaller
    /// keys), odd seeds a random key (a miss: before the first node, between nodes, past the
    /// end, in an empty bucket; the victim used or unused; the stores before `BuildEntry`
    /// checked through the fake that records them). Seeds `% 16 == 7` have a bucket count of
    /// zero: the unsigned division by zero leaves the key itself as the remainder, so the key is
    /// the bucket index (all 24 words empty here, so every key misses).
    fn get_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, GET_ENTRY);
        let n = 3 + (r.next_u32() % 3) as usize;
        let count = if seed % 16 == 7 {
            0
        } else {
            1 + r.next_u32() % 4
        };
        fill(c, &mut r, GET_THIS, 0x10);
        fill(c, &mut r, GET_SRC, 0x60);
        fill(c, &mut r, GET_OUT, 4);
        fill(c, &mut r, GET_BUCKETS, 8);
        if count == 0 {
            for i in 0..24 {
                put32(c, GET_BUCKETS + 4 * i, 0);
            }
        }
        let nodes: Vec<u32> = (0..n as u32).map(|i| GET_NODES + 0x40 * i).collect();
        for &a in &nodes {
            fill(c, &mut r, a, 0x10);
        }
        put32(c, GET_THIS + FDC_LRU, nodes[seed as usize % n]);
        put32(c, GET_THIS + FDC_BUCKETS, GET_BUCKETS);
        put32(c, GET_THIS + FDC_COUNT, count);
        let mut keys: Vec<u32> = Vec::new();
        for i in 0..n {
            let key = loop {
                let k = if r.next_u32() % 4 == 0 {
                    u32::MAX
                } else {
                    r.next_u32() % 24
                };
                if k == u32::MAX || !keys.contains(&k) {
                    break k;
                }
            };
            keys.push(key);
            put32(c, nodes[i] + FDN_KEY, key);
            put32(c, nodes[i] + FDN_LRU_NEXT, nodes[(i + 1) % n]);
            put32(c, nodes[i] + FDN_LRU_PREV, nodes[(i + n - 1) % n]);
        }
        for b in 0..count {
            let mut chain: Vec<usize> = (0..n)
                .filter(|&i| keys[i] != u32::MAX && keys[i] % count == b)
                .collect();
            chain.sort_by_key(|&i| keys[i]);
            let mut link = GET_BUCKETS + 4 * b;
            for &i in &chain {
                put32(c, link, nodes[i]);
                link = nodes[i] + FDN_HASH_NEXT;
            }
            put32(c, link, 0);
        }
        let used: Vec<u32> = keys.iter().copied().filter(|&k| k != u32::MAX).collect();
        let key = if seed % 2 == 0 && !used.is_empty() {
            used[r.next_u32() as usize % used.len()]
        } else {
            r.next_u32() % 24
        };
        put32(c, GET_SRC + FD_SRC_KEY, key);
        c.g[A0][0] = sx(GET_THIS);
        c.g[A1][0] = sx(GET_SRC);
        c.g[A2][0] = sx(GET_OUT);
    }

    #[test]
    fn ai_fwd_diff_cache_get_boundary() {
        fakes::boundary_mapped(
            a_ai_fwd_diff_cache_get,
            SEEDS,
            &get_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- Collide_SphereVsBoxEdges. ----------------------------------------------------------

    const COLLIDE_ENTRY: u32 = 0x0032_9590;
    const BOX: u32 = DATA + 0x11000;
    const BOX_MIN: u32 = BOX;
    const BOX_MAX: u32 = BOX + 0x10;
    const BOX_CENTRE: u32 = BOX + 0x20;
    const BOX_HIT: u32 = BOX + 0x30;
    const BOX_NORMAL: u32 = BOX + 0x40;
    const BOX_DIST: u32 = BOX + 0x50;

    /// A multiple of one half in `lo..=hi`.
    fn half(r: &mut Rng, lo: i32, hi: i32) -> f32 {
        lo as f32 + (r.next_u32() % (2 * (hi - lo) as u32 + 1)) as f32 * 0.5
    }

    /// Boxes around the origin, centres mostly inside (sometimes anywhere in -15..15) so the
    /// guards pass on some axes and fail on others, radii 0..5 in halves (seed % 10 == 0: zero,
    /// seed % 10 == 3: an edge float), the centre sometimes exactly on the reach of a face
    /// (`c = min - margin`: `d_min == 0`; `c = max + margin`: `d_max == 0`), ties between the
    /// faces and the best distance from the halves, an edge float (zero, denormal, huge) in a
    /// coordinate every 29th seed; the hit, normal and distance words are garbage first, the
    /// fourth lane of the centre too (it travels with the quadword copy). Seeds with
    /// `seed % 8 != 0` alias an output with an input (below).
    fn collide_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, COLLIDE_ENTRY);
        put_words(c, GAME_GP - COLLIDE_LIMIT, &[0x7149_f2ca, 0x7149_f2ca]);
        let one = 1.0f32.to_bits();
        put_vec(c, AXES[0], [one, 0, 0, 0]);
        put_vec(c, AXES[1], [0, one, 0, 0]);
        put_vec(c, AXES[2], [0, 0, one, 0]);
        fill(c, &mut r, BOX, 0x40);
        let margin = match seed % 10 {
            0 => 0.0f32.to_bits(),
            3 => r.edge_f32(),
            _ => half(&mut r, 0, 5).to_bits(),
        };
        let m = f32::from_bits(margin);
        for a in 0..3u32 {
            let min = half(&mut r, -10, -1);
            let max = half(&mut r, 1, 10);
            let mut centre = if r.next_u32() % 4 == 0 {
                half(&mut r, -15, 15)
            } else {
                half(&mut r, -9, 9)
            };
            match r.next_u32() % 8 {
                0 => centre = min - m,
                1 => centre = max + m,
                _ => {}
            }
            put32(c, BOX_MIN + 4 * a, min.to_bits());
            put32(c, BOX_MAX + 4 * a, max.to_bits());
            put32(c, BOX_CENTRE + 4 * a, centre.to_bits());
        }
        if seed % 29 == 0 {
            let at =
                [BOX_MIN, BOX_MAX, BOX_CENTRE][r.next_u32() as usize % 3] + 4 * (r.next_u32() % 3);
            let e = r.edge_f32();
            put32(c, at, e);
        }
        // Outputs that alias inputs (seed % 8): the hit on the centre or the minimum, the
        // distance on a float of the minimum, centre or maximum, the normal on the distance or
        // the centre: every later read of the old body sees the earlier stores.
        let lane = 4 * (r.next_u32() % 3);
        let (mut hit, mut normal, mut dist) = (BOX_HIT, BOX_NORMAL, BOX_DIST);
        match seed % 8 {
            1 => hit = BOX_CENTRE,
            2 => hit = BOX_MIN,
            3 => dist = BOX_MIN + lane,
            4 => dist = BOX_CENTRE + lane,
            5 => dist = BOX_MAX + lane,
            6 => normal = BOX_DIST,
            7 => normal = BOX_CENTRE,
            _ => {}
        }
        c.g[A0][0] = sx(BOX_MIN);
        c.g[A1][0] = sx(BOX_MAX);
        c.g[A2][0] = sx(BOX_CENTRE);
        c.g[A3][0] = sx(hit);
        c.g[T0][0] = sx(normal);
        c.g[T1][0] = sx(dist);
        c.f[12] = margin;
    }

    fn typed_collide(c: &mut Cpu) {
        a_collide_sphere_vs_box_edges(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    #[test]
    fn collide_sphere_vs_box_edges_boundary() {
        fakes::boundary_mapped(
            typed_collide,
            SEEDS,
            &collide_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SpatialHash_InsertAtKey. -----------------------------------------------------------

    const INSERT_ENTRY: u32 = 0x0032_8660;
    const IK_TARGET: u32 = DATA + 0x12000;
    const IK_ROOT: u32 = DATA + 0x12100;
    const IK_PRE: u32 = DATA + 0x12200;
    const IK_OLD: u32 = DATA + 0x12800;
    const IK_ITEM: u32 = DATA + 0x13000;

    /// The target cell 0 to 3 levels below the start cell (no descent at depth 0), the start
    /// cell's 16 bytes aligned or at an odd address, the root with some children present (the
    /// rest allocated from the pool and cleared, the pool full of garbage first), pre-made
    /// nodes with empty and non-empty lists (`head + 4` is written for a non-empty one), lists
    /// 0..2. Every sixth seed (`seed % 6 == 5`) puts the target key in the first block the
    /// allocator hands out, at the origin with an empty root: the first fresh node clears the
    /// target's own words, so the old body, which reads the target again for every step and
    /// for the loop test, then descends to level 0 (the levels `level + depth` down). The key
    /// sits at block + 0x10, the child slots (1, _, _) the origin descent never uses: at block
    /// + 0 it is the slot (0, 0, 0), the next fresh node's pointer lands on the target's level
    /// word and the old loop counts down through 2^32 levels.
    fn insert_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, INSERT_ENTRY);
        let alias = seed % 6 == 5;
        let target = if alias { POOL + 0x10 } else { IK_TARGET };
        fill(c, &mut r, target, 0x10);
        fill(c, &mut r, IK_ITEM, 4);
        let level = if alias {
            1 + r.next_u32() % 2
        } else {
            r.next_u32() % 3
        };
        let depth = if alias {
            1 + r.next_u32() % 3
        } else {
            r.next_u32() % 4
        };
        let at = IK_TARGET + if r.next_u32() % 2 == 0 { 0x10 } else { 0x13 };
        put32(c, target, level);
        for k in 0..3u32 {
            let v = if alias { 0 } else { r.next_u32() % 64 };
            put32(c, target + 4 + 4 * k, v);
            for (b, byte) in (v >> depth).to_le_bytes().into_iter().enumerate() {
                c.bus.write8(at + 4 + 4 * k + b as u32, byte);
            }
        }
        for (b, byte) in (level + depth).to_le_bytes().into_iter().enumerate() {
            c.bus.write8(at + b as u32, byte);
        }
        for n in 0..9u32 {
            let node = if n == 0 {
                IK_ROOT
            } else {
                IK_PRE + 0x40 * (n - 1)
            };
            for k in 0..8u32 {
                let child = if n == 0 && !alias && r.next_u32() % 2 == 0 {
                    IK_PRE + 0x40 * k
                } else {
                    0
                };
                put32(c, node + 4 * k, child);
            }
            for l in 0..3u32 {
                let head = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    IK_OLD + 0x10 * (n * 3 + l)
                };
                put32(c, node + NODE_LISTS + 4 * l, head);
            }
        }
        c.g[A0][0] = sx(IK_ROOT);
        c.g[A1][0] = (r.next_u32() % 3) as u64;
        c.g[A2][0] = sx(IK_ITEM);
        c.g[A3][0] = sx(target);
        c.g[T0][0] = sx(at);
    }

    #[test]
    fn spatial_hash_insert_at_key_boundary() {
        fakes::boundary_mapped(
            a_spatial_hash_insert_at_key,
            SEEDS,
            &insert_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- SpatialHash_Move. ------------------------------------------------------------------

    const MOVE_ENTRY: u32 = 0x0032_8808;
    const MV_ROOT: u32 = DATA + 0x14000;
    const MV_CELL: u32 = DATA + 0x14100;
    const MV_OLD: u32 = DATA + 0x14110;
    const MV_NEW: u32 = DATA + 0x14120;
    const MV_ITEM: u32 = DATA + 0x14200;
    const MV_PREV: u32 = DATA + 0x14210;
    const MV_NEXT: u32 = DATA + 0x14220;
    const MV_OTHER: u32 = DATA + 0x14300;

    /// `SpatialHash_Move` on a small octree (the real `Remove`, `InsertAtKey` and `memset`
    /// run; allocation and delete are the fakes): a cell at level 2 or 3, the item linked
    /// under the old key with or without neighbours (the head, a middle and a last item), the
    /// keys by seed % 4: 0 = new at this level (old here or below: the list push), 1 = old at
    /// this level (the unlink and re-insert), 2 = both below in the same child (the recursion,
    /// forced by giving the new key the old key's top octant), 3 = both below, usually in
    /// different children (old child freed when it ends up empty or kept when other live words
    /// sit in it, new child present or allocated, its chain pre-built half of the time), the
    /// octant differing on any of the three axes; the list 0..2. Of the seeds with `seed % 4`
    /// 0 or 1, every third (`seed / 4 % 3 == 0`) aliases the list's own words: the push (0) finds
    /// the root's list head pointing four bytes before the head word, the unlink (1) an item
    /// whose next item sits four bytes before it; the old body reads the words again after the
    /// store and sees the aliased value.
    fn move_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, MOVE_ENTRY);
        let alloc = |c: &mut Cpu| -> u32 {
            let p = c.bus.read32(POOL_NEXT);
            c.bus.write32(POOL_NEXT, p + 0x40);
            for i in 0..11 {
                c.bus.write32(p + 4 * i, 0);
            }
            p
        };
        let level = 2 + (seed / 4 % 2) as i32;
        let cell: [i32; 3] = [0, 1, 2].map(|_| (r.next_u32() % 5) as i32 - 2);
        // A key at level `l` under the cell (octant bits random).
        let key_at = |r: &mut Rng, l: i32| -> [i32; 3] {
            let n = level - l;
            cell.map(|v| (v << n) | (r.next_u32() & ((1 << n) - 1)) as i32)
        };
        let chain = |c: &mut Cpu, h: u32, l: i32, k: &[i32; 3]| -> u32 {
            let mut node = h;
            for j in (l..level).rev() {
                let o = k.map(|v| ((v >> (j - l)) & 1) as u32);
                let slot = node + o[0] * 16 + o[1] * 8 + o[2] * 4;
                let mut child = c.bus.read32(slot);
                if child == 0 {
                    child = alloc(c);
                    c.bus.write32(slot, child);
                }
                node = child;
            }
            node
        };
        for i in 0..11 {
            put32(c, MV_ROOT + 4 * i, 0);
        }
        let list = r.next_u32() % 3;
        let deeper = |r: &mut Rng| level - 1 - (r.next_u32() % level as u32) as i32;
        // Every third seed of the list push and of the unlink aliases the list's own words
        // (below).
        let alias = seed % 4 < 2 && seed / 4 % 3 == 0;
        let (old_l, new_l) = match seed % 4 {
            0 => (
                if r.next_u32() % 2 == 0 && !alias {
                    level
                } else {
                    deeper(&mut r)
                },
                level,
            ),
            1 => (level, deeper(&mut r)),
            _ => (deeper(&mut r), deeper(&mut r)),
        };
        let old = key_at(&mut r, old_l);
        let mut new = key_at(&mut r, new_l);
        if seed % 4 == 2 {
            let (no, oo) = (level - 1 - new_l, level - 1 - old_l);
            for (n, o) in new.iter_mut().zip(old) {
                *n = (*n & !(1 << no)) | (((o >> oo) & 1) << no);
            }
        }
        for (at, l, k) in [
            (MV_CELL, level, cell),
            (MV_OLD, old_l, old),
            (MV_NEW, new_l, new),
        ] {
            put32(c, at, l as u32);
            for (a, v) in k.iter().enumerate() {
                put32(c, at + 4 + 4 * a as u32, *v as u32);
            }
        }
        // The item (and maybe neighbours) in the old key's list.
        let bottom = chain(c, MV_ROOT, old_l, &old);
        let bucket = bottom + NODE_LISTS + 4 * list;
        let with_prev = r.next_u32() % 3 == 0;
        let with_next = r.next_u32() % 3 == 0;
        let next = if with_next { MV_NEXT } else { 0 };
        let prev = if with_prev { MV_PREV } else { 0 };
        put32(c, MV_ITEM + ITEM_NEXT, next);
        put32(c, MV_ITEM + ITEM_PREV, prev);
        put32(c, MV_PREV + ITEM_NEXT, MV_ITEM);
        put32(c, MV_PREV + ITEM_PREV, 0);
        put32(c, MV_NEXT + ITEM_NEXT, 0);
        put32(c, MV_NEXT + ITEM_PREV, MV_ITEM);
        put32(c, bucket, if with_prev { MV_PREV } else { MV_ITEM });
        // Other live words in the old bottom node, sometimes (it is not freed then).
        if r.next_u32() % 3 == 0 {
            let w = r.next_u32() % 11;
            if bottom + 4 * w != bucket && c.bus.read32(bottom + 4 * w) == 0 {
                put32(c, bottom + 4 * w, MV_OTHER);
            }
        }
        // The new key's chain already there, sometimes.
        if r.next_u32() % 2 == 0 && new_l < level {
            chain(c, MV_ROOT, new_l, &new);
        }
        if alias && seed % 4 == 0 {
            // The root's list head points four bytes before its own word: the push stores the
            // item through `head + 4`, which is the head word, and reads the head again.
            let head_at = MV_ROOT + NODE_LISTS + 4 * list;
            put32(c, head_at, head_at - 4);
        } else if alias {
            // The next item sits four bytes before the item: its `prev` word is the item's
            // `next` word, which the unlink overwrites and reads again.
            put32(c, MV_ITEM + ITEM_NEXT, MV_ITEM - 4);
        }
        c.g[A0][0] = sx(MV_ROOT);
        c.g[A1][0] = list as u64;
        c.g[A2][0] = sx(MV_ITEM);
        c.g[A3][0] = sx(MV_OLD);
        c.g[T0][0] = sx(MV_NEW);
        c.g[T1][0] = sx(MV_CELL);
    }

    /// The old body's recursion and its `InsertAtKey` calls are internal to the typed one (a loop
    /// and a direct call): not compared. Their callees' calls are.
    fn move_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            SHM_MOVE | SHM_INSERT_AT_KEY => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn spatial_hash_move_boundary() {
        fakes::boundary_mapped(a_spatial_hash_move, SEEDS, &move_fixture, move_map, &[]);
    }

    // --- AIFwdDiffCache_BuildEntry, ResetEntries. -------------------------------------------

    const BUILD_ENTRY: u32 = 0x0032_7c00;
    const RESET_ENTRY: u32 = 0x0032_7c68;
    const BE_THIS: u32 = DATA + 0x15000;
    const BE_SRC: u32 = DATA + 0x15100;
    const BE_ENTRY: u32 = DATA + 0x16000;
    const RS_ENTRY: u32 = DATA + 0x19000;
    /// Words of an entry (the VU0 output block and every reset row).
    const ENTRY_WORDS: u32 = 0x740;

    /// Edge floats (zero, denormal, huge, halves) in the two fill words.
    fn fill_words(c: &mut Cpu, r: &mut Rng) {
        let (a, b) = (r.edge_f32(), r.edge_f32());
        put_words(c, GAME_GP - FD_FILL_A, &[a, b]);
    }

    /// The source's coefficients and the entry garbage first (the VU0 helpers are fakes: the
    /// output block is the pattern, the rows are reset by the real `ResetEntries`); the calls
    /// and their arguments (`gp + 0x2930`, `src + 0x40`, `entry + 0x10`) and the stores are
    /// compared.
    fn build_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, BUILD_ENTRY);
        fill(c, &mut r, BE_THIS, 0x10);
        fill(c, &mut r, BE_SRC, 0x60);
        fill(c, &mut r, BE_ENTRY, ENTRY_WORDS);
        fill_words(c, &mut r);
        c.g[A0][0] = sx(BE_THIS);
        c.g[A1][0] = sx(BE_SRC);
        c.g[A2][0] = sx(BE_ENTRY);
    }

    /// The output copy is by value on the typed side: the old side's call is not compared.
    fn build_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            VU0_COPY_OUTPUT_MEM => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn ai_fwd_diff_cache_build_entry_boundary() {
        fakes::boundary_mapped(
            a_ai_fwd_diff_cache_build_entry,
            SEEDS,
            &build_fixture,
            build_map,
            &[],
        );
    }

    /// Every word of the entry garbage first: the rows of both loops (0x51 and 9 rows, the
    /// first three quadwords' x lanes), the untouched lanes and the bytes around them stay.
    /// Every fourth seed (`seed % 4 == 3`) puts one of the first loop's stores on the second
    /// fill word, which the old body reads only after that loop.
    fn reset_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, RESET_ENTRY);
        let mut entry = RS_ENTRY;
        if seed % 4 == 3 {
            let (row, lane) = (r.next_u32() % FD_ROWS_A_COUNT, r.next_u32() % 3);
            entry = GAME_GP - FD_FILL_B - FD_ROWS_A - FD_ROW_STRIDE * row - 0x10 * lane;
        }
        fill(c, &mut r, entry, ENTRY_WORDS);
        fill_words(c, &mut r);
        c.g[A1][0] = sx(entry);
    }

    #[test]
    fn ai_fwd_diff_cache_reset_entries_boundary() {
        fakes::boundary_mapped(
            a_ai_fwd_diff_cache_reset_entries,
            SEEDS,
            &reset_fixture,
            fakes::kernel_map,
            &[],
        );
    }
}
