//! The two gathers of an [`OverlapList`] the game uses (`src/intersect/worldsphtree.cpp`):
//! `OverlapList_GatherAll` for the riders and `OverlapList_GatherType2` for the lights.
//!
//! Both walk the spatial hash with a box (`cell_walk`), and the entries keep the order of the walk.
//!
//! The hash and its cells are typed (`ssx3_game_base::nash`: the count of removals through
//! `read_hash`, a cell through `read_cell`); the records are streamed data in guest RAM.
//!
//! Boxes: the box an object hands out (`getBoundBox`) is a `tBoundBox` keyed at its address
//! ([`box_corners`]: typed when one lives there). The query box comes by value to the cores
//! ([`overlap_list_gather_all_box`], [`overlap_list_gather_type2_box`]); the register entries read
//! it through a window, as it is a typed field of another object (a rider's `bounds_min/max`, a
//! light region's box). The instance's own box (`+0x60`/`+0x6c`) and the patch's (`+0x158`/
//! `+0x164`) are three-float records of the world data and stay guest.

use crate::call::Unwound;
use crate::cell_walk::touched_cells;
use crate::ps2f::FpuF32;
use crate::worldsphtree::{box_corners, node_object_box};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::nash::read_hash;
use ssx3_game_base::race::nash::{self, Cell};
use ssx3_game_base::race::{NOT_GATHERED, OverlapKind, OverlapList, set_overlaps};

type R<T> = Result<T, Unwound>;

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
#[cfg(test)]
const BOX_MAX: u32 = 0x10;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd_vec3(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    [0, 4, 8].map(|k| FpuF32(rd32(c, a.wrapping_add(k))))
}

/// Which records of a cell a walk takes.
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
    /// Walk the tree `nash` with the box `min`..`max`.
    fn run(c: &mut Cpu, nash: u32, min: [FpuF32; 3], max: [FpuF32; 3], take: Take) -> R<Gather> {
        let mut found = Gather {
            min,
            max,
            take,
            instances: Vec::new(),
            patches: Vec::new(),
            typed: Vec::new(),
        };
        touched_cells(c, nash, (min, max), &mut |c, at, cell| {
            found.cell(c, at, cell)
        })?;
        Ok(found)
    }

    fn meets(&self, min: [FpuF32; 3], max: [FpuF32; 3]) -> bool {
        (0..3).all(|i| self.min[i].le(max[i]) && min[i].le(self.max[i]))
    }

    /// The records of one cell. Whether an object was asked for its box.
    fn cell(&mut self, c: &mut Cpu, at: u32, mut cell: Cell) -> R<bool> {
        let mut asked = false;
        if self.take == Take::All {
            let mut instance = cell.instances;
            while instance != 0 {
                let flags = rd32(c, instance.wrapping_add(INSTANCE_FLAGS));
                asked |= flags & FLAG_OWN_BOX == 0 && flags & FLAG_OBJECT_BOX != 0;
                if self.meets_instance(c, instance, flags)? {
                    self.instances.push(instance);
                }
                instance = rd32(c, instance);
            }
            if asked {
                cell = nash::cell(c, at);
            }
            let mut patch = cell.patches;
            while patch != 0 {
                let min = rd_vec3(c, patch.wrapping_add(PATCH_MIN));
                let max = rd_vec3(c, patch.wrapping_add(PATCH_MAX));
                if self.meets(min, max) {
                    self.patches.push(patch);
                }
                patch = rd32(c, patch);
            }
        }
        let mut record = cell.others;
        while record != 0 {
            self.typed.push(record);
            record = rd32(c, record);
        }
        Ok(asked)
    }

    fn meets_instance(&self, c: &mut Cpu, instance: u32, flags: u32) -> R<bool> {
        let (min_at, max_at) = if flags & FLAG_OWN_BOX != 0 {
            (
                instance.wrapping_add(INSTANCE_MIN),
                instance.wrapping_add(INSTANCE_MAX),
            )
        } else if flags & FLAG_OBJECT_BOX != 0 {
            let Some(at) = node_object_box(c, instance)? else {
                return Ok(false);
            };
            let (min, max) = box_corners(c, at);
            return Ok(self.meets(min, max));
        } else {
            return Ok(false);
        };
        let (min, max) = (rd_vec3(c, min_at), rd_vec3(c, max_at));
        Ok(self.meets(min, max))
    }
}

/// The query box at `aabb`, read through a window: it is a typed field of another object (a
/// rider's `bounds_min`/`bounds_max`, a light region's box), or a `tBoundBox` (typed when one
/// lives there).
fn query_box(c: &mut Cpu, aabb: u32) -> ([FpuF32; 3], [FpuF32; 3]) {
    c.peek_at(&[aabb], |c| box_corners(c, aabb))
}

/// `void OverlapList_GatherAll(OverlapList* list, const float* box)` (0x332db8): fill the three
/// tables with what the box at `aabb` meets.
fn overlap_list_gather_all(c: &mut Cpu, list: u32, aabb: u32) -> R<()> {
    let (min, max) = query_box(c, aabb);
    overlap_list_gather_all_box(c, list, min, max)
}

/// `OverlapList_GatherAll` with the box by value (`min`, `max`: x, y and z of the corners): the
/// value core typed callers use with a box they hold (a rider's bounds).
pub fn overlap_list_gather_all_box(
    c: &mut Cpu,
    list: u32,
    min: [FpuF32; 3],
    max: [FpuF32; 3],
) -> R<()> {
    const NAME: &str = "OverlapList_GatherAll";
    let nash = c.object::<OverlapList>(list).nash;
    let deletions = read_hash(c, nash, |h| h.removals);
    let found = Gather::run(c, nash, min, max, Take::All)?;
    c.object::<OverlapList>(list).deletions = deletions;
    set_overlaps(c, list, OverlapKind::Instances, &found.instances, NAME)?;
    set_overlaps(c, list, OverlapKind::Patches, &found.patches, NAME)?;
    set_overlaps(c, list, OverlapKind::Typed, &found.typed, NAME)
}

/// `void OverlapList_GatherType2(OverlapList* list, const float* box)` (0x331450): fill the typed
/// table only.
fn overlap_list_gather_type2(c: &mut Cpu, list: u32, aabb: u32) -> R<()> {
    let (min, max) = query_box(c, aabb);
    overlap_list_gather_type2_box(c, list, min, max)
}

/// `OverlapList_GatherType2` with the box by value (the light region's box).
pub fn overlap_list_gather_type2_box(
    c: &mut Cpu,
    list: u32,
    min: [FpuF32; 3],
    max: [FpuF32; 3],
) -> R<()> {
    let nash = c.object::<OverlapList>(list).nash;
    let deletions = read_hash(c, nash, |h| h.removals);
    let found = Gather::run(c, nash, min, max, Take::TypedOnly)?;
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
    adapt(c, e_overlap_list_gather_all)
}

fn e_overlap_list_gather_all(c: &mut Cpu, a: &Args) -> Done {
    overlap_list_gather_all(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_overlap_list_gather_type2(c: &mut Cpu) {
    adapt(c, e_overlap_list_gather_type2)
}

fn e_overlap_list_gather_type2(c: &mut Cpu, a: &Args) -> Done {
    overlap_list_gather_type2(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// OverlapList_GatherAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_overlap_list_gather_all(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00332db8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_overlap_list_gather_all)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = overlap_list_gather_all(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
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
    use crate::aifwddiff::classify_box;
    use crate::difftest::cells::{INSTANCES, OTHERS, PATCHES, ROOT_CELL, ROOT_SIZE, pick};
    use crate::difftest::cells::{pick_box, put_margins, put_root};
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill, hold_live, seed_count};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::BoundBox;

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
    /// The word the method clears, 0 for none: a child or a list of the cell the object is in.
    const OBJECT_CLEARS: u32 = 0x88;
    /// The answer of an object whose method does not come back, and how many objects were asked.
    const UNWINDS: u64 = 0x5e0a_0027;
    const ASKED: u32 = GATE + 4;
    const OBJECT_BOX: u32 = 0x90;

    fn fake_has_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let object = c.g[A0][0] as u32;
        let asked = c.bus.read32(ASKED);
        c.bus.write32(ASKED, asked + 1);
        c.g[V0][0] = c.bus.read64(object + OBJECT_ANSWER);
        let cleared = c.bus.read32(object + OBJECT_CLEARS);
        if cleared != 0 {
            c.bus.write32(cleared, 0);
        }
        let unwinds = c.g[V0][0] == UNWINDS;
        c.pc = if unwinds { 0 } else { c.g[RA][0] as u32 };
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
        /// Whether objects clear words of their cells.
        changes: bool,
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
            c.bus.write32(object + OBJECT_CLEARS, 0);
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
            let first = self.objects;
            let instances = self.chain(c, r, 0, Tree::instance);
            for i in first..self.objects {
                if self.changes && r.next_u32() % 4 == 0 {
                    let object = OBJECTS + 0x100 * (i % 0x80);
                    let word = at + 4 * (r.next_u32() % 11);
                    c.bus.write32(object + OBJECT_CLEARS, word);
                }
            }
            let patches = self.chain(c, r, 1, |tree, c, r, at| {
                tree.put_box(c, r, at + PATCH_MIN, at + PATCH_MAX)
            });
            let typed = self.chain(c, r, 2, |_, _, _, _| {});
            c.bus.write32(at + INSTANCES, instances);
            c.bus.write32(at + PATCHES, patches);
            c.bus.write32(at + OTHERS, typed);
            at
        }
    }

    /// Eight cells of 4096 or 8192 units around the origin and a box.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = GATHER_ALL;
        elf_image(c);
        put_margins(c);
        let slot = 0x0036_0a10;
        hook(slot, fake_has_box);
        c.bus.write32(GATE, MAGIC);
        let levels = 1 + (seed % 2) as i32;
        let (min, max) = pick_box(&mut r, seed, levels);
        let mut tree = Tree {
            nodes: 0,
            records: 0,
            listed: [0; 3],
            last: [(0, 0); 3],
            objects: 0,
            // The seeds that fill the typed table keep their lists.
            changes: seed % 10 != 1,
            min,
            max,
        };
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
        for k in 0..nash::ROOTS {
            let node = if r.next_u32() % 5 == 0 {
                0
            } else {
                tree.node(c, &mut r, levels)
            };
            put_root(c, NASH, k, levels, node);
            if node != 0 && seed % 10 == 1 {
                // This box meets every cell: fill the typed table to its last entry.
                root = node;
            }
        }
        if root != 0 {
            let mut head = c.bus.read32(root + OTHERS);
            for k in tree.listed[2]..512 {
                c.bus.write32(FULL + 0x10 * k, head);
                head = FULL + 0x10 * k;
            }
            c.bus.write32(root + OTHERS, head);
        }

        fill(c, &mut r, LIST, OverlapList::SIZE / 4);
        c.bus.write32(LIST, NASH);
        hold_live::<OverlapList>(c, LIST);
        // Half the seeds: the objects' boxes are typed (`tBoundBox` at the address `getBoundBox`
        // answers), as the modifiers' constructors adopt them.
        if seed % 2 == 1 {
            for i in 0..tree.objects.min(0x80) {
                hold_live::<BoundBox>(c, OBJECTS + 0x100 * i + OBJECT_BOX);
            }
        }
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
        fakes::boundary_mapped(a_overlap_list_gather_all, SEEDS, &setup, objects_only, &[]);
    }

    #[test]
    fn overlap_list_gather_type2_boundary() {
        fakes::boundary_mapped(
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

    /// The query box (the fixture's, in guest RAM) read here and handed to the value core.
    fn a_gather_all_box(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (list, aabb) = (arg(c, 0), arg(c, 1));
        let (min, max) = (rd_vec3(c, aabb), rd_vec3(c, aabb + BOX_MAX));
        let r = overlap_list_gather_all_box(c, list, min, max);
        done(c, ra, r);
    }

    /// The same for `OverlapList_GatherType2`'s value core.
    fn a_gather_type2_box(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (list, aabb) = (arg(c, 0), arg(c, 1));
        let (min, max) = (rd_vec3(c, aabb), rd_vec3(c, aabb + BOX_MAX));
        let r = overlap_list_gather_type2_box(c, list, min, max);
        done(c, ra, r);
    }

    /// The value cores against the entries they were cut from: the same walks and tables.
    #[test]
    fn overlap_list_gather_all_box_boundary() {
        fakes::boundary_mapped(a_gather_all_box, SEEDS, &setup, objects_only, &[]);
    }

    #[test]
    fn overlap_list_gather_type2_box_boundary() {
        fakes::boundary_mapped(
            a_gather_type2_box,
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
            c.bus.write32(NASH + ROOT_SIZE * k + ROOT_CELL, node);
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
            c.bus.write32(object + OBJECT_CLEARS, 0);
        }
        c.bus.write32(node + INSTANCES, RECORDS);
        c.bus.write32(node + PATCHES, 0);
        c.bus.write32(node + OTHERS, 0);
        c.bus.write32(ASKED, 0);
        c.object::<OverlapList>(LIST).instance_count = 7;
        assert!(overlap_list_gather_all(&mut c, LIST, BOX).is_err());
        assert_eq!(c.bus.read32(ASKED), 1);
        assert_eq!(c.object::<OverlapList>(LIST).instance_count, 7);
    }

    /// An object's method takes a child out of the cell the walk is in: the child is not visited.
    #[test]
    fn a_child_that_an_object_clears_is_not_visited() {
        let clear = |clears: u32| {
            move |c: &mut Cpu, _: u32| {
                setup(c, 2);
                let (node, child) = (NODES, NODES + 0x40);
                for word in 0..32 {
                    c.bus.write32(node + 4 * word, 0);
                }
                for k in 0..nash::ROOTS {
                    put_root(c, NASH, k, 1, if k == 7 { node } else { 0 });
                }
                for (at, v) in (BOX..)
                    .step_by(4)
                    .zip([10.0f32; 4].into_iter().chain([20.0; 4]))
                {
                    c.bus.write32(at, v.to_bits());
                }
                c.bus.write32(node, child);
                c.bus.write32(child + PATCHES, RECORDS + 0x180);
                c.bus.write32(node + INSTANCES, RECORDS);
                for record in [RECORDS, RECORDS + 0x180] {
                    c.bus.write32(record, 0);
                    c.bus.write32(record + INSTANCE_FLAGS, FLAG_OBJECT_BOX);
                    c.bus.write32(record + 0xc, OBJECTS);
                    for axis in 0..3 {
                        c.bus.write32(record + PATCH_MIN + 4 * axis, 0);
                        c.bus
                            .write32(record + PATCH_MAX + 4 * axis, 100f32.to_bits());
                    }
                }
                c.bus.write32(OBJECTS + 0xc, VTABLE);
                c.bus.write64(OBJECTS + OBJECT_ANSWER, 0);
                c.bus.write32(OBJECTS + OBJECT_CLEARS, clears);
            }
        };
        for (clears, patches) in [(0, 1), (NODES, 0)] {
            let setup = clear(clears);
            fakes::boundary_mapped(a_overlap_list_gather_all, 1, &setup, objects_only, &[]);
            let mut c = crate::difftest::fresh();
            setup(&mut c, 0);
            a_overlap_list_gather_all(&mut c);
            assert_eq!(c.object::<OverlapList>(LIST).patch_count, patches);
        }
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
            for k in 0..nash::ROOTS {
                let class = classify_box(&mut c, NASH + ROOT_SIZE * k, min, max);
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
