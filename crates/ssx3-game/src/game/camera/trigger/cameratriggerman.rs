//! `src/camera/trigger/cameratriggerman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::{r32, ret};
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::animation::rideranimbase::sw;

pub(crate) use crate::game::fe::feasyncfile::lw_7 as lw;
pub(crate) use crate::game::main::ssxapp::oc429_at;
use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_c9b0,
        camera_trigger_man_unload,
        "CameraTriggerMan_Unload",
    ),
    (
        0x0016_cf18,
        camera_trigger_man_empty_global_call,
        "CameraTriggerMan_EmptyGlobalCall",
    ),
    (
        0x0016_d210,
        camera_trigger_stack_ctor,
        "CameraTriggerStack_ctor",
    ),
    (
        0x0016_d238,
        camera_trigger_man_push_trigger_stack,
        "CameraTriggerMan_PushTriggerStack",
    ),
    (
        0x0016_d260,
        camera_trigger_man_pop_trigger_stack,
        "CameraTriggerMan_PopTriggerStack",
    ),
    (
        0x0016_d320,
        camera_trigger_man_update_for_rider,
        "CameraTriggerMan_UpdateForRider",
    ),
    (
        0x0016_cbe0,
        camera_trigger_man_remove_all_triggers,
        "CameraTriggerMan_RemoveAllTriggers",
    ),
    (
        0x0016_cf48,
        camera_trigger_man_update_triggers,
        "CameraTriggerMan_UpdateTriggers",
    ),
    (
        0x0016_ca10,
        camera_trigger_man_empty_hook,
        "CameraTriggerMan_EmptyHook",
    ),
    (
        0x0016_ce30,
        oc436_camera_trigger_man_reload,
        "CameraTriggerMan_Reload",
    ),
    (
        0x0016_cec8,
        camera_trigger_man_reload_if_global,
        "CameraTriggerMan_ReloadIf_Global",
    ),
    (
        0x0016_cef0,
        camera_trigger_man_reload_if,
        "CameraTriggerMan_ReloadIf",
    ),
    (
        0x0016_d1b8,
        camera_trigger_man_update_triggers_mask2,
        "CameraTriggerMan_UpdateTriggersMask2",
    ),
    (
        0x0016_d200,
        oc436_camera_trigger_stack_clear,
        "CameraTriggerStack_Clear",
    ),
    (
        0x0016_cdc8,
        camera_trigger_man_load,
        "CameraTriggerMan_Load",
    ),
    (
        0x0016_cea8,
        camera_trigger_man_remove_trigger_regions_wrapper,
        "CameraTriggerMan_RemoveTriggerRegions_Wrapper",
    ),
    (
        0x0016_cf40,
        camera_trigger_man_empty_stub,
        "CameraTriggerMan_EmptyStub",
    ),
    (
        0x0016_d1d8,
        camera_trigger_man_update_triggers_mask1,
        "CameraTriggerMan_UpdateTriggersMask1",
    ),
    (
        0x0016_ca18,
        camera_trigger_man_remove_trigger_regions,
        "CameraTriggerMan_RemoveTriggerRegions",
    ),
    (
        0x0016_e1d8,
        camera_trigger_apply_action,
        "CameraTrigger_ApplyAction",
    ),
    (
        0x0016_c428,
        camera_trigger_man_read_trigger,
        "CameraTriggerMan_ReadTrigger",
    ),
    (
        0x0016_c4c8,
        camera_trigger_man_read_trigger_volume,
        "CameraTriggerMan_ReadTriggerVolume",
    ),
    (
        0x0016_c4f0,
        camera_trigger_man_read_bound_obj_action,
        "CameraTriggerMan_ReadBoundObjAction",
    ),
    (
        0x0016_c518,
        camera_trigger_man_read_trigger_action,
        "CameraTriggerMan_ReadTriggerAction",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::be::beintmission::callee::CAMERA_TRIGGER_EMPTY_STUB;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::CAMERA_TRIGGER_STACK_CLEAR;

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::ACTIVE_CAMERA_TRIGGER_LIST_CLEAR;

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::CAMERA_TRIGGER_MAN_CLEAR_DATA;
    pub(crate) use crate::game::scripter::ssxscriptengine::callee::CAMERA_TRIGGER_MAN_REMOVE_ALL_TRIGGERS;
    pub(crate) use crate::game::scripter::ssxscriptengine::callee::CAMERA_TRIGGER_STACK_CLEAR_2;

    pub const CLEAR_FLAGS: Callee = Callee {
        addr: 0x0016_c678,
        f: ee::s02::f_0016c678,
    };

    pub const FIND: Callee = Callee {
        addr: 0x0016_c6b0,
        f: ee::s02::f_0016c6b0,
    };

    pub const ADD: Callee = Callee {
        addr: 0x0016_c718,
        f: ee::s02::f_0016c718,
    };

    pub const FIND_BY_ID: Callee = Callee {
        addr: 0x0016_c6e0,
        f: ee::s02::f_0016c6e0,
    };

    pub const REMOVE: Callee = Callee {
        addr: 0x0016_c778,
        f: ee::s02::f_0016c778,
    };

    pub const POP_TRIGGER: Callee = Callee {
        addr: 0x0016_d260,
        f: ee::s02::f_0016d260,
    };

    pub const PUSH_TRIGGER: Callee = Callee {
        addr: 0x0016_d238,
        f: ee::s02::f_0016d238,
    };

    pub const APPLY_ACTION: Callee = Callee {
        addr: 0x0016_e1d8,
        f: ee::s02::f_0016e1d8,
    };

    pub const COLLECT_NODE: Callee = Callee {
        addr: 0x0017_6890,
        f: ee::s02::f_00176890,
    };

    pub const COLLECT_BOX: Callee = Callee {
        addr: 0x0017_4848,
        f: ee::s02::f_00174848,
    };

    pub const CLASSIFY_AABB: u32 = 0x0032_8360;
}

// ---------------------------------------------------------------------------
// Camera triggers.

/// `void CameraTriggerMan_PushTriggerStack(CameraTriggerMan *man, uint value)`
/// (0x16d238): write `value` into `man->stack[man->count]` and at +0x4, then
/// bump the count.
pub fn camera_trigger_man_push_trigger_stack(c: &mut Cpu) {
    let man = Addr(abi::arg(c, 0));
    let value = c.g[A1][0];
    c.cycles += 9;
    let count = man.lw(c) as u32;
    let slot = man.0.wrapping_add(count << 2);
    c.g[V0][0] = sx(slot);
    Addr(slot).off(0x8).sw(c, value);
    man.off(0x4).sw(c, value);
    let count = man.lw(c) as u32;
    c.g[V0][0] = sx(count.wrapping_add(1));
    man.sw(c, c.g[V0][0]);
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// CameraTriggerMan_EmptyGlobalCall.

/// `void CameraTriggerMan_EmptyGlobalCall(CameraTriggerMan* m)` (0x16cf18):
/// `CameraTriggerMan_EmptyStub(D_004C5830, m)`.
pub fn camera_trigger_man_empty_global_call(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        c.g[A1][0] = c.g[A0][0];
        let frame = Frame::open(c, 0x10);
        c.g[A0][0] = 0x004c_0000;
        frame.save_ra(c, 0);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x5830));
        callee::CAMERA_TRIGGER_EMPTY_STUB.call(c, 0x0016_cf30)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Camera trigger stack and array element destructors.

/// `cCameraTriggerStack* CameraTriggerStack_ctor(cCameraTriggerStack* self)`
/// (0x16d210): clear the stack and return it.
pub fn camera_trigger_stack_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        callee::CAMERA_TRIGGER_STACK_CLEAR.call(c, 0x0016_d224)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0);
        frame.restore(c, S0, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void CameraTriggerMan_Unload(CameraTriggerMan* m)` (0x16c9b0): purge both
/// active lists and both stacks, remove every trigger, clear the data and
/// reset the chase controllers.
pub fn camera_trigger_man_unload(c: &mut Cpu) {
    c.cycles += 22;
    let frame = Frame::open(c, 0x20);
    frame.save(c, S0, 0x10);
    c.g[S0][0] = c.g[A0][0];
    frame.save_ra(c, 0);
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x14));
    if callee::ACTIVE_CAMERA_TRIGGER_LIST_CLEAR
        .call(c, 0x0016_c9c8)
        .is_err()
    {
        return;
    }
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
    if callee::ACTIVE_CAMERA_TRIGGER_LIST_CLEAR
        .call(c, 0x0016_c9d0)
        .is_err()
    {
        return;
    }
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
    if callee::CAMERA_TRIGGER_STACK_CLEAR_2
        .call(c, 0x0016_c9d8)
        .is_err()
    {
        return;
    }
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x3c));
    if callee::CAMERA_TRIGGER_STACK_CLEAR_2
        .call(c, 0x0016_c9e0)
        .is_err()
    {
        return;
    }
    c.g[A0][0] = c.g[S0][0];
    if callee::CAMERA_TRIGGER_MAN_REMOVE_ALL_TRIGGERS
        .call(c, 0x0016_c9e8)
        .is_err()
    {
        return;
    }
    c.g[A0][0] = c.g[S0][0];
    if callee::CAMERA_TRIGGER_MAN_CLEAR_DATA
        .call(c, 0x0016_c9f0)
        .is_err()
    {
        return;
    }
    if call_ptr(c, 0x0015_dc18, 0x0016_c9f8).is_err() {
        return;
    }
    frame.restore(c, S0, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
}

// ---------------------------------------------------------------------------
// `CameraTriggerMan_PopTriggerStack` (0x0016d260).
//
// `int CameraTriggerMan::PopTriggerStack(TriggerStack* s, int key, int* changed,
//  int* out)`: remove `key` from the stack; report whether the top changed.

pub fn camera_trigger_man_pop_trigger_stack(c: &mut Cpu) {
    c.cycles += 3;
    let stack = c.g[A0][0] as u32;
    let key = c.g[A1][0];
    let changed = c.g[A2][0] as u32;
    let out = c.g[A3][0] as u32;
    let mut t1 = lw(c, stack, 0);
    c.g[T1][0] = t1;
    c.g[T0][0] = 0;
    if t1 != 0 {
        c.cycles += 3;
        let mut i: u32 = 0;
        let mut v1 = stack.wrapping_add(8);
        let t2 = v1;
        c.g[V1][0] = sx(v1);
        c.g[T2][0] = sx(t2);
        loop {
            c.cycles += 3;
            let v0 = lw(c, v1, 0);
            if v0 != key {
                t1 = lw(c, stack, 0);
                c.g[T1][0] = t1;
            } else {
                c.cycles += 4;
                let mut j = i.wrapping_add(1);
                c.g[A1][0] = sx(j);
                let in_range = (j as u64) < t1;
                c.g[V0][0] = in_range as u64;
                c.g[V0][0] = sx(j << 2);
                if in_range {
                    c.cycles += 1;
                    v1 = (j << 2).wrapping_add(t2);
                    c.g[V1][0] = sx(v1);
                    loop {
                        c.cycles += 7;
                        let v = lw(c, v1, 0);
                        j = j.wrapping_add(1);
                        c.g[A1][0] = sx(j);
                        sw(c, v1.wrapping_sub(4), 0, v);
                        c.g[V0][0] = lw(c, stack, 0);
                        c.g[V0][0] = ((j as u64) < c.g[V0][0]) as u64;
                        let more = c.g[V0][0] != 0;
                        v1 = v1.wrapping_add(4);
                        c.g[V1][0] = sx(v1);
                        if !more {
                            break;
                        }
                        if crate::events::event_due(c) {
                            crate::events::deliver_event_here(c, 0x0016_d298);
                        }
                    }
                }
                c.g[A1][0] = sx(i.wrapping_add(1));
                c.cycles += 4;
                c.g[V0][0] = lw(c, stack, 0);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                sw(c, stack, 0, c.g[V0][0]);
                break;
            }
            c.cycles += 4;
            c.g[T0][0] = sx(i.wrapping_add(1));
            i = i.wrapping_add(1);
            c.g[V0][0] = ((i as u64) < c.g[T1][0]) as u64;
            let more = c.g[V0][0] != 0;
            c.g[V1][0] = sx(v1.wrapping_add(4));
            v1 = v1.wrapping_add(4);
            if !more {
                break;
            }
            if crate::events::event_due(c) {
                crate::events::deliver_event_here(c, 0x0016_d278);
            }
        }
    }
    c.cycles += 3;
    let count = lw(c, stack, 0);
    let v0 = sx((count as u32).wrapping_sub(1));
    if count == 0 {
        c.cycles += 3;
        sw(c, changed, 0, 0);
        c.g[V0][0] = 1;
        abi::ret(c);
        return;
    }
    let top = lw(c, stack, 4);
    c.cycles += 6;
    let slot = (v0 as u32) << 2;
    let addr = (stack as u64).wrapping_add(slot as u64);
    let item = lw(c, addr as u32, 8);
    c.g[A0][0] = item;
    c.g[V1][0] = top;
    c.g[V0][0] = 1;
    if item != top {
        c.cycles += 2;
        sw(c, changed, 0, 1);
        sw(c, out, 0, item);
    } else {
        c.cycles += 2;
        sw(c, changed, 0, 0);
    }
    c.cycles += 2;
    c.g[V0][0] = 0;
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Small helpers.

#[inline]
pub(crate) fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// Where a value comes from at an instruction of the original: a register
/// or a word on the frame (`lw(off(sp))`).
#[derive(Clone, Copy)]
pub(crate) enum Src2 {
    Reg(usize),
    Stack(u32),
}

impl Src2 {
    fn get(self, c: &mut Cpu) -> u64 {
        match self {
            Src2::Reg(r) => c.g[r][0],
            Src2::Stack(off) => Addr((c.g[SP][0] as u32).wrapping_add(off)).lw(c),
        }
    }
}

/// What a pass leaves behind when it does not process its list.
#[derive(Clone, Copy)]
pub(crate) enum End {
    /// `a0 = *(sp + 0x44)` (trigger count).
    Count,
    /// `v0 = *(s6 + off)` (next category's flag).
    Field(u32),
    /// `v1 = *(sp + 0x48)` (count * 4).
    Stack48,
}

pub(crate) fn apply_end(c: &mut Cpu, end: End) {
    match end {
        End::Count => c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x44)).lw(c),
        End::Field(off) => c.g[V0][0] = Addr(r32(c, S6).wrapping_add(off)).lw(c),
        End::Stack48 => c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x48)).lw(c),
    }
}

/// One category pass of `CameraTriggerMan_UpdateForRider`: test the
/// category's spatial key against the rider box, walk the trigger list
/// marking matching nodes (`*(node + 0xc) = marker`), then collect the
/// octree node's eight child trigger lists.
///
/// The original keeps its state in s0..s7/a0..a3/v0/v1; this helper does the
/// same (it is passed the descriptor and reads/writes those registers) so
/// the callees see exactly the registers the generated body leaves for
/// them, and so the event back edge can be delivered at `resume_pc`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn category_pass(
    c: &mut Cpu,
    presence_gate: bool,
    desc: Src2,
    s0: Option<u32>,
    s1: Option<u32>,
    gate_cycles: u64,
    gate_ret: u32,
    box_a0: Src2,
    box_t1: Src2,
    child_rets: &[u32; 8],
    marker_reg: usize,
    type_reg: usize,
    loop_cycles: u64,
    resume_pc: u32,
    end: End,
    box_ret: u32,
    vtable_rets: [u32; 4],
    setup: Option<(usize, u64)>,
    setup_cycles: u64,
) -> Flow {
    // The first category tests the list head itself rather than a flag.
    if presence_gate {
        let d = desc.get(c);
        c.g[S5][0] = Addr((d as u32).wrapping_add(0x10)).lw(c);
        if c.g[S5][0] == 0 {
            c.cycles += 1;
            apply_end(c, end);
            return Ok(());
        }
    }

    c.cycles += gate_cycles;
    if let Some(off) = s0 {
        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(off));
    }
    if let Some(off) = s1 {
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(off));
    }
    let d = desc.get(c);
    if !presence_gate {
        c.g[S5][0] = Addr((d as u32).wrapping_add(0x10)).lw(c);
    }
    c.g[A0][0] = d;
    c.g[RA][0] = sx(gate_ret);
    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
    call_ptr(c, callee::CLASSIFY_AABB, gate_ret)?;

    // 1 = outside, 2 = overlapping/partial, 0 = inside.
    c.g[V1][0] = c.g[V0][0];
    let nonzero = c.g[V1][0] != 0;
    c.g[V0][0] = 2;
    if nonzero {
        c.cycles += 2;
        let differs = c.g[V1][0] != c.g[V0][0];
        apply_end(c, end);
        if !differs {
            c.cycles += 7;
            let a0 = box_a0.get(c);
            let t1 = box_t1.get(c);
            c.g[A0][0] = a0;
            c.g[T0][0] = c.g[S5][0];
            c.g[T1][0] = t1;
            c.g[A1][0] = c.g[S4][0];
            c.g[A2][0] = c.g[S4][0];
            c.g[RA][0] = sx(box_ret);
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            callee::COLLECT_BOX.call(c, box_ret)?;
            // `break` to the block after the box call: one cycle and the
            // category's end value (A0/V0/V1).
            c.cycles += 1;
            apply_end(c, end);
        }
        return Ok(());
    }

    // The list of trigger objects attached to this octree node.
    c.cycles += 3;
    c.g[S2][0] = Addr(r32(c, S5).wrapping_add(0x28)).lw(c);
    if c.g[S2][0] == 0 {
        c.g[A0][0] = Addr(r32(c, S5)).lw(c);
    } else {
        c.cycles += setup_cycles;
        if let Some((reg, val)) = setup {
            c.g[reg][0] = val;
        }
        if marker_reg == S6 {
            // The last category compares against 4 in s7 and marks with s6.
            c.g[S7][0] = 4;
        }
        c.g[V0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
        loop {
            c.cycles += loop_cycles;
            c.g[type_reg][0] = 4;
            if c.g[V0][0] != c.g[type_reg][0] {
                c.g[S2][0] = Addr(r32(c, S2)).lw(c);
            } else {
                c.cycles += 18;
                c.g[S3][0] = Addr(r32(c, S2).wrapping_add(0xc)).lw(c);
                c.g[A0][0] = Addr(r32(c, S4).wrapping_add(4)).lw(c);
                c.g[S0][0] = Addr(r32(c, S3).wrapping_add(8)).lw(c);
                c.g[A2][0] = Addr(r32(c, A0).wrapping_add(0x6c0)).lw(c);
                c.g[S1][0] = Addr(r32(c, S0).wrapping_add(0x24)).lw(c);
                c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6c0));
                c.g[V1][0] = Addr(r32(c, A2).wrapping_add(0x28)).lh(c);
                c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x38)).lh(c);
                c.g[V0][0] = Addr(r32(c, A2).wrapping_add(0x2c)).lw(c);
                c.g[A0][0] = add32(c.g[A0][0], c.g[V1][0]);
                let target = r32(c, V0);
                c.g[RA][0] = sx(vtable_rets[0]);
                c.g[S0][0] = add32(c.g[S0][0], c.g[A1][0]);
                call_ptr(c, target, vtable_rets[0])?;
                c.g[V1][0] = Addr(r32(c, S1).wrapping_add(0x3c)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                let target = r32(c, V1);
                c.g[RA][0] = sx(vtable_rets[1]);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, target, vtable_rets[1])?;
                if c.g[V0][0] == 0 {
                    c.g[S2][0] = Addr(r32(c, S2)).lw(c);
                } else {
                    c.cycles += 5;
                    c.g[A0][0] = Addr(r32(c, S4)).lw(c);
                    c.g[RA][0] = sx(vtable_rets[2]);
                    c.g[A1][0] = c.g[S3][0];
                    callee::FIND.call(c, vtable_rets[2])?;
                    if c.g[V0][0] == 0 {
                        c.g[A0][0] = Addr(r32(c, S4)).lw(c);
                        c.cycles += 2;
                        c.g[RA][0] = sx(vtable_rets[3]);
                        c.g[A1][0] = c.g[S3][0];
                        callee::ADD.call(c, vtable_rets[3])?;
                    } else {
                        c.cycles += 2;
                        c.sw(r32(c, V0).wrapping_add(0xc), c.g[marker_reg][0]);
                    }
                    c.cycles += 1;
                    c.g[S2][0] = Addr(r32(c, S2)).lw(c);
                }
            }
            c.cycles += 2;
            if c.g[S2][0] != 0 {
                c.g[V0][0] = Addr(r32(c, S2).wrapping_add(8)).lw(c);
                if event_due(c) {
                    deliver_event_here(c, resume_pc);
                }
                continue;
            }
            c.cycles += 1;
            c.g[A0][0] = Addr(r32(c, S5)).lw(c);
            break;
        }
    }

    // The node's eight child octree entries.
    for (i, ret) in child_rets.iter().enumerate() {
        c.cycles += 2;
        if c.g[A0][0] != 0 {
            c.cycles += if i == 7 { 4 } else { 3 };
            c.g[RA][0] = sx(*ret);
            c.g[A1][0] = c.g[S4][0];
            callee::COLLECT_NODE.call(c, *ret)?;
        }
        if i < 7 {
            c.g[A0][0] = Addr(r32(c, S5).wrapping_add(4 * (i as u32 + 1))).lw(c);
        }
    }
    apply_end(c, end);
    Ok(())
}

// ---------------------------------------------------------------------------
// CameraTriggerMan_UpdateForRider.

/// `void CameraTriggerMan_UpdateForRider(CameraTriggerMan*, Rider*)`
/// (0x16d320): clear the trigger flags for this rider's slot, classify the
/// rider's bounding box against each of the eight camera-trigger categories,
/// mark the triggers that contain it, collect the octree child lists, then
/// pop/apply the triggers the rider just left and push/apply the ones it
/// entered.
pub fn camera_trigger_man_update_for_rider(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x100);
        frame.save(c, FP, 0x70);
        frame.save(c, S0, 0xf0);
        c.g[FP][0] = c.g[A1][0];
        frame.save(c, S1, 0xe0);
        frame.save(c, S2, 0xd0);
        frame.save(c, S3, 0xc0);
        frame.save(c, S4, 0xb0);
        frame.save(c, S5, 0xa0);
        frame.save(c, S6, 0x90);
        frame.save(c, S7, 0x80);
        frame.save_ra(c, 0x60);
        c.sw(frame.at(c, 0x40), c.g[A0][0]);

        c.g[V0][0] = Addr(r32(c, FP).wrapping_add(0x874)).lw(c);
        let skip = c.g[V0][0] == 0;
        c.g[V1][0] = 0;
        if !skip {
            c.cycles += 2;
            c.g[V0][0] = Addr(r32(c, FP).wrapping_add(0x87c)).lw(c);
            c.g[V1][0] = (0u64 < c.g[V0][0]) as u64;
        }

        c.cycles += 2;
        let inactive = c.g[V1][0] == 0;
        c.g[S1][0] = sx(r32(c, FP).wrapping_add(0x6c0));
        if inactive {
            c.cycles += 12;
            frame.restore(c, S0, 0xf0);
            frame.restore(c, S1, 0xe0);
            frame.restore(c, S2, 0xd0);
            frame.restore(c, S3, 0xc0);
            frame.restore(c, S4, 0xb0);
            frame.restore(c, S5, 0xa0);
            frame.restore(c, S6, 0x90);
            frame.restore(c, S7, 0x80);
            frame.restore(c, FP, 0x70);
            frame.restore_ra(c, 0x60);
            frame.close(c);
            return Ok(());
        }

        // Clear this rider's flag words: this + 0x14 + count * 4.
        c.cycles += 33;
        c.g[V0][0] = Addr(r32(c, FP).wrapping_add(0x870)).lw(c);
        c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
        c.g[S0][0] = sx((r32(c, V0)) << 2);
        c.sw(frame.at(c, 0x44), c.g[V0][0]);
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(0x14));
        c.g[RA][0] = sx(0x0016_d38c);
        c.g[A0][0] = add32(c.g[V1][0], c.g[A0][0]);
        callee::CLEAR_FLAGS.call(c, 0x0016_d38c)?;

        // CameraTriggerMan from world->game->trigger manager.
        c.g[V1][0] = Addr(r32(c, GP).wrapping_sub(0x848)).lw(c);
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x84)).lw(c);
        c.g[S0][0] = add32(c.g[S0][0], c.g[A0][0]);
        c.g[A1][0] = Addr(r32(c, FP).wrapping_add(0x6c0)).lw(c);
        c.g[S6][0] = Addr(r32(c, V0).wrapping_add(0x20)).lw(c);
        c.g[S0][0] = sx(r32(c, S0).wrapping_add(0x14));
        c.sw(frame.at(c, 0), c.g[S0][0]);
        c.sw(frame.at(c, 4), c.g[FP][0]);

        // Two virtual calls on the rider's pose object (the two quadwords
        // they return are the rider's bounding box, copied to the frame).
        c.g[A0][0] = Addr(r32(c, A1).wrapping_add(0x28)).lh(c);
        c.g[V0][0] = Addr(r32(c, A1).wrapping_add(0x2c)).lw(c);
        let target = r32(c, V0);
        c.g[RA][0] = sx(0x0016_d3c0);
        c.g[A0][0] = add32(c.g[S1][0], c.g[A0][0]);
        call_ptr(c, target, 0x0016_d3c0)?;
        c.g[V1][0] = Addr(r32(c, FP).wrapping_add(0x6c0)).lw(c);
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0x28)).lh(c);
        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x2c)).lw(c);
        let target = r32(c, V0);
        c.g[RA][0] = sx(0x0016_d3d8);
        c.g[A0][0] = add32(c.g[S1][0], c.g[A0][0]);
        call_ptr(c, target, 0x0016_d3d8)?;
        c.lq(3, r32(c, S0));
        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.lq(4, r32(c, V0));
        c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S5][0] = Addr(r32(c, S6).wrapping_add(0x10)).lw(c);
        let no_head = c.g[S5][0] == 0;
        c.g[S4][0] = c.g[SP][0];

        // Category 0: the manager's first list (no flag; the head is the
        // test), its box collected with the manager as the second key.
        if !no_head {
            category_pass(
                c,
                true,
                Src2::Reg(S6),
                Some(0x30),
                None,
                7,
                0x0016_d404,
                Src2::Reg(S0),
                Src2::Reg(S6),
                &[
                    0x0016_d4c0,
                    0x0016_d4d4,
                    0x0016_d4e8,
                    0x0016_d4fc,
                    0x0016_d510,
                    0x0016_d524,
                    0x0016_d538,
                    0x0016_d54c,
                ],
                S7,
                V1,
                3,
                0x0016_d428,
                End::Count,
                0x0016_d578,
                [0x0016_d464, 0x0016_d474, 0x0016_d488, 0x0016_d4a0],
                Some((S7, 1)),
                3,
            )?;
        } else {
            c.cycles += 1;
            c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x44)).lw(c);
        }

        // Cache the remaining category descriptors and flag fields.
        c.cycles += 16;
        c.g[V1][0] = sx(r32(c, S6).wrapping_add(0x3c));
        c.g[V0][0] = Addr(r32(c, S6).wrapping_add(0x24)).lw(c);
        c.g[S0][0] = sx(r32(c, S6).wrapping_add(0x14));
        c.g[A0][0] = sx(r32(c, A0) << 2);
        c.sw(frame.at(c, 0x4c), c.g[V1][0]);
        c.sw(frame.at(c, 0x48), c.g[A0][0]);
        c.g[V1][0] = sx(r32(c, S6).wrapping_add(0x64));
        c.g[A0][0] = sx(r32(c, S6).wrapping_add(0x50));
        c.sw(frame.at(c, 0x54), c.g[V1][0]);
        c.sw(frame.at(c, 0x50), c.g[A0][0]);
        c.g[V1][0] = sx(r32(c, S6).wrapping_add(0x8c));
        c.g[A0][0] = sx(r32(c, S6).wrapping_add(0x78));
        c.g[S7][0] = sx(r32(c, S6).wrapping_add(0x28));
        c.sw(frame.at(c, 0x58), c.g[A0][0]);
        let skip = c.g[V0][0] == 0;
        c.sw(frame.at(c, 0x5c), c.g[V1][0]);
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(S0),
                None,
                Some(0x31),
                8,
                0x0016_d5d0,
                Src2::Reg(S1),
                Src2::Reg(S0),
                &[
                    0x0016_d68c,
                    0x0016_d6a0,
                    0x0016_d6b4,
                    0x0016_d6c8,
                    0x0016_d6dc,
                    0x0016_d6f0,
                    0x0016_d704,
                    0x0016_d718,
                ],
                V1,
                A0,
                3,
                0x0016_d5f0,
                End::Field(0x38),
                0x0016_d744,
                [0x0016_d62c, 0x0016_d63c, 0x0016_d650, 0x0016_d66c],
                None,
                2,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Field(0x38));
        }

        c.cycles += 2;
        let skip = c.g[V0][0] == 0;
        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x32));
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(S7),
                None,
                None,
                7,
                0x0016_d760,
                Src2::Reg(S0),
                Src2::Reg(S7),
                &[
                    0x0016_d81c,
                    0x0016_d830,
                    0x0016_d844,
                    0x0016_d858,
                    0x0016_d86c,
                    0x0016_d880,
                    0x0016_d894,
                    0x0016_d8a4,
                ],
                S7,
                A0,
                3,
                0x0016_d780,
                End::Field(0x4c),
                0x0016_d8d0,
                [0x0016_d7bc, 0x0016_d7cc, 0x0016_d7e0, 0x0016_d7f8],
                Some((S7, 1)),
                2,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Field(0x4c));
        }

        c.cycles += 2;
        let skip = c.g[V0][0] == 0;
        c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x4c)).lw(c);
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(V0),
                Some(0x33),
                None,
                8,
                0x0016_d8f0,
                Src2::Reg(S0),
                Src2::Stack(0x4c),
                &[
                    0x0016_d9a8,
                    0x0016_d9bc,
                    0x0016_d9d0,
                    0x0016_d9e4,
                    0x0016_d9f8,
                    0x0016_da0c,
                    0x0016_da20,
                    0x0016_da34,
                ],
                S7,
                V1,
                3,
                0x0016_d910,
                End::Field(0x60),
                0x0016_da60,
                [0x0016_d94c, 0x0016_d95c, 0x0016_d970, 0x0016_d988],
                Some((S7, 1)),
                2,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Field(0x60));
        }

        c.cycles += 2;
        let skip = c.g[V0][0] == 0;
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x50)).lw(c);
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(A0),
                Some(0x34),
                None,
                7,
                0x0016_da7c,
                Src2::Reg(S0),
                Src2::Stack(0x50),
                &[
                    0x0016_db38,
                    0x0016_db4c,
                    0x0016_db60,
                    0x0016_db74,
                    0x0016_db88,
                    0x0016_db9c,
                    0x0016_dbb0,
                    0x0016_dbc4,
                ],
                S7,
                V1,
                3,
                0x0016_daa0,
                End::Field(0x74),
                0x0016_dbf0,
                [0x0016_dadc, 0x0016_daec, 0x0016_db00, 0x0016_db18],
                Some((S7, 1)),
                3,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Field(0x74));
        }

        c.cycles += 2;
        let skip = c.g[V0][0] == 0;
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x54)).lw(c);
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(A0),
                Some(0x35),
                None,
                7,
                0x0016_dc0c,
                Src2::Reg(S0),
                Src2::Stack(0x54),
                &[
                    0x0016_dcc8,
                    0x0016_dcdc,
                    0x0016_dcf0,
                    0x0016_dd04,
                    0x0016_dd18,
                    0x0016_dd2c,
                    0x0016_dd40,
                    0x0016_dd54,
                ],
                S7,
                V1,
                3,
                0x0016_dc30,
                End::Field(0x88),
                0x0016_dd80,
                [0x0016_dc6c, 0x0016_dc7c, 0x0016_dc90, 0x0016_dca8],
                Some((S7, 1)),
                3,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Field(0x88));
        }

        c.cycles += 2;
        let skip = c.g[V0][0] == 0;
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x58)).lw(c);
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(A0),
                Some(0x36),
                None,
                7,
                0x0016_dd9c,
                Src2::Reg(S0),
                Src2::Stack(0x58),
                &[
                    0x0016_de58,
                    0x0016_de6c,
                    0x0016_de80,
                    0x0016_de94,
                    0x0016_dea8,
                    0x0016_debc,
                    0x0016_ded0,
                    0x0016_dee4,
                ],
                S7,
                V1,
                3,
                0x0016_ddc0,
                End::Field(0x9c),
                0x0016_df10,
                [0x0016_ddfc, 0x0016_de0c, 0x0016_de20, 0x0016_de38],
                Some((S7, 1)),
                3,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Field(0x9c));
        }

        c.cycles += 2;
        let skip = c.g[V0][0] == 0;
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x5c)).lw(c);
        if !skip {
            category_pass(
                c,
                false,
                Src2::Reg(A0),
                Some(0x37),
                None,
                7,
                0x0016_df2c,
                Src2::Reg(S0),
                Src2::Stack(0x5c),
                &[
                    0x0016_dfe8,
                    0x0016_dff8,
                    0x0016_e00c,
                    0x0016_e020,
                    0x0016_e034,
                    0x0016_e048,
                    0x0016_e05c,
                    0x0016_e070,
                ],
                S6,
                S7,
                2,
                0x0016_df50,
                End::Stack48,
                0x0016_e09c,
                [0x0016_df88, 0x0016_df98, 0x0016_dfac, 0x0016_dfc4],
                Some((S6, 1)),
                3,
            )?;
        } else {
            c.cycles += 1;
            apply_end(c, End::Stack48);
        }

        // Triggers that just became inactive: pop from the stack box, apply
        // the action, or apply the matching trigger's action, then unlink.
        c.cycles += 5;
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
        c.g[V0][0] = add32(c.g[V1][0], c.g[A0][0]);
        c.g[S0][0] = Addr(r32(c, V0).wrapping_add(0x14)).lw(c);
        let empty = c.g[S0][0] == 0;
        c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x44)).lw(c);
        if !empty {
            c.cycles += 5;
            c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x48)).lw(c);
            c.g[V0][0] = sx(r32(c, V1) << 5);
            c.g[S2][0] = sx(r32(c, A0).wrapping_add(0x14));
            c.g[S3][0] = sx(r32(c, V0).wrapping_add(0x1c));
            c.g[V0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
            loop {
                c.cycles += 2;
                if c.g[V0][0] != 0 {
                    c.g[S0][0] = Addr(r32(c, S0).wrapping_add(4)).lw(c);
                } else {
                    c.cycles += 9;
                    c.g[S1][0] = Addr(r32(c, S0)).lw(c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x38));
                    c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3c));
                    c.g[A1][0] = Addr(r32(c, S1)).lw(c);
                    c.g[RA][0] = sx(0x0016_e0ec);
                    c.g[A0][0] = add32(c.g[V0][0], c.g[S3][0]);
                    callee::POP_TRIGGER.call(c, 0x0016_e0ec)?;
                    let popped = c.g[V0][0] == 0;
                    c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x38)).lw(c);
                    if !popped {
                        c.cycles += 5;
                        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x10)).lw(c);
                        c.g[RA][0] = sx(0x0016_e100);
                        c.g[A1][0] = c.g[FP][0];
                        callee::APPLY_ACTION.call(c, 0x0016_e100)?;
                        c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
                    } else {
                        c.cycles += 2;
                        let no_entry = c.g[V0][0] == 0;
                        c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
                        if !no_entry {
                            c.cycles += 5;
                            c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x3c)).lw(c);
                            c.g[RA][0] = sx(0x0016_e11c);
                            c.g[A0][0] = add32(c.g[V1][0], c.g[S2][0]);
                            callee::FIND_BY_ID.call(c, 0x0016_e11c)?;
                            if c.g[V0][0] == 0 {
                                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
                            } else {
                                c.cycles += 3;
                                c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
                                c.g[RA][0] = sx(0x0016_e130);
                                c.g[A1][0] = c.g[FP][0];
                                callee::APPLY_ACTION.call(c, 0x0016_e130)?;
                            }
                        }
                        c.cycles += 1;
                        c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
                    }
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0016_e140);
                    c.g[A0][0] = add32(c.g[V0][0], c.g[S2][0]);
                    callee::REMOVE.call(c, 0x0016_e140)?;
                    c.g[S0][0] = c.g[V0][0];
                }
                c.cycles += 2;
                if c.g[S0][0] != 0 {
                    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(0xc)).lw(c);
                    if event_due(c) {
                        deliver_event_here(c, 0x0016_e0c8);
                    }
                    continue;
                }
                break;
            }
        }

        // Triggers that just became active: push the stack box and apply the
        // trigger's action.
        c.cycles += 6;
        c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x48)).lw(c);
        c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
        c.g[V0][0] = add32(c.g[V1][0], c.g[A0][0]);
        c.g[S1][0] = Addr(r32(c, V0).wrapping_add(0x14)).lw(c);
        let empty = c.g[S1][0] == 0;
        c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x44)).lw(c);
        if !empty {
            c.cycles += 3;
            c.g[V0][0] = sx(r32(c, V1) << 5);
            c.g[S0][0] = sx(r32(c, V0).wrapping_add(0x1c));
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(8)).lw(c);
            loop {
                c.cycles += 2;
                let no_entry = c.g[V0][0] == 0;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x40)).lw(c);
                if !no_entry {
                    c.cycles += 8;
                    c.g[V0][0] = Addr(r32(c, S1)).lw(c);
                    c.g[A1][0] = Addr(r32(c, V0)).lw(c);
                    c.g[RA][0] = sx(0x0016_e188);
                    c.g[A0][0] = add32(c.g[V1][0], c.g[S0][0]);
                    callee::PUSH_TRIGGER.call(c, 0x0016_e188)?;
                    c.g[V0][0] = Addr(r32(c, S1)).lw(c);
                    c.g[A1][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x0016_e198);
                    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
                    callee::APPLY_ACTION.call(c, 0x0016_e198)?;
                }
                c.cycles += 3;
                c.g[S1][0] = Addr(r32(c, S1).wrapping_add(4)).lw(c);
                if c.g[S1][0] != 0 {
                    c.g[V0][0] = Addr(r32(c, S1).wrapping_add(8)).lw(c);
                    if event_due(c) {
                        deliver_event_here(c, 0x0016_e170);
                    }
                    continue;
                }
                break;
            }
        }

        c.cycles += 12;
        frame.restore(c, S0, 0xf0);
        frame.restore(c, S1, 0xe0);
        frame.restore(c, S2, 0xd0);
        frame.restore(c, S3, 0xc0);
        frame.restore(c, S4, 0xb0);
        frame.restore(c, S5, 0xa0);
        frame.restore(c, S6, 0x90);
        frame.restore(c, S7, 0x80);
        frame.restore(c, FP, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

/// `__builtin_delete(void*)`.
pub(crate) const OC429_DELETE: u32 = 0x0031_7e50;

/// `void CameraTriggerMan_UpdateTriggers(CameraTriggerMan* self, uint mask)`
/// (0x16cf48): walk the trigger list (`self->+0` array, `+4` count). A
/// trigger whose mask (`+4`) matches `mask` and that is not registered yet
/// (`+0x20 == 0`) registers itself (`+0x20 = trigger`) in the world's
/// spatial structure: the shape's bounds (virtual `+0x30`/`+0x34` of the
/// shape at `+8`) are converted (`0x328f28`) and inserted (`0x328c20`). A
/// registered trigger whose mask no longer matches is removed from it
/// (`0x3284b8`); once the removed node's entries (`+0x10` list, 8 words at
/// `+0..0x1c` then up to 3 more) are all empty the node is freed
/// (`__builtin_delete`, then `+0x10 = 0`), and the trigger is unregistered.
///
/// A dispatcher-shaped function (its generated body is a `match pc` loop):
/// the port handles the normal entry; any other `pc` (a resume after an
/// unwound callee or event) runs the generated body (at install: its
/// `__generated` alias).
pub fn camera_trigger_man_update_triggers(c: &mut Cpu) {
    if c.pc != 0x0016_cf48 {
        return camera_trigger_man_update_triggers_resume(c);
    }
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S3, 0x80);
        frame.save(c, 22, 0x50);
        c.g[S3][0] = 0;
        frame.save(c, S7, 0x40);
        c.g[S6][0] = c.g[A0][0];
        frame.save(c, S0, 0xb0);
        frame.save(c, S1, 0xa0);
        frame.save(c, S2, 0x90);
        frame.save(c, S4, 0x70);
        frame.save(c, S5, 0x60);
        frame.save_ra(c, 0x30);
        c.g[V0][0] = c.lw(oc429_at(c.g[S6][0], 0x4));
        let empty = (c.g[V0][0] as i64) <= 0;
        c.g[S7][0] = c.g[A1][0];
        if !empty {
            c.cycles += 3;
            c.g[S5][0] = u64::MAX;
            c.g[V0][0] = c.lw(c.g[S6][0] as u32);
            loop {
                // 0x16cf90: trigger i.
                c.cycles += 7;
                c.g[V1][0] = sx((c.g[S3][0] as u32) << 2);
                c.g[V1][0] = sx(oc429_at(c.g[V1][0], c.g[V0][0] as u32));
                c.g[S2][0] = c.lw(c.g[V1][0] as u32);
                c.g[V0][0] = c.lw(oc429_at(c.g[S2][0], 0x4));
                c.g[V0][0] &= c.g[S7][0];
                let no_match = c.g[V0][0] == 0;
                c.g[V0][0] = c.lw(oc429_at(c.g[S2][0], 0x20));
                // `true`: fall to 0x16d174 (`cycles += 1; v0 = count`) next;
                // `false`: the insert path already loaded the count.
                let reload_count;
                if !no_match {
                    c.cycles += 2;
                    let registered = c.g[V0][0] != 0;
                    c.g[S4][0] = sx(oc429_at(c.g[S3][0], 1));
                    if registered {
                        reload_count = true;
                    } else {
                        // Register: bounds -> box, insert into the world.
                        c.cycles += 33;
                        c.sw(oc429_at(c.g[S2][0], 0x20), c.g[S2][0]);
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A3][0] = c.lw(oc429_at(c.g[S2][0], 0x8));
                        c.g[S1][0] = sx(oc429_at(c.g[S2][0], 0x14));
                        c.g[V0][0] = c.lw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x848)));
                        c.g[V1][0] = c.lw(oc429_at(c.g[A3][0], 0x24));
                        c.g[A2][0] = c.lw(oc429_at(c.g[V0][0], 0x84));
                        c.g[A1][0] = c.lh(oc429_at(c.g[V1][0], 0x30));
                        c.g[V0][0] = c.lw(oc429_at(c.g[V1][0], 0x34));
                        c.g[S0][0] = c.lw(oc429_at(c.g[A2][0], 0x20));
                        let bounds = c.g[V0][0] as u32;
                        c.g[A1][0] = sx(oc429_at(c.g[A3][0], c.g[A1][0] as u32));
                        call_ptr(c, bounds, 0x0016_cfe4)?;
                        c.g[A0][0] = sx(oc429_at(c.g[SP][0], 0x20));
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x0032_8f28, 0x0016_cff0)?;
                        oc429_pick_node(c);
                        c.g[A3][0] = sx(oc429_at(c.g[SP][0], 0x20));
                        c.g[A1][0] = 2;
                        call_ptr(c, 0x0032_8c20, 0x0016_d030)?; // insert
                        c.g[V0][0] = c.lw(oc429_at(c.g[S6][0], 0x4));
                        reload_count = false;
                    }
                } else {
                    c.cycles += 2;
                    let unregistered = c.g[V0][0] == 0;
                    c.g[S4][0] = sx(oc429_at(c.g[S3][0], 1));
                    if unregistered {
                        reload_count = true;
                    } else {
                        // Remove from the world.
                        c.cycles += 39;
                        c.g[A3][0] = c.lw(oc429_at(c.g[S2][0], 0x8));
                        c.g[A0][0] = c.g[SP][0];
                        c.g[V1][0] = c.lw(oc429_at(c.g[GP][0], 0u32.wrapping_sub(0x848)));
                        c.g[S1][0] = sx(oc429_at(c.g[S2][0], 0x14));
                        c.g[V0][0] = c.lw(oc429_at(c.g[A3][0], 0x24));
                        c.g[A2][0] = c.lw(oc429_at(c.g[V1][0], 0x84));
                        c.g[A1][0] = c.lh(oc429_at(c.g[V0][0], 0x30));
                        c.g[V1][0] = c.lw(oc429_at(c.g[V0][0], 0x34));
                        c.g[S0][0] = c.lw(oc429_at(c.g[A2][0], 0x20));
                        let bounds = c.g[V1][0] as u32;
                        c.g[A1][0] = sx(oc429_at(c.g[A3][0], c.g[A1][0] as u32));
                        call_ptr(c, bounds, 0x0016_d06c)?;
                        c.g[V0][0] = c.lw(oc429_at(c.g[S0][0], 0xa0));
                        c.g[A0][0] = sx(oc429_at(c.g[SP][0], 0x20));
                        c.g[A1][0] = c.g[SP][0];
                        c.g[V0][0] = sx(oc429_at(c.g[V0][0], 1));
                        c.sw(oc429_at(c.g[S0][0], 0xa0), c.g[V0][0]);
                        call_ptr(c, 0x0032_8f28, 0x0016_d084)?;
                        // (The node pick keeps the node in s0 and the id in a2.)
                        c.g[V0][0] = c.lw(oc429_at(c.g[SP][0], 0x24));
                        c.g[V1][0] = sx(oc429_at(c.g[S0][0], 0x50));
                        c.g[A0][0] = c.lw(oc429_at(c.g[SP][0], 0x28));
                        c.g[A2][0] = c.g[S1][0];
                        c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                        c.g[T0][0] = c.lw(oc429_at(c.g[SP][0], 0x2c));
                        if c.g[V0][0] != 0 {
                            c.g[V1][0] = c.g[S0][0];
                        }
                        c.g[A0][0] = ((c.g[S5][0] as i64) < (c.g[A0][0] as i64)) as u64;
                        c.g[V0][0] = sx(oc429_at(c.g[V1][0], 0x28));
                        c.g[T0][0] = ((c.g[S5][0] as i64) < (c.g[T0][0] as i64)) as u64;
                        if c.g[A0][0] != 0 {
                            c.g[V0][0] = c.g[V1][0];
                        }
                        c.g[A1][0] = 2;
                        c.g[S0][0] = sx(oc429_at(c.g[V0][0], 0x14));
                        c.g[A3][0] = sx(oc429_at(c.g[SP][0], 0x20));
                        if c.g[T0][0] != 0 {
                            c.g[S0][0] = c.g[V0][0];
                        }
                        c.g[A0][0] = c.lw(oc429_at(c.g[S0][0], 0x10));
                        c.g[T0][0] = c.g[S0][0];
                        call_ptr(c, 0x0032_84b8, 0x0016_d0cc)?; // remove
                        c.g[V1][0] = c.lw(oc429_at(c.g[S0][0], 0x10));
                        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                        // Is the node's entry list empty? `found`: a non-empty
                        // word was seen (keep the node).
                        let mut found = false;
                        'probe: {
                            if c.g[V0][0] != 0 {
                                c.g[S4][0] = sx(oc429_at(c.g[S3][0], 1));
                                found = true;
                                break 'probe;
                            }
                            for off in [0x4u32, 0x8, 0xc, 0x10, 0x14, 0x18] {
                                c.cycles += 3;
                                c.g[V0][0] = c.lw(oc429_at(c.g[V1][0], off));
                                if c.g[V0][0] != 0 {
                                    c.g[S4][0] = sx(oc429_at(c.g[S3][0], 1));
                                    found = true;
                                    break 'probe;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.lw(oc429_at(c.g[V1][0], 0x1c));
                            if c.g[V0][0] != 0 {
                                c.cycles += 1;
                                c.g[S4][0] = sx(oc429_at(c.g[S3][0], 1));
                                found = true;
                                break 'probe;
                            }
                            c.g[V1][0] = sx(oc429_at(c.g[V1][0], 0x20));
                            c.cycles += 1;
                            c.g[A0][0] = 0;
                            loop {
                                c.cycles += 3;
                                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                let nonzero = c.g[V0][0] != 0;
                                c.g[A0][0] = sx(oc429_at(c.g[A0][0], 1));
                                if nonzero {
                                    if back_edge_unwinds(c, 0x0016_d134) {
                                        return Ok(());
                                    }
                                    found = true;
                                    break 'probe;
                                }
                                c.cycles += 3;
                                c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
                                let more = c.g[V0][0] != 0;
                                c.g[V1][0] = sx(oc429_at(c.g[V1][0], 4));
                                if more {
                                    if back_edge_unwinds(c, 0x0016_d140) {
                                        return Ok(());
                                    }
                                    continue;
                                }
                                c.cycles += 1;
                                c.g[V0][0] = 1;
                                break 'probe;
                            }
                        }
                        if found {
                            c.cycles += 2;
                            c.g[V0][0] = 0;
                        }
                        // 0x16d15c: free the emptied node.
                        c.cycles += 2;
                        if c.g[V0][0] != 0 {
                            c.cycles += 4;
                            c.g[A0][0] = c.lw(oc429_at(c.g[S0][0], 0x10));
                            call_ptr(c, OC429_DELETE, 0x0016_d16c)?;
                            c.sw(oc429_at(c.g[S0][0], 0x10), 0);
                        }
                        c.sw(oc429_at(c.g[S2][0], 0x20), 0);
                        reload_count = true;
                    }
                }
                if reload_count {
                    // 0x16d174
                    c.cycles += 1;
                    c.g[V0][0] = c.lw(oc429_at(c.g[S6][0], 0x4));
                }
                // 0x16d178: next trigger.
                c.cycles += 4;
                c.g[S3][0] = c.g[S4][0];
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] != 0 {
                    c.g[V0][0] = c.lw(c.g[S6][0] as u32);
                    if back_edge_unwinds(c, 0x0016_cf90) {
                        return Ok(());
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 11;
        frame.restore(c, S0, 0xb0);
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore(c, S5, 0x60);
        frame.restore(c, 22, 0x50);
        frame.restore(c, S7, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// Native resume of `camera_trigger_man_update_triggers` (converted from the `generated` body): any entry
/// other than 0x0016cf48, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn camera_trigger_man_update_triggers_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0016cf48 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S3][0] = 0u64;
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S6][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S7][0] = c.g[A1][0];
                    if t {
                        pc = 0x0016d188;
                        continue;
                    }
                    pc = 0x0016cf84;
                    continue;
                }
                0x0016cf84 => {
                    c.cycles += 3;
                    c.g[S5][0] = 0xffffffffffffffff;
                    c.g[V0][0] = c.lw(c.g[S6][0] as u32);
                    pc = 0x0016cf90;
                    continue;
                }
                0x0016cf90 => {
                    c.cycles += 7;
                    c.g[V1][0] = sx((c.g[S3][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S2][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[S7][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0016d038;
                        continue;
                    }
                    pc = 0x0016cfac;
                    continue;
                }
                0x0016cfac => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0016d174;
                        continue;
                    }
                    pc = 0x0016cfb4;
                    continue;
                }
                0x0016cfb4 => {
                    c.cycles += 33;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x20), c.g[S2][0]);
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x24));
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                    c.g[S0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x20));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0016cfe4);
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    call_ptr(c, t, 0x0016cfe4)?;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0016cff0);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x00328f28, 0x0016cff0)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A1][0] = ((c.g[S5][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S5][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A1][0] != 0 {
                        c.g[A0][0] = c.g[V1][0];
                    }
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14));
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x0016d030);
                    if c.g[T0][0] == 0 {
                        c.g[A0][0] = c.g[V0][0];
                    }
                    call_ptr(c, 0x00328c20, 0x0016d030)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0016d178;
                        continue;
                    }
                    pc = 0x0016d038;
                    continue;
                }
                0x0016d038 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0016d174;
                        continue;
                    }
                    pc = 0x0016d040;
                    continue;
                }
                0x0016d040 => {
                    c.cycles += 39;
                    c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x24));
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[S0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0016d06c);
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    call_ptr(c, t, 0x0016d06c)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x0016d084);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x0016d084)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S5][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S5][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0016d0cc);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0016d0cc)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d0dc;
                    continue;
                }
                0x0016d0dc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d0e8;
                    continue;
                }
                0x0016d0e8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d0f4;
                    continue;
                }
                0x0016d0f4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d100;
                    continue;
                }
                0x0016d100 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d10c;
                    continue;
                }
                0x0016d10c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d118;
                    continue;
                }
                0x0016d118 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d124;
                    continue;
                }
                0x0016d124 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        pc = 0x0016d13c;
                        continue;
                    }
                    pc = 0x0016d130;
                    continue;
                }
                0x0016d130 => {
                    c.cycles += 1;
                    c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x0016d134;
                    continue;
                }
                0x0016d134 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0016d15c;
                        continue;
                    }
                    pc = 0x0016d13c;
                    continue;
                }
                0x0016d13c => {
                    c.cycles += 1;
                    c.g[A0][0] = 0u64;
                    pc = 0x0016d140;
                    continue;
                }
                0x0016d140 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0016d134) {
                            return Ok(());
                        }
                        pc = 0x0016d134;
                        continue;
                    }
                    pc = 0x0016d14c;
                    continue;
                }
                0x0016d14c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0016d140) {
                            return Ok(());
                        }
                        pc = 0x0016d140;
                        continue;
                    }
                    pc = 0x0016d158;
                    continue;
                }
                0x0016d158 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0016d15c;
                    continue;
                }
                0x0016d15c => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.sw((c.g[S2][0] as u32).wrapping_add(0x20), 0u64);
                        pc = 0x0016d174;
                        continue;
                    }
                    pc = 0x0016d164;
                    continue;
                }
                0x0016d164 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0016d16c);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0016d16c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x20), 0u64);
                    pc = 0x0016d174;
                    continue;
                }
                0x0016d174 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x4));
                    pc = 0x0016d178;
                    continue;
                }
                0x0016d178 => {
                    c.cycles += 4;
                    c.g[S3][0] = c.g[S4][0];
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw(c.g[S6][0] as u32);
                        if back_edge_unwinds(c, 0x0016cf90) {
                            return Ok(());
                        }
                        pc = 0x0016cf90;
                        continue;
                    }
                    pc = 0x0016d188;
                    continue;
                }
                0x0016d188 => {
                    c.cycles += 11;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0016cf48, 0x0016d1b4);
                    return Ok(());
                }
            }
        }
    });
}

/// The register shuffle both paths of `CameraTriggerMan_UpdateTriggers` do
/// after the box conversion (`0x328f28`) of the "register" path: the box
/// extents in `sp + 0x24..0x2c` select the nodes `s0 + 0x50`, `s0` or
/// `+ 0x28`; the chosen node + 0x14 (or the node itself) ends in `a0`, the
/// trigger's `+0x14` in `a2` (conditional moves, as compiled).
pub(crate) fn oc429_pick_node(c: &mut Cpu) {
    c.g[V0][0] = c.lw(oc429_at(c.g[SP][0], 0x24));
    c.g[V1][0] = sx(oc429_at(c.g[S0][0], 0x50));
    c.g[A1][0] = c.lw(oc429_at(c.g[SP][0], 0x28));
    c.g[A2][0] = c.g[S1][0];
    c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
    c.g[T0][0] = c.lw(oc429_at(c.g[SP][0], 0x2c));
    if c.g[V0][0] != 0 {
        c.g[V1][0] = c.g[S0][0];
    }
    c.g[A1][0] = ((c.g[S5][0] as i64) < (c.g[A1][0] as i64)) as u64;
    c.g[A0][0] = sx(oc429_at(c.g[V1][0], 0x28));
    c.g[T0][0] = ((c.g[S5][0] as i64) < (c.g[T0][0] as i64)) as u64;
    if c.g[A1][0] != 0 {
        c.g[A0][0] = c.g[V1][0];
    }
    c.g[A3][0] = sx(oc429_at(c.g[SP][0], 0x20));
    c.g[V0][0] = sx(oc429_at(c.g[A0][0], 0x14));
    if c.g[T0][0] == 0 {
        c.g[A0][0] = c.g[V0][0];
    }
}

/// `void CameraTriggerMan_RemoveAllTriggers(CameraTriggerMan* self)` (0x0016cbe0): removes every registered trigger from the spatial hash (bounds through the shape vtable, `SpatialKey_FromAABB`, `SpatialHash_Remove`; frees the cell when all its 11 words are empty), then resets the two trigger stacks, the trigger manager, both active lists and the chase controller switches. Dispatcher-shaped like the original (resumable at its block heads after an event unwind).
pub fn camera_trigger_man_remove_all_triggers(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0016cbe0 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S2][0] = 0u64;
                    if t {
                        pc = 0x0016cd74;
                        continue;
                    }
                    pc = 0x0016cc10;
                    continue;
                }
                0x0016cc10 => {
                    c.cycles += 2;
                    c.g[S5][0] = 0xffffffffffffffff;
                    c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                    pc = 0x0016cc18;
                    continue;
                }
                0x0016cc18 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S1][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0016cd60;
                        continue;
                    }
                    pc = 0x0016cc30;
                    continue;
                }
                0x0016cc30 => {
                    c.cycles += 39;
                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x24));
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[S0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] as u32;
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    call_ptr(c, t, 0x0016cc5c)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x0016cc74)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S5][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S5][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0016ccbc)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016cccc;
                    continue;
                }
                0x0016cccc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016ccd8;
                    continue;
                }
                0x0016ccd8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016cce4;
                    continue;
                }
                0x0016cce4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016ccf0;
                    continue;
                }
                0x0016ccf0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016ccfc;
                    continue;
                }
                0x0016ccfc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016cd08;
                    continue;
                }
                0x0016cd08 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));

                    if c.g[V0][0] != 0u64 {
                        c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016cd14;
                    continue;
                }
                0x0016cd14 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        pc = 0x0016cd2c;
                        continue;
                    }
                    pc = 0x0016cd20;
                    continue;
                }
                0x0016cd20 => {
                    c.cycles += 1;
                    c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    pc = 0x0016cd24;
                    continue;
                }
                0x0016cd24 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0016cd4c;
                        continue;
                    }
                    pc = 0x0016cd2c;
                    continue;
                }
                0x0016cd2c => {
                    c.cycles += 1;
                    c.g[A0][0] = 0u64;
                    pc = 0x0016cd30;
                    continue;
                }
                0x0016cd30 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0016cd24) {
                            return Ok(());
                        }
                        pc = 0x0016cd24;
                        continue;
                    }
                    pc = 0x0016cd3c;
                    continue;
                }
                0x0016cd3c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0016cd30) {
                            return Ok(());
                        }
                        pc = 0x0016cd30;
                        continue;
                    }
                    pc = 0x0016cd48;
                    continue;
                }
                0x0016cd48 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0016cd4c;
                    continue;
                }
                0x0016cd4c => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                        pc = 0x0016cd64;
                        continue;
                    }
                    pc = 0x0016cd54;
                    continue;
                }
                0x0016cd54 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0016cd5c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    pc = 0x0016cd60;
                    continue;
                }
                0x0016cd60 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    pc = 0x0016cd64;
                    continue;
                }
                0x0016cd64 => {
                    c.cycles += 4;
                    c.g[S2][0] = c.g[S4][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                        if back_edge_unwinds(c, 0x0016cc18) {
                            return Ok(());
                        }
                        pc = 0x0016cc18;
                        continue;
                    }
                    pc = 0x0016cd74;
                    continue;
                }
                0x0016cd74 => {
                    c.cycles += 21;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1c));
                    Callee {
                        addr: 0x0016d200,
                        f: ee::s02::CameraTriggerStack_Clear,
                    }
                    .call(c, 0x0016cd7c)?;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x3c));
                    Callee {
                        addr: 0x0016d200,
                        f: ee::s02::CameraTriggerStack_Clear,
                    }
                    .call(c, 0x0016cd84)?;
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0016c098,
                        f: ee::s02::CameraTriggerMan_Destroy,
                    }
                    .call(c, 0x0016cd8c)?;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x14));
                    Callee {
                        addr: 0x0016c628,
                        f: ee::s02::ActiveCameraTriggerList_Clear,
                    }
                    .call(c, 0x0016cd94)?;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x18));
                    Callee {
                        addr: 0x0016c628,
                        f: ee::s02::ActiveCameraTriggerList_Clear,
                    }
                    .call(c, 0x0016cd9c)?;
                    call_ptr(c, 0x0015dc18, 0x0016cda4)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0016cbe0, 0x0016cdc8);
                    return Ok(());
                }
            }
        }
    })
}

/// `CameraTriggerMan.triggers` (array of trigger pointers at +0) and
/// `.count` (+4); a trigger's mask at +0x20.
pub(crate) const OC436_CTM_TRIGGERS: u32 = 0x0;

pub(crate) const OC436_CTM_COUNT: u32 = 0x4;

pub(crate) const OC436_TRIGGER_MASK: u32 = 0x20;

/// `void CameraTriggerMan_Reload(CameraTriggerMan* self, data)` (0x16ce30):
/// `Unload(self, data)`, `Parse(self, data)`, clear the mask (+0x20) of every
/// trigger in the new array, then `UpdateTriggersMask2(self)`.
pub fn oc436_camera_trigger_man_reload(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S1, 0x10);
        frame.save(c, S0, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A1][0];
        call_ptr(c, 0x0016_c9b0, 0x0016_ce4c)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0016_c228, 0x0016_ce58)?;
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(OC436_CTM_COUNT));
        let none = (c.g[V1][0] as i64) <= 0;
        c.g[A1][0] = 0;
        if !none {
            c.cycles += 1;
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(OC436_CTM_TRIGGERS));
            loop {
                c.cycles += 9;
                c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(1));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                c.sw((c.g[V1][0] as u32).wrapping_add(OC436_TRIGGER_MASK), 0);
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(OC436_CTM_COUNT));
                c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] != 0 {
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(OC436_CTM_TRIGGERS));
                    if event_due(c) {
                        deliver_event_here(c, 0x0016_ce68);
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 7;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0016_d1b8, 0x0016_ce94)?;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void CameraTriggerStack_Clear(stack)` (0x16d200): zero +0 and +4.
pub fn oc436_camera_trigger_stack_clear(c: &mut Cpu) {
    c.cycles += 3;
    c.sw((c.g[A0][0] as u32).wrapping_add(4), 0);
    let t = c.g[RA][0] as u32;
    c.sw(c.g[A0][0] as u32, 0);
    c.pc = t;
}

/// `void CameraTriggerMan_ReloadIf_Global(void* file, int flag)` (0x16cec8):
/// `CameraTriggerMan_ReloadIf(&gCameraTriggerMan (0x4c5830), file, flag)`.
pub fn camera_trigger_man_reload_if_global(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        c.g[A2][0] = c.g[A1][0];
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x4c_0000;
        c.g[A1][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5830));
        RELOAD_IF.call(c, 0x0016_cee4)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `CameraTriggerMan_ReloadIf` (0x16cef0).
pub(crate) const RELOAD_IF: Callee = Callee {
    addr: 0x0016_cef0,
    f: ee::s02::CameraTriggerMan_ReloadIf,
};

/// `void CameraTriggerMan_ReloadIf(CameraTriggerMan* man, void* file, int flag)`
/// (0x16cef0): `CameraTriggerMan_Reload(man, flag)` when `flag != 0`.
pub fn camera_trigger_man_reload_if(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 4;
        let frame = Frame::open(c, 0x10);
        c.g[A1][0] = c.g[A2][0];
        let skip = c.g[A1][0] == 0;
        frame.save_ra(c, 0);
        if !skip {
            c.cycles += 2;
            Callee {
                addr: 0x0016_ce30,
                f: ee::s02::CameraTriggerMan_Reload,
            }
            .call(c, 0x0016_cf08)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void CameraTriggerMan_UpdateTriggersMask2(CameraTriggerMan* man)`
/// (0x16d1b8): `CameraTriggerMan_UpdateTriggers(man, 2)`.
pub fn camera_trigger_man_update_triggers_mask2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[A1][0] = 0x2;
        Callee {
            addr: 0x0016_cf48,
            f: ee::s02::CameraTriggerMan_UpdateTriggers,
        }
        .call(c, 0x0016_d1c8)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void CameraTriggerMan_EmptyHook()` (0x16ca10): does nothing.
pub fn camera_trigger_man_empty_hook(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `CameraTriggerMan_LoadFile`.
pub(crate) const CAMERA_TRIGGER_MAN_LOAD_FILE: u32 = 0x0016_c170;

/// `CameraTriggerMan::Load(this)` (0x16cdc8): loads the trigger file; when
/// that returns 0, clears the `+0x20` word of each trigger region in the
/// list at `this + 0` (`count` at `this + 4`), and returns 0.
pub fn camera_trigger_man_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        Callee {
            addr: CAMERA_TRIGGER_MAN_LOAD_FILE,
            f: ee::s02::f_0016c170,
        }
        .call(c, 0x0016_cddc)?;
        if c.g[V0][0] != 0 {
            frame.restore(c, S0, 0x10);
        } else {
            c.cycles += 3;
            c.g[V0][0] = Addr(r32(c, S0).wrapping_add(0x4)).lw(c);
            let empty = (c.g[V0][0] as i64) <= 0;
            c.g[A1][0] = 0;
            if !empty {
                c.cycles += 2;
                c.g[A0][0] = Addr(r32(c, S0)).lw(c);
                loop {
                    c.cycles += 9;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = Addr(r32(c, V0)).lw(c);
                    Addr(r32(c, V1).wrapping_add(0x20)).sw(c, 0);
                    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(0x4)).lw(c);
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    if c.g[V0][0] == 0 {
                        break;
                    }
                    c.g[A0][0] = Addr(r32(c, S0)).lw(c);
                    if event_due(c) {
                        deliver_event_here(c, 0x0016_cdf8);
                    }
                }
            }
            c.cycles += 2;
            c.g[V0][0] = 0;
            frame.restore(c, S0, 0x10);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void CameraTriggerMan_RemoveTriggerRegions_Wrapper(CameraTriggerMan* man)`
/// (0x16cea8): calls `CameraTriggerMan_RemoveTriggerRegions(man)` (0x16ca18)
/// and returns to its own caller.
pub fn camera_trigger_man_remove_trigger_regions_wrapper(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        Callee {
            addr: 0x0016_ca18,
            f: ee::s02::f_0016ca18,
        }
        .call(c, 0x0016_ceb8)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void CameraTriggerMan_EmptyStub()` (0x16cf40): does nothing.
pub fn camera_trigger_man_empty_stub(c: &mut Cpu) {
    c.cycles += 2;
    ret(c);
}

/// `void CameraTriggerMan_UpdateTriggersMask1(CameraTriggerMan* man)`
/// (0x16d1d8): `CameraTriggerMan_UpdateTriggers(man, 1)`.
pub fn camera_trigger_man_update_triggers_mask1(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[A1][0] = 0x1;
        Callee {
            addr: 0x0016_cf48,
            f: ee::s02::CameraTriggerMan_UpdateTriggers,
        }
        .call(c, 0x0016_d1e8)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `CameraTriggerMan_RemoveTriggerRegions` (0x0016ca18): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn camera_trigger_man_remove_trigger_regions(c: &mut Cpu) {
    if c.pc != 0x0016ca18 {
        return camera_trigger_man_remove_trigger_regions_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x0016ca18;
        loop {
            match pc {
                0x0016ca18 => {
                    c.cycles += 11;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S2][0] = 0u64;
                    if t {
                        pc = 0x0016cb9c;
                        continue;
                    }
                    pc = 0x0016ca44;
                    continue;
                }
                0x0016ca44 => {
                    c.cycles += 3;
                    c.g[S4][0] = 0xffffffffffffffff;
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    pc = 0x0016ca50;
                    continue;
                }
                0x0016ca50 => {
                    c.cycles += 42;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x84));
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x24));
                    c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0016ca88);
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    call_ptr(c, t, 0x0016ca88)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x0016caa0);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x0016caa0)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0016cae8);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0016cae8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016caf8;
                    continue;
                }
                0x0016caf8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb04;
                    continue;
                }
                0x0016cb04 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb10;
                    continue;
                }
                0x0016cb10 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb1c;
                    continue;
                }
                0x0016cb1c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb28;
                    continue;
                }
                0x0016cb28 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;

                    if t {
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb34;
                    continue;
                }
                0x0016cb34 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0016cb74;
                        continue;
                    }
                    pc = 0x0016cb40;
                    continue;
                }
                0x0016cb40 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        pc = 0x0016cb54;
                        continue;
                    }
                    pc = 0x0016cb4c;
                    continue;
                }
                0x0016cb4c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0016cb74;
                        continue;
                    }
                    pc = 0x0016cb54;
                    continue;
                }
                0x0016cb54 => {
                    c.cycles += 1;
                    c.g[A0][0] = 0u64;
                    pc = 0x0016cb58;
                    continue;
                }
                0x0016cb58 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0016cb4c) {
                            return Ok(());
                        }
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb64;
                    continue;
                }
                0x0016cb64 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0016cb58) {
                            return Ok(());
                        }
                        pc = 0x0016cb58;
                        continue;
                    }
                    pc = 0x0016cb70;
                    continue;
                }
                0x0016cb70 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0016cb74;
                    continue;
                }
                0x0016cb74 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                        pc = 0x0016cb8c;
                        continue;
                    }
                    pc = 0x0016cb7c;
                    continue;
                }
                0x0016cb7c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0016cb84);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0016cb84)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    pc = 0x0016cb8c;
                    continue;
                }
                0x0016cb8c => {
                    c.cycles += 4;
                    c.g[S2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                        if back_edge_unwinds(c, 0x0016ca50) {
                            return Ok(());
                        }
                        pc = 0x0016ca50;
                        continue;
                    }
                    pc = 0x0016cb9c;
                    continue;
                }
                0x0016cb9c => {
                    c.cycles += 16;
                    c.g[RA][0] = sx(0x0016cba4);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1c));
                    Callee {
                        addr: 0x0016d200,
                        f: ee::s02::CameraTriggerStack_Clear,
                    }
                    .call(c, 0x0016cba4)?;
                    c.g[RA][0] = sx(0x0016cbac);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x3c));
                    Callee {
                        addr: 0x0016d200,
                        f: ee::s02::CameraTriggerStack_Clear,
                    }
                    .call(c, 0x0016cbac)?;
                    c.g[RA][0] = sx(0x0016cbb4);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0016bf40,
                        f: ee::s02::CameraTriggerMan_FreeTriggers,
                    }
                    .call(c, 0x0016cbb4)?;
                    c.g[RA][0] = sx(0x0016cbbc);
                    call_ptr(c, 0x0015dc18, 0x0016cbbc)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0016ca18, 0x0016cbdc);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `camera_trigger_man_remove_trigger_regions` (converted from the `generated` body): any entry
/// other than 0x0016ca18, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn camera_trigger_man_remove_trigger_regions_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0016ca18 => {
                    c.cycles += 11;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S2][0] = 0u64;
                    if t {
                        pc = 0x0016cb9c;
                        continue;
                    }
                    pc = 0x0016ca44;
                    continue;
                }
                0x0016ca44 => {
                    c.cycles += 3;
                    c.g[S4][0] = 0xffffffffffffffff;
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    pc = 0x0016ca50;
                    continue;
                }
                0x0016ca50 => {
                    c.cycles += 42;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[S1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x84));
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x24));
                    c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0016ca88);
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    call_ptr(c, t, 0x0016ca88)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x0016caa0);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x0016caa0)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x24));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[S4][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[T0][0] = ((c.g[S4][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    if c.g[T0][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0016cae8);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x0016cae8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016caf8;
                    continue;
                }
                0x0016caf8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb04;
                    continue;
                }
                0x0016cb04 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb10;
                    continue;
                }
                0x0016cb10 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb1c;
                    continue;
                }
                0x0016cb1c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb28;
                    continue;
                }
                0x0016cb28 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;

                    if t {
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb34;
                    continue;
                }
                0x0016cb34 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0016cb74;
                        continue;
                    }
                    pc = 0x0016cb40;
                    continue;
                }
                0x0016cb40 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        pc = 0x0016cb54;
                        continue;
                    }
                    pc = 0x0016cb4c;
                    continue;
                }
                0x0016cb4c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0016cb74;
                        continue;
                    }
                    pc = 0x0016cb54;
                    continue;
                }
                0x0016cb54 => {
                    c.cycles += 1;
                    c.g[A0][0] = 0u64;
                    pc = 0x0016cb58;
                    continue;
                }
                0x0016cb58 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x0016cb4c) {
                            return Ok(());
                        }
                        pc = 0x0016cb4c;
                        continue;
                    }
                    pc = 0x0016cb64;
                    continue;
                }
                0x0016cb64 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0016cb58) {
                            return Ok(());
                        }
                        pc = 0x0016cb58;
                        continue;
                    }
                    pc = 0x0016cb70;
                    continue;
                }
                0x0016cb70 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x0016cb74;
                    continue;
                }
                0x0016cb74 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                        pc = 0x0016cb8c;
                        continue;
                    }
                    pc = 0x0016cb7c;
                    continue;
                }
                0x0016cb7c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0016cb84);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x0016cb84)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    pc = 0x0016cb8c;
                    continue;
                }
                0x0016cb8c => {
                    c.cycles += 4;
                    c.g[S2][0] = c.g[S1][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                        if back_edge_unwinds(c, 0x0016ca50) {
                            return Ok(());
                        }
                        pc = 0x0016ca50;
                        continue;
                    }
                    pc = 0x0016cb9c;
                    continue;
                }
                0x0016cb9c => {
                    c.cycles += 16;
                    c.g[RA][0] = sx(0x0016cba4);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1c));
                    Callee {
                        addr: 0x0016d200,
                        f: ee::s02::CameraTriggerStack_Clear,
                    }
                    .call(c, 0x0016cba4)?;
                    c.g[RA][0] = sx(0x0016cbac);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x3c));
                    Callee {
                        addr: 0x0016d200,
                        f: ee::s02::CameraTriggerStack_Clear,
                    }
                    .call(c, 0x0016cbac)?;
                    c.g[RA][0] = sx(0x0016cbb4);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0016bf40,
                        f: ee::s02::CameraTriggerMan_FreeTriggers,
                    }
                    .call(c, 0x0016cbb4)?;
                    c.g[RA][0] = sx(0x0016cbbc);
                    call_ptr(c, 0x0015dc18, 0x0016cbbc)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0016ca18, 0x0016cbdc);
                    return Ok(());
                }
            }
        }
    });
}

/// `CameraTrigger_ApplyAction` (0x0016e1d8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn camera_trigger_apply_action(c: &mut Cpu) {
    if c.pc != 0x0016e1d8 {
        return camera_trigger_apply_action_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x0016e1d8;
        loop {
            match pc {
                0x0016e1d8 => {
                    c.cycles += 14;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[A2][0] = c.g[A0][0];
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x870));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[A3][0] = c.lw(c.g[A2][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = c.g[A3][0] == c.g[A1][0];
                    c.g[T0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa8));
                    if t {
                        pc = 0x0016e27c;
                        continue;
                    }
                    pc = 0x0016e210;
                    continue;
                }
                0x0016e210 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A3][0] as i64) < 2i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = 0x2;
                        pc = 0x0016e22c;
                        continue;
                    }
                    pc = 0x0016e21c;
                    continue;
                }
                0x0016e21c => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e2c4;
                        continue;
                    }
                    pc = 0x0016e224;
                    continue;
                }
                0x0016e224 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e22c;
                    continue;
                }
                0x0016e22c => {
                    c.cycles += 2;
                    let t = c.g[A3][0] != c.g[V0][0];
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e234;
                    continue;
                }
                0x0016e234 => {
                    c.cycles += 5;
                    c.lwc1(2, (c.g[A2][0] as u32).wrapping_add(0xc));
                    c.mtc1(0, 0);
                    c.c_eq_s(2, 0);
                    let t = c.fcc();

                    if t {
                        pc = 0x0016e260;
                        continue;
                    }
                    pc = 0x0016e248;
                    continue;
                }
                0x0016e248 => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x6448));
                    c.div_s(0, 0, 2);
                    let t = true;
                    c.mul_s(12, 0, 1);
                    if t {
                        pc = 0x0016e268;
                        continue;
                    }
                    pc = 0x0016e260;
                    continue;
                }
                0x0016e260 => {
                    c.cycles += 2;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    pc = 0x0016e268;
                    continue;
                }
                0x0016e268 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[T0][0];
                    c.g[RA][0] = sx(0x0016e274);
                    c.g[A1][0] = 0x5c;
                    call_ptr(c, 0x00162060, 0x0016e274)?;
                    let t = true;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e27c;
                    continue;
                }
                0x0016e27c => {
                    c.cycles += 5;
                    c.lwc1(2, (c.g[A2][0] as u32).wrapping_add(0xc));
                    c.mtc1(0, 0);
                    c.c_eq_s(2, 0);
                    let t = c.fcc();

                    if t {
                        pc = 0x0016e2a8;
                        continue;
                    }
                    pc = 0x0016e290;
                    continue;
                }
                0x0016e290 => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x6444));
                    c.div_s(0, 0, 2);
                    let t = true;
                    c.mul_s(12, 0, 1);
                    if t {
                        pc = 0x0016e2b0;
                        continue;
                    }
                    pc = 0x0016e2a8;
                    continue;
                }
                0x0016e2a8 => {
                    c.cycles += 2;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    pc = 0x0016e2b0;
                    continue;
                }
                0x0016e2b0 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[T0][0];
                    c.g[RA][0] = sx(0x0016e2bc);
                    c.g[A1][0] = 0x5b;
                    call_ptr(c, 0x00162060, 0x0016e2bc)?;
                    let t = true;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e2c4;
                    continue;
                }
                0x0016e2c4 => {
                    c.cycles += 6;
                    c.mtc1(0, 12);
                    c.lwc1(2, (c.g[A2][0] as u32).wrapping_add(0xc));
                    c.c_eq_s(2, 12);
                    let t = !c.fcc();
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0016e2ec;
                        continue;
                    }
                    pc = 0x0016e2dc;
                    continue;
                }
                0x0016e2dc => {
                    c.cycles += 4;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    let t = true;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        pc = 0x0016e304;
                        continue;
                    }
                    pc = 0x0016e2ec;
                    continue;
                }
                0x0016e2ec => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x6440));
                    c.div_s(0, 0, 2);
                    c.mul_s(12, 0, 1);
                    c.g[A1][0] = c.g[V0][0];
                    pc = 0x0016e304;
                    continue;
                }
                0x0016e304 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V0][0] < 0x4cu64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x0016e540;
                        continue;
                    }
                    pc = 0x0016e310;
                    continue;
                }
                0x0016e310 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4080));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0016e328 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x4;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e330;
                    continue;
                }
                0x0016e330 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e338;
                    continue;
                }
                0x0016e338 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e340;
                    continue;
                }
                0x0016e340 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e348;
                    continue;
                }
                0x0016e348 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x7;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e350;
                    continue;
                }
                0x0016e350 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x5;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e358;
                    continue;
                }
                0x0016e358 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x6;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e360;
                    continue;
                }
                0x0016e360 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x8;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e368;
                    continue;
                }
                0x0016e368 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x9;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e370;
                    continue;
                }
                0x0016e370 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xa;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e378;
                    continue;
                }
                0x0016e378 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xb;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e380;
                    continue;
                }
                0x0016e380 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xc;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e388;
                    continue;
                }
                0x0016e388 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xd;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e390;
                    continue;
                }
                0x0016e390 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xe;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e398;
                    continue;
                }
                0x0016e398 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xf;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3a0;
                    continue;
                }
                0x0016e3a0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x10;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3a8;
                    continue;
                }
                0x0016e3a8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x11;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3b0;
                    continue;
                }
                0x0016e3b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x12;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3b8;
                    continue;
                }
                0x0016e3b8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x13;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3c0;
                    continue;
                }
                0x0016e3c0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x14;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3c8;
                    continue;
                }
                0x0016e3c8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x15;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3d0;
                    continue;
                }
                0x0016e3d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x16;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3d8;
                    continue;
                }
                0x0016e3d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x17;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3e0;
                    continue;
                }
                0x0016e3e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x18;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3e8;
                    continue;
                }
                0x0016e3e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x19;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3f0;
                    continue;
                }
                0x0016e3f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1a;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3f8;
                    continue;
                }
                0x0016e3f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1b;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e400;
                    continue;
                }
                0x0016e400 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e408;
                    continue;
                }
                0x0016e408 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1d;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e410;
                    continue;
                }
                0x0016e410 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1e;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e418;
                    continue;
                }
                0x0016e418 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1f;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e420;
                    continue;
                }
                0x0016e420 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x20;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e428;
                    continue;
                }
                0x0016e428 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x29;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e430;
                    continue;
                }
                0x0016e430 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e438;
                    continue;
                }
                0x0016e438 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2a;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e440;
                    continue;
                }
                0x0016e440 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2b;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e448;
                    continue;
                }
                0x0016e448 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e450;
                    continue;
                }
                0x0016e450 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2d;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e458;
                    continue;
                }
                0x0016e458 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2e;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e460;
                    continue;
                }
                0x0016e460 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2f;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e468;
                    continue;
                }
                0x0016e468 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x30;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e470;
                    continue;
                }
                0x0016e470 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x31;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e478;
                    continue;
                }
                0x0016e478 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x32;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e480;
                    continue;
                }
                0x0016e480 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x33;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e488;
                    continue;
                }
                0x0016e488 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x34;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e490;
                    continue;
                }
                0x0016e490 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x35;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e498;
                    continue;
                }
                0x0016e498 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x36;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4a0;
                    continue;
                }
                0x0016e4a0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x37;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4a8;
                    continue;
                }
                0x0016e4a8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x38;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4b0;
                    continue;
                }
                0x0016e4b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x39;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4b8;
                    continue;
                }
                0x0016e4b8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3a;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4c0;
                    continue;
                }
                0x0016e4c0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3b;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4c8;
                    continue;
                }
                0x0016e4c8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4d0;
                    continue;
                }
                0x0016e4d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3d;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4d8;
                    continue;
                }
                0x0016e4d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3e;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4e0;
                    continue;
                }
                0x0016e4e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3f;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4e8;
                    continue;
                }
                0x0016e4e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x40;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4f0;
                    continue;
                }
                0x0016e4f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x41;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4f8;
                    continue;
                }
                0x0016e4f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x42;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e500;
                    continue;
                }
                0x0016e500 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x43;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e508;
                    continue;
                }
                0x0016e508 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x44;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e510;
                    continue;
                }
                0x0016e510 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x45;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e518;
                    continue;
                }
                0x0016e518 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x46;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e520;
                    continue;
                }
                0x0016e520 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x47;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e528;
                    continue;
                }
                0x0016e528 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x48;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e530;
                    continue;
                }
                0x0016e530 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x49;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e538;
                    continue;
                }
                0x0016e538 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x4c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e540;
                    continue;
                }
                0x0016e540 => {
                    c.cycles += 1;
                    c.g[A1][0] = 0u64;
                    pc = 0x0016e544;
                    continue;
                }
                0x0016e544 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[T0][0];
                    c.g[RA][0] = sx(0x0016e550);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x00162060, 0x0016e550)?;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    pc = 0x0016e554;
                    continue;
                }
                0x0016e554 => {
                    c.cycles += 2;
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0016e1d8, 0x0016e55c);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `camera_trigger_apply_action` (converted from the `generated` body): any entry
/// other than 0x0016e1d8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn camera_trigger_apply_action_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0016e1d8 => {
                    c.cycles += 14;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[A2][0] = c.g[A0][0];
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x870));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[A3][0] = c.lw(c.g[A2][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = c.g[A3][0] == c.g[A1][0];
                    c.g[T0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa8));
                    if t {
                        pc = 0x0016e27c;
                        continue;
                    }
                    pc = 0x0016e210;
                    continue;
                }
                0x0016e210 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A3][0] as i64) < 2i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = 0x2;
                        pc = 0x0016e22c;
                        continue;
                    }
                    pc = 0x0016e21c;
                    continue;
                }
                0x0016e21c => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e2c4;
                        continue;
                    }
                    pc = 0x0016e224;
                    continue;
                }
                0x0016e224 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e22c;
                    continue;
                }
                0x0016e22c => {
                    c.cycles += 2;
                    let t = c.g[A3][0] != c.g[V0][0];
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e234;
                    continue;
                }
                0x0016e234 => {
                    c.cycles += 5;
                    c.lwc1(2, (c.g[A2][0] as u32).wrapping_add(0xc));
                    c.mtc1(0, 0);
                    c.c_eq_s(2, 0);
                    let t = c.fcc();

                    if t {
                        pc = 0x0016e260;
                        continue;
                    }
                    pc = 0x0016e248;
                    continue;
                }
                0x0016e248 => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x6448));
                    c.div_s(0, 0, 2);
                    let t = true;
                    c.mul_s(12, 0, 1);
                    if t {
                        pc = 0x0016e268;
                        continue;
                    }
                    pc = 0x0016e260;
                    continue;
                }
                0x0016e260 => {
                    c.cycles += 2;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    pc = 0x0016e268;
                    continue;
                }
                0x0016e268 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[T0][0];
                    c.g[RA][0] = sx(0x0016e274);
                    c.g[A1][0] = 0x5c;
                    call_ptr(c, 0x00162060, 0x0016e274)?;
                    let t = true;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e27c;
                    continue;
                }
                0x0016e27c => {
                    c.cycles += 5;
                    c.lwc1(2, (c.g[A2][0] as u32).wrapping_add(0xc));
                    c.mtc1(0, 0);
                    c.c_eq_s(2, 0);
                    let t = c.fcc();

                    if t {
                        pc = 0x0016e2a8;
                        continue;
                    }
                    pc = 0x0016e290;
                    continue;
                }
                0x0016e290 => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x6444));
                    c.div_s(0, 0, 2);
                    let t = true;
                    c.mul_s(12, 0, 1);
                    if t {
                        pc = 0x0016e2b0;
                        continue;
                    }
                    pc = 0x0016e2a8;
                    continue;
                }
                0x0016e2a8 => {
                    c.cycles += 2;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    pc = 0x0016e2b0;
                    continue;
                }
                0x0016e2b0 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[T0][0];
                    c.g[RA][0] = sx(0x0016e2bc);
                    c.g[A1][0] = 0x5b;
                    call_ptr(c, 0x00162060, 0x0016e2bc)?;
                    let t = true;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0016e554;
                        continue;
                    }
                    pc = 0x0016e2c4;
                    continue;
                }
                0x0016e2c4 => {
                    c.cycles += 6;
                    c.mtc1(0, 12);
                    c.lwc1(2, (c.g[A2][0] as u32).wrapping_add(0xc));
                    c.c_eq_s(2, 12);
                    let t = !c.fcc();
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0016e2ec;
                        continue;
                    }
                    pc = 0x0016e2dc;
                    continue;
                }
                0x0016e2dc => {
                    c.cycles += 4;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    let t = true;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        pc = 0x0016e304;
                        continue;
                    }
                    pc = 0x0016e2ec;
                    continue;
                }
                0x0016e2ec => {
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x6440));
                    c.div_s(0, 0, 2);
                    c.mul_s(12, 0, 1);
                    c.g[A1][0] = c.g[V0][0];
                    pc = 0x0016e304;
                    continue;
                }
                0x0016e304 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V0][0] < 0x4cu64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x0016e540;
                        continue;
                    }
                    pc = 0x0016e310;
                    continue;
                }
                0x0016e310 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4080));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0016e328 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x4;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e330;
                    continue;
                }
                0x0016e330 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e338;
                    continue;
                }
                0x0016e338 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e340;
                    continue;
                }
                0x0016e340 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e348;
                    continue;
                }
                0x0016e348 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x7;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e350;
                    continue;
                }
                0x0016e350 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x5;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e358;
                    continue;
                }
                0x0016e358 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x6;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e360;
                    continue;
                }
                0x0016e360 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x8;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e368;
                    continue;
                }
                0x0016e368 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x9;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e370;
                    continue;
                }
                0x0016e370 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xa;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e378;
                    continue;
                }
                0x0016e378 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xb;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e380;
                    continue;
                }
                0x0016e380 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xc;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e388;
                    continue;
                }
                0x0016e388 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xd;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e390;
                    continue;
                }
                0x0016e390 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xe;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e398;
                    continue;
                }
                0x0016e398 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0xf;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3a0;
                    continue;
                }
                0x0016e3a0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x10;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3a8;
                    continue;
                }
                0x0016e3a8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x11;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3b0;
                    continue;
                }
                0x0016e3b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x12;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3b8;
                    continue;
                }
                0x0016e3b8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x13;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3c0;
                    continue;
                }
                0x0016e3c0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x14;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3c8;
                    continue;
                }
                0x0016e3c8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x15;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3d0;
                    continue;
                }
                0x0016e3d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x16;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3d8;
                    continue;
                }
                0x0016e3d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x17;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3e0;
                    continue;
                }
                0x0016e3e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x18;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3e8;
                    continue;
                }
                0x0016e3e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x19;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3f0;
                    continue;
                }
                0x0016e3f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1a;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e3f8;
                    continue;
                }
                0x0016e3f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1b;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e400;
                    continue;
                }
                0x0016e400 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e408;
                    continue;
                }
                0x0016e408 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1d;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e410;
                    continue;
                }
                0x0016e410 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1e;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e418;
                    continue;
                }
                0x0016e418 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x1f;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e420;
                    continue;
                }
                0x0016e420 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x20;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e428;
                    continue;
                }
                0x0016e428 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x29;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e430;
                    continue;
                }
                0x0016e430 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e438;
                    continue;
                }
                0x0016e438 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2a;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e440;
                    continue;
                }
                0x0016e440 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2b;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e448;
                    continue;
                }
                0x0016e448 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e450;
                    continue;
                }
                0x0016e450 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2d;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e458;
                    continue;
                }
                0x0016e458 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2e;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e460;
                    continue;
                }
                0x0016e460 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x2f;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e468;
                    continue;
                }
                0x0016e468 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x30;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e470;
                    continue;
                }
                0x0016e470 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x31;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e478;
                    continue;
                }
                0x0016e478 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x32;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e480;
                    continue;
                }
                0x0016e480 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x33;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e488;
                    continue;
                }
                0x0016e488 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x34;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e490;
                    continue;
                }
                0x0016e490 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x35;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e498;
                    continue;
                }
                0x0016e498 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x36;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4a0;
                    continue;
                }
                0x0016e4a0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x37;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4a8;
                    continue;
                }
                0x0016e4a8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x38;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4b0;
                    continue;
                }
                0x0016e4b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x39;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4b8;
                    continue;
                }
                0x0016e4b8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3a;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4c0;
                    continue;
                }
                0x0016e4c0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3b;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4c8;
                    continue;
                }
                0x0016e4c8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4d0;
                    continue;
                }
                0x0016e4d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3d;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4d8;
                    continue;
                }
                0x0016e4d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3e;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4e0;
                    continue;
                }
                0x0016e4e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x3f;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4e8;
                    continue;
                }
                0x0016e4e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x40;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4f0;
                    continue;
                }
                0x0016e4f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x41;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e4f8;
                    continue;
                }
                0x0016e4f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x42;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e500;
                    continue;
                }
                0x0016e500 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x43;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e508;
                    continue;
                }
                0x0016e508 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x44;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e510;
                    continue;
                }
                0x0016e510 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x45;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e518;
                    continue;
                }
                0x0016e518 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x46;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e520;
                    continue;
                }
                0x0016e520 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x47;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e528;
                    continue;
                }
                0x0016e528 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x48;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e530;
                    continue;
                }
                0x0016e530 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x49;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e538;
                    continue;
                }
                0x0016e538 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = 0x4c;
                    if t {
                        pc = 0x0016e544;
                        continue;
                    }
                    pc = 0x0016e540;
                    continue;
                }
                0x0016e540 => {
                    c.cycles += 1;
                    c.g[A1][0] = 0u64;
                    pc = 0x0016e544;
                    continue;
                }
                0x0016e544 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[T0][0];
                    c.g[RA][0] = sx(0x0016e550);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x00162060, 0x0016e550)?;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    pc = 0x0016e554;
                    continue;
                }
                0x0016e554 => {
                    c.cycles += 2;
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0016e1d8, 0x0016e55c);
                    return Ok(());
                }
            }
        }
    });
}

/// `CameraTriggerMan_ReadTriggerAction(cursor, actionOut, cookie)` (0x16c518):
/// reads one action (`CameraTrigger_ReadAction`); result 6 if none. The
/// action's type word then picks the bound-object reader (type 1, at
/// `action + 8`, its result returned) or the spline reader (type 2, at
/// `action + 8`, result 0). Other types return 0.
pub fn camera_trigger_man_read_trigger_action(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[S2][0] = c.g[A2][0];
        'a: {
            'b: {
                'c: {
                    Callee {
                        addr: 0x0017_12b0,
                        f: ee::s02::f_001712b0,
                    }
                    .call(c, 0x0016_c53c)?;
                    if c.g[V0][0] != 0 {
                        c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                        break 'c;
                    }
                    c.cycles += 2;
                    c.g[V0][0] = 0x6;
                    break 'b;
                }
                c.cycles += 4;
                c.g[V0][0] = 0x1;
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                'd: {
                    let not_bound = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x2;
                    if not_bound {
                        break 'd;
                    }
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.g[S2][0];
                    Callee {
                        addr: 0x0016_c4f0,
                        f: ee::s02::f_0016c4f0,
                    }
                    .call(c, 0x0016_c56c)?;
                    frame.restore(c, S0, 0x30);
                    break 'a;
                }
                // Type 2 (spline), or another type: v0 still holds 2 here.
                c.cycles += 2;
                let other = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = 0;
                if other {
                    break 'b;
                }
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
                Callee {
                    addr: 0x0017_1d58,
                    f: ee::s02::f_00171d58,
                }
                .call(c, 0x0016_c588)?;
                c.g[V0][0] = 0;
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Camera trigger file reading.

/// `int CameraTriggerMan_ReadTrigger(void* buffer, void* trigger, int version)`
/// (0x16c428): reads one camera trigger. Two `get_uint` reads fill its first
/// two words from `*trigger` and `*trigger + 4`; then `ReadTriggerVolume` reads
/// `*trigger + 8` and, when that status is zero, `ReadTriggerAction` reads the
/// actions at `*trigger + 0xc` and `*trigger + 0x10`. Returns the first
/// non-zero status, or the status of the last read (0). Frame 0x40 (s0-s2).
pub fn camera_trigger_man_read_trigger(c: &mut Cpu) {
    const GET_UINT: u32 = 0x002d_2558;
    const READ_VOLUME: Callee = Callee {
        addr: 0x0016_c4c8,
        f: ee::s02::f_0016c4c8,
    };
    const READ_ACTION: Callee = Callee {
        addr: 0x0016_c518,
        f: ee::s02::f_0016c518,
    };
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        frame.save(c, S2, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0]; // the buffer
        c.g[S1][0] = c.g[A1][0]; // the trigger
        c.g[S2][0] = c.g[A2][0]; // the version
        c.g[A1][0] = Addr(r32(c, S1)).lw(c);
        call_ptr(c, GET_UINT, 0x0016_c450)?;
        c.g[A1][0] = Addr(r32(c, S1)).lw(c);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x4));
        call_ptr(c, GET_UINT, 0x0016_c460)?;
        c.g[A1][0] = Addr(r32(c, S1)).lw(c);
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S2][0];
        c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x8));
        READ_VOLUME.call(c, 0x0016_c474)?;
        'done: {
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'done;
            }
            c.cycles += 7;
            c.g[A1][0] = Addr(r32(c, S1)).lw(c);
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[S2][0];
            c.g[A1][0] = sx(r32(c, A1).wrapping_add(0xc));
            READ_ACTION.call(c, 0x0016_c490)?;
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'done;
            }
            c.cycles += 6;
            c.g[A1][0] = Addr(r32(c, S1)).lw(c);
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[S2][0];
            c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x10));
            READ_ACTION.call(c, 0x0016_c4ac)?;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `CameraTriggerMan_ReadTriggerVolume` (0x16c4c8; the reference's `readVolume`):
/// reads the trigger's volume through `CameraTrigger_ReadSphereTrigger`
/// (0x172e18). Returns 0 when that read reports a volume, else 4.
pub fn camera_trigger_man_read_trigger_volume(c: &mut Cpu) {
    const RET: u32 = 0x0016_c4d8;
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        Callee {
            addr: 0x0017_2e18,
            f: ee::s02::f_00172e18,
        }
        .call(c, RET)?;
        c.g[V1][0] = 0x4;
        frame.restore_ra(c, 0);
        if c.g[V0][0] != 0 {
            c.g[V1][0] = 0;
        }
        c.g[V0][0] = c.g[V1][0];
        frame.close(c);
        Ok(())
    });
}

/// `CameraTriggerMan::ReadBoundObjAction` (0x16c4f0): returns 5 when
/// `CameraTrigger_ReadBoundObj` gives nothing, else 0.
pub fn camera_trigger_man_read_bound_obj_action(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        Callee {
            addr: 0x0017_1690,
            f: ee::s02::f_00171690,
        }
        .call(c, 0x0016_c500)?;
        c.g[V1][0] = 0x5;
        frame.restore_ra(c, 0);
        if c.g[V0][0] != 0 {
            c.g[V1][0] = 0;
        }
        c.g[V0][0] = c.g[V1][0];
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::compare;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    pub(crate) use crate::game::camera::camera::tests::camera_chain;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::rng_2 as rng;
    use ssx3_ee as ee;

    #[test]
    fn camera_trigger_man_push_trigger_stack_matches() {
        check(
            ssx3_ee::s02::f_0016d238__generated,
            camera_trigger_man_push_trigger_stack,
            200,
            &|c, seed| {
                let mut r = Rng(0xa1a1_a1a1 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let n0 = r.next_u32() % 8;
                // Odd seeds set high bits that vanish in the 32-bit `<< 2`.
                let count = if seed % 2 == 0 { n0 } else { 0x4000_0000 | n0 };
                c.bus.write32(DATA, count);
            },
        );
    }

    #[test]
    fn camera_trigger_man_empty_global_call_matches() {
        crate::difftest::check(
            ee::s02::f_0016cf18__generated,
            camera_trigger_man_empty_global_call,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x16cf_18, 1);
                c.g[A0][0] = if seed % 3 == 0 {
                    0
                } else {
                    sx(DATA + (r.next_u32() & 0xfff0))
                };
            },
        );
    }

    #[test]
    fn camera_trigger_stack_ctor_matches() {
        check(
            ssx3_ee::s02::f_0016d210__generated,
            camera_trigger_stack_ctor,
            200,
            &|c, seed| {
                let mut r = rng(seed, 0x14);
                scramble(c, &mut r);
                c.g[A0][0] = sx(DATA + 0x2000);
                for i in 0..4u32 {
                    c.bus.write32(DATA + 0x2000 + 4 * i, r.next_u32());
                }
            },
        );
    }

    #[test]
    fn camera_trigger_man_unload_matches() {
        check(
            ssx3_ee::s02::f_0016c9b0__generated,
            camera_trigger_man_unload,
            100,
            &|c, seed| {
                let _r = machine(c, seed, 0x16c9b0, 6);
                // The camera chain is set up so the chase reset really runs;
                // an empty trigger list makes the purge loops skip.
                camera_chain(c, seed);
                let m = DATA;
                c.bus.write32(m + 4, 0);
                c.g[A0][0] = m as u64;
            },
        );
    }

    #[test]
    fn camera_trigger_man_pop_trigger_stack_matches() {
        check(
            ee::s02::f_0016d260__generated,
            camera_trigger_man_pop_trigger_stack,
            150,
            &|c, seed| {
                let mut r = Rng(0x0016_d260 ^ (seed as u64) << 8);
                scramble(c, &mut r);
                let stack = DATA;
                let count = (seed % 4) as u32;
                c.bus.write32(stack, count);
                c.bus.write32(stack + 4, r.next_u32());
                for i in 0..4 {
                    c.bus.write32(stack + 8 + 4 * i, (r.next_u32() % 4) as u32);
                }
                c.g[A0][0] = sx(stack);
                c.g[A1][0] = (r.next_u32() % 5) as u64;
                c.g[A2][0] = sx(DATA + 0x100);
                c.g[A3][0] = sx(DATA + 0x200);
            },
        );
    }

    pub(crate) const SEEDS_2: u32 = 200;

    /// Hard, caller-saved (`soft`) and LO/HI must all match.
    pub(crate) fn strict(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seeds {
            let r = compare(generated, hand, &|c| setup(c, seed));
            assert!(
                r.hard.is_empty() && r.soft.is_empty() && r.lohi.is_empty(),
                "seed {seed}: hard={:#?} soft={:#?} lohi={:#?}",
                r.hard,
                r.soft,
                r.lohi
            );
        }
    }

    pub(crate) fn w(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    pub(crate) fn w16(c: &mut Cpu, at: u32, v: u16) {
        c.bus.write16(at, v);
    }

    /// Rider at DATA+0x14000, its pose vtable object at +0x15c0, camera
    /// trigger manager at DATA+0x12000 (two spatial-key categories), the
    /// rider's trigger list at DATA+0x13014, and the two virtual pose calls
    /// forced to return the rider box at DATA+0x16000 / +0x17000.
    ///
    /// The box is min=max=(0, 2048, 0), so a category whose cell is
    /// [-2048, 2048]^3 classifies as 0 (inside; exercises the list walk) and
    /// a far-away cell as 1 (outside; exercises the skip/tail paths). The
    /// `v0 == 2` (box collection) path is not exercised: it would run the
    /// real octree box walker, whose fixture is much larger than this test's
    /// budget.
    pub(crate) fn setup(c: &mut Cpu, seed: u32) {
        let _ = machine(c, seed, 0x0016_d320, 0);
        let world = DATA + 0x1_0000;
        let game = world + 0x1000;
        let mgr = DATA + 0x12_000;
        let this = DATA + 0x13_000;
        let rider = DATA + 0x14_000;
        let vt = DATA + 0x15_000;
        let amin = DATA + 0x16_000;
        let amax = DATA + 0x17_000;

        w(c, GAME_GP.wrapping_sub(0x1f04), DATA + 0x11_000); // BELibrary dummy
        w(c, GAME_GP.wrapping_sub(0x848), world);
        w(c, world + 0x84, game);
        w(c, game + 0x20, mgr);

        // Rider slot count and the trigger list inside `this`.
        let count = seed % 3 % 2;
        w(c, this + 0x870, count);
        w(c, this + 0x14, 0);
        w(c, this + 0x18, 0);

        // Entry gate: 0x874 != 0 and 0x87c > 0 to do any work.
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(rider);
        w(c, rider + 0x874, if seed % 8 == 0 { 0 } else { 1 });
        w(
            c,
            rider + 0x87c,
            match seed % 8 {
                1 => 0,
                2 => 0xffff_ffff,
                _ => 1,
            },
        );

        // The rider's pose object; both virtual calls go to the fake hook.
        w(c, rider + 0x6c0, vt);
        w16(c, vt + 0x28, 0);
        w(c, vt + 0x2c, 0x5000);
        w(c, LOG_RESULTS, amin);
        w(c, LOG_RESULTS + 4, amax);
        for a in [amin, amax] {
            w(c, a, 0);
            w(c, a + 4, 0x4500_0000); // 2048.0
            w(c, a + 8, 0);
            w(c, a + 12, 0);
        }

        // Category 0 is the manager itself; its key is either inside or far
        // outside the rider box depending on the seed.
        let outside = !matches!(seed % 8, 3 | 4 | 5 | 6);
        let idx = if outside { -100i32 } else { -1i32 };
        w(c, mgr, 11);
        for off in [4u32, 8, 12] {
            w(c, mgr + off, idx as u32);
        }

        // The other seven categories (spatial key + list head at +0x10).
        for off in [0x14u32, 0x28, 0x3c, 0x50, 0x64, 0x78, 0x8c] {
            w(c, mgr + off, 11);
            for k in [4u32, 8, 12] {
                w(c, mgr + off + k, (-100i32) as u32);
            }
            w(c, mgr + off + 0x10, 0);
        }

        // A small valid list node so category 0's head and the child slots
        // are real (all child pointers null, so no octree walk).
        let node = DATA + 0x18_000;
        let walk = DATA + 0x19_000;
        w(c, node + 0x28, 0);
        for off in [0u32, 4, 8, 12, 0x10, 0x14, 0x18, 0x1c] {
            w(c, node + off, 0);
        }

        match seed % 8 {
            3 => {
                w(c, mgr + 0x10, node);
            }
            4 => {
                // One non-matching list node: type != 4, end of list.
                w(c, walk, 0);
                w(c, walk + 8, 0);
                w(c, node + 0x28, walk);
                w(c, mgr + 0x10, node);
            }
            5 => {
                // One matching list node (type 4): two virtual calls; the
                // second is pointed at ActiveCameraTriggerList_Find with an
                // empty list, so it returns 0 and no list is modified.
                let trigger = DATA + 0x1a_000;
                let obj1 = DATA + 0x1b_000;
                let obj2 = DATA + 0x1c_000;
                w(c, walk, 0);
                w(c, walk + 8, 4);
                w(c, walk + 0xc, trigger);
                w(c, node + 0x28, walk);
                w(c, mgr + 0x10, node);
                w(c, trigger + 8, obj2);
                w(c, vt + 0x6c0, obj1);
                w16(c, obj1 + 0x28, 0);
                w(c, obj1 + 0x2c, 0x5000);
                w(c, obj2 + 0x24, obj2);
                w(c, obj2, 0);
                w16(c, obj2 + 0x38, 0);
                w(c, obj2 + 0x3c, 0x0016_c6b0);
            }
            6 => {}
            7 => {
                // Every category has a list head: all eight category tests
                // run (but their keys are outside the box, so none walks a
                // list or collects a box).
                let dummy = DATA + 0x1d_000;
                for off in [0x10u32, 0x24, 0x38, 0x4c, 0x60, 0x74, 0x88, 0x9c] {
                    w(c, mgr + off, dummy);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn camera_trigger_man_update_for_rider_matches() {
        strict(
            ee::s02::f_0016d320__generated,
            camera_trigger_man_update_for_rider,
            SEEDS_2,
            &setup,
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;
    use crate::difftest::SP as TEST_SP;

    pub(crate) use crate::game::be::belibrary::tests::oc431_install;
    pub(crate) use crate::game::be::belibrary::tests::oc431_machine;

    pub(crate) use crate::game::be::belibrary::tests::OC431_BASE;

    pub(crate) use crate::game::main::ssxapp::tests::oc429_gp;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_machine;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_w;

    pub(crate) use crate::game::main::ssxapp::tests::OC429_FX;

    /// `CameraTriggerMan_UpdateTriggers`: 0..3 triggers, each matching the
    /// mask or not and registered or not (register / remove / skip), the
    /// four node choices from the box extents (random stack words), nodes
    /// with an empty or non-empty entry list (freed or kept), unwinds in
    /// each call.
    #[test]
    fn camera_trigger_man_update_triggers_matches() {
        covered(
            ee::s02::f_0016cf48__generated,
            camera_trigger_man_update_triggers,
            200,
            &|c, seed| {
                let mut r = oc429_machine(c, seed, 0x16cf48, 12, 0x0016_cf48);
                let this = OC429_FX + 0x400;
                let list = OC429_FX + 0x600;
                let world = OC429_FX + 0x300;
                let x = OC429_FX + 0x340;
                let y = OC429_FX + 0xa00;
                let shape_vt = OC429_FX + 0x740;
                let entries = OC429_FX + 0xc00;
                oc429_w(c, oc429_gp(-0x848), world);
                oc429_w(c, world + 0x84, x);
                oc429_w(c, x + 0x20, y);
                // The node lists of every node choice.
                for node in [0u32, 0x14, 0x28, 0x3c, 0x50, 0x64, 0x78, 0x8c] {
                    oc429_w(c, y + node + 0x10, entries);
                }
                oc429_w(c, y + 0xa0, r.next_u32());
                // Entry list: all empty, or one word set.
                let k = r.next_u32() % 12;
                for i in 0..11u32 {
                    oc429_w(c, entries + 4 * i, (i == k) as u32 * 0x1234);
                }
                c.bus.write16(shape_vt + 0x30, (r.next_u32() as u16) & !3);
                oc429_w(c, shape_vt + 0x34, fakes::FAKE);
                let n = seed % 4;
                oc429_w(c, this, list);
                oc429_w(c, this + 4, n);
                let mask = 1 + r.next_u32() % 3;
                for i in 0..3u32 {
                    let t = OC429_FX + 0x800 + 0x100 * i;
                    oc429_w(c, list + 4 * i, t);
                    oc429_w(c, t + 4, r.next_u32() % 4);
                    oc429_w(c, t + 8, OC429_FX + 0x700 + 0x10 * i);
                    oc429_w(c, OC429_FX + 0x700 + 0x10 * i + 0x24, shape_vt);
                    oc429_w(c, t + 0x14, r.next_u32());
                    oc429_w(c, t + 0x20, if r.next_u32() & 1 == 0 { 0 } else { t });
                }
                c.g[A0][0] = this as u64;
                c.g[A1][0] = mask as u64;
            },
        );
    }

    /// `CameraTriggerMan_RemoveAllTriggers`: for each registered trigger
    /// (bounds through the shape's vtable, spatial-hash removal in the chosen
    /// cell), a cell that ends up empty (11 zero words) is freed. Then the
    /// stacks, lists and chase controllers are reset (fakes).
    #[test]
    fn camera_trigger_man_remove_all_triggers_matches() {
        oc431_install();
        covered(
            ee::s02::f_0016cbe0__generated,
            camera_trigger_man_remove_all_triggers,
            200,
            &|c, seed| {
                let mut r = oc431_machine(c, seed, 0x16cbe0, 20, 0x0016_cbe0);
                let (this, list, world, w2, w3, mgr, vt, cells) = (
                    OC431_BASE + 0x100,
                    OC431_BASE + 0x200,
                    OC431_BASE + 0x300,
                    OC431_BASE + 0x400,
                    OC431_BASE + 0x500,
                    OC431_BASE + 0x600,
                    OC431_BASE + 0x1000,
                    OC431_BASE + 0x2000,
                );
                c.g[A0][0] = this as u64;
                let n = r.next_u32() % 4;
                c.bus.write32(this, list);
                c.bus.write32(this + 4, n);
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(world + 0x84, w2);
                c.bus.write32(w2 + 0x20, mgr);
                let _ = w3;
                c.bus.write32(mgr + 0xa0, r.next_u32());
                c.bus.write16(vt + 0x30, (r.next_u32() & 0xfc) as u16);
                c.bus.write32(vt + 0x34, FAKE);
                for i in 0..4u32 {
                    let trig = OC431_BASE + 0x3000 + 0x80 * i;
                    let shape = OC431_BASE + 0x3800 + 0x40 * i;
                    c.bus.write32(list + 4 * i, trig);
                    c.bus.write32(trig + 8, shape);
                    c.bus.write32(trig + 0x20, (r.next_u32() % 3 != 0) as u32);
                    c.bus.write32(shape + 0x24, vt);
                    fill(c, &mut r, trig + 0x10, 4);
                }
                // The box the fake bounds call leaves on the stack decides the cell:
                // negative coordinates pick the lower cells.
                for k in 0..3 {
                    let v = if r.next_u32() & 1 == 0 {
                        u32::MAX - 2
                    } else {
                        1 + r.next_u32() % 5
                    };
                    c.bus.write32(TEST_SP - 0xa0 + 0x24 + 4 * k, v);
                }
                // Each candidate cell holds a pointer (+0x10) to 11 words that
                // are all zero, or zero up to a random position.
                for (i, off) in [0u32, 0x14, 0x28, 0x3c, 0x50, 0x64, 0x78, 0x8c]
                    .into_iter()
                    .enumerate()
                {
                    let cell = cells + 0x40 * i as u32;
                    c.bus.write32(mgr + off + 0x10, cell);
                    for k in 0..11u32 {
                        c.bus.write32(cell + 4 * k, 0);
                    }
                    if r.next_u32() % 3 != 0 {
                        c.bus
                            .write32(cell + 4 * (r.next_u32() % 11), 1 + r.next_u32() % 9);
                    }
                }
            },
        );
    }

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    pub(crate) use crate::game::ai::rider::tests::oc436_machine;

    pub(crate) use crate::game::camera::camera::tests::SEEDS_5 as SEEDS_3;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// `CameraTriggerStack_Clear`: both words are cleared whatever they held.
    #[test]
    fn oc436_camera_trigger_stack_clear_matches() {
        check(
            ee::s02::f_0016d200__generated,
            oc436_camera_trigger_stack_clear,
            SEEDS_3,
            &|c, seed| {
                let mut r = Rng(0x16d2_00 ^ (seed as u64) << 8);
                scramble(c, &mut r);
                let stack = DATA + 0x100;
                c.g[A0][0] = sx(stack);
                let (a, b) = (r.next_u32(), r.next_u32());
                c.bus.write32(stack, a);
                c.bus.write32(stack + 4, b);
            },
        );
    }

    /// `CameraTriggerMan_Reload`: no triggers, negative count, 1-3 triggers
    /// (each has its mask word cleared); the callees are logged fakes
    /// (`UpdateTriggersMask2` runs for real on top of the `UpdateTriggers`
    /// fake).
    #[test]
    fn oc436_camera_trigger_man_reload_matches() {
        covered(
            ee::s02::f_0016ce30__generated,
            oc436_camera_trigger_man_reload,
            SEEDS_3,
            &|c, seed| {
                let mut r = oc436_machine(c, seed, 0x16ce30, 3);
                let man = DATA + 0x1000;
                let array = DATA + 0x1100;
                c.g[A0][0] = sx(man);
                c.g[A1][0] = sx(r.next_u32());
                let count = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_fffe,
                    k => k - 1,
                };
                c.bus.write32(man + OC436_CTM_TRIGGERS, array);
                c.bus.write32(man + OC436_CTM_COUNT, count);
                for i in 0..4u32 {
                    let trigger = DATA + 0x1400 + 0x40 * i;
                    c.bus.write32(array + 4 * i, trigger);
                    let junk = r.next_u32() | 1;
                    c.bus.write32(trigger + OC436_TRIGGER_MASK, junk);
                }
            },
        );
    }

    /// Gate word of this module's callee fakes (in the machine's own RAM).
    pub(crate) const OC438_CTRL: u32 = DATA + 0xf_fe00;

    pub(crate) const OC438_MAGIC: u32 = 0x4f43_4438;

    macro_rules! oc438_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC438_CTRL) == OC438_MAGIC {
                    let ra = c.g[RA][0] as u32;
                    return fake(c, $addr, ra);
                }
                fall_back(c, &$prev, $gen)
            }
        };
    }

    oc438_gated!(
        oc438_fake_ui_state_dtor,
        OC438_PREV_UI_STATE_DTOR,
        0x0039_e390,
        ee::s13::f_0039e390__generated
    );

    oc438_gated!(
        oc438_fake_anim_ctrl_dtor,
        OC438_PREV_ANIM_CTRL_DTOR,
        0x0031_1958,
        ee::s10::f_00311958__generated
    );

    oc438_gated!(
        oc438_fake_read_u32,
        OC438_PREV_READ_U32,
        0x002d_2558,
        ee::s09::f_002d2558__generated
    );

    oc438_gated!(
        oc438_fake_bolts_load_db,
        OC438_PREV_BOLTS_LOAD_DB,
        0x0014_c6a0,
        ee::s01::f_0014c6a0__generated
    );

    oc438_gated!(
        oc438_fake_bolts_prepare,
        OC438_PREV_BOLTS_PREPARE,
        0x0014_d068,
        ee::s01::f_0014d068__generated
    );

    oc438_gated!(
        oc438_fake_update_triggers,
        OC438_PREV_UPDATE_TRIGGERS,
        0x0016_cf48,
        ee::s02::f_0016cf48__generated
    );

    oc438_gated!(
        oc438_fake_ctm_unload,
        OC438_PREV_CTM_UNLOAD,
        0x0016_c9b0,
        ee::s02::f_0016c9b0__generated
    );

    oc438_gated!(
        oc438_fake_ctm_parse,
        OC438_PREV_CTM_PARSE,
        0x0016_c228,
        ee::s02::f_0016c228__generated
    );

    pub(crate) fn oc438_install_fakes() {
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E390),
            oc438_fake_ui_state_dtor,
            &OC438_PREV_UI_STATE_DTOR,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00311958),
            oc438_fake_anim_ctrl_dtor,
            &OC438_PREV_ANIM_CTRL_DTOR,
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D2558),
            oc438_fake_read_u32,
            &OC438_PREV_READ_U32,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C6A0),
            oc438_fake_bolts_load_db,
            &OC438_PREV_BOLTS_LOAD_DB,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014D068),
            oc438_fake_bolts_prepare,
            &OC438_PREV_BOLTS_PREPARE,
        );
        hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016CF48),
            oc438_fake_update_triggers,
            &OC438_PREV_UPDATE_TRIGGERS,
        );
        hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C9B0),
            oc438_fake_ctm_unload,
            &OC438_PREV_CTM_UNLOAD,
        );
        hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C228),
            oc438_fake_ctm_parse,
            &OC438_PREV_CTM_PARSE,
        );
    }

    /// Fixture of a call-making function: scrambled machine, gate on, `pc` at
    /// the entry; `calls` is how many callees it makes.
    pub(crate) fn oc438_machine(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = machine(c, seed, entry as u64, calls);
        c.pc = entry;
        c.bus.write32(OC438_CTRL, OC438_MAGIC);
        r
    }

    /// A `CameraTriggerMan` at `man`: trigger count at +4 (zero, negative or
    /// 1-3), pointer array at +0 to objects in the data area.
    pub(crate) fn oc438_man(c: &mut Cpu, r: &mut Rng, man: u32) {
        let count = match r.next_u32() % 4 {
            0 => 0,
            1 => (-(r.next_u32() as i32 % 3)) as u32,
            _ => 1 + r.next_u32() % 3,
        };
        let array = DATA + 0x2000;
        c.bus.write32(man, array);
        c.bus.write32(man + 4, count);
        for k in 0..4 {
            c.bus.write32(array + 4 * k, DATA + 0x3000 + 0x100 * k);
            c.bus
                .write32(DATA + 0x3000 + 0x100 * k + 0x20, r.next_u32());
        }
    }

    /// `CameraTriggerMan_ReloadIf_Global`: reloads the global manager
    /// (0x4c5830) when the flag is non-zero; Unload, Parse and UpdateTriggers
    /// are faked.
    #[test]
    fn camera_trigger_man_reload_if_global_matches() {
        oc438_install_fakes();
        covered(
            ee::s02::f_0016cec8__generated,
            camera_trigger_man_reload_if_global,
            200,
            &|c, seed| {
                let mut r = oc438_machine(c, seed, 0x0016_cec8, 3);
                oc438_man(c, &mut r, 0x004c_5830);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = if seed % 4 == 0 {
                    0
                } else {
                    r.next_u32() as u64 | 1
                };
            },
        );
    }

    /// `CameraTriggerMan_ReloadIf`: the flag in a2 off (no call) or on
    /// (`Reload`: Unload, Parse, a loop over the triggers, UpdateTriggers).
    #[test]
    fn camera_trigger_man_reload_if_matches() {
        oc438_install_fakes();
        covered(
            ee::s02::f_0016cef0__generated,
            camera_trigger_man_reload_if,
            200,
            &|c, seed| {
                let mut r = oc438_machine(c, seed, 0x0016_cef0, 3);
                let man = DATA + 0x100;
                oc438_man(c, &mut r, man);
                c.g[A0][0] = man as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = if seed % 4 == 0 {
                    0
                } else {
                    r.next_u32() as u64 | 1
                };
            },
        );
    }

    /// `CameraTriggerMan_UpdateTriggersMask2`: `UpdateTriggers(man, 2)`.
    #[test]
    fn camera_trigger_man_update_triggers_mask2_matches() {
        oc438_install_fakes();
        covered(
            ee::s02::f_0016d1b8__generated,
            camera_trigger_man_update_triggers_mask2,
            200,
            &|c, seed| {
                let mut r = oc438_machine(c, seed, 0x0016_d1b8, 1);
                c.g[A0][0] = r.next_u32() as u64;
            },
        );
    }

    /// `CameraTriggerMan_EmptyHook`: only the return.
    #[test]
    fn camera_trigger_man_empty_hook_matches() {
        check(
            ee::s02::f_0016ca10__generated,
            camera_trigger_man_empty_hook,
            10,
            &|c, seed| {
                let mut r = Rng(0x16ca_1000 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0016_ca10;
            },
        );
    }

    pub(crate) use crate::game::camera::camera::tests::OC492_CTRL;
    pub(crate) use crate::game::camera::camera::tests::OC492_MAGIC;

    pub(crate) use crate::game::camera::camera::tests::oc492_hooks;

    #[test]
    fn camera_trigger_man_load_matches() {
        oc492_hooks();
        check(
            ee::s02::f_0016cdc8__generated,
            camera_trigger_man_load,
            200,
            &|c, seed| {
                let mut r = Rng(0x492_3000 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0016_cdc8;
                c.bus.write32(OC492_CTRL, OC492_MAGIC);
                // Result of CameraTriggerMan_LoadFile: nonzero on a third of the seeds.
                c.bus
                    .write32(OC492_CTRL + 4, if seed % 3 == 0 { 1 } else { 0 });
                c.g[A0][0] = sx(DATA + 0x1000);
                // The list: pointer array at +0, count at +4 (negative on some seeds).
                let count = match seed % 6 {
                    5 => u32::MAX,
                    k => k,
                };
                c.bus.write32(DATA + 0x1000, DATA + 0x2000);
                c.bus.write32(DATA + 0x1004, count);
                for i in 0..4 {
                    c.bus
                        .write32(DATA + 0x2000 + 4 * i, DATA + 0x3000 + 0x40 * i);
                    c.bus.write32(DATA + 0x3000 + 0x40 * i + 0x20, r.next_u32());
                }
            },
        );
    }

    /// `CameraTriggerMan_RemoveTriggerRegions_Wrapper` against the generated body.
    /// The count at +4 is zero, so the trigger loop is skipped and only the
    /// tail (stack and list resets) runs.
    #[test]
    fn camera_trigger_man_remove_trigger_regions_wrapper_matches() {
        check(
            ee::s02::f_0016cea8__generated,
            camera_trigger_man_remove_trigger_regions_wrapper,
            50,
            &|c, seed| {
                let mut r = Rng(0x497c_ea8 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = sx(GAME_GP);
                c.g[A0][0] = sx(DATA);
                c.bus.write32(DATA + 4, 0);
                c.pc = 0x0016_cea8;
            },
        );
    }

    /// `CameraTriggerMan_EmptyStub`: only the return.
    #[test]
    fn camera_trigger_man_empty_stub_matches() {
        check(
            ee::s02::f_0016cf40__generated,
            camera_trigger_man_empty_stub,
            10,
            &|c, seed| {
                let mut r = Rng(0x497c_f40 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0016_cf40;
            },
        );
    }

    /// `CameraTriggerMan_UpdateTriggersMask1`: `UpdateTriggers(man, 1)`. The
    /// callee is the CameraTriggerMan fake from `cameratriggerman`'s tests,
    /// gated on that test module's machine magic (`oc438_machine`).
    #[test]
    fn camera_trigger_man_update_triggers_mask1_matches() {
        crate::game::camera::trigger::cameratriggerman::tests::oc438_install_fakes();
        crate::difftest::fakes::covered(
            ee::s02::f_0016d1d8__generated,
            camera_trigger_man_update_triggers_mask1,
            200,
            &|c, seed| {
                let mut r = crate::game::camera::trigger::cameratriggerman::tests::oc438_machine(
                    c,
                    seed,
                    0x0016_d1d8,
                    1,
                );
                c.g[A0][0] = r.next_u32() as u64;
            },
        );
    }

    #[test]
    fn camera_trigger_man_remove_trigger_regions_matches() {
        check(
            ee::s02::f_0016ca18__generated,
            camera_trigger_man_remove_trigger_regions,
            200,
            &|c, seed| {
                machine(c, seed, 0xca18, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x0016ca18;
            },
        );
    }

    #[test]
    fn camera_trigger_apply_action_matches() {
        check(
            ee::s02::f_0016e1d8__generated,
            camera_trigger_apply_action,
            200,
            &|c, seed| {
                machine(c, seed, 0xe1d8, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x0016e1d8;
            },
        );
    }

    pub(crate) use crate::game::animation::rideranimbase::tests::OC1495_MAGIC;

    pub(crate) use crate::game::fe::ovstatereplay::tests::oc1493_install_fakes;

    pub(crate) use crate::game::fe::ovstatereplay::tests::OC1493_RT_GATE;
    pub(crate) use crate::game::fe::ovstatereplay::tests::OC1493_RT_MAGIC;

    // CameraTriggerMan_ReadTriggerAction fixture: the three callees are gated
    // fakes; the action's type word decides the path.
    pub(crate) const RT_GATE: u32 = DATA + 0x1_2000;

    pub(crate) const RT_ACTION: u32 = RT_GATE + 4;

    pub(crate) const RT_BOUND: u32 = RT_GATE + 8;

    pub(crate) const RT_MAGIC: u32 = 0x1492_0b0b;

    pub(crate) static OC1492_RT_PREV_ACTION: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1492_RT_PREV_BOUND: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1492_RT_PREV_SPLINE: AtomicUsize = AtomicUsize::new(0);

    /// `CameraTrigger_ReadAction`: the forced result in v0.
    pub(crate) fn oc1492_rt_action(c: &mut Cpu) {
        if c.bus.read32(RT_GATE) != RT_MAGIC {
            return fakes::fall_back(c, &OC1492_RT_PREV_ACTION, ee::s02::f_001712b0__generated);
        }
        let v = c.bus.read32(RT_ACTION);
        c.g[V0][0] = v as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `CameraTriggerMan_ReadBoundObjAction`: the forced result in v0.
    pub(crate) fn oc1492_rt_bound(c: &mut Cpu) {
        if c.bus.read32(RT_GATE) != RT_MAGIC {
            return fakes::fall_back(c, &OC1492_RT_PREV_BOUND, ee::s02::f_0016c4f0__generated);
        }
        let v = c.bus.read32(RT_BOUND);
        c.g[V0][0] = v as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `CameraTrigger_ReadSpline`: nothing to write in this fixture.
    pub(crate) fn oc1492_rt_spline(c: &mut Cpu) {
        if c.bus.read32(RT_GATE) != RT_MAGIC {
            return fakes::fall_back(c, &OC1492_RT_PREV_SPLINE, ee::s02::f_00171d58__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn camera_trigger_man_read_trigger_action_matches() {
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_001712B0),
            oc1492_rt_action,
            &OC1492_RT_PREV_ACTION,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C4F0),
            oc1492_rt_bound,
            &OC1492_RT_PREV_BOUND,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_00171D58),
            oc1492_rt_spline,
            &OC1492_RT_PREV_SPLINE,
        );
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x16_c518, 0);
            c.bus.write32(RT_GATE, RT_MAGIC);
            c.bus.write32(RT_ACTION, if seed % 3 == 0 { 0 } else { 1 });
            c.bus.write32(RT_BOUND, 0x7000 + seed);
            // *actionOut = the action; the action's type word picks the path.
            c.bus.write32(DATA + 0x100, DATA + 0x200);
            c.bus
                .write32(DATA + 0x200, [1, 2, 3][((seed / 3) % 3) as usize]);
            c.g[A0][0] = sx(DATA + 0x600);
            c.g[A1][0] = sx(DATA + 0x100);
            c.g[A2][0] = seed as u64;
        };
        check(
            ee::s02::f_0016c518__generated,
            camera_trigger_man_read_trigger_action,
            64,
            setup,
        );
    }

    /// `CameraTriggerMan_ReadTrigger`: the two get_uint reads, the volume and
    /// the two action reads are fakes (answers from the gate words); the
    /// statuses cover every early exit.
    #[test]
    fn camera_trigger_man_read_trigger_matches() {
        oc1493_install_fakes();
        fakes::covered(
            ee::s02::f_0016c428__generated,
            camera_trigger_man_read_trigger,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x16c428, 3);
                c.bus.write32(OC1493_RT_GATE, OC1493_RT_MAGIC);
                let nonzero = |r: &mut Rng| r.next_u32() | 1;
                c.bus.write32(
                    OC1493_RT_GATE + 0x8,
                    if seed % 3 == 0 { 0 } else { nonzero(&mut r) },
                );
                c.bus.write32(
                    OC1493_RT_GATE + 0xc,
                    if seed % 4 == 0 { 0 } else { nonzero(&mut r) },
                );
                c.bus.write32(
                    OC1493_RT_GATE + 0x10,
                    if seed % 5 == 0 { 0 } else { nonzero(&mut r) },
                );
                c.g[A0][0] = (DATA + 0x1000) as u64;
                c.g[A1][0] = (DATA + 0x2000) as u64;
                c.g[A2][0] = sx(r.next_u32());
                for i in 0..4u32 {
                    c.bus.write32(DATA + 0x2000 + 4 * i, r.next_u32());
                }
            },
        );
    }

    /// Gate and mailbox words of the test fakes (one pair per fake: a fake's
    /// gate must be its own word, see the writer brief).
    pub(crate) const OC1494_MAGIC: u32 = 0x1494_0c0d;

    pub(crate) const OC1494_SPHERE_GATE: u32 = DATA + 0x2000;

    pub(crate) const OC1494_SPHERE_RESULT: u32 = DATA + 0x2004;

    pub(crate) static OC1494_PREV_SPHERE: AtomicUsize = AtomicUsize::new(0);

    /// `CameraTrigger_ReadSphereTrigger` (0x172e18) with a forced "volume read"
    /// result: 0 or 1 in v0 (the real body allocates and reads the cursor).
    pub(crate) fn oc1494_fake_sphere(c: &mut Cpu) {
        if c.bus.read32(OC1494_SPHERE_GATE) != OC1494_MAGIC {
            return fakes::fall_back(c, &OC1494_PREV_SPHERE, ee::s02::f_00172e18__generated);
        }
        let ra = c.g[RA][0] as u32;
        let read = c.bus.read32(OC1494_SPHERE_RESULT) != 0;
        fakes::fake(c, 0x0017_2e18, ra);
        if c.pc == ra {
            c.g[V0][0] = read as u64;
        }
    }

    #[test]
    fn camera_trigger_man_read_trigger_volume_matches() {
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_00172E18),
            oc1494_fake_sphere,
            &OC1494_PREV_SPHERE,
        );
        // calls = 1: the fake may unwind, which the wrapper must pass through.
        check(
            ee::s02::f_0016c4c8__generated,
            camera_trigger_man_read_trigger_volume,
            200,
            &|c, seed| {
                let _r = machine(c, seed, 0x0016_c4c8, 1);
                c.bus.write32(OC1494_SPHERE_GATE, OC1494_MAGIC);
                c.bus.write32(OC1494_SPHERE_RESULT, seed & 1);
            },
        );
    }

    pub(crate) const OC1495_BOUND_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) static OC1495_PREV_BOUND_OBJ: AtomicUsize = AtomicUsize::new(0);

    /// `CameraTrigger_ReadBoundObj`: returns the mailbox word in `v0`.
    pub(crate) fn oc1495_fake_bound_obj(c: &mut Cpu) {
        if c.bus.read32(OC1495_BOUND_CTRL) != OC1495_MAGIC {
            return fakes::fall_back(c, &OC1495_PREV_BOUND_OBJ, ee::s02::f_00171690__generated);
        }
        c.cycles += 3;
        c.g[V0][0] = c.bus.read32(OC1495_BOUND_CTRL + 4) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn oc1495_install_bound_obj() {
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_00171690),
            oc1495_fake_bound_obj,
            &OC1495_PREV_BOUND_OBJ,
        );
    }

    /// `CameraTriggerMan_ReadBoundObjAction`: the bound object result is 0 or
    /// not, both give the same return value.
    #[test]
    fn camera_trigger_man_read_bound_obj_action_matches() {
        check(
            ee::s02::f_0016c4f0__generated,
            camera_trigger_man_read_bound_obj_action,
            300,
            &|c, seed| {
                oc1495_install_bound_obj();
                let mut r = machine(c, seed, 0x0016_c4f0, 0);
                c.bus.write32(OC1495_BOUND_CTRL, OC1495_MAGIC);
                c.bus.write32(
                    OC1495_BOUND_CTRL + 4,
                    if seed % 2 == 0 { 0 } else { r.next_u32() },
                );
            },
        );
    }
}
