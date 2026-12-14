//! `src/fe/ovstates.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Front-end widget notifications.

// ---------------------------------------------------------------------------
// Front-end state changes.

/// `a + off`.
#[inline(always)]
pub(crate) fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// `addiu sp, sp, -n`.
#[inline(always)]
pub(crate) fn open(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(n));
}

/// `addiu sp, sp, n; jr ra` (`ra` already reloaded by the caller).
#[inline(always)]
pub(crate) fn close(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(n));
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// FE widget messages.

// ---------------------------------------------------------------------------
// Front end: title / main menu.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;
    // gp - 0x428c

    // -------------------------------------------------------------- front end

    // ------------------------------------------------------- front end widgets

    /// Scrambled registers and a game-like `gp` (no fake-call hooks: these
    /// tests only reach callees that are already ported).
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x47_0133 ^ ((seed as u64) << 9) ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    // ------------------------------------------------------------------- FE.

    // ------------------------------------------------------- title screen timers

    use crate::difftest::fakes;
    use std::sync::atomic::AtomicUsize;

    /// The word that arms oc783's callee fakes in a machine's RAM.
    pub(crate) const OC783_CTRL: u32 = DATA + 0x30_0010;

    pub(crate) const OC783_MAGIC: u32 = 0x0783_f4ce;

    /// The mailbox word of the fake for `addr` (0: the fake's own pointer).
    pub(crate) fn oc783_mail(addr: u32) -> u32 {
        DATA + 0x30_2000 + (addr & 0xffc)
    }

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc783_arm(c: &mut Cpu) {
        c.bus.write32(OC783_CTRL, OC783_MAGIC);
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc783_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc783_mail(addr), 1);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox unless it unwound.
    pub(crate) fn oc783_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc783_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                2 => a0,
                m => (m - 3) as u64,
            };
        }
    }

    macro_rules! oc783_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC783_CTRL) != OC783_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc783_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc783_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc783_fakes!(
        (
            oc783_fk_3e18c8,
            OC783_PREV_3E18C8,
            ee::s14::OVERRIDE_003E18C8,
            ee::s14::f_003e18c8__generated,
            0x003e_18c8
        ),
        (
            oc783_fk_3b39b8,
            OC783_PREV_3B39B8,
            ee::s13::OVERRIDE_003B39B8,
            ee::s13::f_003b39b8__generated,
            0x003b_39b8
        ),
        (
            oc783_fk_317670,
            OC783_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc783_fk_397cc0,
            OC783_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc783_fk_39c870,
            OC783_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc783_fk_3e6448,
            OC783_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc783_fk_266cd8,
            OC783_PREV_266CD8,
            ee::s07::OVERRIDE_00266CD8,
            ee::s07::f_00266cd8__generated,
            0x0026_6cd8
        ),
        (
            oc783_fk_261008,
            OC783_PREV_261008,
            ee::s06::OVERRIDE_00261008,
            ee::s06::f_00261008__generated,
            0x0026_1008
        ),
        (
            oc783_fk_25b688,
            OC783_PREV_25B688,
            ee::s06::OVERRIDE_0025B688,
            ee::s06::f_0025b688__generated,
            0x0025_b688
        ),
        (
            oc783_fk_14dd58,
            OC783_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc783_fk_28b180,
            OC783_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc783_fk_2b0da0,
            OC783_PREV_2B0DA0,
            ee::s08::OVERRIDE_002B0DA0,
            ee::s08::f_002b0da0__generated,
            0x002b_0da0
        ),
        (
            oc783_fk_3dedc0,
            OC783_PREV_3DEDC0,
            ee::s14::OVERRIDE_003DEDC0,
            ee::s14::f_003dedc0__generated,
            0x003d_edc0
        ),
        (
            oc783_fk_317f38,
            OC783_PREV_317F38,
            ee::s10::OVERRIDE_00317F38,
            ee::s10::f_00317f38__generated,
            0x0031_7f38
        ),
        (
            oc783_fk_3ded50,
            OC783_PREV_3DED50,
            ee::s14::OVERRIDE_003DED50,
            ee::s14::f_003ded50__generated,
            0x003d_ed50
        ),
        (
            oc783_fk_287968,
            OC783_PREV_287968,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968
        ),
        (
            oc783_fk_2b0e60,
            OC783_PREV_2B0E60,
            ee::s08::OVERRIDE_002B0E60,
            ee::s08::f_002b0e60__generated,
            0x002b_0e60
        ),
        (
            oc783_fk_14dc80,
            OC783_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc783_fk_2adf60,
            OC783_PREV_2ADF60,
            ee::s08::OVERRIDE_002ADF60,
            ee::s08::f_002adf60__generated,
            0x002a_df60
        ),
        (
            oc783_fk_2b9100,
            OC783_PREV_2B9100,
            ee::s08::OVERRIDE_002B9100,
            ee::s08::f_002b9100__generated,
            0x002b_9100
        ),
        (
            oc783_fk_252fa0,
            OC783_PREV_252FA0,
            ee::s06::OVERRIDE_00252FA0,
            ee::s06::f_00252fa0__generated,
            0x0025_2fa0
        ),
    );

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_CTRL;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_MAGIC;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_SEQ;

    use crate::game::main::loadscreens::tests::oc736_fake_call;

    /// The fake callee: the shared oc736 fake (log, result mailbox), then the
    /// per-callee mask, if any, forces a 0 result on its clear bits.
    pub(crate) fn oc800_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let slot = OC800_SEQ + ((addr >> 2) & 0x3ff) * 8;
        let mask = c.bus.read32(slot);
        let n = c.bus.read32(slot + 4);
        if mask != 0 {
            c.bus.write32(slot + 4, n + 1);
        }
        oc736_fake_call(c, addr);
        if mask != 0 && c.pc == ra && (mask >> (n % 32)) & 1 == 0 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc800_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC800_CTRL) != OC800_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc800_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc800_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc800_fakes!(
        (
            oc800_fake_147318,
            OC800_PREV_147318,
            ee::s01::OVERRIDE_00147318,
            ee::s01::f_00147318__generated,
            0x00147318
        ),
        (
            oc800_fake_1474a8,
            OC800_PREV_1474A8,
            ee::s01::OVERRIDE_001474A8,
            ee::s01::f_001474a8__generated,
            0x001474a8
        ),
        (
            oc800_fake_181bd0,
            OC800_PREV_181BD0,
            ee::s02::OVERRIDE_00181BD0,
            ee::s02::f_00181bd0__generated,
            0x00181bd0
        ),
        (
            oc800_fake_1887a0,
            OC800_PREV_1887A0,
            ee::s02::OVERRIDE_001887A0,
            ee::s02::f_001887a0__generated,
            0x001887a0
        ),
        (
            oc800_fake_192240,
            OC800_PREV_192240,
            ee::s02::OVERRIDE_00192240,
            ee::s02::f_00192240__generated,
            0x00192240
        ),
        (
            oc800_fake_192488,
            OC800_PREV_192488,
            ee::s02::OVERRIDE_00192488,
            ee::s02::f_00192488__generated,
            0x00192488
        ),
        (
            oc800_fake_1a1cb8,
            OC800_PREV_1A1CB8,
            ee::s03::OVERRIDE_001A1CB8,
            ee::s03::f_001a1cb8__generated,
            0x001a1cb8
        ),
        (
            oc800_fake_1a86e8,
            OC800_PREV_1A86E8,
            ee::s03::OVERRIDE_001A86E8,
            ee::s03::f_001a86e8__generated,
            0x001a86e8
        ),
        (
            oc800_fake_1d53b0,
            OC800_PREV_1D53B0,
            ee::s04::OVERRIDE_001D53B0,
            ee::s04::f_001d53b0__generated,
            0x001d53b0
        ),
        (
            oc800_fake_25b650,
            OC800_PREV_25B650,
            ee::s06::OVERRIDE_0025B650,
            ee::s06::f_0025b650__generated,
            0x0025b650
        ),
        (
            oc800_fake_260f80,
            OC800_PREV_260F80,
            ee::s06::OVERRIDE_00260F80,
            ee::s06::f_00260f80__generated,
            0x00260f80
        ),
        (
            oc800_fake_266ca0,
            OC800_PREV_266CA0,
            ee::s07::OVERRIDE_00266CA0,
            ee::s07::f_00266ca0__generated,
            0x00266ca0
        ),
        (
            oc800_fake_317670,
            OC800_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc800_fake_317d70,
            OC800_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x00317d70
        ),
        (
            oc800_fake_39a3f8,
            OC800_PREV_39A3F8,
            ee::s13::OVERRIDE_0039A3F8,
            ee::s13::f_0039a3f8__generated,
            0x0039a3f8
        ),
        (
            oc800_fake_39a568,
            OC800_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039a568
        ),
        (
            oc800_fake_39a670,
            OC800_PREV_39A670,
            ee::s13::OVERRIDE_0039A670,
            ee::s13::f_0039a670__generated,
            0x0039a670
        ),
        (
            oc800_fake_39a768,
            OC800_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039a768
        ),
        (
            oc800_fake_39a7a8,
            OC800_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039a7a8
        ),
        (
            oc800_fake_39c778,
            OC800_PREV_39C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039c778
        ),
        (
            oc800_fake_39c870,
            OC800_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039c870
        ),
        (
            oc800_fake_39d860,
            OC800_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039d860
        ),
        (
            oc800_fake_39e318,
            OC800_PREV_39E318,
            ee::s13::OVERRIDE_0039E318,
            ee::s13::f_0039e318__generated,
            0x0039e318
        ),
        (
            oc800_fake_39f320,
            OC800_PREV_39F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039f320
        ),
        (
            oc800_fake_39f400,
            OC800_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039f400
        ),
        (
            oc800_fake_3a1000,
            OC800_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a1000
        ),
        (
            oc800_fake_3e5698,
            OC800_PREV_3E5698,
            ee::s14::OVERRIDE_003E5698,
            ee::s14::f_003e5698__generated,
            0x003e5698
        ),
        (
            oc800_fake_3e56e0,
            OC800_PREV_3E56E0,
            ee::s14::OVERRIDE_003E56E0,
            ee::s14::f_003e56e0__generated,
            0x003e56e0
        ),
        (
            oc800_fake_3f3b18,
            OC800_PREV_3F3B18,
            ee::s14::OVERRIDE_003F3B18,
            ee::s14::f_003f3b18__generated,
            0x003f3b18
        ),
        (
            oc800_fake_41aa88,
            OC800_PREV_41AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041aa88
        ),
    );
}
