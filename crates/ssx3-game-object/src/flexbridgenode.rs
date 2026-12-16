//! `flexbridgenode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexbridgenode-1`): the bridge midpoint/update/save helpers and the rail
//! update/updateSpaceNode/save helpers.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! consumed by a later callee or read back by the caller; the old register-level bodies stay in
//! `ssx3-game`):
//!
//! - `FlexBridge_Render` (0x00347b80): the first virtual call (render-context vtable slot 43,
//!   `vt+0x158`/`0x15c`, hidden sret pointer in `a0 = frame+0`) writes the 0x40-byte `sPair`
//!   matrix into the old frame, and the next call (slot 93, `vt+0x2e8`/`0x2ec`) receives that
//!   buffer in `a3`. Frontier: the 0x40-byte callee-written pair at `frame+0`.
//! - `FlexBridge_BuildMesh` (0x003466a0): `world->GetMeshQuad` (slot 97, `world+0x308`/`0x30c`)
//!   writes the stack arrays `pos[4]` (`0x30` bytes at `frame+0`), `uvs[4]` (`0x20` bytes at
//!   `frame+0x30`) and `cols[4]` (`0x40` bytes at `frame+0x50`); the bridge loop reads them back
//!   and the mesh vertex-fill call (mesh slot 6) receives `pos` (`frame+0`) in `a1`. Frontier:
//!   the 0x90-byte callee-written arrays at `frame+0..frame+0x90`.
//!
//! The installed bodies keep guest layouts where other register-level code reads them, compute
//! vector arithmetic with [`VuF32`] in the original VU0 operation order, and call code that is
//! still register-level by address through whole 64-bit lanes (`call_full`). `FlexRail_Save`
//! and `FlexBridge_Save` reload the stream v-table after each callee that can replace it;
//! `FlexRail_Update` reloads the node v-table between its two virtual calls.
//! `FlexRail_UpdateSpaceNode`'s old-box snapshot is a typed-filled 0x20-byte stack buffer lent to
//! the single `SpatialHash_Insert` call (accepted bridge).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! accepted snapshot), VU0/FPR register leftovers, event delivery in the midpoint loop (the
//! 60 Hz fixtures never make an event due), and stale argument registers for callees that ignore
//! them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use crate::ps2f::{Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `FlexBridge_SpringsStep(self + 0x50)` (0x353fc0).
const FLEX_BRIDGE_SPRINGS_STEP: u32 = 0x0035_3fc0;
/// `FlexBridge_UpdateVerts(self)` (0x3475d8).
const FLEX_BRIDGE_UPDATE_VERTS: u32 = 0x0034_75d8;
/// `WorldObj_Save(self, stream)` (0x34fe90).
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
/// `FlexBridge_SpringsSave(self + 0x50, stream)` (0x3545d8).
const FLEX_BRIDGE_SPRINGS_SAVE: u32 = 0x0035_45d8;
/// `FlexRail_UpdateSpaceNode(self)` (0x348058, same unit; called by address).
const FLEX_RAIL_UPDATE_SPACE_NODE: u32 = 0x0034_8058;
/// `World_GetNash()` (0x2d1be0).
const WORLD_GET_NASH: u32 = 0x002d_1be0;
/// `SpatialHash_Update(key, type, id, box, old)` (0x3291e0).
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cFlexBridgeNode`: the spring-node count at +0x50, the segment array at +0x74, the grid points
/// at +0x7c, the segment start/end vectors at +0x30/+0x20. A segment is 0x50 bytes and its `pos`
/// is the leading 16-byte vector.
const NODE_COUNT: u32 = 0x50;
const NODE_SEGS: u32 = 0x74;
const NODE_PTS: u32 = 0x7c;
const NODE_END: u32 = 0x20;
const NODE_START: u32 = 0x30;
const SEG_SIZE: u32 = 0x50;
const VEC_SIZE: u32 = 0x10;
const VEC_HALF: u32 = 0x3f00_0000;

/// Serialiser v-table slot 1: signed 16-bit `this` delta at +8, method at +0xc.
const STREAM_SLOT1: u32 = 8;

/// `cFlexRailNode`: node v-table at +0xc, box at +0x30 (min) and +0x40 (max), id at +0x54.
const RAIL_VTABLE: u32 = 0x0c;
const RAIL_BOX_MIN: u32 = 0x30;
const RAIL_BOX_MAX: u32 = 0x40;
const RAIL_ID: u32 = 0x54;
/// Virtual slots 47 (`vt+0x178`), 48 (`vt+0x180`) and 50 (`vt+0x190`).
const RAIL_SLOT_UPDATE1: u32 = 0x178;
const RAIL_SLOT_UPDATE2: u32 = 0x180;
const RAIL_SLOT_SPACE: u32 = 0x190;
const BOX_OLD_MAX: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(a))
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: Vec4) {
    c.bus.write128(a, v.to_bits());
}

/// The VU0 `vsub.xyzw` operation in the old lane order.
fn vsub(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
        w: a.w - b.w,
    }
}

/// The VU0 `vadd.xyzw` operation in the old lane order.
fn vadd(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

/// The VU0 `vmulx.xyzw` operation: every lane times the broadcast scalar.
fn vscale(v: Vec4, s: VuF32) -> Vec4 {
    Vec4 {
        x: v.x * s,
        y: v.y * s,
        z: v.z * s,
        w: v.w * s,
    }
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- FlexBridge_InitSegmentMidpoints (0x346d38). -----------------------------------------------

/// `void FlexBridge_InitSegmentMidpoints(FlexBridge* self)` (0x346d38): place the midpoint of
/// every bridge segment (`pts[i]` to `pts[count + i]`) into `segs[i].pos`, then recompute the
/// bridge's start/end offsets from the first segment. The old body leaves the end vector's low
/// 64 bits in `v0` through its final `lq`.
pub fn flex_bridge_init_segment_midpoints(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let count = c.lw(this.wrapping_add(NODE_COUNT));
    let count_i = count as i64;
    let count32 = count as u32;
    let mut seg = c.lw(this.wrapping_add(NODE_SEGS)) as u32;
    let mut t0 = count32.wrapping_shl(4);
    if count_i > 0 {
        let mut i: i32 = 0;
        loop {
            // The old loop reloads the points pointer before the inputs and again before the
            // base vector, and reads the segment count again after storing `segs[i].pos`.
            let pts1 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
            let a0 = (i as u32).wrapping_shl(4);
            let i_next = i.wrapping_add(1);
            let other = rdq(c, t0.wrapping_add(pts1));
            let base_addr = a0.wrapping_add(pts1);
            let cur = rdq(c, base_addr);
            let delta = vsub(other, cur);
            let scaled = vscale(delta, VuF32(VEC_HALF));
            t0 = t0.wrapping_add(VEC_SIZE);
            let pts2 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
            let base = rdq(c, a0.wrapping_add(pts2));
            let mid = vadd(base, scaled);
            wrq(c, seg, mid);
            let count_now = c.lw(this.wrapping_add(NODE_COUNT)) as i64;
            seg = seg.wrapping_add(SEG_SIZE);
            if !((i_next as i64) < count_now) {
                break;
            }
            i = i_next;
        }
    }
    let pts1 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
    let end_off = count32.wrapping_shl(4);
    let segs = c.lw(this.wrapping_add(NODE_SEGS)) as u32;
    let cur = rdq(c, pts1);
    let seg0_before = rdq(c, segs);
    let start = vsub(cur, seg0_before);
    // The old body loads the points pointer before storing `start` (which could alias a field).
    let pts2 = c.lw(this.wrapping_add(NODE_PTS)) as u32;
    wrq(c, this.wrapping_add(NODE_START), start);
    let end_pts = rdq(c, end_off.wrapping_add(pts2));
    let seg0_after = rdq(c, segs);
    let end = vsub(end_pts, seg0_after);
    wrq(c, this.wrapping_add(NODE_END), end);
    end.to_bits() as u64
}

// --- FlexBridge_Update (0x3475a8). -------------------------------------------------------------

/// `void FlexBridge_Update(FlexBridge* self)` (0x3475a8): one physics step of the bridge springs
/// (`self + 0x50`), then rebuild the rendered vertices (`self`).
pub fn flex_bridge_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let springs = sx((this_full as u32).wrapping_add(NODE_COUNT));
    call_full(c, FLEX_BRIDGE_SPRINGS_STEP, [springs, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FLEX_BRIDGE_UPDATE_VERTS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- FlexBridge_Save (0x347d38). ---------------------------------------------------------------

/// `void FlexBridge_Save(FlexBridge* self, Stream* stream)` (0x347d38): save the world object,
/// the bridge springs (`self + 0x50`) and the 0x30-byte block at `self + 0x20` through the
/// stream's virtual slot 1. The stream v-table is reloaded after the callees, which can replace
/// it.
pub fn flex_bridge_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [this_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let this_springs = sx((this_full as u32).wrapping_add(NODE_COUNT));
    call_full(
        c,
        FLEX_BRIDGE_SPRINGS_SAVE,
        [this_springs, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let slot = VSlot::read(c, vt as u64, STREAM_SLOT1);
    let a0 = slot.this(stream_full);
    let a1 = sx((this_full as u32).wrapping_add(NODE_END));
    call_full(c, slot.func as u32, [a0, a1, 0x30, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- FlexRail_Update (0x348008). ---------------------------------------------------------------

/// `void FlexRail_Update(FlexRail* self)` (0x348008): run the two per-node virtual updates
/// (`vt[47]`, then a fresh v-table lookup for `vt[48]`), then re-place the space node.
pub fn flex_rail_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let vt = rd32(c, this.wrapping_add(RAIL_VTABLE));
    let first = VSlot::read(c, vt as u64, RAIL_SLOT_UPDATE1);
    call_full(
        c,
        first.func as u32,
        [first.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let vt = rd32(c, this.wrapping_add(RAIL_VTABLE));
    let second = VSlot::read(c, vt as u64, RAIL_SLOT_UPDATE2);
    call_full(
        c,
        second.func as u32,
        [second.this(this_full), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        FLEX_RAIL_UPDATE_SPACE_NODE,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- FlexRail_UpdateSpaceNode (0x348058). ------------------------------------------------------

/// `void FlexRail_UpdateSpaceNode(FlexRail* self)` (0x348058): snapshot the rail box into a
/// scratch frame, call the node's slot-50 box update, then insert the updated box into the
/// spatial hash with the old box (`SpatialHash_Update(world, 2, id, box, &old)`).
pub fn flex_rail_update_space_node(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, 0x50, |c, frame| {
        // The old body reads the max half of the box first, then the min half.
        let max = rdq(c, this.wrapping_add(RAIL_BOX_MAX));
        let min = rdq(c, this.wrapping_add(RAIL_BOX_MIN));
        wrq(c, frame, min);
        wrq(c, frame.wrapping_add(BOX_OLD_MAX), max);
        let vt = rd32(c, this.wrapping_add(RAIL_VTABLE));
        let slot = VSlot::read(c, vt as u64, RAIL_SLOT_SPACE);
        call_full(
            c,
            slot.func as u32,
            [slot.this(this_full), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        let id = c.lw(this.wrapping_add(RAIL_ID));
        let bbox = sx(this.wrapping_add(RAIL_BOX_MIN));
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [nash, 2, id, bbox, sx(frame), 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- FlexRail_Save (0x348b40). ----------------------------------------------------------------

/// `void FlexRail_Save(FlexRail* self, Stream* stream)` (0x348b40): save the world object, then
/// the 0x30-byte block at `self + 0x20` through the stream's virtual slot 1 (the v-table is read
/// after `WorldObj_Save`).
pub fn flex_rail_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [this_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let slot = VSlot::read(c, vt as u64, STREAM_SLOT1);
    let a0 = slot.this(stream_full);
    let a1 = sx((this_full as u32).wrapping_add(NODE_END));
    call_full(c, slot.func as u32, [a0, a1, 0x30, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_bridge_init_segment_midpoints(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_bridge_init_segment_midpoints(c, arg64(c, 0));
    done_u64(c, ra, v);
}

fn a_flex_bridge_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_bridge_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_rail_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_rail_update_space_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_update_space_node(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_rail_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_6d38,
        a_flex_bridge_init_segment_midpoints,
        "FlexBridge_InitSegmentMidpoints",
    ),
    (0x0034_75a8, a_flex_bridge_update, "FlexBridge_Update"),
    (0x0034_7d38, a_flex_bridge_save, "FlexBridge_Save"),
    (0x0034_8008, a_flex_rail_update, "FlexRail_Update"),
    (
        0x0034_8058,
        a_flex_rail_update_space_node,
        "FlexRail_UpdateSpaceNode",
    ),
    (0x0034_8b40, a_flex_rail_save, "FlexRail_Save"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `flexbridgenode`).
    const GATE: u32 = DATA + 0x2be0;
    const MAGIC: u32 = 0x5e22_000f;

    // Fixture range: DATA + 0x70000 .. 0x73000; synthetic virtual targets at DATA + 0x35000.
    const CFG: u32 = DATA + 0x70000;
    const JOURNAL: u32 = DATA + 0x70200;
    const RESULT: u32 = DATA + 0x70300;
    const SELF: u32 = DATA + 0x71000;
    const STREAM: u32 = DATA + 0x71100;
    const VT1: u32 = DATA + 0x71200;
    const VT2: u32 = DATA + 0x71400;
    const PTS: u32 = DATA + 0x72040;
    const SEGS: u32 = DATA + 0x72400;
    const TARGET1: u32 = DATA + 0x35000;
    const TARGET2: u32 = DATA + 0x35040;

    // CFG words.
    const CFG_WORLD_RET: u32 = 0x00;
    const CFG_WORLD_UNWIND: u32 = 0x08;
    const CFG_WORLD_MUT_ADDR: u32 = 0x0c;
    const CFG_WORLD_MUT_VAL: u32 = 0x10;
    const CFG_SPRINGS_RET: u32 = 0x18;
    const CFG_SPRINGS_UNWIND: u32 = 0x20;
    const CFG_SPRINGS_MUT_ADDR: u32 = 0x24;
    const CFG_SPRINGS_MUT_VAL: u32 = 0x28;
    const CFG_STEP_RET: u32 = 0x30;
    const CFG_STEP_UNWIND: u32 = 0x38;
    const CFG_VERTS_RET: u32 = 0x40;
    const CFG_VERTS_UNWIND: u32 = 0x48;
    const CFG_RAIL_UPDATE_RET: u32 = 0x50;
    const CFG_RAIL_UPDATE_UNWIND: u32 = 0x58;
    const CFG_NASH_RET: u32 = 0x60;
    const CFG_NASH_UNWIND: u32 = 0x68;
    const CFG_HASH_RET: u32 = 0x70;
    const CFG_HASH_UNWIND: u32 = 0x78;
    const CFG_MISS_MUT_ADDR: u32 = 0x80;
    const CFG_MISS_MUT_VAL: u32 = 0x84;
    const CFG_MISS_UNWIND_TARGET: u32 = 0x88;

    const UNWOUND: u32 = 0xdead_0000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x80 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn clobber(c: &mut Cpu) {
        for reg in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[reg][0] = 0;
        }
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            c.bus.write32(addr, val);
        }
    }

    fn finish(c: &mut Cpu, ret: u64, unwind: bool) {
        clobber(c);
        c.g[V0][0] = ret;
        c.pc = if unwind { UNWOUND } else { c.g[RA][0] as u32 };
    }

    fn fake_flex_bridge_springs_step(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_bridge_springs_step),
                ssx3_ee::s11::f_00353fc0__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_STEP_RET);
        let unwind = c.bus.read32(CFG + CFG_STEP_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_flex_bridge_update_verts(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_bridge_update_verts),
                ssx3_ee::s11::f_003475d8__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_VERTS_RET);
        let unwind = c.bus.read32(CFG + CFG_VERTS_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_world_obj_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_save),
                ssx3_ee::s11::f_0034fe90__generated,
            );
        }
        mutate(c, CFG_WORLD_MUT_ADDR, CFG_WORLD_MUT_VAL);
        let ret = c.bus.read64(CFG + CFG_WORLD_RET);
        let unwind = c.bus.read32(CFG + CFG_WORLD_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_flex_bridge_springs_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_bridge_springs_save),
                ssx3_ee::s11::f_003545d8__generated,
            );
        }
        mutate(c, CFG_SPRINGS_MUT_ADDR, CFG_SPRINGS_MUT_VAL);
        let ret = c.bus.read64(CFG + CFG_SPRINGS_RET);
        let unwind = c.bus.read32(CFG + CFG_SPRINGS_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_flex_rail_update_space_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flex_rail_update_space_node),
                ssx3_ee::s11::f_00348058__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_RAIL_UPDATE_RET);
        let unwind = c.bus.read32(CFG + CFG_RAIL_UPDATE_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_world_get_nash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_get_nash),
                ssx3_ee::s09::f_002d1be0__generated,
            );
        }
        let ret = c.bus.read64(CFG + CFG_NASH_RET);
        let unwind = c.bus.read32(CFG + CFG_NASH_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    fn fake_spatial_hash_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spatial_hash_update),
                ssx3_ee::s10::f_003291e0__generated,
            );
        }
        let bbox = c.g[A3][0] as u32;
        let old = c.g[T0][0] as u32;
        for i in 0..8u32 {
            let b = c.bus.read32(bbox.wrapping_add(4 * i));
            put32(c, JOURNAL + 4 * i, b);
            let o = c.bus.read32(old.wrapping_add(4 * i));
            put32(c, JOURNAL + 0x20 + 4 * i, o);
        }
        let ret = c.bus.read64(CFG + CFG_HASH_RET);
        let unwind = c.bus.read32(CFG + CFG_HASH_UNWIND) != 0;
        finish(c, ret, unwind);
    }

    /// The miss hook for the synthetic virtual targets: optional idempotent mutation, the
    /// normal deterministic fake call record, and an optional unwind on one target.
    fn miss_action(c: &mut Cpu, target: u32) {
        mutate(c, CFG_MISS_MUT_ADDR, CFG_MISS_MUT_VAL);
        fakes::fake_call(c, target);
        let unw_target = c.bus.read32(CFG + CFG_MISS_UNWIND_TARGET);
        if unw_target != 0 && unw_target == target {
            c.pc = UNWOUND;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00353FC0),
                fake_flex_bridge_springs_step,
                prev_cell(fake_flex_bridge_springs_step),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003475D8),
                fake_flex_bridge_update_verts,
                prev_cell(fake_flex_bridge_update_verts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE90),
                fake_world_obj_save,
                prev_cell(fake_world_obj_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003545D8),
                fake_flex_bridge_springs_save,
                prev_cell(fake_flex_bridge_springs_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00348058),
                fake_flex_rail_update_space_node,
                prev_cell(fake_flex_rail_update_space_node),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1BE0),
                fake_world_get_nash,
                prev_cell(fake_world_get_nash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003291E0),
                fake_spatial_hash_update,
                prev_cell(fake_spatial_hash_update),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- FlexBridge_InitSegmentMidpoints. -----------------------------------------------------
    // Branches: count <= 0 (-2, -1, 0: loop skipped, start/end still computed from pts[0],
    // pts[count] and segs[0].pos), count > 0 (1, 2, 3, 6: one to six segment midpoints, loop
    // back edge taken and not taken). VU0 sub/scale/add in the original operation order with
    // edge-case and random float lanes; start/end recomputation with a fresh segs pointer and
    // the count captured before the loop; whole 64-bit return (the leftover v0 = end.xy).
    // Not reached: the old cycle-driven event back edge (the fixture never makes an event due).

    pair_u64!(
        old_bridge_init_segment_midpoints,
        new_bridge_init_segment_midpoints,
        ssx3_ee::s11::f_00346d38__generated,
        a_flex_bridge_init_segment_midpoints
    );

    #[test]
    fn flex_bridge_init_segment_midpoints_boundary() {
        fakes::boundary_mapped(
            old_bridge_init_segment_midpoints,
            new_bridge_init_segment_midpoints,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_6d38);
                fill(c, &mut r, SELF, 0x80 / 4);
                for i in 0..0x160 / 4 {
                    let v = if seed % 2 == 0 {
                        r.edge_f32()
                    } else {
                        r.next_u32()
                    };
                    put32(c, PTS.wrapping_sub(0x40) + 4 * i, v);
                }
                for i in 0..0x300 / 4 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.next_u32()
                    };
                    put32(c, SEGS + 4 * i, v);
                }
                let count: i32 = match seed % 8 {
                    0 => -2,
                    1 => -1,
                    2 => 0,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 6,
                    _ => (seed % 7) as i32,
                };
                put32(c, SELF + NODE_COUNT, count as u32);
                put32(c, SELF + NODE_SEGS, SEGS);
                put32(c, SELF + NODE_PTS, PTS);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FlexBridge_Update. -------------------------------------------------------------------
    // Branches: straight-line two calls (`FlexBridge_SpringsStep(self + 0x50)`, then
    // `FlexBridge_UpdateVerts(self)`), incoming high bits in `self`, both calls returning (the
    // second callee's v0 survives) and either call unwinding (early return, no second call).

    pair_void!(
        old_bridge_update,
        new_bridge_update,
        ssx3_ee::s11::f_003475a8__generated,
        a_flex_bridge_update
    );

    #[test]
    fn flex_bridge_update_boundary() {
        fakes::boundary(old_bridge_update, new_bridge_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_75a8);
            put64(c, CFG + CFG_STEP_RET, full64(&mut r));
            put64(c, CFG + CFG_VERTS_RET, full64(&mut r));
            put32(c, CFG + CFG_STEP_UNWIND, (seed % 13 == 0) as u32);
            put32(
                c,
                CFG + CFG_VERTS_UNWIND,
                (seed % 11 == 0 && seed % 13 != 0) as u32,
            );
            fill(c, &mut r, SELF, 0x90 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexBridge_Save. ---------------------------------------------------------------------
    // Branches: straight-line three calls; `WorldObj_Save(self, stream)` and
    // `FlexBridge_SpringsSave(self + 0x50, stream)`, both can replace the stream v-table before
    // the third call reloads it; slot-1 signed delta 0/positive/negative/0x7ffc/0x8000/random;
    // virtual target TARGET1 or TARGET2 (v-table switch after the first or second callee); high
    // garbage in `self`/`stream`; and unwinds after call 1, call 2 and the virtual call.

    pair_void!(
        old_bridge_save,
        new_bridge_save,
        ssx3_ee::s11::f_00347d38__generated,
        a_flex_bridge_save
    );

    #[test]
    fn flex_bridge_save_boundary() {
        fakes::boundary(old_bridge_save, new_bridge_save, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_7d38);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, STREAM, 0x20 / 4);
            fill(c, &mut r, VT1, 0x20 / 4);
            fill(c, &mut r, VT2, 0x20 / 4);
            put32(c, STREAM, VT1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            c.bus.write16(VT1 + STREAM_SLOT1, d1 as u16);
            put32(c, VT1 + STREAM_SLOT1 + 4, TARGET1);
            c.bus.write16(VT2 + STREAM_SLOT1, d2 as u16);
            put32(c, VT2 + STREAM_SLOT1 + 4, TARGET2);
            put64(c, CFG + CFG_WORLD_RET, full64(&mut r));
            put64(c, CFG + CFG_SPRINGS_RET, full64(&mut r));
            put32(c, CFG + CFG_WORLD_UNWIND, (seed % 13 == 0) as u32);
            put32(
                c,
                CFG + CFG_SPRINGS_UNWIND,
                (seed % 11 == 0 && seed % 13 != 0) as u32,
            );
            if seed % 5 == 1 || seed % 5 == 3 {
                put32(c, CFG + CFG_WORLD_MUT_ADDR, STREAM);
                put32(c, CFG + CFG_WORLD_MUT_VAL, VT2);
            }
            if seed % 5 == 2 || seed % 5 == 4 {
                put32(c, CFG + CFG_SPRINGS_MUT_ADDR, STREAM);
                put32(c, CFG + CFG_SPRINGS_MUT_VAL, VT2);
            }
            if seed % 17 == 0 {
                let target = if seed % 5 == 0 { TARGET1 } else { TARGET2 };
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, target);
                c.hooks.miss = miss_action;
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexRail_Update. ---------------------------------------------------------------------
    // Branches: both virtual calls (`vt+0x178`, fresh `vt+0x180` lookup), signed deltas
    // 0/positive/negative/0x7ffc/0x8000/random; the first virtual call can replace the node
    // v-table so the second call uses VT2's slot 48 target TARGET2 (and delta) instead of
    // VT1's TARGET1; then `FlexRail_UpdateSpaceNode(self)`; unwinds after each of the three calls.

    pair_void!(
        old_rail_update,
        new_rail_update,
        ssx3_ee::s11::f_00348008__generated,
        a_flex_rail_update
    );

    #[test]
    fn flex_rail_update_boundary() {
        fakes::boundary(old_rail_update, new_rail_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_8008);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, VT1, 0x200 / 4);
            fill(c, &mut r, VT2, 0x200 / 4);
            put32(c, SELF + RAIL_VTABLE, VT1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            let d3 = delta_for(seed / 5, &mut r);
            let d4 = delta_for(seed / 7, &mut r);
            c.bus.write16(VT1 + RAIL_SLOT_UPDATE1, d1 as u16);
            put32(c, VT1 + RAIL_SLOT_UPDATE1 + 4, fakes::FAKE);
            c.bus.write16(VT1 + RAIL_SLOT_UPDATE2, d3 as u16);
            put32(c, VT1 + RAIL_SLOT_UPDATE2 + 4, TARGET1);
            c.bus.write16(VT2 + RAIL_SLOT_UPDATE1, d2 as u16);
            put32(c, VT2 + RAIL_SLOT_UPDATE1 + 4, fakes::FAKE);
            c.bus.write16(VT2 + RAIL_SLOT_UPDATE2, d4 as u16);
            put32(c, VT2 + RAIL_SLOT_UPDATE2 + 4, TARGET2);
            put64(c, CFG + CFG_RAIL_UPDATE_RET, full64(&mut r));
            let mutate = seed % 3 == 0;
            if mutate {
                put32(c, CFG + CFG_MISS_MUT_ADDR, SELF + RAIL_VTABLE);
                put32(c, CFG + CFG_MISS_MUT_VAL, VT2);
            }
            let second_target = if mutate { TARGET2 } else { TARGET1 };
            if seed % 13 == 0 {
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, fakes::FAKE);
            } else if seed % 11 == 0 {
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, second_target);
            } else if seed % 7 == 0 {
                put32(c, CFG + CFG_RAIL_UPDATE_UNWIND, 1);
            }
            c.hooks.miss = miss_action;
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FlexRail_UpdateSpaceNode. ------------------------------------------------------------
    // Branches: old box snapshot copied before the slot-50 update; slot-50 signed delta
    // 0/positive/negative/0x7ffc/0x8000/random; the virtual call can mutate `self+0x34` (the
    // spatial-hash fake journals both the updated box and the untouched stack snapshot);
    // `World_GetNash()` whole 64-bit result forwarded; `SpatialHash_Update` with type 2,
    // sign-extended id, box pointer and old pointer; unwinds after each of the three calls.

    pair_void!(
        old_rail_update_space_node,
        new_rail_update_space_node,
        ssx3_ee::s11::f_00348058__generated,
        a_flex_rail_update_space_node
    );

    #[test]
    fn flex_rail_update_space_node_boundary() {
        fakes::boundary(
            old_rail_update_space_node,
            new_rail_update_space_node,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_8058);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, VT1, 0x200 / 4);
                put32(c, SELF + RAIL_VTABLE, VT1);
                put32(c, SELF + RAIL_ID, r.next_u32());
                let d = delta_for(seed, &mut r);
                c.bus.write16(VT1 + RAIL_SLOT_SPACE, d as u16);
                put32(c, VT1 + RAIL_SLOT_SPACE + 4, fakes::FAKE);
                put64(c, CFG + CFG_NASH_RET, full64(&mut r));
                put64(c, CFG + CFG_HASH_RET, full64(&mut r));
                put32(c, CFG + CFG_NASH_UNWIND, (seed % 13 == 0) as u32);
                put32(
                    c,
                    CFG + CFG_HASH_UNWIND,
                    (seed % 11 == 0 && seed % 13 != 0) as u32,
                );
                if seed % 17 == 0 {
                    put32(c, CFG + CFG_MISS_UNWIND_TARGET, fakes::FAKE);
                }
                if seed % 3 == 0 {
                    put32(c, CFG + CFG_MISS_MUT_ADDR, SELF + RAIL_BOX_MIN + 4);
                    put32(c, CFG + CFG_MISS_MUT_VAL, 0xdead_beef);
                }
                c.hooks.miss = miss_action;
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- FlexRail_Save. -----------------------------------------------------------------------
    // Branches: `WorldObj_Save(self, stream)` can replace the stream v-table before the slot-1
    // virtual call reads it; slot-1 signed delta 0/positive/negative/0x7ffc/0x8000/random;
    // target TARGET1 (no switch) or TARGET2 (switched); high garbage in `self`/`stream`; and
    // unwinds after `WorldObj_Save` and after the virtual call.

    pair_void!(
        old_rail_save,
        new_rail_save,
        ssx3_ee::s11::f_00348b40__generated,
        a_flex_rail_save
    );

    #[test]
    fn flex_rail_save_boundary() {
        fakes::boundary(old_rail_save, new_rail_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_8b40);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, STREAM, 0x20 / 4);
            fill(c, &mut r, VT1, 0x20 / 4);
            fill(c, &mut r, VT2, 0x20 / 4);
            put32(c, STREAM, VT1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3, &mut r);
            c.bus.write16(VT1 + STREAM_SLOT1, d1 as u16);
            put32(c, VT1 + STREAM_SLOT1 + 4, TARGET1);
            c.bus.write16(VT2 + STREAM_SLOT1, d2 as u16);
            put32(c, VT2 + STREAM_SLOT1 + 4, TARGET2);
            put64(c, CFG + CFG_WORLD_RET, full64(&mut r));
            put32(c, CFG + CFG_WORLD_UNWIND, (seed % 13 == 0) as u32);
            if seed % 3 != 0 {
                put32(c, CFG + CFG_WORLD_MUT_ADDR, STREAM);
                put32(c, CFG + CFG_WORLD_MUT_VAL, VT2);
            }
            if seed % 17 == 0 {
                let target = if seed % 3 != 0 { TARGET2 } else { TARGET1 };
                put32(c, CFG + CFG_MISS_UNWIND_TARGET, target);
                c.hooks.miss = miss_action;
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
