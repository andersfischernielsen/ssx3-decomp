//! Nash octree visibility and instance collection. The node walk preserves
//! child order, inherited occlusion masks and the answer seen by the next
//! collector. [`CullPass`] is what the walk, the collectors and the classifiers
//! (`ssxapp`, `ssxapp_2`) share: the VU0 culling routines on values.
//!
//! Native code omits guest stack frames, GPR/FPU scratch, HI/LO from the
//! logical-section multiply, cycle charges and the three loop event checks.
//! No event can become due during the walk. Of VU0's registers only VI1
//! is kept: it carries the last answer from pass to pass.

use crate::abi::{arg, arg64, ret};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, vu0_scratch};
use crate::ssxapp::NASH_INSTANCE_SPHERE;
use crate::ssxapp_2::{NASH_SECTION_HOLDER, PAIR_CLIP, PAIR_NODE, PAIR_SIZE};
use ssx3_ee_rt::{Cpu, cpu::reg::GP, float::value, funcs::GuestFn};
use ssx3_game_base::nash::{NashRoot, read_cell};
use ssx3_game_base::race::OcclusionMan;
use ssx3_game_base::world::{instance_loaded, world_cache};
use ssx3_vu::vu::fast;
use ssx3_vu::vu::vu0lib::{PlaneGroups, PlaneSet, box_outside, object_visibility_typed};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_a830, cull_node, "Nash_CullNode"),
    (0x0022_a5a0, collect_instances, "Nash_CollectInstances"),
];

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const VOLUME_INSIDE: u16 = 0;
const VOLUME_CROSSING: u16 = 2;

type Vector = [u32; 4];
const VIEW: u32 = 0x10;
const MARGIN_LO: u32 = 0x0044_2130;
const MARGIN_HI: u32 = 0x0044_2140;
const RADIUS_INSIDE_GP: u32 = 0x51ec;
const RADIUS_TESTED_GP: u32 = 0x51e8;
/// A curtain's own plane and its four side planes.
const PLANES: u32 = 0x50;
const VISIBLE_COUNT: u32 = 0x94;
const PARTIAL_COUNT: u32 = 0x1098;
const LAST_LEVEL: u32 = 11;

fn vector(c: &mut Cpu, addr: u32) -> Vector {
    let v = Addr(addr).read_vec4(c);
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

/// The vectors from `addr` on.
fn vectors<const N: usize>(c: &mut Cpu, addr: u32) -> [Vector; N] {
    std::array::from_fn(|k| vector(c, addr.wrapping_add(16 * k as u32)))
}

/// A cell of the Nash tree: its level and coordinates.
#[derive(Clone, Copy)]
pub(crate) struct Cell {
    level: u32,
    xyz: [u32; 3],
}

impl Cell {
    /// The cell of a root of the typed hash.
    pub(crate) fn of_root(root: &NashRoot) -> Self {
        Self {
            level: root.level as u32,
            xyz: root.xyz.map(|v| v as u32),
        }
    }

    fn load(c: &mut Cpu, ptr: u32) -> Self {
        Self {
            level: c.bus.read32(ptr),
            xyz: std::array::from_fn(|i| c.bus.read32(ptr.wrapping_add(4 + 4 * i as u32))),
        }
    }

    fn size(self) -> u32 {
        self.level.wrapping_add(127) << 23
    }

    fn child(self, index: u32) -> Self {
        Self {
            level: self.level.wrapping_sub(1),
            xyz: std::array::from_fn(|i| (self.xyz[i] << 1) | ((index >> (2 - i)) & 1)),
        }
    }

    fn sphere(self, radius: FpuF32) -> Vector {
        let size = FpuF32(self.size());
        let [x, y, z] = self
            .xyz
            .map(|n| ((FpuF32::from_i32(n as i32) + HALF) * size).0);
        [x, y, z, (size * radius).0]
    }
}

/// A curtain of the occlusion manager: its bit in the masks and its five planes.
struct Occluder {
    bit: u32,
    planes: PlaneSet,
}

impl Occluder {
    /// The active curtains of the manager at `man` whose bit is set in `mask`.
    fn load(c: &mut Cpu, man: u32, mask: u32) -> Vec<Self> {
        c.read_object::<OcclusionMan, _>(man, |man| man.active_in(mask))
            .map(|(bit, curtain)| Self {
                bit,
                planes: PlaneSet::new(vectors(c, curtain.wrapping_add(PLANES))),
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
struct Context<'a> {
    world: u32,
    /// What the walk may be hidden by. Nothing changes it during a walk.
    occluders: &'a [Occluder],
    mask: u32,
    inside: bool,
}

/// VU0's data memory, where `Vu0_UploadMatrixPair` puts the two matrices of the
/// box tests and `Vu0_UploadOccluder` the plane groups.
const VU0_DATA: u32 = 0x1100_4000;
const VIEW_MATRIX_QWORD: u32 = 64;
const SECOND_MATRIX_QWORD: u32 = 68;
/// VI1.
const ANSWER: u32 = 1;
/// Answers of the visibility test. An item outside the view (1) or
/// hidden is not drawn; one that crosses the view is tested against the second
/// matrix, and drawn clipped if it crosses that too.
const INSIDE_VIEW: u16 = 0;
const HIDDEN: u16 = 2;
const INSIDE_SECOND: u16 = 3;
const CROSSING_SECOND: u16 = 4;
const ONE: u32 = 0x3f80_0000;

/// The culling tests during one pass over the visible set. No guest code runs
/// within a pass, so what lies in VU0's data memory is read once.
pub(crate) struct CullPass {
    /// The last test's answer, of whichever kind (VI1). The game files an item
    /// by it only when it comes to the next one, so it goes from pass to pass.
    answer: u16,
    view: [Vector; 4],
    second: [Vector; 4],
    groups: PlaneGroups,
}

impl CullPass {
    pub(crate) fn load(c: &mut Cpu) -> Self {
        Self {
            answer: vu0_scratch::vi(c, ANSWER) as u16,
            view: vectors(c, VU0_DATA + 16 * VIEW_MATRIX_QWORD),
            second: vectors(c, VU0_DATA + 16 * SECOND_MATRIX_QWORD),
            groups: PlaneGroups::default(),
        }
    }

    pub(crate) fn publish(self, c: &mut Cpu) {
        vu0_scratch::set_vi(c, ANSWER, self.answer as u32);
    }

    /// Is the sphere at `sphere` hidden by one of the `occluders` (a mask)?
    pub(crate) fn hidden(&mut self, c: &mut Cpu, sphere: u32, occluders: u32) -> bool {
        let sphere = vector(c, sphere);
        let hidden = self
            .groups
            .hold(sphere, occluders as u16, |qword| plane_group(c, qword));
        self.answer = if hidden { HIDDEN } else { INSIDE_VIEW };
        hidden
    }

    pub(crate) fn answer(&self) -> u16 {
        self.answer
    }

    /// Test an item: the box at `bounds` (six floats: min, max), the sphere at
    /// `sphere`, the mask of `occluders` that may hide it.
    pub(crate) fn test_item(&mut self, c: &mut Cpu, bounds: u32, sphere: u32, occluders: u32) {
        let [x0, y0, z0, x1, y1, z1] =
            std::array::from_fn(|i| c.bus.read32(bounds.wrapping_add(4 * i as u32)));
        let (lo, hi) = ([x0, y0, z0, ONE], [x1, y1, z1, ONE]);
        let (occluders, groups) = (occluders as u16, &mut self.groups);
        self.answer = object_visibility_typed(lo, hi, &self.view, &self.second, || {
            occluders != 0 && {
                let sphere = vector(c, sphere);
                groups.hold(sphere, occluders, |qword| plane_group(c, qword))
            }
        });
    }

    /// Clip eight corners against the view. A common outside plane rejects
    /// the cell. Otherwise only an empty union lets children skip this test.
    fn in_view(&mut self, c: &mut Cpu, world: u32, cell: Cell) -> Option<bool> {
        let [x, y, z] = cell.xyz;
        let size = [cell.size(); 4];
        let origin = value::mul4(fast::itof4::<0>(&[x, y, z, 0]), size);
        let mut bound = |addr| value::madd4(origin, vector(c, addr), size);
        let (lo, hi) = (bound(MARGIN_LO), bound(MARGIN_HI));
        let outside = box_outside(&vectors(c, world.wrapping_add(VIEW)), lo, hi);
        self.answer = outside.any;
        (outside.all == 0).then_some(outside.any == 0)
    }

    /// Reject a cell hidden by a volume. A volume clear of the sphere
    /// cannot hide a descendant, so remove its bit from the inherited mask.
    fn remaining_mask(&mut self, ctx: Context, sphere: Vector) -> Option<u32> {
        let mut mask = ctx.mask;
        for Occluder { bit, planes } in ctx.occluders {
            if mask & bit == 0 {
                continue;
            }
            self.answer = planes.side(sphere);
            match self.answer {
                VOLUME_INSIDE => return None,
                VOLUME_CROSSING => (),
                _ => mask &= !bit, // Clear of this volume, including all descendants.
            }
        }
        Some(mask)
    }
}

/// The five planes of the occluder at `qword` in VU0's data memory.
fn plane_group(c: &mut Cpu, qword: u32) -> [Vector; 5] {
    vectors(c, VU0_DATA + 16 * qword)
}

/// One kind of item in the visible set: the item that waits for its answer, and
/// the lists of the items to draw whole and clipped (a count, then the items).
pub(crate) struct ItemLists {
    pub(crate) pending: u32,
    pub(crate) whole: u32,
    pub(crate) clipped: u32,
}

pub(crate) const INSTANCE_LISTS: ItemLists = ItemLists {
    pending: 0x50a4,
    whole: 0x209c,
    clipped: 0x40a0,
};
pub(crate) const PATCH_LISTS: ItemLists = ItemLists {
    pending: 0x78b0,
    whole: 0x50a8,
    clipped: 0x70ac,
};
pub(crate) const EMITTER_LISTS: ItemLists = ItemLists {
    pending: 0x7ab8,
    whole: 0x78b4,
    clipped: 0x7abc,
};

/// Append `item` to the list at `list`: a count, then the items.
fn append(c: &mut Cpu, list: u32, item: u32) {
    let n = c.bus.read32(list);
    c.bus
        .write32(list.wrapping_add(4).wrapping_add(n << 2), item);
    c.bus.write32(list, n.wrapping_add(1));
}

/// Put the waiting item on the list its `answer` selects, and let `next` wait.
/// The game starts an item's test and reads the answer when it comes to the
/// next item, so the last one is filed by a call with a null `next`.
pub(crate) fn file_waiting(c: &mut Cpu, set: u32, lists: &ItemLists, answer: u16, next: u32) {
    let pending = set.wrapping_add(lists.pending);
    let list = match answer {
        INSIDE_VIEW | INSIDE_SECOND => Some(lists.whole),
        CROSSING_SECOND => Some(lists.clipped),
        _ => None,
    };
    if let Some(list) = list {
        let item = c.bus.read32(pending);
        if item != 0 {
            append(c, set.wrapping_add(list), item);
        }
    }
    c.bus.write32(pending, next);
}

struct Children<'a> {
    node: u32,
    cell: Cell,
    context: Context<'a>,
    next: usize,
}

impl Children<'_> {
    fn next_child(&mut self, c: &mut Cpu) -> Option<(u32, Cell)> {
        const ORDER: [u32; 8] = [0, 4, 6, 2, 3, 7, 5, 1];
        while let Some(&index) = ORDER.get(self.next) {
            self.next += 1;
            let child = read_cell(c, self.node, |n| n.children[index as usize]);
            if child != 0 {
                return Some((child, self.cell.child(index)));
            }
        }
        None
    }
}

/// The root context and cell may alias a list. Descendants use owned
/// copies, just as each parent supplies a private context to its children.
/// `root` is where the register entry read the root's context and cell
/// (`(context, cell)` pointers): they are read again after the pair stores.
fn visit<'a>(
    c: &mut Cpu,
    vu: &mut CullPass,
    mut ctx: Context<'a>,
    node: u32,
    mut cell: Cell,
    gp: u32,
    root: Option<(u32, u32)>,
) -> Option<Children<'a>> {
    let inside = ctx.inside || vu.in_view(c, ctx.world, cell)?;
    if ctx.mask != 0 {
        let scale = if ctx.inside {
            RADIUS_INSIDE_GP
        } else {
            RADIUS_TESTED_GP
        };
        let radius = FpuF32(c.bus.read32(gp.wrapping_sub(scale)));
        ctx.mask = vu.remaining_mask(ctx, cell.sphere(radius))?;
    }
    ctx.inside = inside;
    let count = if inside { VISIBLE_COUNT } else { PARTIAL_COUNT };
    for (offset, value) in [(4, node), (8, ctx.mask)] {
        let n = c.bus.read32(ctx.world.wrapping_add(count));
        let slot = ctx
            .world
            .wrapping_add(count + offset)
            .wrapping_add(n.wrapping_mul(PAIR_SIZE));
        c.bus.write32(slot, value);
        if let Some((ptr, _)) = root {
            ctx.world = c.bus.read32(ptr);
        }
    }
    let counter = ctx.world.wrapping_add(count);
    let n = c.bus.read32(counter);
    c.bus.write32(counter, n.wrapping_add(1));
    if let Some((ptr, coords)) = root {
        ctx.world = c.bus.read32(ptr);
        cell = Cell::load(c, coords);
    }
    (cell.level != LAST_LEVEL).then_some(Children {
        node,
        cell,
        context: ctx,
        next: 0,
    })
}

/// The cull context `Nash_CullNode` starts from: the visible set whose lists
/// the walk fills, the occlusion manager, the occluder mask and whether the
/// node is already known to be inside the view.
#[derive(Clone, Copy)]
pub(crate) struct CullContext {
    pub(crate) world: u32,
    pub(crate) occlusion: u32,
    pub(crate) mask: u32,
    pub(crate) inside: bool,
}

impl CullContext {
    /// The context `{world, occlusion, mask, inside}` at `at`.
    fn load(c: &mut Cpu, at: u32) -> Self {
        Self {
            world: c.bus.read32(at),
            occlusion: c.bus.read32(at.wrapping_add(4)),
            mask: c.bus.read32(at.wrapping_add(8)),
            inside: c.bus.read32(at.wrapping_add(12)) != 0,
        }
    }
}

/// `Nash_CullNode(context, node, cell)`, the register entry: the context and
/// the root's cell are read through their pointers, and again after the root's
/// pair stores (either may alias a list).
fn nash_cull_node(c: &mut Cpu, context: u32, node: u32, coords: u32, gp: u32) {
    let cx = CullContext::load(c, context);
    let cell = Cell::load(c, coords);
    cull_walk(c, cx, node, cell, gp, Some((context, coords)));
}

/// `Nash_CullNode` with the context and the root's cell by value (a typed
/// caller holds both: nothing the walk stores can alias them).
pub(crate) fn nash_cull_node_cell(c: &mut Cpu, cx: CullContext, node: u32, cell: Cell, gp: u32) {
    cull_walk(c, cx, node, cell, gp, None);
}

/// Depth-first traversal, reading each sibling only after the preceding
/// subtree has finished writing its lists.
fn cull_walk(
    c: &mut Cpu,
    cx: CullContext,
    node: u32,
    cell: Cell,
    gp: u32,
    root: Option<(u32, u32)>,
) {
    let occluders = Occluder::load(c, cx.occlusion, cx.mask);
    let ctx = Context {
        world: cx.world,
        occluders: &occluders,
        mask: cx.mask,
        inside: cx.inside,
    };
    let mut vu = CullPass::load(c);
    let root = visit(c, &mut vu, ctx, node, cell, gp, root);
    let mut walk: Vec<_> = root.into_iter().collect();
    while let Some(parent) = walk.last_mut() {
        if let Some((child, cell)) = parent.next_child(c) {
            if let Some(children) = visit(c, &mut vu, parent.context, child, cell, gp, None) {
                walk.push(children);
            }
        } else {
            walk.pop();
        }
    }
    vu.publish(c);
}

fn cull_node(c: &mut Cpu) {
    nash_cull_node(c, arg(c, 0), arg(c, 1), arg(c, 2), c.g[GP][0] as u32);
    ret(c);
}

pub(crate) const KIND: u32 = 8;

/// The section cache of the world the visible set `set` is gathered from.
pub(crate) fn set_cache(c: &mut Cpu, set: u32) -> u32 {
    let world = c.bus.read32(set.wrapping_add(NASH_SECTION_HOLDER));
    world_cache(c, world)
}

/// Whether `instance` is one to draw and its data is there.
pub(crate) fn active_instance(c: &mut Cpu, cache: u32, instance: u32) -> bool {
    c.bus.read32(instance.wrapping_add(KIND)) & 3 == 3 && instance_loaded(c, cache, instance)
}

fn nash_collect_instances(c: &mut Cpu, world: u32, mut pair: u32, mut count: i64) {
    let mut pass = CullPass::load(c);
    let cache = set_cache(c, world);
    while count > 0 {
        let node = c.bus.read32(pair.wrapping_add(PAIR_NODE));
        count = (count as i32).wrapping_sub(1) as i64;
        let mut instance = read_cell(c, node, |n| n.lists[0]);
        while instance != 0 {
            let mask = c.bus.read32(pair.wrapping_add(PAIR_CLIP));
            if active_instance(c, cache, instance)
                && (mask == 0 || !pass.hidden(c, instance.wrapping_add(NASH_INSTANCE_SPHERE), mask))
            {
                append(c, world.wrapping_add(INSTANCE_LISTS.whole), instance);
            }
            instance = c.bus.read32(instance);
        }
        pair = pair.wrapping_add(PAIR_SIZE);
    }
    pass.publish(c);
}

fn collect_instances(c: &mut Cpu) {
    nash_collect_instances(c, arg(c, 0), arg(c, 1), arg64(c, 2) as i64);
    ret(c);
}

/// What the tests of the walk, the collectors and the classifiers share: the
/// hand-written VU0 routines for the generated twins, a view with occluders in
/// VU0's data memory, and items around it.
#[cfg(test)]
pub(crate) mod scene {
    use crate::difftest::{Rng, put_vec};
    use ssx3_ee_rt::Cpu;

    /// An instance's section and logical section (its hull), and a patch's.
    pub(crate) const INSTANCE_SECTION: u32 = 0x7d;
    pub(crate) const INSTANCE_LOGICAL: u32 = 0x7e;
    pub(crate) const PATCH_SECTION: u32 = 0x155;
    pub(crate) const PATCH_LOGICAL: u32 = 0x156;
    /// Their states in the world's cache, by section (8 bytes) and logical section.
    pub(crate) const SECTION_STATE: u32 = 0x24;
    pub(crate) const SECTION_ACTIVE: u32 = 6;
    pub(crate) const LOGICAL_STATE: u32 = 0x3f0;
    pub(crate) const LOGICAL_STRIDE: u32 = 0x18;
    pub(crate) const LOGICAL_ACTIVE: u32 = 3;

    /// The view reaches from -100 to 100 on each axis, the second volume from
    /// -200 to 200.
    const REACH: [f32; 2] = [100.0, 200.0];
    /// The clip flags among the control registers.
    const CLIP: u32 = 18;

    fn pick(r: &mut Rng, of: &[f32]) -> f32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Run the routines of the VU0 program for generated code.
    pub(crate) fn install_routines(c: &mut Cpu) {
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_vu::vu::vu0lib::run);
    }

    /// The routines, any register contents, the two matrices and 16 occluders
    /// of which half hide everything and the others end near the items.
    pub(crate) fn install(c: &mut Cpu, r: &mut Rng) {
        install_routines(c);
        for i in 1..32 {
            let v = std::array::from_fn(|_| r.next_u32());
            c.vu0().set_vf(i, v);
        }
        for i in (1..16).chain([CLIP]) {
            c.vu0().write_ctrl(i, r.next_u32());
        }
        for (k, reach) in REACH.into_iter().enumerate() {
            for row in 0..4 {
                let mut v = [0; 4];
                v[row] = if row == 3 { 1.0 } else { 1.0 / reach }.to_bits();
                let qword = super::VIEW_MATRIX_QWORD + 4 * k as u32 + row as u32;
                put_vec(c, super::VU0_DATA + 16 * qword, v);
            }
        }
        for group in 0..16 {
            let short = r.next_u32() % 10;
            for plane in 0..5 {
                let mut v = [0; 4];
                v[r.next_u32() as usize % 3] = pick(r, &[-1.0, 1.0]).to_bits();
                let distance = if plane == short {
                    pick(r, &[-300.0, 0.0, 50.0, 100.0])
                } else {
                    2000.0
                };
                v[3] = distance.to_bits();
                put_vec(c, super::VU0_DATA + 16 * (80 + 5 * group + plane), v);
            }
        }
    }

    /// A box at `bounds` and a sphere at `sphere` inside, across, between and
    /// outside the two volumes.
    pub(crate) fn put_item(c: &mut Cpu, r: &mut Rng, bounds: u32, sphere: u32) {
        let half = pick(r, &[10.0, 50.0, 100.0, 300.0]);
        let centre = [0; 3].map(|_: u32| pick(r, &[-90.0, 0.0, 0.0, 30.0, 90.0, 150.0]));
        for (i, x) in centre.into_iter().enumerate() {
            c.bus.write32(bounds + 4 * i as u32, (x - half).to_bits());
            c.bus
                .write32(bounds + 12 + 4 * i as u32, (x + half).to_bits());
        }
        let [x, y, z] = centre.map(f32::to_bits);
        put_vec(c, sphere, [x, y, z, half.to_bits()]);
    }

    /// Record the answer a pass leaves in VU0 at `at`, for the comparison.
    pub(crate) fn record(c: &mut Cpu, at: u32) {
        let answer = c.vu0().read_ctrl(super::ANSWER);
        c.bus.write32(at, answer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{
        DATA, GAME_GP, RA, Rng, fakes, fill, hold_live, put_vec, put_words, scramble,
    };
    use ssx3_ee_rt::cpu::{
        reg::{A0, A1, A2},
        sx,
    };
    use ssx3_game_base::world::World;

    const WORLD: u32 = DATA + 0x10000;
    const CTX: u32 = DATA + 0x200;
    const CELL: u32 = DATA + 0x300;
    const OCC: u32 = DATA + 0x400;
    const NODE: u32 = DATA + 0x4000;
    const RESULT: u32 = DATA + 0x30000;

    fn setup(c: &mut Cpu, seed: u32, pc: u32) {
        let mut r = fakes::machine(c, seed, 0xc011, 0);
        c.pc = pc;
        fill(c, &mut r, WORLD, 0x8200 / 4);
        scene::install_routines(c);
        for i in 1..=15 {
            c.vu0().write_ctrl(i, r.next_u32());
        }
        c.vu0().write_ctrl(18, r.next_u32());
    }

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        scene::record(c, RESULT);
    }

    /// Nash collection input: `nodes` visited nodes with up to `per_node`
    /// instances each. Returns `this`.
    fn nash_setup(c: &mut Cpu, r: &mut Rng, nodes: u32, per_node: u32) -> u32 {
        scene::install(c, r);
        let this = DATA + 0x400;
        let tables = DATA + 0x40000;
        c.bus.write32(this + 0x90, DATA + 0x100);
        c.bus.write32(DATA + 0x100, tables);
        hold_live::<World>(c, DATA + 0x100);
        for s in 0..16 {
            c.bus.write32(
                tables + 8 * s + 0x24,
                if r.next_u32() % 2 == 0 {
                    6
                } else {
                    r.next_u32() % 8
                },
            );
        }
        for l in 0..32u32 {
            let e = tables.wrapping_add(((l as i32 - 8) as u32).wrapping_mul(0x18));
            c.bus.write32(
                e + 0x3f0,
                if r.next_u32() % 2 == 0 {
                    3
                } else {
                    r.next_u32() % 8
                },
            );
        }
        c.bus.write32(this + 0x209c, r.next_u32() % 10);
        let pairs = DATA + 0x200;
        let mut inst = DATA + 0x10000;
        for i in 0..nodes {
            let node = DATA + 0x8000 + 0x40 * i;
            c.bus.write32(pairs + 8 * i, node);
            c.bus.write32(
                pairs + 8 * i + 4,
                [0, 1, 2, 2, r.next_u32()][(r.next_u32() % 5) as usize],
            );
            let n = r.next_u32() % (per_node + 1);
            let mut head = 0;
            for _ in 0..n {
                fill(c, r, inst, 0x40);
                scene::put_item(c, r, inst + 0x60, inst + 0x50);
                c.bus.write32(inst, head);
                if r.next_u32() % 2 == 0 {
                    c.bus.write32(inst + 8, r.next_u32() | 3);
                }
                c.bus.write8(
                    inst + 0x7d,
                    if r.next_u32() % 3 == 0 {
                        0xff
                    } else {
                        (r.next_u32() % 16) as u8
                    },
                );
                c.bus
                    .write16(inst + 0x7e, ((r.next_u32() % 32) as i32 - 8) as u16);
                head = inst;
                inst += 0x100;
            }
            c.bus.write32(node + 0x20, head);
        }
        c.g[A0][0] = this as u64;
        c.g[A1][0] = pairs as u64;
        c.g[A2][0] = if nodes == 0 && r.next_u32() % 2 == 0 {
            sx(0xffff_fff0)
        } else {
            nodes as u64
        };
        this
    }

    /// A Nash octree for `Nash_CullNode`: a world (view matrix at +0x10,
    /// visible / partial lists), the box margins at 0x442130 / 0x442140,
    /// the sphere constants at gp-0x51ec / gp-0x51e8, 0..4 axis-aligned
    /// occluders of five planes, and a tree below a root cell of level
    /// 11..13 (each child present with probability 1/2). Generated code
    /// runs the hand-written VU0 routines (`vu0lib`).
    fn cull_setup(c: &mut Cpu, r: &mut Rng) -> u32 {
        scene::install_routines(c);
        c.g[GP][0] = GAME_GP as u64;
        let f = |x: f32| x.to_bits();
        let unit = |r: &mut Rng| (r.next_u32() % 2001) as f32 / 1000.0 - 1.0;
        let level = 11 + r.next_u32() % 3;
        let size = (1u32 << level) as f32;
        let world = DATA + 0x1000;
        c.bus.write32(world + 0x94, r.next_u32() % 4);
        c.bus.write32(world + 0x1098, r.next_u32() % 4);
        // View: x' = X / (size · k) + t, w = 1.
        for row in 0..3u32 {
            for lane in 0..4u32 {
                let v = if lane == row {
                    1.0 / (size * (1 + r.next_u32() % 4) as f32)
                } else {
                    0.0
                };
                c.bus.write32(world + 0x10 + 0x10 * row + 4 * lane, f(v));
            }
        }
        for lane in 0..3u32 {
            c.bus.write32(world + 0x40 + 4 * lane, f(2.0 * unit(r)));
        }
        c.bus.write32(world + 0x4c, f(1.0));
        for lane in 0..4u32 {
            c.bus
                .write32(0x0044_2130 + 4 * lane, f(-0.1 * (r.next_u32() % 3) as f32));
            c.bus.write32(
                0x0044_2140 + 4 * lane,
                f(1.0 + 0.1 * (r.next_u32() % 3) as f32),
            );
        }
        c.bus.write32(GAME_GP - 0x51ec, f(0.5 + unit(r).abs()));
        c.bus.write32(GAME_GP - 0x51e8, f(0.5 + unit(r).abs()));
        // Occluders: planes ±axis, offsets within a few cells.
        let occ = DATA + 0x200;
        let n = r.next_u32() % 5;
        c.bus.write32(occ + 0x10c, n);
        for i in 0..n {
            let o = DATA + 0x8000 + 0x100 * i;
            c.bus.write32(occ + 8 + 8 * i, o);
            for k in 0..5u32 {
                let axis = r.next_u32() % 3;
                let sign = if r.next_u32() % 2 == 0 { 1.0 } else { -1.0 };
                for lane in 0..3u32 {
                    c.bus.write32(
                        o + 0x50 + 0x10 * k + 4 * lane,
                        f(if lane == axis { sign } else { 0.0 }),
                    );
                }
                c.bus.write32(o + 0x5c + 0x10 * k, f(size * 6.0 * unit(r)));
            }
        }
        // The tree.
        let mut next = DATA + 0x10000;
        fn tree(c: &mut Cpu, r: &mut Rng, next: &mut u32, depth: u32) -> u32 {
            let node = *next;
            *next += 0x20;
            for k in 0..8 {
                let child = if depth > 0 && r.next_u32() % 2 == 0 {
                    tree(c, r, next, depth - 1)
                } else {
                    0
                };
                c.bus.write32(node + 4 * k, child);
            }
            node
        }
        let root = tree(c, r, &mut next, level - 11);
        let ctx = DATA + 0x100;
        c.bus.write32(ctx, world);
        c.bus.write32(ctx + 4, occ);
        c.bus.write32(ctx + 8, r.next_u32() % 16);
        c.bus.write32(ctx + 0xc, (r.next_u32() % 3 == 0) as u32);
        let cell = DATA + 0x180;
        c.bus.write32(cell, level);
        for k in 1..4u32 {
            c.bus
                .write32(cell + 4 * k, ((r.next_u32() % 9) as i32 - 4) as u32);
        }
        c.g[A0][0] = ctx as u64;
        c.g[A1][0] = root as u64;
        c.g[A2][0] = cell as u64;
        world
    }

    fn plane_set(c: &mut Cpu, ptr: u32, plane: u32, distance: f32) {
        for k in 0..5 {
            let d = if k == plane { distance } else { 32768. };
            put_vec(c, ptr + 16 * k, [0, 0, 0, d.to_bits()]);
        }
    }

    /// The seed of `tree` after its hand-made and random cases.
    const FIVE_CURTAINS: u32 = 128 + 2 * 600;

    fn tree(c: &mut Cpu, seed: u32) {
        // Preserve both old random tree streams, including the 600 whole-tree cases.
        if (128..FIVE_CURTAINS).contains(&seed) {
            let (salt, index) = if seed < 728 {
                (0x6331, seed - 128)
            } else {
                (0x6375_6c6c, seed - 728)
            };
            let mut r = Rng(salt ^ (index as u64) << 20);
            scramble(c, &mut r);
            cull_setup(c, &mut r);
            c.pc = 0x22a830;
            return;
        }
        setup(c, seed, 0x22a830);
        c.g[A0][0] = CTX as u64;
        c.g[A1][0] = NODE as u64;
        c.g[A2][0] = CELL as u64;
        put_words(c, CTX, &[WORLD, OCC, 0, 0]);
        put_words(c, CELL, &[11, 0, 0, 0]);
        c.bus.write32(WORLD + 0x94, 511);
        c.bus.write32(WORLD + 0x1098, 511);
        put_vec(c, 0x442130, [0; 4]);
        put_vec(c, 0x442140, [1f32.to_bits(); 4]);
        c.bus.write32(GAME_GP - 0x51ec, 0.5f32.to_bits());
        c.bus.write32(GAME_GP - 0x51e8, 0.25f32.to_bits());
        for i in 0..4 {
            let mut row = [0; 4];
            row[i] = if i == 3 {
                1f32.to_bits()
            } else {
                (1f32 / 2048.).to_bits()
            };
            put_vec(c, WORLD + 0x10 + 16 * i as u32, row);
        }
        for i in 0..8 {
            let child = NODE + 0x100 + i * 0x300;
            c.bus.write32(NODE + 4 * i, child);
            for j in 0..8 {
                c.bus.write32(child + 4 * j, child + 0x40 + j * 0x40);
            }
        }
        match seed {
            // +/-W equality on each axis, straddling and wholly outside.
            0..=17 => {
                let offset: [f32; 6] = [0., -1., 0.5, -1.5, 2., -3.];
                c.bus.write32(
                    WORLD + 0x40 + 4 * (seed / 6),
                    offset[seed as usize % 6].to_bits(),
                );
            }
            // Five planes, distances on and either side of both radii.
            18..=77 => {
                let n = seed - 18;
                let inside = n / 30;
                let r = if inside == 1 { 1024. } else { 512. };
                let distance = [-r - 1., -r, -r + 1., r - 1., r, r + 1.][n as usize % 6];
                put_words(c, CTX + 8, &[0x8000_0000, inside]);
                c.bus.write32(OCC + 0x10c, 32);
                c.bus.write32(OCC + 8 + 31 * 8, DATA + 0x800);
                plane_set(c, DATA + 0x850, n / 6 % 5, distance);
            }
            // Sparse (78–85), complete (86–89) and below level 11 (90).
            // 78–79 have no occluders. In 80–90 bit 0 clears and bit 2
            // crosses the root. In 89 the box test grants inside to all children.
            78..=90 => {
                c.bus.write32(WORLD + 0x94, 3);
                c.bus.write32(WORLD + 0x1098, 4);
                c.bus.write32(CELL, if seed == 90 { 10 } else { 13 });
                if seed % 2 == 0 {
                    c.bus.write32(CTX + 12, 1);
                }
                if seed == 89 {
                    for axis in 0..3 {
                        c.bus
                            .write32(WORLD + 0x10 + 20 * axis, (1f32 / 8192.).to_bits());
                    }
                }
                if seed < 86 {
                    c.bus.write32(NODE + 4 * (seed - 78), 0);
                }
                c.bus.write32(CTX + 8, 5);
                c.bus.write32(
                    OCC + 0x10c,
                    match seed {
                        78 => 0,
                        79 => u32::MAX,
                        _ => 3,
                    },
                );
                c.bus.write32(OCC + 8, DATA + 0x800);
                c.bus.write32(OCC + 24, DATA + 0x900);
                plane_set(c, DATA + 0x850, 0, -10000.);
                plane_set(c, DATA + 0x950, 4, 0.);
                put_vec(c, DATA + 0x950, [1f32.to_bits(), 0, 0, 0]);
                put_vec(c, DATA + 0x960, [0, 1f32.to_bits(), 0, 0]);
                put_vec(c, DATA + 0x970, [0, 0, 1f32.to_bits(), 0]);
            }
            91 => {
                // First node store replaces the context's world pointer.
                let ctx = WORLD + 0x98;
                put_words(c, ctx, &[WORLD, OCC, 9, 1]);
                c.bus.write32(WORLD + 0x94, 0);
                c.g[A0][0] = ctx as u64;
            }
            92 => {
                // The count becomes eleven before the depth check.
                c.bus.write32(WORLD + 0x94, 10);
                c.g[A2][0] = (WORLD + 0x94) as u64;
                c.bus.write32(CTX + 12, 1);
            }
            FIVE_CURTAINS => {
                // Only the last of five curtains hides the cell; the others are clear of it.
                put_words(c, CTX + 8, &[31, 0]);
                c.bus.write32(OCC + 0x10c, 5);
                for i in 0..5 {
                    let curtain = DATA + 0x800 + 0x100 * i;
                    c.bus.write32(OCC + 8 + 8 * i, curtain);
                    let distance = if i == 4 { 32768. } else { -10000. };
                    plane_set(c, curtain + 0x50, 0, distance);
                }
            }
            _ => {
                // Nonuniform margins, signed coordinates, signed zero,
                // denormals and exponent 255 in the transform.
                let mut r = crate::difftest::Rng(12345 + seed as u64);
                for i in 0..16 {
                    c.bus.write32(WORLD + 0x10 + 4 * i, r.edge_f32());
                }
                for i in 0..8 {
                    c.bus.write32(0x442130 + 4 * i, r.edge_f32());
                }
                put_words(c, CELL + 4, &[u32::MAX, 7, 0x8000_0001]);
                put_words(c, CTX + 8, &[0x8000_0000, seed & 1]);
                c.bus.write32(OCC + 0x10c, 32);
                c.bus.write32(OCC + 8 + 31 * 8, DATA + 0x800);
                for i in 0..5 {
                    put_vec(
                        c,
                        DATA + 0x850 + 16 * i,
                        std::array::from_fn(|_| r.edge_f32()),
                    );
                }
            }
        }
    }

    #[test]
    fn nash_cull_node_boundary() {
        // Run the real recursive twin. Only the calls internal to the
        // walk disappear. The pairs, masks, counters and the answer remain.
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s05::f_0022a830__generated(c);
                journal(c)
            },
            |c| {
                cull_node(c);
                journal(c)
            },
            FIVE_CURTAINS + 1,
            &|c, seed| {
                tree(c, seed);
                let man = c.bus.read32(c.g[A0][0] as u32 + 4);
                hold_live::<OcclusionMan>(c, man);
            },
            |_, row| {
                if row[0] == 0x22a830 {
                    fakes::Map::Drop(0)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    // Empty and multi-node lists, every section filter, packed signed
    // logical id, mask truncation, early group exits and an aliased mask.
    #[test]
    fn nash_collect_instances_boundary() {
        fakes::boundary_mapped(
            |c| {
                ssx3_ee::s05::f_0022a5a0__generated(c);
                journal(c)
            },
            |c| {
                collect_instances(c);
                journal(c)
            },
            96 + 2 * 600,
            &|c, seed| {
                if seed >= 96 {
                    let (salt, index, nodes, per_node) = if seed < 696 {
                        let i = seed - 96;
                        (0x6e61_7368, i, [0, 1, 3, 6][(i / 3 % 4) as usize], 6)
                    } else {
                        (0x6e31, seed - 696, 1, 1)
                    };
                    let mut r = Rng(salt ^ (index as u64) << 20);
                    scramble(c, &mut r);
                    nash_setup(c, &mut r, nodes, per_node);
                    c.pc = 0x22a5a0;
                    return;
                }
                setup(c, seed, 0x22a5a0);
                c.g[A0][0] = WORLD as u64;
                c.g[A1][0] = CTX as u64;
                c.g[A2][0] = match seed {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 1 << 32,
                    3 => 0xffff_ffff_0000_0001,
                    _ => 2,
                };
                let instance = DATA + 0x7000;
                let tables = DATA + 0x8000;
                c.bus.write32(WORLD + 0x90, CELL);
                c.bus.write32(CELL, tables);
                hold_live::<World>(c, CELL);
                c.bus.write32(WORLD + 0x209c, 2046);
                let mask = match seed {
                    0..=10 => 0,
                    11 => 1 << 16,
                    12 => 0x8000,
                    13 => 0x8005,
                    _ => 1,
                };
                put_words(c, CTX, &[NODE, mask, NODE + 0x40, 0]);
                if seed != 4 {
                    c.bus.write32(NODE + 0x20, instance);
                }
                c.bus.write32(instance + 8, if seed == 5 { 2 } else { 7 });
                c.bus
                    .write8(instance + 0x7d, if seed == 6 { 255 } else { 2 });
                c.bus.write16(instance + 0x7e, 0xffff);
                c.bus
                    .write32(tables + 0x24 + 16, if seed == 7 { 5 } else { 6 });
                c.bus
                    .write32(tables + 0x3f0 - 24, if seed == 8 { 4 } else { 3 });
                put_vec(c, instance + 0x50, [2., -3., 4., 1.].map(f32::to_bits));
                let d = [0.999f32, 1., 1.001][seed as usize % 3];
                plane_set(c, 0x1100_4500, seed / 3 % 5, d);
                plane_set(c, 0x1100_4500 + 2 * 80, 0, 2.);
                plane_set(c, 0x1100_4500 + 15 * 80, 4, -2.);
                if seed == 13 {
                    plane_set(c, 0x1100_4500, 3, -2.);
                }
                if seed >= 32 {
                    let mut r = crate::difftest::Rng(0xabcd + seed as u64);
                    for i in 0..5 {
                        let mut p = [0; 4];
                        for x in &mut p {
                            *x = r.edge_f32();
                        }
                        put_vec(c, 0x1100_4500 + 16 * i, p);
                    }
                }
                if seed == 9 || seed == 10 || seed >= 12 {
                    c.bus.write32(instance, instance + 0x100);
                    c.bus.write32(instance + 0x108, 3);
                    c.bus.write8(instance + 0x17d, 255);
                    // The second masked sphere still runs after a culled first instance.
                    put_vec(c, instance + 0x150, [-4., 5., 1., 2.].map(f32::to_bits));
                    if seed == 10 {
                        // The first appended address is the next clip mask.
                        let pair = WORLD + 0x20a0 + 4 * 2046 - 4;
                        c.g[A1][0] = pair as u64;
                        put_words(c, pair, &[NODE, 0, NODE + 0x40, 0]);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
