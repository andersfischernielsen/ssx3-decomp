//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-11`): `OverlapList_GatherType2(list, box)`, the world tree
//! query that gathers the type-2 (lights') item lists of the top-level cells (the C++
//! `visit_1450` with its eight inlined cell queries).
//!
//! The overlap list, its grid, the cells and the tree nodes stay in guest RAM where the
//! register-level readers still see them, through the named offsets below. The gather context
//! (one `{ list, count*, cap, box* }` record and the eight tag bytes the recursion forwards) is
//! a scratch buffer on the guest stack: the register-level callees (`Cell_GatherType2Subtree`,
//! `Cell_GatherType2Recursive`) read and fill it through the pointer they are handed, so it must
//! be real guest memory. The cell loop, the cell classes, the item and child walks are typed
//! Rust; the callees and `SpatialKey_ClassifyAABB` are called by address with the registers the
//! old body set for them (`call64`: the whole 64-bit registers, `t0` and `t1` for the
//! recursion). No other register than those listed is read by a callee (read off the generated
//! bodies): the classification takes `a0` (the cell: level, x, y, z) and `a1` (the box), the
//! subtree `a0` (the child) and `a1` (the context; it loads `a2` itself), the recursion `a0`
//! (the tag, only forwarded), `a1`, `a2`, `a3`, `t0`, `t1`.
//!
//! Order of the observable work follows the old body, including every reload: the grid pointer
//! is read once (the cells are `grid + 0x14 * k`), the grid's stamp before the list's stores
//! and the root of a cell after them (so after the previous cell's whole work and, for cell 0,
//! after the stamp and the item count were written: a grid inside the list sees that), a cell's
//! root once, before its classification (kept across the call), the type-2 head and the first
//! child after the classification, the list and count pointers of the context before each
//! append (the append loop's own stores can change them, a callee can too), the next item right
//! after the previous one's append and the next child pointer after the previous child's
//! call. The class is compared as the whole 64-bit `v0`: 0 gathers the cell whole, 2 recurses,
//! every other value (a nonzero low word included) skips. The box is handed on whole where the
//! old body hands its register on (`a1` of the classification, `a3` of the recursion); its low
//! word is the one stored in the context.
//!
//! Not reproduced on purpose: cycle charges, the old 0xd0-byte frame, its saved registers and
//! its spill slots (the cell pointers of cells 4 to 7 are recomputed; the old body reloads them
//! from slots in its frame that no callee writes), the loops' event checks, the `v0`/`a2`/`a3`/
//! `t*` leftovers the callees do not read, and `v0` (the function is `void`; the old body
//! leaves -1 in it). The read of the next cell's root at the end of a cell and the read at the
//! start of the next one are one read here: only stores to the old frame sit between them.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `SpatialKey_ClassifyAABB(cell, box)`: 0 the box lies within the cell, 1 disjoint, 2 partly
/// overlapping.
const CLASSIFY: u32 = 0x0032_8360;
/// `Cell_GatherType2Subtree(tree, ctx)`.
const GATHER_SUBTREE: u32 = 0x0034_0b18;
/// `Cell_GatherType2Recursive(tag, ctx, ctx, box, t0 = tree, t1 = cell)`.
const GATHER_RECURSIVE: u32 = 0x0033_9598;

/// The integer argument registers `a0`..`a3`, `t0`..`t3`.
const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

// --- Guest layouts (`devvydont-ssx3/include/intersect/`). --------------------------------------

/// `OverlapList`: the grid pointer, the grid's stamp copy, two cached counts (invalidated at the
/// end), the type-2 item count and the item array that follows it.
const LIST_GRID: u32 = 0x0;
const LIST_STAMP: u32 = 0x4;
const LIST_CACHED_A: u32 = 0x8;
const LIST_CACHED_B: u32 = 0x10c;
const LIST_COUNT: u32 = 0x210;
const LIST_ITEMS: u32 = 0x214;
/// The capacity the context carries (not checked by the callees' appends here).
const ITEMS_CAP: u32 = 0x200;

/// The grid: eight top-level cells (`{ level, x, y, z, root }`, the first at the grid's own
/// address) and the stamp word.
const GRID_STAMP: u32 = 0xa0;
const GRID_CELLS: u32 = 8;
const CELL_SIZE: u32 = 0x14;
const CELL_ROOT: u32 = 0x10;

/// A tree node: the eight children and the type-2 list (a linked list whose `next` is the
/// first word).
const NODE_CHILDREN: u32 = 0x0;
const NODE_TYPE2: u32 = 0x28;

/// The gather context: one record `{ list, count*, cap, box* }` and the tag bytes of the
/// recursion; the frame is kept 16-byte aligned.
const CTX_LIST: u32 = 0x0;
const CTX_COUNT: u32 = 0x4;
const CTX_CAP: u32 = 0x8;
const CTX_BOX: u32 = 0xc;
const CTX_TAGS: u32 = 0x10;
const FRAME: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

fn plus(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the context the register-level
/// callees fill, at the offsets the old body used; the callee's `sp` is the buffer, as the old
/// body's was); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with whole 64-bit registers `a0`..`a3`, `t0`..`t3` (the
/// ones past the given list keep their values, except `a0`..`a3`, which are zeroed so nothing
/// stale reaches the callee); its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: &[u64]) -> R<u64> {
    for (i, reg) in ARG_REGS.into_iter().enumerate() {
        if let Some(v) = args.get(i) {
            c.g[reg][0] = *v;
        } else if i < 4 {
            c.g[reg][0] = 0;
        }
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `ctx.list[(*ctx.count)++] = item`: the count pointer, the list pointer and the count are
/// read in this order (each from the context, fresh), the item is stored before the count.
fn append(c: &mut Cpu, ctx: u32, item: u32) {
    let count = rd32(c, plus(ctx, CTX_COUNT));
    let list = rd32(c, plus(ctx, CTX_LIST));
    let n = rd32(c, count);
    wr32(c, plus(list, n << 2), item);
    wr32(c, count, n.wrapping_add(1));
}

/// A cell the box lies within: its root's type-2 items are appended, then each child subtree
/// is gathered. The list head and the first child are read after the classification (it can
/// change them), the next item right after an item was appended and each next child pointer
/// after the previous child's call.
fn gather_whole(c: &mut Cpu, ctx: u32, root: u32) -> R<()> {
    let mut item = rd32(c, plus(root, NODE_TYPE2));
    while item != 0 {
        append(c, ctx, item);
        item = rd32(c, item);
    }
    let mut child = rd32(c, plus(root, NODE_CHILDREN));
    for k in 0..8u32 {
        if child != 0 {
            call64(c, GATHER_SUBTREE, &[sx(child), sx(ctx)])?;
        }
        if k < 7 {
            child = rd32(c, plus(root, NODE_CHILDREN + 4 * (k + 1)));
        }
    }
    Ok(())
}

/// One top-level cell with a tree: classify the box against it; inside gathers the cell whole,
/// partly overlapping recurses (the tag is an opaque pointer into the context's tag bytes that
/// the recursion only forwards), anything else is skipped.
fn query_cell(c: &mut Cpu, ctx: u32, k: u32, cell: u32, root: u32, aabb: u64) -> R<()> {
    match call64(c, CLASSIFY, &[sx(cell), aabb])? {
        0 => gather_whole(c, ctx, root),
        2 => {
            let tag = sx(plus(ctx, CTX_TAGS + k));
            let args = [tag, sx(ctx), sx(ctx), aabb, sx(root), sx(cell)];
            call64(c, GATHER_RECURSIVE, &args)?;
            Ok(())
        }
        _ => Ok(()),
    }
}

// --- The function. -----------------------------------------------------------------------------

/// `void OverlapList_GatherType2(OverlapList* this, const float* box)` (0x331450): the grid's
/// stamp is copied into the list, the item count is reset, then each of the grid's eight cells
/// that has a tree is queried; at the end the two cached counts are invalidated. `aabb` is the
/// whole `a1` register: its low word is the pointer the context keeps, the whole value is what
/// the classification and the recursion are handed.
pub fn overlap_list_gather_type2(c: &mut Cpu, this: u32, aabb: u64) -> R<()> {
    // The box is usually a rider's own bounds (`bounds_min`, `bounds_max`).
    c.peek_at(&[aabb as u32], |c| gather_type2(c, this, aabb))
}

fn gather_type2(c: &mut Cpu, this: u32, aabb: u64) -> R<()> {
    let grid = rd32(c, plus(this, LIST_GRID));
    let stamp = rd32(c, plus(grid, GRID_STAMP));
    framed(c, FRAME, |c, ctx| {
        wr32(c, plus(ctx, CTX_LIST), plus(this, LIST_ITEMS));
        wr32(c, plus(ctx, CTX_COUNT), plus(this, LIST_COUNT));
        wr32(c, plus(ctx, CTX_CAP), ITEMS_CAP);
        wr32(c, plus(ctx, CTX_BOX), aabb as u32);
        wr32(c, plus(this, LIST_STAMP), stamp);
        wr32(c, plus(this, LIST_COUNT), 0);
        for k in 0..GRID_CELLS {
            let cell = plus(grid, CELL_SIZE * k);
            let root = rd32(c, plus(cell, CELL_ROOT));
            if root != 0 {
                query_cell(c, ctx, k, cell, root, aabb)?;
            }
        }
        wr32(c, plus(this, LIST_CACHED_A), u32::MAX);
        wr32(c, plus(this, LIST_CACHED_B), u32::MAX);
        Ok(())
    })
}

// --- The override-table adapter. ---------------------------------------------------------------

fn a_overlap_list_gather_type2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, aabb) = (arg(c, 0), arg64(c, 1));
    let r = overlap_list_gather_type2(c, this, aabb);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0033_1450,
    a_overlap_list_gather_type2,
    "OverlapList_GatherType2",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};

    const SEEDS: u32 = 300;
    const ENTRY: u32 = 0x0033_1450;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8120;
    const MAGIC: u32 = 0x5e0a_0012;
    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits, the context mode (what the classification does to the context's pointers), the
    /// classification answers (one whole register per cell) and the fakes' log: one 0x80-byte
    /// slot per call (a tag at +0x00, the registers the callee takes, whole, from +0x08, the two
    /// pointer differences at +0x38 and a copy of the context at +0x48).
    const COUNTER: u32 = DATA + 0x40000;
    const UNWIND_AT: u32 = DATA + 0x40004;
    const MASK: u32 = DATA + 0x40008;
    const MODE: u32 = DATA + 0x4000c;
    const SCRIPT: u32 = DATA + 0x40040;
    const FAKE_LOG: u32 = DATA + 0x41000;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 80;
    const REL: u32 = 0x38;
    const CTX_COPY: u32 = 0x48;
    const STACK: u32 = crate::difftest::SP;
    /// Fixture data (all 16-aligned): the list, the grid, the eight roots (0x40 bytes each),
    /// their 64 children (all zero words), the items (0x100 bytes each: the first word is the
    /// next pointer, the rest zero, so an item or child taken for a node is a harmless empty
    /// node) and the lists and counts the callbacks swap in.
    const THIS: u32 = DATA + 0x46000;
    const GRID: u32 = DATA + 0x47000;
    const ROOTS: u32 = DATA + 0x47400;
    const NODE: u32 = 0x40;
    const CHILDREN: u32 = DATA + 0x48000;
    const ITEMS: u32 = DATA + 0x49000;
    const ITEM_SIZE: u32 = 0x100;
    const ALT_ITEM: u32 = DATA + 0x4b000;
    const BOX: u32 = DATA + 0x4e000;
    const ALT_COUNT: u32 = DATA + 0x4e200;
    const ZERO_COUNT: u32 = DATA + 0x4e300;
    const ALT_ALIAS: u32 = DATA + 0x4c000;
    const ALT_LIST: u32 = DATA + 0x4d000;
    /// The callback bits of the classification: it changes the root of its cell (held by the
    /// caller across the call) and of the next cell (read afterwards), toggles the type-2 head
    /// and the first child of the root (both read afterwards); the subtree callee changes the
    /// next child pointer of its root.
    const M_ROOTS: u32 = 0x01;
    const M_HEADS: u32 = 0x02;
    const M_CHILD0: u32 = 0x04;
    const M_CHILD: u32 = 0x08;
    const M_ALL: u32 = 0x0f;
    /// The context modes (what the classification does to the context's list and count
    /// pointers): 1 swaps them between two other lists on alternate calls, 2 makes them one word
    /// (the item store hits the count) on every third call, 3 makes the list pointer the context
    /// itself on the first call (the first item store then overwrites the list pointer).
    const MODES: u32 = 4;
    /// The tags of the callees in the log.
    const TAG_CLASSIFY: u64 = 1;
    const TAG_SUBTREE: u64 = 2;
    const TAG_RECURSIVE: u64 = 3;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register for the address `v` whose upper half is not the sign extension (the old body
    /// uses its low word, the box is handed on whole).
    fn noncanonical(r: &mut Rng, v: u32) -> u64 {
        ((r.next_u32() | 1) as u64) << 32 | v as u64
    }

    fn in_stack(v: u32) -> bool {
        (STACK - 0x1000..STACK).contains(&v)
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// A whole register for the log. The bodies pass buffers of their own frames, which sit at
    /// other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn reg64(c: &mut Cpu, reg: usize) -> u64 {
        let v = c.g[reg][0];
        if in_stack(v as u32) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    fn slot_of(n: u32) -> u32 {
        FAKE_LOG + SLOT * (n % SLOTS)
    }

    /// Count the call and log the tag, the registers the callee takes (whole) and, for the
    /// callees that get the context in `ctx`, a copy of its record (a stack address in it as
    /// 1); `None` when this call is the scripted unwind (`pc` is set to the unwind address).
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize], ctx: Option<usize>) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = reg64(c, reg);
            put64(c, at + 8 + 8 * i as u32, v);
        }
        if let Some(reg) = ctx {
            let q = c.g[reg][0] as u32;
            for i in 0..4 {
                let w = c.bus.read32(q.wrapping_add(4 * i));
                put32(c, at + CTX_COPY + 4 * i, if in_stack(w) { 1 } else { w });
            }
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// Return to the caller with `v0`.
    fn leave(c: &mut Cpu, v0: u64) {
        c.g[V0][0] = v0;
        c.pc = c.g[RA][0] as u32;
    }

    /// What a gather callee does to its context: append to the record at `q` (its list and
    /// count pointers read from the context), unless the list is the context itself (the item
    /// words that follow it would be pointers) or already holds a few entries.
    fn push(c: &mut Cpu, q: u32, v: u32) {
        let list = c.bus.read32(q + CTX_LIST);
        let count = c.bus.read32(q + CTX_COUNT);
        let n = c.bus.read32(count);
        if n < 24 && !in_stack(list) {
            put32(c, list.wrapping_add(n << 2), v);
            put32(c, count, n + 1);
        }
    }

    /// The classification: its two registers, then the scripted whole answer of the cell. It
    /// works on what the caller reads afterwards: the context (its `sp` is the context in both
    /// bodies), the roots of the cell (after the caller read it) and of the next cell, the
    /// type-2 head and the first child of the root.
    fn fake_classify(c: &mut Cpu) {
        let Some(n) = enter(c, TAG_CLASSIFY, &[A0, A1], None) else {
            return;
        };
        let cell = c.g[A0][0] as u32;
        let grid = c.bus.read32(THIS + LIST_GRID);
        let j = cell.wrapping_sub(grid) / CELL_SIZE;
        let mask = c.bus.read32(MASK);
        let ctx = c.g[SP][0] as u32;
        let own = (THIS + LIST_ITEMS, THIS + LIST_COUNT);
        let ctx_ptrs = match c.bus.read32(MODE) {
            1 if n % 2 == 0 => Some((ALT_LIST, ALT_COUNT)),
            1 => Some(own),
            2 if n % 3 == 0 => Some((ALT_ALIAS, ALT_ALIAS)),
            2 => Some(own),
            3 if n == 0 => Some((ctx, ZERO_COUNT)),
            _ => None,
        };
        if let Some((list, count)) = ctx_ptrs {
            put32(c, ctx + CTX_LIST, list);
            put32(c, ctx + CTX_COUNT, count);
        }
        if j < 8 {
            let root = c.bus.read32(cell + CELL_ROOT);
            if root != 0 && mask & M_HEADS != 0 {
                let head = c.bus.read32(root + NODE_TYPE2);
                put32(c, root + NODE_TYPE2, if head == 0 { ALT_ITEM } else { 0 });
            }
            if root != 0 && mask & M_CHILD0 != 0 {
                let child = c.bus.read32(root + NODE_CHILDREN);
                let new = if child == 0 { CHILDREN + NODE * 63 } else { 0 };
                put32(c, root + NODE_CHILDREN, new);
            }
            if mask & M_ROOTS != 0 {
                put32(c, cell + CELL_ROOT, ROOTS + NODE * ((j + 3) % 8));
                if j < 7 {
                    let next = if n % 2 == 0 {
                        0
                    } else {
                        ROOTS + NODE * ((j + 5) % 8)
                    };
                    put32(c, cell + CELL_SIZE + CELL_ROOT, next);
                }
            }
        }
        let answer = c.bus.read64(SCRIPT + 8 * (j % 8));
        leave(c, answer);
    }

    /// `Cell_GatherType2Subtree(tree, ctx)`: appends the child to the list; with the child bit
    /// it changes the next child pointer of the root the child belongs to.
    fn fake_subtree(c: &mut Cpu) {
        let Some(_) = enter(c, TAG_SUBTREE, &[A0, A1], Some(A1)) else {
            return;
        };
        let child = c.g[A0][0] as u32;
        let ctx = c.g[A1][0] as u32;
        push(c, ctx, child);
        if c.bus.read32(MASK) & M_CHILD != 0 {
            let idx = child.wrapping_sub(CHILDREN) / NODE;
            if idx < 64 && idx % 8 < 7 {
                let slot = ROOTS + NODE * (idx / 8) + NODE_CHILDREN + 4 * (idx % 8 + 1);
                let cur = c.bus.read32(slot);
                put32(c, slot, if cur == 0 { CHILDREN + NODE * 63 } else { 0 });
            }
        }
        leave(c, 0x5eed_0000_dead_beef);
    }

    /// `Cell_GatherType2Recursive(tag, ctx, ctx, box, tree, cell)`: all six registers whole (the
    /// tag and the second context as their distance from the first, which the two bodies lay
    /// out at different stack addresses).
    fn fake_recursive(c: &mut Cpu) {
        let regs = [A0, A1, A2, A3, T0, T1];
        let Some(n) = enter(c, TAG_RECURSIVE, &regs, Some(A1)) else {
            return;
        };
        let (tag, ctx, ctx2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let at = slot_of(n);
        put64(c, at + REL, tag.wrapping_sub(ctx) as u64);
        put64(c, at + REL + 8, ctx2.wrapping_sub(ctx) as u64);
        leave(c, 0x5eed_0000_dead_beef);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $body:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) = $body;
                    f(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        gate_classify s10 OVERRIDE_00328360 f_00328360__generated fake_classify;
        gate_subtree s11 OVERRIDE_00340B18 f_00340b18__generated fake_subtree;
        gate_recursive s11 OVERRIDE_00339598 f_00339598__generated fake_recursive;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// What a test varies: the registers with random upper halves (`this`, the box), whole
    /// classification answers with nonzero upper halves, the callbacks that may run (bits), the
    /// context pointers the classification swaps (a mode of 0 to 3 per seed), the grid placed
    /// inside the list (so the list's own stores change what the cells read), and the callee
    /// unwinding at a call.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        classes: bool,
        mask: u32,
        modes: bool,
        alias: bool,
        unwind: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        classes: false,
        mask: 0,
        modes: false,
        alias: false,
        unwind: false,
    };

    /// The machine of the fixture: the list with its grid (eight cells, three quarters of them
    /// with a tree), the eight trees (children null or not in every slot; no, one or more
    /// type-2 items), the classification answers and the callback bits, and the registers.
    fn setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = ENTRY;
        arm(c);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
        put32(c, COUNTER, 0);
        let unwind_at = if o.unwind {
            r.next_u32() % 20
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind_at);
        let mask = if o.mask == 0 {
            0
        } else {
            r.next_u32() & o.mask
        };
        put32(c, MASK, mask);
        let mode = if o.modes { r.next_u32() % MODES } else { 0 };
        put32(c, MODE, mode);

        fill(c, &mut r, THIS, 0x290);
        // The grid inside the list: its stamp word is the item count word (read before the
        // count is reset), or its first cell's root is (read after).
        let (grid, root0_is_count) = match (o.alias, r.next_u32() % 2) {
            (false, _) => (GRID, false),
            (true, 0) => (THIS + 0x170, false),
            (true, _) => (THIS + 0x200, true),
        };
        put32(c, THIS + LIST_GRID, grid);
        fill(c, &mut r, grid, 0x2c);
        let mut items = 0;
        for j in 0..8 {
            let node = ROOTS + NODE * j;
            for w in 0..0x10 {
                put32(c, node + 4 * w, 0);
            }
            for i in 0..8 {
                let child = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    CHILDREN + NODE * (8 * j + i)
                };
                put32(c, node + NODE_CHILDREN + 4 * i, child);
            }
            let n_items = pick(&mut r, &[0, 1, 2, 4]);
            for m in 0..n_items {
                let at = ITEMS + ITEM_SIZE * (items + m);
                let next = if m + 1 < n_items { at + ITEM_SIZE } else { 0 };
                for w in 0..0x10 {
                    put32(c, at + 4 * w, 0);
                }
                put32(c, at, next);
            }
            let first = if n_items == 0 {
                0
            } else {
                ITEMS + ITEM_SIZE * items
            };
            put32(c, node + NODE_TYPE2, first);
            items += n_items;
            let present = r.next_u32() % 4 != 0 || (j == 0 && root0_is_count);
            let root = if present { node } else { 0 };
            put32(c, grid + CELL_SIZE * j + CELL_ROOT, root);
            let answers: &[u64] = if o.classes {
                &[
                    0,
                    0,
                    0,
                    2,
                    2,
                    2,
                    1,
                    1,
                    1 << 32,
                    0x1_0000_0002,
                    !0,
                    0xffff_ffff_0000_0000,
                    0x2_0000_0000,
                ]
            } else {
                &[0, 0, 2, 1]
            };
            let answer = pick64(&mut r, answers);
            put64(c, SCRIPT + 8 * j, answer);
        }
        for m in 0..2 {
            let at = ALT_ITEM + ITEM_SIZE * m;
            for w in 0..0x10 {
                put32(c, at + 4 * w, 0);
            }
            put32(c, at, if m == 0 { at + ITEM_SIZE } else { 0 });
        }
        put32(c, ALT_ALIAS, 0);
        put32(c, ALT_COUNT, 2);
        put32(c, ZERO_COUNT, 0);

        let box_low = if r.next_u32() % 4 == 0 {
            r.next_u32()
        } else {
            BOX
        };
        if o.wide && r.next_u32() % 4 != 0 {
            c.g[A0][0] = noncanonical(&mut r, THIS);
            c.g[A1][0] = noncanonical(&mut r, box_low);
        } else {
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(box_low);
        }
    }

    fn run(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00331450__generated,
            a_overlap_list_gather_type2,
            SEEDS,
            &|c, seed| setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: each of the eight cells with and without a tree (a root of zero beside random
    // cell words); the classification answering 0 (the type-2 items of the root: none, one or
    // more, each appended in order; each of the eight child slots null or not, so the subtree
    // callee with its child and the context), 2 (the recursion with its tag, the context twice,
    // the box and the tree and cell registers) and 1 (skipped); the stamp, the item count and
    // the two cached counts at the end. The calls compare through the fakes' log (every
    // register the callee takes, the tag distance, the context copy) and the list, count and
    // stamp through the RAM.
    #[test]
    fn overlap_list_gather_type2_boundary() {
        run(BASIC);
    }

    // Branches: `this` and the box with random upper halves (the box is handed to the
    // classification and the recursion whole, its low word is the one in the context); the
    // classification answers with nonzero upper halves and zero or two low words (only the
    // whole 0 gathers and the whole 2 recurses), all ones, and the like.
    #[test]
    fn overlap_list_gather_type2_wide_boundary() {
        run(Opts {
            wide: true,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the classification changing what the old body reads afterwards: the roots of
    // its cell (held across the call, so the old root is still used) and of the next cell
    // (read afterwards), the type-2 head of the root and its first child (read after the call),
    // the next child pointers (changed by the subtree callee), in random combinations.
    #[test]
    fn overlap_list_gather_type2_callbacks_boundary() {
        run(Opts {
            mask: M_ALL,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the context's list and count pointers read fresh for every append: swapped
    // between the list and two others by the classification, the list pointer equal to the
    // count pointer (the item store hits the count word), and the list pointer equal to the
    // context itself (the first item store overwrites the list pointer, the following ones go
    // behind the first item).
    #[test]
    fn overlap_list_gather_type2_context_boundary() {
        run(Opts {
            modes: true,
            classes: true,
            mask: M_ALL,
            ..BASIC
        });
    }

    // Branches: the grid inside the list: its stamp word is the item count (read before the
    // count is reset) or its first cell's root is the item count (read after the reset: zero,
    // the cell is skipped); the item array overlaps the later cells' words, so appends rewrite
    // roots before they are read.
    #[test]
    fn overlap_list_gather_type2_alias_boundary() {
        run(Opts {
            alias: true,
            classes: true,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at call 0 to 19 (the classification, a subtree or the
    // recursion): nothing after it runs and the RAM written before stays (the cached counts
    // keep their values).
    #[test]
    fn overlap_list_gather_type2_unwind_boundary() {
        run(Opts {
            unwind: true,
            classes: true,
            mask: M_ALL,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn overlap_list_gather_type2_mixed_boundary() {
        run(Opts {
            wide: true,
            classes: true,
            mask: M_ALL,
            modes: true,
            alias: true,
            unwind: true,
        });
    }

    // The fixture reaches what the tests above claim: over the seeds of the basic fixture every
    // callee is called, items are appended and the cached counts are invalidated.
    #[test]
    fn overlap_list_gather_type2_fixture_reaches_branches() {
        let mut calls = [0u32; 4];
        let (mut items, mut done) = (0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, BASIC);
            a_overlap_list_gather_type2(&mut c);
            let n = c.bus.read32(COUNTER);
            for k in 0..n.min(SLOTS) {
                let tag = c.bus.read64(slot_of(k)) as usize;
                calls[tag] += 1;
            }
            items += c.bus.read32(THIS + LIST_COUNT);
            done += (c.bus.read32(THIS + LIST_CACHED_A) == u32::MAX) as u32;
        }
        assert!(calls[1..].iter().all(|&n| n > 0), "calls {calls:?}");
        assert!(items > 0 && done == SEEDS, "{items} {done}");
    }
}
