//! `src/be/beintoption.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call;
use crate::call::call_ptr;

use crate::call::Callee;
use crate::call::Frame;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0014_f678,
    be_option_int_get_quick_message_key,
    "BEOptionInt_GetQuickMessageKey",
)];

// ---------------------------------------------------------------------------
// Callees, under the names the generated bodies give them.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const USTR_FROM_ASCII_2: Callee = Callee {
        addr: 0x002c_2540,
        f: ee::s08::UStr_FromAscii_2,
    };

    pub const WORLD_PAINTER_GET_IRRADIANCE_NAME2: Callee = Callee {
        addr: 0x002e_f198,
        f: ee::s09::WorldPainter_GetIrradianceName2,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Options.

/// `BEOptionInt_GetQuickMessageKey(self, index)` (0x14f678): format the index
/// into a small stack buffer and look the key up.
pub fn be_option_int_get_quick_message_key(c: &mut Cpu) {
    call::guest(c, |c| {
        c.cycles += 12;
        c.g[A2][0] = c.g[A1][0];
        let frame = Frame::open(c, 0x30);
        c.g[A1][0] = 0x0046_0000;
        frame.save_ra(c, 0x20);
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx(0x0046_0000u32.wrapping_sub(0x5940));
        call_ptr(c, 0x0041_7828, 0x0014_f694)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[RA][0] = 0x0014_f69c;
        call_ptr(c, 0x0031_7670, 0x0014_f69c)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Option defaults and quick messages.

// ---------------------------------------------------------------------------
// Option / reward backend accessors.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    #[test]
    fn be_option_int_get_quick_message_key_matches() {
        check(
            ssx3_ee::s01::f_0014f678,
            be_option_int_get_quick_message_key,
            100,
            &|c, seed| {
                let mut r = Rng(0xf678_0000 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                c.g[A1][0] = if seed % 2 == 0 {
                    (seed % 100) as u64
                } else {
                    r.next_u32() as u64
                };
                // A tiny format string at the address the original uses.
                for (i, b) in [b'%', b'd', 0, 0].into_iter().enumerate() {
                    c.bus.write8(0x0045_a6c0 + i as u32, b);
                }
            },
        );
    }

    // ------------------------------------------------------ option / reward

    /// A vtable the object points at.
    pub(crate) const VT: u32 = DATA + 0x8000;

    /// A `{ short delta; short; void (*fn)(); }` slot pointing at [`FAKE`].
    pub(crate) fn slot(c: &mut Cpu, vt: u32, off: u32) {
        c.bus.write16(vt + off, 0);
        c.bus.write32(vt + off + 4, FAKE);
    }

    // ------------------------------------------------------------- option swap
}
