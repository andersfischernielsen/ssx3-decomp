//! `src/object/debouncenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {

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

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::covered;

    use ssx3_ee as ee;

    // ------------------------------------------ MultiSplineModifier_DebugDrawPath

    // -----------------------------------------------------------------------
    // 0x343bc0 CrowdMan3d_Reset.

    // ------------------------------------------------------------ objects

    // ------------------------------------------------------------------
    // World and modifiers.

    // ------------------------------------------------------------------
    // World objects, FX, rails.

    // --------------------------------------------------------------- crowd/pads

    use crate::difftest::DATA;
    use crate::difftest::Rng;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::machine;

    pub(crate) const CROWD: u32 = DATA;

    pub(crate) const CROWD_STREAM: u32 = DATA + 0x1000;

    pub(crate) const CROWD_STREAM_VT: u32 = DATA + 0x1100;

    /// Five crowd groups, used (random id) or unused (-1), and a stream
    /// whose Write (+0xc) is a fake.
    pub(crate) fn crowd_man3d_save_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        let mut r = machine(c, seed, 0x0034_41a8, calls);
        c.pc = 0x0034_41a8;
        for g in 0..5 {
            let id = if (seed >> g) & 1 == 0 || seed % 5 == 0 {
                0xffff_ffff
            } else {
                r.next_u32() % 64
            };
            c.bus
                .write32(CROWD + g * CROWD_GROUP_SIZE + CROWD_GROUP_ID, id);
        }
        c.bus.write32(CROWD_STREAM, CROWD_STREAM_VT);
        c.bus
            .write16(CROWD_STREAM_VT + 0x8, (r.next_u32() % 0x40) as u16 & !3);
        c.bus.write32(CROWD_STREAM_VT + 0xc, FAKE);
        c.g[A0][0] = sx(CROWD);
        c.g[A1][0] = sx(CROWD_STREAM);
        r
    }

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

    // --------------------------------------------------------- Debounce_Save

    // Fixture layout (inside the test data area, clear of the fakes' log).

    // Group-removal fixtures.
}
