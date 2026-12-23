//! `src/sound/icepick/worldtriggermanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event;
use crate::events::event_due;

pub(crate) use crate::game::worldpainter::quadtree::oc1052_at;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x002b_7410,
    world_sound_unlink_emitter,
    "cWorldSound_UnlinkEmitter",
)];

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// World sound octree.

// ---------------------------------------------------------------------------
// Helpers.

/// A `gp_2`-relative global.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// WorldTriggerManager_FlagAllActive.

// ---------------------------------------------------------------------------
// World trigger manager.

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// 0x002b63d0 WorldTriggerManager_GetTriggerInfo
// ---------------------------------------------------------------------------

pub(crate) mod emitter {}

// ---------------------------------------------------------------------------
// cWorldSound_RefreshNearbyEmitters (0x2b75d0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// WorldTriggerManager_Update (0x2b5d78)

// ------------------------------------------------------- cWorldSound_Update

// ---------------------------------------------------------------------------
// WorldSound_ComputeFalloff (0x002b82b8)

// ---------------------------------------------------------------------------
// 0x002b5f60 WorldTriggerManager_PlayTriggerSound

// ---------------------------------------------------------------------------
// 0x002b8190 cWorldSound_GetTriggerIds

// ---------------------------------------------------------------------------
// WorldTriggerInstance_Update (0x2b4c38).

// SSXAudioSystem_GetInstance

// SSXAudioSystem_FindRider

// SSXAudioSystem_GetChannelGainPtr

// Audio_PlayPushedSound

// ---------------------------------------------------------------------------
// cWorldSound_InsertEmitter (0x2b7318)

/// Entry of `cWorldSound_UnlinkEmitter` (the dispatcher's entry `pc`).
pub(crate) const UNLINK_EMITTER_ENTRY: u32 = 0x002b_7410;

/// `cWorldSound_ComputeRegionBounds` (0x2b6cf8).
pub(crate) const WS_COMPUTE_REGION_BOUNDS: Callee = Callee {
    addr: 0x002b_6cf8,
    f: ee::s08::cWorldSound_ComputeRegionBounds,
};

/// `cWorldSound_RemoveEmitter` (0x2b77c0).
pub(crate) const WS_REMOVE_EMITTER: Callee = Callee {
    addr: 0x002b_77c0,
    f: ee::s08::cWorldSound_RemoveEmitter,
};

/// `void cWorldSound_UnlinkEmitter(self, e)` (0x2b7410): takes emitter `e` out of
/// the world-sound grid cell (and frees the cell's list when `e` was its last
/// instance) and removes it from the overlap list. A null `e` does nothing.
/// Written as the generated dispatcher's normal entry; any other `pc` (a resume
/// after an unwound callee or event) runs the generated body.
pub fn world_sound_unlink_emitter(c: &mut Cpu) {
    if c.pc != UNLINK_EMITTER_ENTRY {
        return world_sound_unlink_emitter_resume(c);
    }
    guest(c, unlink_emitter_body);
}

/// Native resume of `world_sound_unlink_emitter` (converted from the `generated` body): any entry
/// other than 0x002b7410, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn world_sound_unlink_emitter_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002b7410 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S2][0] = c.g[A0][0];
                    let t = c.g[S1][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[RA][0]);
                    if t {
                        pc = 0x002b75b4;
                        continue;
                    }
                    pc = 0x002b7430;
                    continue;
                }
                0x002b7430 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    if t {
                        pc = 0x002b75b8;
                        continue;
                    }
                    pc = 0x002b743c;
                    continue;
                }
                0x002b743c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = c.g[V1][0] == 0u64;
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x002b75b8;
                        continue;
                    }
                    pc = 0x002b744c;
                    continue;
                }
                0x002b744c => {
                    c.cycles += 50;
                    c.g[RA][0] = sx(0x002b7454);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002b6cf8,
                        f: ee::s08::cWorldSound_ComputeRegionBounds,
                    }
                    .call(c, 0x002b7454)?;
                    c.g[RA][0] = sx(0x002b745c);
                    call_ptr(c, 0x0028b1c8, 0x002b745c)?;
                    c.lwc1(6, c.g[SP][0] as u32);
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x20));
                    c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x38));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x3c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x002b74b8);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x002b74b8)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[A3][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A2][0] = c.g[S1][0];
                    if c.g[A3][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x002b7504);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x002b7504)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7514;
                    continue;
                }
                0x002b7514 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7520;
                    continue;
                }
                0x002b7520 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b752c;
                    continue;
                }
                0x002b752c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7538;
                    continue;
                }
                0x002b7538 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7544;
                    continue;
                }
                0x002b7544 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7550;
                    continue;
                }
                0x002b7550 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b755c;
                    continue;
                }
                0x002b755c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x002b7570;
                        continue;
                    }
                    pc = 0x002b7568;
                    continue;
                }
                0x002b7568 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7570;
                    continue;
                }
                0x002b7570 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0u64;
                    pc = 0x002b7578;
                    continue;
                }
                0x002b7578 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x002b7568) {
                            return Ok(());
                        }
                        pc = 0x002b7568;
                        continue;
                    }
                    pc = 0x002b7584;
                    continue;
                }
                0x002b7584 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b7578) {
                            return Ok(());
                        }
                        pc = 0x002b7578;
                        continue;
                    }
                    pc = 0x002b7590;
                    continue;
                }
                0x002b7590 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x002b7594;
                    continue;
                }
                0x002b7594 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002b75ac;
                        continue;
                    }
                    pc = 0x002b759c;
                    continue;
                }
                0x002b759c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b75a4);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x002b75a4)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[A0][0] = c.g[S2][0];
                    pc = 0x002b75ac;
                    continue;
                }
                0x002b75ac => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002b75b4);
                    c.g[A1][0] = c.g[S1][0];
                    Callee {
                        addr: 0x002b77c0,
                        f: ee::s08::cWorldSound_RemoveEmitter,
                    }
                    .call(c, 0x002b75b4)?;
                    pc = 0x002b75b4;
                    continue;
                }
                0x002b75b4 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    pc = 0x002b75b8;
                    continue;
                }
                0x002b75b8 => {
                    c.cycles += 5;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002b7410, 0x002b75cc);
                    return Ok(());
                }
            }
        }
    });
}

pub(crate) fn unlink_emitter_body(c: &mut Cpu) -> Flow {
    c.cycles += 8;
    let f = Frame::open(c, 0x90);
    f.save(c, S1, 0x70);
    f.save(c, S2, 0x60);
    c.g[S1][0] = c.g[A1][0];
    f.save(c, S0, 0x80);
    c.g[S2][0] = c.g[A0][0];
    let null_e = c.g[S1][0] == 0;
    f.save_ra(c, 0x50);
    if null_e {
        return unlink_emitter_exit_full(c, f);
    }
    // 0x2b7430: the grid cell of the emitter.
    c.cycles += 3;
    let cell = oc1052_at(c, S1, 0xc).lw(c);
    c.g[V0][0] = cell;
    let no_cell = cell == 0;
    f.restore(c, S0, 0x80);
    if no_cell {
        return unlink_emitter_exit(c, f);
    }
    // 0x2b743c: the cell's first list entry.
    c.cycles += 4;
    let first = oc1052_at(c, S1, 0x10).lw(c);
    c.g[V0][0] = first;
    c.g[V1][0] = oc1052_at(c, V0, 4).lw(c);
    let no_entry = c.g[V1][0] == 0;
    c.g[A3][0] = sx(sp(c).wrapping_add(0x10));
    if no_entry {
        return unlink_emitter_exit(c, f);
    }
    // 0x2b744c: bounds of the emitter, then the audio and world calls.
    c.cycles += 50;
    c.g[A2][0] = c.g[SP][0];
    WS_COMPUTE_REGION_BOUNDS.call(c, 0x002b_7454)?;
    call_ptr(c, 0x0028_b1c8, 0x002b_745c)?;
    c.lwc1(6, sp(c));
    c.g[A0][0] = sx(sp(c).wrapping_add(0x40));
    c.lwc1(5, sp(c).wrapping_add(4));
    c.g[A1][0] = sx(sp(c).wrapping_add(0x20));
    c.lwc1(1, sp(c).wrapping_add(8));
    c.lwc1(2, sp(c).wrapping_add(0x10));
    c.lwc1(3, sp(c).wrapping_add(0x14));
    c.lwc1(4, sp(c).wrapping_add(0x18));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 0);
    c.g[S0][0] = oc1052_at(c, V0, 0x20).lw(c);
    c.swc1(6, sp(c).wrapping_add(0x20));
    c.swc1(5, sp(c).wrapping_add(0x24));
    c.swc1(1, sp(c).wrapping_add(0x28));
    c.swc1(2, sp(c).wrapping_add(0x30));
    c.swc1(3, sp(c).wrapping_add(0x34));
    c.swc1(4, sp(c).wrapping_add(0x38));
    c.swc1(0, sp(c).wrapping_add(0x3c));
    c.swc1(0, sp(c).wrapping_add(0x2c));
    let count = oc1052_at(c, S0, 0xa0).lw(c);
    let count = sx((count as u32).wrapping_add(1));
    c.g[V0][0] = count;
    oc1052_at(c, S0, 0xa0).sw(c, count);
    call_ptr(c, 0x0032_8f28, 0x002b_74b8)?;
    // 0x2b74b8: which of the two candidate cells the emitter belongs to.
    c.g[V0][0] = oc1052_at(c, SP, 0x44).lw(c);
    c.g[A3][0] = u64::MAX;
    c.g[A0][0] = oc1052_at(c, SP, 0x48).lw(c);
    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
    c.g[A1][0] = oc1052_at(c, SP, 0x4c).lw(c);
    if c.g[V0][0] != 0 {
        c.g[V1][0] = c.g[S0][0];
    }
    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
    if c.g[A0][0] != 0 {
        c.g[V0][0] = c.g[V1][0];
    }
    c.g[A1][0] = 2;
    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
    c.g[A2][0] = c.g[S1][0];
    if c.g[A3][0] != 0 {
        c.g[S0][0] = c.g[V0][0];
    }
    c.g[A0][0] = oc1052_at(c, S0, 0x10).lw(c);
    c.g[A3][0] = sx(sp(c).wrapping_add(0x40));
    c.g[T0][0] = c.g[S0][0];
    call_ptr(c, 0x0032_84b8, 0x002b_7504)?;
    // 0x2b7504 .. 0x2b755c: is any of the cell's six slots in use?
    c.g[V1][0] = oc1052_at(c, S0, 0x10).lw(c);
    c.g[V0][0] = oc1052_at(c, V1, 0).lw(c);
    let mut busy = c.g[V0][0] != 0;
    c.g[V0][0] = 0;
    if !busy {
        for off in [4u32, 8, 0xc, 0x10, 0x14, 0x18] {
            c.cycles += 3;
            c.g[V0][0] = oc1052_at(c, V1, off).lw(c);
            busy = c.g[V0][0] != 0;
            c.g[V0][0] = 0;
            if busy {
                break;
            }
        }
    }
    // Slot-scan tail: 0x2b755c (the last slot, then the walk over the rest).
    let mut walk = false;
    if !busy {
        c.cycles += 3;
        c.g[V0][0] = oc1052_at(c, V1, 0x1c).lw(c);
        let last_empty = c.g[V0][0] == 0;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
        if last_empty {
            walk = true;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
    }
    // 0x2b7570 .. 0x2b7590: walk the remaining slots, four at a time.
    if walk {
        c.cycles += 2;
        c.g[A0][0] = 0;
        loop {
            c.cycles += 3;
            c.g[V0][0] = oc1052_at(c, V1, 0).lw(c);
            let used = c.g[V0][0] != 0;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
            if used {
                if event_due(c) && deliver_event(c, 0x002b_7568) {
                    return Ok(());
                }
                c.cycles += 2;
                c.g[V0][0] = 0;
                break;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
            let more = c.g[V0][0] != 0;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(4));
            if more {
                if event_due(c) && deliver_event(c, 0x002b_7578) {
                    return Ok(());
                }
                continue;
            }
            c.cycles += 1;
            c.g[V0][0] = 1;
            break;
        }
    }
    // 0x2b7594: the cell is empty when V0 is 1: free its list.
    c.cycles += 2;
    let cell_empty = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S2][0];
    if cell_empty {
        c.cycles += 4;
        c.g[A0][0] = oc1052_at(c, S0, 0x10).lw(c);
        call_ptr(c, 0x0031_7e50, 0x002b_75a4)?;
        oc1052_at(c, S0, 0x10).sw(c, 0);
        c.g[A0][0] = c.g[S2][0];
    }
    // 0x2b75ac: unlink the emitter from the overlap list.
    c.cycles += 2;
    c.g[A1][0] = c.g[S1][0];
    WS_REMOVE_EMITTER.call(c, 0x002b_75b4)?;
    unlink_emitter_exit_full(c, f)
}

/// 0x2b75b4: restore `s0`, then the common epilogue.
pub(crate) fn unlink_emitter_exit_full(c: &mut Cpu, f: Frame) -> Flow {
    c.cycles += 1;
    f.restore(c, S0, 0x80);
    unlink_emitter_exit(c, f)
}

/// 0x2b75b8: restore `s1`, `s2` and `ra`, pop the frame.
pub(crate) fn unlink_emitter_exit(c: &mut Cpu, f: Frame) -> Flow {
    c.cycles += 5;
    f.restore(c, S1, 0x70);
    f.restore(c, S2, 0x60);
    f.restore_ra(c, 0x50);
    f.close(c);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::driven;

    use crate::difftest::fakes;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // Looping helpers.

    driven!(gen_flag_all_active, ssx3_ee::s08::f_002b6a68__generated);

    // ----------------------------------------------------------- triggers

    // -- 0x002b63d0 WorldTriggerManager_GetTriggerInfo ------------------

    // -- 0x002b8190 cWorldSound_GetTriggerIds --------------------------------

    driven!(oc325_gen_trigger_ids, ee::s08::f_002b8190__generated);

    use std::sync::atomic::AtomicUsize;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_CTRL;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_MAGIC;

    pub(crate) use crate::game::fe::ovtemplatedialog::tests::oc784_mail;

    /// The "first n calls return 1" counter of the fake for `addr`.
    pub(crate) fn oc784_count(addr: u32) -> u32 {
        DATA + 0x30_4000 + (addr & 0xffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (or 1 while its counter runs) unless it
    /// unwound.
    pub(crate) fn oc784_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc784_mail(addr));
        let count = c.bus.read32(oc784_count(addr));
        if count > 0 {
            c.bus.write32(oc784_count(addr), count - 1);
        }
        fakes::fake_call(c, addr);
        if c.pc == ra {
            if count > 0 {
                c.g[V0][0] = 1;
            } else if mail != 0 {
                c.g[V0][0] = match mail {
                    1 => 0,
                    m => (m - 3) as u64,
                };
            }
        }
    }

    macro_rules! oc784_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC784_CTRL) != OC784_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc784_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc784_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc784_fakes!(
        (
            oc784_fk_14dc80,
            OC784_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc784_fk_14dd58,
            OC784_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc784_fk_227f80,
            OC784_PREV_00227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc784_fk_152948,
            OC784_PREV_00152948,
            ee::s01::OVERRIDE_00152948,
            ee::s01::f_00152948__generated,
            0x0015_2948
        ),
        (
            oc784_fk_1d9948,
            OC784_PREV_001D9948,
            ee::s04::OVERRIDE_001D9948,
            ee::s04::f_001d9948__generated,
            0x001d_9948
        ),
        (
            oc784_fk_23ca28,
            OC784_PREV_0023CA28,
            ee::s06::OVERRIDE_0023CA28,
            ee::s06::f_0023ca28__generated,
            0x0023_ca28
        ),
        (
            oc784_fk_152688,
            OC784_PREV_00152688,
            ee::s01::OVERRIDE_00152688,
            ee::s01::f_00152688__generated,
            0x0015_2688
        ),
        (
            oc784_fk_14e048,
            OC784_PREV_0014E048,
            ee::s01::OVERRIDE_0014E048,
            ee::s01::f_0014e048__generated,
            0x0014_e048
        ),
        (
            oc784_fk_152ba8,
            OC784_PREV_00152BA8,
            ee::s01::OVERRIDE_00152BA8,
            ee::s01::f_00152ba8__generated,
            0x0015_2ba8
        ),
        (
            oc784_fk_2ade88,
            OC784_PREV_002ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc784_fk_317e30,
            OC784_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc784_fk_2ab9e0,
            OC784_PREV_002AB9E0,
            ee::s08::OVERRIDE_002AB9E0,
            ee::s08::f_002ab9e0__generated,
            0x002a_b9e0
        ),
        (
            oc784_fk_2ad848,
            OC784_PREV_002AD848,
            ee::s08::OVERRIDE_002AD848,
            ee::s08::f_002ad848__generated,
            0x002a_d848
        ),
        (
            oc784_fk_39fe00,
            OC784_PREV_0039FE00,
            ee::s13::OVERRIDE_0039FE00,
            ee::s13::f_0039fe00__generated,
            0x0039_fe00
        ),
        (
            oc784_fk_2b3eb0,
            OC784_PREV_002B3EB0,
            ee::s08::OVERRIDE_002B3EB0,
            ee::s08::f_002b3eb0__generated,
            0x002b_3eb0
        ),
        (
            oc784_fk_2a77f8,
            OC784_PREV_002A77F8,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8
        ),
        (
            oc784_fk_2a7c68,
            OC784_PREV_002A7C68,
            ee::s08::OVERRIDE_002A7C68,
            ee::s08::f_002a7c68__generated,
            0x002a_7c68
        ),
        (
            oc784_fk_2a7a20,
            OC784_PREV_002A7A20,
            ee::s08::OVERRIDE_002A7A20,
            ee::s08::f_002a7a20__generated,
            0x002a_7a20
        ),
        (
            oc784_fk_41aa88,
            OC784_PREV_0041AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88
        ),
        (
            oc784_fk_2a7ff8,
            OC784_PREV_002A7FF8,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8
        ),
        (
            oc784_fk_2b3ee8,
            OC784_PREV_002B3EE8,
            ee::s08::OVERRIDE_002B3EE8,
            ee::s08::f_002b3ee8__generated,
            0x002b_3ee8
        ),
        (
            oc784_fk_2a7f90,
            OC784_PREV_002A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90
        ),
        (
            oc784_fk_4165a8,
            OC784_PREV_004165A8,
            ee::s15::OVERRIDE_004165A8,
            ee::s15::f_004165a8__generated,
            0x0041_65a8
        ),
        (
            oc784_fk_2a7890,
            OC784_PREV_002A7890,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890
        ),
        (
            oc784_fk_20a380,
            OC784_PREV_0020A380,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020_a380
        ),
        (
            oc784_fk_317670,
            OC784_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc784_fk_39d860,
            OC784_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc784_fk_417828,
            OC784_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc784_fk_3a1000,
            OC784_PREV_003A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc784_fk_317f38,
            OC784_PREV_00317F38,
            ee::s10::OVERRIDE_00317F38,
            ee::s10::f_00317f38__generated,
            0x0031_7f38
        ),
        (
            oc784_fk_3e22f0,
            OC784_PREV_003E22F0,
            ee::s14::OVERRIDE_003E22F0,
            ee::s14::f_003e22f0__generated,
            0x003e_22f0
        ),
    );

    pub(crate) use crate::game::worldpainter::quadtree::tests::oc1052_machine;

    #[test]
    fn world_sound_unlink_emitter_matches() {
        check(
            ee::s08::f_002b7410__generated,
            world_sound_unlink_emitter,
            300,
            &|c, seed| {
                oc1052_machine(c, seed, 0x1052_0001);
                c.pc = UNLINK_EMITTER_ENTRY;
                let emitter = DATA + 0x1000;
                c.g[A0][0] = sx(DATA + 0x2000);
                // Null emitter, a missing cell, a cell with no first entry, and the full path.
                c.g[A1][0] = if seed % 7 == 0 { 0 } else { sx(emitter) };
                c.bus
                    .write32(emitter + 0xc, if seed % 3 == 1 { 0 } else { DATA + 0x1100 });
                c.bus.write32(emitter + 0x10, DATA + 0x1200);
                c.bus
                    .write32(DATA + 0x1204, if seed % 3 == 2 { 0 } else { DATA + 0x1300 });
                c.bus.write32(DATA + 0x1300, seed);
                c.bus.write32(DATA + 0x1320, seed.wrapping_mul(3));
            },
        );
    }

    /// Gated fakes of the callees (hooked once per process; with the gate off
    /// they run the body they replaced).
    macro_rules! oc1548_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1548_CTRL) != OC1548_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*

        };
    }

    oc1548_fakes! {}

    // WorldPainter_StaticInit's callee cWorldSound_StaticInit.
}
