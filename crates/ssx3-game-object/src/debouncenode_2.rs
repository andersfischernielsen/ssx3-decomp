//! `debouncenode_2` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-debouncenode-2`): the crowd manager (update/render/save-state, add/remove
//! instance, group free), the debounce save/kill-restorable/signal helpers, the spline modifier
//! path initialiser and the multi-spline debug path drawer.
//!
//! The crowd groups, debounce nodes, spline modifiers and stream/render objects stay in guest RAM
//! at their original layouts, reached through the named offsets below. Calls into code that is
//! still register-level (same-unit callees included) stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies'. The group key lookup and
//! the group walk are shared helpers.
//!
//! Floats: only `SplineModifier_InitPath` stores a float, and it copies the raw `f0` bits returned
//! by `SplineModifier_GetPathLength` (`swc1`) without doing arithmetic. Not reproduced on purpose:
//! cycle charges, guest stack frames and saved registers, event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due), stale incoming
//! argument registers for callees that ignore them, and incidental `v0` leftovers on void paths.
//! Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::debouncenode::{CrowdGroup3d, group_count, group_key, group_mode, group_slots};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_intersect::object_call_helpers::PathFollower;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const IS_NODE_VISIBLE: u32 = 0x0034_5638;
const CROWD_GROUP_UPDATE: u32 = 0x0034_49f0;
const CROWD_GROUP_RENDER: u32 = 0x0034_4e18;
const CROWD_GROUP_SAVE: u32 = 0x0034_4fc0;
const CROWD_GROUP_INIT: u32 = 0x0034_4368;
const CROWD_GROUP_FREE_MESHES: u32 = 0x0034_4800;
const CROWD_GROUP_RESET: u32 = 0x0034_42e0;
const WORLD_OBJ_RUN_KILL_SCRIPT: u32 = 0x0034_fcc0;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const DEAD_NODE_CTOR: u32 = 0x0035_06d8;
const RESTORE_NODE_CTOR: u32 = 0x0035_0f60;
const MOD_OBJ_SAVE: u32 = 0x0035_6b30;
const MOD_OBJ_V36: u32 = 0x0035_6b08;
const RAND_NEXT: u32 = 0x0031_77f0;
const SPLINE_GET_PATH_LENGTH: u32 = 0x0034_54e8;

// --- Guest layouts and constants. --------------------------------------------------------------

// MultiSplineModifier_DebugDrawPath.
const GP_WAKE_WORLD: u32 = 0x2a90;
const WORLD_CTRL: u32 = 0xe84;
const WORLD_RENDERER: u32 = 0x10d8;
const CTRL_MODE: u32 = 0x04;
const CTRL_MODE_HALF: u32 = 0x10;
const CTRL_MODE_MASK: u32 = 0xffff_ff83;
const CTRL_MODE_SET: u32 = 0x4;
const MOD_NODE_LIST: u32 = 0x68;
const LIST_COUNT: u32 = 0x20;
const LIST_FIRST: u32 = 0x24;
const NODE_ARG: u32 = 0x10;
const NODE_NEXT: u32 = 0x64;
const RENDER_DRAW_SLOT: u32 = 0x258;
const DRAW_PRIORITY: u64 = 10;

// Crowd groups and the world model lookup.
const GROUP_SIZE: u32 = 0x1f4;
const GROUP_COUNT: u32 = 5;
const GROUP_TOTAL: u32 = GROUP_COUNT * GROUP_SIZE;
#[cfg(test)]
const GROUP_COUNT_FIELD: u32 = 0x0;
const GROUP_KEY: u32 = 0x8;
#[cfg(test)]
const GROUP_SLOTS: u32 = 0xc;
#[cfg(test)]
const GROUP_VALUE_BASE: u32 = 0x10;
#[cfg(test)]
const GROUP_DIVISOR: u32 = 0x114;
#[cfg(test)]
const SLOT_STRIDE: u32 = 8;
const SLOT_COUNT: u32 = 32;
const BLOCK_KEY_LIST: u32 = 0x80;
const BLOCK_FLAGS: u32 = 0x8;
const WORLD_SETS: u32 = 0x8;
const CROWD_SET_REFS: u32 = 0x1c;
const TRACK_SET_REFS: u32 = 0x44;

// Debounce node.
const KILL_COUNTER: u32 = 0x2c;
const KILL_MODE: u32 = 0x30;
const KILL_PARENT: u32 = 0x18;
const KILL_VTABLE: u32 = 0xc;
const NOTIFY_SLOT_DELTA: u32 = 0x8;
#[cfg(test)]
const NOTIFY_SLOT_FN: u32 = 0x0c;
const KILL_NOTIFY_FLAGS: u64 = 3;
const ALLOC_SIZE: u64 = 0x1c;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const DEAD_NODE_NAME: u64 = 0x0048_e738;
const RESTORE_NODE_NAME: u64 = 0x0048_e748;

// Stream virtual slot (`cPbStream::Write`-style: `{i16 delta; i16; u32 fn}` at `+8`).
const STREAM_WRITE_DELTA: u32 = 0x8;
#[cfg(test)]
const STREAM_WRITE_FN: u32 = 0xc;
const DEBOUNCE_FIELD_1: u32 = 0x2c;
const DEBOUNCE_FIELD_2: u32 = 0x30;
const SAVE_BYTES: u64 = 4;

// Spline modifier / track lookup.
const TRACK_NODE_VALUE: u32 = 0x24;

// Loop back-edge heads (event delivery points).
const DEBUG_DRAW_LOOP_HEAD: u32 = 0x0034_5490;
const UPDATE_LOOP_HEAD: u32 = 0x0034_40f8;
const RENDER_LOOP_HEAD: u32 = 0x0034_4168;
const SAVE_STATE_LOOP_HEAD: u32 = 0x0034_41e0;
const ADD_GROUP_LOOP_HEAD: u32 = 0x0034_3cd8;
const ADD_SLOT_LOOP_HEAD: u32 = 0x0034_3d08;
const ADD_GROUP2_LOOP_HEAD: u32 = 0x0034_3de8;
const ADD_SLOT2_LOOP_HEAD: u32 = 0x0034_3e18;
const REMOVE_GROUP_LOOP_HEAD: u32 = 0x0034_3fb0;
const REMOVE_SLOT_LOOP_HEAD: u32 = 0x0034_3fe8;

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

/// Read vtable slot `off` `{ i16 delta; i16; u32 fn }` from the table at `vt` as `(delta, fn)`.
#[inline]
fn vtable_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = rd32(c, vt.wrapping_add(off + 4));
    (delta, func)
}

/// The world's model lookup shared by `CrowdMan3d_AddInstance` and `CrowdMan3d_RemoveInstance`:
/// `World_GetInstance() -> world -> sets[id & 0xff] -> refs[id >> 8]`, and the pointer derived
/// from the reference word (`(ref >> 8) << 2`, or 0).
fn lookup_instance_block(c: &mut Cpu, id: u32) -> R<u32> {
    let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let world = rd32(c, cell as u32);
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set = rd32(c, sets.wrapping_add((id & 0xff).wrapping_shl(2)));
    if set == 0 {
        return Ok(0);
    }
    let refs = rd32(c, set.wrapping_add(CROWD_SET_REFS));
    let word = rd32(c, refs.wrapping_add((id >> 8).wrapping_shl(2)));
    Ok((word >> 8).wrapping_shl(2))
}

/// The instance key (`lw(lw(block + 0x80)) >> 8`).
fn instance_key(c: &mut Cpu, block: u32) -> u32 {
    let key_ptr = rd32(c, block.wrapping_add(BLOCK_KEY_LIST));
    rd32(c, key_ptr) >> 8
}

/// Compare the instance key against group `i`'s key word (loaded sign-extended, as generated).
fn group_key_matches(c: &mut Cpu, block: u32, self_low: u32, i: u32) -> bool {
    let key = instance_key(c, block) as u64;
    let group = self_low.wrapping_add(i.wrapping_mul(GROUP_SIZE));
    let group_key = group_key(c, group);
    key == group_key
}

// --- MultiSplineModifier_DebugDrawPath (0x345430). --------------------------------------------

/// `void MultiSplineModifier_DebugDrawPath(void* self, void* arg)` (0x345430): put the wake
/// world's controller into mode 1 (clear bits 2..6 of the mode word, set bit 2) and clear its
/// mode half at `+0x10` to -1; then draw every visible node of `self->+8->+0x68`'s list (count at
/// `+0x20`, first node at `+0x24`, next at `+0x64`) through the renderer slot `+0x258` with
/// `(node + 0x10, arg, 10)`.
pub fn multi_spline_modifier_debug_draw_path(c: &mut Cpu, this_full: u64, arg_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let world_full = c.lw(gp.wrapping_add(GP_WAKE_WORLD));
    let world = world_full as u32;
    let key = c.read_object(this, |f: &PathFollower| f.key);
    let list = rd32(c, key.wrapping_add(MOD_NODE_LIST));
    let count_full = c.lw(list.wrapping_add(LIST_COUNT));
    let first_node_full = c.lw(list.wrapping_add(LIST_FIRST));

    let ctrl = rd32(c, world.wrapping_add(WORLD_CTRL));
    c.sh(ctrl.wrapping_add(CTRL_MODE_HALF), u64::MAX);
    let ctrl = rd32(c, world.wrapping_add(WORLD_CTRL));
    let mode = rd32(c, ctrl.wrapping_add(CTRL_MODE)) & CTRL_MODE_MASK | CTRL_MODE_SET;
    wr32(c, ctrl.wrapping_add(CTRL_MODE), mode);

    if (count_full as i64) > 0 {
        let mut remaining = count_full as u32;
        let mut node_full = first_node_full;
        loop {
            let node = node_full as u32;
            let visible = call_full(c, IS_NODE_VISIBLE, [node_full, 0, 0, 0, 0, 0, 0, 0])?;
            if visible != 0 {
                let vt = rd32(c, world.wrapping_add(WORLD_RENDERER));
                let (delta, target) = vtable_slot(c, vt, RENDER_DRAW_SLOT);
                let receiver = sx(world.wrapping_add(delta));
                let node_arg = sx(node.wrapping_add(NODE_ARG));
                call_full(
                    c,
                    target,
                    [receiver, node_arg, arg_full, DRAW_PRIORITY, 0, 0, 0, 0],
                )?;
            }
            remaining = remaining.wrapping_sub(1);
            node_full = c.lw(node.wrapping_add(NODE_NEXT));
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, DEBUG_DRAW_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- CrowdMan3d group walks (0x3440c8, 0x344138). ----------------------------------------------

/// Walk the five crowd groups at `this + i*0x1f4`; for each group whose id word at `+8` is not
/// -1, call `callee(this + i*0x1f4)`. The first call forwards the whole incoming `this` lane;
/// later calls use the sign-extended advanced pointer, as the generated body does.
fn crowd_walk_groups(c: &mut Cpu, this_full: u64, callee: u32, head: u32) -> R<()> {
    let mut group_full = this_full;
    for i in 0..GROUP_COUNT {
        let group_lo = group_full as u32;
        if group_key(c, group_lo) != u64::MAX {
            call_full(c, callee, [group_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        group_full = sx(group_lo.wrapping_add(GROUP_SIZE));
        if i + 1 < GROUP_COUNT && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    Ok(())
}

/// `void CrowdMan3d_Update(CrowdMan3d* man)` (0x3440c8): update each in-use crowd group.
pub fn crowd_man3d_update(c: &mut Cpu, this_full: u64) -> R<()> {
    crowd_walk_groups(c, this_full, CROWD_GROUP_UPDATE, UPDATE_LOOP_HEAD)
}

/// `void CrowdMan3d_Render(CrowdGroup groups[5])` (0x344138): render each in-use crowd group.
pub fn crowd_man3d_render(c: &mut Cpu, this_full: u64) -> R<()> {
    crowd_walk_groups(c, this_full, CROWD_GROUP_RENDER, RENDER_LOOP_HEAD)
}

// --- CrowdMan3d_SaveState (0x3441a8). ----------------------------------------------------------

/// `void CrowdMan3d_SaveState(CrowdMan3d* self, Stream* stream)` (0x3441a8): for each of the five
/// groups let the stream's Write slot (`vt + 8` delta, `+0xc` fn) write the group id (`+8`, 4
/// bytes); the id is re-read after Write and, when not -1, `CrowdMan3d_GroupSave(group, stream)` is
/// called. The stream's v-table is re-read at each iteration.
pub fn crowd_man3d_save_state(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let self_low = this_full as u32;
    let stream_low = stream_full as u32;
    let end_low = self_low.wrapping_add(GROUP_TOTAL);
    let mut group_full = this_full;
    let mut id_addr_full = sx(self_low.wrapping_add(GROUP_KEY));
    loop {
        let stream_vt = rd32(c, stream_low);
        let (delta, target) = vtable_slot(c, stream_vt, STREAM_WRITE_DELTA);
        let receiver = sx(stream_low.wrapping_add(delta));
        // The stream reads the key word from guest RAM.
        c.release_object(group_full as u32);
        call_full(
            c,
            target,
            [receiver, id_addr_full, SAVE_BYTES, 0, 0, 0, 0, 0],
        )?;
        let group_lo = group_full as u32;
        let id = group_key(c, group_lo);
        if id != u64::MAX {
            call_full(
                c,
                CROWD_GROUP_SAVE,
                [group_full, stream_full, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let next_group_lo = group_lo.wrapping_add(GROUP_SIZE);
        group_full = sx(next_group_lo);
        id_addr_full = sx((id_addr_full as u32).wrapping_add(GROUP_SIZE));
        if (next_group_lo as i32 as i64) < (end_low as i32 as i64) {
            if event_due(c) {
                deliver_event_here(c, SAVE_STATE_LOOP_HEAD);
            }
            continue;
        }
        break;
    }
    Ok(())
}

// --- CrowdMan3d_GroupFree (0x344348). ---------------------------------------------------------

/// `void CrowdMan3d_GroupFree(CrowdGroup* g)` (0x344348): tail-call `CrowdMan3d_GroupFreeMeshes`
/// with the whole incoming pointer and leave its whole `v0`.
pub fn crowd_man3d_group_free(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(c, CROWD_GROUP_FREE_MESHES, [this_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- Debounce_KillRestorable (0x342e98). ------------------------------------------------------

/// `void Debounce_KillRestorable(Debounce* self, const void* check)` (0x342e98): if the kill
/// script lets it through and the debounce counter (`+0x2c`) is non-negative, notify the node
/// (`OnKilled(this, 3)` through its v-table slot at `+8/+0xc`), then replace it according to the
/// mode (`+0x30`): mode 0 allocates and constructs a dead node, mode 3 a restore node, any other
/// mode only notifies.
pub fn debounce_kill_restorable(c: &mut Cpu, this_full: u64, check_full: u64) -> R<()> {
    let this = this_full as u32;
    if check_full != 0 {
        let refused = call_full(
            c,
            WORLD_OBJ_RUN_KILL_SCRIPT,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        if refused != 0 {
            return Ok(());
        }
    }
    if (c.lw(this.wrapping_add(KILL_COUNTER)) as i64) < 0 {
        return Ok(());
    }
    let mode = c.lw(this.wrapping_add(KILL_MODE));
    if mode == 0 {
        let parent_full = c.lw(this.wrapping_add(KILL_PARENT));
        if this_full != 0 {
            kill_notify(c, this)?;
        }
        let block = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [ALLOC_SIZE, DEAD_NODE_NAME, ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        call_full(c, DEAD_NODE_CTOR, [block, parent_full, 0, 0, 0, 0, 0, 0])?;
    } else if mode != KILL_NOTIFY_FLAGS {
        if this_full != 0 {
            kill_notify(c, this)?;
        }
    } else {
        let parent_full = c.lw(this.wrapping_add(KILL_PARENT));
        if this_full != 0 {
            kill_notify(c, this)?;
        }
        let block = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [ALLOC_SIZE, RESTORE_NODE_NAME, ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        call_full(c, RESTORE_NODE_CTOR, [block, parent_full, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// The `OnKilled(this, 3)` v-table call shared by the kill-restorable paths.
fn kill_notify(c: &mut Cpu, this: u32) -> R<()> {
    let vt = rd32(c, this.wrapping_add(KILL_VTABLE));
    let (delta, target) = vtable_slot(c, vt, NOTIFY_SLOT_DELTA);
    let receiver = sx(this.wrapping_add(delta));
    call_full(c, target, [receiver, KILL_NOTIFY_FLAGS, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Debounce_Save (0x342fa8). ----------------------------------------------------------------

/// `void Debounce_Save(void* self, void* stream)` (0x342fa8): save the base object
/// (`ModObj_Save`), then write `self + 0x2c` and `self + 0x30` through the stream's Write slot,
/// re-reading the stream's v-table before the second write.
pub fn debounce_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let self_low = this_full as u32;
    let stream_low = stream_full as u32;
    call_full(c, MOD_OBJ_SAVE, [this_full, stream_full, 0, 0, 0, 0, 0, 0])?;

    let vt = rd32(c, stream_low);
    let (delta, target) = vtable_slot(c, vt, STREAM_WRITE_DELTA);
    let receiver = sx(stream_low.wrapping_add(delta));
    call_full(
        c,
        target,
        [
            receiver,
            sx(self_low.wrapping_add(DEBOUNCE_FIELD_1)),
            SAVE_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    let vt = rd32(c, stream_low);
    let (delta, target) = vtable_slot(c, vt, STREAM_WRITE_DELTA);
    let receiver = sx(stream_low.wrapping_add(delta));
    call_full(
        c,
        target,
        [
            receiver,
            sx(self_low.wrapping_add(DEBOUNCE_FIELD_2)),
            SAVE_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- SplineModifier_InitPath (0x3451c0). ------------------------------------------------------

/// `void SplineModifier_InitPath(PathFollower* self, u32 id)` (0x3451c0): put the follower on the
/// first key of path `id`, found through the world instance's model sets (`sets[id & 0xff]`, then
/// `refs[id >> 8]`, then the word at node `+0x24`), and keep the length
/// `SplineModifier_GetPathLength(self)` answers.
pub fn spline_modifier_init_path(c: &mut Cpu, this_full: u64, id_full: u64) -> R<()> {
    let this = this_full as u32;
    let id = id_full as u32;
    let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let world = rd32(c, cell as u32);
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set = rd32(c, sets.wrapping_add((id & 0xff).wrapping_shl(2)));
    let block = if set == 0 {
        0
    } else {
        let refs = rd32(c, set.wrapping_add(TRACK_SET_REFS));
        let word = rd32(c, refs.wrapping_add((id >> 8).wrapping_shl(2)));
        (word >> 8).wrapping_shl(2)
    };
    let key = rd32(c, block.wrapping_add(TRACK_NODE_VALUE));
    c.with_view(this, |f: &mut PathFollower| {
        (f.id, f.index, f.key) = (id, 0, key);
    });
    call_full(c, SPLINE_GET_PATH_LENGTH, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let length = f32::from_bits(c.f[0]);
    c.with_view(this, |f: &mut PathFollower| f.length = length);
    Ok(())
}

// --- Debounce_v36 (0x342e78). -----------------------------------------------------------------

/// `void Debounce_v36(void* obj, ...)` (0x342e78): forward the incoming argument lanes to
/// `ModObj_v36` (which passes `a1` on to `ModifierBlock_HandleEvent`).
pub fn debounce_v36(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call_full(c, MOD_OBJ_V36, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

// --- CrowdMan3d_AddInstance (0x343c60). -------------------------------------------------------

/// Find the first empty slot of `group_lo`, initialise the group when its count is not
/// positive, redo the world lookup for the block flags, store the id and value (`rand % divisor`
/// or 0), and increment the group count.
fn add_group_slot(c: &mut Cpu, group_lo: u32, id_full: u64, slot_head: u32) -> R<()> {
    let id = id_full as u32;
    let group_full = sx(group_lo);
    let slots = group_slots(c, group_lo);
    let mut empty_slot = None;
    for slot in 0..SLOT_COUNT {
        if slots[slot as usize][0] == u32::MAX {
            empty_slot = Some(slot);
            break;
        }
        if slot + 1 < SLOT_COUNT && event_due(c) {
            deliver_event_here(c, slot_head);
        }
    }
    let Some(slot) = empty_slot else {
        return Ok(());
    };

    if i64::from(group_count(c, group_lo)) <= 0 {
        call_full(c, CROWD_GROUP_INIT, [group_full, id_full, 0, 0, 0, 0, 0, 0])?;
    }

    let block = lookup_instance_block(c, id)?;
    let flags = rd32(c, block.wrapping_add(BLOCK_FLAGS));
    wr32(c, block.wrapping_add(BLOCK_FLAGS), (flags & !2) | 4);

    let divisor = group_mode(c, group_lo);
    let value = if divisor != 0 {
        let rand = call_full(c, RAND_NEXT, [0; 8])?;
        (rand as u32) % divisor
    } else {
        0
    };
    c.object::<CrowdGroup3d>(group_lo)
        .set_slot_and_count(slot, id, value);
    Ok(())
}

/// `void CrowdMan3d_AddInstance(CrowdMan3d* self, u32 id)` (0x343c60): look the instance up in
/// the world's model tables; if a group's key (`+8`) equals the instance key (`lw(block + 0x80)
/// shifted right by 8), add the instance to that group. Otherwise find the first unused group (key word -1),
/// store the instance key in it and add the instance there. Adding finds the first empty slot
/// (`id == -1`), initialises the group when its count is not positive (`CrowdMan3d_GroupInit`),
/// redoes the lookup for the block flags (`clear bit 1, set bit 2`), stores the id, chooses the
/// slot value (`rand % count` when the divisor at `+0x114` is non-zero, else 0), and increments
/// the group count.
pub fn crowd_man3d_add_instance(c: &mut Cpu, this_full: u64, id_full: u64) -> R<()> {
    let self_low = this_full as u32;
    let id = id_full as u32;
    let block = lookup_instance_block(c, id)?;

    let mut matched = None;
    for i in 0..GROUP_COUNT {
        if group_key_matches(c, block, self_low, i) {
            matched = Some(i);
            break;
        }
        if i + 1 < GROUP_COUNT && event_due(c) {
            deliver_event_here(c, ADD_GROUP_LOOP_HEAD);
        }
    }
    if let Some(i) = matched {
        let group_lo = self_low.wrapping_add(i.wrapping_mul(GROUP_SIZE));
        return add_group_slot(c, group_lo, id_full, ADD_SLOT_LOOP_HEAD);
    }

    // No matching group: take the first unused group (key word -1) and key it to the instance.
    let mut unused = None;
    for i in 0..GROUP_COUNT {
        let group = self_low.wrapping_add(i.wrapping_mul(GROUP_SIZE));
        if group_key(c, group) == u64::MAX {
            unused = Some(i);
            break;
        }
        if i + 1 < GROUP_COUNT && event_due(c) {
            deliver_event_here(c, ADD_GROUP2_LOOP_HEAD);
        }
    }
    let Some(i) = unused else {
        return Ok(());
    };
    let group_lo = self_low.wrapping_add(i.wrapping_mul(GROUP_SIZE));
    let key = instance_key(c, block);
    c.object::<CrowdGroup3d>(group_lo).key = key as i32;
    add_group_slot(c, group_lo, id_full, ADD_SLOT2_LOOP_HEAD)
}

// --- CrowdMan3d_RemoveInstance (0x343f38). ----------------------------------------------------

/// `void CrowdMan3d_RemoveInstance(CrowdMan3d* self, int id)` (0x343f38): look the instance up,
/// find the group whose key (`+8`) matches `lw(block + 0x80) >> 8`, find the slot whose 64-bit
/// sign-extended id word equals the incoming `id` lane, redo the lookup for the block flags
/// (`clear bit 2, set bit 1`), mark the slot free (`id = -1`), decrement the group count and, at
/// zero or below, free the meshes (`CrowdMan3d_GroupFreeMeshes`) and reset the group
/// (`CrowdMan3d_GroupReset`).
pub fn crowd_man3d_remove_instance(c: &mut Cpu, this_full: u64, id_full: u64) -> R<()> {
    let self_low = this_full as u32;
    let id = id_full as u32;
    let block = lookup_instance_block(c, id)?;
    let mut hit = None;
    for i in 0..GROUP_COUNT {
        if group_key_matches(c, block, self_low, i) {
            hit = Some(i);
            break;
        }
        if i + 1 < GROUP_COUNT && event_due(c) {
            deliver_event_here(c, REMOVE_GROUP_LOOP_HEAD);
        }
    }
    let Some(group_index) = hit else {
        return Ok(());
    };
    let group_lo = self_low.wrapping_add(group_index.wrapping_mul(GROUP_SIZE));
    let group_full = sx(group_lo);

    let slots = group_slots(c, group_lo);
    let mut matched_slot = None;
    for slot in 0..SLOT_COUNT {
        if sx(slots[slot as usize][0]) == id_full {
            matched_slot = Some(slot);
            break;
        }
        if slot + 1 < SLOT_COUNT && event_due(c) {
            deliver_event_here(c, REMOVE_SLOT_LOOP_HEAD);
        }
    }
    let Some(slot) = matched_slot else {
        return Ok(());
    };

    let block = lookup_instance_block(c, id)?;
    let flags = rd32(c, block.wrapping_add(BLOCK_FLAGS));
    wr32(c, block.wrapping_add(BLOCK_FLAGS), (flags & !4) | 2);
    let count = c
        .object::<CrowdGroup3d>(group_lo)
        .clear_slot_and_count(slot);
    if count <= 0 {
        call_full(
            c,
            CROWD_GROUP_FREE_MESHES,
            [group_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, CROWD_GROUP_RESET, [group_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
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

fn a_multi_spline_modifier_debug_draw_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_debug_draw_path(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_man3d_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_man3d_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_free(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_debounce_kill_restorable(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_kill_restorable(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_debounce_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spline_modifier_init_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_init_path(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_debounce_v36(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debounce_v36(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_crowd_man3d_add_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_add_instance(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_remove_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_remove_instance(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_5430,
        a_multi_spline_modifier_debug_draw_path,
        "MultiSplineModifier_DebugDrawPath",
    ),
    (0x0034_40c8, a_crowd_man3d_update, "CrowdMan3d_Update"),
    (0x0034_4138, a_crowd_man3d_render, "CrowdMan3d_Render"),
    (
        0x0034_41a8,
        a_crowd_man3d_save_state,
        "CrowdMan3d_SaveState",
    ),
    (
        0x0034_2e98,
        a_debounce_kill_restorable,
        "Debounce_KillRestorable",
    ),
    (0x0034_2fa8, a_debounce_save, "Debounce_Save"),
    (
        0x0034_51c0,
        a_spline_modifier_init_path,
        "SplineModifier_InitPath",
    ),
    (0x0034_2e78, a_debounce_v36, "Debounce_v36"),
    (
        0x0034_3c60,
        a_crowd_man3d_add_instance,
        "CrowdMan3d_AddInstance",
    ),
    (
        0x0034_3f38,
        a_crowd_man3d_remove_instance,
        "CrowdMan3d_RemoveInstance",
    ),
    (
        0x0034_4348,
        a_crowd_man3d_group_free,
        "CrowdMan3d_GroupFree",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::spline3d::spline_modifier_get_path_length;
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::object_call_helpers::make_follower_live;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `debouncenode_2`).
    const GATE: u32 = DATA + 0x2b40;
    const MAGIC: u32 = 0x5e22_0005;

    // Fixture range: DATA + 0x340000 .. +0x350000.
    const F: u32 = DATA + 0x34_0000;
    const CFG: u32 = F + 0x0000;
    const CFG_VIS: u32 = CFG + 0x00;
    const CFG_KILL_RET: u32 = CFG + 0x08;
    const CFG_ALLOC_RET: u32 = CFG + 0x10;
    const CFG_RAND: u32 = CFG + 0x18;
    const CFG_WRITE_RET: u32 = CFG + 0x20;
    const CFG_STREAM: u32 = CFG + 0x28;
    const CFG_STREAM_NEW_VT: u32 = CFG + 0x2c;
    const CFG_MUT_FROM_A1: u32 = CFG + 0x30;
    const CFG_MUT_VAL: u32 = CFG + 0x34;
    /// Five consecutive incoming key words land at CFG + 0x40, indexed by call count;
    /// only the last of the five used to survive comparison.
    const CFG_MUT_INCOMING: u32 = CFG + 0x40;
    const CFG_MUT_INDEX: u32 = CFG + 0x58;
    const CFG_RET: u32 = CFG + 0x38;

    const RESULT: u32 = F + 0x80;

    // The real addresses used as virtual slot targets (gated fakes hook their overrides).
    const STREAM_WRITE: u32 = 0x0026_e9d0;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    /// A high-half pattern (low 32 bits clear) for testing whole-register forwarding.
    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $generated:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$generated);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
                fakes::may_unwind($c);
            }
        };
    }

    fn zero_v0(c: &mut Cpu) {
        c.g[V0][0] = 0;
    }

    fn fake_is_node_visible(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_node_visible),
                ssx3_ee::s11::f_00345638__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(CFG_VIS) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! void_fake {
        ($name:ident, $module:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$generated);
                }
                zero_v0(c);
                c.pc = c.g[RA][0] as u32;
                fakes::may_unwind(c);
            }
        };
    }

    void_fake!(fake_group_update, s11, f_003449f0__generated);
    void_fake!(fake_group_render, s11, f_00344e18__generated);
    void_fake!(fake_group_save, s11, f_00344fc0__generated);
    void_fake!(fake_group_init, s11, f_00344368__generated);
    void_fake!(fake_group_reset, s11, f_003442e0__generated);
    void_fake!(fake_dead_node_ctor, s11, f_003506d8__generated);
    void_fake!(fake_restore_node_ctor, s11, f_00350f60__generated);
    void_fake!(fake_mod_obj_save, s11, f_00356b30__generated);
    void_fake!(fake_mod_obj_v36, s11, f_00356b08__generated);

    gated_fake!(fake_kill_script, s11, f_0034fcc0__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG_KILL_RET);
    });

    gated_fake!(fake_alloc, s10, f_00317d70__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
    });

    gated_fake!(fake_rand, s10, f_003177f0__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG_RAND);
    });

    gated_fake!(fake_stream_write, s07, f_0026e9d0__generated, |c| {
        let stream = c.bus.read32(CFG_STREAM);
        let new_vt = c.bus.read32(CFG_STREAM_NEW_VT);
        if stream != 0 && new_vt != 0 {
            c.bus.write32(stream, new_vt);
        }
        // Record the incoming key words in call order, then apply the configured mutation.
        let incoming = c.bus.read32(c.g[A1][0] as u32);
        let index = c.bus.read32(CFG_MUT_INDEX);
        c.bus.write32(CFG_MUT_INCOMING + 4 * index, incoming);
        c.bus.write32(CFG_MUT_INDEX, index + 1);
        if c.bus.read32(CFG_MUT_FROM_A1) != 0 {
            let addr = c.g[A1][0] as u32;
            let val = c.bus.read32(CFG_MUT_VAL);
            c.bus.write32(addr, val);
        }
        c.g[V0][0] = c.bus.read64(CFG_WRITE_RET);
    });

    gated_fake!(fake_group_free_tail, s11, f_00344800__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });

    // The typed callee on both sides, as in the game: the generated one would read the block of a
    // live follower.
    gated_fake!(typed_get_path_length, s11, f_003454e8__generated, |c| {
        let this = c.g[A0][0] as u32;
        c.f[0] = spline_modifier_get_path_length(c, this).0;
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            macro_rules! install {
                ($module:ident, $slot:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$slot),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            install!(s11, OVERRIDE_00345638, fake_is_node_visible);
            install!(s11, OVERRIDE_003454E8, typed_get_path_length);
            install!(s11, OVERRIDE_003449F0, fake_group_update);
            install!(s11, OVERRIDE_00344E18, fake_group_render);
            install!(s11, OVERRIDE_00344FC0, fake_group_save);
            install!(s11, OVERRIDE_00344368, fake_group_init);
            install!(s11, OVERRIDE_00344800, fake_group_free_tail);
            install!(s11, OVERRIDE_003442E0, fake_group_reset);
            install!(s11, OVERRIDE_0034FCC0, fake_kill_script);
            install!(s11, OVERRIDE_003506D8, fake_dead_node_ctor);
            install!(s11, OVERRIDE_00350F60, fake_restore_node_ctor);
            install!(s11, OVERRIDE_00356B30, fake_mod_obj_save);
            install!(s11, OVERRIDE_00356B08, fake_mod_obj_v36);
            install!(s10, OVERRIDE_00317D70, fake_alloc);
            install!(s10, OVERRIDE_003177F0, fake_rand);
            install!(s07, OVERRIDE_0026E9D0, fake_stream_write);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x40u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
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

    // --- The path follower as a live object. --------------------------------------------------

    /// The old bodies work on the block: they get the live follower's words.
    fn follower_released(c: &mut Cpu, body: GuestFn) {
        c.release_object(c.g[A0][0] as u32);
        body(c);
    }

    // --- MultiSplineModifier_DebugDrawPath. ---------------------------------------------------
    // Branches: count <= 0 (-1 and 0) and positive 1..4; each node hidden (IsNodeVisible == 0)
    // and visible (draw slot called); signed v-table delta extremes; whole `this`/`arg` lanes.

    pair_void!(
        old_debug_draw_path,
        new_debug_draw_path,
        |c: &mut Cpu| follower_released(c, ssx3_ee::s11::f_00345430__generated),
        a_multi_spline_modifier_debug_draw_path
    );

    #[test]
    fn multi_spline_modifier_debug_draw_path_boundary() {
        const ENTRY: u32 = 0x0034_5430;
        fakes::boundary(old_debug_draw_path, new_debug_draw_path, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let world = F + 0x2000;
            let ctrl = F + 0x3000;
            let list = F + 0x4000;
            let holder = F + 0x5000;
            let vt = F + 0x6000;
            let nodes = F + 0x7000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, world, 0x2000 / 4);
            fill(c, &mut r, ctrl, 0x40 / 4);
            fill(c, &mut r, list, 0x40 / 4);
            fill(c, &mut r, vt, 0x300 / 4);
            fill(c, &mut r, nodes, 0x400 / 4);
            put32(c, GAME_GP + GP_WAKE_WORLD, world);
            put32(c, world + WORLD_CTRL, ctrl);
            put32(c, world + WORLD_RENDERER, vt);
            put32(c, this + 0x8, holder);
            if r.next_u32() % 2 == 0 {
                make_follower_live(c, this);
            }
            put32(c, holder + MOD_NODE_LIST, list);
            let count: i32 = match seed % 5 {
                0 => 0,
                1 => -1,
                2 => 1,
                3 => 2,
                _ => 4,
            };
            put32(c, list + LIST_COUNT, count as u32);
            put32(c, list + LIST_FIRST, nodes);
            for i in 0..4u32 {
                let node = nodes + i * 0x100;
                let next = if i + 1 < 4 { node + 0x100 } else { 0 };
                put32(c, node + NODE_NEXT, next);
            }
            put16(c, vt + RENDER_DRAW_SLOT, delta_for(seed, &mut r) as u16);
            put32(c, vt + RENDER_DRAW_SLOT + 4, fakes::FAKE);
            put32(c, CFG_VIS, if seed % 3 == 0 { 0 } else { 1 });
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | (F + 0x9000) as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_Update. --------------------------------------------------------------------
    // Branches: used group with id != -1 (call) and unused group with id == -1 (skip) across all
    // five groups; first call forwards the whole incoming pointer, later ones sign-extended
    // advanced group pointers.

    pair_void!(
        old_crowd_update,
        new_crowd_update,
        ssx3_ee::s11::f_003440c8__generated,
        a_crowd_man3d_update
    );

    #[test]
    fn crowd_man3d_update_boundary() {
        const ENTRY: u32 = 0x0034_40c8;
        fakes::boundary(old_crowd_update, new_crowd_update, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let groups = F + 0x1000;
            fill(c, &mut r, groups, GROUP_TOTAL / 4);
            for i in 0..GROUP_COUNT {
                let group = groups + i * GROUP_SIZE;
                let unused = (seed >> i) & 1 == 0;
                put32(
                    c,
                    group + GROUP_KEY,
                    if unused {
                        u32::MAX
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | groups as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_Render. --------------------------------------------------------------------
    // Same group branches as CrowdMan3d_Update, calling CrowdMan3d_GroupRender instead.

    pair_void!(
        old_crowd_render,
        new_crowd_render,
        ssx3_ee::s11::f_00344138__generated,
        a_crowd_man3d_render
    );

    #[test]
    fn crowd_man3d_render_boundary() {
        const ENTRY: u32 = 0x0034_4138;
        fakes::boundary(old_crowd_render, new_crowd_render, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let groups = F + 0x1000;
            fill(c, &mut r, groups, GROUP_TOTAL / 4);
            for i in 0..GROUP_COUNT {
                let group = groups + i * GROUP_SIZE;
                let unused = (seed / 3 >> i) & 1 == 0;
                put32(
                    c,
                    group + GROUP_KEY,
                    if unused {
                        u32::MAX
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed / 2) | groups as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_SaveState. -----------------------------------------------------------------
    // Branches: every group's Write call with signed delta; used group (id != -1, GroupSave
    // called) and unused group (id == -1, skipped); id is re-read after Write (the stream fake
    // can rewrite it to -1); the stream v-table is re-read each iteration and can be repointed
    // by the fake to a second table with different delta.

    pair_void!(
        old_crowd_save_state,
        new_crowd_save_state,
        ssx3_ee::s11::f_003441a8__generated,
        a_crowd_man3d_save_state
    );

    /// The generated body reads and writes RAM only: the live groups go back there first.
    fn old_crowd_save_state_released(c: &mut Cpu) {
        for i in 0..GROUP_COUNT {
            c.release_object(c.g[A0][0] as u32 + i * GROUP_SIZE);
        }
        old_crowd_save_state(c);
    }

    #[test]
    fn crowd_man3d_save_state_boundary() {
        const ENTRY: u32 = 0x0034_41a8;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            let groups = F + 0x1000;
            let stream = F + 0x2000;
            let vt1 = F + 0x2100;
            let vt2 = F + 0x2200;
            fill(c, &mut r, groups, GROUP_TOTAL / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            for i in 0..GROUP_COUNT {
                let group = groups + i * GROUP_SIZE;
                let unused = (seed >> i) & 1 == 0;
                put32(
                    c,
                    group + GROUP_KEY,
                    if unused {
                        u32::MAX
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    },
                );
                if (seed + i) % 3 == 0 {
                    // A live typed group whose block holds another key: the stream has to
                    // get the typed one, and may change it.
                    let group = c.object::<CrowdGroup3d>(group);
                    group.key = if unused { seed as i32 } else { -1 };
                }
            }
            put32(c, stream, vt1);
            put16(c, vt1 + STREAM_WRITE_DELTA, delta_for(seed, &mut r) as u16);
            put32(c, vt1 + STREAM_WRITE_FN, STREAM_WRITE);
            put16(
                c,
                vt2 + STREAM_WRITE_DELTA,
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, vt2 + STREAM_WRITE_FN, STREAM_WRITE);
            put32(c, CFG_STREAM, stream);
            put32(c, CFG_STREAM_NEW_VT, if seed % 3 == 0 { vt2 } else { 0 });
            put32(c, CFG_MUT_FROM_A1, if seed % 5 == 0 { 1 } else { 0 });
            put32(c, CFG_MUT_VAL, u32::MAX);
            put64(c, CFG_WRITE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | groups as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(old_crowd_save_state, new_crowd_save_state, 128, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_crowd_save_state_released,
            new_crowd_save_state,
            128,
            16,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // --- Debounce_KillRestorable. ---------------------------------------------------------------
    // Branches: check == 0 / non-zero with the kill script allowing (0) or refusing (non-zero,
    // including high-word-only non-zero); counter negative (0x80000000, 0xffffffff) and
    // non-negative; mode 0 (notify with self non-null/null, alloc + DeadNode_ctor), mode 3
    // (notify, alloc + RestoreNode_ctor), other mode (1, 4, 0xffffffff: notify only); whole
    // allocation result forwarded as a0 to the ctor; parent word read sign-extended.

    pair_void!(
        old_kill_restorable,
        new_kill_restorable,
        ssx3_ee::s11::f_00342e98__generated,
        a_debounce_kill_restorable
    );

    #[test]
    fn debounce_kill_restorable_boundary() {
        const ENTRY: u32 = 0x0034_2e98;
        fakes::boundary(old_kill_restorable, new_kill_restorable, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let parent = F + 0x1800;
            let vt = F + 0x2000;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, parent, 0x20 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            let this_null = seed % 11 == 0;
            let this_full = if this_null {
                0u64
            } else {
                high_bits(&mut r, seed) | this as u64
            };
            let check_full = match seed % 7 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                2 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r) | 1,
            };
            put64(
                c,
                CFG_KILL_RET,
                match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r) | 1,
                },
            );
            put32(
                c,
                this + KILL_COUNTER,
                match seed % 6 {
                    0 => 0x8000_0000u32,
                    1 => 0xffff_ffff,
                    2 => 0,
                    _ => r.next_u32() & 0x7fff_ffff,
                },
            );
            put32(
                c,
                this + KILL_MODE,
                match (seed / 3) % 5 {
                    0 => 0,
                    1 => 3,
                    2 => 1,
                    3 => 0xffff_ffff,
                    _ => 4,
                },
            );
            put32(
                c,
                this + KILL_PARENT,
                match seed % 4 {
                    0 => 0,
                    1 => parent | 0x8000_0000,
                    2 => parent,
                    _ => r.next_u32(),
                },
            );
            put32(c, this + KILL_VTABLE, vt);
            put16(c, vt + NOTIFY_SLOT_DELTA, delta_for(seed, &mut r) as u16);
            put32(c, vt + NOTIFY_SLOT_FN, fakes::FAKE);
            put64(
                c,
                CFG_ALLOC_RET,
                match seed % 4 {
                    0 => 0,
                    1 => 0x0000_0001_0000_2000,
                    2 => 0xffff_ffff_8000_2000,
                    _ => full64(&mut r),
                },
            );
            c.g[A0][0] = this_full;
            c.g[A1][0] = check_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Debounce_Save. ------------------------------------------------------------------------
    // Straight line plus the v-table re-read: ModObj_Save with whole lanes, then two Write calls
    // (self + 0x2c, self + 0x30); the fake can repoint the stream to a second v-table with a
    // different signed delta after the first Write.

    pair_void!(
        old_debounce_save,
        new_debounce_save,
        ssx3_ee::s11::f_00342fa8__generated,
        a_debounce_save
    );

    #[test]
    fn debounce_save_boundary() {
        const ENTRY: u32 = 0x0034_2fa8;
        fakes::boundary(old_debounce_save, new_debounce_save, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let stream = F + 0x2000;
            let vt1 = F + 0x2100;
            let vt2 = F + 0x2200;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            put16(c, vt1 + STREAM_WRITE_DELTA, delta_for(seed, &mut r) as u16);
            put32(c, vt1 + STREAM_WRITE_FN, STREAM_WRITE);
            put16(
                c,
                vt2 + STREAM_WRITE_DELTA,
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, vt2 + STREAM_WRITE_FN, STREAM_WRITE);
            put32(c, CFG_STREAM, stream);
            put32(c, CFG_STREAM_NEW_VT, if seed % 2 == 0 { vt2 } else { 0 });
            put64(c, CFG_WRITE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SplineModifier_InitPath. --------------------------------------------------------------
    // Branches: no set, no reference (ref word zero), valid node; node value stored at +8 from
    // node + 0x24 (a key, not the node itself); GetPathLength with segment counts 0, 1, 2, 3; whole
    // incoming lanes; the GetPathLength float bits are stored at +0xc.

    pair_void!(
        old_spline_init_path,
        new_spline_init_path,
        |c: &mut Cpu| follower_released(c, ssx3_ee::s11::f_003451c0__generated),
        a_spline_modifier_init_path
    );

    #[test]
    fn spline_modifier_init_path_boundary() {
        const ENTRY: u32 = 0x0034_51c0;
        for live in [false, true] {
            fakes::boundary(
                old_spline_init_path,
                new_spline_init_path,
                160,
                &|c, seed| {
                    let mut r = prepare(c, seed, ENTRY);
                    let this = F + 0x1000;
                    let cell = F + 0x1100;
                    let world = F + 0x1200;
                    let sets = F + 0x1300;
                    let set = F + 0x1400;
                    let refs = F + 0x1500;
                    let node = F + 0x2000;
                    let spline = F + 0x3000;
                    let segments = F + 0x4000;
                    fill(c, &mut r, this, 0x20 / 4);
                    fill(c, &mut r, world, 0x20 / 4);
                    fill(c, &mut r, sets, 0x20 / 4);
                    fill(c, &mut r, set, 0x80 / 4);
                    fill(c, &mut r, node, 0x300 / 4);
                    fill(c, &mut r, spline, 0x100 / 4);
                    fill(c, &mut r, segments, 0x400 / 4);
                    put32(c, GAME_GP + 0x16c8, cell);
                    put32(c, cell, world);
                    put32(c, world + WORLD_SETS, sets);

                    let set_idx = (r.next_u32() % 4) as usize;
                    // Two of the paths have a number above 0xff, as in the game: ids above 0xffff.
                    let ref_idx = [0usize, 1, 2, 3, 0x106, 0x107][(r.next_u32() % 6) as usize];
                    let id = ((ref_idx as u32) << 8) | set_idx as u32;
                    let no_set = seed % 5 == 0;
                    let no_ref = seed % 5 == 1;
                    put32(c, sets + 4 * set_idx as u32, if no_set { 0 } else { set });
                    put32(c, set + TRACK_SET_REFS, refs);
                    // Three paths, each with its own first key and length: the one the id names, the one
                    // of every other reference, and the one a missing set or reference finds at the
                    // null block.
                    let other = node + 0x100;
                    for i in 0..0x108 {
                        put32(c, refs + 4 * i, (other >> 2) << 8);
                    }
                    let ref_word = if no_ref { 0 } else { (node >> 2) << 8 };
                    put32(c, refs + 4 * ref_idx as u32, ref_word);
                    for (i, block) in [node, other, 0].into_iter().enumerate() {
                        let i = i as u32;
                        let (key, path) = (node + 0x100 * i + 0x30, spline + 0x40 * i);
                        put32(c, block + TRACK_NODE_VALUE, key);
                        put32(c, key + 0x68, path);
                        put32(c, path + 0x20, (seed + i) % 4);
                        put32(c, path + 0x24, segments + 0x100 * i);
                    }
                    for i in 0..4u32 {
                        let seg = segments + i * 0x100;
                        let next = if i + 1 < 4 { seg + 0x100 } else { 0 };
                        put32(c, seg + 0x64, next);
                        put32(c, seg + 0x0c, r.edge_f32());
                        put32(c, seg + 0x84, r.edge_f32());
                    }
                    if live {
                        make_follower_live(c, this);
                    }
                    c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                    c.g[A1][0] = high_bits(&mut r, seed / 2) | id as u64;
                    c.g[A2][0] = full64(&mut r);
                    c.g[A3][0] = full64(&mut r);
                },
            );
        }
    }

    // An allocation that failed (the game goes on with a null modifier): the words land where the
    // old body put them, and no object is made there.
    #[test]
    fn a_null_follower_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0034_51c0);
        assert!(spline_modifier_init_path(&mut c, 0, 0x102).is_ok());
        assert!(c.live_object::<PathFollower>(0).is_none());
        assert_eq!(c.bus.read32(0), 0x102);
    }

    // --- Debounce_v36. -------------------------------------------------------------------------
    // Straight line: whole incoming object pointer forwarded to ModObj_v36.

    pair_void!(
        old_debounce_v36,
        new_debounce_v36,
        ssx3_ee::s11::f_00342e78__generated,
        a_debounce_v36
    );

    #[test]
    fn debounce_v36_boundary() {
        const ENTRY: u32 = 0x0034_2e78;
        fakes::boundary(old_debounce_v36, new_debounce_v36, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_AddInstance. ---------------------------------------------------------------
    // Branches: model lookup no set / no ref / valid; group key match at any of 5 groups or no
    // match; with no matching group, the fallback scan over the 5 groups finds an unused group
    // (key word -1), keys it to the instance and adds there, or finds none and returns; empty
    // slot at any of 32 slots or none (all occupied) in both the matched and the fallback group;
    // group count <= 0 (GroupInit called) and > 0; divisor +0x114 zero (slot value 0) or non-zero
    // (Rand call and `rand % div` or `rand` when the reloaded divisor is zero); flags bit update;
    // count increment; whole id lane forwarded to GroupInit while its low word is stored in the
    // slot.

    pair_void!(
        old_crowd_add_instance,
        new_crowd_add_instance,
        ssx3_ee::s11::f_00343c60__generated,
        a_crowd_man3d_add_instance
    );

    #[test]
    fn crowd_man3d_add_instance_boundary() {
        const ENTRY: u32 = 0x0034_3c60;
        fakes::boundary(
            old_crowd_add_instance,
            new_crowd_add_instance,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let groups = F + 0x1000;
                let cell = F + 0x2000;
                let world = F + 0x2100;
                let sets = F + 0x2200;
                let set = F + 0x2300;
                let refs = F + 0x2400;
                let block = F + 0x2500;
                let key_ptr = F + 0x2600;
                fill(c, &mut r, groups, GROUP_TOTAL / 4);
                fill(c, &mut r, world, 0x20 / 4);
                fill(c, &mut r, sets, 0x20 / 4);
                fill(c, &mut r, set, 0x80 / 4);
                fill(c, &mut r, refs, 0x20 / 4);
                fill(c, &mut r, block, 0x100 / 4);
                fill(c, &mut r, key_ptr, 0x10 / 4);
                put32(c, GAME_GP + 0x16c8, cell);
                put32(c, cell, world);
                put32(c, world + WORLD_SETS, sets);

                let set_idx = (r.next_u32() % 4) as usize;
                let ref_idx = (r.next_u32() % 4) as usize;
                let id_word = ((ref_idx as u32) << 8) | set_idx as u32;
                let no_set = seed % 7 == 0;
                let no_ref = seed % 7 == 1;
                put32(c, sets + 4 * set_idx as u32, if no_set { 0 } else { set });
                put32(c, set + 0x1c, refs);
                let ref_word = if no_ref { 0 } else { (block >> 2) << 8 };
                put32(c, refs + 4 * ref_idx as u32, ref_word);
                put32(c, block + BLOCK_KEY_LIST, key_ptr);

                let have_group = seed % 6 != 0;
                let hit_group = ((seed / 7) % 5) as u32;
                let unused_idx = ((seed / 11) % 5) as u32;
                let make_unused = seed % 4 == 0 && !(have_group && unused_idx == hit_group);
                let key = (r.next_u32() & 0x00ff_fffe) | 1;
                put32(c, key_ptr, (key << 8) | (r.next_u32() & 0xff));
                for i in 0..GROUP_COUNT {
                    let group = groups + i * GROUP_SIZE;
                    put32(
                        c,
                        group + GROUP_KEY,
                        if have_group && i == hit_group {
                            key
                        } else if make_unused && i == unused_idx {
                            u32::MAX
                        } else {
                            (r.next_u32() & 0x00ff_fffe) | 0x0100_0001
                        },
                    );
                    put32(
                        c,
                        group + GROUP_COUNT_FIELD,
                        match (seed / 3 + i) % 5 {
                            0 => 0,
                            1 => 0xffff_ffff,
                            2 => 0x8000_0000,
                            _ => r.next_u32() & 0x7f,
                        },
                    );
                    let empty_slot = if seed % 9 == 0 {
                        None
                    } else {
                        Some((seed / 2) % SLOT_COUNT)
                    };
                    for slot in 0..SLOT_COUNT {
                        let id_at = group + GROUP_SLOTS + slot * SLOT_STRIDE;
                        let value_at = group + GROUP_VALUE_BASE + slot * SLOT_STRIDE;
                        let v = if empty_slot == Some(slot) {
                            u32::MAX
                        } else {
                            let x = r.next_u32();
                            if x == u32::MAX { 0 } else { x }
                        };
                        put32(c, id_at, v);
                        put32(c, value_at, r.next_u32());
                    }
                    put32(
                        c,
                        group + GROUP_DIVISOR,
                        match (seed / 5 + i) % 6 {
                            0 => 0,
                            1 => 1,
                            2 => 3,
                            3 => 0x8000_0000,
                            4 => 0xffff_ffff,
                            _ => r.next_u32() & 0x7f,
                        },
                    );
                }
                put64(c, CFG_RAND, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | groups as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id_word as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_RemoveInstance. ------------------------------------------------------------
    // Branches: model lookup no set / no ref / valid; group key match at any of 5 groups or no
    // match; slot id match at any of 32 slots or none; 64-bit id-lane comparison (including
    // non-sign-extended high halves that match no slot); count after decrement positive (no free)
    // or zero/negative (CrowdMan3d_GroupFreeMeshes then CrowdMan3d_GroupReset); flags bit update;
    // slot id set to -1. The second lookup's null branch is unreachable with a fixed world
    // because the first lookup must have succeeded to match a group key; its computation is
    // shared with the first lookup's helper.

    pair_void!(
        old_crowd_remove_instance,
        new_crowd_remove_instance,
        ssx3_ee::s11::f_00343f38__generated,
        a_crowd_man3d_remove_instance
    );

    #[test]
    fn crowd_man3d_remove_instance_boundary() {
        const ENTRY: u32 = 0x0034_3f38;
        fakes::boundary(
            old_crowd_remove_instance,
            new_crowd_remove_instance,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let groups = F + 0x1000;
                let cell = F + 0x2000;
                let world = F + 0x2100;
                let sets = F + 0x2200;
                let set = F + 0x2300;
                let refs = F + 0x2400;
                let block = F + 0x2500;
                let key_ptr = F + 0x2600;
                fill(c, &mut r, groups, GROUP_TOTAL / 4);
                fill(c, &mut r, world, 0x20 / 4);
                fill(c, &mut r, sets, 0x20 / 4);
                fill(c, &mut r, set, 0x80 / 4);
                fill(c, &mut r, refs, 0x20 / 4);
                fill(c, &mut r, block, 0x100 / 4);
                fill(c, &mut r, key_ptr, 0x10 / 4);
                put32(c, GAME_GP + 0x16c8, cell);
                put32(c, cell, world);
                put32(c, world + WORLD_SETS, sets);

                let set_idx = (r.next_u32() % 4) as usize;
                let ref_idx = (r.next_u32() % 4) as usize;
                let id_word = ((ref_idx as u32) << 8) | set_idx as u32;
                let no_set = seed % 7 == 0;
                let no_ref = seed % 7 == 1;
                put32(c, sets + 4 * set_idx as u32, if no_set { 0 } else { set });
                put32(c, set + 0x1c, refs);
                let ref_word = if no_ref { 0 } else { (block >> 2) << 8 };
                put32(c, refs + 4 * ref_idx as u32, ref_word);
                put32(c, block + BLOCK_KEY_LIST, key_ptr);

                let have_group = seed % 6 != 0;
                let hit_group = ((seed / 7) % 5) as u32;
                let key = (r.next_u32() & 0x00ff_fffe) | 1;
                put32(c, key_ptr, (key << 8) | (r.next_u32() & 0xff));
                let id_full = match seed % 5 {
                    0 => (1u64 << 32) | id_word as u64,
                    1 => 0xffff_ffff_0000_0000u64 | id_word as u64,
                    _ => sx(id_word),
                };
                let can_match_slot = id_full == sx(id_word);
                for i in 0..GROUP_COUNT {
                    let group = groups + i * GROUP_SIZE;
                    put32(
                        c,
                        group + GROUP_KEY,
                        if have_group && i == hit_group {
                            key
                        } else {
                            (r.next_u32() & 0x00ff_fffe) | 0x0100_0001
                        },
                    );
                    put32(
                        c,
                        group + GROUP_COUNT_FIELD,
                        match (seed / 3 + i) % 6 {
                            0 => 0,
                            1 => 1,
                            2 => 2,
                            3 => 0x8000_0001,
                            4 => 0x7fff_ffff,
                            _ => r.next_u32(),
                        },
                    );
                    let hit_slot = if seed % 9 == 0 {
                        None
                    } else {
                        Some((seed / 2) % SLOT_COUNT)
                    };
                    for slot in 0..SLOT_COUNT {
                        let id_at = group + GROUP_SLOTS + slot * SLOT_STRIDE;
                        let v = if can_match_slot && hit_slot == Some(slot) {
                            id_word
                        } else {
                            let x = r.next_u32();
                            if x == id_word { x ^ 1 } else { x }
                        };
                        put32(c, id_at, v);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | groups as u64;
                c.g[A1][0] = id_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- CrowdMan3d_GroupFree. -----------------------------------------------------------------
    // Straight line: tail call `CrowdMan3d_GroupFreeMeshes` with the whole incoming pointer; the
    // callee's whole v0 is preserved.

    pair_u64!(
        old_crowd_group_free,
        new_crowd_group_free,
        ssx3_ee::s11::f_00344348__generated,
        a_crowd_man3d_group_free
    );

    #[test]
    fn crowd_man3d_group_free_boundary() {
        const ENTRY: u32 = 0x0034_4348;
        fakes::boundary(
            old_crowd_group_free,
            new_crowd_group_free,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let group = F + 0x1000;
                fill(c, &mut r, group, 0x40 / 4);
                put64(c, CFG_RET, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | group as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
