//! The walks of the spatial hash that collide a query with what is in the cells it touches
//! (`src/intersect/worldsphtree.cpp`): `Nash_CollideVolume` and `Nash_CollideObjects` with a box,
//! `Nash_ProbeVertical` (`worldsphtree_14`) with a column. The gathers of an overlap list
//! (`overlap_gather`) share the walk of a box.
//!
//! A cell's own items come before those of its children. The collision functions are game code:
//! after one the walk reads the cell again, and the next item only then. So it does with the key of
//! a root, and with the point of a column before each cell. The corners of a box are read once.
//!
//! The hash and its cells are typed (`ssx3_game_base::nash`): a root (its key and cell) and the
//! collision cache through `read_hash`, a cell through `read_cell`, each once per read above.

use crate::abi::{arg, set_ret};
use crate::aifwddiff::{Key, cell_size, classify_key};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_hash;
use ssx3_game_base::race::nash::{self, Cell};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// `Cell_CollideInstance(context, patch)`, `Cell_CollideObject(context, instance)` and
/// `Cell_CollideObjectEx(context, instance)`.
const COLLIDE_PATCH: u32 = 0x0033_5960;
const COLLIDE_INSTANCE: u32 = 0x0033_5b90;
const COLLIDE_OBJECT: u32 = 0x0033_6d40;

/// The level whose cells have no children.
pub const LEAF_LEVEL: i32 = 11;
/// What a cell is widened by, in cells (0.2).
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);
/// The orders the children are visited in: neighbours share a face.
const BOX_ORDER: [usize; 8] = [0, 1, 3, 2, 6, 7, 5, 4];
pub const POINT_ORDER: [usize; 8] = [0, 4, 6, 2, 3, 7, 5, 1];

/// The corners of a query's box, each a vector.
const QUERY_MAX: u32 = 0x20;
const QUERY_MIN: u32 = 0x30;
/// The lent context of the two entry points (the old frame's size): the context the collision
/// functions read, then the count.
const FRAME: u32 = 0x100;
const FRAME_COUNT: u32 = 0x40;

/// Two corners.
pub type Box3 = ([FpuF32; 3], [FpuF32; 3]);

/// The half of a cell that child `k` is in, along x, y and z.
fn halves(k: usize) -> [usize; 3] {
    [k >> 2 & 1, k >> 1 & 1, k & 1]
}

/// The key of child `k`.
pub fn child_key(key: Key, k: usize) -> Key {
    let [x, y, z] = halves(k).map(|half| half as i32);
    Key {
        level: key.level.wrapping_sub(1),
        x: key.x << 1 | x,
        y: key.y << 1 | y,
        z: key.z << 1 | z,
    }
}

/// The key and the cell of root `k` of the hash, as they are now.
pub fn root_now(c: &mut Cpu, nash: u32, k: u32) -> (Key, u32) {
    let root = read_hash(c, nash, |h| h.roots[k as usize]);
    let [x, y, z] = root.xyz;
    let key = Key {
        level: root.level,
        x,
        y,
        z,
    };
    (key, root.cell)
}

/// The key of a cell after game code was called: that of a root is in the hash (`root`: the hash
/// and the root's number), and the code can have changed it. The keys of the cells below are the
/// walk's own.
fn key_now(c: &mut Cpu, key: Key, root: Option<(u32, u32)>) -> Key {
    root.map_or(key, |(nash, k)| root_now(c, nash, k).0)
}

/// From where to where a cell of the length `size` goes along one axis, widened.
fn span(size: FpuF32, at: i32) -> (FpuF32, FpuF32) {
    let low = FpuF32::from_i32(at) - MARGIN;
    let high = FpuF32::from_i32(at.wrapping_add(1)) + MARGIN;
    (low * size, high * size)
}

/// Where a cell begins and ends along x, y and z, widened.
pub fn widened(key: Key) -> [(FpuF32, FpuF32); 3] {
    let size = cell_size(key.level);
    [key.x, key.y, key.z].map(|at| span(size, at))
}

/// The two halves of a cell along one axis, against a box.
struct Halves {
    touched: [bool; 2],
    covered: [bool; 2],
}

impl Halves {
    /// `at` is the cell's coordinate, `size` the length of a half.
    fn new(at: i32, size: FpuF32, min: FpuF32, max: FpuF32) -> Halves {
        let spans = [0, 1].map(|half| span(size, at << 1 | half));
        Halves {
            touched: spans.map(|(low, high)| min.lt(high) && low.lt(max)),
            covered: spans.map(|(low, high)| min.lt(low) && high.lt(max)),
        }
    }
}

/// A walk of the cells a box touches; `visit` as for [`touched_cells`].
struct BoxWalk<'a, F> {
    min: [FpuF32; 3],
    max: [FpuF32; 3],
    visit: &'a mut F,
}

impl<F: FnMut(&mut Cpu, u32, Cell) -> R<bool>> BoxWalk<'_, F> {
    /// The cell at `at` and every one below it. Whether game code was called.
    fn whole(&mut self, c: &mut Cpu, at: u32) -> R<bool> {
        let mut cell = nash::cell(c, at);
        let mut called = (self.visit)(c, at, cell)?;
        if called {
            cell = nash::cell(c, at);
        }
        for k in 0..8 {
            if cell.children[k] != 0 && self.whole(c, cell.children[k])? {
                called = true;
                cell = nash::cell(c, at);
            }
        }
        Ok(called)
    }

    /// The cell at `at`, and of those below it what the box touches; `root` as for [`key_now`].
    /// Whether game code was called.
    fn partly(&mut self, c: &mut Cpu, at: u32, mut key: Key, root: Option<(u32, u32)>) -> R<bool> {
        let mut cell = nash::cell(c, at);
        let mut called = (self.visit)(c, at, cell)?;
        if called {
            cell = nash::cell(c, at);
            key = key_now(c, key, root);
        }
        if key.level == LEAF_LEVEL {
            return Ok(called);
        }
        let size = cell_size(key.level.wrapping_sub(1));
        let from = [key.x, key.y, key.z];
        let axes: [Halves; 3] =
            std::array::from_fn(|i| Halves::new(from[i], size, self.min[i], self.max[i]));
        for k in BOX_ORDER {
            let on_all = |of: fn(&Halves) -> [bool; 2]| {
                axes.iter()
                    .zip(halves(k))
                    .all(|(axis, half)| of(axis)[half])
            };
            let child = cell.children[k];
            if child == 0 || !on_all(|axis| axis.touched) {
                continue;
            }
            let below = if on_all(|axis| axis.covered) {
                self.whole(c, child)?
            } else {
                self.partly(c, child, child_key(key, k), None)?
            };
            if below {
                called = true;
                cell = nash::cell(c, at);
            }
        }
        Ok(called)
    }
}

/// Give `visit` every cell of the hash that the box touches, with its address. It answers whether
/// it called game code.
pub fn touched_cells(
    c: &mut Cpu,
    nash: u32,
    (min, max): Box3,
    visit: &mut impl FnMut(&mut Cpu, u32, Cell) -> R<bool>,
) -> R<()> {
    let mut walk = BoxWalk { min, max, visit };
    for k in 0..nash::ROOTS {
        let (key, cell) = root_now(c, nash, k);
        if cell == 0 {
            continue;
        }
        match classify_key(c, key, min, max) {
            0 => walk.whole(c, cell)?,
            2 => walk.partly(c, cell, key, Some((nash, k)))?,
            _ => false,
        };
    }
    Ok(())
}

/// A walk of the cells that hold a point; the fields as for [`cells_at`].
struct PointWalk<'a, P, F> {
    point: P,
    visit: &'a mut F,
}

impl<const N: usize, P, F> PointWalk<'_, P, F>
where
    P: Fn(&mut Cpu) -> [FpuF32; N],
    F: FnMut(&mut Cpu, u32, Cell) -> R<bool>,
{
    fn holds(&self, c: &mut Cpu, key: Key) -> bool {
        let point = (self.point)(c);
        let mut axes = widened(key).into_iter().zip(point);
        axes.all(|((low, high), v)| !v.lt(low) && !high.lt(v))
    }

    /// The cell at `at` and those below it, if they hold the point; `root` as for [`key_now`].
    /// Whether game code was called.
    fn cell(&mut self, c: &mut Cpu, at: u32, mut key: Key, root: Option<(u32, u32)>) -> R<bool> {
        if !self.holds(c, key) {
            return Ok(false);
        }
        let mut cell = nash::cell(c, at);
        let mut called = (self.visit)(c, at, cell)?;
        if called {
            cell = nash::cell(c, at);
            key = key_now(c, key, root);
        }
        if key.level == LEAF_LEVEL {
            return Ok(called);
        }
        for k in POINT_ORDER {
            let child = cell.children[k];
            if child != 0 && self.cell(c, child, child_key(key, k), None)? {
                called = true;
                cell = nash::cell(c, at);
            }
        }
        Ok(called)
    }
}

/// Give `visit` every cell of the hash, widened, that holds the point, as [`touched_cells`] does.
/// Of two coordinates it is every cell in the point's column. `point` is asked for each cell: game
/// code can move it.
pub fn cells_at<const N: usize>(
    c: &mut Cpu,
    nash: u32,
    point: impl Fn(&mut Cpu) -> [FpuF32; N],
    visit: &mut impl FnMut(&mut Cpu, u32, Cell) -> R<bool>,
) -> R<()> {
    let mut walk = PointWalk { point, visit };
    for k in 0..nash::ROOTS {
        let (key, cell) = root_now(c, nash, k);
        if cell != 0 {
            walk.cell(c, cell, key, Some((nash, k)))?;
        }
    }
    Ok(())
}

/// Give each item of a list to a collision function.
fn collide_list(c: &mut Cpu, mut item: u32, context: u32, with: u32) -> R<()> {
    while item != 0 {
        gcall(c, with, [context, item])?;
        item = c.bus.read32(item);
    }
    Ok(())
}

/// Collide a cell's patches, then its instances.
fn collide_cell(c: &mut Cpu, at: u32, mut cell: Cell, context: u32) -> R<bool> {
    let patches = cell.patches != 0;
    if patches {
        collide_list(c, cell.patches, context, COLLIDE_PATCH)?;
        cell = nash::cell(c, at);
    }
    collide_list(c, cell.instances, context, COLLIDE_INSTANCE)?;
    Ok(patches || cell.instances != 0)
}

/// Collide what is above and below the point at `pos`.
pub(crate) fn collide_column(c: &mut Cpu, nash: u32, pos: u32, context: u32) -> R<()> {
    let column = |c: &mut Cpu| [0, 4].map(|axis| FpuF32(c.bus.read32(pos.wrapping_add(axis))));
    cells_at(c, nash, column, &mut |c, at, cell| {
        collide_cell(c, at, cell, context)
    })
}

/// Collide a query's box with the cells it touches: `collide` gets each with its address and the
/// context. The result is the number of records filled.
///
/// `args` are the query, the records, how many there is room for, and a word handed on.
fn collide_box(
    c: &mut Cpu,
    nash: u32,
    args: [u32; 4],
    collide: fn(&mut Cpu, u32, Cell, u32) -> R<bool>,
) -> R<u32> {
    let [query, records, room, last] = args;
    let cache = read_hash(c, nash, |h| h.fwd_diff_cache);
    let mut corner = |at: u32| {
        let v = c.bus.read128(query.wrapping_add(at));
        [0, 32, 64].map(|bit| FpuF32((v >> bit) as u32))
    };
    let bounds = (corner(QUERY_MIN), corner(QUERY_MAX));
    // The context is lent to the collision functions (they read it and fill the records and
    // the count through it); the count is read once after the walk.
    lend(c, FRAME, |c, context| {
        let count = context.wrapping_add(FRAME_COUNT);
        let words = [query, records, room, count, last, cache];
        for (at, v) in (context..).step_by(4).zip(words) {
            c.bus.write32(at, v);
        }
        c.bus.write32(count, 0);
        touched_cells(c, nash, bounds, &mut |c, at, cell| {
            collide(c, at, cell, context)
        })?;
        Ok(c.bus.read32(count))
    })
}

/// `int Nash_CollideVolume(Nash* nash, Query* query, Record* records, int room, int hint)`
/// (0x335d78): collide the query with the patches and the instances its box touches.
fn nash_collide_volume(c: &mut Cpu, nash: u32, args: [u32; 4]) -> R<u32> {
    collide_box(c, nash, args, collide_cell)
}

/// `int Nash_CollideObjects(Nash* nash, Query* query, Record* records, int room, int ridable)`
/// (0x336f30): collide the query with the instances its box touches.
fn nash_collide_objects(c: &mut Cpu, nash: u32, args: [u32; 4]) -> R<u32> {
    collide_box(c, nash, args, |c, _, cell, context| {
        collide_list(c, cell.instances, context, COLLIDE_OBJECT)?;
        Ok(cell.instances != 0)
    })
}

fn entry(c: &mut Cpu, f: fn(&mut Cpu, u32, [u32; 4]) -> R<u32>) {
    let ra = c.g[RA][0];
    let args = [1, 2, 3, 4].map(|i| arg(c, i));
    if let Ok(count) = f(c, arg(c, 0), args) {
        set_ret(c, count);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_nash_collide_volume(c: &mut Cpu) {
    entry(c, nash_collide_volume);
}

fn a_nash_collide_objects(c: &mut Cpu) {
    entry(c, nash_collide_objects);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0033_5d78, a_nash_collide_volume, "Nash_CollideVolume"),
    (0x0033_6f30, a_nash_collide_objects, "Nash_CollideObjects"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aifwddiff::classify_box;
    use crate::difftest::cells::{INSTANCES, put_margins, put_root};
    use crate::difftest::cells::{Reached, Script, Trees, pick, pick_box, pick_point};
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image, fill, seed_count};
    use crate::worldsphtree_14;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 400;
    const COLLIDE_VOLUME: u32 = 0x0033_5d78;
    const COLLIDE_OBJECTS: u32 = 0x0033_6f30;
    const PROBE_VERTICAL: u32 = 0x0033_69d8;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8280;
    const MAGIC: u32 = 0x5e0a_0028;

    /// A digest of what the calls read, and what they do to the trees.
    const DIGEST: u32 = DATA + 0x1_0800;
    const SCRIPT: Script = Script(DATA + 0x1_0900);
    const NASH: u32 = DATA + 0x1_0000;
    const QUERY: u32 = DATA + 0x1_0100;
    const OUT: u32 = DATA + 0x1_0200;
    const RECORDS: u32 = DATA + 0x1_1000;
    const RECORD_SIZE: u32 = 0x80;
    const ITEMS: u32 = DATA + 0x2_0000;
    const ITEM_SIZE: u32 = 0x10;
    const CELLS: u32 = DATA + 0x3_0000;

    /// A collision function, `which` of the three: it reads the context and adds up to two records.
    fn collide(c: &mut Cpu, which: u32) {
        let (context, item) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let mut digest = c.bus.read32(DIGEST);
        // For objects the old body leaves out the last word, the collision cache.
        for word in 0..if which == 3 { 5 } else { 6 } {
            digest = digest.rotate_left(5) ^ c.bus.read32(context + 4 * word);
        }
        let [records, room, count_at] = [4, 8, 12].map(|at| c.bus.read32(context + at));
        let count = c.bus.read32(count_at);
        digest = (digest ^ count ^ which << 30 ^ item).wrapping_mul(0x0100_0193);
        c.bus.write32(DIGEST, digest);
        let new = (count + item / ITEM_SIZE % 3).min(room.max(count));
        for i in count..new {
            let record = records + RECORD_SIZE * i;
            for (at, v) in [(0, item), (8, i << 20), (0x50, 0), (0x54, 0)] {
                c.bus.write32(record + at, v);
            }
        }
        c.bus.write32(count_at, new);
        c.g[V0][0] = 0x5eed_0000_dead_beef;
        SCRIPT.end_call(c);
    }

    macro_rules! fakes {
        ($($name:ident $slot:ident $gen:ident $which:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::s11::$gen);
                    }
                    collide(c, $which)
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s11::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fakes! {
        fake_patch OVERRIDE_00335960 f_00335960__generated 1;
        fake_instance OVERRIDE_00335B90 f_00335b90__generated 2;
        fake_object OVERRIDE_00336D40 f_00336d40__generated 3;
    }

    /// Eight trees, a query with a box or a position, and the changes the calls make.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        elf_image(c);
        put_margins(c);
        worldsphtree_14::tests::put_range(c);
        arm(c);
        let levels = 1 + (seed % 2) as i32;
        let at = [NASH, CELLS, ITEMS, ITEM_SIZE];
        let trees = Trees::put(c, &mut r, levels, at, &|_, _, _| {});
        SCRIPT.put(c, &mut r, seed, &trees);
        c.bus.write32(DIGEST, 0);

        fill(c, &mut r, QUERY, 0x10);
        fill(c, &mut r, RECORDS, 64 * RECORD_SIZE / 4);
        let hint = r.next_u32();
        let mut put = |at: u32, v: [f32; 3]| {
            for (word, v) in (at..).step_by(4).zip(v) {
                c.bus.write32(word, v.to_bits());
            }
        };
        let args = if entry == PROBE_VERTICAL {
            put(QUERY, pick_point(&mut r, levels));
            [NASH, QUERY, OUT, OUT + 0x10, hint]
        } else {
            let (min, max) = pick_box(&mut r, seed, levels);
            put(QUERY + QUERY_MIN, min);
            put(QUERY + QUERY_MAX, max);
            [NASH, QUERY, RECORDS, pick(&mut r, &[0, 1, 5, 64]), hint]
        };
        for (reg, v) in [A0, A1, A2, A3, T0].into_iter().zip(args) {
            c.g[reg][0] = sx(v);
        }
    }

    /// The walk is one function here: of the old one's calls only the collisions count.
    fn collisions_only(_: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] as u32 {
            COLLIDE_PATCH | COLLIDE_INSTANCE | COLLIDE_OBJECT => {
                Map::As([call[0], call[1], call[2], 0, 0, 0, 0])
            }
            _ => Map::Drop(0),
        }
    }

    fn compare(entry: u32, old: GuestFn, new: GuestFn) {
        let setup = |c: &mut Cpu, seed| setup(c, seed, entry);
        let frames = [worldsphtree_14::walk_frames()];
        fakes::boundary_mapped(old, new, SEEDS, &setup, collisions_only, &frames);
    }

    fn probe_vertical() -> GuestFn {
        let mut rows = worldsphtree_14::TYPED.iter();
        rows.find(|row| row.0 == PROBE_VERTICAL).unwrap().1
    }

    #[test]
    fn nash_collide_volume_boundary() {
        let old = ssx3_ee::s11::f_00335d78__generated;
        compare(COLLIDE_VOLUME, old, a_nash_collide_volume);
    }

    #[test]
    fn nash_collide_objects_boundary() {
        let old = ssx3_ee::s11::f_00336f30__generated;
        compare(COLLIDE_OBJECTS, old, a_nash_collide_objects);
    }

    #[test]
    fn nash_probe_vertical_walk() {
        let old = ssx3_ee::s11::f_003369d8__generated;
        compare(PROBE_VERTICAL, old, probe_vertical());
    }

    /// The root at the origin alone, with one instance in its cell and one in its child there, and
    /// the query in both; the first collision makes the change.
    fn change_after_the_first(c: &mut Cpu, entry: u32, change: Option<(u32, u32)>) {
        setup(c, 0, entry);
        let (cell, child) = (CELLS, CELLS + 0x40);
        for k in 0..nash::ROOTS {
            put_root(c, NASH, k, 1, if k == LAST { cell } else { 0 });
        }
        for (at, item) in [(cell, ITEMS), (child, ITEMS + ITEM_SIZE)] {
            for word in 0..11 {
                c.bus.write32(at + 4 * word, 0);
            }
            c.bus.write32(at + INSTANCES, item);
            c.bus.write32(item, 0);
        }
        c.bus.write32(cell, child);
        SCRIPT.put_one(c, change);
        let near = [10.0f32, 20.0].map(f32::to_bits);
        for axis in [0, 4, 8] {
            if entry == PROBE_VERTICAL {
                c.bus.write32(QUERY + axis, near[0]);
            } else {
                c.bus.write32(QUERY + QUERY_MIN + axis, near[0]);
                c.bus.write32(QUERY + QUERY_MAX + axis, near[1]);
            }
        }
    }

    /// The number of the root at the origin, on the upper side of each axis.
    const LAST: u32 = 7;

    /// How many collisions there are with this change, as in the old body.
    fn collisions(entry: u32, old: GuestFn, new: GuestFn, change: Option<(u32, u32)>) -> u32 {
        let setup = |c: &mut Cpu, _| change_after_the_first(c, entry, change);
        let frames = [worldsphtree_14::walk_frames()];
        fakes::boundary_mapped(old, new, 1, &setup, collisions_only, &frames);
        let mut c = crate::difftest::fresh();
        setup(&mut c, 0);
        new(&mut c);
        SCRIPT.calls(&mut c)
    }

    /// A collision can change the key of the root whose cell the walk is in: at the lowest level the
    /// children do not count, and elsewhere they are in another place.
    #[test]
    fn the_key_of_a_root_is_read_again_after_its_items() {
        let key = nash::root_key(NASH, LAST);
        for (entry, old, new) in [
            (
                COLLIDE_VOLUME,
                ssx3_ee::s11::f_00335d78__generated as GuestFn,
                a_nash_collide_volume as GuestFn,
            ),
            (
                COLLIDE_OBJECTS,
                ssx3_ee::s11::f_00336f30__generated,
                a_nash_collide_objects,
            ),
            (
                PROBE_VERTICAL,
                ssx3_ee::s11::f_003369d8__generated,
                probe_vertical(),
            ),
        ] {
            let calls = |change| collisions(entry, old, new, change);
            assert_eq!(calls(None), 2);
            assert_eq!(calls(Some((key, LEAF_LEVEL as u32))), 1);
            assert_eq!(calls(Some((key + 4, 5))), 1);
            assert_eq!(calls(Some((key + 8, 5))), 1);
            // A column has no height.
            let column = entry == PROBE_VERTICAL;
            assert_eq!(calls(Some((key + 12, 5))), if column { 2 } else { 1 });
        }
    }

    /// A collision can move the point of a probe out of the cells that are still to come.
    #[test]
    fn the_point_of_a_probe_is_read_for_each_cell() {
        let old = ssx3_ee::s11::f_003369d8__generated;
        let calls = |change| collisions(PROBE_VERTICAL, old, probe_vertical(), change);
        let away = 1e6f32.to_bits();
        assert_eq!(calls(Some((QUERY, away))), 1);
        assert_eq!(calls(Some((QUERY + 4, away))), 1);
        assert_eq!(calls(Some((QUERY + 8, away))), 2);
    }

    /// The fixture has every kind of root for a box, long walks and short ones, and calls that
    /// change the trees while a walk is in them.
    #[test]
    fn the_fixture_reaches_every_case() {
        for (entry, walk) in [
            (COLLIDE_VOLUME, a_nash_collide_volume as GuestFn),
            (COLLIDE_OBJECTS, a_nash_collide_objects),
            (PROBE_VERTICAL, probe_vertical()),
        ] {
            let (mut classes, mut reached) = ([0; 3], Reached::default());
            for seed in 0..seed_count(SEEDS) {
                let mut c = crate::difftest::fresh();
                setup(&mut c, seed, entry);
                let [min, max] = [QUERY_MIN, QUERY_MAX]
                    .map(|at| [0, 4, 8].map(|k| FpuF32(c.bus.read32(QUERY + at + k))));
                for k in 0..nash::ROOTS {
                    let key = nash::root_key(NASH, k);
                    classes[classify_box(&mut c, key, min, max) as usize] += 1;
                }
                walk(&mut c);
                reached.count(&mut c, SCRIPT);
            }
            assert!(
                entry == PROBE_VERTICAL || classes.iter().all(|&n| n > 5),
                "classes {classes:?}"
            );
            reached.check();
        }
    }
}
