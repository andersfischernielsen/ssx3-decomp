//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-2`): `CameraTriggerMan_UpdateForRider` (0x0016d320).
//!
//! The rider (the cam object) is read through the typed rider; the trigger manager stays in
//! guest RAM where the register-level code still reads it, through named offsets. When the cam
//! is active (`is_human` and `is_local` nonzero), the manager's trigger list for the rider's
//! slot (`view_index`) has its flags cleared. The rider pose's two virtual getters produce the rider box (two quadwords copied to
//! the original frame layout at `+0x10` and `+0x20`). Each of the eight spatial-root cells whose
//! node pointer is non-null is classified (`SpatialKey_ClassifyAABB`) against the box: 0 walks
//! the node's trigger list (asking each camera trigger's volume `containsPoint` with the rider
//! position) and collects its non-null children (`CollectOctreeNodeTriggers`); 2 collects the
//! cell in the box (`CollectOctreeTriggersInBox`); any other result skips the cell.
//!
//! The active trigger list is then walked twice: first the entries whose marker (`+0xc`) is
//! zero are removed from the rider's trigger stack/`FindById` action path and unlinked; then the
//! entries whose push flag (`+8`) is set are pushed on the stack and their action applied.
//!
//! Calls into code that is still register-level (all list operations, the trigger stack, action
//! application, the octree collector and the spatial classifier, plus the two virtual pose
//! getters and the volume getter) stay `gcall`s by address so the call logs match the old
//! body's. Pointers into the original frame are kept in a scratch frame of the original size:
//! the `ctx` record (`list addr`, `cam`) at `+0`, the box at `+0x10`, the per-cell 1-byte
//! scratch at `+0x30..+0x37`, and the `changed`/`out` words at `+0x38`/`+0x3c`.
//!
//! Not reproduced on purpose: cycle charges, event delivery, the callee-saved register spills
//! and the remaining stack-frame words, and the stale argument registers the old body leaves for
//! callees that do not read them. Floats: none (the box is copied as raw quadwords). Kernel
//! services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, SP};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashHash, read_cell, read_hash};
use ssx3_game_base::race::{GameModule, read_rider};

type R<T> = Result<T, Unwound>;

/// `CameraTriggerMan_UpdateForRider` itself.
const UPDATE_FOR_RIDER: u32 = 0x0016_d320;

// --- Guest functions still called by address. ------------------------------------------------

/// `ActiveCameraTriggerList_ClearFlags(list)`.
const CLEAR_FLAGS: u32 = 0x0016_c678;
/// `ActiveCameraTriggerList_Find(list, trigger)`.
const FIND: u32 = 0x0016_c6b0;
/// `ActiveCameraTriggerList_FindById(list, id)`.
const FIND_BY_ID: u32 = 0x0016_c6e0;
/// `ActiveCameraTriggerList_Add(list, trigger)`.
const ADD: u32 = 0x0016_c718;
/// `ActiveCameraTriggerList_Remove(list, node)`.
const REMOVE: u32 = 0x0016_c778;
/// `CameraTriggerMan_PopTriggerStack(stack, key, changed*, out*)`.
const POP_TRIGGER: u32 = 0x0016_d260;
/// `CameraTriggerMan_PushTriggerStack(stack, key)`.
const PUSH_TRIGGER: u32 = 0x0016_d238;
/// `CameraTrigger_ApplyAction(action, cam)`.
const APPLY_ACTION: u32 = 0x0016_e1d8;
/// `CameraTriggerMan_CollectOctreeNodeTriggers(node, ctx)`.
const COLLECT_NODE: u32 = 0x0017_6890;
/// `CameraTriggerMan_CollectOctreeTriggersInBox(scratch, ctx, ctx, box, node, cell)`.
const COLLECT_BOX: u32 = 0x0017_4848;
/// `SpatialKey_ClassifyAABB(cell, box)`.
const CLASSIFY_AABB: u32 = 0x0032_8360;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs; `SSXApp` is the pointer at `gp - 0x848`.
const GAME_GP: u32 = 0x004a_30f0;
const SSX_APP: u32 = GAME_GP - 0x848;
/// `SSXApp -> Game` (`+0x84`); the game module's `nash` (`+0x20`) is the spatial root.
const APP_GAME: u32 = 0x84;

// The cam/rider object `A1`.
/// The cam's rider object pointer; its vtable is at `cam + 0x6c0` and its position slot 5 at
/// `+0x28`/`+0x2c`.
const CAM_POSE: u32 = 0x6c0;
const POSE_SLOT_DELTA: u32 = 0x28;
const POSE_SLOT_FN: u32 = 0x2c;

// The trigger manager `A0`: one active-list struct per rider slot and one trigger stack per
// rider slot.
const MAN_LIST: u32 = 0x14;
const MAN_LIST_STRIDE: u32 = 4;
const MAN_STACK: u32 = 0x1c;
const MAN_STACK_STRIDE: u32 = 0x20;

// The spatial root (`NashHash`): eight roots, each with its octree cell. A cell's trigger entry
// list is `lists[2]` (+0x28).
const CELL_COUNT: u32 = 8;
const TYPED_LIST: usize = 2;
#[cfg(test)]
const CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const CELL_NODE: u32 = 0x10;
#[cfg(test)]
const NODE_LIST: u32 = 0x28;

// A trigger entry: next at +0, kind at +8 (4 = camera trigger), trigger at +0xc.
const ENTRY_NEXT: u32 = 0x0;
const ENTRY_KIND: u32 = 0x8;
const ENTRY_TRIGGER: u32 = 0xc;
const ENTRY_KIND_CAMERA_TRIGGER: u32 = 4;

// A camera trigger: its volume at +8; the volume's vtable pointer at +0x24 with
// `containsPoint` slot 7 at `+0x38`/`+0x3c`.
const TRIGGER_VOLUME: u32 = 0x8;
const VOLUME_VTABLE: u32 = 0x24;
const VOLUME_SLOT_DELTA: u32 = 0x38;
const VOLUME_SLOT_FN: u32 = 0x3c;

// An active-list node: trigger record at +0, next at +4, push flag at +8, pop marker at +0xc.
const LIST_NODE_RECORD: u32 = 0x0;
const LIST_NODE_NEXT: u32 = 0x4;
const LIST_NODE_PUSH_FLAG: u32 = 0x8;
const LIST_NODE_POP_FLAG: u32 = 0xc;
// A trigger record: key at +0, push/FindById action at +0xc, popped action at +0x10.
const RECORD_KEY: u32 = 0x0;
const RECORD_ACTION_PUSH: u32 = 0xc;
const RECORD_ACTION_POP: u32 = 0x10;

// The original frame's scratch layout (pointers passed to register-level callees).
const FRAME_SIZE: u32 = 0x100;
const FRAME_BOX: u32 = 0x10;
const FRAME_SCRATCH: u32 = 0x30;
const FRAME_CHANGED: u32 = 0x38;
const FRAME_OUT: u32 = 0x3c;
const QUAD_BYTES: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch frame of `size` bytes below `sp`, matching the old body's frame base
/// for the pointers it hands to guest callees; `sp` is restored.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- CameraTriggerMan_UpdateForRider (0x0016d320). --------------------------------------------

/// `void CameraTriggerMan_UpdateForRider(CameraTriggerMan* this, Cam* cam)` (0x0016d320).
fn update_for_rider(c: &mut Cpu, this: u32, cam: u32) -> R<()> {
    let (idx, is_human, is_local) = read_rider(c, cam, |r| (r.view_index, r.is_human, r.is_local));
    if is_human == 0 || is_local == 0 {
        return Ok(());
    }
    let idx = idx as u32;
    let list_addr = this
        .wrapping_add(idx.wrapping_mul(MAN_LIST_STRIDE))
        .wrapping_add(MAN_LIST);
    gcall(c, CLEAR_FLAGS, [list_addr])?;

    framed(c, FRAME_SIZE, |c, frame| {
        let ctx = frame;
        let box_ = frame.wrapping_add(FRAME_BOX);
        let app = rd32(c, SSX_APP);
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let pose = rd32(c, cam.wrapping_add(CAM_POSE));
        let root = c.read_object::<GameModule, _>(game, |g| g.nash);
        wr32(c, ctx, list_addr);
        wr32(c, ctx.wrapping_add(4), cam);

        // The rider box: two virtual getters of the rider object (the second getter re-reads the
        // object pointer from the cam).
        let pose_field = cam.wrapping_add(CAM_POSE);
        let delta = c.lh(pose.wrapping_add(POSE_SLOT_DELTA)) as u32;
        let pose_fn = rd32(c, pose.wrapping_add(POSE_SLOT_FN));
        let pmin = gcall(c, pose_fn, [pose_field.wrapping_add(delta)])?;
        let pose = rd32(c, cam.wrapping_add(CAM_POSE));
        let delta = c.lh(pose.wrapping_add(POSE_SLOT_DELTA)) as u32;
        let pose_fn = rd32(c, pose.wrapping_add(POSE_SLOT_FN));
        let pmax = gcall(c, pose_fn, [pose_field.wrapping_add(delta)])?;
        // The getters answer pointers into the rider.
        let (min_quad, max_quad) = c.peek_at(&[pmin, pmax], |c| {
            (c.bus.read128(pmin), c.bus.read128(pmax))
        });
        c.bus.write128(box_, min_quad);
        c.bus.write128(box_.wrapping_add(QUAD_BYTES), max_quad);

        for k in 0..CELL_COUNT {
            let desc = root.wrapping_add(NashHash::root_offset(k));
            let node = read_hash(c, root, |h| h.roots[k as usize].cell);
            if node == 0 {
                continue;
            }
            // The root key is the hash's own words, read as raw guest bytes by both callees.
            let class = c.peek_at(&[desc], |c| gcall(c, CLASSIFY_AABB, [desc, box_]))?;
            if class == 2 {
                let scratch = frame.wrapping_add(FRAME_SCRATCH).wrapping_add(k);
                c.peek_at(&[desc], |c| {
                    gcall(c, COLLECT_BOX, [scratch, ctx, ctx, box_, node, desc])
                })?;
            } else if class == 0 {
                // The node's own trigger list: mark each camera trigger that contains the rider
                // in the active list.
                let (cell_children, cell_lists) = read_cell(c, node, |n| (n.children, n.lists));
                let mut entry = cell_lists[TYPED_LIST];
                while entry != 0 {
                    let kind = rd32(c, entry.wrapping_add(ENTRY_KIND));
                    if kind == ENTRY_KIND_CAMERA_TRIGGER {
                        let trigger = rd32(c, entry.wrapping_add(ENTRY_TRIGGER));
                        let cam_ctx = rd32(c, ctx.wrapping_add(4));
                        let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
                        let pose_obj = rd32(c, cam_ctx.wrapping_add(CAM_POSE));
                        let vol_vt = rd32(c, volume.wrapping_add(VOLUME_VTABLE));
                        let pose_delta = c.lh(pose_obj.wrapping_add(POSE_SLOT_DELTA)) as u32;
                        let vol_delta = c.lh(vol_vt.wrapping_add(VOLUME_SLOT_DELTA)) as u32;
                        let pose_fn = rd32(c, pose_obj.wrapping_add(POSE_SLOT_FN));
                        let pose_this = cam_ctx.wrapping_add(CAM_POSE).wrapping_add(pose_delta);
                        let position = gcall(c, pose_fn, [pose_this])?;
                        let contains_fn = rd32(c, vol_vt.wrapping_add(VOLUME_SLOT_FN));
                        let hit =
                            gcall(c, contains_fn, [volume.wrapping_add(vol_delta), position])?;
                        if hit != 0 {
                            let list = rd32(c, ctx);
                            let found = gcall(c, FIND, [list, trigger])?;
                            if found == 0 {
                                let list = rd32(c, ctx);
                                gcall(c, ADD, [list, trigger])?;
                            } else {
                                wr32(c, found.wrapping_add(LIST_NODE_POP_FLAG), 1);
                            }
                        }
                    }
                    entry = rd32(c, entry.wrapping_add(ENTRY_NEXT));
                }
                // The node's eight child entries.
                for child in cell_children {
                    if child != 0 {
                        gcall(c, COLLECT_NODE, [child, ctx])?;
                    }
                }
            }
        }

        // Triggers that just became inactive: pop from the stack, apply the popped action or the
        // matching trigger's action, then unlink the node.
        let head = rd32(c, list_addr);
        if head != 0 {
            let stack = this
                .wrapping_add(idx.wrapping_mul(MAN_STACK_STRIDE))
                .wrapping_add(MAN_STACK);
            let changed_ptr = frame.wrapping_add(FRAME_CHANGED);
            let out_ptr = frame.wrapping_add(FRAME_OUT);
            let mut node = head;
            while node != 0 {
                let marker = rd32(c, node.wrapping_add(LIST_NODE_POP_FLAG));
                if marker != 0 {
                    node = rd32(c, node.wrapping_add(LIST_NODE_NEXT));
                    continue;
                }
                let record = rd32(c, node.wrapping_add(LIST_NODE_RECORD));
                let key = rd32(c, record.wrapping_add(RECORD_KEY));
                let popped = gcall(c, POP_TRIGGER, [stack, key, changed_ptr, out_ptr])?;
                let changed = rd32(c, changed_ptr);
                if popped != 0 {
                    let action = rd32(c, record.wrapping_add(RECORD_ACTION_POP));
                    gcall(c, APPLY_ACTION, [action, cam])?;
                } else if changed != 0 {
                    let out = rd32(c, out_ptr);
                    let found = gcall(c, FIND_BY_ID, [list_addr, out])?;
                    if found != 0 {
                        let action = rd32(c, found.wrapping_add(RECORD_ACTION_PUSH));
                        gcall(c, APPLY_ACTION, [action, cam])?;
                    }
                }
                node = gcall(c, REMOVE, [list_addr, node])?;
            }
        }

        // Triggers that just became active: push on the stack and apply the action.
        let head = rd32(c, list_addr);
        if head != 0 {
            let stack = this
                .wrapping_add(idx.wrapping_mul(MAN_STACK_STRIDE))
                .wrapping_add(MAN_STACK);
            let mut node = head;
            while node != 0 {
                let push = rd32(c, node.wrapping_add(LIST_NODE_PUSH_FLAG));
                if push != 0 {
                    let record = rd32(c, node.wrapping_add(LIST_NODE_RECORD));
                    let key = rd32(c, record.wrapping_add(RECORD_KEY));
                    gcall(c, PUSH_TRIGGER, [stack, key])?;
                    let record = rd32(c, node.wrapping_add(LIST_NODE_RECORD));
                    let action = rd32(c, record.wrapping_add(RECORD_ACTION_PUSH));
                    gcall(c, APPLY_ACTION, [action, cam])?;
                }
                node = rd32(c, node.wrapping_add(LIST_NODE_NEXT));
            }
        }
        Ok(())
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_camera_trigger_man_update_for_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_for_rider(c, arg(c, 0), arg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    UPDATE_FOR_RIDER,
    a_camera_trigger_man_update_for_rider,
    "CameraTriggerMan_UpdateForRider",
)];

#[cfg(test)]
mod tests {
    use super::*;
    const CAM_INDEX: u32 = 0x870;
    const CAM_ACTIVE: u32 = 0x874;
    const CAM_ACTIVE_FLAG: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};

    const SEEDS: u32 = 200;
    /// This unit's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_2`).
    const GATE: u32 = DATA + 0x4880;
    const MAGIC: u32 = 0x5e32_0019;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const ENTRY: u32 = 0x0016_d320;

    // Counters and scripted-answer tables (fake-owned, inside the private range).
    const N_CLASSIFY: u32 = FIX + 0x000;
    const N_CONTAINS: u32 = FIX + 0x004;
    const N_FIND: u32 = FIX + 0x008;
    const N_FINDID: u32 = FIX + 0x00c;
    const N_POP: u32 = FIX + 0x010;
    const N_REMOVE: u32 = FIX + 0x014;
    const N_COLLECT: u32 = FIX + 0x018;
    const T_CLASSIFY: u32 = FIX + 0x040;
    const T_CONTAINS: u32 = FIX + 0x080;
    const T_FIND: u32 = FIX + 0x180;
    const T_FINDID: u32 = FIX + 0x280;
    const T_POP: u32 = FIX + 0x2c0;
    const T_REMOVE: u32 = FIX + 0x380;
    /// The `CollectOctreeTriggersInBox` journal: 32 calls of `(a0..a3, t0, t1)`.
    const COLLECT_LOG: u32 = FIX + 0x400;

    // Fixture objects.
    const APP: u32 = FIX + 0x1000;
    const GAME: u32 = FIX + 0x1040;
    const ROOT: u32 = FIX + 0x1100;
    const THIS: u32 = FIX + 0x1400;
    const CAM: u32 = FIX + 0x1800;
    const POSE_VT: u32 = FIX + 0x2200;
    const VOL: u32 = FIX + 0x2300;
    const VOL_VT: u32 = FIX + 0x2400;
    const TRIG: u32 = FIX + 0x2500;
    const TRIG2: u32 = FIX + 0x2540;
    const NODE_A: u32 = FIX + 0x2600;
    const NODE_B: u32 = FIX + 0x2640;
    const REC_A: u32 = FIX + 0x2680;
    const REC_B: u32 = FIX + 0x26c0;
    const ENTRY0: u32 = FIX + 0x2700;
    const ENTRY1: u32 = FIX + 0x2710;
    const ENTRY2: u32 = FIX + 0x2720;
    const FOUND: u32 = FIX + 0x2800;
    const NODE_EMPTY: u32 = FIX + 0x2900;
    const NODE_FULL: u32 = FIX + 0x2a00;
    const CHILD_DUMMY: u32 = FIX + 0x2b00;
    const ACT_POP_A: u32 = FIX + 0x2c00;
    const ACT_PUSH: u32 = FIX + 0x2c10;
    const ACT_FIND: u32 = FIX + 0x2c20;
    const ACT_POP_B: u32 = FIX + 0x2c30;
    /// Synthetic vtable target for the rider pose getter (below the translated code, so the
    /// machine's miss hook logs and answers it).
    const POSE_FN: u32 = fakes::FAKE;
    /// The real function address used as the volume's `containsPoint` slot; its override slot is
    /// this module's gated fake.
    const CONTAINS_FN: u32 = 0x0016_c628;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn next_call(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n.wrapping_add(1));
        n
    }

    fn table_word(c: &mut Cpu, table: u32, n: u32, len: u32) -> u32 {
        c.bus.read32(table.wrapping_add((n % len) * 4))
    }

    // --- Fake callees gated on this module's gate word. -----------------------------------------

    fn fake_clear_flags(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clear_flags),
                ssx3_ee::s02::f_0016c678__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_find), ssx3_ee::s02::f_0016c6b0__generated);
        }
        let n = next_call(c, N_FIND);
        let v = table_word(c, T_FIND, n, 64);
        answer(c, v);
    }

    fn fake_find_by_id(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_by_id),
                ssx3_ee::s02::f_0016c6e0__generated,
            );
        }
        let n = next_call(c, N_FINDID);
        let v = table_word(c, T_FINDID, n, 16);
        answer(c, v);
    }

    fn fake_add(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_add), ssx3_ee::s02::f_0016c718__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_remove(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_remove),
                ssx3_ee::s02::f_0016c778__generated,
            );
        }
        let n = next_call(c, N_REMOVE);
        let v = table_word(c, T_REMOVE, n, 16);
        answer(c, v);
    }

    fn fake_pop(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_pop), ssx3_ee::s02::f_0016d260__generated);
        }
        let n = next_call(c, N_POP);
        let base = T_POP.wrapping_add((n % 16) * 12);
        let ret = c.bus.read32(base);
        let changed = c.bus.read32(base.wrapping_add(4));
        let out = c.bus.read32(base.wrapping_add(8));
        let changed_ptr = c.g[A2][0] as u32;
        let out_ptr = c.g[A3][0] as u32;
        c.bus.write32(changed_ptr, changed);
        if changed != 0 {
            c.bus.write32(out_ptr, out);
        }
        answer(c, ret);
    }

    fn fake_push(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_push), ssx3_ee::s02::f_0016d238__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_apply_action(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_apply_action),
                ssx3_ee::s02::f_0016e1d8__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_collect_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collect_node),
                ssx3_ee::s02::f_00176890__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_collect_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collect_box),
                ssx3_ee::s02::f_00174848__generated,
            );
        }
        let n = next_call(c, N_COLLECT);
        let base = COLLECT_LOG.wrapping_add((n % 32) * 32);
        for (i, r) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
            c.bus
                .write32(base.wrapping_add((i as u32) * 4), c.g[r][0] as u32);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_classify(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_classify),
                ssx3_ee::s10::f_00328360__generated,
            );
        }
        let n = next_call(c, N_CLASSIFY);
        let v = table_word(c, T_CLASSIFY, n, 16);
        answer(c, v);
    }

    fn fake_contains(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_contains),
                ssx3_ee::s02::f_0016c628__generated,
            );
        }
        let n = next_call(c, N_CONTAINS);
        let v = table_word(c, T_CONTAINS, n, 64);
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C678),
            fake_clear_flags,
            prev_cell(fake_clear_flags),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C6B0),
            fake_find,
            prev_cell(fake_find),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C6E0),
            fake_find_by_id,
            prev_cell(fake_find_by_id),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C718),
            fake_add,
            prev_cell(fake_add),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C778),
            fake_remove,
            prev_cell(fake_remove),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016D260),
            fake_pop,
            prev_cell(fake_pop),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016D238),
            fake_push,
            prev_cell(fake_push),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016E1D8),
            fake_apply_action,
            prev_cell(fake_apply_action),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00176890),
            fake_collect_node,
            prev_cell(fake_collect_node),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00174848),
            fake_collect_box,
            prev_cell(fake_collect_box),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328360),
            fake_classify,
            prev_cell(fake_classify),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C628),
            fake_contains,
            prev_cell(fake_contains),
        );
        c.bus.write32(GATE, MAGIC);
        for at in [
            N_CLASSIFY, N_CONTAINS, N_FIND, N_FINDID, N_POP, N_REMOVE, N_COLLECT,
        ] {
            c.bus.write32(at, 0);
        }
    }

    /// 200 seeds. Reached: both gate early returns (`0x874 == 0` and `0x874 != 0, 0x87c == 0`),
    /// active with a high-bit `0x87c`, both rider slots and pose/volume deltas zero, positive and
    /// negative; cell node present/absent; all eight categories with classify 0 (list walk and
    /// children), 1 (skip) and 2 (box collection); non-camera list entry kind; trigger hit and
    /// miss; active-list Find hit/miss and Add; child pointers null, non-null and the eighth child;
    /// active-list head null; pop marker skip and body; popped action, `changed` with FindById
    /// hit/miss and `changed == 0`; Remove returning another node and ending; push flag set and
    /// clear. Not reached: a callee unwind (the fakes do not unwind) and an event back edge (the
    /// native code has no event delivery).
    fn setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        arm(c);

        // Real global chain SSXApp -> Game -> spatial root, all private fixture objects below.
        put32(c, GAME_GP.wrapping_sub(0x848), APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + 0x20, ROOT);

        // The cam/rider: index slot, gate words and the pose vtable pointer.
        let idx = (seed / 16) % 2;
        put32(c, CAM + CAM_INDEX, idx);
        let gate = seed % 16;
        let (active, active_flag) = match gate {
            0 => (0, 1),
            1 => (1, 0),
            _ => (1, if seed % 5 == 0 { 0x8000_0000 } else { 1 }),
        };
        put32(c, CAM + CAM_ACTIVE, active);
        put32(c, CAM + CAM_ACTIVE_FLAG, active_flag);
        put32(c, CAM + CAM_POSE, POSE_VT);
        let deltas: [i16; 6] = [0, 4, -4, 0x10, -0x10, 0x100];
        let pose_delta = deltas[(seed as usize) % deltas.len()];
        let vol_delta = deltas[((seed as usize) / 2 + 1) % deltas.len()];
        c.bus.write16(POSE_VT + POSE_SLOT_DELTA, pose_delta as u16);
        put32(c, POSE_VT + POSE_SLOT_FN, POSE_FN);
        put32(c, VOL + VOLUME_VTABLE, VOL_VT);
        c.bus.write16(VOL_VT + VOLUME_SLOT_DELTA, vol_delta as u16);
        put32(c, VOL_VT + VOLUME_SLOT_FN, CONTAINS_FN);

        // The trigger list entries: one non-camera entry, then two camera triggers.
        put32(c, ENTRY0 + ENTRY_NEXT, ENTRY1);
        put32(c, ENTRY0 + ENTRY_KIND, 3);
        put32(c, ENTRY1 + ENTRY_NEXT, ENTRY2);
        put32(c, ENTRY1 + ENTRY_KIND, 4);
        put32(c, ENTRY1 + ENTRY_TRIGGER, TRIG);
        put32(c, ENTRY2 + ENTRY_NEXT, 0);
        put32(c, ENTRY2 + ENTRY_KIND, 4);
        put32(c, ENTRY2 + ENTRY_TRIGGER, TRIG2);
        put32(c, TRIG + TRIGGER_VOLUME, VOL);
        put32(c, TRIG2 + TRIGGER_VOLUME, VOL);

        // Two octree nodes: one with no entry list and all eight children, one with the entry
        // list and a sparse child pattern including the eighth child.
        for i in 0..8u32 {
            put32(c, NODE_EMPTY + 4 * i, CHILD_DUMMY);
            put32(c, NODE_FULL + 4 * i, 0);
        }
        for i in [0u32, 2, 7] {
            put32(c, NODE_FULL + 4 * i, CHILD_DUMMY);
        }
        put32(c, NODE_EMPTY + NODE_LIST, 0);
        put32(c, NODE_FULL + NODE_LIST, ENTRY0);

        // The eight spatial cells: absent, empty-list node or list node.
        let node_bits: u32 = match (seed / 2) % 4 {
            0 => 0x00,
            1 => 0xFF,
            2 => 0x55,
            _ => 0xAA,
        };
        let list_bits: u32 = match (seed / 8) % 4 {
            0 => 0x00,
            1 => 0xFF,
            2 => 0x0F,
            _ => 0xF0,
        };
        for k in 0..8u32 {
            let desc = ROOT.wrapping_add(k * CELL_SIZE);
            let node = if (node_bits >> k) & 1 == 0 {
                0
            } else if (list_bits >> k) & 1 == 0 {
                NODE_EMPTY
            } else {
                NODE_FULL
            };
            put32(c, desc + CELL_NODE, node);
        }

        // The active list: node A -> node B, with per-seed push/pop flags.
        let pop_flag_a = ((seed / 7) % 2) as u32;
        let pop_flag_b = ((seed / 9) % 3 == 0) as u32;
        let push_flag_a = ((seed / 11) % 2) as u32;
        let push_flag_b = ((seed / 13) % 3 != 0) as u32;
        put32(c, NODE_A + LIST_NODE_RECORD, REC_A);
        put32(c, NODE_A + LIST_NODE_NEXT, NODE_B);
        put32(c, NODE_A + LIST_NODE_PUSH_FLAG, push_flag_a);
        put32(c, NODE_A + LIST_NODE_POP_FLAG, pop_flag_a);
        put32(c, NODE_B + LIST_NODE_RECORD, REC_B);
        put32(c, NODE_B + LIST_NODE_NEXT, 0);
        put32(c, NODE_B + LIST_NODE_PUSH_FLAG, push_flag_b);
        put32(c, NODE_B + LIST_NODE_POP_FLAG, pop_flag_b);
        put32(c, REC_A + RECORD_KEY, 0x1111);
        put32(c, REC_A + RECORD_ACTION_PUSH, ACT_PUSH);
        put32(c, REC_A + RECORD_ACTION_POP, ACT_POP_A);
        put32(c, REC_B + RECORD_KEY, 0x2222);
        put32(c, REC_B + RECORD_ACTION_PUSH, ACT_FIND);
        put32(c, REC_B + RECORD_ACTION_POP, ACT_POP_B);
        let list_addr = THIS
            .wrapping_add(idx.wrapping_mul(MAN_LIST_STRIDE))
            .wrapping_add(MAN_LIST);
        let head = if (seed / 4) % 5 == 0 { 0 } else { NODE_A };
        put32(c, list_addr, head);

        // Scripted fake answers.
        let cpat = (seed / 16) % 5;
        for i in 0..16u32 {
            let v: u32 = match cpat {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => i % 3,
                _ => [0, 0, 1, 2, 0][(i % 5) as usize],
            };
            put32(c, T_CLASSIFY.wrapping_add(4 * i), v);
        }
        let hpat = (seed / 16) % 4;
        for i in 0..64u32 {
            let hit = match hpat {
                0 => 0,
                1 => 7,
                2 => i & 1,
                _ => (i >> 1) & 1,
            };
            put32(c, T_CONTAINS.wrapping_add(4 * i), hit);
        }
        for i in 0..64u32 {
            let found = if (i + seed) % 2 == 0 { 0 } else { FOUND };
            put32(c, T_FIND.wrapping_add(4 * i), found);
        }
        for i in 0..16u32 {
            let found = if (i + seed / 2) % 2 == 0 { 0 } else { REC_B };
            put32(c, T_FINDID.wrapping_add(4 * i), found);
        }
        let ppat = (seed / 3) % 6;
        for i in 0..16u32 {
            let (ret, changed): (u32, u32) = match ppat {
                0 => (1, 0),
                1 => (0, 1),
                2 => (0, 0),
                3 => match i % 3 {
                    0 => (1, 0),
                    1 => (0, 1),
                    _ => (0, 0),
                },
                4 => {
                    if i % 2 == 0 {
                        (1, 0)
                    } else {
                        (0, 1)
                    }
                }
                _ => {
                    if i % 2 == 0 {
                        (0, 0)
                    } else {
                        (0, 1)
                    }
                }
            };
            let base = T_POP.wrapping_add(i * 12);
            put32(c, base, ret);
            put32(c, base + 4, changed);
            put32(c, base + 8, 0x100 + i);
        }
        for i in 0..16u32 {
            put32(c, T_REMOVE.wrapping_add(4 * i), 0);
        }
        if (seed / 5) % 2 == 0 {
            put32(c, T_REMOVE, NODE_B);
        }

        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(CAM);
        c.pc = ENTRY;
    }

    /// `CameraTriggerMan_UpdateForRider` against the generated body.
    #[test]
    fn camera_trigger_man_update_for_rider_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_0016d320__generated,
            a_camera_trigger_man_update_for_rider,
            SEEDS,
            &setup,
        );
    }
}
