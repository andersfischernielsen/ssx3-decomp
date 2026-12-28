//! `railmodifier_14` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-14`): the VRAM heap range eviction search plus the modifier
//! node type/getter/setter table.
//!
//! `VramHeap_EvictRange` reads the heap link array (`+0x1ff0`, head at `+0x23c0`, `0x1c`-byte
//! links), the owner-cost table at `0x0053ab80` and frees each used link of the cheapest run
//! through the still register-level `VramHeap_FreeBlock` (0x003663d8) by address with whole
//! 64-bit lanes. The getters/setters of the position, parent, magnet and Ava spline modifiers
//! use the typed objects of `transform_modifiers`; the other kinds stay in guest RAM at the
//! original field offsets (`+0x18`, `+0x24`, `+0x4c`, `+0x50`, `+0x58`).
//!
//! Floats: the radius getters/setters and the zero-float returns copy raw 32-bit words (no
//! arithmetic); `mtc1(0,0)` returns the 0.0f bit pattern in `f0`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (the old
//! `VramHeap_EvictRange` 0x4d0-byte frame with its local free-list array becomes a Rust `Vec`),
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), register leftovers, and stale argument lanes for callees that ignore
//! them. Kernel services: none.

use crate::abi::{arg64, farg, set_fret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_instance, node_sort_index, read_anim_object};
use ssx3_game_intersect::transform_modifiers::{
    AvaSplineModifier, MagnetModifier, MultiSplineModifier, ParentPart, PositionModifier,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `VramHeap_FreeBlock(heap, index)` (0x3663d8).
const VRAM_HEAP_FREE_BLOCK: u32 = 0x0036_63d8;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `sRailNode` / `sRailLink` fields (the `0x1c`-byte VRAM heap links).
const LINK_FLAGS: u32 = 0x00;
const LINK_SIZE: u32 = 0x04;
const LINK_OWNER: u32 = 0x08;
const LINK_NEXT: u32 = 0x10;
const LINK_STRIDE: u32 = 0x1c;
/// `VramHeap` fields and the owner-cost table at `0x0053ab80` (`{ int level; int cost; }`).
const HEAP_NODES: u32 = 0x1ff0;
const HEAP_HEAD: u32 = 0x23c0;
const VRAM_OWNER_TABLE: u32 = 0x0053_ab80;
const OWNER_LEVEL: u32 = 0x00;
const OWNER_COST: u32 = 0x04;
const OWNER_STRIDE: u32 = 0x08;
/// `WorldObj_v11` reads the object pointer at `+0x18` and its byte flag at `+0x78`.
#[cfg(test)]
const WORLD_OBJ_TARGET: u32 = 0x18;
const WORLD_OBJ_TARGET_FLAG: u32 = 0x78;
const WORLD_OBJ_TARGET_OFFSET: u32 = 0x10;
/// Named field offsets of the modifier getters/setters and list nodes.
const BOOST_MODIFIER_KIND: u32 = 0x00;
const SPLINE_MODIFIER_FINISHED: u32 = 0x50;
const SPLINE_MODIFIER_CHANGED: u32 = 0x58;
const SPLINE_MODIFIER_TRANSFORM_RADIUS: u32 = 0x4c;
const ROLLER_MODIFIER_TRANSFORM_RADIUS: u32 = 0x24;
const CONVEYOR_NODE_PTR: u32 = 0x1c;
const FLOATING_NODE_PTR: u32 = 0x2c;
const AVA_SPLINE_MATRIX: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- VramHeap_EvictRange (0x003669f0). --------------------------------------------------------

#[inline]
fn node_addr(nodes: u32, index: i32) -> u32 {
    nodes.wrapping_add((index as u32).wrapping_mul(LINK_STRIDE))
}

#[inline]
fn lw_i32(c: &mut Cpu, a: u32) -> i32 {
    c.lw(a) as i32
}

#[inline]
fn owner_addr(owner: i32) -> u32 {
    VRAM_OWNER_TABLE.wrapping_add((owner as u32).wrapping_mul(OWNER_STRIDE))
}

/// `void VramHeap_EvictRange(VramHeap* self, int size, int skipA, int skipB, int level)`
/// (0x003669f0): find the cheapest contiguous run of used/free links starting at the heap head
/// (`self+0x23c0`) whose total size is at least `size`, skipping locked links and links owned by
/// `skipA`/`skipB`, then free every used link in that run through `VramHeap_FreeBlock`. The run
/// search and the free-list collection follow the old block/skip/owner/cost rules exactly; the
/// free list is a Rust `Vec` (the old body kept it in its private frame).
pub fn vram_heap_evict_range(
    c: &mut Cpu,
    this_full: u64,
    size: i64,
    skip_a: u64,
    skip_b: u64,
    level: i64,
) -> R<()> {
    let this = this_full as u32;

    // Scan from the heap head to the first candidate link: only links with flags bit 0 set
    // (used) are considered, and locked links (bit 1) or links owned by either skip index are
    // passed over.
    let mut start = lw_i32(c, this.wrapping_add(HEAP_HEAD));
    let nodes0 = rd32(c, this.wrapping_add(HEAP_NODES));
    let mut start_ptr = node_addr(nodes0, start);
    if start >= 0 {
        let flags = lw_i32(c, start_ptr.wrapping_add(LINK_FLAGS));
        if (flags & 1) != 0 {
            let mut shifted = flags >> 1;
            loop {
                let mut advance = true;
                if (shifted & 1) == 0 {
                    let owner = lw_i32(c, start_ptr.wrapping_add(LINK_OWNER));
                    let owner_full = (owner as i64) as u64;
                    if owner_full != skip_a && owner_full != skip_b {
                        advance = false;
                    }
                }
                if !advance {
                    break;
                }
                start = lw_i32(c, start_ptr.wrapping_add(LINK_NEXT));
                let nodes = rd32(c, this.wrapping_add(HEAP_NODES));
                start_ptr = node_addr(nodes, start);
                if start < 0 {
                    break;
                }
                let next_flags = lw_i32(c, start_ptr.wrapping_add(LINK_FLAGS));
                let used = (next_flags & 1) != 0;
                shifted = next_flags >> 1;
                if used {
                    if event_due(c) {
                        deliver_event_here(c, 0x0036_6a48);
                    }
                    continue;
                }
                break;
            }
        }
    }

    // Main sliding-window search over the chain; `end_idx` is the old `T3` end index.
    let mut end_idx = start;
    let mut end_ptr = start_ptr;
    let mut sum: i32 = 0;
    let mut cost: i32 = 0;
    let mut best: i32 = 0x7fff_ffff;
    let mut best_idx: i32 = -1;

    if start >= 0 {
        loop {
            if (sum as i64) < size {
                // Examine the end link: a locked / skipped used link resets the window after it;
                // any other link is added to the window.
                let ef = lw_i32(c, end_ptr.wrapping_add(LINK_FLAGS));
                let mut reset = false;
                let mut owner_seen: Option<i32> = None;
                if (ef & 1) != 0 {
                    let locked = ((ef >> 1) & 1) != 0;
                    if locked {
                        reset = true;
                    } else {
                        let owner = lw_i32(c, end_ptr.wrapping_add(LINK_OWNER));
                        owner_seen = Some(owner);
                        let owner_full = (owner as i64) as u64;
                        if owner_full == skip_a || owner_full == skip_b {
                            reset = true;
                        }
                    }
                }
                if reset {
                    start = lw_i32(c, end_ptr.wrapping_add(LINK_NEXT));
                    let nodes = rd32(c, this.wrapping_add(HEAP_NODES));
                    start_ptr = node_addr(nodes, start);
                    if start >= 0 {
                        let flags = lw_i32(c, start_ptr.wrapping_add(LINK_FLAGS));
                        if (flags & 1) != 0 {
                            let mut shifted = flags >> 1;
                            loop {
                                let mut advance = true;
                                if (shifted & 1) == 0 {
                                    let owner = lw_i32(c, start_ptr.wrapping_add(LINK_OWNER));
                                    let owner_full = (owner as i64) as u64;
                                    if owner_full != skip_a && owner_full != skip_b {
                                        advance = false;
                                    }
                                }
                                if !advance {
                                    break;
                                }
                                start = lw_i32(c, start_ptr.wrapping_add(LINK_NEXT));
                                start_ptr = node_addr(nodes, start);
                                if start < 0 {
                                    break;
                                }
                                let next_flags = lw_i32(c, start_ptr.wrapping_add(LINK_FLAGS));
                                let used = (next_flags & 1) != 0;
                                shifted = next_flags >> 1;
                                if used {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0036_6b78);
                                    }
                                    continue;
                                }
                                break;
                            }
                        }
                    }
                    end_idx = start;
                    end_ptr = start_ptr;
                    sum = 0;
                    cost = 0;
                } else {
                    let owner = match owner_seen {
                        Some(owner) => owner,
                        None => lw_i32(c, end_ptr.wrapping_add(LINK_OWNER)),
                    };
                    let size_end = lw_i32(c, end_ptr.wrapping_add(LINK_SIZE));
                    sum = sum.wrapping_add(size_end);
                    if (ef & 1) != 0 {
                        let pa = lw_i32(c, owner_addr(owner).wrapping_add(OWNER_LEVEL));
                        if level < pa as i64 {
                            let pb = lw_i32(c, owner_addr(owner).wrapping_add(OWNER_COST));
                            cost = cost.wrapping_add(size_end.wrapping_mul(pb));
                        }
                    }
                    end_idx = lw_i32(c, end_ptr.wrapping_add(LINK_NEXT));
                    let nodes = rd32(c, this.wrapping_add(HEAP_NODES));
                    end_ptr = node_addr(nodes, end_idx);
                }
            } else {
                // The window covers at least `size`: remember it if cheaper, then drop its
                // first link and move the start forward.
                if cost < best {
                    best = cost;
                    best_idx = start;
                }
                let owner = lw_i32(c, start_ptr.wrapping_add(LINK_OWNER));
                let size_start = lw_i32(c, start_ptr.wrapping_add(LINK_SIZE));
                let flags_start = lw_i32(c, start_ptr.wrapping_add(LINK_FLAGS));
                sum = sum.wrapping_sub(size_start);
                if (flags_start & 1) != 0 {
                    let pa = lw_i32(c, owner_addr(owner).wrapping_add(OWNER_LEVEL));
                    if level < pa as i64 {
                        let pb = lw_i32(c, owner_addr(owner).wrapping_add(OWNER_COST));
                        cost = cost.wrapping_sub(size_start.wrapping_mul(pb));
                    }
                }
                start = lw_i32(c, start_ptr.wrapping_add(LINK_NEXT));
                let nodes = rd32(c, this.wrapping_add(HEAP_NODES));
                start_ptr = node_addr(nodes, start);
            }
            if end_idx < 0 {
                break;
            }
            if best > 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x0036_6ab0);
                }
                continue;
            }
            break;
        }
    }

    let sum_less = (sum as i64) < size;
    if !sum_less && cost < best {
        best_idx = start;
    }

    // Collect the used links of the chosen run (the old local freeList array) and free them.
    let mut free_list: Vec<i32> = Vec::new();
    if size > 0 {
        let nodes = rd32(c, this.wrapping_add(HEAP_NODES));
        let mut index = best_idx;
        let mut offset = (index as u32).wrapping_mul(LINK_STRIDE);
        let mut got: i32 = 0;
        loop {
            let node_ptr = offset.wrapping_add(nodes);
            let flags = lw_i32(c, node_ptr.wrapping_add(LINK_FLAGS));
            if (flags & 1) != 0 {
                free_list.push(index);
            }
            let nodes_now = rd32(c, this.wrapping_add(HEAP_NODES));
            let node_again = offset.wrapping_add(nodes_now);
            let size_word = lw_i32(c, node_again.wrapping_add(LINK_SIZE));
            index = lw_i32(c, node_again.wrapping_add(LINK_NEXT));
            got = got.wrapping_add(size_word);
            offset = (index as u32).wrapping_mul(LINK_STRIDE);
            if (got as i64) < size {
                if event_due(c) {
                    deliver_event_here(c, 0x0036_6c60);
                }
                continue;
            }
            break;
        }
    }

    if !free_list.is_empty() {
        let mut i = 0usize;
        loop {
            let block = free_list[i];
            let _ = call_full(
                c,
                VRAM_HEAP_FREE_BLOCK,
                [this_full, sx(block as u32), 0, 0, 0, 0, 0, 0],
            )?;
            i += 1;
            if i >= free_list.len() {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0036_6cb0);
            }
        }
    }
    Ok(())
}

// --- RailModifier_v04 (0x0035cfe0). ---------------------------------------------

/// `void RailModifier_v04()` (0x0035cfe0): empty leaf.
pub fn rail_modifier_v04_0035cfe0() {}

// --- SyncProcess_ReturnSelf (0x0035fdd0). ---------------------------------------

/// `void* SyncProcess_ReturnSelf(void* this)` (0x0035fdd0): return the whole incoming `this` lane.
pub fn sync_process_return_self(this: u64) -> u64 {
    this
}

// --- GameProcess_Update (0x00360720). -------------------------------------------

/// `void GameProcess_Update()` (0x00360720): empty leaf.
pub fn game_process_update_00360720() {}

// --- GameProcess_Render (0x00360730). -------------------------------------------

/// `void GameProcess_Render()` (0x00360730): empty leaf.
pub fn game_process_render_00360730() {}

// --- GameProcess_v05 (0x00360738). ----------------------------------------------

/// `void GameProcess_v05()` (0x00360738): empty leaf.
pub fn game_process_v05_00360738() {}

// --- GameProcess_IdLessEqual (0x00360740). --------------------------------------

/// `int GameProcess_IdLessEqual()` (0x00360740): always 0.
pub fn game_process_id_less_equal_00360740() -> u64 {
    0
}

// --- GameProcess_IdEquals (0x00360748). -----------------------------------------

/// `int GameProcess_IdEquals()` (0x00360748): always 0.
pub fn game_process_id_equals_00360748() -> u64 {
    0
}

// --- GameProcess_GetId (0x00360750). --------------------------------------------

/// `int GameProcess_GetId()` (0x00360750): always 0.
pub fn game_process_get_id_00360750() -> u64 {
    0
}

// --- GameProcess_v09 (0x00360758). ----------------------------------------------

/// `int GameProcess_v09()` (0x00360758): always 0.
pub fn game_process_v09_00360758() -> u64 {
    0
}

// --- GameProcess_IsType (0x00360760). -------------------------------------------

/// `int GameProcess_IsType()` (0x00360760): always 0.
pub fn game_process_is_type_00360760() -> u64 {
    0
}

// --- GameProcess_Save (0x00360778). ---------------------------------------------

/// `void GameProcess_Save()` (0x00360778): empty leaf.
pub fn game_process_save_00360778() {}

// --- GameProcess_v13 (0x00360780). ----------------------------------------------

/// `void GameProcess_v13()` (0x00360780): empty leaf.
pub fn game_process_v13_00360780() {}

// --- TypedProcess_Update (0x00360788). ------------------------------------------

/// `void TypedProcess_Update()` (0x00360788): empty leaf.
pub fn typed_process_update_00360788() {}

// --- TypedProcess_Render (0x00360790). ------------------------------------------

/// `void TypedProcess_Render()` (0x00360790): empty leaf.
pub fn typed_process_render_00360790() {}

// --- TypedProcess_v14 (0x00360798). ---------------------------------------------

/// `int TypedProcess_v14()` (0x00360798): always 1.
pub fn typed_process_v14_00360798() -> u64 {
    1
}

// --- SyncProcess_GetId (0x00360880). --------------------------------------------

/// `int SyncProcess_GetId(void* this)` (0x00360880): the sign-extended word at `this+0x14`.
pub fn sync_process_get_id_00360880(c: &mut Cpu, this_full: u64) -> u64 {
    node_sort_index(c, this_full as u32) as i32 as i64 as u64
}

// --- WorldObj_v15 (0x00360910). -------------------------------------------------

/// `int WorldObj_v15()` (0x00360910): always 1.
pub fn world_obj_v15_00360910() -> u64 {
    1
}

// --- WorldObj_v16 (0x00360918). -------------------------------------------------

/// `int WorldObj_v16()` (0x00360918): always 0.
pub fn world_obj_v16_00360918() -> u64 {
    0
}

// --- WorldObj_v11 (0x00360920). -------------------------------------------------

/// `unsigned char WorldObj_v11(void* this)` (0x00360920): the byte at `*(this+0x18)+0x78`.
pub fn world_obj_v11_00360920(c: &mut Cpu, this_full: u64) -> u64 {
    let target = node_instance(c, this_full as u32);
    c.lbu(target.wrapping_add(WORLD_OBJ_TARGET_FLAG))
}

// --- WorldObj_v17 (0x00360930). -------------------------------------------------

/// `int WorldObj_v17()` (0x00360930): always 1.
pub fn world_obj_v17_00360930() -> u64 {
    1
}

// --- WorldObj_v18 (0x00360938). -------------------------------------------------

/// `void WorldObj_v18()` (0x00360938): empty leaf.
pub fn world_obj_v18_00360938() {}

// --- WorldObj_v19 (0x00360940). -------------------------------------------------

/// `int WorldObj_v19()` (0x00360940): always 0.
pub fn world_obj_v19_00360940() -> u64 {
    0
}

// --- WorldObj_v20 (0x00360948). -------------------------------------------------

/// `int WorldObj_v20()` (0x00360948): always 0.
pub fn world_obj_v20_00360948() -> u64 {
    0
}

// --- WorldObj_v21 (0x00360950). -------------------------------------------------

/// `int WorldObj_v21()` (0x00360950): always 0.
pub fn world_obj_v21_00360950() -> u64 {
    0
}

// --- WorldObj_v22 (0x00360958). -------------------------------------------------

/// `int WorldObj_v22()` (0x00360958): always 0.
pub fn world_obj_v22_00360958() -> u64 {
    0
}

// --- WorldObj_v23 (0x00360960). -------------------------------------------------

/// `int WorldObj_v23()` (0x00360960): always 0.
pub fn world_obj_v23_00360960() -> u64 {
    0
}

// --- WorldObj_v25 (0x00360980). -------------------------------------------------

/// `void* WorldObj_v25(void* this)` (0x00360980): the sign-extended low word of `*(this+0x18) + 0x10`.
pub fn world_obj_v25_00360980(c: &mut Cpu, this_full: u64) -> u64 {
    let word = node_instance(c, this_full as u32);
    sx(word.wrapping_add(WORLD_OBJ_TARGET_OFFSET))
}

// --- WorldObj_v28 (0x003609a0). -------------------------------------------------

/// `int WorldObj_v28()` (0x003609a0): always 0.
pub fn world_obj_v28_003609a0() -> u64 {
    0
}

// --- WorldObj_GetMatrixAt (0x003609a8). -----------------------------------------

/// `int WorldObj_GetMatrixAt()` (0x003609a8): always 0 (null matrix).
pub fn world_obj_get_matrix_at_003609a8() -> u64 {
    0
}

// --- WorldObj_v30 (0x003609b0). -------------------------------------------------

/// `float WorldObj_v30(void* this)` (0x003609b0): zero in `f0`.
pub fn world_obj_v30_003609b0() -> FpuF32 {
    FpuF32::ZERO
}

// --- WorldObj_v31 (0x003609c0). -------------------------------------------------

/// `int WorldObj_v31()` (0x003609c0): always 0.
pub fn world_obj_v31_003609c0() -> u64 {
    0
}

// --- WorldObj_v32 (0x003609c8). -------------------------------------------------

/// `int WorldObj_v32()` (0x003609c8): always 0.
pub fn world_obj_v32_003609c8() -> u64 {
    0
}

// --- WorldObj_HandleEvent (0x003609d0). -----------------------------------------

/// `void WorldObj_HandleEvent()` (0x003609d0): empty leaf.
pub fn world_obj_handle_event_003609d0() {}

// --- WorldObj_v37 (0x003609d8). -------------------------------------------------

/// `void WorldObj_v37()` (0x003609d8): empty leaf.
pub fn world_obj_v37_003609d8() {}

// --- WorldObj_v38 (0x003609e0). -------------------------------------------------

/// `int WorldObj_v38()` (0x003609e0): always 0.
pub fn world_obj_v38_003609e0() -> u64 {
    0
}

// --- WorldObj_v39 (0x003609e8). -------------------------------------------------

/// `int WorldObj_v39()` (0x003609e8): always 0.
pub fn world_obj_v39_003609e8() -> u64 {
    0
}

// --- WorldObj_v40 (0x003609f0). -------------------------------------------------

/// `void WorldObj_v40()` (0x003609f0): empty leaf.
pub fn world_obj_v40_003609f0() {}

// --- WorldObj_v41 (0x003609f8). -------------------------------------------------

/// `void WorldObj_v41()` (0x003609f8): empty leaf.
pub fn world_obj_v41_003609f8() {}

// --- WorldObj_GetContactVelocity (0x00360a00). ----------------------------------

/// `void WorldObj_GetContactVelocity()` (0x00360a00): empty leaf.
pub fn world_obj_get_contact_velocity_00360a00() {}

// --- WorldObj_ApplyImpulse (0x00360a08). ----------------------------------------

/// `void WorldObj_ApplyImpulse()` (0x00360a08): empty leaf.
pub fn world_obj_apply_impulse_00360a08() {}

// --- WorldObj_v46 (0x00360a20). -------------------------------------------------

/// `int WorldObj_v46()` (0x00360a20): always 0.
pub fn world_obj_v46_00360a20() -> u64 {
    0
}

// --- DeadNode_KillRestorable (0x00360a50). --------------------------------------

/// `void DeadNode_KillRestorable()` (0x00360a50): empty leaf.
pub fn dead_node_kill_restorable_00360a50() {}

// --- DeadNode_Kill (0x00360a58). ------------------------------------------------

/// `void DeadNode_Kill()` (0x00360a58): empty leaf.
pub fn dead_node_kill_00360a58() {}

// --- DeadNode_HandleEvent (0x00360a60). -----------------------------------------

/// `void DeadNode_HandleEvent()` (0x00360a60): empty leaf.
pub fn dead_node_handle_event_00360a60() {}

// --- DeadFade_HandleEvent (0x00360a68). -----------------------------------------

/// `void DeadFade_HandleEvent()` (0x00360a68): empty leaf.
pub fn dead_fade_handle_event_00360a68() {}

// --- Hide_KillRestorable (0x00360a98). ------------------------------------------

/// `void Hide_KillRestorable()` (0x00360a98): empty leaf.
pub fn hide_kill_restorable_00360a98() {}

// --- Hide_Kill (0x00360aa0). ----------------------------------------------------

/// `void Hide_Kill()` (0x00360aa0): empty leaf.
pub fn hide_kill_00360aa0() {}

// --- Hide_HandleEvent (0x00360aa8). ---------------------------------------------

/// `void Hide_HandleEvent()` (0x00360aa8): empty leaf.
pub fn hide_handle_event_00360aa8() {}

// --- Hide_v40 (0x00360ab0). -----------------------------------------------------

/// `void Hide_v40()` (0x00360ab0): empty leaf.
pub fn hide_v40_00360ab0() {}

// --- RestoreNode_KillRestorable (0x00360ae0). -----------------------------------

/// `void RestoreNode_KillRestorable()` (0x00360ae0): empty leaf.
pub fn restore_node_kill_restorable_00360ae0() {}

// --- RestoreNode_HandleEvent (0x00360ae8). --------------------------------------

/// `void RestoreNode_HandleEvent()` (0x00360ae8): empty leaf.
pub fn restore_node_handle_event_00360ae8() {}

// --- TransformModifier_Update (0x00360b30). -------------------------------------

/// `void TransformModifier_Update()` (0x00360b30): empty leaf.
pub fn transform_modifier_update_00360b30() {}

// --- TransformModifier_UpdateTransform (0x00360b38). ----------------------------

/// `void TransformModifier_UpdateTransform()` (0x00360b38): empty leaf.
pub fn transform_modifier_update_transform_00360b38() {}

// --- TransformModifier_PostUpdate (0x00360b40). ---------------------------------

/// `void TransformModifier_PostUpdate()` (0x00360b40): empty leaf.
pub fn transform_modifier_post_update_00360b40() {}

// --- TransformModifier_IsTransformFinished (0x00360b50). ------------------------

/// `int TransformModifier_IsTransformFinished()` (0x00360b50): always 0.
pub fn transform_modifier_is_transform_finished_00360b50() -> u64 {
    0
}

// --- TransformModifier_ClearTransformFinished (0x00360b58). ---------------------

/// `void TransformModifier_ClearTransformFinished()` (0x00360b58): empty leaf.
pub fn transform_modifier_clear_transform_finished_00360b58() {}

// --- TransformModifier_v08 (0x00360b60). ----------------------------------------

/// `int TransformModifier_v08()` (0x00360b60): always 1.
pub fn transform_modifier_v08_00360b60() -> u64 {
    1
}

// --- TransformModifier_v09 (0x00360b68). ----------------------------------------

/// `int TransformModifier_v09()` (0x00360b68): always 1.
pub fn transform_modifier_v09_00360b68() -> u64 {
    1
}

// --- TransformModifier_v10 (0x00360b70). ----------------------------------------

/// `void TransformModifier_v10()` (0x00360b70): empty leaf.
pub fn transform_modifier_v10_00360b70() {}

// --- TransformModifier_Render (0x00360b78). -------------------------------------

/// `void TransformModifier_Render()` (0x00360b78): empty leaf.
pub fn transform_modifier_render_00360b78() {}

// --- TransformModifier_SetTransformBounds (0x00360b88). -------------------------

/// `void TransformModifier_SetTransformBounds()` (0x00360b88): empty leaf.
pub fn transform_modifier_set_transform_bounds_00360b88() {}

// --- TransformModifier_GetTransformRadius (0x00360b90). -------------------------

/// `float TransformModifier_GetTransformRadius(void* this)` (0x00360b90): zero in `f0`.
pub fn transform_modifier_get_transform_radius_00360b90() -> FpuF32 {
    FpuF32::ZERO
}

// --- TransformModifier_SetTransformRadius (0x00360ba0). -------------------------

/// `void TransformModifier_SetTransformRadius()` (0x00360ba0): empty leaf.
pub fn transform_modifier_set_transform_radius_00360ba0() {}

// --- TransformModifier_v16 (0x00360ba8). ----------------------------------------

/// `int TransformModifier_v16()` (0x00360ba8): always 0.
pub fn transform_modifier_v16_00360ba8() -> u64 {
    0
}

// --- TransformModifier_HasTransformChanged (0x00360bb0). ------------------------

/// `int TransformModifier_HasTransformChanged()` (0x00360bb0): always 0.
pub fn transform_modifier_has_transform_changed_00360bb0() -> u64 {
    0
}

// --- TransformModifier_v19 (0x00360bc0). ----------------------------------------

/// `int TransformModifier_v19()` (0x00360bc0): always 0.
pub fn transform_modifier_v19_00360bc0() -> u64 {
    0
}

// --- TransformModifier_v20 (0x00360bc8). ----------------------------------------

/// `int TransformModifier_v20()` (0x00360bc8): always 0.
pub fn transform_modifier_v20_00360bc8() -> u64 {
    0
}

// --- TransformModifier_v21 (0x00360bd0). ----------------------------------------

/// `int TransformModifier_v21()` (0x00360bd0): always 0.
pub fn transform_modifier_v21_00360bd0() -> u64 {
    0
}

// --- TransformModifier_v22 (0x00360bd8). ----------------------------------------

/// `void TransformModifier_v22()` (0x00360bd8): empty leaf.
pub fn transform_modifier_v22_00360bd8() {}

// --- TransformModifier_v23 (0x00360be0). ----------------------------------------

/// `int TransformModifier_v23()` (0x00360be0): always 0.
pub fn transform_modifier_v23_00360be0() -> u64 {
    0
}

// --- TransformModifier_v24 (0x00360be8). ----------------------------------------

/// `void TransformModifier_v24()` (0x00360be8): empty leaf.
pub fn transform_modifier_v24_00360be8() {}

// --- TransformModifier_v25 (0x00360bf0). ----------------------------------------

/// `int TransformModifier_v25()` (0x00360bf0): always 0.
pub fn transform_modifier_v25_00360bf0() -> u64 {
    0
}

// --- TransformModifier_GetType (0x00360bf8). ------------------------------------

/// `int TransformModifier_GetType()` (0x00360bf8): type 0.
pub fn transform_modifier_get_type_00360bf8() -> u64 {
    0
}

// --- TransformModifier_Save (0x00360c00). ---------------------------------------

/// `void TransformModifier_Save()` (0x00360c00): empty leaf.
pub fn transform_modifier_save_00360c00() {}

// --- BoostModifier_BaseV02 (0x00360c58). ----------------------------------------

/// `void BoostModifier_BaseV02()` (0x00360c58): empty leaf.
pub fn boost_modifier_base_v02_00360c58() {}

// --- BoostModifier_BaseV04 (0x00360c68). ----------------------------------------

/// `int BoostModifier_BaseV04(void* this)` (0x00360c68): the sign-extended word at `this`.
pub fn boost_modifier_base_v04_00360c68(c: &mut Cpu, this_full: u64) -> u64 {
    c.lw((this_full as u32).wrapping_add(BOOST_MODIFIER_KIND))
}

// --- BoostModifier_BaseGetType (0x00360c70). ------------------------------------

/// `int BoostModifier_BaseGetType()` (0x00360c70): type 0.
pub fn boost_modifier_base_get_type_00360c70() -> u64 {
    0
}

// --- ModifierListNode_GetType (0x00360ce8). -------------------------------------

/// `int ModifierListNode_GetType()` (0x00360ce8): type 1.
pub fn modifier_list_node_get_type_00360ce8() -> u64 {
    1
}

// --- ModifierListNode_OnTransfer (0x00360cf0). ----------------------------------

/// `void ModifierListNode_OnTransfer()` (0x00360cf0): empty leaf.
pub fn modifier_list_node_on_transfer_00360cf0() {}

// --- ModifierListNode_Save (0x00360cf8). ----------------------------------------

/// `void ModifierListNode_Save()` (0x00360cf8): empty leaf.
pub fn modifier_list_node_save_00360cf8() {}

// --- ParticleModifier_BaseUpdate (0x00360d00). ----------------------------------

/// `void ParticleModifier_BaseUpdate()` (0x00360d00): empty leaf.
pub fn particle_modifier_base_update_00360d00() {}

// --- ParticleModifier_BaseRender (0x00360d08). ----------------------------------

/// `void ParticleModifier_BaseRender()` (0x00360d08): empty leaf.
pub fn particle_modifier_base_render_00360d08() {}

// --- ParticleModifier_GetType (0x00360d20). -------------------------------------

/// `int ParticleModifier_GetType()` (0x00360d20): type 1.
pub fn particle_modifier_get_type_00360d20() -> u64 {
    1
}

// --- DynamicParticleModifier_GetType (0x00360d28). ------------------------------

/// `int DynamicParticleModifier_GetType()` (0x00360d28): type 2.
pub fn dynamic_particle_modifier_get_type_00360d28() -> u64 {
    2
}

// --- HaloModifier_GetType (0x00360d38). -----------------------------------------

/// `int HaloModifier_GetType()` (0x00360d38): type 3.
pub fn halo_modifier_get_type_00360d38() -> u64 {
    3
}

// --- RailModifierListNode_v02 (0x00360d90). -------------------------------------

/// `void RailModifierListNode_v02()` (0x00360d90): empty leaf.
pub fn rail_modifier_list_node_v02_00360d90() {}

// --- ModObj_v47 (0x00360dc8). ---------------------------------------------------

/// `void ModObj_v47()` (0x00360dc8): empty leaf.
pub fn mod_obj_v47_00360dc8() {}

// --- ModObj_AcceptsModifiers (0x00360dd0). --------------------------------------

/// `int ModObj_AcceptsModifiers()` (0x00360dd0): always 1.
pub fn mod_obj_accepts_modifiers_00360dd0() -> u64 {
    1
}

// --- AnimObject_BaseV15 (0x00361060). -------------------------------------------

/// `int AnimObject_BaseV15()` (0x00361060): always 1.
pub fn anim_object_base_v15_00361060() -> u64 {
    1
}

// --- AnimObject_BaseV53 (0x00361080). -------------------------------------------

/// `float AnimObject_BaseV53(void* this)` (0x00361080): zero in `f0`.
pub fn anim_object_base_v53_00361080() -> FpuF32 {
    FpuF32::ZERO
}

// --- AnimObject_v19 (0x00361150). -----------------------------------------------

/// `void* AnimObject_v19(void* this)` (0x00361150): return the whole incoming `this` lane.
pub fn anim_object_v19_00361150(this: u64) -> u64 {
    this
}

// --- AnimObject_v17 (0x00361198). -----------------------------------------------

/// `int AnimObject_v17(void* this)` (0x00361198): the sign-extended `complete` word (`this+0x8`).
pub fn anim_object_v17_00361198(c: &mut Cpu, this_full: u64) -> u64 {
    read_anim_object(c, this_full as u32, |o| o.complete as i32 as i64 as u64)
}

// --- AnimTeeter_v19 (0x00361458). -----------------------------------------------

/// `void* AnimTeeter_v19(void* this)` (0x00361458): return the whole incoming `this` lane.
pub fn anim_teeter_v19_00361458(this: u64) -> u64 {
    this
}

// --- BoostModifier_GetType (0x003614b8). ----------------------------------------

/// `int BoostModifier_GetType()` (0x003614b8): type 1.
pub fn boost_modifier_get_type_003614b8() -> u64 {
    1
}

// --- Debounce_v40 (0x003614f8). -------------------------------------------------

/// `void Debounce_v40()` (0x003614f8): empty leaf.
pub fn debounce_v40_003614f8() {}

// --- Conveyor_v19 (0x00361528). -------------------------------------------------

/// `void* Conveyor_v19(void* this)` (0x00361528): the sign-extended pointer `this+0x1c`.
pub fn conveyor_v19_00361528(this_full: u64) -> u64 {
    sx((this_full as u32).wrapping_add(CONVEYOR_NODE_PTR))
}

// --- FlexBridge_v19 (0x00361558). -----------------------------------------------

/// `void* FlexBridge_v19(void* this)` (0x00361558): return the whole incoming `this` lane.
pub fn flex_bridge_v19_00361558(this: u64) -> u64 {
    this
}

// --- FlexBridge_v38 (0x00361560). -----------------------------------------------

/// `int FlexBridge_v38()` (0x00361560): always 1.
pub fn flex_bridge_v38_00361560() -> u64 {
    1
}

// --- FlexRail_v47 (0x00361578). -------------------------------------------------

/// `void FlexRail_v47()` (0x00361578): empty leaf.
pub fn flex_rail_v47_00361578() {}

// --- FlexRail_v48 (0x00361580). -------------------------------------------------

/// `void FlexRail_v48()` (0x00361580): empty leaf.
pub fn flex_rail_v48_00361580() {}

// --- FlexRail_ApplyImpulse (0x00361588). ----------------------------------------

/// `void FlexRail_ApplyImpulse()` (0x00361588): empty leaf.
pub fn flex_rail_apply_impulse_00361588() {}

// --- FlexRail_GetContactVelocity (0x00361590). ----------------------------------

/// `void FlexRail_GetContactVelocity()` (0x00361590): empty leaf.
pub fn flex_rail_get_contact_velocity_00361590() {}

// --- FlexRail_v49 (0x00361598). -------------------------------------------------

/// `int FlexRail_v49()` (0x00361598): always 0.
pub fn flex_rail_v49_00361598() -> u64 {
    0
}

// --- FlexRail_v46 (0x003615a0). -------------------------------------------------

/// `int FlexRail_v46()` (0x003615a0): always 1.
pub fn flex_rail_v46_003615a0() -> u64 {
    1
}

// --- Floating_v19 (0x00361768). -------------------------------------------------

/// `void* Floating_v19(void* this)` (0x00361768): the sign-extended pointer `this+0x2c`.
pub fn floating_v19_00361768(this_full: u64) -> u64 {
    sx((this_full as u32).wrapping_add(FLOATING_NODE_PTR))
}

// --- PositionModifier_Update (0x003618f8). --------------------------------------

/// `void PositionModifier_Update()` (0x003618f8): empty leaf.
pub fn position_modifier_update_003618f8() {}

// --- PositionModifier_HasTransformChanged (0x00361900). -------------------------

/// `int PositionModifier_HasTransformChanged(void* this)` (0x00361900): the sign-extended word at `this+0x44`.
pub fn position_modifier_has_transform_changed_00361900(c: &mut Cpu, this_full: u64) -> u64 {
    sx(c.read_object(this_full as u32, |m: &PositionModifier| m.changed))
}

// --- PositionModifier_GetType (0x00361908). -------------------------------------

/// `int PositionModifier_GetType()` (0x00361908): type 3.
pub fn position_modifier_get_type_00361908() -> u64 {
    3
}

// --- PositionModifier_GetTransformRadius (0x00361930). --------------------------

/// `float PositionModifier_GetTransformRadius(void* this)` (0x00361930): the float at `this+0x40`.
pub fn position_modifier_get_transform_radius_00361930(c: &mut Cpu, this_full: u64) -> FpuF32 {
    let radius = |m: &PositionModifier| m.radius.to_bits();
    FpuF32(c.read_object(this_full as u32, radius))
}

// --- PositionModifier_SetTransformRadius (0x00361938). --------------------------

/// `void PositionModifier_SetTransformRadius(void* this, float radius)` (0x00361938): store `radius` at `this+0x40`.
pub fn position_modifier_set_transform_radius_00361938(
    c: &mut Cpu,
    this_full: u64,
    radius: FpuF32,
) {
    c.with_view(this_full as u32, |m: &mut PositionModifier| {
        m.radius = radius.to_f32()
    });
}

// --- ParentModifier_Update (0x003619b8). ----------------------------------------

/// `int ParentModifier_Update(void* this)` (0x003619b8): store 1 at `this+0x44` and return 1.
pub fn parent_modifier_update_003619b8(c: &mut Cpu, this_full: u64) -> u64 {
    c.object::<PositionModifier>(this_full as u32).changed = 1;
    1
}

// --- ParentModifier_v16 (0x003619c8). -------------------------------------------

/// `int ParentModifier_v16(void* this)` (0x003619c8): the sign-extended word at `this+0x90`.
pub fn parent_modifier_v16_003619c8(c: &mut Cpu, this_full: u64) -> u64 {
    sx(c.read_object(ParentPart::of(this_full as u32), |m: &ParentPart| m.node))
}

// --- ParentModifier_GetType (0x003619d0). ---------------------------------------

/// `int ParentModifier_GetType()` (0x003619d0): type 4.
pub fn parent_modifier_get_type_003619d0() -> u64 {
    4
}

// --- MagnetModifier_HasTransformChanged (0x00361a10). ---------------------------

/// `bool MagnetModifier_HasTransformChanged(void* this)` (0x00361a10): whether the word at `this+0x50` is non-zero.
pub fn magnet_modifier_has_transform_changed_00361a10(c: &mut Cpu, this_full: u64) -> u64 {
    let changed = |m: &MagnetModifier| m.changed;
    (c.read_object(this_full as u32, changed) != 0) as u64
}

// --- MagnetModifier_GetTransformRadius (0x00361a48). ----------------------------

/// `float MagnetModifier_GetTransformRadius(void* this)` (0x00361a48): the float at `this+0x40`.
pub fn magnet_modifier_get_transform_radius_00361a48(c: &mut Cpu, this_full: u64) -> FpuF32 {
    let radius = |m: &MagnetModifier| m.radius.to_bits();
    FpuF32(c.read_object(this_full as u32, radius))
}

// --- MagnetModifier_SetTransformRadius (0x00361a50). ----------------------------

/// `void MagnetModifier_SetTransformRadius()` (0x00361a50): empty leaf.
pub fn magnet_modifier_set_transform_radius_00361a50() {}

// --- MagnetModifier_GetType (0x00361a58). ---------------------------------------

/// `int MagnetModifier_GetType()` (0x00361a58): type 6.
pub fn magnet_modifier_get_type_00361a58() -> u64 {
    6
}

// --- AvaSplineModifier_GetTransformRadius (0x00361af8). -------------------------

/// `float AvaSplineModifier_GetTransformRadius(void* this)` (0x00361af8): the float at `this+0x30`.
pub fn ava_spline_modifier_get_transform_radius_00361af8(c: &mut Cpu, this_full: u64) -> FpuF32 {
    let radius = |m: &AvaSplineModifier| m.radius.to_bits();
    FpuF32(c.read_object(this_full as u32, radius))
}

// --- AvaSplineModifier_SetTransformRadius (0x00361b00). -------------------------

/// `void AvaSplineModifier_SetTransformRadius(void* this, float radius)` (0x00361b00): store `radius` at `this+0x30`.
pub fn ava_spline_modifier_set_transform_radius_00361b00(
    c: &mut Cpu,
    this_full: u64,
    radius: FpuF32,
) {
    c.with_view(this_full as u32, |m: &mut AvaSplineModifier| {
        m.radius = radius.to_f32()
    });
}

// --- AvaSplineModifier_GetType (0x00361b08). ------------------------------------

/// `int AvaSplineModifier_GetType()` (0x00361b08): type 7.
pub fn ava_spline_modifier_get_type_00361b08() -> u64 {
    7
}

// --- AvaSplineModifier_GetMatrix (0x00361b10). ----------------------------------

/// `void* AvaSplineModifier_GetMatrix(void* this)` (0x00361b10): the sign-extended pointer `this+0x40`.
pub fn ava_spline_modifier_get_matrix_00361b10(this_full: u64) -> u64 {
    sx((this_full as u32).wrapping_add(AVA_SPLINE_MATRIX))
}

// --- SplineModifier_IsTransformFinished (0x00361b48). ---------------------------

/// `int SplineModifier_IsTransformFinished(void* this)` (0x00361b48): the sign-extended word at `this+0x50`.
pub fn spline_modifier_is_transform_finished_00361b48(c: &mut Cpu, this_full: u64) -> u64 {
    c.lw((this_full as u32).wrapping_add(SPLINE_MODIFIER_FINISHED))
}

// --- SplineModifier_ClearTransformFinished (0x00361b50). ------------------------

/// `void SplineModifier_ClearTransformFinished(void* this)` (0x00361b50): clear the word at `this+0x50`.
pub fn spline_modifier_clear_transform_finished_00361b50(c: &mut Cpu, this_full: u64) {
    wr32(
        c,
        (this_full as u32).wrapping_add(SPLINE_MODIFIER_FINISHED),
        0,
    );
}

// --- SplineModifier_GetTransformRadius (0x00361b78). ----------------------------

/// `float SplineModifier_GetTransformRadius(void* this)` (0x00361b78): the float at `this+0x4c`.
pub fn spline_modifier_get_transform_radius_00361b78(c: &mut Cpu, this_full: u64) -> FpuF32 {
    FpuF32(rd32(
        c,
        (this_full as u32).wrapping_add(SPLINE_MODIFIER_TRANSFORM_RADIUS),
    ))
}

// --- SplineModifier_SetTransformRadius (0x00361b80). ----------------------------

/// `void SplineModifier_SetTransformRadius(void* this, float radius)` (0x00361b80): store `radius` at `this+0x4c`.
pub fn spline_modifier_set_transform_radius_00361b80(c: &mut Cpu, this_full: u64, radius: FpuF32) {
    wr32(
        c,
        (this_full as u32).wrapping_add(SPLINE_MODIFIER_TRANSFORM_RADIUS),
        radius.0,
    );
}

// --- SplineModifier_HasTransformChanged (0x00361b88). ---------------------------

/// `int SplineModifier_HasTransformChanged(void* this)` (0x00361b88): the sign-extended word at `this+0x58`.
pub fn spline_modifier_has_transform_changed_00361b88(c: &mut Cpu, this_full: u64) -> u64 {
    c.lw((this_full as u32).wrapping_add(SPLINE_MODIFIER_CHANGED))
}

// --- SplineModifier_GetType (0x00361bd8). ---------------------------------------

/// `int SplineModifier_GetType()` (0x00361bd8): type 1.
pub fn spline_modifier_get_type_00361bd8() -> u64 {
    1
}

// --- MultiSplineModifier_GetTransformRadius (0x00361c10). -----------------------

/// `float MultiSplineModifier_GetTransformRadius(void* this)` (0x00361c10): the float at `this+0x18`.
pub fn multi_spline_modifier_get_transform_radius_00361c10(c: &mut Cpu, this_full: u64) -> FpuF32 {
    FpuF32(c.read_object(this_full as u32, |m: &MultiSplineModifier| {
        m.radius.to_bits()
    }))
}

// --- MultiSplineModifier_SetTransformRadius (0x00361c18). -----------------------

/// `void MultiSplineModifier_SetTransformRadius(void* this, float radius)` (0x00361c18): store `radius` at `this+0x18`.
pub fn multi_spline_modifier_set_transform_radius_00361c18(
    c: &mut Cpu,
    this_full: u64,
    radius: FpuF32,
) {
    c.with_view(this_full as u32, |m: &mut MultiSplineModifier| {
        m.radius = f32::from_bits(radius.0);
    });
}

// --- MultiSplineModifier_GetType (0x00361c70). ----------------------------------

/// `int MultiSplineModifier_GetType()` (0x00361c70): type 2.
pub fn multi_spline_modifier_get_type_00361c70() -> u64 {
    2
}

// --- RollerModifier_v08 (0x00361ca8). -------------------------------------------

/// `int RollerModifier_v08()` (0x00361ca8): always 0.
pub fn roller_modifier_v08_00361ca8() -> u64 {
    0
}

// --- RollerModifier_v09 (0x00361cf8). -------------------------------------------

/// `int RollerModifier_v09()` (0x00361cf8): always 0.
pub fn roller_modifier_v09_00361cf8() -> u64 {
    0
}

// --- RollerModifier_GetTransformRadius (0x00361d20). ----------------------------

/// `float RollerModifier_GetTransformRadius(void* this)` (0x00361d20): the float at `this+0x24`.
pub fn roller_modifier_get_transform_radius_00361d20(c: &mut Cpu, this_full: u64) -> FpuF32 {
    FpuF32(rd32(
        c,
        (this_full as u32).wrapping_add(ROLLER_MODIFIER_TRANSFORM_RADIUS),
    ))
}

// --- RollerModifier_SetTransformRadius (0x00361d28). ----------------------------

/// `void RollerModifier_SetTransformRadius(void* this, float radius)` (0x00361d28): store `radius` at `this+0x24`.
pub fn roller_modifier_set_transform_radius_00361d28(c: &mut Cpu, this_full: u64, radius: FpuF32) {
    wr32(
        c,
        (this_full as u32).wrapping_add(ROLLER_MODIFIER_TRANSFORM_RADIUS),
        radius.0,
    );
}

// --- RollerModifier_GetType (0x00361d40). ---------------------------------------

/// `int RollerModifier_GetType()` (0x00361d40): type 5.
pub fn roller_modifier_get_type_00361d40() -> u64 {
    5
}

// --- AnimCombo_v19 (0x00361d88). ------------------------------------------------

/// `void* AnimCombo_v19(void* this)` (0x00361d88): return the whole incoming `this` lane.
pub fn anim_combo_v19_00361d88(this: u64) -> u64 {
    this
}

// --- AnimDelta_v19 (0x00361e08). ------------------------------------------------

/// `void* AnimDelta_v19(void* this)` (0x00361e08): return the whole incoming `this` lane.
pub fn anim_delta_v19_00361e08(this: u64) -> u64 {
    this
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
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

fn done_f0(c: &mut Cpu, ra: u64, v: FpuF32) {
    set_fret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_vram_heap_evict_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_evict_range(
        c,
        arg64(c, 0),
        arg64(c, 1) as i64,
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4) as i64,
    );
    done_void(c, ra, r);
}

fn a_rail_modifier_v04_0035cfe0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    rail_modifier_v04_0035cfe0();
    done_void(c, ra, Ok(()));
}

fn a_sync_process_return_self(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = sync_process_return_self(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_game_process_update_00360720(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_process_update_00360720();
    done_void(c, ra, Ok(()));
}

fn a_game_process_render_00360730(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_process_render_00360730();
    done_void(c, ra, Ok(()));
}

fn a_game_process_v05_00360738(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_process_v05_00360738();
    done_void(c, ra, Ok(()));
}

fn a_game_process_id_less_equal_00360740(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_process_id_less_equal_00360740();
    done_u64(c, ra, Ok(v));
}

fn a_game_process_id_equals_00360748(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_process_id_equals_00360748();
    done_u64(c, ra, Ok(v));
}

fn a_game_process_get_id_00360750(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_process_get_id_00360750();
    done_u64(c, ra, Ok(v));
}

fn a_game_process_v09_00360758(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_process_v09_00360758();
    done_u64(c, ra, Ok(v));
}

fn a_game_process_is_type_00360760(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_process_is_type_00360760();
    done_u64(c, ra, Ok(v));
}

fn a_game_process_save_00360778(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_process_save_00360778();
    done_void(c, ra, Ok(()));
}

fn a_game_process_v13_00360780(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_process_v13_00360780();
    done_void(c, ra, Ok(()));
}

fn a_typed_process_update_00360788(c: &mut Cpu) {
    let ra = c.g[RA][0];
    typed_process_update_00360788();
    done_void(c, ra, Ok(()));
}

fn a_typed_process_render_00360790(c: &mut Cpu) {
    let ra = c.g[RA][0];
    typed_process_render_00360790();
    done_void(c, ra, Ok(()));
}

fn a_typed_process_v14_00360798(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = typed_process_v14_00360798();
    done_u64(c, ra, Ok(v));
}

fn a_sync_process_get_id_00360880(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = sync_process_get_id_00360880(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v15_00360910(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v15_00360910();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v16_00360918(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v16_00360918();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v11_00360920(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v11_00360920(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v17_00360930(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v17_00360930();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v18_00360938(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_v18_00360938();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_v19_00360940(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v19_00360940();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v20_00360948(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v20_00360948();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v21_00360950(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v21_00360950();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v22_00360958(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v22_00360958();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v23_00360960(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v23_00360960();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v25_00360980(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v25_00360980(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v28_003609a0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v28_003609a0();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_get_matrix_at_003609a8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_get_matrix_at_003609a8();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v30_003609b0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v30_003609b0();
    done_f0(c, ra, v);
}

fn a_world_obj_v31_003609c0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v31_003609c0();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v32_003609c8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v32_003609c8();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_handle_event_003609d0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_handle_event_003609d0();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_v37_003609d8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_v37_003609d8();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_v38_003609e0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v38_003609e0();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v39_003609e8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v39_003609e8();
    done_u64(c, ra, Ok(v));
}

fn a_world_obj_v40_003609f0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_v40_003609f0();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_v41_003609f8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_v41_003609f8();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_get_contact_velocity_00360a00(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_get_contact_velocity_00360a00();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_apply_impulse_00360a08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    world_obj_apply_impulse_00360a08();
    done_void(c, ra, Ok(()));
}

fn a_world_obj_v46_00360a20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = world_obj_v46_00360a20();
    done_u64(c, ra, Ok(v));
}

fn a_dead_node_kill_restorable_00360a50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    dead_node_kill_restorable_00360a50();
    done_void(c, ra, Ok(()));
}

fn a_dead_node_kill_00360a58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    dead_node_kill_00360a58();
    done_void(c, ra, Ok(()));
}

fn a_dead_node_handle_event_00360a60(c: &mut Cpu) {
    let ra = c.g[RA][0];
    dead_node_handle_event_00360a60();
    done_void(c, ra, Ok(()));
}

fn a_dead_fade_handle_event_00360a68(c: &mut Cpu) {
    let ra = c.g[RA][0];
    dead_fade_handle_event_00360a68();
    done_void(c, ra, Ok(()));
}

fn a_hide_kill_restorable_00360a98(c: &mut Cpu) {
    let ra = c.g[RA][0];
    hide_kill_restorable_00360a98();
    done_void(c, ra, Ok(()));
}

fn a_hide_kill_00360aa0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    hide_kill_00360aa0();
    done_void(c, ra, Ok(()));
}

fn a_hide_handle_event_00360aa8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    hide_handle_event_00360aa8();
    done_void(c, ra, Ok(()));
}

fn a_hide_v40_00360ab0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    hide_v40_00360ab0();
    done_void(c, ra, Ok(()));
}

fn a_restore_node_kill_restorable_00360ae0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    restore_node_kill_restorable_00360ae0();
    done_void(c, ra, Ok(()));
}

fn a_restore_node_handle_event_00360ae8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    restore_node_handle_event_00360ae8();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_update_00360b30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_update_00360b30();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_update_transform_00360b38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_update_transform_00360b38();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_post_update_00360b40(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_post_update_00360b40();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_is_transform_finished_00360b50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_is_transform_finished_00360b50();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_clear_transform_finished_00360b58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_clear_transform_finished_00360b58();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_v08_00360b60(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v08_00360b60();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v09_00360b68(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v09_00360b68();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v10_00360b70(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_v10_00360b70();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_render_00360b78(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_render_00360b78();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_set_transform_bounds_00360b88(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_set_transform_bounds_00360b88();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_get_transform_radius_00360b90(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_get_transform_radius_00360b90();
    done_f0(c, ra, v);
}

fn a_transform_modifier_set_transform_radius_00360ba0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_set_transform_radius_00360ba0();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_v16_00360ba8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v16_00360ba8();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_has_transform_changed_00360bb0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_has_transform_changed_00360bb0();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v19_00360bc0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v19_00360bc0();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v20_00360bc8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v20_00360bc8();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v21_00360bd0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v21_00360bd0();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v22_00360bd8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_v22_00360bd8();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_v23_00360be0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v23_00360be0();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_v24_00360be8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_v24_00360be8();
    done_void(c, ra, Ok(()));
}

fn a_transform_modifier_v25_00360bf0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_v25_00360bf0();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_get_type_00360bf8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = transform_modifier_get_type_00360bf8();
    done_u64(c, ra, Ok(v));
}

fn a_transform_modifier_save_00360c00(c: &mut Cpu) {
    let ra = c.g[RA][0];
    transform_modifier_save_00360c00();
    done_void(c, ra, Ok(()));
}

fn a_boost_modifier_base_v02_00360c58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    boost_modifier_base_v02_00360c58();
    done_void(c, ra, Ok(()));
}

fn a_boost_modifier_base_v04_00360c68(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = boost_modifier_base_v04_00360c68(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_boost_modifier_base_get_type_00360c70(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = boost_modifier_base_get_type_00360c70();
    done_u64(c, ra, Ok(v));
}

fn a_modifier_list_node_get_type_00360ce8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = modifier_list_node_get_type_00360ce8();
    done_u64(c, ra, Ok(v));
}

fn a_modifier_list_node_on_transfer_00360cf0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    modifier_list_node_on_transfer_00360cf0();
    done_void(c, ra, Ok(()));
}

fn a_modifier_list_node_save_00360cf8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    modifier_list_node_save_00360cf8();
    done_void(c, ra, Ok(()));
}

fn a_particle_modifier_base_update_00360d00(c: &mut Cpu) {
    let ra = c.g[RA][0];
    particle_modifier_base_update_00360d00();
    done_void(c, ra, Ok(()));
}

fn a_particle_modifier_base_render_00360d08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    particle_modifier_base_render_00360d08();
    done_void(c, ra, Ok(()));
}

fn a_particle_modifier_get_type_00360d20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = particle_modifier_get_type_00360d20();
    done_u64(c, ra, Ok(v));
}

fn a_dynamic_particle_modifier_get_type_00360d28(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = dynamic_particle_modifier_get_type_00360d28();
    done_u64(c, ra, Ok(v));
}

fn a_halo_modifier_get_type_00360d38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = halo_modifier_get_type_00360d38();
    done_u64(c, ra, Ok(v));
}

fn a_rail_modifier_list_node_v02_00360d90(c: &mut Cpu) {
    let ra = c.g[RA][0];
    rail_modifier_list_node_v02_00360d90();
    done_void(c, ra, Ok(()));
}

fn a_mod_obj_v47_00360dc8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    mod_obj_v47_00360dc8();
    done_void(c, ra, Ok(()));
}

fn a_mod_obj_accepts_modifiers_00360dd0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = mod_obj_accepts_modifiers_00360dd0();
    done_u64(c, ra, Ok(v));
}

fn a_anim_object_base_v15_00361060(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_base_v15_00361060();
    done_u64(c, ra, Ok(v));
}

fn a_anim_object_base_v53_00361080(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_base_v53_00361080();
    done_f0(c, ra, v);
}

fn a_anim_object_v19_00361150(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_v19_00361150(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_anim_object_v17_00361198(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_v17_00361198(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_anim_teeter_v19_00361458(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_teeter_v19_00361458(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_boost_modifier_get_type_003614b8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = boost_modifier_get_type_003614b8();
    done_u64(c, ra, Ok(v));
}

fn a_debounce_v40_003614f8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    debounce_v40_003614f8();
    done_void(c, ra, Ok(()));
}

fn a_conveyor_v19_00361528(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = conveyor_v19_00361528(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_flex_bridge_v19_00361558(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_bridge_v19_00361558(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_flex_bridge_v38_00361560(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_bridge_v38_00361560();
    done_u64(c, ra, Ok(v));
}

fn a_flex_rail_v47_00361578(c: &mut Cpu) {
    let ra = c.g[RA][0];
    flex_rail_v47_00361578();
    done_void(c, ra, Ok(()));
}

fn a_flex_rail_v48_00361580(c: &mut Cpu) {
    let ra = c.g[RA][0];
    flex_rail_v48_00361580();
    done_void(c, ra, Ok(()));
}

fn a_flex_rail_apply_impulse_00361588(c: &mut Cpu) {
    let ra = c.g[RA][0];
    flex_rail_apply_impulse_00361588();
    done_void(c, ra, Ok(()));
}

fn a_flex_rail_get_contact_velocity_00361590(c: &mut Cpu) {
    let ra = c.g[RA][0];
    flex_rail_get_contact_velocity_00361590();
    done_void(c, ra, Ok(()));
}

fn a_flex_rail_v49_00361598(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_rail_v49_00361598();
    done_u64(c, ra, Ok(v));
}

fn a_flex_rail_v46_003615a0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_rail_v46_003615a0();
    done_u64(c, ra, Ok(v));
}

fn a_floating_v19_00361768(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = floating_v19_00361768(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_position_modifier_update_003618f8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    position_modifier_update_003618f8();
    done_void(c, ra, Ok(()));
}

fn a_position_modifier_has_transform_changed_00361900(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = position_modifier_has_transform_changed_00361900(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_position_modifier_get_type_00361908(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = position_modifier_get_type_00361908();
    done_u64(c, ra, Ok(v));
}

fn a_position_modifier_get_transform_radius_00361930(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = position_modifier_get_transform_radius_00361930(c, arg64(c, 0));
    done_f0(c, ra, v);
}

fn a_position_modifier_set_transform_radius_00361938(c: &mut Cpu) {
    let ra = c.g[RA][0];
    position_modifier_set_transform_radius_00361938(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_parent_modifier_update_003619b8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = parent_modifier_update_003619b8(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_parent_modifier_v16_003619c8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = parent_modifier_v16_003619c8(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_parent_modifier_get_type_003619d0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = parent_modifier_get_type_003619d0();
    done_u64(c, ra, Ok(v));
}

fn a_magnet_modifier_has_transform_changed_00361a10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = magnet_modifier_has_transform_changed_00361a10(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_magnet_modifier_get_transform_radius_00361a48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = magnet_modifier_get_transform_radius_00361a48(c, arg64(c, 0));
    done_f0(c, ra, v);
}

fn a_magnet_modifier_set_transform_radius_00361a50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    magnet_modifier_set_transform_radius_00361a50();
    done_void(c, ra, Ok(()));
}

fn a_magnet_modifier_get_type_00361a58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = magnet_modifier_get_type_00361a58();
    done_u64(c, ra, Ok(v));
}

fn a_ava_spline_modifier_get_transform_radius_00361af8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ava_spline_modifier_get_transform_radius_00361af8(c, arg64(c, 0));
    done_f0(c, ra, v);
}

fn a_ava_spline_modifier_set_transform_radius_00361b00(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ava_spline_modifier_set_transform_radius_00361b00(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_ava_spline_modifier_get_type_00361b08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ava_spline_modifier_get_type_00361b08();
    done_u64(c, ra, Ok(v));
}

fn a_ava_spline_modifier_get_matrix_00361b10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ava_spline_modifier_get_matrix_00361b10(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_spline_modifier_is_transform_finished_00361b48(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = spline_modifier_is_transform_finished_00361b48(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_spline_modifier_clear_transform_finished_00361b50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    spline_modifier_clear_transform_finished_00361b50(c, arg64(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_spline_modifier_get_transform_radius_00361b78(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = spline_modifier_get_transform_radius_00361b78(c, arg64(c, 0));
    done_f0(c, ra, v);
}

fn a_spline_modifier_set_transform_radius_00361b80(c: &mut Cpu) {
    let ra = c.g[RA][0];
    spline_modifier_set_transform_radius_00361b80(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_spline_modifier_has_transform_changed_00361b88(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = spline_modifier_has_transform_changed_00361b88(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_spline_modifier_get_type_00361bd8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = spline_modifier_get_type_00361bd8();
    done_u64(c, ra, Ok(v));
}

fn a_multi_spline_modifier_get_transform_radius_00361c10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = multi_spline_modifier_get_transform_radius_00361c10(c, arg64(c, 0));
    done_f0(c, ra, v);
}

fn a_multi_spline_modifier_set_transform_radius_00361c18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    multi_spline_modifier_set_transform_radius_00361c18(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_multi_spline_modifier_get_type_00361c70(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = multi_spline_modifier_get_type_00361c70();
    done_u64(c, ra, Ok(v));
}

fn a_roller_modifier_v08_00361ca8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = roller_modifier_v08_00361ca8();
    done_u64(c, ra, Ok(v));
}

fn a_roller_modifier_v09_00361cf8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = roller_modifier_v09_00361cf8();
    done_u64(c, ra, Ok(v));
}

fn a_roller_modifier_get_transform_radius_00361d20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = roller_modifier_get_transform_radius_00361d20(c, arg64(c, 0));
    done_f0(c, ra, v);
}

fn a_roller_modifier_set_transform_radius_00361d28(c: &mut Cpu) {
    let ra = c.g[RA][0];
    roller_modifier_set_transform_radius_00361d28(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_roller_modifier_get_type_00361d40(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = roller_modifier_get_type_00361d40();
    done_u64(c, ra, Ok(v));
}

fn a_anim_combo_v19_00361d88(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_combo_v19_00361d88(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_anim_delta_v19_00361e08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_delta_v19_00361e08(arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_69f0, a_vram_heap_evict_range, "VramHeap_EvictRange"),
    (
        0x0035_cfe0,
        a_rail_modifier_v04_0035cfe0,
        "RailModifier_v04",
    ),
    (
        0x0035_fdd0,
        a_sync_process_return_self,
        "SyncProcess_ReturnSelf",
    ),
    (
        0x0036_0720,
        a_game_process_update_00360720,
        "GameProcess_Update",
    ),
    (
        0x0036_0730,
        a_game_process_render_00360730,
        "GameProcess_Render",
    ),
    (0x0036_0738, a_game_process_v05_00360738, "GameProcess_v05"),
    (
        0x0036_0740,
        a_game_process_id_less_equal_00360740,
        "GameProcess_IdLessEqual",
    ),
    (
        0x0036_0748,
        a_game_process_id_equals_00360748,
        "GameProcess_IdEquals",
    ),
    (
        0x0036_0750,
        a_game_process_get_id_00360750,
        "GameProcess_GetId",
    ),
    (0x0036_0758, a_game_process_v09_00360758, "GameProcess_v09"),
    (
        0x0036_0760,
        a_game_process_is_type_00360760,
        "GameProcess_IsType",
    ),
    (
        0x0036_0778,
        a_game_process_save_00360778,
        "GameProcess_Save",
    ),
    (0x0036_0780, a_game_process_v13_00360780, "GameProcess_v13"),
    (
        0x0036_0788,
        a_typed_process_update_00360788,
        "TypedProcess_Update",
    ),
    (
        0x0036_0790,
        a_typed_process_render_00360790,
        "TypedProcess_Render",
    ),
    (
        0x0036_0798,
        a_typed_process_v14_00360798,
        "TypedProcess_v14",
    ),
    (
        0x0036_0880,
        a_sync_process_get_id_00360880,
        "SyncProcess_GetId",
    ),
    (0x0036_0910, a_world_obj_v15_00360910, "WorldObj_v15"),
    (0x0036_0918, a_world_obj_v16_00360918, "WorldObj_v16"),
    (0x0036_0920, a_world_obj_v11_00360920, "WorldObj_v11"),
    (0x0036_0930, a_world_obj_v17_00360930, "WorldObj_v17"),
    (0x0036_0938, a_world_obj_v18_00360938, "WorldObj_v18"),
    (0x0036_0940, a_world_obj_v19_00360940, "WorldObj_v19"),
    (0x0036_0948, a_world_obj_v20_00360948, "WorldObj_v20"),
    (0x0036_0950, a_world_obj_v21_00360950, "WorldObj_v21"),
    (0x0036_0958, a_world_obj_v22_00360958, "WorldObj_v22"),
    (0x0036_0960, a_world_obj_v23_00360960, "WorldObj_v23"),
    (0x0036_0980, a_world_obj_v25_00360980, "WorldObj_v25"),
    (0x0036_09a0, a_world_obj_v28_003609a0, "WorldObj_v28"),
    (
        0x0036_09a8,
        a_world_obj_get_matrix_at_003609a8,
        "WorldObj_GetMatrixAt",
    ),
    (0x0036_09b0, a_world_obj_v30_003609b0, "WorldObj_v30"),
    (0x0036_09c0, a_world_obj_v31_003609c0, "WorldObj_v31"),
    (0x0036_09c8, a_world_obj_v32_003609c8, "WorldObj_v32"),
    (
        0x0036_09d0,
        a_world_obj_handle_event_003609d0,
        "WorldObj_HandleEvent",
    ),
    (0x0036_09d8, a_world_obj_v37_003609d8, "WorldObj_v37"),
    (0x0036_09e0, a_world_obj_v38_003609e0, "WorldObj_v38"),
    (0x0036_09e8, a_world_obj_v39_003609e8, "WorldObj_v39"),
    (0x0036_09f0, a_world_obj_v40_003609f0, "WorldObj_v40"),
    (0x0036_09f8, a_world_obj_v41_003609f8, "WorldObj_v41"),
    (
        0x0036_0a00,
        a_world_obj_get_contact_velocity_00360a00,
        "WorldObj_GetContactVelocity",
    ),
    (
        0x0036_0a08,
        a_world_obj_apply_impulse_00360a08,
        "WorldObj_ApplyImpulse",
    ),
    (0x0036_0a20, a_world_obj_v46_00360a20, "WorldObj_v46"),
    (
        0x0036_0a50,
        a_dead_node_kill_restorable_00360a50,
        "DeadNode_KillRestorable",
    ),
    (0x0036_0a58, a_dead_node_kill_00360a58, "DeadNode_Kill"),
    (
        0x0036_0a60,
        a_dead_node_handle_event_00360a60,
        "DeadNode_HandleEvent",
    ),
    (
        0x0036_0a68,
        a_dead_fade_handle_event_00360a68,
        "DeadFade_HandleEvent",
    ),
    (
        0x0036_0a98,
        a_hide_kill_restorable_00360a98,
        "Hide_KillRestorable",
    ),
    (0x0036_0aa0, a_hide_kill_00360aa0, "Hide_Kill"),
    (
        0x0036_0aa8,
        a_hide_handle_event_00360aa8,
        "Hide_HandleEvent",
    ),
    (0x0036_0ab0, a_hide_v40_00360ab0, "Hide_v40"),
    (
        0x0036_0ae0,
        a_restore_node_kill_restorable_00360ae0,
        "RestoreNode_KillRestorable",
    ),
    (
        0x0036_0ae8,
        a_restore_node_handle_event_00360ae8,
        "RestoreNode_HandleEvent",
    ),
    (
        0x0036_0b30,
        a_transform_modifier_update_00360b30,
        "TransformModifier_Update",
    ),
    (
        0x0036_0b38,
        a_transform_modifier_update_transform_00360b38,
        "TransformModifier_UpdateTransform",
    ),
    (
        0x0036_0b40,
        a_transform_modifier_post_update_00360b40,
        "TransformModifier_PostUpdate",
    ),
    (
        0x0036_0b50,
        a_transform_modifier_is_transform_finished_00360b50,
        "TransformModifier_IsTransformFinished",
    ),
    (
        0x0036_0b58,
        a_transform_modifier_clear_transform_finished_00360b58,
        "TransformModifier_ClearTransformFinished",
    ),
    (
        0x0036_0b60,
        a_transform_modifier_v08_00360b60,
        "TransformModifier_v08",
    ),
    (
        0x0036_0b68,
        a_transform_modifier_v09_00360b68,
        "TransformModifier_v09",
    ),
    (
        0x0036_0b70,
        a_transform_modifier_v10_00360b70,
        "TransformModifier_v10",
    ),
    (
        0x0036_0b78,
        a_transform_modifier_render_00360b78,
        "TransformModifier_Render",
    ),
    (
        0x0036_0b88,
        a_transform_modifier_set_transform_bounds_00360b88,
        "TransformModifier_SetTransformBounds",
    ),
    (
        0x0036_0b90,
        a_transform_modifier_get_transform_radius_00360b90,
        "TransformModifier_GetTransformRadius",
    ),
    (
        0x0036_0ba0,
        a_transform_modifier_set_transform_radius_00360ba0,
        "TransformModifier_SetTransformRadius",
    ),
    (
        0x0036_0ba8,
        a_transform_modifier_v16_00360ba8,
        "TransformModifier_v16",
    ),
    (
        0x0036_0bb0,
        a_transform_modifier_has_transform_changed_00360bb0,
        "TransformModifier_HasTransformChanged",
    ),
    (
        0x0036_0bc0,
        a_transform_modifier_v19_00360bc0,
        "TransformModifier_v19",
    ),
    (
        0x0036_0bc8,
        a_transform_modifier_v20_00360bc8,
        "TransformModifier_v20",
    ),
    (
        0x0036_0bd0,
        a_transform_modifier_v21_00360bd0,
        "TransformModifier_v21",
    ),
    (
        0x0036_0bd8,
        a_transform_modifier_v22_00360bd8,
        "TransformModifier_v22",
    ),
    (
        0x0036_0be0,
        a_transform_modifier_v23_00360be0,
        "TransformModifier_v23",
    ),
    (
        0x0036_0be8,
        a_transform_modifier_v24_00360be8,
        "TransformModifier_v24",
    ),
    (
        0x0036_0bf0,
        a_transform_modifier_v25_00360bf0,
        "TransformModifier_v25",
    ),
    (
        0x0036_0bf8,
        a_transform_modifier_get_type_00360bf8,
        "TransformModifier_GetType",
    ),
    (
        0x0036_0c00,
        a_transform_modifier_save_00360c00,
        "TransformModifier_Save",
    ),
    (
        0x0036_0c58,
        a_boost_modifier_base_v02_00360c58,
        "BoostModifier_BaseV02",
    ),
    (
        0x0036_0c68,
        a_boost_modifier_base_v04_00360c68,
        "BoostModifier_BaseV04",
    ),
    (
        0x0036_0c70,
        a_boost_modifier_base_get_type_00360c70,
        "BoostModifier_BaseGetType",
    ),
    (
        0x0036_0ce8,
        a_modifier_list_node_get_type_00360ce8,
        "ModifierListNode_GetType",
    ),
    (
        0x0036_0cf0,
        a_modifier_list_node_on_transfer_00360cf0,
        "ModifierListNode_OnTransfer",
    ),
    (
        0x0036_0cf8,
        a_modifier_list_node_save_00360cf8,
        "ModifierListNode_Save",
    ),
    (
        0x0036_0d00,
        a_particle_modifier_base_update_00360d00,
        "ParticleModifier_BaseUpdate",
    ),
    (
        0x0036_0d08,
        a_particle_modifier_base_render_00360d08,
        "ParticleModifier_BaseRender",
    ),
    (
        0x0036_0d20,
        a_particle_modifier_get_type_00360d20,
        "ParticleModifier_GetType",
    ),
    (
        0x0036_0d28,
        a_dynamic_particle_modifier_get_type_00360d28,
        "DynamicParticleModifier_GetType",
    ),
    (
        0x0036_0d38,
        a_halo_modifier_get_type_00360d38,
        "HaloModifier_GetType",
    ),
    (
        0x0036_0d90,
        a_rail_modifier_list_node_v02_00360d90,
        "RailModifierListNode_v02",
    ),
    (0x0036_0dc8, a_mod_obj_v47_00360dc8, "ModObj_v47"),
    (
        0x0036_0dd0,
        a_mod_obj_accepts_modifiers_00360dd0,
        "ModObj_AcceptsModifiers",
    ),
    (
        0x0036_1060,
        a_anim_object_base_v15_00361060,
        "AnimObject_BaseV15",
    ),
    (
        0x0036_1080,
        a_anim_object_base_v53_00361080,
        "AnimObject_BaseV53",
    ),
    (0x0036_1150, a_anim_object_v19_00361150, "AnimObject_v19"),
    (0x0036_1198, a_anim_object_v17_00361198, "AnimObject_v17"),
    (0x0036_1458, a_anim_teeter_v19_00361458, "AnimTeeter_v19"),
    (
        0x0036_14b8,
        a_boost_modifier_get_type_003614b8,
        "BoostModifier_GetType",
    ),
    (0x0036_14f8, a_debounce_v40_003614f8, "Debounce_v40"),
    (0x0036_1528, a_conveyor_v19_00361528, "Conveyor_v19"),
    (0x0036_1558, a_flex_bridge_v19_00361558, "FlexBridge_v19"),
    (0x0036_1560, a_flex_bridge_v38_00361560, "FlexBridge_v38"),
    (0x0036_1578, a_flex_rail_v47_00361578, "FlexRail_v47"),
    (0x0036_1580, a_flex_rail_v48_00361580, "FlexRail_v48"),
    (
        0x0036_1588,
        a_flex_rail_apply_impulse_00361588,
        "FlexRail_ApplyImpulse",
    ),
    (
        0x0036_1590,
        a_flex_rail_get_contact_velocity_00361590,
        "FlexRail_GetContactVelocity",
    ),
    (0x0036_1598, a_flex_rail_v49_00361598, "FlexRail_v49"),
    (0x0036_15a0, a_flex_rail_v46_003615a0, "FlexRail_v46"),
    (0x0036_1768, a_floating_v19_00361768, "Floating_v19"),
    (
        0x0036_18f8,
        a_position_modifier_update_003618f8,
        "PositionModifier_Update",
    ),
    (
        0x0036_1900,
        a_position_modifier_has_transform_changed_00361900,
        "PositionModifier_HasTransformChanged",
    ),
    (
        0x0036_1908,
        a_position_modifier_get_type_00361908,
        "PositionModifier_GetType",
    ),
    (
        0x0036_1930,
        a_position_modifier_get_transform_radius_00361930,
        "PositionModifier_GetTransformRadius",
    ),
    (
        0x0036_1938,
        a_position_modifier_set_transform_radius_00361938,
        "PositionModifier_SetTransformRadius",
    ),
    (
        0x0036_19b8,
        a_parent_modifier_update_003619b8,
        "ParentModifier_Update",
    ),
    (
        0x0036_19c8,
        a_parent_modifier_v16_003619c8,
        "ParentModifier_v16",
    ),
    (
        0x0036_19d0,
        a_parent_modifier_get_type_003619d0,
        "ParentModifier_GetType",
    ),
    (
        0x0036_1a10,
        a_magnet_modifier_has_transform_changed_00361a10,
        "MagnetModifier_HasTransformChanged",
    ),
    (
        0x0036_1a48,
        a_magnet_modifier_get_transform_radius_00361a48,
        "MagnetModifier_GetTransformRadius",
    ),
    (
        0x0036_1a50,
        a_magnet_modifier_set_transform_radius_00361a50,
        "MagnetModifier_SetTransformRadius",
    ),
    (
        0x0036_1a58,
        a_magnet_modifier_get_type_00361a58,
        "MagnetModifier_GetType",
    ),
    (
        0x0036_1af8,
        a_ava_spline_modifier_get_transform_radius_00361af8,
        "AvaSplineModifier_GetTransformRadius",
    ),
    (
        0x0036_1b00,
        a_ava_spline_modifier_set_transform_radius_00361b00,
        "AvaSplineModifier_SetTransformRadius",
    ),
    (
        0x0036_1b08,
        a_ava_spline_modifier_get_type_00361b08,
        "AvaSplineModifier_GetType",
    ),
    (
        0x0036_1b10,
        a_ava_spline_modifier_get_matrix_00361b10,
        "AvaSplineModifier_GetMatrix",
    ),
    (
        0x0036_1b48,
        a_spline_modifier_is_transform_finished_00361b48,
        "SplineModifier_IsTransformFinished",
    ),
    (
        0x0036_1b50,
        a_spline_modifier_clear_transform_finished_00361b50,
        "SplineModifier_ClearTransformFinished",
    ),
    (
        0x0036_1b78,
        a_spline_modifier_get_transform_radius_00361b78,
        "SplineModifier_GetTransformRadius",
    ),
    (
        0x0036_1b80,
        a_spline_modifier_set_transform_radius_00361b80,
        "SplineModifier_SetTransformRadius",
    ),
    (
        0x0036_1b88,
        a_spline_modifier_has_transform_changed_00361b88,
        "SplineModifier_HasTransformChanged",
    ),
    (
        0x0036_1bd8,
        a_spline_modifier_get_type_00361bd8,
        "SplineModifier_GetType",
    ),
    (
        0x0036_1c10,
        a_multi_spline_modifier_get_transform_radius_00361c10,
        "MultiSplineModifier_GetTransformRadius",
    ),
    (
        0x0036_1c18,
        a_multi_spline_modifier_set_transform_radius_00361c18,
        "MultiSplineModifier_SetTransformRadius",
    ),
    (
        0x0036_1c70,
        a_multi_spline_modifier_get_type_00361c70,
        "MultiSplineModifier_GetType",
    ),
    (
        0x0036_1ca8,
        a_roller_modifier_v08_00361ca8,
        "RollerModifier_v08",
    ),
    (
        0x0036_1cf8,
        a_roller_modifier_v09_00361cf8,
        "RollerModifier_v09",
    ),
    (
        0x0036_1d20,
        a_roller_modifier_get_transform_radius_00361d20,
        "RollerModifier_GetTransformRadius",
    ),
    (
        0x0036_1d28,
        a_roller_modifier_set_transform_radius_00361d28,
        "RollerModifier_SetTransformRadius",
    ),
    (
        0x0036_1d40,
        a_roller_modifier_get_type_00361d40,
        "RollerModifier_GetType",
    ),
    (0x0036_1d88, a_anim_combo_v19_00361d88, "AnimCombo_v19"),
    (0x0036_1e08, a_anim_delta_v19_00361e08, "AnimDelta_v19"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `railmodifier_14`).
    const GATE: u32 = DATA + 0x2e00;
    const MAGIC: u32 = 0x5e22_0031;

    // Fixture range: DATA + 0x28_0000 .. DATA + 0x29_0000.
    const F: u32 = DATA + 0x28_0000;
    const RESULT: u32 = F + 0x00;
    const CFG: u32 = F + 0x20;
    const CFG_UNWIND_FREE_BLOCK: u32 = 0x00;
    const CFG_FREE_CALLS: u32 = 0x10;
    const FAKE_LOG: u32 = F + 0x8000;
    const SELF: u32 = F + 0x100;
    const PTRBUF: u32 = F + 0x1200;
    const HEAP: u32 = F + 0x2000;
    const NODES: u32 = F + 0x4000;

    const ENTRY_VRAM: u32 = 0x0036_69f0;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(RESULT + 8, 0);
        for i in 0..(0x40u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write32(GATE, MAGIC);
        r
    }

    #[derive(Clone, Copy)]
    enum Kind {
        None,
        Load,
        Store,
        FloatLoad,
        Magnet,
        WorldObjV11,
    }

    fn setup_leaf(c: &mut Cpu, seed: u32, entry: u32, kind: Kind, off: u32) {
        let mut r = prepare(c, seed, entry);
        match kind {
            Kind::None => {
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
            }
            Kind::Load => {
                fill(c, &mut r, SELF, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            }
            Kind::Store => {
                fill(c, &mut r, SELF, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
            }
            Kind::FloatLoad => {
                fill(c, &mut r, SELF, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[0] = r.edge_f32();
            }
            Kind::Magnet => {
                fill(c, &mut r, SELF, 0x200 / 4);
                let word = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(SELF.wrapping_add(off), word);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            }
            Kind::WorldObjV11 => {
                fill(c, &mut r, SELF, 0x200 / 4);
                fill(c, &mut r, PTRBUF, 0x200 / 4);
                c.bus.write32(SELF.wrapping_add(WORLD_OBJ_TARGET), PTRBUF);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            }
        }
    }

    // --- Gated fake callee. -------------------------------------------------------------------

    fn fake_free_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_block),
                ssx3_ee::s12::f_003663d8__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_FREE_CALLS);
        c.bus.write32(CFG + CFG_FREE_CALLS, n + 1);
        if n < 64 {
            let at = FAKE_LOG + 16 * n;
            c.bus.write64(at, c.g[A0][0]);
            c.bus.write64(at + 8, c.g[A1][0]);
        }
        if c.bus.read32(CFG + CFG_UNWIND_FREE_BLOCK) != 0 {
            c.pc = 0xdead_0000;
        } else {
            let ra = c.g[RA][0] as u32;
            c.pc = ra;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003663D8),
                fake_free_block,
                prev_cell(fake_free_block),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_v0_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT + 8, f);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT + 8, f);
            }
        };
    }

    macro_rules! leaf_case {
        ($test:ident, $old:ident, $new:ident, $oldf:path, $adm:ident, $entry:expr, $kind:ident, $off:expr, $pair:ident $(, $live:ident $($of:ident)?)?) => {
            $pair!($old, $new, $oldf, $adm);
            #[test]
            fn $test() {
                const ENTRY: u32 = $entry;
                fakes::boundary_mapped(
                    $old,
                    $new,
                    24,
                    &|c, seed| {
                        setup_leaf(c, seed, ENTRY, Kind::$kind, $off);
                        $(if seed % 2 == 1 {
                            crate::difftest::adopt_stale::<$live>(c, $($live::$of)?(SELF));
                        })?
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    fn old_vram_heap_evict_range(c: &mut Cpu) {
        ssx3_ee::s12::f_003669f0__generated(c);
    }

    fn new_vram_heap_evict_range(c: &mut Cpu) {
        a_vram_heap_evict_range(c);
    }

    /// `VramHeap_EvictRange` (0x0036_69f0): leaves and chain links cover a negative head,
    /// used/free and locked flags, owners equal to skipA/skipB, a run reaching `size` at the
    /// exact/over/under totals, cost updates on both sides of the level threshold, the
    /// reset-on-locked/skipped branch, the no-candidate path (`bestIdx = -1` reads the guard
    /// link at `nodes - 0x1c`), and the free-list loop with both returning and unwinding
    /// `VramHeap_FreeBlock` calls (gated fake).
    #[test]
    fn vram_heap_evict_range_boundary() {
        fakes::boundary_mapped(
            old_vram_heap_evict_range,
            new_vram_heap_evict_range,
            320,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_VRAM);
                arm(c);
                let n = 1 + (seed % 8) as u32;
                let skip_a = (seed % 8) as u32;
                let skip_b = ((seed / 3) % 8) as u32;
                c.bus.write32(HEAP + HEAP_NODES, NODES);
                // Guard link at index -1 (used by the collection loop when no run was found).
                c.bus.write32(NODES - 0x1c, 0);
                c.bus.write32(NODES - 0x18, 0x7fff_ffff);
                c.bus.write32(NODES - 0x14, 0);
                c.bus.write32(NODES - 0x0c, u32::MAX);
                let mut total: u32 = 0;
                for i in 0..n {
                    let nd = NODES + 0x1c * i;
                    let pat = ((seed / 5) as u32 + i) % 4;
                    let high = if seed % 3 == 0 { r.next_u32() & !3 } else { 0 };
                    let flags = (high & !3) | pat;
                    c.bus.write32(nd, flags);
                    let size = 0x40 * (1 + (r.next_u32() % 4));
                    total += size;
                    c.bus.write32(nd + 4, size);
                    let owner = match r.next_u32() % 5 {
                        0 => skip_a,
                        1 => skip_b,
                        2 => r.next_u32() % 8,
                        3 => (i + seed) % 8,
                        _ => r.next_u32() % 8,
                    };
                    c.bus.write32(nd + 8, owner);
                    c.bus
                        .write32(nd + 0x10, if i + 1 < n { i + 1 } else { u32::MAX });
                }
                let head = match (seed / 7) % 10 {
                    0 => u32::MAX,
                    1 => 0x8000_0000,
                    2..=4 => r.next_u32() % n,
                    _ => 0,
                };
                c.bus.write32(HEAP + HEAP_HEAD, head);
                for i in 0..8u32 {
                    let pa = (r.next_u32() % 9) as u32;
                    let pb = r.next_u32() % 50;
                    c.bus.write32(VRAM_OWNER_TABLE + 8 * i, pa);
                    c.bus.write32(VRAM_OWNER_TABLE + 8 * i + 4, pb);
                }
                let mut size: i64 = match (seed / 11) % 7 {
                    0 => 0,
                    1 => 1,
                    2 => total as i64,
                    3 => (total as i64) + 0x40,
                    4 => (total as i64) / 2,
                    5 => -1,
                    _ => 0x40 * (1 + (seed % 8) as i64),
                };
                if seed % 17 <= 1 {
                    // Deterministic two-link used chain: seed class 0 unwinds on its single
                    // free call; class 1 makes two returning free calls.
                    c.bus.write32(NODES, 1);
                    c.bus.write32(NODES + 4, 0x40);
                    c.bus.write32(NODES + 8, 0);
                    c.bus.write32(NODES + 0x10, 1);
                    c.bus.write32(NODES + 0x1c, 1);
                    c.bus.write32(NODES + 0x20, 0x40);
                    c.bus.write32(NODES + 0x24, 0);
                    c.bus.write32(NODES + 0x2c, u32::MAX);
                    c.bus.write32(HEAP + HEAP_HEAD, 0);
                    size = if seed % 17 == 0 { 0x40 } else { 0x80 };
                }
                c.bus
                    .write32(CFG + CFG_UNWIND_FREE_BLOCK, (seed % 17 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
                c.g[A1][0] = size as u64;
                let skip_hi = if seed % 6 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
                c.g[A2][0] = if seed % 17 <= 1 {
                    5
                } else {
                    skip_hi | skip_a as u64
                };
                c.g[A3][0] = if seed % 17 <= 1 {
                    6
                } else {
                    (if seed % 5 == 0 { 0x7fff_ffff } else { skip_b }) as u64
                };
                c.g[T0][0] = (r.next_u32() % 9) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    leaf_case!(
        rail_modifier_v04_0035cfe0_boundary,
        old_rail_modifier_v04_0035cfe0,
        new_rail_modifier_v04_0035cfe0,
        ssx3_ee::s11::f_0035cfe0__generated,
        a_rail_modifier_v04_0035cfe0,
        0x0035cfe0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        sync_process_return_self_boundary,
        old_sync_process_return_self,
        new_sync_process_return_self,
        ssx3_ee::s12::f_0035fdd0__generated,
        a_sync_process_return_self,
        0x0035fdd0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        game_process_update_00360720_boundary,
        old_game_process_update_00360720,
        new_game_process_update_00360720,
        ssx3_ee::s12::f_00360720__generated,
        a_game_process_update_00360720,
        0x00360720,
        None,
        0,
        pair_void
    );
    leaf_case!(
        game_process_render_00360730_boundary,
        old_game_process_render_00360730,
        new_game_process_render_00360730,
        ssx3_ee::s12::f_00360730__generated,
        a_game_process_render_00360730,
        0x00360730,
        None,
        0,
        pair_void
    );
    leaf_case!(
        game_process_v05_00360738_boundary,
        old_game_process_v05_00360738,
        new_game_process_v05_00360738,
        ssx3_ee::s12::f_00360738__generated,
        a_game_process_v05_00360738,
        0x00360738,
        None,
        0,
        pair_void
    );
    leaf_case!(
        game_process_id_less_equal_00360740_boundary,
        old_game_process_id_less_equal_00360740,
        new_game_process_id_less_equal_00360740,
        ssx3_ee::s12::f_00360740__generated,
        a_game_process_id_less_equal_00360740,
        0x00360740,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        game_process_id_equals_00360748_boundary,
        old_game_process_id_equals_00360748,
        new_game_process_id_equals_00360748,
        ssx3_ee::s12::f_00360748__generated,
        a_game_process_id_equals_00360748,
        0x00360748,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        game_process_get_id_00360750_boundary,
        old_game_process_get_id_00360750,
        new_game_process_get_id_00360750,
        ssx3_ee::s12::f_00360750__generated,
        a_game_process_get_id_00360750,
        0x00360750,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        game_process_v09_00360758_boundary,
        old_game_process_v09_00360758,
        new_game_process_v09_00360758,
        ssx3_ee::s12::f_00360758__generated,
        a_game_process_v09_00360758,
        0x00360758,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        game_process_is_type_00360760_boundary,
        old_game_process_is_type_00360760,
        new_game_process_is_type_00360760,
        ssx3_ee::s12::f_00360760__generated,
        a_game_process_is_type_00360760,
        0x00360760,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        game_process_save_00360778_boundary,
        old_game_process_save_00360778,
        new_game_process_save_00360778,
        ssx3_ee::s12::f_00360778__generated,
        a_game_process_save_00360778,
        0x00360778,
        None,
        0,
        pair_void
    );
    leaf_case!(
        game_process_v13_00360780_boundary,
        old_game_process_v13_00360780,
        new_game_process_v13_00360780,
        ssx3_ee::s12::f_00360780__generated,
        a_game_process_v13_00360780,
        0x00360780,
        None,
        0,
        pair_void
    );
    leaf_case!(
        typed_process_update_00360788_boundary,
        old_typed_process_update_00360788,
        new_typed_process_update_00360788,
        ssx3_ee::s12::f_00360788__generated,
        a_typed_process_update_00360788,
        0x00360788,
        None,
        0,
        pair_void
    );
    leaf_case!(
        typed_process_render_00360790_boundary,
        old_typed_process_render_00360790,
        new_typed_process_render_00360790,
        ssx3_ee::s12::f_00360790__generated,
        a_typed_process_render_00360790,
        0x00360790,
        None,
        0,
        pair_void
    );
    leaf_case!(
        typed_process_v14_00360798_boundary,
        old_typed_process_v14_00360798,
        new_typed_process_v14_00360798,
        ssx3_ee::s12::f_00360798__generated,
        a_typed_process_v14_00360798,
        0x00360798,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        sync_process_get_id_00360880_boundary,
        old_sync_process_get_id_00360880,
        new_sync_process_get_id_00360880,
        ssx3_ee::s12::f_00360880__generated,
        a_sync_process_get_id_00360880,
        0x00360880,
        Load,
        20,
        pair_u64
    );
    leaf_case!(
        world_obj_v15_00360910_boundary,
        old_world_obj_v15_00360910,
        new_world_obj_v15_00360910,
        ssx3_ee::s12::f_00360910__generated,
        a_world_obj_v15_00360910,
        0x00360910,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v16_00360918_boundary,
        old_world_obj_v16_00360918,
        new_world_obj_v16_00360918,
        ssx3_ee::s12::f_00360918__generated,
        a_world_obj_v16_00360918,
        0x00360918,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v11_00360920_boundary,
        old_world_obj_v11_00360920,
        new_world_obj_v11_00360920,
        ssx3_ee::s12::f_00360920__generated,
        a_world_obj_v11_00360920,
        0x00360920,
        WorldObjV11,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v17_00360930_boundary,
        old_world_obj_v17_00360930,
        new_world_obj_v17_00360930,
        ssx3_ee::s12::f_00360930__generated,
        a_world_obj_v17_00360930,
        0x00360930,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v18_00360938_boundary,
        old_world_obj_v18_00360938,
        new_world_obj_v18_00360938,
        ssx3_ee::s12::f_00360938__generated,
        a_world_obj_v18_00360938,
        0x00360938,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_v19_00360940_boundary,
        old_world_obj_v19_00360940,
        new_world_obj_v19_00360940,
        ssx3_ee::s12::f_00360940__generated,
        a_world_obj_v19_00360940,
        0x00360940,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v20_00360948_boundary,
        old_world_obj_v20_00360948,
        new_world_obj_v20_00360948,
        ssx3_ee::s12::f_00360948__generated,
        a_world_obj_v20_00360948,
        0x00360948,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v21_00360950_boundary,
        old_world_obj_v21_00360950,
        new_world_obj_v21_00360950,
        ssx3_ee::s12::f_00360950__generated,
        a_world_obj_v21_00360950,
        0x00360950,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v22_00360958_boundary,
        old_world_obj_v22_00360958,
        new_world_obj_v22_00360958,
        ssx3_ee::s12::f_00360958__generated,
        a_world_obj_v22_00360958,
        0x00360958,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v23_00360960_boundary,
        old_world_obj_v23_00360960,
        new_world_obj_v23_00360960,
        ssx3_ee::s12::f_00360960__generated,
        a_world_obj_v23_00360960,
        0x00360960,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v25_00360980_boundary,
        old_world_obj_v25_00360980,
        new_world_obj_v25_00360980,
        ssx3_ee::s12::f_00360980__generated,
        a_world_obj_v25_00360980,
        0x00360980,
        Load,
        24,
        pair_u64
    );
    leaf_case!(
        world_obj_v28_003609a0_boundary,
        old_world_obj_v28_003609a0,
        new_world_obj_v28_003609a0,
        ssx3_ee::s12::f_003609a0__generated,
        a_world_obj_v28_003609a0,
        0x003609a0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_get_matrix_at_003609a8_boundary,
        old_world_obj_get_matrix_at_003609a8,
        new_world_obj_get_matrix_at_003609a8,
        ssx3_ee::s12::f_003609a8__generated,
        a_world_obj_get_matrix_at_003609a8,
        0x003609a8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v30_003609b0_boundary,
        old_world_obj_v30_003609b0,
        new_world_obj_v30_003609b0,
        ssx3_ee::s12::f_003609b0__generated,
        a_world_obj_v30_003609b0,
        0x003609b0,
        None,
        0,
        pair_v0_f0
    );
    leaf_case!(
        world_obj_v31_003609c0_boundary,
        old_world_obj_v31_003609c0,
        new_world_obj_v31_003609c0,
        ssx3_ee::s12::f_003609c0__generated,
        a_world_obj_v31_003609c0,
        0x003609c0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v32_003609c8_boundary,
        old_world_obj_v32_003609c8,
        new_world_obj_v32_003609c8,
        ssx3_ee::s12::f_003609c8__generated,
        a_world_obj_v32_003609c8,
        0x003609c8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_handle_event_003609d0_boundary,
        old_world_obj_handle_event_003609d0,
        new_world_obj_handle_event_003609d0,
        ssx3_ee::s12::f_003609d0__generated,
        a_world_obj_handle_event_003609d0,
        0x003609d0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_v37_003609d8_boundary,
        old_world_obj_v37_003609d8,
        new_world_obj_v37_003609d8,
        ssx3_ee::s12::f_003609d8__generated,
        a_world_obj_v37_003609d8,
        0x003609d8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_v38_003609e0_boundary,
        old_world_obj_v38_003609e0,
        new_world_obj_v38_003609e0,
        ssx3_ee::s12::f_003609e0__generated,
        a_world_obj_v38_003609e0,
        0x003609e0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v39_003609e8_boundary,
        old_world_obj_v39_003609e8,
        new_world_obj_v39_003609e8,
        ssx3_ee::s12::f_003609e8__generated,
        a_world_obj_v39_003609e8,
        0x003609e8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        world_obj_v40_003609f0_boundary,
        old_world_obj_v40_003609f0,
        new_world_obj_v40_003609f0,
        ssx3_ee::s12::f_003609f0__generated,
        a_world_obj_v40_003609f0,
        0x003609f0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_v41_003609f8_boundary,
        old_world_obj_v41_003609f8,
        new_world_obj_v41_003609f8,
        ssx3_ee::s12::f_003609f8__generated,
        a_world_obj_v41_003609f8,
        0x003609f8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_get_contact_velocity_00360a00_boundary,
        old_world_obj_get_contact_velocity_00360a00,
        new_world_obj_get_contact_velocity_00360a00,
        ssx3_ee::s12::f_00360a00__generated,
        a_world_obj_get_contact_velocity_00360a00,
        0x00360a00,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_apply_impulse_00360a08_boundary,
        old_world_obj_apply_impulse_00360a08,
        new_world_obj_apply_impulse_00360a08,
        ssx3_ee::s12::f_00360a08__generated,
        a_world_obj_apply_impulse_00360a08,
        0x00360a08,
        None,
        0,
        pair_void
    );
    leaf_case!(
        world_obj_v46_00360a20_boundary,
        old_world_obj_v46_00360a20,
        new_world_obj_v46_00360a20,
        ssx3_ee::s12::f_00360a20__generated,
        a_world_obj_v46_00360a20,
        0x00360a20,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        dead_node_kill_restorable_00360a50_boundary,
        old_dead_node_kill_restorable_00360a50,
        new_dead_node_kill_restorable_00360a50,
        ssx3_ee::s12::f_00360a50__generated,
        a_dead_node_kill_restorable_00360a50,
        0x00360a50,
        None,
        0,
        pair_void
    );
    leaf_case!(
        dead_node_kill_00360a58_boundary,
        old_dead_node_kill_00360a58,
        new_dead_node_kill_00360a58,
        ssx3_ee::s12::f_00360a58__generated,
        a_dead_node_kill_00360a58,
        0x00360a58,
        None,
        0,
        pair_void
    );
    leaf_case!(
        dead_node_handle_event_00360a60_boundary,
        old_dead_node_handle_event_00360a60,
        new_dead_node_handle_event_00360a60,
        ssx3_ee::s12::f_00360a60__generated,
        a_dead_node_handle_event_00360a60,
        0x00360a60,
        None,
        0,
        pair_void
    );
    leaf_case!(
        dead_fade_handle_event_00360a68_boundary,
        old_dead_fade_handle_event_00360a68,
        new_dead_fade_handle_event_00360a68,
        ssx3_ee::s12::f_00360a68__generated,
        a_dead_fade_handle_event_00360a68,
        0x00360a68,
        None,
        0,
        pair_void
    );
    leaf_case!(
        hide_kill_restorable_00360a98_boundary,
        old_hide_kill_restorable_00360a98,
        new_hide_kill_restorable_00360a98,
        ssx3_ee::s12::f_00360a98__generated,
        a_hide_kill_restorable_00360a98,
        0x00360a98,
        None,
        0,
        pair_void
    );
    leaf_case!(
        hide_kill_00360aa0_boundary,
        old_hide_kill_00360aa0,
        new_hide_kill_00360aa0,
        ssx3_ee::s12::f_00360aa0__generated,
        a_hide_kill_00360aa0,
        0x00360aa0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        hide_handle_event_00360aa8_boundary,
        old_hide_handle_event_00360aa8,
        new_hide_handle_event_00360aa8,
        ssx3_ee::s12::f_00360aa8__generated,
        a_hide_handle_event_00360aa8,
        0x00360aa8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        hide_v40_00360ab0_boundary,
        old_hide_v40_00360ab0,
        new_hide_v40_00360ab0,
        ssx3_ee::s12::f_00360ab0__generated,
        a_hide_v40_00360ab0,
        0x00360ab0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        restore_node_kill_restorable_00360ae0_boundary,
        old_restore_node_kill_restorable_00360ae0,
        new_restore_node_kill_restorable_00360ae0,
        ssx3_ee::s12::f_00360ae0__generated,
        a_restore_node_kill_restorable_00360ae0,
        0x00360ae0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        restore_node_handle_event_00360ae8_boundary,
        old_restore_node_handle_event_00360ae8,
        new_restore_node_handle_event_00360ae8,
        ssx3_ee::s12::f_00360ae8__generated,
        a_restore_node_handle_event_00360ae8,
        0x00360ae8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_update_00360b30_boundary,
        old_transform_modifier_update_00360b30,
        new_transform_modifier_update_00360b30,
        ssx3_ee::s12::f_00360b30__generated,
        a_transform_modifier_update_00360b30,
        0x00360b30,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_update_transform_00360b38_boundary,
        old_transform_modifier_update_transform_00360b38,
        new_transform_modifier_update_transform_00360b38,
        ssx3_ee::s12::f_00360b38__generated,
        a_transform_modifier_update_transform_00360b38,
        0x00360b38,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_post_update_00360b40_boundary,
        old_transform_modifier_post_update_00360b40,
        new_transform_modifier_post_update_00360b40,
        ssx3_ee::s12::f_00360b40__generated,
        a_transform_modifier_post_update_00360b40,
        0x00360b40,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_is_transform_finished_00360b50_boundary,
        old_transform_modifier_is_transform_finished_00360b50,
        new_transform_modifier_is_transform_finished_00360b50,
        ssx3_ee::s12::f_00360b50__generated,
        a_transform_modifier_is_transform_finished_00360b50,
        0x00360b50,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_clear_transform_finished_00360b58_boundary,
        old_transform_modifier_clear_transform_finished_00360b58,
        new_transform_modifier_clear_transform_finished_00360b58,
        ssx3_ee::s12::f_00360b58__generated,
        a_transform_modifier_clear_transform_finished_00360b58,
        0x00360b58,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_v08_00360b60_boundary,
        old_transform_modifier_v08_00360b60,
        new_transform_modifier_v08_00360b60,
        ssx3_ee::s12::f_00360b60__generated,
        a_transform_modifier_v08_00360b60,
        0x00360b60,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v09_00360b68_boundary,
        old_transform_modifier_v09_00360b68,
        new_transform_modifier_v09_00360b68,
        ssx3_ee::s12::f_00360b68__generated,
        a_transform_modifier_v09_00360b68,
        0x00360b68,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v10_00360b70_boundary,
        old_transform_modifier_v10_00360b70,
        new_transform_modifier_v10_00360b70,
        ssx3_ee::s12::f_00360b70__generated,
        a_transform_modifier_v10_00360b70,
        0x00360b70,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_render_00360b78_boundary,
        old_transform_modifier_render_00360b78,
        new_transform_modifier_render_00360b78,
        ssx3_ee::s12::f_00360b78__generated,
        a_transform_modifier_render_00360b78,
        0x00360b78,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_set_transform_bounds_00360b88_boundary,
        old_transform_modifier_set_transform_bounds_00360b88,
        new_transform_modifier_set_transform_bounds_00360b88,
        ssx3_ee::s12::f_00360b88__generated,
        a_transform_modifier_set_transform_bounds_00360b88,
        0x00360b88,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_get_transform_radius_00360b90_boundary,
        old_transform_modifier_get_transform_radius_00360b90,
        new_transform_modifier_get_transform_radius_00360b90,
        ssx3_ee::s12::f_00360b90__generated,
        a_transform_modifier_get_transform_radius_00360b90,
        0x00360b90,
        None,
        0,
        pair_v0_f0
    );
    leaf_case!(
        transform_modifier_set_transform_radius_00360ba0_boundary,
        old_transform_modifier_set_transform_radius_00360ba0,
        new_transform_modifier_set_transform_radius_00360ba0,
        ssx3_ee::s12::f_00360ba0__generated,
        a_transform_modifier_set_transform_radius_00360ba0,
        0x00360ba0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_v16_00360ba8_boundary,
        old_transform_modifier_v16_00360ba8,
        new_transform_modifier_v16_00360ba8,
        ssx3_ee::s12::f_00360ba8__generated,
        a_transform_modifier_v16_00360ba8,
        0x00360ba8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_has_transform_changed_00360bb0_boundary,
        old_transform_modifier_has_transform_changed_00360bb0,
        new_transform_modifier_has_transform_changed_00360bb0,
        ssx3_ee::s12::f_00360bb0__generated,
        a_transform_modifier_has_transform_changed_00360bb0,
        0x00360bb0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v19_00360bc0_boundary,
        old_transform_modifier_v19_00360bc0,
        new_transform_modifier_v19_00360bc0,
        ssx3_ee::s12::f_00360bc0__generated,
        a_transform_modifier_v19_00360bc0,
        0x00360bc0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v20_00360bc8_boundary,
        old_transform_modifier_v20_00360bc8,
        new_transform_modifier_v20_00360bc8,
        ssx3_ee::s12::f_00360bc8__generated,
        a_transform_modifier_v20_00360bc8,
        0x00360bc8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v21_00360bd0_boundary,
        old_transform_modifier_v21_00360bd0,
        new_transform_modifier_v21_00360bd0,
        ssx3_ee::s12::f_00360bd0__generated,
        a_transform_modifier_v21_00360bd0,
        0x00360bd0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v22_00360bd8_boundary,
        old_transform_modifier_v22_00360bd8,
        new_transform_modifier_v22_00360bd8,
        ssx3_ee::s12::f_00360bd8__generated,
        a_transform_modifier_v22_00360bd8,
        0x00360bd8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_v23_00360be0_boundary,
        old_transform_modifier_v23_00360be0,
        new_transform_modifier_v23_00360be0,
        ssx3_ee::s12::f_00360be0__generated,
        a_transform_modifier_v23_00360be0,
        0x00360be0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_v24_00360be8_boundary,
        old_transform_modifier_v24_00360be8,
        new_transform_modifier_v24_00360be8,
        ssx3_ee::s12::f_00360be8__generated,
        a_transform_modifier_v24_00360be8,
        0x00360be8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        transform_modifier_v25_00360bf0_boundary,
        old_transform_modifier_v25_00360bf0,
        new_transform_modifier_v25_00360bf0,
        ssx3_ee::s12::f_00360bf0__generated,
        a_transform_modifier_v25_00360bf0,
        0x00360bf0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_get_type_00360bf8_boundary,
        old_transform_modifier_get_type_00360bf8,
        new_transform_modifier_get_type_00360bf8,
        ssx3_ee::s12::f_00360bf8__generated,
        a_transform_modifier_get_type_00360bf8,
        0x00360bf8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        transform_modifier_save_00360c00_boundary,
        old_transform_modifier_save_00360c00,
        new_transform_modifier_save_00360c00,
        ssx3_ee::s12::f_00360c00__generated,
        a_transform_modifier_save_00360c00,
        0x00360c00,
        None,
        0,
        pair_void
    );
    leaf_case!(
        boost_modifier_base_v02_00360c58_boundary,
        old_boost_modifier_base_v02_00360c58,
        new_boost_modifier_base_v02_00360c58,
        ssx3_ee::s12::f_00360c58__generated,
        a_boost_modifier_base_v02_00360c58,
        0x00360c58,
        None,
        0,
        pair_void
    );
    leaf_case!(
        boost_modifier_base_v04_00360c68_boundary,
        old_boost_modifier_base_v04_00360c68,
        new_boost_modifier_base_v04_00360c68,
        ssx3_ee::s12::f_00360c68__generated,
        a_boost_modifier_base_v04_00360c68,
        0x00360c68,
        Load,
        0,
        pair_u64
    );
    leaf_case!(
        boost_modifier_base_get_type_00360c70_boundary,
        old_boost_modifier_base_get_type_00360c70,
        new_boost_modifier_base_get_type_00360c70,
        ssx3_ee::s12::f_00360c70__generated,
        a_boost_modifier_base_get_type_00360c70,
        0x00360c70,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        modifier_list_node_get_type_00360ce8_boundary,
        old_modifier_list_node_get_type_00360ce8,
        new_modifier_list_node_get_type_00360ce8,
        ssx3_ee::s12::f_00360ce8__generated,
        a_modifier_list_node_get_type_00360ce8,
        0x00360ce8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        modifier_list_node_on_transfer_00360cf0_boundary,
        old_modifier_list_node_on_transfer_00360cf0,
        new_modifier_list_node_on_transfer_00360cf0,
        ssx3_ee::s12::f_00360cf0__generated,
        a_modifier_list_node_on_transfer_00360cf0,
        0x00360cf0,
        None,
        0,
        pair_void
    );
    leaf_case!(
        modifier_list_node_save_00360cf8_boundary,
        old_modifier_list_node_save_00360cf8,
        new_modifier_list_node_save_00360cf8,
        ssx3_ee::s12::f_00360cf8__generated,
        a_modifier_list_node_save_00360cf8,
        0x00360cf8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        particle_modifier_base_update_00360d00_boundary,
        old_particle_modifier_base_update_00360d00,
        new_particle_modifier_base_update_00360d00,
        ssx3_ee::s12::f_00360d00__generated,
        a_particle_modifier_base_update_00360d00,
        0x00360d00,
        None,
        0,
        pair_void
    );
    leaf_case!(
        particle_modifier_base_render_00360d08_boundary,
        old_particle_modifier_base_render_00360d08,
        new_particle_modifier_base_render_00360d08,
        ssx3_ee::s12::f_00360d08__generated,
        a_particle_modifier_base_render_00360d08,
        0x00360d08,
        None,
        0,
        pair_void
    );
    leaf_case!(
        particle_modifier_get_type_00360d20_boundary,
        old_particle_modifier_get_type_00360d20,
        new_particle_modifier_get_type_00360d20,
        ssx3_ee::s12::f_00360d20__generated,
        a_particle_modifier_get_type_00360d20,
        0x00360d20,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        dynamic_particle_modifier_get_type_00360d28_boundary,
        old_dynamic_particle_modifier_get_type_00360d28,
        new_dynamic_particle_modifier_get_type_00360d28,
        ssx3_ee::s12::f_00360d28__generated,
        a_dynamic_particle_modifier_get_type_00360d28,
        0x00360d28,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        halo_modifier_get_type_00360d38_boundary,
        old_halo_modifier_get_type_00360d38,
        new_halo_modifier_get_type_00360d38,
        ssx3_ee::s12::f_00360d38__generated,
        a_halo_modifier_get_type_00360d38,
        0x00360d38,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        rail_modifier_list_node_v02_00360d90_boundary,
        old_rail_modifier_list_node_v02_00360d90,
        new_rail_modifier_list_node_v02_00360d90,
        ssx3_ee::s12::f_00360d90__generated,
        a_rail_modifier_list_node_v02_00360d90,
        0x00360d90,
        None,
        0,
        pair_void
    );
    leaf_case!(
        mod_obj_v47_00360dc8_boundary,
        old_mod_obj_v47_00360dc8,
        new_mod_obj_v47_00360dc8,
        ssx3_ee::s12::f_00360dc8__generated,
        a_mod_obj_v47_00360dc8,
        0x00360dc8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        mod_obj_accepts_modifiers_00360dd0_boundary,
        old_mod_obj_accepts_modifiers_00360dd0,
        new_mod_obj_accepts_modifiers_00360dd0,
        ssx3_ee::s12::f_00360dd0__generated,
        a_mod_obj_accepts_modifiers_00360dd0,
        0x00360dd0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        anim_object_base_v15_00361060_boundary,
        old_anim_object_base_v15_00361060,
        new_anim_object_base_v15_00361060,
        ssx3_ee::s12::f_00361060__generated,
        a_anim_object_base_v15_00361060,
        0x00361060,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        anim_object_base_v53_00361080_boundary,
        old_anim_object_base_v53_00361080,
        new_anim_object_base_v53_00361080,
        ssx3_ee::s12::f_00361080__generated,
        a_anim_object_base_v53_00361080,
        0x00361080,
        None,
        0,
        pair_v0_f0
    );
    leaf_case!(
        anim_object_v19_00361150_boundary,
        old_anim_object_v19_00361150,
        new_anim_object_v19_00361150,
        ssx3_ee::s12::f_00361150__generated,
        a_anim_object_v19_00361150,
        0x00361150,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        anim_object_v17_00361198_boundary,
        old_anim_object_v17_00361198,
        new_anim_object_v17_00361198,
        ssx3_ee::s12::f_00361198__generated,
        a_anim_object_v17_00361198,
        0x00361198,
        Load,
        8,
        pair_u64
    );
    leaf_case!(
        anim_teeter_v19_00361458_boundary,
        old_anim_teeter_v19_00361458,
        new_anim_teeter_v19_00361458,
        ssx3_ee::s12::f_00361458__generated,
        a_anim_teeter_v19_00361458,
        0x00361458,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        boost_modifier_get_type_003614b8_boundary,
        old_boost_modifier_get_type_003614b8,
        new_boost_modifier_get_type_003614b8,
        ssx3_ee::s12::f_003614b8__generated,
        a_boost_modifier_get_type_003614b8,
        0x003614b8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        debounce_v40_003614f8_boundary,
        old_debounce_v40_003614f8,
        new_debounce_v40_003614f8,
        ssx3_ee::s12::f_003614f8__generated,
        a_debounce_v40_003614f8,
        0x003614f8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        conveyor_v19_00361528_boundary,
        old_conveyor_v19_00361528,
        new_conveyor_v19_00361528,
        ssx3_ee::s12::f_00361528__generated,
        a_conveyor_v19_00361528,
        0x00361528,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        flex_bridge_v19_00361558_boundary,
        old_flex_bridge_v19_00361558,
        new_flex_bridge_v19_00361558,
        ssx3_ee::s12::f_00361558__generated,
        a_flex_bridge_v19_00361558,
        0x00361558,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        flex_bridge_v38_00361560_boundary,
        old_flex_bridge_v38_00361560,
        new_flex_bridge_v38_00361560,
        ssx3_ee::s12::f_00361560__generated,
        a_flex_bridge_v38_00361560,
        0x00361560,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        flex_rail_v47_00361578_boundary,
        old_flex_rail_v47_00361578,
        new_flex_rail_v47_00361578,
        ssx3_ee::s12::f_00361578__generated,
        a_flex_rail_v47_00361578,
        0x00361578,
        None,
        0,
        pair_void
    );
    leaf_case!(
        flex_rail_v48_00361580_boundary,
        old_flex_rail_v48_00361580,
        new_flex_rail_v48_00361580,
        ssx3_ee::s12::f_00361580__generated,
        a_flex_rail_v48_00361580,
        0x00361580,
        None,
        0,
        pair_void
    );
    leaf_case!(
        flex_rail_apply_impulse_00361588_boundary,
        old_flex_rail_apply_impulse_00361588,
        new_flex_rail_apply_impulse_00361588,
        ssx3_ee::s12::f_00361588__generated,
        a_flex_rail_apply_impulse_00361588,
        0x00361588,
        None,
        0,
        pair_void
    );
    leaf_case!(
        flex_rail_get_contact_velocity_00361590_boundary,
        old_flex_rail_get_contact_velocity_00361590,
        new_flex_rail_get_contact_velocity_00361590,
        ssx3_ee::s12::f_00361590__generated,
        a_flex_rail_get_contact_velocity_00361590,
        0x00361590,
        None,
        0,
        pair_void
    );
    leaf_case!(
        flex_rail_v49_00361598_boundary,
        old_flex_rail_v49_00361598,
        new_flex_rail_v49_00361598,
        ssx3_ee::s12::f_00361598__generated,
        a_flex_rail_v49_00361598,
        0x00361598,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        flex_rail_v46_003615a0_boundary,
        old_flex_rail_v46_003615a0,
        new_flex_rail_v46_003615a0,
        ssx3_ee::s12::f_003615a0__generated,
        a_flex_rail_v46_003615a0,
        0x003615a0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        floating_v19_00361768_boundary,
        old_floating_v19_00361768,
        new_floating_v19_00361768,
        ssx3_ee::s12::f_00361768__generated,
        a_floating_v19_00361768,
        0x00361768,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        position_modifier_update_003618f8_boundary,
        old_position_modifier_update_003618f8,
        new_position_modifier_update_003618f8,
        ssx3_ee::s12::f_003618f8__generated,
        a_position_modifier_update_003618f8,
        0x003618f8,
        None,
        0,
        pair_void
    );
    leaf_case!(
        position_modifier_has_transform_changed_00361900_boundary,
        old_position_modifier_has_transform_changed_00361900,
        new_position_modifier_has_transform_changed_00361900,
        ssx3_ee::s12::f_00361900__generated,
        a_position_modifier_has_transform_changed_00361900,
        0x00361900,
        Load,
        68,
        pair_u64,
        PositionModifier
    );
    leaf_case!(
        position_modifier_get_type_00361908_boundary,
        old_position_modifier_get_type_00361908,
        new_position_modifier_get_type_00361908,
        ssx3_ee::s12::f_00361908__generated,
        a_position_modifier_get_type_00361908,
        0x00361908,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        position_modifier_get_transform_radius_00361930_boundary,
        old_position_modifier_get_transform_radius_00361930,
        new_position_modifier_get_transform_radius_00361930,
        ssx3_ee::s12::f_00361930__generated,
        a_position_modifier_get_transform_radius_00361930,
        0x00361930,
        FloatLoad,
        0,
        pair_v0_f0,
        PositionModifier
    );
    leaf_case!(
        position_modifier_set_transform_radius_00361938_boundary,
        old_position_modifier_set_transform_radius_00361938,
        new_position_modifier_set_transform_radius_00361938,
        ssx3_ee::s12::f_00361938__generated,
        a_position_modifier_set_transform_radius_00361938,
        0x00361938,
        Store,
        0,
        pair_void,
        PositionModifier
    );
    leaf_case!(
        parent_modifier_update_003619b8_boundary,
        old_parent_modifier_update_003619b8,
        new_parent_modifier_update_003619b8,
        ssx3_ee::s12::f_003619b8__generated,
        a_parent_modifier_update_003619b8,
        0x003619b8,
        Store,
        0,
        pair_u64,
        PositionModifier
    );
    leaf_case!(
        parent_modifier_v16_003619c8_boundary,
        old_parent_modifier_v16_003619c8,
        new_parent_modifier_v16_003619c8,
        ssx3_ee::s12::f_003619c8__generated,
        a_parent_modifier_v16_003619c8,
        0x003619c8,
        Load,
        144,
        pair_u64,
        ParentPart of
    );
    leaf_case!(
        parent_modifier_get_type_003619d0_boundary,
        old_parent_modifier_get_type_003619d0,
        new_parent_modifier_get_type_003619d0,
        ssx3_ee::s12::f_003619d0__generated,
        a_parent_modifier_get_type_003619d0,
        0x003619d0,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        magnet_modifier_has_transform_changed_00361a10_boundary,
        old_magnet_modifier_has_transform_changed_00361a10,
        new_magnet_modifier_has_transform_changed_00361a10,
        ssx3_ee::s12::f_00361a10__generated,
        a_magnet_modifier_has_transform_changed_00361a10,
        0x00361a10,
        Magnet,
        80,
        pair_u64,
        MagnetModifier
    );
    leaf_case!(
        magnet_modifier_get_transform_radius_00361a48_boundary,
        old_magnet_modifier_get_transform_radius_00361a48,
        new_magnet_modifier_get_transform_radius_00361a48,
        ssx3_ee::s12::f_00361a48__generated,
        a_magnet_modifier_get_transform_radius_00361a48,
        0x00361a48,
        FloatLoad,
        0,
        pair_v0_f0,
        MagnetModifier
    );
    leaf_case!(
        magnet_modifier_set_transform_radius_00361a50_boundary,
        old_magnet_modifier_set_transform_radius_00361a50,
        new_magnet_modifier_set_transform_radius_00361a50,
        ssx3_ee::s12::f_00361a50__generated,
        a_magnet_modifier_set_transform_radius_00361a50,
        0x00361a50,
        None,
        0,
        pair_void
    );
    leaf_case!(
        magnet_modifier_get_type_00361a58_boundary,
        old_magnet_modifier_get_type_00361a58,
        new_magnet_modifier_get_type_00361a58,
        ssx3_ee::s12::f_00361a58__generated,
        a_magnet_modifier_get_type_00361a58,
        0x00361a58,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        ava_spline_modifier_get_transform_radius_00361af8_boundary,
        old_ava_spline_modifier_get_transform_radius_00361af8,
        new_ava_spline_modifier_get_transform_radius_00361af8,
        ssx3_ee::s12::f_00361af8__generated,
        a_ava_spline_modifier_get_transform_radius_00361af8,
        0x00361af8,
        FloatLoad,
        0,
        pair_v0_f0,
        AvaSplineModifier
    );
    leaf_case!(
        ava_spline_modifier_set_transform_radius_00361b00_boundary,
        old_ava_spline_modifier_set_transform_radius_00361b00,
        new_ava_spline_modifier_set_transform_radius_00361b00,
        ssx3_ee::s12::f_00361b00__generated,
        a_ava_spline_modifier_set_transform_radius_00361b00,
        0x00361b00,
        Store,
        0,
        pair_void,
        AvaSplineModifier
    );
    leaf_case!(
        ava_spline_modifier_get_type_00361b08_boundary,
        old_ava_spline_modifier_get_type_00361b08,
        new_ava_spline_modifier_get_type_00361b08,
        ssx3_ee::s12::f_00361b08__generated,
        a_ava_spline_modifier_get_type_00361b08,
        0x00361b08,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        ava_spline_modifier_get_matrix_00361b10_boundary,
        old_ava_spline_modifier_get_matrix_00361b10,
        new_ava_spline_modifier_get_matrix_00361b10,
        ssx3_ee::s12::f_00361b10__generated,
        a_ava_spline_modifier_get_matrix_00361b10,
        0x00361b10,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        spline_modifier_is_transform_finished_00361b48_boundary,
        old_spline_modifier_is_transform_finished_00361b48,
        new_spline_modifier_is_transform_finished_00361b48,
        ssx3_ee::s12::f_00361b48__generated,
        a_spline_modifier_is_transform_finished_00361b48,
        0x00361b48,
        Load,
        80,
        pair_u64
    );
    leaf_case!(
        spline_modifier_clear_transform_finished_00361b50_boundary,
        old_spline_modifier_clear_transform_finished_00361b50,
        new_spline_modifier_clear_transform_finished_00361b50,
        ssx3_ee::s12::f_00361b50__generated,
        a_spline_modifier_clear_transform_finished_00361b50,
        0x00361b50,
        Store,
        0,
        pair_u64
    );
    leaf_case!(
        spline_modifier_get_transform_radius_00361b78_boundary,
        old_spline_modifier_get_transform_radius_00361b78,
        new_spline_modifier_get_transform_radius_00361b78,
        ssx3_ee::s12::f_00361b78__generated,
        a_spline_modifier_get_transform_radius_00361b78,
        0x00361b78,
        FloatLoad,
        0,
        pair_v0_f0
    );
    leaf_case!(
        spline_modifier_set_transform_radius_00361b80_boundary,
        old_spline_modifier_set_transform_radius_00361b80,
        new_spline_modifier_set_transform_radius_00361b80,
        ssx3_ee::s12::f_00361b80__generated,
        a_spline_modifier_set_transform_radius_00361b80,
        0x00361b80,
        Store,
        0,
        pair_void
    );
    leaf_case!(
        spline_modifier_has_transform_changed_00361b88_boundary,
        old_spline_modifier_has_transform_changed_00361b88,
        new_spline_modifier_has_transform_changed_00361b88,
        ssx3_ee::s12::f_00361b88__generated,
        a_spline_modifier_has_transform_changed_00361b88,
        0x00361b88,
        Load,
        88,
        pair_u64
    );
    leaf_case!(
        spline_modifier_get_type_00361bd8_boundary,
        old_spline_modifier_get_type_00361bd8,
        new_spline_modifier_get_type_00361bd8,
        ssx3_ee::s12::f_00361bd8__generated,
        a_spline_modifier_get_type_00361bd8,
        0x00361bd8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        multi_spline_modifier_get_transform_radius_00361c10_boundary,
        old_multi_spline_modifier_get_transform_radius_00361c10,
        new_multi_spline_modifier_get_transform_radius_00361c10,
        ssx3_ee::s12::f_00361c10__generated,
        a_multi_spline_modifier_get_transform_radius_00361c10,
        0x00361c10,
        FloatLoad,
        0,
        pair_v0_f0,
        MultiSplineModifier
    );
    leaf_case!(
        multi_spline_modifier_set_transform_radius_00361c18_boundary,
        old_multi_spline_modifier_set_transform_radius_00361c18,
        new_multi_spline_modifier_set_transform_radius_00361c18,
        ssx3_ee::s12::f_00361c18__generated,
        a_multi_spline_modifier_set_transform_radius_00361c18,
        0x00361c18,
        Store,
        0,
        pair_void,
        MultiSplineModifier
    );
    leaf_case!(
        multi_spline_modifier_get_type_00361c70_boundary,
        old_multi_spline_modifier_get_type_00361c70,
        new_multi_spline_modifier_get_type_00361c70,
        ssx3_ee::s12::f_00361c70__generated,
        a_multi_spline_modifier_get_type_00361c70,
        0x00361c70,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        roller_modifier_v08_00361ca8_boundary,
        old_roller_modifier_v08_00361ca8,
        new_roller_modifier_v08_00361ca8,
        ssx3_ee::s12::f_00361ca8__generated,
        a_roller_modifier_v08_00361ca8,
        0x00361ca8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        roller_modifier_v09_00361cf8_boundary,
        old_roller_modifier_v09_00361cf8,
        new_roller_modifier_v09_00361cf8,
        ssx3_ee::s12::f_00361cf8__generated,
        a_roller_modifier_v09_00361cf8,
        0x00361cf8,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        roller_modifier_get_transform_radius_00361d20_boundary,
        old_roller_modifier_get_transform_radius_00361d20,
        new_roller_modifier_get_transform_radius_00361d20,
        ssx3_ee::s12::f_00361d20__generated,
        a_roller_modifier_get_transform_radius_00361d20,
        0x00361d20,
        FloatLoad,
        0,
        pair_v0_f0
    );
    leaf_case!(
        roller_modifier_set_transform_radius_00361d28_boundary,
        old_roller_modifier_set_transform_radius_00361d28,
        new_roller_modifier_set_transform_radius_00361d28,
        ssx3_ee::s12::f_00361d28__generated,
        a_roller_modifier_set_transform_radius_00361d28,
        0x00361d28,
        Store,
        0,
        pair_void
    );
    leaf_case!(
        roller_modifier_get_type_00361d40_boundary,
        old_roller_modifier_get_type_00361d40,
        new_roller_modifier_get_type_00361d40,
        ssx3_ee::s12::f_00361d40__generated,
        a_roller_modifier_get_type_00361d40,
        0x00361d40,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        anim_combo_v19_00361d88_boundary,
        old_anim_combo_v19_00361d88,
        new_anim_combo_v19_00361d88,
        ssx3_ee::s12::f_00361d88__generated,
        a_anim_combo_v19_00361d88,
        0x00361d88,
        None,
        0,
        pair_u64
    );
    leaf_case!(
        anim_delta_v19_00361e08_boundary,
        old_anim_delta_v19_00361e08,
        new_anim_delta_v19_00361e08,
        ssx3_ee::s12::f_00361e08__generated,
        a_anim_delta_v19_00361e08,
        0x00361e08,
        None,
        0,
        pair_u64
    );

    /// The radius setters change an object that is not live in its block, and leave it there.
    #[test]
    fn a_radius_setter_does_not_adopt() {
        let mut c = crate::difftest::fresh();
        let radius = FpuF32(0x4120_0000);
        position_modifier_set_transform_radius_00361938(&mut c, SELF as u64, radius);
        assert_eq!(c.bus.read32(SELF + 0x40), radius.0);
        assert!(c.live_object::<PositionModifier>(SELF).is_none());
        ava_spline_modifier_set_transform_radius_00361b00(&mut c, SELF as u64, radius);
        assert_eq!(c.bus.read32(SELF + 0x30), radius.0);
        assert!(c.live_object::<AvaSplineModifier>(SELF).is_none());
    }
}
