//! `WorldPainterQuery_ResetAll` (`cWorldPainterQuery`), native: the reset of every world painter
//! query slot, which forwards to `WorldPainterQuery_ResetList`. Its old body was register-level
//! (`worldpainterman.rs`); the generated twin is the oracle of the test.
//!
//! The call into `WorldPainterQuery_ResetList`, still register-level, stays a `gcall` by address.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the argument
//! registers the old body left stale and the `v0` it took over from its (void) callee.

use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// `WorldPainterQuery_ResetList()` (0x2c03a8): writes the reset float into every query slot.
const QUERY_RESET_LIST: u32 = 0x002c_03a8;

/// `void WorldPainterQuery_ResetAll(void)` (0x2c03e8): forwards to `WorldPainterQuery_ResetList`.
pub fn world_painter_query_reset_all(c: &mut Cpu) -> R<()> {
    gcall(c, QUERY_RESET_LIST, [])?;
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_query_reset_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_query_reset_all(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002c_03e8, a_query_reset_all, "WorldPainterQuery_ResetAll")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6cc;
    const MAGIC: u32 = 0x4e38_4503;
    const STACK: u32 = crate::difftest::SP;

    /// Fixture areas (all within `DATA + 0x7_0000..0x8_0000`).
    const LISTS: u32 = DATA + 0x7_2000;
    const TABLE: u32 = DATA + 0x7_3000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// The real bodies of the register-level callees that are too heavy or too far from these
    /// functions run while the gate is off; with it on they answer 0 (the fill also does its
    /// work, so the RAM comparison sees how much of the block the reset clears).
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    c.g[V0][0] = 0;
                    c.pc = c.g[RA][0] as u32;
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

    /// Finite float values (the PS2 float has no NaN or infinity); the last ones are large
    /// enough to saturate sums.
    const POOL: [f32; 12] = [
        0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 100.0, 1500.0, 1e-3, 3.0, 3.0e38, -3.0e38,
    ];

    /// A list of up to three query slots at `TABLE` (the head at `gp + 0x790`), the literal the
    /// reset writes (`gp - 0x428c`) random; the slots hold random words.
    #[test]
    fn world_painter_query_reset_all_boundary() {
        run(a_query_reset_all, 0x002c_03e8, &|c, r, seed| {
            let n = seed % 4;
            fill(c, r, LISTS, 0x10);
            for i in 0..n {
                let node = TABLE + 0x20 * i;
                fill(c, r, node, 8);
                put32(c, node, LISTS + 4 * i);
                let next = if i + 1 < n { TABLE + 0x20 * (i + 1) } else { 0 };
                put32(c, node + 0x14, next);
            }
            put32(c, GAME_GP + 0x790, if n == 0 { 0 } else { TABLE });
            let lit = pickf(r, &POOL);
            put32(c, GAME_GP.wrapping_sub(0x428c), lit);
        });
    }
}
