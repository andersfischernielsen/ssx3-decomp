//! `worldsphtree`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-24`): the teeter's hit response (`AnimTeeter_v43`) and the
//! collision of a cell tree's objects with a query box (`Nash_CollideObjects`).
//!
//! The objects, the cells, the sub-object tables and the matrices stay in guest RAM where the
//! register-level code still reads them, through the named offsets below. Every field is read at
//! the point the old body read it, so a callee that changes the memory is seen by the next read:
//! the teeter reads the hit's index (twice: before and after the matrix getter), the direction,
//! the flag mask, the force, the hit and the matrix after the call; the nash reads a node's cell
//! when its turn comes, the object chain's next word after each collision and each child word
//! after the previous child's subtree call.
//!
//! The register-level callees are called by address with the whole 64-bit registers the old
//! bodies pass: `ModObj_GetMatrixAt` through the object's v-table (a halfword `this` adjustment
//! and the method, read at the call), the classifier, the object collision, the subtree and the
//! recursion of the cell tree.
//!
//! | callee | address | takes | result |
//! |---|---|---|---|
//! | `ModObj_GetMatrixAt(sub-object, index)` (v-table 0x4908f8, slot 0xe8) | 0x3610e0 | `a0 a1` | the matrix pointer (low word used) |
//! | `SpatialKey_ClassifyAABB(node, box)` | 0x328360 | `a0 a1` | 0, 1 or 2, compared as a whole register |
//! | `Cell_CollideObjectEx(ctx, object)`: adds to `*ctx[3]` | 0x336d40 | `a0 a1` | void |
//! | `Cell_CollideObjectsSubtree(cell, ctx)` | 0x3410c0 | `a0 a1` | void |
//! | `Cell_CollideObjectsRecursive(out, ctx, ctx, box, cell, node)` | 0x33dfd8 | `a0 a1 a2 a3 t0 t1` | void |
//!
//! Evidence: the callees' bodies in Ghidra (they read exactly these registers) and the old body's
//! calls. The nash's frame keeps the layout the callees read: the context (the query pointer, the
//! caller's `a2`/`a3`/`t0` words, the pointer to the count) at the frame's start, the query's
//! two quads swapped at `+ 0x20`, the count at `+ 0x40` (the return value, read after the last
//! call) and one flag byte per node at `+ 0x44` (the recursion's `out`, which it only hands
//! on). The old frame also held eight saved registers and two node pointers that nothing reads.
//!
//! Whole registers: the first node's pointer is the nash's whole `a0` (the classifier and the
//! recursion get it as is); the other nodes' are sign-extended low words plus the node offsets.
//! The classifier's result is compared whole (`1 << 32` is neither 0 nor 2). The cell, child,
//! object and count words are 32-bit loads, sign-extended into the callees' registers.
//!
//! Not reproduced on purpose: cycle charges, the event check at the loop back edges, the saved
//! registers and the old 0x100-byte frame (the typed frame is 0x50 bytes), the VU0 registers,
//! accumulator and `Q`, the FPU condition bit, the teeter's stack copies of its vectors, `v0` of
//! the teeter, and the stale argument registers the old bodies leave for callees that take
//! fewer arguments (the matrix getter's `a2`/`a3`, the classifier's, collision's and
//! subtree's `a2`/`a3`).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{NashHash, read_cell, read_hash};
use ssx3_game_base::obj_node::node_instance;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `SpatialKey_ClassifyAABB(node, box)`: 0 (the node's cell is inside the box), 2 (it crosses
/// it) or another result (nothing to do).
const CLASSIFY_BOX: u32 = 0x0032_8360;
/// `Cell_CollideObjectEx(ctx, object)`.
const COLLIDE_OBJECT_EX: u32 = 0x0033_6d40;
/// `Cell_CollideObjectsSubtree(cell, ctx)`.
const COLLIDE_SUBTREE: u32 = 0x0034_10c0;
/// `Cell_CollideObjectsRecursive(out, ctx, ctx, box, cell, node)`.
const COLLIDE_RECURSIVE: u32 = 0x0033_dfd8;

// --- Guest layouts. ----------------------------------------------------------------------------

/// `AnimTeeter`: the sum the force adds to, the direction, the flag mask, the sub-object (whose
/// info pointer's table lists the hit entries) and the v-table pointer.
const T_SUM: u32 = 0x0;
const T_DIR: u32 = 0x8;
const T_MASK: u32 = 0x2c;
const T_SUB: u32 = 0x44;
const T_VTABLE: u32 = 0x50;
/// The sub-object is the teeter's node: its instance word is the info, whose table, the table's
/// entry array and an entry's live word (entries are 16 bytes) are read raw.
#[cfg(test)]
const SUB_INFO: u32 = 0x18;
const INFO_TABLE: u32 = 0x80;
const TABLE_ENTRIES: u32 = 0x8;
const ENTRY_LIVE: u32 = 0x8;
/// The hit's entry index.
const HIT_INDEX: u32 = 0x5c;
/// The v-table's matrix getter: the `this` adjustment halfword and the method.
const VT_MATRIX_ADJUST: u32 = 0xe8;
const VT_MATRIX_AT: u32 = 0xec;
/// The matrix's translation row.
const MATRIX_ROW_3: u32 = 0x30;
/// The force's length limit (100.0).
const FORCE_LIMIT: u32 = 0x42c8_0000;
/// A global quad in `.bss` (written at run time) that the point is taken through the matrix with.
const TEETER_QUAD: u32 = 0x004f_f150;
const NEG_ONE: VuF32 = VuF32(0xbf80_0000);

/// The nash's nodes (0x14 bytes each, the first at the nash) and a node's cell pointer.
const NODES: u32 = 8;
#[cfg(test)]
const NODE_SIZE: u32 = 0x14;
#[cfg(test)]
const NODE_CELL: u32 = 0x10;
/// A cell's key (four words), as the recursion reads it.
const KEY_BYTES: u32 = 0x10;
/// A cell's eight child pointers (from offset 0) and its object chain's head (`lists[0]`).
const CELL_CHILDREN: usize = 8;
#[cfg(test)]
const CELL_OBJECTS: u32 = 0x20;
/// The collision context: the query pointer, the caller's `a2` and `a3` words, the pointer to
/// the count and the caller's `t0` word.
const CTX_QUERY: u32 = 0x0;
const CTX_A2: u32 = 0x4;
const CTX_A3: u32 = 0x8;
const CTX_COUNT: u32 = 0xc;
const CTX_T0: u32 = 0x10;
/// The query's two quads (copied swapped into the frame's box).
const QUERY_NEAR: u32 = 0x20;
const QUERY_FAR: u32 = 0x30;
/// The nash's frame: the context at 0, the box at 0x20, the count at 0x40, one flag byte per
/// node from 0x44.
const FRAME: u32 = 0x50;
const F_BOX: u32 = 0x20;
const F_COUNT: u32 = 0x40;
const F_FLAGS: u32 = 0x44;

// --- Helpers. ----------------------------------------------------------------------------------

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A quadword load (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The VU0 multiply of all four lanes by the broadcast `k`.
fn scale(v: V4, k: VuF32) -> V4 {
    std::array::from_fn(|l| v[l] * k)
}

/// `a . b` as the VU0 sequence does it: the lane products, then `(x + y) + 1.0 * z` and
/// `+ 1.0 * w` through the accumulator.
fn dot4(a: V4, b: V4) -> VuF32 {
    let p: V4 = std::array::from_fn(|l| a[l] * b[l]);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The matrix `m` (four rows) applied to `v`: each lane `m0 * v.x + m1 * v.y + m2 * v.z + m3 *
/// v.w` through the accumulator.
fn mat_mul(m: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = m[0][l] * v[0];
        let acc = VuF32::madd(acc, m[1][l], v[1]);
        let acc = VuF32::madd(acc, m[2][l], v[2]);
        VuF32::madd(acc, m[3][l], v[3])
    })
}

/// `OPMULA.xyz`: `(a.y*b.z, a.z*b.x, a.x*b.y)`.
fn opmula(a: V4, b: V4) -> [VuF32; 3] {
    [a[1] * b[2], a[2] * b[0], a[0] * b[1]]
}

/// `OPMSUB.xyz`: `acc - (a.y*b.z, a.z*b.x, a.x*b.y)`.
fn opmsub(acc: [VuF32; 3], a: V4, b: V4) -> [VuF32; 3] {
    [
        VuF32::msub(acc[0], a[1], b[2]),
        VuF32::msub(acc[1], a[2], b[0]),
        VuF32::msub(acc[2], a[0], b[1]),
    ]
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers the register-level
/// callees read, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`; its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<u64> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- AnimTeeter. -------------------------------------------------------------------------------

/// `AnimTeeter_v43(this, hit, force)`: a hit with a live entry (a non-negative index) and a
/// force longer than 100 turns the teeter: the hit point's offset from the entry's matrix
/// anchor (negated for a negative direction and again when the index's bit is set in the flag
/// mask) is crossed with the force, and the cross product's dot with the point taken through the
/// matrix is added to the sum at `this`.
pub fn anim_teeter_v43(c: &mut Cpu, this: u32, hit: u32, force: u32) -> R<()> {
    let index = rd32(c, at(hit, HIT_INDEX));
    if (index as i32) < 0 {
        return Ok(());
    }
    let sub = at(this, T_SUB);
    let info = node_instance(c, sub);
    let table = rd32(c, at(info, INFO_TABLE));
    let entries = rd32(c, at(table, TABLE_ENTRIES));
    if rd32(c, at(at(entries, index << 4), ENTRY_LIVE)) == 0 {
        return Ok(());
    }
    let vtable = rd32(c, at(this, T_VTABLE));
    let adjust = c.lh(at(vtable, VT_MATRIX_ADJUST)) as u32;
    let method = rd32(c, at(vtable, VT_MATRIX_AT));
    let matrix = call64(c, method, [sx(at(sub, adjust)), sx(index), 0, 0])? as u32;

    let f = rdq(c, force);
    let length = VuF32::sqrt(dot4(f, f));
    if !FpuF32(FORCE_LIMIT).lt(FpuF32(length.0)) {
        return Ok(());
    }
    let rows = [
        rdq(c, matrix),
        rdq(c, at(matrix, 0x10)),
        rdq(c, at(matrix, 0x20)),
        rdq(c, at(matrix, MATRIX_ROW_3)),
    ];
    let anchor = rows[3];
    let point = rdq(c, hit);
    let mut offset: V4 = std::array::from_fn(|l| point[l] - anchor[l]);
    if rdf(c, at(this, T_DIR)).lt(FpuF32::ZERO) {
        offset = scale(offset, NEG_ONE);
    }
    let index = rd32(c, at(hit, HIT_INDEX));
    let mask = rd32(c, at(this, T_MASK));
    if ((mask as i32) >> (index & 31)) & 1 != 0 {
        offset = scale(offset, NEG_ONE);
    }
    let through = mat_mul(rows, rdq(c, TEETER_QUAD));
    let cross = opmsub(opmula(offset, f), f, offset);
    // The cross product's `w` is the third row's `w` minus itself.
    #[allow(clippy::eq_op)]
    let cross = [cross[0], cross[1], cross[2], rows[2][3] - rows[2][3]];
    let turn = dot4(through, cross);
    let sum = rdf(c, at(this, T_SUM)) + FpuF32(turn.0);
    wrf(c, at(this, T_SUM), sum);
    Ok(())
}

// --- Nash. -------------------------------------------------------------------------------------

/// `Nash_CollideObjects(nash, query, a2, a3, t0)`: collide the objects of the cell trees of the
/// nash's eight nodes with the query box and return the count the callees accumulate. A node
/// with a cell is classified against the box: inside (0) collides the cell's objects and
/// subtrees, crossing (2) recurses, anything else (a whole-register compare) does nothing.
pub fn nash_collide_objects(
    c: &mut Cpu,
    nash: u64,
    query: u64,
    a2: u64,
    a3: u64,
    t0: u64,
) -> R<u64> {
    framed(c, FRAME, |c, buf| {
        let query = query as u32;
        let near = rdq(c, at(query, QUERY_NEAR));
        let far = rdq(c, at(query, QUERY_FAR));
        wr32(c, at(buf, CTX_QUERY), query);
        wr32(c, at(buf, CTX_A2), a2 as u32);
        wr32(c, at(buf, CTX_A3), a3 as u32);
        wr32(c, at(buf, CTX_COUNT), at(buf, F_COUNT));
        wr32(c, at(buf, CTX_T0), t0 as u32);
        wrq(c, at(buf, F_BOX), far);
        wrq(c, at(buf, F_BOX + 0x10), near);
        wr32(c, at(buf, F_COUNT), 0);

        let ctx = sx(buf);
        let box_ptr = sx(at(buf, F_BOX));
        for k in 0..NODES {
            let node = if k == 0 {
                nash
            } else {
                sx(at(nash as u32, NashHash::root_offset(k)))
            };
            let cell = read_hash(c, nash as u32, |h| h.roots[k as usize].cell);
            if cell == 0 {
                continue;
            }
            match call64(c, CLASSIFY_BOX, [node, box_ptr, 0, 0])? {
                0 => collide_cell(c, ctx, cell)?,
                2 => {
                    let out = sx(at(buf, F_FLAGS + k));
                    c.g[T0][0] = sx(cell);
                    c.g[T1][0] = node;
                    // The recursion reads the cell's key (the hash's root) through `t1`.
                    c.peek_span(node as u32, KEY_BYTES, |c| {
                        call64(c, COLLIDE_RECURSIVE, [out, ctx, ctx, box_ptr])
                    })?;
                }
                _ => {}
            }
        }
        Ok(sx(rd32(c, at(buf, F_COUNT))))
    })
}

/// A cell inside the box: collide each object of its chain, then call the subtree of each
/// child. The chain's next word and every child word are read after the previous call.
fn collide_cell(c: &mut Cpu, ctx: u64, cell: u32) -> R<()> {
    let mut object = read_cell(c, cell, |n| n.lists[0]);
    while object != 0 {
        call64(c, COLLIDE_OBJECT_EX, [ctx, sx(object), 0, 0])?;
        object = rd32(c, object);
    }
    for i in 0..CELL_CHILDREN {
        let child = read_cell(c, cell, |n| n.children[i]);
        if child != 0 {
            call64(c, COLLIDE_SUBTREE, [sx(child), ctx, 0, 0])?;
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_teeter_v43(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_teeter_v43(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_nash_collide_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = nash_collide_objects(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done64(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_2538, a_anim_teeter_v43, "AnimTeeter_v43"),
    (0x0033_6f30, a_nash_collide_objects, "Nash_CollideObjects"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill, put_vec};
    use std::cell::Cell;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8200;
    const MAGIC: u32 = 0x5e0a_0020;
    const STACK: u32 = crate::difftest::SP;
    /// The call counter, the call number at which the fake unwinds, the outcome the wrappers
    /// store (the whole `v0` at +0, the `pc` at +8), the scheduled mutations (call number,
    /// address, value; 12 bytes each), the scripted whole results (the matrix pointer at
    /// +0; the classifier's answer for node `k` at `8 * k`), the scripted count increments
    /// (16 words) and the journal: one 0x80-byte slot per call.
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10010;
    const MUTS: u32 = DATA + 0x10100;
    const MUT_SLOTS: u32 = 4;
    const SCRIPT: u32 = DATA + 0x10200;
    const ADDS: u32 = DATA + 0x10300;
    const JOURNAL: u32 = DATA + 0x14000;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 128;
    /// The teeter's fixture: the object, the hit, the force, two matrices, the sub-object's
    /// info and table, the v-table and the 256 live entries (16 bytes each).
    const SELF: u32 = DATA + 0x20000;
    const HIT: u32 = DATA + 0x20200;
    const FORCE: u32 = DATA + 0x20300;
    const MAT_A: u32 = DATA + 0x20400;
    const MAT_B: u32 = DATA + 0x20500;
    const INFO: u32 = DATA + 0x20600;
    const TABLE: u32 = DATA + 0x20700;
    const VT: u32 = DATA + 0x20900;
    const ENTRIES: u32 = DATA + 0x21000;
    /// The nash's fixture: the nash, the query, the root cells (0x40 bytes), the opaque child
    /// pointers and the object pool (0x10 bytes each, the chain's next word first).
    const NASH: u32 = DATA + 0x20000;
    const QUERY: u32 = DATA + 0x20100;
    const CELLS: u32 = DATA + 0x21000;
    const CELL_SIZE: u32 = 0x40;
    const KIDS: u32 = DATA + 0x22000;
    const OBJS: u32 = DATA + 0x23000;
    const OBJ_SIZE: u32 = 0x10;
    const OBJ_POOL: u32 = 16;
    /// The real v-table method the teeter's fixture points at.
    const GET_MATRIX_AT: u32 = 0x0036_10e0;
    const FLOATS: [f32; 11] = [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 50.0, -75.0];

    thread_local! {
        /// The paths this test thread's fakes saw (the bits below).
        static SEEN: Cell<u32> = const { Cell::new(0) };
    }

    const SEEN_CLASSIFY_0: u32 = 1 << 0;
    const SEEN_CLASSIFY_2: u32 = 1 << 1;
    const SEEN_CLASSIFY_OTHER: u32 = 1 << 2;
    const SEEN_COLLIDE: u32 = 1 << 3;
    const SEEN_SUBTREE: u32 = 1 << 4;
    const SEEN_RECURSIVE: u32 = 1 << 5;
    const SEEN_UNWIND: u32 = 1 << 6;
    const SEEN_MUTATION: u32 = 1 << 7;
    const SEEN_LATER_NODE: u32 = 1 << 8;
    const SEEN_RECURSIVE_NODE_0: u32 = 1 << 9;
    const SEEN_RECURSIVE_LATER: u32 = 1 << 10;
    const SEEN_COUNT: u32 = 1 << 11;
    const SEEN_MATRIX: u32 = 1 << 12;

    fn note(bit: u32) {
        SEEN.with(|s| s.set(s.get() | bit));
    }

    fn seen() -> u32 {
        SEEN.with(|s| s.get())
    }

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

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the old bodies hand such registers on whole or use their low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    fn quad(c: &mut Cpu, r: &mut Rng, at: u32) {
        let q: [u32; 4] = std::array::from_fn(|_| fpick(r, &FLOATS));
        put_vec(c, at, q);
    }

    // --- The journal and the fake callees. -------------------------------------------------------

    /// A whole register for the journal. The bodies pass buffers of their own frames, which sit
    /// at other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// The scheduled mutations: at call number `n` the word at `address` becomes `value`.
    fn mutate(c: &mut Cpu, n: u32) {
        for i in 0..MUT_SLOTS {
            let at = MUTS + 12 * i;
            if c.bus.read32(at) == n {
                let (a, v) = (c.bus.read32(at + 4), c.bus.read32(at + 8));
                c.bus.write32(a, v);
                note(SEEN_MUTATION);
            }
        }
    }

    /// Open the journal slot of this call: its tag and number, the whole registers `regs` (the
    /// ones the callee takes) at +0x08, the context's query, `a2`, `a3` and `t0` words at +0x40
    /// and the count it points to at +0x38 (`ctx`), the two box quads at +0x60 (`boxed`). Then
    /// apply the scheduled mutations; `None` when this call is the scripted unwind (`pc` is set
    /// to the unwind address). The call number and the slot otherwise.
    fn enter(
        c: &mut Cpu,
        tag: u32,
        regs: &[usize],
        ctx: Option<u32>,
        boxed: Option<u32>,
    ) -> Option<(u32, u32)> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = JOURNAL + SLOT * (n % SLOTS);
        put32(c, at, tag);
        put32(c, at + 4, n);
        for (i, &reg) in regs.iter().enumerate() {
            let v = win(c.g[reg][0]);
            put64(c, at + 8 + 8 * i as u32, v);
        }
        if let Some(ctx) = ctx {
            for (i, off) in [CTX_QUERY, CTX_A2, CTX_A3, CTX_T0].into_iter().enumerate() {
                let w = c.bus.read32(ctx.wrapping_add(off));
                put32(c, at + 0x40 + 4 * i as u32, w);
            }
            let count_at = c.bus.read32(ctx.wrapping_add(CTX_COUNT));
            let count = c.bus.read32(count_at);
            put32(c, at + 0x38, count);
        }
        if let Some(b) = boxed {
            for k in 0..2 {
                let q = c.bus.read128(b.wrapping_add(0x10 * k));
                c.bus.write128(at + 0x60 + 0x10 * k, q);
            }
        }
        mutate(c, n);
        if n == c.bus.read32(UNWIND_AT) {
            note(SEEN_UNWIND);
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some((n, at))
    }

    /// What a collision callee does to the count (the scripted increment of call `n`).
    fn add_count(c: &mut Cpu, ctx: u32, n: u32) {
        let count_at = c.bus.read32(ctx.wrapping_add(CTX_COUNT));
        let add = c.bus.read32(ADDS + 4 * (n % 16));
        let count = c.bus.read32(count_at).wrapping_add(add);
        put32(c, count_at, count);
        if add != 0 {
            note(SEEN_COUNT);
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> Option<u64> = $ans;
                    if let Some(v) = f(c) {
                        answer(c, v)
                    }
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
        // `ModObj_GetMatrixAt(sub-object, index)`: the scripted matrix pointer (a whole
        // register); logs both arguments.
        fake_matrix s12 OVERRIDE_003610E0 f_003610e0__generated |c| {
            enter(c, 1, &[A0, A1], None, None)?;
            note(SEEN_MATRIX);
            Some(c.bus.read64(SCRIPT))
        };
        // `SpatialKey_ClassifyAABB(node, box)`: the scripted answer of the node (a whole
        // register); logs both arguments and the box.
        fake_classify s10 OVERRIDE_00328360 f_00328360__generated |c| {
            let (node, boxed) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            enter(c, 2, &[A0, A1], None, Some(boxed))?;
            let k = node.wrapping_sub(NASH) / NODE_SIZE % NODES;
            let v = c.bus.read64(SCRIPT + 8 * k);
            note(match v {
                0 => SEEN_CLASSIFY_0,
                2 => SEEN_CLASSIFY_2,
                _ => SEEN_CLASSIFY_OTHER,
            });
            if k > 0 {
                note(SEEN_LATER_NODE);
            }
            Some(v)
        };
        // `Cell_CollideObjectEx(ctx, object)`: logs both and the context; adds to the count.
        fake_collide s11 OVERRIDE_00336D40 f_00336d40__generated |c| {
            let ctx = c.g[A0][0] as u32;
            let (n, _) = enter(c, 3, &[A0, A1], Some(ctx), None)?;
            note(SEEN_COLLIDE);
            add_count(c, ctx, n);
            Some(fakes::mix(n as u64))
        };
        // `Cell_CollideObjectsSubtree(cell, ctx)`: logs both and the context; adds to the count.
        fake_subtree s11 OVERRIDE_003410C0 f_003410c0__generated |c| {
            let ctx = c.g[A1][0] as u32;
            let (n, _) = enter(c, 4, &[A0, A1], Some(ctx), None)?;
            note(SEEN_SUBTREE);
            add_count(c, ctx, n);
            Some(fakes::mix(n as u64 ^ 1 << 40))
        };
        // The recursion: the four argument registers and `t0`/`t1` whole, the context and the
        // box; adds to the count.
        fake_recursive s11 OVERRIDE_0033DFD8 f_0033dfd8__generated |c| {
            let (ctx, boxed) = (c.g[A1][0] as u32, c.g[A3][0] as u32);
            let (n, _) = enter(c, 5, &[A0, A1, A2, A3, T0, T1], Some(ctx), Some(boxed))?;
            note(SEEN_RECURSIVE);
            if c.g[T1][0] as u32 == NASH {
                note(SEEN_RECURSIVE_NODE_0);
            } else {
                note(SEEN_RECURSIVE_LATER);
            }
            add_count(c, ctx, n);
            Some(fakes::mix(n as u64 ^ 2 << 40))
        };
    }

    /// The outcome the oracle compares: the `pc` (the unwind address when a callee unwound)
    /// and, when the function returned, its whole `v0` (`with_v0`).
    fn outcome(c: &mut Cpu, ra: u64, with_v0: bool) {
        let pc = c.pc;
        put32(c, RESULT + 8, pc);
        if with_v0 && pc == ra as u32 {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn old_teeter(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_00342538__generated(c);
        outcome(c, ra, false);
    }

    fn typed_teeter(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_anim_teeter_v43(c);
        outcome(c, ra, false);
    }

    fn old_nash(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_00336f30__generated(c);
        outcome(c, ra, true);
    }

    fn typed_nash(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_nash_collide_objects(c);
        outcome(c, ra, true);
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, the counter,
    /// the unwind and the mutations reset, then `fix` (with the seed).
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        SEEN.with(|s| s.set(0));
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, UNWIND_AT, u32::MAX);
                for i in 0..MUT_SLOTS {
                    put32(c, MUTS + 12 * i, u32::MAX);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    /// Schedule a mutation in slot `i`.
    fn schedule(c: &mut Cpu, i: u32, n: u32, at: u32, v: u32) {
        put32(c, MUTS + 12 * i, n);
        put32(c, MUTS + 12 * i + 4, at);
        put32(c, MUTS + 12 * i + 8, v);
    }

    // --- AnimTeeter. ---------------------------------------------------------------------------

    /// The teeter's world. The seed enumerates the cases the branches need: the entry (a negative
    /// index, a dead entry, live ones with the index below 16, in 32..64, in 64..256 and one
    /// whose shifted offset wraps), the force's length (100 exactly twice, just above, a `w` lane
    /// past it, small, random), the direction (negative, positive, negative zero) and the
    /// mask's bit for the index (set or clear). The random parts: the vectors, the matrix, the
    /// v-table's adjustment, the pointers' upper halves, the mutations the matrix getter makes
    /// (the index, the direction, the mask, the force, the hit, the matrix, the sum) and the
    /// unwind.
    fn teeter_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let (entry, length, dir, bit) = (seed % 6, seed / 6 % 6, seed / 36 % 3, seed / 108 % 2);
        fill(c, r, SELF, 0x40);
        fill(c, r, HIT, 0x20);
        fill(c, r, INFO, 0x40);
        fill(c, r, TABLE, 0x10);
        fill(c, r, VT, 0x40);
        fill(c, r, ENTRIES - 0x10, 0x404);
        for e in 0..256 {
            put32(c, ENTRIES + 16 * e + 8, r.next_u32() | 1);
        }
        put32(c, ENTRIES - 8, 1);
        let index = match entry {
            0 => pick(r, &[0xffff_ffff, 0x8000_0000, 0xdead_beef]),
            1 | 2 => r.next_u32() % 16,
            3 => 32 + r.next_u32() % 32,
            4 => 64 + r.next_u32() % 192,
            _ => 0x0fff_ffff,
        };
        if entry == 1 {
            put32(c, ENTRIES + 16 * index + 8, 0);
        }
        put32(c, HIT + 0x5c, index);
        put32(c, SELF + T_SUB + SUB_INFO, INFO);
        put32(c, INFO + INFO_TABLE, TABLE);
        put32(c, TABLE + TABLE_ENTRIES, ENTRIES);
        put32(c, SELF + T_VTABLE, VT);
        let adjust = pick(r, &[0xffec, 0, 4, 0x44, 0x7ffc, 0x8000, 0xfff0]);
        let padding = r.next_u32() << 16;
        put32(c, VT + VT_MATRIX_ADJUST, adjust | padding);
        put32(c, VT + VT_MATRIX_AT, GET_MATRIX_AT);

        let sum = fpick(r, &FLOATS);
        put32(c, SELF + T_SUM, sum);
        let direction = [0xbf80_0000, 0x3f80_0000, 0x8000_0000][dir as usize];
        put32(c, SELF + T_DIR, direction);
        let flag = 1u32 << (index & 31);
        let mask = if bit == 1 {
            r.next_u32() | flag
        } else {
            r.next_u32() & !flag
        };
        put32(c, SELF + T_MASK, mask);
        let fb = |x: f32| x.to_bits();
        let force: [u32; 4] = match length {
            0 => [fb(100.0), 0, 0, 0],
            1 => [0, fb(60.0), 0, fb(80.0)],
            2 => [0x42c8_0001, 0, 0, 0],
            3 => [0, 0, fb(3.0), fb(100.0)],
            4 => [fb(1.0), fb(2.0), fb(3.0), fb(4.0)],
            _ => std::array::from_fn(|_| fpick(r, &FLOATS)),
        };
        put_vec(c, FORCE, force);
        for m in [MAT_A, MAT_B] {
            for k in 0..4 {
                quad(c, r, m + 0x10 * k);
            }
        }
        quad(c, r, HIT);
        quad(c, r, TEETER_QUAD);
        let matrix = pick(r, &[MAT_A, MAT_B, MAT_A + 8, MAT_B + 0xc]);
        let pointer = junk(r, matrix);
        put64(c, SCRIPT, pointer);

        // The matrix getter changes what the body reads after the call.
        for i in 0..MUT_SLOTS {
            if r.next_u32() % 2 == 0 {
                continue;
            }
            let word = 4 * (r.next_u32() % 4);
            let float = fpick(r, &FLOATS);
            let (at, v) = match r.next_u32() % 7 {
                0 => (HIT + 0x5c, pick(r, &[0, 1, 31, 32, 33, 0xffff_ffff, 5])),
                1 => (SELF + T_DIR, pick(r, &[0xbf80_0000, 0x3f80_0000, 0])),
                2 => (SELF + T_MASK, r.next_u32()),
                3 => (FORCE + word, float),
                4 => (HIT + word, float),
                5 => (pick(r, &[MAT_A, MAT_B]) + 4 * (r.next_u32() % 16), float),
                _ => (SELF + T_SUM, float),
            };
            schedule(c, i, 0, at, v);
        }
        let unwind = if r.next_u32() % 8 == 0 { 0 } else { u32::MAX };
        put32(c, UNWIND_AT, unwind);
        let (this, hit) = (junk(r, SELF), junk(r, HIT));
        let force_ptr = FORCE + pick(r, &[0, 0, 4, 8, 12]);
        args64(c, &[this, hit, junk(r, force_ptr)]);
    }

    // Branches: a negative index; a dead entry; the matrix getter called through the v-table
    // (the adjustment a signed halfword, the table's padding random) with the sub-object and
    // the index whole; a force no longer than 100 (exactly 100 included); a longer one with
    // the direction negative, positive or negative zero, the index's mask bit set or clear
    // (indices past 31 shift by their low five bits; the offset of an index that wraps), the
    // matrix pointer's low bits and upper half (a quad access ignores the low bits and the
    // register's upper half is not used), the hit's index, the direction, the mask, the force,
    // the hit, the matrix and the sum read after the call (the getter changes them), an unwind
    // of the getter; the sum the only write.
    #[test]
    fn anim_teeter_v43_boundary() {
        run(old_teeter, typed_teeter, 0x0034_2538, &teeter_world);
        let all = SEEN_MATRIX | SEEN_MUTATION | SEEN_UNWIND;
        assert_eq!(seen() & all, all, "paths seen: {:#x}", seen());
    }

    // --- Nash. ---------------------------------------------------------------------------------

    /// The nash's world: eight nodes with cell pointers (none, their own cell, another node's
    /// cell), the cells' children (none, opaque pointers, with the top bit), their object chains
    /// (none, one to three of the pool, increasing so that no chain loops), the scripted
    /// classifier answer of each node (0, 2, 1, `1 << 32`, `2 | 1 << 32`, ...), the scripted
    /// count increments, the query, the mutations and the unwind.
    fn nash_world(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        fill(c, r, NASH, 0x40);
        fill(c, r, QUERY, 0x20);
        let mut pool = 0;
        for k in 0..NODES {
            let cell = CELLS + CELL_SIZE * k;
            for i in 0..8 {
                let kid = KIDS + 0x10 * (8 * k + i);
                let word = pick(r, &[0, 0, kid, kid, kid | 0x8000_0000]);
                put32(c, cell + 4 * i, word);
            }
            let (mut head, mut prev) = (0, 0);
            for _ in 0..pick(r, &[0, 0, 1, 2, 3]) {
                if pool >= OBJ_POOL {
                    break;
                }
                let object = OBJS + OBJ_SIZE * pool;
                pool += 1;
                fill(c, r, object, 4);
                put32(c, object, 0);
                if prev == 0 {
                    head = object;
                } else {
                    put32(c, prev, object);
                }
                prev = object;
            }
            put32(c, cell + CELL_OBJECTS, head);
            let other = CELLS + CELL_SIZE * (r.next_u32() % NODES);
            let own = pick(r, &[0, cell, cell, cell, other]);
            put32(c, NASH + NODE_SIZE * k + NODE_CELL, own);
            let answers: [u64; 12] = [
                0,
                0,
                0,
                2,
                2,
                2,
                1,
                1 << 32,
                2 | 1 << 32,
                !0,
                0xffff_ffff_0000_0002,
                0x8000_0000_0000_0000,
            ];
            let answer = pick64(r, &answers);
            put64(c, SCRIPT + 8 * k, answer);
        }
        for k in 0..16 {
            let add = pick(r, &[0, 1, 2, 3, 0x7fff_ffff, 0xffff_ffff, 0x8000_0000]);
            put32(c, ADDS + 4 * k, add);
        }

        // Aliasing: the callees change what the body reads next.
        for i in 0..MUT_SLOTS {
            if r.next_u32() % 3 != 0 {
                continue;
            }
            let n = pick(r, &[0, 1, 2, 3, 4, 6, 9]);
            let (at, v) = match r.next_u32() % 4 {
                0 => {
                    let node = r.next_u32() % NODES;
                    let cell = pick(r, &[0, CELLS, CELLS + 0x40, CELLS + 0x80, CELLS + 0x1c0]);
                    (NASH + NODE_SIZE * node + NODE_CELL, cell)
                }
                1 => {
                    let (cell, child) = (r.next_u32() % NODES, r.next_u32() % 8);
                    let kid = pick(r, &[0, KIDS + 0x10, KIDS + 0x20]);
                    (CELLS + CELL_SIZE * cell + 4 * child, kid)
                }
                2 => {
                    let cell = r.next_u32() % NODES;
                    let head = pick(r, &[0, OBJS, OBJS + 0x30, OBJS + 0x70]);
                    (CELLS + CELL_SIZE * cell + CELL_OBJECTS, head)
                }
                _ => {
                    let object = r.next_u32() % (OBJ_POOL - 1);
                    let next = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        OBJS + OBJ_SIZE * (object + 1 + r.next_u32() % (OBJ_POOL - 1 - object))
                    };
                    (OBJS + OBJ_SIZE * object, next)
                }
            };
            schedule(c, i, n, at, v);
        }
        let unwind = pick(r, &[u32::MAX, u32::MAX, u32::MAX, 0, 1, 2, 3, 5, 8, 12]);
        put32(c, UNWIND_AT, unwind);
        let nash = junk(r, NASH);
        let skew = pick(r, &[0, 0, 4, 8, 0xc]);
        let query = junk(r, QUERY + skew);
        let (a2, a3, t0) = (word64(r), word64(r), word64(r));
        args64(c, &[nash, query, a2, a3]);
        c.g[T0][0] = t0;
    }

    // Branches: each node's cell none or set (the nodes in order; the first's pointer whole, the
    // later ones' derived from the low word); the classifier's answer 0 (the cell's object chain
    // empty or not, each object collided with the context and the chain's next word read after
    // the call; the eight children, none or set, each read after the previous call, the first
    // right after the chain), 2 (the recursion with the flag, the context twice, the box, the
    // cell and the node; the first node's whole), 1 and results whose low word is 0 or 2 but
    // whose upper half is not (nothing is called); the query's two quads copied swapped into
    // the frame's box; the context's query, `a2`, `a3` and `t0` words; the count the callees
    // add to returned last, sign-extended; the nodes' cell pointers, the children, the chains'
    // heads and next words changed by the callees; an unwind of any call ends the function.
    #[test]
    fn nash_collide_objects_boundary() {
        run(old_nash, typed_nash, 0x0033_6f30, &nash_world);
        let all = SEEN_CLASSIFY_0
            | SEEN_CLASSIFY_2
            | SEEN_CLASSIFY_OTHER
            | SEEN_COLLIDE
            | SEEN_SUBTREE
            | SEEN_RECURSIVE
            | SEEN_RECURSIVE_NODE_0
            | SEEN_RECURSIVE_LATER
            | SEEN_LATER_NODE
            | SEEN_UNWIND
            | SEEN_MUTATION
            | SEEN_COUNT;
        assert_eq!(seen() & all, all, "paths seen: {:#x}", seen());
    }
}
