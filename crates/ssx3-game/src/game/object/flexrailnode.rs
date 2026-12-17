//! `src/object/flexrailnode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;
use crate::events::back_edge_unwinds;

pub(crate) use crate::game::object::flexbridgenode::frail_at;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_8b90,
        flex_rail_space_node_register,
        "FlexRail_RegisterSpaceNode",
    ),
    (
        0x0034_8c48,
        flex_rail_unregister_space_node,
        "FlexRail_UnregisterSpaceNode",
    ),
];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Rails (VU0).

// ---------------------------------------------------------------------------
// Rails.

// ---------------------------------------------------------------------------
// Spring rails.

// ---------------------------------------------------------------------------
// Helpers.

/// A 32-bit register value.
#[inline(always)]
pub(crate) fn r32v(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

/// `off(sp)`.
#[inline(always)]
pub(crate) fn spa(c: &Cpu, off: u32) -> u32 {
    r32v(c, SP).wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Rails.

// ---------------------------------------------------------------------------
// BE profile events.

// ---------------------------------------------------------------------------
// cFlagManager_GroupRemoveFlag (0x34b168).

// ---------------------------------------------------------------------------
// 0x0034aef8 Flag_Save

/// `void FlexRail_RegisterSpaceNode(self)` (0x348b90): allocate the space
/// node (`0x10` bytes, `+0xc` = self, `+8` = type 3), store it at `self+0x54`
/// and add it to the nash octant the bounding box falls in (x/y/z sign picks
/// one of eight octants of the cell at offset 0x14 each).
pub fn flex_rail_space_node_register(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 45;
        let frame = Frame::open(c, 0x50);
        c.g[A1][0] = 0x49_0000;
        frame.save(c, S0, 0x40);
        c.g[A2][0] = 0x2000_0000;
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        c.g[A3][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x17f8));
        c.g[A0][0] = 0x10;
        call_ptr(c, 0x0031_7d70, 0x0034_8bc0)?;
        c.g[V1][0] = 0x3;
        c.sw(frail_at(c.g[V0][0], 0xc), c.g[S0][0]);
        c.sw(frail_at(c.g[V0][0], 0x8), c.g[V1][0]);
        c.sw(frail_at(c.g[S0][0], 0x54), c.g[V0][0]);
        call_ptr(c, 0x002d_1be0, 0x0034_8bd4)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[A1][0] = sx(frail_at(c.g[S0][0], 0x30));
        c.g[S2][0] = c.lw(frail_at(c.g[S0][0], 0x54));
        c.g[A0][0] = c.g[SP][0];
        call_ptr(c, 0x0032_8f28, 0x0034_8be8)?;
        c.g[V0][0] = c.lw(frail_at(c.g[SP][0], 0x4));
        c.g[A3][0] = u64::MAX;
        c.g[V1][0] = sx(frail_at(c.g[S1][0], 0x50));
        c.g[A1][0] = c.lw(frail_at(c.g[SP][0], 0x8));
        c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
        c.g[A2][0] = c.lw(frail_at(c.g[SP][0], 0xc));
        if c.g[V0][0] != 0 {
            c.g[V1][0] = c.g[S1][0];
        }
        c.g[A1][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
        c.g[A0][0] = sx(frail_at(c.g[V1][0], 0x28));
        c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A2][0] as i64)) as u64;
        if c.g[A1][0] != 0 {
            c.g[A0][0] = c.g[V1][0];
        }
        c.g[A2][0] = c.g[S2][0];
        c.g[V0][0] = sx(frail_at(c.g[A0][0], 0x14));
        c.g[A1][0] = 0x2;
        if c.g[A3][0] == 0 {
            c.g[A0][0] = c.g[V0][0];
        }
        c.g[A3][0] = c.g[SP][0];
        call_ptr(c, 0x0032_8c20, 0x0034_8c2c)?;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void FlexRail_UnregisterSpaceNode(FlexRail* self)` (0x348c48,
/// `cFlexRailNode_remSpaceHash`): removes the rail's space node from the
/// Nash: bumps the delete count, finds the octant by the bounding box key,
/// removes the node from the cell, frees the root cell when it is empty,
/// then deletes the node and clears the pointer.
pub fn flex_rail_unregister_space_node(c: &mut Cpu) {
    if c.pc != 0x00348c48 {
        return flex_rail_unregister_space_node_resume(c);
    }
    guest(c, |c| {
        c.cycles += 38;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        c.g[RA][0] = sx(0x00348c64);
        c.g[S2][0] = c.g[A0][0];
        call_ptr(c, 0x002d1be0, 0x00348c64)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x30));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
        c.g[RA][0] = sx(0x00348c84);
        c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
        call_ptr(c, 0x00328f28, 0x00348c84)?;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        c.g[A3][0] = 0xffffffffffffffff;
        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
        c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
        c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
        if c.g[V0][0] != 0 {
            c.g[V1][0] = c.g[S0][0];
        }
        c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
        c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
        if c.g[A0][0] != 0 {
            c.g[V0][0] = c.g[V1][0];
        }
        c.g[A2][0] = c.g[S1][0];
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
        c.g[A1][0] = 0x2;
        if c.g[A3][0] != 0 {
            c.g[S0][0] = c.g[V0][0];
        }
        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        c.g[A3][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x00348cd0);
        c.g[T0][0] = c.g[S0][0];
        call_ptr(c, 0x003284b8, 0x00348cd0)?;
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));

        // Is the node's cell list empty (7 words, then 3 more in a table)?
        // V0 is 0 when a word is set (the cell is kept), nonzero when all
        // are empty.
        'chk: {
            c.g[V0][0] = c.lw(c.g[V1][0] as u32);
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = 0u64;
            if t {
                break 'chk;
            }
            for off in [0x4u32, 0x8, 0xc, 0x10, 0x14, 0x18] {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(off));
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    break 'chk;
                }
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
            let t = c.g[V0][0] == 0u64;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
            if !t {
                c.cycles += 2;
                c.g[V0][0] = 0u64;
                break 'chk;
            }
            c.cycles += 1;
            c.g[A0][0] = 0u64;
            loop {
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                if t {
                    if back_edge_unwinds(c, 0x00348d34) {
                        return Ok(());
                    }
                    c.cycles += 2;
                    c.g[V0][0] = 0u64;
                    break 'chk;
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                if t {
                    if back_edge_unwinds(c, 0x00348d40) {
                        return Ok(());
                    }
                    continue;
                }
                c.cycles += 1;
                c.g[V0][0] = 0x1;
                break 'chk;
            }
        }

        // 0x348d5c
        c.cycles += 2;
        let t = c.g[V0][0] == 0u64;
        if !t {
            c.cycles += 3;
            c.g[RA][0] = sx(0x00348d6c);
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x00317e50, 0x00348d6c)?;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
        }

        // 0x348d70
        c.cycles += 9;
        c.g[RA][0] = sx(0x00348d78);
        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
        call_ptr(c, 0x00317e50, 0x00348d78)?;
        c.sw((c.g[S2][0] as u32).wrapping_add(0x54), 0u64);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `flex_rail_unregister_space_node` (converted from the `generated` body): any entry
/// other than 0x00348c48, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn flex_rail_unregister_space_node_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00348c48 => {
                    c.cycles += 38;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[RA][0] = sx(0x00348c64);
                    c.g[S2][0] = c.g[A0][0];
                    call_ptr(c, 0x002d1be0, 0x00348c64)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x00348c84);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x00348c84)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A3][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A1][0] = 0x2;
                    if c.g[A3][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00348cd0);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x00348cd0)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348ce0;
                    continue;
                }
                0x00348ce0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348cec;
                    continue;
                }
                0x00348cec => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348cf8;
                    continue;
                }
                0x00348cf8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348d04;
                    continue;
                }
                0x00348d04 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348d10;
                    continue;
                }
                0x00348d10 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348d1c;
                    continue;
                }
                0x00348d1c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348d28;
                    continue;
                }
                0x00348d28 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00348d3c;
                        continue;
                    }
                    pc = 0x00348d34;
                    continue;
                }
                0x00348d34 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x00348d5c;
                        continue;
                    }
                    pc = 0x00348d3c;
                    continue;
                }
                0x00348d3c => {
                    c.cycles += 1;
                    c.g[A0][0] = 0u64;
                    pc = 0x00348d40;
                    continue;
                }
                0x00348d40 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x00348d34) {
                            return Ok(());
                        }
                        pc = 0x00348d34;
                        continue;
                    }
                    pc = 0x00348d4c;
                    continue;
                }
                0x00348d4c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00348d40) {
                            return Ok(());
                        }
                        pc = 0x00348d40;
                        continue;
                    }
                    pc = 0x00348d58;
                    continue;
                }
                0x00348d58 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x00348d5c;
                    continue;
                }
                0x00348d5c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x00348d70;
                        continue;
                    }
                    pc = 0x00348d64;
                    continue;
                }
                0x00348d64 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x00348d6c);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x00348d6c)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    pc = 0x00348d70;
                    continue;
                }
                0x00348d70 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x00348d78);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x00317e50, 0x00348d78)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x54), 0u64);
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00348c48, 0x00348d94);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::compare;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::scramble;
    use crate::difftest::seed_count;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    // ------------------------------------------------------------------- rails

    /// Scrambled registers and a game-like `gp`.
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x143_0000 ^ ((seed as u64) << 11) ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    /// Compare hard state, caller-saved "soft" state and LO/HI for every seed.
    pub(crate) fn check_all(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seed_count(seeds) {
            let r = compare(generated, hand, &|c| setup(c, seed));
            assert!(r.hard.is_empty(), "seed {seed} hard: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} soft: {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} lohi: {:#?}", r.lohi);
        }
    }

    pub(crate) fn floats(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(addr + 4 * i, r.edge_f32());
        }
    }

    // -----------------------------------------------------------------------

    use crate::difftest::fakes;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes::covered;

    pub(crate) use crate::game::object::flexbridgenode::tests::OC603_CTRL;
    pub(crate) use crate::game::object::flexbridgenode::tests::OC603_KEY;
    pub(crate) use crate::game::object::flexbridgenode::tests::OC603_MAGIC;
    pub(crate) use crate::game::object::flexbridgenode::tests::OC603_OBJ;

    pub(crate) use crate::game::object::flexbridgenode::tests::oc603_install;

    #[test]
    fn flex_rail_space_node_register_matches() {
        oc603_install();
        covered(
            ee::s11::f_00348b90__generated,
            flex_rail_space_node_register,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0034_8b90, 4);
                c.pc = 0x0034_8b90;
                c.bus.write32(OC603_CTRL, OC603_MAGIC);
                // The octant is picked by the key's signs: each of x, y, z is
                // negative on some seeds.
                for k in 0..3u32 {
                    let v = r.next_u32() & 0xff;
                    let neg = (seed >> k) & 1 == 1;
                    c.bus
                        .write32(OC603_KEY + 4 * k, if neg { 0xffff_ff00 | v } else { v });
                }
                fill(c, &mut r, OC603_OBJ + 0x30, 6);
                c.g[A0][0] = sx(OC603_OBJ);
            },
        );
    }

    /// The descriptor of a spring rail: `nodes` non-(-1) instance ids (the
    /// FlexRail base counts them as NumNodes), their meshes, the spring
    /// constants and the flags.
    #[allow(dead_code)]
    pub(crate) fn rail_desc(c: &mut Cpu, r: &mut Rng, desc: u32, nodes: u32) {
        for i in 0..8u32 {
            let id = if i < nodes {
                0x100 + (r.next_u32() & 0xffff)
            } else {
                0xffff_ffff
            };
            c.bus.write32(desc + 4 + 4 * i, id);
            c.bus.write32(desc + 0x24 + 4 * i, r.next_u32() % 16);
        }
        c.bus.write32(desc + 0x44, r.next_u32());
        c.bus.write32(desc + 0x48, r.edge_f32());
        c.bus.write32(desc + 0x4c, r.edge_f32());
        c.bus.write32(desc + 0x50, r.edge_f32());
    }

    /// A stream whose read method (vtable +0x14) is a real leaf that returns.
    #[allow(dead_code)]
    pub(crate) fn rail_stream(c: &mut Cpu, stream: u32, vt: u32) {
        c.bus.write32(stream, vt);
        c.bus.write16(vt + 0x10, 0);
        c.bus.write32(vt + 0x14, 0x0014_06c0);
    }

    /// Gate word of the oc686 callee fakes (in the machine's own RAM).
    pub(crate) const OC686_CTRL: u32 = DATA + 0x000e_8000;

    pub(crate) const OC686_MAGIC: u32 = 0x0686_0686;

    /// What the gated `World_GetInstance` fake returns.
    pub(crate) const OC686_WORLD: u32 = DATA + 0x0001_0000;

    /// A gated logging fake for one callee slot: with the gate off the body
    /// that was in the slot runs.
    macro_rules! oc686_fake {
        ($name:ident, $prev:ident, $addr:expr, $gen:path, $post:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC686_CTRL) != OC686_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
                fakes::fake_call(c, $addr);
                let post: fn(&mut Cpu, [u64; 4]) = $post;
                post(c, args);
            }
        };
    }

    oc686_fake!(
        oc686_f_world,
        OC686_PREV_WORLD,
        0x002d_1bd8,
        ee::s09::f_002d1bd8__generated,
        |c, _| c.g[V0][0] = OC686_WORLD as u64
    );

    // `Instance_GetNodeMatrix(inst, mesh, out)`: a deterministic matrix at a2.
    oc686_fake!(
        oc686_f_node_matrix,
        OC686_PREV_NODE_MATRIX,
        0x0034_fed8,
        ee::s11::f_0034fed8__generated,
        |c, a| {
            for i in 0..16u32 {
                let w = fakes::mix(a[0] ^ a[1] << 32 ^ i as u64) as u32;
                c.bus.write32(a[2] as u32 + 4 * i, w);
            }
        }
    );

    pub(crate) fn oc686_install() {
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D1BD8),
            oc686_f_world,
            &OC686_PREV_WORLD,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034FED8),
            oc686_f_node_matrix,
            &OC686_PREV_NODE_MATRIX,
        );
        oc686_install_more();
    }

    oc686_fake!(
        oc686_f_nash,
        OC686_PREV_NASH,
        0x002d_1be0,
        ee::s09::f_002d1be0__generated,
        |_, _| {}
    );

    oc686_fake!(
        oc686_f_find_key,
        OC686_PREV_FIND_KEY,
        0x0032_8f28,
        ee::s10::f_00328f28__generated,
        |_, _| {}
    );

    oc686_fake!(
        oc686_f_cell_remove,
        OC686_PREV_CELL_REMOVE,
        0x0032_84b8,
        ee::s10::f_003284b8__generated,
        |_, _| {}
    );

    oc686_fake!(
        oc686_f_delete,
        OC686_PREV_DELETE,
        0x0031_7e50,
        ee::s10::f_00317e50__generated,
        |_, _| {}
    );

    oc686_fake!(
        oc686_f_new,
        OC686_PREV_NEW,
        0x0031_7e30,
        ee::s10::f_00317e30__generated,
        |c, _| c.g[V0][0] = sx(OC686_ALLOC)
    );

    /// The block `operator_new` hands out.
    pub(crate) const OC686_ALLOC: u32 = DATA + 0x000a_0000;

    pub(crate) fn oc686_install_more() {
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D1BE0),
            oc686_f_nash,
            &OC686_PREV_NASH,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328F28),
            oc686_f_find_key,
            &OC686_PREV_FIND_KEY,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003284B8),
            oc686_f_cell_remove,
            &OC686_PREV_CELL_REMOVE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc686_f_delete,
            &OC686_PREV_DELETE,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc686_f_new,
            &OC686_PREV_NEW,
        );
    }

    /// `FlexRail_UnregisterSpaceNode(self)`: bumps the Nash's delete count,
    /// takes the node out of the cell the bounding box key selects (one of
    /// eight octants, by the key's signs, read from uninitialised frame
    /// memory), deletes the octant's root cell when its 11 slots are all
    /// empty, then deletes the node. The Nash lookup, key finder, cell
    /// removal and `operator_delete` are gated fakes; unwinds at any of them.
    #[test]
    fn flex_rail_unregister_space_node_matches() {
        oc686_install();
        covered(
            ee::s11::f_00348c48__generated,
            flex_rail_unregister_space_node,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0034_8c48, 5);
                c.pc = 0x0034_8c48;
                c.bus.write32(OC686_CTRL, OC686_MAGIC);
                let (this, nash, root) = (DATA + 0x1000, DATA + 0x4000, DATA + 0x5000);
                c.g[A0][0] = sx(this);
                c.bus.write32(fakes::LOG_RESULTS, nash);
                c.bus.write32(this + 0x54, r.next_u32());
                fill(c, &mut r, this + 0x30, 6);
                c.bus.write32(nash + 0xa0, r.next_u32());
                // Every octant points at one root cell: empty, or with one
                // used slot among the 11 the emptiness test reads.
                for o in 0..8u32 {
                    c.bus.write32(nash + 0x14 * o + 0x10, root);
                }
                for i in 0..12u32 {
                    c.bus.write32(root + 4 * i, 0);
                }
                let used = seed % 12;
                if used < 11 {
                    c.bus.write32(root + 4 * used, r.next_u32() | 1);
                }
            },
        );
    }

    /// Gate of the fake callees below: written into the test machine's own
    /// RAM, so other tests' machines reach the bodies the slots held.
    pub(crate) const OC687_GATE: u32 = DATA + 0xe_0000;

    /// The instance handle `RailModifier_BuildRailNodes` (fake) stores.
    pub(crate) const OC687_HANDLE: u32 = DATA + 0xe_0100;

    pub(crate) const OC687_MAGIC: u32 = 0x0687_c0de;

    /// Fixture data lives above the area the fakes' returned pointers point
    /// into (`DATA..DATA + 0x40000`).
    pub(crate) const FIX: u32 = DATA + 0x4_0000;

    /// Gated fakes for the callees that have override slots: with the gate
    /// set they log the call and return a pointer (or unwind); otherwise
    /// they run the body the slot held.
    macro_rules! oc687_fakes {
        ($($fake:ident, $shard:ident, $slot:ident, $gen:ident, $addr:expr;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC687_GATE) != OC687_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::$shard::$gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc687_install_plain_fakes() {
                $(
                    fakes::hook(
                        std::ptr::addr_of_mut!(ee::$shard::$slot),
                        $fake,
                        fakes::prev_cell($fake),
                    );
                )*
            }
        };
    }

    oc687_fakes! {
        oc687_fake_get_nash, s09, OVERRIDE_002D1BE0, f_002d1be0__generated, 0x002d_1be0;
        oc687_fake_node_matrix, s11, OVERRIDE_0034FED8, f_0034fed8__generated, 0x0034_fed8;
        oc687_fake_world_ctor_2, s11, OVERRIDE_0034FB90, f_0034fb90__generated, 0x0034_fb90;
        oc687_fake_alloc_named, s10, OVERRIDE_00317D70, f_00317d70__generated, 0x0031_7d70;
        oc687_fake_new_named, s10, OVERRIDE_00317E30, f_00317e30__generated, 0x0031_7e30;
        oc687_fake_delete, s10, OVERRIDE_00317E50, f_00317e50__generated, 0x0031_7e50;
        oc687_fake_spline_ctor, s11, OVERRIDE_003595D8, f_003595d8__generated, 0x0035_95d8;
        oc687_fake_multi_spline_ctor, s11, OVERRIDE_0035A118, f_0035a118__generated, 0x0035_a118;
        oc687_fake_parent_ctor, s11, OVERRIDE_00357090, f_00357090__generated, 0x0035_7090;
        oc687_fake_position_ctor, s11, OVERRIDE_00356F68, f_00356f68__generated, 0x0035_6f68;
        oc687_fake_roller_ctor, s11, OVERRIDE_0035DF70, f_0035df70__generated, 0x0035_df70;
        oc687_fake_magnet_ctor, s11, OVERRIDE_00357358, f_00357358__generated, 0x0035_7358;
        oc687_fake_ava_ctor, s11, OVERRIDE_00357798, f_00357798__generated, 0x0035_7798;
        oc687_fake_uv_ctor, s12, OVERRIDE_0035F788, f_0035f788__generated, 0x0035_f788;
        oc687_fake_texflip_ctor, s12, OVERRIDE_0035F1A8, f_0035f1a8__generated, 0x0035_f1a8;
        oc687_fake_boost_ctor, s11, OVERRIDE_00342808, f_00342808__generated, 0x0034_2808;
        oc687_fake_particle_ctor, s11, OVERRIDE_003459A8, f_003459a8__generated, 0x0034_59a8;
        oc687_fake_dyn_particle_ctor, s11, OVERRIDE_00345D80, f_00345d80__generated, 0x0034_5d80;
        oc687_fake_halo_ctor, s11, OVERRIDE_003461C0, f_003461c0__generated, 0x0034_61c0;
        oc687_fake_list_push_back, s11, OVERRIDE_00345720, f_00345720__generated, 0x0034_5720;
        oc687_fake_rail_list_push_back, s11, OVERRIDE_0035B690, f_0035b690__generated, 0x0035_b690;
        oc687_fake_key_from_aabb, s10, OVERRIDE_00328F28, f_00328f28__generated, 0x0032_8f28;
        oc687_fake_hash_insert, s10, OVERRIDE_00328C20, f_00328c20__generated, 0x0032_8c20;
        oc687_fake_hash_remove, s10, OVERRIDE_003284B8, f_003284b8__generated, 0x0032_84b8;
        oc687_fake_hash_update, s10, OVERRIDE_003291E0, f_003291e0__generated, 0x0032_91e0;
        oc687_fake_mod_obj_v50, s11, OVERRIDE_003568B0, f_003568b0__generated, 0x0035_68b0;
        oc687_fake_anim_v52, s11, OVERRIDE_0034E348, f_0034e348__generated, 0x0034_e348;
        oc687_fake_alloc_node_info, s11, OVERRIDE_0034E448, f_0034e448__generated, 0x0034_e448;
        oc687_fake_alloc_bound_box, s11, OVERRIDE_0034EEB8, f_0034eeb8__generated, 0x0034_eeb8;
        oc687_fake_create_block, s11, OVERRIDE_00355468, f_00355468__generated, 0x0035_5468;
        oc687_fake_mod_obj_v48, s11, OVERRIDE_00356780, f_00356780__generated, 0x0035_6780;
        oc687_fake_anim_v15, s11, OVERRIDE_00341D48, f_00341d48__generated, 0x0034_1d48;
        oc687_fake_free_block, s12, OVERRIDE_003663D8, f_003663d8__generated, 0x0036_63d8;
    }

    /// `RailModifier_BuildRailNodes` (fake): logs the call like the others,
    /// and stores the handle the fixture chose at `rail + 0x30` (the real one
    /// stores the instance handle there).
    pub(crate) fn oc687_fake_build_rail_nodes(c: &mut Cpu) {
        if c.bus.read32(OC687_GATE) != OC687_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc687_fake_build_rail_nodes),
                ee::s11::f_0035c0e8__generated,
            );
        }
        let rail = c.g[A0][0] as u32;
        let handle = c.bus.read32(OC687_HANDLE);
        fakes::fake_call(c, 0x0035_c0e8);
        c.bus.write32(rail.wrapping_add(0x30), handle);
    }

    pub(crate) fn oc687_install_fakes() {
        oc687_install_plain_fakes();
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s11::OVERRIDE_0035C0E8),
            oc687_fake_build_rail_nodes,
            fakes::prev_cell(oc687_fake_build_rail_nodes),
        );
    }

    /// Turn the fakes on in this machine.
    pub(crate) fn oc687_gate(c: &mut Cpu) {
        c.bus.write32(OC687_GATE, OC687_MAGIC);
    }
}
