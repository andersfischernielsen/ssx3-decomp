//! `src/object/debouncenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::Unwound;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::object::effectlink::GFX_MANAGER_GP;
pub(crate) use crate::game::object::effectlink::GFX_WORLD;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_43a8,
        crowd_man3d_group_create_meshes,
        "CrowdMan3d_GroupCreateMeshes",
    ),
    (
        0x0034_4800,
        crowd_man3d_group_free_meshes,
        "CrowdMan3d_GroupFreeMeshes",
    ),
    (
        0x0034_5320,
        spline_modifier_is_path_visible,
        "SplineModifier_IsPathVisible",
    ),
    (
        0x0034_4898,
        crowd_man3d_group_remove_section,
        "CrowdMan3d_GroupRemoveSection",
    ),
    (
        0x0034_4e18,
        crowd_man3d_group_render,
        "CrowdMan3d_GroupRender",
    ),
    (0x0034_30d0, conveyor_ctor_2_2, "Conveyor_ctor_2"),
    (0x0034_3130, conveyor_v42, "Conveyor_v42"),
    (0x0034_3588, conveyor_render, "Conveyor_Render"),
    (
        0x0034_4aa0,
        crowd_man3d_group_build_matrices,
        "CrowdMan3d_GroupBuildMatrices",
    ),
];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const GET_PLAYER_INSTANCE: Callee = Callee {
        addr: 0x0014_5970,
        f: ee::s01::f_00145970,
    };

    pub const GET_HUMAN_RIDER: Callee = Callee {
        addr: 0x0014_6e98,
        f: ee::s01::f_00146e98,
    };

    pub const GET_CHARACTER: Callee = Callee {
        addr: 0x0014_7398,
        f: ee::s01::f_00147398,
    };

    pub const GET_TRACK_PEAK: Callee = Callee {
        addr: 0x0014_4c78,
        f: ee::s01::f_00144c78,
    };

    /// `void cTransitionMan_Stop(cTransitionMan*)` (0x2e4578): ends the fade.
    pub const TRANSITION_MAN_STOP: Callee = Callee {
        addr: 0x002e_4578,
        f: ee::s09::cTransitionMan_Stop,
    };

    // Crowd / modifier nodes (shard 11).
}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Splines.

// Stages of `SplineModifier_EvalPathAtDistance` (the generated dispatcher's
// block labels; the two loop heads are re-entry points after an unwind).

/// The board-wake effect world (`D_004A5B80`, `gp+0x2a90`).
pub(crate) const BOARD_WAKE_WORLD: i32 = 0x2a90;

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A `lw` result as an address/value.
#[inline(always)]
pub(crate) fn lw32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

// ---------------------------------------------------------------------------
// MultiSplineModifier_DebugDrawPath.

// ---------------------------------------------------------------------------
// Crowd / modifier objects.

// ---------------------------------------------------------------------------
// World objects and particles.

// ---------------------------------------------------------------------------
// World and modifiers (s11).

// ---------------------------------------------------------------------------
// Particles, FX and world objects.

// ---------------------------------------------------------------------------
// `CrowdMan3d_GroupUpdate` (0x3449f0): advance the group's debounce clock,
// wrapping past the period, update every item's matrix, then rebuild the
// group's matrices.

// ---------------------------------------------------------------------------
// `Conveyor_ctor` (0x00343010).
//
// `void Conveyor::Conveyor(self, int, void* params, void* dir)`: build the
// world object, copy the eight direction bytes and tag the render flags.

// ---------------------------------------------------------------------------
// `CrowdMan3d_ctor` (0x00343a68).
//
// `void CrowdMan3d::CrowdMan3d(self)`: initialise the four crowd groups and
// their slot records and reset each group.

// ---------------------------------------------------------------------------
// Crowd meshes and playback teardown.

pub(crate) mod crowd3d {}

// ---------------------------------------------------------------------------
// CrowdMan3d_Update (0x3440c8)

/// The crowd manager's five groups (0x1f4 bytes each); a group whose id
/// (+8) is -1 is unused.
#[cfg(test)]
pub(crate) const CROWD_GROUP_SIZE: u32 = 0x1f4;

#[cfg(test)]
pub(crate) const CROWD_GROUP_ID: u32 = 0x8;

// ---------------------------------------------------------------------------
// CrowdMan3d_SaveState (0x3441a8)

/// CrowdMan3d: five crowd groups of 0x1f4 bytes; a group's id at +0x8 is
/// -1 when unused.
pub(crate) const CROWD_GROUP_SIZE_2: u32 = 0x1f4;

pub(crate) const CROWD_GROUP_ID_2: u32 = 0x8;

pub(crate) const CROWD_GROUPS_END: u32 = 5 * CROWD_GROUP_SIZE_2;

/// `void CrowdMan3d::SaveState(cStream* s)` (0x3441a8): for each of the five
/// crowd groups writes its id (`s->Write(&group->id, 4)`, re-read after the
/// call) and, for a used group (id != -1), the group itself
/// (`CrowdMan3d_GroupSave`). s0 = group, s1 = &group->id, s2 = stream,
/// s3 = -1, s4 = end.
pub fn crowd_man3d_save_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x50);
        frame.save(c, S3, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x40);
        c.g[S3][0] = u64::MAX;
        frame.save(c, S2, 0x30);
        frame.save(c, S4, 0x10);
        c.g[S2][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[S4][0] = sx((c.g[S0][0] as u32).wrapping_add(CROWD_GROUPS_END));
        c.g[S1][0] = sx((c.g[A0][0] as u32).wrapping_add(CROWD_GROUP_ID_2));
        loop {
            // s->Write(&group->id, 4)
            c.cycles += 10;
            let stream = c.g[S2][0] as u32;
            let vt = c.lw(stream);
            c.g[V0][0] = vt;
            c.g[A1][0] = c.g[S1][0];
            c.g[A2][0] = 0x4;
            c.g[A0][0] = c.lh((vt as u32).wrapping_add(0x8));
            c.g[V1][0] = c.lw((vt as u32).wrapping_add(0xc));
            let write = c.g[V1][0] as u32;
            c.g[A0][0] = sx(stream.wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, write, 0x0034_41fc)?;
            let id = c.lw((c.g[S0][0] as u32).wrapping_add(CROWD_GROUP_ID_2));
            c.g[V0][0] = id;
            c.g[A0][0] = c.g[S0][0];
            if id != c.g[S3][0] {
                c.cycles += 2;
                c.g[A1][0] = c.g[S2][0];
                Callee {
                    addr: 0x0034_4fc0,
                    f: ee::s11::CrowdMan3d_GroupSave,
                }
                .call(c, 0x0034_4210)?;
            }
            c.cycles += 4;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(CROWD_GROUP_SIZE_2));
            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S4][0] as i64)) as u64;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(CROWD_GROUP_SIZE_2));
            if c.g[V0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0034_41e0);
            }
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Callees.

/// `EA_MemAllocNamed` (0x317d70; the generator emitted `call_indirect`).
pub(crate) const OC327_EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;

// ---------------------------------------------------------------------------
// Debounce nodes.

// ---------------------------------------------------------------------------
// SplineModifier_InitPath (0x3451c0).

/// `World_GetInstance()` (`gp + 0x16c8`, the instance cell); the test's
/// fixture sets it.
#[allow(dead_code)]
pub(crate) const SPLINE_INIT_GP_INSTANCE: u32 = 0x16c8;

/// `cSpline_calcLength` for a `cTrack`: the spline object is at node + 0x68,
/// its key count at +0x20 and its current key at +0x24 (the test's fixture
/// builds that node).
#[allow(dead_code)]
pub(crate) const SPLINE_INIT_SPLINE: u32 = 0x68;

/// `EA_MemFree` (0x317e98), called with the block to free in `a0`.
pub(crate) const OC585_MEM_FREE: u32 = 0x0031_7e98;

/// `void CrowdMan3d_GroupFreeMeshes(CrowdGroup* g)` (0x344800): frees a
/// group's mesh records and their block.
///
/// The `+0x1ec` word points at an array of 0xd0-byte records, and the word
/// before the array is the record count. Each record's `+0x84` word points
/// at a vtable whose `+0xc` word is a function called with the record
/// address plus the halfword at vtable `+8`. Then the `+0x1e8` block is
/// freed with `EA_MemFree`; both words are cleared.
pub fn crowd_man3d_group_free_meshes(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S1, 0x10);
        frame.save(c, S0, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x1ec)).lw(c);
        c.g[V0][0] = 0xd0;
        if c.g[A1][0] != 0 {
            c.cycles += 5;
            c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_sub(0x10)).lw(c);
            c.mult(0, 4, 3, 2);
            c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            if c.g[A1][0] == c.g[S0][0] {
                c.g[A0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x1ec)).lw(c);
            } else {
                c.cycles += 1;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xd0));
                loop {
                    c.cycles += 9;
                    c.g[A1][0] = 0;
                    c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x84)).lw(c);
                    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x8)).lh(c);
                    c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xc)).lw(c);
                    let target = c.g[V1][0] as u32;
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x0034_4850)?;
                    c.g[V0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x1ec)).lw(c);
                    let again = c.g[V0][0] != c.g[S0][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xd0));
                    if again {
                        if event_due(c) {
                            deliver_event_here(c, 0x0034_4838);
                        }
                        continue;
                    }
                    c.cycles += 1;
                    c.g[A0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x1ec)).lw(c);
                    break;
                }
            }
            c.cycles += 2;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x10));
            call_ptr(c, OC585_MEM_FREE, 0x0034_4868)?;
        }
        c.cycles += 3;
        c.g[A0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x1e8)).lw(c);
        if c.g[A0][0] == 0 {
            Addr((c.g[S1][0] as u32).wrapping_add(0x1e8)).sw(c, 0);
        } else {
            c.cycles += 3;
            call_ptr(c, OC585_MEM_FREE, 0x0034_487c)?;
            Addr((c.g[S1][0] as u32).wrapping_add(0x1e8)).sw(c, 0);
        }
        c.cycles += 6;
        Addr((c.g[S1][0] as u32).wrapping_add(0x1ec)).sw(c, 0);
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

/// `SplineModifier_IsPathVisible` (0x345320), `cSpline_isVisible`: the path's
/// box is `self->get()`'s bounds; the graphics manager's cull test (vtable
/// slot 93) on the two box corners, and its view call (slot 43), decide the
/// result: `cull != 1`.
pub fn spline_modifier_is_path_visible(c: &mut Cpu) {
    guest(c, is_path_visible);
}

pub(crate) fn is_path_visible(c: &mut Cpu) -> Flow {
    c.cycles += 17;
    let frame = Frame::open(c, 0xb0);
    let stk = sp(c);
    let slot = |off: u32| stk.wrapping_add(off);
    frame.save(c, S0, 0xa0);
    frame.save(c, S1, 0x90);
    frame.save(c, S2, 0x80);
    frame.save(c, S3, 0x70);
    frame.save_ra(c, 0x60);
    c.g[S0][0] = c.g[A0][0];
    call_ptr(c, 0x002d_1bd8, 0x0034_5340)?;

    // bounds[0] (a box pointer), the self word, and the flag-table entry.
    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
    c.g[S0][0] = Addr(c.g[S0][0] as u32).lw(c);
    c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(8)).lw(c);
    c.g[V0][0] = c.g[S0][0] & 0xff;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
    let entry_empty = c.g[V1][0] == 0;
    c.g[V0][0] = sx((c.g[S0][0] as u32) >> 8);
    let listed = if entry_empty {
        false
    } else {
        c.cycles += 7;
        c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x44)).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
        c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
        let nonzero = c.g[V0][0] != 0;
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        nonzero
    };
    if !listed {
        c.cycles += 1;
        c.g[V0][0] = 0;
    }

    // The main path (also reached with v0 = 0 above): read the box corners
    // from v0 + 4.., and call the graphics manager.
    c.cycles += 42;
    let p = c.g[V0][0] as u32;
    c.lwc1(0, p.wrapping_add(4));
    c.g[S2][0] = sx(slot(0x20));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 2);
    c.g[S3][0] = sx(slot(0x10));
    c.swc1(0, stk);
    c.g[A0][0] = c.g[S2][0];
    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(GFX_MANAGER_GP)).lw(c);
    c.lwc1(0, p.wrapping_add(8));
    c.swc1(0, slot(4));
    c.lwc1(1, p.wrapping_add(0xc));
    c.swc1(2, slot(0xc));
    c.swc1(1, slot(8));
    c.lwc1(0, p.wrapping_add(0x10));
    c.swc1(0, slot(0x10));
    c.lwc1(1, p.wrapping_add(0x14));
    c.swc1(1, slot(0x14));
    c.lwc1(0, p.wrapping_add(0x18));
    c.swc1(2, slot(0x1c));
    c.swc1(0, slot(0x18));
    c.g[S0][0] = Addr((c.g[V1][0] as u32).wrapping_add(GFX_WORLD)).lw(c);
    c.g[S1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x2e8)).lh(c);
    c.g[A1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x158)).lh(c);
    c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x15c)).lw(c);
    c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S1][0] as u32));
    let cull = c.g[V0][0] as u32;
    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
    call_ptr(c, cull, 0x0034_53f0)?;
    c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x2ec)).lw(c);
    c.g[A0][0] = c.g[S1][0];
    c.g[A2][0] = c.g[S3][0];
    c.g[A3][0] = c.g[S2][0];
    let view = c.g[V0][0] as u32;
    c.g[A1][0] = c.g[SP][0];
    call_ptr(c, view, 0x0034_5408)?;

    c.g[V0][0] ^= 1;
    frame.restore(c, S0, 0xa0);
    frame.restore(c, S1, 0x90);
    c.g[V0][0] = (0u64 < c.g[V0][0]) as u64;
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore_ra(c, 0x60);
    frame.close(c);
    Ok(())
}

/// `CrowdMan3d_GroupCreateMeshes` (0x003443a8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn crowd_man3d_group_create_meshes(c: &mut Cpu) {
    if c.pc != 0x003443a8 {
        return crowd_man3d_group_create_meshes_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x003443a8;
        loop {
            match pc {
                0x003443a8 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[RA][0] = sx(0x003443dc);
                    c.g[S2][0] = c.g[A0][0];
                    call_ptr(c, 0x002d1bd8, 0x003443dc)?;
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                    if c.g[V1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                        pc = 0x00344408;
                        continue;
                    }
                    pc = 0x00344400;
                    continue;
                }
                0x00344400 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[FP][0] = 0u64;
                    if t {
                        pc = 0x0034442c;
                        continue;
                    }
                    pc = 0x00344408;
                    continue;
                }
                0x00344408 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        pc = 0x00344428;
                        continue;
                    }
                    pc = 0x00344424;
                    continue;
                }
                0x00344424 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x00344428;
                    continue;
                }
                0x00344428 => {
                    c.cycles += 1;
                    c.g[FP][0] = c.g[V0][0];
                    pc = 0x0034442c;
                    continue;
                }
                0x0034442c => {
                    c.cycles += 16;
                    c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x80));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0x490000;
                    c.g[A2][0] = 0x20000000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x1f0), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x18a8));
                    c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                    c.g[A3][0] = 0u64;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1e8));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x14));
                    c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x1e0));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x00344464);
                    c.g[A0][0] = sx((c.g[S0][0] as u32) << 6);
                    call_ptr(c, 0x00317e30, 0x00344464)?;
                    let t = c.g[S0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x00344470;
                        continue;
                    }
                    pc = 0x0034446c;
                    continue;
                }
                0x0034446c => {
                    c.cycles += 1;
                    c.g[A0][0] = 0xffffffffffffffff;
                    pc = 0x00344470;
                    continue;
                }
                0x00344470 => {
                    c.cycles += 7;
                    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                    c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x10c), 0u64);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x003444bc;
                        continue;
                    }
                    pc = 0x0034448c;
                    continue;
                }
                0x0034448c => {
                    c.cycles += 1;
                    pc = 0x00344490;
                    continue;
                }
                0x00344490 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                        pc = 0x003444ac;
                        continue;
                    }
                    pc = 0x0034449c;
                    continue;
                }
                0x0034449c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x10c), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    pc = 0x003444ac;
                    continue;
                }
                0x003444ac => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                    if t {
                        if back_edge_unwinds(c, 0x00344490) {
                            return Ok(());
                        }
                        pc = 0x00344490;
                        continue;
                    }
                    pc = 0x003444bc;
                    continue;
                }
                0x003444bc => {
                    c.cycles += 3;
                    c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    let t = c.g[S1][0] == 0u64;
                    c.g[A0][0] = 0xd0;
                    if t {
                        pc = 0x0034453c;
                        continue;
                    }
                    pc = 0x003444c8;
                    continue;
                }
                0x003444c8 => {
                    c.cycles += 13;
                    c.g[A1][0] = 0x490000;
                    c.mult(0, 4, 17, 4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1898));
                    c.g[A2][0] = 0x20000000;
                    c.g[A3][0] = 0u64;
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1ec));
                    c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    c.g[RA][0] = sx(0x003444ec);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e30, 0x003444ec)?;
                    c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sw(c.g[V0][0] as u32, c.g[S1][0]);
                    let t = c.g[S1][0] == 0u64;
                    c.g[S0][0] = c.g[S4][0];
                    if t {
                        pc = 0x00344534;
                        continue;
                    }
                    pc = 0x003444fc;
                    continue;
                }
                0x003444fc => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = 0x490000;
                    c.g[S6][0] = sx((c.g[V0][0] as u32).wrapping_add(0xaf0));
                    c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0xad0));
                    c.g[S1][0] = 0xffffffffffffffff;
                    pc = 0x00344510;
                    continue;
                }
                0x00344510 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0034451c);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x84), c.g[S6][0]);
                    Callee {
                        addr: 0x003513d0,
                        f: ee::s11::IntersectInfo_Clear,
                    }
                    .call(c, 0x0034451c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x84), c.g[S5][0]);
                    c.g[RA][0] = sx(0x0034452c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003612c0, 0x0034452c)?;
                    let t = c.g[S3][0] != c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xd0));
                    if t {
                        if back_edge_unwinds(c, 0x00344510) {
                            return Ok(());
                        }
                        pc = 0x00344510;
                        continue;
                    }
                    pc = 0x00344534;
                    continue;
                }
                0x00344534 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw(c.g[S7][0] as u32, c.g[S4][0]);
                    if t {
                        pc = 0x00344540;
                        continue;
                    }
                    pc = 0x0034453c;
                    continue;
                }
                0x0034453c => {
                    c.cycles += 1;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x1ec), 0u64);
                    pc = 0x00344540;
                    continue;
                }
                0x00344540 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                    c.g[S0][0] = 0u64;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[S1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0034458c;
                        continue;
                    }
                    pc = 0x00344554;
                    continue;
                }
                0x00344554 => {
                    c.cycles += 1;
                    c.g[S3][0] = 0u64;
                    pc = 0x00344558;
                    continue;
                }
                0x00344558 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));

                    if c.g[A1][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                        pc = 0x00344578;
                        continue;
                    }
                    pc = 0x00344564;
                    continue;
                }
                0x00344564 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ec));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S3][0] as u32));
                    c.g[RA][0] = sx(0x00344574);
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0xd0));
                    Callee {
                        addr: 0x00351398,
                        f: ee::s11::IntersectInfo_SetSource,
                    }
                    .call(c, 0x00344574)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                    pc = 0x00344578;
                    continue;
                }
                0x00344578 => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                    if t {
                        if back_edge_unwinds(c, 0x00344558) {
                            return Ok(());
                        }
                        pc = 0x00344558;
                        continue;
                    }
                    pc = 0x0034458c;
                    continue;
                }
                0x0034458c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x003445d4;
                        continue;
                    }
                    pc = 0x00344598;
                    continue;
                }
                0x00344598 => {
                    c.cycles += 2;
                    c.g[S1][0] = 0u64;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ec));
                    pc = 0x003445a0;
                    continue;
                }
                0x003445a0 => {
                    c.cycles += 13;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.lwc1(12, (c.g[S2][0] as u32).wrapping_add(0x1dc));
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x84));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0xd0));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003445c4);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003445c4)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ec));
                        if back_edge_unwinds(c, 0x003445a0) {
                            return Ok(());
                        }
                        pc = 0x003445a0;
                        continue;
                    }
                    pc = 0x003445d4;
                    continue;
                }
                0x003445d4 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003445e0);
                    c.g[S0][0] = 0u64;
                    Callee {
                        addr: 0x00344aa0,
                        f: ee::s11::CrowdMan3d_GroupBuildMatrices,
                    }
                    .call(c, 0x003445e0)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x114), 0u64);
                    c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x110), c.g[V1][0]);
                    if t {
                        pc = 0x00344634;
                        continue;
                    }
                    pc = 0x003445f4;
                    continue;
                }
                0x003445f4 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[V1][0];
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x00344624;
                        continue;
                    }
                    pc = 0x00344608;
                    continue;
                }
                0x00344608 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                    if t {
                        pc = 0x00344634;
                        continue;
                    }
                    pc = 0x00344618;
                    continue;
                }
                0x00344618 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    pc = 0x00344624;
                    continue;
                }
                0x00344624 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x110));
                        if back_edge_unwinds(c, 0x00344608) {
                            return Ok(());
                        }
                        pc = 0x00344608;
                        continue;
                    }
                    pc = 0x0034462c;
                    continue;
                }
                0x0034462c => {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x114), c.g[V0][0]);
                    pc = 0x00344634;
                    continue;
                }
                0x00344634 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0xc4;
                    c.g[RA][0] = sx(0x00344648);
                    c.g[S0][0] = 0u64;
                    call_ptr(c, 0x003e6448, 0x00344648)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x110));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x118), c.g[V0][0]);
                    if t {
                        pc = 0x003446fc;
                        continue;
                    }
                    pc = 0x00344654;
                    continue;
                }
                0x00344654 => {
                    c.cycles += 5;
                    c.g[T2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x11c));
                    c.g[T3][0] = 0x14;
                    c.g[T4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x13c));
                    c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                    pc = 0x00344668;
                    continue;
                }
                0x00344668 => {
                    c.cycles += 6;
                    c.g[A0][0] = sx((c.g[S0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
                    let t = c.g[V1][0] == 0u64;
                    c.mult(0, 3, 16, 11);
                    if t {
                        pc = 0x003446dc;
                        continue;
                    }
                    pc = 0x00344680;
                    continue;
                }
                0x00344680 => {
                    c.cycles += 10;
                    c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[T1][0] = 0xffffffffffffffff;
                    c.g[A1][0] = sx((c.g[T4][0] as u32).wrapping_add(0x2));
                    c.g[A2][0] = 0x2;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x13c));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[A0][0] as u32, c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xc));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    pc = 0x003446a8;
                    continue;
                }
                0x003446a8 => {
                    c.cycles += 7;
                    c.sh(c.g[A1][0] as u32, c.g[T1][0]);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[A2][0] as i64) >= 0;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2));
                    if t {
                        if back_edge_unwinds(c, 0x003446a8) {
                            return Ok(());
                        }
                        pc = 0x003446a8;
                        continue;
                    }
                    pc = 0x003446c4;
                    continue;
                }
                0x003446c4 => {
                    c.cycles += 6;
                    c.mult(0, 3, 16, 11);
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V1][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.sh((c.g[A0][0] as u32).wrapping_add(0x13c), c.g[V1][0]);
                    if t {
                        pc = 0x003446e8;
                        continue;
                    }
                    pc = 0x003446dc;
                    continue;
                }
                0x003446dc => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[V0][0] as u32, c.g[A3][0]);
                    pc = 0x003446e8;
                    continue;
                }
                0x003446e8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x110));
                    c.g[S0][0] = c.g[T0][0];
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                        if back_edge_unwinds(c, 0x00344668) {
                            return Ok(());
                        }
                        pc = 0x00344668;
                        continue;
                    }
                    pc = 0x003446fc;
                    continue;
                }
                0x003446fc => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003443a8, 0x0034472c);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `crowd_man3d_group_create_meshes` (converted from the `generated` body): any entry
/// other than 0x003443a8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn crowd_man3d_group_create_meshes_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003443a8 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[RA][0] = sx(0x003443dc);
                    c.g[S2][0] = c.g[A0][0];
                    call_ptr(c, 0x002d1bd8, 0x003443dc)?;
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                    if c.g[V1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                        pc = 0x00344408;
                        continue;
                    }
                    pc = 0x00344400;
                    continue;
                }
                0x00344400 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[FP][0] = 0u64;
                    if t {
                        pc = 0x0034442c;
                        continue;
                    }
                    pc = 0x00344408;
                    continue;
                }
                0x00344408 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        pc = 0x00344428;
                        continue;
                    }
                    pc = 0x00344424;
                    continue;
                }
                0x00344424 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x00344428;
                    continue;
                }
                0x00344428 => {
                    c.cycles += 1;
                    c.g[FP][0] = c.g[V0][0];
                    pc = 0x0034442c;
                    continue;
                }
                0x0034442c => {
                    c.cycles += 16;
                    c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x80));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0x490000;
                    c.g[A2][0] = 0x20000000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x1f0), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x18a8));
                    c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                    c.g[A3][0] = 0u64;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1e8));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x14));
                    c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x1e0));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x00344464);
                    c.g[A0][0] = sx((c.g[S0][0] as u32) << 6);
                    call_ptr(c, 0x00317e30, 0x00344464)?;
                    let t = c.g[S0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x00344470;
                        continue;
                    }
                    pc = 0x0034446c;
                    continue;
                }
                0x0034446c => {
                    c.cycles += 1;
                    c.g[A0][0] = 0xffffffffffffffff;
                    pc = 0x00344470;
                    continue;
                }
                0x00344470 => {
                    c.cycles += 7;
                    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                    c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x10c), 0u64);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x003444bc;
                        continue;
                    }
                    pc = 0x0034448c;
                    continue;
                }
                0x0034448c => {
                    c.cycles += 1;
                    pc = 0x00344490;
                    continue;
                }
                0x00344490 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                        pc = 0x003444ac;
                        continue;
                    }
                    pc = 0x0034449c;
                    continue;
                }
                0x0034449c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x10c), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    pc = 0x003444ac;
                    continue;
                }
                0x003444ac => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                    if t {
                        if back_edge_unwinds(c, 0x00344490) {
                            return Ok(());
                        }
                        pc = 0x00344490;
                        continue;
                    }
                    pc = 0x003444bc;
                    continue;
                }
                0x003444bc => {
                    c.cycles += 3;
                    c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    let t = c.g[S1][0] == 0u64;
                    c.g[A0][0] = 0xd0;
                    if t {
                        pc = 0x0034453c;
                        continue;
                    }
                    pc = 0x003444c8;
                    continue;
                }
                0x003444c8 => {
                    c.cycles += 13;
                    c.g[A1][0] = 0x490000;
                    c.mult(0, 4, 17, 4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1898));
                    c.g[A2][0] = 0x20000000;
                    c.g[A3][0] = 0u64;
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1ec));
                    c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    c.g[RA][0] = sx(0x003444ec);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e30, 0x003444ec)?;
                    c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sw(c.g[V0][0] as u32, c.g[S1][0]);
                    let t = c.g[S1][0] == 0u64;
                    c.g[S0][0] = c.g[S4][0];
                    if t {
                        pc = 0x00344534;
                        continue;
                    }
                    pc = 0x003444fc;
                    continue;
                }
                0x003444fc => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = 0x490000;
                    c.g[S6][0] = sx((c.g[V0][0] as u32).wrapping_add(0xaf0));
                    c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0xad0));
                    c.g[S1][0] = 0xffffffffffffffff;
                    pc = 0x00344510;
                    continue;
                }
                0x00344510 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0034451c);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x84), c.g[S6][0]);
                    Callee {
                        addr: 0x003513d0,
                        f: ee::s11::IntersectInfo_Clear,
                    }
                    .call(c, 0x0034451c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x84), c.g[S5][0]);
                    c.g[RA][0] = sx(0x0034452c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003612c0, 0x0034452c)?;
                    let t = c.g[S3][0] != c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xd0));
                    if t {
                        if back_edge_unwinds(c, 0x00344510) {
                            return Ok(());
                        }
                        pc = 0x00344510;
                        continue;
                    }
                    pc = 0x00344534;
                    continue;
                }
                0x00344534 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw(c.g[S7][0] as u32, c.g[S4][0]);
                    if t {
                        pc = 0x00344540;
                        continue;
                    }
                    pc = 0x0034453c;
                    continue;
                }
                0x0034453c => {
                    c.cycles += 1;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x1ec), 0u64);
                    pc = 0x00344540;
                    continue;
                }
                0x00344540 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                    c.g[S0][0] = 0u64;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[S1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0034458c;
                        continue;
                    }
                    pc = 0x00344554;
                    continue;
                }
                0x00344554 => {
                    c.cycles += 1;
                    c.g[S3][0] = 0u64;
                    pc = 0x00344558;
                    continue;
                }
                0x00344558 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));

                    if c.g[A1][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                        pc = 0x00344578;
                        continue;
                    }
                    pc = 0x00344564;
                    continue;
                }
                0x00344564 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ec));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S3][0] as u32));
                    c.g[RA][0] = sx(0x00344574);
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0xd0));
                    Callee {
                        addr: 0x00351398,
                        f: ee::s11::IntersectInfo_SetSource,
                    }
                    .call(c, 0x00344574)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1f0));
                    pc = 0x00344578;
                    continue;
                }
                0x00344578 => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                    if t {
                        if back_edge_unwinds(c, 0x00344558) {
                            return Ok(());
                        }
                        pc = 0x00344558;
                        continue;
                    }
                    pc = 0x0034458c;
                    continue;
                }
                0x0034458c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        pc = 0x003445d4;
                        continue;
                    }
                    pc = 0x00344598;
                    continue;
                }
                0x00344598 => {
                    c.cycles += 2;
                    c.g[S1][0] = 0u64;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ec));
                    pc = 0x003445a0;
                    continue;
                }
                0x003445a0 => {
                    c.cycles += 13;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.lwc1(12, (c.g[S2][0] as u32).wrapping_add(0x1dc));
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x84));
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0xd0));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003445c4);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003445c4)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10c));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1ec));
                        if back_edge_unwinds(c, 0x003445a0) {
                            return Ok(());
                        }
                        pc = 0x003445a0;
                        continue;
                    }
                    pc = 0x003445d4;
                    continue;
                }
                0x003445d4 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003445e0);
                    c.g[S0][0] = 0u64;
                    Callee {
                        addr: 0x00344aa0,
                        f: ee::s11::CrowdMan3d_GroupBuildMatrices,
                    }
                    .call(c, 0x003445e0)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x114), 0u64);
                    c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x110), c.g[V1][0]);
                    if t {
                        pc = 0x00344634;
                        continue;
                    }
                    pc = 0x003445f4;
                    continue;
                }
                0x003445f4 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[V1][0];
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x00344624;
                        continue;
                    }
                    pc = 0x00344608;
                    continue;
                }
                0x00344608 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                    if t {
                        pc = 0x00344634;
                        continue;
                    }
                    pc = 0x00344618;
                    continue;
                }
                0x00344618 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    pc = 0x00344624;
                    continue;
                }
                0x00344624 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x110));
                        if back_edge_unwinds(c, 0x00344608) {
                            return Ok(());
                        }
                        pc = 0x00344608;
                        continue;
                    }
                    pc = 0x0034462c;
                    continue;
                }
                0x0034462c => {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x114), c.g[V0][0]);
                    pc = 0x00344634;
                    continue;
                }
                0x00344634 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0xc4;
                    c.g[RA][0] = sx(0x00344648);
                    c.g[S0][0] = 0u64;
                    call_ptr(c, 0x003e6448, 0x00344648)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x110));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x118), c.g[V0][0]);
                    if t {
                        pc = 0x003446fc;
                        continue;
                    }
                    pc = 0x00344654;
                    continue;
                }
                0x00344654 => {
                    c.cycles += 5;
                    c.g[T2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x11c));
                    c.g[T3][0] = 0x14;
                    c.g[T4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x13c));
                    c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                    pc = 0x00344668;
                    continue;
                }
                0x00344668 => {
                    c.cycles += 6;
                    c.g[A0][0] = sx((c.g[S0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[A3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
                    let t = c.g[V1][0] == 0u64;
                    c.mult(0, 3, 16, 11);
                    if t {
                        pc = 0x003446dc;
                        continue;
                    }
                    pc = 0x00344680;
                    continue;
                }
                0x00344680 => {
                    c.cycles += 10;
                    c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[T1][0] = 0xffffffffffffffff;
                    c.g[A1][0] = sx((c.g[T4][0] as u32).wrapping_add(0x2));
                    c.g[A2][0] = 0x2;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x13c));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[A0][0] as u32, c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0xc));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    pc = 0x003446a8;
                    continue;
                }
                0x003446a8 => {
                    c.cycles += 7;
                    c.sh(c.g[A1][0] as u32, c.g[T1][0]);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[A2][0] as i64) >= 0;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2));
                    if t {
                        if back_edge_unwinds(c, 0x003446a8) {
                            return Ok(());
                        }
                        pc = 0x003446a8;
                        continue;
                    }
                    pc = 0x003446c4;
                    continue;
                }
                0x003446c4 => {
                    c.cycles += 6;
                    c.mult(0, 3, 16, 11);
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[V1][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = true;
                    c.sh((c.g[A0][0] as u32).wrapping_add(0x13c), c.g[V1][0]);
                    if t {
                        pc = 0x003446e8;
                        continue;
                    }
                    pc = 0x003446dc;
                    continue;
                }
                0x003446dc => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[V0][0] as u32, c.g[A3][0]);
                    pc = 0x003446e8;
                    continue;
                }
                0x003446e8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x110));
                    c.g[S0][0] = c.g[T0][0];
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x94));
                        if back_edge_unwinds(c, 0x00344668) {
                            return Ok(());
                        }
                        pc = 0x00344668;
                        continue;
                    }
                    pc = 0x003446fc;
                    continue;
                }
                0x003446fc => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003443a8, 0x0034472c);
                    return Ok(());
                }
            }
        }
    });
}

/// The loop over the group's entries in `crowd_man3d_group_remove_section`
/// once an entry of the wanted section is found (the block at 0x3448b8 +
/// the inner search at 0x344910). Returns true when the generated body
/// leaves through `break 'b_3449b8` (one extra cycle), false when it leaves
/// through `break 'b_3449bc` (after the group reset).
pub(crate) fn remove_section_entries(c: &mut Cpu) -> Result<bool, Unwound> {
    c.g[S3][0] = 0xffff_ffff_ffff_0000;
    c.g[S4][0] = 0xffff_ffff_ffff_0000;
    c.g[S0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc)).lw(c);
    c.g[A0][0] = 0;
    c.g[S3][0] |= 0xfffb;
    c.g[S4][0] |= 0xffff;
    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xc));
    loop {
        c.cycles += 4;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
        c.g[V0][0] = Addr(c.g[S1][0] as u32).lw(c);
        let t = c.g[V0][0] != c.g[S0][0];
        c.g[V1][0] = ((c.g[A0][0] as i64) < 32) as u64;
        if !t {
            // 'b_344974: the lookup of this section's record.
            c.cycles += 10;
            call_ptr(c, 0x002d_1bd8, 0x0034_4928)?;
            c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
            c.g[V0][0] = c.g[S0][0] & 0xff;
            c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(8)).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            c.g[A0][0] = Addr(c.g[V0][0] as u32).lw(c);
            let found = c.g[A0][0] != 0;
            c.g[V0][0] = sx((c.g[S0][0] as u32) >> 8);
            if found {
                // 'b_344970
                c.cycles += 7;
                c.g[A0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1c)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                let nonzero = c.g[V0][0] != 0;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                if !nonzero {
                    c.cycles += 1;
                    c.g[V0][0] = 0;
                }
                c.cycles += 1;
                c.g[V1][0] = c.g[V0][0];
            } else {
                c.cycles += 2;
                c.g[V1][0] = 0;
            }
            // The count of the group's entries, and the entry's flag word.
            c.cycles += 9;
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x8)).lw(c);
            c.g[V0][0] &= c.g[S3][0];
            c.g[V0][0] |= 0x2;
            let flags = c.g[V0][0];
            Addr((c.g[V1][0] as u32).wrapping_add(0x8)).sw(c, flags);
            let slot_value = c.g[S4][0];
            Addr(c.g[S1][0] as u32).sw(c, slot_value);
            c.g[V0][0] = Addr(c.g[S2][0] as u32).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            let left = (c.g[V0][0] as i64) > 0;
            let remaining = c.g[V0][0];
            Addr(c.g[S2][0] as u32).sw(c, remaining);
            if left {
                return Ok(true);
            }
            c.cycles += 6;
            c.g[A0][0] = c.g[S2][0];
            Callee {
                addr: 0x0034_4800,
                f: ee::s11::f_00344800,
            }
            .call(c, 0x0034_49a0)?;
            c.g[A0][0] = c.g[S2][0];
            Callee {
                addr: 0x0034_42e0,
                f: ee::s11::f_003442e0,
            }
            .call(c, 0x0034_49a8)?;
            return Ok(false);
        }
        // 'b_3449b0 tail: no match in this slot, keep searching while A0 < 32.
        c.cycles += 2;
        let more = c.g[V1][0] != 0;
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(8));
        if !more {
            return Ok(true);
        }
        if event_due(c) {
            deliver_event_here(c, 0x0034_4910);
        }
    }
}

/// `void CrowdMan3d_GroupRemoveSection(CrowdGroup* g, u8 section)`
/// (0x344898): removes every entry of `section` from the group's entry
/// table (32 entries of 8 bytes, the word at +0xc of each is the entry's
/// key), dropping each one's flags in the shared record. When the count at
/// the group's +0 falls to zero, the group frees its meshes and resets.
pub fn crowd_man3d_group_remove_section(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x80);
        c.g[V1][0] = 0;
        frame.save(c, 18, 0x50);
        frame.save(c, 22, 0x10);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, 16, 0x70);
        c.g[S6][0] = c.g[A1][0];
        frame.save(c, 17, 0x60);
        frame.save(c, 19, 0x40);
        frame.save(c, 20, 0x30);
        frame.save(c, 21, 0x20);
        frame.save_ra(c, 0);
        c.g[A0][0] = sx((c.g[V1][0] as u32) << 3);
        loop {
            c.cycles += 6;
            c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
            c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S2][0] as u32));
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc)).lw(c);
            c.g[V0][0] = !c.g[V0][0];
            let free_slot = c.g[V0][0] == 0;
            c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            if free_slot {
                c.cycles += 1;
                c.g[V1][0] = c.g[S5][0];
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc)).lbu(c);
                if c.g[V0][0] != c.g[S6][0] {
                    c.g[V1][0] = c.g[S5][0];
                } else {
                    c.cycles += 7;
                    let plus_one = remove_section_entries(c)?;
                    if plus_one {
                        c.cycles += 1;
                    }
                    c.g[V1][0] = c.g[S5][0];
                }
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[V1][0] as i64) < 32) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            c.g[A0][0] = sx((c.g[V1][0] as u32) << 3);
            if event_due(c) {
                deliver_event_here(c, 0x0034_48d0);
            }
        }
        c.cycles += 10;
        frame.restore(c, 16, 0x70);
        frame.restore(c, 17, 0x60);
        frame.restore(c, 18, 0x50);
        frame.restore(c, 19, 0x40);
        frame.restore(c, 20, 0x30);
        frame.restore(c, 21, 0x20);
        frame.restore(c, 22, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `base + off` as a 32-bit guest address (the `(reg as u32).wrapping_add`
/// the generated code spells out).
pub(crate) fn field_addr(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

/// The group's `(ref, +8)` slot array starts at `self + 0xc`.
pub(crate) const GROUP_REFS: u32 = 0xc;

/// Number of instances in the group (`< 2`: the single-draw path).
pub(crate) const GROUP_INSTANCES: u32 = 0x114;

/// The group's material block (`CrowdMan3d_GroupSetMeshFrame` target).
pub(crate) const GROUP_MATERIALS: u32 = 0x118;

/// The group's matrix block (passed to the draw call).
pub(crate) const GROUP_MATRICES: u32 = 0x1e8;

/// `gp + 0x2a90`: the crowd table whose `+0x10d8` holds the graphics object.
pub(crate) const GP_CROWD_TABLE: u32 = 0x2a90;

/// Offset of the graphics object inside the crowd table.
pub(crate) const CROWD_TABLE_GRAPHICS: u32 = 0x10d8;

/// `gp + 0x16c8`: the world object (`World_GetInstance` returns it).
pub(crate) const GP_WORLD: u32 = 0x16c8;

pub(crate) const CROWD_GROUP_SET_MESH_FRAME: Callee = Callee {
    addr: 0x0034_4730,
    f: ee::s11::f_00344730,
};

/// `void CrowdMan3d_GroupRender(CrowdGroup* self)` (0x344e18): draw the
/// group's 32 `(ref, +8)` slots. A `ref` of -1 is empty. Each slot's model is
/// looked up through the world's two tables and drawn only when it is loaded.
/// A group with two or more instances first advances the per-instance mesh
/// frames (`CrowdMan3d_GroupSetMeshFrame`) and draws through the graphics
/// object's `+0x2f8/+0x2fc` slot with a factor of 1.0; a smaller group draws
/// through the `+0x300/+0x304` slot.
pub fn crowd_man3d_group_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S1, 0x50);
        frame.save(c, S3, 0x30);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x40);
        frame.save(c, S4, 0x20);
        c.g[S2][0] = sx(field_addr(c.g[S1][0], GROUP_REFS));
        frame.save(c, S5, 0x10);
        c.g[S4][0] = 0x1f;
        frame.save(c, S0, 0x60);
        c.g[S5][0] = 0;
        frame.save_ra(c, 0);
        c.g[S3][0] = Addr(field_addr(c.g[GP][0], GP_CROWD_TABLE)).lw(c);
        loop {
            'slot: {
                c.cycles += 4;
                c.g[V0][0] = Addr(c.g[S2][0] as u32).lw(c);
                c.g[V0][0] = !c.g[V0][0];
                if c.g[V0][0] == 0 {
                    c.g[S2][0] = sx(field_addr(c.g[S2][0], 8));
                    break 'slot;
                }
                // The model: the world's first table by the low byte of
                // `ref`, then the second table by its next byte.
                'model: {
                    c.cycles += 11;
                    call_ptr(c, 0x002d_1bd8, 0x0034_4e68)?;
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                    c.g[A1][0] = Addr(c.g[S2][0] as u32).lw(c);
                    c.g[A0][0] = Addr(field_addr(c.g[V1][0], 8)).lw(c);
                    c.g[V0][0] = c.g[A1][0] & 0xff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx(field_addr(c.g[V0][0], c.g[A0][0] as u32));
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                    if c.g[V1][0] == 0 {
                        c.cycles += 2;
                        c.g[S0][0] = 0;
                        break 'model;
                    }
                    c.g[A0][0] = Addr(field_addr(c.g[V1][0], 0x1c)).lw(c);
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx(field_addr(c.g[V0][0], c.g[A0][0] as u32));
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    c.g[A1][0] = 0;
                    if c.g[V0][0] != 0 {
                        c.cycles += 1;
                        c.g[A1][0] = sx((c.g[V0][0] as u32) << 2);
                    }
                    c.cycles += 1;
                    c.g[S0][0] = c.g[A1][0];
                }
                // Loaded? The model's flag byte at +0x7d (0xff: empty) and
                // the world's type entry must match.
                {
                    c.cycles += 6;
                    c.g[V0][0] = Addr(field_addr(c.g[GP][0], GP_WORLD)).lw(c);
                    c.g[A0][0] = 0xff;
                    c.g[V1][0] = Addr(field_addr(c.g[S0][0], 0x7d)).lbu(c);
                    c.g[A1][0] = Addr(c.g[V0][0] as u32).lw(c);
                    let empty_byte = c.g[V1][0] == c.g[A0][0];
                    c.g[V0][0] = 1;
                    if !empty_byte {
                        c.cycles += 7;
                        c.g[V0][0] = Addr(field_addr(c.g[S0][0], 0x7d)).lbu(c);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                        c.g[V0][0] = sx(field_addr(c.g[A1][0], c.g[V0][0] as u32));
                        c.g[V1][0] = Addr(field_addr(c.g[V0][0], 0x24)).lw(c);
                        c.g[V1][0] ^= 0x6;
                        if c.g[V1][0] != 0 {
                            c.g[V0][0] = 0;
                        } else {
                            c.cycles += 7;
                            c.g[V0][0] = Addr(field_addr(c.g[S0][0], 0x7e)).lh(c);
                            c.g[A0][0] = 0x18;
                            c.mult(0, 3, 2, 4);
                            c.g[V0][0] = sx(field_addr(c.g[V1][0], c.g[A1][0] as u32));
                            c.g[V1][0] = Addr(field_addr(c.g[V0][0], 0x3f0)).lw(c);
                            c.g[V1][0] ^= 0x3;
                            c.g[V0][0] = (c.g[V1][0] < 0x1) as u64;
                        }
                    }
                }
                c.cycles += 2;
                if c.g[V0][0] == 0 {
                    c.g[S2][0] = sx(field_addr(c.g[S2][0], 8));
                    break 'slot;
                }
                'draw: {
                    c.cycles += 4;
                    c.g[V0][0] = Addr(field_addr(c.g[S1][0], GROUP_INSTANCES)).lw(c);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 2) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = Addr(field_addr(c.g[S3][0], CROWD_TABLE_GRAPHICS)).lw(c);
                        break 'draw;
                    }
                    // Two or more instances: advance this slot's mesh frame,
                    // then draw with the factor 1.0 (f12, from AT).
                    c.cycles += 19;
                    c.g[V0][0] = sx(field_addr(c.g[S1][0], c.g[S5][0] as u32));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = Addr(field_addr(c.g[V0][0], 0x10)).lw(c);
                    CROWD_GROUP_SET_MESH_FRAME.call(c, 0x0034_4f30)?;
                    c.g[V0][0] = Addr(field_addr(c.g[S3][0], CROWD_TABLE_GRAPHICS)).lw(c);
                    c.g[A1][0] = c.g[S0][0];
                    c.g[AT][0] = 0x3f80_0000;
                    c.mtc1(1, 12);
                    c.g[A2][0] = sx(field_addr(c.g[S1][0], GROUP_MATERIALS));
                    c.g[A0][0] = Addr(field_addr(c.g[V0][0], 0x2f8)).lh(c);
                    c.g[A3][0] = sx(field_addr(c.g[A1][0], 0x10));
                    c.g[V1][0] = Addr(field_addr(c.g[V0][0], 0x2fc)).lw(c);
                    c.g[T1][0] = 0;
                    c.g[T0][0] = Addr(field_addr(c.g[S1][0], GROUP_MATRICES)).lw(c);
                    c.g[A0][0] = sx(field_addr(c.g[S3][0], c.g[A0][0] as u32));
                    c.g[T2][0] = 0;
                    let draw_fn = c.g[V1][0] as u32;
                    call_ptr(c, draw_fn, 0x0034_4f64)?;
                    c.g[S2][0] = sx(field_addr(c.g[S2][0], 8));
                    break 'slot;
                }
                // One instance: draw through the second graphics slot.
                c.cycles += 9;
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = Addr(field_addr(c.g[S1][0], GROUP_MATRICES)).lw(c);
                c.g[A3][0] = 0;
                c.g[A0][0] = Addr(field_addr(c.g[V1][0], 0x300)).lh(c);
                c.g[T0][0] = 0;
                c.g[V0][0] = Addr(field_addr(c.g[V1][0], 0x304)).lw(c);
                let draw_fn = c.g[V0][0] as u32;
                c.g[A0][0] = sx(field_addr(c.g[S3][0], c.g[A0][0] as u32));
                call_ptr(c, draw_fn, 0x0034_4f8c)?;
                c.g[S2][0] = sx(field_addr(c.g[S2][0], 8));
            }
            c.cycles += 3;
            c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(1));
            let more = (c.g[S4][0] as i64) >= 0;
            c.g[S5][0] = sx(field_addr(c.g[S5][0], 8));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0034_4e50);
            }
        }
        c.cycles += 9;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore(c, S5, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void Conveyor_v42(Conveyor* self, Hit* hit)` (0x343130,
/// `cConveyorNode_updateIntersectInfo`): for a hit on a conveyor bone, builds
/// the bone's world matrix (bone chain times the object matrix from vtable
/// vtable +0xc0/0xc4) and adds the push as a torque (flagged bones) or impulse to the
/// hit's velocity and angular velocity. Resumable body: a resume at any
/// other `pc` goes to `__entries` (the orchestrator switches it to
/// `f_00343130__generated` at install).
pub fn conveyor_v42(c: &mut Cpu) {
    if c.pc != 0x00343130 {
        return conveyor_v42_resume(c);
    }
    guest(c, |c| {
        'b_3434d8: {
            'b_3434d4: {
                c.cycles += 8;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xf0));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[S0][0] = c.g[A1][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[RA][0]);
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                let t = (c.g[V0][0] as i64) < 0;
                c.g[S1][0] = c.g[A0][0];
                if t {
                    break 'b_3434d4;
                } else {
                    'b_3432a4: {
                        c.cycles += 30;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc0));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc4));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x00343164);
                        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x00343164)?;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                        c.g[T4][0] = c.g[V0][0];
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x80));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
                        c.g[A3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                        c.lqc2(1, c.g[V1][0] as u32);
                        c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                        c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                        c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                        c.sqc2(1, c.g[SP][0] as u32);
                        c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                        c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
                        c.g[V1][0] = 0xffffffffffffffff;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                        c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                        let t = c.g[V0][0] == c.g[V1][0];
                        c.g[T3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x20));
                        if t {
                            break 'b_3432a4;
                        } else {
                            c.cycles += 6;
                            c.g[A2][0] = c.g[T0][0];
                            c.g[A0][0] = c.g[SP][0];
                            c.g[A1][0] = c.g[T2][0];
                            c.g[T1][0] = 0xffffffffffffffff;
                            c.g[V1][0] = sx((c.g[V0][0] as u32) << 4);
                            'l_3431e0: loop {
                                c.cycles += 49;
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                                c.lqc2(4, c.g[V0][0] as u32);
                                c.lqc2(5, (c.g[V0][0] as u32).wrapping_add(0x10));
                                c.lqc2(6, (c.g[V0][0] as u32).wrapping_add(0x20));
                                c.lqc2(7, (c.g[V0][0] as u32).wrapping_add(0x30));
                                c.lqc2(8, c.g[A0][0] as u32);
                                c.lqc2(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                                c.lqc2(10, (c.g[A0][0] as u32).wrapping_add(0x20));
                                c.lqc2(11, (c.g[A0][0] as u32).wrapping_add(0x30));
                                c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                                c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                                c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                                c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                                c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                                c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                                c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                                c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                                c.sqc2(12, c.g[A2][0] as u32);
                                c.sqc2(13, (c.g[A2][0] as u32).wrapping_add(0x10));
                                c.sqc2(14, (c.g[A2][0] as u32).wrapping_add(0x20));
                                c.sqc2(15, (c.g[A2][0] as u32).wrapping_add(0x30));
                                c.lqc2(1, c.g[A2][0] as u32);
                                c.lqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                                c.lqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                                c.lqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                                c.sqc2(1, c.g[A1][0] as u32);
                                c.sqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                                c.sqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                                c.sqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                                c.lqc2(1, c.g[A1][0] as u32);
                                c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                                c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                                c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                                c.sqc2(1, c.g[A0][0] as u32);
                                c.sqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                                c.sqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                                c.sqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                let t = c.g[V0][0] != c.g[T1][0];
                                c.g[V1][0] = sx((c.g[V0][0] as u32) << 4);
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x003431e0);
                                    }
                                    continue 'l_3431e0;
                                } else {
                                    break 'b_3432a4;
                                }
                            }
                        }
                    }
                    'b_34341c: {
                        c.cycles += 50;
                        c.g[V0][0] = c.g[T2][0];
                        c.lqc2(4, c.g[T4][0] as u32);
                        c.lqc2(5, (c.g[T4][0] as u32).wrapping_add(0x10));
                        c.lqc2(6, (c.g[T4][0] as u32).wrapping_add(0x20));
                        c.lqc2(7, (c.g[T4][0] as u32).wrapping_add(0x30));
                        c.lqc2(8, c.g[SP][0] as u32);
                        c.lqc2(9, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.lqc2(10, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lqc2(11, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                        c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                        c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                        c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                        c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                        c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                        c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                        c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                        c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                        c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                        c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                        c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                        c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                        c.sqc2(12, c.g[T0][0] as u32);
                        c.sqc2(13, (c.g[T0][0] as u32).wrapping_add(0x10));
                        c.sqc2(14, (c.g[T0][0] as u32).wrapping_add(0x20));
                        c.sqc2(15, (c.g[T0][0] as u32).wrapping_add(0x30));
                        c.lqc2(1, c.g[T0][0] as u32);
                        c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                        c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                        c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                        c.sqc2(1, c.g[V0][0] as u32);
                        c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                        c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                        c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                        c.lqc2(1, c.g[V0][0] as u32);
                        c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                        c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                        c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                        c.sqc2(1, c.g[SP][0] as u32);
                        c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                        c.g[V1][0] = sx((c.g[T3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[V0][0] = c.lb(c.g[V1][0] as u32);
                        let t = c.g[V0][0] == 0u64;
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                        if t {
                            break 'b_34341c;
                        } else {
                            c.cycles += 44;
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.lqc2(3, c.g[S0][0] as u32);
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x1c));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                            c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                            c.vu0().sqrt(4, 0);
                            c.vu0().waitq();
                            c.cfc2(3, 22);
                            c.mtc1(3, 1);
                            c.div_s(0, 0, 1);
                            c.mfc1(3, 0);
                            c.lqc2(4, (c.g[S0][0] as u32).wrapping_add(0x10));
                            c.qmtc2(3, 3);
                            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                            c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.vu0().opmula(4, 5);
                            c.vu0().opmsub(6, 5, 4);
                            c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                            c.sqc2(6, (c.g[SP][0] as u32).wrapping_add(0x70));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x20));
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x20));
                            c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x30));
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x30));
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                            if t {
                                break 'b_3434d8;
                            } else {
                                break 'b_34341c;
                            }
                        }
                    }
                    c.cycles += 46;
                    c.g[V0][0] = 0x500000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xeb0));
                    c.lqc2(8, c.g[V0][0] as u32);
                    c.lqc2(4, c.g[SP][0] as u32);
                    c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().rsqrt(0, 3, 4, 0);
                    c.vu0().waitq();
                    c.vu0().mul(0b1111, 5, 3, Src::Q);
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(5, (c.g[S0][0] as u32).wrapping_add(0x10));
                    c.vu0().opmula(4, 5);
                    c.vu0().opmsub(6, 5, 4);
                    c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                    c.sqc2(6, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x1c));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.mfc1(3, 0);
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x20));
                    break 'b_3434d4;
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
            break 'b_3434d8;
        }
        c.cycles += 4;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xc0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `conveyor_v42` (converted from the `entries` body): any entry
/// other than 0x00343130, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn conveyor_v42_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00343130 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xf0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[S0][0] = c.g[A1][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[S1][0] = c.g[A0][0];
                    if t {
                        pc = 0x003434d4;
                        continue;
                    }
                    pc = 0x00343150;
                    continue;
                }
                0x00343150 => {
                    c.cycles += 30;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc4));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00343164);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00343164)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    c.g[T4][0] = c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x80));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
                    c.g[A3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.lqc2(1, c.g[V1][0] as u32);
                    c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[T3][0] = sx((c.g[S1][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x003432a4;
                        continue;
                    }
                    pc = 0x003431c8;
                    continue;
                }
                0x003431c8 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.g[T0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[T2][0];
                    c.g[T1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = sx((c.g[V0][0] as u32) << 4);
                    pc = 0x003431e0;
                    continue;
                }
                0x003431e0 => {
                    c.cycles += 16;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.lqc2(4, c.g[V0][0] as u32);
                    c.lqc2(5, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[A0][0] as u32);
                    c.lqc2(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    pc = 0x00343220;
                    continue;
                }
                0x00343220 => {
                    c.cycles += 33;
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[A2][0] as u32);
                    c.sqc2(13, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[A2][0] as u32);
                    c.lqc2(2, (c.g[A2][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A2][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A2][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A1][0] as u32);
                    c.sqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[A1][0] as u32);
                    c.lqc2(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[A1][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[A0][0] as u32);
                    c.sqc2(2, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[A0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[A0][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != c.g[T1][0];
                    c.g[V1][0] = sx((c.g[V0][0] as u32) << 4);
                    if t {
                        if back_edge_unwinds(c, 0x003431e0) {
                            return Ok(());
                        }
                        pc = 0x003431e0;
                        continue;
                    }
                    pc = 0x003432a4;
                    continue;
                }
                0x003432a4 => {
                    c.cycles += 50;
                    c.g[V0][0] = c.g[T2][0];
                    c.lqc2(4, c.g[T4][0] as u32);
                    c.lqc2(5, (c.g[T4][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[T4][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[T4][0] as u32).wrapping_add(0x30));
                    c.lqc2(8, c.g[SP][0] as u32);
                    c.lqc2(9, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(10, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(11, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                    c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                    c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                    c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                    c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                    c.sqc2(12, c.g[T0][0] as u32);
                    c.sqc2(13, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sqc2(14, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.sqc2(15, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[T0][0] as u32);
                    c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[V0][0] as u32);
                    c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
                    c.g[V1][0] = sx((c.g[T3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lb(c.g[V1][0] as u32);
                    let t = c.g[V0][0] == 0u64;
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x0034341c;
                        continue;
                    }
                    pc = 0x0034336c;
                    continue;
                }
                0x0034336c => {
                    c.cycles += 44;
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lqc2(3, c.g[S0][0] as u32);
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x1c));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().sqrt(4, 0);
                    c.vu0().waitq();
                    c.cfc2(3, 22);
                    c.mtc1(3, 1);
                    c.div_s(0, 0, 1);
                    c.mfc1(3, 0);
                    c.lqc2(4, (c.g[S0][0] as u32).wrapping_add(0x10));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().opmula(4, 5);
                    c.vu0().opmsub(6, 5, 4);
                    c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                    c.sqc2(6, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x20));
                    c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x30));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x30));
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    if t {
                        pc = 0x003434d8;
                        continue;
                    }
                    pc = 0x0034341c;
                    continue;
                }
                0x0034341c => {
                    c.cycles += 46;
                    c.g[V0][0] = 0x500000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xeb0));
                    c.lqc2(8, c.g[V0][0] as u32);
                    c.lqc2(4, c.g[SP][0] as u32);
                    c.lqc2(5, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lqc2(6, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lqc2(7, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                    c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                    c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                    c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                    c.sqc2(12, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.vu0().rsqrt(0, 3, 4, 0);
                    c.vu0().waitq();
                    c.vu0().mul(0b1111, 5, 3, Src::Q);
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lqc2(5, (c.g[S0][0] as u32).wrapping_add(0x10));
                    c.vu0().opmula(4, 5);
                    c.vu0().opmsub(6, 5, 4);
                    c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                    c.sqc2(6, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x1c));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.mfc1(3, 0);
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lqc2(3, (c.g[S0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[S0][0] as u32).wrapping_add(0x20));
                    pc = 0x003434d4;
                    continue;
                }
                0x003434d4 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
                    pc = 0x003434d8;
                    continue;
                }
                0x003434d8 => {
                    c.cycles += 4;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xc0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00343130, 0x003434e8);
                    return Ok(());
                }
            }
        }
    });
}

/// `void Conveyor_Render(Conveyor* self)` (0x343588, `cConveyorNode_render`):
/// when the instance is visible and the graphics manager's cull test (vtable
/// slot 93) does not reject its box, draws the instance (vtable slot 96) with
/// the identity matrix translated by the belt's UV scroll.
pub fn conveyor_render(c: &mut Cpu) {
    guest(c, |c| {
        'b_343600: {
            c.cycles += 16;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xd0));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x16c8));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.g[S5][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[A0][0] = 0xff;
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18));
            c.g[A2][0] = c.lw(c.g[V0][0] as u32);
            c.g[V1][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x7d));
            let t = c.g[V1][0] == c.g[A0][0];
            c.g[V0][0] = 0x1;
            if t {
                break 'b_343600;
            } else {
                c.cycles += 7;
                c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x7d));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                c.g[V1][0] = c.g[V1][0] ^ 0x6;
                if c.g[V1][0] != 0u64 {
                    c.g[V0][0] = 0u64;
                    break 'b_343600;
                } else {
                    c.cycles += 7;
                    c.g[V0][0] = c.lh((c.g[A1][0] as u32).wrapping_add(0x7e));
                    c.g[A0][0] = 0x18;
                    c.mult(0, 3, 2, 4);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x3f0));
                    c.g[V1][0] = c.g[V1][0] ^ 0x3;
                    c.g[V0][0] = (c.g[V1][0] < 0x1u64) as u64;
                    break 'b_343600;
                }
            }
        }
        'b_3436f4: {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.g[S4][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a90));
            if t {
                break 'b_3436f4;
            } else {
                c.cycles += 37;
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18));
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[S1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10d8));
                c.g[A0][0] = c.g[S2][0];
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x60));
                c.g[S0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x2e8));
                c.swc1(0, c.g[SP][0] as u32);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 2);
                c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[S0][0] as u32));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x64));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x68));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xc));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x6c));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x70));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x74));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x1c));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10d8));
                c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x158));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x15c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x00343678);
                c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A1][0] as u32));
                call_ptr(c, t, 0x00343678)?;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2ec));
                c.g[A0][0] = c.g[S0][0];
                c.g[A2][0] = c.g[S3][0];
                c.g[A3][0] = c.g[S2][0];
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00343690);
                c.g[A1][0] = c.g[SP][0];
                call_ptr(c, t, 0x00343690)?;
                c.g[V1][0] = 0x1;
                let t = c.g[V0][0] == c.g[V1][0];
                c.g[V0][0] = 0x500000;
                if t {
                    break 'b_3436f4;
                } else {
                    c.cycles += 22;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xe60));
                    c.lqc2(1, c.g[V0][0] as u32);
                    c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                    c.sqc2(1, c.g[SP][0] as u32);
                    c.sqc2(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sqc2(4, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, (c.g[S5][0] as u32).wrapping_add(0x40));
                    c.g[A2][0] = 0u64;
                    c.lwc1(1, (c.g[S5][0] as u32).wrapping_add(0x44));
                    c.g[A3][0] = c.g[SP][0];
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[T0][0] = 0x2;
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10d8));
                    c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x300));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x304));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x003436f4);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x003436f4)?;
                    break 'b_3436f4;
                }
            }
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
        c.pc = t;
        return Ok(());
    });
}

/// `void CrowdMan3d_GroupBuildMatrices(CrowdGroup* self)` (0x344aa0): looks up
/// the group's instance in the world table, then for each of its nodes builds
/// the node's 4x4 matrix into the matrix array (`+0x1e8`) from the bone
/// matrices on VU0, with the instance's scale (+0x84) applied.
pub fn crowd_man3d_group_build_matrices(c: &mut Cpu) {
    guest(c, |c| {
        'b_344b04: {
            'b_344b00: {
                c.cycles += 17;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x120));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[S0][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[RA][0]);
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f0));
                c.g[RA][0] = sx(0x00344ac0);
                c.g[S1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                call_ptr(c, 0x002d1bd8, 0x00344ac0)?;
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.g[A1][0] & 0xff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                let t = c.g[V1][0] == 0u64;
                c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                if t {
                    break 'b_344b00;
                } else {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        break 'b_344b04;
                    } else {
                        break 'b_344b00;
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 0u64;
            break 'b_344b04;
        }
        'b_344e00: {
            c.cycles += 11;
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x84));
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 1);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x8));
            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xc));
            c.swc1(0, c.g[SP][0] as u32);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f0));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
            let t = (c.g[V1][0] as i64) <= 0;
            c.g[T4][0] = 0u64;
            if t {
                break 'b_344e00;
            } else {
                c.cycles += 8;
                c.g[T6][0] = 0xffffffffffffffff;
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[T5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A3][0] = 0u64;
                c.g[T3][0] = 0u64;
                c.g[T2][0] = 0u64;
                'l_344b50: loop {
                    'b_344de8: {
                        'b_344d90: {
                            'b_344d60: {
                                'b_344c80: {
                                    'b_344c18: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[A2][0] = c.lw(c.g[S1][0] as u32);
                                        if t {
                                            break 'b_344c18;
                                        } else {
                                            'b_344bd4: {
                                                c.cycles += 2;
                                                let t = c.g[A2][0] == c.g[T6][0];
                                                c.g[A2][0] = sx((c.g[A2][0] as u32) << 6);
                                                if t {
                                                    break 'b_344bd4;
                                                } else {
                                                    c.cycles += 28;
                                                    c.g[A1][0] =
                                                        c.lw(
                                                            (c.g[S0][0] as u32).wrapping_add(0x1ec)
                                                        );
                                                    c.lwc1(7, c.g[SP][0] as u32);
                                                    c.g[T3][0] =
                                                        sx((c.g[T3][0] as u32).wrapping_add(0xd0));
                                                    c.g[A1][0] = sx((c.g[T2][0] as u32)
                                                        .wrapping_add(c.g[A1][0] as u32));
                                                    c.lwc1(
                                                        6,
                                                        (c.g[SP][0] as u32).wrapping_add(0x4),
                                                    );
                                                    c.lq(2, (c.g[A1][0] as u32).wrapping_add(0x90));
                                                    c.g[T2][0] =
                                                        sx((c.g[T2][0] as u32).wrapping_add(0xd0));
                                                    c.lwc1(
                                                        5,
                                                        (c.g[SP][0] as u32).wrapping_add(0x8),
                                                    );
                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                                                    c.lwc1(
                                                        4,
                                                        (c.g[SP][0] as u32).wrapping_add(0xc),
                                                    );
                                                    c.lq(2, (c.g[A1][0] as u32).wrapping_add(0xa0));
                                                    c.g[A0][0] =
                                                        c.lw(
                                                            (c.g[S0][0] as u32).wrapping_add(0x1e8)
                                                        );
                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                                                    c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    c.lq(3, (c.g[A1][0] as u32).wrapping_add(0xb0));
                                                    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x90));
                                                    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                                                    c.lq(2, (c.g[A1][0] as u32).wrapping_add(0xc0));
                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                                    c.lwc1(
                                                        1,
                                                        (c.g[SP][0] as u32).wrapping_add(0xa0),
                                                    );
                                                    c.lwc1(
                                                        2,
                                                        (c.g[SP][0] as u32).wrapping_add(0xa4),
                                                    );
                                                    c.lwc1(
                                                        3,
                                                        (c.g[SP][0] as u32).wrapping_add(0xa8),
                                                    );
                                                    c.mul_s(1, 1, 7);
                                                    c.lwc1(
                                                        0,
                                                        (c.g[SP][0] as u32).wrapping_add(0xac),
                                                    );
                                                    let t = true;
                                                    c.mul_s(2, 2, 6);
                                                    if t {
                                                        break 'b_344c80;
                                                    } else {
                                                        break 'b_344bd4;
                                                    }
                                                }
                                            }
                                            c.cycles += 17;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x1ec));
                                            c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0xd0));
                                            c.g[V1][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x1e8));
                                            c.g[V0][0] =
                                                sx((c.g[T3][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[V1][0] =
                                                sx((c.g[A3][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x90));
                                            c.g[T3][0] = sx((c.g[T3][0] as u32).wrapping_add(0xd0));
                                            c.lqc2(1, c.g[V0][0] as u32);
                                            c.lqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                                            c.lqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                                            c.lqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                                            c.sqc2(1, c.g[V1][0] as u32);
                                            c.sqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                                            c.sqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                                            c.sqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                                            let t = true;
                                            c.g[A0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x1e8));
                                            if t {
                                                break 'b_344d90;
                                            } else {
                                                break 'b_344c18;
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = c.g[A2][0] == c.g[T6][0];
                                    c.g[A2][0] = sx((c.g[A2][0] as u32) << 6);
                                    if t {
                                        break 'b_344d60;
                                    } else {
                                        c.cycles += 24;
                                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                                        c.lwc1(6, c.g[SP][0] as u32);
                                        c.lq(2, c.g[A1][0] as u32);
                                        c.lwc1(7, (c.g[SP][0] as u32).wrapping_add(0x4));
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.lq(2, (c.g[A1][0] as u32).wrapping_add(0x10));
                                        c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0xc));
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                                        c.lq(3, (c.g[A1][0] as u32).wrapping_add(0x20));
                                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1e8));
                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x90));
                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                                        c.g[A2][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        c.lq(2, (c.g[A1][0] as u32).wrapping_add(0x30));
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xa4));
                                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xa8));
                                        c.mul_s(1, 1, 6);
                                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xac));
                                        c.mul_s(2, 2, 7);
                                        break 'b_344c80;
                                    }
                                }
                                c.cycles += 56;
                                c.mul_s(3, 3, 5);
                                c.mul_s(0, 0, 4);
                                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x90));
                                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x94));
                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x98));
                                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x9c));
                                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x90));
                                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                                c.lqc2(4, c.g[A2][0] as u32);
                                c.lqc2(5, (c.g[A2][0] as u32).wrapping_add(0x10));
                                c.lqc2(6, (c.g[A2][0] as u32).wrapping_add(0x20));
                                c.lqc2(7, (c.g[A2][0] as u32).wrapping_add(0x30));
                                c.lqc2(8, c.g[T5][0] as u32);
                                c.lqc2(9, (c.g[T5][0] as u32).wrapping_add(0x10));
                                c.lqc2(10, (c.g[T5][0] as u32).wrapping_add(0x20));
                                c.lqc2(11, (c.g[T5][0] as u32).wrapping_add(0x30));
                                c.vu0().mula(0b1111, 4, Src::Bc(8, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
                                c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
                                c.vu0().mula(0b1111, 4, Src::Bc(9, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(9, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(9, Z));
                                c.vu0().madd(0b1111, 13, 7, Src::Bc(9, W));
                                c.vu0().mula(0b1111, 4, Src::Bc(10, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(10, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(10, Z));
                                c.vu0().madd(0b1111, 14, 7, Src::Bc(10, W));
                                c.vu0().mula(0b1111, 4, Src::Bc(11, X));
                                c.vu0().madda(0b1111, 5, Src::Bc(11, Y));
                                c.vu0().madda(0b1111, 6, Src::Bc(11, Z));
                                c.vu0().madd(0b1111, 15, 7, Src::Bc(11, W));
                                c.sqc2(12, c.g[T0][0] as u32);
                                c.sqc2(13, (c.g[T0][0] as u32).wrapping_add(0x10));
                                c.sqc2(14, (c.g[T0][0] as u32).wrapping_add(0x20));
                                c.sqc2(15, (c.g[T0][0] as u32).wrapping_add(0x30));
                                c.lqc2(1, c.g[T0][0] as u32);
                                c.lqc2(2, (c.g[T0][0] as u32).wrapping_add(0x10));
                                c.lqc2(3, (c.g[T0][0] as u32).wrapping_add(0x20));
                                c.lqc2(4, (c.g[T0][0] as u32).wrapping_add(0x30));
                                c.sqc2(1, c.g[T1][0] as u32);
                                c.sqc2(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                                c.sqc2(3, (c.g[T1][0] as u32).wrapping_add(0x20));
                                c.sqc2(4, (c.g[T1][0] as u32).wrapping_add(0x30));
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1e8));
                                c.g[V0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.lqc2(1, c.g[T1][0] as u32);
                                c.lqc2(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                                c.lqc2(3, (c.g[T1][0] as u32).wrapping_add(0x20));
                                c.lqc2(4, (c.g[T1][0] as u32).wrapping_add(0x30));
                                c.sqc2(1, c.g[V0][0] as u32);
                                c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                                c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                                c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                                let t = true;
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f0));
                                if t {
                                    break 'b_344de8;
                                } else {
                                    break 'b_344d60;
                                }
                            }
                            c.cycles += 12;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1e8));
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                            c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.lqc2(1, c.g[V1][0] as u32);
                            c.lqc2(2, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.lqc2(3, (c.g[V1][0] as u32).wrapping_add(0x20));
                            c.lqc2(4, (c.g[V1][0] as u32).wrapping_add(0x30));
                            c.sqc2(1, c.g[V0][0] as u32);
                            c.sqc2(2, (c.g[V0][0] as u32).wrapping_add(0x10));
                            c.sqc2(3, (c.g[V0][0] as u32).wrapping_add(0x20));
                            c.sqc2(4, (c.g[V0][0] as u32).wrapping_add(0x30));
                            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1e8));
                            break 'b_344d90;
                        }
                        c.cycles += 22;
                        c.lwc1(6, c.g[SP][0] as u32);
                        c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.lwc1(7, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.lq(2, (c.g[A0][0] as u32).wrapping_add(0x30));
                        c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x24));
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x28));
                        c.mul_s(1, 1, 6);
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c));
                        c.mul_s(2, 2, 7);
                        c.mul_s(3, 3, 5);
                        c.mul_s(0, 0, 4);
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x14));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x18));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x1c));
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.sq(2, (c.g[A0][0] as u32).wrapping_add(0x30));
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f0));
                        break 'b_344de8;
                    }
                    c.cycles += 6;
                    c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[T4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00344b50);
                        }
                        continue 'l_344b50;
                    } else {
                        break 'b_344e00;
                    }
                }
            }
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xf0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
        c.pc = t;
        return Ok(());
    });
}

/// `Conveyor_ctor_2` (0x003430d0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn conveyor_ctor_2_2(c: &mut Cpu) {
    if c.pc != 0x003430d0 {
        return conveyor_ctor_2_2_resume(c);
    }
    guest(c, |c| {
        c.cycles += 23;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.g[A0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x003430ec);
        c.g[S1][0] = c.g[A2][0];
        Callee {
            addr: 0x0034fb90,
            f: ee::s11::WorldObj_ctor_2,
        }
        .call(c, 0x003430ec)?;
        c.g[V1][0] = 0x490000;
        c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x570));
        c.g[A2][0] = 0x2c;
        c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x00343114);
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x00343114)?;
        c.g[V0][0] = c.g[S0][0];
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `conveyor_ctor_2_2` (converted from the `entries` body): any entry
/// other than 0x003430d0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn conveyor_ctor_2_2_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003430d0 => {
                    c.cycles += 20;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S0][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[RA][0] = sx(0x003430ec);
                    c.g[S1][0] = c.g[A2][0];
                    Callee {
                        addr: 0x0034fb90,
                        f: ee::s11::WorldObj_ctor_2,
                    }
                    .call(c, 0x003430ec)?;
                    c.g[V1][0] = 0x490000;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x570));
                    c.g[A2][0] = 0x2c;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00343114);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00343114)?;
                    c.g[V0][0] = c.g[S0][0];
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    pc = 0x00343120;
                    continue;
                }
                0x00343120 => {
                    c.cycles += 3;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003430d0, 0x0034312c);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;

    use ssx3_ee as ee;

    pub(crate) const SEEDS: u32 = 250;

    /// Scrambled registers, the game's gp, and optional fake-call hooks.
    pub(crate) fn base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    // ------------------------------------------ MultiSplineModifier_DebugDrawPath

    // -----------------------------------------------------------------------
    // 0x343bc0 CrowdMan3d_Reset.

    // ------------------------------------------------------------ objects

    // ------------------------------------------------------------------
    // World and modifiers.

    /// A vtable_2 at `at` whose slots `(offset, target)` hold `{delta 0, target}`.
    pub(crate) fn vtable_2(c: &mut Cpu, at: u32, slots: &[(u32, u32)]) {
        clear(c, at, 0x40);
        for &(off, target) in slots {
            c.bus.write16(at + off, 0);
            c.bus.write32(at + off + 4, target);
        }
    }

    // ------------------------------------------------------------------
    // World objects, FX, rails.

    // --------------------------------------------------------------- crowd/pads

    pub(crate) use crate::game::lib::gcc::tests::crowd_man3d_save_setup;

    /// `CrowdMan3d_SaveState`: used and unused groups (the real GroupSave
    /// writes through the same fake stream); fakes unwind at random calls.
    #[test]
    fn crowd_man3d_save_state_matches() {
        covered(
            ee::s11::f_003441a8__generated,
            crowd_man3d_save_state,
            200,
            &|c, seed| {
                crowd_man3d_save_setup(c, seed, 10);
            },
        );
    }

    pub(crate) use crate::game::ealib::seg_2b4578::tests::oc327_fake_gated;
    pub(crate) use crate::game::ealib::seg_2b4578::tests::oc327_hook;

    use std::sync::atomic::AtomicUsize;

    pub(crate) const RET_ALLOC: u32 = 2;

    pub(crate) const RET_BASE_CTOR: u32 = 4;

    oc327_hook!(
        oc327_fake_alloc,
        OC327_PREV_ALLOC,
        0x0031_7d70,
        RET_ALLOC,
        ee::s10::f_00317d70__generated
    );

    /// The allocator, shared by both create paths (installed once, chained).
    pub(crate) fn oc327_install_alloc() {
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc327_fake_alloc,
            &OC327_PREV_ALLOC,
        );
    }

    // --------------------------------------------------------- Debounce_Save

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    pub(crate) use crate::game::object::effectlink::tests::oc601_base;

    /// Gate word of this module's fake `EA_MemFree` (in the machine's RAM).
    pub(crate) const OC585_CTRL: u32 = DATA + 0x3f_0000;

    pub(crate) const OC585_MAGIC: u32 = 0x0585_f00d;

    /// Vtable of the test records: `+8` halfword and `+0xc` callee.
    pub(crate) const OC585_VTABLE: u32 = DATA + 0x28_0000;

    /// The record array and the `+0x1e8` block (kept out of the log area).
    pub(crate) const OC585_ARRAY: u32 = DATA + 0x20_0000;

    pub(crate) const OC585_BLOCK: u32 = DATA + 0x30_0000;

    pub(crate) static OC585_PREV_FREE: AtomicUsize = AtomicUsize::new(0);

    /// `EA_MemFree`: logs the call when the gate is set, otherwise runs the
    /// body the slot held before.
    pub(crate) fn oc585_fake_free(c: &mut Cpu) {
        if c.bus.read32(OC585_CTRL) == OC585_MAGIC {
            let ra = c.g[RA][0] as u32;
            fake(c, OC585_MEM_FREE, ra);
            return;
        }
        fall_back(c, &OC585_PREV_FREE, ee::s10::f_00317e98__generated);
    }

    pub(crate) fn oc585_install_free() {
        hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc585_fake_free,
            &OC585_PREV_FREE,
        );
    }

    /// A group at `DATA` with `count` records (count 0 and no array cover the
    /// short paths), a block at `+0x1e8`, and vtables for the record calls.
    pub(crate) fn oc585_group_setup(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x0034_4800, 0);
        c.bus.write32(OC585_CTRL, OC585_MAGIC);
        c.g[A0][0] = sx(DATA);
        let array = if seed % 5 == 0 { 0 } else { OC585_ARRAY };
        let count = seed % 4;
        c.bus.write32(DATA + 0x1ec, array);
        c.bus
            .write32(DATA + 0x1e8, if seed % 2 == 0 { 0 } else { OC585_BLOCK });
        if array != 0 {
            c.bus.write32(array - 0x10, count);
            for k in 0..count {
                c.bus.write32(array + 0xd0 * k + 0x84, OC585_VTABLE);
            }
            c.bus.write16(OC585_VTABLE + 8, 0x10);
            c.bus
                .write32(OC585_VTABLE + 0xc, crate::difftest::fakes::FAKE);
        }
    }

    #[test]
    fn crowd_man3d_group_free_meshes_matches() {
        oc585_install_free();
        check(
            ee::s11::f_00344800__generated,
            crowd_man3d_group_free_meshes,
            200,
            &|c, seed| {
                oc585_group_setup(c, seed);
                c.pc = 0x0034_4800;
            },
        );
    }

    // Fixture layout (inside the test data area, clear of the fakes' log).
    pub(crate) const PATH_OBJ: u32 = DATA + 0x1_0000;

    pub(crate) const PATH_BND: u32 = DATA + 0x1_0100;

    pub(crate) const PATH_P: u32 = DATA + 0x1_0200;

    pub(crate) const PATH_TABLE: u32 = DATA + 0x1_0300;

    pub(crate) const PATH_ENTRY: u32 = DATA + 0x1_0400;

    pub(crate) const PATH_BASE: u32 = DATA + 0x1_0500;

    pub(crate) const PATH_GFX: u32 = DATA + 0x1_1000;

    pub(crate) const PATH_WORLD: u32 = DATA + 0x1_2200;

    /// `cSpline_isVisible` cases: no table entry (seed % 3 == 0), an entry
    /// whose flag byte is clear (seed % 3 == 1), and a listed entry.
    pub(crate) fn path_setup(c: &mut Cpu, seed: u32) {
        oc601_base(c, seed, 0x3200);
        let mut r = Rng(0x3200 ^ seed as u64);
        let i = seed & 15;
        let j = (seed / 3) % 12;
        c.bus.write32(PATH_OBJ, (j << 8) | i);
        let entry = if seed % 3 == 0 { 0 } else { PATH_ENTRY };
        c.bus.write32(PATH_TABLE + 4 * i, entry);
        c.bus.write32(PATH_ENTRY + 0x44, PATH_BASE);
        let low = r.next_u32() & 0xff;
        let flags = if seed % 3 == 2 {
            ((1 + (seed / 3) % 5) << 8) | low
        } else {
            low
        };
        c.bus.write32(PATH_BASE + 4 * j, flags);
        c.bus.write32(GAME_GP + 0x16c8, PATH_BND);
        c.bus.write32(PATH_BND, PATH_P);
        c.bus.write32(PATH_P + 8, PATH_TABLE);
        c.bus.write32(GAME_GP + GFX_MANAGER_GP, PATH_GFX);
        c.bus.write32(PATH_GFX + GFX_WORLD, PATH_WORLD);
        c.bus.write16(PATH_WORLD + 0x2e8, (4 * (seed % 3)) as u16);
        c.bus.write16(PATH_WORLD + 0x158, 8);
        c.bus.write32(PATH_WORLD + 0x15c, fakes::FAKE + 0x40);
        c.bus.write32(PATH_WORLD + 0x2ec, fakes::FAKE + 0x80);
        c.g[A0][0] = PATH_OBJ as u64;
        c.pc = 0x0034_5320;
    }

    #[test]
    fn spline_modifier_is_path_visible_matches() {
        fakes::covered(
            ee::s11::f_00345320__generated,
            spline_modifier_is_path_visible,
            120,
            &|c, seed| path_setup(c, seed),
        );
    }

    #[test]
    fn crowd_man3d_group_create_meshes_matches() {
        check(
            ee::s11::f_003443a8__generated,
            crowd_man3d_group_create_meshes,
            200,
            &|c, seed| {
                machine(c, seed, 0x43a8, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x003443a8;
            },
        );
    }

    use std::ptr::addr_of_mut;

    // Group-removal fixtures.
    pub(crate) const GROUP: u32 = DATA + 0x2_0000;

    pub(crate) const WORLD: u32 = DATA + 0x2_1000;

    pub(crate) const BE: u32 = DATA + 0x2_1100;

    pub(crate) const TBL: u32 = DATA + 0x2_2000;

    pub(crate) const ELEM: u32 = DATA + 0x2_3000;

    pub(crate) const TBL2: u32 = DATA + 0x2_4000;

    pub(crate) const FREE_CTRL: u32 = DATA + 0x2_5000;

    pub(crate) const RESET_CTRL: u32 = DATA + 0x2_5010;

    pub(crate) const GROUP_MAGIC: u32 = 0x4752_4f50;

    pub(crate) static FREE_PREV: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static RESET_PREV: AtomicUsize = AtomicUsize::new(0);

    /// Gated fakes of the mesh free and the reset: they only return while
    /// their control words hold the magic, otherwise the real body runs.
    pub(crate) fn group_fake_free(c: &mut Cpu) {
        if c.bus.read32(FREE_CTRL) != GROUP_MAGIC {
            return fakes::fall_back(c, &FREE_PREV, ee::s11::f_00344800__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn group_fake_reset(c: &mut Cpu) {
        if c.bus.read32(RESET_CTRL) != GROUP_MAGIC {
            return fakes::fall_back(c, &RESET_PREV, ee::s11::f_003442e0__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn group_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_00344800),
            group_fake_free,
            &FREE_PREV,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_003442E0),
            group_fake_reset,
            &RESET_PREV,
        );
    }

    #[test]
    fn crowd_man3d_group_remove_section_matches() {
        group_install_fakes();
        check(
            ee::s11::f_00344898__generated,
            crowd_man3d_group_remove_section,
            200,
            &|c, seed| {
                let mut r = Rng(0x3448_9800 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0034_4898;
                let sec = (seed % 3) as u32 + 1;
                c.bus.write32(FREE_CTRL, GROUP_MAGIC);
                c.bus.write32(RESET_CTRL, GROUP_MAGIC);
                // Group: count at +0, entries of 8 bytes with the key word at +0xc.
                c.bus.write32(GROUP, seed % 4);
                for i in 0..32u32 {
                    let key = match r.next_u32() % 4 {
                        0 => 0xffff_ffff,
                        1 => sec,
                        _ => sec | ((r.next_u32() % 8) << 8),
                    };
                    c.bus.write32(GROUP + 8 * i + 0xc, key);
                }
                // World -> BE record -> section tables.
                c.bus.write32(GAME_GP.wrapping_sub(0x848), WORLD);
                c.bus.write32(WORLD, BE);
                c.bus.write32(BE + 8, TBL);
                for k in 0..256u32 {
                    let elem = if (seed + k) % 3 == 0 {
                        0
                    } else {
                        ELEM + 0x40 * (k % 4)
                    };
                    c.bus.write32(TBL + 4 * k, elem);
                }
                for e in 0..4u32 {
                    c.bus.write32(ELEM + 0x40 * e + 0x1c, TBL2);
                }
                for j in 0..256u32 {
                    let v = if (seed + j) % 2 == 0 { 0 } else { (j % 8) << 8 };
                    c.bus.write32(TBL2 + 4 * j, v);
                }
                c.g[A0][0] = sx(GROUP);
                c.g[A1][0] = sx(sec);
            },
        );
    }

    /// A game-globals address (`gp + off`) in the fixture.
    pub(crate) fn game_gp_at(off: u32) -> u32 {
        GAME_GP.wrapping_add(off)
    }

    #[test]
    fn crowd_man3d_group_render_matches() {
        check(
            ee::s11::f_00344e18__generated,
            crowd_man3d_group_render,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x344e, 0);
                let this = DATA + 0x1000;
                let gobj = DATA + 0x5000;
                let world = DATA + 0x6000;
                let world_obj = DATA + 0x6100;
                let tab = DATA + 0x6200;
                let base2 = DATA + 0x14000;
                c.pc = 0x0034_4e18;
                c.g[A0][0] = this as u64;
                c.bus.write32(game_gp_at(GP_CROWD_TABLE), DATA + 0x4000);
                c.bus.write32(DATA + 0x4000 + CROWD_TABLE_GRAPHICS, gobj);
                // Graphics object: the two draw slots (delta, function).
                c.bus.write16(gobj + 0x2f8, 0x40);
                c.bus.write32(gobj + 0x2fc, FAKE);
                c.bus.write16(gobj + 0x300, 0x80);
                c.bus.write32(gobj + 0x304, FAKE + 0x10);
                // World: its object, the instance table and the model tables.
                c.bus.write32(game_gp_at(GP_WORLD), world);
                c.bus.write32(world, world_obj);
                c.bus.write32(world_obj + 8, tab);
                c.bus
                    .write32(world_obj + 0x24, if seed % 2 == 0 { 6 } else { 7 });
                c.bus
                    .write32(world_obj + 0x3f0, if seed % 3 == 0 { 0 } else { 3 });
                for k in 0..256u32 {
                    let e = DATA + 0x10000 + 0x40 * k;
                    c.bus.write32(tab + 4 * k, if k % 3 == 0 { 0 } else { e });
                    c.bus.write32(e + 0x1c, base2);
                    c.bus.write32(base2 + 4 * k, (k % 4) << 8);
                }
                if seed % 7 == 0 {
                    c.bus.write8(0x7d, 0xff);
                }
                c.bus.write32(this + 4, 0);
                c.bus.write32(this + 0x110, 0);
                c.bus.write32(this + 0x114, seed % 4);
                c.bus.write32(this + GROUP_MATRICES, DATA + 0x7000);
                for i in 0..32u32 {
                    let rf = if (i + seed) % 5 == 0 {
                        u32::MAX
                    } else {
                        r.next_u32() & 0xffff
                    };
                    c.bus.write32(this + GROUP_REFS + 8 * i, rf);
                    c.bus.write32(this + 0x10 + 8 * i, r.next_u32() & 0xff);
                }
            },
        );
    }

    pub(crate) use crate::game::object::flexrailnode::tests::OC686_CTRL;
    pub(crate) use crate::game::object::flexrailnode::tests::OC686_MAGIC;

    pub(crate) use crate::game::object::flexrailnode::tests::OC686_INST_OBJ;

    pub(crate) use crate::game::intersect::worldsphtree::tests::oc686_put_floats;
    pub(crate) use crate::game::object::flexrailnode::tests::oc686_install;
    pub(crate) use crate::game::object::flexrailnode::tests::oc686_world_tables;

    /// `Conveyor_v42(self, hit)`: with a negative mesh index nothing happens.
    /// Otherwise the bone's world matrix is built from the bone chain
    /// (0..3 parents, from the bone table in the instance's model) and the
    /// object matrix returned by the virtual call at vtable `+0xc0/0xc4`
    /// (fake method, unwinding on some seeds); a flagged bone pushes the hit
    /// as a torque and impulse about its position, an unflagged one adds a
    /// torque about the bone's up axis.
    #[test]
    fn conveyor_v42_matches() {
        covered(
            ee::s11::f_00343130__generated,
            conveyor_v42,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0034_3130, 1);
                c.pc = 0x0034_3130;
                let (this, hit, vt, inst, model, bones, wmat, mats) = (
                    DATA + 0x1000,
                    DATA + 0x1400,
                    DATA + 0x1800,
                    DATA + 0x2000,
                    DATA + 0x2400,
                    DATA + 0x9000,
                    DATA + 0xb000,
                    DATA + 0xa000,
                );
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(hit);
                let mesh = if seed % 7 == 0 {
                    0xffff_fff0 | (r.next_u32() & 7)
                } else {
                    r.next_u32() % 5
                };
                c.bus.write32(hit + 0x5c, mesh);
                oc686_put_floats(c, &mut r, hit, 16, 4.0);
                c.bus.write32(this + 0xc, vt);
                c.bus.write16(vt + 0xc0, 0);
                c.bus.write32(vt + 0xc4, fakes::FAKE);
                c.bus.write32(fakes::LOG_RESULTS, wmat);
                c.bus.write32(this + 0x18, inst);
                c.bus.write32(inst + 0x80, model);
                c.bus.write32(model + 8, bones);
                // Bone i: parent id (-1 or a lower bone) and its matrix pointer.
                for i in 0..5u32 {
                    let parent = if i == 0 || r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() % i
                    };
                    c.bus.write32(bones + 16 * i, parent);
                    c.bus.write32(bones + 16 * i + 0xc, mats + 0x40 * i);
                    oc686_put_floats(c, &mut r, mats + 0x40 * i, 16, 2.0);
                }
                oc686_put_floats(c, &mut r, wmat, 16, 2.0);
                // Per-bone flags (inline at +0x20) and the push strength.
                for i in 0..8u32 {
                    c.bus
                        .write8(this + 0x20 + i, if r.next_u32() % 2 == 0 { 0 } else { 1 });
                }
                c.bus.write32(this + 0x1c, r.f32(10.0));
                // The up axis constant the unflagged branch transforms.
                oc686_put_floats(c, &mut r, 0x004f_f150, 4, 1.0);
            },
        );
    }

    /// `Conveyor_Render(self)`: the instance is drawn only if it is visible
    /// (a record byte of 0xff, or the camera's table entry says so: both
    /// table checks are exercised), the graphics manager's cull test (virtual
    /// call, fake; result 1 culls it on some seeds) passes, and then it makes
    /// the draw virtual call with the identity matrix scrolled by the UV.
    #[test]
    fn conveyor_render_matches() {
        covered(
            ee::s11::f_00343588__generated,
            conveyor_render,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0034_3588, 3);
                c.pc = 0x0034_3588;
                let (this, inst, holder, cam, gfx, gvt) = (
                    DATA + 0x1000,
                    DATA + 0x2000,
                    DATA + 0x3000,
                    DATA + 0x4000,
                    DATA + 0x5000,
                    DATA + 0x6000,
                );
                c.g[A0][0] = sx(this);
                c.bus.write32(this + 0x18, inst);
                oc686_put_floats(c, &mut r, this + 0x40, 2, 8.0);
                c.bus.write32(GAME_GP + 0x16c8, holder);
                c.bus.write32(holder, cam);
                c.bus.write32(GAME_GP + 0x2a90, gfx);
                c.bus.write32(gfx + 0x10d8, gvt);
                for off in [0x158, 0x2e8, 0x300] {
                    c.bus.write16(gvt + off, (4 * (r.next_u32() % 4)) as u16);
                }
                for off in [0x15c, 0x2ec, 0x304] {
                    c.bus.write32(gvt + off, fakes::FAKE + 0x20);
                }
                // The cull test's result: 1 culls the instance.
                c.bus
                    .write32(fakes::LOG_RESULTS + 4, (seed % 3 == 0) as u32);
                oc686_put_floats(c, &mut r, inst + 0x60, 6, 20.0);
                // Visibility: record byte 0xff, else the camera's table entries.
                let byte = if seed % 4 == 0 {
                    0xff
                } else {
                    r.next_u32() % 4
                };
                let idx = r.next_u32() % 4;
                c.bus.write8(inst + 0x7d, byte as u8);
                c.bus.write16(inst + 0x7e, idx as u16);
                let e1 = if seed % 5 < 3 { 6 } else { r.next_u32() };
                let e2 = if seed % 3 < 2 { 3 } else { r.next_u32() };
                c.bus.write32(cam + 0x24 + 8 * (byte % 4), e1);
                c.bus.write32(cam + 0x3f0 + 0x18 * idx, e2);
                oc686_put_floats(c, &mut r, 0x004f_f1a0, 16, 2.0);
            },
        );
    }

    /// `CrowdMan3d_GroupBuildMatrices(self)`: reads the group's instance scale
    /// through the world table (the instance may be missing: scale from
    /// address 0x84), then for each of 0..4 entries builds its output matrix:
    /// copied from the entry's own matrix or from the source array
    /// (entry flag), or (parent index set) multiplied by an already built
    /// parent matrix, with the translation row scaled. `World_GetInstance`
    /// is a gated fake; unwinds at it.
    #[test]
    fn crowd_man3d_group_build_matrices_matches() {
        oc686_install();
        covered(
            ee::s11::f_00344aa0__generated,
            crowd_man3d_group_build_matrices,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0034_4aa0, 1);
                c.pc = 0x0034_4aa0;
                c.bus.write32(OC686_CTRL, OC686_MAGIC);
                let (this, group, list, out, src, mats) = (
                    DATA + 0x1000,
                    DATA + 0x2_0000,
                    DATA + 0x2_0400,
                    DATA + 0x2_1000,
                    DATA + 0x2_2000,
                    DATA + 0x2_3000,
                );
                c.g[A0][0] = sx(this);
                let id = (r.next_u32() % 4) << 8 | (r.next_u32() % 4);
                c.bus.write32(this + 4, id);
                c.bus.write32(this + 0x1e8, out);
                c.bus.write32(this + 0x1ec, src);
                c.bus.write32(this + 0x1f0, group);
                let n = r.next_u32() % 5;
                c.bus.write32(group + 4, n);
                c.bus.write32(group + 8, list);
                oc686_world_tables(c, &mut r, seed, seed % 6 == 0);
                if seed % 6 == 0 || seed % 11 == 0 {
                    // No instance scale: the read hits address 0x84 instead.
                } else {
                    oc686_put_floats(c, &mut r, OC686_INST_OBJ + 0x84, 1, 3.0);
                }
                oc686_put_floats(c, &mut r, out, 0x40, 2.0);
                oc686_put_floats(c, &mut r, src, 0xd0, 2.0);
                for i in 0..4u32 {
                    let e = list + 0x10 * i;
                    // Parent: none, or an earlier entry.
                    let parent = if i == 0 || r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() % i
                    };
                    c.bus.write32(e, parent);
                    c.bus.write32(
                        e + 8,
                        if r.next_u32() % 2 == 0 {
                            0
                        } else {
                            r.next_u32() | 1
                        },
                    );
                    c.bus.write32(e + 0xc, mats + 0x40 * i);
                    oc686_put_floats(c, &mut r, mats + 0x40 * i, 16, 2.0);
                }
            },
        );
    }

    #[test]
    fn conveyor_ctor_2_matches() {
        check(
            ee::s11::f_003430d0__generated,
            conveyor_ctor_2_2,
            200,
            &|c, seed| {
                machine(c, seed, 0x30d0, 0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (seed % 2) as u64;
                c.pc = 0x003430d0;
            },
        );
    }
}
