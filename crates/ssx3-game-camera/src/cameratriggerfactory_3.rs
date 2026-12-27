//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-3`): the camera trigger octree query
//! `CameraTriggerMan_CollectOctreeTriggersInBox` (0x00174848, the reference's
//! `nash_privy_QueryHelper_helpX`).
//!
//! The function first walks the node's own trigger list with the crossing callback (`ctx1`):
//! each type-4 entry is a trigger whose volume is asked `containsPoint(volume, rider->getPosition)`
//! through the two gcc 2.9x virtual slots; a hit marks the trigger's node in the active list
//! (found) or adds it. Leaves (`level == 11`) stop there. Other cells test the two child halves
//! per axis against the query box (expanded by 0.2 cell) and the eight children in the original
//! order 0, 1, 3, 2, 6, 7, 5, 4: a child that overlaps is walked recursively, or, when its half
//! cells lie wholly inside the box, collected in place with the inside callback (`ctx2`):
//! its own trigger list then `CollectOctreeNodeTriggers` on each of its children.
//!
//! The cell key passed to recursive calls is a four-word scratch record (level, x, y, z) in the
//! original 0xf0-byte frame; it is kept in a scratch frame at the same offsets because the
//! register-level recursive body still reads it through `t1`. Guest objects stay in RAM through
//! named offsets; calls to code that is still register-level (the virtual slots, the active
//! list's `Find`/`Add`, `CollectOctreeNodeTriggers` and the recursion itself) stay `gcall`s by
//! address so the call logs match.
//!
//! Floats: the box arithmetic goes through [`FpuF32`] in the original operation order (the six
//! `.lit4` 0.2f constants are embedded, and the fixture writes them to the pool); `f13` and
//! `f12` are left as the original leaves them after the x-half tests at the points where guest
//! calls are made.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (except the scratch
//! child-key record), FCC and other FPU scratch leftovers, and the stale argument registers the
//! old body leaves for callees that do not read them. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

/// The function itself (recursive calls go to this address).
const IN_BOX: u32 = 0x0017_4848;
/// `ActiveCameraTriggerList_Find(list, trigger)`.
const ACTIVE_FIND: u32 = 0x0016_c6b0;
/// `ActiveCameraTriggerList_Add(list, trigger)`.
const ACTIVE_ADD: u32 = 0x0016_c718;
/// `CameraTriggerMan_CollectOctreeNodeTriggers(node, ctx)`.
const COLLECT_NODE: u32 = 0x0017_6890;

// --- Guest object layouts. ---------------------------------------------------------------------

// An octree node is a typed `NashCell`: its trigger list is `lists[2]` (+0x28).
const TYPED_LIST: usize = 2;
#[cfg(test)]
const NODE_LIST: u32 = 0x28;

// A trigger-list entry (`cCTNode`): next entry at +0, kind at +8 (4 = camera trigger), trigger
// at +0xc.
const ENTRY_NEXT: u32 = 0x0;
const ENTRY_TYPE: u32 = 0x8;
const ENTRY_TRIGGER: u32 = 0xc;
const ENTRY_CAMERA_TRIGGER: u32 = 4;
/// The word set to 1 on the active-list node when `Find` hits.
const ACTIVE_NODE_FLAG: u32 = 0xc;

// The collision callback: the active list object at +0 and the rider at +4.
const CTX_LIST: u32 = 0x0;
const CTX_RIDER: u32 = 0x4;

// A camera trigger: its volume at +8.
const TRIGGER_VOLUME: u32 = 0x8;

// A volume object: its vtable pointer at +0x24 (slot 7 is `containsPoint`: delta at +0x38,
// function at +0x3c).
const VOLUME_VTABLE: u32 = 0x24;
const VT_VOLUME_CONTAINS: u32 = 0x38;

// A rider (cBeing): its vtable pointer at +0x6c0 (slot 5 is `getPosition`: delta at +0x28,
// function at +0x2c).
const RIDER_VTABLE: u32 = 0x6c0;
const VT_RIDER_POSITION: u32 = 0x28;

// The cell key (`t1`): level, x, y, z.
const CELL_LEVEL: u32 = 0x0;
const CELL_X: u32 = 0x4;
const CELL_Y: u32 = 0x8;
const CELL_Z: u32 = 0xc;
const CELL_LEAF_LEVEL: u32 = 11;

// The query box (`tBoundBox`): MinPoint at +0 and MaxPoint at +0x10.
const BOX_MIN_X: u32 = 0x0;
const BOX_MIN_Y: u32 = 0x4;
const BOX_MIN_Z: u32 = 0x8;
const BOX_MAX_X: u32 = 0x10;
const BOX_MAX_Y: u32 = 0x14;
const BOX_MAX_Z: u32 = 0x18;

// The original frame's child-key record (and its offsets).
const FRAME_SIZE: u32 = 0xf0;
const DESC_LEVEL: u32 = 0x0;
const DESC_X: u32 = 0x4;
const DESC_Y: u32 = 0x8;
const DESC_Z: u32 = 0xc;

/// The 0.2 cell-width margin (the original's `.lit4` words at `gp - 0x631c` .. `gp - 0x6308`,
/// all `0x3e4c_cccd`).
const EDGE: FpuF32 = FpuF32(0x3e4c_cccd);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `c.lh` vtable delta (sign-extended 16 bits, used as a 32-bit address adjustment).
fn lh_delta(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// Run `f` with a scratch frame of `size` bytes below `sp`, at the offsets the original frame
/// used; `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Write the four-word child cell key into the scratch frame.
fn write_desc(c: &mut Cpu, frame: u32, level: u32, x: u32, y: u32, z: u32) {
    wr32(c, frame.wrapping_add(DESC_LEVEL), level);
    wr32(c, frame.wrapping_add(DESC_X), x);
    wr32(c, frame.wrapping_add(DESC_Y), y);
    wr32(c, frame.wrapping_add(DESC_Z), z);
}

/// Walk one node's trigger list with `mgr` as the collision callback.
fn walk_list(c: &mut Cpu, mut entry: u32, mgr: u32) -> R<()> {
    while entry != 0 {
        if rd32(c, entry.wrapping_add(ENTRY_TYPE)) == ENTRY_CAMERA_TRIGGER {
            let trigger = rd32(c, entry.wrapping_add(ENTRY_TRIGGER));
            let rider = rd32(c, mgr.wrapping_add(CTX_RIDER));
            let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
            let vt_rider = rd32(c, rider.wrapping_add(RIDER_VTABLE));
            let vt_volume = rd32(c, volume.wrapping_add(VOLUME_VTABLE));
            let delta_rider = lh_delta(c, vt_rider.wrapping_add(VT_RIDER_POSITION));
            let delta_volume = lh_delta(c, vt_volume.wrapping_add(VT_VOLUME_CONTAINS));
            let get_position = rd32(c, vt_rider.wrapping_add(VT_RIDER_POSITION + 4));
            let this_rider = rider.wrapping_add(RIDER_VTABLE).wrapping_add(delta_rider);
            let volume_this = volume.wrapping_add(delta_volume);
            let position = gcall(c, get_position, [this_rider])?;
            let contains = rd32(c, vt_volume.wrapping_add(VT_VOLUME_CONTAINS + 4));
            let hit = gcall(c, contains, [volume_this, position])?;
            if hit != 0 {
                let list = rd32(c, mgr.wrapping_add(CTX_LIST));
                let found = gcall(c, ACTIVE_FIND, [list, trigger])?;
                if found != 0 {
                    wr32(c, found.wrapping_add(ACTIVE_NODE_FLAG), 1);
                } else {
                    let list = rd32(c, mgr.wrapping_add(CTX_LIST));
                    gcall(c, ACTIVE_ADD, [list, trigger])?;
                }
            }
        }
        entry = rd32(c, entry.wrapping_add(ENTRY_NEXT));
    }
    Ok(())
}

/// The "child wholly inside the box" path: walk the child's own list with `mgr`, then collect
/// each of its eight non-null children.
fn collect_subtree(c: &mut Cpu, node: u32, mgr: u32) -> R<()> {
    let (cell_children, cell_lists) = read_cell(c, node, |n| (n.children, n.lists));
    let list = cell_lists[TYPED_LIST];
    if list != 0 {
        walk_list(c, list, mgr)?;
    }
    for child in cell_children {
        if child != 0 {
            gcall(c, COLLECT_NODE, [child, mgr])?;
        }
    }
    Ok(())
}

/// One of the eight children: skip when null or outside; collect when wholly inside, otherwise
/// recurse with the current child cell key.
#[allow(clippy::too_many_arguments)]
fn visit_child(
    c: &mut Cpu,
    child: u32,
    overlap: bool,
    inside: bool,
    hit: u32,
    ctx1: u32,
    ctx2: u32,
    box_: u32,
    frame: u32,
) -> R<()> {
    if child != 0 && overlap {
        if inside {
            collect_subtree(c, child, ctx2)?;
        } else {
            gcall(c, IN_BOX, [hit, ctx1, ctx2, box_, child, frame])?;
        }
    }
    Ok(())
}

/// `void CameraTriggerMan_CollectOctreeTriggersInBox(hit, ctx1, ctx2, box, node, cell)`
/// (0x00174848).
pub fn collect_octree_triggers_in_box(
    c: &mut Cpu,
    hit: u32,
    ctx1: u32,
    ctx2: u32,
    box_: u32,
    node: u32,
    cell: u32,
) -> R<()> {
    framed(c, FRAME_SIZE, |c, frame| {
        // The whole cell once: nothing below changes the octree.
        let (cell_words_children, cell_words_lists) = read_cell(c, node, |n| (n.children, n.lists));
        let root_list = cell_words_lists[TYPED_LIST];
        if root_list != 0 {
            walk_list(c, root_list, ctx1)?;
        }
        let level = rd32(c, cell.wrapping_add(CELL_LEVEL));
        if level == CELL_LEAF_LEVEL {
            return Ok(());
        }
        let cx = rd32(c, cell.wrapping_add(CELL_X)).wrapping_shl(1);
        let cy = rd32(c, cell.wrapping_add(CELL_Y)).wrapping_shl(1);
        let cz = rd32(c, cell.wrapping_add(CELL_Z)).wrapping_shl(1);
        let child_level = level.wrapping_sub(1);
        write_desc(c, frame, child_level, cx, cy, cz);

        let size = FpuF32((level.wrapping_add(0x7e)) << 23);
        let min_x = FpuF32(rd32(c, box_.wrapping_add(BOX_MIN_X)));
        let max_x = FpuF32(rd32(c, box_.wrapping_add(BOX_MAX_X)));
        let min_y = FpuF32(rd32(c, box_.wrapping_add(BOX_MIN_Y)));
        let max_y = FpuF32(rd32(c, box_.wrapping_add(BOX_MAX_Y)));
        let min_z = FpuF32(rd32(c, box_.wrapping_add(BOX_MIN_Z)));
        let max_z = FpuF32(rd32(c, box_.wrapping_add(BOX_MAX_Z)));

        // The two x halves.
        let fcx = FpuF32::from_i32(cx as i32);
        let fcx1 = FpuF32::from_i32(cx.wrapping_add(1) as i32);
        let fcx2 = FpuF32::from_i32(cx.wrapping_add(2) as i32);
        let ulo0 = (fcx - EDGE) * size;
        let uhi0 = (fcx1 + EDGE) * size;
        let ulo1 = (fcx1 - EDGE) * size;
        let uhi1 = (fcx2 + EDGE) * size;
        // The original leaves the box minimum in f13 and the high half's low edge in f12 from
        // here on (the callers may read them).
        c.f[13] = min_x.0;
        c.f[12] = ulo1.0;
        let fu0 = min_x.lt(uhi0) && ulo0.lt(max_x);
        let fu1 = min_x.lt(uhi1) && ulo1.lt(max_x);
        if !fu0 && !fu1 {
            return Ok(());
        }

        // The two y halves.
        let fcy = FpuF32::from_i32(cy as i32);
        let fcy1 = FpuF32::from_i32(cy.wrapping_add(1) as i32);
        let fcy2 = FpuF32::from_i32(cy.wrapping_add(2) as i32);
        let vlo0 = (fcy - EDGE) * size;
        let vhi0 = (fcy1 + EDGE) * size;
        let vlo1 = (fcy1 - EDGE) * size;
        let vhi1 = (fcy2 + EDGE) * size;
        let fv0 = min_y.lt(vhi0) && vlo0.lt(max_y);
        let fv1 = min_y.lt(vhi1) && vlo1.lt(max_y);
        if !fv0 && !fv1 {
            return Ok(());
        }

        // The two z halves.
        let fcz = FpuF32::from_i32(cz as i32);
        let fcz1 = FpuF32::from_i32(cz.wrapping_add(1) as i32);
        let fcz2 = FpuF32::from_i32(cz.wrapping_add(2) as i32);
        let wlo0 = (fcz - EDGE) * size;
        let whi0 = (fcz1 + EDGE) * size;
        let wlo1 = (fcz1 - EDGE) * size;
        let whi1 = (fcz2 + EDGE) * size;
        let fw0 = min_z.lt(whi0) && wlo0.lt(max_z);
        let fw1 = min_z.lt(whi1) && wlo1.lt(max_z);
        if !fw0 && !fw1 {
            return Ok(());
        }

        // Which half cells lie wholly inside the box.
        let iu0 = min_x.lt(ulo0) && uhi0.lt(max_x);
        let iu1 = min_x.lt(ulo1) && uhi1.lt(max_x);
        let iv0 = min_y.lt(vlo0) && vhi0.lt(max_y);
        let iv1 = min_y.lt(vlo1) && vhi1.lt(max_y);
        let iw0 = min_z.lt(wlo0) && whi0.lt(max_z);
        let iw1 = min_z.lt(wlo1) && whi1.lt(max_z);

        // The eight children in the original order 0, 1, 3, 2, 6, 7, 5, 4, updating the child
        // cell key before each visit.
        let mut dx = cx;
        let mut dy = cy;
        let mut dz = cz;
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[0],
            fu0 && fv0 && fw0,
            iu0 && iv0 && iw0,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dz = dz.wrapping_add(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[1],
            fu0 && fv0 && fw1,
            iu0 && iv0 && iw1,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dy = dy.wrapping_add(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[3],
            fu0 && fv1 && fw1,
            iu0 && iv1 && iw1,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dz = dz.wrapping_sub(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[2],
            fu0 && fv1 && fw0,
            iu0 && iv1 && iw0,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dx = dx.wrapping_add(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[6],
            fu1 && fv1 && fw0,
            iu1 && iv1 && iw0,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dz = dz.wrapping_add(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[7],
            fu1 && fv1 && fw1,
            iu1 && iv1 && iw1,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dy = dy.wrapping_sub(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[5],
            fu1 && fv0 && fw1,
            iu1 && iv0 && iw1,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        dz = dz.wrapping_sub(1);
        write_desc(c, frame, child_level, dx, dy, dz);
        visit_child(
            c,
            cell_words_children[4],
            fu1 && fv0 && fw0,
            iu1 && iv0 && iw0,
            hit,
            ctx1,
            ctx2,
            box_,
            frame,
        )?;
        Ok(())
    })
}

fn a_camera_trigger_man_collect_octree_triggers_in_box(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = collect_octree_triggers_in_box(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0017_4848,
    a_camera_trigger_man_collect_octree_triggers_in_box,
    "CameraTriggerMan_CollectOctreeTriggersInBox",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, put_words};

    const SEEDS: u32 = 200;
    /// The gate word and magic of this module's fakes.
    const GATE: u32 = DATA + 0x4770;
    const MAGIC: u32 = 0x5e32_0008;

    /// This module's private fixture range (`DATA+0x174_0000..DATA+0x178_0000`).
    const BASE: u32 = DATA + 0x174_0000;
    const ROOT: u32 = BASE + 0x0000;
    const NODE1: u32 = BASE + 0x0040;
    const NODE2: u32 = BASE + 0x0080;
    const DESC: u32 = BASE + 0x0100;
    const BOX: u32 = BASE + 0x0120;
    const ROOT_ENTRIES: u32 = BASE + 0x0200;
    const N1_ENTRIES: u32 = BASE + 0x0240;
    const TRIG_FALSE: u32 = BASE + 0x0400;
    const VOL_FALSE: u32 = BASE + 0x0440;
    const VT_FALSE: u32 = BASE + 0x0480;
    const TRIG_TRUE_A: u32 = BASE + 0x0500;
    const VOL_TRUE_A: u32 = BASE + 0x0540;
    const VT_TRUE_A: u32 = BASE + 0x0580;
    const TRIG_TRUE_B: u32 = BASE + 0x0600;
    const VOL_TRUE_B: u32 = BASE + 0x0640;
    const VT_TRUE_B: u32 = BASE + 0x0680;
    const MGR1: u32 = BASE + 0x0700;
    const MGR2: u32 = BASE + 0x0720;
    const HEAD1: u32 = BASE + 0x0740;
    const HEAD2: u32 = BASE + 0x0760;
    const ACTIVE1: u32 = BASE + 0x0780;
    const ACTIVE2: u32 = BASE + 0x07a0;
    const RIDER1: u32 = BASE + 0x1000;
    const RIDER2: u32 = BASE + 0x2000;
    const VT_RIDER1: u32 = BASE + 0x3000;
    const VT_RIDER2: u32 = BASE + 0x3100;

    /// The child bit masks (bit i = child pointer at node + 4*i).
    const PATTERNS: [u32; 5] = [0xFF, 0x0F, 0xF0, 0xAA, 0x55];

    fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn entry(c: &mut Cpu, at: u32, next: u32, typ: u32, trig: u32) {
        w(c, at, next);
        w(c, at + 4, 0);
        w(c, at + 8, typ);
        w(c, at + 0xc, trig);
    }

    /// 0: empty list; 1: one skipped kind-3 entry; 2: one trigger whose volume rejects the
    /// position; 3: a hit trigger (Find hit, sets the active node's flag), a second trigger
    /// (Find miss, Add) and a trailing kind-3 entry.
    fn build_list(c: &mut Cpu, base: u32, variant: u32) -> u32 {
        match variant {
            0 => 0,
            1 => {
                entry(c, base, 0, 3, 0);
                base
            }
            2 => {
                entry(c, base, 0, 4, TRIG_FALSE);
                base
            }
            _ => {
                entry(c, base, base + 0x10, 4, TRIG_TRUE_A);
                entry(c, base + 0x10, base + 0x20, 4, TRIG_TRUE_B);
                entry(c, base + 0x20, 0, 3, 0);
                base
            }
        }
    }

    fn tree(c: &mut Cpu, pattern: u32, lv: u32) {
        let root_list = build_list(c, ROOT_ENTRIES, lv);
        let n1_list = build_list(c, N1_ENTRIES, (lv + 1) % 4);
        for i in 0..8u32 {
            let child = if (pattern >> i) & 1 != 0 { NODE1 } else { 0 };
            w(c, ROOT + 4 * i, child);
            let grandchild = if (pattern >> i) & 1 != 0 { NODE2 } else { 0 };
            w(c, NODE1 + 4 * i, grandchild);
            w(c, NODE2 + 4 * i, 0);
        }
        w(c, ROOT + NODE_LIST, root_list);
        w(c, NODE1 + NODE_LIST, n1_list);
        w(c, NODE2 + NODE_LIST, 0);
    }

    fn objects(c: &mut Cpu) {
        // A rejecting volume (`containsPoint` runs the real ActiveCameraTriggerList_Find on an
        // empty list at volume_this + 0, so it answers 0).
        w(c, TRIG_FALSE + TRIGGER_VOLUME, VOL_FALSE);
        w(c, VOL_FALSE, 0);
        w(c, VOL_FALSE + VOLUME_VTABLE, VT_FALSE);
        c.bus.write16(VT_FALSE as u32 + VT_VOLUME_CONTAINS, 0);
        w(c, VT_FALSE + VT_VOLUME_CONTAINS + 4, ACTIVE_FIND);
        // Two accepting volumes (`containsPoint` is the synthetic fake: nonzero answer).
        for (trig, vol, vt, delta) in [
            (TRIG_TRUE_A, VOL_TRUE_A, VT_TRUE_A, 0x10u16),
            (TRIG_TRUE_B, VOL_TRUE_B, VT_TRUE_B, 0x20u16),
        ] {
            w(c, trig + TRIGGER_VOLUME, vol);
            w(c, vol, 0);
            w(c, vol + VOLUME_VTABLE, vt);
            c.bus.write16(vt + VT_VOLUME_CONTAINS, delta);
            w(c, vt + VT_VOLUME_CONTAINS + 4, fakes::FAKE);
        }
        // The two riders: their `getPosition` virtual slot is the synthetic fake; the second
        // rider's delta is negative.
        w(c, RIDER1 + RIDER_VTABLE, VT_RIDER1);
        w(c, RIDER2 + RIDER_VTABLE, VT_RIDER2);
        c.bus.write16(VT_RIDER1 + VT_RIDER_POSITION, 0x30);
        w(c, VT_RIDER1 + VT_RIDER_POSITION + 4, fakes::FAKE);
        c.bus.write16(VT_RIDER2 + VT_RIDER_POSITION, 0xfff0);
        w(c, VT_RIDER2 + VT_RIDER_POSITION + 4, fakes::FAKE);
        // The two collision callbacks and their active lists.
        w(c, MGR1, HEAD1);
        w(c, MGR1 + CTX_RIDER, RIDER1);
        w(c, MGR2, HEAD2);
        w(c, MGR2 + CTX_RIDER, RIDER2);
        w(c, HEAD1, ACTIVE1);
        w(c, HEAD2, ACTIVE2);
        w(c, ACTIVE1, TRIG_TRUE_A);
        w(c, ACTIVE1 + 4, 0);
        w(c, ACTIVE1 + ACTIVE_NODE_FLAG, 0);
        w(c, ACTIVE2, TRIG_TRUE_A);
        w(c, ACTIVE2 + 4, 0);
        w(c, ACTIVE2 + ACTIVE_NODE_FLAG, 0);
    }

    fn set_box(c: &mut Cpu, min: [f32; 3], max: [f32; 3]) {
        for i in 0..3u32 {
            w(c, BOX + 4 * i, min[i as usize].to_bits());
            w(c, BOX + BOX_MAX_X + 4 * i, max[i as usize].to_bits());
        }
    }

    fn set_cell(c: &mut Cpu, level: u32, x: u32, y: u32, z: u32) {
        w(c, DESC, level);
        w(c, DESC + 4, x);
        w(c, DESC + 8, y);
        w(c, DESC + 12, z);
    }

    /// Scenario 0: leaf; 1: x outside; 2: x overlaps, y outside; 3: x,y overlap, z outside;
    /// 4: all halves overlap but none is inside (every child descends); 5: huge box (every child
    /// is collected); 6: mixed inside flags (low halves inside, high halves not; some children
    /// collect, some descend); 7: only the low halves overlap (only child 0 considered);
    /// 8: only the high halves overlap (only child 4 considered); 9: random cell and box.
    fn scenario(c: &mut Cpu, s: u32, r: &mut Rng) {
        match s {
            0 => {
                set_cell(c, 11, r.next_u32() % 4, r.next_u32() % 4, r.next_u32() % 4);
                set_box(c, [0.0; 3], [0.0; 3]);
            }
            1 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [100.0, -1.0, -1.0], [101.0, 1.0, 1.0]);
            }
            2 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [-1.0, 100.0, -1.0], [1.0, 101.0, 1.0]);
            }
            3 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [-1.0, -1.0, 100.0], [1.0, 1.0, 101.0]);
            }
            4 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [0.3; 3], [0.7; 3]);
            }
            5 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [-1000.0; 3], [1000.0; 3]);
            }
            6 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [-0.5; 3], [0.65; 3]);
            }
            7 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [-0.05; 3], [0.35; 3]);
            }
            8 => {
                set_cell(c, 0, 0, 0, 0);
                set_box(c, [0.7; 3], [0.9; 3]);
            }
            _ => {
                set_cell(
                    c,
                    r.next_u32() % 3,
                    r.next_u32() % 4,
                    r.next_u32() % 4,
                    r.next_u32() % 4,
                );
                let huge = r.next_u32() % 5 == 0;
                for i in 0..3u32 {
                    let (lo, hi) = if huge {
                        (-1000.0f32, 1000.0f32)
                    } else {
                        let lo = f32::from_bits(r.f32(8.0));
                        (lo, lo + (r.next_u32() % 4096) as f32 * 0.01)
                    };
                    w(c, BOX + 4 * i, lo.to_bits());
                    w(c, BOX + BOX_MAX_X + 4 * i, hi.to_bits());
                }
            }
        }
    }

    // --- Fake callees gated on this module's gate word. -------------------------------------

    fn fake_add(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_add), ssx3_ee::s02::f_0016c718__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_collect_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_collect_node),
                ssx3_ee::s02::f_00176890__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C718),
            fake_add,
            prev_cell(fake_add),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00176890),
            fake_collect_node,
            prev_cell(fake_collect_node),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// 200 seeds: scenario = seed % 10, child mask = PATTERNS[(seed/10) % 5], root list
    /// variant = ((seed/10)/5) % 4, so every scenario sees every mask and every list variant
    /// (root list 0..3, node1 list 1..0 rotated). The non-leaf scenarios 1..8 pin the cell
    /// coordinates so the boxes select the intended overlap and inside flags; scenario 9 varies
    /// the level, coordinates and box.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        arm(c);
        // The six `.lit4` 0.2f words the old body reads (all 0x3e4c_cccd in the image).
        put_words(c, GAME_GP.wrapping_sub(0x631c), &[0x3e4c_cccd; 6]);
        objects(c);
        let s = seed % 10;
        let k = seed / 10;
        let pattern = PATTERNS[(k % 5) as usize];
        let lv = (k / 5) % 4;
        tree(c, pattern, lv);
        scenario(c, s, &mut r);
        let hit = if seed % 3 == 0 {
            0
        } else {
            BASE + 0x8000 + 4 * seed
        };
        c.g[A0][0] = sx(hit);
        c.g[A1][0] = sx(MGR1);
        c.g[A2][0] = sx(MGR2);
        c.g[A3][0] = sx(BOX);
        c.g[T0][0] = sx(ROOT);
        c.g[T1][0] = sx(DESC);
        c.pc = 0x0017_4848;
    }

    /// `CameraTriggerMan_CollectOctreeTriggersInBox` against the generated body. Reached: leaf
    /// return; the three early overlap returns; type-4 and other entry kinds; getPosition,
    /// containsPoint (accept and reject), active Find hit/miss and Add; both active callbacks;
    /// all eight child offsets with null/outside skips; collect_subtree (empty and non-empty
    /// lists, each of the eight CollectOctreeNodeTriggers calls) and recursive descent (three
    /// node levels, both ctx objects, hit 0 and nonzero); mixed inside/overlap flags.
    #[test]
    fn camera_trigger_man_collect_octree_triggers_in_box_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s02::f_00174848__generated,
            a_camera_trigger_man_collect_octree_triggers_in_box,
            SEEDS,
            &setup,
            fakes::kernel_map,
            &[],
        );
    }
}
