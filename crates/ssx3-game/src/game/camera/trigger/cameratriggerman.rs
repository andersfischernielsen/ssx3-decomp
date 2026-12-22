//! `src/camera/trigger/cameratriggerman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::call::Frame;
use crate::events::back_edge_unwinds;

pub(crate) use crate::game::main::ssxapp::oc429_at;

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
        0x0016_fbb8,
        camera_line_bound_obj_clamp_point,
        "CameraLineBoundObj_ClampPoint",
    ),
    (
        0x0016_ca18,
        camera_trigger_man_remove_trigger_regions,
        "CameraTriggerMan_RemoveTriggerRegions",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Return addresses of the four `GetView` bodies: the addresses their calls
/// come back to, relative to the function's entry.
pub(crate) mod ret {}

/// Fields of a line-bound object (the matrix source).
pub(crate) mod line_bound {}

// ---------------------------------------------------------------------------
// Camera triggers.

// ---------------------------------------------------------------------------
// Camera bound object.

// ---------------------------------------------------------------------------
// Line-bound endpoints.

// ---------------------------------------------------------------------------
// CameraTriggerMan_EmptyGlobalCall.

// ---------------------------------------------------------------------------
// Camera trigger stack and array element destructors.

// ---------------------------------------------------------------------------
// `CameraTriggerMan_PopTriggerStack` (0x0016d260).
//
// `int CameraTriggerMan::PopTriggerStack(TriggerStack* s, int key, int* changed,
//  int* out)`: remove `key` from the stack; report whether the top changed.

// ---------------------------------------------------------------------------
// Small helpers.

// ---------------------------------------------------------------------------
// CameraTriggerMan_UpdateForRider.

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

/// `base + off` with `base` a register's low word (the generated
/// `(c.g[R][0] as u32).wrapping_add(off)`).
#[inline(always)]
pub(crate) fn lbcp_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    r32(c, reg).wrapping_add(off)
}

/// `base - back` with `base` a register's low word (the generated
/// `wrapping_sub`).
#[inline(always)]
pub(crate) fn lbcp_back(c: &Cpu, reg: usize, back: u32) -> u32 {
    r32(c, reg).wrapping_sub(back)
}

/// `void CameraLineBoundObj_ClampPoint(cCTBoundObjLine* src, Vec4* point)`
/// (0x16fbb8; C++ `cCTBoundObjLine_limitPoint`). The line's two end points
/// (`Point[0]`, `Point[1]`) are mapped by the object's transform (translate
/// by `Pos`, rotate by pitch, roll and heading, scale), and `point` is
/// replaced by its projection onto the line through them: `pts[0] + dir * t`,
/// with `t = dot(point - pts[0], dir) / dot(dir, dir)`. The generated body has
/// no clamp to the segment, so `t` is not limited to [0, 1]. The transform
/// is built as VU0 products on stack copies of the identity matrix.
pub fn camera_line_bound_obj_clamp_point(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 417;
        // Copy the identity matrix to the stack, then load the object (src) and
        // its transform inputs; the C++ builds the matrix from them.
        c.g[SP][0] = sx(lbcp_back(c, SP, 0x150));
        c.g[V0][0] = 0x500000;
        c.sq(18, lbcp_at(c, SP, 0x110));
        c.g[V0][0] = sx(lbcp_back(c, V0, 0xe60));
        c.sq(19, lbcp_at(c, SP, 0x100));
        c.g[S2][0] = c.g[A0][0];
        c.sq(16, lbcp_at(c, SP, 0x130));
        c.g[S3][0] = c.g[A1][0];
        c.sq(17, lbcp_at(c, SP, 0x120));
        c.sd(lbcp_at(c, SP, 0xf0), c.g[RA][0]);
        c.swc1(20, lbcp_at(c, SP, 0x140));
        c.lqc2(1, r32(c, V0));
        c.lqc2(2, lbcp_at(c, V0, 0x10));
        c.lqc2(3, lbcp_at(c, V0, 0x20));
        c.lqc2(4, lbcp_at(c, V0, 0x30));
        c.sqc2(1, r32(c, SP));
        c.sqc2(2, lbcp_at(c, SP, 0x10));
        c.sqc2(3, lbcp_at(c, SP, 0x20));
        c.sqc2(4, lbcp_at(c, SP, 0x30));
        c.lwc1(0, r32(c, S2));
        c.lwc1(1, lbcp_at(c, S2, 0x4));
        c.lwc1(2, lbcp_at(c, S2, 0x8));
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 20);
        c.swc1(0, lbcp_at(c, SP, 0x40));
        c.swc1(1, lbcp_at(c, SP, 0x44));
        c.swc1(2, lbcp_at(c, SP, 0x48));
        c.swc1(20, lbcp_at(c, SP, 0x4c));
        c.lqc2(4, r32(c, SP));
        c.lqc2(5, lbcp_at(c, SP, 0x10));
        c.lqc2(6, lbcp_at(c, SP, 0x20));
        c.lqc2(7, lbcp_at(c, SP, 0x30));
        c.lqc2(8, lbcp_at(c, SP, 0x40));
        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
        c.sqc2(12, lbcp_at(c, SP, 0x30));
        c.lwc1(12, lbcp_at(c, S2, 0x10));
        c.g[A0][0] = sx(lbcp_at(c, SP, 0xd0));
        c.g[S0][0] = c.g[SP][0];
        c.g[A1][0] = sx(lbcp_at(c, SP, 0xd4));
        // fSinCos (0x31be50) on each angle: the rotation matrices.
        call_ptr(c, 0x0031be50, 0x0016fc64)?;
        c.lwc1(11, lbcp_at(c, SP, 0xd4));
        c.g[V0][0] = 0x500000;
        c.g[V1][0] = sx(lbcp_back(c, V0, 0xec0));
        c.lwc1(0, lbcp_back(c, V0, 0xec0));
        c.sub_s(1, 20, 11);
        c.lwc1(3, lbcp_at(c, V1, 0x8));
        c.lwc1(6, lbcp_at(c, V1, 0x4));
        c.g[A0][0] = sx(lbcp_at(c, SP, 0x50));
        c.lwc1(8, lbcp_at(c, SP, 0xd0));
        c.mul_s(2, 1, 3);
        c.sw(lbcp_at(c, SP, 0x80), 0u64);
        c.mul_s(4, 1, 0);
        c.sw(lbcp_at(c, SP, 0x84), 0u64);
        c.mul_s(1, 1, 6);
        c.sw(lbcp_at(c, SP, 0x88), 0u64);
        c.mul_s(13, 8, 3);
        c.sw(lbcp_at(c, SP, 0x5c), 0u64);
        c.mul_s(12, 8, 0);
        c.sw(lbcp_at(c, SP, 0x6c), 0u64);
        c.mul_s(9, 2, 3);
        c.sw(lbcp_at(c, SP, 0x7c), 0u64);
        c.mul_s(10, 4, 3);
        c.swc1(20, lbcp_at(c, SP, 0x8c));
        c.mul_s(5, 2, 0);
        c.mul_s(7, 4, 0);
        c.mul_s(3, 1, 3);
        c.mul_s(0, 1, 0);
        c.mul_s(8, 8, 6);
        c.mul_s(2, 2, 6);
        c.mul_s(4, 4, 6);
        c.mul_s(1, 1, 6);
        c.add_s(5, 5, 8);
        c.sub_s(0, 0, 13);
        c.sub_s(2, 2, 12);
        c.add_s(9, 9, 11);
        c.swc1(5, lbcp_at(c, SP, 0x58));
        c.add_s(7, 7, 11);
        c.swc1(0, lbcp_at(c, SP, 0x54));
        c.add_s(4, 4, 13);
        c.swc1(2, lbcp_at(c, SP, 0x68));
        c.sub_s(10, 10, 8);
        c.swc1(9, lbcp_at(c, SP, 0x78));
        c.add_s(1, 1, 11);
        c.swc1(7, lbcp_at(c, SP, 0x50));
        c.add_s(3, 3, 12);
        c.swc1(4, lbcp_at(c, SP, 0x60));
        c.swc1(10, lbcp_at(c, SP, 0x70));
        c.swc1(1, lbcp_at(c, SP, 0x64));
        c.swc1(3, lbcp_at(c, SP, 0x74));
        c.lqc2(4, r32(c, S0));
        c.lqc2(5, lbcp_at(c, S0, 0x10));
        c.lqc2(6, lbcp_at(c, S0, 0x20));
        c.lqc2(7, lbcp_at(c, S0, 0x30));
        c.lqc2(8, r32(c, A0));
        c.lqc2(9, lbcp_at(c, A0, 0x10));
        c.lqc2(10, lbcp_at(c, A0, 0x20));
        c.lqc2(11, lbcp_at(c, A0, 0x30));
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
        c.sqc2(12, r32(c, S0));
        c.sqc2(13, lbcp_at(c, S0, 0x10));
        c.sqc2(14, lbcp_at(c, S0, 0x20));
        c.sqc2(15, lbcp_at(c, S0, 0x30));
        c.lwc1(12, lbcp_at(c, S2, 0x14));
        c.g[S1][0] = c.g[SP][0];
        c.g[A0][0] = sx(lbcp_at(c, SP, 0xd8));
        c.g[A1][0] = sx(lbcp_at(c, SP, 0xdc));
        // fSinCos (0x31be50) on the next angle.
        call_ptr(c, 0x0031be50, 0x0016fdac)?;
        c.lwc1(11, lbcp_at(c, SP, 0xdc));
        c.g[V0][0] = 0x500000;
        c.g[V1][0] = sx(lbcp_back(c, V0, 0xeb0));
        c.lwc1(0, lbcp_back(c, V0, 0xeb0));
        c.sub_s(1, 20, 11);
        c.lwc1(3, lbcp_at(c, V1, 0x8));
        c.lwc1(6, lbcp_at(c, V1, 0x4));
        c.g[S0][0] = sx(lbcp_at(c, SP, 0x40));
        c.lwc1(8, lbcp_at(c, SP, 0xd8));
        c.mul_s(2, 1, 3);
        c.sw(lbcp_at(c, SP, 0x70), 0u64);
        c.mul_s(4, 1, 0);
        c.sw(lbcp_at(c, SP, 0x74), 0u64);
        c.mul_s(1, 1, 6);
        c.sw(lbcp_at(c, SP, 0x78), 0u64);
        c.mul_s(13, 8, 3);
        c.sw(lbcp_at(c, SP, 0x4c), 0u64);
        c.mul_s(12, 8, 0);
        c.sw(lbcp_at(c, SP, 0x5c), 0u64);
        c.mul_s(9, 2, 3);
        c.sw(lbcp_at(c, SP, 0x6c), 0u64);
        c.mul_s(10, 4, 3);
        c.swc1(20, lbcp_at(c, SP, 0x7c));
        c.mul_s(5, 2, 0);
        c.mul_s(7, 4, 0);
        c.mul_s(3, 1, 3);
        c.mul_s(0, 1, 0);
        c.mul_s(8, 8, 6);
        c.mul_s(2, 2, 6);
        c.mul_s(4, 4, 6);
        c.mul_s(1, 1, 6);
        c.add_s(5, 5, 8);
        c.sub_s(0, 0, 13);
        c.sub_s(2, 2, 12);
        c.add_s(9, 9, 11);
        c.swc1(5, lbcp_at(c, SP, 0x48));
        c.add_s(7, 7, 11);
        c.swc1(0, lbcp_at(c, SP, 0x44));
        c.add_s(4, 4, 13);
        c.swc1(2, lbcp_at(c, SP, 0x58));
        c.sub_s(10, 10, 8);
        c.swc1(9, lbcp_at(c, SP, 0x68));
        c.add_s(1, 1, 11);
        c.swc1(7, lbcp_at(c, SP, 0x40));
        c.add_s(3, 3, 12);
        c.swc1(4, lbcp_at(c, SP, 0x50));
        c.swc1(10, lbcp_at(c, SP, 0x60));
        c.swc1(1, lbcp_at(c, SP, 0x54));
        c.swc1(3, lbcp_at(c, SP, 0x64));
        c.lqc2(4, r32(c, S1));
        c.lqc2(5, lbcp_at(c, S1, 0x10));
        c.lqc2(6, lbcp_at(c, S1, 0x20));
        c.lqc2(7, lbcp_at(c, S1, 0x30));
        c.lqc2(8, r32(c, S0));
        c.lqc2(9, lbcp_at(c, S0, 0x10));
        c.lqc2(10, lbcp_at(c, S0, 0x20));
        c.lqc2(11, lbcp_at(c, S0, 0x30));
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
        c.sqc2(12, r32(c, S1));
        c.sqc2(13, lbcp_at(c, S1, 0x10));
        c.sqc2(14, lbcp_at(c, S1, 0x20));
        c.sqc2(15, lbcp_at(c, S1, 0x30));
        c.lwc1(12, lbcp_at(c, S2, 0xc));
        c.g[S1][0] = c.g[SP][0];
        c.g[A0][0] = sx(lbcp_at(c, SP, 0xe0));
        c.g[A1][0] = sx(lbcp_at(c, SP, 0xe4));
        // fSinCos (0x31be50) on the next angle.
        call_ptr(c, 0x0031be50, 0x0016fef4)?;
        c.lwc1(11, lbcp_at(c, SP, 0xe4));
        c.g[V0][0] = 0x500000;
        c.g[V1][0] = sx(lbcp_back(c, V0, 0xea0));
        c.lwc1(0, lbcp_back(c, V0, 0xea0));
        c.sub_s(1, 20, 11);
        c.lwc1(3, lbcp_at(c, V1, 0x8));
        c.lwc1(6, lbcp_at(c, V1, 0x4));
        c.lwc1(8, lbcp_at(c, SP, 0xe0));
        c.mul_s(2, 1, 3);
        c.sw(lbcp_at(c, SP, 0x70), 0u64);
        c.mul_s(4, 1, 0);
        c.sw(lbcp_at(c, SP, 0x74), 0u64);
        c.mul_s(1, 1, 6);
        c.sw(lbcp_at(c, SP, 0x78), 0u64);
        c.mul_s(13, 8, 3);
        c.sw(lbcp_at(c, SP, 0x4c), 0u64);
        c.mul_s(12, 8, 0);
        c.sw(lbcp_at(c, SP, 0x5c), 0u64);
        c.mul_s(9, 2, 3);
        c.sw(lbcp_at(c, SP, 0x6c), 0u64);
        c.mul_s(10, 4, 3);
        c.swc1(20, lbcp_at(c, SP, 0x7c));
        c.mul_s(5, 2, 0);
        c.mul_s(7, 4, 0);
        c.mul_s(3, 1, 3);
        c.mul_s(0, 1, 0);
        c.mul_s(8, 8, 6);
        c.mul_s(2, 2, 6);
        c.mul_s(4, 4, 6);
        c.mul_s(1, 1, 6);
        c.add_s(5, 5, 8);
        c.sub_s(0, 0, 13);
        c.sub_s(2, 2, 12);
        c.add_s(9, 9, 11);
        c.swc1(5, lbcp_at(c, SP, 0x48));
        c.add_s(7, 7, 11);
        c.swc1(0, lbcp_at(c, SP, 0x44));
        c.add_s(4, 4, 13);
        c.swc1(2, lbcp_at(c, SP, 0x58));
        c.sub_s(10, 10, 8);
        c.swc1(9, lbcp_at(c, SP, 0x68));
        c.add_s(1, 1, 11);
        c.swc1(7, lbcp_at(c, SP, 0x40));
        c.add_s(3, 3, 12);
        c.swc1(4, lbcp_at(c, SP, 0x50));
        c.swc1(10, lbcp_at(c, SP, 0x60));
        c.swc1(1, lbcp_at(c, SP, 0x54));
        c.swc1(3, lbcp_at(c, SP, 0x64));
        c.lqc2(4, r32(c, S1));
        c.lqc2(5, lbcp_at(c, S1, 0x10));
        c.lqc2(6, lbcp_at(c, S1, 0x20));
        c.lqc2(7, lbcp_at(c, S1, 0x30));
        c.lqc2(8, r32(c, S0));
        c.lqc2(9, lbcp_at(c, S0, 0x10));
        c.lqc2(10, lbcp_at(c, S0, 0x20));
        c.lqc2(11, lbcp_at(c, S0, 0x30));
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
        c.sqc2(12, r32(c, S1));
        c.sqc2(13, lbcp_at(c, S1, 0x10));
        c.sqc2(14, lbcp_at(c, S1, 0x20));
        c.sqc2(15, lbcp_at(c, S1, 0x30));
        c.lwc1(2, lbcp_at(c, S2, 0x18));
        c.g[V0][0] = sx(lbcp_at(c, SP, 0x90));
        c.lwc1(1, lbcp_at(c, S2, 0x1c));
        c.lwc1(0, lbcp_at(c, S2, 0x20));
        c.swc1(2, lbcp_at(c, SP, 0x80));
        c.swc1(1, lbcp_at(c, SP, 0x84));
        c.swc1(0, lbcp_at(c, SP, 0x88));
        c.swc1(20, lbcp_at(c, SP, 0x8c));
        c.lqc2(1, lbcp_at(c, SP, 0x80));
        c.lqc2(4, r32(c, SP));
        c.lqc2(5, lbcp_at(c, SP, 0x10));
        c.lqc2(6, lbcp_at(c, SP, 0x20));
        c.lqc2(7, lbcp_at(c, SP, 0x30));
        c.vu0().mul(0b1111, 8, 4, Src::Bc(1, X));
        c.vu0().mul(0b1111, 9, 5, Src::Bc(1, Y));
        c.vu0().mul(0b1111, 10, 6, Src::Bc(1, Z));
        c.vu0().mul(0b1111, 11, 7, Src::Bc(1, W));
        c.sqc2(8, r32(c, V0));
        c.sqc2(9, lbcp_at(c, V0, 0x10));
        c.sqc2(10, lbcp_at(c, V0, 0x20));
        c.sqc2(11, lbcp_at(c, V0, 0x30));
        c.lqc2(1, r32(c, V0));
        c.lqc2(2, lbcp_at(c, V0, 0x10));
        c.lqc2(3, lbcp_at(c, V0, 0x20));
        c.lqc2(4, lbcp_at(c, V0, 0x30));
        c.sqc2(1, r32(c, S0));
        c.sqc2(2, lbcp_at(c, S0, 0x10));
        c.sqc2(3, lbcp_at(c, S0, 0x20));
        c.sqc2(4, lbcp_at(c, S0, 0x30));
        c.lqc2(1, r32(c, S0));
        c.lqc2(2, lbcp_at(c, S0, 0x10));
        c.lqc2(3, lbcp_at(c, S0, 0x20));
        c.lqc2(4, lbcp_at(c, S0, 0x30));
        c.sqc2(1, r32(c, SP));
        c.sqc2(2, lbcp_at(c, SP, 0x10));
        c.sqc2(3, lbcp_at(c, SP, 0x20));
        c.sqc2(4, lbcp_at(c, SP, 0x30));
        c.g[V1][0] = 0xffffffffffffffff;
        c.g[V0][0] = 0x1;
        c.lwc1(0, lbcp_at(c, S2, 0x2c));
        c.lwc1(1, lbcp_at(c, S2, 0x30));
        c.lwc1(2, lbcp_at(c, S2, 0x34));
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 3);
        c.swc1(0, lbcp_at(c, SP, 0x70));
        c.swc1(1, lbcp_at(c, SP, 0x74));
        c.swc1(2, lbcp_at(c, SP, 0x78));
        c.swc1(3, lbcp_at(c, SP, 0x7c));
        c.lqc2(8, lbcp_at(c, SP, 0x70));
        c.lqc2(4, r32(c, SP));
        c.lqc2(5, lbcp_at(c, SP, 0x10));
        c.lqc2(6, lbcp_at(c, SP, 0x20));
        c.lqc2(7, lbcp_at(c, SP, 0x30));
        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
        c.sqc2(12, lbcp_at(c, SP, 0x80));
        c.lwc1(2, lbcp_at(c, S2, 0x40));
        c.lwc1(0, lbcp_at(c, S2, 0x38));
        c.lwc1(1, lbcp_at(c, S2, 0x3c));
        c.lq(2, lbcp_at(c, SP, 0x80));
        c.swc1(0, lbcp_at(c, SP, 0x70));
        c.sq(2, lbcp_at(c, SP, 0x60));
        c.swc1(1, lbcp_at(c, SP, 0x74));
        c.swc1(2, lbcp_at(c, SP, 0x78));
        c.swc1(3, lbcp_at(c, SP, 0x7c));
        c.sq(2, lbcp_at(c, SP, 0x40));
        c.lqc2(8, lbcp_at(c, SP, 0x70));
        c.lqc2(4, r32(c, SP));
        c.lqc2(5, lbcp_at(c, SP, 0x10));
        c.lqc2(6, lbcp_at(c, SP, 0x20));
        c.lqc2(7, lbcp_at(c, SP, 0x30));
        c.vu0().mula(0b1111, 4, Src::Bc(8, X));
        c.vu0().madda(0b1111, 5, Src::Bc(8, Y));
        c.vu0().madda(0b1111, 6, Src::Bc(8, Z));
        c.vu0().madd(0b1111, 12, 7, Src::Bc(8, W));
        c.sqc2(12, lbcp_at(c, SP, 0x80));
        c.lq(2, lbcp_at(c, SP, 0x80));
        c.sq(2, lbcp_at(c, SP, 0x60));
        c.sq(2, lbcp_at(c, SP, 0x50));
        c.lqc2(3, lbcp_at(c, SP, 0x50));
        c.lqc2(4, lbcp_at(c, SP, 0x40));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, lbcp_at(c, SP, 0x70));
        c.lq(2, lbcp_at(c, SP, 0x70));
        c.sq(2, lbcp_at(c, SP, 0x60));
        c.lqc2(3, r32(c, S3));
        c.lqc2(4, lbcp_at(c, SP, 0x40));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, lbcp_at(c, SP, 0x80));
        c.lq(2, lbcp_at(c, SP, 0x80));
        c.lq(16, lbcp_at(c, SP, 0x130));
        c.sq(2, lbcp_at(c, SP, 0x70));
        c.lqc2(3, lbcp_at(c, SP, 0x60));
        c.lqc2(5, lbcp_at(c, SP, 0x60));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.qmfc2(2, 4);
        c.mtc1(2, 1);
        c.lqc2(3, lbcp_at(c, SP, 0x70));
        c.lqc2(5, lbcp_at(c, SP, 0x60));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.qmfc2(3, 4);
        c.mtc1(3, 0);
        c.div_s(0, 0, 1);
        c.lq(17, lbcp_at(c, SP, 0x120));
        c.mfc1(3, 0);
        c.lqc2(4, lbcp_at(c, SP, 0x60));
        c.qmtc2(3, 3);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, lbcp_at(c, SP, 0x90));
        c.lq(18, lbcp_at(c, SP, 0x110));
        c.lq(2, lbcp_at(c, SP, 0x90));
        c.g[RA][0] = c.ld(lbcp_at(c, SP, 0xf0));
        c.sq(2, lbcp_at(c, SP, 0x80));
        c.lqc2(3, lbcp_at(c, SP, 0x40));
        c.lqc2(4, lbcp_at(c, SP, 0x80));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, lbcp_at(c, SP, 0x90));
        c.lwc1(20, lbcp_at(c, SP, 0x140));
        c.lq(2, lbcp_at(c, SP, 0x90));
        c.sq(2, r32(c, S3));
        c.lq(19, lbcp_at(c, SP, 0x100));
        c.sq(2, lbcp_at(c, SP, 0x70));
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx(lbcp_at(c, SP, 0x150));
        c.pc = ra;
        Ok(())
    });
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

// ---------------------------------------------------------------------------
// Camera trigger file reading.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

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

    use crate::difftest::put_vec;

    use crate::difftest::elf_image;

    /// The `cCTBoundObjLine` the transform and the end points are read from.
    pub(crate) const LBCP_SRC: u32 = DATA;

    /// The `Vec4` the point is read from and written to.
    pub(crate) const LBCP_POINT: u32 = DATA + 0x100;

    #[test]
    fn camera_line_bound_obj_clamp_point_matches() {
        check(
            ee::s02::f_0016fbb8__generated,
            camera_line_bound_obj_clamp_point,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = Rng(0x0016_fbb8 ^ (seed as u64) << 20 ^ 0x2545_f491);
                scramble(c, &mut r);
                c.pc = 0x0016_fbb8;
                fill(c, &mut r, crate::difftest::SP - 0x200, 0x80);
                // A float in -m..m, as bits.
                let sym = |r: &mut Rng, m: f32| {
                    (((r.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0) * m).to_bits()
                };
                // Position, angles and end points in a small range.
                for k in 0..0x18u32 {
                    c.bus.write32(LBCP_SRC + 4 * k, sym(&mut r, 4.0));
                }
                // The three scale-like words are divided by: keep them positive.
                for k in 0..3u32 {
                    let s = 0.5 + (r.next_u32() as f32 / u32::MAX as f32) * 3.0;
                    c.bus.write32(LBCP_SRC + 0x18 + 4 * k, s.to_bits());
                }
                for k in 0..0x0cu32 {
                    c.bus.write32(LBCP_SRC + 0x24 + 4 * k, sym(&mut r, 4.0));
                }
                // The point: even seeds near the line, odd seeds far away.
                let spread = if seed % 2 == 0 { 0.3 } else { 20.0 };
                let mut v = [0u32; 4];
                for k in 0..3 {
                    v[k] = sym(&mut r, spread);
                }
                v[3] = r.next_u32();
                put_vec(c, LBCP_POINT, v);
                c.g[A0][0] = sx(LBCP_SRC);
                c.g[A1][0] = sx(LBCP_POINT);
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

    // CameraTriggerMan_ReadTriggerAction fixture: the three callees are gated
    // fakes; the action's type word decides the path.
}
