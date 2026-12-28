//! The two gathers of an [`OverlapList`] the game uses (`src/intersect/worldsphtree.cpp`):
//! `OverlapList_GatherAll` for the riders and `OverlapList_GatherType2` for the lights.
//!
//! Both walk the world's cell tree with a box: a node's own records come before those of its
//! children, and the entries keep the order of the walk.
//!
//! The tree is typed (`ssx3_game_base::nash`: the hash's roots and its count of removals are read
//! once per gather, each cell once per visit); the records are streamed data in guest RAM.

use crate::abi::arg;
#[cfg(test)]
use crate::aifwddiff::classify_box;
use crate::aifwddiff::{Key, cell_size, classify_key};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use crate::worldsphtree::node_object_box;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{read_cell, read_hash};
use ssx3_game_base::race::{NOT_GATHERED, OverlapKind, OverlapList, set_overlaps};

type R<T> = Result<T, Unwound>;

/// Test fixtures: the tree (`nash`, `NashHash`): eight top-level cells, each a key and the address
/// of its node.
#[cfg(test)]
const NASH_CELLS: u32 = 8;
#[cfg(test)]
const NASH_CELL_SIZE: u32 = 0x14;
#[cfg(test)]
const NASH_CELL_NODE: u32 = 0x10;

/// Test fixtures: a node (`NashCell`): its eight children, then the heads of three linked lists
/// (`next` is the first word of a record): the instances, the patches, the typed records.
#[cfg(test)]
const NODE_INSTANCES: u32 = 0x20;
#[cfg(test)]
const NODE_PATCHES: u32 = 0x24;
#[cfg(test)]
const NODE_TYPED: u32 = 0x28;

/// An instance: which box it has (its own, or its object's), and its own box.
const INSTANCE_FLAGS: u32 = 0x08;
const INSTANCE_MIN: u32 = 0x60;
const INSTANCE_MAX: u32 = 0x6c;
const FLAG_OWN_BOX: u32 = 0x20;
const FLAG_OBJECT_BOX: u32 = 0x40;
/// A patch's box.
const PATCH_MIN: u32 = 0x158;
const PATCH_MAX: u32 = 0x164;
/// From the minimum of a box of two vectors to its maximum.
const BOX_MAX: u32 = 0x10;

/// The level whose cells have no children.
const LEAF_LEVEL: i32 = 0xb;
/// What the halves of a cell are widened by, in halves (0.2).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);
/// The order the children are visited in. The bits of a child's number are the half of the cell
/// it is in: 4 along x, 2 along y, 1 along z. Neighbours in the order share a face.
const CHILD_ORDER: [u32; 8] = [0, 1, 3, 2, 6, 7, 5, 4];

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd_vec3(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    [0, 4, 8].map(|k| FpuF32(rd32(c, a.wrapping_add(k))))
}

/// The two halves of a cell along one axis, against the box.
struct Halves {
    touched: [bool; 2],
    covered: [bool; 2],
}

impl Halves {
    /// `first` is the coordinate of the lower half, `size` its length.
    fn new(first: i32, size: FpuF32, min: FpuF32, max: FpuF32) -> Halves {
        let at = |v: i32| FpuF32::from_i32(first.wrapping_add(v));
        let low = [0, 1].map(|half| (at(half) - MARGIN) * size);
        let high = [1, 2].map(|end| (at(end) + MARGIN) * size);
        Halves {
            touched: [0, 1].map(|h| min.lt(high[h]) && low[h].lt(max)),
            covered: [0, 1].map(|h| min.lt(low[h]) && high[h].lt(max)),
        }
    }
}

/// Which records of a node a walk takes.
#[derive(Clone, Copy, PartialEq)]
enum Take {
    All,
    TypedOnly,
}

/// A walk of the tree with one box, and what it has found.
struct Gather {
    min: [FpuF32; 3],
    max: [FpuF32; 3],
    take: Take,
    instances: Vec<u32>,
    patches: Vec<u32>,
    typed: Vec<u32>,
}

impl Gather {
    /// Walk the tree `nash` with the box at `aabb`.
    fn run(c: &mut Cpu, nash: u32, aabb: u32, take: Take) -> R<Gather> {
        // The box is usually a rider's own bounds (`bounds_min`, `bounds_max`).
        let (min, max) = c.peek_at(&[aabb], |c| {
            (rd_vec3(c, aabb), rd_vec3(c, aabb.wrapping_add(BOX_MAX)))
        });
        let mut found = Gather {
            min,
            max,
            take,
            instances: Vec::new(),
            patches: Vec::new(),
            typed: Vec::new(),
        };
        let roots = read_hash(c, nash, |h| h.roots);
        for root in roots {
            if root.cell == 0 {
                continue;
            }
            let [x, y, z] = root.xyz;
            let key = Key {
                level: root.level,
                x,
                y,
                z,
            };
            match classify_key(c, key, min, max) {
                0 => found.whole(c, root.cell)?,
                2 => found.partly(c, root.cell, key)?,
                _ => {}
            }
        }
        Ok(found)
    }

    fn meets(&self, min: [FpuF32; 3], max: [FpuF32; 3]) -> bool {
        (0..3).all(|i| self.min[i].le(max[i]) && min[i].le(self.max[i]))
    }

    /// The records of one node, from the heads of its lists (`[instances, patches, typed]`).
    fn node(&mut self, c: &mut Cpu, lists: [u32; 3]) -> R<()> {
        let [instances, patches, typed] = lists;
        if self.take == Take::All {
            let mut instance = instances;
            while instance != 0 {
                if self.meets_instance(c, instance)? {
                    self.instances.push(instance);
                }
                instance = rd32(c, instance);
            }
            let mut patch = patches;
            while patch != 0 {
                let min = rd_vec3(c, patch.wrapping_add(PATCH_MIN));
                let max = rd_vec3(c, patch.wrapping_add(PATCH_MAX));
                if self.meets(min, max) {
                    self.patches.push(patch);
                }
                patch = rd32(c, patch);
            }
        }
        let mut record = typed;
        while record != 0 {
            self.typed.push(record);
            record = rd32(c, record);
        }
        Ok(())
    }

    fn meets_instance(&self, c: &mut Cpu, instance: u32) -> R<bool> {
        let flags = rd32(c, instance.wrapping_add(INSTANCE_FLAGS));
        let (min_at, max_at) = if flags & FLAG_OWN_BOX != 0 {
            (
                instance.wrapping_add(INSTANCE_MIN),
                instance.wrapping_add(INSTANCE_MAX),
            )
        } else if flags & FLAG_OBJECT_BOX != 0 {
            let Some(at) = node_object_box(c, instance)? else {
                return Ok(false);
            };
            (at, at.wrapping_add(BOX_MAX))
        } else {
            return Ok(false);
        };
        let (min, max) = (rd_vec3(c, min_at), rd_vec3(c, max_at));
        Ok(self.meets(min, max))
    }

    /// A node and everything below it.
    fn whole(&mut self, c: &mut Cpu, node: u32) -> R<()> {
        let (children, lists) = read_cell(c, node, |n| (n.children, n.lists));
        self.node(c, lists)?;
        for child in children {
            if child != 0 {
                self.whole(c, child)?;
            }
        }
        Ok(())
    }

    /// The node of the cell `key`, and of the cells below it what the box touches.
    fn partly(&mut self, c: &mut Cpu, node: u32, key: Key) -> R<()> {
        let (children, lists) = read_cell(c, node, |n| (n.children, n.lists));
        self.node(c, lists)?;
        if key.level == LEAF_LEVEL {
            return Ok(());
        }
        let level = key.level.wrapping_sub(1);
        let size = cell_size(level);
        let first = [key.x << 1, key.y << 1, key.z << 1];
        let axes: [Halves; 3] =
            std::array::from_fn(|i| Halves::new(first[i], size, self.min[i], self.max[i]));
        for k in CHILD_ORDER {
            let half = [k >> 2 & 1, k >> 1 & 1, k & 1];
            let on_all = |of: fn(&Halves) -> [bool; 2]| {
                axes.iter().zip(half).all(|(axis, h)| of(axis)[h as usize])
            };
            if !on_all(|axis| axis.touched) {
                continue;
            }
            let child = children[k as usize];
            if child == 0 {
                continue;
            }
            if on_all(|axis| axis.covered) {
                self.whole(c, child)?;
            } else {
                let [x, y, z] = std::array::from_fn(|i| first[i].wrapping_add(half[i] as i32));
                self.partly(c, child, Key { level, x, y, z })?;
            }
        }
        Ok(())
    }
}

/// `void OverlapList_GatherAll(OverlapList* list, const float* box)` (0x332db8): fill the three
/// tables with what the box at `aabb` meets.
fn overlap_list_gather_all(c: &mut Cpu, list: u32, aabb: u32) -> R<()> {
    const NAME: &str = "OverlapList_GatherAll";
    let nash = c.object::<OverlapList>(list).nash;
    let deletions = read_hash(c, nash, |h| h.removals);
    let found = Gather::run(c, nash, aabb, Take::All)?;
    c.object::<OverlapList>(list).deletions = deletions;
    set_overlaps(c, list, OverlapKind::Instances, &found.instances, NAME)?;
    set_overlaps(c, list, OverlapKind::Patches, &found.patches, NAME)?;
    set_overlaps(c, list, OverlapKind::Typed, &found.typed, NAME)
}

/// `void OverlapList_GatherType2(OverlapList* list, const float* box)` (0x331450): fill the typed
/// table only.
fn overlap_list_gather_type2(c: &mut Cpu, list: u32, aabb: u32) -> R<()> {
    let nash = c.object::<OverlapList>(list).nash;
    let deletions = read_hash(c, nash, |h| h.removals);
    let found = Gather::run(c, nash, aabb, Take::TypedOnly)?;
    let l = c.object::<OverlapList>(list);
    l.deletions = deletions;
    l.instance_count = NOT_GATHERED;
    l.patch_count = NOT_GATHERED;
    let name = "OverlapList_GatherType2";
    set_overlaps(c, list, OverlapKind::Typed, &found.typed, name)
}

fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_overlap_list_gather_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = overlap_list_gather_all(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_overlap_list_gather_type2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = overlap_list_gather_type2(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0033_2db8,
        a_overlap_list_gather_all,
        "OverlapList_GatherAll",
    ),
    (
        0x0033_1450,
        a_overlap_list_gather_type2,
        "OverlapList_GatherType2",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aifwddiff::GP_CLASSIFY_MARGIN;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, hold_live, seed_count};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    const GATHER_ALL: u32 = 0x0033_2db8;
    const GATHER_TYPE2: u32 = 0x0033_1450;
    /// The gate word of the fake box test (the real body runs when it is off) and its magic.
    const GATE: u32 = DATA + 0x8260;
    const MAGIC: u32 = 0x5e0a_0026;

    const LIST: u32 = DATA + 0x1_0000;
    const BOX: u32 = DATA + 0x1_1000;
    const NASH: u32 = DATA + 0x1_1100;
    const VTABLE: u32 = DATA + 0x1_2000;
    const OBJECTS: u32 = DATA + 0x1_4000;
    const RECORDS: u32 = DATA + 0x2_0000;
    const NODES: u32 = DATA + 0x5_0000;
    const FULL: u32 = DATA + 0x6_0000;

    /// The methods of the objects: `hasBoundBox` answers from the object (the fake), `getBoundBox`
    /// is the object's address + 0x90.
    const HAS_BOX: u32 = 0x0036_0a10;
    const GET_BOX: u32 = 0x0036_1570;
    const SLOT_HAS_BOX: u32 = 0x160;
    const SLOT_GET_BOX: u32 = 0x168;
    const OBJECT_ANSWER: u32 = 0x80;
    /// The answer of an object whose method does not come back, and how many objects were asked.
    const UNWINDS: u64 = 0x5e0a_0027;
    const ASKED: u32 = GATE + 4;
    const OBJECT_BOX: u32 = 0x90;

    fn fake_has_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            let real = ssx3_ee::s12::f_00360a10__generated;
            return fall_back(c, prev_cell(fake_has_box), real);
        }
        let object = c.g[A0][0] as u32;
        let asked = c.bus.read32(ASKED);
        c.bus.write32(ASKED, asked + 1);
        c.g[V0][0] = c.bus.read64(object + OBJECT_ANSWER);
        let unwinds = c.g[V0][0] == UNWINDS;
        c.pc = if unwinds { 0 } else { c.g[RA][0] as u32 };
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// The fixture's tree: how much of it there is, and the box that is gathered.
    struct Tree {
        nodes: u32,
        records: u32,
        /// The instances, patches and typed records, no more than a list holds.
        listed: [u32; 3],
        /// The last chain of each kind: its first record and its length.
        last: [(u32, u32); 3],
        objects: u32,
        min: [f32; 3],
        max: [f32; 3],
    }

    impl Tree {
        /// A box that meets the query box, often only just, or fails one of the six compares.
        fn put_box(&self, c: &mut Cpu, r: &mut Rng, min_at: u32, max_at: u32) {
            let mut min: [f32; 3] =
                std::array::from_fn(|i| self.max[i] - pick(r, &[0.0, 1.0, 5000.0]));
            let mut max: [f32; 3] =
                std::array::from_fn(|i| self.min[i] + pick(r, &[0.0, 1.0, 5000.0]));
            let axis = r.next_u32() as usize % 3;
            match r.next_u32() % 4 {
                0 => min[axis] = self.max[axis] + 1.0,
                1 => max[axis] = self.min[axis] - 1.0,
                _ => {}
            }
            for i in 0..3 {
                c.bus.write32(min_at + 4 * i, min[i as usize].to_bits());
                c.bus.write32(max_at + 4 * i, max[i as usize].to_bits());
            }
        }

        /// A linked list of up to three records of one kind, now and then in front of another
        /// node's; `fix` fills one in.
        fn chain(
            &mut self,
            c: &mut Cpu,
            r: &mut Rng,
            kind: usize,
            fix: fn(&mut Tree, &mut Cpu, &mut Rng, u32),
        ) -> u32 {
            let room = [64, 64, 300][kind];
            let (mut head, mut len) = self.last[kind];
            if r.next_u32() % 8 != 0 || self.listed[kind] + len > room {
                (head, len) = (0, 0);
            }
            self.listed[kind] += len;
            for _ in 0..pick(r, &[0, 0, 0, 1, 1, 2, 3]) {
                if self.listed[kind] == room {
                    break;
                }
                self.listed[kind] += 1;
                len += 1;
                let at = RECORDS + 0x180 * self.records;
                self.records += 1;
                fill(c, r, at, 0x60);
                c.bus.write32(at, head);
                fix(self, c, r, at);
                head = at;
            }
            if len != 0 {
                self.last[kind] = (head, len);
            }
            head
        }

        fn instance(&mut self, c: &mut Cpu, r: &mut Rng, at: u32) {
            let any = r.next_u32();
            let flags = pick(r, &[0x20, 0x20, 0x40, 0x40, 0x60, 0, any]);
            c.bus.write32(at + INSTANCE_FLAGS, flags);
            self.put_box(c, r, at + INSTANCE_MIN, at + INSTANCE_MAX);
            let object = OBJECTS + 0x100 * (self.objects % 0x80);
            self.objects += 1;
            c.bus.write32(at + 0xc, object);
            c.bus.write32(object + 0xc, VTABLE);
            let answer = pick(r, &[0, 1, 1, 1, 1 << 32]);
            c.bus.write64(object + OBJECT_ANSWER, answer);
            let own = object + OBJECT_BOX;
            self.put_box(c, r, own, own + BOX_MAX);
        }

        /// A node and what is below it; `levels` more can follow.
        fn node(&mut self, c: &mut Cpu, r: &mut Rng, levels: i32) -> u32 {
            let at = NODES + 0x40 * self.nodes;
            self.nodes += 1;
            fill(c, r, at, 0x10);
            for k in 0..8 {
                let child = if levels > 0 && self.nodes < 0x400 && r.next_u32() % 4 != 0 {
                    self.node(c, r, levels - 1)
                } else {
                    0
                };
                c.bus.write32(at + 4 * k, child);
            }
            let instances = self.chain(c, r, 0, Tree::instance);
            let patches = self.chain(c, r, 1, |tree, c, r, at| {
                tree.put_box(c, r, at + PATCH_MIN, at + PATCH_MAX)
            });
            let typed = self.chain(c, r, 2, |_, _, _, _| {});
            c.bus.write32(at + NODE_INSTANCES, instances);
            c.bus.write32(at + NODE_PATCHES, patches);
            c.bus.write32(at + NODE_TYPED, typed);
            at
        }
    }

    /// Eight cells of 4096 or 8192 units around the origin and a box: on the inner sides of some of
    /// them, large enough to cover whole children, small, on the edge of a child, or on the far edge
    /// of one cell (the only box that takes a top-level cell whole).
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = GATHER_ALL;
        elf_image(c);
        // The cells' margin, small-data words of the executable: the classifier's, then those of the
        // old bodies below the two gathers (`0x339598`, `0x33b748`).
        c.bus.write32(GAME_GP - GP_CLASSIFY_MARGIN, MARGIN.0);
        for at in (0x2cfc..=0x2d40).step_by(4) {
            c.bus.write32(GAME_GP - at, MARGIN.0);
        }
        let slot = std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00360A10);
        hook(slot, fake_has_box, prev_cell(fake_has_box));
        c.bus.write32(GATE, MAGIC);
        let levels = 1 + (seed % 2) as i32;
        let size = cell_size(LEAF_LEVEL + levels);
        let half = f32::from_bits(size.0);
        let edge = f32::from_bits(((FpuF32::from_i32(1) + MARGIN) * size).0);
        let mut tree = Tree {
            nodes: 0,
            records: 0,
            listed: [0; 3],
            last: [(0, 0); 3],
            objects: 0,
            min: [0.0; 3],
            max: [0.0; 3],
        };
        for i in 0..3 {
            let (low, high) = match seed % 5 {
                0 => (edge, edge),
                1 => (-half * 1.1, half * 1.1),
                _ => {
                    let low = pick(&mut r, &[-1.3, -0.6, -0.1, 0.0, 0.1, 0.45, 0.6]) * half;
                    (low, low + pick(&mut r, &[0.0, 0.1, 0.8, 1.6]) * half)
                }
            };
            (tree.min[i], tree.max[i]) = (low, high);
        }
        if seed % 10 == 7 {
            // Ends exactly on the widened edge of a child in the first cell: it is not covered.
            let child = cell_size(LEAF_LEVEL + levels - 1);
            let edge = |at: FpuF32| f32::from_bits((at * child).0);
            let (low, high) = if seed % 20 == 7 {
                (edge(FpuF32::from_i32(-2) - MARGIN), -0.3 * half)
            } else {
                (-1.2 * half, edge(FpuF32::from_i32(-1) + MARGIN))
            };
            (tree.min, tree.max) = ([low; 3], [high; 3]);
        }
        if seed % 5 == 0 {
            // Along z the box may start anywhere in the cell.
            tree.min[2] = pick(&mut r, &[0.3 * half, edge]);
            if seed % 10 == 0 {
                tree.max[1] = half * 1.1;
            }
        }
        fill(c, &mut r, BOX, 8);
        for i in 0..3 {
            c.bus.write32(BOX + 4 * i, tree.min[i as usize].to_bits());
            c.bus
                .write32(BOX + BOX_MAX + 4 * i, tree.max[i as usize].to_bits());
        }

        fill(c, &mut r, VTABLE, 0x80);
        for (at, method) in [(SLOT_HAS_BOX, HAS_BOX), (SLOT_GET_BOX, GET_BOX)] {
            c.bus.write16(VTABLE + at, 0);
            c.bus.write32(VTABLE + at + 4, method);
        }
        fill(c, &mut r, NASH, 0x30);
        let mut root = 0;
        for k in 0..NASH_CELLS {
            let cell = NASH + NASH_CELL_SIZE * k;
            let sign = |bit: u32| if k >> bit & 1 != 0 { 0 } else { u32::MAX };
            for (i, v) in [(LEAF_LEVEL + levels) as u32, sign(2), sign(1), sign(0)]
                .into_iter()
                .enumerate()
            {
                c.bus.write32(cell + 4 * i as u32, v);
            }
            let node = if r.next_u32() % 5 == 0 {
                0
            } else {
                tree.node(c, &mut r, levels)
            };
            c.bus.write32(cell + NASH_CELL_NODE, node);
            if node != 0 && seed % 10 == 1 {
                // This box meets every cell: fill the typed table to its last entry.
                root = node;
            }
        }
        if root != 0 {
            let mut head = c.bus.read32(root + NODE_TYPED);
            for k in tree.listed[2]..512 {
                c.bus.write32(FULL + 0x10 * k, head);
                head = FULL + 0x10 * k;
            }
            c.bus.write32(root + NODE_TYPED, head);
        }

        fill(c, &mut r, LIST, OverlapList::SIZE / 4);
        c.bus.write32(LIST, NASH);
        hold_live::<OverlapList>(c, LIST);
        c.g[A0][0] = sx(LIST);
        c.g[A1][0] = sx(BOX);
    }

    /// The walk is one function here: of the old one's calls only those of the objects count, with
    /// what they read (the object).
    fn objects_only(_: &mut Cpu, call: &[u64; 7]) -> Map {
        if [HAS_BOX, GET_BOX].contains(&(call[0] as u32)) {
            Map::As([call[0], call[1], 0, 0, 0, 0, 0])
        } else {
            Map::Drop(0)
        }
    }

    #[test]
    fn overlap_list_gather_all_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00332db8__generated,
            a_overlap_list_gather_all,
            SEEDS,
            &setup,
            objects_only,
            &[],
        );
    }

    #[test]
    fn overlap_list_gather_type2_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00331450__generated,
            a_overlap_list_gather_type2,
            SEEDS,
            &|c, seed| {
                setup(c, seed);
                c.pc = GATHER_TYPE2;
            },
            objects_only,
            &[],
        );
    }

    /// An object's method that does not come back ends the walk: no later record is looked at, and
    /// the list keeps what it had.
    #[test]
    fn an_unwound_object_ends_the_walk() {
        let mut c = crate::difftest::fresh();
        setup(&mut c, 2);
        let (node, next) = (NODES, RECORDS + 0x180);
        fill(&mut c, &mut Rng(1), node, 0x10);
        for k in 0..8 {
            c.bus.write32(node + 4 * k, 0);
            c.bus
                .write32(NASH + NASH_CELL_SIZE * k + NASH_CELL_NODE, node);
        }
        for (at, next, object, answer) in [
            (RECORDS, next, OBJECTS, UNWINDS),
            (next, 0, OBJECTS + 0x100, 1),
        ] {
            c.bus.write32(at, next);
            c.bus.write32(at + INSTANCE_FLAGS, FLAG_OBJECT_BOX);
            c.bus.write32(at + 0xc, object);
            c.bus.write32(object + 0xc, VTABLE);
            c.bus.write64(object + OBJECT_ANSWER, answer);
        }
        c.bus.write32(node + NODE_INSTANCES, RECORDS);
        c.bus.write32(node + NODE_PATCHES, 0);
        c.bus.write32(node + NODE_TYPED, 0);
        c.bus.write32(ASKED, 0);
        c.object::<OverlapList>(LIST).instance_count = 7;
        assert!(overlap_list_gather_all(&mut c, LIST, BOX).is_err());
        assert_eq!(c.bus.read32(ASKED), 1);
        assert_eq!(c.object::<OverlapList>(LIST).instance_count, 7);
    }

    /// The fixture fills the tables, but not beyond their ends, and has every kind of cell.
    #[test]
    fn the_fixture_reaches_every_case() {
        let (mut classes, mut most, mut empty) = ([0; 3], [0; 3], [0; 3]);
        let mut twice = [0; 3];
        for seed in 0..seed_count(SEEDS) {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let min = rd_vec3(&mut c, BOX);
            let max = rd_vec3(&mut c, BOX + BOX_MAX);
            for k in 0..NASH_CELLS {
                let class = classify_box(&mut c, NASH + NASH_CELL_SIZE * k, min, max);
                classes[class as usize] += 1;
            }
            assert!(overlap_list_gather_all(&mut c, LIST, BOX).is_ok());
            let list = c.object::<OverlapList>(LIST);
            let tables: [(u32, &[u32]); 3] = [
                (list.instance_count, &list.instances),
                (list.patch_count, &list.patches),
                (list.typed_count, &list.typed),
            ];
            for (i, (count, table)) in tables.into_iter().enumerate() {
                most[i] = most[i].max(count);
                empty[i] += (count == 0) as u32;
                let mut entries = table[..count as usize].to_vec();
                entries.sort_unstable();
                entries.dedup();
                twice[i] += (entries.len() < count as usize) as u32;
            }
        }
        assert!(classes.iter().all(|&n| n > 5), "classes {classes:?}");
        assert!(
            most[0] >= 10 && most[1] >= 10 && most[2] == 512,
            "most {most:?}"
        );
        assert!(twice.iter().all(|&n| n > 5), "a record twice {twice:?}");
        assert!(empty.iter().all(|&n| n > 0), "empty {empty:?}");
    }
}
