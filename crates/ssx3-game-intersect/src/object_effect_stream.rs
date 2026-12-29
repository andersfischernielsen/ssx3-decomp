//! `object_effect_stream`: the particle modifier's base constructor that reads its reference
//! from a stream (`docs/plans/single-loop.md`, cluster n10, list `list-n10-effect-stream`):
//! `ParticleModifier_BaseCtor_2` (0x3457c8).
//!
//! ```text
//! ParticleModifier_BaseCtor_2 (this, stream)
//!   -> stream slot 3 (+0x18): ReplayStream_ReadObjectRef (0x26eb48), `this = stream + delta`
//! ```
//!
//! The old body (`f_003457c8__generated`, 23 instructions, and the register-level port in
//! `ssx3-game`'s `effectlink.rs`, instruction for instruction the same): a 0x20-byte frame saving
//! `s0` and `ra`; `s0 = a0`; the link words `next` (+0) and `prev` (+4) zeroed and the v-table
//! word (+8) set to 0x4912f8, all before the stream is read; the stream's v-table word (the word
//! at the stream), slot 3's adjustment halfword (+0x18) and method (+0x1c) read, `a0 = stream +
//! adjustment` (32-bit, sign-extended), the call returning to 0x345800; if the callee did not
//! come back there the function returns at once (nothing after the call runs, the frame stays
//! pushed); after the call the global modifier counter `gp + 0xf04` (0x4a3ff4) is read, the
//! call's `v0` stored at `this + 0xc`, `s0` restored and the counter plus one stored back. The
//! result is the whole 64-bit `this`.
//!
//! The constructor creates the modifier's list link (`cEffectLink`): it adopts the typed
//! `ModLink` at `this` (`obj_node`) after the v-table store (the v-table word at +8 stays guest)
//! and clears its `next` and `prev` there. Then come the stream's v-table slot, the call, the
//! counter read, the reference store and the counter store (an object whose reference word is
//! the counter ends with the counter plus one, as before). The reference word (+0xc, the
//! modifier's owner) stays guest.
//!
//! Not reproduced: a stream that lies inside the object, its v-table word being the link's
//! `next` (the old body read the cleared word, a v-table at address 0). The game's streams are
//! replay streams, never a modifier; the typed body reads the stream's word in guest RAM, where
//! a live link is not.
//!
//! The real stream v-tables (WorldStateStream 0x481850, ReplayStream 0x481898) both have slot 2
//! `Read` 0x26ea20, slot 3 `ReadObjectRef` 0x26eb48 and slot 4 `ReadNodeRef` 0x26ec08, all with
//! adjustment 0; the boundary test fakes slot 3's real method (the native `ReplayStream_
//! ReadObjectRef` is installed in `ssx3-game-replay`).
//!
//! The callee takes only what the typed body passes: `ReadObjectRef` (0x26eb48) sets `a1`..`a3`
//! itself before it reads anything and reads only `a0`; the typed body passes `(stream +
//! adjustment)` and zeros. The old body left the stream in `a1` and stale `a2`, `a3`.
//!
//! Not reproduced on purpose: the 23 cycle charges, the frame and the saves of `s0` and `ra`,
//! the stale `a1`..`a3`, `v1` and the temporaries at the call and on return. A callee that does
//! not come back (a host-thread unwind) makes the typed body return at once as the old one did,
//! but the old frame stays pushed and `ra` points at 0x345800 there; the typed body has no frame
//! and its `ra` is `JOB_RA` (`Unwound`, the crate's convention). No kernel service is used.

use crate::abi::arg64;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{adopt_mod_link, with_mod_link};

type R<T> = Result<T, Unwound>;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The modifier's words after its list link (`ModLink`, typed): the v-table and the stored
/// reference (`cEffectModifier::Instance`, guest).
const VTABLE: u32 = 0x8;
const REFERENCE: u32 = 0xc;
/// The v-table the base constructor stores (the modifier base class).
const MODIFIER_VTABLE: u32 = 0x0049_12f8;
/// The stream's slot 3 `ReadObjectRef(this + adjustment)`: the adjustment halfword at `+0x18`,
/// the method at `+0x1c`, from the v-table the word at the stream points to.
const STREAM_READ_OBJECT_REF: u32 = 0x18;
/// The game's modifier counter, relative to `gp` (0x4a3ff4).
const GP_MODIFIER_COUNT: u32 = 0xf04;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

// --- The constructor. --------------------------------------------------------------------------

/// `ParticleModifier_BaseCtor_2(this, stream)`: set the v-table, create the list link (adopted,
/// cleared); read the stored reference through the stream's v-table (slot 3, `this = stream +
/// adjustment`), read the global modifier counter, store the reference (its low word) at `+0xc`
/// and the counter plus one. The result is `this`, whole.
pub fn particle_modifier_base_ctor_2(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    wr32(c, at(this32, VTABLE), MODIFIER_VTABLE);
    adopt_mod_link(c, this32);
    with_mod_link(c, this32, |l| {
        l.next = 0;
        l.prev = 0;
    });
    let stream32 = stream as u32;
    let vtable = rd32(c, stream32);
    let adjust = c.lh(at(vtable, STREAM_READ_OBJECT_REF)) as u32;
    let method = rd32(c, at(vtable, STREAM_READ_OBJECT_REF + 4));
    let reference = gcall(c, method, [at(stream32, adjust)])?;
    let counter = at(gp(c), GP_MODIFIER_COUNT);
    let count = rd32(c, counter);
    wr32(c, at(this32, REFERENCE), reference);
    wr32(c, counter, count.wrapping_add(1));
    Ok(this)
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

fn a_particle_modifier_base_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_modifier_base_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0034_57c8,
    a_particle_modifier_base_ctor_2,
    "ParticleModifier_BaseCtor_2",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, store32};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    const ENTRY: u32 = 0x0034_57c8;
    const STACK: u32 = crate::difftest::SP;
    // The gate word of the fake (the real body runs when it is off) and its magic.
    const GATE: u32 = DATA + 0x8440;
    const MAGIC: u32 = 0x5e0a_0044;
    // The call counter, the call index the fake unwinds at (none: all ones), the mutation word
    // (bit 0: the fake changes the modifier counter, bit 1: it writes junk over the object's
    // four first words, into the typed link where one lives), the object's address (the fake
    // reads its words, the typed link's as they stand), the scripted answers
    // (8 whole registers), the word the wrappers store the outcome in (the whole `v0`, the pc,
    // `sp`, `ra` and the call count) and the journal: one 0x40-byte slot per call (the whole
    // `a0` at +0, the object's four first words at +8, the counter at +0x18).
    const CALLS: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATE: u32 = DATA + 0x1_0008;
    const WATCH: u32 = DATA + 0x1_000c;
    const SCRIPT: u32 = DATA + 0x1_0040;
    const RESULT: u32 = DATA + 0x1_0100;
    const JOURNAL: u32 = DATA + 0x1_0200;
    // The fixtures: the object, the stream and its v-table (all 16-aligned).
    const THIS: u32 = DATA + 0x2_0000;
    const STREAM: u32 = DATA + 0x2_0100;
    const STREAM_VT: u32 = DATA + 0x2_0200;
    // The modifier counter (`gp + 0xf04`), the value the fake mutates it to, and the junk the
    // fake writes over the object.
    const COUNTER_WORD: u32 = GAME_GP + GP_MODIFIER_COUNT;
    const _: () = assert!(GAME_GP + GP_MODIFIER_COUNT == 0x004a_3ff4);
    const NEW_COUNT: u32 = 0x1357_9bdf;
    const JUNK: u32 = 0xbad0_0000;
    // The stream v-table's three slots (`Read`, `ReadObjectRef`, `ReadNodeRef`), the real
    // method of slot 3 and the real v-tables (WorldStateStream, ReplayStream).
    const SLOT_READ: u32 = 0x10;
    const SLOT_NODE_REF: u32 = 0x20;
    const READ_OBJECT_REF: u32 = 0x0026_eb48;
    const REAL_STREAM_VTS: [u32; 2] = [0x0048_1850, 0x0048_1898];
    // The `this` adjustments the v-table slots take, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    // Modifier counts: zero, small, and the values whose increment wraps or changes the sign.
    const COUNTS: [u32; 7] = [0, 1, 5, 0x7fff_ffff, 0xffff_ffff, 0x8000_0000, 0xffff_fffe];
    // Answers whose whole register matters (the stored reference is the low word).
    const WIDE: [u64; 8] = [
        0,
        1,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the body uses the low word of a pointer argument and hands `this` on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // The v-table slot at `vt + slot`: the `this` adjustment halfword (with a random upper
    // half) and the method.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, slot: u32, adjustment: u32, method: u32) {
        let padding = r.next_u32() << 16;
        put32(c, at(vt, slot), adjustment | padding);
        put32(c, at(vt, slot + 4), method);
    }

    // --- The fake callee. ------------------------------------------------------------------------

    // `ReplayStream_ReadObjectRef` (slot 3's real method, which reads only `a0`): journal the
    // whole `a0`, the object's four first words and the counter as they are at the call, then
    // what the mutation word says (the counter changed: a read before the call is stale; junk
    // over the object: stores made after the call differ), answer the scripted whole `v0`, and
    // return, or unwind when this is the call the fixture picked.
    fn fake_read_object_ref(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_read_object_ref),
                ssx3_ee::s07::f_0026eb48__generated,
            );
        }
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let n = get32(c, CALLS);
        put32(c, CALLS, n + 1);
        let object = get32(c, WATCH);
        let slot = JOURNAL + 0x40 * (n % 4);
        put64(c, slot, a0);
        for i in 0..4 {
            let w = c.peek_span(at(object, 4 * i), 4, |c| get32(c, at(object, 4 * i)));
            put32(c, slot + 8 + 4 * i, w);
        }
        let count = get32(c, COUNTER_WORD);
        put32(c, slot + 0x18, count);
        let mutate = get32(c, MUTATE);
        if mutate & 1 != 0 {
            put32(c, COUNTER_WORD, NEW_COUNT);
        }
        if mutate & 2 != 0 {
            for i in 0..4 {
                store32(c, at(object, 4 * i), JUNK + i);
            }
        }
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.pc = if n == get32(c, UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            ra
        };
    }

    // Hook the fake into the override slot (once per process) and open the gate for this
    // machine.
    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026EB48),
            fake_read_object_ref,
            prev_cell(fake_read_object_ref),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the body runs in: the counters, the mutation word, the unwind (on one seed in
    // seven the one call unwinds), the scripted answers (whole registers), the journal and the
    // stack window zeroed, a modifier counter.
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, CALLS, 0);
        let mutate = r.next_u32() & 3;
        put32(c, MUTATE, mutate);
        put32(c, UNWIND_AT, if seed % 7 == 6 { 0 } else { !0 });
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
        for off in (0..0x40).step_by(4) {
            put32(c, RESULT + off, 0);
        }
        for off in (0..0x100).step_by(4) {
            put32(c, JOURNAL + off, 0);
        }
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
        let count = match r.next_u32() % 4 {
            0 => r.next_u32(),
            _ => pick(r, &COUNTS),
        };
        put32(c, COUNTER_WORD, count);
    }

    // A scrambled machine at the entry, the fake armed (the game's image loaded for the real
    // v-tables), the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        image: bool,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.pc = ENTRY;
                if image {
                    elf_image(c);
                }
                arm(c);
                world(c, &mut r, seed);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went, the call count and, once it returned, the stack and return registers and the whole
    // `v0`; the one call must have reached the fake.
    fn outcome(c: &mut Cpu, ra: u32) {
        let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
        let calls = get32(c, CALLS);
        assert_eq!(calls, 1, "the stream's slot 3 did not reach the fake");
        put64(c, RESULT + 8, pc as u64);
        put32(c, RESULT + 0x20, calls);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
            put64(c, RESULT, v0);
        }
    }

    fn old_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        ssx3_ee::s11::f_003457c8__generated(c);
        outcome(c, ra);
    }

    fn typed_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_particle_modifier_base_ctor_2(c);
        outcome(c, ra);
    }

    // The integer argument registers `a0` and `a1`, whole 64-bit.
    fn args(c: &mut Cpu, this: u64, stream: u64) {
        c.g[A0][0] = this;
        c.g[A1][0] = stream;
    }

    // --- ParticleModifier_BaseCtor_2. ------------------------------------------------------------

    // Branches: the straight line (the link words cleared and the v-table stored before the
    // stream is read, the reference from slot 3 at the six adjustment halfwords (zero, small,
    // `0xfff8` and `0x8000` negative: `a0 = stream + adjustment` journaled whole), the wrong
    // slots (2 and 4, other adjustments and methods that are not the fake) never called, the
    // reference's low word stored at +0xc whatever the upper half, the counter read after the
    // call (the fake changes it on half of the seeds) and stored plus one, wrapping at
    // 0xffffffff, the result the whole `this`); `this` and `stream` pointers with a random upper
    // half on one seed in four; the fake's junk over the object (the stores after the call must
    // not restore the links: the junk stays); one seed in seven unwinds in the call (nothing
    // after it runs). Seeds 5 mod 8: the object's reference word is the counter (the counter is
    // read, then overwritten by the reference, then stored plus one). The shape where the stream
    // is the object itself (its v-table word the link's `next`) is gone with the typed link: the
    // game never hands a modifier its own stream.
    fn synthetic(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let i = r.next_u32() as usize % ADJUSTMENTS.len();
        let (delta, decoy) = (ADJUSTMENTS[i], ADJUSTMENTS[(i + 1) % ADJUSTMENTS.len()]);
        fill(c, r, THIS, 0x10);
        fill(c, r, STREAM, 0x10);
        let stream = STREAM;
        let this = if seed % 8 == 5 {
            COUNTER_WORD - REFERENCE
        } else {
            THIS
        };
        put32(c, STREAM, STREAM_VT);
        let table = STREAM_VT;
        put_slot(c, r, table, SLOT_READ, decoy, fakes::FAKE + 0x100);
        put_slot(c, r, table, STREAM_READ_OBJECT_REF, delta, READ_OBJECT_REF);
        put_slot(c, r, table, SLOT_NODE_REF, decoy, fakes::FAKE + 0x200);
        put32(c, WATCH, this);
        let (a0, a1) = (junk(r, this), junk(r, stream));
        args(c, a0, a1);
    }

    #[test]
    fn particle_modifier_base_ctor_2_boundary() {
        run(old_ctor, typed_ctor, SEEDS, false, &synthetic);
    }

    // The same with the game's own stream v-tables at their addresses (slot 3 = `{0, 0x26eb48}`
    // in both): the synthetic image holds hash words there, so the fixture writes their slot 3.
    #[test]
    fn particle_modifier_base_ctor_2_real_stream_vtables() {
        run(old_ctor, typed_ctor, 40, true, &|c, r, seed| {
            for vt in REAL_STREAM_VTS {
                put32(c, at(vt, STREAM_READ_OBJECT_REF), 0);
                put32(c, at(vt, STREAM_READ_OBJECT_REF + 4), READ_OBJECT_REF);
            }
            let vt = REAL_STREAM_VTS[(seed % 2) as usize];
            assert_eq!(c.bus.read16(at(vt, STREAM_READ_OBJECT_REF)), 0);
            assert_eq!(
                get32(c, at(vt, STREAM_READ_OBJECT_REF + 4)),
                READ_OBJECT_REF
            );
            fill(c, r, THIS, 0x10);
            fill(c, r, STREAM, 0x10);
            put32(c, STREAM, vt);
            put32(c, WATCH, THIS);
            let (a0, a1) = (junk(r, THIS), junk(r, STREAM));
            args(c, a0, a1);
        });
    }
}
