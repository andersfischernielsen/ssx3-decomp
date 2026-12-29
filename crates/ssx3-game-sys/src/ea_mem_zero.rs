//! `EA_MemZero` (0x3e6220), native: clear a block through `EA_MemSet`.
//!
//! The size goes on as a whole 64-bit register, and `a3`, `t0`..`t3` and `v0` as they came in.
//! Left out on purpose: cycle charges, the stack frame and the saved `ra` (`EA_MemSet` reads
//! nothing of the caller's frame).

use crate::call::{Flow, JOB_RA, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// `void EA_MemSet(void* block, int value, unsigned size)`.
const EA_MEM_SET: u32 = 0x003e_6448;

/// `void EA_MemZero(void* block, unsigned size)` (0x3e6220). `a0` must still hold the block,
/// which goes on in it.
fn mem_zero(c: &mut Cpu, size: u64) -> Flow {
    c.g[A1][0] = 0;
    c.g[A2][0] = size;
    call_ptr(c, EA_MEM_SET, JOB_RA)
}

fn a_mem_zero(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if mem_zero(c, c.g[A1][0]).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacement of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x003e_6220, a_mem_zero, "EA_MemZero")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 600;
    /// The fakes' gate, their call counter, the call index one unwinds at (all ones: none), what
    /// the wrappers keep, and by call index the answers and the journal.
    const GATE: u32 = DATA + 0x8380;
    const COUNTER: u32 = GATE + 0x4;
    const UNWIND_AT: u32 = GATE + 0x8;
    const RESULT: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x40;
    const JOURNAL: u32 = GATE + 0x100;
    const MAGIC: u32 = 0x5e0a_4c21;
    /// The answer that leaves `v0` as the caller had it.
    const KEEP_V0: u64 = 0x5e0a_4c4c_5e0a_4c4c;

    /// A result left alone, null, small, negative, zero under junk, and junk.
    const ANSWER_SCRIPT: [u64; 6] = [
        KEEP_V0,
        0,
        1,
        0xffff_ffff_8000_1234,
        0x1234_5678_0000_0000,
        0x0102_0304_a5b6_c7d8,
    ];

    /// Keep the whole `v0` and `pc` a function ends with, returned or unwound (not `sp`: the old
    /// body left its frame open on an unwind, the typed one has none).
    fn keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let ends = [c.g[V0][0], c.pc as u64];
        for (i, v) in ends.into_iter().enumerate() {
            c.bus.write64(RESULT + 8 * i as u32, v);
        }
    }

    /// Journal the call: its entry `pc` and every whole argument register a callee may read (not
    /// `sp`: the old body called with its frame below it, the typed one has none). Then clobber
    /// the caller-saved registers, answer from the script, and return or unwind.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let registers = [V0, A0, A1, A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let entry = [target as u64, c.pc as u64];
        for (i, v) in entry.into_iter().chain(registers).enumerate() {
            c.bus.write64(JOURNAL + 0x80 * n + 8 * i as u32, v);
        }
        for r in [
            AT, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ] {
            c.g[r][0] = fakes::mix((n << 8 | r as u32) as u64);
        }
        let v = c.bus.read64(ANSWERS + 8 * n);
        if v != KEEP_V0 {
            c.g[V0][0] = v;
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gates {
        ($(($name:ident, $addr:expr, $slot:expr, $gen:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name, prev_cell($name)); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_mem_set, EA_MEM_SET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_ee::s14::f_003e6448__generated),
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register with `v` in its low word and junk above.
    fn junk_above(r: &mut Rng, v: u32) -> u64 {
        (r.next_u32() as u64) << 32 | v as u64
    }

    /// A machine at `entry` with the fakes armed, scripted answers and the unwinding call by
    /// seed, then `fix`.
    fn scripted(entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) -> impl Fn(&mut Cpu, u32) + '_ {
        move |c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            c.bus.write32(COUNTER, 0);
            for i in 0..4 {
                let v = pick(&mut r, &ANSWER_SCRIPT);
                c.bus.write64(ANSWERS + 8 * i, v);
            }
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, u32::MAX, 1, 2][seed as usize % 5]);
            fix(c, &mut r, seed);
        }
    }

    #[test]
    fn mem_zero_boundary() {
        let setup = scripted(0x003e_6220, &|c, r, _| {
            c.g[A0][0] = junk_above(r, 0x0080_1234);
            c.g[A1][0] = junk_above(r, 0x120);
        });
        fakes::boundary(
            |c| keep(c, ssx3_ee::s14::f_003e6220__generated),
            |c| keep(c, a_mem_zero),
            SEEDS,
            &setup,
        );
    }
}
