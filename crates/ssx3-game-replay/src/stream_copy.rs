//! Replay stream copying with native cursor bookkeeping (`docs/plans/single-loop.md`, cluster
//! n10, list `list-n10-replay-stream`): `ReplayStream_Write` (0x26e9d0).
//!
//! The stream is a `ReplayFrame` (its `cReplayFramePtr` header): the write cursor (`write_data`,
//! the end of the data written so far; `frameptr.rs` calls it the end) at `+0x8` and the byte
//! count (`size`) at `+0x10`. Both are typed words of that frame, read and written through the
//! replay's helpers (`ssx3_game_base::replay`), keyed by the stream's address. The copy itself
//! stays the register-level call of `EA_MemCopy` (0x3e6574,
//! already native, reached by address) so the call logs match the old body's.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and the saved registers, the
//! `v0`/`v1` leftovers (the new cursor and count: the function returns nothing), and the stale
//! `a3` the old body passed on (`EA_MemCopy` takes three arguments).

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::replay::{read_frame, with_frame};

type R<T> = Result<T, Unwound>;

/// `EA_MemCopy(dst, src, n)`.
const EA_MEM_COPY: u32 = 0x003e_6574;

/// `EA_MemCopy(dst, src, n)` with whole 64-bit registers (the callee gets `src` and `n` exactly
/// as the caller of the stream write left them; it compares `n` as a 64-bit value); `a3` is not
/// an argument.
fn mem_copy(c: &mut Cpu, dst: u64, src: u64, n: u64) -> R<()> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip([dst, src, n, 0]) {
        c.g[reg][0] = v;
    }
    call_ptr(c, EA_MEM_COPY, JOB_RA)
}

/// `void ReplayStream_Write(ReplayStream* stream, const void* src, int n)` (0x26e9d0): copy `n`
/// bytes to the write cursor and advance the cursor and the byte count by `n`. `src` and `n` are
/// the whole argument registers: they go to the copy as they are, and the bookkeeping adds the
/// low word of `n` (32-bit wrapping adds). The cursor and the count are read again after the
/// copy, which may have written to the stream itself.
pub fn replay_stream_write(c: &mut Cpu, stream: u32, src: u64, n: u64) -> R<()> {
    // The cursor is loaded sign-extended, as the old `lw` left it in the register.
    let dst = read_frame(c, stream, |f| f.write_data as i32 as i64 as u64);
    mem_copy(c, dst, src, n)?;
    let n = n as u32;
    // Read again after the copy, which may have written to the stream.
    with_frame(c, stream, |f| {
        f.write_data = f.write_data.wrapping_add(n);
        f.size = (f.size as u32).wrapping_add(n) as i32;
    });
    Ok(())
}

fn a_replay_stream_write(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (stream, src, n) = (arg(c, 0), arg64(c, 1), arg64(c, 2));
    if replay_stream_write(c, stream, src, n).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0026_e9d0, a_replay_stream_write, "ReplayStream_Write")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_game_base::replay::adopt_replay_frame;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // The stream's words in its `ReplayFrame`: `write_data` (the cursor) and `size` (the count).
    const WRITE_CURSOR: u32 = 0x8;
    const BYTE_COUNT: u32 = 0x10;

    // 990 is the least common multiple of the three table lengths below: every combination of
    // cursor, count and source appears once.
    const SEEDS: u32 = 990;
    // The gate word of the fake copy (the real body runs when it is off) and its magic.
    const GATE: u32 = DATA + 0x8310;
    const MAGIC: u32 = 0x5e0a_0031;
    // The call counter, the call index the fake unwinds at (none: all ones), the mutation word,
    // the two words a mutation stores (the cursor and the count), the words the wrappers store
    // the outcome in, and the journal (a slot per call: a tag and the whole `a0`, `a1`, `a2`).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATE: u32 = DATA + 0x1_0008;
    const SCRIPT: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const JOURNAL: u32 = DATA + 0x1_0400;
    // The stream (the copy can overwrite its fields), a source buffer and a destination buffer,
    // all 16-aligned; the window the fake really copies inside.
    const STREAM: u32 = DATA + 0x1_1000;
    const SRC: u32 = DATA + 0x1_2000;
    const DST: u32 = DATA + 0x1_3000;
    const WINDOW: std::ops::Range<u64> = (STREAM as u64)..(DST as u64 + 0x1000);
    const ENTRY: u32 = 0x0026_e9d0;

    // The write cursor: a buffer, the stream's own words (the copy overwrites the cursor, the
    // count or both), a negative word, a word that wraps with any positive count, null.
    const CURSORS: [u32; 10] = [
        DST,
        DST + 0x20,
        STREAM,
        STREAM + 4,
        STREAM + WRITE_CURSOR,
        STREAM + 0xc,
        STREAM + BYTE_COUNT,
        0x8000_1000,
        0xffff_fff8,
        0,
    ];
    // The count `a2` (whole register): empty, small copies, a negative word with the upper half
    // clear or set, a low word with the upper half set, large words, a low word of zero.
    const COUNTS: [u64; 11] = [
        0,
        4,
        0x10,
        0x40,
        0xffff_fff0,
        0xffff_ffff_ffff_fff0,
        0x1_0000_0010,
        0xdead_beef_0000_0020,
        0x8000_0000,
        0x7fff_fff0,
        0xffff_ffff_0000_0000,
    ];
    // The source `a1` (whole register): two buffers, one with the upper half set, the stream's
    // own words (overlapping copies), null, all ones, a negative word and a bare upper bit.
    const SOURCES: [u64; 9] = [
        SRC as u64,
        SRC as u64 + 0x40,
        0x1234_5678_0000_0000 | SRC as u64,
        (STREAM + WRITE_CURSOR) as u64,
        (STREAM + BYTE_COUNT) as u64,
        0,
        !0,
        0xffff_ffff_8000_0000,
        0x1_0000_0000,
    ];
    // The byte count before the write: zero, small, and words that wrap with a positive count.
    const COUNT_WORDS: [u32; 5] = [0, 0x1234, 0xffff_fffc, 0x7fff_fff8, 0xffff_fff0];
    // Words a mutation stores besides random ones.
    const EDGE_WORDS: [u32; 4] = [0, 0xffff_fff8, 0x8000_0000, 0x7fff_ffff];
    // The adopted seeds (odd ones) keep the copy, its source and the mutation out of the frame:
    // the typed object owns the frame's bytes, so the raw fake must not touch them. The cursors
    // and the sources are the ones of `CURSORS` and `SOURCES` that do not point into the stream.
    const CURSORS_APART: [u32; 5] = [DST, DST + 0x20, 0x8000_1000, 0xffff_fff8, 0];
    const SOURCES_APART: [u64; 7] = [
        SRC as u64,
        SRC as u64 + 0x40,
        0x1234_5678_0000_0000 | SRC as u64,
        0x1_0000_0000,
        !0,
        0xffff_ffff_8000_0000,
        0,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    // --- The fake `EA_MemCopy`. -----------------------------------------------------------------

    static PREV_COPY: AtomicUsize = AtomicUsize::new(0);

    // Journal the whole registers the callee reads (`a0`, `a1`, `a2`), copy for real when the
    // destination, the source and a short count are inside the fixture window (so the copy can
    // overwrite the stream's cursor and count), apply the mutation word's changes to the
    // stream, and return, or unwind when it is the call the fixture picked.
    fn fake_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_COPY, ssx3_ee::s14::f_003e6574__generated);
        }
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        let (dst, src, len) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        put64(c, slot, EA_MEM_COPY as u64);
        put64(c, slot + 0x8, dst);
        put64(c, slot + 0x10, src);
        put64(c, slot + 0x18, len);
        if WINDOW.contains(&dst) && WINDOW.contains(&src) && len <= 0x40 {
            for i in 0..len as u32 {
                let b = c.bus.read8(src as u32 + i);
                c.bus.write8(dst as u32 + i, b);
            }
        }
        let m = c.bus.read32(MUTATE);
        if m & 1 != 0 {
            let cursor = c.bus.read32(SCRIPT);
            put32(c, STREAM + WRITE_CURSOR, cursor);
        }
        if m & 2 != 0 {
            let count = c.bus.read32(SCRIPT + 4);
            put32(c, STREAM + BYTE_COUNT, count);
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    // Hook the fake into the override slot (once per process) and open the gate for this machine.
    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_mem_copy,
            &PREV_COPY,
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- ReplayStream_Write. --------------------------------------------------------------------

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack pointer, the return address and the callee-saved
    // registers the old body saves and restores; and check that the copy ran exactly once.
    fn outcome(c: &mut Cpu, ra: u32) {
        assert_eq!(c.bus.read32(COUNTER), 1, "one call of the copy");
        let pc = c.pc;
        put64(c, RESULT, pc as u64);
        if pc == ra {
            let (sp, ra_now) = (c.g[SP][0], c.g[RA][0]);
            put64(c, RESULT + 8, sp);
            put64(c, RESULT + 0x10, ra_now);
            for (i, reg) in [S0, S1].into_iter().enumerate() {
                let [lo, hi] = c.g[reg];
                put64(c, RESULT + 0x18 + 0x10 * i as u32, lo);
                put64(c, RESULT + 0x20 + 0x10 * i as u32, hi);
            }
        }
    }

    fn old_write(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        ssx3_ee::s07::f_0026e9d0__generated(c);
        outcome(c, ra);
    }

    fn typed_write(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_replay_stream_write(c);
        outcome(c, ra);
    }

    // The stream, the buffers, the cursor and count words, the mutation, the unwind and the
    // argument registers. The cursor, the count and the source are indexed by the seed (every
    // combination within 990 seeds); the stream register's upper half, the count word and the
    // mutation are drawn.
    //
    // Returns whether the seed adopts the stream (the odd seeds): the caller adopts it after the
    // fixture's raw writes, so the typed side starts from these bytes.
    fn fixture(c: &mut Cpu, r: &mut Rng, seed: u32) -> bool {
        let s = seed as usize;
        let adopted = seed % 2 == 1;
        for base in [STREAM, SRC, DST] {
            fill(c, r, base, 0x40);
        }
        let cursor = if adopted {
            CURSORS_APART[s % CURSORS_APART.len()]
        } else {
            CURSORS[s % CURSORS.len()]
        };
        put32(c, STREAM + WRITE_CURSOR, cursor);
        let count_word = pick(r, &COUNT_WORDS);
        put32(c, STREAM + BYTE_COUNT, count_word);
        put32(c, COUNTER, 0);
        put32(c, UNWIND_AT, if seed % 7 == 6 { 0 } else { !0 });
        let mutate = if adopted { 0 } else { r.next_u32() & 3 };
        put32(c, MUTATE, mutate);
        for k in 0..2 {
            let w = if r.next_u32() % 2 == 0 {
                r.next_u32()
            } else {
                pick(r, &EDGE_WORDS)
            };
            put32(c, SCRIPT + 4 * k, w);
        }
        let stream = match r.next_u32() % 3 {
            0 => STREAM as u64,
            1 => (r.next_u32() as u64) << 32 | STREAM as u64,
            _ => 0xffff_ffff_0000_0000 | STREAM as u64,
        };
        let src = if adopted {
            SOURCES_APART[s % SOURCES_APART.len()]
        } else {
            SOURCES[s % SOURCES.len()]
        };
        let n = COUNTS[s % COUNTS.len()];
        for (reg, v) in [A0, A1, A2].into_iter().zip([stream, src, n]) {
            c.g[reg][0] = v;
        }
        adopted
    }

    // Branches: the copy destination is the cursor word, sign-extended whole (a buffer, the
    // stream's own words, a negative word, null); the source and the count reach the copy as
    // whole registers (upper halves set, all ones, a low word of zero, a negative word with the
    // upper half clear or set); `a3` stays stale and is not passed; the copy really runs inside
    // the window, so overlapping copies overwrite the cursor and the count (read again after the
    // call); the fake also rewrites the cursor, the count, or both after the call; the cursor
    // and the count wrap as 32-bit words and add the low word of the count only; the stream
    // register has its upper half clear, random or all ones; the saved registers and `ra` come
    // back whole; one seed in seven unwinds in the copy (nothing is stored then). The odd seeds
    // adopt the stream as its `ReplayFrame`, and their copy, source and mutation stay out of
    // it (the typed side owns its bytes). Not reached: the stream pointer wrapping its own
    // offsets.
    #[test]
    fn replay_stream_write_boundary() {
        fakes::boundary_mapped(
            old_write,
            typed_write,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.pc = ENTRY;
                arm(c);
                if fixture(c, &mut r, seed) {
                    adopt_replay_frame(c, STREAM);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
