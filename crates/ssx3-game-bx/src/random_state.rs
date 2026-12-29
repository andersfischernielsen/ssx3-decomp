//! `Rand_Seed` (0x317958) and `Rand_Next` (0x317a08), native: the additive random generator.
//!
//! A generator is six words of guest memory, a 192-bit number with the most significant word
//! first. Three share this step, each with its own state: `Rand_NextMain`'s at 0x4ff018,
//! `Rand_NextGame`'s at 0x4ff030 and `GameRand_Next`'s at 0x4c9548. Races hang on the exact
//! sequences.
//!
//! Left out on purpose: cycle charges and the scratch registers but `v1` of `Rand_Seed`.

use crate::abi::{arg, ret, set_ret};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::V1, sx};
use ssx3_ee_rt::funcs::GuestFn;

const WORDS: usize = 6;
/// The word that counts the steps.
const COUNTER: usize = 5;
/// What seeding adds from each word to the next, beginning with the seed.
const SEED_STEPS: [u32; WORDS] = [
    0xf22d_0e56,
    0x9604_1893,
    0x3df3_b646,
    0x40dd_e76d,
    0x9732_7ae1,
    0xd1a9_fbe7,
];

/// The state of a generator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RandomState([u32; WORDS]);

impl RandomState {
    fn read(c: &mut Cpu, at: Addr) -> RandomState {
        RandomState(std::array::from_fn(|i| at.off(4 * i as u32).read_u32(c)))
    }

    fn write(self, c: &mut Cpu, at: Addr) {
        for (i, w) in self.0.into_iter().enumerate() {
            at.off(4 * i as u32).write_u32(c, w);
        }
    }

    /// The state `Rand_Seed` sets up for `seed`.
    fn seeded(seed: u32) -> RandomState {
        let mut word = seed;
        RandomState(SEED_STEPS.map(|step| {
            word = word.wrapping_add(step);
            word
        }))
    }

    /// One step; the new first word is the random number. The sum of the last two words runs up
    /// through the others, each word adding the one below it and the carry. Comparing the
    /// finished sum with the old word is enough for the carry: a word below that is all ones
    /// never carries. Then the counter goes up by one, and its carry runs up through all words.
    fn next(&mut self) -> u32 {
        let old = self.0;
        let new = &mut self.0;
        let (sum, mut carry) = old[4].overflowing_add(old[COUNTER]);
        new[4] = sum;
        for i in (0..4).rev() {
            new[i] = new[i + 1].wrapping_add(old[i]).wrapping_add(carry as u32);
            carry = new[i] < old[i];
        }
        for i in (0..WORDS).rev() {
            new[i] = new[i].wrapping_add(1);
            if new[i] != 0 {
                break;
            }
        }
        new[0]
    }
}

/// `void Rand_Seed(RandState* state, unsigned seed)` (0x317958). It leaves the fifth word in `v0`
/// and the fourth in `v1`, and two wrappers hand them on.
fn a_rand_seed(c: &mut Cpu) {
    let at = Addr(arg(c, 0));
    let state = RandomState::seeded(arg(c, 1));
    state.write(c, at);
    set_ret(c, state.0[4]);
    c.g[V1][0] = sx(state.0[3]);
    ret(c);
}

/// `unsigned Rand_Next(RandState* state)` (0x317a08).
fn a_rand_next(c: &mut Cpu) {
    let at = Addr(arg(c, 0));
    let mut state = RandomState::read(c, at);
    let v = state.next();
    state.write(c, at);
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_7958, a_rand_seed, "Rand_Seed"),
    (0x0031_7a08, a_rand_next, "Rand_Next"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::vectors::{self, Digest};
    use crate::difftest::{DATA, fill, fresh};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};

    const MAGIC: u64 = 0x5e0a_4c09;
    const RESULT: u32 = DATA + 0x1_1000;
    /// The three generators, and a state elsewhere.
    const MAIN: u32 = 0x004f_f018;
    const GAME: u32 = 0x004f_f030;
    const GAME_RAND: u32 = 0x004c_9548;
    const GENERATORS: [u32; 3] = [MAIN, GAME, GAME_RAND];
    const STATES: [u32; 4] = [MAIN, GAME, GAME_RAND, DATA + 0x1_1104];

    fn next_and_keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (v, pc) = (c.g[V0][0], c.pc);
        c.bus.write64(RESULT, v);
        c.bus.write32(RESULT + 8, pc);
    }

    fn seed_and_keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let (v0, v1, pc) = (c.g[V0][0], c.g[V1][0], c.pc);
        c.bus.write64(RESULT, v0);
        c.bus.write64(RESULT + 8, v1);
        c.bus.write32(RESULT + 16, pc);
    }

    /// States of zeros, ones, all ones and random words in every mix, so that each carry and
    /// every length of the counter's ripple occurs.
    #[test]
    fn rand_next_boundary() {
        fakes::boundary_mapped(
            |c| next_and_keep(c, ssx3_ee::s10::f_00317a08__generated),
            |c| next_and_keep(c, a_rand_next),
            2000,
            &|c, seed| {
                c.pc = 0x0031_7a08;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                let at = STATES[seed as usize % 4];
                fill(c, &mut r, at - 4, WORDS as u32 + 2);
                // Sums that end on all ones, so the counter's ripple passes that word.
                let ripple = seed % 7;
                let mut below = 0;
                for i in (0..WORDS as u32).rev() {
                    let random = r.next_u32();
                    let mut w = [0, 1, u32::MAX, u32::MAX - 1, random][random as usize % 5];
                    if i + ripple >= WORDS as u32 {
                        w = if i == COUNTER as u32 {
                            u32::MAX
                        } else {
                            u32::MAX.wrapping_sub(below)
                        };
                    }
                    below = below.wrapping_add(w);
                    c.bus.write32(at + 4 * i, w);
                }
                c.g[A0][0] = (r.next_u32() as u64) << 32 | at as u64;
            },
            kernel_map,
            &[],
        );
    }

    /// Seeds of either sign, and those that put the fifth word on either side of the sign bit.
    #[test]
    fn rand_seed_boundary() {
        let fifth = RandomState::seeded(0).0[4];
        fakes::boundary_mapped(
            |c| seed_and_keep(c, ssx3_ee::s10::f_00317958__generated),
            |c| seed_and_keep(c, a_rand_seed),
            300,
            &|c, seed| {
                c.pc = 0x0031_7958;
                let mut r = fakes::machine(c, seed, MAGIC + 0x100, 0);
                let at = STATES[seed as usize % 4];
                fill(c, &mut r, at - 4, WORDS as u32 + 2);
                let random = r.next_u32();
                let sign = 0x8000_0000_u32;
                let value = [
                    0,
                    1,
                    u32::MAX,
                    sign,
                    sign.wrapping_sub(fifth),
                    (sign - 1).wrapping_sub(fifth),
                    random,
                ][seed as usize % 7];
                c.g[A0][0] = (r.next_u32() as u64) << 32 | at as u64;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | value as u64;
            },
            kernel_map,
            &[],
        );
    }

    /// One call on `c`: `Rand_Seed` (`seeding`) or `Rand_Next` at `at`. Only the state at `at`
    /// changes; returns `v0`, the scratch `v1` of `Rand_Seed`, and the three states after it.
    fn step_on(
        c: &mut Cpu,
        f: GuestFn,
        seeding: bool,
        at: u32,
        seed: u32,
    ) -> (u64, u64, [RandomState; 3]) {
        c.g[A0][0] = at as u64;
        c.g[A1][0] = seed as u64;
        c.cycles = 0;
        let before = GENERATORS.map(|g| RandomState::read(c, Addr(g)));
        f(c);
        let after = GENERATORS.map(|g| RandomState::read(c, Addr(g)));
        for (i, g) in GENERATORS.into_iter().enumerate() {
            assert_eq!(before[i] != after[i], g == at, "{at:#x} and {g:#x}");
        }
        // `Rand_Next` leaves a scratch value in `v1`.
        let v1 = if seeding { c.g[V1][0] } else { 0 };
        (c.g[V0][0], v1, after)
    }

    /// What a step folds into the outcome: its results and the three states.
    fn fold(d: &mut Digest, (v0, v1, states): &(u64, u64, [RandomState; 3])) {
        d.u64(*v0);
        d.u64(*v1);
        for w in states.iter().flat_map(|s| s.0) {
            d.u64(w as u64);
        }
    }

    /// 200,000 steps from each of several seeds, the three generators in turn: every result and,
    /// after every step, every word of all three states. Without the oracle the typed side's
    /// results and states go into one outcome per seed.
    #[test]
    fn long_sequences_match_the_original() {
        const STEPS: usize = 200_000;
        let old: [GuestFn; 2] = [
            ssx3_ee::s10::f_00317958__generated,
            ssx3_ee::s10::f_00317a08__generated,
        ];
        let typed: [GuestFn; 2] = [a_rand_seed, a_rand_next];
        let live = !vectors::replay();
        let (mut old_machine, mut typed_machine) = (fresh(), fresh());
        let mut call = |d: &mut Digest, f: usize, at: u32, seed: u32| {
            let b = step_on(&mut typed_machine, typed[f], f == 0, at, seed);
            if live {
                let a = step_on(&mut old_machine, old[f], f == 0, at, seed);
                assert_eq!(a, b, "function {f} at {at:#x}, seed {seed:#x}");
            }
            fold(d, &b);
        };
        let seeds = [0, 1, 0x1234_5678, 0x8000_0000, 0xdead_beef, u32::MAX];
        for (i, seed) in seeds.into_iter().enumerate() {
            let mut d = Digest::default();
            call(&mut d, 0, MAIN, seed);
            call(&mut d, 0, GAME, !seed);
            call(&mut d, 0, GAME_RAND, seed.rotate_left(16) ^ 0x55);
            for step in 0..STEPS {
                call(&mut d, 1, GENERATORS[step % 5 % 3], 0);
            }
            vectors::check_outcome(i as u32, &d);
        }
    }

    /// The carry into the fourth word fills it up exactly, so it must go on into the third. The
    /// old body runs with the oracle, the adapter without it.
    #[test]
    fn a_carry_that_fills_a_word_goes_on() {
        let mut state = RandomState([0, 0, 0, u32::MAX - 1, 3, u32::MAX - 1]);
        let mut c = fresh();
        state.write(&mut c, Addr(MAIN));
        c.g[A0][0] = MAIN as u64;
        if vectors::replay() {
            a_rand_next(&mut c);
        } else {
            ssx3_ee::s10::f_00317a08__generated(&mut c);
        }
        assert_eq!(state.next(), 1);
        assert_eq!(state, RandomState([1, 1, 1, 0, 1, u32::MAX]));
        assert_eq!(state, RandomState::read(&mut c, Addr(MAIN)));
    }

    /// The counter wraps in the middle of a sequence, from states whose upper words are about to.
    /// Without the oracle the typed side's results and states go into one outcome per start.
    #[test]
    fn sequences_across_the_counter_wrap_match_the_original() {
        let live = !vectors::replay();
        let (mut old_machine, mut typed_machine) = (fresh(), fresh());
        let starts = [0, 1, u32::MAX, 0x7fff_ffff, 0x9e37_79b9];
        for (n, upper) in starts.into_iter().enumerate() {
            for c in [&mut old_machine, &mut typed_machine] {
                for i in 0..WORDS as u32 {
                    let w = if i as usize == COUNTER {
                        u32::MAX - 20
                    } else {
                        upper
                    };
                    c.bus.write32(GAME + 4 * i, w);
                }
            }
            fn run(c: &mut Cpu, f: GuestFn) -> (u64, RandomState) {
                c.g[A0][0] = GAME as u64;
                f(c);
                (c.g[V0][0], RandomState::read(c, Addr(GAME)))
            }
            let mut d = Digest::default();
            for step in 0..60 {
                let b = run(&mut typed_machine, a_rand_next);
                if live {
                    let a = run(&mut old_machine, ssx3_ee::s10::f_00317a08__generated);
                    assert_eq!(a, b, "upper words {upper:#x}, step {step}");
                }
                d.u64(b.0);
                for w in b.1.0 {
                    d.u64(w as u64);
                }
            }
            vectors::check_outcome(n as u32, &d);
        }
    }
}
