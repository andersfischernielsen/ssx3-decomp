//! `src/fe/festateaudiooptions.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).
#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated name of each address, so a later hand-written
// replacement of a callee is reached through its override slot too).

pub(crate) mod callee {}

// ------------------------------------- cFEStateRequestLine_TransitionIn

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use crate::difftest::fakes;
    use crate::difftest::Rng;
    use crate::difftest::GAME_GP;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // Fixture objects live in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    /// Gate word of this module's fakes, and its magic value.
    pub(crate) const OC853_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC853_MAGIC: u32 = 0x4f43_3835;

    /// The state object (`self`).
    pub(crate) const OC853_SELF: u32 = DATA + 0x21_0000;

    /// The widget handed to the action/created handlers.
    pub(crate) const OC853_WIDGET: u32 = DATA + 0x22_0000;

    /// A scattered pool the object pointers point into (0x4000 bytes).
    pub(crate) const OC853_POOL: u32 = DATA + 0x23_0000;

    /// The world object at `gp-0x848`.
    pub(crate) const OC853_WORLD: u32 = DATA + 0x24_0000;

    /// The forced-result word of the fake for `addr` (1 = return 0).
    pub(crate) fn oc853_mail(addr: u32) -> u32 {
        OC853_CTRL + 0x100 + (addr & 0xffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns 0 if
    /// its mailbox asks for it.
    pub(crate) fn oc853_fake_call(c: &mut Cpu, addr: u32) {
        let mail = c.bus.read32(oc853_mail(addr));
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc == ra && mail == 1 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc853_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC853_CTRL) != OC853_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc853_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc853_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc853_fakes!(
        (
            oc853_fake_14dc80,
            OC853_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014dc80
        ),
        (
            oc853_fake_14dd58,
            OC853_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014dd58
        ),
        (
            oc853_fake_1587f8,
            OC853_PREV_1587F8,
            ee::s01::OVERRIDE_001587F8,
            ee::s01::f_001587f8__generated,
            0x001587f8
        ),
        (
            oc853_fake_147488,
            OC853_PREV_147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x00147488
        ),
        (
            oc853_fake_150928,
            OC853_PREV_150928,
            ee::s01::OVERRIDE_00150928,
            ee::s01::f_00150928__generated,
            0x00150928
        ),
        (
            oc853_fake_158728,
            OC853_PREV_158728,
            ee::s01::OVERRIDE_00158728,
            ee::s01::f_00158728__generated,
            0x00158728
        ),
        (
            oc853_fake_158750,
            OC853_PREV_158750,
            ee::s01::OVERRIDE_00158750,
            ee::s01::f_00158750__generated,
            0x00158750
        ),
        (
            oc853_fake_158848,
            OC853_PREV_158848,
            ee::s01::OVERRIDE_00158848,
            ee::s01::f_00158848__generated,
            0x00158848
        ),
        (
            oc853_fake_158820,
            OC853_PREV_158820,
            ee::s01::OVERRIDE_00158820,
            ee::s01::f_00158820__generated,
            0x00158820
        ),
        (
            oc853_fake_28b180,
            OC853_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028b180
        ),
        (
            oc853_fake_28bf78,
            OC853_PREV_28BF78,
            ee::s07::OVERRIDE_0028BF78,
            ee::s07::f_0028bf78__generated,
            0x0028bf78
        ),
        (
            oc853_fake_28c2d0,
            OC853_PREV_28C2D0,
            ee::s07::OVERRIDE_0028C2D0,
            ee::s07::f_0028c2d0__generated,
            0x0028c2d0
        ),
        (
            oc853_fake_317d70,
            OC853_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x00317d70
        ),
        (
            oc853_fake_39f320,
            OC853_PREV_39F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039f320
        ),
        (
            oc853_fake_39f190,
            OC853_PREV_39F190,
            ee::s13::OVERRIDE_0039F190,
            ee::s13::f_0039f190__generated,
            0x0039f190
        ),
        (
            oc853_fake_39f400,
            OC853_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039f400
        ),
        (
            oc853_fake_39d860,
            OC853_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039d860
        ),
        (
            oc853_fake_3a1000,
            OC853_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a1000
        ),
        (
            oc853_fake_39e2a0,
            OC853_PREV_39E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039e2a0
        ),
        (
            oc853_fake_398380,
            OC853_PREV_398380,
            ee::s13::OVERRIDE_00398380,
            ee::s13::f_00398380__generated,
            0x00398380
        ),
        (
            oc853_fake_39f9d8,
            OC853_PREV_39F9D8,
            ee::s13::OVERRIDE_0039F9D8,
            ee::s13::f_0039f9d8__generated,
            0x0039f9d8
        ),
        (
            oc853_fake_397cc0,
            OC853_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x00397cc0
        ),
        (
            oc853_fake_39c870,
            OC853_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039c870
        ),
        (
            oc853_fake_39b760,
            OC853_PREV_39B760,
            ee::s13::OVERRIDE_0039B760,
            ee::s13::f_0039b760__generated,
            0x0039b760
        ),
        (
            oc853_fake_1a1cd0,
            OC853_PREV_1A1CD0,
            ee::s03::OVERRIDE_001A1CD0,
            ee::s03::f_001a1cd0__generated,
            0x001a1cd0
        ),
        (
            oc853_fake_198988,
            OC853_PREV_198988,
            ee::s03::OVERRIDE_00198988,
            ee::s03::f_00198988__generated,
            0x00198988
        ),
        (
            oc853_fake_3e6448,
            OC853_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e6448
        ),
        (
            oc853_fake_197ad8,
            OC853_PREV_197AD8,
            ee::s02::OVERRIDE_00197AD8,
            ee::s02::f_00197ad8__generated,
            0x00197ad8
        ),
        (
            oc853_fake_198118,
            OC853_PREV_198118,
            ee::s02::OVERRIDE_00198118,
            ee::s02::f_00198118__generated,
            0x00198118
        ),
    );

    /// Words that are 0, a small 16-aligned count/address, or a pointer into the
    /// pool (so real callees reading the object find shallow data and virtual
    /// calls land in the fakes).
    pub(crate) fn oc853_scatter(c: &mut Cpu, r: &mut Rng, base: u32, words: u32) {
        for i in 0..words {
            let v = match r.next_u32() % 5 {
                0 | 1 => 0,
                2 => (r.next_u32() % 8) * 16,
                _ => OC853_POOL + (r.next_u32() & 0x3ff0),
            };
            c.bus.write32(base + 4 * i, v);
        }
    }

    pub(crate) fn oc853_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// The machine for one seed: fakes hooked and gated on, the pool, `self`
    /// and the widget scattered, the world at `gp-0x848`.
    pub(crate) fn oc853_setup(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc853_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        oc853_w(c, OC853_CTRL, OC853_MAGIC);
        oc853_scatter(c, &mut r, OC853_POOL, 0x1000);
        oc853_scatter(c, &mut r, OC853_SELF, 0x100);
        oc853_scatter(c, &mut r, OC853_WIDGET, 0x40);
        oc853_w(c, GAME_GP.wrapping_sub(0x848), OC853_WORLD);
        c.g[A0][0] = sx(OC853_SELF);
        c.g[A1][0] = sx(OC853_WIDGET);
        r
    }

    // ----------------------------------- cFEStateRequestLine_TransitionIn
}
