//! `worldtriggermanager_2` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-2`):
//! `nash_privy_QueryHelper_help1` (`cWorldSound_QueryTreeNode`), the octree query that collects
//! the audio-volume nodes of the cells its position overlaps into the partial overlap list.
//!
//! The guest octree cells (`nash_Cell`), node lists (`cTypedSpaceNode`), cell keys
//! (`nash_CellKey`), point test (`PointProximityTest`), callbacks (`AudioOverlapCallback`) and
//! overlap lists (`cAudioOverlapList`) stay in guest RAM at their addresses and layout because
//! other areas are still register-level; fields are accessed through named offsets. The cell
//! classification uses `FpuF32` in the exact operation order of the PS2 FPU (size from the cell
//! level, `margin` from `gp - 0x452c`, low/high edge compares in the PS2 total order).
//!
//! Recursive calls go through `gcall(0x002b_83f8)` so the call log matches the non-inlined
//! recursion of the original; the child key (four words) is a scratch buffer below `sp` that
//! this typed body fills and lends to those calls. The unreachable `kOctInside` (classification
//! 0) branch of the twin (it would collect whole subtrees into the `inside` callback) is not
//! reproduced: the classifier only ever returns 1 (outside) or 2 (crossing).
//!
//! Not reproduced on purpose: cycle charges, the old stack frame and saved registers, event
//! delivery on loop back edges (native code charges no cycles), stale argument registers left
//! for recursion, and FPU scratch residue (f0-f3, f10). Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

/// `cWorldSound_QueryTreeNode` / `nash_privy_QueryHelper_help1` (0x002b83f8), called recursively
/// through the function table.
const SOUND_QUERY_TREE_NODE: u32 = 0x002b_83f8;

// --- Guest layouts. ----------------------------------------------------------------------------

/// `gp - 0x452c`: the cell margin (0.2f in the game).
const GP_TREE_MARGIN: u32 = 0x452c;

/// `nash_Cell`: the eight child cells at `+0` (flattened `children[2][2][2]`), then
/// `nodesinside[3]` at `+0x20`; the typed-node list (`kNash_NodeTyped = 2`) is at `+0x28`.
/// The typed-node list is `lists[2]` of the typed cell.
const TYPED_LIST: usize = 2;
#[cfg(test)]
const NODE_TYPED_LIST: u32 = 0x28;
#[cfg(test)]
const CHILD_PTR: u32 = 0x4;

/// `cTypedSpaceNode`: the intrusive `nash_Node` link (`next` at `+0`) and its type at `+8`.
const ITEM_NEXT: u32 = 0x0;
const ITEM_TYPE: u32 = 0x8;
const SPACE_NODE_AUDIO_VOLUME: u32 = 5;

/// `nash_CellKey`: level (`+0`) and integer cell coordinates (`+4`, `+8`, `+0xc`).
const KEY_LEVEL: u32 = 0x0;
const KEY_X: u32 = 0x4;
const KEY_Y: u32 = 0x8;
const KEY_Z: u32 = 0xc;
const KEY_SIZE: u32 = 0x10;
const LEAF_LEVEL: u32 = 11;

/// `PointProximityTest`: the `const t4Vector* position` pointer at `+0`.
const QUERY_POSITION: u32 = 0x0;
const POSITION_X: u32 = 0x0;
const POSITION_Y: u32 = 0x4;
const POSITION_Z: u32 = 0x8;

/// `AudioOverlapCallback`: the `cAudioOverlapList* overlaplist` pointer at `+0`.
const CALLBACK_LIST: u32 = 0x0;

/// `cAudioOverlapList`: `numoverlaps` at `+0`, `overlaps[64]` at `+4`.
const LIST_COUNT: u32 = 0x0;
const LIST_OVERLAPS: u32 = 0x4;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch buffer of `size` bytes below `sp`; restore `sp` only when `f` succeeded.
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

/// Classify the point `pos->position` against the cell `key`: 1 when outside the cell grown by
/// `margin`, 2 when it touches it (the classifier cannot return 0). The edge arithmetic keeps
/// the PS2 FPU operation order: `(coord - margin) * size`, `(coord + 1 + margin) * size`, and
/// compares with `FpuF32`'s total order.
fn classify(c: &mut Cpu, pos: u32, key: u32, margin: FpuF32) -> u32 {
    let kx = rd32(c, key + KEY_X);
    let level = rd32(c, key + KEY_LEVEL);
    let size = FpuF32(level.wrapping_add(0x7f).wrapping_shl(23));
    let position = rd32(c, pos + QUERY_POSITION);
    let px = Addr(position + POSITION_X).read_fpu(c);
    let low_x = (FpuF32::from_i32(kx as i32) - margin) * size;
    if px.lt(low_x) {
        return 1;
    }
    let high_x = (FpuF32::from_i32(kx.wrapping_add(1) as i32) + margin) * size;
    if high_x.lt(px) {
        return 1;
    }
    let ky = rd32(c, key + KEY_Y);
    let py = Addr(position + POSITION_Y).read_fpu(c);
    let low_y = (FpuF32::from_i32(ky as i32) - margin) * size;
    if py.lt(low_y) {
        return 1;
    }
    let high_y = (FpuF32::from_i32(ky.wrapping_add(1) as i32) + margin) * size;
    if high_y.lt(py) {
        return 1;
    }
    let kz = rd32(c, key + KEY_Z);
    let pz = Addr(position + POSITION_Z).read_fpu(c);
    let low_z = (FpuF32::from_i32(kz as i32) - margin) * size;
    if pz.lt(low_z) {
        return 1;
    }
    let high_z = (FpuF32::from_i32(kz.wrapping_add(1) as i32) + margin) * size;
    if high_z.lt(pz) {
        return 1;
    }
    2
}

/// `void nash_privy_QueryHelper_help1(this, partial, inside, pos, node, key)` (0x002b83f8):
/// when the point overlaps the cell, append its type-5 nodes to `partial->overlaplist` and, for
/// a non-leaf cell, recurse into each non-null child with the child cell key (level - 1 and the
/// doubled coordinates adjusted per child slot).
pub fn world_sound_query_tree_node(
    c: &mut Cpu,
    this: u32,
    partial: u32,
    inside: u32,
    pos: u32,
    node: u32,
    key: u32,
) -> R<()> {
    let margin_addr = (c.g[GP][0] as u32).wrapping_sub(GP_TREE_MARGIN);
    let margin = Addr(margin_addr).read_fpu(c);
    if classify(c, pos, key, margin) != 2 {
        return Ok(());
    }
    // The whole cell once: the recursion below never changes it.
    let (cell_children, cell_lists) = read_cell(c, node, |n| (n.children, n.lists));
    // Append the cell's kSNT_AudioVolume (type 5) nodes to partial->overlaplist.
    let mut item = cell_lists[TYPED_LIST];
    while item != 0 {
        let kind = rd32(c, item + ITEM_TYPE);
        if kind == SPACE_NODE_AUDIO_VOLUME {
            let list = rd32(c, partial + CALLBACK_LIST);
            let count = rd32(c, list + LIST_COUNT);
            let slot = list
                .wrapping_add(count.wrapping_shl(2))
                .wrapping_add(LIST_OVERLAPS);
            // Past the list's 67 ids the word may belong to the next list.
            if count < 67 {
                wr32(c, slot, item);
            } else {
                c.lend_at(&[slot], |c| wr32(c, slot, item));
            }
            wr32(c, list + LIST_COUNT, count.wrapping_add(1));
        }
        item = rd32(c, item + ITEM_NEXT);
    }
    let level = rd32(c, key + KEY_LEVEL);
    if level == LEAF_LEVEL {
        return Ok(());
    }
    let child_level = level.wrapping_sub(1);
    // The twin reads the doubled key coordinates in z, x, y order.
    let mut z = rd32(c, key + KEY_Z).wrapping_shl(1);
    let mut x = rd32(c, key + KEY_X).wrapping_shl(1);
    let mut y = rd32(c, key + KEY_Y).wrapping_shl(1);
    with_stack(c, KEY_SIZE, |c, scratch| {
        wr32(c, scratch + KEY_LEVEL, child_level);
        wr32(c, scratch + KEY_X, x);
        wr32(c, scratch + KEY_Y, y);
        wr32(c, scratch + KEY_Z, z);
        let child = cell_children[0];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        x = x.wrapping_add(1);
        wr32(c, scratch + KEY_X, x);
        let child = cell_children[4];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        y = y.wrapping_add(1);
        wr32(c, scratch + KEY_Y, y);
        let child = cell_children[6];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        x = x.wrapping_sub(1);
        wr32(c, scratch + KEY_X, x);
        let child = cell_children[2];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        z = z.wrapping_add(1);
        wr32(c, scratch + KEY_Z, z);
        let child = cell_children[3];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        x = x.wrapping_add(1);
        wr32(c, scratch + KEY_X, x);
        let child = cell_children[7];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        y = y.wrapping_sub(1);
        wr32(c, scratch + KEY_Y, y);
        let child = cell_children[5];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        x = x.wrapping_sub(1);
        wr32(c, scratch + KEY_X, x);
        let child = cell_children[1];
        if child != 0 {
            gcall(
                c,
                SOUND_QUERY_TREE_NODE,
                [this, partial, inside, pos, child, scratch],
            )?;
        }
        Ok(())
    })
}

/// The adapter installed over 0x002b83f8: read `a0..a3, t0, t1`, call the typed body and return.
fn a_world_sound_query_tree_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_sound_query_tree_node(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002b_83f8,
    a_world_sound_query_tree_node,
    "cWorldSound_QueryTreeNode",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP};

    const SEEDS: u32 = 64;

    const KEY: u32 = DATA + 0x10000;
    const QUERY: u32 = DATA + 0x10010;
    const POSITION: u32 = DATA + 0x10020;
    const PARTIAL: u32 = DATA + 0x10040;
    const INSIDE: u32 = DATA + 0x10050;
    const LIST: u32 = DATA + 0x11000;
    const LIST2: u32 = DATA + 0x11200;
    const ROOT: u32 = DATA + 0x12000;
    const CHILDREN: u32 = DATA + 0x12100;
    const GRANDCHILDREN: u32 = DATA + 0x12400;
    const ROOT_ITEMS: u32 = DATA + 0x13000;
    const CHILD_ITEMS: u32 = DATA + 0x13200;
    const GRAND_ITEMS: u32 = DATA + 0x13600;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn item(c: &mut Cpu, at: u32, next: u32, kind: u32) {
        put32(c, at + ITEM_NEXT, next);
        put32(c, at + 4, 0);
        put32(c, at + ITEM_TYPE, kind);
    }

    fn node_key(c: &mut Cpu, key: u32, level: u32, x: u32, y: u32, z: u32) {
        put32(c, key + KEY_LEVEL, level);
        put32(c, key + KEY_X, x);
        put32(c, key + KEY_Y, y);
        put32(c, key + KEY_Z, z);
    }

    /// The query fills the list past its 67 ids: the words are the position, then the count of
    /// the next listener's list, which is live.
    #[test]
    fn an_id_past_the_list_goes_to_the_object_there() {
        use crate::sound_state::{WorldSoundList, adopt_stale};
        const NEXT: u32 = LIST + 0x120;
        fakes::boundary_mapped(
            |c| {
                c.release_object(NEXT);
                ssx3_ee::s08::f_002b83f8__generated(c);
            },
            a_world_sound_query_tree_node,
            8,
            &|c, seed| {
                c.pc = 0x002b_83f8;
                // One emitter at the root and no children.
                query_fixture(c, 22);
                put32(c, LIST + LIST_COUNT, [66, 67, 70, 71][seed as usize % 4]);
                adopt_stale::<WorldSoundList>(c, NEXT);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: classification outside at each of the six cell edges; crossing at levels 0, 1, 2, 3
    // and 11; typed-node list empty, non-type-5 only, type 5 only, mixed with two appends; leaf
    // level 11 (with non-null children: no recursion); non-leaf with each child slot 0..7 non-null
    // alone and all eight non-null; key coordinates doubled and adjusted per child (the child
    // cells carry distinct type-5 lists and grandchildren so wrong node/key values change the
    // append order and calls); margin 0.2f and 0.25f; recursion into grandchildren.
    #[test]
    fn world_sound_query_tree_node_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b83f8__generated,
            a_world_sound_query_tree_node,
            SEEDS,
            &|c, seed| {
                c.pc = 0x002b_83f8;
                query_fixture(c, seed)
            },
        );
    }

    fn query_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x002b_83f8, 0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.g[GP][0] = GAME_GP as u64;
        let inside = seed >= 12;
        let margin: f32 = if inside && seed % 5 == 4 { 0.25 } else { 0.2 };
        put32(c, GAME_GP.wrapping_sub(GP_TREE_MARGIN), margin.to_bits());

        let k = if inside { seed - 12 } else { 0 };
        let (level, pos) = if !inside {
            let pos = match seed % 6 {
                0 => [-2.0f32, 4.0, 4.0],
                1 => [10.0, 4.0, 4.0],
                2 => [4.0, -2.0, 4.0],
                3 => [4.0, 10.0, 4.0],
                4 => [4.0, 4.0, -2.0],
                _ => [4.0, 4.0, 10.0],
            };
            (3u32, pos)
        } else if k % 7 == 0 {
            (11u32, [4.0f32, 4.0, 4.0])
        } else if k % 17 == 0 {
            (0u32, [0.5f32, 0.5, 0.5])
        } else if k % 13 == 0 {
            (1u32, [1.0f32, 1.0, 1.0])
        } else if k % 11 == 0 {
            (2u32, [1.0f32, 1.0, 1.0])
        } else {
            let pos = match k % 4 {
                0 => [4.0f32, 4.0, 4.0],
                1 => [6.0, 6.0, 6.0],
                2 => [6.0, 4.0, 4.0],
                _ => [4.0, 6.0, 4.0],
            };
            (3u32, pos)
        };
        node_key(c, KEY, level, 0, 0, 0);
        put32(c, QUERY + QUERY_POSITION, POSITION);
        put32(c, POSITION + POSITION_X, pos[0].to_bits());
        put32(c, POSITION + POSITION_Y, pos[1].to_bits());
        put32(c, POSITION + POSITION_Z, pos[2].to_bits());
        put32(c, POSITION + 0xc, r.next_u32());
        put32(c, PARTIAL + CALLBACK_LIST, LIST);
        put32(c, INSIDE + CALLBACK_LIST, LIST2);
        put32(c, LIST + LIST_COUNT, 0);
        put32(c, LIST2 + LIST_COUNT, 0);

        // Root emitter list: empty, type-4 only, one type 5, or [5, 4, 5].
        let root_kind = if inside { k % 4 } else { 2 };
        match root_kind {
            0 => {}
            1 => {
                item(c, ROOT_ITEMS, 0, 4);
                put32(c, ROOT + NODE_TYPED_LIST, ROOT_ITEMS);
            }
            2 => {
                item(c, ROOT_ITEMS, 0, 5);
                put32(c, ROOT + NODE_TYPED_LIST, ROOT_ITEMS);
            }
            _ => {
                item(c, ROOT_ITEMS, ROOT_ITEMS + 0x20, 5);
                item(c, ROOT_ITEMS + 0x20, ROOT_ITEMS + 0x40, 4);
                item(c, ROOT_ITEMS + 0x40, 0, 5);
                put32(c, ROOT + NODE_TYPED_LIST, ROOT_ITEMS);
            }
        }

        // Child presence: none, one slot 0..7 alone, or all eight.
        let pattern = if inside { k % 10 } else { 0 };
        for i in 0..8u32 {
            let present = inside
                && match pattern {
                    0 => false,
                    9 => true,
                    n => n - 1 == i,
                };
            let child = CHILDREN + i * 0x40;
            let grand = GRANDCHILDREN + i * 0x40;
            if present {
                put32(c, ROOT + i * CHILD_PTR, child);
                // Child: distinct list [5, 4 or 5] and one grandchild in slot i.
                let cbase = CHILD_ITEMS + i * 0x60;
                item(c, cbase, cbase + 0x20, 5);
                item(c, cbase + 0x20, 0, if i % 2 == 0 { 4 } else { 5 });
                put32(c, child + NODE_TYPED_LIST, cbase);
                put32(c, child + i * CHILD_PTR, grand);
                // Grandchild: one type-5 node, no children.
                let gbase = GRAND_ITEMS + i * 0x40;
                item(c, gbase, gbase + 0x20, 5);
                item(c, gbase + 0x20, 0, 4);
                put32(c, grand + NODE_TYPED_LIST, gbase);
            } else {
                put32(c, ROOT + i * CHILD_PTR, 0);
            }
        }

        c.g[A0][0] = sx(r.next_u32());
        c.g[A1][0] = sx(PARTIAL);
        c.g[A2][0] = sx(INSIDE);
        c.g[A3][0] = sx(QUERY);
        c.g[T0][0] = sx(ROOT);
        c.g[T1][0] = sx(KEY);
    }
}
