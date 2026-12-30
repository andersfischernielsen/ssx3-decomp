//! `TransitionEffect_AllocData` (`cTransitionEffect`), native: the pool of the four transition
//! effect data blocks. Its old body was register-level (`world_cache.rs`); the generated twin is
//! the oracle of the test.
//!
//! The pool's flags and data blocks stay in guest RAM where register-level code still reads them,
//! through named addresses.
//!
//! Not reproduced on purpose: cycle charges and the `AT` scratch of the leaf body.

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

const GP_BASE: u32 = 0x004a_30f0;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The word at `gp + off`.
fn gp_rd(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

const TRANSITION_FLAGS: u32 = 0x0053_8850;
const TRANSITION_DATA: u32 = 0x0053_82c0;
const TRANSITION_COUNT: u32 = 4;
const TRANSITION_DATA_SIZE: u32 = 0x64;

/// `void* TransitionEffect_AllocData(void)` (0x2e4ce8): take the first free slot of the four
/// transition effect data blocks (marking its flag), or the fallback block (`gp + 0xa2c`) when all
/// are taken.
pub fn transition_alloc_data(c: &mut Cpu) -> u32 {
    for i in 0..TRANSITION_COUNT {
        let flag = TRANSITION_FLAGS.wrapping_add(4 * i);
        if rd32(c, flag) == 0 {
            wr32(c, flag, 1);
            return TRANSITION_DATA.wrapping_add(TRANSITION_DATA_SIZE * i);
        }
    }
    gp_rd(c, 0xa2c)
}

// --- Adapters. -----------------------------------------------------------------------------------

fn a_transition_alloc(c: &mut Cpu) {
    adapt(c, e_transition_alloc)
}

fn e_transition_alloc(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(transition_alloc_data(c)))
}

/// The replacements of this unit: (address, adapter, name).
/// TransitionEffect_AllocData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_alloc(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4ce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_alloc)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let data = transition_alloc_data(c);
        set_ret(c, data);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_4ce8,
    a_transition_alloc,
    "TransitionEffect_AllocData",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::*;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6cc;
    const MAGIC: u32 = 0x4e38_4503;
    const STACK: u32 = crate::difftest::SP;

    /// Where the wrappers store `v0` and `f0`.
    const RES: u32 = DATA + 0x7_0000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// The real bodies of the register-level callees that are too heavy or too far from these
    /// functions run while the gate is off; with it on they answer 0 (the fill also does its
    /// work, so the RAM comparison sees how much of the block the reset clears).
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    c.g[V0][0] = 0;
                    c.pc = c.g[RA][0] as u32;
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
        fake_path_parse s07 OVERRIDE_0026ADF0 f_0026adf0__generated;
        fake_seq_clear s10 OVERRIDE_00314668 f_00314668__generated;
        fake_seq_fade_out_all s10 OVERRIDE_003146D0 f_003146d0__generated;
        fake_seq_remove_trigger s10 OVERRIDE_00314718 f_00314718__generated;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4503 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store `v0` (all 64 bits) where the RAM comparison sees it.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    /// Every subset of the four flags (all taken: the fallback block at `gp + 0xa2c`).
    #[test]
    fn transition_alloc_data_boundary() {
        store_v0!(t, a_transition_alloc);
        run(t, 0x002e_4ce8, &|c, r, seed| {
            for i in 0..4 {
                let busy = (seed >> i) & 1;
                let flag = if busy == 1 {
                    pick(r, &[1, 7, 0x8000_0000])
                } else {
                    0
                };
                put32(c, 0x0053_8850 + 4 * i, flag);
            }
            let fallback = pick(r, &[0, 0x0053_8300, 0xffff_fff0, DATA + 0x100]);
            put32(c, GAME_GP + 0xa2c, fallback);
        });
    }
}
