//! `object_call_helpers`: native follow-ups of two functions the intersection and object boundaries
//! studied for ABI proofs (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-call-helpers`): `SplineModifier_EvalPathAtDistance` (0x345248, the path follower's
//! `getPos(t, pos, vel, acc)`) and `WorldObj_GetMatrices` (0x360998, slot 27 of the plain
//! instance node).
//!
//! `SplineModifier_EvalPathAtDistance` wraps `t` into the path (`t - floor(t / length) * length`:
//! `cvt.w.s` truncates, one is taken off when the quotient was negative and not whole), walks the
//! follower's key chain backwards while `t < key.t0` and the key has a predecessor, then forwards
//! while the next key starts at or before `t`, and evaluates the key's cubic segment
//! (`SplineModifier_EvalSegment`, 0x345048, still register-level) with the wrapped `t` in `f12`.
//! The follower (`this + 4` the key index, `+8` the current key, `+0xc` the path length) and the
//! key records (`+0x60` previous, `+0x64` next, `+0x84` start) stay in guest RAM, read and
//! written through the named offsets below. The float arithmetic goes through `FpuF32`
//! (truncating, no NaN, denormals flushed): the wrapped `t` reaches the callee and its guest
//! memory. Guest reads and stores keep the old order, because the follower words may alias key
//! words (the index store comes before the next key's start is read, the current key is read
//! again after every compare), the chain is walked on the old register values, and the key the
//! callee gets is read from the follower after the walk. The three output pointers are handed on
//! as the whole registers the caller left in `a1`..`a3`.
//!
//! The callee `SplineModifier_EvalSegment` (generated body read once, for the ABI proof only)
//! consumes exactly `a0` (the key), `a1`, `a2`, `a3` (whole, low words used) and `f12`: every other
//! FPR it reads it loads first, it reads no `t` register and no `f13`..`f15`, and it leaves its
//! own VU0 state (it is the only code that touches VF/ACC here, so the two sides agree through it).
//! `WorldObj_GetMatrices` is a leaf answering null: a plain world object has no animation matrices.
//!
//! Not reproduced on purpose: cycle charges, the 0x10 frame the old body spills `ra` into, the
//! dispatcher's two re-entry heads (0x345298, 0x3452d8) and the event check at the walk loops'
//! back edges (native code has no time to deliver an event in), the stale leftovers (`v0`, `v1`,
//! `at`, `t0` = `this`, `f0`..`f2`, the FPU condition bit) the old body leaves behind a void
//! function. Added: a walk of more than `MAX_KEY_STEPS` keys (a corrupt, cyclic chain: the old
//! body would spin in it forever) halts with a message instead of hanging the machine.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The path follower: the key index, the current key and the path length (a float).
const TRACK_INDEX: u32 = 0x04;
const TRACK_KEY: u32 = 0x08;
const TRACK_LENGTH: u32 = 0x0c;

/// A key of the chain: its predecessor, its successor (null at the ends) and the path position
/// it starts at (a float).
const KEY_PREV: u32 = 0x60;
const KEY_NEXT: u32 = 0x64;
const KEY_T0: u32 = 0x84;

/// `SplineModifier_EvalSegment(key, t, pos, vel, acc)`: `a0`..`a3` and `f12`.
const EVAL_SEGMENT: u32 = 0x0034_5048;

/// More keys than any path has: a walk this long is a cyclic chain.
const MAX_KEY_STEPS: u32 = 1 << 20;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A float word as `lwc1` loads it.
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

/// Count one step of a chain walk; a walk that never ends halts.
fn count_step(c: &mut Cpu, steps: &mut u32) -> R<()> {
    *steps += 1;
    if *steps > MAX_KEY_STEPS {
        return Err(halt(
            c,
            "SplineModifier_EvalPathAtDistance: the key chain does not end",
        ));
    }
    Ok(())
}

/// Call the guest function at `f` with the whole registers `a` (`a0`..`a3`; the registers `a`
/// does not reach are zeroed, so nothing stale gets through); its whole `v0`.
fn call_regs(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
        c.g[reg][0] = a.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- SplineModifier_EvalPathAtDistance. --------------------------------------------------------

/// `void SplineModifier_EvalPathAtDistance(Follower* this, float t, sDebVec4* pos, sDebVec4* vel,
/// sDebVec4* acc)` (0x345248): `t` wrapped into the path length (the quotient truncated toward
/// zero, one less when that rounded up), the key chain walked from the follower's current key (the
/// index and key words updated step by step: back while `t < key.t0` and a previous key exists,
/// then forward while the next key's start is at or below `t`), and the key's segment evaluated
/// with the wrapped `t` (`f12`) and `pos`, `vel`, `acc` (whole registers). Returns `Unwound` when
/// the callee unwound or the chain never ends (halt).
pub fn spline_modifier_eval_path_at_distance(
    c: &mut Cpu,
    this: u32,
    t: FpuF32,
    pos: u64,
    vel: u64,
    acc: u64,
) -> R<()> {
    let length = rd_f32(c, this.wrapping_add(TRACK_LENGTH));
    let quotient = t.div(length);
    let mut whole = FpuF32::from_i32(quotient.to_i32());
    if quotient.lt(whole) {
        whole = whole - FpuF32::ONE;
    }
    let t = t - whole * length;

    // Back: the key register and its start are the values of the last step; the follower's key
    // word is read again after every compare.
    let mut key = rd32(c, this.wrapping_add(TRACK_KEY));
    let mut key_t0 = rd_f32(c, key.wrapping_add(KEY_T0));
    let mut steps = 0;
    loop {
        if !t.lt(key_t0) {
            key = rd32(c, this.wrapping_add(TRACK_KEY));
            break;
        }
        let has_prev = rd32(c, key.wrapping_add(KEY_PREV)) != 0;
        key = rd32(c, this.wrapping_add(TRACK_KEY));
        if !has_prev {
            break;
        }
        count_step(c, &mut steps)?;
        let index = rd32(c, this.wrapping_add(TRACK_INDEX));
        key = rd32(c, key.wrapping_add(KEY_PREV));
        wr32(c, this.wrapping_add(TRACK_INDEX), index.wrapping_sub(1));
        wr32(c, this.wrapping_add(TRACK_KEY), key);
        key_t0 = rd_f32(c, key.wrapping_add(KEY_T0));
    }

    // Forward: the next key's start is read after the index and key stores of the step before.
    let mut next = rd32(c, key.wrapping_add(KEY_NEXT));
    let mut steps = 0;
    while next != 0 {
        let next_t0 = rd_f32(c, next.wrapping_add(KEY_T0));
        if !next_t0.le(t) {
            break;
        }
        count_step(c, &mut steps)?;
        key = rd32(c, this.wrapping_add(TRACK_KEY));
        let index = rd32(c, this.wrapping_add(TRACK_INDEX));
        let following = rd32(c, key.wrapping_add(KEY_NEXT));
        wr32(c, this.wrapping_add(TRACK_INDEX), index.wrapping_add(1));
        wr32(c, this.wrapping_add(TRACK_KEY), following);
        next = rd32(c, following.wrapping_add(KEY_NEXT));
    }

    let segment = rd32(c, this.wrapping_add(TRACK_KEY));
    c.f[12] = t.0;
    call_regs(c, EVAL_SEGMENT, &[sx(segment), pos, vel, acc])?;
    Ok(())
}

// --- WorldObj_GetMatrices. ---------------------------------------------------------------------

/// `Matrix* cWorldObj::getAnimMats()` (0x360998, slot 27): a plain world object has no animation
/// matrices: null.
pub fn world_obj_get_matrices() -> u32 {
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_spline_modifier_eval_path_at_distance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let t = farg(c, 0);
    let (pos, vel, acc) = (arg64(c, 1), arg64(c, 2), arg64(c, 3));
    if spline_modifier_eval_path_at_distance(c, this, t, pos, vel, acc).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_world_obj_get_matrices(c: &mut Cpu) {
    set_ret(c, world_obj_get_matrices());
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_5248,
        a_spline_modifier_eval_path_at_distance,
        "SplineModifier_EvalPathAtDistance",
    ),
    (
        0x0036_0998,
        a_world_obj_get_matrices,
        "WorldObj_GetMatrices",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fresh, Rng, DATA};

    const SEEDS: u32 = 300;
    /// This list's gate word (the real callee runs when it is off) and magic.
    const GATE: u32 = 0x0070_83e0;
    const MAGIC: u32 = 0x5e0a_003e;

    // Fake bookkeeping and scratch (all inside `DATA + 0x10000..0x40000`): the journal count, the
    // call index at which the fake unwinds, whether the fake answers (otherwise the real callee
    // runs), the outcome the wrappers store, the journal (64 records of 0x40 bytes), the follower,
    // the output buffers of the real callee and the key chain.
    const CNT: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const ENABLED: u32 = DATA + 0x1_0008;
    const RESULT: u32 = DATA + 0x1_0100;
    const JOURNAL: u32 = DATA + 0x3_0000;
    const TRACK: u32 = DATA + 0x1_4000;
    const OUT: u32 = DATA + 0x1_8000;
    const KEYS: u32 = DATA + 0x2_0000;
    const KEY_COUNT: u32 = 6;

    /// The path lengths of the fixtures (two negative ones).
    const LENGTHS: [f32; 7] = [1.0, 2.0, 3.5, 0.25, 10.0, -1.0, -3.5];

    fn key_at(i: u32) -> u32 {
        KEYS + 0x100 * i
    }

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A pointer register for the low word `v`: sign-extended, one time in three with a random
    /// upper half (the callees use the low word only, the hand-over must keep the whole register).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => ((r.next_u32() as u64) << 32) | v as u64,
            _ => sx(v),
        }
    }

    // The fake of `SplineModifier_EvalSegment` (gated by `GATE`: the real body runs when it is
    // off, and when the fixture leaves `ENABLED` clear). One journal record (0x40 bytes) of the
    // registers the real callee reads: `a0`..`a3` whole and `f12` (the other argument registers
    // are never read by it, so a stale one may differ). Unwinds at the chosen call index.
    fn fake_eval_segment(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(ENABLED) == 0 {
            return fall_back(
                c,
                prev_cell(fake_eval_segment),
                ssx3_ee::s11::f_00345048__generated,
            );
        }
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x40 * (n % 64);
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(at + 8 * i as u32, v);
        }
        let f12 = c.f[12];
        c.bus.write32(at + 0x20, f12);
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    // Hook the fake into the override slot (once per process) and open the gate for this machine.
    fn arm(c: &mut Cpu, fake: bool, unwind_at: u32) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00345048),
            fake_eval_segment,
            prev_cell(fake_eval_segment),
        );
        put32(c, GATE, MAGIC);
        put32(c, CNT, 0);
        put32(c, ENABLED, fake as u32);
        put32(c, UNWIND_AT, unwind_at);
    }

    /// What a fixture decided (read by the coverage test).
    struct Scene {
        mode: u32,
        track: u32,
        fake: bool,
        unwind: bool,
    }

    // A scrambled machine at 0x345248. `seed % 8` picks the scene:
    //   0, 1, 2, 4  a regular chain (the six keys start at `L * (i + 1) / 7`, so a wrapped `t`
    //               lands before the first key, between two keys or after the last) and `t`
    //               anywhere in `L * [-1.5, 3.5)`: the quotient truncated down (positive `t`),
    //               up and corrected (negative `t` with a positive length; with a negative
    //               length the other way round);
    //   3           the same chain and `t` a whole multiple of the length (nothing to correct);
    //   5           a chain of random edge floats (denormals, zeros, equal starts, signs, the
    //               largest exponent), a random length and a random `t`;
    //   6           `t` exactly the start of one key (the back test `t < t0` fails, the forward
    //               test `t0 <= t` holds: the walk steps over equal starts);
    //   7           the follower overlaps the start word of one key (follower + 4 is that key's
    //               `+0x84`: the index stored by a step is what the next key read finds).
    // The follower starts at a random key with a random index (wrapping values among them). Half
    // of the seeds fake the callee (then `pos`, `vel` and `acc` are random whole registers, and
    // one in four unwinds), the others run the real callee on valid output buffers.
    fn setup(c: &mut Cpu, seed: u32) -> Scene {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_5248, 0);
        c.pc = 0x0034_5248;
        let mode = seed % 8;
        let l = pick(&mut r, &LENGTHS);
        for i in 0..KEY_COUNT {
            let key = key_at(i);
            for w in 0..0x40 {
                let v = r.edge_f32();
                put32(c, key + 4 * w, v);
            }
            let prev = if i == 0 { 0 } else { key_at(i - 1) };
            let next = if i + 1 == KEY_COUNT { 0 } else { key_at(i + 1) };
            put32(c, key + KEY_PREV, prev);
            put32(c, key + KEY_NEXT, next);
            let t0 = if mode == 5 {
                r.edge_f32()
            } else {
                (l * ((i + 1) as f32) / ((KEY_COUNT + 1) as f32)).to_bits()
            };
            put32(c, key + KEY_T0, t0);
        }
        let start = r.next_u32() % KEY_COUNT;
        let alias = r.next_u32() % KEY_COUNT;
        let track = if mode == 7 {
            key_at(alias) + 0x80
        } else {
            TRACK
        };
        let index = match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x7fff_ffff,
            4 => 0x8000_0000,
            _ => r.next_u32(),
        };
        let length = if mode == 5 { r.edge_f32() } else { l.to_bits() };
        for w in 0..4 {
            let v = r.next_u32();
            put32(c, track + 4 * w, v);
        }
        put32(c, track + TRACK_INDEX, index);
        put32(c, track + TRACK_KEY, key_at(start));
        put32(c, track + TRACK_LENGTH, length);
        let t = match mode {
            5 => r.edge_f32(),
            6 => c.bus.read32(key_at(r.next_u32() % KEY_COUNT) + KEY_T0),
            3 => (l * ((r.next_u32() % 7) as f32 - 3.0)).to_bits(),
            _ => {
                let u = r.next_u32() as f32 / u32::MAX as f32 * 5.0 - 1.5;
                (l * u).to_bits()
            }
        };
        let fake = r.next_u32() % 2 == 0;
        let unwind = fake && r.next_u32() % 4 == 0;
        arm(c, fake, if unwind { 0 } else { u32::MAX });
        let regs = if fake {
            [word64(&mut r), word64(&mut r), word64(&mut r)]
        } else {
            [
                junk(&mut r, OUT),
                junk(&mut r, OUT + 0x40),
                junk(&mut r, OUT + 0x80),
            ]
        };
        c.g[A0][0] = junk(&mut r, track);
        c.g[A1][0] = regs[0];
        c.g[A2][0] = regs[1];
        c.g[A3][0] = regs[2];
        c.f[12] = t;
        Scene {
            mode,
            track,
            fake,
            unwind,
        }
    }

    // The wrappers store the outcome the oracle compares (it compares RAM, not registers): where
    // the function went, and the stack and return registers once it returned (an unwound body
    // leaves them in its own state).
    fn outcome(c: &mut Cpu, ra: u64) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        c.bus.write64(RESULT, pc as u64);
        if pc == ra as u32 {
            c.bus.write64(RESULT + 8, sp);
            c.bus.write64(RESULT + 0x10, ra_now);
        }
    }

    fn old_eval_path(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_00345248__generated(c);
        outcome(c, ra);
    }

    fn typed_eval_path(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_spline_modifier_eval_path_at_distance(c);
        outcome(c, ra);
    }

    // Branches (see `setup` for the scenes, `..._fixture_reaches_the_branches` for the check
    // that each is taken): the wrap with the quotient already whole, truncated down and
    // corrected (`q < trunc(q)`), with a negative length and with a zero, denormal or huge one
    // (mode 5); the back walk not taken (`t >= t0`), one step, several, and stopped by the first
    // key having no predecessor; the forward walk not taken (the next start above `t`, or no next
    // key), several steps, stopped by a start above `t` and by the last key; equal starts; the
    // index and key words stored at every step (wrapping indexes) and read back through the
    // overlapped follower (mode 7); the callee handed the key the follower holds after the walk,
    // `f12` the wrapped `t` and `a1`..`a3` the whole caller registers (journaled by the fake;
    // real callee on the other half, its output buffers compared); on one fake seed in four the
    // callee unwinds (outcome and the follower words compared).
    #[test]
    fn spline_modifier_eval_path_at_distance_boundary() {
        fakes::boundary_mapped(
            old_eval_path,
            typed_eval_path,
            SEEDS,
            &|c, seed| {
                setup(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The fixtures take every branch the boundary test claims (the follower's final key says
    // which walks happened; the wrapped `t` the fake journaled says why they stopped).
    #[test]
    fn spline_modifier_eval_path_at_distance_fixture_reaches_the_branches() {
        #[derive(Default)]
        struct Seen {
            back: bool,
            back_far: bool,
            forward: bool,
            forward_far: bool,
            stay: bool,
            first_end: bool,
            last_end: bool,
            forward_compare: bool,
            negative_fraction: bool,
            faked: bool,
            real: bool,
            unwound: bool,
        }
        let position = |key: u32| (key - KEYS) / 0x100;
        let mut seen = Seen::default();
        for seed in 0..SEEDS {
            let mut c = fresh();
            let scene = setup(&mut c, seed);
            let before = position(c.bus.read32(scene.track + TRACK_KEY));
            let length = f32::from_bits(c.bus.read32(scene.track + TRACK_LENGTH));
            let t = f32::from_bits(c.f[12]);
            let first_t0 = f32::from_bits(c.bus.read32(key_at(0) + KEY_T0));
            a_spline_modifier_eval_path_at_distance(&mut c);
            assert_eq!(c.pc == 0xdead_0000, scene.unwind, "seed {seed}");
            let after = position(c.bus.read32(scene.track + TRACK_KEY));
            let regular = matches!(scene.mode, 0..=4 | 6);
            seen.back |= after < before;
            seen.back_far |= after + 2 <= before;
            seen.forward |= after > before;
            seen.forward_far |= after >= before + 2;
            seen.stay |= after == before;
            seen.last_end |= after == KEY_COUNT - 1;
            seen.forward_compare |= after > before && after < KEY_COUNT - 1;
            seen.negative_fraction |=
                regular && t != 0.0 && (t < 0.0) != (length < 0.0) && (t / length).fract() != 0.0;
            if scene.fake {
                let wrapped = f32::from_bits(c.bus.read32(JOURNAL + 0x20));
                seen.first_end |= regular && after == 0 && wrapped < first_t0;
            }
            seen.faked |= scene.fake;
            seen.real |= !scene.fake;
            seen.unwound |= scene.unwind;
        }
        assert!(seen.back, "no back walk");
        assert!(seen.back_far, "no back walk of several keys");
        assert!(seen.forward, "no forward walk");
        assert!(seen.forward_far, "no forward walk of several keys");
        assert!(seen.stay, "no seed that leaves the key");
        assert!(seen.first_end, "no back walk stopped by the first key");
        assert!(seen.last_end, "no forward walk stopped by the last key");
        assert!(seen.forward_compare, "no forward walk stopped by a start");
        assert!(
            seen.negative_fraction,
            "no wrap with the quotient rounded up"
        );
        assert!(seen.faked, "no faked callee");
        assert!(seen.real, "no real callee");
        assert!(seen.unwound, "no unwinding callee");
    }

    // A cyclic key chain (a key that is its own predecessor, or its own successor) would keep the
    // old body in its walk forever, so there is nothing to compare it with: the typed body halts
    // before the callee. Typed only: the fatal hook marks the machine (the standard idiom).
    #[test]
    fn spline_modifier_eval_path_at_distance_cyclic_chain_halts() {
        const MARK: u32 = 0xdead_0b1d;
        // (the key's start, `t`): `t` below the start walks back, above it walks forward.
        for (forward, t0, t) in [(false, 1.0f32, 0.5f32), (true, 0.25, 0.5)] {
            let mut c = fresh();
            fakes::machine(&mut c, forward as u32, MAGIC as u64 ^ 0x0034_5249, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = MARK;
            c.cop0[0] = 0;
            arm(&mut c, true, u32::MAX);
            let key = key_at(0);
            put32(&mut c, key + KEY_PREV, key);
            put32(&mut c, key + KEY_NEXT, key);
            put32(&mut c, key + KEY_T0, t0.to_bits());
            put32(&mut c, TRACK + TRACK_INDEX, 7);
            put32(&mut c, TRACK + TRACK_KEY, key);
            put32(&mut c, TRACK + TRACK_LENGTH, 10.0f32.to_bits());
            let result =
                spline_modifier_eval_path_at_distance(&mut c, TRACK, FpuF32::from_f32(t), 0, 0, 0);
            assert!(result.is_err(), "forward {forward}: the walk must halt");
            assert_eq!(c.cop0[0], MARK, "forward {forward}: the fatal hook ran");
            assert_eq!(c.bus.read32(CNT), 0, "forward {forward}: the callee ran");
        }
    }

    // The leaf: `v0` whole zero, the argument registers and the stack left alone, back to `ra`.
    fn leaf_outcome(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.pc as u64);
        c.bus.write64(RESULT + 0x10, c.g[SP][0]);
        c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write64(RESULT + 0x20 + 8 * i as u32, c.g[reg][0]);
        }
    }

    fn old_get_matrices(c: &mut Cpu) {
        ssx3_ee::s12::f_00360998__generated(c);
        leaf_outcome(c);
    }

    fn typed_get_matrices(c: &mut Cpu) {
        a_world_obj_get_matrices(c);
        leaf_outcome(c);
    }

    // Straight-line leaf (no branch): answers a whole zero whatever `v0` and the arguments hold.
    #[test]
    fn world_obj_get_matrices_boundary() {
        fakes::boundary_mapped(
            old_get_matrices,
            typed_get_matrices,
            64,
            &|c, seed| {
                fakes::machine(c, seed, MAGIC as u64 ^ 0x0036_0998, 0);
                c.pc = 0x0036_0998;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
