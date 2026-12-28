//! `CameraTriggerMan_UpdateForRider` (`src/camera/trigger/cameratriggerman.cpp`): the camera
//! triggers a rider is in.
//!
//! Every camera trigger in the cells of the spatial hash that the rider touches is asked whether it
//! holds the rider's position. Those that do are marked in the rider's list of active triggers, or
//! added to it. Then the triggers that are no longer marked leave the list and the rider's stack,
//! with their action, and the new ones go on the stack, with theirs.
//!
//! The manager, its lists and the triggers are in guest RAM. The list, the stack and the actions are
//! still called by address.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, SP};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{GameModule, read_rider};
use ssx3_game_intersect::cell_walk::touched_cells;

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
/// `cRider::mPosition`: where the position getter's answer points in the game.
const RIDER_POSITION: u32 = 0x110;

// The trigger manager `A0`: one active-list struct per rider slot and one trigger stack per
// rider slot.
const MAN_LIST: u32 = 0x14;
const MAN_LIST_STRIDE: u32 = 4;
const MAN_STACK: u32 = 0x1c;
const MAN_STACK_STRIDE: u32 = 0x20;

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

/// The two words `CameraTriggerMan_PopTriggerStack` answers in.
const FRAME_SIZE: u32 = 0x10;
const FRAME_CHANGED: u32 = 0x0;
const FRAME_OUT: u32 = 0x4;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a frame of `size` bytes below `sp`; `sp` is restored.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// The rider's position, by its virtual getter: a pointer.
fn rider_position(c: &mut Cpu, cam: u32) -> R<u32> {
    let object = cam.wrapping_add(CAM_POSE);
    let vtable = rd32(c, object);
    let delta = c.lh(vtable.wrapping_add(POSE_SLOT_DELTA)) as u32;
    let get = rd32(c, vtable.wrapping_add(POSE_SLOT_FN));
    gcall(c, get, [object.wrapping_add(delta)])
}

/// A corner of the rider's box: the getter's answer is `&rider.position` in the game (the typed
/// field); any other answer is read through a window (a quadword load ignores the low four
/// address bits).
fn corner(c: &mut Cpu, rider: u32, at: u32) -> [FpuF32; 3] {
    let v = if at == rider.wrapping_add(RIDER_POSITION) && at & 15 == 0 {
        read_rider(c, rider, |r| r.position).map(f32::to_bits)
    } else {
        c.peek_at(&[at], |c| {
            let v = c.bus.read128(at);
            [0, 32, 64, 96].map(|bit| (v >> bit) as u32)
        })
    };
    [FpuF32(v[0]), FpuF32(v[1]), FpuF32(v[2])]
}

/// Mark the camera triggers of a cell's list that hold the rider in the list of active triggers, or
/// add them to it. Whether game code was called.
fn mark_triggers(c: &mut Cpu, mut entry: u32, active: u32, cam: u32) -> R<bool> {
    let mut called = false;
    while entry != 0 {
        if rd32(c, entry.wrapping_add(ENTRY_KIND)) == ENTRY_KIND_CAMERA_TRIGGER {
            called = true;
            let trigger = rd32(c, entry.wrapping_add(ENTRY_TRIGGER));
            let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
            let vtable = rd32(c, volume.wrapping_add(VOLUME_VTABLE));
            let delta = c.lh(vtable.wrapping_add(VOLUME_SLOT_DELTA)) as u32;
            let position = rider_position(c, cam)?;
            let holds = rd32(c, vtable.wrapping_add(VOLUME_SLOT_FN));
            if gcall(c, holds, [volume.wrapping_add(delta), position])? != 0 {
                let found = gcall(c, FIND, [active, trigger])?;
                if found == 0 {
                    gcall(c, ADD, [active, trigger])?;
                } else {
                    wr32(c, found.wrapping_add(LIST_NODE_POP_FLAG), 1);
                }
            }
        }
        entry = rd32(c, entry.wrapping_add(ENTRY_NEXT));
    }
    Ok(called)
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

    let app = rd32(c, SSX_APP);
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let nash = c.read_object::<GameModule, _>(game, |g| g.nash);
    let min = rider_position(c, cam)?;
    let max = rider_position(c, cam)?;
    let bounds = (corner(c, cam, min), corner(c, cam, max));
    touched_cells(c, nash, bounds, &mut |c, _, cell| {
        mark_triggers(c, cell.others, list_addr, cam)
    })?;

    framed(c, FRAME_SIZE, |c, frame| {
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
    use crate::difftest::cells::{self, Reached, Script, Trees};
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    const SEEDS: u32 = 400;
    /// This unit's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_2`).
    const GATE: u32 = DATA + 0x4880;
    const MAGIC: u32 = 0x5e32_0019;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const ENTRY: u32 = 0x0016_d320;

    // Counters and scripted-answer tables (fake-owned, inside the private range).
    const N_POSITION: u32 = FIX + 0x000;
    const N_CONTAINS: u32 = FIX + 0x004;
    const N_FIND: u32 = FIX + 0x008;
    const N_FINDID: u32 = FIX + 0x00c;
    const N_POP: u32 = FIX + 0x010;
    const N_REMOVE: u32 = FIX + 0x014;
    /// Nonzero: the getter answers `&rider.position` (the game's shape).
    const TYPED: u32 = FIX + 0x018;
    const T_CONTAINS: u32 = FIX + 0x080;
    const T_FIND: u32 = FIX + 0x180;
    const T_FINDID: u32 = FIX + 0x280;
    const T_POP: u32 = FIX + 0x2c0;
    const T_REMOVE: u32 = FIX + 0x380;
    /// What the calls of the walk do to the trees.
    const SCRIPT: Script = Script(FIX + 0x400);

    // Fixture objects.
    const APP: u32 = FIX + 0x1000;
    const GAME: u32 = FIX + 0x1040;
    const ROOT: u32 = FIX + 0x1100;
    const THIS: u32 = FIX + 0x1400;
    const CAM: u32 = FIX + 0x1800;
    /// The pose table and the volume lie past the rider's 0xb40 bytes (it can be adopted).
    const POSE_VT: u32 = FIX + 0x3000;
    const VOL: u32 = FIX + 0x3100;
    const VOL_VT: u32 = FIX + 0x2400;
    const TRIG: u32 = FIX + 0x2500;
    const TRIG2: u32 = FIX + 0x2540;
    const NODE_A: u32 = FIX + 0x2600;
    const NODE_B: u32 = FIX + 0x2640;
    const REC_A: u32 = FIX + 0x2680;
    const REC_B: u32 = FIX + 0x26c0;
    const FOUND: u32 = FIX + 0x2800;
    const ACT_POP_A: u32 = FIX + 0x2c00;
    const ACT_PUSH: u32 = FIX + 0x2c10;
    const ACT_FIND: u32 = FIX + 0x2c20;
    const ACT_POP_B: u32 = FIX + 0x2c30;
    /// What the getter answers: the two corners of the box, then the position.
    const POSITIONS: u32 = FIX + 0x2d00;
    const ENTRIES: u32 = FIX + 0x4000;
    const CELLS: u32 = FIX + 0x8000;
    /// The functions behind the volume's `containsPoint` and the rider's getter: real addresses,
    /// whose override slots hold this module's gated fakes.
    const CONTAINS_FN: u32 = 0x0016_c628;
    const POSITION_FN: u32 = 0x0017_6808;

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
        SCRIPT.end_call(c);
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
        SCRIPT.end_call(c);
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

    fn fake_position(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_position),
                ssx3_ee::s02::f_00176808__generated,
            );
        }
        let n = next_call(c, N_POSITION);
        if c.bus.read32(TYPED) != 0 {
            answer(c, CAM + RIDER_POSITION);
        } else {
            answer(c, POSITIONS + 0x10 * n.min(2));
        }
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
        SCRIPT.end_call(c);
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
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00176808),
            fake_position,
            prev_cell(fake_position),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C628),
            fake_contains,
            prev_cell(fake_contains),
        );
        c.bus.write32(GATE, MAGIC);
        for at in [
            N_POSITION, N_CONTAINS, N_FIND, N_FINDID, N_POP, N_REMOVE, TYPED,
        ] {
            c.bus.write32(at, 0);
        }
    }

    /// Riders with and without a view; a hash with camera triggers and other items, which the calls
    /// change; triggers that hold the rider or not, active before or not; active triggers that go,
    /// with the action of the stack, of another trigger or none, and new ones.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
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
        put32(c, POSE_VT + POSE_SLOT_FN, POSITION_FN);
        put32(c, VOL + VOLUME_VTABLE, VOL_VT);
        c.bus.write16(VOL_VT + VOLUME_SLOT_DELTA, vol_delta as u16);
        put32(c, VOL_VT + VOLUME_SLOT_FN, CONTAINS_FN);

        put32(c, TRIG + TRIGGER_VOLUME, VOL);
        put32(c, TRIG2 + TRIGGER_VOLUME, VOL);

        cells::put_margins(c);
        let levels = (seed / 3 % 4) as i32;
        let entry = |c: &mut Cpu, r: &mut Rng, at: u32| {
            put32(c, at + ENTRY_KIND, cells::pick(r, &[3, 4, 4, 5]));
            put32(c, at + ENTRY_TRIGGER, cells::pick(r, &[TRIG, TRIG2]));
        };
        let trees = Trees::put(c, &mut r, levels, [ROOT, CELLS, ENTRIES, 0x10], &entry);
        SCRIPT.put(c, &mut r, seed, &trees);
        let (min, max) = cells::pick_box(&mut r, seed, levels);
        for (at, corner) in [(POSITIONS, min), (POSITIONS + 0x10, max)] {
            for (i, v) in corner.into_iter().enumerate() {
                put32(c, at + 4 * i as u32, v.to_bits());
            }
        }
        // A third of the seeds take the game's shape: the getter answers the rider's position
        // (both corners the same point), adopted with wrong bytes behind it in half of them.
        let typed = r.next_u32() % 3;
        if typed != 0 {
            put32(c, TYPED, 1);
            for (i, v) in min.into_iter().enumerate() {
                put32(c, CAM + RIDER_POSITION + 4 * i as u32, v.to_bits());
            }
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
        if typed == 2 {
            crate::difftest::adopt_stale::<ssx3_game_base::race::Rider>(c, CAM);
        }
    }

    /// The walk is one function here: the calls of the old one for its parts do not count. The
    /// others take no floats; the old walk leaves some of its own.
    fn no_walks(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let [target, a0, a1, a2, a3, _, _] = *call;
        match target as u32 {
            0x0017_4848 | 0x0017_6890 | 0x0032_8360 => fakes::Map::Drop(0),
            _ => fakes::Map::As([target, a0, a1, a2, a3, 0, 0]),
        }
    }

    #[test]
    fn camera_trigger_man_update_for_rider_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s02::f_0016d320__generated,
            a_camera_trigger_man_update_for_rider,
            SEEDS,
            &setup,
            no_walks,
            &[],
        );
    }

    /// The fixture has riders without triggers and with many, and calls that change the hash.
    #[test]
    fn the_fixture_reaches_every_case() {
        let mut reached = Reached::default();
        for seed in 0..crate::difftest::seed_count(SEEDS) {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            a_camera_trigger_man_update_for_rider(&mut c);
            reached.count(&mut c, SCRIPT);
        }
        reached.check();
    }
}
