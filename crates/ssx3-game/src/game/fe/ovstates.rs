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

    use ssx3_ee as ee;
    // gp - 0x428c

    // -------------------------------------------------------------- front end

    // ------------------------------------------------------- front end widgets

    // ------------------------------------------------------------------- FE.

    // ------------------------------------------------------- title screen timers

    use crate::difftest::fakes;
    use std::sync::atomic::AtomicUsize;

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
