//! `debouncenode_3` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-debouncenode-3`): the 3D crowd group mesh build/free/remove/render bodies and
//! the second conveyor constructor.
//!
//! The crowd groups, their model/instance lookup tables, mesh records, material lists and the
//! stream vtable stay in guest RAM at their original layouts (named offsets below) because
//! register-level code still reads them. Calls into code that is still register-level go through
//! `call_full` by address with whole 64-bit argument lanes (same-unit calls included), so the call
//! logs match the generated bodies'.
//!
//! `SplineModifier_IsPathVisible` (0x0034_5320) is native: the path's track record is resolved
//! through the world's model-set tables, its two box corners go through the shared
//! graphics-manager box test (`deadfadenode::view_cull`), whose view-data buffer is a
//! `with_stack` buffer of the old frame's size (`0x60` bytes) lent to the slot-43 and slot-93
//! calls and not read back.
//!
//! Floats: `CrowdMan3d_GroupRender` only copies the raw float `1.0f` bits into `f12` for the
//! multi-instance draw slot; no arithmetic is performed. Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers, stale argument registers for callees that
//! ignore them, incidental `v0` leftovers on void paths, and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due). The
//! `self+0x118` material-state pointer passed to `EA_MemSet` and the draw slots is a live guest
//! object field, not a private stack buffer. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::deadfadenode::{GP_GRAPHICS, RENDER_FRAME, view_cull, with_stack, write_boxes};
use crate::debouncenode::{
    CrowdGroup3d, check_material_count, group_count, group_mode, group_slots,
};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_intersect::object_call_helpers::PathFollower;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const INTERSECT_INFO_CLEAR: u32 = 0x0035_13d0;
const INTERSECT_INFO_RESET_MATRIX: u32 = 0x0036_12c0;
const INTERSECT_INFO_SET_SOURCE: u32 = 0x0035_1398;
const CROWD_GROUP_BUILD_MATRICES: u32 = 0x0034_4aa0;
const MEM_FILL: u32 = 0x003e_6448;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const CROWD_GROUP_FREE_MESHES: u32 = 0x0034_4800;
const CROWD_GROUP_RESET: u32 = 0x0034_42e0;
const CROWD_GROUP_SET_MESH_FRAME: u32 = 0x0034_4730;
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;

// --- Layout and constants. ---------------------------------------------------------------------

/// `gp + 0x2a90`: the crowd manager/table whose `+0x10d8` holds the renderer object.
const GP_CROWD_TABLE: u32 = 0x2a90;
const CROWD_TABLE_GRAPHICS: u32 = 0x10d8;
/// `gp + 0x16c8`: the world pointer.
const GP_WORLD: u32 = 0x16c8;
/// World object: the instance lookup table at `+8`; its entries hold the refs table at `+0x1c`.
const WORLD_SETS: u32 = 0x08;
const SET_REFS: u32 = 0x1c;
/// A model set's reference table (`SplineModifier_IsPathVisible`'s lookup).
const PATH_SET_REFS: u32 = 0x44;
/// An instance record's model definition pointer at `+0x80` and material list at `+0x94`.
const INSTANCE_MODEL: u32 = 0x80;
const INSTANCE_MATERIALS: u32 = 0x94;
/// Model definition: mesh count at `+4`, hierarchy records at `+8`, animation time at `+0x14`.
const MODEL_MESH_COUNT: u32 = 0x04;
const MODEL_HIERARCHY: u32 = 0x08;
const MODEL_ANIM_TIME: u32 = 0x14;
/// Mesh hierarchy records: 0x10 bytes each, the animation record pointer at `+8`.
const MESH_ENTRY_STRIDE: u32 = 0x10;
const MESH_ENTRY_ANIM: u32 = 0x08;
/// An animated mesh record: 0xd0 bytes each, vtable pointer at `+0x84`.
const MESH_RECORD_STRIDE: u32 = 0xd0;
const MESH_RECORD_VTABLE: u32 = 0x84;
const MESH_VTABLE_DELTA: u32 = 0x08;
const MESH_VTABLE_FN: u32 = 0x0c;
const MESH_UPDATE_DELTA: u32 = 0x10;
const MESH_UPDATE_FN: u32 = 0x14;
/// The count word sits 0x10 bytes before the record array pointer.
const MESH_ARRAY_COUNT_BACK: u32 = 0x10;
/// The two mesh-animation vtable constants installed around the record init/reset calls.
const MESH_VTABLE_A: u32 = 0x0049_0af0;
const MESH_VTABLE_B: u32 = 0x0049_0ad0;
/// Allocation names/flags for the mesh padding block and the mesh record array.
const ALLOC_PAD_NAME: u64 = 0x0048_e758;
const ALLOC_MESH_NAME: u64 = 0x0048_e768;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const ALLOC_MESH_EXTRA: u32 = 0x10;

/// Crowd group block fields.
#[cfg(test)]
const GROUP_MODEL_ID: u32 = 0x04;
const GROUP_SLOTS: u32 = 0x0c;
const GROUP_SLOT_STRIDE: u32 = 0x08;
const GROUP_SLOT_COUNT: u32 = 32;
const GROUP_TOTAL: u32 = 0x118;
const GROUP_PTRS: u32 = 0x11c;
const GROUP_SLOT_LIST: u32 = 0x13c;
const GROUP_SLOT_LIST_STRIDE: u32 = 0x14;
const GROUP_SLOT_FC: u32 = 0x0c;
#[cfg(test)]
const GROUP_BUF: u32 = 0x1e8;
#[cfg(test)]
const GROUP_MESHES: u32 = 0x1ec;
#[cfg(test)]
const GROUP_RENDER_INSTANCES: u32 = 0x114;
const GROUP_RENDER_MATERIALS: u32 = 0x118;
#[cfg(test)]
const GROUP_RENDER_MATRICES: u32 = 0x1e8;
const GROUP_FILL_LEN: u32 = 0xc4;

/// Material list/items: count at `+0`, item pointers inline from `+4`; an item's `fC` at
/// `+0x0c`, data pointer at `+0x10`; the data block's first word is the first material and its
/// `u16` variant sits at `+4`.
const LIST_ITEMS: u32 = 0x04;
const ITEM_FC: u32 = 0x0c;
const ITEM_DATA: u32 = 0x10;
const ITEM_VALUE_OFFSET: u32 = 0x04;
const SLOT_ID_OFFSET: u32 = 0x02;

/// `CrowdMan3d_GroupRender` lookup/model flag layout.
const MODEL_FLAG: u32 = 0x7d;
const MODEL_TYPE: u32 = 0x7e;
const WORLD_TYPE_OFFSET: u32 = 0x24;
const WORLD_SLOT_OFFSET: u32 = 0x3f0;
const RENDER_MULTI_DELTA: u32 = 0x2f8;
const RENDER_MULTI_FN: u32 = 0x2fc;
const RENDER_SINGLE_DELTA: u32 = 0x300;
const RENDER_SINGLE_FN: u32 = 0x304;
const FLOAT_ONE_BITS: u32 = 0x3f80_0000;

/// `Conveyor_ctor_2` block and stream slot.
const NODE_VTABLE: u32 = 0x0c;
const CONVEYOR_VTABLE_VALUE: u32 = 0x0049_0570;
const CONVEYOR_BLOCK: u32 = 0x1c;
const CONVEYOR_BLOCK_LEN: u64 = 0x2c;
const STREAM_SLOT_DELTA: u32 = 0x10;
const STREAM_SLOT_FN: u32 = 0x14;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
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

// --- CrowdMan3d_GroupCreateMeshes (0x3443a8). -------------------------------------------------

/// `void CrowdMan3d_GroupCreateMeshes(CrowdGroup* self)` (0x003443a8): look up the instance
/// record from `self+4`, cache its model and animation period, allocate the mesh padding block
/// (`mesh_count * 0x40`) and the active mesh record array (`n_active * 0xd0 + 0x10`), initialise
/// and update the records, build the material pointer/slot tables and zero/fill the 0xc4-byte
/// material state (`self+0x118`).
pub fn crowd_man3d_group_create_meshes(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let world_obj = rd32(c, world as u32);
    let model_id = c.read_object::<CrowdGroup3d, _>(this, |g| g.model_id) as u32;
    let sets = rd32(c, world_obj.wrapping_add(WORLD_SETS));
    let set_index = (model_id & 0xff).wrapping_shl(2);
    let entry = rd32(c, sets.wrapping_add(set_index));
    let instance = if entry == 0 {
        0
    } else {
        let refs = rd32(c, entry.wrapping_add(SET_REFS));
        let ref_index = (model_id >> 8).wrapping_shl(2);
        let word = rd32(c, refs.wrapping_add(ref_index));
        let offset = word >> 8;
        if offset != 0 {
            offset.wrapping_shl(2)
        } else {
            0
        }
    };

    let anim_model = rd32(c, instance.wrapping_add(INSTANCE_MODEL));
    c.object::<CrowdGroup3d>(this).model = anim_model;
    let period = rd32(c, anim_model.wrapping_add(MODEL_ANIM_TIME));
    c.object::<CrowdGroup3d>(this).period = period;

    let mesh_count_full = c.lw(anim_model.wrapping_add(MODEL_MESH_COUNT));
    let pad_size = sx((mesh_count_full as u32).wrapping_shl(6));
    let pad = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [pad_size, ALLOC_PAD_NAME, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.object::<CrowdGroup3d>(this).matrices = pad as u32;

    let model = c.read_object::<CrowdGroup3d, _>(this, |g| g.model);
    let mut hierarchy_full = c.lw(model.wrapping_add(MODEL_HIERARCHY));
    c.object::<CrowdGroup3d>(this).anim_count = 0;
    let initial_count = c.lw(model.wrapping_add(MODEL_MESH_COUNT));
    let mut scanned: u64 = 0;
    if (initial_count as i64) > 0 {
        loop {
            let anim = c.lw((hierarchy_full as u32).wrapping_add(MESH_ENTRY_ANIM));
            if anim != 0 {
                let g = c.object::<CrowdGroup3d>(this);
                g.anim_count = g.anim_count.wrapping_add(1);
            }
            let count = c.lw(model.wrapping_add(MODEL_MESH_COUNT));
            scanned = sx((scanned as u32).wrapping_add(1));
            let more = (scanned as i64) < (count as i64);
            hierarchy_full = sx((hierarchy_full as u32).wrapping_add(MESH_ENTRY_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0034_4490);
            }
        }
    }

    let n_active = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.anim_count) as u32);
    if n_active == 0 {
        c.object::<CrowdGroup3d>(this).mesh_records = 0;
    } else {
        let array_size = sx((n_active as u32)
            .wrapping_mul(MESH_RECORD_STRIDE)
            .wrapping_add(ALLOC_MESH_EXTRA));
        let array_base = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [array_size, ALLOC_MESH_NAME, ALLOC_FLAGS, 0, 0, 0, 0, 0],
        )?;
        let meshes = (array_base as u32).wrapping_add(ALLOC_MESH_EXTRA);
        wr32(c, array_base as u32, n_active as u32);
        let mut record = meshes;
        let mut remaining = sx((n_active as u32).wrapping_sub(1));
        loop {
            wr32(c, record.wrapping_add(MESH_RECORD_VTABLE), MESH_VTABLE_A);
            call_full(
                c,
                INTERSECT_INFO_CLEAR,
                [record as u64, 0, 0, 0, 0, 0, 0, 0],
            )?;
            remaining = sx((remaining as u32).wrapping_sub(1));
            wr32(c, record.wrapping_add(MESH_RECORD_VTABLE), MESH_VTABLE_B);
            call_full(
                c,
                INTERSECT_INFO_RESET_MATRIX,
                [record as u64, 0, 0, 0, 0, 0, 0, 0],
            )?;
            let more = remaining != u64::MAX;
            record = record.wrapping_add(MESH_RECORD_STRIDE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0034_4510);
            }
        }
        c.object::<CrowdGroup3d>(this).mesh_records = meshes;
    }

    // Give each active mesh record its source animation pointer.
    let model = c.read_object::<CrowdGroup3d, _>(this, |g| g.model);
    let mesh_count_full = c.lw(model.wrapping_add(MODEL_MESH_COUNT));
    let mut entry_full = c.lw(model.wrapping_add(MODEL_HIERARCHY));
    if (mesh_count_full as i64) > 0 {
        let mut active_offset: u32 = 0;
        let mut i: u64 = 0;
        loop {
            let anim = c.lw((entry_full as u32).wrapping_add(MESH_ENTRY_ANIM));
            if anim != 0 {
                let meshes = c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records);
                let dst = sx(meshes.wrapping_add(active_offset));
                active_offset = active_offset.wrapping_add(MESH_RECORD_STRIDE);
                call_full(
                    c,
                    INTERSECT_INFO_SET_SOURCE,
                    [dst as u64, anim, 0, 0, 0, 0, 0, 0],
                )?;
            }
            let model = c.read_object::<CrowdGroup3d, _>(this, |g| g.model);
            i = sx((i as u32).wrapping_add(1));
            let count = c.lw(model.wrapping_add(MODEL_MESH_COUNT));
            let more = (i as i64) < (count as i64);
            entry_full = sx((entry_full as u32).wrapping_add(MESH_ENTRY_STRIDE));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0034_4558);
            }
        }
    }

    // Advance every active mesh record with the group's animation time in f12.
    let n_active_now = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.anim_count) as u32);
    if (n_active_now as i64) > 0 {
        let mut i: u64 = 0;
        let mut record_offset: u32 = 0;
        let mut meshes = c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records);
        loop {
            i = sx((i as u32).wrapping_add(1));
            c.f[12] = c.read_object::<CrowdGroup3d, _>(this, |g| g.time);
            let frame = meshes.wrapping_add(record_offset);
            let vt = rd32(c, frame.wrapping_add(MESH_RECORD_VTABLE));
            record_offset = record_offset.wrapping_add(MESH_RECORD_STRIDE);
            let delta = c.lh(vt.wrapping_add(MESH_UPDATE_DELTA));
            let target = rd32(c, vt.wrapping_add(MESH_UPDATE_FN));
            let this_arg = sx(frame.wrapping_add(delta as u32));
            call_full(c, target, [this_arg as u64, 0, 0, 0, 0, 0, 0, 0])?;
            let count = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.anim_count) as u32);
            let more = (i as i64) < (count as i64);
            if !more {
                break;
            }
            meshes = c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records);
            if event_due(c) {
                deliver_event_here(c, 0x0034_45a0);
            }
        }
    }

    call_full(
        c,
        CROWD_GROUP_BUILD_MATRICES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.object::<CrowdGroup3d>(this).mode = 0;
    let list = rd32(c, instance.wrapping_add(INSTANCE_MATERIALS));
    let list_count_full = c.lw(list);
    c.object::<CrowdGroup3d>(this).material_count = list_count_full as i32;
    if !check_material_count(c, list_count_full as i32, 0x0034_43a8) {
        return Ok(());
    }
    if (list_count_full as i64) > 0 {
        let list_ptr = rd32(c, instance.wrapping_add(INSTANCE_MATERIALS));
        let item0 = rd32(c, list_ptr.wrapping_add(LIST_ITEMS));
        let mut data = rd32(c, item0.wrapping_add(ITEM_DATA));
        let mut index: u32 = 0;
        loop {
            if data != 0 {
                let first = rd32(c, data);
                c.object::<CrowdGroup3d>(this).mode = first;
                break;
            }
            let count = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.material_count) as u32);
            if event_due(c) {
                deliver_event_here(c, 0x0034_4608);
            }
            index = index.wrapping_add(1);
            let more = (sx(index) as i64) < (count as i64);
            let offset = index.wrapping_shl(2);
            if !more {
                break;
            }
            let item_addr = list_ptr.wrapping_add(offset);
            let item = rd32(c, item_addr.wrapping_add(LIST_ITEMS));
            data = rd32(c, item.wrapping_add(ITEM_DATA));
        }
    }

    // The fill writes the material block as guest bytes.
    c.release_object(this);
    let fill_target = sx(this.wrapping_add(GROUP_TOTAL));
    call_full(
        c,
        MEM_FILL,
        [fill_target as u64, 0, GROUP_FILL_LEN as u64, 0, 0, 0, 0, 0],
    )?;
    let material_count = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.material_count) as u32);
    wr32(c, this.wrapping_add(GROUP_TOTAL), material_count as u32);
    if (material_count as i64) <= 0 {
        return Ok(());
    }

    let ptrs_base = this.wrapping_add(GROUP_PTRS);
    let slots_base = this.wrapping_add(GROUP_SLOT_LIST);
    let mut index: u32 = 0;
    let mut list_ptr = rd32(c, instance.wrapping_add(INSTANCE_MATERIALS));
    loop {
        let a0 = index.wrapping_shl(2);
        let list_entry = list_ptr.wrapping_add(a0);
        let item = rd32(c, list_entry.wrapping_add(LIST_ITEMS));
        let data = rd32(c, item.wrapping_add(ITEM_DATA));
        let scaled = index.wrapping_mul(GROUP_SLOT_LIST_STRIDE);
        let empty = data == 0;
        let next_index = sx(index.wrapping_add(1));
        if empty {
            let ptr_slot = ptrs_base.wrapping_add(a0);
            wr32(c, ptr_slot, item);
        } else {
            let ptr_slot = ptrs_base.wrapping_add(a0);
            let slot = this.wrapping_add(scaled.wrapping_add(GROUP_SLOT_LIST));
            wr32(c, ptr_slot, slot);
            let fc = rd32(c, item.wrapping_add(ITEM_FC));
            wr32(c, slot.wrapping_add(GROUP_SLOT_FC), fc);
            let mut ids = slots_base.wrapping_add(SLOT_ID_OFFSET);
            let mut j: u32 = 2;
            loop {
                c.sh(ids, u64::MAX);
                j = j.wrapping_sub(1);
                let more = (sx(j) as i64) >= 0;
                ids = ids.wrapping_add(2);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_46a8);
                }
            }
            let data_ptr = rd32(c, item.wrapping_add(ITEM_DATA));
            let slot2 = this.wrapping_add(scaled);
            let value = c.lhu(data_ptr.wrapping_add(ITEM_VALUE_OFFSET)) as u16;
            wr16(c, slot2.wrapping_add(GROUP_SLOT_LIST), value);
        }
        let count = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.material_count) as u32);
        let more = (next_index as i64) < (count as i64);
        index = next_index as u32;
        if !more {
            break;
        }
        list_ptr = rd32(c, instance.wrapping_add(INSTANCE_MATERIALS));
        if event_due(c) {
            deliver_event_here(c, 0x0034_4668);
        }
    }
    Ok(())
}

// --- CrowdMan3d_GroupFreeMeshes (0x344800). ---------------------------------------------------

/// `void CrowdMan3d_GroupFreeMeshes(CrowdGroup* g)` (0x00344800): call the `+0x84` vtable slot
/// (`delta` at `+8`, fn at `+0xc`) of every mesh record with `a1 = 0`, free the record array
/// (`meshes - 0x10`) with `EA_MemFree`, free the `+0x1e8` block when non-null, and clear
/// `+0x1e8`/`+0x1ec`.
pub fn crowd_man3d_group_free_meshes(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let meshes_full = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records));
    if meshes_full != 0 {
        let meshes = meshes_full as u32;
        let count = c.lw(meshes.wrapping_sub(MESH_ARRAY_COUNT_BACK));
        let product = (count as u32).wrapping_mul(MESH_RECORD_STRIDE);
        let end_full = sx(meshes.wrapping_add(product));
        if meshes_full == end_full {
            let ptr = c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records);
            let base = sx(ptr.wrapping_sub(MESH_ARRAY_COUNT_BACK));
            call_full(c, EA_MEM_FREE, [base as u64, 0, 0, 0, 0, 0, 0, 0])?;
        } else {
            let mut record = end_full.wrapping_sub(MESH_RECORD_STRIDE as u64);
            loop {
                let vt = rd32(c, (record as u32).wrapping_add(MESH_RECORD_VTABLE));
                let delta = c.lh(vt.wrapping_add(MESH_VTABLE_DELTA));
                let target = rd32(c, vt.wrapping_add(MESH_VTABLE_FN));
                let this_arg = sx((record as u32).wrapping_add(delta as u32));
                call_full(c, target, [this_arg as u64, 0, 0, 0, 0, 0, 0, 0])?;
                let meshes_now = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records));
                let more = meshes_now != record;
                record = sx((record as u32).wrapping_sub(MESH_RECORD_STRIDE));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_4838);
                }
            }
            let ptr = c.read_object::<CrowdGroup3d, _>(this, |g| g.mesh_records);
            let base = sx(ptr.wrapping_sub(MESH_ARRAY_COUNT_BACK));
            call_full(c, EA_MEM_FREE, [base as u64, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    let block = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.matrices));
    if block != 0 {
        call_full(c, EA_MEM_FREE, [block, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let g = c.object::<CrowdGroup3d>(this);
    g.matrices = 0;
    g.mesh_records = 0;
    Ok(())
}

// --- SplineModifier_IsPathVisible (0x345320). --------------------------------------------------

/// `bool SplineModifier_IsPathVisible(PathFollower* self)` (0x345320, `cSpline_isVisible`):
/// `self->get()` resolves the follower's path id (`sets[ref & 0xff]`, then
/// `refs[ref >> 8] >> 8 << 2`, or 0 when either is missing) to a record whose floats at `+4..+0x18`
/// are the path's box; the graphics manager's box test must not cull it.
pub fn spline_modifier_is_path_visible(c: &mut Cpu, this: u32) -> R<bool> {
    let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])? as u32;
    let world = rd32(c, cell);
    let key = c.read_object(this, |f: &PathFollower| f.id);
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set = rd32(c, sets.wrapping_add((key & 0xff) << 2));
    let record = if set == 0 {
        0
    } else {
        let refs = rd32(c, set.wrapping_add(PATH_SET_REFS));
        (rd32(c, refs.wrapping_add((key >> 8) << 2)) >> 8) << 2
    };
    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS));
    with_stack(c, RENDER_FRAME, |c, buf| {
        let mut b = [0u32; 6];
        for (i, w) in b.iter_mut().enumerate() {
            *w = rd32(c, record.wrapping_add(4 + 4 * i as u32));
        }
        write_boxes(c, buf, [b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        Ok(view_cull(c, gfx, buf)? ^ 1 != 0)
    })
}

// --- CrowdMan3d_GroupRemoveSection (0x344898). ------------------------------------------------

/// `void CrowdMan3d_GroupRemoveSection(CrowdGroup* g, u8 section)` (0x00344898): scan the 32
/// 8-byte slots at `g+0xc`; for each key whose low byte equals `section`, scan the slots from
/// the start for a matching key, look the key's record up through the world tables, set its
/// `+8` flags to `(flags & !4) | 2`, clear the matching slot key to -1, decrement the group count
/// at `g+0` and free/reset the group when it is no longer positive.
pub fn crowd_man3d_group_remove_section(c: &mut Cpu, this_full: u64, section_full: u64) -> R<()> {
    let this = this_full as u32;
    // The slots are taken once unless GroupReset clears the whole set; ordinary clears are
    // mirrored into this copy.
    let mut slots = group_slots(c, this);
    let mut index: u64 = 0;
    while (index as i64) < GROUP_SLOT_COUNT as i64 {
        let next_index = sx((index as u32).wrapping_add(1));
        let key_full = sx(slots[index as usize][0]);
        let matches =
            key_full != u64::MAX && u64::from(slots[index as usize][0] as u8) == section_full;
        if matches {
            let mut scan_ptr = this.wrapping_add(GROUP_SLOTS);
            let mut counter: u32 = 0;
            loop {
                counter = counter.wrapping_add(1);
                let scan_idx =
                    ((scan_ptr - this.wrapping_add(GROUP_SLOTS)) / GROUP_SLOT_STRIDE) as usize;
                let scan_key = sx(slots[scan_idx][0]);
                if scan_key == key_full {
                    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
                    let world_obj = rd32(c, world as u32);
                    let sets = rd32(c, world_obj.wrapping_add(WORLD_SETS));
                    let byte = (key_full as u32) & 0xff;
                    let entry = rd32(c, sets.wrapping_add(byte.wrapping_shl(2)));
                    let record = if entry != 0 {
                        let refs = rd32(c, entry.wrapping_add(SET_REFS));
                        let ref_index = ((key_full as u32) >> 8).wrapping_shl(2);
                        let word = rd32(c, refs.wrapping_add(ref_index));
                        let offset = word >> 8;
                        if offset != 0 {
                            offset.wrapping_shl(2)
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    let flags = (rd32(c, record.wrapping_add(0x08)) & 0xffff_fffb) | 2;
                    wr32(c, record.wrapping_add(0x08), flags);
                    c.object::<CrowdGroup3d>(this).slots[scan_idx][0] = u32::MAX;
                    slots[scan_idx][0] = u32::MAX;
                    let count = group_count(c, this).wrapping_sub(1);
                    c.object::<CrowdGroup3d>(this).count = count;
                    let still_positive = count > 0;
                    if !still_positive {
                        call_full(c, CROWD_GROUP_FREE_MESHES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
                        call_full(c, CROWD_GROUP_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
                        slots = group_slots(c, this);
                    }
                    break;
                }
                let more = (sx(counter) as i64) < GROUP_SLOT_COUNT as i64;
                scan_ptr = scan_ptr.wrapping_add(GROUP_SLOT_STRIDE);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_4910);
                }
            }
        }
        index = next_index;
        if (index as i64) < GROUP_SLOT_COUNT as i64 && event_due(c) {
            deliver_event_here(c, 0x0034_48d0);
        }
    }
    Ok(())
}

// --- CrowdMan3d_GroupRender (0x344e18). ------------------------------------------------------

/// `void CrowdMan3d_GroupRender(CrowdGroup* self)` (0x00344e18): for each of the 32 slots walk
/// the world's two-level model table, check the model's flag/type tables, and draw through the
/// renderer's `+0x2f8/+0x2fc` slot (with `GroupSetMeshFrame`, `f12 = 1.0f`, materials at
/// `self+0x118`, `t0 = self+0x1e8`) when the group has two or more instances, or the
/// `+0x300/+0x304` slot otherwise.
pub fn crowd_man3d_group_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    // The renderer reads the material block and the matrix buffer through their addresses.
    c.sync_object(this);
    let slots = group_slots(c, this);
    let mut slot_index: u32 = 0;
    let gp = c.g[GP][0] as u32;
    let manager = c.lw(gp.wrapping_add(GP_CROWD_TABLE)) as u32;
    let mut remaining: u32 = GROUP_SLOT_COUNT - 1;
    loop {
        let ref_full = sx(slots[slot_index as usize][0]);
        if ref_full == u64::MAX {
            slot_index = slot_index.wrapping_add(1);
        } else {
            let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
            let world_obj = rd32(c, world as u32);
            let ref_word = ref_full;
            let sets = rd32(c, world_obj.wrapping_add(WORLD_SETS));
            let set_index = ((ref_word as u32) & 0xff).wrapping_shl(2);
            let entry = rd32(c, sets.wrapping_add(set_index));
            let model = if entry == 0 {
                0
            } else {
                let refs = rd32(c, entry.wrapping_add(SET_REFS));
                let ref_index = ((ref_word as u32) >> 8).wrapping_shl(2);
                let word = rd32(c, refs.wrapping_add(ref_index));
                let offset = word >> 8;
                if offset != 0 {
                    offset.wrapping_shl(2)
                } else {
                    0
                }
            };
            let model_full = sx(model);
            let world_ptr = c.lw(gp.wrapping_add(GP_WORLD)) as u32;
            let flag = c.lbu(model.wrapping_add(MODEL_FLAG)) as u64;
            let world_obj2 = c.lw(world_ptr) as u32;
            let loaded = if flag == 0xff {
                true
            } else {
                let flag_addr = world_obj2.wrapping_add((flag as u32).wrapping_shl(3));
                let type_flags = rd32(c, flag_addr.wrapping_add(WORLD_TYPE_OFFSET));
                if (type_flags ^ 6) != 0 {
                    false
                } else {
                    let model_type = c.lh(model.wrapping_add(MODEL_TYPE)) as i32;
                    let scaled = model_type.wrapping_mul(0x18) as u32;
                    let slot_addr = world_obj2.wrapping_add(scaled);
                    let slot_val = c.lw(slot_addr.wrapping_add(WORLD_SLOT_OFFSET)) ^ 3;
                    slot_val < 1
                }
            };
            if !loaded {
                slot_index = slot_index.wrapping_add(1);
            } else {
                let instances = sx(group_mode(c, this));
                if (instances as i64) < 2 {
                    let gobj = rd32(c, manager.wrapping_add(CROWD_TABLE_GRAPHICS));
                    let delta = c.lh(gobj.wrapping_add(RENDER_SINGLE_DELTA));
                    let target = rd32(c, gobj.wrapping_add(RENDER_SINGLE_FN));
                    let draw_block = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.matrices));
                    let receiver = sx(manager.wrapping_add(delta as u32));
                    call_full(
                        c,
                        target,
                        [receiver as u64, model_full, draw_block, 0, 0, 0, 0, 0],
                    )?;
                    slot_index = slot_index.wrapping_add(1);
                } else {
                    let slot_arg = sx(slots[slot_index as usize][1]);
                    call_full(
                        c,
                        CROWD_GROUP_SET_MESH_FRAME,
                        [this_full, slot_arg, 0, 0, 0, 0, 0, 0],
                    )?;
                    let gobj = rd32(c, manager.wrapping_add(CROWD_TABLE_GRAPHICS));
                    c.f[12] = FLOAT_ONE_BITS;
                    let delta = c.lh(gobj.wrapping_add(RENDER_MULTI_DELTA));
                    let target = rd32(c, gobj.wrapping_add(RENDER_MULTI_FN));
                    let materials = sx(this.wrapping_add(GROUP_RENDER_MATERIALS));
                    let model_arg3 = sx((model_full as u32).wrapping_add(0x10));
                    let draw_block = sx(c.read_object::<CrowdGroup3d, _>(this, |g| g.matrices));
                    let receiver = sx(manager.wrapping_add(delta as u32));
                    call_full(
                        c,
                        target,
                        [
                            receiver as u64,
                            model_full,
                            materials as u64,
                            model_arg3 as u64,
                            draw_block,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    slot_index = slot_index.wrapping_add(1);
                }
            }
        }
        remaining = remaining.wrapping_sub(1);
        let more = (sx(remaining) as i64) >= 0;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0034_4e50);
        }
    }
    Ok(())
}

// --- Conveyor_ctor_2 (0x003430d0). -----------------------------------------------------------

/// `void* Conveyor_ctor_2(self, unused, stream, a3)` (0x003430d0): construct the world object
/// (forwarding all four incoming lanes), install the conveyor vtable at `+0xc`, and call the
/// stream's slot at vtable `+0x10/+0x14` with `(stream + delta, self + 0x1c, 0x2c)`. Returns the
/// whole incoming `self`.
pub fn conveyor_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let stream = a2_full as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR_2,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(NODE_VTABLE), CONVEYOR_VTABLE_VALUE);
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_SLOT_DELTA));
    let target = rd32(c, vt.wrapping_add(STREAM_SLOT_FN));
    let receiver = sx(stream.wrapping_add(delta as u32));
    let buffer = sx(this.wrapping_add(CONVEYOR_BLOCK));
    call_full(
        c,
        target,
        [
            receiver as u64,
            buffer as u64,
            CONVEYOR_BLOCK_LEN,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(this_full)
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

fn a_crowd_man3d_group_create_meshes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_create_meshes(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_free_meshes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_free_meshes(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_remove_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_remove_section(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_crowd_man3d_group_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_man3d_group_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_spline_modifier_is_path_visible(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = spline_modifier_is_path_visible(c, arg(c, 0)) {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_conveyor_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = conveyor_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_43a8,
        a_crowd_man3d_group_create_meshes,
        "CrowdMan3d_GroupCreateMeshes",
    ),
    (
        0x0034_4800,
        a_crowd_man3d_group_free_meshes,
        "CrowdMan3d_GroupFreeMeshes",
    ),
    (
        0x0034_4898,
        a_crowd_man3d_group_remove_section,
        "CrowdMan3d_GroupRemoveSection",
    ),
    (
        0x0034_4e18,
        a_crowd_man3d_group_render,
        "CrowdMan3d_GroupRender",
    ),
    (0x0034_30d0, a_conveyor_ctor_2, "Conveyor_ctor_2"),
    (
        0x0034_5320,
        a_spline_modifier_is_path_visible,
        "SplineModifier_IsPathVisible",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::object_call_helpers::make_follower_live;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `debouncenode_3`).
    const GATE: u32 = DATA + 0x2b50;
    const MAGIC: u32 = 0x5e22_0006;

    // Fixture range: DATA + 0x360000 .. +0x380000.
    const F: u32 = DATA + 0x36_0000;
    const CFG: u32 = F + 0x0000;
    const CFG_WORLD_RET: u32 = CFG + 0x00;
    const CFG_ALLOC1: u32 = CFG + 0x08;
    const CFG_ALLOC2: u32 = CFG + 0x10;
    const CFG_ALLOC_IDX: u32 = CFG + 0x18;
    const CFG_CTOR_RET: u32 = CFG + 0x20;
    const CFG_RENDER_T0: u32 = CFG + 0x28;
    const CFG_RENDER_T1: u32 = CFG + 0x30;
    const CFG_RENDER_T2: u32 = CFG + 0x38;
    const RESULT: u32 = CFG + 0x80;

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

    macro_rules! void_fake {
        ($name:ident, $module:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$generated);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    void_fake!(fake_intersect_clear, s11, f_003513d0__generated);
    void_fake!(fake_intersect_reset_matrix, s12, f_003612c0__generated);
    void_fake!(fake_intersect_set_source, s11, f_00351398__generated);
    void_fake!(fake_build_matrices, s11, f_00344aa0__generated);
    void_fake!(fake_mem_fill, s14, f_003e6448__generated);
    void_fake!(fake_ea_mem_free, s10, f_00317e98__generated);
    void_fake!(fake_group_free_meshes, s11, f_00344800__generated);
    void_fake!(fake_set_mesh_frame, s11, f_00344730__generated);

    fn fake_group_reset(c: &mut Cpu) {
        use crate::debouncenode::crowd_man3d_group_reset;
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_group_reset),
                ssx3_ee::s11::f_003442e0__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        crowd_man3d_group_reset(c, this);
        // The generated caller scans the reset slots from RAM after this call.
        c.release_object(this);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_instance),
                ssx3_ee::s09::f_002d1bd8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_WORLD_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let idx = c.bus.read32(CFG_ALLOC_IDX);
        c.bus.write32(CFG_ALLOC_IDX, idx.wrapping_add(1));
        c.g[V0][0] = if idx == 0 {
            c.bus.read64(CFG_ALLOC1)
        } else {
            c.bus.read64(CFG_ALLOC2)
        };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_ctor_2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_ctor_2),
                ssx3_ee::s11::f_0034fb90__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_CTOR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn render_miss(c: &mut Cpu, target: u32) {
        if target == fakes::FAKE + 0x20 {
            let t0 = c.g[T0][0];
            let t1 = c.g[T1][0];
            let t2 = c.g[T2][0];
            c.bus.write64(CFG_RENDER_T0, t0);
            c.bus.write64(CFG_RENDER_T1, t1);
            c.bus.write64(CFG_RENDER_T2, t2);
        }
        fakes::fake_call(c, target);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BD8),
                fake_world_get_instance,
                prev_cell(fake_world_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003442E0),
                fake_group_reset,
                prev_cell(fake_group_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00344730),
                fake_set_mesh_frame,
                prev_cell(fake_set_mesh_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00344800),
                fake_group_free_meshes,
                prev_cell(fake_group_free_meshes),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00344AA0),
                fake_build_matrices,
                prev_cell(fake_build_matrices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FB90),
                fake_world_obj_ctor_2,
                prev_cell(fake_world_obj_ctor_2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351398),
                fake_intersect_set_source,
                prev_cell(fake_intersect_set_source),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003513D0),
                fake_intersect_clear,
                prev_cell(fake_intersect_clear),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003612C0),
                fake_intersect_reset_matrix,
                prev_cell(fake_intersect_reset_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_fill,
                prev_cell(fake_mem_fill),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x80 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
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

    // --- SplineModifier_IsPathVisible. ----------------------------------------------------------
    // Branches: World_GetInstance's whole 64-bit answer (high bits truncated); the model set
    // missing (record 0), the reference high bits zero (record 0) and a valid record; the cull test
    // answering 1 (culled), a value whose low word is 1 (visible: whole `v0` compared), 0 and the
    // default pointer. The view call gets the hidden out pointer that the cull test receives in a3
    // (stack pointers compare equal).

    const PV: u32 = F + 0x4000;
    const PV_CULL: u32 = PV;
    const PV_BND: u32 = PV + 0x100;
    const PV_WORLD: u32 = PV + 0x200;
    const PV_SETS: u32 = PV + 0x300;
    const PV_SET: u32 = PV + 0x400;
    const PV_REFS: u32 = PV + 0x500;
    const PV_BOX: u32 = PV + 0x600;
    const PV_SELF: u32 = PV + 0x700;
    const PV_GFX: u32 = PV + 0x800;
    const PV_VT: u32 = PV + 0x900;
    const PV_GOT_BOX: u32 = PV + 0x1000;
    const PV_CULL_FN: u32 = fakes::FAKE + 0x10;

    fn path_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == PV_CULL_FN {
            // The box is on the stack, which the comparison leaves out: keep what the test got.
            for (corner, out) in [(r[2] as u32, PV_GOT_BOX), (r[3] as u32, PV_GOT_BOX + 0x10)] {
                let bytes = c.bus.read_bytes(corner, 0x10);
                c.bus.write_bytes(out, &bytes);
            }
            match c.bus.read32(PV_CULL) {
                1 => return fakes::Map::AsWith(*r, 1),
                2 => return fakes::Map::AsWith(*r, 0x0000_0001_0000_0000),
                3 => return fakes::Map::AsWith(*r, 0),
                _ => {}
            }
        }
        fakes::Map::Keep
    }

    pair_u64!(
        old_is_path_visible,
        new_is_path_visible,
        |c: &mut Cpu| {
            c.release_object(PV_SELF);
            ssx3_ee::s11::f_00345320__generated(c);
        },
        a_spline_modifier_is_path_visible
    );

    #[test]
    fn spline_modifier_is_path_visible_boundary() {
        const ENTRY: u32 = 0x0034_5320;
        fakes::boundary_mapped(
            old_is_path_visible,
            new_is_path_visible,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put64(c, CFG_WORLD_RET, high_bits(&mut r, seed) | PV_BND as u64);
                put32(c, PV_BND, PV_WORLD);
                put32(c, PV_WORLD + 8, PV_SETS);
                let key = (seed % 3) | (seed / 3 % 3) << 8;
                put32(c, PV_SELF, key);
                if r.next_u32() % 2 == 0 {
                    make_follower_live(c, PV_SELF);
                }
                let set = if seed / 9 % 4 == 0 { 0 } else { PV_SET };
                put32(c, PV_SETS + 4 * (key & 0xff), set);
                put32(c, PV_SET + 0x44, PV_REFS);
                let word = if seed / 36 % 3 == 0 {
                    r.next_u32() & 0xff
                } else {
                    ((PV_BOX >> 2) << 8) | (r.next_u32() & 0xff)
                };
                put32(c, PV_REFS + 4 * (key >> 8), word);
                for i in 0..8u32 {
                    put32(c, PV_BOX + 4 * i, r.next_u32());
                }
                put32(c, GAME_GP + 0x2a90, PV_GFX);
                put32(c, PV_GFX + 0x10d8, PV_VT);
                for (off, f) in [(0x158u32, fakes::FAKE), (0x2e8, PV_CULL_FN)] {
                    put16(c, PV_VT + off, delta_for(seed + off, &mut r) as u16);
                    put32(c, PV_VT + off + 4, f);
                }
                put32(c, PV_CULL, seed % 4);
                c.g[A0][0] = high_bits(&mut r, seed / 2) | PV_SELF as u64;
            },
            path_map,
            &[],
        );
    }

    // --- CrowdMan3d_GroupCreateMeshes. --------------------------------------------------------
    // Branches: World_GetInstance cell -> world -> model table; set entry missing (fp = 0) vs
    // present; refs high byte zero (fp = 0) vs nonzero; mesh count < 0, 0, 1..3; hierarchy entries
    // with/without anim; n_active == 0 vs > 0 (record init/update loop); material-list count < 0,
    // 0, 1..3; first item data null (scan continues) vs non-null; item data null (ptrs[i] = item)
    // vs non-null (slot table + ptrs[i] = slot, fC, three slot ids); calls to
    // operator_new_named (padding + record array), IntersectInfo_Clear/ResetMatrix/SetSource,
    // the record update virtual, GroupBuildMatrices, EA_MemSet; whole pointer lanes.

    pair_void!(
        old_create_meshes,
        new_create_meshes,
        ssx3_ee::s11::f_003443a8__generated,
        a_crowd_man3d_group_create_meshes
    );

    #[test]
    fn crowd_man3d_group_create_meshes_boundary() {
        const ENTRY: u32 = 0x0034_43a8;
        fakes::boundary(old_create_meshes, new_create_meshes, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            for i in 0..0x200u32 / 4 {
                put32(c, 4 * i, 0);
            }
            let this = F + 0x1000;
            let world = F + 0x2000;
            let world_obj = F + 0x2100;
            let sets = F + 0x2200;
            let entry = F + 0x2400;
            let refs = F + 0x2500;
            let instance = F + 0x2800;
            let anim_model = F + 0x2a00;
            let list = F + 0x2b00;
            let hierarchy = F + 0x2c00;
            let items = F + 0x2d00;
            let data = F + 0x3200;
            let alloc1 = F + 0x4000;
            let alloc2 = F + 0x5000;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, world, 0x80 / 4);
            fill(c, &mut r, world_obj, 0x80 / 4);
            for k in 0..256u32 {
                put32(c, sets + 4 * k, 0);
            }
            fill(c, &mut r, entry, 0x20 / 4);
            fill(c, &mut r, refs, 0x40 / 4);
            fill(c, &mut r, instance, 0x100 / 4);
            fill(c, &mut r, anim_model, 0x100 / 4);
            fill(c, &mut r, list, 0x100 / 4);
            fill(c, &mut r, hierarchy, 0x100 / 4);
            fill(c, &mut r, items, 0x200 / 4);
            fill(c, &mut r, data, 0x200 / 4);
            fill(c, &mut r, alloc1, 0x200 / 4);
            fill(c, &mut r, alloc2, 0x800 / 4);
            put32(c, GAME_GP + GP_WORLD, world);
            put64(c, CFG_WORLD_RET, world as u64);
            put32(c, world, world_obj);
            put32(c, world_obj + 8, sets);
            let model_id = (seed % 4) | ((seed % 4) << 8);
            put32(c, this + GROUP_MODEL_ID, model_id);
            let have_entry = seed % 5 != 0;
            if have_entry {
                put32(c, sets + 4 * (model_id & 0xff), entry);
            }
            put32(c, entry + 0x1c, refs);
            let use_instance = seed % 7 != 0;
            let ref_word = if use_instance {
                (instance >> 2) << 8
            } else {
                0
            };
            put32(c, refs + 4 * (model_id >> 8), ref_word);
            put32(c, instance + 0x80, anim_model);
            put32(c, instance + 0x94, list);
            let mesh_count: i32 = match (seed / 2) % 5 {
                0 => -1,
                1 => 0,
                2 => 1,
                3 => 2,
                _ => 3,
            };
            put32(c, anim_model + 4, mesh_count as u32);
            put32(c, anim_model + 8, hierarchy);
            put32(c, anim_model + 0x14, r.next_u32());
            for i in 0..3u32 {
                let anim = if (seed + i) % 2 == 0 {
                    0
                } else {
                    data + 0x100 + 0x20 * i
                };
                put32(c, hierarchy + 0x10 * i + 8, anim);
            }
            let list_count: i32 = match (seed / 3) % 4 {
                0 => 0,
                1 => -2,
                2 => 1,
                _ => 3,
            };
            put32(c, list, list_count as u32);
            for i in 0..3u32 {
                let item = items + 0x40 * i;
                put32(c, list + 4 + 4 * i, item);
                put32(c, item + 0x0c, r.next_u32());
                let has_data = (seed + i) % 3 != 0;
                let data_ptr = data + 0x20 * i;
                put32(c, item + 0x10, if has_data { data_ptr } else { 0 });
                put32(c, data_ptr, r.next_u32());
                put16(c, data_ptr + 4, (seed as u16).wrapping_add(i as u16));
            }
            if seed % 2 == 0 {
                put32(c, items + 0x10, 0);
            }
            put64(c, CFG_ALLOC1, alloc1 as u64);
            put64(c, CFG_ALLOC2, alloc2 as u64);
            put32(c, CFG_ALLOC_IDX, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_GroupFreeMeshes. ----------------------------------------------------------
    // Branches: meshes pointer null vs non-null; count 0 (equal end path) vs 1..3 (vtable loop
    // with 0, +, - and extreme signed deltas); block null vs non-null; EA_MemFree of the record
    // array and of the block; both words cleared.

    pair_void!(
        old_free_meshes,
        new_free_meshes,
        ssx3_ee::s11::f_00344800__generated,
        a_crowd_man3d_group_free_meshes
    );

    #[test]
    fn crowd_man3d_group_free_meshes_boundary() {
        const ENTRY: u32 = 0x0034_4800;
        fakes::boundary(old_free_meshes, new_free_meshes, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let array = F + 0x3000;
            let vtable = F + 0x5000;
            let block = F + 0x6000;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, array - 0x10, 0x400 / 4);
            fill(c, &mut r, vtable, 0x40 / 4);
            fill(c, &mut r, block, 0x100 / 4);
            if seed % 5 != 0 {
                put32(c, this + GROUP_MESHES, array);
                let count = seed % 4;
                put32(c, array - 0x10, count);
                for k in 0..count {
                    put32(c, array + k * 0xd0 + 0x84, vtable);
                }
            } else {
                put32(c, this + GROUP_MESHES, 0);
            }
            put16(c, vtable + 8, delta_for(seed, &mut r) as u16);
            put32(c, vtable + 0xc, fakes::FAKE);
            put32(c, this + GROUP_BUF, if seed % 2 == 0 { block } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // SplineModifier_IsPathVisible is held (see module comment).

    // --- CrowdMan3d_GroupRemoveSection. -------------------------------------------------------
    // Branches: slot key -1 (skip), key low byte != section (skip), key match triggers the inner
    // 32-slot scan (early match with mismatches before it); lookup set entry present/absent, refs
    // word high byte zero/nonzero, flags store at record or address 8; count after decrement
    // positive vs zero/negative (GroupFreeMeshes + GroupReset); outer index reaches 32; whole
    // self pointer forwarded to free/reset; high section lane compares unequal.

    pair_void!(
        old_remove_section,
        new_remove_section,
        ssx3_ee::s11::f_00344898__generated,
        a_crowd_man3d_group_remove_section
    );

    #[test]
    fn crowd_man3d_group_remove_section_boundary() {
        const ENTRY: u32 = 0x0034_4898;
        fakes::boundary(old_remove_section, new_remove_section, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            for i in 0..0x40u32 / 4 {
                put32(c, 4 * i, 0);
            }
            let this = F + 0x1000;
            let world = F + 0x2000;
            let world_obj = F + 0x2100;
            let sets = F + 0x2200;
            let entry = F + 0x2400;
            let refs = F + 0x2500;
            let record = F + 0x2600;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, world, 0x40 / 4);
            fill(c, &mut r, world_obj, 0x40 / 4);
            for k in 0..256u32 {
                put32(c, sets + 4 * k, 0);
            }
            fill(c, &mut r, entry, 0x40 / 4);
            fill(c, &mut r, refs, 0x40 / 4);
            fill(c, &mut r, record, 0x40 / 4);
            put64(c, CFG_WORLD_RET, world as u64);
            put32(c, world, world_obj);
            put32(c, world_obj + 8, sets);
            let section = (seed % 3) + 1;
            let section_arg: u64 = if seed % 11 == 0 {
                ((seed as u64) << 32) | section as u64
            } else {
                section as u64
            };
            let initial_count: i32 = match (seed / 3) % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => -1,
                _ => 3,
            };
            put32(c, this, initial_count as u32);
            if seed % 6 != 0 {
                put32(c, sets + 4 * section, entry);
                put32(c, entry + 0x1c, refs);
                for hi in 0..4u32 {
                    let word = if seed % 5 != 0 && (hi + seed) % 3 != 0 {
                        (record >> 2) << 8
                    } else {
                        0
                    };
                    put32(c, refs + 4 * hi, word);
                }
            }
            for i in 0..32u32 {
                let key = match (i + seed) % 6 {
                    0 => 0xffff_ffffu32,
                    1 | 2 | 3 => ((i % 4) << 8) | section,
                    4 => ((i % 4) << 8) | section.wrapping_add(1),
                    _ => ((i % 4) << 8) | 0x7f,
                };
                put32(c, this + 0xc + 8 * i, key);
                put32(c, this + 0x10 + 8 * i, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = section_arg;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- CrowdMan3d_GroupRender. --------------------------------------------------------------
    // Branches: slot ref -1 (empty), table entry missing, refs high byte zero, model flag 0xff
    // (loaded), flag != 0xff with world type word ^6 != 0 (not loaded) vs ==0 and slot word ^3
    // <1 (loaded/not loaded); instance count <2 (single draw slot +0x300/+0x304) vs >=2
    // (GroupSetMeshFrame + multi draw slot +0x2f8/+0x2fc with f12 = 1.0); 32 iterations; signed
    // vtable deltas; multi-draw t0..t2 recorded in RAM by the miss hook.

    pair_void!(
        old_render,
        new_render,
        ssx3_ee::s11::f_00344e18__generated,
        a_crowd_man3d_group_render
    );

    #[test]
    fn crowd_man3d_group_render_boundary() {
        const ENTRY: u32 = 0x0034_4e18;
        fakes::boundary(old_render, new_render, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            c.hooks.miss = render_miss;
            for i in 0..0x200u32 / 4 {
                put32(c, 4 * i, 0);
            }
            let this = F + 0x1000;
            let world = F + 0x2000;
            let world_obj = F + 0x2100;
            let sets = F + 0x3000;
            let entry = F + 0x4000;
            let refs = F + 0x4100;
            let model = F + 0x4200;
            let manager = F + 0x6000;
            let gobj = F + 0x7100;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, world, 0x40 / 4);
            fill(c, &mut r, world_obj, 0x600 / 4);
            fill(c, &mut r, entry, 0x40 / 4);
            fill(c, &mut r, refs, 0x40 / 4);
            fill(c, &mut r, model, 0x100 / 4);
            fill(c, &mut r, gobj, 0x40 / 4);
            put32(c, GAME_GP + GP_WORLD, world);
            put64(c, CFG_WORLD_RET, world as u64);
            put32(c, world, world_obj);
            put32(c, world_obj + 8, sets);
            for k in 0..4u32 {
                put32(c, sets + 4 * k, if (seed + k) % 5 == 0 { 0 } else { entry });
            }
            put32(c, entry + 0x1c, refs);
            let model_word = (model >> 2) << 8;
            for hi in 0..4u32 {
                put32(
                    c,
                    refs + 4 * hi,
                    if (seed + hi) % 3 == 0 { 0 } else { model_word },
                );
            }
            let flag: u8 = if seed % 4 == 0 {
                0xff
            } else {
                (seed % 4) as u8
            };
            c.bus.write8(model + 0x7d, flag);
            put16(c, model + 0x7e, (seed % 4) as u16);
            for f in 0..4u32 {
                let e1 = if ((seed / 4) + f) % 2 == 0 { 6 } else { 7 };
                put32(c, world_obj + 0x24 + 8 * f, e1);
            }
            for ty in 0..4u32 {
                let e2 = if (seed + ty) % 3 == 0 { 3 } else { 0 };
                put32(c, world_obj + 0x3f0 + 0x18 * ty, e2);
            }
            put32(c, GAME_GP + GP_CROWD_TABLE, manager);
            put32(c, manager + CROWD_TABLE_GRAPHICS, gobj);
            put16(c, gobj + 0x2f8, delta_for(seed, &mut r) as u16);
            put32(c, gobj + 0x2fc, fakes::FAKE + 0x20);
            put16(c, gobj + 0x300, delta_for(seed / 2, &mut r) as u16);
            put32(c, gobj + 0x304, fakes::FAKE + 0x30);
            put32(c, this + GROUP_RENDER_INSTANCES, seed % 4);
            put32(c, this + GROUP_RENDER_MATRICES, F + 0x5000);
            for i in 0..32u32 {
                let reference = if (i + seed) % 5 == 0 {
                    0xffff_ffffu32
                } else {
                    ((i + seed) % 4) << 8 | ((i / 4 + seed) % 4)
                };
                put32(c, this + 0xc + 8 * i, reference);
                put32(c, this + 0x10 + 8 * i, r.next_u32());
            }
            put64(c, CFG_RENDER_T0, 0);
            put64(c, CFG_RENDER_T1, 0);
            put64(c, CFG_RENDER_T2, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Conveyor_ctor_2. ---------------------------------------------------------------------
    // Straight line: all four incoming lanes forwarded to WorldObj_ctor_2; conveyor vtable stored
    // at +0xc; stream slot (+0x10/+0x14) called with `(stream+delta, self+0x1c, 0x2c)` and signed
    // delta extremes; whole 64-bit returned `self`.

    pair_u64!(
        old_conveyor_ctor_2,
        new_conveyor_ctor_2,
        ssx3_ee::s11::f_003430d0__generated,
        a_conveyor_ctor_2
    );

    #[test]
    fn conveyor_ctor_2_boundary() {
        const ENTRY: u32 = 0x0034_30d0;
        fakes::boundary(old_conveyor_ctor_2, new_conveyor_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let stream = F + 0x2000;
            let vt = F + 0x2100;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, stream, vt);
            put16(c, vt + 0x10, delta_for(seed, &mut r) as u16);
            put32(c, vt + 0x14, fakes::FAKE);
            put64(c, CFG_CTOR_RET, this as u64);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }
}
