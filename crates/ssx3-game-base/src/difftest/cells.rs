//! Trees of cells (`race::nash`) for the tests of the walks: the eight roots, their cells with
//! lists of items, boxes and points for them, and calls that change a tree while a walk is in it.

use super::{Rng, fill};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;

const ROOTS: u32 = 8;
pub const ROOT_SIZE: u32 = 0x14;
pub const ROOT_CELL: u32 = 0x10;
pub const INSTANCES: u32 = 0x20;
pub const PATCHES: u32 = 0x24;
pub const OTHERS: u32 = 0x28;
const CELL_SIZE: u32 = 0x40;
const MAX_CELLS: u32 = 0x100;
const ITEMS: u32 = 0x100;
/// The level whose cells have no children, and what a cell is widened by (0.2).
const LEAF_LEVEL: i32 = 11;
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);

pub fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
    of[r.next_u32() as usize % of.len()]
}

/// The margin again, for the generated bodies: each walk has small-data words of its own, below `gp`.
pub fn put_margins(c: &mut Cpu) {
    put_margins_below(c, super::GAME_GP);
}

/// [`put_margins`] for another `gp`.
pub fn put_margins_below(c: &mut Cpu, gp: u32) {
    for words in [
        0x2cc8..=0x2d40,
        0x2dfc..=0x2dfc,
        0x452c..=0x452c,
        0x6308..=0x631c,
        0x6e1c..=0x6e1c,
        0x7f74..=0x7f90,
    ] {
        for at in words.step_by(4) {
            c.bus.write32(gp - at, MARGIN.0);
        }
    }
}

/// Where the cell `at` begins and ends along one axis, widened, `levels` above the leaves.
fn span(levels: i32, at: i32) -> (f32, f32) {
    let size = FpuF32(((LEAF_LEVEL + levels + 127) as u32) << 23);
    let low = (FpuF32::from_i32(at) - MARGIN) * size;
    let high = (FpuF32::from_i32(at + 1) + MARGIN) * size;
    (f32::from_bits(low.0), f32::from_bits(high.0))
}

/// The root `k`, `levels` above the leaves, next to the origin on the side of its signs.
pub fn put_root(c: &mut Cpu, nash: u32, k: u32, levels: i32, cell: u32) {
    let sign = |bit: u32| if k >> bit & 1 != 0 { 0 } else { u32::MAX };
    let words = [
        (LEAF_LEVEL + levels) as u32,
        sign(2),
        sign(1),
        sign(0),
        cell,
    ];
    for (at, v) in (nash + ROOT_SIZE * k..).step_by(4).zip(words) {
        c.bus.write32(at, v);
    }
}

/// A box for eight roots: on the inner sides of some of them, large enough to cover whole children,
/// small, on the edge of a child, or on the far edge of one root (the only box that covers a root).
pub fn pick_box(r: &mut Rng, seed: u32, levels: i32) -> ([f32; 3], [f32; 3]) {
    let (half, edge) = ((1 << (LEAF_LEVEL + levels)) as f32, span(levels, 0).1);
    let (mut min, mut max) = ([0.0; 3], [0.0; 3]);
    for i in 0..3 {
        (min[i], max[i]) = match seed % 5 {
            0 => (edge, edge),
            1 => (-half * 1.1, half * 1.1),
            _ => {
                let low = pick(r, &[-1.3, -0.6, -0.1, 0.0, 0.1, 0.45, 0.6]) * half;
                (low, low + pick(r, &[0.0, 0.1, 0.8, 1.6]) * half)
            }
        };
    }
    if seed % 10 == 7 {
        // Ends exactly on the widened edge of a child in the first root: it is not covered.
        let child = span(levels - 1, -2);
        let (low, high) = if seed % 20 == 7 {
            (child.0, -0.3 * half)
        } else {
            (-1.2 * half, child.1)
        };
        (min, max) = ([low; 3], [high; 3]);
    }
    if seed % 5 == 0 {
        // Along z the box may start anywhere in the root.
        min[2] = pick(r, &[0.3 * half, edge]);
        if seed % 10 == 0 {
            max[1] = half * 1.1;
        }
    }
    (min, max)
}

/// A point for eight roots: in the middle of cells and on their widened edges, or outside.
pub fn pick_point(r: &mut Rng, levels: i32) -> [f32; 3] {
    let half = (1 << (LEAF_LEVEL + levels)) as f32;
    let (edge, inner) = (span(levels, 0).1, span(levels - 1, 0));
    std::array::from_fn(|_| {
        let at = [
            0.0,
            0.3 * half,
            0.55 * half,
            inner.0,
            inner.1,
            edge,
            1.3 * half,
        ];
        let v = pick(r, &at);
        if r.next_u32() % 2 == 0 { v } else { -v }
    })
}

/// Eight trees, at most `MAX_CELLS` cells of 0x40 bytes at `cells` and `ITEMS` items at `items`.
#[derive(Clone, Copy)]
pub struct Trees {
    pub nash: u32,
    pub cells: u32,
    pub items: u32,
    pub item_size: u32,
    count: u32,
}

impl Trees {
    /// Put the trees in RAM, `levels` below the roots. `item` fills in an item, except its first
    /// word, the next one.
    pub fn put(
        c: &mut Cpu,
        r: &mut Rng,
        levels: i32,
        [nash, cells, items, item_size]: [u32; 4],
        item: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) -> Trees {
        let mut trees = Trees {
            nash,
            cells,
            items,
            item_size,
            count: 0,
        };
        fill(c, r, nash, 0x2a);
        for i in 0..ITEMS {
            let at = trees.item(i);
            fill(c, r, at, item_size / 4);
            let next = trees.next(r, i);
            c.bus.write32(at, next);
            item(c, r, at);
        }
        for k in 0..ROOTS {
            let cell = if r.next_u32() % 5 == 0 || trees.count >= MAX_CELLS {
                0
            } else {
                trees.put_cell(c, r, levels)
            };
            put_root(c, nash, k, levels, cell);
        }
        // Also children of leaves, and a cell in two places.
        for _ in 0..3 {
            let (address, value) = trees.change(r);
            c.bus.write32(address, value);
        }
        trees
    }

    fn cell(&self, i: u32) -> u32 {
        self.cells + CELL_SIZE * i
    }

    fn item(&self, i: u32) -> u32 {
        if i < ITEMS {
            self.items + self.item_size * i
        } else {
            0
        }
    }

    fn head(&self, r: &mut Rng) -> u32 {
        match r.next_u32() % 3 {
            0 => self.item(r.next_u32() % ITEMS),
            _ => 0,
        }
    }

    /// The item after item `i`: none or a later one, so that no list is a ring.
    fn next(&self, r: &mut Rng, i: u32) -> u32 {
        match r.next_u32() % 2 {
            0 => self.item(i + 1 + r.next_u32() % 8),
            _ => 0,
        }
    }

    /// A cell and those below it, numbered from the top down.
    fn put_cell(&mut self, c: &mut Cpu, r: &mut Rng, levels: i32) -> u32 {
        let at = self.cell(self.count);
        self.count += 1;
        for k in 0..8 {
            let child = if levels > 0 && self.count < MAX_CELLS && r.next_u32() % 3 != 0 {
                self.put_cell(c, r, levels - 1)
            } else {
                0
            };
            c.bus.write32(at + 4 * k, child);
        }
        for list in [INSTANCES, PATCHES, OTHERS] {
            let item = self.head(r);
            c.bus.write32(at + list, item);
        }
        at
    }

    /// None or a cell of at least the number `from`, so that no cell is below itself.
    fn below(&self, r: &mut Rng, from: u32) -> u32 {
        let to = from + r.next_u32() % (self.count - from + 1);
        if to < self.count { self.cell(to) } else { 0 }
    }

    /// A change of the trees: a root's cell or a word of its key, a child, the head of a list, or an
    /// item's next one.
    fn change(&self, r: &mut Rng) -> (u32, u32) {
        let i = r.next_u32() % self.count.max(1);
        match r.next_u32() % 6 {
            5 => {
                let root = self.nash + ROOT_SIZE * (r.next_u32() % ROOTS);
                match r.next_u32() % 4 {
                    0 => (root, (LEAF_LEVEL + pick(r, &[0, 1, 2])) as u32),
                    axis => (root + 4 * axis, pick(r, &[0, 1, u32::MAX, u32::MAX - 1])),
                }
            }
            0 => {
                let root = self.nash + ROOT_SIZE * (r.next_u32() % ROOTS);
                (root + ROOT_CELL, self.below(r, 0))
            }
            1 | 2 if i < self.count => {
                let child = self.cell(i) + 4 * (r.next_u32() % 8);
                (child, self.below(r, i + 1))
            }
            3 => {
                let list = pick(r, &[INSTANCES, PATCHES, OTHERS]);
                (self.cell(i) + list, self.head(r))
            }
            _ => {
                let item = r.next_u32() % ITEMS;
                (self.item(item), self.next(r, item))
            }
        }
    }
}

/// What the calls of a walk do to the trees, at this address: how many calls there were, the call
/// that does not come back, then the changes (the call's number, an address, a value).
#[derive(Clone, Copy)]
pub struct Script(pub u32);

impl Script {
    /// Many, so that some are in the cells a walk is in.
    const CHANGES: u32 = 40;
    /// No walk of the fixture makes more calls than this.
    const FUSE: u32 = 4000;

    pub fn put(self, c: &mut Cpu, r: &mut Rng, seed: u32, trees: &Trees) {
        c.bus.write32(self.0, 0);
        let unwind = if seed % 6 == 5 {
            r.next_u32() % 12
        } else {
            u32::MAX
        };
        c.bus.write32(self.0 + 4, unwind);
        for i in 0..Script::CHANGES {
            let (address, value) = trees.change(r);
            let at = if seed % 3 == 0 {
                u32::MAX
            } else {
                r.next_u32() % 40
            };
            for (k, v) in (0..).zip([at, address, value]) {
                c.bus.write32(self.change(i) + 4 * k, v);
            }
        }
    }

    /// Only this change, by the first call, and every call comes back.
    pub fn put_one(self, c: &mut Cpu, change: Option<(u32, u32)>) {
        c.bus.write32(self.0, 0);
        c.bus.write32(self.0 + 4, u32::MAX);
        for i in 0..Script::CHANGES {
            c.bus.write32(self.change(i), u32::MAX);
        }
        if let Some((address, value)) = change {
            for (k, v) in (0..).zip([0, address, value]) {
                c.bus.write32(self.change(0) + 4 * k, v);
            }
        }
    }

    fn change(self, i: u32) -> u32 {
        self.0 + 8 + 12 * i
    }

    /// The end of a call: make its changes and go back, or not.
    pub fn end_call(self, c: &mut Cpu) {
        let n = self.calls(c);
        c.bus.write32(self.0, n + 1);
        for i in 0..Script::CHANGES {
            let [at, address, value] = [0, 4, 8].map(|k| c.bus.read32(self.change(i) + k));
            if at == n {
                c.bus.write32(address, value);
            }
        }
        let unwinds = n == c.bus.read32(self.0 + 4) || n == Script::FUSE;
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0] as u32;
        c.pc = if unwinds { 0xdead_0000 } else { ra };
    }

    pub fn calls(self, c: &mut Cpu) -> u32 {
        c.bus.read32(self.0)
    }
}

/// What the scripts did in the walks of a fixture.
#[derive(Default, Debug)]
pub struct Reached {
    silent: u32,
    long: u32,
    changed: u32,
    unwound: u32,
}

impl Reached {
    pub fn count(&mut self, c: &mut Cpu, script: Script) {
        let calls = script.calls(c);
        assert!(calls < Script::FUSE, "{calls} calls");
        self.silent += (calls == 0) as u32;
        self.long += (calls > 20) as u32;
        let changed = (0..Script::CHANGES).any(|i| c.bus.read32(script.change(i)) < calls);
        self.changed += changed as u32;
        self.unwound += (c.bus.read32(script.0 + 4) < calls) as u32;
    }

    pub fn check(&self) {
        let all = [self.silent, self.long, self.changed, self.unwound];
        assert!(all.iter().all(|&n| n > 5), "{self:?}");
    }
}
