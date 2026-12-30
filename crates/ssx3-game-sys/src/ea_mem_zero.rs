//! `EA_MemZero` (0x3e6220), native: clear a block through `EA_MemSet`.
//!
//! The size goes on as a whole 64-bit register, and `a3`, `t0`..`t3` and `v0` as they came in.
//! Left out on purpose: cycle charges, the stack frame and the saved `ra` (`EA_MemSet` reads
//! nothing of the caller's frame).

use crate::abi::arg64;
use crate::call::{Flow, JOB_RA, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// `void EA_MemSet(void* block, int value, unsigned size)`.
const EA_MEM_SET: u32 = 0x003e_6448;

/// `void EA_MemZero(void* block, unsigned size)` (0x3e6220). The block goes on in `a0` as the
/// whole register it came in.
fn mem_zero(c: &mut Cpu, block: u64, size: u64) -> Flow {
    c.g[A0][0] = block;
    c.g[A1][0] = 0;
    c.g[A2][0] = size;
    call_ptr(c, EA_MEM_SET, JOB_RA)
}

fn a_mem_zero(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (block, size) = (arg64(c, 0), arg64(c, 1));
    if mem_zero(c, block, size).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacement of this unit: (address, register adapter, name).
/// EA_MemZero called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_zero(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e6220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_zero)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (block, size) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        if mem_zero(c, block, size).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x003e_6220, a_mem_zero, "EA_MemZero")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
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
                        return fall_back(c);
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_mem_set, EA_MEM_SET, ssx3_ee::s14::OVERRIDE_003E6448, ssx3_game_base::difftest::fakes::deleted_body),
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
        fakes::boundary(|c| keep(c, a_mem_zero), SEEDS, &setup);
    }
}
