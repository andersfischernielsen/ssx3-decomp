//! `worldsphtree` (the world's cell tree), native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-5`): `Cell_CollideVolumeRecursive`, the walk that collides a
//! box volume with the instances and objects of a tree node and of the children of its cell the
//! box touches.
//!
//! The tree nodes are typed cells (`ssx3_game_base::nash::NashCell`: eight child pointers, the
//! object and instance list heads), each word read through `read_cell` where the old body read it
//! (a callee may change the node between two reads). The list items (the `next` link), the cell
//! (level and three coordinates: a root of the typed hash for the first call, which the caller
//! peeks) and the box (minimum and maximum floats) stay in guest RAM where the register-level
//! callers and callees read them, through the named offsets below. The child cell handed to the
//! recursion lives in a scratch frame of the
//! old body's size (`0xe0`), so the address the callee gets is the old body's; the coordinate
//! step between two children is a read-modify-write of that frame, as the old body does, so a
//! callee that changes the cell is seen by the next child.
//!
//! The collision callbacks (`Cell_CollideInstance`, `Cell_CollideObject`) and the subtree
//! collection (`Cell_CollideVolumeSubtree`) belong to other units and are called by address with
//! the two arguments they take (`a2`, `a3` zeroed). The recursion is a call by address too.
//! Doublewords the old body hands on unchanged (`flag`, the two queries, the box) go on whole;
//! loaded pointers are the sign-extended words. The classification is the old FPU arithmetic
//! (`FpuF32`): the child bounds are `(s - 0.2) * 2^(level-1)` and `(s + 1 + 0.2) * 2^(level-1)`
//! for the first slab of an axis and the same one slab up for the second (`s` the doubled
//! coordinate), overlap and containment are the PS2 `c.lt.s` order. `f12` and `f13` hold the
//! second slab's lower x bound and the box's minimum x when a child is handled, as the old body
//! leaves them (the call logs compare them).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, the saved registers
//! and the flag words the old frame keeps (the classification is plain values), the repeated
//! loads of the box minimum x, and the `v0` the old body left behind (the function is `void`).
//! No kernel service is used.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Cell_CollideInstance(query, instance)`.
const COLLIDE_INSTANCE: u32 = 0x0033_5960;
/// `Cell_CollideObject(query, object)`.
const COLLIDE_OBJECT: u32 = 0x0033_5b90;
/// `Cell_CollideVolumeSubtree(node, query)`.
const COLLIDE_VOLUME_SUBTREE: u32 = 0x0034_0fa0;
/// `Cell_CollideVolumeRecursive` itself: `(flag, ctx, ctx2, box)` unchanged, `t0` the child node,
/// `t1` the child cell.
const COLLIDE_VOLUME_RECURSIVE: u32 = 0x0033_ccf8;

// --- Tree node and list item. -------------------------------------------------------------------

/// Test fixtures: the eight child pointers, indexed `x * 4 + y * 2 + z` (words), the head of the
/// object list and of the instance list.
#[cfg(test)]
const NODE_CHILDREN: u32 = 0x00;
#[cfg(test)]
const NODE_OBJECTS: u32 = 0x20;
#[cfg(test)]
const NODE_INSTANCES: u32 = 0x24;
/// The object list and the instance list among a cell's `lists`.
const LIST_OBJECTS: usize = 0;
const LIST_INSTANCES: usize = 1;
/// An item of either list: the next item.
const ITEM_NEXT: u32 = 0x00;

// --- Cell. ---------------------------------------------------------------------------------------

const CELL_LEVEL: u32 = 0x00;
const CELL_X: u32 = 0x04;
const CELL_Y: u32 = 0x08;
const CELL_Z: u32 = 0x0c;
/// The level at which the walk stops after the node's own lists.
const LEAF_LEVEL: u32 = 11;

// --- Box (the volume): three minimum floats, a word, three maximum floats. ------------------------

const BOX_MIN: [u32; 3] = [0x00, 0x04, 0x08];
const BOX_MAX: [u32; 3] = [0x10, 0x14, 0x18];

/// The old body's frame; its first 16 bytes are the child cell.
const FRAME: u32 = 0xe0;

/// The six `.lit4` margins (`gp - 0x2cf8` to `gp - 0x2ce4`): all `0.2`.
const MARGIN: FpuF32 = FpuF32(0x3e4c_cccd);

// --- Children. --------------------------------------------------------------------------------

/// One child in the order the walk visits them: its index among the node's children, the slab
/// (0 or 1) of each axis it lies in, and the step of the child cell (field, delta) that comes
/// before it.
struct Step {
    child: usize,
    slab: [usize; 3],
    mutate: Option<(u32, i32)>,
}

const STEPS: [Step; 8] = [
    Step {
        child: 0,
        slab: [0, 0, 0],
        mutate: None,
    },
    Step {
        child: 1,
        slab: [0, 0, 1],
        mutate: Some((CELL_Z, 1)),
    },
    Step {
        child: 3,
        slab: [0, 1, 1],
        mutate: Some((CELL_Y, 1)),
    },
    Step {
        child: 2,
        slab: [0, 1, 0],
        mutate: Some((CELL_Z, -1)),
    },
    Step {
        child: 6,
        slab: [1, 1, 0],
        mutate: Some((CELL_X, 1)),
    },
    Step {
        child: 7,
        slab: [1, 1, 1],
        mutate: Some((CELL_Z, 1)),
    },
    Step {
        child: 5,
        slab: [1, 0, 1],
        mutate: Some((CELL_Y, -1)),
    },
    Step {
        child: 4,
        slab: [1, 0, 0],
        mutate: Some((CELL_Z, -1)),
    },
];

// --- Helpers. -------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call the guest function at `f` with the argument registers as given (doublewords the old body
/// hands on unchanged).
fn call_regs(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the cell the
/// callees read); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// The instances, then the objects, of `node`, each to its callback with `query` whole in `a0`.
/// The next item is read after the callback returned.
fn collide_lists(c: &mut Cpu, query: u64, node: u32) -> R<()> {
    for (list, callee) in [
        (LIST_INSTANCES, COLLIDE_INSTANCE),
        (LIST_OBJECTS, COLLIDE_OBJECT),
    ] {
        let mut item = read_cell(c, node, |n| n.lists[list]);
        while item != 0 {
            call_regs(c, callee, [query, sx(item), 0, 0])?;
            item = rd32(c, item.wrapping_add(ITEM_NEXT));
        }
    }
    Ok(())
}

/// A node the box contains: its lists, then `Cell_CollideVolumeSubtree` for each child (each
/// child read after the previous call returned).
fn collect_node(c: &mut Cpu, query: u64, node: u32) -> R<()> {
    collide_lists(c, query, node)?;
    for k in 0..8 {
        let child = read_cell(c, node, |n| n.children[k]);
        if child != 0 {
            call_regs(c, COLLIDE_VOLUME_SUBTREE, [sx(child), query, 0, 0])?;
        }
    }
    Ok(())
}

// --- Classification of the box against the child slabs of a cell. ---------------------------------

/// The lower and upper bound of one child slab.
type Slab = (FpuF32, FpuF32);

/// The two slabs of an axis whose doubled coordinate is `s`, in units of the child cell size
/// `cs`: the children at `s` and at `s + 1`, each grown by the margin.
fn slabs(s: u32, cs: FpuF32) -> [Slab; 2] {
    let at = |d: u32| FpuF32::from_i32(s.wrapping_add(d) as i32);
    [
        ((at(0) - MARGIN) * cs, (at(1) + MARGIN) * cs),
        ((at(1) - MARGIN) * cs, (at(2) + MARGIN) * cs),
    ]
}

fn box_value(c: &mut Cpu, bx: u32, off: u32) -> FpuF32 {
    FpuF32(rd32(c, bx.wrapping_add(off)))
}

/// The box reaches into the slab (the maximum is read only when the minimum is below the upper
/// bound).
fn overlaps(c: &mut Cpu, bx: u32, axis: usize, (lo, hi): Slab) -> bool {
    box_value(c, bx, BOX_MIN[axis]).lt(hi) && lo.lt(box_value(c, bx, BOX_MAX[axis]))
}

/// The box reaches past the slab on both sides.
fn contains(c: &mut Cpu, bx: u32, axis: usize, (lo, hi): Slab) -> bool {
    box_value(c, bx, BOX_MIN[axis]).lt(lo) && hi.lt(box_value(c, bx, BOX_MAX[axis]))
}

// --- Cell_CollideVolumeRecursive. -----------------------------------------------------------------

/// `Cell_CollideVolumeRecursive(flag, ctx, ctx2, box, node, cell)`: the node's lists go to the
/// callbacks with `ctx`; unless the cell is at the leaf level, each child the box touches is
/// either collected whole with `ctx2` (the box contains its slabs) or recursed into with the
/// child cell. `flag` is only handed on.
fn cell_collide_volume_recursive(
    c: &mut Cpu,
    flag: u64,
    ctx: u64,
    ctx2: u64,
    bx: u64,
    node: u32,
    cell: u32,
) -> R<()> {
    framed(c, FRAME, |c, sub| {
        collide_lists(c, ctx, node)?;
        let level = rd32(c, cell.wrapping_add(CELL_LEVEL));
        if level == LEAF_LEVEL {
            return Ok(());
        }
        let x = rd32(c, cell.wrapping_add(CELL_X));
        let z = rd32(c, cell.wrapping_add(CELL_Z));
        let y = rd32(c, cell.wrapping_add(CELL_Y));
        // The child cell: one level down, the doubled coordinates (the first child's).
        wr32(c, sub.wrapping_add(CELL_LEVEL), level.wrapping_sub(1));
        wr32(c, sub.wrapping_add(CELL_X), x << 1);
        wr32(c, sub.wrapping_add(CELL_Y), y << 1);
        wr32(c, sub.wrapping_add(CELL_Z), z << 1);
        // The child cell size, `2^(level - 1)`.
        let cs = FpuF32(level.wrapping_add(0x7e) << 23);
        let b = bx as u32;
        let slab = [slabs(x << 1, cs), slabs(y << 1, cs), slabs(z << 1, cs)];
        let mut touched = [[false; 2]; 3];
        for (axis, row) in slab.iter().enumerate() {
            for (k, &s) in row.iter().enumerate() {
                touched[axis][k] = overlaps(c, b, axis, s);
            }
            if !touched[axis][0] && !touched[axis][1] {
                return Ok(());
            }
        }
        let mut inside = [[false; 2]; 3];
        for (axis, row) in slab.iter().enumerate() {
            for (k, &s) in row.iter().enumerate() {
                inside[axis][k] = contains(c, b, axis, s);
            }
        }
        let (lower_x1, _) = slab[0][1];
        c.f[12] = lower_x1.0;
        c.f[13] = rd32(c, b.wrapping_add(BOX_MIN[0]));
        for step in STEPS {
            if let Some((field, delta)) = step.mutate {
                let at = sub.wrapping_add(field);
                let v = rd32(c, at).wrapping_add(delta as u32);
                wr32(c, at, v);
            }
            let child = read_cell(c, node, |n| n.children[step.child]);
            let hit = |m: &[[bool; 2]; 3]| step.slab.iter().enumerate().all(|(a, &k)| m[a][k]);
            if child == 0 || !hit(&touched) {
                continue;
            }
            if hit(&inside) {
                collect_node(c, ctx2, child)?;
            } else {
                c.g[T0][0] = sx(child);
                c.g[T1][0] = sx(sub);
                call_regs(c, COLLIDE_VOLUME_RECURSIVE, [flag, ctx, ctx2, bx])?;
            }
        }
        Ok(())
    })
}

// --- Adapters. -------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cell_collide_volume_recursive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_volume_recursive(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_ccf8,
    a_cell_collide_volume_recursive,
    "Cell_CollideVolumeRecursive",
)];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use std::sync::atomic::{AtomicU32, Ordering};

    const SEEDS: u32 = 400;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt).
    const GATE: u32 = DATA + 0x8240;
    const MAGIC: u32 = 0x5e0a_0024;

    // The fakes' state: the call counter, the call index at which a fake unwinds (`u32::MAX`:
    // none), the scripted pokes and the log (one slot per call).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    /// Six `(call index, address, value)` triples of 12 bytes: when the fake of that call runs it
    /// stores the word, as a callee that changes the tree, a list or the child cell would
    /// (`u32::MAX`: unused).
    const POKES: u32 = DATA + 0x10040;
    const POKE_COUNT: u32 = 6;
    /// Per call (`0x40`): `a0`, `a1` whole; the recursion also `a2`, `a3`, `t0`, `t1` whole and
    /// the four words of the cell `t1` points to at `+0x30`.
    const LOG: u32 = DATA + 0x12000;
    const SLOT: u32 = 0x40;
    const SLOTS: u32 = 256;

    // Fixture data.
    const ROOT: u32 = DATA + 0x16000;
    const CELL: u32 = DATA + 0x16100;
    const BOX: u32 = DATA + 0x16200;
    /// The eight children of the root (0x40 each); their own children point into `GRAND`
    /// (identities only: `Cell_CollideVolumeSubtree` is faked).
    const CHILD: u32 = DATA + 0x16400;
    const GRAND: u32 = DATA + 0x16800;
    const GRANDS: u32 = 64;
    const ITEMS: u32 = DATA + 0x18000;
    const ITEM_COUNT: u32 = 64;
    const CTX: u32 = DATA + 0x19000;
    const CTX2: u32 = DATA + 0x19100;

    /// What the fakes saw: `[0]` an instance callback, `[1]` an object callback, `[2]` a subtree
    /// call, `[3]` the bit mask of the child nodes the recursion was called with.
    static SEEN: [AtomicU32; 4] = [
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicU32::new(0),
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn node_at(k: u32) -> u32 {
        CHILD + 0x40 * k
    }

    fn grand_at(k: u32) -> u32 {
        GRAND + 0x10 * (k % GRANDS)
    }

    fn item_at(i: u32) -> u32 {
        ITEMS + 0x10 * i
    }

    /// The item `j`, or none past the pool (items only link forward: no cycles).
    fn link(j: u32) -> u32 {
        if j >= ITEM_COUNT { 0 } else { item_at(j) }
    }

    /// Argument registers as given (doublewords that need not be sign-extended words).
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *v;
        }
    }

    /// The register for the word `v`: its sign extension, or (`wide`) a doubleword with the same
    /// low word and a non-zero high word (not a sign extension for the addresses used here).
    fn reg(r: &mut Rng, v: u32, wide: bool) -> u64 {
        let hi = ((r.next_u32() & 0x7fff_fffe) | 1) as u64;
        if wide { hi << 32 | v as u64 } else { sx(v) }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// Floats with the edges: zeros, units, signs, a denormal, the largest finite, large and small.
    fn float(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                0x0000_0000,
                0x3f80_0000,
                0xbf80_0000,
                0x4000_0000,
                0x3f00_0000,
                0x42c8_0000,
                0xc2c8_0000,
                0x0000_0001,
                0x8000_0000,
                0x7f7f_ffff,
                0x3e99_999a,
                0x4479_0000,
            ],
        )
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). -------------------

    fn slot(n: u32) -> u32 {
        LOG + SLOT * (n % SLOTS)
    }

    /// Count the call; `None` when this call is the scripted unwind (`pc` is set to an address
    /// that is no return address).
    fn enter(c: &mut Cpu) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n.wrapping_add(1));
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// Apply the pokes scripted for call `n`, then return to the caller.
    fn leave(c: &mut Cpu, n: u32) {
        for k in 0..POKE_COUNT {
            let at = POKES + 12 * k;
            if c.bus.read32(at) == n {
                let (a, v) = (c.bus.read32(at + 4), c.bus.read32(at + 8));
                put32(c, a, v);
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// A callback or the subtree collection: logs `a0` and `a1` whole.
    fn do_leaf(c: &mut Cpu, kind: usize) {
        let Some(n) = enter(c) else {
            return;
        };
        SEEN[kind].fetch_or(1, Ordering::Relaxed);
        let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
        put64(c, slot(n), a0);
        put64(c, slot(n) + 8, a1);
        leave(c, n)
    }

    fn do_instance(c: &mut Cpu) {
        do_leaf(c, 0)
    }

    fn do_object(c: &mut Cpu) {
        do_leaf(c, 1)
    }

    fn do_subtree(c: &mut Cpu) {
        do_leaf(c, 2)
    }

    /// The recursion logs every register it reads whole and the cell it is given.
    fn do_recurse(c: &mut Cpu) {
        let Some(n) = enter(c) else {
            return;
        };
        let at = slot(n);
        for (i, rg) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
            let v = c.g[rg][0];
            put64(c, at + 8 * i as u32, v);
        }
        let node = c.g[T0][0] as u32;
        if let Some(k) = node.checked_sub(CHILD).map(|d| d / 0x40).filter(|&k| k < 8) {
            SEEN[3].fetch_or(1 << k, Ordering::Relaxed);
        }
        let cell = c.g[T1][0] as u32;
        for k in 0..4 {
            let v = c.bus.read32(cell.wrapping_add(4 * k));
            put32(c, at + 0x30 + 4 * k, v);
        }
        leave(c, n)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body(c)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_instance do_instance s11 OVERRIDE_00335960 f_00335960__generated;
        fake_object do_object s11 OVERRIDE_00335B90 f_00335b90__generated;
        fake_subtree do_subtree s11 OVERRIDE_00340FA0 f_00340fa0__generated;
        fake_recurse do_recurse s11 OVERRIDE_0033CCF8 f_0033ccf8__generated;
    }

    /// A scrambled machine at the old body's entry (the dispatcher-shaped twin needs `pc`), the
    /// fakes armed, then `fix`.
    fn run(fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0033ccf8__generated,
            a_cell_collide_volume_recursive,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0033_ccf8, 0);
                c.pc = 0x0033_ccf8;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fixtures. ---------------------------------------------------------------------------

    /// A list head: an item (its chain follows the items' forward links), or none.
    fn list_head(r: &mut Rng) -> u32 {
        if r.next_u32() % 4 == 0 {
            0
        } else {
            item_at(r.next_u32() % ITEM_COUNT)
        }
    }

    /// A tree node: its lists and its eight child slots (each empty on one draw in four).
    fn put_node(c: &mut Cpu, r: &mut Rng, node: u32, child: impl Fn(u32) -> u32) {
        fill(c, r, node, 0x10);
        for k in 0..8 {
            let v = if r.next_u32() % 4 == 0 { 0 } else { child(k) };
            put32(c, node + NODE_CHILDREN + 4 * k, v);
        }
        let objects = list_head(r);
        let instances = list_head(r);
        put32(c, node + NODE_OBJECTS, objects);
        put32(c, node + NODE_INSTANCES, instances);
    }

    /// Six scripted pokes: a list item's link (forward only), a child slot of the root or of a
    /// child node, a list head of either, or a word of the child cell the walk builds in its
    /// frame (`sp - FRAME`).
    fn put_pokes(c: &mut Cpu, r: &mut Rng, sp: u32) {
        for k in 0..POKE_COUNT {
            let n = if r.next_u32() % 4 == 0 {
                u32::MAX
            } else {
                r.next_u32() % 16
            };
            let (addr, v) = match r.next_u32() % 6 {
                0 => {
                    let i = r.next_u32() % ITEM_COUNT;
                    let j = i + 1 + r.next_u32() % 4;
                    (item_at(i) + ITEM_NEXT, link(j))
                }
                1 => {
                    let slot = r.next_u32() % 8;
                    let to = node_at(r.next_u32() % 8);
                    let v = if r.next_u32() % 3 == 0 { 0 } else { to };
                    (ROOT + NODE_CHILDREN + 4 * slot, v)
                }
                2 => {
                    let head = [NODE_OBJECTS, NODE_INSTANCES][(r.next_u32() % 2) as usize];
                    (ROOT + head, list_head(r))
                }
                3 => {
                    let node = node_at(r.next_u32() % 8);
                    let slot = r.next_u32() % 8;
                    let to = grand_at(r.next_u32());
                    let v = if r.next_u32() % 3 == 0 { 0 } else { to };
                    (node + NODE_CHILDREN + 4 * slot, v)
                }
                4 => {
                    let node = node_at(r.next_u32() % 8);
                    let head = [NODE_OBJECTS, NODE_INSTANCES][(r.next_u32() % 2) as usize];
                    (node + head, list_head(r))
                }
                _ => {
                    let field = r.next_u32() % 4;
                    let v = (r.next_u32() % 7).wrapping_sub(3);
                    (sp - FRAME + 4 * field, v)
                }
            };
            let at = POKES + 12 * k;
            put32(c, at, n);
            put32(c, at + 4, addr);
            put32(c, at + 8, v);
        }
    }

    fn coord(r: &mut Rng) -> u32 {
        if r.next_u32() % 5 == 0 {
            pick(
                r,
                &[
                    0x7fff_ffff,
                    0x8000_0000,
                    0x4000_0000,
                    0xc000_0000,
                    0xffff_ffff,
                ],
            )
        } else {
            (r.next_u32() % 7).wrapping_sub(3)
        }
    }

    /// The box: per axis a minimum and a maximum picked from the points around the slab bounds
    /// (one ulp either side of each, and a cell size beyond the outer ones), so the strict
    /// comparisons meet equal values; `wide` boxes mostly take the outermost points (they
    /// contain whole children). Now and then the minimum is above the maximum or a float with
    /// the edges.
    fn put_box(c: &mut Cpu, r: &mut Rng, level: u32, cell: [u32; 3], wide: bool) {
        let cs = FpuF32(level.wrapping_add(0x7e) << 23);
        fill(c, r, BOX, 8);
        for (axis, &s) in cell.iter().enumerate() {
            let [(lo0, hi0), (lo1, hi1)] = slabs(s << 1, cs);
            let mut pts: Vec<u32> = [lo0, hi0, lo1, hi1]
                .iter()
                .flat_map(|p| [p.0.wrapping_sub(1), p.0, p.0.wrapping_add(1)])
                .collect();
            pts.push((lo0 - cs).0);
            pts.push((hi1 + cs).0);
            pts.sort_by_key(|&p| FpuF32(p).key());
            let n = pts.len() as u32;
            let (i, j) = if wide && r.next_u32() % 4 != 0 {
                (r.next_u32() % 3, n - 1 - r.next_u32() % 3)
            } else {
                let (a, b) = (r.next_u32() % n, r.next_u32() % n);
                (a.min(b), a.max(b))
            };
            let (mut min, mut max) = (pts[i as usize], pts[j as usize]);
            match r.next_u32() % 10 {
                0 => std::mem::swap(&mut min, &mut max),
                1 => min = float(r),
                2 => max = float(r),
                _ => {}
            }
            put32(c, BOX + 4 * axis as u32, min);
            put32(c, BOX + 0x10 + 4 * axis as u32, max);
        }
    }

    // Branches: the node's instance and object lists of none to many items (a list head empty on
    // one draw in four, the chains following random forward links), the leaf level 11 (the walk
    // stops after the lists, the cell and the box are not read) and the other levels, the cell
    // coordinates small, negative and large (the doubling and the `+1`/`+2` wrap, the
    // conversions to float), the box per axis from the points around the slab bounds so that the
    // x, y or z overlap test fails for both slabs (the early returns after each axis) or passes
    // for one or both, and each child slot empty or not. A child that overlaps in all three
    // axes is collected whole with the second query (its lists, then the eight children of it
    // each through the subtree collection; contained in all three axes) or recursed into with
    // the child cell (the cell's level one lower, its coordinates doubled and stepped
    // `+z, +y, -z, +x, +z, -y, -z` in between: the callee's registers and the cell are logged
    // whole). The arguments `a0..a3` are on random halves of the seeds doublewords with a
    // non-zero high word (the recursion gets them whole), `t0` and `t1` too (their low words
    // address); `f12` and `f13` are random at the entry (the callbacks see them untouched, the
    // calls after the classification see the second x slab's lower bound and the minimum x).
    // Six scripted pokes change what a callee could: the next link of an item (the next item is
    // read after the callback), a child slot of the root (a later child is read after the
    // previous call) or of a child node, a list head (the object list is read after the instance
    // loop) and a word of the child cell (the coordinate step reads it back). On some seeds a
    // fake unwinds at a chosen call (nothing runs after it).
    #[test]
    fn cell_collide_volume_recursive_boundary() {
        run(&|c, r, seed| {
            let sp = c.g[SP][0] as u32;
            put32(c, COUNTER, 0);
            for k in 0..6 {
                put32(c, GAME_GP - 0x2cf8 + 4 * k, 0x3e4c_cccd);
            }
            for i in 0..ITEM_COUNT {
                fill(c, r, item_at(i), 4);
                let j = i + 1 + r.next_u32() % 3;
                let next = if r.next_u32() % 3 == 0 { 0 } else { link(j) };
                put32(c, item_at(i) + ITEM_NEXT, next);
            }
            put_node(c, r, ROOT, node_at);
            for k in 0..8 {
                put_node(c, r, node_at(k), move |s| grand_at(k * 8 + s));
            }
            let level = pick(
                r,
                &[
                    11,
                    11,
                    10,
                    9,
                    8,
                    6,
                    5,
                    3,
                    1,
                    0,
                    0xffff_ffff,
                    0x1ff,
                    0x7fff_ffff,
                    0x8000_0000,
                    12,
                    0x7e,
                ],
            );
            let at = [coord(r), coord(r), coord(r)];
            fill(c, r, CELL, 4);
            put32(c, CELL + CELL_LEVEL, level);
            put32(c, CELL + CELL_X, at[0]);
            put32(c, CELL + CELL_Y, at[1]);
            put32(c, CELL + CELL_Z, at[2]);
            put_box(c, r, level, at, seed % 3 == 0);
            put_pokes(c, r, sp);
            let unwind = if seed % 5 == 0 {
                r.next_u32() % 20
            } else {
                u32::MAX
            };
            put32(c, UNWIND_AT, unwind);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            let w = r.next_u32();
            let flag = match r.next_u32() % 4 {
                0 => 0,
                1 => r.next_u32() as u64,
                2 => sx(r.next_u32()),
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            };
            let regs = [
                flag,
                reg(r, CTX, w & 1 != 0),
                reg(r, CTX2, w & 2 != 0),
                reg(r, BOX, w & 4 != 0),
                reg(r, ROOT, w & 8 != 0),
                reg(r, CELL, w & 16 != 0),
            ];
            args64(c, &regs);
        });
        for (i, seen) in SEEN.iter().take(3).enumerate() {
            assert!(seen.load(Ordering::Relaxed) != 0, "fake {i} never called");
        }
        assert_eq!(
            SEEN[3].load(Ordering::Relaxed),
            0xff,
            "children recursed into"
        );
    }
}
