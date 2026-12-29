//! The teeter's hit response (`AnimTeeter_v43`), native.
//!
//! The object, the sub-object tables and the matrix stay in guest RAM where the register-level code
//! still reads them. Every field is read at the point the old body read it, so a callee that
//! changes the memory is seen by the next read: the hit's index twice (before and after the matrix
//! getter), the direction, the flag mask, the force, the hit and the matrix after the call.
//!
//! The matrix getter (`ModObj_GetMatrixAt(sub-object, index)`, 0x3610e0) is called through the
//! object's v-table (a halfword `this` adjustment and the method, read at the call) with whole
//! 64-bit registers; the low word of its answer is the matrix.
//!
//! Not reproduced on purpose: cycle charges, the saved registers, the VU0 registers, accumulator
//! and `Q`, the FPU condition bit, the stack copies of the vectors, `v0`, and the stale `a2`/`a3`
//! of the matrix getter.

use crate::abi::arg;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::node_instance;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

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

// --- Adapters. ---------------------------------------------------------------------------------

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

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0034_2538, a_anim_teeter_v43, "AnimTeeter_v43")];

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
    /// address, value; 12 bytes each), the scripted whole matrix pointer and the journal: one 0x80-byte slot per call.
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10010;
    const MUTS: u32 = DATA + 0x10100;
    const MUT_SLOTS: u32 = 4;
    const SCRIPT: u32 = DATA + 0x10200;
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
    /// The real v-table method the teeter's fixture points at.
    const GET_MATRIX_AT: u32 = 0x0036_10e0;
    const FLOATS: [f32; 11] = [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0, 4.0, 50.0, -75.0];

    thread_local! {
        /// The paths this test thread's fakes saw (the bits below).
        static SEEN: Cell<u32> = const { Cell::new(0) };
    }

    const SEEN_UNWIND: u32 = 1 << 6;
    const SEEN_MUTATION: u32 = 1 << 7;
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

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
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
    /// ones the callee takes) at +0x08. Then apply the scheduled mutations; `None` when this call is
    /// the scripted unwind (`pc` is set to the unwind address).
    fn enter(c: &mut Cpu, tag: u32, regs: &[usize]) -> Option<()> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = JOURNAL + SLOT * (n % SLOTS);
        put32(c, at, tag);
        put32(c, at + 4, n);
        for (i, &reg) in regs.iter().enumerate() {
            let v = win(c.g[reg][0]);
            put64(c, at + 8 + 8 * i as u32, v);
        }
        mutate(c, n);
        if n == c.bus.read32(UNWIND_AT) {
            note(SEEN_UNWIND);
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(())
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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // `ModObj_GetMatrixAt(sub-object, index)`: the scripted matrix pointer (a whole
        // register); logs both arguments.
        fake_matrix s12 OVERRIDE_003610E0 f_003610e0__generated |c| {
            enter(c, 1, &[A0, A1])?;
            note(SEEN_MATRIX);
            Some(c.bus.read64(SCRIPT))
        };
    }

    /// The outcome the oracle compares: the `pc` (the unwind address when a callee unwound)
    /// and, when the function returned, its whole `v0` (`with_v0`).
    fn outcome(c: &mut Cpu) {
        let pc = c.pc;
        put32(c, RESULT, pc);
    }

    fn old_teeter(c: &mut Cpu) {
        ssx3_ee::s11::f_00342538__generated(c);
        outcome(c);
    }

    fn typed_teeter(c: &mut Cpu) {
        a_anim_teeter_v43(c);
        outcome(c);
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
}
