//! `src/object/debouncenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::object::effectlink::GFX_MANAGER_GP;
pub(crate) use crate::game::object::effectlink::GFX_WORLD;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_5320,
        spline_modifier_is_path_visible,
        "SplineModifier_IsPathVisible",
    ),
    (0x0034_3588, conveyor_render, "Conveyor_Render"),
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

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

    pub(crate) use crate::game::object::effectlink::tests::oc601_base;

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

    // Group-removal fixtures.

    pub(crate) use crate::game::intersect::worldsphtree::tests::oc686_put_floats;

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
}
