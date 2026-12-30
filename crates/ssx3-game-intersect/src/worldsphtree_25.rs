//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-25`): the nash rider's closest object contact
//! (`Nash_FindClosestObjectContact`) and four small leaves of the collision volumes' vtables.
//!
//! `Nash_FindClosestObjectContact` asks the object collision (`Nash_CollideObjects`) for up to
//! 128 hits in guest memory lent below `sp` (`scratch::lend`: the callee fills it), takes the query's reference parameter from its virtual slot 3 and keeps
//! the hit whose parameter is closest to it; on a tie an object hit beats an instance hit and
//! the lower id wins. The winning 0x80-byte hit goes to `out` as quadword pairs, in the old
//! order (`out` may overlap the lent array), and its parameter at `+0x40` is the answer. The query,
//! the hits, the objects, the instances and the query's vtable stay in guest RAM, read through
//! the named offsets below, every one at the point the old body read it (after the object
//! collision and the virtual call, which may change them); the first hit's parameter is read
//! after the virtual call too. The tie-break reads are the old body's reads in the old order.
//!
//! Whole registers: the fourth argument goes on to the object collision as it came (`t0`, all
//! 64 bits), the first two as they came; the hit count is the whole `v0`: zero (all 64 bits) is
//! no contact, a negative count (never answered by the real collision) behaves as one hit like
//! the old loop (its first hit is copied), and a count above 128 (the old loop would run past
//! its array, or for ever for a count with high bits) stops the machine with a message. `sp` is
//! put back whether the callees come back or not.
//!
//! The leaves: `CollSphereTree_ResetTransform` makes the original tree current again and clears
//! the transformed flag (`cWorldSphTree::UnTransform`), `Nash_ReturnSelf` answers its first
//! argument whole (all 64 bits of `v0`), `CollVolume_RefineTriangleHit` does nothing and
//! `CollSegment_GetDiameter` answers the segment's ideal parameter at `+0xa0` in `f0`. All the
//! state stays in RAM (register-level code reads it).
//!
//! Not reproduced on purpose: cycle charges, event delivery on the old loop back edges, the
//! saved registers of the old frame, the old body's empty 128-step stack probe (it only copies
//! `a3` to `t0`, which is set once here), the stale argument registers the old bodies leave for
//! callees that do not read them, the FPU leftovers and condition bit, the stale `v0`/`v1` and
//! the floats the old bodies leave behind, the variadic spill of `Nash_ReturnSelf` below `sp`
//! and the scratch `v0` of `CollSphereTree_ResetTransform`. No kernel service is used.

use crate::abi::{arg64, ret, set_fret};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Nash_CollideObjects(nash, query, hits, 128; t0 = full)`: writes the hits, answers their
/// count (the whole `v0`). Native too (`worldsphtree_24`); called by address like the old body
/// did, so the register-level and the native side meet at the same boundary.
const NASH_COLLIDE_OBJECTS: u32 = 0x0033_6f30;

// --- Guest data. -----------------------------------------------------------------------------

/// The guest memory lent to the object collision: the hit array at its bottom, then 0x50 bytes
/// nothing reads. The array stays at the old frame's address (its size, not only the array's):
/// a pointer 0x4050 bytes below the caller's `sp` is past the 0x4000-byte stack window the
/// boundary harness counts as one token, so the two sides must hand on the same address.
const HITS_LENT: u32 = 0x4050;
/// The most hits `Nash_CollideObjects` is asked for.
const HIT_CAPACITY: u32 = 0x80;
/// One hit: the parameter at `+0x40` (float), the object at `+0x50` and the instance at `+0x54`
/// (pointers).
const HIT_SIZE: u32 = 0x80;
const HIT_DIST: u32 = 0x40;
const HIT_OBJECT: u32 = 0x50;
const HIT_INSTANCE: u32 = 0x54;
/// The id word of a hit's object and of a hit's instance.
const OBJECT_ID: u32 = 0x78;
const INSTANCE_ID: u32 = 0x150;
/// The query's vtable pointer, and the slot of its reference parameter in the vtable: the
/// `this` adjustment (halfword) at `+0x18`, the function at `+0x1c`.
const QUERY_VTABLE: u32 = 0x50;
const REF_PARAM_SLOT: u32 = 0x18;
/// The answer for no hit.
const NO_CONTACT: FpuF32 = FpuF32(0xbf80_0000);

/// The segment's ideal parameter (`CollSegment_GetDiameter`).
const SEGMENT_IDEAL_PARAM: u32 = 0xa0;

/// The sphere tree wrapper: the transformed flag, the current tree and the original tree.
const TREE_TRANSFORMED: u32 = 0x04;
const TREE_CURRENT: u32 = 0x60;
const TREE_ORIGINAL: u32 = 0x64;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A guest call whose argument registers are whole 64-bit words (the registers `t0`.. are the
/// caller's to set); its `v0`, all 64 bits.
fn gcall64(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// Stop the machine with a diagnostic at `pc`; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, pc: u32, msg: &str) -> Unwound {
    c.fatal(pc, msg);
    Unwound
}

// --- Nash_FindClosestObjectContact. ----------------------------------------------------------

/// Whether `hit` (parameter equal to the best's) beats `best` on the tie-break: an object hit
/// beats an instance hit, two object hits go by the lower object id, two instance hits by the
/// lower instance id (unsigned compares). The reads are the old body's, in its order.
fn wins_tie(c: &mut Cpu, hit: u32, best: u32) -> bool {
    let object = rd32(c, hit.wrapping_add(HIT_OBJECT));
    let best_object = rd32(c, best.wrapping_add(HIT_OBJECT));
    if object != 0 {
        if best_object == 0 {
            return true;
        }
        let id = rd32(c, object.wrapping_add(OBJECT_ID));
        let best_id = rd32(c, best_object.wrapping_add(OBJECT_ID));
        id < best_id
    } else if best_object != 0 {
        false
    } else {
        let best_instance = rd32(c, best.wrapping_add(HIT_INSTANCE));
        let instance = rd32(c, hit.wrapping_add(HIT_INSTANCE));
        let best_id = rd32(c, best_instance.wrapping_add(INSTANCE_ID));
        let id = rd32(c, instance.wrapping_add(INSTANCE_ID));
        id < best_id
    }
}

/// `float Nash_FindClosestObjectContact(nash, query, out, full)`: the hit nearest the query's
/// reference parameter is copied to `out` and its parameter answered; -1.0 when there is no hit.
fn nash_find_closest_object_contact(
    c: &mut Cpu,
    nash: u64,
    query: u64,
    out: u32,
    full: u64,
) -> R<FpuF32> {
    lend(c, HITS_LENT, |c, hits| {
        c.g[T0][0] = full;
        let count = gcall64(
            c,
            NASH_COLLIDE_OBJECTS,
            [nash, query, sx(hits), HIT_CAPACITY as u64],
        )? as i64;
        if count == 0 {
            return Ok(NO_CONTACT);
        }
        if count > HIT_CAPACITY as i64 {
            return Err(halt(
                c,
                0x0033_78c0,
                "Nash_FindClosestObjectContact: the object query answered more hits than the buffer holds",
            ));
        }

        // The reference parameter: the query's virtual slot 3, with its `this` adjustment.
        let query = query as u32;
        let table = rd32(c, query.wrapping_add(QUERY_VTABLE));
        let delta = c.lh(table.wrapping_add(REF_PARAM_SLOT)) as u32;
        let target = rd32(c, table.wrapping_add(REF_PARAM_SLOT + 4));
        gcall64(c, target, [sx(query.wrapping_add(delta)), 0, 0, 0])?;
        let reference = FpuF32(c.f[0]);

        let mut best = 0;
        let mut best_gap = (rdf(c, hits.wrapping_add(HIT_DIST)) - reference).abs();
        for i in 1..count.max(0) as u32 {
            let hit = hits.wrapping_add(HIT_SIZE * i);
            let gap = (rdf(c, hit.wrapping_add(HIT_DIST)) - reference).abs();
            if gap.lt(best_gap) {
                best_gap = gap;
                best = i;
            } else if gap.eq_s(best_gap) && wins_tie(c, hit, hits.wrapping_add(HIT_SIZE * best)) {
                best = i;
            }
        }

        // Two quadwords at a time, as the old copy did (`out` may overlap the source).
        let from = hits.wrapping_add(HIT_SIZE * best);
        for k in 0..4 {
            let at = 0x20 * k;
            let lo = c.bus.read128(from.wrapping_add(at));
            let hi = c.bus.read128(from.wrapping_add(at + 0x10));
            c.bus.write128(out.wrapping_add(at), lo);
            c.bus.write128(out.wrapping_add(at + 0x10), hi);
        }
        Ok(rdf(c, out.wrapping_add(HIT_DIST)))
    })
}

// --- The leaves. -----------------------------------------------------------------------------

/// `void CollSphereTree_ResetTransform(this)`: the original tree is current again and the
/// transformed flag is cleared (the old body's order: the original read, the flag, the current).
fn coll_sphere_tree_reset_transform(c: &mut Cpu, this: u32) {
    let original = rd32(c, this.wrapping_add(TREE_ORIGINAL));
    wr32(c, this.wrapping_add(TREE_TRANSFORMED), 0);
    wr32(c, this.wrapping_add(TREE_CURRENT), original);
}

/// `void* Nash_ReturnSelf(this, ...)`: the first argument, all 64 bits.
fn nash_return_self(this: u64) -> u64 {
    this
}

/// `void CollVolume_RefineTriangleHit(...)`: nothing to refine.
fn coll_volume_refine_triangle_hit() {}

/// `float CollSegment_GetDiameter(this)`: the segment's ideal parameter.
fn coll_segment_get_diameter(c: &mut Cpu, this: u32) -> FpuF32 {
    rdf(c, this.wrapping_add(SEGMENT_IDEAL_PARAM))
}

// --- Adapters. -------------------------------------------------------------------------------

fn a_nash_find_closest_object_contact(c: &mut Cpu) {
    adapt(c, e_nash_find_closest_object_contact)
}

fn e_nash_find_closest_object_contact(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(nash_find_closest_object_contact(
        c,
        a.d(0),
        a.d(1),
        a.w(2),
        a.d(3),
    )?))
}

fn a_coll_sphere_tree_reset_transform(c: &mut Cpu) {
    adapt(c, e_coll_sphere_tree_reset_transform)
}

fn e_coll_sphere_tree_reset_transform(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    coll_sphere_tree_reset_transform(c, this);
    Ok(Out::VOID)
}

fn a_nash_return_self(c: &mut Cpu) {
    c.g[V0][0] = nash_return_self(arg64(c, 0));
    ret(c);
}

fn a_coll_volume_refine_triangle_hit(c: &mut Cpu) {
    coll_volume_refine_triangle_hit();
    ret(c);
}

fn a_coll_segment_get_diameter(c: &mut Cpu) {
    adapt(c, e_coll_segment_get_diameter)
}

fn e_coll_segment_get_diameter(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::fpu(coll_segment_get_diameter(c, this)))
}

/// The replacements of this unit: (address, adapter, name).
/// Nash_FindClosestObjectContact called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_nash_find_closest_object_contact(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003378c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_nash_find_closest_object_contact)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = nash_find_closest_object_contact(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2,
            ssx3_ee_rt::cpu::sx(x3),
        );
        if let Ok(v) = r {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0033_78c0,
        a_nash_find_closest_object_contact,
        "Nash_FindClosestObjectContact",
    ),
    (
        0x0033_0778,
        a_coll_sphere_tree_reset_transform,
        "CollSphereTree_ResetTransform",
    ),
    (0x0033_88e0, a_nash_return_self, "Nash_ReturnSelf"),
    (
        0x0034_0a08,
        a_coll_volume_refine_triangle_hit,
        "CollVolume_RefineTriangleHit",
    ),
    (
        0x0034_0a10,
        a_coll_segment_get_diameter,
        "CollSegment_GetDiameter",
    ),
];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP as STACK, fill, fresh};
    use std::cell::Cell;

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x81f0;
    const MAGIC: u32 = 0x5e0a_001f;
    const SALT: u64 = MAGIC as u64;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x70000`): the fake call counter, the call
    // index that unwinds (none: all ones), the effect switches of the fakes, the number of hits
    // the collide fake writes, the whole hit count it answers, the words the effects write (8)
    // and the journal: one 0x80-byte record per fake call (the id, the eight argument registers
    // `a0..a3`, `t0..t3` whole at +0x08, the words the fake looked at from +0x48). The wrappers
    // store what the oracle compares in `RESULT`: the answer in `f0` at +0, the `pc` at +4, the
    // `sp` at +8 (a callee that did not come back leaves the frame down), `v0` at +0x10 and the
    // registers a no-op must leave alone from +0x18.
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATE: u32 = DATA + 0x1_0008;
    const WRITTEN: u32 = DATA + 0x1_000c;
    const ANS: u32 = DATA + 0x1_0020;
    const MUT_WORDS: u32 = DATA + 0x1_0040;
    const RESULT: u32 = DATA + 0x1_0200;
    const JOURNAL: u32 = DATA + 0x1_0300;
    /// The effect switches: the collide fake swaps the query's vtable; the reference fakes
    /// change one hit's parameter and the first object's and instance's id.
    const MUT_VTABLE: u32 = 1;
    const MUT_DIST: u32 = 2;
    const MUT_ID: u32 = 4;

    // Fixture data: the scripted hits the collide fake copies, the output, four objects and
    // four instances, the nash, the four vtables of the query (one per slot-3 implementation),
    // the query (its `this` adjustments reach 0x8000 either way: that arena is the query's
    // alone) and the leaves' object.
    const HITS_SRC: u32 = DATA + 0x2_0000;
    const OUT: u32 = DATA + 0x2_5000;
    const OBJS: u32 = DATA + 0x2_6000;
    const INSTS: u32 = DATA + 0x2_7000;
    const NASH: u32 = DATA + 0x2_8000;
    const VTS: u32 = DATA + 0x2_9000;
    const QUERY: u32 = DATA + 0x4_0000;
    const THIS: u32 = DATA + 0x5_0000;
    /// The hit array of both bodies (the old frame's bottom).
    const BUF: u32 = STACK - HITS_LENT;

    /// The real slot-3 (`GetDiameter`) implementations the query's vtables point at, one vtable
    /// each: `CollSegment_GetDiameter` (`f0 = *(a0 + 0xa0)`), `CollSphere_GetDiameter` (-1.0
    /// when `*a0` is zero, else twice `*(a0 + 0x70)`), the sphere tree's and the hull's (the
    /// fakes below answer a word of the object); none reads an argument register but `a0`.
    const REF_LINE: u32 = 0x0034_0a10;
    const REF_SPHERE: u32 = 0x0034_0a18;
    const REF_TREE: u32 = 0x0033_06d8;
    const REF_HULL: u32 = 0x0032_f8c0;
    const TARGETS: [u32; 4] = [REF_LINE, REF_SPHERE, REF_TREE, REF_HULL];

    /// Object and instance ids: equal ones, the top bit (the compares are unsigned), all ones.
    const IDS: [u32; 6] = [0, 1, 2, 3, 0x8000_0000, 0xffff_ffff];
    /// The `this` adjustments of the vtable slots (halfwords, some negative).
    const DELTAS: [i32; 7] = [0, 0x10, -0x10, 0x100, -0x100, 0x7ff0, -0x8000];

    thread_local! {
        /// The paths this test thread saw (the bits below).
        static SEEN: Cell<u32> = const { Cell::new(0) };
    }

    const SEEN_NONE: u32 = 1 << 0;
    const SEEN_NEGATIVE: u32 = 1 << 1;
    const SEEN_ONE: u32 = 1 << 2;
    const SEEN_MANY: u32 = 1 << 3;
    const SEEN_FULL: u32 = 1 << 4;
    const SEEN_CLOSER: u32 = 1 << 5;
    const SEEN_FARTHER: u32 = 1 << 6;
    const SEEN_TIE_OBJECTS_WIN: u32 = 1 << 7;
    const SEEN_TIE_OBJECTS_LOSE: u32 = 1 << 8;
    const SEEN_TIE_OBJECT_OVER_NONE: u32 = 1 << 9;
    const SEEN_TIE_NONE_UNDER_OBJECT: u32 = 1 << 10;
    const SEEN_TIE_INSTANCES_WIN: u32 = 1 << 11;
    const SEEN_TIE_INSTANCES_LOSE: u32 = 1 << 12;
    const SEEN_UNWIND_COLLIDE: u32 = 1 << 13;
    const SEEN_UNWIND_REF: u32 = 1 << 14;
    const SEEN_SWAP: u32 = 1 << 15;
    const SEEN_MUT_DIST: u32 = 1 << 16;
    const SEEN_MUT_ID: u32 = 1 << 17;
    const SEEN_KIND_LINE: u32 = 1 << 18;
    const SEEN_KIND_SPHERE: u32 = 1 << 19;
    const SEEN_KIND_TREE: u32 = 1 << 20;
    const SEEN_KIND_HULL: u32 = 1 << 21;
    const SEEN_OUT_OVERLAP: u32 = 1 << 22;
    const SEEN_OUT_SKEW: u32 = 1 << 23;
    const SEEN_NASH_IS_QUERY: u32 = 1 << 24;
    const SEEN_KIND: [u32; 4] = [
        SEEN_KIND_LINE,
        SEEN_KIND_SPHERE,
        SEEN_KIND_TREE,
        SEEN_KIND_HULL,
    ];

    fn note(bit: u32) {
        SEEN.with(|s| s.set(s.get() | bit));
    }

    fn seen() -> u32 {
        SEEN.with(|s| s.get())
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_f(c: &mut Cpu, a: u32, x: f32) {
        c.bus.write32(a, x.to_bits());
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // The upper half of a register word: random on one seed in four (a word the old body only
    // uses as an address has no upper half to carry), else 0.
    fn high(r: &mut Rng) -> u64 {
        if r.next_u32() % 4 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        }
    }

    // A float's bits: one of `of`, one time in eight an edge case (zeros, denormals, the
    // exponent 255, ...).
    fn fl(r: &mut Rng, of: &[f32]) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pick(r, of).to_bits()
        }
    }

    // What the slot-3 implementation of vtable `kind` answers for `this`.
    fn slot_value(c: &mut Cpu, kind: usize, this: u32) -> u32 {
        match kind {
            0 => c.bus.read32(this.wrapping_add(0xa0)),
            1 => {
                if c.bus.read32(this) == 0 {
                    NO_CONTACT.0
                } else {
                    let half = FpuF32(c.bus.read32(this.wrapping_add(0x70)));
                    (half + half).0
                }
            }
            2 => c.bus.read32(this.wrapping_add(0x60)),
            _ => c.bus.read32(this.wrapping_add(0x20)),
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). -----------------

    // One journal record: the fake's id, the argument registers its real callee reads (the
    // first `a` of `a0..a3`, the first `t` of `t0..t3`, whole 64 bits; the others are not
    // recorded: a stale register the callee never reads may differ) and the words the fake
    // looked at; the call's number. The two sides must write the same record.
    fn journal(c: &mut Cpu, id: u64, a: usize, t: usize, seen: &[u32]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n.wrapping_add(1));
        let at = JOURNAL + 0x80 * (n % 16);
        put64(c, at, id);
        for i in 0..8 {
            let (reg, read) = if i < 4 {
                (A0 + i, i < a)
            } else {
                (T0 + i - 4, i - 4 < t)
            };
            let v = if read { c.g[reg][0] } else { 0 };
            put64(c, at + 8 + 8 * i as u32, v);
        }
        for i in 0..14 {
            let w = seen.get(i).copied().unwrap_or(0);
            put32(c, at + 0x48 + 4 * i as u32, w);
        }
        n
    }

    // Return the answer `v` (all of `v0`, if any), or unwind when this is the call the fixture
    // picked.
    fn finish(c: &mut Cpu, id: u64, n: u32, v: Option<u64>) {
        if let Some(v) = v {
            c.g[V0][0] = v;
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            note(if id == 1 {
                SEEN_UNWIND_COLLIDE
            } else {
                SEEN_UNWIND_REF
            });
            0xdead_0000 | (n << 4)
        } else {
            c.g[RA][0] as u32
        };
    }

    // `Nash_CollideObjects` (reads `a0..a3` and `t0`): the scripted hits are written to `a2`
    // (a callee that writes memory the caller reads again), the query's vtable may change (to
    // another of the four), and the whole `v0` is the scripted count.
    fn body_collide(c: &mut Cpu) {
        let n = journal(c, 1, 4, 1, &[]);
        let out = c.g[A2][0] as u32;
        for i in 0..c.bus.read32(WRITTEN) * 0x20 {
            let w = c.bus.read32(HITS_SRC + 4 * i);
            put32(c, out.wrapping_add(4 * i), w);
        }
        if c.bus.read32(MUTATE) & MUT_VTABLE != 0 {
            let query = c.g[A1][0] as u32;
            let to = c.bus.read32(MUT_WORDS + 0x10) % 4;
            put32(c, query.wrapping_add(QUERY_VTABLE), VTS + 0x100 * to);
            note(SEEN_SWAP);
        }
        let v = c.bus.read64(ANS);
        finish(c, 1, n, Some(v));
    }

    // What the query's reference implementations may change (they see the hit buffer at `sp`:
    // both bodies keep it there): one hit's parameter, the first object's id and the first
    // instance's id.
    fn change_hits(c: &mut Cpu) {
        let m = c.bus.read32(MUTATE);
        if m & MUT_DIST != 0 {
            let buf = c.g[SP][0] as u32;
            let hit = c.bus.read32(MUT_WORDS + 0xc);
            let w = c.bus.read32(MUT_WORDS);
            put32(c, buf.wrapping_add(HIT_SIZE * hit + HIT_DIST), w);
            note(SEEN_MUT_DIST);
        }
        if m & MUT_ID != 0 {
            let object = c.bus.read32(MUT_WORDS + 4);
            let instance = c.bus.read32(MUT_WORDS + 8);
            put32(c, OBJS + OBJECT_ID, object);
            put32(c, INSTS + INSTANCE_ID, instance);
            note(SEEN_MUT_ID);
        }
    }

    // A slot-3 implementation (reads `a0`): `f0` as `slot_value` says; the journal keeps the
    // answer.
    fn body_ref(c: &mut Cpu, kind: usize) {
        let this = c.g[A0][0] as u32;
        let v = slot_value(c, kind, this);
        let n = journal(c, 2 + kind as u64, 1, 0, &[v]);
        change_hits(c);
        c.f[0] = v;
        note(SEEN_KIND[kind]);
        finish(c, 2 + kind as u64, n, None);
    }

    fn body_ref_line(c: &mut Cpu) {
        body_ref(c, 0)
    }

    fn body_ref_sphere(c: &mut Cpu) {
        body_ref(c, 1)
    }

    fn body_ref_tree(c: &mut Cpu) {
        body_ref(c, 2)
    }

    fn body_ref_hull(c: &mut Cpu) {
        body_ref(c, 3)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_collide body_collide s11 OVERRIDE_00336F30 f_00336f30__generated;
        fake_ref_line body_ref_line s11 OVERRIDE_00340A10 f_00340a10__generated;
        fake_ref_sphere body_ref_sphere s11 OVERRIDE_00340A18 f_00340a18__generated;
        fake_ref_tree body_ref_tree s11 OVERRIDE_003306D8 f_003306d8__generated;
        fake_ref_hull body_ref_hull s11 OVERRIDE_0032F8C0 f_0032f8c0__generated;
    }

    // A scrambled machine at `entry`, the fakes armed, the bookkeeping cleared; on one seed in
    // seven the fake call numbered `(seed / 7) % calls` unwinds (`calls`: the most fake calls
    // the function makes).
    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        for cell in [COUNTER, MUTATE, WRITTEN] {
            put32(c, cell, 0);
        }
        let unwind = if seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, unwind);
        r
    }

    fn run(typed: fn(&mut Cpu), entry: u32, calls: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = prepare(c, seed, entry, calls);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The leaves call nothing: no fakes, only the scrambled machine.
    fn run_leaf(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // What the oracle compares (it compares RAM, not registers): the `pc` the function ended
    // with, and, when it came back, `sp` and the result its caller reads.
    fn rec_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    fn rec_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT + 0x10, v);
    }

    // A no-op leaves every register alone.
    fn rec_regs(c: &mut Cpu) {
        let regs = [V0, V1, A0, A1, A2, A3];
        for (i, reg) in regs.into_iter().enumerate() {
            let v = c.g[reg];
            c.bus.write64(RESULT + 0x18 + 0x10 * i as u32, v[0]);
            c.bus.write64(RESULT + 0x20 + 0x10 * i as u32, v[1]);
        }
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    fn rec_none(_: &mut Cpu) {}

    macro_rules! wrapped {
        ($name:ident, $f:expr, $rec:ident) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                // `sp` only when the function came back: after an unwind the old body left its
                // frame open, the typed one gave its lent memory back.
                let (pc, sp) = (c.pc, c.g[SP][0]);
                c.bus.write32(RESULT + 4, pc);
                if pc == ra {
                    c.bus.write64(RESULT + 8, sp);
                    $rec(c);
                }
            }
        };
    }

    wrapped!(new_nash, a_nash_find_closest_object_contact, rec_f0);
    wrapped!(new_reset, a_coll_sphere_tree_reset_transform, rec_none);
    wrapped!(new_self, a_nash_return_self, rec_v0);
    wrapped!(new_refine, a_coll_volume_refine_triangle_hit, rec_regs);
    wrapped!(new_diameter, a_coll_segment_get_diameter, rec_f0);

    // --- Nash_FindClosestObjectContact. ------------------------------------------------------

    // The fixture's expected paths, taken from the scripted hits as the old loop would meet
    // them (only for the seeds where nothing changes the data after the calls): the closer and
    // the farther hits and every outcome of the tie-break. A test-side model of the walk, used
    // for the coverage check only; the oracle decides the result.
    fn note_paths(c: &mut Cpu, count: u32, reference: FpuF32) {
        let hit = |i: u32| HITS_SRC + HIT_SIZE * i;
        let dist = |c: &mut Cpu, i: u32| FpuF32(c.bus.read32(hit(i) + HIT_DIST));
        let mut best = 0;
        let mut best_gap = (dist(c, 0) - reference).abs();
        for i in 1..count {
            let gap = (dist(c, i) - reference).abs();
            if gap.lt(best_gap) {
                note(SEEN_CLOSER);
                best_gap = gap;
                best = i;
            } else if !gap.eq_s(best_gap) {
                note(SEEN_FARTHER);
            } else {
                let object = c.bus.read32(hit(i) + HIT_OBJECT);
                let best_object = c.bus.read32(hit(best) + HIT_OBJECT);
                let wins = if object != 0 {
                    if best_object == 0 {
                        note(SEEN_TIE_OBJECT_OVER_NONE);
                        true
                    } else {
                        let id = c.bus.read32(object + OBJECT_ID);
                        let best_id = c.bus.read32(best_object + OBJECT_ID);
                        note(if id < best_id {
                            SEEN_TIE_OBJECTS_WIN
                        } else {
                            SEEN_TIE_OBJECTS_LOSE
                        });
                        id < best_id
                    }
                } else if best_object != 0 {
                    note(SEEN_TIE_NONE_UNDER_OBJECT);
                    false
                } else {
                    let instance = c.bus.read32(hit(i) + HIT_INSTANCE);
                    let best_instance = c.bus.read32(hit(best) + HIT_INSTANCE);
                    let id = c.bus.read32(instance + INSTANCE_ID);
                    let best_id = c.bus.read32(best_instance + INSTANCE_ID);
                    note(if id < best_id {
                        SEEN_TIE_INSTANCES_WIN
                    } else {
                        SEEN_TIE_INSTANCES_LOSE
                    });
                    id < best_id
                };
                if wins {
                    best = i;
                }
            }
        }
    }

    // The hit count (the collide fake's whole `v0`) by `seed % 8`: none (the old body returns
    // -1.0 and copies nothing; hits are written anyway), one, a negative count (top bit, all
    // ones, only the high word: the old loop does not run and the stale first hit is copied;
    // zero to two hits written), two, the full 128 and a random 2..=128. Per seed, at random:
    // the distances (random, a pool around the reference so that many tie, one value for all,
    // edge floats with duplicates: zeros, denormals, the exponent 255), the hits' objects (none,
    // all, mixed) and instances with ids from a small pool (equal ids, the top bit, all ones),
    // the query's vtable (the four real slot-3 implementations, `this` adjustments positive and
    // negative, the sphere active or not), the effects (the collide fake swaps the vtable, the
    // reference fakes change one hit's parameter and the first object's and instance's id: the
    // old body reads them after the calls), `out` (aligned, unaligned, overlapping the hit
    // array so the order of the quadword copies shows), the query at skewed addresses, the nash
    // the same pointer as the query, `a0`..`a3` with high words (`a1` and `a3` whole reach the
    // collide fake, `a3` as `t0`). One seed in seven unwinds the collide call or the reference
    // call (the oracle compares the `pc` and the lowered `sp` they leave).
    fn nash_world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let q = QUERY + pick(r, &[0, 0, 4, 8, 0x10, 2]);
        fill(c, r, QUERY, 0x40);

        let mut adjusted = [0u32; 4];
        for (k, target) in TARGETS.into_iter().enumerate() {
            let vt = VTS + 0x100 * k as u32;
            fill(c, r, vt, 0x20);
            let delta = pick(r, &DELTAS);
            c.bus.write16(vt + REF_PARAM_SLOT, delta as u16);
            put32(c, vt + REF_PARAM_SLOT + 4, target);
            adjusted[k] = q.wrapping_add(delta as u32);
        }
        let refs = [0.0f32, 1.0, 3.5, -2.0, 100.0];
        let halves = [0.0f32, 0.25, 0.5, 1.0, 2.0, 3.0];
        let active = if r.next_u32() % 4 == 0 {
            0
        } else {
            pick(r, &[1u32, 0x8000_0000, 0xffff_ffff])
        };
        let words = [
            (adjusted[0].wrapping_add(0xa0), fl(r, &refs)),
            (adjusted[1], active),
            (adjusted[1].wrapping_add(0x70), fl(r, &halves)),
            (adjusted[2].wrapping_add(0x60), fl(r, &refs)),
            (adjusted[3].wrapping_add(0x20), fl(r, &refs)),
        ];
        for (at, w) in words {
            put32(c, at, w);
        }
        let kind = r.next_u32() as usize % 4;
        put32(c, q.wrapping_add(QUERY_VTABLE), VTS + 0x100 * kind as u32);
        let reference = FpuF32(slot_value(c, kind, adjusted[kind]));
        let ref_f = f32::from_bits(reference.0);

        let (count, written) = match seed % 8 {
            0 => (0, 1 + r.next_u32() % 3),
            1 => (1, 1),
            2 => (
                pick(
                    r,
                    &[u64::MAX, sx(0x8000_0000), 1 << 63, 0xffff_ffff_0000_0000],
                ),
                r.next_u32() % 3,
            ),
            3 => (2, 2),
            4 => (HIT_CAPACITY as u64, HIT_CAPACITY),
            _ => {
                let n = 2 + r.next_u32() % (HIT_CAPACITY - 1);
                (n as u64, n)
            }
        };
        put64(c, ANS, count);
        put32(c, WRITTEN, written);
        if written == 0 {
            // The stale first hit the old loop copies.
            fill(c, r, BUF, 0x20);
        }

        let style = r.next_u32() % 4;
        let objects = r.next_u32() % 3;
        let one = r.f32(10.0);
        let flat = [r.edge_f32(), r.edge_f32(), r.edge_f32()];
        for i in 0..written {
            let hit = HITS_SRC + HIT_SIZE * i;
            fill(c, r, hit, 0x20);
            let gap = pick(r, &[0.0f32, 0.5, 1.0, 2.0]);
            let sign = pick(r, &[1.0f32, -1.0]);
            let dist = match style {
                0 => r.f32(10.0),
                1 => (ref_f + sign * gap).to_bits(),
                2 => one,
                _ => pick(r, &flat),
            };
            let object = OBJS + 0x100 * (r.next_u32() % 4);
            let object = match objects {
                0 => 0,
                1 => object,
                _ => pick(r, &[0, object]),
            };
            put32(c, hit + HIT_DIST, dist);
            put32(c, hit + HIT_OBJECT, object);
            put32(c, hit + HIT_INSTANCE, INSTS + 0x200 * (r.next_u32() % 4));
        }
        fill(c, r, OBJS, 0x100);
        fill(c, r, INSTS, 0x200);
        for k in 0..4 {
            let (object, instance) = (pick(r, &IDS), pick(r, &IDS));
            put32(c, OBJS + 0x100 * k + OBJECT_ID, object);
            put32(c, INSTS + 0x200 * k + INSTANCE_ID, instance);
        }

        let mut mutate = 0;
        if r.next_u32() % 3 == 0 {
            mutate |= MUT_VTABLE;
        }
        if r.next_u32() % 3 == 0 {
            mutate |= MUT_DIST;
        }
        if r.next_u32() % 4 == 0 {
            mutate |= MUT_ID;
        }
        put32(c, MUTATE, mutate);
        let gap = pick(r, &[0.0f32, 0.5, 1.0, 2.0]);
        put_f(c, MUT_WORDS, ref_f + gap);
        put32(c, MUT_WORDS + 4, pick(r, &IDS));
        put32(c, MUT_WORDS + 8, pick(r, &IDS));
        let target = pick(r, &[0, 0, 1, written.saturating_sub(1)]);
        put32(c, MUT_WORDS + 0xc, target);
        put32(c, MUT_WORDS + 0x10, r.next_u32() % 4);

        match count as i64 {
            0 => note(SEEN_NONE),
            n if n < 0 => note(SEEN_NEGATIVE),
            1 => note(SEEN_ONE),
            0x80 => note(SEEN_FULL),
            _ => note(SEEN_MANY),
        }
        // The paths count only where the walk really runs: nothing changes the data and no
        // call unwinds.
        if mutate == 0 && seed % 7 != 6 && (count as i64) > 0 {
            note_paths(c, count as u32, reference);
        }

        fill(c, r, OUT, 0x40);
        let out = match r.next_u32() % 6 {
            0 | 1 => OUT,
            2 => {
                note(SEEN_OUT_SKEW);
                OUT + 4
            }
            3 => {
                note(SEEN_OUT_SKEW);
                OUT + 0xc
            }
            4 => {
                note(SEEN_OUT_OVERLAP);
                BUF + 0x10 * (1 + r.next_u32() % 8)
            }
            _ => OUT + 0x30,
        };
        let junk = word64(r);
        let full = pick(
            r,
            &[
                0u64,
                1,
                0x8000_0000,
                sx(0x8000_0000),
                u64::MAX,
                0x1_0000_0000,
                junk,
            ],
        );
        let nash = if seed % 6 == 5 {
            note(SEEN_NASH_IS_QUERY);
            q
        } else {
            NASH
        };
        c.g[A0][0] = nash as u64 | high(r);
        c.g[A1][0] = q as u64 | high(r);
        c.g[A2][0] = out as u64 | high(r);
        c.g[A3][0] = full;
    }

    #[test]
    fn nash_find_closest_object_contact_boundary() {
        run(new_nash, 0x0033_78c0, 2, &nash_world);
        let all = SEEN_NONE
            | SEEN_NEGATIVE
            | SEEN_ONE
            | SEEN_MANY
            | SEEN_FULL
            | SEEN_CLOSER
            | SEEN_FARTHER
            | SEEN_TIE_OBJECTS_WIN
            | SEEN_TIE_OBJECTS_LOSE
            | SEEN_TIE_OBJECT_OVER_NONE
            | SEEN_TIE_NONE_UNDER_OBJECT
            | SEEN_TIE_INSTANCES_WIN
            | SEEN_TIE_INSTANCES_LOSE
            | SEEN_UNWIND_COLLIDE
            | SEEN_UNWIND_REF
            | SEEN_SWAP
            | SEEN_MUT_DIST
            | SEEN_MUT_ID
            | SEEN_KIND_LINE
            | SEEN_KIND_SPHERE
            | SEEN_KIND_TREE
            | SEEN_KIND_HULL
            | SEEN_OUT_OVERLAP
            | SEEN_OUT_SKEW
            | SEEN_NASH_IS_QUERY;
        assert_eq!(seen() & all, all, "paths not reached: {:#x}", all & !seen());
    }

    // A hit count above the buffer (the old loop would read past the array, or never end for a
    // count with high bits): the typed body stops the machine with a message.
    #[test]
    fn nash_find_closest_object_contact_overfull_halts() {
        for count in [0x81u64, 0x7fff_ffff, 0x1_0000_0000, 0x7fff_ffff_ffff_ffff] {
            let mut c = fresh();
            prepare(&mut c, 0, 0x0033_78c0, 2);
            put64(&mut c, ANS, count);
            put32(&mut c, WRITTEN, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = 0xdead;
            let r =
                super::nash_find_closest_object_contact(&mut c, NASH as u64, QUERY as u64, OUT, 0);
            assert!(r.is_err());
            assert_eq!(c.cop0[0], 0xdead);
        }
    }

    // --- The leaves. -------------------------------------------------------------------------

    // The object at skewed addresses (the word accesses ignore the low bits), the original
    // tree a null pointer, all ones, a pointer or random, `a0` with a high word.
    #[test]
    fn coll_sphere_tree_reset_transform_boundary() {
        run_leaf(new_reset, 0x0033_0778, &|c, r, seed| {
            fill(c, r, THIS, 0x40);
            let this = THIS + pick(r, &[0, 1, 2, 3, 4, 8, 0x10]);
            let original = match seed % 4 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => THIS + 0x80,
                _ => r.next_u32(),
            };
            put32(c, this + TREE_ORIGINAL, original);
            c.g[A0][0] = this as u64 | high(r);
        });
    }

    // The first argument with high words: zero, one, the top bit of the low word (sign
    // extended or not), all ones, a bit above the low word and random.
    #[test]
    fn nash_return_self_boundary() {
        run_leaf(new_self, 0x0033_88e0, &|c, r, seed| {
            let junk = word64(r);
            let this = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                3 => sx(0x8000_0000),
                4 => u64::MAX,
                5 => 0x1_0000_0000,
                _ => junk,
            };
            c.g[A0][0] = this;
        });
    }

    // Nothing is touched: the registers (all 128 bits) and the float registers stay.
    #[test]
    fn coll_volume_refine_triangle_hit_boundary() {
        run_leaf(new_refine, 0x0034_0a08, &|c, r, _| {
            fill(c, r, THIS, 0x40);
            c.g[A0][0] = THIS as u64 | high(r);
        });
    }

    // The segment at skewed addresses, its parameter random, a pool or an edge float
    // (zeros, denormals, the exponent 255), `a0` with a high word.
    #[test]
    fn coll_segment_get_diameter_boundary() {
        run_leaf(new_diameter, 0x0034_0a10, &|c, r, seed| {
            fill(c, r, THIS, 0x80);
            let this = THIS + pick(r, &[0, 1, 2, 3, 4, 8, 0x10]);
            let value = match seed % 3 {
                0 => r.edge_f32(),
                1 => fl(r, &[0.0, 1.0, -1.0, 2.5, 100.0]),
                _ => r.f32(50.0),
            };
            put32(c, this + SEGMENT_IDEAL_PARAM, value);
            c.g[A0][0] = this as u64 | high(r);
        });
    }
}
