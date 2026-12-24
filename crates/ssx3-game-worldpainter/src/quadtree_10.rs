//! `quadtree_10` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-10`): the remaining `cPS2MemCard` leaf slots,
//! `QuadTree_InsertRecursive`, the `ISTR` allocator helpers and the `LocStringTable` info,
//! compare and remap helpers.
//!
//! `QuadTree_InsertRecursive` keeps the tree/node layout in guest RAM at its real addresses:
//! node array base at `tree+0x20`, node indices in the halfwords, leaf words at `node+0`/`+4`.
//! Calls into tree/card helpers stay guest calls by address with whole 64-bit argument lanes
//! (same-unit calls included) so the call logs match the generated bodies. The iterative split
//! loop and merge comparisons are typed; no guest stack frame is built. `ISTR_*` forwards whole
//! 64-bit lanes to `operator new`, `MEM_Free`, `MEM_copy`, the cMemMan mutex and
//! `cMemMan_internalResizeBlock`. `LocStringTable_RemapId` lends a 2-byte key slot in a 0x20-byte
//! `with_stack` scratch buffer to legacy `bsearch`, the same size the old frame gave it (accepted
//! stack bridge for a single call).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! cycle-driven event checks at loop back edges (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due), stale argument registers for callees that ignore
//! them, and the incidental `v0` leftovers of the void `QuadTree_InsertRecursive`. Kernel
//! services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{
    reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0},
    sx,
};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_FREE_2523A8: u32 = 0x0025_23a8;
const EA_MEM_COPY: u32 = 0x003e_6574;
const MUTEX_LOCK_3E5700: u32 = 0x003e_5700;
const MUTEX_UNLOCK_3E5760: u32 = 0x003e_5760;
const MEMMAN_RESIZE_BLOCK: u32 = 0x0031_9bd8;
const ISTR_ALLOC: u32 = 0x002c_2d30;
const ISTR_FREE: u32 = 0x002c_2d68;

const QUAD_ALLOC_NODE: u32 = 0x002c_17d0;
const QUAD_SET_CHILDREN: u32 = 0x002c_16b8;
const QUAD_SET_LEAF: u32 = 0x002c_16a8;
const QUAD_FREE_CHILDREN: u32 = 0x002c_18e8;
const QUAD_INSERT_RECURSIVE: u32 = 0x002c_1a00;

const BSEARCH_BAE8: u32 = 0x0041_87e8;
const LOC_COMPARE_ID: u32 = 0x003d_bac8;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cPS2MemCard` fields read by the leaf slots.
const MC_CURRENT_PORT: u32 = 0x0c;
const MC_FIELD_14: u32 = 0x14;
const MC_SYNC_DONE: u32 = 0x3c;

/// `QuadTree` and node layout.
const TREE_NODES_BASE: u32 = 0x20;
/// Bit 0 of a node's first halfword marks an internal node.
const NODE_INTERNAL_BIT: u16 = 1;
const NODE_CHILD_STRIDE: u32 = 2;
/// Loop back-edge head in `QuadTree_InsertRecursive`.
const INSERT_LOOP_HEAD: u32 = 0x002c_1af8;

/// `str_ISTR_data` allocation tag.
const ISTR_DATA: u32 = 0x0048_6098;
/// `cMemMan_m_mutex` (`0x540000 - 0x7500`).
const MEM_MAN_MUTEX: u32 = 0x0053_8b00;

/// `LocStringTable_RemapId` frame size and the key slot it lends to `bsearch`.
const REMAP_FRAME_SIZE: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Read a little-endian 32-bit word byte by byte (the locale tables are unaligned).
#[inline]
fn rd_le32(c: &mut Cpu, addr: u32) -> u32 {
    let b0 = c.bus.read8(addr) as u32;
    let b1 = c.bus.read8(addr.wrapping_add(1)) as u32;
    let b2 = c.bus.read8(addr.wrapping_add(2)) as u32;
    let b3 = c.bus.read8(addr.wrapping_add(3)) as u32;
    b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
}

/// Run `f` with a fresh guest stack frame of `size` bytes; the frame stays allocated on an
/// unwind, as in the generated body's early return.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- cPS2MemCard leaf slots (0x2c67a8, 0x2c67e0, 0x2d37d8, 0x2d3920, 0x2d3928, 0x2d3970,
//     0x2d3978, 0x2d39a8, 0x2d39b0). ---------------------------------------------------------

/// `int cPS2MemCard_v50(cPS2MemCard *self)` (0x2c67a8): vtable slot returning 0.
pub fn ps2_mem_card_v50() -> u32 {
    0
}

/// `int cPS2MemCard_v25(cPS2MemCard *self)` (0x2c67e0): vtable slot returning -1.
pub fn ps2_mem_card_v25() -> u32 {
    0xffff_ffff
}

/// `int cPS2MemCard_GetCurrentPort(cPS2MemCard *self)` (0x2d37d8): returns the word at `+0xc`.
pub fn ps2_mem_card_get_current_port(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(MC_CURRENT_PORT)) as u32
}

/// `int cPS2MemCard_v59(cPS2MemCard *self)` (0x2d3920): vtable slot returning 0.
pub fn ps2_mem_card_v59() -> u32 {
    0
}

/// `int cPS2MemCard_v60(cPS2MemCard *self)` (0x2d3928): vtable slot returning 0.
pub fn ps2_mem_card_v60() -> u32 {
    0
}

/// `int cPS2MemCard_Get14(cPS2MemCard *self)` (0x2d3970): returns the word at `+0x14`.
pub fn ps2_mem_card_get_14(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(MC_FIELD_14)) as u32
}

/// `int cPS2MemCard_v69(cPS2MemCard *self)` (0x2d3978): vtable slot returning 2.
pub fn ps2_mem_card_v69() -> u32 {
    2
}

/// `int cPS2MemCard_v72(cPS2MemCard *self)` (0x2d39a8): vtable slot returning 0.
pub fn ps2_mem_card_v72() -> u32 {
    0
}

/// `int cPS2MemCard_IsSyncDone(cPS2MemCard *self)` (0x2d39b0): returns the word at `+0x3c`.
pub fn ps2_mem_card_is_sync_done(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(MC_SYNC_DONE)) as u32
}

// --- QuadTree_InsertRecursive (0x2c1a00). -----------------------------------------------------

/// `void QuadTree_InsertRecursive(tree, node, x, z, size, a, b)` (0x2c1a00): set the cell
/// `(x, z)` of `tree` below `node` (width `size`) to the leaf words `(a, b)`. A leaf node with
/// `size >= 2` is split into four children allocated with `QuadTree_AllocNode`, children are
/// initialised with `QuadTreeNode_SetLeaf`, the insertion recurses into the child quadrant, and
/// four equal children are merged back with `QuadTree_FreeChildren`/`QuadTreeNode_SetLeaf`.
/// `size < 2` writes the leaf directly (freeing children first) and still runs the merge check.
/// Children are `(index << 1)` halfwords relative to the node array at `tree+0x20`.
pub fn quad_tree_insert_recursive_oc1599(
    c: &mut Cpu,
    tree_full: u64,
    node_full: u64,
    x: u16,
    z: u16,
    size: i64,
    leaf_key_full: u64,
    leaf_data_full: u64,
) -> R<()> {
    let tree = tree_full as u32;
    let base = c.lw(tree.wrapping_add(TREE_NODES_BASE)) as u32;
    let node_index = ((node_full as u32).wrapping_sub(base) >> 3) & 0xffff;
    let node_offset = node_index << 3;
    let mut node_full = node_full;

    if size < 2 {
        let field0 = c.bus.read16(node_full as u32) as u32;
        if (field0 as u16) & NODE_INTERNAL_BIT != 0 {
            let c0 = (field0 >> 1) as u64;
            let n1 = c.bus.read16((node_full as u32).wrapping_add(2)) as u32;
            let n2 = c.bus.read16((node_full as u32).wrapping_add(4)) as u32;
            let n3 = c.bus.read16((node_full as u32).wrapping_add(6)) as u32;
            let _ = call_full(
                c,
                QUAD_FREE_CHILDREN,
                [
                    tree_full,
                    c0,
                    (n1 >> 1) as u64,
                    (n2 >> 1) as u64,
                    (n3 >> 1) as u64,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        let _ = call_full(
            c,
            QUAD_SET_LEAF,
            [node_full, leaf_key_full, leaf_data_full, 0, 0, 0, 0, 0],
        )?;
    } else {
        let half_size = (size as i32) >> 1;
        let x2 = (x as u32) << 1;
        let z2 = (z as u32) << 1;
        let x_hi = (x as u32) >> 15;
        let z_hi = (z as u32) >> 15;
        if c.bus.read16(node_full as u32) & NODE_INTERNAL_BIT == 0 {
            let old_word0 = c.lw(node_full as u32);
            let old_word1 = c.lw((node_full as u32).wrapping_add(4));

            let child0 = call_full(c, QUAD_ALLOC_NODE, [tree_full, 0, 0, 0, 0, 0, 0, 0])? as u16;
            let child1 = call_full(c, QUAD_ALLOC_NODE, [tree_full, 0, 0, 0, 0, 0, 0, 0])? as u16;
            let child2 = call_full(c, QUAD_ALLOC_NODE, [tree_full, 0, 0, 0, 0, 0, 0, 0])? as u16;
            let child3 = call_full(c, QUAD_ALLOC_NODE, [tree_full, 0, 0, 0, 0, 0, 0, 0])? as u16;

            let base_after_alloc = c.lw(tree.wrapping_add(TREE_NODES_BASE)) as u32;
            let node = sx(base_after_alloc.wrapping_add(node_offset));
            node_full = node;
            let _ = call_full(
                c,
                QUAD_SET_CHILDREN,
                [
                    node,
                    child0 as u64,
                    child1 as u64,
                    child2 as u64,
                    child3 as u64,
                    0,
                    0,
                    0,
                ],
            )?;

            for k in 0..4u32 {
                let field = if k == 0 {
                    c.bus
                        .read16((node as u32).wrapping_add(k * NODE_CHILD_STRIDE))
                        as u32
                } else {
                    let f = c
                        .bus
                        .read16((node as u32).wrapping_add(k * NODE_CHILD_STRIDE))
                        as u32;
                    if event_due(c) {
                        deliver_event_here(c, INSERT_LOOP_HEAD);
                    }
                    f
                };
                let child_index = field >> 1;
                let base_iter = c.lw(tree.wrapping_add(TREE_NODES_BASE)) as u32;
                let child = sx(base_iter.wrapping_add(child_index << 3));
                let _ = call_full(
                    c,
                    QUAD_SET_LEAF,
                    [child, old_word1, old_word0, 0, 0, 0, 0, 0],
                )?;
            }
        }

        let base_rec = c.lw(tree.wrapping_add(TREE_NODES_BASE)) as u32;
        let quad_offset = ((x_hi << 1) | z_hi) << 1;
        let child_slot = (node_full as u32).wrapping_add(quad_offset);
        let child_index = (c.bus.read16(child_slot) as u32) >> 1;
        let x_child = (x2 & 0xfffe) as u64;
        let z_child = (z2 & 0xfffe) as u64;
        let child_ptr = sx(base_rec.wrapping_add(child_index << 3));
        let _ = call_full(
            c,
            QUAD_INSERT_RECURSIVE,
            [
                tree_full,
                child_ptr,
                x_child,
                z_child,
                sx(half_size as u32),
                leaf_key_full,
                leaf_data_full,
                0,
            ],
        )?;
        let base_after_rec = c.lw(tree.wrapping_add(TREE_NODES_BASE)) as u32;
        node_full = sx(base_after_rec.wrapping_add(node_offset));
    }

    // Merge four equal children back into a leaf when all four match.
    let field0 = c.bus.read16(node_full as u32) as u32;
    if (field0 as u16) & NODE_INTERNAL_BIT != 0 {
        let c0_idx = field0 >> 1;
        let field1 = c.bus.read16((node_full as u32).wrapping_add(2)) as u32;
        let base = c.lw(tree.wrapping_add(TREE_NODES_BASE)) as u32;
        let child0 = sx(base.wrapping_add(c0_idx << 3));
        let c1_idx = field1 >> 1;
        let child1 = sx(base.wrapping_add(c1_idx << 3));
        let same01 =
            if c.lw((child0 as u32).wrapping_add(4)) != c.lw((child1 as u32).wrapping_add(4)) {
                false
            } else {
                c.lw(child0 as u32) == c.lw(child1 as u32)
            };
        if same01 {
            let field2 = c.bus.read16((node_full as u32).wrapping_add(4)) as u32;
            let child0_2 = sx(base.wrapping_add(c0_idx << 3));
            let c2_idx = field2 >> 1;
            let child2 = sx(base.wrapping_add(c2_idx << 3));
            let same02 = if c.lw((child0_2 as u32).wrapping_add(4))
                != c.lw((child2 as u32).wrapping_add(4))
            {
                false
            } else {
                c.lw(child0_2 as u32) == c.lw(child2 as u32)
            };
            if same02 {
                let field3 = c.bus.read16((node_full as u32).wrapping_add(6)) as u32;
                let child0_3 = sx(base.wrapping_add(c0_idx << 3));
                let c3_idx = field3 >> 1;
                let child3 = sx(base.wrapping_add(c3_idx << 3));
                let same03 = if c.lw((child0_3 as u32).wrapping_add(4))
                    != c.lw((child3 as u32).wrapping_add(4))
                {
                    false
                } else {
                    c.lw(child0_3 as u32) == c.lw(child3 as u32)
                };
                if same03 {
                    let _ = call_full(
                        c,
                        QUAD_FREE_CHILDREN,
                        [
                            tree_full,
                            c0_idx as u64,
                            c1_idx as u64,
                            c2_idx as u64,
                            c3_idx as u64,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    let _ = call_full(
                        c,
                        QUAD_SET_LEAF,
                        [node_full, leaf_key_full, leaf_data_full, 0, 0, 0, 0, 0],
                    )?;
                }
            }
        }
    }
    Ok(())
}

// --- ISTR_Alloc (0x2c2d30). -------------------------------------------------------------------

/// `void* ISTR_Alloc(const char* name, int size, int zeroFlag)` (0x2c2d30):
/// `operator new(size, str_ISTR_data, zeroFlag ? 0x100 : 0, 0)`. The name is not used.
pub fn istr_alloc(c: &mut Cpu, size_full: u64, zero_flag_full: u64) -> R<u64> {
    let flags = if zero_flag_full == 0 { 0u64 } else { 0x100u64 };
    call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size_full, ISTR_DATA as u64, flags, 0, 0, 0, 0, 0],
    )
}

// --- ISTR_Free (0x2c2d68). --------------------------------------------------------------------

/// `bool ISTR_Free(void* block)` (0x2c2d68): free through `MEM_Free` and answer whether its
/// whole 64-bit result is greater than zero.
pub fn istr_free(c: &mut Cpu, block_full: u64) -> R<u64> {
    let freed = call_full(c, MEM_FREE_2523A8, [block_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok((0u64 < freed) as u64)
}

// --- ISTR_MemCopy (0x2c2d88). -----------------------------------------------------------------

/// `void* ISTR_MemCopy(void* dst, const void* src, int size)` (0x2c2d88): `MEM_copy(dst, src,
/// size)`, returning the whole 64-bit `dst`.
pub fn istr_mem_copy(c: &mut Cpu, dst_full: u64, src_full: u64, size_full: u64) -> R<u64> {
    let _ = call_full(
        c,
        EA_MEM_COPY,
        [dst_full, src_full, size_full, 0, 0, 0, 0, 0],
    )?;
    Ok(dst_full)
}

// --- ISTR_Realloc (0x2c2db0). -----------------------------------------------------------------

/// `void* ISTR_Realloc(void* block, const char* name, int size, int zeroFlag)` (0x2c2db0):
/// no block allocates (`ISTR_Alloc`); size 0 frees (`ISTR_Free`) and returns 0; otherwise resize
/// under `cMemMan_m_mutex` with `cMemMan_internalResizeBlock` and return its whole 64-bit result.
pub fn istr_realloc(
    c: &mut Cpu,
    block_full: u64,
    name_full: u64,
    size_full: u64,
    zero_flag_full: u64,
) -> R<u64> {
    if block_full == 0 {
        return call_full(
            c,
            ISTR_ALLOC,
            [name_full, size_full, zero_flag_full, 0, 0, 0, 0, 0],
        );
    }
    if size_full == 0 {
        let _ = call_full(c, ISTR_FREE, [block_full, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(0);
    }
    let _ = call_full(
        c,
        MUTEX_LOCK_3E5700,
        [MEM_MAN_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let result = call_full(
        c,
        MEMMAN_RESIZE_BLOCK,
        [block_full, size_full, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        MUTEX_UNLOCK_3E5760,
        [MEM_MAN_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(result)
}

// --- LocStringTable_GetInfo (0x3db9d8). -------------------------------------------------------

/// `unsigned int LocStringTable_GetInfo(table, kind)` (0x3db9d8): kind 1 and kind 0 read two
/// bytes big-endian at `+0xc`/`+0xe`, kind 2 follows the language offset word to the string-count
/// word, kind 3 reads bit 0 of the flags byte at `+8`, and every other kind returns 0. The
/// assembled 32-bit result is sign-extended in `v0`.
pub fn loc_string_table_get_info(c: &mut Cpu, record_full: u64, kind_full: u64) -> u32 {
    let record = record_full as u32;
    if kind_full == 1 {
        let hi = c.bus.read8(record.wrapping_add(0xd)) as u32;
        let lo = c.bus.read8(record.wrapping_add(0xc)) as u32;
        return (hi << 8) | lo;
    }
    if (kind_full as i64) < 2 {
        if kind_full == 0 {
            let hi = c.bus.read8(record.wrapping_add(0xf)) as u32;
            let lo = c.bus.read8(record.wrapping_add(0xe)) as u32;
            return (hi << 8) | lo;
        }
        return 0;
    }
    if kind_full == 2 {
        let lang = c.bus.read16(record.wrapping_add(0xe)) as u32;
        let entry_at = record.wrapping_add(0x10).wrapping_add(lang.wrapping_shl(2));
        let offset = rd_le32(c, entry_at);
        let value_at = record.wrapping_add(offset).wrapping_add(0xc);
        return rd_le32(c, value_at);
    }
    if kind_full == 3 {
        return (c.bus.read8(record.wrapping_add(8)) as u32) & 1;
    }
    0
}

// --- LocStringTable_CompareId (0x3dbac8). -----------------------------------------------------

/// `int LocStringTable_CompareId(const void* key, const void* entry)` (0x3dbac8): compare the
/// 16-bit key at `key+0` against the big-endian 16-bit key in the entry bytes, returning the
/// sign-extended 32-bit difference.
pub fn loc_string_table_compare_id_003dbac8(c: &mut Cpu, key_full: u64, entry_full: u64) -> u32 {
    let key = key_full as u32;
    let entry = entry_full as u32;
    let hi = c.bus.read8(entry.wrapping_add(1)) as u32;
    let lo = c.bus.read8(entry) as u32;
    let entry_key = (hi << 8) | lo;
    let key_word = c.bus.read16(key) as u32;
    key_word.wrapping_sub(entry_key)
}

// --- LocStringTable_RemapId (0x3dbae8). -------------------------------------------------------

/// `int LocStringTable_RemapId(short key, const u8* index)` (0x3dbae8): binary search
/// (`bsearch` with `LocStringTable_CompareId` as its fifth `t0` argument, 4-byte entries) of the
/// key in the table at `index+0x10` with the count word at `index+8`; returns the 16-bit value
/// after the found key (big-endian bytes at entry+2/+3) or -1 when absent.
pub fn loc_string_table_remap_id(c: &mut Cpu, key_full: u64, index_full: u64) -> R<u64> {
    let key = key_full as u16;
    with_stack(c, REMAP_FRAME_SIZE, |c, frame| {
        c.sh(frame, key as u64);
        let index = index_full as u32;
        let count = rd_le32(c, index.wrapping_add(8));
        let table = sx(index.wrapping_add(0x10));
        let found = call_full(
            c,
            BSEARCH_BAE8,
            [
                sx(frame),
                table,
                sx(count),
                4,
                LOC_COMPARE_ID as u64,
                0,
                0,
                0,
            ],
        )?;
        if found == 0 {
            Ok(u64::MAX)
        } else {
            let at = sx((found as u32).wrapping_add(2));
            let hi = c.bus.read8((at as u32).wrapping_add(1)) as u64;
            let lo = c.bus.read8(at as u32) as u64;
            Ok((hi << 8) | lo)
        }
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_mem_card_v50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, ps2_mem_card_v50());
}

fn a_ps2_mem_card_v25(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, ps2_mem_card_v25());
}

fn a_ps2_mem_card_get_current_port(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_get_current_port(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_v59(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, ps2_mem_card_v59());
}

fn a_ps2_mem_card_v60(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, ps2_mem_card_v60());
}

fn a_ps2_mem_card_get_14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_get_14(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_v69(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, ps2_mem_card_v69());
}

fn a_ps2_mem_card_v72(c: &mut Cpu) {
    let ra = c.g[RA][0];
    done_u32(c, ra, ps2_mem_card_v72());
}

fn a_ps2_mem_card_is_sync_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_is_sync_done(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_quad_tree_insert_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = quad_tree_insert_recursive_oc1599(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg(c, 2) as u16,
        arg(c, 3) as u16,
        arg64(c, 4) as i64,
        arg64(c, 5),
        arg64(c, 6),
    );
    done_void(c, ra, r);
}

fn a_istr_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = istr_alloc(c, arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_istr_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = istr_free(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_istr_mem_copy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = istr_mem_copy(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_istr_realloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = istr_realloc(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_loc_string_table_get_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = loc_string_table_get_info(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, v);
}

fn a_loc_string_table_compare_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = loc_string_table_compare_id_003dbac8(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, v);
}

fn a_loc_string_table_remap_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = loc_string_table_remap_id(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_67a8, a_ps2_mem_card_v50, "cPS2MemCard_v50"),
    (0x002c_67e0, a_ps2_mem_card_v25, "cPS2MemCard_v25"),
    (
        0x002d_37d8,
        a_ps2_mem_card_get_current_port,
        "cPS2MemCard_GetCurrentPort",
    ),
    (0x002d_3920, a_ps2_mem_card_v59, "cPS2MemCard_v59"),
    (0x002d_3928, a_ps2_mem_card_v60, "cPS2MemCard_v60"),
    (0x002d_3970, a_ps2_mem_card_get_14, "cPS2MemCard_Get14"),
    (0x002d_3978, a_ps2_mem_card_v69, "cPS2MemCard_v69"),
    (0x002d_39a8, a_ps2_mem_card_v72, "cPS2MemCard_v72"),
    (
        0x002d_39b0,
        a_ps2_mem_card_is_sync_done,
        "cPS2MemCard_IsSyncDone",
    ),
    (
        0x002c_1a00,
        a_quad_tree_insert_recursive,
        "QuadTree_InsertRecursive",
    ),
    (0x002c_2d30, a_istr_alloc, "ISTR_Alloc"),
    (0x002c_2d68, a_istr_free, "ISTR_Free"),
    (0x002c_2d88, a_istr_mem_copy, "ISTR_MemCopy"),
    (0x002c_2db0, a_istr_realloc, "ISTR_Realloc"),
    (
        0x003d_b9d8,
        a_loc_string_table_get_info,
        "LocStringTable_GetInfo",
    ),
    (
        0x003d_bac8,
        a_loc_string_table_compare_id,
        "LocStringTable_CompareId",
    ),
    (
        0x003d_bae8,
        a_loc_string_table_remap_id,
        "LocStringTable_RemapId",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_10`).
    const GATE: u32 = DATA + 0x3bc0;
    const MAGIC: u32 = 0x5e26_000a;

    /// Private fixture range: `DATA+0x174_0000 .. DATA+0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const ANS_NEW: u32 = CFG;
    const ANS_FREE: u32 = CFG + 8;
    const ANS_RESIZE: u32 = CFG + 16;
    const ANS_COPY: u32 = CFG + 24;
    const UNWIND_MASK: u32 = CFG + 32;
    const OBJ: u32 = F + 0x1000;
    const TREE: u32 = F + 0x2000;
    const RECORD: u32 = F + 0x3000;
    const TABLE: u32 = F + 0x4000;
    const SRC: u32 = F + 0x8000;
    const DST: u32 = F + 0x9000;
    const NODE_BASE: u32 = F + 0x10000;

    const UNWIND_PC: u32 = 0x00de_ad00;
    const UNWIND_NEW: u32 = 1 << 0;
    const UNWIND_FREE: u32 = 1 << 1;
    const UNWIND_RESIZE: u32 = 1 << 2;
    const UNWIND_LOCK: u32 = 1 << 3;
    const UNWIND_UNLOCK: u32 = 1 << 4;
    const UNWIND_COPY: u32 = 1 << 5;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(seed: u32, r: &mut Rng) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        fill(c, &mut r, CFG + 0x40, 0x20 / 4);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $gen:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $gen;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                let f: fn(&mut Cpu) = $adapter;
                f(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- Gated fake callees for the ISTR helpers. ----------------------------------------------

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn finish_fake(c: &mut Cpu, bit: u32, value: u64) {
        c.g[V0][0] = value;
        if c.bus.read32(UNWIND_MASK) & bit != 0 {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_operator_new(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let answer = c.bus.read64(ANS_NEW);
        finish_fake(c, UNWIND_NEW, answer);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s06::f_002523a8__generated,
            );
        }
        let answer = c.bus.read64(ANS_FREE);
        finish_fake(c, UNWIND_FREE, answer);
    }

    fn fake_mem_copy(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = (c.g[A2][0] as u32).min(0x100);
        let mut i = 0u32;
        while i < n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            i += 1;
        }
        let answer = c.bus.read64(ANS_COPY);
        finish_fake(c, UNWIND_COPY, answer);
    }

    fn fake_mutex_lock(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mutex_lock),
                ssx3_ee::s14::f_003e5700__generated,
            );
        }
        finish_fake(c, UNWIND_LOCK, 0);
    }

    fn fake_mutex_unlock(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mutex_unlock),
                ssx3_ee::s14::f_003e5760__generated,
            );
        }
        finish_fake(c, UNWIND_UNLOCK, 0);
    }

    fn fake_resize(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_resize),
                ssx3_ee::s10::f_00319bd8__generated,
            );
        }
        let answer = c.bus.read64(ANS_RESIZE);
        finish_fake(c, UNWIND_RESIZE, answer);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319BD8),
                fake_resize,
                prev_cell(fake_resize),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn ist_setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = setup(c, seed, entry);
        arm(c);
        let new_answer = match seed % 4 {
            0 => 0u64,
            1 => 0x8000_0000_0000_0000 | (r.next_u32() as u64),
            _ => full64(&mut r),
        };
        c.bus.write64(ANS_NEW, new_answer);
        let free_answer = match seed % 5 {
            0 => 0u64,
            1 => 1u64,
            2 => 0x8000_0000_0000_0000,
            3 => u64::MAX,
            _ => full64(&mut r),
        };
        c.bus.write64(ANS_FREE, free_answer);
        let resize_answer = match seed % 4 {
            0 => 0u64,
            1 => 0xffff_ffff_0000_0000 | (r.next_u32() as u64),
            _ => full64(&mut r),
        };
        c.bus.write64(ANS_RESIZE, resize_answer);
        c.bus.write64(ANS_COPY, full64(&mut r));
        let mask = match seed % 19 {
            0 => UNWIND_NEW,
            1 => UNWIND_FREE,
            2 => UNWIND_RESIZE,
            3 => UNWIND_LOCK,
            4 => UNWIND_UNLOCK,
            5 => UNWIND_COPY,
            _ => 0,
        };
        c.bus.write32(UNWIND_MASK, mask);
        r
    }

    // --- cPS2MemCard leaf slots. ---------------------------------------------------------------

    pair!(
        old_v50,
        new_v50,
        ssx3_ee::s08::f_002c67a8__generated,
        a_ps2_mem_card_v50
    );
    pair!(
        old_v25,
        new_v25,
        ssx3_ee::s08::f_002c67e0__generated,
        a_ps2_mem_card_v25
    );
    pair!(
        old_get_current_port,
        new_get_current_port,
        ssx3_ee::s09::f_002d37d8__generated,
        a_ps2_mem_card_get_current_port
    );
    pair!(
        old_v59,
        new_v59,
        ssx3_ee::s09::f_002d3920__generated,
        a_ps2_mem_card_v59
    );
    pair!(
        old_v60,
        new_v60,
        ssx3_ee::s09::f_002d3928__generated,
        a_ps2_mem_card_v60
    );
    pair!(
        old_get_14,
        new_get_14,
        ssx3_ee::s09::f_002d3970__generated,
        a_ps2_mem_card_get_14
    );
    pair!(
        old_v69,
        new_v69,
        ssx3_ee::s09::f_002d3978__generated,
        a_ps2_mem_card_v69
    );
    pair!(
        old_v72,
        new_v72,
        ssx3_ee::s09::f_002d39a8__generated,
        a_ps2_mem_card_v72
    );
    pair!(
        old_is_sync_done,
        new_is_sync_done,
        ssx3_ee::s09::f_002d39b0__generated,
        a_ps2_mem_card_is_sync_done
    );

    /// Branch: the single constant return (whole `v0`).
    #[test]
    fn ps2_mem_card_v50_boundary() {
        fakes::boundary_mapped(
            old_v50,
            new_v50,
            8,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002c_67a8);
                c.g[A0][0] = high_bits(seed, &mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branch: the single -1 return (whole `v0`).
    #[test]
    fn ps2_mem_card_v25_boundary() {
        fakes::boundary_mapped(
            old_v25,
            new_v25,
            8,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002c_67e0);
                c.g[A0][0] = high_bits(seed, &mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches: `+0xc` word with low/high-bit values and sign extension; high pointer bits ignored.
    #[test]
    fn ps2_mem_card_get_current_port_boundary() {
        fakes::boundary_mapped(
            old_get_current_port,
            new_get_current_port,
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_37d8);
                let this = OBJ + 0x10;
                c.bus
                    .write32(this + MC_CURRENT_PORT, 0x8000_0000 | r.next_u32());
                c.g[A0][0] = high_bits(seed, &mut r) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branch: the single constant return.
    #[test]
    fn ps2_mem_card_v59_boundary() {
        fakes::boundary_mapped(
            old_v59,
            new_v59,
            8,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_3920);
                c.g[A0][0] = high_bits(seed, &mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branch: the single constant return.
    #[test]
    fn ps2_mem_card_v60_boundary() {
        fakes::boundary_mapped(
            old_v60,
            new_v60,
            8,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_3928);
                c.g[A0][0] = high_bits(seed, &mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches: `+0x14` word with low/high-bit values and sign extension; high pointer bits ignored.
    #[test]
    fn ps2_mem_card_get_14_boundary() {
        fakes::boundary_mapped(
            old_get_14,
            new_get_14,
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_3970);
                let this = OBJ + 0x10;
                c.bus
                    .write32(this + MC_FIELD_14, 0x8000_0000 | r.next_u32());
                c.g[A0][0] = high_bits(seed, &mut r) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branch: the single constant return 2.
    #[test]
    fn ps2_mem_card_v69_boundary() {
        fakes::boundary_mapped(
            old_v69,
            new_v69,
            8,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_3978);
                c.g[A0][0] = high_bits(seed, &mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branch: the single constant return.
    #[test]
    fn ps2_mem_card_v72_boundary() {
        fakes::boundary_mapped(
            old_v72,
            new_v72,
            8,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_39a8);
                c.g[A0][0] = high_bits(seed, &mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches: `+0x3c` word with low/high-bit values and sign extension; high pointer bits ignored.
    #[test]
    fn ps2_mem_card_is_sync_done_boundary() {
        fakes::boundary_mapped(
            old_is_sync_done,
            new_is_sync_done,
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x002d_39b0);
                let this = OBJ + 0x10;
                c.bus
                    .write32(this + MC_SYNC_DONE, 0x8000_0000 | r.next_u32());
                c.g[A0][0] = high_bits(seed, &mut r) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- QuadTree_InsertRecursive. -------------------------------------------------------------

    fn old_insert_recursive(c: &mut Cpu) {
        ssx3_ee::s08::f_002c1a00__generated(c);
    }

    fn new_insert_recursive(c: &mut Cpu) {
        a_quad_tree_insert_recursive(c);
    }

    /// Branches: leaf root (size 0/1 direct SetLeaf and leaf skip), internal root (FreeChildren
    /// on small size), leaf split with four AllocNode/SetChildren/SetLeaf calls (including its
    /// three loop back-edge checks), recursive insertion into every quadrant (size 2..16), merge
    /// check equal/mismatch at every child, and low-bit-set leaf words that look internal over
    /// garbage children. Not reached: the event-due path of the split loop (60 Hz fixture), and
    /// allocator array growth (free list supplies every allocation).
    #[test]
    fn quad_tree_insert_recursive_boundary() {
        fakes::boundary(
            old_insert_recursive,
            new_insert_recursive,
            400,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002c_1a00, 0);
                c.pc = 0x002c_1a00;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write32(GATE, MAGIC);
                let tree = TREE;
                let base = NODE_BASE;
                c.bus.write32(tree + 0x20, base);
                c.bus.write32(tree + 0x24, base + 0x40 * 8);
                c.bus.write32(tree + 0xc, seed % 9);
                c.bus.write32(tree + 0x10, 0x400);
                for i in 0x40..0x100u32 {
                    c.bus.write16(base + i * 8, (i + 1) as u16);
                }
                let node = |i: u32| base + i * 8;
                let x_old = r.next_u32() & !1;
                let y_old = r.next_u32();
                let same = seed % 3 == 0;
                match seed % 4 {
                    0 | 2 => {
                        c.bus.write32(node(1), x_old);
                        c.bus.write32(node(1) + 4, y_old);
                    }
                    _ => {
                        c.bus.write16(node(1), (2 << 1) | 1);
                        c.bus.write16(node(1) + 2, 3 << 1);
                        c.bus.write16(node(1) + 4, 4 << 1);
                        c.bus.write16(node(1) + 6, 5 << 1);
                        for k in 0..4u32 {
                            let alt = !same && (seed / 4 >> k) & 1 == 1;
                            c.bus
                                .write32(node(2 + k), if alt { x_old ^ 0x10 } else { x_old });
                            c.bus.write32(node(2 + k) + 4, y_old);
                        }
                    }
                }
                let (mut new_b, mut new_a) = match seed % 5 {
                    0 | 1 => (x_old, y_old),
                    _ => (r.next_u32() & !1, r.next_u32()),
                };
                if seed % 13 == 0 {
                    new_b = (new_b & 0xffff) | 1;
                    new_a &= 0xffff;
                }
                let sizes = [0u32, 1, 2, 3, 4, 8, 16];
                c.g[A0][0] = sx(tree);
                c.g[A1][0] = sx(node(1));
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.g[T0][0] = sx(sizes[(seed as usize / 2) % 7]);
                c.g[T1][0] = sx(new_a);
                c.g[T2][0] = sx(new_b);
            },
        );
    }

    // --- ISTR helpers. -------------------------------------------------------------------------

    pair!(
        old_istr_alloc,
        new_istr_alloc,
        ssx3_ee::s08::f_002c2d30__generated,
        a_istr_alloc
    );
    pair!(
        old_istr_free,
        new_istr_free,
        ssx3_ee::s08::f_002c2d68__generated,
        a_istr_free
    );
    pair!(
        old_istr_mem_copy,
        new_istr_mem_copy,
        ssx3_ee::s08::f_002c2d88__generated,
        a_istr_mem_copy
    );
    pair!(
        old_istr_realloc,
        new_istr_realloc,
        ssx3_ee::s08::f_002c2db0__generated,
        a_istr_realloc
    );

    /// Branches: zeroFlag 0, 1, high-word-only and random; whole 64-bit size/name lanes; fake
    /// operator new returning whole 64-bit values (including high bits) and one unwind.
    #[test]
    fn istr_alloc_boundary() {
        fakes::boundary(old_istr_alloc, new_istr_alloc, 64, &|c, seed| {
            let mut r = ist_setup(c, seed, 0x002c_2d30);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x1_0000_0000,
                3 => 0xffff_ffff_0000_0000,
                _ => full64(&mut r),
            };
        });
    }

    /// Branches: MEM_Free result 0, positive, high-bit-only, -1 and random; whole 64-bit block
    /// lane; fake unwind path.
    #[test]
    fn istr_free_boundary() {
        fakes::boundary(old_istr_free, new_istr_free, 64, &|c, seed| {
            let mut r = ist_setup(c, seed, 0x002c_2d68);
            c.g[A0][0] = full64(&mut r);
        });
    }

    /// Branches: sizes 0 and 1..0x40, source/destination high pointer bits (whole dst returned),
    /// fake copy in place and unwind path.
    #[test]
    fn istr_mem_copy_boundary() {
        fakes::boundary(old_istr_mem_copy, new_istr_mem_copy, 64, &|c, seed| {
            let mut r = ist_setup(c, seed, 0x002c_2d88);
            fill(c, &mut r, SRC, 0x40 / 4);
            fill(c, &mut r, DST, 0x40 / 4);
            let hi_d = high_bits(seed, &mut r);
            let hi_s = high_bits(seed + 1, &mut r);
            c.g[A0][0] = hi_d | DST as u64;
            c.g[A1][0] = hi_s | SRC as u64;
            c.g[A2][0] = (r.next_u32() % 0x41) as u64;
        });
    }

    /// Branches: block 0 (allocate, size 0 included), block non-zero with size 0 (free), block
    /// and size high-word-only non-zero (resize), whole 64-bit name/zeroFlag lanes, mutex
    /// lock/resize/unlock and unwinds at each call, plus nested ISTR_Alloc/ISTR_Free paths.
    #[test]
    fn istr_realloc_boundary() {
        fakes::boundary(old_istr_realloc, new_istr_realloc, 192, &|c, seed| {
            let mut r = ist_setup(c, seed, 0x002c_2db0);
            let (block, size) = match seed % 6 {
                0 => (0u64, full64(&mut r)),
                1 => (0u64, 0u64),
                2 => (full64(&mut r) | 1, 0u64),
                3 => (0x1_0000_0000, 0x1_0000_0000),
                4 => (
                    0xffff_ffff_0000_0000 | (r.next_u32() as u64),
                    full64(&mut r) | 1,
                ),
                _ => (full64(&mut r) | 1, 1 + (r.next_u32() & 0xff) as u64),
            };
            c.g[A0][0] = block;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = size;
            c.g[A3][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x1_0000_0000,
                _ => full64(&mut r),
            };
        });
    }

    // --- LocStringTable_GetInfo. ---------------------------------------------------------------

    pair!(
        old_get_info,
        new_get_info,
        ssx3_ee::s14::f_003db9d8__generated,
        a_loc_string_table_get_info
    );

    /// Branches: kind 1 and kind 0 big-endian byte pairs, kind 2 language-offset string-count
    /// word (positive and high-bit sign-extended), kind 3 flag bit 0/1, negative kinds, 5 and
    /// random kinds; pointer high bits ignored.
    #[test]
    fn loc_string_table_get_info_boundary() {
        fakes::boundary_mapped(
            old_get_info,
            new_get_info,
            72,
            &|c, seed| {
                let mut r = setup(c, seed, 0x003d_b9d8);
                fill(c, &mut r, RECORD, 0x400 / 4);
                let lang = seed % 8;
                c.bus.write16(RECORD + 0xe, lang as u16);
                c.bus.write32(RECORD + 0x10 + 4 * lang, 0x100 + 4 * lang);
                let value = if seed % 3 == 0 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32()
                };
                c.bus.write32(RECORD + 0x100 + 4 * lang + 0xc, value);
                let kind = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => u64::MAX,
                    5 => 5,
                    6 => (-2i64) as u64,
                    7 => 0x1_0000_0002,
                    _ => r.next_u32() as u64,
                };
                c.g[A0][0] = high_bits(seed, &mut r) | RECORD as u64;
                c.g[A1][0] = kind;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LocStringTable_CompareId. -------------------------------------------------------------

    pair!(
        old_compare_id,
        new_compare_id,
        ssx3_ee::s14::f_003dbac8__generated,
        a_loc_string_table_compare_id
    );

    /// Branches: key/entry less, equal and greater (positive, zero and negative difference);
    /// entry key is the big-endian byte pair at +1/+0; pointer high bits ignored.
    #[test]
    fn loc_string_table_compare_id_boundary() {
        fakes::boundary_mapped(
            old_compare_id,
            new_compare_id,
            64,
            &|c, seed| {
                let mut r = setup(c, seed, 0x3dbac8);
                fill(c, &mut r, RECORD, 0x200 / 4);
                fill(c, &mut r, TABLE, 0x200 / 4);
                let key_ptr = RECORD + 4 * (r.next_u32() % 32);
                let entry_ptr = TABLE + 4 * (r.next_u32() % 32);
                if seed % 3 == 0 {
                    let v = r.next_u32() as u16;
                    c.bus.write16(key_ptr, v);
                    c.bus.write16(entry_ptr, v);
                }
                c.g[A0][0] = high_bits(seed, &mut r) | key_ptr as u64;
                c.g[A1][0] = high_bits(seed + 1, &mut r) | entry_ptr as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LocStringTable_RemapId. ---------------------------------------------------------------

    pair!(
        old_remap_id,
        new_remap_id,
        ssx3_ee::s14::f_003dbae8__generated,
        a_loc_string_table_remap_id
    );

    /// Branches: entry count 0..6, key found at first/middle/last entry and absent, values in
    /// the high halfword of sorted 4-byte entries, high pointer bits ignored. Not reached: the
    /// unwind path of the real bsearch callee and its cycle-driven event back edges (not due at
    /// 60 Hz).
    #[test]
    fn loc_string_table_remap_id_boundary() {
        fakes::boundary(old_remap_id, new_remap_id, 300, &|c, seed| {
            let mut r = setup(c, seed, 0x003d_bae8);
            fill(c, &mut r, TABLE, 0x1000 / 4);
            let index = TABLE + 0x100;
            let count = r.next_u32() % 7;
            c.bus.write32(index + 8, count);
            for i in 0..count {
                let value = r.next_u32() & 0xffff;
                c.bus.write32(index + 0x10 + 4 * i, 10 * i | (value << 16));
            }
            let key = if seed % 5 == 0 {
                r.next_u32() & 0xffff
            } else {
                10 * (r.next_u32() % 7)
            };
            let hi = if seed % 3 == 0 {
                (r.next_u32() as u64) << 32
            } else {
                0
            };
            let hi2 = if seed % 4 == 0 {
                (r.next_u32() as u64) << 32
            } else {
                0
            };
            c.g[A0][0] = hi | key as u64;
            c.g[A1][0] = hi2 | index as u64;
        });
    }
}
