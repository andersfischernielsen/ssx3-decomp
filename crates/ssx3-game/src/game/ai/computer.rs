//! `src/ai/computer.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

pub(crate) use crate::game::ai::rider::p;
pub(crate) use crate::game::visualfx::boardtrailfx::add32 as add32_2;
pub(crate) use crate::game::visualfx::boardtrailfx::shl32_2;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::movie::movieplayer::callee::AUDIO_GET_INSTANCE;
    pub(crate) use crate::game::movie::movieplayer::callee::AUDIO_RESET_BOOST_PITCH;

    pub(crate) use crate::game::movie::movieplayer::callee::BE_CHAR_ATTRIB_FACTOR;
    pub(crate) use crate::game::movie::movieplayer::callee::BE_LIBRARY_GET_INSTANCE as BE_LIBRARY_GET_INSTANCE_2;
    pub(crate) use crate::game::movie::movieplayer::callee::BE_LIBRARY_GET_INTERFACE;

    pub(crate) use crate::game::movie::movieplayer::callee::SET_TIMED_EVENT;
}

// ---------------------------------------------------------------------------
// Steering.

/// Rider fields used by the steering computation.
pub(crate) mod rider {

    /// Current boost amount (0..1), scaled for the HUD.
    pub const BOOST_2: u32 = 0x2f8;

    /// Boost HUD timer and its countdown.
    pub const BOOST_TIMER: u32 = 0x2f0;

    pub const BOOST_COUNT: u32 = 0x2f4;

    /// Boost state: 3 means "no boost HUD".
    pub const BOOST_STATE: u32 = 0x304;

    pub const BOOST_MASK: u32 = 0xb28;

    pub const BOOST_FLAG: u32 = 0xb2c;

    pub const CHAR_ID: u32 = 0x86c;

    pub const CHAR_COMP: u32 = 0xb34;
}

pub(crate) mod rider_base {}

pub(crate) mod air_predictor {}

/// The computer rider's AI bookkeeping.
pub(crate) mod computer {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {

    pub const DELETE: u32 = 0x0031_7e50;

    pub const EA_MEM_FREE: u32 = 0x0031_7e98;

    pub const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

    pub const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;

    pub const STR_HASH: u32 = 0x0031_7670;
}

// ---------------------------------------------------------------------------
// ComputerActorRider_CruiseFollowPath (0x00100680)

pub(crate) mod cruise {
    use super::ee;
    use super::Callee;

    pub const GET_STEER_TARGET: Callee = Callee {
        addr: 0x0010_0610,
        f: ee::s00::ComputerActorRider_GetSteerTarget,
    };

    pub const COMPUTE_STEER: Callee = Callee {
        addr: 0x0010_0348,
        f: ee::s00::ComputerActorRider_ComputeSteer,
    };

    pub const CROUCH_AND_BOOST: Callee = Callee {
        addr: 0x0010_c140,
        f: ee::s00::ComputerActorRider_CrouchAndBoost,
    };

    pub const SET_CRUISE_CROUCH: Callee = Callee {
        addr: 0x0010_c0a8,
        f: ee::s00::ComputerActorRider_SetCruiseCrouch,
    };

    pub const FIND_JUMP_MARKER: Callee = Callee {
        addr: 0x0010_b980,
        f: ee::s00::ComputerActorRider_FindJumpMarker,
    };

    pub const SELECT_TARGET_RIDER: Callee = Callee {
        addr: 0x0010_bd10,
        f: ee::s00::ComputerActorRider_SelectTargetRider,
    };
}

// ---------------------------------------------------------------------------
// Riders.

// ---------------------------------------------------------------------------
// Computer actor riders.

// ---------------------------------------------------------------------------
// Air predictor.

// ---------------------------------------------------------------------------
// Race progress.

// ---------------------------------------------------------------------------
// AI path progress.

/// A `gp_2`-relative address (globals and the `.lit4` constant pool).
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

/// FPU register `n`.
#[inline(always)]
pub(crate) fn fr_2(c: &Cpu, n: usize) -> FpuF32 {
    FpuF32(c.f[n])
}

/// `fN = v`.
#[inline(always)]
pub(crate) fn setf_2(c: &mut Cpu, n: usize, v: FpuF32) -> FpuF32 {
    c.f[n] = v.0;
    v
}

/// `lwc1 fN, a`.
#[inline(always)]
pub(crate) fn ldf_2(c: &mut Cpu, n: usize, a: u32) -> FpuF32 {
    let v = Addr(a).read_fpu(c);
    setf_2(c, n, v)
}

/// `c.lt.s fA, fB`, leaving FCR31 set.
#[inline(always)]
pub(crate) fn lt_2(c: &mut Cpu, a: usize, b: usize) -> bool {
    let r = fr_2(c, a).lt(fr_2(c, b));
    abi::set_fcc(c, r);
    r
}

// 6.2831855

// 0.15915494

// 3.1415927, for y <= 0 with x < 0

// 3.1415927, for y > 0 with x < 0

// 1.5707964

// -1.5707964

// 1.0471976 (pi/3)

// ---------------------------------------------------------------------------
// Rider base main/sub-state dispatch (`switch` over `.rodata` jump tables).

/// One table entry of the `RiderBase_*MainState` / `..._HandleSubStateInput`
/// dispatchers: the handler a state calls, the sub-object it receives and the
/// block it falls into afterwards.
#[derive(Clone, Copy)]
pub(crate) struct StateCase {
    /// The state handler (a `Rider<State>_*` function).
    handler: u32,
    /// Where the handler returns.
    ret: u32,
    /// Offset from the rider base to the handler's sub-object (0: the rider).
    off: u32,
    /// Cycles charged before the call.
    cycles: u64,
    /// True for the case that falls into the `+1`-cycle tail instead of
    /// straight into the epilogue.
    tail: bool,
}

/// `RiderBase_UpdateMainState` (0x111408): the update handler per main state.
pub(crate) const UPDATE_CASES: [StateCase; 6] = [
    StateCase {
        handler: 0x0013_d818,
        ret: 0x0011_1444,
        off: 0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_9a20,
        ret: 0x0011_1454,
        off: 0x20,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_6e98,
        ret: 0x0011_1464,
        off: 0x30,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_6958,
        ret: 0x0011_1474,
        off: 0xa0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_af28,
        ret: 0x0011_1484,
        off: 0xb0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_91a8,
        ret: 0x0011_1494,
        off: 0x110,
        cycles: 2,
        tail: true,
    },
];

/// `RiderBase_PostUpdateMainState` (0x1114a0): the post-update handler per
/// main state.
pub(crate) const POST_CASES: [StateCase; 6] = [
    StateCase {
        handler: 0x0013_f178,
        ret: 0x0011_14dc,
        off: 0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_9c88,
        ret: 0x0011_14ec,
        off: 0x20,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_6ee0,
        ret: 0x0011_14fc,
        off: 0x30,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_6978,
        ret: 0x0011_150c,
        off: 0xa0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_bfa8,
        ret: 0x0011_151c,
        off: 0xb0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_9528,
        ret: 0x0011_152c,
        off: 0x110,
        cycles: 2,
        tail: true,
    },
];

/// `RiderBase_HandleSubStateInput` (0x111728): the input handler per sub
/// state.
pub(crate) const SUB_CASES: [StateCase; 13] = [
    StateCase {
        handler: 0x0013_1620,
        ret: 0x0011_1764,
        off: 0x1c0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_fc80,
        ret: 0x0011_1774,
        off: 0x1d0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_e9b8,
        ret: 0x0011_1784,
        off: 0x1f0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_e778,
        ret: 0x0011_1794,
        off: 0x200,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_f730,
        ret: 0x0011_17a4,
        off: 0x210,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_3308,
        ret: 0x0011_17b4,
        off: 0x230,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_bf68,
        ret: 0x0011_17c4,
        off: 0x290,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_1d30,
        ret: 0x0011_17d4,
        off: 0x2b0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_cb68,
        ret: 0x0011_17e4,
        off: 0x2c0,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_f398,
        ret: 0x0011_17f4,
        off: 0x350,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0012_c678,
        ret: 0x0011_1804,
        off: 0x360,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_2a30,
        ret: 0x0011_1814,
        off: 0x370,
        cycles: 4,
        tail: false,
    },
    StateCase {
        handler: 0x0013_6508,
        ret: 0x0011_1824,
        off: 0x390,
        cycles: 2,
        tail: true,
    },
];

/// One of the state handler calls: `handler(this + off)`.
pub(crate) fn state_case_call(c: &mut Cpu, frame: Frame, case: StateCase) -> Flow {
    c.cycles += case.cycles;
    if case.off == 0 {
        c.g[A0][0] = c.g[A1][0];
    } else {
        c.g[A0][0] = sx(r32(c, A1).wrapping_add(case.off));
    }
    call_ptr(c, case.handler, case.ret)?;
    if case.tail {
        c.cycles += 1;
    }
    frame.restore_ra(c, 0);
    state_case_exit(c, frame);
    Ok(())
}

/// `sp += 0x10; jr ra` (0x111498 / 0x111530 / 0x111828).
pub(crate) fn state_case_exit(c: &mut Cpu, frame: Frame) {
    c.cycles += 2;
    frame.close(c);
}

/// `RiderBase_UpdateMainState` (0x111408): run the main-state update handler
/// of `rider->mMainState` (0xde0); states past the table do nothing.
pub fn rider_base_update_main_state(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x10 };
        update_main_state_at(c, frame, c.pc)
    })
}

pub(crate) fn update_main_state_at(c: &mut Cpu, frame: Frame, pc: u32) -> Flow {
    match pc {
        0x0011_1408 => {
            c.cycles += 7;
            Frame::open(c, 0x10);
            c.g[A1][0] = c.g[A0][0];
            frame.save_ra(c, 0);
            c.g[V1][0] = Addr(p(r32(c, A1), 0xde0)).lw(c);
            c.g[V0][0] = (c.g[V1][0] < 6) as u64;
            let in_table = c.g[V0][0] != 0;
            c.g[V0][0] = 0x0045_0000;
            if in_table {
                update_main_state_table(c, frame)
            } else {
                // Not in the table: the `+1` tail and the epilogue.
                c.cycles += 1;
                frame.restore_ra(c, 0);
                state_case_exit(c, frame);
                Ok(())
            }
        }
        0x0011_1424 => update_main_state_table(c, frame),
        0x0011_143c => state_case_call(c, frame, UPDATE_CASES[0]),
        0x0011_144c => state_case_call(c, frame, UPDATE_CASES[1]),
        0x0011_145c => state_case_call(c, frame, UPDATE_CASES[2]),
        0x0011_146c => state_case_call(c, frame, UPDATE_CASES[3]),
        0x0011_147c => state_case_call(c, frame, UPDATE_CASES[4]),
        0x0011_148c => state_case_call(c, frame, UPDATE_CASES[5]),
        0x0011_1494 => {
            c.cycles += 1;
            frame.restore_ra(c, 0);
            state_case_exit(c, frame);
            Ok(())
        }
        0x0011_1498 => {
            state_case_exit(c, frame);
            Ok(())
        }
        other => {
            c.jump_out(other, 0x0011_1408, 0x0011_14a0);
            Ok(())
        }
    }
}

/// The jump-table read at 0x111424 (`0x450000 + 0x6b50 + state * 4`).
pub(crate) fn update_main_state_table(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V1][0] = shl32_2(c.g[V1][0], 2);
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x6b50));
    c.g[V1][0] = add32_2(c.g[V1][0], c.g[V0][0]);
    c.g[A0][0] = Addr(r32(c, V1)).lw(c);
    match r32(c, A0) {
        0x0011_143c => state_case_call(c, frame, UPDATE_CASES[0]),
        0x0011_144c => state_case_call(c, frame, UPDATE_CASES[1]),
        0x0011_145c => state_case_call(c, frame, UPDATE_CASES[2]),
        0x0011_146c => state_case_call(c, frame, UPDATE_CASES[3]),
        0x0011_147c => state_case_call(c, frame, UPDATE_CASES[4]),
        0x0011_148c => state_case_call(c, frame, UPDATE_CASES[5]),
        t => {
            c.jump_out(t, 0x0011_1408, 0x0011_14a0);
            Ok(())
        }
    }
}

/// `RiderBase_PostUpdateMainState` (0x1114a0): run the main-state
/// post-update handler of `rider->mMainState` (0xde0).
pub fn rider_base_post_update_main_state(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x10 };
        post_main_state_at(c, frame, c.pc)
    })
}

pub(crate) fn post_main_state_at(c: &mut Cpu, frame: Frame, pc: u32) -> Flow {
    match pc {
        0x0011_14a0 => {
            c.cycles += 7;
            Frame::open(c, 0x10);
            c.g[A1][0] = c.g[A0][0];
            frame.save_ra(c, 0);
            c.g[V1][0] = Addr(p(r32(c, A1), 0xde0)).lw(c);
            c.g[V0][0] = (c.g[V1][0] < 6) as u64;
            let in_table = c.g[V0][0] != 0;
            c.g[V0][0] = 0x0045_0000;
            if in_table {
                post_main_state_table(c, frame)
            } else {
                c.cycles += 1;
                frame.restore_ra(c, 0);
                state_case_exit(c, frame);
                Ok(())
            }
        }
        0x0011_14bc => post_main_state_table(c, frame),
        0x0011_14d4 => state_case_call(c, frame, POST_CASES[0]),
        0x0011_14e4 => state_case_call(c, frame, POST_CASES[1]),
        0x0011_14f4 => state_case_call(c, frame, POST_CASES[2]),
        0x0011_1504 => state_case_call(c, frame, POST_CASES[3]),
        0x0011_1514 => state_case_call(c, frame, POST_CASES[4]),
        0x0011_1524 => state_case_call(c, frame, POST_CASES[5]),
        0x0011_152c => {
            c.cycles += 1;
            frame.restore_ra(c, 0);
            state_case_exit(c, frame);
            Ok(())
        }
        0x0011_1530 => {
            state_case_exit(c, frame);
            Ok(())
        }
        other => {
            c.jump_out(other, 0x0011_14a0, 0x0011_1538);
            Ok(())
        }
    }
}

/// The jump-table read at 0x1114bc (`0x450000 + 0x6b70 + state * 4`).
pub(crate) fn post_main_state_table(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V1][0] = shl32_2(c.g[V1][0], 2);
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x6b70));
    c.g[V1][0] = add32_2(c.g[V1][0], c.g[V0][0]);
    c.g[A0][0] = Addr(r32(c, V1)).lw(c);
    match r32(c, A0) {
        0x0011_14d4 => state_case_call(c, frame, POST_CASES[0]),
        0x0011_14e4 => state_case_call(c, frame, POST_CASES[1]),
        0x0011_14f4 => state_case_call(c, frame, POST_CASES[2]),
        0x0011_1504 => state_case_call(c, frame, POST_CASES[3]),
        0x0011_1514 => state_case_call(c, frame, POST_CASES[4]),
        0x0011_1524 => state_case_call(c, frame, POST_CASES[5]),
        t => {
            c.jump_out(t, 0x0011_14a0, 0x0011_1538);
            Ok(())
        }
    }
}

/// `RiderBase_HandleSubStateInput` (0x111728): hand the input to the
/// sub-state handler of `rider->mSubState` (0xde4).
pub fn rider_base_handle_sub_state_input(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x10 };
        sub_state_input_at(c, frame, c.pc)
    })
}

pub(crate) fn sub_state_input_at(c: &mut Cpu, frame: Frame, pc: u32) -> Flow {
    match pc {
        0x0011_1728 => {
            c.cycles += 7;
            Frame::open(c, 0x10);
            c.g[A2][0] = c.g[A0][0];
            frame.save_ra(c, 0);
            c.g[V1][0] = Addr(p(r32(c, A2), 0xde4)).lw(c);
            c.g[V0][0] = (c.g[V1][0] < 14) as u64;
            let in_table = c.g[V0][0] != 0;
            c.g[V0][0] = 0x0045_0000;
            if in_table {
                sub_state_input_table(c, frame)
            } else {
                c.cycles += 1;
                frame.restore_ra(c, 0);
                state_case_exit(c, frame);
                Ok(())
            }
        }
        0x0011_1744 => sub_state_input_table(c, frame),
        0x0011_175c => sub_case_call(c, frame, 0),
        0x0011_176c => sub_case_call(c, frame, 1),
        0x0011_177c => sub_case_call(c, frame, 2),
        0x0011_178c => sub_case_call(c, frame, 3),
        0x0011_179c => sub_case_call(c, frame, 4),
        0x0011_17ac => sub_case_call(c, frame, 5),
        0x0011_17bc => sub_case_call(c, frame, 6),
        0x0011_17cc => sub_case_call(c, frame, 7),
        0x0011_17dc => sub_case_call(c, frame, 8),
        0x0011_17ec => sub_case_call(c, frame, 9),
        0x0011_17fc => sub_case_call(c, frame, 10),
        0x0011_180c => sub_case_call(c, frame, 11),
        0x0011_181c => sub_case_call(c, frame, 12),
        0x0011_1824 => {
            c.cycles += 1;
            frame.restore_ra(c, 0);
            state_case_exit(c, frame);
            Ok(())
        }
        0x0011_1828 => {
            state_case_exit(c, frame);
            Ok(())
        }
        other => {
            c.jump_out(other, 0x0011_1728, 0x0011_1830);
            Ok(())
        }
    }
}

/// The sub-state input call; the sub-object is at `rider + off` and `a1`
/// (the pad state) is passed through.
pub(crate) fn sub_case_call(c: &mut Cpu, frame: Frame, i: usize) -> Flow {
    let case = SUB_CASES[i];
    c.cycles += case.cycles;
    c.g[A0][0] = sx(r32(c, A2).wrapping_add(case.off));
    call_ptr(c, case.handler, case.ret)?;
    if case.tail {
        c.cycles += 1;
    }
    frame.restore_ra(c, 0);
    state_case_exit(c, frame);
    Ok(())
}

/// The jump-table read at 0x111744 (`0x450000 + 0x6c10 + state * 4`).
pub(crate) fn sub_state_input_table(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 6;
    c.g[V1][0] = shl32_2(c.g[V1][0], 2);
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(0x6c10));
    c.g[V1][0] = add32_2(c.g[V1][0], c.g[V0][0]);
    c.g[A0][0] = Addr(r32(c, V1)).lw(c);
    match r32(c, A0) {
        0x0011_175c => sub_case_call(c, frame, 0),
        0x0011_176c => sub_case_call(c, frame, 1),
        0x0011_177c => sub_case_call(c, frame, 2),
        0x0011_178c => sub_case_call(c, frame, 3),
        0x0011_179c => sub_case_call(c, frame, 4),
        0x0011_17ac => sub_case_call(c, frame, 5),
        0x0011_17bc => sub_case_call(c, frame, 6),
        0x0011_17cc => sub_case_call(c, frame, 7),
        0x0011_17dc => sub_case_call(c, frame, 8),
        0x0011_17ec => sub_case_call(c, frame, 9),
        0x0011_17fc => sub_case_call(c, frame, 10),
        0x0011_180c => sub_case_call(c, frame, 11),
        0x0011_181c => sub_case_call(c, frame, 12),
        // The table's 14th slot (sub states 13..) points at the function's
        // `+1`-cycle tail block, which the original's `switch` accepts too.
        0x0011_1824 => {
            c.cycles += 1;
            frame.restore_ra(c, 0);
            state_case_exit(c, frame);
            Ok(())
        }
        t => {
            c.jump_out(t, 0x0011_1728, 0x0011_1830);
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Computer riders.

// ---------------------------------------------------------------------------
// Boost.

/// `void Rider_AddBoost(Rider* self, float amt, uint mask)` (0x10e098): add to
/// the boost meter (clamped to 0..1), tick the boost HUD timer and, when the
/// meter fills, start the 20-second boost countdown.
pub fn rider_add_boost(c: &mut Cpu) {
    c.cycles += 12;
    let frame = Frame::open(c, 0x40);
    c.g[V0][0] = 3;
    frame.save(c, S0, 0x20);
    frame.save(c, S1, 0x10);
    c.g[S0][0] = c.g[A0][0];
    frame.save_fpr(c, 20, 0x30);
    c.g[S1][0] = c.g[A1][0];
    frame.save_ra(c, 0);
    frame.save_fpr(c, 21, 0x38);
    let this = r32(c, S0);
    c.g[V1][0] = c.lw(p(this, rider::BOOST_STATE));
    let no_hud = c.g[V1][0] == c.g[V0][0];
    c.mov_s(20, 12);
    if !no_hud {
        c.cycles += 5;
        c.mtc1(0, 21);
        c.c_eq_s(20, 21);
        if c.fcc() {
            return rider_add_boost_leave_early(c, &frame);
        }
        c.cycles += 3;
        c.c_lt_s(21, 20);
        if c.fcc() {
            // Adding boost: report the character stat and require the mask.
            c.cycles += 13;
            if call_ptr(c, callee::BE_LIBRARY_GET_INSTANCE_2, 0x0010_e0f0).is_err() {
                return;
            }
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 3;
            if call_ptr(c, callee::BE_LIBRARY_GET_INTERFACE, 0x0010_e0fc).is_err() {
                return;
            }
            c.g[A1][0] = c.lw(p(this, rider::CHAR_ID));
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = c.lw(p(this, rider::CHAR_COMP));
            if call_ptr(c, callee::BE_CHAR_ATTRIB_FACTOR, 0x0010_e10c).is_err() {
                return;
            }
            c.g[V0][0] = c.lw(p(this, rider::BOOST_MASK));
            c.g[V0][0] = c.g[S1][0] & c.g[V0][0];
            if c.g[V0][0] == 0 {
                return rider_add_boost_leave_early(c, &frame);
            }
        }
    } else {
        // `state == 3` returns without touching the meter (`break 'b_10e208`).
        return rider_add_boost_leave_late(c, &frame);
    }
    // Common tail of the meter update.
    c.cycles += 15;
    if call_ptr(c, callee::AUDIO_GET_INSTANCE, 0x0010_e124).is_err() {
        return;
    }
    c.lwc1(12, p(this, rider::BOOST_2));
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = c.g[S0][0];
    c.g[RA][0] = sx(0x0010_e138);
    c.mov_s(13, 20);
    if call_ptr(c, callee::AUDIO_RESET_BOOST_PITCH, 0x0010_e138).is_err() {
        return;
    }
    c.lwc1(0, p(this, rider::BOOST_2));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 1);
    c.add_s(0, 0, 20);
    c.c_le_s(21, 0);
    let below = !c.fcc();
    c.mov_s(2, 21);
    if !below {
        c.cycles += 1;
        c.min_s(2, 0, 1);
    }
    // Clamped meter value in f2.
    'meter: {
        c.cycles += 4;
        c.c_eq_s(2, 1);
        let full = !c.fcc();
        c.swc1(2, p(this, rider::BOOST_2));
        if full {
            break 'meter;
        }
        c.cycles += 3;
        c.c_lt_s(21, 20);
        if !c.fcc() {
            break 'meter;
        }
        c.cycles += 3;
        c.g[V0][0] = c.lw(p(this, rider::BOOST_FLAG));
        if c.g[V0][0] == 0 {
            break 'meter;
        }
        // Start the timed boost event once, then run the countdown.
        'timer: {
            c.cycles += 5;
            c.lwc1(0, p(this, rider::BOOST_TIMER));
            c.c_eq_s(0, 21);
            let running = !c.fcc();
            c.mov_s(12, 21);
            if running {
                break 'timer;
            }
            c.cycles += 3;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = 5;
            if callee::SET_TIMED_EVENT.call(c, 0x0010_e1a4).is_err() {
                return;
            }
        }
        c.cycles += 3;
        c.g[V0][0] = c.lw(p(this, rider::BOOST_COUNT));
        if (c.g[V0][0] as i64) > 0 {
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
        } else {
            c.cycles += 4;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
            c.sw(p(this, rider::BOOST_COUNT), c.g[V0][0]);
            c.g[V0][0] = c.lw(p(this, rider::BOOST_COUNT));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
        }
        c.cycles += 3;
        c.g[V0][0] = (c.g[V0][0] < 9) as u64;
        if c.g[V0][0] == 0 {
            return rider_add_boost_leave_early(c, &frame);
        }
        c.cycles += 5;
        c.lwc1(0, p(this, rider::BOOST_TIMER));
        c.g[AT][0] = 0x41a0_0000;
        c.mtc1(1, 1);
        c.max_s(0, 0, 1);
        c.cycles += 1;
        c.swc1(0, p(this, rider::BOOST_TIMER));
        return rider_add_boost_leave_late(c, &frame);
    }
    // Not full: the meter drains to zero while boost is being removed.
    c.cycles += 5;
    c.mtc1(0, 0);
    c.c_lt_s(20, 0);
    if !c.fcc() {
        return rider_add_boost_leave_early(c, &frame);
    }
    c.cycles += 4;
    c.g[V0][0] = c.lw(p(this, rider::BOOST_COUNT));
    c.g[V0][0] = ((c.g[V0][0] as i64) < 10) as u64;
    if c.g[V0][0] != 0 {
        c.cycles += 1;
        c.swc1(0, p(this, rider::BOOST_TIMER));
        return rider_add_boost_leave_late(c, &frame);
    }
    rider_add_boost_leave_early(c, &frame);
}

/// `lq s0; jr ra` epilogue of [`rider_add_boost`] (the path that restores s0
/// itself).
#[inline(always)]
pub(crate) fn rider_add_boost_leave_early(c: &mut Cpu, frame: &Frame) {
    let a = frame.at(c, 0x20);
    c.lq(16, a);
    rider_add_boost_finish(c, frame);
}

/// The `break 'b_10e208` epilogue of [`rider_add_boost`]: one extra cycle
/// charged for the restore of s0.
#[inline(always)]
pub(crate) fn rider_add_boost_leave_late(c: &mut Cpu, frame: &Frame) {
    c.cycles += 1;
    let a = frame.at(c, 0x20);
    c.lq(16, a);
    rider_add_boost_finish(c, frame);
}

#[inline(always)]
pub(crate) fn rider_add_boost_finish(c: &mut Cpu, frame: &Frame) {
    c.cycles += 6;
    frame.restore(c, S1, 0x10);
    frame.restore_ra(c, 0);
    frame.restore_fpr(c, 21, 0x38);
    frame.restore_fpr(c, 20, 0x30);
    frame.close(c);
}

/// `__builtin_delete` (operator delete, 0x317e50): the destructors call it
/// through the function table.
pub(crate) const DELETE: u32 = 0x0031_7e50;

// ---------------------------------------------------------------------------
// Destructors sharing the `if (flags & 1) delete this` shape.

/// `if (flags & 1) operator delete(this)` — the four destructors below.
pub(crate) fn delete_if_flag(c: &mut Cpu, ret: u32) -> Flow {
    c.cycles += 4;
    let frame = Frame::open(c, 0x10);
    c.g[A1][0] = c.g[A1][0] & 0x1;
    let free = c.g[A1][0] != 0;
    frame.save_ra(c, 0);
    if free {
        c.cycles += 2;
        call_ptr(c, DELETE, ret)?;
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Rider, AI, flags, BE singletons.

// ---------------------------------------------------------------------------
// Riders.

// ---------------------------------------------------------------------------
// Riders, camera and front end (s00-s02).

// ---------------------------------------------------------------------------
// Trivial leaves and syscall stubs.

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------
// RiderBase state transitions: five virtual enter/exit methods selected by the
// rider's current main-state id (`rider + 0xde0`, 0..5) through a `.rodata`
// table. The ports accept every `__entries` resume label.

// ---------------------------------------------------------------------------
// Rider fields used here (see docs/investigation/structs/rider.md).

/// The 8-byte jump descriptor copied in.
pub(crate) const R_JUMP_DESC: u32 = 0xf44;

// The jump descriptors the original copies live at `0x450000 - 0x30e0`
// (`0x43cf20`), at `+0x18` (selected) and at `+0x10` (default).

/// The VU0 macro sequence that writes the squared length of the vector
/// loaded into VF3 to the accumulator (`madd` into VF4) and its square root
/// into Q (`sqrt`); the original then reads Q with `cfc2 rt, vi22`.
#[inline]
pub(crate) fn vu0_length_sq(c: &mut Cpu) {
    use ssx3_ee_rt::vu0::{Src, W, Y, Z};
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
}

/// `ldl/ldr` an 8-byte descriptor at `src + lo` / `src + hi` into GPR `reg`,
/// then `sdl/sdr` it to the rider's jump descriptor (the `ldl`/`sdl` at +7,
/// the `ldr`/`sdr` at +0).
#[inline]
pub(crate) fn jump_desc_copy(c: &mut Cpu, reg: usize, src: u32, lo: u32, hi: u32) {
    c.ldl(reg, src.wrapping_add(lo));
    c.ldr(reg, src.wrapping_add(hi));
    let dst = (c.g[S0][0] as u32).wrapping_add(R_JUMP_DESC);
    c.sdl(reg, dst.wrapping_add(7));
    c.sdr(reg, dst);
}

// ---------------------------------------------------------------------------
// Rider FX.

// ---------------------------------------------------------------------------
// Rider difficulty.

/// `lh_2` (sign-extended).
#[inline(always)]
pub(crate) fn lh_2(c: &mut Cpu, a: u32) -> u64 {
    c.lh(a)
}

/// `sd`.
#[inline(always)]
pub(crate) fn sd(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

// ---------------------------------------------------------------------------
// Spin.

/// The AI's spin plan (fields of the `ComputerActorRider`).
pub(crate) mod spin {}

// ---------------------------------------------------------------------------
// The start gate and attacks (tick-rate T4: AI frame counter readers).

/// Fields read by `ThinkGate` and `FindAttackTarget`.
pub(crate) mod gate {}
#[cfg(test)]

/// The forced path reselect of `Rider_UpdateRaceProgress` and
/// `Rider_UpdateAIPathProgress` when 500 units off the path runs once a
/// second: `AI frame counter % period == 0`, period = 60 ticks at 60 Hz
/// (`li a1, 0x3c`), `rate` ticks otherwise.
pub(crate) fn reselect_period(c: &mut Cpu) -> u64 {
    crate::tick::ticks_from_frames60(c, 60) as u64
}

pub(crate) mod dist {}

pub(crate) mod attack_back {}

// ---------------------------------------------------------------------------
// ComputerActorRider_FindJumpMarker (0x10b980)

pub(crate) mod rider_relations {}

pub(crate) mod race_positions {}

// ---------------------------------------------------------------------------
// RiderBase_SaveState (0x111ac0)

// ---------------------------------------------------------------------------
// Rider_SelectAIPath (0x112a50, computer.cpp)

// ---------------------------------------------------------------------------
// Rider_SelectRacePath (0x1127f0)

// ---------------------------------------------------------------------------
// RiderBase_TriggerDynamicSpray (0x111aa0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// RiderBase_EnterSubState

// ---------------------------------------------------------------------------
// ComputerActorRider_GetPathClassWeight (0x10d870, ai/computer.cpp)

// ---------------------------------------------------------------------------
// RiderBase_ExitSubState.

// ---------------------------------------------------------------------------
// ComputerActorRider_PickUberTrick (0x10cf68)

pub(crate) mod rubber_band {}

pub(crate) mod target {}

pub(crate) mod path {}

// ---------------------------------------------------------------------------
// ComputerActorRider_PickRandomTrick (0x10cbe0)

// ----------------------------------------- ComputerActorRider_ComputeSteerFlat

// ----------------------------------------- ComputerActorRider_CruiseChaseRival

// -- ComputerActorRider_dtor ----------------------------------------------
//
// Register-level helpers: the destructor is gcc's virtual-inheritance
// boilerplate whose every register value can be seen by an event at one of
// its 42 loop heads (it is re-entered there), so it is written as the
// sequence of register operations the compiled code performs.

// ---------------------------------------------------------------------------
// ComputerActorRider ctor / Init / LoadState (0x108c80, 0x108e88, 0x10a8e8;
// all_in_one_ai.cpp `cComputer`)

// ---------------------------------------------------------------------------
// ComputerActorRider think handlers (0x10ad78, 0x10aed8, 0x10bc98)

// ---------------------------------------------------------------------------
// Computer rider difficulty.

// ---------------------------------------------------------------------------
// Rider-vs-rider hits.

// ---------------------------------------------------------------------------
// Rider sound-event virtuals.

// ---------------------------------------------------------------------------
// Rider event dispatch.

// ---------------------------------------------------------------------------
// ComputerActorRider_ScorePathBranch (0x10d410)

// Register-level instruction helpers for the constructor below (the
// compiled code is straight-line `addiu`/`lw`/`sw` over registers).
// -- Rider FX passes ---------------------------------------------------------------

// -- RiderBase_LoadState -------------------------------------------------------------------------
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::check;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::fill;
    use crate::difftest::put_vec;
    use crate::difftest::put_words;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::movie::movieplayer::tests::STUB;

    use ssx3_ee as ee;

    /// The `gp_2`-relative `.lit4` constants these functions read (a test
    /// machine's RAM starts empty; the game image holds them).
    pub(crate) fn literals(c: &mut Cpu) {
        put_words(c, GAME_GP - 0x2de8, &[0x5015_02f9, 0xd015_02f9]);
        // The angle-wrap pool around `gp_2 - 0x7d18`.
        put_words(
            c,
            GAME_GP - 0x7d18,
            &[
                0xbfc9_0fdb,
                0x3fc9_0fdb,
                0x4049_0fdb,
                0x4049_0fdb,
                0x3e22_f983,
                0x40c9_0fdb,
                0x3f86_0a93,
            ],
        );
        // 0.036 / 4.0086374
        put_words(c, GAME_GP - 0x7070, &[0x3d13_74bc, 0x4080_46c2]);
    }

    #[test]
    fn rider_base_update_main_state_matches() {
        check(
            ee::s00::f_00111408__generated,
            rider_base_update_main_state,
            200,
            &|c, seed| {
                rider_state_table_test(c, seed, 0x0011_1408, 0xde0, 0x0045_6b50, 0);
            },
        );
    }

    #[test]
    fn rider_base_post_update_main_state_matches() {
        check(
            ee::s00::f_001114a0__generated,
            rider_base_post_update_main_state,
            200,
            &|c, seed| {
                rider_state_table_test(c, seed, 0x0011_14a0, 0xde0, 0x0045_6b70, 0);
            },
        );
    }

    #[test]
    fn rider_base_handle_sub_state_input_matches() {
        check(
            ee::s00::f_00111728__generated,
            rider_base_handle_sub_state_input,
            200,
            &|c, seed| {
                rider_state_table_test(c, seed, 0x0011_1728, 0xde4, 0x0045_6c10, 0x0011_175c);
            },
        );
    }

    /// The shared setup of the three state tables: a rider whose state
    /// selects a table entry, and a table that either holds a real case
    /// entry (both sides dispatch into the function) or is empty (an
    /// indirect jump out, answered by the fake jump hook). Tail and
    /// epilogue block addresses are not usable here: the unwind-form
    /// generated body accepts every block label while the hand match only
    /// lists the case entries. Real case handlers that run away on
    /// fixture data are not usable either: `hit` is 0 for those tables.
    pub(crate) fn rider_state_table_test(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        state_off: u32,
        table: u32,
        hit: u32,
    ) {
        machine(c, seed, salt, 0);
        let rider = DATA;
        let states = [0u32, 1, 2, 3, 4, 5, 6, 13, 14, 0xffff_ffff];
        c.bus
            .write32(rider + state_off, states[(seed as usize) % states.len()]);
        let case = if seed % 3 == 0 { 0 } else { hit };
        put_words(c, table, &[case; 14]);
        c.pc = salt as u32;
        c.g[A0][0] = sx(rider);
    }

    // ------------------------------------------------------------------- riders

    #[test]
    fn rider_add_boost_matches() {
        check(
            ee::s00::f_0010e098__generated,
            rider_add_boost,
            240,
            &|c, seed| {
                let mut r = Rng(0x10e0_98 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                let this = DATA;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = 0xffff_ffff_ffff_ffff;
                // BELibrary singleton: a zeroed dummy object, else it loads from
                // disc forever.
                c.bus.write32(GAME_GP - 0x1f04, DATA + 0x800);
                // cBE_getInterface indexes a table at 0x5308a8; steer the index
                // into RAM and put a dummy interface (with a do-nothing method)
                // there.
                c.bus.write32(GAME_GP - 0x1efc, 0x03ec_bfd6);
                c.bus.write32(0x0083_0000, DATA + 0x900);
                c.bus.write32(DATA + 0x900, 0);
                c.bus.write32(DATA + 0x904, DATA + 0x940);
                c.bus.write16(DATA + 0x948, 0);
                c.bus.write32(DATA + 0x94c, STUB);
                let (state, amt, boost, timer, count, mask_field, flag) = match seed % 8 {
                    0 => (3, 0.5f32, 0.0f32, 0.0f32, 0u32, 0xffff_ffffu32, 1u32),
                    1 => (0, 0.0, 0.0, 0.0, 0, 0xffff_ffff, 1),
                    2 => (0, -0.5, 0.2, 0.0, 4, 0xffff_ffff, 1),
                    3 => (0, 0.5, 0.0, 0.0, 0, 0, 1),
                    4 => (0, 0.1, 0.2, 0.0, 0, 0xffff_ffff, 1),
                    5 => (0, 0.9, 0.5, 0.0, 5, 0xffff_ffff, 1),
                    6 => (0, 0.9, 0.5, 3.0, 10, 0xffff_ffff, 1),
                    _ => (0, -0.5, 0.2, 0.0, 20, 0xffff_ffff, 1),
                };
                c.bus.write32(this + rider::BOOST_STATE, state);
                c.bus.write32(this + rider::BOOST_2, boost.to_bits());
                c.bus.write32(this + rider::BOOST_TIMER, timer.to_bits());
                c.bus.write32(this + rider::BOOST_COUNT, count);
                c.bus.write32(this + rider::BOOST_MASK, mask_field);
                c.bus.write32(this + rider::BOOST_FLAG, flag);
                c.bus.write32(this + rider::CHAR_ID, r.next_u32());
                c.bus.write32(this + rider::CHAR_COMP, r.next_u32());
                c.bus.write32(this + 0x874, 0);
                c.f[12] = amt.to_bits();
            },
        );
    }

    // -----------------------------------------------------------------
    // Rider, AI, flags, BE singletons.

    // ------------------------------------------------------------- riders

    // ------------------------------------------------------------------
    // Riders, camera and front end.

    // ------------------------------------------- RiderBase enter/exit methods

    // ---------------------------------------------------------------- rider

    // Fixture addresses (well above the fake callees' returned pointers,
    // `DATA + (hash & 0x3fff0)`).
    pub(crate) const RIDER_2: u32 = DATA + 0x8_0000;

    pub(crate) const STATE: u32 = DATA + 0x8_1000;

    pub(crate) const MODEL: u32 = DATA + 0x8_2000;

    pub(crate) const WORLD: u32 = DATA + 0x8_5000;

    // ------------------------------------------------------- cruise follow

    pub(crate) const RIDER_ENTRY: u32 = DATA + 0x8_8000;

    pub(crate) const PMF: u32 = DATA + 0x8_9000;

    /// The cruise step's inputs: the rider (`a0`: model at `+0x18`, the
    /// marker/jump fields) and its control block (`a1`: flags at `+0`,
    /// steering at `+4`, model and rival slot at `+0x18`/`+0x80`). The AI
    /// manager (gp - 0x848 -> world -> game module -> AI) has a few riders
    /// whose `+0x6c0` path interface is a fake PMF, so the "is a jump on"
    /// answer comes from the test machine.
    pub(crate) fn cruise_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x107, 6);
        put_words(c, LOG_RESULTS, &[1, 2, 1, 3, 1, 1, 2, 1]);

        c.bus.write32(GAME_GP - 0x848, WORLD);
        c.bus.write32(WORLD + 0x84, WORLD + 0x100);
        c.bus.write32(WORLD + 0x100 + 0xc, WORLD + 0x200);
        c.bus.write32(WORLD + 0x200 + 0x28, WORLD + 0x300);
        let riders = if seed % 3 == 0 { 0 } else { 1 + seed % 3 };
        c.bus.write32(WORLD + 0x200 + 0x78, riders);
        c.bus.write32(WORLD + 0x200 + 0x7c, riders);
        c.bus.write32(WORLD + 0x200 + 8, r.next_u32() % 64);
        for i in 0..3u32 {
            let entry = RIDER_ENTRY + 0x100 * i;
            c.bus.write32(WORLD + 0x300 + 4 * i, entry);
            c.bus.write32(entry + 0x6c0, PMF);
            fill(c, &mut r, entry, 8);
        }
        c.bus.write16(PMF + 0x40, 0);
        c.bus.write32(PMF + 0x44, FAKE + 0x20);

        // The rider: model, marker distances, board press, jump state.
        c.bus.write32(RIDER_2 + 0x18, MODEL);
        c.bus.write32(RIDER_2 + 0xdf0, r.edge_f32());
        c.bus.write32(RIDER_2 + 0xdf8, r.edge_f32());
        c.bus.write32(RIDER_2 + 0xe40, r.next_u32() % 4);
        c.bus.write16(RIDER_2 + 0xf38, (r.next_u32() % 4) as u16);
        c.bus.write32(RIDER_2 + 0xe70, r.next_u32());
        // The control block: flags, steering byte, model, rival slot.
        c.bus.write32(STATE, r.next_u32() & !0x000c_0000);
        c.bus.write32(STATE + 0x4, r.next_u32());
        c.bus.write32(STATE + 0x18, MODEL);
        c.bus.write32(STATE + 0x80, r.next_u32() % 3);

        // The model: the marker list owner (a fake virtual at +0xab8), the
        // forward axis, the crouch distances and the steer-target corners.
        c.bus.write32(MODEL + 0xab8, 0);
        put_vec(
            c,
            MODEL + 0x1e0,
            [r.f32(100.0), r.f32(100.0), r.f32(100.0), 0],
        );
        c.bus.write32(MODEL + 0x4c0, r.f32(100.0));
        c.bus.write32(MODEL + 0x4c4, r.f32(100.0));
        c.bus.write32(MODEL + 0x2f0, r.f32(1000.0));
        c.bus.write32(MODEL + 0x2f8, r.f32(1000.0));
        c.bus.write32(MODEL + 0x110, r.edge_f32());
        c.bus.write32(MODEL + 0x490, r.edge_f32());
        c.bus.write32(MODEL + 0x4b0, r.edge_f32());

        c.g[A0][0] = RIDER_2 as u64;
        c.g[A1][0] = STATE as u64;
        c.pc = 0x0010_0680;
    }

    pub(crate) fn wb(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    // ------------------------------------------------------ rider FX reset

    // ---------------------------------------------------------- think spin

    // ------------------------------------------- start gate and attacks

    /// The forced path reselect off the path (`Rider_UpdateRaceProgress`,
    /// `Rider_UpdateAIPathProgress`: `now % period == 0`) runs once a
    /// second at every rate; at 60 the period is the original 0x3c.
    #[test]
    fn rider_path_reselect_period_follows_the_rate() {
        for hz in [60u32, 120, 240] {
            let mut c = crate::difftest::fresh();
            crate::tick::set_for_test(&mut c, hz);
            let period = reselect_period(&mut c);
            if hz == 60 {
                assert_eq!(period, 0x3c);
            }
            let per_10s = (0..hz * 10).filter(|t| *t as u64 % period == 0).count();
            assert_eq!(per_10s, 10, "{hz} Hz");
        }
    }

    // ------------------------------------------------ OverlapList_FindClosestContact

    /// Control block of the fake `OverlapList_CollideVolume`: a magic word
    /// (other tests' machines never have it, so their calls run the real
    /// body), the contact count and the template contacts to copy out.
    pub(crate) const FCC_CTRL: u32 = 0x00a0_0000;

    pub(crate) const FCC_MAGIC: u32 = 0xc011_1de5;

    /// `OverlapList_CollideVolume` for the fixture: copy `count` template
    /// contacts to `a2` and return the count (the real body needs a whole
    /// world of collision objects).
    pub(crate) fn fake_collide_volume(c: &mut Cpu) {
        if c.bus.read32(FCC_CTRL) != FCC_MAGIC {
            return fakes::fall_back(c, &FCC_PREV, ssx3_ee::s11::f_00333ef8__generated);
        }
        let count = c.bus.read32(FCC_CTRL + 4);
        let template = c.bus.read32(FCC_CTRL + 8);
        let out = c.g[A2][0] as u32;
        for i in 0..count * 0x20 {
            let w = c.bus.read32(template + 4 * i);
            c.bus.write32(out + 4 * i, w);
        }
        c.cycles += 40 + count as u64;
        c.g[V0][0] = count as u64;
        c.g[V1][0] = 0x1234;
        abi::ret(c);
    }

    /// What the slots of [`fake_collide_volume`] and [`fake_closest_point`]
    /// held before them.
    static FCC_PREV: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    static UDF_PREV: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// Hooks the gated fakes ([`fake_collide_volume`],
    /// [`fake_closest_point`]) in their callees' slots once for the whole
    /// test process: without their magic word in a machine's RAM they run
    /// what the slot held before, so other tests are unaffected (and no test
    /// restores a slot under another one running in parallel).
    pub(crate) fn install_fake_slots() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s11::OVERRIDE_00333EF8),
            fake_collide_volume,
            &FCC_PREV,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026A638),
            fake_closest_point,
            &UDF_PREV,
        );
    }

    // ------------------------------------------------ Rider_UpdateDistToFinish

    /// Control block of the fake `Path_GetClosestPointFrom`: magic word
    /// (other tests run the real body) and the distance along it returns.
    pub(crate) const UDF_CTRL: u32 = 0x00a1_0000;

    pub(crate) const UDF_MAGIC: u32 = 0x0d15_7f1e;

    /// `Path_GetClosestPointFrom` for the fixture: return the chosen
    /// distance along the path in f0 (the real one walks a course path).
    pub(crate) fn fake_closest_point(c: &mut Cpu) {
        if c.bus.read32(UDF_CTRL) != UDF_MAGIC {
            return fakes::fall_back(c, &UDF_PREV, ssx3_ee::s07::f_0026a638__generated);
        }
        c.f[0] = c.bus.read32(UDF_CTRL + 4);
        c.f[1] = 0x4000_0000;
        c.g[V0][0] = 0x55;
        c.cycles += 31;
        abi::ret(c);
    }

    // ------------------------------------------------------ AI_UpdateRiderRelations

    // ------------------------------------------------ RiderBase_EnterSubState

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    // -- 0x0010def0 ComputerActorRider_ComputeRubberBand ---------------------

    // ------------------------------------------------------ Rider_StartWipeout

    // -- ComputerActorRider_PickRandomTrick ----------------------------------
    //
    // slots: 8 AIrand, 9 cBE_getBE, 10 BELibrary_GetInterface,
    //        11 BEBAGTInt_GetTrickField0, 12 Rider_GetTrickSkillFactor,
    //        13 the per-trick field lookup.

    // ------------------------------------------------------------- rider

    use crate::difftest::events::driven;

    driven!(cad_generated_driven, ee::s00::f_00108fa8__generated);

    // ------------------------------------------- ComputerActorRider_ScorePathBranch

    /// The engine's size-class pool allocator (enabled through `gp + 0xdd8`)
    /// plus the dlmalloc arena the sub-constructors' allocations fall back
    /// to (the heap at 0x4ff250, backed by `DATA+0x40000..+0x80000`).
    pub(crate) fn rbc_test_allocator(c: &mut Cpu) {
        crate::difftest::fakes::test_allocator(c);
    }

    // -- Rider FX passes -------------------------------------------------------------

    // -- RiderBase_LoadState ---------------------------------------------------------------------
}
