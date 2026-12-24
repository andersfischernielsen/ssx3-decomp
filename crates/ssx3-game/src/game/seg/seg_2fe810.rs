//! `src/seg/seg_2fe810.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// __ieee754_rem_pio2f (0x40e878)

pub(crate) mod callee {}

pub(crate) mod kernel_rem_pio2f_reg {}

pub(crate) mod kernel_rem_pio2f_slot {}

pub(crate) mod kernel_rem_pio2f_head {}

// ---------------------------------------------------------------------------
// __kernel_rem_pio2f (0x40ec58)

// Direct-call targets of this module (address, readable alias in the shard).

// IPU registers as the decoder sees them: command (write), control (busy and
// error bits) and the bit-stream reads.

// Direct-call targets of the decode and output chain (readable aliases).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;
    use crate::difftest::elf_image;
    use crate::difftest::scramble;

    /// A machine with the game image loaded (jump tables, `.lit4`), `gp`
    /// set and `pc` at `entry` (the generated slot dispatches on it).
    pub(crate) fn oc383_machine(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = Rng(0x0383_0000_0000 ^ salt ^ (seed as u64) << 20);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = sx(GAME_GP);
        c.pc = entry;
        r
    }

    thread_local! {
        /// The back-edge checks of a spied run: (loop head, cycles).
        static KERNEL_REM_PIO2F_CHECKS: std::cell::RefCell<Vec<(u32, u64)>> =
            const { std::cell::RefCell::new(Vec::new()) };
        /// Per event-test call: each loop head once, with the cycles of its
        /// first back-edge check after entering at cycle 1000.
        static KERNEL_REM_PIO2F_HEADS: std::cell::RefCell<Vec<Vec<(u32, u64)>>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    // ------------------------------------------------------------------
    // libmpeg_SequenceHeader

    // ------------------------------------------------------------------
    // libmpeg_SetupMacroblock

    // ------------------------------------------------------------------
    // libmpeg_SetupPredBlock

    // ------------------------------------------------------------------
    // libmpeg_WaitBdec

    macro_rules! oc1120_fakes {
        ($(($fake:ident, $addr:expr, $slot:ident, $gen:ident, $k:expr, $side:expr, $outs:expr)),* $(,)?) => {
            $(
                pub(crate) fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1120_CTRL) != OC1120_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::s15::$gen);
                    }
                    oc1120_fake(c, $addr, $k, $side, $outs)
                }
            )*

        };
    }

    oc1120_fakes!();

    // ------------------------------------------------------------------
    // libmpeg_DecodeSlice

    // ------------------------------------------------------------------
    // libmpeg_DecodeMacroblock

    // ------------------------------------------------------------------
    // libmpeg_CopyOutputRaw

    // ------------------------------------------------------------------
    // libmpeg_ConvertPictureCsc

    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;
}
