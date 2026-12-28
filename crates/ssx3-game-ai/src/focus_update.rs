//! `FocusMan_Update` (0x101b60), native (`docs/plans/single-loop.md`, cluster n10): the rescan of
//! the focus set of the AI manager (`self + 0xa4` of `cAI_update`), as typed Rust over typed state.
//!
//! The manager (`FocusMan`, 0x8e0 bytes, typed: `race::FocusMan`) holds up to six boxes (`boxes[i]`:
//! `box_` a pointer to the box's position quad, `last_update_pos` the position at the last
//! rescan), the rescan stamp (`last_update_tick`, the AI frame counter of the last rescan;
//! negative forces one), the phase (`is_even`) and the focus set (`num_focus_instances` count,
//! `focus_instances` up to 512 object pointers). One update:
//!
//! 1. Each box becomes `position -/+ extent` (the quad at `0x4a61e0`), and counts as moved when
//!    its distance (VU0 length of all four lanes) from the last rescan is at least 2000.0.
//! 2. A rescan is due when a box moved, the stamp is negative, or the frame counter is at least
//!    20 frames of 60 Hz (`tick::ticks_from_frames60`) past the stamp. Otherwise nothing happens.
//! 3. The eight level roots of the world's octree (`g_world + 0x84 -> +0x20`, 0x14 bytes each:
//!    level, x, y, z, node) are visited in turn; per level the first box that overlaps the root's
//!    cell (edge `2^level`, grown by the level's margin) picks it. Below level 14 the root's whole
//!    subtree is collected (`collect_node_objects_native`); from 14 up only the root's own
//!    objects, then, unless the level (read again after the collector) is 11, its eight children
//!    through `collect_octree_node_native` with the doubled key one level down.
//! 4. The stamp and the box positions are stored, the phase flips, the objects collected that
//!    were not in focus (flag `0x100`) have entered, the old set's objects without this phase's
//!    mark (`0x200`) have left, the new set replaces the old, then `WScriptMan_FocusLeave` is
//!    called for every departure and `WScriptMan_FocusEnter` for every arrival, each group in
//!    ascending order of the unsigned key at `object + 0x78` (the merge sort of
//!    `ObjPtrArray_Sort`: ties take the later element).
//!
//! Native: the boxes' min/max, the collected list and the entered/left lists are Rust values (the
//! old body kept them in a 0x15c0-byte stack frame and copied the set with `EA_MemCopy`), and so
//! is the sort. The manager is read and written through its typed accessors. The world chain, the octree levels, the objects' flags and keys, the
//! script manager slot and the margins stay live guest memory at their addresses (the
//! register-level readers of the manager remain), read again where the original read them again
//! (the callbacks can rewrite any of it): the octree is read once per walk, a level's node at its
//! turn, its descriptor words at each overlap test and after the collector, the script manager
//! before every notification, the phase for every object, the old set's count (and each object
//! pointer of it) after every object of the departure loop, the stamp after the frame counter
//! call.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and register saves, the VU0
//! registers and accumulator, the FPU register and scratch values left behind (`cAI_update`
//! reads none of them after the call), the stale `a2`/`a3` of the two notification calls, event
//! delivery inside the loops, and the internal calls (`CollectNodeObjects`, `CollectOctreeNode`,
//! the sort and `EA_MemCopy`). What the old body did with garbage halts with a message instead:
//! a box count above six (measured at the start, or when the set is stored), a box count at the
//! scan that is negative or above the boxes measured (a callback of the frame counter call
//! raised it), a collected list above 512 objects (the manager's capacity: the old body wrote
//! past its buffers), and a focus-set count above 512 (whenever the departure loop reads it).
//! The entered and left lists have no cap. Kernel services: none.
//!
//! The two notifications get the manager and the object only; the old body passed whatever
//! `a2`/`a3` held. Nothing reads them: the bodies of `WScriptMan_FocusEnter`/`FocusLeave` write
//! `a2` before use and never touch `a3`, the four script helpers they call (0x30a270, 0x30a298,
//! 0x30a2e8, 0x30a548) do not read either (`tools/argreads.py`), the C++ prototypes are
//! `cWScriptMan_upFocusScript(int, tFocusRec*)` / `cWScriptMan_downFocusScript` (two arguments),
//! and the controller's slots 20, 21, 22 and 35 are `hasFocusCount()`,
//! `incFocusCount(tInstanceRecord*)`, `decFocusCount(tInstanceRecord*)` and `loseFocus()`.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::focus_nodes::{
    NativeFocusBox, NativeFocusKey, collect_node_objects_native, collect_octree_node_native,
    grow_slot, script_man_slot,
};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{read_cell, read_hash};
use ssx3_game_base::race::{GameModule, read_focus_man, with_focus_man};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

const FOCUS_MAN_UPDATE: u32 = 0x0010_1b60;
/// `int AI_GetFrameCounter(void)`.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `WScriptMan_FocusLeave(man, obj)` / `WScriptMan_FocusEnter(man, obj)`.
const FOCUS_LEAVE: u32 = 0x0030_a460;
const FOCUS_ENTER: u32 = 0x0030_a3a0;

/// The application is at `gp - 0x848`; its `+0x84` is the `GameModule` (`race::GameModule`), whose
/// `nash` (`+0x20`) is the octree.
const WORLD: u32 = 0x848;
const WORLD_SYSTEMS: u32 = 0x84;
/// The level margins (`.lit4` words) are `gp - 0x7f90 + 4 * level`.
const MARGINS: u32 = 0x7f90;
/// The half-extent quad of a focus box (`D_004A61E0`).
const BOX_EXTENT: u32 = 0x004a_61e0;

/// An octree level root: level, x, y, z, node.
const LEVELS: u32 = 8;
#[cfg(test)]
const LEVEL_SIZE: u32 = 0x14;
#[cfg(test)]
const LEVEL_NODE: u32 = 0x10;

const MAX_BOXES: usize = 6;
const MAX_OBJS: usize = 512;

/// An object: its focus flags (`0x100` in focus, `0x200` the phase mark) and its sort key.
const OBJ_FLAGS: u32 = 0x8;
const OBJ_KEY: u32 = 0x78;
const IN_FOCUS: u32 = 0x100;
const PHASE_MARK: u32 = 0x200;

/// The rescan interval in 60 Hz frames: three rescans a second at any tick rate.
const RESCAN_FRAMES: u32 = 20;
/// A box that moved this far (2000.0) since the last rescan forces one.
const RESCAN_DISTANCE: FpuF32 = FpuF32(0x44fa_0000);
/// Roots below this level collect their whole subtree; from it up their children are visited.
const LEAF_LEVEL: i32 = 14;
/// A root at this level (read after its collector ran) is not descended.
const STOP_LEVEL: i32 = 11;

/// The children visited after a matching root, in the original's order: (axis of the key,
/// step applied before the visit, child slot). The first child (slot 0) is visited with the
/// unmodified doubled key; the steps accumulate.
const CHILD_STEPS: [(usize, i32, u32); 7] = [
    (0, 1, 0x10),
    (1, 1, 0x18),
    (0, -1, 0x8),
    (2, 1, 0xc),
    (0, 1, 0x1c),
    (1, -1, 0x14),
    (0, -1, 0x4),
];

const NO_ARGS: [u32; 0] = [];
const NO_BOX: NativeFocusBox = NativeFocusBox {
    min: [0; 4],
    max: [0; 4],
};

/// The addresses `FocusMan_Update` reads that depend on `gp` (or are fixed).
#[derive(Clone, Copy, Debug)]
pub struct Env {
    /// `gp - 0x848`: the `World*`.
    pub world_slot: u32,
    /// `gp + 0xce8`: the script manager pointer.
    pub script_man: u32,
    /// `gp - 0x6e1c`: the growth constant of the octree walks.
    pub grow_at: u32,
    /// `gp - 0x7f90`: the margin of level 0 (the others follow, a word each).
    pub margins: u32,
    /// The half-extent quad.
    pub extent: u32,
}

impl Env {
    pub fn for_gp(gp: u32) -> Env {
        Env {
            world_slot: gp.wrapping_sub(WORLD),
            script_man: script_man_slot(gp),
            grow_at: grow_slot(gp),
            margins: gp.wrapping_sub(MARGINS),
            extent: BOX_EXTENT,
        }
    }
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

/// `FocusMan::num_boxes`.
fn num_boxes(c: &mut Cpu, this: u32) -> i32 {
    read_focus_man(c, this, |x| x.num_boxes)
}

/// `FocusMan::last_update_tick`, as the word the old code read.
fn rescan_stamp(c: &mut Cpu, this: u32) -> u32 {
    read_focus_man(c, this, |x| x.last_update_tick as u32)
}

/// `FocusMan::is_even` (the phase), as the word the old code read.
fn phase_word(c: &mut Cpu, this: u32) -> u32 {
    read_focus_man(c, this, |x| x.is_even as u32)
}

type V4 = [VuF32; 4];

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A box's position quad, through the box's own pointer (which may lie in a typed object).
fn rdq_at(c: &mut Cpu, a: u32) -> V4 {
    c.peek_span(a, 16, |c| rdq(c, a))
}

fn lanes_to_f32(q: V4) -> [f32; 4] {
    q.map(|l| f32::from_bits(l.0))
}

fn f32_to_lanes(q: [f32; 4]) -> V4 {
    q.map(|f| VuF32(f.to_bits()))
}

/// Stop the machine with a diagnostic; the caller returns the unwind.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    (c.hooks.fatal)(c, FOCUS_MAN_UPDATE, msg);
    Unwound
}

fn too_many_boxes(c: &mut Cpu, n: i32) -> Unwound {
    halt(
        c,
        &format!("FocusMan_Update: {n} boxes, at most {MAX_BOXES}"),
    )
}

/// The boxes of an update: the number measured, their extents, and whether one moved far.
struct Scan {
    n: usize,
    boxes: [NativeFocusBox; MAX_BOXES],
    moved: bool,
}

/// `void FocusMan_Update(FocusMan* self)`, the whole update (see the module comment).
pub fn focus_man_update(c: &mut Cpu, env: &Env, this: u32) -> R<()> {
    let scan = box_extents(c, env, this)?;
    if !rescan_due(c, this, scan.moved)? {
        return Ok(());
    }
    // The count is read again: the frame counter call could have rewritten it.
    let n = num_boxes(c, this);
    if n == 0 {
        return update_focus_set(c, env, this, &[]);
    }
    if n < 0 || n as usize > scan.n {
        let msg = format!(
            "FocusMan_Update: box count {n} after the frame counter call, {} boxes measured",
            scan.n
        );
        return Err(halt(c, &msg));
    }
    let mut walk = Walk {
        env,
        boxes: &scan.boxes[..n as usize],
        list: Vec::new(),
    };
    walk.octree(c)?;
    update_focus_set(c, env, this, &walk.list)
}

/// Each box's min and max (`position -/+ extent`, all four lanes) and whether its distance from
/// the last rescan's position (the VU0 length: the four squares added in the order x+y, +z, +w,
/// then the square root) is at least [`RESCAN_DISTANCE`].
fn box_extents(c: &mut Cpu, env: &Env, this: u32) -> R<Scan> {
    let mut scan = Scan {
        n: 0,
        boxes: [NO_BOX; MAX_BOXES],
        moved: false,
    };
    let n = num_boxes(c, this);
    if n <= 0 {
        return Ok(scan);
    }
    if n as usize > MAX_BOXES {
        return Err(too_many_boxes(c, n));
    }
    let extent = rdq(c, env.extent);
    for i in 0..n as usize {
        let (pos_at, last) =
            read_focus_man(c, this, |x| (x.boxes[i].box_, x.boxes[i].last_update_pos));
        let pos = rdq_at(c, pos_at);
        let last = f32_to_lanes(last);
        scan.boxes[i] = NativeFocusBox {
            min: [0, 1, 2, 3].map(|k| (pos[k] - extent[k]).0),
            max: [0, 1, 2, 3].map(|k| (pos[k] + extent[k]).0),
        };
        let square = [0, 1, 2, 3].map(|k| {
            let d = last[k] - pos[k];
            d * d
        });
        let sum = square[0] + square[1];
        let sum = VuF32::madd(sum, VuF32::ONE, square[2]);
        let sum = VuF32::madd(sum, VuF32::ONE, square[3]);
        scan.moved |= RESCAN_DISTANCE.le(FpuF32(VuF32::sqrt(sum).0));
    }
    scan.n = n as usize;
    Ok(scan)
}

/// Whether to rescan now: a box moved far, the stamp is negative (reset), or the frame counter
/// is at least [`RESCAN_FRAMES`] 60 Hz frames past it (the counter counts ticks: exact at 60).
fn rescan_due(c: &mut Cpu, this: u32, moved: bool) -> R<bool> {
    if moved {
        return Ok(true);
    }
    let stamp = rescan_stamp(c, this);
    if (stamp as i32) < 0 {
        return Ok(true);
    }
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    let stamp = rescan_stamp(c, this);
    let age = now.wrapping_sub(stamp) as i32 as i64;
    let interval = tick::ticks_from_frames60(c, RESCAN_FRAMES) as i64;
    Ok(age >= interval)
}

/// The walk of the eight level roots over the scan's boxes, collecting into `list`.
struct Walk<'a> {
    env: &'a Env,
    boxes: &'a [NativeFocusBox],
    list: Vec<u32>,
}

impl Walk<'_> {
    /// The octree is read once; each level's root node when its turn comes (a callback of an
    /// earlier level may have rewritten it); an empty level is skipped.
    fn octree(&mut self, c: &mut Cpu) -> R<()> {
        let world = rd32(c, self.env.world_slot);
        let systems = rd32(c, at(world, WORLD_SYSTEMS));
        let octree = c.read_object::<GameModule, _>(systems, |g| g.nash);
        for level in 0..LEVELS {
            let node = read_hash(c, octree, |h| h.roots[level as usize].cell);
            if node != 0 {
                self.level(c, level, octree, node)?;
            }
        }
        Ok(())
    }

    /// The first box that overlaps the root's cell picks the root; later boxes are not tried.
    fn level(&mut self, c: &mut Cpu, index: u32, octree: u32, node: u32) -> R<()> {
        let margin_at = at(self.env.margins, 4 * index);
        for bx in self.boxes {
            let margin = FpuF32(rd32(c, margin_at));
            let (level, cell) = read_hash(c, octree, |h| {
                let root = &h.roots[index as usize];
                (root.level, root.xyz)
            });
            if overlaps(margin, level, cell, bx) {
                return self.root(c, octree, index, node, level);
            }
        }
        Ok(())
    }

    /// A matching root: its objects (all descendants below level 14), else its eight children
    /// with the doubled key one level down (none at level 11).
    fn root(&mut self, c: &mut Cpu, octree: u32, index: u32, node: u32, level: i32) -> R<()> {
        let subtree = level < LEAF_LEVEL;
        collect_node_objects_native(c, self.env.script_man, &mut self.list, node, subtree)?;
        self.check(c)?;
        if subtree {
            return Ok(());
        }
        let (level_now, xyz) = read_hash(c, octree, |h| {
            let root = &h.roots[index as usize];
            (root.level, root.xyz)
        });
        if level_now == STOP_LEVEL {
            return Ok(());
        }
        let mut key = NativeFocusKey {
            level: level_now.wrapping_sub(1),
            xyz: xyz.map(|k| k.wrapping_shl(1)),
        };
        let kid = read_cell(c, node, |n| n.children[0]);
        self.kid(c, kid, key)?;
        for (axis, step, slot) in CHILD_STEPS {
            key.xyz[axis] = key.xyz[axis].wrapping_add(step);
            let kid = read_cell(c, node, |n| n.children[(slot / 4) as usize]);
            self.kid(c, kid, key)?;
        }
        Ok(())
    }

    fn kid(&mut self, c: &mut Cpu, kid: u32, key: NativeFocusKey) -> R<()> {
        if kid == 0 {
            return Ok(());
        }
        collect_octree_node_native(
            c,
            self.env.script_man,
            self.env.grow_at,
            self.boxes,
            &mut self.list,
            kid,
            key,
        )?;
        self.check(c)
    }

    fn check(&self, c: &mut Cpu) -> R<()> {
        if self.list.len() > MAX_OBJS {
            let msg = format!(
                "FocusMan_Update: {} objects collected, at most {MAX_OBJS}",
                self.list.len()
            );
            return Err(halt(c, &msg));
        }
        Ok(())
    }
}

/// Whether the root's cell `[(k - m) 2^level, (k + 1 + m) 2^level]` (k = x, y, z; m the level's
/// margin) overlaps the box: the lower edge at most the box's max, the upper at least its min,
/// each axis in turn, in the original's FPU operations (`2^level` from the exponent bits).
fn overlaps(margin: FpuF32, level: i32, cell: [i32; 3], bx: &NativeFocusBox) -> bool {
    let scale = FpuF32((level as u32).wrapping_add(0x7f) << 23);
    (0..3).all(|a| ((FpuF32::from_i32(cell[a]) - margin) * scale).le(FpuF32(bx.max[a])))
        && (0..3).all(|a| {
            FpuF32(bx.min[a]).le((FpuF32::from_i32(cell[a].wrapping_add(1)) + margin) * scale)
        })
}

/// After a walk: stamp the rescan, remember the box positions, flip the phase, split the
/// collected list and the old focus set into the objects that entered and left, store the new
/// set, and report the departures, then the arrivals, to the script manager (each sorted).
fn update_focus_set(c: &mut Cpu, env: &Env, this: u32, list: &[u32]) -> R<()> {
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    let boxes = num_boxes(c, this);
    with_focus_man(c, this, |x| x.last_update_tick = now as i32);
    if boxes > 0 {
        if boxes as usize > MAX_BOXES {
            return Err(too_many_boxes(c, boxes));
        }
        for i in 0..boxes as usize {
            let pos = read_focus_man(c, this, |x| x.boxes[i].box_);
            let q = lanes_to_f32(rdq_at(c, pos));
            with_focus_man(c, this, |x| x.boxes[i].last_update_pos = q);
        }
    }

    let flipped = phase_word(c, this) ^ 1;
    with_focus_man(c, this, |x| x.is_even = flipped as i32);
    // The collected objects not yet in focus have entered; every one gets this phase's mark.
    let mut entered = Vec::new();
    for &obj in list {
        let flags_at = at(obj, OBJ_FLAGS);
        let flags = rd32(c, flags_at);
        if flags & IN_FOCUS == 0 {
            entered.push(obj);
            wr32(c, flags_at, flags | IN_FOCUS);
        }
        let phase = phase_word(c, this);
        let flags = rd32(c, flags_at);
        let flags = if phase != 0 {
            flags & !PHASE_MARK
        } else {
            flags | PHASE_MARK
        };
        wr32(c, flags_at, flags);
    }

    // The old set's objects without this phase's mark have left (an object twice in the set
    // leaves twice). The set's count is read again after every object, as the original did.
    let mut left = Vec::new();
    let mut count = set_count(c, this)?;
    let mut i = 0i32;
    while i < count {
        // `set_count` bounded `count` by the capacity, so `i` is inside the array.
        let obj = read_focus_man(c, this, |x| x.focus_instances[i as usize]);
        let phase = phase_word(c, this);
        let flags_at = at(obj, OBJ_FLAGS);
        let flags = rd32(c, flags_at);
        let mark = (((flags as i32) >> 9) ^ 1) & 1;
        if mark as i64 != phase as i32 as i64 {
            left.push(obj);
            let flags = rd32(c, flags_at);
            wr32(c, flags_at, flags & !IN_FOCUS);
        }
        i += 1;
        count = set_count(c, this)?;
    }

    // The collected list was bounded by the capacity (`Walk::check`).
    with_focus_man(c, this, |x| {
        x.num_focus_instances = list.len() as i32;
        x.focus_instances[..list.len()].copy_from_slice(list);
    });

    notify(c, env, &left, FOCUS_LEAVE)?;
    notify(c, env, &entered, FOCUS_ENTER)
}

/// The focus set's count, which the manager's capacity bounds.
fn set_count(c: &mut Cpu, this: u32) -> R<i32> {
    let count = read_focus_man(c, this, |x| x.num_focus_instances);
    if count > MAX_OBJS as i32 {
        let msg = format!("FocusMan_Update: focus set of {count} objects, at most {MAX_OBJS}");
        return Err(halt(c, &msg));
    }
    Ok(count)
}

/// `report(script_man, obj)` for each object in ascending key order, the manager read again
/// before every call (a callback can replace it).
fn notify(c: &mut Cpu, env: &Env, objs: &[u32], report: u32) -> R<()> {
    if objs.is_empty() {
        return Ok(());
    }
    for obj in sorted_by_key(c, objs) {
        let man = rd32(c, env.script_man);
        gcall(c, report, [man, obj])?;
    }
    Ok(())
}

/// `ObjPtrArray_Sort`: the objects by the unsigned key at `+0x78` (read once each). Its merge
/// sort takes the first half's element only when its key is strictly smaller, so equal keys come
/// out in reverse input order: ascending key, then descending input index.
fn sorted_by_key(c: &mut Cpu, objs: &[u32]) -> Vec<u32> {
    let mut keyed: Vec<(u32, usize, u32)> = objs
        .iter()
        .enumerate()
        .map(|(i, &obj)| (rd32(c, at(obj, OBJ_KEY)), i, obj))
        .collect();
    keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    keyed.into_iter().map(|(_, _, obj)| obj).collect()
}

/// The adapter: `a0` the manager; `gp` the game's (the world, script manager, margins and growth
/// constant are `gp`-relative).
fn a_focus_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let env = Env::for_gp(c.g[GP][0] as u32);
    let this = arg(c, 0);
    if focus_man_update(c, &env, this).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(FOCUS_MAN_UPDATE, a_focus_man_update, "FocusMan_Update")];

#[cfg(test)]
mod tests {
    // The game module's guest layout the fixture writes (the code reads `race::GameModule`).
    const SYSTEMS_OCTREE: u32 = 0x20;
    /// The manager's guest layout the fixtures write (the code reads `race::FocusMan`).
    const BOX_COUNT: u32 = 0x0;
    const BOX_STRIDE: u32 = 0x20;
    const BOX_POS: u32 = 0x10;
    const BOX_LAST: u32 = 0x20;
    const RESCAN_STAMP: u32 = 0xd0;
    const PHASE: u32 = 0xd4;
    const OBJ_COUNT: u32 = 0xd8;
    const OBJS: u32 = 0xdc;
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, RA as TEST_RA, Rng, SP as STACK_TOP, fresh};
    use ssx3_ee_rt::cpu::sx;
    use std::cell::RefCell;

    /// This module's gate word and magic: its fakes run only on machines that set them.
    const GATE_WORD: u32 = DATA + 0x2700;
    const MAGIC: u32 = 0x0f0c_a5e1;
    /// The `fatal` hook records the address it was called with here.
    const HALTED: u32 = DATA + 0x2708;
    /// The objects' tags (the octree root group they hang under) the query saw, as bits.
    const ROOTS_SEEN: u32 = DATA + 0x270c;
    /// The call log (the fakes write it, so the RAM comparison checks order and arguments): the
    /// count, then 16 bytes per call, `[kind, a, b]`.
    const LOGN: u32 = DATA + 0x2710;
    const LOG: u32 = DATA + 0x3_0000;
    /// The frame counter fake: calls made, per call (first, later) the answer, whether it
    /// unwinds, and one write it performs (`address, value`).
    const FC_N: u32 = DATA + 0x2714;
    const FC_VAL: u32 = DATA + 0x2720;
    const FC_UNWIND: u32 = DATA + 0x2730;
    const FC_MUT: u32 = DATA + 0x2740;

    const K_QUERY: u32 = 1;
    const K_ENTER: u32 = 2;
    const K_LEAVE: u32 = 3;
    const K_FC: u32 = 4;
    /// What a fake's `pc` is when it unwinds the update (the call chain is abandoned).
    const UNWIND_QUERY: u32 = 0xdead_0001;
    const UNWIND_ENTER: u32 = 0xdead_0002;
    const UNWIND_LEAVE: u32 = 0xdead_0003;
    const UNWIND_FC: u32 = 0xdead_0004;

    const MAN: u32 = DATA + 0x1000;
    const POSQ: u32 = DATA + 0x2000;
    const WORLD_OBJ: u32 = DATA + 0x2100;
    const SYSTEMS: u32 = DATA + 0x2200;
    const OCTREE: u32 = DATA + 0x2300;
    /// 24 nodes of 0x40 bytes (eight kid slots, the object chain head at `+0x20`): node `j` is
    /// in group `j / 3`, group `l` hangs under the root of level `l`.
    const NODES: u32 = DATA + 0x2_3000;
    const NODE_COUNT: u32 = 24;
    const NODE_CHAIN: u32 = 0x20;
    /// The objects: 48 under the tree (two per node), 16 more, then room for the long chains.
    const OBJECTS: u32 = DATA + 0x5_0000;
    const OBJ_SIZE: u32 = 0xb0;
    const POOL: u32 = 64;
    const TREE_OBJS: u32 = 48;
    /// Object fields the fakes read (`+0` is the chain link, `+8` the flags, `+0x78` the key).
    const O_ANS: u32 = 0x80;
    const O_QMUT: u32 = 0x88;
    const O_QUNWIND: u32 = 0x90;
    const O_NMUT: u32 = 0x98;
    const O_NUNWIND: u32 = 0xa0;
    const O_TAG: u32 = 0xa8;
    /// A second `gp` (the old body reads whatever `gp` holds).
    const ALT_GP: u32 = DATA + 0x18_7000;

    const SEEDS: u32 = 500;

    fn node(i: u32) -> u32 {
        NODES + 0x40 * i
    }

    fn obj(i: u32) -> u32 {
        OBJECTS + OBJ_SIZE * i
    }

    fn bits(x: f32) -> u32 {
        x.to_bits()
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn put_quad(c: &mut Cpu, at: u32, q: [u32; 4]) {
        for (k, w) in q.iter().enumerate() {
            wr32(c, at + 4 * k as u32, *w);
        }
    }

    thread_local! {
        /// The message of the last `fatal` call of this test.
        static HALT_MSG: RefCell<String> = const { RefCell::new(String::new()) };
    }

    fn test_fatal(c: &mut Cpu, pc: u32, msg: &str) {
        c.bus.write32(HALTED, pc);
        HALT_MSG.with(|m| *m.borrow_mut() = msg.to_string());
    }

    fn halt_msg() -> String {
        HALT_MSG.with(|m| m.borrow().clone())
    }

    fn log(c: &mut Cpu, kind: u32, a: u32, b: u32) {
        let n = c.bus.read32(LOGN);
        c.bus.write32(LOGN, n.wrapping_add(1));
        let at = LOG + 0x10 * (n % 0x400);
        c.bus.write32(at, kind);
        c.bus.write32(at + 4, a);
        c.bus.write32(at + 8, b);
    }

    /// One write a callback performs: `(address, value)` at `at`, nothing when the address is 0.
    fn mutate_at(c: &mut Cpu, at: u32) {
        let target = c.bus.read32(at);
        if target != 0 {
            let v = c.bus.read32(at + 4);
            c.bus.write32(target, v);
        }
    }

    fn finish(c: &mut Cpu, unwinds: bool, pc: u32) {
        c.pc = if unwinds { pc } else { c.g[RA][0] as u32 };
    }

    /// `IsScriptedInstance(man, obj)`: logs, notes the object's root group, performs the object's
    /// write, answers its `v0` (high:low), and unwinds when the object says so.
    fn fake_query(c: &mut Cpu) {
        if c.bus.read32(GATE_WORD) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s10::f_0030a310__generated,
            );
        }
        let (man, o) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        log(c, K_QUERY, man, o);
        let tag = c.bus.read32(o + O_TAG);
        let seen = c.bus.read32(ROOTS_SEEN);
        c.bus.write32(ROOTS_SEEN, seen | 1u32.wrapping_shl(tag));
        mutate_at(c, o + O_QMUT);
        let lo = c.bus.read32(o + O_ANS);
        let hi = c.bus.read32(o + O_ANS + 4);
        c.g[V0][0] = (hi as u64) << 32 | lo as u64;
        let unwinds = c.bus.read32(o + O_QUNWIND) != 0;
        finish(c, unwinds, UNWIND_QUERY);
    }

    fn fake_notify(c: &mut Cpu, kind: u32, unwind: u32) {
        let (man, o) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        log(c, kind, man, o);
        mutate_at(c, o + O_NMUT);
        let unwinds = c.bus.read32(o + O_NUNWIND) != 0;
        finish(c, unwinds, unwind);
    }

    fn fake_enter(c: &mut Cpu) {
        if c.bus.read32(GATE_WORD) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_enter),
                ssx3_ee::s10::f_0030a3a0__generated,
            );
        }
        fake_notify(c, K_ENTER, UNWIND_ENTER);
    }

    fn fake_leave(c: &mut Cpu) {
        if c.bus.read32(GATE_WORD) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_leave),
                ssx3_ee::s10::f_0030a460__generated,
            );
        }
        fake_notify(c, K_LEAVE, UNWIND_LEAVE);
    }

    /// The frame counter: the first call and the later ones have their own answer, write and
    /// unwind.
    fn fake_fc(c: &mut Cpu) {
        if c.bus.read32(GATE_WORD) != MAGIC {
            return fall_back(c, prev_cell(fake_fc), ssx3_ee::s00::f_001298c8__generated);
        }
        let n = c.bus.read32(FC_N);
        c.bus.write32(FC_N, n.wrapping_add(1));
        let k = n.min(1);
        let v = c.bus.read32(FC_VAL + 4 * k);
        log(c, K_FC, v, n);
        mutate_at(c, FC_MUT + 8 * k);
        c.g[V0][0] = sx(v);
        let unwinds = c.bus.read32(FC_UNWIND + 4 * k) != 0;
        finish(c, unwinds, UNWIND_FC);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A310),
            fake_query,
            prev_cell(fake_query),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A3A0),
            fake_enter,
            prev_cell(fake_enter),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A460),
            fake_leave,
            prev_cell(fake_leave),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_001298C8),
            fake_fc,
            prev_cell(fake_fc),
        );
        c.bus.write32(GATE_WORD, MAGIC);
    }

    /// The old body runs for real, with its nested entries (the two collectors, the sort, the
    /// copy: the typed side has none, they are Rust values) and its own entry not compared; the
    /// callbacks, which both sides make, are in the RAM log.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            FOCUS_MAN_UPDATE | 0x0010_1a28 | 0x0014_4368 | 0x0013_fad8 | 0x0013_f8f8
            | 0x003e_6574 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// A answer of the query: not scripted (zero), or scripted through the low word, the high
    /// word only, or all bits.
    fn answer(r: &mut Rng) -> (u32, u32) {
        match r.next_u32() % 8 {
            0..=2 => (0, 0),
            3 | 4 => (1, 0),
            5 => (0, 1),
            6 => (u32::MAX, u32::MAX),
            _ => (0x8000_0000, 0),
        }
    }

    /// The simplest machine: scrambled registers (another `gp` on some seeds), the fakes, one
    /// root group per level (all roots empty), no boxes, a negative stamp (a rescan), the
    /// world chain, the margins, the growth constant and the extent, the 48 tree objects
    /// (scripted, tag = root group) on the nodes' chains (0, 1, 1, 2, 2, 2 objects per node).
    fn plain(c: &mut Cpu, seed: u32) -> (Rng, u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x6a11, 0);
        arm(c);
        c.pc = FOCUS_MAN_UPDATE;
        c.hooks.fatal = test_fatal;
        c.g[RA][0] = sx(TEST_RA);
        c.g[A0][0] = sx(MAN);
        let gp = if seed % 5 == 4 { ALT_GP } else { GAME_GP };
        c.g[GP][0] = sx(gp);
        let env = Env::for_gp(gp);
        for a in [HALTED, ROOTS_SEEN, LOGN, FC_N] {
            wr32(c, a, 0);
        }
        for k in 0..2 {
            wr32(c, FC_VAL + 4 * k, 0);
            wr32(c, FC_UNWIND + 4 * k, 0);
            wr32(c, FC_MUT + 8 * k, 0);
            wr32(c, FC_MUT + 8 * k + 4, 0);
        }
        HALT_MSG.with(|m| m.borrow_mut().clear());

        for i in 0..0x8e0 / 4 {
            wr32(c, MAN + 4 * i, 0);
        }
        for i in 0..NODE_COUNT * 0x10 {
            wr32(c, NODES + 4 * i, 0);
        }
        for i in 0..POOL * OBJ_SIZE / 4 {
            wr32(c, OBJECTS + 4 * i, 0);
        }
        wr32(c, MAN + RESCAN_STAMP, u32::MAX);
        for i in 0..MAX_BOXES as u32 {
            wr32(c, MAN + BOX_POS + BOX_STRIDE * i, POSQ + 0x20 * i);
            put_quad(c, POSQ + 0x20 * i, [0; 4]);
            put_quad(c, MAN + BOX_LAST + BOX_STRIDE * i, [0; 4]);
        }

        wr32(c, env.world_slot, WORLD_OBJ);
        wr32(c, WORLD_OBJ + WORLD_SYSTEMS, SYSTEMS);
        wr32(c, SYSTEMS + SYSTEMS_OCTREE, OCTREE);
        let man = r.next_u32() | 0x100;
        wr32(c, env.script_man, man);
        wr32(c, env.grow_at, 0x3e4c_cccd);
        for l in 0..LEVELS {
            wr32(c, env.margins + 4 * l, bits(0.25));
            wr32(c, OCTREE + LEVEL_SIZE * l, 12);
            for k in 1..5 {
                wr32(c, OCTREE + LEVEL_SIZE * l + 4 * k, 0);
            }
        }
        put_quad(c, env.extent, [bits(100.0); 4]);

        for i in 0..POOL {
            let tag = if i < TREE_OBJS { i / 6 } else { 8 };
            wr32(c, obj(i) + O_TAG, tag);
            wr32(c, obj(i) + O_ANS, 1);
        }
        for j in 0..NODE_COUNT {
            let len = [0, 1, 1, 2, 2, 2][j as usize % 6];
            if len >= 1 {
                wr32(c, node(j) + NODE_CHAIN, obj(2 * j));
            }
            if len == 2 {
                wr32(c, obj(2 * j), obj(2 * j + 1));
            }
        }
        (r, gp)
    }

    /// `n` scripted objects (keys ascending from 0) hung on `at`'s chain, from object `first`.
    fn chain(c: &mut Cpu, at: u32, first: u32, n: u32) {
        wr32(c, at + NODE_CHAIN, if n == 0 { 0 } else { obj(first) });
        for i in 0..n {
            let o = obj(first + i);
            wr32(c, o, if i + 1 < n { obj(first + i + 1) } else { 0 });
            wr32(c, o + OBJ_KEY, i);
            wr32(c, o + O_ANS, 1);
            wr32(c, o + O_TAG, 8);
        }
    }

    fn set_boxes(c: &mut Cpu, centres: &[[f32; 3]]) {
        wr32(c, MAN + BOX_COUNT, centres.len() as u32);
        for (i, p) in centres.iter().enumerate() {
            let q = [bits(p[0]), bits(p[1]), bits(p[2]), 0];
            put_quad(c, POSQ + 0x20 * i as u32, q);
            put_quad(c, MAN + BOX_LAST + BOX_STRIDE * i as u32, q);
        }
    }

    fn set_root(c: &mut Cpu, l: u32, level: i32, cell: [i32; 3], at: u32) {
        let desc = OCTREE + LEVEL_SIZE * l;
        wr32(c, desc, level as u32);
        for (k, v) in cell.iter().enumerate() {
            wr32(c, desc + 4 + 4 * k as u32, *v as u32);
        }
        wr32(c, desc + LEVEL_NODE, at);
    }

    // --- The random machines. -----------------------------------------------------------------

    fn margin_bits(r: &mut Rng) -> u32 {
        match r.next_u32() % 16 {
            0..=11 => bits(0.25),
            12 => 0,
            13 => bits(1.0 / 1024.0),
            14 => bits(0.5),
            _ => r.next_u32(),
        }
    }

    /// A write a callback can make (the callbacks of the real thing can change anything the
    /// walk reads again): a root's level, cell or node, a child slot (forward only: no cycles),
    /// the box count (at most `max_count`: the rescan's boxes were measured before), the phase,
    /// the focus set's count, an object's flags or key, the set's items, the script manager, a
    /// margin, the growth word, a box position, and (before the rescan only) the stamp.
    fn mutation(r: &mut Rng, env: &Env, max_count: u32, allow_stamp: bool) -> (u32, u32) {
        let desc = OCTREE + LEVEL_SIZE * (r.next_u32() % LEVELS);
        let kinds = if allow_stamp { 15 } else { 14 };
        match r.next_u32() % kinds {
            0 => (
                desc,
                pick(r, &[10u32, 11, 12, 13, 14, 15, 16, 0, 0xffff_fffd]),
            ),
            1 => (
                desc + 4 + 4 * (r.next_u32() % 3),
                (r.next_u32() % 5).wrapping_sub(2),
            ),
            2 => {
                let to = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    node(3 * (r.next_u32() % LEVELS))
                };
                (desc + LEVEL_NODE, to)
            }
            3 => {
                let j = r.next_u32() % NODE_COUNT;
                let end = 3 * (j / 3) + 3;
                let to = if j + 1 < end && r.next_u32() % 4 != 0 {
                    node(j + 1 + r.next_u32() % (end - j - 1))
                } else {
                    0
                };
                (node(j) + 4 * (r.next_u32() % 8), to)
            }
            4 => (MAN + BOX_COUNT, r.next_u32() % (max_count + 1)),
            5 => (
                MAN + PHASE,
                pick(r, &[0u32, 1, 2, 0x8000_0000, 0xffff_ffff]),
            ),
            6 => (MAN + OBJ_COUNT, r.next_u32() % 17),
            7 => (
                obj(r.next_u32() % POOL) + OBJ_FLAGS,
                pick(r, &[0u32, IN_FOCUS, PHASE_MARK, 0x300]),
            ),
            8 => (env.script_man, r.next_u32() | 0x100),
            9 => (env.margins + 4 * (r.next_u32() % LEVELS), margin_bits(r)),
            10 => (env.grow_at, pick(r, &[0x3e4c_cccd, 0, bits(1.0)])),
            11 => (obj(r.next_u32() % POOL) + OBJ_KEY, r.next_u32() % 5),
            12 => (
                MAN + OBJS + 4 * (r.next_u32() % 16),
                obj(r.next_u32() % POOL),
            ),
            13 => (
                POSQ + 0x20 * (r.next_u32() % 6) + 4 * (r.next_u32() % 4),
                r.f32(500.0),
            ),
            _ => (MAN + RESCAN_STAMP, r.next_u32()),
        }
    }

    /// A box position: mostly in the middle of one root cell (the roots then overlap), at the
    /// edge of one (a float step either side), at the origin, far away, or (rarely) random bits.
    fn box_pos(r: &mut Rng, roots: &[(i32, [i32; 3]); 8], margin: f32, ext: f32) -> [u32; 4] {
        let (level, cell) = roots[r.next_u32() as usize % 8];
        let sane = (0..=40).contains(&level);
        let scale = if sane { 2f32.powi(level) } else { 1.0 };
        let mode = r.next_u32() % 10;
        let mut pos = [0u32; 4];
        for a in 0..3 {
            let k = cell[a] as f32;
            pos[a] = match mode {
                0..=4 if sane => bits((k + 0.5) * scale),
                5 | 6 if sane => {
                    let edge = if mode == 5 {
                        (k - margin) * scale - ext
                    } else {
                        (k + 1.0 + margin) * scale + ext
                    };
                    bits(edge).wrapping_add(r.next_u32() % 3).wrapping_sub(1)
                }
                8 => 0x7e00_0000,
                9 if r.next_u32() % 4 == 0 => r.next_u32(),
                _ => 0,
            };
        }
        pos[3] = if r.next_u32() % 2 == 0 { 0 } else { bits(1.0) };
        pos
    }

    /// The last rescan's position: the position moved by nothing, a little, or about 2000.0
    /// (below it, at it, above it, in the `w` lane too).
    fn box_last(r: &mut Rng, pos: [u32; 4]) -> [u32; 4] {
        let d: [f32; 4] = match r.next_u32() % 16 {
            0..=6 => [0.0; 4],
            7..=12 => [
                f32::from_bits(r.f32(10.0)),
                f32::from_bits(r.f32(10.0)),
                f32::from_bits(r.f32(10.0)),
                0.0,
            ],
            13 => [2000.0, 0.0, 0.0, 0.0],
            14 => {
                if r.next_u32() % 2 == 0 {
                    [0.0, 1999.0, 0.0, 0.0]
                } else {
                    [1100.0, 1100.0, 1100.0, 0.0]
                }
            }
            _ => match r.next_u32() % 4 {
                0 => [1200.0, 1200.0, 1200.0, 0.0],
                1 => [0.0, 0.0, 0.0, 2000.0],
                2 => [
                    f32::from_bits(r.next_u32()),
                    f32::from_bits(r.next_u32()),
                    f32::from_bits(r.next_u32()),
                    f32::from_bits(r.next_u32()),
                ],
                _ => [-2000.0, 0.0, 0.0, 0.0],
            },
        };
        [0, 1, 2, 3].map(|a| bits(f32::from_bits(pos[a]) + d[a]))
    }

    /// `plain` with everything varied: the box count, the stamp against the frame counter (every
    /// side of the 20-frame interval), the phase, the eight roots (level, cell, node or none),
    /// the nodes' kids, the objects' flags, keys and answers, the old focus set, the boxes and
    /// their movement, the extent and margins, and the writes and unwinds of the callbacks.
    fn random_setup(c: &mut Cpu, seed: u32) {
        let (mut r, gp) = plain(c, seed);
        let env = Env::for_gp(gp);

        let nboxes = r.next_u32() % 7;
        wr32(c, MAN + BOX_COUNT, nboxes);
        let fc0 = 1000 + r.next_u32() % 1000;
        wr32(c, FC_VAL, fc0);
        wr32(c, FC_VAL + 4, fc0 + r.next_u32() % 3);
        let stamp = match r.next_u32() % 9 {
            0 => u32::MAX,
            1 => fc0,
            2 => fc0 - 5,
            3 => fc0 - 19,
            4 => fc0 - 20,
            5 => fc0 - 700,
            6 => fc0 + 50,
            7 => r.next_u32() | 0x8000_0000,
            _ => r.next_u32(),
        };
        wr32(c, MAN + RESCAN_STAMP, stamp);
        let phase = match r.next_u32() % 16 {
            0 => 2,
            1 => 0x8000_0000,
            2 => r.next_u32(),
            3..=8 => 1,
            _ => 0,
        };
        wr32(c, MAN + PHASE, phase);

        let margin = margin_bits(&mut r);
        for l in 0..LEVELS {
            let m = if l == 0 { margin } else { margin_bits(&mut r) };
            wr32(c, env.margins + 4 * l, m);
        }
        let margin = f32::from_bits(margin);
        let margin = if margin.is_finite() { margin } else { 0.25 };
        let ext_bits = match r.next_u32() % 8 {
            0..=3 => bits(100.0),
            4 => 0,
            5 => bits(1.0),
            6 => r.next_u32(),
            _ => bits(50000.0),
        };
        let w = if r.next_u32() % 2 == 0 {
            ext_bits
        } else {
            r.next_u32()
        };
        put_quad(c, env.extent, [ext_bits, ext_bits, ext_bits, w]);
        let ext = f32::from_bits(ext_bits);
        let ext = if ext.is_finite() { ext } else { 100.0 };

        let all_null = r.next_u32() % 13 == 0;
        let mut roots = [(0i32, [0i32; 3]); 8];
        for l in 0..LEVELS {
            let level = if r.next_u32() % 8 == 0 {
                pick(&mut r, &[11i32, 0, -3, 30, 0x7f, 0x80])
            } else {
                pick(&mut r, &[10i32, 11, 12, 12, 13, 14, 14, 15, 15, 16])
            };
            let cell = if r.next_u32() % 2 == 0 {
                [
                    (r.next_u32() % 2) as i32 - 1,
                    (r.next_u32() % 2) as i32 - 1,
                    (r.next_u32() % 2) as i32 - 1,
                ]
            } else {
                [
                    (r.next_u32() % 7) as i32 - 3,
                    (r.next_u32() % 7) as i32 - 3,
                    (r.next_u32() % 7) as i32 - 3,
                ]
            };
            let at = if all_null || r.next_u32() % 6 == 0 {
                0
            } else {
                node(3 * l)
            };
            set_root(c, l, level, cell, at);
            roots[l as usize] = (level, cell);
        }
        for j in 0..NODE_COUNT {
            let end = 3 * (j / 3) + 3;
            let mut left = 2;
            for s in 0..8 {
                if left > 0 && j + 1 < end && r.next_u32() % 4 == 0 {
                    let kid = node(j + 1 + r.next_u32() % (end - j - 1));
                    wr32(c, node(j) + 4 * s, kid);
                    left -= 1;
                }
            }
        }

        let query_writes = r.next_u32() % 3 != 0;
        let query_unwinds = r.next_u32() % 3 == 1;
        let notify_unwinds = r.next_u32() % 4 == 2;
        for i in 0..POOL {
            let o = obj(i);
            let flags = match r.next_u32() % 8 {
                0..=4 => 0,
                5 => IN_FOCUS,
                6 => PHASE_MARK,
                _ => {
                    if r.next_u32() % 2 == 0 {
                        IN_FOCUS | PHASE_MARK
                    } else {
                        r.next_u32()
                    }
                }
            };
            wr32(c, o + OBJ_FLAGS, flags);
            let key = if r.next_u32() % 8 == 0 {
                0x8000_0000 | r.next_u32() % 4
            } else {
                r.next_u32() % 5
            };
            wr32(c, o + OBJ_KEY, key);
            let (lo, hi) = answer(&mut r);
            wr32(c, o + O_ANS, lo);
            wr32(c, o + O_ANS + 4, hi);
            if i < TREE_OBJS {
                if query_writes && r.next_u32() % 6 == 0 {
                    let (a, v) = mutation(&mut r, &env, 6, false);
                    wr32(c, o + O_QMUT, a);
                    wr32(c, o + O_QMUT + 4, v);
                }
                if query_unwinds && r.next_u32() % 24 == 0 {
                    wr32(c, o + O_QUNWIND, 1);
                }
            }
            if r.next_u32() % 8 == 0 {
                let (a, v) = mutation(&mut r, &env, 6, false);
                wr32(c, o + O_NMUT, a);
                wr32(c, o + O_NMUT + 4, v);
            }
            if notify_unwinds && r.next_u32() % 6 == 0 {
                wr32(c, o + O_NUNWIND, 1);
            }
        }

        // The old focus set: most of its objects marked as the old phase leaves them.
        let n_old = r.next_u32() % 13;
        wr32(c, MAN + OBJ_COUNT, n_old);
        for i in 0..16 {
            let o = obj(r.next_u32() % POOL);
            wr32(c, MAN + OBJS + 4 * i, o);
            if i < n_old && r.next_u32() % 4 != 0 {
                let mark = if phase == 0 { PHASE_MARK } else { 0 };
                wr32(c, o + OBJ_FLAGS, IN_FOCUS | mark);
            }
        }

        for i in 0..MAX_BOXES as u32 {
            let pos = box_pos(&mut r, &roots, margin, ext);
            let last = box_last(&mut r, pos);
            put_quad(c, POSQ + 0x20 * i, pos);
            put_quad(c, MAN + BOX_LAST + BOX_STRIDE * i, last);
        }

        let fc_unwinds = r.next_u32() % 7 == 3;
        for k in 0..2 {
            if r.next_u32() % 3 == 0 {
                let max = if k == 0 { nboxes } else { 6 };
                let (a, v) = mutation(&mut r, &env, max, k == 0);
                wr32(c, FC_MUT + 8 * k, a);
                wr32(c, FC_MUT + 8 * k + 4, v);
            }
            if fc_unwinds && r.next_u32() % 3 == 0 {
                wr32(c, FC_UNWIND + 4 * k, 1);
            }
        }
    }

    // --- What the random machines reached. ---------------------------------------------------

    #[derive(Default, Debug)]
    struct Tally {
        /// Runs that stopped at the frame counter (no rescan due), rescanned without asking the
        /// counter first (moved or reset), and asked it twice (due by the counter).
        skipped: u32,
        direct: u32,
        checked: u32,
        /// Runs that reached an arrival / a departure notification.
        entered: u32,
        left: u32,
        /// Runs the callbacks unwound, by callback.
        unwound: [u32; 5],
        /// The root groups whose objects were queried.
        roots: u32,
    }

    thread_local! {
        static TALLY: RefCell<Tally> = RefCell::new(Tally::default());
    }

    /// The typed update, and what the run reached.
    fn typed_tallied(c: &mut Cpu) {
        let stamp = rd32(c, MAN + RESCAN_STAMP);
        let phase = rd32(c, MAN + PHASE);
        a_focus_man_update(c);
        let done = c.pc == TEST_RA;
        let rescanned = rd32(c, MAN + RESCAN_STAMP) != stamp || rd32(c, MAN + PHASE) != phase;
        let asked = rd32(c, FC_N);
        let logged = rd32(c, LOGN).min(0x400);
        let (mut enters, mut leaves) = (0, 0);
        for i in 0..logged {
            match rd32(c, LOG + 0x10 * i) {
                K_ENTER => enters += 1,
                K_LEAVE => leaves += 1,
                _ => {}
            }
        }
        let roots = rd32(c, ROOTS_SEEN);
        let pc = c.pc;
        TALLY.with(|t| {
            let mut t = t.borrow_mut();
            t.roots |= roots;
            if done {
                match asked {
                    1 if rescanned => t.direct += 1,
                    1 => t.skipped += 1,
                    2 => t.checked += 1,
                    _ => {}
                }
                if enters > 0 {
                    t.entered += 1;
                }
                if leaves > 0 {
                    t.left += 1;
                }
            } else if pc >> 4 == 0x0dea_d000 && (1..=4).contains(&(pc & 0xf)) {
                t.unwound[(pc & 0xf) as usize] += 1;
            }
        });
    }

    /// Every branch of the update against the old body (with the real collectors, sort and
    /// copy): the rescan decision on each side of its limits, the eight roots, the overlap and
    /// child orders, the phase and flag changes, the arrivals and departures, and the live
    /// re-reads and unwinds of the callbacks.
    #[test]
    fn focus_man_update_boundary() {
        TALLY.with(|t| *t.borrow_mut() = Tally::default());
        fakes::boundary_mapped(
            ssx3_ee::s00::f_00101b60__generated,
            typed_tallied,
            SEEDS,
            &random_setup,
            map,
            &[STACK_TOP - 0x4000..STACK_TOP],
        );
        if crate::difftest::seed_count(SEEDS) == SEEDS {
            let t = TALLY.with(|t| std::mem::take(&mut *t.borrow_mut()));
            assert_eq!(t.roots & 0xff, 0xff, "{t:?}");
            assert!(t.unwound[1..].iter().all(|&n| n > 0), "{t:?}");
            assert!(
                t.skipped >= 5 && t.direct >= 5 && t.checked >= 5 && t.entered >= 5 && t.left >= 5,
                "{t:?}"
            );
        }
    }

    // --- Directed fixtures: the typed side alone for the asserts. -----------------------------

    /// The old body against the typed one on this fixture (calls, RAM), then the typed one alone
    /// for the asserts.
    fn directed(setup: &dyn Fn(&mut Cpu, u32)) -> Box<Cpu> {
        fakes::boundary_mapped(
            ssx3_ee::s00::f_00101b60__generated,
            a_focus_man_update,
            1,
            setup,
            map,
            &[STACK_TOP - 0x4000..STACK_TOP],
        );
        typed_only(setup)
    }

    fn typed_only(setup: &dyn Fn(&mut Cpu, u32)) -> Box<Cpu> {
        let mut c = fresh();
        setup(&mut *c, 0);
        a_focus_man_update(&mut *c);
        c
    }

    fn calls(c: &mut Cpu, kind: u32) -> Vec<(u32, u32)> {
        let n = rd32(c, LOGN).min(0x400);
        let mut out = Vec::new();
        for i in 0..n {
            let at = LOG + 0x10 * i;
            if rd32(c, at) == kind {
                out.push((rd32(c, at + 4), rd32(c, at + 8)));
            }
        }
        out
    }

    fn halted(c: &mut Cpu, needle: &str) {
        assert_ne!(rd32(c, HALTED), 0, "no halt");
        assert!(halt_msg().contains(needle), "{}", halt_msg());
    }

    /// A level-14 root whose object's query sets the root's level to 11: the level is read again
    /// after the collector, and 11 is not descended (its child's object is never queried).
    fn stop_setup(c: &mut Cpu, seed: u32) {
        plain(c, seed);
        set_boxes(c, &[[8192.0; 3]]);
        set_root(c, 0, 14, [0; 3], node(0));
        chain(c, node(0), 100, 1);
        wr32(c, obj(100) + O_QMUT, OCTREE);
        wr32(c, obj(100) + O_QMUT + 4, 11);
        wr32(c, node(0), node(1));
        chain(c, node(1), 101, 1);
    }

    #[test]
    fn root_level_is_read_again_after_its_collector() {
        let mut c = directed(&stop_setup);
        let man = rd32(&mut c, Env::for_gp(GAME_GP).script_man);
        assert_eq!(calls(&mut c, K_QUERY), [(man, obj(100))]);
        assert_eq!(rd32(&mut c, OCTREE), 11);
        assert_eq!(rd32(&mut c, MAN + OBJ_COUNT), 1);
    }

    /// The same root without the stop: the child is collected too.
    #[test]
    fn matching_root_descends_into_its_children() {
        let mut c = directed(&|c, seed| {
            stop_setup(c, seed);
            wr32(c, obj(100) + O_QMUT, 0);
        });
        let man = rd32(&mut c, Env::for_gp(GAME_GP).script_man);
        assert_eq!(calls(&mut c, K_QUERY), [(man, obj(100)), (man, obj(101))]);
        assert_eq!(rd32(&mut c, MAN + OBJ_COUNT), 2);
    }

    /// Two departures leave in key order, not set order; the first one replaces the script
    /// manager, which the second one's call sees.
    #[test]
    fn departures_are_sorted_and_read_the_manager_again() {
        let mut c = directed(&|c, seed| {
            let (_, gp) = plain(c, seed);
            let env = Env::for_gp(gp);
            wr32(c, env.script_man, 0x1111_0100);
            set_boxes(c, &[[0.0; 3]]);
            wr32(c, MAN + OBJ_COUNT, 2);
            wr32(c, MAN + OBJS, obj(10));
            wr32(c, MAN + OBJS + 4, obj(11));
            for (i, key) in [(10, 5), (11, 3)] {
                wr32(c, obj(i) + OBJ_FLAGS, 0x300);
                wr32(c, obj(i) + OBJ_KEY, key);
            }
            wr32(c, obj(11) + O_NMUT, env.script_man);
            wr32(c, obj(11) + O_NMUT + 4, 0x7777_0100);
        });
        assert_eq!(
            calls(&mut c, K_LEAVE),
            [(0x1111_0100, obj(11)), (0x7777_0100, obj(10))]
        );
        assert_eq!(rd32(&mut c, obj(10) + OBJ_FLAGS) & IN_FOCUS, 0);
    }

    /// The departure loop reads the set's count again after every object. The first object of the
    /// set is the manager's own count word seen as an object (`manager + 0xd0`: its flags, at
    /// `+8`, are the count); its departure clears the 0x100 bit, 261 -> 5, so the loop ends after
    /// five objects. The sixth (which a count read once would reach) never leaves.
    #[test]
    fn departure_loop_reads_the_count_after_every_object() {
        let mut c = directed(&|c, seed| {
            plain(c, seed);
            wr32(c, MAN + PHASE, 1);
            wr32(c, MAN + OBJ_COUNT, 0x105);
            wr32(c, MAN + OBJS, MAN + RESCAN_STAMP);
            for i in 1..=5 {
                wr32(c, MAN + OBJS + 4 * i, obj(9 + i));
                wr32(c, obj(9 + i) + OBJ_FLAGS, IN_FOCUS);
                wr32(c, obj(9 + i) + OBJ_KEY, 6 - i);
            }
        });
        let man = rd32(&mut c, Env::for_gp(GAME_GP).script_man);
        let gone = [MAN + RESCAN_STAMP, obj(13), obj(12), obj(11), obj(10)];
        assert_eq!(calls(&mut c, K_LEAVE), gone.map(|o| (man, o)));
        assert_eq!(rd32(&mut c, obj(14) + OBJ_FLAGS), IN_FOCUS);
        assert_eq!(rd32(&mut c, MAN + OBJ_COUNT), 0);
    }

    /// A departure that unwinds ends the update: the arrivals are never reported, but the set,
    /// the stamp and the flags were already stored.
    #[test]
    fn unwinding_departure_stops_before_the_arrivals() {
        let mut c = directed(&|c, seed| {
            plain(c, seed);
            wr32(c, FC_VAL, 1500);
            wr32(c, FC_VAL + 4, 1500);
            set_boxes(c, &[[2048.0; 3]]);
            set_root(c, 0, 12, [0; 3], node(0));
            chain(c, node(0), 100, 1);
            wr32(c, MAN + OBJ_COUNT, 1);
            wr32(c, MAN + OBJS, obj(10));
            wr32(c, obj(10) + OBJ_FLAGS, 0x300);
            wr32(c, obj(10) + O_NUNWIND, 1);
        });
        assert_eq!(c.pc, UNWIND_LEAVE);
        assert_eq!(calls(&mut c, K_LEAVE).len(), 1);
        assert_eq!(calls(&mut c, K_ENTER).len(), 0);
        assert_eq!(rd32(&mut c, MAN + RESCAN_STAMP), 1500);
        assert_eq!(rd32(&mut c, MAN + OBJS), obj(100));
    }

    // --- Typed side only: the added halts and the tick rate. ----------------------------------

    #[test]
    fn halts_on_too_many_boxes() {
        let mut c = typed_only(&|c, seed| {
            plain(c, seed);
            wr32(c, MAN + BOX_COUNT, 7);
        });
        halted(&mut c, "boxes, at most");
        assert_ne!(c.pc, TEST_RA);
    }

    /// The count is read again after the frame counter call: a callback raised it past the
    /// boxes measured.
    #[test]
    fn halts_when_the_box_count_grows_under_the_scan() {
        let mut c = typed_only(&|c, seed| {
            plain(c, seed);
            set_boxes(c, &[[0.0; 3]]);
            wr32(c, MAN + RESCAN_STAMP, 300);
            wr32(c, FC_VAL, 1000);
            wr32(c, FC_MUT, MAN + BOX_COUNT);
            wr32(c, FC_MUT + 4, 9);
        });
        halted(&mut c, "after the frame counter");
    }

    #[test]
    fn halts_on_a_collected_list_over_the_capacity() {
        let mut c = typed_only(&|c, seed| {
            plain(c, seed);
            set_boxes(c, &[[2048.0; 3]]);
            set_root(c, 0, 12, [0; 3], node(0));
            chain(c, node(0), 100, MAX_OBJS as u32 + 8);
        });
        halted(&mut c, "objects collected");
    }

    #[test]
    fn halts_on_a_focus_set_over_the_capacity() {
        let mut c = typed_only(&|c, seed| {
            plain(c, seed);
            wr32(c, MAN + OBJ_COUNT, 600);
        });
        halted(&mut c, "focus set");
    }

    /// The full capacity works: 300 objects, in the set in collection order and reported in key
    /// order (keys ascend along the chain).
    #[test]
    fn large_focus_set_is_stored_and_reported() {
        let mut c = typed_only(&|c, seed| {
            plain(c, seed);
            set_boxes(c, &[[2048.0; 3]]);
            set_root(c, 0, 12, [0; 3], node(0));
            chain(c, node(0), 100, 300);
        });
        assert_eq!(rd32(&mut c, HALTED), 0);
        assert_eq!(rd32(&mut c, MAN + OBJ_COUNT), 300);
        let want: Vec<u32> = (0..300).map(|i| obj(100 + i)).collect();
        let set: Vec<u32> = (0..300).map(|i| rd32(&mut c, MAN + OBJS + 4 * i)).collect();
        assert_eq!(set, want);
        let entered: Vec<u32> = calls(&mut c, K_ENTER).iter().map(|e| e.1).collect();
        assert_eq!(entered, want);
    }

    /// Three rescans a second at any rate: the 20-frame interval scales with the tick rate, and
    /// the stamp counts ticks (the frame counter's own).
    #[test]
    fn rescan_interval_follows_the_tick_rate() {
        for hz in [60u32, 120, 240] {
            let mut c = fresh();
            plain(&mut c, 0);
            tick::set_for_test(&mut c, hz);
            let mut stamp = rd32(&mut c, MAN + RESCAN_STAMP);
            let mut rescans = 0;
            for t in 0..hz {
                for k in 0..2 {
                    wr32(&mut c, FC_VAL + 4 * k, 1000 + t);
                }
                wr32(&mut c, FC_N, 0);
                c.pc = FOCUS_MAN_UPDATE;
                c.g[RA][0] = sx(TEST_RA);
                c.g[A0][0] = sx(MAN);
                a_focus_man_update(&mut c);
                assert_eq!(c.pc, TEST_RA, "{hz} Hz, tick {t}");
                let now = rd32(&mut c, MAN + RESCAN_STAMP);
                if now != stamp {
                    rescans += 1;
                    stamp = now;
                }
            }
            assert_eq!(rescans, 3, "{hz} Hz");
        }
    }

    /// The native sort is the guest's `ObjPtrArray_Sort` (counts 0 to 40, ties, distinct keys,
    /// keys with the top bit set, all keys equal).
    #[test]
    fn sorted_by_key_is_obj_ptr_array_sort() {
        const ARR: u32 = DATA + 0x2800;
        const TMP: u32 = DATA + 0x2a00;
        for mode in 0..4u32 {
            for n in 0..=40u32 {
                let mut c = fresh();
                let mut r = fakes::machine(&mut c, n, 0x50f7 ^ mode as u64, 0);
                let objs: Vec<u32> = (0..n).map(obj).collect();
                for i in 0..n {
                    let key = match mode {
                        0 => r.next_u32() % 5,
                        1 => (i * 17) % 41,
                        2 => r.next_u32(),
                        _ => 4,
                    };
                    wr32(&mut c, objs[i as usize] + OBJ_KEY, key);
                    wr32(&mut c, ARR + 4 * i, objs[i as usize]);
                }
                for i in 0..40 {
                    wr32(&mut c, TMP + 4 * i, 0xdead_0000 | i);
                }
                c.pc = 0x0013_fad8;
                c.g[A0][0] = sx(ARR);
                c.g[A1][0] = sx(ARR + 4 * n);
                c.g[A2][0] = sx(TMP);
                c.g[A3][0] = 0;
                ssx3_ee::s01::f_0013fad8__generated(&mut c);
                let want = sorted_by_key(&mut c, &objs);
                let got: Vec<u32> = (0..n).map(|i| rd32(&mut c, TMP + 4 * i)).collect();
                assert_eq!(got, want, "mode {mode}, {n} elements");
            }
        }
    }
}
